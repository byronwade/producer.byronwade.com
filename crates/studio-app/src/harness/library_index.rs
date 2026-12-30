//! Universal Library incremental asset catalog (`harness/library.json`).
//!
//! Indexes all 21 creative asset kinds inside Producer's safe library folders
//! without duplicating original media. Unchanged files `(size, mtime_ms)` are
//! skipped on rescan. Deduplication uses bounded SHA-256 hashing. Remote AI
//! responses receive opaque asset IDs and relative library labels — never raw
//! OS home paths.

use super::{
    atomic_json_write, clean_single_line, is_reparse_or_symlink, new_id, now_iso, optional_uuid,
    read_bounded_json, safe_child_file, safe_dir, with_io_lock,
};
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::Read,
    path::Path,
    time::UNIX_EPOCH,
};

const FORMAT: &str = "producer-library-index/1";
const SCAN_DIRS: &[&str] = &[
    "recordings",
    "movies",
    "shots",
    "models",
    "scans",
    "looks",
    "takes",
    "generated",
    "isolated",
];
const MAX_ASSETS: usize = 5_000;
const HASH_CAP_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetEntry {
    pub id: String,
    pub name: String,
    /// Relative location inside the Studio library (never an OS user path).
    pub rel_ref: String,
    pub kind: String,
    pub size_bytes: u64,
    pub mtime_ms: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub provenance: String,
    #[serde(default)]
    pub rights: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub transcript_excerpt: String,
    #[serde(default)]
    pub production_id: Option<String>,
    #[serde(default)]
    pub version: u32,
    pub indexed_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LibraryCatalog {
    format: String,
    revision: u32,
    updated_at: String,
    assets: BTreeMap<String, AssetEntry>,
}

fn catalog_path(base: &Path) -> StudioResult<std::path::PathBuf> {
    let dir = safe_dir(base, "harness")?;
    safe_child_file(&dir, "library.json")
}

fn load_catalog(base: &Path) -> StudioResult<LibraryCatalog> {
    let p = catalog_path(base)?;
    if let Some(c) = read_bounded_json::<LibraryCatalog>(&p)? {
        if c.format == FORMAT {
            return Ok(c);
        }
    }
    Ok(LibraryCatalog {
        format: FORMAT.into(),
        revision: 0,
        updated_at: now_iso(),
        assets: BTreeMap::new(),
    })
}

fn save_catalog(base: &Path, cat: &mut LibraryCatalog) -> StudioResult<()> {
    cat.revision = cat.revision.saturating_add(1);
    cat.updated_at = now_iso();
    atomic_json_write(&catalog_path(base)?, cat)
}

fn classify_asset(rel: &str, name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let dir_hint = rel.split('/').next().unwrap_or("");
    match ext.as_str() {
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "mxf" | "m4v" => {
            if dir_hint == "movies" {
                "render"
            } else {
                "footage"
            }
        }
        "wav" | "mp3" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "aif" | "aiff" => "audio",
        "svg" => "vector",
        "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "bmp" | "exr" | "dpx" => {
            if dir_hint == "shots" || dir_hint == "looks" {
                "illustration"
            } else {
                "image"
            }
        }
        "glb" | "gltf" | "obj" | "ply" | "fbx" | "usd" | "usda" | "usdc" | "abc" | "blend" => {
            "model_3d"
        }
        "cube" | "3dl" | "look" => "lut",
        "ttf" | "otf" | "woff" | "woff2" => "font",
        "fountain" | "fdx" | "txt" | "md" => "script",
        "lcset" => "preset",
        "lcmovie" => "template",
        "srt" | "vtt" => "storyboard",
        _ => "stock",
    }
}

