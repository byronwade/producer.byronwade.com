//! Pre-flight exact-frame + media check (`frame-check`) and edit-vs-script/brief
//! audit (`story-check`) via `media-check`, reusing Studio's own `studio_movie.py`
//! renderer with zero second renderer, inline base64 PNG proofs/evidence, and zero
//! raw filesystem paths exposed to the page.
use super::{
    discard, fresh, is_link, run, speech,
    tools::{explain, Takes},
    Desk, Status,
};
use crate::{artifact_dir, movie::handoff, programs, StudioResult};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use uuid::Uuid;

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_PREVIEW_B64: usize = 16 * 1024 * 1024;
const MAX_OUTPUT_PNG_BYTES: u64 = 6 * 1024 * 1024;
const MAX_EVIDENCE_PNGS: usize = 24;
const MAX_MOVIE_TRACKS: usize = 128;
const MAX_MOVIE_CLIPS: usize = 20_000;
const MAX_MOVIE_ASSETS: usize = 4_096;
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 24,
    output: 1024 * MB,
    reserve: 512 * MB,
    idle: 600.,
};
const ALLOWED_CHECKS: &[&str] = &[
    "missing_shots",
    "repeated_shots",
    "scene_order",
    "titles",
    "missing_lines",
    "continuity",
];
const INTERNAL_SUBDIRS: &[&str] = &[
    "media-libraries",
    "producer-jobs",
    "productions",
    "interchange-stage",
    "review-auth",
    "webview",
    crate::ai_chat::ACCOUNT_FOLDER,
    crate::startup::WINDOW_FOLDER,
];
const ALLOWED_PROFILES: &[&str] = &[
    "web",
    "hevc",
    "av1",
    "vp9",
    "mkv",
    "quicktime",
    "prores",
    "alpha",
    "dnx",
    "lossless",
    "transport",
    "archive",
    "gif",
    "webp",
    "wav",
    "flac",
    "aiff",
    "mp3",
    "m4a",
    "opus",
    "ogg",
    "aac",
    "png",
    "jpg",
    "tiff",
    "exr",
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
    let exe = speech::tool(root, "media-check").map_err(run::Stopped::Failed)?;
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

fn overlaps_internal(path: &Path, root: &Path) -> bool {
    let base = artifact_dir(root);
    let cand_raw = fold_path(path);
    let cand_real = path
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
                if c == i || c.starts_with(&(i.clone() + "/")) {
                    return true;
                }
            }
        }
    }
    false
}

fn find_renderer(root: &Path) -> StudioResult<PathBuf> {
    let mut candidates = vec![root.join("scripts/studio_movie.py")];
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().skip(1).take(6) {
            candidates.push(anc.join("scripts/studio_movie.py"));
        }
    }
    for anc in root.ancestors().skip(1).take(6) {
        candidates.push(anc.join("scripts/studio_movie.py"));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file() && !is_link(p))
        .ok_or("Studio's movie renderer was not found. Reinstall Studio to restore it.".into())
}

fn find_python(root: &Path) -> StudioResult<PathBuf> {
    let rels = [
        "bin/python/python.exe",
        ".runtime/Scripts/python.exe",
        "bin/python3",
        ".runtime/bin/python3",
    ];
    let mut candidates: Vec<PathBuf> = Vec::new();
    for rel in rels {
        candidates.push(root.join(rel));
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().skip(1).take(6) {
            for rel in rels {
                candidates.push(anc.join(rel));
            }
        }
    }
    if let Some(env_py) = std::env::var_os("PRODUCER_PYTHON") {
        candidates.push(PathBuf::from(env_py));
    }
    candidates.push(crate::producer_bridge::python());
    candidates.push(programs::find("python"));
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("python.exe"));
            candidates.push(dir.join("python3"));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
        .ok_or("Python was not found. Studio's movie renderer needs it.".into())
}

