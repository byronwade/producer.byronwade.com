//! Small steps between engines whose results and settings do not fit each other directly.
use crate::{list, only, open, save, tracks, Result};
use media_core::{ff, media_file, number, round};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

fn seconds(v: &Value, key: &str, what: &str) -> Result<f64> {
    v[key].as_f64().filter(|t| (0. ..1e7).contains(t)).ok_or_else(|| format!("{what} needs {key} as a time in seconds"))
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}

/// The picture size as shown, so a phone clip that is stored on its side counts as upright.
fn shape(file: &Path) -> Option<(u32, u32)> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "stream=width,height:stream_side_data=rotation", "-of", "json"]);
    ff::input(&mut c, file);
    let v: Value = serde_json::from_slice(&c.output().ok()?.stdout).ok()?;
    let s = &v["streams"][0];
    let (w, h) = (s["width"].as_u64()? as u32, s["height"].as_u64()? as u32);
    let turned = s["side_data_list"].as_array().into_iter().flatten().any(|d| d["rotation"].as_i64().is_some_and(|r| r.rem_euclid(180) == 90));
    Some(if turned { (h, w) } else { (w, h) })
}

/// The frame rate closest to what the camera recorded, standard if there is one. Phones drift a little around theirs.
fn rate(file: &Path) -> Option<[u32; 2]> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "stream=avg_frame_rate", "-of", "csv=p=0"]);
    ff::input(&mut c, file);
    let text = String::from_utf8(c.output().ok()?.stdout).ok()?;
    let (n, d) = text.trim().trim_end_matches(',').split_once('/')?;
    let own = n.parse::<f64>().ok()? / d.parse::<f64>().ok()?;
    let off = |r: &[u32; 2]| (r[0] as f64 / r[1] as f64 - own).abs();
    let known = [[24000, 1001], [24, 1], [25, 1], [30000, 1001], [30, 1], [48, 1], [50, 1], [60000, 1001], [60, 1], [100, 1], [120, 1]];
    known.into_iter().min_by(|a, b| off(a).total_cmp(&off(b))).filter(|r| off(r) < 0.5)
        .or_else(|| (1. ..=1000.).contains(&own).then(|| [own.round().min(240.) as u32, 1]))
}

/// Clips laid end to end. Picture and sound that belong together share one place.
#[derive(Default)]
struct Blocks<'a> {
    /// Where each pair starts, and the tracks it already has a clip on.
    pairs: HashMap<String, (u64, Vec<&'a str>)>,
    end: u64,
}

impl<'a> Blocks<'a> {
    fn place(&mut self, pair: String, track: &'a str, frames: u64) -> u64 {
        let block = self.pairs.entry(pair).or_insert((self.end, vec![]));
        // A second clip on the same track is the next part of a clip that was split.
        if block.1.contains(&track) {
            *block = (self.end, vec![]);
        }
        block.1.push(track);
        self.end = self.end.max(block.0 + frames);
        block.0
    }
}

/// Which file and sound track the audio clips of a source play, and what that leaves out.
/// A recording with several tracks needs a choice. Taking the first would drop the others without a word.
fn heard_in(source: &str, own: Option<u64>, name: &str, chosen: &[Value]) -> Result<Value> {
    let same = |v: &Value| text(v).eq_ignore_ascii_case(source.trim());
    if let Some(e) = chosen.iter().find(|e| own.is_none() && (same(&e["file"]) || same(&e["sound"]))) {
        return Ok(e.clone());
    }
    let mut all = tracks::of(Path::new(source), name)?;
    if own.is_none() && all.len() > 1 {
        return Err(format!("{name} has {} sound tracks, and none was chosen. Choose which of them to use first", all.len()));
    }
    all.iter_mut().enumerate().for_each(|(i, t)| t.used = i as u64 == own.unwrap_or(0));
    Ok(json!({"sound": source, "track": own, "left_out": tracks::left_out(&all)}))
}