fn bounded_sha256(path: &Path, size: u64) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut remaining = size.min(HASH_CAP_BYTES);
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        match f.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
                remaining -= n as u64;
            }
            Err(_) => return String::new(),
        }
    }
    if size > HASH_CAP_BYTES {
        hasher.update(size.to_le_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn mtime_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    max_assets: usize,
    out: &mut Vec<(String, std::path::PathBuf, fs::Metadata)>,
) {
    if out.len() >= max_assets {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if out.len() >= max_assets {
            return;
        }
        let path = entry.path();
        if is_reparse_or_symlink(&path) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk_dir(root, &path, max_assets, out);
        } else if meta.is_file() {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            // Never index private lock/receipt/json control files.
            if rel_str.ends_with(".lock")
                || rel_str.ends_with(".tmp")
                || rel_str.ends_with(".part")
                || rel_str.contains("writer.lock")
            {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                ext.as_str(),
                "mp4"
                    | "mov"
                    | "mkv"
                    | "webm"
                    | "avi"
                    | "mxf"
                    | "m4v"
                    | "wav"
                    | "mp3"
                    | "flac"
                    | "m4a"
                    | "aac"
                    | "ogg"
                    | "opus"
                    | "aif"
                    | "aiff"
                    | "svg"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "tif"
                    | "tiff"
                    | "bmp"
                    | "exr"
                    | "dpx"
                    | "glb"
                    | "gltf"
                    | "obj"
                    | "ply"
                    | "fbx"
                    | "usd"
                    | "usda"
                    | "usdc"
                    | "abc"
                    | "blend"
                    | "cube"
                    | "3dl"
                    | "look"
                    | "ttf"
                    | "otf"
                    | "woff"
                    | "woff2"
                    | "fountain"
                    | "fdx"
                    | "lcset"
                    | "lcmovie"
                    | "srt"
                    | "vtt"
            ) {
                out.push((rel_str, path, meta));
            }
        }
    }
}

fn walk_library(base: &Path, max_assets: usize) -> Vec<(String, std::path::PathBuf, fs::Metadata)> {
    let mut found = Vec::new();
    for sub in SCAN_DIRS {
        let p = base.join(sub);
        if p.is_dir() && !is_reparse_or_symlink(&p) {
            walk_dir(base, &p, max_assets, &mut found);
        }
    }
    found
}

