//! Follow small marks through a shot. Each mark is found near where it was in the
//! picture before, then lined up with the picture it was first seen in, so errors
//! do not add up over time.

const LEVELS: usize = 5;
const HALF: isize = 7;
const SIDE: usize = 2 * HALF as usize + 1;
const AREA: usize = SIDE * SIDE;
/// Pictures a blurred mark may go unmeasured before it is given up.
const PATIENCE: usize = 4;

pub struct Plane {
    w: usize,
    h: usize,
    px: Vec<u8>,
}
impl Plane {
    fn half(&self) -> Plane {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.px[2 * y * self.w..][..2 * w], &self.px[(2 * y + 1) * self.w..][..2 * w]);
            px.extend(a.chunks_exact(2).zip(b.chunks_exact(2)).map(|(a, b)| ((a[0] as u16 + a[1] as u16 + b[0] as u16 + b[1] as u16 + 2) / 4) as u8));
        }
        Plane { w, h, px }
    }
    fn at(&self, x: isize, y: isize) -> f32 {
        let (x, y) = (x.clamp(0, self.w as isize - 1) as usize, y.clamp(0, self.h as isize - 1) as usize);
        self.px[y * self.w + x] as f32
    }
    fn blend(&self, x: f32, y: f32) -> f32 {
        let (u, v, x, y) = split(x, y);
        let (a, b, c, d) = if x >= 0 && y >= 0 && x + 1 < self.w as isize && y + 1 < self.h as isize {
            let i = y as usize * self.w + x as usize;
            let (p, q) = (&self.px[i..i + 2], &self.px[i + self.w..i + self.w + 2]);
            (p[0] as f32, p[1] as f32, q[0] as f32, q[1] as f32)
        } else {
            (self.at(x, y), self.at(x + 1, y), self.at(x, y + 1), self.at(x + 1, y + 1))
        };
        (a + (b - a) * u) * (1. - v) + (c + (d - c) * u) * v
    }
    /// A square of samples one pixel apart, the first at (x, y).
    fn square<const N: usize>(&self, x: f32, y: f32, out: &mut [f32]) {
        let (u, v, ix, iy) = split(x, y);
        let n = N as isize;
        if ix < 0 || iy < 0 || ix + n >= self.w as isize || iy + n >= self.h as isize {
            for (i, s) in out.iter_mut().enumerate() {
                *s = self.blend(x + (i % N) as f32, y + (i / N) as f32);
            }
            return;
        }
        let (a, b, c, d) = ((1. - u) * (1. - v), u * (1. - v), (1. - u) * v, u * v);
        for (k, row) in out.chunks_exact_mut(N).enumerate() {
            let i = (iy as usize + k) * self.w + ix as usize;
            let (p, q) = (&self.px[i..i + N + 1], &self.px[i + self.w..i + self.w + N + 1]);
            for (k, s) in row.iter_mut().enumerate() {
                *s = a * p[k] as f32 + b * p[k + 1] as f32 + c * q[k] as f32 + d * q[k + 1] as f32;
            }
        }
    }
}

/// Fractions and whole numbers of a position. Much quicker than `floor` on older processors.
fn split(x: f32, y: f32) -> (f32, f32, isize, isize) {
    let whole = |v: f32| v as i32 - (v < 0.) as i32;
    let (a, b) = (whole(x), whole(y));
    (x - a as f32, y - b as f32, a as isize, b as isize)
}

pub struct Pyramid(Vec<Plane>);
impl Pyramid {
    pub fn new(px: &[u8], w: usize, h: usize) -> Pyramid {
        let mut list = vec![Plane { w, h, px: px.to_vec() }];
        while list.len() < LEVELS && list.last().unwrap().w.min(list.last().unwrap().h) >= 48 {
            list.push(list.last().unwrap().half());
        }
        Pyramid(list)
    }
}

fn on_level(v: f32, level: usize) -> f32 {
    (v + 0.5) / (1 << level) as f32 - 0.5
}

