//! Corrections and names. Every edit writes a new speakers.json and leaves the old one alone.
use crate::{
    diarize::{measure, next_letter, summary},
    document::{key, room_for, unnamed, Document, Speaker, Turn, FILE},
    engine::SHORTEST,
};
use media_core::{media_file, originals::Originals, round, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn turn<'a>(doc: &'a mut Document, id: &Value) -> Result<&'a mut Turn> {
    let id = id.as_str().ok_or("Say which turn, such as t0003")?;
    doc.turns.iter_mut().find(|t| t.id == id).ok_or(format!("There is no turn {id}"))
}

fn known(doc: &Document, id: &Value) -> Result<String> {
    let id = id.as_str().ok_or("Say which speaker, such as A")?;
    doc.speakers.iter().find(|s| s.id == id).map(|s| s.id.clone()).ok_or(format!("There is no speaker {id}"))
}

/// An existing speaker, or a letter nobody has had yet when the answer is "new".
fn target(doc: &mut Document, to: &Value) -> Result<String> {
    if to != "new" {
        return known(doc, to);
    }
    let id = next_letter(&mut doc.letters, &doc.speakers);
    doc.speakers.push(Speaker { id: id.clone(), name: None, seconds: 0., turns: 0 });
    Ok(id)
}

fn time(change: &Value, key: &str, duration: f64) -> Result<f64> {
    change[key].as_f64().filter(|t| (0. ..=duration).contains(t)).map(round)
        .ok_or(format!("{key} must be a time inside the recording, in seconds"))
}

fn span(change: &Value, duration: f64) -> Result<(f64, f64)> {
    let (start, end) = (time(change, "start", duration)?, time(change, "end", duration)?);
    if end - start < SHORTEST {
        return Err("A turn must be at least 0.05 seconds long and start before it ends".into());
    }
    Ok((start, end))
}

fn decided(t: &mut Turn) {
    (t.by, t.uncertainty) = ("person".into(), Some(0.));
}

fn ids(change: &Value) -> Result<Vec<Value>> {
    change["turns"].as_array().filter(|t| !t.is_empty()).cloned().ok_or("Say which turns, such as [\"t0003\"]".into())
}

