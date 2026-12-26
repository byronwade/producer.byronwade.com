#![allow(dead_code)]
use serde_json::Value;
use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-master"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut config = config;
    if preset != "verify" { config["threads"] = 4.into() }
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}
pub fn good(preset: &str, out: &Path, config: Value) -> Value {
    let r = job(preset, out, config);
    assert!(r["error"].is_null(), "{r}");
    r
}
pub fn refused(preset: &str, out: &Path, config: Value, words: &str) {
    let r = job(preset, out, config);
    assert!(r["error"].as_str().is_some_and(|e| e.contains(words)), "wanted '{words}', got {r}");
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}
pub fn output(args: &[&str]) -> Vec<u8> {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin"]).args(args).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    done.stdout
}
pub fn text(v: &Value) -> &str { v.as_str().unwrap() }

// Color math written again from the standards, for these tests only. Nothing here comes from the crate.
pub type V3 = [f64; 3];
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Space { S709, S2020Pq, S2020Hlg, P3Pq, DisplayP3, S2020Sdr }
use Space::*;

pub fn pq(nits: f64) -> f64 {
    let y = (nits / 10000.).max(0.).powf(0.1593017578125);
    ((0.8359375 + 18.8515625 * y) / (1. + 18.6875 * y)).powf(78.84375)
}
pub fn unpq(e: f64) -> f64 {
    let p = e.max(0.).powf(1. / 78.84375);
    10000. * ((p - 0.8359375).max(0.) / (18.8515625 - 18.6875 * p)).powf(1. / 0.1593017578125)
}
/// Published matrices to CIE XYZ, to the digits the standards and common references print.
fn xyz(s: Space) -> [V3; 3] {
    match s {
        S709 => [[0.4123908, 0.3575843, 0.1804808], [0.2126390, 0.7151687, 0.0721923], [0.0193308, 0.1191948, 0.9505322]],
        P3Pq | DisplayP3 => [[0.4865709, 0.2656677, 0.1982173], [0.2289746, 0.6917385, 0.0792869], [0.0000000, 0.0451134, 1.0439444]],
        _ => [[0.6369580, 0.1446169, 0.1688810], [0.2627002, 0.6779981, 0.0593017], [0.0000000, 0.0280727, 1.0609851]],
    }
}
pub fn apply(m: [V3; 3], v: V3) -> V3 { m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]) }
fn solve(m: [V3; 3], b: V3) -> V3 {
    let det = |a: [V3; 3]| a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0]) + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    let d = det(m);
    [0, 1, 2].map(|c| { let mut a = m; for r in 0..3 { a[r][c] = b[r] } det(a) / d })
}
/// Move light between primaries through XYZ.
pub fn move_light(from: Space, to: Space, nits: V3) -> V3 { if xyz(from) == xyz(to) { nits } else { solve(xyz(to), apply(xyz(from), nits)) } }
/// What should be shown: a color the target cannot make loses just enough color, at the same luminance, to fit.
/// Found by halving, not by the product's formula. P3 red is such a color in BT.2020, by 0.1%.
pub fn shown(from: Space, to: Space, nits: V3) -> V3 {
    let c = move_light(from, to, nits);
    let gray = luminance(from, nits);
    let mix = |t: f64| c.map(|v| gray + (v - gray) * t);
    if c.iter().all(|v| *v >= 0.) { return c }
    let (mut fits, mut not) = (0., 1.);
    for _ in 0..60 { let t = (fits + not) / 2.; if mix(t).iter().all(|v| *v >= 0.) { fits = t } else { not = t } }
    mix(fits)
}
pub fn luminance(s: Space, nits: V3) -> f64 { apply(xyz(s), nits)[1] }

