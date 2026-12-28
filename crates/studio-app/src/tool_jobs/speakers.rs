//! Offline speaker diarization, turn corrections, naming, and exports via `media-speakers`.
//! Keeps `speakers.json` private inside each job's `files/` directory (never returned in
//! `result["files"]` or served by `look`/`save`), strips every filesystem path, injects
//! `project` and `engine: "built-in"` strictly on the backend, and enforces explicit
//! confirmation when naming speakers.
use super::{
    again, claim, discard, fresh, is_link, run, speech, store,
    tools::{explain, About, Takes, UNREADABLE},
    Desk, Record, Status, GONE, PATIENCE,
};
use crate::{movie::handoff, programs, StudioResult};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
};
use uuid::Uuid;

pub(crate) const TOOL: &str = "find-speakers";
pub(crate) const SPEAKERS_FILE: &str = "speakers.json";
const PROGRAM: &str = "media-speakers";
const MB: u64 = 1024 * 1024;
const SUB_LIMITS: run::Limits = run::Limits {
    memory: 4096 * MB,
    processes: 12,
    output: 256 * MB,
    reserve: 512 * MB,
    idle: 600.,
};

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

pub(super) fn need(_asked: &Value, _about: &About) -> u64 {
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

fn finite_num(value: &Value) -> Value {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .map_or(Value::Null, |n| json!(n))
}

fn validate_uuid(id: &str, what: &str) -> StudioResult<()> {
    Uuid::parse_str(id).map_err(|_| format!("Choose a valid {what}."))?;
    Ok(())
}

fn validate_token(raw: &str, what: &str) -> StudioResult<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 32 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(format!("Choose a valid {what}."));
    }
    Ok(s.to_owned())
}

fn not_link(path: &Path) -> StudioResult<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(crate::linked_media::LINKED.into());
    }
    Ok(())
}

