//! Cut between synchronized cameras by who is speaking.
//!
//! The cuts come from one search over the whole conversation. Showing the wrong person costs a
//! little every second, each cut costs a fixed amount, and no shot may be shorter than the hold.
//! So a quick "yeah" does not steal the picture, and the search is exact rather than greedy.
use crate::{
    input::{self, choice, flag, label, list, open, spans, strings, Turn},
    media, media_file, number, round,
    timeline::{fine, Rate},
    Result,
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

struct Camera {
    id: String,
    file: String,
    people: Vec<usize>,
    wide: bool,
    /// Place on the reference clock, and seconds of reference time per camera second.
    offset: f64,
    rate: f64,
    duration: f64,
    unusable: Vec<(f64, f64)>,
}

impl Camera {
    fn local(&self, t: f64) -> f64 {
        (t - self.offset) / self.rate
    }
    fn reference(&self, t: f64) -> f64 {
        self.offset + self.rate * t
    }
}

/// Paths from two places can be written differently and still be one file.
fn same_file(value: &Value, file: &Path) -> bool {
    value.as_str().is_some_and(|f| Path::new(f) == file || std::fs::canonicalize(f).is_ok_and(|a| std::fs::canonicalize(file).is_ok_and(|b| a == b)))
}

struct Talk {
    who: usize,
    start: f64,
    end: f64,
}

/// Join a person's turns across short breaths.
fn talk(turns: &[Turn], people: &[String], breath: f64) -> Vec<Talk> {
    let mut all: Vec<Talk> = Vec::new();
    let mut last: Vec<Option<usize>> = vec![None; people.len()];
    for t in turns {
        let who = people.iter().position(|p| *p == t.speaker).unwrap();
        match last[who].filter(|k| t.start - all[*k].end <= breath) {
            Some(k) => all[k].end = all[k].end.max(t.end),
            None => {
                last[who] = Some(all.len());
                all.push(Talk { who, start: t.start, end: t.end });
            }
        }
    }
    all
}

struct Span {
    start: f64,
    end: f64,
    /// Who matters now, the one who has held the floor longest first.
    active: Vec<usize>,
}

/// The conversation cut wherever somebody starts or stops.
fn spans_of(talk: &[Talk], marks: &BTreeSet<i64>, rate: Rate, brief: f64) -> Vec<Span> {
    let at: Vec<f64> = marks.iter().map(|f| rate.time(*f)).collect();
    let (mut next, mut open): (usize, Vec<&Talk>) = (0, vec![]);
    at.windows(2).map(|w| {
        let middle = (w[0] + w[1]) / 2.;
        while next < talk.len() && talk[next].start <= middle {
            open.push(&talk[next]);
            next += 1;
        }
        open.retain(|t| t.end > middle);
        let mut now: Vec<&Talk> = open.clone();
        // A short remark over somebody else is not a claim on the picture.
        if now.len() > 1 && now.iter().any(|t| t.end - t.start > brief) {
            now.retain(|t| t.end - t.start > brief);
        }
        now.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut active: Vec<usize> = now.iter().map(|t| t.who).collect();
        active.dedup();
        Span { start: w[0], end: w[1], active }
    }).collect()
}

struct Costs {
    overlap_wide: bool,
    silence_wide: Option<f64>,
}

/// Cost per second of showing this camera while these people talk.
fn cost(c: &Camera, s: &Span, quiet: f64, rules: &Costs, most: usize) -> f64 {
    let shows = |p: &usize| c.people.contains(p);
    match s.active.as_slice() {
        [] => match rules.silence_wide {
            Some(after) if quiet > after => if c.wide { 0. } else { 0.5 },
            _ => 0.,
        },
        [one] if shows(one) => 0.35 * (c.people.len() - 1) as f64 / most.max(1) as f64 + if c.wide { 0.05 } else { 0. },
        [_] => 1.,
        many => {
            let seen = many.iter().filter(|p| shows(p)).count();
            if seen == many.len() {
                0.
            } else if shows(&many[0]) {
                if rules.overlap_wide { 0.4 } else { 0. }
            } else if seen > 0 {
                0.6
            } else {
                1.
            }
        }
    }
}

const BLOCKED: f64 = 1000.;

/// The cheapest sequence of (camera, first mark, last mark) where every shot lasts at least `hold`.
fn plan(at: &[f64], price: &[Vec<f64>], hold: f64, cut: f64) -> Vec<(usize, usize, usize)> {
    let (n, cams) = (at.len(), price.len());
    let sum: Vec<Vec<f64>> = price.iter().map(|p| {
        let mut total = 0.;
        std::iter::once(0.).chain(p.iter().map(|c| { total += c; total })).collect()
    }).collect();
    // best[j][c]: cheapest way to end a shot of camera c exactly at mark j, and where it began.
    let mut best = vec![vec![(f64::MAX, 0usize); cams]; n];
    let mut open: Vec<(f64, usize)> = (0..cams).map(|_| (0., 0)).collect();
    let mut from = vec![(0usize, 0usize); n];
    let mut entry = 1;
    let length = at[n - 1] - at[0];
    for j in 1..n {
        // Marks that are now a full hold behind can have started the current shot.
        while entry < j && at[j] - at[entry] >= hold - 1e-6 {
            let mut order: Vec<usize> = (0..cams).collect();
            order.sort_by(|a, b| best[entry][*a].0.total_cmp(&best[entry][*b].0));
            from[entry] = (order[0], *order.get(1).unwrap_or(&order[0]));
            for c in 0..cams {
                let before = if from[entry].0 != c { from[entry].0 } else { from[entry].1 };
                if before != c && best[entry][before].0 < f64::MAX {
                    let total = best[entry][before].0 + cut - sum[c][entry];
                    if total <= open[c].0 + 1e-9 {
                        open[c] = (total, entry);
                    }
                }
            }
            entry += 1;
        }
        if at[j] - at[0] >= hold - 1e-6 || j == n - 1 && length < hold {
            for c in 0..cams {
                best[j][c] = (open[c].0 + sum[c][j], open[c].1);
            }
        }
    }
    let (mut j, mut shots) = (n - 1, vec![]);
    let mut c = (0..cams).min_by(|a, b| best[j][*a].0.total_cmp(&best[j][*b].0)).unwrap();
    loop {
        let i = best[j][c].1;
        shots.push((c, i, j));
        if i == 0 {
            break;
        }
        c = if from[i].0 != c { from[i].0 } else { from[i].1 };
        j = i;
    }
    shots.reverse();
    shots
}

struct Shot {
    camera: usize,
    from: i64,
    to: i64,
    reason: String,
    kind: &'static str,
}

fn cameras(config: &Value, people: &mut Vec<String>) -> Result<(Vec<Camera>, Vec<String>)> {
    let sync = open(&config["sync"], "sync result")?;
    let (mut all, mut notes) = (Vec::new(), Vec::new());
    let given = list(config, "cameras")?;
    let looks = media::each(given, |_, v| media::look(&media_file(&v["file"])?));
    for (i, (v, look)) in given.iter().zip(looks).enumerate() {
        let name = label(&v["id"], "A camera's id")?.unwrap_or_else(|| format!("Camera {}", i + 1));
        let file = media_file(&v["file"]).map_err(|e| format!("{name}: {e}"))?;
        let found = sync["cameras"].as_array().into_iter().flatten().find(|c| same_file(&c["file"], &file));
        let is_reference = same_file(&sync["reference"], &file);
        if let Some(c) = found.filter(|c| c["synced"] != true) {
            notes.push(format!("{name} was left out because it is not in sync: {}", c["reason"].as_str().unwrap_or("no reason was given")));
            continue;
        }
        if !sync.is_null() && found.is_none() && !is_reference && v["offset_seconds"].is_null() {
            return Err(format!("{name} is not in the sync result. Sync it first, or give its offset"));
        }
        let from = |key: &str, default: f64, low: f64, high: f64| {
            let given = number(v, key, f64::NAN, low, high)?;
            if given.is_nan() { number(found.unwrap_or(&Value::Null), key, default, low, high) } else { Ok(given) }
        };
        let offset = from("offset_seconds", 0., -1e6, 1e6)?;
        let speed = from("speed", 1., 0.9, 1.1)?;
        let mut shown = Vec::new();
        for p in strings(v, "speakers")? {
            shown.push(people.iter().position(|q| *q == p).unwrap_or_else(|| {
                people.push(p);
                people.len() - 1
            }));
        }
        let given = v["duration"].as_f64().filter(|d| *d > 0. && *d < 1e6);
        let look = look.map_err(|e| format!("{name}: {e}"))?;
        let cut_off = look.cut_off(&file);
        notes.extend(look.check(&file).map(|m| format!("{name}: {m}")));
        let duration = match (look.video, given) {
            (None, _) => return Err(format!("{name} has no picture")),
            (Some(0.), None) => return Err(format!("{name}: its length cannot be read. Give its duration")),
            (Some(0.), Some(d)) => {
                notes.push(format!("{name}: its length could not be checked, so the given {d:.1} seconds were used as they are."));
                d
            }
            (Some(real), given) => {
                if let Some(d) = given.filter(|d| *d > real + 1. && cut_off.is_none()) {
                    notes.push(format!("{name}: the file holds {real:.1} seconds, not the {d:.1} seconds that were given. Check that it is the right file."));
                }
                given.map_or(real, |d| d.min(real))
            }
        };
        let wide = flag(v, "wide", false)?;
        all.push(Camera { id: name, file: file.to_string_lossy().into(), people: shown, wide, offset, rate: 1. / speed, duration, unusable: spans(v, "unusable")? });
    }
    let everyone: Vec<usize> = (0..people.len()).collect();
    all.iter_mut().filter(|c| c.wide && c.people.is_empty()).for_each(|c| c.people = everyone.clone());
    all.iter_mut().filter(|c| c.people.len() > 1 && c.people.len() == everyone.len()).for_each(|c| c.wide = true);
    if all.iter().enumerate().any(|(i, c)| all[..i].iter().any(|o| o.id == c.id)) {
        return Err("Two cameras have the same name".into());
    }
    Ok((all, notes))
}

/// The one sound track, with its own place on the reference clock.
fn sound(config: &Value, cams: &[Camera], warnings: &mut Vec<String>) -> Result<Option<Camera>> {
    let sync = open(&config["sync"], "sync result")?;
    let given = if config["audio"].is_null() { &sync["reference"] } else { &config["audio"] };
    if given.is_null() {
        return Ok(None);
    }
    let file = media_file(given)?;
    let look = media::look(&file).map_err(|e| format!("The sound recording: {e}"))?;
    warnings.extend(look.check(&file).map(|m| format!("The sound recording: {m}")));
    let duration = match look.audio {
        None => return Err("The recording given as audio has no sound".into()),
        Some(0.) => {
            warnings.push("The length of the sound recording could not be checked. Check that it lasts to the end.".into());
            1e6
        }
        Some(d) => d,
    };
    let synced = sync["cameras"].as_array().into_iter().flatten().find(|c| same_file(&c["file"], &file));
    let place = if let Some(c) = cams.iter().find(|c| same_file(&json!(c.file), &file)) {
        (c.offset, c.rate)
    } else if let Some(c) = synced {
        if c["synced"] != true {
            return Err("The recording given as audio is not in sync with the cameras. Give the reference recording".into());
        }
        (number(c, "offset_seconds", 0., -1e6, 1e6)?, 1. / number(c, "speed", 1., 0.9, 1.1)?)
    } else {
        if !sync.is_null() && !same_file(&sync["reference"], &file) {
            warnings.push("The sound recording is not in the sync result, so it was taken to start with the reference recording. Check that it is in sync.".into());
        }
        (0., 1.)
    };
    Ok(Some(Camera { id: String::new(), file: file.to_string_lossy().into(), people: vec![], wide: false, offset: place.0, rate: place.1, duration, unusable: vec![] }))
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let (hold, cut, react) = match choice(config, "pace", &["normal", "calm", "fast"])? {
        "calm" => (3.5, 1.6, 20.),
        "fast" => (1.2, 0.5, 8.),
        _ => (2., 0.9, 12.),
    };
    let hold = number(config, "min_hold", hold, 0.2, 30.)?;
    let react = number(config, "reaction_after", react, 2. * hold, 600.).map_err(|_| format!("reaction_after must be between {} (twice the shortest shot) and 600", 2. * hold))?;
    let react_for = number(config, "reaction_seconds", hold.max(2.), hold, 20.)?;
    let reactions = flag(config, "reactions", true)?;
    let lead = number(config, "lead_ms", 0., -1000., 1000.)? / 1000.;
    let brief = number(config, "short_remark", 1., 0., 5.)?;
    let rules = Costs {
        overlap_wide: choice(config, "overlap", &["wide", "stay"])? == "wide",
        silence_wide: match choice(config, "silence", &["stay", "wide"])? {
            "wide" => Some(number(config, "silence_after", 3., 0.5, 60.)?),
            _ => None,
        },
    };

    // Who talks when, on the reference clock.
    let saved = open(&config["transcript"], "transcript")?;
    let mut turns = input::turns(&config["turns"])?;
    let said = if config["words"].is_null() { &saved["words"] } else { &config["words"] };
    let words: Vec<input::Word> = if said.is_null() { vec![] } else { input::words(said, "The conversation")? };
    if turns.is_empty() {
        turns = words.iter().filter_map(|w| Some(Turn { speaker: w.speaker.clone()?, start: w.start, end: w.end })).collect();
    }
    if turns.is_empty() {
        return Err("Speakers are needed. Give the turns, or words that name their speaker".into());
    }
    let mut people: Vec<String> = Vec::new();
    for t in &turns {
        if !people.contains(&t.speaker) {
            people.push(t.speaker.clone());
        }
    }
    let speaking = people.len();
    let (cams, mut warnings) = cameras(config, &mut people)?;
    if cams.is_empty() {
        return Err("Add at least one camera that is in sync".into());
    }
    for (i, p) in people.iter().enumerate().take(speaking) {
        if !cams.iter().any(|c| c.people.contains(&i)) {
            warnings.push(format!("No camera is marked as showing {p}."));
        }
    }
    let talk = talk(&turns, &people, number(config, "breath", 0.6, 0., 5.)?);
    let sound = sound(config, &cams, &mut warnings)?;
    let handle = number(config, "handle_seconds", 1., 0., 30.)?;

    let (n, d) = input::rate(&config["fps"])?.or(input::rate(&saved["video"]["rate"])?).unwrap_or((30, 1));
    let rate = Rate(n, d);
    let spoken = turns.iter().map(|t| t.end).fold(0., f64::max);
    let start = rate.ceil(number(config, "start", 0., 0., 1e6)?);
    let end = rate.floor(number(config, "end", (spoken + 0.5).min(cams.iter().map(|c| c.reference(c.duration)).fold(0., f64::max)), 0., 1e6)?);
    if end - start < 2 {
        return Err("There is nothing to cut between the start and the end".into());
    }
    let locks = list(config, "locks")?.iter().map(|l| {
        let id = label(&l["camera"], "A lock's camera")?.ok_or("Each lock needs a camera, a start and an end in seconds")?;
        let c = cams.iter().position(|c| c.id == id).ok_or_else(|| format!("A lock names a camera that is not here: {id}"))?;
        let t = |k: &str| l[k].as_f64().filter(|t| (0. ..1e6).contains(t)).ok_or("Each lock needs a camera, a start and an end in seconds");
        let (a, b) = (t("start")?, t("end")?);
        if b > a { Ok((c, a, b)) } else { Err(format!("The lock on {id} ends before it starts")) }
    }).collect::<Result<Vec<(usize, f64, f64)>>>()?;

    // Places where a cut could make sense: a person starts or stops, or a hold runs out.
    let mut marks = BTreeSet::from([start, end]);
    let holding = rate.ceil(hold);
    let mut add = |f: i64, chain: i64| (0..=chain).for_each(|k| {
        let f = f + k * holding;
        if f > start && f < end {
            marks.insert(f);
        }
    });
    for t in &talk {
        add(rate.nearest(t.start - lead), 2);
        add(rate.nearest(t.end), 1);
    }
    for c in &cams {
        for t in [0., c.duration].into_iter().chain(c.unusable.iter().flat_map(|u| [u.0, u.1])) {
            add(rate.nearest(c.reference(t)), 0);
        }
    }
    locks.iter().for_each(|l| {
        add(rate.nearest(l.1), 0);
        add(rate.nearest(l.2), 0);
    });
    if let Some(after) = rules.silence_wide {
        talk.iter().for_each(|t| add(rate.nearest(t.end + after), 0));
    }
    let shifted: Vec<Talk> = talk.iter().map(|t| Talk { who: t.who, start: t.start - lead, end: t.end }).collect();
    let spans = spans_of(&shifted, &marks, rate, brief);
    let marks: Vec<i64> = marks.into_iter().collect();
    let at: Vec<f64> = marks.iter().map(|f| rate.time(*f)).collect();
    let usable = |c: &Camera, from: f64, to: f64| {
        let (a, b) = (c.local(from), c.local(to));
        a >= -1e-3 && b <= c.duration + 1e-3 && !c.unusable.iter().any(|u| u.0 < b - 0.5 / rate.fps() && u.1 > a + 0.5 / rate.fps())
    };
    let most = cams.iter().map(|c| c.people.len()).max().unwrap_or(1).saturating_sub(1);
    let mut price = vec![vec![0.; spans.len()]; cams.len()];
    let mut quiet = 0.;
    for (k, s) in spans.iter().enumerate() {
        quiet = if s.active.is_empty() { quiet + s.end - s.start } else { 0. };
        for (n, c) in cams.iter().enumerate() {
            let locked = locks.iter().find(|l| l.1 < s.end - 1e-3 && l.2 > s.start + 1e-3);
            let per_second = if !usable(c, s.start, s.end) {
                BLOCKED
            } else if locked.is_some_and(|l| l.0 != n) {
                BLOCKED / 4.
            } else {
                cost(c, s, quiet, &rules, most)
            };
            price[n][k] = per_second * (s.end - s.start);
        }
    }
    let mut shots: Vec<Shot> = Vec::new();
    for (c, i, j) in plan(&at, &price, hold, cut) {
        // Where no camera was running, the timeline stays empty instead of showing the wrong thing.
        let mut k = i;
        while k < j {
            let dark = |k: usize| price[c][k] >= BLOCKED * 0.9 * (spans[k].end - spans[k].start);
            let mut e = k + 1;
            while e < j && dark(e) == dark(k) {
                e += 1;
            }
            let (kind, why) = if dark(k) { ("gap", "No usable camera was running here.".to_string()) } else { ("speaker", why(&cams[c], &spans[k..e], &people, &locks, c, shots.last())) };
            shots.push(Shot { camera: c, from: marks[k], to: marks[e], reason: why, kind });
            k = e;
        }
    }
    if reactions {
        shots = with_reactions(shots, &Scene { cams: &cams, talk: &talk, words: &words, people: &people, spans: &spans, rate, locks: &locks }, [hold, react, react_for], &usable);
    }

    // A person's own choice may be impossible, but it never disappears quietly.
    for (c, from, to) in &locks {
        let (a, b) = (rate.nearest(*from), rate.nearest(*to));
        let kept: i64 = shots.iter().filter(|s| s.camera == *c && s.kind != "gap").map(|s| (s.to.min(b) - s.from.max(a)).max(0)).sum();
        if kept + 1 < b - a {
            let why = if a < start || b > end {
                "part of it is outside the edit"
            } else if !usable(&cams[*c], *from, *to) {
                "the camera was off or marked unusable there"
            } else if locks.iter().any(|l| l.0 != *c && l.1 < *to && l.2 > *from) {
                "another lock covers the same time"
            } else {
                "it leaves a shot that is shorter than the shortest shot allowed. Make the lock longer, or min_hold smaller"
            };
            warnings.push(format!("Your lock on {} from {from:.1} to {to:.1} seconds was kept for {:.1} of {:.1} seconds, because {why}.", cams[*c].id, rate.time(kept), to - from));
        }
    }

    let (mut clips, mut gaps, mut short) = (Vec::new(), Vec::new(), 0);
    let mut airtime = vec![0.; cams.len()];
    for (n, s) in shots.iter().enumerate() {
        let (a, b) = (rate.time(s.from), rate.time(s.to));
        let place = json!({"at": fine(a - rate.time(start)), "duration": fine(b - a), "at_frame": s.from - start, "frames": s.to - s.from});
        if s.kind == "gap" {
            let mut v = place;
            v["reason"] = json!(s.reason);
            gaps.push(v);
            continue;
        }
        let c = &cams[s.camera];
        let (from, to) = (c.local(a).max(0.), c.local(b).min(c.duration));
        let spare = (from.min(handle), (c.duration - to).clamp(0., handle));
        short += (spare.0.min(spare.1) < handle - 0.05) as usize;
        airtime[s.camera] += b - a;
        let angles: Vec<Value> = cams.iter().enumerate().filter(|(k, o)| *k != s.camera && usable(o, a, b))
            .map(|(_, o)| json!({"camera": o.id, "source": o.file, "in": fine(o.local(a).max(0.)), "out": fine(o.local(b))})).collect();
        let mut v = place;
        for (key, value) in [("id", json!(format!("V1-{}", n + 1))), ("track", json!("V1")), ("camera", json!(c.id)), ("source", json!(c.file)), ("in", json!(fine(from))),
            ("out", json!(fine(to))), ("speed", json!(fine(1. / c.rate))), ("kind", json!(s.kind)), ("handles", json!({"before": round(spare.0), "after": round(spare.1)})),
            ("reason", json!(s.reason)), ("other_angles", json!(angles))] {
            v[key] = value;
        }
        clips.push(v);
    }
    if let Some(s) = &sound {
        // Only where the recording was running.
        let (a, b) = (start.max(rate.ceil(s.offset)), end.min(rate.floor(s.reference(s.duration))));
        if b <= a {
            return Err("The sound recording does not cover any of this edit. Check its offset, or give the reference recording".into());
        }
        let (from, to) = (s.local(rate.time(a)).max(0.), s.local(rate.time(b)).min(s.duration));
        clips.push(json!({"id": "A1-1", "track": "A1", "source": s.file, "in": fine(from), "out": fine(to), "at": fine(rate.time(a - start)), "duration": fine(rate.time(b - a)), "speed": fine(1. / s.rate),
            "at_frame": a - start, "frames": b - a, "handles": {"before": round(from.min(handle)), "after": round((s.duration - to).clamp(0., handle))}, "reason": "One unbroken sound track, so picture cuts are never heard."}));
        for (frames, side) in [(a - start, "starts after the edit does"), (end - b, "ends before the edit does")] {
            if frames > 1 {
                warnings.push(format!("The sound recording {side}, so {:.1} seconds have no sound.", rate.time(frames)));
            }
        }
    } else {
        warnings.push("No sound recording was given, so the edit has picture only. Give the reference recording as audio.".into());
    }
    let dark: i64 = shots.iter().filter(|s| s.kind == "gap").map(|s| s.to - s.from).sum();
    if dark > 0 {
        warnings.push(format!("{:.1} seconds have no picture, because no usable camera was running.", rate.time(dark)));
    }
    if short > 0 {
        warnings.push(format!("{short} shot(s) sit so close to the start or end of their recording that the handles are shorter than asked."));
    }
    let lengths: Vec<f64> = shots.iter().filter(|s| s.kind != "gap").map(|s| rate.time(s.to - s.from)).collect();
    let forced = lengths.iter().filter(|l| **l < hold - 1e-3).count();
    if forced > 0 {
        warnings.push(format!("{forced} shot(s) are shorter than the hold because a camera started, stopped or was marked unusable there."));
    }
    Ok(json!({
        "preset": "multicam", "timeline": {"fps": [rate.0, rate.1], "frames": end - start, "duration": fine(rate.time(end - start)), "starts_at": fine(rate.time(start)), "clips": clips, "gaps": gaps},
        "counts": {"shots": lengths.len(), "reactions": shots.iter().filter(|s| s.kind == "reaction").count(), "speakers": speaking},
        "shortest_shot": lengths.iter().copied().reduce(f64::min).unwrap_or(0.), "average_shot": round(lengths.iter().sum::<f64>() / lengths.len().max(1) as f64),
        "min_hold": hold, "screen_time": cams.iter().zip(&airtime).map(|(c, t)| json!({"camera": c.id, "seconds": round(*t)})).collect::<Vec<_>>(),
        "warnings": warnings, "limits": "Cuts follow who is talking. The rules cannot see faces, so check that every reaction shot shows a reaction.",
        "original_preserved": true, "review_required": true,
    }))
}

fn why(c: &Camera, spans: &[Span], people: &[String], locks: &[(usize, f64, f64)], n: usize, before: Option<&Shot>) -> String {
    let (start, end) = (spans[0].start, spans[spans.len() - 1].end);
    if locks.iter().any(|l| l.0 == n && l.1 < end && l.2 > start) {
        return "You locked this camera here.".into();
    }
    let mut heard = vec![0.; people.len()];
    let mut together = 0.;
    for s in spans {
        s.active.iter().for_each(|p| heard[*p] += s.end - s.start);
        together += if s.active.len() > 1 { s.end - s.start } else { 0. };
    }
    let top = (0..people.len()).filter(|p| heard[*p] > 0.).max_by(|a, b| heard[*a].total_cmp(&heard[*b]));
    match top {
        _ if c.wide && together > 0.3 => format!("Several people talk at once for {together:.1} seconds, so this shows everyone."),
        Some(p) if c.people.contains(&p) => {
            let late = spans.iter().find(|s| !s.active.is_empty()).filter(|s| s.active.contains(&p)).is_some() && before.is_some();
            format!("{} is talking{}.", people[p], if late { " from here" } else { "" })
        }
        Some(p) => format!("{} is talking, but no camera that shows them was usable or the shot would be too short.", people[p]),
        None => "Nobody is talking, so the picture stays.".into(),
    }
}

struct Scene<'a> {
    cams: &'a [Camera],
    talk: &'a [Talk],
    words: &'a [input::Word],
    people: &'a [String],
    spans: &'a [Span],
    rate: Rate,
    locks: &'a [(usize, f64, f64)],
}

