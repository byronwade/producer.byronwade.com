//! How the camera moved. Small patches from a reference picture are found again in
//! each later one, and the movement most of them agree on is the camera's. Matching
//! to a held reference, not to the picture before, keeps errors from adding up.
use crate::pose::Pose;

const LEVELS: usize = 4;
const HALF: isize = 7;
const SIDE: usize = 2 * HALF as usize + 1;
const AREA: usize = SIDE * SIDE;
/// A shot is only given up after this many pictures without a match, so flashes pass.
const PATIENCE: usize = 10;

struct Plane {
    w: usize,
    h: usize,
    px: Vec<u8>,
}
impl Plane {
    fn half(&self) -> Plane {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.px[2 * y * self.w..][..self.w], &self.px[(2 * y + 1) * self.w..][..self.w]);
            for x in 0..w {
                let sum = a[2 * x] as u16 + a[2 * x + 1] as u16 + b[2 * x] as u16 + b[2 * x + 1] as u16;
                px.push(((sum + 2) / 4) as u8);
            }
        }
        Plane { w, h, px }
    }
    fn at(&self, x: isize, y: isize) -> f32 {
        let (x, y) = (x.clamp(0, self.w as isize - 1) as usize, y.clamp(0, self.h as isize - 1) as usize);
        self.px[y * self.w + x] as f32
    }
    fn blend(&self, x: f32, y: f32) -> f32 {
        let (fx, fy) = (x.floor(), y.floor());
        let (u, v, x, y) = (x - fx, y - fy, fx as isize, fy as isize);
        let (a, b, c, d) = if x >= 0 && y >= 0 && x + 1 < self.w as isize && y + 1 < self.h as isize {
            let i = y as usize * self.w + x as usize;
            let (p, q) = (&self.px[i..i + 2], &self.px[i + self.w..i + self.w + 2]);
            (p[0] as f32, p[1] as f32, q[0] as f32, q[1] as f32)
        } else {
            (self.at(x, y), self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1))
        };
        (a + (b - a) * u) * (1. - v) + (c + (d - c) * u) * v
    }
}

impl Plane {
    /// A whole patch around a point, without turning it. False when it reaches over the edge.
    fn block(&self, x: f32, y: f32, out: &mut [f32; AREA]) -> bool {
        let (fx, fy) = (x.floor(), y.floor());
        let (left, top) = (fx as isize - HALF, fy as isize - HALF);
        if left < 0 || top < 0 || left as usize + SIDE >= self.w || top as usize + SIDE >= self.h {
            return false;
        }
        let (u, v) = (x - fx, y - fy);
        let (a, b, c, d) = ((1. - u) * (1. - v), u * (1. - v), (1. - u) * v, u * v);
        for (j, row) in out.chunks_exact_mut(SIDE).enumerate() {
            let i = (top as usize + j) * self.w + left as usize;
            let (p, q) = (&self.px[i..i + SIDE + 1], &self.px[i + self.w..i + self.w + SIDE + 1]);
            for (k, o) in row.iter_mut().enumerate() {
                *o = p[k] as f32 * a + p[k + 1] as f32 * b + q[k] as f32 * c + q[k + 1] as f32 * d;
            }
        }
        true
    }
}

struct Pyramid(Vec<Plane>);
impl Pyramid {
    fn new(px: &[u8], w: usize, h: usize) -> Pyramid {
        let mut list = vec![Plane { w, h, px: px.to_vec() }];
        for _ in 1..LEVELS {
            list.push(list.last().unwrap().half());
        }
        Pyramid(list)
    }
}

struct Patch {
    value: [f32; AREA],
    gx: [f32; AREA],
    gy: [f32; AREA],
    /// Inverse of the 2x2 matrix that turns differences into a shift.
    inv: [f32; 3],
}
struct Point {
    /// From the middle of the full-size plane.
    x: f64,
    y: f64,
    patches: Vec<Option<Box<Patch>>>,
}
struct Key {
    points: Vec<Point>,
    /// Where the camera was, counted from the first reference of the shot.
    pose: Pose,
    index: usize,
}

/// Position on a smaller level. Pixel centers are whole numbers.
fn on_level(v: f64, middle: f64, level: usize) -> f32 {
    ((v + middle + 0.5) / (1 << level) as f64 - 0.5) as f32
}

