//! Improve every camera, every point and the lens together, so that points land where
//! they were seen. Points are worked out of the equations first, which leaves a narrow
//! band that grows only in line with the length of the shot.
use crate::geometry::{cross, slope, Cam};
use nalgebra::{Matrix3, Matrix6, SMatrix, SVector, Vector2, Vector3, Vector6};

/// Zoom is a line drawn through this many evenly spaced knots after the first picture.
pub const KNOTS: usize = 4;
/// How many numbers describe the lens: its length, its bend, its zoom at each knot, and its middle.
pub const LENS: usize = 4 + KNOTS;
/// Where the middle comes among them.
const MIDDLE: usize = 2 + KNOTS;

/// A small flaw a lens may have: its zoom at each knot, and how far its middle is off.
#[derive(Clone, Copy)]
pub struct Flaw {
    pub zoom: [f64; KNOTS],
    pub middle: [f64; 2],
}

/// A flaw to look for around, and how much each of its numbers weighs against the marks.
#[derive(Clone, Copy)]
pub struct Near {
    pub flaw: Flaw,
    pub weight: (f64, f64),
}

pub struct Seen {
    pub cam: usize,
    pub at: (f64, f64),
}
pub struct Problem {
    /// In the order they were filmed. The first one stays where it is.
    pub cams: Vec<Cam>,
    pub points: Vec<Vector3<f64>>,
    /// For each point, the cameras that saw it, in order.
    pub seen: Vec<Vec<Seen>>,
    pub f: f64,
    pub free_lens: bool,
    /// The lens a silent shot drifts to. See `pull`.
    pub lean: f64,
    /// How strongly the lens bends lines, and whether to look for it. See `straight`.
    pub bend: f64,
    pub free_bend: bool,
    /// How much longer the lens is at each knot than in the first picture, as a logarithm,
    /// and whether to look for that.
    pub zoom: [f64; KNOTS],
    pub free_zoom: bool,
    /// Where the middle of the lens is in the picture, as a share of `half`.
    pub middle: [f64; 2],
    /// Look for the zoom and the middle, but close to this flaw unless the marks say otherwise.
    pub near: Option<Near>,
    /// When each camera filmed, from 0 at the start of the shot to 1 at its end.
    pub when: Vec<f64>,
    /// Half the long side of the picture.
    pub half: f64,
    /// Pixels beyond which a sighting counts less and less.
    pub scale: f64,
}

/// Lower triangle of a matrix whose rows start at the first number that is not zero.
struct Band {
    first: Vec<usize>,
    rows: Vec<Vec<f64>>,
}
impl Band {
    fn add(&mut self, r: usize, c: usize, v: f64) {
        self.rows[r][c - self.first[r]] += v;
    }
    /// Cholesky in place.
    fn factor(&mut self) -> bool {
        for i in 0..self.rows.len() {
            let (done, rest) = self.rows.split_at_mut(i);
            let row = &mut rest[0];
            let fi = self.first[i];
            for j in fi..=i {
                let fj = self.first[j];
                let from = fi.max(fj);
                if j == i {
                    let sum: f64 = row[..j - fi].iter().map(|v| v * v).sum();
                    let v = row[j - fi] - sum;
                    if v <= 0. || !v.is_finite() {
                        return false;
                    }
                    row[j - fi] = v.sqrt();
                } else {
                    let other = &done[j];
                    let sum: f64 = row[from - fi..j - fi].iter().zip(&other[from - fj..j - fj]).map(|(a, b)| a * b).sum();
                    row[j - fi] = (row[j - fi] - sum) / other[j - fj];
                }
            }
        }
        true
    }
    fn solve(&self, b: &mut [f64]) {
        for i in 0..b.len() {
            let (f, row) = (self.first[i], &self.rows[i]);
            let sum: f64 = row[..i - f].iter().zip(&b[f..i]).map(|(a, x)| a * x).sum();
            b[i] = (b[i] - sum) / row[i - f];
        }
        for i in (0..b.len()).rev() {
            let (f, row) = (self.first[i], &self.rows[i]);
            b[i] /= row[i - f];
            let v = b[i];
            b[f..i].iter_mut().zip(row).for_each(|(x, a)| *x -= a * v);
        }
    }
}

