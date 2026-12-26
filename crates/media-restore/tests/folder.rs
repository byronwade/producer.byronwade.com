//! What a job may do to the folder it is given, and how stopped work carries on.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, time::{Duration, Instant}};

/// Windows refuses the rename while FFmpeg still reads the original, so one try can be lucky.
#[test]
fn a_preview_never_replaces_the_original() {
    let d = tempfile::tempdir().unwrap();
    small(&d.path().join("master.mp4"));
    let before = fs::read(d.path().join("master.mp4")).unwrap();
    for i in 0..6 {
        let folder = d.path().join(i.to_string());
        fs::create_dir(&folder).unwrap();
        let src = folder.join("preview.mp4");
        fs::write(&src, &before).unwrap();
        let r = job("restore", &folder, look(&src));
        let after = fs::read(&src).unwrap();
        assert!(before == after, "try {i}: the original went from {} to {} bytes; the job said {r}", before.len(), after.len());
    }
}

#[test]
fn a_full_job_never_replaces_the_original() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("piece-000000-30.mp4");
    small(&src);
    let before = fs::read(&src).unwrap();
    let r = job("restore", d.path(), json!({"file": src}));
    assert!(fs::read(&src).ok() == Some(before), "the original was replaced or deleted; the job said {r}");
}

#[test]
fn files_already_in_the_folder_survive() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src.mp4");
    small(&src);
    let out = d.path().join("out");
    fs::create_dir(&out).unwrap();
    let names = ["journal.jsonl", "journal.new", "pieces.ffconcat"];
    for n in names {
        fs::write(out.join(n), "my own notes").unwrap();
    }
    job("restore", &out, json!({"file": src}));
    let lost: Vec<_> = names.iter().filter(|n| fs::read_to_string(out.join(n)).ok().as_deref() != Some("my own notes")).collect();
    assert!(lost.is_empty(), "lost {lost:?}");
}

#[test]
fn a_stopped_preview_can_be_tried_again() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("src.mp4"), d.path().join("out"));
    small(&src);
    let mut child = start("restore", &out, &look(&src));
    let begin = Instant::now();
    while found(&out, "before.png").is_none() && begin.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!out.join("receipt.json").exists(), "it finished before it could be stopped");
    std::thread::sleep(Duration::from_secs(1));
    let r = job("restore", &out, look(&src));
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn an_edited_shot_list_is_not_mixed_with_older_work() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=160x96:r=30:d=25,noise=alls=12:allf=t", &[], &p("src.mp4"));
    let shots = |list: Value| fs::write(p("shots.json"), json!({"boundaries": list}).to_string()).unwrap();
    shots(json!([]));
    let config = json!({"file": p("src.mp4"), "shots": p("shots.json"), "method": "repeat", "threads": 2});
    let out = p("out");
    let mut child = start("interpolate", &out, &config);
    while lines(&out) < 2 {
        assert!(child.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    shots(json!([{"time": 2.0, "type": "cut"}, {"time": 20.0, "type": "cut"}]));
    let r = job("interpolate", &out, config);
    assert!(r["error"].is_string() || r["cuts"] == json!([2.0, 20.0]), "kept {} frames, cuts {}", r["resumed_frames"], r["cuts"]);
}

#[test]
fn a_resumed_job_cleans_up_its_half_pieces() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=160x96:r=30:d=25,noise=alls=12:allf=t", &[], &p("src.mp4"));
    let config = json!({"file": p("src.mp4"), "method": "repeat", "threads": 2});
    let out = p("out");
    let mut child = start("interpolate", &out, &config);
    while found(&out, "00000000.mp4").is_none() {
        assert!(child.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let r = job("interpolate", &out, config);
    assert!(r["error"].is_null(), "{r}");
    assert_eq!(names(&out), ["receipt.json", "smooth.mp4"]);
}

/// Every name a job uses, held by somebody else. Either way, nothing of theirs may change.
#[test]
fn no_name_a_job_uses_is_taken_from_anyone() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src.mp4");
    small(&src);
    let theirs = ["restored.mp4", "preview.mp4", "before.png", "after.png", "made.jsonl", "journal.jsonl", "list.ffconcat", "trial.mp4", "00000000.mp4", "unfinished-1", "unfinished-0123456789ab"];
    for (i, name) in theirs.iter().enumerate() {
        for (kind, config, uses) in [("full", json!({"file": src}), vec!["restored.mp4"]), ("look", look(&src), vec!["preview.mp4", "before.png", "after.png"])] {
            let out = d.path().join(format!("{kind}{i}"));
            fs::create_dir(&out).unwrap();
            fs::write(out.join(name), "my own notes").unwrap();
            let r = job("restore", &out, config);
            assert_eq!(fs::read_to_string(out.join(name)).unwrap(), "my own notes", "{kind} {name}: {r}");
            assert_eq!(r["error"].is_string(), uses.contains(name), "{kind} {name}: {r}");
            if uses.contains(name) {
                assert!(r["error"].as_str().unwrap().contains(name), "{r}");
                // Refused before any work: nothing was added.
                assert_eq!(names(&out), [name.to_string()], "{kind}");
            } else {
                let mut left = names(&out);
                left.retain(|n| n != name);
                let want = if kind == "full" { vec!["receipt.json", "restored.mp4"] } else { vec!["after.png", "before.png", "preview.mp4", "receipt.json"] };
                assert_eq!(left, want);
            }
        }
    }
}

#[test]
fn only_one_job_works_in_a_folder_at_a_time() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=160x96:r=30:d=25,noise=alls=12:allf=t", &[], &p("src.mp4"));
    let config = json!({"file": p("src.mp4"), "threads": 2});
    let mut first = start("restore", &p("out"), &config);
    while lines(&p("out")) < 1 {
        std::thread::sleep(Duration::from_millis(2));
    }
    let r = job("restore", &p("out"), config);
    assert!(r["error"].as_str().is_some_and(|e| e.contains("still working")), "{r}");
    assert!(first.try_wait().unwrap().is_none());
    first.kill().unwrap();
    first.wait().unwrap();
}

