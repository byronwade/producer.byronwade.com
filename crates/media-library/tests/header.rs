//! What Studio reads from a header itself must be what ffprobe says, and anything it is not sure of must go to ffprobe.
mod common;
use common::*;
use media_library::header::{self, Header};
use serde_json::Value;
use std::{fs, path::{Path, PathBuf}, process::Command};

fn ffprobe(path: &Path) -> Value {
    let out = Command::new("ffprobe").args(["-v", "error", "-show_format", "-show_streams", "-of", "json"]).arg(path).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_default()
}

/// Everything that differs, in words.
fn differences(h: &Header, v: &Value) -> Vec<String> {
    let empty = vec![];
    let streams = v["streams"].as_array().unwrap_or(&empty);
    let of = |kind: &str| streams.iter().filter(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1).collect::<Vec<_>>();
    let (videos, sounds) = (of("video"), of("audio"));
    let (none, number) = (Value::Null, |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok()));
    let (picture, sound) = (videos.first().copied().unwrap_or(&none), sounds.first().copied().unwrap_or(&none));
    let turned = picture["side_data_list"].as_array().into_iter().flatten().filter_map(|d| d["rotation"].as_f64()).any(|r| r.abs() == 90. || r.abs() == 270.);
    let (w, t) = (picture["width"].as_i64(), picture["height"].as_i64());
    let fps = picture["avg_frame_rate"].as_str().and_then(|r| r.split_once('/')).map(|(a, b)| a.parse::<f64>().unwrap() / b.parse::<f64>().unwrap());
    let mut out = Vec::new();
    let mut check = |what: &str, same: bool, mine: String, theirs: String| if !same { out.push(format!("{what}: {mine} but ffprobe says {theirs}")) };
    let close = |a: Option<f64>, b: Option<f64>, by: f64| match (a, b) { (Some(a), Some(b)) => (a - b).abs() <= by, (a, b) => a.is_none() && b.is_none() };
    let long = number(&v["format"]["duration"]);
    check("seconds", close(Some(h.seconds), long, 0.002), h.seconds.to_string(), format!("{long:?}"));
    let size = if turned { (t, w) } else { (w, t) };
    check("size", (h.width, h.height) == size, format!("{:?}", (h.width, h.height)), format!("{size:?}"));
    check("frames", close(h.fps, fps, 0.02), format!("{:?}", h.fps), format!("{fps:?}"));
    check("video", h.video == picture["codec_name"].as_str(), format!("{:?}", h.video), picture["codec_name"].to_string());
    check("audio", h.audio == sound["codec_name"].as_str(), format!("{:?}", h.audio), sound["codec_name"].to_string());
    check("channels", h.channels == sound["channels"].as_i64(), format!("{:?}", h.channels), sound["channels"].to_string());
    check("rate", h.rate.map(|r| r as f64) == number(&sound["sample_rate"]), format!("{:?}", h.rate), sound["sample_rate"].to_string());
    check("tracks", h.tracks == sounds.len() as i64, h.tracks.to_string(), sounds.len().to_string());
    let made = v["format"]["tags"]["creation_time"].as_str().map(|s| s[..19].to_owned());
    check("date", h.created.as_ref().map(|c| c[..19].to_owned()) == made, format!("{:?}", h.created), format!("{made:?}"));
    out
}

