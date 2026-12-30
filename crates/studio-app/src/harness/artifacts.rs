//! Dynamic Artifact Runtime: typed catalog for all 23 creative artifact kinds,
//! versioned persistent artifact documents, bounded undo/restore history, and
//! saved Workspace Arrangements.

use super::{
    atomic_json_write, clean_single_line, log_event, new_id, now_iso, optional_uuid,
    read_bounded_json, safe_child_file, safe_dir, validate_uuid, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::Path};

const FORMAT: &str = "producer-artifact/1";
const MAX_ARTIFACTS: usize = 512;
const MAX_VERSIONS: usize = 30;
const MAX_ARRANGEMENTS: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceRef {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactSnapshot {
    pub version: u32,
    #[serde(default)]
    pub title: Option<String>,
    pub summary: String,
    pub updated_by: String,
    pub updated_at: String,
    pub state: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactDocument {
    pub format: String,
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub production_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub version: u32,
    #[serde(default)]
    pub versions: Vec<ArtifactSnapshot>,
    #[serde(default)]
    pub source_refs: Vec<SourceRef>,
    pub state: Value,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

impl ArtifactDocument {
    fn summary(&self) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "title": self.title,
            "production_id": self.production_id,
            "workspace_id": self.workspace_id,
            "version": self.version,
            "history_count": self.versions.len(),
            "source_ref_count": self.source_refs.len(),
            "created_by": self.created_by,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrangementTab {
    pub kind: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceArrangement {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tabs: Vec<ArrangementTab>,
    #[serde(default)]
    pub primary: Option<ArrangementTab>,
    #[serde(default)]
    pub secondary: Option<ArrangementTab>,
    #[serde(default)]
    pub split_ratio: f64,
    #[serde(default)]
    pub chat_open: bool,
    pub updated_at: String,
}

pub(crate) fn catalog_entries() -> Vec<Value> {
    vec![
        json!({"kind":"video_timeline","label":"Video timeline","category":"Edit","engine":"producer-movie","studio_room":"edit","editor":"native","supports_split":true,"supports_detach":false,"accepts":["footage","audio","image","animation","render"]}),
        json!({"kind":"scene_canvas","label":"Scene canvas","category":"Live & Layout","engine":"obs-scene-designer","studio_room":"design","editor":"native","supports_split":true,"supports_detach":false,"accepts":["footage","image","illustration","vector","audio","render"]}),
        json!({"kind":"image_canvas","label":"Image canvas","category":"Illustration","engine":"harness-layers","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["image","illustration","vector","texture"]}),
        json!({"kind":"vector_illustration","label":"Vector illustration","category":"Illustration","engine":"harness-layers","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["vector","illustration","image","font"]}),
        json!({"kind":"scene_3d","label":"3D scene","category":"Spatial & 3D","engine":"shot-desk-threejs","studio_room":"edit","editor":"native-animation","supports_split":true,"supports_detach":false,"accepts":["model_3d","material","texture","animation"]}),
        json!({"kind":"animation_editor","label":"Animation editor","category":"Animation","engine":"shot-desk-rigs","studio_room":"edit","editor":"native-animation","supports_split":true,"supports_detach":false,"accepts":["character","rig","animation","audio","model_3d"]}),
        json!({"kind":"storyboard","label":"Storyboard","category":"Preproduction","engine":"harness-storyboard","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["image","illustration","script","footage"]}),
        json!({"kind":"script_document","label":"Script document","category":"Preproduction","engine":"harness-script","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["script","storyboard"]}),
        json!({"kind":"shot_list","label":"Shot list","category":"Preproduction","engine":"harness-shotlist","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["script","storyboard","footage"]}),
        json!({"kind":"live_production","label":"Live production","category":"Live","engine":"libobs-switcher","studio_room":"live","editor":"native","supports_split":true,"supports_detach":true,"detach_panel":"live","accepts":["footage","audio","illustration","render"]}),
        json!({"kind":"audio_mixer","label":"Audio mixer","category":"Audio","engine":"wasapi-mixer","studio_room":"audio","editor":"native","supports_split":true,"supports_detach":false,"accepts":["audio","preset"]}),
        json!({"kind":"node_graph","label":"Node graph","category":"Compositing","engine":"harness-nodegraph","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["footage","image","lut","effect","render"]}),
        json!({"kind":"color_grading","label":"Color grading","category":"Color","engine":"producer-grade","studio_room":"color","editor":"native","supports_split":true,"supports_detach":true,"detach_panel":"color","accepts":["footage","lut","image"]}),
        json!({"kind":"compositing_env","label":"Compositing view","category":"Compositing","engine":"harness-nodegraph","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["footage","image","illustration","vector","effect"]}),
        json!({"kind":"camera_control","label":"Camera control","category":"Studio","engine":"producer-devices","studio_room":"inputs","editor":"native","supports_split":true,"supports_detach":true,"detach_panel":"devices","accepts":["footage"]}),
        json!({"kind":"lighting_env","label":"Lighting environment","category":"Studio","engine":"studio-lighting","studio_room":"design","editor":"native","supports_split":true,"supports_detach":false,"accepts":["preset"]}),
        json!({"kind":"render_preview","label":"Render preview","category":"Delivery","engine":"producer-deliver","studio_room":"deliver","editor":"native","supports_split":true,"supports_detach":true,"detach_panel":"outputs","accepts":["render","footage","audio"]}),
        json!({"kind":"production_schedule","label":"Production schedule","category":"Preproduction","engine":"harness-schedule","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["script","shot_list"]}),
        json!({"kind":"review_interface","label":"Review notes","category":"Review","engine":"harness-review","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["render","footage","storyboard","illustration"]}),
        json!({"kind":"asset_browser","label":"Asset browser","category":"Library","engine":"harness-library","studio_room":null,"editor":"hub-library","supports_split":true,"supports_detach":false,"accepts":[]}),
        json!({"kind":"performance_dashboard","label":"Performance dashboard","category":"Diagnostics","engine":"harness-telemetry","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":[]}),
        json!({"kind":"browser_session","label":"Reference browser","category":"Research","engine":"harness-browser","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":[]}),
        json!({"kind":"video_scopes","label":"Video scopes","category":"Color","engine":"harness-scopes","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["footage","render"]}),
        json!({"kind":"ai_workflow","label":"AI workflow","category":"Workflows","engine":"harness-workflow","studio_room":null,"editor":"harness","supports_split":true,"supports_detach":false,"accepts":["model_3d","script","storyboard","image"]}),
    ]
}

pub(crate) fn is_known_kind(kind: &str) -> bool {
    catalog_entries()
        .iter()
        .any(|e| e["kind"].as_str() == Some(kind))
}

pub(crate) fn default_state(kind: &str, title: &str) -> Value {
    match kind {
        "image_canvas" | "vector_illustration" => json!({
            "width": 1280,
            "height": 720,
            "background": "#16181d",
            "layers": [
                {"id": new_id(), "name": "Background plate", "type": "rect", "x": 80, "y": 80, "w": 1120, "h": 560, "fill": "#22262e", "stroke": "#3c4352", "strokeWidth": 2, "opacity": 1.0, "visible": true, "locked": false, "rx": 18},
                {"id": new_id(), "name": "Accent ring", "type": "ellipse", "x": 920, "y": 180, "w": 200, "h": 200, "fill": "#ffc284", "stroke": "#ffffff", "strokeWidth": 0, "opacity": 0.9, "visible": true, "locked": false},
                {"id": new_id(), "name": "Title", "type": "text", "x": 140, "y": 330, "w": 720, "h": 96, "text": title, "fill": "#f7f4ee", "fontSize": 56, "fontWeight": 600, "opacity": 1.0, "visible": true, "locked": false}
            ]
        }),
        "script_document" => json!({"direction": "", "scenes": []}),
        "storyboard" => json!({
            "frames": [
                {"id": new_id(), "number": 1, "title": "Establishing wide", "description": "Set the space and key light before moving closer.", "camera": "24mm · Wide", "duration_s": 4, "color": "#2b3648"},
                {"id": new_id(), "number": 2, "title": "Medium subject", "description": "Bring focus to the speaker or hero object.", "camera": "50mm · Medium", "duration_s": 5, "color": "#3d2f28"}
            ]
        }),
        "shot_list" => json!({
            "shots": [
                {"id": new_id(), "code": "01A", "description": "Opening wide shot", "lens": "24mm", "camera": "Cam A", "lighting": "Soft key", "status": "Planned"}
            ]
        }),
        "production_schedule" => json!({
            "items": [
                {"id": new_id(), "day": "Day 1", "time": "09:00", "title": "Camera & lighting check", "owner": "Crew", "status": "Scheduled"},
                {"id": new_id(), "day": "Day 1", "time": "10:00", "title": "Principal recording", "owner": "Director", "status": "Scheduled"}
            ]
        }),
        "node_graph" | "compositing_env" => json!({
            "nodes": [
                {"id": "n-in", "title": "Source media", "kind": "input", "x": 60, "y": 140, "enabled": true, "params": {"source": "Active clip"}},
                {"id": "n-grade", "title": "Primary grade", "kind": "color", "x": 320, "y": 140, "enabled": true, "params": {"exposure": 0.0, "contrast": 0.1}},
                {"id": "n-out", "title": "Master output", "kind": "output", "x": 580, "y": 140, "enabled": true, "params": {"format": "Rec.709"}}
            ],
            "edges": [
                {"from": "n-in", "to": "n-grade"},
                {"from": "n-grade", "to": "n-out"}
            ]
        }),
        "review_interface" => json!({
            "notes": [
                {"id": new_id(), "timecode": "00:00:04", "author": "Director", "text": "Hold the opening frame a half-second longer before cutting.", "status": "open"}
            ]
        }),
        "browser_session" => json!({
            "note": "External pages are kept out of the sandboxed desktop WebView by default CSP. Use this board to store approved local reference links and creative notes.",
            "bookmarks": []
        }),
        "ai_workflow" => json!({
            "workflow_id": "cinematic-3d-studio"
        }),
        _ => json!({}),
    }
}

fn dir(base: &Path) -> StudioResult<std::path::PathBuf> {
    safe_dir(base, "artifacts")
}

fn path_for(base: &Path, id: &str) -> StudioResult<std::path::PathBuf> {
    let valid = validate_uuid(id, "artifact")?;
    safe_child_file(&dir(base)?, &format!("{valid}.json"))
}

fn arrangements_path(base: &Path) -> StudioResult<std::path::PathBuf> {
    safe_child_file(&dir(base)?, "arrangements.json")
}

fn load_all(base: &Path) -> StudioResult<Vec<ArtifactDocument>> {
    let folder = dir(base)?;
    let mut rows = Vec::new();
    for entry in fs::read_dir(&folder)
        .map_err(|e| format!("Could not read artifacts. {e}"))?
        .filter_map(Result::ok)
        .take(MAX_ARTIFACTS * 2)
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") || name == "arrangements.json" || name == "registry.json" {
            continue;
        }
        let stem = name.trim_end_matches(".json");
        if uuid::Uuid::parse_str(stem).is_err() {
            continue;
        }
        let Ok(path) = safe_child_file(&folder, &name) else {
            continue;
        };
        if let Ok(Some(doc)) = read_bounded_json::<ArtifactDocument>(&path) {
            if doc.format == FORMAT {
                rows.push(doc);
            }
        }
    }
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows)
}

fn load_one(base: &Path, id: &str) -> StudioResult<ArtifactDocument> {
    let path = path_for(base, id)?;
    let doc: ArtifactDocument = read_bounded_json(&path)?
        .ok_or_else(|| "This artifact no longer exists.".to_string())?;
    if doc.format != FORMAT {
        return Err("Unsupported artifact format.".into());
    }
    Ok(doc)
}

fn save_one(base: &Path, doc: &ArtifactDocument) -> StudioResult<()> {
    let path = path_for(base, &doc.id)?;
    atomic_json_write(&path, doc)
}

fn write_registry(base: &Path, docs: &[ArtifactDocument]) -> StudioResult<()> {
    let reg = safe_child_file(&dir(base)?, "registry.json")?;
    let summaries: Vec<Value> = docs.iter().map(ArtifactDocument::summary).collect();
    atomic_json_write(&reg, &json!({ "format": "producer-artifact-registry/1", "updated_at": now_iso(), "artifacts": summaries }))
}

fn load_arrangements(base: &Path) -> StudioResult<Vec<WorkspaceArrangement>> {
    let path = arrangements_path(base)?;
    let rows: Option<Vec<WorkspaceArrangement>> = read_bounded_json(&path)?;
    Ok(rows.unwrap_or_default())
}

fn validate_state_bounds(state: &Value) -> StudioResult<()> {
    if !state.is_object() {
        return Err("Artifact state must be an object.".into());
    }
    if let Some(layers) = state["layers"].as_array() {
        if layers.len() > 256 {
            return Err("Too many layers (maximum 256).".into());
        }
    }
    if let Some(nodes) = state["nodes"].as_array() {
        if nodes.len() > 200 {
            return Err("Too many nodes (maximum 200).".into());
        }
    }
    if let Some(scenes) = state["scenes"].as_array() {
        if scenes.len() > 300 {
            return Err("Too many script scenes (maximum 300).".into());
        }
    }
    Ok(())
}

fn check_expected_version(doc: &ArtifactDocument, args: &Value) -> StudioResult<()> {
    if let Some(expected_val) = args.get("expected_version").filter(|v| !v.is_null()) {
        let expected = expected_val
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or("Invalid expected artifact version.")?;
        if doc.version != expected {
            return Err(format!(
                "Artifact changed while saving (expected v{expected}, current v{}). Reload or retry.",
                doc.version
            ));
        }
    }
    Ok(())
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    with_io_lock(|| match action {
        "catalog" => Ok(json!({ "kinds": catalog_entries() })),
        "list" => {
            let prod = optional_uuid(&args["production_id"], "production")?;
            let kind = args["kind"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let query = args["query"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let rows: Vec<Value> = load_all(base)?
                .into_iter()
                .filter(|a| prod.as_ref().is_none_or(|p| a.production_id.as_ref() == Some(p)))
                .filter(|a| kind.is_none_or(|k| a.kind == k))
                .filter(|a| {
                    query.is_empty()
                        || a.title.to_lowercase().contains(&query)
                        || a.kind.to_lowercase().contains(&query)
                })
                .map(|a| a.summary())
                .collect();
            Ok(json!({ "artifacts": rows }))
        }
        "get" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "artifact")?;
            Ok(json!({ "artifact": load_one(base, &id)? }))
        }
        "create" => {
            let mut all = load_all(base)?;
            if all.len() >= MAX_ARTIFACTS {
                return Err("Maximum of 512 artifacts reached.".into());
            }
            let kind = args["kind"].as_str().unwrap_or("").trim();
            if !is_known_kind(kind) {
                return Err("Unknown artifact type.".into());
            }
            let fallback_title = catalog_entries()
                .into_iter()
                .find(|e| e["kind"] == kind)
                .and_then(|e| e["label"].as_str().map(str::to_owned))
                .unwrap_or_else(|| "Untitled artifact".into());
            let title = clean_single_line(args["title"].as_str().unwrap_or(&fallback_title), 100);
            let title = if title.is_empty() {
                fallback_title
            } else {
                title
            };
            let state = match args.get("state") {
                Some(s) if s.is_object() => {
                    validate_state_bounds(s)?;
                    s.clone()
                }
                _ => default_state(kind, &title),
            };
            let now = now_iso();
            let created_by = clean_single_line(args["created_by"].as_str().unwrap_or("user"), 32);
            let source_refs: Vec<SourceRef> = args["source_refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    let id = clean_single_line(r["id"].as_str()?, 80);
                    let rkind = clean_single_line(r["kind"].as_str().unwrap_or("asset"), 32);
                    let label = clean_single_line(r["label"].as_str().unwrap_or(""), 100);
                    if id.is_empty() {
                        None
                    } else {
                        Some(SourceRef {
                            id,
                            kind: rkind,
                            label,
                        })
                    }
                })
                .take(100)
                .collect();
            let doc = ArtifactDocument {
                format: FORMAT.into(),
                id: new_id(),
                kind: kind.into(),
                title: title.clone(),
                production_id: optional_uuid(&args["production_id"], "production")?,
                workspace_id: optional_uuid(&args["workspace_id"], "workspace")?,
                version: 1,
                versions: vec![ArtifactSnapshot {
                    version: 1,
                    title: Some(title.clone()),
                    summary: "Initial version".into(),
                    updated_by: created_by.clone(),
                    updated_at: now.clone(),
                    state: state.clone(),
                }],
                source_refs,
                state,
                created_by,
                created_at: now.clone(),
                updated_at: now,
            };
            save_one(base, &doc)?;
            all.insert(0, doc.clone());
            let _ = write_registry(base, &all);
            log_event(
                base,
                "artifact",
                format!("Created {} “{title}”", doc.kind.replace('_', " ")),
                doc.production_id.as_deref(),
                doc.workspace_id.as_deref(),
                Some(&doc.id),
            );
            Ok(json!({ "artifact": doc }))
        }
        // Render receipts belong to a stable scene, independent of the script's
        // undo stack. Re-read under the same IO lock as edits to avoid losing
        // either side of a concurrent render and edit.
        "link_take" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "artifact")?;
            let scene = validate_uuid(args["scene_id"].as_str().unwrap_or(""), "scene")?;
            let take = validate_uuid(args["take_id"].as_str().unwrap_or(""), "take")?;
            let mut doc = load_one(base, &id)?;
            if doc.kind != "script_document"
                || doc.production_id != optional_uuid(&args["production_id"], "production")?
                || doc.workspace_id != optional_uuid(&args["workspace_id"], "workspace")?
                || !doc.state["scenes"].as_array().is_some_and(|rows| {
                    rows.iter().any(|s| s["id"].as_str() == Some(scene.as_str()))
                })
            {
                return Err("The original film or scene is no longer available.".into());
            }
            if let Some(existing) = doc.source_refs.iter().find(|r| r.kind == "film_take" && r.id == take) {
                if existing.label != scene {
                    return Err("This take already belongs to another scene.".into());
                }
            } else {
                if doc.source_refs.len() >= 1200 {
                    return Err("This film has reached its take limit.".into());
                }
                doc.source_refs.push(SourceRef { id: take, kind: "film_take".into(), label: scene });
                save_one(base, &doc)?;
            }
            Ok(json!({ "source_refs": doc.source_refs }))
        }
        "update" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "artifact")?;
            let mut doc = load_one(base, &id)?;
            check_expected_version(&doc, args)?;
            if let Some(last) = doc.versions.last_mut() {
                if last.title.is_none() {
                    last.title = Some(doc.title.clone());
                }
            }
            if let Some(raw) = args.get("title").and_then(Value::as_str) {
                let title = clean_single_line(raw, 100);
                if !title.is_empty() {
                    doc.title = title;
                }
            }
            if let Some(next_state) = args.get("state") {
                validate_state_bounds(next_state)?;
                doc.state = next_state.clone();
            }
            let summary =
                clean_single_line(args["summary"].as_str().unwrap_or("Updated artifact"), 120);
            let updated_by = clean_single_line(args["updated_by"].as_str().unwrap_or("user"), 32);
            let now = now_iso();
            doc.version = doc.version.saturating_add(1);
            doc.updated_at = now.clone();
            doc.versions.push(ArtifactSnapshot {
                version: doc.version,
                title: Some(doc.title.clone()),
                summary,
                updated_by,
                updated_at: now,
                state: doc.state.clone(),
            });
            if doc.versions.len() > MAX_VERSIONS {
                let drop_n = doc.versions.len() - MAX_VERSIONS;
                doc.versions.drain(..drop_n);
            }
            save_one(base, &doc)?;
            Ok(json!({ "artifact": doc }))
        }
        "undo" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "artifact")?;
            let mut doc = load_one(base, &id)?;
            check_expected_version(&doc, args)?;
            if doc.versions.len() < 2 {
                return Err("Nothing to undo in this artifact.".into());
            }
            doc.versions.pop();
            let prev = doc.versions.last().unwrap().clone();
            if let Some(title) = prev.title.filter(|t| !t.trim().is_empty()) {
                doc.title = title;
            }
            doc.state = prev.state;
            doc.version = doc.version.saturating_add(1);
            doc.updated_at = now_iso();
            save_one(base, &doc)?;
            Ok(json!({ "artifact": doc }))
        }
        "restore_version" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "artifact")?;
            let target = args["version"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("Choose a version to restore.")?;
            let mut doc = load_one(base, &id)?;
            check_expected_version(&doc, args)?;
            let snap = doc
                .versions
                .iter()
                .find(|v| v.version == target)
                .cloned()
                .ok_or_else(|| "That version is no longer available.".to_string())?;
            let now = now_iso();
            doc.version = doc.version.saturating_add(1);
            if let Some(title) = snap.title.filter(|t| !t.trim().is_empty()) {
                doc.title = title;
            }
            doc.state = snap.state;
            doc.updated_at = now.clone();
            doc.versions.push(ArtifactSnapshot {
                version: doc.version,
                title: Some(doc.title.clone()),
                summary: format!("Restored v{target}"),
                updated_by: "user".into(),
                updated_at: now,
                state: doc.state.clone(),
            });
            if doc.versions.len() > MAX_VERSIONS {
                let drop_n = doc.versions.len() - MAX_VERSIONS;
                doc.versions.drain(..drop_n);
            }
            save_one(base, &doc)?;
            Ok(json!({ "artifact": doc }))
        }
        "delete" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "artifact")?;
            let path = path_for(base, &id)?;
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("Could not delete artifact. {e}"))?;
            }
            let remaining = load_all(base)?;
            let _ = write_registry(base, &remaining);
            Ok(json!({ "deleted": id }))
        }
        "list_arrangements" => {
            Ok(json!({ "arrangements": load_arrangements(base)? }))
        }
        "save_arrangement" => {
            let name = clean_single_line(args["name"].as_str().unwrap_or(""), 64);
            if name.is_empty() {
                return Err("Give this layout arrangement a name.".into());
            }
            let mut list = load_arrangements(base)?;
            let parse_tab = |v: &Value| -> Option<ArrangementTab> {
                let kind = clean_single_line(v["kind"].as_str()?, 48);
                if kind.is_empty() {
                    return None;
                }
                let id = v["id"]
                    .as_str()
                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                    .map(|u| u.to_string());
                let title = v["title"]
                    .as_str()
                    .map(|s| clean_single_line(s, 80))
                    .filter(|s| !s.is_empty());
                Some(ArrangementTab { kind, id, title })
            };
            let tabs: Vec<ArrangementTab> = args["tabs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(parse_tab)
                .take(16)
                .collect();
            let ratio = args["split_ratio"]
                .as_f64()
                .filter(|r| r.is_finite())
                .unwrap_or(0.5)
                .clamp(0.25, 0.75);
            let existing_pos = list
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(&name));
            let arrangement = WorkspaceArrangement {
                id: existing_pos
                    .map(|i| list[i].id.clone())
                    .unwrap_or_else(new_id),
                name,
                tabs,
                primary: args.get("primary").and_then(parse_tab),
                secondary: args.get("secondary").and_then(parse_tab),
                split_ratio: ratio,
                chat_open: args["chat_open"].as_bool().unwrap_or(true),
                updated_at: now_iso(),
            };
            if let Some(i) = existing_pos {
                list[i] = arrangement.clone();
            } else {
                if list.len() >= MAX_ARRANGEMENTS {
                    return Err("Maximum of 32 saved arrangements reached.".into());
                }
                list.insert(0, arrangement.clone());
            }
            atomic_json_write(&arrangements_path(base)?, &list)?;
            Ok(json!({ "arrangement": arrangement, "arrangements": list }))
        }
        "delete_arrangement" => {
            let id = validate_uuid(args["id"].as_str().unwrap_or(""), "arrangement")?;
            let mut list = load_arrangements(base)?;
            list.retain(|a| a.id != id);
            atomic_json_write(&arrangements_path(base)?, &list)?;
            Ok(json!({ "arrangements": list }))
        }
        _ => Err("Unknown artifact action.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_all_required_artifact_kinds() {
        let kinds: Vec<_> = catalog_entries()
            .into_iter()
            .filter_map(|e| e["kind"].as_str().map(str::to_owned))
            .collect();
        for required in [
            "video_timeline",
            "image_canvas",
            "vector_illustration",
            "scene_3d",
            "animation_editor",
            "storyboard",
            "script_document",
            "shot_list",
            "live_production",
            "audio_mixer",
            "node_graph",
            "color_grading",
            "compositing_env",
            "camera_control",
            "lighting_env",
            "render_preview",
            "production_schedule",
            "review_interface",
            "asset_browser",
            "performance_dashboard",
            "browser_session",
            "video_scopes",
            "ai_workflow",
        ] {
            assert!(kinds.contains(&required.to_string()), "missing {required}");
        }
    }

    #[test]
    fn film_takes_are_idempotent_scoped_and_independent_of_undo() {
        let dir = tempfile::tempdir().unwrap();
        let project = new_id();
        let workspace = new_id();
        let scene = new_id();
        let other = new_id();
        let created = handle(dir.path(), "create", &json!({
            "kind":"script_document","production_id":project,"workspace_id":workspace,
            "state":{"scenes":[{"id":scene,"action":"A light flickers."},{"id":other}]}
        })).unwrap();
        let id = &created["artifact"]["id"];
        let link = json!({"id":id, "take_id":new_id(), "scene_id":scene,
                         "production_id":project, "workspace_id":workspace});
        for key in ["scene_id", "production_id", "workspace_id", "take_id"] {
            let mut wrong = link.clone();
            wrong[key] = if key == "take_id" { json!("../file") } else { json!(new_id()) };
            assert!(handle(dir.path(), "link_take", &wrong).is_err());
        }
        handle(dir.path(), "update", &json!({"id":id,"title":"Edit","expected_version":1})).unwrap();
        for _ in 0..2 {
            let result = handle(dir.path(), "link_take", &link).unwrap();
            assert_eq!(result["source_refs"].as_array().unwrap().len(), 1);
        }
        let mut reassigned = link.clone();
        reassigned["scene_id"] = json!(other);
        assert!(handle(dir.path(), "link_take", &reassigned).is_err());
        let undo = handle(dir.path(),"undo",&json!({"id":id,"expected_version":2})).unwrap();
        assert_eq!(undo["artifact"]["source_refs"][0]["id"],link["take_id"]);
        assert_eq!(undo["artifact"]["state"]["scenes"][0]["action"],"A light flickers.");
    }

    #[test]
    fn artifact_versions_undo_and_arrangements_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({"kind": "vector_illustration", "title": "Opening Card"}),
        )
        .unwrap();
        let id = created["artifact"]["id"].as_str().unwrap().to_owned();
        let mut next = created["artifact"]["state"].clone();
        next["background"] = json!("#000000");
        let updated = handle(
            dir.path(),
            "update",
            &json!({"id": id, "state": next, "summary": "Darker canvas"}),
        )
        .unwrap();
        assert_eq!(updated["artifact"]["version"], 2);
        let undone = handle(dir.path(), "undo", &json!({"id": id})).unwrap();
        assert_eq!(undone["artifact"]["version"], 3);
        assert_eq!(undone["artifact"]["state"]["background"], "#16181d");
        let saved = handle(
            dir.path(),
            "save_arrangement",
            &json!({"name": "Edit + Script", "tabs": [{"kind": "video_timeline"}, {"kind": "script_document"}], "split_ratio": 0.6}),
        )
        .unwrap();
        assert_eq!(saved["arrangements"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn update_rejects_stale_expected_version() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({"kind": "vector_illustration", "title": "Concurrency Card"}),
        )
        .unwrap();
        let id = created["artifact"]["id"].as_str().unwrap().to_owned();
        let mut s1 = created["artifact"]["state"].clone();
        s1["background"] = json!("#111111");
        let v2 = handle(
            dir.path(),
            "update",
            &json!({"id": id, "state": s1, "expected_version": 1}),
        )
        .unwrap();
        assert_eq!(v2["artifact"]["version"], 2);

        let mut stale = created["artifact"]["state"].clone();
        stale["background"] = json!("#999999");
        assert!(handle(
            dir.path(),
            "update",
            &json!({"id": id, "state": stale, "expected_version": 1}),
        )
        .is_err());
        let on_disk = handle(dir.path(), "get", &json!({"id": id})).unwrap();
        assert_eq!(on_disk["artifact"]["version"], 2);
        assert_eq!(on_disk["artifact"]["state"]["background"], "#111111");

        let mut s2 = v2["artifact"]["state"].clone();
        s2["background"] = json!("#222222");
        let v3 = handle(
            dir.path(),
            "update",
            &json!({"id": id, "state": s2, "expected_version": 2}),
        )
        .unwrap();
        assert_eq!(v3["artifact"]["version"], 3);
    }

    #[test]
    fn artifact_undo_and_restore_preserve_title_changes() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({"kind": "vector_illustration", "title": "Opening Card"}),
        )
        .unwrap();
        let id = created["artifact"]["id"].as_str().unwrap().to_owned();
        let renamed = handle(
            dir.path(),
            "update",
            &json!({"id": id, "title": "Closing Card", "summary": "Renamed artifact"}),
        )
        .unwrap();
        assert_eq!(renamed["artifact"]["version"], 2);
        assert_eq!(renamed["artifact"]["title"], "Closing Card");

        let undone = handle(dir.path(), "undo", &json!({"id": id})).unwrap();
        assert_eq!(undone["artifact"]["version"], 3);
        assert_eq!(undone["artifact"]["title"], "Opening Card");

        let renamed_again = handle(
            dir.path(),
            "update",
            &json!({"id": id, "title": "Final Card", "summary": "Renamed again"}),
        )
        .unwrap();
        assert_eq!(renamed_again["artifact"]["version"], 4);
        let restored = handle(
            dir.path(),
            "restore_version",
            &json!({"id": id, "version": 1}),
        )
        .unwrap();
        assert_eq!(restored["artifact"]["version"], 5);
        assert_eq!(restored["artifact"]["title"], "Opening Card");
    }

    #[test]
    fn undo_never_reuses_versions_and_backfills_legacy_title() {
        let dir = tempfile::tempdir().unwrap();
        let created = handle(
            dir.path(),
            "create",
            &json!({"kind": "vector_illustration", "title": "Legacy Title"}),
        )
        .unwrap();
        let id = created["artifact"]["id"].as_str().unwrap().to_owned();

        // Simulate a legacy snapshot written before ArtifactSnapshot.title existed.
        let path = path_for(dir.path(), &id).unwrap();
        let mut legacy: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        legacy["versions"][0].as_object_mut().unwrap().remove("title");
        atomic_json_write(&path, &legacy).unwrap();

        let v2 = handle(
            dir.path(),
            "update",
            &json!({"id": id, "title": "Renamed Legacy", "expected_version": 1}),
        )
        .unwrap();
        assert_eq!(v2["artifact"]["version"], 2);

        // Undo rejects stale expected_version and advances version monotonically to 3.
        assert!(handle(dir.path(), "undo", &json!({"id": id, "expected_version": 1})).is_err());
        let v3 = handle(dir.path(), "undo", &json!({"id": id, "expected_version": 2})).unwrap();
        assert_eq!(v3["artifact"]["version"], 3);
        assert_eq!(v3["artifact"]["title"], "Legacy Title");

        // Stale client holding old v2 cannot overwrite post-undo state.
        assert!(handle(
            dir.path(),
            "update",
            &json!({"id": id, "title": "Stale Overwrite", "expected_version": 2}),
        )
        .is_err());
        let v4 = handle(
            dir.path(),
            "update",
            &json!({"id": id, "title": "Fresh Edit", "expected_version": 3}),
        )
        .unwrap();
        assert_eq!(v4["artifact"]["version"], 4);
        assert!(handle(
            dir.path(),
            "update",
            &json!({"id": id, "title": "Still Stale", "expected_version": 2}),
        )
        .is_err());
    }
}
