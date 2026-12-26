//! Rebuilding from files that are unusual, damaged or in the way, and leaving everything else alone.
mod common;
use common::{film::Film, *};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// One 9 second clip in a folder of its own, and a 2.5 second film cut from its frame 160.
fn one_shot(d: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let clips = d.join("clips");
    std::fs::create_dir(&clips).unwrap();
    let (clip, film) = (clips.join("a.mov"), d.join("film.mp4"));
    Film::new(9001, 1, 9).save(&clip);
    ffmpeg(&["-i", clip.to_str().unwrap(), "-vf", "trim=start_frame=160:end_frame=235,setpts=PTS-STARTPTS", "-crf", "20", "-pix_fmt", "yuv420p"], &film);
    (clips, clip, film)
}

/// The control: this footage is found when nothing is odd about it.
fn finds(r: &Value, first: i64, by: i64) {
    let s = &r["shots"][0];
    assert_eq!(s["status"], "matched", "{r}");
    let got = s["source_first_frame"].as_i64().unwrap();
    assert!((got - first).abs() <= by, "the shot starts on source frame {first}, not {got}");
}

/// When each frame of a file is shown.
fn times(file: &Path) -> Vec<f64> {
    let out = std::process::Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time", "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim_matches([',', '\r', ' ']).parse().ok()).collect()
}

#[test]
fn an_existing_timeline_is_not_overwritten() {
    let d = folder();
    let (clips, _, film) = one_shot(d.path());
    let out = d.path().join("out");
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("rebuilt.otio"), "my own edit").unwrap();
    job("rebuild", &out, json!({ "reference": film, "sources": clips, "read_titles": false }));
    assert_eq!(std::fs::read_to_string(out.join("rebuilt.otio")).unwrap(), "my own edit");
}

#[test]
fn nothing_is_written_into_the_source_folder() {
    let d = folder();
    let (clips, _, film) = one_shot(d.path());
    let r = job("rebuild", &clips.join("job"), json!({ "reference": film, "sources": clips, "read_titles": false }));
    assert!(r["error"].is_string() && !clips.join("job").exists(), "wrote {:?}", std::fs::read_dir(clips.join("job")).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
}

/// A recording that was cut off, or came from a browser, has no length in its header.
#[test]
fn a_source_without_a_stated_length_still_matches() {
    let d = folder();
    let (clips, clip, film) = one_shot(d.path());
    let ask = |out: &str, sources: &Path| job("rebuild", &d.path().join(out), json!({ "reference": film, "sources": sources, "read_titles": false }));
    finds(&ask("control", &clips), 160, 1);
    println!("control matched");
    let live = d.path().join("live");
    std::fs::create_dir(&live).unwrap();
    ffmpeg(&["-i", clip.to_str().unwrap(), "-c", "copy", "-f", "matroska", "-live", "1"], &live.join("a.mkv"));
    finds(&ask("out live", &live), 160, 1);
}

#[test]
fn frame_numbers_are_right_when_the_frame_rate_changes() {
    let d = folder();
    let (_, clip, film) = one_shot(d.path());
    let phones = d.path().join("phones");
    std::fs::create_dir(&phones).unwrap();
    let phone = phones.join("a.mp4");
    // 10 frames a second for four seconds, then 30.
    ffmpeg(&["-i", clip.to_str().unwrap(), "-vf", "select='gte(t,4)+not(mod(n,3))'", "-fps_mode", "vfr", "-crf", "18", "-pix_fmt", "yuv420p"], &phone);
    let want = times(&phone).iter().position(|t| *t > 160. / 30. - 0.01).unwrap() as i64;
    finds(&job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": phones, "read_titles": false })), want, 1);
}

/// HDV and many older cameras store 16:9 as 1440x1080 with wide pixels.
#[test]
fn wide_pixels_are_not_mistaken_for_another_shape() {
    let d = folder();
    let (_, clip, film) = one_shot(d.path());
    for (name, filter) in [("square", "scale=1920:1080,setsar=1"), ("wide", "scale=1440:1080,setsar=4/3")] {
        let tapes = d.path().join(name);
        std::fs::create_dir(&tapes).unwrap();
        ffmpeg(&["-i", clip.to_str().unwrap(), "-vf", filter, "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p"], &tapes.join("tape.mov"));
        println!("{name}");
        finds(&job("rebuild", &d.path().join(format!("out {name}")), json!({ "reference": film, "sources": tapes, "read_titles": false })), 160, 1);
    }
}

/// A sky or stage that stays dark, with its faint detail, all through the film is picture, not a black bar.
#[test]
fn a_dark_sky_is_not_a_black_bar() {
    let d = folder();
    let (_, clip, _) = one_shot(d.path());
    let nights = d.path().join("nights");
    std::fs::create_dir(&nights).unwrap();
    let (night, film) = (nights.join("a.mov"), d.path().join("night.mp4"));
    ffmpeg(&["-i", clip.to_str().unwrap(), "-vf", "drawbox=0:0:iw:120:color=0x0b0b0b@0.93:t=fill", "-crf", "18", "-pix_fmt", "yuv420p"], &night);
    ffmpeg(&["-i", night.to_str().unwrap(), "-vf", "trim=start_frame=160:end_frame=235,setpts=PTS-STARTPTS", "-crf", "20", "-pix_fmt", "yuv420p"], &film);
    finds(&job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": nights, "read_titles": false })), 160, 1);
}

/// The root of every Windows drive holds a folder that may not be opened.
#[test]
#[cfg(windows)]
fn one_locked_folder_does_not_stop_the_search() {
    let d = folder();
    let (clips, _, film) = one_shot(d.path());
    let locked = clips.join("System Volume Information");
    std::fs::create_dir(&locked).unwrap();
    // *S-1-1-0 is everyone, in any Windows language.
    let access = |args: &[&str]| assert!(std::process::Command::new("icacls").arg(&locked).args(args).output().unwrap().status.success());
    access(&["/deny", "*S-1-1-0:(RD)"]);
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips, "read_titles": false }));
    access(&["/remove:d", "*S-1-1-0"]);
    finds(&r, 160, 1);
}

