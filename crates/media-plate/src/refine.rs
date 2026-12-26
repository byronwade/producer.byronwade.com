//! From a rough mask to a steady matte with soft edges. Where the background behind the edge is known from
//! other pictures, how much of a pixel is object follows from the two colors. A person's strokes always win.
use crate::{
    align::View, fill::{Class, Patch}, hole::{distance, Area, Spans}, list, media_file, number, only, own, plan::small, plate::{beside, paint, prepare, runs, Setup}, read_json, round,
    stroke::{brush, join, lay, time_of, with_earlier, Laid, Mark}, track::Plane, video::{gray, open, Kind, Layout, Writer}, Result,
};
use serde_json::{json, Value};
use std::path::Path;

pub const SETTINGS: [&str; 11] = ["file", "mask", "start", "end", "softness", "steady", "corrections", "remove", "previous", "side_by_side", "memory_mb"];

/// The matte of one picture.
struct Cut {
    area: Option<Area>,
    alpha: Vec<f32>,
    facts: Facts,
}

#[derive(Clone, Copy, Default)]
struct Facts {
    /// Pixels of the edge, and those of them where the background is not known or looks like the object.
    edge: usize,
    guessed: usize,
    /// Object found right at the outer limit of what was looked at.
    rim: usize,
    limit: usize,
}

/// A strand is partly see-through itself, so its color counts only where no sure color explains the pixel.
const PEAK: f32 = 5.;
const WAYS: [(f32, f32); 12] = [(1., 0.), (0.866, 0.5), (0.5, 0.866), (0., 1.), (-0.5, 0.866), (-0.866, 0.5), (-1., 0.), (-0.866, -0.5), (-0.5, -0.866), (0., -1.), (0.5, -0.866), (0.866, -0.5)];

/// A picture's color at a pixel, 0 to 255 in each plane.
fn color(px: &[u16], l: &Layout, x: usize, y: usize) -> [f32; 3] {
    let mut c = [0.; 3];
    for (p, c) in c.iter_mut().enumerate().take(l.planes) {
        let (sx, sy) = if p == 0 { (1, 1) } else { l.sub };
        *c = px[l.start(p) + y / sy * l.size(p).0 + x / sx] as f32 / l.step();
    }
    c
}

