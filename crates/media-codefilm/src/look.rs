//! What a finished frame looks like, in a few numbers. Everything is measured from its pixels.
use crate::plan::hash;
use serde_json::{json, Value};

pub const SMALL: (usize, usize) = (32, 18);

/// Brightness runs from 0 to 255 as it is stored, which is close to how it is seen.
#[derive(Clone, Debug)]
pub struct Look {
    pub hash: String,
    pub mean: f64,
    /// The brightness that 1, 5, 95 and 99 percent of the picture stays under.
    pub levels: [u8; 4],
    /// Share of the picture that is pure white or pure black.
    pub white: f64,
    pub black: f64,
    /// Share of neighboring points that differ clearly. Zero for an empty frame.
    pub detail: f64,
    /// A tiny color copy, to compare frames with.
    pub small: Vec<u8>,
}

pub fn look(pixels: &[u8], width: usize, height: usize) -> Look {
    let mut counts = [0u32; 256];
    let (mut white, mut black, mut edges, mut total, mut sum) = (0u32, 0u32, 0u32, 0u32, 0f64);
    let (sw, sh) = SMALL;
    let mut cells = vec![[0u32; 4]; sw * sh];
    let step = (height / 360).max(1);
    for y in (0..height).step_by(step) {
        let mut before = None;
        for x in (0..width).step_by(step) {
            let p = &pixels[(y * width + x) * 4..][..3];
            let v = (p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8;
            counts[v as usize] += 1;
            sum += v as f64;
            total += 1;
            white += (p[0] >= 254 && p[1] >= 254 && p[2] >= 254) as u32;
            black += (p[0] <= 1 && p[1] <= 1 && p[2] <= 1) as u32;
            // The fine grain stays under this.
            edges += before.is_some_and(|b: [u8; 3]| (0..3).map(|c| b[c].abs_diff(p[c]) as u32).sum::<u32>() > 60) as u32;
            before = Some([p[0], p[1], p[2]]);
            let cell = &mut cells[y * sh / height * sw + x * sw / width];
            for c in 0..3 {
                cell[c] += p[c] as u32;
            }
            cell[3] += 1;
        }
    }
    let level = |share: f64| {
        let mut left = (total as f64 * share) as i64;
        counts.iter().position(|c| { left -= *c as i64; left < 0 }).unwrap_or(255) as u8
    };
    let share = |n: u32| n as f64 / total as f64;
    Look {
        hash: hash(pixels),
        mean: sum / total as f64,
        levels: [level(0.01), level(0.05), level(0.95), level(0.99)],
        white: share(white),
        black: share(black),
        detail: share(edges),
        small: cells.iter().flat_map(|c| (0..3).map(|i| (c[i] / c[3].max(1)) as u8)).collect(),
    }
}

/// The mean difference between two frames, from 0 to 255.
pub fn apart(a: &Look, b: &Look) -> f64 {
    a.small.iter().zip(&b.small).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.small.len().max(1) as f64
}

impl Look {
    pub fn json(&self) -> Value {
        let r = |v: f64| (v * 1e4).round() / 1e4;
        json!([self.hash, r(self.mean), self.levels, r(self.white), r(self.black), r(self.detail), self.small.iter().map(|b| format!("{b:02x}")).collect::<String>()])
    }
    pub fn read(v: &Value) -> Option<Look> {
        let small = v[6].as_str()?;
        Some(Look {
            hash: v[0].as_str()?.into(),
            mean: v[1].as_f64()?,
            levels: [0, 1, 2, 3].map(|i| v[2][i].as_u64().unwrap_or(0) as u8),
            white: v[3].as_f64()?,
            black: v[4].as_f64()?,
            detail: v[5].as_f64()?,
            small: (0..small.len() / 2).map(|i| u8::from_str_radix(&small[i * 2..i * 2 + 2], 16).ok()).collect::<Option<_>>()?,
        })
    }
}
