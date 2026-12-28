//! Beat-aligned cuts and seamless music retiming via `media-music`.
//! Reuses verified `media-sync` (`beat-detect`) or `retime-music` beat grids,
//! enforces strict project/source scoping, strips all filesystem paths, and
//! stages `retimed.wav` idempotently inside the job's `files/` directory.
use super::{
    run, speech, sync,
    tools::{explain, About, Takes, UNREADABLE},
    Desk, Record, Status,
};
use crate::{movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    path::Path,
    sync::{atomic::AtomicBool, Mutex},
};
use uuid::Uuid;

pub(crate) const RETIME: &str = "retime-music";
pub(crate) const OUTPUT_FILE: &str = "retimed.wav";
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 12,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 300.,
};

pub(super) type RunSub = fn(&Path, &Path, &str, &Value) -> Result<Value, run::Stopped>;

pub(super) fn run_sub(
    root: &Path,
    folder: &Path,
    preset: &str,
    settings: &Value,
) -> Result<Value, run::Stopped> {
    let work = folder.join("work");
    let exe = speech::tool(root, "media-music").map_err(run::Stopped::Failed)?;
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
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        run::plain(trimmed, folders)
    }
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

fn finite_num(v: &Value) -> Value {
    v.as_f64()
        .filter(|n| n.is_finite())
        .map_or(Value::Null, |n| json!(n))
}

fn bounded(val: f64, lo: f64, hi: f64, what: &str) -> StudioResult<f64> {
    if val.is_finite() && (lo..=hi).contains(&val) {
        Ok(val)
    } else {
        Err(format!("Choose a valid {what} between {lo} and {hi}."))
    }
}

fn opt_bounded(val: Option<f64>, lo: f64, hi: f64, what: &str) -> StudioResult<Option<f64>> {
    match val {
        Some(v) => Ok(Some(bounded(v, lo, hi, what)?)),
        None => Ok(None),
    }
}

fn stage_wav(work: &Path, files: &Path, src_name: &str, dest_name: &str) -> StudioResult<(u64, String)> {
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
            fs::copy(&src, &dest).map_err(|_| "Studio could not save the fitted music safely.")?;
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
        .map_err(|_| "Studio could not save the fitted music safely.")?;
    file.sync_all()
        .map_err(|_| "Studio could not save the fitted music safely.")?;
    let mut hasher = Sha256::new();
    let bytes = io::copy(&mut file, &mut hasher).map_err(|_| UNREADABLE)?;
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    Ok((bytes, format!("{:x}", hasher.finalize())))
}

fn validate_beat_list(val: &Value, min_len: usize, max_len: usize, what: &str) -> StudioResult<Vec<f64>> {
    let arr = val
        .as_array()
        .filter(|a| a.len() >= min_len && a.len() <= max_len)
        .ok_or_else(|| format!("The {what} list is incomplete. Run beat detection again."))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let t = item
            .as_f64()
            .filter(|t| t.is_finite() && *t >= 0.0)
            .ok_or_else(|| format!("The {what} list contains an invalid time."))?;
        if out.last().is_some_and(|prev| t <= *prev) {
            return Err(format!("The {what} list must be strictly increasing."));
        }
        out.push(t);
    }
    Ok(out)
}

