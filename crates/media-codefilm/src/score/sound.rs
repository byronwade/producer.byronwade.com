//! Sound worked out from sums: voices, an echo of a room, loudness and files. No recording is used anywhere.
use crate::Result;
use std::{f32::consts::TAU, fs::File, io::{BufWriter, Write}, path::Path};

pub const RATE: f64 = 48000.;

/// Interleaved left and right.
pub type Stereo = Vec<f32>;

/// Small repeatable random numbers.
pub struct Dice(u64);
impl Dice {
    pub fn new(seed: u64, name: &str) -> Dice {
        Dice(name.bytes().fold(seed ^ 0x9e37_79b9_7f4a_7c15, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)))
    }
    pub fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn pick(&mut self, n: usize) -> usize {
        ((self.roll() * n as f64) as usize).min(n - 1)
    }
    fn noise(&mut self) -> f32 {
        (self.roll() * 2. - 1.) as f32
    }
}

pub fn pitch(note: f64) -> f64 {
    440. * 2f64.powf((note - 69.) / 12.)
}

/// Where and how loud a sound lands. `side` runs from -1 at the left to 1 at the right.
#[derive(Clone, Copy)]
pub struct At {
    pub time: f64,
    pub level: f32,
    pub side: f32,
}

fn add(to: &mut Stereo, at: At, seconds: f64, mut wave: impl FnMut(f32) -> f32) {
    let start = (at.time * RATE).round().max(0.) as usize;
    let count = ((seconds * RATE) as usize).min((to.len() / 2).saturating_sub(start));
    let angle = (at.side.clamp(-1., 1.) + 1.) * std::f32::consts::FRAC_PI_4;
    let (left, right) = (angle.cos() * at.level, angle.sin() * at.level);
    // Nothing starts or stops with a click.
    let out = (0.006 * RATE) as usize;
    for (i, pair) in to[start * 2..(start + count) * 2].chunks_exact_mut(2).enumerate() {
        let v = wave(i as f32 / RATE as f32) * ((count - i) as f32 / out as f32).min(1.);
        pair[0] += v * left;
        pair[1] += v * right;
    }
}

/// Sine waves that fade at their own speeds: (times the pitch, level, seconds to fade).
fn ring(to: &mut Stereo, at: At, note: f64, seconds: f64, rise: f32, parts: &[(f64, f32, f32)]) {
    let base = pitch(note);
    let mut turns: Vec<_> = parts.iter().filter(|p| base * p.0 < 16000.).map(|&(k, level, fade)| {
        let (sin, cos) = (std::f64::consts::TAU * base * k / RATE).sin_cos();
        (0f64, 1f64, sin, cos, level as f64, (-1. / (fade as f64 * RATE)).exp())
    }).collect();
    add(to, at, seconds, |t| {
        let mut sum = 0.;
        for (s, c, sin, cos, level, fade) in &mut turns {
            sum += *s * *level;
            (*s, *c) = (*s * *cos + *c * *sin, *c * *cos - *s * *sin);
            *level *= *fade;
        }
        sum as f32 * (t / rise).min(1.)
    });
}

/// A soft hammer on a felted string.
pub fn keys(to: &mut Stereo, at: At, note: f64, seconds: f64) {
    let bright = at.level.min(1.).sqrt();
    let long = (2.6 - (note - 48.) / 26.).clamp(0.5, 3.) as f32;
    let parts: Vec<_> = (1..=9).map(|n| {
        let k = n as f64;
        (k * (1. + 0.0004 * k * k).sqrt(), 0.55 * bright.powi(n - 1) * 0.62f32.powi(n - 1), long / (1. + 0.55 * (k as f32 - 1.)))
    }).collect();
    ring(to, at, note, seconds + 0.5, 0.004, &parts);
    ring(to, At { side: at.side * 0.6, level: at.level * 0.5, ..at }, note + 0.045, seconds + 0.5, 0.006, &parts);
}
/// A plucked wooden bar.
pub fn pluck(to: &mut Stereo, at: At, note: f64) {
    ring(to, at, note, 1.6, 0.002, &[(1., 0.7, 0.42), (2., 0.12, 0.2), (3.98, 0.24, 0.09), (9.1, 0.07, 0.035)]);
}
/// A small bell for accents.
pub fn bell(to: &mut Stereo, at: At, note: f64) {
    ring(to, at, note, 2.8, 0.002, &[(1., 0.5, 0.95), (2.002, 0.22, 0.6), (3.01, 0.12, 0.35), (5.4, 0.08, 0.14)]);
}

