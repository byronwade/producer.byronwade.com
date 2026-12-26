//! Films, product shots and motion graphics drawn by code on this computer, with an original score on the same clock.
pub mod browser;
pub mod check;
pub mod cues;
pub mod draft;
pub mod look;
pub mod plan;
pub mod render;
pub mod score;
pub mod tempo;

pub(crate) use media_core::Result;
use serde_json::{json, Value};
use std::path::Path;

pub const JOBS: &[(&str, media_core::Job)] =
    &[("codefilm_library", library), ("codefilm_plan", check_plan), ("codefilm_draft", draft::job), ("codefilm_stills", render::stills), ("codefilm_score", score::job), ("codefilm_render", render::film)];

/// Every recipe, setting, theme, move, join and mood a plan may use.
fn library(_: &Path, config: &Value) -> Result<Value> {
    plan::only(config, "The request", &["sources"])?;
    Ok(plan::LIBRARY.clone())
}

/// Check a plan and return it with every default and time worked out. Draws nothing.
fn check_plan(_: &Path, config: &Value) -> Result<Value> {
    plan::only(config, "The request", &["film", "sources"])?;
    let film = plan::compile(&config["film"])?;
    Ok(json!({
        "compiled": film.page, "shots": film.table(), "bars": film.bars, "seconds": media_core::round(film.seconds), "frames": film.frames,
        "tempo": film.tempo.json(), "cut_rounding_ms": media_core::round(film.rounding_ms()), "score": film.score, "warnings": check::plan(&film),
    }))
}
