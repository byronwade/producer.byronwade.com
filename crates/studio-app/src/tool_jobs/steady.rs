//! Offline video stabilization and technical take checks via `media-steady`.
//! Strips every filesystem path from settings and results, and idempotently stages
//! rendered `stabilized.{mp4,mov}` outputs into `files/` with SHA-256 verification.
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
    path::Path,
};

pub(crate) const STABILIZE: &str = "stabilize-video";
pub(crate) const CHECK: &str = "take-check";

pub(super) fn stabilize_need(asked: &Value, _about: &About) -> u64 {
    if asked["render"] == false {
        0
    } else {
        128 * 1024 * 1024
    }
}

pub(super) fn check_need(_asked: &Value, _about: &About) -> u64 {
    0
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

fn stage_video(
    work: &Path,
    files: &Path,
    src_name: &str,
    dest_name: &str,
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
                .map_err(|_| "Studio could not save the stabilized video safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    let owned = super::tools::owned(files, dest_name)?;
    let bytes = {
        let file = File::options()
            .write(true)
            .open(&owned)
            .map_err(|_| "Studio could not save the stabilized video safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the stabilized video safely.")?;
        file.metadata()
            .map_err(|_| "Studio could not save the stabilized video safely.")?
            .len()
    };
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    let mut hash = Sha256::new();
    let mut reader = File::open(&owned)
        .map_err(|_| "Studio could not verify the stabilized video.")?;
    std::io::copy(&mut reader, &mut hash)
        .map_err(|_| "Studio could not verify the stabilized video.")?;
    let sha256 = format!("{:x}", hash.finalize());
    Ok(json!({
        "name": dest_name,
        "role": "stabilized",
        "label": "Stabilized video",
        "bytes": bytes,
        "sha256": sha256,
    }))
}

#[derive(Clone, Copy, Debug, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Strength {
    CalmHandheld,
    #[default]
    Steady,
    Glide,
    LockedOff,
}

impl Strength {
    fn as_str(self) -> &'static str {
        match self {
            Self::CalmHandheld => "calm_handheld",
            Self::Steady => "steady",
            Self::Glide => "glide",
            Self::LockedOff => "locked_off",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Codec {
    #[default]
    Auto,
    H264,
    Hevc,
    Prores,
}

impl Codec {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Prores => "prores",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StabilizeAsked {
    #[serde(default)]
    strength: Strength,
    smoothing_seconds: Option<f64>,
    max_crop_percent: Option<f64>,
    #[serde(default = "default_true")]
    steady_rotation: bool,
    rolling_shutter: Option<Value>,
    #[serde(default)]
    codec: Codec,
    quality: Option<f64>,
    #[serde(default = "default_true")]
    render: bool,
    #[serde(default = "default_true")]
    verify: bool,
    start: Option<f64>,
    end: Option<f64>,
    cuts: Option<Vec<f64>>,
}

fn validate_range(start: Option<f64>, end: Option<f64>, out: &mut Map<String, Value>) -> StudioResult<()> {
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

pub(super) fn stabilize_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("This clip has no video to stabilize.".into());
    }
    let s: StabilizeAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the stabilization settings and try again.")?;
    if s.strength == Strength::LockedOff && s.smoothing_seconds.is_some() {
        return Err("Locked off mode does not use a smoothing time.".into());
    }
    opt_bounded(s.smoothing_seconds, 0.05, 6.0, "smoothing time")?;
    opt_bounded(s.max_crop_percent, 1.0, 40.0, "maximum crop")?;
    opt_bounded(s.quality, 0.0, 35.0, "quality")?;

    let mut out = Map::new();
    out.insert("strength".into(), json!(s.strength.as_str()));
    if let Some(sm) = s.smoothing_seconds {
        out.insert("smoothing_seconds".into(), json!(sm));
    }
    if let Some(crop) = s.max_crop_percent {
        out.insert("max_crop_percent".into(), json!(crop));
    }
    out.insert("steady_rotation".into(), json!(s.steady_rotation));
    if let Some(rs) = &s.rolling_shutter {
        match rs {
            Value::String(v) if v == "auto" || v == "off" => {
                out.insert("rolling_shutter".into(), json!(v));
            }
            Value::Number(n) => {
                let f = n.as_f64().ok_or("Choose a valid rolling shutter value.")?;
                bounded(f, 0.0, 1.0, "rolling shutter")?;
                out.insert("rolling_shutter".into(), json!(f));
            }
            _ => return Err("Choose auto, off, or a number between 0 and 1 for rolling shutter.".into()),
        }
    }
    out.insert("codec".into(), json!(s.codec.as_str()));
    if let Some(q) = s.quality {
        out.insert("quality".into(), json!(q));
    }
    out.insert("render".into(), json!(s.render));
    out.insert("verify".into(), json!(s.verify));
    out.insert("threads".into(), json!(4));
    validate_range(s.start, s.end, &mut out)?;
    if let Some(cuts) = &s.cuts {
        if cuts.len() > 500 {
            return Err("Give at most 500 cut positions.".into());
        }
        for &c in cuts {
            bounded(c, 0.0, 86400.0, "cut time")?;
        }
        if !cuts.is_empty() {
            out.insert("cuts".into(), json!(cuts));
        }
    }
    Ok(Value::Object(out))
}

fn sanitize_pair(v: &Value) -> Value {
    match v.as_array() {
        Some(a) if a.len() == 2 => json!([finite_num(&a[0]), finite_num(&a[1])]),
        _ => Value::Null,
    }
}

pub(super) fn stabilize_result(raw: &Value, about: &About, files: &Path) -> StudioResult<Value> {
    let frames = raw["frames"].as_u64().ok_or(UNREADABLE)?;
    let fps = raw["fps"]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or(UNREADABLE)?;
    let strength = raw["strength"].as_str().ok_or(UNREADABLE)?;
    if !["calm_handheld", "steady", "glide", "locked_off"].contains(&strength) {
        return Err(UNREADABLE.into());
    }
    let work = files
        .parent()
        .map(|p| p.join("work"))
        .unwrap_or_else(|| files.to_path_buf());
    let folders: [&Path; 2] = [&work, files];
    let mut out_files = Vec::new();
    if let Some(out_path) = raw["output"].as_str() {
        let base = Path::new(out_path)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(UNREADABLE)?;
        let ext = match base {
            "stabilized.mp4" => "mp4",
            "stabilized.mov" => "mov",
            _ => return Err(UNREADABLE.into()),
        };
        let slug = safe_slug(&about.title, "video");
        let dest_name = format!("{slug}-stabilized.{ext}");
        out_files.push(stage_video(&work, files, base, &dest_name)?);
    }
    let shots: Vec<Value> = raw["shots"]
        .as_array()
        .into_iter()
        .flatten()
        .take(500)
        .filter(|s| s.is_object())
        .map(|s| {
            let mode = if s["mode"] == "locked_off" { "locked_off" } else { "smoothed" };
            json!({
                "start": finite_num(&s["start"]),
                "end": finite_num(&s["end"]),
                "mode": mode,
                "zoom": finite_num(&s["zoom"]),
                "crop_percent": finite_num(&s["crop_percent"]),
                "jitter_before_px": finite_num(&s["jitter_before_px"]),
                "jitter_after_px": finite_num(&s["jitter_after_px"]),
                "eased_seconds": finite_num(&s["eased_seconds"]),
                "untracked_frames": s["untracked_frames"].as_u64(),
            })
        })
        .collect();
    let rs = if raw["rolling_shutter"].is_object() {
        json!({
            "found": finite_num(&raw["rolling_shutter"]["found"]),
            "corrected": finite_num(&raw["rolling_shutter"]["corrected"]),
        })
    } else {
        Value::Null
    };
    let codec = raw["codec"]
        .as_str()
        .filter(|c| ["h264", "hevc", "prores"].contains(c))
        .map(|c| json!(c))
        .unwrap_or(Value::Null);
    let sound = raw["sound"]
        .as_str()
        .filter(|s| ["none", "copied", "encoded as AAC"].contains(s))
        .map(|s| json!(s))
        .unwrap_or(Value::Null);
    Ok(json!({
        "strength": strength,
        "frames": frames,
        "fps": fps,
        "codec": codec,
        "sound": sound,
        "measure_seconds": finite_num(&raw["measure_seconds"]),
        "render_seconds": finite_num(&raw["render_seconds"]),
        "crop_percent": finite_num(&raw["crop_percent"]),
        "kept_pixels": sanitize_pair(&raw["kept_pixels"]),
        "size": sanitize_pair(&raw["size"]),
        "jitter_before_px": finite_num(&raw["jitter_before_px"]),
        "jitter_after_px": finite_num(&raw["jitter_after_px"]),
        "rolling_shutter": rs,
        "shots": shots,
        "notes": scrub_strings(raw.get("notes"), &folders, 64),
        "files": out_files,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckAsked {
    #[serde(default = "default_true")]
    picture: bool,
    #[serde(default = "default_true")]
    sound: bool,
    start: Option<f64>,
    end: Option<f64>,
    blur_px: Option<f64>,
    shake_percent: Option<f64>,
    blown_percent: Option<f64>,
    dark_percent: Option<f64>,
    silence_db: Option<f64>,
    silence_seconds: Option<f64>,
    silent_percent: Option<f64>,
    clipped_percent: Option<f64>,
    shortest_seconds: Option<f64>,
}

pub(super) fn check_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.video {
        return Err("Choose a video clip to check.".into());
    }
    let c: CheckAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the take check settings and try again.")?;
    if !c.picture && !c.sound {
        return Err("Choose Picture, Sound, or both to check.".into());
    }
    let mut out = Map::new();
    out.insert("picture".into(), json!(c.picture));
    out.insert("sound".into(), json!(c.sound));
    out.insert("threads".into(), json!(4));
    validate_range(c.start, c.end, &mut out)?;
    for (key, val, lo, hi, what) in [
        ("blur_px", c.blur_px, 1.0, 20.0, "blur limit"),
        ("shake_percent", c.shake_percent, 0.5, 100.0, "shake limit"),
        ("blown_percent", c.blown_percent, 1.0, 100.0, "blown-white limit"),
        ("dark_percent", c.dark_percent, 1.0, 60.0, "darkness limit"),
        ("silence_db", c.silence_db, -90.0, -20.0, "silence level"),
        ("silence_seconds", c.silence_seconds, 0.1, 600.0, "silence length"),
        ("silent_percent", c.silent_percent, 10.0, 100.0, "silent share"),
        ("clipped_percent", c.clipped_percent, 0.01, 50.0, "clipping limit"),
        ("shortest_seconds", c.shortest_seconds, 0.1, 60.0, "shortest fault length"),
    ] {
        opt_bounded(val, lo, hi, what)?;
        if let Some(v) = val {
            out.insert(key.into(), json!(v));
        }
    }
    Ok(Value::Object(out))
}

fn sanitize_findings(v: &Value, folders: &[&Path]) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(500)
        .filter(|f| f.is_object())
        .map(|f| {
            let mut obj = Map::new();
            let kind = f["type"].as_str().unwrap_or("fault");
            obj.insert("type".into(), json!(run::plain(kind, folders)));
            if let Some(tr) = f["audio_track"].as_u64() {
                obj.insert("audio_track".into(), json!(tr));
            }
            obj.insert("start".into(), finite_num(&f["start"]));
            obj.insert("end".into(), finite_num(&f["end"]));
            obj.insert("value".into(), finite_num(&f["value"]));
            obj.insert(
                "unit".into(),
                f["unit"]
                    .as_str()
                    .map_or(Value::Null, |u| json!(run::plain(u, folders))),
            );
            obj.insert("limit".into(), finite_num(&f["limit"]));
            obj.insert(
                "reason".into(),
                f["reason"]
                    .as_str()
                    .map_or(Value::Null, |r| json!(run::plain(r, folders))),
            );
            Value::Object(obj)
        })
        .collect()
}

pub(super) fn check_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    let duration = raw["duration"]
        .as_f64()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .ok_or(UNREADABLE)?;
    let frames = raw["frames"].as_u64().ok_or(UNREADABLE)?;
    let passed = match &raw["passed"] {
        Value::Bool(b) => json!(b),
        Value::Null => Value::Null,
        _ => return Err(UNREADABLE.into()),
    };
    let review_required = raw["review_required"].as_bool().ok_or(UNREADABLE)?;
    let work = files
        .parent()
        .map(|p| p.join("work"))
        .unwrap_or_else(|| files.to_path_buf());
    let folders: [&Path; 2] = [&work, files];
    let picture = if raw["picture"].is_object() {
        let p = &raw["picture"];
        json!({
            "sharpest_blur_px": finite_num(&p["sharpest_blur_px"]),
            "focus_judged_percent": finite_num(&p["focus_judged_percent"]),
            "shake_percent_per_second": finite_num(&p["shake_percent_per_second"]),
            "tracked_percent": finite_num(&p["tracked_percent"]),
            "rolling_shutter": finite_num(&p["rolling_shutter"]),
            "white_percent": finite_num(&p["white_percent"]),
            "flat_bright_percent": finite_num(&p["flat_bright_percent"]),
            "brightest_percent": finite_num(&p["brightest_percent"]),
            "shots": p["shots"].as_u64(),
        })
    } else {
        Value::Null
    };
    let sound: Vec<Value> = raw["sound"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter(|t| t.is_object())
        .map(|t| {
            json!({
                "audio_track": t["audio_track"].as_u64(),
                "silent_percent": finite_num(&t["silent_percent"]),
                "typical_level_db": finite_num(&t["typical_level_db"]),
            })
        })
        .collect();
    let note = raw["note"]
        .as_str()
        .map(|s| json!(run::plain(s, &folders)))
        .unwrap_or(Value::Null);
    Ok(json!({
        "duration": duration,
        "frames": frames,
        "passed": passed,
        "review_required": review_required,
        "flags": sanitize_findings(&raw["flags"], &folders),
        "unsure": sanitize_findings(&raw["unsure"], &folders),
        "note": note,
        "limits": scrub_strings(raw.get("limits"), &folders, 16),
        "picture": picture,
        "sound": sound,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_about() -> About {
        About {
            title: "Run Shot.mp4".into(),
            video: true,
            audio: true,
            ..About::default()
        }
    }

    #[test]
    fn stabilize_settings_enforce_bounds_locked_off_and_no_paths() {
        assert!(stabilize_settings(&json!({}), &About { title: "A.wav".into(), video: false, audio: true, ..About::default() }).is_err());
        let ok = stabilize_settings(
            &json!({
                "strength": "glide",
                "smoothing_seconds": 1.6,
                "max_crop_percent": 12.0,
                "steady_rotation": true,
                "rolling_shutter": "auto",
                "codec": "h264",
                "quality": 18.0,
                "render": true,
                "verify": true,
                "start": 1.0,
                "end": 5.0,
                "cuts": [2.5]
            }),
            &video_about(),
        )
        .unwrap();
        assert_eq!(ok["threads"], 4);
        assert_eq!(ok["strength"], "glide");

        for bad in [
            json!({"file": "C:/a.mp4"}),
            json!({"motion": "C:/m.json"}),
            json!({"strength": "locked_off", "smoothing_seconds": 0.5}),
            json!({"smoothing_seconds": 0.01}),
            json!({"max_crop_percent": 55.0}),
            json!({"rolling_shutter": 1.5}),
            json!({"rolling_shutter": "magic"}),
            json!({"codec": "vp9"}),
            json!({"start": 5.0, "end": 5.05}),
        ] {
            assert!(stabilize_settings(&bad, &video_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn check_settings_enforce_bounds_and_require_picture_or_sound() {
        assert!(check_settings(&json!({}), &About { title: "A.wav".into(), video: false, audio: true, ..About::default() }).is_err());
        let ok = check_settings(&json!({"picture": true, "sound": false, "blur_px": 3.0, "shake_percent": 5.0}), &video_about()).unwrap();
        assert_eq!(ok["threads"], 4);
        assert_eq!(ok["sound"], false);
        for bad in [
            json!({"picture": false, "sound": false}),
            json!({"file": "C:/a.mp4"}),
            json!({"blur_px": 0.5}),
            json!({"shake_percent": 0.1}),
            json!({"blown_percent": 0.0}),
            json!({"silence_db": -10.0}),
            json!({"start": 2.0, "end": 1.0}),
        ] {
            assert!(check_settings(&bad, &video_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn stabilize_and_check_results_strip_paths_and_stage_video_idempotently() {
        let d = tempfile::tempdir().unwrap();
        let work = d.path().join("work");
        let files = d.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(work.join("stabilized.mp4"), b"ftypmp4-stabilized").unwrap();

        let raw_stab = json!({
            "preset": "stabilize",
            "source": r"C:\Users\Jo\Run Shot.mp4",
            "motion": work.join("motion.json"),
            "output": work.join("stabilized.mp4"),
            "strength": "steady",
            "frames": 180,
            "fps": 30.0,
            "codec": "h264",
            "sound": "copied",
            "measure_seconds": 1.2,
            "render_seconds": 2.4,
            "crop_percent": 6.5,
            "kept_pixels": [598, 337],
            "size": [640, 360],
            "jitter_before_px": 18.2,
            "jitter_after_px": 2.1,
            "rolling_shutter": {"found": 0.0, "corrected": 0.0},
            "shots": [{"start": 0.0, "end": 6.0, "mode": "smoothed", "zoom": 1.07, "crop_percent": 6.5, "jitter_before_px": 18.2, "jitter_after_px": 2.1, "eased_seconds": 0.0, "untracked_frames": 0}],
            "notes": [r"Look at C:\Users\Jo\Run Shot.mp4 for details."]
        });
        let s1 = stabilize_result(&raw_stab, &video_about(), &files).unwrap();
        let text = s1.to_string();
        assert!(!text.contains("Jo") && !text.contains("motion.json") && !text.contains("source"));
        assert_eq!(s1["files"][0]["name"], "Run-Shot-stabilized.mp4");
        assert_eq!(s1["jitter_after_px"], 2.1);
        // Idempotent recovery.
        let s2 = stabilize_result(&raw_stab, &video_about(), &files).unwrap();
        assert_eq!(s1["files"], s2["files"]);

        // Reject bogus output filename.
        let bad = json!({"frames": 10, "fps": 30.0, "strength": "steady", "output": work.join("evil.mp4")});
        assert!(stabilize_result(&bad, &video_about(), &files).is_err());

        // Check result strips source path and preserves limits beside pass/fail.
        let raw_chk = json!({
            "preset": "take_check",
            "source": r"C:\Users\Jo\Run Shot.mp4",
            "duration": 6.0,
            "frames": 180,
            "passed": false,
            "review_required": true,
            "flags": [{"type": "shaky", "start": 0.5, "end": 5.5, "value": 12.4, "unit": "%", "limit": 6.0, "reason": r"Camera shakes in C:\Users\Jo\Run Shot.mp4"}],
            "unsure": [],
            "note": null,
            "limits": ["A burned-out window can be missed when a lamp is brighter."],
            "picture": {"sharpest_blur_px": 1.1, "focus_judged_percent": 90.0, "shake_percent_per_second": 12.4, "tracked_percent": 100.0, "rolling_shutter": null, "white_percent": 0.0, "flat_bright_percent": 0.0, "brightest_percent": 82.0, "shots": 1},
            "sound": [{"audio_track": 0, "silent_percent": 0.0, "typical_level_db": -18.0}]
        });
        let chk = check_result(&raw_chk, &video_about(), &files).unwrap();
        let ctext = chk.to_string();
        assert!(!ctext.contains("Jo") && !ctext.contains("source"));
        assert_eq!(chk["passed"], false);
        assert_eq!(chk["limits"].as_array().unwrap().len(), 1);
        assert_eq!(chk["flags"][0]["type"], "shaky");
    }
}
