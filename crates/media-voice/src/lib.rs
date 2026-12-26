//! Voice cleanup for noise, hum and echo, and a mix assistant for voice, music and effects.
mod audio;
pub mod cleanup;
mod compare;
mod denoise;
mod echo;
mod filter;
mod hum;
mod master;
mod meter;
pub mod mix;
mod plan;
mod render;
mod room;
mod stft;
mod taken;

pub(crate) use media_core::{ff, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[("cleanup", cleanup::run), ("mix", mix::run)];

/// An optional yes or no. A wrong type is an error, never a silent default.
pub(crate) fn flag(config: &serde_json::Value, key: &str, default: bool) -> Result<bool> {
    match config.get(key) {
        None | Some(serde_json::Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}
