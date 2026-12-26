//! Reads text drawn over moving, compressed footage and compares it letter by letter.
#![cfg(windows)]
mod common;
use common::*;
use serde_json::{json, Value};

/// Busy moving footage with no letters in it.
const SCENE: &str = "gradients=s=160x90:r=30:c0=0x203040:c1=0x708060:c2=0x504030:n=3:speed=0.02:seed=7,scale=1280:720,noise=alls=12:allf=t";

struct Caption {
    text: &'static str,
    font: &'static str,
    size: u32,
    color: &'static str,
    more: &'static str,
}

/// Every caption is on screen for one second. Returns what was read for each.
fn read(captions: &[Caption]) -> Vec<Value> {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("captions.mp4");
    let filter = captions.iter().enumerate().map(|(i, c)| {
        draw(c.font, c.size, c.color, "(w-tw)/2", "h*0.75", c.text, &format!("{}:enable='between(t,{i},{i}.99)'", c.more))
    }).collect::<Vec<_>>().join(",");
    let source = format!("{},trim=duration={}", SCENE.replace("r=30", "r=4"), captions.len());
    ffmpeg(&["-f", "lavfi", "-i", &source, "-vf", &filter, "-c:v", "libx264", "-crf", "23", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &file);
    let r = job("text", &away().path().join("out"), json!({ "file": file, "every": 1, "from": 0.5, "minimum_confidence": 0 }));
    let list = r["text"].as_array().unwrap_or_else(|| panic!("{r}"));
    (0..captions.len()).map(|i| {
        let here: Vec<&Value> = list.iter().filter(|t| (t["time"].as_f64().unwrap() - i as f64 - 0.5).abs() < 0.3).collect();
        let text: Vec<&str> = here.iter().map(|t| t["text"].as_str().unwrap()).collect();
        let sure = here.iter().map(|t| t["confidence"].as_f64().unwrap()).fold(1., f64::min);
        json!({ "text": text.join(" "), "confidence": if here.is_empty() { 0. } else { sure } })
    }).collect()
}

fn score(name: &str, captions: &[Caption]) -> f64 {
    let (mut wrong, mut total) = (0, 0);
    let mut bands = [(0, 0); 2];
    for (c, got) in captions.iter().zip(read(captions)) {
        let text = got["text"].as_str().unwrap();
        let off = distance(c.text, text).min(c.text.chars().count());
        (wrong, total) = (wrong + off, total + c.text.chars().count());
        let sure = got["confidence"].as_f64().unwrap();
        let band = &mut bands[(sure >= 0.9) as usize];
        *band = (band.0 + off, band.1 + c.text.chars().count());
        println!("  {off:2} wrong  {sure:.2}  {} {}  {:?} -> {text:?}", c.font, c.size, c.text);
    }
    let share = |b: (usize, usize)| 100. * (1. - b.0 as f64 / b.1.max(1) as f64);
    println!("{name}: {:.1}% of {total} letters right. Where confidence was 0.9 or more: {:.1}% of {}. Below: {:.1}% of {}",
        share((wrong, total)), share(bands[1]), bands[1].1, share(bands[0]), bands[0].1);
    share((wrong, total))
}

const PLAIN: &str = "";
const EDGE: &str = ":borderw=3:bordercolor=black";
const BACK: &str = ":box=1:boxcolor=black@0.6:boxborderw=12";

#[test]
fn printed_overlays() {
    let c = |text, font, size, color, more| Caption { text, font, size, color, more };
    let share = score("printed overlays", &[
        c("How I built a tiny house", "arialbd.ttf", 64, "white", EDGE),
        c("Maria Lopez, Marine Biologist", "arial.ttf", 40, "white", BACK),
        c("SUBSCRIBE FOR MORE", "impact.ttf", 90, "yellow", EDGE),
        c("Lisbon, Portugal 6:45 AM", "arial.ttf", 34, "white", PLAIN),
        c("Step 3: Tighten the 10 mm bolt", "consola.ttf", 40, "white", BACK),
        c("Episode 12 - The Long Way Home", "georgiab.ttf", 56, "white", EDGE),
        c("www.example.com/plans", "arial.ttf", 30, "white", BACK),
        c("HIGH SCORE 48,250", "consolab.ttf", 60, "red", EDGE),
        c("Previously on Night Harbor", "timesi.ttf", 54, "white", PLAIN),
        c("Photo by J. Rivers, 1987", "arial.ttf", 24, "white", PLAIN),
    ]);
    assert!(share >= 95., "{share}");
}

/// Hard cases, reported but not held to the same bar.
#[test]
fn small_and_handwritten_overlays() {
    let c = |text, font, size, color, more| Caption { text, font, size, color, more };
    score("small and handwritten", &[
        c("Tiny legal line at the bottom", "arial.ttf", 14, "white", PLAIN),
        c("Results may vary by region", "arial.ttf", 18, "white", PLAIN),
        c("Dear diary, day 14", "segoepr.ttf", 54, "white", EDGE),
        c("Meet me at the pier", "segoeprb.ttf", 54, "white", EDGE),
        c("Red on blue is hard", "arialbd.ttf", 48, "0xE02020", ":box=1:boxcolor=0x2040E0:boxborderw=14"),
        c("Faint words in the fog", "arial.ttf", 44, "white@0.25", PLAIN),
    ]);
}

#[test]
fn times_boxes_and_frames_are_right() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("clip.mov");
    let filter = draw("arialbd.ttf", 60, "white", "200", "500", "Harbor at dawn", ":borderw=3:enable='between(n,60,149)'");
    ffmpeg(&["-f", "lavfi", "-i", &format!("{SCENE},trim=duration=8"), "-vf", &filter, "-timecode", "10:00:00:00",
        "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &file);
    let r = job("text", &away().path().join("out"), json!({ "file": file, "every": 0.1 }));
    let list = r["text"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{r}");
    let t = &list[0];
    let (start, end, frame) = (t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap(), t["frame"].as_i64().unwrap());
    println!("on screen 2.000 to 4.967, read {start} to {end}, best frame {frame} {}", t["timecode"]);
    assert!((start - 2.).abs() <= 0.1 && (end - 4.967).abs() <= 0.1);
    assert!((60..150).contains(&frame), "the frame named must show the words");
    assert_eq!(t["timecode"], format!("10:00:{:02}:{:02}", frame / 30, frame % 30));
    // The box must sit on the words: x from 200, the letters somewhere in y 500 to 570.
    let b: Vec<f64> = t["box"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((b[0] * 1280. - 200.).abs() < 12. && b[1] * 720. > 495. && (b[1] + b[3]) * 720. < 575., "{b:?}");

    // Check the named frame by itself, from a still taken with another tool.
    let still = d.path().join("still.png");
    ffmpeg(&["-i", file.to_str().unwrap(), "-vf", &format!("select=eq(n\\,{frame})"), "-frames:v", "1"], &still);
    let r = job("text", &away().path().join("still"), json!({ "file": still }));
    assert_eq!(r["text"][0]["text"], "Harbor at dawn", "{r}");
}

#[test]
fn footage_without_text_gives_nothing() {
    let d = tempfile::tempdir().unwrap();
    for (i, source) in [SCENE, "mandelbrot=s=640x360:r=4:start_scale=0.4,scale=1280:720", "cellauto=s=1280x720:r=4:rule=110", "life=s=320x180:r=4:mold=10:ratio=0.2:death_color=0x404040,scale=1280:720"].iter().enumerate() {
        let file = d.path().join(format!("{i}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", &format!("{source},trim=duration=4"), "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"], &file);
        let r = job("text", &away().path().join(format!("out{i}")), json!({ "file": file, "every": 0.5 }));
        println!("control {i}: {}", r["text"]);
        assert_eq!(r["text"], json!([]), "{source}");
    }
}

#[test]
fn bad_settings_are_explained() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=gray:s=320x180:d=1", "-pix_fmt", "yuv420p"], &file);
    let sound = d.path().join("a.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1"], &sound);
    for (i, (config, says)) in [
        (json!({ "file": "missing.mp4" }), "absolute local path"),
        (json!({ "file": sound }), "no picture"),
        (json!({ "file": file, "language": "fr-FR" }), "Installed: en-US"),
        (json!({ "file": file, "region": [0.5, 0.5, 0.9, 0.9] }), "region must be"),
        (json!({ "file": file, "from": 5 }), "after the end"),
        (json!({ "file": file, "every": "often" }), "every must be"),
        (json!({ "file": file, "region": ["a", 0, 0, 1, 1] }), "region must be"),
        (json!({ "file": file, "region": [0, 0, 1, 1, 1] }), "region must be"),
        (json!({ "file": file, "evry": 9 }), "Unknown setting: evry"),
    ].into_iter().enumerate() {
        let r = job("text", &away().path().join(format!("o{i}")), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(says)), "{says}: {r}");
    }
}

/// The picture often starts later than the sound. A player counts from the start of the file.
#[test]
fn times_match_the_player_when_the_picture_starts_late() {
    let d = folder();
    let file = d.path().join("late.mp4");
    let picture = format!("color=gray:s=640x360:r=30:d=6,{}", draw("arialbd.ttf", 50, "white", "60", "150", "Harbor at dawn", ":enable='between(t,3,4)'"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=8", "-itsoffset", "2", "-f", "lavfi", "-i", &picture, "-map", "0:a", "-map", "1:v", "-pix_fmt", "yuv420p"], &file);
    let r = job("text", &away().path().join("out"), json!({ "file": file, "every": 0.1 }));
    let t = &r["text"][0];
    // Three seconds after the first picture is frame 90 at the earliest.
    assert!((90..=120).contains(&t["frame"].as_i64().unwrap()) && t["timecode"].as_str().unwrap().starts_with("00:00:0"), "{t}");
    let start = t["start"].as_f64().unwrap();
    assert!((start - 5.).abs() < 0.15, "a player shows the words from 5.0 s, not {start}");
}

/// A phone slows its frame rate in poor light. The named frame must still show the words.
#[test]
fn frame_numbers_are_right_when_the_frame_rate_changes() {
    let d = folder();
    let file = d.path().join("phone.mp4");
    let filter = format!("{},select='gte(t,5)+not(mod(n,6))'", draw("arialbd.ttf", 50, "white", "60", "150", "Harbor at dawn", ":enable='between(t,7,7.5)'"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=60:d=10,eq=brightness=-0.4:contrast=0.3", "-vf", &filter, "-fps_mode", "vfr", "-pix_fmt", "yuv420p"], &file);
    let r = job("text", &away().path().join("out"), json!({ "file": file, "every": 0.1 }));
    let t = r["text"].as_array().unwrap().iter().find(|t| t["text"] == "Harbor at dawn").unwrap_or_else(|| panic!("{r}"));
    let frame = t["frame"].as_i64().unwrap();
    println!("on screen on frames 170 to 200, named frame {frame} at {} {}", t["time"], t["timecode"]);
    assert!((170..=200).contains(&frame) && r["frame_rate_varies"] == true);
    assert!(t["timecode"].as_str().unwrap().starts_with("00:00:07:"));
    let still = d.path().join("still.png");
    ffmpeg(&["-i", file.to_str().unwrap(), "-vf", &format!("select=eq(n\\,{frame})"), "-frames:v", "1"], &still);
    let r = job("text", &away().path().join("still"), json!({ "file": still }));
    // Reading a still can lose a space. Only the frame is in question here.
    assert!(r["text"].as_array().unwrap().iter().any(|t| t["text"].as_str().unwrap().replace(' ', "") == "Harboratdawn"), "{r}");
}

#[test]
fn an_incomplete_clip_is_reported() {
    let d = folder();
    let whole = d.path().join("whole.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=14", "-movflags", "+faststart", "-pix_fmt", "yuv420p"], &whole);
    let bytes = std::fs::read(&whole).unwrap();
    let part = d.path().join("part.mp4");
    std::fs::write(&part, &bytes[..bytes.len() * 4 / 10]).unwrap();
    let ask = |n: &str, c: Value| job("text", &away().path().join(n), c);
    assert_eq!(ask("whole", json!({ "file": whole }))["warnings"], json!([]));
    let r = ask("part", json!({ "file": part }));
    println!("{}", r["warnings"]);
    assert!(r["warnings"][0].as_str().unwrap().contains("incomplete"));
    // Matroska states no picture length, so there the log is what tells.
    let (mkv, cut) = (d.path().join("whole.mkv"), d.path().join("cut.mkv"));
    ffmpeg(&["-i", whole.to_str().unwrap(), "-c", "copy"], &mkv);
    let bytes = std::fs::read(&mkv).unwrap();
    std::fs::write(&cut, &bytes[..bytes.len() * 4 / 10]).unwrap();
    assert!(ask("cut", json!({ "file": cut }))["warnings"][0].as_str().unwrap().contains("incomplete"));
    // Sound that runs on after the picture is not a missing picture.
    for kind in ["flv", "ts", "mkv", "mp4"] {
        let long = d.path().join(format!("long.{kind}"));
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=5", "-f", "lavfi", "-i", "sine=d=11", "-c:v", "libx264", "-c:a", "aac", "-pix_fmt", "yuv420p"], &long);
        assert_eq!(ask(kind, json!({ "file": long }))["warnings"], json!([]), "{kind}");
    }
    // A cut-off AVI states a rate of 600.
    let (avi, cut) = (d.path().join("whole.avi"), d.path().join("cut.avi"));
    ffmpeg(&["-i", whole.to_str().unwrap(), "-c:v", "mpeg4"], &avi);
    let bytes = std::fs::read(&avi).unwrap();
    std::fs::write(&cut, &bytes[..bytes.len() * 4 / 10]).unwrap();
    assert_eq!(ask("avi", json!({ "file": cut }))["frame_rate"], 30.0);
    // The part that is there can be read without a warning, and the part that is not cannot be read at all.
    assert_eq!(ask("start", json!({ "file": part, "to": 3 }))["warnings"], json!([]));
    assert!(ask("end", json!({ "file": part, "from": 10 }))["error"].as_str().unwrap().contains("incomplete"));
}
