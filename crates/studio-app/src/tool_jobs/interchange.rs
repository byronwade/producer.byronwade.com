//! Verified editorial timeline interchange (OTIO, EDL, FCP7 XML, FCPXML) via `media-interchange`.
//! Enforces strict grant isolation, zero raw-path leaks, no local file existence oracle outside
//! explicitly approved search folders, optional roundtrip read-back verification, and project-scoped
//! staged outputs for Save dialogs.
use super::{
    run, speech,
    tools::{explain, Takes, UNREADABLE},
    Desk,
};
use crate::{artifact_dir, movie::handoff, programs, security, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
    time::SystemTime,
};
use uuid::Uuid;

const PRESET: &str = "interchange";
const STAGE_DIR: &str = "interchange-stage";
const STAGE_TOKEN_PREFIX: &str = "producer.interchange.stage/1\n";
const MAX_STAGED: usize = 8;
const MAX_MOVIE_TRACKS: usize = 128;
const MAX_MOVIE_CLIPS: usize = 20_000;
const MAX_MOVIE_ASSETS: usize = 4_096;
const MAX_REPORT_ITEMS: usize = 1_000;
const MAX_LIMIT_SECS: f64 = 86_400.0;
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 8,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 120.,
};
const NO_AAF: &str = "AAF is not supported. Nothing was read or written. In the other app, export Final Cut Pro XML, FCPXML, OTIO or EDL instead";
const STUDIO_RATES: &[(u32, u32, &str)] = &[
    (24000, 1001, "24000/1001"),
    (24, 1, "24"),
    (25, 1, "25"),
    (30000, 1001, "30000/1001"),
    (30, 1, "30"),
    (48, 1, "48"),
    (50, 1, "50"),
    (60000, 1001, "60000/1001"),
    (60, 1, "60"),
    (100, 1, "100"),
    (120, 1, "120"),
];
const ALLOWED_STAGE_EXTS: &[&str] = &["otio", "edl", "xml", "fcpxml"];

pub(super) type RunSub = fn(&Path, &Path, &str, &Value) -> Result<Value, run::Stopped>;

pub(super) fn run_sub(
    root: &Path,
    folder: &Path,
    preset: &str,
    settings: &Value,
) -> Result<Value, run::Stopped> {
    let work = folder.join("work");
    let exe = speech::tool(root, "media-interchange").map_err(run::Stopped::Failed)?;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Otio,
    Edl,
    Fcp7,
    Fcpxml,
}

impl Format {
    pub(super) fn parse(raw: &str) -> StudioResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "otio" => Ok(Self::Otio),
            "edl" => Ok(Self::Edl),
            "fcp7" | "xml" => Ok(Self::Fcp7),
            "fcpxml" => Ok(Self::Fcpxml),
            "aaf" => Err(NO_AAF.into()),
            _ => Err("Choose otio, edl, fcp7 or fcpxml.".into()),
        }
    }
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Otio => "otio",
            Self::Edl => "edl",
            Self::Fcp7 => "fcp7",
            Self::Fcpxml => "fcpxml",
        }
    }
    pub(super) fn ext(self) -> &'static str {
        match self {
            Self::Fcp7 => "xml",
            other => other.name(),
        }
    }
}

fn plain_abs(path: &Path) -> StudioResult<String> {
    let text = path.to_str().ok_or("This file path cannot be read.")?;
    Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

fn not_link(path: &Path) -> StudioResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    Ok(())
}

fn safe_file_stem(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(80)
        .collect();
    let clean = clean.trim_matches([' ', '.']);
    let upper = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT"));
    if clean.is_empty() {
        "timeline".into()
    } else if reserved {
        format!("_{clean}")
    } else {
        clean.into()
    }
}