/// A copy that stopped part way keeps the full length in its header.
#[test]
fn an_incomplete_file_is_reported() {
    let d = folder();
    let (clips, clip, _) = one_shot(d.path());
    let (whole, part) = (d.path().join("whole.mp4"), d.path().join("part.mp4"));
    ffmpeg(&["-i", clip.to_str().unwrap(), "-c", "copy", "-movflags", "+faststart"], &whole);
    let bytes = std::fs::read(&whole).unwrap();
    std::fs::write(&part, &bytes[..bytes.len() / 2]).unwrap();
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": part, "sources": clips, "read_titles": false }));
    let covered = r["frames"].as_f64().unwrap_or(0.) / 30.;
    let said = r["error"].is_string() || (r["duration"].as_f64().unwrap() - covered).abs() < 0.5;
    assert!(said, "{} s of a {} s film were read, and the result does not say so", covered, r["duration"]);
}


/// The same phone clip, but the shot comes from its slow part.
#[test]
fn slow_parts_of_a_changing_frame_rate_match_too() {
    let d = folder();
    let (_, clip, _) = one_shot(d.path());
    let phones = d.path().join("phones");
    std::fs::create_dir(&phones).unwrap();
    let (phone, film) = (phones.join("a.mp4"), d.path().join("slow.mp4"));
    ffmpeg(&["-i", clip.to_str().unwrap(), "-vf", "select='gte(t,5)+not(mod(n,3))'", "-fps_mode", "vfr", "-crf", "18", "-pix_fmt", "yuv420p"], &phone);
    ffmpeg(&["-i", phone.to_str().unwrap(), "-vf", "fps=30,trim=start_frame=60:end_frame=135,setpts=PTS-STARTPTS", "-crf", "20", "-pix_fmt", "yuv420p"], &film);
    let out = d.path().join("out");
    let r = job("rebuild", &out, json!({ "reference": film, "sources": phones, "read_titles": false }));
    finds(&r, times(&phone).iter().position(|t| *t > 1.99).unwrap() as i64, 1);
    let s = &r["shots"][0];
    assert_eq!(s["source_frame_rate_varies"], true);
    assert!((s["source_start"].as_f64().unwrap() - 2.).abs() <= 0.101, "{s}");
    // Editing programs find the place by time, so the timeline must hold the time and not the frame number.
    let t: Value = serde_json::from_str(&std::fs::read_to_string(out.join("rebuilt.otio")).unwrap()).unwrap();
    let start = &t["tracks"]["children"][0]["children"][0]["source_range"]["start_time"];
    let seconds = start["value"].as_f64().unwrap() / start["rate"].as_f64().unwrap();
    assert!((seconds - 2.).abs() <= 0.101, "the timeline starts at {seconds} s");
}

