//! Per-project persistent SQLite media library via `media-library`.
//! Enforces strict per-project database isolation, rejects internal/private scan
//! folders, keeps raw filesystem paths strictly server-side behind an in-memory
//! clip/move registry and DPAPI relink tickets, and stages verified backups inside
//! each project's `backups/` directory.
use super::{
    discard, fresh, is_link, run, speech,
    tools::{explain, Takes, UNREADABLE},
    Desk,
};
use crate::{artifact_dir, movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use uuid::Uuid;

const LIB_DIR: &str = "media-libraries";
const LIB_FILE: &str = "library.lclib";
const BACKUP_DIR: &str = "backups";
const BACKUP_TOKEN_PREFIX: &str = "producer.library.backup/1\n";
const MAX_BACKUPS: usize = 3;
const MAX_CLIP_PATHS: usize = 10_000;
const MAX_MOVE_PATHS: usize = 256;
const MAX_SCAN_FOLDERS: usize = 16;
const MAX_EDIT_CHANGES: usize = 64;
const MAX_IMPORT_CLIPS: usize = 64;
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 24,
    output: 512 * MB,
    reserve: 512 * MB,
    idle: 600.,
};
const STUDIO_MEDIA_SUBDIRS: &[&str] = &[
    "takes",
    "recordings",
    "movies",
    "sessions",
    "capture",
    "replays",
    "shots",
    "post",
    "isolated",
];
const INTERNAL_SUBDIRS: &[&str] = &[
    LIB_DIR,
    "producer-jobs",
    "productions",
    "interchange-stage",
    "review-auth",
    "webview",
    crate::ai_chat::ACCOUNT_FOLDER,
    crate::startup::WINDOW_FOLDER,
];
const ALLOWED_EDITS: &[&str] = &[
    "tag",
    "untag",
    "create_bin",
    "add_to_bin",
    "remove_from_bin",
    "move_bin",
    "delete_bin",
    "describe",
    "save_search",
    "delete_search",
    "accept_change",
    "forget",
    "not_duplicates",
    "maybe_duplicates",
];

pub(super) type RunSub =
    fn(&Path, &Path, &str, &Value, &AtomicBool) -> Result<Value, run::Stopped>;

pub(super) fn run_sub(
    root: &Path,
    folder: &Path,
    preset: &str,
    settings: &Value,
    stop: &AtomicBool,
) -> Result<Value, run::Stopped> {
    let work = folder.join("work");
    let exe = speech::tool(root, "media-library").map_err(run::Stopped::Failed)?;
    let cmd = run::command(&exe, preset, &work, &programs::find("ffmpeg"))
        .map_err(run::Stopped::Failed)?;
    run::run(
        cmd,
        settings.to_string().into_bytes(),
        folder,
        &work,
        SUB_LIMITS,
        stop,
        &Mutex::default(),
    )
    .0
}

fn stop_slot() -> &'static Mutex<Option<Arc<AtomicBool>>> {
    static SLOT: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

struct StopGuard(Arc<AtomicBool>);

impl StopGuard {
    fn acquire() -> Self {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = stop_slot().lock() {
            *guard = Some(flag.clone());
        }
        Self(flag)
    }
    fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

impl Drop for StopGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = stop_slot().lock() {
            if guard
                .as_ref()
                .is_some_and(|existing| Arc::ptr_eq(existing, &self.0))
            {
                *guard = None;
            }
        }
    }
}

#[derive(Default)]
struct ProjectPaths {
    clips: HashMap<i64, PathBuf>,
    moves: HashMap<(i64, String), PathBuf>,
}

fn path_registry() -> &'static Mutex<HashMap<(String, String), ProjectPaths>> {
    static REG: OnceLock<Mutex<HashMap<(String, String), ProjectPaths>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn registry_key(root: &Path, project: &str) -> (String, String) {
    let base = root
        .canonicalize()
        .unwrap_or_else(|_| root.to_path_buf());
    (fold_path(&base), project.to_owned())
}

fn register_clip(root: &Path, project: &str, id: i64, path: &str) {
    if path.trim().is_empty() {
        return;
    }
    if let Ok(mut reg) = path_registry().lock() {
        let entry = reg.entry(registry_key(root, project)).or_default();
        if entry.clips.len() >= MAX_CLIP_PATHS && !entry.clips.contains_key(&id) {
            if let Some(first_key) = entry.clips.keys().next().copied() {
                entry.clips.remove(&first_key);
            }
        }
        entry.clips.insert(id, PathBuf::from(path));
    }
}

fn remove_registered_clip(root: &Path, project: &str, id: i64) {
    if let Ok(mut reg) = path_registry().lock() {
        if let Some(entry) = reg.get_mut(&registry_key(root, project)) {
            entry.clips.remove(&id);
        }
    }
}

