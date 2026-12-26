#![allow(dead_code)]
//! Shared test helpers. Measurements here are written apart from the crate's own.
use realfft::RealFftPlanner;
use serde_json::Value;
use std::{io::Write, path::Path, process::{Command, Stdio}};

pub const RATE: usize = 48000;

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-foley")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}
pub fn good(v: Value) -> Value {
    assert!(v["error"].is_null(), "{v}");
    v
}
pub fn refused(v: &Value, words: &str) {
    let e = v["error"].as_str().unwrap_or_else(|| panic!("should be refused: {v}"));
    assert!(e.contains(words), "{e}");
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}
/// Decode with FFmpeg to separate channels.
pub fn sound(file: &Path, channels: usize) -> Vec<Vec<f32>> {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-map", "0:a:0", "-ac", &channels.to_string(), "-ar", "48000", "-f", "f32le", "-"]).output().unwrap();
    assert!(o.status.success());
    let all: Vec<f32> = o.stdout.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    (0..channels).map(|c| all.iter().skip(c).step_by(channels).copied().collect()).collect()
}
pub fn save(file: &Path, channels: &[Vec<f32>]) {
    let mut child = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "f32le", "-ar", "48000", "-ac", &channels.len().to_string(), "-i", "pipe:0", "-c:a", "pcm_f32le"]).arg(file).stdin(Stdio::piped()).spawn().unwrap();
    let bytes: Vec<u8> = (0..channels[0].len()).flat_map(|i| channels.iter().flat_map(move |c| c[i].to_le_bytes())).collect();
    child.stdin.take().unwrap().write_all(&bytes).unwrap();
    assert!(child.wait().unwrap().success());
}
pub struct Dice(pub u64);
impl Dice {
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.
    }
}
pub fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}
pub fn decibels(x: f64) -> f64 { 20. * (x + 1e-12).log10() }

/// Average power spectrum with a flat-sided window.
pub fn spectrum(x: &[f32], size: usize) -> Vec<f64> {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let mut sum = vec![0f64; size / 2 + 1];
    let (mut i, mut o) = (fft.make_input_vec(), fft.make_output_vec());
    let mut n = 0;
    for w in x.windows(size).step_by(size / 2) {
        for (k, (a, b)) in i.iter_mut().zip(w).enumerate() {
            let t = std::f32::consts::TAU * (k as f32 + 0.5) / size as f32;
            *a = b * (0.42 - 0.5 * t.cos() + 0.08 * (2. * t).cos());
        }
        fft.process(&mut i, &mut o).unwrap();
        for (s, c) in sum.iter_mut().zip(&o) { *s += c.norm_sqr() as f64 }
        n += 1;
    }
    sum.iter_mut().for_each(|s| *s /= n as f64 * (size as f64).powi(2) * 0.1523);
    sum
}
/// Third-octave levels from 50 Hz to 16 kHz, in decibels.
pub fn thirds(x: &[f32]) -> Vec<(f64, f64)> {
    let s = spectrum(x, 16384);
    let bin = RATE as f64 / 16384.;
    (0..26).map(|n| {
        let hz = 50. * 2f64.powf(n as f64 / 3.);
        let (a, b) = ((hz / 1.1225 / bin) as usize, (hz * 1.1225 / bin) as usize);
        (hz, 10. * (s[a..=b].iter().sum::<f64>() + 1e-20).log10())
    }).collect()
}
/// The strongest likeness between one second of sound and any later moment, 1 being an exact repeat.
pub fn repeats(x: &[f32], from: usize) -> f64 {
    let x: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    let n = RATE;
    let size = x.len().next_power_of_two() * 2;
    let mut plan = RealFftPlanner::<f32>::new();
    let (f, b) = (plan.plan_fft_forward(size), plan.plan_fft_inverse(size));
    let mut all = f.make_input_vec(); all[..x.len()].copy_from_slice(&x);
    let mut key = f.make_input_vec(); key[..n].copy_from_slice(&x[from..from + n]);
    let (mut fa, mut fk) = (f.make_output_vec(), f.make_output_vec());
    f.process(&mut all, &mut fa).unwrap(); f.process(&mut key, &mut fk).unwrap();
    for (a, k) in fa.iter_mut().zip(&fk) { *a *= k.conj() }
    let mut c = b.make_output_vec();
    b.process(&mut fa, &mut c).unwrap();
    let power: Vec<f64> = std::iter::once(0.).chain(x.iter().scan(0f64, |s, v| { *s += (*v as f64).powi(2); Some(*s) })).collect();
    let own = (power[from + n] - power[from]).sqrt();
    (0..x.len() - n).filter(|i| i.abs_diff(from) > n / 2).map(|i| c[i] as f64 / size as f64 / own / (power[i + n] - power[i]).sqrt().max(1e-9)).fold(0., f64::max)
}
/// How unusual the join at `at` is next to ordinary moments in the same sound: worst of level change per band and sample jump, in standard deviations.
pub fn seam(x: &[f32], at: usize) -> f64 {
    let size = 2048;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let look = |at: usize| {
        let part = |from: usize| {
            let mut i: Vec<f32> = x[from..from + size].iter().enumerate().map(|(k, v)| v * (std::f32::consts::PI * k as f32 / size as f32).sin()).collect();
            let mut o = fft.make_output_vec();
            fft.process(&mut i, &mut o).unwrap();
            [2, 6, 18, 60, 200, 700].windows(2).map(|b| 10. * (o[b[0]..b[1]].iter().map(|c| c.norm_sqr() as f64).sum::<f64>() + 1e-15).log10()).collect::<Vec<_>>()
        };
        // The bands across the join against the average of both sides, and the bend at the join itself.
        let (a, m, b) = (part(at - size * 3 / 2), part(at - size / 2), part(at + size / 2));
        let mut v: Vec<f64> = a.iter().zip(&m).zip(&b).map(|((a, m), b)| m - (a + b) / 2.).collect();
        v.extend(a.iter().zip(&b).map(|(a, b)| a - b));
        let bend = (at - 4..at + 4).map(|i| (x[i - 2] - 3. * x[i - 1] + 3. * x[i] - x[i + 1]).abs() as f64).fold(0., f64::max);
        v.push(decibels(bend));
        v
    };
    let here = look(at);
    let others: Vec<Vec<f64>> = (0..400).map(|i| look(5000 + i * (x.len() - 15000) / 400)).collect();
    (0..here.len()).map(|k| {
        let mean = others.iter().map(|o| o[k]).sum::<f64>() / 400.;
        let spread = (others.iter().map(|o| (o[k] - mean).powi(2)).sum::<f64>() / 400.).sqrt();
        (here[k] - mean).abs() / spread
    }).fold(0., f64::max)
}
pub fn twice(x: &[f32]) -> Vec<f32> { [x, x].concat() }
