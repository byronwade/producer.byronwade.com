//! Line up cameras with one reference recording, by timecode or by the sound they share.
//!
//! Short pieces of the shorter recording are looked up in the whole of the longer one
//! using loudness changes per band, which survive a different microphone and room. Each
//! consistent set of finds is then tested on the waveform itself with a phase transform,
//! and a straight line through those points gives the offset and the clock error.
use crate::{
    audio::{self, Frames, Info},
    known_settings, local_path,
    render::{self, Kernel},
    round, timecode, track_number, Result,
};
use realfft::{num_complex::Complex32, RealFftPlanner};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, sync::atomic::AtomicUsize, sync::atomic::Ordering::Relaxed};

/// Rate for matching. Plenty for sub-sample timing, and an hour is only 58 MB.
const RATE: usize = 8000;
const HOP: usize = 80;
const FPS: f64 = (RATE / HOP) as f64;
const BANDS: usize = 8;
/// Recorder clocks stay well inside this. More means the file was sped up or slowed down.
const MAX_DRIFT: f64 = 1000e-6;
/// Shortest shared stretch that can be trusted.
const MIN_OVERLAP: f64 = 6.;
/// Windows that must also line up with each other can be weaker than one that speaks alone.
const IN_LINE: f64 = 5.;
const ALONE: f64 = 7.;
const SILENT: f64 = 3e-4; // -70 dBFS

/// Camera time to reference time.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub offset: f64,
    pub rate: f64,
}

impl Line {
    pub fn reference(&self, camera: f64) -> f64 {
        self.offset + self.rate * camera
    }
    pub fn camera(&self, reference: f64) -> f64 {
        (reference - self.offset) / self.rate
    }
}

struct Sound {
    /// Square-root companded, so quiet recordings keep their detail in 16 bits.
    data: Vec<i16>,
    level: f64,
}

impl Sound {
    fn read(info: &Info, track: usize) -> Result<Sound> {
        let (mut data, mut power) = (Vec::new(), 0f64);
        audio::decode(info, track, RATE as u32, 1, |block| {
            for v in block {
                power += (*v as f64).powi(2);
                data.push((v.abs().min(1.).sqrt().copysign(*v) * 32767.) as i16);
            }
            Ok(())
        })?;
        let level = (power / data.len().max(1) as f64).sqrt();
        Ok(Sound { data, level })
    }

    fn at(&self, i: i64) -> f32 {
        let v = usize::try_from(i).ok().and_then(|i| self.data.get(i)).map_or(0., |v| *v as f32 / 32767.);
        v * v.abs()
    }

    fn seconds(&self) -> f64 {
        self.data.len() as f64 / RATE as f64
    }
}

/// Loudness changes per band, 100 a second.
struct Outline {
    bands: Vec<Vec<f32>>,
    /// Running sum of squares over all bands.
    energy: Vec<f64>,
}

impl Outline {
    fn new(sound: &Sound) -> Outline {
        let mut frames = Frames::new(256, HOP);
        let ranges = audio::bands(BANDS, 150., 3500., RATE as f32 / 256.);
        let mut raw = vec![Vec::new(); BANDS];
        let mut block = Vec::with_capacity(RATE);
        for start in (0..sound.data.len()).step_by(RATE) {
            block.clear();
            block.extend((start..(start + RATE).min(sound.data.len())).map(|i| sound.at(i as i64)));
            frames.push(&block, |s| {
                for (r, out) in ranges.iter().zip(&mut raw) {
                    out.push((s[r.clone()].iter().map(|c| c.norm_sqr()).sum::<f32>() + 1e-7).ln());
                }
            });
        }
        let bands: Vec<Vec<f32>> = raw
            .into_iter()
            .map(|x| {
                let mut x: Vec<f32> = x.iter().zip(audio::moving_mean(&x, 50)).map(|(v, m)| v - m).collect();
                let spread = (x.iter().map(|v| (v * v) as f64).sum::<f64>() / x.len().max(1) as f64).sqrt().max(1e-3) as f32;
                x.iter_mut().for_each(|v| *v = (*v / spread).clamp(-3., 3.));
                x
            })
            .collect();
        let mut energy = vec![0f64];
        for i in 0..bands[0].len() {
            energy.push(energy[i] + bands.iter().map(|b| (b[i] * b[i]) as f64).sum::<f64>());
        }
        Outline { bands, energy }
    }

    fn len(&self) -> usize {
        self.bands[0].len()
    }
}

struct Find {
    camera: f64,
    reference: f64,
    score: f64,
}

