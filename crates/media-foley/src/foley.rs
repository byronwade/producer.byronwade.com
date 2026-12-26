//! Foley placed at given times, along a walk, or where a tracked point lands. One stem for each kind of sound.
use crate::{
    audio::Format,
    choice, contacts, db,
    dsp::Rng,
    hits::{make, outdoors, KINDS, MATERIALS, SURFACES},
    local_path, number, round, seed,
    space::{place, sides, Room, ROOMS},
    wav::{mix, Writer},
    whole, words, Result,
};
use serde_json::{json, Map, Value};
use std::{collections::VecDeque, path::Path};

const MOST: usize = 20000;
/// Four hours, in seconds.
const LONGEST: f64 = 14400.;

struct Event {
    time: f64,
    kind: &'static str,
    surface: String,
    weight: f64,
    distance: f64,
    pan: f64,
    level: f64,
    seconds: Option<f64>,
    /// Which performance of the sound. Moving an event keeps its take.
    take: u32,
    from: &'static str,
    confidence: Option<f64>,
}

impl Event {
    /// When a sound of set length is over. Hits have no set length and simply ring out.
    fn end(&self) -> f64 {
        self.time
            + match self.kind {
                "cloth" => self.seconds.unwrap_or(0.45),
                // A whoosh passes its mark about halfway through.
                "whoosh" => self.seconds.unwrap_or(0.5) * 0.52,
                _ => 0.,
            }
    }
}

/// What came of a motion track.
struct Landings {
    used: usize,
    early: usize,
    held: bool,
    offset: f64,
    /// Where the track starts in the new file, in seconds.
    start: f64,
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let seed = seed(config)?;
    let rate = number(config, "sample_rate", 48000., 8000., 192000.)?.round() as u32;
    let vary = number(config, "variation", 0.5, 0., 1.)?;
    let gain = number(config, "gain_db", 0., -40., 40.)?;
    let room = choice(config, "room", "auto", &ROOMS)?;
    let mut ignored = Vec::new();
    let mut events = Vec::new();
    if let Some(list) = list(config, "events")? {
        for e in list {
            events.push(event(e, time(e, "time")?, seed, "event", &mut ignored)?);
        }
    }
    if let Some(list) = list(config, "walks")? {
        for w in list {
            walk(w, seed, &mut events, &mut ignored)?;
        }
    }
    let mut landed = None;
    if !config["motion"].is_null() {
        landed = Some(motion(&config["motion"], seed, &mut events, &mut ignored)?);
    }
    if events.is_empty() {
        return Err(match landed {
            Some(Landings { early: 1.., .. }) => "Every landing in this motion track falls before the start. Check the offset.",
            Some(_) => "No landing was found in this motion track. Place the sounds by hand, or track the foot or object itself.",
            None => "Add at least one sound: events, walks or motion",
        }
        .into());
    }
    if events.len() > MOST {
        return Err(format!("Use at most {MOST} sounds at once"));
    }
    events.sort_by(|a, b| a.time.total_cmp(&b.time));