fn lookup_clip(root: &Path, project: &str, id: i64) -> Option<PathBuf> {
    path_registry()
        .lock()
        .ok()
        .and_then(|reg| reg.get(&registry_key(root, project))?.clips.get(&id).cloned())
}

fn register_move(root: &Path, project: &str, clip_id: i64, raw_path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(clip_id.to_le_bytes());
    hasher.update([0]);
    hasher.update(raw_path.as_bytes());
    let key = format!("{:x}", hasher.finalize())[..16].to_owned();
    if let Ok(mut reg) = path_registry().lock() {
        let entry = reg.entry(registry_key(root, project)).or_default();
        if entry.moves.len() >= MAX_MOVE_PATHS
            && !entry.moves.contains_key(&(clip_id, key.clone()))
        {
            if let Some(first) = entry.moves.keys().next().cloned() {
                entry.moves.remove(&first);
            }
        }
        entry
            .moves
            .insert((clip_id, key.clone()), PathBuf::from(raw_path));
    }
    key
}

fn lookup_move(root: &Path, project: &str, clip_id: i64, move_key: &str) -> Option<PathBuf> {
    path_registry().lock().ok().and_then(|reg| {
        reg.get(&registry_key(root, project))?
            .moves
            .get(&(clip_id, move_key.to_owned()))
            .cloned()
    })
}

fn plain_abs(path: &Path) -> StudioResult<String> {
    let text = path.to_str().ok_or("This file path cannot be read.")?;
    Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

fn fold_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text).trim_end_matches('/');
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.to_owned()
    }
}

fn not_link(path: &Path) -> StudioResult<()> {
    if is_link(path) {
        return Err(crate::linked_media::LINKED.into());
    }
    Ok(())
}

fn validate_project(project: &str) -> StudioResult<()> {
    Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
    Ok(())
}

fn library_dir(root: &Path, project: &str, create: bool) -> StudioResult<PathBuf> {
    validate_project(project)?;
    let base = artifact_dir(root);
    not_link(&base)?;
    let libs = base.join(LIB_DIR);
    not_link(&libs)?;
    let proj_dir = libs.join(project);
    not_link(&proj_dir)?;
    if crate::linked_media::linked(&base, &proj_dir) {
        return Err(crate::linked_media::LINKED.into());
    }
    if create {
        fs::create_dir_all(&proj_dir)
            .map_err(|_| "Studio could not prepare the media library folder.")?;
        not_link(&proj_dir)?;
    }
    Ok(proj_dir)
}

fn library_path(root: &Path, project: &str, create_parent: bool) -> StudioResult<PathBuf> {
    let proj_dir = library_dir(root, project, create_parent)?;
    let file = proj_dir.join(LIB_FILE);
    not_link(&file)?;
    Ok(file)
}

fn backups_dir(root: &Path, project: &str, create: bool) -> StudioResult<PathBuf> {
    let proj_dir = library_dir(root, project, create)?;
    let dir = proj_dir.join(BACKUP_DIR);
    not_link(&dir)?;
    if create {
        fs::create_dir_all(&dir)
            .map_err(|_| "Studio could not save the library backup safely.")?;
        not_link(&dir)?;
    }
    Ok(dir)
}

