//! Lining one picture up with another by what is around the hole, and matching their light there.
use crate::{geom::{solve, Map}, hole::Spans, plan::small, track::Plane, video::{Info, Layout}};

/// One whole picture, ready to be taken from or worked on.
pub struct View {
    pub i: usize,
    pub px: Vec<u16>,
    /// Brightness at half and a quarter of the size, 0 to 255.
    half: Plane,
    quarter: Plane,
}

impl View {
    pub fn new(i: usize, px: Vec<u16>, info: &Info) -> View {
        let half = small(&px, info, 2);
        View { i, quarter: half.half(), half, px }
    }
    pub fn bytes(l: &Layout) -> usize {
        l.len() * 2 + l.w * l.h * 5 / 4
    }
}

/// A smooth curve through the four nearest pixels each way. Sharper than a straight blend. `None` too near the rim.
#[inline]
pub fn sample(px: &[u16], w: usize, h: usize, x: f32, y: f32) -> Option<f32> {
    let (fx, fy) = (x.floor(), y.floor());
    if fx < 0. || fy < 0. || fx > w as f32 - 2. || fy > h as f32 - 2. {
        return (x > -0.51 && y > -0.51 && x < w as f32 - 0.49 && y < h as f32 - 0.49)
            .then(|| px[(y.round().max(0.) as usize).min(h - 1) * w + (x.round().max(0.) as usize).min(w - 1)] as f32);
    }
    let (i, j, u, v) = (fx as usize, fy as usize, x - fx, y - fy);
    let curve = |t: f32| {
        let (a, b) = (t * t, t * t * t);
        [-0.5 * b + a - 0.5 * t, 1.5 * b - 2.5 * a + 1., -1.5 * b + 2. * a + 0.5 * t, 0.5 * b - 0.5 * a]
    };
    let (cx, cy) = (curve(u), curve(v));
    if i >= 1 && j >= 1 && i + 2 < w && j + 2 < h {
        let mut sum = 0.;
        for (r, k) in cy.iter().enumerate() {
            let p = &px[(j + r - 1) * w + i - 1..][..4];
            sum += k * (cx[0] * p[0] as f32 + cx[1] * p[1] as f32 + cx[2] * p[2] as f32 + cx[3] * p[3] as f32);
        }
        return Some(sum);
    }
    let p = |a: usize, b: usize| px[b.min(h - 1) * w + a.min(w - 1)] as f32;
    Some((p(i, j) * (1. - u) + p(i + 1, j) * u) * (1. - v) + (p(i, j + 1) * (1. - u) + p(i + 1, j + 1) * u) * v)
}

/// Points around a hole where the picture is known.
pub struct Ring {
    pub points: Vec<(f32, f32)>,
    /// Brightness and its slope at each level: full, half, quarter.
    level: [Vec<[f32; 3]>; 3],
    center: (f64, f64),
    size: f64,
}

impl Ring {
    pub fn new(points: Vec<(f32, f32)>, view: &View, l: &Layout, center: (f64, f64), size: f64) -> Ring {
        let step = 1. / l.step();
        let at = |x: usize, y: usize| view.px[y.min(l.h - 1) * l.w + x.min(l.w - 1)] as f32 * step;
        let full = points.iter().map(|p| {
            let (x, y) = (p.0 as usize, p.1 as usize);
            // A slope over two rows holds less grain.
            let row = |y: usize| (at(x + 1, y) - at(x.saturating_sub(1), y)) / 2.;
            let col = |x: usize| (at(x, y + 1) - at(x, y.saturating_sub(1))) / 2.;
            [at(x, y), (row(y) * 2. + row(y + 1) + row(y.saturating_sub(1))) / 4., (col(x) * 2. + col(x + 1) + col(x.saturating_sub(1))) / 4.]
        }).collect();
        let lower = |p: &Plane, k: f32| points.iter().map(|q| {
            let (x, y) = ((q.0 + 0.5) / k - 0.5, (q.1 + 0.5) / k - 0.5);
            [p.at(x, y), (p.at(x + 1., y) - p.at(x - 1., y)) / 2. / k, (p.at(x, y + 1.) - p.at(x, y - 1.)) / 2. / k]
        }).collect();
        Ring { level: [full, lower(&view.half, 2.), lower(&view.quarter, 4.)], points, center, size }
    }

