//! Rough assemblies via `media-assemble`: `script-assembly`, `selects`, `multicam`,
//! `highlights`, and `social`. Unseals every media source server-side through DPAPI
//! grants, rejects raw filesystem paths in inputs, auto-enriches from verified project
//! transcript/speaker/shot/beat/sync jobs when available, and recursively scrubs every
//! returned `"source"` path into `"asset_id"` and `"source_name"`.
use super::{discard, fresh, is_link, music, run, speakers, speech, sync, tools::{explain, Takes}, Desk, Status};
use crate::{artifact_dir, movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use uuid::Uuid;

const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 12,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 300.,
};
const PRESETS: &[&str] = &[
    "script-assembly",
    "selects",
    "multicam",
    "highlights",
    "social",
];
const MAX_TAKES: usize = 32;
const MAX_CAMERAS: usize = 16;
const MAX_WORDS: usize = 50_000;
const MAX_TURNS: usize = 10_000;
const MAX_BEATS_TIME: usize = 20_000;
const MAX_BEATS_SCRIPT: usize = 2_000;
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
    let exe = speech::tool(root, "media-assemble").map_err(run::Stopped::Failed)?;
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

fn fold_key(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix(r"\\?\")
        .or_else(|| raw.trim().strip_prefix("//?/"))
        .unwrap_or_else(|| raw.trim());
    let norm = trimmed.replace('\\', "/");
    let norm = norm.trim_end_matches('/');
    if cfg!(windows) {
        norm.to_ascii_lowercase()
    } else {
        norm.to_owned()
    }
}

fn fold_path(path: &Path) -> String {
    fold_key(&path.to_string_lossy())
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
    clean_opt(&explained, folders)
}

fn validate_asset_id(id: &str) -> StudioResult<String> {
    let s = id.trim();
    if s.is_empty() || s.len() > 80 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        return Err("Choose a valid clip from this movie.".into());
    }
    Ok(s.to_owned())
}

fn validate_uuid(id: &str, what: &str) -> StudioResult<()> {
    Uuid::parse_str(id).map_err(|_| format!("Choose a valid {what}."))?;
    Ok(())
}

fn unseal_media(
    media: &Value,
    root: &Path,
    sources: &mut Vec<handoff::Source>,
    path_to_asset: &mut HashMap<String, (String, String)>,
    id_to_path: &mut HashMap<String, String>,
) -> StudioResult<(String, String, String)> {
    let obj = media
        .as_object()
        .ok_or("Each recording needs a linked media item from this movie.")?;
    if obj.contains_key("file") || obj.contains_key("source") || obj.contains_key("path") {
        // Note: movie asset objects might omit `path`, but callers must never pass raw paths.
        return Err("Raw file paths cannot be sent to rough assembly. Use linked movie clips.".into());
    }
    let asset_id = validate_asset_id(obj.get("id").and_then(Value::as_str).unwrap_or(""))?;
    let src = handoff::linked(media)?;
    if is_link(src.path()) || overlaps_internal(src.path(), root) {
        return Err("Studio cannot assemble media from that folder.".into());
    }
    let plain = plain_abs(src.path())?;
    let display = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains(['\\', '/', ':']))
        .map(str::to_owned)
        .unwrap_or_else(|| safe_name_from_raw(&plain));
    path_to_asset.insert(fold_key(&plain), (asset_id.clone(), display.clone()));
    if let Ok(canon) = src.path().canonicalize() {
        path_to_asset.insert(fold_path(&canon), (asset_id.clone(), display.clone()));
    }
    id_to_path.insert(asset_id.clone(), plain.clone());
    sources.push(src);
    Ok((asset_id, plain, display))
}

