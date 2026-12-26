//! One camera, two cameras, and points seen by several. Cameras look along +z with y
//! down, and picture positions are pixels from the middle of the frame.
use nalgebra::{Matrix3, Matrix6, SMatrix, SVector, UnitQuaternion, Vector2, Vector3, Vector6};

pub type Pair = ((f64, f64), (f64, f64));

#[derive(Clone, Copy, Debug)]
pub struct Cam {
    pub r: UnitQuaternion<f64>,
    pub t: Vector3<f64>,
}
impl Cam {
    pub fn home() -> Cam {
        Cam { r: UnitQuaternion::identity(), t: Vector3::zeros() }
    }
    pub fn see(&self, p: &Vector3<f64>) -> Vector3<f64> {
        self.r * p + self.t
    }
    pub fn center(&self) -> Vector3<f64> {
        -(self.r.inverse() * self.t)
    }
    /// Direction, in the world, of the ray through a picture position.
    pub fn ray(&self, f: f64, q: (f64, f64)) -> Vector3<f64> {
        (self.r.inverse() * Vector3::new(q.0 / f, q.1 / f, 1.)).normalize()
    }
    pub fn moved(&self, d: &Vector6<f64>) -> Cam {
        let turn = UnitQuaternion::from_scaled_axis(Vector3::new(d[0], d[1], d[2]));
        Cam { r: UnitQuaternion::new_normalize((turn * self.r).into_inner()), t: turn * self.t + Vector3::new(d[3], d[4], d[5]) }
    }
    /// How far a point lands from where it was seen, in pixels. Behind the camera is None.
    pub fn miss(&self, f: f64, p: &Vector3<f64>, q: (f64, f64)) -> Option<Vector2<f64>> {
        let c = self.see(p);
        (c.z > 1e-6).then(|| Vector2::new(f * c.x / c.z - q.0, f * c.y / c.z - q.1))
    }
    /// A camera part way between two.
    pub fn between(a: &Cam, b: &Cam, k: f64) -> Cam {
        let r = a.r.try_slerp(&b.r, k, 1e-9).unwrap_or(a.r);
        Cam { r, t: -(r * a.center().lerp(&b.center(), k)) }
    }
}

pub fn median(list: &mut [f64]) -> f64 {
    if list.is_empty() {
        return 0.;
    }
    let k = list.len() / 2;
    *list.select_nth_unstable_by(k, f64::total_cmp).1
}

pub fn cross(v: &Vector3<f64>) -> Matrix3<f64> {
    v.cross_matrix()
}

/// How a camera view changes a point's picture position: by the point as seen.
pub fn slope(f: f64, c: &Vector3<f64>) -> SMatrix<f64, 2, 3> {
    let z = 1. / c.z;
    SMatrix::<f64, 2, 3>::new(f * z, 0., -f * c.x * z * z, 0., f * z, -f * c.y * z * z)
}