/// make-project: a timeline from the assembly engine as a movie project the renderer reads, with the
/// words of every recording moved to where they are heard in the new timeline.
pub fn project(output: &Path, config: &Value) -> Result<Value> {
    only(config, "make-project", &["timeline", "title", "number", "width", "height", "transcripts", "reference_words", "end_to_end", "sound_tracks"])?;
    let t = open(&config["timeline"], "timeline")?;
    let (n, d) = match (&t["fps"][0], &t["fps"][1], &t["fps"]) {
        (n, d, _) if n.as_u64().is_some_and(|n| n > 0) && d.as_u64().is_some_and(|d| d > 0) => (n.as_u64().unwrap(), d.as_u64().unwrap()),
        (_, _, f) if f.as_u64().is_some_and(|f| f > 0) => (f.as_u64().unwrap(), 1),
        _ => return Err("The timeline has no frame rate".into()),
    };
    let fps = n as f64 / d as f64;
    let clips = list(&t["clips"], "The timeline's clips")?;
    if clips.is_empty() {
        return Err("The timeline is empty, so there is nothing to render".into());
    }
    let (mut ids, mut paths, mut out, mut heard) = (BTreeMap::<String, String>::new(), Map::new(), Vec::new(), Vec::new());
    // What sound-tracks gave.
    let chosen = list(&config["sound_tracks"], "sound_tracks")?;
    let all: Vec<PathBuf> = clips.iter().map(|c| &c["source"]).chain(chosen.iter().map(|e| &e["file"])).map(|f| text(f).into()).collect();
    let lines = |e: &Value| e["left_out"].as_array().into_iter().flatten().map(|t| t["say"].clone()).collect::<Vec<_>>();
    let (mut seen, mut recordings, mut unheard, mut left_out) = (HashMap::new(), BTreeSet::new(), Vec::new(), Vec::<Value>::new());
    let mut ends: HashMap<&str, Vec<(u64, u64)>> = HashMap::new();
    let mut first = None;
    // One after another in the order of the list, so a clip that was trimmed, moved or removed leaves no hole.
    let follow = config["end_to_end"] == true;
    let (mut blocks, mut twice, mut warnings) = (Blocks::default(), None, Vec::new());
    for (i, c) in clips.iter().enumerate() {
        let what = format!("Clip {} of the timeline", i + 1);
        let source = c["source"].as_str().ok_or_else(|| format!("{what} has no source file"))?;
        let track = c["track"].as_str().unwrap_or_default();
        let picture = track.starts_with('V');
        if !picture && !track.starts_with('A') {
            return Err(format!("{what} needs a track such as V1 or A1"));
        }
        if recordings.insert(source) {
            media_file(&c["source"]).map_err(|_| format!("{what} uses a file that was not found: {source}"))?;
        }
        let own = c["audio_track"].as_u64();
        if !picture && !seen.contains_key(&(source, own)) {
            seen.insert((source, own), heard_in(source, own, &tracks::name(Path::new(source), &all), chosen).map_err(|e| format!("{what}: {e}"))?);
        }
        let entry = seen.get(&(source, own)).filter(|_| !picture).unwrap_or(&Value::Null);
        let (file, stream) = (entry["sound"].as_str().unwrap_or(source).to_string(), entry["track"].as_u64().unwrap_or(0));
        if !ids.contains_key(&file) {
            let id = format!("m{}", ids.len() + 1);
            paths.insert(id.clone(), json!(file));
            ids.insert(file.clone(), id);
        }
        let (from, to, at) = (seconds(c, "in", &what)?, seconds(c, "out", &what)?, seconds(c, "at", &what)?);
        let mut frame = c["at_frame"].as_u64().unwrap_or((at * fps).round() as u64);
        let speed = number(c, "speed", 1., 0.01, 100.).map_err(|e| format!("{what}: {e}"))?;
        // The seconds decide. The engine's own frame count is used while it agrees, because it is free of rounding.
        let long = (to - from) / speed * fps;
        let frames = c["frames"].as_u64().filter(|n| (*n as f64 - long).abs() < 0.75).unwrap_or(long.round() as u64);
        if c["frames"].as_u64().is_some_and(|n| n != frames) {
            warnings.push(format!("{what} now lasts {frames} frames, from its in and out times."));
        }
        if to <= from || frames == 0 {
            return Err(format!("{what} ends before it starts"));
        }
        if follow {
            let pair = if c["link"].is_null() { &c["at"] } else { &c["link"] };
            frame = blocks.place(pair.to_string(), track, frames);
        } else if (at * fps - frame as f64).abs() >= 0.75 {
            twice = twice.or(Some(format!("{what} has two places, {at} seconds and frame {frame}. Change both, or leave at_frame out.")));
        }
        ends.entry(track).or_default().push((frame, frame + frames));
        if picture && first.is_none() {
            first = Some(source);
        }
        // Sound comes only from the audio clips. A picture clip's own sound would play a second time.
        out.push(json!({"id": format!("c{}", i + 1), "asset": ids[&file], "track": track, "kind": if picture { "video" } else { "audio" }, "at": frame, "n": frames,
            "src": from, "speed": speed, "mute": picture, "gain": 0, "fit": "contain", "audioTrack": stream}));
        if !picture {
            let at = frame as f64 / fps;
            unheard.extend(tracks::unheard(entry, at, at + frames as f64 / fps, from, speed));
            left_out.extend(lines(entry));
            heard.push((source, file, from, to, at, speed));
        }
    }
    for (track, spans) in &mut ends {
        spans.sort_unstable();
        if spans.windows(2).any(|w| w[1].0 < w[0].1) {
            return Err(format!("Two clips overlap on track {track}. Move one of them, then try again."));
        }
    }
    if let Some(why) = twice {
        return Err(why);
    }
    let tracks: BTreeSet<&str> = ends.keys().copied().collect();
    let frames = ends.values().flatten().map(|s| s.1).max().unwrap_or(0);
    let given = !config["width"].is_null() && !config["height"].is_null();
    let (w, h) = first.filter(|_| !given).and_then(|f| shape(Path::new(f))).unwrap_or((1280, 720));
    let side = |key: &str, own: u32| -> Result<u64> { Ok(number(config, key, own as f64, 16., 16384.)? as u64 / 2 * 2) };
    let (width, height) = (side("width", w)?, side("height", h)?);
    let mut title = config["title"].as_str().unwrap_or("Untitled").to_string();
    if let Some(n) = config["number"].as_u64() {
        title += &format!(" {n}");
    }
    let movie = json!({
        "format": "logiccut.movie/1", "title": title, "width": width, "height": height,
        "rate": if d == 1 { n.to_string() } else { format!("{n}/{d}") },
        "assets": ids.iter().map(|(p, id)| json!({"id": id, "name": tracks::name(Path::new(p), &all)})).collect::<Vec<_>>(),
        "tracks": tracks.iter().map(|t| json!({"id": t, "hidden": false, "mute": false, "gain": 0})).collect::<Vec<_>>(), "clips": out,
    });
    let file = save(&output.join("project.json"), json!({"format": "logiccut.project/1", "movie": movie, "paths": paths, "files": []}).to_string())?;

    // Words by recording, then by time, so each clip looks only at its own part.
    let (mut said, mut language) = (HashMap::<String, Vec<Value>>::new(), Value::Null);
    for one in list(&config["transcripts"], "transcripts")? {
        let doc = open(one, "transcript")?;
        if language.is_null() {
            language = doc["language"].clone();
        }
        let words = said.entry(text(&doc["source"]).to_lowercase()).or_default();
        words.extend(list(&doc["words"], "The transcript's words")?.iter().cloned());
    }
    let start = |w: &Value| w["start"].as_f64().unwrap_or(0.);
    said.values_mut().for_each(|w| w.sort_by(|a, b| start(a).total_cmp(&start(b))));
    let mut words = Vec::new();
    let mut place = |all: &[Value], from: f64, to: f64, at: f64, speed: f64| {
        let first = all.partition_point(|w| start(w) < from - 30.);
        for w in all[first..].iter().take_while(|w| start(w) < to) {
            let (a, b) = (start(w), w["end"].as_f64().unwrap_or(start(w)));
            // A word belongs to a clip when its middle is heard there.
            if (from..to).contains(&((a + b) / 2.)) {
                let mut moved = w.clone();
                moved["start"] = json!(round(at + (a.max(from) - from) / speed));
                moved["end"] = json!(round(at + (b.min(to) - from) / speed));
                words.push(moved);
            }
        }
    };
    if config["reference_words"].is_null() {
        for (source, file, from, to, at, speed) in &heard {
            if let Some(all) = said.get(&file.to_lowercase()).or_else(|| said.get(&source.to_lowercase())) {
                place(all, *from, *to, *at, *speed);
            }
        }
    } else {
        // A multicam timeline runs on the clock of the reference recording, whatever file is heard.
        let doc = open(&config["reference_words"], "transcript")?;
        language = doc["language"].clone();
        let mut all = list(&doc["words"], "The transcript's words")?.to_vec();
        all.sort_by(|a, b| start(a).total_cmp(&start(b)));
        let from = t["starts_at"].as_f64().unwrap_or(0.);
        place(&all, from, from + frames as f64 / fps, 0., 1.);
        // Every recording runs the whole time here, on screen or not, and the main sound may be a cleaned copy.
        unheard = chosen.iter().flat_map(|e| tracks::unheard(e, 0., frames as f64 / fps, from, 1.)).collect();
        left_out = chosen.iter().flat_map(lines).collect();
    }
    words.sort_by(|a, b| start(a).total_cmp(&start(b)));
    let mut told = BTreeSet::new();
    left_out.retain(|t| told.insert(t.to_string()));
    let count = words.len();
    let transcript = save(&output.join("words.json"), json!({"source": null, "language": language, "duration": round(frames as f64 / fps), "words": words}).to_string())?;
    Ok(json!({"project": file, "title": title, "words_file": transcript, "words": count, "language": language, "clips": clips.len(), "recordings": recordings.len(),
        "duration": round(frames as f64 / fps), "frames": frames, "fps": [n, d], "width": width, "height": height, "warnings": warnings,
        "unheard": unheard, "left_out": if left_out.is_empty() { Value::Null } else { json!(left_out) }}))
}

