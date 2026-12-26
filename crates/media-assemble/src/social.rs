//! Short versions of a long recording, never longer than asked, with a hook up front.
//! Wide and tall versions share one cut. Only the part of the picture that shows differs.
use crate::{
    highlights::{candidate, paced, peaks, runs, signs, Candidate, Limits, Run, Signs},
    input::{self, choice, flag, list, times, Take},
    number, round,
    selects::edges,
    text,
    timeline::{self, fine, Margins, Piece, Rate, Timeline},
    Result,
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

/// How well a line stops someone who is scrolling past.
fn hook(t: &Take, i: usize, signs: &[Signs]) -> (f64, String) {
    let s = &t.sentences[i];
    let words: Vec<String> = s.words.iter().flat_map(|w| text::words(&t.words[*w].text)).collect();
    let last = &t.words[*s.words.last().unwrap()].text;
    let (mut score, mut why) = (0f64, vec![]);
    let mut add = |yes: bool, value: f64, name: &str| {
        if yes {
            score += value;
            why.push(name.to_string());
        }
    };
    add(last.contains('?') && words.len() >= 4, 0.4, "asks a question");
    add(signs[i].setup >= 0.5, 0.35, "opens a topic");
    add(words.iter().any(|w| ["you", "your"].contains(&w.as_str())), 0.15, "speaks to the viewer");
    add(words.iter().any(|w| ["never", "nobody", "worst", "biggest", "best", "secret", "mistake", "impossible", "wrong", "only", "hardest"].contains(&w.as_str())), 0.25, "makes a strong claim");
    add(words.iter().any(|w| w.chars().any(|c| c.is_ascii_digit()) || ["hundred", "thousand", "million", "percent", "times"].contains(&w.as_str())), 0.15, "has a number");
    add(last.contains('!'), 0.15, "is exclaimed");
    if signs[i].back {
        score -= 0.3;
    }
    if s.end - s.start > 6. {
        score -= 0.2;
    }
    (score.clamp(0., 1.), why.join(", "))
}

struct Tight {
    pause: f64,
    keep: f64,
    fillers: bool,
}

/// The sentences without long pauses and "um", as runs of words.
fn tighten(t: &Take, first: usize, last: usize, how: &Option<Tight>) -> Vec<(usize, usize)> {
    let (a, b) = edges(t, first, last);
    let Some(how) = how else { return vec![(a, b)] };
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut heard = 0f64;
    for i in a..=b {
        let w = &t.words[i];
        // Only an "um" with a little air on both sides, and nobody else talking, can go without being heard.
        let alone = i > a && i < b && w.start - t.heard[i - 1] >= 0.04 && t.words[i + 1].start - w.end >= 0.04;
        if how.fillers && alone && text::filler(&text::plain(&w.text)) {
            continue;
        }
        match runs.last_mut().filter(|r| r.1 + 1 == i && w.start - heard <= how.pause) {
            Some(r) => r.1 = i,
            None => runs.push((i, i)),
        }
        heard = heard.max(w.end);
    }
    runs
}

fn pieces(c: &Candidate, t: &Take, how: &Option<Tight>, m: &Margins, rate: Rate) -> Vec<Piece> {
    let runs = tighten(t, c.first, c.last, how);
    let count = runs.len();
    let inner = how.as_ref().map_or(0., |h| h.keep / 2.);
    let all = runs.into_iter().enumerate().map(|(k, (a, b))| {
        let room = Margins { before: if k == 0 { m.before } else { inner }, after: if k + 1 == count { m.after } else { inner }, ..*m };
        let (from, to) = timeline::around(t, a, b, &room, rate);
        let reason = if k == 0 { c.why.clone() } else { "The same moment goes on after a pause or a filler word was taken out.".into() };
        Piece { take: c.take, from, to, reason, about: json!({"text": t.text(&(a..=b).collect::<Vec<_>>())}) }
    });
    // Rounding to frames must not play a frame twice, nor leave a piece without frames.
    let mut out: Vec<Piece> = Vec::with_capacity(count);
    for mut p in all {
        if let Some(q) = out.last_mut() {
            p.from = p.from.max(q.to);
            if p.from >= p.to {
                continue;
            }
        }
        out.push(p);
    }
    out
}

/// A moment shorter than this, in seconds, is hardly one. A short target can ask for less.
const SHORTEST: f64 = 6.;
/// The longest teaser, in seconds.
const TEASER: f64 = 5.;
/// No more moments are added to a version that is this full.
const FULL: f64 = 0.85;
/// Only a version this full is said to have the length that was asked for.
const REACHED: f64 = 0.97;

/// Running sums over a recording, so the tightened length of any run is known without cutting it.
struct Lengths {
    /// Seconds heard up to and including each word, with long pauses and "um" taken out.
    heard: Vec<f64>,
    /// Seconds of broken-off sentences before each sentence.
    broken: Vec<f64>,
    /// The latest earlier sentence that says the same, such as the first try of a line.
    again: Vec<Option<usize>>,
}

fn stems(t: &Take, i: usize) -> HashSet<String> {
    t.sentences[i].words.iter().flat_map(|w| text::words(&t.words[*w].text)).filter(|w| !text::filler(w)).map(|w| text::stem(&w)).collect()
}

/// Whether two sentences say the same thing. Short ones such as "I do not know" may come twice.
fn same(a: &HashSet<String>, b: &HashSet<String>) -> bool {
    let both = a.intersection(b).count();
    a.len().min(b.len()) >= 4 && both as f64 >= 0.75 * (a.len() + b.len() - both) as f64
}

impl Lengths {
    fn of(t: &Take, how: &Option<Tight>) -> Lengths {
        let (mut heard, mut total, mut until, mut skipped) = (Vec::with_capacity(t.words.len()), 0., None::<f64>, false);
        for w in &t.words {
            if how.as_ref().is_some_and(|h| h.fillers) && text::filler(&text::plain(&w.text)) {
                skipped = true;
            } else {
                let gap = until.map_or(0., |u| (w.start - u).max(0.));
                total += match how {
                    Some(h) if skipped || gap > h.pause => gap.min(h.keep),
                    _ => gap,
                } + (w.end - until.map_or(w.start, |u| u.max(w.start))).max(0.);
                until = Some(until.map_or(w.end, |u| u.max(w.end)));
                skipped = false;
            }
            heard.push(total);
        }
        let mut broken = vec![0.];
        for s in &t.sentences {
            broken.push(broken.last().unwrap() + if s.complete { 0. } else { s.end - s.start });
        }
        let said: Vec<_> = (0..t.sentences.len()).map(|i| stems(t, i)).collect();
        // Another try comes soon after the first one.
        let again = (0..said.len()).map(|i| (i.saturating_sub(40)..i).rev().find(|k| same(&said[*k], &said[i]))).collect();
        Lengths { heard, broken, again }
    }
    /// Seconds a run lasts once it is tightened. The cut itself can differ by a frame or two.
    fn seconds(&self, t: &Take, r: &Run, m: &Margins) -> f64 {
        let (a, b) = edges(t, r.first, r.last);
        self.heard[b] - self.heard[a] + t.words[a].end - t.words[a].start + m.before + m.after
    }
    /// Seconds that one line takes in a tightened version, with the pause in front of it.
    fn line(&self, t: &Take, i: usize) -> f64 {
        let (a, b) = edges(t, i, i);
        self.heard[b] - a.checked_sub(1).map_or(0., |a| self.heard[a])
    }
    fn unfinished(&self, r: &Run) -> f64 {
        self.broken[r.last + 1] - self.broken[r.first]
    }
    /// The first line of a run that is said again in it, and where it is said again.
    fn repeats(&self, r: &Run) -> Option<(usize, usize)> {
        (r.first..=r.last).find_map(|k| self.again[k].filter(|b| *b >= r.first).map(|b| (b, k)))
    }
}

/// Which runs would still be moments if the recording said nothing twice.
struct Standing {
    /// For each sentence, the earliest end of a good run that starts there or later. First with only
    /// the first try of each line, then with only the last one.
    ends: [Vec<usize>; 2],
}

impl Standing {
    /// `good` says whether a run has a clear start and a clear ending.
    fn of(t: &Take, signs: &[Signs], l: &Limits, lengths: &Lengths, good: impl Fn(&Run) -> bool) -> Standing {
        let s = &t.sentences;
        // A run never crosses a pause between topics, so only copies within one topic matter.
        let mut topic = vec![0; s.len()];
        for i in 1..s.len() {
            topic[i] = topic[i - 1] + (s[i].start - s[i - 1].end >= l.break_after) as usize;
        }
        let ends = [true, false].map(|first| {
            let mut cut = vec![false; s.len()];
            for (k, b) in lengths.again.iter().enumerate().filter_map(|(k, b)| b.map(|b| (k, b))).filter(|(k, b)| topic[*k] == topic[*b]) {
                cut[if first { k } else { b }] = true;
            }
            // Close the hole, and leave the longer of the two pauses around it.
            let (mut rest, mut shift) = (Vec::new(), 0.);
            for (i, x) in s.iter().enumerate() {
                if cut[i] {
                    let before = i.checked_sub(1).map_or(0., |p| x.start - s[p].end);
                    let after = s.get(i + 1).map_or(0., |n| n.start - x.end);
                    shift += x.end - x.start + before.min(after).max(0.);
                } else {
                    rest.push(input::Sentence { start: x.start - shift, end: x.end - shift, ..x.clone() });
                }
            }
            let kept: Vec<usize> = (0..s.len()).filter(|i| !cut[*i]).collect();
            let signs: Vec<Signs> = kept.iter().map(|i| signs[*i].clone()).collect();
            let shorter = Take { duration: t.duration - shift, sentences: rest, ..Default::default() };
            let mut ends = vec![usize::MAX; s.len()];
            for r in runs(&shorter, &signs, l).iter().flatten().filter(|r| good(r)) {
                let e = &mut ends[kept[r.first]];
                *e = kept[r.last].min(*e);
            }
            for i in (1..ends.len()).rev() {
                ends[i - 1] = ends[i - 1].min(ends[i]);
            }
            ends
        });
        Standing { ends }
    }
    /// Which copy can go so that a moment is left in this run: the second, the first, or either one.
    fn without(&self, r: &Run) -> Option<&'static str> {
        match self.ends.each_ref().map(|e| e[r.first] <= r.last) {
            [true, true] => Some("one of them"),
            [true, false] => Some("the second one"),
            [false, true] => Some("the first one"),
            [false, false] => None,
        }
    }
}

