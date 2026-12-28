//! Frame-exact editing proxies and moved-media relinking via `media-proxy`.
//! Keeps `receipt.json` private inside each job's `files/` directory (never listed in
//! `result["files"]` or served by `look`/`save`), strips every filesystem path from
//! settings, results, and errors, and seals relink candidates with dedicated DPAPI tickets.
use super::{
    again, apart, claim, discard, fresh, is_link, run, speech, store,
    tools::{explain, About, Takes, UNREADABLE},
    Desk, Record, Status, GONE, PATIENCE,
};
use crate::{artifact_dir, movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
};
use uuid::Uuid;

pub(crate) const MAKE: &str = "make-proxy";
pub(crate) const PROXY_FILE: &str = "proxy.mp4";
pub(crate) const RECEIPT_FILE: &str = "receipt.json";
const PROGRAM: &str = "media-proxy";
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 16,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 600.,
};
const LIBRARY_SUBDIRS: &[&str] = &[
    "takes",
    "recordings",
    "movies",
    "sessions",
    "capture",
    "replays",
    "productions",
    "shots",
    "post",
    "isolated",
];

pub(super) type RunSub = fn(&Path, &Path, &str, &Value) -> Result<Value, run::Stopped>;

pub(super) fn run_sub(
    root: &Path,
    folder: &Path,
    preset: &str,
    settings: &Value,
) -> Result<Value, run::Stopped> {
    let work = folder.join("work");
    let exe = speech::tool(root, PROGRAM).map_err(run::Stopped::Failed)?;
    let cmd = run::command(&exe, preset, &work, &programs::find("ffmpeg"))
        .map_err(run::Stopped::Failed)?;
    run::run(
        cmd,
        settings.to_string().into_bytes(),
        folder,
        &work,
        SUB_LIMITS,
        &AtomicBool::new(false),
        &Mutex::default(),
    )
    .0
}

fn plain_abs_path(path: &Path) -> StudioResult<String> {
    let text = path.to_str().ok_or("This file path cannot be read.")?;
    Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

fn not_link(path: &Path) -> StudioResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    Ok(())
}

fn validate_uuid(id: &str, what: &str) -> StudioResult<()> {
    Uuid::parse_str(id).map_err(|_| format!("Choose a valid {what}."))?;
    Ok(())
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn finite_num(v: &Value) -> Value {
    v.as_f64()
        .filter(|n| n.is_finite())
        .map_or(Value::Null, |n| json!(n))
}

fn checked_receipt_path(job_folder: &Path) -> StudioResult<PathBuf> {
    not_link(job_folder)?;
    let files_dir = job_folder.join("files");
    not_link(&files_dir)?;
    let path = files_dir.join(RECEIPT_FILE);
    not_link(&path)?;
    let files_real = files_dir
        .canonicalize()
        .map_err(|_| "The proxy receipt is no longer available.")?;
    let path_real = path
        .canonicalize()
        .map_err(|_| "The proxy receipt is no longer available.")?;
    if path_real.parent() != Some(files_real.as_path()) || !path_real.is_file() {
        return Err("The proxy receipt is no longer available.".into());
    }
    Ok(path_real)
}

fn hash_file(path: &Path) -> StudioResult<(u64, String)> {
    let mut file = File::open(path).map_err(|_| UNREADABLE)?;
    let len = file.metadata().map_err(|_| UNREADABLE)?.len();
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).map_err(|_| UNREADABLE)?;
    Ok((len, format!("{:x}", hasher.finalize())))
}

