//! Automated best-frame thumbnail picking and key-art design/rendering via `media-thumbs`.
//! Keeps editable design JSON and source PNGs private inside `files/private/` (never exposed
//! in `result["files"]`, `look`/`save`, or `record.json`), strips every filesystem path,
//! and strictly preserves `media-thumbs`'s per-picture likeness approval gate.
use super::{
    again, apart, claim, discard, fresh, is_link, run, speech, store,
    tools::{explain, About, Takes, UNREADABLE},
    Desk, Record, Status, GONE, PATIENCE,
};
use crate::{programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
};
use uuid::Uuid;

pub(crate) const PICK: &str = "pick-thumbs";
pub(crate) const DESIGN: &str = "design-thumbs";
pub(crate) const PRIVATE_DIR: &str = "private";
const PROGRAM: &str = "media-thumbs";
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 16,
    output: 1024 * MB,
    reserve: 512 * MB,
    idle: 600.,
};
const VALID_FORMATS: &[&str] = &["youtube", "vertical", "square"];
const VALID_LAYOUTS: &[&str] = &[
    "full", "headline", "close-up", "framed", "split", "corner", "moments", "cutout", "behind",
];
const DEFAULT_LAYOUTS: &[&str] = &["full", "headline", "close-up", "framed", "corner"];
const VALID_TYPEFACES: &[&str] = &["solid", "tall", "wide", "serif"];
const VALID_ALIGNS: &[&str] = &["left", "center", "right"];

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

fn safe_token(raw: &str, max_len: usize, what: &str) -> StudioResult<String> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > max_len
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(format!("Choose a valid {what}."));
    }
    Ok(s.to_owned())
}

fn safe_text(raw: &str, max_chars: usize, allow_empty: bool, what: &str) -> StudioResult<String> {
    let s = raw.trim();
    if (!allow_empty && s.is_empty())
        || s.chars().count() > max_chars
        || s.chars().any(|c| c.is_control() && c != ' ')
    {
        return Err(format!("Check the {what} and try again."));
    }
    Ok(s.to_owned())
}

fn valid_hex_color(raw: &str) -> StudioResult<String> {
    let s = raw.trim();
    if s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(s.to_ascii_uppercase())
    } else {
        Err("Choose a valid #RRGGBB color.".into())
    }
}

fn finite_num(v: &Value) -> Value {
    v.as_f64()
        .filter(|n| n.is_finite())
        .map_or(Value::Null, |n| json!(n))
}

fn hash_file(path: &Path) -> StudioResult<(u64, String)> {
    let mut file = File::open(path).map_err(|_| UNREADABLE)?;
    let len = file.metadata().map_err(|_| UNREADABLE)?.len();
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).map_err(|_| UNREADABLE)?;
    Ok((len, format!("{:x}", hasher.finalize())))
}

fn stage_exact(src: &Path, src_parent: &Path, dest: &Path, dest_parent: &Path) -> StudioResult<(u64, String)> {
    not_link(src_parent)?;
    not_link(dest_parent)?;
    not_link(dest)?;
    if !dest.exists() {
        not_link(src)?;
        if !src.is_file() {
            return Err(UNREADABLE.into());
        }
        let sp_real = src_parent.canonicalize().map_err(|_| UNREADABLE)?;
        let s_real = src.canonicalize().map_err(|_| UNREADABLE)?;
        if s_real.parent() != Some(sp_real.as_path()) {
            return Err(UNREADABLE.into());
        }
        if fs::rename(src, dest).is_err() {
            fs::copy(src, dest).map_err(|_| "Studio could not save the thumbnail file safely.")?;
            let _ = fs::remove_file(src);
        }
    }
    not_link(dest)?;
    let dp_real = dest_parent.canonicalize().map_err(|_| UNREADABLE)?;
    let d_real = dest.canonicalize().map_err(|_| UNREADABLE)?;
    if d_real.parent() != Some(dp_real.as_path()) || !d_real.is_file() {
        return Err(UNREADABLE.into());
    }
    {
        let file = File::options()
            .write(true)
            .open(&d_real)
            .map_err(|_| "Studio could not save the thumbnail file safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the thumbnail file safely.")?;
    }
    hash_file(&d_real)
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

fn scrub_area(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "x": finite_num(&v["x"]),
        "y": finite_num(&v["y"]),
        "width": finite_num(&v["width"]),
        "height": finite_num(&v["height"]),
    })
}

fn format_label(fmt: &str) -> &'static str {
    match fmt {
        "youtube" => "YouTube 16:9",
        "vertical" => "Vertical 9:16",
        "square" => "Square 1:1",
        _ => "Thumbnail",
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PickAsked {
    count: Option<u8>,
    start: Option<f64>,
    end: Option<f64>,
}

pub(super) fn pick_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video or image to pick frames from.".into());
    }
    let a: PickAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the frame picker settings and try again.")?;
    let count = a.count.unwrap_or(6);
    if !(1..=12).contains(&count) {
        return Err("Choose between 1 and 12 frames.".into());
    }
    if let Some(s) = a.start {
        if !s.is_finite() || !(0.0..=1e7).contains(&s) {
            return Err("Choose a valid start time.".into());
        }
    }
    if let Some(e) = a.end {
        if !e.is_finite() || !(0.0..=1e7).contains(&e) {
            return Err("Choose a valid end time.".into());
        }
    }
    if let (Some(s), Some(e)) = (a.start, a.end) {
        if e <= s {
            return Err("The end time must be after the start time.".into());
        }
    }
    let mut out = Map::new();
    out.insert("count".into(), json!(count));
    if let Some(s) = a.start {
        out.insert("start".into(), json!(s));
    }
    if let Some(e) = a.end {
        out.insert("end".into(), json!(e));
    }
    Ok(Value::Object(out))
}

