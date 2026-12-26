//! Writes the recovered cut as an OpenTimelineIO file. Shots without one clear source
//! become gaps with a marker, so nothing uncertain lands on the timeline as fact.
//! Positions here come from times, not frame numbers, because a file with a changing frame rate
//! has no steady count of frames.
use crate::video::{Info, Timecode};
use serde_json::{json, Value};

fn moment(frames: f64, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "RationalTime.1", "value": frames, "rate": rate })
}

fn range(start: f64, length: f64, rate: f64) -> Value {
    json!({ "OTIO_SCHEMA": "TimeRange.1", "start_time": moment(start, rate), "duration": moment(length, rate) })
}

pub fn write(info: &Info, sources: &[Info], shots: &[Value], joins: &[Value]) -> Value {
    let rate = info.fps;
    let mut items = Vec::new();
    for shot in shots {
        let number = |k: &str| shot[k].as_f64().unwrap_or(0.);
        let seconds = number("end") - number("start");
        let length = (seconds * rate).round();
        let soft = joins.iter().find(|j| j["kind"] == "dissolve" && j["frame"] == shot["start_frame"]);
        if let Some(j) = soft.filter(|_| !items.is_empty()) {
            let at = |k: &str| j[k].as_f64().unwrap_or(0.);
            items.push(json!({
                "OTIO_SCHEMA": "Transition.1", "name": "Dissolve", "transition_type": "SMPTE_Dissolve", "metadata": {},
                "in_offset": moment(((number("start") - at("start")) * rate).round().max(0.), rate),
                "out_offset": moment(((at("end") - number("start")) * rate).round().max(0.), rate),
            }));
        }
        let source = sources.iter().find(|s| shot["status"] == "matched" && json!(s.file) == shot["source"]);
        let Some(source) = source else {
            let note = shot["why"].as_str().unwrap_or("No source");
            items.push(json!({
                "OTIO_SCHEMA": "Gap.1", "name": shot["status"], "source_range": range(0., length, rate), "effects": [],
                "markers": [{ "OTIO_SCHEMA": "Marker.2", "name": note, "color": "RED", "marked_range": range(0., 1., rate), "metadata": {} }],
                "metadata": { "producer": shot },
            }));
            continue;
        };
        let speed = shot["speed"].as_f64().unwrap_or(1.);
        let zero = Timecode::new(source.timecode.as_deref(), source.fps).start as f64;
        let first = number("source_first_frame").min(number("source_last_frame"));
        let first = source.steps(source.time(first as i64)) as f64;
        let effects = match speed {
            1. => json!([]),
            0. => json!([{ "OTIO_SCHEMA": "FreezeFrame.1", "name": "Freeze", "effect_name": "FreezeFrame", "time_scalar": 0., "metadata": {} }]),
            s => json!([{ "OTIO_SCHEMA": "LinearTimeWarp.1", "name": "Speed", "effect_name": "LinearTimeWarp", "time_scalar": s, "metadata": {} }]),
        };
        // OTIO writes addresses with forward slashes.
        let url = source.file.to_string_lossy().replace('\\', "/");
        items.push(json!({
            "OTIO_SCHEMA": "Clip.2", "name": crate::video::name(&source.file), "enabled": true, "markers": [], "effects": effects,
            "source_range": range(zero + first, (seconds * source.fps).round(), source.fps),
            "active_media_reference_key": "DEFAULT_MEDIA",
            "media_references": { "DEFAULT_MEDIA": {
                "OTIO_SCHEMA": "ExternalReference.1", "target_url": url, "metadata": {},
                "available_range": range(zero, source.steps(source.duration) as f64, source.fps),
            } },
            "metadata": { "producer": { "confidence": shot["confidence"], "crop": shot["crop"], "mirrored": shot["mirrored"], "overlays": shot["overlays"] } },
        }));
    }
    let start = Timecode::new(info.timecode.as_deref(), rate).start as f64;
    json!({
        "OTIO_SCHEMA": "Timeline.1", "name": format!("{} rebuilt", crate::video::name(&info.file)), "metadata": {},
        "global_start_time": moment(start, rate),
        "tracks": { "OTIO_SCHEMA": "Stack.1", "name": "tracks", "metadata": {}, "children": [
            { "OTIO_SCHEMA": "Track.1", "name": "V1", "kind": "Video", "metadata": {}, "children": items }
        ] },
    })
}