    fn see(&self, view: &View, l: &Layout, level: usize, x: f64, y: f64) -> f32 {
        let (x, y) = (x as f32, y as f32);
        match level {
            0 => sample(&view.px, l.w, l.h, x, y).unwrap_or(0.) / l.step(),
            1 => view.half.at((x + 0.5) / 2. - 0.5, (y + 0.5) / 2. - 0.5),
            _ => view.quarter.at((x + 0.5) / 4. - 0.5, (y + 0.5) / 4. - 0.5),
        }
    }

    /// Which points the other picture shows too.
    fn shared(&self, map: &Map, l: &Layout, hole: &[&Spans]) -> Vec<u32> {
        self.points.iter().enumerate().filter(|(_, p)| {
            let (x, y) = map.at(p.0 as f64, p.1 as f64);
            x >= 2. && y >= 2. && x < l.w as f64 - 3. && y < l.h as f64 - 3. && !hole.iter().any(|h| h.has((x + 0.5) as usize, (y + 0.5) as usize))
        }).map(|p| p.0 as u32).collect()
    }

    /// What is left at each shared point after matching light.
    fn rest(&self, map: &Map, view: &View, l: &Layout, level: usize, used: &[u32]) -> Vec<f32> {
        let pairs: Vec<(f32, f32)> = used.iter().map(|i| {
            let p = self.points[*i as usize];
            let (x, y) = map.at(p.0 as f64, p.1 as f64);
            (self.see(view, l, level, x, y), self.level[level][*i as usize][0])
        }).collect();
        let (gain, offset) = light(&pairs, None);
        pairs.iter().map(|p| p.0 * gain + offset - p.1).collect()
    }

    fn slope(&self, level: usize, i: u32) -> f32 {
        let t = &self.level[level][i as usize];
        t[1].hypot(t[2])
    }

    /// How badly it fits, where a point beyond its limit costs the same however far off it is.
    fn cost(left: &[f32], limits: &[f32]) -> f64 {
        left.iter().zip(limits).map(|(e, m)| {
            let k = 1. - ((e / m).powi(2).min(1.)) as f64;
            (1. - k * k * k) * (*m as f64).powi(2)
        }).sum()
    }