pub(super) fn pick_need(_asked: &Value, _about: &About) -> u64 {
    64 * MB
}

pub(super) fn prepare_pick(settings: &mut Value, source_path: &Path) -> StudioResult<()> {
    let obj = settings.as_object_mut().ok_or(UNREADABLE)?;
    let mut entry = json!({ "file": plain_abs_path(source_path)? });
    if let Some(s) = obj.remove("start") {
        entry["start"] = s;
    }
    if let Some(e) = obj.remove("end") {
        entry["end"] = e;
    }
    obj.insert("sources".into(), json!([entry]));
    Ok(())
}

pub(super) fn pick_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    let raw_frames = raw["frames"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 24)
        .ok_or(UNREADABLE)?;
    let work = files.with_file_name("work");
    let work_pics = work.join("pictures");
    let (sheet_bytes, sheet_sha) = stage_exact(&work.join("sheet.jpg"), &work, &files.join("sheet.jpg"), files)?;
    let mut out_files = vec![json!({
        "name": "sheet.jpg",
        "label": "Contact sheet",
        "bytes": sheet_bytes,
        "sha256": sheet_sha,
    })];
    let mut frames = Vec::with_capacity(raw_frames.len());
    let folders: [&Path; 3] = [&work, &work_pics, files];
    for (i, f) in raw_frames.iter().enumerate() {
        let name = format!("frame-{}.png", i + 1);
        let src_name = f["file"]
            .as_str()
            .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
            .filter(|n| n.ends_with(".png") && !n.contains(['/', '\\', ':']))
            .ok_or(UNREADABLE)?;
        let (bytes, sha) = stage_exact(&work_pics.join(src_name), &work_pics, &files.join(&name), files)?;
        let width = f["width"].as_u64().unwrap_or(0);
        let height = f["height"].as_u64().unwrap_or(0);
        let idx = out_files.len();
        out_files.push(json!({
            "name": name,
            "label": format!("Frame {}", i + 1),
            "bytes": bytes,
            "sha256": sha,
            "width": width,
            "height": height,
        }));
        let face_boxes: Vec<Value> = f["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .take(20)
            .map(scrub_area)
            .collect();
        let face_count = if f["faces"].is_array() {
            json!(face_boxes.len())
        } else {
            Value::Null
        };
        frames.push(json!({
            "index": idx,
            "file_name": name,
            "id": f["id"].as_str().unwrap_or(""),
            "time": finite_num(&f["time"]),
            "width": width,
            "height": height,
            "score": finite_num(&f["score"]),
            "sharpness": finite_num(&f["sharpness"]),
            "light": finite_num(&f["light"]),
            "eyes": f["eyes"].as_str().unwrap_or("unsure"),
            "faces": face_count,
            "face_boxes": face_boxes,
            "subject": scrub_area(&f["subject"]),
            "subject_by": f["subject_by"].as_str().unwrap_or(""),
            "subject_sure": finite_num(&f["subject_sure"]),
            "why": f["why"].as_str().map_or_else(String::new, |s| run::plain(s, &folders)),
        }));
    }
    let notes = scrub_strings(raw.get("notes"), &folders, 32);
    let people_note = raw["people"]
        .as_str()
        .map_or_else(String::new, |s| run::plain(s, &folders));
    Ok(json!({
        "files": out_files,
        "sheet_index": 0,
        "frames": frames,
        "looked_at": raw["looked_at"].as_u64().unwrap_or(0),
        "compared_closely": raw["compared_closely"].as_u64().unwrap_or(0),
        "shots": raw["shots"].as_u64().unwrap_or(0),
        "left_out": raw["left_out"].clone(),
        "faces_checked": raw["faces_checked"] == true,
        "notes": notes,
        "people": people_note,
        "review_required": true,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubjectBox {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PictureSpec {
    pick_job_id: Option<String>,
    frame_index: Option<u8>,
    time: Option<f64>,
    subject: Option<SubjectBox>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PersonAnswer {
    picture: String,
    answer: String,
    names: Option<Vec<String>>,
    approved_by: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignAsked {
    title: String,
    short_title: Option<String>,
    formats: Option<Vec<String>>,
    layouts: Option<Vec<String>>,
    typeface: Option<String>,
    colors: Option<Vec<String>>,
    type_variants: Option<bool>,
    pictures: Vec<PictureSpec>,
    people: Option<Vec<PersonAnswer>>,
}

pub(super) fn design_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video or image to design thumbnails from.".into());
    }
    let a: DesignAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the thumbnail design settings and try again.")?;
    let title = safe_text(&a.title, 120, false, "title")?;
    let short_title = a
        .short_title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| safe_text(s, 80, false, "short title"))
        .transpose()?;

    let formats = match a.formats {
        None => vec!["youtube".to_owned()],
        Some(list) => {
            if list.is_empty() || list.len() > 3 {
                return Err("Choose 1 to 3 thumbnail formats.".into());
            }
            let mut seen = HashSet::new();
            let mut out = Vec::with_capacity(list.len());
            for f in list {
                let s = f.trim().to_ascii_lowercase();
                if !VALID_FORMATS.contains(&s.as_str()) {
                    return Err("Choose youtube, vertical, or square.".into());
                }
                if seen.insert(s.clone()) {
                    out.push(s);
                }
            }
            out
        }
    };
    let layouts = match a.layouts {
        None => DEFAULT_LAYOUTS.iter().map(|s| (*s).to_owned()).collect(),
        Some(list) => {
            if list.is_empty() || list.len() > VALID_LAYOUTS.len() {
                return Err("Choose at least one layout.".into());
            }
            let mut seen = HashSet::new();
            let mut out = Vec::with_capacity(list.len());
            for l in list {
                let s = l.trim().to_ascii_lowercase();
                if !VALID_LAYOUTS.contains(&s.as_str()) {
                    return Err("Choose a valid thumbnail layout.".into());
                }
                if seen.insert(s.clone()) {
                    out.push(s);
                }
            }
            out
        }
    };
    let typeface = a
        .typeface
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|t| {
            let s = t.trim().to_ascii_lowercase();
            if VALID_TYPEFACES.contains(&s.as_str()) {
                Ok(s)
            } else {
                Err("Choose tall, solid, wide, or serif.".to_owned())
            }
        })
        .transpose()?;
    let colors = a
        .colors
        .map(|list| {
            if list.len() > 4 {
                return Err("Choose up to 4 accent colors.".to_owned());
            }
            list.iter().map(|c| valid_hex_color(c)).collect::<StudioResult<Vec<_>>>()
        })
        .transpose()?;
    if a.pictures.is_empty() || a.pictures.len() > 4 {
        return Err("Choose 1 to 4 pictures for the thumbnail.".into());
    }
    let mut pictures = Vec::with_capacity(a.pictures.len());
    for p in a.pictures {
        let mut row = Map::new();
        match (p.pick_job_id, p.frame_index, p.time) {
            (Some(pid), Some(fi), None) => {
                validate_uuid(&pid, "frame picker job")?;
                if !(1..=24).contains(&fi) {
                    return Err("Choose a valid picked frame.".into());
                }
                row.insert("pick_job_id".into(), json!(pid));
                row.insert("frame_index".into(), json!(fi));
            }
            (None, None, Some(t)) => {
                if !t.is_finite() || !(0.0..=1e7).contains(&t) {
                    return Err("Choose a valid frame time.".into());
                }
                row.insert("time".into(), json!(t));
            }
            (None, None, None) => {}
            _ => return Err("Choose either a picked frame or a video timestamp.".into()),
        }
        if let Some(sb) = p.subject {
            if [sb.x, sb.y, sb.width, sb.height]
                .iter()
                .any(|n| !n.is_finite() || !(0.0..=1.0).contains(n))
            {
                return Err("Subject box values must be between 0 and 1.".into());
            }
            row.insert(
                "subject".into(),
                json!({"x": sb.x, "y": sb.y, "width": sb.width, "height": sb.height}),
            );
        }
        pictures.push(Value::Object(row));
    }

    let mut out = Map::new();
    out.insert("title".into(), json!(title));
    if let Some(st) = short_title {
        out.insert("short_title".into(), json!(st));
    }
    out.insert("formats".into(), json!(formats));
    out.insert("layouts".into(), json!(layouts));
    if let Some(tf) = typeface {
        out.insert("typeface".into(), json!(tf));
    }
    if let Some(cs) = colors {
        if !cs.is_empty() {
            out.insert("colors".into(), json!(cs));
        }
    }
    out.insert("type_variants".into(), json!(a.type_variants.unwrap_or(false)));
    out.insert("pictures".into(), json!(pictures));
    if let Some(people) = a.people {
        if people.len() > 8 {
            return Err("Check the likeness approval list and try again.".into());
        }
        let mut answers = Vec::with_capacity(people.len());
        for ans in people {
            let pic_id = safe_token(&ans.picture, 64, "picture ID")?;
            let kind = ans.answer.trim().to_ascii_lowercase();
            if !matches!(kind.as_str(), "approved" | "nobody" | "not_real") {
                return Err("Choose approved, nobody, or not_real.".into());
            }
            let mut row = Map::new();
            row.insert("picture".into(), json!(pic_id));
            row.insert("answer".into(), json!(kind));
            if let Some(names) = ans.names {
                if names.len() > 12 {
                    return Err("List up to 12 names per picture.".into());
                }
                let clean: Vec<String> = names
                    .iter()
                    .map(|n| safe_text(n, 80, false, "name"))
                    .collect::<StudioResult<_>>()?;
                row.insert("names".into(), json!(clean));
            }
            if let Some(by) = ans.approved_by {
                if !by.trim().is_empty() {
                    row.insert("approved_by".into(), json!(safe_text(&by, 80, false, "approver")?));
                }
            }
            answers.push(Value::Object(row));
        }
        out.insert("people".into(), json!(answers));
    }
    Ok(Value::Object(out))
}

pub(super) fn design_need(_asked: &Value, _about: &About) -> u64 {
    128 * MB
}

fn resolve_picked_frame(
    jobs_dir: &Path,
    id: &str,
    frame_index: u8,
    project: &str,
) -> StudioResult<PathBuf> {
    validate_uuid(id, "frame picker job")?;
    not_link(jobs_dir)?;
    let job_dir = jobs_dir.join(id);
    not_link(&job_dir)?;
    let jobs_real = jobs_dir
        .canonicalize()
        .map_err(|_| "The picked frames are no longer available.")?;
    let job_real = job_dir
        .canonicalize()
        .map_err(|_| "The picked frames are no longer available.")?;
    if job_real.parent() != Some(jobs_real.as_path()) || !job_real.is_dir() {
        return Err("The picked frames are no longer available.".into());
    }
    let Some(rec) = super::read(&job_dir) else {
        return Err("The picked frames are no longer available.".into());
    };
    if rec.project != project || rec.tool != PICK || rec.status != Status::Done {
        return Err("Choose picked frames from this project.".into());
    }
    let files_dir = job_real.join("files");
    not_link(&files_dir)?;
    let frame_name = format!("frame-{frame_index}.png");
    let frame_path = files_dir.join(&frame_name);
    not_link(&frame_path)?;
    let files_real = files_dir
        .canonicalize()
        .map_err(|_| "That picked frame is no longer available.")?;
    let frame_real = frame_path
        .canonicalize()
        .map_err(|_| "That picked frame is no longer available.")?;
    if frame_real.parent() != Some(files_real.as_path()) || !frame_real.is_file() {
        return Err("That picked frame is no longer available.".into());
    }
    Ok(frame_real)
}

pub(super) fn prepare_design(
    folder: &Path,
    record: &Record,
    source_path: &Path,
    settings: &mut Value,
) -> StudioResult<()> {
    let jobs_dir = folder
        .parent()
        .ok_or("The Studio library is unavailable.")?;
    let pics = settings["pictures"]
        .as_array_mut()
        .ok_or(UNREADABLE)?;
    for pic in pics.iter_mut() {
        let obj = pic.as_object_mut().ok_or(UNREADABLE)?;
        let pid = obj.remove("pick_job_id");
        let fi = obj.remove("frame_index");
        if let (Some(pid_v), Some(fi_v)) = (pid, fi) {
            let id = pid_v.as_str().ok_or("Choose a valid frame picker job.")?;
            let idx = fi_v
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .ok_or("Choose a valid picked frame.")?;
            let frame = resolve_picked_frame(jobs_dir, id, idx, &record.project)?;
            obj.insert("file".into(), json!(plain_abs_path(&frame)?));
        } else {
            obj.insert("file".into(), json!(plain_abs_path(source_path)?));
        }
    }
    Ok(())
}

fn extract_editable(design_json: &Value) -> Value {
    let text_layer = design_json["layers"]
        .as_array()
        .and_then(|list| list.iter().find(|l| l["type"] == "text"))
        .map(|l| {
            json!({
                "id": l["id"].as_str().unwrap_or("title"),
                "text": l["text"].as_str().unwrap_or(""),
                "typeface": l["typeface"].as_str().unwrap_or("solid"),
                "capitals": l["capitals"] == true,
                "align": l["align"].as_str().unwrap_or("center"),
                "ink": l["ink"].as_str().unwrap_or("#FFFFFF"),
                "outline": finite_num(&l["outline"]),
                "outline_ink": l["outlineInk"].as_str().unwrap_or("#000000"),
                "label": l["label"].as_str(),
                "visible": l["visible"] != false,
            })
        })
        .unwrap_or(Value::Null);
    json!({
        "background": design_json["background"].as_str().unwrap_or("#000000"),
        "text_layer": text_layer,
    })
}

pub(super) fn design_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    let work = files.with_file_name("work");
    let folders: [&Path; 2] = [&work, files];
    let status = raw["status"].as_str().unwrap_or("");
    if status == "needs_approval" {
        let questions: Vec<Value> = raw["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .map(|q| {
                json!({
                    "picture": q["picture"].as_str().unwrap_or(""),
                    "faces_found": q["faces_found"].clone(),
                    "question": q["question"].as_str().map_or_else(String::new, |s| run::plain(s, &folders)),
                    "answers": ["approved", "nobody", "not_real"],
                })
            })
            .collect();
        return Ok(json!({
            "status": "needs_approval",
            "files": [],
            "designs": [],
            "questions": questions,
            "notes": scrub_strings(raw.get("notes"), &folders, 32),
            "review_required": true,
        }));
    }
    if !matches!(status, "made" | "needs_work") {
        return Err(UNREADABLE.into());
    }
    let raw_designs = raw["designs"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 60)
        .ok_or(UNREADABLE)?;

    not_link(files)?;
    let priv_dir = files.join(PRIVATE_DIR);
    let priv_pics = priv_dir.join("pictures");
    let priv_designs = priv_dir.join("designs");
    fs::create_dir_all(&priv_pics)
        .map_err(|_| "Studio could not prepare the thumbnail folder.")?;
    fs::create_dir_all(&priv_designs)
        .map_err(|_| "Studio could not prepare the thumbnail folder.")?;
    not_link(&priv_dir)?;
    not_link(&priv_pics)?;
    not_link(&priv_designs)?;

    // Stage all source PNGs privately so later `render` jobs can reuse them safely.
    let work_pics = work.join("pictures");
    if work_pics.is_dir() && !is_link(&work_pics) {
        for entry in fs::read_dir(&work_pics).map_err(|_| UNREADABLE)? {
            let entry = entry.map_err(|_| UNREADABLE)?;
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else { continue };
            if name_str.ends_with(".png") && !is_link(&entry.path()) {
                let _ = stage_exact(
                    &work_pics.join(name_str),
                    &work_pics,
                    &priv_pics.join(name_str),
                    &priv_pics,
                )?;
            }
        }
    }

    let (cmp_bytes, cmp_sha) = stage_exact(
        &work.join("compare.png"),
        &work,
        &files.join("compare.png"),
        files,
    )?;
    let mut out_files = vec![json!({
        "name": "compare.png",
        "label": "Compare sheet",
        "bytes": cmp_bytes,
        "sha256": cmp_sha,
    })];

    let work_fin = work.join("finished");
    let work_des = work.join("designs");
    let mut designs = Vec::with_capacity(raw_designs.len());
    for d in raw_designs {
        let name = safe_token(d["name"].as_str().ok_or(UNREADABLE)?, 64, "design name")?;
        let fmt = d["format"].as_str().unwrap_or("youtube");
        let width = d["width"].as_u64().unwrap_or(0);
        let height = d["height"].as_u64().unwrap_or(0);
        let jpg_name = format!("{name}.jpg");
        let png_name = format!("{name}.png");
        let json_name = format!("{name}.json");

        let (jpg_bytes, jpg_sha) = stage_exact(
            &work_fin.join(&jpg_name),
            &work_fin,
            &files.join(&jpg_name),
            files,
        )?;
        let (png_bytes, png_sha) = stage_exact(
            &work_fin.join(&png_name),
            &work_fin,
            &files.join(&png_name),
            files,
        )?;
        let _ = stage_exact(
            &work_des.join(&json_name),
            &work_des,
            &priv_designs.join(&json_name),
            &priv_designs,
        )?;
        let design_val: Value =
            serde_json::from_slice(&fs::read(priv_designs.join(&json_name)).map_err(|_| UNREADABLE)?)
                .map_err(|_| UNREADABLE)?;
        let editable = extract_editable(&design_val);

        let jpg_index = out_files.len();
        out_files.push(json!({
            "name": jpg_name,
            "label": format!("{} JPEG", format_label(fmt)),
            "bytes": jpg_bytes,
            "sha256": jpg_sha,
            "width": width,
            "height": height,
        }));
        let png_index = out_files.len();
        out_files.push(json!({
            "name": png_name,
            "label": format!("{} PNG", format_label(fmt)),
            "bytes": png_bytes,
            "sha256": png_sha,
            "width": width,
            "height": height,
        }));

        let scrub_opt = |v: &Value| {
            v.as_str()
                .map_or(Value::Null, |s| json!(run::plain(s, &folders)))
        };
        designs.push(json!({
            "name": name,
            "layout": d["layout"].as_str().unwrap_or(&name),
            "format": fmt,
            "width": width,
            "height": height,
            "ready": d["ready"] == true,
            "revision": 1,
            "jpg_index": jpg_index,
            "png_index": png_index,
            "jpg_bytes": jpg_bytes,
            "png_bytes": png_bytes,
            "png_fits": d["png_fits"] == true,
            "jpeg_quality": d["jpeg_quality"].as_u64().unwrap_or(0),
            "jpeg_limit": d["jpeg_limit"].as_u64().unwrap_or(2_000_000),
            "problems": scrub_strings(d.get("problems"), &folders, 24),
            "cautions": scrub_strings(d.get("cautions"), &folders, 24),
            "promise": scrub_opt(&d["promise"]),
            "promise_limit": scrub_opt(&d["promise_limit"]),
            "editable": editable,
        }));
    }

    let left_out: Vec<Value> = raw["left_out"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .map(|s| {
            json!({
                "name": s["name"].as_str().unwrap_or(""),
                "why": s["why"].as_str().map_or_else(String::new, |t| run::plain(t, &folders)),
            })
        })
        .collect();
    let ready_count = designs.iter().filter(|d| d["ready"] == true).count();
    let scrub_opt = |v: &Value| {
        v.as_str()
            .map_or(Value::Null, |s| json!(run::plain(s, &folders)))
    };
    Ok(json!({
        "status": status,
        "files": out_files,
        "compare_index": 0,
        "designs": designs,
        "ready": ready_count,
        "left_out": left_out,
        "questions": [],
        "notes": scrub_strings(raw.get("notes"), &folders, 32),
        "faces_checked": raw["faces_checked"] == true,
        "promise": scrub_opt(&raw["promise"]),
        "promise_limit": scrub_opt(&raw["promise_limit"]),
        "review_required": true,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignEdits {
    text: Option<String>,
    typeface: Option<String>,
    capitals: Option<bool>,
    align: Option<String>,
    ink: Option<String>,
    outline: Option<f64>,
    outline_ink: Option<String>,
    label: Option<Value>,
    background: Option<String>,
    text_visible: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderAsked {
    id: String,
    design: String,
    edits: DesignEdits,
}

fn apply_edits(design: &mut Value, edits: &DesignEdits) -> StudioResult<()> {
    if let Some(ref bg) = edits.background {
        design["background"] = json!(valid_hex_color(bg)?);
    }
    let layer = design["layers"]
        .as_array_mut()
        .and_then(|list| list.iter_mut().find(|l| l["type"] == "text"))
        .ok_or("This design has no editable title layer.")?;
    if let Some(ref t) = edits.text {
        layer["text"] = json!(safe_text(t, 200, false, "title")?);
    }
    if let Some(ref tf) = edits.typeface {
        let s = tf.trim().to_ascii_lowercase();
        if !VALID_TYPEFACES.contains(&s.as_str()) {
            return Err("Choose tall, solid, wide, or serif.".into());
        }
        layer["typeface"] = json!(s);
    }
    if let Some(cap) = edits.capitals {
        layer["capitals"] = json!(cap);
    }
    if let Some(ref al) = edits.align {
        let s = al.trim().to_ascii_lowercase();
        if !VALID_ALIGNS.contains(&s.as_str()) {
            return Err("Choose left, center, or right alignment.".into());
        }
        layer["align"] = json!(s);
    }
    if let Some(ref ink) = edits.ink {
        layer["ink"] = json!(valid_hex_color(ink)?);
    }
    if let Some(o) = edits.outline {
        if !o.is_finite() || !(0.0..=60.0).contains(&o) {
            return Err("Choose an outline width between 0 and 60.".into());
        }
        layer["outline"] = json!(o);
    }
    if let Some(ref oi) = edits.outline_ink {
        layer["outlineInk"] = json!(valid_hex_color(oi)?);
    }
    if let Some(ref lbl) = edits.label {
        match lbl {
            Value::Null => layer["label"] = Value::Null,
            Value::String(s) if s.trim().is_empty() => layer["label"] = Value::Null,
            Value::String(s) => layer["label"] = json!(valid_hex_color(s)?),
            _ => return Err("Choose a valid #RRGGBB label color.".into()),
        }
    }
    if let Some(vis) = edits.text_visible {
        layer["visible"] = json!(vis);
    }
    Ok(())
}

impl Desk {
    pub(super) fn render_thumb(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: RenderAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the thumbnail edit settings and try again.")?;
        validate_uuid(&a.id, "thumbnail job")?;
        let design_name = safe_token(&a.design, 64, "design name")?;

        let folder = {
            let mut shelf = self.shelf(root)?;
            let job = shelf.job(&json!(a.id), project)?;
            if job.record.tool != DESIGN || job.record.status != Status::Done {
                return Err("Choose a finished thumbnail design first.".into());
            }
            if job.record.result["status"] == "needs_approval" {
                return Err("Approve likeness rights before editing a design.".into());
            }
            job.folder.clone()
        };
        apart(&folder)?;
        let hold = again(PATIENCE, || claim(&folder).map_err(|e| (true, e)))?;
        let mut record = super::read(&folder).ok_or(GONE)?;
        if record.project != project || record.tool != DESIGN || record.status != Status::Done {
            return Err("Choose a finished thumbnail design first.".into());
        }
        let files_dir = folder.join("files");
        let priv_dir = files_dir.join(PRIVATE_DIR);
        let priv_designs = priv_dir.join("designs");
        not_link(&files_dir)?;
        not_link(&priv_dir)?;
        not_link(&priv_designs)?;
        let json_path = priv_designs.join(format!("{design_name}.json"));
        not_link(&json_path)?;
        let pd_real = priv_designs
            .canonicalize()
            .map_err(|_| "This design file is no longer available.")?;
        let jp_real = json_path
            .canonicalize()
            .map_err(|_| "This design file is no longer available.")?;
        if jp_real.parent() != Some(pd_real.as_path()) || !jp_real.is_file() {
            return Err("This design file is no longer available.".into());
        }
        let mut patched: Value =
            serde_json::from_slice(&fs::read(&jp_real).map_err(|_| UNREADABLE)?)
                .map_err(|_| UNREADABLE)?;
        apply_edits(&mut patched, &a.edits)?;

        let payload = json!({
            "design": patched,
            "folder": plain_abs_path(&priv_dir)?,
        });
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "render", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            if raw["status"] == "needs_approval" {
                return Err("Likeness approval is required before rendering this design.".into());
            }
            let d = raw["designs"]
                .as_array()
                .and_then(|arr| arr.first())
                .ok_or(UNREADABLE)?;
            let work = tmp_folder.join("work");
            let work_fin = work.join("finished");
            let work_des = work.join("designs");
            let folders: [&Path; 3] = [&work, &files_dir, &priv_dir];

            let src_jpg = PathBuf::from(d["jpeg"].as_str().ok_or(UNREADABLE)?);
            let src_png = PathBuf::from(d["png"].as_str().ok_or(UNREADABLE)?);
            let src_json = PathBuf::from(d["design"].as_str().ok_or(UNREADABLE)?);
            for (src, parent) in [
                (&src_jpg, &work_fin),
                (&src_png, &work_fin),
                (&src_json, &work_des),
            ] {
                not_link(src)?;
                let sr = src.canonicalize().map_err(|_| UNREADABLE)?;
                let pr = parent.canonicalize().map_err(|_| UNREADABLE)?;
                if sr.parent() != Some(pr.as_path()) || !sr.is_file() {
                    return Err(UNREADABLE.into());
                }
            }
            let jpg_data = fs::read(&src_jpg).map_err(|_| UNREADABLE)?;
            let png_data = fs::read(&src_png).map_err(|_| UNREADABLE)?;
            let json_data = fs::read(&src_json).map_err(|_| UNREADABLE)?;
            let new_design_val: Value =
                serde_json::from_slice(&json_data).map_err(|_| UNREADABLE)?;
            let editable = extract_editable(&new_design_val);

            let jpg_name = format!("{design_name}.jpg");
            let png_name = format!("{design_name}.png");
            crate::productions::replace(&files_dir.join(&jpg_name), &jpg_data)
                .map_err(|_| "Studio could not update the thumbnail JPEG.")?;
            crate::productions::replace(&files_dir.join(&png_name), &png_data)
                .map_err(|_| "Studio could not update the thumbnail PNG.")?;
            crate::productions::replace(&jp_real, &json_data)
                .map_err(|_| "Studio could not update the design file.")?;

            let (jpg_bytes, jpg_sha) = hash_file(&files_dir.join(&jpg_name))?;
            let (png_bytes, png_sha) = hash_file(&files_dir.join(&png_name))?;

            if let Some(files_arr) = record.result["files"].as_array_mut() {
                for f in files_arr.iter_mut() {
                    if f["name"] == jpg_name {
                        f["bytes"] = json!(jpg_bytes);
                        f["sha256"] = json!(jpg_sha);
                    } else if f["name"] == png_name {
                        f["bytes"] = json!(png_bytes);
                        f["sha256"] = json!(png_sha);
                    }
                }
            }
            let scrub_opt = |v: &Value| {
                v.as_str()
                    .map_or(Value::Null, |s| json!(run::plain(s, &folders)))
            };
            let mut updated_design = Value::Null;
            if let Some(designs_arr) = record.result["designs"].as_array_mut() {
                for entry in designs_arr.iter_mut() {
                    if entry["name"] == design_name {
                        let rev = entry["revision"].as_u64().unwrap_or(1) + 1;
                        entry["revision"] = json!(rev);
                        entry["ready"] = json!(d["ready"] == true);
                        entry["jpg_bytes"] = json!(jpg_bytes);
                        entry["png_bytes"] = json!(png_bytes);
                        entry["png_fits"] = json!(d["png_fits"] == true);
                        entry["jpeg_quality"] = json!(d["jpeg_quality"].as_u64().unwrap_or(0));
                        entry["problems"] = json!(scrub_strings(d.get("problems"), &folders, 24));
                        entry["cautions"] = json!(scrub_strings(d.get("cautions"), &folders, 24));
                        entry["promise"] = scrub_opt(&d["promise"]);
                        entry["promise_limit"] = scrub_opt(&d["promise_limit"]);
                        entry["editable"] = editable.clone();
                        updated_design = entry.clone();
                    }
                }
                let ready_count = designs_arr.iter().filter(|x| x["ready"] == true).count();
                record.result["ready"] = json!(ready_count);
            }
            store(&folder, &record, PATIENCE)?;
            drop(hold);
            let mut shelf = self.shelf(root)?;
            let job = shelf.job(&json!(a.id), project)?;
            job.record = record;
            Ok(json!({
                "job": job.view(),
                "design": updated_design,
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
            title: "Clip.mp4".into(),
            video,
            audio: true,
            seconds: 6.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            silent: false,
        }
    }

    #[test]
    fn pick_and_design_settings_validate_strictly() {
        assert!(pick_settings(&json!({}), &sample_about(false)).is_err());
        assert_eq!(pick_settings(&json!({"count": 4, "start": 0.5, "end": 4.0}), &sample_about(true)).unwrap()["count"], 4);
        assert!(pick_settings(&json!({"count": 0}), &sample_about(true)).is_err());
        assert!(pick_settings(&json!({"count": 13}), &sample_about(true)).is_err());
        assert!(pick_settings(&json!({"start": 4.0, "end": 2.0}), &sample_about(true)).is_err());
        assert!(pick_settings(&json!({"sources": []}), &sample_about(true)).is_err());

        let ok = design_settings(
            &json!({
                "title": "Test Title",
                "formats": ["youtube", "square"],
                "layouts": ["full", "headline"],
                "typeface": "tall",
                "colors": ["#ffd400"],
                "pictures": [{"time": 1.5}],
                "people": [{"picture": "abc123", "answer": "nobody"}],
            }),
            &sample_about(true),
        )
        .unwrap();
        assert_eq!(ok["colors"][0], "#FFD400");
        assert!(design_settings(&json!({"title": " ", "pictures": [{"time": 0.0}]}), &sample_about(true)).is_err());
        assert!(design_settings(&json!({"title": "Hi", "pictures": [{"time": 0.0, "pick_job_id": Uuid::new_v4().to_string(), "frame_index": 1}]}), &sample_about(true)).is_err());
        assert!(design_settings(&json!({"title": "Hi", "pictures": []}), &sample_about(true)).is_err());
        assert!(design_settings(&json!({"title": "Hi", "formats": ["tiktok"], "pictures": [{"time": 0.0}]}), &sample_about(true)).is_err());
        assert!(design_settings(&json!({"title": "Hi", "font": "C:\\a.ttf", "pictures": [{"time": 0.0}]}), &sample_about(true)).is_err());
    }

    #[test]
    fn results_stage_privately_and_strip_paths() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let files = dir.path().join("files");
        fs::create_dir_all(work.join("pictures")).unwrap();
        fs::create_dir_all(work.join("finished")).unwrap();
        fs::create_dir_all(work.join("designs")).unwrap();
        fs::create_dir_all(&files).unwrap();

        // needs_approval leaves zero files.
        let asked = design_result(
            &json!({
                "status": "needs_approval",
                "questions": [{"picture": "pic1", "faces_found": 1, "question": format!("Approve {}", work.display()), "answers": ["approved","nobody","not_real"]}],
                "notes": ["Nothing made yet."],
            }),
            &sample_about(true),
            &files,
        )
        .unwrap();
        assert_eq!(asked["status"], "needs_approval");
        assert_eq!(asked["files"], json!([]));
        assert!(!asked.to_string().contains(&work.to_string_lossy().replace('\\', "\\\\")));

        // Made design stages compare/jpg/png publicly and picture/design.json privately.
        fs::write(work.join("compare.png"), b"\x89PNG\r\n\x1a\ncmp").unwrap();
        fs::write(work.join("pictures/picture-1.png"), b"\x89PNG\r\n\x1a\np1").unwrap();
        fs::write(work.join("finished/full-youtube.jpg"), b"\xff\xd8\xff\xe0jpg").unwrap();
        fs::write(work.join("finished/full-youtube.png"), b"\x89PNG\r\n\x1a\npng").unwrap();
        fs::write(
            work.join("designs/full-youtube.json"),
            serde_json::to_vec(&json!({
                "kind": "producer_thumbnail",
                "version": 1,
                "name": "full",
                "format": "youtube",
                "background": "#102030",
                "layers": [{"id": "title", "type": "text", "text": "Hello", "typeface": "solid", "capitals": true, "align": "left", "ink": "#FFFFFF", "outline": 0, "outlineInk": "#000000", "label": null, "visible": true}]
            }))
            .unwrap(),
        )
        .unwrap();
        let made = design_result(
            &json!({
                "status": "made",
                "designs": [{
                    "name": "full-youtube", "layout": "full", "format": "youtube",
                    "width": 1280, "height": 720, "ready": true, "png_fits": true,
                    "jpeg_quality": 92, "jpeg_limit": 2000000,
                    "problems": [], "cautions": [format!("Note {}", work.display())],
                    "promise": "Every picture is a real frame.", "promise_limit": null,
                }],
                "left_out": [],
                "notes": [],
                "faces_checked": true,
                "promise": "Every picture is a real frame.",
                "promise_limit": null,
            }),
            &sample_about(true),
            &files,
        )
        .unwrap();
        assert!(files.join("compare.png").is_file());
        assert!(files.join("full-youtube.jpg").is_file());
        assert!(files.join("full-youtube.png").is_file());
        assert!(files.join("private/pictures/picture-1.png").is_file());
        assert!(files.join("private/designs/full-youtube.json").is_file());
        let text = made.to_string();
        assert!(!text.contains("private"));
        assert!(!text.contains(".json"));
        assert!(!text.contains(&work.to_string_lossy().replace('\\', "\\\\")));
    }

    #[test]
    fn apply_edits_updates_only_background_and_text_layer() {
        let mut d = json!({
            "background": "#000000",
            "people": [{"picture": "abc", "answer": "nobody"}],
            "layers": [
                {"id": "pic", "type": "picture", "picture": "abc"},
                {"id": "title", "type": "text", "text": "Old", "typeface": "solid", "align": "left", "ink": "#FFFFFF", "outline": 0, "outlineInk": "#000000", "label": null, "capitals": false, "visible": true},
            ]
        });
        let edits: DesignEdits = serde_json::from_value(json!({
            "text": "New Title",
            "typeface": "tall",
            "capitals": true,
            "align": "center",
            "ink": "#ffd400",
            "background": "#112233",
        }))
        .unwrap();
        apply_edits(&mut d, &edits).unwrap();
        assert_eq!(d["background"], "#112233");
        assert_eq!(d["layers"][1]["text"], "New Title");
        assert_eq!(d["layers"][1]["typeface"], "tall");
        assert_eq!(d["layers"][1]["ink"], "#FFD400");
        assert_eq!(d["people"][0]["answer"], "nobody");
        let bad: DesignEdits = serde_json::from_value(json!({"ink": "red"})).unwrap();
        assert!(apply_edits(&mut d, &bad).is_err());
    }
}
