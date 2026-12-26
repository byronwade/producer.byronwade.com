//! Two checks around a long export: one exact frame with its media before it starts, and the edit against its script.
//!
//! Every answer is "same", "different" or "not checked, because". Nothing here changes an edit or a source.
pub mod continuity;
pub mod edit;
pub mod evidence;
pub mod frame;
pub mod layer;
pub mod lines;
pub mod media;
pub mod order;
pub mod picture;
pub mod renderer;
pub mod repeats;
pub mod script;
pub mod story;
pub mod titles;
pub mod watch;
pub mod words;

pub(crate) use media_core::{ff, local_path, number, originals::Originals, round, Result};
use serde_json::Value;

pub const JOBS: &[(&str, media_core::Job)] = &[("frame-check", frame::run), ("story-check", story::run)];

/// A misspelled setting must not be ignored in a check that people rely on.
pub(crate) fn only(config: &Value, known: &[&str]) -> Result<()> {
    let map = config.as_object().ok_or("The settings must be a JSON object")?;
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("Unknown setting: {k}. This check knows {}.", known.join(", "))),
        None => Ok(()),
    }
}

pub(crate) fn list<'a>(v: &'a Value, what: &str) -> Result<&'a [Value]> {
    match v {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => Err(format!("{what} must be a list")),
    }
}

pub(crate) fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}

/// A setting that is JSON itself, or the path of a JSON file.
pub(crate) fn document(v: &Value, what: &str) -> Result<Value> {
    if !v.is_string() {
        return Ok(v.clone());
    }
    let path = local_path(v)?;
    let bytes = std::fs::read(&path).map_err(|e| media_core::plain(&path, &e))?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|e| format!("The {what} file is not readable JSON: {e}"))
}

/// 1:02:03.45, or 02:03.45 below an hour.
pub(crate) fn clock(seconds: f64) -> String {
    let h = (seconds.max(0.) * 100.).round() as u64;
    let (s, m) = ((h % 6000) as f64 / 100., h / 6000);
    if m >= 60 { format!("{}:{:02}:{s:05.2}", m / 60, m % 60) } else { format!("{m}:{s:05.2}") }
}

pub(crate) fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}
