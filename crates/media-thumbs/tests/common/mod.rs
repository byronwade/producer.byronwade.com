#![allow(dead_code)]
pub mod paint;
use media_thumbs::{picture::{Area, Picture}, JOBS};
use serde_json::Value;
use std::{io::Write, path::{Path, PathBuf}, process::Stdio};

pub fn job(preset: &str, output: &Path, config: &Value) -> Result<Value, String> {
    media_core::run(JOBS, preset, output, config)
}

/// Where to leave pictures for a person to look at, when asked to.
pub fn keep(name: &str, p: &Picture) {
    if let Some(d) = std::env::var_os("THUMBS_KEEP") {
        let _ = std::fs::write(PathBuf::from(d).join(format!("{name}.png")), media_thumbs::files::png(p).unwrap());
    }
}

/// Smear a picture sideways, as a fast move does.
pub fn smear(p: &Picture, r: usize) -> Picture {
    let mut out = p.clone();
    for y in 0..p.h {
        for x in 0..p.w {
            let (a, b) = (x.saturating_sub(r), (x + r + 1).min(p.w));
            for c in 0..3 {
                out.rgb[(y * p.w + x) * 3 + c] = ((a..b).map(|i| p.rgb[(y * p.w + i) * 3 + c] as usize).sum::<usize>() / (b - a)) as u8;
            }
        }
    }
    out
}

pub fn mixed(a: &Picture, b: &Picture, k: f64) -> Picture {
    Picture::new(a.w, a.h, a.rgb.iter().zip(&b.rgb).map(|(a, b)| (*a as f64 * (1. - k) + *b as f64 * k) as u8).collect())
}

/// Part of a larger picture, moved a little, like a hand-held camera.
pub fn window(p: &Picture, w: usize, h: usize, x: usize, y: usize) -> Picture {
    p.sized(Area::new(x as f64, y as f64, w as f64, h as f64), w, h)
}

pub fn film(file: &Path, w: usize, h: usize, rate: &str, extra: &[&str], frames: impl Iterator<Item = Picture>) {
    let mut c = media_core::ff::command("ffmpeg");
    c.args(["-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-r", rate, "-i", "-",
        "-vf", "scale=out_color_matrix=bt709,format=yuv420p", "-c:v", "libx264", "-crf", "14", "-preset", "veryfast", "-threads", "2", "-colorspace", "bt709"]);
    c.args(extra).arg(file).stdin(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut to = child.stdin.take().unwrap();
    frames.for_each(|p| to.write_all(&p.rgb).unwrap());
    drop(to);
    assert!(child.wait().unwrap().success());
}
