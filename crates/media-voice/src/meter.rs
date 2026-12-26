//! Loudness (BS.1770, gated) and peaks between samples, for 48 kHz stereo.
use crate::filter::Biquad;
use realfft::{num_complex::{Complex32, Complex64}, ComplexToReal, RealFftPlanner, RealToComplex};
use std::{f64::consts::PI, sync::Arc};

pub const RATE: usize = 48000;

pub fn db(power: f64) -> f64 {
    10. * (power + 1e-15).log10()
}

/// Loudness-weighted power of a stereo frame.
#[derive(Clone)]
pub struct Weigh([[Biquad; 2]; 2]);

impl Weigh {
    pub fn new() -> Weigh {
        Weigh(std::array::from_fn(|_| Biquad::loudness(RATE as f64)))
    }

    pub fn power(&mut self, frame: &[f32]) -> f64 {
        self.0.iter_mut().zip(frame).map(|(f, s)| {
            let first = f[0].run(*s as f64);
            f[1].run(first).powi(2)
        }).sum()
    }
}

/// Mean weighted power as LUFS.
pub fn lufs(power: f64) -> f64 {
    db(power) - 0.691
}

pub struct Loudness {
    weigh: Weigh,
    sum: f64,
    count: usize,
    tenths: Vec<f64>,
}

impl Loudness {
    pub fn new() -> Loudness {
        Loudness { weigh: Weigh::new(), sum: 0., count: 0, tenths: Vec::new() }
    }

    pub fn push(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(2) {
            self.sum += self.weigh.power(frame);
            self.count += 1;
            if self.count == RATE / 10 {
                self.tenths.push(self.sum / self.count as f64);
                (self.sum, self.count) = (0., 0);
            }
        }
    }

    /// Integrated loudness. Very low when there is nothing to hear.
    pub fn integrated(&self) -> f64 {
        gated(&self.tenths)
    }
}

/// Loudness from the weighted power of every tenth of a second, leaving out the quiet parts.
pub fn gated(tenths: &[f64]) -> f64 {
    let blocks: Vec<f64> = tenths.windows(4).map(|w| w.iter().sum::<f64>() / 4.).filter(|p| lufs(*p) > -70.).collect();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let gate = lufs(mean(&blocks)) - 10.;
    let loud: Vec<f64> = blocks.into_iter().filter(|p| lufs(*p) > gate).collect();
    if loud.is_empty() { -120. } else { lufs(mean(&loud)) }
}

/// Looks at three points between samples: quick enough for every sample of a mix.
pub type Quick = TruePeak<24, 3>;
/// What the full look can still miss, in decibels.
pub const UNSEEN: f64 = 0.1;
/// Frames between a sample going in and its quick peak coming out.
pub const PEAK_DELAY: usize = 12;

/// The highest level a player's converter would reach around each sample.
pub struct TruePeak<const TAPS: usize, const BETWEEN: usize> {
    taps: [[f32; TAPS]; BETWEEN],
    /// The most any run of samples can grow between samples with these weights.
    growth: f32,
    past: [Vec<f32>; 2],
    at: usize,
    /// Frames for which the window still holds a sample loud enough to matter.
    busy: usize,
}

impl<const TAPS: usize, const BETWEEN: usize> TruePeak<TAPS, BETWEEN> {
    pub fn new() -> Self {
        let taps = std::array::from_fn(|p| std::array::from_fn(|i| {
            let x = i as f64 - (TAPS / 2 - 1) as f64 - (p + 1) as f64 / (BETWEEN + 1) as f64;
            let window = 0.5 + 0.5 * (2. * PI * x / (TAPS + 1) as f64).cos();
            ((PI * x).sin() / (PI * x) * window) as f32
        }));
        let growth = taps.iter().map(|t: &[f32; TAPS]| t.iter().map(|v| v.abs()).sum::<f32>()).fold(1., f32::max);
        TruePeak { taps, growth, past: [vec![0.; TAPS * 2], vec![0.; TAPS * 2]], at: 0, busy: 0 }
    }

