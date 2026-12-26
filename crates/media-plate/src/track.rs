//! How the picture moved from frame to frame, judged only by what is not the object. Small patches of a
//! reference picture are found again in later ones. Two answers are kept: what most of the picture did,
//! and what the part around the object did, since a background can be nearer, or move by itself.
use crate::{geom::{agree, Map, Pair}, hole::{Area, Spans}};

const LEVELS: usize = 4;
const HALF: isize = 7;
const SIDE: usize = 2 * HALF as usize + 1;
const AREA: usize = SIDE * SIDE;

#[derive(Clone)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Plane {
    pub fn half(&self) -> Plane {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.px[2 * y * self.w..], &self.px[(2 * y + 1) * self.w..]);
            px.extend((0..w).map(|x| (a[2 * x] + a[2 * x + 1] + b[2 * x] + b[2 * x + 1]) / 4.));
        }
        Plane { w, h, px }
    }
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let (x, y) = (x.clamp(0., self.w as f32 - 1.001), y.clamp(0., self.h as f32 - 1.001));
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f32, y - j as f32);
        let p = &self.px[j * self.w + i..];
        let (a, b, c, d) = (p[0], p[1], p[self.w], p[self.w + 1]);
        (a + (b - a) * u) * (1. - v) + (c + (d - c) * u) * v
    }
}

struct Pyramid(Vec<Plane>);
impl Pyramid {
    fn new(p: Plane) -> Pyramid {
        let mut v = vec![p];
        for _ in 1..LEVELS {
            v.push(v[v.len() - 1].half());
        }
        Pyramid(v)
    }
}

struct Patch {
    value: [f32; AREA],
    gx: [f32; AREA],
    gy: [f32; AREA],
    inv: [f32; 3],
}

struct Point {
    x: f64,
    y: f64,
    patches: Vec<Option<Box<Patch>>>,
}

struct Key {
    points: Vec<Point>,
    wide: Map,
    near: Map,
    frame: usize,
}

fn down(v: f64, level: usize) -> f64 {
    (v + 0.5) / (1 << level) as f64 - 0.5
}

