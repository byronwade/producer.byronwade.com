//! Offline voice cleanup (noise, hum, echo) and multi-track mix assistant.
//! Runs `media-voice` in a private job folder, stages safe SHA-256-verified WAV
//! outputs into `files/`, and strips every filesystem path from settings and results.
use super::{
    run,
    tools::{explain, About, Takes, UNREADABLE},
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

pub(crate) const CLEANUP: &str = "voice-cleanup";
pub(crate) const MIX: &str = "voice-mix";
pub(crate) const MAX_MIX_TRACKS: usize = 16;

pub(crate) fn takes_sources(tool_id: &str) -> bool {
    tool_id == MIX
}

pub(super) fn need(_asked: &Value, _about: &About) -> u64 {
    64 * 1024 * 1024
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

pub(super) fn safe_id(s: &str) -> bool {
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

fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn finite_num(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite()).map(round3)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomTone {
    start: f64,
    end: f64,
}

fn default_amount() -> f64 {
    0.6
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CleanupAsked {
    #[serde(default)]
    audio_track: u8,
    #[serde(default = "default_amount")]
    amount: f64,
    noise: Option<f64>,
    hum: Option<f64>,
    echo: Option<f64>,
    echo_decay: Option<f64>,
    room_tone: Option<RoomTone>,
    #[serde(default)]
    removed: bool,
}

pub(super) fn cleanup_settings(asked: &Value, about: &About) -> StudioResult<Value> {
    if !about.audio {
        return Err("This clip has no sound to clean.".into());
    }
    let c: CleanupAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the voice cleanup settings and try again.")?;
    if c.audio_track > 63 {
        return Err("Choose a valid audio track.".into());
    }
    bounded(c.amount, 0.0, 1.0, "strength")?;
    opt_bounded(c.noise, 0.0, 1.0, "noise strength")?;
    opt_bounded(c.hum, 0.0, 1.0, "hum strength")?;
    opt_bounded(c.echo, 0.0, 1.0, "echo strength")?;
    opt_bounded(c.echo_decay, 0.1, 5.0, "echo decay")?;
    if let Some(rt) = &c.room_tone {
        bounded(rt.start, 0.0, 86400.0, "room tone start")?;
        bounded(rt.end, 0.0, 86400.0, "room tone end")?;
        if rt.end - rt.start < 0.2 - 1e-6 {
            return Err("Mark at least 0.2 seconds of room tone.".into());
        }
    }
    let mut out = Map::new();
    out.insert("audio_track".into(), json!(c.audio_track));
    out.insert("amount".into(), json!(c.amount));
    if let Some(n) = c.noise {
        out.insert("noise".into(), json!(n));
    }
    if let Some(h) = c.hum {
        out.insert("hum".into(), json!(h));
    }
    if let Some(e) = c.echo {
        out.insert("echo".into(), json!(e));
    }
    if let Some(d) = c.echo_decay {
        out.insert("echo_decay".into(), json!(d));
    }
    if let Some(rt) = &c.room_tone {
        out.insert("room_tone".into(), json!({"start": rt.start, "end": rt.end}));
    }
    out.insert("removed".into(), json!(c.removed));
    Ok(Value::Object(out))
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum MixRole {
    Voice,
    Music,
    Effects,
}
impl MixRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Music => "music",
            Self::Effects => "effects",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Channels {
    Both,
    Left,
    Right,
    Mixed,
}
impl Channels {
    fn as_str(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Left => "left",
            Self::Right => "right",
            Self::Mixed => "mixed",
        }
    }
}
fn default_channels() -> Channels {
    Channels::Both
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum EqBand {
    HighPass { hz: f64 },
    Peak { hz: f64, q: f64, db: f64 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DuckInput {
    depth_db: f64,
    lookahead_ms: Option<f64>,
    attack_ms: Option<f64>,
    hold_ms: Option<f64>,
    release_ms: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MixTrackInput {
    asset_id: String,
    role: MixRole,
    name: Option<String>,
    #[serde(default)]
    audio_track: u8,
    #[serde(default)]
    start: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditedTrack {
    asset_id: String,
    name: String,
    role: MixRole,
    #[serde(default)]
    audio_track: u8,
    #[serde(default)]
    start: f64,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    gain_db: f64,
    #[serde(default)]
    balance_db: f64,
    #[serde(default = "default_channels")]
    channels: Channels,
    #[serde(default)]
    eq: Vec<EqBand>,
    #[serde(default)]
    duck: Option<DuckInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditedMaster {
    target_lufs: f64,
    true_peak: f64,
    #[serde(default)]
    gain_db: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditedMixPlan {
    version: u32,
    tracks: Vec<EditedTrack>,
    #[serde(default)]
    speech: Vec<[f64; 2]>,
    master: EditedMaster,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MixAsked {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    stems: bool,
    tracks: Option<Vec<MixTrackInput>>,
    voice_lead_db: Option<f64>,
    music_rest_db: Option<f64>,
    ducking: Option<bool>,
    eq: Option<bool>,
    target_lufs: Option<f64>,
    true_peak: Option<f64>,
    settings: Option<EditedMixPlan>,
}

pub(super) fn mix_settings(asked: &Value, _about: &About) -> StudioResult<Value> {
    let m: MixAsked = serde_json::from_value(asked.clone())
        .map_err(|_| "Check the mix assistant settings and try again.")?;
    if let Some(title) = &m.title {
        if clean_text(title, 80).is_empty() {
            return Err("Choose a valid mix title.".into());
        }
    }
    let mut out = Map::new();
    out.insert("preview".into(), json!(true));
    out.insert("stems".into(), json!(m.stems));
    match (m.tracks, m.settings) {
        (Some(tracks), None) => {
            if tracks.is_empty() || tracks.len() > MAX_MIX_TRACKS {
                return Err(format!("Choose 1 to {MAX_MIX_TRACKS} tracks to mix.").into());
            }
            opt_bounded(m.voice_lead_db, 3.0, 30.0, "voice lead")?;
            opt_bounded(m.music_rest_db, 0.0, 30.0, "music rest level")?;
            opt_bounded(m.target_lufs, -31.0, -9.0, "target loudness")?;
            opt_bounded(m.true_peak, -9.0, -0.5, "true peak limit")?;
            let mut list = Vec::with_capacity(tracks.len());
            for t in tracks {
                if !safe_id(&t.asset_id) {
                    return Err("Choose a valid track source.".into());
                }
                if t.audio_track > 63 {
                    return Err("Choose a valid audio track.".into());
                }
                bounded(t.start, 0.0, 86400.0, "track start time")?;
                let mut item = Map::new();
                item.insert("asset_id".into(), json!(t.asset_id));
                item.insert("role".into(), json!(t.role.as_str()));
                if let Some(name) = t.name {
                    let clean = clean_text(&name, 100);
                    if clean.is_empty() {
                        return Err("Each track needs a name.".into());
                    }
                    item.insert("name".into(), json!(clean));
                }
                item.insert("audio_track".into(), json!(t.audio_track));
                item.insert("start".into(), json!(t.start));
                list.push(Value::Object(item));
            }
            out.insert("tracks".into(), Value::Array(list));
            if let Some(v) = m.voice_lead_db {
                out.insert("voice_lead_db".into(), json!(v));
            }
            if let Some(v) = m.music_rest_db {
                out.insert("music_rest_db".into(), json!(v));
            }
            if let Some(v) = m.ducking {
                out.insert("ducking".into(), json!(v));
            }
            if let Some(v) = m.eq {
                out.insert("eq".into(), json!(v));
            }
            if let Some(v) = m.target_lufs {
                out.insert("target_lufs".into(), json!(v));
            }
            if let Some(v) = m.true_peak {
                out.insert("true_peak".into(), json!(v));
            }
            Ok(Value::Object(out))
        }
        (None, Some(plan)) => {
            if m.voice_lead_db.is_some()
                || m.music_rest_db.is_some()
                || m.ducking.is_some()
                || m.eq.is_some()
                || m.target_lufs.is_some()
                || m.true_peak.is_some()
            {
                return Err("Send tracks for a new proposal, or edited settings to preview.".into());
            }
            if plan.version != 1 {
                return Err("These mix settings are not supported.".into());
            }
            if plan.tracks.is_empty() || plan.tracks.len() > MAX_MIX_TRACKS {
                return Err(format!("Keep 1 to {MAX_MIX_TRACKS} tracks in the mix.").into());
            }
            if plan.speech.len() > 10_000 {
                return Err("Too many speech ranges in this mix.".into());
            }
            let mut prev_end = 0.0;
            for &[from, to] in &plan.speech {
                if !from.is_finite() || !to.is_finite() || from < prev_end || to <= from {
                    return Err("Each speech range must stay in order without overlap.".into());
                }
                prev_end = to;
            }
            bounded(plan.master.target_lufs, -31.0, -9.0, "target loudness")?;
            bounded(plan.master.true_peak, -9.0, -0.5, "true peak limit")?;
            opt_bounded(plan.master.gain_db, -60.0, 40.0, "master gain")?;
            let mut tracks = Vec::with_capacity(plan.tracks.len());
            for t in plan.tracks {
                if !safe_id(&t.asset_id) {
                    return Err("Choose a valid track source.".into());
                }
                let clean_name = clean_text(&t.name, 100);
                if clean_name.is_empty() {
                    return Err("Each track needs a name.".into());
                }
                if t.audio_track > 63 {
                    return Err("Choose a valid audio track.".into());
                }
                bounded(t.start, 0.0, 86400.0, "track start time")?;
                bounded(t.gain_db, -60.0, 30.0, "track gain")?;
                bounded(t.balance_db, -24.0, 24.0, "track balance")?;
                if t.eq.len() > 12 {
                    return Err("Keep up to 12 EQ bands per track.".into());
                }
                let mut eq = Vec::with_capacity(t.eq.len());
                for b in t.eq {
                    match b {
                        EqBand::HighPass { hz } => {
                            bounded(hz, 20.0, 20000.0, "EQ frequency")?;
                            eq.push(json!({"type": "high_pass", "hz": hz}));
                        }
                        EqBand::Peak { hz, q, db } => {
                            bounded(hz, 20.0, 20000.0, "EQ frequency")?;
                            bounded(q, 0.1, 10.0, "EQ width")?;
                            bounded(db, -12.0, 12.0, "EQ gain")?;
                            eq.push(json!({"type": "peak", "hz": hz, "q": q, "db": db}));
                        }
                    }
                }
                let duck = match t.duck {
                    None => Value::Null,
                    Some(d) => {
                        bounded(d.depth_db, 0.0, 40.0, "ducking depth")?;
                        opt_bounded(d.lookahead_ms, 0.0, 1000.0, "ducking lookahead")?;
                        opt_bounded(d.attack_ms, 5.0, 5000.0, "ducking attack")?;
                        opt_bounded(d.hold_ms, 0.0, 5000.0, "ducking hold")?;
                        opt_bounded(d.release_ms, 5.0, 10000.0, "ducking release")?;
                        let mut obj = Map::new();
                        obj.insert("depth_db".into(), json!(d.depth_db));
                        if let Some(v) = d.lookahead_ms {
                            obj.insert("lookahead_ms".into(), json!(v));
                        }
                        if let Some(v) = d.attack_ms {
                            obj.insert("attack_ms".into(), json!(v));
                        }
                        if let Some(v) = d.hold_ms {
                            obj.insert("hold_ms".into(), json!(v));
                        }
                        if let Some(v) = d.release_ms {
                            obj.insert("release_ms".into(), json!(v));
                        }
                        Value::Object(obj)
                    }
                };
                tracks.push(json!({
                    "asset_id": t.asset_id,
                    "name": clean_name,
                    "role": t.role.as_str(),
                    "audio_track": t.audio_track,
                    "start": t.start,
                    "mute": t.mute,
                    "gain_db": t.gain_db,
                    "balance_db": t.balance_db,
                    "channels": t.channels.as_str(),
                    "eq": eq,
                    "duck": duck,
                }));
            }
            if tracks.iter().all(|t| t["mute"] == true) {
                return Err("Every track is muted, so there is nothing to mix.".into());
            }
            let speech: Vec<Value> = plan.speech.iter().map(|s| json!([s[0], s[1]])).collect();
            out.insert(
                "settings".into(),
                json!({
                    "version": 1,
                    "tracks": tracks,
                    "speech": speech,
                    "master": {
                        "target_lufs": plan.master.target_lufs,
                        "true_peak": plan.master.true_peak,
                        "gain_db": plan.master.gain_db,
                    },
                }),
            );
            Ok(Value::Object(out))
        }
        _ => Err("Send tracks for a new proposal, or edited settings to preview.".into()),
    }
}

fn mix_tracks_slice(asked: &Value) -> Option<&[Value]> {
    asked
        .get("tracks")
        .and_then(Value::as_array)
        .or_else(|| asked.get("settings")?.get("tracks")?.as_array())
        .map(Vec::as_slice)
}

pub(crate) fn validate_mix_sources(
    asked: &Value,
    sources: &[(String, handoff::Source)],
) -> StudioResult<()> {
    let tracks = mix_tracks_slice(asked).ok_or("Choose 1 to 16 tracks to mix.")?;
    let ids: HashSet<&str> = sources.iter().map(|(id, _)| id.as_str()).collect();
    for track in tracks {
        let id = track["asset_id"]
            .as_str()
            .filter(|s| safe_id(s))
            .ok_or("Choose a valid track source.")?;
        if !ids.contains(id) {
            return Err("One of the mix tracks is not linked in Studio.".into());
        }
    }
    Ok(())
}

/// Replace `asset_id` on every mix track with the verified local source path right before launch.
pub(crate) fn prepare_mix(
    settings: &mut Value,
    sources: &[(String, handoff::Source)],
) -> StudioResult<()> {
    let tracks = if let Some(list) = settings.get_mut("tracks").and_then(Value::as_array_mut) {
        list
    } else if let Some(list) = settings
        .get_mut("settings")
        .and_then(|s| s.get_mut("tracks"))
        .and_then(Value::as_array_mut)
    {
        list
    } else {
        return Err("Choose 1 to 16 tracks to mix.".into());
    };
    // Resolve every track source before mutating `settings` so a failure leaves it untouched.
    let mut resolved = Vec::with_capacity(tracks.len());
    for track in tracks.iter() {
        let obj = track.as_object().ok_or("Check the mix tracks.")?;
        let id = obj
            .get("asset_id")
            .and_then(Value::as_str)
            .ok_or("One of the mix tracks is missing its source.")?;
        let (_, source) = sources
            .iter()
            .find(|(k, _)| k == id)
            .ok_or("One of the mix tracks is not linked in Studio.")?;
        resolved.push(source.path().to_path_buf());
    }
    for (track, path) in tracks.iter_mut().zip(resolved) {
        let obj = track.as_object_mut().ok_or("Check the mix tracks.")?;
        obj.remove("asset_id");
        obj.insert("file".into(), json!(path));
    }
    Ok(())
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
        if fs::rename(&src, &dest).is_err() {
            fs::copy(&src, &dest)
                .map_err(|_| "Studio could not save the generated sound safely.")?;
            let _ = fs::remove_file(&src);
        }
    }
    let owned = super::tools::owned(files, dest_name)?;
    let bytes = {
        let file = File::options()
            .write(true)
            .open(&owned)
            .map_err(|_| "Studio could not save the generated sound safely.")?;
        file.sync_all()
            .map_err(|_| "Studio could not save the generated sound safely.")?;
        file.metadata()
            .map_err(|_| "Studio could not save the generated sound safely.")?
            .len()
    };
    if bytes == 0 {
        return Err(UNREADABLE.into());
    }
    let mut hash = Sha256::new();
    let mut reader = File::open(&owned)
        .map_err(|_| "Studio could not verify the generated sound.")?;
    std::io::copy(&mut reader, &mut hash)
        .map_err(|_| "Studio could not verify the generated sound.")?;
    let sha256 = format!("{:x}", hash.finalize());
    Ok(json!({
        "name": dest_name,
        "role": role,
        "label": label,
        "bytes": bytes,
        "sha256": sha256,
    }))
}

fn scrub_string_list(value: Option<&Value>, folders: &[&Path]) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(Value::as_str)
        .map(|s| run::plain(s, folders))
        .collect()
}

fn sanitize_found(raw: &Value) -> Value {
    let f = &raw["found"];
    if !f.is_object() {
        return Value::Null;
    }
    let hum = if f["hum"].is_object() {
        let h = &f["hum"];
        let harmonics: Vec<u64> = h["harmonics"]
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(Value::as_u64)
            .collect();
        json!({
            "hz": finite_num(&h["hz"]),
            "harmonics": harmonics,
            "strongest_db_above_noise": finite_num(&h["strongest_db_above_noise"]),
        })
    } else {
        Value::Null
    };
    json!({
        "voice_db": finite_num(&f["voice_db"]),
        "noise_db": finite_num(&f["noise_db"]),
        "voice_to_noise_db": finite_num(&f["voice_to_noise_db"]),
        "steady_noise": f["steady_noise"].as_bool(),
        "noise_spread_db": finite_num(&f["noise_spread_db"]),
        "digital_silence": finite_num(&f["digital_silence"]),
        "hum": hum,
        "steady_tone_hz": finite_num(&f["steady_tone_hz"]),
        "may_be_music": f["may_be_music"].as_bool(),
        "echo_decay_seconds": finite_num(&f["echo_decay_seconds"]),
    })
}

fn sanitize_applied(raw: &Value) -> Value {
    let a = &raw["applied"];
    if !a.is_object() {
        return Value::Null;
    }
    json!({
        "noise": finite_num(&a["noise"]).unwrap_or(0.0),
        "hum": finite_num(&a["hum"]).unwrap_or(0.0),
        "echo": finite_num(&a["echo"]).unwrap_or(0.0),
        "echo_decay_seconds": finite_num(&a["echo_decay_seconds"]),
    })
}

fn sanitize_measured(raw: &Value) -> Value {
    let m = &raw["measured"];
    if !m.is_object() {
        return Value::Null;
    }
    json!({
        "pause_level_change_db": finite_num(&m["pause_level_change_db"]),
        "voice_level_change_db": finite_num(&m["voice_level_change_db"]),
        "voice_change_db": finite_num(&m["voice_change_db"]),
        "voice_change_limit_db": finite_num(&m["voice_change_limit_db"]),
        "echo_decay_seconds_after": finite_num(&m["echo_decay_seconds_after"]),
        "notes_taken": finite_num(&m["notes_taken"]),
    })
}

pub(super) fn cleanup_result(raw: &Value, about: &About, files: &Path) -> StudioResult<Value> {
    if !raw.is_object() {
        return Err(UNREADABLE.into());
    }
    if let Some(err) = raw["error"].as_str().filter(|s| !s.is_empty()) {
        return Err(explain(Takes::Clip, err).text);
    }
    let verdict = raw["verdict"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "bypassed" | "nothing found" | "not cleaned" | "cleaned" | "possible loss"
            )
        })
        .ok_or(UNREADABLE)?;
    let recommend = raw["recommend"]
        .as_str()
        .filter(|s| matches!(*s, "original" | "listen"))
        .ok_or(UNREADABLE)?;
    let sample_rate = raw["sample_rate"].as_u64().filter(|r| *r > 0).ok_or(UNREADABLE)?;
    let channels = raw["channels"].as_u64().filter(|c| *c > 0 && *c <= 8).ok_or(UNREADABLE)?;
    let duration = raw["duration"]
        .as_f64()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(round3)
        .ok_or(UNREADABLE)?;

    let work = files.with_file_name("work");
    let folders = [work.as_path(), files];
    let slug = safe_slug(&about.title, "voice");
    let mut staged = vec![stage_wav(
        &work,
        files,
        "cleaned.wav",
        &format!("{slug}-cleaned.wav"),
        "cleaned",
        "Cleaned audio",
    )?];

    let comparison = if raw["comparison"].is_object() {
        let c = &raw["comparison"];
        for (src_name, role, label) in [
            ("comparison-original.wav", "original", "Original clip"),
            ("comparison-cleaned.wav", "preview", "Cleaned clip"),
            ("comparison-taken-out.wav", "taken_out", "Taken out"),
        ] {
            staged.push(stage_wav(&work, files, src_name, src_name, role, label)?);
        }
        let places: Vec<Value> = c["places"]
            .as_array()
            .into_iter()
            .flatten()
            .take(12)
            .filter_map(|p| {
                let kind = p["kind"].as_str().filter(|k| {
                    matches!(*k, "tone" | "pulse" | "change" | "whole")
                })?;
                Some(json!({
                    "start": finite_num(&p["start"])?,
                    "end": finite_num(&p["end"])?,
                    "at": finite_num(&p["at"])?,
                    "kind": kind,
                    "reason": run::plain(p["reason"].as_str().unwrap_or(""), &folders),
                }))
            })
            .collect();
        let g = &c["gain_db"];
        json!({
            "seconds": finite_num(&c["seconds"]),
            "gain_db": {
                "original": finite_num(&g["original"]),
                "cleaned": finite_num(&g["cleaned"]),
                "taken_out": finite_num(&g["taken_out"]),
            },
            "places": places,
        })
    } else {
        Value::Null
    };

    if raw["removed"].is_string() {
        staged.push(stage_wav(
            &work,
            files,
            "removed.wav",
            &format!("{slug}-removed.wav"),
            "removed",
            "Removed audio",
        )?);
    }

    let next_step = if raw["next_step"].is_object() {
        let ns = &raw["next_step"];
        let needs: Vec<String> = ns["needs"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter_map(Value::as_str)
            .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .map(str::to_owned)
            .collect();
        json!({
            "needs": needs,
            "message": run::plain(ns["message"].as_str().unwrap_or(""), &folders),
        })
    } else {
        Value::Null
    };

    let message = raw["message"]
        .as_str()
        .map(|s| run::plain(s, &folders))
        .ok_or(UNREADABLE)?;

    Ok(json!({
        "files": staged,
        "verdict": verdict,
        "recommend": recommend,
        "message": message,
        "next_step": next_step,
        "warnings": scrub_string_list(raw.get("warnings"), &folders),
        "found": sanitize_found(raw),
        "applied": sanitize_applied(raw),
        "measured": sanitize_measured(raw),
        "comparison": comparison,
        "sample_rate": sample_rate,
        "channels": channels,
        "duration": duration,
    }))
}

fn sanitize_stand(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    json!({
        "lufs": finite_num(&v["lufs"]),
        "true_peak": finite_num(&v["true_peak"]),
        "voice_over_rest_db": finite_num(&v["voice_over_rest_db"]),
        "voice_over_rest_worst_tenth_db": finite_num(&v["voice_over_rest_worst_tenth_db"]),
        "speech_at_risk": finite_num(&v["speech_at_risk"]),
        "voice_lufs": finite_num(&v["voice_lufs"]),
        "rest_in_speech_lufs": finite_num(&v["rest_in_speech_lufs"]),
        "rest_between_lufs": finite_num(&v["rest_between_lufs"]),
        "right_minus_left_db": finite_num(&v["right_minus_left_db"]),
    })
}

fn sanitize_plan_settings(raw: &Value, folders: &[&Path]) -> StudioResult<Value> {
    let s = &raw["settings"];
    let tracks_in = s["tracks"].as_array().filter(|t| !t.is_empty()).ok_or(UNREADABLE)?;
    let mut tracks = Vec::with_capacity(tracks_in.len());
    for t in tracks_in.iter().take(MAX_MIX_TRACKS) {
        let role = t["role"]
            .as_str()
            .filter(|r| matches!(*r, "voice" | "music" | "effects"))
            .ok_or(UNREADABLE)?;
        let channels = t["channels"]
            .as_str()
            .filter(|c| matches!(*c, "both" | "left" | "right" | "mixed"))
            .unwrap_or("both");
        let eq: Vec<Value> = t["eq"]
            .as_array()
            .into_iter()
            .flatten()
            .take(12)
            .filter_map(|b| match b["type"].as_str()? {
                "high_pass" => Some(json!({"type": "high_pass", "hz": finite_num(&b["hz"])?})),
                "peak" => Some(json!({
                    "type": "peak",
                    "hz": finite_num(&b["hz"])?,
                    "q": finite_num(&b["q"])?,
                    "db": finite_num(&b["db"])?,
                })),
                _ => None,
            })
            .collect();
        let duck = if t["duck"].is_object() {
            let d = &t["duck"];
            json!({
                "depth_db": finite_num(&d["depth_db"]),
                "lookahead_ms": finite_num(&d["lookahead_ms"]),
                "attack_ms": finite_num(&d["attack_ms"]),
                "hold_ms": finite_num(&d["hold_ms"]),
                "release_ms": finite_num(&d["release_ms"]),
            })
        } else {
            Value::Null
        };
        tracks.push(json!({
            "name": run::plain(t["name"].as_str().unwrap_or("Track"), folders),
            "role": role,
            "audio_track": t["audio_track"].as_u64().unwrap_or(0).min(63),
            "start": finite_num(&t["start"]).unwrap_or(0.0),
            "mute": t["mute"].as_bool().unwrap_or(false),
            "gain_db": finite_num(&t["gain_db"]).unwrap_or(0.0),
            "balance_db": finite_num(&t["balance_db"]).unwrap_or(0.0),
            "channels": channels,
            "eq": eq,
            "duck": duck,
        }));
    }
    let speech: Vec<Value> = s["speech"]
        .as_array()
        .into_iter()
        .flatten()
        .take(10_000)
        .filter_map(|pair| Some(json!([finite_num(&pair[0])?, finite_num(&pair[1])?])))
        .collect();
    let master = &s["master"];
    Ok(json!({
        "version": 1,
        "tracks": tracks,
        "speech": speech,
        "master": {
            "target_lufs": finite_num(&master["target_lufs"]).ok_or(UNREADABLE)?,
            "true_peak": finite_num(&master["true_peak"]).ok_or(UNREADABLE)?,
            "gain_db": finite_num(&master["gain_db"]),
        },
    }))
}

pub(super) fn mix_result(raw: &Value, about: &About, files: &Path) -> StudioResult<Value> {
    if !raw.is_object() {
        return Err(UNREADABLE.into());
    }
    if let Some(err) = raw["error"].as_str().filter(|s| !s.is_empty()) {
        return Err(explain(Takes::Clip, err).text);
    }
    let duration = raw["duration"]
        .as_f64()
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(round3)
        .ok_or(UNREADABLE)?;

    let work = files.with_file_name("work");
    let folders = [work.as_path(), files];
    let slug = safe_slug(&about.title, "movie");
    let mut staged = vec![
        stage_wav(
            &work,
            files,
            "preview.wav",
            &format!("{slug}-mix.wav"),
            "mix",
            "Proposed mix",
        )?,
        stage_wav(
            &work,
            files,
            "before.wav",
            "mix-before.wav",
            "before",
            "Original mix",
        )?,
    ];

    if let Some(stems) = raw["stems"].as_array() {
        let mut seen = HashSet::new();
        for entry in stems.iter().take(6) {
            let Some(base) = entry
                .as_str()
                .and_then(|p| Path::new(p).file_name())
                .and_then(|n| n.to_str())
            else {
                continue;
            };
            let (role, label) = match base {
                "stem-voice.wav" => ("stem_voice", "Voice stem"),
                "stem-music.wav" => ("stem_music", "Music stem"),
                "stem-effects.wav" => ("stem_effects", "Effects stem"),
                _ => continue,
            };
            if seen.insert(base) && (work.join(base).is_file() || files.join(base).is_file()) {
                staged.push(stage_wav(&work, files, base, base, role, label)?);
            }
        }
    }

    let settings = sanitize_plan_settings(raw, &folders)?;
    let automation: Vec<Value> = raw["automation"]
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_MIX_TRACKS)
        .filter_map(|line| {
            let points: Vec<Value> = line["points"]
                .as_array()
                .into_iter()
                .flatten()
                .take(4096)
                .filter_map(|p| Some(json!([finite_num(&p[0])?, finite_num(&p[1])?])))
                .collect();
            Some(json!({
                "index": line["index"].as_u64()?,
                "track": run::plain(line["track"].as_str().unwrap_or("Track"), &folders),
                "points": points,
            }))
        })
        .collect();
    let m = &raw["master"];
    let master = json!({
        "gain_db": finite_num(&m["gain_db"]),
        "on_target": m["on_target"].as_bool(),
        "limiter_deepest_db": finite_num(&m["limiter_deepest_db"]),
        "limiter_busy_share": finite_num(&m["limiter_busy_share"]),
    });
    let bp = &raw["before_preview"];
    let before_preview = if bp.is_object() {
        json!({
            "lufs": finite_num(&bp["lufs"]),
            "gain_db": finite_num(&bp["gain_db"]),
        })
    } else {
        Value::Null
    };

    Ok(json!({
        "files": staged,
        "settings": settings,
        "automation": automation,
        "notes": scrub_string_list(raw.get("notes"), &folders),
        "warnings": scrub_string_list(raw.get("warnings"), &folders),
        "before": sanitize_stand(&raw["before"]),
        "after": sanitize_stand(&raw["after"]),
        "master": master,
        "before_preview": before_preview,
        "duration": duration,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio_about() -> About {
        About {
            title: "Interview.wav".into(),
            video: false,
            audio: true,
            ..About::default()
        }
    }

    fn silent_about() -> About {
        About {
            title: "Plate.mp4".into(),
            video: true,
            audio: false,
            ..About::default()
        }
    }

    #[test]
    fn cleanup_settings_enforce_bounds_audio_and_no_paths() {
        let good = cleanup_settings(
            &json!({
                "audio_track": 1,
                "amount": 0.75,
                "noise": 0.5,
                "hum": 0.0,
                "echo": 0.4,
                "echo_decay": 0.8,
                "room_tone": {"start": 1.0, "end": 1.2},
                "removed": true,
            }),
            &audio_about(),
        )
        .unwrap();
        assert_eq!(good["audio_track"], 1);
        assert_eq!(good["amount"], 0.75);
        assert_eq!(good["removed"], true);
        assert!(good.get("file").is_none());

        let auto = cleanup_settings(&json!({}), &audio_about()).unwrap();
        assert_eq!(auto["amount"], 0.6);
        assert!(auto.get("noise").is_none() && auto.get("hum").is_none() && auto.get("echo").is_none());

        assert!(cleanup_settings(&json!({}), &silent_about()).is_err());
        for bad in [
            json!({"file": "C:/secret.wav"}),
            json!({"destination": "C:/out"}),
            json!({"audio_track": 64}),
            json!({"amount": 1.2}),
            json!({"noise": -0.1}),
            json!({"echo_decay": 0.05}),
            json!({"room_tone": {"start": 1.0, "end": 1.19}}),
            json!({"room_tone": {"start": -1.0, "end": 1.0}}),
            json!({"bypass": true}),
        ] {
            assert!(cleanup_settings(&bad, &audio_about()).is_err(), "{bad}");
        }
    }

    #[test]
    fn mix_settings_enforce_mutual_exclusion_and_prepare_injects_paths() {
        let propose = mix_settings(
            &json!({
                "title": "Episode 1",
                "stems": true,
                "tracks": [
                    {"asset_id": "a1", "role": "voice", "name": "Host", "audio_track": 0, "start": 0.0},
                    {"asset_id": "a2", "role": "music", "start": 1.5}
                ],
                "voice_lead_db": 14.0,
                "music_rest_db": 8.0,
                "ducking": true,
                "eq": true,
                "target_lufs": -16.0,
                "true_peak": -1.5,
            }),
            &audio_about(),
        )
        .unwrap();
        assert_eq!(propose["preview"], true);
        assert_eq!(propose["stems"], true);
        assert!(propose.get("title").is_none());
        assert_eq!(propose["tracks"][0]["asset_id"], "a1");

        let edited = mix_settings(
            &json!({
                "stems": false,
                "settings": {
                    "version": 1,
                    "tracks": [
                        {"asset_id": "a1", "name": "Host", "role": "voice", "audio_track": 0, "start": 0.0, "mute": false, "gain_db": 1.5, "balance_db": -2.0, "channels": "left", "eq": [{"type": "high_pass", "hz": 75.0}, {"type": "peak", "hz": 3200.0, "q": 0.8, "db": 2.0}], "duck": null},
                        {"asset_id": "a2", "name": "Bed", "role": "music", "audio_track": 0, "start": 0.0, "mute": false, "gain_db": -12.0, "balance_db": 0.0, "channels": "both", "eq": [], "duck": {"depth_db": 6.0}}
                    ],
                    "speech": [[0.5, 2.0], [3.0, 5.0]],
                    "master": {"target_lufs": -14.0, "true_peak": -1.0, "gain_db": null}
                }
            }),
            &audio_about(),
        )
        .unwrap();
        assert_eq!(edited["settings"]["master"]["target_lufs"], -14.0);

        for bad in [
            json!({}),
            json!({"tracks": [], "target_lufs": -16.0}),
            json!({"tracks": [{"asset_id": "../bad", "role": "voice"}]}),
            json!({"tracks": [{"asset_id": "a1", "role": "voice", "file": "C:/x.wav"}]}),
            json!({"tracks": [{"asset_id": "a1", "role": "voice"}], "settings": {"version": 1, "tracks": [{"asset_id": "a1", "name": "A", "role": "voice"}], "master": {"target_lufs": -16.0, "true_peak": -1.5}}}),
            json!({"settings": {"version": 2, "tracks": [{"asset_id": "a1", "name": "A", "role": "voice"}], "master": {"target_lufs": -16.0, "true_peak": -1.5}}}),
            json!({"settings": {"version": 1, "tracks": [{"asset_id": "a1", "name": "A", "role": "voice"}], "speech": [[4.0, 6.0], [5.0, 7.0]], "master": {"target_lufs": -16.0, "true_peak": -1.5}}}),
            json!({"settings": {"version": 1, "tracks": [{"asset_id": "a1", "name": "A", "role": "voice", "mute": true}], "master": {"target_lufs": -16.0, "true_peak": -1.5}}}),
            json!({"settings": {"version": 1, "tracks": [{"asset_id": "a1", "name": "A", "role": "voice"}], "master": {"target_lufs": -3.0, "true_peak": -1.5}}}),
            json!({"tracks": [{"asset_id": "a1", "role": "voice"}], "target_lufs": -16.0, "file": "C:/a.wav"}),
        ] {
            assert!(mix_settings(&bad, &audio_about()).is_err(), "{bad}");
        }

        // prepare_mix rejects missing source IDs before replacing asset_id with file path.
        let mut copy = propose.clone();
        assert!(prepare_mix(&mut copy, &[]).is_err());
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("v.wav");
        let f2 = dir.path().join("m.wav");
        fs::write(&f1, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
        fs::write(&f2, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
        let s1 = handoff::linked(&json!({
            "id": "a1",
            "path": f1,
            "grant": crate::phase6::protect(&format!("producer.movie.media/1\n{}", f1.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"))).unwrap()
        })).unwrap();
        let s2 = handoff::linked(&json!({
            "id": "a2",
            "path": f2,
            "grant": crate::phase6::protect(&format!("producer.movie.media/1\n{}", f2.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"))).unwrap()
        })).unwrap();
        let sources = vec![("a1".into(), s1), ("a2".into(), s2)];
        validate_mix_sources(&propose, &sources).unwrap();
        prepare_mix(&mut copy, &sources).unwrap();
        assert!(copy["tracks"][0].get("asset_id").is_none());
        assert!(copy["tracks"][0]["file"].as_str().unwrap().ends_with("v.wav"));
        assert!(copy["tracks"][1]["file"].as_str().unwrap().ends_with("m.wav"));
    }

    #[test]
    fn cleanup_and_mix_results_stage_wavs_strip_paths_and_recover_idempotently() {
        let d = tempfile::tempdir().unwrap();
        let work = d.path().join("work");
        let files = d.path().join("files");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&files).unwrap();
        for name in [
            "cleaned.wav",
            "comparison-original.wav",
            "comparison-cleaned.wav",
            "comparison-taken-out.wav",
            "removed.wav",
        ] {
            fs::write(work.join(name), format!("wav-{name}")).unwrap();
        }
        let raw_clean = json!({
            "preset": "cleanup",
            "output": work.join("cleaned.wav"),
            "removed": work.join("removed.wav"),
            "verdict": "cleaned",
            "recommend": "listen",
            "message": r"In C:\Users\Jo\talk.wav, what was taken out is about 18 dB quieter.",
            "next_step": null,
            "warnings": [r"Saw level jump in C:\Users\Jo\talk.wav: listen."],
            "found": {"voice_db": -16.0, "noise_db": -40.0, "voice_to_noise_db": 24.0, "steady_noise": true, "hum": {"hz": 60.0, "harmonics": [1, 3], "strongest_db_above_noise": 12.0}, "may_be_music": false},
            "applied": {"noise": 0.6, "hum": 0.6, "echo": 0.0, "echo_decay_seconds": null},
            "measured": {"pause_level_change_db": -14.2, "voice_level_change_db": -0.3, "voice_change_db": 0.4, "voice_change_limit_db": 2.0, "notes_taken": 0.1},
            "comparison": {
                "files": {
                    "original": work.join("comparison-original.wav"),
                    "cleaned": work.join("comparison-cleaned.wav"),
                    "taken_out": work.join("comparison-taken-out.wav"),
                },
                "gain_db": {"original": 1.0, "cleaned": 1.0, "taken_out": 18.0},
                "seconds": 9.6,
                "places": [{"start": 0.0, "end": 3.0, "at": 0.0, "kind": "change", "reason": "Listen for anything you want to keep."}]
            },
            "sample_rate": 48000,
            "channels": 1,
            "duration": 12.5
        });
        let first = cleanup_result(&raw_clean, &audio_about(), &files).unwrap();
        let text = first.to_string();
        assert!(!text.contains("Jo") && !text.contains("talk.wav") && !text.contains("work"));
        assert_eq!(first["files"].as_array().unwrap().len(), 5);
        assert_eq!(first["files"][0]["name"], "Interview-cleaned.wav");
        assert!(first["files"][0]["sha256"].as_str().unwrap().len() == 64);
        assert!(first["comparison"].get("files").is_none());
        // Idempotent recovery: files already moved into files/.
        let second = cleanup_result(&raw_clean, &audio_about(), &files).unwrap();
        assert_eq!(first["files"], second["files"]);

        // Missing file must fail cleanly.
        assert!(cleanup_result(&json!({"verdict":"cleaned","recommend":"listen","message":"ok","sample_rate":48000,"channels":1,"duration":1.0}), &About { title: "Missing".into(), video: false, audio: true, ..About::default() }, &files).is_err());

        // Mix staging + stripping per-track `file`.
        for name in ["preview.wav", "before.wav", "stem-voice.wav", "stem-music.wav"] {
            fs::write(work.join(name), format!("mix-{name}")).unwrap();
        }
        let raw_mix = json!({
            "preset": "mix",
            "settings_file": work.join("settings.json"),
            "preview": work.join("preview.wav"),
            "before_preview": {"file": work.join("before.wav"), "lufs": -16.0, "gain_db": -2.0},
            "stems": [work.join("stem-voice.wav"), work.join("stem-music.wav"), work.join("evil.wav")],
            "settings": {
                "version": 1,
                "tracks": [
                    {"name": "Host", "role": "voice", "file": r"C:\Users\Jo\v.wav", "audio_track": 0, "start": 0.0, "mute": false, "gain_db": 0.0, "balance_db": 0.0, "channels": "both", "eq": [], "duck": null},
                    {"name": "Bed", "role": "music", "file": r"C:\Users\Jo\m.wav", "audio_track": 0, "start": 0.0, "mute": false, "gain_db": -8.0, "balance_db": 0.0, "channels": "both", "eq": [{"type": "peak", "hz": 2800.0, "q": 0.7, "db": -2.0}], "duck": {"depth_db": 5.0, "lookahead_ms": 60.0, "attack_ms": 150.0, "hold_ms": 350.0, "release_ms": 600.0}}
                ],
                "speech": [[0.5, 4.0]],
                "master": {"target_lufs": -16.0, "true_peak": -1.5, "gain_db": null}
            },
            "automation": [{"index": 1, "track": "Bed", "points": [[0.29, 0.0], [0.44, -5.0]]}],
            "notes": [r"Host in C:\Users\Jo\v.wav: ok."],
            "warnings": [],
            "before": {"lufs": -12.0, "true_peak": -0.5, "voice_over_rest_db": 4.0},
            "after": {"lufs": -16.0, "true_peak": -1.6, "voice_over_rest_db": 15.0},
            "master": {"gain_db": -1.2, "on_target": true, "limiter_deepest_db": 0.5, "limiter_busy_share": 0.0},
            "duration": 14.0
        });
        let mixed = mix_result(&raw_mix, &About { title: "My Show".into(), video: false, audio: true, ..About::default() }, &files).unwrap();
        let mtext = mixed.to_string();
        assert!(!mtext.contains("Jo") && !mtext.contains("evil.wav") && !mtext.contains("settings_file"));
        assert_eq!(mixed["files"].as_array().unwrap().len(), 4);
        assert_eq!(mixed["files"][0]["name"], "My-Show-mix.wav");
        assert!(mixed["settings"]["tracks"][0].get("file").is_none());
        assert!(mixed["before_preview"].get("file").is_none());
        assert_eq!(mixed["after"]["voice_over_rest_db"], 15.0);
    }
}
