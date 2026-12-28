//! Persistent conversation storage linked to Productions, Workspaces, and
//! open Artifacts. Stored locally under `conversations/<uuid>.json`.

use super::{
    atomic_json_write, clean_single_line, clean_text, new_id, now_iso, optional_uuid,
    read_bounded_json, safe_child_file, safe_dir, validate_uuid, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fs, path::Path, time::SystemTime};

const FORMAT: &str = "producer-conversation/1";
const MAX_CONVERSATIONS: usize = 200;
const MAX_TRASH: usize = 32;
const MAX_MESSAGES: usize = 200;
const MAX_MSG_CHARS: usize = 12_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: String,
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub meta: Value,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Conversation {
    pub format: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub production_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub artifact_ids: Vec<String>,
    #[serde(default)]
    pub messages: Vec<StoredMessage>,
    pub created_at: String,
    pub updated_at: String,
}

impl Conversation {
    fn summary(&self) -> Value {
        let preview = self
            .messages
            .iter()
            .rev()
            .find(|m| !m.text.trim().is_empty())
            .map(|m| {
                let prefix = if m.role == "user" { "You: " } else { "" };
                let snippet: String = m
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(96)
                    .collect();
                format!("{prefix}{snippet}")
            })
            .unwrap_or_else(|| "No messages yet".into());
        json!({
            "id": self.id,
            "title": self.title,
            "pinned": self.pinned,
            "production_id": self.production_id,
            "workspace_id": self.workspace_id,
            "artifact_ids": self.artifact_ids,
            "message_count": self.messages.len(),
            "preview": preview,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        })
    }
}

fn dir(base: &Path) -> StudioResult<std::path::PathBuf> {
    safe_dir(base, "conversations")
}

fn path_for(base: &Path, id: &str) -> StudioResult<std::path::PathBuf> {
    let valid = validate_uuid(id, "conversation")?;
    safe_child_file(&dir(base)?, &format!("{valid}.json"))
}

fn merge_pending(
    conv: &mut Conversation,
    extra: Vec<StoredMessage>,
    new_title: Option<String>,
    now: &str,
) -> bool {
    let mut changed = false;
    if !extra.is_empty() {
        let existing_ids: HashSet<String> = conv.messages.iter().map(|m| m.id.clone()).collect();
        let unseen: Vec<StoredMessage> = extra
            .into_iter()
            .filter(|m| !existing_ids.contains(&m.id))
            .collect();
        if !unseen.is_empty() {
            conv.messages.extend(unseen);
            if conv.messages.len() > MAX_MESSAGES {
                let overflow = conv.messages.len() - MAX_MESSAGES;
                conv.messages.drain(..overflow);
            }
            changed = true;
        }
    }
    if let Some(title) = new_title {
        if conv.title != title {
            conv.title = title;
            changed = true;
        }
    }
    if changed {
        conv.updated_at = now.to_owned();
    }
    changed
}

fn trash_dir(base: &Path) -> StudioResult<std::path::PathBuf> {
    safe_dir(base, "conversations/trash")
}

fn trash_path_for(base: &Path, id: &str) -> StudioResult<std::path::PathBuf> {
    let valid = validate_uuid(id, "conversation")?;
    safe_child_file(&trash_dir(base)?, &format!("{valid}.json"))
}

fn prune_trash(base: &Path, keep_id: Option<&str>) {
    let Ok(folder) = trash_dir(base) else {
        return;
    };
    let Ok(entries) = fs::read_dir(&folder) else {
        return;
    };
    let mut files: Vec<(bool, SystemTime, std::path::PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".json")?;
            if uuid::Uuid::parse_str(stem).is_err() {
                return None;
            }
            let path = safe_child_file(&folder, &name).ok()?;
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() {
                return None;
            }
            let kept = keep_id.is_some_and(|k| k == stem);
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((kept, mtime, path))
        })
        .collect();
    if files.len() <= MAX_TRASH {
        return;
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, path) in files.into_iter().skip(MAX_TRASH) {
        let _ = fs::remove_file(path);
    }
}

fn load_all(base: &Path) -> StudioResult<Vec<Conversation>> {
    let folder = dir(base)?;
    let mut rows = Vec::new();
    for entry in fs::read_dir(&folder)
        .map_err(|e| format!("Could not read conversations. {e}"))?
        .filter_map(Result::ok)
        .take(MAX_CONVERSATIONS * 2)
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        if uuid::Uuid::parse_str(stem).is_err() {
            continue;
        }
        let Ok(path) = safe_child_file(&folder, &name) else {
            continue;
        };
        if let Ok(Some(conv)) = read_bounded_json::<Conversation>(&path) {
            if conv.format == FORMAT {
                rows.push(conv);
            }
        }
    }
    rows.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    Ok(rows)
}

