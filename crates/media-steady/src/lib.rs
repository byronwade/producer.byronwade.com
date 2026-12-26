//! Steady shaky video, and check a take for blur, shake, exposure and sound faults.
//! Settings, results and how files are handled: `src/help.txt`, which `media-steady --help` prints.
pub mod check;
pub mod focus;
mod own;
pub mod path;
pub mod pose;
pub mod sound;
pub mod stabilize;
pub mod track;
pub mod video;
pub mod warp;

pub(crate) use media_core::{media_file, number, round, Result};

/// A misspelled setting is an error, never a silent default.
pub(crate) fn known(config: &serde_json::Value, allowed: &[&str]) -> Result<()> {
    match config.as_object().and_then(|c| c.keys().find(|k| !allowed.contains(&k.as_str()))) {
        Some(k) => Err(format!("There is no setting called \"{k}\". Use {}.", allowed.join(", "))),
        None => Ok(()),
    }
}

pub const JOBS: &[(&str, media_core::Job)] = &[("stabilize", stabilize::run), ("take_check", check::run)];
