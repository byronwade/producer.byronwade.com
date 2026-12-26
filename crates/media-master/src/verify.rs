//! Check a delivered folder against its manifest, for example after copying it to a drive.
use crate::{disk::{hash_file, Progress}, media_file, options::only_keys, own::why, Result};
use serde_json::{json, Value};
use std::{collections::HashSet, path::{Component, Path}};

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &["manifest"])?;
    let file = media_file(&config["manifest"])?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("Cannot read the manifest. {}", why(&e)))?;
    let manifest: Value = serde_json::from_str(&text).map_err(|_| "This is not a manifest from LogicCut Studio")?;
    let (Some(files), Some(1), Some(folder)) = (manifest["files"].as_array(), manifest["manifest"].as_u64(), file.parent()) else {
        return Err("This is not a manifest from LogicCut Studio".into());
    };
    let (mut missing, mut changed, mut known, mut bytes) = (Vec::new(), Vec::new(), HashSet::new(), 0);
    let mut progress = Progress::new(output)?;
    for (i, f) in files.iter().enumerate() {
        let name = f["file"].as_str().ok_or("The manifest is damaged")?;
        // A manifest may only speak about files beside it.
        if !Path::new(name).components().all(|c| matches!(c, Component::Normal(_))) {
            return Err("The manifest points outside its own folder".into());
        }
        known.insert(name.to_string());
        let path = folder.join(name);
        match std::fs::metadata(&path) {
            Err(_) => missing.push(name),
            Ok(m) if Some(m.len()) != f["bytes"].as_u64() => changed.push(name),
            Ok(m) => {
                bytes += m.len();
                if hash_file(&path).ok().as_deref() != f["sha256"].as_str() {
                    changed.push(name);
                }
            }
        }
        progress.say((i + 1) as f64 / files.len() as f64, "Checking files");
    }
    let mut extra = Vec::new();
    if let Ok(list) = std::fs::read_dir(folder.join("frames")) {
        for name in list.flatten().filter_map(|e| e.file_name().into_string().ok()).map(|n| format!("frames/{n}")) {
            if !known.contains(&name) {
                extra.push(name);
            }
        }
    }
    Ok(json!({"preset": "verify", "manifest": file, "ok": missing.is_empty() && changed.is_empty() && extra.is_empty(), "files": files.len(),
        "bytes": bytes, "missing": missing, "changed": changed, "extra": extra, "original_preserved": true, "review_required": false}))
}