/// Where pieces of one recording might sit in the other. The count of pieces is capped,
/// so the work grows with length times log length, never with its square.
fn lookup(reference: &Outline, camera: &Outline) -> Vec<Find> {
    let swap = reference.len() < camera.len();
    let (short, long) = if swap { (reference, camera) } else { (camera, reference) };
    let piece = 3000.min(short.len());
    let count = short.len().div_ceil(piece).min(120);
    let mut pieces: Vec<(usize, usize)> = (0..count).map(|i| ((short.len() - piece) * i / (count - 1).max(1), piece)).collect();
    // Recordings that barely overlap do so at an end, where a long piece would be mostly foreign.
    let brief = 800.min(short.len());
    pieces.extend([(0, brief), (short.len() - brief, brief)]);
    let size = (long.len() + 2 * piece).next_power_of_two();
    let mut planner = RealFftPlanner::<f32>::new();
    let (forward, inverse) = (planner.plan_fft_forward(size), planner.plan_fft_inverse(size));
    let transform = |x: &[f32], at: usize| {
        let mut buffer = vec![0f32; size];
        buffer[at..at + x.len()].copy_from_slice(x);
        let mut out = forward.make_output_vec();
        forward.process(&mut buffer, &mut out).expect("matching sizes");
        out
    };
    let targets: Vec<_> = long.bands.iter().map(|b| transform(b, piece)).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        let mut finds = Vec::new();
        while let Some(&(start, length)) = pieces.get(next.fetch_add(1, Relaxed)) {
            let own = short.energy[start + length] - short.energy[start];
            if own < 1. {
                continue;
            }
            let mut sum = vec![Complex32::default(); size / 2 + 1];
            for (band, target) in short.bands.iter().zip(&targets) {
                let probe = transform(&band[start..start + length], 0);
                for ((s, p), t) in sum.iter_mut().zip(probe).zip(target) {
                    *s += t * p.conj();
                }
            }
            sum[0].im = 0.;
            sum[size / 2].im = 0.;
            let mut lags = inverse.make_output_vec();
            inverse.process(&mut sum, &mut lags).expect("matching sizes");
            // Lag n puts the piece at n - piece in the long recording. Up to half may hang over an end.
            let low = piece - length / 2;
            let scores: Vec<f32> = (low..low + long.len())
                .map(|n| {
                    let (a, b) = (n.saturating_sub(piece), (n + length - piece).min(long.len()));
                    let there = (long.energy[b] - long.energy[a]).max(0.3 * own);
                    lags[n] / size as f32 / (there * own).sqrt() as f32
                })
                .collect();
            let mut peaks: Vec<(f32, usize)> = (1..scores.len().saturating_sub(1))
                .filter(|&i| scores[i] > 0.05 && scores[i] >= scores[i - 1] && scores[i] > scores[i + 1])
                .map(|i| (scores[i], i))
                .collect();
            peaks.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
            let mut kept: Vec<usize> = Vec::new();
            for (score, i) in peaks {
                if kept.iter().all(|k| k.abs_diff(i) > 4) {
                    kept.push(i);
                    let (here, there) = (start as f64 / FPS, (i as f64 - (length / 2) as f64) / FPS);
                    let (camera, reference) = if swap { (there, here) } else { (here, there) };
                    // Judge drift from the middle of the piece.
                    let half = length as f64 / FPS / 2.;
                    finds.push(Find { camera: camera + half, reference: reference + half, score: score as f64 });
                    if kept.len() == 6 {
                        break;
                    }
                }
            }
        }
        finds
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().expect("lookup thread")).collect()
    })
}

/// Straight lines that several finds agree on, best first.
fn lines(finds: &[Find], span: f64) -> Vec<Line> {
    const BIN: f64 = 0.02;
    let step = (BIN / span.max(1.)).min(MAX_DRIFT);
    let steps = (MAX_DRIFT / step).ceil() as i64;
    let middle = finds.iter().map(|f| f.camera).sum::<f64>() / finds.len().max(1) as f64;
    let mut found: Vec<(f64, f64, f64)> = Vec::new(); // support, reference time at the middle, rate
    let mut bins = std::collections::HashMap::new();
    for k in -steps..=steps {
        let rate = 1. + k as f64 * step;
        bins.clear();
        for f in finds {
            let bin = ((f.reference - (f.camera - middle) * rate) / BIN).floor() as i64;
            for b in [bin, bin + 1] {
                *bins.entry(b).or_insert(0.) += f.score * f.score;
            }
        }
        // A tiny preference for no drift settles ties.
        found.extend(bins.iter().map(|(b, s)| (s * (1. - 0.01 * (k as f64 / steps as f64).abs()), *b as f64 * BIN, rate)));
        found.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)));
        let mut kept: Vec<(f64, f64, f64)> = Vec::new();
        for f in &found {
            if kept.len() == 10 {
                break;
            }
            if kept.iter().all(|k| (k.1 - f.1).abs() > 0.045) {
                kept.push(*f);
            }
        }
        found = kept;
    }
    found.iter().map(|f| Line { offset: f.1 - middle * f.2, rate: f.2 }).collect()
}

/// The stretch both recordings cover, in camera time.
fn overlap(line: Line, reference: &Sound, camera: &Sound) -> (f64, f64) {
    (line.camera(0.).max(0.), line.camera(reference.seconds()).min(camera.seconds()))
}

#[derive(Clone, Copy)]
struct Point {
    camera: f64,
    /// Reference time minus what the line predicted, in seconds.
    error: f64,
    /// Share of the spectrum in step at the peak, 0 to 1.
    score: f64,
    heard: bool,
    found: bool,
}

struct Prober<'a> {
    reference: &'a Sound,
    camera: &'a Sound,
    planner: RealFftPlanner<f32>,
    kernel: Kernel,
    /// Peak height a window needs, in multiples of what unrelated sound gives.
    demand: f64,
}

