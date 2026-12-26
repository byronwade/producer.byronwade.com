//! Which of the pauses that were found look deliberate and stay, which are shortened, and which a person has to hear first.
use crate::{list, open, question::clock, Result};
use media_core::round;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Longer than this is dead air, whatever was said before it. A script can still ask for it.
const LONGEST: f64 = 4.;
const FILLERS: [&str; 9] = ["um", "uh", "erm", "uhm", "er", "hmm", "mm", "mhm", "ah"];
/// Words that promise something when a pause follows them.
const LEADS: [&str; 15] = [
    "guess what", "you know what", "wait for it", "heres the thing", "here is the thing", "the thing is", "the truth is", "the answer is", "the answer was", "the winner is", "it turns out", "it turned out", "turns out", "and then", "but then",
];
/// Words that open a surprise when a pause stands in front of them.
const REVEALS: [&str; 13] = ["it turns out", "it turned out", "turns out", "turned out", "the answer is", "the answer was", "the truth is", "the winner is", "and the winner", "but then", "and then suddenly", "then suddenly", "suddenly"];
const LAUGHS: [&str; 5] = ["laughter", "laughs", "laughing", "applause", "cheering"];

fn plain(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect()
}

/// How many words on each side of a mark are compared, to tell places with the same words apart.
const NEAR: usize = 12;

/// A pause written into a script, with some words from each side of it.
struct Mark {
    /// The nearest word comes first.
    before: Vec<String>,
    after: Vec<String>,
    shown: String,
}

