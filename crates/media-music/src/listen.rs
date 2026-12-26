//! What each beat sounds like, and where its attack falls. The same measurement is used to
//! plan the joins and to check the finished file.
use crate::{
    audio::{self, Format, Store},
    Result,
};
use realfft::RealFftPlanner;
use std::path::Path;

pub const BANDS: usize = 24;

/// One beat: loudness per band in dB, and how the energy spreads over the twelve notes.
#[derive(Clone, Copy)]
pub struct Beat {
    pub bands: [f32; BANDS],
    pub notes: [f32; 12],
}

/// How different two beats sound. About 0 for a repeat; 1 is another chord and another sound.
pub fn difference(a: &Beat, b: &Beat) -> f64 {
    let bands = a.bands.iter().zip(&b.bands).map(|(x, y)| (x - y).powi(2)).sum::<f32>() / BANDS as f32;
    let same: f32 = a.notes.iter().zip(&b.notes).map(|(x, y)| x * y).sum();
    let (qa, qb) = (a.notes.iter().all(|n| *n == 0.), b.notes.iter().all(|n| *n == 0.));
    let notes = if qa && qb { 0. } else { 1. - same };
    (bands.sqrt() / 15. + 0.6 * notes) as f64
}

pub struct Heard {
    pub beats: Vec<Beat>,
    /// Log energy of short blocks of the first difference, which favours attacks over boom.
    energy: Vec<f32>,
    block: f64,
    pub seconds: f64,
    /// The highest sample, where 1 is full scale.
    pub peak: f32,
}

/// One pass over a track. Channels are measured apart and their power added, because a mix of
/// them loses whatever is opposite on two sides. `store` also keeps the decoded sound for cutting.
pub fn listen(file: &Path, track: usize, f: &Format, beats: &[f64], mut store: Option<&mut Store>) -> Result<Heard> {
    let rate = f.rate as f64;
    let size = ((rate * 0.17) as usize).next_power_of_two();
    let hop = size / 4;
    let bin = rate / size as f64;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let (mut work, mut spectrum) = (fft.make_input_vec(), fft.make_output_vec());
    let window: Vec<f32> = (0..size).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / size as f32).sin().powi(2)).collect();
    // Where each spectrum bin goes: one band, and one note when it is in the tuneful range.
    let places: Vec<(usize, usize)> = (0..spectrum.len()).map(|k| {
        let hz = k as f64 * bin;
        let band = if (40. ..14_000.).contains(&hz) { ((hz / 40.).ln() / (350f64).ln() * BANDS as f64) as usize } else { BANDS };
        let note = if (100. ..2500.).contains(&hz) { ((hz / 440.).log2() * 12.).round().rem_euclid(12.) as usize } else { 12 };
        (band, note)
    }).collect();

    let last = beats[beats.len() - 1];
    let ends: Vec<f64> = beats.iter().skip(1).copied().chain([2. * last - beats[beats.len() - 2]]).collect();
    let mut sums = vec![([0f64; BANDS + 1], [0f64; 13], 0u32); beats.len()];
    let (mut held, mut frame, mut current) = (vec![vec![0f32; size / 2]; f.channels], 0usize, 0usize);
    let length = (rate / 2000.).round() as usize;
    let (mut energy, mut sum, mut n, mut total, mut peak) = (Vec::<f32>::new(), 0f32, 0, 0u64, 0f32);
    let mut before = vec![0f32; f.channels];

    let mut spectra = |held: &mut [Vec<f32>]| {
        let mut at = 0;
        while at + size <= held[0].len() {
            let time = (frame * hop) as f64 / rate;
            frame += 1;
            while current < beats.len() && time >= ends[current] {
                current += 1;
            }
            if current < beats.len() && time >= beats[current] {
                let beat = &mut sums[current];
                beat.2 += 1;
                for channel in held.iter() {
                    for ((w, s), h) in work.iter_mut().zip(&channel[at..]).zip(&window) {
                        *w = s * h;
                    }
                    fft.process(&mut work, &mut spectrum).expect("matching sizes");
                    for (c, (band, note)) in spectrum.iter().zip(&places) {
                        let power = c.norm_sqr() as f64;
                        beat.0[*band] += power;
                        beat.1[*note] += power;
                    }
                }
            }
            at += hop;
        }
        held.iter_mut().for_each(|h| drop(h.drain(..at)));
    };
    audio::decode(file, track, f, |samples| {
        if let Some(s) = store.as_mut() {
            s.push(samples)?;
        }
        for c in samples.chunks_exact(f.channels) {
            for ((v, held), before) in c.iter().zip(&mut held).zip(&mut before) {
                held.push(*v);
                sum += (v - *before).powi(2);
                *before = *v;
                peak = peak.max(v.abs());
            }
            n += 1;
            if n == length {
                energy.push((sum / (n * f.channels) as f32 + 1e-9).ln());
                (sum, n) = (0., 0);
            }
        }
        total += (samples.len() / f.channels) as u64;
        spectra(&mut held);
        Ok(())
    })?;
    held.iter_mut().for_each(|h| h.resize(h.len() + size, 0.));
    spectra(&mut held);

    // Quieter than 60 dB below the loudest beat is silence.
    let mean = |b: &([f64; BANDS + 1], [f64; 13], u32), k: usize| b.0[k] / b.2.max(1) as f64;
    let top = sums.iter().flat_map(|b| (0..BANDS).map(move |k| mean(b, k))).fold(1e-12, f64::max);
    let beats = sums.iter().map(|b| {
        let mut out = Beat { bands: [0.; BANDS], notes: [0.; 12] };
        for (k, band) in out.bands.iter_mut().enumerate() {
            *band = (10. * (mean(b, k) / top).max(1e-6).log10()) as f32;
        }
        let size = b.1[..12].iter().map(|x| x * x).sum::<f64>().sqrt();
        if size / b.2.max(1) as f64 > top * 1e-6 {
            for (n, x) in out.notes.iter_mut().zip(&b.1) {
                *n = (x / size) as f32;
            }
        }
        out
    }).collect();
    Ok(Heard { beats, energy, block: length as f64 / rate, seconds: total as f64 / rate, peak })
}

