//! The engines and presets a recipe may use, with the settings each one reads and the results a recipe may point at.
//! Anything that deletes, moves, replaces or publishes is left out on purpose, so no recipe can reach it.
use crate::Result;
use serde_json::{Map, Value};
use std::sync::OnceLock;

pub fn all() -> &'static Map<String, Value> {
    static ALL: OnceLock<Map<String, Value>> = OnceLock::new();
    ALL.get_or_init(|| serde_json::from_str(include_str!("engines.json")).expect("engines.json is valid"))
}

/// A name with nothing in it that could lead to another folder.
pub fn plain(name: &str) -> bool {
    (1..=64).contains(&name.len()) && !name.starts_with('.') && !name.ends_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub struct Entry {
    pub settings: Vec<String>,
    pub gives: Vec<String>,
    /// Settings that name a place the engine writes to, rather than something it reads.
    pub writes: Vec<String>,
    /// Settings that name a file the engine changes, so it must be the step's own: new, or a copy.
    pub own: Vec<String>,
    /// Settings that name a list of other files, which the engine then reads too.
    pub opens: Vec<String>,
}

pub fn find(engine: &str, preset: &str) -> Result<Entry> {
    let presets = all().get(engine).ok_or_else(|| {
        format!("\"{engine}\" is not an engine a recipe may use. Use {}", all().keys().cloned().collect::<Vec<_>>().join(", "))
    })?;
    let e = presets.get(preset).ok_or_else(|| {
        let names: Vec<_> = presets.as_object().map_or(vec![], |m| m.keys().cloned().collect());
        format!("{engine} has no preset \"{preset}\" that a recipe may use. Use {}", names.join(", "))
    })?;
    let words = |key: &str| e[key].as_str().unwrap_or_default().split_whitespace().map(str::to_string).collect();
    Ok(Entry { settings: words("settings"), gives: words("gives"), writes: words("writes"), own: words("own"), opens: words("opens") })
}

/// Settings only known at run time that would still reach something a workflow must not do.
pub fn allowed(preset: &str, settings: &Value) -> Result<()> {
    if preset == "library-edit" {
        const SAFE: [&str; 4] = ["tag", "create_bin", "add_to_bin", "describe"];
        if let Some(c) = settings["changes"].as_array().into_iter().flatten().find(|c| !SAFE.iter().any(|s| c["do"] == *s)) {
            return Err(format!("A workflow may only add to a library. The change {} is not allowed.", c["do"]));
        }
    }
    Ok(())
}
