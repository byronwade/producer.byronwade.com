#![allow(dead_code)]
use serde_json::Value;
use std::{io::Write, path::Path, process::{Command, Stdio}};

/// The result and everything the program printed.
pub fn raw(preset: &str, out: &Path, config: &Value) -> (Value, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-preprod"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    let text = String::from_utf8(done.stdout).unwrap();
    assert_eq!(text.lines().count(), 1, "one JSON result on stdout");
    (serde_json::from_str(&text).unwrap(), text + &String::from_utf8_lossy(&done.stderr))
}

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let r = raw(preset, out, &config).0;
    assert!(r["error"].is_null(), "{r}");
    r
}

pub fn fails(preset: &str, out: &Path, config: Value) -> String {
    let r = raw(preset, out, &config).0;
    assert!(!out.join("receipt.json").exists());
    r["error"].as_str().unwrap_or_else(|| panic!("expected an error, got {r}")).to_string()
}

pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// When sound starts, measured by FFmpeg and not by the code under test.
pub fn onsets(file: &Path) -> Vec<f64> {
    let done = Command::new("ffmpeg").args(["-hide_banner", "-nostdin", "-i"]).arg(file)
        .args(["-map", "0:a", "-af", "adelay=500:all=1,silencedetect=n=-42dB:d=0.3", "-f", "null", "-"]).output().unwrap();
    let length = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(file).output().unwrap();
    let length: f64 = String::from_utf8(length.stdout).unwrap().trim().parse().unwrap();
    // FFmpeg also reports silence that ends only because the file does.
    String::from_utf8_lossy(&done.stderr).lines()
        .filter_map(|l| l.split_once("silence_end: ")?.1.split(' ').next()?.parse::<f64>().ok()).map(|t| t - 0.5).filter(|t| *t < length - 0.03).collect()
}
