//! Where speech, breaths, pauses and syllables are in one recorded line. Works from loudness and spectrum alone.
use crate::{db, dsp::quantile};
use realfft::RealFftPlanner;

/// Seconds between frames.
pub const HOP: f64 = 0.005;
const BANDS: usize = 22;
pub const WIDTH: usize = BANDS * 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Speech,
    Breath,
}

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub start: f64,
    pub end: f64,
    pub sort: Sort,
}

#[derive(Clone, Copy, Debug)]
pub struct Syllable {
    pub onset: f64,
    pub center: f64,
}

pub struct Line {
    /// One row for every second frame, ready to compare between voices.
    pub rows: Vec<[f32; WIDTH]>,
    pub loud: Vec<bool>,
    pub regions: Vec<Region>,
    pub syllables: Vec<Syllable>,
}

pub fn listen(x: &[f32], rate: u32) -> Option<Line> {
    let rate = rate as f64;
    let size = ((rate * 0.02) as usize).next_power_of_two();
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let (mut work, mut out) = (fft.make_input_vec(), fft.make_output_vec());
    let mel = |hz: f64| (1. + hz / 700.).ln();
    let (low, high) = (mel(120.), mel((rate * 0.45).min(7200.)));
    let band = |k: usize| ((mel(k as f64 * rate / size as f64) - low) / (high - low) * BANDS as f64).floor();
    let place: Vec<Option<usize>> = (0..out.len()).map(|k| Some(band(k)).filter(|b| (0.0..BANDS as f64).contains(b)).map(|b| b as usize)).collect();
    let count = (x.len() as f64 / rate / HOP) as usize;
    let mut power = Vec::with_capacity(count);
    let mut core = Vec::with_capacity(count);
    for i in 0..count {
        let from = (i as f64 * HOP * rate) as isize - size as isize / 2;
        for (n, w) in work.iter_mut().enumerate() {
            let s = usize::try_from(from + n as isize).ok().and_then(|p| x.get(p)).copied().unwrap_or(0.);
            *w = s * (0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / size as f32).cos());
        }
        fft.process(&mut work, &mut out).expect("matching sizes");
        let (mut row, mut mid) = ([0f64; BANDS], 0.);
        for (k, (c, p)) in out.iter().zip(&place).enumerate() {
            let e = c.norm_sqr() as f64 / (size * size) as f64;
            if let Some(b) = p {
                row[*b] += e;
            }
            if (250.0..3200.).contains(&(k as f64 * rate / size as f64)) {
                mid += e;
            }
        }
        power.push(row);
        core.push(mid);
    }
    let all: Vec<f64> = power.iter().map(|r| db(r.iter().sum())).collect();
    let top = quantile(&mut all.clone(), 0.95);
    if count < 20 || top < -90. {
        return None;
    }
    let floor = quantile(&mut all.clone(), 0.08).max(top - 70.);
    let limit = (floor + 7.).max(top - 42.).min(top - 8.);
    let loud: Vec<bool> = smooth(&all, 1).iter().map(|l| *l > limit).collect();

    let regions = regions(&loud, &all, &power, top, x, rate);
    let speaking = |t: f64| regions.iter().any(|r| r.sort == Sort::Speech && (r.start..=r.end).contains(&t));

    // Loudness of the voiced range, where vowels stand up as hills.
    let hills = smooth(&core.iter().map(|e| db(*e)).collect::<Vec<_>>(), 4);
    let crest = quantile(&mut hills.clone(), 0.95);
    let base = quantile(&mut hills.clone(), 0.08);
    let mut tops: Vec<usize> = Vec::new();
    let mut dip = 0;
    for i in 1..count.saturating_sub(1) {
        let sooner = tops.last().copied();
        if hills[i] < hills[dip] {
            dip = i;
        }
        if hills[i] < hills[i - 1] || hills[i] <= hills[i + 1] || hills[i] < (crest - 24.).max(base + 6.) || !speaking(i as f64 * HOP) {
            continue;
        }
        match sooner {
            Some(p) if hills[p] - hills[dip] < 2.5 || (i - p) as f64 * HOP < 0.08 => {
                if hills[i] > hills[p] {
                    *tops.last_mut().unwrap() = i;
                    dip = i;
                }
            }
            _ if hills[i] - hills[dip] >= 2.5 => {
                tops.push(i);
                dip = i;
            }
            _ => {}
        }
    }
    let mut syllables: Vec<Syllable> = Vec::new();
    for (n, t) in tops.iter().enumerate() {
        let from = if n == 0 { 0 } else { tops[n - 1] };
        let valley = (from..*t).map(|i| hills[i]).fold(hills[*t], f64::min);
        // Halfway up the hill. Counting at most 20 dB keeps the answer the same in quiet and noisy recordings.
        let line = hills[*t] - (hills[*t] - valley).min(20.) / 2.;
        let up = (from..*t).rev().find(|i| hills[*i] < line).unwrap_or(from);
        let part = ((line - hills[up]) / (hills[up + 1] - hills[up]).max(1e-9)).clamp(0., 1.);
        syllables.push(Syllable { onset: (up as f64 + part) * HOP, center: *t as f64 * HOP });
    }
    if syllables.is_empty() {
        return None;
    }
    Some(Line { rows: rows(&power, &loud), loud, regions, syllables })
}

