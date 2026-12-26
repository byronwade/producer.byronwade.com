//! Find hard cuts from tiny copies of a few pictures on each side.
use crate::frame::{Frame, Plane};

/// Pictures needed before and after a possible cut.
pub const BEFORE: usize = 6;
pub const AFTER: usize = 4;

/// Brightness comes first in a thumbnail.
const LUMA: usize = 48 * 27;

#[derive(Clone)]
pub struct Thumb(Vec<f32>);

fn small(p: &Plane, tw: usize, th: usize, unit: f32, out: &mut Vec<f32>) {
    // Every other sample is plenty for an average.
    let hop = (p.w / tw / 8).max(1);
    for ty in 0..th {
        let (y0, y1) = (ty * p.h / th, ((ty + 1) * p.h / th).max(ty * p.h / th + 1));
        let mut sums = vec![(0u64, 0u64); tw];
        for y in (y0..y1).step_by(hop) {
            let row = p.row(y as isize);
            for (tx, s) in sums.iter_mut().enumerate() {
                let (x0, x1) = (tx * p.w / tw, ((tx + 1) * p.w / tw).max(tx * p.w / tw + 1));
                for v in row[x0..x1.min(p.w)].iter().step_by(hop) {
                    s.0 += *v as u64;
                    s.1 += 1;
                }
            }
        }
        out.extend(sums.iter().map(|s| s.0 as f32 / s.1.max(1) as f32 / unit));
    }
}

impl Thumb {
    pub fn new(f: &Frame, unit: f32) -> Thumb {
        let mut v = Vec::with_capacity(LUMA + 2 * 24 * 14);
        for (i, p) in f.planes.iter().enumerate() {
            let (w, h) = if i == 0 { (48, 27) } else { (24, 14) };
            small(p, w, h, unit, &mut v);
        }
        Thumb(v)
    }
    pub fn difference(&self, o: &Thumb) -> f32 {
        self.0.iter().zip(&o.0).map(|(a, b)| (a - b).abs()).sum::<f32>() / self.0.len() as f32
    }
    /// Largest change anywhere, so a small moving mouth still counts as a new drawing.
    pub fn peak(&self, o: &Thumb) -> f32 {
        self.0.iter().zip(&o.0).map(|(a, b)| (a - b).abs()).fold(0., f32::max)
    }
}

impl Thumb {
    /// Whether the picture is one flat shade, such as the black at the start of a fade.
    pub fn blank(&self) -> bool {
        let list = &self.0[..LUMA];
        list.iter().copied().fold(f32::MIN, f32::max) - list.iter().copied().fold(f32::MAX, f32::min) < 2.
    }
    /// If the whole picture mainly got lighter or darker: the contrast and the offset that turn `self` into `o`.
    pub fn fade(&self, o: &Thumb) -> Option<(f32, f32)> {
        let about = |v: &[f32]| {
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            (mean, (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / v.len() as f32).sqrt())
        };
        let (a, b) = (&self.0[..LUMA], &o.0[..LUMA]);
        let ((ma, sa), (mb, sb)) = (about(a), about(b));
        let gain = sb / sa.max(0.1);
        let apart = |g: f32, k: f32| a.iter().zip(b).map(|(x, y)| (x * g + k - y).abs()).sum::<f32>() / LUMA as f32;
        let offset = mb - gain * ma;
        let (plain, matched) = (apart(1., 0.), apart(gain, offset));
        (plain > 1. && matched < plain * 0.6 && (0.2..=5.).contains(&gain)).then_some((gain, offset))
    }
}

/// Whether picture `i` of `list` starts a new shot.
pub fn is_cut(list: &[&Thumb], i: usize) -> bool {
    if i == 0 || i >= list.len() {
        return false;
    }
    let step = |j: usize| list[j - 1].difference(list[j]);
    let here = step(i);
    if here < 3. {
        return false;
    }
    let near = (i.saturating_sub(BEFORE - 1).max(1)..(i + AFTER + 1).min(list.len())).filter(|j| *j != i);
    let most = near.map(step).fold(0f32, f32::max);
    // Dark scenes change little even at a cut, so a small jump counts when all else is still.
    if !(here > 7. && here > 2.5 * most || here > 8. * (most + 0.2)) {
        return false;
    }
    // A flash comes back to the same picture.
    let back = |a: usize, b: usize| list[a].difference(list[b]) < here * 0.35;
    !((1..=AFTER).any(|k| i + k < list.len() && back(i - 1, i + k)) || (2..BEFORE).any(|k| i >= k && back(i - k, i)))
}
