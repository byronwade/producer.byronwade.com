//! A reel of the moments that mention what was asked for. Everything that was found but not
//! used stays in the result with its own in and out points.
use crate::{
    input::{self, choice, strings, times, Take},
    number, round,
    text::{self, stem},
    timeline::{self, fine, to_beats, Margins, Piece, Rate, Timeline},
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

/// Openings that point back at something said before.
pub fn leans_back(take: &Take, sentence: usize) -> bool {
    const BACK: &[&str] = &["and", "but", "because", "he", "she", "they", "it", "that", "this", "those", "these", "then", "which", "also", "his", "her", "their"];
    let s = &take.sentences[sentence];
    s.words.first().is_some_and(|w| BACK.contains(&text::plain(&take.words[*w].text).as_str()))
}

struct Term {
    shown: String,
    /// Stems that must follow each other. Usually just one.
    keys: Vec<String>,
    weight: f64,
}

/// Quoted parts of the brief are phrases. The rest counts word by word, without small words.
fn terms(config: &Value) -> Result<Vec<Term>> {
    let brief = match &config["brief"] {
        Value::Null => "",
        v => v.as_str().ok_or("brief must be text")?,
    }.replace(['\u{201c}', '\u{201d}'], "\"");
    let mut found: Vec<Term> = Vec::new();
    let mut add = |shown: &str, keys: Vec<String>| {
        if !keys.is_empty() && !found.iter().any(|t| t.keys == keys) {
            found.push(Term { shown: shown.trim().into(), keys, weight: 1. });
        }
    };
    let keys = |s: &str| text::words(s).iter().map(|w| stem(w)).collect::<Vec<_>>();
    for (i, part) in brief.split('"').enumerate() {
        if i % 2 == 1 {
            add(part, keys(part));
        } else {
            text::words(part).iter().filter(|w| !text::small(w) && !text::filler(w)).for_each(|w| add(w, vec![stem(w)]));
        }
    }
    for t in strings(config, "terms")? {
        add(&t, keys(&t));
    }
    match found.len() {
        0 => Err("Say what to look for. Use words that people would have said".into()),
        1..=64 => Ok(found),
        _ => Err("Use at most 64 search words".into()),
    }
}

pub struct Moment {
    pub id: String,
    take: usize,
    first: usize,
    last: usize,
    hits: u64,
    score: f64,
    span: (f64, f64),
    from: i64,
    to: i64,
    words: HashSet<String>,
}

pub fn id(take: &Take, from: i64, rate: Rate) -> String {
    format!("{}@{:.2}", take.id, rate.time(from))
}

/// First and last word of a run of sentences, and whether each end is a whole sentence.
pub fn edges(take: &Take, first: usize, last: usize) -> (usize, usize) {
    let words = || take.sentences[first..=last].iter().flat_map(|s| s.words.iter().copied());
    (words().min().unwrap(), words().max().unwrap())
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let mut takes = input::takes(config, true)?;
    let mut terms = terms(config)?;
    let (m, rate) = (Margins::read(config)?, Rate::choose(config, &takes)?);
    let target = number(config, "seconds", 120., 1., 36_000.)?;
    let most = number(config, "max_moment_seconds", 25., 2., 600.)?;
    // One moment longer than the whole reel could never be used.
    let most = most.min((target - m.before - m.after).max(1.));
    takes.iter_mut().for_each(|t| t.split_long(most));
    let minimum = number(config, "minimum_match", 0.3, 0.01, 1.)?;
    let order = choice(config, "order", &["source", "best"])?;
    let reach = number(config, "beat_reach", 0.4, 0.05, 2.)?;
    let beats = times(config, "beats")?;
    let (include, exclude) = (strings(config, "include")?, strings(config, "exclude")?);
    let people = strings(config, "speakers")?;

    // Which terms each sentence holds.
    let mut wanted: HashMap<&str, Vec<usize>> = HashMap::new();
    terms.iter().enumerate().for_each(|(i, t)| wanted.entry(&t.keys[0]).or_default().push(i));
    let mut counts = vec![0usize; terms.len()];
    let mut holds: Vec<Vec<u64>> = Vec::new();
    for t in &takes {
        holds.push(t.sentences.iter().map(|s| {
            if !people.is_empty() && !s.speaker.as_ref().is_some_and(|p| people.contains(p)) {
                return 0;
            }
            let keys: Vec<String> = s.words.iter().flat_map(|w| text::words(&t.words[*w].text)).map(|w| stem(&w)).collect();
            let mut bits = 0u64;
            for i in 0..keys.len() {
                for k in wanted.get(keys[i].as_str()).into_iter().flatten() {
                    if keys[i..].starts_with(&terms[*k].keys) {
                        bits |= 1 << k;
                    }
                }
            }
            (0..terms.len()).filter(|k| bits >> k & 1 == 1).for_each(|k| counts[k] += 1);
            bits
        }).collect());
    }
    drop(wanted);
    let sentences: usize = takes.iter().map(|t| t.sentences.len()).sum();
    for (t, n) in terms.iter_mut().zip(&counts) {
        t.weight = if *n == 0 { 0. } else { (1. + sentences as f64 / *n as f64).ln() * t.keys.len() as f64 };
    }
    let all: f64 = terms.iter().map(|t| t.weight).sum();
    let share = |bits: u64| terms.iter().enumerate().filter(|(k, _)| bits >> k & 1 == 1).map(|(_, t)| t.weight).sum::<f64>() / all.max(1e-9);

    let mut moments: Vec<Moment> = Vec::new();
    for (n, t) in takes.iter().enumerate() {
        let hit = &holds[n];
        let length = |a: usize, b: usize| t.sentences[a..=b].iter().map(|s| s.end).fold(0., f64::max) - t.sentences[a].start;
        let mut at = 0;
        while at < hit.len() {
            if hit[at] == 0 {
                at += 1;
                continue;
            }
            let (mut first, mut last) = (at, at);
            // Hits with at most one other sentence between them are one moment.
            while let Some(next) = (last + 1..(last + 3).min(hit.len())).find(|k| hit[*k] != 0) {
                if length(first, next) > most || (last..next).any(|k| t.sentences[k + 1].start - t.sentences[k].end > 3.) {
                    break;
                }
                last = next;
            }
            at = last + 1;
            // "It lasted two days" needs the sentence before it, and so does an answer.
            let floor = moments.last().filter(|m| m.take == n).map_or(0, |m| m.last + 1);
            for _ in 0..2 {
                let needs = first > floor && {
                    let before = &t.sentences[first - 1];
                    let question = t.words[*before.words.last().unwrap()].text.trim_end_matches(['"', '\u{201d}']).ends_with('?') && before.speaker != t.sentences[first].speaker;
                    (leans_back(t, first) || question) && t.sentences[first].start - before.end < 2.
                };
                if !needs || length(first - 1, last) > most {
                    break;
                }
                first -= 1;
            }
            let (a, b) = edges(t, first, last);
            let (from, to) = timeline::around(t, a, b, &m, rate);
            let bits = hit[first..=last].iter().fold(0, |a, b| a | b);
            let run = &t.sentences[first..=last];
            let words = &t.words[a..=b];
            let fillers = words.iter().filter(|w| text::filler(&text::plain(&w.text))).count() as f64 / words.len() as f64;
            let clear = words.iter().map(|w| w.confidence).sum::<f64>() / words.len() as f64;
            let broken = run.iter().filter(|s| !s.complete).count() as f64 / run.len() as f64;
            let score = share(bits) - 0.3 * fillers - 0.05 * (1. - clear) - 0.1 * broken + t.rating.map_or(0., |r| (r - 2.5) * 0.04);
            moments.push(Moment {
                id: id(t, from, rate), take: n, first, last, hits: bits, score, span: timeline::span(t, a, b), from, to,
                words: words.iter().map(|w| stem(&text::plain(&w.text))).filter(|w| !w.is_empty()).collect(),
            });
        }
    }
    for wish in include.iter().chain(&exclude) {
        if !moments.iter().any(|m| m.id == *wish) {
            return Err(format!("There is no moment called {wish} for this brief"));
        }
    }

    // Best first. A person's own choice always comes before a score.
    let mut ranked: Vec<usize> = (0..moments.len()).collect();
    ranked.sort_by(|a, b| {
        let key = |i: usize| (include.contains(&moments[i].id), moments[i].score);
        key(*b).0.cmp(&key(*a).0).then(key(*b).1.total_cmp(&key(*a).1)).then(a.cmp(b))
    });
    let mut spread: HashMap<&str, usize> = HashMap::new();
    moments.iter().flat_map(|m| &m.words).for_each(|w| *spread.entry(w).or_default() += 1);
    let common = (moments.len() / 20).max(20);
    let mut holders: HashMap<&str, Vec<usize>> = HashMap::new();
    let (mut picks, mut versions): (Vec<usize>, HashMap<usize, Vec<usize>>) = (vec![], HashMap::new());
    let mut rejected: Vec<(usize, String)> = Vec::new();
    let mut warnings: Vec<String> = takes.iter().flat_map(|t| t.warnings.clone()).collect();
    let (mut total, frames) = (0, rate.nearest(target));
    for &i in &ranked {
        let x = &moments[i];
        let forced = include.contains(&x.id);
        if exclude.contains(&x.id) {
            rejected.push((i, "You left this one out.".into()));
            continue;
        }
        if x.score < minimum && !forced {
            rejected.push((i, format!("Weak match. {}", mentions(&terms, x.hits))));
            continue;
        }
        // The same thing said again is another take of a moment, not a new one.
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for w in x.words.iter().filter(|w| spread[w.as_str()] <= common) {
            holders.get(w.as_str()).into_iter().flatten().for_each(|p| *shared.entry(*p).or_default() += 1);
        }
        let twin = shared.keys().copied().find(|p| {
            let both = moments[*p].words.intersection(&x.words).count();
            both as f64 / (moments[*p].words.len() + x.words.len() - both) as f64 >= 0.55
        });
        if let Some(p) = twin.filter(|_| !forced) {
            versions.entry(p).or_default().push(i);
            rejected.push((i, format!("Another version of {}.", moments[p].id)));
            continue;
        }
        // When people talk at once, two moments can be the same seconds.
        if let Some(p) = picks.iter().find(|p| moments[**p].take == x.take && moments[**p].span.0 < x.span.1 && x.span.0 < moments[**p].span.1) {
            if !forced {
                rejected.push((i, format!("Already heard inside {}, because people talk at the same time.", moments[*p].id)));
                continue;
            }
            warnings.push(format!("You chose {} and {}, which share footage. That part plays twice.", moments[*p].id, x.id));
        }
        if total + x.to - x.from > frames && !forced {
            rejected.push((i, "Good match, but the reel is full.".into()));
            continue;
        }
        total += x.to - x.from;
        picks.push(i);
        x.words.iter().filter(|w| spread[w.as_str()] <= common).for_each(|w| holders.entry(w).or_default().push(i));
    }
    if order == "source" {
        picks.sort_by_key(|i| (moments[*i].take, moments[*i].from));
    }

    let say = |x: &Moment| takes[x.take].sentences[x.first..=x.last].iter().map(|s| takes[x.take].text(&s.words)).collect::<Vec<_>>().join(" ");
    let show = |i: usize| {
        let x = &moments[i];
        json!({"id": x.id, "take": takes[x.take].id, "source": takes[x.take].file, "in": fine(rate.time(x.from)), "out": fine(rate.time(x.to)),
            "score": round(x.score), "text": say(x)})
    };
    let mut pieces: Vec<Piece> = picks.iter().map(|i| {
        let x = &moments[*i];
        let mut about = show(*i);
        about["alternatives"] = versions.get(i).into_iter().flatten().map(|v| show(*v)).collect();
        about["whole_sentences"] = json!(takes[x.take].sentences[x.first..=x.last].iter().all(|s| s.complete));
        let chosen = if include.contains(&x.id) { "You chose this one. " } else { "" };
        Piece { take: x.take, from: x.from, to: x.to, reason: format!("{chosen}{}", mentions(&terms, x.hits)), about }
    }).collect();
    timeline::untangle(&mut pieces, &takes, rate);
    let on_beat = (!beats.is_empty()).then(|| to_beats(&mut pieces, &takes, &beats, rate, reach));
    let mut line = Timeline::new(rate, m.handle);
    pieces.iter_mut().for_each(|p| {
        (p.about["in"], p.about["out"]) = (json!(fine(rate.time(p.from))), json!(fine(rate.time(p.to))));
        line.push(&takes, p);
    });

    let absent: Vec<&str> = terms.iter().filter(|t| t.weight == 0.).map(|t| t.shown.as_str()).collect();
    for t in takes.iter().filter(|t| t.by_pauses) {
        warnings.push(format!("{} has no punctuation, so sentences were guessed from pauses. Check where each clip starts and ends.", t.id));
    }
    let cut_short = picks.iter().filter(|i| takes[moments[**i].take].sentences[moments[**i].first..=moments[**i].last].iter().any(|s| !s.complete)).count();
    if cut_short > 0 {
        warnings.push(format!("{cut_short} clip(s) hold only part of a sentence, because it was broken off or runs longer than a clip may."));
    }
    if total > frames {
        warnings.push(format!("The moments you chose are longer than the {target:.0} seconds you asked for."));
    }
    if !absent.is_empty() {
        warnings.push(format!("Not found: {}. Words are compared, not meanings, and another spelling can be missed.", absent.join(", ")));
    }
    if picks.is_empty() {
        warnings.push("Nothing matched well enough for a reel.".into());
    }
    if line.short > 0 {
        warnings.push(format!("{} clip(s) sit so close to the end of their recording that the handles are shorter than asked.", line.short));
    }
    let rejects: Vec<Value> = rejected.iter().map(|(i, why)| {
        let mut v = show(*i);
        v["reason"] = json!(why);
        v
    }).collect();
    Ok(json!({
        "preset": "selects", "timeline": line.json(), "rejected": rejects, "not_found": absent,
        "counts": {"moments": moments.len(), "selected": picks.len(), "rejected": rejected.len(), "cuts_on_beat": on_beat},
        "warnings": warnings, "limits": "Moments were found by their words only. Nothing was judged by picture or tone.",
        "original_preserved": true, "review_required": true,
    }))
}

fn mentions(terms: &[Term], hits: u64) -> String {
    let (mut has, mut lacks) = (vec![], vec![]);
    for (k, t) in terms.iter().enumerate().filter(|(_, t)| t.weight > 0.) {
        if hits >> k & 1 == 1 { has.push(t.shown.as_str()) } else { lacks.push(t.shown.as_str()) }
    }
    let mut s = format!("Mentions {}", has.join(", "));
    if !lacks.is_empty() {
        s += &format!(". Not found here: {}", lacks.join(", "));
    }
    s + "."
}