fn plain_abs_path(path: &Path) -> StudioResult<String> {
    let text = path.to_str().ok_or("This speakers file path cannot be read.")?;
    Ok(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

fn checked_speakers_path(job_folder: &Path) -> StudioResult<PathBuf> {
    not_link(job_folder)?;
    let files_dir = job_folder.join("files");
    not_link(&files_dir)?;
    let path = files_dir.join(SPEAKERS_FILE);
    not_link(&path)?;
    let files_real = files_dir
        .canonicalize()
        .map_err(|_| "The speakers file is no longer available.")?;
    let path_real = path
        .canonicalize()
        .map_err(|_| "The speakers file is no longer available.")?;
    if path_real.parent() != Some(files_real.as_path()) || !path_real.is_file() {
        return Err("The speakers file is no longer available.".into());
    }
    Ok(path_real)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiarizeAsked {
    #[serde(default)]
    track: u8,
    people: Option<u8>,
    least_people: Option<u8>,
    most_people: Option<u8>,
    #[serde(default = "default_true")]
    overlap: bool,
    pause: Option<f64>,
    join: Option<f64>,
    previous_job_id: Option<String>,
    words_job_id: Option<String>,
}

pub(super) fn settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.audio {
        return Err("This clip has no sound to find speakers in.".into());
    }
    let s: DiarizeAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the speaker settings and try again.")?;
    if s.track > 63 {
        return Err("Choose a valid audio track.".into());
    }
    if s.people.is_some() && (s.least_people.is_some() || s.most_people.is_some()) {
        return Err("Choose either an exact number of people or a range.".into());
    }
    if let Some(p) = s.people {
        if !(1..=6).contains(&p) {
            return Err("Choose between 1 and 6 people.".into());
        }
    }
    if let Some(lo) = s.least_people {
        if !(1..=6).contains(&lo) {
            return Err("Choose between 1 and 6 people.".into());
        }
    }
    if let Some(hi) = s.most_people {
        if !(1..=6).contains(&hi) {
            return Err("Choose between 1 and 6 people.".into());
        }
    }
    if let (Some(lo), Some(hi)) = (s.least_people, s.most_people) {
        if lo > hi {
            return Err("Minimum people cannot exceed maximum people.".into());
        }
    }
    opt_bounded(s.pause, 0.0, 3.0, "pause length")?;
    opt_bounded(s.join, 0.3, 3.0, "join sensitivity")?;
    if let Some(ref id) = s.previous_job_id {
        validate_uuid(id, "earlier speakers job")?;
    }
    if let Some(ref id) = s.words_job_id {
        validate_uuid(id, "transcript job")?;
    }
    let mut out = Map::new();
    out.insert("track".into(), json!(s.track));
    if let Some(p) = s.people {
        out.insert("people".into(), json!(p));
    }
    if let Some(lo) = s.least_people {
        out.insert("least_people".into(), json!(lo));
    }
    if let Some(hi) = s.most_people {
        out.insert("most_people".into(), json!(hi));
    }
    out.insert("overlap".into(), json!(s.overlap));
    if let Some(p) = s.pause {
        out.insert("pause".into(), json!(p));
    }
    if let Some(j) = s.join {
        out.insert("join".into(), json!(j));
    }
    if let Some(id) = s.previous_job_id {
        out.insert("previous_job_id".into(), json!(id));
    }
    if let Some(id) = s.words_job_id {
        out.insert("words_job_id".into(), json!(id));
    }
    Ok(Value::Object(out))
}

fn resolve_previous(
    jobs_dir: &Path,
    id: &str,
    project: &str,
    subject: &str,
    source: &Value,
) -> StudioResult<String> {
    validate_uuid(id, "earlier speakers job")?;
    not_link(jobs_dir)?;
    let job_dir = jobs_dir.join(id);
    not_link(&job_dir)?;
    let jobs_real = jobs_dir
        .canonicalize()
        .map_err(|_| "The earlier speakers result is no longer available.")?;
    let job_real = job_dir
        .canonicalize()
        .map_err(|_| "The earlier speakers result is no longer available.")?;
    if job_real.parent() != Some(jobs_real.as_path()) || !job_real.is_dir() {
        return Err("The earlier speakers result is no longer available.".into());
    }
    if !super::verified_speakers_job(&job_dir, project, subject, source) {
        return Err("Choose a finished speakers result for this clip in this project.".into());
    }
    plain_abs_path(&checked_speakers_path(&job_dir)?)
}

fn resolve_words(
    jobs_dir: &Path,
    id: &str,
    project: &str,
    subject: &str,
    source: &Value,
    title: &str,
    track: u64,
) -> StudioResult<Vec<Value>> {
    validate_uuid(id, "transcript job")?;
    not_link(jobs_dir)?;
    let job_dir = jobs_dir.join(id);
    not_link(&job_dir)?;
    let jobs_real = jobs_dir
        .canonicalize()
        .map_err(|_| "The transcript is no longer available.")?;
    let job_real = job_dir
        .canonicalize()
        .map_err(|_| "The transcript is no longer available.")?;
    if job_real.parent() != Some(jobs_real.as_path()) || !job_real.is_dir() {
        return Err("The transcript is no longer available.".into());
    }
    let Some(heard) = super::read(&job_dir) else {
        return Err("The transcript is no longer available.".into());
    };
    if heard.project != project
        || heard.tool != speech::TOOL
        || heard.status != Status::Done
        || !heard.of_same(subject, source, title)
        || speech::track(&heard.asked) != track
    {
        return Err("Choose a finished transcript for this clip and audio track.".into());
    }
    let edits = speech::Edits::of(&heard.edits)?;
    let raw_words = heard.result["words"].as_array().ok_or(UNREADABLE)?;
    let mut rows: Vec<(f64, Value)> = Vec::with_capacity(raw_words.len() + edits.add.len());
    for (i, w) in raw_words.iter().enumerate() {
        let (Some(text), Some(start), Some(end)) =
            (w[0].as_str(), w[1].as_f64(), w[2].as_f64())
        else {
            return Err(UNREADABLE.into());
        };
        let final_text = edits
            .fix
            .get(&i)
            .map_or(text.trim(), |t| t.trim());
        if final_text.is_empty() || !start.is_finite() || !end.is_finite() || end < start || start < 0.0 {
            continue;
        }
        rows.push((start, json!({"text": final_text, "start": start, "end": end})));
    }
    for (start, end, text) in edits.add {
        let trimmed = text.trim();
        if trimmed.is_empty() || !start.is_finite() || !end.is_finite() || end < start || start < 0.0 {
            continue;
        }
        rows.push((start, json!({"text": trimmed, "start": start, "end": end})));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(rows.into_iter().map(|(_, v)| v).collect())
}

pub(super) fn prepare_diarize(
    folder: &Path,
    record: &Record,
    settings: &mut Value,
) -> StudioResult<()> {
    let obj = settings.as_object_mut().ok_or(UNREADABLE)?;
    obj.insert("project".into(), json!(record.project));
    obj.insert("engine".into(), json!("built-in"));
    let jobs_dir = folder
        .parent()
        .ok_or("The Studio library is unavailable.")?;
    let track = obj.get("track").and_then(Value::as_u64).unwrap_or(0);
    if let Some(id_val) = obj.remove("previous_job_id") {
        let id = id_val
            .as_str()
            .ok_or("Choose a valid earlier speakers job.")?;
        let path = resolve_previous(
            jobs_dir,
            id,
            &record.project,
            &record.subject,
            &record.source,
        )?;
        obj.insert("previous".into(), json!(path));
    }
    if let Some(id_val) = obj.remove("words_job_id") {
        let id = id_val
            .as_str()
            .ok_or("Choose a valid transcript job.")?;
        let words = resolve_words(
            jobs_dir,
            id,
            &record.project,
            &record.subject,
            &record.source,
            &record.about.title,
            track,
        )?;
        if !words.is_empty() {
            obj.insert("words".into(), json!(words));
        }
    }
    Ok(())
}

fn stage_speakers_file(work: &Path, files: &Path) -> StudioResult<()> {
    not_link(work)?;
    not_link(files)?;
    let src = work.join(SPEAKERS_FILE);
    let dest = files.join(SPEAKERS_FILE);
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
                .map_err(|_| "Studio could not save the speakers file safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    not_link(&dest)?;
    let files_real = files.canonicalize().map_err(|_| UNREADABLE)?;
    let dest_real = dest.canonicalize().map_err(|_| UNREADABLE)?;
    if dest_real.parent() != Some(files_real.as_path()) || !dest_real.is_file() {
        return Err(UNREADABLE.into());
    }
    let bytes = {
        let file = File::options()
            .write(true)
            .open(&dest)
            .map_err(|_| "Studio could not save the speakers file safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the speakers file safely.")?;
        file.metadata()
            .map_err(|_| "Studio could not save the speakers file safely.")?
            .len()
    };
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    Ok(())
}

fn sanitize_summary(raw: &Value, folders: &[&Path], prior: Option<&Value>) -> StudioResult<Value> {
    let analysis = raw["analysis"].as_str().ok_or(UNREADABLE)?;
    let revision = raw["revision"].as_u64().ok_or(UNREADABLE)?;
    let duration = raw["duration"]
        .as_f64()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .ok_or(UNREADABLE)?;

    let engine = if raw["engine"].is_object() {
        json!({
            "name": raw["engine"]["name"].as_str().map_or("built-in", |s| s),
            "trained_model": raw["engine"]["trained_model"] == true,
        })
    } else {
        json!({"name": "built-in", "trained_model": false})
    };

    let speakers: Vec<Value> = raw["speakers"]
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter(|s| s.is_object())
        .map(|s| {
            let id = s["id"].as_str().unwrap_or("");
            let name = s["name"].as_str().map(|n| run::plain(n, folders));
            let label = s["label"].as_str().map_or_else(
                || name.clone().unwrap_or_else(|| format!("Speaker {id}")),
                |l| run::plain(l, folders),
            );
            json!({
                "id": id,
                "name": name,
                "label": label,
                "seconds": finite_num(&s["seconds"]),
                "turns": s["turns"].as_u64().unwrap_or(0),
            })
        })
        .collect();

    let turns: Vec<Value> = raw["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .take(10_000)
        .filter(|t| t.is_object())
        .map(|t| {
            let by = if t["by"] == "person" { "person" } else { "program" };
            json!({
                "id": t["id"].as_str().unwrap_or(""),
                "speaker": t["speaker"].as_str().unwrap_or(""),
                "start": finite_num(&t["start"]),
                "end": finite_num(&t["end"]),
                "uncertainty": finite_num(&t["uncertainty"]),
                "overlap": finite_num(&t["overlap"]),
                "by": by,
                "check": t["check"] == true,
            })
        })
        .collect();

    let voices = if let Some(arr) = raw["voices"].as_array() {
        arr.iter()
            .take(64)
            .filter(|v| v.is_object())
            .map(|v| {
                json!({
                    "a": v["a"].as_str().unwrap_or(""),
                    "b": v["b"].as_str().unwrap_or(""),
                    "alike": v["alike"] == true,
                })
            })
            .collect::<Vec<_>>()
    } else {
        prior
            .and_then(|p| p["voices"].as_array())
            .cloned()
            .unwrap_or_default()
    };

    let speech_over_bg = if !raw["speech_over_background_db"].is_null() {
        finite_num(&raw["speech_over_background_db"])
    } else {
        prior
            .map(|p| p["speech_over_background_db"].clone())
            .unwrap_or(Value::Null)
    };

    let rel = &raw["reliability"];
    let level = rel["level"]
        .as_str()
        .filter(|l| ["clear", "mixed", "poor"].contains(l))
        .unwrap_or("mixed");
    let reasons: Vec<String> = rel["reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(Value::as_str)
        .map(|s| run::plain(s, folders))
        .collect();
    let note = rel["note"]
        .as_str()
        .map(|s| run::plain(s, folders))
        .unwrap_or_default();

    Ok(json!({
        "analysis": run::plain(analysis, folders),
        "revision": revision,
        "duration": duration,
        "engine": engine,
        "speakers": speakers,
        "turns": turns,
        "words": raw["words"].as_u64().unwrap_or(0),
        "words_without_speaker": raw["words_without_speaker"].as_u64().unwrap_or(0),
        "voices": voices,
        "speech_over_background_db": speech_over_bg,
        "reliability": {
            "level": level,
            "reasons": reasons,
            "note": note,
        },
        "review_required": raw["review_required"].as_bool().unwrap_or(true),
    }))
}

pub(super) fn result(raw: &Value, _about: &About, files: &Path) -> StudioResult<Value> {
    let work = files
        .parent()
        .map(|p| p.join("work"))
        .unwrap_or_else(|| files.to_path_buf());
    let folders: [&Path; 2] = [&work, files];
    let file_name = raw["speakers_file"]
        .as_str()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .ok_or(UNREADABLE)?;
    if file_name != SPEAKERS_FILE {
        return Err(UNREADABLE.into());
    }
    stage_speakers_file(&work, files)?;
    sanitize_summary(raw, &folders, None)
}

#[derive(Deserialize)]
#[serde(tag = "change", rename_all = "lowercase", deny_unknown_fields)]
enum ChangeSpec {
    Name {
        speaker: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        confirmed: bool,
    },
    Move {
        turns: Vec<String>,
        to: String,
    },
    Join {
        speaker: String,
        into: String,
    },
    Split {
        turn: String,
        at: f64,
    },
    Times {
        turn: String,
        start: f64,
        end: f64,
    },
    Add {
        speaker: String,
        start: f64,
        end: f64,
    },
    Remove {
        turns: Vec<String>,
    },
    Confirm {
        turns: Vec<String>,
    },
}

fn validate_change(raw: &Value) -> StudioResult<Value> {
    let spec: ChangeSpec = serde_json::from_value(raw.clone())
        .map_err(|_| "Check the speaker change and try again.")?;
    Ok(match spec {
        ChangeSpec::Name {
            speaker,
            name,
            confirmed,
        } => {
            let speaker = validate_token(&speaker, "speaker")?;
            match name {
                None => json!({"change": "name", "speaker": speaker, "name": null}),
                Some(n) => {
                    let trimmed = n.trim();
                    if trimmed.is_empty()
                        || trimmed.chars().count() > 80
                        || trimmed.chars().any(char::is_control)
                    {
                        return Err("A speaker name needs 1 to 80 characters on one line.".into());
                    }
                    if !confirmed {
                        return Err(format!(
                            "Confirm that speaker {speaker} is {trimmed} before using that name."
                        ));
                    }
                    json!({"change": "name", "speaker": speaker, "name": trimmed, "confirmed": true})
                }
            }
        }
        ChangeSpec::Move { turns, to } => {
            if turns.is_empty() || turns.len() > 200 {
                return Err("Choose between 1 and 200 turns to move.".into());
            }
            let turns: Vec<String> = turns
                .iter()
                .map(|t| validate_token(t, "turn"))
                .collect::<StudioResult<_>>()?;
            let to = validate_token(&to, "target speaker")?;
            json!({"change": "move", "turns": turns, "to": to})
        }
        ChangeSpec::Join { speaker, into } => {
            let speaker = validate_token(&speaker, "speaker")?;
            let into = validate_token(&into, "target speaker")?;
            if speaker == into {
                return Err("Choose two different speakers to join.".into());
            }
            json!({"change": "join", "speaker": speaker, "into": into})
        }
        ChangeSpec::Split { turn, at } => {
            let turn = validate_token(&turn, "turn")?;
            bounded(at, 0.0, 86400.0, "split time")?;
            json!({"change": "split", "turn": turn, "at": at})
        }
        ChangeSpec::Times { turn, start, end } => {
            let turn = validate_token(&turn, "turn")?;
            bounded(start, 0.0, 86400.0, "start time")?;
            bounded(end, 0.0, 86400.0, "end time")?;
            if end - start < 0.05 {
                return Err("A turn must be at least 0.05 seconds long.".into());
            }
            json!({"change": "times", "turn": turn, "start": start, "end": end})
        }
        ChangeSpec::Add {
            speaker,
            start,
            end,
        } => {
            let speaker = validate_token(&speaker, "speaker")?;
            bounded(start, 0.0, 86400.0, "start time")?;
            bounded(end, 0.0, 86400.0, "end time")?;
            if end - start < 0.05 {
                return Err("A turn must be at least 0.05 seconds long.".into());
            }
            json!({"change": "add", "speaker": speaker, "start": start, "end": end})
        }
        ChangeSpec::Remove { turns } => {
            if turns.is_empty() || turns.len() > 200 {
                return Err("Choose between 1 and 200 turns to remove.".into());
            }
            let turns: Vec<String> = turns
                .iter()
                .map(|t| validate_token(t, "turn"))
                .collect::<StudioResult<_>>()?;
            json!({"change": "remove", "turns": turns})
        }
        ChangeSpec::Confirm { turns } => {
            if turns.is_empty() || turns.len() > 200 {
                return Err("Choose between 1 and 200 turns to confirm.".into());
            }
            let turns: Vec<String> = turns
                .iter()
                .map(|t| validate_token(t, "turn"))
                .collect::<StudioResult<_>>()?;
            json!({"change": "confirm", "turns": turns})
        }
    })
}

fn scrub_changed(value: &Value, folders: &[&Path]) -> Vec<Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .map(|entry| {
            let mut out = Map::new();
            if let Some(obj) = entry.as_object() {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        out.insert(k.clone(), json!(run::plain(s, folders)));
                    } else {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
            Value::Object(out)
        })
        .collect()
}

fn scrub_match_items(value: Option<&Value>, folders: &[&Path]) -> Vec<Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(500)
        .filter(|m| m.is_object())
        .map(|m| {
            json!({
                "turn": m["turn"].as_str().unwrap_or(""),
                "speaker": m["speaker"].as_str().unwrap_or(""),
                "start": finite_num(&m["start"]),
                "end": finite_num(&m["end"]),
                "alike": finite_num(&m["alike"]),
                "text": m["text"].as_str().map_or(String::new(), |t| run::plain(t, folders)),
            })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditAsked {
    id: String,
    analysis: String,
    revision: u32,
    changes: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatchAsked {
    id: String,
    turn: String,
    to: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ExportFormat {
    Text,
    Table,
    Rttm,
    Words,
    Captions,
}

impl ExportFormat {
    fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Table => "table",
            Self::Rttm => "rttm",
            Self::Words => "words",
            Self::Captions => "captions",
        }
    }
    fn file_name(self) -> &'static str {
        match self {
            Self::Text => "speakers.txt",
            Self::Table => "speakers.csv",
            Self::Rttm => "speakers.rttm",
            Self::Words => "speaker-words.json",
            Self::Captions => "speakers.vtt",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportAsked {
    id: String,
    format: ExportFormat,
}

impl Desk {
    fn speakers_job(&self, root: &Path, project: &str, id: &str) -> StudioResult<(PathBuf, Record)> {
        validate_uuid(id, "speakers job")?;
        let mut shelf = self.shelf(root)?;
        let job = shelf.job(&json!(id), project)?;
        if job.record.tool != TOOL || job.record.status != Status::Done {
            return Err("Choose a finished speakers result first.".into());
        }
        Ok((job.folder.clone(), job.record.clone()))
    }

    pub(super) fn edit_speakers(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: EditAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Check the speaker edit request and try again.")?;
        if a.changes.is_empty() || a.changes.len() > 64 {
            return Err("Make between 1 and 64 changes at a time.".into());
        }
        let analysis = validate_token(&a.analysis, "analysis")?;
        let changes: Vec<Value> = a
            .changes
            .iter()
            .map(validate_change)
            .collect::<StudioResult<_>>()?;

        let (folder, _) = self.speakers_job(root, project, &a.id)?;
        let hold = again(PATIENCE, || claim(&folder).map_err(|e| (true, e)))?;
        let mut record = super::read(&folder).ok_or(GONE)?;
        if record.project != project || record.tool != TOOL || record.status != Status::Done {
            return Err("Choose a finished speakers result first.".into());
        }
        let speakers_path = checked_speakers_path(&folder)?;
        let payload = json!({
            "project": record.project,
            "speakers_file": plain_abs_path(&speakers_path)?,
            "analysis": analysis,
            "revision": a.revision,
            "changes": changes,
        });
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "edit-speakers", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            let work = tmp_folder.join("work");
            let next_file = work.join(SPEAKERS_FILE);
            if is_link(&next_file) || !next_file.is_file() {
                return Err(UNREADABLE.into());
            }
            let bytes = fs::read(&next_file).map_err(|_| UNREADABLE)?;
            if bytes.is_empty() || serde_json::from_slice::<Value>(&bytes).is_err() {
                return Err(UNREADABLE.into());
            }
            let files_dir = folder.join("files");
            let folders: [&Path; 2] = [&work, &files_dir];
            let summary = sanitize_summary(&raw, &folders, Some(&record.result))?;
            let changed = scrub_changed(&raw["changed"], &folders);
            let joined_turns = raw["joined_turns"].as_array().cloned().unwrap_or_default();
            crate::productions::replace(&speakers_path, &bytes)
                .map_err(|_| "Studio could not update the speakers file safely.")?;
            record.result = summary;
            store(&folder, &record, PATIENCE)?;
            drop(hold);
            let mut shelf = self.shelf(root)?;
            let job = shelf.job(&json!(a.id), project)?;
            job.record = record;
            Ok(json!({
                "job": job.view(),
                "changed": changed,
                "joined_turns": joined_turns,
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn match_speakers(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: MatchAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Choose a turn and speaker to match.")?;
        let turn = validate_token(&a.turn, "turn")?;
        let to = validate_token(&a.to, "target speaker")?;
        let (folder, record) = self.speakers_job(root, project, &a.id)?;
        let source = handoff::linked(&record.source)?;
        let speakers_path = checked_speakers_path(&folder)?;
        let payload = json!({
            "project": record.project,
            "speakers_file": plain_abs_path(&speakers_path)?,
            "turn": turn,
            "to": to,
        });
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "match-turns", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            source.verify()?;
            let work = tmp_folder.join("work");
            let files_dir = folder.join("files");
            let folders: [&Path; 2] = [&work, &files_dir];
            let not_compared: Vec<String> = raw["not_compared"]
                .as_array()
                .into_iter()
                .flatten()
                .take(200)
                .filter_map(Value::as_str)
                .map(|s| run::plain(s, &folders))
                .collect();
            let change = validate_change(&raw["change"])?;
            Ok(json!({
                "analysis": raw["analysis"].as_str().map(|s| run::plain(s, &folders)).unwrap_or_default(),
                "revision": raw["revision"].as_u64().unwrap_or(0),
                "turn": scrub_match_items(Some(&json!([raw["turn"]])), &folders).into_iter().next().unwrap_or(Value::Null),
                "to": to,
                "matches": scrub_match_items(raw.get("matches"), &folders),
                "unsure": scrub_match_items(raw.get("unsure"), &folders),
                "not_compared": not_compared,
                "seconds": finite_num(&raw["seconds"]),
                "change": change,
            }))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        outcome
    }

    pub(super) fn export_speakers(
        &self,
        root: &Path,
        project: &str,
        args: &Value,
        owner: usize,
        go: RunSub,
    ) -> StudioResult<Value> {
        let a: ExportAsked = serde_json::from_value(args.clone())
            .map_err(|_| "Choose a speaker export format.")?;
        let (folder, record) = self.speakers_job(root, project, &a.id)?;
        let speakers_path = checked_speakers_path(&folder)?;
        let payload = json!({
            "project": record.project,
            "speakers_file": plain_abs_path(&speakers_path)?,
            "formats": [a.format.as_str()],
        });
        let (_, tmp_folder, tmp_hold) = fresh(root)?;
        let run_res = go(root, &tmp_folder, "export-speakers", &payload);
        let outcome = (|| -> StudioResult<Value> {
            let _raw = run_res.map_err(|why| match why {
                run::Stopped::Failed(msg) => explain(Takes::Clip, &msg).text,
                _ => "Cancelled. Nothing was changed.".into(),
            })?;
            let work = tmp_folder.join("work");
            not_link(&work)?;
            let made = work.join(a.format.file_name());
            not_link(&made)?;
            let work_real = work.canonicalize().map_err(|_| UNREADABLE)?;
            let made_real = made.canonicalize().map_err(|_| UNREADABLE)?;
            if made_real.parent() != Some(work_real.as_path()) || !made_real.is_file() {
                return Err(UNREADABLE.into());
            }
            let len = fs::metadata(&made_real).map_err(|_| UNREADABLE)?.len();
            if len == 0 {
                return Err(UNREADABLE.into());
            }
            let mut hash = Sha256::new();
            let mut reader = File::open(&made_real).map_err(|_| UNREADABLE)?;
            std::io::copy(&mut reader, &mut hash).map_err(|_| UNREADABLE)?;
            let sha256 = format!("{:x}", hash.finalize());
            handoff::save_copy(owner, &made_real, Some(&sha256))
        })();
        let _ = discard(&tmp_folder, tmp_hold);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio_about() -> About {
        About {
            title: "Interview.mp4".into(),
            video: true,
            audio: true,
            ..About::default()
        }
    }

    #[test]
    fn diarize_settings_enforce_bounds_and_reject_private_keys() {
        assert!(settings(
            &json!({}),
            &About {
                title: "Silent.mp4".into(),
                video: true,
                audio: false,
                ..About::default()
            }
        )
        .is_err());

        let id = Uuid::new_v4().to_string();
        let ok = settings(
            &json!({
                "track": 0,
                "people": 2,
                "overlap": true,
                "pause": 0.4,
                "join": 1.0,
                "previous_job_id": id,
                "words_job_id": id
            }),
            &audio_about(),
        )
        .unwrap();
        assert_eq!(ok["people"], 2);
        assert_eq!(ok["previous_job_id"], id);

        for bad in [
            json!({"engine": "program"}),
            json!({"project": "other"}),
            json!({"file": "C:/a.wav"}),
            json!({"previous": "C:/speakers.json"}),
            json!({"transcript": "C:/words.json"}),
            json!({"words": []}),
            json!({"people": 2, "least_people": 1}),
            json!({"people": 7}),
            json!({"least_people": 4, "most_people": 2}),
            json!({"pause": 5.0}),
            json!({"join": 0.1}),
            json!({"track": 64}),
            json!({"previous_job_id": "../evil"}),
        ] {
            assert!(settings(&bad, &audio_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn change_validation_enforces_confirmation_and_schema() {
        assert!(validate_change(&json!({"change": "name", "speaker": "A", "name": "Maya"})).is_err());
        assert_eq!(
            validate_change(&json!({"change": "name", "speaker": "A", "name": "Maya", "confirmed": true})).unwrap(),
            json!({"change": "name", "speaker": "A", "name": "Maya", "confirmed": true})
        );
        assert!(validate_change(&json!({"change": "name", "speaker": "A", "name": null})).is_ok());
        assert!(validate_change(&json!({"change": "move", "turns": ["t0001"], "to": "new"})).is_ok());
        assert!(validate_change(&json!({"change": "join", "speaker": "A", "into": "A"})).is_err());
        assert!(validate_change(&json!({"change": "times", "turn": "t0001", "start": 2.0, "end": 2.01})).is_err());
        assert!(validate_change(&json!({"change": "move", "turns": ["t0001"], "to": "B", "extra": 1})).is_err());
        assert!(validate_change(&json!({"change": "delete", "turns": ["t0001"]})).is_err());
    }

    #[test]
    fn diarize_result_stages_privately_and_strips_paths() {
        let d = tempfile::tempdir().unwrap();
        let work = d.path().join("work");
        let files = d.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        fs::write(work.join(SPEAKERS_FILE), b"{\"format\":\"producer-speakers-1\"}").unwrap();

        let raw = json!({
            "preset": "diarize",
            "speakers_file": work.join(SPEAKERS_FILE),
            "project": "proj-1",
            "analysis": "abcdef0123456789",
            "revision": 1,
            "source": r"C:\Users\Jo\Interview.mp4",
            "duration": 18.5,
            "engine": {"name": "built-in", "trained_model": false},
            "speakers": [{"id": "A", "name": null, "label": "Speaker A", "seconds": 9.0, "turns": 2}],
            "turns": [{"id": "t0001", "speaker": "A", "start": 0.5, "end": 5.0, "uncertainty": 0.1, "overlap": 0.0, "by": "program", "check": false}],
            "words": 0,
            "words_without_speaker": 0,
            "voices": [{"a": "A", "b": "B", "alike": false}],
            "speech_over_background_db": 22.0,
            "reliability": {
                "level": "clear",
                "reasons": [r"Look at C:\Users\Jo\Interview.mp4"],
                "note": "Found without a trained voice model."
            },
            "review_required": true
        });
        let r1 = result(&raw, &audio_about(), &files).unwrap();
        let text = r1.to_string();
        assert!(!text.contains("Jo") && !text.contains("speakers.json") && !text.contains("Interview.mp4"));
        assert!(r1.get("files").is_none());
        assert!(files.join(SPEAKERS_FILE).is_file());
        // Idempotent recovery.
        let r2 = result(&raw, &audio_about(), &files).unwrap();
        assert_eq!(r1, r2);

        // Reject bogus filename.
        let bad = json!({
            "speakers_file": work.join("evil.json"),
            "analysis": "abcdef0123456789", "revision": 1, "duration": 1.0
        });
        assert!(result(&bad, &audio_about(), &files).is_err());
    }
}
