#![allow(dead_code)]
//! Made-up shots whose true background is known, and measurements that share no code with the crate.
use serde_json::Value;
use std::{io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};

/// A temporary folder, or a kept one when PLATE_KEEP names a folder.
pub struct Dir(PathBuf, bool);
impl Dir {
    pub fn new(name: &str) -> Dir {
        let keep = std::env::var_os("PLATE_KEEP");
        let base = keep.as_ref().map_or(std::env::temp_dir(), |k| k.into());
        let d = base.join(if keep.is_some() { format!("plate-{name}") } else { format!("plate-{name}-{}", std::process::id()) });
        std::fs::create_dir_all(&d).unwrap();
        Dir(d, keep.is_some())
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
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
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-plate")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

pub fn ok(preset: &str, out: &Path, config: Value) -> Value {
    let r = job(preset, out, config);
    assert!(r["error"].is_null(), "{r}");
    r
}

fn hash(x: i64, y: i64, k: u32) -> f32 {
    let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ k.wrapping_mul(0xC2B2_AE3D);
    v = (v ^ (v >> 15)).wrapping_mul(0x2C1B_3C6D);
    v = (v ^ (v >> 12)).wrapping_mul(0x297A_2D39);
    ((v ^ (v >> 15)) & 0xffff) as f32 / 65535.
}

fn cloud(x: f64, y: f64, k: u32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let s = |t: f64| (t * t * (3. - 2. * t)) as f32;
    let (u, v) = (s(x - i), s(y - j));
    let h = |a: i64, b: i64| hash(i as i64 + a, j as i64 + b, k);
    (h(0, 0) * (1. - u) + h(1, 0) * u) * (1. - v) + (h(0, 1) * (1. - u) + h(1, 1) * u) * v
}

/// How much of a pixel at `v` a line from `a` to `b` covers, repeated every `every`. A step that is either on
/// or off would move in jumps when the camera moves by parts of a pixel, which no real camera shows.
fn line(v: f64, a: f64, b: f64, every: f64) -> f32 {
    let off = (v - (a + b) / 2. + every / 2.).rem_euclid(every) - every / 2.;
    ((b - a) / 2. - off.abs() + 0.5).clamp(0., 1.) as f32
}

fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k)
}

/// The color of the world at a spot, in units of one pixel at normal size: a street front with bricks,
/// windows, a plain wall and stained plaster.
fn world(x: f64, y: f64) -> [f32; 3] {
    let stain = cloud(x / 90., y / 70., 1) * 0.6 + cloud(x / 23., y / 19., 2) * 0.3 + cloud(x / 6., y / 5., 3) * 0.1;
    let wall = |part: i64| match part.rem_euclid(3) {
        0 => {
            // Rows and bricks change in the middle of the mortar.
            let row = ((y - 1.) / 12.).floor();
            let along = x + row.rem_euclid(2.) * 13.;
            let tone = hash(((along - 1.) / 26.).floor() as i64, row as i64, 5) * 40.;
            mix([128. + tone, 72. + tone * 0.6, 58. + tone * 0.4], [168., 160., 150.], line(along, 0., 2., 26.).max(line(y, 0., 2., 12.)))
        }
        1 => [176., 170., 150.],
        _ => [92., 112., 124.],
    };
    let part = (x / 210. + 0.5).floor();
    let mut c = mix(wall(part as i64 - 1), wall(part as i64), ((x - part * 210.) + 0.5).clamp(0., 1.) as f32);
    let glass = cloud(x / 40., y / 14., 8) * 60.;
    c = mix(c, [214., 210., 200.], line(x, 50., 150., 210.) * line(y, 40., 130., 170.));
    c = mix(c, [40. + glass, 56. + glass, 74. + glass], line(y, 47., 123., 170.) * (line(x, 57., 97., 210.) + line(x, 103., 143., 210.)));
    c.map(|c| (c + (stain - 0.5) * 60.).clamp(4., 250.))
}

