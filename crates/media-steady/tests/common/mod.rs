//! Made-up footage with a known camera, and a measurer that shares nothing with the
//! crate: it finds magenta discs by color and works out the camera from their centers.
#![allow(dead_code)]
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

pub fn job(preset: &str, out: &Path, mut config: Value) -> Value {
    config["threads"] = 2.into();
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-steady"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap()
}

pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args)
        .args(["-threads", "2"]).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// Camera state: shift in pixels, turn in radians, enlargement.
#[derive(Clone, Copy, Debug)]
pub struct Cam {
    pub x: f64,
    pub y: f64,
    pub turn: f64,
    pub size: f64,
}
pub const STILL: Cam = Cam { x: 0., y: 0., turn: 0., size: 1. };

/// Hand shake from a few sine waves that never line up. `k` = 1 is about 1% of a 960 wide picture.
pub fn shake(t: f64, k: f64) -> Cam {
    let s = |f: f64, p: f64| (std::f64::consts::TAU * f * t + p).sin();
    Cam {
        x: k * (6. * s(1.7, 0.3) + 5. * s(3.3, 1.1) + 3. * s(6.1, 2.)),
        y: k * (5. * s(2.1, 0.9) + 5. * s(4.1, 0.2) + 2.5 * s(7.3, 1.4)),
        turn: k * (0.005 * s(1.3, 0.5) + 0.004 * s(3.7, 2.2)),
        size: 1.,
    }
}
impl Cam {
    pub fn plus(self, o: Cam) -> Cam {
        Cam { x: self.x + o.x, y: self.y + o.y, turn: self.turn + o.turn, size: self.size * o.size }
    }
}

/// Five discs fit one texture tile, so a disc position also tells the texture position.
pub const GAP: f64 = 204.8;
const TILE: usize = 1024;

/// A repeating grey texture with detail at several sizes.
pub fn texture(seed: u32) -> Vec<f32> {
    let hash = |x: usize, y: usize, s: u32| {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ s.wrapping_mul(0xC2B2_AE3D);
        h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
        h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
        ((h ^ (h >> 15)) & 0xffff) as f32 / 65535. - 0.5
    };
    let mut out = vec![110f32; TILE * TILE];
    for (n, (cell, power)) in [(128usize, 70f32), (32, 60.), (8, 45.), (4, 25.)].into_iter().enumerate() {
        let cells = TILE / cell;
        for y in 0..TILE {
            for x in 0..TILE {
                let (cx, cy) = (x / cell, y / cell);
                let ease = |v: f32| v * v * (3. - 2. * v);
                let (u, v) = (ease((x % cell) as f32 / cell as f32), ease((y % cell) as f32 / cell as f32));
                let at = |i: usize, j: usize| hash((cx + i) % cells, (cy + j) % cells, seed + n as u32 * 977);
                let top = at(0, 0) * (1. - u) + at(1, 0) * u;
                let low = at(0, 1) * (1. - u) + at(1, 1) * u;
                out[y * TILE + x] += power * (top * (1. - v) + low * v);
            }
        }
    }
    out
}

pub struct Film<'a> {
    pub w: usize,
    pub h: usize,
    pub fps: f64,
    pub frames: usize,
    pub seed: u32,
    /// Camera at a time in seconds.
    pub cam: &'a dyn Fn(f64) -> Cam,
    /// Share of the frame time the sensor takes to read out all rows.
    pub readout: f64,
    /// Share of the frame time the shutter is open.
    pub shutter: f64,
    /// Last change to each finished RGB picture.
    pub paint: &'a dyn Fn(usize, &mut [u8]),
}
pub fn film<'a>(cam: &'a dyn Fn(f64) -> Cam) -> Film<'a> {
    Film { w: 960, h: 540, fps: 30., frames: 180, seed: 1, cam, readout: 0., shutter: 0., paint: &|_, _| {} }
}

