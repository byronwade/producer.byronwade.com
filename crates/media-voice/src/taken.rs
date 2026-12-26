//! What cleanup took away. Steady noise has no pitch, so notes and other held tones in it are a loss, whatever was found beforehand.
use crate::{hum::{mains, Slow}, room::STRETCH};
use realfft::{num_complex::Complex32, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Where notes and their lower harmonics lie, in Hz.
const LOW: f64 = 40.;
const HIGH: f64 = 4300.;
/// Sound this weak in one line, as a share of full scale, is not worth keeping.
const SILENT: f32 = 1e-11;

/// Spectra of the sound before cleanup, and of what cleanup took from it.
struct Look {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    from: usize,
    lines: usize,
    around: usize,
    work: Vec<f32>,
    out: Vec<Complex32>,
    before: Vec<f32>,
    taken: Vec<f32>,
}

/// Power of each line beside the middle of its surroundings, as a natural logarithm.
fn stand(power: &[f32], from: usize, lines: usize, around: usize, wide: bool, into: &mut [f32]) {
    let step = (around / 5).max(1);
    let mut near = Vec::new();
    for (n, part) in into[..lines].chunks_mut(step).enumerate() {
        let at = from + n * step + step / 2;
        near.clear();
        near.extend_from_slice(&power[at.saturating_sub(around)..(at + around + 1).min(power.len())]);
        let half = near.len() / 2;
        let middle = near.select_nth_unstable_by(half, f32::total_cmp).1.max(SILENT);
        for (i, v) in part.iter_mut().enumerate() {
            let b = from + n * step + i;
            let own = if wide { (power[b - 1] + power[b] + power[b + 1]) / 3. } else { power[b] };
            *v = (own / middle).clamp(0.01, 100.).ln();
        }
    }
}

impl Look {
    fn new(size: usize, rate: f64) -> Look {
        let fft = RealFftPlanner::new().plan_fft_forward(size);
        let window = (0..size).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / size as f32).sin().powi(2) * 4. / size as f32).collect();
        let bin = |hz: f64| (hz * size as f64 / rate) as usize;
        let from = bin(LOW).max(2);
        Look { from, lines: bin(HIGH).min(size / 2 - 1) - from, around: bin(80.).max(5), work: vec![0.; size], out: fft.make_output_vec(), before: vec![0.; size / 2 + 1], taken: vec![0.; size / 2 + 1], fft, window }
    }

    fn see(&mut self, before: &[f32], taken: &[f32]) {
        for (sound, power) in [(before, &mut self.before), (taken, &mut self.taken)] {
            self.work.iter_mut().zip(sound).zip(&self.window).for_each(|((w, s), h)| *w = s * h);
            self.fft.process(&mut self.work, &mut self.out).expect("matching sizes");
            power.iter_mut().zip(&self.out).for_each(|(p, c)| *p = c.norm_sqr());
        }
    }
}

/// Frames of short spectra over which a note must hold its level: 0.4 seconds.
const HOLD: usize = 13;

/// Watches one channel.
pub struct Taken {
    slow: [Slow; 2],
    held: [Vec<f32>; 2],
    hop: usize,
    echo: bool,
    long: Look,
    short: Look,
    stand: Vec<f32>,
    /// Evidence for a held line at each long frequency. It builds while the line stands out and drains when it does not.
    proof: Vec<f32>,
    /// The last few short frames: level, how far it stands out, and the share that was taken.
    recent: Vec<Vec<[f32; 3]>>,
    count: usize,
    /// For each stretch, how many long frames each line was sure in, and how many short frames each held its level in.
    parts: Vec<(Vec<u16>, Vec<u16>)>,
    width: [f64; 2],
}

/// Notes in what was taken, in the stretch that lost the most of them.
#[derive(Clone, Copy)]
pub struct Notes {
    /// Lines held at once, on average, beside what steady noise and a voice show. Above 1 is a loss.
    pub score: f64,
    /// The strongest line, in Hz. Too coarse to name a low note once echo cleanup has run.
    pub hz: f64,
}

impl Taken {
    /// Echo that is taken out has the pitch of the voice, so then only a level that holds still shows a note.
    pub fn new(rate: u32, echo: bool) -> Taken {
        let slow = [Slow::new(rate), Slow::new(rate)];
        let own = slow[0].rate;
        // Spectra of about half and an eighth of a second.
        let hop = (own * 0.064 / 32.).round() as usize * 32;
        let (long, short) = (Look::new(hop * 8, own), Look::new(hop * 2, own));
        let (proof, stand) = (vec![0.; long.lines], vec![0.; long.lines]);
        let width = [own / (hop * 8) as f64, own / (hop * 2) as f64];
        Taken { slow, held: Default::default(), hop, echo, long, short, stand, proof, recent: Vec::new(), count: 0, parts: Vec::new(), width }
    }

    pub fn push(&mut self, before: &[f32], after: &[f32]) {
        self.slow[0].push(before.iter().copied(), &mut self.held[0]);
        self.slow[1].push(before.iter().zip(after).map(|(b, a)| b - a), &mut self.held[1]);
        let mut at = 0;
        while at + self.hop * 8 <= self.held[0].len() {
            let part = (self.count as f64 * self.hop as f64 / self.slow[0].rate / STRETCH) as usize;
            if self.parts.len() <= part {
                self.parts.push((vec![0; self.long.lines], vec![0; self.short.lines]));
            }
            self.long(at);
            // Two short looks in the middle of the long one.
            if self.echo {
                self.short(at + self.hop * 3);
                self.short(at + self.hop * 7 / 2);
            }
            self.count += 1;
            at += self.hop;
        }
        self.held.iter_mut().for_each(|h| drop(h.drain(..at)));
    }