impl Heard {
    /// How sharply the sound rises at a block.
    fn rise(&self, i: i64) -> f32 {
        const N: i64 = 10;
        let mean = |from: i64| {
            let (a, b) = (from.clamp(0, self.energy.len() as i64), (from + N).clamp(0, self.energy.len() as i64));
            if b > a { self.energy[a as usize..b as usize].iter().sum::<f32>() / (b - a) as f32 } else { -20. }
        };
        mean(i) - mean(i - N)
    }

    /// The attack within `reach` seconds of a beat, when there is a clear one.
    pub fn attack(&self, time: f64, reach: f64) -> Option<f64> {
        let (a, b) = (((time - reach) / self.block) as i64, ((time + reach) / self.block) as i64);
        let (at, rise) = (a..=b).map(|i| (i, self.rise(i))).max_by(|x, y| x.1.total_cmp(&y.1))?;
        (rise > 1.).then_some(at as f64 * self.block)
    }

    /// How much later the pattern of attacks around `to` is than the one around `from`.
    pub fn lag(&self, from: f64, to: f64, around: f64, reach: f64) -> f64 {
        let half = (around / self.block) as i64;
        let curve = |t: f64, extra: i64| {
            let c = (t / self.block).round() as i64;
            (c - half - extra..=c + half + extra).map(|i| self.rise(i).max(0.)).collect::<Vec<f32>>()
        };
        let most = (reach / self.block) as i64;
        let (a, b) = (curve(from, 0), curve(to, most));
        let size = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        let own = size(&a);
        let best = (0..=2 * most as usize).map(|k| {
            let part = &b[k..k + a.len()];
            let match_ = a.iter().zip(part).map(|(x, y)| x * y).sum::<f32>() / own / size(part);
            let lag = (k as i64 - most) as f64 * self.block;
            (match_ - 0.1 * (lag / reach).abs() as f32, lag)
        }).max_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
        if best.0 > 0.4 { best.1 } else { 0. }
    }
}
