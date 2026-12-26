//! The job that listens to a recording and writes the first speakers.json.
use crate::{
    again,
    copy::{self, Copy},
    document::{self, fingerprint, project, unnamed, Document, Speaker, Turn},
    edit::tidy,
    engine::{BuiltIn, Engine, Program, Recording},
    math::{cholesky, whiten, Random, Stats, DIM},
    reliability::{self, Problem, UNSURE},
    sound::{self, frames, FPS},
    voices::{differ, Features, Limits},
};
use media_core::{ff, media_file, number, originals::Originals, round, Result};
use serde_json::{json, Value};
use std::{
    fs::File,
    hash::{BuildHasher, Hasher},
    path::{Path, PathBuf},
    time::Instant,
};

pub const MOST_PEOPLE: usize = 6;

fn whole(config: &Value, key: &str, default: usize, low: usize, high: usize) -> Result<usize> {
    let n = number(config, key, default as f64, low as f64, high as f64)?;
    if n.fract() != 0. {
        return Err(format!("{key} must be a whole number"));
    }
    Ok(n as usize)
}

fn limits(config: &Value) -> Result<Limits> {
    let exact = if config["people"].is_null() { None } else { Some(whole(config, "people", 2, 1, MOST_PEOPLE)?) };
    let (least, most) = match exact {
        Some(n) => (n, n),
        None => (whole(config, "least_people", 1, 1, MOST_PEOPLE)?, whole(config, "most_people", MOST_PEOPLE, 1, MOST_PEOPLE)?),
    };
    if least > most {
        return Err("least_people cannot be more than most_people".into());
    }
    let overlap = match &config["overlap"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err("overlap must be true or false".into()),
    };
    Ok(Limits { least, most, join: number(config, "join", 1., 0.3, 3.)?, overlap })
}

fn unlike_anything_else() -> u64 {
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u128(std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos()));
    h.finish() | 1
}

struct Heard {
    speaker: usize,
    frames: Vec<usize>,
}

/// The frames of every turn, leaving out talking over each other where there is anything else.
fn alone(doc: &Document, features: &Features) -> Vec<Heard> {
    let n = features.rows.len();
    let mut busy = vec![0u8; n];
    let range = |t: &Turn| frames(t.start).min(n)..frames(t.end).min(n);
    for t in &doc.turns {
        busy[range(t)].iter_mut().for_each(|b| *b = b.saturating_add(1));
    }
    doc.turns.iter().map(|t| {
        let all: Vec<usize> = range(t).filter(|i| features.speech[*i]).collect();
        let one: Vec<usize> = all.iter().copied().filter(|i| busy[*i] == 1).collect();
        let speaker = doc.speakers.iter().position(|s| s.id == t.speaker).unwrap();
        Heard { speaker, frames: if one.len() >= 15 { one } else { all } }
    }).collect()
}

/// Put each turn on a map of this recording, where one voice's turns lie close together.
fn places(heard: &[Heard], features: &Features, people: usize) -> Vec<Vec<f32>> {
    let mut own = vec![(Stats::default(), 0., 0.); people];
    for (h, i) in heard.iter().flat_map(|h| h.frames.iter().map(move |i| (h, *i))) {
        own[h.speaker].0.add(&features.rows[i]);
        if let Some(p) = features.pitch[i] {
            own[h.speaker].1 += p as f64;
            own[h.speaker].2 += 1.;
        }
    }
    let total: f64 = own.iter().map(|o| o.0.count).sum::<f64>().max(1.);
    let mut usual = [0f64; DIM * (DIM + 1) / 2];
    for o in &own {
        usual.iter_mut().zip(o.0.covariance()).for_each(|(u, c)| *u += c * o.0.count / total);
    }
    (0..DIM).for_each(|i| usual[i * (i + 1) / 2 + i] += 1e-3);
    let shape = cholesky(&usual);
    heard.iter().map(|h| {
        if h.frames.is_empty() {
            return vec![];
        }
        let mut stats = Stats::default();
        h.frames.iter().for_each(|i| stats.add(&features.rows[*i]));
        let pitches: Vec<f64> = h.frames.iter().filter_map(|i| features.pitch[*i]).map(|p| p as f64).collect();
        let usual_pitch = own[h.speaker].1 / f64::max(own[h.speaker].2, 1.);
        // Four frames' worth of the speaker's usual pitch steadies very short turns.
        let pitch = (pitches.iter().sum::<f64>() + 4. * usual_pitch) / (pitches.len() + 4) as f64;
        whiten(&shape, &stats.mean()).into_iter().chain([pitch / 0.3]).map(|v| v as f32).collect()
    }).collect()
}

