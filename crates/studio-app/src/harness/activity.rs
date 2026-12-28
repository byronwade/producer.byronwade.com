//! Bounded persistent activity & audit log (`harness/activity.json`).

use super::{
    atomic_json_write, clean_single_line, new_id, now_iso, optional_uuid, read_bounded_json,
    safe_child_file, safe_dir, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

const MAX_EVENTS: usize = 500;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub id: String,
    pub category: String,
    pub summary: String,
    #[serde(default)]
    pub production_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    pub timestamp: String,
}

fn path_for(base: &Path) -> StudioResult<std::path::PathBuf> {
    let dir = safe_dir(base, "harness")?;
    safe_child_file(&dir, "activity.json")
}

fn load_all(base: &Path) -> StudioResult<Vec<ActivityEvent>> {
    let p = path_for(base)?;
    Ok(read_bounded_json::<Vec<ActivityEvent>>(&p)?.unwrap_or_default())
}

pub(crate) fn append(base: &Path, args: Value) -> StudioResult<ActivityEvent> {
    let summary = clean_single_line(args["summary"].as_str().unwrap_or(""), 200);
    if summary.is_empty() {
        return Err("Activity summary cannot be empty.".into());
    }
    let event = ActivityEvent {
        id: new_id(),
        category: clean_single_line(args["category"].as_str().unwrap_or("system"), 32),
        summary,
        production_id: optional_uuid(&args["production_id"], "production").ok().flatten(),
        workspace_id: optional_uuid(&args["workspace_id"], "workspace").ok().flatten(),
        artifact_id: optional_uuid(&args["artifact_id"], "artifact").ok().flatten(),
        timestamp: now_iso(),
    };
    let mut rows = load_all(base)?;
    rows.insert(0, event.clone());
    rows.truncate(MAX_EVENTS);
    atomic_json_write(&path_for(base)?, &rows)?;
    Ok(event)
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    with_io_lock(|| match action {
        "list" => {
            let category = args["category"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "all");
            let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, MAX_EVENTS as u64) as usize;
            let rows: Vec<_> = load_all(base)?
                .into_iter()
                .filter(|e| category.is_none_or(|c| e.category == c))
                .take(limit)
                .collect();
            Ok(json!({ "events": rows }))
        }
        "record" => {
            let event = append(base, args.clone())?;
            Ok(json!({ "event": event }))
        }
        "clear_old" => {
            let keep = args["keep"].as_u64().unwrap_or(100).min(MAX_EVENTS as u64) as usize;
            let mut rows = load_all(base)?;
            rows.truncate(keep);
            atomic_json_write(&path_for(base)?, &rows)?;
            Ok(json!({ "remaining": rows.len() }))
        }
        _ => Err("Unknown activity action.".into()),
    })
}
