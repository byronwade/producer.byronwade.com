//! Fixtures with the frame number drawn as 16 black or white bars, and a reader that shares no code with the crate.
#![allow(dead_code)]
use serde_json::Value;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn ff(args: &[&str]) {
    let out = Command::new("ffmpeg").args(["-hide_banner", "-v", "error", "-y", "-threads", "2"]).args(args).output().unwrap();
    assert!(out.status.success(), "{args:?}\n{}", String::from_utf8_lossy(&out.stderr));
}

pub fn text(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// 640x360 numbered frames, with a click at every whole second from `sound_from`.
pub fn numbered(to: &Path, frames: u32, rate: &str, sound_from: f64, extra: &[&str]) {
    let clicks = "aevalsrc='0.8*sin(2*PI*1000*t)*lt(mod(t,1),0.02)*gte(t,0.1)':s=48000:d=5".replace(",1)", "\\,1)").replace(",0.", "\\,0.");
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-y", "-threads", "2", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "640x360", "-r", rate, "-i", "-"])
        .args(["-itsoffset", &sound_from.to_string(), "-f", "lavfi", "-i", &clicks, "-map", "0:v", "-map", "1:a"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-threads", "2"])
        .args(extra)
        .arg(to)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for n in 0..frames {
        let row: Vec<u8> = (0..640).map(|x| if n >> (x / 40) & 1 == 1 { 235 } else { 16 }).collect();
        pipe.write_all(&row.repeat(360)).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}

/// The number drawn in each decoded frame.
pub fn numbers(file: &Path) -> Vec<u32> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "2", "-noautorotate", "-i", text(file), "-map", "0:V:0", "-fps_mode", "passthrough"])
        .args(["-vf", "scale=16:1:flags=area", "-pix_fmt", "gray", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout.chunks(16).map(|row| row.iter().enumerate().map(|(b, v)| ((*v > 125) as u32) << b).sum()).collect()
}

/// (number drawn, seconds from the start of the file) for every decoded frame.
pub fn frames(file: &Path) -> Vec<(u32, f64)> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-threads", "1", "-select_streams", "V:0", "-show_entries", "frame=best_effort_timestamp_time", "-of", "csv=p=0", text(file)])
        .output()
        .unwrap();
    let start = probe(file)["format"]["start_time"].as_str().unwrap().parse::<f64>().unwrap();
    let times: Vec<f64> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter_map(|l| l.split(',').next().unwrap().trim().parse::<f64>().ok())
        .map(|t| t - start)
        .collect();
    let numbers = numbers(file);
    assert_eq!(numbers.len(), times.len());
    numbers.into_iter().zip(times).collect()
}

/// Same numbers, and times within 2 microseconds (ffprobe prints six decimals).
pub fn same(a: &[(u32, f64)], b: &[(u32, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 2e-6)
}

/// Sample positions of each click on the shared picture and sound timeline.
pub fn clicks(file: &Path) -> Vec<i64> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-threads", "2", "-i", text(file), "-map", "0:V:0", "-f", "null", "-", "-map", "0:a:0"])
        .args(["-af", "aresample=48000:async=1:first_pts=0", "-ac", "1", "-f", "s16le", "pipe:1"])
        .output()
        .unwrap();
    let mut found: Vec<i64> = Vec::new();
    for (i, s) in out.stdout.chunks_exact(2).enumerate() {
        let loud = i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 8000;
        if loud && found.last().is_none_or(|l| i as i64 - l > 20_000) {
            found.push(i as i64);
        }
    }
    found
}

pub fn probe(file: &Path) -> Value {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_format", "-show_streams", "-of", "json", text(file)])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

pub fn job(preset: &str, output: &Path, config: Value) -> Result<Value, String> {
    media_core::run(media_proxy::JOBS, preset, output, &config)
}

pub fn proxy_of(value: &Value) -> PathBuf {
    value["proxy"]["path"].as_str().unwrap().into()
}
