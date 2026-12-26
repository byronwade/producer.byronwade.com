//! Every kind of file must give each picture its own matte, and nothing already on disk may change.
mod common;
#[path = "common/clips.rs"]
mod clips;
use clips::*;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

#[test]
fn a_still_inside_the_job_folder_is_not_overwritten_by_its_own_matte() {
    let d = Dir::new("rv-source");
    let folder = d.path().join("job/matte");
    std::fs::create_dir_all(&folder).unwrap();
    let src = folder.join("matte-000001.png");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180", "-frames:v", "1", "-update", "1"], &src);
    let before = std::fs::read(&src).unwrap();
    let r = job("mask", &d.path().join("job"), json!({"file": src, "shape": oval(), "follow": "none", "matte": "png8"}));
    assert!(std::fs::read(&src).unwrap() == before, "the person's own picture was replaced; result says original_preserved = {}", r["original_preserved"]);
}

#[test]
fn files_already_in_the_job_folder_are_kept() {
    let d = Dir::new("rv-keep");
    let src = clip(&d);
    let mut gone = Vec::new();
    for (name, config) in [
        ("keyframes.json", json!({"file": src, "shape": oval(), "follow": "none"})),
        ("matte/matte-000001.png", json!({"file": src, "shape": oval(), "follow": "none", "matte": "png8"})),
    ] {
        let out = d.path().join(name.replace('/', "_"));
        let mine = out.join(name);
        std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
        std::fs::write(&mine, "mine").unwrap();
        job("mask", &out, config);
        if std::fs::read(&mine).unwrap() != b"mine" {
            gone.push(name);
        }
    }
    assert!(gone.is_empty(), "overwritten: {gone:?}");
}

#[test]
fn a_percent_sign_in_the_folder_name_works() {
    let d = Dir::new("rv-percent");
    let src = clip(&d);
    let r = job("mask", &d.path().join("100% done"), json!({"file": src, "shape": oval(), "follow": "none", "matte": "png8"}));
    assert!(r["error"].is_null(), "{r}");
}

/// Camcorders and stream recordings. A part of the clip must show that part.
#[test]
fn a_part_of_a_transport_stream_lines_up() {
    let d = Dir::new("rv-ts");
    let mut off = Vec::new();
    for kind in ["mp4", "ts"] {
        let src = d.path().join(format!("clip.{kind}"));
        square(&src, 200, 1, &["-c:v", "libx264", "-g", "60", "-crf", "15", "-pix_fmt", "yuv420p"]);
        let (a, b) = (70, 100);
        let r = ok("object", &d.path().join(kind), json!({"file": src, "start": (a as f64 - 0.5) / 30., "end": (b as f64 - 0.5) / 30.,
            "select": {"box": {"x": 60. / W as f64, "y": 105. / H as f64, "width": 230. / W as f64, "height": 150. / H as f64}}}));
        let m = matte(&r);
        off.push((kind, left(&m[15]).unwrap() - (40 + a + 15)));
    }
    assert!(off.iter().all(|o| o.1.abs() < 5), "pixels off: {off:?}");
}

#[test]
fn a_transport_stream_with_a_late_keyframe_can_be_read() {
    let d = Dir::new("rv-tskey");
    let src = d.path().join("clip.ts");
    square(&src, 120, 3, &["-c:v", "libx264", "-g", "60", "-crf", "15", "-pix_fmt", "yuv420p"]);
    let mut shape = square_at(100, 3);
    shape["time"] = json!(100. / 30.);
    let r = job("mask", &d.path().join("a"), json!({"file": src, "shape": shape}));
    assert!(r["error"].is_null(), "{r}");
}

