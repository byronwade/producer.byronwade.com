//! Masks that follow the picture, and objects cut out of it, as editable mattes.
pub mod color;
pub mod cut;
pub mod follow;
pub mod geom;
pub mod mask;
pub mod object;
pub mod outline;
pub mod refine;
pub mod render;
pub mod select;
pub mod shape;
pub mod video;

pub(crate) use media_core::{ff, media_file, number, round, Result};
use serde_json::{json, Value};
use std::path::Path;

pub const JOBS: &[(&str, media_core::Job)] = &[("mask", mask::run), ("object", object::run)];

/// Seven decimals: under a thousandth of a pixel on any picture.
pub(crate) fn fine(v: f64) -> f64 {
    (v * 1e7).round() / 1e7
}

pub(crate) fn list<'a>(config: &'a Value, key: &str) -> Result<&'a [Value]> {
    match &config[key] {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => Err(format!("{key} must be a list")),
    }
}

pub(crate) fn choice<'a>(config: &'a Value, key: &str, allowed: &[&'a str]) -> Result<&'a str> {
    match &config[key] {
        Value::Null => Ok(allowed[0]),
        Value::String(s) if allowed.contains(&s.as_str()) => Ok(s),
        _ => Err(format!("{key} must be one of: {}", allowed.join(", "))),
    }
}

pub(crate) fn flag(config: &Value, key: &str) -> Result<bool> {
    match &config[key] {
        Value::Null => Ok(false),
        v => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}

pub(crate) fn time_of(v: &Value) -> Result<f64> {
    v["time"].as_f64().filter(|t| (0. ..1e7).contains(t)).ok_or_else(|| "Every keyframe and stroke needs a time in seconds".into())
}

/// Two spellings of the same file, such as other slashes or, on Windows, other letter case.
fn same_file(a: &Path, b: &Value) -> bool {
    let full = |p: &Path| std::fs::canonicalize(p).ok();
    json!(a) == *b || media_core::local_path(b).ok().and_then(|b| full(&b)).is_some_and(|b| full(a) == Some(b))
}

/// Settings for a new pass: everything from the earlier result that was not given again.
/// The earlier corrections come back apart, for `join` to settle once the frames are known.
pub(crate) fn with_earlier(preset: &str, source: &Path, config: &Value) -> Result<(Value, Vec<Value>)> {
    let mut all = config.clone();
    let mut earlier = Vec::new();
    if !config["previous"].is_null() {
        let text = std::fs::read(media_file(&config["previous"])?).map_err(|e| format!("Cannot open the earlier result: {e}"))?;
        let old: Value = serde_json::from_slice(&text).map_err(|_| "The earlier result cannot be read")?;
        if old["preset"] != preset || !same_file(source, &old["source"]) {
            return Err("The earlier result is for a different file or a different tool".into());
        }
        for (key, value) in old["settings"].as_object().ok_or("The earlier result cannot be read")? {
            if key != "corrections" && all[key].is_null() {
                all[key] = value.clone();
            }
        }
        earlier = list(&old["settings"], "corrections")?.to_vec();
    }
    Ok((all, earlier))
}

/// Keep each earlier correction until something new is said about the same frame: a correction, a
/// time to remove, or a new first shape. `first` names that setting, and `given` says it is new.
pub(crate) fn join(config: &mut Value, earlier: Vec<Value>, info: &video::Info, first: &str, given: bool) -> Result<()> {
    let mut fixes = list(config, "corrections")?.to_vec();
    let removed: Vec<f64> = list(config, "remove")?.iter().map(|t| t.as_f64().ok_or("remove must be a list of times")).collect::<std::result::Result<_, _>>()?;
    let mut new: Vec<f64> = fixes.iter().map(time_of).collect::<Result<_>>()?;
    if given {
        new.push(if config[first]["time"].is_null() { info.times[0] } else { time_of(&config[first])? });
    }
    let same = |a: f64, b: f64| a == b || matches!((info.frame_at(a), info.frame_at(b)), (Ok(a), Ok(b)) if a == b);
    let old: Vec<f64> = earlier.iter().map(time_of).collect::<Result<_>>()?;
    if let Some(t) = removed.iter().find(|r| !old.iter().any(|t| same(*t, **r))) {
        return Err(format!("There is no earlier correction at {t} seconds to remove"));
    }
    fixes.extend(earlier.into_iter().zip(old).filter(|(_, t)| !new.iter().chain(&removed).any(|n| same(*n, *t))).map(|f| f.0));
    config["corrections"] = Value::Array(fixes);
    Ok(())
}

/// Every frame's outline is kept until the end, so very long clips with very many points are refused.
pub(crate) fn fits(frames: usize, numbers: usize) -> Result<()> {
    if frames.saturating_mul(numbers) > 250_000_000 {
        return Err("This part of the video is too long for an outline with this many points. Choose a shorter part or fewer points.".into());
    }
    Ok(())
}

/// The chosen part of the video as (start, end).
pub(crate) fn range(config: &Value) -> Result<(f64, Option<f64>)> {
    let start = number(config, "start", 0., 0., 1e7)?;
    let end = if config["end"].is_null() { None } else { Some(number(config, "end", 0., 0., 1e7)?) };
    if end.is_some_and(|e| e <= start) {
        return Err("The end must be after the start".into());
    }
    Ok((start, end))
}

/// Runs of frames in the same state.
pub(crate) fn stretches(times: &[f64], state: &[&'static str], confidence: &[f64]) -> Vec<Value> {
    let (mut out, mut a) = (Vec::new(), 0);
    for b in 1..=state.len() {
        if b == state.len() || state[b] != state[a] {
            let mean = confidence[a..b].iter().sum::<f64>() / (b - a) as f64;
            out.push(json!({"start": round(times[a]), "end": round(times[b - 1]), "frames": b - a, "state": state[a], "confidence": round(mean)}));
            a = b;
        }
    }
    out
}

/// Stretches found again after a gap or in another scene, with no word from the person in them. Looks
/// alone cannot tell the subject from its double, so these are always worth a look.
pub(crate) fn picked_up(times: &[f64], state: &[&'static str], confidence: &[f64], scenes: &[usize]) -> Vec<Value> {
    let seen = |s: &str| ["found", "part_hidden", "person"].contains(&s);
    let (mut out, mut a, mut last, mut sure) = (Vec::new(), None, 0, false);
    let mut close = |a: Option<usize>, last: usize, sure: bool| {
        if let (Some(a), false) = (a, sure) {
            let mean = confidence[a..=last].iter().sum::<f64>() / (last + 1 - a) as f64;
            out.push(json!({"start": round(times[a]), "end": round(times[last]), "frames": last + 1 - a, "state": "picked_up_again", "confidence": round(mean)}));
        }
    };
    for (i, s) in state.iter().enumerate() {
        // A blink of a few frames is no gap.
        if a.is_some() && (scenes.contains(&i) || (seen(s) && times[i] - times[last] > 0.2)) {
            close(a, last, sure);
            (a, sure) = (None, false);
        }
        if seen(s) {
            (a, last) = (a.or(Some(i)), i);
            sure |= *s == "person";
        }
    }
    close(a, last, sure);
    out
}

/// The one note for all of them.
pub(crate) fn picked_up_note(name: &str, again: &[Value]) -> Option<String> {
    let at: Vec<String> = again.iter().map(|s| s["start"].to_string()).collect();
    (!at.is_empty()).then(|| format!("The {name} was out of sight, or the scene changed, before it was found again. Check that it is the same one from {} seconds.", at.join(", ")))
}

pub(crate) fn workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(4)
}
