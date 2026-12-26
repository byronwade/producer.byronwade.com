//! Find the moments a moving point lands: it is falling, and then all at once it is not.
use crate::{
    dsp::{median, quantile},
    Result,
};
use serde_json::Value;

#[derive(Clone, Copy)]
pub struct Point {
    pub time: f64,
    pub x: f64,
    pub y: f64,
}

pub struct Contact {
    pub time: f64,
    pub x: f64,
    /// Landing speed against the fastest landing in the track.
    pub strength: f64,
    pub confidence: f64,
}

/// Points as objects, or rows as saved by the subject tracker. Rows without a position break the track.
pub fn read(track: &Value) -> Result<Vec<Option<Point>>> {
    let bad = || "This motion track cannot be read. Each point needs a time, x and y.".to_string();
    let rows = track["points"].as_array().or(track["frames"].as_array()).or(track.as_array()).ok_or_else(bad)?;
    let names: Vec<&str> = track["fields"].as_array().map_or(vec!["time", "x", "y", "width", "height"], |f| f.iter().filter_map(Value::as_str).collect());
    let up = match &track["y_up"] {
        Value::Null => false,
        v => v.as_bool().ok_or("y_up must be true or false")?,
    };
    let mut last = f64::MIN;
    let mut out: Vec<Option<Point>> = Vec::with_capacity(rows.len());
    for r in rows {
        let get = |name: &str| if r.is_array() { names.iter().position(|n| *n == name).and_then(|i| r[i].as_f64()) } else { r[name].as_f64() };
        let time = get("time").ok_or_else(bad)?;
        if last >= time {
            return Err("The points in this motion track are not in time order".into());
        }
        out.push(match (get("x"), get("y")) {
            // For a box, the part that lands is the middle of its lower edge.
            (Some(x), Some(y)) => {
                last = time;
                Some(Point { time, x: x + get("width").unwrap_or(0.) / 2., y: if up { -y } else { y + get("height").unwrap_or(0.) } })
            }
            (None, None) => None,
            _ => return Err(bad()),
        });
    }
    Ok(out)
}

const GAP: f64 = 0.15;

/// A picture shown again for longer than this is a point at rest, not footage slowed to fit the timeline.
const HOLD: f64 = 0.07;

/// Leave out pictures that only repeat the one before, or a moving point seems to stop and start.
fn moving(run: &[Point], range: f64, held: &mut usize) -> Vec<Point> {
    let steps: Vec<f64> = run.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).collect();
    // The biggest steps just before and just after, so a repeat can be told even when tracking gives it a slightly new place.
    let near = |i: usize| {
        let close = |j: &usize| (run[*j].time - run[i].time).abs() < HOLD;
        let top = |s: f64, j: usize| s.max(steps[j]);
        ((0..i).rev().take_while(close).fold(0., top), (i + 1..steps.len()).take_while(close).fold(0., top))
    };
    let still = |s: f64, top: f64| top > range * 0.02 && s < top * 0.12;
    let around: Vec<(f64, f64)> = (0..steps.len()).map(near).collect();
    // Any moving point is slow now and then. Repeated pictures make it slow again and again, with movement on both sides.
    let lively = around.iter().filter(|(a, b)| a.min(*b) > range * 0.02).count();
    let stepped = steps.iter().zip(&around).filter(|(s, (a, b))| still(**s, a.min(*b))).count() * 8 > lively;
    let same = |i: usize| steps[i] == 0. || stepped && still(steps[i], around[i].0.max(around[i].1));
    let starts: Vec<usize> = (0..run.len()).filter(|i| *i == 0 || !same(i - 1)).chain([run.len()]).collect();
    let mut out = Vec::with_capacity(run.len());
    for (n, w) in starts.windows(2).enumerate() {
        let group = &run[w[0]..w[1]];
        let short = group.len() > 1 && group[group.len() - 1].time - group[0].time < HOLD && n > 0 && n + 2 < starts.len();
        *held += short as usize;
        out.extend(if short { &group[..1] } else { group });
    }
    out
}

/// Film at one rate shown at another has each picture up to a frame late. Evening out the times undoes that.
fn evened(run: &[Point]) -> Vec<Point> {
    (0..run.len())
        .map(|i| {
            let reach = 5.min(i).min(run.len() - 1 - i);
            let part = &run[i - reach..=i + reach];
            Point { time: part.iter().map(|p| p.time - run[i].time).sum::<f64>() / part.len() as f64 + run[i].time, ..run[i] }
        })
        .collect()
}

/// How far the heights jump about, in the sense of tracking jitter. Smooth motion adds nothing, however uneven the frames.
fn jumps(run: &[Point]) -> Vec<f64> {
    let rough = |w: &[Point]| {
        let weight = |i: usize| (0..5).filter(|j| *j != i).map(|j| 0.03 / (w[i].time - w[j].time)).product::<f64>();
        let (sum, size) = (0..5).fold((0., 0.), |(s, z), i| (s + weight(i) * w[i].y, z + weight(i).powi(2)));
        sum.abs() * (70. / size).sqrt()
    };
    run.windows(5).map(rough).collect()
}

