//! What the room sounds like between words: steady noise and echo.
use crate::stft::Shape;

/// Histograms of power per frequency. Memory stays the same for any length.
pub struct Histogram {
    bins: usize,
    counts: Vec<u32>,
    pub total: u32,
}

const LEVELS: usize = 260;
const STEP: f32 = 0.75;
const LOWEST: f32 = -150.;

impl Histogram {
    pub fn new(bins: usize) -> Histogram {
        Histogram { bins, counts: vec![0; bins * LEVELS], total: 0 }
    }

    pub fn add(&mut self, power: impl Iterator<Item = f32>) {
        for (bin, p) in power.enumerate() {
            let level = ((10. * (p + 1e-20).log10() - LOWEST) / STEP) as usize;
            self.counts[bin * LEVELS + level.min(LEVELS - 1)] += 1;
        }
        self.total += 1;
    }

    /// The level a share of frames stay under, in decibels.
    fn quantile(&self, bin: usize, share: f32) -> f32 {
        let goal = (share * self.total as f32).max(1.);
        let mut sum = 0f32;
        for (level, count) in self.counts[bin * LEVELS..(bin + 1) * LEVELS].iter().enumerate() {
            let next = sum + *count as f32;
            if next >= goal {
                return LOWEST + STEP * (level as f32 + (goal - sum) / *count as f32);
            }
            sum = next;
        }
        LOWEST
    }

    pub fn clear(&mut self) {
        self.counts.fill(0);
        self.total = 0;
    }

    pub fn spectrum(&self, share: f32) -> Vec<f32> {
        (0..self.bins).map(|b| self.quantile(b, share)).collect()
    }
}

/// Frequency ranges used to watch sound die away after words.
pub const BANDS: usize = 6;
const EDGES: [f64; BANDS + 1] = [250., 400., 630., 1000., 1600., 2500., 4000.];

pub struct Bands([std::ops::Range<usize>; BANDS]);

impl Bands {
    pub fn new(shape: Shape) -> Bands {
        Bands(std::array::from_fn(|i| {
            let from = shape.bin(EDGES[i]);
            from..shape.bin(EDGES[i + 1]).max(from + 1)
        }))
    }

    pub fn levels(&self, power: &[f32]) -> [f32; BANDS] {
        std::array::from_fn(|i| 10. * (power[self.0[i].clone()].iter().sum::<f32>() + 1e-20).log10())
    }
}

/// Seconds for sound to fall 60 dB in the room, from how fast the quickest word endings fade.
/// No ending can fade faster than the room lets it.
pub fn decay(levels: &[[f32; BANDS]], noise: &[f32; BANDS], shape: Shape) -> Option<f64> {
    let step = shape.hop as f64 / shape.rate as f64;
    let shortest = (0.09 / step).round() as usize;
    let mut times = Vec::new();
    for band in 0..BANDS {
        // Noise flattens every ending, so take it out of the levels first.
        let hiss = 10f32.powf(noise[band] / 10.);
        let sound: Vec<f32> = levels.iter().map(|l| 10. * (10f32.powf(l[band] / 10.) - hiss).max(hiss * 0.3 + 1e-20).log10()).collect();
        let smooth: Vec<f32> = sound.windows(5).map(|w| w.iter().sum::<f32>() / 5.).collect();
        if smooth.is_empty() {
            continue;
        }
        let mut sorted = smooth.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = (noise[band] + 4.).max(sorted[sorted.len() / 10] + 6.).max(sorted[sorted.len() * 95 / 100] - 45.);
        let mut at = 0;
        while at + shortest < smooth.len() {
            let mut end = at;
            while end + 1 < smooth.len() && smooth[end + 1] < smooth[end] - 0.02 && smooth[end + 1] > floor {
                end += 1;
            }
            if end - at >= shortest && smooth[at] - smooth[end] >= 10. {
                // Skip the first moments, which are still the word itself.
                let from = at + (end - at) / 4;
                let n = (end - from + 1) as f64;
                let (mx, my) = ((n - 1.) / 2., smooth[from..=end].iter().map(|v| *v as f64).sum::<f64>() / n);
                let (mut xy, mut xx) = (0., 0.);
                for (i, v) in smooth[from..=end].iter().enumerate() {
                    xy += (i as f64 - mx) * (*v as f64 - my);
                    xx += (i as f64 - mx).powi(2);
                }
                times.push(-60. / (xy / xx) * step);
            }
            at = end.max(at + 1);
        }
    }
    times.sort_by(f64::total_cmp);
    (times.len() >= 6).then(|| times[times.len() / 4])
}