impl<'a> Prober<'a> {
    fn new(reference: &'a Sound, camera: &'a Sound, demand: f64) -> Prober<'a> {
        Prober { reference, camera, planner: RealFftPlanner::new(), kernel: Kernel::new(16), demand }
    }

    /// Phase-transform correlation of one window whose centre is at `camera` seconds.
    fn point(&mut self, line: Line, camera: f64, window: f64, search: f64) -> Point {
        let (n, margin) = ((window * RATE as f64) as usize, (search * RATE as f64).ceil() as usize);
        let size = (n + 2 * margin).next_power_of_two();
        let taper = audio::hann(n);
        let from = line.reference(camera - window / 2.);
        let base = (from * RATE as f64).round() as i64;
        let (mut there, mut here) = (vec![0f32; size], vec![0f32; size]);
        let mut weights = [0f32; 16];
        let (mut loud_there, mut loud_here) = (0f32, 0f32);
        for (i, out) in there.iter_mut().enumerate().take(n + 2 * margin) {
            // Fade the longer window in and out over the search margin only.
            let edge = ((i.min(n + 2 * margin - 1 - i) as f32 + 0.5) / margin.max(1) as f32).min(1.);
            *out = self.reference.at(base - margin as i64 + i as i64) * edge;
            loud_there += *out * *out;
        }
        for i in 0..n {
            let at = line.camera((base + i as i64) as f64 / RATE as f64) * RATE as f64;
            let first = self.kernel.at(at, &mut weights);
            let v: f32 = weights.iter().enumerate().map(|(k, w)| w * self.camera.at(first + k as i64)).sum();
            here[i] = v * taper[i];
            loud_here += v * v;
        }
        let quiet = (SILENT * SILENT) as f32 / 10. * n as f32;
        let mut point = Point { camera, error: 0., score: 0., heard: loud_there > quiet && loud_here > quiet, found: false };
        if !point.heard {
            return point;
        }
        let forward = self.planner.plan_fft_forward(size);
        let inverse = self.planner.plan_fft_inverse(size);
        let (mut a, mut b) = (forward.make_output_vec(), forward.make_output_vec());
        forward.process(&mut there, &mut a).expect("matching sizes");
        forward.process(&mut here, &mut b).expect("matching sizes");
        let bin = RATE as f64 / size as f64;
        let used = (120. / bin) as usize..(3600. / bin) as usize;
        for (i, (a, b)) in a.iter_mut().zip(&b).enumerate() {
            let cross = *a * b.conj();
            let size = cross.norm();
            *a = if used.contains(&i) && size > 1e-20 { cross / size } else { Complex32::default() };
        }
        let mut lags = inverse.make_output_vec();
        inverse.process(&mut a, &mut lags).expect("matching sizes");
        let peak = (1..2 * margin).max_by(|a, b| lags[*a].total_cmp(&lags[*b])).unwrap_or(1);
        let (l, c, r) = (lags[peak - 1] as f64, lags[peak] as f64, lags[peak + 1] as f64);
        let bend = l - 2. * c + r;
        let nudge = if bend < 0. { (0.5 * (l - r) / bend).clamp(-0.5, 0.5) } else { 0. };
        point.score = (c / (2. * used.len() as f64)).max(0.);
        point.error = (peak as f64 + nudge - margin as f64) / RATE as f64;
        // Unrelated sound gives random phases, so its usual height is known.
        let chance = (1. / (2. * window * 3480. * 0.5)).sqrt();
        point.found = point.score > self.demand * chance;
        point
    }

    fn sweep(&mut self, line: Line, (from, to): (f64, f64), window: f64, search: f64, count: usize) -> Vec<Point> {
        let (a, b) = (from + window / 2., to - window / 2.);
        (0..count).map(|i| self.point(line, a + (b - a) * i as f64 / (count - 1) as f64, window, search)).collect()
    }
}

struct Fit {
    line: Line,
    /// Standard error of the rate.
    spread: f64,
    used: usize,
}

/// The line most points agree with, then least squares through those points.
fn fit(line: Line, points: &[Point], tolerance: f64) -> Option<Fit> {
    let good: Vec<&Point> = points.iter().filter(|p| p.found).collect();
    let mut best: (f64, f64, f64) = (0., 0., 0.); // support, error at zero, slope
    for (i, a) in good.iter().enumerate() {
        for b in &good[i + 1..] {
            let slope = (b.error - a.error) / (b.camera - a.camera);
            if (line.rate + slope - 1.).abs() > MAX_DRIFT * 1.2 {
                continue;
            }
            let zero = a.error - slope * a.camera;
            let support = good.iter().filter(|p| (p.error - zero - slope * p.camera).abs() < tolerance).map(|p| p.score).sum();
            if support > best.0 {
                best = (support, zero, slope);
            }
        }
    }
    let near: Vec<&&Point> = good.iter().filter(|p| (p.error - best.1 - best.2 * p.camera).abs() < tolerance).collect();
    if near.len() < 3 {
        return None;
    }
    let n = near.len() as f64;
    let (x, y) = (near.iter().map(|p| p.camera).sum::<f64>() / n, near.iter().map(|p| p.error).sum::<f64>() / n);
    let xx: f64 = near.iter().map(|p| (p.camera - x).powi(2)).sum();
    let slope = near.iter().map(|p| (p.camera - x) * (p.error - y)).sum::<f64>() / xx;
    let left: f64 = near.iter().map(|p| (p.error - y - slope * (p.camera - x)).powi(2)).sum();
    Some(Fit {
        line: Line { offset: line.offset + y - slope * x, rate: line.rate + slope },
        spread: (left / (n - 2.) / xx).sqrt(),
        used: near.len(),
    })
}