fn far(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The new background's color at a pixel of a patch.
fn behind(p: &Patch, l: &Layout, i: usize) -> [f32; 3] {
    let (w, mut c) = (p.area.w(), [0.; 3]);
    for (k, c) in c.iter_mut().enumerate().take(l.planes) {
        let (sx, sy) = if k == 0 { (1, 1) } else { l.sub };
        *c = p.planes[k][i / w / sy * w.div_ceil(sx) + i % w / sx] / l.step();
    }
    c
}

fn cut(v: &View, patch: Option<&Patch>, rough: &[u16], laid: &[Laid], s: &Setup, band: f32) -> Cut {
    let l = &s.info.layout;
    let (w, h) = (l.w, l.h);
    let mut alpha = vec![0f32; w * h];
    let mut facts = Facts::default();
    let Some(p) = patch else {
        return Cut { area: None, alpha, facts };
    };
    let a = p.area;
    let (aw, ah) = (a.w(), a.h());
    // Strokes first change what counts as sure, so that colors are learned from the right places.
    let mut said: Vec<Option<bool>> = vec![None; aw * ah];
    let mut soft = vec![false; aw * ah];
    for one in laid.iter().filter(|x| x.strength > 0.5) {
        brush(&one.stroke, w, h, |x, y, share| {
            if share > 0.5 && x >= a.x0 && x < a.x1 && y >= a.y0 && y < a.y1 {
                let i = (y - a.y0) * aw + x - a.x0;
                match one.stroke.mark {
                    Mark::Soft => soft[i] = true,
                    m => said[i] = Some(m == Mark::Object),
                }
            }
        });
    }
    let inside = Spans::new(a, |x, y| said[(y - a.y0) * aw + x - a.x0].unwrap_or(rough[y * w + x] > 32767));
    let outside = Spans::new(a, |x, y| !inside.has(x, y));
    let (out, deep) = (distance(&inside, a, band * 3.), distance(&outside, a, band * 3.));
    let sure = (band * 0.6).max(2.);
    let depth = |i: usize| if deep[i] > 0. { deep[i] - 0.5 } else { 0.5 - out[i] };

    let mine: Vec<[f32; 3]> = (0..aw * ah).map(|i| color(&v.px, l, a.x0 + i % aw, a.y0 + i / aw)).collect();
    let back: Vec<[f32; 3]> = (0..aw * ah).map(|i| behind(p, l, i)).collect();
    let known = |i: usize| p.weight[i] > 0. && !matches!(p.class[i], Class::Never | Class::Unfit | Class::Doubt);
    let noise = (p.facts.error.max(p.facts.grain) * 1.6 + 1.).max(2.);
    // The mean over the pixels right around one, of those that may count.
    let average = |i: usize, ok: &dyn Fn(f32) -> bool| {
        let (x, y) = (i % aw, i / aw);
        let (mut c, mut n) = ([0f32; 3], 0.);
        for v in y.saturating_sub(1)..(y + 2).min(ah) {
            for u in x.saturating_sub(1)..(x + 2).min(aw) {
                let j = v * aw + u;
                if ok(depth(j)) {
                    (0..3).for_each(|k| c[k] += mine[j][k]);
                    n += 1.;
                }
            }
        }
        if n > 0. { c.map(|v| v / n) } else { mine[i] }
    };

    for i in 0..aw * ah {
        let d = depth(i);
        let out = &mut alpha[(a.y0 + i / aw) * w + a.x0 + i % aw];
        if let Some(object) = said[i] {
            *out = object as u8 as f32;
            continue;
        }
        // Hair has gaps well inside a hasty outline. They can be seen where the background is known.
        if !soft[i] && d >= if known(i) { band * 1.3 } else { sure } {
            *out = 1.;
            continue;
        }
        if !soft[i] && d < -band {
            continue;
        }
        facts.edge += 1;
        let plain = (d / 2.5 + 0.5).clamp(0., 1.);
        let (x, y) = ((i % aw) as f32, (i / aw) as f32);
        let mut objects: Vec<([f32; 3], f32)> = Vec::with_capacity(24);
        let mut grounds: Vec<[f32; 3]> = Vec::with_capacity(12);
        let clear = known(i);
        for way in WAYS {
            let mut peak: Option<(f32, usize)> = None;
            let mut inner: Option<(f32, usize)> = None;
            for step in 1..(band * 3.) as usize {
                let (u, v) = (x + way.0 * step as f32, y + way.1 * step as f32);
                if u < 0. || v < 0. || u >= aw as f32 - 0.5 || v >= ah as f32 - 0.5 {
                    break;
                }
                let j = (v + 0.5) as usize * aw + (u + 0.5) as usize;
                let q = depth(j);
                if said[j] == Some(true) {
                    inner = Some((band * 2., j));
                    break;
                }
                // Just inside a hasty outline there may still be hair with gaps, so it looks deeper.
                if q >= sure && !soft[j] {
                    if inner.is_none_or(|b| q > b.0) {
                        inner = Some((q, j));
                    }
                    if q >= band * 1.3 {
                        break;
                    }
                    continue;
                }
                if inner.is_some() {
                    break;
                }
                if q < -band * 0.9 && !clear {
                    grounds.push(average(j, &|d| d < -band * 0.8));
                    break;
                }
                // A strand of hair has a color of its own, which no sure part shows.
                if clear && known(j) && step as f32 <= band * 0.6 {
                    let e = far(&mine[j], &back[j]);
                    if e > noise * 6. && peak.is_none_or(|p| e > p.0) {
                        peak = Some((e, j));
                    }
                }
            }
            if let Some((q, j)) = inner {
                objects.push((average(j, &|d| d >= q - 1.5), 0.));
            }
            if let Some((_, j)) = peak {
                objects.push((mine[j], PEAK));
            }
        }
        if clear {
            grounds = vec![back[i]];
        }
        let (mut sum, mut weight, mut trust, mut apart) = (0f32, 0f32, 0f32, noise * 2.);
        for (f, cost) in &objects {
            for b in &grounds {
                let size = far(f, b);
                if size < noise * 2. {
                    continue;
                }
                apart = apart.max(size);
                let m = &mine[i];
                let share = ((0..3).map(|k| (m[k] - b[k]) * (f[k] - b[k])).sum::<f32>() / size / size).clamp(0., 1.);
                let made = [0, 1, 2].map(|k| b[k] + (f[k] - b[k]) * share);
                let k = (-0.5 * ((far(m, &made) / noise).powi(2) + cost)).exp() + 1e-6;
                sum += share * k;
                weight += k;
                trust += ((size / noise - 2.) / 6.).clamp(0., 1.) * k;
            }
        }
        if weight == 0. {
            facts.guessed += 1;
            *out = plain;
            continue;
        }
        let (mix, mut trust) = (sum / weight, trust / weight);
        if !clear {
            // A color from beside the hole is only a stand-in for what is really behind.
            trust *= 0.5;
        }
        // Grain and small misfits must not show up as a veil, far from the object least of all.
        let low = (noise * 0.6 / apart).min(0.3) * if d < -band * 0.5 { 1.6 } else { 1. };
        let mix = if mix < low { mix * (mix / low).powi(2) } else if mix > 1. - low { 1. - (1. - mix) * ((1. - mix) / low).powi(2) } else { mix };
        facts.guessed += (!clear || trust < 0.4) as usize;
        if d < -band * 0.8 && !soft[i] {
            facts.limit += 1;
            facts.rim += (mix > 0.25 && trust > 0.4) as usize;
        }
        *out = plain + (mix - plain) * trust;
    }
    Cut { area: Some(a), alpha, facts }
}

/// One picture waiting for its neighbors.
struct Held {
    i: usize,
    px: Vec<u16>,
    luma: Plane,
    cut: Cut,
    patch: Option<Patch>,
    rough: Vec<u16>,
    /// The matte its neighbors may lean on, where a correction is for this picture only.
    shared: Option<Vec<f32>>,
}

const BLOCK: usize = 8;

/// Where each small block of the edge was in another picture.
fn moves(a: &Held, b: &Held) -> Vec<(usize, usize, f32, f32)> {
    let (Some(area), Some(other)) = (a.cut.area, b.cut.area) else { return vec![] };
    let w = a.luma.w;
    let middle = |a: &Area| ((a.x0 + a.x1) as f32 / 2., (a.y0 + a.y1) as f32 / 2.);
    let start = (middle(&other).0 - middle(&area).0, middle(&other).1 - middle(&area).1);
    let blocks: Vec<(usize, usize)> = (area.y0..area.y1).step_by(BLOCK).flat_map(|y| (area.x0..area.x1).step_by(BLOCK).map(move |x| (x, y))).filter(|(x, y)| {
        (*y..(y + BLOCK).min(area.y1)).any(|y| a.cut.alpha[y * w + x..y * w + (x + BLOCK).min(area.x1)].iter().any(|v| (0.02..0.98).contains(v)))
    }).collect();
    crate::each(&blocks, |(x, y)| {
        let mut spots = Vec::with_capacity(144);
        for v in (y.saturating_sub(8)..(y + BLOCK + 8).min(a.luma.h - 1)).step_by(2) {
            for u in (x.saturating_sub(8)..(x + BLOCK + 8).min(w - 1)).step_by(2) {
                spots.push((u as f32, v as f32, a.luma.px[v * w + u], a.cut.alpha[v * w + u] + 0.05));
            }
        }
        let cost = |dx: f32, dy: f32| spots.iter().map(|s| (b.luma.at(s.0 + dx, s.1 + dy) - s.2).abs().min(50.) * s.3).sum::<f32>();
        let mut best = (f32::MAX, start.0, start.1);
        for (reach, step) in [(3, 3f32), (2, 1.), (1, 0.5), (1, 0.25)] {
            let (cx, cy) = (best.1, best.2);
            for v in -reach..=reach {
                for u in -reach..=reach {
                    let (dx, dy) = (cx + u as f32 * step, cy + v as f32 * step);
                    let c = cost(dx, dy) * (1. + 0.01 * (dx - start.0).hypot(dy - start.1));
                    if c < best.0 {
                        best = (c, dx, dy);
                    }
                }
            }
        }
        (*x, *y, best.1, best.2)
    })
}

/// Bend each edge pixel toward what the same spot of the object had one picture earlier and later.
/// Also gives how much the edge had changed since the picture before.
fn steady(now: &Held, near: &[&Held], amount: f32, noise: f32) -> (Vec<f32>, f64, usize) {
    let mut out = now.cut.alpha.clone();
    let (w, h) = (now.luma.w, now.luma.h);
    let (mut change, mut count) = (0f64, 0);
    let Some(area) = now.cut.area.filter(|_| !near.is_empty()) else { return (out, change, count) };
    let mut weight = vec![1f32; w * h];
    for other in near {
        let lookup = Plane { w, h, px: other.shared.as_ref().unwrap_or(&other.cut.alpha).clone() };
        for (bx, by, dx, dy) in moves(now, other) {
            for y in by..(by + BLOCK).min(area.y1) {
                for x in bx..(bx + BLOCK).min(area.x1) {
                    let i = y * w + x;
                    let mine = now.cut.alpha[i];
                    let theirs = lookup.at(x as f32 + dx, y as f32 + dy);
                    if mine < 0.01 && theirs < 0.01 {
                        continue;
                    }
                    if other.i < now.i {
                        change += (mine - theirs).abs() as f64;
                        count += 1;
                    }
                    let mut e = 0.;
                    for (u, v) in [(0., 0.), (1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                        let (px, py) = (x as f32 + u, y as f32 + v);
                        e += (now.luma.at(px, py) - other.luma.at(px + dx, py + dy)).abs() / 5.;
                    }
                    let k = amount * (-(e / (noise * 3.)).powi(2)).exp() * (-((mine - theirs) / 0.3).powi(2)).exp();
                    out[i] += theirs * k;
                    weight[i] += k;
                }
            }
        }
    }
    for y in area.y0..area.y1 {
        (area.x0..area.x1).for_each(|x| out[y * w + x] /= weight[y * w + x]);
    }
    (out, change, count)
}

fn touch(alpha: &mut [f32], laid: &[Laid], w: usize, h: usize) {
    for one in laid.iter().filter(|x| x.stroke.mark != Mark::Soft) {
        let goal = (one.stroke.mark == Mark::Object) as u8 as f32;
        // Well inside its time a stroke counts in full, and lets go toward the end of its reach.
        let k = (one.strength * 2.).min(1.);
        brush(&one.stroke, w, h, |x, y, share| alpha[y * w + x] += (goal - alpha[y * w + x]) * share * k);
    }
}

/// The object on a plain color. With the true background known, its color is taken out of the soft edge.
fn over(h: &Held, matte: &[u16], l: &Layout, flat: &[u16; 3], clean: bool) -> Vec<u16> {
    let mut out = vec![0u16; h.px.len()];
    for (p, plain) in flat.iter().enumerate().take(l.planes) {
        let ((w, high), sub) = (l.size(p), if p == 0 { (1, 1) } else { l.sub });
        for y in 0..high {
            for x in 0..w {
                let (fx, fy) = (x * sub.0, y * sub.1);
                let i = l.start(p) + y * w + x;
                let a = matte[fy * l.w + fx] as f32 / 65535.;
                let mut v = h.px[i] as f32 * a;
                if let Some(t) = h.patch.as_ref().filter(|t| clean && a > 0. && a < 1. && fx >= t.area.x0 && fx < t.area.x1 && fy >= t.area.y0 && fy < t.area.y1) {
                    let k = (fy - t.area.y0) * t.area.w() + fx - t.area.x0;
                    if t.weight[k] > 0. {
                        v = (h.px[i] as f32 - behind(t, l, k)[p] * l.step() * (1. - a)).clamp(0., l.top() * a);
                    }
                }
                out[i] = (v + *plain as f32 * (1. - a) + 0.5).clamp(0., l.top()) as u16;
            }
        }
    }
    out
}

const NEEDS_MASK: &str = "Give a mask to refine. A box or a track does not show the outline of the object.";

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, &SETTINGS)?;
    crate::unused(output, &["matte.mov", "side-by-side.mp4"])?;
    let source = media_file(&config["file"])?;
    let (mut all, earlier) = with_earlier(&source, config)?;
    if !all["mask"].is_string() {
        return Err(NEEDS_MASK.into());
    }
    let pair = crate::choice(&all, "side_by_side", &["on", "off"])? == "on";
    let amount = number(&all, "steady", 0.5, 0., 1.)? as f32;
    let whole = open(&source, 0., None)?.layout;
    let band = number(&all, "softness", 1. / 80., 0.001, 0.05)? * whole.w.max(whole.h) as f64;
    let s = prepare(&json!({"file": all["file"], "mask": all["mask"], "start": all["start"], "end": all["end"], "memory_mb": all["memory_mb"], "blend": 2, "grow": (band + 2.).min(200.)}), true)?;
    if s.marked.kind != "mask" {
        return Err(NEEDS_MASK.into());
    }
    let info = &s.info;
    let l = &info.layout;
    if s.survey.cores.iter().all(|c| c.is_empty()) {
        return Err("The mask is empty in this part of the video, so there is nothing to refine".into());
    }
    join(&mut all, earlier, info)?;
    let laid = lay(list(&all, "corrections")?, info)?;
    let n = info.times.len();
    let flat = paint(l, info.full_range(), [0.16, 0.42, 0.36]);
    let noise = (s.survey.noise[0] / l.step()).max(1.);
    let mut facts = vec![Facts::default(); n];
    let (mut before, mut after, mut counted) = (0f64, 0f64, 0usize);
    let shot = |a: usize, b: usize| s.survey.places[a].shot == s.survey.places[b].shot;

    let others = own::others(output);
    let (_, left) = own::attempt(output, |desk| {
        let (matte, side) = (desk.file("matte.mov")?, desk.file("side-by-side.mp4")?);
        let mut out = Writer::new(info, &gray(l.w, l.h, 16), Kind::Matte, &matte)?;
        let mut two = if pair { Some(Writer::new(info, &l.wide(), Kind::Pair, &side)?) } else { None };
        let mut masks = s.marked.open(info)?;
        let mut held: Vec<Held> = Vec::new();
        let mut last: Option<Held> = None;
        // Works on the middle of three pictures, or with one neighbor at the ends.
        let mut finish = |now: &Held, near: &[&Held]| -> Result<()> {
            let (mut alpha, change, count) = steady(now, near, amount, noise);
            touch(&mut alpha, &laid[now.i], l.w, l.h);
            (before, counted) = (before + change, counted + count);
            let done = Held { i: now.i, px: vec![], luma: now.luma.clone(), cut: Cut { area: now.cut.area, alpha, facts: now.cut.facts }, patch: None, rough: vec![], shared: None };
            if let Some(p) = last.as_ref().filter(|_| count > 0) {
                after += steady(&done, &[p], 0., noise).1;
            }
            let new: Vec<u16> = done.cut.alpha.iter().map(|a| (a.clamp(0., 1.) * 65535. + 0.5) as u16).collect();
            let times = info.repeat(now.i);
            out.add(&new, times)?;
            if let Some(two) = &mut two {
                two.add(&beside(&over(now, &now.rough, l, &flat, false), &over(now, &new, l, &flat, true), l), times)?;
            }
            last = Some(done);
            Ok(())
        };
        s.go(|_| masks.mask(), |v, p, rough| {
            let here = &laid[v.i];
            let shared = here.iter().any(|x| x.alone).then(|| {
                let rest: Vec<Laid> = here.iter().filter(|x| !x.alone).cloned().collect();
                cut(v, p, rough, &rest, &s, band as f32).alpha
            });
            (cut(v, p, rough, here, &s, band as f32), rough.clone(), shared)
        }, |i, px, patch, (cut, rough, shared)| {
            facts[i] = cut.facts;
            let new = Held { i, luma: small(&px, info, 1), px, cut, patch, rough, shared };
            if let Some((now, old)) = held.split_last() {
                finish(now, &old.iter().chain([&new]).filter(|h| shot(h.i, now.i)).collect::<Vec<_>>())?;
            }
            held.push(new);
            if held.len() > 2 {
                held.remove(0);
            }
            Ok(())
        })?;
        if let Some((now, old)) = held.split_last() {
            finish(now, &old.iter().filter(|h| shot(h.i, now.i)).collect::<Vec<_>>())?;
        }
        out.finish()?;
        if let Some(two) = two {
            two.finish()?;
        }
        if !info.untouched() {
            return Err("The original changed while this job ran, so the result was not kept. Try again.".into());
        }
        desk.publish(if pair { vec![matte, side] } else { vec![matte] })
    })?;

    let unsure = runs(info, |i| (facts[i].guessed * 5 > facts[i].edge * 2 && facts[i].edge > 0).then_some((0, None)));
    let tight = runs(info, |i| (facts[i].rim * 12 > facts[i].limit && facts[i].rim > 8).then_some((0, None)));
    let mut notes = info.notes.clone();
    if !unsure.is_empty() {
        notes.push("At some times the background behind much of the edge is not known, or looks like the object. The edge there follows the rough mask. Check it and correct it where needed.".into());
    }
    if !tight.is_empty() {
        notes.push("At some times the object seems to reach farther out than the rough mask and the softness setting allow. Raise softness, or widen the mask there.".into());
    }
    let mut alone = 0;
    for f in list(&all, "corrections")? {
        let i = info.at(time_of(f)?)?;
        let next = |j: usize| laid.get(j).is_some_and(|l| !l.is_empty());
        alone += (number(f, "reach", 0.5, 0., 2.)? * info.fps() > 2. && !next(i + 1) && (i == 0 || !next(i - 1))) as usize;
    }
    if alone > 0 {
        notes.push("What lies under some corrections could not be followed, so they count for their own picture only.".into());
    }
    notes.extend(others.into_iter().chain(left));
    let mask = if all["mask"].as_str().is_some_and(|m| m.to_lowercase().ends_with(".json")) { read_json(&media_file(&all["mask"])?)? } else { Value::Null };
    let map = all.as_object_mut().ok_or("Settings must be a list of named values")?;
    ["file", "previous", "remove"].iter().for_each(|k| { map.remove(*k); });
    let sum = |f: fn(&Facts) -> usize| facts.iter().map(f).sum::<usize>();
    let share = |v: f64, of: usize| round(v / of.max(1) as f64);
    Ok(json!({
        "preset": "matte-refine", "source": info.file,
        "matte": {"path": output.join("matte.mov"), "kind": "video", "bits": 16, "width": l.w, "height": l.h, "frames": info.written(), "frame_rate": format!("{}/{}", info.rate.0, info.rate.1), "even_frame_times": info.written() == n},
        "side_by_side": pair.then(|| output.join("side-by-side.mp4")), "start": round(info.times[0]), "end": round(info.times[n - 1]), "frames": n,
        "stretches": mask["stretches"], "mask_preset": if mask["mask_preset"].is_string() { &mask["mask_preset"] } else { &mask["preset"] },
        "edge_pixels": sum(|f| f.edge), "edge_not_sure_percent": share(sum(|f| f.guessed) as f64 * 100., sum(|f| f.edge)),
        "edge_change_before": share(before, counted), "edge_change_after": share(after, counted),
        "corrected_times": list(&all, "corrections")?.iter().map(|f| f["time"].clone()).collect::<Vec<_>>(), "unsure": unsure, "mask_too_tight": tight,
        "settings": all, "notes": notes, "original_preserved": info.untouched(), "review_required": true,
    }))
}
