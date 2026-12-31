//! Creative Intelligence Harness backend subsystem.
//!
//! Provides persistent Workspaces (distinct from Productions), persistent
//! Conversations, the Dynamic Artifact Runtime registry & versioned documents,
//! a Unified Temporal-Spatial Creative Scene Graph, an incremental Universal
//! Library index, and a bounded Activity/Audit ledger.
//!
//! All storage stays strictly inside `artifact_dir(&root)`, rejects symlinks
//! and reparse points, writes atomically via `crate::productions::replace`,
//! and never puts AI work on the live capture owner thread.

pub mod activity;
pub mod artifacts;
pub mod conversations;
pub mod library_index;
pub mod orchestrator;
pub mod scene_graph;
pub mod workflows;
pub mod workspaces;

use crate::{artifact_dir, Phase6, StudioResult};
use chrono::Utc;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

pub(crate) const MAX_JSON_BYTES: u64 = 16 * 1024 * 1024;
const NO_SECRETS: &str = "Do not store keys, tokens or passwords here.";
static IO_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) fn new_id() -> String {
    Uuid::new_v4().to_string()
}

pub(crate) fn validate_uuid(raw: &str, label: &str) -> StudioResult<String> {
    Uuid::parse_str(raw.trim())
        .map(|id| id.to_string())
        .map_err(|_| format!("Choose a valid {label}."))
}

pub(crate) fn optional_uuid(val: &Value, label: &str) -> StudioResult<Option<String>> {
    match val {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => Ok(Some(validate_uuid(s, label)?)),
        _ => Err(format!("Choose a valid {label}.")),
    }
}

pub(crate) fn clean_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
}

pub(crate) fn clean_single_line(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

/// Checks whether text looks like an API key, token, password, or card/SSN number.
/// Matches the protective rules in `assistant_notes.rs` so workspace prompts and
/// memory never leak credentials into remote model calls.
pub(crate) fn looks_like_secret(text: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || "\"'`<>()[]{},;".contains(c))
        .filter(|w| !w.is_empty())
        .collect();
    let plain = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    let mixed = |w: &str| {
        w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic())
    };
    let shapes = [
        "sk-",
        "sk_",
        "pk_",
        "rk_",
        "live_",
        "xox",
        "ghp_",
        "gho_",
        "github_pat_",
        "glpat-",
        "aiza",
        "xai-",
        "akia",
        "eyj",
        "hf_",
    ];
    for (n, word) in words.iter().enumerate() {
        let lower = word.to_lowercase();
        let value = lower.rsplit(['=', ':']).next().unwrap_or("");
        if shapes
            .iter()
            .any(|s| value.starts_with(s) && value.len() >= s.len() + 8)
        {
            return true;
        }
        let road = word.contains("://") || word.contains(":\\");
        let run = word.split(|c: char| {
            !(c.is_ascii_alphanumeric() || "-_+/=".contains(c)) || road && c == '/'
        });
        if run
            .into_iter()
            .any(|r| r.len() >= 20 && mixed(r) && !r.contains("//"))
        {
            return true;
        }
        let name = plain(word.split(['=', ':']).next().unwrap_or(""));
        let always = matches!(
            name.as_str(),
            "password" | "passwort" | "passwd" | "passphrase" | "passcode" | "bearer"
        );
        let maybe = matches!(name.as_str(), "key" | "token" | "secret" | "pin" | "code");
        if !always && !maybe {
            continue;
        }
        let after = word
            .split_once(['=', ':'])
            .map(|(_, v)| v)
            .filter(|v| !v.is_empty());
        let mut rest = after.into_iter().chain(words[n + 1..].iter().copied());
        let mut next = rest.next().unwrap_or("");
        let linked = after.is_some()
            || word.ends_with([':', '='])
            || matches!(plain(next).as_str(), "is" | "are" | "");
        if after.is_none() && matches!(plain(next).as_str(), "is" | "are" | "") {
            next = rest.next().unwrap_or("");
        }
        let digits = next.chars().filter(char::is_ascii_digit).count();
        if always && (linked && !next.is_empty() || mixed(next))
            || maybe && linked && (digits >= 4 || mixed(next) && next.len() >= 8)
        {
            return true;
        }
    }
    let mut most = 0usize;
    let mut count = 0usize;
    let mut gap = 0usize;
    for c in text.chars() {
        if c.is_ascii_digit() {
            count += 1;
            gap = 0;
            most = most.max(count);
        } else if " -./()".contains(c) && gap < 2 && count > 0 {
            gap += 1;
        } else {
            count = 0;
        }
    }
    let shape: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '9' } else { c })
        .collect();
    most >= 12 || shape.contains("999-99-9999")
}

