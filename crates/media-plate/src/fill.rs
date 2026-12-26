//! Putting real pixels from other pictures where the object was, and keeping track of which could not be found.
use crate::{align::{sample, spread, Light, Ring, View}, geom::Map, hole::{distance, Area}, plan::{Picks, Sizes, Survey}, video::{Info, Layout}};
use std::collections::BTreeMap;

/// What became of one pixel of the hole.
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Class {
    /// Not part of the hole.
    Kept = 0,
    Filled = 1,
    /// Filled from real pictures that do not agree, or that do not fit what is around the hole.
    Doubt = 2,
    /// No picture of the shot shows this spot.
    Never = 3,
    /// Perhaps shown somewhere, but no picture that may show it could be lined up.
    Unfit = 4,
}

/// The new pixels of one picture.
pub struct Patch {
    /// The area that was worked on, on whole blocks of color pixels.
    pub area: Area,
    /// For each plane, its new values over the area.
    pub planes: Vec<Vec<f32>>,
    /// How much of the new value to use, over the area at full size.
    pub weight: Vec<f32>,
    pub class: Vec<Class>,
    pub facts: Facts,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Facts {
    pub hole: usize,
    pub filled: usize,
    pub doubt: usize,
    pub never: usize,
    pub unfit: usize,
    /// Pixels that only one picture shows.
    pub single: usize,
    pub views: usize,
    pub dropped: usize,
    /// How far the same method is off where the truth is known, around the hole. 0 to 255.
    pub error: f32,
    /// Share of known points around the hole that it gets clearly wrong.
    pub miss: f32,
    pub grain: f32,
    /// Share of points right beside the hole where the picture does not look like the background: a shadow,
    /// a reflection, or a part of the object that the mask misses.
    pub beside: f32,
    /// Pixels of the hole about which the other pictures disagree.
    pub split: usize,
    /// The background around the hole changes by itself.
    pub moving: bool,
    /// Shares of known points that do not fit, right around the hole and farther out.
    pub inner: f32,
    pub outer: f32,
    /// Largest change of light that had to be matched.
    pub gain: f32,
}

impl Patch {
    /// Call nothing in the hole certain.
    pub fn doubt(&mut self) {
        self.facts.moving = true;
        self.class.iter_mut().filter(|c| **c == Class::Filled).for_each(|c| *c = Class::Doubt);
        self.facts.doubt += std::mem::take(&mut self.facts.filled);
    }
}

/// Pictures in which someone may be fully behind the object. Something was seen to move beside the hole
/// before and after, or it was last seen right at the edge of the hole and never seen to leave.
pub fn hidden(facts: &[Facts], shot: impl Fn(usize) -> usize) -> Vec<bool> {
    let mut out = vec![false; facts.len()];
    let near = |i: usize| facts[i].inner > 0.03 && facts[i].inner > facts[i].outer;
    let all: Vec<usize> = (0..facts.len()).collect();
    for run in all.chunk_by(|a, b| shot(*a) == shot(*b) && (facts[*a].hole > 0) == (facts[*b].hole > 0)) {
        let seen: Vec<usize> = run.iter().copied().filter(|i| facts[*i].hole > 0 && facts[*i].moving).collect();
        let (Some(first), Some(last)) = (seen.first(), seen.last()) else { continue };
        let from = if near(*first) { run[0] } else { *first };
        let to = if near(*last) { run[run.len() - 1] } else { *last };
        (from..=to).for_each(|i| out[i] = !facts[i].moving);
    }
    out
}

struct Source<'a> {
    view: &'a View,
    map: Map,
    light: Vec<Light>,
    weight: f32,
    /// Two or more pixels there make one here.
    coarse: bool,
    /// Its place is known, but what it shows there has moved.
    poor: bool,
    /// How many pixels its place may be off, when nothing near the hole can confirm it.
    loose: f32,
}

/// Limits a spot's views must agree within, by plane.
struct Rule {
    limit: f32,
    noise: f32,
}

