//! Track a subject a person boxed, with a confidence for every frame. Corrections are kept
//! as keyframes: tracking starts afresh from each one, forward and back.
use crate::{
    choice, earlier, fine, follow::{Doubt, Follower, Trust}, keep_corrections, list, mark, matcher::Pyramid, media_file, micros, number, own, read_json, round, time_of, times, unused,
    video::{self, Frame, Reader, Shots},
    Rect, Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Placed by a person.
    Person,
    Found,
    /// Out of sight between two sightings; the box is a straight line between them.
    Guess,
    /// Not in the picture, or not known. No box.
    Lost,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Person => "person",
            State::Found => "found",
            State::Guess => "guess",
            State::Lost => "lost",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub at: Option<Rect>,
    pub confidence: f64,
    pub state: State,
    pub trust: Trust,
}

/// Said with every result, because no number here can stand in for a person's eyes.
pub const WATCH: &str = "This follows by appearance only. It cannot tell people or things that look alike apart, and it may move to another one without noticing. Watch the whole result before you use it. Confidence says how well the picture matches, not who it is.";

const NONE: Row = Row { at: None, confidence: 0., state: State::Lost, trust: Trust::NONE };

pub struct Track {
    pub times: Vec<f64>,
    /// First frame of each new shot.
    pub cuts: Vec<usize>,
    pub rows: Vec<Row>,
    /// Part of the video could not be read.
    pub damaged: bool,
    /// Frames in which something was much like the subject but was not followed, and where.
    passed_by: BTreeMap<usize, Rect>,
    /// Where this may be someone else, followed or not. None in tracks from before this was kept.
    pub unsure: Option<Vec<Value>>,
}

/// More than four and a half hours at 60 frames a second.
const MOST: usize = 1_000_000;

/// A person's word about one moment: where the subject is, or that it cannot be seen.
#[derive(Clone, Copy)]
struct Key {
    time: f64,
    at: Option<Rect>,
}

/// One run through frames in one direction.
struct Run {
    follower: Option<Follower>,
    unseen: Option<f64>,
    wait: f64,
}

impl Run {
    /// Follow into the next frame, writing its row. False once the subject is lost for good.
    fn step(&mut self, f: &Frame, size: (usize, usize), rows: &mut [Row], i: usize, back: bool) -> (bool, Option<Rect>) {
        let Some(follower) = &mut self.follower else { return (false, None) };
        let s = follower.step(&Pyramid::new(&f.data, size), f.cut);
        for k in 1..=s.undo {
            let j = if back { i + k } else { i - k };
            rows[j] = Row { state: State::Lost, confidence: rows[j].confidence.min(0.49), ..NONE };
        }
        rows[i] = Row { at: s.found.then_some(s.place), confidence: s.confidence, state: if s.found { State::Found } else { State::Lost }, trust: s.trust };
        if s.found {
            self.unseen = None;
        } else if (f.time - *self.unseen.get_or_insert(f.time)).abs() >= self.wait {
            self.follower = None;
        }
        (self.follower.is_some(), s.unsure)
    }
}

/// Wide enough that a small subject still has detail, small enough to be quick.
fn working_size(info: &video::Info, boxes: &[Rect]) -> (usize, usize) {
    let shape = info.height / info.width;
    let long = boxes.iter().map(|b| 26. / b.w.min(b.h * shape)).fold(480f64, f64::max).min(960.).min(info.width.max(320.));
    let long = if shape > 1. { long.min(540.) } else { long };
    ((long / 2.).round() as usize * 2, ((long * shape / 2.).round() as usize * 2).max(48))
}

