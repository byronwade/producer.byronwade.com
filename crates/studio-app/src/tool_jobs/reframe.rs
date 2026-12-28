//! Subject tracking and automatic reframing via `media-reframe`.
//! Strips every filesystem path from settings and results, links `reframe-video`
//! to `track-subject` strictly via project- and source-scoped job UUIDs (keeping
//! `track.json` private inside `files/`), and idempotently stages rendered
//! `reframed-{aspect}.mp4` outputs with SHA-256 verification.
use super::{
    run,
    tools::{About, UNREADABLE},
};
use crate::StudioResult;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) const TRACK: &str = "track-subject";
pub(crate) const REFRAME: &str = "reframe-video";
pub(crate) const TRACK_FILE: &str = "track.json";

pub(super) fn track_need(_asked: &Value, _about: &About) -> u64 {
    0
}

pub(super) fn reframe_need(asked: &Value, _about: &About) -> u64 {
    if asked["render"] == false {
        0
    } else {
        128 * 1024 * 1024
    }
}

fn default_true() -> bool {
    true
}

fn bounded(v: f64, lo: f64, hi: f64, what: &str) -> StudioResult<()> {
    if !v.is_finite() || !(lo..=hi).contains(&v) {
        return Err(format!("Choose a valid {what} value."));
    }
    Ok(())
}

fn opt_bounded(v: Option<f64>, lo: f64, hi: f64, what: &str) -> StudioResult<()> {
    if let Some(n) = v {
        bounded(n, lo, hi, what)?;
    }
    Ok(())
}

fn finite_num(value: &Value) -> Value {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .map_or(Value::Null, |n| json!(n))
}

fn safe_slug(title: &str, fallback: &str) -> String {
    let base = title.rsplit_once('.').map_or(title, |(stem, _)| stem);
    let mut out = String::new();
    let mut dash = false;
    for c in base.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            if dash && !out.is_empty() {
                out.push('-');
            }
            out.push(c);
            dash = false;
        } else if (c == '-' || c.is_whitespace()) && !out.is_empty() {
            dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches(['-', '_']);
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn clean_text(raw: &str, max: usize) -> String {
    raw.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_owned()
}

fn scrub_strings(value: Option<&Value>, folders: &[&Path], max: usize) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(max)
        .filter_map(Value::as_str)
        .map(|s| run::plain(s, folders))
        .collect()
}

fn not_link(path: &Path) -> StudioResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    Ok(())
}

fn validate_range(
    start: Option<f64>,
    end: Option<f64>,
    out: &mut Map<String, Value>,
) -> StudioResult<()> {
    opt_bounded(start, 0.0, 86400.0, "start time")?;
    opt_bounded(end, 0.0, 86400.0, "end time")?;
    if let (Some(a), Some(b)) = (start, end) {
        if b - a < 0.1 - 1e-6 {
            return Err("Choose at least a tenth of a second of this video.".into());
        }
    }
    if let Some(a) = start {
        out.insert("start".into(), json!(a));
    }
    if let Some(b) = end {
        out.insert("end".into(), json!(b));
    }
    Ok(())
}

fn validate_box_coords(x: f64, y: f64, w: f64, h: f64) -> StudioResult<()> {
    bounded(x, 0.0, 1.0, "box x")?;
    bounded(y, 0.0, 1.0, "box y")?;
    bounded(w, 0.005, 1.0, "box width")?;
    bounded(h, 0.005, 1.0, "box height")?;
    if x + w > 1.0001 || y + h > 1.0001 {
        return Err("Keep the subject box inside the picture.".into());
    }
    Ok(())
}

fn validate_uuid(id: &str, what: &str) -> StudioResult<()> {
    Uuid::parse_str(id).map_err(|_| format!("Choose a valid {what}."))?;
    Ok(())
}

