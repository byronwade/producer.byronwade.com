//! Mains hum: finding its lines, and subtracting them as steady tones so the voice around them is not filtered.
use crate::{filter::Biquad, room::{Histogram, STRETCH}};
use realfft::num_complex::Complex64;
use std::f64::consts::PI;

/// Sound brought down to about 16 kHz, which is enough for hum and notes.
pub struct Slow {
    filters: Vec<Biquad>,
    every: usize,
    count: usize,
    pub rate: f64,
}

impl Slow {
    pub fn new(rate: u32) -> Slow {
        let every = (rate / 16000).max(1) as usize;
        let slow = rate as f64 / every as f64;
        let filters = if every > 1 { vec![Biquad::low_pass(rate as f64, slow * 0.3); 4] } else { Vec::new() };
        Slow { filters, every, count: 0, rate: slow }
    }

    pub fn push(&mut self, samples: impl Iterator<Item = f32>, into: &mut Vec<f32>) {
        for s in samples {
            let y = self.filters.iter_mut().fold(s as f64, |x, f| f.run(x));
            if self.count == 0 {
                into.push(y as f32);
            }
            self.count = (self.count + 1) % self.every;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Hum {
    pub base: f64,
    /// Each harmonic found, and how far it stands above its surroundings in decibels.
    pub harmonics: Vec<(u32, f64)>,
}

/// Steady tones that carry on through the pauses.
pub struct Tones {
    pub hum: Option<Hum>,
    /// The loudest clear tone that is not mains hum, in Hz, and its level in decibels. It may be a held note.
    pub note: Option<(f64, f64)>,
    /// A tone that is more likely music, with its level: it has harmonics or company, or it comes and goes.
    pub music: Option<(f64, f64)>,
    whole: Option<Quiet>,
}

/// Grids and recorder clocks stay well within this many Hz of 50 and 60. The nearest musical notes are 0.7 Hz or more away.
const DRIFT: f64 = 0.4;

fn mains_base(hz: f64) -> bool {
    (hz - 50.).abs() <= DRIFT || (hz - 60.).abs() <= DRIFT
}

/// Whether a tone sits on a multiple of the mains, or of a hum already found.
pub fn mains(hz: f64, hum: Option<f64>, reach: f64) -> bool {
    [Some(50.), Some(60.), hum].into_iter().flatten().any(|base| (hz - (hz / base).round() * base).abs() < reach)
}

/// How far a line must stand out to be a tone. Speech alone reaches about 9 dB.
const CLEAR: f64 = 12.;
/// A line this clear is a tone whatever it does.
const PLAIN: f64 = 20.;
/// A held tone sits this close to its own low level, in decibels. The ringing of a room swings further.
const STEADY: f32 = 7.;
/// High enough to hear a second harmonic of a flute's top notes, in Hz.
const HIGHEST: f64 = 4400.;
/// Mains hum barely moves. A line that moves more than this between stretches was switched or played.
const MOVES: f64 = 10.;
/// Noise makes a weak line dip, but it still stands out. One that was switched off does not.
const GONE: f64 = 6.;

/// The low quantile of a spectrum, in decibels, and the middle one.
struct Quiet {
    levels: Vec<f32>,
    middle: Vec<f32>,
    width: f64,
}

impl Quiet {
    /// Where the strongest line near a frequency is, and how much it stands out.
    fn line(&self, hz: f64, reach: f64) -> Option<(f64, f64)> {
        let (quiet, width) = (&self.levels, self.width);
        let at = (hz / width).round() as usize;
        let (near, far) = ((reach / width).ceil() as usize, (18. / width) as usize);
        if at <= near + 1 || at + far >= quiet.len() {
            return None;
        }
        let top = (at - near..=at + near).max_by(|a, b| quiet[*a].total_cmp(&quiet[*b]))?;
        let gap = (4. / width) as usize;
        let mut around: Vec<f32> = (top.saturating_sub(far)..top - gap.min(top)).chain(top + gap..top + far).filter_map(|i| quiet.get(i).copied()).collect();
        around.sort_by(f32::total_cmp);
        let above = quiet[top] - around[around.len() / 2];
        let (l, c, r) = (quiet[top - 1], quiet[top], quiet[top + 1]);
        let bend = l - 2. * c + r;
        let shift = if c >= l && c >= r && bend < 0. { 0.5 * (l - r) / bend } else { return None };
        (c > -100.).then_some(((top as f64 + shift as f64) * width, above as f64))
    }

    /// Every clear tone, as its place in Hz and its level.
    fn tones(&self) -> Vec<(f64, f64)> {
        let far = (18. / self.width) as usize;
        ((40. / self.width) as usize..(HIGHEST / self.width) as usize).filter_map(|i| {
            let (hz, above) = self.line(i as f64 * self.width, 0.)?;
            // Beside a louder tone, a line may be no more than its edge.
            let top = self.levels[i.saturating_sub(far)..=i + far].iter().all(|q| *q <= self.levels[i]);
            // A full-scale tone has half the power of its peak.
            let steady = above > PLAIN || self.middle[i] - self.levels[i] < STEADY;
            (top && above > CLEAR && steady).then_some((hz, self.levels[i] as f64 - 3.))
        }).collect()
    }

    /// Lines at multiples of a frequency: which one, where, and how far it stands out.
    fn harmonics(&self, base: f64, least: f64) -> Vec<(u32, f64, f64)> {
        (1..=30u32).filter_map(|n| {
            let (hz, above) = self.line(base * n as f64, 0.8 + 0.03 * n as f64)?;
            (above >= least).then_some((n, hz, above))
        }).collect()
    }

    fn level(&self, hz: f64) -> f64 {
        self.levels[(hz / self.width).round() as usize] as f64 - 3.
    }
}

/// Finds steady lines that carry on through the pauses. A voice moves, so its low quantile has none.
pub struct HumScan {
    slow: Slow,
    held: Vec<f32>,
    fft: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    window: Vec<f32>,
    levels: Histogram,
    /// Noise is learned one stretch at a time, so a note that fills a single stretch matters too.
    part: Histogram,
    parts: Vec<Quiet>,
    /// Samples read at the slow rate.
    read: usize,
}

const LINES: usize = 16384;
const LOW: f32 = 0.12;

impl HumScan {
    pub fn new(rate: u32) -> HumScan {
        let window = (0..LINES).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / LINES as f32).sin().powi(2)).collect();
        let fft = realfft::RealFftPlanner::new().plan_fft_forward(LINES);
        HumScan { slow: Slow::new(rate), held: Vec::new(), fft, window, levels: Histogram::new(LINES / 2 + 1), part: Histogram::new(LINES / 2 + 1), parts: Vec::new(), read: 0 }
    }

    pub fn push(&mut self, samples: impl Iterator<Item = f32>) {
        self.slow.push(samples, &mut self.held);
        let mut at = 0;
        let mut out = self.fft.make_output_vec();
        while at + LINES <= self.held.len() {
            let sound = &self.held[at..at + LINES];
            // Digital silence that starts at once was cut in later, and says nothing about what runs behind the voice.
            // A room that fades to nothing by itself says a lot: no tone runs there.
            let peaks = || sound.chunks(LINES / 8).map(|c| c.iter().fold(0f32, |m, s| m.max(s.abs())));
            if peaks().all(|p| p > 1e-5) || peaks().any(|p| p > 1e-5 && p < 1e-4) {
                let mut work: Vec<f32> = sound.iter().zip(&self.window).map(|(s, w)| s * w).collect();
                self.fft.process(&mut work, &mut out).expect("matching sizes");
                // A full-scale tone reads as 0 dB.
                let scale = (4. / LINES as f32).powi(2);
                let power = out.iter().map(|c| c.norm_sqr() * scale);
                self.levels.add(power.clone());
                self.part.add(power);
            }
            at += LINES / 4;
            self.read += LINES / 4;
            if self.read as f64 >= (self.parts.len() + 1) as f64 * STRETCH * self.slow.rate {
                self.close();
            }
        }
        self.held.drain(..at);
    }

    fn close(&mut self) {
        // Too little sound leaves a spectrum of silence, which holds no tones.
        let at = |share: f32| if self.part.total < 4 { vec![-150.; LINES / 2 + 1] } else { self.part.spectrum(share) };
        self.parts.push(Quiet { levels: at(LOW), middle: at(0.5), width: self.slow.rate / LINES as f64 });
        self.part.clear();
    }

    pub fn finish(mut self) -> Tones {
        if self.levels.total < 4 {
            return Tones { hum: None, note: None, music: None, whole: None };
        }
        if self.parts.is_empty() || self.read as f64 > (self.parts.len() as f64 + 0.4) * STRETCH * self.slow.rate {
            self.close();
        }
        let whole = Quiet { levels: self.levels.spectrum(LOW), middle: self.levels.spectrum(0.5), width: self.slow.rate / LINES as f64 };
        let score = |base: f64| (1..=8).filter_map(|n| whole.line(base * n as f64, 0.6)).map(|l| (l.1 - 10.).clamp(0., 20.)).sum::<f64>();
        let bases = [50., 60.].into_iter().flat_map(|b| (-8..=8).map(move |i| b + i as f64 * 0.05));
        let best = bases.map(|b| (b, score(b))).filter(|b| b.1 > 0.).max_by(|a, b| a.1.total_cmp(&b.1));
        let hum = best.and_then(|(base, _)| {
            let lines = whole.harmonics(base, 10.);
            // High harmonics pin the frequency down best.
            let (top, bottom) = lines.iter().fold((0., 0.), |s, (n, hz, _)| (s.0 + hz * *n as f64, s.1 + (*n as f64).powi(2)));
            let base = top / bottom;
            // A note such as F4 sits on a high multiple of 50 Hz, but has nothing at the low ones.
            let low = lines.first().is_some_and(|l| l.0 <= 3);
            let certain = low && (lines.len() >= 2 || lines[0].0 <= 2 && lines[0].2 > 20.);
            // Once the hum itself is sure, its fainter harmonics need less proof.
            (certain && mains_base(base)).then(|| Hum { base, harmonics: whole.harmonics(base, 7.).iter().map(|l| (l.0, l.2)).collect() })
        });
        let [mut note, mut music] = [None::<(f64, f64)>; 2];
        let louder = |best: &mut Option<(f64, f64)>, tone: (f64, f64)| if best.is_none_or(|b| tone.1 > b.1) { *best = Some(tone) };
        for part in &self.parts {
            let (electric, other): (Vec<_>, Vec<_>) = part.tones().into_iter()
                .partition(|t| mains(t.0, None, 0.6) || hum.as_ref().is_some_and(|h| (t.0 - (t.0 / h.base).round() * h.base).abs() < 1.5));
            if let Some(top) = other.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)) {
                louder(&mut note, top);
                // Once one tone is sure, its harmonics need less proof.
                let harmonics = (2..=8).filter_map(|n| part.line(top.0 * n as f64, 1.5)).filter(|l| l.1 > 8.).count();
                if other.len() > 1 || harmonics > 1 {
                    louder(&mut music, top);
                }
            }
            for tone in electric {
                let sounding = |p: &&Quiet| p.levels[0] > -150.;
                if self.parts.iter().filter(sounding).any(|p| p.level(tone.0) < tone.1 - MOVES && p.line(tone.0, 1.).is_none_or(|l| l.1 < GONE)) {
                    louder(&mut music, tone);
                }
            }
        }
        Tones { hum, note, music, whole: Some(whole) }
    }
}