    let last = events.iter().map(Event::end).fold(0., f64::max);
    let length = number(config, "length", (last + 3.).ceil().min(LONGEST), 0.1, LONGEST)?;
    let total = (length * rate as f64).round() as usize;
    let late = events.iter().filter(|e| e.time >= length).count();
    let cut = events.iter().filter(|e| e.time < length && e.end() > length).count();
    let mut stems = Vec::new();
    let mut names = Vec::new();
    for kind in KINDS {
        let part: Vec<&Event> = events.iter().filter(|e| e.kind == kind && e.time < length).collect();
        if !part.is_empty() {
            stems.push(stem(&output.join(format!("{kind}.wav")), &part, rate, total, vary, room, seed)?);
            names.push((kind, part.len()));
        }
    }
    if stems.is_empty() {
        return Err("Every sound falls after the end. Make the length longer.".into());
    }
    let mut whole = mix(&mut stems, &output.join("mix.wav"))?;
    // One change of level for every stem, so they still add up to the mix.
    let peak = whole.peak.max(stems.iter().map(|s| s.peak).fold(0., f32::max)) as f64;
    let wanted = 10f64.powf(gain / 20.);
    let level = wanted.min(10f64.powf(-1. / 20.) / peak.max(1e-9));
    if level != 1. {
        stems.iter_mut().chain([&mut whole]).try_for_each(|w| w.scale(level))?;
    }
    let files = stems
        .into_iter()
        .zip(names)
        .map(|(w, (kind, count))| {
            let mut v = w.finish()?;
            v["kind"] = kind.into();
            v["sounds"] = count.into();
            Ok(v)
        })
        .collect::<Result<Vec<_>>>()?;
    let list: Vec<Value> = events
        .iter()
        .map(|e| {
            let mut v = json!({
                "time": fine(e.time), "kind": e.kind, "weight": fine(e.weight), "distance": fine(e.distance), "pan": fine(e.pan),
                "level_db": e.level, "take": e.take, "from": e.from,
            });
            if !e.surface.is_empty() {
                v["surface"] = json!(e.surface);
            }
            if let Some(s) = e.seconds {
                v["duration"] = json!(s);
            }
            if let Some(c) = e.confidence {
                v["confidence"] = json!(round(c));
            }
            v
        })
        .collect();
    let mut notes: Vec<String> = Vec::new();
    if let Some(l) = landed.as_ref().filter(|l| l.used > 0 && l.start > 600.) {
        notes.push(format!("The motion track starts {:.0} minutes in, so the file opens with that much silence. If the track uses timecode, set offset to {} to start it at zero.", l.start / 60., l.offset - l.start.floor()));
    }
    if landed.as_ref().is_some_and(|l| l.held) {
        notes.push("This footage repeats pictures to fit its frame rate, so landings can be missed or a frame or two off. Check them against the picture.".into());
    }
    if cut > 0 {
        notes.push("A sound is still going when the file ends. Make the length longer to hear all of it.".into());
    }
    let mixed = whole.finish()?;
    let mut result = json!({
        "preset": "foley", "output": mixed["output"], "mix": mixed, "stems": files, "events": list, "duration": total as f64 / rate as f64,
        "sample_rate": rate, "seed": seed, "variation": vary, "room": room, "turned_down_db": round(db((wanted / level).powi(2))),
        "ignored_words": ignored, "notes": notes, "after_the_end": late, "cut_at_the_end": cut, "synthetic": true, "review_required": landed.is_some(),
    });
    if let Some(l) = landed {
        result["landings"] = l.used.into();
        result["landings_before_the_start"] = l.early.into();
        result["repeated_frames"] = l.held.into();
    }
    Ok(result)
}

/// Fine enough that handing the list back makes the same sound.
fn fine(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

fn list<'a>(config: &'a Value, key: &str) -> Result<Option<&'a Vec<Value>>> {
    match &config[key] {
        Value::Null => Ok(None),
        Value::Array(l) => Ok(Some(l)),
        _ => Err(format!("{key} must be a list")),
    }
}

fn time(v: &Value, key: &str) -> Result<f64> {
    v[key].as_f64().filter(|t| (0.0..=LONGEST).contains(t)).ok_or_else(|| format!("{key} must be a time in seconds from the start"))
}