fn safe_name_from_raw(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix(r"\\?\")
        .or_else(|| raw.trim().strip_prefix("//?/"))
        .unwrap_or_else(|| raw.trim());
    let norm = trimmed.replace('\\', "/");
    norm.split('/')
        .rev()
        .find(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
        .unwrap_or("file")
        .to_owned()
}

fn scrub_paths_text(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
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
                    if rest.starts_with("is ")
                        || rest.starts_with("was ")
                        || rest.starts_with("has ")
                        || rest.starts_with("cannot ")
                        || rest.starts_with("could ")
                    {
                        break;
                    }
                }
                end += 1;
            }
            let slice = raw[i..end].trim_end_matches(|c| matches!(c, '.' | ',' | ';'));
            out.push_str(&safe_name_from_raw(slice));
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

fn clean_opt(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        String::new()
    } else {
        scrub_paths_text(raw, folders)
    }
}

fn scrub_error(raw: &str, folders: &[&Path]) -> String {
    let scrubbed = scrub_paths_text(raw, folders);
    let explained = explain(Takes::Clip, &scrubbed).text;
    scrub_paths_text(&explained, folders)
}

fn decode_preview_png(raw: &str) -> StudioResult<Vec<u8>> {
    let b64 = raw
        .trim()
        .strip_prefix("data:image/png;base64,")
        .unwrap_or_else(|| raw.trim());
    if b64.is_empty() || b64.len() > MAX_PREVIEW_B64 {
        return Err("The preview image is too large or empty.".into());
    }
    let bytes = STANDARD
        .decode(b64)
        .map_err(|_| "The preview image could not be read.")?;
    if bytes.len() < PNG_MAGIC.len() || &bytes[..8] != PNG_MAGIC {
        return Err("The preview image must be a PNG picture.".into());
    }
    Ok(bytes)
}

fn encode_work_png(raw_path: &str, work: &Path) -> Option<String> {
    if raw_path.trim().is_empty() {
        return None;
    }
    let path = Path::new(raw_path);
    if is_link(path) || !path.is_file() || !handoff::is_inside_dir(path, work) {
        return None;
    }
    let len = fs::metadata(path).ok()?.len();
    if len < PNG_MAGIC.len() as u64 || len > MAX_OUTPUT_PNG_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(len as usize);
    File::open(path).ok()?.read_to_end(&mut bytes).ok()?;
    if bytes.len() < 8 || &bytes[..8] != PNG_MAGIC {
        return None;
    }
    Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}

fn prepare_movie_and_entries(movie_in: &Value, root: &Path) -> StudioResult<(Value, Vec<Value>)> {
    if movie_in["format"] != "producer.movie/1" {
        return Err("Open a Producer movie to run a pre-flight check.".into());
    }
    if movie_in["tracks"]
        .as_array()
        .is_some_and(|a| a.len() > MAX_MOVIE_TRACKS)
        || movie_in["clips"]
            .as_array()
            .is_some_and(|a| a.len() > MAX_MOVIE_CLIPS)
        || movie_in["assets"]
            .as_array()
            .is_some_and(|a| a.len() > MAX_MOVIE_ASSETS)
    {
        return Err("This movie is too large for one pre-flight check.".into());
    }
    let mut movie = movie_in.clone();
    let mut entries = Vec::new();
    if let Some(assets) = movie.get_mut("assets").and_then(Value::as_array_mut) {
        for asset in assets.iter_mut() {
            let Some(obj) = asset.as_object_mut() else {
                continue;
            };
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            // Never trust raw filesystem paths sent by the page.
            obj.remove("path");
            let grant = obj
                .remove("grant")
                .and_then(|v| v.as_str().map(str::to_owned));
            if let Some(ticket) = grant.filter(|t| !t.is_empty()) {
                let holder = json!({ "grant": ticket });
                let resolved = handoff::unseal_media_path(&holder)?;
                if is_link(&resolved) || overlaps_internal(&resolved, root) {
                    return Err("Studio cannot check a file from that folder.".into());
                }
                if !id.is_empty() {
                    entries.push(json!({
                        "id": id,
                        "path": plain_abs(&resolved)?,
                    }));
                }
            }
        }
    }
    Ok((movie, entries))
}

