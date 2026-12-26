#![allow(dead_code)]
pub mod film;
use serde_json::Value;
use std::{io::Write, path::Path, process::{Command, Stdio}};

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-read"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap()
}

pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// A drawtext filter. The text may hold anything except quotes and percent signs.
pub fn draw(font: &str, size: u32, color: &str, x: &str, y: &str, text: &str, more: &str) -> String {
    let text = text.replace('\\', "\\\\").replace(':', "\\:").replace(',', "\\,");
    format!("drawtext=fontfile='C\\:/Windows/Fonts/{font}':fontsize={size}:fontcolor={color}:x={x}:y={y}:text='{text}'{more}")
}

/// Letters that differ, by the usual edit distance.
pub fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut t = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            t[i][j] = if i == 0 || j == 0 { i + j } else {
                (t[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize).min(t[i - 1][j] + 1).min(t[i][j - 1] + 1)
            };
        }
    }
    t[a.len()][b.len()]
}

/// A temporary folder. Set MEDIA_READ_KEEP to look at the footage afterwards.
pub fn folder() -> tempfile::TempDir {
    let mut d = tempfile::tempdir().unwrap();
    if std::env::var_os("MEDIA_READ_KEEP").is_some() {
        d.disable_cleanup(true);
        println!("kept {}", d.path().display());
    }
    d
}

/// A folder for one job, away from the footage, because no job may write beside it.
pub fn away() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}