fn event(v: &Value, time: f64, seed: u64, from: &'static str, ignored: &mut Vec<String>) -> Result<Event> {
    let mut all: Map<String, Value> = Map::new();
    match &v["description"] {
        Value::Null => {}
        Value::String(text) => {
            let (known, lost) = words::sound(text, v["kind"].as_str());
            // A walk is footsteps whatever else is said. Anything else has to be named, or a stray word would become a footstep.
            let named = from == "walk" || !v["kind"].is_null() || known.contains_key("kind");
            if known.is_empty() || !named {
                return Err(format!("\"{text}\" does not name a sound. Try footsteps, impact, cloth or whoosh."));
            }
            all = known;
            lost.into_iter().for_each(|w| if !ignored.contains(&w) { ignored.push(w) });
        }
        _ => return Err("description must be text".into()),
    }
    // What is set by hand wins over the description.
    all.extend(v.as_object().ok_or("Each sound must be a set of settings")?.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())));
    let all = Value::Object(all);
    let kind = choice(&all, "kind", "footstep", &KINDS)?;
    let kind = *KINDS.iter().find(|k| **k == kind).unwrap();
    let surface = match kind {
        "footstep" => choice(&all, "surface", "wood", &SURFACES)?,
        "impact" => choice(&all, "surface", "wood", &MATERIALS)?,
        _ => "",
    };
    let named = format!("{kind} {:.0}", time * 1e6);
    Ok(Event {
        time,
        kind,
        surface: surface.into(),
        weight: number(&all, "weight", 0.5, 0., 1.)?,
        distance: number(&all, "distance", 2., 0.3, 200.)?,
        pan: number(&all, "pan", 0., -1., 1.)?,
        level: number(&all, "level_db", 0., -60., 24.)?,
        seconds: if all["duration"].is_null() || kind == "footstep" || kind == "impact" { None } else { Some(number(&all, "duration", 0.5, 0.05, 10.)?) },
        take: whole(&all, "take", (Rng::part(seed, &named).next() >> 32) as usize, u32::MAX as f64)? as u32,
        from,
        confidence: all["confidence"].as_f64(),
    })
}

/// Regular steps with a little human unevenness, left and right feet slightly different.
fn walk(w: &Value, seed: u64, events: &mut Vec<Event>, ignored: &mut Vec<String>) -> Result<()> {
    let (start, end) = (time(w, "start")?, time(w, "end")?);
    let pace = number(w, "steps_per_minute", 108., 20., 260.)?;
    let loose = number(w, "looseness", 0.3, 0., 1.)?;
    if end <= start {
        return Err("A walk must end after it starts".into());
    }
    if (end - start) * pace / 60. > MOST as f64 {
        return Err("This walk is too long".into());
    }
    let sample = event(w, start, seed, "walk", ignored)?;
    if sample.kind != "footstep" {
        return Err("A walk is made of footsteps".into());
    }
    let to = number(w, "distance_end", sample.distance, 0.3, 200.)?;
    let across = number(w, "pan_end", sample.pan, -1., 1.)?;
    let mut rng = Rng::part(seed, &format!("walk {start}"));
    let beat = 60. / pace;
    let mut i = 0;
    while start + i as f64 * beat <= end {
        let off = if i == 0 { 0. } else { rng.noise() * 0.07 * beat * loose };
        let at = (start + i as f64 * beat + off).min(end);
        let t = (at - start) / (end - start);
        let mut e = event(w, at, seed, "walk", ignored)?;
        e.weight = (e.weight + if i % 2 == 0 { 0.03 } else { -0.03 } + 0.12 * loose * rng.noise()).clamp(0., 1.);
        // Distance feels even when it changes by equal ratios.
        e.distance = sample.distance * (to / sample.distance).powf(t);
        e.pan = (sample.pan + (across - sample.pan) * t + if i % 2 == 0 { 0.03 } else { -0.03 }).clamp(-1., 1.);
        events.push(e);
        i += 1;
    }
    Ok(())
}

