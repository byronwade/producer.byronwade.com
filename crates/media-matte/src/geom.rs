//! Plane transforms and fitting them to matched points.
pub type P = [f64; 2];

/// A 3 by 3 plane transform, row by row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat(pub [f64; 9]);

impl Mat {
    pub const ONE: Mat = Mat([1., 0., 0., 0., 1., 0., 0., 0., 1.]);
    pub fn shift(x: f64, y: f64) -> Mat {
        Mat([1., 0., x, 0., 1., y, 0., 0., 1.])
    }
    pub fn scale(x: f64, y: f64) -> Mat {
        Mat([x, 0., 0., 0., y, 0., 0., 0., 1.])
    }
    /// `self` after `first`.
    pub fn after(&self, first: &Mat) -> Mat {
        let (a, b) = (&self.0, &first.0);
        let mut m = [0.; 9];
        for (i, v) in m.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i / 3 * 3 + k] * b[k * 3 + i % 3]).sum();
        }
        Mat(m.map(|v| v / m[8]))
    }
    pub fn at(&self, p: P) -> P {
        let m = &self.0;
        let w = m[6] * p[0] + m[7] * p[1] + m[8];
        [(m[0] * p[0] + m[1] * p[1] + m[2]) / w, (m[3] * p[0] + m[4] * p[1] + m[5]) / w]
    }
    pub fn back(&self) -> Mat {
        let m = &self.0;
        let c = |a: usize, b: usize, c: usize, d: usize| m[a] * m[d] - m[b] * m[c];
        let r = [
            c(4, 5, 7, 8), -c(1, 2, 7, 8), c(1, 2, 4, 5),
            -c(3, 5, 6, 8), c(0, 2, 6, 8), -c(0, 2, 3, 5),
            c(3, 4, 6, 7), -c(0, 1, 6, 7), c(0, 1, 3, 4),
        ];
        Mat(r.map(|v| v / r[8]))
    }
    /// How much area grows at a point.
    pub fn growth(&self, p: P) -> f64 {
        let (o, x, y) = (self.at(p), self.at([p[0] + 1., p[1]]), self.at([p[0], p[1] + 1.]));
        ((x[0] - o[0]) * (y[1] - o[1]) - (x[1] - o[1]) * (y[0] - o[0])).abs()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Model {
    Position,
    Scale,
    Rotation,
    All,
    Perspective,
}

impl Model {
    pub fn needs(self) -> usize {
        match self {
            Model::Position => 1,
            Model::Perspective => 4,
            _ => 2,
        }
    }
}

/// Least squares by elimination. None when the points do not pin the answer down.
fn solve<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for i in 0..N {
        let p = (i..N).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs()))?;
        a.swap(i, p);
        b.swap(i, p);
        if a[i][i].abs() < 1e-9 {
            return None;
        }
        for r in i + 1..N {
            let k = a[r][i] / a[i][i];
            let row = a[i];
            for (x, y) in a[r][i..].iter_mut().zip(&row[i..]) {
                *x -= k * y;
            }
            b[r] -= k * b[i];
        }
    }
    for i in (0..N).rev() {
        let s: f64 = (i + 1..N).map(|c| a[i][c] * b[c]).sum();
        b[i] = (b[i] - s) / a[i][i];
    }
    Some(b)
}

/// The transform of this kind that best carries each first point onto its second.
pub fn fit(model: Model, pairs: &[(P, P)]) -> Option<Mat> {
    let n = pairs.len() as f64;
    if pairs.len() < model.needs() {
        return None;
    }
    let (mut c, mut d) = ([0.; 2], [0.; 2]);
    for (p, q) in pairs {
        for k in 0..2 {
            c[k] += p[k] / n;
            d[k] += q[k] / n;
        }
    }
    if model == Model::Position {
        return Some(Mat::shift(d[0] - c[0], d[1] - c[1]));
    }
    let (mut size, mut dot, mut cross, mut far) = (0., 0., 0., 0.);
    for (p, q) in pairs {
        let (x, y, u, v) = (p[0] - c[0], p[1] - c[1], q[0] - d[0], q[1] - d[1]);
        size += x * x + y * y;
        far += u * u + v * v;
        dot += x * u + y * v;
        cross += x * v - y * u;
    }
    if size < 1e-6 || far < 1e-6 {
        return None;
    }
    if model == Model::Perspective {
        let (s, t) = ((size / n).sqrt(), (far / n).sqrt());
        let (mut a, mut b) = ([[0.; 8]; 8], [0.; 8]);
        for (p, q) in pairs {
            let (x, y, u, v) = ((p[0] - c[0]) / s, (p[1] - c[1]) / s, (q[0] - d[0]) / t, (q[1] - d[1]) / t);
            for (row, right) in [([x, y, 1., 0., 0., 0., -u * x, -u * y], u), ([0., 0., 0., x, y, 1., -v * x, -v * y], v)] {
                for i in 0..8 {
                    for j in 0..8 {
                        a[i][j] += row[i] * row[j];
                    }
                    b[i] += row[i] * right;
                }
            }
        }
        let h = solve(a, b)?;
        let near = Mat::scale(1. / s, 1. / s).after(&Mat::shift(-c[0], -c[1]));
        let away = Mat::shift(d[0], d[1]).after(&Mat::scale(t, t));
        return Some(away.after(&Mat([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.])).after(&near));
    }
    let (cos, sin) = match model {
        Model::Scale => (dot / size, 0.),
        Model::Rotation => {
            let r = dot.hypot(cross);
            (dot / r, cross / r)
        }
        _ => (dot / size, cross / size),
    };
    Some(Mat([cos, -sin, d[0] - cos * c[0] + sin * c[1], sin, cos, d[1] - sin * c[0] - cos * c[1], 0., 0., 1.]))
}