fn validate_words_array(val: &Value) -> StudioResult<Vec<Value>> {
    let arr = val
        .as_array()
        .ok_or("Transcript words must be a list.")?;
    if arr.len() > MAX_WORDS {
        return Err("A take has too many transcript words for one assembly.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let (text, start, end, conf, speaker) = if let Some(obj) = item.as_object() {
            let t = obj
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 200)
                .ok_or("Each transcript word needs non-empty text.")?;
            let s = obj
                .get("start")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
                .ok_or("Each transcript word needs a valid start time.")?;
            let e = obj
                .get("end")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= s - 0.001 && *n < 1e6)
                .ok_or("Each transcript word needs a valid end time.")?;
            let c = obj
                .get("confidence")
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && (0.0..=1.0).contains(n));
            let sp = obj
                .get("speaker")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 80);
            (t.to_owned(), s, e.max(s), c, sp.map(str::to_owned))
        } else if let Some(a) = item.as_array() {
            let t = a
                .first()
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 200)
                .ok_or("Each transcript word needs non-empty text.")?;
            let s = a
                .get(1)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
                .ok_or("Each transcript word needs a valid start time.")?;
            let e = a
                .get(2)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= s - 0.001 && *n < 1e6)
                .ok_or("Each transcript word needs a valid end time.")?;
            (t.to_owned(), s, e.max(s), None, None)
        } else {
            return Err("Invalid transcript word entry.".into());
        };
        let mut w = Map::new();
        w.insert("text".into(), json!(text));
        w.insert("start".into(), json!(start));
        w.insert("end".into(), json!(end));
        if let Some(c) = conf {
            w.insert("confidence".into(), json!(c));
        }
        if let Some(sp) = speaker {
            w.insert("speaker".into(), json!(sp));
        }
        out.push(Value::Object(w));
    }
    Ok(out)
}

fn validate_turns_array(val: &Value) -> StudioResult<Vec<Value>> {
    let arr = val.as_array().ok_or("Speaker turns must be a list.")?;
    if arr.len() > MAX_TURNS {
        return Err("Too many speaker turns for one assembly.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item
            .as_object()
            .ok_or("Each speaker turn needs speaker, start, and end.")?;
        let speaker = obj
            .get("speaker")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 80)
            .ok_or("Each speaker turn needs a speaker name.")?;
        let start = obj
            .get("start")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
            .ok_or("Each speaker turn needs a valid start time.")?;
        let end = obj
            .get("end")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n >= start && *n < 1e6)
            .ok_or("Each speaker turn needs a valid end time.")?;
        out.push(json!({"speaker": speaker, "start": start, "end": end}));
    }
    Ok(out)
}