/// AVI and MPEG files do not give every packet a display time.
#[test]
fn every_frame_of_older_containers_is_used() {
    let d = Dir::new("rv-old");
    let mut said = Vec::new();
    for (name, flags) in [
        ("xvid.avi", vec!["-c:v", "mpeg4", "-q:v", "2", "-bf", "2"]),
        ("h264.avi", vec!["-c:v", "libx264", "-bf", "2", "-pix_fmt", "yuv420p"]),
        ("old.mpg", vec!["-c:v", "mpeg2video", "-q:v", "2", "-bf", "2"]),
    ] {
        let src = d.path().join(name);
        square(&src, 60, 6, &flags);
        let r = job("mask", &d.path().join(name.replace('.', "_")), json!({"file": src, "shape": square_at(0, 6), "follow": "none"}));
        if r["frames"] != 60 {
            said.push(format!("{name}: {} frames of 60, error {}", r["frames"], r["error"]));
        }
    }
    assert!(said.is_empty(), "{said:#?}");
}

#[test]
fn one_damaged_frame_does_not_shift_every_later_matte() {
    let d = Dir::new("rv-damage");
    let (good, bad) = (d.path().join("good.mp4"), d.path().join("bad.mp4"));
    square(&good, 60, 6, &["-c:v", "libx264", "-crf", "15", "-g", "1", "-pix_fmt", "yuv420p"]);
    let out = Command::new("ffprobe").args(["-v", "error", "-show_entries", "packet=pos,size", "-of", "csv=p=0"]).arg(&good).output().unwrap();
    let line = String::from_utf8(out.stdout).unwrap().lines().nth(20).unwrap().to_string();
    let n: Vec<usize> = line.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let (size, pos) = (n[0], n[1]);
    let mut bytes = std::fs::read(&good).unwrap();
    bytes[pos..pos + size].fill(0);
    std::fs::write(&bad, bytes).unwrap();
    let r = ok("mask", &d.path().join("a"), json!({"file": bad, "shape": square_at(0, 6), "follow": "position", "feather": 0}));
    let m = matte(&r);
    let off: Vec<(usize, i64)> = (22..60).filter_map(|i| Some((i, left(&m[i])? - (40 + i as i64 * 6)))).filter(|o| o.1.abs() > 2).collect();
    assert!(off.is_empty(), "{} of 38 later frames are off, first {:?}; notes {}", off.len(), off.first(), r["notes"]);
}

/// 15 frames a second with two missing. An editor shows the newest matte frame at or before the picture's time.
#[test]
fn slow_uneven_video_gets_the_right_matte_by_time() {
    let d = Dir::new("rv-slow");
    let src = d.path().join("slow.mp4");
    square(&src, 80, 6, &["-vf", "select=not(mod(n\\,2))*not(eq(n\\,40)+eq(n\\,44))", "-fps_mode", "vfr", "-c:v", "libx264", "-crf", "15", "-pix_fmt", "yuv420p"]);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": square_at(0, 6), "follow": "position", "feather": 0}));
    let m = matte(&r);
    let (a, b) = r["matte"]["frame_rate"].as_str().unwrap().split_once('/').unwrap();
    let rate = a.parse::<f64>().unwrap() / b.parse::<f64>().unwrap();
    let wrong: Vec<(usize, i64)> = (0..80).step_by(2).filter(|i| ![40, 44].contains(i))
        .map(|i| (i, left(&m[((i as f64 / 30. + 0.002) * rate) as usize]).unwrap() - (40 + i as i64 * 6))).filter(|o| o.1.abs() > 3).collect();
    assert!(wrong.is_empty(), "{} of 38 frames get the matte of another frame at {rate:.3} a second: {wrong:?}", wrong.len());
}

/// The left edge at each source frame, by the newest matte frame at or before each picture's own time.
fn lefts_by_time(src: &Path, r: &Value, from: f64) -> Vec<i64> {
    let out = Command::new("ffprobe").args(["-v", "error", "-show_entries", "packet=pts_time", "-of", "csv=p=0"]).arg(src).output().unwrap();
    let mut t: Vec<f64> = String::from_utf8(out.stdout).unwrap().lines().filter_map(|l| l.trim_matches(',').parse().ok()).collect();
    t.sort_by(f64::total_cmp);
    let (a, b) = r["matte"]["frame_rate"].as_str().unwrap().split_once('/').unwrap();
    let rate = a.parse::<f64>().unwrap() / b.parse::<f64>().unwrap();
    let m = matte(r);
    t.iter().filter(|v| **v >= from).map(|v| left(&m[((v - from) * rate + 0.01) as usize]).unwrap_or(-1000)).collect()
}

