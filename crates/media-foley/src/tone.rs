//! Learn how a steady background sounds, then make new sound with the same spectrum, level and stereo image.
//! The noise is freshly drawn all the way through, so there is no loop to hear. Steady hums are made as pure tones.
use crate::{
    dsp::{median, Rng},
    Result,
};
use realfft::{num_complex::Complex32, ComplexToReal, RealFftPlanner};
use std::{f64::consts::TAU, ops::Range, sync::Arc};

/// One hum: its frequency, and its size and phase in each channel.
#[derive(Clone)]
pub struct Hum {
    pub hz: f64,
    pub parts: Vec<(f64, f64)>,
}

pub struct Model {
    channels: usize,
    size: usize,
    /// For each frequency, a lower triangle that turns independent noise into channels related like the sample's.
    mix: Vec<Vec<Complex32>>,
    pub hums: Vec<Hum>,
    pub frames: usize,
    pub left_out: usize,
}

type Matrix = Vec<Complex32>;

pub fn learn(samples: &[f32], channels: usize, rate: u32, parts: &[Range<usize>]) -> Option<Model> {
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let mut size = ((rate as f64 * 0.34) as usize).next_power_of_two();
    // A frame has to fit inside one part, so many short parts need shorter frames than one long one.
    let fits = |size: usize| parts.iter().map(|p| (p.len() + size / 4).saturating_sub(size) / (size / 4)).sum::<usize>();
    while size > 512 && (total < size * 5 || fits(size) < 12) {
        size /= 2;
    }
    let hop = size / 4;
    let bins = size / 2 + 1;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let window: Vec<f32> = (0..size).map(|i| (0.5 - 0.5 * (TAU * i as f64 / size as f64).cos()) as f32).collect();
    let mut work = fft.make_input_vec();
    // Each entry holds the spectra of all channels; `true` marks a frame that follows on from the one before.
    let mut frames: Vec<(bool, Vec<Vec<Complex32>>)> = Vec::new();
    for part in parts {
        let mut at = part.start;
        while at + size <= part.end {
            let spectra = (0..channels).map(|c| {
                for ((w, x), h) in work.iter_mut().zip(samples[at * channels + c..].iter().step_by(channels)).zip(&window) {
                    *w = x * h;
                }
                let mut out = fft.make_output_vec();
                fft.process(&mut work, &mut out).expect("matching sizes");
                out
            });
            frames.push((at > part.start, spectra.collect()));
            at += hop;
        }
    }
    let count = frames.len();
    let keep = usual(&frames, bins);
    frames.iter_mut().zip(&keep).for_each(|(f, k)| f.0 &= k);
    for i in 1..count {
        frames[i].0 &= keep[i - 1];
    }
    let kept: Vec<_> = frames.iter().zip(&keep).filter(|(_, k)| **k).map(|(f, _)| &f.1).collect();
    if kept.len() < 3 {
        return None;
    }
    let power = |f: &Vec<Vec<Complex32>>, k: usize| f.iter().map(|c| c[k].norm_sqr() as f64).sum::<f64>();
    // How the channels move together, averaged over time.
    let mut shared: Vec<Matrix> = (0..bins)
        .map(|k| {
            let mut m = vec![Complex32::default(); channels * channels];
            for f in &kept {
                for (r, row) in m.chunks_exact_mut(channels).enumerate() {
                    for (c, cell) in row.iter_mut().enumerate() {
                        *cell += f[r][k] * f[c][k].conj();
                    }
                }
            }
            m.iter_mut().for_each(|c| *c /= kept.len() as f32);
            m
        })
        .collect();
    let level: Vec<f64> = shared.iter().map(|m| (0..channels).map(|c| m[c * channels + c].re as f64).sum()).collect();
    if level.iter().sum::<f64>() < 1e-12 {
        return None;
    }
    let mut hums = Vec::new();
    // Short frames cannot tell a hum from the noise around it.
    if size as f64 > rate as f64 * 0.15 {
        for k in 4..bins - 12 {
            if (k - 3..=k + 3).any(|n| level[n] > level[k]) {
                continue;
            }
            let reach = 24.max(k / 40).min(k - 1);
            let near = (k - reach..=(k + reach).min(bins - 1)).filter(|n| n.abs_diff(k) > 4).map(|n| level[n]).collect();
            let floor = median(near);
            let each: Vec<f64> = kept.iter().map(|f| power(f, k)).collect();
            let wobble = (each.iter().map(|p| (p - level[k]).powi(2)).sum::<f64>() / each.len() as f64).sqrt() / level[k];
            if level[k] < floor * 8. || wobble > 0.6 {
                continue;
            }
            // The phase step between frames gives the frequency far more finely than the spectrum does.
            let turn: Complex32 = (1..count).filter(|i| frames[*i].0).flat_map(|i| (0..channels).map(move |c| (i, c))).map(|(i, c)| frames[i].1[c][k] * frames[i - 1].1[c][k].conj()).sum();
            let step = (turn.arg() as f64 - TAU * (k * hop) as f64 / size as f64 + TAU / 2.).rem_euclid(TAU) - TAU / 2.;
            let off = (step * size as f64 / (TAU * hop as f64)).clamp(-1., 1.);
            let lobe = if off.abs() < 1e-6 { 1. } else { (off * TAU / 2.).sin() / (off * TAU / 2.) / (1. - off * off).max(1e-6) };
            let lead = (0..channels).max_by(|a, b| shared[k][a * channels + a].re.total_cmp(&shared[k][b * channels + b].re)).unwrap_or(0);
            let parts = (0..channels).map(|c| {
                let above = (shared[k][c * channels + c].re as f64 - floor / channels as f64).max(0.);
                (above.sqrt() * 4. / (size as f64 * lobe.max(0.5)), shared[k][c * channels + lead].arg() as f64)
            });
            hums.push((k, Hum { hz: (k as f64 + off) * rate as f64 / size as f64, parts: parts.collect() }));
        }
    }
    // Fill the place of each hum with the noise on either side of it.
    for (k, _) in &hums {
        let (a, b) = (k.saturating_sub(4).max(1), (k + 4).min(bins - 1));
        let (low, high) = (shared[a].clone(), shared[b].clone());
        for (n, m) in shared.iter_mut().enumerate().take(b).skip(a + 1) {
            let t = (n - a) as f32 / (b - a) as f32;
            for ((c, l), h) in m.iter_mut().zip(&low).zip(&high) {
                *c = l * (1. - t) + h * t;
            }
        }
    }
    // Average over neighbors, or chance peaks in a short sample would ring for as long as the new sound lasts.
    let scale = (size as f64 / window.iter().map(|w| (*w as f64).powi(2)).sum::<f64>()).sqrt() / size as f64;
    let mix = (0..bins)
        .map(|k| {
            let reach = if k < 3 { 0 } else { (k / 32).max(1) };
            let near = &shared[k - reach..(k + reach + 1).min(bins)];
            let mut m = vec![Complex32::default(); channels * channels];
            for n in near {
                m.iter_mut().zip(n).for_each(|(a, b)| *a += b / near.len() as f32);
            }
            triangle(&m, channels, if k == 0 { 0. } else { scale as f32 })
        })
        .collect();
    Some(Model { channels, size, mix, hums: hums.into_iter().map(|h| h.1).collect(), frames: count, left_out: count - kept.len() })
}

