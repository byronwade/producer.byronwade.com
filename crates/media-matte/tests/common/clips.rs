#![allow(dead_code)]
//! Clips of a textured square on a flat ground, and other small sources.
use super::common::{film, Cloth, Dir};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, process::Command};

pub const W: usize = 640;
pub const H: usize = 360;

pub fn ffmpeg(args: &[&str], out: &Path) {
    assert!(Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).args(["-threads", "2"]).arg(out).status().unwrap().success());
}

/// One second of moving test picture, 320 by 180.
pub fn clip(d: &Dir) -> PathBuf {
    let src = d.path().join("clip.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30", "-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &src);
    src
}

pub fn oval() -> Value {
    json!({"type": "ellipse", "x": 0.3, "y": 0.3, "width": 0.3, "height": 0.4})
}

/// A textured square that starts at x = 40 and moves `speed` pixels a frame over a flat ground.
pub fn square(file: &Path, frames: usize, speed: usize, flags: &[&str]) {
    let raw = file.with_extension("raw.mkv");
    let cloth = Cloth::new(11, [190., 150., 90.], 110., 16);
    film(&raw, W, H, frames, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y) = (k % W, k / W);
            let left = 40 + i * speed;
            p.copy_from_slice(&if (left..left + 120).contains(&x) && (120..240).contains(&y) { cloth.at((x - left) as f64, y as f64) } else { [50., 60., 70.] });
        }
    });
    let mut args = vec!["-i", raw.to_str().unwrap()];
    args.extend(flags);
    ffmpeg(&args, file);
}

pub fn square_at(frame: usize, speed: usize) -> Value {
    json!({"type": "rectangle", "x": (40 + frame * speed) as f64 / W as f64, "y": 120. / H as f64, "width": 120. / W as f64, "height": 120. / H as f64})
}

/// Left edge of a matte frame, or none when it is empty.
pub fn left(m: &[f32]) -> Option<i64> {
    (0..W).find(|x| m[180 * W + x] > 0.5).map(|x| x as i64)
}

pub fn middle(m: &[f32], w: usize) -> f64 {
    let (sum, all) = m.iter().enumerate().fold((0., 0.), |(s, n), (i, v)| (s + *v as f64 * (i % w) as f64, n + *v as f64));
    sum / all / w as f64
}

