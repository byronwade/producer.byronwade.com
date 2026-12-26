//! Clean, sharpen, enlarge and smooth video with classic methods. Nothing here is
//! generative: every pixel comes from the pixels around it in space or time.
pub mod compare;
pub mod cuts;
pub mod denoise;
pub mod desk;
pub mod frame;
pub mod interpolate;
pub mod job;
pub mod motion;
pub mod own;
pub mod restore;
pub mod score;
pub mod sharpen;
pub mod space;
pub mod upscale;
pub mod video;

pub(crate) use media_core::{ff, media_file, number, round, Result};

/// A misspelled setting is an error, never ignored.
pub(crate) fn known_keys(settings: &serde_json::Value, known: &[&str]) -> Result<()> {
    let keys = settings.as_object().ok_or("Settings must be a JSON object")?;
    match keys.keys().find(|k| !known.contains(&k.as_str())) {
        Some(key) => Err(format!("Unknown setting: {key}")),
        None => Ok(()),
    }
}

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("restore", restore::run),
    ("upscale", upscale::run),
    ("interpolate", interpolate::run),
    ("compare", compare::run),
];