/// make-filler-list: filler suggestions in the form the editor accepts, and the pauses to shorten.
/// Nothing is approved here. Only a person does that.
pub fn fillers(_: &Path, config: &Value) -> Result<Value> {
    only(config, "make-filler-list", &["suggestions", "include", "silences", "words", "script", "unheard", "left_out"])?;
    let pauses = crate::pauses::sort(config)?;
    let every = match config["include"].as_str() {
        None if config["include"].is_null() => false,
        Some("sure") => false,
        Some("all") => true,
        Some("none") => return Ok(json!({"approved": [], "suggested": [], "offered": [], "look": [], "count": 0, "pauses": pauses})),
        _ => return Err("include must be sure, all or none".into()),
    };
    let all = list(&config["suggestions"], "suggestions")?;
    let slim = |s: &Value| json!({"range": s["range"], "text": s["text"]});
    let picked: Vec<_> = all.iter().filter(|s| every || s["confidence"] == "high").map(slim).collect();
    let look: Vec<_> = all.iter().map(|s| json!({"range": s["range"], "text": s["text"], "start": s["start"], "before": s["before"], "after": s["after"], "sure": s["confidence"] == "high", "reason": s["reason"]})).collect();
    Ok(json!({"count": picked.len(), "approved": [], "suggested": picked, "offered": all.iter().map(slim).collect::<Vec<_>>(), "look": look, "pauses": pauses}))
}

