#![allow(dead_code)]
//! Drawn scenes in which the true place of every subject is known.
use media_reframe::Rect;
use serde_json::Value;
use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

pub const W: usize = 640;
pub const H: usize = 360;
pub const FPS: f64 = 30.;

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-reframe"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

fn hash(x: i64, y: i64, seed: u64) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E3779B97F4A7C15) ^ (y as u64).wrapping_mul(0xC2B2AE3D27D4EB4F) ^ seed.wrapping_mul(0x165667B19E3779F9);
    h = (h ^ (h >> 31)).wrapping_mul(0xBF58476D1CE4E5B9);
    ((h ^ (h >> 29)) & 0xffff) as f32 / 65535.
}

pub fn noise(x: f64, y: f64, seed: u64) -> f32 {
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = ((x - x.floor()) as f32, (y - y.floor()) as f32);
    let top = hash(ix, iy, seed) * (1. - fx) + hash(ix + 1, iy, seed) * fx;
    let low = hash(ix, iy + 1, seed) * (1. - fx) + hash(ix + 1, iy + 1, seed) * fx;
    top * (1. - fy) + low * fy
}

pub type Color = [f32; 3];

/// A busy room: blotches, fine grain and hard-edged furniture.
pub fn room(x: f64, y: f64, seed: u64) -> Color {
    let base = noise(x / 90., y / 70., seed) * 90. + noise(x / 17., y / 17., seed + 1) * 45. + noise(x / 4., y / 4., seed + 2) * 20. + 30.;
    let (bx, by) = ((x / 75.).floor() as i64, (y / 60.).floor() as i64);
    let block = if hash(bx, by, seed + 3) > 0.6 { hash(bx, by, seed + 4) * 90. - 45. } else { 0. };
    let v = base + block;
    [v * (0.8 + hash(bx, by, seed + 5) * 0.4), v * 0.95, v * (0.75 + hash(bx, by, seed + 6) * 0.45)]
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// Head, patterned top and swinging legs. The number picks clothes.
    Person(u64),
    /// Someone else whose top has the color of the first number, so many levels lighter.
    Alike(u64, u64, f32),
    Ball,
    Pole,
}

#[derive(Clone, Copy)]
pub struct Thing {
    pub kind: Kind,
    /// Center and full height in pixels of the drawn picture.
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub tilt: f64,
}

impl Thing {
    pub fn new(kind: Kind, x: f64, y: f64, size: f64) -> Thing {
        Thing { kind, x, y, size, tilt: 0. }
    }
    fn half(&self) -> (f64, f64) {
        match self.kind {
            Kind::Person(_) | Kind::Alike(..) => (self.size * 0.2, self.size * 0.5),
            Kind::Ball => (self.size * 0.5, self.size * 0.5),
            Kind::Pole => (self.size * 0.12, self.size * 0.5),
        }
    }
    pub fn rect(&self) -> Rect {
        let (w, h) = self.half();
        Rect { x: (self.x - w) / W as f64, y: (self.y - h) / H as f64, w: 2. * w / W as f64, h: 2. * h / H as f64 }
    }
    /// Color at a point, from -1 to 1 across the thing.
    fn color(&self, u: f64, v: f64, t: f64) -> Option<Color> {
        match self.kind {
            Kind::Pole => { let s = 95. + noise(u * 3., v * 30., 77) * 40.; Some([s, s * 0.9, s * 0.8]) }
            Kind::Ball => (u * u + v * v < 1.).then(|| {
                let band = ((u * 0.6 + v).rem_euclid(0.7) < 0.35) as u8 as f32;
                [225. - 60. * band, 130. + 80. * band, 40. + 30. * noise(u * 5., v * 5., 5)]
            }),
            Kind::Person(_) | Kind::Alike(..) => {
                let (top, seed, lighter) = match self.kind { Kind::Alike(top, seed, lighter) => (top, seed, lighter), Kind::Person(seed) => (seed, seed, 0.), _ => unreachable!() };
                if v < -0.62 {
                    let (a, b) = (u / 0.42, (v + 0.81) / 0.19);
                    if a * a + b * b > 1. { return None }
                    if b < -0.25 { return Some([50. + 60. * hash(seed as i64, 1, 1), 35., 25.]) }
                    let eye = (a.abs() - 0.4).abs() < 0.15 && (b - 0.05).abs() < 0.12;
                    return Some(if eye { [30., 25., 25.] } else { [215., 165., 140.] });
                }
                if v < 0.1 {
                    if u.abs() > 0.75 + 0.2 * (v + 0.62) { return None }
                    let c = [2, 3, 4].map(|k| hash(top as i64, k, 1) * 180. + 40. + lighter);
                    let stripe = (v * (9. + seed as f64 * 3.)).sin() as f32 * 28. + noise(u * 6., v * 12., seed) * 30.;
                    return Some(c.map(|c| c + stripe - 15.));
                }
                let swing = (t * 7.).sin() * 0.45 * (v - 0.1);
                let leg = (u - 0.35 - swing).abs() < 0.28 || (u + 0.35 + swing).abs() < 0.28;
                leg.then(|| { let d = 45. + 30. * noise(u * 4., v * 14., seed + 9); [d, d, d * 1.5] })
            }
        }
    }
}

