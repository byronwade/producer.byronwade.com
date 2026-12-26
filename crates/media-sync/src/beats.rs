//! Beats and tempo from the onsets in music.
//!
//! One pass over the sound gives an onset curve, 100 values a second. A dynamic programme
//! then picks the chain of beats that explains the most onset energy: each beat costs a
//! little, the spacing may drift freely, and a sudden new tempo costs about as much as a
//! few beats. Stretches where no steady chain stands out are left without beats.
use crate::{audio, audio::Frames, known_settings, media_file, number, round, track_number, Result};
use serde_json::{json, Value};
use std::path::Path;

const RATE: usize = 16000;
const HOP: usize = 160;
const FPS: f64 = (RATE / HOP) as f64;
const WINDOW: usize = 512;
const BANDS: usize = 20;
/// Bands below about 150 Hz, where kick and bass live.
const LOW: usize = 5;
/// Bands below about 1.5 kHz: everything but hats and hiss.
const BODY: usize = 14;
/// Envelope blocks for placing a beat to the millisecond.
const FINE: usize = 16;

struct Onsets {
    /// Onset strength, about 0 to 1.2.
    curve: Vec<f32>,
    /// The same without hats and hiss, in plain loudness.
    body: Vec<f32>,
    /// Band loudness per frame in log units, for comparing beats with each other.
    loudness: Vec<[f32; BANDS]>,
    /// Loudness every millisecond, in log units.
    fine: Vec<f32>,
    seconds: f64,
    level: f64,
}

fn listen(info: &audio::Info, track: usize) -> Result<Onsets> {
    let ranges = audio::bands(BANDS, 40., 7600., RATE as f32 / WINDOW as f32);
    let mut frames = Frames::new(WINDOW, HOP);
    let (mut loudness, mut fine) = (Vec::<[f32; BANDS]>::new(), Vec::new());
    let (mut power, mut count, mut sum, mut last) = (0f64, 0usize, 0f32, 0f32);
    audio::decode(info, track, RATE as u32, 1, |block| {
        for v in block {
            power += (*v as f64).powi(2);
            // The first difference favours the click of an onset over its boom.
            sum += (v - last).powi(2) + 0.02 * v * v;
            last = *v;
            count += 1;
            if count.is_multiple_of(FINE) {
                fine.push((sum / FINE as f32 + 1e-9).ln());
                sum = 0.;
            }
        }
        frames.push(block, |s| {
            let mut row = [0f32; BANDS];
            for (r, out) in ranges.iter().zip(&mut row) {
                let energy = s[r.clone()].iter().map(|c| c.norm_sqr()).sum::<f32>();
                // Gentle compression, so a hard hit still counts for more than a soft one.
                *out = (1. + 8. * energy.sqrt()).ln();
            }
            loudness.push(row);
        });
        Ok(())
    })?;
    // Rise over two frames in each band, relative to how much rising goes on nearby. The bass
    // counts for less: kick patterns wander off the beat far more than snares and hats do.
    let up = |i: usize, r: std::ops::Range<usize>| {
        let before = &loudness[i.saturating_sub(2)];
        r.map(|b| (loudness[i][b] - before[b]).max(0.)).sum::<f32>()
    };
    let rise: Vec<f32> = (0..loudness.len()).map(|i| (0.3 * up(i, 0..LOW) + up(i, LOW..BANDS)) / BANDS as f32).collect();
    let body = (0..loudness.len()).map(|i| up(i, 0..BODY)).collect();
    let floor = audio::moving_mean(&rise, 40);
    let sharp: Vec<f32> = rise.iter().zip(floor).map(|(r, f)| (r - f).max(0.)).collect();
    let scale = typical_peak(&sharp);
    let curve = sharp.iter().zip(scale).map(|(v, s)| (v / s).min(1.2)).collect();
    Ok(Onsets { curve, body, loudness, fine, seconds: count as f64 / RATE as f64, level: (power / count.max(1) as f64).sqrt() })
}