/// How alike two patches are once brightness and contrast are set aside.
fn likeness(seen: &[f32; AREA], want: &[f32; AREA]) -> f32 {
    let (ms, mt) = (seen.iter().sum::<f32>() / AREA as f32, want.iter().sum::<f32>() / AREA as f32);
    let (mut st, mut ss, mut tt) = (0f32, 0f32, 0f32);
    for (s, t) in seen.iter().zip(want) {
        st += (s - ms) * (t - mt);
        ss += (s - ms).powi(2);
        tt += (t - mt).powi(2);
    }
    st / (ss * tt).sqrt().max(1.)
}

/// Where a mark at (x, y) in one picture went in the next, starting from a guess.
/// Coarse to fine and shift only, which is plenty between neighboring pictures.
fn step(was: &Pyramid, now: &Pyramid, from: (f32, f32), guess: (f32, f32)) -> Option<(f32, f32)> {
    let mut at = guess;
    for level in (0..was.0.len()).rev() {
        let (a, b) = (&was.0[level], &now.0[level]);
        let (fx, fy) = (on_level(from.0, level), on_level(from.1, level));
        let (mut value, mut gx, mut gy) = ([0f32; AREA], [0f32; AREA], [0f32; AREA]);
        let mut wide = [0f32; (SIDE + 2) * (SIDE + 2)];
        a.square::<{ SIDE + 2 }>(fx - HALF as f32 - 1., fy - HALF as f32 - 1., &mut wide);
        let (mut xx, mut xy, mut yy) = (0f32, 0f32, 0f32);
        for i in 0..AREA {
            let k = (i / SIDE + 1) * (SIDE + 2) + i % SIDE + 1;
            value[i] = wide[k];
            gx[i] = (wide[k + 1] - wide[k - 1]) / 2.;
            gy[i] = (wide[k + SIDE + 2] - wide[k - SIDE - 2]) / 2.;
            xx += gx[i] * gx[i];
            xy += gx[i] * gy[i];
            yy += gy[i] * gy[i];
        }
        let det = xx * yy - xy * xy;
        let least = ((xx + yy) - ((xx - yy).powi(2) + 4. * xy * xy).sqrt()) / 2.;
        if least < 0.3 * AREA as f32 {
            continue;
        }
        let (mut px, mut py) = (on_level(at.0, level), on_level(at.1, level));
        let mut seen = [0f32; AREA];
        for _ in 0..8 {
            b.square::<SIDE>(px - HALF as f32, py - HALF as f32, &mut seen);
            let off = seen.iter().zip(&value).map(|(s, v)| s - v).sum::<f32>() / AREA as f32;
            let (mut ex, mut ey) = (0f32, 0f32);
            for (i, s) in seen.iter().enumerate() {
                let e = s - value[i] - off;
                ex += e * gx[i];
                ey += e * gy[i];
            }
            let (dx, dy) = (((yy * ex - xy * ey) / det).clamp(-3., 3.), ((xx * ey - xy * ex) / det).clamp(-3., 3.));
            px -= dx;
            py -= dy;
            if dx.abs() + dy.abs() < 0.03 {
                break;
            }
        }
        if level == 0 && likeness(&seen, &value) < 0.7 {
            return None;
        }
        let size = (1 << level) as f32;
        at = ((px + 0.5) * size - 0.5, (py + 0.5) * size - 0.5);
    }
    Some(at)
}

