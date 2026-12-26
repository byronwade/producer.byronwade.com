//! Finding the right frames of a shot in all kinds of files, and lists with bad shots in them.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

/// Dark for the first half, then normal.
fn two_halves(seconds: u32) -> String {
    format!("testsrc2=s=320x180:r=10:d={seconds},lutrgb=r='val*0.3':g='val*0.3':b='val*0.3':enable='lt(t,{})'", seconds / 2)
}

/// Screen recordings and slide shows hold one frame for seconds. The shot is that frame, not the next one.
#[test]
fn a_held_frame_is_not_mistaken_for_the_next_shot() {
    let d = tempfile::tempdir().unwrap();
    let (held, even) = (d.path().join("held.mp4"), d.path().join("even.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", &two_halves(12), "-vf", "select='eq(n,0)+eq(n,60)+eq(n,119)'", "-fps_mode", "vfr", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &held);
    ffmpeg(&["-i", held.to_str().unwrap(), "-r", "10"], &even);
    let level = |name: &str, f: &Path| job("auto_color", &d.path().join(name), json!({"file": f, "start": 0, "end": 6}))["shots"][0]["measured"]["average_level"].as_f64().unwrap();
    let (even, held) = (level("e", &even), level("h", &held));
    println!("the same dark shot: constant rate {even}, held frame {held}");
    assert!((held / even - 1.).abs() < 0.2);
}

/// A raw stream has no length in it. It is still a video, so `start` has to count or be refused.
#[test]
fn a_video_without_a_length_is_not_a_still() {
    let d = tempfile::tempdir().unwrap();
    let (mp4, raw) = (d.path().join("a.mp4"), d.path().join("a.h264"));
    ffmpeg(&["-f", "lavfi", "-i", &two_halves(8), "-c:v", "libx264", "-g", "10", "-pix_fmt", "yuv420p"], &mp4);
    ffmpeg(&["-i", mp4.to_str().unwrap(), "-c", "copy"], &raw);
    let run = |name: &str, f: &Path| job("auto_color", &d.path().join(name), json!({"file": f, "start": 4.5, "end": 8}));
    let (good, bad) = (run("m", &mp4), run("r", &raw));
    println!("bright half: mp4 {}, raw {} {}", good["shots"][0]["measured"]["average_level"], bad["shots"][0]["measured"]["average_level"], bad["error"]);
    let level = |r: &Value| r["shots"][0]["measured"]["average_level"].as_f64();
    assert!(bad["error"].is_string() || (level(&bad).unwrap() / level(&good).unwrap() - 1.).abs() < 0.2);
}

/// FFmpeg reads %03d in a picture's name as a number pattern and opens another file.
#[test]
fn a_percent_sign_in_a_name_opens_that_file() {
    let d = tempfile::tempdir().unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "color=0x202020:s=64x64", "-frames:v", "1"], &d.path().join("shot001.png"));
    let (plain, odd) = (d.path().join("plain.png"), d.path().join("shot%03d.png"));
    ffmpeg(&["-f", "lavfi", "-i", "color=0xc0c0c0:s=64x64", "-frames:v", "1"], &plain);
    std::fs::copy(&plain, &odd).unwrap();
    let level = |name: &str, f: &Path| job("auto_color", &d.path().join(name), json!({"file": f}))["shots"][0]["measured"]["average_level"].as_f64().unwrap();
    let (want, got) = (level("p", &plain), level("o", &odd));
    println!("the same picture under two names: {want} and {got}");
    assert!((want - got).abs() < 0.01);
}

/// Real shot lists hold black gaps and one-frame shots. They should be flagged, not sink the rest.
#[test]
fn one_unreadable_shot_does_not_lose_the_others() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=10:d=6,lutrgb=r=0:g=0:b=0:enable='between(t,2,4)'", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &f);
    let mut lost = Vec::new();
    for (name, bad) in [("black", json!({"start": 2.2, "end": 3.8})), ("last frame", json!({"start": 5.95, "end": 6}))] {
        for preset in ["auto_color", "match_color", "look"] {
            let mut c = json!({"file": f, "shots": [{"start": 0, "end": 1.9}, bad, {"start": 4.2, "end": 5.9}]});
            if preset != "auto_color" { c["reference"] = json!({"file": f, "start": 0, "end": 1.9}); }
            let r = job(preset, &d.path().join(format!("{name} {preset}")), c);
            println!("{name}, {preset}: {}", r["error"]);
            if r["shots"].as_array().is_none_or(|s| s.len() != 3) { lost.push(format!("{name}, {preset}")); }
        }
    }
    assert!(lost.is_empty(), "{lost:?}");
}

