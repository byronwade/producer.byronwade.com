//! Fixtures and scoring that share no code with the crate under test.
#![allow(dead_code)]
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const RATE: usize = 48000;

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
}

pub fn run(preset: &str, folder: &Path, config: &Value) -> media_core::Result<Value> {
    media_core::run(media_sync::JOBS, preset, folder, config)
}

pub fn ffmpeg(args: &[&str]) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y", "-threads", "2"])
        .args(args)
        .output()
        .expect("ffmpeg on PATH");
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

pub fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub fn write_wav(path: &Path, samples: &[f32]) -> PathBuf {
    let size = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((RATE as u32).to_le_bytes());
    out.extend((RATE as u32 * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
    path.to_path_buf()
}

/// Real synthesised speech from FFmpeg's flite voice. `seed` picks the words.
pub fn speech(path: &Path, seconds: f64, seed: u64, voice: &str) -> PathBuf {
    let words: Vec<&str> = "the river camera moved past green houses while people waited near old station and somebody asked \
        about dinner tomorrow because train was late again we should record another take before light goes keep microphone \
        close please check battery thanks everyone quiet now rolling sound speed action cut great work let us try from top"
        .split_whitespace()
        .collect();
    let mut rng = Rng(seed);
    let mut script = String::new();
    for _ in 0..(seconds * 4.) as usize {
        script += words[(rng.next() * words.len() as f64) as usize];
        script += if rng.next() < 0.12 { ". " } else { " " };
    }
    let name = format!("words-{seed}.txt");
    let folder = path.parent().unwrap();
    std::fs::write(folder.join(&name), script).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .current_dir(folder)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("flite=textfile={name}:voice={voice}")])
        .args(["-t", &seconds.to_string(), "-ar", "48000", "-ac", "1", "-c:a", "pcm_s16le", text(path)])
        .output()
        .unwrap();
    assert!(out.status.success(), "speech fixture: {}", String::from_utf8_lossy(&out.stderr));
    path.to_path_buf()
}

pub struct Mix {
    pub samples: Vec<f32>,
    pub rng: Rng,
}

impl Mix {
    pub fn new(seconds: f64, seed: u64) -> Mix {
        Mix { samples: vec![0.; (seconds * RATE as f64) as usize], rng: Rng(seed) }
    }

    fn add(&mut self, at: f64, length: f64, mut f: impl FnMut(f64, f64) -> f64) {
        let start = (at * RATE as f64).round() as usize;
        for i in 0..(length * RATE as f64) as usize {
            let noise = self.rng.between(-1., 1.);
            if let Some(s) = self.samples.get_mut(start + i) {
                *s += f(i as f64 / RATE as f64, noise) as f32;
            }
        }
    }

    pub fn click(&mut self, at: f64, pitch: f64, gain: f64) {
        self.add(at, 0.03, |t, _| gain * (std::f64::consts::TAU * pitch * t).sin() * (-t * 150.).exp());
    }
    pub fn kick(&mut self, at: f64, gain: f64) {
        self.add(at, 0.25, |t, n| {
            gain * ((std::f64::consts::TAU * (50. * t + 5. * (1. - (-t * 40.).exp()))).sin() * (-t * 14.).exp() + 0.15 * n * (-t * 300.).exp())
        });
    }
    pub fn snare(&mut self, at: f64, gain: f64) {
        self.add(at, 0.2, |t, n| gain * (0.6 * n + 0.4 * (std::f64::consts::TAU * 190. * t).sin()) * (-t * 22.).exp());
    }
    pub fn hat(&mut self, at: f64, gain: f64) {
        let mut last = 0.;
        self.add(at, 0.06, |t, n| {
            let high = n - last;
            last = n;
            gain * 0.6 * high * (-t * 70.).exp()
        });
    }
    /// A held chord with a soft attack, for music that is not only drums.
    pub fn chord(&mut self, at: f64, length: f64, root: f64, gain: f64) {
        self.add(at, length, |t, _| {
            let shape = (t / 0.03).min(1.) * ((length - t) / 0.05).min(1.);
            [1., 1.26, 1.498, 2.].iter().map(|r| (std::f64::consts::TAU * root * r * t).sin()).sum::<f64>() * gain * shape / 4.
        });
    }
    pub fn noise(&mut self, gain: f64) {
        for s in &mut self.samples {
            *s += (self.rng.between(-1., 1.) * gain) as f32;
        }
    }
}

/// F-score with one-to-one matching inside `window` seconds, and the median distance of the matches.
pub fn score(truth: &[f64], found: &[f64], window: f64) -> (f64, f64) {
    let (mut j, mut errors) = (0, Vec::new());
    for t in truth {
        while j < found.len() && found[j] < t - window {
            j += 1;
        }
        if j < found.len() && (found[j] - t).abs() <= window {
            errors.push((found[j] - t).abs());
            j += 1;
        }
    }
    if errors.is_empty() {
        return (0., f64::NAN);
    }
    errors.sort_by(f64::total_cmp);
    (2. * errors.len() as f64 / (truth.len() + found.len()) as f64, errors[errors.len() / 2] * 1000.)
}

pub fn numbers(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect()
}

/// Samples of a mono 16-bit WAV made by these fixtures.
pub fn read_wav(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    let start = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
    bytes[start..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.).collect()
}