/// Where a mark would be if the lens did not bend lines. The bend is the share by
/// which the picture must stretch at the middle of its short edges.
pub fn straight(q: (f64, f64), bend: f64, half: f64) -> (f64, f64) {
    let k = 1. + bend * (q.0 * q.0 + q.1 * q.1) / (half * half);
    (q.0 * k, q.1 * k)
}

struct Part {
    v: Matrix3<f64>,
    g: Vector3<f64>,
    /// How the point ties to each camera that saw it, and to the lens.
    w: Vec<SMatrix<f64, 6, 3>>,
    lens: SMatrix<f64, 3, LENS>,
}

struct Equations {
    u: Vec<Matrix6<f64>>,
    ug: Vec<Vector6<f64>>,
    ul: Vec<SMatrix<f64, 6, LENS>>,
    ll: SMatrix<f64, LENS, LENS>,
    lg: SVector<f64, LENS>,
    parts: Vec<Part>,
}

/// How much each knot counts at a moment of the shot.
fn knots(when: f64) -> [f64; KNOTS] {
    std::array::from_fn(|k| (1. - (when * KNOTS as f64 - (k + 1) as f64).abs()).max(0.))
}

impl Problem {
    /// Focal length of each camera.
    fn lenses(&self) -> Vec<f64> {
        self.when.iter().map(|t| self.f * knots(*t).iter().zip(&self.zoom).map(|(k, z)| k * z).sum::<f64>().exp()).collect()
    }

    pub fn cost(&self) -> f64 {
        let s2 = self.scale * self.scale;
        let f = &self.lenses();
        self.points.iter().zip(&self.seen).flat_map(|(x, seen)| {
            seen.iter().map(move |s| self.cams[s.cam].miss(f[s.cam], x, self.plain(s.at)).map_or(20., |e| (e.norm_squared() / s2).ln_1p()) * s2)
        }).sum::<f64>() + self.pull().powi(2) + self.tugs().iter().map(|t| (t.0 * t.1).powi(2)).sum::<f64>()
    }

    /// Where a mark would be through a lens that is straight and in the middle.
    fn plain(&self, q: (f64, f64)) -> (f64, f64) {
        let q = straight(q, self.bend, self.half);
        (q.0 - self.middle[0] * self.half, q.1 - self.middle[1] * self.half)
    }

    /// For each number after the bend, how much it weighs and how far it is from `near`.
    fn tugs(&self) -> [(f64, f64); KNOTS + 2] {
        let Some(n) = &self.near else { return [(0., 0.); KNOTS + 2] };
        std::array::from_fn(|k| match k.checked_sub(KNOTS) {
            None => (n.weight.0, self.zoom[k] - n.flaw.zoom[k]),
            Some(k) => (n.weight.1, self.middle[k] - n.flaw.middle[k]),
        })
    }

    /// A very weak wish for one lens, for shots that say nothing about it.
    fn pull(&self) -> f64 {
        if self.free_lens { 0.6 * (self.f / self.lean).ln() } else { 0. }
    }