fn stage_file_into_files(
    work: &Path,
    files: &Path,
    src_name: &str,
    dest_name: &str,
) -> StudioResult<PathBuf> {
    if src_name.contains([':', '/', '\\']) || dest_name.contains([':', '/', '\\']) {
        return Err(UNREADABLE.into());
    }
    not_link(work)?;
    not_link(files)?;
    let src = work.join(src_name);
    let dest = files.join(dest_name);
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
                .map_err(|_| "Studio could not save the reframing file safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    not_link(&dest)?;
    let files_real = files.canonicalize().map_err(|_| UNREADABLE)?;
    let dest_real = dest.canonicalize().map_err(|_| UNREADABLE)?;
    if dest_real.parent() != Some(files_real.as_path()) || !dest_real.is_file() {
        return Err(UNREADABLE.into());
    }
    Ok(dest)
}

fn stage_track_file(work: &Path, files: &Path) -> StudioResult<()> {
    let dest = stage_file_into_files(work, files, TRACK_FILE, TRACK_FILE)?;
    let bytes = {
        let file = File::options()
            .write(true)
            .open(&dest)
            .map_err(|_| "Studio could not save the subject track safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the subject track safely.")?;
        file.metadata()
            .map_err(|_| "Studio could not save the subject track safely.")?
            .len()
    };
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    Ok(())
}

fn stage_video(
    work: &Path,
    files: &Path,
    src_name: &str,
    dest_name: &str,
    aspect: &str,
) -> StudioResult<Value> {
    stage_file_into_files(work, files, src_name, dest_name)?;
    let owned = super::tools::owned(files, dest_name)?;
    let bytes = {
        let file = File::options()
            .write(true)
            .open(&owned)
            .map_err(|_| "Studio could not save the reframed video safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the reframed video safely.")?;
        file.metadata()
            .map_err(|_| "Studio could not save the reframed video safely.")?
            .len()
    };
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    let mut hash = Sha256::new();
    let mut reader = File::open(&owned)
        .map_err(|_| "Studio could not verify the reframed video.")?;
    std::io::copy(&mut reader, &mut hash)
        .map_err(|_| "Studio could not verify the reframed video.")?;
    let sha256 = format!("{:x}", hash.finalize());
    Ok(json!({
        "name": dest_name,
        "role": "reframed",
        "label": format!("Reframed video ({aspect})"),
        "bytes": bytes,
        "sha256": sha256,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxSpec {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    time: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CorrectionSpec {
    time: f64,
    hidden: Option<bool>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackAsked {
    #[serde(rename = "box")]
    subject_box: BoxSpec,
    start: Option<f64>,
    end: Option<f64>,
    wait: Option<f64>,
    corrections: Option<Vec<CorrectionSpec>>,
    cuts: Option<Vec<f64>>,
}

pub(super) fn track_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("Choose a video clip to track.".into());
    }
    let s: TrackAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the subject tracking settings and try again.")?;
    validate_box_coords(
        s.subject_box.x,
        s.subject_box.y,
        s.subject_box.width,
        s.subject_box.height,
    )?;
    opt_bounded(s.subject_box.time, 0.0, 86400.0, "box time")?;
    opt_bounded(s.wait, 0.0, 3600.0, "wait time")?;

    let mut box_obj = Map::new();
    box_obj.insert("x".into(), json!(s.subject_box.x));
    box_obj.insert("y".into(), json!(s.subject_box.y));
    box_obj.insert("width".into(), json!(s.subject_box.width));
    box_obj.insert("height".into(), json!(s.subject_box.height));
    if let Some(t) = s.subject_box.time {
        box_obj.insert("time".into(), json!(t));
    }

    let mut out = Map::new();
    out.insert("box".into(), Value::Object(box_obj));
    validate_range(s.start, s.end, &mut out)?;
    if let Some(w) = s.wait {
        out.insert("wait".into(), json!(w));
    }
    if let Some(fixes) = s.corrections {
        if fixes.len() > 200 {
            return Err("Give at most 200 tracking corrections.".into());
        }
        let mut clean = Vec::with_capacity(fixes.len());
        for f in fixes {
            bounded(f.time, 0.0, 86400.0, "correction time")?;
            if f.hidden == Some(true) {
                if f.x.is_some() || f.y.is_some() || f.width.is_some() || f.height.is_some() {
                    return Err("A hidden correction cannot also carry a box.".into());
                }
                clean.push(json!({"time": f.time, "hidden": true}));
            } else {
                let (Some(x), Some(y), Some(w), Some(h)) = (f.x, f.y, f.width, f.height) else {
                    return Err("Each correction needs x, y, width, and height or hidden.".into());
                };
                validate_box_coords(x, y, w, h)?;
                clean.push(json!({"time": f.time, "x": x, "y": y, "width": w, "height": h}));
            }
        }
        if !clean.is_empty() {
            out.insert("corrections".into(), json!(clean));
        }
    }
    if let Some(cuts) = s.cuts {
        if cuts.len() > 500 {
            return Err("Give at most 500 cut positions.".into());
        }
        for &c in &cuts {
            bounded(c, 0.0, 86400.0, "cut time")?;
        }
        if !cuts.is_empty() {
            out.insert("cuts".into(), json!(cuts));
        }
    }
    Ok(Value::Object(out))
}

fn sanitize_unsure(value: Option<&Value>, folders: &[&Path]) -> Vec<Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(200)
        .filter(|u| u.is_object())
        .map(|u| {
            let mut obj = Map::new();
            obj.insert("start".into(), finite_num(&u["start"]));
            obj.insert("end".into(), finite_num(&u["end"]));
            obj.insert("followed".into(), json!(u["followed"] == true));
            obj.insert(
                "reason".into(),
                u["reason"]
                    .as_str()
                    .map_or(Value::Null, |r| json!(run::plain(r, folders))),
            );
            for k in ["x", "y", "width", "height"] {
                obj.insert(k.into(), finite_num(&u[k]));
            }
            if let Some(of) = u["of"].as_str() {
                obj.insert("of".into(), json!(run::plain(of, folders)));
            }
            Value::Object(obj)
        })
        .collect()
}

fn sanitize_box(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    let mut obj = Map::new();
    for k in ["x", "y", "width", "height", "time"] {
        if !v[k].is_null() {
            obj.insert(k.into(), finite_num(&v[k]));
        }
    }
    Value::Object(obj)
}

fn sanitize_corrections(value: Option<&Value>) -> Vec<Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(200)
        .filter(|f| f.is_object())
        .map(|f| {
            let mut obj = Map::new();
            obj.insert("time".into(), finite_num(&f["time"]));
            if f["hidden"] == true {
                obj.insert("hidden".into(), json!(true));
            } else {
                for k in ["x", "y", "width", "height"] {
                    obj.insert(k.into(), finite_num(&f[k]));
                }
            }
            Value::Object(obj)
        })
        .collect()
}

fn sanitize_stretches(value: Option<&Value>, max: usize) -> Vec<Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(max)
        .filter(|s| s.is_object())
        .map(|s| {
            let state = s["state"]
                .as_str()
                .filter(|st| ["person", "found", "guess", "lost"].contains(st))
                .unwrap_or("lost");
            json!({
                "start": finite_num(&s["start"]),
                "end": finite_num(&s["end"]),
                "frames": s["frames"].as_u64(),
                "state": state,
                "confidence": finite_num(&s["confidence"]),
            })
        })
        .collect()
}

pub(super) fn track_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    let frames = raw["frames"].as_u64().ok_or(UNREADABLE)?;
    let duration = raw["duration"]
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or(UNREADABLE)?;
    let found = raw["found"].as_u64().ok_or(UNREADABLE)?;
    let guessed = raw["guessed"].as_u64().ok_or(UNREADABLE)?;
    let lost = raw["lost"].as_u64().ok_or(UNREADABLE)?;

    let work = files
        .parent()
        .map(|p| p.join("work"))
        .unwrap_or_else(|| files.to_path_buf());
    let folders: [&Path; 2] = [&work, files];
    let track_name = raw["track"]
        .as_str()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .ok_or(UNREADABLE)?;
    if track_name != TRACK_FILE {
        return Err(UNREADABLE.into());
    }
    stage_track_file(&work, files)?;

    let cuts: Vec<Value> = raw["cuts"]
        .as_array()
        .into_iter()
        .flatten()
        .take(500)
        .filter_map(|v| v.as_f64().filter(|n| n.is_finite() && *n >= 0.0).map(|n| json!(n)))
        .collect();
    let keyframes: Vec<Value> = raw["keyframes"]
        .as_array()
        .into_iter()
        .flatten()
        .take(2000)
        .filter(|k| k.is_object())
        .map(|k| {
            let by = if k["by"] == "person" { "person" } else { "studio" };
            json!({
                "time": finite_num(&k["time"]),
                "x": finite_num(&k["x"]),
                "y": finite_num(&k["y"]),
                "width": finite_num(&k["width"]),
                "height": finite_num(&k["height"]),
                "by": by,
            })
        })
        .collect();
    let note = raw["note"]
        .as_str()
        .map(|s| json!(run::plain(s, &folders)))
        .unwrap_or(Value::Null);

    Ok(json!({
        "frames": frames,
        "duration": duration,
        "found": found,
        "guessed": guessed,
        "lost": lost,
        "last_seen": finite_num(&raw["last_seen"]),
        "damaged": raw["damaged"] == true,
        "box": sanitize_box(&raw["box"]),
        "corrections": sanitize_corrections(raw.get("corrections")),
        "cuts": cuts,
        "stretches": sanitize_stretches(raw.get("stretches"), 500),
        "review": sanitize_stretches(raw.get("review"), 200),
        "unsure": sanitize_unsure(raw.get("unsure"), &folders),
        "keyframes": keyframes,
        "note": note,
        "review_required": raw["review_required"].as_bool().unwrap_or(true),
    }))
}

#[derive(Clone, Copy, Debug, Deserialize, Default, PartialEq, Eq)]
enum Aspect {
    #[default]
    #[serde(rename = "9:16")]
    Vertical,
    #[serde(rename = "1:1")]
    Square,
    #[serde(rename = "4:5")]
    Portrait,
    #[serde(rename = "16:9")]
    Wide,
}

impl Aspect {
    fn as_str(self) -> &'static str {
        match self {
            Self::Vertical => "9:16",
            Self::Square => "1:1",
            Self::Portrait => "4:5",
            Self::Wide => "16:9",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Fill,
    Fit,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Fit => "fit",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearSpec {
    top: Option<f64>,
    bottom: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepSpec {
    name: Option<String>,
    start: Option<f64>,
    end: Option<f64>,
    track_job_id: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyframeSpec {
    time: f64,
    until: Option<f64>,
    x: Option<f64>,
    y: Option<f64>,
    zoom: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReframeAsked {
    #[serde(default)]
    aspect: Aspect,
    #[serde(default)]
    mode: Mode,
    track_job_id: Option<String>,
    keep: Option<Vec<KeepSpec>>,
    keyframes: Option<Vec<KeyframeSpec>>,
    start: Option<f64>,
    end: Option<f64>,
    cuts: Option<Vec<f64>>,
    room: Option<f64>,
    zoom: Option<f64>,
    max_speed: Option<f64>,
    max_acceleration: Option<f64>,
    clear: Option<ClearSpec>,
    background: Option<String>,
    long_side: Option<f64>,
    quality: Option<f64>,
    #[serde(default = "default_true")]
    render: bool,
}

pub(super) fn reframe_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video to reframe.".into());
    }
    let s: ReframeAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the reframing settings and try again.")?;
    let mut out = Map::new();
    out.insert("aspect".into(), json!(s.aspect.as_str()));
    out.insert("mode".into(), json!(s.mode.as_str()));
    if let Some(id) = s.track_job_id {
        validate_uuid(&id, "subject track")?;
        out.insert("track_job_id".into(), json!(id));
    }
    if let Some(keeps) = s.keep {
        if keeps.len() > 16 {
            return Err("Keep at most 16 areas or tracked subjects in view.".into());
        }
        let mut clean = Vec::with_capacity(keeps.len());
        for k in keeps {
            let mut obj = Map::new();
            if let Some(n) = k.name {
                let trimmed = clean_text(&n, 64);
                if !trimmed.is_empty() {
                    obj.insert("name".into(), json!(trimmed));
                }
            }
            opt_bounded(k.start, 0.0, 86400.0, "keep start time")?;
            opt_bounded(k.end, 0.0, 86400.0, "keep end time")?;
            if let (Some(a), Some(b)) = (k.start, k.end) {
                if b <= a {
                    return Err("A kept area must end after it starts.".into());
                }
            }
            if let Some(a) = k.start {
                obj.insert("start".into(), json!(a));
            }
            if let Some(b) = k.end {
                obj.insert("end".into(), json!(b));
            }
            let has_box =
                k.x.is_some() || k.y.is_some() || k.width.is_some() || k.height.is_some();
            match (k.track_job_id, has_box) {
                (Some(id), false) => {
                    validate_uuid(&id, "kept subject track")?;
                    obj.insert("track_job_id".into(), json!(id));
                }
                (None, true) => {
                    let (Some(x), Some(y), Some(w), Some(h)) = (k.x, k.y, k.width, k.height) else {
                        return Err("Each kept area needs x, y, width, and height.".into());
                    };
                    validate_box_coords(x, y, w, h)?;
                    obj.insert("x".into(), json!(x));
                    obj.insert("y".into(), json!(y));
                    obj.insert("width".into(), json!(w));
                    obj.insert("height".into(), json!(h));
                }
                _ => {
                    return Err(
                        "Choose either a tracked subject or a fixed area to keep in view.".into(),
                    );
                }
            }
            clean.push(Value::Object(obj));
        }
        if !clean.is_empty() {
            out.insert("keep".into(), json!(clean));
        }
    }
    if let Some(keys) = s.keyframes {
        if keys.len() > 200 {
            return Err("Give at most 200 camera keyframes.".into());
        }
        let mut clean = Vec::with_capacity(keys.len());
        for k in keys {
            bounded(k.time, 0.0, 86400.0, "keyframe time")?;
            opt_bounded(k.until, 0.0, 86400.0, "keyframe hold end")?;
            if k.until.is_some_and(|u| u < k.time) {
                return Err("A keyframe cannot end before it starts.".into());
            }
            opt_bounded(k.x, 0.0, 1.0, "keyframe x")?;
            opt_bounded(k.y, 0.0, 1.0, "keyframe y")?;
            opt_bounded(k.zoom, 1.0, 8.0, "keyframe zoom")?;
            if k.x.is_none() && k.y.is_none() && k.zoom.is_none() {
                return Err("A keyframe needs x, y, or zoom.".into());
            }
            let mut obj = Map::new();
            obj.insert("time".into(), json!(k.time));
            if let Some(u) = k.until {
                obj.insert("until".into(), json!(u));
            }
            if let Some(x) = k.x {
                obj.insert("x".into(), json!(x));
            }
            if let Some(y) = k.y {
                obj.insert("y".into(), json!(y));
            }
            if let Some(z) = k.zoom {
                obj.insert("zoom".into(), json!(z));
            }
            clean.push(Value::Object(obj));
        }
        if !clean.is_empty() {
            out.insert("keyframes".into(), json!(clean));
        }
    }
    validate_range(s.start, s.end, &mut out)?;
    if let Some(cuts) = s.cuts {
        if cuts.len() > 500 {
            return Err("Give at most 500 cut positions.".into());
        }
        for &c in &cuts {
            bounded(c, 0.0, 86400.0, "cut time")?;
        }
        if !cuts.is_empty() {
            out.insert("cuts".into(), json!(cuts));
        }
    }
    for (key, val, lo, hi, what) in [
        ("room", s.room, 0.0, 0.45, "framing room"),
        ("zoom", s.zoom, 1.0, 8.0, "zoom"),
        ("max_speed", s.max_speed, 0.05, 20.0, "maximum pan speed"),
        (
            "max_acceleration",
            s.max_acceleration,
            0.05,
            200.0,
            "maximum acceleration",
        ),
        ("long_side", s.long_side, 160.0, 7680.0, "output size"),
        ("quality", s.quality, 0.0, 40.0, "quality"),
    ] {
        opt_bounded(val, lo, hi, what)?;
        if let Some(v) = val {
            out.insert(key.into(), json!(v));
        }
    }
    if let Some(clear) = s.clear {
        let top = clear.top.unwrap_or(0.0);
        let bottom = clear.bottom.unwrap_or(0.0);
        bounded(top, 0.0, 0.8, "top clear area")?;
        bounded(bottom, 0.0, 0.8, "bottom clear area")?;
        if top + bottom > 0.85 {
            return Err("The clear areas leave no room for a picture.".into());
        }
        out.insert("clear".into(), json!({"top": top, "bottom": bottom}));
    }
    if let Some(bg) = s.background {
        let valid_hex = bg.len() == 7
            && bg.starts_with('#')
            && bg[1..].bytes().all(|b| b.is_ascii_hexdigit());
        if bg != "blur" && !valid_hex {
            return Err("Choose blur or a #RRGGBB background color.".into());
        }
        out.insert("background".into(), json!(bg));
    }
    out.insert("render".into(), json!(s.render));
    out.insert("threads".into(), json!(4));
    Ok(Value::Object(out))
}

fn plain_abs_path(path: &Path) -> StudioResult<String> {
    let text = path.to_str().ok_or("This subject track path cannot be read.")?;
    Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

fn resolve_track(
    jobs_dir: &Path,
    id: &str,
    project: &str,
    subject: &str,
    source: &Value,
) -> StudioResult<String> {
    validate_uuid(id, "subject track")?;
    not_link(jobs_dir)?;
    let job_dir = jobs_dir.join(id);
    not_link(&job_dir)?;
    let jobs_real = jobs_dir
        .canonicalize()
        .map_err(|_| "The subject track is no longer available.")?;
    let job_real = job_dir
        .canonicalize()
        .map_err(|_| "The subject track is no longer available.")?;
    if job_real.parent() != Some(jobs_real.as_path()) || !job_real.is_dir() {
        return Err("The subject track is no longer available.".into());
    }
    if !super::verified_track_job(&job_dir, project, subject, source) {
        return Err("Choose a finished subject track for this clip in this project.".into());
    }
    let files_dir = job_dir.join("files");
    not_link(&files_dir)?;
    let track_path = files_dir.join(TRACK_FILE);
    not_link(&track_path)?;
    let files_real = files_dir
        .canonicalize()
        .map_err(|_| "The subject track file is no longer available.")?;
    let track_real = track_path
        .canonicalize()
        .map_err(|_| "The subject track file is no longer available.")?;
    if track_real.parent() != Some(files_real.as_path()) || !track_real.is_file() {
        return Err("The subject track file is no longer available.".into());
    }
    plain_abs_path(&track_real)
}

pub(super) fn prepare_reframe(
    folder: &Path,
    project: &str,
    subject: &str,
    source: &Value,
    settings: &mut Value,
) -> StudioResult<()> {
    let obj = settings.as_object_mut().ok_or(UNREADABLE)?;
    let jobs_dir = folder
        .parent()
        .ok_or("The subject track is no longer available.")?;
    if let Some(id_val) = obj.remove("track_job_id") {
        let id = id_val
            .as_str()
            .ok_or("Choose a valid subject track.")?;
        let path = resolve_track(jobs_dir, id, project, subject, source)?;
        obj.insert("track".into(), json!(path));
    }
    if let Some(Value::Array(items)) = obj.get_mut("keep") {
        for item in items.iter_mut() {
            if let Some(kobj) = item.as_object_mut() {
                if let Some(id_val) = kobj.remove("track_job_id") {
                    let id = id_val
                        .as_str()
                        .ok_or("Choose a valid kept subject track.")?;
                    let path = resolve_track(jobs_dir, id, project, subject, source)?;
                    kobj.insert("track".into(), json!(path));
                }
            }
        }
    }
    Ok(())
}

fn sanitize_seen(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "percent": finite_num(&v["percent"]),
        "frames_fully_visible_percent": finite_num(&v["frames_fully_visible_percent"]),
        "worst_percent": finite_num(&v["worst_percent"]),
        "worst_time": finite_num(&v["worst_time"]),
        "frames": v["frames"].as_u64(),
    })
}

pub(super) fn reframe_result(raw: &Value, about: &About, files: &Path) -> StudioResult<Value> {
    let aspect = raw["aspect"].as_str().ok_or(UNREADABLE)?;
    if !["9:16", "1:1", "4:5", "16:9"].contains(&aspect) {
        return Err(UNREADABLE.into());
    }
    let mode = raw["mode"].as_str().ok_or(UNREADABLE)?;
    if !["fill", "fit"].contains(&mode) {
        return Err(UNREADABLE.into());
    }
    let width = raw["width"].as_u64().ok_or(UNREADABLE)?;
    let height = raw["height"].as_u64().ok_or(UNREADABLE)?;
    let fps = raw["fps"]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or(UNREADABLE)?;
    let frames = raw["frames"].as_u64().ok_or(UNREADABLE)?;

    let work = files
        .parent()
        .map(|p| p.join("work"))
        .unwrap_or_else(|| files.to_path_buf());
    let folders: [&Path; 2] = [&work, files];
    let aspect_x = aspect.replace(':', "x");
    let expected = format!("reframed-{aspect_x}.mp4");
    let mut out_files = Vec::new();
    if let Some(out_path) = raw["output"].as_str() {
        let base = Path::new(out_path)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(UNREADABLE)?;
        if base != expected {
            return Err(UNREADABLE.into());
        }
        let slug = safe_slug(&about.title, "video");
        let dest_name = format!("{slug}-reframed-{aspect_x}.mp4");
        out_files.push(stage_video(&work, files, base, &dest_name, aspect)?);
    }

    let followed = raw["followed"]
        .as_str()
        .filter(|s| ["subject", "movement and detail", "nothing"].contains(s))
        .unwrap_or("nothing");
    let shots: Vec<Value> = raw["shots"]
        .as_array()
        .into_iter()
        .flatten()
        .take(500)
        .filter(|s| s.is_object())
        .map(|s| {
            let f = s["followed"]
                .as_str()
                .filter(|x| ["subject", "movement and detail", "nothing"].contains(x))
                .unwrap_or("nothing");
            json!({
                "start": finite_num(&s["start"]),
                "end": finite_num(&s["end"]),
                "followed": f,
                "certainty": finite_num(&s["certainty"]),
                "limits_exceeded_for_keyframes": s["limits_exceeded_for_keyframes"] == true,
            })
        })
        .collect();
    let keep: Vec<Value> = raw["keep"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter(|k| k.is_object())
        .map(|k| {
            json!({
                "name": k["name"].as_str().map_or(Value::Null, |n| json!(run::plain(n, &folders))),
                "visible": sanitize_seen(&k["visible"]),
                "note": k["note"].as_str().map_or(Value::Null, |n| json!(run::plain(n, &folders))),
            })
        })
        .collect();
    let path: Vec<Value> = raw["path"]
        .as_array()
        .into_iter()
        .flatten()
        .take(4000)
        .filter(|p| p.is_object())
        .map(|p| {
            json!({
                "time": finite_num(&p["time"]),
                "x": finite_num(&p["x"]),
                "y": finite_num(&p["y"]),
                "zoom": finite_num(&p["zoom"]),
            })
        })
        .collect();
    let keyframes: Vec<Value> = raw["keyframes"]
        .as_array()
        .into_iter()
        .flatten()
        .take(200)
        .filter(|k| k.is_object())
        .map(|k| {
            json!({
                "time": finite_num(&k["time"]),
                "until": finite_num(&k["until"]),
                "x": finite_num(&k["x"]),
                "y": finite_num(&k["y"]),
                "zoom": finite_num(&k["zoom"]),
            })
        })
        .collect();
    let motion = if raw["motion"].is_object() {
        let m = &raw["motion"];
        json!({
            "max_speed": finite_num(&m["max_speed"]),
            "max_acceleration": finite_num(&m["max_acceleration"]),
            "speed_limit": finite_num(&m["speed_limit"]),
            "acceleration_limit": finite_num(&m["acceleration_limit"]),
            "still_percent": finite_num(&m["still_percent"]),
        })
    } else {
        Value::Null
    };
    let note = raw["note"]
        .as_str()
        .map(|s| json!(run::plain(s, &folders)))
        .unwrap_or(Value::Null);

    Ok(json!({
        "aspect": aspect,
        "mode": mode,
        "width": width,
        "height": height,
        "fps": fps,
        "frames": frames,
        "damaged": raw["damaged"] == true,
        "followed": followed,
        "subject_visible": sanitize_seen(&raw["subject_visible"]),
        "keep": keep,
        "clear_area_covered_percent": finite_num(&raw["clear_area_covered_percent"]),
        "shots": shots,
        "path": path,
        "keyframes": keyframes,
        "motion": motion,
        "advice": scrub_strings(raw.get("advice"), &folders, 64),
        "unsure": sanitize_unsure(raw.get("unsure"), &folders),
        "note": note,
        "review_required": raw["review_required"].as_bool().unwrap_or(true),
        "files": out_files,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_about() -> About {
        About {
            title: "Walk Shot.mp4".into(),
            video: true,
            audio: true,
            ..About::default()
        }
    }

    #[test]
    fn track_settings_validate_box_corrections_and_reject_paths() {
        assert!(track_settings(
            &json!({"box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}}),
            &About {
                title: "A.wav".into(),
                video: false,
                audio: true,
                ..About::default()
            },
        )
        .is_err());

        let ok = track_settings(
            &json!({
                "box": {"x": 0.1, "y": 0.2, "width": 0.25, "height": 0.35, "time": 1.5},
                "start": 0.0,
                "end": 5.0,
                "wait": 3.0,
                "corrections": [
                    {"time": 2.0, "x": 0.2, "y": 0.2, "width": 0.2, "height": 0.3},
                    {"time": 3.5, "hidden": true}
                ],
                "cuts": [2.5]
            }),
            &video_about(),
        )
        .unwrap();
        assert_eq!(ok["box"]["time"], 1.5);
        assert_eq!(ok["corrections"][1], json!({"time": 3.5, "hidden": true}));

        for bad in [
            json!({"file": "C:/a.mp4", "box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}}),
            json!({"previous": "C:/r.json", "box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}}),
            json!({"box": {"x": 0.9, "y": 0.1, "width": 0.2, "height": 0.2}}),
            json!({"box": {"x": 0.1, "y": 0.1, "width": 0.001, "height": 0.2}}),
            json!({"box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}, "wait": 9999.0}),
            json!({"box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}, "corrections": [{"time": 1.0, "hidden": true, "x": 0.1}]}),
            json!({"box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}, "corrections": [{"time": 1.0}]}),
            json!({"box": {"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}, "start": 2.0, "end": 2.05}),
        ] {
            assert!(track_settings(&bad, &video_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn reframe_settings_validate_bounds_uuids_keep_clear_and_reject_paths() {
        let id = Uuid::new_v4().to_string();
        let ok = reframe_settings(
            &json!({
                "aspect": "9:16",
                "mode": "fill",
                "track_job_id": id,
                "zoom": 1.2,
                "room": 0.1,
                "max_speed": 1.5,
                "max_acceleration": 3.0,
                "clear": {"top": 0.1, "bottom": 0.2},
                "background": "#101010",
                "long_side": 1080.0,
                "quality": 18.0,
                "render": false,
                "keep": [
                    {"name": "Guest", "track_job_id": id},
                    {"name": "Caption", "x": 0.2, "y": 0.7, "width": 0.6, "height": 0.2, "start": 1.0, "end": 3.0}
                ],
                "keyframes": [{"time": 1.0, "until": 2.0, "x": 0.4, "zoom": 1.5}]
            }),
            &video_about(),
        )
        .unwrap();
        assert_eq!(ok["threads"], 4);
        assert_eq!(ok["track_job_id"], id);
        assert_eq!(ok["render"], false);

        for bad in [
            json!({"file": "C:/a.mp4"}),
            json!({"track": "C:/track.json"}),
            json!({"previous": "C:/r.json"}),
            json!({"destination": "C:/out"}),
            json!({"aspect": "21:9"}),
            json!({"mode": "stretch"}),
            json!({"track_job_id": "../evil"}),
            json!({"clear": {"top": 0.5, "bottom": 0.4}}),
            json!({"background": "red;movie"}),
            json!({"zoom": 0.5}),
            json!({"room": 0.8}),
            json!({"long_side": 50.0}),
            json!({"keep": [{"track_job_id": id, "x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}]}),
            json!({"keep": [{"name": "Empty"}]}),
            json!({"keyframes": [{"time": 1.0}]}),
            json!({"keyframes": [{"time": 2.0, "until": 1.0, "x": 0.5}]}),
        ] {
            assert!(reframe_settings(&bad, &video_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn track_and_reframe_results_stage_idempotently_and_strip_paths() {
        let d = tempfile::tempdir().unwrap();
        let work = d.path().join("work");
        let files = d.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(work.join("track.json"), b"{\"frames\":[]}").unwrap();
        fs::write(work.join("reframed-9x16.mp4"), b"ftypmp4-reframed").unwrap();

        let raw_track = json!({
            "preset": "track",
            "source": r"C:\Users\Jo\Walk Shot.mp4",
            "source_mark": "abc",
            "track": work.join("track.json"),
            "box": {"x": 0.1, "y": 0.2, "width": 0.2, "height": 0.3, "time": 0.0},
            "corrections": [],
            "frames": 120,
            "duration": 4.0,
            "found": 118,
            "guessed": 2,
            "lost": 0,
            "last_seen": null,
            "damaged": false,
            "cuts": [2.0],
            "stretches": [{"start": 0.0, "end": 4.0, "frames": 120, "state": "found", "confidence": 0.92}],
            "review": [],
            "unsure": [{"start": 2.0, "end": 4.0, "followed": true, "reason": r"Saw twin in C:\Users\Jo\Walk Shot.mp4", "x": 0.4, "y": 0.2, "width": 0.2, "height": 0.3}],
            "keyframes": [{"time": 0.0, "x": 0.1, "y": 0.2, "width": 0.2, "height": 0.3, "by": "person"}],
            "note": r"Appearance only for C:\Users\Jo\Walk Shot.mp4",
            "review_required": true
        });
        let t1 = track_result(&raw_track, &video_about(), &files).unwrap();
        let ttext = t1.to_string();
        assert!(!ttext.contains("Jo") && !ttext.contains("source_mark") && !ttext.contains("track.json"));
        assert!(t1.get("files").is_none());
        assert!(files.join("track.json").is_file());
        // Idempotent recovery.
        let t2 = track_result(&raw_track, &video_about(), &files).unwrap();
        assert_eq!(t1, t2);

        let raw_ref = json!({
            "preset": "reframe",
            "source": r"C:\Users\Jo\Walk Shot.mp4",
            "source_mark": "abc",
            "damaged": false,
            "aspect": "9:16",
            "mode": "fill",
            "output": work.join("reframed-9x16.mp4"),
            "camera": work.join("camera.json"),
            "width": 1080,
            "height": 1920,
            "fps": 30.0,
            "frames": 120,
            "followed": "subject",
            "subject_visible": {"percent": 99.5, "frames_fully_visible_percent": 98.0, "worst_percent": 92.0, "worst_time": 1.2, "frames": 120},
            "keep": [{"name": "Guest", "visible": {"percent": 90.0, "frames_fully_visible_percent": 80.0, "worst_percent": 70.0, "worst_time": 2.0, "frames": 120}, "note": r"Check C:\Users\Jo\Walk Shot.mp4"}],
            "clear_area_covered_percent": 0.0,
            "shots": [{"start": 0.0, "end": 4.0, "followed": "subject"}],
            "path": [{"time": 0.0, "x": 0.25, "y": 0.5, "zoom": 1.0}],
            "keyframes": [],
            "motion": {"max_speed": 0.4, "max_acceleration": 1.1, "speed_limit": 1.5, "acceleration_limit": 3.0, "still_percent": 12.0},
            "advice": [r"Look at C:\Users\Jo\Walk Shot.mp4"],
            "unsure": [],
            "note": r"Watch C:\Users\Jo\Walk Shot.mp4",
            "review_required": true
        });
        let r1 = reframe_result(&raw_ref, &video_about(), &files).unwrap();
        let rtext = r1.to_string();
        assert!(!rtext.contains("Jo") && !rtext.contains("camera.json") && !rtext.contains("source_mark"));
        assert_eq!(r1["files"][0]["name"], "Walk-Shot-reframed-9x16.mp4");
        assert_eq!(r1["files"][0]["label"], "Reframed video (9:16)");
        // Idempotent recovery.
        let r2 = reframe_result(&raw_ref, &video_about(), &files).unwrap();
        assert_eq!(r1["files"], r2["files"]);

        // Reject unexpected output filename.
        let bad = json!({
            "aspect": "9:16", "mode": "fill", "width": 1080, "height": 1920, "fps": 30.0, "frames": 120,
            "output": work.join("evil.mp4")
        });
        assert!(reframe_result(&bad, &video_about(), &files).is_err());
    }
}
