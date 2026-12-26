//! What a person sees before saying yes to an edit.
//!
//! No rule can tell for sure what a later note takes back, so none decides it: only its own id lets an edit through.
//! The notes listed here only help the person to look.
use crate::{
    conflicts::reach,
    movie::{end, int, word, Clip, Edit, Movie},
    propose::{clip_words, Proposal},
    read::Notes,
    rules::Class,
    text::shown,
};
use serde_json::{json, Value};
use std::collections::HashSet;

/// More notes than this beside one edit help nobody. The rest are counted.
const MOST: usize = 50;

pub fn time(m: &Movie, e: &Edit) -> String {
    let (a, b) = match e {
        Edit::Move { from, to, .. } => (*from, *to),
        Edit::Lengthen { by, .. } => { let (a, b) = reach(m, e); (a, b + by.max(&0)) }
        e => reach(m, e),
    };
    format!("{} to {}", m.rate.clock(a), m.rate.clock(b))
}

/// The first three of these, and how many more there are.
pub fn few(list: impl ExactSizeIterator<Item = String>) -> String {
    let all = list.len();
    let first = list.take(3).collect::<Vec<_>>().join(", ");
    if all > 3 { format!("{first} and {} more", all - 3) } else { first }
}

/// What a person knows a clip by.
pub fn named(m: &Movie, c: &Clip) -> String {
    match word(c, "kind") {
        kind @ ("title" | "caption") => format!("the {kind} \u{201c}{}\u{201d}", clip_words(c)),
        _ => shown(Some(word(c, "name")).filter(|n| !n.is_empty()).or(m.asset(word(c, "asset"))["name"].as_str()).unwrap_or("a clip")),
    }
}

