//! Persistent AI Workspaces (distinct from Productions) and approval-gated
//! Production Memory.
//!
//! A Workspace spans zero or more Productions and holds persistent instructions,
//! agent definitions, reference items, and memory lines. AI-proposed memory
//! always starts in `draft`; only explicit operator approval allows an entry
//! into `prompt_context`.

use super::{
    atomic_json_write, clean_single_line, clean_text, log_event, new_id, now_iso, optional_uuid,
    read_bounded_json, reject_secrets, safe_child_file, safe_dir, validate_uuid, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path};

const FORMAT: &str = "producer-workspace/1";
const MAX_WORKSPACES: usize = 64;
const MAX_MEMORY: usize = 200;
const MAX_AGENTS: usize = 24;
const MAX_REFS: usize = 100;
const MAX_LINKED_PRODUCTIONS: usize = 128;
const MAX_PROMPT_CHARS: usize = 6_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Draft,
    Approved,
    Rejected,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Style,
    Character,
    Location,
    ColorPalette,
    AudioPref,
    EditorialDecision,
    DeliverySpec,
    Continuity,
    General,
}

impl MemoryKind {
    fn parse(raw: Option<&str>) -> Self {
        match raw.unwrap_or("general") {
            "style" => Self::Style,
            "character" => Self::Character,
            "location" => Self::Location,
            "color_palette" => Self::ColorPalette,
            "audio_pref" => Self::AudioPref,
            "editorial_decision" => Self::EditorialDecision,
            "delivery_spec" => Self::DeliverySpec,
            "continuity" => Self::Continuity,
            _ => Self::General,
        }
    }
    fn label(&self) -> &'static str {
        match self {
            Self::Style => "style",
            Self::Character => "character",
            Self::Location => "location",
            Self::ColorPalette => "color palette",
            Self::AudioPref => "audio preference",
            Self::EditorialDecision => "editorial decision",
            Self::DeliverySpec => "delivery spec",
            Self::Continuity => "continuity",
            Self::General => "general",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub kind: MemoryKind,
    pub text: String,
    pub approval: ApprovalState,
    pub proposed_by: String,
    #[serde(default)]
    pub production_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub revision: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceAgent {
    pub id: String,
    pub name: String,
    pub role: String,
    pub instructions: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceReference {
    pub id: String,
    pub label: String,
    pub kind: String,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workspace {
    pub format: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub linked_productions: Vec<String>,
    #[serde(default)]
    pub agents: Vec<WorkspaceAgent>,
    #[serde(default)]
    pub references: Vec<WorkspaceReference>,
    #[serde(default)]
    pub memory: Vec<MemoryEntry>,
    pub created_at: String,
    pub updated_at: String,
}

impl Workspace {
    fn summary(&self) -> Value {
        let approved = self
            .memory
            .iter()
            .filter(|m| m.approval == ApprovalState::Approved)
            .count();
        let draft = self
            .memory
            .iter()
            .filter(|m| m.approval == ApprovalState::Draft)
            .count();
        json!({
            "id": self.id,
            "name": self.name,
            "description": self.description,
            "has_instructions": !self.instructions.trim().is_empty(),
            "linked_productions": self.linked_productions,
            "agent_count": self.agents.len(),
            "reference_count": self.references.len(),
            "memory_approved": approved,
            "memory_draft": draft,
            "memory_total": self.memory.len(),
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        })
    }
}

fn dir(base: &Path) -> StudioResult<std::path::PathBuf> {
    safe_dir(base, "workspaces")
}

fn path_for(base: &Path, id: &str) -> StudioResult<std::path::PathBuf> {
    let valid = validate_uuid(id, "workspace")?;
    safe_child_file(&dir(base)?, &format!("{valid}.json"))
}

fn load_all(base: &Path) -> StudioResult<Vec<Workspace>> {
    let folder = dir(base)?;
    let mut rows = Vec::new();
    for entry in fs::read_dir(&folder)
        .map_err(|e| format!("Could not read workspaces. {e}"))?
        .filter_map(Result::ok)
        .take(MAX_WORKSPACES * 2)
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
        if let Ok(Some(ws)) = read_bounded_json::<Workspace>(&path) {
            if ws.format == FORMAT {
                rows.push(ws);
            }
        }
    }
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows)
}

fn load_one(base: &Path, id: &str) -> StudioResult<Workspace> {
    let path = path_for(base, id)?;
    let ws: Workspace = read_bounded_json(&path)?
        .ok_or_else(|| "This workspace no longer exists.".to_string())?;
    if ws.format != FORMAT {
        return Err("Unsupported workspace format.".into());
    }
    Ok(ws)
}

fn save_one(base: &Path, ws: &Workspace) -> StudioResult<()> {
    let path = path_for(base, &ws.id)?;
    atomic_json_write(&path, ws)
}

fn sanitize_agents(raw: Option<&Value>) -> StudioResult<Vec<WorkspaceAgent>> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Ok(vec![]);
    };
    if arr.len() > MAX_AGENTS {
        return Err("A workspace can hold at most 24 agents.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let name = clean_single_line(item["name"].as_str().unwrap_or(""), 64);
        let role = clean_single_line(item["role"].as_str().unwrap_or("specialist"), 48);
        let instructions = clean_text(item["instructions"].as_str().unwrap_or(""), 1200);
        if name.is_empty() {
            continue;
        }
        reject_secrets(&name)?;
        reject_secrets(&instructions)?;
        let id = item["id"]
            .as_str()
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(new_id);
        out.push(WorkspaceAgent {
            id,
            name,
            role,
            instructions,
        });
    }
    Ok(out)
}

fn sanitize_refs(raw: Option<&Value>) -> StudioResult<Vec<WorkspaceReference>> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Ok(vec![]);
    };
    if arr.len() > MAX_REFS {
        return Err("A workspace can hold at most 100 references.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let label = clean_single_line(item["label"].as_str().unwrap_or(""), 80);
        if label.is_empty() {
            continue;
        }
        reject_secrets(&label)?;
        let kind = clean_single_line(item["kind"].as_str().unwrap_or("reference"), 32);
        let note = clean_text(item["note"].as_str().unwrap_or(""), 300);
        reject_secrets(&note)?;
        let asset_id = item["asset_id"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| clean_single_line(s, 80));
        let id = item["id"]
            .as_str()
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .map(|u| u.to_string())
            .unwrap_or_else(new_id);
        out.push(WorkspaceReference {
            id,
            label,
            kind,
            asset_id,
            note,
        });
    }
    Ok(out)
}

