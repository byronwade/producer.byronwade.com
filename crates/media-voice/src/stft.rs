//! Overlapping spectra in and out. Unchanged spectra give back the same sound.
use realfft::{num_complex::Complex32, ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub const OVERLAP: usize = 4;

#[derive(Clone, Copy)]
pub struct Shape {
    pub hop: usize,
    pub size: usize,
    pub bins: usize,
    pub rate: u32,
}

impl Shape {
    /// 32 ms windows every 8 ms.
    pub fn new(rate: u32) -> Shape {
        let hop = (rate as f64 * 0.008 / 4.).round().max(4.) as usize * 4;
        Shape { hop, size: hop * OVERLAP, bins: hop * OVERLAP / 2 + 1, rate }
    }

    pub fn bin(&self, hz: f64) -> usize {
        ((hz * self.size as f64 / self.rate as f64).round() as usize).min(self.bins - 1)
    }

    pub fn frames(&self, seconds: f64) -> f64 {
        seconds * self.rate as f64 / self.hop as f64
    }

    /// Mean square of the sound behind a summed power spectrum.
    pub fn level(&self, power: f64) -> f64 {
        10. * (power * 4. / (self.size * self.size) as f64 + 1e-20).log10()
    }
}

fn window(size: usize) -> Vec<f32> {
    (0..size).map(|i| (std::f64::consts::PI * (i as f64 + 0.5) / size as f64).sin() as f32).collect()
}

pub struct Analysis {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    hop: usize,
    held: Vec<f32>,
    work: Vec<f32>,
    spectrum: Vec<Complex32>,
}

impl Analysis {
    pub fn new(shape: Shape) -> Analysis {
        let fft = RealFftPlanner::new().plan_fft_forward(shape.size);
        let spectrum = fft.make_output_vec();
        Analysis { fft, window: window(shape.size), hop: shape.hop, held: vec![0.; shape.size - shape.hop], work: vec![0.; shape.size], spectrum }
    }

    pub fn push(&mut self, samples: impl Iterator<Item = f32>, mut each: impl FnMut(&[Complex32])) {
        self.held.extend(samples);
        let mut at = 0;
        while at + self.window.len() <= self.held.len() {
            for ((w, s), h) in self.work.iter_mut().zip(&self.held[at..]).zip(&self.window) {
                *w = s * h;
            }
            self.fft.process(&mut self.work, &mut self.spectrum).expect("matching sizes");
            each(&self.spectrum);
            at += self.hop;
        }
        self.held.drain(..at);
    }
}

pub struct Synthesis {
    fft: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    hop: usize,
    sum: Vec<f32>,
    work: Vec<f32>,
    skip: usize,
}

impl Synthesis {
    pub fn new(shape: Shape) -> Synthesis {
        // Four overlapped squared-sine windows add up to two.
        let scale = 1. / (2 * shape.size) as f32;
        Synthesis {
            fft: RealFftPlanner::new().plan_fft_inverse(shape.size),
            window: window(shape.size).iter().map(|w| w * scale).collect(),
            hop: shape.hop,
            sum: vec![0.; shape.size],
            work: vec![0.; shape.size],
            skip: OVERLAP - 1,
        }
    }

    pub fn push(&mut self, spectrum: &mut [Complex32], out: &mut Vec<f32>) {
        spectrum[0].im = 0.;
        spectrum[spectrum.len() - 1].im = 0.;
        self.fft.process(spectrum, &mut self.work).expect("matching sizes");
        for ((s, w), h) in self.sum.iter_mut().zip(&self.work).zip(&self.window) {
            *s += w * h;
        }
        if self.skip > 0 {
            self.skip -= 1;
        } else {
            out.extend_from_slice(&self.sum[..self.hop]);
        }
        self.sum.copy_within(self.hop.., 0);
        let keep = self.sum.len() - self.hop;
        self.sum[keep..].fill(0.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_spectra_give_the_same_sound() {
        for rate in [8000, 44100, 48000, 96000] {
            let shape = Shape::new(rate);
            let x: Vec<f32> = (0..rate as usize).map(|i| ((i * i) as f32 * 1e-3).sin() * 0.7).collect();
            let (mut a, mut s, mut y) = (Analysis::new(shape), Synthesis::new(shape), Vec::new());
            let padded = x.iter().copied().chain(std::iter::repeat_n(0., shape.size));
            a.push(padded, |f| s.push(&mut f.to_vec(), &mut y));
            let worst = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
            assert!(y.len() >= x.len() && worst < 2e-6, "{rate}: {worst}");
        }
    }
}