/// Which frames are like the rest. A cough or a bump stands out in at least one wide band.
fn usual(frames: &[(bool, Vec<Vec<Complex32>>)], bins: usize) -> Vec<bool> {
    let mut keep = vec![true; frames.len()];
    let mut top = bins;
    while top > 32 {
        let levels: Vec<f64> = frames.iter().map(|(_, f)| f.iter().flat_map(|c| &c[top / 2..top]).map(|x| x.norm_sqr() as f64).sum()).collect();
        let limit = median(levels.clone()) * 2.5;
        keep.iter_mut().zip(levels).for_each(|(k, l)| *k &= l <= limit);
        top /= 2;
    }
    keep
}

/// Cholesky factor of a channel matrix.
fn triangle(m: &[Complex32], n: usize, scale: f32) -> Matrix {
    let mut l = vec![Complex32::default(); n * n];
    for r in 0..n {
        for c in 0..=r {
            let sum: Complex32 = (0..c).map(|k| l[r * n + k] * l[c * n + k].conj()).sum();
            let left = m[r * n + c] - sum;
            l[r * n + c] = if r == c {
                Complex32::new(left.re.max(0.).sqrt(), 0.)
            } else if l[c * n + c].re > 1e-12 {
                left / l[c * n + c].re
            } else {
                Complex32::default()
            };
        }
    }
    l.iter_mut().for_each(|x| *x *= scale);
    l
}

