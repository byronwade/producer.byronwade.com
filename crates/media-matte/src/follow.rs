//! Following a flat-ish patch of picture from the frame where a person placed the mask.
//! Small squares of detail are matched against that first frame, not the last one, so
//! errors do not pile up. A square that is covered up simply stops agreeing with the rest.
use crate::geom::{fit_most, Mat, Model, P};

pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub v: Vec<u8>,
}

impl Gray {
    fn half(&self) -> Gray {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut v = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.v[y * 2 * self.w..], &self.v[(y * 2 + 1) * self.w..]);
            v.extend((0..w).map(|x| ((a[x * 2] as u16 + a[x * 2 + 1] as u16 + b[x * 2] as u16 + b[x * 2 + 1] as u16 + 2) / 4) as u8));
        }
        Gray { w, h, v }
    }
    /// Brightness at a point where pixel 0 covers 0 to 1. Outside, the edge repeats.
    fn at(&self, x: f32, y: f32) -> f32 {
        let (x, y) = ((x - 0.5).clamp(0., self.w as f32 - 1.001), (y - 0.5).clamp(0., self.h as f32 - 1.001));
        let (i, j) = (x as usize, y as usize);
        let (fx, fy) = (x - i as f32, y - j as f32);
        let k = j * self.w + i;
        let (a, b, c, d) = (self.v[k] as f32, self.v[k + 1] as f32, self.v[k + self.w] as f32, self.v[k + self.w + 1] as f32);
        (a + (b - a) * fx) * (1. - fy) + (c + (d - c) * fx) * fy
    }
}

/// The same picture at full, half, quarter and eighth size.
pub struct Stack(pub Vec<Gray>);
impl Stack {
    pub fn new(w: usize, h: usize, v: Vec<u8>) -> Stack {
        let mut all = vec![Gray { w, h, v }];
        while all.len() < 4 && all.last().unwrap().w.min(all.last().unwrap().h) >= 48 {
            all.push(all.last().unwrap().half());
        }
        Stack(all)
    }
}

const R: i32 = 5;
const SIDE: usize = 11;
const COUNT: f32 = (SIDE * SIDE) as f32;

/// One square of the first picture, evened out to zero mean and unit size.
#[derive(Clone)]
struct Square {
    at: P,
    v: Vec<Option<[f32; SIDE * SIDE]>>,
}