struct Filter {
    low: f32,
    band: f32,
}
impl Filter {
    fn new() -> Filter {
        Filter { low: 0., band: 0. }
    }
    /// Returns the parts below, around and above `cut`.
    fn step(&mut self, v: f32, cut: f32, damp: f32) -> (f32, f32, f32) {
        let g = (std::f32::consts::PI * (cut / RATE as f32).min(0.45)).tan();
        let k = 1. / (1. + g * (g + damp));
        let high = (v - self.low - (g + damp) * self.band) * k;
        let band = self.band + g * high;
        let low = self.low + g * band;
        self.band = band + g * high;
        self.low = low + g * band;
        (low, band, high)
    }
}

/// Slow strings of three slightly different saw waves, opened by `open` from 0 to 1.
pub fn pad(to: &mut Stereo, at: At, note: f64, seconds: f64, open: f32, dice: &mut Dice) {
    for (i, off) in [-0.07, 0.02, 0.08].into_iter().enumerate() {
        let step = (pitch(note + off) / RATE) as f32;
        let (mut phase, mut soft, sway) = (dice.roll() as f32, Filter::new(), dice.roll() as f32 * TAU);
        let cut = 320. + 2300. * open;
        let (rise, fall) = (0.5f32.min(seconds as f32 * 0.4), 0.7f32);
        add(to, At { side: at.side + (i as f32 - 1.) * 0.7, level: at.level * 0.3, ..at }, seconds + fall as f64, |t| {
            phase = (phase + step).fract();
            // Rounds the corner of the saw so it does not whistle.
            let edge = if phase < step { let x = phase / step; 2. * x - x * x - 1. } else if phase > 1. - step { let x = (phase - 1.) / step; x * x + 2. * x + 1. } else { 0. };
            let saw = 2. * phase - 1. - edge;
            let env = (t / rise).min(1.) * (1. - (t - seconds as f32) / fall).clamp(0., 1.);
            soft.step(saw, cut * (1. + 0.18 * (t * 0.9 + sway).sin()), 1.2).0 * env
        });
    }
}

pub fn bass(to: &mut Stereo, at: At, note: f64, seconds: f64) {
    let step = std::f64::consts::TAU * pitch(note) / RATE;
    let mut phase = 0f64;
    add(to, at, seconds + 0.08, |t| {
        phase += step;
        let raw = phase.sin() + 0.34 * (2. * phase).sin() + 0.12 * (3. * phase).sin();
        let env = (t / 0.008).min(1.) * (0.55 + 0.45 * (-t * 5.).exp()) * (1. - (t - seconds as f32) / 0.08).clamp(0., 1.);
        (raw as f32 * 1.2).tanh() * 0.6 * env
    });
}

