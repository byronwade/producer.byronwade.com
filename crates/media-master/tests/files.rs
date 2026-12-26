//! A job may only add its own finished files to a folder.
mod common;
use common::*;
use serde_json::json;
use std::{io::Write, process::{Command, Stdio}};

#[test]
fn never_deletes_the_original_beside_the_result() {
    let mut lost = Vec::new();
    for (preset, name, settings) in [("master", "film.mov", json!({"name": "film"})), ("master", "master.mov", json!({})), ("review", "review.mp4", json!({}))] {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join(name);
        clip(&src);
        let before = std::fs::read(&src).unwrap();
        let mut c = settings;
        c["file"] = json!(src);
        job(preset, d.path(), c);
        if std::fs::read(&src).ok() != Some(before) { lost.push(name) }
    }
    assert!(lost.is_empty(), "originals lost: {lost:?}");
}

#[test]
fn never_replaces_other_files_in_the_folder() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("clip.mov"), d.path().join("mine"));
    clip(&src);
    std::fs::create_dir(&out).unwrap();
    let names = ["manifest.json", "frames.csv", "work-2.wav", "progress.json"];
    for n in names { std::fs::write(out.join(n), "mine").unwrap() }
    job("master", &out, json!({"file": src}));
    let lost: Vec<_> = names.into_iter().filter(|n| std::fs::read(out.join(n)).ok().as_deref() != Some(b"mine")).collect();
    assert!(lost.is_empty(), "replaced or deleted: {lost:?}");
}

/// Everything in a folder, by name.
fn names(folder: &std::path::Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

#[test]
fn works_beside_other_files_and_leaves_them_alone() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    let before = std::fs::read(&src).unwrap();
    let mine = ["watermark.tmp", "frames.tmp", "work-2.wav", "unfinished-1"];
    for n in mine { std::fs::write(d.path().join(n), "mine").unwrap() }
    good("master", d.path(), json!({"file": src, "name": "film"}));
    assert_eq!(names(d.path()), ["clip.mov", "film.mov", "frames.csv", "frames.tmp", "manifest.json", "receipt.json", "unfinished-1", "watermark.tmp", "work-2.wav"]);
    // A review copy in the same crowded folder, without the first receipt.
    std::fs::remove_file(d.path().join("receipt.json")).unwrap();
    good("review", d.path(), json!({"file": src, "watermark": "Draft"}));
    for n in mine { assert_eq!(std::fs::read(d.path().join(n)).unwrap(), b"mine", "{n}") }
    assert_eq!(std::fs::read(&src).unwrap(), before);
}

#[test]
fn refuses_names_that_are_taken() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    let out = d.path().join("out");
    std::fs::create_dir_all(out.join("frames")).unwrap();
    std::fs::write(out.join("frames/shot.exr"), "mine").unwrap();
    std::fs::write(out.join("master-stereo.wav"), "mine").unwrap();
    refused("master", &out, json!({"file": src, "format": "exr", "audio": false}), "frames already exists");
    refused("master", &out, json!({"file": src, "format": "dpx"}), "master-stereo.wav already exists");
    // Every preset reports progress, and none may write over a file of that name.
    let other = d.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("progress.json"), r#"{"progress": 0.5}"#).unwrap();
    for preset in ["inspect", "master", "review"] { refused(preset, &other, json!({"file": src}), "progress.json already exists") }
    assert_eq!((names(&out).len(), names(&other)), (2, vec!["progress.json".to_string()]));
}

/// Start a master and stop it once it is `part` of the way.
fn kill_midway(out: &std::path::Path, config: serde_json::Value, part: f64) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-master")).arg("master").arg(out).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let far = || {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("progress.json")).ok()?).ok()?;
        Some(v["phase"].as_str()?.starts_with("Writing") && v["progress"].as_f64()? > part)
    };
    while far() != Some(true) {
        assert!(child.try_wait().unwrap().is_none(), "the job ended before it could be stopped");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_killed_job_leaves_no_master_and_can_be_tried_again() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("long.mov"), d.path().join("m"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=40", "-f", "lavfi", "-i", "sine=d=40", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac"], &src);
    kill_midway(&out, json!({"file": src, "threads": 1}), 0.5);
    let left = names(&out);
    assert!(left.len() == 2 && left[0] == "progress.json" && left[1].starts_with("unfinished-"), "{left:?}");
    let r = good("master", &out, json!({"file": src}));
    assert_eq!(r["picture"]["frames"], 1200);
    // The private folder of the stopped job is cleaned as a whole.
    assert_eq!(names(&out), ["frames.csv", "manifest.json", "master.mov", "receipt.json"]);
}