fn apply(doc: &mut Document, change: &Value) -> Result<Value> {
    Ok(match change["change"].as_str().unwrap_or("") {
        "name" => {
            let id = known(doc, &change["speaker"])?;
            let name = match &change["name"] {
                Value::Null => None,
                Value::String(n) => {
                    let n = n.trim();
                    if n.is_empty() || n.chars().count() > 80 || n.chars().any(char::is_control) {
                        return Err("A name needs 1 to 80 letters on one line".into());
                    }
                    if change["confirmed"] != true {
                        return Err(format!("Confirm that speaker {id} is {n} before the name is used"));
                    }
                    let same = |label: &str| key(label) == key(n);
                    if let Some((other, name)) = doc.speakers.iter().filter(|s| s.id != id).find_map(|s| Some((&s.id, s.name.as_ref().filter(|n| same(n))?))) {
                        return Err(format!("Speaker {other} is already called {name}. If they are the same person, join them."));
                    }
                    // Exports use these for people without a name and for words that belong to nobody.
                    let letters = ('A'..='Z').map(|l| l.to_string()).chain(doc.speakers.iter().map(|s| s.id.clone()));
                    if same("Unknown speaker") || letters.filter(|l| *l != id).any(|l| same(&unnamed(&l))) {
                        return Err(format!("Pick another name. {n} already means someone else in exported files."));
                    }
                    Some(n.to_string())
                }
                _ => return Err("A name must be text".into()),
            };
            let s = doc.speakers.iter_mut().find(|s| s.id == id).unwrap();
            let before = std::mem::replace(&mut s.name, name.clone());
            json!({"change": "name", "speaker": id, "before": before, "name": name})
        }
        "move" => {
            let list = ids(change)?;
            for id in &list {
                turn(doc, id)?;
            }
            let to = target(doc, &change["to"])?;
            let mut before = Vec::new();
            for id in &list {
                let t = turn(doc, id)?;
                before.push(json!([t.id, t.speaker]));
                t.speaker = to.clone();
                decided(t);
            }
            json!({"change": "move", "to": to, "before": before})
        }
        "join" => {
            let (from, into) = (known(doc, &change["speaker"])?, known(doc, &change["into"])?);
            if from == into {
                return Err("Pick two different speakers to join".into());
            }
            let mut moved = Vec::new();
            for t in doc.turns.iter_mut().filter(|t| t.speaker == from) {
                t.speaker = into.clone();
                moved.push(t.id.clone());
            }
            let name = doc.speakers.iter().find(|s| s.id == from).and_then(|s| s.name.clone());
            doc.speakers.retain(|s| s.id != from);
            doc.facts.join(&from, &into);
            let notice = name.as_ref().map(|n| format!("The name {n} is no longer used. This speaker is now {}.", doc.label(&into)));
            json!({"change": "join", "speaker": from, "into": into, "name_before": name, "turns": moved, "notice": notice})
        }
        "split" => {
            let at = time(change, "at", doc.duration)?;
            let id = format!("t{:04}", doc.next_turn);
            let t = turn(doc, &change["turn"])?;
            if at - t.start < SHORTEST || t.end - at < SHORTEST {
                return Err("Split a turn at a time inside it".into());
            }
            // The halves can be two people, so what was measured for both together is true of neither.
            t.place.clear();
            let rest = Turn { id: id.clone(), start: at, ..t.clone() };
            t.end = at;
            let first = t.id.clone();
            doc.turns.push(rest);
            doc.next_turn += 1;
            json!({"change": "split", "turn": first, "at": at, "new_turn": id})
        }
        "times" => {
            let (start, end) = span(change, doc.duration)?;
            let t = turn(doc, &change["turn"])?;
            let before = json!([t.start, t.end]);
            (t.start, t.end) = (start, end);
            t.place.clear();
            decided(t);
            json!({"change": "times", "turn": t.id, "before": before, "start": start, "end": end})
        }
        "add" => {
            let (start, end) = span(change, doc.duration)?;
            let speaker = target(doc, &change["speaker"])?;
            let id = format!("t{:04}", doc.next_turn);
            doc.next_turn += 1;
            doc.turns.push(Turn {
                id: id.clone(), speaker: speaker.clone(), start, end, uncertainty: Some(0.), overlap: 0., by: "person".into(), place: vec![],
            });
            json!({"change": "add", "turn": id, "speaker": speaker, "start": start, "end": end})
        }
        "remove" => {
            let mut gone = Vec::new();
            for id in ids(change)? {
                let t = turn(doc, &id)?;
                gone.push(json!({"turn": t.id, "speaker": t.speaker, "start": t.start, "end": t.end}));
                doc.turns.retain(|t| id != json!(t.id));
            }
            json!({"change": "remove", "turns": gone})
        }
        "confirm" => {
            let list = ids(change)?;
            for id in &list {
                decided(turn(doc, id)?);
            }
            json!({"change": "confirm", "turns": list})
        }
        _ => return Err("Each change must be name, move, join, split, times, add, remove or confirm".into()),
    })
}

/// What is left of [from, to) outside these stretches, which must be in order and apart.
pub fn outside(from: f64, to: f64, taken: &[(f64, f64)], shortest: f64) -> Vec<(f64, f64)> {
    let (mut at, mut out) = (from, Vec::new());
    for (start, end) in taken[taken.partition_point(|t| t.1 <= from)..].iter().take_while(|t| t.0 < to).chain([&(to, to)]) {
        if start - at >= shortest {
            out.push((at, *start));
        }
        at = at.max(*end);
    }
    out
}

