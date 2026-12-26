//! Look at the finished file itself, not at what was meant to be written, and say what a person should check.
use crate::{fill::Facts, hole::{distance, wider, State}, plan::small, plate::{runs, Setup}, round, track::Plane, video::{open, Reader}, Result};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Default, Clone, Copy)]
struct Look {
    /// Largest change where nothing should change, in steps of 8 bits.
    outside: f32,
    /// Change from the picture before, after taking out the camera, in the hole and around it.
    hole: f32,
    around: f32,
    /// Fine detail in the hole and around it.
    fine: f32,
    fine_around: f32,
    /// Fine detail along the edge of the hole, against the same nearby.
    seam: f32,
}

fn fine(p: &Plane, x: usize, y: usize) -> f32 {
    let i = y * p.w + x;
    (4. * p.px[i] - p.px[i - 1] - p.px[i + 1] - p.px[i - p.w] - p.px[i + p.w]).abs() / 4.
}

fn mean(v: &[f32]) -> Option<f32> {
    (v.len() >= 50).then(|| v.iter().sum::<f32>() / v.len() as f32)
}

pub fn check(file: &Path, s: &Setup, facts: &[Facts], lossy: bool) -> Result<Value> {
    let new = open(file, 0., None)?;
    let info = &s.info;
    let (l, n) = (&info.layout, info.times.len());
    let even = |v: usize| if lossy { v / 2 * 2 } else { v };
    if new.times.len() != info.written() || (new.layout.w, new.layout.h) != (even(l.w), even(l.h)) {
        return Err(format!("The new clip did not come out right: it has {} pictures instead of {}", new.times.len(), info.written()));
    }
    let (mut a, mut b) = (Reader::new(info, 0, n)?, Reader::new(&new, 0, new.times.len())?);
    let exact = new.layout.planes == l.planes && new.layout.bits == l.bits && new.layout.sub == l.sub && !lossy;
    let mut looks = vec![Look::default(); n];
    let mut before: Option<Plane> = None;
    for (i, look) in looks.iter_mut().enumerate() {
        let old = a.picture()?.ok_or("The original could not be read again")?;
        let now = b.picture()?.ok_or("The new clip could not be read back")?;
        for _ in 1..info.repeat(i) {
            b.picture()?;
        }
        let hole = &s.survey.holes[i];
        if exact {
            let edge = wider(hole, s.sizes.blend + 2., l.w, l.h);
            for p in 0..l.planes {
                let ((w, h), sub) = (l.size(p), if p == 0 { (1, 1) } else { l.sub });
                for y in 0..h {
                    let at = l.start(p) + y * w;
                    if old[at..at + w] == now[at..at + w] {
                        continue;
                    }
                    for x in 0..w {
                        let d = old[at + x].abs_diff(now[at + x]);
                        if d > 0 && !edge.has(x * sub.0, y * sub.1) && !edge.has(x * sub.0 + sub.0 - 1, y * sub.1 + sub.1 - 1) {
                            look.outside = look.outside.max(d as f32 / l.step());
                        }
                    }
                }
            }
        }
        // The rest is judged at full size, in and around the hole only.
        let plane = small(&now, &new, 1);
        if let Some(inner) = hole.area() {
            let around = inner.grown(s.sizes.ring as usize, plane.w, plane.h);
            let far = distance(hole, around, s.sizes.ring + 2.);
            let (mut inside, mut out, mut fi, mut fo, mut seam, mut calm) = (vec![], vec![], vec![], vec![], vec![], vec![]);
            let map = (i > 0 && s.survey.places[i].shot == s.survey.places[i - 1].shot).then(|| s.survey.near(i, i - 1));
            for y in (around.y0.max(2)..around.y1.min(plane.h - 2)).step_by(2) {
                for x in (around.x0.max(2)..around.x1.min(plane.w - 2)).step_by(2) {
                    let d = far[(y - around.y0) * around.w() + x - around.x0];
                    let (mine, theirs) = (d <= 0., d > s.sizes.blend + 2.);
                    let f = fine(&plane, x, y);
                    if mine { fi.push(f) } else if theirs { fo.push(f) }
                    if (0.1..=s.sizes.blend + 1.).contains(&d) { seam.push(f) } else if theirs && d < s.sizes.ring / 2. { calm.push(f) }
                    if let (Some(m), Some(p)) = (&map, &before) {
                        let (u, v) = m.at(x as f64, y as f64);
                        if u > 1. && v > 1. && u < p.w as f64 - 2. && v < p.h as f64 - 2. {
                            let e = (p.at(u as f32, v as f32) - plane.px[y * plane.w + x]).abs();
                            if mine { inside.push(e) } else if theirs && !s.survey.holes[i - 1].has(u as usize, v as usize) { out.push(e) }
                        }
                    }
                }
            }
            if let (Some(p), Some(q)) = (mean(&inside), mean(&out)) {
                (look.hole, look.around) = (p, q);
            }
            if let (Some(p), Some(q)) = (mean(&fi), mean(&fo)) {
                (look.fine, look.fine_around) = (p, q);
            }
            if let (Some(p), Some(q)) = (mean(&seam), mean(&calm)) {
                look.seam = p / q.max(0.3);
            }
        }
        before = Some(plane);
    }
    let used: Vec<usize> = (0..n).filter(|i| facts[*i].hole > 0).collect();
    let usual = |f: &dyn Fn(usize) -> f32| round((used.iter().map(|i| f(*i)).sum::<f32>() / used.len().max(1) as f32) as f64);
    let outside = looks.iter().map(|l| l.outside).fold(0., f32::max);
    let mut findings = Vec::new();
    let mut find = |what: &str, about: &str, has: &dyn Fn(usize) -> bool| {
        let at = runs(info, |i| has(i).then_some((0, None)));
        if !at.is_empty() {
            findings.push(json!({"what": what, "about": about, "at": at}));
        }
    };
    find("outside changed", "Something outside the hole is not as it was in the original.", &|i| looks[i].outside > 0.);
    find("not removed", "The mask lost the object, so these pictures are unchanged.", &|i| s.survey.states[i] == State::Lost);
    find("not filled", "Part of the hole could not be rebuilt from this shot.", &|i| facts[i].never + facts[i].unfit > 0);
    find("moving background", "Something moves around or behind the object, such as water, leaves or a person. The filled part may not move with it, or may be missing someone who walks by.", &|i| facts[i].moving);
    find("flicker", "The filled part changes more from picture to picture than what is around it.", &|i| looks[i].hole > looks[i].around * 1.6 + 1.);
    find("visible edge", "The edge of the filled part may show.", &|i| looks[i].seam > 1.8);
    find("softer than around it", "The filled part has less fine detail than what is around it. That can be right, for example for a plain wall.", &|i| looks[i].fine > 0. && looks[i].fine < looks[i].fine_around * 0.4);
    find("something left beside the hole", "Right beside the hole the picture does not look like the background. It may be a shadow, a reflection, or a part of the object the mask misses. Widen the mask or raise grow.",
        &|i| facts[i].views > 0 && facts[i].beside > 0.2 && facts[i].beside > facts[i].miss * 2.);
    find("light changes", "The light had to be matched by a lot here. Compare the filled part with what is around it.", &|i| facts[i].gain > 0. && facts[i].gain.ln().abs() > 0.35);
    Ok(json!({
        "passed": Value::Null, "why": "Only a person can say whether the result looks right. This lists what to look at first.",
        "outside_change": if exact { json!(outside) } else { Value::Null },
        "error_around_hole": usual(&|i| facts[i].error), "grain": usual(&|i| facts[i].grain), "color_labels_lost": info.labels_not_in(&new),
        "flicker_in_hole": usual(&|i| looks[i].hole), "flicker_around": usual(&|i| looks[i].around),
        "detail_in_hole": usual(&|i| looks[i].fine), "detail_around": usual(&|i| looks[i].fine_around),
        "edge": usual(&|i| looks[i].seam), "frames_checked": n, "findings": findings,
    }))
}
