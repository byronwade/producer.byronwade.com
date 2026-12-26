//! Reads slates and on-screen text, and finds which source clips a finished video was cut from.
pub mod ocr;
pub mod read;
pub mod rebuild;
pub mod slate;
pub mod text;
pub mod video;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};
use serde_json::Value;
use std::path::Path;

/// Each job refuses a folder among the footage by itself too, for callers that use the list.
pub const JOBS: &[(&str, media_core::Job)] = &[
    ("text", |output, config| outside("text", output, config).and_then(|_| text::run(output, config))),
    ("slate", |output, config| outside("slate", output, config).and_then(|_| slate::run(output, config))),
    ("rebuild", |output, config| outside("rebuild", output, config).and_then(|_| rebuild::run(output, config))),
];

/// Run one job. The shared runner makes the job folder before the job begins, so the footage
/// is looked at here, while nothing has been made yet.
pub fn run(preset: &str, output: &Path, config: &Value) -> Result<Value> {
    let output = std::path::absolute(output).map_err(|e| e.to_string())?;
    outside(preset, &output, config)?;
    match preset {
        "text" => drop(video::info(&media_file(&config["file"])?)?),
        "rebuild" => {
            let film = media_file(&config["reference"])?;
            video::info(&film)?;
            rebuild::sources(config, &film)?;
        }
        _ => {}
    }
    media_core::run(JOBS, preset, &output, config)
}

/// Footage may be on a camera card, so nothing is ever written in or below a folder it is in.
fn outside(preset: &str, output: &Path, config: &Value) -> Result<()> {
    let (files, folder) = match preset {
        "text" => (vec![media_file(&config["file"])?], None),
        "slate" => (slate::files(config)?, None),
        "rebuild" => {
            media_file(&config["reference"])?;
            rebuild::footage(config)?
        }
        _ => return Ok(()),
    };
    let output = media_core::locate(output)?;
    // Where a file is named, and where it really is if that name is a link.
    let real = |f: &Path| std::fs::canonicalize(f).ok();
    let beside = files.iter().flat_map(|f| [f.parent().and_then(real), real(f).and_then(|f| f.parent().map(Path::to_path_buf))]);
    if beside.flatten().chain(folder.as_deref().and_then(real)).any(|f| output.starts_with(f)) {
        return Err("The job folder cannot be inside a folder that holds the footage. Choose one somewhere else. No files were written".into());
    }
    Ok(())
}

/// A misspelled setting is an error, never a silent default.
pub(crate) fn only(config: &Value, keys: &[&str]) -> Result<()> {
    match config.as_object().into_iter().flatten().find(|(k, _)| !keys.contains(&k.as_str())) {
        Some((k, _)) => Err(format!("Unknown setting: {k}. Use {}", keys.join(", "))),
        None => Ok(()),
    }
}
