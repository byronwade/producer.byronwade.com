//! Candidate highlights: a run of whole sentences that opens with a setup and ends on its payoff.
//!
//! The clues are openings that start a story or a question, closings that settle one, a laugh or
//! a loud moment, and pauses that separate topics. They say where to look, not what is good.
use crate::{
    input::{self, list, Take},
    number, round,
    selects::{edges, id, leans_back},
    text::{self, stem},
    timeline::{self, fine, Margins, Piece, Rate, Timeline},
    Result,
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

/// Phrases match whole words. A leading ^ means only at the start of the sentence.
const SETUPS: &[(&str, f64)] = &[
    ("^one time", 0.8), ("^one day", 0.7), ("^once", 0.6), ("^so one", 0.6), ("^there was", 0.5), ("^when i was", 0.7), ("^years ago", 0.7), ("years ago", 0.4),
    ("^imagine", 0.7), ("^picture this", 0.8), ("^have you ever", 0.8), ("let me tell you", 0.8), ("i will never forget", 0.8), ("ill never forget", 0.8),
    ("^the problem", 0.5), ("^the hardest", 0.6), ("^the biggest", 0.6), ("^the worst", 0.6), ("the first time", 0.5), ("^nobody", 0.6), ("^no one", 0.6), 
    ("^most people", 0.7), ("^people think", 0.8), ("^people always", 0.6), ("^heres the thing", 0.7),
    ("^i used to", 0.6), ("^i thought", 0.5), ("^the question", 0.5), ("^story time", 0.9), ("^this is the story", 0.9), ("^what if", 0.6), ("^last year", 0.5), ("^last week", 0.5),
];
const PAYOFFS: &[(&str, f64)] = &[
    ("turned out", 0.8), ("turns out", 0.8), ("it was actually", 0.5), ("thats when", 0.6), ("that is when", 0.6), ("^and then", 0.3), ("the truth is", 0.7), ("the point is", 0.7), ("the lesson", 0.7),
    ("the trick is", 0.6), ("the answer is", 0.7), ("the secret is", 0.7), ("i realized", 0.6), ("i learned", 0.6), ("in the end", 0.6), ("^finally", 0.5), ("ever since", 0.5), ("to this day", 0.6),
    ("changed my life", 0.7), ("changed everything", 0.7), ("^we won", 0.7), ("^i won", 0.7), ("it worked", 0.6), 
    ("the first time", 0.3), ("^you should", 0.3), ("you should", 0.3), ("^never", 0.4), ("^always", 0.4), ("the best", 0.3), ("the worst", 0.3), ("i still", 0.3), 
];
const REACTIONS: &[&str] = &["no way", "oh my god", "oh wow", "wow", "that is incredible", "that is amazing", "that is beautiful", "thats incredible", "thats amazing", "that is hilarious", "are you serious", "you are kidding", "i love that", "i like that"];
const LAUGHS: &[&str] = &["laughter", "laughs", "laughing", "laugh", "applause", "cheering", "crowdcheering", "haha", "hahaha"];
const ASKS: &str = "asks a question";
/// Housekeeping sounds excited too, but it is not a story.
const CHORES: &[&str] = &[
    "subscribe", "sponsor", "brought to you", "newsletter", "link in the description", "in the description", "the notes", "percent off", "use the code", "use code", "giveaway", "short break", "thank you for watching",
    "thanks for watching", "thank you for the support", "thanks for the support", "welcome back", "thank you so much for", "thanks for having", "good night", "see you", "thank you for coming", "thank you all", "where can people", "where can we find", "follow me", "find you", "on patreon", "merch",
];

fn has(words: &[String], phrase: &str) -> bool {
    let (start, phrase) = phrase.strip_prefix('^').map_or((false, phrase), |p| (true, p));
    let want: Vec<&str> = phrase.split(' ').collect();
    let mut from = 0;
    if start {
        // "So", "and" and "well" in front do not hide an opening.
        from = words.iter().take_while(|w| ["so", "and", "well", "okay", "but", "um", "uh"].contains(&w.as_str())).count();
        if words.starts_with(&want.iter().map(|w| w.to_string()).collect::<Vec<_>>()) {
            return true;
        }
    }
    words.get(from..).is_some_and(|w| if start { w.len() >= want.len() && want.iter().zip(w).all(|(a, b)| a == b) } else { w.windows(want.len()).any(|x| x.iter().zip(&want).all(|(a, b)| a == b)) })
}

/// What the rules noticed in one sentence.
#[derive(Clone, Debug, Default)]
pub struct Signs {
    pub setup: f64,
    pub payoff: f64,
    pub why_setup: String,
    pub why_payoff: String,
    pub laugh: bool,
    pub reaction: bool,
    pub chore: bool,
    pub back: bool,
    pub count: usize,
    /// It has the words of a payoff. A laugh, a "no way" or a loud moment comes in small talk too.
    told: bool,
    keys: HashSet<String>,
}

/// A moment something outside the words was measured, such as a loud cheer or a chat rush.
pub struct Peak {
    time: f64,
    score: f64,
    kind: String,
}

pub fn peaks(config: &Value) -> Result<Vec<Peak>> {
    list(config, "peaks")?.iter().map(|p| {
        let score = number(p, "score", 1., 0., 1.)?;
        Ok(Peak { time: p["time"].as_f64().ok_or("Each peak needs a time in seconds")?, score, kind: p["kind"].as_str().unwrap_or("loud moment").into() })
    }).collect()
}

pub fn signs(t: &Take, peaks: &[Peak]) -> Vec<Signs> {
    let mut all: Vec<Signs> = (0..t.sentences.len()).map(|i| {
        let s = &t.sentences[i];
        let words: Vec<String> = s.words.iter().flat_map(|w| text::words(&t.words[*w].text)).collect();
        let last = t.words[*s.words.last().unwrap()].text.trim_end_matches(['"', '\u{201d}', ')']);
        let mut x = Signs { count: words.len(), back: leans_back(t, i), ..Default::default() };
        let shown = t.say(i);
        if let Some(sound) = text::sound(&shown.replace(' ', "")) {
            x.laugh = LAUGHS.contains(&sound.as_str());
            return x;
        }
        x.laugh = words.iter().all(|w| LAUGHS.contains(&w.as_str())) && !words.is_empty();
        x.reaction = words.len() <= 5 && REACTIONS.iter().any(|r| has(&words, &format!("^{r}"))) || words == ["what"];
        x.chore = CHORES.iter().any(|c| has(&words, c));
        for (list, score, why) in [(SETUPS, &mut x.setup, &mut x.why_setup), (PAYOFFS, &mut x.payoff, &mut x.why_payoff)] {
            for (phrase, value) in list {
                if *value > *score && has(&words, phrase) {
                    (*score, *why) = (*value, format!("says \u{201c}{}\u{201d}", phrase.trim_start_matches('^')));
                }
            }
        }
        x.told = x.payoff >= 0.5;
        if last.ends_with('?') && words.len() >= 5 {
            // An open question asks for a story. "Is it on?" asks for a yes.
            let open = ["how did", "why", "what is the", "what was", "ever", "what happened", "how do you"].iter().any(|p| has(&words, p));
            let value = if open { 0.6 } else { 0.35 };
            if value > x.setup {
                (x.setup, x.why_setup) = (value, ASKS.into());
            }
        }
        if last.ends_with('!') && words.len() >= 4 && !x.reaction {
            x.payoff = (x.payoff + 0.35).min(1.);
            x.why_payoff = if x.why_payoff.is_empty() { "is exclaimed".into() } else { format!("{} and is exclaimed", x.why_payoff) };
        }
        x.keys = words.iter().filter(|w| !text::small(w)).map(|w| stem(w)).collect();
        x
    }).collect();
    // A laugh or a "no way" belongs to the sentence it answers.
    for i in 1..all.len() {
        if !(all[i].laugh || all[i].reaction) {
            continue;
        }
        let Some(k) = (i.saturating_sub(2)..i).rev().find(|k| !all[*k].laugh && !all[*k].reaction && all[*k].count >= 4) else { continue };
        if t.sentences[i].start - t.sentences[k].end < 2. {
            let word = if all[i].laugh { "gets a laugh" } else { "gets a reaction" };
            all[k].payoff = (all[k].payoff + 0.5).min(1.);
            all[k].why_payoff = if all[k].why_payoff.is_empty() { word.into() } else { format!("{} and {word}", all[k].why_payoff) };
        }
    }
    for p in peaks {
        let k = t.sentences.partition_point(|s| s.start <= p.time);
        if let Some(k) = k.checked_sub(1).filter(|k| p.time - t.sentences[*k].end < 2.5) {
            let word = format!("has a measured {}", p.kind);
            all[k].payoff = (all[k].payoff + 0.5 * p.score).min(1.);
            all[k].why_payoff = if all[k].why_payoff.is_empty() { word } else { format!("{} and {word}", all[k].why_payoff) };
        }
    }
    all
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub take: usize,
    pub first: usize,
    /// The line that most likely settles it, and why. Without a reason it is only the last line.
    pub payoff: usize,
    pub why_payoff: String,
    /// Other lines that could be it, likeliest first.
    pub others: Vec<usize>,
    pub last: usize,
    pub score: f64,
    pub start: f64,
    pub end: f64,
    pub why: String,
    pub found_setup: bool,
    /// No line after the first is clearly worded like a payoff, so it may be nothing but talk.
    pub maybe_talk: bool,
}

impl Candidate {
    /// What a person should know about the line that is named as the payoff. It is never sure: a
    /// laugh or a loud moment comes in the middle of a story as often as at its end.
    pub fn note(&self) -> String {
        match self.why_payoff.as_str() {
            "" => "Unsure. Nothing marks the payoff, so this is only the last line.".into(),
            w => format!("Unsure. This line {w}, which is only a clue. Check it against the other lines."),
        }
    }
}

pub struct Limits {
    pub shortest: f64,
    pub longest: f64,
    pub break_after: f64,
    /// Whether a moment may also end where a longer story stops and someone else speaks up.
    pub at_answers: bool,
}

/// Whether one person told something over three lines or more, and the other then speaks up.
fn answered(t: &Take, k: usize) -> bool {
    let s = &t.sentences;
    k >= 2 && s[k].speaker.is_some() && s[k - 2..k].iter().all(|x| x.speaker == s[k].speaker) && s.get(k + 1).is_some_and(|n| n.speaker != s[k].speaker && n.start - s[k].end < 2.)
}

/// Which line of a moment is the payoff, why, and which other lines it could be. A moment often
/// runs on a little after it. When one person tells something over several lines and the other then
/// speaks up, the line before that is where the story landed. A short answer makes that surer.
fn lands(t: &Take, signs: &[Signs], first: usize, end: usize) -> (usize, String, Vec<usize>) {
    let s = &t.sentences;
    let (mut run, mut all) = (0, vec![]);
    for k in first..=end {
        run = if k > first && s[k].speaker == s[k - 1].speaker { run + 1 } else { 1 };
        if k == first || signs[k].laugh || signs[k].reaction || !s[k].complete || signs[k].count < 3 {
            continue;
        }
        let answered = run >= 3 && s[k].speaker.is_some() && s.get(k + 1).is_some_and(|n| n.speaker != s[k].speaker && n.start - s[k].end < 2.);
        let turn = if !answered { 0. } else if signs[k + 1].count <= 4 { 0.6 } else { 0.4 };
        let value = signs[k].payoff + turn;
        let why = match (signs[k].why_payoff.as_str(), answered) {
            ("", false) => String::new(),
            ("", true) => "ends a longer story before someone answers".to_string(),
            (w, true) => format!("{w} and ends a longer story before someone answers"),
            (w, false) => w.to_string(),
        };
        all.push((value, k, why));
    }
    // Without any clue the later line is the better guess.
    all.sort_by(|a, b| b.0.total_cmp(&a.0).then(if a.0 > 0. { a.1.cmp(&b.1) } else { b.1.cmp(&a.1) }));
    let others = all.iter().skip(1).take(3).map(|a| a.1).collect();
    all.into_iter().next().map_or((end, String::new(), vec![]), |(_, k, why)| (k, why, others))
}

/// A run of whole sentences that opens with a setup and ends on something that settles it.
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub first: usize,
    /// The line it ends on. Laughs and short reactions may follow until `last`.
    pub close: usize,
    pub last: usize,
    pub score: f64,
    /// It starts a topic or asks something, so nothing said before it is missed.
    pub opens: bool,
    /// It runs to the end of its topic, and something in it looks like a payoff or it is a long one.
    /// Short talk between two pauses is neither.
    pub closes: bool,
    pub marked: bool,
    found_setup: bool,
}