/// The mark as first seen, ready to be matched under shift, turn, stretch and skew.
struct Anchor {
    value: [f32; AREA],
    slope: Box<[[f32; 6]; AREA]>,
    inverse: nalgebra::Matrix6<f32>,
}
impl Anchor {
    fn new(p: &Plane, x: f32, y: f32) -> Option<Anchor> {
        let (mut value, mut slope) = ([0f32; AREA], Box::new([[0f32; 6]; AREA]));
        let mut h = nalgebra::Matrix6::<f32>::zeros();
        let mut mean = [0f32; 6];
        for i in 0..AREA {
            let (u, v) = ((i % SIDE) as f32 - HALF as f32, (i / SIDE) as f32 - HALF as f32);
            value[i] = p.blend(x + u, y + v);
            let gx = (p.blend(x + u + 1., y + v) - p.blend(x + u - 1., y + v)) / 2.;
            let gy = (p.blend(x + u, y + v + 1.) - p.blend(x + u, y + v - 1.)) / 2.;
            slope[i] = [gx, gy, gx * u, gx * v, gy * u, gy * v];
            (0..6).for_each(|k| mean[k] += slope[i][k] / AREA as f32);
        }
        // Without their averages, a change of brightness does not look like movement.
        for s in slope.iter_mut() {
            (0..6).for_each(|k| s[k] -= mean[k]);
            for r in 0..6 {
                for c in 0..6 {
                    h[(r, c)] += s[r] * s[c];
                }
            }
        }
        // Stretch is only trusted where the mark really shows it.
        for k in 2..6 {
            h[(k, k)] += 60. * AREA as f32;
        }
        Some(Anchor { value, slope, inverse: h.try_inverse()? })
    }

    /// Improve a position and shape against the current picture. None if it no longer looks the same.
    fn refine(&self, p: &Plane, at: (f32, f32), shape: [f32; 4]) -> Option<((f32, f32), [f32; 4])> {
        let ((mut x, mut y), mut a) = (at, shape);
        let mut seen = [0f32; AREA];
        for round in 0..12 {
            let mut off = 0.;
            for (i, s) in seen.iter_mut().enumerate() {
                let (u, v) = ((i % SIDE) as f32 - HALF as f32, (i / SIDE) as f32 - HALF as f32);
                *s = p.blend(x + a[0] * u + a[1] * v, y + a[2] * u + a[3] * v);
                off += *s - self.value[i];
            }
            off /= AREA as f32;
            let mut g = nalgebra::Vector6::<f32>::zeros();
            for (i, s) in seen.iter().enumerate() {
                let e = s - self.value[i] - off;
                (0..6).for_each(|k| g[k] += e * self.slope[i][k]);
            }
            let d = self.inverse * g;
            let (dx, dy) = (d[0].clamp(-2., 2.), d[1].clamp(-2., 2.));
            // Undo the small change inside the current one: A <- A (I + D)^-1.
            let (p1, p2, p3, p4) = (1. + d[2], d[3], d[4], 1. + d[5]);
            let det = p1 * p4 - p2 * p3;
            if det.abs() < 0.3 {
                return None;
            }
            let inv = [p4 / det, -p2 / det, -p3 / det, p1 / det];
            let b = [a[0] * inv[0] + a[1] * inv[2], a[0] * inv[1] + a[1] * inv[3], a[2] * inv[0] + a[3] * inv[2], a[2] * inv[1] + a[3] * inv[3]];
            x -= b[0] * dx + b[1] * dy;
            y -= b[2] * dx + b[3] * dy;
            a = b;
            if dx.abs() + dy.abs() < 0.004 && round > 1 {
                break;
            }
        }
        let size = (a[0] * a[3] - a[1] * a[2]).abs().sqrt();
        let far = (x - at.0).hypot(y - at.1);
        (likeness(&seen, &self.value) > 0.85 && (0.45..2.2).contains(&size) && far < 4.).then_some(((x, y), a))
    }
}

/// One mark's path. Positions are from the middle of the picture, in tracking pixels.
#[derive(Clone, Debug)]
pub struct Track {
    pub first: usize,
    pub path: Vec<Option<(f32, f32)>>,
}
impl Track {
    pub fn at(&self, frame: usize) -> Option<(f64, f64)> {
        let p = (*self.path.get(frame.checked_sub(self.first)?)?)?;
        Some((p.0 as f64, p.1 as f64))
    }
}

