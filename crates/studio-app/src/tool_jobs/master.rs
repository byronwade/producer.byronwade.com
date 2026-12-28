//! HDR and wide-color inspection, 10-bit professional mastering (with verifiable
//! manifest and frame-hash CSV), and watermarked/timecoded SDR review copies via
//! `media-master`. Never accepts `file`, `manifest`, or `audio.files` from the page;
//! strips all filesystem paths from results; stages outputs from `work/` to `files/`.
use super::{
    discard, fresh, is_link, run, speech,
    tools::{explain, About, Takes, UNREADABLE},
    Desk, Status,
};
use crate::{movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    path::{Component, Path},
    sync::{atomic::AtomicBool, Mutex},
};
use uuid::Uuid;

pub(crate) const INSPECT: &str = "master-inspect";
pub(crate) const BUILD: &str = "master-build";
pub(crate) const REVIEW: &str = "master-review";
pub(crate) const MANIFEST_FILE: &str = "manifest.json";
pub(crate) const FRAMES_CSV_FILE: &str = "frames.csv";
pub(crate) const REVIEW_FILE: &str = "review.mp4";
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 12,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 300.,
};

const MOVIE_FORMATS: &[&str] = &[
    "prores-422",
    "prores-hq",
    "prores-4444",
    "dnxhr-hqx",
    "dnxhr-444",
    "hevc",
    "av1",
];
const SOURCE_COLORS: &[&str] = &[
    "bt709",
    "display-p3",
    "bt2020-sdr",
    "bt2020-pq",
    "bt2020-hlg",
    "p3-d65-pq",
    "srgb",
    "bt601-525",
    "bt601-625",
];
const TARGET_COLORS: &[&str] = &[
    "keep",
    "bt709",
    "display-p3",
    "bt2020-sdr",
    "bt2020-pq",
    "bt2020-hlg",
    "p3-d65-pq",
];
const SOURCE_RANGES: &[&str] = &["video", "full"];
const DISPLAY_PRIMARIES: &[&str] = &["p3-d65", "bt2020", "bt709"];
const AUDIO_LAYOUTS: &[&str] = &["stereo", "5.1"];
const SOURCE_ORDERS: &[&str] = &["smpte", "film"];

pub(super) type RunSub = fn(&Path, &Path, &str, &Value) -> Result<Value, run::Stopped>;

pub(super) fn run_sub(
    root: &Path,
    folder: &Path,
    preset: &str,
    settings: &Value,
) -> Result<Value, run::Stopped> {
    let work = folder.join("work");
    let exe = speech::tool(root, "media-master").map_err(run::Stopped::Failed)?;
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

fn plain_abs(path: &Path) -> StudioResult<String> {
    let text = path.to_str().ok_or("This file path cannot be read.")?;
    Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

fn clean_opt(raw: &str, folders: &[&Path]) -> String {
    if raw.trim().is_empty() {
        String::new()
    } else {
        run::plain(raw.trim(), folders)
    }
}

fn not_link(path: &Path) -> StudioResult<()> {
    if is_link(path) {
        return Err(crate::linked_media::LINKED.into());
    }
    Ok(())
}

fn validate_uuid(id: &str, what: &str) -> StudioResult<()> {
    Uuid::parse_str(id).map_err(|_| format!("Choose a valid {what}."))?;
    Ok(())
}

fn opt_bounded(val: Option<f64>, lo: f64, hi: f64, what: &str) -> StudioResult<Option<f64>> {
    match val {
        None => Ok(None),
        Some(n) if n.is_finite() && (lo..=hi).contains(&n) => Ok(Some(n)),
        Some(_) => Err(format!("Choose a valid {what} between {lo} and {hi}.")),
    }
}

fn opt_enum<'a>(val: Option<&'a str>, allowed: &[&str], what: &str) -> StudioResult<Option<&'a str>> {
    match val.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if allowed.contains(&s) => Ok(Some(s)),
        Some(_) => Err(format!("Choose a supported {what}.")),
    }
}