fn patch(p: &Plane, x: f32, y: f32) -> Option<Patch> {
    let (mut value, mut gx, mut gy) = ([0f32; AREA], [0f32; AREA], [0f32; AREA]);
    for v in 0..SIDE {
        for u in 0..SIDE {
            let (px, py) = (x + u as f32 - HALF as f32, y + v as f32 - HALF as f32);
            let i = v * SIDE + u;
            value[i] = p.blend(px, py);
            gx[i] = (p.blend(px + 1., py) - p.blend(px - 1., py)) / 2.;
            gy[i] = (p.blend(px, py + 1.) - p.blend(px, py - 1.)) / 2.;
        }
    }
    // Without their averages, a change of brightness does not look like movement.
    for list in [&mut value, &mut gx, &mut gy] {
        let mean = list.iter().sum::<f32>() / AREA as f32;
        list.iter_mut().for_each(|v| *v -= mean);
    }
    let sum = |a: &[f32; AREA], b: &[f32; AREA]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let (xx, xy, yy) = (sum(&gx, &gx), sum(&gx, &gy), sum(&gy, &gy));
    let det = xx * yy - xy * xy;
    let least = ((xx + yy) - ((xx - yy).powi(2) + 4. * xy * xy).sqrt()) / 2.;
    (least > 0.4 * AREA as f32).then(|| Patch { value, gx, gy, inv: [yy / det, -xy / det, xx / det] })
}

/// Well-marked spots, spread over the whole picture so that no single subject dominates.
fn choose(pyramid: &Pyramid) -> Vec<Point> {
    // Looking at half size skips spots that are only noise, and is quicker.
    let p = &pyramid.0[1];
    let full = &pyramid.0[0];
    let cell = (p.w.max(p.h) / 16).max(12);
    let edge = HALF as usize + 1;
    let (mx, my) = ((full.w - 1) as f64 / 2., (full.h - 1) as f64 / 2.);
    let mut points = Vec::new();
    for cy in (edge..p.h - edge).step_by(cell) {
        for cx in (edge..p.w - edge).step_by(cell) {
            let mut best = (0f32, 0, 0);
            for y in (cy..(cy + cell).min(p.h - edge)).step_by(3) {
                for x in (cx..(cx + cell).min(p.w - edge)).step_by(3) {
                    let (mut xx, mut xy, mut yy) = (0f32, 0f32, 0f32);
                    for v in (y - 6..=y + 6).step_by(2) {
                        let row = v * p.w;
                        for u in (x - 6..=x + 6).step_by(2) {
                            let gx = p.px[row + u + 1] as f32 - p.px[row + u - 1] as f32;
                            let gy = p.px[row + p.w + u] as f32 - p.px[row - p.w + u] as f32;
                            xx += gx * gx;
                            xy += gx * gy;
                            yy += gy * gy;
                        }
                    }
                    let least = (xx + yy) - ((xx - yy).powi(2) + 4. * xy * xy).sqrt();
                    if least > best.0 {
                        best = (least, x, y);
                    }
                }
            }
            if best.0 < 400. {
                continue;
            }
            let (x, y) = (best.1 as f64 * 2. - mx, best.2 as f64 * 2. - my);
            let patches: Vec<_> = pyramid.0.iter().enumerate()
                .map(|(l, plane)| patch(plane, on_level(x, mx, l), on_level(y, my, l)).map(Box::new))
                .collect();
            if patches[0].is_some() && patches[1].is_some() {
                points.push(Point { x, y, patches });
            }
        }
    }
    points
}

struct Match {
    from: (f64, f64),
    to: (f64, f64),
}