fn sanitize_script(script: &Value) -> StudioResult<Value> {
    if script.is_null() {
        return Ok(Value::Null);
    }
    let root = script
        .as_object()
        .ok_or("The script or brief must be a JSON object.")?;
    let check_forbidden = |obj: &Map<String, Value>| -> StudioResult<()> {
        if obj.contains_key("files") || obj.contains_key("reference") {
            return Err(
                "Script and brief inputs cannot reference local file paths (files or reference)."
                    .into(),
            );
        }
        Ok(())
    };
    fn clean_text_or_obj(val: &Value, allowed: &[&str], check_f: &impl Fn(&Map<String, Value>) -> StudioResult<()>) -> StudioResult<Value> {
        match val {
            Value::String(s) => Ok(json!(s)),
            Value::Object(m) => {
                check_f(m)?;
                let mut out = Map::new();
                for &k in allowed {
                    if let Some(v) = m.get(k) {
                        out.insert(k.to_owned(), v.clone());
                    }
                }
                Ok(Value::Object(out))
            }
            _ => Err("Invalid entry in script or brief.".into()),
        }
    }
    check_forbidden(root)?;
    let mut out = Map::new();
    if let Some(scenes) = root.get("scenes").and_then(Value::as_array) {
        let mut clean_scenes = Vec::new();
        for sc in scenes.iter().take(500) {
            let m = sc.as_object().ok_or("Each scene must be an object.")?;
            check_forbidden(m)?;
            let mut sm = Map::new();
            for &k in &["id", "number", "heading", "line", "intercut", "omitted"] {
                if let Some(v) = m.get(k) {
                    sm.insert(k.to_owned(), v.clone());
                }
            }
            if let Some(elems) = m.get("elements").and_then(Value::as_array) {
                let mut ce = Vec::new();
                for el in elems.iter().take(5000) {
                    ce.push(clean_text_or_obj(el, &["kind", "text", "speaker", "line"], &check_forbidden)?);
                }
                sm.insert("elements".into(), Value::Array(ce));
            }
            for &k in &["lines", "titles"] {
                if let Some(arr) = m.get(k).and_then(Value::as_array) {
                    let mut cl = Vec::new();
                    for item in arr.iter().take(2000) {
                        cl.push(clean_text_or_obj(item, &["text", "speaker", "line", "scene"], &check_forbidden)?);
                    }
                    sm.insert(k.into(), Value::Array(cl));
                }
            }
            if let Some(shots) = m.get("shots").and_then(Value::as_array) {
                let mut cs = Vec::new();
                for sh in shots.iter().take(2000) {
                    cs.push(clean_text_or_obj(sh, &["id", "number", "scene", "description", "required", "line"], &check_forbidden)?);
                }
                sm.insert("shots".into(), Value::Array(cs));
            }
            clean_scenes.push(Value::Object(sm));
        }
        out.insert("scenes".into(), Value::Array(clean_scenes));
    }
    for &k in &["lines", "titles"] {
        if let Some(arr) = root.get(k).and_then(Value::as_array) {
            let mut cl = Vec::new();
            for item in arr.iter().take(5000) {
                cl.push(clean_text_or_obj(item, &["text", "speaker", "line", "scene"], &check_forbidden)?);
            }
            out.insert(k.into(), Value::Array(cl));
        }
    }
    if let Some(shots) = root.get("shots").and_then(Value::as_array) {
        let mut cs = Vec::new();
        for sh in shots.iter().take(2000) {
            cs.push(clean_text_or_obj(sh, &["id", "number", "scene", "description", "required", "line"], &check_forbidden)?);
        }
        out.insert("shots".into(), Value::Array(cs));
    }
    if let Some(chars) = root.get("characters").and_then(Value::as_array) {
        let mut cc = Vec::new();
        for ch in chars.iter().take(500) {
            cc.push(clean_text_or_obj(ch, &["name"], &check_forbidden)?);
        }
        out.insert("characters".into(), Value::Array(cc));
    }
    if let Some(names) = root.get("names_to_spell").and_then(Value::as_array) {
        let cn: Vec<Value> = names
            .iter()
            .take(500)
            .filter_map(|v| v.as_str().map(|s| json!(s)))
            .collect();
        out.insert("names_to_spell".into(), Value::Array(cn));
    }
    Ok(Value::Object(out))
}