fn track(source: &Path, info: &video::Info, keys: &[Key], range: (f64, Option<f64>), wait: f64, cuts: Option<Vec<f64>>) -> Result<Track> {
    let long = || "This recording is too long for one pass, which can take a million frames. Choose a shorter range.".to_string();
    if info.frames(range).is_some_and(|n| n > MOST as f64) {
        return Err(long());
    }
    let boxes: Vec<Rect> = keys.iter().filter_map(|k| k.at).collect();
    let size = working_size(info, &boxes);
    let mut frames = Shots::new(Reader::open(source, size, range.0, range.1)?, size, cuts);
    let mut t = Track { times: vec![], cuts: vec![], rows: vec![], damaged: false, passed_by: BTreeMap::new(), unsure: None };
    let mut run = Run { follower: None, unseen: None, wait };
    let mut set: Vec<usize> = Vec::new(); // frame of each key
    let mut gap = 0.02;
    while let Some(f) = frames.frame()? {
        let i = t.times.len();
        if i >= MOST {
            return Err(long());
        }
        if let Some(last) = t.times.last() {
            gap = (f.time - last) / 2.;
        }
        t.times.push(f.time);
        t.rows.push(NONE);
        if f.cut {
            t.cuts.push(i);
        }
        let mut placed = false;
        while let Some(k) = keys.get(set.len()).filter(|k| k.time <= f.time + gap) {
            set.push(i);
            placed = true;
            run.unseen = None;
            run.follower = k.at.map(|at| Follower::new(&Pyramid::new(&f.data, size), size, at, run.follower.as_ref(), Trust::BOXED));
            t.rows[i] = k.at.map_or(NONE, |at| Row { at: Some(at), confidence: 1., state: State::Person, trust: Trust::BOXED });
        }
        if !placed {
            t.passed_by.extend(run.step(&f, size, &mut t.rows, i, false).1.map(|at| (i, at)));
        }
    }
    t.damaged = frames.damaged();
    if t.times.is_empty() {
        return Err("There are no frames in this part of the video".into());
    }
    if set.len() < keys.len() {
        return Err("A box or correction is past the end of this part of the video".into());
    }
    // Back from every box, until it meets the forward run or the previous box.
    for (k, key) in keys.iter().enumerate() {
        let from = if k == 0 { 0 } else { set[k - 1] + 1 };
        // Nothing is known before a hidden mark or the frame right after one.
        if key.at.is_some() && from < set[k] {
            back(source, size, &mut t, (from, set[k]), key.at.unwrap(), Trust::BOXED, wait)?;
        }
    }
    // After a cut the subject may show itself clearly only later in the new shot. It was there
    // from the start, so follow it back to the cut.
    for (n, cut) in t.cuts.clone().into_iter().enumerate() {
        let end = t.cuts.get(n + 1).copied().unwrap_or(t.rows.len());
        let Some(i) = (cut..end).find(|i| t.rows[*i].at.is_some()) else { continue };
        if i > cut && !set.iter().any(|k| (cut..=i).contains(k)) {
            let (at, trust) = (t.rows[i].at.unwrap(), t.rows[i].trust);
            back(source, size, &mut t, (cut, i), at, trust, wait)?;
        }
    }
    let rows = &t.rows;
    t.passed_by.retain(|i, _| rows[*i].at.is_none());
    fill(&mut t, wait);
    t.unsure = Some(doubts(&t));
    Ok(t)
}

fn back(source: &Path, size: (usize, usize), t: &mut Track, (from, to): (usize, usize), at: Rect, trust: Trust, wait: f64) -> Result<()> {
    const CHUNK: usize = 120;
    let mut run = Run { follower: None, unseen: None, wait };
    let mut rows = t.rows[from..=to].to_vec();
    let (mut end, mut agree, mut last, mut early) = (to + 1, 0, to, 0);
    'all: while end > from {
        let start = end.saturating_sub(CHUNK).max(from);
        let list = chunk(source, size, &t.times, start, end, &mut early)?;
        for (i, mut f) in (start..end).zip(list).rev() {
            if i == to {
                run.follower = Some(Follower::new(&Pyramid::new(&f.data, size), size, at, None, trust));
                continue;
            }
            f.cut = t.cuts.binary_search(&(i + 1)).is_ok();
            let (going, unsure) = run.step(&f, size, &mut rows, i - from, true);
            t.passed_by.extend(unsure.map(|at| (i, at)));
            let (new, old) = (rows[i - from], t.rows[i]);
            if new.at.is_some() && !new.trust.unbroken && old.trust.unbroken {
                break 'all; // what was followed from an earlier box is better known
            }
            if new.at.is_some() {
                last = i;
            }
            let same = new.at.zip(old.at).is_some_and(|(a, b)| a.overlap(&b) > 0.75);
            agree = if same { agree + 1 } else { 0 };
            // Where a person's box settles who it is, that holds as far back as the track goes on.
            let settles = new.at.is_some() && new.trust.doubt.is_none() && old.trust.doubt.is_some();
            if agree >= 8 && !settles || !going {
                break 'all;
            }
        }
        end = start;
    }
    // Past its own last sighting this run knows nothing, so the forward run stands there.
    t.rows[last..to].copy_from_slice(&rows[last - from..to - from]);
    Ok(())
}