pub struct Room {
    /// Noise power per frequency, one spectrum per stretch.
    stretches: Vec<Vec<f32>>,
    /// Noise from the room tone a person marked. It is used for cleaning, never for judging the result.
    pub marked: Option<Vec<f32>>,
    length: usize,
    /// How far the quietest moments spread, in decibels. Real room tone barely moves.
    pub spread: f64,
    /// Share of the file that is digital silence.
    pub silent: f64,
    pub levels: Vec<[f32; BANDS]>,
    pub totals: Vec<f32>,
}

impl Room {
    /// Noise at one frame as the quiet moments show it, blended between stretches.
    pub fn noise(&self, frame: usize, into: &mut [f32]) {
        let place = (frame as f32 / self.length as f32 - 0.5).clamp(0., (self.stretches.len() - 1) as f32);
        let (a, mix) = (place as usize, place.fract());
        let (x, y) = (&self.stretches[a], &self.stretches[(a + 1).min(self.stretches.len() - 1)]);
        for ((n, x), y) in into.iter_mut().zip(x).zip(y) {
            *n = x + (y - x) * mix;
        }
    }

    /// The noise to clean away at one frame.
    pub fn unwanted(&self, frame: usize, into: &mut [f32]) {
        match &self.marked {
            Some(m) => into.copy_from_slice(m),
            None => self.noise(frame, into),
        }
    }

    pub fn average(&self) -> Vec<f32> {
        let n = self.stretches.len() as f32;
        (0..self.stretches[0].len()).map(|b| self.stretches.iter().map(|s| s[b]).sum::<f32>() / n).collect()
    }
}

pub struct Learn {
    shape: Shape,
    range: Option<(f64, f64)>,
    /// The last few frames. A plain average forgets loud speech as soon as it has passed.
    recent: Vec<Vec<f32>>,
    smooth: Vec<f32>,
    levels: Histogram,
    /// Nothing where a stretch was nearly all digital silence.
    stretches: Vec<Option<Vec<f32>>>,
    spreads: Vec<f64>,
    picked: (Vec<f64>, usize),
    bands: Bands,
    history: Vec<[f32; BANDS]>,
    totals: Vec<f32>,
    silent: usize,
    /// Frames since the last digital silence, which says nothing about the room.
    sounding: usize,
}

/// Seconds of sound that share one idea of the noise.
pub const STRETCH: f64 = 20.;
const RECENT: usize = 9;
/// Noise is read from the quietest few frames, which sit below its true mean.
const LOW: f32 = 0.03;
const BIAS: f32 = 3.8;

impl Learn {
    pub fn new(shape: Shape, range: Option<(f64, f64)>) -> Learn {
        Learn {
            shape,
            range,
            recent: Vec::new(),
            smooth: vec![0.; shape.bins],
            levels: Histogram::new(shape.bins),
            stretches: Vec::new(),
            spreads: Vec::new(),
            picked: (vec![0.; shape.bins], 0),
            bands: Bands::new(shape),
            history: Vec::new(),
            totals: Vec::new(),
            silent: 0,
            sounding: 0,
        }
    }

    /// Takes the power of one frame, averaged over channels.
    pub fn push(&mut self, power: &[f32]) {
        let frame = self.totals.len();
        let total = self.shape.level(power.iter().map(|p| *p as f64).sum()) as f32;
        self.totals.push(total);
        self.history.push(self.bands.levels(power));
        if let Some((from, to)) = self.range {
            // Frame n covers the time up to its own end, so stay clear of both edges.
            let time = frame as f64 * self.shape.hop as f64 / self.shape.rate as f64;
            if time >= from + 0.032 && time <= to {
                self.picked.0.iter_mut().zip(power).for_each(|(s, p)| *s += *p as f64);
                self.picked.1 += 1;
            }
        }
        if self.recent.len() < RECENT {
            self.recent.push(power.to_vec());
        } else {
            self.recent[frame % RECENT].copy_from_slice(power);
        }
        self.smooth.fill(0.);
        let share = 1. / self.recent.len() as f32;
        for past in &self.recent {
            self.smooth.iter_mut().zip(past).for_each(|(s, p)| *s += p * share);
        }
        if total < -100. {
            self.silent += 1;
            self.sounding = 0;
        } else {
            self.sounding += 1;
        }
        if self.sounding >= RECENT || self.sounding > frame {
            self.levels.add(self.smooth.iter().copied());
        }
        if self.totals.len().is_multiple_of(self.shape.frames(STRETCH) as usize) {
            self.close();
        }
    }

