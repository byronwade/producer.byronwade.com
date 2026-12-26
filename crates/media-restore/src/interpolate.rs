//! More frames per second, or slow motion. Movement is followed between two real frames and
//! the picture in between is built from both. Where that fails, a plain repeat or blend is
//! used and the frame is marked. Nothing is ever mixed across a cut.
use crate::{
    frame::{fetch, pieces, quick, Frame, Plane},
    job::{self, Common, Plan, View, Work},
    motion::{sad, search, Field, Pyramid, STEP, WIN},
    number, round,
    video::Source,
    Result,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Method {
    Motion,
    Blend,
    Repeat,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fallback {
    Auto,
    Blend,
    Repeat,
}

/// Two neighboring frames and the movement between them, both ways.
struct Pair {
    a: usize,
    b: usize,
    looks: [Pyramid; 2],
    there: Field,
    back: Field,
    /// The second picture was not changed to match, so the next pair can use it again.
    plain: bool,
}

/// The brightness of a picture with its contrast and level changed.
fn relit(frame: &Frame, gain: f32, offset: f32, top: f32) -> Frame {
    let p = &frame.planes[0];
    let px = p.px.iter().map(|v| (*v as f32 * gain + offset + 0.5).clamp(0., top) as u16).collect();
    Frame { planes: vec![Plane { w: p.w, h: p.h, px }] }
}

/// How one square of the new frame is built.
#[derive(Clone, Copy, Default)]
struct Pick {
    v: [i32; 2],
    /// Share taken from the first frame.
    first: f32,
    good: bool,
}

pub struct Interpolate {
    pub method: Method,
    pub fallback: Fallback,
    /// Share of the picture that may fail before the whole frame falls back.
    pub limit: f32,
    /// Move smoothly through repeated drawings.
    pub smooth_held: bool,
    pub depth: u32,
    pub threads: usize,
    /// Frames that stay up so long that nothing can have moved. The picture is held until the next one.
    pub pauses: Vec<usize>,
    pair: Option<Pair>,
}

fn far(a: [i32; 2], b: [i32; 2]) -> i32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
}

fn scaled(v: [i32; 2], k: f32) -> [i32; 2] {
    [(v[0] as f32 * k).round() as i32, (v[1] as f32 * k).round() as i32]
}

impl Interpolate {
    pub fn new(method: Method, depth: u32, threads: usize) -> Interpolate {
        Interpolate { method, fallback: Fallback::Auto, limit: 0.12, smooth_held: false, depth, threads, pauses: vec![], pair: None }
    }

    fn prepare(&mut self, view: &View, a: usize, b: usize) {
        if self.pair.as_ref().is_some_and(|p| p.a == a && p.b == b) {
            return;
        }
        let unit = (1u32 << (self.depth - 8)) as f32;
        let (fa, fb) = (view.frame(a), view.frame(b));
        // In a fade the same thing has another brightness in each picture. Lift the fainter one to
        // match before following movement. The new frame itself is still made from the real ones.
        let top = ((1u32 << self.depth) - 1) as f32;
        let (mut lit_a, mut lit_b) = (None, None);
        match view.fade(a, b) {
            Some((gain, offset)) if gain < 1. => lit_b = Some(relit(fb, 1. / gain, -offset * unit / gain, top)),
            Some((gain, offset)) => lit_a = Some(relit(fa, gain, offset * unit, top)),
            None => {}
        }
        // The second frame of the last pair is usually the first of this one.
        let first = match self.pair.take() {
            Some(Pair { b, looks: [_, last], plain: true, .. }) if b == a && lit_a.is_none() => last,
            _ => Pyramid::new(lit_a.as_ref().unwrap_or(fa), self.depth, false),
        };
        let plain = lit_b.is_none();
        let (fa, fb) = (lit_a.as_ref().unwrap_or(fa), lit_b.as_ref().unwrap_or(fb));
        let looks = [first, Pyramid::new(fb, self.depth, false)];
        let there = search((&looks[0], &fa.planes[0]), (&looks[1], &fb.planes[0]), unit, self.threads);
        let back = search((&looks[1], &fb.planes[0]), (&looks[0], &fa.planes[0]), unit, self.threads);
        self.pair = Some(Pair { a, b, looks, there, back, plain });
    }

    /// Choose a movement for every square at time `t`, and say how much of the picture failed.
    fn choose(&self, t: f32) -> (Vec<Pick>, f32) {
        let p = self.pair.as_ref().unwrap();
        let (w, h) = (p.there.w, p.there.h);
        // Carry every known movement to where it is at this moment.
        let mut landed: Vec<([[i32; 2]; 4], usize)> = vec![([[0; 2]; 4], 0); w * h];
        let mut land = |gx: usize, gy: usize, shift: [i32; 2], v: [i32; 2]| {
            let step = STEP as i32 * 16;
            let x = (gx as i32 * step + step / 2 + shift[0]).div_euclid(step);
            let y = (gy as i32 * step + step / 2 + shift[1]).div_euclid(step);
            if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                return;
            }
            let (list, n) = &mut landed[y as usize * w + x as usize];
            if *n < 4 && !list[..*n].iter().any(|o| far(*o, v) < 6) {
                list[*n] = v;
                *n += 1;
            }
        };
        for gy in 0..h {
            for gx in 0..w {
                let v = p.there.v[gy * w + gx];
                land(gx, gy, scaled(v, t), v);
                let b = p.back.v[gy * w + gx];
                land(gx, gy, scaled(b, 1. - t), [-b[0], -b[1]]);
            }
        }
        let (ga, gb) = (&p.looks[0].0[0], &p.looks[1].0[0]);
        let off = (WIN - STEP) as i32 / 2;
        let whole = |v: i32| (v + 8) >> 4;
        let mut picks = vec![Pick::default(); w * h];
        pieces(self.threads, &mut picks, w, |gy, row| {
            for (gx, out) in row.iter_mut().enumerate() {
                let (x, y) = ((gx * STEP) as i32, (gy * STEP) as i32);
                let mut list = [[0i32; 2]; 16];
                let mut n = 1; // Standing still is always a candidate.
                let mut add = |v: [i32; 2]| {
                    if n < 16 && !list[..n].iter().any(|o| far(*o, v) < 5) {
                        list[n] = v;
                        n += 1;
                    }
                };
                let (ix, iy) = (gx as isize, gy as isize);
                for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1), (-2, 0), (2, 0), (0, -2), (0, 2)] {
                    let (cx, cy) = (ix + dx, iy + dy);
                    if cx < 0 || cy < 0 || cx >= w as isize || cy >= h as isize {
                        continue;
                    }
                    let (l, k) = &landed[cy as usize * w + cx as usize];
                    l[..*k].iter().for_each(|v| add(*v));
                }
                add(p.there.at(ix, iy));
                let b = p.back.at(ix, iy);
                add([-b[0], -b[1]]);
                let typical = p.there.at(ix, iy);
                let ends = |v: [i32; 2]| [scaled(v, -t), scaled(v, 1. - t)].map(|e| e.map(whole));
                let calm = |v: [i32; 2]| (far(v, typical).min(160) as f32) * 0.004;
                // In busy texture even a match that is half a pixel off looks quite different.
                let busy = (sad::<STEP>(ga, x, y, ga, x + 1, y) + sad::<STEP>(ga, x, y, ga, x, y + 1)) as f32 / (2 * STEP * STEP) as f32;
                let fair = 7. + 0.6 * busy;
                let mut differ = [0f32; 16];
                let mut best = (f32::MAX, Pick::default());
                for (v, d) in list[..n].iter().zip(&mut differ) {
                    let [s, e] = ends(*v);
                    let wide = sad::<WIN>(ga, x - off + s[0], y - off + s[1], gb, x - off + e[0], y - off + e[1]) as f32 / (WIN * WIN) as f32;
                    let core = sad::<STEP>(ga, x + s[0], y + s[1], gb, x + e[0], y + e[1]) as f32 / (STEP * STEP) as f32;
                    *d = 0.5 * wide + 0.5 * core;
                    let cost = *d + calm(*v);
                    if cost < best.0 {
                        best = (cost, Pick { v: *v, first: 1. - t, good: *d < fair });
                    }
                }
                if best.0 > fair {
                    // Nothing matches in both frames, so something else may be in front in one of them.
                    // Then only the other frame shows this spot.
                    let look = |f: &Field, at: [i32; 2], v: [i32; 2]| {
                        let cell = |v: i32, n: usize| (v + STEP as i32 / 2).div_euclid(STEP as i32).clamp(0, n as i32 - 1) as usize;
                        let i = cell(y + at[1], h) * w + cell(x + at[0], w);
                        (far(f.v[i], v) > 24 && f.left[i] < 4., far(f.v[i], v) < 16 && f.left[i] < 5.)
                    };
                    for (v, d) in list[..n].iter().zip(differ) {
                        let [s, e] = ends(*v);
                        let (other_a, same_a) = look(&p.there, s, *v);
                        let (other_b, same_b) = look(&p.back, e, [-v[0], -v[1]]);
                        let first = match (other_a && !same_b || same_b && !same_a, other_b && !same_a || same_a && !same_b) {
                            (true, false) => 0.,
                            (false, true) => 1.,
                            _ => continue,
                        };
                        let cost = 4. + 0.08 * d + calm(*v);
                        if cost < best.0 {
                            best = (cost, Pick { v: *v, first, good: true });
                        }
                    }
                }
                *out = best.1;
            }
        });
        let bad = picks.iter().filter(|p| !p.good).count() as f32 / picks.len() as f32;
        (picks, bad)
    }

    fn build(&self, a: &Frame, b: &Frame, picks: &[Pick], t: f32) -> Frame {
        let p = self.pair.as_ref().unwrap();
        let (gw, gh) = (p.there.w, p.there.h);
        let luma = (a.planes[0].w, a.planes[0].h);
        let top = ((1u32 << self.depth) - 1) as f32;
        let planes = a.planes.iter().zip(&b.planes).map(|(pa, pb)| {
            let shrink = (luma.0.div_ceil(pa.w), luma.1.div_ceil(pa.h));
            if shrink == (2, 2) {
                weave::<8>(pa, pb, picks, (gw, gh), shrink, t, top, self.threads)
            } else {
                weave::<16>(pa, pb, picks, (gw, gh), shrink, t, top, self.threads)
            }
        }).collect();
        Frame { planes }
    }
}