/// Height of a strong onset around each frame: the loudest frame of each half second, near its upper range.
fn typical_peak(x: &[f32]) -> Vec<f32> {
    let tops: Vec<f32> = x.chunks(50).map(|c| c.iter().copied().fold(0., f32::max)).collect();
    let local: Vec<f32> = (0..tops.len())
        .map(|i| {
            let mut near = tops[i.saturating_sub(8)..(i + 9).min(tops.len())].to_vec();
            near.sort_unstable_by(f32::total_cmp);
            near[near.len() * 6 / 10].max(0.05)
        })
        .collect();
    (0..x.len()).map(|i| local[i / 50]).collect()
}

/// What each beat must earn. Chains that skip onsets lose out; chains that beat on nothing pay.
const COST: f32 = 0.4;
const JUMP: f32 = 3.;
const BEND: f32 = 22.;
const START: u8 = 255;
const LEAP: u8 = 254;

/// How strongly a beat at each frame would be played. It may come a touch early or late.
fn hits(curve: &[f32]) -> Vec<f32> {
    (0..curve.len())
        .map(|i| {
            let side = |j: Option<usize>, w: f32| j.and_then(|j| curve.get(j)).map_or(0., |v| v * w);
            [side(i.checked_sub(1), 0.9), curve[i], side(Some(i + 1), 0.9), side(i.checked_sub(2), 0.6), side(Some(i + 2), 0.6)]
                .into_iter()
                .fold(0., f32::max)
        })
        .collect()
}

/// Between equally good readings, prefer the tempo people would tap.
fn liking(bpm: f32) -> f32 {
    -0.3 * (bpm / 105.).log2().powi(2)
}

/// The best chain of beat frames. Work is frames times tempos, and memory is one byte for each.
fn chain(hit: &[f32], cost: f32, low_bpm: f64, high_bpm: f64) -> Vec<usize> {
    let (short, long) = ((60. * FPS / high_bpm).floor() as usize, (60. * FPS / low_bpm).ceil() as usize);
    let gaps = long - short + 1;
    let n = hit.len();
    let prior: Vec<f32> = (0..gaps).map(|g| liking(60. * FPS as f32 / (short + g) as f32)).collect();
    let bend: Vec<Vec<(usize, f32)>> = (0..gaps)
        .map(|g| {
            let now = (short + g) as f32;
            (0..gaps)
                .filter_map(|p| {
                    let change = (now / (short + p) as f32).ln().abs();
                    // One frame of rounding is free of charge.
                    let step = (1. / now).max(0.01);
                    (change < 0.09 + step).then_some((p, -BEND * (change - step).max(0.) - 2. * change))
                })
                .collect()
        })
        .collect();
    // reach[t][g]: best chain ending in a beat at t, about to take gap g.
    let mut reach = vec![0f32; long * gaps];
    let mut from = vec![START; n * gaps];
    let mut leap = vec![0u8; n];
    let mut idle = vec![0f32; n + 1];
    let mut ended = vec![START; n];
    let mut scores = vec![0f32; gaps];
    for t in 0..n {
        let earn = hit[t] - cost;
        for (g, s) in scores.iter_mut().enumerate() {
            let gap = short + g;
            *s = if t >= gap { reach[(t - gap) % long * gaps + g] + earn + prior[g] } else { f32::NEG_INFINITY };
        }
        let (top, best) = scores.iter().enumerate().fold((0, f32::NEG_INFINITY), |a, (i, s)| if *s > a.1 { (i, *s) } else { a });
        let start = idle[t] + earn - JUMP / 2.;
        leap[t] = top as u8;
        let row = &mut reach[t % long * gaps..][..gaps];
        for (g, out) in row.iter_mut().enumerate() {
            let (mut value, mut code) = if start >= best - JUMP { (start, START) } else { (best - JUMP, LEAP) };
            for &(p, cost) in &bend[g] {
                if scores[p] + cost > value {
                    (value, code) = (scores[p] + cost, p as u8);
                }
            }
            *out = value;
            from[t * gaps + g] = code;
        }
        idle[t + 1] = idle[t];
        if best > idle[t] {
            idle[t + 1] = best;
            ended[t] = top as u8;
        }
    }
    let mut beats = Vec::new();
    let mut t = n;
    while t > 0 {
        t -= 1;
        if ended[t] == START {
            continue;
        }
        let mut gap = ended[t] as usize;
        loop {
            beats.push(t);
            t -= short + gap;
            match from[t * gaps + gap] {
                START => break,
                LEAP => gap = leap[t] as usize,
                g => gap = g as usize,
            }
        }
        beats.push(t);
    }
    beats.reverse();
    beats
}