/// The landings, and whether the footage repeats pictures.
pub fn find(points: &[Option<Point>]) -> (Vec<Contact>, bool) {
    let mut runs: Vec<Vec<Point>> = vec![vec![]];
    for p in points {
        match p {
            Some(p) if runs.last().unwrap().last().is_none_or(|l| p.time - l.time <= GAP) => runs.last_mut().unwrap().push(*p),
            Some(p) => runs.push(vec![*p]),
            None => runs.push(vec![]),
        }
    }
    runs.retain(|r| r.len() >= 6);
    let mut heights: Vec<f64> = runs.iter().flatten().map(|p| p.y).collect();
    if heights.is_empty() {
        return (vec![], false);
    }
    let high = quantile(&mut heights, 0.98);
    let range = high - quantile(&mut heights, 0.02);
    let mut held = 0;
    for run in &mut runs {
        let before = held;
        *run = moving(run, range, &mut held);
        let even = evened(run);
        if held > before && median(jumps(&even)) < median(jumps(run)) {
            *run = even;
        }
    }
    runs.retain(|r| r.len() >= 6);
    let held = held * 20 > runs.iter().map(Vec::len).sum::<usize>();
    let jitter = median(runs.iter().flat_map(|r| jumps(r)).collect()) / 5.6;
    let mut found: Vec<(f64, Contact)> = Vec::new();
    for run in &runs {
        let mut here: Vec<(f64, Contact)> = Vec::new();
        for i in 2..run.len() - 2 {
            let Some((fall, contact)) = landing(run, i, range, jitter) else { continue };
            match here.last_mut() {
                Some(last) if contact.time - last.1.time < 0.13 => {
                    if fall > last.0 {
                        *last = (fall, contact);
                    }
                }
                _ => here.push((fall, contact)),
            }
        }
        found.extend(here);
    }
    let fastest = found.iter().map(|f| f.0).fold(0., f64::max);
    found.retain(|f| f.0 > fastest * 0.08);
    (found.into_iter().map(|(fall, c)| Contact { strength: fall / fastest, ..c }).collect(), held)
}

/// Whether the point lands between `i` and the next sample, and how fast it was falling.
fn landing(run: &[Point], i: usize, range: f64, jitter: f64) -> Option<(f64, Contact)> {
    // Look over about 35 ms so that fast footage is not judged on single-frame jitter.
    let step = 1.max((0.034 / (run[i].time - run[i - 1].time)).round() as usize);
    let (start, b) = (i.checked_sub(step)?, i + 1);
    let end = run.get(b + step)?;
    let speed = |p: &Point, q: &Point| (q.y - p.y) / (q.time - p.time);
    let (late, after) = (speed(&run[start], &run[i]), speed(&run[b], end));
    let span = run[i].time - run[start].time;
    if late <= 0. || late * span < range * 0.008 || late * span < jitter * 5. || after > late * 0.2 {
        return None;
    }
    // A hand that swings smoothly slows down before it turns. Something that lands is still close to its fastest.
    let fastest = (step..start + 1)
        .rev()
        .map(|k| (run[i].time - run[k].time, speed(&run[k - step], &run[k])))
        .take_while(|(ago, v)| *ago < 0.25 && *v > 0.)
        .fold(late, |top, (_, v)| top.max(v));
    let held = late / fastest;
    // The change at a landing is far bigger than the change just before or just after it. On a smooth curve they are alike.
    let bend = late - after;
    let slowing = start.checked_sub(step).map_or(0., |k| speed(&run[k], &run[start]) - late).max(0.);
    let next = run.get(b + step * 2).map(|p| (speed(end, p) - after).abs());
    if held < if next.is_some() { 0.6 } else { 0.9 } || bend < 2.8 * slowing.max(next.unwrap_or(0.)) {
        return None;
    }
    // Where the line down meets the line after.
    let gap = run[b].time - run[i].time;
    let t = ((run[b].y - after * gap - run[i].y) / bend).clamp(0., gap);
    // The meeting point has to lie between these two samples, give or take the jitter.
    let raw = (run[b].y - after * gap - run[i].y) / bend;
    let slack = gap * 0.35 + 2. * jitter / bend;
    if raw < -slack || raw > gap + slack {
        return None;
    }
    let sharp = ((held - 0.5) / 0.35).clamp(0., 1.);
    let clear = (late * span / (jitter * 15. + 1e-12)).min(1.);
    let share = t / gap;
    Some((late, Contact { time: run[i].time + t, x: run[i].x + (run[b].x - run[i].x) * share, strength: 0., confidence: (0.4 + 0.6 * sharp) * (0.5 + 0.5 * clear) }))
}