/// One whole moment, and how it is cut.
struct Part {
    moment: Candidate,
    cut: Vec<Piece>,
    frames: i64,
}

/// Picks moments for one length.
struct Picker<'a> {
    t: &'a Take,
    signs: &'a [Signs],
    /// Each run that is good enough, its length, and what it is worth apart from its length.
    runs: &'a [(Run, f64, f64)],
    tight: &'a Option<Tight>,
    m: &'a Margins,
    rate: Rate,
    lengths: &'a Lengths,
}

impl Picker<'_> {
    /// The best moment that fits into the room, away from everything in `taken`. Being long enough
    /// to fill the room counts as much as good clues do, and speech that breaks off fills nothing.
    /// `with` are the moments of the same version.
    fn best(&self, room: i64, taken: &[&Part], with: &[Part]) -> Option<Part> {
        let seconds = self.rate.time(room);
        let free = |from: f64, to: f64| taken.iter().all(|p| p.moment.end <= from || p.moment.start >= to);
        let s = &self.t.sentences;
        let mut list: Vec<(f64, &Run)> = self.runs.iter().filter(|(r, long, _)| *long <= seconds + 0.1 && free(s[r.first].start, s[r.close].end))
            .map(|(r, long, worth)| (worth + ((long - self.lengths.unfinished(r)) / seconds / FULL).clamp(0., 1.), r)).collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.first.cmp(&b.1.first)));
        let said: Vec<_> = taken.iter().flat_map(|p| p.moment.first..=p.moment.last).map(|i| stems(self.t, i)).collect();
        list.into_iter().find_map(|(_, r)| {
            let moment = candidate(0, self.t, self.signs, r);
            let cut = pieces(&moment, self.t, self.tight, self.m, self.rate);
            let frames = cut.iter().map(|p| p.to - p.from).sum();
            let new = || (r.first..=r.last).map(|i| stems(self.t, i)).all(|x| !said.iter().any(|y| same(&x, y)));
            // People can talk across the end of one moment and the start of the next.
            let apart = || {
                let mut all: Vec<Piece> = with.iter().flat_map(|p| &p.cut).chain(&cut).cloned().collect();
                timeline::untangle(&mut all, std::slice::from_ref(self.t), self.rate);
                timeline::twice(&all) == 0
            };
            (frames <= room && free(moment.start, moment.end) && new() && apart()).then_some(Part { moment, cut, frames })
        })
    }
}