struct Match {
    line: Line,
    /// How well the best other position did against this one, 0 to 1.
    rival: f64,
    /// The timecode settled which of several equal positions is right.
    settled: bool,
    /// Other parts of the camera file fit these lines instead: it stopped or lost sound.
    jumps: Vec<Line>,
}

/// One tested position: its score, and which windows heard the match.
struct Tested {
    score: f64,
    line: Line,
    /// The stretch of camera time tested.
    span: (f64, f64),
    /// Camera time of each window, and how well it matched, 0 if it did not.
    windows: Vec<(f64, f64)>,
}

impl Tested {
    /// How much of this match falls on camera sound that the other position also explains.
    fn shared(&self, other: &Tested) -> f64 {
        let mine = self.matched();
        mine.iter().filter(|t| other.explains(**t)).count() as f64 / mine.len().max(1) as f64
    }

    fn matched(&self) -> Vec<f64> {
        self.windows.iter().filter(|w| w.1 > 0.).map(|w| w.0).collect()
    }

    fn explains(&self, t: f64) -> bool {
        self.windows.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).is_some_and(|w| w.1 > 0.)
    }

    /// All the matching sound at this position, not its average: a few seconds that fit
    /// well must not beat a whole take.
    fn evidence(&self) -> f64 {
        self.score * (self.span.1 - self.span.0)
    }

    /// Average match over the camera sound that both positions cover, for each of them.
    fn together(&self, other: &Tested) -> (f64, f64) {
        let common = (self.span.0.max(other.span.0), self.span.1.min(other.span.1));
        let mean = |t: &Tested| {
            let inside: Vec<f64> = t.windows.iter().filter(|w| w.0 >= common.0 && w.0 <= common.1).map(|w| w.1).collect();
            inside.iter().sum::<f64>() / inside.len().max(1) as f64
        };
        (mean(self), mean(other))
    }

    /// Whether this fits a part of the camera that `main` had the chance to match and did not.
    fn is_another_part(&self, main: &Tested) -> bool {
        let inside: Vec<f64> = self.matched().into_iter().filter(|t| *t >= main.span.0 && *t <= main.span.1).collect();
        inside.len() >= 4 && inside.iter().filter(|t| main.explains(**t)).count() * 10 < inside.len() * 3
    }
}

enum Search {
    Found(Match),
    Nothing,
    Repeats,
}

/// Check rough positions on the waveform itself and keep the ones that hold.
fn test_lines(reference: &Sound, camera: &Sound, lines: &[Line], window: Option<f64>, count: usize) -> Vec<Tested> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut prober = Prober::new(reference, camera, IN_LINE);
        let mut fits = Vec::new();
        while let Some(&line) = lines.get(next.fetch_add(1, Relaxed)) {
            let span = overlap(line, reference, camera);
            let length = span.1 - span.0;
            if length < MIN_OVERLAP {
                continue;
            }
            // The rate is still rough, so keep windows short enough that it cannot blur them.
            let window = window.unwrap_or(length / 80.).clamp(0.5, 4.).min(length / 4.);
            let points = prober.sweep(line, span, window, 0.08, count);
            let Some(fit) = fit(line, &points, 0.003) else { continue };
            let heard = points.iter().filter(|p| p.heard).count();
            if fit.used < 4 || fit.used * 5 < heard {
                continue;
            }
            let on_line = |p: &Point| p.found && (line.reference(p.camera) + p.error - fit.line.reference(p.camera)).abs() < 0.003;
            let score = points.iter().filter(|p| on_line(p)).map(|p| p.score).sum::<f64>() / heard as f64;
            fits.push(Tested { score, line: fit.line, span,
                windows: points.iter().map(|p| (p.camera, if on_line(p) { p.score } else { 0. })).collect() });
        }
        fits
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().expect("matching thread")).collect()
    })
}