fn validate_shots_array(val: &Value) -> StudioResult<Vec<f64>> {
    let arr = val.as_array().ok_or("Shot changes must be a list of times.")?;
    if arr.len() > 20_000 {
        return Err("Too many shot changes for one assembly.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let t = item
            .as_f64()
            .or_else(|| item["start"].as_f64())
            .or_else(|| item["time"].as_f64())
            .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
            .ok_or("Each shot change must be a time in seconds.")?;
        out.push(t);
    }
    Ok(out)
}

fn reject_script_paths(node: &Value) -> StudioResult<()> {
    match node {
        Value::Object(m) => {
            for bad in ["file", "source", "path", "files", "reference", "transcript", "shots", "sync"] {
                if m.contains_key(bad) {
                    return Err(format!("Script inputs cannot include raw path field '{bad}'."));
                }
            }
            for v in m.values() {
                reject_script_paths(v)?;
            }
        }
        Value::Array(a) => {
            for v in a {
                reject_script_paths(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_script_obj(val: &Value) -> StudioResult<Value> {
    if val.is_null() {
        return Ok(Value::Null);
    }
    if val.is_string() {
        return Err("Send the script contents directly, not a file path.".into());
    }
    let root = val
        .as_object()
        .ok_or("The script must be a JSON object.")?;
    reject_script_paths(val)?;
    let scenes = root
        .get("scenes")
        .and_then(Value::as_array)
        .ok_or("A script object must include a scenes list.")?;
    if scenes.len() > 500 {
        return Err("Too many scenes for one assembly.".into());
    }
    let mut clean_scenes = Vec::with_capacity(scenes.len());
    for sc in scenes {
        let sm = sc.as_object().ok_or("Each scene must be an object.")?;
        let mut out_sc = Map::new();
        if let Some(n) = sm.get("number") {
            out_sc.insert("number".into(), n.clone());
        }
        let elems = sm
            .get("elements")
            .and_then(Value::as_array)
            .ok_or("Each scene needs an elements list.")?;
        if elems.len() > MAX_BEATS_SCRIPT {
            return Err("Too many script elements in one scene.".into());
        }
        let mut clean_elems = Vec::with_capacity(elems.len());
        for el in elems {
            let em = el.as_object().ok_or("Each script element must be an object.")?;
            let mut ce = Map::new();
            for k in ["id", "kind", "text", "speaker"] {
                if let Some(v) = em.get(k) {
                    ce.insert(k.into(), v.clone());
                }
            }
            clean_elems.push(Value::Object(ce));
        }
        out_sc.insert("elements".into(), Value::Array(clean_elems));
        clean_scenes.push(Value::Object(out_sc));
    }
    Ok(json!({ "scenes": clean_scenes }))
}

fn validate_script_beats(val: &Value) -> StudioResult<Vec<Value>> {
    let arr = val.as_array().ok_or("Beats must be a list.")?;
    if arr.len() > MAX_BEATS_SCRIPT {
        return Err("Too many script beats for one assembly.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        match item {
            Value::String(s) => {
                if s.trim().is_empty() || s.len() > 4000 {
                    return Err("Each beat needs concise non-empty text.".into());
                }
                out.push(json!({"text": s.trim()}));
            }
            Value::Object(m) => {
                for bad in ["file", "source", "path"] {
                    if m.contains_key(bad) {
                        return Err("Script beats cannot contain file paths.".into());
                    }
                }
                let text = m
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.len() <= 4000)
                    .ok_or("Each beat needs non-empty text.")?;
                let mut cb = Map::new();
                cb.insert("text".into(), json!(text));
                for k in ["id", "kind", "speaker", "scene"] {
                    if let Some(v) = m.get(k).filter(|v| !v.is_null()) {
                        cb.insert(k.into(), v.clone());
                    }
                }
                out.push(Value::Object(cb));
            }
            _ => return Err("Each beat must be text or an object.".into()),
        }
    }
    Ok(out)
}

fn validate_beat_times(val: &Value) -> StudioResult<Vec<f64>> {
    let arr = val.as_array().ok_or("Beat times must be a list of seconds.")?;
    if arr.len() > MAX_BEATS_TIME {
        return Err("Too many beat times for one assembly.".into());
    }
    let mut out = Vec::with_capacity(arr.len());
    for v in arr {
        let t = v
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0 && *n < 1e6)
            .ok_or("Each beat time must be in seconds.")?;
        out.push(t);
    }
    out.sort_by(f64::total_cmp);
    Ok(out)
}

fn words_from_job(raw_words: &Value) -> Vec<Value> {
    let Some(arr) = raw_words.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .take(MAX_WORDS)
        .filter_map(|w| {
            if let Some(obj) = w.as_object() {
                let text = obj.get("text")?.as_str()?.trim();
                let start = obj.get("start")?.as_f64()?;
                let end = obj.get("end")?.as_f64()?;
                if text.is_empty() || !start.is_finite() || !end.is_finite() || start < 0.0 {
                    return None;
                }
                let mut item = json!({"text": text, "start": start, "end": end.max(start)});
                if let Some(c) = obj.get("confidence").and_then(Value::as_f64).filter(|n| n.is_finite()) {
                    item["confidence"] = json!(c);
                }
                if let Some(sp) = obj.get("speaker").and_then(Value::as_str) {
                    item["speaker"] = json!(sp);
                }
                Some(item)
            } else if let Some(a) = w.as_array() {
                let text = a.first()?.as_str()?.trim();
                let start = a.get(1)?.as_f64()?;
                let end = a.get(2)?.as_f64()?;
                if text.is_empty() || !start.is_finite() || !end.is_finite() || start < 0.0 {
                    return None;
                }
                Some(json!({"text": text, "start": start, "end": end.max(start)}))
            } else {
                None
            }
        })
        .collect()
}

fn turns_from_result(res: &Value) -> Vec<Value> {
    let mut labels: HashMap<&str, &str> = HashMap::new();
    if let Some(sp_list) = res["speakers"].as_array() {
        for sp in sp_list {
            if let Some(id) = sp["id"].as_str() {
                let name = sp["name"]
                    .as_str()
                    .or_else(|| sp["label"].as_str())
                    .unwrap_or(id);
                labels.insert(id, name);
            }
        }
    }
    res["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_TURNS)
        .filter_map(|t| {
            let sp_id = t["speaker"].as_str()?;
            let start = t["start"].as_f64()?;
            let end = t["end"].as_f64()?;
            if !start.is_finite() || !end.is_finite() || start < 0.0 || end < start {
                return None;
            }
            let speaker = labels.get(sp_id).copied().unwrap_or(sp_id);
            Some(json!({"speaker": speaker, "start": start, "end": end}))
        })
        .collect()
}

fn find_project_words(desk: &Desk, root: &Path, project: &str, asset_id: &str) -> Vec<Value> {
    let Ok(shelf) = desk.shelf(root) else {
        return Vec::new();
    };
    for job in shelf.jobs.iter().rev() {
        let r = &job.record;
        if r.project == project
            && r.tool == speech::TOOL
            && r.status == Status::Done
            && r.subject == asset_id
        {
            let words = words_from_job(&r.result["words"]);
            if !words.is_empty() {
                return words;
            }
        }
    }
    Vec::new()
}

fn find_project_shots(desk: &Desk, root: &Path, project: &str, asset_id: &str) -> Vec<f64> {
    let Ok(shelf) = desk.shelf(root) else {
        return Vec::new();
    };
    for job in shelf.jobs.iter().rev() {
        let r = &job.record;
        if r.project == project
            && r.tool == "shots"
            && r.status == Status::Done
            && r.subject == asset_id
        {
            if let Some(cuts) = r.result["cuts"].as_array() {
                return cuts
                    .iter()
                    .take(20_000)
                    .filter_map(|c| c["time"].as_f64().filter(|t| t.is_finite() && *t > 0.05))
                    .collect();
            }
        }
    }
    Vec::new()
}

fn load_project_speakers(
    desk: &Desk,
    root: &Path,
    project: &str,
    job_id: Option<&str>,
    subject_hint: Option<&str>,
) -> StudioResult<Vec<Value>> {
    let shelf = desk.shelf(root)?;
    if let Some(id) = job_id {
        validate_uuid(id, "speakers job")?;
        let job = shelf
            .jobs
            .iter()
            .find(|j| j.record.id == id && j.record.project == project)
            .ok_or("Choose a speakers job from this project.")?;
        if job.record.tool != speakers::TOOL || job.record.status != Status::Done {
            return Err("Wait for speaker detection to finish first.".into());
        }
        return Ok(turns_from_result(&job.record.result));
    }
    if let Some(subj) = subject_hint {
        if let Some(job) = shelf.jobs.iter().rev().find(|j| {
            j.record.project == project
                && j.record.tool == speakers::TOOL
                && j.record.status == Status::Done
                && j.record.subject == subj
        }) {
            return Ok(turns_from_result(&job.record.result));
        }
    }
    Ok(Vec::new())
}

fn load_project_beats(desk: &Desk, root: &Path, project: &str, job_id: &str) -> StudioResult<Vec<f64>> {
    validate_uuid(job_id, "beat detection job")?;
    let shelf = desk.shelf(root)?;
    let job = shelf
        .jobs
        .iter()
        .find(|j| j.record.id == job_id && j.record.project == project)
        .ok_or("Choose a beat detection job from this project.")?;
    if job.record.status != Status::Done
        || (job.record.tool != sync::BEATS && job.record.tool != music::RETIME)
    {
        return Err("Choose a finished beat detection job.".into());
    }
    validate_beat_times(&job.record.result["beats"])
}

fn load_project_sync(
    desk: &Desk,
    root: &Path,
    project: &str,
    job_id: &str,
    id_to_path: &HashMap<String, String>,
) -> StudioResult<Value> {
    validate_uuid(job_id, "camera sync job")?;
    let shelf = desk.shelf(root)?;
    let job = shelf
        .jobs
        .iter()
        .find(|j| j.record.id == job_id && j.record.project == project)
        .ok_or("Choose a camera sync job from this project.")?;
    if job.record.tool != sync::CAMERAS || job.record.status != Status::Done {
        return Err("Choose a finished camera sync job.".into());
    }
    let asked_ref = job.record.asked["reference"]["asset_id"]
        .as_str()
        .or_else(|| (!job.record.subject.is_empty()).then_some(job.record.subject.as_str()));
    let Some(ref_path) = asked_ref.and_then(|id| id_to_path.get(id)) else {
        return Err("Include the sync reference clip in this multicam assembly.".into());
    };
    let mut cams_out = Vec::new();
    let asked_cams = job.record.asked["cameras"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let res_cams = job.record.result["cameras"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    for (i, res_cam) in res_cams.iter().enumerate() {
        let idx = res_cam["index"].as_u64().map(|n| n as usize).unwrap_or(i);
        let Some(asset_id) = asked_cams.get(idx).and_then(|c| c["asset_id"].as_str()) else {
            continue;
        };
        let Some(cam_path) = id_to_path.get(asset_id) else {
            continue;
        };
        let mut entry = Map::new();
        entry.insert("file".into(), json!(cam_path));
        entry.insert("synced".into(), json!(res_cam["synced"] == true));
        if let Some(off) = res_cam["offset_seconds"].as_f64().filter(|n| n.is_finite()) {
            entry.insert("offset_seconds".into(), json!(off));
        }
        if let Some(spd) = res_cam["speed"].as_f64().filter(|n| n.is_finite()) {
            entry.insert("speed".into(), json!(spd));
        }
        if let Some(why) = res_cam["reason"].as_str() {
            entry.insert("reason".into(), json!(why));
        }
        cams_out.push(Value::Object(entry));
    }
    Ok(json!({ "reference": ref_path, "cameras": cams_out }))
}

fn copy_allowed_options(preset: &str, opts: &Value, payload: &mut Map<String, Value>) -> StudioResult<()> {
    if opts.is_null() {
        return Ok(());
    }
    let map = opts
        .as_object()
        .ok_or("Assembly options must be a JSON object.")?;
    let allowed: &[&str] = match preset {
        "script-assembly" => &[
            "fps",
            "room_before",
            "room_after",
            "handle_seconds",
            "minimum_match",
            "complete_match",
            "prefer",
            "whole_sentences",
            "gaps",
            "max_pause",
        ],
        "selects" => &[
            "brief",
            "terms",
            "fps",
            "room_before",
            "room_after",
            "handle_seconds",
            "seconds",
            "max_moment_seconds",
            "minimum_match",
            "order",
            "beat_reach",
            "include",
            "exclude",
            "speakers",
        ],
        "multicam" => &[
            "fps",
            "pace",
            "min_hold",
            "reaction_after",
            "reaction_seconds",
            "reactions",
            "lead_ms",
            "short_remark",
            "overlap",
            "silence",
            "silence_after",
            "breath",
            "handle_seconds",
            "start",
            "end",
            "locks",
        ],
        "highlights" => &[
            "fps",
            "room_before",
            "room_after",
            "handle_seconds",
            "min_seconds",
            "max_seconds",
            "topic_pause",
            "minimum_score",
            "count",
            "peaks",
        ],
        "social" => &[
            "fps",
            "room_before",
            "room_after",
            "handle_seconds",
            "targets",
            "count",
            "least_fill",
            "minimum_score",
            "tighten",
            "longest_pause",
            "pause_kept",
            "remove_fillers",
            "join_moments",
            "topic_pause",
            "hook",
            "shapes",
            "width",
            "height",
            "subjects",
            "peaks",
        ],
        _ => return Err("Choose a supported assembly mode.".into()),
    };
    for (k, v) in map {
        if !allowed.contains(&k.as_str()) {
            return Err(format!("Unsupported assembly option '{k}'."));
        }
        payload.insert(k.clone(), v.clone());
    }
    Ok(())
}

fn scrub_value(
    node: Value,
    path_to_asset: &HashMap<String, (String, String)>,
    folders: &[&Path],
) -> Value {
    match node {
        Value::Object(mut m) => {
            if let Some(Value::String(src)) = m.remove("source") {
                let key = fold_key(&src);
                let (asset_id, display) = path_to_asset
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| (String::new(), safe_name_from_raw(&src)));
                if !asset_id.is_empty() {
                    m.insert("asset_id".into(), json!(asset_id));
                }
                m.insert("source_name".into(), json!(display));
            }
            if let Some(Value::String(f)) = m.get("file").cloned() {
                if f.contains(['\\', '/'])
                    || (f.len() >= 3 && f.as_bytes()[0].is_ascii_alphabetic() && f.as_bytes()[1] == b':')
                {
                    m.remove("file");
                    m.entry("source_name".to_owned())
                        .or_insert_with(|| json!(safe_name_from_raw(&f)));
                }
            }
            let out = m
                .into_iter()
                .map(|(k, v)| {
                    if matches!(
                        k.as_str(),
                        "warnings"
                            | "reason"
                            | "why_short"
                            | "limits"
                            | "payoff_reason"
                            | "payoff_note"
                            | "unsure"
                            | "note"
                            | "left_out"
                    ) {
                        let cleaned = match v {
                            Value::String(s) => json!(clean_opt(&s, folders)),
                            Value::Array(arr) => Value::Array(
                                arr.into_iter()
                                    .map(|item| match item {
                                        Value::String(s) => json!(clean_opt(&s, folders)),
                                        other => scrub_value(other, path_to_asset, folders),
                                    })
                                    .collect(),
                            ),
                            other => scrub_value(other, path_to_asset, folders),
                        };
                        (k, cleaned)
                    } else {
                        (k, scrub_value(v, path_to_asset, folders))
                    }
                })
                .collect();
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .map(|v| scrub_value(v, path_to_asset, folders))
                .collect(),
        ),
        Value::String(s) => {
            let has_drive = s.as_bytes().windows(3).any(|w| {
                w[0].is_ascii_alphabetic() && w[1] == b':' && matches!(w[2], b'\\' | b'/')
            });
            let has_unc = s.as_bytes().windows(3).any(|w| {
                w[0] == b'\\' && w[1] == b'\\' && w[2].is_ascii_alphanumeric()
            });
            if has_drive || has_unc || path_to_asset.contains_key(&fold_key(&s)) {
                json!(clean_opt(&s, folders))
            } else {
                Value::String(s)
            }
        }
        other => other,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakeInput {
    media: Value,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    scene: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    rating: Option<f64>,
    #[serde(default)]
    fps: Option<Value>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    words: Option<Value>,
    #[serde(default)]
    turns: Option<Value>,
    #[serde(default)]
    shots: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraInput {
    media: Value,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    speakers: Option<Vec<String>>,
    #[serde(default)]
    wide: Option<bool>,
    #[serde(default)]
    offset_seconds: Option<f64>,
    #[serde(default)]
    speed: Option<f64>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    unusable: Option<Vec<(f64, f64)>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssembleAsked {
    preset: String,
    #[serde(default)]
    takes: Vec<TakeInput>,
    #[serde(default)]
    recording: Option<TakeInput>,
    #[serde(default)]
    cameras: Vec<CameraInput>,
    #[serde(default)]
    audio_media: Option<Value>,
    #[serde(default)]
    sync_job_id: Option<String>,
    #[serde(default)]
    speakers_job_id: Option<String>,
    #[serde(default)]
    beats_job_id: Option<String>,
    #[serde(default)]
    script: Option<Value>,
    #[serde(default)]
    beats: Option<Value>,
    #[serde(default)]
    turns: Option<Value>,
    #[serde(default)]
    words: Option<Value>,
    #[serde(default)]
    options: Value,
}

impl Desk {
    pub(super) fn stop_assemble(&self) -> StudioResult<Value> {
        if let Ok(guard) = stop_slot().lock() {
            if let Some(flag) = guard.as_ref() {
                flag.store(true, Ordering::Release);
            }
        }
        Ok(json!({"stopped": true}))
    }

    pub(super) fn assemble_run(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: AssembleAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the rough assembly settings and try again.")?;
        let preset = a.preset.as_str();
        if !PRESETS.contains(&preset) {
            return Err("Choose a supported assembly mode.".into());
        }
        if preset == "social" && !a.takes.is_empty() {
            return Err("Social versions run on one recording at a time.".into());
        }
        if a.takes.len() > MAX_TAKES {
            return Err("Use at most 32 takes in one assembly.".into());
        }
        if a.cameras.len() > MAX_CAMERAS {
            return Err("Use at most 16 cameras in one multicam assembly.".into());
        }

        let mut sources: Vec<handoff::Source> = Vec::new();
        let mut path_to_asset: HashMap<String, (String, String)> = HashMap::new();
        let mut id_to_path: HashMap<String, String> = HashMap::new();
        let mut payload = Map::new();
        copy_allowed_options(preset, &a.options, &mut payload)?;

        let build_take = |t: &TakeInput, idx: usize, path_map: &mut HashMap<String, (String, String)>, id_map: &mut HashMap<String, String>, srcs: &mut Vec<handoff::Source>| -> StudioResult<Value> {
            let (asset_id, plain, display) = unseal_media(&t.media, root, srcs, path_map, id_map)?;
            let mut obj = Map::new();
            let take_id = t
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} ({})", display, idx + 1));
            obj.insert("id".into(), json!(take_id));
            obj.insert("file".into(), json!(plain));
            if let Some(sc) = t.scene.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                obj.insert("scene".into(), json!(sc));
            }
            if let Some(note) = t.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                obj.insert("note".into(), json!(note));
            }
            if let Some(rating) = t.rating {
                if !rating.is_finite() || !(0.0..=5.0).contains(&rating) {
                    return Err("Take rating must be between 0 and 5.".into());
                }
                obj.insert("rating".into(), json!(rating));
            }
            if let Some(ref fps) = t.fps {
                obj.insert("fps".into(), fps.clone());
            }
            if let Some(dur) = t.duration {
                if !dur.is_finite() || !(0.0..1e6).contains(&dur) {
                    return Err("Take duration must be a positive number of seconds.".into());
                }
                obj.insert("duration".into(), json!(dur));
            }
            let words = match &t.words {
                Some(w) if !w.is_null() => validate_words_array(w)?,
                _ => find_project_words(self, root, project, &asset_id),
            };
            if !words.is_empty() {
                obj.insert("words".into(), Value::Array(words));
            }
            let turns = match &t.turns {
                Some(tr) if !tr.is_null() => validate_turns_array(tr)?,
                _ => load_project_speakers(self, root, project, a.speakers_job_id.as_deref(), Some(&asset_id)).unwrap_or_default(),
            };
            if !turns.is_empty() {
                obj.insert("turns".into(), Value::Array(turns));
            }
            let shots = match &t.shots {
                Some(sh) if !sh.is_null() => {
                    if sh.is_string() {
                        return Err("Send shot times directly, not a file path.".into());
                    }
                    validate_shots_array(sh)?
                }
                _ => find_project_shots(self, root, project, &asset_id),
            };
            if !shots.is_empty() {
                obj.insert("shots".into(), json!(shots));
            }
            Ok(Value::Object(obj))
        };

        if preset == "multicam" {
            if a.cameras.is_empty() {
                return Err("Add at least one camera clip for multicam assembly.".into());
            }
            let mut cam_ids = HashSet::new();
            let mut cams_json = Vec::with_capacity(a.cameras.len());
            for (i, c) in a.cameras.iter().enumerate() {
                let (asset_id, plain, display) =
                    unseal_media(&c.media, root, &mut sources, &mut path_to_asset, &mut id_to_path)?;
                let cam_id = c
                    .id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        let base = format!("Cam {} ({display})", i + 1);
                        if cam_ids.contains(&base) {
                            format!("{base} #{asset_id}")
                        } else {
                            base
                        }
                    });
                if !cam_ids.insert(cam_id.clone()) {
                    return Err("Each camera needs a unique name.".into());
                }
                let mut cm = Map::new();
                cm.insert("id".into(), json!(cam_id));
                cm.insert("file".into(), json!(plain));
                if let Some(ref sp) = c.speakers {
                    cm.insert("speakers".into(), json!(sp));
                }
                if let Some(wide) = c.wide {
                    cm.insert("wide".into(), json!(wide));
                }
                if let Some(off) = c.offset_seconds {
                    if !off.is_finite() || !(-1e6..=1e6).contains(&off) {
                        return Err("Camera offset must be between -1,000,000 and 1,000,000 seconds.".into());
                    }
                    cm.insert("offset_seconds".into(), json!(off));
                }
                if let Some(spd) = c.speed {
                    if !spd.is_finite() || !(0.9..=1.1).contains(&spd) {
                        return Err("Camera speed must be between 0.9 and 1.1.".into());
                    }
                    cm.insert("speed".into(), json!(spd));
                }
                if let Some(dur) = c.duration {
                    if !dur.is_finite() || !(0.0..1e6).contains(&dur) {
                        return Err("Camera duration must be a positive number of seconds.".into());
                    }
                    cm.insert("duration".into(), json!(dur));
                }
                if let Some(ref un) = c.unusable {
                    if un.len() > 200 || un.iter().any(|(x, y)| !x.is_finite() || !y.is_finite() || *x < 0.0 || y <= x) {
                        return Err("Unusable ranges must be [start, end] pairs in seconds.".into());
                    }
                    cm.insert("unusable".into(), json!(un));
                }
                cams_json.push(Value::Object(cm));
            }
            payload.insert("cameras".into(), Value::Array(cams_json));
            let audio_asset_id = if let Some(ref audio_media) = a.audio_media {
                let (aid, plain, _) =
                    unseal_media(audio_media, root, &mut sources, &mut path_to_asset, &mut id_to_path)?;
                payload.insert("audio".into(), json!(plain));
                Some(aid)
            } else {
                None
            };
            if let Some(ref sid) = a.sync_job_id {
                let sync_obj = load_project_sync(self, root, project, sid, &id_to_path)?;
                payload.insert("sync".into(), sync_obj);
            }
            if let Some(ref w) = a.words {
                if !w.is_null() {
                    payload.insert("words".into(), Value::Array(validate_words_array(w)?));
                }
            }
            let turns = match &a.turns {
                Some(tr) if !tr.is_null() => validate_turns_array(tr)?,
                _ => load_project_speakers(
                    self,
                    root,
                    project,
                    a.speakers_job_id.as_deref(),
                    audio_asset_id.as_deref(),
                )?,
            };
            if !turns.is_empty() {
                payload.insert("turns".into(), Value::Array(turns));
            }
        } else if preset == "social" {
            let rec = a
                .recording
                .as_ref()
                .ok_or("Choose one recording to cut into short versions.")?;
            let built = build_take(rec, 0, &mut path_to_asset, &mut id_to_path, &mut sources)?;
            if let Value::Object(m) = built {
                for (k, v) in m {
                    payload.insert(k, v);
                }
            }
        } else {
            if !a.takes.is_empty() {
                let mut built_takes = Vec::with_capacity(a.takes.len());
                for (i, t) in a.takes.iter().enumerate() {
                    built_takes.push(build_take(t, i, &mut path_to_asset, &mut id_to_path, &mut sources)?);
                }
                payload.insert("takes".into(), Value::Array(built_takes));
            } else if let Some(ref rec) = a.recording {
                let built = build_take(rec, 0, &mut path_to_asset, &mut id_to_path, &mut sources)?;
                if let Value::Object(m) = built {
                    for (k, v) in m {
                        payload.insert(k, v);
                    }
                }
            } else {
                return Err("Add at least one recording for this assembly.".into());
            }
            if preset == "script-assembly" {
                if let Some(ref sc) = a.script {
                    let clean_sc = validate_script_obj(sc)?;
                    if !clean_sc.is_null() {
                        payload.insert("script".into(), clean_sc);
                    }
                }
                if let Some(ref bt) = a.beats {
                    if !bt.is_null() {
                        payload.insert("beats".into(), Value::Array(validate_script_beats(bt)?));
                    }
                }
            } else if preset == "selects" {
                if let Some(ref bid) = a.beats_job_id {
                    payload.insert("beats".into(), json!(load_project_beats(self, root, project, bid)?));
                } else if let Some(ref bt) = a.beats {
                    if !bt.is_null() {
                        payload.insert("beats".into(), json!(validate_beat_times(bt)?));
                    }
                }
            }
        }

        let stop = StopGuard::acquire();
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let out = (|| -> StudioResult<Value> {
            let folders: [&Path; 1] = [&work];
            let raw = go(root, &tmp_folder, preset, &Value::Object(payload), stop.flag()).map_err(
                |why| match why {
                    run::Stopped::Failed(msg) => scrub_error(&msg, &folders),
                    _ => "Rough assembly cancelled.".into(),
                },
            )?;
            for s in &sources {
                s.verify()?;
            }
            Ok(scrub_value(raw, &path_to_asset, &folders))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn raw_paths_rejected_in_all_presets() {
        let dir = tempfile::tempdir().unwrap();
        let desk = Desk::default();
        let bad_media = json!({"id": "a1", "file": r"C:\Secret\a.mp4"});
        let bad_source = json!({"id": "a1", "source": r"C:\Secret\a.mp4"});
        let bad_path = json!({"id": "a1", "path": r"C:\Secret\a.mp4"});
        let mut s = Vec::new();
        let mut p = HashMap::new();
        let mut i = HashMap::new();
        for bad in [&bad_media, &bad_source, &bad_path] {
            assert!(unseal_media(bad, dir.path(), &mut s, &mut p, &mut i).is_err());
        }
        assert!(validate_script_obj(&json!(r"C:\Secret\script.json")).is_err());
        assert!(validate_script_obj(&json!({"scenes": [{"elements": [{"kind": "dialogue", "text": "Hi", "file": "x"}]}]})).is_err());
        assert!(validate_script_beats(&json!([{"text": "Hi", "source": "C:/x.mp4"}])).is_err());
        assert!(desk
            .assemble_run(
                dir.path(),
                "00000000-0000-0000-0000-000000000001",
                &json!({"preset": "social", "takes": [{"media": bad_media}]}),
                run_sub,
            )
            .is_err());
    }

    #[test]
    fn output_scrubbing_replaces_sources_with_asset_ids_and_strips_paths() {
        let mut map = HashMap::new();
        map.insert(fold_key(r"C:\Users\Alice\ShotA.mp4"), ("a1".into(), "ShotA.mp4".into()));
        let raw = json!({
            "preset": "multicam",
            "timeline": {
                "clips": [{
                    "id": "V1-1",
                    "source": r"C:\Users\Alice\ShotA.mp4",
                    "reason": r"Matched C:\Users\Alice\ShotA.mp4 cleanly.",
                    "other_angles": [{"camera": "Cam 2", "source": r"C:\Users\Alice\ShotB.mp4", "in": 0.0, "out": 2.0}]
                }]
            },
            "warnings": [r"Note in C:\Users\Alice\ShotA.mp4: short handle."],
            "limits": "Words only."
        });
        let clean = scrub_value(raw, &map, &[]);
        let text = clean.to_string();
        assert!(!text.contains(r"C:\") && !text.contains("Alice"), "{text}");
        let clip = &clean["timeline"]["clips"][0];
        assert_eq!(clip["asset_id"], "a1");
        assert_eq!(clip["source_name"], "ShotA.mp4");
        assert!(clip.get("source").is_none());
        assert_eq!(clip["other_angles"][0]["source_name"], "ShotB.mp4");
        assert!(clip["other_angles"][0].get("source").is_none());
    }
}