fn overlaps_internal(folder: &Path, root: &Path) -> bool {
    let base = artifact_dir(root);
    let cand_raw = fold_path(folder);
    let cand_real = folder
        .canonicalize()
        .map(|p| fold_path(&p))
        .unwrap_or_else(|_| cand_raw.clone());
    for name in INTERNAL_SUBDIRS {
        let internal = base.join(name);
        let i_raw = fold_path(&internal);
        let i_real = internal
            .canonicalize()
            .map(|p| fold_path(&p))
            .unwrap_or_else(|_| i_raw.clone());
        for c in [&cand_raw, &cand_real] {
            for i in [&i_raw, &i_real] {
                if c == i
                    || c.starts_with(&(i.clone() + "/"))
                    || i.starts_with(&(c.clone() + "/"))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn safe_name_and_folder(raw: &str) -> (String, String) {
    let trimmed = raw
        .trim()
        .strip_prefix(r"\\?\")
        .or_else(|| raw.trim().strip_prefix("//?/"))
        .unwrap_or_else(|| raw.trim());
    let norm = trimmed.replace('\\', "/");
    let parts: Vec<&str> = norm
        .split('/')
        .filter(|seg| {
            !seg.is_empty()
                && *seg != "."
                && *seg != ".."
                && !(seg.len() == 2
                    && seg.as_bytes()[0].is_ascii_alphabetic()
                    && seg.as_bytes()[1] == b':')
        })
        .collect();
    let Some(name) = parts.last().copied() else {
        return ("clip".into(), String::new());
    };
    let mut parents = &parts[..parts.len() - 1];
    if parents.len() >= 2
        && (parents[0].eq_ignore_ascii_case("users") || parents[0].eq_ignore_ascii_case("home"))
    {
        parents = &parents[2..];
    }
    let keep = parents.len().min(2);
    let folder_hint = parents[parents.len() - keep..].join("/");
    (name.to_owned(), folder_hint)
}

fn clean_opt(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        String::new()
    } else {
        scrub_paths_text(raw, folders)
    }
}

/// Remove any absolute Windows (`C:\...`, `C:/...`, `\\server\...`) or POSIX paths from text
/// before handing it back to the UI or error banners.
fn scrub_paths_text(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    // Replace Windows drive paths or UNC paths with their bare filename first so
    // users still see which file is involved after run::plain removes any remaining paths.
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        let is_drive = i + 2 < bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'\\' | b'/');
        let is_unc = i + 1 < bytes.len()
            && bytes[i] == b'\\'
            && bytes[i + 1] == b'\\'
            && i + 2 < bytes.len()
            && bytes[i + 2].is_ascii_alphanumeric();
        if is_drive || is_unc {
            let mut end = i;
            while end < bytes.len() {
                let b = bytes[end];
                if b == b'"' || b == b'\'' || b == b'\n' || b == b'\r' || b == b')' || b == b']' {
                    break;
                }
                if b == b' ' {
                    if end > i && matches!(bytes[end - 1], b'.' | b',' | b';' | b':') {
                        end -= 1;
                        break;
                    }
                    let rest = &raw[end + 1..];
                    if rest.starts_with("Scan ")
                        || rest.starts_with("is ")
                        || rest.starts_with("was ")
                        || rest.starts_with("cannot ")
                        || rest.starts_with("could ")
                        || rest.starts_with("does ")
                        || rest.starts_with("already ")
                    {
                        break;
                    }
                }
                end += 1;
            }
            let slice = raw[i..end].trim_end_matches(|c| matches!(c, '.' | ',' | ';'));
            let (name, _) = safe_name_and_folder(slice);
            out.push_str(&name);
            i += slice.len();
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    let cleaned = out.trim();
    if cleaned.is_empty() {
        String::new()
    } else {
        run::plain(cleaned, folders)
    }
}

fn scrub_error(raw: &str, folders: &[&Path]) -> String {
    let scrubbed = scrub_paths_text(raw, folders);
    let explained = explain(Takes::Clip, &scrubbed).text;
    scrub_paths_text(&explained, folders)
}

fn hash_file(path: &Path) -> StudioResult<(u64, String)> {
    let mut file = File::open(path).map_err(|_| UNREADABLE)?;
    let len = file.metadata().map_err(|_| UNREADABLE)?.len();
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).map_err(|_| UNREADABLE)?;
    Ok((len, format!("{:x}", hasher.finalize())))
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn empty_overview() -> Value {
    json!({
        "kinds": {},
        "tags": {},
        "status": {},
        "bins": [],
        "searches": [],
    })
}

fn scrub_clip_obj(
    root: &Path,
    project: &str,
    mut obj: Map<String, Value>,
    folders: &[&Path],
    register: bool,
) -> Value {
    let id = obj.get("id").and_then(Value::as_i64);
    if let Some(Value::String(raw_path)) = obj.remove("path") {
        if register {
            if let Some(cid) = id {
                register_clip(root, project, cid, &raw_path);
            }
        }
        let (name, folder_hint) = safe_name_and_folder(&raw_path);
        obj.entry("name".to_owned())
            .or_insert_with(|| json!(name));
        obj.insert("folder_hint".into(), json!(folder_hint));
    }
    if let Some(Value::String(prob)) = obj.get("problem").cloned() {
        let cleaned = clean_opt(&prob, folders);
        obj.insert(
            "problem".into(),
            if cleaned.is_empty() {
                Value::Null
            } else {
                json!(cleaned)
            },
        );
    }
    Value::Object(obj)
}

fn scrub_duplicate_value(
    root: &Path,
    project: &str,
    value: Value,
    folders: &[&Path],
) -> Value {
    match value {
        Value::Object(mut obj) => {
            if obj.get("path").is_some_and(Value::is_string) {
                return scrub_clip_obj(root, project, obj, folders, true);
            }
            if let Some(Value::String(reason)) = obj.get("reason").cloned() {
                let cleaned = clean_opt(&reason, folders);
                obj.insert("reason".into(), json!(cleaned));
            }
            let mut out = Map::with_capacity(obj.len());
            for (k, v) in obj {
                if k == "library" {
                    continue;
                }
                out.insert(k, scrub_duplicate_value(root, project, v, folders));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| scrub_duplicate_value(root, project, v, folders))
                .collect(),
        ),
        other => other,
    }
}

fn scrub_id_path_list(val: Option<&Value>) -> Vec<Value> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(500)
        .filter_map(|item| {
            let id = item["id"].as_i64()?;
            let raw = item["path"].as_str().unwrap_or("");
            let (name, folder_hint) = safe_name_and_folder(raw);
            Some(json!({
                "id": id,
                "name": name,
                "folder_hint": folder_hint,
            }))
        })
        .collect()
}

fn prune_backups(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let p = e.path();
            if is_link(&p) || !p.is_file() {
                return None;
            }
            let name = p.file_name()?.to_str()?;
            if !name.starts_with("library-backup-") || !name.ends_with(".lclib") {
                return None;
            }
            let m = e.metadata().ok()?.modified().ok()?;
            Some((m, p))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in files.into_iter().skip(MAX_BACKUPS) {
        let _ = fs::remove_file(old);
    }
}

fn stage_backup(
    root: &Path,
    project: &str,
    work: &Path,
) -> StudioResult<Option<Value>> {
    let src = work.join("library-backup.lclib");
    if !src.is_file() {
        return Ok(None);
    }
    not_link(&src)?;
    let work_real = work.canonicalize().map_err(|_| UNREADABLE)?;
    let src_real = src.canonicalize().map_err(|_| UNREADABLE)?;
    if src_real.parent() != Some(work_real.as_path()) {
        return Err(UNREADABLE.into());
    }
    let dir = backups_dir(root, project, true)?;
    let file_name = format!("library-backup-{}.lclib", Uuid::new_v4());
    let dest = dir.join(&file_name);
    not_link(&dest)?;
    fs::copy(&src_real, &dest)
        .map_err(|_| "Studio could not save the library backup safely.")?;
    let f = File::options()
        .write(true)
        .open(&dest)
        .map_err(|_| "Studio could not save the library backup safely.")?;
    f.sync_all()
        .map_err(|_| "Studio could not save the library backup safely.")?;
    drop(f);
    let (bytes, sha256) = hash_file(&dest)?;
    prune_backups(&dir);
    let token = crate::phase6::protect(&format!(
        "{BACKUP_TOKEN_PREFIX}{project}\n{file_name}\n{sha256}"
    ))?;
    Ok(Some(json!({
        "token": token,
        "bytes": bytes,
        "sha256": sha256,
    })))
}

fn unseal_backup_token(
    token: &str,
    root: &Path,
    project: &str,
) -> StudioResult<(PathBuf, String)> {
    validate_project(project)?;
    if token.is_empty() || token.len() > 16384 {
        return Err("Create a fresh library backup first.".into());
    }
    let saved = crate::phase6::unprotect(token)
        .map_err(|_| "Create a fresh library backup first.")?;
    let rest = saved
        .strip_prefix(BACKUP_TOKEN_PREFIX)
        .ok_or("Create a fresh library backup first.")?;
    let mut parts = rest.splitn(3, '\n');
    let tok_project = parts.next().ok_or("Create a fresh library backup first.")?;
    let file_name = parts.next().ok_or("Create a fresh library backup first.")?;
    let sha256 = parts.next().ok_or("Create a fresh library backup first.")?;
    if tok_project != project {
        return Err("This backup belongs to another project.".into());
    }
    let uuid_part = file_name
        .strip_prefix("library-backup-")
        .and_then(|s| s.strip_suffix(".lclib"))
        .ok_or("Create a fresh library backup first.")?;
    Uuid::parse_str(uuid_part).map_err(|_| "Create a fresh library backup first.")?;
    if !is_hex(sha256, 64) {
        return Err("Create a fresh library backup first.".into());
    }
    let dir = backups_dir(root, project, false)?;
    let path = dir.join(file_name);
    not_link(&path)?;
    if !path.is_file() || !handoff::is_inside_dir(&path, &dir) {
        return Err("This backup is no longer available. Create a new backup.".into());
    }
    let (_, actual_sha) = hash_file(&path)?;
    if actual_sha != sha256.to_ascii_lowercase() {
        return Err("This backup file changed. Create a new backup.".into());
    }
    Ok((path, sha256.to_ascii_lowercase()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanAsked {
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    include_studio: bool,
    threads: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryAsked {
    #[serde(default)]
    query: Value,
    search: Option<String>,
    sort: Option<String>,
    #[serde(default)]
    descending: bool,
    limit: Option<u64>,
    offset: Option<u64>,
    #[serde(default)]
    overview: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditAsked {
    changes: Vec<Value>,
    expected_revision: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckAsked {
    #[serde(default)]
    backup: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveBackupAsked {
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DupesAsked {
    #[serde(default)]
    quick: bool,
    max_new: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareImportAsked {
    clip_ids: Vec<i64>,
}

fn studio_media_folders(root: &Path) -> Vec<PathBuf> {
    let base = artifact_dir(root);
    if is_link(&base) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for sub in STUDIO_MEDIA_SUBDIRS {
        let cand = base.join(sub);
        if !is_link(&cand) && cand.is_dir() {
            if let Ok(real) = cand.canonicalize() {
                if real.is_dir() && !overlaps_internal(&real, root) {
                    out.push(real);
                }
            }
        }
    }
    out
}

impl Desk {
    pub(super) fn stop_library(&self) -> StudioResult<Value> {
        if let Ok(guard) = stop_slot().lock() {
            if let Some(flag) = guard.as_ref() {
                flag.store(true, Ordering::Release);
            }
        }
        Ok(json!({"stopped": true}))
    }

    pub(super) fn library_scan(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: ScanAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the folders to scan and try again.")?;
        if a.folders.len() > MAX_SCAN_FOLDERS {
            return Err("Scan up to 16 folders at a time.".into());
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        for grant in &a.folders {
            let folder = handoff::unseal_folder(grant, root)?;
            if overlaps_internal(&folder, root) {
                return Err("Studio cannot scan its internal folders. Choose another folder.".into());
            }
            dirs.push(folder);
        }
        if a.include_studio {
            dirs.extend(studio_media_folders(root));
        }
        dirs.sort();
        dirs.dedup();
        if dirs.is_empty() {
            return Err("Choose at least one folder to scan.".into());
        }
        if dirs.len() > MAX_SCAN_FOLDERS {
            dirs.truncate(MAX_SCAN_FOLDERS);
        }
        let folder_strings: Vec<String> = dirs
            .iter()
            .map(|p| plain_abs(p))
            .collect::<StudioResult<_>>()?;
        let lib = library_path(root, project, true)?;
        let lib_str = plain_abs(&lib)?;
        let mut payload = json!({
            "library": lib_str,
            "folders": folder_strings,
        });
        if let Some(t) = a.threads {
            if !(1..=16).contains(&t) {
                return Err("Choose between 1 and 16 scan threads.".into());
            }
            payload["threads"] = json!(t);
        }

        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let run_res = go(root, &tmp_folder, "library-scan", &payload, stop.flag());
        let out = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => scrub_error(&msg, &[&work, &lib]),
                _ => "Scan cancelled. Finished batches are kept.".into(),
            })?;
            let possible_moves: Vec<Value> = raw["possible_moves"]
                .as_array()
                .into_iter()
                .flatten()
                .take(50)
                .filter_map(|m| {
                    let clip = m["clip"].as_i64()?;
                    let file_raw = m["file"].as_str()?;
                    let (file_name, file_folder) = safe_name_and_folder(file_raw);
                    let was_name = m["was"]
                        .as_str()
                        .map(|w| safe_name_and_folder(w).0)
                        .unwrap_or_default();
                    let move_key = register_move(root, project, clip, file_raw);
                    Some(json!({
                        "clip": clip,
                        "was_name": was_name,
                        "file_name": file_name,
                        "file_folder": file_folder,
                        "move_key": move_key,
                    }))
                })
                .collect();
            let skipped_files: Vec<Value> = raw["skipped_files"]
                .as_array()
                .into_iter()
                .flatten()
                .take(50)
                .map(|s| {
                    let (name, folder_hint) =
                        safe_name_and_folder(s["path"].as_str().unwrap_or(""));
                    let reason = clean_opt(s["reason"].as_str().unwrap_or(""), &[&work, &lib]);
                    json!({
                        "name": name,
                        "folder_hint": folder_hint,
                        "reason": reason,
                    })
                })
                .collect();
            Ok(json!({
                "exists": true,
                "revision": raw["revision"].as_i64().unwrap_or(0),
                "new_library": raw["new_library"] == true,
                "found": raw["found"].as_u64().unwrap_or(0),
                "read": raw["read"].as_u64().unwrap_or(0),
                "added": raw["added"].as_u64().unwrap_or(0),
                "changed": raw["changed"].as_u64().unwrap_or(0),
                "moved": raw["moved"].as_u64().unwrap_or(0),
                "details_copied": raw["details_copied"].as_u64().unwrap_or(0),
                "newly_missing": raw["newly_missing"].as_u64().unwrap_or(0),
                "returned": raw["returned"].as_u64().unwrap_or(0),
                "unreadable": raw["unreadable"].as_u64().unwrap_or(0),
                "skipped": raw["skipped"].as_u64().unwrap_or(0),
                "clips": raw["clips"].as_u64().unwrap_or(0),
                "missing": raw["missing"].as_u64().unwrap_or(0),
                "walk_seconds": raw["walk_seconds"].as_f64().unwrap_or(0.0),
                "seconds": raw["seconds"].as_f64().unwrap_or(0.0),
                "possible_moves": possible_moves,
                "skipped_files": skipped_files,
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn library_query(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: QueryAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the search filters and try again.")?;
        let lib = library_path(root, project, false)?;
        if !lib.is_file() {
            return Ok(json!({
                "exists": false,
                "revision": 0,
                "total": 0,
                "offset": 0,
                "clips": [],
                "overview": empty_overview(),
            }));
        }
        if a.search.is_some() && !a.query.is_null() {
            return Err("Use a saved search or filters, not both.".into());
        }
        let limit = a.limit.unwrap_or(100);
        if !(1..=500).contains(&limit) {
            return Err("Choose a page size between 1 and 500.".into());
        }
        let offset = a.offset.unwrap_or(0);
        if offset > 1_000_000 {
            return Err("Page offset is out of range.".into());
        }
        let mut payload = json!({
            "library": plain_abs(&lib)?,
            "limit": limit,
            "offset": offset,
            "descending": a.descending,
            "overview": a.overview,
        });
        if let Some(search) = a.search {
            payload["search"] = json!(search);
        } else if !a.query.is_null() {
            payload["query"] = a.query;
        }
        if let Some(sort) = a.sort {
            payload["sort"] = json!(sort);
        }

        let stop = AtomicBool::new(false);
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let run_res = go(root, &tmp_folder, "library-query", &payload, &stop);
        let out = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => scrub_error(&msg, &[&work, &lib]),
                _ => "Search cancelled.".into(),
            })?;
            let clips: Vec<Value> = raw["clips"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_object().cloned())
                .map(|obj| scrub_clip_obj(root, project, obj, &[&work, &lib], true))
                .collect();
            let mut result = json!({
                "exists": true,
                "revision": raw["revision"].as_i64().unwrap_or(0),
                "total": raw["total"].as_u64().unwrap_or(0),
                "offset": raw["offset"].as_u64().unwrap_or(0),
                "query": raw["query"].clone(),
                "clips": clips,
                "seconds": raw["seconds"].as_f64().unwrap_or(0.0),
            });
            if raw.get("overview").is_some_and(Value::is_object) {
                result["overview"] = raw["overview"].clone();
            }
            Ok(result)
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn library_edit(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: EditAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the library edit request and try again.")?;
        if a.changes.is_empty() || a.changes.len() > MAX_EDIT_CHANGES {
            return Err("Make between 1 and 64 changes at a time.".into());
        }
        let lib = library_path(root, project, false)?;
        if !lib.is_file() {
            return Err("There is no library here yet. Scan a folder first.".into());
        }
        let mut sanitized_changes = Vec::with_capacity(a.changes.len());
        let mut forgotten: Vec<i64> = Vec::new();
        for ch in &a.changes {
            let obj = ch
                .as_object()
                .ok_or("Each library change must be an object.")?;
            let op = obj
                .get("do")
                .and_then(Value::as_str)
                .ok_or("Choose a valid library change.")?;
            if op == "relink" {
                if obj.contains_key("path") {
                    return Err("Raw paths are not accepted. Use a move suggestion or media link.".into());
                }
                let clip_id = obj
                    .get("clip")
                    .and_then(Value::as_i64)
                    .ok_or("Choose a clip to relink.")?;
                let resolved = if let Some(mk) = obj.get("move_key").and_then(Value::as_str) {
                    let cand = lookup_move(root, project, clip_id, mk)
                        .ok_or("That move suggestion is no longer available. Scan again.")?;
                    handoff::check_relink_file(&cand, root)?
                } else if let Some(media) = obj.get("media") {
                    handoff::linked(media)?.path().to_path_buf()
                } else {
                    return Err("Choose a move suggestion or media file to relink.".into());
                };
                sanitized_changes.push(json!({
                    "do": "relink",
                    "clip": clip_id,
                    "path": plain_abs(&resolved)?,
                }));
            } else if ALLOWED_EDITS.contains(&op) {
                if op == "forget" {
                    if let Some(arr) = obj.get("clips").and_then(Value::as_array) {
                        for id in arr.iter().filter_map(Value::as_i64) {
                            forgotten.push(id);
                        }
                    }
                }
                sanitized_changes.push(ch.clone());
            } else {
                return Err(format!("Studio does not support the library change \"{op}\"."));
            }
        }
        let mut payload = json!({
            "library": plain_abs(&lib)?,
            "changes": sanitized_changes,
        });
        if let Some(rev) = a.expected_revision {
            payload["expected_revision"] = json!(rev);
        }

        let stop = AtomicBool::new(false);
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let run_res = go(root, &tmp_folder, "library-edit", &payload, &stop);
        let out = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => scrub_error(&msg, &[&work, &lib]),
                _ => "Edit cancelled. Nothing was changed.".into(),
            })?;
            for id in forgotten {
                remove_registered_clip(root, project, id);
            }
            Ok(json!({
                "revision_before": raw["revision_before"].as_i64().unwrap_or(0),
                "revision": raw["revision"].as_i64().unwrap_or(0),
                "changes": raw["changes"].clone(),
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn library_check(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: CheckAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the library check request and try again.")?;
        let lib = library_path(root, project, false)?;
        if !lib.is_file() {
            return Err("There is no library here yet. Scan a folder first.".into());
        }
        let payload = json!({
            "library": plain_abs(&lib)?,
            "backup": a.backup,
        });
        let stop = AtomicBool::new(false);
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let run_res = go(root, &tmp_folder, "library-check", &payload, &stop);
        let out = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => scrub_error(&msg, &[&work, &lib]),
                _ => "Check cancelled.".into(),
            })?;
            let backup = if a.backup {
                stage_backup(root, project, &work)?
            } else {
                None
            };
            Ok(json!({
                "revision": raw["revision"].as_i64().unwrap_or(0),
                "clips": raw["clips"].as_u64().unwrap_or(0),
                "missing": raw["missing"].as_u64().unwrap_or(0),
                "changed": raw["changed"].as_u64().unwrap_or(0),
                "missing_clips": scrub_id_path_list(raw.get("missing_clips")),
                "changed_clips": scrub_id_path_list(raw.get("changed_clips")),
                "backup": backup,
                "seconds": raw["seconds"].as_f64().unwrap_or(0.0),
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn library_backup_save(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        owner: usize,
    ) -> StudioResult<Value> {
        let a: SaveBackupAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Create a fresh library backup first.")?;
        let (path, sha256) = unseal_backup_token(&a.token, root, project)?;
        handoff::save_copy(owner, &path, Some(&sha256))
    }

    pub(super) fn library_duplicates(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: DupesAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the duplicate search settings and try again.")?;
        let lib = library_path(root, project, false)?;
        if !lib.is_file() {
            return Err("There is no library here yet. Scan a folder first.".into());
        }
        let mut payload = json!({
            "library": plain_abs(&lib)?,
            "quick": a.quick,
        });
        if let Some(max_new) = a.max_new {
            payload["max_new"] = json!(max_new);
        }
        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let run_res = go(root, &tmp_folder, "library-duplicates", &payload, stop.flag());
        let out = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => scrub_error(&msg, &[&work, &lib]),
                _ => "Duplicate search cancelled. Finished fingerprints are kept.".into(),
            })?;
            let scrubbed = scrub_duplicate_value(root, project, raw, &[&work, &lib]);
            Ok(json!({
                "revision": scrubbed["revision"].as_i64().unwrap_or(0),
                "groups": scrubbed["groups"].as_array().cloned().unwrap_or_default(),
                "unsure": scrubbed["unsure"].as_array().cloned().unwrap_or_default(),
                "same_file": scrubbed["same_file"].as_array().cloned().unwrap_or_default(),
                "unreadable": scrubbed["unreadable"].as_array().cloned().unwrap_or_default(),
                "skipped": scrubbed["skipped"].as_array().cloned().unwrap_or_default(),
                "clips": scrubbed["clips"].as_u64().unwrap_or(0),
                "sound_only": scrubbed["sound_only"].as_u64().unwrap_or(0),
                "waiting": scrubbed["waiting"].as_u64().unwrap_or(0),
                "compared_pairs": scrubbed["compared_pairs"].as_u64().unwrap_or(0),
                "possible_pairs": scrubbed["possible_pairs"].as_u64().unwrap_or(0),
                "fingerprinted": scrubbed["fingerprinted"].as_u64().unwrap_or(0),
                "sound_read": scrubbed["sound_read"].as_u64().unwrap_or(0),
                "seconds": scrubbed["seconds"].as_f64().unwrap_or(0.0),
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn library_prepare_import(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
    ) -> StudioResult<Value> {
        let a: PrepareImportAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Choose clips from the library to add.")?;
        if a.clip_ids.is_empty() || a.clip_ids.len() > MAX_IMPORT_CLIPS {
            return Err("Add between 1 and 64 clips at a time.".into());
        }
        let mut seen = HashSet::new();
        let mut tickets = Vec::with_capacity(a.clip_ids.len());
        for id in a.clip_ids {
            if !seen.insert(id) {
                continue;
            }
            let path = lookup_clip(root, project, id)
                .ok_or("Refresh the media library before adding this clip.")?;
            tickets.push(handoff::seal_relink(&path, root)?);
        }
        Ok(json!({ "tickets": tickets }))
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn path_scrubbing_removes_drive_letters_and_raw_paths() {
        let (name, folder) = safe_name_and_folder(r"\\?\C:\Users\Alice\Videos\Trip\Day1\ShotA.mp4");
        assert_eq!(name, "ShotA.mp4");
        assert_eq!(folder, "Trip/Day1");

        let msg = scrub_paths_text(
            r"This file is back: C:\Users\Alice\Videos\Trip\ShotA.mp4. Scan its folder again first.",
            &[],
        );
        assert!(!msg.contains(r"C:\") && !msg.contains("Alice"));
        assert!(msg.contains("ShotA.mp4"));

        let root = tempfile::tempdir().unwrap();
        let proj = Uuid::new_v4().to_string();
        let raw = json!({
            "library": r"C:\Secret\library.lclib",
            "groups": [{
                "kind": "exact",
                "score": 1.0,
                "reason": "Identical",
                "others": [
                    {"id": 1, "path": r"C:\Users\Alice\Media\A\Alpha.mp4", "size": 100},
                    {"id": 2, "path": r"C:\Users\Alice\Media\B\AlphaCopy.mp4", "size": 100},
                ],
                "matches": [{"clips": ["Alpha.mp4", "AlphaCopy.mp4"], "reason": "Identical"}],
            }],
            "unsure": [{
                "clips": [
                    {"id": 1, "path": r"C:\Users\Alice\Media\A\Alpha.mp4"},
                    {"id": 3, "path": r"C:\Users\Alice\Media\C\Beta.mp4"},
                ],
                "reason": "Version",
            }],
            "same_file": [{"clips": ["Alpha.mp4", "Link.mp4"], "reason": "Same file"}],
            "unreadable": [{"id": 4, "path": r"C:\Users\Alice\Media\Bad.mp4", "reason": "Damaged"}],
            "skipped": [{"id": 5, "path": r"C:\Users\Alice\Media\Gone.mp4", "reason": "Missing"}],
        });
        let clean = scrub_duplicate_value(root.path(), &proj, raw, &[]);
        let text = clean.to_string();
        assert!(!text.contains(r"C:\") && !text.contains("Alice") && !text.contains("Secret"));
        assert_eq!(clean["groups"][0]["others"][0]["name"], "Alpha.mp4");
        assert_eq!(clean["groups"][0]["others"][0]["folder_hint"], "Media/A");
    }

    #[test]
    fn relink_rejects_raw_paths_and_scan_rejects_internal_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let proj = Uuid::new_v4().to_string();
        let lib = library_path(dir.path(), &proj, true).unwrap();
        fs::write(&lib, b"stub").unwrap();
        let desk = Desk::default();
        let noop: RunSub = |_, _, _, _, _| Ok(json!({}));
        let err = desk
            .library_edit(
                dir.path(),
                &proj,
                &json!({"changes": [{"do": "relink", "clip": 1, "path": r"C:\Secret\x.mp4"}]}),
                noop,
            )
            .unwrap_err();
        assert!(err.contains("Raw paths are not accepted"), "{err}");

        let base = artifact_dir(dir.path());
        for internal in ["media-libraries", "producer-jobs", "review-auth"] {
            let p = base.join(internal);
            fs::create_dir_all(&p).unwrap();
            assert!(overlaps_internal(&p, dir.path()), "{internal}");
            let nested = p.join("sub");
            fs::create_dir_all(&nested).unwrap();
            assert!(overlaps_internal(&nested, dir.path()), "{internal}/sub");
        }
        assert!(overlaps_internal(&base, dir.path()));
        let safe = dir.path().join("external-media");
        fs::create_dir_all(&safe).unwrap();
        assert!(!overlaps_internal(&safe, dir.path()));
    }

    #[test]
    fn backup_token_enforces_project_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let proj_a = Uuid::new_v4().to_string();
        let proj_b = Uuid::new_v4().to_string();
        let work = dir.path().join("fake-work");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("library-backup.lclib"), b"SQLite format 3\0backup").unwrap();
        let staged = stage_backup(dir.path(), &proj_a, &work).unwrap().unwrap();
        let token = staged["token"].as_str().unwrap();
        assert!(unseal_backup_token(token, dir.path(), &proj_a).is_ok());
        let err = unseal_backup_token(token, dir.path(), &proj_b).unwrap_err();
        assert!(err.contains("another project"), "{err}");
    }
}