/// How many seconds early to start reading. Some files, such as transport streams, only give
/// frames from the next keyframe after the place asked for.
const EARLY: [f64; 3] = [0., 12., 120.];

/// Frames start..end, which must match the times already read. Whatever start worked is tried first next time.
fn chunk(source: &Path, size: (usize, usize), times: &[f64], start: usize, end: usize, early: &mut usize) -> Result<Vec<Frame>> {
    // Close to the frame itself, because in AVI files the first frame gets the time asked for.
    let gap = if start == 0 { 0.002 } else { times[start] - times[start - 1] };
    let from = times[start] - (gap / 2.).min(0.001);
    while *early < EARLY.len() {
        let mut reader = Reader::open(source, size, from - EARLY[*early], None)?;
        let mut list = Vec::with_capacity(end - start);
        while let Some(f) = reader.frame()? {
            if f.time < from - 0.0005 {
                continue;
            }
            if (f.time - times[start + list.len()]).abs() > 0.002 {
                break;
            }
            list.push(f);
            if list.len() == end - start {
                return Ok(list);
            }
        }
        *early += 1;
    }
    Err("This video cannot be read backwards from a correction. Make an edit copy of it first.".into())
}

/// Join sightings across short gaps in one shot, and mark the joins as guesses.
fn fill(t: &mut Track, wait: f64) {
    let mut last: Option<usize> = None;
    for i in 0..t.rows.len() {
        if t.rows[i].at.is_none() {
            continue;
        }
        if let Some(a) = last.filter(|a| i - a > 1 && t.times[i] - t.times[*a] <= wait + 0.1) {
            let cut = t.cuts.partition_point(|c| *c <= a) != t.cuts.partition_point(|c| *c <= i);
            if !cut {
                let (from, to) = (t.rows[a].at.unwrap(), t.rows[i].at.unwrap());
                let trust = if t.rows[i].trust.doubt.is_some() { t.rows[i].trust } else { t.rows[a].trust };
                for j in a + 1..i {
                    let k = (t.times[j] - t.times[a]) / (t.times[i] - t.times[a]);
                    t.rows[j] = Row { at: Some(from.mix(&to, k)), state: State::Guess, trust, ..t.rows[j] };
                }
            }
        }
        last = Some(i);
    }
}

/// Where the track may be of someone else: parts that were followed, then parts that were passed by.
fn doubts(t: &Track) -> Vec<Value> {
    let mut out: Vec<(usize, usize, Rect, Option<Doubt>)> = Vec::new();
    let one_shot = |a: usize, b: usize| !t.cuts.iter().any(|c| (a + 1..=b).contains(c));
    for (i, r) in t.rows.iter().enumerate().filter(|r| r.1.trust.doubt.is_some()) {
        let Some(at) = r.at else { continue };
        match out.last_mut().filter(|o| o.1 + 1 == i && o.3 == r.trust.doubt && one_shot(o.1, i)) {
            Some(o) => o.1 = i,
            None => out.push((i, i, at, r.trust.doubt)),
        }
    }
    // Not every frame is searched, so join the ones that are close.
    for (i, at) in &t.passed_by {
        match out.last_mut().filter(|o| o.3.is_none() && t.times[*i] - t.times[o.1] < 0.5 && one_shot(o.1, *i)) {
            Some(o) => o.1 = *i,
            None => out.push((*i, *i, *at, None)),
        }
    }
    out.sort_by_key(|o| o.0);
    out.into_iter().map(|(a, b, r, doubt)| json!({"start": round(t.times[a]), "end": round(t.times[b]), "followed": doubt.is_some(),
        "reason": doubt.map_or("Something has the subject's shape and color but is lighter or darker in places, so it was not followed.", |d| d.0.reason()),
        "x": fine(r.x), "y": fine(r.y), "width": fine(r.w), "height": fine(r.h)})).collect()
}

