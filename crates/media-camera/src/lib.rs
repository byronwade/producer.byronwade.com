//! Camera tracking: find how the camera moved, what lens it had, and where things stood.
pub mod bundle;
pub mod export;
pub mod geometry;
pub mod job;
pub mod place;
pub mod preview;
pub mod solve;
pub mod track;
pub mod video;

pub(crate) use media_core::{media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[("camera_solve", job::run), ("camera_place", place::run)];

/// Leave half the machine for whatever else is running.
pub(crate) fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 8)
}

/// A setting that is on or off.
pub(crate) fn flag(config: &serde_json::Value, key: &str) -> Result<bool> {
    match &config[key] {
        serde_json::Value::Null => Ok(false),
        serde_json::Value::Bool(b) => Ok(*b),
        _ => Err(format!("{key} must be true or false")),
    }
}

/// Run the same work over every item on several threads, in place.
pub(crate) fn each<T: Send>(list: &mut [T], work: impl Fn(&mut T) + Sync) {
    let size = list.len().div_ceil(threads()).max(1);
    std::thread::scope(|s| {
        for part in list.chunks_mut(size) {
            s.spawn(|| part.iter_mut().for_each(&work));
        }
    });
}