impl Tones {
    /// The lines of a hum found in another channel, if this one has them too.
    pub fn share(&self, other: &Hum) -> Option<Hum> {
        let lines = self.whole.as_ref()?.harmonics(other.base, 10.);
        (!lines.is_empty()).then(|| Hum { base: other.base, harmonics: lines.iter().map(|l| (l.0, l.2)).collect() })
    }
}

/// Follows the size and phase of each line in one channel. Loud moments say little about hum, so pauses count most.
#[derive(Clone)]
pub struct Lines {
    turns: Vec<f64>,
    amount: f64,
    block: usize,
    at: usize,
    sums: Vec<Complex64>,
    power: f64,
    found: Vec<Vec<Complex64>>,
    weights: Vec<f64>,
}

/// Half the span one estimate draws on, in blocks of a twentieth of a second.
const SPAN: usize = 40;

/// Weighted sums around each block, and what they weigh.
fn smooth(found: &[Complex64], weights: &[f64]) -> Vec<(Complex64, f64)> {
    let count = weights.len();
    (0..count).map(|n| {
        let from = n.saturating_sub(SPAN);
        (from..(n + SPAN + 1).min(count)).fold((Complex64::default(), 0.), |(sum, total), i| {
            let w = weights[i] * (PI * (i as f64 - n as f64) / (2 * SPAN + 2) as f64).cos().powi(2);
            (sum + found[i] * w, total + w)
        })
    }).collect()
}

