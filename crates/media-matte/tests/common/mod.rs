#![allow(dead_code)]
//! Made-up films whose true mattes are known exactly, and measurements that share no code with the crate.
use serde_json::Value;
use std::{io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};

/// A temporary folder, or a kept one when MATTE_KEEP names a folder.
pub struct Dir(PathBuf, bool);
impl Dir {
    pub fn new(name: &str) -> Dir {
        let keep = std::env::var_os("MATTE_KEEP");
        let base = keep.as_ref().map_or(std::env::temp_dir(), |k| k.into());
        let d = base.join(format!("matte-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d, keep.is_some())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        if !self.1 {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-matte"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

pub fn ok(preset: &str, out: &Path, config: Value) -> Value {
    let r = job(preset, out, config);
    assert!(r["error"].is_null(), "{r}");
    r
}

/// Cloudy color texture, repeating every 1024 pixels.
pub struct Cloth(Vec<[f32; 3]>);
impl Cloth {
    /// `base` is the average color, `swing` how far it varies, `grain` the size of the largest blobs.
    pub fn new(seed: u32, base: [f32; 3], swing: f32, grain: usize) -> Cloth {
        let hash = |x: usize, y: usize, k: u32| {
            let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ (k + seed * 97).wrapping_mul(0xC2B2_AE3D);
            v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
            v = (v ^ (v >> 12)).wrapping_mul(0x297A_2D39);
            ((v ^ (v >> 15)) & 0xffff) as f32 / 65535. - 0.5
        };
        let mut v = vec![base; 1024 * 1024];
        let (mut size, mut strong, mut octave) = (grain, swing, 0);
        while size >= 4 && octave < 4 {
            for y in 0..1024 {
                for x in 0..1024 {
                    let (i, j) = (x / size, y / size);
                    let s = |t: f32| t * t * (3. - 2. * t);
                    let (fx, fy) = (s((x % size) as f32 / size as f32), s((y % size) as f32 / size as f32));
                    let n = 1024 / size;
                    for (c, out) in v[y * 1024 + x].iter_mut().enumerate() {
                        let at = |a: usize, b: usize| hash(a % n, b % n, octave * 8 + if c == 0 { 0 } else { c as u32 });
                        let top = at(i, j) * (1. - fx) + at(i + 1, j) * fx;
                        let low = at(i, j + 1) * (1. - fx) + at(i + 1, j + 1) * fx;
                        *out += (top * (1. - fy) + low * fy) * strong;
                    }
                }
            }
            size /= 2;
            strong *= 0.75;
            octave += 1;
        }
        Cloth(v)
    }
    pub fn at(&self, x: f64, y: f64) -> [f32; 3] {
        let (x, y) = (x.rem_euclid(1024.), y.rem_euclid(1024.));
        let (i, j) = (x as usize % 1024, y as usize % 1024);
        let (fx, fy) = ((x - i as f64) as f32, (y - j as f64) as f32);
        let g = |a: usize, b: usize| self.0[(b % 1024) * 1024 + a % 1024];
        let (a, b, c, d) = (g(i, j), g(i + 1, j), g(i, j + 1), g(i + 1, j + 1));
        [0, 1, 2].map(|k| (a[k] * (1. - fx) + b[k] * fx) * (1. - fy) + (c[k] * (1. - fx) + d[k] * fx) * fy)
    }
}

/// Encode frames made one at a time. `paint` fills RGB from 0 to 255.
pub fn film(file: &Path, w: usize, h: usize, frames: usize, mut paint: impl FnMut(usize, &mut [f32])) {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-r", "30", "-i", "-", "-threads", "4"])
        .args(["-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-crf", "17"]).arg(file)
        .stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let mut frame = vec![0f32; w * h * 3];
    // Camera noise, the same on every run.
    let mut seed = 0x1234_5678u32;
    for i in 0..frames {
        paint(i, &mut frame);
        let bytes: Vec<u8> = frame.iter().map(|v| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (v + (seed & 0xff) as f32 / 64. - 2. + 0.5).clamp(0., 255.) as u8
        }).collect();
        pipe.write_all(&bytes).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}

/// Lay `top` over the picture with this strength.
pub fn over(under: &mut [f32], top: [f32; 3], a: f32) {
    for k in 0..3 {
        under[k] += (top[k] - under[k]) * a;
    }
}

/// Every matte frame at full depth, 0 to 1.
pub fn matte(r: &Value) -> Vec<Vec<f32>> {
    let path = r["matte"]["path"].as_str().unwrap();
    let file = if r["matte"]["kind"].as_str().unwrap().starts_with("png") { format!("{path}/matte-%06d.png") } else { path.into() };
    let size = (r["matte"]["width"].as_u64().unwrap() * r["matte"]["height"].as_u64().unwrap()) as usize;
    let mut child = Command::new("ffmpeg").args(["-v", "error", "-threads", "4", "-i", &file, "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "gray16le", "-"])
        .stdout(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdout.take().unwrap();
    let mut out = Vec::new();
    let mut frame = vec![0u8; size * 2];
    while pipe.read_exact(&mut frame).is_ok() {
        out.push(frame.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.).collect());
    }
    child.wait().unwrap();
    assert_eq!(out.len() as u64, r["matte"]["frames"].as_u64().unwrap());
    out
}

pub fn iou(a: &[f32], b: &[f32]) -> f64 {
    let (mut both, mut any) = (0u64, 0u64);
    for (x, y) in a.iter().zip(b) {
        both += (*x >= 0.5 && *y >= 0.5) as u64;
        any += (*x >= 0.5 || *y >= 0.5) as u64;
    }
    if any == 0 { 1. } else { both as f64 / any as f64 }
}

fn edge(a: &[f32], w: usize) -> Vec<(i32, i32)> {
    let h = a.len() / w;
    let on = |x: usize, y: usize| a[y * w + x] >= 0.5;
    let mut out = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            if on(x, y) && !(on(x - 1, y) && on(x + 1, y) && on(x, y - 1) && on(x, y + 1)) {
                out.push((x as i32, y as i32));
            }
        }
    }
    out
}

/// Distances between the two edges, both ways: (mean, 95th percentile, worst), in pixels.
pub fn edge_error(a: &[f32], b: &[f32], w: usize) -> (f64, f64, f64) {
    let (a, b) = (edge(a, w), edge(b, w));
    if a.is_empty() || b.is_empty() {
        return if a.len() == b.len() { (0., 0., 0.) } else { (f64::INFINITY, f64::INFINITY, f64::INFINITY) };
    }
    let mut all: Vec<f64> = Vec::new();
    for (from, to) in [(&a, &b), (&b, &a)] {
        all.extend(from.iter().step_by(3).map(|p| (to.iter().map(|q| (p.0 - q.0).pow(2) + (p.1 - q.1).pow(2)).min().unwrap() as f64).sqrt()));
    }
    all.sort_by(f64::total_cmp);
    (all.iter().sum::<f64>() / all.len() as f64, all[all.len() * 95 / 100], all[all.len() - 1])
}

/// How much the edge moves on its own between two frames: changing error per pixel of edge.
pub fn flicker(now: (&[f32], &[f32]), before: (&[f32], &[f32]), w: usize) -> f64 {
    let sum: f64 = (0..now.0.len()).map(|i| ((now.0[i] - now.1[i]) - (before.0[i] - before.1[i])).abs() as f64).sum();
    sum / edge(now.1, w).len().max(1) as f64
}

/// The same without the effect of movement: how far each stretch of edge shifts against the true
/// edge from one frame to the next. An edge that is off by the same amount all along scores 0.
pub fn jitter(now: (&[f32], &[f32]), before: (&[f32], &[f32]), w: usize) -> f64 {
    let (a, b) = (offsets(now.0, now.1, w), offsets(before.0, before.1, w));
    let both: Vec<f64> = a.iter().zip(&b).filter_map(|(a, b)| Some(((*a)? - (*b)?).abs())).collect();
    mean(&both)
}

/// How far the edge lies outside the true one, for each of 48 directions from its middle.
fn offsets(got: &[f32], truth: &[f32], w: usize) -> Vec<Option<f64>> {
    let rim = edge(truth, w);
    let n = rim.len().max(1) as f64;
    let c = (rim.iter().map(|p| p.0 as f64).sum::<f64>() / n, rim.iter().map(|p| p.1 as f64).sum::<f64>() / n);
    let slot = |x: f64, y: f64| (((y - c.1).atan2(x - c.0) / std::f64::consts::TAU + 0.5) * 48.) as usize % 48;
    let (mut sum, mut long) = (vec![0f64; 48], vec![0f64; 48]);
    rim.iter().for_each(|p| long[slot(p.0 as f64, p.1 as f64)] += 1.);
    for i in (0..got.len()).filter(|i| got[*i] != truth[*i]) {
        sum[slot((i % w) as f64, (i / w) as f64)] += (got[i] - truth[i]) as f64;
    }
    sum.iter().zip(&long).map(|(s, l)| (*l >= 3.).then(|| s / l)).collect()
}

pub struct Score {
    pub iou: Vec<f64>,
    pub mean: Vec<f64>,
    pub p95: Vec<f64>,
    pub flicker: Vec<f64>,
    pub jitter: Vec<f64>,
}

pub fn score(got: &[Vec<f32>], truth: &[Vec<f32>], w: usize) -> Score {
    assert_eq!(got.len(), truth.len());
    let e: Vec<_> = got.iter().zip(truth).map(|(a, b)| edge_error(a, b, w)).collect();
    Score {
        iou: got.iter().zip(truth).map(|(a, b)| iou(a, b)).collect(),
        mean: e.iter().map(|e| e.0).collect(),
        p95: e.iter().map(|e| e.1).collect(),
        flicker: (1..got.len()).map(|i| flicker((&got[i], &truth[i]), (&got[i - 1], &truth[i - 1]), w)).collect(),
        jitter: (1..got.len()).map(|i| jitter((&got[i], &truth[i]), (&got[i - 1], &truth[i - 1]), w)).collect(),
    }
}

pub fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}
pub fn low(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::MAX, f64::min)
}
pub fn high(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::MIN, f64::max)
}

impl Score {
    pub fn say(&self, name: &str) {
        println!("{name}: IoU mean {:.4} worst {:.4} | edge mean {:.2} px, p95 worst frame {:.2} px | flicker {:.3} px, without movement {:.3} px",
            mean(&self.iou), low(&self.iou), mean(&self.mean), high(&self.p95), mean(&self.flicker), mean(&self.jitter));
    }
}