/// One moment: room number, how far the camera has panned, light, and things back to front.
pub struct Moment {
    pub room: u64,
    pub pan: (f64, f64),
    pub light: f32,
    pub things: Vec<Thing>,
}

impl Moment {
    pub fn new(room: u64, things: Vec<Thing>) -> Moment {
        Moment { room, pan: (0., 0.), light: 1., things }
    }
}

/// The empty room last drawn, with its number and pan.
pub type Back = Option<(u64, (f64, f64), Vec<Color>)>;

/// One picture of a scene, three bytes a pixel.
pub fn draw(m: &Moment, t: f64, back: &mut Back) -> Vec<u8> {
    if back.as_ref().is_none_or(|b| b.0 != m.room || b.1 != m.pan) {
        *back = Some((m.room, m.pan, (0..W * H).map(|i| room((i % W) as f64 + m.pan.0, (i / W) as f64 + m.pan.1, m.room * 100)).collect()));
    }
    let mut picture = back.as_ref().unwrap().2.clone();
    for thing in &m.things {
        let ((hw, hh), (sin, cos)) = (thing.half(), thing.tilt.sin_cos());
        let reach = hw.hypot(hh);
        for y in ((thing.y - reach).max(0.) as usize)..((thing.y + reach + 1.).clamp(0., H as f64) as usize) {
            for x in ((thing.x - reach).max(0.) as usize)..((thing.x + reach + 1.).clamp(0., W as f64) as usize) {
                // Four samples a pixel, so edges move smoothly.
                let (mut sum, mut hits) = ([0f32; 3], 0.);
                for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let (dx, dy) = (x as f64 + ox - thing.x, y as f64 + oy - thing.y);
                    let (u, v) = ((dx * cos + dy * sin) / hw, (dy * cos - dx * sin) / hh);
                    if u.abs() <= 1. && v.abs() <= 1. {
                        if let Some(c) = thing.color(u, v, t) {
                            (0..3).for_each(|i| sum[i] += c[i] / 4.);
                            hits += 0.25;
                        }
                    }
                }
                let p = &mut picture[y * W + x];
                (0..3).for_each(|i| p[i] = p[i] * (1. - hits) + sum[i]);
            }
        }
    }
    picture.iter().flatten().map(|v| (v * m.light).clamp(0., 255.) as u8).collect()
}

/// Draw a scene and encode it with grain at the given size.
pub fn film(file: &Path, frames: usize, size: &str, scene: impl Fn(f64) -> Moment) {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{W}x{H}"), "-r", "30", "-i", "-"])
        .args(["-vf", &format!("scale={size}:flags=bicubic,noise=alls=6:allf=t,format=yuv420p"), "-c:v", "libx264", "-preset", "ultrafast", "-crf", "22", "-threads", "2"])
        .arg(file).stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let mut back = None;
    for n in 0..frames {
        let t = n as f64 / FPS;
        pipe.write_all(&draw(&scene(t), t, &mut back)).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}

pub fn boxed(r: Rect) -> Value {
    let x = r.x.max(0.);
    let y = r.y.max(0.);
    serde_json::json!({"x": x, "y": y, "width": (r.x + r.w).min(1.) - x, "height": (r.y + r.h).min(1.) - y})
}

/// Four seconds of a test picture.
pub fn plain(dir: &Path) -> PathBuf {
    let f = dir.join("plain.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=4", "-pix_fmt", "yuv420p"], &f);
    f
}

/// The same test picture in several kinds of file.
pub fn kinds(dir: &Path) -> Vec<PathBuf> {
    [("mp4", vec!["-c:v", "libx264"]), ("mkv", vec!["-c:v", "libx264"]), ("ts", vec!["-c:v", "libx264"]), ("avi", vec!["-c:v", "mpeg4", "-q:v", "3"]), ("webm", vec!["-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8"])].into_iter().map(|(kind, codec)| {
        let f = dir.join(format!("clean.{kind}"));
        ffmpeg(&[&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=4", "-pix_fmt", "yuv420p", "-g", "30", "-preset", "veryfast"][..if kind == "avi" || kind == "webm" { 8 } else { 10 }], &codec].concat(), &f);
        f
    }).collect()
}

pub struct Row {
    pub time: f64,
    pub at: Option<Rect>,
    pub confidence: f64,
    pub state: String,
}

pub fn read(file: &Value) -> Value {
    serde_json::from_slice(&std::fs::read(PathBuf::from(file.as_str().expect("a result file"))).unwrap()).unwrap()
}

pub fn rows(result: &Value) -> Vec<Row> {
    assert!(result["error"].is_null(), "{result}");
    read(&result["track"])["frames"].as_array().unwrap().iter().map(|f| {
        let n = |i: usize| f[i].as_f64();
        Row { time: n(0).unwrap(), at: n(1).map(|x| Rect { x, y: n(2).unwrap(), w: n(3).unwrap(), h: n(4).unwrap() }), confidence: n(5).unwrap(), state: f[6].as_str().unwrap().into() }
    }).collect()
}