/// Move a beat to the steepest rise in loudness beside it, if there is a clear one.
fn place(frame: usize, fine: &[f32]) -> f64 {
    let centre = frame as i64 * (HOP / FINE) as i64;
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| fine.get(i)).copied();
    let mean = |a: i64, b: i64| (a..b).map(at).sum::<Option<f32>>().map(|s| s / (b - a) as f32);
    let rise = |i: i64| Some(mean(i, i + 3)? - mean(i - 6, i)?);
    let best = (centre - 25..=centre + 35)
        .filter_map(|i| Some((i, rise(i)? * (1. - 0.004 * (i - centre - 5).abs() as f32))))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    match best {
        Some((i, r)) if r > 0.7 => i as f64 * FINE as f64 / RATE as f64,
        _ => (centre + 5) as f64 * FINE as f64 / RATE as f64,
    }
}

fn median(mut x: Vec<f64>) -> f64 {
    x.sort_unstable_by(f64::total_cmp);
    match x.len() {
        0 => 0.,
        n => (x[(n - 1) / 2] + x[n / 2]) / 2.,
    }
}

/// How sure we are of a steady beat around each beat, 0 to 1.
fn steadiness(times: &[f64], frames: &[usize], curve: &[f32]) -> Vec<f64> {
    let half = 8;
    (0..times.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(times.len()));
            let near = &times[a..b];
            if near.len() < 6 {
                return 0.;
            }
            // Spacing against its neighbours: music is within a few percent, speech is not.
            let wobble: Vec<f64> = near.windows(4).map(|w| ((w[3] - w[2]) - (w[1] - w[0])).abs() / ((w[3] - w[0]) / 3.)).collect();
            let even = (1. - median(wobble) / 0.12).clamp(0., 1.);
            // Onset energy on the beat against the energy everywhere else.
            let peak = |f: usize| curve[f.saturating_sub(2)..(f + 3).min(curve.len())].iter().copied().fold(0., f32::max) as f64;
            let hits = frames[a..b].iter().filter(|f| peak(**f) > 0.35).count() as f64 / near.len() as f64;
            let all: f32 = curve[frames[a]..=frames[b - 1]].iter().sum();
            let on: f32 = frames[a..b].iter().map(|f| curve[f.saturating_sub(3)..(f + 4).min(curve.len())].iter().sum::<f32>()).sum();
            let cover = 7. * near.len() as f64 / (frames[b - 1] - frames[a] + 7) as f64;
            let share = ((on / all.max(1e-6)) as f64 - cover) / (1. - cover).max(0.1);
            even * ((hits - 0.4) / 0.4).clamp(0., 1.) * (share / 0.35).clamp(0., 1.)
        })
        .collect()
}

const KEEP: f32 = 0.5;