struct Rules {
    planes: Vec<Rule>,
    lift: f32,
    /// Take the best view alone instead of a mix.
    alone: bool,
    turn: usize,
}

const MANY: usize = 48;

/// What one view shows at a spot, in every plane, and how much it counts.
#[derive(Clone, Copy)]
struct Seen {
    who: usize,
    v: [f32; 3],
    weight: f32,
}

/// The views of a spot that agree with each other in brightness and color, as bits, and their share of the
/// weight. All planes of a spot take from these alone, so no color can come out that no picture shows.
fn group(seen: &[Seen], r: &Rules) -> (u64, f32) {
    let bit = |s: &Seen| 1u64 << s.who;
    if r.alone || seen.len() < 2 {
        return seen.first().map_or((0, 0.), |s| (bit(s), 1.));
    }
    let mut best = (0u64, 0f32);
    let total: f32 = seen.iter().map(|s| s.weight).sum();
    for a in seen {
        if best.1 > total * 0.5 {
            break;
        }
        let near = |b: &&Seen| r.planes.iter().zip(a.v.iter().zip(&b.v)).all(|(r, (a, b))| (a - b).abs() <= r.limit);
        let (bits, weight) = seen.iter().filter(near).fold((0, 0.), |s, b| (s.0 | bit(b), s.1 + b.weight));
        // The best views come first and win a tie.
        if weight > best.1 * 1.0001 {
            best = (bits, weight);
        }
    }
    (best.0, best.1 / total)
}

/// One value from several views: the mean of those that agree, with the grain of one of them, which
/// is another one in every picture. Gives the value, the plain mean, and whether they agree.
fn join(v: &[(f32, f32)], r: &Rules, plane: usize) -> (f32, f32, bool) {
    let rule = &r.planes[plane];
    match v {
        [] => (0., 0., false),
        [one] => (one.0, one.0, true),
        _ if r.alone => (v[0].0, v[0].0, true),
        _ => {
            let total: f32 = v.iter().map(|x| x.1).sum();
            let middle = if v.len() == 2 { if v[0].1 >= v[1].1 { v[0].0 } else { v[1].0 } } else {
                let mut s = [(0f32, 0f32); MANY];
                let s = &mut s[..v.len()];
                s.copy_from_slice(v);
                s.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                let mut sum = 0.;
                s.iter().find(|x| { sum += x.1; sum * 2. >= total }).map_or(s[0].0, |x| x.0)
            };
            let (mut sum, mut weight) = (0., 0.);
            for x in v.iter().filter(|x| (x.0 - middle).abs() <= rule.limit) {
                sum += x.0 * x.1;
                weight += x.1;
            }
            let mean = sum / weight;
            let own = v[r.turn % v.len()].0 - mean;
            let grain = if own.abs() <= rule.limit { (own * r.lift).clamp(-2.5 * rule.noise, 2.5 * rule.noise) } else { 0. };
            (mean + grain, mean, weight > total * 0.6)
        }
    }
}