pub(crate) fn reject_secrets(text: &str) -> StudioResult<()> {
    if looks_like_secret(text) {
        return Err(NO_SECRETS.into());
    }
    Ok(())
}

pub(crate) fn is_reparse_or_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

/// Ensures `base/<sub...>` exists and does not traverse symlinks/junctions.
pub(crate) fn safe_dir(base: &Path, sub: &str) -> StudioResult<PathBuf> {
    fs::create_dir_all(base).map_err(|e| format!("Studio storage unavailable. {e}"))?;
    let canonical_base = base
        .canonicalize()
        .map_err(|e| format!("Studio storage unavailable. {e}"))?;
    let mut cur = base.to_path_buf();
    for part in sub.split('/').filter(|p| !p.is_empty()) {
        if part == "." || part == ".." || part.contains(['\\', ':']) {
            return Err("Invalid storage folder.".into());
        }
        cur.push(part);
        if is_reparse_or_symlink(&cur) {
            return Err("Linked folders cannot be used in the Studio library.".into());
        }
        if !cur.exists() {
            fs::create_dir(&cur).map_err(|e| format!("Could not create folder. {e}"))?;
        }
    }
    let canonical = cur
        .canonicalize()
        .map_err(|e| format!("Studio storage unavailable. {e}"))?;
    if !canonical.starts_with(&canonical_base) {
        return Err("Storage location is outside the Studio library.".into());
    }
    Ok(cur)
}

pub(crate) fn safe_child_file(dir: &Path, name: &str) -> StudioResult<PathBuf> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err("Invalid storage entry.".into());
    }
    let p = dir.join(name);
    if is_reparse_or_symlink(&p) {
        return Err("Linked files cannot be used in the Studio library.".into());
    }
    Ok(p)
}

pub(crate) fn read_bounded_json<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> StudioResult<Option<T>> {
    if is_reparse_or_symlink(path) {
        return Err("Linked files cannot be used in the Studio library.".into());
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not inspect file. {e}")),
    };
    if !meta.is_file() || meta.len() > MAX_JSON_BYTES {
        return Err("Stored file is unreadable or exceeds size limit.".into());
    }
    let mut text = String::new();
    File::open(path)
        .and_then(|f| f.take(MAX_JSON_BYTES + 1).read_to_string(&mut text))
        .map_err(|e| format!("Could not read stored file. {e}"))?;
    if text.len() as u64 > MAX_JSON_BYTES {
        return Err("Stored file exceeds size limit.".into());
    }
    let value: T = serde_json::from_str(&text)
        .map_err(|_| "Stored data could not be parsed. The file was left intact.".to_string())?;
    Ok(Some(value))
}

pub(crate) fn atomic_json_write<T: serde::Serialize>(path: &Path, value: &T) -> StudioResult<()> {
    if is_reparse_or_symlink(path) {
        return Err("Linked files cannot be written in the Studio library.".into());
    }
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("Could not serialize data. {e}"))?;
    if bytes.len() as u64 > MAX_JSON_BYTES {
        return Err("Data exceeds the 16 MB storage limit.".into());
    }
    crate::productions::replace(path, &bytes)
        .map_err(|e| format!("Studio could not save changes. {e}"))
}

pub(crate) fn with_io_lock<T>(f: impl FnOnce() -> StudioResult<T>) -> StudioResult<T> {
    let _guard = IO_LOCK
        .lock()
        .map_err(|_| "Harness storage lock is unavailable.".to_string())?;
    f()
}

fn is_read_only(domain: &str, action: &str) -> bool {
    match domain {
        "workspaces" => matches!(action, "list" | "get" | "prompt_context"),
        "conversations" => matches!(action, "list" | "get"),
        "artifacts" => matches!(action, "catalog" | "list" | "get" | "list_arrangements"),
        "library" => matches!(action, "list" | "search" | "duplicates" | "related"),
        "scene_graph" => matches!(action, "get" | "provenance" | "validate"),
        "activity" => matches!(action, "list"),
        "capabilities" => matches!(action, "summary"),
        "workflows" => matches!(
            action,
            "list" | "get" | "environment" | "tooling" | "export_prompt" | "prompt_context" | "runs"
        ),
        _ => false,
    }
}

