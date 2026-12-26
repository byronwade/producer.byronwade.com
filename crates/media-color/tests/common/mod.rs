//! Made pictures with a known camera error, and a check that shares no color code with the
//! crate except Delta E, which is tested against published numbers.
#![allow(dead_code)]
use media_color::color::{delta_e, lab};
use serde_json::{json, Value};
use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

pub const W: usize = 640;
pub const H: usize = 360;
pub type Rgb = [f64; 3];

/// Published sRGB values of a 24-patch chart.
pub const CHART: [[u8; 3]; 24] = [
    [115, 82, 68], [194, 150, 130], [98, 122, 157], [87, 108, 67], [133, 128, 177], [103, 189, 170],
    [214, 126, 44], [80, 91, 166], [193, 90, 99], [94, 60, 108], [157, 188, 64], [224, 163, 46],
    [56, 61, 150], [70, 148, 73], [175, 54, 60], [231, 199, 31], [187, 86, 149], [8, 133, 161],
    [243, 243, 242], [200, 200, 200], [160, 160, 160], [122, 122, 121], [85, 85, 85], [52, 52, 52],
];

pub fn lin(v: f64) -> f64 { if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }
pub fn enc(v: f64) -> f64 { if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 } }

pub struct Dice(pub u64);
impl Dice {
    pub fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn normal(&mut self) -> f64 {
        (-2. * self.roll().max(1e-12).ln()).sqrt() * (std::f64::consts::TAU * self.roll()).cos()
    }
}

#[derive(Clone)]
pub struct Picture(pub Vec<Rgb>); // linear light, may go past 1

pub const AREA: [f64; 4] = [0.05, 0.1, 0.3, 0.4]; // where the chart sits

/// A room of painted, shaded surfaces in white light: about a third near gray, the rest colored.
pub fn room(seed: u64) -> Picture {
    let mut d = Dice(seed);
    let spots: Vec<(f64, f64, Rgb, f64)> = (0..45).map(|_| {
        let level = (d.roll() * 3.6 - 3.9).exp().min(0.85);
        let color = if d.roll() < 0.35 { 0.03 } else { 0.35 };
        let paint = [0, 1, 2].map(|_| (d.normal() * color).exp());
        let y = 0.2126 * paint[0] + 0.7152 * paint[1] + 0.0722 * paint[2];
        (d.roll() * W as f64, d.roll() * H as f64, paint.map(|p| (p / y * level).min(0.95)), d.roll() * 6.)
    }).collect();
    Picture((0..W * H).map(|i| {
        let (x, y) = ((i % W) as f64, (i / W) as f64);
        let s = spots.iter().min_by(|a, b| (a.0 - x).hypot(a.1 - y).total_cmp(&(b.0 - x).hypot(b.1 - y))).unwrap();
        let shade = 0.75 + 0.25 * ((x * 0.02 + s.3).sin() * (y * 0.03 + s.3).cos());
        s.2.map(|c| c * shade)
    }).collect())
}

impl Picture {
    pub fn each(mut self, f: impl Fn(f64, f64, Rgb) -> Rgb) -> Self {
        for (i, c) in self.0.iter_mut().enumerate() {
            *c = f((i % W) as f64 / W as f64, (i / W) as f64 / H as f64, *c);
        }
        self
    }
    /// Patches fill `area` edge to edge, with thin black lines between.
    pub fn chart(self, area: [f64; 4]) -> Self {
        self.each(|x, y, c| {
            let (u, v) = ((x - area[0]) / area[2] * 6., (y - area[1]) / area[3] * 4.);
            if !(0. ..6.).contains(&u) || !(0. ..4.).contains(&v) { return c; }
            if [u.fract(), v.fract()].iter().any(|f| !(0.06..0.94).contains(f)) { return [0.01; 3]; }
            CHART[v as usize * 6 + u as usize].map(|p| lin(p as f64 / 255.))
        })
    }
    /// A wrong camera setting: gains in linear light and stops of exposure.
    pub fn camera(self, gain: Rgb, stops: f64) -> Self {
        self.each(|_, _, c| std::array::from_fn(|i| c[i] * gain[i] * 2f64.powf(stops)))
    }
    pub fn bytes(&self, seed: u64, noise: f64) -> Vec<u8> {
        let mut d = Dice(seed);
        self.0.iter().flatten().flat_map(|v| {
            let v = enc(v.clamp(0., 1.)) + if noise > 0. { d.normal() * noise } else { 0. };
            ((v.clamp(0., 1.) * 65535.) as u16).to_le_bytes()
        }).collect()
    }
    /// One second of video with grain that changes in every frame. Lossless RGB, or usual H.264.
    pub fn save(&self, file: &Path, h264: bool) -> PathBuf {
        let list: Vec<Picture> = vec![self.clone()];
        film(&list, 10, file, h264);
        file.into()
    }
}