impl Film<'_> {
    pub fn save(&self, args: &[&str], file: &Path) {
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", self.w, self.h)])
            .args(["-r", &self.fps.to_string(), "-i", "pipe:0"]).args(args).args(["-threads", "2"]).arg(file)
            .stdin(Stdio::piped()).spawn().unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let tile = texture(self.seed);
        let mut px = vec![0u8; self.w * self.h * 3];
        for i in 0..self.frames {
            self.draw(&tile, i, &mut px);
            (self.paint)(i, &mut px);
            pipe.write_all(&px).unwrap();
        }
        drop(pipe);
        assert!(child.wait().unwrap().success());
    }
    pub fn plain(&self, file: &Path) {
        self.save(&["-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv420p"], file);
    }

    fn draw(&self, tile: &[f32], i: usize, px: &mut [u8]) {
        let count = if self.shutter > 0. { 9 } else { 1 };
        std::thread::scope(|s| {
            let half = self.h.div_ceil(2);
            for (part, rows) in px.chunks_mut(half * self.w * 3).enumerate() {
                let cams = |y: usize, k: usize| {
                    let open = if count > 1 { (k as f64 / (count - 1) as f64 - 0.5) * self.shutter } else { 0. };
                    let row = (y as f64 + 0.5) / self.h as f64 - 0.5;
                    (self.cam)((i as f64 + open + self.readout * row).max(-1.) / self.fps)
                };
                // The camera is asked for up front because the closure stays on this thread.
                let list: Vec<Cam> = (0..rows.len() / (self.w * 3)).flat_map(|r| (0..count).map(move |k| (r, k)))
                    .map(|(r, k)| cams(part * half + r, k)).collect();
                let (w, h) = (self.w, self.h);
                s.spawn(move || {
                    for (r, row) in rows.chunks_mut(w * 3).enumerate() {
                        let y = (part * half + r) as f64 + 0.5 - h as f64 / 2.;
                        for (x, out) in row.chunks_mut(3).enumerate() {
                            let x = x as f64 + 0.5 - w as f64 / 2.;
                            let (mut grey, mut disc) = (0f32, 0f32);
                            for c in &list[r * count..(r + 1) * count] {
                                let (sin, cos) = (c.turn.sin(), c.turn.cos());
                                let (dx, dy) = ((x - c.x) / c.size, (y - c.y) / c.size);
                                let (u, v) = (cos * dx + sin * dy, -sin * dx + cos * dy);
                                grey += sample(tile, u, v);
                                let (p, q) = ((u / GAP - (u / GAP).round()) * GAP, (v / GAP - (v / GAP).round()) * GAP);
                                disc += (10.5 - p.hypot(q)).clamp(0., 1.) as f32;
                            }
                            let (g, d) = (grey / count as f32, disc / count as f32);
                            out[0] = (g * (1. - d) + 235. * d) as u8;
                            out[1] = (g * (1. - d) + 10. * d) as u8;
                            out[2] = out[0];
                        }
                    }
                });
            }
        });
    }
}

fn sample(tile: &[f32], u: f64, v: f64) -> f32 {
    let (fx, fy) = (u.floor(), v.floor());
    let (a, b) = ((u - fx) as f32, (v - fy) as f32);
    let (x, y) = ((fx as i64).rem_euclid(TILE as i64) as usize, (fy as i64).rem_euclid(TILE as i64) as usize);
    let (x1, y1) = ((x + 1) % TILE, (y + 1) % TILE);
    let p = |x: usize, y: usize| tile[y * TILE + x];
    (p(x, y) * (1. - a) + p(x1, y) * a) * (1. - b) + (p(x, y1) * (1. - a) + p(x1, y1) * a) * b
}

type Spot = (f64, f64);

pub struct Seen {
    pub cams: Vec<Cam>,
    /// Sideways lean of the picture per pixel of height, beyond a pure turn.
    pub skew: Vec<f64>,
    /// Error against the known scene in the outer three pixels, and in the middle. A smeared
    /// or empty border shows as a much larger error at the edge.
    pub edge: f64,
    pub inner: f64,
}