const A: f64 = 0.17883277;
pub fn signal(s: Space, nits: V3) -> V3 {
    match s {
        S709 | S2020Sdr => nits.map(|n| (n.max(0.) / 203.).powf(1. / 2.4)),
        DisplayP3 => nits.map(|n| { let l = n.max(0.) / 203.; if l <= 0.0031308 { 12.92 * l } else { 1.055 * l.powf(1. / 2.4) - 0.055 } }),
        S2020Pq | P3Pq => nits.map(pq),
        S2020Hlg => {
            // 1000-nit display, system gamma 1.2.
            let y = (0.2627 * nits[0] + 0.678 * nits[1] + 0.0593 * nits[2]) / 1000.;
            nits.map(|n| { let e = if y > 0. { n / 1000. / y.powf(1. / 6.) } else { 0. };
                if e <= 1. / 12. { (3. * e).sqrt() } else { A * (12. * e - (1. - 4. * A)).ln() + 0.5 - A * (4. * A).ln() } })
        }
    }
}
pub fn light(s: Space, e: V3) -> V3 {
    match s {
        S709 | S2020Sdr => e.map(|v| 203. * v.max(0.).powf(2.4)),
        DisplayP3 => e.map(|v| 203. * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }),
        S2020Pq | P3Pq => e.map(unpq),
        S2020Hlg => {
            let l = e.map(|v| if v <= 0.5 { v * v / 3. } else { (((v - (0.5 - A * (4. * A).ln())) / A).exp() + 1. - 4. * A) / 12. });
            let y = 0.2627 * l[0] + 0.678 * l[1] + 0.0593 * l[2];
            l.map(|v| 1000. * v * y.powf(0.2))
        }
    }
}
fn luma(s: Space) -> (f64, f64) { if matches!(s, S709 | DisplayP3) { (0.2126, 0.0722) } else { (0.2627, 0.0593) } }
/// Video range code values at a bit depth, not rounded.
pub fn codes(s: Space, e: V3, bits: i32) -> V3 {
    let ((kr, kb), one) = (luma(s), 2f64.powi(bits - 8));
    let y = kr * e[0] + (1. - kr - kb) * e[1] + kb * e[2];
    [(16. + 219. * y) * one, (128. + 224. * (e[2] - y) / (2. - 2. * kb)) * one, (128. + 224. * (e[0] - y) / (2. - 2. * kr)) * one]
}
pub fn uncode(s: Space, c: V3, bits: i32) -> V3 {
    let ((kr, kb), one) = (luma(s), 2f64.powi(bits - 8));
    let (y, u, v) = ((c[0] / one - 16.) / 219., (c[1] / one - 128.) / 224., (c[2] / one - 128.) / 224.);
    let (r, b) = (y + (2. - 2. * kr) * v, y + (2. - 2. * kb) * u);
    [r, (y - kr * r - kb * b) / (1. - kr - kb), b]
}
fn tags(s: Space) -> [&'static str; 3] {
    match s {
        S709 => ["bt709", "bt709", "bt709"],
        S2020Sdr => ["bt2020", "bt2020-10", "bt2020nc"],
        S2020Pq => ["bt2020", "smpte2084", "bt2020nc"],
        S2020Hlg => ["bt2020", "arib-std-b67", "bt2020nc"],
        P3Pq => ["smpte432", "smpte2084", "bt2020nc"],
        DisplayP3 => ["smpte432", "iec61966-2-1", "bt709"],
    }
}
pub const W: usize = 640;
pub const H: usize = 360;
/// A lossless 16-bit source. Each frame is a list of patches side by side, in nits of that space.
pub fn chart(file: &Path, s: Space, rate: &str, frames: &[Vec<V3>], extra: &[&str]) {
    let raw = file.with_extension("raw");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&raw).unwrap());
    for patches in frames {
        let c: Vec<V3> = patches.iter().map(|p| codes(s, signal(s, *p), 16)).collect();
        for plane in [0, 1, 2] {
            let row: Vec<u8> = (0..W).flat_map(|x| (c[x * c.len() / W][plane].round() as u16).to_le_bytes()).collect();
            for _ in 0..H { out.write_all(&row).unwrap() }
        }
    }
    drop(out);
    let [p, t, m] = tags(s);
    let color = ["-color_primaries", p, "-color_trc", t, "-colorspace", m, "-color_range", "tv"];
    let size = format!("{W}x{H}");
    let mut a = vec!["-f", "rawvideo", "-pix_fmt", "yuv444p16le", "-s", &size, "-r", rate];
    a.extend(color);
    a.extend(["-i", raw.to_str().unwrap()]);
    a.extend(extra);
    a.extend(["-c:v", "ffv1"]);
    a.extend(color);
    ffmpeg(&a, file);
    std::fs::remove_file(raw).unwrap();
}
/// Mean code values at the middle of each patch of one frame, read in the file's own sample format.
pub fn patches(file: &Path, frame: usize, count: usize, format: &str, sub: usize) -> Vec<V3> {
    let pick = format!("select=eq(n\\,{frame})");
    let b = output(&["-i", file.to_str().unwrap(), "-map", "0:v:0", "-vf", &pick, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", format, "-"]);
    let v: Vec<u16> = b.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let widths = [W, W / sub, W / sub];
    let starts = [0, W * H, W * H + W / sub * H];
    assert_eq!(v.len(), W * H + 2 * W / sub * H, "unexpected sample layout");
    (0..count).map(|i| std::array::from_fn(|p| {
        let w = widths[p];
        let (a, b) = ((i * w + w / 4) / count, (i * w + w * 3 / 4) / count);
        let mut sum = 0.;
        for y in H / 4..H * 3 / 4 { for x in a..b { sum += v[starts[p] + y * w + x] as f64 } }
        sum / ((H / 2) * (b - a)) as f64
    })).collect()
}
/// CIE Lab distance (CIEDE 1976) from light, against a white in nits.
pub fn lab(s: Space, nits: V3, white: f64) -> V3 {
    let n = apply(xyz(s), nits);
    let f = |v: f64, w: f64| { let t = v / white / w; if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16. / 116. } };
    let (x, y, z) = (f(n[0], 0.95046), f(n[1], 1.), f(n[2], 1.08906));
    [116. * y - 16., 500. * (x - y), 200. * (y - z)]
}
pub fn distance(a: V3, b: V3) -> f64 { (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() }
pub fn path(v: &Value) -> PathBuf { text(v).into() }
/// Find a box inside a movie header by name and return its body.
pub fn atom(file: &Path, name: &[u8; 4]) -> Option<Vec<u8>> {
    let b = std::fs::read(file).unwrap();
    let (mut at, mut moov) = (0usize, 0..0);
    while at + 16 <= b.len() {
        let n = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let n = match n { 1 => u64::from_be_bytes(b[at + 8..at + 16].try_into().unwrap()) as usize, 0 => b.len() - at, n => n };
        if &b[at + 4..at + 8] == b"moov" { moov = at..at + n }
        at += n;
    }
    let m = &b[moov];
    let i = m.windows(4).position(|w| w == name)?;
    let n = u32::from_be_bytes(m[i - 4..i].try_into().unwrap()) as usize;
    Some(m[i + 4..i - 4 + n].to_vec())
}

/// One second of picture and sound.
pub fn clip(file: &Path) {
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1", "-f", "lavfi", "-i", "sine=d=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], file);
}