/// A turn on the spot, with a zoom, that best takes one picture to another.
/// Returns how far each mark is from obeying it, in pixels.
pub fn turn_only(pairs: &[Pair], f: f64) -> (UnitQuaternion<f64>, Vec<f64>) {
    let mut dx: Vec<f64> = pairs.iter().map(|p| p.1 .0 - p.0 .0).collect();
    let mut dy: Vec<f64> = pairs.iter().map(|p| p.1 .1 - p.0 .1).collect();
    let mut r = UnitQuaternion::from_scaled_axis(Vector3::new(-median(&mut dy) / f, median(&mut dx) / f, 0.));
    let mut zoom = 1f64;
    let miss = |r: &UnitQuaternion<f64>, zoom: f64, p: &Pair| {
        let c = r * Vector3::new(p.0 .0 / f, p.0 .1 / f, 1.);
        let z = c.z.max(1e-3);
        (c, Vector2::new(f * zoom * c.x / z - p.1 .0, f * zoom * c.y / z - p.1 .1))
    };
    let mut size: Vec<f64> = pairs.iter().map(|p| miss(&r, zoom, p).1.norm()).collect();
    for _ in 0..12 {
        let scale = (median(&mut size.clone()) * 1.5).max(0.3);
        let (mut h, mut g) = (SMatrix::<f64, 4, 4>::identity() * 1e-6, SVector::<f64, 4>::zeros());
        for (p, s) in pairs.iter().zip(&size) {
            let w = 1. / (1. + (s / scale).powi(2)).powi(2);
            let (c, e) = miss(&r, zoom, p);
            let turn = -slope(f * zoom, &c) * cross(&c);
            let mut j = SMatrix::<f64, 2, 4>::zeros();
            j.fixed_view_mut::<2, 3>(0, 0).copy_from(&turn);
            j[(0, 3)] = f * zoom * c.x / c.z;
            j[(1, 3)] = f * zoom * c.y / c.z;
            h += j.transpose() * j * w;
            g += j.transpose() * e * w;
        }
        let Some(d) = h.cholesky().map(|c| -c.solve(&g)) else { break };
        r = UnitQuaternion::from_scaled_axis(Vector3::new(d[0], d[1], d[2])) * r;
        zoom *= d[3].clamp(-0.3, 0.3).exp();
        size = pairs.iter().map(|p| miss(&r, zoom, p).1.norm()).collect();
        if d.norm() < 1e-8 {
            break;
        }
    }
    (r, size)
}

/// Small repeatable random numbers, so the same shot always gives the same answer.
pub struct Dice(pub u64);
impl Dice {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    pub fn unit(&mut self) -> f64 {
        self.below(1 << 30) as f64 / (1u64 << 30) as f64
    }
}

fn beside(t: &Vector3<f64>) -> (Vector3<f64>, Vector3<f64>) {
    let a = if t.x.abs() < 0.7 { Vector3::x() } else { Vector3::y() };
    let u = t.cross(&a).normalize();
    (u, t.cross(&u))
}

/// Distance of a mark from the line it should lie on, in pixels, and how that
/// changes with the turn and the direction of travel.
fn off_line(p: &Pair, r: &UnitQuaternion<f64>, t: &Vector3<f64>, f: f64) -> (f64, SVector<f64, 5>) {
    let a = r * Vector3::new(p.0 .0 / f, p.0 .1 / f, 1.);
    let b = Vector3::new(p.1 .0 / f, p.1 .1 / f, 1.);
    // b . (t x a), with the usual first-order pixel scaling.
    let line = t.cross(&a);
    let back = r.inverse() * b.cross(t);
    let size = (line.x.powi(2) + line.y.powi(2) + back.x.powi(2) + back.y.powi(2)).sqrt().max(1e-9) / f;
    let e = b.dot(&line) / size;
    let turn = a.cross(&b.cross(t)) / size;
    let (u, v) = beside(t);
    let side = a.cross(&b) / size;
    (e, SVector::<f64, 5>::new(turn.x, turn.y, turn.z, u.dot(&side), v.dot(&side)))
}

type Move = (UnitQuaternion<f64>, Vector3<f64>);

fn settle<'a>(pairs: impl Iterator<Item = &'a Pair> + Clone, start: Move, f: f64, rounds: usize, scale: Option<f64>) -> Option<Move> {
    let (mut r, mut t) = start;
    for _ in 0..rounds {
        let (mut h, mut g) = (SMatrix::<f64, 5, 5>::zeros(), SVector::<f64, 5>::zeros());
        for p in pairs.clone() {
            let (e, j) = off_line(p, &r, &t, f);
            let w = scale.map_or(1., |s| 1. / (1. + (e / s).powi(2)).powi(2));
            h += j * j.transpose() * w;
            g += j * e * w;
        }
        let damp = 1e-6 * h.trace().max(1e-9);
        for k in 0..5 {
            h[(k, k)] += damp;
        }
        let d = -h.cholesky()?.solve(&g);
        let long = d.norm();
        let d = if long > 0.4 { d * (0.4 / long) } else { d };
        let (u, v) = beside(&t);
        t = (t + u * d[3] + v * d[4]).normalize();
        r = UnitQuaternion::from_scaled_axis(Vector3::new(d[0], d[1], d[2])) * r;
        if long < 1e-7 {
            break;
        }
    }
    Some((r, t))
}

