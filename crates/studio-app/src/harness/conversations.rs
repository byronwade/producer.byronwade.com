//! Persistent conversation storage linked to Productions, Workspaces, and
//! open Artifacts. Stored locally under `conversations/<uuid>.json`.

use super::{
    atomic_json_write, clean_single_line, clean_text, new_id, now_iso, optional_uuid,
    read_bounded_json, safe_child_file, safe_dir, validate_uuid, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path};

const FORMAT: &str = "producer-conversation/1";
const MAX_CONVERSATIONS: usize = 200;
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

fn load_all(base: &Path) -> StudioResult<Vec<Conversation>> {
    let folder = dir(base)?;
    let mut rows = Vec::new();
    for entry in fs::read_dir(&folder)
        .map_err(|e| format!("Could not read conversations. {e}"))?
        .filter_map(Result::ok)
        .take(MAX_CONVERSATIONS * 2)
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") {
            continue;
        }
        let stem = name.trim_end_matches(".json");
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
        messages.push(StoredMessage {
            id: m["message_id"]
                .as_str()
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
                .map(|u| u.to_string())
                .unwrap_or_else(new_id),
            role: role.into(),
            text,
            engine: m["engine"]
                .as_str()
                .map(|s| clean_single_line(s, 64))
                .filter(|s| !s.is_empty()),
            artifact_id: optional_uuid(&m["artifact_id"], "artifact")?,
            meta: m.get("meta").cloned().unwrap_or_else(|| json!({})),
            created_at: now.to_owned(),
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
            if role == "user" && conv.messages.is_empty() && conv.title == "New chat" {
                conv.title = auto_title(&text);
            }
            let message = StoredMessage {
                id: args["message_id"]
                    .as_str()
                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                    .map(|u| u.to_string())
                    .unwrap_or_else(new_id),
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
            if conv.messages.is_empty() && conv.title == "New chat" {
                if let Some(first_user) = added.iter().find(|m| m.role == "user") {
                    conv.title = auto_title(&first_user.text);
                }
            }
            let appended = added.len();
            conv.messages.extend(added);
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
            let prev: Option<Conversation> = read_bounded_json(&path).ok().flatten();
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("Could not delete conversation. {e}"))?;
            }
            Ok(json!({ "deleted": id, "conversation": prev }))
        }
        "restore" => {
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
}