fn search(sounds: (&Sound, &Sound), reference: &Outline, camera: &Outline, stamp: Option<f64>) -> Search {
    let finds = lookup(reference, camera);
    let shorter = reference.len().min(camera.len()) as f64 / FPS;
    let mut tries = if finds.is_empty() { Vec::new() } else { lines(&finds, shorter) };
    tries.extend(stamp.map(|offset| Line { offset, rate: 1. }));
    let mut fits = test_lines(sounds.0, sounds.1, &tries, None, 40);
    if fits.is_empty() {
        // Heavy noise needs longer windows, and those need a closer guess at the clock error.
        let rates: Vec<f64> = (-3..=3).map(|n| 1. + n as f64 * 100e-6).collect();
        let turned: Vec<Line> = tries
            .iter()
            .flat_map(|line| {
                let span = overlap(*line, sounds.0, sounds.1);
                let middle = (span.0 + span.1) / 2.;
                rates.iter().map(move |rate| Line { offset: line.reference(middle) - rate * middle, rate: *rate })
            })
            .collect();
        fits = test_lines(sounds.0, sounds.1, &turned, Some(4.), 24);
    }
    fits.sort_by(|a, b| b.evidence().total_cmp(&a.evidence()));
    let Some(mut top) = fits.first() else { return Search::Nothing };
    // A shorter overlap wins only if it explains the sound both cover clearly better. When it is
    // far shorter, a loop without speech can do that by chance, so neither position is safe.
    let mut unsure = false;
    for f in &fits[1..] {
        let (now, then) = top.together(f);
        if now < 0.75 * then {
            if f.span.1 - f.span.0 < 0.5 * (top.span.1 - top.span.0) {
                unsure = true;
            } else {
                top = f;
            }
        }
    }
    let apart = |a: Line, b: Line| {
        let span = overlap(a, sounds.0, sounds.1);
        let middle = (span.0 + span.1) / 2.;
        b.reference(middle) - a.reference(middle)
    };
    // Two positions for the same sound mean it repeats. Two positions for different
    // stretches mean the camera jumped between them.
    let others: Vec<(&Tested, f64)> =
        fits.iter().filter(|f| apart(top.line, f.line).abs() > 0.01).map(|f| (f, f.shared(top))).collect();
    let rival = others
        .iter()
        .map(|(f, shared)| {
            let (here, there) = top.together(f);
            there / here.max(1e-9) * shared
        })
        .fold(0., f64::max);
    let jumps = others.iter().filter(|(f, _)| f.is_another_part(top)).map(|(f, _)| f.line).collect();
    if rival < 0.75 && !unsure {
        return Search::Found(Match { line: top.line, rival, settled: false, jumps });
    }
    // Several positions fit equally well. Only a timecode can say which one is real.
    let near = stamp.and_then(|offset| {
        let mut near = fits.iter().filter(|f| f.score > 0.75 * top.score && apart(f.line, Line { offset, rate: 1. }).abs() < 0.1);
        // The same position can turn up twice, from the sound and from the timecode itself.
        near.next().filter(|first| near.all(|f| apart(first.line, f.line).abs() < 0.01))
    });
    match near {
        Some(f) => Search::Found(Match { line: f.line, rival, settled: true, jumps: Vec::new() }),
        None => Search::Repeats,
    }
}

fn clock(t: f64) -> String {
    format!("{}:{:04.1}", (t / 60.) as u64, t % 60.)
}

fn milliseconds(seconds: f64) -> f64 {
    round(seconds * 1000.)
}

struct Measured {
    line: Line,
    span: (f64, f64),
    /// More than one when the camera stopped or lost sound: camera times, and the line for that part.
    parts: Vec<(f64, f64, Line)>,
    report: Value,
    warnings: Vec<String>,
}

/// Windows a match or a part of one needs. A repeated word or drum hit reaches fewer.
const ENOUGH: usize = 8;
/// Off by more than this is a break in the recording, not a clock that wanders.
const BREAK: f64 = 0.008;

/// Which stretch of the camera follows which line, in order, with the breaks found by halving.
fn parts(prober: &mut Prober, line: Line, jumps: &[Line], points: &[Point]) -> Vec<(f64, f64, Line)> {
    let mut lines = vec![line];
    // A small slip stays inside the search range of the windows already measured.
    let mut off: Vec<&Point> = points.iter().filter(|p| p.found && p.error.abs() > BREAK).collect();
    while let Some(middle) = off.iter().max_by_key(|a| off.iter().filter(|b| (a.error - b.error).abs() < 0.002).count()) {
        let slip = middle.error;
        if off.iter().filter(|p| (p.error - slip).abs() < 0.002).count() < ENOUGH {
            break;
        }
        lines.push(Line { offset: line.offset + slip, rate: line.rate });
        off.retain(|p| (p.error - slip).abs() >= 0.002);
    }
    lines.extend(jumps);
    let mut kept: Vec<(f64, f64, Line)> = Vec::new(); // where the line surely holds
    for line in lines {
        let covered = overlap(line, prober.reference, prober.camera);
        let window = 2f64.min((covered.1 - covered.0) / 8.);
        let held: Vec<f64> =
            prober.sweep(line, covered, window, 0.004, 42).iter().filter(|p| p.found && p.error.abs() < 0.002).map(|p| p.camera).collect();
        if held.len() < 4 {
            if kept.is_empty() {
                break; // the main line itself
            }
            continue;
        }
        let (a, b) = (held[held.len() / 10], held[held.len() - 1 - held.len() / 10]);
        if kept.iter().all(|k| b < k.0 || a > k.1) {
            kept.push((a, b, line));
        }
    }
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 1..kept.len() {
        let (mut low, mut high) = (kept[i - 1].1, kept[i].0);
        while high - low > 0.1 {
            let middle = (low + high) / 2.;
            let fits = |prober: &mut Prober, line| prober.point(line, middle, 1., 0.004).score;
            if fits(prober, kept[i - 1].2) > fits(prober, kept[i].2) {
                low = middle;
            } else {
                high = middle;
            }
        }
        (kept[i - 1].1, kept[i].0) = ((low + high) / 2., (low + high) / 2.);
    }
    if let Some(first) = kept.first_mut() {
        first.0 = overlap(first.2, prober.reference, prober.camera).0;
    }
    if kept.len() < 2 {
        let (from, to) = overlap(line, prober.reference, prober.camera);
        return vec![(from, to, line)];
    }
    if let Some(last) = kept.last_mut() {
        last.1 = overlap(last.2, prober.reference, prober.camera).1;
    }
    kept
}