pub fn pictures(file: &Path, w: usize, h: usize, mut each: impl FnMut(&[u8])) {
    let mut child = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-threads", "2", "-i"]).arg(file)
        .args(["-map", "0:v:0", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdout(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdout.take().unwrap();
    let mut px = vec![0u8; w * h * 3];
    while pipe.read_exact(&mut px).is_ok() {
        each(&px);
    }
    assert!(child.wait().unwrap().success());
}

/// Measure the camera in every picture from the discs. `seed` names the scene's texture.
pub fn see(file: &Path, w: usize, h: usize, seed: u32) -> Seen {
    let tile = texture(seed);
    let mut origin = None;
    let mut seen = Seen { cams: vec![], skew: vec![], edge: 0., inner: 0. };
    let mut errors = [(0f64, 0f64); 2];
    let mut last: Option<Cam> = None;
    pictures(file, w, h, |px| {
        let spots = spots(px, w, h);
        assert!(spots.len() >= 4, "only {} discs in picture {}", spots.len(), seen.cams.len());
        let cam = last.unwrap_or_else(|| {
            // Start from the disc nearest the middle and the distance to its nearest neighbour.
            let far = |a: &(f64, f64), b: &(f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
            let m = spots.iter().min_by(|a, b| far(a, &(0., 0.)).total_cmp(&far(b, &(0., 0.)))).unwrap();
            let gap = spots.iter().filter(|s| *s != m).map(|s| far(s, m)).fold(f64::MAX, f64::min);
            Cam { x: m.0, y: m.1, turn: 0., size: gap / GAP }
        });
        let pairs: Vec<(Spot, Spot)> = spots.iter().map(|s| {
            let (dx, dy) = ((s.0 - cam.x) / cam.size, (s.1 - cam.y) / cam.size);
            let (u, v) = (cam.turn.cos() * dx + cam.turn.sin() * dy, -cam.turn.sin() * dx + cam.turn.cos() * dy);
            (((u / GAP).round() * GAP, (v / GAP).round() * GAP), *s)
        }).collect();
        // Full six-number fit: x' = a u + b v + c, y' = d u + e v + f.
        let n = pairs.len() as f64;
        let mean = |f: fn(&(Spot, Spot)) -> f64| pairs.iter().map(f).sum::<f64>() / n;
        let (mu, mv, mx, my) = (mean(|p| p.0.0), mean(|p| p.0.1), mean(|p| p.1.0), mean(|p| p.1.1));
        let sum = |f: &dyn Fn(f64, f64, f64, f64) -> f64| pairs.iter().map(|p| f(p.0.0 - mu, p.0.1 - mv, p.1.0 - mx, p.1.1 - my)).sum::<f64>();
        let (uu, uv, vv) = (sum(&|u, _, _, _| u * u), sum(&|u, v, _, _| u * v), sum(&|_, v, _, _| v * v));
        let det = uu * vv - uv * uv;
        assert!(det > 1., "the discs are in one line");
        let (ux, vx, uy, vy) = (sum(&|u, _, x, _| u * x), sum(&|_, v, x, _| v * x), sum(&|u, _, _, y| u * y), sum(&|_, v, _, y| v * y));
        let (a, b) = ((ux * vv - vx * uv) / det, (vx * uu - ux * uv) / det);
        let (d, e) = ((uy * vv - vy * uv) / det, (vy * uu - uy * uv) / det);
        let (x, y) = (mx - a * mu - b * mv, my - d * mu - e * mv);
        // A horizontal scene line keeps its angle under row skew, so it gives the true turn.
        let now = Cam { x, y, turn: d.atan2(a), size: a.hypot(d) };
        seen.skew.push((b + d) / now.size);
        seen.cams.push(now);
        last = Some(now);
        // Compare with the scene itself, once the tile the first disc sits in is known.
        let wrong = |x: usize, y: usize, o: (f64, f64)| {
            let i = (y * w + x) * 3;
            if px[i].abs_diff(px[i + 1]) > 12 {
                return None; // a disc
            }
            let (dx, dy) = ((x as f64 + 0.5 - w as f64 / 2. - now.x) / now.size, (y as f64 + 0.5 - h as f64 / 2. - now.y) / now.size);
            let (u, v) = (now.turn.cos() * dx + now.turn.sin() * dy, -now.turn.sin() * dx + now.turn.cos() * dy);
            Some((sample(&tile, u + o.0, v + o.1).clamp(0., 255.) as f64 - px[i + 1] as f64).abs())
        };
        let o = *origin.get_or_insert_with(|| {
            let score = |o: (f64, f64)| (h / 4..h * 3 / 4).step_by(17)
                .flat_map(|y| (w / 4..w * 3 / 4).step_by(17).map(move |x| (x, y)))
                .filter_map(|(x, y)| wrong(x, y, o)).sum::<f64>();
            (0..25).map(|k| ((k % 5) as f64 * GAP, (k / 5) as f64 * GAP)).min_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap()
        });
        let mut add = |k: usize, x: usize, y: usize| if let Some(e) = wrong(x, y, o) {
            errors[k].0 += e;
            errors[k].1 += 1.;
        };
        for d in 0..3 {
            for x in (0..w).step_by(5) {
                add(0, x, d);
                add(0, x, h - 1 - d);
            }
            for y in (0..h).step_by(5) {
                add(0, d, y);
                add(0, w - 1 - d, y);
            }
        }
        for y in (h / 4..h * 3 / 4).step_by(13) {
            for x in (w / 4..w * 3 / 4).step_by(13) {
                add(1, x, y);
            }
        }
    });
    seen.edge = errors[0].0 / errors[0].1;
    seen.inner = errors[1].0 / errors[1].1;
    seen
}

/// Centres of whole magenta discs, from the middle of the picture.
fn spots(px: &[u8], w: usize, h: usize) -> Vec<(f64, f64)> {
    let pink = |i: usize| (px[i * 3].min(px[i * 3 + 2]) as f64 - px[i * 3 + 1] as f64).max(0.);
    let mut done = vec![false; w * h];
    let mut list = Vec::new();
    for i in 0..w * h {
        if done[i] || pink(i) < 90. {
            continue;
        }
        let (mut stack, mut cells) = (vec![i], Vec::new());
        done[i] = true;
        let mut whole = true;
        while let Some(i) = stack.pop() {
            cells.push(i);
            let (x, y) = (i % w, i / w);
            if x < 3 || y < 3 || x + 3 >= w || y + 3 >= h {
                whole = false;
                continue;
            }
            for j in [i - 1, i + 1, i - w, i + w] {
                if !done[j] && pink(j) > 25. {
                    done[j] = true;
                    stack.push(j);
                }
            }
        }
        if whole && cells.len() > 60 {
            let (mut s, mut sx, mut sy) = (0., 0., 0.);
            for i in cells {
                let p = pink(i);
                s += p;
                sx += p * ((i % w) as f64 + 0.5);
                sy += p * ((i / w) as f64 + 0.5);
            }
            list.push((s, (sx / s - w as f64 / 2., sy / s - h as f64 / 2.)));
        }
    }
    // A disc that something half covers has its center in the wrong place.
    let full = list.iter().map(|d| d.0).fold(0., f64::max);
    list.into_iter().filter(|d| d.0 > 0.94 * full).map(|d| d.1).collect()
}

/// Shake left in a camera path: distance from its own half-second running average, in pixels.
pub fn jitter(cams: &[Cam], fps: f64, w: f64, h: f64) -> f64 {
    let reach = (fps * 0.25) as usize;
    let spread = ((w * w + h * h) / 12.).sqrt();
    let (mut sum, mut n) = (0., 0.);
    for i in reach..cams.len() - reach {
        let near = &cams[i - reach..=i + reach];
        let mean = |f: fn(&Cam) -> f64| near.iter().map(f).sum::<f64>() / near.len() as f64;
        let c = cams[i];
        sum += (c.x - mean(|c| c.x)).powi(2) + (c.y - mean(|c| c.y)).powi(2) + ((c.turn - mean(|c| c.turn)) * spread).powi(2);
        n += 1.;
    }
    f64::sqrt(sum / n)
}

pub const PICTURE: &str = "testsrc2=s=640x360:r=30";
pub const TONE: &str = "0.4*sin(2*PI*300*t)";
pub const FAST: [&str; 4] = ["-c:v", "libx264", "-preset", "ultrafast"];

/// A moving detailed scene that shares nothing with the other fixtures.
pub fn shaky_card(file: &Path) {
    let mut a = vec!["-f", "lavfi", "-i", "testsrc2=s=780x460:r=30:d=2", "-vf", "crop=640:360:x='60+14*sin(n*0.9)':y='50+10*sin(n*0.7+2)'"];
    a.extend(FAST);
    ffmpeg(&a, file);
}
pub fn card_with_sound(seconds: &str, sound: &str, more: &[&str], file: &Path) {
    let mut a = vec!["-f", "lavfi", "-t", seconds, "-i", PICTURE, "-f", "lavfi", "-i", sound];
    a.extend(FAST);
    a.extend(["-c:a", "pcm_s16le"]);
    a.extend(more);
    ffmpeg(&a, file);
}
pub fn say(program: &str, args: &[&str], file: &Path, after: &[&str]) -> Vec<u8> {
    Command::new(program).args(args).arg(file).args(after).output().unwrap().stdout
}
pub fn has(r: &Value, kind: &str) -> bool {
    r["flags"].as_array().unwrap_or_else(|| panic!("{r}")).iter().any(|f| f["type"] == kind)
}
