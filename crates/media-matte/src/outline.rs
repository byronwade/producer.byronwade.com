//! Tracing a matte back into an editable path.
use crate::{geom::P, shape::{self, Path}};
use std::collections::HashMap;

/// The edge between two neighboring pixels: across, down, and whether it stands upright.
type Side = (isize, isize, bool);

/// The outline of the largest piece, at half strength, with `points` corners evenly spaced.
pub fn trace(alpha: &[f32], w: usize, points: usize) -> Option<Path> {
    let h = alpha.len() / w;
    // Outside the picture counts as empty, so shapes that touch the rim still close.
    let at = |x: isize, y: isize| if x < 0 || y < 0 || x >= w as isize || y >= h as isize { 0. } else { alpha[y as usize * w + x as usize] };
    let rows: Vec<isize> = (0..h).filter(|y| alpha[y * w..(y + 1) * w].iter().any(|a| *a >= 0.5)).map(|y| y as isize).collect();
    let (top, bottom) = (*rows.first()?, *rows.last()?);
    // Every crossing of an edge between two pixels leads to the next one, object on the right.
    let mut next: HashMap<Side, (Side, P)> = HashMap::new();
    for y in top - 1..=bottom {
        for x in -1..w as isize {
            let c = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
            let on = c.map(|v| v >= 0.5);
            if on == [true; 4] || on == [false; 4] {
                continue;
            }
            let edges = [(x, y, false), (x + 1, y, true), (x, y + 1, false), (x, y, true)];
            let place = |e: usize| {
                let (a, b) = (c[e], c[(e + 1) % 4]);
                let t = ((0.5 - a) / (b - a)) as f64;
                let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
                [[x + t, y], [x + 1., y + t], [x + 1. - t, y + 1.], [x, y + 1. - t]][e]
            };
            for e in 0..4 {
                // Enter where the way around the square goes from empty to object, leave at the next change back.
                if !on[e] && on[(e + 1) % 4] {
                    let out = (1..4).map(|k| (e + k) % 4).find(|k| on[*k] && !on[(k + 1) % 4])?;
                    next.insert(edges[out], (edges[e], place(out)));
                }
            }
        }
    }
    let mut starts: Vec<_> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut best: (f64, Vec<P>) = (0., vec![]);
    for s in starts {
        let mut loop_ = Vec::new();
        let mut k = s;
        while let Some((to, p)) = next.remove(&k) {
            loop_.push(p);
            k = to;
        }
        let size = (0..loop_.len()).map(|i| {
            let (a, b) = (loop_[i], loop_[(i + 1) % loop_.len()]);
            (a[0] * b[1] - a[1] * b[0]) / 2.
        }).sum::<f64>().abs();
        if size > best.0 {
            best = (size, loop_);
        }
    }
    (best.0 > 4.).then(|| even(&best.1, points))
}

/// Evenly spaced corners joined by smooth curves.
fn even(line: &[P], points: usize) -> Path {
    let n = line.len();
    let far = |i: usize| (line[(i + 1) % n][0] - line[i][0]).hypot(line[(i + 1) % n][1] - line[i][1]);
    let total: f64 = (0..n).map(far).sum();
    let mut out = Vec::with_capacity(points);
    let (mut i, mut gone) = (0, 0.);
    for k in 0..points {
        let want = total * k as f64 / points as f64;
        while i + 1 < n && gone + far(i) < want {
            gone += far(i);
            i += 1;
        }
        let t = ((want - gone) / far(i).max(1e-9)).clamp(0., 1.);
        let (a, b) = (line[i], line[(i + 1) % n]);
        out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
    }
    curve(&out)
}

fn curve(p: &[P]) -> Path {
    let n = p.len();
    (0..n).flat_map(|i| {
        let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
        let s = [(c[0] - a[0]) / 6., (c[1] - a[1]) / 6.];
        [[b[0] - s[0], b[1] - s[1]], b, [b[0] + s[0], b[1] + s[1]]]
    }).collect()
}

/// Start the path at the corner that lies closest to the last frame's first corner, so frames can be blended.
pub fn line_up(path: &mut Path, before: &[P]) {
    let n = path.len() / 3;
    let (c, d) = (shape::center(path), shape::center(before));
    let cost = |s: usize| (0..n).map(|i| {
        let (p, q) = (path[(i + s) % n * 3 + 1], before[i * 3 + 1]);
        (p[0] - c[0] - q[0] + d[0]).powi(2) + (p[1] - c[1] - q[1] + d[1]).powi(2)
    }).sum::<f64>();
    let best = (0..n).map(|s| (cost(s), s)).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(0, |b| b.1);
    path.rotate_left(best * 3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{draw, Edge};

    #[test]
    fn a_traced_matte_draws_the_same_matte() {
        let circle: Vec<P> = (0..200).map(|i| { let a = i as f64 * std::f64::consts::TAU / 200.; [150. + 80. * a.cos(), 90. + 60. * a.sin()] }).collect();
        let (mut a, mut b) = (vec![0f32; 300 * 160], vec![0f32; 300 * 160]);
        draw(&circle, Edge::HARD, 300, 160, &mut a);
        let path = trace(&a, 300, 48).unwrap();
        draw(&shape::flatten(&path), Edge::HARD, 300, 160, &mut b);
        let off: f32 = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum();
        assert!(off / a.iter().sum::<f32>() < 0.004, "{off}");
        assert_eq!(trace(&vec![0.; 100], 10, 48), None);
    }
}