/// Refine the line, then measure what is left at both ends with windows the fit never saw.
fn measure(prober: &mut Prober, found: &Match) -> Result<Measured> {
    const WEAK: &str = "The match was too weak to measure at both ends.";
    let mut line = found.line;
    let mut spread = 0.;
    for window in [2f64, 4., 4.] {
        let span = overlap(line, prober.reference, prober.camera);
        let window = window.min((span.1 - span.0) / 8.);
        // Leave the two ends out.
        let inner = (span.0 + window, span.1 - window);
        let points = prober.sweep(line, inner, window, 0.02, 40);
        let fit = fit(line, &points, 0.002).ok_or(WEAK)?;
        (line, spread) = (fit.line, fit.spread);
    }
    let span = overlap(line, prober.reference, prober.camera);
    let window = 4f64.min((span.1 - span.0) / 8.);
    // Every window here is measured against the finished line. The first and last are the ends.
    prober.demand = ALONE;
    let points = prober.sweep(line, span, window, 0.05, 42);
    let heard = points.iter().filter(|p| p.heard).count();
    let good: Vec<&Point> = points.iter().filter(|p| p.found).collect();
    let (first, last) = (good.first().ok_or(WEAK)?, good.last().ok_or(WEAK)?);
    let steady = good.iter().filter(|p| p.error.abs() < 0.002).count();
    let mut worst = good.iter().map(|p| p.error.abs()).fold(0., f64::max);
    let parts = if worst > BREAK || !found.jumps.is_empty() {
        parts(prober, line, &found.jumps, &points)
    } else {
        vec![(span.0, span.1, line)]
    };
    // Chance can line up one word or a few drum hits. A shared recording is heard in many windows,
    // in separate places, and few windows clearly say something else.
    let holds = |p: &Point| parts.iter().any(|l| (line.reference(p.camera) + p.error - l.2.reference(p.camera)).abs() < 0.002);
    let agree: Vec<&&Point> = good.iter().filter(|p| holds(p)).collect();
    let mut places = 0;
    let mut until = f64::MIN;
    for p in &agree {
        if p.camera >= until {
            places += 1;
            until = p.camera + window;
        }
    }
    if agree.len() < ENOUGH || places < 3 || agree.len() * 2 < good.len() {
        return Err("Only a little of the sound matches, which can happen by chance, so this camera was not placed.".into());
    }
    let mut warnings = Vec::new();
    // Each end is measured where the recording ends, even if the match does not reach it.
    let edge = ((span.1 - span.0) * 0.1).max(window * 1.5);
    let (mut start, mut end) = (Some(first.error), Some(last.error));
    let mut at = (first.camera, last.camera);
    if first.camera > span.0 + edge {
        (start, at.0) = (None, points[0].camera);
    }
    if last.camera < span.1 - edge {
        (end, at.1) = (None, points[points.len() - 1].camera);
    }
    if parts.len() > 1 {
        let slip = |l: Line, t: f64| Some(l.reference(t) - line.reference(t));
        at = (points[0].camera, points[points.len() - 1].camera);
        (start, end) = (slip(parts[0].2, at.0), slip(parts[parts.len() - 1].2, at.1));
        for pair in parts.windows(2) {
            let (t, lost) = (pair[1].0, pair[1].2.reference(pair[1].0) - pair[0].2.reference(pair[1].0));
            worst = worst.max(lost.abs());
            warnings.push(format!(
                "This camera stopped or lost sound at about {}, and {:.3} seconds are missing there. Split it at that point and sync each part.",
                clock(t),
                lost.abs()
            ));
        }
        worst = parts.iter().filter_map(|p| slip(p.2, p.0)).fold(worst, |w, s| w.max(s.abs()));
    } else if steady < good.len() {
        warnings.push(format!(
            "One clock correction does not fit the whole recording. It is up to {:.1} ms off in places.",
            worst * 1000.
        ));
    }
    if parts.len() == 1 && (first.camera > span.0 + edge || last.camera < span.1 - edge) {
        warnings.push(format!(
            "The sound only matches from {} to {} in the camera file. It may have paused or lost sound outside that.",
            clock(first.camera),
            clock(last.camera)
        ));
    }
    if (line.rate - 1.).abs() > 300e-6 {
        warnings.push("The clock error is unusually large. Check that neither file was sped up or slowed down.".into());
    }
    let share = steady as f64 / heard.max(1) as f64;
    // Coverage, how clearly this position beats any other, and enough evidence to be sure.
    let confidence = share.sqrt() * (1. - found.rival.powi(4)).sqrt() * (steady as f64 / 12.).min(1.);
    let end_report = |t: f64, error: Option<f64>| json!({"camera_seconds": round(t), "ms": error.map(milliseconds)});
    let report = json!({
        "offset_seconds": (line.offset * 1e6).round() / 1e6,
        "drift_ppm": round((1. / line.rate - 1.) * 1e6),
        "drift_uncertainty_ppm": round(spread * 1e6),
        "speed": (1e9 / line.rate).round() / 1e9,
        "confidence": round(if found.settled { confidence.max(0.5) } else { confidence }),
        "residual": {"start": end_report(at.0, start), "end": end_report(at.1, end), "worst_ms": milliseconds(worst)},
        "overlap": {"camera_start": round(span.0), "camera_end": round(span.1), "seconds": round(span.1 - span.0),
            "matched_from": round(first.camera), "matched_to": round(last.camera)},
        "parts": parts.iter().map(|(from, to, l)| json!({"camera_start": round(*from), "camera_end": round(*to),
            "offset_seconds": (l.offset * 1e6).round() / 1e6, "speed": (1e9 / l.rate).round() / 1e9})).collect::<Vec<_>>(),
        "windows": {"tested": points.len(), "with_sound": heard, "matched": good.len(), "steady": steady},
    });
    Ok(Measured { line, span, parts, report, warnings })
}

