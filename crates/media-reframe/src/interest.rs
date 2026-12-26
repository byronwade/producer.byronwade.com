//! Where the movement and detail are. This knows nothing about people or things.
use crate::{
    video::{Info, Reader, Shots},
    Result,
};
use std::path::Path;

const BIN: f64 = 0.25;

/// Movement and detail over a quarter second, added up by column and by row.
#[derive(Clone)]
struct Bin {
    time: f64,
    /// Columns then rows.
    motion: [Vec<f32>; 2],
    detail: [Vec<f32>; 2],
}

pub struct Survey {
    pub times: Vec<f64>,
    pub cuts: Vec<usize>,
    pub damaged: bool,
    /// Bins of each shot.
    shots: Vec<Vec<Bin>>,
}

pub fn survey(source: &Path, info: &Info, range: (f64, Option<f64>), cuts: Option<Vec<f64>>) -> Result<Survey> {
    let (w, h) = if info.width >= info.height { (96, 54) } else { (54, 96) };
    let mut frames = Shots::new(Reader::open(source, (w, h), range.0, range.1)?, (w, h), cuts);
    let mut s = Survey { times: vec![], cuts: vec![], damaged: false, shots: vec![] };
    let mut before: Vec<u8> = vec![];
    while let Some(f) = frames.frame()? {
        if f.cut {
            s.cuts.push(s.times.len());
        }
        if f.cut || s.times.is_empty() {
            s.shots.push(vec![]);
            before = f.data[..w * h].to_vec();
        }
        s.times.push(f.time);
        let shot = s.shots.last_mut().unwrap();
        if shot.last().is_none_or(|b| f.time >= b.time + BIN) {
            shot.push(Bin { time: f.time, motion: [vec![0.; w], vec![0.; h]], detail: [vec![0.; w], vec![0.; h]] });
        }
        let bin = shot.last_mut().unwrap();
        let y = &f.data[..w * h];
        // Movement shared by the whole picture is the camera's own.
        let shared = y.iter().zip(&before).map(|(a, b)| a.abs_diff(*b) as u32).sum::<u32>() as f32 / (w * h) as f32;
        for r in 0..h - 1 {
            for c in 0..w - 1 {
                let i = r * w + c;
                let moved = (y[i].abs_diff(before[i]) as f32 - shared * 1.5 - 2.).max(0.);
                let edge = y[i].abs_diff(y[i + 1]).max(y[i].abs_diff(y[i + w])) as f32;
                bin.motion[0][c] += moved;
                bin.motion[1][r] += moved;
                bin.detail[0][c] += edge;
                bin.detail[1][r] += edge;
            }
        }
        before.copy_from_slice(y);
    }
    if s.times.is_empty() {
        return Err("There are no frames in this part of the video".into());
    }
    s.damaged = frames.damaged();
    Ok(s)
}

impl Survey {
    /// The best center for a window of this size at each frame of a shot, and how much more of
    /// the movement and detail it holds than an average window would, from 0 to 1.
    pub fn centers(&self, shot: usize, times: &[f64], axis: usize, size: f64) -> (Vec<f64>, f64) {
        const SPOTS: usize = 41;
        let bins = &self.shots[shot];
        if size > 0.999 {
            return (vec![0.5; times.len()], 0.);
        }
        let center = |k: usize| size / 2. + (1. - size) * k as f64 / (SPOTS - 1) as f64;
        // The middle of the window counts most, so what matters is not left at its edge.
        let shares = |cells: &[f32]| -> Vec<f64> {
            let total = cells.iter().map(|c| *c as f64).sum::<f64>().max(1e-6);
            (0..SPOTS).map(|k| {
                cells.iter().enumerate().map(|(i, v)| {
                    let off = ((i as f64 + 0.5) / cells.len() as f64 - center(k)) / (size / 2.);
                    *v as f64 * (1.5 - 1.5 * off * off).max(0.)
                }).sum::<f64>() / total
            }).collect()
        };
        let gains: Vec<Vec<f64>> = bins.iter().map(|b| {
            let (m, d) = (shares(&b.motion[axis]), shares(&b.detail[axis]));
            let (moving, still) = (b.motion[axis].iter().sum::<f32>(), b.detail[axis].iter().sum::<f32>());
            let k = 0.75 * (moving / (still * 0.02 + 1.)).min(1.) as f64;
            (0..SPOTS).map(|i| m[i] * k + d[i] * (1. - k)).collect()
        }).collect();
        // The path that gathers most while moving little.
        let toll = |a: usize, b: usize| 0.8 * a.abs_diff(b) as f64 / (SPOTS - 1) as f64 * (1. - size) / size;
        let bias = |k: usize| -0.05 * (center(k) - 0.5).abs();
        let mut best: Vec<f64> = (0..SPOTS).map(|k| gains[0][k] + bias(k)).collect();
        let mut came: Vec<Vec<u8>> = vec![vec![0; SPOTS]];
        for g in &gains[1..] {
            let mut from = vec![0u8; SPOTS];
            best = (0..SPOTS).map(|k| {
                let (j, v) = (0..SPOTS).map(|j| (j, best[j] - toll(j, k))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                from[k] = j as u8;
                v + g[k] + bias(k)
            }).collect();
            came.push(from);
        }
        let mut k = (0..SPOTS).max_by(|a, b| best[*a].total_cmp(&best[*b])).unwrap();
        let mut spots = vec![0; bins.len()];
        for i in (0..bins.len()).rev() {
            spots[i] = k;
            k = came[i][k] as usize;
        }
        let held = spots.iter().zip(&gains).map(|(k, g)| g[*k]).sum::<f64>() / bins.len() as f64;
        let mid = |i: usize| bins[i].time + BIN / 2.;
        let centers = times.iter().map(|t| {
            let j = bins.partition_point(|b| b.time + BIN / 2. <= *t);
            if j == 0 || j == bins.len() {
                return center(spots[j.saturating_sub(1)]);
            }
            let k = (t - mid(j - 1)) / (mid(j) - mid(j - 1)).max(1e-9);
            center(spots[j - 1]) + (center(spots[j]) - center(spots[j - 1])) * k
        }).collect();
        (centers, ((held - size) / (1. - size)).clamp(0., 1.))
    }
}