fn load_one(base: &Path, id: &str) -> StudioResult<Conversation> {
    let path = path_for(base, id)?;
    let conv: Conversation = read_bounded_json(&path)?
        .ok_or_else(|| "This conversation no longer exists.".to_string())?;
    if conv.format != FORMAT {
        return Err("Unsupported conversation format.".into());
    }
    Ok(conv)
}

fn save_one(base: &Path, conv: &Conversation) -> StudioResult<()> {
    let path = path_for(base, &conv.id)?;
    atomic_json_write(&path, conv)
}

fn auto_title(text: &str) -> String {
    let t = clean_single_line(text, 72);
    if t.is_empty() {
        "New chat".into()
    } else {
        t
    }
}

fn parse_stored_messages(items: &[Value], now: &str) -> StudioResult<Vec<StoredMessage>> {
    let mut messages = Vec::new();
    let mut seen = HashSet::new();
    for m in items {
        let role = match m["role"].as_str() {
            Some("user") => "user",
            Some("assistant") => "assistant",
            Some("system") => "system",
            _ => continue,
        };
        let text = clean_text(m["text"].as_str().unwrap_or(""), MAX_MSG_CHARS);
        if text.is_empty() {
            continue;
        }
        let id = m["message_id"]
            .as_str()
            .or_else(|| m["id"].as_str())
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(new_id);
        if !seen.insert(id.clone()) {
            continue;
        }
        let created_at = m["created_at"]
            .as_str()
            .map(|s| clean_single_line(s, 64))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| now.to_owned());
        messages.push(StoredMessage {
            id,
            role: role.into(),
            text,
            engine: m["engine"]
                .as_str()
                .map(|s| clean_single_line(s, 64))
                .filter(|s| !s.is_empty()),
            artifact_id: optional_uuid(&m["artifact_id"], "artifact")?,
            meta: m.get("meta").cloned().unwrap_or_else(|| json!({})),
            created_at,
        });
    }
    if messages.len() > MAX_MESSAGES {
        let extra = messages.len() - MAX_MESSAGES;
        messages.drain(..extra);
    }
    Ok(messages)
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    with_io_lock(|| match action {
        "list" => {
            let query = args["query"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let prod = optional_uuid(&args["production_id"], "production")?;
            let ws = optional_uuid(&args["workspace_id"], "workspace")?;
            let rows: Vec<Value> = load_all(base)?
                .into_iter()
                .filter(|c| prod.as_ref().is_none_or(|p| c.production_id.as_ref() == Some(p)))
                .filter(|c| ws.as_ref().is_none_or(|w| c.workspace_id.as_ref() == Some(w)))
                .filter(|c| {
                    query.is_empty()
                        || c.title.to_lowercase().contains(&query)
                        || c.messages
                            .iter()
                            .any(|m| m.text.to_lowercase().contains(&query))
                })
                .map(|c| c.summary())
                .collect();
            Ok(json!({ "conversations": rows }))
        }
        "get" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            Ok(json!({ "conversation": load_one(base, &id)? }))
        }
        "create" => {
            let id = args["id"]
                .as_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                .map(|u| u.to_string())
                .unwrap_or_else(new_id);
            let now = now_iso();
            let initial_messages = match args["messages"].as_array() {
                Some(items) => parse_stored_messages(items, &now)?,
                None => Vec::new(),
            };
            if path_for(base, &id)?.exists() {
                let mut existing = load_one(base, &id)?;
                let existing_ids: HashSet<String> =
                    existing.messages.iter().map(|m| m.id.clone()).collect();
                let unseen: Vec<StoredMessage> = initial_messages
                    .into_iter()
                    .filter(|m| !existing_ids.contains(&m.id))
                    .collect();
                if !unseen.is_empty() {
                    existing.messages.extend(unseen);
                    if existing.messages.len() > MAX_MESSAGES {
                        let extra = existing.messages.len() - MAX_MESSAGES;
                        existing.messages.drain(..extra);
                    }
                    existing.updated_at = now;
                    save_one(base, &existing)?;
                }
                return Ok(json!({ "conversation": existing }));
            }
            let all = load_all(base)?;
            if all.len() >= MAX_CONVERSATIONS {
                return Err("Maximum of 200 saved conversations reached. Delete an older chat first.".into());
            }
            let title = clean_single_line(args["title"].as_str().unwrap_or("New chat"), 80);
            let title = if title.is_empty() {
                "New chat".into()
            } else {
                title
            };
            let title = if title == "New chat" {
                initial_messages
                    .iter()
                    .find(|m| m.role == "user")
                    .map(|m| auto_title(&m.text))
                    .unwrap_or(title)
            } else {
                title
            };
            let conv = Conversation {
                format: FORMAT.into(),
                id,
                title,
                pinned: false,
                production_id: optional_uuid(&args["production_id"], "production")?,
                workspace_id: optional_uuid(&args["workspace_id"], "workspace")?,
                artifact_ids: args["artifact_ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| uuid::Uuid::parse_str(s).is_ok())
                    .map(str::to_owned)
                    .take(32)
                    .collect(),
                messages: initial_messages,
                created_at: now.clone(),
                updated_at: now,
            };
            save_one(base, &conv)?;
            if let Ok(tp) = trash_path_for(base, &conv.id) {
                if tp.exists() {
                    let _ = fs::remove_file(tp);
                }
            }
            Ok(json!({ "conversation": conv }))
        }
        "rename" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let title = clean_single_line(args["title"].as_str().unwrap_or(""), 80);
            if title.is_empty() {
                return Err("Enter a conversation name.".into());
            }
            let mut conv = load_one(base, &id)?;
            conv.title = title;
            conv.updated_at = now_iso();
            save_one(base, &conv)?;
            Ok(json!({ "conversation": conv }))
        }
        "pin" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let mut conv = load_one(base, &id)?;
            conv.pinned = args["pinned"].as_bool().unwrap_or(!conv.pinned);
            conv.updated_at = now_iso();
            save_one(base, &conv)?;
            Ok(json!({ "conversation": conv }))
        }
        "append_message" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let role = match args["role"].as_str() {
                Some("user") => "user",
                Some("assistant") => "assistant",
                Some("system") => "system",
                _ => return Err("Choose a valid message role.".into()),
            };
            let text = clean_text(args["text"].as_str().unwrap_or(""), MAX_MSG_CHARS);
            if text.is_empty() {
                return Err("Message cannot be empty.".into());
            }
            let mut conv = load_one(base, &id)?;
            let message_id = args["message_id"]
                .as_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                .map(|u| u.to_string())
                .unwrap_or_else(new_id);
            if let Some(existing) = conv.messages.iter().find(|m| m.id == message_id) {
                return Ok(json!({ "conversation": conv.summary(), "message": existing.clone() }));
            }
            if role == "user" && conv.messages.is_empty() && conv.title == "New chat" {
                conv.title = auto_title(&text);
            }
            let message = StoredMessage {
                id: message_id,
                role: role.into(),
                text,
                engine: args["engine"]
                    .as_str()
                    .map(|s| clean_single_line(s, 64))
                    .filter(|s| !s.is_empty()),
                artifact_id: optional_uuid(&args["artifact_id"], "artifact")?,
                meta: args.get("meta").cloned().unwrap_or_else(|| json!({})),
                created_at: now_iso(),
            };
            conv.messages.push(message.clone());
            if conv.messages.len() > MAX_MESSAGES {
                let extra = conv.messages.len() - MAX_MESSAGES;
                conv.messages.drain(..extra);
            }
            conv.updated_at = now_iso();
            save_one(base, &conv)?;
            Ok(json!({ "conversation": conv.summary(), "message": message }))
        }
        "append_messages" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let items = args["messages"]
                .as_array()
                .ok_or("Provide a list of messages to append.")?;
            let mut conv = load_one(base, &id)?;
            let now = now_iso();
            let added = parse_stored_messages(items, &now)?;
            if added.is_empty() {
                return Err("Messages cannot be empty.".into());
            }
            let existing_ids: HashSet<String> =
                conv.messages.iter().map(|m| m.id.clone()).collect();
            let unseen: Vec<StoredMessage> = added
                .into_iter()
                .filter(|m| !existing_ids.contains(&m.id))
                .collect();
            if unseen.is_empty() {
                return Ok(json!({ "conversation": conv.summary(), "appended": 0 }));
            }
            if conv.messages.is_empty() && conv.title == "New chat" {
                if let Some(first_user) = unseen.iter().find(|m| m.role == "user") {
                    conv.title = auto_title(&first_user.text);
                }
            }
            let appended = unseen.len();
            conv.messages.extend(unseen);
            if conv.messages.len() > MAX_MESSAGES {
                let extra = conv.messages.len() - MAX_MESSAGES;
                conv.messages.drain(..extra);
            }
            conv.updated_at = now;
            save_one(base, &conv)?;
            Ok(json!({ "conversation": conv.summary(), "appended": appended }))
        }
        "link_context" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let mut conv = load_one(base, &id)?;
            if args.get("production_id").is_some() {
                conv.production_id = optional_uuid(&args["production_id"], "production")?;
            }
            if args.get("workspace_id").is_some() {
                conv.workspace_id = optional_uuid(&args["workspace_id"], "workspace")?;
            }
            conv.updated_at = now_iso();
            save_one(base, &conv)?;
            Ok(json!({ "conversation": conv.summary() }))
        }
        "set_artifacts" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let mut conv = load_one(base, &id)?;
            conv.artifact_ids = args["artifact_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| uuid::Uuid::parse_str(s).is_ok())
                .map(str::to_owned)
                .take(32)
                .collect();
            conv.updated_at = now_iso();
            save_one(base, &conv)?;
            Ok(json!({ "conversation": conv.summary() }))
        }
        "delete" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "conversation")?;
            let path = path_for(base, &id)?;
            let tpath = trash_path_for(base, &id)?;
            if path.exists() {
                let prev: Option<Conversation> = read_bounded_json(&path).ok().flatten();
                if tpath.exists() {
                    fs::remove_file(&tpath)
                        .map_err(|e| format!("Could not replace trashed conversation. {e}"))?;
                }
                fs::rename(&path, &tpath)
                    .map_err(|e| format!("Could not delete conversation. {e}"))?;
                if let Ok(file) = fs::OpenOptions::new().write(true).open(&tpath) {
                    let _ = file.set_modified(SystemTime::now());
                }
                prune_trash(base, Some(&id));
                Ok(json!({ "deleted": id, "conversation": prev, "trashed": tpath.exists() }))
            } else if tpath.exists() {
                let prev: Option<Conversation> = read_bounded_json(&tpath).ok().flatten();
                Ok(json!({ "deleted": id, "conversation": prev, "trashed": true }))
            } else {
                Ok(json!({ "deleted": id, "conversation": Value::Null, "trashed": false }))
            }
        }
        "restore" => {
            if args.get("conversation").is_none() {
                if let Some(raw_id) = args.get("id").and_then(Value::as_str) {
                    let id = validate_uuid(raw_id, "conversation")?;
                    let path = path_for(base, &id)?;
                    let tpath = trash_path_for(base, &id)?;
                    let commit = args["commit"].as_bool().unwrap_or(true);
                    let now = now_iso();
                    let extra_messages = match args["messages"].as_array() {
                        Some(items) => parse_stored_messages(items, &now)?,
                        None => Vec::new(),
                    };
                    let new_title = args["title"]
                        .as_str()
                        .map(|s| clean_single_line(s, 80))
                        .filter(|s| !s.is_empty());
                    return match (path.exists(), tpath.exists()) {
                        (false, true) => {
                            let mut conv: Conversation = read_bounded_json(&tpath)?
                                .ok_or_else(|| "This conversation can no longer be restored.".to_string())?;
                            if conv.format != FORMAT || conv.id != id {
                                return Err("Unsupported conversation format.".into());
                            }
                            if !commit {
                                if merge_pending(&mut conv, extra_messages, new_title, &now) {
                                    atomic_json_write(&tpath, &conv)?;
                                }
                                return Ok(json!({ "conversation": conv.summary(), "restored": false, "staged": true }));
                            }
                            if load_all(base)?.len() >= MAX_CONVERSATIONS {
                                return Err("Maximum of 200 saved conversations reached. Delete an older chat first.".into());
                            }
                            if extra_messages.is_empty() && new_title.is_none() {
                                fs::rename(&tpath, &path)
                                    .map_err(|e| format!("Could not restore conversation. {e}"))?;
                                return Ok(json!({ "conversation": conv, "restored": true }));
                            }
                            merge_pending(&mut conv, extra_messages, new_title, &now);
                            save_one(base, &conv)?;
                            let _ = fs::remove_file(&tpath);
                            Ok(json!({ "conversation": conv, "restored": true }))
                        }
                        (true, false) => {
                            let mut conv = load_one(base, &id)?;
                            if (!extra_messages.is_empty() || new_title.is_some())
                                && merge_pending(&mut conv, extra_messages, new_title, &now)
                            {
                                save_one(base, &conv)?;
                            }
                            Ok(json!({ "conversation": conv, "restored": false }))
                        }
                        (true, true) => {
                            Err("This conversation already exists on disk and cannot be overwritten.".into())
                        }
                        (false, false) => {
                            Err("This conversation can no longer be restored.".into())
                        }
                    };
                }
            }
            let raw = args
                .get("conversation")
                .ok_or("No conversation snapshot to restore.")?;
            let mut conv: Conversation = serde_json::from_value(raw.clone())
                .map_err(|_| "Invalid conversation snapshot.".to_string())?;
            if conv.format != FORMAT {
                return Err("Unsupported conversation format.".into());
            }
            conv.id = validate_uuid(&conv.id, "conversation")?;
            let path = path_for(base, &conv.id)?;
            if path.exists() {
                return Err("This conversation already exists on disk and cannot be overwritten.".into());
            }
            if load_all(base)?.len() >= MAX_CONVERSATIONS {
                return Err("Maximum of 200 saved conversations reached. Delete an older chat first.".into());
            }
            let title = clean_single_line(&conv.title, 80);
            conv.title = if title.is_empty() {
                "New chat".into()
            } else {
                title
            };
            conv.production_id = match conv.production_id.as_deref() {
                Some(s) if !s.trim().is_empty() => Some(validate_uuid(s, "production")?),
                _ => None,
            };
            conv.workspace_id = match conv.workspace_id.as_deref() {
                Some(s) if !s.trim().is_empty() => Some(validate_uuid(s, "workspace")?),
                _ => None,
            };
            conv.artifact_ids = conv
                .artifact_ids
                .into_iter()
                .filter(|s| uuid::Uuid::parse_str(s).is_ok())
                .take(32)
                .collect();
            let mut clean_msgs = Vec::new();
            let mut seen_ids = HashSet::new();
            for mut m in conv.messages.into_iter().take(MAX_MESSAGES) {
                if !matches!(m.role.as_str(), "user" | "assistant" | "system") {
                    continue;
                }
                let text = clean_text(&m.text, MAX_MSG_CHARS);
                if text.is_empty() {
                    continue;
                }
                m.id = uuid::Uuid::parse_str(&m.id)
                    .map(|u| u.to_string())
                    .unwrap_or_else(|_| new_id());
                if !seen_ids.insert(m.id.clone()) {
                    continue;
                }
                m.text = text;
                m.engine = m
                    .engine
                    .as_deref()
                    .map(|s| clean_single_line(s, 64))
                    .filter(|s| !s.is_empty());
                m.artifact_id = m
                    .artifact_id
                    .as_deref()
                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                    .map(|u| u.to_string());
                clean_msgs.push(m);
            }
            conv.messages = clean_msgs;
            conv.updated_at = now_iso();
            save_one(base, &conv)?;
            if let Ok(tp) = trash_path_for(base, &conv.id) {
                if tp.exists() {
                    let _ = fs::remove_file(tp);
                }
            }
            Ok(json!({ "conversation": conv }))
        }
        _ => Err("Unknown conversation action.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversations_persist_auto_title_and_search() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(dir.path(), "create", &json!({})).unwrap();
        let id = created["conversation"]["id"].as_str().unwrap().to_owned();
        handle(
            dir.path(),
            "append_message",
            &json!({"id": id, "role": "user", "text": "Build a layered title card for episode one"}),
        )
        .unwrap();
        let loaded = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        assert_eq!(
            loaded["conversation"]["title"],
            "Build a layered title card for episode one"
        );
        let hits = handle(dir.path(), "list", &json!({"query": "title card"})).unwrap();
        assert_eq!(hits["conversations"].as_array().unwrap().len(), 1);
        let miss = handle(dir.path(), "list", &json!({"query": "nonexistent"})).unwrap();
        assert_eq!(miss["conversations"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn conversation_delete_returns_snapshot_and_restore_recovers_it() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(dir.path(), "create", &json!({"title": "Temp Chat"})).unwrap();
        let id = created["conversation"]["id"].as_str().unwrap().to_owned();
        handle(
            dir.path(),
            "append_message",
            &json!({"id": id, "role": "user", "text": "Keep me around for undo"}),
        )
        .unwrap();
        let deleted = handle(dir.path(), "delete", &json!({"id": id})).unwrap();
        assert_eq!(deleted["deleted"], id);
        let snap = deleted["conversation"].clone();
        assert!(handle(dir.path(), "get", &json!({"id": id})).is_err());

        handle(dir.path(), "restore", &json!({"conversation": snap})).unwrap();
        let back = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        assert_eq!(back["conversation"]["title"], "Temp Chat");
        assert_eq!(back["conversation"]["messages"].as_array().unwrap().len(), 1);

        // Once the conversation exists on disk again, restore must refuse to overwrite newer edits.
        handle(
            dir.path(),
            "append_message",
            &json!({"id": id, "role": "assistant", "text": "Newer edit after restore"}),
        )
        .unwrap();
        assert!(handle(dir.path(), "restore", &json!({"conversation": snap})).is_err());
        let intact = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        assert_eq!(intact["conversation"]["messages"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn conversation_create_with_initial_messages_persists_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({
                "title": "Branch · Opening",
                "messages": [
                    { "role": "user", "text": "Draft an opening sequence" },
                    { "role": "assistant", "text": "Start wide on the trail.", "engine": "Local" },
                    { "role": "bogus", "text": "Ignored invalid role" },
                    { "role": "user", "text": "   " }
                ]
            }),
        )
        .unwrap();
        let id = created["conversation"]["id"].as_str().unwrap().to_owned();
        let loaded = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        let msgs = loaded["conversation"]["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[0]["text"], "Draft an opening sequence");
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["text"], "Start wide on the trail.");
        assert_eq!(msgs[1]["engine"], "Local");

        let listed = handle(dir.path(), "list", &json!({})).unwrap();
        let row = listed["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap();
        assert_eq!(row["title"], "Branch · Opening");
        assert_eq!(row["message_count"], 2);
        assert_eq!(row["preview"], "Start wide on the trail.");

        // Default "New chat" title auto-titles from the first valid user message.
        let auto = handle(
            dir.path(),
            "create",
            &json!({
                "messages": [
                    { "role": "assistant", "text": "System greeting" },
                    { "role": "user", "text": "Plan the night shoot lighting" }
                ]
            }),
        )
        .unwrap();
        assert_eq!(auto["conversation"]["title"], "Plan the night shoot lighting");
    }

    #[test]
    fn conversation_append_messages_batches_and_caps_at_max_messages() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(dir.path(), "create", &json!({})).unwrap();
        let id = created["conversation"]["id"].as_str().unwrap().to_owned();

        // Empty or invalid-only batch must be rejected.
        assert!(handle(
            dir.path(),
            "append_messages",
            &json!({"id": id, "messages": [{"role": "invalid", "text": "x"}, {"role": "user", "text": "   "}]})
        )
        .is_err());

        // Batch append auto-titles empty "New chat" from first valid user message and skips invalid rows.
        let batch = handle(
            dir.path(),
            "append_messages",
            &json!({
                "id": id,
                "messages": [
                    {"role": "invalid", "text": "skip"},
                    {"role": "user", "text": "Outline chapter one"},
                    {"role": "assistant", "text": "Three beats: setup, turn, payoff.", "engine": "Local"},
                    {"role": "user", "text": "   "}
                ]
            }),
        )
        .unwrap();
        assert_eq!(batch["appended"], 2);
        assert_eq!(batch["conversation"]["title"], "Outline chapter one");
        assert_eq!(batch["conversation"]["message_count"], 2);

        // Overflowing MAX_MESSAGES preserves only the newest MAX_MESSAGES tail.
        let mut overflow = Vec::new();
        for i in 0..(MAX_MESSAGES + 10) {
            overflow.push(json!({
                "role": if i % 2 == 0 { "user" } else { "assistant" },
                "text": format!("msg-{i}"),
            }));
        }
        let capped = handle(
            dir.path(),
            "append_messages",
            &json!({"id": id, "messages": overflow}),
        )
        .unwrap();
        assert_eq!(capped["appended"], MAX_MESSAGES);
        let loaded = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        let msgs = loaded["conversation"]["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), MAX_MESSAGES);
        assert_eq!(msgs[0]["text"], "msg-10");
        assert_eq!(msgs[MAX_MESSAGES - 1]["text"], format!("msg-{}", MAX_MESSAGES + 9));
    }

    #[test]
    fn conversation_retries_are_idempotent_by_id_and_message_id() {
        let dir = tempfile::tempdir().unwrap();
        let conv_id = new_id();
        let m1 = new_id();
        let m2 = new_id();
        let m3 = new_id();
        let m4 = new_id();
        let ts1 = "2026-12-28T01:02:03Z";
        let ts2 = "2026-12-28T01:02:04Z";

        // Retrying create with same id and message_ids must not duplicate or fail.
        let payload = json!({
            "id": conv_id,
            "title": "Branch · Retry Test",
            "messages": [
                {"message_id": m1, "role": "user", "text": "First prompt", "created_at": ts1},
                {"message_id": m2, "role": "assistant", "text": "First reply", "engine": "Local", "created_at": ts2},
            ]
        });
        handle(dir.path(), "create", &payload).unwrap();
        let retried = handle(dir.path(), "create", &payload).unwrap();
        assert_eq!(retried["conversation"]["messages"].as_array().unwrap().len(), 2);

        // Retrying append_message with same message_id leaves history untouched.
        handle(
            dir.path(),
            "append_message",
            &json!({"id": conv_id, "message_id": m3, "role": "user", "text": "Follow-up"}),
        )
        .unwrap();
        handle(
            dir.path(),
            "append_message",
            &json!({"id": conv_id, "message_id": m3, "role": "user", "text": "Follow-up"}),
        )
        .unwrap();
        let after_single = handle(dir.path(), "get", &json!({"id": conv_id})).unwrap();
        assert_eq!(after_single["conversation"]["messages"].as_array().unwrap().len(), 3);

        // Fill to MAX_MESSAGES and confirm retrying an existing batch causes 0 appends and 0 evictions.
        let mut filler = Vec::new();
        for i in 3..MAX_MESSAGES {
            filler.push(json!({
                "message_id": if i == 3 { m4.clone() } else { new_id() },
                "role": if i % 2 == 0 { "user" } else { "assistant" },
                "text": format!("fill-{i}"),
            }));
        }
        let filled = handle(dir.path(), "append_messages", &json!({"id": conv_id, "messages": filler})).unwrap();
        assert_eq!(filled["appended"], MAX_MESSAGES - 3);
        let dup_batch = handle(
            dir.path(),
            "append_messages",
            &json!({
                "id": conv_id,
                "messages": [
                    {"message_id": m1, "role": "user", "text": "First prompt"},
                    {"message_id": m4, "role": "assistant", "text": "fill-3"},
                ]
            }),
        )
        .unwrap();
        assert_eq!(dup_batch["appended"], 0);
        let intact = handle(dir.path(), "get", &json!({"id": conv_id})).unwrap();
        let msgs = intact["conversation"]["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), MAX_MESSAGES);
        assert_eq!(msgs[0]["id"], m1);

        // Chunked restore preserves exact original ids and created_at timestamps.
        let deleted = handle(dir.path(), "delete", &json!({"id": conv_id})).unwrap();
        let mut snap = deleted["conversation"].clone();
        let all_msgs = snap["messages"].as_array().unwrap().clone();
        let (first_slice, rest_slice) = all_msgs.split_at(2);
        snap["messages"] = Value::Array(first_slice.to_vec());
        handle(dir.path(), "restore", &json!({"conversation": snap})).unwrap();
        let rest_wire: Vec<Value> = rest_slice
            .iter()
            .map(|m| json!({
                "message_id": m["id"],
                "role": m["role"],
                "text": m["text"],
                "engine": m["engine"],
                "artifact_id": m["artifact_id"],
                "meta": m["meta"],
                "created_at": m["created_at"],
            }))
            .collect();
        let restored_tail = handle(dir.path(), "append_messages", &json!({"id": conv_id, "messages": rest_wire})).unwrap();
        assert_eq!(restored_tail["appended"], rest_slice.len());
        let restored = handle(dir.path(), "get", &json!({"id": conv_id})).unwrap();
        let restored_msgs = restored["conversation"]["messages"].as_array().unwrap();
        assert_eq!(restored_msgs.len(), MAX_MESSAGES);
        assert_eq!(restored_msgs[0]["id"], m1);
        assert_eq!(restored_msgs[0]["created_at"], ts1);
        assert_eq!(restored_msgs[1]["id"], m2);
        assert_eq!(restored_msgs[1]["created_at"], ts2);
        assert_eq!(restored_msgs[2]["id"], m3);
    }

    #[test]
    fn conversation_trash_restore_preserves_exact_payload_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let conv_id = new_id();
        let emoji_msg = "🎬".repeat(12_000);
        let array_meta = json!([1, "two", { "three": 3 }]);
        let large_meta = json!({ "blob": "x".repeat(57_000) });

        handle(
            dir.path(),
            "create",
            &json!({
                "id": conv_id,
                "title": "Exact Payload",
                "messages": [
                    { "role": "user", "text": emoji_msg, "meta": array_meta },
                    { "role": "assistant", "text": "With large meta", "engine": "Local", "meta": large_meta },
                ]
            }),
        )
        .unwrap();

        let live_path = path_for(dir.path(), &conv_id).unwrap();
        let original_bytes = fs::read(&live_path).unwrap();

        // Delete moves to trash; retrying delete is idempotent and does not overwrite trash.
        let del1 = handle(dir.path(), "delete", &json!({"id": conv_id})).unwrap();
        assert_eq!(del1["trashed"], true);
        assert!(!live_path.exists());
        let del2 = handle(dir.path(), "delete", &json!({"id": conv_id})).unwrap();
        assert_eq!(del2["trashed"], true);
        assert_eq!(del2["conversation"]["id"], conv_id);

        // Atomic restore by id restores byte-for-byte exact file contents.
        let res1 = handle(dir.path(), "restore", &json!({"id": conv_id})).unwrap();
        assert_eq!(res1["restored"], true);
        let restored_bytes = fs::read(&live_path).unwrap();
        assert_eq!(restored_bytes, original_bytes);

        // Retrying restore after commit is a no-op and preserves newer edits.
        handle(
            dir.path(),
            "append_message",
            &json!({"id": conv_id, "role": "user", "text": "Newer edit"}),
        )
        .unwrap();
        let res2 = handle(dir.path(), "restore", &json!({"id": conv_id})).unwrap();
        assert_eq!(res2["restored"], false);
        assert_eq!(
            handle(dir.path(), "get", &json!({"id": conv_id})).unwrap()["conversation"]["messages"]
                .as_array()
                .unwrap()
                .len(),
            3
        );

        // Having both live and trashed files must refuse overwrite.
        let tpath = trash_path_for(dir.path(), &conv_id).unwrap();
        fs::write(&tpath, &original_bytes).unwrap();
        assert!(handle(dir.path(), "restore", &json!({"id": conv_id})).is_err());

        // Missing both live and trashed files must return an error.
        let missing_id = new_id();
        assert!(handle(dir.path(), "restore", &json!({"id": missing_id})).is_err());
    }

    #[test]
    fn conversation_trash_retains_deleted_old_chat_and_ignores_extra_suffix_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut ids = Vec::new();
        for i in 0..=MAX_TRASH {
            let created = handle(
                dir.path(),
                "create",
                &json!({ "title": format!("Chat {i}") }),
            )
            .unwrap();
            ids.push(created["conversation"]["id"].as_str().unwrap().to_owned());
        }

        // Backdate the 33rd conversation's live file mtime by 24 hours so a naive mtime prune would drop it.
        let old_id = ids.pop().unwrap();
        let old_live_path = path_for(dir.path(), &old_id).unwrap();
        let original_old_bytes = fs::read(&old_live_path).unwrap();
        let old_time = SystemTime::now() - std::time::Duration::from_secs(86_400);
        fs::OpenOptions::new()
            .write(true)
            .open(&old_live_path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        // Place a non-canonical <uuid>.json.json file inside trash; pruning must never delete it.
        let stray_path = trash_dir(dir.path())
            .unwrap()
            .join(format!("{}.json.json", new_id()));
        fs::write(&stray_path, b"keep").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&stray_path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        for id in &ids {
            handle(dir.path(), "delete", &json!({"id": id})).unwrap();
        }
        let del_old = handle(dir.path(), "delete", &json!({"id": old_id})).unwrap();
        assert_eq!(del_old["trashed"], true);
        let old_tpath = trash_path_for(dir.path(), &old_id).unwrap();
        assert!(old_tpath.exists(), "Just-deleted old conversation must remain in trash");
        assert!(stray_path.exists(), "Stray <uuid>.json.json file must not be pruned");

        let restored = handle(dir.path(), "restore", &json!({"id": old_id})).unwrap();
        assert_eq!(restored["restored"], true);
        assert_eq!(fs::read(&old_live_path).unwrap(), original_old_bytes);
    }

    #[test]
    fn conversation_atomic_trash_restore_merges_pending_messages_and_title() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({
                "title": "Original Title",
                "messages": [
                    { "role": "user", "text": "Base question" }
                ]
            }),
        )
        .unwrap();
        let id = created["conversation"]["id"].as_str().unwrap().to_owned();
        handle(dir.path(), "delete", &json!({"id": id})).unwrap();

        let m_staged = new_id();
        let m_final = new_id();

        // Stage first chunk in trash (commit: false): live get/list must still exclude the chat.
        let staged = handle(
            dir.path(),
            "restore",
            &json!({
                "id": id,
                "commit": false,
                "messages": [
                    { "message_id": m_staged, "role": "assistant", "text": "Staged reply", "engine": "Local" }
                ]
            }),
        )
        .unwrap();
        assert_eq!(staged["restored"], false);
        assert_eq!(staged["staged"], true);
        assert!(handle(dir.path(), "get", &json!({"id": id})).is_err());
        assert_eq!(
            handle(dir.path(), "list", &json!({})).unwrap()["conversations"]
                .as_array()
                .unwrap()
                .len(),
            0
        );

        // Final commit atomically creates live file with staged + final messages (deduped) + title and removes trash.
        let committed = handle(
            dir.path(),
            "restore",
            &json!({
                "id": id,
                "commit": true,
                "title": "Updated Title",
                "messages": [
                    { "message_id": m_staged, "role": "assistant", "text": "Staged reply", "engine": "Local" },
                    { "message_id": m_final, "role": "user", "text": "Final follow-up" }
                ]
            }),
        )
        .unwrap();
        assert_eq!(committed["restored"], true);
        assert!(!trash_path_for(dir.path(), &id).unwrap().exists());

        let live = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        assert_eq!(live["conversation"]["title"], "Updated Title");
        let msgs = live["conversation"]["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["text"], "Base question");
        assert_eq!(msgs[1]["text"], "Staged reply");
        assert_eq!(msgs[2]["text"], "Final follow-up");

        // Retrying the same commit payload after completion is idempotent with zero duplicates.
        let retried = handle(
            dir.path(),
            "restore",
            &json!({
                "id": id,
                "commit": true,
                "title": "Updated Title",
                "messages": [
                    { "message_id": m_staged, "role": "assistant", "text": "Staged reply", "engine": "Local" },
                    { "message_id": m_final, "role": "user", "text": "Final follow-up" }
                ]
            }),
        )
        .unwrap();
        assert_eq!(retried["restored"], false);
        assert_eq!(
            handle(dir.path(), "get", &json!({"id": id})).unwrap()["conversation"]["messages"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }
}