/// Follow one point, coarse to fine, starting where `guess` puts it.
fn follow(point: &Point, now: &Pyramid, guess: &Pose) -> Option<Match> {
    let (mx, my) = ((now.0[0].w - 1) as f64 / 2., (now.0[0].h - 1) as f64 / 2.);
    let (mut x, mut y) = guess.apply(point.x, point.y);
    let (a, b) = (guess.a as f32, guess.b as f32);
    // Below this the corners of a patch move by less than a tenth of a pixel, evenly both ways.
    let turned = b.abs() > 0.012 || (a - 1.).abs() > 0.012;
    // A noisy picture may only match at half size. That is still good to a fraction of a pixel.
    let mut coarse = None;
    for level in (0..LEVELS).rev() {
        let Some(patch) = &point.patches[level] else { continue };
        let plane = &now.0[level];
        let (mut px, mut py) = (on_level(x, mx, level), on_level(y, my, level));
        let mut seen = [0f32; AREA];
        for _ in 0..if level == 0 { 12 } else { 8 } {
            let mut mean = 0.;
            if !turned && plane.block(px, py, &mut seen) {
                mean = seen.iter().sum();
            } else {
                for (i, slot) in seen.iter_mut().enumerate() {
                    let (du, dv) = ((i % SIDE) as f32 - HALF as f32, (i / SIDE) as f32 - HALF as f32);
                    *slot = plane.blend(px + a * du - b * dv, py + b * du + a * dv);
                    mean += *slot;
                }
            }
            mean /= AREA as f32;
            let (mut ex, mut ey) = (0f32, 0f32);
            for (((s, t), gx), gy) in seen.iter().zip(&patch.value).zip(&patch.gx).zip(&patch.gy) {
                let e = s - mean - t;
                ex += e * gx;
                ey += e * gy;
            }
            let dx = patch.inv[0] * ex + patch.inv[1] * ey;
            let dy = patch.inv[1] * ex + patch.inv[2] * ey;
            let (dx, dy) = (dx.clamp(-3., 3.), dy.clamp(-3., 3.));
            px -= a * dx - b * dy;
            py -= b * dx + a * dy;
            if dx.abs() + dy.abs() < if level == 0 { 0.008 } else { 0.04 } {
                break;
            }
        }
        let size = (1 << level) as f64;
        let place = ((px as f64 + 0.5) * size - 0.5 - mx, (py as f64 + 0.5) * size - 0.5 - my);
        if level < 2 {
            let mean = seen.iter().sum::<f32>() / AREA as f32;
            let (mut st, mut ss, mut tt) = (0f32, 0f32, 0f32);
            for (s, t) in seen.iter().zip(&patch.value) {
                st += (s - mean) * t;
                ss += (s - mean).powi(2);
                tt += t * t;
            }
            let likeness = st / (ss * tt).sqrt();
            if level == 1 && likeness > 0.6 {
                coarse = Some(place);
            }
            if level == 0 && likeness < 0.7 {
                (x, y) = coarse?;
                break;
            }
        }
        (x, y) = place;
    }
    let edge = HALF as f64;
    (x.abs() < mx - edge && y.abs() < my - edge).then_some(Match { from: (point.x, point.y), to: (x, y) })
}

/// Least squares over the given matches.
fn solve<'a>(list: impl Iterator<Item = (&'a Match, f64)> + Clone) -> Option<Pose> {
    let (mut n, mut fx, mut fy, mut tx, mut ty) = (0., 0., 0., 0., 0.);
    for (m, w) in list.clone() {
        n += w;
        fx += w * m.from.0;
        fy += w * m.from.1;
        tx += w * m.to.0;
        ty += w * m.to.1;
    }
    let (fx, fy, tx, ty) = (fx / n, fy / n, tx / n, ty / n);
    let (mut a, mut b, mut s) = (0., 0., 0.);
    for (m, w) in list {
        let (u, v, p, q) = (m.from.0 - fx, m.from.1 - fy, m.to.0 - tx, m.to.1 - ty);
        a += w * (u * p + v * q);
        b += w * (u * q - v * p);
        s += w * (u * u + v * v);
    }
    let (a, b) = (a / s, b / s);
    (a.is_finite() && b.is_finite() && s > 1.).then_some(Pose { a, b, x: tx - (a * fx - b * fy), y: ty - (b * fx + a * fy) })
}