    /// Peaks that cannot reach `care` come back as plain sample levels, which saves most of the work.
    pub fn push(&mut self, frame: &[f32], care: f32) -> f32 {
        let mut top = 0f32;
        self.busy = if frame.iter().any(|s| s.abs() * self.growth > care) { TAPS } else { self.busy.saturating_sub(1) };
        for (past, s) in self.past.iter_mut().zip(frame) {
            past[self.at] = *s;
            past[self.at + TAPS] = *s;
            let window: &[f32; TAPS] = past[self.at + 1..self.at + 1 + TAPS].try_into().expect("whole window");
            top = top.max(window[TAPS / 2 - 1].abs());
            if self.busy == 0 {
                continue;
            }
            for taps in &self.taps {
                let mut lanes = [0f32; 8];
                for (w, t) in window.chunks_exact(8).zip(taps.chunks_exact(8)) {
                    for i in 0..8 {
                        lanes[i] += w[i] * t[i];
                    }
                }
                top = top.max(lanes.iter().sum::<f32>().abs());
            }
        }
        self.at = (self.at + 1) % TAPS;
        top
    }
}

/// Samples looked at together, and how many of them the look moves on by. A shorter one reads sound near 24 kHz low.
const BLOCK: usize = 1 << 15;
const HOP: usize = BLOCK / 2;
/// Places looked at from one sample to the next.
const PLACES: usize = 8;

/// The highest true peak of a whole sound, right up to 24 kHz. Whole blocks are shifted by parts of a sample through their spectrum.
pub struct Highest {
    quick: Quick,
    bright: [[Biquad; 2]; 2],
    held: [Vec<f32>; 2],
    /// Highest quick peak and brightest sample in the last hop and in this one.
    seen: [(f32, f32); 2],
    top: f32,
    window: Vec<f32>,
    /// Turns each frequency by one place.
    turn: Vec<Complex32>,
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
}

impl Highest {
    pub fn new() -> Highest {
        let mut plan = RealFftPlanner::new();
        // Flat in the middle half, which is the part that is read.
        let window = (0..BLOCK).map(|i| {
            let edge = (i.min(BLOCK - 1 - i) as f64 + 0.5) / (HOP / 2) as f64;
            ((PI / 2. * edge.min(1.)).sin().powi(2) / BLOCK as f64) as f32
        }).collect();
        let turn = (0..=BLOCK / 2).map(|b| Complex64::cis(2. * PI * b as f64 / (BLOCK * PLACES) as f64)).map(|c| Complex32::new(c.re as f32, c.im as f32)).collect();
        Highest {
            quick: Quick::new(),
            bright: std::array::from_fn(|_| std::array::from_fn(|_| Biquad::high_pass(RATE as f64, 12000.))),
            held: std::array::from_fn(|_| vec![0.; HOP / 2]),
            seen: [(0., 0.); 2],
            top: 0.,
            window,
            turn,
            there: plan.plan_fft_forward(BLOCK),
            back: plan.plan_fft_inverse(BLOCK),
        }
    }

    pub fn push(&mut self, frame: &[f32]) {
        let quick = self.quick.push(frame, self.top * 0.7);
        let mut bright = 0f32;
        for ((s, held), filters) in frame.iter().zip(&mut self.held).zip(&mut self.bright) {
            held.push(*s);
            bright = bright.max(filters.iter_mut().fold(*s as f64, |x, f| f.run(x)).abs() as f32);
        }
        self.top = self.top.max(quick);
        self.seen[1] = (self.seen[1].0.max(quick), self.seen[1].1.max(bright));
        if self.held[0].len() == BLOCK {
            // The quick look is only wrong about bright sound, so most blocks need no more than that.
            let [a, b] = self.seen;
            if a.0.max(b.0).max(self.top * 0.7) * 1.03 + 2. * a.1.max(b.1) > self.top {
                self.look();
            }
            self.held.iter_mut().for_each(|h| drop(h.drain(..HOP)));
            self.seen = [b, (0., 0.)];
        }
    }

