//! Changes between two shots from the same camera position: light, color, things and direction.
//!
//! Two shots are only compared where their backgrounds line up. Another angle of the same room is not a mistake.
use crate::{
    clock, edit::{Edit, Shot}, evidence::{moment, Flag, Moment, Outcome, Sure},
    frame::place, picture::{self, Area, Picture}, script::{find, mark, Script}, text, watch::{Look, Watched}, words,
};
use serde_json::{json, Value};

const TILE: usize = 16;
/// Points that stray less than this stand still. Grain and compression stay below it.
const STILL: u8 = 10;
/// Points at the edge of the picture that are not compared.
const EDGE: usize = 6;
/// Shots back in the same scene that can hold the same setup.
const BACK: usize = 12;

/// How well the still parts of two shots fit on each other.
struct Match {
    shift: (i32, i32),
    /// Still, detailed tiles that agree, out of all that could.
    tiles: Vec<usize>,
    could: usize,
}
impl Match {
    fn share(&self) -> f64 {
        self.tiles.len() as f64 / self.could.max(1) as f64
    }
    fn good(&self) -> bool {
        self.could >= 24 && self.share() >= 0.65
    }
    /// The camera did not move, but much of what it sees did. Two unlike pictures agree on far fewer parts.
    fn partly(&self) -> bool {
        self.could >= 24 && self.tiles.len() >= 16 && self.share() >= 0.35
    }
}

struct Flat<'a> {
    look: &'a Look,
    picture: &'a Picture,
    gray: Vec<f32>,
}

fn flat(look: &Look) -> Option<Flat<'_>> {
    let picture = look.picture.as_ref()?;
    Some(Flat { look, picture, gray: picture.rgb.chunks_exact(3).map(|p| p[0] as f32 * 0.2126 + p[1] as f32 * 0.7152 + p[2] as f32 * 0.0722).collect() })
}

/// Nobody and nothing moves in the shot.
fn quiet(f: &Flat) -> bool {
    f.look.restless.iter().filter(|r| **r > STILL).count() * 500 < f.look.restless.len()
}

/// Agreement of one tile, from -1 to 1. Nothing when a side is plain or moves.
fn tile(a: &Flat, b: &Flat, t: usize, shift: (i32, i32), mirror: bool) -> Option<f64> {
    let (w, h) = (a.picture.w, a.picture.h);
    let cols = w / TILE;
    let (x0, y0) = ((t % cols * TILE) as i32, (t / cols * TILE) as i32);
    let (mut n, mut moving, mut s) = (0., 0, [0f64; 5]);
    for y in (y0..y0 + TILE as i32).step_by(2) {
        for x in (x0..x0 + TILE as i32).step_by(2) {
            let (u, v) = (if mirror { w as i32 - 1 - x } else { x } + shift.0, y + shift.1);
            if u < 0 || v < 0 || u >= w as i32 || v >= h as i32 { return None }
            let (i, j) = (y as usize * w + x as usize, v as usize * w + u as usize);
            moving += (a.look.restless[i] > STILL || b.look.restless[j] > STILL) as usize;
            let (p, q) = (a.gray[i] as f64, b.gray[j] as f64);
            n += 1.;
            s = [s[0] + p, s[1] + q, s[2] + p * p, s[3] + q * q, s[4] + p * q];
        }
    }
    if moving * 10 > n as usize { return None }
    let (va, vb) = (s[2] / n - (s[0] / n).powi(2), s[3] / n - (s[1] / n).powi(2));
    if va < 20. && vb < 20. { return None }
    Some((s[4] / n - s[0] * s[1] / n / n) / (va * vb).max(1e-6).sqrt())
}

fn fit(a: &Flat, b: &Flat, mirror: bool) -> Match {
    let count = (a.picture.w / TILE) * (a.picture.h / TILE);
    let score = |shift| -> f64 { (0..count).filter_map(|t| tile(a, b, t, shift, mirror)).map(|c| c.max(0.).powi(3)).sum() };
    let mut best = ((0, 0), score((0, 0)));
    // A tripod that was bumped, or a small reframe. Coarse steps first.
    for step in [4, 2, 1] {
        let around = best.0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let s = (around.0 + dx * step, around.1 + dy * step);
                let v = score(s);
                if v > best.1 + 0.3 { best = (s, v) }
            }
        }
    }
    let all: Vec<(usize, f64)> = (0..count).filter_map(|t| Some((t, tile(a, b, t, best.0, mirror)?))).collect();
    Match { shift: best.0, could: all.len(), tiles: all.into_iter().filter(|x| x.1 >= 0.8).map(|x| x.0).collect() }
}