quick! {
/// Lay overlapping squares over each other, fading at their edges, so no seams show.
fn weave<const N: usize>(a: &Plane, b: &Plane, picks: &[Pick], grid: (usize, usize), shrink: (usize, usize), t: f32, top: f32, threads: usize) -> Plane {
    let (cw, ch) = (STEP / shrink.0, STEP / shrink.1);
    let fade = |n: usize| -> Vec<f32> { (0..2 * n).map(|i| 1. - ((i as f32 + 0.5) / n as f32 - 1.).abs()).collect() };
    let (fx, fy) = (fade(cw), fade(ch));
    let mut out = Plane::new(a.w, a.h);
    let w = a.w;
    pieces(threads, &mut out.px, w * ch, |band, rows| {
        let count = rows.len() / w;
        let mut sum = vec![0f32; rows.len()];
        let mut share = vec![0f32; rows.len()];
        let (mut pa, mut pb) = ([[0f32; N]; N], [[0f32; N]; N]);
        for gy in band.saturating_sub(1)..(band + 2).min(grid.1) {
            for gx in 0..grid.0 {
                let pick = &picks[gy * grid.0 + gx];
                let x = (gx * cw) as i32 - cw as i32 / 2;
                let y = (gy * ch) as i32 - ch as i32 / 2;
                let place = |k: f32| {
                    let v = [pick.v[0] as f32 * k / shrink.0 as f32, pick.v[1] as f32 * k / shrink.1 as f32];
                    (x * 16 + v[0].round() as i32, y * 16 + v[1].round() as i32)
                };
                if pick.first > 0. {
                    let (x, y) = place(-t);
                    fetch(a, x, y, &mut pa);
                }
                if pick.first < 1. {
                    let (x, y) = place(1. - t);
                    fetch(b, x, y, &mut pb);
                }
                for (r, fy) in fy.iter().enumerate() {
                    let row = y + r as i32 - (band * ch) as i32;
                    if row < 0 || row >= count as i32 {
                        continue;
                    }
                    for (c, fx) in fx.iter().enumerate() {
                        let col = x + c as i32;
                        if col < 0 || col >= w as i32 {
                            continue;
                        }
                        let at = row as usize * w + col as usize;
                        let k = fx * fy;
                        // Reading an unused block is harmless, because its share is zero.
                        sum[at] += k * (pick.first * pa[r][c] + (1. - pick.first) * pb[r][c]);
                        share[at] += k;
                    }
                }
            }
        }
        for ((o, s), k) in rows.iter_mut().zip(&sum).zip(&share) {
            *o = (s / k + 0.5).clamp(0., top) as u16;
        }
    });
    out
}
}