/// make-edited-words: the words of an edit, at the times they are heard in the edited file.
pub fn edited_words(output: &Path, config: &Value) -> Result<Value> {
    only(config, "make-edited-words", &["edit", "file", "language"])?;
    let edit = open(&config["edit"], "edit")?;
    let file = media_file(&config["file"])?;
    let words: Vec<Value> = edit["timeline"]["words"].as_array().ok_or("The edit holds no words")?.iter().map(|w| {
        let mut w = w.clone();
        if let Some(m) = w.as_object_mut() {
            m.remove("id");
        }
        w
    }).collect();
    let duration = ff::probe(&file)?.duration;
    let spoken = words.iter().filter_map(|w| w["end"].as_f64()).fold(0., f64::max);
    if spoken > duration + 0.5 {
        return Err("The edited words run past the end of the edited file, so they do not belong together".into());
    }
    let count = words.len();
    let path = save(&output.join("words.json"), json!({"source": file, "language": config["language"], "duration": duration, "words": words}).to_string())?;
    Ok(json!({"words_file": path, "words": count, "duration": duration}))
}

/// make-camera-list: which camera shows whom, in the form the multicam engine reads.
pub fn cameras(_: &Path, config: &Value) -> Result<Value> {
    only(config, "make-camera-list", &["cameras", "shows", "speakers"])?;
    let files = list(&config["cameras"], "cameras")?;
    let empty = Map::new();
    let shows = config["shows"].as_object().unwrap_or(&empty);
    let people: Vec<&str> = list(&config["speakers"], "speakers")?.iter().filter_map(|s| s["id"].as_str().or(s.as_str())).collect();
    if let Some(k) = shows.keys().find(|k| !k.parse::<usize>().is_ok_and(|n| (1..=files.len()).contains(&n))) {
        return Err(format!("There is no camera \"{k}\". Cameras are numbered from 1 to {}", files.len()));
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, f) in files.iter().enumerate() {
        let who = &shows.get(&(i + 1).to_string()).unwrap_or(&Value::Null);
        let who: Vec<&str> = match who {
            Value::String(s) => vec![s],
            v => list(v, "The people on a camera")?.iter().filter_map(Value::as_str).collect(),
        };
        if let Some(p) = who.iter().find(|p| !people.contains(p)) {
            return Err(format!("Nobody in this recording is called \"{p}\". The voices are {}", people.join(", ")));
        }
        seen.extend(who.iter().map(|w| w.to_string()));
        // A camera nobody was named for is the wide shot.
        out.push(json!({"id": format!("Camera {}", i + 1), "file": f, "speakers": who, "wide": who.is_empty()}));
    }
    let mut warnings: Vec<_> = people.iter().filter(|p| !seen.contains(**p)).map(|p| format!("No camera was named for {p}.")).collect();
    // The camera engine would fall back to 30 frames a second, which stutters with any other camera.
    let rates: Vec<_> = files.iter().map(|f| rate(Path::new(text(f)))).collect();
    let first = rates.iter().flatten().next();
    warnings.extend(rates.iter().enumerate().filter(|(_, r)| r.is_none()).map(|(i, _)| format!("The frame rate of Camera {} could not be read.", i + 1)));
    if rates.iter().flatten().any(|r| Some(r) != first) {
        warnings.push("The cameras use different frame rates. The program follows the first one.".into());
    }
    Ok(json!({"cameras": out, "fps": first, "warnings": warnings}))
}