impl Track {
    /// Keep only what lies between two pictures, counted from the first of them. False if
    /// too little is left.
    pub fn crop(&mut self, from: usize, to: usize) -> bool {
        self.path.truncate((to + 1).saturating_sub(self.first));
        self.path.drain(..from.saturating_sub(self.first).min(self.path.len()));
        self.first = self.first.saturating_sub(from);
        self.path.iter().flatten().count() >= 3
    }
}

struct Live {
    track: Track,
    at: (f32, f32),
    speed: (f32, f32),
    shape: [f32; 4],
    anchor: Anchor,
    missed: usize,
    lost: bool,
}
impl Live {
    fn new(p: &Plane, x: f32, y: f32, frame: usize) -> Option<Live> {
        let track = Track { first: frame, path: vec![Some((x, y))] };
        Some(Live { track, at: (x, y), speed: (0., 0.), shape: [1., 0., 0., 1.], anchor: Anchor::new(p, x, y)?, missed: 0, lost: false })
    }
    fn follow(&mut self, was: &Pyramid, now: &Pyramid) {
        let guess = (self.at.0 + self.speed.0, self.at.1 + self.speed.1);
        let p = &now.0[0];
        let edge = HALF as f32 + 2.;
        let inside = |q: (f32, f32)| q.0 > edge && q.1 > edge && q.0 < p.w as f32 - 1. - edge && q.1 < p.h as f32 - 1. - edge;
        let Some(next) = step(was, now, self.at, guess).filter(|q| inside(*q)) else {
            self.lost = true;
            return;
        };
        let good = self.anchor.refine(p, next, self.shape).filter(|g| inside(g.0));
        let found = good.map_or(next, |g| g.0);
        self.speed = (found.0 - self.at.0, found.1 - self.at.1);
        self.at = found;
        match good {
            Some((q, shape)) => {
                (self.shape, self.missed) = (shape, 0);
                self.track.path.push(Some(q));
            }
            None => {
                self.missed += 1;
                self.lost = self.missed > PATIENCE;
                self.track.path.push(None);
            }
        }
    }
}

/// An area to leave alone, in tracking pixels and picture numbers.
#[derive(Clone, Debug)]
pub struct Ignore {
    pub x: (f32, f32),
    pub y: (f32, f32),
    pub frames: (usize, usize),
}
impl Ignore {
    fn has(&self, frame: usize, q: (f32, f32)) -> bool {
        frame >= self.frames.0 && frame <= self.frames.1 && q.0 >= self.x.0 && q.0 <= self.x.1 && q.1 >= self.y.0 && q.1 <= self.y.1
    }
}

pub struct Tracker {
    size: (usize, usize),
    cell: usize,
    was: Option<Pyramid>,
    live: Vec<Live>,
    done: Vec<Track>,
    ignore: Vec<Ignore>,
    pub frames: usize,
    /// Pictures where nearly every mark vanished at once.
    pub breaks: Vec<usize>,
    /// A picture that may be one, and how many marks there were before it.
    doubt: Option<(usize, usize)>,
    /// How many marks were being followed in each picture.
    pub counts: Vec<usize>,
}
impl Tracker {
    pub fn new(size: (usize, usize), points: usize, ignore: Vec<Ignore>) -> Tracker {
        let cell = ((size.0 * size.1) as f64 / points as f64).sqrt().round().max(12.) as usize;
        Tracker { size, cell, was: None, live: vec![], done: vec![], ignore, frames: 0, breaks: vec![], doubt: None, counts: vec![] }
    }