    fn equations(&self) -> Equations {
        let n = self.cams.len();
        let mut q = Equations { u: vec![Matrix6::zeros(); n], ug: vec![Vector6::zeros(); n], ul: vec![SMatrix::zeros(); n], ll: SMatrix::zeros(), lg: SVector::zeros(), parts: Vec::with_capacity(self.points.len()) };
        let turns: Vec<Matrix3<f64>> = self.cams.iter().map(|c| *c.r.to_rotation_matrix().matrix()).collect();
        let lenses = self.lenses();
        for (x, seen) in self.points.iter().zip(&self.seen) {
            let mut p = Part { v: Matrix3::zeros(), g: Vector3::zeros(), w: Vec::with_capacity(seen.len()), lens: SMatrix::zeros() };
            for s in seen {
                let c = self.cams[s.cam].see(x);
                if c.z <= 1e-6 {
                    p.w.push(SMatrix::zeros());
                    continue;
                }
                let l = Vector2::new(c.x / c.z, c.y / c.z);
                let q0 = self.plain(s.at);
                let f = lenses[s.cam];
                let e = l * f - Vector2::new(q0.0, q0.1);
                let w = 1. / (1. + e.norm_squared() / (self.scale * self.scale));
                let d = slope(f, &c);
                let mut a = SMatrix::<f64, 2, 6>::zeros();
                a.fixed_view_mut::<2, 3>(0, 0).copy_from(&(-d * cross(&c)));
                a.fixed_view_mut::<2, 3>(0, 3).copy_from(&d);
                let b = d * turns[s.cam];
                let (aw, bw) = (a.transpose() * w, b.transpose() * w);
                q.u[s.cam] += aw * a;
                q.ug[s.cam] += aw * e;
                p.v += bw * b;
                p.g += bw * e;
                p.w.push(aw * b);
                let r2 = (s.at.0 * s.at.0 + s.at.1 * s.at.1) / (self.half * self.half);
                let zoom = knots(self.when[s.cam]);
                let l = SMatrix::<f64, 2, LENS>::from_fn(|r, k| match k {
                    0 => l[r] * f / self.f,
                    1 => -r2 * if r == 0 { s.at.0 } else { s.at.1 },
                    _ if k < MIDDLE => l[r] * f * zoom[k - 2],
                    _ => if r == k - MIDDLE { self.half } else { 0. },
                });
                q.ul[s.cam] += aw * l;
                q.ll += l.transpose() * l * w;
                q.lg += l.transpose() * e * w;
                p.lens += bw * l;
            }
            q.parts.push(p);
        }
        if self.free_lens {
            q.ll[(0, 0)] += (0.6 / self.f).powi(2);
            q.lg[0] += 0.6 / self.f * self.pull();
        }
        for (k, (weight, off)) in self.tugs().into_iter().enumerate() {
            q.ll[(k + 2, k + 2)] += weight * weight;
            q.lg[k + 2] += weight * weight * off;
        }
        q
    }

    /// The equations with points removed: cameras after the first, then the lens.
    fn reduce(&self, q: &Equations, damp: f64) -> Option<(Band, Vec<f64>, Vec<Matrix3<f64>>)> {
        let n = self.cams.len() - 1;
        let mut low: Vec<usize> = (0..n).collect();
        for seen in &self.seen {
            let Some(a) = seen.iter().map(|s| s.cam).find(|c| *c > 0) else { continue };
            for s in seen.iter().filter(|s| s.cam > 0) {
                low[s.cam - 1] = low[s.cam - 1].min(a - 1);
            }
        }
        let mut first: Vec<usize> = (0..6 * n).map(|r| low[r / 6] * 6).collect();
        first.extend([0; LENS]);
        let rows = first.iter().enumerate().map(|(r, f)| vec![0.; r + 1 - f]).collect();
        let mut s = Band { first, rows };
        let mut b = vec![0.; 6 * n + LENS];
        for c in 0..n {
            for i in 0..6 {
                for j in 0..=i {
                    s.add(6 * c + i, 6 * c + j, q.u[c + 1][(i, j)]);
                }
                s.add(6 * c + i, 6 * c + i, q.u[c + 1][(i, i)] * damp + 1e-9);
                b[6 * c + i] -= q.ug[c + 1][i];
                for l in 0..LENS {
                    s.add(6 * n + l, 6 * c + i, q.ul[c + 1][(i, l)]);
                }
            }
        }
        for l in 0..LENS {
            let free = match l {
                0 => self.free_lens,
                1 => self.free_bend,
                _ => self.near.is_some() || (self.free_zoom && l < MIDDLE),
            };
            // What is not free is held by an immovable weight.
            s.add(6 * n + l, 6 * n + l, q.ll[(l, l)] * (1. + damp) + if free { 0. } else { 1e18 });
            b[6 * n + l] -= q.lg[l];
            for k in 0..l {
                s.add(6 * n + l, 6 * n + k, q.ll[(l, k)]);
            }
        }
        let mut inverses = Vec::with_capacity(q.parts.len());
        for (p, seen) in q.parts.iter().zip(&self.seen) {
            let mut v = p.v;
            for k in 0..3 {
                v[(k, k)] = v[(k, k)] * (1. + damp) + 1e-12;
            }
            let v = v.try_inverse()?;
            for (i, a) in seen.iter().enumerate().filter(|a| a.1.cam > 0) {
                let y = p.w[i] * v;
                let (ra, g) = (6 * (a.cam - 1), y * p.g);
                for k in 0..6 {
                    b[ra + k] += g[k];
                }
                for (j, c) in seen[..=i].iter().enumerate().filter(|c| c.1.cam > 0) {
                    let m = y * p.w[j].transpose();
                    let rc = 6 * (c.cam - 1);
                    for r in 0..6 {
                        for k in 0..if ra == rc { r + 1 } else { 6 } {
                            s.add(ra + r, rc + k, -m[(r, k)]);
                        }
                    }
                }
                let l = y * p.lens;
                for k in 0..6 {
                    for r in 0..LENS {
                        s.add(6 * n + r, ra + k, -l[(k, r)]);
                    }
                }
            }
            let l = p.lens.transpose() * v;
            let (m, g) = (l * p.lens, l * p.g);
            for r in 0..LENS {
                for k in 0..=r {
                    s.add(6 * n + r, 6 * n + k, -m[(r, k)]);
                }
                b[6 * n + r] += g[r];
            }
            inverses.push(v);
        }
        Some((s, b, inverses))
    }