/// Small talk between two pauses is often shorter than this, in seconds. A longer one is only offered
/// with a warning when nothing in it looks like a payoff.
const TOPIC: f64 = 10.;

/// Whether topics are set apart by pauses, with one every two minutes or so. Where people never
/// stop, the words alone have to do, and they are often wrong.
pub fn paced(t: &Take, break_after: f64) -> bool {
    let breaks = t.sentences.windows(2).filter(|w| w[1].start - w[0].end >= break_after).count();
    breaks as f64 * 120. >= t.duration
}

/// Whether the speaker of `teller` has no more than a few words left after `last`, before the next pause.
fn done(t: &Take, signs: &[Signs], last: usize, teller: usize, break_after: f64) -> bool {
    let who = |i: usize| &t.sentences[i].speaker;
    let rest = (last + 1..t.sentences.len()).take_while(|i| *i == last + 1 || t.sentences[*i].start - t.sentences[i - 1].end < break_after);
    who(teller).is_some() && rest.filter(|i| who(*i) == who(teller)).map(|i| signs[i].count).sum::<usize>() <= 5
}

/// Every start for every sentence that could close a moment, nearest start first. Work grows with
/// the length of a recording times the longest highlight, never with its square.
pub fn runs(t: &Take, signs: &[Signs], l: &Limits) -> Vec<Vec<Run>> {
    let s = &t.sentences;
    let paced = paced(t, l.break_after);
    let mut found = Vec::new();
    for j in 0..s.len() {
        let gap = s.get(j + 1).map_or(f64::MAX, |n| n.start - s[j].end);
        // Stories are often left to land: a clear pause after a line is a small clue by itself.
        let settles = if gap >= l.break_after { 0.15 } else { 0. };
        // A whole topic may end on a word or two.
        let whole = l.at_answers && settles > 0.;
        if signs[j].chore || signs[j].laugh || signs[j].reaction || !s[j].complete || signs[j].count < 3 && !whole {
            continue;
        }
        let answers = l.at_answers && answered(t, j);
        let payoff = (signs[j].payoff + settles).min(1.).max(if answers { 0.3 } else { 0. });
        if payoff < 0.15 {
            continue;
        }
        // Laughs and short reactions right after the payoff belong to it.
        let mut last = j;
        while last + 1 < s.len() && last < j + 2 && (signs[last + 1].laugh || signs[last + 1].reaction) && s[last + 1].start - s[last].end < 1.5 {
            last += 1;
        }
        let end = s[j..=last].iter().map(|x| x.end).fold(0., f64::max);
        // Where topics are set apart by pauses, a stop before the next pause leaves something out,
        // unless the one who tells it is done and others only talk on.
        let ends = !paced || s.get(last + 1).is_none_or(|n| n.start - end >= l.break_after) || answers && done(t, signs, last, j, l.break_after);
        // The strongest payoff after the start. People often chat on for a line or two after it.
        let mut landed = if signs[j].payoff > 0. || answers { payoff } else { 0. };
        let mut starts = Vec::new();
        let (mut links, mut until) = (0., end);
        for i in (0..=j).rev() {
            // Someone who talks over the moment can finish later than its last line.
            until = f64::max(until, s[i].end);
            if until - s[i].start > l.longest || signs[i].chore {
                break;
            }
            if i < j {
                if s[i + 1].start - s[i].end >= l.break_after {
                    break; // another topic
                }
                if whole {
                    landed = landed.max(signs[i + 1].payoff).max(if i + 2 <= j && answered(t, i + 2) { 0.3 } else { 0. });
                }
                links += if signs[i].keys.intersection(&signs[j].keys).next().is_some() { 0.1 } else { 0. };
            }
            if end - s[i].start < l.shortest || signs[i].laugh || signs[i].reaction || !s[i].complete {
                continue;
            }
            let fresh = i == 0 || s[i].start - s[i - 1].end >= l.break_after || signs[i - 1].chore;
            let setup = (signs[i].setup + if fresh { 0.35 } else { 0. } - if signs[i].back && !fresh { 0.4 } else { 0. }).clamp(-1., 1.);
            starts.push(Run { first: i, close: j, last, score: 0.5 * setup + 0.5 * payoff.max(landed) + f64::min(links, 0.2), opens: fresh || signs[i].why_setup == ASKS && !signs[i].back, marked: landed > 0., closes: ends && (landed > 0. || whole && until - s[i].start >= TOPIC), found_setup: signs[i].setup >= 0.35 || fresh });
        }
        if !starts.is_empty() {
            found.push(starts);
        }
    }
    found
}

