//! The beat grid: read from another engine's list, or heard from a plain click track.
use crate::{audio, media_file, round, whole, Result};
use serde_json::{json, Value};
use std::path::Path;

pub struct Grid {
    pub beats: Vec<f64>,
    /// Which beats start a bar, as positions in `beats`.
    pub downs: Vec<usize>,
    /// The bar starts were counted, not given.
    pub guessed: bool,
}

pub fn times(v: &Value, what: &str) -> Result<Vec<f64>> {
    let list = v.as_array().ok_or_else(|| format!("{what} must be a list of times in seconds"))?;
    let out: Option<Vec<f64>> = list.iter().map(|t| t.as_f64().filter(|t| *t >= 0.)).collect();
    let out = out.ok_or_else(|| format!("{what} must be a list of times in seconds"))?;
    if out.windows(2).any(|w| w[1] <= w[0]) {
        return Err(format!("{what} must be in order, with no time twice"));
    }
    Ok(out)
}

/// The grid in the settings, or one heard from `file` when it is a click track.
pub fn from(config: &Value) -> Result<Grid> {
    let heard;
    let source = if config["beats"].is_null() {
        if config["file"].is_null() {
            return Err("Add the beats of the music. Run beat detection first.".into());
        }
        heard = clicks(Path::new(""), config)?;
        &heard
    } else {
        config
    };
    let beats = times(&source["beats"], "beats")?;
    if beats.len() < 2 {
        return Err("No steady beat was found in this music, so there is nothing to align to.".into());
    }
    let per_bar = whole(config, "beats_per_bar", 4, 2, 12)?;
    let given = if source["downbeats"].is_null() { vec![] } else { times(&source["downbeats"], "downbeats")? };
    let guessed = given.is_empty();
    let mut downs = Vec::new();
    for t in given {
        let k = nearest(&beats, t);
        if (beats[k] - t).abs() > 0.07 {
            return Err(format!("The downbeat at {} s is not one of the beats", round(t)));
        }
        if downs.last() != Some(&k) {
            downs.push(k);
        }
    }
    if guessed {
        // Count from the first beat, and again after any stretch without beats.
        let middle = median(beats.windows(2).map(|w| w[1] - w[0]).collect());
        let mut count = 0;
        for k in 0..beats.len() {
            if k > 0 && beats[k] - beats[k - 1] > 1.8 * middle {
                count = 0;
            }
            if count % per_bar == 0 {
                downs.push(k);
            }
            count += 1;
        }
    }
    Ok(Grid { beats, downs, guessed })
}

pub fn nearest(sorted: &[f64], t: f64) -> usize {
    let k = sorted.partition_point(|x| *x < t);
    if k == sorted.len() || (k > 0 && t - sorted[k - 1] <= sorted[k] - t) { k - 1 } else { k }
}

pub fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.)
}

/// Beats of a plain click track. Anything with sound between its clicks is refused.
pub fn clicks(_output: &Path, config: &Value) -> Result<Value> {
    const RATE: u32 = 16000;
    const BLOCK: usize = 16;
    let file = media_file(&config["file"])?;
    let track = whole(config, "audio_track", 0, 0, 63)?;
    let format = audio::Format { rate: RATE, ..audio::format(&file, track)? };
    let mut last = vec![0f32; format.channels];
    // Loudness and brightness of every millisecond.
    let (mut level, mut edge) = (Vec::<f32>::new(), Vec::<f32>::new());
    let (mut sum, mut sharp, mut n) = (0f32, 0f32, 0);
    audio::decode(&file, track, &format, |block| {
        for frame in block.chunks_exact(format.channels) {
            for (v, last) in frame.iter().zip(&mut last) {
                sum += v * v;
                sharp += (v - *last) * (v - *last);
                *last = *v;
            }
            n += 1;
            if n == BLOCK {
                level.push(sum);
                edge.push(sharp);
                (sum, sharp, n) = (0., 0., 0);
            }
        }
        Ok(())
    })?;
    let refuse = "This is not a plain click track, so its beats cannot be counted here. Run beat detection first.";
    let top = level.iter().copied().fold(0f32, f32::max);
    if top < 1e-6 {
        return Err("This sound is silent.".into());
    }
    let mut found: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < level.len() {
        let before = level[i.saturating_sub(30)..i].iter().copied().fold(0f32, f32::max);
        // The first block may hold only the very start of a click, so its height is judged just after.
        let height = level[i..(i + 6).min(level.len())].iter().copied().fold(0f32, f32::max);
        if level[i] > top * 0.01 && before <= top * 0.01 && height > top * 0.03 {
            found.push(i);
            i += 120;
        } else {
            i += 1;
        }
    }
    let gaps: Vec<f64> = found.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let even = gaps.windows(2).filter(|w| (w[1] / w[0]).ln().abs() < 0.06).count();
    let mut quiet = level.clone();
    let middle = quiet.len() / 2;
    quiet.select_nth_unstable_by(middle, f32::total_cmp);
    if found.len() < 4 || even * 10 < (gaps.len() - 1) * 9 || quiet[middle] > top * 0.003 {
        return Err(refuse.into());
    }
    let seconds = |i: usize| round(i as f64 / 1000.);
    let beats: Vec<f64> = found.iter().map(|i| seconds(*i)).collect();
    let part = |v: &[f32], i: usize| v[i..(i + 10).min(v.len())].iter().sum::<f32>();
    let loud: Vec<f32> = found.iter().map(|i| part(&level, *i).max(1e-9).ln()).collect();
    let bright: Vec<f32> = found.iter().zip(&loud).map(|(i, l)| part(&edge, *i).max(1e-9).ln() - l).collect();
    // The first click of a bar is always louder, or always a different pitch, than the rest.
    let accent = |v: &[f32], n: usize, phase: usize| {
        let ends = |mine: bool| {
            v.iter().enumerate().filter(|(k, _)| (k % n == phase) == mine).fold((f32::MAX, f32::MIN), |(a, b), (_, x)| (a.min(*x), b.max(*x)))
        };
        let (down, rest) = (ends(true), ends(false));
        down.0 > rest.1 + 0.3 || down.1 < rest.0 - 0.3
    };
    let bar = (2..=12)
        .filter(|n| found.len() >= 2 * n)
        .flat_map(|n| (0..n).map(move |p| (n, p)))
        .find(|(n, p)| accent(&loud, *n, *p) || accent(&bright, *n, *p));
    let downbeats = bar.map(|(n, p)| beats.iter().skip(p).step_by(n).copied().collect::<Vec<_>>());
    Ok(json!({"preset": "clicks", "file": file, "seconds": round(level.len() as f64 / 1000.), "beats": beats, "downbeats": downbeats,
        "beats_per_bar": bar.map(|b| b.0), "bpm": round(60_000. / median(gaps)), "original_preserved": true, "review_required": true}))
}