fn middle(v: &mut [f64]) -> f64 {
    if v.is_empty() { return 0. }
    let at = v.len() / 2;
    *v.select_nth_unstable_by(at, |a, b| a.total_cmp(b)).1
}

/// Change of light in stops, and how much of the picture agrees on it.
struct Light {
    stops: f64,
    red: f64,
    blue: f64,
    agree: f64,
    tint_agree: f64,
}

fn light(a: &Flat, b: &Flat, m: &Match) -> Option<Light> {
    let w = a.picture.w;
    let cols = w / TILE;
    let linear = |v: u8| (v as f64 / 255.).powf(2.2);
    let mut rows = Vec::new();
    for t in &m.tiles {
        let (x0, y0) = (t % cols * TILE, t / cols * TILE);
        let (mut p, mut q, mut n, mut ends) = ([0f64; 3], [0f64; 3], 0., 0);
        for y in (y0..y0 + TILE).step_by(2) {
            for x in (x0..x0 + TILE).step_by(2) {
                let (i, j) = ((y * w + x) * 3, ((y as i32 + m.shift.1) as usize * w + (x as i32 + m.shift.0) as usize) * 3);
                for k in 0..3 {
                    p[k] += linear(a.picture.rgb[i + k]);
                    q[k] += linear(b.picture.rgb[j + k]);
                }
                ends += (a.picture.rgb[i + 1] > 247 || b.picture.rgb[j + 1] > 247) as usize;
                n += 1.;
            }
        }
        // Too bright holds no ratio, and near black holds only noise.
        if ends * 8 > n as usize { continue }
        let y = |v: &[f64; 3]| 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
        if y(&p) / n < 0.004 || y(&q) / n < 0.004 { continue }
        let log = |x: f64| x.max(1e-5).log2();
        let tint = |k: usize| log(q[k] / n) - log(q[1] / n) - log(p[k] / n) + log(p[1] / n);
        rows.push([log(y(&q) / n) - log(y(&p) / n), tint(0), tint(2)]);
    }
    if rows.len() < 16 { return None }
    let mid = |k: usize| middle(&mut rows.iter().map(|r| r[k]).collect::<Vec<_>>());
    let (stops, red, blue) = (mid(0), mid(1), mid(2));
    let agree = |k: usize, v: f64, by: f64| rows.iter().filter(|r| (r[k] - v).abs() <= by).count() as f64 / rows.len() as f64;
    Some(Light { stops, red, blue, agree: agree(0, stops, 0.15 + stops.abs() * 0.2), tint_agree: agree(1, red, 0.12 + red.abs() * 0.3).min(agree(2, blue, 0.12 + blue.abs() * 0.3)) })
}

/// Both pictures cut to the part they share.
fn overlap(a: &Picture, b: &Picture, shift: (i32, i32)) -> (Picture, Picture, (usize, usize)) {
    let (l, t) = ((-shift.0).max(0) as usize, (-shift.1).max(0) as usize);
    let (w, h) = (a.w - shift.0.unsigned_abs() as usize, a.h - shift.1.unsigned_abs() as usize);
    let cut = |p: &Picture, x: usize, y: usize| Picture { w, h, rgb: (0..h).flat_map(|j| p.rgb[((y + j) * p.w + x) * 3..][..w * 3].iter().copied()).collect() };
    (cut(a, l, t), cut(b, (l as i32 + shift.0) as usize, (t as i32 + shift.1) as usize), (l, t))
}

struct Thing {
    area: Area,
    by: f64,
    share: f64,
}