fn patch(p: &Plane, x: f32, y: f32) -> Option<Box<Patch>> {
    let (mut value, mut gx, mut gy) = ([0f32; AREA], [0f32; AREA], [0f32; AREA]);
    for i in 0..AREA {
        let (px, py) = (x + (i % SIDE) as f32 - HALF as f32, y + (i / SIDE) as f32 - HALF as f32);
        value[i] = p.at(px, py);
        gx[i] = (p.at(px + 1., py) - p.at(px - 1., py)) / 2.;
        gy[i] = (p.at(px, py + 1.) - p.at(px, py - 1.)) / 2.;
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
    (least > 0.3 * AREA as f32).then(|| Box::new(Patch { value, gx, gy, inv: [yy / det, -xy / det, xx / det] }))
}

/// Which small pixels are too close to the object for a patch around them to be clean.
fn blocked(mask: &Spans, k: usize, w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    let Some(a) = mask.area() else { return out };
    let reach = HALF + 1;
    let clip = |v: isize, n: usize| v.clamp(0, n as isize) as usize;
    let mut lines: Vec<Vec<(usize, usize)>> = vec![Vec::new(); h];
    for y in a.y0..a.y1 {
        for r in mask.row(y) {
            let (p, q) = (clip((r.0 as usize / k) as isize - reach, w), clip((r.1 as usize).div_ceil(k) as isize + reach, w));
            let y = (y / k).min(h - 1);
            if lines[y].last() != Some(&(p, q)) {
                lines[y].push((p, q));
            }
        }
    }
    for (y, line) in lines.iter().enumerate() {
        for (p, q) in line {
            for y in clip(y as isize - reach, h)..clip(y as isize + reach + 1, h) {
                out[y * w + p..y * w + q].fill(true);
            }
        }
    }
    out
}

fn choose(p: &Pyramid, block: &[bool]) -> Vec<Point> {
    let f = &p.0[0];
    let cell = (f.w.max(f.h) / 24).max(16);
    let edge = HALF as usize + 2;
    let mut points = Vec::new();
    for cy in (edge..f.h.saturating_sub(edge)).step_by(cell) {
        for cx in (edge..f.w.saturating_sub(edge)).step_by(cell) {
            let mut best = (0f32, 0, 0);
            for y in (cy..(cy + cell).min(f.h - edge)).step_by(3) {
                for x in (cx..(cx + cell).min(f.w - edge)).step_by(3) {
                    if block[y * f.w + x] {
                        continue;
                    }
                    let (mut xx, mut xy, mut yy) = (0f32, 0f32, 0f32);
                    for v in (y - 6..=y + 6).step_by(2) {
                        for u in (x - 6..=x + 6).step_by(2) {
                            let i = v * f.w + u;
                            let (gx, gy) = (f.px[i + 1] - f.px[i - 1], f.px[i + f.w] - f.px[i - f.w]);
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
            if best.0 < 150. {
                continue;
            }
            let (x, y) = (best.1 as f64, best.2 as f64);
            let patches: Vec<_> = p.0.iter().enumerate().map(|(l, p)| patch(p, down(x, l) as f32, down(y, l) as f32)).collect();
            if patches[0].is_some() {
                points.push(Point { x, y, patches });
            }
        }
    }
    points
}

/// How far the whole picture slid, from its hard edges, for a picture with too few corners to follow. None when
/// the edges are too few, lie all one way, or fit elsewhere nearly as well.
fn slide(a: &Pyramid, b: &Pyramid, skip: &[bool], guess: (f64, f64)) -> Option<(f64, f64)> {
    let (mut dx, mut dy) = (guess.0, guess.1);
    let mut good = false;
    for level in (0..LEVELS).rev() {
        let (p, q) = (&a.0[level], &b.0[level]);
        let k = 1 << level;
        let mut edges: Vec<[f32; 5]> = Vec::new();
        for y in 2..p.h.saturating_sub(2) {
            for x in 2..p.w - 2 {
                let i = y * p.w + x;
                let (gx, gy) = ((p.px[i + 1] - p.px[i - 1]) / 2., (p.px[i + p.w] - p.px[i - p.w]) / 2.);
                if gx * gx + gy * gy > 64. && !skip[(y * k + k / 2) * a.0[0].w + x * k + k / 2] {
                    edges.push([x as f32, y as f32, p.px[i], gx, gy]);
                }
            }
        }
        good = false;
        if edges.len() < 12 {
            continue;
        }
        let edges: Vec<[f32; 5]> = edges.iter().step_by(edges.len().div_ceil(6000)).copied().collect();
        let rest = |dx: f32, dy: f32| -> Vec<Option<f32>> {
            edges.iter().map(|e| {
                let (u, v) = (e[0] + dx, e[1] + dy);
                let inside = u > 1. && v > 1. && u < q.w as f32 - 2. && v < q.h as f32 - 2.;
                (inside && !skip[(v as usize * k + k / 2) * a.0[0].w + u as usize * k + k / 2]).then(|| q.at(u, v) - e[2])
            }).collect()
        };
        let cost = |dx: f32, dy: f32| {
            let r: Vec<f32> = rest(dx, dy).into_iter().flatten().map(|r| r.abs().min(40.)).collect();
            if r.len() * 2 < edges.len() { f32::MAX } else { r.iter().sum::<f32>() / r.len() as f32 }
        };
        let (mut u, mut v) = ((dx / k as f64) as f32, (dy / k as f64) as f32);
        let mut held = 0f32;
        for _ in 0..15 {
            let (mut xx, mut xy, mut yy, mut ex, mut ey) = (0f32, 0f32, 0f32, 0f32, 0f32);
            for (e, r) in edges.iter().zip(rest(u, v)).filter_map(|(e, r)| Some((e, r?))) {
                let w = 1. / (1. + (r / 15.).powi(2));
                xx += w * e[3] * e[3];
                xy += w * e[3] * e[4];
                yy += w * e[4] * e[4];
                ex += w * r * e[3];
                ey += w * r * e[4];
            }
            held = ((xx + yy) - ((xx - yy).powi(2) + 4. * xy * xy).sqrt()) / 2.;
            if held < 2000. {
                break;
            }
            let det = xx * yy - xy * xy;
            let (sx, sy) = ((yy * ex - xy * ey) / det, (xx * ey - xy * ex) / det);
            u -= sx.clamp(-2., 2.);
            v -= sy.clamp(-2., 2.);
            if sx.abs() + sy.abs() < 0.005 {
                break;
            }
        }
        if held < 2000. {
            continue;
        }
        (dx, dy) = (u as f64 * k as f64, v as f64 * k as f64);
        if level == 0 {
            let here = cost(u, v);
            good = here < 12. && WAYS.iter().all(|w| cost(u + w.0 * 3., v + w.1 * 3.) > here * 1.5 + 2.);
        }
    }
    good.then_some((dx, dy))
}

const WAYS: [(f32, f32); 8] = [(1., 0.), (-1., 0.), (0., 1.), (0., -1.), (0.7, 0.7), (-0.7, 0.7), (0.7, -0.7), (-0.7, -0.7)];

/// Follow one point, coarse to fine, from where `guess` puts it.
fn follow(point: &Point, now: &Pyramid, guess: &Map) -> Option<(f64, f64)> {
    let (mut x, mut y) = guess.at(point.x, point.y);
    let turn = guess.slope(point.x, point.y);
    let j = turn.map(|v| v as f32);
    let size = (now.0[0].w as f64, now.0[0].h as f64);
    let inside = |x: f64, y: f64| x > HALF as f64 && y > HALF as f64 && x < size.0 - 1. - HALF as f64 && y < size.1 - 1. - HALF as f64;
    let mut alike = 0.;
    for level in (0..LEVELS).rev() {
        let Some(p) = &point.patches[level] else { continue };
        let plane = &now.0[level];
        let (mut px, mut py) = (down(x, level) as f32, down(y, level) as f32);
        let mut seen = [0f32; AREA];
        for _ in 0..12 {
            let mut mean = 0.;
            for (i, s) in seen.iter_mut().enumerate() {
                let (u, v) = ((i % SIDE) as f32 - HALF as f32, (i / SIDE) as f32 - HALF as f32);
                *s = plane.at(px + j[0] * u + j[1] * v, py + j[2] * u + j[3] * v);
                mean += *s;
            }
            mean /= AREA as f32;
            let (mut ex, mut ey, mut st, mut ss, mut tt) = (0f32, 0f32, 0f32, 0f32, 0f32);
            for (i, s) in seen.iter().enumerate() {
                let s = s - mean;
                ex += (s - p.value[i]) * p.gx[i];
                ey += (s - p.value[i]) * p.gy[i];
                st += s * p.value[i];
                ss += s * s;
                tt += p.value[i] * p.value[i];
            }
            alike = st / (ss * tt).sqrt().max(1e-6);
            let (dx, dy) = ((p.inv[0] * ex + p.inv[1] * ey).clamp(-3., 3.), (p.inv[1] * ex + p.inv[2] * ey).clamp(-3., 3.));
            px -= j[0] * dx + j[1] * dy;
            py -= j[2] * dx + j[3] * dy;
            if dx.abs() + dy.abs() < 0.01 {
                break;
            }
        }
        let k = (1 << level) as f64;
        (x, y) = ((px as f64 + 0.5) * k - 0.5, (py as f64 + 0.5) * k - 0.5);
        if !x.is_finite() || !inside(x, y) {
            return None;
        }
    }
    (alike > 0.7).then_some((x, y))
}

#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// Pictures with the same number show one continuous view.
    pub shot: usize,
    /// From the first picture of the shot to this one, in full-size pixels.
    pub wide: Map,
    pub near: Map,
    /// How many steps of the shot so far had nothing to tell whether the view moved.
    pub loose: usize,
}

pub struct Tracker {
    k: usize,
    w: usize,
    h: usize,
    key: Option<Key>,
    before: Option<(Pyramid, Vec<bool>)>,
    last: (Map, Map),
    step: Map,
    small: Vec<(usize, Map, Map)>,
    loose: Vec<usize>,
    /// Pictures where the view changed at once, and where it was only lost.
    pub cuts: Vec<usize>,
    pub breaks: Vec<usize>,
}

/// How much two pictures look alike, whatever their brightness, and how far apart they are, leaving out what is blocked.
fn compare(a: &Plane, b: &Plane, skip: &[bool]) -> (f32, f32) {
    let used: Vec<(f32, f32)> = a.px.iter().zip(&b.px).zip(skip).step_by(7).filter(|x| !x.1).map(|x| (*x.0 .0, *x.0 .1)).collect();
    let n = used.len().max(1) as f32;
    let (ma, mb) = (used.iter().map(|v| v.0).sum::<f32>() / n, used.iter().map(|v| v.1).sum::<f32>() / n);
    let (mut ab, mut aa, mut bb, mut off) = (0., 0., 0., 0.);
    for (x, y) in &used {
        let (x, y) = (x - ma, y - mb);
        ab += x * y;
        aa += x * x;
        bb += y * y;
        off += (x - y).abs();
    }
    (ab / (aa * bb).sqrt().max(1e-6), off / n)
}

impl Tracker {
    /// `k` is how many full-size pixels one pixel of the small picture covers, each way.
    pub fn new(w: usize, h: usize, k: usize) -> Tracker {
        Tracker { k, w: w / k, h: h / k, key: None, before: None, last: (Map::STILL, Map::STILL), step: Map::STILL, small: vec![], loose: vec![], cuts: vec![], breaks: vec![] }
    }

    fn find(&self, key: &Key, now: &Pyramid, block: &[bool], near: Option<Area>, guesses: &[Map]) -> Option<(Map, Map, f64)> {
        let back = key.wide.back();
        let size = self.w.max(self.h) as f64 / 2.;
        guesses.iter().find_map(|g| {
            let guess = g.after(&back);
            let pairs: Vec<Pair> = key.points.iter().filter_map(|p| {
                let to = follow(p, now, &guess)?;
                (!block[to.1.round() as usize * self.w + to.0.round() as usize]).then_some(Pair { from: (p.x, p.y), to })
            }).collect();
            let (wide, share) = agree(&pairs, size)?;
            let good = pairs.len() as f64 / key.points.len() as f64;
            let close = near.and_then(|a| {
                let k = self.k as f64;
                let room = ((a.w().max(a.h()) as f64 / k) * 0.6).max(self.w as f64 / 10.);
                let (x0, y0, x1, y1) = (a.x0 as f64 / k - room, a.y0 as f64 / k - room, a.x1 as f64 / k + room, a.y1 as f64 / k + room);
                let list: Vec<Pair> = pairs.iter().filter(|p| p.to.0 > x0 && p.to.0 < x1 && p.to.1 > y0 && p.to.1 < y1).copied().collect();
                agree(&list, size).filter(|a| list.len() >= 12 && a.1 > 0.5).map(|a| a.0)
            });
            Some((wide, close.unwrap_or(wide), share.min(1.) * good))
        })
    }

    pub fn shot(&self) -> usize {
        self.small.last().map_or(0, |s| s.0)
    }

    /// How far the view wandered in the last shot, across and down, in small pixels.
    pub fn wandered(&self) -> (f64, f64) {
        let shot = self.shot();
        let at: Vec<(f64, f64)> = self.small.iter().rev().take_while(|s| s.0 == shot).map(|s| s.1.at(self.w as f64 / 2., self.h as f64 / 2.)).collect();
        let spread = |f: fn(&(f64, f64)) -> f64| {
            let mean = at.iter().map(f).sum::<f64>() / at.len().max(1) as f64;
            (at.iter().map(|p| (f(p) - mean).powi(2)).sum::<f64>() / at.len().max(1) as f64).sqrt()
        };
        (spread(|p| p.0), spread(|p| p.1))
    }

    /// `rim` is the part of the picture inside any black bars.
    pub fn add(&mut self, luma: Plane, mask: &Spans, rim: Area) {
        let i = self.small.len();
        let mut block = blocked(mask, self.k, self.w, self.h);
        if rim != (Area { x0: 0, y0: 0, x1: self.w * self.k, y1: self.h * self.k }) {
            let (k, m) = (self.k, HALF as usize + 1);
            block.iter_mut().enumerate().for_each(|(i, b)| {
                let (x, y) = (i % self.w * k, i / self.w * k);
                *b |= rim.x0 > 0 && x < rim.x0 + m * k || rim.y0 > 0 && y < rim.y0 + m * k || rim.x1 < self.w * k && x + m * k >= rim.x1 || rim.y1 < self.h * k && y + m * k >= rim.y1;
            });
        }
        let was = self.loose.last().copied().unwrap_or(0);
        self.loose.push(was);
        let now = Pyramid::new(luma);
        let near = mask.area();
        let fresh = |t: &Tracker, frame: usize| Key { points: choose(&now, &block), wide: t.last.0, near: t.last.1, frame };
        let shot = self.small.last().map_or(0, |s| s.0);
        let Some((old, skip)) = self.before.take() else {
            self.key = Some(fresh(self, i));
            self.small.push((0, Map::STILL, Map::STILL));
            self.before = Some((now, block));
            return;
        };
        let either: Vec<bool> = block.iter().zip(&skip).map(|(a, b)| *a || *b).collect();
        let (alike, off) = compare(&old.0[0], &now.0[0], &either);
        let key = self.key.take().unwrap();
        let guesses = [self.step.after(&self.last.0), self.last.0];
        let mut found = self.find(&key, &now, &block, near, &guesses).map(|f| (f, key));
        if found.as_ref().is_none_or(|f| f.0 .2 < 0.3) {
            // The reference is going out of view. The picture just before is closer.
            let bridge = Key { points: choose(&old, &skip), wide: self.last.0, near: self.last.1, frame: i - 1 };
            let again = self.find(&bridge, &now, &block, near, &guesses);
            if again.as_ref().is_some_and(|a| found.as_ref().is_none_or(|f| a.2 > f.0 .2)) {
                found = again.map(|a| (a, bridge));
            }
        }
        if let Some(((wide, close, share), key)) = found {
            let (wide, close) = (wide.after(&key.wide), close.after(&key.near));
            self.step = wide.after(&self.last.0.back());
            self.last = (wide, close);
            self.small.push((shot, wide, close));
            let from = wide.after(&key.wide.back());
            let (x, y) = (self.w as f64 / 2., self.h as f64 / 2.);
            let c = from.at(x, y);
            let far = (c.0 - x).abs() > self.w as f64 * 0.2 || (c.1 - y).abs() > self.h as f64 * 0.2 || !(0.85..1.18).contains(&from.scale(x, y));
            self.key = Some(if far || share < 0.45 && key.frame + 1 < i { fresh(self, i) } else { key });
        } else if let Some((x, y)) = { let c = (self.w as f64 / 2., self.h as f64 / 2.); let g = self.step.at(c.0, c.1); slide(&old, &now, &either, (g.0 - c.0, g.1 - c.1)).or_else(|| slide(&old, &now, &either, (0., 0.))) } {
            self.step = Map([1., 0., x, 0., 1., y, 0., 0., 1.]);
            self.last = (self.step.after(&self.last.0), self.step.after(&self.last.1));
            self.small.push((shot, self.last.0, self.last.1));
            self.key = Some(fresh(self, i));
        } else if off < 2.5 && (alike > 0.9 || off < 1.2) {
            // Too little detail to follow, and nothing changed: the view stands still, or it slides along a plain wall.
            self.loose[i] += 1;
            self.step = Map::STILL;
            self.small.push((shot, self.last.0, self.last.1));
            self.key = Some(fresh(self, i));
        } else {
            if alike < 0.6 { self.cuts.push(i) } else { self.breaks.push(i) }
            self.last = (Map::STILL, Map::STILL);
            self.step = Map::STILL;
            self.small.push((shot + 1, Map::STILL, Map::STILL));
            self.key = Some(fresh(self, i));
        }
        self.before = Some((now, block));
    }

    pub fn finish(self) -> Vec<Place> {
        let k = self.k as f64;
        self.small.iter().zip(&self.loose).map(|((shot, wide, near), loose)| Place { shot: *shot, wide: wide.resized(k), near: near.resized(k), loose: *loose }).collect()
    }
}