/// Nothing is lost when a preview is dropped, so other settings or the full job may follow in the same folder.
#[test]
fn a_stopped_preview_blocks_nothing() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("src.mp4"), d.path().join("out"));
    small(&src);
    stop_when("restore", &out, &look(&src), || found(&out, "before.png").is_some());
    std::thread::sleep(Duration::from_secs(1));
    let r = job("restore", &out, json!({"file": src, "denoise": 1}));
    assert!(r["error"].is_null(), "{r}");
    assert_eq!(names(&out), ["receipt.json", "restored.mp4"]);
}

#[test]
fn a_stopped_job_on_a_transport_stream_carries_on() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=160x96:r=30:d=25,noise=all_seed=3:alls=12:allf=t", &["-g", "250"], &p("obs.ts"));
    let config = json!({"file": p("obs.ts"), "threads": 2, "method": "repeat", "fps": 30});
    stop_when("interpolate", &p("out"), &config, || lines(&p("out")) >= 3);
    let (out, r) = made("interpolate", &p("out"), config);
    assert!(r["resumed_frames"].as_u64().unwrap() >= 480, "{r}");
    let (_, whole) = made("interpolate", &p("whole"), json!({"file": p("obs.ts"), "method": "repeat", "fps": 30}));
    assert_eq!(pictures(&out), pictures(whole["output"].as_str().unwrap().as_ref()));
}

#[test]
fn odd_folder_names_work() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("50 %d 'a' [b].mp4");
    small(&src);
    for (i, config) in [look(&src), json!({"file": src})].into_iter().enumerate() {
        let r = job("restore", &d.path().join(format!("g 50 %d %03d 'é' [{i}]")), config);
        assert!(r["error"].is_null(), "{r}");
    }
}