fn collect_project_transcripts(
    desk: &Desk,
    root: &Path,
    project: &str,
    entries: &[Value],
) -> Value {
    let mut by_id: HashMap<&str, &str> = HashMap::new();
    for e in entries {
        if let (Some(id), Some(p)) = (e["id"].as_str(), e["path"].as_str()) {
            by_id.insert(id, p);
        }
    }
    let Ok(shelf) = desk.shelf(root) else {
        return json!({});
    };
    let mut map = Map::new();
    for job in shelf.jobs.iter().rev() {
        let r = &job.record;
        if r.project != project || r.tool != speech::TOOL || r.status != Status::Done {
            continue;
        }
        let Some(entry_path) = by_id.get(r.subject.as_str()).copied() else {
            continue;
        };
        if map.contains_key(entry_path) {
            continue;
        }
        let Some(raw_words) = r.result["words"].as_array() else {
            continue;
        };
        let words: Vec<Value> = raw_words
            .iter()
            .filter_map(|w| {
                if let Some(obj) = w.as_object() {
                    let text = obj.get("text")?.as_str()?;
                    let start = obj.get("start")?.as_f64()?;
                    let end = obj.get("end")?.as_f64()?;
                    Some(json!({"text": text, "start": start, "end": end}))
                } else if let Some(arr) = w.as_array() {
                    let text = arr.first()?.as_str()?;
                    let start = arr.get(1)?.as_f64()?;
                    let end = arr.get(2)?.as_f64()?;
                    Some(json!({"text": text, "start": start, "end": end}))
                } else {
                    None
                }
            })
            .collect();
        if !words.is_empty() {
            map.insert(entry_path.to_owned(), json!({"words": words}));
        }
    }
    Value::Object(map)
}