/// What this edit does to the saved movie, by itself: other approved edits can change each of these numbers.
/// A person says yes to these words, so none may be untrue. A saved movie does not hold picture or sound, so nothing here says
/// what can still be seen, read or heard.
pub fn goes(m: &Movie, e: &Edit) -> String {
    const FIT: &str = "Words that do not fit are cut off";
    let long = |n: i64| format!("{} s", (m.rate.seconds(n) * 100.).round() / 100.);
    let list = |clips: &[&Clip]| few(clips.iter().map(|c| named(m, c)));
    // An older review can hold an edit that cannot be made. Its own yes stops with the same words.
    if let Some(why) = e.problem(m) {
        return format!("Nothing, because this cannot be made. {why}");
    }
    let clips: Vec<&Clip> = e.clip_ids().into_iter().filter_map(|id| m.clip(id)).collect();
    let names = list(&clips);
    let hides = |yes: bool| if yes { ". There is a background, which can hide what is behind it" } else { "" };
    let grows = |last: i64| if last > m.length { format!(". The movie gets longer, from {} to {}", m.rate.clock(m.length), m.rate.clock(last)) } else { String::new() };
    // Other words at the same time, each clip once.
    let mut seen = HashSet::new();
    let mut words = |from: i64, to: i64, track: &str| -> Vec<String> {
        let same = |c: &Clip| if word(c, "track") == track { " on the same track" } else { "" };
        m.during(from, to).filter(|c| matches!(word(c, "kind"), "title" | "caption") && seen.insert(word(c, "id"))).map(|c| named(m, c) + same(c)).collect()
    };
    let meets = |w: Vec<String>| if w.is_empty() { String::new() } else { format!(". In that time there is also {}. These can hide each other", few(w.into_iter())) };
    let text = match e {
        Edit::Remove { from, to } => {
            let inside: Vec<&Clip> = m.during(*from, *to).filter(|c| m.role(c) != "picture" && *from <= int(c, "at") && end(c) <= *to).collect();
            let gone = if inside.is_empty() { String::new() } else { format!(". This goes completely: {}", list(&inside)) };
            format!("this takes {} out of the movie: {}{gone}. What only reaches into that time gets shorter", long(to - from), pictures(m, *from, *to))
        }
        Edit::Delete { .. } => format!("this takes out all of {names}. Nothing else moves"),
        Edit::Replace { asset, .. } => {
            let (c, new) = (clips[0], m.asset(asset));
            // `Edit::touch` drops these, because they belong to the old file.
            let mut parts = vec![names];
            parts.extend(m.audible(c).then(|| format!("its {} of sound", long(int(c, "n")))));
            parts.extend(c.get("crop").filter(|v| !v.is_null()).map(|_| "its crop".into()));
            parts.extend((c.get("reverse") == Some(&Value::Bool(true))).then(|| "its backward play".into()));
            let mut next = c.clone();
            (next["asset"], next["kind"]) = (json!(asset), new["kind"].clone());
            let sound = if m.audible(&next) { "with its own sound" } else { "without sound" };
            format!("this takes out {}. {} plays in its place {sound}, and keeps the settings that were there, such as speed, color, position and volume. Sound in a clip of its own stays as it is", parts.join(", "), shown(new["name"].as_str().unwrap_or("The new file")))
        }
        Edit::Lengthen { by, .. } if *by < 0 => format!("this takes {} off the end of {names}", long(-by)),
        Edit::Lengthen { by, .. } => {
            // Studio draws a background behind a caption that does not name one.
            let solid = clips.iter().any(|c| c.get("backgroundOpacity").and_then(Value::as_f64).map_or(word(c, "kind") == "caption", |o| o > 0.));
            let also = clips.iter().flat_map(|c| words(end(c), end(c) + by, word(c, "track"))).collect();
            format!("this stays {} longer: {names}{}{}{}", long(*by), hides(solid), meets(also), grows(reach(m, e).1 + by))
        }
        Edit::AddText { kind, from, frames, .. } => format!("a new {kind} is there for {}. {FIT}{}{}{}", long(*frames), hides(kind == "caption"), meets(words(*from, from + frames, "")), grows(from + frames)),
        // All of these are limits: the stretch can be longer than the sound in it, no volume goes below the lowest there is, and the mix has a limiter.
        // The slides at both ends are up to three frames long, and a jump in the volume there becomes part of them.
        Edit::Level { from, to, db, .. } => {
            let how = db.map_or("is turned all the way down".into(), |d| format!("gets up to {} dB {}", d.abs(), if d > 0. { "louder" } else { "quieter" }));
            format!("up to {} of sound {how}: {names}. What can still be heard then depends on the sound. The first and last 3 frames can differ", long(to - from))
        }
        Edit::Move { from, to, .. } => format!("{} plays at another time: {}. Titles and sounds that run across its start, its end or its new place can be split", long(to - from), pictures(m, *from, *to)),
        Edit::Shift { by, .. } => format!("the time of {names} changes. Nothing else moves out of its way{}", grows(reach(m, e).1 + by)),
        Edit::Extend { start, frames, .. } => {
            let edge = if *start { int(clips[0], "at") } else { end(clips[0]) };
            // Titles, stills and music that go on past this edge also go on through the added time, unless they are linked to the shot.
            let past = |sound: bool, what: &str| {
                let there: Vec<&Clip> = m.during(edge - 1, edge + 1).filter(|c| int(c, "at") < edge && edge < end(c) && matches!(word(c, "kind"), "video" | "audio") == sound).collect();
                if there.is_empty() { String::new() } else { format!(". {what}: {}", list(&there)) }
            };
            let (over, music) = (past(false, "This can stay longer with it and hide it"), past(true, "This can end early"));
            format!("this gets {} longer: {names}{over}{music}. The movie can get longer, from {} up to {}", long(*frames), m.rate.clock(m.length), m.rate.clock(m.length + frames))
        }
        Edit::Color { field, .. } => {
            let Some([low, high]) = e.shades(m) else { return String::new() };
            let round = |v: f64| (v * 1000.).round() / 1000.;
            let range = |a: f64, b: f64| if a == b { a.to_string() } else { format!("between {a} and {b}") };
            let then = match field.as_str() {
                "contrast" if low.1 <= -1. => "At -1 the picture is one flat color",
                "saturation" if low.1 <= -1. => "At -1 no recorded color is left",
                _ => "What can still be seen then depends on the picture",
            };
            format!("this sets {field} of {names} to {}. It was {} before. {then}", range(low.1, high.1), range(round(low.0), round(high.0)))
        }
        Edit::Text { .. } => format!("this changes only the words. {FIT}"),
    };
    format!("By itself, {text}")
}