#[test]
fn a_failed_job_leaves_nothing_behind() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("a.mov"), d.path().join("m"));
    clip(&src);
    // Keep the index at the end and wipe every picture, so the job fails after the encoder has started.
    let mut b = std::fs::read(&src).unwrap();
    let end = b.windows(4).position(|w| w == b"moov").unwrap() - 4;
    b[48..end].fill(0);
    std::fs::write(&src, b).unwrap();
    let r = job("master", &out, json!({"file": src}));
    assert!(r["error"].is_string(), "{r}");
    assert!(names(&out).is_empty(), "{:?} {r}", names(&out));
}

#[test]
fn names_that_windows_keeps_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    for name in ["nul", "NUL", "con.final", "aux", "COM1", "lpt9.v2"] { refused("master", &d.path().join("no"), json!({"file": src, "name": name}), "Windows keeps the name") }
    for name in ["null", "console", "com10"] { good("master", &d.path().join(name), json!({"file": src, "name": name, "audio": false})); }
}

#[test]
fn a_very_long_folder_still_gets_its_result() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    let deep = d.path().join("a".repeat(120)).join("b".repeat(120));
    for format in ["prores-422", "dpx"] {
        let out = deep.join(format);
        let r = good("master", &out, json!({"file": src, "format": format}));
        assert!(text(&r["manifest"]).len() > 260);
        assert_eq!(good("verify", &d.path().join(format), json!({"manifest": r["manifest"]}))["ok"], true);
        assert!(!names(&out).iter().any(|n| n.starts_with("unfinished")));
    }
    good("review", &deep.join("review"), json!({"file": src}));
    refused("review", &deep.join("marked"), json!({"file": src, "watermark": "Draft"}), "too long for a watermark");
}

/// Long enough to stop in the middle.
fn long(to: &std::path::Path, more: &[&str]) {
    ffmpeg(&[&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=8", "-f", "lavfi", "-i", "sine=d=8", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac"][..], more].concat(), to);
}

#[test]
fn a_private_folder_is_cleaned_whole_or_not_at_all() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("long.mov"), d.path().join("m"));
    long(&src, &[]);
    kill_midway(&out, json!({"file": src, "threads": 1, "format": "dpx"}), 0.45);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let work = found(&out, "made.jsonl").unwrap().parent().unwrap().to_path_buf();
    // Somebody keeps notes there.
    std::fs::write(work.join("notes.txt"), "mine").unwrap();
    let before = (names(&work), names(&work.join("frames")));
    // Folders with the same kind of name that no job made.
    let (copy, own) = (out.join("unfinished-0123456789ab"), out.join("unfinished-0123456789ac"));
    std::fs::create_dir(&copy).unwrap();
    std::fs::write(copy.join("made.jsonl"), std::fs::read(work.join("made.jsonl")).unwrap()).unwrap();
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("film.mov"), "mine").unwrap();
    let r = good("master", &out, json!({"file": src, "format": "dpx", "audio": false}));
    assert_eq!((names(&work), names(&work.join("frames"))), before);
    assert_eq!((names(&copy), names(&own)), (vec!["made.jsonl".to_string()], vec!["film.mov".to_string()]));
    for f in [&work, &copy, &own] {
        let name = f.file_name().unwrap().to_str().unwrap();
        assert!(r["notes"].to_string().contains(&format!("{name} was left alone")), "{}", r["notes"]);
    }
    assert_eq!(names(&out).iter().filter(|n| n.starts_with("unfinished-")).count(), 3);
}