struct Fit {
    pose: Pose,
    /// Skew and stretch left over, as a rolling shutter causes.
    skew: Skew,
    share: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Skew {
    pub x: f64,
    pub y: f64,
    /// Middle of the matched points, and how much of their spread is vertical.
    pub middle: (f64, f64),
    pub tall: f64,
}

fn weight(d: f64, limit: f64) -> f64 {
    if d < limit { (1. - (d / limit).powi(2)).powi(2) } else { 0. }
}

fn agree(list: &[Match]) -> Option<Fit> {
    if list.len() < 10 {
        return None;
    }
    let off = |p: &Pose, m: &Match| {
        let (x, y) = p.apply(m.from.0, m.from.1);
        (x - m.to.0).hypot(y - m.to.1)
    };
    // A fixed sequence, so the same video always gives the same answer.
    let mut seed = 0x2545_f491u32;
    let mut pick = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % list.len()
    };
    let mut best = (0usize, Pose::STILL);
    for _ in 0..160 {
        let (i, j) = (pick(), pick());
        let (p, q) = (&list[i], &list[j]);
        if (p.from.0 - q.from.0).hypot(p.from.1 - q.from.1) < 40. {
            continue;
        }
        let Some(pose) = solve([(p, 1.), (q, 1.)].into_iter()) else { continue };
        if !(0.6..1.6).contains(&pose.a.hypot(pose.b)) {
            continue;
        }
        let votes = list.iter().filter(|m| off(&pose, m) < 1.5).count();
        if votes > best.0 {
            best = (votes, pose);
        }
    }
    let share = best.0 as f64 / list.len() as f64;
    if best.0 < 10 || share < 0.35 {
        return None;
    }
    let mut pose = best.1;
    // Points on a subject that moves almost with the camera are shut out as the fit tightens.
    let mut limit = 2.5;
    for _ in 0..5 {
        let mut near: Vec<f64> = list.iter().map(|m| off(&pose, m)).filter(|d| *d < 2.5).collect();
        let half = near.len() / 2;
        let middle = *near.select_nth_unstable_by(half, f64::total_cmp).1;
        limit = (middle * 4.).clamp(0.25, 2.5);
        pose = solve(list.iter().map(|m| (m, weight(off(&pose, m), limit))))?;
    }
    // What a skew and a vertical stretch would still explain, both of them following the row.
    let (mut ux, mut uy, mut sy, mut sw, mut my, mut mx, mut fx, mut fy) = (0., 0., 0., 0., 0., 0., 0., 0.);
    for m in list {
        let w = weight(off(&pose, m), limit);
        sw += w;
        mx += w * m.to.0;
        my += w * m.to.1;
        fx += w * m.from.0;
        fy += w * m.from.1;
    }
    (mx, my) = (mx / sw, my / sw);
    let mut spread_x = 0.;
    for m in list {
        let w = weight(off(&pose, m), limit);
        let (x, y) = pose.apply(m.from.0, m.from.1);
        let (u, v) = (m.to.0 - mx, m.to.1 - my);
        ux += w * (m.to.0 - x) * v;
        uy += w * (m.to.1 - y) * v;
        sy += w * v * v;
        spread_x += w * u * u;
    }
    // The similarity already took the part of the skew that looks like a turn or a zoom.
    let tall = (sy / (spread_x + sy)).min(0.8);
    let skew = Skew { x: ux / sy / (1. - tall), y: uy / sy / (1. - tall), middle: (fx / sw, fy / sw), tall };
    Some(Fit { pose, skew, share })
}

/// Whether two pictures show the same view, whatever their brightness.
fn alike(a: &Plane, b: &Plane) -> bool {
    let mean = |p: &Plane| p.px.iter().map(|v| *v as f64).sum::<f64>() / p.px.len() as f64;
    let (ma, mb) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (x, y) in a.px.iter().zip(&b.px) {
        let (x, y) = (*x as f64 - ma, *y as f64 - mb);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab > 0.9 * (aa * bb).sqrt()
}

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub shot: usize,
    /// Position since the shot began. Pixels of the measured picture.
    pub pose: Pose,
    /// The reference picture this was measured against, and the movement from it.
    pub key: usize,
    pub from_key: Pose,
    pub skew: Skew,
    /// False where nothing could be followed and the position is filled in.
    pub sure: bool,
}

pub struct Tracker {
    w: usize,
    h: usize,
    key: Option<Key>,
    /// The reference before an unexplained change, kept in case it was only a flash.
    lost: Option<(Key, usize, usize)>,
    before: Option<Pyramid>,
    last: Pose,
    step: Pose,
    shot: usize,
    pub frames: Vec<Frame>,
}

impl Tracker {
    pub fn new(w: usize, h: usize) -> Tracker {
        Tracker { w, h, key: None, lost: None, before: None, last: Pose::STILL, step: Pose::STILL, shot: 0, frames: Vec::new() }
    }

    fn find(&self, key: &Key, now: &Pyramid, guesses: &[Pose]) -> Option<(Fit, usize)> {
        let back = key.pose.inverse();
        guesses.iter().find_map(|g| {
            let guess = g.after(&back);
            let list: Vec<Match> = key.points.iter().filter_map(|p| follow(p, now, &guess)).collect();
            // Patches that all vanish mean a different picture, not a hard one.
            let wanted = key.points.iter().filter(|p| {
                let (x, y) = guess.apply(p.x, p.y);
                x.abs() < self.w as f64 / 2. - 12. && y.abs() < self.h as f64 / 2. - 12.
            }).count();
            if list.len() * 5 < wanted {
                return None;
            }
            Some((agree(&list)?, list.len()))
        })
    }

