#![allow(dead_code)]
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, process::{Command, Stdio}};
use tempfile::TempDir;

pub struct Room {
    pub dir: TempDir,
}
impl Room {
    pub fn new() -> Room {
        Room { dir: tempfile::tempdir().unwrap() }
    }
    pub fn folder(&self, name: &str) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::create_dir(&p).unwrap();
        p
    }
    /// A small picture made with FFmpeg from a pattern.
    pub fn picture(&self, name: &str, pattern: &str) -> String {
        let p = self.dir.path().join(name);
        let ok = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", pattern, "-frames:v", "1"]).arg(&p).status().unwrap().success();
        assert!(ok);
        p.to_string_lossy().into_owned()
    }
}

pub fn job(name: &str, out: &Path, config: Value) -> Result<Value, String> {
    let run = media_codefilm::JOBS.iter().find(|j| j.0 == name).unwrap().1;
    run(out, &config)
}

/// Three short shots at a small size: words, a drawn scene and an end card, with one join.
pub fn small() -> Value {
    json!({ "title": "Small film", "format": { "width": 480, "height": 270 }, "fps": 12, "tempo": 120, "seed": 4, "score": false, "shots": [
        { "id": "a", "recipe": "type", "bars": 0.5, "ground": "second", "settings": { "lines": ["Kettle"] } },
        { "id": "b", "recipe": "chart", "bars": 0.75, "ground": "ink", "settings": { "values": [{ "label": "Mon", "value": 3 }, { "label": "Tue", "value": 8 }], "source": "Made up for a test" }, "join": { "kind": "slide", "beats": 0.5 } },
        { "id": "c", "recipe": "end", "bars": 0.75, "ground": "accent", "settings": { "name": "Kettle" } }
    ] })
}

/// Small gray frames read back from a finished file by FFmpeg.
pub fn decoded(film: &Path) -> Vec<Vec<u8>> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(film).args(["-vf", "scale=64:36,format=gray", "-f", "rawvideo", "-"]).stderr(Stdio::inherit()).output().unwrap();
    assert!(out.status.success());
    out.stdout.chunks(64 * 36).map(<[u8]>::to_vec).collect()
}
/// One checksum for each decoded frame at full size.
pub fn sums(film: &Path) -> Vec<String> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(film).args(["-map", "0:v", "-f", "framemd5", "-"]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().lines().filter(|l| !l.starts_with('#')).map(|l| l.rsplit(',').next().unwrap().trim().to_owned()).collect()
}
pub fn apart(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.len() as f64
}

/// Reads a 24-bit stereo WAV without using the program's own code.
pub fn wav(path: &Path) -> Vec<f64> {
    let b = std::fs::read(path).unwrap();
    assert_eq!((&b[0..4], &b[36..40], b[34]), (&b"RIFF"[..], &b"data"[..], 24));
    b[44..].chunks_exact(3).map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f64 / 8388608.).collect()
}
