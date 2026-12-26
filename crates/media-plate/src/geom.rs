//! Flat movements between two pictures, and fitting them to matched points.

/// A 3 by 3 map of the plane. Whole numbers are the middles of pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Map(pub [f64; 9]);

impl Map {
    pub const STILL: Map = Map([1., 0., 0., 0., 1., 0., 0., 0., 1.]);

    pub fn at(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.0;
        let w = m[6] * x + m[7] * y + m[8];
        ((m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w)
    }
    /// This movement after `first`.
    pub fn after(&self, first: &Map) -> Map {
        let (a, b) = (&self.0, &first.0);
        let mut m = [0.; 9];
        for (i, v) in m.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum();
        }
        Map(m).even()
    }
    pub fn back(&self) -> Map {
        let m = &self.0;
        let c = |a: usize, b: usize, c: usize, d: usize| m[a] * m[b] - m[c] * m[d];
        Map([c(4, 8, 5, 7), c(2, 7, 1, 8), c(1, 5, 2, 4), c(5, 6, 3, 8), c(0, 8, 2, 6), c(2, 3, 0, 5), c(3, 7, 4, 6), c(1, 6, 0, 7), c(0, 4, 1, 3)]).even()
    }
    fn even(self) -> Map {
        let k = self.0[8];
        Map(self.0.map(|v| v / k))
    }
    /// The same movement in a picture `by` times the size.
    pub fn resized(&self, by: f64) -> Map {
        let c = (by - 1.) / 2.;
        Map([by, 0., c, 0., by, c, 0., 0., 1.]).after(self).after(&Map([1. / by, 0., -c / by, 0., 1. / by, -c / by, 0., 0., 1.]))
    }
    /// How much larger things become around this point.
    pub fn scale(&self, x: f64, y: f64) -> f64 {
        let (o, a, b) = (self.at(x, y), self.at(x + 1., y), self.at(x, y + 1.));
        ((a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)).abs().sqrt()
    }
    /// The straight-line version around a point: value, and change along x and y.
    pub fn slope(&self, x: f64, y: f64) -> [f64; 4] {
        let (o, a, b) = (self.at(x, y), self.at(x + 1., y), self.at(x, y + 1.));
        [a.0 - o.0, b.0 - o.0, a.1 - o.1, b.1 - o.1]
    }
    pub fn sane(&self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }
}

/// Solve A x = b for a small symmetric matrix kept in full. None when it has no clear answer.
pub fn solve<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for i in 0..N {
        let p = (i..N).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs()))?;
        a.swap(i, p);
        b.swap(i, p);
        if a[i][i].abs() < 1e-12 {
            return None;
        }
        for r in i + 1..N {
            let k = a[r][i] / a[i][i];
            let row = a[i];
            (i..N).for_each(|c| a[r][c] -= k * row[c]);
            b[r] -= k * b[i];
        }
    }
    let mut x = [0.; N];
    for i in (0..N).rev() {
        x[i] = (b[i] - (i + 1..N).map(|c| a[i][c] * x[c]).sum::<f64>()) / a[i][i];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub from: (f64, f64),
    pub to: (f64, f64),
}

fn off(m: &Map, p: &Pair) -> f64 {
    let (x, y) = m.at(p.from.0, p.from.1);
    (x - p.to.0).hypot(y - p.to.1)
}

/// Turn, scale and shift.
fn simple(list: &[(&Pair, f64)]) -> Option<Map> {
    let n: f64 = list.iter().map(|p| p.1).sum();
    let mean = |f: fn(&Pair) -> f64| list.iter().map(|(p, w)| f(p) * w).sum::<f64>() / n;
    let (fx, fy, tx, ty) = (mean(|p| p.from.0), mean(|p| p.from.1), mean(|p| p.to.0), mean(|p| p.to.1));
    let (mut a, mut b, mut s) = (0., 0., 0.);
    for (p, w) in list {
        let (u, v, x, y) = (p.from.0 - fx, p.from.1 - fy, p.to.0 - tx, p.to.1 - ty);
        a += w * (u * x + v * y);
        b += w * (u * y - v * x);
        s += w * (u * u + v * v);
    }
    let (a, b) = (a / s, b / s);
    let m = Map([a, -b, tx - a * fx + b * fy, b, a, ty - b * fx - a * fy, 0., 0., 1.]);
    (s > 1. && m.sane()).then_some(m)
}