struct Shape {
    name: &'static str,
    size: [i64; 2],
}

/// Where people are in the picture, as shares of its width and height.
struct Subject {
    start: f64,
    end: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn subjects(config: &Value) -> Result<Vec<Subject>> {
    let list = list(config, "subjects")?;
    let mut all = list.iter().map(|v| {
        let n = |k: &str| v[k].as_f64();
        let s = Subject { start: n("start").or(n("time"))?, end: n("end").or(n("time"))?, x: n("x")?, y: n("y")?, w: n("width")?, h: n("height")? };
        (s.x >= 0. && s.y >= 0. && s.w > 0. && s.h > 0. && s.x + s.w <= 1.001 && s.y + s.h <= 1.001 && s.end >= s.start).then_some(s)
    }).collect::<Option<Vec<_>>>().ok_or("Each subject needs a start, an end, and x, y, width and height as shares of the picture from 0 to 1")?;
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(all)
}

fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.)
}

/// The largest window of the wanted shape, placed over the subject.
fn frame(shape: &Shape, source: f64, subjects: &[Subject], from: f64, to: f64) -> Value {
    let ratio = shape.size[0] as f64 / shape.size[1] as f64 / source;
    let (w, h) = if ratio < 1. { (ratio, 1.) } else { (1., 1. / ratio) };
    let near: Vec<&Subject> = subjects.iter().filter(|s| s.start < to && s.end >= from).collect();
    if w > 0.999 && h > 0.999 {
        return json!({"x": 0., "y": 0., "width": 1., "height": 1., "check": false, "reason": "The whole picture fits."});
    }
    if near.is_empty() {
        return json!({"x": round((1. - w) / 2.), "y": round((1. - h) / 2.), "width": fine(w), "height": fine(h), "check": true,
            "reason": "Nobody said where the subject is, so this is the middle of the picture. Check it, or use automatic reframing."});
    }
    let low = |f: fn(&Subject) -> f64| near.iter().map(|s| f(s)).fold(1., f64::min);
    let high = |f: fn(&Subject) -> f64| near.iter().map(|s| f(s)).fold(0., f64::max);
    let (left, right, top, bottom) = (low(|s| s.x), high(|s| s.x + s.w), low(|s| s.y), high(|s| s.y + s.h));
    let fits = right - left <= w + 1e-6 && bottom - top <= h + 1e-6;
    // When one window cannot hold everything, stay where the subject is for the longest time. An
    // average of two places would show neither.
    let middle = |f: fn(&Subject) -> f64| {
        let mut all: Vec<(f64, f64)> = near.iter().map(|s| (f(s), s.end.min(to) - s.start.max(from) + 1e-3)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let half = all.iter().map(|a| a.1).sum::<f64>() / 2.;
        let mut passed = 0.;
        all.iter().find(|a| { passed += a.1; passed >= half }).map_or(0.5, |a| a.0)
    };
    let (cx, cy) = if fits { ((left + right) / 2., (top + bottom) / 2.) } else { (middle(|s| s.x + s.w / 2.), middle(|s| s.y + s.h / 2.)) };
    json!({"x": fine((cx - w / 2.).clamp(0., 1. - w)), "y": fine((cy - h / 2.).clamp(0., 1. - h)), "width": fine(w), "height": fine(h), "check": !fits,
        "reason": if fits { "The subject fits inside for the whole clip." } else { "The subject moves or is wider than this window. Use automatic reframing here." }})
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    if !list(config, "takes")?.is_empty() {
        return Err("Short versions are made from one recording at a time. Give its file and transcript".into());
    }
    let takes = input::takes(config, true)?;
    let t = &takes[0];
    let (mut m, rate) = (Margins::read(config)?, Rate::choose(config, &takes)?);
    m.after = number(config, "room_after", 0.4, 0., 3.)?;
    let targets = if config["targets"].is_null() { vec![15., 30., 60.] } else { times(config, "targets")? };
    if targets.is_empty() || targets.iter().any(|t| !(3. ..=600.).contains(t)) {
        return Err("targets must be lengths from 3 to 600 seconds".into());
    }
    let each = number(config, "count", 1., 1., 50.)? as usize;
    let least = number(config, "least_fill", 0.4, 0., 1.)?;
    let minimum = number(config, "minimum_score", 0.34, 0., 1.)?;
    let tight = if flag(config, "tighten", true)? {
        Some(Tight { pause: number(config, "longest_pause", 0.5, 0.1, 5.)?, keep: number(config, "pause_kept", 0.25, 0., 2.)?, fillers: flag(config, "remove_fillers", true)? })
    } else {
        None
    };
    let join = flag(config, "join_moments", true)?;
    let break_after = number(config, "topic_pause", 1.5, 0.3, 30.)?;
    let hooks = choice(config, "hook", &["auto", "opening", "teaser"])?;
    let shapes: Vec<Shape> = {
        let asked = input::strings(config, "shapes")?;
        let asked = if asked.is_empty() { vec!["horizontal".into(), "vertical".into()] } else { asked };
        asked.iter().map(|s| Ok(match s.as_str() {
            "horizontal" => Shape { name: "horizontal", size: [1920, 1080] },
            "vertical" => Shape { name: "vertical", size: [1080, 1920] },
            "square" => Shape { name: "square", size: [1080, 1080] },
            _ => return Err("shapes must be horizontal, vertical or square".to_string()),
        })).collect::<Result<_>>()?
    };
    // The file knows its own shape, also when a phone was turned. Settings only help when it does not.
    let given = number(config, "width", 1920., 16., 16384.)? / number(config, "height", 1080., 16., 16384.)?;
    let source = t.media.shape.unwrap_or(given);
    let subjects = subjects(config)?;
    let signs = signs(t, &peaks(config)?);

    let lengths = Lengths::of(t, &tight);
    let setting = Setting { takes: &takes, signs: &signs, m: &m, rate, hooks, shapes: &shapes, source, subjects: &subjects };
    let (mut versions, mut unmet, mut plan) = (Vec::new(), Vec::new(), Vec::new());
    let mut used: Vec<(f64, f64)> = Vec::new();
    for target in &targets {
        // A teaser that was asked for needs some of the length, so it is set aside first.
        let most = rate.floor(if hooks == "teaser" { target - (target * 0.25).min(TEASER) } else { *target });
        // Pauses come out, so look a good way past the target.
        let limits = Limits { shortest: (target * least).min(SHORTEST), longest: target * if tight.is_some() { 2.5 } else { 1. }, break_after, at_answers: true };
        let (mut good, mut over) = (Vec::new(), Vec::new());
        let (mut weak, mut again) = (Vec::new(), Vec::new());
        let clear = |r: &Run| r.score >= minimum && (minimum <= 0. || r.opens && r.closes);
        for r in runs(t, &signs, &limits).into_iter().flatten() {
            // A run with nothing to show for its start or its end is only talk. Someone who sets the
            // least score to zero asks to see everything.
            if !clear(&r) {
                weak.push(r);
                continue;
            }
            let long = lengths.seconds(t, &r, &m);
            if lengths.repeats(&r).is_some() {
                let score = r.score;
                again.push((r, long, score));
                continue;
            }
            if long > target + 0.1 {
                over.push((r, long));
                continue;
            }
            // A strong first line counts, and so does not repeating another version.
            let (from, to) = (t.sentences[r.first].start, t.sentences[r.close].end);
            let seen = used.iter().any(|u| u.0 < to && from < u.1);
            good.push((r, long, r.score + 0.2 * hook(t, r.first, &signs).0 - if seen { 0.15 } else { 0. } - if r.marked { 0. } else { 0.3 }));
        }
        let standing = || Standing::of(t, &signs, &limits, &lengths, clear);
        let picker = Picker { t, signs: &signs, runs: &good, tight: &tight, m: &m, rate, lengths: &lengths };
        let mut made: Vec<Vec<Part>> = Vec::new();
        while made.len() < each {
            let Some(p) = picker.best(most, &made.iter().flatten().collect::<Vec<_>>(), &[]) else { break };
            made.push(vec![p]);
        }
        // One moment is seldom as long as asked, so others follow while there is room for a whole one.
        for k in 0..if join { made.len() } else { 0 } {
            loop {
                let frames: i64 = made[k].iter().map(|p| p.frames).sum();
                if frames as f64 >= FULL * most as f64 {
                    break;
                }
                let Some(p) = picker.best(most - frames, &made.iter().flatten().collect::<Vec<_>>(), &made[k]) else { break };
                made[k].push(p);
            }
        }
        let missing = each - made.len();
        // Too short ones are left out below.
        let kept = made.iter().filter(|m| rate.time(m.iter().map(|p| p.frames).sum()) >= target * least).count();
        // The shortest moment that no version of this length uses. A longer cut or another telling of
        // one that is used is not another moment.
        let taken: Vec<(f64, f64)> = made.iter().flatten().map(|p| (p.moment.start, p.moment.end)).collect();
        let free = |r: &Run| taken.iter().all(|p| p.1 <= t.sentences[r.first].start || p.0 >= t.sentences[r.close].end);
        let used_lines: Vec<_> = made.iter().flatten().flat_map(|p| p.moment.first..=p.moment.last).map(|i| stems(t, i)).collect();
        let mut rest: Vec<(&Run, f64)> = good.iter().map(|g| (&g.0, g.1)).chain(over.iter().map(|o| (&o.0, o.1))).filter(|g| free(g.0)).collect();
        rest.sort_by(|a, b| a.1.total_cmp(&b.1));
        let next = rest.iter().find(|(r, _)| !(r.first..=r.last).map(|i| stems(t, i)).any(|x| used_lines.iter().any(|y| same(&x, y)))).map_or(f64::MAX, |r| r.1);
        let many = kept > 1;
        for mut parts in made {
            parts.sort_by_key(|p| p.cut[0].from);
            let seconds = rate.time(parts.iter().map(|p| p.frames).sum());
            let own: Vec<(f64, f64)> = parts.iter().map(|p| (p.moment.start, p.moment.end)).collect();
            let enough = parts.iter().map(|p| p.frames).sum::<i64>() as f64 >= FULL * most as f64;
            // Only what was found out while choosing, and in the numbers of the finished version.
            let why = |seconds: f64, repeated: f64| {
                let left = target - seconds;
                let mut all = vec![format!("This version fills {:.1} of the {target} seconds.", seconds - repeated)];
                if repeated > 0. {
                    all.push(format!("Another {repeated:.1} seconds play a line twice."));
                }
                if !join {
                    all.push("Joining moments is turned off.".into());
                } else if enough {
                    all.push("No more moments were looked for after that.".into());
                } else if next < f64::MAX && next > left {
                    all.push(format!("The shortest other moment that was found runs {next:.1} seconds, and only {left:.1} are left."));
                }
                if hooks == "teaser" && repeated == 0. {
                    all.push("Some room was kept for a teaser line.".into());
                }
                let (said, rest): (Vec<_>, Vec<_>) = (0..t.sentences.len()).partition(|i| own.iter().any(|p| t.sentences[*i].start >= p.0 && t.sentences[*i].end <= p.1));
                let (said, rest) = [said, rest].map(|l| l.into_iter().map(|i| stems(t, i)).collect::<Vec<_>>()).into();
                if again.iter().any(|r| free(&r.0)) || rest.iter().any(|x| said.iter().any(|y| same(x, y))) {
                    all.push("Another part says something again.".into());
                }
                if weak.iter().any(|r| !(r.opens && r.closes) && free(r)) {
                    all.push("Other parts show no clear start or ending.".into());
                }
                if many {
                    all.push("Other versions use other moments.".into());
                }
                all.join(" ")
            };
            if seconds < target * least {
                let mut reason = format!("{} That is less than the {:.0}% you set as the least.", why(seconds, 0.), least * 100.);
                // The whole story may be long enough, and only a part of it without the repeat was left.
                if let Some((true, why)) = twice_told(&picker, &again, standing, most, next, (*target, least)).filter(|_| kept == 0) {
                    reason = format!("{reason} {why}");
                }
                plan.push(json!({"target": target, "seconds": 0., "short_by": target, "moments": 0, "reason": reason}));
                unmet.push(json!({"target": target, "possible_seconds": round(seconds), "reason": reason}));
                continue;
            }
            used.extend(parts.iter().map(|p| (p.moment.start, p.moment.end)));
            let mut v = version(parts, *target, &setting);
            let (seconds, repeated) = (n(&v["seconds"]), n(&v["repeated_seconds"]));
            let why = (seconds - repeated < REACHED * target - 1e-6).then(|| why(seconds, repeated));
            v["short_by"] = json!(round(target - n(&v["seconds"])));
            v["why_short"] = json!(why);
            plan.push(json!({"target": target, "seconds": v["seconds"], "short_by": v["short_by"], "moments": v["parts"].as_array().map_or(0, Vec::len), "reason": why.unwrap_or_else(|| "It fills the length that was asked for.".into())}));
            versions.push(v);
        }
        if missing > 0 {
            let reason = if kept > 0 {
                format!("Only {kept} of the {each} versions asked for could be made. No other moment was found that could be used.")
            } else if missing < each {
                "No other moment was found that could be used.".into()
            } else if let Some((_, why)) = twice_told(&picker, &again, standing, most, next, (*target, least)) {
                why
            } else if next < f64::MAX && next > rate.time(most) {
                format!("The shortest one that was found runs {next:.1} seconds, and there is room for {:.1}. Cutting it to fit could lose its start or its end.", rate.time(most))
            } else {
                "Nothing with a clear start and a clear ending was found that fits this length.".into()
            };
            plan.push(json!({"target": target, "seconds": 0., "short_by": target, "moments": 0, "reason": reason}));
            unmet.push(json!({"target": target, "possible_seconds": 0., "reason": reason}));
        }
    }
    let mut warnings = t.warnings.clone();
    if !(config["width"].is_null() || config["height"].is_null()) && (given / source - 1.).abs() > 0.02 {
        warnings.push("The width and height that were given do not match the file, so the shape of the file was used.".to_string());
    }
    if t.media.video.is_some() && subjects.is_empty() && shapes.iter().any(|s| s.size[0] < s.size[1]) {
        warnings.push("Tall versions are cut from the middle of the picture until you mark or track the subject.".to_string());
    }
    let talk = versions.iter().filter(|v| v["may_be_talk"] == true).count();
    if talk > 0 {
        warnings.push(format!("{talk} version(s) hold a part where no line after the first is clearly worded like a payoff. It may be only small talk, so listen to it first."));
    }
    if !versions.is_empty() && !paced(t, break_after) {
        warnings.push("There are few pauses between topics, so starts and endings were guessed from words. A version can begin or stop in the middle of a story.".into());
    }
    if t.by_pauses {
        warnings.push("This transcript has no punctuation, so sentences were guessed from pauses.".into());
    }
    Ok(json!({
        "preset": "social", "versions": versions, "lengths": plan, "unmet": unmet, "counts": {"versions": versions.len(), "unmet": unmet.len()}, "warnings": warnings,
        "limits": "Hooks and endings were chosen by their words. Watch each version before you post it.", "original_preserved": true, "review_required": true,
    }))
}

/// Why nothing was made although a story was found: it says a line twice. `next` is how long the
/// shortest story without a repeat runs. The repeat itself makes plain talk look like a story, so only
/// what is still one without it counts. Also whether the repeat is all that stands in the way.
fn twice_told(p: &Picker, again: &[(Run, f64, f64)], standing: impl Fn() -> Standing, most: i64, next: f64, (target, least): (f64, f64)) -> Option<(bool, String)> {
    if again.is_empty() {
        return None;
    }
    let standing = standing();
    let again: Vec<_> = again.iter().filter(|a| standing.without(&a.0).is_some()).copied().collect();
    let room = p.rate.time(most);
    let fits = Picker { runs: &again, ..*p }.best(most, &[], &[]);
    let (r, seconds) = match &fits {
        Some(f) => (&again.iter().find(|a| a.0.first == f.moment.first && a.0.last == f.moment.last)?.0, p.rate.time(f.frames)),
        None => again.iter().filter(|a| a.1 < next).min_by(|a, b| a.1.total_cmp(&b.1)).map(|a| (&a.0, a.1))?,
    };
    let (a, b) = p.lengths.repeats(r)?;
    let line = |i: usize| {
        let at = p.t.sentences[i].start as i64;
        format!("{} at {}:{:02}", text::quote(&p.t.say(i)), at / 60, at % 60)
    };
    let both = format!("says nearly the same line twice, so it was left out: {} and {}.", line(a), line(b));
    // An estimate, so within half a second of the least it cannot tell whether the cut will do.
    let once = seconds - p.lengths.line(p.t, a).max(p.lengths.line(p.t, b));
    Some(match fits {
        Some(_) if seconds < target * least => (false, format!("A story was found, but it {both} Even with both it fills only {seconds:.1} of the {target} seconds, less than the {:.0}% you set as the least.", least * 100.)),
        Some(_) if (once - target * least).abs() < 0.5 => (true, format!("A story was found, but it {both} Without the repeat it fills about {once:.1} of the {target} seconds, and the least you set is {:.1}, so it may still be too short.", target * least)),
        Some(_) if once < target * least => (false, format!("A story was found, but it {both} Without the repeat it fills only about {once:.1} of the {target} seconds, and the least you set is {:.1}.", target * least)),
        Some(_) => (true, format!("A story that fits was found, but it {both} Cut {} out of the recording and try again.", standing.without(r)?)),
        None => (false, format!("A story was found, but it {both} With both it runs {seconds:.1} seconds, and there is room for {room:.1}.")),
    })
}

struct Setting<'a> {
    takes: &'a [Take],
    signs: &'a [Signs],
    m: &'a Margins,
    rate: Rate,
    hooks: &'a str,
    shapes: &'a [Shape],
    source: f64,
    subjects: &'a [Subject],
}