/// Places that changed although nothing moves there in either shot.
fn things(a: &Flat, b: &Flat, m: &Match, covered: &[Area]) -> (Vec<Thing>, usize) {
    let (p, q, (l, t)) = overlap(a.picture, b.picture, m.shift);
    let (w, h) = (p.w, p.h);
    let restless: Vec<bool> = (0..w * h).map(|i| {
        let (x, y) = (i % w + l, i / w + t);
        let other = (y as i32 + m.shift.1) as usize * a.picture.w + (x as i32 + m.shift.0) as usize;
        a.look.restless[y * a.picture.w + x] > STILL || b.look.restless[other] > STILL
    }).collect();
    let moving = |x0: usize, y0: usize, x1: usize, y1: usize| (y0..y1).map(|y| restless[y * w + x0..y * w + x1].iter().filter(|r| **r).count()).sum::<usize>();
    // Points at the edge of a moving thing are left out, or a person would join everything near them.
    // So is the edge of the frame, where a small camera shift shows more of something.
    let inner = |i: usize| (EDGE..w - EDGE).contains(&(i % w)) && (EDGE..h - EDGE).contains(&(i / w));
    let counts = |i: usize| {
        let (x, y) = (i % w, i / w);
        inner(i) && moving(x - 2, y - 2, x + 3, y + 3) < 3
    };
    let regions = picture::compare_where(&p, &q, picture::Of::TwoTakes, &counts).regions;
    let points = |r: &picture::Region| {
        let at = |v: f64, n: usize| (v * n as f64).round() as usize;
        let (x0, y0) = (at(r.area[0], w), at(r.area[1], h));
        (x0, y0, x0 + at(r.area[2], w), y0 + at(r.area[3], h))
    };
    // The middle of a plain coat looks still, but its outline moves. A prop has a still outline.
    let moves: Vec<bool> = regions.iter().map(|r| {
        let (x0, y0, x1, y1) = points(r);
        let (l, t, r1, b1) = (x0.saturating_sub(8), y0.saturating_sub(8), (x1 + 8).min(w), (y1 + 8).min(h));
        let (il, it, ir, ib) = (x0 + 4, y0 + 4, x1.max(9) - 4, y1.max(9) - 4);
        let hole = ir > il && ib > it;
        let all = moving(l, t, r1, b1);
        let band = (r1 - l) * (b1 - t) - if hole { (ir - il) * (ib - it) } else { 0 };
        let busy = all - if hole { moving(il, it, ir, ib) } else { 0 };
        busy * 100 > band * 7 || all * 100 > (r1 - l) * (b1 - t) * 4
    }).collect();
    // Without any movement there is no person to mistake for a thing.
    let empty = quiet(a) && quiet(b);
    let tall = |a: &Area, b: &Area| (a[1] + a[3]).max(b[1] + b[3]) - a[1].min(b[1]);
    let (mut out, mut held) = (Vec::new(), 0);
    for (n, r) in regions.iter().enumerate() {
        let (x0, y0, x1, y1) = points(r);
        let side = |v: usize, n: usize| v as f64 / n as f64;
        let area = [side(x0 + l, a.picture.w), side(y0 + t, a.picture.h), side(x1 - x0, a.picture.w), side(y1 - y0, a.picture.h)];
        if covered.iter().any(|c| c[0] < area[0] + area[2] && area[0] < c[0] + c[2] && c[1] < area[1] + area[3] && area[1] < c[1] + c[3]) { continue }
        if r.share < 0.0006 || r.by < 28. { continue }
        // Something this large is more often a person in another pose than a prop.
        let large = !empty && (area[2] * area[3] > 0.12 || r.share > 0.2);
        // So is a still change with another above or below it: a head and a coat, from someone who hardly moves.
        let stacked = !empty && regions.iter().enumerate().any(|(k, o)| k != n && !moves[k] && o.share >= 0.0006 && o.area[0] < r.area[0] + r.area[2] + 0.02 && r.area[0] < o.area[0] + o.area[2] + 0.02 && tall(&r.area, &o.area) > 0.4);
        if large || stacked || moves[n] { held += 1; continue }
        out.push(Thing { area, by: r.by, share: r.share });
    }
    (out, held)
}

fn read_there(screen: &Value, s: &Shot, area: &Area) -> Option<String> {
    let rows = screen["text"].as_array()?;
    let mut hit: Vec<&Value> = rows.iter().filter(|r| {
        let v = |k: &str| r[k].as_f64();
        let b = |i: usize| r["box"][i].as_f64().unwrap_or(-9.);
        v("start").zip(v("end")).is_some_and(|(a, z)| a < s.to && z >= s.from) && v("confidence").unwrap_or(0.) >= 0.8
            && b(0) < area[0] + area[2] + 0.02 && area[0] < b(0) + b(2) + 0.02 && b(1) < area[1] + area[3] + 0.02 && area[1] < b(1) + b(3) + 0.02
    }).collect();
    hit.sort_by(|a, b| a["box"][1].as_f64().unwrap_or(0.).total_cmp(&b["box"][1].as_f64().unwrap_or(0.)));
    Some(hit.iter().map(|r| text(r, "text")).collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty())
}