    pub fn add(&mut self, px: &[u8]) {
        let now = Pyramid::new(px, self.size.0, self.size.1);
        let frame = self.frames;
        if let Some(was) = &self.was {
            let before = self.live.len();
            crate::each(&mut self.live, |l| l.follow(was, &now));
            for l in &mut self.live {
                l.lost |= self.ignore.iter().any(|i| i.has(frame, l.at));
            }
            // A cut and a blurred picture look alike at first. After a blur the marks come back.
            let old = |since: usize| self.live.iter().filter(|l| !l.lost && l.missed == 0 && l.track.first < since).count();
            match self.doubt {
                Some((at, count)) if frame >= at + 3 => {
                    if old(at) * 6 < count {
                        self.breaks.push(at);
                    }
                    self.doubt = None;
                }
                None if before >= 30 && old(frame) * 6 < before => self.doubt = Some((frame, before)),
                _ => {}
            }
            let (lost, kept) = std::mem::take(&mut self.live).into_iter().partition(|l| l.lost);
            self.live = kept;
            self.done.extend(Vec::into_iter(lost).map(|l: Live| l.track));
        }
        self.refill(&now.0[0], frame);
        self.counts.push(self.live.len());
        self.was = Some(now);
        self.frames += 1;
    }

    /// Start a new mark in every part of the picture that has none.
    fn refill(&mut self, p: &Plane, frame: usize) {
        let (columns, rows) = (p.w.div_ceil(self.cell), p.h.div_ceil(self.cell));
        let mut full = vec![false; columns * rows];
        for l in &self.live {
            full[l.at.1 as usize / self.cell * columns + l.at.0 as usize / self.cell] = true;
        }
        let empty: Vec<usize> = (0..full.len()).filter(|i| !full[*i]).collect();
        if frame > 0 && !frame.is_multiple_of(4) && empty.len() * 6 < full.len() {
            return;
        }
        let edge = HALF as usize + 3;
        let mut found: Vec<(usize, Option<Live>)> = empty.into_iter().map(|i| (i, None)).collect();
        let (cell, ignore, live) = (self.cell, &self.ignore, &self.live);
        crate::each(&mut found, |(i, new)| {
            let (cx, cy) = (*i % columns * cell, *i / columns * cell);
            let mut best = (0f32, 0, 0);
            for y in (cy.max(edge)..(cy + cell).min(p.h - edge)).step_by(3) {
                for x in (cx.max(edge)..(cx + cell).min(p.w - edge)).step_by(3) {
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
            let q = (best.1 as f32, best.2 as f32);
            let near = live.iter().any(|l| (l.at.0 - q.0).abs() + (l.at.1 - q.1).abs() < cell as f32 * 0.5);
            if best.0 > 800. && !near && !ignore.iter().any(|i| i.has(frame, q)) {
                *new = Live::new(p, q.0, q.1, frame);
            }
        });
        self.live.extend(found.into_iter().filter_map(|f| f.1));
    }

    /// Every path of three pictures or more, measured from the middle of the picture.
    pub fn finish(mut self) -> Vec<Track> {
        self.done.extend(self.live.into_iter().map(|l| l.track));
        let (mx, my) = ((self.size.0 as f32 - 1.) / 2., (self.size.1 as f32 - 1.) / 2.);
        self.done.retain(|t| t.path.iter().flatten().count() >= 3);
        for q in self.done.iter_mut().flat_map(|t| t.path.iter_mut().flatten()) {
            *q = (q.0 - mx, q.1 - my);
        }
        self.done
    }
}

/// Follow one chosen spot both ways through a list of pictures. Positions as in `Track`.
pub fn follow_spot(list: &[Pyramid], start: usize, spot: (f64, f64)) -> Option<Track> {
    let p = &list[start].0[0];
    let (mx, my) = ((p.w as f32 - 1.) / 2., (p.h as f32 - 1.) / 2.);
    let (x, y) = (spot.0 as f32 + mx, spot.1 as f32 + my);
    let mut path = vec![None; list.len()];
    path[start] = Some((spot.0 as f32, spot.1 as f32));
    let ways: [Vec<usize>; 2] = [(start + 1..list.len()).collect(), (0..start).rev().collect()];
    for way in ways {
        let (mut live, mut last) = (Live::new(p, x, y, start)?, start);
        for i in way {
            live.follow(&list[last], &list[i]);
            if live.lost {
                break;
            }
            path[i] = live.track.path.last().unwrap().map(|q| (q.0 - mx, q.1 - my));
            last = i;
        }
    }
    Some(Track { first: 0, path })
}