/// The picture in a stretch, by name.
pub fn pictures(m: &Movie, from: i64, to: i64) -> String {
    let mut names: Vec<String> = m.during(from, to).filter(|c| m.role(c) == "picture").map(|c| named(m, c)).collect();
    names.dedup();
    if names.is_empty() { "no picture".into() } else { few(names.into_iter()) }
}

/// The notes that may speak against an edit.
pub struct Beside {
    /// Notes that are more than one clean edit: vague ones, praise, questions, take-backs and all that needed an answer.
    open: Vec<usize>,
    /// Those of them that take a note back.
    cancels: Vec<usize>,
    /// Where each note points, by its first frame, with the furthest end so far.
    places: Vec<(i64, i64, usize)>,
    furthest: Vec<i64>,
    withdrawn: Vec<bool>,
    unread: Vec<usize>,
    lines: Vec<usize>,
}

impl Beside {
    pub fn new(m: &Movie, notes: &Notes, all: &[Proposal], answered: &dyn Fn(&str) -> bool) -> Beside {
        let mut withdrawn = vec![true; notes.list.len() + 1];
        let (mut open, mut cancels, mut places) = (Vec::new(), Vec::new(), Vec::new());
        for p in all {
            let gone = p.taken_by.is_some();
            withdrawn[p.note] &= gone;
            if !gone && (p.edit.is_none() || p.class == Some(Class::Cancel) || answered(&p.id)) {
                open.push(p.note);
            }
            if !gone && p.class == Some(Class::Cancel) {
                cancels.push(p.note);
            }
            let place = p.edit.as_ref().map(|e| reach(m, e)).or((!p.by.is_empty()).then_some((p.from, p.to)));
            places.extend(place.filter(|_| !gone).map(|(a, b)| (a, b.max(a + 1), p.note)));
        }
        open.dedup();
        places.sort_unstable();
        let furthest = places.iter().scan(i64::MIN, |most, p| { *most = p.1.max(*most); Some(*most) }).collect();
        let mut unread: Vec<usize> = notes.skipped.iter().map(|s| s.0).collect();
        unread.sort_unstable();
        Beside { open, cancels, places, furthest, withdrawn, unread, lines: notes.list.iter().map(|n| n.line).collect() }
    }

    pub fn check(&self, m: &Movie, p: &Proposal, e: &Edit) -> Value {
        let note = p.note;
        let (from, to) = reach(m, e);
        let last = self.places.partition_point(|p| p.0 < to);
        // Known take-backs first. Then all notes below that are not a clean edit, because any of them may be one in other words.
        // Then notes at the same time, the next note, and the one above. The rest is only counted.
        let there = (0..last).rev().take_while(|i| self.furthest[*i] > from).map(|i| self.places[i]).filter(|p| p.1 > from).map(|p| p.2);
        let next = Some(note + 1).filter(|n| self.withdrawn.get(*n) == Some(&false));
        let (above, below) = self.open.split_at(self.open.partition_point(|n| *n <= note));
        let (before, after) = self.cancels.split_at(self.cancels.partition_point(|n| *n <= note));
        let backs = after.iter().take(MOST).chain(before.iter().rev().take(MOST)).copied();
        let mut seen: Vec<usize> = Vec::new();
        for n in backs.chain(below.iter().copied().take(MOST)).chain(there.take(MOST)).chain(next).chain(above.iter().rev().copied().find(|n| *n != note)) {
            if n != note && seen.len() < MOST && !seen.contains(&n) {
                seen.push(n);
            }
        }
        let is_open = |n: &usize| self.open.binary_search(n).is_ok();
        let more = self.open.len() - is_open(&note) as usize - seen.iter().filter(|n| is_open(n)).count();
        let lines = &self.unread[self.unread.partition_point(|l| *l <= self.lines[note - 1])..];
        json!({"time": time(m, e), "goes": goes(m, e), "warnings": p.warnings, "notes": seen, "more": more, "unread_lines": lines[..lines.len().min(MOST)]})
    }
}
