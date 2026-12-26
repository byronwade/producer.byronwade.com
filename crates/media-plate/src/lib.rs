//! Taking a marked object out of a shot with real pictures of what was behind it, and steadying the
//! mask that marks it. Nothing here makes up a pixel: what no frame shows is marked, not filled.
pub mod align;
pub mod cleanup;
pub mod engine;
pub mod fill;
pub mod geom;
pub mod hole;
pub mod own;
pub mod plan;
pub mod plate;
pub mod refine;
pub mod scan;
pub mod stroke;
pub mod track;
pub mod video;

pub(crate) use media_core::{media_file, number, round, Result};
use serde_json::{json, Value};
use std::path::Path;

pub const JOBS: &[(&str, media_core::Job)] = &[("plate", plate::run), ("matte-refine", refine::run), ("cleanup", cleanup::run)];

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

/// A misspelled setting is an error, not something to pass over in silence.
pub(crate) fn only(config: &Value, allowed: &[&str]) -> Result<()> {
    match config.as_object() {
        None => Err("Settings must be a list of named values".into()),
        Some(o) => match o.keys().find(|k| !allowed.contains(&k.as_str())) {
            Some(k) => Err(format!("{k} is not a setting here. Use {}", allowed.join(", "))),
            None => Ok(()),
        },
    }
}

pub(crate) fn read_json(file: &Path) -> Result<Value> {
    let text = std::fs::read(file).map_err(|e| media_core::plain(file, &e))?;
    serde_json::from_slice(&text).map_err(|_| format!("{} cannot be read as a result", file.file_name().unwrap_or_default().to_string_lossy()))
}

/// Two spellings of the same file, such as other slashes or, on Windows, other letter case.
pub(crate) fn same_file(a: &Path, b: &Value) -> bool {
    let full = |p: &Path| std::fs::canonicalize(p).ok();
    json!(a) == *b || media_core::local_path(b).ok().and_then(|b| full(&b)).is_some_and(|b| full(a) == Some(b))
}

/// The files this job will make must have free names, before any work is done.
pub(crate) fn unused(output: &Path, names: &[&str]) -> Result<()> {
    match names.iter().find(|n| output.join(n).symlink_metadata().is_ok()) {
        Some(n) => Err(format!("This job folder already holds {n}. Use a new folder.")),
        None => Ok(()),
    }
}

pub(crate) fn workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(4)
}

/// Do `work` on every item, a few at a time, and give the answers back in order.
pub(crate) fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = &work;
    let mut all: Vec<(usize, R)> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..workers().min(items.len())).map(|_| s.spawn(|| {
            let mut own = Vec::new();
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                match items.get(i) {
                    Some(item) => own.push((i, work(item))),
                    None => return own,
                }
            }
        })).collect();
        jobs.into_iter().flat_map(|j| j.join().expect("a worker stopped")).collect()
    });
    all.sort_by_key(|a| a.0);
    all.into_iter().map(|a| a.1).collect()
}