fn scrub_frame_result(raw: Value, work: &Path, folders: &[&Path]) -> Value {
    let mut out = raw;
    if let Some(obj) = out.as_object_mut() {
        obj.remove("renderer");
        for key in ["summary", "covers"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str).map(str::to_owned) {
                obj.insert(key.into(), json!(clean_opt(&s, folders)));
            }
        }
        if let Some(notes) = obj.get_mut("notes").and_then(Value::as_array_mut) {
            for n in notes.iter_mut() {
                if let Some(s) = n.as_str() {
                    *n = json!(clean_opt(s, folders));
                }
            }
        }
        if let Some(media) = obj.get_mut("media").and_then(Value::as_array_mut) {
            for row in media.iter_mut() {
                if let Some(m) = row.as_object_mut() {
                    if let Some(Value::String(p)) = m.remove("path") {
                        m.entry("name".to_owned())
                            .or_insert_with(|| json!(safe_name_from_raw(&p)));
                    }
                    if let Some(s) = m.get("note").and_then(Value::as_str).map(str::to_owned) {
                        m.insert("note".into(), json!(clean_opt(&s, folders)));
                    }
                    if let Some(s) = m.get("problem").and_then(Value::as_str).map(str::to_owned) {
                        m.insert("problem".into(), json!(clean_opt(&s, folders)));
                    }
                }
            }
        }
        if let Some(frame) = obj.get_mut("frame").and_then(Value::as_object_mut) {
            frame.remove("file");
            if let Some(Value::String(pic)) = frame.remove("picture") {
                if let Some(data_url) = encode_work_png(&pic, work) {
                    frame.insert("picture_data".into(), json!(data_url));
                }
            }
            if let Some(s) = frame.get("why_not").and_then(Value::as_str).map(str::to_owned) {
                frame.insert("why_not".into(), json!(clean_opt(&s, folders)));
            }
        }
        for section in ["preview", "source"] {
            if let Some(sec) = obj.get_mut(section).and_then(Value::as_object_mut) {
                if let Some(Value::String(pic)) = sec.remove("picture") {
                    if let Some(data_url) = encode_work_png(&pic, work) {
                        sec.insert("picture_data".into(), json!(data_url));
                    }
                }
                if let Some(Value::Array(closes)) = sec.remove("close_ups") {
                    let encoded: Vec<Value> = closes
                        .iter()
                        .take(4)
                        .filter_map(|v| v.as_str())
                        .filter_map(|p| encode_work_png(p, work))
                        .map(|d| json!(d))
                        .collect();
                    if !encoded.is_empty() {
                        sec.insert("close_up_data".into(), Value::Array(encoded));
                    }
                }
                for key in ["message", "why", "limits"] {
                    if let Some(s) = sec.get(key).and_then(Value::as_str).map(str::to_owned) {
                        sec.insert(key.into(), json!(clean_opt(&s, folders)));
                    }
                }
            }
        }
    }
    out
}

