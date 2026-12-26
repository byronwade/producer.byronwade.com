//! Move proposed cuts onto the beat without touching dialogue. All cuts are placed together,
//! so they stay in order, never land on one another and never leave a shot too short.
use crate::{flag, grid, media_file, number, ranges, round, Result};
use serde_json::{json, Value};
use std::path::Path;

/// Cuts at the same moment on several tracks are one edit and move as one.
struct Edit {
    time: f64,
    held: bool,
    members: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Place {
    time: f64,
    cost: f64,
    mark: Option<usize>,
}

fn time_of(cut: &Value) -> Option<f64> {
    if cut.is_object() { cut["time"].as_f64() } else { cut.as_f64() }
}

/// Whether a person asked for this cut to stay where it is.
fn held(cut: &Value, number: usize) -> Result<bool> {
    let say = |e: String| format!("Cut {number}: {e}");
    Ok(flag(cut, "locked", false).map_err(say)? || !flag(cut, "approved", true).map_err(say)?)
}

fn set_time(cut: &mut Value, time: Value) {
    if cut.is_object() { cut["time"] = time } else { *cut = time }
}

fn cuts_of(v: &Value) -> Result<&Vec<Value>> {
    let list = v.as_array().ok_or("cuts must be a list of times")?;
    match list.iter().position(|c| time_of(c).is_none_or(|t| t < 0.)) {
        Some(i) => Err(format!("Cut {} has no time in seconds", i + 1)),
        None => Ok(list),
    }
}

/// Frames a second, as a number or as text such as "30000/1001".
fn frame_rate(v: &Value) -> Result<Option<f64>> {
    let fps = match v {
        Value::Null => return Ok(None),
        Value::String(s) => match s.split_once('/') {
            Some((a, b)) => a.trim().parse::<f64>().ok().zip(b.trim().parse::<f64>().ok()).map(|(a, b)| a / b),
            None => s.trim().parse().ok(),
        },
        v => v.as_f64(),
    };
    fps.filter(|f| (1. ..=1000.).contains(f)).map(Some).ok_or_else(|| "fps must be a frame rate such as 30 or 30000/1001".into())
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let cuts = cuts_of(&config["cuts"])?;
    let limit = number(config, "limit_ms", 200., 0., 5000.)? / 1000.;
    let margin = number(config, "dialogue_margin_ms", 50., 0., 2000.)? / 1000.;
    let shortest = number(config, "shortest_shot", 0.3, 0., 60.)?;
    let music_start = number(config, "music_start", 0., 0., 1e6)?;
    let shift = music_start - number(config, "music_from", 0., 0., 1e6)?;
    let fps = frame_rate(&config["fps"])?;
    let speech = ranges(config, "protected")?;
    let to = config["snap_to"].as_str().unwrap_or("beats");
    if !matches!(to, "beats" | "downbeats" | "half-beats") || !(config["snap_to"].is_null() || config["snap_to"].is_string()) {
        return Err("snap_to must be beats, downbeats or half-beats".into());
    }
    let prefer = if flag(config, "prefer_downbeats", true)? { 0.35 } else { 0. };
    let grid = grid::from(config)?;

    let mut down = vec![false; grid.beats.len()];
    grid.downs.iter().for_each(|d| down[*d] = true);
    let mut marks: Vec<(f64, bool)> = Vec::new();
    for (k, t) in grid.beats.iter().enumerate() {
        if to != "downbeats" || down[k] {
            // Counted bar starts are a guess and get no preference.
            marks.push((t + shift, down[k] && !grid.guessed));
        }
        if let (true, Some(next)) = (to == "half-beats", grid.beats.get(k + 1)) {
            marks.push(((t + next) / 2. + shift, false));
        }
    }
    // Beats in a skipped opening are never heard.
    marks.retain(|m| m.0 >= music_start - 1e-9);

    let mut order: Vec<usize> = (0..cuts.len()).collect();
    let when: Vec<f64> = cuts.iter().map(|c| time_of(c).unwrap()).collect();
    order.sort_by(|a, b| when[*a].total_cmp(&when[*b]));
    let mut edits: Vec<Edit> = Vec::new();
    for i in order {
        let held = held(&cuts[i], i + 1)?;
        match edits.last_mut().filter(|e| when[i] - e.time < 1e-6) {
            Some(e) => {
                e.held |= held;
                e.members.push(i);
            }
            None => edits.push(Edit { time: when[i], held, members: vec![i] }),
        }
    }

    let inside = |t: f64, m: f64| speech.get(speech.partition_point(|r| r.1 + m <= t)).is_some_and(|r| r.0 - m < t);
    // Neither landing in dialogue nor jumping over a line: that would put words on the wrong shot.
    let clear = |from: f64, to: f64| {
        let (a, b) = (from.min(to), from.max(to));
        !inside(to, margin) && !speech.get(speech.partition_point(|r| r.1 <= a)).is_some_and(|r| r.0 < b)
    };
    let near = |t: f64| marks.partition_point(|m| m.0 < t - limit - 1e-9)..marks.partition_point(|m| m.0 <= t + limit + 1e-9);

    let mut reasons = Vec::with_capacity(edits.len());
    let places: Vec<Vec<Place>> = edits.iter().map(|e| {
        let mut out = vec![Place { time: e.time, cost: 2., mark: None }];
        let close = near(e.time);
        let reason = if e.held {
            "locked"
        } else if inside(e.time, 0.) {
            "already inside dialogue"
        } else if close.is_empty() {
            "no beat within the limit"
        } else {
            for m in close {
                let (t, down) = marks[m];
                let spots = match fps {
                    Some(f) => {
                        let (a, b) = ((t * f).floor() / f, (t * f).ceil() / f);
                        if t - a <= b - t { [a, b] } else { [b, a] }
                    }
                    None => [t, t],
                };
                let spot = spots.into_iter().find(|s| *s >= 0. && (s - e.time).abs() <= limit + 1e-9 && clear(e.time, *s));
                if let Some(s) = spot {
                    let cost = (s - e.time).abs() / limit.max(1e-6) - if down { prefer } else { 0. };
                    out.push(Place { time: s, cost, mark: Some(m) });
                }
            }
            if out.len() == 1 { "dialogue is in the way" } else { "too close to the next cut" }
        };
        reasons.push(reason);
        out
    }).collect();

    // Even when any length is allowed, two edits never close up on one moment.
    let shortest = shortest.max(fps.map_or(0.001, |f| 1. / f));
    // Cheapest places for all edits together.
    let mut best: Vec<Vec<(f64, usize)>> = Vec::with_capacity(edits.len());
    for (i, options) in places.iter().enumerate() {
        let row = options.iter().map(|p| {
            if i == 0 {
                return (p.cost, 0);
            }
            // Shots that were already shorter may stay as short as they were.
            let gap = shortest.min(edits[i].time - edits[i - 1].time) - 1e-9;
            places[i - 1].iter().enumerate()
                .filter(|(_, q)| p.time - q.time >= gap && (p.mark.is_none() || p.mark != q.mark))
                .map(|(k, _)| (best[i - 1][k].0 + p.cost, k))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or((f64::INFINITY, 0))
        }).collect();
        best.push(row);
    }
    let mut chosen = vec![0; edits.len()];
    if let Some(last) = best.last() {
        let mut k = (0..last.len()).min_by(|a, b| last[*a].0.total_cmp(&last[*b].0)).unwrap();
        for i in (0..edits.len()).rev() {
            chosen[i] = k;
            k = best[i][k].1;
        }
    }

    let mut after = cuts.clone();
    let mut changes = vec![Value::Null; cuts.len()];
    let (mut moved, mut on_beat) = (0, 0);
    for (i, e) in edits.iter().enumerate() {
        let place = places[i][chosen[i]];
        let stays = (place.time - e.time).abs() < 5e-7;
        for m in &e.members {
            // A cut that stays keeps the very number it came with.
            if !stays {
                set_time(&mut after[*m], json!(place.time));
                moved += 1;
            }
            on_beat += place.mark.is_some() as usize;
            let reason = match (place.mark, stays) {
                (None, _) => json!(reasons[i]),
                (_, true) => json!("already on the beat"),
                _ => Value::Null,
            };
            changes[*m] = json!({"index": m, "id": cuts[*m].get("id"), "before": when[*m], "after": place.time,
                "shift_ms": round((place.time - e.time) * 1000.), "moved": !stays, "reason": reason,
                "beat": place.mark.map(|k| round(marks[k].0)), "downbeat": place.mark.is_some_and(|k| marks[k].1),
                "off_beat_ms": place.mark.map(|k| round((place.time - marks[k].0) * 1000.))});
        }
    }
    Ok(json!({"preset": "align", "limit_ms": round(limit * 1000.), "snap_to": to, "before": cuts, "after": after, "changes": changes,
        "moved": moved, "on_beat": on_beat, "left_alone": cuts.len() - on_beat, "downbeats_guessed": grid.guessed,
        "protected_ranges": speech.len(), "original_preserved": true, "review_required": true}))
}

/// Give back the cuts exactly as they were before an align. When the cuts of today are given,
/// only their times go back, so a new name or note stays.
pub fn undo(_output: &Path, config: &Value) -> Result<Value> {
    let read;
    let old = if config["result"].is_object() {
        &config["result"]
    } else {
        let text = std::fs::read_to_string(media_file(&config["result"])?).map_err(|e| format!("Cannot read the earlier result: {e}"))?;
        read = serde_json::from_str::<Value>(&text).map_err(|_| "The earlier result cannot be read")?;
        &read
    };
    if old["preset"] != "align" {
        return Err("The earlier result is not a beat alignment".into());
    }
    let (before, after) = (cuts_of(&old["before"])?, cuts_of(&old["after"])?);
    let mut cuts = if config["cuts"].is_null() { after.clone() } else { cuts_of(&config["cuts"])?.clone() };
    let same = |a: &Value, b: &Value| time_of(a) == time_of(b) && a.get("id") == b.get("id");
    if before.len() != after.len() || cuts.len() != after.len() || !cuts.iter().zip(after).all(|(a, b)| same(a, b)) {
        return Err("The cuts were changed after they were aligned. Undo those changes first.".into());
    }
    let mut restored = 0;
    for (i, (cut, old)) in cuts.iter_mut().zip(before).enumerate() {
        if time_of(cut) != time_of(old) {
            // An align never moves a held cut, so this one was locked later.
            if held(cut, i + 1)? {
                return Err(format!("Cut {} was locked after it was aligned. Unlock it to undo.", i + 1));
            }
            restored += 1;
        }
        set_time(cut, if old.is_object() { old["time"].clone() } else { old.clone() });
    }
    Ok(json!({"preset": "align-undo", "cuts": cuts, "restored": restored,
        "original_preserved": true, "review_required": false}))
}
