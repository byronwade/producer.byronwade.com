//! Unified temporal-spatial Creative Scene Graph (`producer-scene-graph/1`).
//!
//! Represents productions, scenes, shots, sequences, timelines, tracks, clips,
//! cameras (with intrinsics & transforms), lights, geometry (with explicit
//! origin classification: `measured`, `reconstructed`, `inferred`, `generated`),
//! materials, textures, characters, rigs, animation curves, drawing layers,
//! vector paths, compositing layers, masks, effects, audio sources, events,
//! and render settings using stable identifiers and undoable deltas.
//!
//! Native 2D and timeline workflows remain native — media is never forced into 3D.

use super::{
    atomic_json_write, clean_single_line, new_id, now_iso, read_bounded_json, safe_child_file,
    safe_dir, validate_uuid, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

const FORMAT: &str = "producer-scene-graph/1";
const MAX_NODES: usize = 4_000;
const MAX_EDGES: usize = 12_000;
const MAX_HISTORY: usize = 50;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GeometryOrigin {
    Measured,
    Reconstructed,
    Inferred,
    Generated,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimeRange {
    pub start_s: f64,
    pub end_s: f64,
    #[serde(default)]
    pub fps_num: Option<u32>,
    #[serde(default)]
    pub fps_den: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpatialTransform {
    #[serde(default)]
    pub position: [f64; 3],
    #[serde(default)]
    pub rotation_deg: [f64; 3],
    #[serde(default = "unit_scale")]
    pub scale: [f64; 3],
}

fn unit_scale() -> [f64; 3] {
    [1.0, 1.0, 1.0]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub time: Option<TimeRange>,
    #[serde(default)]
    pub transform: Option<SpatialTransform>,
    #[serde(default)]
    pub geometry_origin: Option<GeometryOrigin>,
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub metadata: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProvenanceRecord {
    pub node_id: String,
    pub source_ref: String,
    pub operation: String,
    pub origin: String,
    #[serde(default)]
    pub confidence: Option<f32>,
    pub timestamp: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphDelta {
    pub revision: u32,
    pub summary: String,
    pub before_nodes: BTreeMap<String, GraphNode>,
    pub before_edges: Vec<GraphEdge>,
    pub timestamp: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreativeSceneGraph {
    pub format: String,
    pub production_id: String,
    pub revision: u32,
    pub nodes: BTreeMap<String, GraphNode>,
    pub edges: Vec<GraphEdge>,
    #[serde(default)]
    pub provenance: Vec<ProvenanceRecord>,
    #[serde(default)]
    pub history: Vec<GraphDelta>,
    pub updated_at: String,
}

const KNOWN_NODE_KINDS: &[&str] = &[
    "production",
    "scene",
    "shot",
    "sequence",
    "timeline",
    "track",
    "clip",
    "camera",
    "camera_intrinsics",
    "light",
    "geometry",
    "material",
    "texture",
    "object",
    "character",
    "rig",
    "animation_curve",
    "drawing",
    "vector_path",
    "compositing_layer",
    "mask",
    "effect",
    "audio_source",
    "event",
    "metadata",
    "render_settings",
];

fn path_for(base: &Path, production_id: &str) -> StudioResult<std::path::PathBuf> {
    let valid = validate_uuid(production_id, "production")?;
    let folder = safe_dir(base, "harness/scene-graphs")?;
    safe_child_file(&folder, &format!("{valid}.json"))
}

fn load_or_empty(base: &Path, production_id: &str) -> StudioResult<CreativeSceneGraph> {
    let p = path_for(base, production_id)?;
    if let Some(g) = read_bounded_json::<CreativeSceneGraph>(&p)? {
        if g.format == FORMAT {
            return Ok(g);
        }
        return Err("Unsupported scene graph format.".into());
    }
    let pid = validate_uuid(production_id, "production")?;
    let mut nodes = BTreeMap::new();
    nodes.insert(
        format!("prod:{pid}"),
        GraphNode {
            id: format!("prod:{pid}"),
            kind: "production".into(),
            label: "Production root".into(),
            time: None,
            transform: None,
            geometry_origin: None,
            confidence: None,
            source_ref: None,
            metadata: json!({}),
        },
    );
    Ok(CreativeSceneGraph {
        format: FORMAT.into(),
        production_id: pid,
        revision: 0,
        nodes,
        edges: vec![],
        provenance: vec![],
        history: vec![],
        updated_at: now_iso(),
    })
}

fn has_dependency_cycle(edges: &[GraphEdge]) -> bool {
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in edges {
        if matches!(e.relation.as_str(), "parent_of" | "depends_on" | "contains") {
            adj.entry(e.from.as_str()).or_default().push(e.to.as_str());
        }
    }
    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    fn dfs<'a>(
        node: &'a str,
        adj: &BTreeMap<&'a str, Vec<&'a str>>,
        visiting: &mut HashSet<&'a str>,
        visited: &mut HashSet<&'a str>,
    ) -> bool {
        if visited.contains(node) {
            return false;
        }
        if !visiting.insert(node) {
            return true;
        }
        if let Some(nexts) = adj.get(node) {
            for &n in nexts {
                if dfs(n, adj, visiting, visited) {
                    return true;
                }
            }
        }
        visiting.remove(node);
        visited.insert(node);
        false
    }
    let keys: Vec<&str> = adj.keys().copied().collect();
    for k in keys {
        if dfs(k, &adj, &mut visiting, &mut visited) {
            return true;
        }
    }
    false
}

fn validate_graph(g: &CreativeSceneGraph) -> StudioResult<Value> {
    let mut warnings = Vec::new();
    if g.nodes.len() > MAX_NODES {
        return Err("Scene graph exceeds node limit.".into());
    }
    if g.edges.len() > MAX_EDGES {
        return Err("Scene graph exceeds edge limit.".into());
    }
    for node in g.nodes.values() {
        if node.kind == "geometry" && node.geometry_origin.is_none() {
            warnings.push(format!(
                "Geometry node '{}' is missing origin classification (measured/reconstructed/inferred/generated).",
                node.id
            ));
        }
        if let Some(c) = node.confidence {
            if !(0.0..=1.0).contains(&c) {
                return Err(format!("Node '{}' confidence must be between 0 and 1.", node.id));
            }
        }
    }
    for e in &g.edges {
        if !g.nodes.contains_key(&e.from) || !g.nodes.contains_key(&e.to) {
            warnings.push(format!("Edge {} -> {} references a missing node.", e.from, e.to));
        }
    }
    if has_dependency_cycle(&g.edges) {
        return Err("Scene graph contains a cyclic dependency.".into());
    }
    Ok(json!({
        "valid": warnings.is_empty(),
        "node_count": g.nodes.len(),
        "edge_count": g.edges.len(),
        "warnings": warnings,
    }))
}

fn push_history(g: &mut CreativeSceneGraph, summary: String) {
    let delta = GraphDelta {
        revision: g.revision,
        summary,
        before_nodes: g.nodes.clone(),
        before_edges: g.edges.clone(),
        timestamp: now_iso(),
    };
    g.history.push(delta);
    if g.history.len() > MAX_HISTORY {
        let drop_n = g.history.len() - MAX_HISTORY;
        g.history.drain(..drop_n);
    }
}

fn parse_node(val: &Value) -> StudioResult<GraphNode> {
    let kind = clean_single_line(val["kind"].as_str().unwrap_or(""), 40);
    if !KNOWN_NODE_KINDS.contains(&kind.as_str()) {
        return Err(format!("Unsupported scene graph node kind: {kind}"));
    }
    let id = val["id"]
        .as_str()
        .map(|s| clean_single_line(s, 100))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{kind}:{}", new_id()));
    let label = clean_single_line(val["label"].as_str().unwrap_or(&kind), 120);
    let geometry_origin = match val["geometry_origin"].as_str() {
        Some("measured") => Some(GeometryOrigin::Measured),
        Some("reconstructed") => Some(GeometryOrigin::Reconstructed),
        Some("inferred") => Some(GeometryOrigin::Inferred),
        Some("generated") => Some(GeometryOrigin::Generated),
        _ if kind == "geometry" => {
            return Err("Geometry nodes must declare geometry_origin: measured, reconstructed, inferred or generated.".into());
        }
        _ => None,
    };
    let confidence = val["confidence"].as_f64().map(|v| v as f32);
    if let Some(c) = confidence {
        if !(0.0..=1.0).contains(&c) {
            return Err("Confidence must be between 0 and 1.".into());
        }
    }
    let time = val.get("time").and_then(|t| {
        Some(TimeRange {
            start_s: t["start_s"].as_f64()?,
            end_s: t["end_s"].as_f64()?,
            fps_num: t["fps_num"].as_u64().and_then(|n| u32::try_from(n).ok()),
            fps_den: t["fps_den"].as_u64().and_then(|n| u32::try_from(n).ok()),
        })
    });
    let transform = val.get("transform").and_then(|t| {
        let vec3 = |k: &str, default: [f64; 3]| -> [f64; 3] {
            t[k].as_array()
                .filter(|a| a.len() == 3)
                .map(|a| {
                    [
                        a[0].as_f64().unwrap_or(default[0]),
                        a[1].as_f64().unwrap_or(default[1]),
                        a[2].as_f64().unwrap_or(default[2]),
                    ]
                })
                .unwrap_or(default)
        };
        if t.is_object() {
            Some(SpatialTransform {
                position: vec3("position", [0.0, 0.0, 0.0]),
                rotation_deg: vec3("rotation_deg", [0.0, 0.0, 0.0]),
                scale: vec3("scale", [1.0, 1.0, 1.0]),
            })
        } else {
            None
        }
    });
    Ok(GraphNode {
        id,
        kind,
        label,
        time,
        transform,
        geometry_origin,
        confidence,
        source_ref: val["source_ref"]
            .as_str()
            .map(|s| clean_single_line(s, 120))
            .filter(|s| !s.is_empty()),
        metadata: val.get("metadata").cloned().unwrap_or_else(|| json!({})),
    })
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    with_io_lock(|| {
        let prod_id = validate_uuid(args["production_id"].as_str().unwrap_or(""), "production")?;
        let mut g = load_or_empty(base, &prod_id)?;
        match action {
            "get" => Ok(json!({ "graph": g })),
            "validate" => validate_graph(&g),
            "provenance" => {
                let node_id = args["node_id"].as_str().unwrap_or("").trim();
                let records: Vec<_> = g
                    .provenance
                    .iter()
                    .filter(|r| node_id.is_empty() || r.node_id == node_id)
                    .cloned()
                    .collect();
                let upstream: Vec<_> = g
                    .edges
                    .iter()
                    .filter(|e| e.to == node_id)
                    .cloned()
                    .collect();
                Ok(json!({ "node_id": node_id, "records": records, "upstream_edges": upstream }))
            }
            "sync_snapshot" => {
                push_history(&mut g, "Sync snapshot".into());
                let root_id = format!("prod:{prod_id}");
                if let Some(title) = args["title"].as_str() {
                    if let Some(root) = g.nodes.get_mut(&root_id) {
                        root.label = clean_single_line(title, 120);
                    }
                }
                for scene in args["scenes"].as_array().into_iter().flatten().take(128) {
                    let sid = format!("scene:{}", clean_single_line(scene["id"].as_str().unwrap_or(""), 80));
                    if sid == "scene:" {
                        continue;
                    }
                    let label = clean_single_line(scene["name"].as_str().unwrap_or("Scene"), 120);
                    g.nodes.insert(
                        sid.clone(),
                        GraphNode {
                            id: sid.clone(),
                            kind: "scene".into(),
                            label,
                            time: None,
                            transform: None,
                            geometry_origin: None,
                            confidence: None,
                            source_ref: Some(sid.clone()),
                            metadata: json!({"layer_count": scene["count"].as_u64().unwrap_or(0)}),
                        },
                    );
                    let edge = GraphEdge {
                        from: root_id.clone(),
                        to: sid,
                        relation: "contains".into(),
                    };
                    if !g.edges.contains(&edge) {
                        g.edges.push(edge);
                    }
                }
                for art in args["artifacts"].as_array().into_iter().flatten().take(128) {
                    let aid = format!("artifact:{}", clean_single_line(art["id"].as_str().unwrap_or(""), 80));
                    if aid == "artifact:" {
                        continue;
                    }
                    let kind = match art["kind"].as_str().unwrap_or("") {
                        "video_timeline" => "timeline",
                        "vector_illustration" => "vector_path",
                        "image_canvas" => "drawing",
                        "compositing_env" | "node_graph" => "compositing_layer",
                        "audio_mixer" => "audio_source",
                        "lighting_env" => "light",
                        "camera_control" => "camera",
                        "render_preview" => "render_settings",
                        "scene_3d" | "animation_editor" => "sequence",
                        _ => "metadata",
                    };
                    g.nodes.insert(
                        aid.clone(),
                        GraphNode {
                            id: aid.clone(),
                            kind: kind.into(),
                            label: clean_single_line(art["title"].as_str().unwrap_or("Artifact"), 120),
                            time: None,
                            transform: None,
                            geometry_origin: None,
                            confidence: None,
                            source_ref: Some(aid.clone()),
                            metadata: json!({"artifact_kind": art["kind"]}),
                        },
                    );
                    let edge = GraphEdge {
                        from: root_id.clone(),
                        to: aid,
                        relation: "contains".into(),
                    };
                    if !g.edges.contains(&edge) {
                        g.edges.push(edge);
                    }
                }
                validate_graph(&g)?;
                g.revision = g.revision.saturating_add(1);
                g.updated_at = now_iso();
                atomic_json_write(&path_for(base, &prod_id)?, &g)?;
                Ok(json!({ "graph": g }))
            }
            "apply_op" => {
                let op = args["op"].as_str().unwrap_or("");
                let prev_nodes = g.nodes.clone();
                let prev_edges = g.edges.clone();
                match op {
                    "upsert_node" => {
                        let node = parse_node(&args["node"])?;
                        if g.nodes.len() >= MAX_NODES && !g.nodes.contains_key(&node.id) {
                            return Err("Scene graph node limit reached.".into());
                        }
                        if let Some(src) = &node.source_ref {
                            let origin = match &node.geometry_origin {
                                Some(GeometryOrigin::Measured) => "measured",
                                Some(GeometryOrigin::Reconstructed) => "reconstructed",
                                Some(GeometryOrigin::Inferred) => "inferred",
                                Some(GeometryOrigin::Generated) => "generated",
                                None => "native",
                            };
                            g.provenance.push(ProvenanceRecord {
                                node_id: node.id.clone(),
                                source_ref: src.clone(),
                                operation: "upsert_node".into(),
                                origin: origin.into(),
                                confidence: node.confidence,
                                timestamp: now_iso(),
                            });
                            if g.provenance.len() > 2_000 {
                                let drop_n = g.provenance.len() - 2_000;
                                g.provenance.drain(..drop_n);
                            }
                        }
                        g.nodes.insert(node.id.clone(), node);
                    }
                    "remove_node" => {
                        let id = args["node_id"].as_str().unwrap_or("").trim();
                        if id.starts_with("prod:") {
                            return Err("Cannot remove the production root node.".into());
                        }
                        g.nodes.remove(id);
                        g.edges.retain(|e| e.from != id && e.to != id);
                    }
                    "add_edge" => {
                        let from = clean_single_line(args["from"].as_str().unwrap_or(""), 100);
                        let to = clean_single_line(args["to"].as_str().unwrap_or(""), 100);
                        let relation =
                            clean_single_line(args["relation"].as_str().unwrap_or("depends_on"), 40);
                        if !g.nodes.contains_key(&from) || !g.nodes.contains_key(&to) {
                            return Err("Both nodes must exist before linking them.".into());
                        }
                        let edge = GraphEdge { from, to, relation };
                        if !g.edges.contains(&edge) {
                            g.edges.push(edge);
                        }
                    }
                    "remove_edge" => {
                        let from = args["from"].as_str().unwrap_or("");
                        let to = args["to"].as_str().unwrap_or("");
                        let relation = args["relation"].as_str().unwrap_or("");
                        g.edges.retain(|e| {
                            !(e.from == from
                                && e.to == to
                                && (relation.is_empty() || e.relation == relation))
                        });
                    }
                    _ => return Err("Unknown scene graph operation.".into()),
                }
                if let Err(err) = validate_graph(&g) {
                    g.nodes = prev_nodes;
                    g.edges = prev_edges;
                    return Err(err);
                }
                g.history.push(GraphDelta {
                    revision: g.revision,
                    summary: clean_single_line(args["summary"].as_str().unwrap_or(op), 100),
                    before_nodes: prev_nodes,
                    before_edges: prev_edges,
                    timestamp: now_iso(),
                });
                if g.history.len() > MAX_HISTORY {
                    let drop_n = g.history.len() - MAX_HISTORY;
                    g.history.drain(..drop_n);
                }
                g.revision = g.revision.saturating_add(1);
                g.updated_at = now_iso();
                atomic_json_write(&path_for(base, &prod_id)?, &g)?;
                Ok(json!({ "graph": g }))
            }
            "undo" => {
                let delta = g
                    .history
                    .pop()
                    .ok_or_else(|| "Nothing to undo in the scene graph.".to_string())?;
                g.nodes = delta.before_nodes;
                g.edges = delta.before_edges;
                g.revision = delta.revision;
                g.updated_at = now_iso();
                atomic_json_write(&path_for(base, &prod_id)?, &g)?;
                Ok(json!({ "graph": g }))
            }
            _ => Err("Unknown scene graph action.".into()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_graph_requires_geometry_origin_and_rejects_cycles() {
        let dir = tempfile::tempdir().unwrap();
        let pid = uuid::Uuid::new_v4().to_string();

        // Geometry without explicit origin must be rejected.
        assert!(handle(
            dir.path(),
            "apply_op",
            &json!({"production_id": pid, "op": "upsert_node", "node": {"id": "g1", "kind": "geometry", "label": "Room scan"}})
        )
        .is_err());

        handle(
            dir.path(),
            "apply_op",
            &json!({"production_id": pid, "op": "upsert_node", "node": {"id": "g1", "kind": "geometry", "label": "Room scan", "geometry_origin": "reconstructed", "confidence": 0.72, "source_ref": "clip-1"}})
        )
        .unwrap();
        handle(
            dir.path(),
            "apply_op",
            &json!({"production_id": pid, "op": "upsert_node", "node": {"id": "g2", "kind": "geometry", "label": "Hero prop", "geometry_origin": "generated", "source_ref": "gen-1"}})
        )
        .unwrap();
        handle(
            dir.path(),
            "apply_op",
            &json!({"production_id": pid, "op": "add_edge", "from": "g1", "to": "g2", "relation": "parent_of"})
        )
        .unwrap();
        // Cycle g2 -> g1 must fail and leave graph intact.
        assert!(handle(
            dir.path(),
            "apply_op",
            &json!({"production_id": pid, "op": "add_edge", "from": "g2", "to": "g1", "relation": "parent_of"})
        )
        .is_err());

        let prov = handle(
            dir.path(),
            "provenance",
            &json!({"production_id": pid, "node_id": "g1"}),
        )
        .unwrap();
        assert_eq!(prov["records"][0]["origin"], "reconstructed");
    }
}