/// make-shot-cards: a shot list as animatic cards. The two engines describe a shot with different names.
pub fn shot_cards(_: &Path, config: &Value) -> Result<Value> {
    only(config, "make-shot-cards", &["shots", "seconds"])?;
    let shots = list(&config["shots"], "shots")?;
    let fixed = config["seconds"].as_f64();
    let mut total = 0.;
    let cards: Vec<_> = shots.iter().enumerate().map(|(i, s)| {
        // Reading speed is a fair first guess at how long a described action lasts.
        let long = fixed.unwrap_or_else(|| (text(&s["description"]).split_whitespace().count() as f64 / 2.5).clamp(2., 8.));
        total += long;
        // The storyboard can only imitate moves inside one picture. Everything else stays still.
        let motion = match text(&s["movement"]) {
            "push_in" => "push_in",
            "pull_out" => "pull_out",
            "pan" => "pan_right",
            "tilt" => "tilt_up",
            _ => "none",
        };
        let who = s["subject"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| text(&s["subject"]).into());
        // Without a label the storyboard would show the shot's internal ID.
        let label = format!("Shot {}, {}", s["number"].as_str().map_or_else(|| (i + 1).to_string(), str::to_string), text(&s["framing"]).replace('_', " "));
        json!({"id": s["id"], "number": s["number"], "scene": s["scene"], "label": label.trim_end_matches([',', ' ']), "title": who, "description": s["description"], "size": s["framing"], "movement": s["movement"], "move": motion,
            "notes": s["reason"], "seconds": round(long)})
    }).collect();
    Ok(json!({"shots": cards, "count": cards.len(), "seconds": round(total)}))
}

/// make-schedule-scenes: the scenes of a breakdown with only what the scheduler reads.
pub fn schedule_scenes(_: &Path, config: &Value) -> Result<Value> {
    only(config, "make-schedule-scenes", &["scenes"])?;
    let (mut scenes, mut skipped) = (Vec::new(), Vec::new());
    for s in list(&config["scenes"], "scenes")? {
        if s["omitted"] == true {
            skipped.push(s["number"].clone());
            continue;
        }
        let mut cast: Vec<&str> = s["items"].as_array().into_iter().flatten().filter(|i| i["category"] == "cast").filter_map(|i| i["name"].as_str()).collect();
        cast.dedup();
        scenes.push(json!({"id": s["scene"], "number": s["number"], "heading": s["heading"], "place": s["place"], "setting": s["setting"], "time": s["time"], "eighths": s["eighths"], "cast": cast}));
    }
    Ok(json!({"scenes": scenes, "count": scenes.len(), "skipped_scenes": skipped}))
}