#[test]
fn a_tiny_marked_area_gets_a_plain_answer() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=gray:s=160x90:r=10:d=1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &f);
    let r = job("auto_color", &d.path().join("o"), json!({"file": f, "gray": [0.1, 0.1, 0.005, 0.005]}));
    println!("{}", r["error"]);
    assert!(!r["error"].as_str().unwrap_or("").contains("Parsed_crop"), "{r}");
}

fn level(r: &Value, i: usize) -> f64 {
    r["shots"][i]["measured"]["average_level"].as_f64().unwrap_or_else(|| panic!("{r}"))
}

/// The bad shot says what is wrong and keeps the grade it had. A locked one needs no file at all.
#[test]
fn a_bad_shot_is_left_as_it_was() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.mp4");
    ffmpeg(&["-f", "lavfi", "-i", &two_halves(4), "-c:v", "libx264", "-pix_fmt", "yuv420p"], &f);
    let gone = d.path().join("gone.mp4");
    let grade = json!({"exposure": 0.3});
    for preset in ["auto_color", "match_color", "look"] {
        let mut c = json!({"shots": [{"file": gone, "locked": true, "grade": grade}, {"file": gone, "grade": grade}, {"file": f}, {"file": f, "start": 9}]});
        if preset != "auto_color" { c["reference"] = json!({"file": f}); }
        let r = job(preset, &d.path().join(preset), c);
        println!("{preset}: {} | {}", r["shots"][1]["warnings"], r["shots"][3]["error"]);
        assert!((0..2).all(|i| r["shots"][i]["grade"]["exposure"] == 0.3), "{r}");
        assert!(r["shots"][0]["error"].is_null() && r["shots"][2]["error"].is_null());
        assert!(r["shots"][1]["error"].as_str().unwrap().contains("existing") && codes(&r["shots"][1]) == ["not_measured"]);
        assert!(r["shots"][3]["error"].as_str().unwrap().contains("after the end"));
    }
    // With nothing left to show, the job itself fails.
    let r = job("auto_color", &d.path().join("none"), json!({"shots": [{"file": gone}, {"file": gone}, {"file": f, "locked": true}]}));
    assert!(r["error"].as_str().is_some_and(|e| e.starts_with("Shot 1:") && e.contains("existing")), "{r}");
}