/// A film that changes frame rate itself. Its frame numbers and its times must both be right.
#[test]
fn a_film_with_a_changing_frame_rate_is_measured_in_time() {
    let d = folder();
    let clips = d.path().join("clips");
    std::fs::create_dir(&clips).unwrap();
    let (a, b, film) = (clips.join("a.mov"), clips.join("b.mov"), d.path().join("film.mp4"));
    Film::new(9101, 1, 6).save(&a);
    Film::new(9102, 1, 6).save(&b);
    let graph = "[0:v]trim=1:4,setpts=PTS-STARTPTS[a];[1:v]trim=2:5,setpts=PTS-STARTPTS[b];[a][b]concat=n=2,select='gte(t,3)+not(mod(n,3))'[v]";
    ffmpeg(&["-i", a.to_str().unwrap(), "-i", b.to_str().unwrap(), "-filter_complex", graph, "-map", "[v]", "-fps_mode", "vfr", "-crf", "20", "-pix_fmt", "yuv420p"], &film);
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips, "read_titles": false }));
    let list = r["shots"].as_array().unwrap_or_else(|| panic!("{r}"));
    assert_eq!((list.len(), &r["frame_rate_varies"]), (2, &json!(true)), "{r}");
    let cut = times(&film).iter().position(|t| *t > 2.99).unwrap() as i64;
    assert!((list[1]["start_frame"].as_i64().unwrap() - cut).abs() <= 1, "the cut is on frame {cut}: {}", list[1]);
    assert!((list[1]["start"].as_f64().unwrap() - 3.).abs() < 0.11);
    assert!((list[0]["source_first_frame"].as_i64().unwrap() - 30).abs() <= 1 && (list[1]["source_first_frame"].as_i64().unwrap() - 60).abs() <= 1, "{r}");
}

/// A flat dark block along one edge of the film and of its sources.
#[test]
fn a_flat_dark_edge_is_not_a_black_bar() {
    let d = folder();
    let stage = d.path().join("stage");
    std::fs::create_dir(&stage).unwrap();
    for n in 1..=2 {
        let plain = d.path().join("plain.mov");
        Film::new(9200 + n, 1, 6).save(&plain);
        ffmpeg(&["-i", plain.to_str().unwrap(), "-vf", "drawbox=0:0:iw:120:color=0x101010:t=fill", "-crf", "18", "-pix_fmt", "yuv420p"], &stage.join(format!("{n}.mov")));
    }
    let film = d.path().join("film.mp4");
    let graph = "[0:v]trim=start_frame=30:end_frame=90,setpts=PTS-STARTPTS[a];[1:v]trim=start_frame=70:end_frame=130,setpts=PTS-STARTPTS[b];[a][b]concat=n=2[v]";
    ffmpeg(&["-i", stage.join("1.mov").to_str().unwrap(), "-i", stage.join("2.mov").to_str().unwrap(), "-filter_complex", graph, "-map", "[v]", "-crf", "20", "-pix_fmt", "yuv420p"], &film);
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": stage, "read_titles": false }));
    assert_eq!(r["matched"], 2, "{r}");
    finds(&r, 30, 1);
}