/// A copy keeps the old file and its number on the drive, and only its contents change.
#[cfg(windows)]
#[test]
fn a_file_copied_over_a_leftover_result_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    clip(&p("clip.mov"));
    std::fs::write(p("my film.mov"), "my own film").unwrap();
    for (preset, held, last, result) in [("master", "frames.tmp", "manifest.json", "master.mov"), ("review", "watermark.tmp", "review.mp4", "review.mp4")] {
        let mut config = json!({"file": p("clip.mov"), "threads": 2});
        if preset == "review" { config["watermark"] = json!("Draft") }
        let out = p(preset);
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-master")).arg(preset).arg(&out).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
        let mut wait = |ready: &dyn Fn() -> bool| while !ready() && child.try_wait().unwrap().is_none() { std::thread::sleep(std::time::Duration::from_millis(1)) };
        wait(&|| found(&out, held).is_some());
        // Cleaning takes a moment while a working file is held, so the stop lands after the results have their names.
        let held = hold(&found(&out, held).unwrap());
        wait(&|| out.join(last).exists());
        child.kill().unwrap();
        child.wait().unwrap();
        drop(held);
        assert!(!out.join("receipt.json").exists(), "it ended before it could be stopped");
        std::fs::copy(p("my film.mov"), out.join(result)).unwrap();
        let r = job(preset, &out, config.clone());
        assert_eq!(std::fs::read_to_string(out.join(result)).ok().as_deref(), Some("my own film"), "{r}");
        assert!(r["error"].as_str().is_some_and(|e| e.contains(&format!("{result} already exists")) && e.contains("new folder")), "{r}");
        good(preset, &p(&format!("{preset} again")), config);
    }
}

#[test]
fn a_source_inside_the_folder_of_a_killed_job_survives() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("long.mov"), d.path().join("m"));
    long(&src, &[]);
    kill_midway(&out, json!({"file": src, "threads": 1, "format": "dpx"}), 0.45);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let one = found(&out, "made.jsonl").unwrap().with_file_name("frames").join("master.0000001.dpx");
    let before = std::fs::read(&one).unwrap();
    good("master", &out, json!({"file": one, "source_color": "bt709", "source_range": "full", "name": "one", "frame_rate": 30}));
    assert!(std::fs::read(&one).ok() == Some(before), "the source was deleted");
}

#[test]
fn the_folder_of_a_running_job_is_not_touched() {
    let d = tempfile::tempdir().unwrap();
    let (src, out) = (d.path().join("long.mov"), d.path().join("m"));
    long(&src, &[]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-master")).arg("master").arg(&out).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(json!({"file": src, "threads": 1}).to_string().as_bytes()).unwrap();
    while !out.join("progress.json").exists() {
        assert!(child.try_wait().unwrap().is_none());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    refused("review", &out, json!({"file": src}), "still working");
    let done = child.wait_with_output().unwrap();
    let r: serde_json::Value = serde_json::from_slice(&done.stdout).unwrap();
    assert!(r["error"].is_null(), "the running job was harmed: {r}");
    assert_eq!(names(&out), ["frames.csv", "manifest.json", "master.mov", "receipt.json"]);
}

/// The name may be taken by the first result or by a later one, when others are already in place.
#[test]
fn a_name_that_appears_during_the_job_is_reported_plainly() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("long.mov");
    long(&src, &[]);
    for name in ["master.mov", "manifest.json"] {
        let out = d.path().join(name.replace('.', "-"));
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-master")).arg("master").arg(&out).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(json!({"file": src, "threads": 2}).to_string().as_bytes()).unwrap();
        while !out.join("progress.json").exists() {
            assert!(child.try_wait().unwrap().is_none());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::fs::write(out.join(name), "mine").unwrap();
        let r: serde_json::Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
        let error = r["error"].as_str().unwrap();
        println!("{error}");
        assert!(error.contains(&format!("Another program put {name}")) && !error.contains("os error"), "{error}");
        assert_eq!(names(&out), [name]);
        assert_eq!(std::fs::read(out.join(name)).unwrap(), b"mine");
    }
}