fn scrub_story_result(raw: Value, work: &Path, folders: &[&Path]) -> Value {
    let mut out = raw;
    if let Some(obj) = out.as_object_mut() {
        for key in ["summary", "limits"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str).map(str::to_owned) {
                obj.insert(key.into(), json!(clean_opt(&s, folders)));
            }
        }
        if let Some(edit) = obj.get_mut("edit").and_then(Value::as_object_mut) {
            edit.remove("picture");
        }
        if let Some(notes) = obj.get_mut("notes").and_then(Value::as_array_mut) {
            for n in notes.iter_mut() {
                if let Some(s) = n.as_str() {
                    *n = json!(clean_opt(s, folders));
                }
            }
        }
        if let Some(checks) = obj.get_mut("checks").and_then(Value::as_object_mut) {
            for v in checks.values_mut() {
                if let Some(cm) = v.as_object_mut() {
                    for key in ["why", "note"] {
                        if let Some(s) = cm.get(key).and_then(Value::as_str).map(str::to_owned) {
                            cm.insert(key.into(), json!(clean_opt(&s, folders)));
                        }
                    }
                }
            }
        }
        let mut encoded_count = 0usize;
        if let Some(flags) = obj.get_mut("flags").and_then(Value::as_array_mut) {
            for f in flags.iter_mut() {
                let Some(fm) = f.as_object_mut() else {
                    continue;
                };
                for key in ["message", "because"] {
                    if let Some(s) = fm.get(key).and_then(Value::as_str).map(str::to_owned) {
                        fm.insert(key.into(), json!(clean_opt(&s, folders)));
                    }
                }
                if let Some(evidence) = fm.get_mut("evidence").and_then(Value::as_array_mut) {
                    for ev in evidence.iter_mut() {
                        let Some(em) = ev.as_object_mut() else {
                            continue;
                        };
                        if let Some(Value::String(pic)) = em.remove("picture") {
                            if encoded_count < MAX_EVIDENCE_PNGS {
                                if let Some(data_url) = encode_work_png(&pic, work) {
                                    em.insert("picture_data".into(), json!(data_url));
                                    encoded_count += 1;
                                }
                            }
                        }
                        if let Some(s) = em.get("shows").and_then(Value::as_str).map(str::to_owned) {
                            em.insert("shows".into(), json!(clean_opt(&s, folders)));
                        }
                    }
                }
            }
        }
    }
    out
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameAsked {
    movie: Value,
    playhead: i64,
    profile: Option<String>,
    #[serde(default)]
    options: Value,
    preview_png: Option<String>,
    search_frames: Option<i64>,
    read_seconds: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoryAsked {
    movie: Value,
    #[serde(default)]
    script: Value,
    #[serde(default)]
    labels: Value,
    checks: Option<Vec<String>>,
    allow_repeats: Option<Vec<String>>,
}

impl Desk {
    pub(super) fn stop_check(&self) -> StudioResult<Value> {
        if let Ok(guard) = stop_slot().lock() {
            if let Some(flag) = guard.as_ref() {
                flag.store(true, Ordering::Release);
            }
        }
        Ok(json!({"stopped": true}))
    }

    pub(super) fn check_frame(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: FrameAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the frame check settings and try again.")?;
        if a.playhead < 0 {
            return Err("Playhead must be at frame 0 or later.".into());
        }
        let profile = a.profile.as_deref().unwrap_or("web");
        if !ALLOWED_PROFILES.contains(&profile) {
            return Err("Choose a supported export format.".into());
        }
        let search_frames = a.search_frames.unwrap_or(3);
        if !(0..=12).contains(&search_frames) {
            return Err("Search range must be between 0 and 12 frames.".into());
        }
        let read_seconds = a.read_seconds.unwrap_or(60.0);
        if !read_seconds.is_finite() || !(0.0..=600.0).contains(&read_seconds) {
            return Err("Media read limit must be between 0 and 600 seconds.".into());
        }
        let options = if a.options.is_null() {
            json!({})
        } else if a.options.is_object() {
            a.options
        } else {
            return Err("Export options must be a JSON object.".into());
        };
        let (movie, entries) = prepare_movie_and_entries(&a.movie, root)?;
        let renderer = find_renderer(root)?;
        let python = find_python(root)?;
        let preview_bytes = a
            .preview_png
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(decode_preview_png)
            .transpose()?;

        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let out = (|| -> StudioResult<Value> {
            let mut payload = json!({
                "movie": movie,
                "entries": entries,
                "playhead": a.playhead,
                "profile": profile,
                "options": options,
                "renderer": plain_abs(&renderer)?,
                "python": plain_abs(&python)?,
                "search_frames": search_frames,
                "read_seconds": read_seconds,
            });
            if let Some(bytes) = preview_bytes {
                let preview_path = work.join("preview-input.png");
                fs::write(&preview_path, bytes)
                    .map_err(|_| "Studio could not save the preview picture for checking.")?;
                payload["preview"] = json!(plain_abs(&preview_path)?);
            }
            let folders: [&Path; 3] = [&work, &renderer, &python];
            let raw = go(root, &tmp_folder, "frame-check", &payload, stop.flag()).map_err(
                |why| match why {
                    run::Stopped::Failed(msg) => scrub_error(&msg, &folders),
                    _ => "Frame check cancelled.".into(),
                },
            )?;
            Ok(scrub_frame_result(raw, &work, &folders))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn check_story(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: StoryAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the story check settings and try again.")?;
        let (movie, entries) = prepare_movie_and_entries(&a.movie, root)?;
        let script = sanitize_script(&a.script)?;
        let checks = match a.checks {
            Some(list) => {
                if list.is_empty()
                    || list
                        .iter()
                        .any(|c| !ALLOWED_CHECKS.contains(&c.as_str()))
                {
                    return Err("Choose at least one supported story check.".into());
                }
                list
            }
            None => ALLOWED_CHECKS.iter().map(|s| (*s).to_owned()).collect(),
        };
        let renderer = find_renderer(root)?;
        let python = find_python(root)?;
        let transcripts = collect_project_transcripts(self, root, project, &entries);

        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let out = (|| -> StudioResult<Value> {
            let mut payload = json!({
                "movie": movie,
                "entries": entries,
                "checks": checks,
                "renderer": plain_abs(&renderer)?,
                "python": plain_abs(&python)?,
            });
            if !script.is_null() {
                payload["script"] = script;
            }
            if a.labels.is_object() {
                payload["labels"] = a.labels;
            }
            if let Some(allowed) = a.allow_repeats {
                payload["allow_repeats"] = json!(allowed);
            }
            if transcripts.as_object().is_some_and(|m| !m.is_empty()) {
                payload["transcripts"] = transcripts;
            }
            let folders: [&Path; 3] = [&work, &renderer, &python];
            let raw = go(root, &tmp_folder, "story-check", &payload, stop.flag()).map_err(
                |why| match why {
                    run::Stopped::Failed(msg) => scrub_error(&msg, &folders),
                    _ => "Story check cancelled.".into(),
                },
            )?;
            Ok(scrub_story_result(raw, &work, &folders))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn script_sanitizer_rejects_file_and_reference_paths() {
        assert!(sanitize_script(&json!({"shots": [{"id": "1", "files": [r"C:\Secret\a.mp4"]}]})).is_err());
        assert!(sanitize_script(&json!({"shots": [{"id": "1", "reference": r"C:\Secret\ref.png"}]})).is_err());
        assert!(sanitize_script(&json!({"scenes": [{"number": "1", "shots": [{"id": "1", "files": []}]}]})).is_err());
        let ok = sanitize_script(&json!({
            "titles": ["Paris, 1943"],
            "names_to_spell": ["Paris"],
            "shots": [{"id": "1", "description": "Wide shot", "extra": "dropped"}],
        }))
        .unwrap();
        assert_eq!(ok["titles"][0], "Paris, 1943");
        assert!(ok["shots"][0].get("extra").is_none());
    }

    #[test]
    fn frame_and_story_scrubbing_encodes_pngs_and_strips_all_paths() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let outside = dir.path().join("outside.png");
        fs::create_dir_all(&work).unwrap();
        let mut fake_png = PNG_MAGIC.to_vec();
        fake_png.extend_from_slice(&[0, 0, 0, 0]);
        let inside = work.join("frame.png");
        fs::write(&inside, &fake_png).unwrap();
        fs::write(&outside, &fake_png).unwrap();

        assert!(encode_work_png(inside.to_str().unwrap(), &work)
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert!(encode_work_png(outside.to_str().unwrap(), &work).is_none());

        let raw_frame = json!({
            "ready_to_export": true,
            "summary": r"Checked C:\Users\Alice\ShotA.mp4 cleanly.",
            "renderer": {"name": "studio_movie.py", "sha256": "abc"},
            "media": [{"id": "a1", "path": r"C:\Users\Alice\ShotA.mp4", "status": "ok"}],
            "frame": {"number": 0, "file": r"C:\Secret\export.mp4", "picture": inside},
            "preview": {"result": "different", "picture": outside, "close_ups": [inside]},
        });
        let clean = scrub_frame_result(raw_frame, &work, &[&work]);
        let text = clean.to_string();
        assert!(!text.contains(r"C:\") && !text.contains("Alice") && !text.contains("Secret"));
        assert!(clean["frame"]["picture_data"].as_str().unwrap().starts_with("data:image/png;base64,"));
        assert!(clean["preview"].get("picture_data").is_none());
        assert_eq!(clean["preview"]["close_up_data"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn preview_png_decoder_rejects_non_png_payloads() {
        assert!(decode_preview_png(&STANDARD.encode(b"not a png")).is_err());
        let mut valid = PNG_MAGIC.to_vec();
        valid.extend_from_slice(&[1, 2, 3, 4]);
        let url = format!("data:image/png;base64,{}", STANDARD.encode(&valid));
        assert_eq!(decode_preview_png(&url).unwrap(), valid);
    }
}