/// Measure the finished file itself, not the numbers that made it.
fn check_copy(file: &Path, reference: &Sound, line: Line, span: (f64, f64)) -> Result<Value> {
    let copy = Sound::read(&Info::read(file)?, 0)?;
    let mut prober = Prober::new(reference, &copy, ALONE);
    let span = (line.reference(span.0), line.reference(span.1));
    let points = prober.sweep(Line { offset: 0., rate: 1. }, span, 4f64.min((span.1 - span.0) / 8.), 0.05, 42);
    let good: Vec<&Point> = points.iter().filter(|p| p.found).collect();
    let (Some(first), Some(last)) = (good.first(), good.last()) else {
        return Err("The aligned copy does not match the reference".into());
    };
    let end = |p: &Point| json!({"reference_seconds": round(p.camera), "ms": milliseconds(p.error)});
    let worst = good.iter().map(|p| p.error.abs()).fold(0., f64::max);
    Ok(json!({"file": file, "seconds": round(copy.seconds()), "start": end(first), "end": end(last), "worst_ms": milliseconds(worst)}))
}

struct Recording {
    info: Info,
    track: usize,
    sound: Option<Sound>,
}

/// One file with the audio track to listen to.
struct Pick {
    file: PathBuf,
    track: usize,
}

impl Pick {
    /// Either a path, or {"file": path, "audio_track": number} when this file needs its own track.
    fn read(value: &Value, track: usize) -> Result<Pick> {
        let Some(own) = value.as_object() else { return Ok(Pick { file: local_path(value)?, track }) };
        known_settings(value, &["file", "audio_track"])?;
        let track = if own.get("audio_track").is_some_and(|t| !t.is_null()) { track_number(value)? } else { track };
        Ok(Pick { file: local_path(&value["file"])?, track })
    }
}

impl Recording {
    fn read(pick: &Pick, listen: bool, who: &str) -> Result<Recording> {
        if !pick.file.is_file() {
            return Err(format!("{who} file is missing: {}", pick.file.display()));
        }
        let (info, track) = (Info::read(&pick.file)?, pick.track);
        // A picture without sound can still be placed by timecode. A wrong track number is a mistake.
        if info.audio(0).is_some() {
            info.need_audio(track, who)?;
        }
        let sound = match info.audio(track) {
            Some(_) if listen => Some(Sound::read(&info, track)?).filter(|s| s.level > SILENT),
            _ => None,
        };
        Ok(Recording { info, track, sound })
    }

    fn length(&self) -> f64 {
        let stated = self.info.format["duration"].as_str().and_then(|d| d.parse().ok());
        stated.or(self.sound.as_ref().map(Sound::seconds)).unwrap_or(0.)
    }
}

struct Settings<'a> {
    output: &'a Path,
    method: &'a str,
    render: bool,
}

/// Writes the copy. A failure here is a warning, because the match itself still stands.
fn copy(set: &Settings, n: usize, camera: &Recording, line: Line, seconds: f64) -> Result<PathBuf> {
    let target = set.output.join(copy_name(n));
    let channels = camera.info.audio(camera.track).and_then(|s| s["channels"].as_u64()).unwrap_or(1).clamp(1, 8);
    render::aligned(&camera.info, camera.track, channels as usize, line, seconds, &target)
        .map_err(|e| format!("The aligned copy could not be written. {e}"))?;
    Ok(target)
}

fn copy_name(n: usize) -> String {
    format!("aligned-{}.wav", n + 1)
}

type Refusal = String;