pub fn blend(a: &Frame, b: &Frame, t: f32) -> Frame {
    let k = (t * 1024.).round() as u32;
    let planes = a.planes.iter().zip(&b.planes).map(|(p, q)| Plane {
        w: p.w,
        h: p.h,
        px: p.px.iter().zip(&q.px).map(|(x, y)| ((*x as u32 * (1024 - k) + *y as u32 * k + 512) >> 10) as u16).collect(),
    }).collect();
    Frame { planes }
}

impl Work for Interpolate {
    fn reach(&self) -> (usize, usize) {
        if self.smooth_held { (5, 6) } else { (1, 2) }
    }
    fn make(&mut self, view: &View, i: usize, part: f64) -> Result<(Frame, Value)> {
        let (mut a, mut b, mut t) = (i, i + 1, part as f32);
        if self.smooth_held {
            // Treat a drawing that is held for several frames as one key, and move between keys.
            while a > 0 && i - a < 4 && view.held(a) {
                a -= 1;
            }
            while b < view.total() && b - i < 5 && view.held(b) {
                b += 1;
            }
            t = ((i - a) as f32 + t) / (b - a) as f32;
        }
        if t <= 0. {
            return Ok(((**view.frame(a)).clone(), json!(["source", 1])));
        }
        if b >= view.total() {
            return Ok(((**view.frame(i)).clone(), json!(["end", 1])));
        }
        // The old shot stays until the new one really starts.
        if !view.together(a, b) {
            return Ok(((**view.frame(i)).clone(), json!(["cut", 1])));
        }
        if self.pauses.get(self.pauses.partition_point(|p| *p < a)).is_some_and(|p| *p < b) {
            return Ok(((**view.frame(i)).clone(), json!(["pause", 1])));
        }
        let (fa, fb) = (view.frame(a).clone(), view.frame(b).clone());
        let near = if t < 0.5 { a } else { b };
        let mut score = 0.;
        let simple = match self.method {
            // The first step out of black, or the last one into it. There is nothing to follow, and halfway is right.
            Method::Motion if view.difference(a, b) < 20.
                && (view.blank(a) && b + 1 < view.total() && view.fade(b, b + 1).is_some_and(|f| f.0 > 1.)
                    || view.blank(b) && a > 0 && view.fade(a - 1, a).is_some_and(|f| f.0 < 1.)) =>
            {
                score = 1.;
                Method::Blend
            }
            Method::Repeat => Method::Repeat,
            Method::Blend => Method::Blend,
            Method::Motion => {
                self.prepare(view, a, b);
                let (picks, bad) = self.choose(t);
                score = 1. - bad;
                if bad <= self.limit {
                    return Ok((self.build(&fa, &fb, &picks, t), json!(["motion", round(score as f64)])));
                }
                // Mixing two unlike pictures makes a ghost, and may hide a cut that was missed.
                match self.fallback {
                    Fallback::Repeat => Method::Repeat,
                    Fallback::Blend | Fallback::Auto if view.difference(a, b) < 7. => Method::Blend,
                    _ => Method::Repeat,
                }
            }
        };
        let (frame, name) = if simple == Method::Blend { (blend(&fa, &fb, t), "blend") } else { ((**view.frame(near)).clone(), "repeat") };
        Ok((frame, json!([name, round(score as f64)])))
    }
}