/// The same color at a chosen brightness.
fn even(c: [f32; 3], bright: f32) -> [f32; 3] {
    let y = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    c.map(|c| c + bright - y)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Back {
    Solid,
    /// The whole background slides by itself behind a still frame at the rim.
    Slides,
    /// Rippling like water.
    Water,
    /// A nearer row of posts moves faster than the wall as the camera slides.
    Deep,
    /// The wall with a sign that turns from orange to blue in the middle of the shot, as bright as before.
    Sign,
    /// The wall with a strip of light that slowly goes through all colors.
    Strip,
    /// A plain wall with a faint slope of light and two small dark marks.
    Plain,
}

pub type Moves = fn(f64) -> [f64; 5];

#[derive(Clone)]
pub struct Film {
    pub w: usize,
    pub h: usize,
    pub n: usize,
    /// Shift across, down, turn, size and tilt of the camera, over the shot from 0 to 1.
    pub camera: Moves,
    pub back: Back,
    /// Brightness and slope of the light over the shot.
    pub light: fn(f64) -> (f32, f32),
    /// Where the object is, from 0 to 1 each way, or nothing.
    pub object: fn(f64) -> Option<(f64, f64)>,
    /// Something else that passes and is not marked.
    pub passer: Option<fn(f64) -> (f64, f64)>,
    pub size: f64,
    pub grain: f32,
    /// Black bars at the top and bottom, as a share of the height.
    pub bars: f64,
    /// A logo that stays in place on the screen.
    pub logo: bool,
}

pub const STILL: Moves = |_| [0., 0., 0., 1., 0.];
pub const PAN: Moves = |t| [t * 420., t * 30., 0., 1., 0.];
pub const ZOOM: Moves = |t| [t * 40., 0., 0., 1. + t * 0.35, 0.];
pub const HAND: Moves = |t| {
    let s = |f: f64, p: f64| (t * f + p).sin();
    [s(23., 0.) * 9. + s(57., 1.) * 3. + t * 60., s(19., 2.) * 7. + s(49., 0.5) * 2.5, s(17., 1.) * 0.012 + s(41., 2.) * 0.004, 1. + s(13., 0.) * 0.012, s(15., 1.5) * 1.5e-5]
};
pub const WALK: fn(f64) -> Option<(f64, f64)> = |t| Some((0.12 + 0.76 * t, 0.58 + 0.02 * (t * 40.).sin()));
pub const EVEN: fn(f64) -> (f32, f32) = |_| (1., 0.);

impl Film {
    pub fn new(camera: Moves) -> Film {
        Film { w: 640, h: 360, n: 48, camera, back: Back::Solid, light: EVEN, object: WALK, passer: None, size: 1., grain: 2.5, bars: 0., logo: false }
    }
    fn share(&self, i: usize) -> f64 {
        i as f64 / (self.n - 1).max(1) as f64
    }
    /// From a pixel to the world.
    pub fn out(&self, i: usize, x: f64, y: f64) -> (f64, f64) {
        let [sx, sy, turn, size, tilt] = (self.camera)(self.share(i));
        let k = self.w as f64 / 640.;
        let (u, v) = ((x + 0.5 - self.w as f64 / 2.) / k, (y + 0.5 - self.h as f64 / 2.) / k);
        let d = (1. + tilt * u * 640. / 100.) * size;
        let (u, v) = (u / d, v / d);
        (u * turn.cos() - v * turn.sin() + sx + 900., u * turn.sin() + v * turn.cos() + sy + 500.)
    }
    /// From the world to a pixel. Only right without tilt.
    pub fn back_to(&self, i: usize, x: f64, y: f64) -> (f64, f64) {
        // A few rounds of correction are enough for these small movements.
        let (mut px, mut py) = (self.w as f64 / 2., self.h as f64 / 2.);
        let k = self.w as f64 / 640.;
        for _ in 0..14 {
            let (a, b) = self.out(i, px, py);
            px += (x - a) * k * 0.9;
            py += (y - b) * k * 0.9;
        }
        (px, py)
    }
    fn color(&self, i: usize, x: f64, y: f64) -> [f32; 3] {
        let t = self.share(i);
        let (wx, wy) = self.out(i, x, y);
        let mut c = match self.back {
            Back::Solid => world(wx, wy),
            Back::Slides => {
                let rim = x < self.w as f64 * 0.04 || y < self.h as f64 * 0.06;
                if rim { world(wx, wy) } else { world(wx + t * 300., wy + 8. * t) }
            }
            Back::Water => {
                let s = t * 60.;
                let (dx, dy) = ((wy / 9. + s).sin() * 3.5 + (wx / 31. - s * 0.7).sin() * 4., (wx / 14. - s * 1.3).sin() * 2.5);
                let c = cloud((wx + dx) / 14., (wy + dy) / 5., 21) * 90. + cloud((wx - dx) / 5., (wy + dy) / 3., 22) * 40.;
                [30. + c * 0.7, 60. + c * 0.9, 80. + c]
            }
            Back::Sign if (0.42..0.6).contains(&(x / self.w as f64)) && (0.4..0.75).contains(&(y / self.h as f64)) => even(if t < 0.5 { [170., 90., 60.] } else { [40., 110., 200.] }, 115.),
            Back::Strip if (0.3..0.75).contains(&(x / self.w as f64)) && (0.45..0.57).contains(&(y / self.h as f64)) => {
                let a = t as f32 * 3.;
                even([0., 2.09, 4.19].map(|p: f32| 120. + 90. * (a - p).cos()), 120.)
            }
            Back::Sign | Back::Strip => world(wx, wy),
            Back::Plain => {
                let mark = |x: f64, y: f64| line(wx - x, 0., 15., 9e9) * line(wy - y, 0., 20., 9e9);
                let s = ((wx - 500.) * 0.02) as f32;
                mix([140. + s, 140. + s, 150. + s], [45., 45., 50.], mark(920., 540.).max(mark(1080., 480.)))
            }
            Back::Deep => {
                let shift = (self.camera)(t)[0] * 0.35;
                let c = 60. + cloud((wx + shift) / 9., wy / 20., 31) * 90.;
                mix(world(wx, wy), [c, c * 0.9, c * 0.7], line(wx + shift, 0., 26., 150.))
            }
        };
        let (gain, slope) = (self.light)(t);
        let (sx, sy) = ((x + 0.5) / self.w as f64, (y + 0.5) / self.h as f64);
        if sy < self.bars || sy > 1. - self.bars {
            return [0.; 3];
        }
        if self.logo && (0.72..0.92).contains(&sx) && (0.62..0.78).contains(&sy) {
            return if (0.75..0.89).contains(&sx) && (0.66..0.74).contains(&sy) { [20., 20., 120.] } else { [245.; 3] };
        }
        let l = gain + slope * (x / self.w as f64 - 0.5) as f32;
        c.iter_mut().for_each(|c| *c = (*c * l).clamp(0., 255.));
        c
    }
    /// How much of a pixel the object covers, and its color: a coat, a head, and loose hair.
    pub fn cover(&self, i: usize, x: f64, y: f64) -> (f32, [f32; 3]) {
        let Some((ox, oy)) = (self.object)(self.share(i)) else { return (0., [0.; 3]) };
        let k = self.w as f64 / 640. * self.size;
        let (u, v) = ((x + 0.5 - ox * self.w as f64) / k, (y + 0.5 - oy * self.h as f64) / k);
        let soft = |d: f64| ((0.5 - d * k) as f32).clamp(0., 1.);
        let body = soft(((u / 26.).hypot((v - 25.) / 58.) - 1.) * 26.);
        let head = soft((u.hypot(v + 48.)) - 17.);
        // Strands fan out from the head and thin toward their ends.
        let (r, a) = (u.hypot(v + 50.), (u).atan2(-(v + 50.)));
        let mut hair = 0f32;
        if r > 12. && r < 36. && a.abs() < 2.2 {
            let bend = (r - 15.) * 0.012;
            let strand = ((a + bend) * 30.).sin().abs() as f32;
            let thin = 1. - ((r - 15.) / 21.).clamp(0., 1.) as f32;
            hair = ((strand - (1. - 0.75 * thin)) * 3.).clamp(0., 1.) * (0.35 + 0.65 * thin);
        }
        let cover = body.max(head).max(hair);
        let coat = 30. * cloud(u / 7., v / 9., 41);
        let color = if body >= head && body >= hair { [176. + coat, 40. + coat, 46.] } else if head > 0.5 && v > -52. && hair < 0.9 { [214., 170., 140.] } else { [46., 30., 22.] };
        (cover, color)
    }
    /// A hasty mask: hard edges that jump about, hair only half covered.
    pub fn rough(&self, i: usize) -> Vec<u16> {
        let mut m = vec![0u16; self.w * self.h];
        let Some((ox, oy)) = (self.object)(self.share(i)) else { return m };
        let k = self.w as f64 / 640. * self.size;
        for (n, m) in m.iter_mut().enumerate() {
            let (u, v) = (((n % self.w) as f64 + 0.5 - ox * self.w as f64) / k, ((n / self.w) as f64 + 0.5 - oy * self.h as f64) / k);
            let jump = |a: f64| (cloud(a * 2. + 50., i as f64 * 3.7, 77) as f64 - 0.5) * 5.;
            let body = ((u / 26.).hypot((v - 25.) / 58.) - 1.) * 26. < 1. + jump(v.atan2(u));
            let hair = u.hypot(v + 50.) < (if u.atan2(-(v + 50.)).abs() < 2.2 { 27. } else { 17. }) + jump(v.atan2(u) + 9.);
            *m = if body || hair { 65535 } else { 0 };
        }
        m
    }
    fn passing(&self, i: usize, x: f64, y: f64) -> f32 {
        self.passer.map_or(0., |p| {
            let (a, b) = p(self.share(i));
            let k = self.w as f64 / 640.;
            let r = ((x - a * self.w as f64) / k / 22.).hypot((y - b * self.h as f64) / k / 60.);
            ((1. - r) * 22. * k + 0.5).clamp(0., 1.) as f32
        })
    }
    /// One picture as red, green and blue, with what covers each pixel.
    pub fn draw(&self, i: usize, object: bool, grain: bool) -> (Vec<u8>, Vec<u16>) {
        let (w, h) = (self.w, self.h);
        let mut rgb = vec![0u8; w * h * 3];
        let mut mask = vec![0u16; w * h];
        let rows: Vec<_> = rgb.chunks_mut(w * 3 * h.div_ceil(4)).zip(mask.chunks_mut(w * h.div_ceil(4))).enumerate().collect();
        std::thread::scope(|s| {
            for (part, (rgb, mask)) in rows {
                s.spawn(move || {
                    let top = part * h.div_ceil(4);
                    for (k, m) in mask.iter_mut().enumerate() {
                        let (x, y) = ((k % w) as f64, (top + k / w) as f64);
                        let (mut c, mut cover) = ([0f32; 3], 0f32);
                        for (dx, dy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                            let (x, y) = (x + dx, y + dy);
                            let mut b = self.color(i, x, y);
                            b = mix(b, [240., 220., 60.], self.passing(i, x, y));
                            if object {
                                let (a, o) = self.cover(i, x, y);
                                cover += a / 4.;
                                (0..3).for_each(|j| b[j] += (o[j] - b[j]) * a);
                            }
                            (0..3).for_each(|j| c[j] += b[j] / 4.);
                        }
                        *m = (cover * 65535. + 0.5) as u16;
                        for j in 0..3 {
                            let g = |s: u32| hash(k as i64 + (top * w) as i64, i as i64 * 7 + j as i64, s) - 0.5;
                            // Four even draws make a bell.
                            let e = if grain { (g(91) + g(92) + g(93) + g(94)) * 1.732 * self.grain } else { 0. };
                            rgb[k * 3 + j] = (c[j] + e + 0.5).clamp(0., 255.) as u8;
                        }
                    }
                });
            }
        });
        (rgb, mask)
    }

    /// Write shot.mov, truth.mov and mask.mov.
    pub fn save(&self, d: &Dir) {
        if d.1 && d.at("done").exists() {
            return;
        }
        let codec = ["-c:v", "ffv1", "-g", "1", "-pix_fmt", "yuv420p"];
        let mut shot = pipe(&d.at("shot.mov"), "rgb24", self.w, self.h, &codec);
        let mut truth = pipe(&d.at("truth.mov"), "rgb24", self.w, self.h, &codec);
        let mut mask = pipe(&d.at("mask.mov"), "gray16le", self.w, self.h, &["-c:v", "ffv1", "-g", "1"]);
        let mut rough = pipe(&d.at("rough.mov"), "gray16le", self.w, self.h, &["-c:v", "ffv1", "-g", "1"]);
        let bytes = |m: &[u16]| m.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
        for i in 0..self.n {
            let (rgb, m) = self.draw(i, true, true);
            shot.stdin.as_mut().unwrap().write_all(&rgb).unwrap();
            truth.stdin.as_mut().unwrap().write_all(&self.draw(i, false, false).0).unwrap();
            mask.stdin.as_mut().unwrap().write_all(&bytes(&m)).unwrap();
            rough.stdin.as_mut().unwrap().write_all(&bytes(&self.rough(i))).unwrap();
        }
        for mut c in [shot, truth, mask, rough] {
            drop(c.stdin.take());
            assert!(c.wait().unwrap().success());
        }
        std::fs::write(d.at("done"), "").unwrap();
    }
}

pub fn pipe(to: &Path, format: &str, w: usize, h: usize, codec: &[&str]) -> std::process::Child {
    Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", format, "-s", &format!("{w}x{h}"), "-r", "24", "-i", "-", "-threads", "2"])
        .args(codec).arg(to).stdin(Stdio::piped()).spawn().unwrap()
}

/// The brightness plane of every picture, as the file holds it.
pub fn luma(file: &Path) -> Vec<Vec<u8>> {
    plane(file, "y")
}

/// One plane of every picture, a color plane brought to full size.
pub fn plane(file: &Path, which: &str) -> Vec<Vec<u8>> {
    let size = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"]).arg(file).output().unwrap();
    let size = String::from_utf8(size.stdout).unwrap();
    let n: usize = size.trim().split(',').filter(|v| !v.is_empty()).map(|v| v.parse::<usize>().unwrap()).product();
    let mut c = Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(file).args(["-vf", &if which == "y" { "extractplanes=y".into() } else { format!("extractplanes={which},scale=iw*2:ih*2:flags=neighbor") }, "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).stdout(Stdio::piped()).spawn().unwrap();
    let mut out = c.stdout.take().unwrap();
    let mut all = Vec::new();
    loop {
        let mut f = vec![0; n];
        if out.read_exact(&mut f).is_err() {
            break;
        }
        all.push(f);
    }
    c.wait().unwrap();
    all
}

pub fn grays(file: &Path, n: usize) -> Vec<Vec<u16>> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(file).args(["-f", "rawvideo", "-pix_fmt", "gray16le", "-"]).output().unwrap().stdout;
    out.chunks(n * 2).map(|f| f.chunks(2).map(|v| u16::from_le_bytes([v[0], v[1]])).collect()).collect()
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Score {
    /// Error of the filled part against the true background without grain, in 8-bit steps, and as dB.
    pub off: f64,
    pub db: f64,
    /// The same for the untouched picture around it, which holds only grain.
    pub floor_db: f64,
    /// Error after averaging away the grain in small squares.
    pub slow: f64,
    /// Change of the error from one picture to the next, in the hole and around it.
    pub flicker: f64,
    pub flicker_floor: f64,
    /// Shares of the object's own pixels.
    pub filled: f64,
    pub doubt: f64,
    pub empty: f64,
    /// Of the object pixels looked up in every picture: those whose background no picture shows, those of
    /// them that were filled all the same, and those left empty although some picture does show them.
    pub asked: usize,
    pub hidden: usize,
    pub invented: usize,
    pub missed: usize,
    /// Small squares called filled for certain, and those of them that are not what is really there.
    pub sure: usize,
    pub wrong: usize,
    /// How far the worst of the certain ones is off, in brightness or color.
    pub worst: f64,
}

/// Compare a result with the truth, inside the object only.
pub fn score(film: &Film, d: &Dir, r: &Value) -> Score {
    let path = |k: &str| PathBuf::from(r[k].as_str().unwrap());
    let (new, truth) = (luma(&path("clean")), luma(&d.at("truth.mov")));
    let color: Vec<_> = ["u", "v"].iter().map(|p| (plane(&path("clean"), p), plane(&d.at("truth.mov"), p))).collect();
    let (empty, doubt) = (luma(&path("unfilled_mask")), luma(&path("doubtful_mask")));
    let (w, h) = (film.w, film.h);
    assert_eq!(new.len(), film.n);
    let covers = grays(&d.at("mask.mov"), w * h);
    let (mut s, mut n, mut m) = (Score::default(), 0f64, 0f64);
    let (mut sum, mut floor, mut flick, mut fn_, mut flick0, mut fn0, mut slow, mut sn) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
    let mut all = 0f64;
    for i in 0..film.n {
        let e = |i: usize, k: usize| new[i][k] as f64 - truth[i][k] as f64;
        for k in 0..w * h {
            let (x, y) = (k % w, k / w);
            if covers[i][k] > 1311 {
                all += 1.;
                if i % 4 == 0 && x % 3 == 0 && y % 3 == 0 && film.back == Back::Solid && film.bars == 0. && !film.logo {
                    let at = film.out(i, x as f64, y as f64);
                    let seen = (0..film.n).any(|j| {
                        let (u, v) = film.back_to(j, at.0, at.1);
                        u > -0.5 && v > -0.5 && u < w as f64 - 0.5 && v < h as f64 - 0.5 && covers[j][(v.round() as usize).min(h - 1) * w + (u.round() as usize).min(w - 1)] <= 1311
                    });
                    let open = empty[i][k] > 128;
                    s.hidden += !seen as usize;
                    s.invented += (!seen && !open) as usize;
                    s.missed += (seen && open) as usize;
                    s.asked += 1;
                }
                if empty[i][k] > 128 {
                    s.empty += 1.;
                    continue;
                }
                if doubt[i][k] > 128 { s.doubt += 1. } else { s.filled += 1. }
                n += 1.;
                sum += e(i, k).powi(2);
                if i > 0 && covers[i - 1][k] > 1311 && empty[i - 1][k] < 128 {
                    flick += (e(i, k) - e(i - 1, k)).powi(2);
                    fn_ += 1.;
                }
                if x % 6 == 0 && y % 6 == 0 && x + 6 < w && y + 6 < h && (0..36).all(|q| { let k = k + q % 6 + q / 6 * w; covers[i][k] > 1311 && empty[i][k] < 128 }) {
                    let mean = (0..36).map(|q| e(i, k + q % 6 + q / 6 * w)).sum::<f64>() / 36.;
                    slow += mean.powi(2);
                    let sure = (0..36).all(|q| doubt[i][k + q % 6 + q / 6 * w] < 128);
                    s.sure += sure as usize;
                    // Four pixels share one color pixel, so the color of a stripe reaches one pixel past it.
                    let shares = |k: usize| { let k = k / w / 2 * 2 * w + k % w / 2 * 2; [k, k + 1, k + w, k + w + 1].iter().any(|k| empty[i][*k] > 128) };
                    let own: Vec<usize> = (0..36).map(|q| k + q % 6 + q / 6 * w).filter(|k| !shares(*k)).collect();
                    let tint = color.iter().map(|(new, truth)| (own.iter().map(|k| new[i][*k] as f64 - truth[i][*k] as f64).sum::<f64>() / own.len().max(1) as f64).abs()).fold(0., f64::max);
                    s.worst = s.worst.max(if sure { mean.abs().max(tint) } else { 0. });
                    s.wrong += (sure && mean.abs().max(tint) > 12.) as usize;
                    sn += 1.;
                }
            } else if x % 4 == 0 && y % 4 == 0 && covers[i][k] == 0 && (x as f64 - w as f64 / 2.).abs() < w as f64 * 0.4 {
                m += 1.;
                floor += e(i, k).powi(2);
                if i > 0 {
                    flick0 += (e(i, k) - e(i - 1, k)).powi(2);
                    fn0 += 1.;
                }
            }
        }
    }
    let db = |v: f64| 10. * (255f64.powi(2) / v.max(1e-9)).log10();
    s.off = (sum / n.max(1.)).sqrt();
    s.db = db(sum / n.max(1.));
    s.floor_db = db(floor / m.max(1.));
    s.slow = (slow / sn.max(1.)).sqrt();
    s.flicker = (flick / fn_.max(1.)).sqrt();
    s.flicker_floor = (flick0 / fn0.max(1.)).sqrt();
    s.filled /= all.max(1.);
    s.doubt /= all.max(1.);
    s.empty /= all.max(1.);
    s
}
