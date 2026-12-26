#![allow(dead_code)]
use realfft::RealFftPlanner;
use serde_json::Value;
use std::{f64::consts::PI, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, sync::OnceLock};

pub const RATE: usize = 48000;

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-voice"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap()
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}
pub fn path(v: &Value) -> PathBuf {
    v.as_str().unwrap_or_else(|| panic!("no file: {v}")).into()
}

/// Interleaved samples exactly as decoded.
pub fn floats(file: &Path) -> Vec<f32> {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-map", "0:a:0", "-f", "f32le", "-"]).output().unwrap();
    o.stdout.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}
pub fn load(file: &Path) -> Vec<f64> {
    floats(file).into_iter().map(f64::from).collect()
}
/// The highest point of a sound rebuilt 16 times finer, by padding its whole spectrum.
pub fn peak16(x: &[f64]) -> f64 {
    let mut plan = RealFftPlanner::<f64>::new();
    let (f, b) = (plan.plan_fft_forward(x.len()), plan.plan_fft_inverse(x.len() * 16));
    let (mut t, mut o) = (x.to_vec(), f.make_output_vec());
    f.process(&mut t, &mut o).unwrap();
    o.last_mut().unwrap().re /= 2.;
    let mut wide = b.make_input_vec();
    wide[..o.len()].copy_from_slice(&o);
    wide[o.len() - 1].im = 0.;
    let mut y = b.make_output_vec();
    b.process(&mut wide, &mut y).unwrap();
    y.iter().fold(0., |m: f64, v| m.max(v.abs())) / x.len() as f64
}
/// One channel of a stereo file.
pub fn ear(file: &Path, which: usize) -> Vec<f64> {
    floats(file).into_iter().skip(which).step_by(2).map(f64::from).collect()
}
pub fn save(file: &Path, x: &[f64], channels: usize) {
    let raw = file.with_extension("raw");
    std::fs::write(&raw, x.iter().flat_map(|s| (*s as f32).to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    ffmpeg(&["-f", "f32le", "-ar", "48000", "-ac", &channels.to_string(), "-i", raw.to_str().unwrap(), "-c:a", "pcm_f32le"], file);
    std::fs::remove_file(raw).unwrap();
}

/// A pulsed buzz with a falling pitch: enough like speech for the level and role rules.
pub fn buzz(seconds: usize, pitch: f64) -> Vec<f64> {
    (0..seconds * RATE).map(|i| {
        let t = i as f64 / RATE as f64;
        let part = t % 0.9;
        let shape = if part < 0.6 { (part * 60.).min(1.) * ((0.6 - part) * 40.).min(1.) } else { 0. };
        let turns = pitch * part - 25. * part * part;
        (1..16).map(|h| (2. * PI * h as f64 * turns).sin() / h as f64).sum::<f64>() * 0.1 * shape
    }).collect()
}
/// A held organ-like note with eight harmonics.
pub fn held(seconds: usize, hz: f64) -> Vec<f64> {
    (0..seconds * RATE).map(|i| {
        let t = i as f64 / RATE as f64;
        (1..9).map(|h| (2. * PI * hz * h as f64 * t).sin() / (h as f64).powf(1.2)).sum::<f64>() * 0.08 * (t * 5.).min(1.).min((seconds as f64 - t) * 5.)
    }).collect()
}
pub fn layout(file: &Path) -> String {
    let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=channels,channel_layout", "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
/// Starts a job and stops it dead once a file in its folder has grown past a size. Returns what is left there.
pub fn stopped(preset: &str, out: &Path, config: Value, watch: &str, size: u64) -> Vec<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-voice")).arg(preset).arg(out).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    // Directory listings lag behind an open file, so ask the file itself.
    while std::fs::File::open(out.join(watch)).and_then(|f| f.metadata()).map_or(true, |m| m.len() < size) {
        assert!(child.try_wait().unwrap().is_none(), "the job ended before it could be stopped");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    // FFmpeg notices the closed pipe a moment later.
    std::thread::sleep(std::time::Duration::from_secs(3));
    let mut left: Vec<String> = std::fs::read_dir(out).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    left
}

/// Windows' own offline voices reading a fixed script. Both were used while tuning the engine.
pub fn voice(name: &str) -> &'static [f64] {
    static DAVID: OnceLock<Vec<f64>> = OnceLock::new();
    static ZIRA: OnceLock<Vec<f64>> = OnceLock::new();
    (if name == "David" { &DAVID } else { &ZIRA }).get_or_init(|| {
        speak(name, "script.txt")
    })
}

pub fn speak(name: &str, script: &str) -> Vec<f64> {
    speak_at(name, script, 0)
}
pub fn speak_at(name: &str, script: &str, speed: i32) -> Vec<f64> {
    let d = tempfile::tempdir().unwrap();
    let common = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common");
    let wav = d.path().join("voice.wav");
    let status = Command::new("powershell.exe").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(common.join("speak.ps1"))
        .arg("-Text").arg(common.join(script)).args(["-Voice", &format!("Microsoft {name} Desktop")])
        .arg("-Wav").arg(&wav).arg("-Words").arg(d.path().join("words")).args(["-Rate", &speed.to_string()]).status().unwrap();
    assert!(status.success(), "This Windows has no {name} voice");
    load(&wav).iter().map(|s| s * 0.7).collect()
}

pub struct Random(pub u64);
impl Random {
    pub fn flat(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as f64 / u64::MAX as f64 * 2. - 1.
    }
}
/// Fan-like: hiss with more weight at the bottom.
pub fn fan(n: usize, seed: u64) -> Vec<f64> {
    let (mut r, mut low) = (Random(seed), 0.);
    (0..n).map(|_| { let w = r.flat(); low = 0.95 * low + 0.05 * w; low * 6. + w * 0.35 }).collect()
}
pub fn power(x: &[f64]) -> f64 {
    x.iter().map(|s| s * s).sum::<f64>() / x.len().max(1) as f64
}
pub fn db(p: f64) -> f64 {
    10. * (p + 1e-15).log10()
}
/// Level of the parts that hold speech.
pub fn spoken(x: &[f64]) -> f64 {
    let p: Vec<f64> = x.chunks(960).map(power).collect();
    let top = p.iter().fold(0., |m: f64, v| m.max(*v));
    let loud: Vec<f64> = p.into_iter().filter(|v| *v > top * 1e-3).collect();
    loud.iter().sum::<f64>() / loud.len() as f64
}
/// Adds noise at a signal-to-noise ratio measured over speech only.
pub fn add(x: &[f64], noise: &[f64], ratio: f64) -> Vec<f64> {
    let g = (spoken(x) / power(noise) / 10f64.powf(ratio / 10.)).sqrt();
    x.iter().zip(noise).map(|(a, b)| a + b * g).collect()
}
/// A made-up room: the direct sound, then dense reflections fading over `seconds`. Returns the room and its first 32 ms.
pub fn room(x: &[f64], seconds: f64, direct: f64, seed: u64) -> (Vec<f64>, Vec<f64>) {
    let (mut r, mut low) = (Random(seed), 0.);
    let mut h: Vec<f64> = (0..(seconds * 1.2 * RATE as f64) as usize).map(|i| {
        low += 0.5 * (r.flat() - low);
        if i < 200 { 0. } else { low * 10f64.powf(-3. * i as f64 / RATE as f64 / seconds) }
    }).collect();
    let g = (10f64.powf(-direct / 10.) / h.iter().map(|v| v * v).sum::<f64>()).sqrt();
    h.iter_mut().for_each(|v| *v *= g);
    h[0] = 1.;
    (convolve(x, &h), convolve(x, &h[..1536]))
}
fn convolve(x: &[f64], h: &[f64]) -> Vec<f64> {
    let n = (x.len() + h.len()).next_power_of_two();
    let mut plan = RealFftPlanner::<f64>::new();
    let (f, b) = (plan.plan_fft_forward(n), plan.plan_fft_inverse(n));
    let go = |s: &[f64]| { let mut t = s.to_vec(); t.resize(n, 0.); let mut o = f.make_output_vec(); f.process(&mut t, &mut o).unwrap(); o };
    let (mut a, c) = (go(x), go(h));
    a.iter_mut().zip(c).for_each(|(a, c)| *a *= c);
    let mut y = vec![0.; n];
    b.process(&mut a, &mut y).unwrap();
    y.truncate(x.len());
    y.iter().map(|v| v / n as f64).collect()
}

/// Mean segmental signal-to-noise ratio over 30 ms pieces that hold speech, limited to -10..35 dB.
pub fn segmental(clean: &[f64], other: &[f64]) -> f64 {
    let pieces: Vec<(f64, f64)> = clean.chunks(1440).zip(other.chunks(1440)).map(|(a, b)| {
        (power(a), power(&a.iter().zip(b).map(|(a, b)| a - b).collect::<Vec<_>>()))
    }).collect();
    let top = pieces.iter().fold(0., |m: f64, p| m.max(p.0));
    let used: Vec<f64> = pieces.iter().filter(|p| p.0 > top * 1e-4).map(|p| (db(p.0) - db(p.1)).clamp(-10., 35.)).collect();
    used.iter().sum::<f64>() / used.len() as f64
}
fn spectra(x: &[f64], size: usize, hop: usize, fft: usize) -> Vec<Vec<f64>> {
    let f = RealFftPlanner::<f64>::new().plan_fft_forward(fft);
    let w: Vec<f64> = (0..size).map(|i| (PI * (i + 1) as f64 / (size + 1) as f64).sin().powi(2)).collect();
    x.windows(size).step_by(hop).map(|s| {
        let mut t: Vec<f64> = s.iter().zip(&w).map(|(a, b)| a * b).collect();
        t.resize(fft, 0.);
        let mut o = f.make_output_vec();
        f.process(&mut t, &mut o).unwrap();
        o.iter().map(|c| c.norm_sqr()).collect()
    }).collect()
}
/// Log-spectral distance in decibels, 125 Hz to 8 kHz, over speech frames, with a floor 60 dB under the peak.
pub fn distance(clean: &[f64], other: &[f64]) -> f64 {
    let (a, b) = (spectra(clean, 1536, 768, 1536), spectra(other, 1536, 768, 1536));
    let sum = |f: &Vec<f64>| f.iter().sum::<f64>();
    let top = a.iter().map(sum).fold(0., f64::max);
    let floor = a.iter().flatten().fold(0., |m: f64, v| m.max(*v)) * 1e-6;
    let used: Vec<f64> = a.iter().zip(&b).filter(|f| sum(f.0) > top * 1e-4).map(|(a, b)| {
        (a[4..256].iter().zip(&b[4..256]).map(|(a, b)| (10. * ((a + floor) / (b + floor)).log10()).powi(2)).sum::<f64>() / 252.).sqrt()
    }).collect();
    used.iter().sum::<f64>() / used.len() as f64
}
/// Short-time objective intelligibility, written from the 2011 paper by Taal and others. Not compared with a reference build.
pub fn stoi(clean: &[f64], other: &[f64]) -> f64 {
    // 48 to 10 kHz: every output sits at one of five offsets between input samples.
    let taps: Vec<Vec<f64>> = (0..5).map(|phase| (0..192).map(|i| {
        let d = (i as f64 - 95. - (phase as f64 * 4.8).fract()) / 4.8;
        let sinc = if d.abs() < 1e-9 { 1. } else { (PI * d).sin() / (PI * d) };
        sinc * (PI * d / 40.2).cos().powi(2) / 4.8
    }).collect()).collect();
    let slow = |x: &[f64]| -> Vec<f64> {
        let mut long = vec![0.; 95];
        long.extend(x);
        long.extend([0.; 100]);
        (0..x.len() * 5 / 24).map(|n| long[n * 24 / 5..].iter().zip(&taps[n % 5]).map(|(a, b)| a * b).sum()).collect()
    };
    let (x, y) = (slow(clean), slow(other));
    let w: Vec<f64> = (0..256).map(|i| (PI * (i + 1) as f64 / 257.).sin().powi(2)).collect();
    let cut = |s: &[f64]| -> Vec<Vec<f64>> { s.windows(256).step_by(128).map(|f| f.iter().zip(&w).map(|(a, b)| a * b).collect()).collect() };
    let (fx, fy) = (cut(&x), cut(&y));
    let top = fx.iter().map(|f| power(f)).fold(0., f64::max);
    let keep: Vec<usize> = (0..fx.len()).filter(|i| power(&fx[*i]) > top * 1e-4).collect();
    let join = |f: &[Vec<f64>]| { let mut o = vec![0.; keep.len() * 128 + 128]; for (n, i) in keep.iter().enumerate() { for (o, v) in o[n * 128..].iter_mut().zip(&f[*i]) { *o += v } } o };
    let bands = |s: &[f64]| -> Vec<Vec<f64>> {
        spectra(s, 256, 128, 512).iter().map(|f| (0..15).map(|b| {
            let c = 150. * 2f64.powf(b as f64 / 3.);
            let at = |hz: f64| (hz / 10000. * 512.).round() as usize;
            f[at(c * 2f64.powf(-1. / 6.))..at(c * 2f64.powf(1. / 6.))].iter().sum::<f64>().sqrt()
        }).collect()).collect()
    };
    let (bx, by) = (bands(&join(&fx)), bands(&join(&fy)));
    let (mut sum, mut n) = (0., 0);
    for m in 30..=bx.len() {
        for b in 0..15 {
            let a: Vec<f64> = bx[m - 30..m].iter().map(|f| f[b]).collect();
            let c: Vec<f64> = by[m - 30..m].iter().map(|f| f[b]).collect();
            let g = (power(&a) / (power(&c) + 1e-30)).sqrt();
            let c: Vec<f64> = c.iter().zip(&a).map(|(c, a)| (c * g).min(a * (1. + 10f64.powf(0.75)))).collect();
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            let (ma, mc) = (mean(&a), mean(&c));
            let cross: f64 = a.iter().zip(&c).map(|(a, c)| (a - ma) * (c - mc)).sum();
            let (va, vc): (f64, f64) = (a.iter().map(|a| (a - ma).powi(2)).sum(), c.iter().map(|c| (c - mc).powi(2)).sum());
            sum += cross / ((va * vc).sqrt() + 1e-30);
            n += 1;
        }
    }
    sum / n as f64
}
/// Power of one steady tone.
pub fn tone(x: &[f64], hz: f64) -> f64 {
    let (mut c, mut s) = (0., 0.);
    for (i, v) in x.iter().enumerate() {
        let (a, w) = (2. * PI * hz * i as f64 / RATE as f64, (PI * (i as f64 + 0.5) / x.len() as f64).sin().powi(2));
        c += v * a.cos() * w;
        s += v * a.sin() * w;
    }
    let n = x.len() as f64 / 2.;
    (c * c + s * s) / (n * n) * 2.
}
/// Keeps only sound above a frequency, by a plain windowed filter.
pub fn above(x: &[f64], hz: f64) -> Vec<f64> {
    let h: Vec<f64> = (-100i32..=100).map(|i| {
        let t = i as f64;
        let low = if i == 0 { 2. * hz / RATE as f64 } else { (2. * PI * hz * t / RATE as f64).sin() / (PI * t) };
        ((i == 0) as i32 as f64 - low) * (PI * t / 202.).cos().powi(2)
    }).collect();
    let mut y = convolve(&x.iter().copied().chain(std::iter::repeat_n(0., 100)).collect::<Vec<_>>(), &h);
    y.drain(..100);
    y
}
/// Stretches of digital silence in the clean voice, at least `least` seconds: (start, end) samples.
pub fn pauses(clean: &[f64], least: f64) -> Vec<(usize, usize)> {
    let top = clean.iter().fold(0., |m: f64, s| m.max(s.abs())) * 1e-3;
    let (mut out, mut from) = (Vec::new(), 0);
    for (i, s) in clean.iter().enumerate() {
        if s.abs() > top {
            if i - from > (least * RATE as f64) as usize { out.push((from, i)) }
            from = i + 1;
        }
    }
    out
}

/// Loudness and true peak from FFmpeg's own meter, which the engine does not use.
pub fn meter(file: &Path) -> (f64, f64) {
    let o = Command::new("ffmpeg").args(["-hide_banner", "-nostats", "-i"]).arg(file).args(["-af", "ebur128=peak=true:framelog=quiet", "-f", "null", "-"]).output().unwrap();
    let log = String::from_utf8_lossy(&o.stderr).into_owned();
    let summary = log.rsplit_once("Summary:").unwrap().1.to_string();
    let read = |k: &str| summary.lines().find_map(|l| l.trim().strip_prefix(k)).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    (read("I:"), read("Peak:"))
}