fn validate_slug(raw: Option<&str>) -> StudioResult<String> {
    let s = raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("master");
    if s.len() > 64
        || s.starts_with('.')
        || s.ends_with('.')
        || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Use 1 to 64 letters, numbers, dashes, or underscores for the master name.".into());
    }
    let lower = s.to_ascii_lowercase();
    let is_port = (lower.starts_with("com") || lower.starts_with("lpt"))
        && lower.len() == 4
        && lower.as_bytes()[3].is_ascii_digit();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") || is_port {
        return Err("Windows reserves that name. Choose another master name.".into());
    }
    Ok(s.to_owned())
}

fn scrub_notes(val: Option<&Value>, folders: &[&Path]) -> Vec<String> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(Value::as_str)
        .map(|s| clean_opt(s, folders))
        .filter(|s| !s.is_empty())
        .collect()
}

fn stage_file(work: &Path, files: &Path, name: &str) -> StudioResult<(u64, String)> {
    not_link(work)?;
    not_link(files)?;
    let mut comps = Path::new(name).components();
    if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
        return Err(UNREADABLE.into());
    }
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
            fs::copy(&src, &dest).map_err(|_| "Studio could not save the output file safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    not_link(&dest)?;
    let files_real = files.canonicalize().map_err(|_| UNREADABLE)?;
    let dest_real = dest.canonicalize().map_err(|_| UNREADABLE)?;
    if dest_real.parent() != Some(files_real.as_path()) || !dest_real.is_file() {
        return Err(UNREADABLE.into());
    }
    let mut file = File::options()
        .read(true)
        .write(true)
        .open(&dest_real)
        .map_err(|_| "Studio could not save the output file safely.")?;
    file.sync_all()
        .map_err(|_| "Studio could not save the output file safely.")?;
    let mut hasher = Sha256::new();
    let bytes = io::copy(&mut file, &mut hasher).map_err(|_| UNREADABLE)?;
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    Ok((bytes, format!("{:x}", hasher.finalize())))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioPlanAsked {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    track: Option<u8>,
    #[serde(default)]
    layouts: Option<Vec<String>>,
    #[serde(default)]
    source_order: Option<String>,
    #[serde(default)]
    target_lufs: Option<f64>,
    #[serde(default)]
    true_peak: Option<f64>,
}

fn build_audio_value(audio: Option<&AudioPlanAsked>) -> StudioResult<Option<Value>> {
    let Some(a) = audio else {
        return Ok(None);
    };
    if a.enabled == Some(false) {
        return Ok(Some(json!(false)));
    }
    let mut out = Map::new();
    if let Some(t) = a.track {
        if t > 63 {
            return Err("Choose a valid audio track.".into());
        }
        out.insert("track".into(), json!(t));
    }
    if let Some(ref layouts) = a.layouts {
        if layouts.is_empty() || layouts.iter().any(|l| !AUDIO_LAYOUTS.contains(&l.as_str())) {
            return Err("Choose stereo or 5.1 audio layouts.".into());
        }
        out.insert("layouts".into(), json!(layouts));
    }
    if let Some(order) = opt_enum(a.source_order.as_deref(), SOURCE_ORDERS, "channel order")? {
        out.insert("source_order".into(), json!(order));
    }
    if let Some(lufs) = opt_bounded(a.target_lufs, -60.0, -5.0, "target loudness (LUFS)")? {
        out.insert("target_lufs".into(), json!(lufs));
    }
    if let Some(tp) = opt_bounded(a.true_peak, -9.0, 0.0, "true peak (dBTP)")? {
        out.insert("true_peak".into(), json!(tp));
    }
    Ok(if out.is_empty() {
        None
    } else {
        Some(Value::Object(out))
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MasterDisplayAsked {
    #[serde(default)]
    primaries: Option<String>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    min: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectAsked {
    #[serde(default)]
    source_color: Option<String>,
    #[serde(default)]
    source_range: Option<String>,
    #[serde(default)]
    sdr_white: Option<f64>,
    #[serde(default)]
    hlg_peak: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildAsked {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    frame_rate: Option<String>,
    #[serde(default)]
    start_timecode: Option<String>,
    #[serde(default)]
    source_color: Option<String>,
    #[serde(default)]
    source_range: Option<String>,
    #[serde(default)]
    sdr_white: Option<f64>,
    #[serde(default)]
    hlg_peak: Option<f64>,
    #[serde(default)]
    max_nits: Option<f64>,
    #[serde(default)]
    knee: Option<f64>,
    #[serde(default)]
    highlights: Option<String>,
    #[serde(default)]
    out_of_range_color: Option<String>,
    #[serde(default)]
    quality: Option<f64>,
    #[serde(default)]
    mastering_display: Option<MasterDisplayAsked>,
    #[serde(default)]
    audio: Option<AudioPlanAsked>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewAsked {
    #[serde(default)]
    watermark: Option<String>,
    #[serde(default)]
    timecode: Option<bool>,
    #[serde(default)]
    start_timecode: Option<String>,
    #[serde(default)]
    frame_rate: Option<String>,
    #[serde(default)]
    height: Option<f64>,
    #[serde(default)]
    quality: Option<f64>,
    #[serde(default)]
    opacity: Option<f64>,
    #[serde(default)]
    source_color: Option<String>,
    #[serde(default)]
    source_range: Option<String>,
    #[serde(default)]
    sdr_white: Option<f64>,
    #[serde(default)]
    hlg_peak: Option<f64>,
    #[serde(default)]
    highlights: Option<String>,
    #[serde(default)]
    out_of_range_color: Option<String>,
    #[serde(default)]
    audio: Option<AudioPlanAsked>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyAsked {
    job_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveSidecarAsked {
    job_id: String,
    kind: String,
}

fn format_size_factor(fmt: &str) -> f64 {
    match fmt {
        "prores-422" => 0.35,
        "prores-hq" => 0.5,
        "prores-4444" => 0.75,
        "dnxhr-hqx" => 0.5,
        "dnxhr-444" => 1.0,
        "hevc" => 0.1,
        "av1" => 0.08,
        _ => 0.5,
    }
}

pub(super) fn inspect_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video track to inspect.".into());
    }
    let a: InspectAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the color inspection settings and try again.")?;
    let mut out = Map::new();
    if let Some(c) = opt_enum(a.source_color.as_deref(), SOURCE_COLORS, "source color space")? {
        out.insert("source_color".into(), json!(c));
    }
    if let Some(r) = opt_enum(a.source_range.as_deref(), SOURCE_RANGES, "source range")? {
        out.insert("source_range".into(), json!(r));
    }
    if let Some(v) = opt_bounded(a.sdr_white, 80.0, 480.0, "SDR white (nits)")? {
        out.insert("sdr_white".into(), json!(v));
    }
    if let Some(v) = opt_bounded(a.hlg_peak, 400.0, 2000.0, "HLG peak (nits)")? {
        out.insert("hlg_peak".into(), json!(v));
    }
    Ok(Value::Object(out))
}

pub(super) fn inspect_need(_asked: &Value, _about: &About) -> u64 {
    0
}

pub(super) fn inspect_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    if raw["preset"].as_str() != Some("inspect") {
        return Err(UNREADABLE.into());
    }
    let work = files.with_file_name("work");
    let folders: [&Path; 2] = [&work, files];
    let source_error = raw["source_error"]
        .as_str()
        .map(|s| clean_opt(s, &folders))
        .filter(|s| !s.is_empty());
    Ok(json!({
        "width": raw["width"],
        "height": raw["height"],
        "pixels": raw["pixels"],
        "frame_rate": raw["frame_rate"],
        "uneven_frame_rate": raw["uneven_frame_rate"],
        "frames": raw["frames"],
        "color": raw["color"],
        "hdr": raw["hdr"] == true,
        "tags": raw["tags"],
        "tagged_light": raw["tagged_light"],
        "mastering_display": raw["mastering_display"],
        "light": raw["light"],
        "luminance": raw["luminance"],
        "histogram": raw["histogram"],
        "outside_bt709_percent": raw["outside_bt709_percent"],
        "outside_p3_percent": raw["outside_p3_percent"],
        "sound": raw["sound"],
        "notes": scrub_notes(raw.get("notes"), &folders),
        "source_error": source_error,
        "original_preserved": true,
    }))
}

pub(super) fn build_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video track to master.".into());
    }
    let a: BuildAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the master settings and try again.")?;
    let format = opt_enum(a.format.as_deref(), MOVIE_FORMATS, "master format")?.unwrap_or("prores-hq");
    let color = opt_enum(a.color.as_deref(), TARGET_COLORS, "target color space")?.unwrap_or("keep");
    let name = validate_slug(a.name.as_deref())?;
    let target_hdr = matches!(color, "bt2020-pq" | "bt2020-hlg" | "p3-d65-pq");
    let mut out = Map::new();
    out.insert("format".into(), json!(format));
    out.insert("color".into(), json!(color));
    out.insert("name".into(), json!(name));
    if let Some(fr) = a.frame_rate.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.insert("frame_rate".into(), json!(fr));
    }
    if let Some(tc) = a.start_timecode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.insert("start_timecode".into(), json!(tc));
    }
    if let Some(c) = opt_enum(a.source_color.as_deref(), SOURCE_COLORS, "source color space")? {
        out.insert("source_color".into(), json!(c));
    }
    if let Some(r) = opt_enum(a.source_range.as_deref(), SOURCE_RANGES, "source range")? {
        out.insert("source_range".into(), json!(r));
    }
    if let Some(v) = opt_bounded(a.sdr_white, 80.0, 480.0, "SDR white (nits)")? {
        out.insert("sdr_white".into(), json!(v));
    }
    if let Some(v) = opt_bounded(a.hlg_peak, 400.0, 2000.0, "HLG peak (nits)")? {
        out.insert("hlg_peak".into(), json!(v));
    }
    if let Some(v) = opt_bounded(a.max_nits, 100.0, 10000.0, "max nits")? {
        if color != "keep" && !target_hdr {
            return Err("max_nits only applies to HDR masters.".into());
        }
        out.insert("max_nits".into(), json!(v));
    }
    if let Some(v) = opt_bounded(a.knee, 0.1, 0.95, "highlight knee")? {
        out.insert("knee".into(), json!(v));
    }
    if let Some(h) = opt_enum(a.highlights.as_deref(), &["roll-off", "clip"], "highlight mode")? {
        out.insert("highlights".into(), json!(h));
    }
    if let Some(o) = opt_enum(a.out_of_range_color.as_deref(), &["soft", "clip"], "out-of-range mode")? {
        out.insert("out_of_range_color".into(), json!(o));
    }
    if let Some(q) = opt_bounded(a.quality, 0.0, 51.0, "quality")? {
        if !matches!(format, "hevc" | "av1") {
            return Err("Quality only applies to HEVC and AV1 masters.".into());
        }
        out.insert("quality".into(), json!(q));
    }
    if let Some(ref md) = a.mastering_display {
        if color != "keep" && !target_hdr {
            return Err("Mastering display only applies to HDR masters.".into());
        }
        let mut d = Map::new();
        if let Some(p) = opt_enum(md.primaries.as_deref(), DISPLAY_PRIMARIES, "display primaries")? {
            d.insert("primaries".into(), json!(p));
        }
        if let Some(mx) = opt_bounded(md.max, 100.0, 10000.0, "display max nits")? {
            d.insert("max".into(), json!(mx));
        }
        if let Some(mn) = opt_bounded(md.min, 0.0, 5.0, "display min nits")? {
            d.insert("min".into(), json!(mn));
        }
        if !d.is_empty() {
            out.insert("mastering_display".into(), Value::Object(d));
        }
    }
    if let Some(audio) = build_audio_value(a.audio.as_ref())? {
        out.insert("audio".into(), audio);
    }
    Ok(Value::Object(out))
}

pub(super) fn build_need(asked: &Value, about: &About) -> u64 {
    let fmt = asked["format"].as_str().unwrap_or("prores-hq");
    let w = (about.width.max(640)) as f64;
    let h = (about.height.max(360)) as f64;
    let fps = if about.fps > 0.0 { about.fps } else { 30.0 };
    let secs = about.seconds.max(10.0);
    ((w * h * fps * secs * format_size_factor(fmt)) as u64).max(128 * MB)
}

pub(super) fn build_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    if raw["preset"].as_str() != Some("master") {
        return Err(UNREADABLE.into());
    }
    let work = files.with_file_name("work");
    let folders: [&Path; 2] = [&work, files];
    let file_name = raw["output"]
        .as_str()
        .and_then(|s| Path::new(s).file_name())
        .and_then(|n| n.to_str())
        .filter(|n| n.ends_with(".mov") || n.ends_with(".mp4"))
        .ok_or(UNREADABLE)?
        .to_owned();
    let (bytes, sha256) = stage_file(&work, files, &file_name)?;
    stage_file(&work, files, MANIFEST_FILE)?;
    stage_file(&work, files, FRAMES_CSV_FILE)?;

    let mut checks = raw["checks"].clone();
    if let Some(err) = checks
        .get("source_error")
        .and_then(Value::as_str)
        .map(|s| clean_opt(s, &folders))
    {
        if err.is_empty() {
            checks["source_error"] = Value::Null;
        } else {
            checks["source_error"] = json!(err);
        }
    }
    let fmt = raw["picture"]["format"].as_str().unwrap_or("master");
    let color = raw["picture"]["color"].as_str().unwrap_or("bt709");
    Ok(json!({
        "files": [{
            "name": file_name,
            "label": format!("Master ({fmt} · {color})"),
            "bytes": bytes,
            "sha256": sha256,
            "format": fmt,
            "color": color,
            "frames": raw["picture"]["frames"],
            "duration": raw["picture"]["duration"],
        }],
        "picture": raw["picture"],
        "sound": raw["sound"],
        "conversion": raw["conversion"],
        "checks": checks,
        "notes": scrub_notes(raw.get("notes"), &folders),
        "manifest_staged": true,
        "frames_csv_staged": true,
        "original_preserved": true,
        "review_required": true,
    }))
}

pub(super) fn review_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video track for a review copy.".into());
    }
    let a: ReviewAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the review copy settings and try again.")?;
    let mut out = Map::new();
    if let Some(w) = a.watermark.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if w.chars().count() > 80 || w.chars().any(char::is_control) {
            return Err("Keep the watermark to one line of up to 80 characters.".into());
        }
        out.insert("watermark".into(), json!(w));
    }
    if let Some(tc) = a.timecode {
        out.insert("timecode".into(), json!(tc));
    }
    if let Some(tc) = a.start_timecode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.insert("start_timecode".into(), json!(tc));
    }
    if let Some(fr) = a.frame_rate.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.insert("frame_rate".into(), json!(fr));
    }
    if let Some(h) = opt_bounded(a.height, 144.0, 2160.0, "review height")? {
        out.insert("height".into(), json!(h));
    }
    if let Some(q) = opt_bounded(a.quality, 0.0, 40.0, "review quality")? {
        out.insert("quality".into(), json!(q));
    }
    if let Some(op) = opt_bounded(a.opacity, 0.05, 1.0, "watermark opacity")? {
        out.insert("opacity".into(), json!(op));
    }
    if let Some(c) = opt_enum(a.source_color.as_deref(), SOURCE_COLORS, "source color space")? {
        out.insert("source_color".into(), json!(c));
    }
    if let Some(r) = opt_enum(a.source_range.as_deref(), SOURCE_RANGES, "source range")? {
        out.insert("source_range".into(), json!(r));
    }
    if let Some(v) = opt_bounded(a.sdr_white, 80.0, 480.0, "SDR white (nits)")? {
        out.insert("sdr_white".into(), json!(v));
    }
    if let Some(v) = opt_bounded(a.hlg_peak, 400.0, 2000.0, "HLG peak (nits)")? {
        out.insert("hlg_peak".into(), json!(v));
    }
    if let Some(h) = opt_enum(a.highlights.as_deref(), &["roll-off", "clip"], "highlight mode")? {
        out.insert("highlights".into(), json!(h));
    }
    if let Some(o) = opt_enum(a.out_of_range_color.as_deref(), &["soft", "clip"], "out-of-range mode")? {
        out.insert("out_of_range_color".into(), json!(o));
    }
    if let Some(audio) = build_audio_value(a.audio.as_ref())? {
        out.insert("audio".into(), audio);
    }
    Ok(Value::Object(out))
}