fn letter(i: usize) -> String {
    let last = char::from(b'A' + (i % 26) as u8);
    if i < 26 { last.into() } else { letter(i / 26 - 1) + &last.to_string() }
}

/// A letter nobody has had, and that no name could be mistaken for.
pub fn next_letter(letters: &mut usize, speakers: &[Speaker]) -> String {
    loop {
        let id = letter(*letters);
        *letters += 1;
        if !speakers.iter().filter_map(|s| s.name.as_ref()).any(|n| document::key(n) == document::key(&unnamed(&id))) {
            return id;
        }
    }
}

/// Everything there is to know about one track's sound.
fn listen(source: &Path, track: usize, copy: Option<File>) -> Result<(Features, Vec<Problem>)> {
    let probe = ff::probe(source)?;
    if probe.audio.is_empty() {
        return Err("This recording has no sound, so there is nobody to find".into());
    }
    let length = *probe.audio.get(track).ok_or(format!("This recording has {} audio track(s)", probe.audio.len()))?;
    let (sound, problems) = sound::read(source, track, probe.start, length, copy)?;
    Ok((Features::of(sound), problems))
}

/// Listen again to put every turn in its place, for matching turns. Places are never saved, because
/// the distances between voices come out alike in another recording of the same people. With saved
/// ones, 5 of 10 groups of three test voices were picked out of the ten by another recording alone,
/// where chance gives 1.
pub fn measure(doc: &mut Document) -> Result<()> {
    let (features, _) = listen(&doc.recording()?, doc.track, None)?;
    let places = places(&alone(doc, &features), &features, doc.speakers.len());
    doc.turns.iter_mut().zip(places).for_each(|(t, p)| t.place = p);
    Ok(())
}