fn align(set: &Settings, n: usize, pick: &Pick, reference: &Recording, outline: Option<&Outline>) -> std::result::Result<Value, Refusal> {
    let file = &pick.file;
    let camera = Recording::read(pick, set.method != "timecode", "This camera")?;
    let stamps = (timecode::read(&reference.info), timecode::read(&camera.info));
    let stamp = match &stamps {
        (Some(a), Some(b)) => Some((timecode::offset(a, b), a.step + b.step)),
        _ => None,
    };
    let clocks_apart = stamp.is_some_and(|(o, _)| o >= reference.length() || o + camera.length() <= 0.);
    let by_clock = |reason: &str| -> std::result::Result<Value, Refusal> {
        let (offset, step) = stamp.ok_or("Both files need embedded timecode for this. Use sound matching instead.")?;
        if clocks_apart {
            return Err("The timecodes say these recordings do not overlap.".into());
        }
        Ok(json!({"method": "timecode", "offset_seconds": (offset * 1e6).round() / 1e6, "drift_ppm": null, "speed": 1.,
            "confidence": null, "residual": null, "accuracy_ms": milliseconds(step), "warnings": [reason]}))
    };
    let mut result = if set.method == "timecode" {
        by_clock("Placed by timecode only. The sound was not compared, so clock drift is unknown.")?
    } else {
        let (Some(a), Some(b), Some(outline)) = (&reference.sound, &camera.sound, outline) else {
            let who = if reference.sound.is_none() { "The reference" } else { "This camera" };
            if set.method == "auto" && stamp.is_some() {
                let mut v = by_clock(&format!("{who} has no usable sound, so this timecode position could not be checked."))?;
                v["file"] = json!(file);
                v["synced"] = json!(true);
                return Ok(v);
            }
            return Err(format!("{who} has no sound, or it is silent, so there is nothing to match."));
        };
        if a.seconds().min(b.seconds()) < MIN_OVERLAP {
            return Err(format!("At least {MIN_OVERLAP} seconds of shared sound are needed."));
        }
        let mut prober = Prober::new(a, b, IN_LINE);
        let hint = stamp.filter(|_| set.method == "auto").map(|s| s.0);
        let found = match search((a, b), outline, &Outline::new(b), hint) {
            Search::Found(m) => m,
            Search::Repeats => return Err(
                "The shared sound repeats itself, so several positions fit equally well. Use timecode, or a take with speech or a clap.".into()),
            Search::Nothing if clocks_apart => return Err(
                "No matching sound was found, and the timecodes say these recordings do not overlap.".into()),
            Search::Nothing => return Err(format!(
                "No matching sound was found. The recordings may not overlap by {MIN_OVERLAP} seconds, or they are from different moments.")),
        };
        let mut m = measure(&mut prober, &found)?;
        m.report["method"] = json!("waveform");
        if let Some((offset, step)) = stamp {
            let difference = m.line.reference(m.span.0) - m.span.0 - offset;
            let agrees = difference.abs() <= (2. * step).max(0.1);
            m.report["timecode"] = json!({"offset_seconds": round(offset), "difference_ms": milliseconds(difference), "agrees": agrees});
            if agrees && set.method == "auto" {
                m.report["method"] = json!("timecode and waveform");
            } else if !agrees {
                m.warnings.push(format!("The timecode disagrees with the sound by {:.2} seconds. The sound was used.", difference.abs()));
            }
        }
        if set.render {
            let done = if m.parts.len() > 1 {
                Err("No aligned copy was made, because one copy cannot hold parts with different positions.".into())
            } else {
                copy(set, n, &camera, m.line, a.seconds()).and_then(|target| check_copy(&target, a, m.line, m.span))
            };
            m.report["aligned"] = done.unwrap_or_else(|reason: String| {
                m.warnings.push(reason);
                Value::Null
            });
        }
        m.report["warnings"] = json!(m.warnings);
        m.report
    };
    if set.render && set.method == "timecode" && camera.info.audio(camera.track).is_some() {
        let line = Line { offset: result["offset_seconds"].as_f64().unwrap_or(0.), rate: 1. };
        match copy(set, n, &camera, line, reference.length()) {
            Ok(target) => result["aligned"] = json!({"file": target, "seconds": round(reference.length())}),
            Err(reason) => result["warnings"].as_array_mut().expect("made above").push(json!(reason)),
        }
    }
    result["file"] = json!(file);
    result["synced"] = json!(true);
    Ok(result)
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    known_settings(config, &["reference", "cameras", "method", "render", "audio_track"])?;
    let track = track_number(config)?;
    let pick = Pick::read(&config["reference"], track)?;
    let cameras = config["cameras"].as_array().filter(|c| !c.is_empty()).ok_or("Select at least one camera file")?;
    let cameras = cameras.iter().map(|c| Pick::read(c, track)).collect::<Result<Vec<_>>>()?;
    let method = config.get("method").map_or(Some("auto"), Value::as_str).unwrap_or("");
    if !["auto", "timecode", "waveform"].contains(&method) {
        return Err("method must be auto, timecode or waveform".into());
    }
    let render = match config.get("render") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or("render must be true or false")?,
    };
    let set = Settings { output, method, render };
    if let Some(old) = (0..cameras.len()).map(copy_name).find(|name| render && output.join(name).exists()) {
        return Err(format!("This job folder already holds {old}, perhaps from a job that was stopped. It was left alone. Use a new folder."));
    }
    let reference = Recording::read(&pick, method != "timecode", "The reference")?;
    let outline = reference.sound.as_ref().map(Outline::new);
    let results: Vec<Value> = cameras
        .iter()
        .enumerate()
        .map(|(n, camera)| {
            align(&set, n, camera, &reference, outline.as_ref())
                .unwrap_or_else(|reason| json!({"file": camera.file, "synced": false, "reason": reason}))
        })
        .collect();
    let synced = results.iter().filter(|r| r["synced"] == true).count();
    Ok(json!({"preset": "sync", "reference": pick.file, "cameras": results, "synced": synced, "refused": cameras.len() - synced,
        "original_preserved": true, "review_required": true}))
}