pub fn kick(to: &mut Stereo, at: At, deep: f32) {
    let mut phase = 0f32;
    let mut dice = Dice::new(3, "kick");
    add(to, at, 0.5, |t| {
        phase += TAU * (46. * deep + 105. * (-t * 38.).exp()) / RATE as f32;
        (phase.sin() * (-t * 9.).exp() * 1.15).tanh() + dice.noise() * 0.16 * (-t * 260.).exp()
    });
}
/// Shaped noise: (low edge, high edge, seconds to fade).
fn hiss(to: &mut Stereo, at: At, seconds: f64, seed: u64, shape: impl Fn(f32) -> (f32, f32, f32)) {
    let mut dice = Dice::new(seed, "hiss");
    let (mut a, mut b) = (Filter::new(), Filter::new());
    add(to, at, seconds, |t| {
        let (low, high, level) = shape(t);
        let v = a.step(dice.noise(), low, 1.3).2;
        b.step(v, high, 1.3).0 * level
    });
}
pub fn snare(to: &mut Stereo, at: At, seed: u64) {
    hiss(to, at, 0.28, seed, |t| (900., 7600., 0.9 * (-t * 19.).exp()));
    ring(to, At { level: at.level * 0.5, ..at }, 54., 0.2, 0.001, &[(1., 0.7, 0.05), (1.6, 0.3, 0.03)]);
}
pub fn clap(to: &mut Stereo, at: At, seed: u64) {
    hiss(to, at, 0.3, seed, |t| (1100., 5200., 1.1 * if t < 0.03 { 1. - (t * 100.).fract() * 0.8 } else { (-(t - 0.03) * 16.).exp() * 0.8 }));
}
pub fn hat(to: &mut Stereo, at: At, long: f32, seed: u64) {
    hiss(to, at, long as f64 * 5., seed, move |t| (7200., 15500., (-t / long).exp()));
}
pub fn shaker(to: &mut Stereo, at: At, seed: u64) {
    hiss(to, at, 0.1, seed, |t| (4600., 11000., (t / 0.018).min(1.) * (-t * 42.).exp()));
}
/// Noise that swells to a peak and falls away, moving from low to high. `peak` is the share before the peak.
pub fn sweep(to: &mut Stereo, at: At, seconds: f64, peak: f32, from: f32, up_to: f32, seed: u64) {
    let long = seconds as f32;
    hiss(to, at, seconds, seed, move |t| {
        let p = t / long;
        let level = if p < peak { (p / peak).powi(3) } else { (1. - (p - peak) / (1. - peak)).max(0.).powi(2) };
        let place = (1. - ((p - peak) / peak.max(1. - peak)).abs()).clamp(0., 1.);
        let mid = from + (up_to - from) * place;
        (mid * 0.6, mid * 1.7, level)
    });
}
/// A steady bed of air with a slow swell, different on each side.
pub fn air(to: &mut Stereo, at: At, seconds: f64, low: f32, high: f32, seed: u64) {
    for side in [-0.8f32, 0.8] {
        let shift = side * 2.;
        hiss(to, At { side, ..at }, seconds, seed + (side > 0.) as u64, move |t| {
            let edge = (t / 0.8).min(1.) * ((seconds as f32 - t) / 0.9).clamp(0., 1.);
            (low, high * (1. + 0.35 * (t * 0.7 + shift).sin()), edge * (0.7 + 0.3 * (t * 0.43 + shift).sin()))
        });
    }
}
/// A short low bump.
pub fn thud(to: &mut Stereo, at: At) {
    kick(to, At { level: at.level * 0.8, ..at }, 0.95);
    hiss(to, At { level: at.level * 0.3, ..at }, 0.12, 11, |t| (180., 1400., (-t * 45.).exp()));
}
pub fn click(to: &mut Stereo, at: At) {
    hiss(to, at, 0.05, 21, |t| (1500., 6500., 1.2 * (-t * 160.).exp()));
    ring(to, At { time: at.time + 0.014, level: at.level * 0.5, ..at }, 88., 0.06, 0.001, &[(1., 0.6, 0.012), (2.7, 0.3, 0.006)]);
}
pub fn tick(to: &mut Stereo, at: At) {
    ring(to, at, 96., 0.08, 0.001, &[(1., 0.5, 0.012), (1.51, 0.3, 0.008)]);
    hiss(to, At { level: at.level * 0.5, ..at }, 0.03, 31, |t| (3000., 9000., (-t * 220.).exp()));
}
/// A sheet sliding over another and landing.
pub fn rustle(to: &mut Stereo, at: At, seed: u64) {
    let mut dice = Dice::new(seed, "paper");
    for i in 0..7 {
        let time = at.time - 0.02 + i as f64 * 0.026 + dice.roll() * 0.014;
        let level = at.level * (0.25 + 0.55 * dice.roll() as f32);
        hiss(to, At { time, level, ..at }, 0.07, seed + i, |t| (1300., 6200., (t / 0.004).min(1.) * (-t * 60.).exp()));
    }
    hiss(to, At { time: at.time + 0.16, ..at }, 0.12, seed + 9, |t| (260., 1900., 0.7 * (-t * 38.).exp()));
}