pub(super) fn review_need(_asked: &Value, _about: &About) -> u64 {
    64 * MB
}

pub(super) fn review_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    if raw["preset"].as_str() != Some("review") {
        return Err(UNREADABLE.into());
    }
    let work = files.with_file_name("work");
    let folders: [&Path; 2] = [&work, files];
    let (bytes, sha256) = stage_file(&work, files, REVIEW_FILE)?;
    let source_error = raw["source_error"]
        .as_str()
        .map(|s| clean_opt(s, &folders))
        .filter(|s| !s.is_empty());
    Ok(json!({
        "files": [{
            "name": REVIEW_FILE,
            "label": "Review copy (MP4)",
            "bytes": bytes,
            "sha256": sha256,
            "width": raw["width"],
            "height": raw["height"],
            "frames": raw["frames"],
        }],
        "width": raw["width"],
        "height": raw["height"],
        "frames": raw["frames"],
        "frame_rate": raw["frame_rate"],
        "start_timecode": raw["start_timecode"],
        "last_timecode": raw["last_timecode"],
        "timecode_shown": raw["timecode_shown"] == true,
        "watermark": raw["watermark"],
        "color": raw["color"],
        "source_color": raw["source_color"],
        "highlights": raw["highlights"],
        "sound": raw["sound"],
        "notes": scrub_notes(raw.get("notes"), &folders),
        "source_error": source_error,
        "original_preserved": true,
        "review_required": true,
    }))
}