    fn long(&mut self, at: usize) {
        let look = &mut self.long;
        let part = at..at + self.hop * 8;
        look.see(&self.held[0][part.clone()], &self.held[1][part]);
        stand(&look.taken, look.from, look.lines, look.around, false, &mut self.stand);
        let sure = &mut self.parts.last_mut().expect("a stretch").0;
        for (i, proof) in self.proof.iter_mut().enumerate() {
            let (b, taken) = (look.from + i, &look.taken);
            // A line that lost less than 7% of its height was let through, as a voice is.
            let lost = taken[b] > 0.005 * look.before[b];
            let step = if lost { self.stand[i].max(-1.) } else { -1. };
            *proof = (*proof + step - 1.5).clamp(0., 60.);
            // Only the crest counts, not the slopes beside it.
            sure[i] += (*proof > 10. && taken[b] >= taken[b - 1] && taken[b] >= taken[b + 1]) as u16;
        }
    }

    fn short(&mut self, at: usize) {
        let look = &mut self.short;
        let part = at..at + self.hop * 2;
        look.see(&self.held[0][part.clone()], &self.held[1][part]);
        stand(&look.before, look.from, look.lines, look.around, true, &mut self.stand);
        if self.recent.len() == HOLD {
            self.recent.rotate_left(1);
            self.recent.pop();
        }
        self.recent.push((0..look.lines).map(|i| {
            let b = look.from + i;
            let level = (look.before[b - 1] + look.before[b] + look.before[b + 1]).max(1e-20).ln();
            [level, self.stand[i], (look.taken[b] / look.before[b].max(1e-20)).min(1.).sqrt()]
        }).collect());
        if self.recent.len() < HOLD {
            return;
        }
        let steady = &mut self.parts.last_mut().expect("a stretch").1;
        for (i, count) in steady.iter_mut().enumerate() {
            let mut sums = [0f32; 4];
            for r in &self.recent {
                let [level, stand, lost] = r[i];
                sums = [sums[0] + level, sums[1] + level * level, sums[2] + stand, sums[3] + lost];
            }
            let [level, square, stand, lost] = sums.map(|s| s / HOLD as f32);
            // Within 1.4 dB, which neither noise nor the fading of a room manages for long.
            let still = square - level * level < (1.4f32 / 4.343).powi(2);
            *count += (still && stand > 1.2 && lost > 0.1) as u16;
        }
    }

    /// Leaves out lines at the mains or a known hum, and one whine that runs through the whole sound, as a fan makes.
    pub fn finish(self, hum: Option<f64>) -> Notes {
        let [fine, coarse] = self.width;
        let place = |hz: f64, reach: f64| {
            let bin = |hz: f64| ((hz / fine).round() as usize).saturating_sub(self.long.from).min(self.long.lines - 1);
            bin(hz - reach)..bin(hz + reach) + 1
        };
        let full = STRETCH / (self.hop as f64 / self.slow[0].rate);
        let hz = |i: usize| (self.long.from + i) as f64 * fine;
        // Hum too faint to be found shows only its lowest lines. Higher up, notes sit at multiples of the mains too.
        let electric = |i: usize| hz(i) < 430. && mains(hz(i), None, 2.5) || hum.is_some_and(|base| (hz(i) - (hz(i) / base).round() * base).abs() < 2.5);
        // A fan never pauses for breath. A note does, but not always within ten seconds.
        let least = |i: usize| self.parts.iter().enumerate().map(|(n, p)| {
            let frames = (self.count as f64 - n as f64 * full).min(full);
            p.0[i.saturating_sub(1)..(i + 2).min(self.long.lines)].iter().map(|n| *n as f64).sum::<f64>() / frames
        }).fold(1., f64::min);
        let whine = (0..self.long.lines).filter(|i| !electric(*i)).map(|i| (i, least(i))).max_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|w| w.1 > 0.5 && self.count as f64 > full / 2.);
        let noise = |i: usize| electric(i) || whine.is_some_and(|w| w.0.abs_diff(i) <= 2);
        let most = |lines: &[u16]| lines.iter().copied().max().unwrap_or(0);
        self.parts.iter().map(|(sure, steady)| {
            // A hum or whine taken as noise comes and goes with the voice, which puts more lines beside it.
            let beside = |i: usize| [hum.map(|base| (hz(i) / base).round() * base), whine.map(|w| hz(w.0))].into_iter().flatten()
                .any(|line| (hz(i) - line).abs() < 15. && most(&sure[place(line, fine)]) >= sure[i]);
            let wanted: Vec<u16> = sure.iter().enumerate().map(|(i, n)| if *n == 0 || noise(i) || beside(i) { 0 } else { *n }).collect();
            let sum = |lines: &[u16]| lines.iter().map(|n| *n as f64).sum::<f64>() / full;
            let top = |lines: &[u16]| lines.iter().enumerate().max_by_key(|l| l.1).map_or(0, |l| l.0);
            if !self.echo {
                return Notes { score: sum(&wanted) / LONG, hz: hz(top(&wanted)) };
            }
            // A short look is too coarse to tell hum from a note beside it, so ask the long one.
            let still: Vec<u16> = steady.iter().enumerate().map(|(i, n)| {
                let near = place((self.short.from + i) as f64 * coarse, coarse * 3.5);
                if most(&wanted[near.clone()]) * 2 >= most(&sure[near]) { *n } else { 0 }
            }).collect();
            Notes { score: sum(&still) / 2. / SHORT, hz: (self.short.from + top(&still)) as f64 * coarse }
        }).fold(Notes { score: 0., hz: 0. }, |a, b| if b.score > a.score { b } else { a })
    }
}

/// Lines held at once, on average over a stretch, that noise and voices stay under: in long looks, and in short ones.
const LONG: f64 = 0.15;
const SHORT: f64 = 0.024;
