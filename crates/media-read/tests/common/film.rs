//! Draws believable footage: a textured set, a moving person and an optional moving camera.
//! `set` chooses the place and the look of the person. `take` chooses how everything moves.
//! Nothing repeats and there are no counters, so a match has to come from the picture.
use std::{io::Write, path::Path, process::{Command, Stdio}};

pub const W: usize = 480;
pub const H: usize = 270;

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xD1B54A32D192ED03)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

const T: usize = 512;

/// Cloudy texture with detail at several sizes and some hard edges, like a real room.
fn texture(seed: u64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut out = vec![0f32; T * T];
    for (cells, weight) in [(4usize, 0.5f32), (9, 0.3), (21, 0.2), (60, 0.12)] {
        let grid: Vec<f32> = (0..cells * cells).map(|_| rng.unit() - 0.5).collect();
        for y in 0..T {
            for x in 0..T {
                let (fx, fy) = (x as f32 * cells as f32 / T as f32, y as f32 * cells as f32 / T as f32);
                let (ix, iy) = (fx as usize, fy as usize);
                let (a, b) = (fx - ix as f32, fy - iy as f32);
                let at = |x: usize, y: usize| grid[(y % cells) * cells + x % cells];
                out[y * T + x] += weight * ((at(ix, iy) * (1. - a) + at(ix + 1, iy) * a) * (1. - b) + (at(ix, iy + 1) * (1. - a) + at(ix + 1, iy + 1) * a) * b);
            }
        }
    }
    for _ in 0..14 {
        let (x, y) = ((rng.unit() * T as f32) as usize, (rng.unit() * T as f32) as usize);
        let (w, h) = (20 + (rng.unit() * 90.) as usize, 20 + (rng.unit() * 90.) as usize);
        let shade = (rng.unit() - 0.5) * 0.5;
        for v in y..(y + h).min(T) {
            out[v * T + x..v * T + (x + w).min(T)].iter_mut().for_each(|p| *p += shade);
        }
    }
    out
}

/// A smooth path that never repeats.
struct Path1(Vec<f32>);
impl Path1 {
    fn new(rng: &mut Rng) -> Self {
        Self((0..4096).map(|_| rng.unit() * 2. - 1.).collect())
    }
    fn at(&self, t: f32) -> f32 {
        let i = t as usize;
        let f = t - i as f32;
        let f = f * f * (3. - 2. * f);
        self.0[i % 4096] * (1. - f) + self.0[(i + 1) % 4096] * f
    }
}

pub struct Film {
    pub set: u64,
    pub take: u64,
    pub frames: usize,
    pub fps: &'static str,
    /// How far the camera wanders, in pixels. Zero is a tripod.
    pub camera: f32,
    /// How much the person moves. One is lively, a tenth is someone sitting still.
    pub moves: f32,
    pub timecode: Option<&'static str>,
    pub crf: &'static str,
}

impl Film {
    pub fn new(set: u64, take: u64, seconds: usize) -> Self {
        Self { set, take, frames: seconds * 30, fps: "30", camera: 0., moves: 1., timecode: None, crf: "20" }
    }

    pub fn save(&self, file: &Path) {
        let rate = self.fps.split_once('/').map_or_else(|| self.fps.parse::<f32>().unwrap(), |(a, b)| a.parse::<f32>().unwrap() / b.parse::<f32>().unwrap());
        let mut c = Command::new("ffmpeg");
        c.args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{W}x{H}"), "-r", self.fps, "-i", "-"]);
        c.args(["-vf", "scale=640:360:flags=bicubic", "-c:v", "libx264", "-preset", "ultrafast", "-crf", self.crf, "-g", "30", "-pix_fmt", "yuv420p"]);
        if let Some(t) = self.timecode {
            c.args(["-timecode", t]);
        }
        // `-nostdin` only stops key presses. The frames still arrive through the pipe.
        let mut child = c.arg(file).stdin(Stdio::piped()).spawn().unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let (room, skin) = (texture(self.set * 2 + 1), texture(self.set * 2 + 2));
        let mut tint = Rng::new(self.set + 77);
        let tint: Vec<f32> = (0..6).map(|_| 0.7 + tint.unit() * 0.6).collect();
        let mut rng = Rng::new(self.take * 1000 + self.set);
        let paths: Vec<Path1> = (0..7).map(|_| Path1::new(&mut rng)).collect();
        let mut frame = vec![0u8; W * H * 3];
        for n in 0..self.frames {
            let t = n as f32 / rate;
            let (cx, cy) = (paths[0].at(t * 0.8) * self.camera, paths[1].at(t * 0.8) * self.camera);
            let (px, py) = (W as f32 * 0.5 + paths[2].at(t * 0.9) * 60. * self.moves, H as f32 * 0.45 + paths[3].at(t * 1.3) * 14. * self.moves);
            let (ax, ay) = (px + 70. + paths[4].at(t * 1.9) * 40. * self.moves, py + 60. + paths[5].at(t * 1.9) * 50. * self.moves);
            let talk = paths[6].at(t * 6.) * 5. * self.moves;
            for y in 0..H {
                for x in 0..W {
                    let (fx, fy) = (x as f32, y as f32);
                    let inside = |x0: f32, y0: f32, a: f32, b: f32| ((fx - x0) / a).powi(2) + ((fy - y0) / b).powi(2) < 1.;
                    let sample = |tex: &[f32], u: f32, v: f32| {
                        let (u, v) = (u + 5120., v + 5120.);
                        let (iu, iv) = (u as usize, v as usize);
                        let (a, b) = (u - iu as f32, v - iv as f32);
                        let at = |x: usize, y: usize| tex[(y % T) * T + x % T];
                        (at(iu, iv) * (1. - a) + at(iu + 1, iv) * a) * (1. - b) + (at(iu, iv + 1) * (1. - a) + at(iu + 1, iv + 1) * a) * b
                    };
                    let (value, k) = if inside(ax, ay, 16., 14.) {
                        (0.35 + sample(&skin, fx - ax + 300., fy - ay), 3)
                    } else if inside(px, py + 22. + talk * 0.5, 9., 2.5 + talk.abs()) {
                        (-0.35, 3)
                    } else if inside(px, py, 34., 44.) {
                        (0.25 + sample(&skin, fx - px, fy - py), 3)
                    } else if inside(px, py + 150., 95., 110.) {
                        (-0.1 + sample(&skin, fx - px + 200., fy - py + 200.), 3)
                    } else {
                        (sample(&room, fx * 0.9 + cx, fy * 0.9 + cy), 0)
                    };
                    let grain = ((rng.next() & 7) as f32 - 3.5) * 0.7;
                    for c in 0..3 {
                        frame[(y * W + x) * 3 + c] = (118. + value * 190. * tint[k + c] + grain).clamp(0., 255.) as u8;
                    }
                }
            }
            pipe.write_all(&frame).unwrap();
        }
        drop(pipe);
        assert!(child.wait().unwrap().success());
    }
}