struct Reference {
    /// From the first picture to the one this reference was taken from.
    base: Mat,
    squares: Vec<Square>,
    /// A coarse look at the whole region, for finding it again anywhere.
    whole: Vec<(P, f32)>,
    level: usize,
    top: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Match {
    pub map: Mat,
    /// Share of the squares that agree, times how well they match. 0 to 1.
    pub confidence: f64,
    pub likeness: f64,
    pub share: f64,
}

pub struct Follower {
    model: Model,
    refs: Vec<Reference>,
    region: Vec<P>,
}

fn even(v: &mut [f32]) -> bool {
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    let size = v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>().sqrt();
    if size < 1.2 * (v.len() as f32).sqrt() {
        return false;
    }
    v.iter_mut().for_each(|x| *x = (*x - mean) / size);
    true
}

/// Corners and other detail inside the region, best first and spread out.
fn detail(g: &Gray, inside: &[bool], most: usize) -> Vec<P> {
    let (w, h) = (g.w, g.h);
    let (mut x0, mut y0, mut x1, mut y1, mut area) = (w, h, 0, 0, 0usize);
    for (i, _) in inside.iter().enumerate().filter(|i| *i.1) {
        let (x, y) = (i % w, i / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        area += 1;
    }
    let edge = (R + 4) as usize;
    (x0, y0, x1, y1) = (x0.max(edge), y0.max(edge), x1.min(w.saturating_sub(edge)), y1.min(h.saturating_sub(edge)));
    if area == 0 || x1 <= x0 || y1 <= y0 {
        return vec![];
    }
    let slope = |x: usize, y: usize| {
        let p = |x: usize, y: usize| g.v[y * w + x] as f32;
        ((p(x + 1, y) - p(x - 1, y)) / 2., (p(x, y + 1) - p(x, y - 1)) / 2.)
    };
    // Running sums of the slope products over 7 by 7 squares.
    let (bw, bh) = (x1 - x0 + 8, y1 - y0 + 8);
    let mut sums = vec![[0f64; 3]; (bw + 1) * (bh + 1)];
    for y in 0..bh {
        let mut row = [0f64; 3];
        for x in 0..bw {
            let (a, b) = slope((x + x0 - 3).min(w - 2), (y + y0 - 3).min(h - 2));
            for (s, v) in row.iter_mut().zip([a * a, a * b, b * b]) {
                *s += v as f64;
            }
            let up = sums[y * (bw + 1) + x + 1];
            sums[(y + 1) * (bw + 1) + x + 1] = [0, 1, 2].map(|k| up[k] + row[k]);
        }
    }
    let mut found = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            if !inside[y * w + x] {
                continue;
            }
            let (i, j) = (x - x0, y - y0);
            let s = |x: usize, y: usize| sums[y * (bw + 1) + x];
            let (a, b, c, d) = (s(i, j), s(i + 7, j), s(i, j + 7), s(i + 7, j + 7));
            let t = [0, 1, 2].map(|k| (d[k] - b[k] - c[k] + a[k]) / 49.);
            let low = (t[0] + t[2]) / 2. - (((t[0] - t[2]) / 2.).powi(2) + t[1] * t[1]).sqrt();
            if low > 2. {
                found.push((low, x, y));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let apart = ((area as f64 / most as f64).sqrt() * 0.75).max(3.);
    let cell = apart.ceil() as usize;
    let (cw, ch) = (w / cell + 1, h / cell + 1);
    let mut grid: Vec<Vec<P>> = vec![vec![]; cw * ch];
    let mut out: Vec<P> = Vec::new();
    for (_, x, y) in found {
        let (i, j) = (x / cell, y / cell);
        let p = [x as f64 + 0.5, y as f64 + 0.5];
        let close = (j.saturating_sub(1)..(j + 2).min(ch)).any(|b| (i.saturating_sub(1)..(i + 2).min(cw))
            .any(|a| grid[b * cw + a].iter().any(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < apart)));
        if !close {
            grid[j * cw + i].push(p);
            out.push(p);
            if out.len() == most {
                break;
            }
        }
    }
    out
}

impl Reference {
    fn new(s: &Stack, inside: &[bool], base: Mat) -> Reference {
        let g = &s.0[0];
        let squares: Vec<Square> = detail(g, inside, 90).into_iter().map(|at| {
            let v = s.0.iter().enumerate().map(|(l, g)| {
                let k = (1 << l) as f32;
                let mut v = [0.; SIDE * SIDE];
                for (i, v) in v.iter_mut().enumerate() {
                    let (x, y) = ((i % SIDE) as i32 - R, (i / SIDE) as i32 - R);
                    *v = g.at(at[0] as f32 / k + x as f32, at[1] as f32 / k + y as f32);
                }
                even(&mut v).then_some(v)
            }).collect();
            Square { at, v }
        }).collect();
        let area = inside.iter().filter(|i| **i).count() as f64;
        let across = area.sqrt();
        // The square must not be much bigger than the region at the coarsest size used.
        let top = (0..s.0.len()).rev().find(|l| (SIDE << l) as f64 <= across * 0.75).unwrap_or(0);
        let level = (0..s.0.len()).rev().find(|l| across / (1 << l) as f64 >= 28.).unwrap_or(0);
        let g = &s.0[level];
        let k = 1 << level;
        let step = ((across / k as f64) / 16.).ceil().max(1.) as usize;
        let mut whole = Vec::new();
        for y in (0..g.h).step_by(step) {
            for x in (0..g.w).step_by(step) {
                if inside[(y * k + k / 2).min(s.0[0].h - 1) * s.0[0].w + (x * k + k / 2).min(s.0[0].w - 1)] {
                    whole.push(([(x as f64 + 0.5) * k as f64, (y as f64 + 0.5) * k as f64], g.v[y * g.w + x] as f32));
                }
            }
        }
        let mut v: Vec<f32> = whole.iter().map(|p| p.1).collect();
        if v.len() < 40 || !even(&mut v) {
            whole.clear();
        }
        whole.iter_mut().zip(v).for_each(|(p, v)| p.1 = v);
        Reference { base, squares, whole, level, top }
    }

    /// Best offset of one square near where `map` puts it. Returns the matched point and likeness.
    fn seek(&self, sq: &Square, s: &Stack, map: &Mat, level: usize, reach: i32) -> Option<(P, f32)> {
        let want = sq.v[level].as_ref()?;
        let g = &s.0[level];
        let k = (1 << level) as f64;
        let c = map.at(sq.at);
        let margin = 2. * k;
        if c[0] < margin || c[1] < margin || c[0] > g.w as f64 * k - margin || c[1] > g.h as f64 * k - margin {
            return None;
        }
        let (dx, dy) = (map.at([sq.at[0] + 1., sq.at[1]]), map.at([sq.at[0], sq.at[1] + 1.]));
        let (ax, ay) = ((dx[0] - c[0]) as f32, (dx[1] - c[1]) as f32);
        let (bx, by) = ((dy[0] - c[0]) as f32, (dy[1] - c[1]) as f32);
        let (cx, cy) = ((c[0] / k) as f32, (c[1] / k) as f32);
        let half = R + reach;
        let side = (2 * half + 1) as usize;
        let mut seen = vec![0f32; side * side];
        for j in 0..side {
            for i in 0..side {
                let (x, y) = ((i as i32 - half) as f32, (j as i32 - half) as f32);
                seen[j * side + i] = g.at(cx + ax * x + bx * y, cy + ay * x + by * y);
            }
        }
        let n = (2 * reach + 1) as usize;
        let mut score = vec![-1f32; n * n];
        let mut best = (0, -1f32);
        for j in 0..n {
            for i in 0..n {
                let (mut sum, mut square, mut dot) = (0f32, 0f32, 0f32);
                for y in 0..SIDE {
                    let row = &seen[(j + y) * side + i..][..SIDE];
                    for (a, b) in row.iter().zip(&want[y * SIDE..][..SIDE]) {
                        sum += a;
                        square += a * a;
                        dot += a * b;
                    }
                }
                let spread = square - sum * sum / COUNT;
                if spread > COUNT {
                    let v = dot / spread.sqrt();
                    score[j * n + i] = v;
                    if v > best.1 {
                        best = (j * n + i, v);
                    }
                }
            }
        }
        let (i, j) = (best.0 % n, best.0 / n);
        let peak = |a: f32, b: f32, c: f32| {
            let d = a - 2. * b + c;
            if a > -1. && c > -1. && d < -1e-6 { ((a - c) / (2. * d)).clamp(-0.5, 0.5) } else { 0. }
        };
        // A best match on the rim means the true one may lie outside the search.
        if best.1 < 0.6 || (reach > 1 && (i == 0 || j == 0 || i == n - 1 || j == n - 1)) {
            return None;
        }
        let fx = if i > 0 && i < n - 1 { peak(score[best.0 - 1], best.1, score[best.0 + 1]) } else { 0. };
        let fy = if j > 0 && j < n - 1 { peak(score[best.0 - n], best.1, score[best.0 + n]) } else { 0. };
        let (ox, oy) = (((i as i32 - reach) as f32 + fx) as f64 * k, ((j as i32 - reach) as f32 + fy) as f64 * k);
        Some((map.at([sq.at[0] + ox, sq.at[1] + oy]), best.1))
    }

    /// Improve `guess`, a map from this reference's picture to the new one.
    fn refine(&self, s: &Stack, guess: Mat, model: Model, reach: i32) -> Option<Match> {
        let mut map = guess;
        let mut last = None;
        let mut passes: Vec<(usize, i32)> = (0..=self.top).rev().map(|l| (l, if l == self.top { reach } else { 2 })).collect();
        passes.push((0, 1));
        for (step, (level, reach)) in passes.iter().enumerate() {
            // The first look needs only enough squares to agree on a direction.
            let every = if step == 0 && *reach > 6 { (self.squares.len() / 30).max(1) } else { 1 };
            let mut near = 0usize;
            let mut pairs = Vec::new();
            let mut likes = Vec::new();
            for sq in self.squares.iter().step_by(every) {
                let c = map.at(sq.at);
                if c[0] >= 0. && c[1] >= 0. && c[0] < s.0[0].w as f64 && c[1] < s.0[0].h as f64 {
                    near += 1;
                }
                if let Some((q, like)) = self.seek(sq, s, &map, *level, *reach) {
                    pairs.push((map.at(sq.at), q));
                    likes.push(like as f64);
                }
            }
            let coarse = if step == 0 && *reach > 4 && model == Model::Perspective { Model::All } else { model };
            let slack = 1.5 * (1 << level) as f64;
            let fitted = fit_most(coarse, &pairs, slack)?;
            let mut good: Vec<bool> = fitted.1;
            let mut change = fitted.0;
            let count = good.iter().filter(|g| **g).count();
            // Tilt needs many well-spread points. Otherwise move the last tilt as a whole.
            if coarse == Model::Perspective && count < 14 {
                (change, good) = fit_most(Model::All, &pairs, slack)?;
            }
            let count = good.iter().filter(|g| **g).count();
            let needed = if model == Model::Position { 4 } else { 6 };
            if count < needed.max(near / 4) || near == 0 {
                return None;
            }
            map = change.after(&map);
            let like = good.iter().zip(&likes).filter(|x| *x.0).map(|x| x.1).sum::<f64>() / count as f64;
            let share = count as f64 / near as f64;
            last = Some(Match { map, confidence: share * like, likeness: like, share });
        }
        last
    }

    /// Look over the allowed part of the picture for the region. Returns likely places, best first.
    fn hunt(&self, s: &Stack, center: P, looks: &[(f64, f64)], tilt: &Mat, allowed: &dyn Fn(P) -> bool) -> Vec<Mat> {
        if self.whole.is_empty() {
            return vec![];
        }
        let g = &s.0[self.level];
        let k = (1 << self.level) as f64;
        let mut found: Vec<(f32, Mat)> = Vec::new();
        let moved = tilt.at(center);
        let still = Mat::shift(-moved[0], -moved[1]).after(tilt);
        for (size, turn) in looks {
            let (sin, cos) = turn.to_radians().sin_cos();
            let shape = Mat([size * cos, -size * sin, 0., size * sin, size * cos, 0., 0., 0., 1.]).after(&still);
            let near: Vec<(i32, i32, f32)> = self.whole.iter().map(|(p, v)| {
                let q = shape.at(*p);
                ((q[0] / k).round() as i32, (q[1] / k).round() as i32, *v)
            }).collect();
            let step = 2;
            for y in (0..g.h as i32).step_by(step) {
                for x in (0..g.w as i32).step_by(step) {
                    if !allowed([(x as f64 + 0.5) * k, (y as f64 + 0.5) * k]) {
                        continue;
                    }
                    // Part of the region may lie outside the picture, so both sides are evened out here.
                    let (mut n, mut sum, mut square, mut dot, mut want, mut wide) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
                    for (dx, dy, v) in &near {
                        let (px, py) = (x + dx, y + dy);
                        if px >= 0 && py >= 0 && px < g.w as i32 && py < g.h as i32 {
                            let a = g.v[py as usize * g.w + px as usize] as f32;
                            n += 1.;
                            sum += a;
                            square += a * a;
                            dot += a * v;
                            want += v;
                            wide += v * v;
                        }
                    }
                    if n < near.len() as f32 * 0.6 {
                        continue;
                    }
                    let spread = square - sum * sum / n;
                    let v = (dot - sum * want / n) / (spread.max(n) * (wide - want * want / n).max(1e-6)).sqrt();
                    if v > 0.45 {
                        found.push((v, Mat::shift((x as f64 + 0.5) * k, (y as f64 + 0.5) * k).after(&shape)));
                    }
                }
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<Mat> = Vec::new();
        for (_, m) in found {
            let p = m.at(center);
            if out.iter().all(|o| { let q = o.at(center); (q[0] - p[0]).hypot(q[1] - p[1]) > 8. * k }) {
                out.push(m);
                if out.len() == 12 {
                    break;
                }
            }
        }
        out
    }
}

/// Whether something last seen at `from` with this speed could be at `to` after `count` frames out of
/// sight. It may have stopped, gone on, or turned a little: anywhere along its way, give or take its own size.
pub fn within_reach(from: P, speed: P, size: f64, count: usize, to: P) -> bool {
    let way = speed.map(|v| v * count as f64);
    let long = way[0].hypot(way[1]);
    let (x, y) = (to[0] - from[0], to[1] - from[1]);
    let k = if long > 0. { ((x * way[0] + y * way[1]) / (long * long)).clamp(0., 1.) } else { 0. };
    (x - way[0] * k).hypot(y - way[1] * k) < size + (long / 2.).min(size / 2.)
}

/// The side of a square as large as the outline's surroundings.
pub fn span(outline: &[P]) -> f64 {
    let wide = |k: usize| outline.iter().map(|p| p[k]).fold(f64::MIN, f64::max) - outline.iter().map(|p| p[k]).fold(f64::MAX, f64::min);
    (wide(0) * wide(1)).sqrt()
}

impl Follower {
    /// `inside` marks the region in this picture. None when it holds too little detail to follow.
    pub fn new(s: &Stack, inside: &[bool], outline: &[P], model: Model) -> Option<Follower> {
        let first = Reference::new(s, inside, Mat::ONE);
        let enough = if model == Model::Position { 4 } else { 6 };
        (first.squares.len() >= enough).then(|| Follower { model, refs: vec![first], region: outline.to_vec() })
    }

    fn sane(&self, m: &Match) -> bool {
        let c = crate::shape::center(&self.region);
        let growth = m.map.growth(c);
        let far = self.region.iter().map(|p| m.map.at(*p)).all(|p| p[0].abs() < 1e5 && p[1].abs() < 1e5);
        far && (0.004..250.).contains(&growth)
    }

    /// Find the region in the next picture, starting from where it is expected.
    pub fn step(&self, s: &Stack, guess: Mat) -> Option<Match> {
        let mut best: Option<Match> = None;
        for reach in [4, 12] {
            for r in self.refs.iter().rev() {
                let start = guess.after(&r.base.back());
                if let Some(mut m) = r.refine(s, start, self.model, reach) {
                    m.map = m.map.after(&r.base);
                    if self.sane(&m) && best.is_none_or(|b| m.confidence > b.confidence) {
                        best = Some(m);
                    }
                }
                // The newest look usually matches; the older ones are for when it does not.
                if best.is_some_and(|b| b.confidence > 0.5) {
                    return best;
                }
            }
            if best.is_some() {
                break;
            }
        }
        best
    }

    /// Look for the region anywhere, after it was hidden. Stricter than following it.
    /// `turn` counts the tries, so each one also checks other sizes and angles.
    /// `near` says where its middle may be: an exact copy elsewhere looks just as good.
    pub fn find(&self, s: &Stack, last: Mat, turn: usize, near: &dyn Fn(P) -> bool) -> Option<Match> {
        const OTHERS: [(f64, f64); 8] = [(1.25, 0.), (1., 15.), (0.8, 0.), (1., -15.), (1.25, 15.), (0.8, -15.), (1.25, -15.), (0.8, 15.)];
        let k = turn * 2 % 8;
        let looks = [(1., 0.), OTHERS[k], OTHERS[k + 1]];
        let c = crate::shape::center(&self.region);
        let mut best: Option<Match> = None;
        for r in [self.refs.last()?, &self.refs[0]] {
            let base = r.base.back();
            for start in r.hunt(s, r.base.at(c), &looks, &last.after(&base), near) {
                if let Some(mut m) = r.refine(s, start, self.model, 3) {
                    m.map = m.map.after(&r.base);
                    if m.share > 0.4 && m.likeness > 0.78 && near(m.map.at(c)) && self.sane(&m) && best.is_none_or(|b| m.confidence > b.confidence) {
                        best = Some(m);
                    }
                }
            }
            if best.is_some() || self.refs.len() == 1 {
                break;
            }
        }
        best
    }

    /// Whether the picture has changed enough that a fresh look would help.
    pub fn stale(&self, m: &Match) -> bool {
        let Some(r) = self.refs.last() else { return false };
        let c = crate::shape::center(&self.region);
        let growth = m.map.growth(c) / r.base.growth(c);
        m.share > 0.7 && (m.likeness < 0.86 || !(0.6..1.7).contains(&growth))
    }

    /// Take a fresh look at the region where it is now.
    pub fn refresh(&mut self, s: &Stack, m: &Match, inside: &[bool]) {
        let fresh = Reference::new(s, inside, m.map);
        if fresh.squares.len() >= 8 {
            if self.refs.len() > 4 {
                self.refs.remove(1);
            }
            self.refs.push(fresh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smooth random detail, several sizes at once.
    fn cloth(seed: u32, x: f64, y: f64) -> f64 {
        let dot = |i: i64, j: i64, k: u32| {
            let mut n = (i as u32).wrapping_mul(374761393) ^ (j as u32).wrapping_mul(668265263) ^ (seed * 97 + k).wrapping_mul(2246822519);
            n = (n ^ (n >> 13)).wrapping_mul(1274126177);
            ((n ^ (n >> 16)) & 0xffff) as f64 / 65535.
        };
        [(32., 60.), (12., 40.), (5., 20.)].iter().enumerate().map(|(k, (cell, size))| {
            let (u, v) = (x / cell, y / cell);
            let (i, j, fu, fv) = (u.floor() as i64, v.floor() as i64, u - u.floor(), v - v.floor());
            let top = dot(i, j, k as u32) * (1. - fu) + dot(i + 1, j, k as u32) * fu;
            let low = dot(i, j + 1, k as u32) * (1. - fu) + dot(i + 1, j + 1, k as u32) * fu;
            (top * (1. - fv) + low * fv) * size
        }).sum::<f64>() + 60.
    }

    #[test]
    fn finds_a_region_again_far_away() {
        let (w, h) = (640usize, 360usize);
        let scene = |m: &Mat| {
            let back = m.back();
            let v = (0..w * h).map(|i| {
                let p = back.at([(i % w) as f64 + 0.5, (i / w) as f64 + 0.5]);
                let on = (40. ..160.).contains(&p[0]) && (60. ..150.).contains(&p[1]);
                (if on { cloth(1, p[0], p[1]) } else { cloth(2, (i % w) as f64, (i / w) as f64) }) as u8
            }).collect();
            Stack::new(w, h, v)
        };
        let first = scene(&Mat::ONE);
        let inside: Vec<bool> = (0..w * h).map(|i| (40..160).contains(&(i % w)) && (60..150).contains(&(i / w))).collect();
        let outline = [[40., 60.], [160., 60.], [160., 150.], [40., 150.]];
        let f = Follower::new(&first, &inside, &outline, Model::All).unwrap();
        for (size, turn, x, y) in [(1f64, 0f64, 330., 120.), (1.08, 8., 400., 100.), (1., 0., 471., 63.)] {
            let (sin, cos) = turn.to_radians().sin_cos();
            let c = [100., 105.];
            let there = Mat([size * cos, -size * sin, 0., size * sin, size * cos, 0., 0., 0., 1.]).after(&Mat::shift(-c[0], -c[1]));
            let there = Mat::shift(c[0] + x, c[1] + y).after(&there);
            let m = f.find(&scene(&there), Mat::ONE, 0, &|_| true).unwrap_or_else(|| panic!("not found: size {size}, turn {turn}"));
            let off = outline.iter().map(|p| { let (a, b) = (m.map.at(*p), there.at(*p)); (a[0] - b[0]).hypot(a[1] - b[1]) }).fold(0., f64::max);
            println!("size {size} turn {turn}: {off:.2} px off, {m:?}");
            assert!(off < 1.);
        }
        // Nothing to find: it must say so.
        assert!(f.find(&scene(&Mat::shift(5000., 0.)), Mat::ONE, 0, &|_| true).is_none());
    }
}