/// Runs of beats that stay believable for a while, as index ranges.
fn sections(times: &[f64], sure: &[f64]) -> Vec<std::ops::Range<usize>> {
    let smooth = audio::moving_mean(&sure.iter().map(|v| *v as f32).collect::<Vec<_>>(), 12);
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, v) in smooth.iter().enumerate() {
        // Long pauses split a run even when both sides are steady.
        let joined = i > 0 && times[i] - times[i - 1] < 3.;
        match runs.last_mut() {
            _ if *v < KEEP => {}
            Some(run) if run.end == i && joined => run.end = i + 1,
            _ => runs.push(i..i + 1),
        }
    }
    // In over two hours of test speech, chance runs stayed under 31 beats and 0.66 confidence.
    // A short run therefore has to be clear, and an unclear one has to last.
    runs.retain(|r| {
        let mean = sure[r.clone()].iter().sum::<f64>() / r.len() as f64;
        times[r.end - 1] - times[r.start] >= 6. && r.len() >= if mean >= 0.72 { 12 } else { 40 }
    });
    runs.into_iter().flat_map(|r| split(times, r)).collect()
}

/// Cut a run where the tempo jumps, so each part has one tempo or a gradual change.
fn split(times: &[f64], run: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    let gap = |a: usize, b: usize| median(times[a..=b].windows(2).map(|w| w[1] - w[0]).collect());
    let mut cuts = vec![run.start];
    let mut best = (0f64, 0);
    for i in run.start + 12..run.end.saturating_sub(12) {
        // Compare the exact gaps beside the beat too, so the cut lands on the change.
        let jump = (gap(i - 4, i) / gap(i, i + 4)).ln().abs() + 0.1 * (gap(i - 1, i) / gap(i, i + 1)).ln().abs();
        if jump > 0.08 {
            if jump > best.0 {
                best = (jump, i);
            }
        } else if best.1 > 0 && i > best.1 + 4 {
            if best.1 - cuts[cuts.len() - 1] >= 12 {
                cuts.push(best.1);
            }
            best = (0., 0);
        }
    }
    cuts.push(run.end);
    cuts.windows(2).map(|w| w[0]..w[1]).collect()
}

/// Tempo at each beat: the usual gap nearby, averaged over the gaps that agree with it.
fn tempo(times: &[f64]) -> Vec<f64> {
    let gaps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    (0..times.len())
        .map(|i| {
            let near = &gaps[i.saturating_sub(4).min(gaps.len() - 1)..(i + 4).min(gaps.len())];
            let middle = median(near.to_vec());
            let same: Vec<f64> = near.iter().copied().filter(|g| (g / middle - 1.).abs() < 0.06).collect();
            60. * same.len().max(1) as f64 / same.iter().sum::<f64>().max(1e-3)
        })
        .collect()
}

struct Bar {
    beats: usize,
    first: usize,
}

/// The first beat of the bar, only when one beat in every three or four clearly differs
/// from all the others and has the most bass. Kick and snare taking turns is not enough.
fn bar(frames: &[usize], loudness: &[[f32; BANDS]]) -> Option<Bar> {
    let hits: Vec<[f32; BANDS]> = frames
        .iter()
        .map(|f| std::array::from_fn(|b| (*f..(f + 5).min(loudness.len())).map(|i| loudness[i][b]).fold(0., f32::max)))
        .collect();
    let apart = |a: &[f32; BANDS], b: &[f32; BANDS]| a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt();
    let mut best: Option<(f32, Bar)> = None;
    for beats in [3, 4] {
        if hits.len() < beats * 5 {
            continue;
        }
        let mut means = vec![[0f32; BANDS]; beats];
        let mut noise = 0.;
        for (phase, mean) in means.iter_mut().enumerate() {
            let own: Vec<_> = hits.iter().skip(phase).step_by(beats).collect();
            for (b, m) in mean.iter_mut().enumerate() {
                *m = own.iter().map(|h| h[b]).sum::<f32>() / own.len() as f32;
            }
            noise += own.iter().map(|h| apart(h, mean).powi(2)).sum::<f32>() / own.len() as f32 / own.len() as f32;
        }
        let noise = (noise / beats as f32).sqrt();
        for phase in 0..beats {
            let others: Vec<_> = (0..beats).filter(|p| *p != phase).collect();
            let gap = others.iter().map(|o| apart(&means[phase], &means[*o])).fold(f32::MAX, f32::min);
            let spread = others.iter().flat_map(|a| others.iter().map(|b| apart(&means[*a], &means[*b]))).fold(0., f32::max);
            let sum = |m: &[f32; BANDS]| m.iter().sum::<f32>();
            let deep = |m: &[f32; BANDS]| m[..LOW].iter().sum::<f32>();
            // Bass marks the bar. A snare or bongo that stands out alone is usually on the last beat,
            // so loudness only decides when there is no bass at all.
            let dry = means.iter().all(|m| deep(m) < 0.25 * sum(m));
            let stronger = others.iter().all(|o| {
                let (own, other) = (&means[phase], &means[*o]);
                deep(own) > deep(other) + 0.5 || dry && sum(own) > sum(other)
            });
            let score = gap / (spread + 3. * noise + 0.05);
            if stronger && gap > 0.8 && score > 1.5 && best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, Bar { beats, first: phase }));
            }
        }
    }
    best.map(|b| b.1)
}