pub fn candidate(take: usize, t: &Take, signs: &[Signs], r: &Run) -> Candidate {
    let Run { first, close, last, score, found_setup, .. } = *r;
    let opening = match (signs[first].why_setup.as_str(), found_setup) {
        ("", true) => "opens a new topic after a pause".to_string(),
        ("", false) => "has no clear setup".to_string(),
        (w, _) => format!("{w} at the start"),
    };
    let closing = match signs[close].why_payoff.as_str() {
        "" if answered(t, close) => "ends a longer story before someone answers".to_string(),
        "" => "ends just before a pause".to_string(),
        w => format!("the last line {w}"),
    };
    let (a, b) = edges(t, first, last);
    let (start, end) = timeline::span(t, a, b);
    let (payoff, why_payoff, others) = lands(t, signs, first, close);
    // Small talk starts with a question and stops at a pause as well, so that is no reason by itself.
    let maybe_talk = !signs[first + 1..=close].iter().any(|s| s.told);
    let why = if maybe_talk { "No line after the first is clearly worded like a payoff, so it may be only small talk.".into() } else { format!("It {opening}, and {closing}.") };
    Candidate { take, first, payoff, why_payoff, others, last, score, start, end, why, found_setup, maybe_talk }
}

/// The best start for every sentence that could close a moment.
pub fn candidates(take: usize, t: &Take, signs: &[Signs], l: &Limits) -> Vec<Candidate> {
    runs(t, signs, l).iter().map(|starts| {
        let best = starts.iter().skip(1).fold(&starts[0], |b, r| if r.score > b.score + 1e-9 { r } else { b });
        candidate(take, t, signs, best)
    }).collect()
}

