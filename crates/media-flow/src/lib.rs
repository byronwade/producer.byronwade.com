//! Guided workflows. A recipe is a JSON list of steps, and each step runs one media engine in its own new folder.
//! Nothing here publishes, uploads, deletes or replaces a file.
pub mod adapt;
pub mod catalog;
pub mod engine;
pub mod fields;
pub mod files;
pub mod pauses;
mod question;
pub mod recipe;
pub mod refs;
pub mod run;
pub mod store;
pub mod trace;
pub mod tracks;

pub use media_core::Result;
use media_core::Job;
use serde_json::{Map, Value};

pub const JOBS: &[(&str, Job)] = &[
    ("flow-recipes", recipe::list),
    ("flow-check", recipe::check),
    ("flow-plan", run::plan),
    ("flow-run", run::run),
    ("flow-status", run::status),
    ("flow-stop", run::stop),
    ("sound-tracks", tracks::choose),
    ("make-project", adapt::project),
    ("make-filler-list", adapt::fillers),
    ("make-edited-words", adapt::edited_words),
    ("make-camera-list", adapt::cameras),
    ("make-shot-cards", adapt::shot_cards),
    ("make-library-changes", adapt::library_changes),
    ("make-delivery-check", adapt::delivery_check),
    ("make-schedule-scenes", adapt::schedule_scenes),
];

/// The settings, refusing any name that is not known, so a typing mistake never passes in silence.
pub(crate) fn only<'a>(v: &'a Value, what: &str, allowed: &[&str]) -> Result<&'a Map<String, Value>> {
    let map = v.as_object().ok_or_else(|| format!("{what} must be a group of named settings"))?;
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("{what} has an unknown setting \"{k}\". Use {}", allowed.join(", "))),
        None => Ok(map),
    }
}

/// A list that may be left out. Anything but a list is an error.
pub(crate) fn list<'a>(v: &'a Value, what: &str) -> Result<&'a [Value]> {
    match v {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => Err(format!("{what} must be a list")),
    }
}

/// JSON given directly, or as the path of a file that holds it.
pub(crate) fn open(v: &Value, what: &str) -> Result<Value> {
    if !v.is_string() {
        return Ok(v.clone());
    }
    let path = media_core::media_file(v).map_err(|_| format!("Select an existing {what} file"))?;
    let text = std::fs::read(&path).map_err(|e| format!("Cannot read the {what}: {e}"))?;
    serde_json::from_slice(&text).map_err(|_| format!("The {what} file is not valid JSON"))
}

/// Save one new file, and refuse if the name is taken.
pub(crate) fn save(path: &std::path::Path, bytes: impl AsRef<[u8]>) -> Result<String> {
    use std::io::Write;
    std::fs::File::create_new(path).and_then(|mut f| f.write_all(bytes.as_ref()))
        .map_err(|e| format!("Cannot save {}: {e}", path.file_name().unwrap_or_default().to_string_lossy()))?;
    Ok(path.to_string_lossy().into())
}