/// Another way to count the same music.
struct Rival {
    /// Its tempo as a multiple of the reported one.
    speed: f64,
    /// Its first beat, in beats after the first reported one.
    first: f64,
    /// 0 when the sound speaks against it, 1 when it fits as well as the reported beats.
    evidence: f64,
    /// Same or related tempo, but its beats do not fall on the reported ones.
    moves: bool,
}

/// How far `x` has come from `low` to `high`, as 0 to 1.
fn ramp(x: f64, low: f64, high: f64) -> f64 {
    ((x - low) / (high - low)).clamp(0., 1.)
}

/// Scores the usual mistakes on the found beats: double and half tempo, counting in threes,
/// and landing between the beats. The limits come from about 160 made-up songs whose beats were known.
fn rivals(hit: &[f32], body: &[f32], frames: &[usize], bpm: f64) -> Vec<Rival> {
    let last = (frames.len() - 1) as f64;
    let count = |first: f64, step: f64| ((last - first) / step).ceil().max(0.) as usize;
    // Average hit on every `step`-th beat, `first` beats in.
    let mean = |first: f64, step: f64| {
        let n = count(first, step);
        let at = |u: f64| {
            let (i, part) = (u as usize, u.fract());
            hit[(frames[i] as f64 + part * (frames[i + 1] - frames[i]) as f64).round() as usize] as f64
        };
        (0..n).map(|k| at(first + k as f64 * step)).sum::<f64>() / n.max(1) as f64
    };
    // What the search for beats would have paid for this reading.
    let value = |first: f64, step: f64| (mean(first, step) - COST as f64 + liking((bpm / step) as f32) as f64) * count(first, step) as f64;
    let own = value(0., 1.).max(0.05 * last);
    // The strongest hit in a cycle of four beats at a place between beats, against the strongest beat.
    let cycle = |place: f64| (0..4).map(|k| mean(k as f64 + place, 4.)).fold(0., f64::max);
    let beat = cycle(0.).max(1e-3);
    let (half, quarter) = (cycle(0.5) / beat, cycle(0.25).max(cycle(0.75)) / beat);
    let slow = (ramp(-bpm, -96., -90.) * ramp(quarter, 0.08, 0.25)).max(ramp(-bpm, -66., -56.));
    // Fast beats with drums or notes on only one in four, and hats in between: likely half as fast.
    let mut four: Vec<f32> = (0..4)
        .map(|k| {
            let own = frames.iter().skip(k).step_by(4);
            let peak = |f: &usize| body[f.saturating_sub(2)..(f + 3).min(body.len())].iter().copied().fold(0., f32::max);
            own.clone().map(peak).sum::<f32>() / own.count().max(1) as f32
        })
        .collect();
    four.sort_unstable_by(f32::total_cmp);
    let sparse = ramp(bpm, 105., 115.) * ramp(-(four[2] / four[3].max(1e-3)) as f64, -0.4, -0.25);
    let between = value(0.5, 1.) / own;
    let off = ramp(half, 0.9, 1.1).max(ramp(between, 0.45, 0.75));
    let mut all = vec![
        Rival { speed: 2., first: 0., evidence: slow, moves: false },
        Rival { speed: 1., first: 0.5, evidence: off, moves: true },
    ];
    let third = 1. / 3.;
    for (step, firsts, low, high) in [
        (2., &[0., 1.][..], 0.7, 0.9),
        (1., &[0.25, 0.75], 0.45, 0.75),
        (4. / 3., &[0., third, 2. * third, 1.], 0.05, 0.15),
        (2. / 3., &[0., third], 0.7, 0.9),
        (1.5, &[0., 0.5, 1.], 0.7, 0.9),
        (0.75, &[0., 0.25, 0.5], 0.7, 0.9),
    ] {
        for first in firsts {
            let mut evidence = ramp(value(*first, step) / own, low, high);
            if step == 2. {
                evidence = evidence.max(sparse);
            }
            // Double tempo, half tempo and the off-beat are always worth offering.
            if evidence > 0. || step == 2. {
                all.push(Rival { speed: 1. / step, first: *first, evidence, moves: step != 2. });
            }
        }
    }
    all.sort_by(|a, b| b.evidence.total_cmp(&a.evidence));
    all
}