/// One version from moments in the order they were said. The first line of the first one is the hook.
fn version(mut parts: Vec<Part>, target: f64, s: &Setting) -> Value {
    let (t, rate) = (&s.takes[0], s.rate);
    // Neighbors share the quiet between them.
    let mut cut: Vec<Piece> = parts.iter().flat_map(|p| p.cut.clone()).collect();
    timeline::untangle(&mut cut, s.takes, rate);
    let mut opens = HashSet::new();
    let mut at = 0;
    for p in &mut parts {
        if at > 0 {
            opens.insert(cut[at].from);
        }
        p.frames = cut[at..at + p.cut.len()].iter().map(|c| c.to - c.from).sum();
        at += p.cut.len();
    }
    let frames: i64 = parts.iter().map(|p| p.frames).sum();
    let about: Vec<Value> = parts.iter().map(|p| {
        let c = &p.moment;
        json!({"from": fine(c.start), "to": fine(c.end), "seconds": fine(rate.time(p.frames)), "score": round(c.score), "setup": t.say(c.first), "payoff": t.say(c.payoff), "payoff_sure": false, "may_be_talk": c.maybe_talk, "reason": c.why})
    }).collect();
    let (from, to) = (parts[0].moment.start, parts.iter().map(|p| p.moment.end).fold(0., f64::max));
    let best = parts.iter().max_by(|a, b| a.moment.score.total_cmp(&b.moment.score)).unwrap().moment.clone();
    let c = parts[0].moment.clone();
    let opening = hook(t, c.first, s.signs);
    let mut lead = json!({"kind": "opening", "text": t.say(c.first), "score": round(opening.0), "at": 0., "reason": if opening.1.is_empty() { "The first line of the moment. The rules found nothing special in it.".into() } else { format!("The first line {}.", opening.1) }});
    if s.hooks == "teaser" || s.hooks == "auto" && opening.0 < 0.3 {
        let room = rate.floor(target) - frames;
        // Never the payoff itself: that would give the ending away.
        let best = (c.first + 1..c.last).filter(|i| *i != c.payoff && t.sentences[*i].complete && s.signs[*i].count >= 4).filter_map(|i| {
            let (a, b) = edges(t, i, i);
            // Someone else's words in the middle of the line would come along.
            if b - a + 1 != t.sentences[i].words.len() {
                return None;
            }
            let (from, to) = timeline::around(t, a, b, &Margins { before: 0.08, after: 0.15, ..*s.m }, rate);
            let h = hook(t, i, s.signs);
            (to - from <= room.min(rate.floor(TEASER)) && (h.0 >= 0.3 && h.0 > opening.0 + 0.1 || s.hooks == "teaser")).then_some((h, i, from, to))
        }).max_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
        if let Some(((score, why), i, from, to)) = best {
            let why = if why.is_empty() { "is the strongest short line that fits".to_string() } else { why };
            cut.insert(0, Piece { take: 0, from, to, reason: format!("Teaser: this line {why}. It plays again in its own place."), about: json!({"text": t.say(i), "repeated": true}) });
            lead = json!({"kind": "teaser", "text": t.say(i), "score": round(score), "at": 0., "reason": format!("Moved to the front because it {why}. It plays again later.")});
        } else if s.hooks == "teaser" {
            lead["reason"] = json!("There is no room for a teaser within this length, so it starts with its first line.");
        }
    }
    let repeated = rate.time(timeline::twice(&cut));
    let mut line = Timeline::new(rate, s.m.handle);
    let (mut words, mut joins) = (Vec::new(), Vec::new());
    for (k, p) in cut.iter().enumerate() {
        let (from, to, at) = (rate.time(p.from), rate.time(p.to), rate.time(line.at));
        if k > 0 {
            let q = &cut[k - 1];
            let same = !t.shots.iter().any(|x| *x > rate.time(q.to) && *x <= from);
            joins.push(json!({"at": fine(at), "left_out": fine(from - rate.time(q.to)), "jump_cut": t.media.video.is_some() && same && p.from != q.to, "new_moment": opens.contains(&p.from)}));
        }
        line.push(s.takes, p);
        // Captions follow the cut, word by word.
        for w in t.words[t.words.partition_point(|w| w.start < from - 0.05)..].iter().take_while(|w| w.start < to) {
            if w.end <= to + 0.05 && text::sound(&w.text).is_none() {
                words.push(json!({"text": w.text, "start": fine(at + (w.start - from).max(0.)), "end": fine(at + (w.end.min(to) - from).max(0.)), "speaker": w.speaker}));
            }
        }
    }
    let seconds = rate.time(line.at);
    let shapes: Vec<Value> = s.shapes.iter().filter(|_| t.media.video.is_some()).map(|shape| {
        let windows: Vec<Value> = cut.iter().enumerate().map(|(k, p)| {
            let mut v = frame(shape, s.source, s.subjects, rate.time(p.from), rate.time(p.to));
            v["link"] = json!(k + 1);
            v
        }).collect();
        json!({"shape": shape.name, "size": shape.size, "windows": windows, "check": windows.iter().any(|w| w["check"] == true)})
    }).collect();
    json!({"target": target, "seconds": fine(seconds), "repeated_seconds": fine(repeated), "score": round(best.score), "hook": lead, "may_be_talk": parts.iter().any(|p| p.moment.maybe_talk), "reason": best.why, "setup": t.say(best.first), "payoff": t.say(best.payoff), "payoff_sure": false,
        "payoff_note": best.note(), "source": t.file, "from": fine(from), "to": fine(to), "parts": about, "timeline": line.json(), "joins": joins, "sound": {"join_fade_ms": 8},
        "captions": {"words": words}, "shapes": shapes})
}
