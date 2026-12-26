//! Lining up recordings by sound or timecode, and finding the beat in music.
mod audio;
pub mod beats;
mod render;
pub mod sync;
mod timecode;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};

/// A misspelled setting is an error, never silently ignored.
pub(crate) fn known_settings(config: &serde_json::Value, names: &[&str]) -> Result<()> {
    match config.as_object().and_then(|c| c.keys().find(|k| !names.contains(&k.as_str()))) {
        Some(other) => Err(format!("Unknown setting \"{other}\". The settings are {}.", names.join(", "))),
        None => Ok(()),
    }
}

pub(crate) fn track_number(config: &serde_json::Value) -> Result<usize> {
    let track = number(config, "audio_track", 0., 0., 63.)?;
    if track.fract() != 0. {
        return Err("audio_track must be a whole number, counted from 0".into());
    }
    Ok(track as usize)
}

pub const JOBS: &[(&str, media_core::Job)] = &[("sync", sync::run), ("beats", beats::run)];