/// Endless noise from a model.
pub struct Noise<'a> {
    model: &'a Model,
    fft: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    rng: Rng,
    sum: Vec<Vec<f32>>,
    work: Vec<f32>,
    spectra: Vec<Vec<Complex32>>,
}

impl Model {
    pub fn channels(&self) -> usize {
        self.channels
    }
}

impl Noise<'_> {
    pub fn new(model: &Model, rng: Rng) -> Noise<'_> {
        let fft = RealFftPlanner::<f32>::new().plan_fft_inverse(model.size);
        let mut noise = Noise {
            model,
            window: (0..model.size).map(|i| ((i as f64 + 0.5) / model.size as f64 * TAU / 2.).sin() as f32).collect(),
            rng,
            sum: vec![vec![0.; model.size]; model.channels],
            work: vec![0.; model.size],
            spectra: vec![fft.make_input_vec(); model.channels],
            fft,
        };
        noise.next(&mut Vec::new());
        noise
    }

    /// Add the next half frame to `out`.
    pub fn next(&mut self, out: &mut Vec<f32>) {
        let (n, half) = (self.model.channels, self.model.size / 2);
        let mut white = [Complex32::default(); 8];
        for (k, m) in self.model.mix.iter().enumerate() {
            for w in &mut white[..n] {
                let (a, b) = self.rng.normals();
                *w = Complex32::new(a as f32, b as f32) * std::f32::consts::FRAC_1_SQRT_2;
            }
            for (s, row) in self.spectra.iter_mut().zip(m.chunks_exact(n)) {
                s[k] = row.iter().zip(&white).map(|(a, b)| a * b).sum();
            }
        }
        for (sum, s) in self.sum.iter_mut().zip(&mut self.spectra) {
            s[0].im = 0.;
            s[half].im = 0.;
            self.fft.process(s, &mut self.work).expect("matching sizes");
            sum.copy_within(half.., 0);
            sum[half..].fill(0.);
            for ((o, x), w) in sum.iter_mut().zip(&self.work).zip(&self.window) {
                *o += x * w;
            }
        }
        out.extend((0..half).flat_map(|i| self.sum.iter().map(move |s| s[i])));
    }
}

impl Hum {
    /// How far round the hum is at frame `origin`, heard in one part of a sound. None if the part is too short to tell.
    fn turn(&self, x: &[f32], rate: f64, part: Range<usize>, origin: usize) -> Option<f64> {
        let channels = self.parts.len();
        let step = TAU * self.hz / rate;
        if part.len() as f64 * step < TAU * 2. {
            return None;
        }
        let (mut re, mut im) = (0., 0.);
        for (i, f) in x[part.start * channels..part.end * channels].chunks_exact(channels).enumerate() {
            let w = 0.5 - 0.5 * (TAU * (i as f64 + 0.5) / part.len() as f64).cos();
            let angle = step * ((part.start + i) as f64 - origin as f64);
            for (s, (a, p)) in f.iter().zip(&self.parts) {
                let (sin, cos) = (angle + p).sin_cos();
                (re, im) = (re + *s as f64 * a * w * cos, im - *s as f64 * a * w * sin);
            }
        }
        Some(im.atan2(re))
    }