/// Sound from the start, a picture from 10 to 15 seconds, dark for its first half.
#[test]
fn a_late_picture_is_found() {
    let d = tempfile::tempdir().unwrap();
    for kind in ["mp4", "mkv"] {
        let f = d.path().join(format!("late.{kind}"));
        ffmpeg(&["-f", "lavfi", "-i", &two_halves(6), "-f", "lavfi", "-i", "sine=d=20", "-filter_complex", "[0:v]setpts=PTS+10/TB[v]", "-map", "[v]", "-map", "1:a", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-fps_mode", "passthrough"], &f);
        let r = job("auto_color", &d.path().join(kind), json!({"file": f, "shots": [{"start": 10.5, "end": 12.5}, {"start": 13.5, "end": 15.5}, {}, {"start": 2, "end": 8}]}));
        println!("{kind}: dark {} bright {} whole {} | {}", level(&r, 0), level(&r, 1), level(&r, 2), r["shots"][3]["error"]);
        assert!(level(&r, 1) > 5. * level(&r, 0));
        let message = r["shots"][2]["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "light_changes").unwrap()["message"].as_str().unwrap().to_owned();
        assert!(message.contains("near 13.0"), "{message}");
        assert!(r["shots"][3]["error"].as_str().unwrap().contains("only begins at 10.0"));
    }
}

/// A transport stream has no index, and a seek in it can land after the wanted time.
#[test]
fn a_stream_without_an_index_is_read_at_the_right_times() {
    let d = tempfile::tempdir().unwrap();
    let (mp4, ts) = (d.path().join("a.mp4"), d.path().join("a.ts"));
    ffmpeg(&["-f", "lavfi", "-i", &two_halves(40), "-c:v", "libx264", "-sc_threshold", "0", "-g", "70", "-pix_fmt", "yuv420p"], &mp4);
    ffmpeg(&["-i", mp4.to_str().unwrap(), "-c", "copy"], &ts);
    // The cut at 20 seconds lies between keyframes at 14 and 21.
    let shots = json!([{"start": 0, "end": 20}, {"start": 18, "end": 20}, {"start": 20, "end": 21}, {"start": 20, "end": 40}]);
    let run = |name: &str, f: &Path| job("auto_color", &d.path().join(name), json!({"file": f, "shots": shots}));
    let (a, b) = (run("m", &mp4), run("t", &ts));
    for i in 0..4 {
        println!("shot {i}: mp4 {}, ts {}", level(&a, i), level(&b, i));
        assert!((level(&b, i) / level(&a, i) - 1.).abs() < 0.1);
    }
    assert!(level(&a, 2) > 5. * level(&a, 1));
}

/// The before and after picture shows the shot too, not the frame that comes after a held one.
#[test]
fn a_preview_shows_the_held_frame() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("held.mp4");
    ffmpeg(&["-f", "lavfi", "-i", &two_halves(12), "-vf", "select='eq(n,0)+eq(n,60)+eq(n,119)'", "-fps_mode", "vfr", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &f);
    let out = d.path().join("o");
    let r = job("auto_color", &out, json!({"file": f, "start": 0, "end": 6, "preview": true}));
    let picture = out.join(r["shots"][0]["preview"].as_str().unwrap_or_else(|| panic!("{r}")));
    let px = graded(&picture, 0., None, None);
    let mean = |px: &[Rgb], wide: usize| px.chunks(W).flat_map(|row| &row[..wide]).map(|c| c[1]).sum::<f64>() / (wide * H) as f64;
    let (shown, dark, bright) = (mean(&px, W / 2), mean(&graded(&f, 0., None, None), W), mean(&graded(&f, 6., None, None), W));
    println!("before half of the preview {shown:.3}, dark frame {dark:.3}, bright frame {bright:.3}");
    assert!((shown - dark).abs() < 0.02 && bright > 2. * dark);
}

#[test]
fn an_area_must_be_four_numbers() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.png");
    ffmpeg(&["-f", "lavfi", "-i", "color=gray:s=160x90", "-frames:v", "1"], &f);
    for (i, area) in [json!([0.1, null, "x", 0.1, 0.05, 0.05]), json!([0.1, 0.1, 0.2, "0.2"]), json!([0.1, 0.1, 0.2])].into_iter().enumerate() {
        let r = job("auto_color", &d.path().join(format!("{i}")), json!({"file": f, "gray": area}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains("Mark an area")), "{r}");
    }
}

/// Still pictures of every usual kind, with no time in them.
#[test]
fn stills_are_read() {
    let d = tempfile::tempdir().unwrap();
    for (i, kind) in ["png", "jpg", "webp", "avif", "gif", "bmp", "tiff"].into_iter().enumerate() {
        let f = d.path().join(format!("a.{kind}"));
        ffmpeg(&["-f", "lavfi", "-i", "color=0xc0c0c0:s=64x64", "-frames:v", "1"], &f);
        let r = job("auto_color", &d.path().join(format!("{i}")), json!({"file": f}));
        println!("{kind}: {} {}", r["shots"][0]["measured"]["average_level"], r["error"]);
        assert!((level(&r, 0) - 0.527).abs() < 0.02, "{r}");
    }
}

#[test]
fn settings_without_names_get_a_plain_answer() {
    let d = tempfile::tempdir().unwrap();
    for preset in ["auto_color", "match_color", "look"] {
        for (i, c) in [json!([]), json!("x"), json!(5), json!(true), Value::Null, json!([{"file": "a"}])].into_iter().enumerate() {
            let r = job(preset, &d.path().join(format!("{preset}{i}")), c);
            assert_eq!(r["error"], "Give the settings by name, such as file or shots", "{preset} {i}");
        }
    }
}
