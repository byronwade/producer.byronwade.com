#![allow(dead_code)]
//! A small synthetic band, and measurements that share no code with the engine.
use serde_json::Value;
use std::{f64::consts::TAU, io::Write, path::Path, process::{Command, Stdio}};

pub const RATE: f64 = 44100.;

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-music")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

pub struct Random(pub u64);
impl Random {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn within(&mut self, size: f64) -> f64 {
        (self.next() * 2. - 1.) * size
    }
}

pub struct Song {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub beats: Vec<f64>,
    pub downs: Vec<f64>,
    pub chords: Vec<usize>,
}

/// The same short tick on every beat, so that a matched filter can find beats exactly.
pub fn tick() -> Vec<f64> {
    let mut r = Random(77);
    // Kept between the bass and the cymbals, where a match is unmistakable.
    let (mut soft, mut slow) = (0., 0.);
    (0..1200).map(|i| {
        soft = 0.7 * soft + 0.6 * r.within(1.);
        slow += 0.12 * (soft - slow);
        1.3 * (soft - slow) * (-(i as f64) / 300.).exp()
    }).collect()
}
/// Twelve minor chords and twelve major ones, by number.
fn tones(chord: usize) -> [f64; 3] {
    let third = if chord >= 12 { 4 } else { 3 };
    [0, third, 7].map(|n| 220. * 2f64.powf(((chord % 12 + n) % 12) as f64 / 12.))
}

/// Sections by letter. Each has its own chords, drums and brightness. Repeats of a section are
/// played again with new levels, phases and noise, never copied. '.' is the last chord, left to ring.
pub fn song(form: &str, bpm: impl Fn(f64) -> f64, seed: u64) -> Song {
    let mut r = Random(seed);
    let plan = |c: char| -> (Vec<usize>, f64, f64) {
        match c {
            'i' => (vec![9, 5, 9, 5], 0.35, 0.5),
            'a' => (vec![9, 5, 12, 19, 9, 5, 12, 19], 0.7, 1.),
            'b' => (vec![17, 19, 4, 9, 17, 19, 12, 12], 1., 2.),
            'c' => (vec![2, 4, 17, 17, 2, 4, 19, 19], 0.45, 0.7),
            'o' => (vec![17, 19, 9, 9], 0.6, 0.8),
            _ => (vec![12], 1., 1.),
        }
    };
    let mut bars = Vec::new();
    for c in form.chars() {
        let (chords, level, bright) = plan(c);
        bars.extend(chords.into_iter().enumerate().map(|(k, h)| (h, level, bright, c, k)));
    }
    build(&bars, bpm, &mut r)
}

/// Music where no bar comes back.
pub fn wandering(bars: usize, seed: u64) -> Song {
    let mut r = Random(seed);
    assert!(bars <= 24, "there are 24 chords");
    let list: Vec<_> = (0..bars).map(|k| (k * 7 % 24, 0.25 + 0.75 * k as f64 / bars as f64, 0.3 + 2. * ((k * 5 % 9) as f64 / 9.), 'w', k)).collect();
    build(&list, |_| 110., &mut r)
}

fn build(bars: &[(usize, f64, f64, char, usize)], bpm: impl Fn(f64) -> f64, r: &mut Random) -> Song {
    let (mut t, mut beats, mut downs) = (0.35, vec![], vec![]);
    let mut lines = Vec::new();
    for _ in bars {
        downs.push(t);
        let mut b = Vec::new();
        for _ in 0..4 {
            b.push(t);
            t += 60. / bpm(t);
        }
        b.push(t);
        beats.extend_from_slice(&b[..4]);
        lines.push(b);
    }
    // Only the first beat of the ringing last bar is played.
    beats.truncate(beats.len() - 3);
    let size = ((t + 3.) * RATE) as usize;
    let (mut left, mut right) = (vec![0f32; size], vec![0f32; size]);
    let mut add = |at: f64, wave: &mut dyn FnMut(f64, usize) -> Option<f64>, pan: f64| {
        let start = (at * RATE).round() as usize;
        for i in 0.. {
            let Some(v) = wave(i as f64 / RATE, i) else { break };
            if start + i >= size { break }
            left[start + i] += (v * (1. - pan)) as f32;
            right[start + i] += (v * (1. + pan)) as f32;
        }
    };
    let tick = tick();
    for (n, (chord, level, bright, kind, _)) in bars.iter().enumerate() {
        let line = &lines[n];
        let ending = n + 1 == bars.len();
        let hold = if ending { 4.5 } else { line[4] - line[0] };
        let own = level * (1. + r.within(0.06));
        for (k, f) in tones(*chord).iter().enumerate() {
            let phase = r.next() * TAU;
            add(line[0], &mut |t, _| {
                (t < hold).then(|| {
                    let edge = (t / 0.01).min(1.) * ((hold - t) / 0.02).min(1.) * if ending { (-t * 0.9).exp() } else { 1. };
                    let a = TAU * f * t + phase;
                    own * 0.05 * edge * (a.sin() + 0.3 * bright * (2. * a).sin() + 0.15 * bright * (3. * a).sin())
                })
            }, (k as f64 - 1.) * 0.4);
        }
        let bass = tones(*chord)[0] / 4.;
        for b in 0..if ending { 1 } else { 4 } {
            let beat = line[b];
            let hit = own * (1. + r.within(0.08));
            add(beat, &mut |_, i| (i < tick.len()).then(|| 0.16 * tick[i]), 0.);
            add(beat, &mut |t, _| (t < 0.3).then(|| 0.13 * hit * (TAU * bass * t).sin() * (-t * 7.).exp() * (t / 0.003).min(1.)), 0.);
            if b % 2 == 0 {
                add(beat, &mut |t, _| (t < 0.25).then(|| 0.3 * hit * (TAU * (48. * t + 4. * (1. - (-t * 30.).exp()))).sin() * (-t * 16.).exp()), 0.);
            } else if *kind != 'i' {
                let mut noise = Random((r.next() * 1e15) as u64 | 1);
                add(beat, &mut |t, _| (t < 0.18).then(|| 0.12 * hit * noise.within(1.) * (-t * 28.).exp()), 0.1);
            }
            let mut noise = Random((r.next() * 1e15) as u64 | 1);
            let mut last = 0.;
            add((beat + line[b + 1]) / 2., &mut |t, _| (t < 0.05).then(|| {
                let v = noise.within(1.);
                let out = 0.04 * hit * bright * (v - last) * (-t * 90.).exp();
                last = v;
                out
            }), -0.3);
        }
    }
    Song { left, right, beats, downs, chords: bars.iter().map(|b| b.0).collect() }
}