/// A frame rate as a fraction. The usual broadcast numbers are understood.
fn rate(v: &Value) -> Result<(i64, i64)> {
    let wrong = "fps must be a number from 1 to 480, or a fraction such as 60000/1001";
    let (n, d) = match v {
        Value::String(s) => match s.split_once('/') {
            Some((n, d)) => (n.trim().parse().map_err(|_| wrong)?, d.trim().parse().map_err(|_| wrong)?),
            None => return rate(&json!(s.trim().parse::<f64>().map_err(|_| wrong)?)),
        },
        _ => {
            let f = v.as_f64().ok_or(wrong)?;
            match [24, 30, 48, 60, 120, 240].into_iter().find(|n| (*n as f64 / 1.001 - f).abs() < 0.006) {
                Some(n) => (n * 1000, 1001),
                None => ((f * 1000.).round() as i64, 1000),
            }
        }
    };
    if n <= 0 || d <= 0 || d > 1_000_000 || !(1. ..=480.).contains(&(n as f64 / d as f64)) {
        return Err(wrong.into());
    }
    let (mut x, mut y) = (n, d);
    while y > 0 {
        (x, y) = (y, x % y);
    }
    Ok((n / x, d / x))
}

/// Place every output frame on the source, with whole numbers so nothing drifts.
pub fn places(src: &Source, out: (i64, i64), slow: (i64, i64)) -> Vec<(usize, f64)> {
    let last = src.len() - 1;
    if let Some((n, d)) = src.even() {
        // Output k is at k * step source frames, where step = top / bottom.
        let top = out.1 as i128 * n as i128 * slow.0 as i128;
        let bottom = out.0 as i128 * d as i128 * slow.1 as i128;
        let count = (src.len() as i128 * bottom + top - 1) / top;
        return (0..count).map(|k| {
            let at = k * top;
            ((at / bottom).min(last as i128) as usize, (at % bottom) as f64 / bottom as f64)
        }).collect();
    }
    let step = out.1 as f64 / out.0 as f64 * slow.0 as f64 / slow.1 as f64;
    let count = (src.duration() / step - 1e-6).ceil() as usize;
    let mut i = 0;
    (0..count).map(|k| {
        let t = k as f64 * step;
        while i < last && src.seconds(i + 1) <= t + 1e-9 {
            i += 1;
        }
        if i == last {
            return (last, if t > src.seconds(last) + 1e-9 { 0.5 } else { 0. });
        }
        let part = (t - src.seconds(i)) / (src.seconds(i + 1) - src.seconds(i));
        // Rounded clocks put frames a hair off the grid. Use the real frame there.
        if part < 0.03 { (i, 0.) } else if part > 0.97 { i += 1; (i, 0.) } else { (i, part) }
    }).collect()
}