/// How different each two speakers sound, in three steps for the same reason.
fn apart(doc: &Document, features: &Features) -> Vec<(String, String, f32)> {
    let heard = alone(doc, features);
    let own: Vec<Vec<usize>> = (0..doc.speakers.len()).map(|s| {
        heard.iter().filter(|h| h.speaker == s).flat_map(|h| h.frames.iter().copied()).collect()
    }).collect();
    let (mut out, mut random) = (Vec::new(), Random(7));
    for i in 0..own.len() {
        for j in 0..i {
            let step = reliability::step(differ(&own[i], &own[j], &features.rows, &features.pitch, &mut random));
            out.push((doc.speakers[j].id.clone(), doc.speakers[i].id.clone(), step));
        }
    }
    out
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    let started = Instant::now();
    let source = media_file(&config["file"])?;
    let project = project(config)?;
    let limits = limits(config)?;
    let pause = number(config, "pause", 0.3, 0., 3.)?;
    let track = whole(config, "track", 0, 0, 63)?;
    document::room_for(output, &[document::FILE])?;
    let given: Vec<PathBuf> = ["file", "previous", "transcript"].iter().filter_map(|k| media_file(&config[k]).ok()).collect();
    let originals = Originals::of(given);
    let print = fingerprint(&source)?;
    let words = document::words(config)?;
    let earlier = again::open(config, &source, track, &print)?;
    let mut engine: Box<dyn Engine> = match config["engine"].as_str() {
        None if config["engine"].is_null() => Box::new(BuiltIn { pause }),
        Some("built-in") => Box::new(BuiltIn { pause }),
        Some("program") => Box::new(Program::from_environment()?),
        _ => return Err("engine must be built-in or program".into()),
    };
    // Nothing about the settings can be wrong any more. What still fails says what was found here too.
    let mut left = copy::leftovers();
    let mut copy = None;
    let mut hear = |copy: &mut Option<Copy>| -> Result<_> {
        if engine.wants_sound() {
            *copy = Some(Copy::new()?);
        }
        let (features, problems) = listen(&source, track, copy.as_ref().map(Copy::file).transpose()?)?;
        if let Some(copy) = copy {
            copy.finish()?;
        }
        let (duration, read) = (features.rows.len() as f64 / FPS, started.elapsed().as_secs_f64());
        let audio = copy.as_ref().map(|c| c.path.as_path());
        let turns = engine.hear(&Recording { duration, features: &features, audio }, &limits)?;
        Ok((features, problems, duration, read, turns))
    };
    let heard = hear(&mut copy);
    left.extend(copy.as_mut().and_then(Copy::clear));
    let about = |e| left.iter().fold(e, |e, l| format!("{e} {}: {}", l["file"].as_str().unwrap_or(""), l["text"].as_str().unwrap_or("")));
    let (features, mut problems, duration, read, mut turns) = heard.map_err(about)?;
    turns.sort_by(|a, b| a.start.total_cmp(&b.start));
    // Letters go to speakers in the order they are first heard.
    let mut order: Vec<usize> = Vec::new();
    for t in &mut turns {
        t.speaker = order.iter().position(|o| *o == t.speaker).unwrap_or_else(|| {
            order.push(t.speaker);
            order.len() - 1
        });
    }
    let mut doc = Document::new(project, &source);
    doc.analysis = format!("{:016x}", unlike_anything_else());
    (doc.size, doc.fingerprint) = print;
    (doc.track, doc.duration) = (track, round(duration));
    (doc.engine, doc.trained_model) = (engine.name(), engine.trained());
    doc.speakers = (0..order.len()).map(|i| Speaker { id: letter(i), name: None, seconds: 0., turns: 0 }).collect();
    doc.letters = order.len();
    doc.next_turn = turns.len() + 1;
    doc.turns = turns.iter().enumerate().map(|(i, t)| Turn {
        id: format!("t{:04}", i + 1),
        speaker: letter(t.speaker),
        start: round(t.start),
        end: round(t.end),
        uncertainty: t.uncertainty.map(round),
        overlap: 0.,
        by: "program".into(),
        place: vec![],
    }).collect();
    let words_from = match (&words, &earlier) {
        (Some(_), _) => json!("settings"),
        (None, Some(old)) if !old.words.is_empty() => json!("previous"),
        _ => Value::Null,
    };
    doc.words = words.or_else(|| earlier.as_ref().map(|old| old.words.clone())).unwrap_or_default();
    match &earlier {
        Some(old) => again::keep(&mut doc, old),
        None => {
            tidy(&mut doc);
        }
    }
    let mut kept = json!({});
    originals.record(&mut kept);
    if kept["original_preserved"] == false {
        problems.push(Problem { text: "The recording or another file this job used changed while it ran. Run it again.".into(), serious: true });
    }
    doc.facts.apart = apart(&doc, &features);
    doc.facts.over_noise = Some(features.over_noise);
    doc.facts.people_given = limits.least == limits.most;
    doc.facts.problems = problems;
    doc.refresh();
    let file = doc.save(output).map_err(about)?;
    let mut result = summary(&doc, &file);
    result["preset"] = json!("diarize");
    result["voices"] = doc.facts.apart.iter().map(|(a, b, d)| json!({"a": a, "b": b, "alike": *d < reliability::CLOSE})).collect();
    result["speech_over_background_db"] = json!(round(features.over_noise as f64));
    result["words_from"] = words_from;
    result["leftover_sound"] = json!(left);
    result["reading_seconds"] = json!(round(read));
    result["total_seconds"] = json!(round(started.elapsed().as_secs_f64()));
    for (key, value) in kept.as_object().into_iter().flatten() {
        result[key] = value.clone();
    }
    Ok(result)
}

/// What every job tells about a document: people and turns without the private map.
pub fn summary(doc: &Document, file: &Path) -> Value {
    let turns: Vec<Value> = doc.turns.iter().map(|t| {
        json!({"id": t.id, "speaker": t.speaker, "start": t.start, "end": t.end, "uncertainty": t.uncertainty, "overlap": t.overlap, "by": t.by,
            "check": t.by == "program" && t.uncertainty.is_none_or(|u| u >= UNSURE)})
    }).collect();
    let speakers: Vec<Value> = doc.speakers.iter().map(|s| {
        json!({"id": s.id, "name": s.name, "label": doc.label(&s.id), "seconds": s.seconds, "turns": s.turns})
    }).collect();
    json!({"speakers_file": file, "project": doc.project, "analysis": doc.analysis, "revision": doc.revision, "source": doc.source,
        "duration": doc.duration, "engine": {"name": doc.engine, "trained_model": doc.trained_model}, "speakers": speakers,
        "turns": turns, "words": doc.words.len(), "words_without_speaker": doc.words.iter().filter(|w| w.speaker.is_none()).count(),
        "reliability": doc.reliability, "review_required": true})
}