fn both(a: &Shot, b: &Shot, area: Option<Area>, shift: Option<(f64, f64)>) -> Vec<Moment> {
    let other = area.map(|r| shift.map_or(r, |s| [(r[0] + s.0).max(0.), (r[1] + s.1).max(0.), r[2], r[3]]));
    let calm = |s: &Shot| (s.calm.0 + s.calm.1) / 2.;
    vec![Moment { at: calm(a), shows: format!("Shot at {}", clock(a.from)), area }, Moment { at: calm(b), shows: format!("Shot at {}, same camera position", clock(b.from)), area: other }]
}

pub fn check(edit: &Edit, watched: &Watched, script: Option<&Script>, screen: &Value, flags: &mut Vec<Flag>) -> Outcome {
    let scene = |s: &Shot| if s.label.scene.is_empty() { None } else { Some(script.and_then(|x| find(&x.scenes, &s.label.scene)).map_or_else(|| mark(&s.label.scene), |i| format!("#{i}"))) };
    let flats: Vec<Option<Flat>> = watched.looks.iter().map(flat).collect();
    let (mut pairs, mut restless, mut handheld, mut hidden, mut part) = (0, 0, 0, 0, 0);
    let mut found: Vec<(f64, Flag)> = Vec::new();
    for (i, s) in edit.shots.iter().enumerate() {
        let Some(me) = &flats[i] else { continue };
        if me.look.restless.iter().filter(|r| **r > STILL).count() * 2 > me.look.restless.len() { handheld += 1; continue }
        let mine = scene(s);
        // The nearest earlier shot from the same place, so one change is told once.
        let mut seen = 0;
        let mut hit = None;
        let mut flipped = None;
        let mut partly = None;
        for k in (0..i).rev() {
            let o = &edit.shots[k];
            let near = match (&mine, scene(o)) {
                (Some(a), Some(b)) => *a == b,
                // Without scene names only the same file, or a cut there and back, is close enough.
                _ => (s.source.is_some() && s.source == o.source) || i - k <= 4,
            };
            if !near || s.still != o.still { continue }
            seen += 1;
            if seen > BACK { break }
            let Some(other) = &flats[k] else { continue };
            let m = fit(other, me, false);
            if m.good() { hit = Some((k, m)); break }
            if partly.is_none() && mine.is_some() && m.partly() { partly = Some((k, m)) ; continue }
            if flipped.is_none() && mine.is_some() {
                let turned = fit(other, me, true);
                if turned.good() && turned.share() > 0.8 && m.share() < 0.4 { flipped = Some((k, turned.share())) }
            }
        }
        if let (None, Some((k, share))) = (&hit, flipped) {
            pairs += 1;
            found.push((s.from, Flag { check: "continuity", sure: Sure::Medium, message: format!("The shot at {} is a mirror image of the one at {}, so everyone in it faces the other way.", clock(s.from), clock(edit.shots[k].from)),
                because: format!("{:.0} of 100 still parts agree once the picture is flipped, and few agree without it.", share * 100.), moments: both(&edit.shots[k], s, None, None), script: json!(null), measured: json!({"kind": "mirrored", "agreement": crate::round(share)}) }));
        }
        if let (None, None, Some((k, m))) = (&hit, &flipped, &partly) {
            let other = flats[*k].as_ref().unwrap();
            if quiet(other) && quiet(me) {
                pairs += 1;
                let o = &edit.shots[*k];
                let area = things(other, me, m, &[]).0.into_iter().max_by(|a, b| a.share.total_cmp(&b.share)).map(|t| t.area);
                let shift = (m.shift.0 as f64 / watched.w as f64, m.shift.1 as f64 / watched.h as f64);
                found.push((s.from, Flag { check: "continuity", sure: Sure::Low, message: format!("A large part of the picture is different at {} than at {}.", clock(s.from), clock(o.from)),
                    because: format!("{:.0} of 100 still parts of the background line up exactly, so the camera stood in the same place. Nothing moves in either shot. Something large may have been moved, or the set was changed on purpose.", m.share() * 100.),
                    moments: both(o, s, area, Some(shift)), script: json!(null), measured: json!({"kind": "object", "agreement": crate::round(m.share())}) }));
            } else { part += 1 }
        }
        let Some((k, m)) = hit else { continue };
        pairs += 1;
        let (o, other) = (&edit.shots[k], flats[k].as_ref().unwrap());
        // Two pieces of one continuous take cannot disagree about a prop, only about the settings in the edit.
        let treated = s.changed_look != o.changed_look;
        if let Some(l) = light(other, me, &m) {
            let bright = l.stops.abs() >= 0.3 && l.agree >= 0.7;
            let tint = l.red.abs().max(l.blue.abs()) >= 0.16 && l.tint_agree >= 0.7;
            if bright || tint {
                let mut say = Vec::new();
                if bright { say.push(format!("{:.1} stops {}", l.stops.abs(), if l.stops > 0. { "brighter" } else { "darker" })) }
                if tint { say.push(if l.red - l.blue > 0.1 { "warmer" } else if l.blue - l.red > 0.1 { "cooler" } else if l.red + l.blue < 0. { "greener" } else { "more pink" }.into()) }
                let strong = (bright && l.stops.abs() >= 0.5 && l.agree >= 0.85) || (tint && l.red.abs().max(l.blue.abs()) >= 0.3 && l.tint_agree >= 0.85);
                found.push((s.from, Flag { check: "continuity", sure: if strong { Sure::High } else { Sure::Medium },
                    message: format!("The picture is {} at {} than at {}, from the same camera position.", say.join(" and "), clock(s.from), clock(o.from)),
                    because: format!("Measured on {} still parts of the background that both shots share. {}", m.tiles.len(), if treated { "The two clips have different color or picture settings in the edit." } else { "Both clips have the same settings, so the footage itself differs. The light may have changed on set, or in the story." }),
                    moments: both(o, s, None, None), script: json!(null), measured: json!({"kind": if bright { "exposure" } else { "color" }, "stops": crate::round(l.stops), "red": crate::round(l.red), "blue": crate::round(l.blue), "agreement": crate::round(if bright { l.agree } else { l.tint_agree })}) }));
            }
        }
        // A layer that stays over both shots looks the same in both, so it hides no change.
        let covered: Option<Vec<Area>> = o.covered.as_ref().zip(s.covered.as_ref()).map(|(a, b)| {
            let stays = |x: &(String, Area)| !x.0.is_empty() && a.contains(x) && b.contains(x);
            a.iter().chain(b).filter(|x| !stays(x)).map(|x| x.1).collect()
        });
        let Some(covered) = covered.filter(|c| c.iter().all(|a| a[2] * a[3] < 0.6)) else { hidden += 1; continue };
        let (all, moved) = things(other, me, &m, &covered);
        restless += moved;
        // Many small changes at once mean that the set or the light changed, not one prop.
        let many = all.len() > 5;
        for t in all.into_iter().take(if many { 1 } else { 5 }) {
            let shift = (m.shift.0 as f64 / watched.w as f64, m.shift.1 as f64 / watched.h as f64);
            let (was, now) = (read_there(screen, o, &t.area), read_there(screen, s, &t.area));
            let reads = was.as_ref().zip(now.as_ref()).filter(|(a, b)| {
                let (a, b) = (words::split(a).join(" "), words::split(b).join(" "));
                // The reader can slip on a letter. More than that is another text.
                words::steps(&a, &b) > (a.chars().count().max(b.chars().count()) / 4).max(1)
            }).map(|(a, b)| (a.clone(), b.clone()));
            let long = [o, s].iter().all(|x| x.calm.1 - x.calm.0 >= 1.);
            // Without a reading, the edge of a person who hardly moves looks just like a prop that changed.
            let big = t.share > 0.12;
            let sure = if many || big || (moved > 0 && reads.is_none()) { Sure::Low } else if reads.is_some() && t.by >= 45. && long && m.share() >= 0.85 { Sure::High } else { Sure::Medium };
            let message = match &reads {
                Some((a, b)) => format!("The text in the {} of the picture reads \u{201c}{b}\u{201d} at {} but \u{201c}{a}\u{201d} at {}.", place(&t.area), clock(s.from), clock(o.from)),
                None if many => format!("Several things differ between the shots at {} and {}, from the same camera position.", clock(o.from), clock(s.from)),
                None => format!("Something in the {} of the picture is different at {} than at {}, from the same camera position.", place(&t.area), clock(s.from), clock(o.from)),
            };
            found.push((s.from, Flag { check: "continuity", sure, message,
                because: format!("{:.0} of 100 still parts of the background agree, and nothing moves in this place during either shot. This check sees that it changed, not what it is. {}", m.share() * 100., if moved > 0 && reads.is_none() { "Other places changed in the way a person does, so this may be the edge of someone who hardly moves." } else { "The story may explain it." }),
                moments: both(o, s, Some(t.area), Some(shift)), script: json!(null),
                measured: json!({"kind": if reads.is_some() { "text" } else { "object" }, "difference": crate::round(t.by), "share": (t.share * 1e4).round() / 1e4, "read": reads}) }));
        }
    }
    let ways = direction(edit, watched, &scene, &mut found);
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    flags.extend(found.into_iter().map(|f| f.1));
    let why = |n: usize| format!("{} not compared for objects, because a layer on top covers the picture or moves.", if n == 1 { "1 pair of shots was".into() } else { format!("{n} pairs of shots were") });
    if (pairs + ways == 0 || pairs + ways == hidden) && flags.iter().all(|f| f.check != "continuity") {
        return Outcome::Not(if hidden > 0 { why(hidden) } else if edit.shots.len() < 2 { "The edit has only one shot.".into() } else if part > 0 { "Shots share only part of a background while something moves in them, so nothing could be compared.".into() } else { "No two shots share a camera position with a steady background, so nothing could be compared.".into() });
    }
    let mut notes = Vec::new();
    if handheld > 0 { notes.push(format!("{} not compared because the camera moves.", if handheld == 1 { "1 shot was".into() } else { format!("{handheld} shots were") })) }
    if hidden > 0 { notes.push(why(hidden)) }
    if part > 0 { notes.push(format!("{} only part of a background, so {} not compared.", if part == 1 { "1 pair of shots shares".into() } else { format!("{part} pairs of shots share") }, if part == 1 { "it was" } else { "they were" })) }
    if restless > 0 { notes.push(format!("{} left out because something moves there or because they may be a person who stands differently.", if restless == 1 { "1 changed place was".into() } else { format!("{restless} changed places were") })) }
    Outcome::Checked { count: pairs + ways - hidden, note: Some(notes.join(" ")).filter(|s| !s.is_empty()) }
}