/// A turned clip needs one more step after its pictures are saved, so the stop lands between the two.
#[test]
fn a_preview_stopped_after_its_clip_was_saved_starts_again() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=1280x720:r=30:d=1,format=yuv420p", &[], &p("flat.mp4"));
    ffmpeg(&["-display_rotation:v:0", "90", "-i", p("flat.mp4").to_str().unwrap(), "-c", "copy"], &p("src.mp4"));
    for (preset, more) in [("restore", json!({})), ("upscale", json!({"scale": 1.5})), ("interpolate", json!({}))] {
        let mut config = more;
        config["file"] = json!(p("src.mp4"));
        config["preview"] = json!({"at": 0.2, "seconds": 0.2});
        config["threads"] = json!(2);
        stop_when(preset, &p(preset), &config, || lines(&p(preset)) >= 2);
        let r = job(preset, &p(preset), config);
        assert!(r["error"].is_null(), "{r}");
        for part in ["clip", "before", "after"] {
            let file = r["preview"][part].as_str().unwrap();
            assert!(fs::metadata(file).is_ok_and(|m| m.len() > 100), "{preset}: success was reported, but {file} is not there");
        }
        assert_eq!(names(&p(preset)), ["after.png", "before.png", "preview.mp4", "receipt.json"]);
    }
}

#[test]
fn a_job_stopped_at_its_very_start_can_be_tried_again() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src.mp4");
    small(&src);
    for i in 0..12 {
        let out = d.path().join(i.to_string());
        let config = if i % 2 == 0 { look(&src) } else { json!({"file": src, "threads": 2}) };
        let mut child = start("restore", &out, &config);
        // As soon as there is a private folder, or its list, or the first working file.
        while names(&out).is_empty() || i % 3 > 0 && found(&out, ["made.jsonl", ".mp4"][i % 3 - 1]).is_none() {
            std::hint::spin_loop();
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!out.join("receipt.json").exists());
        let r = job("restore", &out, config);
        assert!(r["error"].is_null(), "try {i}: {r}");
        let want: &[&str] = if i % 2 == 0 { &["after.png", "before.png", "preview.mp4", "receipt.json"] } else { &["receipt.json", "restored.mp4"] };
        assert_eq!(names(&out), want, "try {i}: {}", r["notes"]);
    }
}

/// Stop a full job once a piece is saved, and return its settings.
fn stopped(src: &std::path::Path, out: &std::path::Path) -> Value {
    film("testsrc2=s=160x96:r=30:d=25,noise=all_seed=3:alls=12:allf=t", &[], src);
    let config = json!({"file": src, "method": "repeat", "threads": 2});
    stop_when("interpolate", out, &config, || lines(out) >= 2);
    std::thread::sleep(Duration::from_secs(1));
    config
}

/// Finished pieces move on to the next try, and everything else stays as it was.
#[test]
fn a_private_folder_that_somebody_uses_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let config = stopped(&d.path().join("src.mp4"), &out);
    let theirs = found(&out, "made.jsonl").unwrap().with_file_name("notes.txt");
    fs::write(&theirs, "my own notes").unwrap();
    let (_, r) = made("interpolate", &out, config);
    assert!(r["resumed_frames"].as_u64().unwrap() >= 240, "{r}");
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "my own notes");
    let folder = theirs.parent().unwrap().file_name().unwrap().to_str().unwrap();
    assert!(r["notes"].to_string().contains(&format!("{folder} was left alone")), "{r}");
    assert_eq!(names(&out), ["receipt.json", "smooth.mp4", folder]);
}

#[test]
fn a_file_that_has_the_name_of_the_result_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out");
    let config = stopped(&d.path().join("src.mp4"), &out);
    // A copy of a working file, saved by somebody under the name of the result.
    fs::copy(found(&out, "00000000.mp4").unwrap(), out.join("smooth.mp4")).unwrap();
    let before = fs::read(out.join("smooth.mp4")).unwrap();
    let r = job("interpolate", &out, config.clone());
    assert!(r["error"].as_str().is_some_and(|e| e.contains("smooth.mp4") && e.contains("new folder")), "{r}");
    assert!(fs::read(out.join("smooth.mp4")).ok() == Some(before));
    // The finished work is still there once the file is out of the way.
    fs::rename(out.join("smooth.mp4"), d.path().join("mine.mp4")).unwrap();
    let (_, r) = made("interpolate", &out, config);
    assert!(r["resumed_frames"].as_u64().unwrap() >= 240, "{r}");
}