/// Break up long shots with a listener, best where the listener makes a sound.
fn with_reactions(shots: Vec<Shot>, s: &Scene, [hold, after, length]: [f64; 3], usable: &dyn Fn(&Camera, f64, f64) -> bool) -> Vec<Shot> {
    let rate = s.rate;
    let frames = rate.ceil(length);
    let mut out: Vec<Shot> = Vec::new();
    for mut shot in shots {
        loop {
            let (a, b) = (rate.time(shot.from), rate.time(shot.to));
            if shot.kind != "speaker" || b - a <= after || s.locks.iter().any(|l| l.1 < b && l.2 > a) {
                break;
            }
            let near = &s.spans[s.spans.partition_point(|x| x.end <= a)..s.spans.partition_point(|x| x.start < b)];
            let shown = &s.cams[shot.camera].people;
            // Earliest and latest start that leave a full hold on both sides.
            let (low, high) = (a + (after * 0.5).max(hold), (a + after * 1.5).min(b - hold - rate.time(frames)));
            let alone = |t: f64| near.iter().filter(|x| x.start < t + length && x.end > t).all(|x| x.active.iter().all(|p| shown.contains(p)));
            let mut best: Option<(f64, f64, usize, String)> = None;
            let mut offer = |t: f64, score: f64, who: Option<usize>, why: String| {
                if t < low || t > high || !alone(t) || best.as_ref().is_some_and(|b| b.1 >= score) {
                    return;
                }
                let from = rate.time(rate.nearest(t));
                let fits = |c: &&(usize, &Camera)| c.0 != shot.camera && usable(c.1, from, from + rate.time(frames)) && match who {
                    Some(p) => c.1.people.contains(&p),
                    None => c.1.people.iter().any(|p| !shown.contains(p)),
                };
                let all: Vec<_> = s.cams.iter().enumerate().collect();
                // The closest shot that shows the listener, without the person who is talking.
                if let Some(c) = all.iter().filter(fits).min_by_key(|c| (c.1.people.iter().any(|p| shown.contains(p)), c.1.people.len())) {
                    best = Some((from, score, c.0, why));
                }
            };
            for t in &s.talk[s.talk.partition_point(|t| t.start < low - 1.)..] {
                if t.start > high + 1. {
                    break;
                }
                if !shown.contains(&t.who) {
                    offer(t.start - 0.3, 3., Some(t.who), format!("{} makes a sound while listening.", s.people[t.who]));
                }
            }
            let ideal = a + after;
            for w in &s.words[s.words.partition_point(|w| w.start < low - 1.)..] {
                if w.start > high {
                    break;
                }
                let score = 1. + crate::text::ends_sentence(&w.text) as u8 as f64 - (w.end - ideal).abs() / after * 0.5;
                offer(w.end, score, None, format!("The shot before runs for {:.0} seconds, so this shows a listener. Check that they react.", w.end - a));
            }
            if s.words.is_empty() {
                offer(ideal.min(high), 0.5, None, format!("The shot before runs for {:.0} seconds, so this shows a listener. Check that they react.", ideal.min(high) - a));
            }
            let Some((t, _, camera, why)) = best else { break };
            let from = rate.nearest(t);
            out.push(Shot { camera: shot.camera, from: shot.from, to: from, reason: shot.reason.clone(), kind: "speaker" });
            out.push(Shot { camera, from, to: from + frames, reason: why, kind: "reaction" });
            shot.from = from + frames;
            shot.reason = "Back to the person who is talking.".into();
        }
        out.push(shot);
    }
    out
}