/// Which way the moving part of a shot travels, when it is clear.
fn travel(look: &Look, from: f64, to: f64) -> Option<f32> {
    let steps: Vec<_> = look.steps.iter().filter(|s| s.at >= from && s.at <= to && s.share >= 0.012).collect();
    if steps.len() < 5 { return None }
    let way: f32 = steps.iter().map(|s| s.across * s.share).sum::<f32>().signum();
    let agree = steps.iter().filter(|s| s.across.signum() == way).count();
    let speed = steps.iter().map(|s| s.across.abs()).sum::<f32>() / steps.len() as f32;
    (agree * 100 >= steps.len() * 90 && speed * steps.len() as f32 / 8. >= 0.12).then_some(way * speed)
}

/// The same moving thing goes one way, and the other way right after the cut.
fn direction(edit: &Edit, watched: &Watched, scene: &dyn Fn(&Shot) -> Option<String>, found: &mut Vec<(f64, Flag)>) -> usize {
    let mut pairs = 0;
    for i in 1..edit.shots.len() {
        let (a, b) = (&edit.shots[i - 1], &edit.shots[i]);
        let same = scene(a).zip(scene(b)).is_some_and(|(x, y)| x == y);
        if !same || (b.from - a.to).abs() > 1. / edit.fps || a.reverse != b.reverse { continue }
        let (x, y) = (&watched.looks[i - 1], &watched.looks[i]);
        // The whole of both shots, so a turn inside one of them is not a jump.
        let (Some(p), Some(q)) = (travel(x, a.from, a.to), travel(y, b.from, b.to)) else { continue };
        pairs += 1;
        let total = |c: &[f32]| c.iter().sum::<f32>().max(1.);
        let alike: f32 = x.colors.iter().zip(&y.colors).map(|(u, v)| (u / total(&x.colors)).min(v / total(&y.colors))).sum();
        if p.signum() == q.signum() || alike < 0.7 { continue }
        let way = |v: f32| if v > 0. { "left to right" } else { "right to left" };
        found.push((b.from, Flag { check: "continuity", sure: Sure::Low, message: format!("Movement goes {} before the cut at {} and {} after it.", way(p), clock(b.from), way(q)),
            because: format!("The moving parts have similar colors in both shots ({:.0} of 100), so they may be the same person or thing. A camera on the other side of the action, or two people, gives the same picture.", alike * 100.),
            moments: vec![moment(a.to - 0.5f64.min((a.to - a.from) / 2.), format!("Moving {}", way(p))), moment(b.from + 0.5f64.min((b.to - b.from) / 2.), format!("Moving {}", way(q)))],
            script: json!(null), measured: json!({"kind": "direction", "before": p, "after": q, "colors_alike": alike}) }));
    }
    pairs
}