impl Lines {
    pub fn new(hum: &Hum, rate: u32, amount: f64) -> Lines {
        let turns: Vec<f64> = hum.harmonics.iter().map(|h| hum.base * h.0 as f64 / rate as f64).collect();
        let n = turns.len();
        Lines { turns, amount, block: (rate / 20) as usize, at: 0, sums: vec![Complex64::default(); n], power: 0., found: vec![Vec::new(); n], weights: Vec::new() }
    }

    fn spin(&self, line: usize) -> (Complex64, Complex64) {
        let turns = self.turns[line];
        (Complex64::cis(2. * PI * (turns * self.at as f64).fract()), Complex64::cis(2. * PI * turns))
    }

    pub fn learn(&mut self, samples: &[f32]) {
        let mut rest = samples;
        while !rest.is_empty() {
            let (part, after) = rest.split_at((self.block - self.at % self.block).min(rest.len()));
            for line in 0..self.turns.len() {
                let (mut wave, step) = self.spin(line);
                for s in part {
                    self.sums[line] += wave.conj() * *s as f64;
                    wave *= step;
                }
            }
            self.power += part.iter().map(|s| (*s as f64).powi(2)).sum::<f64>();
            self.at += part.len();
            rest = after;
            if self.at.is_multiple_of(self.block) {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        for (sum, found) in self.sums.iter_mut().zip(&mut self.found) {
            found.push(*sum * 2. / self.block as f64);
            *sum = Complex64::default();
        }
        self.weights.push(1. / (self.power / self.block as f64 + 1e-12));
        self.power = 0.;
    }

    /// Call once between learning and removing.
    pub fn settle(&mut self) {
        for found in &mut self.found {
            *found = smooth(found, &self.weights).into_iter().map(|(sum, total)| sum / total).collect();
        }
        self.at = 0;
    }

    /// How far the strongest line rises and falls over the whole sound, in decibels. Call before settling.
    pub fn moves(&self) -> f64 {
        let power = |f: &[Complex64]| f.iter().map(|v| v.norm_sqr()).sum::<f64>();
        let Some(line) = self.found.iter().max_by(|a, b| power(a).total_cmp(&power(b))) else { return 0. };
        // Digital silence was cut in later, so it does not count as a stop. The blocks at its edges are only partly sound.
        let silent = |n: usize| self.weights.get(n).is_some_and(|w| *w > 1e10);
        let weights: Vec<f64> = self.weights.iter().enumerate().map(|(n, w)| if silent(n) || silent(n + 1) || n > 0 && silent(n - 1) { 0. } else { *w }).collect();
        let mut levels: Vec<f64> = smooth(line, &weights).into_iter().filter(|s| s.1 > 0.).map(|(sum, total)| 10. * ((sum / total).norm_sqr() + 1e-20).log10()).collect();
        levels.sort_by(f64::total_cmp);
        let at = |share: f64| levels.get((levels.len().saturating_sub(1) as f64 * share) as usize).copied().unwrap_or(0.);
        at(0.95) - at(0.05)
    }

    /// Whether a part, given as shares of the whole, holds the strongest line within 20 dB of its usual level. Call after settling.
    pub fn holds(&self, from: f64, to: f64) -> bool {
        let power = |f: &[Complex64]| f.iter().map(|v| v.norm_sqr()).sum::<f64>() / f.len() as f64;
        let Some(line) = self.found.iter().max_by(|a, b| power(a).total_cmp(&power(b))) else { return false };
        let at = |share: f64| ((share * line.len() as f64) as usize).min(line.len());
        power(&line[at(from)..at(to)]) > 0.01 * power(line)
    }

    pub fn remove(&mut self, samples: &mut [f32]) {
        let count = self.weights.len();
        if count > 0 {
            for line in 0..self.turns.len() {
                let (mut wave, step) = self.spin(line);
                for (i, s) in samples.iter_mut().enumerate() {
                    // Each estimate belongs to the middle of its block.
                    let place = ((self.at + i) as f64 / self.block as f64 - 0.5).clamp(0., (count - 1) as f64);
                    let (n, mix) = (place as usize, place.fract());
                    let (a, b) = (self.found[line][n], self.found[line][(n + 1).min(count - 1)]);
                    *s -= (self.amount * ((a + (b - a) * mix) * wave).re) as f32;
                    wave *= step;
                }
            }
        }
        self.at += samples.len();
    }
}
