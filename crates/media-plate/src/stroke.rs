//! Corrections a person draws on single pictures: how they are kept, and how they move with what is under them.
use crate::{list, media_file, number, only, plan::small, read_json, round, same_file, track::Plane, video::{Info, Layout, Reader}, Result};
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Object,
    Background,
    Soft,
}

#[derive(Clone)]
pub struct Stroke {
    pub mark: Mark,
    /// In pixels.
    points: Vec<(f32, f32)>,
    radius: f32,
}

/// One stroke as it falls on one picture, and how strongly it counts there.
#[derive(Clone)]
pub struct Laid {
    pub stroke: Stroke,
    pub strength: f32,
    /// Counts on this one picture only, so its neighbors must not see it.
    pub alone: bool,
}

pub fn time_of(v: &Value) -> Result<f64> {
    v["time"].as_f64().filter(|t| t.is_finite() && *t >= 0.).ok_or_else(|| "Each correction needs a time in seconds".into())
}

/// Settings from the earlier result, unless they are given again, and its corrections apart.
pub fn with_earlier(source: &Path, config: &Value) -> Result<(Value, Vec<Value>)> {
    let mut all = config.clone();
    if config["previous"].is_null() {
        return Ok((all, vec![]));
    }
    let old = read_json(&media_file(&config["previous"])?)?;
    if old["preset"] != "matte-refine" || !same_file(source, &old["source"]) {
        return Err("The earlier result is for a different file or a different tool".into());
    }
    for (key, value) in old["settings"].as_object().ok_or("The earlier result cannot be read")? {
        if key != "corrections" && all[key].is_null() {
            all[key] = value.clone();
        }
    }
    Ok((all, list(&old["settings"], "corrections")?.to_vec()))
}

/// Earlier corrections stay until something new is said about the same picture.
pub fn join(config: &mut Value, earlier: Vec<Value>, info: &Info) -> Result<()> {
    let mut fixes = list(config, "corrections")?.to_vec();
    let removed: Vec<usize> = list(config, "remove")?.iter().map(|t| info.at(t.as_f64().ok_or("remove must be a list of times")?)).collect::<Result<_>>()?;
    let new: Vec<usize> = fixes.iter().map(|f| info.at(time_of(f)?)).collect::<Result<_>>()?;
    if (1..new.len()).any(|i| new[..i].contains(&new[i])) {
        return Err("Two corrections fall on the same picture. Put their strokes together.".into());
    }
    let old: Vec<usize> = earlier.iter().map(|f| info.at(time_of(f)?)).collect::<Result<_>>()?;
    if let Some(r) = removed.iter().find(|r| !old.contains(r)) {
        return Err(format!("There is no earlier correction at {} seconds to remove", round(info.times[*r])));
    }
    fixes.extend(earlier.into_iter().zip(old).filter(|(_, i)| !new.contains(i) && !removed.contains(i)).map(|f| f.0));
    fixes.sort_by(|a, b| a["time"].as_f64().unwrap_or(0.).total_cmp(&b["time"].as_f64().unwrap_or(0.)));
    config["corrections"] = Value::Array(fixes);
    Ok(())
}

fn strokes(fix: &Value, l: &Layout) -> Result<Vec<Stroke>> {
    let all = list(fix, "strokes")?;
    if all.is_empty() {
        return Err("Each correction needs at least one stroke".into());
    }
    all.iter().map(|s| {
        only(s, &["mark", "points", "width"])?;
        let mark = match s["mark"].as_str() {
            Some("object") => Mark::Object,
            Some("background") => Mark::Background,
            Some("soft") => Mark::Soft,
            _ => return Err("mark must be one of: object, background, soft".to_string()),
        };
        let width = number(s, "width", 0.01, 0.0005, 0.5)?;
        let points: Vec<(f32, f32)> = list(s, "points")?.iter().map(|p| {
            let n = |i: usize| p[i].as_f64().filter(|v| (0. ..=1.).contains(v));
            Some(((n(0)? * l.w as f64 - 0.5) as f32, (n(1)? * l.h as f64 - 0.5) as f32))
        }).collect::<Option<_>>().ok_or("Stroke points are pairs of numbers from 0 to 1, as shares of the picture")?;
        if points.is_empty() {
            return Err("A stroke needs at least one point".into());
        }
        Ok(Stroke { mark, points, radius: (width * l.w as f64 / 2.).max(0.71) as f32 })
    }).collect()
}