fn stage_file(work: &Path, files: &Path, name: &str) -> StudioResult<PathBuf> {
    not_link(work)?;
    not_link(files)?;
    let src = work.join(name);
    let dest = files.join(name);
    not_link(&dest)?;
    if !dest.exists() {
        not_link(&src)?;
        if !src.is_file() {
            return Err(UNREADABLE.into());
        }
        let work_real = work.canonicalize().map_err(|_| UNREADABLE)?;
        let src_real = src.canonicalize().map_err(|_| UNREADABLE)?;
        if src_real.parent() != Some(work_real.as_path()) {
            return Err(UNREADABLE.into());
        }
        if fs::rename(&src, &dest).is_err() {
            fs::copy(&src, &dest)
                .map_err(|_| "Studio could not save the proxy file safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    not_link(&dest)?;
    let files_real = files.canonicalize().map_err(|_| UNREADABLE)?;
    let dest_real = dest.canonicalize().map_err(|_| UNREADABLE)?;
    if dest_real.parent() != Some(files_real.as_path()) || !dest_real.is_file() {
        return Err(UNREADABLE.into());
    }
    let file = File::options()
        .write(true)
        .open(&dest)
        .map_err(|_| "Studio could not save the proxy file safely.")?;
    file.sync_all()
        .map_err(|_| "Studio could not save the proxy file safely.")?;
    Ok(dest_real)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MakeAsked {
    height: Option<u64>,
    gpu: Option<bool>,
}

pub(super) fn make_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video, so it does not need a proxy.".into());
    }
    let a: MakeAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the proxy settings and try again.")?;
    let height = a.height.unwrap_or(540);
    if !(180..=2160).contains(&height) {
        return Err("Choose a proxy height between 180p and 2160p.".into());
    }
    let gpu = a.gpu.unwrap_or(false);
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get() / 2)
        .clamp(1, 8);
    Ok(json!({
        "height": height,
        "gpu": gpu,
        "threads": threads,
    }))
}

pub(super) fn make_need(_asked: &Value, about: &About) -> u64 {
    ((about.seconds.max(0.0) * 2.5 * MB as f64) as u64).max(128 * MB)
}

fn scrub_strings(val: Option<&Value>, folders: &[&Path], limit: usize) -> Vec<String> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(limit)
        .filter_map(Value::as_str)
        .map(|s| run::plain(s, folders))
        .collect()
}