#[test]
fn headers_say_what_ffprobe_says() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    let made = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30000/1001:d=3", "-f", "lavfi", "-i", "sine=440:r=48000:d=3",
        "-map", "0", "-map", "1", "-map", "1", "-c:v", "ffv1", "-c:a", "pcm_s24le", "-ac", "2", "-threads", "2"]).arg(&source).status().unwrap();
    assert!(made.success());
    let one = "-map 0:v -map 0:a:0";
    // Whether Studio must read it itself, or must leave it to ffprobe.
    let cases = [
        ("plain.mp4", true, format!("{one} -c:v libx264 -preset ultrafast -c:a aac")),
        ("fast start.mp4", true, format!("{one} -c:v libx264 -preset ultrafast -c:a aac -movflags +faststart -metadata creation_time=2024-02-29T23:59:58Z")),
        ("two tracks.mov", true, "-map 0 -c:v libx264 -preset ultrafast -c:a aac -ac 6".into()),
        ("hevc.mp4", true, format!("{one} -c:v libx265 -preset ultrafast -x265-params log-level=error:pools=2 -tag:v hvc1 -c:a aac -ar 44100")),
        ("prores.mov", true, "-map 0:v -c:v prores_ks -profile:v 0".into()),
        ("cut.mp4", true, format!("{one} -ss 0.7 -c:v libx264 -preset ultrafast -c:a aac")),
        ("low rate.m4a", true, "-map 0:a:0 -c:a aac -ar 24000 -ac 1".into()),
        ("24.wav", true, "-map 0:a:0 -c:a pcm_s24le".into()),
        ("float.wav", true, "-map 0:a:0 -c:a pcm_f32le -ac 1 -ar 16000".into()),
        ("six.wav", true, "-map 0:a:0 -c:a pcm_s16le -ac 6".into()),
        ("pieces.mp4", false, format!("{one} -c:v libx264 -preset ultrafast -c:a aac -movflags frag_keyframe+empty_moov")),
        ("pcm.mov", false, format!("{one} -c:v libx264 -preset ultrafast -c:a pcm_s16le")),
        ("mp3.mp4", false, format!("{one} -c:v libx264 -preset ultrafast -c:a libmp3lame")),
        ("adpcm.wav", false, "-map 0:a:0 -c:a adpcm_ms".into()),
        ("broadcast.wav", false, "-map 0:a:0 -c:a pcm_s16le -write_bext 1 -metadata description=x -metadata origination_date=2020-01-01".into()),
        ("late sound.mp4", false, "-map 0:v -map 0:a:0 -af asetpts=PTS+0.5/TB -c:v libx264 -preset ultrafast -bf 0 -c:a aac".into()),
        ("matroska.mkv", false, format!("{one} -c copy")),
    ];
    for (name, reads, options) in &cases {
        let to = dir.path().join(name);
        convert(&source, &to, options);
        let found = header::read(&to);
        assert_eq!(found.is_some(), *reads, "{name}");
        if let Some(h) = found { assert_eq!(differences(&h, &ffprobe(&to)), Vec::<String>::new(), "{name}") }
    }
    let turned = dir.path().join("turned.mp4");
    assert!(Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-display_rotation", "90", "-i"]).arg(dir.path().join("plain.mp4")).args(["-c", "copy"]).arg(&turned).status().unwrap().success());
    let h = header::read(&turned).unwrap();
    assert!((h.width, h.height) == (Some(180), Some(320)) && differences(&h, &ffprobe(&turned)).is_empty(), "{h:?}");
    // Cut short, scrambled or empty: never a guess and never a crash.
    for name in ["plain.mp4", "fast start.mp4", "24.wav"] {
        let whole = fs::read(dir.path().join(name)).unwrap();
        let bad = dir.path().join(format!("bad {name}"));
        for cut in [0, 7, 30, 200, whole.len() / 2, whole.len() - 1] {
            fs::write(&bad, &whole[..cut]).unwrap();
            assert_eq!(header::read(&bad), None, "{name} cut at {cut}");
        }
        let mut r = Random(9);
        for _ in 0..300 {
            let mut data = whole.clone();
            for _ in 0..20 { let at = (r.next() * data.len() as f32) as usize; data[at.min(whole.len() - 1)] = (r.next() * 256.) as u8 }
            fs::write(&bad, data).unwrap();
            let _ = header::read(&bad);
        }
    }
}

/// Compare with ffprobe on every file in a folder. Run by hand: CORPUS=folder cargo test --test header -- --ignored --nocapture
#[test]
#[ignore = "needs a folder of media in CORPUS"]
fn headers_of_a_whole_folder() {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut open = vec![PathBuf::from(std::env::var("CORPUS").unwrap())];
    while let Some(folder) = open.pop() {
        for e in fs::read_dir(folder).into_iter().flatten().flatten() {
            if e.path().is_dir() { open.push(e.path()) } else { files.push(e.path()) }
        }
    }
    files.retain(|f| f.extension().and_then(|e| e.to_str()).is_some_and(|e| ["wav", "mp4", "mov", "m4v", "m4a"].contains(&e)));
    files.sort();
    let most = std::env::var("MOST").ok().and_then(|m| m.parse().ok()).unwrap_or(400);
    let step = (files.len() / most).max(1);
    let (mut read, mut left, mut wrong) = (0, 0, 0);
    for f in files.iter().step_by(step) {
        let Some(h) = header::read(f) else { left += 1; println!("left to ffprobe: {}", f.display()); continue };
        read += 1;
        let d = differences(&h, &ffprobe(f));
        if !d.is_empty() { wrong += 1; println!("{}: {d:?}", f.display()) }
    }
    println!("{} files, {read} read from the header, {left} left to ffprobe, {wrong} different", files.len());
    assert_eq!(wrong, 0);
}
