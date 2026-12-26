//! A small ray caster with its own camera arithmetic, so that the truth is known and
//! owes nothing to the code under test. Meters, z up. Pixels count from the top left edge.
#![allow(dead_code)]
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type V = [f64; 3];
pub fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: V, b: V, k: f64) -> V {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}
pub fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn long(a: V) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: V) -> V {
    add([0.; 3], a, 1. / long(a))
}

#[derive(Clone, Copy)]
pub struct View {
    pub eye: V,
    pub look: V,
    pub roll: f64,
    /// Across the width, in degrees.
    pub fov: f64,
    /// Lens bend: picture radius grows by this share at the side edge.
    pub bend: f64,
    /// Where the lens points in the picture, in pixels from its middle, as after an uneven crop.
    pub off: (f64, f64),
}
impl View {
    pub fn new(eye: V, look: V, fov: f64) -> View {
        View { eye, look, roll: 0., fov, bend: 0., off: (0., 0.) }
    }
    /// Right, down and forward.
    pub fn axes(&self) -> [V; 3] {
        let f = unit(sub(self.look, self.eye));
        let r = unit(cross(f, [0., 0., 1.]));
        let d = cross(f, r);
        let (s, c) = self.roll.sin_cos();
        [add([c * r[0], c * r[1], c * r[2]], d, s), add([c * d[0], c * d[1], c * d[2]], r, -s), f]
    }
    pub fn see(&self, p: V, w: usize, h: usize) -> Option<(f64, f64)> {
        let (a, v) = (self.axes(), sub(p, self.eye));
        let z = dot(v, a[2]);
        let f = w as f64 / 2. / (self.fov.to_radians() / 2.).tan();
        (z > 0.01).then(|| {
            let (x, y) = (f * dot(v, a[0]) / z, f * dot(v, a[1]) / z);
            let (mut u, mut v) = (x, y);
            for _ in 0..if self.bend == 0. { 0 } else { 60 } {
                let k = 1. - self.bend * (u * u + v * v) / (w * w) as f64 * 4.;
                (u, v) = (x / k, y / k);
            }
            (w as f64 / 2. + u + self.off.0, h as f64 / 2. + v + self.off.1)
        })
    }
    /// In the picture, away from the edge, with nothing in the way.
    pub fn clear(&self, p: V, blocks: &[Block], (w, h): (usize, usize)) -> bool {
        let far = long(sub(p, self.eye));
        let inside = |q: (f64, f64)| q.0 > 30. && q.1 > 30. && q.0 < w as f64 - 30. && q.1 < h as f64 - 30.;
        self.see(p, w, h).is_some_and(inside) && first_hit(blocks, self.eye, unit(sub(p, self.eye))).0 > far - 0.02
    }
}

/// A box, or the ground when `high` is not above `low`. The number picks its pattern.
#[derive(Clone, Copy)]
pub struct Block {
    pub low: V,
    pub high: V,
    pub look: u32,
}
/// The room every shot is filmed in: a floor, two walls and some boxes.
pub fn room() -> Vec<Block> {
    let b = |low, high, look| Block { low, high, look };
    vec![
        b([-30., -30., -0.2], [30., 30., 0.], 1),
        b([-9., 8., 0.], [9., 8.3, 5.], 2),
        b([-8.3, -9., 0.], [-8., 9., 5.], 3),
        b([-2.6, 3., 0.], [-1.4, 4., 1.3], 4),
        b([1., 4., 0.], [2.5, 5., 2.2], 5),
        b([-0.4, 1.8, 0.], [0.3, 2.4, 0.6], 6),
        b([3., 2., 0.], [3.6, 2.8, 1.], 7),
    ]
}
pub fn floor() -> Vec<Block> {
    room()[..1].to_vec()
}

fn hash(x: i64, y: i64, s: u32) -> f64 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ s.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xffff) as f64 / 65535.
}
fn noise(u: f64, v: f64, s: u32) -> f64 {
    let (x, y) = (u.floor(), v.floor());
    let soft = |t: f64| t * t * (3. - 2. * t);
    let (a, b, x, y) = (soft(u - x), soft(v - y), x as i64, y as i64);
    let row = |y| hash(x, y, s) * (1. - a) + hash(x + 1, y, s) * a;
    row(y) * (1. - b) + row(y + 1) * b
}
fn paint(p: V, side: usize, look: u32, far: f64) -> f64 {
    let (u, v) = match side { 0 => (p[1], p[2]), 1 => (p[0], p[2]), _ => (p[0], p[1]) };
    let s = look * 7 + side as u32;
    // Fine grain fades out with distance, as a real lens would blur it.
    let fine = (1. - far / 9.).max(0.);
    let base = 0.45 * noise(u * 2.3, v * 2.3, s) + 0.35 * noise(u * 7., v * 7., s + 100) + 0.3 * fine * noise(u * 23., v * 23., s + 200);
    30. + 190. * base * (0.75 + 0.1 * side as f64)
}