fn load_verified_beats(
    jobs_dir: &Path,
    project: &str,
    job_id: &str,
    allow_retime: bool,
    same_source: Option<(&str, &Value, &str)>,
) -> StudioResult<(Vec<f64>, Option<Vec<f64>>)> {
    validate_uuid(job_id, "beat detection job")?;
    let job_dir = jobs_dir.join(job_id);
    not_link(&job_dir)?;
    let r = super::read(&job_dir).ok_or("Run beat detection on this clip first.")?;
    if r.project != project {
        return Err("These beats belong to another project.".into());
    }
    if r.status != Status::Done {
        return Err("Wait for beat detection to finish first.".into());
    }
    let tool_ok = r.tool == sync::BEATS || (allow_retime && r.tool == RETIME);
    if !tool_ok {
        return Err("Choose a finished beat detection job.".into());
    }
    if let Some((subject, source, title)) = same_source {
        if !r.of_same(subject, source, title) {
            return Err("Those beats belong to a different audio file. Run beat detection on this clip.".into());
        }
    }
    let beats = validate_beat_list(&r.result["beats"], 2, 20_000, "beats")?;
    let downbeats = match r.result.get("downbeats") {
        Some(Value::Array(a)) if !a.is_empty() => {
            Some(validate_beat_list(&r.result["downbeats"], 1, 10_000, "downbeats")?)
        }
        _ => None,
    };
    Ok((beats, downbeats))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RangeSpec {
    start: f64,
    end: f64,
}

fn validate_ranges(ranges: Option<&Vec<RangeSpec>>, max_len: usize, what: &str) -> StudioResult<Vec<Value>> {
    let Some(list) = ranges else {
        return Ok(Vec::new());
    };
    if list.len() > max_len {
        return Err(format!("Provide at most {max_len} {what} ranges."));
    }
    let mut out = Vec::with_capacity(list.len());
    for r in list {
        let s = bounded(r.start, 0.0, 86_400.0, "range start")?;
        let e = bounded(r.end, 0.0, 86_400.0, "range end")?;
        if e < s {
            return Err(format!("Each {what} range must end after it starts."));
        }
        out.push(json!({"start": s, "end": e}));
    }
    Ok(out)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetimeAsked {
    seconds: f64,
    #[serde(default)]
    beats_job_id: Option<String>,
    #[serde(default)]
    audio_track: Option<u8>,
    #[serde(default)]
    beats_per_bar: Option<u8>,
    #[serde(default)]
    whole_phrases_only: Option<bool>,
    #[serde(default)]
    max_speed_change_percent: Option<f64>,
    #[serde(default)]
    tolerance_seconds: Option<f64>,
    #[serde(default)]
    crossfade_ms: Option<f64>,
    #[serde(default)]
    keep_opening_bars: Option<u16>,
    #[serde(default)]
    keep_ending_bars: Option<u16>,
    #[serde(default)]
    avoid: Option<Vec<RangeSpec>>,
}

pub(super) fn retime_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.audio {
        return Err("This clip has no sound to fit to a length.".into());
    }
    let a: RetimeAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the music fitting settings and try again.")?;
    let seconds = bounded(a.seconds, 5.0, 7200.0, "target length (seconds)")?;
    let mut out = Map::new();
    out.insert("seconds".into(), json!(seconds));
    if let Some(id) = a.beats_job_id.as_deref().filter(|s| !s.is_empty()) {
        validate_uuid(id, "beat detection job")?;
        out.insert("beats_job_id".into(), json!(id));
    }
    if let Some(t) = a.audio_track {
        if t > 63 {
            return Err("Choose a valid audio track.".into());
        }
        out.insert("audio_track".into(), json!(t));
    }
    if let Some(bpb) = a.beats_per_bar {
        if !(2..=12).contains(&bpb) {
            return Err("Choose between 2 and 12 beats per bar.".into());
        }
        out.insert("beats_per_bar".into(), json!(bpb));
    }
    if let Some(wp) = a.whole_phrases_only {
        out.insert("whole_phrases_only".into(), json!(wp));
    }
    if let Some(sp) = opt_bounded(a.max_speed_change_percent, 0.0, 3.0, "max speed change")? {
        out.insert("max_speed_change_percent".into(), json!(sp));
    }
    if let Some(tol) = opt_bounded(a.tolerance_seconds, 0.01, 30.0, "length tolerance")? {
        out.insert("tolerance_seconds".into(), json!(tol));
    }
    if let Some(cf) = opt_bounded(a.crossfade_ms, 5.0, 400.0, "crossfade length")? {
        out.insert("crossfade_ms".into(), json!(cf));
    }
    if let Some(ko) = a.keep_opening_bars {
        if !(1..=256).contains(&ko) {
            return Err("Keep between 1 and 256 opening bars.".into());
        }
        out.insert("keep_opening_bars".into(), json!(ko));
    }
    if let Some(ke) = a.keep_ending_bars {
        if !(1..=256).contains(&ke) {
            return Err("Keep between 1 and 256 ending bars.".into());
        }
        out.insert("keep_ending_bars".into(), json!(ke));
    }
    let avoid = validate_ranges(a.avoid.as_ref(), 64, "avoid")?;
    if !avoid.is_empty() {
        out.insert("avoid".into(), Value::Array(avoid));
    }
    Ok(Value::Object(out))
}

pub(super) fn retime_need(asked: &Value, _about: &About) -> u64 {
    let secs = asked["seconds"].as_f64().filter(|s| s.is_finite()).unwrap_or(60.0);
    ((secs.max(5.0) * 600_000.0) as u64).max(64 * MB)
}

pub(super) fn prepare_retime(
    folder: &Path,
    record: &Record,
    settings: &mut Value,
) -> StudioResult<()> {
    let Some(obj) = settings.as_object_mut() else {
        return Err(UNREADABLE.into());
    };
    if let Some(bid) = obj.remove("beats_job_id").and_then(|v| v.as_str().map(str::to_owned)) {
        let jobs_dir = folder.parent().ok_or("Run beat detection on this clip first.")?;
        let (beats, downs) = load_verified_beats(
            jobs_dir,
            &record.project,
            &bid,
            false,
            Some((&record.subject, &record.source, &record.about.title)),
        )?;
        obj.insert("beats".into(), json!(beats));
        if let Some(d) = downs {
            obj.insert("downbeats".into(), json!(d));
        }
    }
    Ok(())
}

fn scrub_num_list(val: Option<&Value>, max_len: usize) -> Vec<f64> {
    val.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(max_len)
        .filter_map(Value::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0)
        .collect()
}

pub(super) fn retime_result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    if raw["preset"].as_str() != Some("retime") {
        return Err(UNREADABLE.into());
    }
    let seconds = raw["seconds"]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or(UNREADABLE)?;
    let work = files.with_file_name("work");
    let (bytes, sha256) = stage_wav(&work, files, "music.wav", OUTPUT_FILE)?;
    let folders: [&Path; 2] = [&work, files];
    let notes: Vec<String> = raw["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(Value::as_str)
        .map(|s| clean_opt(s, &folders))
        .filter(|s| !s.is_empty())
        .collect();
    let sections: Vec<Value> = raw["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .take(256)
        .filter(|s| s.is_object())
        .map(|s| {
            json!({
                "source_start": finite_num(&s["source_start"]),
                "source_end": finite_num(&s["source_end"]),
                "first_bar": s["first_bar"].as_u64().unwrap_or(1),
                "bars": s["bars"].as_u64().unwrap_or(0),
                "then": s["then"].as_str().map(|t| clean_opt(t, &folders)),
                "then_bars": s["then_bars"].as_u64(),
                "whole_phrases": s["whole_phrases"].as_bool(),
            })
        })
        .collect();
    let joins: Vec<Value> = raw["joins"]
        .as_array()
        .into_iter()
        .flatten()
        .take(256)
        .filter(|j| j.is_object())
        .map(|j| {
            json!({
                "at": finite_num(&j["at"]),
                "source_from": finite_num(&j["source_from"]),
                "source_to": finite_num(&j["source_to"]),
                "beat_error_ms": finite_num(&j["beat_error_ms"]),
                "beat_measured_from": j["beat_measured_from"].as_str().unwrap_or("beat list"),
                "spectral_jump": finite_num(&j["spectral_jump"]),
                "ordinary_bars_below": finite_num(&j["ordinary_bars_below"]),
                "phase_shift_ms": finite_num(&j["phase_shift_ms"]),
                "wave_match": finite_num(&j["wave_match"]),
                "difference": finite_num(&j["difference"]),
            })
        })
        .collect();

    Ok(json!({
        "files": [{
            "name": OUTPUT_FILE,
            "label": format!("Fitted music ({seconds:.1} s)"),
            "bytes": bytes,
            "sha256": sha256,
            "duration": seconds,
        }],
        "source_seconds": finite_num(&raw["source_seconds"]),
        "target_seconds": finite_num(&raw["target_seconds"]),
        "seconds": seconds,
        "length_error_seconds": finite_num(&raw["length_error_seconds"]),
        "speed_change_percent": finite_num(&raw["speed_change_percent"]),
        "sections": sections,
        "joins": joins,
        "largest_beat_error_ms": finite_num(&raw["largest_beat_error_ms"]),
        "largest_join_jump": finite_num(&raw["largest_join_jump"]),
        "ordinary_bar_jump": {
            "usual": finite_num(&raw["ordinary_bar_jump"]["usual"]),
            "largest": finite_num(&raw["ordinary_bar_jump"]["largest"]),
        },
        "whole_phrases": raw["whole_phrases"] == true,
        "beats": scrub_num_list(raw.get("beats"), 20_000),
        "downbeats": scrub_num_list(raw.get("downbeats"), 10_000),
        "downbeats_guessed": raw["downbeats_guessed"] == true,
        "ending_kept": raw["ending_kept"] == true,
        "clean": raw["clean"] == true,
        "peak": finite_num(&raw["peak"]),
        "notes": notes,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LengthsAsked {
    media: Value,
    #[serde(default)]
    beats_job_id: Option<String>,
    #[serde(default)]
    audio_track: Option<u8>,
    #[serde(default)]
    beats_per_bar: Option<u8>,
    #[serde(default)]
    whole_phrases_only: Option<bool>,
    #[serde(default)]
    keep_opening_bars: Option<u16>,
    #[serde(default)]
    keep_ending_bars: Option<u16>,
    #[serde(default)]
    from_seconds: Option<f64>,
    #[serde(default)]
    to_seconds: Option<f64>,
    #[serde(default)]
    avoid: Option<Vec<RangeSpec>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CutSpec {
    id: String,
    time: f64,
    #[serde(default)]
    locked: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AlignAsked {
    cuts: Vec<CutSpec>,
    #[serde(default)]
    beats_job_id: Option<String>,
    #[serde(default)]
    media: Option<Value>,
    #[serde(default)]
    fps: Option<String>,
    #[serde(default)]
    music_start: Option<f64>,
    #[serde(default)]
    music_from: Option<f64>,
    #[serde(default)]
    snap_to: Option<String>,
    #[serde(default)]
    prefer_downbeats: Option<bool>,
    #[serde(default)]
    limit_ms: Option<f64>,
    #[serde(default)]
    dialogue_margin_ms: Option<f64>,
    #[serde(default)]
    shortest_shot: Option<f64>,
    #[serde(default)]
    beats_per_bar: Option<u8>,
    #[serde(default)]
    protected: Option<Vec<RangeSpec>>,
}

fn validate_fps_str(raw: &str) -> StudioResult<String> {
    let s = raw.trim();
    let val = if let Some((a, b)) = s.split_once('/') {
        let num: f64 = a.trim().parse().map_err(|_| "Choose a valid frame rate.")?;
        let den: f64 = b.trim().parse().map_err(|_| "Choose a valid frame rate.")?;
        if !den.is_finite() || den <= 0.0 {
            return Err("Choose a valid frame rate.".into());
        }
        num / den
    } else {
        s.parse::<f64>().map_err(|_| "Choose a valid frame rate.")?
    };
    if !val.is_finite() || !(1.0..=1000.0).contains(&val) {
        return Err("Choose a valid frame rate between 1 and 1000 fps.".into());
    }
    Ok(s.to_owned())
}

impl Desk {
    pub(super) fn music_lengths(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: LengthsAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the music length settings and try again.")?;
        let source = handoff::linked(&a.media)?;
        let asset_meta = source.asset()?;
        let subject = a.media["id"].as_str().unwrap_or("");
        let title = source
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Music");

        let mut payload = Map::new();
        payload.insert("file".into(), json!(plain_abs(source.path())?));
        if let Some(t) = a.audio_track {
            if t > 63 {
                return Err("Choose a valid audio track.".into());
            }
            payload.insert("audio_track".into(), json!(t));
        }
        if let Some(bpb) = a.beats_per_bar {
            if !(2..=12).contains(&bpb) {
                return Err("Choose between 2 and 12 beats per bar.".into());
            }
            payload.insert("beats_per_bar".into(), json!(bpb));
        }
        if let Some(wp) = a.whole_phrases_only {
            payload.insert("whole_phrases_only".into(), json!(wp));
        }
        if let Some(ko) = a.keep_opening_bars {
            if !(1..=256).contains(&ko) {
                return Err("Keep between 1 and 256 opening bars.".into());
            }
            payload.insert("keep_opening_bars".into(), json!(ko));
        }
        if let Some(ke) = a.keep_ending_bars {
            if !(1..=256).contains(&ke) {
                return Err("Keep between 1 and 256 ending bars.".into());
            }
            payload.insert("keep_ending_bars".into(), json!(ke));
        }
        if let Some(from) = opt_bounded(a.from_seconds, 0.0, 7200.0, "start length")? {
            payload.insert("from_seconds".into(), json!(from));
        }
        if let Some(to) = opt_bounded(a.to_seconds, 1.0, 7200.0, "end length")? {
            payload.insert("to_seconds".into(), json!(to));
        }
        let avoid = validate_ranges(a.avoid.as_ref(), 64, "avoid")?;
        if !avoid.is_empty() {
            payload.insert("avoid".into(), Value::Array(avoid));
        }

        if let Some(bid) = a.beats_job_id.as_deref().filter(|s| !s.is_empty()) {
            let jobs_dir = super::storage(root)?;
            let (beats, downs) = load_verified_beats(
                &jobs_dir,
                project,
                bid,
                false,
                Some((subject, &asset_meta, title)),
            )?;
            payload.insert("beats".into(), json!(beats));
            if let Some(d) = downs {
                payload.insert("downbeats".into(), json!(d));
            }
        }

        let (_, tmp_folder, tmp_hold) = super::fresh(root)?;
        let outcome = (|| -> StudioResult<Value> {
            let raw = go(root, &tmp_folder, "lengths", &Value::Object(payload)).map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Try again when ready.".into(),
            })?;
            source.verify()?;
            let lengths: Vec<Value> = raw["lengths"]
                .as_array()
                .into_iter()
                .flatten()
                .take(128)
                .filter(|l| l.is_object())
                .map(|l| {
                    json!({
                        "seconds": finite_num(&l["seconds"]),
                        "joins": l["joins"].as_u64().unwrap_or(0),
                        "roughness": finite_num(&l["roughness"]),
                        "whole_phrases": l["whole_phrases"] == true,
                    })
                })
                .collect();
            Ok(json!({
                "seconds": finite_num(&raw["seconds"]),
                "bars": raw["bars"].as_u64().unwrap_or(0),
                "bar_seconds": finite_num(&raw["bar_seconds"]),
                "lengths": lengths,
                "downbeats_guessed": raw["downbeats_guessed"] == true,
            }))
        })();
        let _ = super::discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn music_align(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: AlignAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the beat alignment settings and try again.")?;
        if a.cuts.len() > 2_000 {
            return Err("Align up to 2,000 cuts at a time.".into());
        }
        let mut cuts_json = Vec::with_capacity(a.cuts.len());
        for c in &a.cuts {
            if c.id.is_empty() || c.id.len() > 80 {
                return Err("Check the cut identifiers and try again.".into());
            }
            let t = bounded(c.time, 0.0, 86_400.0, "cut time")?;
            cuts_json.push(json!({"id": c.id, "time": t, "locked": c.locked}));
        }

        let mut payload = Map::new();
        payload.insert("cuts".into(), Value::Array(cuts_json));

        if let Some(bid) = a.beats_job_id.as_deref().filter(|s| !s.is_empty()) {
            let jobs_dir = super::storage(root)?;
            let (beats, downs) = load_verified_beats(&jobs_dir, project, bid, true, None)?;
            payload.insert("beats".into(), json!(beats));
            if let Some(d) = downs {
                payload.insert("downbeats".into(), json!(d));
            }
        } else if let Some(ref media) = a.media {
            let source = handoff::linked(media)?;
            payload.insert("file".into(), json!(plain_abs(source.path())?));
        } else {
            return Err("Add the beats of the music. Run beat detection first.".into());
        }

        if let Some(ref fps) = a.fps {
            payload.insert("fps".into(), json!(validate_fps_str(fps)?));
        }
        if let Some(ms) = opt_bounded(a.music_start, 0.0, 1e6, "music start")? {
            payload.insert("music_start".into(), json!(ms));
        }
        if let Some(mf) = opt_bounded(a.music_from, 0.0, 1e6, "music offset")? {
            payload.insert("music_from".into(), json!(mf));
        }
        if let Some(ref st) = a.snap_to {
            if !matches!(st.as_str(), "beats" | "downbeats" | "half-beats") {
                return Err("Choose beats, downbeats, or half-beats.".into());
            }
            payload.insert("snap_to".into(), json!(st));
        }
        if let Some(pd) = a.prefer_downbeats {
            payload.insert("prefer_downbeats".into(), json!(pd));
        }
        if let Some(lim) = opt_bounded(a.limit_ms, 0.0, 5000.0, "max shift (ms)")? {
            payload.insert("limit_ms".into(), json!(lim));
        }
        if let Some(dm) = opt_bounded(a.dialogue_margin_ms, 0.0, 2000.0, "dialogue margin (ms)")? {
            payload.insert("dialogue_margin_ms".into(), json!(dm));
        }
        if let Some(ss) = opt_bounded(a.shortest_shot, 0.0, 60.0, "shortest shot")? {
            payload.insert("shortest_shot".into(), json!(ss));
        }
        if let Some(bpb) = a.beats_per_bar {
            if !(2..=12).contains(&bpb) {
                return Err("Choose between 2 and 12 beats per bar.".into());
            }
            payload.insert("beats_per_bar".into(), json!(bpb));
        }
        let prot = validate_ranges(a.protected.as_ref(), 2_000, "dialogue")?;
        if !prot.is_empty() {
            payload.insert("protected".into(), Value::Array(prot));
        }

        let (_, tmp_folder, tmp_hold) = super::fresh(root)?;
        let outcome = (|| -> StudioResult<Value> {
            let raw = go(root, &tmp_folder, "align", &Value::Object(payload)).map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            let work = tmp_folder.join("work");
            let folders: [&Path; 1] = [&work];
            let changes: Vec<Value> = raw["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .take(2_000)
                .filter(|c| c.is_object())
                .map(|c| {
                    let reason = c["reason"]
                        .as_str()
                        .map(|s| clean_opt(s, &folders))
                        .filter(|s| !s.is_empty());
                    json!({
                        "index": c["index"].as_u64().unwrap_or(0),
                        "id": c["id"].as_str().unwrap_or(""),
                        "before": finite_num(&c["before"]),
                        "after": finite_num(&c["after"]),
                        "shift_ms": finite_num(&c["shift_ms"]),
                        "moved": c["moved"] == true,
                        "reason": reason,
                        "beat": finite_num(&c["beat"]),
                        "downbeat": c["downbeat"] == true,
                        "off_beat_ms": finite_num(&c["off_beat_ms"]),
                    })
                })
                .collect();
            Ok(json!({
                "limit_ms": finite_num(&raw["limit_ms"]),
                "snap_to": raw["snap_to"].as_str().unwrap_or("beats"),
                "changes": changes,
                "moved": raw["moved"].as_u64().unwrap_or(0),
                "on_beat": raw["on_beat"].as_u64().unwrap_or(0),
                "left_alone": raw["left_alone"].as_u64().unwrap_or(0),
                "downbeats_guessed": raw["downbeats_guessed"] == true,
                "protected_ranges": raw["protected_ranges"].as_u64().unwrap_or(0),
            }))
        })();
        let _ = super::discard(&tmp_folder, tmp_hold);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio_about() -> About {
        About {
            title: "Groove.wav".into(),
            video: false,
            audio: true,
            seconds: 24.0,
            ..About::default()
        }
    }

    #[test]
    fn retime_settings_enforce_bounds_audio_and_reject_paths() {
        assert!(retime_settings(&json!({"seconds": 16}), &About { audio: false, ..audio_about() }).is_err());
        assert!(retime_settings(&json!({"seconds": 2}), &audio_about()).is_err());
        assert!(retime_settings(&json!({"seconds": 16, "file": "C:\\evil.wav"}), &audio_about()).is_err());
        assert!(retime_settings(&json!({"seconds": 16, "beats_job_id": "../bad"}), &audio_about()).is_err());
        assert!(retime_settings(&json!({"seconds": 16, "max_speed_change_percent": 9.0}), &audio_about()).is_err());
        let good = retime_settings(
            &json!({
                "seconds": 16.0,
                "beats_job_id": "00000000-0000-0000-0000-000000000001",
                "whole_phrases_only": true,
                "max_speed_change_percent": 0.5,
                "tolerance_seconds": 0.5,
                "crossfade_ms": 60,
                "avoid": [{"start": 4.0, "end": 8.0}]
            }),
            &audio_about(),
        )
        .unwrap();
        assert_eq!(good["seconds"], 16.0);
        assert_eq!(good["whole_phrases_only"], true);
    }

    #[test]
    fn retime_result_stages_wav_idempotently_and_strips_paths() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let files = dir.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(work.join("music.wav"), b"RIFF0000WAVEfmt ").unwrap();
        let raw = json!({
            "preset": "retime",
            "file": "C:\\Secret\\Groove.wav",
            "output": work.join("music.wav"),
            "source_seconds": 24.0,
            "target_seconds": 16.0,
            "seconds": 16.0,
            "length_error_seconds": 0.0,
            "speed_change_percent": 0.0,
            "sections": [{"source_start": 0.0, "source_end": 8.0, "first_bar": 1, "bars": 4, "then": "leaves out", "then_bars": 4, "whole_phrases": true}],
            "joins": [{"at": 8.0, "source_from": 8.0, "source_to": 16.0, "beat_error_ms": 0.4, "beat_measured_from": "sound"}],
            "largest_beat_error_ms": 0.4,
            "largest_join_jump": 0.1,
            "ordinary_bar_jump": {"usual": 0.08, "largest": 0.15},
            "whole_phrases": true,
            "beats": [0.0, 0.5, 1.0, 1.5],
            "downbeats": [0.0, 2.0],
            "downbeats_guessed": false,
            "ending_kept": true,
            "clean": true,
            "peak": 0.85,
            "notes": ["Check join 1 at C:\\Secret\\Groove.wav", ""],
        });
        let first = retime_result(&raw, &audio_about(), &files).unwrap();
        let second = retime_result(&raw, &audio_about(), &files).unwrap();
        assert_eq!(first["files"][0]["name"], OUTPUT_FILE);
        assert_eq!(first["files"][0]["sha256"], second["files"][0]["sha256"]);
        assert!(files.join(OUTPUT_FILE).is_file());
        let dump = first.to_string();
        assert!(!dump.contains("Secret") && !dump.contains("stopped without saying why"));
        assert_eq!(first["notes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn align_fps_and_beats_validation() {
        assert_eq!(validate_fps_str("30000/1001").unwrap(), "30000/1001");
        assert!(validate_fps_str("0").is_err());
        assert!(validate_fps_str("fast").is_err());
        assert!(validate_beat_list(&json!([0.0, 0.5, 1.0]), 2, 10, "beats").is_ok());
        assert!(validate_beat_list(&json!([1.0, 0.5]), 2, 10, "beats").is_err());
        assert!(validate_beat_list(&json!([0.5]), 2, 10, "beats").is_err());
    }
}