/// One person cannot talk over themselves. Turns that overlap become one, except that a person's
/// decision covers only the turn they decided: the program's turn keeps what is left around it.
/// Returns each turn that went away and the one that took its place.
pub fn tidy(doc: &mut Document) -> Vec<(String, String)> {
    let mut gone = Vec::new();
    doc.turns.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.id.cmp(&b.id)));
    let mut out: Vec<Turn> = Vec::new();
    for t in std::mem::take(&mut doc.turns) {
        match out.iter_mut().rev().find(|o| o.speaker == t.speaker && o.by == t.by).filter(|o| t.start < o.end) {
            Some(o) => {
                o.end = o.end.max(t.end);
                // The doubtful part must stay marked.
                o.uncertainty = o.uncertainty.zip(t.uncertainty).map(|(a, b)| a.max(b));
                gone.push((t.id, o.id.clone()));
            }
            None => out.push(t),
        }
    }
    let (people, out): (Vec<Turn>, Vec<Turn>) = out.into_iter().partition(|t| t.by == "person");
    let mut decided: HashMap<&str, Vec<(f64, f64)>> = HashMap::new();
    for t in &people {
        decided.entry(&t.speaker).or_default().push((t.start, t.end));
    }
    for t in out {
        let spans = decided.get(t.speaker.as_str()).map_or(&[][..], Vec::as_slice);
        let left = outside(t.start, t.end, spans, SHORTEST);
        if left.is_empty() {
            let now = people.iter().find(|p| p.speaker == t.speaker && p.start < t.end && p.end > t.start);
            gone.extend(now.map(|p| (t.id.clone(), p.id.clone())));
        }
        for (i, (start, end)) in left.into_iter().enumerate() {
            let mut piece = Turn { start: round(start), end: round(end), ..t.clone() };
            if i > 0 {
                piece.id = format!("t{:04}", doc.next_turn);
                doc.next_turn += 1;
            }
            doc.turns.push(piece);
        }
    }
    doc.turns.extend(people);
    doc.turns.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.id.cmp(&b.id)));
    let used: HashSet<&String> = doc.turns.iter().map(|t| &t.speaker).collect();
    doc.speakers.retain(|s| used.contains(&s.id));
    gone
}

/// Point a change at the turns that took the place of ones that went away.
fn follow(change: &mut Value, gone: &[(String, String)]) {
    let now = |id: &mut Value| gone.iter().for_each(|(from, into)| if id == from { *id = json!(into) });
    if let Some(id) = change.get_mut("turn") {
        now(id);
    }
    if let Some(ids) = change.get_mut("turns").and_then(Value::as_array_mut) {
        ids.iter_mut().for_each(now);
        let mut seen: Vec<Value> = Vec::new();
        ids.retain(|id| !seen.contains(id) && { seen.push(id.clone()); true });
    }
}

fn check(doc: &Document, config: &Value) -> Result<()> {
    if config["analysis"] != json!(doc.analysis) || config["revision"] != json!(doc.revision) {
        return Err("The speakers have changed since you looked at them. Open them again, then make this change.".into());
    }
    Ok(())
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    room_for(output, &[FILE])?;
    let originals = Originals::of(media_file(&config["speakers_file"]));
    let mut doc = Document::open(config)?;
    check(&doc, config)?;
    let changes = config["changes"].as_array().filter(|c| !c.is_empty()).ok_or("Say what to change")?;
    let (mut done, mut gone) = (Vec::new(), Vec::new());
    for change in changes {
        let mut change = change.clone();
        follow(&mut change, &gone);
        let mut did = apply(&mut doc, &change)?;
        let now = tidy(&mut doc);
        follow(&mut did, &now);
        done.push(did);
        gone.extend(now);
    }
    doc.revision += 1;
    doc.history.push(json!({"revision": doc.revision, "changes": done}));
    doc.refresh();
    let file = doc.save(output)?;
    let mut result = summary(&doc, &file);
    result["preset"] = json!("edit-speakers");
    result["changed"] = json!(done);
    result["joined_turns"] = gone.iter().map(|(from, into)| json!({"turn": from, "into": into})).collect();
    result["before"] = config["speakers_file"].clone();
    originals.record(&mut result);
    Ok(result)
}

const LIKELY: f64 = 0.8;
const POSSIBLE: f64 = 0.3;

