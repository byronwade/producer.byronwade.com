//! Multi-camera audio/timecode sync and music beat detection via `media-sync`.
//! Strips every filesystem path from settings and results, resolves multi-source
//! clip IDs transactionally, and stages optional drift-corrected WAV copies
//! into `files/` with SHA-256 verification.
use super::{
    run,
    tools::{About, UNREADABLE},
};
use crate::{movie::handoff, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    path::Path,
};

pub(crate) const CAMERAS: &str = "sync-cameras";
pub(crate) const BEATS: &str = "beat-detect";
pub(crate) const MAX_SYNC_SOURCES: usize = 16;

pub(crate) fn takes_sources(tool_id: &str) -> bool {
    tool_id == CAMERAS
}

pub(super) fn sync_need(asked: &Value, _about: &About) -> u64 {
    if asked["render"] == true {
        64 * 1024 * 1024
    } else {
        0
    }
}

pub(super) fn beats_need(_asked: &Value, _about: &About) -> u64 {
    0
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

fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn clean_text(raw: &str, max: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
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

fn finite_num(value: &Value) -> Value {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .map_or(Value::Null, |n| json!(n))
}

fn scrub_string_list(value: Option<&Value>, folders: &[&Path], max: usize) -> Vec<String> {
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

fn stage_wav(
    work: &Path,
    files: &Path,
    src_name: &str,
    dest_name: &str,
    role: &str,
    label: &str,
    camera_index: usize,
) -> StudioResult<Value> {
    if src_name.contains([':', '/', '\\']) || dest_name.contains([':', '/', '\\']) {
        return Err(UNREADABLE.into());
    }
    not_link(work)?;
    not_link(files)?;
    let src = work.join(src_name);
    let dest = files.join(dest_name);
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
                .map_err(|_| "Studio could not save the aligned sound safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    let owned = super::tools::owned(files, dest_name)?;
    let bytes = {
        let file = File::options()
            .write(true)
            .open(&owned)
            .map_err(|_| "Studio could not save the aligned sound safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the aligned sound safely.")?;
        file.metadata()
            .map_err(|_| "Studio could not save the aligned sound safely.")?
            .len()
    };
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    let mut hash = Sha256::new();
    let mut reader = File::open(&owned)
        .map_err(|_| "Studio could not verify the aligned sound.")?;
    std::io::copy(&mut reader, &mut hash)
        .map_err(|_| "Studio could not verify the aligned sound.")?;
    let sha256 = format!("{:x}", hash.finalize());
    Ok(json!({
        "name": dest_name,
        "role": role,
        "label": label,
        "camera_index": camera_index,
        "bytes": bytes,
        "sha256": sha256,
    }))
}

#[derive(Clone, Copy, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum SyncMethod {
    #[default]
    Auto,
    Timecode,
    Waveform,
}

impl SyncMethod {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Timecode => "timecode",
            Self::Waveform => "waveform",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefInput {
    asset_id: String,
    #[serde(default)]
    audio_track: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CamInput {
    asset_id: String,
    #[serde(default)]
    audio_track: u8,
    #[serde(default)]
    #[allow(dead_code)]
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncAsked {
    #[serde(default)]
    title: Option<String>,
    reference: RefInput,
    cameras: Vec<CamInput>,
    #[serde(default)]
    method: SyncMethod,
    #[serde(default)]
    render: bool,
}

pub(super) fn sync_settings(asked: &Value, _about: &About) -> StudioResult<Value> {
    let s: SyncAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the camera sync settings and try again.")?;
    if let Some(title) = &s.title {
        if clean_text(title, 80).is_empty() {
            return Err("Choose a valid sync title.".into());
        }
    }
    if !safe_id(&s.reference.asset_id) {
        return Err("Choose a valid reference clip.".into());
    }
    if s.reference.audio_track > 63 {
        return Err("Choose a valid audio track for the reference clip.".into());
    }
    if s.cameras.is_empty() || s.cameras.len() >= MAX_SYNC_SOURCES {
        return Err("Choose 1 to 15 camera clips to sync.".into());
    }
    let mut cameras = Vec::with_capacity(s.cameras.len());
    for cam in &s.cameras {
        if !safe_id(&cam.asset_id) {
            return Err("Choose a valid camera clip.".into());
        }
        if cam.audio_track > 63 {
            return Err("Choose a valid audio track for each camera clip.".into());
        }
        cameras.push(json!({
            "asset_id": cam.asset_id,
            "audio_track": cam.audio_track,
        }));
    }
    Ok(json!({
        "reference": {
            "asset_id": s.reference.asset_id,
            "audio_track": s.reference.audio_track,
        },
        "cameras": cameras,
        "method": s.method.as_str(),
        "render": s.render,
    }))
}

pub(crate) fn validate_sources(
    asked: &Value,
    sources: &[(String, handoff::Source)],
) -> StudioResult<()> {
    let ids: HashSet<&str> = sources.iter().map(|(id, _)| id.as_str()).collect();
    let ref_id = asked["reference"]["asset_id"]
        .as_str()
        .filter(|s| safe_id(s))
        .ok_or("Choose a valid reference clip.")?;
    if !ids.contains(ref_id) {
        return Err("The reference clip is not linked in Studio.".into());
    }
    let cameras = asked["cameras"]
        .as_array()
        .filter(|c| !c.is_empty() && c.len() < MAX_SYNC_SOURCES)
        .ok_or("Choose 1 to 15 camera clips to sync.")?;
    for cam in cameras {
        let id = cam["asset_id"]
            .as_str()
            .filter(|s| safe_id(s))
            .ok_or("Choose a valid camera clip.")?;
        if !ids.contains(id) {
            return Err("One of the camera clips is not linked in Studio.".into());
        }
    }
    Ok(())
}

/// Resolve every clip ID to its verified local source path before mutating `settings`.
pub(crate) fn prepare_cameras(
    settings: &mut Value,
    sources: &[(String, handoff::Source)],
) -> StudioResult<()> {
    let find_path = |id: &str| {
        sources
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, s)| s.path().to_path_buf())
            .ok_or_else(|| "One of the sync clips is not linked in Studio.".to_owned())
    };
    let ref_id = settings["reference"]["asset_id"]
        .as_str()
        .ok_or("The reference clip is missing its source.")?;
    let ref_path = find_path(ref_id)?;
    let cam_paths = {
        let cams = settings["cameras"]
            .as_array()
            .ok_or("Choose 1 to 15 camera clips to sync.")?;
        let mut out = Vec::with_capacity(cams.len());
        for cam in cams {
            let id = cam["asset_id"]
                .as_str()
                .ok_or("One of the camera clips is missing its source.")?;
            out.push(find_path(id)?);
        }
        out
    };
    let ref_obj = settings["reference"]
        .as_object_mut()
        .ok_or("Check the reference clip settings.")?;
    ref_obj.remove("asset_id");
    ref_obj.insert("file".into(), json!(ref_path));
    for (cam, path) in settings["cameras"]
        .as_array_mut()
        .ok_or("Check the camera settings.")?
        .iter_mut()
        .zip(cam_paths)
    {
        let obj = cam.as_object_mut().ok_or("Check the camera settings.")?;
        obj.remove("asset_id");
        obj.insert("file".into(), json!(path));
    }
    Ok(())
}

fn sanitize_end_point(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    let mut out = Map::new();
    if v.get("camera_seconds").is_some() {
        out.insert("camera_seconds".into(), finite_num(&v["camera_seconds"]));
    }
    if v.get("reference_seconds").is_some() {
        out.insert(
            "reference_seconds".into(),
            finite_num(&v["reference_seconds"]),
        );
    }
    out.insert("ms".into(), finite_num(&v["ms"]));
    Value::Object(out)
}

fn sanitize_residual(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "start": sanitize_end_point(&v["start"]),
        "end": sanitize_end_point(&v["end"]),
        "worst_ms": finite_num(&v["worst_ms"]),
    })
}

fn sanitize_overlap(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "camera_start": finite_num(&v["camera_start"]),
        "camera_end": finite_num(&v["camera_end"]),
        "seconds": finite_num(&v["seconds"]),
        "matched_from": finite_num(&v["matched_from"]),
        "matched_to": finite_num(&v["matched_to"]),
    })
}