/// The echo of a room, added to what is already there.
pub fn room(sound: &mut Stereo, wet: f32, seconds: f32) {
    const WAYS: [usize; 8] = [1427, 1637, 1811, 1987, 2111, 2297, 2473, 2663];
    let mut lines: Vec<(Vec<f32>, usize, f32, f32)> = WAYS.iter().map(|&n| (vec![0.; n], 0, 10f32.powf(-3. * n as f32 / (seconds * RATE as f32)), 0.)).collect();
    let mut wait = (vec![0f32; 1100], 0);
    for pair in sound.chunks_exact_mut(2) {
        let dry = (pair[0] + pair[1]) * 0.35;
        let held = std::mem::replace(&mut wait.0[wait.1], dry);
        wait.1 = (wait.1 + 1) % wait.0.len();
        let mut out = [0f32; 8];
        for (o, l) in out.iter_mut().zip(&mut lines) {
            // High sounds die away first, as they do in a real room.
            l.3 += 0.42 * (l.0[l.1] - l.3);
            *o = l.3 * l.2;
        }
        // Every path feeds every other, so no single echo stands out.
        let sum = out.iter().sum::<f32>() * 0.25;
        for (i, l) in lines.iter_mut().enumerate() {
            l.0[l.1] = held * if i & 1 == 0 { 1. } else { -1. } + out[i] - sum;
            l.1 = (l.1 + 1) % l.0.len();
        }
        pair[0] += wet * (out[0] - out[2] + out[4] - out[6]);
        pair[1] += wet * (out[1] - out[3] + out[5] - out[7]);
    }
}

/// Make room for the kick: turn a sound down as each one lands.
pub fn duck(sound: &mut Stereo, times: &[f64], depth: f32) {
    for t in times {
        let from = (t * RATE) as usize * 2;
        for (i, pair) in sound.iter_mut().skip(from).take((0.45 * RATE) as usize * 2).collect::<Vec<_>>().chunks_exact_mut(2).enumerate() {
            let k = 1. - depth * (-(i as f32) / (0.11 * RATE as f32)).exp() * (i as f32 / 160.).min(1.);
            *pair[0] *= k;
            *pair[1] *= k;
        }
    }
}

/// Whole-program loudness in LUFS, as in ITU-R BS.1770-4. It is measured over 0.4 seconds at a time, so a shorter or
/// silent sound has none.
pub fn loudness(sound: &[f32]) -> Option<f64> {
    let (a, b) = ([-1.69065929318241, 0.73248077421585], [1.53512485958697, -2.69169618940638, 1.19839281085285]);
    let (c, d) = ([-1.99004745483398, 0.99007225036621], [1., -2., 1.]);
    let tenth = (RATE * 0.1) as usize;
    let mut held = [[0f64; 4]; 2];
    let blocks: Vec<f64> = sound.chunks(tenth * 2).map(|part| {
        let mut power = 0.;
        for pair in part.chunks_exact(2) {
            for (v, h) in pair.iter().zip(&mut held) {
                let w = *v as f64 - a[0] * h[0] - a[1] * h[1];
                let x = b[0] * w + b[1] * h[0] + b[2] * h[1];
                (h[1], h[0]) = (h[0], w);
                let w = x - c[0] * h[2] - c[1] * h[3];
                let y = d[0] * w + d[1] * h[2] + d[2] * h[3];
                (h[3], h[2]) = (h[2], w);
                power += y * y;
            }
        }
        power / tenth as f64
    }).collect();
    let windows: Vec<f64> = blocks.windows(4).map(|w| w.iter().sum::<f64>() / 4.).collect();
    let db = |p: f64| -0.691 + 10. * p.max(1e-12).log10();
    if !windows.iter().any(|p| db(*p) > -70.) {
        return None;
    }
    let mean = |least: f64| {
        let loud: Vec<_> = windows.iter().filter(|p| db(**p) > least).collect();
        loud.iter().copied().sum::<f64>() / loud.len().max(1) as f64
    };
    Some(db(mean(db(mean(-70.)) - 10.)))
}

