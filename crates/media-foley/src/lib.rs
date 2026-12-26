//! Room tone, ambience, foley and replacement dialogue timing. Every sound is worked out here; nothing is sampled.
mod align;
pub mod adr;
pub mod ambience;
mod audio;
mod beds;
mod contacts;
mod dsp;
pub mod foley;
mod hits;
pub mod roomtone;
mod space;
mod speech;
mod stretch;
mod tone;
mod wav;
mod words;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};
use serde_json::Value;

pub const JOBS: &[(&str, media_core::Job)] =
    &[("roomtone", roomtone::run), ("ambience", ambience::run), ("foley", foley::run), ("adr", adr::run)];

/// One of a few names. A wrong one is an error that lists the choices.
pub(crate) fn choice<'a>(config: &'a Value, key: &str, default: &'a str, allowed: &[&str]) -> Result<&'a str> {
    match &config[key] {
        Value::Null => Ok(default),
        v => v
            .as_str()
            .filter(|s| allowed.contains(s))
            .ok_or_else(|| format!("{key} must be one of: {}", allowed.join(", "))),
    }
}

/// The seed that makes a result repeatable.
pub(crate) fn seed(config: &Value) -> Result<u64> {
    Ok(whole(config, "seed", 1, u32::MAX as f64)? as u64)
}

pub(crate) fn whole(config: &Value, key: &str, default: usize, high: f64) -> Result<usize> {
    let n = number(config, key, default as f64, 0., high)?;
    if n.fract() == 0. {
        Ok(n as usize)
    } else {
        Err(format!("{key} must be a whole number"))
    }
}

pub(crate) fn db(power: f64) -> f64 {
    10. * (power + 1e-20).log10()
}