    pub fn improve(&mut self, rounds: usize) {
        if self.cams.len() < 2 || self.points.is_empty() {
            return;
        }
        let mut now = self.cost();
        let (mut damp, mut q) = (1e-4, self.equations());
        for _ in 0..rounds {
            let Some((mut s, mut b, v)) = self.reduce(&q, damp).filter(|_| damp < 1e8) else { break };
            if !s.factor() {
                damp = damp.max(1e-6) * 10.;
                continue;
            }
            s.solve(&mut b);
            let n = self.cams.len() - 1;
            let step = |c: usize| Vector6::from_column_slice(&b[6 * (c - 1)..6 * c]);
            let lens = SVector::<f64, LENS>::from_column_slice(&b[6 * n..]);
            let old = (self.cams.clone(), self.points.clone(), self.f, self.bend, self.zoom, self.middle);
            for c in 1..=n {
                self.cams[c] = self.cams[c].moved(&step(c));
            }
            for (i, p) in q.parts.iter().enumerate() {
                let mut g = p.g + p.lens * lens;
                for (s, w) in self.seen[i].iter().zip(&p.w).filter(|s| s.0.cam > 0) {
                    g += w.transpose() * step(s.cam);
                }
                self.points[i] -= v[i] * g;
            }
            self.f = (self.f + lens[0]).clamp(old.2 * 0.7, old.2 * 1.4);
            self.bend = (self.bend + lens[1]).clamp(-0.6, 0.6);
            self.zoom.iter_mut().zip(lens.iter().skip(2)).for_each(|(z, d)| *z = (*z + d.clamp(-0.3, 0.3)).clamp(-3., 3.));
            self.middle.iter_mut().zip(lens.iter().skip(MIDDLE)).for_each(|(m, d)| *m = (*m + d).clamp(-1., 1.));
            let then = self.cost();
            if then < now {
                let gain = now - then;
                now = then;
                damp = (damp * 0.2).max(1e-9);
                // A flaw can hide where the fit hardly changes, so go on for longer there.
                if gain < if self.near.is_some() { 1e-9 } else { 1e-6 } * now {
                    break;
                }
                q = self.equations();
            } else {
                (self.cams, self.points, self.f, self.bend, self.zoom, self.middle) = old;
                damp *= 8.;
            }
        }
    }

    /// How sure the shot is about each number of the lens: one standard deviation, the
    /// length as a share of itself.
    pub fn doubt(&self) -> [f64; LENS] {
        let count: usize = self.seen.iter().map(|s| s.len()).sum();
        let spread = (self.cost() / (2 * count).max(1) as f64).sqrt();
        let Some((mut s, mut b, _)) = self.reduce(&self.equations(), 1e-9) else { return [1.; LENS] };
        if !s.factor() {
            return [1.; LENS];
        }
        let from = b.len() - LENS;
        std::array::from_fn(|l| {
            b.iter_mut().for_each(|v| *v = 0.);
            b[from + l] = 1.;
            s.solve(&mut b);
            (b[from + l].max(0.).sqrt() * spread / if l == 0 { self.f } else { 1. }).min(1.)
        })
    }
}