/// Each picture is held for `hold` frames at 10 frames a second.
pub fn film(list: &[Picture], hold: usize, file: &Path, h264: bool) {
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgb48le", "-s", &format!("{W}x{H}"), "-r", "10", "-i", "-", "-threads", "2"]);
    if h264 { c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"]) } else { c.args(["-c:v", "ffv1", "-pix_fmt", "gbrp16le"]) };
    let mut child = c.args(if h264 { vec![] } else { vec!["-f", "matroska"] }).arg(file).env_remove("X").stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for (i, p) in list.iter().enumerate() {
        let takes: Vec<Vec<u8>> = (0..2).map(|k| p.bytes((i * 2 + k) as u64 + 77, 0.006)).collect();
        for k in 0..hold { pipe.write_all(&takes[k % 2]).unwrap(); }
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
}

pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-color")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

/// The app's export writes this two-point cube for its sliders. Rebuilt here from
/// scripts/producer_worker.py so that the crate's own formula is not what checks it.
fn slider_cube(g: &Value) -> String {
    let n = |k: &str| g[k].as_f64().unwrap_or_else(|| panic!("no {k} in {g}"));
    let (sat, c, temp, tint) = (1. + n("saturation"), 1. + n("contrast"), n("temperature"), n("tint"));
    let lift = 0.15 * n("exposure") + 0.5 * (1. - c);
    let gains = [1. + temp.min(0.) * 0.3 - tint.max(0.) * 0.1, 1. - tint.abs() * 0.25, 1. - temp.max(0.) * 0.3 + tint.min(0.) * 0.1];
    let mut text = "LUT_3D_SIZE 2\n".to_string();
    for i in 0..8 {
        let p = [i & 1, i >> 1 & 1, i >> 2].map(|v| v as f64);
        let y = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
        let v: Vec<String> = (0..3).map(|k| format!("{:.9}", gains[k] * (c * (y * (1. - sat) + p[k] * sat) + lift))).collect();
        text += &(v.join(" ") + "\n");
    }
    text
}

/// Play one frame through the sliders and an optional file with FFmpeg, and read the picture back.
pub fn graded(file: &Path, time: f64, grade: Option<&Value>, cube: Option<PathBuf>) -> Vec<Rgb> {
    play(file, time, &[(grade, cube)]).remove(0)
}

/// The same for several settings at once.
pub fn play(file: &Path, time: f64, list: &[(Option<&Value>, Option<PathBuf>)]) -> Vec<Vec<Rgb>> {
    let d = tempfile::tempdir().unwrap();
    let n = list.len();
    let pads = |k: &str| (0..n).map(|i| format!("[{k}{i}]")).collect::<String>();
    let mut graph = format!("[0:V:0]format=gbrp16le,split={n}{};", pads("a"));
    for (i, (grade, cube)) in list.iter().enumerate() {
        let mut chain = Vec::new();
        if let Some(g) = grade {
            std::fs::write(d.path().join(format!("s{i}.cube")), slider_cube(g)).unwrap();
            chain.push(format!("lut3d=file=s{i}.cube:interp=trilinear"));
        }
        if let Some(c) = cube {
            std::fs::copy(c, d.path().join(format!("r{i}.cube"))).unwrap();
            chain.push(format!("lut3d=file=r{i}.cube:interp=trilinear"));
        }
        chain.push(format!("scale={W}:{H},format=rgb48le"));
        graph += &format!("[a{i}]{}[b{i}];", chain.join(","));
    }
    graph += &format!("{}concat=n={n}[o]", pads("b"));
    let out = Command::new("ffmpeg").current_dir(d.path()).args(["-v", "error", "-nostdin", "-threads", "2", "-ss", &time.to_string(), "-t", "0.05", "-i"]).arg(std::path::absolute(file).unwrap())
        .args(["-filter_complex", &graph, "-map", "[o]", "-fps_mode", "passthrough", "-f", "rawvideo", "-"]).output().unwrap();
    assert!(out.status.success(), "{} {}", out.status, String::from_utf8_lossy(&out.stderr));
    let px: Vec<Rgb> = out.stdout.chunks_exact(6).map(|b| [0, 2, 4].map(|i| u16::from_le_bytes([b[i], b[i + 1]]) as f64 / 65535.)).collect();
    assert_eq!(px.len(), n * W * H);
    px.chunks(W * H).map(<[Rgb]>::to_vec).collect()
}

/// Chart patches as shot, with the sliders, and with the sliders and the file.
pub fn three(file: &Path, out: &Path, shot: &Value, area: [f64; 4]) -> [Vec<Rgb>; 3] {
    let g = &shot["grade"];
    let v = play(file, 0.3, &[(None, None), (Some(g), None), (Some(g), cube_of(out, shot))]);
    std::array::from_fn(|i| patches(&v[i], area))
}

pub fn cube_of(out: &Path, shot: &Value) -> Option<PathBuf> {
    shot["lut"]["file"].as_str().map(|n| out.join(n))
}

/// Mean color of every chart patch.
pub fn patches(px: &[Rgb], area: [f64; 4]) -> Vec<Rgb> {
    (0..24).map(|i| {
        let (cx, cy) = (area[0] + area[2] * ((i % 6) as f64 + 0.5) / 6., area[1] + area[3] * ((i / 6) as f64 + 0.5) / 4.);
        let (cx, cy) = ((cx * W as f64) as usize, (cy * H as f64) as usize);
        let mut sum = [0.; 3];
        for y in cy - 5..cy + 5 { for x in cx - 5..cx + 5 { (0..3).for_each(|k| sum[k] += px[y * W + x][k] / 100.); } }
        sum
    }).collect()
}

pub fn truth() -> Vec<Rgb> { CHART.iter().map(|p| p.map(|v| v as f64 / 255.)).collect() }

pub fn difference(a: &[Rgb], b: &[Rgb]) -> f64 {
    a.iter().zip(b).map(|(x, y)| delta_e(lab(*x), lab(*y))).sum::<f64>() / a.len() as f64
}
/// Color only: the same comparison with lightness set aside.
pub fn tint_difference(a: &[Rgb], b: &[Rgb]) -> f64 {
    a.iter().zip(b).map(|(x, y)| { let (p, q) = (lab(*x), lab(*y)); (p[1] - q[1]).hypot(p[2] - q[2]) }).sum::<f64>() / a.len() as f64
}
pub fn codes(shot: &Value) -> Vec<String> {
    shot["warnings"].as_array().unwrap_or_else(|| panic!("{shot}")).iter().map(|w| w["code"].as_str().unwrap().to_owned()).collect()
}
pub fn neutral() -> Value { json!({"exposure": 0, "contrast": 0, "temperature": 0, "tint": 0, "saturation": 0}) }

fn mix(a: Rgb, b: Rgb, k: f64) -> Rgb { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k.clamp(0., 1.)) }
fn times(a: Rgb, b: Rgb) -> Rgb { std::array::from_fn(|i| a[i] * b[i]) }

/// Orange sky over dark ground lit by the blue sky above it.
pub fn sunset(seed: u64) -> Picture {
    let r = room(seed);
    r.each(|x, y, c| {
        if y < 0.62 + 0.03 * (x * 20.).sin() {
            let near = (y / 0.62).powi(2);
            let glow = (-((x - 0.6).powi(2) * 8. + (y - 0.6).powi(2) * 10.)).exp();
            mix(mix([0.22, 0.2, 0.3], [0.75, 0.32, 0.09], near), [1.1, 0.7, 0.3], glow)
        } else { times(c, [0.09, 0.11, 0.17]) }
    })
}
/// Narrow blue and magenta light, as LED stage lamps give.
pub fn stage(seed: u64) -> Picture {
    room(seed).each(|x, _, c| times(c, mix([0.05, 0.03, 1.6], [1.4, 0.03, 1.1], x * 1.4 - 0.2)))
}
/// A lamp on the left and a window on the right.
pub fn mixed(seed: u64) -> Picture {
    room(seed).each(|x, _, c| times(c, mix([1.7, 1., 0.35], [0.75, 1., 1.45], (x - 0.4) * 5.)))
}
/// Blue sky with white cloud over green and brown land, in plain daylight.
pub fn landscape(seed: u64) -> Picture {
    let mut d = Dice(seed);
    let p = d.roll() * 6.;
    room(seed).each(|x, y, c| {
        let w = ((x * 9. + p).sin() + (x * 23. + y * 17. + p).sin() * 0.6 + (y * 31.).cos() * 0.5) / 2.1;
        if y < 0.5 { mix(mix([0.12, 0.26, 0.6], [0.4, 0.58, 0.8], y * 2.), [0.8, 0.8, 0.8].map(|v| v * (0.75 + 0.25 * w)), w * 3. - 0.6) }
        else { let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]; times([l; 3], if w > 0. { [0.7, 1.1, 0.4] } else { [1.3, 0.95, 0.6] }) }
    })
}
/// Leaves only: no gray anywhere.
pub fn forest(seed: u64) -> Picture {
    room(seed).each(|x, y, c| { let l = (0.3 * c[0] + 0.6 * c[1] + 0.1 * c[2]).max(0.01); let k = 0.5 + 0.5 * (x * 40. + (y * 30.).sin() * 2.).sin(); times([l; 3], mix([0.45, 1.15, 0.2], [0.95, 1.05, 0.25], k)) })
}
/// Night street: almost black with a few bright lamps.
pub fn night(seed: u64) -> Picture {
    room(seed).each(|x, y, c| { let lamp = [(0.2, 0.3), (0.55, 0.25), (0.8, 0.4)].iter().map(|l| (-((x - l.0).powi(2) * 1.8 + (y - l.1).powi(2)) * 900.).exp()).sum::<f64>(); std::array::from_fn(|i| c[i] * 0.02 + lamp * [1.2, 0.95, 0.7][i]) })
}

