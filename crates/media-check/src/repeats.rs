//! The same piece of footage shown twice.
use crate::{clock, edit::{Edit, Shot}, evidence::{moment, Flag, Outcome, Sure}, watch::Watched};
use serde_json::json;
use std::collections::HashMap;

/// Going back to a take often repeats a few frames around the cut. Less than this is not a repeat.
const LEAST: f64 = 0.5;

pub fn check(edit: &Edit, watched: &Watched, allowed: &[String], flags: &mut Vec<Flag>) -> Outcome {
    let fine = |s: &Shot| s.clips.iter().any(|c| allowed.contains(c));
    let mut by: HashMap<&str, Vec<&Shot>> = HashMap::new();
    let (mut known, mut stills) = (0, 0);
    for s in &edit.shots {
        match (&s.source, s.still) {
            (_, true) => stills += 1,
            (Some(id), _) => { known += 1; by.entry(id).or_default().push(s) }
            _ => {}
        }
    }
    let mut found: Vec<(f64, Flag)> = Vec::new();
    for shots in by.into_values() {
        for (i, s) in shots.iter().enumerate().skip(1).filter(|(_, s)| !fine(s)) {
            // One finding for each later showing, against the earlier one that it repeats most.
            let shared = |o: &Shot| { let (a, b) = (s.range(), o.range()); (b.1.min(a.1) - b.0.max(a.0), b.0.max(a.0)) };
            let Some(o) = shots[..i].iter().filter(|o| !fine(o)).max_by(|a, b| shared(a).0.total_cmp(&shared(b).0)) else { continue };
            let (length, from) = shared(o);
            let seconds = length / s.speed.max(o.speed).max(0.01);
            if seconds < LEAST { continue }
            let whole = length / (s.range().1 - s.range().0).min(o.range().1 - o.range().0);
            let treated = s.changed_look != o.changed_look || s.speed != o.speed || s.reverse != o.reverse;
            let on = |x: &Shot| { let d = (from + length / 2. - x.src) / x.speed.max(0.01); if x.reverse { x.to - d } else { x.from + d } };
            found.push((s.from, Flag { check: "repeated_shots", sure: if treated || whole < 0.4 { Sure::Medium } else { Sure::High },
                message: format!("{seconds:.1} seconds of the same footage play twice, at {} and at {}.", clock(on(o)), clock(on(s))),
                because: format!("Both clips use the same part of the same file.{} It may be a planned echo or replay.", if treated { " Their speed or look differs, which often means it was planned." } else { "" }),
                moments: vec![moment(on(o), "First showing"), moment(on(s), "Second showing, same source frame")],
                script: json!(null), measured: json!({"seconds": (seconds * 100.).round() / 100., "clips": [o.clips, s.clips], "source_from": from}) }));
        }
    }
    // The picture itself finds a copy that was saved again under another name.
    let unknown = edit.shots.iter().filter(|s| s.source.is_none() && !s.still).count();
    let mut flat = 0;
    for (i, s) in edit.shots.iter().enumerate().filter(|(_, s)| !s.still && !fine(s)) {
        if found.iter().any(|f| f.0 == s.from) { continue }
        let (first, second, seconds) = match watched.again(edit, i) {
            None => { flat += s.source.is_none() as usize; continue }
            Some(None) => continue,
            Some(Some(hit)) => hit,
        };
        let Some(o) = edit.shots.iter().find(|o| o.from <= first && first < o.to) else { continue };
        // One file has its times, and they said already whether anything repeats.
        if fine(o) || (s.source.is_some() && s.source == o.source) { continue }
        let known = s.source.is_some() && o.source.is_some();
        found.push((s.from, Flag { check: "repeated_shots", sure: Sure::Medium,
            message: format!("The picture at {} moves exactly as it did at {}, for at least {seconds:.1} seconds.", clock(second), clock(first)),
            because: format!("{}, so this rests on the picture alone. Frame after frame matches while the picture is moving.", if known { "The two clips use different files" } else { "The edit does not say which files it uses" }),
            moments: vec![moment(first, "First showing"), moment(second, "Second showing")], script: json!(null), measured: json!({"seconds": seconds}) }));
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    flags.extend(found.into_iter().map(|f| f.1));
    let mut notes = Vec::new();
    if stills > 0 { notes.push(format!("{} left out.", if stills == 1 { "1 still or frozen picture was".into() } else { format!("{stills} still or frozen pictures were") })) }
    if flat > 0 { notes.push(format!("{} too little movement to tell a repeat from a second take.", if flat == 1 { "1 shot has".into() } else { format!("{flat} shots have") })) }
    if known + unknown == flat {
        return Outcome::Not(if notes.is_empty() { "The edit has no moving shots.".into() } else { notes.join(" ") });
    }
    Outcome::Checked { count: known + unknown - flat, note: Some(notes.join(" ")).filter(|s| !s.is_empty()) }
}