impl Source<'_> {
    /// Where this view shows a spot, when it does. What stays in place on the screen, such as black bars or
    /// a logo, does not move with the camera, and nothing else may be taken from there.
    #[inline]
    fn place(&self, survey: &Survey, l: &Layout, x: f32, y: f32, stays: bool) -> Option<(f32, f32)> {
        let (u, v) = if stays { (x as f64, y as f64) } else { self.map.at(x as f64, y as f64) };
        let outside = u < -0.4 || v < -0.4 || u > l.w as f64 - 0.6 || v > l.h as f64 - 0.6;
        (!outside && !survey.holes[self.view.i].has((u + 0.5) as usize, (v + 0.5) as usize) && (stays || !survey.fixed(self.view.i).1.has((u + 0.5) as usize, (v + 0.5) as usize)))
            .then_some((u as f32, v as f32))
    }

    /// The value of one plane at a place of this view, as it would look at `at` in the picture worked on.
    #[inline]
    fn value(&self, l: &Layout, plane: usize, (u, v): (f32, f32), at: (f32, f32), stays: bool) -> Option<f32> {
        let (w, h) = l.size(plane);
        let px = &self.view.px[l.start(plane)..];
        let (sx, sy) = if plane == 0 { (1., 1.) } else { (l.sub.0 as f32, l.sub.1 as f32) };
        let (px_x, px_y) = ((u + 0.5) / sx - 0.5, (v + 0.5) / sy - 0.5);
        let value = if self.coarse && !stays {
            let mut sum = 0.;
            for (a, b) in [(-0.4, -0.4), (0.4, -0.4), (-0.4, 0.4), (0.4, 0.4)] {
                sum += sample(px, w, h, px_x + a, px_y + b)?;
            }
            sum / 4.
        } else {
            sample(px, w, h, px_x.clamp(0., w as f32 - 1.), px_y.clamp(0., h as f32 - 1.))?
        };
        Some(if stays { value / l.step() } else { self.light[plane].on(value / l.step(), at.0, at.1) })
    }

    fn see(&self, survey: &Survey, l: &Layout, plane: usize, x: f32, y: f32) -> Option<f32> {
        self.value(l, plane, self.place(survey, l, x, y, false)?, (x, y), false)
    }
}

/// What the views show in every plane at one spot of the picture `i`, the best view first.
fn look(sources: &[Source], survey: &Survey, l: &Layout, i: usize, x: f32, y: f32, out: &mut Vec<Seen>) {
    let stays = survey.fixed(i).0.has((x + 0.5) as usize, (y + 0.5) as usize);
    for (who, s) in sources.iter().enumerate() {
        if out.iter().any(|o| o.who == who) {
            continue;
        }
        let Some(at) = s.place(survey, l, x, y, stays) else { continue };
        let mut v = [0f32; 3];
        if (0..l.planes).all(|p| s.value(l, p, at, (x, y), stays).map(|new| v[p] = new).is_some()) {
            out.push(Seen { who, v, weight: s.weight });
        }
    }
}