    /// Improve a first guess of the movement until the ring lines up. Gives the movement, what is left
    /// over where there is something to line up, the contrast around the hole and how many points were compared.
    pub fn refine(&self, guesses: &[Map], view: &View, l: &Layout, hole: &[&Spans]) -> Option<(Map, f32, f32, usize)> {
        // A point on an edge may be far off in brightness when it is only a little off in place.
        let limits = |used: &[u32], left: &[f32], level: usize, pixels: f32| -> Vec<f32> {
            let base = (spread(left.iter().map(|e| e.abs()).collect()) * 3.).clamp(2., 12.);
            used.iter().map(|i| base.hypot(self.slope(level, *i) * pixels)).collect()
        };
        let first = |m: &Map| {
            let used = self.shared(m, l, hole);
            let left = self.rest(m, view, l, 1, &used);
            (used.len() >= 60).then(|| Ring::cost(&left, &vec![20.; left.len()]) / used.len() as f64)
        };
        let (mut map, _) = guesses.iter().filter_map(|m| Some((*m, first(m)?))).min_by(|a, b| a.1.total_cmp(&b.1))?;
        for (level, rounds, terms, pixels) in [(2, 6, 2, 6f32), (2, 5, 6, 4.), (1, 6, 6, 2.5), (0, 6, 8, 1.5), (0, 5, 8, 0.6)] {
            let used = self.shared(&map, l, hole);
            if used.len() < 60 {
                return None;
            }
            let mut left = self.rest(&map, view, l, level, &used);
            let limit = limits(&used, &left, level, pixels);
            let mut cost = Ring::cost(&left, &limit);
            for _ in 0..rounds {
                let (mut a, mut b) = ([[0f64; 8]; 8], [0f64; 8]);
                for ((i, e), m) in used.iter().zip(&left).zip(&limit) {
                    let w = (1. - (e / m).powi(2)).max(0.).powi(2) as f64;
                    if w == 0. {
                        continue;
                    }
                    let (p, t) = (self.points[*i as usize], &self.level[level][*i as usize]);
                    let (u, v) = ((p.0 as f64 - self.center.0) / self.size, (p.1 as f64 - self.center.1) / self.size);
                    let (gx, gy) = (t[1] as f64, t[2] as f64);
                    let j = [gx, gy, gx * u, gx * v, gy * u, gy * v, gx * u * u + gy * u * v, gx * u * v + gy * v * v];
                    for r in 0..terms {
                        (0..=r).for_each(|c| a[r][c] += w * j[r] * j[c]);
                        b[r] += w * j[r] * *e as f64;
                    }
                }
                // Bends need more evidence than shifts.
                let pull = used.len() as f64 * 0.01;
                for r in 0..8 {
                    (r + 1..8).for_each(|c| a[r][c] = a[c][r]);
                    a[r][r] += if r >= terms { 1. } else { pull * [0.1, 1., 4.][(r > 1) as usize + (r > 5) as usize] };
                }
                let Some(d) = solve(a, b) else { break };
                let (s, (cx, cy)) = (self.size, self.center);
                let step = |k: f64| {
                    let d = d.map(|v| v * k);
                    // The change, as a map of its own around the middle of the hole, in pixels.
                    let m = Map([1. - d[2] / s, -d[3] / s, -d[0], -d[4] / s, 1. - d[5] / s, -d[1], d[6] / s / s, d[7] / s / s, 1.]);
                    map.after(&Map([1., 0., cx, 0., 1., cy, 0., 0., 1.])).after(&m).after(&Map([1., 0., -cx, 0., 1., -cy, 0., 0., 1.]))
                };
                // Half a step when a whole one goes too far.
                let better = [1., 0.4].iter().find_map(|k| {
                    let next = step(*k);
                    let new = self.rest(&next, view, l, level, &used);
                    let c = Ring::cost(&new, &limit);
                    (next.sane() && c < cost).then_some((next, new, c))
                });
                let Some((next, new, c)) = better else { break };
                let done = cost - c < cost * 1e-4;
                (map, left, cost) = (next, new, c);
                if done {
                    break;
                }
            }
        }
        self.judge(map, view, l, hole)
    }

    /// Whether there are edges enough around the hole, running more than one way, to place it by them.
    pub fn holds(&self, grain: f32) -> bool {
        let least = (grain * 1.5 + 1.).powi(2);
        let (mut xx, mut xy, mut yy) = (0f32, 0f32, 0f32);
        for t in self.level[1].iter().filter(|t| t[1] * t[1] + t[2] * t[2] > least) {
            (xx, xy, yy) = (xx + t[1] * t[1], xy + t[1] * t[2], yy + t[2] * t[2]);
        }
        ((xx + yy) - ((xx - yy).powi(2) + 4. * xy * xy).sqrt()) / 2. > least * 12.
    }

    /// How well a movement fits, as `refine` tells it.
    pub fn judge(&self, map: Map, view: &View, l: &Layout, hole: &[&Spans]) -> Option<(Map, f32, f32, usize)> {
        let used = self.shared(&map, l, hole);
        if used.len() < 60 {
            return None;
        }
        let left = self.rest(&map, view, l, 0, &used);
        // Flat parts always fit. What counts is the half of the points where a shift would show.
        let mut slopes: Vec<f32> = used.iter().map(|i| self.slope(0, *i)).collect();
        let middle = *slopes.select_nth_unstable_by(used.len() / 2, f32::total_cmp).1;
        let end = spread(used.iter().zip(&left).filter(|p| self.slope(0, *p.0) >= middle).map(|p| p.1.abs()).collect());
        let mean = used.iter().map(|i| self.level[0][*i as usize][0]).sum::<f32>() / used.len() as f32;
        let contrast = spread(used.iter().map(|i| (self.level[0][*i as usize][0] - mean).abs()).collect());
        Some((map, end, contrast, used.len()))
    }
}