pub(super) fn make_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    if raw["proxy"]["file"].as_str() != Some(PROXY_FILE) {
        return Err(UNREADABLE.into());
    }
    if raw["frame_times_match"] != true {
        return Err("The proxy did not match its original frame for frame, so it was removed.".into());
    }
    let proxy_id = raw["proxy"]["id"]
        .as_str()
        .filter(|s| is_hex(s, 32))
        .ok_or(UNREADABLE)?;
    let proxy_sha = raw["proxy"]["sha256"]
        .as_str()
        .filter(|s| is_hex(s, 64))
        .map(str::to_ascii_lowercase)
        .ok_or(UNREADABLE)?;
    let source_sha = raw["source"]["sha256"]
        .as_str()
        .filter(|s| is_hex(s, 64))
        .map(str::to_ascii_lowercase)
        .ok_or(UNREADABLE)?;
    let expected_bytes = raw["proxy"]["bytes"]
        .as_u64()
        .filter(|&n| n > 0)
        .ok_or(UNREADABLE)?;
    let width = raw["proxy"]["width"]
        .as_u64()
        .filter(|&n| n >= 2)
        .ok_or(UNREADABLE)?;
    let height = raw["proxy"]["height"]
        .as_u64()
        .filter(|&n| n >= 2)
        .ok_or(UNREADABLE)?;
    let source_bytes = raw["source"]["bytes"].as_u64().unwrap_or(0);
    let duration = raw["source"]["duration"]
        .as_f64()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);

    let work = files.with_file_name("work");
    let proxy_path = stage_file(&work, files, PROXY_FILE)?;
    let _receipt_path = stage_file(&work, files, RECEIPT_FILE)?;

    let (actual_bytes, actual_sha) = hash_file(&proxy_path)?;
    if actual_bytes != expected_bytes || actual_sha != proxy_sha {
        let _ = fs::remove_file(&proxy_path);
        return Err("The proxy file changed while it was being saved. Make it again.".into());
    }

    let folders: [&Path; 2] = [&work, files];
    let notes = scrub_strings(raw.get("notes"), &folders, 64);
    let video = &raw["video"];
    let file_entry = json!({
        "name": PROXY_FILE,
        "label": format!("{height}p editing proxy"),
        "bytes": actual_bytes,
        "sha256": actual_sha,
        "width": width,
        "height": height,
        "duration": duration,
    });
    Ok(json!({
        "files": [file_entry],
        "proxy_id": proxy_id,
        "source_bytes": source_bytes,
        "source_sha256": source_sha,
        "duration": duration,
        "width": width,
        "height": height,
        "frames": video["frames"].as_u64().unwrap_or(0),
        "frame_rate": video["frame_rate"].as_str().unwrap_or(""),
        "average_frame_rate": video["average_frame_rate"].as_str().unwrap_or(""),
        "variable_frame_rate": video["variable_frame_rate"] == true,
        "time_base": video["time_base"].as_str().unwrap_or(""),
        "start_timecode": video["start_timecode"].as_str(),
        "rotation": finite_num(&video["rotation"]),
        "source_time_at_zero": video["source_time_at_zero"].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0),
        "audio_tracks": raw["audio_tracks"].as_u64().unwrap_or(0),
        "gpu": raw["gpu"] == true,
        "frame_times_match": true,
        "source_damaged": match &raw["source_damaged"] {
            Value::Bool(b) => json!(b),
            _ => Value::Null,
        },
        "times_smaller": finite_num(&raw["times_smaller"]),
        "speed": finite_num(&raw["speed"]),
        "notes": notes,
        "discarded": false,
        "check": {
            "status": "ready",
            "message": "The proxy and its original match.",
            "edit_ready": true,
            "export_ready": true,
            "reconnected": false,
            "checked": "content",
        },
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckAsked {
    id: String,
    #[serde(default)]
    quick: bool,
    #[serde(default)]
    media: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscardAsked {
    id: String,
    #[serde(default)]
    without_original: bool,
    #[serde(default)]
    media: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RelinkAsked {
    items: Vec<RelinkItem>,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    library: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RelinkItem {
    id: String,
    name: String,
    #[serde(default)]
    folder_hint: Option<String>,
    size: u64,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    proxy_job_id: Option<String>,
}

fn validate_bare_name(raw: &str, what: &str) -> StudioResult<String> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 255
        || s == "."
        || s == ".."
        || s.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err(format!("Provide a valid {what}."));
    }
    Ok(s.to_owned())
}

fn validate_folder_hint(raw: &str) -> StudioResult<String> {
    let parts: Vec<&str> = raw
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > 2 {
        return Err("Check the missing file details and try again.".into());
    }
    let mut clean = Vec::with_capacity(parts.len());
    for part in parts {
        clean.push(validate_bare_name(part, "folder name")?);
    }
    Ok(clean.join("/"))
}

fn sanitize_relink_hit(raw_path: &str, root: &Path) -> Option<(String, String, String)> {
    let canonical = handoff::check_relink_file(Path::new(raw_path), root).ok()?;
    let ticket = handoff::seal_relink(&canonical, root).ok()?;
    let file_name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Media")
        .to_owned();
    let parent_name = canonical
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    Some((file_name, parent_name, ticket))
}

impl Desk {
    fn proxy_job(&self, root: &Path, project: &str, id: &str) -> StudioResult<(PathBuf, Record)> {
        validate_uuid(id, "proxy job")?;
        let mut shelf = self.shelf(root)?;
        let job = shelf.job(&json!(id), project)?;
        if job.record.tool != MAKE || job.record.status != Status::Done {
            return Err("Choose a finished proxy first.".into());
        }
        if job.record.result["discarded"] == true {
            return Err("This proxy has already been discarded.".into());
        }
        Ok((job.folder.clone(), job.record.clone()))
    }

    pub(super) fn check_proxy(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: CheckAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the proxy verification request and try again.")?;
        let (folder, _) = self.proxy_job(root, project, &a.id)?;
        let receipt_path = checked_receipt_path(&folder)?;
        let mut payload = json!({
            "receipt": plain_abs_path(&receipt_path)?,
            "quick": a.quick,
        });
        if !a.media.is_null() {
            let source_path = handoff::unseal_media_path(&a.media)?;
            payload["source"] = json!(plain_abs_path(&source_path)?);
        }
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "proxy-check", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            let work = tmp_folder.join("work");
            let files_dir = folder.join("files");
            let folders: [&Path; 2] = [&work, &files_dir];
            let status = match raw["status"].as_str() {
                Some(s @ ("ready" | "source_missing" | "source_changed" | "proxy_missing" | "proxy_changed")) => s,
                _ => return Err(UNREADABLE.into()),
            };
            let message = raw["message"]
                .as_str()
                .map_or_else(String::new, |s| run::plain(s, &folders));
            let checked = if raw["checked"].as_str() == Some("size and date") {
                "size and date"
            } else {
                "content"
            };
            let check = json!({
                "status": status,
                "message": message,
                "edit_ready": raw["edit_with"].is_string(),
                "export_ready": raw["export_with"].is_string(),
                "source_time_at_zero": raw["source_time_at_zero"].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0),
                "reconnected": raw["reconnected"] == true,
                "checked": checked,
            });
            let hold = again(PATIENCE, || claim(&folder).map_err(|e| (true, e)))?;
            let mut record = super::read(&folder).ok_or(GONE)?;
            if record.project != project || record.tool != MAKE || record.status != Status::Done {
                return Err("Choose a finished proxy first.".into());
            }
            record.result["check"] = check.clone();
            store(&folder, &record, PATIENCE)?;
            drop(hold);
            let mut shelf = self.shelf(root)?;
            let job = shelf.job(&json!(a.id), project)?;
            job.record = record;
            Ok(json!({
                "job": job.view(),
                "check": check,
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn discard_proxy(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: DiscardAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the proxy discard request and try again.")?;
        let (folder, _) = self.proxy_job(root, project, &a.id)?;
        apart(&folder)?;
        let hold = again(PATIENCE, || claim(&folder).map_err(|e| (true, e)))?;
        let mut record = super::read(&folder).ok_or(GONE)?;
        if record.project != project
            || record.tool != MAKE
            || record.status != Status::Done
            || record.result["discarded"] == true
        {
            return Err("Choose a finished proxy first.".into());
        }
        let receipt_path = checked_receipt_path(&folder)?;
        let mut payload = json!({
            "receipt": plain_abs_path(&receipt_path)?,
            "without_original": a.without_original,
        });
        if !a.media.is_null() {
            let source_path = handoff::unseal_media_path(&a.media)?;
            payload["source"] = json!(plain_abs_path(&source_path)?);
        }
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "proxy-discard", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was deleted.".into(),
            })?;
            let freed_bytes = raw["freed_bytes"].as_u64().unwrap_or(0);
            let _ = fs::remove_file(&receipt_path);
            record.result["files"] = json!([]);
            record.result["discarded"] = json!(true);
            record.result["freed_bytes"] = json!(freed_bytes);
            record.result["check"] = json!({
                "status": "proxy_missing",
                "message": "Proxy discarded. Editing uses the original.",
                "edit_ready": false,
                "export_ready": !a.without_original,
                "reconnected": false,
                "checked": "content",
            });
            store(&folder, &record, PATIENCE)?;
            drop(hold);
            let mut shelf = self.shelf(root)?;
            let job = shelf.job(&json!(a.id), project)?;
            job.record = record;
            Ok(json!({
                "job": job.view(),
                "freed_bytes": freed_bytes,
                "original_preserved": true,
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn relink_media(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: RelinkAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the relink request and try again.")?;
        if a.items.is_empty() || a.items.len() > 256 {
            return Err("Choose between 1 and 256 missing files.".into());
        }
        if a.folders.len() > 16 {
            return Err("Search up to 16 folders at a time.".into());
        }

        let mut seen_ids = HashSet::new();
        let mut missing = Vec::with_capacity(a.items.len());
        let shelf_hashes: Vec<(String, Option<String>)> = {
            let mut shelf = self.shelf(root)?;
            let mut out = Vec::with_capacity(a.items.len());
            for item in &a.items {
                if !seen_ids.insert(item.id.as_str()) {
                    return Err("Each missing file must appear only once.".into());
                }
                let sha = if let Some(pid) = item.proxy_job_id.as_deref() {
                    validate_uuid(pid, "proxy job")?;
                    let job = shelf.job(&json!(pid), project)?;
                    if job.record.tool != MAKE || job.record.status != Status::Done {
                        return Err("Choose a finished proxy for hash matching.".into());
                    }
                    let h = job.record.result["source_sha256"]
                        .as_str()
                        .filter(|s| is_hex(s, 64))
                        .map(str::to_ascii_lowercase)
                        .ok_or("The proxy hash could not be read.")?;
                    Some(h)
                } else if let Some(ref s) = item.sha256 {
                    if !is_hex(s, 64) {
                        return Err("Check the missing file hash and try again.".into());
                    }
                    Some(s.to_ascii_lowercase())
                } else {
                    None
                };
                out.push((item.id.clone(), sha));
            }
            out
        };

        for (item, (_, sha)) in a.items.iter().zip(shelf_hashes) {
            if item.id.is_empty() || item.id.len() > 80 {
                return Err("Check the missing file details and try again.".into());
            }
            if item.size == 0 {
                return Err("Missing files need a known size to match safely.".into());
            }
            if let Some(d) = item.duration {
                if !d.is_finite() || d < 0.0 {
                    return Err("Check the missing file duration and try again.".into());
                }
            }
            let name = validate_bare_name(&item.name, "file name")?;
            let path = match item.folder_hint.as_deref().filter(|s| !s.trim().is_empty()) {
                Some(h) => format!("{}/{name}", validate_folder_hint(h)?),
                None => name,
            };
            let mut row = json!({
                "id": item.id,
                "path": path,
                "size": item.size,
            });
            if let Some(d) = item.duration {
                row["duration"] = json!(d);
            }
            if let Some(h) = sha {
                row["sha256"] = json!(h);
            }
            missing.push(row);
        }

        let mut search_dirs: Vec<PathBuf> = Vec::new();
        for grant in &a.folders {
            search_dirs.push(handoff::unseal_folder(grant, root)?);
        }
        if a.library {
            let base = artifact_dir(root);
            if !is_link(&base) {
                for sub in LIBRARY_SUBDIRS {
                    let cand = base.join(sub);
                    if !is_link(&cand) && cand.is_dir() {
                        if let Ok(real) = cand.canonicalize() {
                            if real.is_dir() {
                                search_dirs.push(real);
                            }
                        }
                    }
                }
            }
        }
        search_dirs.sort();
        search_dirs.dedup();
        if search_dirs.is_empty() {
            return Err("Add a folder to search for moved files.".into());
        }
        let folder_strings: Vec<String> = search_dirs
            .iter()
            .take(16)
            .map(|p| plain_abs_path(p))
            .collect::<StudioResult<_>>()?;
        let payload = json!({
            "missing": missing,
            "folders": folder_strings,
        });

        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "relink", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            let work = tmp_folder.join("work");
            let mut dir_refs: Vec<&Path> = Vec::with_capacity(search_dirs.len() + 1);
            dir_refs.push(&work);
            for d in &search_dirs {
                dir_refs.push(d.as_path());
            }
            let raw_items = raw["items"].as_array().ok_or(UNREADABLE)?;
            let mut items = Vec::with_capacity(raw_items.len());
            let (mut matched_n, mut choose_n, mut not_found_n) = (0u64, 0u64, 0u64);
            for entry in raw_items {
                let id = entry["id"].as_str().unwrap_or("");
                let mut status = match entry["status"].as_str() {
                    Some(s @ ("matched" | "choose" | "not_found")) => s,
                    _ => "not_found",
                };
                let mut message = entry["message"]
                    .as_str()
                    .map_or_else(String::new, |s| run::plain(s, &dir_refs));
                let mut proof = match entry["proof"].as_str() {
                    Some(p @ ("content" | "details")) => Value::String(p.into()),
                    _ => Value::Null,
                };
                let mut match_obj = Value::Null;
                if status == "matched" {
                    if let Some(m_path) = entry["match"].as_str() {
                        if let Some((file_name, parent_name, ticket)) =
                            sanitize_relink_hit(m_path, root)
                        {
                            match_obj = json!({
                                "file_name": file_name,
                                "parent_name": parent_name,
                                "ticket": ticket,
                            });
                        } else {
                            status = "not_found";
                            proof = Value::Null;
                            message = "A matching file could not be linked safely.".into();
                        }
                    } else {
                        status = "not_found";
                        proof = Value::Null;
                    }
                }
                let mut candidates = Vec::new();
                if let Some(list) = entry["candidates"].as_array() {
                    for c in list.iter().take(20) {
                        let Some(c_path) = c["path"].as_str() else { continue };
                        let Some((file_name, parent_name, ticket)) =
                            sanitize_relink_hit(c_path, root)
                        else {
                            continue;
                        };
                        let reasons = scrub_strings(c.get("reasons"), &dir_refs, 12);
                        candidates.push(json!({
                            "file_name": file_name,
                            "parent_name": parent_name,
                            "ticket": ticket,
                            "reasons": reasons,
                        }));
                    }
                }
                match status {
                    "matched" => matched_n += 1,
                    "choose" => choose_n += 1,
                    _ => not_found_n += 1,
                }
                items.push(json!({
                    "id": id,
                    "status": status,
                    "message": message,
                    "proof": proof,
                    "match": match_obj,
                    "candidates": candidates,
                    "candidate_count": entry["candidate_count"].as_u64().unwrap_or(candidates.len() as u64),
                }));
            }
            let skipped = raw["skipped_folders"].as_array().map_or(&[][..], Vec::as_slice);
            let mut skip_reasons = Vec::new();
            for s in skipped.iter().take(100) {
                if let Some(r) = s["reason"].as_str() {
                    let clean = run::plain(r, &dir_refs);
                    if !skip_reasons.contains(&clean) {
                        skip_reasons.push(clean);
                    }
                }
            }
            Ok(json!({
                "items": items,
                "matched": matched_n,
                "choose": choose_n,
                "not_found": not_found_n,
                "searched_files": raw["searched_files"].as_u64().unwrap_or(0),
                "read_files": raw["read_files"].as_u64().unwrap_or(0),
                "read_bytes": raw["read_bytes"].as_u64().unwrap_or(0),
                "probed_files": raw["probed_files"].as_u64().unwrap_or(0),
                "skipped_folders": {
                    "count": skipped.len(),
                    "reasons": skip_reasons,
                },
                "seconds": finite_num(&raw["seconds"]),
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        outcome
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    fn sample_about(video: bool) -> About {
        About {
            title: "Camera A.mp4".into(),
            video,
            audio: true,
            seconds: 10.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            silent: false,
        }
    }

    #[test]
    fn make_settings_validate_video_height_and_keys() {
        assert!(make_settings(&json!({}), &sample_about(false)).is_err());
        let ok = make_settings(&json!({"height": 360, "gpu": true}), &sample_about(true)).unwrap();
        assert_eq!(ok["height"], 360);
        assert_eq!(ok["gpu"], true);
        assert!(ok["threads"].as_u64().unwrap() >= 1);
        assert!(make_settings(&json!({"height": 100}), &sample_about(true)).is_err());
        assert!(make_settings(&json!({"height": 4320}), &sample_about(true)).is_err());
        assert!(make_settings(&json!({"source": "C:\\x.mp4"}), &sample_about(true)).is_err());
        assert!(make_settings(&json!({"threads": 16}), &sample_about(true)).is_err());
    }

    #[test]
    fn make_result_stages_privately_and_strips_paths() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let files = dir.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        let bytes = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom";
        fs::write(work.join(PROXY_FILE), bytes).unwrap();
        fs::write(work.join(RECEIPT_FILE), b"{\"preset\":\"proxy-make\"}").unwrap();
        let (_, sha) = hash_file(&work.join(PROXY_FILE)).unwrap();
        let raw = json!({
            "preset": "proxy-make",
            "source": {"path": "C:\\secret\\Camera A.mp4", "bytes": 1000, "modified_ms": 1, "sha256": "a".repeat(64), "duration": 10.0},
            "proxy": {"file": PROXY_FILE, "path": work.join(PROXY_FILE), "id": "b".repeat(32), "bytes": bytes.len(), "sha256": sha, "width": 640, "height": 360},
            "video": {"frames": 300, "frame_rate": "30/1", "average_frame_rate": "30/1", "variable_frame_rate": false, "time_base": "1/30000", "start_timecode": "01:00:00:00", "rotation": 0.0, "source_time_at_zero": 0.0},
            "audio_tracks": 1,
            "gpu": false,
            "frame_times_match": true,
            "source_damaged": false,
            "times_smaller": 41.6,
            "speed": 3.2,
            "notes": [format!("Checked {}", work.display())],
        });
        let res = make_result(&raw, &sample_about(true), &files).unwrap();
        assert!(files.join(PROXY_FILE).is_file());
        assert!(files.join(RECEIPT_FILE).is_file());
        assert_eq!(res["files"].as_array().unwrap().len(), 1);
        assert_eq!(res["files"][0]["name"], PROXY_FILE);
        let text = res.to_string();
        assert!(!text.contains("receipt.json"));
        assert!(!text.contains("C:\\\\secret"));
        assert!(!text.contains(&work.to_string_lossy().replace('\\', "\\\\")));
    }

    #[test]
    fn relink_validates_names_and_hints() {
        assert!(validate_bare_name("Camera A.mp4", "file name").is_ok());
        assert!(validate_bare_name("../evil.mp4", "file name").is_err());
        assert!(validate_bare_name("a\\b.mp4", "file name").is_err());
        assert!(validate_bare_name("a/b.mp4", "file name").is_err());
        assert!(validate_folder_hint("Shoot/Card A").is_ok());
        assert!(validate_folder_hint("A/B/C").is_err());
        assert!(validate_folder_hint("../Card").is_err());
    }
}