#[test]
fn shaky_frame_times_get_the_right_matte() {
    let d = Dir::new("shaky");
    let src = d.path().join("shaky.mp4");
    // Every frame up to 10 ms late, as from a phone.
    square(&src, 80, 6, &["-vf", "settb=1/90000,setpts=N*3000+floor(random(1)*900)", "-fps_mode", "passthrough", "-enc_time_base", "1/90000",
        "-video_track_timescale", "90000", "-c:v", "libx264", "-crf", "15", "-pix_fmt", "yuv420p"]);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": square_at(0, 6), "follow": "position", "feather": 0, "matte": "video8"}));
    assert_eq!(r["matte"]["even_frame_times"], false);
    let got = lefts_by_time(&src, &r, r["start"].as_f64().unwrap());
    let wrong: Vec<_> = got.iter().enumerate().filter(|(i, l)| (*l - (40 + *i as i64 * 6)).abs() > 3).collect();
    println!("shaky times: {} of {} pictures with another picture's matte, at {}", wrong.len(), got.len(), r["matte"]["frame_rate"]);
    assert!(got.len() >= 79 && wrong.is_empty(), "{wrong:?}");
}

/// Stream recordings often have a keyframe only every ten seconds.
#[test]
fn a_late_part_of_a_transport_stream_with_rare_keyframes() {
    let d = Dir::new("rare");
    let src = d.path().join("rare.ts");
    square(&src, 330, 1, &["-c:v", "libx264", "-g", "300", "-sc_threshold", "0", "-crf", "15", "-pix_fmt", "yuv420p"]);
    // Drawn on the last frame, so it is read backward too, across the keyframe at 10 seconds.
    let mut shape = square_at(315, 1);
    shape["time"] = json!(315. / 30.);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": shape, "start": 239.5 / 30., "end": 315.5 / 30., "follow": "position", "feather": 0, "matte": "video8"}));
    let m = matte(&r);
    let worst = m.iter().enumerate().map(|(k, m)| (left(m).unwrap_or(-999) - (40 + 240 + k as i64)).abs()).max().unwrap();
    println!("rare keyframes: {} frames, worst {worst} px", m.len());
    assert!(m.len() == 76 && worst <= 1);
}

/// One keyframe in the whole file, and a file that has to be read from the top.
#[test]
fn following_far_backward_needs_no_repeated_decoding() {
    let d = Dir::new("far");
    for (name, flags) in [("one.mp4", vec!["-c:v", "libx264", "-g", "9999", "-sc_threshold", "0", "-crf", "15", "-pix_fmt", "yuv420p"]),
        ("top.avi", vec!["-c:v", "mpeg4", "-q:v", "2", "-bf", "2"])] {
        let src = d.path().join(name);
        square(&src, 400, 1, &flags);
        let mut shape = square_at(399, 1);
        shape["time"] = json!(399. / 30.);
        let out = d.path().join(name.replace('.', "_"));
        let r = ok("mask", &out, json!({"file": src, "shape": shape, "follow": "position", "feather": 0, "matte": "video8"}));
        let m = matte(&r);
        let worst = m.iter().enumerate().map(|(k, m)| (left(m).unwrap_or(-999) - (40 + k as i64)).abs()).max().unwrap();
        println!("{name}: {} frames, worst {worst} px", m.len());
        assert!(m.len() == 400 && worst <= 1);
        // The working copy is gone again.
        let mut left: Vec<_> = std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["keyframes.json", "matte.mov", "receipt.json"]);
    }
}

#[test]
fn a_file_changed_during_the_job_is_reported() {
    let d = Dir::new("touched");
    let src = d.path().join("clip.mp4");
    square(&src, 60, 3, &["-c:v", "libx264", "-pix_fmt", "yuv420p"]);
    let info = media_matte::video::open(&src, 0., None).unwrap();
    assert!(info.untouched());
    std::fs::OpenOptions::new().write(true).open(&src).unwrap().set_len(10).unwrap();
    assert!(!info.untouched());
}
