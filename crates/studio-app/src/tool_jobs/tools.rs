//! Every tool Studio can run. A tool that is not in this list cannot start.
//! To add one, follow crates/CONNECTING.md.
use super::run::Limits;
use crate::StudioResult;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Takes {
    /// A file in the media library, named by its media ID and ticket.
    Clip,
    /// A finished export, named by its job ID.
    Export,
}
/// What Studio already knows about the source.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct About {
    pub title: String,
    pub video: bool,
    pub audio: bool,
    /// Only for an export Studio made itself. Zero or false when not known.
    #[serde(default)]
    pub seconds: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
    /// Studio always writes a sound track, so this comes from the timeline.
    #[serde(default)]
    pub silent: bool,
}
pub(crate) struct Tool {
    /// The only name the page can use.
    pub id: &'static str,
    pub program: &'static str,
    pub preset: &'static str,
    /// Shown until the program reports a stage of its own.
    pub stage: &'static str,
    pub takes: Takes,
    /// The name this program reads its source file from.
    pub source: &'static str,
    /// Gives the program a second private folder, as `destination`, for files the person keeps.
    pub makes_files: bool,
    pub limits: Limits,
    /// Check what the page asked for and build the program's settings from it.
    /// The source and the output folder are added later and cannot be set here.
    pub settings: fn(&Value, &About) -> StudioResult<Value>,
    /// Bytes this will probably write. Checked against the free space before it starts.
    pub need: fn(&Value, &About) -> u64,
    /// Turn the program's answer into plain words and safe file names.
    pub result: fn(&Value, &About, &Path) -> StudioResult<Value>,
}