/// A copy keeps the old file and its number on the drive, and only its contents change.
#[cfg(windows)]
#[test]
fn a_file_copied_over_a_leftover_result_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    small(&p("src.mp4"));
    fs::write(p("my film.mp4"), "my own film").unwrap();
    for (config, piece, result) in [(json!({"file": p("src.mp4"), "threads": 2}), "00000000.mp4", "restored.mp4"), (look(&p("src.mp4")), "after.png", "preview.mp4"), (look(&p("src.mp4")), "00000006.mp4", "before.png")] {
        let out = p(result);
        let mut child = start("restore", &out, &config);
        while found(&out, piece).is_none() {
            assert!(child.try_wait().unwrap().is_none());
            std::thread::sleep(Duration::from_millis(1));
        }
        // Cleaning takes a moment while a working file is held, so the stop lands after the results have their names.
        let held = hold(&found(&out, piece).unwrap());
        while !out.join(result).exists() && child.try_wait().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        drop(held);
        assert!(!out.join("receipt.json").exists(), "it ended before it could be stopped");
        fs::copy(p("my film.mp4"), out.join(result)).unwrap();
        let r = job("restore", &out, config.clone());
        assert_eq!(fs::read_to_string(out.join(result)).ok().as_deref(), Some("my own film"), "{result}: {r}");
        assert!(r["error"].as_str().is_some_and(|e| e.contains("already exists") && e.contains("new folder")), "{r}");
        let r = job("restore", &p(&format!("{result} again")), config);
        assert!(r["error"].is_null(), "{r}");
    }
}

/// FFmpeg does not stop with the job that started it, and can hold a file until long after the next try has begun.
#[cfg(windows)]
#[test]
fn a_program_that_outlives_a_stopped_job_leaves_nothing_behind() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("src.mp4"), d.path().join("out"));
    small(&src);
    stop_when("restore", &out, &look(&src), || lines(&out) >= 2);
    let piece = found(&out, "00000006.mp4").unwrap();
    let held = hold(&piece);
    let child = start("restore", &out, &look(&src));
    // The new try has done its first cleaning when it makes its own first picture.
    let other = || names(&out).iter().filter(|n| out.join(n).is_dir() && Some(out.join(n).as_path()) != piece.parent()).any(|n| out.join(n).join("before.png").exists());
    let begin = Instant::now();
    while !other() {
        assert!(begin.elapsed() < Duration::from_secs(120));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(held);
    let r: Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
    assert!(r["error"].is_null(), "{r}");
    assert_eq!(names(&out), ["after.png", "before.png", "preview.mp4", "receipt.json"], "{}", r["notes"]);
}

/// Somebody may keep the clip of a stopped preview and use it as a source.
#[test]
fn a_source_that_was_once_a_working_file_is_never_deleted() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=1280x720:r=30:d=1,format=yuv420p", &[], &p("flat.mp4"));
    ffmpeg(&["-display_rotation:v:0", "90", "-i", p("flat.mp4").to_str().unwrap(), "-c", "copy"], &p("src.mp4"));
    let config = json!({"file": p("src.mp4"), "preview": {"at": 0.2, "seconds": 0.2}, "threads": 2});
    stop_when("restore", &p("out"), &config, || lines(&p("out")) >= 2);
    std::thread::sleep(Duration::from_secs(1));
    let kept = found(&p("out"), "00000006.mp4").unwrap();
    let before = fs::read(&kept).unwrap();
    let r = job("restore", &p("out"), json!({"file": kept, "denoise": 1}));
    assert!(fs::read(&kept).ok() == Some(before), "the source was deleted: {r}");
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn a_name_that_appears_during_the_job_is_reported_plainly() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("src.mp4"), d.path().join("out"));
    small(&src);
    let child = start("restore", &out, &json!({"file": src, "threads": 2}));
    while lines(&out) < 1 {
        std::thread::sleep(Duration::from_millis(1));
    }
    fs::write(out.join("restored.mp4"), "my own notes").unwrap();
    let done = child.wait_with_output().unwrap();
    let r: Value = serde_json::from_slice(&done.stdout).unwrap();
    let text = r["error"].as_str().unwrap();
    assert!(text.contains("restored.mp4") && !text.contains("os error"), "{r}");
    assert_eq!(fs::read_to_string(out.join("restored.mp4")).unwrap(), "my own notes");
}