fn bare_name(path: &str) -> String {
    let leaf = path.rsplit(['/', '\\']).next().unwrap_or(path);
    leaf.chars()
        .filter(|c| !c.is_control())
        .take(180)
        .collect()
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn sha256_file(path: &Path) -> StudioResult<(u64, String)> {
    let mut f = File::open(path).map_err(|_| UNREADABLE)?;
    let mut h = Sha256::new();
    let len = io::copy(&mut f, &mut h).map_err(|_| UNREADABLE)?;
    Ok((len, format!("{:x}", h.finalize())))
}

fn short_id(seed: &str) -> String {
    sha256_bytes(seed.as_bytes())[..16].to_owned()
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn parse_studio_rate(rate_str: &str) -> StudioResult<(u32, u32)> {
    STUDIO_RATES
        .iter()
        .find(|(_, _, label)| *label == rate_str)
        .map(|(n, d, _)| (*n, *d))
        .ok_or_else(|| "Choose a supported Studio frame rate.".into())
}

fn nearest_studio_rate(fps: f64) -> (&'static str, u32, u32, bool) {
    let target = if fps.is_finite() && fps > 0.5 && fps < 500.0 {
        fps
    } else {
        30.0
    };
    let mut best = STUDIO_RATES[4];
    let mut best_diff = f64::INFINITY;
    for entry in STUDIO_RATES {
        let f = entry.0 as f64 / entry.1 as f64;
        let diff = (f - target).abs();
        if diff < best_diff {
            best_diff = diff;
            best = *entry;
        }
    }
    (best.2, best.0, best.1, best_diff > 0.01)
}

pub(super) fn can_drop_rate(num: u32, den: u32) -> bool {
    den == 1001 && (num.div_ceil(den) as i64) % 30 == 0
}

fn day_frames(num: u32, den: u32, drop: bool) -> i64 {
    let n = num.div_ceil(den) as i64;
    86400 * n - if drop && can_drop_rate(num, den) {
        1296 * n / 15
    } else {
        0
    }
}

pub(super) fn format_smpte_tc(frame: i64, num: u32, den: u32, drop: bool) -> String {
    let n = num.div_ceil(den) as i64;
    let drop = drop && can_drop_rate(num, den);
    let mut f = frame.rem_euclid(day_frames(num, den, drop));
    if drop {
        let skip = n / 15;
        let (ten, minute) = (600 * n - 9 * skip, 60 * n - skip);
        let (tens, rest) = (f / ten, f % ten);
        f += tens * 9 * skip
            + if rest < 60 * n {
                0
            } else {
                ((rest - 60 * n) / minute + 1) * skip
            };
    }
    let mark = if drop { ';' } else { ':' };
    let (s, fr) = (f / n, f % n);
    format!("{:02}:{:02}:{:02}{mark}{fr:02}", s / 3600, s / 60 % 60, s % 60)
}

pub(super) fn parse_smpte_tc(text: &str, num: u32, den: u32, drop: bool) -> StudioResult<i64> {
    let bad = || "Enter a valid start timecode such as 01:00:00:00.".to_owned();
    let mut parts = [0i64; 4];
    let mut count = 0usize;
    for p in text.trim().split([':', ';', '.', ',']) {
        if count == 4 || p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        parts[count] = p.parse().map_err(|_| bad())?;
        count += 1;
    }
    let n = num.div_ceil(den) as i64;
    let [h, m, s, f] = parts;
    if count != 4 || h > 23 || m > 59 || s > 59 || f >= n {
        return Err(bad());
    }
    let total = ((h * 60 + m) * 60 + s) * n + f;
    if !(drop && can_drop_rate(num, den)) {
        return Ok(total);
    }
    let skip = n / 15;
    if m % 10 != 0 && s == 0 && f < skip {
        return Err(format!("{text} does not exist in drop-frame timecode."));
    }
    let minutes = h * 60 + m;
    Ok(total - skip * (minutes - minutes / 10))
}

fn is_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 2 && b[0].is_ascii_alphabetic() && matches!(b[1], b':' | b'|') && matches!(b[2], b'/' | b'\\')
}

/// ASCII percent-encoded `file://` URI matching `media-interchange/src/paths.rs::to_url(path, "")`.
pub(super) fn path_to_file_url(path: &str) -> String {
    let slashes = path.replace('\\', "/");
    let full = if is_drive_path(path) {
        format!("/{slashes}")
    } else if path.starts_with('/') {
        slashes
    } else {
        return path.to_owned();
    };
    let mut out = String::from("file://");
    for b in full.bytes() {
        let plain = b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b);
        if plain {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

fn rt(value: f64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA": "RationalTime.1", "value": value, "rate": rate})
}

fn tr(start_val: f64, dur_val: f64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": rt(start_val, rate), "duration": rt(dur_val, rate)})
}

fn report_entry(step: &str, action: &str, what: impl Into<String>, clip: &str, timecode: &str) -> Value {
    json!({
        "step": step,
        "action": action,
        "what": what.into(),
        "clip": clip,
        "timecode": timecode,
        "count": 1,
        "also": [],
    })
}

fn counts_of(entries: &[Value]) -> Value {
    let sum = |action: &str| -> u64 {
        entries
            .iter()
            .filter(|e| e["action"].as_str() == Some(action))
            .map(|e| e["count"].as_u64().unwrap_or(1))
            .sum()
    };
    json!({
        "kept": sum("kept"),
        "simplified": sum("simplified"),
        "dropped": sum("dropped"),
        "note": sum("note"),
    })
}

fn is_non_default_color(c: &Value) -> bool {
    let Some(obj) = c["color"].as_object() else {
        return false;
    };
    obj.iter().any(|(k, v)| match k.as_str() {
        "look" => v.as_str().is_some_and(|s| !s.is_empty() && s != "none"),
        "exposure" | "contrast" | "saturation" | "temperature" | "tint" => {
            v.as_f64().is_some_and(|n| n.abs() > 1e-4)
        }
        _ => false,
    })
}

fn is_non_default_geometry(c: &Value, movie_w: f64, movie_h: f64) -> bool {
    if let Some(fit) = c["fit"].as_str() {
        if fit != "contain" {
            return true;
        }
    }
    if let Some(crop) = c["crop"].as_object() {
        if crop.values().any(|v| v.as_f64().is_some_and(|n| n.abs() > 0.5)) {
            return true;
        }
    }
    let x = c["x"].as_f64().unwrap_or(0.0);
    let y = c["y"].as_f64().unwrap_or(0.0);
    let w = c["w"].as_f64().unwrap_or(movie_w);
    let h = c["h"].as_f64().unwrap_or(movie_h);
    x.abs() > 0.5 || y.abs() > 0.5 || (w - movie_w).abs() > 0.5 || (h - movie_h).abs() > 0.5
}

#[derive(Clone)]
struct PlacedClip {
    id: String,
    name: String,
    asset_id: Option<String>,
    at: i64,
    n: i64,
    src_sec: f64,
    speed: f64, // negative = reverse, 0 = freeze
    enabled: bool,
    fade_in: i64,
    fade_out: i64,
    slide_in: i64,
    link: Option<u32>,
    channel: Option<u32>,
}

fn build_lane_items(
    mut clips: Vec<PlacedClip>,
    fps: f64,
    rate_num: u32,
    rate_den: u32,
    drop: bool,
    start_frame: i64,
    track_name: &str,
    is_audio: bool,
    assets: &HashMap<String, Value>,
    media_urls: &HashMap<String, (String, String)>,
    report: &mut Vec<Value>,
) -> Vec<Vec<Value>> {
    clips.sort_by_key(|c| (c.at, c.n));
    let mut lanes: Vec<(i64, Vec<PlacedClip>)> = Vec::new();

    for c in clips {
        // Place onto first lane that either ends at/before `c.at`, or overlaps cleanly via transition.
        let slot = lanes.iter().position(|(end, list)| {
            if *end <= c.at {
                return true;
            }
            let overlap = *end - c.at;
            if overlap <= 0 {
                return true;
            }
            if let Some(prev) = list.last() {
                let is_trans = !is_audio && (c.fade_in >= overlap || c.slide_in >= overlap);
                let fits = prev.n > overlap && c.n > overlap && prev.at + prev.n == *end;
                return is_trans && fits;
            }
            false
        });
        match slot {
            Some(i) => {
                lanes[i].0 = lanes[i].0.max(c.at + c.n);
                lanes[i].1.push(c);
            }
            None => {
                if !lanes.is_empty() {
                    let tc = format_smpte_tc(start_frame + c.at, rate_num, rate_den, drop);
                    report.push(report_entry(
                        "studio",
                        "note",
                        format!("Overlapping clip on \"{track_name}\" moved to an extra track to keep exact timing."),
                        &c.name,
                        &tc,
                    ));
                }
                lanes.push((c.at + c.n, vec![c]));
            }
        }
    }

    lanes
        .into_iter()
        .map(|(_, list)| {
            let mut items: Vec<Value> = Vec::new();
            let mut cursor: i64 = 0;
            let mut pending_trim_front: i64 = 0;
            let mut idx = 0;
            while idx < list.len() {
                let mut cur = list[idx].clone();
                if pending_trim_front > 0 {
                    let trim = pending_trim_front.min(cur.n - 1);
                    if cur.speed > 0.0 {
                        cur.src_sec += (trim as f64 / fps) * cur.speed;
                    }
                    cur.at += trim;
                    cur.n -= trim;
                    pending_trim_front = 0;
                }

                // Check overlap transition with next clip.
                let mut back_trans: Option<Value> = None;
                if let Some(next) = list.get(idx + 1) {
                    let overlap = (cur.at + cur.n) - next.at;
                    if overlap > 0 && cur.n > overlap && next.n > overlap {
                        let before = overlap / 2;
                        let after = overlap - before;
                        cur.n -= after;
                        pending_trim_front = before;
                        let is_slide = next.slide_in >= overlap && next.fade_in < overlap;
                        back_trans = Some(json!({
                            "OTIO_SCHEMA": "Transition.1",
                            "name": if is_slide { "Slide" } else { "Cross Dissolve" },
                            "transition_type": if is_slide { "Custom_Transition" } else { "SMPTE_Dissolve" },
                            "in_offset": rt(before as f64, fps),
                            "out_offset": rt(after as f64, fps),
                            "metadata": {},
                        }));
                    }
                }

                if cur.at > cursor {
                    items.push(json!({
                        "OTIO_SCHEMA": "Gap.1",
                        "name": "",
                        "effects": [],
                        "markers": [],
                        "metadata": {},
                        "source_range": tr(0.0, (cur.at - cursor) as f64, fps),
                    }));
                }

                // Non-overlapping standalone head fade-in.
                let had_prev_trans = items
                    .last()
                    .and_then(|v| v["OTIO_SCHEMA"].as_str())
                    .is_some_and(|s| s.starts_with("Transition"));
                if !had_prev_trans && cur.fade_in > 0 && !is_audio {
                    let f = cur.fade_in.min(cur.n);
                    items.push(json!({
                        "OTIO_SCHEMA": "Transition.1",
                        "name": "Fade",
                        "transition_type": "SMPTE_Dissolve",
                        "in_offset": rt(0.0, fps),
                        "out_offset": rt(f as f64, fps),
                        "metadata": {},
                    }));
                }

                let media_ref = if let Some(aid) = cur.asset_id.as_deref() {
                    if let Some((url, label_name)) = media_urls.get(aid) {
                        let asset = assets.get(aid);
                        let dur_sec = asset
                            .and_then(|a| a["duration"].as_f64())
                            .filter(|d| d.is_finite() && *d > 0.0)
                            .unwrap_or((cur.n as f64 / fps) + cur.src_sec);
                        let has_audio = asset
                            .and_then(|a| a["audio"].as_array())
                            .is_some_and(|a| !a.is_empty());
                        let is_audio_only = asset.and_then(|a| a["kind"].as_str()) == Some("audio");
                        let channels = asset
                            .and_then(|a| a["audio"].as_array())
                            .and_then(|a| a.first())
                            .and_then(|t| t["channels"].as_u64());
                        let mut prod = Map::new();
                        prod.insert("video".into(), json!(!is_audio_only));
                        prod.insert("audio".into(), json!(has_audio || is_audio_only));
                        if let Some(ch) = channels {
                            prod.insert("channels".into(), json!(ch));
                        }
                        if let (Some(w), Some(h)) = (
                            asset.and_then(|a| a["width"].as_u64()),
                            asset.and_then(|a| a["height"].as_u64()),
                        ) {
                            if w >= 2 && h >= 2 {
                                prod.insert("size".into(), json!([w, h]));
                            }
                        }
                        json!({
                            "OTIO_SCHEMA": "ExternalReference.1",
                            "name": label_name,
                            "target_url": url,
                            "available_range": tr(0.0, dur_sec * fps, fps),
                            "metadata": {"producer": Value::Object(prod)},
                        })
                    } else {
                        let label_name = assets
                            .get(aid)
                            .and_then(|a| a["name"].as_str())
                            .map(bare_name)
                            .unwrap_or_else(|| cur.name.clone());
                        json!({
                            "OTIO_SCHEMA": "MissingReference.1",
                            "name": label_name,
                            "available_range": null,
                            "metadata": {},
                        })
                    }
                } else {
                    json!({
                        "OTIO_SCHEMA": "MissingReference.1",
                        "name": cur.name,
                        "available_range": null,
                        "metadata": {},
                    })
                };

                let effects = if cur.speed == 0.0 {
                    json!([{
                        "OTIO_SCHEMA": "FreezeFrame.1",
                        "name": "",
                        "effect_name": "FreezeFrame",
                        "time_scalar": 0.0,
                        "metadata": {},
                    }])
                } else if (cur.speed - 1.0).abs() > 1e-6 {
                    json!([{
                        "OTIO_SCHEMA": "LinearTimeWarp.1",
                        "name": "",
                        "effect_name": "LinearTimeWarp",
                        "time_scalar": cur.speed,
                        "metadata": {},
                    }])
                } else {
                    json!([])
                };

                let mut meta_prod = Map::new();
                if let Some(lk) = cur.link {
                    meta_prod.insert("link".into(), json!(lk));
                }
                if let Some(ch) = cur.channel {
                    meta_prod.insert("channel".into(), json!(ch));
                }
                let clip_meta = if meta_prod.is_empty() {
                    json!({})
                } else {
                    json!({"producer": Value::Object(meta_prod)})
                };

                items.push(json!({
                    "OTIO_SCHEMA": "Clip.2",
                    "name": cur.name,
                    "enabled": cur.enabled,
                    "effects": effects,
                    "source_range": tr(cur.src_sec * fps, cur.n as f64, fps),
                    "media_references": {"DEFAULT_MEDIA": media_ref},
                    "active_media_reference_key": "DEFAULT_MEDIA",
                    "markers": [],
                    "metadata": clip_meta,
                }));
                cursor = cur.at + cur.n;

                if let Some(tr_val) = back_trans {
                    items.push(tr_val);
                } else if cur.fade_out > 0 && !is_audio {
                    let f = cur.fade_out.min(cur.n);
                    items.push(json!({
                        "OTIO_SCHEMA": "Transition.1",
                        "name": "Fade",
                        "transition_type": "SMPTE_Dissolve",
                        "in_offset": rt(f as f64, fps),
                        "out_offset": rt(0.0, fps),
                        "metadata": {},
                    }));
                }

                let _ = cur.id;
                idx += 1;
            }
            items
        })
        .collect()
}

pub(super) fn movie_to_otio(
    movie: &Value,
    drop_frame: Option<bool>,
    start_tc: Option<&str>,
) -> StudioResult<(Value, Vec<Value>, String, (u32, u32), bool)> {
    if movie["format"].as_str() != Some("producer.movie/1") {
        return Err("Open a supported Studio movie first.".into());
    }
    let width = movie["width"].as_u64().unwrap_or(1920) as u32;
    let height = movie["height"].as_u64().unwrap_or(1080) as u32;
    if !(16..=8192).contains(&width)
        || !(16..=8192).contains(&height)
        || width % 2 != 0
        || height % 2 != 0
    {
        return Err("Use even movie dimensions between 16 and 8192.".into());
    }
    let rate_str = movie["rate"].as_str().unwrap_or("30");
    let (rate_num, rate_den) = parse_studio_rate(rate_str)?;
    let fps = rate_num as f64 / rate_den as f64;
    let drop = drop_frame.unwrap_or(false) && can_drop_rate(rate_num, rate_den);
    let start_frame = match start_tc.map(str::trim).filter(|s| !s.is_empty()) {
        Some(tc) => parse_smpte_tc(tc, rate_num, rate_den, drop)?,
        None => 0,
    };
    let start_label = format_smpte_tc(start_frame, rate_num, rate_den, drop);
    let title = movie["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled movie")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect::<String>();

    let raw_tracks = movie["tracks"]
        .as_array()
        .filter(|t| !t.is_empty() && t.len() <= MAX_MOVIE_TRACKS)
        .ok_or("A movie must have 1 to 128 tracks.")?;
    let raw_assets = movie["assets"]
        .as_array()
        .filter(|a| a.len() <= MAX_MOVIE_ASSETS)
        .ok_or("Too many media files in this movie.")?;
    let raw_clips = movie["clips"]
        .as_array()
        .filter(|c| c.len() <= MAX_MOVIE_CLIPS)
        .ok_or("Too many clips in this movie.")?;

    let mut report: Vec<Value> = Vec::new();
    let mut assets: HashMap<String, Value> = HashMap::new();
    let mut media_urls: HashMap<String, (String, String)> = HashMap::new();

    for a in raw_assets {
        let Some(id) = a["id"].as_str() else { continue };
        assets.insert(id.to_owned(), a.clone());
        let offline = a["offline"] == true;
        if !offline {
            // ONLY resolve media via verified DPAPI grant; never trust `asset["path"]`.
            match handoff::linked(a) {
                Ok(src) => {
                    if let Ok(plain) = plain_abs(src.path()) {
                        let label = src
                            .path()
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(bare_name)
                            .unwrap_or_else(|| bare_name(a["name"].as_str().unwrap_or("Media")));
                        media_urls.insert(id.to_owned(), (path_to_file_url(&plain), label));
                    }
                }
                Err(_) => {
                    let label = bare_name(a["name"].as_str().unwrap_or("Media"));
                    report.push(report_entry(
                        "studio",
                        "note",
                        "Media could not be verified locally, so it was written as an offline reference.",
                        &label,
                        "",
                    ));
                }
            }
        } else {
            let label = bare_name(a["name"].as_str().unwrap_or("Offline media"));
            report.push(report_entry(
                "studio",
                "note",
                "Offline media was written without a file path. Relink it in the other editor.",
                &label,
                "",
            ));
        }
    }

    if movie["duck"] == true {
        report.push(report_entry(
            "studio",
            "dropped",
            "Automatic music ducking has no timeline interchange equivalent.",
            "",
            "",
        ));
    }
    if movie["angles"].is_object() {
        report.push(report_entry(
            "studio",
            "simplified",
            "Multicam angle switching was flattened to the underlying tracks.",
            "",
            "",
        ));
    }

    let mut video_buckets: HashMap<String, Vec<PlacedClip>> = HashMap::new();
    let mut audio_buckets: HashMap<String, Vec<PlacedClip>> = HashMap::new();
    let mut paired_audio: Vec<PlacedClip> = Vec::new();
    let mut track_meta: HashMap<String, (String, bool, bool)> = HashMap::new();
    let mut track_order: Vec<String> = Vec::new();

    for t in raw_tracks {
        let Some(tid) = t["id"].as_str() else { continue };
        let tname = t["name"]
            .as_str()
            .unwrap_or("Track")
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect::<String>();
        let role = t["role"].as_str().unwrap_or("picture");
        let is_audio = matches!(role, "dialogue" | "music" | "sound");
        let hidden = t["hidden"] == true;
        let muted = t["mute"] == true;
        if t["gain"].as_f64().is_some_and(|g| g.abs() > 1e-4)
            || t["pan"].as_f64().is_some_and(|p| p.abs() > 1e-4)
        {
            report.push(report_entry(
                "studio",
                "dropped",
                format!("Track \"{tname}\" volume/pan settings cannot travel in timeline interchange."),
                "",
                "",
            ));
        }
        track_meta.insert(tid.to_owned(), (tname, is_audio, if is_audio { !muted } else { !hidden }));
        track_order.push(tid.to_owned());
    }

    let mut link_ids: HashMap<String, u32> = HashMap::new();
    let mut next_link: u32 = 1;

    for c in raw_clips {
        let Some(tid) = c["track"].as_str() else { continue };
        let Some((tname, track_is_audio, _)) = track_meta.get(tid) else {
            continue;
        };
        let at = c["at"].as_i64().unwrap_or(0).max(0);
        let n = c["n"].as_i64().unwrap_or(0);
        if n <= 0 {
            continue;
        }
        let tc = format_smpte_tc(start_frame + at, rate_num, rate_den, drop);
        let kind = c["kind"].as_str().unwrap_or("video");
        let clip_name = c["name"]
            .as_str()
            .or_else(|| {
                c["asset"]
                    .as_str()
                    .and_then(|aid| assets.get(aid))
                    .and_then(|a| a["name"].as_str())
            })
            .or_else(|| c["text"].as_str())
            .map(bare_name)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| kind.to_owned());

        if matches!(kind, "title" | "caption" | "solid") {
            let label = match kind {
                "caption" => "Caption",
                "solid" => "Solid color",
                _ => "Title",
            };
            report.push(report_entry(
                "studio",
                "dropped",
                format!("{label} clip \"{clip_name}\" cannot be represented in timeline interchange."),
                &clip_name,
                &tc,
            ));
            continue;
        }

        if is_non_default_color(c) {
            report.push(report_entry(
                "studio",
                "dropped",
                "Color grading sliders cannot travel in timeline interchange.",
                &clip_name,
                &tc,
            ));
        }
        if c["keys"].as_object().is_some_and(|k| !k.is_empty()) {
            report.push(report_entry(
                "studio",
                "dropped",
                "Motion and sound keyframes cannot travel in timeline interchange.",
                &clip_name,
                &tc,
            ));
        }
        if c["gain"].as_f64().is_some_and(|g| g.abs() > 1e-4)
            || c["pan"].as_f64().is_some_and(|p| p.abs() > 1e-4)
        {
            report.push(report_entry(
                "studio",
                "dropped",
                "Clip gain/pan adjustments cannot travel in timeline interchange.",
                &clip_name,
                &tc,
            ));
        }
        if kind != "audio" && is_non_default_geometry(c, width as f64, height as f64) {
            report.push(report_entry(
                "studio",
                "dropped",
                "Position, scale, fit or crop settings cannot travel in timeline interchange.",
                &clip_name,
                &tc,
            ));
        }

        let speed_mag = c["speed"].as_f64().filter(|s| s.is_finite()).unwrap_or(1.0);
        let speed = if speed_mag == 0.0 {
            0.0
        } else if c["reverse"] == true {
            -speed_mag.abs()
        } else {
            speed_mag.abs()
        };
        let src_sec = c["src"].as_f64().filter(|s| s.is_finite() && *s >= 0.0).unwrap_or(0.0);
        let link = c["group"].as_str().filter(|s| !s.is_empty()).map(|g| {
            *link_ids.entry(g.to_owned()).or_insert_with(|| {
                let id = next_link;
                next_link += 1;
                id
            })
        });
        let aid = c["asset"].as_str().map(str::to_owned);
        let is_clip_audio = kind == "audio" || *track_is_audio;
        let enabled = if is_clip_audio {
            c["mute"] != true
        } else {
            c["hidden"] != true
        };
        let placed = PlacedClip {
            id: c["id"].as_str().unwrap_or("").to_owned(),
            name: clip_name.clone(),
            asset_id: aid.clone(),
            at,
            n,
            src_sec,
            speed,
            enabled,
            fade_in: c["fadeIn"].as_i64().unwrap_or(0).max(0),
            fade_out: c["fadeOut"].as_i64().unwrap_or(0).max(0),
            slide_in: c["slideIn"].as_i64().unwrap_or(0).max(0),
            link,
            channel: c["audioTrack"].as_u64().map(|x| x as u32 + 1),
        };
        let _ = tname;
        if is_clip_audio {
            audio_buckets.entry(tid.to_owned()).or_default().push(placed);
        } else {
            // Also emit a linked audio clip when a video clip carries unmuted embedded sound.
            let has_audio = aid
                .as_deref()
                .and_then(|id| assets.get(id))
                .and_then(|a| a["audio"].as_array())
                .is_some_and(|a| !a.is_empty());
            let mut v_placed = placed.clone();
            if kind == "video" && has_audio && c["mute"] != true {
                let paired_link = v_placed.link.unwrap_or_else(|| {
                    let id = next_link;
                    next_link += 1;
                    id
                });
                v_placed.link = Some(paired_link);
                paired_audio.push(PlacedClip {
                    fade_in: c["audioIn"].as_i64().unwrap_or(0).max(0),
                    fade_out: c["audioOut"].as_i64().unwrap_or(0).max(0),
                    slide_in: 0,
                    enabled: c["mute"] != true,
                    ..v_placed.clone()
                });
            }
            video_buckets.entry(tid.to_owned()).or_default().push(v_placed);
        }
    }

    let mut otio_tracks: Vec<Value> = Vec::new();
    for tid in &track_order {
        let Some((tname, _, enabled)) = track_meta.get(tid) else {
            continue;
        };
        if let Some(clips) = video_buckets.remove(tid) {
            for (i, items) in build_lane_items(
                clips,
                fps,
                rate_num,
                rate_den,
                drop,
                start_frame,
                tname,
                false,
                &assets,
                &media_urls,
                &mut report,
            )
            .into_iter()
            .enumerate()
            {
                let name = if i == 0 {
                    tname.clone()
                } else {
                    format!("{tname} {}", i + 1)
                };
                otio_tracks.push(json!({
                    "OTIO_SCHEMA": "Track.1",
                    "name": name,
                    "kind": "Video",
                    "enabled": *enabled,
                    "source_range": null,
                    "effects": [],
                    "markers": [],
                    "metadata": {},
                    "children": items,
                }));
            }
        }
    }

    if !paired_audio.is_empty() {
        for (i, items) in build_lane_items(
            paired_audio,
            fps,
            rate_num,
            rate_den,
            drop,
            start_frame,
            "Embedded audio",
            true,
            &assets,
            &media_urls,
            &mut report,
        )
        .into_iter()
        .enumerate()
        {
            otio_tracks.push(json!({
                "OTIO_SCHEMA": "Track.1",
                "name": if i == 0 { "Embedded audio".to_owned() } else { format!("Embedded audio {}", i + 1) },
                "kind": "Audio",
                "enabled": true,
                "source_range": null,
                "effects": [],
                "markers": [],
                "metadata": {},
                "children": items,
            }));
        }
    }

    for tid in &track_order {
        let Some((tname, _, enabled)) = track_meta.get(tid) else {
            continue;
        };
        if let Some(clips) = audio_buckets.remove(tid) {
            for (i, items) in build_lane_items(
                clips,
                fps,
                rate_num,
                rate_den,
                drop,
                start_frame,
                tname,
                true,
                &assets,
                &media_urls,
                &mut report,
            )
            .into_iter()
            .enumerate()
            {
                let name = if i == 0 {
                    tname.clone()
                } else {
                    format!("{tname} {}", i + 1)
                };
                otio_tracks.push(json!({
                    "OTIO_SCHEMA": "Track.1",
                    "name": name,
                    "kind": "Audio",
                    "enabled": *enabled,
                    "source_range": null,
                    "effects": [],
                    "markers": [],
                    "metadata": {},
                    "children": items,
                }));
            }
        }
    }

    let markers: Vec<Value> = movie["markers"]
        .as_array()
        .into_iter()
        .flatten()
        .take(5_000)
        .map(|m| {
            let at = m["at"].as_i64().unwrap_or(0).max(0);
            json!({
                "OTIO_SCHEMA": "Marker.2",
                "name": m["name"].as_str().unwrap_or("Marker").chars().take(120).collect::<String>(),
                "color": "GREEN",
                "marked_range": tr(at as f64, 0.0, fps),
                "comment": m["note"].as_str().unwrap_or(""),
                "metadata": {},
            })
        })
        .collect();

    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": title,
        "global_start_time": rt(start_frame as f64, fps),
        "metadata": {
            "producer": {
                "rate": [rate_num, rate_den],
                "drop": drop,
                "size": [width, height],
            }
        },
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "source_range": null,
            "effects": [],
            "markers": markers,
            "metadata": {},
            "children": otio_tracks,
        }
    });

    Ok((doc, report, start_label, (rate_num, rate_den), drop))
}