/// Best first, leaving out those that mostly repeat a better one. The second list is what was left out.
pub fn separate(mut all: Vec<Candidate>) -> (Vec<Candidate>, Vec<Candidate>) {
    all.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.start.total_cmp(&b.start)));
    let (mut keep, mut rest): (Vec<Candidate>, Vec<Candidate>) = (vec![], vec![]);
    // Only neighbors in time can overlap.
    let mut near: std::collections::BTreeMap<(usize, i64), (f64, f64)> = Default::default();
    for c in all {
        let key = |t: f64| (c.take, (t * 1000.) as i64);
        let before = near.range(..key(c.end)).next_back().is_some_and(|(k, v)| k.0 == c.take && v.1 > c.start);
        if before {
            rest.push(c);
        } else {
            near.insert(key(c.start), (c.start, c.end));
            keep.push(c);
        }
    }
    (keep, rest)
}

pub fn describe(c: &Candidate, takes: &[Take], m: &Margins, rate: Rate) -> (Piece, Value) {
    let t = &takes[c.take];
    let (a, b) = edges(t, c.first, c.last);
    let (from, to) = timeline::around(t, a, b, m, rate);
    let part = |i: usize| json!({"start": fine(t.sentences[i].start), "end": fine(t.sentences[i].end), "speaker": t.sentences[i].speaker, "text": t.say(i)});
    let v = json!({"id": id(t, from, rate), "take": t.id, "source": t.file, "in": fine(rate.time(from)), "out": fine(rate.time(to)), "seconds": fine(rate.time(to - from)),
        "score": round(c.score), "setup": part(c.first), "payoff": part(c.payoff), "setup_found": c.found_setup, "payoff_options": c.others.iter().map(|i| part(*i)).collect::<Vec<_>>(), "payoff_found": !c.why_payoff.is_empty(),
        "payoff_sure": false, "payoff_reason": c.note(), "whole_sentences": t.sentences[c.first..=c.last].iter().all(|s| s.complete),
        "text": (c.first..=c.last).map(|i| t.say(i)).collect::<Vec<_>>().join(" "), "may_be_talk": c.maybe_talk, "reason": c.why});
    (Piece { take: c.take, from, to, reason: c.why.clone(), about: json!({"highlight": v["id"], "score": v["score"]}) }, v)
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let takes = input::takes(config, true)?;
    let (m, rate) = (Margins::read(config)?, Rate::choose(config, &takes)?);
    let limits = Limits {
        shortest: number(config, "min_seconds", 8., 1., 600.)?,
        longest: number(config, "max_seconds", 60., 2., 1800.)?,
        break_after: number(config, "topic_pause", 1.5, 0.3, 30.)?,
        at_answers: false,
    };
    if limits.longest <= limits.shortest {
        return Err("max_seconds must be more than min_seconds".into());
    }
    let minimum = number(config, "minimum_score", 0.34, 0., 1.)?;
    let count = number(config, "count", 10., 1., 500.)? as usize;
    let peaks = peaks(config)?;
    if !peaks.is_empty() && takes.len() > 1 {
        return Err("Peaks belong to one recording. Run each recording by itself to use them".into());
    }
    let mut all = Vec::new();
    for (n, t) in takes.iter().enumerate() {
        all.extend(candidates(n, t, &signs(t, &peaks), &limits));
    }
    let (keep, overlapping) = separate(all);
    let mut line = Timeline::new(rate, m.handle);
    let (mut found, mut pieces, mut left) = (Vec::<Value>::new(), Vec::new(), Vec::new());
    for c in keep {
        let (piece, mut v) = describe(&c, &takes, &m, rate);
        let why = match (c.score < minimum, found.len() >= count) {
            (true, _) => "Weak clues.",
            (_, true) => "Good clues, but the list is full.",
            _ => {
                pieces.push(piece);
                found.push(v);
                continue;
            }
        };
        v["left_out"] = json!(why);
        left.push(v);
    }
    timeline::untangle(&mut pieces, &takes, rate);
    for (v, p) in found.iter_mut().zip(&pieces) {
        (v["in"], v["out"], v["seconds"]) = (json!(fine(rate.time(p.from))), json!(fine(rate.time(p.to))), json!(fine(rate.time(p.to - p.from))));
        line.push(&takes, p);
    }
    for c in overlapping.iter().filter(|c| c.score >= minimum) {
        let mut v = describe(c, &takes, &m, rate).1;
        v["left_out"] = json!("Overlaps a stronger one.");
        left.push(v);
    }
    let mut warnings: Vec<String> = takes.iter().flat_map(|t| t.warnings.clone()).collect();
    for t in takes.iter().filter(|t| t.by_pauses) {
        warnings.push(format!("{} has no punctuation, so sentences were guessed from pauses. Check where each one starts and ends.", t.id));
    }
    if found.is_empty() {
        warnings.push("No clear highlight was found. The weaker ones are listed.".into());
    }
    Ok(json!({
        "preset": "highlights", "highlights": found, "left_out": left, "timeline": line.json(),
        "counts": {"found": found.len(), "left_out": left.len(), "sentences": takes.iter().map(|t| t.sentences.len()).sum::<usize>()},
        "warnings": warnings, "limits": "The rules follow words, pauses, laughs and measured peaks. They cannot tell whether a moment is funny, true or interesting. The payoff of each one is a guess that is often wrong in lively talk, so check it against the other lines that are offered.",
        "original_preserved": true, "review_required": true,
    }))
}