/// Sound that runs on after the picture is normal, and so is a clip with no length in its header.
#[test]
fn whole_files_are_not_called_incomplete() {
    let d = folder();
    let (clips, clip, film) = one_shot(d.path());
    let clip = clip.to_str().unwrap();
    ffmpeg(&["-i", clip, "-f", "lavfi", "-i", "sine=d=14", "-map", "0:v", "-map", "1:a", "-c:v", "copy"], &clips.join("sound.mkv"));
    ffmpeg(&["-i", clip, "-f", "lavfi", "-i", "sine=d=14", "-map", "0:v", "-map", "1:a", "-c:v", "copy"], &clips.join("sound.mp4"));
    ffmpeg(&["-i", clip, "-c", "copy", "-f", "matroska", "-live", "1"], &clips.join("live.mkv"));
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips, "read_titles": false }));
    assert_eq!((&r["warnings"], &r["incomplete_sources"], &r["skipped"]), (&json!([]), &json!([]), &json!([])), "{r}");
}

#[test]
fn an_incomplete_source_is_named() {
    let d = folder();
    let (clips, clip, film) = one_shot(d.path());
    let whole = d.path().join("whole.mp4");
    ffmpeg(&["-i", clip.to_str().unwrap(), "-c", "copy", "-movflags", "+faststart"], &whole);
    std::fs::remove_file(&clip).unwrap();
    let bytes = std::fs::read(&whole).unwrap();
    // The shot starts at 5.3 s of 9 s, which this copy no longer holds.
    std::fs::write(clips.join("part.mp4"), &bytes[..bytes.len() * 4 / 10]).unwrap();
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips, "read_titles": false }));
    println!("{} {}", r["incomplete_sources"], r["shots"][0]["why"]);
    assert_eq!((r["incomplete_sources"].as_array().unwrap().len(), &r["shots"][0]["status"]), (1, &json!("unmatched")));
    assert!(r["shots"][0]["why"].as_str().unwrap().contains("incomplete"));
}

/// Windows allows names that are not valid text.
#[test]
#[cfg(windows)]
fn a_damaged_file_name_is_skipped() {
    let d = folder();
    let (clips, clip, film) = one_shot(d.path());
    let name: std::ffi::OsString = std::os::windows::ffi::OsStringExt::from_wide(&[98, 0xD800, 46, 109, 111, 118]);
    std::fs::copy(&clip, clips.join(name)).unwrap();
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips, "read_titles": false }));
    finds(&r, 160, 1);
    assert!(r["skipped"][0]["reason"].as_str().unwrap().contains("name"), "{r}");
}

#[test]
fn the_length_limit_is_stated_in_frames() {
    let d = folder();
    let (part, film) = (d.path().join("part.mp4"), d.path().join("long.mp4"));
    let clips = d.path().join("clips");
    std::fs::create_dir(&clips).unwrap();
    std::fs::write(clips.join("a.mov"), "never read").unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=32x18:r=60:d=10", "-c:v", "mpeg4"], &part);
    ffmpeg(&["-stream_loop", "372", "-i", part.to_str().unwrap(), "-c", "copy"], &film);
    let clock = std::time::Instant::now();
    let r = job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": clips }));
    let said = r["error"].as_str().unwrap();
    println!("{said}, after {:.1} s", clock.elapsed().as_secs_f64());
    assert!(said.contains("220000 frames") && said.contains("61 minutes") && !said.contains("two hours"));
    assert!(clock.elapsed().as_secs() < 20, "this must not wait for the whole film to be read");
    // Half a percent over the limit is over it, and just under it is not.
    for (more, over) in [("368", true), ("365", false)] {
        let film = d.path().join(format!("long{more}.mp4"));
        ffmpeg(&["-stream_loop", more, "-i", part.to_str().unwrap(), "-c", "copy"], &film);
        let clock = std::time::Instant::now();
        let r = job("rebuild", &d.path().join(more), json!({ "reference": film, "sources": clips }));
        let said = r["error"].as_str().unwrap();
        println!("{more}: {said}, after {:.1} s", clock.elapsed().as_secs_f64());
        assert_eq!(said.contains("220000 frames"), over, "{said}");
        assert!(!over || clock.elapsed().as_secs() < 20, "this must not wait for the whole film to be read");
    }
}