/// Beats that someone tapped or entered, to be trusted over what the search prefers.
struct Guide {
    tempo: Option<f64>,
    beats: Vec<f64>,
}

impl Guide {
    fn read(config: &Value, seconds: f64) -> Result<Option<Guide>> {
        let tempo = number(config, "tempo", 0., 30., 300.)?;
        let beats = match config.get("known_beats") {
            None | Some(Value::Null) => Vec::new(),
            Some(v) => v
                .as_array()
                .and_then(|a| a.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>())
                .filter(|b| b.iter().all(|t| (0. ..=seconds).contains(t)) && b.windows(2).all(|w| w[1] > w[0]))
                .ok_or("known_beats must be times in seconds inside this file, in order")?,
        };
        let tempo = (tempo > 0.).then_some(tempo);
        Ok((tempo.is_some() || !beats.is_empty()).then_some(Guide { tempo, beats }))
    }

    /// Frames between beats, from the tempo or from the taps themselves.
    fn gap(&self) -> Result<Option<f64>> {
        if let Some(bpm) = self.tempo {
            return Ok(Some(60. * FPS / bpm));
        }
        let gaps: Vec<f64> = self.beats.windows(2).map(|w| w[1] - w[0]).collect();
        if gaps.is_empty() {
            return Ok(None);
        }
        let usual = median(gaps.clone());
        if gaps.iter().any(|g| (g / usual - 1.).abs() > 0.25) || !(0.2..=2.).contains(&usual) {
            return Err("known_beats must be neighboring beats. Give the tempo as well if some are left out.".into());
        }
        Ok(Some(usual * FPS))
    }