/// A lit wall with rectangular furniture, about as bright as an ordinary room. Unlike `room`, it was
/// not used to choose any limit.
pub fn furnished(seed: u64) -> Picture {
    let mut d = Dice(seed);
    let level = 0.25 + 0.25 * d.roll();
    let wall = [0; 3].map(|_| level * (0.88 + 0.24 * d.roll()));
    let things: Vec<([f64; 4], Rgb)> = (0..18).map(|_| {
        let size = [0.06 + 0.35 * d.roll(), 0.08 + 0.48 * d.roll()];
        let level = (d.normal() * 0.8 - 1.6).exp();
        let color = if d.roll() < 0.4 { 0.08 } else { 0.45 };
        ([d.roll() * (1. - size[0]), d.roll() * (1. - size[1]), size[0], size[1]], [0; 3].map(|_| (level * (d.normal() * color).exp()).min(0.9)))
    }).collect();
    room(1).each(|x, y, _| match things.iter().rev().find(|t| (t.0[0]..t.0[0] + t.0[2]).contains(&x) && (t.0[1]..t.0[1] + t.0[3]).contains(&y)) {
        Some((at, c)) => c.map(|v| v * (1.1 - 0.4 * (y - at[1]) / at[3])),
        None => wall.map(|v| v * (1.3 - 0.7 * x)),
    })
}

impl Picture {
    /// The same place from another angle: part of the picture, larger, and mirrored if asked.
    pub fn view(&self, left: f64, top: f64, size: f64, mirror: bool) -> Picture {
        Picture((0..W * H).map(|i| {
            let (x, y) = ((i % W) as f64 / W as f64, (i / W) as f64 / H as f64);
            let x = left + if mirror { 1. - x } else { x } * size;
            self.0[((top + y * size) * H as f64) as usize * W + ((x * W as f64) as usize).min(W - 1)]
        }).collect())
    }
    /// How another camera renders the same light: a different contrast curve and color strength.
    pub fn render(self, power: f64, color: f64) -> Picture {
        self.each(|_, _, c| {
            let c = c.map(|v| 0.18 * (v.max(0.) / 0.18).powf(power));
            let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            c.map(|v| (y + (v - y) * color).max(0.))
        })
    }
}

pub const SLIDERS: [&str; 5] = ["exposure", "contrast", "temperature", "tint", "saturation"];

pub fn slider(shot: &Value, name: &str) -> f64 {
    shot["grade"][name].as_f64().unwrap_or_else(|| panic!("{shot}"))
}