    fn close(&mut self) {
        let second = self.shape.frames(1.) as usize;
        if (self.levels.total as usize) < second && self.totals.len() > second * 2 {
            self.stretches.push(None);
            self.levels.clear();
            return;
        }
        let low = self.levels.spectrum(LOW);
        let (near, far) = (self.levels.spectrum(0.04), self.levels.spectrum(0.2));
        let (from, to) = (self.shape.bin(200.), self.shape.bin(6000.));
        self.spreads.push((from..to).map(|b| (far[b] - near[b]) as f64).sum::<f64>() / (to - from) as f64);
        // Neighbouring frequencies share what one alone estimates poorly, but a tone must stay a tone.
        let smooth = (0..low.len()).map(|b| {
            let near = &low[b.saturating_sub(2)..(b + 3).min(low.len())];
            let mean = near.iter().sum::<f32>() / near.len() as f32;
            10f32.powf((if low[b] > mean + 3. { low[b] } else { mean } + BIAS) / 10.)
        });
        self.stretches.push(Some(smooth.collect()));
        self.levels.clear();
    }

    pub fn finish(mut self) -> Room {
        let full = self.shape.frames(STRETCH) as usize;
        if self.stretches.is_empty() || self.totals.len() % full > full * 2 / 5 {
            self.close();
        }
        // A silent stretch borrows from the one before it, or from the first that has sound.
        let mut last = self.stretches.iter().flatten().next().cloned().unwrap_or_else(|| vec![0.; self.shape.bins]);
        let stretches = self.stretches.into_iter().map(|s| {
            if let Some(s) = s {
                last = s;
            }
            last.clone()
        }).collect();
        let n = self.picked.1 as f64;
        let marked = (n > 0.).then(|| self.picked.0.iter().map(|p| (p / n) as f32).collect());
        self.spreads.sort_by(f64::total_cmp);
        Room {
            spread: self.spreads.get(self.spreads.len() / 2).copied().unwrap_or(0.),
            stretches,
            marked,
            length: full,
            silent: self.silent as f64 / self.totals.len() as f64,
            levels: self.history,
            totals: self.totals,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stft::Analysis;

    fn white(seed: u64) -> impl FnMut() -> f32 {
        let mut s = seed;
        move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s as f64 / u64::MAX as f64 - 0.5) as f32
        }
    }

    #[test]
    fn learns_a_known_noise_under_bursts() {
        let shape = Shape::new(48000);
        let (mut noise, mut learn, mut analysis) = (white(7), Learn::new(shape, None), Analysis::new(shape));
        // Loud bursts cover 60% of the time.
        let sound = (0..48000 * 45).map(|i| noise() * 0.01 * if i % 24000 < 14400 { 40. } else { 1. });
        let mut power = vec![0.; shape.bins];
        analysis.push(sound, |f| {
            power.iter_mut().zip(f).for_each(|(p, c)| *p = c.norm_sqr());
            learn.push(&power);
        });
        let found = learn.finish().average();
        let truth = 10. * (1e-4f64 / 12.).log10();
        let level = shape.level(found.iter().map(|p| *p as f64).sum());
        println!("learned {level:.2} dB, truth {truth:.2} dB");
        assert!((level - truth).abs() < 1.);
    }

    #[test]
    fn learns_steady_noise_without_bias() {
        let shape = Shape::new(48000);
        let (mut noise, mut learn, mut analysis) = (white(11), Learn::new(shape, None), Analysis::new(shape));
        let mut power = vec![0.; shape.bins];
        analysis.push((0..48000 * 45).map(|_| noise() * 0.01), |f| {
            power.iter_mut().zip(f).for_each(|(p, c)| *p = c.norm_sqr());
            learn.push(&power);
        });
        let room = learn.finish();
        let level = shape.level(room.average().iter().map(|p| *p as f64).sum()) - 10. * (1e-4f64 / 12.).log10();
        println!("steady noise read {level:+.2} dB off, spread {:.2} dB", room.spread);
        assert!(level.abs() < 1.5);
    }
}