/// Dispatches a `studio_harness` request from either Tauri IPC or the loopback gateway.
/// Detached pop-out windows are restricted strictly to read-only queries.
pub fn dispatch(
    phase6: &Phase6,
    domain: &str,
    action: &str,
    args: Value,
    detached: bool,
) -> StudioResult<Value> {
    if detached && !is_read_only(domain, action) {
        return Err("Make this change in the main Studio window.".into());
    }
    let base = artifact_dir(&phase6.root);
    match domain {
        "workspaces" => workspaces::handle(&base, action, &args),
        "conversations" => conversations::handle(&base, action, &args),
        "artifacts" => artifacts::handle(&base, action, &args),
        "library" => library_index::handle(&base, action, &args),
        "scene_graph" => scene_graph::handle(&base, action, &args),
        "activity" => activity::handle(&base, action, &args),
        "capabilities" => orchestrator::handle(action),
        "workflows" => workflows::handle(&base, action, &args),
        _ => Err("Unknown harness domain.".into()),
    }
}

/// Returns bounded approved instructions & memory lines for an active workspace.
/// Draft and rejected memory entries are never returned.
pub fn active_workspace_prompt_context(root: &Path, workspace_id: Option<&str>) -> Option<String> {
    let id = workspace_id?.trim();
    if Uuid::parse_str(id).is_err() {
        return None;
    }
    let base = artifact_dir(root);
    workspaces::prompt_context_text(&base, id).ok().flatten()
}

/// Returns bounded context text for the active editable AI workflow.
pub fn active_workflow_prompt_context(root: &Path, workflow_id: Option<&str>) -> Option<String> {
    let id = workflow_id?.trim();
    if id.is_empty() || id.len() > 64 {
        return None;
    }
    let base = artifact_dir(root);
    workflows::prompt_context_text(&base, id).ok().flatten()
}

/// Helper to log an event cleanly without failing the primary operation.
pub(crate) fn log_event(
    base: &Path,
    category: &str,
    summary: impl Into<String>,
    production_id: Option<&str>,
    workspace_id: Option<&str>,
    artifact_id: Option<&str>,
) {
    let _ = activity::append(
        base,
        json!({
            "category": category,
            "summary": summary.into(),
            "production_id": production_id,
            "workspace_id": workspace_id,
            "artifact_id": artifact_id,
        }),
    );
}

#[tauri::command]
pub async fn studio_harness(
    window: tauri::Window,
    state: tauri::State<'_, Phase6>,
    domain: String,
    action: String,
    args: Option<Value>,
) -> StudioResult<Value> {
    let phase6 = state.inner().clone();
    let detached = window.label() != "main";
    let args = args.unwrap_or_else(|| json!({}));
    tauri::async_runtime::spawn_blocking(move || {
        dispatch(&phase6, &domain, &action, args, detached)
            .map(obs_bridge::redact)
            .map_err(|e| obs_bridge::redact_text(&e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_filter_catches_keys_and_allows_creative_notes() {
        assert!(looks_like_secret("my token is sk-1234567890abcdef"));
        assert!(looks_like_secret("password: horsebatterystaple"));
        assert!(looks_like_secret("4111-1111-1111-1111"));
        assert!(!looks_like_secret("Warm tungsten key light at 3200K."));
        assert!(!looks_like_secret("Prefer 24fps, subtle grain, and quiet dialogue."));
        assert!(!looks_like_secret("Cut pauses longer than 650 ms."));
    }

    #[test]
    fn dispatch_blocks_mutations_from_detached_windows() {
        let dir = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let phase6 = Phase6::new(studio.clone(), dir.path().into());
        assert!(dispatch(&phase6, "workspaces", "list", json!({}), true).is_ok());
        assert!(dispatch(&phase6, "artifacts", "catalog", json!({}), true).is_ok());
        assert!(dispatch(&phase6, "capabilities", "summary", json!({}), true).is_ok());
        assert!(dispatch(&phase6, "workflows", "list", json!({}), true).is_ok());
        assert!(dispatch(
            &phase6,
            "workflows",
            "update",
            json!({"workflow_id":"cinematic-3d-studio","tagline":"Blocked"}),
            true
        )
        .is_err());
        assert!(dispatch(
            &phase6,
            "workspaces",
            "create",
            json!({"name":"Blocked"}),
            true
        )
        .is_err());
        assert!(dispatch(
            &phase6,
            "artifacts",
            "create",
            json!({"kind":"storyboard","title":"Blocked"}),
            true
        )
        .is_err());
        assert!(phase6
            .request_from_window(
                "harness",
                json!({"domain":"workspaces","action":"list","args":{}}),
                None,
                true
            )
            .is_ok());
        assert!(phase6
            .request_from_window(
                "harness",
                json!({"domain":"workspaces","action":"create","args":{"name":"Blocked"}}),
                None,
                true
            )
            .is_err());
        studio.shutdown().unwrap();
    }
}