/// Work out one picture. None when there is no hole in it.
pub fn fill(t: &View, info: &Info, survey: &Survey, picks: &Picks, views: &BTreeMap<usize, View>, sizes: &Sizes) -> Option<Patch> {
    let l = &info.layout;
    let hole = &survey.holes[t.i];
    let inner = hole.area()?;
    let even = |a: Area| Area { x0: a.x0 / l.sub.0 * l.sub.0, y0: a.y0 / l.sub.1 * l.sub.1, x1: a.x1.next_multiple_of(l.sub.0).min(l.w), y1: a.y1.next_multiple_of(l.sub.1).min(l.h) };
    let area = even(inner.grown(sizes.blend.ceil() as usize + 1, l.w, l.h));
    let wide = inner.grown((sizes.blend + sizes.ring) as usize + 1, l.w, l.h);
    let far = distance(hole, wide, sizes.ring + sizes.blend + 4.);
    let reach = |x: usize, y: usize| far[(y - wide.y0) * wide.w() + x - wide.x0];

    // Points around the hole, evenly spread.
    let still = &survey.fixed(t.i).1;
    let fits = |x: usize, y: usize| { let d = reach(x, y); d > sizes.blend + 0.5 && d <= sizes.blend + sizes.ring && !still.has(x, y) };
    let mut points: Vec<(f32, f32)> = (wide.y0..wide.y1).step_by(2).flat_map(|y| (wide.x0 + y / 2 % 2..wide.x1).step_by(2).map(move |x| (x, y)))
        .filter(|p| fits(p.0, p.1)).map(|p| (p.0 as f32, p.1 as f32)).collect();
    let keep = points.len().div_ceil(5000).max(1);
    if keep > 1 {
        points = points.into_iter().enumerate().filter(|p| (p.0 * 7919) % keep == 0).map(|p| p.1).collect();
    }
    let center = ((inner.x0 + inner.x1) as f64 / 2., (inner.y0 + inner.y1) as f64 / 2.);
    let size = (inner.w().max(inner.h()) as f64 / 2. + sizes.ring as f64).max(16.);
    let ring = Ring::new(points, t, l, center, size);

    // Line up every picked view.
    let grain = (survey.noise[0] / l.step()).max(0.3);
    let holds = ring.holds(grain);
    let mut dropped = 0;
    let mut sources: Vec<Source> = Vec::new();
    let mut gain = 1f32;
    for d in &picks.from {
        let Some(view) = views.get(d) else { continue };
        let near = survey.near(t.i, *d);
        let taken = [&survey.holes[*d], &survey.fixed(*d).1];
        // On a plain surround grain alone would push the place about. What the whole picture did is better.
        let placed = if holds { ring.refine(&[survey.wide(t.i, *d), near], view, l, &taken) } else { ring.judge(survey.wide(t.i, *d), view, l, &taken) };
        let Some((mut map, left, contrast, _)) = placed else {
            dropped += 1;
            continue;
        };
        // What is left must be mostly grain, or small beside what there is to see.
        let poor = left > (grain * 4. + 3.).max(contrast * 0.45);
        if poor {
            dropped += 1;
            // Two ways to find the place that agree: then it is right, and water or leaves moved there.
            let b = near.at(center.0, center.1);
            let agree = |m: &Map| { let a = m.at(center.0, center.1); (a.0 - b.0).hypot(a.1 - b.1) < l.w as f64 / 160. };
            if !agree(&map) && !agree(&survey.wide(t.i, *d)) {
                continue;
            }
            map = near;
        }
        let scale = map.scale(center.0, center.1);
        let middle = (center.0 as f32, center.1 as f32);
        let mut source = Source { view, map, light: vec![], weight: 0., coarse: scale > 1.4, poor, loose: if holds { 0. } else { l.w.max(l.h) as f32 / if survey.loose(t.i, *d) { 120. } else { 160. } } };
        for plane in 0..l.planes {
            source.light.push(Light::fit(&[], middle, size as f32, None));
            let here = |x: f32, y: f32| {
                let (sx, sy) = if plane == 0 { (1, 1) } else { l.sub };
                t.px[l.start(plane) + y as usize / sy * l.size(plane).0 + x as usize / sx] as f32 / l.step()
            };
            let skip = if plane == 0 { 1 } else { 2 };
            let pairs: Vec<_> = ring.points.iter().step_by(skip).filter_map(|p| {
                let (x, y) = if plane == 0 { *p } else { ((p.0 as usize / l.sub.0 * l.sub.0) as f32 + (l.sub.0 - 1) as f32 / 2., (p.1 as usize / l.sub.1 * l.sub.1) as f32 + (l.sub.1 - 1) as f32 / 2.) };
                let (a, top) = (here(p.0, p.1), l.top() / l.step());
                let b = source.see(survey, l, plane, x, y)?;
                // Burned out or crushed parts say nothing about light.
                (a > 1. && b > 1. && a < top - 1. && b < top - 1.).then_some((a, b, (x, y)))
            }).collect();
            source.light[plane] = Light::fit(&pairs, middle, size as f32, (plane > 0 && !l.rgb()).then(|| source.light[0].gain()));
        }
        let g = source.light[0].gain();
        if (g.ln()).abs() > gain.ln().abs() {
            gain = g;
        }
        let away = d.abs_diff(t.i) as f32 / info.fps() as f32;
        source.weight = 1. / (1. + away * 1.5) / (1. + (left / (grain * 1.6 + 0.8)).powi(2)) / (1. + 3. * (-scale.ln()).max(0.) as f32);
        sources.push(source);
    }
    // Poor views are for shots that have nothing better.
    let poor = !sources.is_empty() && sources.iter().all(|s| s.poor);
    if !poor {
        sources.retain(|s| !s.poor);
    }
    // The best view first.
    sources.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    sources.truncate(MANY);

    // Try the method where the answer is known: a place, its true value, and what each view says.
    let noises: Vec<f32> = (0..l.planes).map(|p| (survey.noise[p] / l.step()).max(0.3)).collect();
    // A color plane holds smaller differences than brightness does for the same change to the eye.
    let plain = |lift: f32| Rules { planes: noises.iter().enumerate().map(|(p, n)| Rule { limit: n * 4.5 + if p == 0 || l.rgb() { 5. } else { 3. }, noise: *n }).collect(), lift, alone: false, turn: t.i };
    let mut rules = plain(1.);
    let truth = |x: f32, y: f32| {
        let mut v = [0f32; 3];
        for (p, v) in v.iter_mut().enumerate().take(l.planes) {
            let (sx, sy) = if p == 0 { (1, 1) } else { l.sub };
            *v = t.px[l.start(p) + y as usize / sy * l.size(p).0 + x as usize / sx] as f32 / l.step();
        }
        v
    };
    struct Probe {
        at: (f32, f32),
        true_: [f32; 3],
        seen: Vec<Seen>,
    }
    let ask = |x: f32, y: f32| {
        let mut seen = Vec::with_capacity(sources.len());
        look(&sources, survey, l, t.i, x, y, &mut seen);
        (!seen.is_empty()).then(|| Probe { at: (x, y), true_: truth(x, y), seen })
    };
    let probe: Vec<Probe> = ring.points.iter().step_by((ring.points.len() / 1500).max(1)).filter_map(|p| ask(p.0, p.1)).collect();
    let mean = |r: &Rules, x: &Probe, plane: usize| {
        let bits = group(&x.seen, r).0;
        let v: Vec<(f32, f32)> = x.seen.iter().filter(|s| bits >> s.who & 1 == 1).map(|s| (s.v[plane], s.weight)).collect();
        join(&v, r, plane).1
    };
    let off = |r: &Rules, x: &Probe, color: f32| group(&x.seen, r).1 <= 0.6 || (0..l.planes).any(|p| (mean(r, x, p) - x.true_[p]).abs() > r.planes[p].limit * if p == 0 || l.rgb() { 1.3 } else { color });
    let wrong = |r: &Rules, x: &Probe| off(r, x, 1.3);
    let share = |r: &Rules| probe.iter().filter(|x| wrong(r, x)).count() as f32 / probe.len().max(1) as f32;
    let mut miss = share(&rules);
    // Water, leaves or people around the hole: a mix of moments would smear them, one moment at least looks real.
    let moving = poor || miss > 0.12;
    if moving {
        rules.alone = true;
        miss = miss.max(share(&rules));
    }
    let error = (probe.iter().map(|x| (mean(&rules, x, 0) - x.true_[0]).powi(2)).sum::<f32>() / probe.len().max(1) as f32).sqrt();
    let many: Vec<(Vec<(f32, f32)>, f32)> = probe.iter().filter(|x| x.seen.len() > 1).map(|x| (x.seen.iter().map(|s| (s.v[0], s.weight)).collect(), x.true_[0])).collect();
    if many.len() > 200 && !moving {
        // Taking a pixel between four others softens its grain. Bring it back to what this picture has.
        let n = many.iter().map(|x| x.0.len()).sum::<usize>() as f32 / many.len() as f32;
        let mut free = plain(1.);
        free.planes[0].noise = 99.;
        let own = spread(many.iter().map(|x| { let j = join(&x.0, &free, 0); (j.0 - j.1).abs() }).collect()).powi(2);
        let all = spread(many.iter().map(|x| (join(&x.0, &free, 0).1 - x.1).abs()).collect()).powi(2);
        if own > 0.01 {
            rules.lift = ((all - 2. * own / (n - 1.).max(1.)) / own).max(0.).sqrt().clamp(0.8, 1.6);
        }
    }
    // Directions from the middle of the hole in which the surroundings do not fit, and whether that is right
    // beside the hole or farther out.
    let side = |x: f32, y: f32| ((y - center.1 as f32).atan2(x - center.0 as f32) / std::f32::consts::TAU * 12. + 12.) as usize % 12;
    let (mut sides, mut bands) = ([(0u32, 0u32); 12], [(0u32, 0u32); 2]);
    for x in &probe {
        let off = wrong(&rules, x) as u32;
        let far = reach(x.at.0 as usize, x.at.1 as usize) > sizes.blend + sizes.ring * 0.4;
        for s in [&mut sides[side(x.at.0, x.at.1)], &mut bands[far as usize]] {
            s.0 += 1;
            s.1 += off;
        }
    }
    let bad: [bool; 12] = sides.map(|s| s.0 >= 12 && s.1 * 10 > s.0 * 4);
    let [inner_miss, outer_miss] = bands.map(|b| b.1 as f32 / b.0.max(1) as f32);
    let shaky = moving || miss > 0.12;

    let (mut close, mut strange) = (0u32, 0u32);
    for y in (area.y0..area.y1).step_by(2) {
        for x in (area.x0..area.x1).step_by(2) {
            let d = reach(x, y);
            if d > 0.5 && d <= sizes.blend + 1. && !still.has(x, y) {
                if let Some(p) = ask(x as f32, y as f32) {
                    close += 1;
                    // Compression lets the color of the object run a little way into what is beside it.
                    strange += off(&rules, &p, 2.6) as u32;
                }
            }
        }
    }
    let beside = strange as f32 / close.max(1) as f32;

    let (w, h) = (area.w(), area.h());
    let mut weight = vec![0f32; w * h];
    let mut class = vec![Class::Kept; w * h];
    let mut facts = Facts { views: sources.len(), dropped, error, miss, beside, grain, moving, gain, inner: inner_miss.max(beside), outer: outer_miss, ..Facts::default() };
    let unseen = |x: usize, y: usize| {
        let step = (l.w.max(l.h) / 480).max(1) as isize;
        // The nearest points of the coarse grid that was looked up in every picture.
        picks.never.binary_search_by(|p| (p.1, p.0).cmp(&(y as u16, x as u16))).is_ok()
            || [0, step].iter().any(|dy| [0, step].iter().any(|dx| {
                let (gx, gy) = (x as isize / step * step + dx, y as isize / step * step + dy);
                picks.never.binary_search_by(|p| (p.1 as isize, p.0 as isize).cmp(&(gy, gx))).is_ok()
            }))
    };
    let (sx, sy) = l.sub;
    let mut planes: Vec<Vec<f32>> = (0..l.planes).map(|p| if p == 0 { vec![0f32; w * h] } else { vec![0f32; w.div_ceil(sx) * h.div_ceil(sy)] }).collect();
    let top = l.top();
    // Pixels for which some views show something clearly different.
    let mut parted = vec![false; w * h];
    // Pixels whose views tell of a change with time, though most of them agree.
    let mut turned = vec![false; w * h];
    let mut seen: Vec<Seen> = Vec::with_capacity(MANY);
    let mut some: Vec<(f32, f32)> = Vec::with_capacity(MANY);
    let finish = |j: (f32, f32, bool)| ((if sizes.smooth { j.1 } else { j.0 }) * l.step()).clamp(0., top);
    // One color pixel at a time, with the brightness pixels it covers.
    for cy in 0..h.div_ceil(sy) {
        for cx in 0..w.div_ceil(sx) {
            let (fx, fy) = (area.x0 + cx * sx, area.y0 + cy * sy);
            let spots = || (fy..(fy + sy).min(l.h)).flat_map(|y| (fx..(fx + sx).min(l.w)).map(move |x| (x, y)));
            if spots().all(|p| reach(p.0, p.1) >= sizes.blend + 1.) {
                continue;
            }
            seen.clear();
            look(&sources, survey, l, t.i, fx as f32 + (sx - 1) as f32 / 2., fy as f32 + (sy - 1) as f32 / 2., &mut seen);
            if seen.len() < sources.len() && sx * sy > 1 {
                // One corner of it may still be shown.
                spots().for_each(|p| look(&sources, survey, l, t.i, p.0 as f32, p.1 as f32, &mut seen));
                seen.sort_by_key(|s| s.who);
            }
            let (bits, part) = group(&seen, &rules);
            let within = |who: usize| bits >> who & 1 == 1;
            // Views that show something clearly different, not just a trace of color from the object nearby.
            let (apart, mid) = {
                let all: f32 = seen.iter().map(|s| s.weight).sum();
                let ours: f32 = seen.iter().filter(|s| within(s.who)).map(|s| s.weight).sum();
                let mut mid = [0f32; 3];
                seen.iter().filter(|s| within(s.who)).for_each(|s| (0..3).for_each(|p| mid[p] += s.v[p] * s.weight / ours));
                let far = |s: &&Seen| rules.planes.iter().enumerate().any(|(p, r)| (s.v[p] - mid[p]).abs() > r.limit * if p == 0 || l.rgb() { 1. } else { 2. });
                (seen.iter().filter(far).map(|s| s.weight).sum::<f32>() > all * 0.15, mid)
            };
            for (p, plane) in planes.iter_mut().enumerate().skip(1) {
                some.clear();
                some.extend(seen.iter().filter(|s| within(s.who)).map(|s| (s.v[p], s.weight)));
                plane[cy * w.div_ceil(sx) + cx] = if some.is_empty() {
                    // Keep the old color where there is no new one: the spot is not filled then either.
                    t.px[l.start(p) + fy / sy * l.size(p).0 + fx / sx] as f32
                } else { finish(join(&some, &rules, p)) };
            }
            // The last view before and the first one after this picture must both be among those that agree.
            // Or else something changed here in between, and nothing tells when.
            let ends = [seen.iter().filter(|s| sources[s.who].view.i < t.i).max_by_key(|s| sources[s.who].view.i), seen.iter().filter(|s| sources[s.who].view.i > t.i).min_by_key(|s| sources[s.who].view.i)];
            let other = |s: &Seen| !within(s.who) && rules.planes.iter().enumerate().any(|(p, r)| (s.v[p] - mid[p]).abs() > r.limit * if p == 0 || l.rgb() { 1. } else { 1.6 });
            let turn = apart || ends.into_iter().flatten().any(other);
            // Where the place is not sure, a spot is right only if everything near it looks the same.
            let slips = seen.iter().any(|s| {
                let (from, by) = (&sources[s.who], sources[s.who].loose);
                by > 0. && [(-1., 0.), (1., 0.), (0., -1.), (0., 1.), (0.5, 0.5), (-0.5, -0.5)].iter().any(|o| {
                    from.see(survey, l, 0, fx as f32 + o.0 * by, fy as f32 + o.1 * by).is_none_or(|v| (v - s.v[0]).abs() > rules.planes[0].limit)
                })
            });
            for (px, py) in spots() {
                let d = reach(px, py);
                if d >= sizes.blend + 1. {
                    continue;
                }
                let stays = survey.fixed(t.i).0.has(px, py);
                // Right beside a bar or logo a pixel can hold a bit of both.
                let mixed = !stays && still.has(px, py);
                some.clear();
                let (mut views, mut others) = (0, [(0f32, 0f32); MANY]);
                for (who, s) in sources.iter().enumerate() {
                    let at = (px as f32, py as f32);
                    let Some(v) = s.place(survey, l, at.0, at.1, stays).and_then(|p| s.value(l, 0, p, at, stays)) else { continue };
                    if within(who) { some.push((v, s.weight)) } else { others[views - some.len()] = (v, s.weight) }
                    views += 1;
                }
                let strayed = some.is_empty();
                if strayed {
                    some.extend_from_slice(&others[..views]);
                }
                let joined = join(&some, &rules, 0);
                let i = (py - area.y0) * w + px - area.x0;
                planes[0][i] = finish(joined);
                let inside = d <= 0.;
                if some.is_empty() {
                    if inside {
                        let never = unseen(px, py);
                        class[i] = if never { Class::Never } else { Class::Unfit };
                        if never { facts.never += 1 } else { facts.unfit += 1 }
                        facts.hole += 1;
                    }
                    continue;
                }
                let k = (1. - d / (sizes.blend + 1.)).clamp(0., 1.);
                weight[i] = if inside { 1. } else { k * k * (3. - 2. * k) };
                if inside {
                    facts.hole += 1;
                    facts.single += (views == 1) as usize;
                    parted[i] = views > 1 && apart && !rules.alone;
                    turned[i] = turn;
                    let doubt = shaky || slips || mixed || strayed && !rules.alone || part <= 0.6 || !joined.2 || bad[side(px as f32, py as f32)];
                    class[i] = if doubt { Class::Doubt } else { Class::Filled };
                }
            }
        }
    }
    // A change with time covers a patch. Single pixels that disagree are only hard edges that lie a little off.
    let patches = |marks: &[bool]| -> Vec<(usize, usize)> {
        (0..w * h).filter(|i| marks[*i]).map(|i| (i % w, i / w)).filter(|(x, y)| {
            let (mut on, mut all) = (0, 0);
            for v in y.saturating_sub(3)..(y + 4).min(h) {
                for u in x.saturating_sub(3)..(x + 4).min(w) {
                    if class[v * w + u] != Class::Kept {
                        all += 1;
                        on += marks[v * w + u] as u32;
                    }
                }
            }
            on * 2 >= all
        }).collect()
    };
    let split = patches(&parted).len();
    let changed = patches(&turned);
    for (x, y) in changed {
        for v in y.saturating_sub(3)..(y + 4).min(h) {
            for u in x.saturating_sub(3)..(x + 4).min(w) {
                if class[v * w + u] == Class::Filled {
                    class[v * w + u] = Class::Doubt;
                }
            }
        }
    }
    facts.filled = class.iter().filter(|c| **c == Class::Filled).count();
    facts.doubt = class.iter().filter(|c| **c == Class::Doubt).count();
    // Someone who walks by behind the object is cut off at the edge of the hole, or missing altogether.
    // Then no part of the hole can be called right, even where the other pictures agree.
    facts.moving |= miss > 0.03 || beside > 0.08 || split * 33 > facts.hole;
    facts.split = split;
    let mut patch = Patch { area, planes, weight, class, facts };
    if facts.moving {
        patch.doubt();
    }
    Some(patch)
}

