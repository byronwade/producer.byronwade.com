//! OpenTimelineIO JSON. Details OTIO has no field for travel in a "logiccut" note.
use crate::{
    model::*,
    paths::{from_url, to_url},
    time::{Rate, Time},
};
use media_core::Result;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const NOTE: &str = "logiccut";

fn schema(v: &Value) -> &str {
    v["OTIO_SCHEMA"].as_str().unwrap_or("").split('.').next().unwrap_or("")
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").into()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// A RationalTime as exact seconds, with its rate. OTIO stores both numbers as decimals.
fn time(v: &Value, report: &mut Report, clip: &str) -> Result<Option<(Time, Rate)>> {
    if v.is_null() {
        return Ok(None);
    }
    let (Some(value), Some(rate)) = (v["value"].as_f64(), v["rate"].as_f64()) else {
        return Err("This OTIO file has a time without a value and a rate".into());
    };
    let rate = Rate::from_f64(rate)?;
    if rate.den != 1 && !rate.is_ntsc() {
        report.tally("note", format!("Unusual frame rate {}, read as {}/{}", rate.label(), rate.num, rate.den), clip, "");
    }
    let (frames, exact) = Time::nearest(value).ok_or("This file holds a time that is out of range")?;
    if !exact {
        report.tally("simplified", "A time was not a clean number of frames and was read as the nearest simple fraction", clip, "");
    }
    let (seconds, fits) = (frames / rate.fps()).fit(rate)?;
    if !fits {
        report.tally("simplified", "A time was rounded to a hundredth of a frame", clip, "");
    }
    Ok(Some((seconds, rate)))
}

fn range(v: &Value, report: &mut Report, clip: &str) -> Result<Option<(Time, Time, Rate)>> {
    if v.is_null() {
        return Ok(None);
    }
    let start = time(&v["start_time"], report, clip)?.ok_or("This OTIO file has a range without a start")?;
    let length = time(&v["duration"], report, clip)?.ok_or("This OTIO file has a range without a length")?;
    Ok(Some((start.0, length.0, start.1)))
}

/// Report every field this reader does not use, so nothing goes missing quietly.
fn leftovers(v: &Value, known: &[&str], clip: &str, tc: &str, report: &mut Report) {
    for (key, value) in v.as_object().into_iter().flatten() {
        let empty = value.is_null() || value.as_array().is_some_and(Vec::is_empty) || value.as_object().is_some_and(Map::is_empty);
        if empty || key == "OTIO_SCHEMA" || key == "enabled" && value == true || known.contains(&key.as_str()) {
            continue;
        }
        if key == "metadata" {
            for app in value.as_object().into_iter().flatten().map(|m| m.0).filter(|k| *k != NOTE) {
                report.tally("dropped", format!("Private notes from another app ({app})"), clip, tc);
            }
        } else {
            report.tally("dropped", format!("{} setting \"{key}\"", schema(v)), clip, tc);
        }
    }
}

fn markers(v: &Value, origin: Time, rate: Rate, clip: &str, report: &mut Report) -> Result<Vec<Marker>> {
    let mut out = vec![];
    for m in list(&v["markers"]) {
        let Some((start, length, _)) = range(&m["marked_range"], report, clip)? else {
            report.add("dropped", "A marker without a position", clip, "");
            continue;
        };
        let (at, exact) = rate.frames(start - origin)?;
        if !exact {
            report.tally("simplified", "A marker between frames was moved to the nearest frame", clip, "");
        }
        let note = m["comment"].as_str().filter(|c| !c.is_empty()).or(m["metadata"][NOTE]["note"].as_str());
        // Newer files hold a color as an object with an optional name.
        let color = if m["color"].is_object() { &m["color"]["name"] } else { &m["color"] };
        if m["color"].is_object() {
            let named = color.as_str().is_some_and(|c| !c.is_empty());
            let (action, what) = if named { ("simplified", "Marker colors kept their names but not their exact shade") } else { ("dropped", "Marker colors") };
            report.tally(action, what, clip, "");
        }
        out.push(Marker {
            name: text(&m["name"]),
            note: note.unwrap_or("").into(),
            color: text(color),
            at,
            duration: rate.frames(length)?.0,
        });
        leftovers(m, &["name", "color", "comment", "marked_range"], clip, "", report);
    }
    Ok(out)
}

/// Memory follows the number of values, not the file size, so a file of tiny values is refused before it
/// is parsed. An object or list costs about 20 times a plain value, and the total stays near 1 GB.
fn check_size(bytes: &str) -> Result<()> {
    let cost: usize = bytes.bytes().map(|b| match b { b'{' | b'[' => 20, b',' => 1, _ => 0 }).sum();
    if cost > 32_000_000 {
        return Err("This OTIO file holds too many values to open safely".into());
    }
    Ok(())
}

pub fn read(bytes: &str, wanted: Option<&str>, report: &mut Report) -> Result<Timeline> {
    check_size(bytes)?;
    let root: Value = serde_json::from_str(bytes).map_err(|e| format!("This OTIO file is damaged or incomplete: {e}"))?;
    let all: Vec<&Value> = match schema(&root) {
        "Timeline" => vec![&root],
        "SerializableCollection" => list(&root["children"]).iter().filter(|c| schema(c) == "Timeline").collect(),
        _ => return Err("This JSON file is not an OTIO timeline".into()),
    };
    let doc = *match wanted {
        Some(w) => all.iter().find(|t| t["name"] == w).ok_or_else(|| format!("This file has no timeline called {w}"))?,
        None => all.first().ok_or("This OTIO file has no timeline")?,
    };
    for other in all.iter().filter(|t| !std::ptr::eq(**t, doc)) {
        report.add("dropped", format!("Another timeline in the same file, \"{}\". Choose it by name to import it", text(&other["name"])), "", "");
    }
    let stack = &doc["tracks"];
    let note = &doc["metadata"][NOTE];
    let start = time(&doc["global_start_time"], report, "")?;
    // OTIO has no timeline rate, so take ours, then the start timecode's, then the first picture clip's.
    let frames = |v: &Value| v["rate"].as_f64().filter(|r| *r <= 1000.);
    let first = |kind: &str| {
        let tracks = list(&stack["children"]).iter().filter(move |t| kind.is_empty() || t["kind"] == kind);
        tracks.flat_map(|t| list(&t["children"])).find_map(|c| frames(&c["source_range"]["duration"]))
    };
    let noted = note["rate"].as_array().and_then(|r| Some((r.first()?.as_u64()?, r.get(1)?.as_u64()?)));
    let rate = match noted {
        Some((n, d)) if (1..=400_000).contains(&n) && (1..=1001).contains(&d) => Rate::new(n as u32, d as u32),
        _ => {
            let found = frames(&doc["global_start_time"]).or_else(|| first("Video")).or_else(|| first(""));
            let rate = Rate::from_f64(found.ok_or("This OTIO timeline has no clip or start time to take a frame rate from")?)?;
            report.add("note", format!("OTIO does not store a timeline rate, so {} was taken from its times", rate.label()), "", "");
            rate
        }
    };
    let mut line = Timeline::new(text(&doc["name"]), rate);
    line.drop = note["drop"] == true && rate.can_drop();
    line.size = size(&note["size"]);
    if let Some((t, _)) = start {
        let (f, exact) = rate.frames(t)?;
        line.start = f;
        if !exact {
            report.add("simplified", "The start timecode fell between frames and was rounded", "", "");
        }
    }
    if rate.can_drop() && note["drop"].is_null() {
        // Timelines start on a whole second, so the mode that gives one is the likely mode.
        let whole = |drop| line.start != 0 && rate.timecode(line.start, drop).ends_with("00");
        line.drop = whole(true) && !whole(false);
        let mode = if line.drop { "drop-frame" } else { "non-drop" };
        report.add("note", format!("OTIO does not say whether timecode is drop-frame. The start time suggests {mode}. Edits are not affected"), "", "");
    }
    line.markers = markers(stack, Time::ZERO, rate, "", report)?;
    leftovers(doc, &["name", "global_start_time", "tracks"], "", "", report);
    leftovers(stack, &["name", "children", "markers"], "", "", report);
    let mut files = HashMap::new();
    for t in list(&stack["children"]) {
        if schema(t) != "Track" {
            report.add("dropped", format!("A {} where a track was expected, \"{}\"", schema(t), text(&t["name"])), "", line.timecode(0));
            continue;
        }
        let track = read_track(t, &mut line, &mut files, report)?;
        line.tracks.push(track);
    }
    Ok(line)
}

fn size(v: &Value) -> Option<(u32, u32)> {
    Some((v.get(0)?.as_u64()?.try_into().ok()?, v.get(1)?.as_u64()?.try_into().ok()?))
}

fn active_media(c: &Value) -> &Value {
    let key = c["active_media_reference_key"].as_str().unwrap_or("DEFAULT_MEDIA");
    if c["media_references"].is_object() { &c["media_references"][key] } else { &c["media_reference"] }
}

/// How long a nested item plays, from its own range or else from everything inside it.
fn length(v: &Value) -> Result<Option<Time>> {
    // Whatever is odd in here goes with the contents, which are reported as a whole.
    let quiet = &mut Report::default();
    if let Some(r) = range(&v["source_range"], quiet, "")? {
        return Ok(Some(r.1));
    }
    let kids = list(&v["children"]);
    Ok(match schema(v) {
        "Track" => {
            let mut sum = Time::ZERO;
            for (i, k) in kids.iter().enumerate() {
                if schema(k) != "Transition" {
                    let Some(n) = length(k)? else { return Ok(None) };
                    sum = sum + n;
                    continue;
                }
                // A fade at either end reaches past the clips.
                for (edge, side) in [(0, "in_offset"), (kids.len() - 1, "out_offset")] {
                    if i == edge {
                        sum = sum + time(&k[side], quiet, "")?.map_or(Time::ZERO, |t| t.0);
                    }
                }
            }
            Some(sum)
        }
        "Stack" => {
            let mut most = Time::ZERO;
            for k in kids {
                let Some(n) = length(k)? else { return Ok(None) };
                most = if n > most { n } else { most };
            }
            Some(most)
        }
        "Timeline" => length(&v["tracks"])?,
        _ => range(&active_media(v)["available_range"], quiet, "")?.map(|r| r.1),
    })
}

fn read_track(t: &Value, line: &mut Timeline, files: &mut HashMap<String, usize>, report: &mut Report) -> Result<Track> {
    let kind = if t["kind"] == "Audio" { Kind::Audio } else { Kind::Video };
    if !matches!(t["kind"].as_str(), Some("Audio" | "Video")) {
        report.add("note", format!("Track kind {} was read as video", t["kind"]), "", "");
    }
    let mut track = Track { kind, name: text(&t["name"]), enabled: t["enabled"] != false, items: vec![] };
    leftovers(t, &["name", "kind", "children", "enabled"], &track.name, "", report);
    let rate = line.rate;
    // Round running positions, not lengths, so mixed rates cannot drift.
    let (mut exact, mut at) = (Time::ZERO, 0);
    for c in list(&t["children"]) {
        let (name, tc) = (text(&c["name"]), line.timecode(at));
        if schema(c) == "Transition" {
            let mut side = |k: &str| -> Result<i64> {
                let t = time(&c[k], report, &name)?.map_or(Time::ZERO, |t| t.0);
                Ok(rate.frames(t)?.0)
            };
            let (before, after) = (side("in_offset")?, side("out_offset")?);
            let dissolve = c["transition_type"] == "SMPTE_Dissolve";
            track.items.push(Item::Transition(Transition { name, dissolve, before, after }));
            leftovers(c, &["name", "in_offset", "out_offset", "transition_type"], "", &tc, report);
            continue;
        }
        let media = active_media(c);
        if c["media_references"].as_object().is_some_and(|m| m.len() > 1) {
            report.add("simplified", "This clip has several media versions, only the active one was kept", &name, &tc);
        }
        let whole = range(&media["available_range"], report, &name)?;
        let shown = match range(&c["source_range"], report, &name)?.or(whole) {
            Some((source, n, _)) => Some((source, n)),
            None => length(c)?.map(|n| (Time::ZERO, n)),
        };
        let Some((source, shown)) = shown else {
            report.add("dropped", format!("A {} without a length. Everything after it on its track now starts earlier, by a time the file does not give", schema(c)), &name, &tc);
            continue;
        };
        exact = exact + shown;
        let (end, fits) = rate.frames(exact)?;
        let duration = end - at;
        if !fits {
            report.tally("simplified", "An edit between timeline frames was moved to the nearest frame", &name, &tc);
        }
        at = end;
        if duration < 0 {
            return Err("This OTIO file has a clip with a negative length".into());
        }
        if schema(c) == "Gap" {
            track.push_gap(duration);
            for m in markers(c, source, rate, &name, report)? {
                line.markers.push(Marker { at: at - duration + m.at, ..m });
                report.tally("simplified", "A marker on a gap was moved to the timeline", "", &tc);
            }
            leftovers(c, &["name", "source_range", "markers"], &name, &tc, report);
            continue;
        }
        let mut clip = Clip::new(name, None, source, duration);
        let known = if schema(c) == "Clip" {
            clip.media = read_media(media, &clip.name, whole, line, files, report)?;
            &["name", "source_range", "media_reference", "media_references", "active_media_reference_key", "markers", "enabled", "effects"][..]
        } else {
            let what = format!("The contents of a nested {}. An offline clip of the same length holds its place", schema(c).to_lowercase());
            report.add("dropped", what, &clip.name, &tc);
            &["name", "source_range", "children", "kind", "tracks", "markers", "enabled", "effects", "global_start_time"][..]
        };
        clip.enabled = c["enabled"] != false;
        clip.markers = markers(c, source, rate, &clip.name, report)?;
        let note = &c["metadata"][NOTE];
        clip.link = note["link"].as_u64().map(|n| n as u32);
        clip.channel = note["channel"].as_u64().map(|n| n as u32);
        for e in list(&c["effects"]) {
            if e["enabled"] == false {
                report.tally("dropped", format!("A {} effect that was turned off", schema(e)), &clip.name, &tc);
                continue;
            }
            match schema(e) {
                "LinearTimeWarp" | "FreezeFrame" => {
                    let scalar = e["time_scalar"].as_f64().unwrap_or(if schema(e) == "FreezeFrame" { 0. } else { 1. });
                    let (speed, exact) = Time::nearest(scalar).ok_or("This OTIO file has a speed that is out of range")?;
                    clip.speed = clip.speed * speed;
                    if !exact {
                        report.add("simplified", "The speed was read as the nearest simple fraction", &clip.name, &tc);
                    }
                    if clip.speed.num < 0 {
                        report.tally("note", "OTIO does not define which end a reversed clip starts from. Check the picture", &clip.name, &tc);
                    }
                }
                _ => {
                    let label = [&e["effect_name"], &e["name"]].into_iter().filter_map(Value::as_str).find(|s| !s.is_empty());
                    report.add("dropped", format!("Effect \"{}\"", label.unwrap_or(schema(e))), &clip.name, &tc);
                }
            }
        }
        leftovers(c, known, &clip.name, &tc, report);
        track.items.push(Item::Clip(clip));
    }
    Ok(track)
}

type Whole = Option<(Time, Time, Rate)>;

fn read_media(m: &Value, clip: &str, whole: Whole, line: &mut Timeline, files: &mut HashMap<String, usize>, report: &mut Report) -> Result<Option<usize>> {
    let note = &m["metadata"][NOTE];
    let name = m["name"].as_str().filter(|s| !s.is_empty());
    let path = match schema(m) {
        "ExternalReference" => m["target_url"].as_str().map(from_url),
        "MissingReference" if name.is_some() || !note.is_null() => None,
        "MissingReference" | "" => return Ok(None),
        other => {
            report.add("dropped", format!("Media of the type {other}, which has no single file. Relink this clip"), clip, "");
            return Ok(None);
        }
    };
    let name = name.map(String::from).unwrap_or_else(|| path.as_deref().map_or(clip, crate::paths::file_name).into());
    let key = format!("{path:?}|{name}|{whole:?}|{}", note["reel"]);
    if let Some(&i) = files.get(&key) {
        return Ok(Some(i));
    }
    leftovers(m, &["name", "target_url", "available_range"], clip, "", report);
    let rate = whole.map(|w| w.2).filter(|r| r.is_frames());
    // Only files this app wrote say if a file is drop-frame. For the rest, follow the timeline.
    let drop = note["drop"].as_bool().unwrap_or(note.is_null() && line.drop && rate.is_none_or(|r| r == line.rate));
    line.media.push(Media {
        name,
        path,
        reel: note["reel"].as_str().map(String::from),
        start: whole.map(|w| w.0),
        duration: whole.map(|w| w.1),
        rate,
        drop,
        video: note["video"] != false,
        audio: note["audio"] == true,
        size: size(&note["size"]),
        channels: note["channels"].as_u64().and_then(|n| n.try_into().ok()),
    });
    files.insert(key, line.media.len() - 1);
    Ok(Some(line.media.len() - 1))
}

/// Sample rates, for sound whose own times fall between frames.
const SOUND: [Rate; 2] = [Rate { num: 48000, den: 1 }, Rate { num: 44100, den: 1 }];

/// Whole frames when the time falls on one, trying each rate in turn.
fn stamp(t: Time, rates: &[Rate]) -> Value {
    let rate = rates.iter().find(|r| (t * r.fps()).den == 1).unwrap_or(&rates[0]);
    json!({"OTIO_SCHEMA": "RationalTime.1", "value": (t * rate.fps()).f64(), "rate": rate.fps().f64()})
}

fn span(start: Value, length: Value) -> Value {
    json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": start, "duration": length})
}

fn notes(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let map: Map<_, _> = pairs.into_iter().filter(|p| !p.1.is_null()).map(|(k, v)| (k.to_string(), v)).collect();
    if map.is_empty() { json!({}) } else { json!({NOTE: map}) }
}

fn write_markers(list: &[Marker], origin: Time, rates: &[Rate], rate: Rate) -> Value {
    list.iter()
        .map(|m| {
            json!({
                "OTIO_SCHEMA": "Marker.2", "name": m.name, "color": if m.color.is_empty() { "GREEN" } else { &m.color },
                "marked_range": span(stamp(origin + rate.time(m.at), rates), stamp(rate.time(m.duration), &[rate])),
                "comment": m.note, "metadata": {},
            })
        })
        .collect()
}

pub fn write(line: &Timeline, report: &mut Report) -> Result<String> {
    let rate = line.rate;
    let mut tracks = vec![];
    for t in &line.tracks {
        let mut items = vec![];
        for item in &t.items {
            items.push(match item {
                Item::Gap(n) => json!({
                    "OTIO_SCHEMA": "Gap.1", "name": "", "effects": [], "markers": [], "metadata": {},
                    "source_range": span(stamp(Time::ZERO, &[rate]), stamp(rate.time(*n), &[rate])),
                }),
                Item::Transition(x) => json!({
                    "OTIO_SCHEMA": "Transition.1", "name": x.name, "metadata": {},
                    "transition_type": if x.dissolve { "SMPTE_Dissolve" } else { "Custom_Transition" },
                    "in_offset": stamp(rate.time(x.before), &[rate]), "out_offset": stamp(rate.time(x.after), &[rate]),
                }),
                Item::Clip(c) => {
                    let m = c.media.map(|m| &line.media[m]);
                    let own = m.and_then(|m| m.rate);
                    let mut rates = vec![own.unwrap_or(rate), rate];
                    if t.kind == Kind::Audio && own.is_none() {
                        rates.extend(SOUND);
                    }
                    let effects = match c.speed {
                        Time::ONE => json!([]),
                        s if s.num == 0 => json!([{"OTIO_SCHEMA": "FreezeFrame.1", "name": "", "effect_name": "FreezeFrame", "time_scalar": 0.0, "metadata": {}}]),
                        s => json!([{"OTIO_SCHEMA": "LinearTimeWarp.1", "name": "", "effect_name": "LinearTimeWarp", "time_scalar": s.f64(), "metadata": {}}]),
                    };
                    let mut media = json!({"OTIO_SCHEMA": "MissingReference.1", "name": "", "available_range": null, "metadata": {}});
                    if let Some(m) = m {
                        media["name"] = json!(m.name);
                        if let Some(path) = &m.path {
                            media["OTIO_SCHEMA"] = json!("ExternalReference.1");
                            media["target_url"] = json!(to_url(path, ""));
                        }
                        if let (Some(a), Some(b)) = (m.start, m.duration) {
                            media["available_range"] = span(stamp(a, &rates), stamp(b, &rates));
                        }
                        media["metadata"] = notes([
                            ("reel", json!(m.reel)),
                            ("drop", json!(m.drop)),
                            ("video", json!(m.video)),
                            ("audio", json!(m.audio)),
                            ("size", json!(m.size)),
                            ("channels", json!(m.channels)),
                        ]);
                    }
                    json!({
                        "OTIO_SCHEMA": "Clip.2", "name": c.name, "enabled": c.enabled, "effects": effects,
                        "source_range": span(stamp(c.source, &rates), stamp(rate.time(c.duration), &[rate])),
                        "media_references": {"DEFAULT_MEDIA": media}, "active_media_reference_key": "DEFAULT_MEDIA",
                        "markers": write_markers(&c.markers, c.source, &rates, rate),
                        "metadata": notes([("link", json!(c.link)), ("channel", json!(c.channel))]),
                    })
                }
            });
        }
        tracks.push(json!({
            "OTIO_SCHEMA": "Track.1", "name": t.name, "kind": if t.kind == Kind::Video { "Video" } else { "Audio" },
            "enabled": t.enabled, "source_range": null, "effects": [], "markers": [], "metadata": {}, "children": items,
        }));
    }
    if line.drop || line.size.is_some() || line.clips().any(|c| c.link.is_some() || c.channel.is_some()) {
        report.add("note", "Drop-frame, frame size, clip links and audio channels have no OTIO field. They are saved as LogicCut notes that other apps ignore", "", "");
    }
    kept(line, line.clips().count(), line.transitions(), line.marks(), report);
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1", "name": line.name,
        "global_start_time": stamp(rate.time(line.start), &[rate]),
        "metadata": notes([("rate", json!([rate.num, rate.den])), ("drop", json!(line.drop)), ("size", json!(line.size))]),
        "tracks": {
            "OTIO_SCHEMA": "Stack.1", "name": "tracks", "source_range": null, "effects": [], "metadata": {},
            "markers": write_markers(&line.markers, Time::ZERO, &[rate], rate), "children": tracks,
        },
    });
    serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
}