/// Marks such as (beat), [pause] or a line that only says "Beat."
fn marks(script: &str) -> Vec<Mark> {
    let says = |t: &str| {
        let w = words(t);
        w.len() <= 4 && w.iter().any(|w| ["beat", "beats", "pause", "pauses"].contains(&w.as_str()))
    };
    let (mut text, mut places, mut rest) = (String::new(), Vec::new(), script);
    while let Some(c) = rest.chars().next() {
        let close = match c { '(' => ')', '[' => ']', _ => '\0' };
        let line_start = text.is_empty() || text.ends_with('\n');
        let line = rest.lines().next().unwrap_or_default();
        let inside = rest.find(close).filter(|_| close != '\0');
        if let Some(end) = inside.filter(|e| says(&rest[1..*e])) {
            places.push(text.len());
            rest = &rest[end + 1..];
        } else if line_start && !line.trim().is_empty() && words(line).len() <= 2 && says(line) {
            places.push(text.len());
            rest = &rest[line.len()..];
        } else {
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    places.into_iter().map(|at| {
        let before = text[..at].split_whitespace().rev().map(plain).filter(|w| !w.is_empty()).take(NEAR).collect();
        let after = text[at..].split_whitespace().map(plain).filter(|w| !w.is_empty()).take(NEAR).collect();
        Mark { before, after, shown: text[at..].split_whitespace().take(6).collect::<Vec<_>>().join(" ") }
    }).collect()
}

/// How many words around a pause are the same as around a mark. None when neither side has the
/// three words next to it, or both of two. One common word is no match.
fn fit(m: &Mark, left: &[(f64, &str, String)], right: &[(f64, &str, String)]) -> Option<usize> {
    let before = m.before.iter().zip(left.iter().rev()).take_while(|(a, b)| **a == b.2).count();
    let after = m.after.iter().zip(right).take_while(|(a, b)| **a == b.2).count();
    let enough = |same: usize, all: usize| same >= all.clamp(2, 3);
    (enough(before, m.before.len()) || enough(after, m.after.len())).then_some(before + after)
}

/// The script as text. Final Draft files are text between tags.
fn script(v: &Value) -> Result<Option<String>> {
    if v.is_null() {
        return Ok(None);
    }
    let path = media_core::media_file(v).map_err(|_| "Select an existing script file")?;
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read the script: {e}"))?;
    let Ok(text) = String::from_utf8(bytes) else { return Ok(Some(String::new())) };
    if text.starts_with("%PDF") {
        return Ok(Some(String::new()));
    }
    if !text.trim_start_matches('\u{feff}').starts_with("<?xml") {
        return Ok(Some(text));
    }
    let lines: String = text.split("</Paragraph>").map(|p| p.split('<').map(|t| t.split_once('>').map_or("", |t| t.1).trim_matches(['\r', '\n'])).collect::<String>().trim().to_string() + "\n").collect();
    Ok(Some(lines))
}

/// Why a pause has to be heard before it is cut. None only when the editor says that the cut is safe.
fn unheard(s: &Value) -> Option<String> {
    if s["safe"] == true && s["listen"] != true {
        return None;
    }
    let tracks: Vec<String> = s["sound_on_tracks"].as_array().into_iter().flatten().filter_map(|t| Some((t.as_u64()? + 1).to_string())).collect();
    Some(match tracks.as_slice() {
        [] => "It may hold more than an empty room.".into(),
        [one] => format!("There may be sound here on sound track {one}, such as a guest."),
        all => format!("There may be sound here on sound tracks {}, such as a guest.", all.join(", ")),
    })
}

/// Where a cut falls on sound that the movie does not use, with the time to listen to in that recording.
fn left_out(sounds: &[(f64, f64, &str, Option<f64>, f64)], from: f64, to: f64) -> Option<String> {
    let mut places = BTreeMap::new();
    for (start, _, what, own, speed) in sounds.iter().filter(|s| s.0 < to && s.1 > from) {
        // The tenth of a second that was found to have sound, not the next one.
        let at = own.map(|at| ((at + (from - start).max(0.) * speed) * 10. + 0.02).floor() / 10.);
        places.entry(*what).or_insert_with(|| at.map_or(what.to_string(), |at| format!("{what} at {}", clock(at))));
    }
    let places: Vec<String> = places.into_values().collect();
    (!places.is_empty()).then(|| format!("This pause may hold sound that is left out: {}. Listen to it first.", places.join(", ")))
}

/// Every pause with its reason. `times` are the ones to shorten. A pause in `listen` is never one of them.
pub fn sort(config: &Value) -> Result<Value> {
    let silences = list(&config["silences"], "silences")?;
    // What is not known counts as anywhere.
    let sounds: Vec<_> = list(&config["unheard"], "unheard")?.iter().map(|s| {
        let n = |key: &str| s[key].as_f64();
        (n("start").unwrap_or(0.), n("end").unwrap_or(f64::INFINITY), s["what"].as_str().unwrap_or("a recording"), n("from"), n("speed").unwrap_or(1.))
    }).collect();
    let doc = open(&config["words"], "transcript")?;
    let spoken = list(if doc.is_object() { &doc["words"] } else { &doc }, "words")?;
    let mut said: Vec<(f64, &str, String)> = spoken.iter().filter_map(|w| Some((w["start"].as_f64()?, w["text"].as_str()?, plain(w["text"].as_str()?)))).collect();
    said.sort_by(|a, b| a.0.total_cmp(&b.0));
    let text = script(&config["script"])?;
    let marks = text.as_deref().map_or(vec![], marks);
    let around = |s: &Value| said.split_at(said.partition_point(|w| w.0 < (s["start"].as_f64().unwrap_or(0.) + s["end"].as_f64().unwrap_or(0.)) / 2.));
    let fits: Vec<Vec<Option<usize>>> = marks.iter().map(|m| silences.iter().map(|s| { let (l, r) = around(s); fit(m, l, r) }).collect()).collect();
    // A mark asks for one pause. Where the same words come up again, the longest match is the place.
    let best: Vec<Option<usize>> = fits.iter().map(|f| f.iter().flatten().max().copied()).collect();

    let (mut keep, mut remove, mut listen, mut times) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut saved, mut spared) = (0., 0.);
    for (i, s) in silences.iter().enumerate() {
        let (Some(start), Some(end), Some(from), Some(to)) = (s["start"].as_f64(), s["end"].as_f64(), s["cut"][0].as_f64(), s["cut"][1].as_f64()) else {
            return Err("Each pause needs a start, an end and the part to cut".into());
        };
        let (left, right) = around(s);
        let last = |n: usize| left[left.len().saturating_sub(n)..].iter().map(|w| w.2.as_str()).collect::<Vec<_>>();
        let next = |n: usize| right.iter().take(n).map(|w| w.2.as_str()).collect::<Vec<_>>();
        let leads = |list: &[&'static str], ends: bool| list.iter().copied().find(|p| {
            let n = p.split(' ').count();
            (if ends { last(n) } else { next(n) }).join(" ") == **p
        });
        let asked = fits.iter().zip(&best).any(|(f, b)| f[i].is_some() && f[i] == *b);
        let similar = fits.iter().any(|f| f[i].is_some());
        let ending = left.last().map_or("", |w| w.1.trim_end_matches(['"', '\'', '\u{201d}', '\u{2019}', ')']));
        let thinking = [left.last(), right.first()].into_iter().flatten().any(|w| FILLERS.contains(&w.2.as_str()));
        // The next sentence, and whether people laugh at it.
        let close = right.iter().take(14).position(|w| w.1.ends_with(['.', '!', '?']));
        let laugh = close.and_then(|c| right.get(c + 1)).is_some_and(|w| LAUGHS.contains(&w.2.as_str()));
        let why = if left.is_empty() || right.is_empty() {
            None
        } else if ending.ends_with('?') {
            Some("It follows a question.".to_string())
        } else if let Some(p) = leads(&LEADS, true) {
            Some(format!("It comes before a reveal, after \u{201c}{p}\u{201d}."))
        } else if let Some(p) = leads(&REVEALS, false) {
            Some(format!("It comes before a reveal, \u{201c}{p}\u{201d}."))
        } else if laugh {
            Some("The line after it gets a laugh.".into())
        } else if ending.ends_with(['\u{2026}', ':']) || ending.ends_with("...") {
            Some("The words before it are left hanging.".into())
        } else {
            None
        };
        let long = end - start;
        let (stays, reason) = match why {
            _ if asked => (true, "The script asks for a pause here.".into()),
            Some(why) if thinking => (false, format!("{why} But there is an \u{201c}um\u{201d} beside it, so it sounds like thinking.")),
            Some(why) if long > LONGEST => (false, format!("{why} But it lasts {long:.1} seconds, which is very long.")),
            Some(why) => (true, why),
            None if similar => (false, "The script has a pause at words like these, but another place fits it better.".into()),
            None => (false, "Nothing shows that it was meant.".to_string()),
        };
        let unheard = left_out(&sounds, from, to).or_else(|| unheard(s));
        let reason = match &unheard {
            Some(why) if stays => format!("{why} {reason}"),
            Some(why) => why.clone(),
            None => reason,
        };
        let some = |w: &[(f64, &str, String)]| w.iter().map(|w| w.1).collect::<Vec<_>>().join(" ");
        let row = json!({"cut": s["cut"], "start": start, "end": end, "seconds": round(long), "saves": round(to - from),
            "before": some(&left[left.len().saturating_sub(6)..]), "after": some(&right[..right.len().min(6)]), "reason": reason});
        if stays || unheard.is_some() {
            spared += to - from;
            if unheard.is_some() { listen.push(row) } else { keep.push(row) }
        } else {
            saved += to - from;
            times.push(s["cut"].clone());
            remove.push(row);
        }
    }
    let mut notes: Vec<String> = marks.iter().zip(&best).filter(|(_, b)| b.is_none()).map(|(m, _)| format!("The script asks for a pause before \u{201c}{}\u{201d}. No long pause was found there.", m.shown)).collect();
    for ((m, f), b) in marks.iter().zip(&fits).zip(&best) {
        let places = f.iter().filter(|f| b.is_some() && *f == b).count();
        if places > 1 {
            notes.push(format!("The pause that the script asks for before \u{201c}{}\u{201d} fits {places} places equally well, so all of them stay.", m.shown));
        }
    }
    notes.extend(list(&config["left_out"], "left_out")?.iter().filter_map(|t| t.as_str().map(str::to_string)));
    if !listen.is_empty() {
        notes.push("Some pauses may hold sound, so they stay. Listen to each one before you add it.".into());
    }
    if text.is_some() && marks.is_empty() {
        notes.push("No pause is marked in the script, or it cannot be read as text. Marks look like (beat) or (pause).".into());
    }
    if !remove.is_empty() && !said.is_empty() {
        notes.push("A pause before a surprise is often not recognized. Look through the pauses to shorten, and take out any that were meant.".into());
    }
    if said.is_empty() && !silences.is_empty() {
        notes.push("There are no words to go by, so no pause could be told to be deliberate. Listen before you shorten them.".into());
    }
    Ok(json!({"times": times, "keep": keep, "remove": remove, "listen": listen, "seconds_saved": round(saved), "seconds_kept": round(spared), "notes": notes}))
}