/// A small repeatable random source, so a job gives the same answer every time.
pub struct Dice(pub u64);
impl Dice {
    pub fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % below
    }
}

/// Fit while ignoring pairs that disagree. Returns which pairs agree within `slack`.
pub fn fit_most(model: Model, pairs: &[(P, P)], slack: f64) -> Option<(Mat, Vec<bool>)> {
    let need = model.needs();
    if pairs.len() < need {
        return None;
    }
    let miss = |m: &Mat, (p, q): &(P, P)| {
        let r = m.at(*p);
        (r[0] - q[0]).powi(2) + (r[1] - q[1]).powi(2)
    };
    let limit = slack * slack;
    let cost = |m: &Mat| pairs.iter().map(|x| miss(m, x).min(limit)).sum::<f64>();
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let mut best: Option<(f64, Mat)> = None;
    let tries = if need == 1 { pairs.len() } else { 60 * need };
    for t in 0..tries {
        let pick: [usize; 4] = std::array::from_fn(|i| match need {
            1 => t,
            _ if i < need => dice.next(pairs.len()),
            _ => 0,
        });
        if (1..need).any(|i| pick[..i].contains(&pick[i])) {
            continue;
        }
        let few: Vec<_> = pick[..need].iter().map(|i| pairs[*i]).collect();
        if let Some(m) = fit(model, &few) {
            let c = cost(&m);
            if c.is_finite() && best.is_none_or(|b| c < b.0) {
                best = Some((c, m));
            }
        }
    }
    let mut m = best?.1;
    for _ in 0..4 {
        let good: Vec<_> = pairs.iter().filter(|x| miss(&m, x) < limit).copied().collect();
        m = fit(model, &good)?;
    }
    Some((m, pairs.iter().map(|x| miss(&m, x) < limit).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_every_model_through_wrong_pairs() {
        let turn = Mat([0.9, -0.3, 12., 0.3, 0.9, -7., 0., 0., 1.]);
        let tilt = Mat([1.1, 0.05, 4., -0.04, 0.95, 3., 2e-4, -3e-4, 1.]);
        let cases = [
            (Model::Position, Mat::shift(5., -3.)),
            (Model::Scale, Mat([1.2, 0., 3., 0., 1.2, 1., 0., 0., 1.])),
            (Model::Rotation, Mat([0.8, -0.6, 3., 0.6, 0.8, 1., 0., 0., 1.])),
            (Model::All, turn),
            (Model::Perspective, tilt),
        ];
        for (model, truth) in cases {
            let pairs: Vec<_> = (0..60).map(|i| {
                let p = [(i * 37 % 200) as f64, (i * 53 % 150) as f64];
                let q = truth.at(p);
                (p, if i % 3 == 0 { [q[0] + 30., q[1] + (i % 7) as f64 * 9.] } else { q })
            }).collect();
            let (m, good) = fit_most(model, &pairs, 1.).unwrap();
            assert_eq!(good.iter().filter(|g| **g).count(), 40, "{model:?}");
            for p in [[0., 0.], [200., 150.]] {
                let (a, b) = (m.at(p), truth.at(p));
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6, "{model:?} {a:?} {b:?}");
                let r = m.back().at(a);
                assert!((r[0] - p[0]).hypot(r[1] - p[1]) < 1e-6);
            }
        }
    }
}