fn sanitize_parts(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter(|p| p.is_object())
        .map(|p| {
            json!({
                "camera_start": finite_num(&p["camera_start"]),
                "camera_end": finite_num(&p["camera_end"]),
                "offset_seconds": finite_num(&p["offset_seconds"]),
                "speed": finite_num(&p["speed"]),
            })
        })
        .collect()
}

fn sanitize_windows(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "tested": v["tested"].as_u64(),
        "with_sound": v["with_sound"].as_u64(),
        "matched": v["matched"].as_u64(),
        "steady": v["steady"].as_u64(),
    })
}

fn sanitize_timecode(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "offset_seconds": finite_num(&v["offset_seconds"]),
        "difference_ms": finite_num(&v["difference_ms"]),
        "agrees": v["agrees"].as_bool(),
    })
}

pub(super) fn sync_result(raw: &Value, about: &About, files: &Path) -> StudioResult<Value> {
    let cams = raw["cameras"]
        .as_array()
        .filter(|c| !c.is_empty() && c.len() < MAX_SYNC_SOURCES)
        .ok_or(UNREADABLE)?;
    let work = files
        .parent()
        .map(|p| p.join("work"))
        .unwrap_or_else(|| files.to_path_buf());
    let slug = safe_slug(&about.title, "sync");
    let folders: [&Path; 2] = [&work, files];
    let mut out_cameras = Vec::with_capacity(cams.len());
    let mut out_files = Vec::new();
    let mut synced_count = 0usize;
    let mut refused_count = 0usize;

    for (i, cam) in cams.iter().enumerate() {
        let synced = cam["synced"].as_bool().ok_or(UNREADABLE)?;
        if !synced {
            refused_count += 1;
            let reason = cam["reason"]
                .as_str()
                .map(|s| run::plain(s, &folders))
                .unwrap_or_else(|| "This camera could not be synced.".into());
            out_cameras.push(json!({
                "index": i,
                "synced": false,
                "reason": reason,
            }));
            continue;
        }
        synced_count += 1;
        let method = match cam["method"].as_str().unwrap_or("") {
            "waveform" => "waveform",
            "timecode and waveform" => "timecode and waveform",
            "timecode" => "timecode",
            _ => return Err(UNREADABLE.into()),
        };
        let aligned = if cam["aligned"].is_object() {
            let aligned_raw = &cam["aligned"];
            let src_name = aligned_raw["file"]
                .as_str()
                .and_then(|s| Path::new(s).file_name()?.to_str())
                .filter(|n| *n == format!("aligned-{}.wav", i + 1))
                .ok_or(UNREADABLE)?;
            let dest_name = format!("{slug}-aligned-{}.wav", i + 1);
            let label = format!("Aligned camera {}", i + 1);
            let file_index = out_files.len();
            let staged = stage_wav(&work, files, src_name, &dest_name, "aligned", &label, i)?;
            out_files.push(staged);
            json!({
                "file_index": file_index,
                "seconds": finite_num(&aligned_raw["seconds"]),
                "start": sanitize_end_point(&aligned_raw["start"]),
                "end": sanitize_end_point(&aligned_raw["end"]),
                "worst_ms": finite_num(&aligned_raw["worst_ms"]),
            })
        } else {
            Value::Null
        };
        out_cameras.push(json!({
            "index": i,
            "synced": true,
            "method": method,
            "offset_seconds": finite_num(&cam["offset_seconds"]),
            "drift_ppm": finite_num(&cam["drift_ppm"]),
            "drift_uncertainty_ppm": finite_num(&cam["drift_uncertainty_ppm"]),
            "speed": finite_num(&cam["speed"]),
            "confidence": finite_num(&cam["confidence"]),
            "accuracy_ms": finite_num(&cam["accuracy_ms"]),
            "residual": sanitize_residual(&cam["residual"]),
            "overlap": sanitize_overlap(&cam["overlap"]),
            "parts": sanitize_parts(&cam["parts"]),
            "windows": sanitize_windows(&cam["windows"]),
            "timecode": sanitize_timecode(&cam["timecode"]),
            "warnings": scrub_string_list(cam.get("warnings"), &folders, 32),
            "aligned": aligned,
        }));
    }

    Ok(json!({
        "synced": synced_count,
        "refused": refused_count,
        "cameras": out_cameras,
        "files": out_files,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BeatsAsked {
    #[serde(default)]
    audio_track: u8,
    min_bpm: Option<f64>,
    max_bpm: Option<f64>,
    tempo: Option<f64>,
    known_beats: Option<Vec<f64>>,
}

pub(super) fn beats_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.audio {
        return Err("This clip has no sound to find beats in.".into());
    }
    let b: BeatsAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the beat detection settings and try again.")?;
    if b.audio_track > 63 {
        return Err("Choose a valid audio track.".into());
    }
    opt_bounded(b.min_bpm, 40.0, 200.0, "minimum BPM")?;
    opt_bounded(b.max_bpm, 60.0, 240.0, "maximum BPM")?;
    let eff_min = b.min_bpm.unwrap_or(50.0);
    let eff_max = b.max_bpm.unwrap_or(210.0);
    if eff_max < eff_min * 1.5 {
        return Err("Maximum BPM must be at least 1.5 times the minimum BPM.".into());
    }
    opt_bounded(b.tempo, 30.0, 300.0, "tempo")?;
    let mut out = Map::new();
    out.insert("audio_track".into(), json!(b.audio_track));
    if let Some(lo) = b.min_bpm {
        out.insert("min_bpm".into(), json!(lo));
    }
    if let Some(hi) = b.max_bpm {
        out.insert("max_bpm".into(), json!(hi));
    }
    if let Some(t) = b.tempo {
        out.insert("tempo".into(), json!(t));
    }
    if let Some(kb) = &b.known_beats {
        if kb.len() > 64 {
            return Err("Give at most 64 known beat times.".into());
        }
        for &t in kb {
            bounded(t, 0.0, 86400.0, "known beat time")?;
        }
        if kb.windows(2).any(|w| w[1] <= w[0]) {
            return Err("Known beat times must be strictly increasing.".into());
        }
        if !kb.is_empty() {
            out.insert("known_beats".into(), json!(kb));
        }
    }
    Ok(Value::Object(out))
}

fn num_list(v: &Value, max: usize) -> Vec<f64> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(max)
        .filter_map(Value::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .collect()
}

pub(super) fn beats_result(raw: &Value, _about: &About, _files: &Path) -> StudioResult<Value> {
    let seconds = raw["seconds"]
        .as_f64()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .ok_or(UNREADABLE)?;
    let steady_beat = raw["steady_beat"].as_bool().ok_or(UNREADABLE)?;
    let guided = raw["guided"].as_bool().ok_or(UNREADABLE)?;
    let reason = raw["reason"]
        .as_str()
        .map(|s| json!(run::plain(s, &[])))
        .unwrap_or(Value::Null);
    let beats = num_list(&raw["beats"], 20_000);
    let downbeats = raw["downbeats"]
        .as_array()
        .map(|_| json!(num_list(&raw["downbeats"], 10_000)))
        .unwrap_or(Value::Null);
    let tempo: Vec<Value> = raw["tempo"]
        .as_array()
        .into_iter()
        .flatten()
        .take(2_000)
        .filter(|t| t.is_object())
        .map(|t| {
            json!({
                "seconds": finite_num(&t["seconds"]),
                "bpm": finite_num(&t["bpm"]),
            })
        })
        .collect();
    let sections: Vec<Value> = raw["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .take(200)
        .filter(|s| s.is_object())
        .map(|s| {
            let also: Vec<Value> = s["also_possible"]
                .as_array()
                .into_iter()
                .flatten()
                .take(12)
                .filter(|r| r.is_object())
                .map(|r| {
                    json!({
                        "bpm": finite_num(&r["bpm"]),
                        "first_beat": finite_num(&r["first_beat"]),
                        "evidence": finite_num(&r["evidence"]),
                    })
                })
                .collect();
            json!({
                "start": finite_num(&s["start"]),
                "end": finite_num(&s["end"]),
                "bpm": finite_num(&s["bpm"]),
                "beats": s["beats"].as_u64(),
                "bpm_low": finite_num(&s["bpm_low"]),
                "bpm_high": finite_num(&s["bpm_high"]),
                "confidence": finite_num(&s["confidence"]),
                "steadiness": finite_num(&s["steadiness"]),
                "beats_per_bar": s["beats_per_bar"].as_u64(),
                "also_possible": also,
            })
        })
        .collect();
    Ok(json!({
        "seconds": seconds,
        "steady_beat": steady_beat,
        "reason": reason,
        "bpm": finite_num(&raw["bpm"]),
        "confidence": finite_num(&raw["confidence"]),
        "guided": guided,
        "steady_seconds": finite_num(&raw["steady_seconds"]),
        "beats": beats,
        "downbeats": downbeats,
        "tempo": tempo,
        "sections": sections,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn av_about() -> About {
        About {
            title: "Interview Day".into(),
            video: true,
            audio: true,
            ..About::default()
        }
    }

    #[test]
    fn sync_settings_enforce_bounds_and_prepare_is_transactional() {
        let mut built = sync_settings(
            &json!({
                "title": "Scene 2 Sync",
                "reference": {"asset_id": "a_ref", "audio_track": 0},
                "cameras": [
                    {"asset_id": "cam_1", "audio_track": 1, "name": "B Cam"},
                    {"asset_id": "cam_2"}
                ],
                "method": "auto",
                "render": true
            }),
            &av_about(),
        )
        .unwrap();
        assert!(built.get("title").is_none());
        assert!(built["cameras"][0].get("name").is_none());
        assert_eq!(built["cameras"][0]["audio_track"], 1);
        assert_eq!(built["method"], "auto");
        assert_eq!(built["render"], true);

        for bad in [
            json!({}),
            json!({"reference": {"asset_id": "a_ref"}, "cameras": []}),
            json!({"reference": {"asset_id": "../bad"}, "cameras": [{"asset_id": "cam_1"}]}),
            json!({"reference": {"asset_id": "a_ref", "file": "C:/a.mp4"}, "cameras": [{"asset_id": "cam_1"}]}),
            json!({"reference": {"asset_id": "a_ref"}, "cameras": [{"asset_id": "cam_1"}], "method": "magic"}),
            json!({"reference": {"asset_id": "a_ref"}, "cameras": [{"asset_id": "cam_1"}], "audio_track": 0}),
            json!({"reference": {"asset_id": "a_ref"}, "cameras": (0..16).map(|i| json!({"asset_id": format!("c{i}")})).collect::<Vec<_>>()}),
        ] {
            assert!(sync_settings(&bad, &av_about()).is_err(), "{bad}");
        }

        // Failing prepare_cameras leaves settings completely intact.
        let before = built.clone();
        assert!(prepare_cameras(&mut built, &[]).is_err());
        assert_eq!(built, before);

        let dir = tempfile::tempdir().unwrap();
        let make = |n: &str| {
            let p = dir.path().join(n);
            fs::write(&p, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
            let real = p.canonicalize().unwrap();
            let clean = real.to_str().unwrap().trim_start_matches(r"\\?\");
            handoff::linked(&json!({
                "id": n,
                "path": clean,
                "grant": crate::phase6::protect(&format!("producer.movie.media/1\n{clean}")).unwrap()
            }))
            .unwrap()
        };
        let sources = vec![
            ("a_ref".into(), make("ref.wav")),
            ("cam_1".into(), make("c1.wav")),
            ("cam_2".into(), make("c2.wav")),
        ];
        validate_sources(&built, &sources).unwrap();
        prepare_cameras(&mut built, &sources).unwrap();
        assert!(built["reference"].get("asset_id").is_none());
        assert!(built["reference"]["file"].as_str().unwrap().ends_with("ref.wav"));
        assert!(built["cameras"][0]["file"].as_str().unwrap().ends_with("c1.wav"));
        assert!(built["cameras"][1]["file"].as_str().unwrap().ends_with("c2.wav"));
    }

    #[test]
    fn beats_settings_enforce_bpm_ratio_and_strict_known_beats() {
        assert!(beats_settings(&json!({}), &About { title: "Still".into(), video: true, audio: false, ..About::default() }).is_err());
        let ok = beats_settings(
            &json!({"audio_track": 0, "min_bpm": 70.0, "max_bpm": 150.0, "tempo": 120.0, "known_beats": [0.5, 1.0, 1.5]}),
            &av_about(),
        )
        .unwrap();
        assert_eq!(ok["tempo"], 120.0);
        assert_eq!(ok["known_beats"].as_array().unwrap().len(), 3);

        for bad in [
            json!({"file": "C:/music.wav"}),
            json!({"audio_track": 64}),
            json!({"min_bpm": 30.0}),
            json!({"max_bpm": 300.0}),
            json!({"min_bpm": 100.0, "max_bpm": 140.0}),
            json!({"tempo": 20.0}),
            json!({"known_beats": [2.0, 1.0]}),
            json!({"known_beats": [1.0, 1.0]}),
            json!({"known_beats": [-0.5]}),
        ] {
            assert!(beats_settings(&bad, &av_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn sync_and_beats_results_strip_paths_and_stage_aligned_wavs_idempotently() {
        let d = tempfile::tempdir().unwrap();
        let work = d.path().join("work");
        let files = d.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(work.join("aligned-1.wav"), b"RIFFaligned-one").unwrap();

        let raw_sync = json!({
            "preset": "sync",
            "reference": r"C:\Users\Jo\ref.mp4",
            "synced": 1,
            "refused": 1,
            "cameras": [
                {
                    "file": r"C:\Users\Jo\cam1.mp4",
                    "synced": true,
                    "method": "waveform",
                    "offset_seconds": 2.125,
                    "drift_ppm": -12.5,
                    "drift_uncertainty_ppm": 1.1,
                    "speed": 1.0000125,
                    "confidence": 0.94,
                    "residual": {"start": {"camera_seconds": 0.0, "ms": 0.2}, "end": {"camera_seconds": 20.0, "ms": -0.3}, "worst_ms": 0.4},
                    "overlap": {"camera_start": 0.0, "camera_end": 20.0, "seconds": 20.0, "matched_from": 0.2, "matched_to": 19.8},
                    "parts": [{"camera_start": 0.0, "camera_end": 20.0, "offset_seconds": 2.125, "speed": 1.0000125}],
                    "windows": {"tested": 42, "with_sound": 42, "matched": 40, "steady": 40},
                    "warnings": [r"Note in C:\Users\Jo\cam1.mp4: minor noise."],
                    "aligned": {"file": work.join("aligned-1.wav"), "seconds": 25.0, "start": {"reference_seconds": 2.2, "ms": 0.1}, "end": {"reference_seconds": 21.8, "ms": -0.1}, "worst_ms": 0.2}
                },
                {
                    "file": r"C:\Users\Jo\cam2.mp4",
                    "synced": false,
                    "reason": r"No matching sound in C:\Users\Jo\cam2.mp4."
                }
            ]
        });
        let s1 = sync_result(&raw_sync, &av_about(), &files).unwrap();
        let text = s1.to_string();
        assert!(!text.contains("Jo") && !text.contains("cam1.mp4") && !text.contains("cam2.mp4") && !text.contains("ref.mp4"));
        assert_eq!(s1["synced"], 1);
        assert_eq!(s1["refused"], 1);
        assert_eq!(s1["files"].as_array().unwrap().len(), 1);
        assert_eq!(s1["files"][0]["name"], "Interview-Day-aligned-1.wav");
        assert_eq!(s1["files"][0]["camera_index"], 0);
        assert_eq!(s1["cameras"][0]["aligned"]["file_index"], 0);
        assert!(s1["cameras"][0]["aligned"].get("file").is_none());
        // Idempotent recovery.
        let s2 = sync_result(&raw_sync, &av_about(), &files).unwrap();
        assert_eq!(s1["files"], s2["files"]);

        // Beats stripping.
        let raw_beats = json!({
            "preset": "beats",
            "file": r"C:\Users\Jo\song.wav",
            "seconds": 30.0,
            "steady_beat": true,
            "reason": null,
            "bpm": 120.0,
            "confidence": 0.91,
            "guided": false,
            "steady_seconds": 29.0,
            "beats": [0.5, 1.0, 1.5, 2.0],
            "downbeats": [0.5, 2.5],
            "tempo": [{"seconds": 0.5, "bpm": 120.0}],
            "sections": [{"start": 0.5, "end": 29.5, "bpm": 120.0, "beats": 58, "bpm_low": 119.5, "bpm_high": 120.5, "confidence": 0.91, "steadiness": 0.95, "beats_per_bar": 4, "also_possible": [{"bpm": 60.0, "first_beat": 0.5, "evidence": 0.1}]}]
        });
        let b = beats_result(&raw_beats, &av_about(), &files).unwrap();
        assert!(b.get("file").is_none());
        assert!(!b.to_string().contains("song.wav"));
        assert_eq!(b["bpm"], 120.0);
        assert_eq!(b["sections"][0]["beats_per_bar"], 4);
    }
}
