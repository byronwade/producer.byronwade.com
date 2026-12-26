//! Cuts aligned to the beat of the music, and music fitted to a requested length.
pub mod align;
pub mod audio;
pub mod grid;
pub mod listen;
pub mod plan;
pub mod render;
pub mod retime;

pub(crate) use media_core::{ff, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("align", align::run),
    ("align-undo", align::undo),
    ("retime", retime::run),
    ("lengths", retime::lengths),
    ("clicks", grid::clicks),
];

/// An optional yes or no. A wrong type is an error, never a silent default.
pub(crate) fn flag(config: &serde_json::Value, key: &str, default: bool) -> Result<bool> {
    match &config[key] {
        serde_json::Value::Null => Ok(default),
        v => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}

/// An optional count. A fraction is an error, never cut down.
pub(crate) fn whole(config: &serde_json::Value, key: &str, default: usize, low: usize, high: usize) -> Result<usize> {
    let n = number(config, key, default as f64, low as f64, high as f64)?;
    if n.fract() == 0. { Ok(n as usize) } else { Err(format!("{key} must be a whole number")) }
}

/// An optional list of `{start, end}` in seconds, sorted and merged.
pub(crate) fn ranges(config: &serde_json::Value, key: &str) -> Result<Vec<(f64, f64)>> {
    let list = match &config[key] {
        serde_json::Value::Null => return Ok(vec![]),
        v => v.as_array().ok_or_else(|| format!("{key} must be a list of start and end times"))?,
    };
    let mut out = Vec::with_capacity(list.len());
    for v in list {
        match (v["start"].as_f64(), v["end"].as_f64()) {
            (Some(a), Some(b)) if b >= a => out.push((a, b)),
            _ => return Err(format!("Every entry in {key} needs a start and an end in seconds")),
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for r in out {
        match merged.last_mut().filter(|l| r.0 <= l.1) {
            Some(last) => last.1 = last.1.max(r.1),
            None => merged.push(r),
        }
    }
    Ok(merged)
}