    /// Carry the hum across a gap whose two edges fade over `fade` frames. `before` and `after` are clean sound on either side.
    /// It leaves one side in step and bends by a hair to arrive in step with the other, so neither join clicks.
    pub fn bridge(&self, x: &mut [f32], rate: u32, gap: Range<usize>, fade: usize, before: Range<usize>, after: Range<usize>) {
        let (rate, length, channels) = (rate as f64, gap.len() as f64, self.parts.len());
        let own = TAU * self.hz * length / rate;
        let (left, right) = (self.turn(x, rate, before, gap.start), self.turn(x, rate, after, gap.end));
        let start = left.or(right.map(|r| r - own)).unwrap_or(0.);
        let bend = right.map_or(0., |r| (r - start - own + TAU / 2.).rem_euclid(TAU) - TAU / 2.);
        for (i, f) in x[gap.start * channels..gap.end * channels].chunks_exact_mut(channels).enumerate() {
            // The recording leaves by a square root, and the hum fills exactly what that takes away.
            let edge = ((i.min(gap.len() - 1 - i) as f64 + 0.5) / fade.max(1) as f64).min(1.);
            let (size, angle) = (1. - (1. - edge).sqrt(), start + (own + bend) * i as f64 / length);
            for (s, (a, p)) in f.iter_mut().zip(&self.parts) {
                *s += (a * (angle + p).cos() * size) as f32;
            }
        }
    }
}

/// Steady tones that come round exactly at the loop point.
pub struct Tones(Vec<(f64, Vec<(f64, f64)>)>);

impl Tones {
    pub fn new(hums: &[Hum], rate: u32, length: usize, rng: &mut Rng) -> Tones {
        Tones(
            hums.iter()
                .map(|h| {
                    let turns = (h.hz * length as f64 / rate as f64).round() / length as f64;
                    let start = rng.unit() * TAU;
                    (turns, h.parts.iter().map(|(a, p)| (*a, p + start)).collect())
                })
                .collect(),
        )
    }

    /// Add the tones to a block that begins at frame `at`.
    pub fn add(&self, at: usize, block: &mut [f32], channels: usize) {
        for (turns, parts) in &self.0 {
            let (step_sin, step_cos) = (turns * TAU).sin_cos();
            let (mut s, mut c) = ((turns * at as f64).fract() * TAU).sin_cos();
            let parts: Vec<_> = parts.iter().map(|(a, p)| (a * p.cos(), a * p.sin())).collect();
            for frame in block.chunks_exact_mut(channels) {
                for (x, (re, im)) in frame.iter_mut().zip(&parts) {
                    *x += (re * c - im * s) as f32;
                }
                (s, c) = (s * step_cos + c * step_sin, c * step_cos - s * step_sin);
            }
        }
    }
}

/// Run endless sound for `length` frames so that the end flows into the start.
/// `source` adds more frames each call; `sink` takes finished blocks with their position.
pub fn looped(length: usize, fade: usize, channels: usize, mut source: impl FnMut(&mut Vec<f32>), mut sink: impl FnMut(usize, &mut [f32]) -> Result<()>) -> Result<()> {
    let fade = fade.min(length / 4);
    let mut held = Vec::new();
    while held.len() < fade * channels {
        source(&mut held);
    }
    // What came before the first frame returns at the very end, so playing round again carries straight on.
    let before: Vec<f32> = held.drain(..fade * channels).collect();
    let mut at = 0;
    while at < length {
        if held.is_empty() {
            source(&mut held);
        }
        let n = (held.len() / channels).min(length - at);
        let block = &mut held[..n * channels];
        for i in (length - fade).saturating_sub(at)..n {
            let k = at + i + fade - length;
            let (s, c) = ((k as f64 + 0.5) / fade as f64 * TAU / 4.).sin_cos();
            for ch in 0..channels {
                let x = &mut block[i * channels + ch];
                *x = *x * c as f32 + before[k * channels + ch] * s as f32;
            }
        }
        sink(at, block)?;
        at += n;
        held.clear();
    }
    Ok(())
}