/// The gain for each moment that brings `mix` to a loudness without passing `ceiling`.
/// The same gain is used on every stem, so the stems still add up to the mix.
pub fn level(mix: &[f32], target: f64, ceiling_db: f64) -> Vec<f32> {
    let frames = mix.len() / 2;
    let ceiling = 10f32.powf(ceiling_db as f32 / 20.);
    // Peaks between samples can be higher than the samples; look at the points between them too.
    let sharp: Vec<f32> = (0..frames).map(|i| {
        (0..2).map(|c| {
            let v = |k: isize| mix.get(((i as isize + k).max(0) as usize) * 2 + c).copied().unwrap_or(0.);
            let between = 0.5625 * (v(0) + v(1)) - 0.0625 * (v(-1) + v(2));
            v(0).abs().max(between.abs() * 1.04)
        }).fold(0f32, f32::max)
    }).collect();
    let ahead = (0.004 * RATE) as usize;
    let back = (-1. / (0.12 * RATE as f32)).exp();
    // With nothing to aim at, the sound keeps the level it was played at.
    let mut push = loudness(mix).map_or(1., |now| 10f64.powf((target - now) / 20.));
    let mut gain = vec![1f32; frames];
    for round in 0..4 {
        let mut now = 1f32;
        // First the hold each peak needs, then a ramp down to it that starts a little early.
        let need: Vec<f32> = sharp.iter().map(|p| (ceiling / (p * push as f32).max(1e-9)).min(1.)).collect();
        let mut low = std::collections::VecDeque::<usize>::new();
        let mut least = vec![1f32; frames];
        for i in 0..frames + ahead {
            if i < frames {
                while low.back().is_some_and(|k| need[*k] >= need[i]) {
                    low.pop_back();
                }
                low.push_back(i);
            }
            if i >= ahead {
                let at = i - ahead;
                while low.front().is_some_and(|k| *k < at) {
                    low.pop_front();
                }
                least[at] = low.front().map_or(1., |k| need[*k]);
            }
        }
        let mut sum = ahead as f32;
        let mut smooth = Vec::with_capacity(frames);
        for i in 0..frames {
            now = least[i].min(1. - (1. - now) * back);
            smooth.push(now);
            sum += now - if i >= ahead { smooth[i - ahead] } else { 1. };
            gain[i] = (sum / ahead as f32).min(least[i].max(now)) * push as f32;
        }
        if round < 3 {
            let tried: Vec<f32> = mix.iter().enumerate().map(|(i, v)| v * gain[i / 2]).collect();
            let off = loudness(&tried).map_or(0., |now| target - now);
            if off.abs() < 0.05 {
                break;
            }
            push *= 10f64.powf(off.clamp(-6., 3.) / 20.);
        }
    }
    gain
}

/// 24-bit WAV, which every editor opens.
pub fn save(path: &Path, sound: impl Iterator<Item = f32>, samples: usize) -> Result<()> {
    let run = || -> std::io::Result<()> {
        let mut f = BufWriter::with_capacity(1 << 18, File::create_new(path)?);
        let bytes = (samples * 3) as u32;
        let rate = RATE as u32;
        f.write_all(b"RIFF")?;
        f.write_all(&(36 + bytes).to_le_bytes())?;
        f.write_all(b"WAVEfmt ")?;
        f.write_all(&16u32.to_le_bytes())?;
        f.write_all(&[1, 0, 2, 0])?;
        f.write_all(&rate.to_le_bytes())?;
        f.write_all(&(rate * 6).to_le_bytes())?;
        f.write_all(&[6, 0, 24, 0])?;
        f.write_all(b"data")?;
        f.write_all(&bytes.to_le_bytes())?;
        for v in sound {
            f.write_all(&((v.clamp(-1., 1.) as f64 * 8388607.).round() as i32).to_le_bytes()[..3])?;
        }
        f.flush()
    };
    run().map_err(|_| "The sound could not be saved. Check the free disk space".into())
}