fn otio_sec(v: &Value) -> Option<(f64, f64)> {
    let val = v["value"].as_f64()?;
    let rate = v["rate"].as_f64()?;
    if !val.is_finite() || !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    Some((val / rate, rate))
}

fn is_image_name(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "tga" | "tif" | "tiff" | "webp" | "exr" | "dpx" | "avif"
    )
}

/// Convert a canonical `media-interchange` OTIO timeline into a strict `producer.movie/1`
/// document passing `movie-model.js` `validate(data, true)`. All assets start offline with
/// basename-only names; verified relink matches from approved search folders are returned
/// separately as `{ asset_id, name, matched_name, ticket }`.
pub(super) fn otio_to_movie(
    otio: &Value,
    approved_relinks: &HashMap<String, (String, String)>,
) -> StudioResult<(Value, Vec<Value>, Vec<Value>)> {
    let prod = &otio["metadata"]["producer"];
    let raw_rate = prod["rate"]
        .as_array()
        .and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)))
        .map(|(n, d)| n / d.max(1.0))
        .or_else(|| otio["global_start_time"]["rate"].as_f64())
        .or_else(|| {
            otio["tracks"]["children"]
                .as_array()?
                .iter()
                .flat_map(|t| t["children"].as_array().into_iter().flatten())
                .find_map(|c| c["source_range"]["duration"]["rate"].as_f64())
        })
        .unwrap_or(30.0);
    let (rate_label, r_num, r_den, rate_rounded) = nearest_studio_rate(raw_rate);
    let fps = r_num as f64 / r_den as f64;
    let max_frames = (fps * MAX_LIMIT_SECS).floor() as i64;

    let mut report: Vec<Value> = Vec::new();
    if rate_rounded {
        report.push(report_entry(
            "studio",
            "simplified",
            format!("Timeline frame rate ({raw_rate:.3} fps) was rounded to {fps:.3} fps for Studio."),
            "",
            "",
        ));
    }

    let (width, height) = prod["size"]
        .as_array()
        .and_then(|a| Some((a.first()?.as_u64()?, a.get(1)?.as_u64()?)))
        .map(|(w, h)| {
            let cw = w.clamp(16, 8192) as u32;
            let ch = h.clamp(16, 8192) as u32;
            (cw - (cw % 2), ch - (ch % 2))
        })
        .filter(|(w, h)| (*w as u64) * (*h as u64) <= 8192 * 4320)
        .unwrap_or((1920, 1080));

    let title = otio["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported timeline")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect::<String>();

    let raw_tracks = otio["tracks"]["children"].as_array().map_or(&[][..], Vec::as_slice);
    let has_audio_track = raw_tracks.iter().any(|t| t["kind"] == "Audio");

    let mut tracks: Vec<Value> = Vec::new();
    let mut assets: Vec<Value> = Vec::new();
    let mut asset_index: HashMap<String, usize> = HashMap::new();
    let mut clips: Vec<Value> = Vec::new();
    let mut markers: Vec<Value> = Vec::new();
    let mut relink_matches: Vec<Value> = Vec::new();
    let mut seen_relink_assets: HashSet<String> = HashSet::new();
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut next_uid: u64 = 1;
    let mut make_id = |prefix: &str| {
        let mut cand = format!("{prefix}-{next_uid}");
        next_uid += 1;
        while used_ids.contains(&cand) {
            cand = format!("{prefix}-{next_uid}");
            next_uid += 1;
        }
        used_ids.insert(cand.clone());
        cand
    };

    for m in otio["tracks"]["markers"].as_array().into_iter().flatten().take(5_000) {
        if let Some((sec, _)) = otio_sec(&m["marked_range"]["start_time"]) {
            let at = (sec * fps).round().clamp(0.0, max_frames as f64) as i64;
            markers.push(json!({
                "id": make_id("mk"),
                "name": m["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Marker").chars().take(120).collect::<String>(),
                "at": at,
            }));
        }
    }

    for (ti, t) in raw_tracks.iter().enumerate() {
        if tracks.len() >= MAX_MOVIE_TRACKS {
            report.push(report_entry(
                "studio",
                "dropped",
                "Track skipped because Studio supports up to 128 tracks.",
                t["name"].as_str().unwrap_or(""),
                "",
            ));
            continue;
        }
        let is_audio = t["kind"] == "Audio";
        let role = if is_audio { "dialogue" } else { "picture" };
        let enabled = t["enabled"] != false;
        let tname = t["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{} {}", if is_audio { "Audio" } else { "Video" }, ti + 1));
        let track_id = make_id("trk");
        tracks.push(json!({
            "id": track_id,
            "name": tname.chars().take(80).collect::<String>(),
            "role": role,
            "mute": is_audio && !enabled,
            "hidden": !is_audio && !enabled,
            "locked": false,
            "solo": false,
            "gain": 0,
            "pan": 0,
        }));

        let children = t["children"].as_array().map_or(&[][..], Vec::as_slice);
        let mut cursor_sec = 0.0f64;
        let mut pending_fade_in: i64 = 0;
        let mut pending_slide_in: i64 = 0;
        let mut last_clip_idx: Option<usize> = None;

        for item in children {
            let schema = item["OTIO_SCHEMA"].as_str().unwrap_or("");
            if schema.starts_with("Transition") {
                let before = otio_sec(&item["in_offset"]).map_or(0, |(s, _)| (s * fps).round().max(0.0) as i64);
                let after = otio_sec(&item["out_offset"]).map_or(0, |(s, _)| (s * fps).round().max(0.0) as i64);
                let is_dissolve = item["transition_type"] == "SMPTE_Dissolve";
                if !is_dissolve {
                    report.push(report_entry(
                        "studio",
                        "simplified",
                        format!("Transition \"{}\" was imported as a fade/dissolve.", item["name"].as_str().unwrap_or("Transition")),
                        item["name"].as_str().unwrap_or(""),
                        &format_smpte_tc((cursor_sec * fps).round() as i64, r_num, r_den, false),
                    ));
                }
                if before > 0 {
                    if let Some(ci) = last_clip_idx {
                        let max_n = clips[ci]["n"].as_i64().unwrap_or(1);
                        let key = if is_audio { "audioOut" } else { "fadeOut" };
                        clips[ci][key] = json!(before.clamp(0, max_n));
                    }
                }
                if after > 0 {
                    let is_slide = item["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("slide"));
                    if is_slide && !is_audio {
                        pending_slide_in = after;
                    } else {
                        pending_fade_in = after;
                    }
                }
                continue;
            }

            let dur_sec = otio_sec(&item["source_range"]["duration"])
                .map(|(s, _)| s)
                .unwrap_or(0.0);
            if schema.starts_with("Gap") {
                cursor_sec += dur_sec.max(0.0);
                pending_fade_in = 0;
                pending_slide_in = 0;
                last_clip_idx = None;
                continue;
            }
            if !schema.starts_with("Clip") {
                cursor_sec += dur_sec.max(0.0);
                continue;
            }
            if clips.len() >= MAX_MOVIE_CLIPS {
                report.push(report_entry(
                    "studio",
                    "dropped",
                    "Clip skipped because Studio supports up to 20,000 clips.",
                    item["name"].as_str().unwrap_or(""),
                    "",
                ));
                cursor_sec += dur_sec.max(0.0);
                continue;
            }

            let at_frame = (cursor_sec * fps).round().max(0.0) as i64;
            let end_frame = ((cursor_sec + dur_sec.max(0.0)) * fps).round().max(0.0) as i64;
            cursor_sec += dur_sec.max(0.0);
            if at_frame >= max_frames {
                continue;
            }
            let n_frames = (end_frame - at_frame).clamp(1, max_frames - at_frame);

            let clip_name = item["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(bare_name)
                .unwrap_or_else(|| "Clip".to_owned());

            let active_key = item["active_media_reference_key"]
                .as_str()
                .unwrap_or("DEFAULT_MEDIA");
            let media_ref = item["media_references"]
                .as_object()
                .and_then(|m| m.get(active_key))
                .unwrap_or(&item["media_reference"]);

            let target_url = media_ref["target_url"].as_str().unwrap_or("");
            let ref_name = media_ref["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(bare_name)
                .or_else(|| (!target_url.is_empty()).then(|| bare_name(target_url)))
                .unwrap_or_else(|| clip_name.clone());
            let avail_start = otio_sec(&media_ref["available_range"]["start_time"])
                .map(|(s, _)| s)
                .unwrap_or(0.0);
            let avail_dur = otio_sec(&media_ref["available_range"]["duration"])
                .map(|(s, _)| s)
                .unwrap_or(0.0);
            let src_abs = otio_sec(&item["source_range"]["start_time"])
                .map(|(s, _)| s)
                .unwrap_or(0.0);

            let mut speed = 1.0f64;
            let mut reverse = false;
            for eff in item["effects"].as_array().into_iter().flatten() {
                match eff["OTIO_SCHEMA"].as_str().unwrap_or("").split('.').next().unwrap_or("") {
                    "FreezeFrame" => {
                        speed = 0.0;
                    }
                    "LinearTimeWarp" => {
                        if let Some(sc) = eff["time_scalar"].as_f64().filter(|x| x.is_finite()) {
                            if sc == 0.0 {
                                speed = 0.0;
                            } else {
                                if sc < 0.0 {
                                    reverse = true;
                                }
                                let mag = sc.abs();
                                if !(0.1..=8.0).contains(&mag) {
                                    let clamped = mag.clamp(0.1, 8.0);
                                    report.push(report_entry(
                                        "studio",
                                        "simplified",
                                        format!("Speed {mag:.2}× clamped to Studio range ({clamped:.2}×)."),
                                        &clip_name,
                                        &format_smpte_tc(at_frame, r_num, r_den, false),
                                    ));
                                    speed = clamped;
                                } else {
                                    speed = mag;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            let file_src = if is_image_name(&ref_name) {
                0.0
            } else {
                (src_abs - avail_start).max(0.0)
            };
            let used_sec = if speed == 0.0 {
                1.0 / fps
            } else {
                (n_frames as f64 / fps) * speed
            };
            let need_dur = (file_src + used_sec + 0.1)
                .max(avail_dur)
                .clamp(0.01, MAX_LIMIT_SECS);

            let asset_key = if !target_url.is_empty() {
                target_url.to_owned()
            } else {
                format!("offline:{ref_name}")
            };
            let a_idx = if let Some(&idx) = asset_index.get(&asset_key) {
                let a = &mut assets[idx];
                let old_d = a["duration"].as_f64().unwrap_or(0.01);
                if need_dur > old_d {
                    a["duration"] = json!(need_dur);
                }
                if is_audio && a["audio"].as_array().is_none_or(Vec::is_empty) {
                    a["audio"] = json!([{"channels": 2}]);
                } else if !is_audio && a["kind"] == "audio" {
                    a["kind"] = json!(if is_image_name(&ref_name) { "image" } else { "video" });
                }
                idx
            } else {
                if assets.len() >= MAX_MOVIE_ASSETS {
                    continue;
                }
                let aid = make_id("ast");
                let kind = if is_image_name(&ref_name) {
                    "image"
                } else if is_audio {
                    "audio"
                } else {
                    "video"
                };
                let ch = media_ref["metadata"]["producer"]["channels"]
                    .as_u64()
                    .filter(|&c| c >= 1 && c <= 16)
                    .unwrap_or(2);
                let has_audio = is_audio || media_ref["metadata"]["producer"]["audio"] == true;
                let audio_list = if has_audio {
                    json!([{"channels": ch}])
                } else {
                    json!([])
                };
                let (aw, ah) = media_ref["metadata"]["producer"]["size"]
                    .as_array()
                    .and_then(|s| Some((s.first()?.as_u64()?, s.get(1)?.as_u64()?)))
                    .unwrap_or((width as u64, height as u64));
                assets.push(json!({
                    "id": aid,
                    "kind": kind,
                    "name": ref_name,
                    "offline": true,
                    "width": aw,
                    "height": ah,
                    "duration": need_dur,
                    "audio": audio_list,
                    "locator": short_id(&asset_key),
                    "codec": "Offline",
                }));
                let idx = assets.len() - 1;
                asset_index.insert(asset_key.clone(), idx);

                if let Some((ticket, matched_name)) = approved_relinks
                    .get(&ref_name.to_ascii_lowercase())
                    .filter(|_| seen_relink_assets.insert(aid.clone()))
                {
                    relink_matches.push(json!({
                        "asset_id": aid,
                        "name": ref_name,
                        "matched_name": matched_name,
                        "ticket": ticket,
                    }));
                }
                idx
            };

            let asset_id = assets[a_idx]["id"].as_str().unwrap_or("").to_owned();
            let clip_kind = if is_audio {
                "audio"
            } else if is_image_name(&ref_name) {
                "image"
            } else {
                "video"
            };
            let enabled = item["enabled"] != false;
            let mut clip_obj = json!({
                "id": make_id("clp"),
                "track": track_id,
                "asset": asset_id,
                "kind": clip_kind,
                "name": clip_name,
                "at": at_frame,
                "n": n_frames,
                "src": file_src,
                "x": 0,
                "y": 0,
                "w": width,
                "h": height,
                "fit": "contain",
                "speed": speed,
                "reverse": reverse,
                "audioTrack": 0,
                "mute": is_audio && !enabled || (!is_audio && has_audio_track),
                "hidden": !is_audio && !enabled,
            });
            if let Some(lk) = item["metadata"]["producer"]["link"].as_u64() {
                clip_obj["group"] = json!(format!("grp-{lk}"));
            }
            if pending_fade_in > 0 {
                let key = if is_audio { "audioIn" } else { "fadeIn" };
                clip_obj[key] = json!(pending_fade_in.clamp(0, n_frames));
                pending_fade_in = 0;
            }
            if pending_slide_in > 0 && !is_audio {
                clip_obj["slideIn"] = json!(pending_slide_in.clamp(0, n_frames));
                pending_slide_in = 0;
            }
            for cm in item["markers"].as_array().into_iter().flatten().take(200) {
                if let Some((msec, _)) = otio_sec(&cm["marked_range"]["start_time"]) {
                    let offset_f = ((msec - src_abs).max(0.0) * fps).round() as i64;
                    let m_at = (at_frame + offset_f).clamp(0, max_frames);
                    markers.push(json!({
                        "id": make_id("mk"),
                        "name": cm["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Marker").chars().take(120).collect::<String>(),
                        "at": m_at,
                    }));
                }
            }
            clips.push(clip_obj);
            last_clip_idx = Some(clips.len() - 1);
        }
    }

    if tracks.is_empty() {
        tracks.push(json!({
            "id": make_id("trk"),
            "name": "Picture",
            "role": "picture",
            "mute": false,
            "hidden": false,
            "locked": false,
            "solo": false,
            "gain": 0,
            "pan": 0,
        }));
    }

    let movie = json!({
        "format": "producer.movie/1",
        "title": title,
        "width": width,
        "height": height,
        "rate": rate_label,
        "background": "#000000",
        "assets": assets,
        "tracks": tracks,
        "clips": clips,
        "markers": markers,
        "duck": false,
        "limiter": true,
        "master": 0,
    });

    Ok((movie, report, relink_matches))
}

fn clean_opt(raw: &str, folders: &[&Path]) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        run::plain(trimmed, folders)
    }
}

fn scrub_report_text(raw: &str, folders: &[&Path]) -> String {
    let text = clean_opt(raw, folders);
    if text.starts_with("Relinked to ") {
        "Relinked inside search folder.".to_owned()
    } else if text.starts_with("Media not found, relink it after import:") {
        "Media offline; relink after import.".to_owned()
    } else if text.starts_with("Not a local file on this PC, so it was not checked:") {
        "External or non-local media reference; relink after import.".to_owned()
    } else if text.starts_with("Could not look inside ") {
        "Could not look inside a subfolder of the search folder.".to_owned()
    } else {
        text
    }
}

fn is_raw_media_status_note(action: &str, what: &str) -> bool {
    action == "note"
        && (what.starts_with("Relinked to ")
            || what.starts_with("Media not found, relink it after import")
            || what.starts_with("More than one file in the search folder has this name")
            || what.starts_with("Not a local file on this PC, so it was not checked")
            || what.starts_with("No file path in the source, relink it by name or reel")
            || what.starts_with("Could not look inside ")
            || what.starts_with("The search folder is very large, so only part of it was searched"))
}

fn media_status_report(media: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for m in media {
        let clip = m["name"].as_str().unwrap_or("");
        let what = match m["status"].as_str() {
            Some("relinked") => {
                let matched = m["matched_name"].as_str().unwrap_or("approved file");
                format!("Relinked to {matched}")
            }
            Some("ambiguous") => {
                "More than one file in the search folder has this name, so it was not relinked.".into()
            }
            Some("external") => "Not a local file on this PC, so it was not checked.".into(),
            _ => "Media is offline; relink it from an approved folder.".into(),
        };
        out.push(report_entry("studio", "note", what, clip, ""));
    }
    out
}

pub(super) fn scrub_report_entries(raw: Option<&Value>, folders: &[&Path]) -> Vec<Value> {
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| e.is_object())
        .filter(|e| {
            let action = e["action"].as_str().unwrap_or("note");
            let what = e["what"].as_str().unwrap_or("");
            !is_raw_media_status_note(action, what)
        })
        .take(MAX_REPORT_ITEMS)
        .map(|e| {
            let also: Vec<Value> = e["also"]
                .as_array()
                .into_iter()
                .flatten()
                .take(50)
                .filter_map(|pair| {
                    let a = pair.as_array()?;
                    Some(json!([
                        bare_name(&clean_opt(a.first()?.as_str().unwrap_or(""), folders)),
                        clean_opt(a.get(1)?.as_str().unwrap_or(""), folders),
                    ]))
                })
                .collect();
            json!({
                "step": match e["step"].as_str() {
                    Some("read") => "read",
                    Some("write") => "write",
                    _ => "studio",
                },
                "action": match e["action"].as_str() {
                    Some("kept") => "kept",
                    Some("simplified") => "simplified",
                    Some("dropped") => "dropped",
                    _ => "note",
                },
                "what": scrub_report_text(e["what"].as_str().unwrap_or(""), folders),
                "clip": bare_name(&clean_opt(e["clip"].as_str().unwrap_or(""), folders)),
                "timecode": clean_opt(e["timecode"].as_str().unwrap_or(""), folders),
                "count": e["count"].as_u64().unwrap_or(1),
                "also": also,
            })
        })
        .collect()
}

/// Never expose `"found"` or `"missing"` outside explicitly approved search folders
/// (prevents turning the timeline importer into a local file existence oracle).
pub(super) fn scrub_media_list(
    raw: Option<&Value>,
    approved_dirs: &[PathBuf],
    root: &Path,
) -> (Vec<Value>, HashMap<String, (String, String)>) {
    let mut out: Vec<Value> = Vec::new();
    let mut relinks: HashMap<String, (String, String)> = HashMap::new();
    for m in raw.and_then(Value::as_array).into_iter().flatten().take(MAX_MOVIE_ASSETS) {
        let name = bare_name(m["name"].as_str().unwrap_or("Media"));
        let reel = m["reel"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().filter(|c| !c.is_control()).take(64).collect::<String>());
        let raw_status = m["status"].as_str().unwrap_or("missing");
        let mut status = "offline";
        let mut matched_name: Option<String> = None;
        let mut ticket: Option<String> = None;

        if !approved_dirs.is_empty() && matches!(raw_status, "relinked" | "found") {
            if let Some(p_str) = m["path"].as_str() {
                let p = Path::new(p_str);
                if approved_dirs.iter().any(|d| handoff::is_inside_dir(p, d)) {
                    if let Ok(sealed) = handoff::seal_relink(p, root) {
                        let mname = bare_name(p_str);
                        status = "relinked";
                        relinks.insert(name.to_ascii_lowercase(), (sealed.clone(), mname.clone()));
                        relinks.insert(mname.to_ascii_lowercase(), (sealed.clone(), mname.clone()));
                        matched_name = Some(mname);
                        ticket = Some(sealed);
                    }
                }
            }
        } else if raw_status == "ambiguous" && !approved_dirs.is_empty() {
            status = "ambiguous";
        } else if raw_status == "not checked" {
            status = "external";
        }

        out.push(json!({
            "name": name,
            "reel": reel,
            "status": status,
            "matched_name": matched_name,
            "relink_ticket": ticket,
        }));
    }
    (out, relinks)
}

fn scrub_timeline_summary(v: &Value, folders: &[&Path]) -> Value {
    json!({
        "name": run::plain(v["name"].as_str().unwrap_or("Timeline"), folders),
        "rate": v["rate"].as_str().unwrap_or(""),
        "rate_exact": v["rate_exact"].as_str().unwrap_or(""),
        "drop_frame": v["drop_frame"] == true,
        "start": v["start"].as_str().unwrap_or(""),
        "frames": v["frames"].as_u64().unwrap_or(0),
        "end": v["end"].as_str().unwrap_or(""),
        "video_tracks": v["video_tracks"].as_u64().unwrap_or(0),
        "audio_tracks": v["audio_tracks"].as_u64().unwrap_or(0),
        "clips": v["clips"].as_u64().unwrap_or(0),
    })
}

fn stage_dir_root(root: &Path) -> StudioResult<PathBuf> {
    let base = artifact_dir(root);
    fs::create_dir_all(&base).map_err(|_| "Studio cannot write to its library.")?;
    let dir = base.join(STAGE_DIR);
    fs::create_dir_all(&dir).map_err(|_| "Studio cannot write to its library.")?;
    not_link(&dir)?;
    let _ = security::private_path(&dir, true);
    Ok(dir)
}

fn prune_staged(stage_root: &Path) {
    let mut dirs: Vec<(SystemTime, PathBuf)> = fs::read_dir(stage_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Uuid::parse_str(&name).ok()?;
            let path = e.path();
            if fs::symlink_metadata(&path).ok()?.is_symlink() || !path.is_dir() {
                return None;
            }
            let modified = e.metadata().ok()?.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if dirs.len() <= MAX_STAGED {
        return;
    }
    dirs.sort_by_key(|(t, _)| *t);
    let drop_n = dirs.len() - MAX_STAGED;
    for (_, p) in dirs.into_iter().take(drop_n) {
        let _ = fs::remove_dir_all(p);
    }
}

pub(super) fn stage_output(
    root: &Path,
    project: &str,
    source_file: &Path,
    file_name: &str,
) -> StudioResult<(String, u64, String)> {
    let stage_root = stage_dir_root(root)?;
    let stage_id = Uuid::new_v4().to_string();
    let dest_dir = stage_root.join(&stage_id);
    fs::create_dir(&dest_dir).map_err(|_| "Studio could not save the exported timeline.")?;
    let _ = security::private_path(&dest_dir, true);
    let dest_file = dest_dir.join(file_name);
    let copy_res = (|| -> StudioResult<(u64, String)> {
        fs::copy(source_file, &dest_file)
            .map_err(|_| "Studio could not save the exported timeline.")?;
        let f = File::options()
            .write(true)
            .open(&dest_file)
            .map_err(|_| "Studio could not save the exported timeline.")?;
        f.sync_all()
            .map_err(|_| "Studio could not save the exported timeline.")?;
        drop(f);
        sha256_file(&dest_file)
    })();
    match copy_res {
        Ok((bytes, sha256)) => {
            prune_staged(&stage_root);
            let token = crate::phase6::protect(&format!(
                "{STAGE_TOKEN_PREFIX}{project}\n{stage_id}\n{file_name}\n{sha256}"
            ))?;
            Ok((token, bytes, sha256))
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&dest_dir);
            Err(e)
        }
    }
}

pub(super) fn unseal_stage_token(
    token: &str,
    project: &str,
    root: &Path,
) -> StudioResult<(PathBuf, String)> {
    if token.is_empty() || token.len() > 16_384 {
        return Err("Export the timeline again before saving.".into());
    }
    let saved =
        crate::phase6::unprotect(token).map_err(|_| "Export the timeline again before saving.")?;
    let body = saved
        .strip_prefix(STAGE_TOKEN_PREFIX)
        .ok_or("Export the timeline again before saving.")?;
    let mut parts = body.splitn(4, '\n');
    let tok_project = parts.next().unwrap_or("");
    let stage_id = parts.next().unwrap_or("");
    let file_name = parts.next().unwrap_or("");
    let sha256 = parts.next().unwrap_or("");
    if tok_project != project {
        return Err("This exported timeline belongs to another project.".into());
    }
    Uuid::parse_str(stage_id).map_err(|_| "Export the timeline again before saving.")?;
    if !is_hex(sha256, 64) {
        return Err("Export the timeline again before saving.".into());
    }
    let item = Path::new(file_name);
    let ext = item
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if item.components().count() != 1
        || item.file_name().and_then(|s| s.to_str()) != Some(file_name)
        || !ALLOWED_STAGE_EXTS.contains(&ext.as_str())
    {
        return Err("Export the timeline again before saving.".into());
    }
    let stage_root = stage_dir_root(root)?;
    let dir = stage_root.join(stage_id);
    not_link(&dir)?;
    let file = dir.join(item);
    not_link(&file)?;
    let dir_real = dir
        .canonicalize()
        .map_err(|_| "Export the timeline again before saving.")?;
    let file_real = file
        .canonicalize()
        .map_err(|_| "Export the timeline again before saving.")?;
    if file_real.parent() != Some(dir_real.as_path()) || !file_real.is_file() {
        return Err("Export the timeline again before saving.".into());
    }
    let (_, actual_sha) = sha256_file(&file_real)?;
    if actual_sha != sha256.to_ascii_lowercase() {
        return Err("This exported timeline changed after it was created. Export it again.".into());
    }
    Ok((file_real, actual_sha))
}

fn verify_roundtrip(
    root: &Path,
    written_file: &Path,
    format: Format,
    expected_clips: u64,
    edl_rate: Option<f64>,
    edl_start: Option<&str>,
    go: RunSub,
) -> Value {
    let Ok((_, rt_folder, rt_hold)) = super::fresh(root) else {
        return json!({"ok": false, "message": "Could not verify roundtrip."});
    };
    let res = (|| -> StudioResult<Value> {
        let mut cfg = json!({
            "source": plain_abs(written_file)?,
        });
        if format == Format::Edl {
            if let Some(r) = edl_rate {
                cfg["rate"] = json!(r);
            }
            if let Some(st) = edl_start.filter(|s| !s.is_empty()) {
                cfg["start_timecode"] = json!(st);
            }
        }
        let raw = go(root, &rt_folder, PRESET, &cfg).map_err(|why| match why {
            run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
            _ => "Roundtrip check cancelled.".into(),
        })?;
        let read_clips = raw["timeline"]["clips"].as_u64().unwrap_or(0);
        let rt_work = rt_folder.join("work");
        let rt_folders: [&Path; 1] = [&rt_work];
        let rt_issues = scrub_report_entries(raw.get("report"), &rt_folders)
            .into_iter()
            .filter(|e| matches!(e["action"].as_str(), Some("dropped" | "simplified")))
            .count();
        Ok(json!({
            "ok": true,
            "read_clips": read_clips,
            "expected_clips": expected_clips,
            "rate": raw["timeline"]["rate"].as_str().unwrap_or(""),
            "frames": raw["timeline"]["frames"].as_u64().unwrap_or(0),
            "readback_issues": rt_issues,
        }))
    })();
    let _ = super::discard(&rt_folder, rt_hold);
    res.unwrap_or_else(|e| json!({"ok": false, "message": e}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportAsked {
    movie: Value,
    format: String,
    #[serde(default)]
    drop_frame: Option<bool>,
    #[serde(default)]
    start_timecode: Option<String>,
    #[serde(default = "default_true")]
    verify: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportAsked {
    #[serde(default)]
    timeline_grant: Option<String>,
    #[serde(default)]
    stage_token: Option<String>,
    #[serde(default)]
    rate: Option<f64>,
    #[serde(default)]
    start_timecode: Option<String>,
    #[serde(default)]
    sequence: Option<String>,
    #[serde(default)]
    search_folder: Option<String>,
    #[serde(default)]
    search_takes: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConvertAsked {
    timeline_grant: String,
    format: String,
    #[serde(default)]
    rate: Option<f64>,
    #[serde(default)]
    start_timecode: Option<String>,
    #[serde(default)]
    sequence: Option<String>,
    #[serde(default)]
    search_folder: Option<String>,
    #[serde(default)]
    search_takes: bool,
    #[serde(default = "default_true")]
    verify: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveAsked {
    save_token: String,
}

fn default_true() -> bool {
    true
}

fn resolve_search_dir(
    root: &Path,
    search_folder: Option<&str>,
    search_takes: bool,
) -> StudioResult<(Option<PathBuf>, Vec<PathBuf>)> {
    if let Some(grant) = search_folder.filter(|s| !s.is_empty()) {
        let dir = handoff::unseal_folder(grant, root)?;
        return Ok((Some(dir.clone()), vec![dir]));
    }
    if search_takes {
        let takes = artifact_dir(root).join("takes");
        if takes.is_dir() && !fs::symlink_metadata(&takes).is_ok_and(|m| m.is_symlink()) {
            if let Ok(real) = takes.canonicalize() {
                if real.is_dir() {
                    return Ok((Some(real.clone()), vec![real]));
                }
            }
        }
    }
    Ok((None, Vec::new()))
}

impl Desk {
    pub(super) fn interchange_export(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: ExportAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the export settings and try again.")?;
        let format = Format::parse(&a.format)?;
        let (otio, studio_report, start_label, (r_num, r_den), _drop) =
            movie_to_otio(&a.movie, a.drop_frame, a.start_timecode.as_deref())?;

        let (_, tmp_folder, tmp_hold) = super::fresh(root)?;
        let outcome = (|| -> StudioResult<Value> {
            let in_dir = tmp_folder.join("in");
            fs::create_dir(&in_dir).map_err(|_| "Studio could not prepare the timeline file.")?;
            let stem = safe_file_stem(otio["name"].as_str().unwrap_or("timeline"));
            let in_file = in_dir.join(format!("{stem}.otio"));
            let bytes = serde_json::to_vec_pretty(&otio).map_err(|e| e.to_string())?;
            fs::File::create_new(&in_file)
                .and_then(|mut f| f.write_all(&bytes))
                .map_err(|_| "Studio could not prepare the timeline file.")?;

            let payload = json!({
                "source": plain_abs(&in_file)?,
                "format": format.name(),
            });
            let raw = go(root, &tmp_folder, PRESET, &payload).map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was exported.".into(),
            })?;

            let work = tmp_folder.join("work");
            let out_path_raw = raw["output"].as_str().ok_or(UNREADABLE)?;
            let out_path = Path::new(out_path_raw);
            not_link(out_path)?;
            let work_real = work.canonicalize().map_err(|_| UNREADABLE)?;
            let out_real = out_path.canonicalize().map_err(|_| UNREADABLE)?;
            if out_real.parent() != Some(work_real.as_path()) || !out_real.is_file() {
                return Err(UNREADABLE.into());
            }
            let file_name = format!("{stem}.{}", format.ext());
            let (save_token, out_bytes, sha256) = stage_output(root, project, &out_real, &file_name)?;

            let folders: [&Path; 2] = [&in_dir, &work];
            let mut report = studio_report;
            report.extend(scrub_report_entries(raw.get("report"), &folders));
            let timeline = scrub_timeline_summary(&raw["timeline"], &folders);
            let verified_roundtrip = if a.verify {
                let fps_num = r_num as f64 / r_den as f64;
                verify_roundtrip(
                    root,
                    &out_real,
                    format,
                    timeline["clips"].as_u64().unwrap_or(0),
                    Some(fps_num),
                    Some(&start_label),
                    go,
                )
            } else {
                Value::Null
            };
            Ok(json!({
                "format": format.name(),
                "extension": format.ext(),
                "file_name": file_name,
                "bytes": out_bytes,
                "sha256": sha256,
                "verified_roundtrip": verified_roundtrip,
                "timeline": timeline,
                "counts": counts_of(&report),
                "report": report,
                "save_token": save_token,
            }))
        })();
        let _ = super::discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn interchange_import(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: ImportAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the import settings and try again.")?;
        let source_path = match (a.timeline_grant.as_deref(), a.stage_token.as_deref()) {
            (Some(g), None) => handoff::unseal_timeline(g, root)?,
            (None, Some(tok)) => unseal_stage_token(tok, project, root)?.0,
            _ => return Err("Choose a timeline file to import.".into()),
        };
        let (search_dir, approved_dirs) =
            resolve_search_dir(root, a.search_folder.as_deref(), a.search_takes)?;

        let (_, tmp_folder, tmp_hold) = super::fresh(root)?;
        let outcome = (|| -> StudioResult<Value> {
            let mut payload = json!({
                "source": plain_abs(&source_path)?,
                "format": "otio",
            });
            if let Some(r) = a.rate {
                if !r.is_finite() || !(0.999..=400_000.0).contains(&r) {
                    return Err("Enter a valid frame rate such as 23.976, 25, or 29.97.".into());
                }
                payload["rate"] = json!(r);
            }
            if let Some(st) = a.start_timecode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload["start_timecode"] = json!(st);
            }
            if let Some(seq) = a.sequence.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload["sequence"] = json!(seq);
            }
            if let Some(ref sd) = search_dir {
                payload["search_folder"] = json!(plain_abs(sd)?);
            }

            let raw = go(root, &tmp_folder, PRESET, &payload).map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was imported.".into(),
            })?;

            let work = tmp_folder.join("work");
            let otio_out = Path::new(raw["output"].as_str().ok_or(UNREADABLE)?);
            not_link(otio_out)?;
            let work_real = work.canonicalize().map_err(|_| UNREADABLE)?;
            let otio_real = otio_out.canonicalize().map_err(|_| UNREADABLE)?;
            if otio_real.parent() != Some(work_real.as_path()) || !otio_real.is_file() {
                return Err(UNREADABLE.into());
            }
            let otio_bytes = fs::read(&otio_real).map_err(|_| UNREADABLE)?;
            let otio_doc: Value = serde_json::from_slice(&otio_bytes).map_err(|_| UNREADABLE)?;

            let src_parent = source_path.parent().unwrap_or(work.as_path());
            let folders: [&Path; 2] = [src_parent, &work];
            let (media, approved_relinks) = scrub_media_list(raw.get("media"), &approved_dirs, root);
            let (movie, studio_report, relink_matches) = otio_to_movie(&otio_doc, &approved_relinks)?;
            let mut report = scrub_report_entries(raw.get("report"), &folders);
            report.extend(studio_report);
            report.extend(media_status_report(&media));
            let timeline = scrub_timeline_summary(&raw["timeline"], &folders);
            let source_format = raw["source_format"].as_str().unwrap_or("").to_owned();
            Ok(json!({
                "source_format": source_format,
                "timeline": timeline,
                "counts": counts_of(&report),
                "report": report,
                "media": media,
                "movie": movie,
                "relink_matches": relink_matches,
            }))
        })();
        let _ = super::discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn interchange_convert(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: ConvertAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the conversion settings and try again.")?;
        let target = Format::parse(&a.format)?;
        let source_path = handoff::unseal_timeline(&a.timeline_grant, root)?;
        let (search_dir, approved_dirs) =
            resolve_search_dir(root, a.search_folder.as_deref(), a.search_takes)?;

        let (_, tmp_folder, tmp_hold) = super::fresh(root)?;
        let outcome = (|| -> StudioResult<Value> {
            let mut payload = json!({
                "source": plain_abs(&source_path)?,
                "format": target.name(),
            });
            if let Some(r) = a.rate {
                if !r.is_finite() || !(0.999..=400_000.0).contains(&r) {
                    return Err("Enter a valid frame rate such as 23.976, 25, or 29.97.".into());
                }
                payload["rate"] = json!(r);
            }
            if let Some(st) = a.start_timecode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload["start_timecode"] = json!(st);
            }
            if let Some(seq) = a.sequence.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                payload["sequence"] = json!(seq);
            }
            if let Some(ref sd) = search_dir {
                payload["search_folder"] = json!(plain_abs(sd)?);
            }

            let raw = go(root, &tmp_folder, PRESET, &payload).map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was converted.".into(),
            })?;

            let work = tmp_folder.join("work");
            let out_path = Path::new(raw["output"].as_str().ok_or(UNREADABLE)?);
            not_link(out_path)?;
            let work_real = work.canonicalize().map_err(|_| UNREADABLE)?;
            let out_real = out_path.canonicalize().map_err(|_| UNREADABLE)?;
            if out_real.parent() != Some(work_real.as_path()) || !out_real.is_file() {
                return Err(UNREADABLE.into());
            }
            let stem = safe_file_stem(
                source_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("timeline"),
            );
            let file_name = format!("{stem}.{}", target.ext());
            let (save_token, out_bytes, sha256) = stage_output(root, project, &out_real, &file_name)?;

            let src_parent = source_path.parent().unwrap_or(work.as_path());
            let folders: [&Path; 2] = [src_parent, &work];
            let (media, _) = scrub_media_list(raw.get("media"), &approved_dirs, root);
            let mut report = scrub_report_entries(raw.get("report"), &folders);
            report.extend(media_status_report(&media));
            let timeline = scrub_timeline_summary(&raw["timeline"], &folders);
            let verified_roundtrip = if a.verify {
                let exact = raw["timeline"]["rate_exact"]
                    .as_str()
                    .and_then(|s| {
                        let (n, d) = s.split_once('/')?;
                        Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?.max(1.0))
                    })
                    .or(a.rate);
                let start_s = raw["timeline"]["start"].as_str();
                verify_roundtrip(
                    root,
                    &out_real,
                    target,
                    timeline["clips"].as_u64().unwrap_or(0),
                    exact,
                    start_s,
                    go,
                )
            } else {
                Value::Null
            };
            Ok(json!({
                "source_format": raw["source_format"].as_str().unwrap_or(""),
                "format": target.name(),
                "extension": target.ext(),
                "file_name": file_name,
                "bytes": out_bytes,
                "sha256": sha256,
                "verified_roundtrip": verified_roundtrip,
                "timeline": timeline,
                "counts": counts_of(&report),
                "report": report,
                "media": media,
                "save_token": save_token,
            }))
        })();
        let _ = super::discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn interchange_save(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        owner: usize,
    ) -> StudioResult<Value> {
        let a: SaveAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Export the timeline again before saving.")?;
        let (file, sha256) = unseal_stage_token(&a.save_token, project, root)?;
        handoff::save_copy(owner, &file, Some(&sha256))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_reject_aaf_and_encode_file_urls() {
        assert_eq!(Format::parse("otio").unwrap(), Format::Otio);
        assert_eq!(Format::parse("edl").unwrap(), Format::Edl);
        assert_eq!(Format::parse("fcp7").unwrap().ext(), "xml");
        assert_eq!(Format::parse("fcpxml").unwrap().ext(), "fcpxml");
        assert!(Format::parse("aaf").unwrap_err().contains("AAF is not supported"));
        assert!(Format::parse("prproj").is_err());

        let url = path_to_file_url("C:\\Müller & Søn\\Take 100%.mov");
        assert!(url.starts_with("file:///C:/M%c3%bcller%20%26%20S"));
        assert!(url.is_ascii());
    }

    #[test]
    fn drop_frame_timecode_matches_smpte_rules() {
        assert_eq!(format_smpte_tc(1799, 30000, 1001, true), "00:00:59;29");
        assert_eq!(format_smpte_tc(1800, 30000, 1001, true), "00:01:00;02");
        assert_eq!(format_smpte_tc(107892, 30000, 1001, true), "01:00:00;00");
        assert_eq!(parse_smpte_tc("01:00:00;00", 30000, 1001, true).unwrap(), 107892);
        assert!(parse_smpte_tc("00:01:00;00", 30000, 1001, true).is_err());
        assert!(parse_smpte_tc("00:01:00:00", 30000, 1001, false).is_ok());
    }

    #[test]
    fn movie_to_otio_reports_dropped_studio_items_and_never_trusts_raw_paths() {
        let movie = json!({
            "format": "producer.movie/1",
            "title": "Test Cut",
            "width": 1920,
            "height": 1080,
            "rate": "30",
            "duck": true,
            "assets": [{
                "id": "a1",
                "kind": "video",
                "name": "clip.mp4",
                "path": "C:\\Evil\\secret.mp4",
                "duration": 10.0,
                "audio": [{"channels": 2}],
                "offline": true
            }],
            "tracks": [
                {"id": "t1", "name": "Picture", "role": "picture", "hidden": false, "mute": false},
                {"id": "t2", "name": "Titles", "role": "title", "hidden": false, "mute": false}
            ],
            "clips": [
                {"id": "c1", "track": "t1", "asset": "a1", "kind": "video", "at": 0, "n": 60, "src": 0.0, "speed": 1.5, "color": {"exposure": 0.4}, "gain": 3.0},
                {"id": "c2", "track": "t2", "kind": "title", "at": 0, "n": 30, "text": "Hello"}
            ],
            "markers": [{"id": "m1", "name": "Beat 1", "at": 15}]
        });
        let (otio, report, tc, rate, drop) = movie_to_otio(&movie, Some(false), None).unwrap();
        assert_eq!((tc.as_str(), rate, drop), ("00:00:00:00", (30, 1), false));
        let dump = otio.to_string();
        assert!(!dump.contains("Evil") && !dump.contains("secret.mp4"));
        assert!(dump.contains("MissingReference.1"));
        assert!(dump.contains("LinearTimeWarp.1"));
        let whats: Vec<_> = report.iter().filter_map(|e| e["what"].as_str()).collect();
        assert!(whats.iter().any(|w| w.contains("ducking")));
        assert!(whats.iter().any(|w| w.contains("Title clip")));
        assert!(whats.iter().any(|w| w.contains("Color grading")));
        assert!(whats.iter().any(|w| w.contains("gain/pan")));
    }

    #[test]
    fn scrub_media_blocks_existence_oracle_outside_approved_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("take.mp4");
        fs::write(&file, b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom").unwrap();
        let raw = json!([{
            "name": "take.mp4",
            "path": plain_abs(&file).unwrap(),
            "reel": "R1",
            "status": "found"
        }]);
        let (blocked, relinks) = scrub_media_list(Some(&raw), &[], dir.path());
        assert_eq!(blocked[0]["status"], "offline");
        assert!(blocked[0]["relink_ticket"].is_null());
        assert!(!blocked.iter().any(|x| x.to_string().contains("take.mp4\\")));
        assert!(relinks.is_empty());

        let (allowed, relinks2) = scrub_media_list(Some(&raw), &[dir.path().to_path_buf()], dir.path());
        assert_eq!(allowed[0]["status"], "relinked");
        assert!(allowed[0]["relink_ticket"].is_string());
        assert!(!relinks2.is_empty());

        let report_raw = json!([
            {"step": "read", "action": "note", "what": "Relinked to C:\\Users\\Secret\\take.mp4", "clip": "take.mp4", "timecode": "", "count": 1, "also": []},
            {"step": "read", "action": "note", "what": "Media not found, relink it after import: C:\\Users\\Secret\\miss.mp4", "clip": "", "timecode": "", "count": 1, "also": []},
            {"step": "read", "action": "simplified", "what": "Speed ramp simplified from C:\\Users\\Secret\\take.mp4", "clip": "", "timecode": "", "count": 1, "also": []},
        ]);
        let scrubbed = scrub_report_entries(Some(&report_raw), &[]);
        assert_eq!(scrubbed.len(), 1);
        let s = serde_json::to_string(&scrubbed).unwrap();
        assert!(!s.contains("Secret") && !s.contains("C:\\"));
        assert!(!s.contains("stopped without saying why"));
        assert_eq!(scrubbed[0]["timecode"], "");
        assert_eq!(scrubbed[0]["clip"], "");
        let status_notes = media_status_report(&blocked);
        assert_eq!(status_notes.len(), 1);
        assert_eq!(status_notes[0]["what"], "Media is offline; relink it from an approved folder.");
    }

    #[test]
    fn otio_to_movie_produces_valid_offline_studio_doc() {
        let otio = json!({
            "OTIO_SCHEMA": "Timeline.1",
            "name": "Imported",
            "global_start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0.0, "rate": 30.0},
            "metadata": {"producer": {"rate": [30, 1], "size": [1280, 720]}},
            "tracks": {
                "OTIO_SCHEMA": "Stack.1",
                "markers": [],
                "children": [{
                    "OTIO_SCHEMA": "Track.1",
                    "name": "V1",
                    "kind": "Video",
                    "enabled": true,
                    "children": [{
                        "OTIO_SCHEMA": "Clip.2",
                        "name": "Shot A",
                        "enabled": true,
                        "source_range": {"OTIO_SCHEMA": "TimeRange.1", "start_time": rt(30.0, 30.0), "duration": rt(60.0, 30.0)},
                        "media_references": {"DEFAULT_MEDIA": {
                            "OTIO_SCHEMA": "ExternalReference.1",
                            "name": "ShotA.mp4",
                            "target_url": "file:///C:/Secret/ShotA.mp4",
                            "available_range": {"OTIO_SCHEMA": "TimeRange.1", "start_time": rt(30.0, 30.0), "duration": rt(300.0, 30.0)},
                            "metadata": {}
                        }},
                        "active_media_reference_key": "DEFAULT_MEDIA",
                        "effects": [],
                        "markers": [],
                        "metadata": {}
                    }]
                }]
            }
        });
        let (movie, _, _) = otio_to_movie(&otio, &HashMap::new()).unwrap();
        assert_eq!(movie["format"], "producer.movie/1");
        assert_eq!(movie["width"], 1280);
        assert_eq!(movie["assets"][0]["offline"], true);
        assert_eq!(movie["assets"][0]["name"], "ShotA.mp4");
        assert_eq!(movie["clips"][0]["src"], 0.0);
        assert!(!movie.to_string().contains("Secret"));
    }

    #[test]
    fn stage_token_enforces_project_isolation_and_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("cut.otio");
        fs::write(&src, b"{\"OTIO_SCHEMA\":\"Timeline.1\"}").unwrap();
        let (tok, bytes, sha) = stage_output(dir.path(), "proj-a", &src, "cut.otio").unwrap();
        assert!(bytes > 0 && sha.len() == 64);
        assert!(unseal_stage_token(&tok, "proj-a", dir.path()).is_ok());
        assert!(unseal_stage_token(&tok, "proj-b", dir.path()).is_err());
    }

    #[test]
    fn unapproved_found_and_missing_produce_identical_reports_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let secret = r"C:\Private\Unapproved\clip.mp4";
        let found_media_raw = json!([{"name": "clip.mp4", "path": secret, "reel": "A001", "status": "found"}]);
        let found_report_raw = json!([]);
        let missing_media_raw = json!([{"name": "clip.mp4", "path": secret, "reel": "A001", "status": "missing"}]);
        let missing_report_raw = json!([
            {"step": "read", "action": "note", "what": format!("Media not found, relink it after import: {secret}"), "clip": "clip.mp4", "timecode": "", "count": 1, "also": []}
        ]);

        let (m_found, r_found) = scrub_media_list(Some(&found_media_raw), &[], dir.path());
        let (m_missing, r_missing) = scrub_media_list(Some(&missing_media_raw), &[], dir.path());
        assert!(r_found.is_empty() && r_missing.is_empty());

        let mut rep_found = scrub_report_entries(Some(&found_report_raw), &[]);
        rep_found.extend(media_status_report(&m_found));
        let mut rep_missing = scrub_report_entries(Some(&missing_report_raw), &[]);
        rep_missing.extend(media_status_report(&m_missing));

        assert_eq!(m_found, m_missing);
        assert_eq!(rep_found, rep_missing);
        assert_eq!(counts_of(&rep_found), counts_of(&rep_missing));
        assert!(!serde_json::to_string(&rep_found).unwrap().contains("Private"));
    }

    #[test]
    fn cutoff_and_scan_warnings_cannot_leak_unapproved_file_existence() {
        let dir = tempfile::tempdir().unwrap();
        let secret = r"C:\Private\Unapproved\clip.mp4";
        let conv_diag = json!({
            "step": "write",
            "action": "simplified",
            "what": "Dissolve simplified to fade",
            "clip": "clip.mp4",
            "timecode": "00:00:01:00",
            "count": 1,
            "also": []
        });
        let found_media_raw = json!([{"name": "clip.mp4", "path": secret, "reel": "A001", "status": "found"}]);
        let found_report_raw = json!([conv_diag]);

        let missing_media_raw = json!([{"name": "clip.mp4", "path": secret, "reel": "A001", "status": "missing"}]);
        let mut missing_entries = Vec::with_capacity(MAX_REPORT_ITEMS + 3);
        for i in 0..MAX_REPORT_ITEMS {
            missing_entries.push(json!({
                "step": "read", "action": "note",
                "what": format!("Media not found, relink it after import: C:\\Private\\m{i}.mp4"),
                "clip": format!("m{i}.mp4"), "timecode": "", "count": 1, "also": []
            }));
        }
        missing_entries.push(json!({
            "step": "read", "action": "note",
            "what": r"Could not look inside C:\Approved\Sub",
            "clip": "", "timecode": "", "count": 1, "also": []
        }));
        missing_entries.push(json!({
            "step": "read", "action": "note",
            "what": "The search folder is very large, so only part of it was searched for missing media",
            "clip": "", "timecode": "", "count": 1, "also": []
        }));
        missing_entries.push(conv_diag);
        let missing_report_raw = Value::Array(missing_entries);

        let (m_found, _) = scrub_media_list(Some(&found_media_raw), &[], dir.path());
        let (m_missing, _) = scrub_media_list(Some(&missing_media_raw), &[], dir.path());
        let mut rep_found = scrub_report_entries(Some(&found_report_raw), &[]);
        rep_found.extend(media_status_report(&m_found));
        let mut rep_missing = scrub_report_entries(Some(&missing_report_raw), &[]);
        rep_missing.extend(media_status_report(&m_missing));

        assert_eq!(rep_found, rep_missing);
        assert_eq!(counts_of(&rep_found), counts_of(&rep_missing));
        assert!(rep_missing.iter().any(|e| e["what"] == "Dissolve simplified to fade"));
        assert!(!serde_json::to_string(&rep_missing).unwrap().contains("Could not look inside"));
    }
}