#[cfg(test)]
mod tests {
    use super::{hidden, Facts};

    fn facts(seen: &str) -> Vec<Facts> {
        // n: moving right beside the hole, f: moving farther out, -: nothing, o: no hole
        seen.chars().map(|c| Facts { hole: (c != 'o') as usize, moving: "nf".contains(c), inner: if c == 'n' { 0.3 } else { 0. }, outer: if c == 'f' { 0.3 } else { 0. }, ..Facts::default() }).collect()
    }
    fn held(seen: &str, cut: usize) -> String {
        hidden(&facts(seen), |i| (i >= cut) as usize).iter().map(|h| if *h { 'x' } else { '.' }).collect()
    }

    #[test]
    fn someone_behind_the_object_stays_in_doubt_until_seen_to_leave() {
        assert_eq!(held("--fn---nf--", 99), "....xxx....");
        // Went behind and never came out, or was there from the start.
        assert_eq!(held("--fn-----", 99), "....xxxxx");
        assert_eq!(held("----nf---", 99), "xxxx.....");
        // Left without going behind.
        assert_eq!(held("--fff----", 99), ".........");
        // Not across a cut, and not where there is no hole.
        assert_eq!(held("--fn---nf--", 5), "....xxx....");
        assert_eq!(held("--fn---ff--", 5), "....x......");
        assert_eq!(held("--fn-oo-ff-", 99), "....x......");
        assert_eq!(held("---------", 99), ".........");
    }
}