pub fn wav(file: &Path, left: &[f32], right: &[f32]) {
    let data = left.len() as u32 * 4;
    let mut out = Vec::with_capacity(data as usize + 44);
    out.extend(b"RIFF"); out.extend((36 + data).to_le_bytes()); out.extend(b"WAVEfmt "); out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); out.extend(2u16.to_le_bytes()); out.extend((RATE as u32).to_le_bytes());
    out.extend((RATE as u32 * 4).to_le_bytes()); out.extend(4u16.to_le_bytes()); out.extend(16u16.to_le_bytes());
    out.extend(b"data"); out.extend(data.to_le_bytes());
    for (l, r) in left.iter().zip(right) {
        for v in [l, r] { out.extend(((v.clamp(-1., 1.) * 32767.).round() as i16).to_le_bytes()) }
    }
    std::fs::write(file, out).unwrap();
}
impl Song {
    pub fn save(&self, file: &Path) { wav(file, &self.left, &self.right) }
    pub fn seconds(&self) -> f64 { self.left.len() as f64 / RATE }
}

/// Left and right, decoded by FFmpeg.
pub fn samples(file: &Path) -> [Vec<f64>; 2] {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-map", "0:a:0", "-ac", "2", "-ar", "44100", "-f", "f32le", "-"]).output().unwrap().stdout;
    let at = |b: &[u8]| f32::from_le_bytes(b.try_into().unwrap()) as f64;
    [o.chunks_exact(8).map(|b| at(&b[..4])).collect(), o.chunks_exact(8).map(|b| at(&b[4..])).collect()]
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    let mut sums = [0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for k in 0..8 { sums[k] += x[k] * y[k] }
    }
    sums.iter().sum::<f32>() as f64
}

/// Every beat in a sound, by matching the known tick at every sample. Returns time and strength.
pub fn beats(x: &[Vec<f64>; 2]) -> Vec<(f64, f64)> {
    let t: Vec<f32> = tick().iter().map(|v| *v as f32).collect();
    let own = dot(&t, &t) * 0.16;
    let mono: Vec<f32> = x[0].iter().zip(&x[1]).map(|(a, b)| ((a + b) / 2.) as f32).collect();
    let score: Vec<f64> = mono.windows(t.len()).map(|w| dot(w, &t) / own).collect();
    // Relative, since FFmpeg plays a mono file 3 dB quieter on two channels.
    let least = score.iter().copied().fold(0., f64::max) * 0.5;
    let mut out = Vec::new();
    let mut i = 0;
    while i < score.len() {
        if score[i] > least {
            let end = (i + 60).min(score.len());
            let k = (i..end).max_by(|a, b| score[*a].total_cmp(&score[*b])).unwrap();
            out.push((k as f64 / RATE, score[k]));
            i = k + 2000;
        } else { i += 1 }
    }
    out
}

/// The chord held between two times, by the strength of each chord's own tones. `speed` moves the pitch.
pub fn chord(x: &[Vec<f64>; 2], from: f64, to: f64, speed: f64) -> usize {
    let (a, b) = (((from + 0.08) * RATE) as usize, ((to - 0.08) * RATE) as usize);
    let b = b.min(x[0].len());
    let power = |f: f64| {
        x.iter().map(|c| {
            let (mut re, mut im) = (0., 0.);
            for (i, v) in c[a..b].iter().enumerate() {
                let p = TAU * f * i as f64 / RATE;
                re += v * p.cos();
                im += v * p.sin();
            }
            re * re + im * im
        }).sum::<f64>().sqrt()
    };
    let notes: Vec<f64> = (0..12).map(|n| power(speed * 220. * 2f64.powf(n as f64 / 12.))).collect();
    let score = |c: usize| { let third = if c >= 12 { 4 } else { 3 }; [0, third, 7].iter().map(|n| notes[(c % 12 + n) % 12].min(1e9)).fold(f64::MAX, f64::min) };
    (0..24).max_by(|p, q| score(*p).total_cmp(&score(*q))).unwrap()
}

/// The sharpest corner in a stretch of sound, away from the beats: a click stands far above its surroundings.
pub fn corner(x: &[Vec<f64>; 2], from: f64, to: f64) -> f64 {
    let (a, b) = ((from * RATE) as usize, (to * RATE) as usize);
    x.iter().map(|c| c[a..b].windows(4).map(|w| (w[3] - 3. * w[2] + 3. * w[1] - w[0]).abs()).fold(0., f64::max)).fold(0., f64::max)
}