/// The likeliest camera moves between two pictures. More than one is returned when
/// the marks cannot tell them apart, as on a flat wall.
pub fn relative(pairs: &[Pair], f: f64, limit: f64) -> Vec<Move> {
    if pairs.len() < 8 {
        return vec![];
    }
    let (turn, _) = turn_only(pairs, f);
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let score = |m: &Move| pairs.iter().map(|p| (off_line(p, &m.0, &m.1, f).0 / limit).powi(2).min(1.)).sum::<f64>();
    let mut tries: Vec<(f64, Move)> = Vec::new();
    for _ in 0..240 {
        let mut pick = [0usize; 5];
        for k in 0..5 {
            pick[k] = loop {
                let n = dice.below(pairs.len());
                if !pick[..k].contains(&n) {
                    break n;
                }
            };
        }
        let t = Vector3::new(dice.unit() - 0.5, dice.unit() - 0.5, dice.unit() - 0.5);
        if t.norm() < 0.05 {
            continue;
        }
        if let Some(m) = settle(pick.iter().map(|i| &pairs[*i]), (turn, t.normalize()), f, 10, None) {
            tries.push((score(&m), m));
        }
    }
    tries.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: Vec<(f64, Move)> = Vec::new();
    for (_, m) in tries.into_iter().take(24) {
        let Some(m) = settle(pairs.iter(), m, f, 15, Some(limit)) else { continue };
        let s = score(&m);
        let same = |o: &(f64, Move)| o.1 .1.dot(&m.1).abs() > 0.96 && o.1 .0.angle_to(&m.0) < 0.06;
        match best.iter_mut().find(|o| same(o)) {
            Some(o) if o.0 <= s => {}
            Some(o) => *o = (s, m),
            None => best.push((s, m)),
        }
    }
    best.sort_by(|a, b| a.0.total_cmp(&b.0));
    let top = best.first().map_or(0., |b| b.0);
    best.retain(|b| b.0 < top * 1.5 + 0.06 * pairs.len() as f64);
    // The line test cannot tell forward from back, but only one puts things in front.
    best.into_iter()
        .take(3)
        .map(|(_, (r, t))| {
            let front = |t: Vector3<f64>| {
                let b = Cam { r, t };
                pairs.iter().filter(|p| {
                    meet(&[(Cam::home(), p.0), (b, p.1)], f).is_some_and(|x| x.z > 0. && b.see(&x).z > 0.)
                }).count()
            };
            (r, if front(t) >= front(-t) { t } else { -t })
        })
        .collect()
}

/// The point closest to every ray.
fn meet(seen: &[(Cam, (f64, f64))], f: f64) -> Option<Vector3<f64>> {
    let (mut h, mut g) = (Matrix3::zeros(), Vector3::zeros());
    for (c, q) in seen {
        let d = c.ray(f, *q);
        let m = Matrix3::identity() - d * d.transpose();
        h += m;
        g += m * c.center();
    }
    (h.determinant().abs() > 1e-14).then(|| h.try_inverse().map(|i| i * g)).flatten()
}

/// Widest angle between the rays to a point, in radians.
pub fn angle(cams: impl Iterator<Item = Vector3<f64>> + Clone, p: &Vector3<f64>) -> f64 {
    let rays: Vec<Vector3<f64>> = cams.map(|c| (p - c).normalize()).collect();
    let (Some(a), Some(b)) = (rays.first(), rays.last()) else { return 0. };
    let wide = |a: &Vector3<f64>| rays.iter().map(|r| a.cross(r).norm()).fold(0., f64::max);
    wide(a).max(wide(b)).min(1.).asin()
}

/// Place a point from several views, or at `far` when the views are too close together to tell.
pub fn place(seen: &[(Cam, (f64, f64))], f: f64, far: f64, limit: f64) -> Option<Vector3<f64>> {
    let first = &seen[0];
    let distant = || first.0.center() + first.0.ray(f, first.1) * far;
    let start = meet(seen, f).filter(|x| {
        seen.iter().all(|s| s.0.see(x).z > 0.) && (x - first.0.center()).norm() < far
    });
    [start, Some(distant())].into_iter().flatten().find_map(|x| {
        let x = polish(seen, f, x)?;
        let mut miss = Vec::with_capacity(seen.len());
        for s in seen {
            miss.push(s.0.miss(f, &x, s.1)?.norm());
        }
        (median(&mut miss) < limit).then_some(x)
    })
}