    fn keep(&mut self, key: &Key, fit: &Fit) {
        let pose = fit.pose.after(&key.pose);
        let sure = self.frames.last().is_some_and(|f| f.sure);
        self.step = if sure { pose.after(&self.last.inverse()) } else { Pose::STILL };
        self.last = pose;
        self.frames.push(Frame { shot: self.shot, pose, key: key.index, from_key: fit.pose, skew: fit.skew, sure: true });
    }

    pub fn add(&mut self, px: &[u8]) {
        let now = Pyramid::new(px, self.w, self.h);
        let i = self.frames.len();
        let unsure = |t: &Tracker| Frame { shot: t.shot, pose: t.last, key: i, from_key: Pose::STILL, skew: Skew::default(), sure: false };
        // Was the last change only a flash?
        if let Some((old, from, shot)) = self.lost.take() {
            if let Some((fit, _)) = self.find(&old, &now, &[old_pose(&self.frames, from)]) {
                self.shot = shot;
                self.last = old_pose(&self.frames, from);
                for k in from..i {
                    let f = Frame { shot, ..unsure(self) };
                    self.frames[k] = f;
                }
                self.keep(&old, &fit);
                self.key = Some(old);
                self.before = Some(now);
                return;
            }
            if i - from < PATIENCE {
                self.lost = Some((old, from, shot));
            }
        }
        let Some(key) = self.key.take() else {
            // Nothing to follow yet: a black opening or a blank wall.
            let points = choose(&now);
            let good = points.len() >= 12;
            self.frames.push(Frame { sure: good, ..unsure(self) });
            if good {
                self.key = Some(Key { points, pose: self.last, index: i });
            }
            self.before = Some(now);
            return;
        };
        let ahead = self.step.after(&self.last);
        if let Some((fit, found)) = self.find(&key, &now, &[ahead, self.last]) {
            self.keep(&key, &fit);
            let m = fit.pose.amounts();
            let far = m.x.abs() > 0.22 * self.w as f64 || m.y.abs() > 0.22 * self.h as f64
                || m.zoom.abs() > 0.2 || m.turn.abs() > 0.2;
            self.key = if far || found * 2 < key.points.len() || fit.share < 0.5 {
                let points = choose(&now);
                // Keep the old reference when this picture is a poor one to hold on to.
                if points.len() * 3 > key.points.len() || points.len() >= 40 {
                    Some(Key { points, pose: self.last, index: i })
                } else {
                    Some(key)
                }
            } else {
                Some(key)
            };
            self.before = Some(now);
            return;
        }
        // The reference is gone from view. The picture before may still match.
        if let Some(points) = self.before.as_ref().map(choose).filter(|p| p.len() >= 12) {
            let bridge = Key { points, pose: self.last, index: i - 1 };
            if let Some((fit, _)) = self.find(&bridge, &now, &[ahead, self.last]) {
                self.keep(&bridge, &fit);
                self.key = Some(bridge);
                self.before = Some(now);
                return;
            }
        }
        let points = choose(&now);
        let alike = self.before.as_ref().is_some_and(|b| alike(&b.0[LEVELS - 1], &now.0[LEVELS - 1]));
        if alike && points.len() >= 12 {
            // The same view, only too noisy or smeared to follow for a moment.
            self.frames.push(unsure(self));
            self.key = Some(Key { points, pose: self.last, index: i });
        } else if points.len() < 12 {
            // A blank picture says nothing about the camera. Wait for the view to come back.
            self.frames.push(unsure(self));
            self.key = Some(key);
        } else {
            if self.lost.is_none() {
                self.lost = Some((key, i, self.shot));
            }
            self.shot += 1;
            (self.last, self.step) = (Pose::STILL, Pose::STILL);
            self.frames.push(Frame { sure: true, ..unsure(self) });
            self.key = Some(Key { points, pose: Pose::STILL, index: i });
        }
        self.before = Some(now);
    }

    /// Fill gaps with an even movement between the known positions on each side.
    pub fn finish(mut self) -> Vec<Frame> {
        let f = &mut self.frames;
        let mut i = 0;
        while i < f.len() {
            if f[i].sure {
                i += 1;
                continue;
            }
            let end = (i..f.len()).find(|k| f[*k].sure || f[*k].shot != f[i].shot).unwrap_or(f.len());
            let from = (i > 0 && f[i - 1].shot == f[i].shot).then(|| f[i - 1].pose);
            let to = f.get(end).filter(|n| n.shot == f[i].shot).map(|n| n.pose);
            let n = (end - i + 1) as f64;
            for (k, gap) in f[i..end].iter_mut().enumerate() {
                gap.pose = match (from, to) {
                    (Some(a), Some(b)) => b.after(&a.inverse()).amounts().times((k + 1) as f64 / n).pose().after(&a),
                    (Some(p), None) | (None, Some(p)) => p,
                    _ => Pose::STILL,
                };
            }
            i = end;
        }
        self.frames
    }
}

