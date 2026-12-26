//! Spoken lines of the script that nobody says in the edit.
use crate::{
    clock, edit::{Heard, Speech},
    evidence::{moment, Flag, Outcome, Sure},
    script::Script,
    words::{alike, length, split, weight},
};
use serde_json::json;
use std::collections::HashMap;

/// Where one script line is heard.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub from: f64,
    pub to: f64,
    /// Share of the line that was heard, by weight.
    pub share: f64,
}

/// Words this common point everywhere, so they cannot find a place.
const COMMON: usize = 400;
/// The most words lined up at once.
const LONG: usize = 60;
const FOUND: f64 = 0.6;
const GONE: f64 = 0.35;

struct Fit {
    share: f64,
    /// Line word and heard word, in order.
    pairs: Vec<(usize, usize)>,
}

/// The best order-keeping match of a line inside a stretch of heard words.
fn line_up(line: &[String], heard: &[Heard], from: usize, to: usize, taken: &[bool]) -> Fit {
    let (n, m) = (line.len(), to - from);
    let w = m + 1;
    let mut t = vec![0f64; (n + 1) * w];
    let same: Vec<bool> = (0..n * m).map(|k| !taken[from + k % m] && alike(&line[k / m], &heard[from + k % m].word)).collect();
    for i in 1..=n {
        for j in 1..w {
            let mut best = t[(i - 1) * w + j].max(t[i * w + j - 1]);
            if same[(i - 1) * m + j - 1] {
                // Words next to each other prove more than the same words scattered about.
                let near = i > 1 && j > 1 && same[(i - 2) * m + j - 2];
                best = best.max(t[(i - 1) * w + j - 1] + weight(&line[i - 1]) + if near { 0.02 } else { 0. });
            }
            t[i * w + j] = best;
        }
    }
    let (mut i, mut j, mut pairs) = (n, m, Vec::new());
    while i > 0 && j > 0 {
        let here = t[i * w + j];
        if here == t[(i - 1) * w + j] { i -= 1 }
        else if here == t[i * w + j - 1] { j -= 1 }
        else {
            pairs.push((i - 1, from + j - 1));
            (i, j) = (i - 1, j - 1);
        }
    }
    pairs.reverse();
    // A stray "the" from the line before would stretch the match, so words far from the rest at either end are let go.
    while pairs.len() > 2 && !together(&pairs, n) {
        if pairs[1].1 - pairs[0].1 >= pairs[pairs.len() - 1].1 - pairs[pairs.len() - 2].1 { pairs.remove(0); } else { pairs.pop(); }
    }
    let all: f64 = line.iter().map(|x| weight(x)).sum();
    Fit { share: pairs.iter().map(|p| weight(&line[p.0])).sum::<f64>() / all.max(0.01), pairs }
}

/// The words are heard as one line, not picked out of several.
fn together(pairs: &[(usize, usize)], words: usize) -> bool {
    match (pairs.first(), pairs.last()) {
        (Some(a), Some(b)) => b.1 - a.1 < (b.0 - a.0 + 1) * 3 / 2 + 3 + words / 8,
        _ => false,
    }
}

/// The best place for a line among the words that are still free.
fn anywhere(line: &[String], heard: &[Heard], index: &HashMap<&str, Vec<usize>>, taken: &[bool], after: Option<usize>) -> Option<Fit> {
    let line = &line[..line.len().min(LONG)];
    let bin = (line.len() / 2 + 3) as i64;
    let mut votes: HashMap<i64, f64> = HashMap::new();
    for (k, w) in line.iter().enumerate() {
        for at in index.get(w.as_str()).filter(|v| v.len() <= COMMON).into_iter().flatten().filter(|at| !taken[**at]) {
            let b = (*at as i64 - k as i64).div_euclid(bin);
            *votes.entry(b).or_default() += weight(w);
            *votes.entry(b - 1).or_default() += weight(w) * 0.999;
        }
    }
    let mut best: Vec<(i64, f64)> = votes.into_iter().collect();
    best.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let gap = |f: &Fit| after.zip(f.pairs.first()).map_or(0., |(a, p)| (p.1 as f64 - a as f64).abs());
    let mut top: Option<Fit> = None;
    for (b, _) in best.into_iter().take(8) {
        let from = (b * bin - 2).max(0) as usize;
        let to = (from + bin as usize * 2 + line.len() * 3 / 2 + 6).min(heard.len());
        if from >= to { continue }
        let f = line_up(line, heard, from, to, taken);
        if together(&f.pairs, line.len()) && top.as_ref().is_none_or(|t| f.share > t.share + 0.03 || (f.share > t.share - 0.03 && gap(&f) < gap(t))) { top = Some(f) }
    }
    top
}