    fn look(&mut self) {
        let mut spectrum = self.there.make_output_vec();
        let mut fine = vec![0f32; HOP * PLACES + 2];
        for held in &self.held {
            let mut work: Vec<f32> = held.iter().zip(&self.window).map(|(s, w)| s * w).collect();
            self.there.process(&mut work, &mut spectrum).expect("matching sizes");
            for place in 0..PLACES {
                let mut shifted = spectrum.clone();
                shifted[0].im = 0.;
                shifted[BLOCK / 2].im = 0.;
                self.back.process(&mut shifted, &mut work).expect("matching sizes");
                fine[1..].iter_mut().skip(place).step_by(PLACES).zip(&work[HOP / 2..]).for_each(|(f, w)| *f = w.abs());
                spectrum.iter_mut().zip(&self.turn).for_each(|(s, t)| *s *= *t);
            }
            for w in fine.windows(3).filter(|w| w[1] >= w[0] && w[1] >= w[2] && w[1] > self.top * 0.98).map(|w| (w[0], w[1], w[2])).collect::<Vec<_>>() {
                // The crest of a curve through three places.
                let bend = 2. * w.1 - w.0 - w.2;
                let crest = if bend > 0. { w.1 + (w.0 - w.2).powi(2) / (8. * bend) } else { w.1 };
                self.top = self.top.max(crest);
            }
        }
    }

    pub fn finish(mut self) -> f32 {
        (0..BLOCK).for_each(|_| self.push(&[0.; 2]));
        self.top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shortcut for quiet passages must never hide a peak, even with the worst possible samples.
    #[test]
    fn the_shortcut_never_hides_a_peak() {
        const TAPS: usize = 24;
        let taps = Quick::new().taps;
        for care in [0.3f32, 0.7, 0.99] {
            for level in [0.3f32, 0.4, 0.45, 0.5, 0.6] {
                let (mut quick, mut full) = (Quick::new(), Quick::new());
                let mut highest = 0f32;
                for i in 0..TAPS * 40 {
                    let sign = if (i / TAPS).is_multiple_of(2) { taps[1][i % TAPS].signum() } else { 0. };
                    let frame = [sign * level; 2];
                    let (a, b) = (quick.push(&frame, care), full.push(&frame, 0.));
                    assert!(b <= care || a == b, "{a} {b}");
                    highest = highest.max(b);
                }
                assert!(highest > level * 1.5);
            }
        }
    }

    #[test]
    fn finds_a_peak_between_samples() {
        // A quarter-rate tone sampled 45 degrees off its crest reads 3 dB low.
        let mut peak = Quick::new();
        let top = (0..4800).map(|i| peak.push(&[((i as f64 / 4. + 0.125) * 2. * PI).sin() as f32; 2], 0.)).skip(100).fold(0., f32::max);
        assert!((top - 1.).abs() < 0.01, "{top}");
    }

    /// A cosine at almost 24 kHz whose crest lies between samples, shaped so that it has a single highest point.
    #[test]
    fn reads_sound_near_the_top_of_the_range() {
        for hz in [997., 15000., 21000., 23000., 23700.] {
            for shift in [0., 0.25, 0.47, 0.5] {
                let mut highest = Highest::new();
                for i in 0..RATE {
                    let t = (i as f64 - 24000. - shift) / RATE as f64;
                    highest.push(&[(0.5 * (2. * PI * hz * t).cos() * (-(t * 60.).powi(2)).exp()) as f32; 2]);
                }
                let off = 20. * (highest.finish() as f64 / 0.5).log10();
                assert!(off.abs() < 0.02, "{hz} Hz, {shift}: {off:.3} dB");
            }
        }
    }
}