/// Distance, side and pattern of the nearest thing in a direction.
pub fn first_hit(blocks: &[Block], eye: V, d: V) -> (f64, usize, u32) {
    let mut best = (f64::MAX, 0, 0);
    for b in blocks {
        let (mut near, mut out, mut side) = (1e-6, f64::MAX, 0);
        for k in 0..3 {
            let (a, c) = ((b.low[k] - eye[k]) / d[k], (b.high[k] - eye[k]) / d[k]);
            let (a, c) = if a < c { (a, c) } else { (c, a) };
            if a > near {
                (near, side) = (a, k);
            }
            out = f64::min(out, c);
        }
        if near < out && near > 1e-5 && near < best.0 {
            best = (near, side, b.look);
        }
    }
    best
}
fn shade(blocks: &[Block], eye: V, d: V) -> f64 {
    let best = first_hit(blocks, eye, d);
    if best.0 == f64::MAX { 215. } else { paint(add(eye, d, best.0), best.1, best.2, best.0) }
}

pub fn draw(view: &View, blocks: &[Block], w: usize, h: usize) -> Vec<u8> {
    let f = w as f64 / 2. / (view.fov.to_radians() / 2.).tan();
    let a = view.axes();
    let mut px = vec![0u8; w * h];
    std::thread::scope(|s| {
        for (n, part) in px.chunks_mut(w * h.div_ceil(6)).enumerate() {
            s.spawn(move || {
                for (i, out) in part.iter_mut().enumerate() {
                    let (x, y) = ((i % w) as f64, (i / w + n * h.div_ceil(6)) as f64);
                    let mut sum = 0.;
                    for (u, v) in [(0.125, 0.375), (0.375, 0.875), (0.625, 0.125), (0.875, 0.625)] {
                        let (mut x, mut y) = (x + u - w as f64 / 2. - view.off.0, y + v - h as f64 / 2. - view.off.1);
                        if view.bend != 0. {
                            let r = (x * x + y * y) / (w * w) as f64 * 4.;
                            (x, y) = (x * (1. - view.bend * r), y * (1. - view.bend * r));
                        }
                        let d = add(add([a[2][0] * f, a[2][1] * f, a[2][2] * f], a[0], x), a[1], y);
                        sum += shade(blocks, view.eye, unit(d));
                    }
                    *out = (sum / 4.).clamp(0., 255.) as u8;
                }
            });
        }
    });
    px
}

/// Film a shot and save it as ordinary lossy H.264.
pub fn film(file: &Path, (w, h): (usize, usize), rate: &str, frames: usize, shot: impl Fn(usize) -> (View, Vec<Block>)) {
    let mut c = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-f", "rawvideo", "-pix_fmt", "gray", "-s", &format!("{w}x{h}"), "-r", rate, "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "21", "-pix_fmt", "yuv420p"])
        .arg(file).stdin(Stdio::piped()).spawn().unwrap();
    {
        let mut pipe = c.stdin.take().unwrap();
        for i in 0..frames {
            let (view, blocks) = shot(i);
            pipe.write_all(&draw(&view, &blocks, w, h)).unwrap();
        }
    }
    assert!(c.wait().unwrap().success());
}

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-camera"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap()
}
pub fn load(v: &Value) -> Value {
    serde_json::from_str(&std::fs::read_to_string(v.as_str().unwrap()).unwrap()).unwrap()
}

/// Where the solved camera file puts a point, worked out from its documented layout only.
pub fn seen_by(solve: &Value, frame: usize, p: V) -> (f64, f64) {
    let c: Vec<f64> = solve["camera"][frame].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    let v = sub(p, [c[0], c[1], c[2]]);
    // Turn by the inverse of the quaternion (w, x, y, z).
    let (w, q) = (c[3], [-c[4], -c[5], -c[6]]);
    let t = cross(q, v);
    let v = add(add(v, t, 2. * w), cross(q, t), 2.);
    let (wide, high) = (solve["size"][0].as_f64().unwrap(), solve["size"][1].as_f64().unwrap());
    let f = solve["focal_over_width"].as_f64().unwrap() * wide;
    (wide / 2. + f * v[0] / -v[2], high / 2. - f * v[1] / -v[2])
}
pub fn at(list: &mut [f64], share: f64) -> f64 {
    list.sort_by(f64::total_cmp);
    list[((list.len() - 1) as f64 * share).round() as usize]
}

pub struct Set {
    pub folder: tempfile::TempDir,
    pub file: PathBuf,
}
/// Films are drawn fresh, or kept in CAMERA_FILMS to save time while working.
pub fn set(name: &str, size: (usize, usize), frames: usize, shot: impl Fn(usize) -> (View, Vec<Block>)) -> Set {
    let folder = tempfile::tempdir().unwrap();
    let kept = std::env::var_os("CAMERA_FILMS").map(PathBuf::from);
    let file = kept.as_deref().unwrap_or(folder.path()).join(format!("{name}.mp4"));
    if !file.exists() {
        film(&file, size, "30", frames, shot);
    }
    Set { folder, file }
}
impl Set {
    pub fn solve(&self, name: &str, mut more: Value) -> Value {
        more["file"] = json!(self.file);
        job("camera_solve", &self.folder.path().join(name), more)
    }
}