/// The nearest lines of the same scene that were heard, before and after this one.
fn beside_line(script: &Script, fits: &[Option<Fit>], i: usize) -> (Option<usize>, Option<usize>) {
    let same = |k: &usize| script.lines[*k].scene == script.lines[i].scene;
    ((0..i).rev().take_while(same).find(|k| fits[*k].is_some()), (i + 1..fits.len()).take_while(same).find(|k| fits[*k].is_some()))
}

pub fn check(script: &Script, speech: &Speech, flags: &mut Vec<Flag>) -> (Outcome, Vec<Option<Place>>) {
    let heard = &speech.words;
    let mut places: Vec<Option<Place>> = vec![None; script.lines.len()];
    if script.lines.is_empty() {
        return (Outcome::Not("The script has no spoken lines.".into()), places);
    }
    if heard.is_empty() {
        return (Outcome::Not(if speech.unread > 0 { "None of the sound in this edit has a transcript." } else { "There is no transcript of this edit." }.into()), places);
    }
    let lines: Vec<Vec<String>> = script.lines.iter().map(|l| split(&l.text)).collect();
    let mut index: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, h) in heard.iter().enumerate() { index.entry(&h.word).or_default().push(i) }
    let mut taken = vec![false; heard.len()];
    let mut fits: Vec<Option<Fit>> = lines.iter().map(|_| None).collect();
    let value = |l: &[String]| l.iter().map(|w| weight(w)).sum::<f64>();
    let mut turn: Vec<usize> = (0..lines.len()).filter(|i| value(&lines[*i]) >= 3.).collect();
    turn.sort_by(|a, b| value(&lines[*b]).total_cmp(&value(&lines[*a])));
    // A line that the script repeats belongs nearest to the line before it.
    let after = |i: usize, fits: &[Option<Fit>]| (0..i).rev().take(4).find_map(|p| fits[p].as_ref()?.pairs.last().map(|x| x.1));
    // The surest matches take their words first. Otherwise a line that was cut borrows them from a line much like it.
    for least in [0.85, 0.7, FOUND] {
        for &i in &turn {
            if fits[i].is_some() { continue }
            if let Some(f) = anywhere(&lines[i], heard, &index, &taken, after(i, &fits)).filter(|f| f.share >= least) {
                f.pairs.iter().for_each(|p| taken[p.1] = true);
                fits[i] = Some(f);
            }
        }
    }
    // Heard words between the lines around line i.
    let window = |i: usize, fits: &[Option<Fit>]| -> (Option<usize>, Option<usize>) {
        let (a, b) = beside_line(script, fits, i);
        (a.map(|k| fits[k].as_ref().unwrap().pairs.last().unwrap().1), b.map(|k| fits[k].as_ref().unwrap().pairs[0].1))
    };
    let free = vec![false; heard.len()];
    let mut order = turn.clone();
    order.sort();
    for &i in &order {
        if fits[i].is_some() { continue }
        let line = &lines[i][..lines[i].len().min(LONG)];
        let room = line.len() * 2 + 10;
        let (a, b) = window(i, &fits);
        let (from, to) = match (a, b) {
            (Some(a), Some(b)) => (a + 1, b.min(a + 400)),
            (Some(a), None) => (a + 1, (a + 1 + room).min(heard.len())),
            (None, Some(b)) => (b.saturating_sub(room), b),
            _ => continue,
        };
        // Words that a similar line took from far away go back to the line that belongs here.
        let to = to.max(from);
        let f = line_up(line, heard, from, to, &free);
        if f.share >= FOUND && together(&f.pairs, line.len()) {
            let mine: Vec<usize> = f.pairs.iter().map(|p| p.1).collect();
            let others: Vec<usize> = (0..fits.len()).filter(|k| fits[*k].as_ref().is_some_and(|o| o.pairs.iter().any(|p| mine.contains(&p.1)))).collect();
            for k in &others { fits[*k].take().unwrap().pairs.iter().for_each(|p| taken[p.1] = false) }
            mine.iter().for_each(|w| taken[*w] = true);
            fits[i] = Some(f);
            for k in others {
                if let Some(f) = anywhere(&lines[k], heard, &index, &taken, after(k, &fits)).filter(|f| f.share >= FOUND) {
                    f.pairs.iter().for_each(|p| taken[p.1] = true);
                    fits[k] = Some(f);
                }
            }
            continue;
        }
        // The line beside it may have reached into its words for one that was not heard. Both must fit without sharing.
        let beside: [Option<usize>; 2] = beside_line(script, &fits, i).into();
        let mut both = None;
        for k in beside.into_iter().flatten() {
            let held = fits[k].as_ref().unwrap();
            let (first, last) = (held.pairs[0].1, held.pairs.last().unwrap().1);
            let (from, to) = (from.min(first), to.max(last + 1).min(from.min(first) + 400));
            let mut other = taken.clone();
            held.pairs.iter().for_each(|p| other[p.1] = false);
            let there = &lines[k][..lines[k].len().min(LONG)];
            // Whichever is said first takes its words first, from the outside in.
            for turn in [true, false] {
                let mut busy = other.clone();
                let one = line_up(if turn { line } else { there }, heard, from, to, &busy);
                one.pairs.iter().for_each(|p| busy[p.1] = true);
                let two = line_up(if turn { there } else { line }, heard, from, to, &busy);
                let (mine, theirs) = if turn { (one, two) } else { (two, one) };
                let apart = mine.pairs.first().zip(theirs.pairs.last()).is_some_and(|(m, t)| m.1 > t.1) || theirs.pairs.first().zip(mine.pairs.last()).is_some_and(|(t, m)| t.1 > m.1);
                if apart && mine.share >= FOUND && theirs.share >= FOUND && together(&mine.pairs, line.len()) && together(&theirs.pairs, there.len()) { both = Some((k, mine, theirs)) }
            }
        }
        if let Some((k, mine, theirs)) = both {
            fits[k].as_ref().unwrap().pairs.iter().for_each(|p| taken[p.1] = false);
            mine.pairs.iter().chain(&theirs.pairs).for_each(|p| taken[p.1] = true);
            (fits[i], fits[k]) = (Some(mine), Some(theirs));
            continue;
        }
        // A line that was reworded is only believed between its neighbors.
        if a.is_none() || b.is_none() || from >= to { continue }
        let f = line_up(line, heard, from, to, &taken);
        if f.share >= GONE && f.pairs.len() >= 3 && together(&f.pairs, line.len()) {
            f.pairs.iter().for_each(|p| taken[p.1] = true);
            fits[i] = Some(f);
        }
    }
    // Two people who talk at once have their words mixed when they are sorted by time. Each voice alone still reads well.
    let voices = heard.iter().map(|h| h.voice).max().unwrap_or(0) + 1;
    for voice in (0..voices).filter(|_| voices > 1) {
        let mine: Vec<usize> = (0..heard.len()).filter(|k| heard[*k].voice == voice).collect();
        let alone: Vec<Heard> = mine.iter().map(|k| heard[*k].clone()).collect();
        let mut index: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, h) in alone.iter().enumerate() { index.entry(&h.word).or_default().push(i) }
        for &i in &turn {
            if fits[i].is_some() { continue }
            let busy: Vec<bool> = mine.iter().map(|k| taken[*k]).collect();
            if let Some(f) = anywhere(&lines[i], &alone, &index, &busy, None).filter(|f| f.share >= FOUND) {
                let pairs: Vec<(usize, usize)> = f.pairs.iter().map(|p| (p.0, mine[p.1])).collect();
                pairs.iter().for_each(|p| taken[p.1] = true);
                fits[i] = Some(Fit { share: f.share, pairs });
            }
        }
    }
    let mut short = 0;
    for i in 0..lines.len() {
        if fits[i].is_some() || lines[i].is_empty() || value(&lines[i]) >= 3. { continue }
        let (a, b) = window(i, &fits);
        let from = a.map_or_else(|| b.map_or(0, |b| b.saturating_sub(25)), |a| a + 1);
        let to = b.unwrap_or_else(|| (from + 25).min(heard.len()));
        let f = if from < to { Some(line_up(&lines[i], heard, from, to.min(from + 400), &taken)) } else { None };
        match f.filter(|f| f.share >= FOUND) {
            Some(f) => { f.pairs.iter().for_each(|p| taken[p.1] = true); fits[i] = Some(f) }
            None if length(&lines[i]) <= 3. => short += 1,
            None => {}
        }
    }
    let long: Vec<usize> = (0..lines.len()).filter(|i| value(&lines[*i]) >= 3.).collect();
    let good = long.iter().filter(|i| fits[**i].is_some()).count();
    if long.len() >= 4 && good * 10 < long.len() * 3 {
        return (Outcome::Not(format!("Only {good} of {} longer lines are heard, so this transcript may belong to another edit or script.", long.len())), places);
    }
    for (p, f) in places.iter_mut().zip(&fits) {
        *p = f.as_ref().map(|f| Place { from: heard[f.pairs[0].1].from, to: heard[f.pairs.last().unwrap().1].to, share: f.share });
    }
    // A scene with none of its lines is one finding, not twenty.
    let mut whole: HashMap<usize, (usize, usize)> = HashMap::new();
    for (i, l) in script.lines.iter().enumerate().filter(|(i, _)| length(&lines[*i]) > 3.) {
        if let Some(s) = l.scene {
            let e = whole.entry(s).or_default();
            e.0 += 1;
            e.1 += fits[i].is_some() as usize;
        }
    }
    let mut told = Vec::new();
    for (i, l) in script.lines.iter().enumerate() {
        if length(&lines[i]) <= 3. { continue }
        let place = json!({"line": l.line, "scene": l.scene.map(|s| script.scenes[s].number.clone()), "speaker": l.speaker, "text": l.text});
        let who = if l.speaker.is_empty() { String::new() } else { format!("{}: ", l.speaker) };
        if let Some(f) = &fits[i] {
            cut_short(&lines[i], f, heard, &who, l, place, flags);
            continue;
        }
        if let Some((n, 0)) = l.scene.and_then(|s| whole.get(&s)).filter(|c| c.0 > 1) {
            let s = l.scene.unwrap();
            if told.contains(&s) { continue }
            told.push(s);
            let before = (0..i).rev().find_map(|k| places[k]).map(|p| p.to);
            let after = (i..lines.len()).find_map(|k| places[k]).map(|p| p.from);
            let mut moments: Vec<_> = before.map(|t| moment(t, "The last line heard before this scene")).into_iter().collect();
            moments.extend(after.map(|t| moment(t, "The next line heard after it")));
            flags.push(Flag { check: "missing_lines", sure: Sure::High, message: format!("None of the {n} longer lines of {} is heard in the edit.", script.scenes[s].name()),
                because: "The transcript of the edit was compared with every line of the scene. A scene that was cut on purpose looks the same.".into(), moments, script: place, measured: json!({"lines": n}) });
            continue;
        }
        let (a, b) = window(i, &fits);
        let (from, to) = (a.map(|a| heard[a].to), b.map(|b| heard[b].from));
        let reach = (from.unwrap_or_else(|| to.map_or(0., |t| t - 15.)).max(0.), to.unwrap_or_else(|| from.map_or(0., |t| t + 15.)));
        let loose: Vec<&Heard> = heard.iter().enumerate().filter(|(k, h)| !taken[*k] && h.from >= reach.0 - 0.01 && h.to <= reach.1 + 0.01).map(|x| x.1).collect();
        let doubt = speech.doubtful.iter().any(|d| d.0 < reach.1 && d.1 > reach.0);
        let other = loose.len() as f64 / lines[i].len() as f64;
        let known = from.is_some() && to.is_some();
        // Words beside the gap may belong to this line even though another line was matched to them.
        let around = (a.map_or(0, |a| a.saturating_sub(lines[i].len() + 4)), b.map_or(heard.len(), |b| (b + lines[i].len() + 4).min(heard.len())));
        let around = (around.0, around.1.min(around.0 + 400));
        let alike_near = around.0 < around.1 && line_up(&lines[i][..lines[i].len().min(LONG)], heard, around.0, around.1, &free).share >= 0.5;
        // One line is never certain: a transcript can drop or garble a whole sentence that was said.
        let sure = if doubt || alike_near || other >= 0.6 || !known { Sure::Low } else { Sure::Medium };
        let mut because = "No stretch of the transcript says this line.".to_string();
        if !loose.is_empty() {
            let said: Vec<&str> = loose.iter().take(14).map(|h| h.shown.as_str()).collect();
            because += &format!(" Where it should be, the transcript has: \u{201c}{}\u{201d}. The line may have been reworded or misheard.", said.join(" "));
        }
        if alike_near { because += " Many of its words are heard right beside that place, so it may be a line that was misheard." }
        if doubt { because += " Some of the sound near it could not be read, so listen before you act." }
        let mut moments: Vec<_> = from.map(|t| moment(t, format!("The line before it ends at {}", clock(t)))).into_iter().collect();
        moments.extend(to.map(|t| moment(t, format!("The line after it starts at {}", clock(t)))));
        flags.push(Flag { check: "missing_lines", sure, message: format!("This line is not heard in the edit: {who}\u{201c}{}\u{201d}", l.text), because, moments, script: place, measured: json!({"other_words_there": loose.len()}) });
    }
    let mut notes = Vec::new();
    if short > 0 { notes.push(format!("{} too short to be sure about, so {} left out.", crate::plural(short, "missing line") + if short == 1 { " is" } else { " are" }, if short == 1 { "it was" } else { "they were" })) }
    if speech.unread > 0 { notes.push(format!("{} of the sound {} no transcript.", crate::plural(speech.unread, "piece"), if speech.unread == 1 { "has" } else { "have" })) }
    (Outcome::Checked { count: script.lines.len() - short, note: Some(notes.join(" ")).filter(|s| !s.is_empty()) }, places)
}