    /// Beats through the whole sound that keep to this count.
    fn beats(&self, hit: &[f32]) -> Result<Vec<usize>> {
        let gap = match self.gap()? {
            Some(gap) => gap,
            None => {
                let found = chain(hit, COST, 50., 210.);
                let near = |f: &usize| (*f as f64 - self.beats[0] * FPS).abs();
                let at = (0..found.len()).min_by(|a, b| near(&found[*a]).total_cmp(&near(&found[*b])));
                let around = at.map(|i| &found[i.saturating_sub(8)..(i + 9).min(found.len())]).filter(|f| f.len() > 4);
                median(around.ok_or("No tempo was found near that beat. Give the tempo as well.")?.windows(2).map(|w| (w[1] - w[0]) as f64).collect())
            }
        };
        let start = match self.beats.first() {
            Some(t) => t * FPS,
            None => {
                let bpm = 60. * FPS / gap;
                let found = chain(hit, 0.1, bpm * 0.96, bpm * 1.04);
                // The busiest stretch is the safest place to start from.
                let busy = |i: &usize| found[i.saturating_sub(8)..(i + 9).min(found.len())].iter().map(|f| hit[*f]).sum::<f32>();
                match (0..found.len()).max_by(|a, b| busy(a).total_cmp(&busy(b))) {
                    Some(i) => found[i] as f64,
                    None => return Ok(Vec::new()),
                }
            }
        };
        let frames = self.follow(hit, start, gap);
        // Leave out the silence or talking before and after the music.
        let played = |i: usize| {
            let near = &frames[i.saturating_sub(8)..(i + 9).min(frames.len())];
            near.iter().filter(|f| hit[**f] > 0.3).count() * 6 >= near.len()
        };
        let from = (0..frames.len()).find(|i| played(*i)).unwrap_or(0);
        let to = (0..frames.len()).rfind(|i| played(*i)).map_or(0, |i| i + 1);
        Ok(frames[from..to.max(from)].to_vec())
    }