pub(crate) fn prompt_context_text(base: &Path, id: &str) -> StudioResult<Option<String>> {
    let path = path_for(base, id)?;
    let Some(ws) = read_bounded_json::<Workspace>(&path)? else {
        return Ok(None);
    };
    if ws.format != FORMAT {
        return Ok(None);
    }
    let mut parts = Vec::new();
    parts.push(format!("Active workspace: {}", ws.name));
    if !ws.instructions.trim().is_empty() {
        parts.push(format!("Workspace instructions:\n{}", ws.instructions.trim()));
    }
    let approved: Vec<String> = ws
        .memory
        .iter()
        .filter(|m| m.approval == ApprovalState::Approved)
        .map(|m| format!("- [{}] {}", m.kind.label(), m.text))
        .collect();
    if !approved.is_empty() {
        parts.push(format!(
            "Approved production memory:\n{}",
            approved.join("\n")
        ));
    }
    let mut text = parts.join("\n\n");
    if text.chars().count() > MAX_PROMPT_CHARS {
        text = text.chars().take(MAX_PROMPT_CHARS).collect();
    }
    Ok(Some(text))
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    with_io_lock(|| match action {
        "list" => {
            let rows = load_all(base)?;
            Ok(json!({
                "workspaces": rows.iter().map(Workspace::summary).collect::<Vec<_>>()
            }))
        }
        "get" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let ws = load_one(base, &id)?;
            Ok(json!({ "workspace": ws }))
        }
        "prompt_context" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let text = prompt_context_text(base, &id)?;
            Ok(json!({ "id": id, "context": text }))
        }
        "create" => {
            let existing = load_all(base)?;
            if existing.len() >= MAX_WORKSPACES {
                return Err("Maximum of 64 workspaces reached.".into());
            }
            let name = clean_single_line(args["name"].as_str().unwrap_or(""), 80);
            if name.is_empty() {
                return Err("Give the workspace a name.".into());
            }
            reject_secrets(&name)?;
            let description = clean_text(args["description"].as_str().unwrap_or(""), 400);
            let instructions = clean_text(args["instructions"].as_str().unwrap_or(""), 4000);
            reject_secrets(&description)?;
            reject_secrets(&instructions)?;
            let created_by = clean_single_line(args["created_by"].as_str().unwrap_or("user"), 32);
            let now = now_iso();
            let (ws_instructions, memory) =
                if created_by != "user" && !instructions.trim().is_empty() {
                    let draft_text = clean_single_line(&instructions, 300);
                    let entries = if draft_text.len() >= 4 {
                        vec![MemoryEntry {
                            id: new_id(),
                            kind: MemoryKind::Style,
                            text: draft_text,
                            approval: ApprovalState::Draft,
                            proposed_by: created_by,
                            production_id: None,
                            created_at: now.clone(),
                            updated_at: now.clone(),
                            revision: 1,
                        }]
                    } else {
                        vec![]
                    };
                    (String::new(), entries)
                } else {
                    (instructions, vec![])
                };
            let ws = Workspace {
                format: FORMAT.into(),
                id: new_id(),
                name: name.clone(),
                description,
                instructions: ws_instructions,
                linked_productions: vec![],
                agents: sanitize_agents(args.get("agents"))?,
                references: sanitize_refs(args.get("references"))?,
                memory,
                created_at: now.clone(),
                updated_at: now,
            };
            save_one(base, &ws)?;
            log_event(
                base,
                "workspace",
                format!("Created workspace “{name}”"),
                None,
                Some(&ws.id),
                None,
            );
            Ok(json!({ "workspace": ws }))
        }
        "update" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let mut ws = load_one(base, &id)?;
            if let Some(raw) = args.get("name").and_then(Value::as_str) {
                let name = clean_single_line(raw, 80);
                if name.is_empty() {
                    return Err("Give the workspace a name.".into());
                }
                reject_secrets(&name)?;
                ws.name = name;
            }
            if let Some(raw) = args.get("description").and_then(Value::as_str) {
                let desc = clean_text(raw, 400);
                reject_secrets(&desc)?;
                ws.description = desc;
            }
            if let Some(raw) = args.get("instructions").and_then(Value::as_str) {
                let inst = clean_text(raw, 4000);
                reject_secrets(&inst)?;
                ws.instructions = inst;
            }
            if args.get("agents").is_some() {
                ws.agents = sanitize_agents(args.get("agents"))?;
            }
            if args.get("references").is_some() {
                ws.references = sanitize_refs(args.get("references"))?;
            }
            ws.updated_at = now_iso();
            save_one(base, &ws)?;
            log_event(
                base,
                "workspace",
                format!("Updated workspace “{}”", ws.name),
                None,
                Some(&ws.id),
                None,
            );
            Ok(json!({ "workspace": ws }))
        }
        "delete" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let path = path_for(base, &id)?;
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("Could not remove workspace. {e}"))?;
            }
            log_event(base, "workspace", "Deleted workspace", None, Some(&id), None);
            Ok(json!({ "deleted": id }))
        }
        "link_production" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let prod = validate_uuid(args["production_id"].as_str().unwrap_or(""), "production")?;
            let mut ws = load_one(base, &id)?;
            if !ws.linked_productions.contains(&prod) {
                if ws.linked_productions.len() >= MAX_LINKED_PRODUCTIONS {
                    return Err("This workspace already links the maximum number of productions.".into());
                }
                ws.linked_productions.push(prod.clone());
                ws.updated_at = now_iso();
                save_one(base, &ws)?;
            }
            Ok(json!({ "workspace": ws }))
        }
        "unlink_production" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let prod = validate_uuid(args["production_id"].as_str().unwrap_or(""), "production")?;
            let mut ws = load_one(base, &id)?;
            ws.linked_productions.retain(|p| p != &prod);
            ws.updated_at = now_iso();
            save_one(base, &ws)?;
            Ok(json!({ "workspace": ws }))
        }
        "add_memory" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let mut ws = load_one(base, &id)?;
            if ws.memory.len() >= MAX_MEMORY {
                return Err("This workspace already holds 200 memory entries.".into());
            }
            let text = clean_single_line(args["text"].as_str().unwrap_or(""), 300);
            if text.len() < 4 {
                return Err("Write a clear production memory note.".into());
            }
            reject_secrets(&text)?;
            let proposed_by = clean_single_line(args["proposed_by"].as_str().unwrap_or("user"), 32);
            // AI suggestions must NEVER be automatically treated as approved creative direction.
            let approval = if proposed_by == "user" && args["approved"] == true {
                ApprovalState::Approved
            } else {
                ApprovalState::Draft
            };
            let prod = optional_uuid(&args["production_id"], "production")?;
            let now = now_iso();
            let entry = MemoryEntry {
                id: new_id(),
                kind: MemoryKind::parse(args["kind"].as_str()),
                text,
                approval,
                proposed_by,
                production_id: prod.clone(),
                created_at: now.clone(),
                updated_at: now,
                revision: 1,
            };
            ws.memory.push(entry.clone());
            ws.updated_at = now_iso();
            save_one(base, &ws)?;
            log_event(
                base,
                "memory",
                format!("Added {} memory ({})", entry.kind.label(), if entry.approval == ApprovalState::Approved { "approved" } else { "draft" }),
                prod.as_deref(),
                Some(&ws.id),
                None,
            );
            Ok(json!({ "workspace": ws, "entry": entry }))
        }
        "set_memory_approval" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let mem_id = validate_uuid(args["memory_id"].as_str().unwrap_or(""), "memory entry")?;
            let approval = match args["approval"].as_str() {
                Some("approved") => ApprovalState::Approved,
                Some("rejected") => ApprovalState::Rejected,
                Some("draft") => ApprovalState::Draft,
                _ => return Err("Choose approved, rejected or draft.".into()),
            };
            let mut ws = load_one(base, &id)?;
            let entry = ws
                .memory
                .iter_mut()
                .find(|m| m.id == mem_id)
                .ok_or_else(|| "Memory entry not found.".to_string())?;
            entry.approval = approval.clone();
            if let Some(raw) = args.get("text").and_then(Value::as_str) {
                let text = clean_single_line(raw, 300);
                if text.len() >= 4 {
                    reject_secrets(&text)?;
                    entry.text = text;
                }
            }
            entry.revision = entry.revision.saturating_add(1);
            entry.updated_at = now_iso();
            let updated = entry.clone();
            ws.updated_at = now_iso();
            save_one(base, &ws)?;
            log_event(
                base,
                "memory",
                format!("Marked memory {:?}", approval).to_lowercase(),
                updated.production_id.as_deref(),
                Some(&ws.id),
                None,
            );
            Ok(json!({ "workspace": ws, "entry": updated }))
        }
        "remove_memory" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "workspace")?;
            let mem_id = validate_uuid(args["memory_id"].as_str().unwrap_or(""), "memory entry")?;
            let mut ws = load_one(base, &id)?;
            ws.memory.retain(|m| m.id != mem_id);
            ws.updated_at = now_iso();
            save_one(base, &ws)?;
            Ok(json!({ "workspace": ws }))
        }
        _ => Err("Unknown workspace action.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_memory_starts_draft_and_only_approved_enters_prompt_context() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({
                "name": "Documentary Look",
                "instructions": "Prefer handheld realism and natural skin tones."
            }),
        )
        .unwrap();
        let id = created["workspace"]["id"].as_str().unwrap().to_owned();

        // Even if an AI caller passes approved: true, proposed_by != "user" keeps it draft.
        let draft = handle(
            dir.path(),
            "add_memory",
            &json!({
                "id": id,
                "kind": "color_palette",
                "text": "Deep slate shadows with warm tungsten highlights.",
                "proposed_by": "assistant",
                "approved": true
            }),
        )
        .unwrap();
        let mem_id = draft["entry"]["id"].as_str().unwrap().to_owned();
        assert_eq!(draft["entry"]["approval"], "draft");

        let ctx_before = prompt_context_text(dir.path(), &id).unwrap().unwrap();
        assert!(ctx_before.contains("handheld realism"));
        assert!(!ctx_before.contains("Deep slate shadows"));

        handle(
            dir.path(),
            "set_memory_approval",
            &json!({ "id": id, "memory_id": mem_id, "approval": "approved" }),
        )
        .unwrap();
        let ctx_after = prompt_context_text(dir.path(), &id).unwrap().unwrap();
        assert!(ctx_after.contains("Deep slate shadows"));
    }

    #[test]
    fn workspace_rejects_secrets_and_links_productions() {
        let dir = tempfile::tempdir().unwrap();
        assert!(handle(
            dir.path(),
            "create",
            &json!({"name": "Bad", "instructions": "API key: sk-abcdefghijklmnop"})
        )
        .is_err());
        let ws = handle(dir.path(), "create", &json!({"name": "Series A"})).unwrap();
        let wid = ws["workspace"]["id"].as_str().unwrap();
        let pid = uuid::Uuid::new_v4().to_string();
        let linked = handle(
            dir.path(),
            "link_production",
            &json!({"id": wid, "production_id": pid}),
        )
        .unwrap();
        assert_eq!(linked["workspace"]["linked_productions"], json!([pid]));
    }

    #[test]
    fn workspace_rejects_name_secrets_and_stages_ai_instructions_as_draft() {
        let dir = tempfile::tempdir().unwrap();
        assert!(handle(
            dir.path(),
            "create",
            &json!({"name": "Token sk-abcdefghijklmnop"})
        )
        .is_err());
        let ok = handle(dir.path(), "create", &json!({"name": "Clean Name"})).unwrap();
        let wid = ok["workspace"]["id"].as_str().unwrap().to_owned();
        assert!(handle(
            dir.path(),
            "update",
            &json!({"id": wid, "name": "Key ghp_abcdefghijklmnop"})
        )
        .is_err());

        let ai_ws = handle(
            dir.path(),
            "create",
            &json!({
                "name": "AI Draft WS",
                "instructions": "Always shoot in stark monochrome.",
                "created_by": "assistant"
            }),
        )
        .unwrap();
        let ai_id = ai_ws["workspace"]["id"].as_str().unwrap().to_owned();
        assert_eq!(ai_ws["workspace"]["instructions"], "");
        assert_eq!(ai_ws["workspace"]["memory"].as_array().unwrap().len(), 1);
        assert_eq!(ai_ws["workspace"]["memory"][0]["approval"], "draft");
        let ctx = prompt_context_text(dir.path(), &ai_id).unwrap().unwrap();
        assert!(!ctx.contains("monochrome"));
    }
}