/// A line that starts or stops in the middle, with the cut right there.
fn cut_short(line: &[String], f: &Fit, heard: &[Heard], who: &str, l: &crate::script::Line, place: serde_json::Value, flags: &mut Vec<Flag>) {
    let mut edges = vec![(None, Some(f.pairs[0]))];
    edges.extend(f.pairs.windows(2).map(|p| (Some(p[0]), Some(p[1]))));
    edges.push((f.pairs.last().copied(), None));
    for (a, b) in edges {
        let (from, to) = (a.map_or(0, |p| p.0 + 1), b.map_or(line.len().min(LONG), |p| p.0));
        let lost = &line[from.min(to)..to];
        let instead = match (a, b) { (Some(a), Some(b)) => b.1 - a.1 - 1, (Some(a), None) => heard[a.1 + 1..].iter().take(3).filter(|h| h.from - heard[a.1].to < 0.6).count(), (None, Some(b)) => heard[..b.1].iter().rev().take(3).filter(|h| heard[b.1].from - h.to < 0.6).count(), _ => 0 };
        // Other words in the gap mean that the actor said it another way.
        if length(lost) < 5. || lost.iter().map(|w| weight(w)).sum::<f64>() < 3. || instead > 1 { continue }
        let at = a.map_or_else(|| heard[b.unwrap().1].from, |a| heard[a.1].to);
        flags.push(Flag { check: "missing_lines", sure: Sure::Medium, message: format!("Part of this line is missing: {who}\u{201c}{}\u{201d}", l.text),
            because: format!("{} words are not heard: {}. The rest of the line is there. It may be a planned trim.", lost.len(), lost.join(" ")), moments: vec![moment(at, "Where the words are missing")], script: place, measured: json!({"words_missing": lost.len()}) });
        return;
    }
}