/// Time of the first white picture and of the first loud sound.
pub fn flash_and_click(file: &Path) -> (f64, f64) {
    let f = file.to_str().unwrap();
    let y = output(&["-i", f, "-map", "0:v", "-fps_mode", "passthrough", "-vf", "scale=1:1,format=gray", "-f", "rawvideo", "-"]);
    let at = y.iter().position(|v| *v > 128).unwrap();
    let times = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v", "-show_entries", "frame=pts_time", "-of", "csv=p=0", f]).output().unwrap().stdout;
    let time = String::from_utf8(times).unwrap().lines().nth(at).unwrap().trim_end_matches(',').parse().unwrap();
    let s = output(&["-i", f, "-map", "0:a", "-ac", "1", "-ar", "8000", "-f", "s16le", "-"]);
    let click = s.chunks_exact(2).position(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 5000).unwrap();
    (time, click as f64 / 8000.)
}

/// A file of a running or stopped job whose name ends like this, in its folder or in a private folder there.
pub fn found(out: &Path, end: &str) -> Option<PathBuf> {
    let list = |folder: &Path| -> Vec<PathBuf> { std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect() };
    let top = list(out);
    let inner = top.iter().filter(|p| p.is_dir()).flat_map(|p| list(p)).collect::<Vec<_>>();
    top.into_iter().chain(inner).find(|p| p.file_name().unwrap().to_string_lossy().ends_with(end))
}
/// Keep a file open the way FFmpeg does, so that nobody can delete it.
#[cfg(windows)]
pub fn hold(file: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(3).open(file).unwrap()
}