fn resolve_build_sidecar(
    desk: &Desk,
    root: &Path,
    project: &str,
    job_id: &str,
    filename: &str,
) -> StudioResult<std::path::PathBuf> {
    validate_uuid(job_id, "master job")?;
    let shelf = desk.shelf(root)?;
    let job = shelf
        .jobs
        .iter()
        .find(|j| j.record.id == job_id && j.record.project == project)
        .ok_or("Choose a finished master job from this project.")?;
    if job.record.tool != BUILD || job.record.status != Status::Done {
        return Err("Wait for the master build to finish first.".into());
    }
    not_link(&job.folder)?;
    let files_dir = job.folder.join("files");
    not_link(&files_dir)?;
    let path = files_dir.join(filename);
    not_link(&path)?;
    let files_real = files_dir
        .canonicalize()
        .map_err(|_| "The master sidecar is no longer available.")?;
    let path_real = path
        .canonicalize()
        .map_err(|_| "The master sidecar is no longer available.")?;
    if path_real.parent() != Some(files_real.as_path()) || !path_real.is_file() {
        return Err("The master sidecar is no longer available.".into());
    }
    Ok(path_real)
}

impl Desk {
    pub(super) fn master_verify(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: VerifyAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Choose a master job to verify.")?;
        let manifest_path = resolve_build_sidecar(self, root, project, &a.job_id, MANIFEST_FILE)?;
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let work = tmp_folder.join("work");
        let out = (|| -> StudioResult<Value> {
            let folders: [&Path; 2] = [&work, &manifest_path];
            let raw = go(
                root,
                &tmp_folder,
                "verify",
                &json!({"manifest": plain_abs(&manifest_path)?}),
            )
            .map_err(|why| match why {
                run::Stopped::Failed(msg) => {
                    let cleaned = clean_opt(&msg, &folders);
                    explain(Takes::Clip, &cleaned).text
                }
                _ => "Manifest check cancelled.".into(),
            })?;
            Ok(json!({
                "ok": raw["ok"] == true,
                "files": raw["files"],
                "bytes": raw["bytes"],
                "missing": raw["missing"],
                "changed": raw["changed"],
                "extra": raw["extra"],
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        out
    }

    pub(super) fn master_save_sidecar(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        owner: usize,
    ) -> StudioResult<Value> {
        Uuid::parse_str(project).map_err(|_| "Open a valid project first.")?;
        let a: SaveSidecarAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Choose a master sidecar to save.")?;
        let filename = match a.kind.as_str() {
            "manifest" => MANIFEST_FILE,
            "frames" => FRAMES_CSV_FILE,
            _ => return Err("Choose manifest or frames CSV.".into()),
        };
        let path = resolve_build_sidecar(self, root, project, &a.job_id, filename)?;
        let mut f = File::open(&path).map_err(|_| "Could not read the master sidecar.")?;
        let mut hasher = Sha256::new();
        io::copy(&mut f, &mut hasher).map_err(|_| "Could not read the master sidecar.")?;
        let sha256 = format!("{:x}", hasher.finalize());
        handoff::save_copy(owner, &path, Some(&sha256))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_about() -> About {
        About {
            title: "Clip".into(),
            video: true,
            audio: true,
            width: 640,
            height: 360,
            fps: 24.0,
            seconds: 4.0,
            ..About::default()
        }
    }

    #[test]
    fn settings_validate_formats_colors_and_reject_audio_files_and_paths() {
        let ok_insp = inspect_settings(&json!({"sdr_white": 203.0}), &video_about()).unwrap();
        assert_eq!(ok_insp["sdr_white"], 203.0);
        assert!(inspect_settings(&json!({"file": "C:/a.mp4"}), &video_about()).is_err());
        assert!(inspect_settings(&json!({}), &About { video: false, audio: true, ..About::default() }).is_err());

        let ok_build = build_settings(
            &json!({"format": "prores-422", "color": "keep", "name": "reel_01", "audio": {"layouts": ["stereo"], "target_lufs": -16.0}}),
            &video_about(),
        )
        .unwrap();
        assert_eq!(ok_build["format"], "prores-422");
        assert_eq!(ok_build["name"], "reel_01");
        assert_eq!(ok_build["audio"]["target_lufs"], -16.0);

        for bad in [
            json!({"file": "C:/x.mp4"}),
            json!({"format": "imf"}),
            json!({"format": "prores-422", "quality": 14}),
            json!({"name": "CON"}),
            json!({"name": "../bad"}),
            json!({"color": "bt709", "max_nits": 1000}),
            json!({"audio": {"files": ["C:/secret.wav"]}}),
            json!({"audio": {"layouts": ["atmos"]}}),
        ] {
            assert!(build_settings(&bad, &video_about()).is_err(), "{bad}");
        }

        let ok_rev = review_settings(&json!({"watermark": "DRAFT", "timecode": true, "height": 360, "opacity": 0.4}), &video_about()).unwrap();
        assert_eq!(ok_rev["watermark"], "DRAFT");
        assert!(review_settings(&json!({"watermark": "x".repeat(81)}), &video_about()).is_err());
        assert!(review_settings(&json!({"file": "C:/x.mp4"}), &video_about()).is_err());
    }

    #[test]
    fn results_stage_master_manifest_review_idempotently_and_strip_paths() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let files = dir.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(work.join("reel.mov"), b"FAKE-MOV-DATA").unwrap();
        fs::write(work.join(MANIFEST_FILE), b"{\"manifest\":1,\"files\":[]}").unwrap();
        fs::write(work.join(FRAMES_CSV_FILE), b"frame,timecode,sha256\n").unwrap();
        fs::write(work.join(REVIEW_FILE), b"FAKE-MP4-DATA").unwrap();

        let raw_build = json!({
            "preset": "master",
            "output": work.join("reel.mov"),
            "manifest": work.join(MANIFEST_FILE),
            "frames_list": work.join(FRAMES_CSV_FILE),
            "picture": {"format": "prores-422", "color": "bt709", "frames": 48, "duration": 2.0},
            "sound": [],
            "conversion": {"changed": false},
            "checks": {"frames": 48, "source_error": null},
            "notes": [format!("Note in {}", work.display())],
        });
        let b1 = build_result(&raw_build, &video_about(), &files).unwrap();
        let b_str = b1.to_string();
        assert!(!b_str.contains(&work.display().to_string()));
        assert_eq!(b1["files"][0]["name"], "reel.mov");
        assert!(files.join("reel.mov").is_file());
        assert!(files.join(MANIFEST_FILE).is_file());
        assert!(files.join(FRAMES_CSV_FILE).is_file());
        // Idempotent recovery.
        let b2 = build_result(&raw_build, &video_about(), &files).unwrap();
        assert_eq!(b1["files"], b2["files"]);

        let raw_rev = json!({
            "preset": "review",
            "output": work.join(REVIEW_FILE),
            "width": 640, "height": 360, "frames": 48,
            "timecode_shown": true, "watermark": "DRAFT",
            "notes": [], "source_error": null,
        });
        let r1 = review_result(&raw_rev, &video_about(), &files).unwrap();
        assert!(!r1.to_string().contains(&work.display().to_string()));
        assert_eq!(r1["files"][0]["name"], REVIEW_FILE);
        assert!(files.join(REVIEW_FILE).is_file());
    }
}