/// Any flat movement, with a slight pull toward none of the bend and tilt that few points cannot fix.
fn full(list: &[(&Pair, f64)], size: f64) -> Option<Map> {
    let n: f64 = list.iter().map(|p| p.1).sum();
    let mean = |f: fn(&Pair) -> f64| list.iter().map(|(p, w)| f(p) * w).sum::<f64>() / n;
    let (fx, fy, tx, ty) = (mean(|p| p.from.0), mean(|p| p.from.1), mean(|p| p.to.0), mean(|p| p.to.1));
    let (mut a, mut b) = ([[0.; 8]; 8], [0.; 8]);
    for (p, w) in list {
        let (u, v, x, y) = ((p.from.0 - fx) / size, (p.from.1 - fy) / size, (p.to.0 - tx) / size, (p.to.1 - ty) / size);
        for (row, goal) in [([u, v, 1., 0., 0., 0., -u * x, -v * x], x), ([0., 0., 0., u, v, 1., -u * y, -v * y], y)] {
            for i in 0..8 {
                (0..8).for_each(|j| a[i][j] += w * row[i] * row[j]);
                b[i] += w * row[i] * goal;
            }
        }
    }
    a[6][6] += n * 1e-4;
    a[7][7] += n * 1e-4;
    let h = solve(a, b)?;
    let m = Map([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.]);
    let out = Map([size, 0., tx, 0., size, ty, 0., 0., 1.]).after(&m).after(&Map([1. / size, 0., -fx / size, 0., 1. / size, -fy / size, 0., 0., 1.]));
    out.sane().then_some(out)
}

/// The movement most pairs agree on, and the share that does.
pub fn agree(list: &[Pair], size: f64) -> Option<(Map, f64)> {
    if list.len() < 8 {
        return None;
    }
    // A fixed sequence, so the same video always gives the same answer.
    let mut seed = 0x2545_f491u32;
    let mut pick = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % list.len()
    };
    let mut best = (0, Map::STILL);
    for _ in 0..200 {
        let (p, q) = (&list[pick()], &list[pick()]);
        if (p.from.0 - q.from.0).hypot(p.from.1 - q.from.1) < 20. {
            continue;
        }
        let Some(m) = simple(&[(p, 1.), (q, 1.)]) else { continue };
        let votes = list.iter().filter(|p| off(&m, p) < 2.5).count();
        if votes > best.0 {
            best = (votes, m);
        }
    }
    if best.0 < 8 || best.0 * 10 < list.len() * 3 {
        return None;
    }
    let mut m = best.1;
    for round in 0..6 {
        let mut near: Vec<f64> = list.iter().map(|p| off(&m, p)).filter(|d| *d < 3.).collect();
        if near.len() < 8 {
            return None;
        }
        near.sort_by(f64::total_cmp);
        let limit = if round == 0 { 3. } else { (near[near.len() / 2] * 4.).clamp(0.3, 3.) };
        let used: Vec<(&Pair, f64)> = list.iter().filter_map(|p| Some((p, (1. - (off(&m, p) / limit).powi(2)).max(0.).powi(2))).filter(|p| p.1 > 0.)).collect();
        m = if used.len() >= 20 { full(&used, size)? } else { simple(&used)? };
    }
    let share = list.iter().filter(|p| off(&m, p) < 1.5).count() as f64 / list.len() as f64;
    (m.sane() && (0.5..2.).contains(&m.scale(list[0].from.0, list[0].from.1))).then_some((m, share))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tilted_view_is_found_among_wrong_pairs() {
        let truth = Map([1.02, 0.01, 12., -0.015, 0.99, -7., 2e-5, -1e-5, 1.]);
        let mut list: Vec<Pair> = (0..200).map(|i| ((i % 20) as f64 * 45., (i / 20) as f64 * 50.)).map(|p| Pair { from: p, to: truth.at(p.0, p.1) }).collect();
        for p in list.iter_mut().step_by(3) {
            p.to.0 += 30.;
        }
        let (m, share) = agree(&list, 400.).unwrap();
        assert!((0.6..0.7).contains(&share));
        let (a, b) = (m.at(700., 400.), truth.at(700., 400.));
        assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.05, "{a:?} {b:?}");
        let (x, y) = truth.back().after(&truth).at(300., 200.);
        assert!((x - 300.).abs() < 1e-6 && (y - 200.).abs() < 1e-6);
        // A picture of half the size: pixel middles move by half a pixel.
        let half = truth.resized(0.5).at((301. - 0.5) / 2., (201. - 0.5) / 2.);
        let whole = truth.at(301., 201.);
        assert!((half.0 - (whole.0 - 0.5) / 2.).abs() < 1e-6 && (half.1 - (whole.1 - 0.5) / 2.).abs() < 1e-6);
    }
}