fn smooth(v: &[f64], reach: usize) -> Vec<f64> {
    (0..v.len())
        .map(|i| {
            let part = &v[i.saturating_sub(reach)..(i + reach + 1).min(v.len())];
            part.iter().sum::<f64>() / part.len() as f64
        })
        .collect()
}

fn regions(loud: &[bool], all: &[f64], power: &[[f64; BANDS]], top: f64, x: &[f32], rate: f64) -> Vec<Region> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (i, _) in loud.iter().enumerate().filter(|(_, l)| **l) {
        match spans.last_mut() {
            // Closures inside words are shorter than this.
            Some(s) if (i - s.1) as f64 * HOP <= 0.07 => s.1 = i,
            _ => spans.push((i, i)),
        }
    }
    spans.retain(|s| s.1 - s.0 >= 4);
    let mut out: Vec<Region> = Vec::new();
    for (n, (a, b)) in spans.iter().enumerate() {
        let long = (b - a) as f64 * HOP;
        let before = if n == 0 { f64::MAX } else { (a - spans[n - 1].1) as f64 * HOP };
        let peak = all[*a..=*b].iter().copied().fold(f64::MIN, f64::max);
        let sum = |bands: std::ops::Range<usize>| power[*a..=*b].iter().map(|r| r[bands.clone()].iter().sum::<f64>()).sum::<f64>();
        // The sound of s and sh sits higher than a breath.
        let hiss = sum(BANDS - 5..BANDS) > sum(4..BANDS - 5);
        let breath = (0.1..1.2).contains(&long) && before > 0.1 && peak < top - 9. && !hiss && voiced(x, rate, *a as f64 * HOP, *b as f64 * HOP) < 0.5;
        let half = HOP / 2.;
        out.push(Region { start: (*a as f64 * HOP - half).max(0.), end: *b as f64 * HOP + half, sort: if breath { Sort::Breath } else { Sort::Speech } });
    }
    out
}

/// How strongly a stretch repeats itself at the pitch of a voice, from 0 to 1.
fn voiced(x: &[f32], rate: f64, start: f64, end: f64) -> f64 {
    let step = ((rate / 8000.) as usize).max(1);
    let slow = rate / step as f64;
    let part = &x[(start * rate) as usize..((end * rate) as usize).min(x.len())];
    let y: Vec<f64> = part.chunks_exact(step).map(|c| c.iter().sum::<f32>() as f64 / step as f64).collect();
    let size = (slow * 0.03) as usize;
    let (short, long) = ((slow / 400.) as usize, (slow / 70.) as usize);
    let mut best = Vec::new();
    for at in (0..y.len().saturating_sub(size + long)).step_by(size / 2) {
        let a = &y[at..at + size];
        let own: f64 = a.iter().map(|v| v * v).sum();
        let top = (short..long).map(|lag| {
            let b = &y[at + lag..at + lag + size];
            let (cross, other) = a.iter().zip(b).fold((0., 0.), |(c, o), (p, q)| (c + p * q, o + q * q));
            cross / (own * other).sqrt().max(1e-12)
        });
        best.push(top.fold(0., f64::max));
    }
    crate::dsp::median(best)
}

/// Log spectrum and its change, evened out so that two voices or microphones can be compared.
fn rows(power: &[[f64; BANDS]], loud: &[bool]) -> Vec<[f32; WIDTH]> {
    let floor: Vec<f64> = (0..BANDS).map(|b| {
        let mut v: Vec<f64> = power.iter().map(|r| r[b]).collect();
        quantile(&mut v, 0.08).max(quantile(&mut v, 0.98) * 1e-5) * 2. + 1e-14
    }).collect();
    let half = power.len() / 2;
    let logs: Vec<[f64; BANDS]> = (0..half).map(|i| std::array::from_fn(|b| db((power[i * 2][b] + power[i * 2 + 1][b]) / 2. + floor[b]))).collect();
    let mut out = vec![[0f32; WIDTH]; half];
    for b in 0..BANDS {
        let (mut sum, mut square, mut n) = (0., 0., 0.);
        for (r, _) in logs.iter().zip(loud.chunks(2)).filter(|(_, l)| l[0]) {
            (sum, square, n) = (sum + r[b], square + r[b] * r[b], n + 1.);
        }
        let mean = sum / f64::max(n, 1.);
        let spread = (square / f64::max(n, 1.) - mean * mean).max(4.).sqrt();
        for i in 0..half {
            let change = logs[(i + 2).min(half - 1)][b] - logs[i.saturating_sub(2)][b];
            out[i][b] = ((logs[i][b] - mean) / spread) as f32;
            out[i][BANDS + b] = (change / spread * 0.7) as f32;
        }
    }
    out
}