/// The fewest boxes that give the track back with straight lines, for editing or animation.
fn sparse(t: &Track) -> Vec<Value> {
    let mut out = Vec::new();
    let mut a = 0;
    while a < t.rows.len() {
        if t.rows[a].at.is_none() {
            a += 1;
            continue;
        }
        let mut b = a + 1;
        while b < t.rows.len() && t.rows[b].at.is_some() && t.cuts.binary_search(&b).is_err() {
            b += 1;
        }
        let points: Vec<Vec<f64>> = (a..b).map(|i| t.rows[i].at.map(|r| vec![r.cx(), r.cy(), r.w, r.h]).unwrap()).collect();
        let slack = |i: usize| { let r = t.rows[a + i].at.unwrap(); r.w.min(r.h) * 0.04 };
        for i in crate::camera::simplify(&t.times[a..b], &points, slack) {
            let r = t.rows[a + i].at.unwrap();
            out.push(json!({"time": micros(t.times[a + i]), "x": fine(r.x), "y": fine(r.y), "width": fine(r.w), "height": fine(r.h), "by": if t.rows[a + i].state == State::Person { "person" } else { "studio" }}));
        }
        a = b;
    }
    out
}

/// Stretches of frames in the same state.
fn stretches(t: &Track) -> Vec<Value> {
    let kind = |i: usize| if t.rows[i].state == State::Person { State::Found } else { t.rows[i].state };
    let (mut out, mut a) = (Vec::new(), 0);
    for b in 1..=t.rows.len() {
        if b == t.rows.len() || kind(b) != kind(a) {
            let mean = t.rows[a..b].iter().map(|r| r.confidence).sum::<f64>() / (b - a) as f64;
            out.push(json!({"start": round(t.times[a]), "end": round(t.times[b - 1]), "frames": b - a, "state": kind(a).name(), "confidence": round(mean)}));
            a = b;
        }
    }
    out
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let source = media_file(&config["file"])?;
    unused(output, &["track.json"])?;
    let id = mark(&source)?;
    let old = earlier(config, "track", &source, &id)?.unwrap_or_default();
    let either = |k: &str| if config[k].is_null() { old[k].clone() } else { config[k].clone() };
    let mut first = either("box");
    if first.is_null() {
        return Err("Draw a box around the subject first".into());
    }
    let range = (number(&json!({"start": either("start")}), "start", 0., 0., 1e7)?, match either("end") {
        Value::Null => None,
        v => Some(time_of(&v)?),
    });
    if range.1.is_some_and(|e| e <= range.0) {
        return Err("The end must be after the start".into());
    }
    let wait = number(&json!({"wait": either("wait")}), "wait", 4., 0., 3600.)?;
    let fixes = keep_corrections(list(config, "corrections")?, &old["corrections"], &times(config, "remove")?)?;
    let cuts = if config["cuts"].is_null() { None } else { Some(times(config, "cuts")?) };
    let at = Some(Rect::read(&first)?);
    if first["time"].is_null() {
        // Kept with its time, so that a later pass with another start knows when it was drawn.
        first["time"] = range.0.into();
    }
    let mut keys = vec![Key { time: time_of(&first["time"])?, at }];
    for f in &fixes {
        let hidden = match &f["hidden"] {
            Value::Null => false,
            v => v.as_bool().ok_or("hidden must be true or false")?,
        };
        keys.push(Key { time: time_of(&f["time"])?, at: if hidden { None } else { Some(Rect::read(f)?) } });
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    if keys[0].time < range.0 {
        return Err("A box or correction is before the start of this part of the video. Start earlier, or draw a new box.".into());
    }
    let info = video::probe(&source)?;
    let t = track(&source, &info, &keys, range, wait, cuts)?;

    let rows: Vec<Value> = t.times.iter().zip(&t.rows).map(|(time, r)| {
        let c = round(r.confidence);
        let time = micros(*time);
        match r.at {
            Some(b) => json!([time, fine(b.x), fine(b.y), fine(b.w), fine(b.h), c, r.state.name()]),
            None => json!([time, null, null, null, null, c, r.state.name()]),
        }
    }).collect();
    let file = output.join("track.json");
    let data = json!({"note": WATCH, "source": source, "source_mark": id, "damaged": t.damaged, "fields": ["time", "x", "y", "width", "height", "confidence", "state"], "cuts": t.cuts, "whole": range == (0., None), "unsure": t.unsure, "frames": rows});
    let others = own::others(output);
    let ((), left) = own::attempt(output, |desk| desk.publish(vec![desk.with("track.json", data.to_string().as_bytes())?]))?;

    let count = |s: State| t.rows.iter().filter(|r| r.state == s).count();
    let spans = stretches(&t);
    let seen = t.rows.iter().rposition(|r| r.at.is_some()).unwrap_or(0);
    let lost = (seen + 1 < t.rows.len()).then(|| round(t.times[seen]));
    let review: Vec<&Value> = spans.iter().filter(|s| s["state"] != "found" || s["confidence"].as_f64() < Some(0.65)).collect();
    let mut result = json!({
        "preset": "track", "source": source, "source_mark": id, "track": file, "box": first, "start": range.0, "end": range.1, "wait": wait,
        "corrections": fixes, "frames": t.rows.len(), "duration": round(t.times.last().unwrap() - t.times[0]),
        "found": count(State::Found) + count(State::Person), "guessed": count(State::Guess), "lost": count(State::Lost), "last_seen": lost, "damaged": t.damaged,
        "cuts": t.cuts.iter().map(|c| round(t.times[*c])).collect::<Vec<_>>(),
        "stretches": spans, "review": review, "unsure": t.unsure, "keyframes": sparse(&t), "original_preserved": true, "review_required": true,
    });
    let mut notes: Vec<String> = vec![WATCH.into()];
    if let Some(at) = lost {
        notes.push(format!("The subject was last seen at {at} seconds. Draw a new box where it comes back."));
    }
    for followed in [true, false] {
        let list: Vec<&Value> = t.unsure.iter().flatten().filter(|u| u["followed"] == followed).collect();
        let Some(first) = list.first() else { continue };
        let (at, reason, more) = (&first["start"], first["reason"].as_str().unwrap_or_default(), if list.len() > 1 { format!(", and {} more times,", list.len() - 1) } else { String::new() });
        notes.push(if followed {
            format!("From {at} seconds on{more} it may be someone else. {reason} Check who it is there, and draw a box to confirm or correct it.")
        } else {
            format!("At {at} seconds{more} there may be someone else. {reason} If it is the subject, draw a box there.")
        });
    }
    if t.damaged {
        notes.push(video::damage(t.times.len()));
    }
    notes.extend(others.into_iter().chain(left));
    result["note"] = notes.join(" ").into();
    Ok(result)
}

/// Read a track back, from its receipt or its data file.
pub fn load(v: &Value, source: &Path, id: &str) -> Result<(Track, bool)> {
    let mut data = read_json(&media_file(v)?)?;
    if data["preset"] == "track" {
        data = read_json(&media_file(&data["track"])?)?;
    }
    let bad = || "This track cannot be read. Track the subject again.".to_string();
    if data["source"] != json!(source) {
        return Err("This track is for a different video".into());
    }
    if data["source_mark"] != id {
        return Err("This video has changed since it was tracked. Track the subject again.".into());
    }
    let mut t = Track { times: vec![], cuts: vec![], rows: vec![], damaged: data["damaged"] == true, passed_by: BTreeMap::new(), unsure: data["unsure"].as_array().cloned() };
    for f in data["frames"].as_array().filter(|f| !f.is_empty()).ok_or_else(bad)? {
        let n = |i: usize| f[i].as_f64();
        t.times.push(n(0).ok_or_else(bad)?);
        let at = (|| Some(Rect { x: n(1)?, y: n(2)?, w: n(3)?, h: n(4)? }))();
        let state = match choice(&json!({"s": f[6]}), "s", &["found", "person", "guess", "lost"]).map_err(|_| bad())? {
            "found" => State::Found,
            "person" => State::Person,
            "guess" => State::Guess,
            _ => State::Lost,
        };
        t.rows.push(Row { at, confidence: n(5).unwrap_or(0.), state, trust: Trust::NONE });
    }
    for c in data["cuts"].as_array().ok_or_else(bad)? {
        t.cuts.push(c.as_u64().filter(|c| (*c as usize) < t.times.len()).ok_or_else(bad)? as usize);
    }
    Ok((t, data["whole"] == true))
}