/// Where each correction falls on its own picture and on those around it. A stroke moves with what is under it.
pub fn lay(fixes: &[Value], info: &Info) -> Result<Vec<Vec<Laid>>> {
    let l = &info.layout;
    let n = info.times.len();
    let mut out: Vec<Vec<Laid>> = vec![vec![]; n];
    let mut keys = Vec::new();
    for f in fixes {
        only(f, &["time", "strokes", "reach"])?;
        keys.push((info.at(time_of(f)?)?, strokes(f, l)?, number(f, "reach", 0.5, 0., 2.)?));
    }
    let k = l.w.max(l.h).div_ceil(640);
    for (at, strokes, reach) in &keys {
        let far = |j: usize| (info.times[j] - info.times[*at]).abs() < *reach;
        let from = (0..=*at).find(|j| far(*j)).unwrap_or(*at);
        let to = (*at..n).rev().find(|j| far(*j)).unwrap_or(*at) + 1;
        if to - from < 2 {
            out[*at].extend(strokes.iter().map(|s| Laid { stroke: s.clone(), strength: 1., alone: true }));
            continue;
        }
        let mut reader = Reader::new(info, from, to)?;
        let mut planes = Vec::with_capacity(to - from);
        while let Some(f) = reader.picture()? {
            planes.push(small(&f, info, k));
        }
        for s in strokes {
            let mut alone = true;
            for back in [false, true] {
                let (mut shift, mut speed) = ((0f32, 0f32), (0f32, 0f32));
                let steps: Vec<usize> = if back { (from..*at).rev().collect() } else { (*at + 1..to).collect() };
                for j in steps {
                    let before = if back { j + 1 } else { j - 1 };
                    let Some(step) = drift(&planes[before - from], &planes[j - from], s, shift, speed, k as f32) else { break };
                    speed = step;
                    shift = (shift.0 + step.0, shift.1 + step.1);
                    let strength = 1. - ((info.times[j] - info.times[*at]).abs() / reach) as f32;
                    let points = s.points.iter().map(|p| (p.0 + shift.0, p.1 + shift.1)).collect();
                    out[j].push(Laid { stroke: Stroke { points, ..s.clone() }, strength, alone: false });
                    alone = false;
                }
            }
            out[*at].push(Laid { stroke: s.clone(), strength: 1., alone });
        }
    }
    // Where two corrections meet, the nearer one is laid last and wins.
    out.iter_mut().for_each(|l| l.sort_by(|a, b| a.strength.total_cmp(&b.strength)));
    Ok(out)
}

/// How far what lies under a stroke moved from one picture to the next, in full-size pixels. None when it cannot be told.
fn drift(a: &Plane, b: &Plane, s: &Stroke, shift: (f32, f32), guess: (f32, f32), k: f32) -> Option<(f32, f32)> {
    let mut spots: Vec<(f32, f32)> = Vec::new();
    let around = (s.radius / k).clamp(4., 12.);
    for p in s.points.iter().step_by(s.points.len().div_ceil(12)) {
        let (x, y) = ((p.0 + shift.0 + 0.5) / k - 0.5, (p.1 + shift.1 + 0.5) / k - 0.5);
        for v in -3..=3 {
            for u in -3..=3 {
                spots.push((x + u as f32 * around / 3., y + v as f32 * around / 3.));
            }
        }
    }
    spots.retain(|p| p.0 > 1. && p.1 > 1. && p.0 < a.w as f32 - 2. && p.1 < a.h as f32 - 2.);
    if spots.len() < 20 {
        return None;
    }
    let mut d = vec![0f32; spots.len()];
    let mut cost = |dx: f32, dy: f32| {
        d.iter_mut().zip(&spots).for_each(|(d, p)| *d = b.at(p.0 + dx, p.1 + dy) - a.at(p.0, p.1));
        let mean = d.iter().sum::<f32>() / d.len() as f32;
        d.iter().map(|v| (v - mean).abs().min(40.)).sum::<f32>() / d.len() as f32
    };
    let mut best = (f32::MAX, guess.0 / k, guess.1 / k);
    // Fast things first: up to a 25th of the picture's width from one picture to the next.
    let mut seen = Vec::with_capacity(289);
    for (reach, step) in [(8, 3f32), (3, 1.), (2, 0.5), (2, 0.2)] {
        let (cx, cy) = (best.1, best.2);
        for v in -reach..=reach {
            for u in -reach..=reach {
                let (dx, dy) = (cx + u as f32 * step, cy + v as f32 * step);
                // Where nothing tells places apart, it keeps going the way it went.
                let plain = cost(dx, dy);
                if step == 3. {
                    seen.push(plain);
                }
                let c = plain + (dx - guess.0 / k).hypot(dy - guess.1 / k) * 0.05;
                if c < best.0 {
                    best = (c, dx, dy);
                }
            }
        }
    }
    // On a flat area every place fits alike, so nothing says where it went.
    let usual = *seen.select_nth_unstable_by(144, f32::total_cmp).1;
    (best.0 < 14. && usual > cost(best.1, best.2) * 1.3).then_some((best.1 * k, best.2 * k))
}

/// How much of each pixel a stroke covers, called with its place and share.
pub fn brush(s: &Stroke, w: usize, h: usize, mut put: impl FnMut(usize, usize, f32)) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in &s.points {
        (x0, y0, x1, y1) = (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1));
    }
    let r = s.radius + 1.;
    let clip = |v: f32, n: usize| v.clamp(0., n as f32) as usize;
    for y in clip((y0 - r).floor(), h)..clip((y1 + r).ceil() + 1., h) {
        for x in clip((x0 - r).floor(), w)..clip((x1 + r).ceil() + 1., w) {
            let p = (x as f32, y as f32);
            let near = |a: (f32, f32), b: (f32, f32)| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0., 1.);
                (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
            };
            let d = if s.points.len() == 1 { near(s.points[0], s.points[0]) } else { s.points.windows(2).map(|e| near(e[0], e[1])).fold(f32::MAX, f32::min) };
            let share = (s.radius + 0.5 - d).clamp(0., 1.);
            if share > 0. {
                put(x, y, share);
            }
        }
    }
}
