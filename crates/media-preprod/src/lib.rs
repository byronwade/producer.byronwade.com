//! Planning a shoot: a schedule that shows its conflicts, a call sheet safe to share,
//! an animatic that updates quickly, and scratch narration.
pub mod animatic;
pub mod callsheet;
pub mod date;
mod mix;
mod motion;
pub mod narration;
mod page;
mod privacy;
pub mod schedule;
mod still;
mod voice;
mod wav;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("schedule", schedule::run),
    ("call-sheet", callsheet::run),
    ("animatic", animatic::run),
    ("narrate", narration::run),
    ("voices", narration::voices),
];

use serde_json::Value;
use std::path::Path;

/// Stands in for a set when a scene has none.
pub(crate) const UNNAMED: &str = "Set not named";

pub(crate) fn flag(config: &Value, key: &str, default: bool) -> Result<bool> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}

/// Text with the outer spaces removed. Empty text counts as missing.
pub(crate) fn text<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(|s| Some(s.trim()).filter(|s| !s.is_empty())).ok_or_else(|| format!("{key} must be text")),
    }
}

/// A list setting. Missing means empty.
pub(crate) fn list<'a>(config: &'a Value, key: &str) -> Result<&'a [Value]> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(v) => v.as_array().map(Vec::as_slice).ok_or_else(|| format!("{key} must be a list")),
    }
}

pub(crate) fn words(config: &Value, key: &str) -> Result<Vec<String>> {
    let one = |v: &Value| v.as_str().map(|s| s.trim().to_string()).ok_or_else(|| format!("{key} must be a list of names"));
    list(config, key)?.iter().map(one).filter(|s| s.as_ref().map_or(true, |s| !s.is_empty())).collect()
}

/// An ID written as text or as a plain number.
pub(crate) fn id(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Spelling mistakes in settings are errors, never silently ignored.
pub(crate) fn only_keys(config: &Value, allowed: &[&str]) -> Result<()> {
    let map = config.as_object().ok_or("Settings must be a JSON object")?;
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("Unknown setting: {k}. Use {}", allowed.join(", "))),
        None => Ok(()),
    }
}

/// A result from another job, given as JSON or as the path of its file.
pub(crate) fn linked(value: &Value) -> Result<Value> {
    if value.is_object() {
        return Ok(value.clone());
    }
    let text = std::fs::read_to_string(media_file(value)?).map_err(|e| format!("Cannot read the linked result: {e}"))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("The linked result is not valid JSON: {e}"))
}

/// Make a folder inside the job folder. One that is already there may hold somebody's work.
pub(crate) fn own_folder(output: &Path, name: &str, files: &[&str]) -> Result<std::path::PathBuf> {
    if let Some(taken) = [name].iter().chain(files).find(|n| output.join(n).exists()) {
        return Err(format!("The job folder already holds {taken}, perhaps from work that was interrupted. Choose a new folder."));
    }
    let folder = output.join(name);
    std::fs::create_dir(&folder).map_err(|e| format!("Cannot create the folder {name}: {e}"))?;
    Ok(folder)
}

pub(crate) fn save(path: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    use std::io::Write;
    std::fs::File::create_new(path)
        .and_then(|mut f| f.write_all(bytes.as_ref()))
        .map_err(|e| format!("Cannot save {}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))
}