/// Move a point to where it best fits what the cameras saw.
pub fn polish(seen: &[(Cam, (f64, f64))], f: f64, mut x: Vector3<f64>) -> Option<Vector3<f64>> {
    let cost = |x: &Vector3<f64>| seen.iter().map(|s| s.0.miss(f, x, s.1).map_or(1e4, |e| (e.norm_squared()).ln_1p())).sum::<f64>();
    let (mut now, mut damp) = (cost(&x), 1e-4);
    for _ in 0..10 {
        let (mut h, mut g) = (Matrix3::zeros(), Vector3::zeros());
        for (c, q) in seen {
            let Some(e) = c.miss(f, &x, *q) else { continue };
            let j = slope(f, &c.see(&x)) * c.r.to_rotation_matrix().matrix();
            let w = 1. / (1. + e.norm_squared());
            h += j.transpose() * j * w;
            g += j.transpose() * e * w;
        }
        for k in 0..3 {
            h[(k, k)] *= 1. + damp;
            h[(k, k)] += 1e-14;
        }
        let next = x - h.try_inverse()? * g;
        let then = cost(&next);
        if then < now {
            let gain = now - then;
            (x, now, damp) = (next, then, damp * 0.1);
            if gain < 1e-6 * now {
                break;
            }
        } else {
            damp *= 20.;
        }
    }
    Some(x)
}

/// Find a camera from points already placed. Returns it with the misses in pixels.
pub fn locate(seen: &[(Vector3<f64>, (f64, f64))], f: f64, start: Cam) -> Option<(Cam, Vec<f64>)> {
    let miss = |c: &Cam| -> Vec<f64> { seen.iter().map(|s| c.miss(f, &s.0, s.1).map_or(1e4, |e| e.norm())).collect() };
    let mut best: Option<(f64, Cam, Vec<f64>)> = None;
    let mut cam = start;
    let mut now = miss(&cam);
    let mut damp = 1e-6;
    for round in 0..40 {
        // Begin forgiving, then trust only what agrees.
        let scale = (median(&mut now.clone()) * 1.5).clamp(0.5, 60.);
        let cost = |m: &[f64]| m.iter().map(|e| (e / scale).powi(2)).map(|e| e / (1. + e)).sum::<f64>();
        let (mut h, mut g) = (Matrix6::<f64>::zeros(), Vector6::<f64>::zeros());
        for ((x, q), m) in seen.iter().zip(&now) {
            let c = cam.see(x);
            if c.z <= 1e-6 {
                continue;
            }
            let e = Vector2::new(f * c.x / c.z - q.0, f * c.y / c.z - q.1);
            let s = slope(f, &c);
            let mut j = SMatrix::<f64, 2, 6>::zeros();
            j.fixed_view_mut::<2, 3>(0, 0).copy_from(&(-s * cross(&c)));
            j.fixed_view_mut::<2, 3>(0, 3).copy_from(&s);
            let w = 1. / (1. + (m / scale).powi(2)).powi(2);
            h += j.transpose() * j * w;
            g += j.transpose() * e * w;
        }
        for k in 0..6 {
            h[(k, k)] *= 1. + damp;
            h[(k, k)] += 1e-12;
        }
        let d = -h.cholesky()?.solve(&g);
        let next = cam.moved(&d);
        let then = miss(&next);
        let (a, b) = (cost(&now), cost(&then));
        if b <= a {
            (cam, now, damp) = (next, then, (damp * 0.1).max(1e-9));
            best = Some((b, cam, now.clone()));
            if round > 3 && a - b < 1e-7 * a {
                break;
            }
        } else {
            damp *= 30.;
            if damp > 1e6 {
                break;
            }
        }
    }
    best.map(|b| (b.1, b.2)).or(Some((cam, now)))
}