fn is_scanned_rel(rel: &str) -> bool {
    SCAN_DIRS.iter().any(|dir| {
        rel.strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn is_confirmed_absent(base: &Path, rel: &str) -> bool {
    let rel_path = Path::new(rel);
    if rel.is_empty()
        || !rel_path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return false;
    }
    let full = base.join(rel_path);
    match fs::symlink_metadata(&full) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Ok(meta) => !(meta.is_file() && !is_reparse_or_symlink(&full)),
        Err(_) => false,
    }
}

/// Walks folders and hashes changed files without holding the harness I/O lock,
/// then reconciles the catalog under the lock.
fn scan_library(base: &Path) -> StudioResult<Value> {
    scan_library_with_cap(base, MAX_ASSETS)
}

fn scan_library_with_cap(base: &Path, max_assets: usize) -> StudioResult<Value> {
    let found = walk_library(base, max_assets);
    let snapshot = with_io_lock(|| load_catalog(base))?;
    let by_rel: HashMap<String, String> = snapshot
        .assets
        .values()
        .map(|a| (a.rel_ref.clone(), a.id.clone()))
        .collect();
    let mut hashes = HashMap::new();
    for (rel, path, meta) in &found {
        let size = meta.len();
        let mtime = mtime_ms(meta);
        let unchanged = by_rel
            .get(rel)
            .and_then(|id| snapshot.assets.get(id))
            .is_some_and(|a| a.size_bytes == size && a.mtime_ms == mtime && !a.sha256.is_empty());
        if unchanged {
            continue;
        }
        hashes.insert(rel.clone(), bounded_sha256(path, size));
    }
    let found_rels: HashSet<String> = found.iter().map(|(rel, _, _)| rel.clone()).collect();
    let absent_ids: HashMap<String, (u32, String)> = snapshot
        .assets
        .iter()
        .filter(|(_, a)| {
            is_scanned_rel(&a.rel_ref)
                && !found_rels.contains(&a.rel_ref)
                && is_confirmed_absent(base, &a.rel_ref)
        })
        .map(|(id, a)| (id.clone(), (a.version, a.indexed_at.clone())))
        .collect();

    with_io_lock(|| {
        let mut cat = load_catalog(base)?;
        let mut by_rel: HashMap<String, String> = cat
            .assets
            .values()
            .map(|a| (a.rel_ref.clone(), a.id.clone()))
            .collect();
        let mut added = 0usize;
        let mut skipped = 0usize;
        let mut updated = 0usize;
        let mut removed = 0usize;
        for (rel, path, meta) in &found {
            let size = meta.len();
            let mtime = mtime_ms(meta);
            if let Some(existing_id) = by_rel.get(rel).cloned() {
                let same = cat.assets.get(&existing_id).is_some_and(|a| {
                    a.size_bytes == size && a.mtime_ms == mtime && !a.sha256.is_empty()
                });
                if same {
                    skipped += 1;
                    continue;
                }
                let hash = hashes
                    .get(rel)
                    .cloned()
                    .unwrap_or_else(|| bounded_sha256(path, size));
                if let Some(entry) = cat.assets.get_mut(&existing_id) {
                    entry.size_bytes = size;
                    entry.mtime_ms = mtime;
                    entry.sha256 = hash;
                    entry.version = entry.version.saturating_add(1);
                    entry.indexed_at = now_iso();
                    updated += 1;
                }
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("asset")
                .to_owned();
            let kind = classify_asset(rel, &name).to_owned();
            let provenance = if rel.starts_with("generated/") {
                "synthetic"
            } else {
                "real"
            }
            .to_owned();
            let id = new_id();
            let hash = hashes
                .get(rel)
                .cloned()
                .unwrap_or_else(|| bounded_sha256(path, size));
            by_rel.insert(rel.clone(), id.clone());
            cat.assets.insert(
                id.clone(),
                AssetEntry {
                    id,
                    name,
                    rel_ref: rel.clone(),
                    kind,
                    size_bytes: size,
                    mtime_ms: mtime,
                    sha256: hash,
                    provenance,
                    rights: "unverified".into(),
                    tags: vec![],
                    description: String::new(),
                    transcript_excerpt: String::new(),
                    production_id: None,
                    version: 1,
                    indexed_at: now_iso(),
                },
            );
            added += 1;
        }
        let stale: Vec<String> = cat
            .assets
            .iter()
            .filter(|(id, a)| {
                is_scanned_rel(&a.rel_ref)
                    && !found_rels.contains(&a.rel_ref)
                    && absent_ids
                        .get(*id)
                        .is_some_and(|(ver, ts)| *ver == a.version && *ts == a.indexed_at)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            cat.assets.remove(&id);
            removed += 1;
        }
        if added > 0 || updated > 0 || removed > 0 {
            save_catalog(base, &mut cat)?;
        }
        let counts = kind_counts(&cat);
        Ok(json!({
            "added": added,
            "updated": updated,
            "skipped": skipped,
            "removed": removed,
            "total": cat.assets.len(),
            "counts": counts,
        }))
    })
}

pub(crate) fn handle(base: &Path, action: &str, args: &Value) -> StudioResult<Value> {
    if action == "scan" {
        return scan_library(base);
    }
    with_io_lock(|| {
        let mut cat = load_catalog(base)?;
        match action {
            "list" | "search" => {
                let query = args["query"].as_str().unwrap_or("").trim().to_lowercase();
                let kind = args["kind"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "all");
                let provenance = args["provenance"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "all");
                let tag = args["tag"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_lowercase);
                let prod = optional_uuid(&args["production_id"], "production")?;
                let terms: Vec<&str> = query.split_whitespace().collect();
                let mut rows: Vec<&AssetEntry> = cat
                    .assets
                    .values()
                    .filter(|a| kind.is_none_or(|k| a.kind == k))
                    .filter(|a| provenance.is_none_or(|p| a.provenance == p))
                    .filter(|a| {
                        tag.as_ref()
                            .is_none_or(|t| a.tags.iter().any(|x| x.to_lowercase() == *t))
                    })
                    .filter(|a| {
                        prod.as_ref()
                            .is_none_or(|p| a.production_id.as_ref() == Some(p))
                    })
                    .filter(|a| {
                        if terms.is_empty() {
                            return true;
                        }
                        let hay = format!(
                            "{} {} {} {} {} {}",
                            a.name,
                            a.kind,
                            a.description,
                            a.transcript_excerpt,
                            a.rel_ref,
                            a.tags.join(" ")
                        )
                        .to_lowercase();
                        terms.iter().all(|t| hay.contains(t))
                    })
                    .collect();
                rows.sort_by(|a, b| b.indexed_at.cmp(&a.indexed_at));
                let matched = rows.len();
                let limited: Vec<Value> = rows
                    .into_iter()
                    .take(250)
                    .map(|a| serde_json::to_value(a).unwrap_or(Value::Null))
                    .collect();
                Ok(json!({
                    "assets": limited,
                    "total": matched,
                    "counts": kind_counts(&cat),
                }))
            }
            "register" => {
                let name = clean_single_line(args["name"].as_str().unwrap_or(""), 120);
                if name.is_empty() {
                    return Err("Give the asset a name.".into());
                }
                let kind = clean_single_line(args["kind"].as_str().unwrap_or("image"), 32);
                let provenance = match args["provenance"].as_str() {
                    Some("synthetic") => "synthetic",
                    Some("altered") => "altered",
                    _ => "real",
                }
                .to_owned();
                let rel_ref = clean_single_line(
                    args["rel_ref"]
                        .as_str()
                        .unwrap_or(&format!("virtual/{name}")),
                    180,
                );
                let id = new_id();
                let entry = AssetEntry {
                    id: id.clone(),
                    name,
                    rel_ref,
                    kind,
                    size_bytes: args["size_bytes"].as_u64().unwrap_or(0),
                    mtime_ms: 0,
                    sha256: clean_single_line(args["sha256"].as_str().unwrap_or(""), 64),
                    provenance,
                    rights: clean_single_line(args["rights"].as_str().unwrap_or("unverified"), 64),
                    tags: args["tags"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|t| clean_single_line(t, 40))
                        .filter(|t| !t.is_empty())
                        .take(30)
                        .collect(),
                    description: clean_single_line(args["description"].as_str().unwrap_or(""), 300),
                    transcript_excerpt: clean_single_line(
                        args["transcript_excerpt"].as_str().unwrap_or(""),
                        400,
                    ),
                    production_id: optional_uuid(&args["production_id"], "production")?,
                    version: 1,
                    indexed_at: now_iso(),
                };
                cat.assets.insert(id, entry.clone());
                save_catalog(base, &mut cat)?;
                Ok(json!({ "asset": entry }))
            }
            "tag" => {
                let id = args["id"].as_str().unwrap_or("").trim();
                let entry = cat
                    .assets
                    .get_mut(id)
                    .ok_or_else(|| "Asset not found.".to_string())?;
                if let Some(tags) = args["tags"].as_array() {
                    entry.tags = tags
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|t| clean_single_line(t, 40))
                        .filter(|t| !t.is_empty())
                        .take(30)
                        .collect();
                }
                if let Some(desc) = args["description"].as_str() {
                    entry.description = clean_single_line(desc, 300);
                }
                if let Some(tx) = args["transcript_excerpt"].as_str() {
                    entry.transcript_excerpt = clean_single_line(tx, 400);
                }
                entry.version = entry.version.saturating_add(1);
                let out = entry.clone();
                save_catalog(base, &mut cat)?;
                Ok(json!({ "asset": out }))
            }
            "set_rights" => {
                let id = args["id"].as_str().unwrap_or("").trim();
                let entry = cat
                    .assets
                    .get_mut(id)
                    .ok_or_else(|| "Asset not found.".to_string())?;
                if let Some(r) = args["rights"].as_str() {
                    entry.rights = clean_single_line(r, 64);
                }
                if let Some(p) = args["provenance"].as_str() {
                    if matches!(p, "real" | "synthetic" | "altered") {
                        entry.provenance = p.into();
                    }
                }
                entry.version = entry.version.saturating_add(1);
                let out = entry.clone();
                save_catalog(base, &mut cat)?;
                Ok(json!({ "asset": out }))
            }
            "duplicates" => {
                let mut groups: HashMap<String, Vec<&AssetEntry>> = HashMap::new();
                for a in cat.assets.values() {
                    if !a.sha256.is_empty() {
                        groups.entry(a.sha256.clone()).or_default().push(a);
                    }
                }
                let dupes: Vec<Value> = groups
                    .into_iter()
                    .filter(|(_, items)| items.len() > 1)
                    .map(|(sha256, items)| {
                        json!({
                            "sha256": sha256,
                            "count": items.len(),
                            "assets": items,
                        })
                    })
                    .collect();
                Ok(json!({ "groups": dupes }))
            }
            "related" => {
                let id = args["id"].as_str().unwrap_or("").trim();
                let target = cat
                    .assets
                    .get(id)
                    .ok_or_else(|| "Asset not found.".to_string())?;
                let target_tags: std::collections::HashSet<_> =
                    target.tags.iter().map(|t| t.to_lowercase()).collect();
                let related: Vec<Value> = cat
                    .assets
                    .values()
                    .filter(|a| a.id != target.id)
                    .filter(|a| {
                        a.kind == target.kind
                            || a.tags
                                .iter()
                                .any(|t| target_tags.contains(&t.to_lowercase()))
                    })
                    .take(20)
                    .map(|a| serde_json::to_value(a).unwrap_or(Value::Null))
                    .collect();
                Ok(json!({ "related": related }))
            }
            _ => Err("Unknown library action.".into()),
        }
    })
}

fn kind_counts(cat: &LibraryCatalog) -> BTreeMap<String, usize> {
    let mut map = BTreeMap::new();
    for a in cat.assets.values() {
        *map.entry(a.kind.clone()).or_insert(0) += 1;
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_scan_detects_duplicates_and_skips_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("recordings");
        fs::create_dir_all(&rec).unwrap();
        fs::write(rec.join("take-a.mp4"), b"same-content-bytes").unwrap();
        fs::write(rec.join("take-b.mp4"), b"same-content-bytes").unwrap();
        fs::write(rec.join("theme.wav"), b"audio-bytes").unwrap();

        let first = handle(dir.path(), "scan", &json!({})).unwrap();
        assert_eq!(first["added"], 3);
        let second = handle(dir.path(), "scan", &json!({})).unwrap();
        assert_eq!(second["added"], 0);
        assert_eq!(second["skipped"], 3);

        let dupes = handle(dir.path(), "duplicates", &json!({})).unwrap();
        assert_eq!(dupes["groups"].as_array().unwrap().len(), 1);
        assert_eq!(dupes["groups"][0]["count"], 2);

        let search = handle(dir.path(), "search", &json!({"query": "theme"})).unwrap();
        assert_eq!(search["assets"].as_array().unwrap().len(), 1);
        assert_eq!(search["total"], 1);
        assert_eq!(search["assets"][0]["kind"], "audio");

        handle(
            dir.path(),
            "register",
            &json!({"name": "board sketch", "kind": "image"}),
        )
        .unwrap();
        fs::remove_file(rec.join("take-b.mp4")).unwrap();
        let after_delete = handle(dir.path(), "scan", &json!({})).unwrap();
        assert_eq!(after_delete["removed"], 1);
        assert_eq!(after_delete["total"], 3);
        let gone = handle(dir.path(), "search", &json!({"query": "take-b"})).unwrap();
        assert_eq!(gone["total"], 0);
        let leftover_dupes = handle(dir.path(), "duplicates", &json!({})).unwrap();
        assert!(leftover_dupes["groups"].as_array().unwrap().is_empty());
    }

    #[test]
    fn partial_scan_preserves_existing_files_and_prunes_confirmed_deletions() {
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("recordings");
        let movies = dir.path().join("movies");
        fs::create_dir_all(&rec).unwrap();
        fs::create_dir_all(&movies).unwrap();
        fs::write(rec.join("clip.mp4"), b"clip-bytes").unwrap();
        fs::write(movies.join("hero.mp4"), b"hero-bytes").unwrap();

        let full = scan_library(dir.path()).unwrap();
        assert_eq!(full["added"], 2);
        let hero_search = handle(dir.path(), "search", &json!({"query": "hero"})).unwrap();
        let hero_id = hero_search["assets"][0]["id"].as_str().unwrap().to_owned();
        handle(dir.path(), "tag", &json!({"id": hero_id, "tags": ["keep"]})).unwrap();
        handle(
            dir.path(),
            "set_rights",
            &json!({"id": hero_id, "rights": "owned"}),
        )
        .unwrap();

        let capped = scan_library_with_cap(dir.path(), 1).unwrap();
        assert_eq!(capped["removed"], 0);
        assert_eq!(capped["total"], 2);
        let hero_kept = handle(dir.path(), "search", &json!({"query": "hero"})).unwrap();
        assert_eq!(hero_kept["total"], 1);
        assert_eq!(hero_kept["assets"][0]["tags"], json!(["keep"]));
        assert_eq!(hero_kept["assets"][0]["rights"], "owned");

        fs::remove_file(movies.join("hero.mp4")).unwrap();
        let after_delete = scan_library_with_cap(dir.path(), 1).unwrap();
        assert_eq!(after_delete["removed"], 1);
        assert_eq!(after_delete["total"], 1);
        let hero_gone = handle(dir.path(), "search", &json!({"query": "hero"})).unwrap();
        assert_eq!(hero_gone["total"], 0);
        let clip_kept = handle(dir.path(), "search", &json!({"query": "clip"})).unwrap();
        assert_eq!(clip_kept["total"], 1);
    }
}
