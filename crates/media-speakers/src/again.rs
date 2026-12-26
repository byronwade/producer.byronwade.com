//! Listening to a recording a second time without losing what a person decided the first time.
use crate::{
    diarize::next_letter,
    document::{Document, Speaker, Turn},
    edit::{outside, tidy},
};
use media_core::{round, Result};
use serde_json::{json, Value};
use std::path::Path;

pub fn open(config: &Value, source: &Path, track: usize, print: &(u64, String)) -> Result<Option<Document>> {
    if config["previous"].is_null() {
        return Ok(None);
    }
    let old = Document::open(&json!({"project": config["project"], "speakers_file": config["previous"]}))?;
    if Path::new(&old.source) != source || old.track != track {
        return Err("The earlier speakers are for a different recording".into());
    }
    if !old.same_recording(print) {
        return Err("This recording has changed since the earlier speakers were found, so their names and turns may not fit it. \
            Listen to it without them.".into());
    }
    Ok(Some(old))
}

fn changes<'a>(old: &'a Document, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    old.history.iter().flat_map(|h| h["changes"].as_array().into_iter().flatten()).filter(move |c| c["change"] == kind)
}

/// Every stretch where a person made a decision, in order and apart. That includes sound they took
/// out of a turn, which no longer has a turn to show for it.
fn decided(old: &Document) -> Vec<(f64, f64)> {
    let pair = |a: &Value, b: &Value| Some((a.as_f64()?, b.as_f64()?));
    let mut all: Vec<(f64, f64)> = old.turns.iter().filter(|t| t.by == "person").map(|t| (t.start, t.end)).collect();
    all.extend(changes(old, "remove").flat_map(|c| c["turns"].as_array().into_iter().flatten()).filter_map(|t| pair(&t["start"], &t["end"])));
    all.extend(changes(old, "times").filter_map(|c| pair(&c["before"][0], &c["before"][1])));
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (start, end) in all {
        match out.last_mut().filter(|o| start <= o.1) {
            Some(o) => o.1 = o.1.max(end),
            None => out.push((start, end)),
        }
    }
    out
}

/// This speaker and everyone who was joined into them, straight or by way of someone else.
fn joined(old: &Document, id: &str) -> usize {
    let joins: Vec<&Value> = changes(old, "join").collect();
    let mut all = vec![json!(id)];
    for c in joins.iter().rev().filter(|c| c["speaker"].is_string()) {
        if all.contains(&c["into"]) {
            all.push(c["speaker"].clone());
        }
    }
    all.len()
}

/// Which old speaker each new one is, by the time they share. An old speaker made by joining can
/// be found as that many people again.
fn pair_up(doc: &Document, old: &Document) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for s in &doc.speakers {
        let mine: Vec<&Turn> = doc.turns.iter().filter(|t| t.speaker == s.id).collect();
        let time: f64 = mine.iter().map(|t| t.end - t.start).sum();
        for o in &old.speakers {
            let shared: f64 = old.turns.iter().filter(|u| u.speaker == o.id)
                .flat_map(|u| mine.iter().map(|t| (t.end.min(u.end) - t.start.max(u.start)).max(0.))).sum();
            if shared > 1. || shared > time / 2. {
                pairs.push((shared, s.id.clone(), o.id.clone()));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, new, before) in pairs {
        if out.iter().all(|n| n.0 != new) && out.iter().filter(|n| n.1 == before).count() < joined(old, &before) {
            out.push((new, before));
        }
    }
    out
}

pub fn keep(doc: &mut Document, old: &Document) {
    let mut names = pair_up(doc, old);
    let decided = decided(old);
    let new = std::mem::take(&mut doc.turns);
    (doc.letters, doc.next_turn) = (old.letters, old.next_turn);
    doc.speakers = old.speakers.clone();
    let mut turns: Vec<Turn> = Vec::new();
    for t in &new {
        for (start, end) in outside(t.start, t.end, &decided, 0.15) {
            // Someone nobody was before gets the next letter.
            let speaker = match names.iter().find(|n| n.0 == t.speaker) {
                Some(n) => n.1.clone(),
                None => {
                    let id = next_letter(&mut doc.letters, &doc.speakers);
                    doc.speakers.push(Speaker { id: id.clone(), name: None, seconds: 0., turns: 0 });
                    names.push((t.speaker.clone(), id.clone()));
                    id
                }
            };
            turns.push(Turn { speaker, start: round(start), end: round(end), ..t.clone() });
        }
    }
    // Where a person made a decision, everything stands as they left it.
    for t in old.turns.iter().filter(|t| t.by != "person") {
        let from = decided.partition_point(|d| d.1 <= t.start);
        for (start, end) in decided[from..].iter().take_while(|d| d.0 < t.end) {
            turns.push(Turn { start: t.start.max(*start), end: t.end.min(*end), ..t.clone() });
        }
    }
    // Old and new pieces of one turn meet where a decision starts or ends.
    turns.sort_by(|a, b| a.speaker.cmp(&b.speaker).then(a.start.total_cmp(&b.start)));
    for t in turns {
        match doc.turns.last_mut().filter(|l| l.speaker == t.speaker && t.start - l.end < 0.01) {
            Some(l) => {
                l.end = l.end.max(t.end);
                l.uncertainty = l.uncertainty.zip(t.uncertainty).map(|(a, b)| a.max(b));
            }
            None => {
                doc.turns.push(Turn { id: format!("t{:04}", doc.next_turn), ..t });
                doc.next_turn += 1;
            }
        }
    }
    doc.turns.extend(old.turns.iter().filter(|t| t.by == "person").cloned());
    tidy(doc);
    doc.revision = old.revision + 1;
    doc.history = old.history.clone();
    doc.history.push(json!({"revision": doc.revision, "changes": [{"change": "listened again", "before": old.analysis}]}));
}