/// The usual spread behind a list of sizes, whatever a few wild ones say.
pub fn spread(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.;
    }
    let half = v.len() / 2;
    *v.select_nth_unstable_by(half, f32::total_cmp).1 * 1.4826
}

/// Gain and offset that turn the first of each pair into the second.
fn light(pairs: &[(f32, f32)], known: Option<f32>) -> (f32, f32) {
    let (mut gain, mut offset, mut limit) = (1f32, 0f32, f32::MAX);
    for _ in 0..3 {
        let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0f64, 0f64, 0f64, 0f64, 0f64);
        for (x, y) in pairs.iter().filter(|p| (p.0 * gain - p.1 + offset).abs() <= limit) {
            let (x, y) = (*x as f64, *y as f64);
            n += 1.;
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
        if n < 10. {
            break;
        }
        let (mx, my) = (sx / n, sy / n);
        let (vx, c) = (sxx / n - mx * mx, sxy / n - mx * my);
        // A flat surrounding holds only grain and says nothing about gain. More or less light multiplies
        // brightness, so then the averages tell it best, and color differences follow brightness.
        let usual = known.map_or((my / mx.max(1.)).clamp(0.3, 3.), f64::from);
        gain = ((c + 200. * usual) / (vx + 200.)).clamp(0.3, 3.) as f32;
        offset = (my - gain as f64 * mx) as f32;
        limit = (spread(pairs.iter().map(|p| (p.0 * gain + offset - p.1).abs()).collect()) * 3.).max(1.5);
    }
    (gain, offset)
}

/// Light of one plane of another picture, as this picture would show it.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    gain: f32,
    /// Offset at the middle, and how it changes across and down.
    offset: [f32; 3],
    center: (f32, f32),
    size: f32,
}

impl Light {
    /// From pairs of (here, there, place), with values of 0 to 255.
    pub fn fit(pairs: &[(f32, f32, (f32, f32))], center: (f32, f32), size: f32, known: Option<f32>) -> Light {
        let (gain, offset) = light(&pairs.iter().map(|p| (p.1, p.0)).collect::<Vec<_>>(), known);
        let mut out = Light { gain, offset: [offset, 0., 0.], center, size };
        for _ in 0..2 {
            let left: Vec<f32> = pairs.iter().map(|p| p.0 - out.on(p.1, p.2 .0, p.2 .1)).collect();
            let limit = (spread(left.iter().map(|e| e.abs()).collect()) * 3.).max(1.5);
            let (mut a, mut b, mut n) = ([[0f64; 3]; 3], [0f64; 3], 0f64);
            for (e, p) in left.iter().zip(pairs).filter(|p| p.0.abs() <= limit) {
                let j = [1., ((p.2 .0 - center.0) / size) as f64, ((p.2 .1 - center.1) / size) as f64];
                for r in 0..3 {
                    (0..3).for_each(|c| a[r][c] += j[r] * j[c]);
                    b[r] += j[r] * *e as f64;
                }
                n += 1.;
            }
            a[1][1] += n * 0.05;
            a[2][2] += n * 0.05;
            if let Some(d) = solve(a, b) {
                (0..3).for_each(|i| out.offset[i] += d[i] as f32);
            }
        }
        out
    }
    #[inline]
    pub fn on(&self, v: f32, x: f32, y: f32) -> f32 {
        v * self.gain + self.offset[0] + self.offset[1] * (x - self.center.0) / self.size + self.offset[2] * (y - self.center.1) / self.size
    }
    pub fn gain(&self) -> f32 {
        self.gain
    }
}