    /// Step from beat to beat, leaning a little towards hits close to where the next is due.
    /// It never jumps to hits between the beats, however loud they are.
    fn follow(&self, hit: &[f32], start: f64, gap: f64) -> Vec<usize> {
        let at = |t: f64| if t < 0. { 0. } else { hit.get(t.round() as usize).copied().unwrap_or(0.) as f64 };
        let lean = |due: f64, reach: f64| {
            let r = reach as i64;
            (-r..=r)
                .map(|d| (at(due + d as f64) * (1. - 0.5 * (d as f64 / reach).powi(2)), d as f64))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|b| b.0 > 0.25)
                .map_or(0., |b| b.1)
        };
        let start = start + lean(start, 4.);
        // Tapping is a few percent off, so settle the spacing on the beats nearby first.
        let fit = |g: f64| (-16..=16).map(|k| at(start + k as f64 * g)).sum::<f64>() - 40. * (g / gap - 1.).abs();
        let gap = (-20..=20).map(|n| gap * (1. + n as f64 * 0.002)).max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap_or(gap);
        let mut out = vec![start];
        for way in [-1., 1.] {
            let (mut t, mut g) = (start, gap);
            loop {
                let due = t + way * g;
                if due < 0. || due >= hit.len() as f64 {
                    break;
                }
                let error = lean(due, 0.12 * g);
                t = due + 0.5 * error;
                if let Some(known) = self.beats.iter().map(|b| b * FPS).find(|b| (b - due).abs() < 0.3 * g) {
                    t = known;
                }
                g = (g + way * 0.1 * error).clamp(0.85 * gap, 1.15 * gap);
                out.push(t);
            }
        }
        out.sort_unstable_by(f64::total_cmp);
        out.iter().map(|t| (t.round() as usize).min(hit.len() - 1)).collect()
    }
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    known_settings(config, &["file", "audio_track", "min_bpm", "max_bpm", "tempo", "known_beats"])?;
    let file = media_file(&config["file"])?;
    let track = track_number(config)?;
    let low = number(config, "min_bpm", 50., 40., 200.)?;
    let high = number(config, "max_bpm", 210., 60., 240.)?;
    if high < low * 1.5 {
        return Err("max_bpm must be at least one and a half times min_bpm".into());
    }
    let info = audio::Info::read(&file)?;
    info.need_audio(track, "This file")?;
    let on = listen(&info, track)?;
    let silent = on.level < 3e-4;
    let hit = hits(&on.curve);
    let guide = Guide::read(config, on.seconds)?;
    let frames = match &guide {
        _ if silent => Vec::new(),
        Some(guide) => guide.beats(&hit)?,
        None => chain(&hit, COST, low, high),
    };
    let times: Vec<f64> = frames.iter().map(|f| place(*f, &on.fine)).collect();
    let sure = steadiness(&times, &frames, &on.curve);
    let (mut beats, mut downbeats, mut map, mut parts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // Beats that follow someone's own count are theirs to judge.
    let sureness = |v: f64| if guide.is_some() { Value::Null } else { json!(round(v)) };
    let (mut weight, mut steady, mut tempos) = (0., 0., Vec::new());
    let runs = match &guide {
        None => sections(&times, &sure),
        Some(_) if times.len() < 4 => Vec::new(),
        Some(_) => split(&times, 0..times.len()),
    };
    for r in runs {
        let (t, f) = (&times[r.clone()], &frames[r.clone()]);
        let bpm = tempo(t);
        let mut last = 0f64;
        for (time, bpm) in t.iter().zip(&bpm) {
            if (bpm / last - 1.).abs() > 0.015 {
                map.push(json!({"seconds": round(*time), "bpm": round(*bpm)}));
                last = *bpm;
            }
        }
        let length = t[t.len() - 1] - t[0];
        let steadiness = sure[r.clone()].iter().sum::<f64>() / r.len() as f64;
        let middle = median(bpm.clone());
        let rivals = rivals(&hit, &on.body, f, middle);
        let doubt = |all: bool| rivals.iter().filter(|r| all || r.moves).map(|r| r.evidence).fold(0., f64::max);
        // A steady pulse is not enough: another count that fits as well makes this one a guess.
        let confidence = steadiness * (1. - 0.6 * doubt(true));
        steady += length;
        weight += confidence * length;
        let place = |u: f64| {
            let i = (u as usize).min(t.len() - 2);
            round(t[i] + (u - i as f64) * (t[i + 1] - t[i]))
        };
        // Bar starts on doubtful beats would be wrong twice over. Music that needed a person's count
        // often puts its only kick late in the bar, so none are guessed there either.
        let bar = if guide.is_none() && doubt(false) < 0.3 { bar(f, &on.loudness) } else { None };
        if let Some(bar) = &bar {
            downbeats.extend(t.iter().skip(bar.first).step_by(bar.beats).map(|t| round(*t)));
        }
        parts.push(json!({"start": round(t[0]), "end": round(t[t.len() - 1]), "bpm": round(middle), "beats": r.len(),
            "bpm_low": round(bpm.iter().copied().fold(f64::MAX, f64::min)), "bpm_high": round(bpm.iter().copied().fold(0., f64::max)),
            "confidence": sureness(confidence), "steadiness": round(steadiness), "beats_per_bar": bar.map(|b| b.beats),
            "also_possible": rivals.iter().map(|r| json!({"bpm": round(middle * r.speed), "first_beat": place(r.first),
                "evidence": round(r.evidence)})).collect::<Vec<_>>()}));
        beats.extend(t.iter().map(|t| round(*t)));
        tempos.extend(bpm);
    }
    let reason = match (beats.is_empty(), silent) {
        (true, true) => json!("This sound is silent."),
        (true, false) if guide.is_some() => json!("No beats were found near that tempo."),
        (true, false) => json!("No steady beat was found. This is normal for speech, noise and free-time music."),
        _ => Value::Null,
    };
    Ok(json!({"preset": "beats", "file": file, "seconds": round(on.seconds), "steady_beat": !beats.is_empty(), "reason": reason,
        "bpm": if beats.is_empty() { Value::Null } else { json!(round(median(tempos))) },
        "confidence": sureness(if steady > 0. { weight / steady } else { 0. }), "guided": guide.is_some(), "steady_seconds": round(steady),
        "beats": beats, "tempo": map, "sections": parts,
        "downbeats": if downbeats.is_empty() { Value::Null } else { json!(downbeats) },
        "original_preserved": true, "review_required": true}))
}