/// make-library-changes: bins, slate details, name labels and duplicate marks to look at before they are saved.
/// Every file of a group gets the same tag. Nothing says which one is the original.
pub fn library_changes(_: &Path, config: &Value) -> Result<Value> {
    only(config, "make-library-changes", &["clips", "total", "slates", "groups", "topics", "transcripts"])?;
    let clips = list(&config["clips"], "clips")?;
    if config["total"].as_u64().is_some_and(|t| t > clips.len() as u64) {
        return Err(format!("This library holds {} clips, and a workflow organizes {} at a time. Scan fewer folders.", config["total"], clips.len()));
    }
    let same = |p: &str| p.replace('/', "\\").to_lowercase();
    let by_path: HashMap<String, &Value> = clips.iter().filter_map(|c| Some((same(c["path"].as_str()?), &c["id"]))).collect();
    let mut bins: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut tags: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for c in clips {
        let kind = match c["kind"].as_str() { Some("video") => "Video", Some("audio") => "Sound", Some("image") => "Pictures", _ => "Other" };
        bins.entry(format!("Types/{kind}")).or_default().push(c["id"].clone());
    }

    // A clip is about a topic when its name, tags or spoken words hold one of the topic's words.
    let mut spoken: HashMap<String, String> = HashMap::new();
    for t in list(&config["transcripts"], "transcripts")? {
        let doc = open(t, "transcript")?;
        let words: Vec<&str> = doc["words"].as_array().into_iter().flatten().filter_map(|w| w["text"].as_str()).collect();
        spoken.insert(same(text(&doc["source"])), words.join(" "));
    }
    let plain = |t: &str| format!(" {} ", t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    let topics: Vec<(String, Vec<String>)> = match &config["topics"] {
        Value::Null => vec![],
        Value::Object(m) => m.iter().map(|(bin, words)| Ok((bin.clone(), list(words, "The words of a topic")?.iter().filter_map(Value::as_str).map(plain).filter(|w| w.trim() != "").collect()))).collect::<Result<_>>()?,
        _ => return Err("topics must be bin names, each with a list of words".into()),
    };
    let mut why = Vec::new();
    if !topics.is_empty() {
        for c in clips {
            let path = same(text(&c["path"]));
            let about = plain(&format!("{} {} {}", text(&c["name"]), c["tags"], spoken.get(&path).map_or("", |s| s)));
            for (bin, words) in &topics {
                if let Some(w) = words.iter().find(|w| about.contains(w.as_str())) {
                    bins.entry(format!("Topics/{bin}")).or_default().push(c["id"].clone());
                    why.push(json!({"clip": c["id"], "file": c["path"], "bin": bin, "because": w.trim()}));
                }
            }
        }
    }

    let mut described = Vec::new();
    let mut names = Vec::new();
    for s in list(&config["slates"], "slates")? {
        let Some(id) = by_path.get(&same(text(&s["file"]))) else { continue };
        if s["found"] != "slate" && s["found"] != "partial" {
            continue;
        }
        let mut fields = Map::new();
        let mut unsure = s["found"] == "partial";
        for key in ["scene", "take", "roll", "camera", "date"] {
            let f = &s["fields"][key];
            let value = f["value"].as_str().map(str::to_string).or_else(|| Some(f["value"].as_f64()?.to_string()));
            if let Some(v) = value.filter(|v| !v.trim().is_empty()) {
                // A guess is never written down as a fact. It is left for a person to read on the slate.
                if f["guess"] == true { unsure = true } else { fields.insert(key.into(), json!(v)); }
            }
        }
        if let Some(scene) = fields.get("scene").and_then(Value::as_str) {
            bins.entry(format!("Scenes/Scene {}", scene.replace('/', "-"))).or_default().push((*id).clone());
            let take = fields.get("take").and_then(Value::as_str).map_or(String::new(), |t| format!(" take {t}"));
            let camera = fields.get("camera").and_then(Value::as_str).map_or(String::new(), |c| format!(" camera {c}"));
            let label = format!("Scene {scene}{take}{camera}");
            fields.insert("label".into(), json!(label));
            names.push(json!({"clip": id, "file": s["file"], "label": label}));
        }
        if unsure {
            tags.entry("Check slate").or_default().push((*id).clone());
        }
        if !fields.is_empty() {
            described.push(json!({"do": "describe", "clips": [id], "fields": fields}));
        }
    }
    let mut copies = Vec::new();
    for g in list(&config["groups"], "groups")? {
        let files = g["others"].as_array().map_or(&[][..], |o| o);
        let each = |key: &str| files.iter().map(|o| o[key].clone()).collect::<Vec<_>>();
        tags.entry(if g["kind"] == "exact" { "Same file twice" } else { "Looks alike" }).or_default().extend(each("id"));
        copies.push(json!({"kind": g["kind"], "clips": each("id"), "files": each("path")}));
    }
    let mut changes: Vec<Value> = bins.iter().map(|(bin, ids)| json!({"do": "add_to_bin", "bin": bin, "clips": ids})).collect();
    changes.extend(tags.iter().map(|(tag, ids)| json!({"do": "tag", "tags": [tag], "clips": ids})));
    changes.extend(described);
    Ok(json!({"changes": changes, "bins": bins.iter().map(|(b, c)| json!({"bin": b, "clips": c.len()})).collect::<Vec<_>>(), "labels": names, "duplicates": copies, "topics": why, "clips": clips.len(),
        "note": "Files keep their names and places. Labels, bins and tags are saved in a copy of the library."}))
}

/// make-delivery-check: one list of everything that was checked about each delivered file.
pub fn delivery_check(output: &Path, config: &Value) -> Result<Value> {
    only(config, "make-delivery-check", &["files", "qc", "captions", "allow"])?;
    let files = list(&config["files"], "files")?;
    if files.is_empty() {
        return Err("There are no delivered files to check".into());
    }
    let allow: BTreeSet<&str> = list(&config["allow"], "allow")?.iter().filter_map(Value::as_str).collect();
    let mut rows = Vec::new();
    let mut add = |file: &str, check: &str, ok: Option<bool>, detail: String| rows.push(json!({"file": file, "check": check, "passed": ok, "detail": detail}));
    for f in files {
        let name = text(&f["file"]);
        let c = &f["checked"];
        let there = f["path"].as_str().is_some_and(|p| std::fs::metadata(p).is_ok_and(|m| Some(m.len()) == f["bytes"].as_u64()));
        add(name, "File", Some(there), if there { format!("{} bytes", f["bytes"]) } else { "The file is missing or its size changed".into() });
        match f["loudness_on_target"].as_bool() {
            Some(ok) => add(name, "Loudness", Some(ok), if ok { "On target".into() } else { "Not on target".into() }),
            None => add(name, "Loudness", None, "No loudness target was set for this file".into()),
        }
        if !c["video_codec"].is_null() {
            let tags: Vec<_> = ["color_primaries", "color_transfer", "color_matrix"].iter().map(|k| text(&c[*k])).collect();
            let known = tags.iter().all(|t| !t.is_empty() && *t != "unknown");
            add(name, "Color labels", Some(known), if known { tags.join(", ") } else { "Players may guess the color, because its labels are missing".into() });
        }
        match list(&config["qc"], "qc")?.iter().find(|q| text(&q["file"]).eq_ignore_ascii_case(text(&f["path"]))) {
            None => add(name, "Picture and sound", None, "This file was not checked for faults".into()),
            Some(q) => {
                let flags: Vec<_> = q["flags"].as_array().into_iter().flatten().filter(|g| !allow.contains(text(&g["type"]))).collect();
                if flags.is_empty() { add(name, "Picture and sound", Some(true), "No black, frozen or silent parts found".into()) }
                for g in flags {
                    add(name, "Picture and sound", Some(false), format!("{} from {} to {} seconds", text(&g["type"]).replace('_', " "), g["start"], g["end"]));
                }
            }
        }
    }
    let captions = &config["captions"];
    if captions.is_null() {
        add("Captions", "Captions", None, "No caption file was given".into());
    } else {
        let flags = captions["flags"].as_array().map_or(0, Vec::len);
        add("Captions", "Captions", Some(flags == 0), if flags == 0 { "Every caption can be read in time".into() } else { format!("{flags} captions need a look") });
    }
    let failed = rows.iter().filter(|r| r["passed"] == false).count();
    let open = rows.iter().filter(|r| r["passed"].is_null()).count();
    let report = json!({"checks": rows, "passed": failed == 0, "problems": failed, "not_checked": open});
    let file = save(&output.join("delivery-check.json"), serde_json::to_string_pretty(&report).unwrap_or_default())?;
    let mut result = report;
    result["report"] = json!(file);
    Ok(result)
}