fn motion(m: &Value, seed: u64, events: &mut Vec<Event>, ignored: &mut Vec<String>) -> Result<Landings> {
    let saved;
    let track = if m["track"].is_string() {
        let text = std::fs::read_to_string(local_path(&m["track"])?).map_err(|_| "This motion track cannot be opened")?;
        saved = serde_json::from_str(&text).map_err(|_| "This motion track cannot be read")?;
        &saved
    } else {
        &m["track"]
    };
    let sound = if m["sound"].is_null() { json!({}) } else { m["sound"].clone() };
    let offset = number(m, "offset", 0., -1e10, 1e10)?;
    let width = number(m, "frame_width", 0., 0., 1e6)?;
    let sure = number(m, "min_confidence", 0.4, 0., 1.)?;
    let points = contacts::read(track)?;
    let (found, held) = contacts::find(&points);
    let first = points.iter().flatten().next().map_or(0., |p| p.time);
    let mut out = Landings { used: 0, early: 0, held, offset, start: first + offset };
    for c in found.iter().filter(|c| c.confidence >= sure) {
        let at = c.time + offset;
        if at < 0. {
            out.early += 1;
            continue;
        }
        if at > LONGEST {
            return Err(format!("This motion track has a landing {at:.0} seconds in, past the limit of four hours. If it uses timecode or clock times, set offset to {} to start it at zero.", -first.floor()));
        }
        let mut e = event(&sound, at, seed, "motion", ignored)?;
        // Harder landings sound heavier and louder.
        e.weight = (e.weight + 0.3 * (c.strength - 0.8)).clamp(0., 1.);
        e.level = round((e.level + 12. * (c.strength.max(0.1)).log10()).max(-60.));
        if width > 0. && sound["pan"].is_null() {
            e.pan = ((c.x / width * 2. - 1.) * 0.8).clamp(-1., 1.);
        }
        e.confidence = Some(c.confidence);
        events.push(e);
        out.used += 1;
    }
    Ok(out)
}

fn stem(path: &Path, events: &[&Event], rate: u32, total: usize, vary: f64, room: &str, seed: u64) -> Result<Writer> {
    const BLOCK: usize = 4096;
    let mut out = Writer::create(path.into(), Format::stereo(rate))?;
    let mut walls = Room::new(room, rate as f64);
    // Sounds still playing: left, right, and what goes to the room.
    let mut ahead: VecDeque<[f64; 3]> = VecDeque::new();
    let mut waiting = events.iter().peekable();
    // A whoosh starts before its mark, so look a little past this block.
    let early = |e: &Event| if e.kind == "whoosh" { (e.seconds.unwrap_or(0.5) * rate as f64) as usize } else { 0 };
    let reach = events.iter().map(|e| early(e)).max().unwrap_or(0);
    let mut block = Vec::with_capacity(BLOCK * 2);
    let (mut at, mut quiet) = (0, true);
    while at < total {
        let n = BLOCK.min(total - at);
        while let Some(e) = waiting.next_if(|e| ((e.time * rate as f64).round() as usize) < at + n + reach) {
            let rng = Rng::part(seed ^ (e.take as u64) << 20, e.kind);
            let mut hit = make(e.kind, &e.surface, e.weight, vary, e.seconds, rate as f64, rng);
            let send = place(&mut hit.samples, rate as f64, e.distance) * if room == "auto" && outdoors(&e.surface) { 0. } else { 1. };
            let level = 10f64.powf(e.level / 20.);
            let side = sides(e.pan);
            // Before the start of the file there is nothing to hear.
            let from = (e.time * rate as f64).round() as i64 - hit.mark as i64 - at as i64;
            let skip = (-from).max(0) as usize;
            let from = from.max(0) as usize;
            let need = from + hit.samples.len().saturating_sub(skip);
            if ahead.len() < need {
                ahead.resize(need, [0.; 3]);
            }
            for (a, x) in ahead.range_mut(from..need).zip(&hit.samples[skip.min(hit.samples.len())..]) {
                *a = [a[0] + x * level * side[0], a[1] + x * level * side[1], a[2] + x * level * send];
            }
            quiet = false;
        }
        block.clear();
        if quiet && ahead.is_empty() {
            block.resize(n * 2, 0.);
        } else {
            let mut loudest = 0f64;
            for _ in 0..n {
                let [l, r, s] = ahead.pop_front().unwrap_or_default();
                let wet = walls.as_mut().map_or([0.; 2], |w| w.run(s));
                loudest = loudest.max(wet[0].abs()).max(wet[1].abs());
                block.extend([(l + wet[0]) as f32, (r + wet[1]) as f32]);
            }
            quiet = ahead.is_empty() && loudest < 1e-7;
        }
        out.write(&block)?;
        at += n;
    }
    Ok(out)
}