/// Where the camera was just before picture `from`.
fn old_pose(frames: &[Frame], from: usize) -> Pose {
    from.checked_sub(1).map_or(Pose::STILL, |i| frames[i].pose)
}

/// How far the picture moves while one frame is read out, as a share of the frame time.
/// Found by comparing leftover skew with speed over the whole clip. None when there is no clear link.
pub fn readout(frames: &[Frame], h: usize) -> Option<f64> {
    let speed = speeds(frames);
    let (mut sv, mut vv, mut ss, mut n) = (0., 0., 0., 0);
    for (f, v) in frames.iter().zip(&speed).filter(|(f, _)| f.sure) {
        let k = speed[f.key];
        for (s, d) in [(f.skew.x * h as f64, v.0 - k.0), (f.skew.y * h as f64, v.1 - k.1)] {
            sv += s * d;
            vv += d * d;
            ss += s * s;
        }
        n += 1;
    }
    let (r, link) = (sv / vv, sv / (vv * ss).sqrt());
    (n > 20 && vv / n as f64 > 0.25 && link > 0.6 && (0.05..=1.1).contains(&r)).then_some(r.min(1.))
}

/// Picture movement per frame at each frame, from its neighbours.
pub fn speeds(frames: &[Frame]) -> Vec<(f64, f64)> {
    (0..frames.len()).map(|i| {
        let same = |k: usize| frames.get(k).is_some_and(|f| f.shot == frames[i].shot);
        let (a, b) = (if i > 0 && same(i - 1) { i - 1 } else { i }, if same(i + 1) { i + 1 } else { i });
        if a == b {
            return (0., 0.);
        }
        let here = frames[i].pose.inverse();
        let (p, q) = (frames[a].pose.after(&here), frames[b].pose.after(&here));
        ((q.x - p.x) / (b - a) as f64, (q.y - p.y) / (b - a) as f64)
    }).collect()
}

/// Take the turn and zoom that the rolling shutter faked back out, and rebuild the positions.
pub fn unroll(frames: &mut [Frame], r: f64, h: usize) {
    let speed = speeds(frames);
    let fixed: Vec<Pose> = frames.iter().enumerate().map(|(i, f)| {
        let (v, k, m) = (speed[i], speed[f.key], f.skew.middle);
        let (skew, stretch) = (r * (v.0 - k.0) / h as f64, r * (v.1 - k.1) / h as f64);
        let (x, y) = f.from_key.apply(m.0, m.1);
        let (a, b) = (f.from_key.a - stretch * f.skew.tall, f.from_key.b + skew * f.skew.tall);
        Pose { a, b, x: x - skew * y - (a * m.0 - b * m.1), y: y - stretch * y - (b * m.0 + a * m.1) }
    }).collect();
    for i in 0..frames.len() {
        let key = frames[i].key;
        if frames[i].sure && key < i && frames[key].shot == frames[i].shot && frames[key].sure {
            frames[i].pose = fixed[i].after(&frames[key].pose);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "speed only"]
    fn speed() {
        let (w, h) = (640, 360);
        let scene = |x: f64, y: f64| (110. + 40. * (x / 9.).sin() * (y / 7.).cos() + 40. * (x / 31. + y / 17.).sin() + 25. * (x / 3.1).cos() * (y / 4.3).sin()) as u8;
        let list: Vec<Vec<u8>> = (0..60).map(|i| {
            let (sx, sy) = (6. * (i as f64 * 0.7).sin(), 5. * (i as f64 * 0.9).cos());
            (0..w * h).map(|k| scene((k % w) as f64 + sx, (k / w) as f64 + sy)).collect()
        }).collect();
        let mut t = Tracker::new(w, h);
        let clock = std::time::Instant::now();
        for f in &list {
            t.add(f);
        }
        println!("tracking {:.2} ms a picture", clock.elapsed().as_secs_f64() * 1000. / 60.);
        assert_eq!(t.finish().last().unwrap().shot, 0);
    }
}