const MB: u64 = 1024 * 1024;
const REPORT: Limits = Limits { memory: 4096 * MB, processes: 12, output: 64 * MB, reserve: 512 * MB, idle: 300. };
pub(crate) const TOOLS: &[Tool] = &[
    Tool {
        id: "shots", program: "media-tools", preset: "shots", stage: "Looking for cuts",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT, settings: nothing, need: little, result: shots,
    },
    Tool {
        id: "check", program: "media-tools", preset: "qc", stage: "Checking the whole file",
        takes: Takes::Export, source: "file", makes_files: false, limits: REPORT, settings: check, need: little, result: checked,
    },
    Tool {
        id: "versions", program: "media-deliver", preset: "deliver", stage: "Getting ready",
        takes: Takes::Export, source: "file", makes_files: true,
        limits: Limits { memory: 16384 * MB, processes: 24, output: 200 * 1024 * MB, reserve: 4096 * MB, idle: 300. },
        settings: versions, need: room, result: delivered,
    },
    Tool {
        id: super::speech::TOOL, program: "media-transcript", preset: "transcribe", stage: "Listening",
        takes: Takes::Clip, source: "source", makes_files: false,
        // It listens to two minutes at a time, and a slow computer says nothing in between.
        limits: Limits { memory: 16384 * MB, processes: 24, output: 512 * MB, reserve: 512 * MB, idle: 1800. },
        settings: super::speech::settings, need: little, result: super::speech::heard,
    },
    Tool {
        id: super::cut::PAUSES, program: "media-textedit", preset: "silence", stage: "Measuring the sound",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT,
        settings: super::cut::settings, need: little, result: super::cut::pauses,
    },
    Tool {
        id: super::color::AUTO, program: "media-color", preset: "auto_color", stage: "Measuring the picture",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT,
        settings: super::color::auto_settings, need: little, result: super::color::auto_result,
    },
    Tool {
        id: super::color::MATCH, program: "media-color", preset: "match_color", stage: "Matching the shots",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT,
        settings: super::color::match_settings, need: little, result: super::color::match_result,
    },
    Tool {
        id: super::color::LOOK, program: "media-color", preset: "look", stage: "Reading the look",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT,
        settings: super::color::look_settings, need: little, result: super::color::look_result,
    },
    Tool {
        id: super::voice::CLEANUP, program: "media-voice", preset: "cleanup", stage: "Cleaning the sound",
        takes: Takes::Clip, source: "file", makes_files: true,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 4096 * MB, reserve: 1024 * MB, idle: 300. },
        settings: super::voice::cleanup_settings, need: super::voice::need, result: super::voice::cleanup_result,
    },
    Tool {
        id: super::voice::MIX, program: "media-voice", preset: "mix", stage: "Balancing the mix",
        takes: Takes::Clip, source: "", makes_files: true,
        limits: Limits { memory: 4096 * MB, processes: 32, output: 4096 * MB, reserve: 1024 * MB, idle: 300. },
        settings: super::voice::mix_settings, need: super::voice::need, result: super::voice::mix_result,
    },
    Tool {
        id: super::sync::CAMERAS, program: "media-sync", preset: "sync", stage: "Syncing cameras",
        takes: Takes::Clip, source: "", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 24, output: 4096 * MB, reserve: 1024 * MB, idle: 300. },
        settings: super::sync::sync_settings, need: super::sync::sync_need, result: super::sync::sync_result,
    },
    Tool {
        id: super::sync::BEATS, program: "media-sync", preset: "beats", stage: "Finding the beat",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT,
        settings: super::sync::beats_settings, need: super::sync::beats_need, result: super::sync::beats_result,
    },
    Tool {
        id: super::steady::STABILIZE, program: "media-steady", preset: "stabilize", stage: "Stabilizing video",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 16384 * MB, reserve: 1024 * MB, idle: 600. },
        settings: super::steady::stabilize_settings, need: super::steady::stabilize_need, result: super::steady::stabilize_result,
    },
    Tool {
        id: super::steady::CHECK, program: "media-steady", preset: "take_check", stage: "Checking take",
        takes: Takes::Clip, source: "file", makes_files: false, limits: REPORT,
        settings: super::steady::check_settings, need: super::steady::check_need, result: super::steady::check_result,
    },
    Tool {
        id: super::reframe::TRACK, program: "media-reframe", preset: "track", stage: "Tracking subject",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 256 * MB, reserve: 512 * MB, idle: 600. },
        settings: super::reframe::track_settings, need: super::reframe::track_need, result: super::reframe::track_result,
    },
    Tool {
        id: super::reframe::REFRAME, program: "media-reframe", preset: "reframe", stage: "Reframing video",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 16384 * MB, reserve: 1024 * MB, idle: 600. },
        settings: super::reframe::reframe_settings, need: super::reframe::reframe_need, result: super::reframe::reframe_result,
    },
    Tool {
        id: super::speakers::TOOL, program: "media-speakers", preset: "diarize", stage: "Finding speakers",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 12, output: 256 * MB, reserve: 512 * MB, idle: 600. },
        settings: super::speakers::settings, need: super::speakers::need, result: super::speakers::result,
    },
    Tool {
        id: super::proxy::MAKE, program: "media-proxy", preset: "proxy-make", stage: "Making proxy",
        takes: Takes::Clip, source: "source", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 16384 * MB, reserve: 1024 * MB, idle: 900. },
        settings: super::proxy::make_settings, need: super::proxy::make_need, result: super::proxy::make_result,
    },
    Tool {
        id: super::thumbs::PICK, program: "media-thumbs", preset: "pick", stage: "Finding best frames",
        takes: Takes::Clip, source: "", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 1024 * MB, reserve: 512 * MB, idle: 600. },
        settings: super::thumbs::pick_settings, need: super::thumbs::pick_need, result: super::thumbs::pick_result,
    },
    Tool {
        id: super::thumbs::DESIGN, program: "media-thumbs", preset: "design", stage: "Designing thumbnails",
        takes: Takes::Clip, source: "", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 1024 * MB, reserve: 512 * MB, idle: 600. },
        settings: super::thumbs::design_settings, need: super::thumbs::design_need, result: super::thumbs::design_result,
    },
    Tool {
        id: super::music::RETIME, program: "media-music", preset: "retime", stage: "Fitting music to length",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 12, output: 1024 * MB, reserve: 512 * MB, idle: 600. },
        settings: super::music::retime_settings, need: super::music::retime_need, result: super::music::retime_result,
    },
    Tool {
        id: super::master::INSPECT, program: "media-master", preset: "inspect", stage: "Measuring color and light",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 12, output: 256 * MB, reserve: 512 * MB, idle: 600. },
        settings: super::master::inspect_settings, need: super::master::inspect_need, result: super::master::inspect_result,
    },
    Tool {
        id: super::master::BUILD, program: "media-master", preset: "master", stage: "Building master",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 8192 * MB, processes: 24, output: 64 * 1024 * MB, reserve: 1024 * MB, idle: 1800. },
        settings: super::master::build_settings, need: super::master::build_need, result: super::master::build_result,
    },
    Tool {
        id: super::master::REVIEW, program: "media-master", preset: "review", stage: "Making review copy",
        takes: Takes::Clip, source: "file", makes_files: false,
        limits: Limits { memory: 4096 * MB, processes: 16, output: 4096 * MB, reserve: 512 * MB, idle: 900. },
        settings: super::master::review_settings, need: super::master::review_need, result: super::master::review_result,
    },
    Tool {
        id: "broadcast_qa", program: "bloodshot-qa", preset: "qa", stage: "Scanning flashes",
        takes: Takes::Export, source: "file", makes_files: false, limits: REPORT,
        settings: broadcast_qa_settings, need: little, result: broadcast_qa_result,
    },
];
pub(crate) fn find(id: &str) -> StudioResult<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id).ok_or("Choose a tool in Studio.".into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}
fn nothing(asked: &Value, _: &About) -> StudioResult<Value> {
    serde_json::from_value::<Nothing>(asked.clone()).map_err(|_| "This tool has no settings.")?;
    Ok(json!({}))
}
fn little(_: &Value, _: &About) -> u64 { 0 }
fn check(asked: &Value, about: &About) -> StudioResult<Value> {
    nothing(asked, about)?;
    Ok(json!({"expect_video":about.video,"expect_audio":about.audio}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BroadcastQaSettings {
    #[serde(default)]
    max_flashes: Option<u32>,
    #[serde(default)]
    is_loop: Option<bool>,
}
fn broadcast_qa_settings(asked: &Value, _: &About) -> StudioResult<Value> {
    let s: BroadcastQaSettings =
        serde_json::from_value(asked.clone()).map_err(|_| "Check the broadcast QA settings.")?;
    let max_flashes = s.max_flashes.unwrap_or(3);
    if !(1..=5).contains(&max_flashes) {
        return Err("Choose between 1 and 5 flashes per second.".into());
    }
    Ok(json!({"max_flashes":max_flashes,"is_loop":s.is_loop.unwrap_or(false)}))
}
fn broadcast_qa_result(raw: &Value, about: &About, _: &Path) -> StudioResult<Value> {
    let passed = raw["passed"].as_bool().ok_or(UNREADABLE)?;
    let findings = raw["findings"].as_array().ok_or(UNREADABLE)?;
    let found: Vec<_> = findings
        .iter()
        .take(500)
        .map(|f| {
            let text = f["text"]
                .as_str()
                .unwrap_or("Needs review")
                .chars()
                .filter(|c| !c.is_control())
                .take(180)
                .collect::<String>();
            json!({
                "text": text,
                "severity": f["severity"].as_str().unwrap_or("error"),
                "start": f["start"].as_f64(),
                "end": f["end"].as_f64(),
            })
        })
        .collect();
    let has_video = raw["has_video"].as_bool().unwrap_or(about.video);
    let has_audio = raw["has_audio"].as_bool().unwrap_or(about.audio);
    let audio_truncated = raw["audio_truncated"].as_bool().unwrap_or(false);
    let mut done = Vec::new();
    let mut not = Vec::new();
    if has_video {
        done.push("WCAG 2.3.1 general and saturated-red flashes (up to 320x180)");
        done.push("Single-frame flicker pops");
    } else {
        not.push("Flashing and flicker (this file has no picture)");
    }
    if has_audio {
        done.push("DC offset, audio clicks, stereo phase, sub-bass width, fade edges, and noise-floor jumps");
        done.push("ITU-R BS.1770-4 loudness (LUFS), loudness range (LRA), and 4x true peak (dBTP)");
        if audio_truncated {
            not.push("Audio after the first 10 minutes");
        }
    } else {
        not.push("Audio signal checks (this file has no sound)");
    }
    not.push("Color accuracy, focus, spelling, and lip sync");
    Ok(json!({
        "passed": passed,
        "found": found,
        "checked": done,
        "unchecked": not,
        "duration": raw["duration"].as_f64(),
        "picture": raw["picture"],
        "audio": raw["audio"],
        "loudness": raw["loudness"],
    }))
}

const PLACES: &[(&str, &str)] = &[
    ("youtube-1080p", "YouTube 1080p"),
    ("youtube-4k", "YouTube 4K"),
    ("vertical", "Vertical short"),
    ("square", "Square"),
    ("podcast", "Podcast sound"),
    ("master", "High-quality copy"),
];
fn place(id: &str) -> &str {
    PLACES.iter().find(|p| p.0 == id).map_or(id, |p| p.1)
}
/// "vertical: Encoding" in the words the person chose it by.
pub(crate) fn stage(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
    match clean.split_once(": ") {
        Some((name, rest)) => format!("{}: {rest}", place(name)),
        None => clean,
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Framing { Fill, Fit, Blur }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Versions {
    places: Vec<String>,
    framing: Framing,
}
fn versions(asked: &Value, about: &About) -> StudioResult<Value> {
    let v: Versions = serde_json::from_value(asked.clone()).map_err(|_| "Choose the versions to make.")?;
    let known = v.places.iter().all(|p| PLACES.iter().any(|k| k.0 == p));
    let unique: std::collections::HashSet<_> = v.places.iter().collect();
    if v.places.is_empty() || !known || unique.len() != v.places.len() {
        return Err("Choose the versions to make.".into());
    }
    if !about.audio && v.places.iter().any(|p| p == "podcast") {
        return Err("This export has no sound, so it cannot become a podcast.".into());
    }
    if about.silent && v.places.iter().any(|p| p == "podcast") {
        return Err("This export is silent, so it cannot become a podcast.".into());
    }
    if !about.video && v.places.iter().any(|p| p != "podcast") {
        return Err("This export has no picture. Choose the podcast version.".into());
    }
    let fit = match v.framing { Framing::Fill => "fill", Framing::Fit => "fit", Framing::Blur => "blur" };
    let targets: Vec<_> = v.places.iter().map(|p| json!({"preset":p,"fit":fit})).collect();
    Ok(json!({"title":about.title,"targets":targets,"encoder":"auto"}))
}

/// A real ProRes master of a detailed 4K film was 0.46 bytes for each pixel of
/// each frame. The others are generous for the sizes these presets make.
fn room(asked: &Value, about: &About) -> u64 {
    let fps = if about.fps > 0. { about.fps } else { 30. };
    let bytes = |place: &str| {
        let (pixels, each) = match place {
            "podcast" => return 40_000.,
            "master" => (about.width as f64 * about.height as f64 * fps, 0.5),
            "youtube-4k" => (3840. * 2160. * fps.min(60.), 0.06),
            "square" => (1080. * 1080. * fps.min(60.), 0.06),
            _ => (1920. * 1080. * fps.min(60.), 0.06),
        };
        pixels * each + 300_000.
    };
    let each: f64 = asked["places"].as_array().into_iter().flatten().filter_map(Value::as_str).map(bytes).sum();
    (each * about.seconds.max(0.)) as u64
}

/// A program's message in words a person can act on.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Why {
    pub text: String,
    /// The program's own words, without paths, for the curious.
    pub detail: Option<String>,
    /// The source cannot be opened, so trying again will not help.
    pub unreadable: bool,
}
pub(crate) fn explain(takes: Takes, raw: &str) -> Why {
    let raw = super::run::plain(raw, &[]);
    let has = |words: &[&str]| words.iter().any(|w| raw.contains(w));
    if has(&["Cannot read this media", "moov atom", "Invalid data found", "no frames that can be read"]) {
        let text = match takes {
            Takes::Export => "This export is damaged and cannot be opened. Export it again.",
            Takes::Clip => "Studio cannot read this file. It may be damaged.",
        };
        return Why { text: text.into(), detail: Some(raw), unreadable: true };
    }
    if has(&["has no sound to transcribe"]) {
        return Why { text: super::speech::SILENT.into(), detail: None, unreadable: true };
    }
    if has(&["has no sound, so there is nobody to find"]) {
        return Why { text: "This clip has no sound to find speakers in.".into(), detail: None, unreadable: true };
    }
    if has(&["The sound in this recording cannot be read"]) {
        return Why { text: "Studio could not read the sound in this clip.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["longer than 12 hours"]) {
        return Why { text: "This recording is longer than 12 hours. Split it first.".into(), detail: None, unreadable: true };
    }
    if has(&["audio track(s)"]) {
        return Why { text: "That audio track is missing from this clip.".into(), detail: None, unreadable: true };
    }
    if has(&["has no sound to check", "has no sound track"]) {
        return Why { text: "This clip has no sound, so it has no pauses.".into(), detail: None, unreadable: true };
    }
    if has(&["This is an HDR file"]) {
        return Why { text: "This clip is HDR. Auto color only works on standard-range video.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["There is no picture to read in this file"]) {
        return Why { text: "This clip has no picture to color-correct.".into(), detail: None, unreadable: true };
    }
    if has(&["does not say how long it is"]) {
        return Why { text: "This video has no duration metadata. Save it again as MP4 or MKV first.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["This file has no sound"]) {
        return Why { text: "This clip has no sound to clean.".into(), detail: None, unreadable: true };
    }
    if has(&["This file has no such audio track"]) {
        return Why { text: "That audio track is missing from this clip.".into(), detail: None, unreadable: true };
    }
    if has(&["too short to clean"]) {
        return Why { text: "This sound is too short to clean. Use at least half a second.".into(), detail: None, unreadable: true };
    }
    if has(&["silent or too quiet to clean"]) {
        return Why { text: "Apart from any hum, this sound is silent or too quiet to clean.".into(), detail: None, unreadable: true };
    }
    if has(&["silent or too quiet to mix"]) {
        return Why { text: "These tracks are silent or too quiet to mix.".into(), detail: None, unreadable: true };
    }
    if has(&["8 to 192 kHz sound with up to 8 channels"]) {
        return Why { text: "Cleanup works on 8 to 192 kHz sound with up to 8 channels.".into(), detail: None, unreadable: true };
    }
    if has(&["has no sound."]) {
        return Why { text: "This clip has no sound to analyze.".into(), detail: None, unreadable: true };
    }
    if has(&["has no audio track"]) {
        return Why { text: "That audio track is missing from this clip.".into(), detail: None, unreadable: true };
    }
    if has(&["This video is interlaced"]) {
        return Why { text: "This video is interlaced. Deinterlace it first before stabilizing.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["This video is too small to measure"]) {
        return Why { text: "This video is too small to stabilize or check (minimum 64×64).".into(), detail: None, unreadable: true };
    }
    if has(&["This video is too short to stabilize"]) {
        return Why { text: "This clip is too short to stabilize. Use at least 6 frames.".into(), detail: None, unreadable: true };
    }
    if has(&["This file has no video"]) {
        return Why { text: "This clip has no video track.".into(), detail: None, unreadable: true };
    }
    if has(&["Every frame here is black, white or a single flat color"]) {
        return Why { text: "Every frame here is black, white, or a single flat color. Choose another part of the video.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["This picture is too small for a thumbnail"]) {
        return Why { text: "This picture is too small for a thumbnail. Use one at least 200 pixels on each side.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["too long for one pass"]) {
        return Why { text: "This video is too long for one pass (over 1,000,000 frames). Use Clip range only on a shorter section.".into(), detail: None, unreadable: true };
    }
    if has(&["cannot be read backwards from a correction"]) {
        return Why { text: "This video cannot be read backwards from a correction. Make an edit copy of it first.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["Cannot read the size of this video"]) {
        return Why { text: "Studio could not read the frame size of this video.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["Cannot read every frame of this video", "Cannot read the frame times of this video"]) {
        return Why { text: "Studio could not read every frame of this video. It may be damaged.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["This video has no readable pictures"]) {
        return Why { text: "No readable frames were found in this clip.".into(), detail: Some(raw), unreadable: true };
    }
    if has(&["This is 10-bit video"]) {
        return Why { text: "This clip is 10-bit video. Choose Auto, HEVC, or ProRes to keep its color.".into(), detail: Some(raw), unreadable: false };
    }
    if has(&["Choose at least a tenth of a second"]) {
        return Why { text: "Choose at least 0.1 seconds of video.".into(), detail: None, unreadable: false };
    }
    let text = if has(&["marked gray area is too dark or too bright"]) {
        "The marked neutral area is too dark or too bright. Pick a mid-tone gray or white surface with visible detail."
    } else if has(&["room tone range runs past the end"]) {
        "The marked room tone range runs past the end of this clip."
    } else if has(&["room_tone needs a start and an end"]) {
        "Mark at least 0.2 seconds of room tone."
    } else if has(&["Every track is muted"]) {
        "Every track is muted, so there is nothing to mix."
    } else if has(&["make the mix silent or too quiet"]) {
        "These settings make the mix silent or too quiet. Raise a gain or unmute a track."
    } else if has(&["known_beats must be"]) {
        "Known beat times must be neighboring beats inside this clip, in order."
    } else if has(&["No tempo was found near that beat"]) {
        "No tempo was found near that beat. Tap a few beats or enter a tempo."
    } else if has(&["max_bpm must be at least one and a half times min_bpm"]) {
        "Maximum BPM must be at least 1.5 times the minimum BPM."
    } else if has(&["Both files need embedded timecode"]) {
        "Both files need embedded timecode for timecode-only sync. Use sound matching or Auto instead."
    } else if has(&["Select at least one camera file"]) {
        "Choose at least one camera clip to sync."
    } else if has(&["This recording is HDR"]) {
        "This clip is HDR. Convert to standard range first, or use Plan path only."
    } else if has(&["This track is for a different video", "has changed since it was tracked"]) {
        "This clip changed since it was tracked. Track the subject again."
    } else if has(&["Draw a box around the subject first"]) {
        "Draw a box around the subject on the monitor first."
    } else if has(&["There are no frames in this part of the video"]) {
        "There are no frames in this clip range."
    } else if has(&["These speakers belong to another project"]) {
        "These speakers belong to another project."
    } else if has(&["The speakers have changed since you looked at them"]) {
        "These speakers changed. Open them again and retry."
    } else if has(&["Word and caption files need a transcript"]) {
        "Word and caption exports need a transcript first. Run Find speakers with a transcript attached."
    } else if has(&["This file is already a proxy"]) {
        "This file is already a proxy. Select the original video instead."
    } else if has(&["The proxy did not match its original frame for frame"]) {
        "The proxy did not match its original frame for frame, so it was removed."
    } else if has(&["The original changed while its proxy was being made"]) {
        "The original changed while its proxy was being made. Try again."
    } else if has(&["The original is missing or changed, so this proxy may be the only copy left"]) {
        "The original is missing or changed, so this proxy may be the only copy left. Nothing was deleted."
    } else if has(&["Another program is using the proxy"]) {
        "Another program is using the proxy. Close it and try again. Nothing was deleted."
    } else if has(&["Another program is using the original"]) {
        "Another program is using the original. Close it and try again. Nothing was deleted."
    } else if has(&["The proxy file was changed"]) {
        "The proxy file was changed after it was made. Make a new one."
    } else if has(&["This file is not the proxy Studio made"]) {
        "This file is not the proxy Studio made. Nothing was deleted."
    } else if has(&["No frame here would make a good picture"]) {
        "No sharp, open-eyed frame was found in this part of the video. Choose another range."
    } else if has(&["Type a title first"]) {
        "Type a thumbnail title first."
    } else if has(&["A title can have up to 200 letters"]) {
        "Keep the thumbnail title to 200 characters or fewer."
    } else if has(&["No font on this computer has every letter in this title"]) {
        "No installed font has every character in this title. Try different wording."
    } else if has(&["None of these designs suits this picture"]) {
        "None of these layouts worked with this picture. Try a different frame or shorter title."
    } else if has(&["The cutout tool is not installed"]) {
        "The cutout tool is not installed, so cutout layouts were skipped."
    } else if has(&["The same picture was chosen twice"]) {
        "Choose distinct frames for the thumbnail."
    } else if has(&["AAF is not supported"]) {
        "AAF is not supported. Export Final Cut Pro XML, FCPXML, OTIO, or EDL from the other app instead."
    } else if has(&["compressed project file"]) {
        "This compressed project file cannot be opened directly. Export OTIO, EDL, Final Cut XML, or FCPXML from the app that made it."
    } else if has(&["An EDL does not store its frame rate"]) {
        "Choose the EDL frame rate (for example 23.976, 25, 29.97, or 30 fps) before importing."
    } else if has(&["does not exist in drop-frame timecode"]) {
        "That start timecode label does not exist in drop-frame timecode. Check the frame number."
    } else if has(&["has no timeline called"]) {
        "No timeline with that name was found in this file. Clear the sequence name or pick another."
    } else if has(&["not a timeline file"]) {
        "This file is not a supported OTIO, EDL, Final Cut XML, or FCPXML timeline."
    } else if has(&["larger than 256 MB"]) {
        "This timeline file is larger than 256 MB and cannot be opened safely."
    } else if has(&["holds too many values"]) {
        "This timeline file is too complex to open safely."
    } else if has(&["Run beat detection first"]) {
        "Run beat detection on this music clip first."
    } else if has(&["No steady beat was found"]) {
        "No steady beat was found in this music clip."
    } else if has(&["fewer than six bars"]) {
        "This track has fewer than six bars, which is too short to rearrange cleanly."
    } else if has(&["cannot be fitted to"]) {
        "This track cannot be fitted cleanly to that exact length. Try one of the suggested lengths."
    } else if has(&["start or the ending of the track is in a part you asked to avoid"]) {
        "The opening or ending of the track overlaps a section you asked to avoid. Both are always kept."
    } else if has(&["No version of this length measured clean"]) {
        "No version of this length measured clean at its joins. Try a length a few seconds away."
    } else if has(&["not a plain click track"]) {
        "This file is not a plain click track. Run beat detection first."
    } else if has(&["beats run past the end"]) {
        "These beats run past the end of this audio file. Run beat detection on this clip again."
    } else if has(&["crossfade is too long"]) {
        "The crossfade is too long for the tempo of this track. Try a shorter crossfade."
    } else if has(&["too long for one pass"]) {
        "This track and target length are too long for one pass."
    } else if has(&["There is no library here yet"]) {
        "No media library exists for this project yet. Scan a folder first."
    } else if has(&["Another job is saving to this library"]) {
        "Another job is saving to this library. Wait a moment and try again."
    } else if has(&["This library file is damaged"]) {
        "This media library file is damaged. Restore a backup copy or scan into a fresh library."
    } else if has(&["The library changed since you last looked"]) {
        "The media library changed since you last looked. Refresh and try again."
    } else if has(&["Only missing clips can be taken out of the library"]) {
        "Only missing clips can be removed from the library. Files that still exist on disk are kept."
    } else if has(&["This file is back:"]) {
        "A missing file is back on disk. Scan its folder again before forgetting it."
    } else if has(&["A bin cannot go inside itself"]) {
        "A bin cannot be moved inside itself. Choose a different destination bin."
    } else if has(&["Choose at least one folder to scan"]) {
        "Choose at least one folder to scan first."
    } else if has(&["Studio's movie renderer was not found"]) {
        "Studio's movie renderer was not found. Reinstall Studio to restore pre-flight checks."
    } else if has(&["Python was not found"]) {
        "Python was not found. Studio's movie renderer needs Python to run pre-flight checks."
    } else if has(&["This export would not start"]) {
        "This export would not start with the current settings. Review the timeline and format options."
    } else if has(&["This edit has no picture clips to check"]) {
        "Add at least one picture clip to the timeline before running a story check."
    } else if has(&["This script has no scenes, lines, shots or titles"]) {
        "Add scenes, lines, shots, or titles to the brief, or clear it to run visual-only checks."
    } else if has(&["The movie renderer took too long"]) {
        "The movie renderer took too long and was stopped. Try a shorter check or fewer frames."
    } else if has(&["A source file changed while this check ran"]) {
        "A source file changed while this check ran. Run the check again."
    } else if has(&["The script has no lines to match"]) {
        "Enter at least one spoken line before building a script assembly."
    } else if has(&["has no words. Make a transcript"]) {
        "A selected clip has no transcript words yet. Transcribe it or add timeline captions first."
    } else if has(&["Add at least one recording"]) {
        "Add at least one linked clip before running a rough assembly."
    } else if has(&["Two takes are both called"]) {
        "Give each take a unique name before assembling."
    } else if has(&["Two cameras have the same name"]) {
        "Give each camera a unique name before cutting multicam."
    } else if has(&["Say what to look for"]) {
        "Enter keywords or phrases to pull selects for."
    } else if has(&["Speakers are needed"]) {
        "Add speaker turns or run Find speakers before cutting multicam."
    } else if has(&["not in the sync result"]) {
        "Include a synced camera or enter its offset manually."
    } else if has(&["Add at least one camera that is in sync"]) {
        "Add at least one camera that is in sync before cutting multicam."
    } else if has(&["Short versions are made from one recording at a time"]) {
        "Choose a single recording for short social versions."
    } else if has(&["There are no notes in this text"]) {
        "No review notes were found in that text. Paste one note per line and try again."
    } else if has(&["This movie is empty"]) {
        "Add at least one clip to the timeline before reviewing notes."
    } else if has(&["Choose a saved Studio movie"]) {
        "Open a valid Producer movie before reviewing notes."
    } else if has(&["The movie was edited after these notes were applied"]) {
        "The movie was edited after these notes were applied. Undo those edits or read the notes again."
    } else if has(&["The movie changed after these notes were read"]) {
        "The movie changed after these notes were read. Read the notes again to refresh them."
    } else if has(&["do not go together"]) {
        "Two selected notes conflict with each other. Approve only one of them."
    } else if has(&["has an open question"]) {
        "Answer this note's question before approving it."
    } else if has(&["was taken back by note"]) {
        "This note was taken back by a later note. Answer it with yes and re-read if you still want it."
    } else if has(&["start_timecode must look like"]) {
        "Enter start timecode like 01:00:00:00."
    } else if has(&["Only 29.97 and 59.94"]) {
        "Drop-frame timecode is only available at 29.97 and 59.94 fps."
    } else if has(&["is not supported, because nothing here can check"]) {
        "IMF, DCP, and MXF packages are not supported here. Build a ProRes 4444 master instead."
    } else if has(&["odd width or height"]) {
        "This video has an odd width or height. Movie masters require even dimensions."
    } else if has(&["mastering_display only applies to HDR"]) {
        "Mastering display metadata only applies to HDR target color spaces."
    } else if has(&["max_nits only applies to HDR"]) {
        "Max nits only applies to HDR masters. Use SDR white for standard-range masters."
    } else if has(&["quality only applies to hevc and av1"]) {
        "Quality only applies to HEVC and AV1 masters. ProRes and DNxHR use fixed quality."
    } else if has(&["too long for a watermark"]) {
        "This folder path is too long for a watermarked review copy."
    } else if has(&["too long to fit a picture"]) {
        "That watermark is too long for this video width. Shorten the watermark text."
    } else if has(&["No single font on this PC"]) {
        "No installed font supports every character in that watermark. Try simpler text."
    } else if has(&["This is not a manifest from Producer"]) {
        "This manifest is not a valid Producer master manifest."
    } else if has(&["The manifest points outside"]) {
        "This manifest references files outside its own folder and was blocked."
    } else if has(&["No speech engine is installed", "No speech model is installed", "complete speech model", "PRODUCER_SPEECH_ENGINE"]) {
        super::speech::NOT_READY
    } else if has(&["Python is installed but cannot start"]) {
        "The Python that runs speech recognition cannot start. Repair it, or choose another one."
    } else if has(&["The job to continue"]) {
        "Studio could not continue the earlier work. Try again to start over."
    } else if has(&["speech engine stopped", "speech engine took too long", "speech engine gave", "speech engine cannot start"]) {
        "Speech recognition stopped before it finished. Close other large programs and try again."
    } else if has(&["too long for Windows"]) {
        "The movie title is too long for the file names. Use a shorter title and export again."
    } else if has(&["FFmpeg failed", "Cannot start FFmpeg", " @ ", "os error", "Cannot write", "Cannot save", "Cannot create"]) {
        "Studio could not finish this file. Check the free space on this drive and try again."
    } else {
        return Why { text: raw, ..Why::default() };
    };
    Why { text: text.into(), detail: Some(raw), unreadable: false }
}

pub(super) const UNREADABLE: &str = "The tool finished but its answer could not be read. Try again.";
#[derive(Deserialize)]
struct Boundary {
    time: f64,
    #[serde(rename = "type")]
    kind: String,
    start: f64,
    end: f64,
    sure: bool,
}
fn shots(raw: &Value, _: &About, _: &Path) -> StudioResult<Value> {
    let found: Vec<Boundary> = serde_json::from_value(raw["boundaries"].clone()).map_err(|_| UNREADABLE)?;
    let length = raw["duration"].as_f64().filter(|d| *d > 0.).ok_or(UNREADABLE)?;
    let cuts: Vec<_> = found.iter().take(20000)
        .filter(|b| [b.time, b.start, b.end].iter().all(|t| t.is_finite() && *t >= 0.))
        // A steady zoom can look like a dissolve, so only a hard cut is ever sure.
        .map(|b| json!({"time":b.time,"start":b.start,"end":b.end,"sure":b.sure && b.kind == "cut",
            "kind":match b.kind.as_str() { "dissolve" => "Dissolve", "fade" => "Fade", _ => "Cut" }}))
        .collect();
    Ok(json!({"duration":length,"cuts":cuts,"more":found.len() > 20000}))
}

fn seconds(n: f64) -> String {
    let n = (n * 10.).round() / 10.;
    if n >= 60. { return format!("{}:{:02} minutes", n as u64 / 60, n as u64 % 60); }
    format!("{n} second{}", if n == 1. { "" } else { "s" })
}
/// What was looked at, in words that are true whatever was found.
fn checked(raw: &Value, about: &About, _: &Path) -> StudioResult<Value> {
    let file = raw["files"].get(0).ok_or(UNREADABLE)?;
    let flags = file["flags"].as_array().ok_or(UNREADABLE)?;
    let has = |kind: &str| flags.iter().any(|f| f["type"] == kind);
    let several = flags.iter().any(|f| f["audio_track"].as_u64().is_some_and(|n| n > 0));
    let found: Vec<_> = flags.iter().take(2000).map(|f| {
        let mut text = match f["type"].as_str().unwrap_or("") {
            "black" => "The picture is black",
            "frozen" => "The picture does not move",
            "silence" => "Silent",
            "clipping" => "The sound is distorted from being too loud",
            "cut_short" => "The sound ends before it should",
            "length_mismatch" => "The picture and the sound have different lengths",
            "missing_video" => "The picture is missing",
            "missing_audio" => "The sound is missing",
            "missing_media" => "The file is no longer there",
            "unreadable_media" => "The file cannot be opened",
            "damaged_media" => "Part of the file is damaged",
            _ => "Something else needs a look",
        }.to_owned();
        if several {
            if let Some(n) = f["audio_track"].as_u64() { text += &format!(" on sound track {}", n + 1); }
        }
        // "Silent" alone reads like the whole film.
        if let (true, Some(a), Some(b)) = (f["type"] == "silence", f["start"].as_f64(), f["end"].as_f64()) {
            text += &format!(" for {}", seconds(b - a));
        }
        json!({"text":text,"start":f["start"].as_f64(),"end":f["end"].as_f64()})
    }).collect();
    if has("unreadable_media") || has("missing_media") {
        return Ok(json!({"found":found,"checked":[],
            "unchecked":["The picture and the sound, because the file could not be opened"]}));
    }
    let (video, audio) = (about.video && !has("missing_video"), about.audio && !has("missing_audio"));
    let mut done = vec!["Reading the whole file"];
    let mut not = Vec::new();
    if video { done.push("Black or frozen picture"); } else { not.push("The picture. This file has none"); }
    if audio { done.push("Silence, distortion and sound that ends early"); } else { not.push("The sound. This file has none"); }
    if video && audio { done.push("Picture and sound length"); }
    if video { not.push("Picture that was cut short"); }
    if audio { not.extend(["Very slight distortion", "Overall loudness"]); }
    not.push("Focus, color, spelling and lip sync");
    Ok(json!({"found":found,"checked":done,"unchecked":not,"duration":file["duration"].as_f64()}))
}

/// A finished file directly inside this job's own folder, and nothing else.
pub(crate) fn owned(folder: &Path, name: &str) -> StudioResult<std::path::PathBuf> {
    let gone = "This version is no longer in the Studio library.";
    let item = Path::new(name);
    if item.file_name().and_then(|n| n.to_str()) != Some(name) || name.contains([':', '/', '\\']) {
        return Err(gone.into());
    }
    // Its files, the job's folder or the folder of all jobs can become a link.
    if folder.ancestors().take(3).any(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink())) {
        return Err(crate::linked_media::LINKED.into());
    }
    let file = folder.join(name).canonicalize().map_err(|_| gone)?;
    let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    if file.parent() != Some(folder.canonicalize().map_err(|_| gone)?.as_path())
        || !file.is_file()
        || !["mp4", "mov", "mp3", "wav", "png", "jpg"].contains(&extension)
    {
        return Err(gone.into());
    }
    Ok(folder.join(name))
}
/// Make sure the file is on the disk, not only in memory, before it is called done.
fn flushed(file: &Path) -> std::io::Result<u64> {
    let file = std::fs::File::options().write(true).open(file)?;
    file.sync_all()?;
    Ok(file.metadata()?.len())
}
const PART: &str = ".producer-part.";
/// Versions that were finished before the job stopped. The program gives a file
/// its real name only after it has checked it, so those are safe to keep.
pub(crate) fn kept(asked: &Value, folder: &Path) -> Value {
    let places: Vec<&str> = asked["places"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut files: Vec<(usize, Value)> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok().filter(|n| !n.contains(PART))?;
        let at = name.rsplit_once("_v").and_then(|(head, _)| places.iter().position(|p| head.ends_with(&format!("_{p}"))))?;
        if !e.file_type().ok()?.is_file() { return None; }
        let bytes = flushed(&owned(folder, &name).ok()?).ok().filter(|b| *b > 0)?;
        Some((at, json!({"name":name,"label":place(places[at]),"place":places[at],"bytes":bytes,"notes":[]})))
    }).collect();
    if files.is_empty() { return Value::Null; }
    files.sort_by_key(|f| f.0);
    json!({"files":files.into_iter().map(|f| f.1).collect::<Vec<_>>(),"failed":[]})
}
fn delivered(raw: &Value, _: &About, folder: &Path) -> StudioResult<Value> {
    let label = |v: &Value| place(v["target"].as_str().unwrap_or("Version")).to_owned();
    let mut files = Vec::new();
    for f in raw["files"].as_array().ok_or(UNREADABLE)? {
        let name = f["file"].as_str().ok_or(UNREADABLE)?;
        let size = flushed(&owned(folder, name)?).map_err(|_| "A finished version could not be saved safely. Check the drive and try again.")?;
        if f["bytes"].as_u64() != Some(size) {
            return Err("A finished version changed before it could be recorded. Try again.".into());
        }
        let c = &f["checked"];
        let mut notes: Vec<String> = f["notes"].as_array().into_iter().flatten()
            .filter_map(|n| n.as_str())
            // The program says master. Here that is the name of one of the choices.
            .map(|n| super::run::plain(n, &[folder]).replace("The master", "Your export").replace("the master", "your export")).collect();
        // The one note that matters is shown. The rest is one step away.
        let cut = notes.iter().position(|n| n.contains("% of the picture is cut off")).map(|i| notes.remove(i));
        if f["loudness_on_target"] == false && f["loudness"]["note"].is_null() {
            notes.push("The sound could not reach the usual loudness for this place.".into());
        }
        files.push(json!({"name":name,"label":label(f),"place":f["target"].as_str(),"bytes":size,"sha256":f["sha256"].as_str(),"width":c["width"].as_u64(),
            "height":c["height"].as_u64(),"duration":c["duration"].as_f64(),"notes":notes,"cut":cut}));
    }
    let failed: Vec<_> = raw["failed"].as_array().into_iter().flatten()
        .map(|f| {
            let why = explain(Takes::Export, f["error"].as_str().unwrap_or("It could not be made."));
            json!({"label":label(f),"error":why.text,"detail":why.detail})
        })
        .collect();
    if files.is_empty() && failed.is_empty() { return Err(UNREADABLE.into()); }
    Ok(json!({"files":files,"failed":failed}))
}

#[cfg(all(test, windows))]
#[path = "job_link_tests.rs"]
mod link_tests;
#[cfg(test)]
mod tests {
    use super::*;
    fn about(video: bool, audio: bool) -> About { About { title: "Film".into(), video, audio, ..About::default() } }
    #[test]
    fn only_listed_tools_and_listed_settings_are_accepted() {
        for name in ["", "qc", "deliver", "archive", "media-tools", "auto_color", "match_color", "media-color", "media-voice", "media-sync", "media-steady", "media-reframe", "media-speakers", "media-proxy", "media-thumbs", "media-interchange", "media-music", "media-master", "../shots", "cmd.exe"] {
            assert!(find(name).is_err(), "{name}");
        }
        assert!(find("auto-color").is_ok());
        assert!(find("match-color").is_ok());
        assert!(find("copy-look").is_ok());
        assert!(find("voice-cleanup").is_ok());
        assert!(find("voice-mix").is_ok());
        assert!(find("sync-cameras").is_ok());
        assert!(find("beat-detect").is_ok());
        assert!(find("stabilize-video").is_ok());
        assert!(find("take-check").is_ok());
        assert!(find("track-subject").is_ok());
        assert!(find("reframe-video").is_ok());
        assert!(find("find-speakers").is_ok());
        assert!(find("make-proxy").is_ok());
        assert!(find("pick-thumbs").is_ok());
        assert!(find("design-thumbs").is_ok());
        assert!(find("retime-music").is_ok());
        assert!(find("master-inspect").is_ok());
        assert!(find("master-build").is_ok());
        assert!(find("master-review").is_ok());
        let versions = find("versions").unwrap().settings;
        let good = json!({"places":["vertical","podcast"],"framing":"blur"});
        let made = versions(&good, &about(true, true)).unwrap();
        assert_eq!(made["targets"][0], json!({"preset":"vertical","fit":"blur"}));
        assert_eq!(made.as_object().unwrap().len(), 3);
        for bad in [
            json!(null), json!({"places":[],"framing":"fit"}), json!({"places":["tiktok"],"framing":"fit"}),
            json!({"places":["square","square"],"framing":"fit"}), json!({"places":["square"],"framing":"stretch"}),
            json!({"places":["square"],"framing":"fit","destination":"C:/Windows"}),
            json!({"places":["square"],"framing":"fit","file":"C:/a.mp4"}), json!({"places":["square"],"framing":"fit","encoder":"x"}),
        ] {
            assert!(versions(&bad, &about(true, true)).is_err(), "{bad}");
        }
        assert!(versions(&good, &about(true, false)).is_err());
        assert!(versions(&good, &about(false, true)).is_err());
        let silent = About { silent: true, ..about(true, true) };
        assert!(versions(&good, &silent).unwrap_err().contains("silent"));
        assert!(versions(&json!({"places":["vertical"],"framing":"blur"}), &silent).is_ok());
        for id in ["shots", "check"] {
            let f = find(id).unwrap().settings;
            assert!(f(&json!({}), &about(true, true)).is_ok());
            assert!(f(&json!({"file":"C:/private.mp4"}), &about(true, true)).is_err());
        }
    }
    #[test]
    fn a_check_says_what_it_did_not_look_at() {
        let run = |flags: Value, a: About| checked(&json!({"files":[{"duration":4.0,"flags":flags}]}), &a, Path::new("")).unwrap();
        let clean = run(json!([]), about(true, true));
        assert_eq!(clean["found"], json!([]));
        assert!(clean["unchecked"].to_string().contains("lip sync") && clean["unchecked"].to_string().contains("slight distortion"));
        let silent = run(json!([{"type":"missing_audio"}]), about(true, true));
        assert!(silent["unchecked"].to_string().contains("The sound. This file has none"));
        assert!(!silent["checked"].to_string().contains("Silence"));
        // Words that stay true when the thing that was looked at is wrong.
        let uneven = run(json!([{"type":"length_mismatch"},{"type":"damaged_media"},{"type":"silence","start":1.0,"end":3.0}]), about(true, true));
        assert_eq!(uneven["checked"], json!(["Reading the whole file","Black or frozen picture","Silence, distortion and sound that ends early","Picture and sound length"]));
        assert_eq!(uneven["found"][2]["text"], "Silent for 2 seconds");
        let broken = run(json!([{"type":"unreadable_media","detail":"x"}]), about(true, true));
        assert_eq!(broken["checked"], json!([]));
        assert!(checked(&json!({}), &about(true, true), Path::new("")).is_err());
    }
    #[test]
    fn only_a_hard_cut_is_ever_sure() {
        let mark = |kind: &str, sure: bool| json!({"time":1.0,"type":kind,"start":1.0,"end":1.0,"sure":sure});
        let r = shots(&json!({"duration":4.0,"boundaries":[mark("cut", true),mark("dissolve", true),mark("fade", true),mark("cut", false)]}), &about(true, true), Path::new("")).unwrap();
        assert_eq!(r["cuts"].as_array().unwrap().iter().map(|c| c["sure"] == true).collect::<Vec<_>>(), [true, false, false, false]);
    }
    #[test]
    fn a_program_message_becomes_plain_words() {
        let raw = r"Cannot read this media: [mov,mp4 @ 0000027f] moov atom not found C:\Users\Jo Smith\Broken.mp4: Invalid data found when processing input";
        for (takes, part) in [(Takes::Export, "Export it again"), (Takes::Clip, "may be damaged")] {
            let why = explain(takes, raw);
            assert!(why.unreadable && why.text.contains(part), "{why:?}");
            assert!(!why.detail.unwrap().contains("Jo Smith"));
        }
        assert_eq!(explain(Takes::Clip, "Try a shorter file.").text, "Try a shorter file.");
        let other = explain(Takes::Export, "FFmpeg failed: [h264 @ 0x1] no");
        assert!(!other.unreadable && !other.text.contains("FFmpeg") && other.detail.is_some());
    }
    #[test]
    fn speech_problems_say_what_to_do() {
        for raw in ["No speech engine is installed. Install faster-whisper for Python, or set PRODUCER_PYTHON to one that has it.",
            "No speech model is installed. Add one, or set PRODUCER_SPEECH_MODEL to its folder.", "That folder does not hold a complete speech model"] {
            assert_eq!(explain(Takes::Clip, raw).text, super::super::speech::NOT_READY);
        }
        let silent = explain(Takes::Clip, "This recording has no sound to transcribe");
        assert!(silent.unreadable && silent.text.contains("no sound"));
        let ended = explain(Takes::Clip, "The speech engine stopped. Finished parts are kept. Run this job again to continue.");
        assert!(!ended.text.contains("kept") && ended.detail.is_some());
    }
    #[test]
    fn color_problems_say_what_to_do() {
        let hdr = explain(Takes::Clip, "This is an HDR file. Convert it to standard range first.");
        assert!(hdr.unreadable && hdr.text.contains("HDR"));
        let nopic = explain(Takes::Clip, "There is no picture to read in this file");
        assert!(nopic.unreadable && nopic.text.contains("no picture"));
        let gray = explain(Takes::Clip, "The marked gray area is too dark or too bright.");
        assert!(!gray.unreadable && gray.text.contains("mid-tone gray"));
        let nodur = explain(Takes::Clip, "This video does not say how long it is");
        assert!(nodur.unreadable && nodur.text.contains("duration metadata"));
    }
    #[test]
    fn voice_problems_say_what_to_do() {
        for raw in [
            "This file has no sound",
            "This file has no such audio track",
            "This sound is too short to clean. Use at least half a second.",
            "Apart from any hum, this sound is silent or too quiet to clean. Nothing was changed.",
            "These tracks are silent or too quiet to mix. Nothing was changed.",
            "Cleanup works on 8 to 192 kHz sound with up to 8 channels",
        ] {
            assert!(explain(Takes::Clip, raw).unreadable, "{raw}");
        }
        assert!(!explain(Takes::Clip, "The room tone range runs past the end of this sound").unreadable);
        assert!(!explain(Takes::Clip, "room_tone needs a start and an end in seconds, at least 0.2 seconds apart").unreadable);
        assert!(!explain(Takes::Clip, "Every track is muted, so there is nothing to mix").unreadable);
        assert!(!explain(Takes::Clip, "These settings make the mix silent or too quiet to measure. Raise a gain or unmute a track.").unreadable);
    }
    #[test]
    fn sync_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "This file has no sound.").unreadable);
        assert!(explain(Takes::Clip, "This camera has no audio track 2. It has 1, and the first one is number 0.").unreadable);
        assert!(explain(Takes::Clip, "known_beats must be neighboring beats.").text.contains("neighboring beats"));
        assert!(explain(Takes::Clip, "No tempo was found near that beat. Give the tempo as well.").text.contains("Tap a few beats"));
        assert!(explain(Takes::Clip, "max_bpm must be at least one and a half times min_bpm").text.contains("1.5 times"));
        assert!(explain(Takes::Clip, "Both files need embedded timecode for this. Use sound matching instead.").text.contains("timecode"));
    }
    #[test]
    fn steady_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "This video is interlaced. Deinterlace it first.").unreadable);
        assert!(explain(Takes::Clip, "This video is too small to measure").unreadable);
        assert!(explain(Takes::Clip, "This video is too short to stabilize").unreadable);
        assert!(explain(Takes::Clip, "This file has no video").unreadable);
        assert!(explain(Takes::Clip, "This video has no readable pictures").unreadable);
        let tenbit = explain(Takes::Clip, "This is 10-bit video. Use hevc or prores to keep its color.");
        assert!(!tenbit.unreadable && tenbit.text.contains("10-bit"));
        assert!(!explain(Takes::Clip, "Choose at least a tenth of a second of this video").unreadable);
    }
    #[test]
    fn reframe_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "This file has no video").unreadable);
        assert!(explain(Takes::Clip, "This recording is too long for one pass.").unreadable);
        assert!(explain(Takes::Clip, "This video cannot be read backwards from a correction.").unreadable);
        assert!(explain(Takes::Clip, "Cannot read the size of this video").unreadable);
        assert!(explain(Takes::Clip, "Cannot read every frame of this video").unreadable);
        assert!(explain(Takes::Clip, "Cannot read the frame times of this video").unreadable);
        let hdr = explain(Takes::Clip, "This recording is HDR, which would come out wrong.");
        assert!(!hdr.unreadable && hdr.text.contains("Plan path only"));
        assert!(!explain(Takes::Clip, "This track is for a different video").unreadable);
        assert!(!explain(Takes::Clip, "This video has changed since it was tracked.").unreadable);
        assert!(!explain(Takes::Clip, "Draw a box around the subject first").unreadable);
        assert!(!explain(Takes::Clip, "There are no frames in this part of the video").unreadable);
    }
    #[test]
    fn speakers_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "This recording has no sound, so there is nobody to find").unreadable);
        assert!(explain(Takes::Clip, "The sound in this recording cannot be read").unreadable);
        assert!(explain(Takes::Clip, "This recording is longer than 12 hours. Split it first.").unreadable);
        assert!(explain(Takes::Clip, "This recording has 1 audio track(s)").unreadable);
        assert!(!explain(Takes::Clip, "These speakers belong to another project.").unreadable);
        assert!(!explain(Takes::Clip, "The speakers have changed since you looked at them.").unreadable);
        assert!(!explain(Takes::Clip, "Word and caption files need a transcript.").unreadable);
    }
    #[test]
    fn thumbs_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "Every frame here is black, white or a single flat color.").unreadable);
        assert!(explain(Takes::Clip, "This picture is too small for a thumbnail.").unreadable);
        assert!(!explain(Takes::Clip, "No frame here would make a good picture.").unreadable);
        assert!(!explain(Takes::Clip, "Type a title first").unreadable);
        assert!(!explain(Takes::Clip, "A title can have up to 200 letters.").unreadable);
        assert!(!explain(Takes::Clip, "No font on this computer has every letter in this title.").unreadable);
        assert!(!explain(Takes::Clip, "None of these designs suits this picture.").unreadable);
        assert!(!explain(Takes::Clip, "The cutout tool is not installed.").unreadable);
        assert!(!explain(Takes::Clip, "The same picture was chosen twice").unreadable);
    }
    #[test]
    fn interchange_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "AAF is not supported. Nothing was read or written.").text.contains("AAF is not supported"));
        assert!(explain(Takes::Clip, "This is a compressed project file").text.contains("compressed project"));
        assert!(explain(Takes::Clip, "An EDL does not store its frame rate. Choose the rate it was made at").text.contains("EDL frame rate"));
        assert!(explain(Takes::Clip, "00:01:00;00 does not exist in drop-frame timecode").text.contains("drop-frame"));
        assert!(explain(Takes::Clip, "This file has no timeline called Main").text.contains("No timeline with that name"));
        assert!(explain(Takes::Clip, "This is not a timeline file this app can read").text.contains("not a supported"));
        assert!(explain(Takes::Clip, "This timeline file is larger than 256 MB").text.contains("256 MB"));
        assert!(explain(Takes::Clip, "This OTIO file holds too many values").text.contains("too complex"));
    }
    #[test]
    fn music_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "Add the beats of the music. Run beat detection first.").text.contains("beat detection"));
        assert!(explain(Takes::Clip, "No steady beat was found in this music").text.contains("No steady beat"));
        assert!(explain(Takes::Clip, "This track has fewer than six bars").text.contains("six bars"));
        assert!(explain(Takes::Clip, "This track cannot be fitted to 12 s cleanly.").text.contains("suggested lengths"));
        assert!(explain(Takes::Clip, "The start or the ending of the track is in a part you asked to avoid.").text.contains("opening or ending"));
        assert!(explain(Takes::Clip, "No version of this length measured clean at its joins.").text.contains("measured clean"));
        assert!(explain(Takes::Clip, "This is not a plain click track").text.contains("click track"));
        assert!(explain(Takes::Clip, "The beats run past the end of this file.").text.contains("past the end"));
        assert!(explain(Takes::Clip, "The crossfade is too long for the tempo").text.contains("crossfade"));
        assert!(explain(Takes::Clip, "This track and length are too long for one pass.").text.contains("one pass"));
    }
    #[test]
    fn library_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "There is no library here yet. Scan a folder first.").text.contains("Scan a folder first"));
        assert!(explain(Takes::Clip, "Another job is saving to this library. Try again in a moment.").text.contains("Wait a moment"));
        assert!(explain(Takes::Clip, "This library file is damaged. Use a backup copy.").text.contains("backup"));
        assert!(explain(Takes::Clip, "The library changed since you last looked. Refresh and try again.").text.contains("Refresh"));
        assert!(explain(Takes::Clip, "Only missing clips can be taken out of the library. Nothing was changed.").text.contains("Only missing clips"));
        assert!(explain(Takes::Clip, "This file is back: clip.mp4. Scan its folder again first.").text.contains("Scan its folder again"));
        assert!(explain(Takes::Clip, "A bin cannot go inside itself").text.contains("inside itself"));
        assert!(explain(Takes::Clip, "Choose at least one folder to scan").text.contains("at least one folder"));
    }
    #[test]
    fn check_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "Studio's movie renderer was not found.").text.contains("movie renderer"));
        assert!(explain(Takes::Clip, "Python was not found. Studio's movie renderer needs it.").text.contains("Python"));
        assert!(explain(Takes::Clip, "This export would not start: bad option").text.contains("would not start"));
        assert!(explain(Takes::Clip, "This edit has no picture clips to check").text.contains("picture clip"));
        assert!(explain(Takes::Clip, "This script has no scenes, lines, shots or titles to check against").text.contains("brief"));
        assert!(explain(Takes::Clip, "The movie renderer took too long and was stopped.").text.contains("took too long"));
        assert!(explain(Takes::Clip, "A source file changed while this check ran. Run it again.").text.contains("changed"));
    }
    #[test]
    fn assemble_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "The script has no lines to match").text.contains("at least one spoken line"));
        assert!(explain(Takes::Clip, "Take 1 has no words. Make a transcript of it first").text.contains("transcript words"));
        assert!(explain(Takes::Clip, "Add at least one recording").text.contains("at least one linked clip"));
        assert!(explain(Takes::Clip, "Two takes are both called Take A").text.contains("unique name"));
        assert!(explain(Takes::Clip, "Two cameras have the same name").text.contains("unique name"));
        assert!(explain(Takes::Clip, "Say what to look for. Use words that people would have said").text.contains("keywords"));
        assert!(explain(Takes::Clip, "Speakers are needed. Give the turns, or words that name their speaker").text.contains("speaker turns"));
        assert!(explain(Takes::Clip, "Cam 2 is not in the sync result. Sync it first, or give its offset").text.contains("offset"));
        assert!(explain(Takes::Clip, "Add at least one camera that is in sync").text.contains("in sync"));
        assert!(explain(Takes::Clip, "Short versions are made from one recording at a time. Give its file and transcript").text.contains("single recording"));
    }
    #[test]
    fn notes_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "There are no notes in this text").text.contains("No review notes"));
        assert!(explain(Takes::Clip, "This movie is empty").text.contains("at least one clip"));
        assert!(explain(Takes::Clip, "Choose a saved Studio movie").text.contains("valid Producer movie"));
        assert!(explain(Takes::Clip, "The movie was edited after these notes were applied.").text.contains("Undo those edits"));
        assert!(explain(Takes::Clip, "The movie changed after these notes were read.").text.contains("Read the notes again"));
        assert!(explain(Takes::Clip, "Notes 1 and 2 do not go together: same stretch").text.contains("conflict"));
        assert!(explain(Takes::Clip, "Note 3 has an open question. Answer it first").text.contains("Answer this note"));
        assert!(explain(Takes::Clip, "Note 1 was taken back by note 2").text.contains("taken back"));
        assert!(explain(Takes::Clip, "start_timecode must look like 01:00:00:00").text.contains("01:00:00:00"));
        assert!(explain(Takes::Clip, "Only 29.97 and 59.94 frames a second have drop-frame timecode").text.contains("29.97"));
    }
    #[test]
    fn master_problems_say_what_to_do() {
        assert!(explain(Takes::Clip, "IMF is not supported, because nothing here can check that such a package is valid.").text.contains("ProRes 4444"));
        assert!(explain(Takes::Clip, "This picture has an odd width or height").text.contains("even dimensions"));
        assert!(explain(Takes::Clip, "mastering_display only applies to HDR masters").text.contains("HDR"));
        assert!(explain(Takes::Clip, "max_nits only applies to HDR masters.").text.contains("SDR white"));
        assert!(explain(Takes::Clip, "quality only applies to hevc and av1.").text.contains("HEVC and AV1"));
        assert!(explain(Takes::Clip, "The path of this folder is too long for a watermark.").text.contains("watermark"));
        assert!(explain(Takes::Clip, "The watermark is too long to fit a picture").text.contains("Shorten"));
        assert!(explain(Takes::Clip, "No single font on this PC has every letter").text.contains("installed font"));
        assert!(explain(Takes::Clip, "This is not a manifest from Producer").text.contains("valid Producer master manifest"));
        assert!(explain(Takes::Clip, "The manifest points outside its own folder").text.contains("outside"));
    }
    #[test]
    fn a_long_4k_master_is_measured_before_it_starts() {
        let film = About { seconds: 3600., width: 3840, height: 2160, fps: 30., ..about(true, true) };
        let gb = |places: Value| room(&json!({"places":places}), &film) / 1_000_000_000;
        // The real program wrote about 114 MB a second for this size.
        assert!((410..480).contains(&gb(json!(["master"]))), "{}", gb(json!(["master"])));
        assert!(gb(json!(["youtube-1080p"])) < 20 && gb(json!(["podcast"])) == 0);
        assert_eq!(room(&json!({"places":["master"]}), &about(true, true)), 0);
    }
    #[test]
    fn a_result_can_only_name_a_file_in_its_own_folder() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("files");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("film.mp4"), b"film").unwrap();
        std::fs::write(folder.join("clean.wav"), b"wav").unwrap();
        std::fs::write(folder.join("thumb.jpg"), b"jpg").unwrap();
        std::fs::write(folder.join("frame.png"), b"png").unwrap();
        std::fs::write(folder.join("list.json"), b"{}").unwrap();
        std::fs::write(d.path().join("other.mp4"), b"film").unwrap();
        assert!(owned(&folder, "film.mp4").is_ok());
        assert!(owned(&folder, "clean.wav").is_ok());
        assert!(owned(&folder, "thumb.jpg").is_ok());
        assert!(owned(&folder, "frame.png").is_ok());
        for bad in ["../other.mp4", "..\\other.mp4", "list.json", "missing.mp4", "", "..", "film.mp4:x"] {
            assert!(owned(&folder, bad).is_err(), "{bad}");
        }
        let raw = |name: &str, bytes: u64| json!({"files":[{"target":"square","file":name,"bytes":bytes,"checked":{}}],"failed":[]});
        assert_eq!(delivered(&raw("film.mp4", 4), &about(true, true), &folder).unwrap()["files"][0]["label"], "Square");
        assert!(delivered(&raw("film.mp4", 5), &about(true, true), &folder).is_err());
        assert!(delivered(&raw("../other.mp4", 4), &about(true, true), &folder).is_err());
    }
    #[test]
    fn broadcast_qa_validates_settings_and_explains_unchecked_items() {
        let tool = find("broadcast_qa").unwrap();
        assert_eq!((tool.settings)(&json!({}), &about(true, true)).unwrap(), json!({"max_flashes":3,"is_loop":false}));
        assert_eq!((tool.settings)(&json!({"max_flashes":5,"is_loop":true}), &about(true, true)).unwrap(), json!({"max_flashes":5,"is_loop":true}));
        assert!((tool.settings)(&json!({"max_flashes":0}), &about(true, true)).is_err());
        assert!((tool.settings)(&json!({"max_flashes":6}), &about(true, true)).is_err());
        assert!((tool.settings)(&json!({"file":"C:/bad.mp4"}), &about(true, true)).is_err());
        let ok = (tool.result)(&json!({"passed":true,"has_video":true,"has_audio":true,"audio_truncated":true,"findings":[],"duration":2.0}), &about(true, true), Path::new("")).unwrap();
        assert_eq!(ok["passed"], true);
        assert!(ok["unchecked"].to_string().contains("first 10 minutes"));
        assert!((tool.result)(&json!({}), &about(true, true), Path::new("")).is_err());
    }
}