/// At one picture a second two shots from different clips came back as one, matched to the wrong clip.
#[test]
fn a_film_with_hardly_any_pictures_is_refused() {
    let d = folder();
    let clips = d.path().join("clips");
    std::fs::create_dir(&clips).unwrap();
    let files = [1, 2].map(|i| clips.join(format!("clip{i}.mov")));
    files.iter().zip(1..).for_each(|(f, i)| Film::new(9100 + i, 1, 10).save(f));
    let graph = "[0:v]trim=start_frame=40:end_frame=130,setpts=PTS-STARTPTS[a];[1:v]trim=start_frame=200:end_frame=290,setpts=PTS-STARTPTS[b];[a][b]concat=n=2[v]";
    let whole = d.path().join("whole.mp4");
    ffmpeg(&["-i", files[0].to_str().unwrap(), "-i", files[1].to_str().unwrap(), "-filter_complex", graph, "-map", "[v]", "-crf", "20", "-pix_fmt", "yuv420p"], &whole);
    for rate in ["1", "3", "4"] {
        let film = d.path().join(format!("film{rate}.mp4"));
        ffmpeg(&["-i", whole.to_str().unwrap(), "-vf", &format!("fps={rate}"), "-crf", "20", "-pix_fmt", "yuv420p"], &film);
        let r = job("rebuild", &d.path().join(format!("out{rate}")), json!({ "reference": film, "sources": clips, "read_titles": false }));
        if rate != "4" {
            assert!(r["error"].as_str().is_some_and(|e| e.contains("pictures a second")), "{r}");
            continue;
        }
        // Control: the lowest rate that is taken finds both clips.
        let list = r["shots"].as_array().unwrap();
        assert_eq!(list.len(), 2, "{r}");
        for (s, f) in list.iter().zip(&files) {
            assert_eq!((&s["status"], &s["source"]), (&json!("matched"), &json!(f)), "{r}");
        }
    }
}

/// The clips may still be on a camera card. However they are named, nothing is made beside them,
/// and a job that is refused leaves no folder behind anywhere.
#[test]
fn no_job_makes_a_folder_beside_the_footage() {
    let d = folder();
    let (clips, clip, film) = one_shot(d.path());
    let notes = d.path().join("notes.txt");
    std::fs::write(&notes, "hello").unwrap();
    let before = std::fs::read_dir(&clips).unwrap().count();
    let deep = clips.join("new").join("job");
    for (preset, config) in [
        ("text", json!({ "file": clip })),
        ("slate", json!({ "files": [clip] })),
        ("slate", json!({ "files": [film, clip] })),
        ("rebuild", json!({ "reference": film, "sources": [clip] })),
        ("rebuild", json!({ "reference": film, "sources": clips })),
    ] {
        for out in [clips.join("job"), deep.clone(), clips.join("..").join("clips").join("job")] {
            let r = job(preset, &out, config.clone());
            assert!(r["error"].as_str().is_some_and(|e| e.contains("holds the footage")), "{preset}: {r}");
        }
        // Another program may call the job itself instead of starting this one.
        let run = media_read::JOBS.iter().find(|j| j.0 == preset).unwrap().1;
        assert!(run(&clips, &config).is_err_and(|e| e.contains("holds the footage")));
        assert_eq!(std::fs::read_dir(&clips).unwrap().count(), before, "{preset} left something behind");
    }
    // Refused for another reason, these used to leave an empty folder.
    let empty = d.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    for (preset, config) in [
        ("text", json!({ "file": d.path().join("gone.mp4") })),
        ("text", json!({ "file": notes })),
        ("slate", json!({ "files": [d.path().join("gone.mp4")] })),
        ("rebuild", json!({ "reference": d.path().join("gone.mp4"), "sources": [clip] })),
        ("rebuild", json!({ "reference": notes, "sources": [clip] })),
        ("rebuild", json!({ "reference": film, "sources": empty })),
    ] {
        let out = d.path().join("refused");
        let r = job(preset, &out, config);
        assert!(r["error"].is_string() && !out.exists(), "{preset}: {r}");
    }
    finds(&job("rebuild", &d.path().join("out"), json!({ "reference": film, "sources": [clip], "read_titles": false })), 160, 1);
}