/// Screen recordings and phones skip frames while nothing changes. A gap much longer than the
/// usual one is such a pause. An even frame rate has none, however slow it is.
fn pauses(src: &Source) -> Vec<usize> {
    if src.even().is_some() {
        return vec![];
    }
    let gaps: Vec<i64> = src.times.windows(2).map(|w| w[1] - w[0]).collect();
    let mut sorted = gaps.clone();
    sorted.sort_unstable();
    let Some(usual) = sorted.get(gaps.len() / 10) else { return vec![] };
    let long = (*usual as f64 * 2.5).max(src.rate as f64 * 0.2);
    (0..gaps.len()).filter(|i| gaps[*i] as f64 > long).collect()
}

pub fn run(folder: &Path, config: &Value) -> Result<Value> {
    job::with_source(folder, config, |src| {
        let common = Common::read(config, src, &["fps", "slow", "method", "fallback", "caution", "held"])?;
        let text = |key: &str, first: &'static str| -> Result<String> {
            match &config[key] {
                Value::Null => Ok(first.into()),
                Value::String(s) => Ok(s.clone()),
                _ => Err(format!("{key} must be text")),
            }
        };
        let method = match text("method", "motion")?.as_str() {
            "motion" => Method::Motion,
            "blend" => Method::Blend,
            "repeat" => Method::Repeat,
            _ => return Err("method must be motion, blend or repeat".into()),
        };
        let fallback = match text("fallback", "auto")?.as_str() {
            "auto" => Fallback::Auto,
            "blend" => Fallback::Blend,
            "repeat" => Fallback::Repeat,
            _ => return Err("fallback must be auto, blend or repeat".into()),
        };
        let smooth_held = match text("held", "keep")?.as_str() {
            "keep" => false,
            "smooth" => true,
            _ => return Err("held must be keep or smooth".into()),
        };
        let slow = number(config, "slow", 1., 0.05, 1.)?;
        let natural = src.even().unwrap_or_else(|| (((src.len() as f64 / src.duration()) * 1000.).round() as i64, 1000));
        let out = if config["fps"].is_null() {
            // Twice the frames, or the same rate when the extra frames go into slow motion.
            if slow < 1. { natural } else { (natural.0 * 2, natural.1) }
        } else {
            rate(&config["fps"])?
        };
        if out.0 as f64 / out.1 as f64 > 480. {
            return Err("The new frame rate is above 480. Choose a lower fps.".into());
        }
        let slow_ratio = ((slow * 1000.).round() as i64, 1000);
        let outputs = places(src, out, slow_ratio);
        if outputs.len() > 5_000_000 {
            return Err("This would make too many frames. Split the video first.".into());
        }
        // A fine clock, so the start of the picture can be placed exactly against the sound.
        let fine = (90_000 / out.0 + 1).max(1);
        let step = out.1 * fine;
        let mut style = common.style(src);
        style.rate = out.0 * fine;
        let times: Vec<i64> = (0..outputs.len() as i64).map(|k| k * step).collect();
        let count = outputs.len();
        let plan = Plan { outputs, times, gap: step, style, sound: slow == 1., name: "smooth" };
        let mut work = Interpolate {
            fallback, smooth_held, pauses: pauses(src),
            limit: (0.24 * (1. - number(config, "caution", 0.5, 0., 1.)?)) as f32,
            ..Interpolate::new(method, src.layout.depth, common.threads)
        };
        let done = job::run(folder, config, src, &common, &plan, &mut work)?;
        let kind = |n: &Value| n[0].as_str().unwrap_or_default().to_owned();
        let total = |k: &str| done.notes.iter().filter(|n| n[0] == k).count();
        // Neighboring frames with the same trouble are one entry.
        let mut marks: Vec<(String, usize, usize, f64)> = Vec::new();
        for (k, n) in done.notes.iter().enumerate() {
            let name = kind(n);
            if method != Method::Motion || !["blend", "repeat"].contains(&name.as_str()) {
                continue;
            }
            let score = n[1].as_f64().unwrap_or(0.);
            if score == 1. {
                continue;
            }
            match marks.last_mut() {
                // Real frames in between do not end a bad stretch.
                Some(m) if m.0 == name && done.notes[m.2 + 1..k].iter().all(|n| n[0] == "source") => {
                    m.2 = k;
                    m.3 = m.3.min(score);
                }
                _ => marks.push((name, k, k, score)),
            }
        }
        let time = |k: usize| round((done.first + k) as f64 * out.1 as f64 / out.0 as f64);
        let list: Vec<Value> = marks.iter().take(2000)
            .map(|m| json!({"start": time(m.1), "end": time(m.2 + 1), "used": m.0, "confidence": m.3})).collect();
        let cuts: Vec<Value> = done.notes.iter().enumerate()
            .filter(|(k, n)| n[0] == "cut" && done.notes.get(k + 1).is_none_or(|m| m[0] != "cut"))
            .map(|(k, _)| json!(time(k + 1))).collect();
        let fallen = total("blend") + total("repeat");
        let built = total("motion") + fallen;
        let mut advice = Vec::new();
        if slow < 1. {
            advice.push("Slow motion has no sound. Add music or stretch the sound in the editor.".to_owned());
        }
        if method == Method::Motion && fallen * 4 > built && built > 0 {
            advice.push("Much of this clip moves too fast or changes too much to follow. A learned model may do better, or keep the original frame rate.".into());
        }
        let mut r = done.fields;
        r["preset"] = json!("interpolate");
        r["method"] = json!(format!("{method:?}").to_lowercase());
        r["fps"] = json!(format!("{}/{}", out.0, out.1));
        r["source_fps"] = json!(src.even().map(|r| format!("{}/{}", r.0, r.1)));
        r["output_duration"] = json!(round(count as f64 * out.1 as f64 / out.0 as f64));
        r["used"] = json!({"source": total("source"), "motion": total("motion"), "blend": total("blend"), "repeat": total("repeat"), "held_at_cut": total("cut"), "held_at_end": total("end"), "held_in_pause": total("pause")});
        r["unreliable"] = json!(list);
        r["unreliable_total"] = json!(marks.len());
        // Frames below this are not built from movement.
        r["confidence_needed"] = json!(round(1. - work.limit as f64));
        r["cuts"] = json!(cuts);
        r["advice"] = json!(advice);
        r["generative"] = json!(false);
        r["review_required"] = json!(true);
        Ok(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rates_are_read_as_people_write_them() {
        assert_eq!(rate(&json!(60)).unwrap(), (60, 1));
        assert_eq!(rate(&json!(59.94)).unwrap(), (60000, 1001));
        assert_eq!(rate(&json!(23.976)).unwrap(), (24000, 1001));
        assert_eq!(rate(&json!("60000/1001")).unwrap(), (60000, 1001));
        assert_eq!(rate(&json!("12.5")).unwrap(), (25, 2));
        for bad in [json!(0), json!(-5), json!("fast"), json!(1000), json!("1/0")] {
            assert!(rate(&bad).is_err(), "{bad}");
        }
    }
}