fn far(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

/// Turns from the same speaker that sound more like the corrected one than like the rest.
fn alike(doc: &Document, seed: &Turn, to: Option<&str>) -> Vec<(f64, Turn)> {
    let usable = |t: &&Turn| t.place.len() == seed.place.len() && !t.place.is_empty();
    let rest: Vec<&Turn> = doc.turns.iter().filter(usable).filter(|t| t.speaker == seed.speaker && t.id != seed.id).collect();
    if rest.is_empty() {
        return vec![];
    }
    let weight = |t: &Turn| ((t.end - t.start) * (1. - 0.8 * t.overlap)).clamp(0.05, 8.);
    let middle = |list: &[(&Turn, f64)]| -> Vec<f64> {
        let total: f64 = list.iter().map(|(t, w)| w * weight(t)).sum::<f64>().max(1e-9);
        (0..seed.place.len()).map(|d| list.iter().map(|(t, w)| w * weight(t) * t.place[d] as f64).sum::<f64>() / total).collect()
    };
    // Turns that are known to be the right person: the corrected one, and the target's own.
    let sure: Vec<(&Turn, f64)> = std::iter::once((seed, 1.))
        .chain(doc.turns.iter().filter(usable).filter(|t| Some(t.speaker.as_str()) == to).map(|t| (t, 1.))).collect();
    let mut go = vec![0.; rest.len()];
    for round in 0..12 {
        let there = middle(&sure.iter().copied().chain(rest.iter().zip(&go).map(|(t, g)| (*t, *g))).collect::<Vec<_>>());
        // A turn a person has already decided stays where it is.
        let here = middle(&rest.iter().zip(&go).map(|(t, g)| (*t, 1. - g)).collect::<Vec<_>>());
        for (t, g) in rest.iter().zip(&mut go).filter(|(t, _)| t.by != "person") {
            let place: Vec<f64> = t.place.iter().map(|p| *p as f64).collect();
            // How far a turn strays from its voice by chance: a lot when short, a little always.
            let stray = 1. / (weight(t) * 8.) + 0.06;
            let gap = (far(&place, &here) - far(&place, &there)) / (2. * stray);
            *g = 1. / (1. + (-gap * if round < 4 { 0.3 } else { 0.5 }).exp());
        }
    }
    let mut out: Vec<(f64, Turn)> = go.into_iter().zip(rest).filter(|(g, t)| *g >= POSSIBLE && t.by != "person").map(|(g, t)| (g, t.clone())).collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}

/// Show what else a correction could apply to. Nothing is changed.
pub fn preview(_output: &Path, config: &Value) -> Result<Value> {
    let originals = Originals::of(media_file(&config["speakers_file"]));
    let mut doc = Document::open(config)?;
    let mut seed = turn(&mut doc, &config["turn"])?.clone();
    let to = if config["to"] == "new" { None } else { Some(known(&doc, &config["to"])?) };
    if to.as_ref() == Some(&seed.speaker) {
        return Err(format!("That turn already belongs to speaker {}", seed.speaker));
    }
    // Only older files come with measured turns. Usually the recording is heard again here.
    let unmeasured = |doc: &Document| -> Vec<String> {
        doc.turns.iter().filter(|t| t.speaker == seed.speaker && t.by != "person" && t.id != seed.id && t.place.is_empty()).map(|t| t.id.clone()).collect()
    };
    let mut left_out = unmeasured(&doc);
    if seed.place.is_empty() || !left_out.is_empty() {
        match measure(&mut doc) {
            Ok(()) => left_out = unmeasured(&doc),
            Err(e) if seed.place.is_empty() => return Err(format!("The recording has to be heard again to compare its voices. {e}")),
            Err(_) => {}
        }
        seed = turn(&mut doc, &config["turn"])?.clone();
        if seed.place.is_empty() {
            return Err("There is no clear speech in this turn to compare with the others".into());
        }
    }
    let list = alike(&doc, &seed, to.as_deref());
    let show = |t: &Turn, sure: f64| {
        let words: Vec<&str> = doc.words.iter().filter(|w| (w.start + w.end) / 2. >= t.start && (w.start + w.end) / 2. < t.end)
            .take(12).map(|w| w.text.as_str()).collect();
        json!({"turn": t.id, "speaker": t.speaker, "start": t.start, "end": t.end, "alike": round(sure), "text": words.join(" ")})
    };
    let (likely, unsure): (Vec<_>, Vec<_>) = list.iter().partition(|(g, _)| *g >= LIKELY);
    let ids: Vec<&String> = std::iter::once(&seed.id).chain(likely.iter().map(|(_, t)| &t.id)).collect();
    let mut result = json!({
        "preset": "match-turns", "project": doc.project, "analysis": doc.analysis, "revision": doc.revision, "changed": false,
        "turn": show(&seed, 1.), "to": config["to"],
        "matches": likely.iter().map(|(g, t)| show(t, *g)).collect::<Vec<_>>(),
        "unsure": unsure.iter().map(|(g, t)| show(t, *g)).collect::<Vec<_>>(),
        // Turns nobody could compare, because the recording is not there to measure them.
        "not_compared": left_out,
        "seconds": round(likely.iter().map(|(_, t)| t.end - t.start).sum::<f64>()),
        // Ready to pass to edit-speakers once a person has looked at the list.
        "change": {"change": "move", "turns": ids, "to": config["to"]},
        "review_required": true,
    });
    originals.record(&mut result);
    Ok(result)
}
