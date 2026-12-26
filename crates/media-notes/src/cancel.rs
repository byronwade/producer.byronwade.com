//! Notes that take back another note, such as "Ignore the last note" or "Never mind".
//!
//! Only a sentence that is itself such an order counts, never a quoted or reported one. When it is not plain which note
//! is meant, it takes back nothing and a person is asked. No footage depends on that: see `alone`.
use crate::{
    facts::{ordinal, small_number, Facts, Moment, Story},
    propose::{Answer, Proposal},
    read::Note,
    rules::{classify, starts_with_verb},
    text::{has, shown, squash, starts, tokens, Kind, Token},
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
enum Which {
    /// "Never mind", "scratch that".
    That,
    Last(usize),
    First(usize),
    Numbers(Vec<usize>),
    /// "The note at 0:20".
    At,
    All,
    /// "My note", which is plain when there is only one.
    One,
    /// "My note about the pause", "Sam's last note", "some of them".
    Vague,
}

#[derive(Clone, Debug)]
pub struct Cancel {
    which: Which,
    mine: bool,
    /// "Maybe", "unless" and the like.
    unsure: bool,
    said: String,
    speaker: String,
    /// The older note that a reply quotes above its own words.
    quoted: Option<String>,
    /// The time that is written with it.
    at: Option<Moment>,
    named: Option<Moment>,
    /// What else the note asks for, and whether that comes after the cancelling words.
    pub rest: Option<(String, bool)>,
    idle: bool,
}

const CUE: &str = "ignore|disregard|undo|cancel|forget|scratch|withdraw|retract|strike|dismiss|never mind|nevermind|nvm|take|changed my mind|delete|remove|drop|skip|scrap|ignoring|withdrawing|retracting|cancelling|canceling|undoing|disregarding|not sure about|taking|keep|leave|dont|put it back";
const FILLER: &str = "actually|ok|okay|oh|ah|wait|hmm|sorry|please|also|and|but|then|no|oops|hey|hi|so|yeah|yes|well|just|now|again|edit|update|correction|ps|note|on second thought|on reflection|thinking about it|after all|you know what|\
    you can|you may|you should|we can|we should|lets|let us|id like to|i would like to|i want to|i need to|i|feel free to|all|good";
const POLITE: &str = "pls|plz|can you|could you|would you|will you|can we|could we|can i|could i|please|kindly";
const HEDGE: &str = "not sure about|not so sure about|maybe|perhaps|possibly|should we|shall we|should i|what if we|do we|i think|probably|might as well|we might|we may";
const ORDER: &str = "ignoring|withdrawing|retracting|cancelling|canceling|undoing|disregarding|forget about|forget|never mind about|never mind|nevermind about|nevermind|nvm|ignore|disregard|undo|cancel|scratch|withdraw|retract|strike|dismiss|take back";
/// These are also plain edits, so they need "my last comment" and not just "the last note".
const EDITS: &str = "delete|remove|drop|skip|scrap";
const BARE: &str = "im taking that back|im taking it back|i am taking that back|i am taking it back|i take that back|i take it back|take that back|take it back|forget i said that|forget i said it|forget i said anything|forget what i said|forget what i wrote|ignore what i said|ignore what i wrote|ignore me|\
    never mind that|never mind it|nevermind that|never mind|nevermind|nvm|ignore that|ignore it|disregard that|disregard it|forget that|forget it|scratch that|scratch it|undo that|undo it|cancel that|cancel it|strike that|withdraw that|retract that|dismiss that";
/// One of these alone is the whole order.
const ALONE: &str = "ignore|disregard|scratch|retract|cancel|undo|withdraw";
const WHOLE: &str = "everything i said|everything i wrote|all i said|all of that|all of those|all of it|all of the above|everything above|all that";
const COURTESY: &str = "please|thanks|thank you|sorry|now|then|entirely|completely|altogether|i made|i left|i wrote|i gave|i sent|too|as well|here|for now|instead|after all|guys|everyone|all";
const MUSIC: &str = "song|melody|music|phrase|scale|chord|tune|solo|piano|guitar|theme|score|riff|verse|chorus|bar|track|arpeggio|cue|jingle";
const NOUN: [&str; 14] = ["note", "comment", "suggestion", "request", "remark", "message", "notes", "comments", "suggestions", "requests", "remarks", "messages", "feedback", "point"];

fn word(t: &[Token], i: usize, any: &str) -> bool {
    t.get(i).is_some_and(|w| w.kind != Kind::Quote && any.split('|').any(|a| a == w.text))
}
fn number(t: &[Token], i: usize) -> Option<usize> {
    let w = t.get(i).filter(|w| w.kind != Kind::Quote)?;
    let n = w.text.parse().ok().or(small_number(&w.text).map(|n| n as usize)).or(word(t, i, "couple|both").then_some(2))?;
    (1..=crate::read::MOST_NOTES).contains(&n).then_some(n)
}
fn edge(t: &[Token], i: usize) -> bool {
    t.get(i).is_none_or(|w| w.kind == Kind::Mark && !w.text.starts_with('@'))
}
/// Where the courtesies after the order end.
fn courtesy(t: &[Token], mut i: usize) -> usize {
    while let Some(n) = starts(&t[i..], COURTESY).filter(|n| *n > 0) {
        i += n;
    }
    i
}

/// "The last note", "my previous two comments", "note 2": what is meant, whether it is the writer's own, and the end.
fn reference(t: &[Token], first: bool) -> Option<(Which, bool, bool, usize)> {
    let (mut i, mut mine, mut all, mut that, mut this) = (0, false, false, false, false);
    let (mut last, mut front, mut count, mut nth, mut vague, mut odd) = (false, false, None, None, false, false);
    let mut timed = false;
    if let Some(n) = starts(t, "both of them|both of those|both of these|both").filter(|n| edge(t, *n)) {
        return Some((Which::Last(2), false, false, n));
    }
    if let Some(n) = starts(t, "one of them|one of those|one of these|those|them|some of them|some of those").filter(|n| edge(t, *n)) {
        return Some((Which::Vague, false, true, n));
    }
    while i < t.len() && i < 9 && !word(t, i, &NOUN.join("|")) && !word(t, i, "one|ones") {
        if mine && last && edge(t, i) {
            // "Scratch my last" leaves the word "note" out.
            return Some((Which::Last(count.unwrap_or(1)), mine, false, i));
        } else if t[i].kind == Kind::Quote {
            return None;
        } else if word(t, i, "my|our") {
            mine = true;
        } else if word(t, i, "all|every|everything") {
            all = true;
        } else if word(t, i, "that|those") {
            that = true;
        } else if word(t, i, "this|these") {
            this = true;
        } else if word(t, i, "last|previous|prev|prior|latest|recent|preceding|above") {
            last = true;
        } else if word(t, i, "first") {
            front = true;
        } else if word(t, i, "earlier|old|older|original|other|few|some|next|second-last") {
            vague = true;
        } else if let Some(n) = number(t, i) {
            count = Some(n);
        } else if let Some(n) = ordinal(&t[i].text) {
            nth = Some(n);
        } else if word(t, i, "@t") && !timed {
            timed = true;
        } else if word(t, i, "#") {
            break;
        } else if !word(t, i, "the|of|a|most|very|just") {
            if odd || t[i].kind != Kind::Word {
                return None;
            }
            odd = true;
        }
        i += 1;
    }
    if i == t.len() && mine && last {
        return Some((Which::Last(count.unwrap_or(1)), mine, false, i));
    }
    this &= !last;
    let plural = t.get(i).is_some_and(|w| w.text.ends_with('s')) || word(t, i, "feedback");
    if word(t, i, "one|ones") && !(first && (last || that || front) && !odd) || i >= t.len() || !(word(t, i, "one|ones|#") || word(t, i, &NOUN.join("|"))) {
        return None;
    }
    i += !word(t, i, "#") as usize;
    // "Note 2", "notes 1 and 3", "comments #2-4".
    let mut j = i;
    let mut list = Vec::new();
    loop {
        while word(t, j, "#|number|no") {
            j += 1;
        }
        let Some(n) = t.get(j).filter(|w| w.kind == Kind::Number).and_then(|w| w.text.parse::<usize>().ok()) else { break };
        match list.last().copied().filter(|_| word(t, j - 1, "-|to|through")) {
            Some(from) => list.extend(from + 1..=n.min(crate::read::MOST_NOTES)),
            None => list.push(n),
        }
        j += 1;
        i = j;
        while word(t, j, ",|and|&|-|to|through") {
            j += 1;
        }
    }
    if !list.is_empty() {
        return Some((Which::Numbers(list), mine, false, i));
    }
    if timed {
        return Some((Which::At, mine, false, i));
    }
    if word(t, i, "at|from|on|around|@t") && (word(t, i, "@t") || word(t, i + 1, "@t")) {
        return Some((Which::At, mine, false, i + 1 + !word(t, i, "@t") as usize));
    }
    if word(t, i, "from|by") && t.get(i + 1).is_some_and(|w| w.kind == Kind::Word) {
        return Some((Which::Vague, false, true, i + 2));
    }
    if word(t, i, "above") {
        (last, i) = (true, i + 1);
    }
    if word(t, i, "about") && word(t, i + 1, "this|that|it") && edge(t, i + 2) {
        i += 2;
    }
    let described = word(t, i, "about|regarding|on|re|to|where|that|saying|asking|for|with");
    if described || word(t, i, "below") {
        vague = true;
    }
    if odd {
        // "Sam's last note", or "the music note".
        return Some((Which::Vague, mine, true, i));
    }
    let which = if described && !last {
        Which::Vague
    } else if all {
        Which::All
    } else if vague || last && front {
        if plural || t[..i].iter().any(|w| w.is("old") || w.is("older") || w.is("other") || w.is("next")) { Which::Vague } else { Which::One }
    } else if last && (count.is_some() || !plural) {
        Which::Last(count.unwrap_or(1))
    } else if front && (count.is_some() || !plural) {
        Which::First(count.unwrap_or(1))
    } else if let (Some(n), false) = (nth, mine) {
        Which::Numbers(vec![n])
    } else if that && !plural {
        Which::That
    } else if plural || this || nth.is_some() {
        Which::Vague
    } else {
        Which::One
    };
    Some((which, mine, this || described && last, i))
}

struct Found {
    which: Which,
    mine: bool,
    unsure: bool,
    /// Where the order begins and ends, without the words that lead up to it.
    end: usize,
}

/// A clause that starts here and is an order to take back a note.
fn clause(t: &[Token], first: bool, quiet: bool, timed: bool) -> Option<Found> {
    let (mut i, mut polite, mut hedge) = (0, false, false);
    loop {
        if let Some(n) = starts(&t[i..], POLITE) {
            (i, polite) = (i + n, true);
        } else if let Some(n) = starts(&t[i..], HEDGE) {
            (i, hedge) = (i + n, true);
        } else if starts(&t[i..], "i take|i am taking|i changed").is_some() {
            break;
        } else if let Some(n) = starts(&t[i..], FILLER) {
            i += n;
        } else if t.get(i).is_some_and(|w| w.kind == Kind::Mark && w.text != "@d" && w.text != "@db") {
            i += 1;
        } else {
            break;
        }
    }
    let rest = &t[i..];
    let end_of = |i: usize| t[i..].iter().position(|w| w.is(".") || w.is(";") || w.is("!") || w.is("?")).map_or(t.len(), |n| i + n);
    let from = i;
    let found = |which, mine, unsure: bool, end: usize| {
        let stop = end_of(end);
        let asked = t.get(stop).is_some_and(|w| w.is("?")) && !polite;
        let open = has(&t[from..stop], "if|unless|until|except|but keep|but not|but still|depending|or");
        Some(Found { which, mine, unsure: unsure || hedge || asked || open, end })
    };
    // "Not sure about my last note" has no order in it, but the doubt is about the note.
    let order = starts(rest, ORDER).or((hedge && i > 0 && t[i - 1].is("about")).then_some(0));
    if let Some((n, w)) = order.and_then(|n| starts(&rest[n..], WHOLE).map(|w| (n, w))) {
        let end = courtesy(t, i + n + w);
        return if first && edge(t, end) { found(Which::All, has(&rest[..n + w], "i"), false, end) } else { None };
    }
    if first && starts(rest, ALONE) == Some(1) && rest.get(1).is_none_or(|w| w.is(".") || w.is("!")) {
        return found(Which::That, false, false, i + 1);
    }
    if let Some((n, weak)) = order.map(|n| (n, false)).or(starts(rest, EDITS).map(|n| (n, true))) {
        if let Some((which, mine, unsure, len)) = reference(&rest[n..], first) {
            let from = i + n;
            let sure_noun = !has(&rest[n..n + len], "note|notes|one|ones|point");
            if weak && !(sure_noun || mine) {
                return None;
            }
            let mut end = courtesy(t, from + len);
            if word(t, end, "of|in|on|from|for") && has(&t[end..(end + 4).min(t.len())], MUSIC) {
                return None;
            }
            let clear = edge(t, end) || word(t, end, "and|but|because|since|as|it|i|we|its|im|ive");
            if !clear {
                // "My note to cut this" only describes the note, so its words ask for nothing new.
                while !edge(t, end) || t.get(end).is_some_and(|w| w.is("-")) {
                    end += 1;
                }
            }
            return found(which, mine, unsure || !clear, end);
        }
    }
    if starts(rest, "i changed my mind|changed my mind").is_some() && first {
        let end = i + starts(rest, "i changed my mind|changed my mind").unwrap();
        return if edge(t, end) { found(Which::That, false, true, end) } else { None };
    }
    if starts(rest, "ignore this|disregard this").is_some_and(|n| edge(rest, n)) && first && !timed {
        return found(Which::That, false, true, i + 2);
    }
    // A bare "never mind" later in a note is about that note, unless the note has said nothing yet.
    let n = starts(rest, BARE).filter(|_| first || quiet)?;
    let end = courtesy(t, i + n);
    if !(edge(t, end) || word(t, end, "it|i|we|its|im|ive|because|and|but")) {
        return None;
    }
    found(Which::That, false, !first, end)
}

/// "Kim: ignore the last note" names its writer, also when that name is used only once.
fn speaker(t: &[Token], text: &str) -> Option<(String, usize)> {
    let from = t.iter().position(|w| w.kind != Kind::Mark)?;
    let colon = (from + 1..=from + 3).find(|i| t.get(*i).is_some_and(|w| w.is(":")))?;
    let name = &text[t[from].at.0..t[colon - 1].at.1];
    let plain = t[from..colon].iter().all(|w| w.kind == Kind::Word) && name.starts_with(char::is_uppercase);
    let common = starts(&t[from..], FILLER).is_some() || has(&t[from..colon], CUE) || has(&t[from..colon], "shot|clip|scene|title|caption|general|fyi|nb|re|music|audio|sound|color");
    (plain && !common).then(|| (name.to_string(), colon + 1))
}

/// The older note quoted at the top of a reply, and the words after it.
fn unquoted(text: &str) -> (Option<String>, usize) {
    let mut end = 0;
    for line in text.split_inclusive('\n').take_while(|l| l.trim_start().starts_with('>')) {
        end += line.len();
    }
    let quoted: Vec<&str> = text[..end].lines().map(|l| l.trim_start_matches(['>', ' '])).collect();
    ((end > 0).then(|| quoted.join(" ")), end)
}

pub fn read(note: &Note, story: &Story) -> Option<Cancel> {
    let (quoted, from) = unquoted(&note.text);
    let text = &note.text[from..];
    let words = tokens(text);
    if !has(&words, CUE) {
        return None;
    }
    let f = Facts::read(text, story);
    let t = &f.rest[..];
    let (who, begin) = speaker(t, text).unwrap_or_default();
    let mut from = begin;
    let (start, found) = loop {
        let before = &t[begin..from];
        let words = before.iter().any(|w| w.kind != Kind::Mark);
        let first = !words;
        // "Title should read: never mind" and "he said, ignore it" repeat words and are not orders.
        let repeats = from > begin && (t[from - 1].is(",") || t[from - 1].is(":")) && has(before, "title|caption|subtitle|text|says|say|said|told|asked|wrote|reads|read|sign|lyric*|sings");
        let quiet = !classify(before, false).acts() && before.iter().all(|w| !w.text.starts_with('@'));
        if let Some(mut c) = clause(&t[from..], first, quiet, !f.moments.is_empty() || note.when.is_some()).filter(|_| !repeats) {
            if c.which == Which::That && before.iter().any(|w| NOUN.contains(&w.text.as_str())) {
                // "One of my notes is wrong, ignore it."
                c.which = Which::Vague;
            }
            break (from, c);
        }
        let next = (from..t.len()).find(|i| word(t, *i, ".|;|!|?|,|:|-|and|also|then|but"))?;
        from = next + 1;
    };
    let end = start + found.end;
    let (before, mut after) = (&t[begin..start], end);
    let strong = t.get(after).is_some_and(|w| !w.is(",") && !w.is("-"));
    while after < t.len() && (t[after].kind == Kind::Mark && !t[after].text.starts_with('@') || word(t, after, "and|but|also|then|instead|please|just")) {
        after += 1;
    }
    let later = &t[after..];
    let quote = |t: &[Token]| t.iter().any(|w| w.kind == Kind::Quote);
    let asks_after = classify(later, quote(later)).acts() && (strong && starts(&t[end..], "because|since|as|it|i|we|its|im|ive").is_none() || starts_with_verb(later));
    let asks_before = classify(before, quote(before)).acts();
    let own = before.iter().take_while(|w| w.kind == Kind::Mark).any(|w| w.is("@t")) || t[start..end].iter().take_while(|w| w.kind == Kind::Mark).any(|w| w.is("@t"));
    let slice = |a: usize, b: usize| if a < b { text[t[a].at.0..t[b - 1].at.1].trim().to_string() } else { String::new() };
    let rest = match (asks_before, asks_after) {
        (false, false) => None,
        (true, false) => Some((slice(begin, start), false)),
        (true, true) => Some((format!("{} {}", slice(begin, start), slice(after, t.len())), false)),
        // "0:30 ignore the last note, cut this" keeps its time.
        (false, true) if own && !later.iter().any(|w| w.is("@t")) => Some((format!("{} {}", f.moments[0].said, slice(after, t.len())), true)),
        (false, true) => Some((slice(after, t.len()), true)),
    };
    let idle = !asks_after && later.iter().any(|w| w.kind != Kind::Mark) || !asks_before && before.iter().any(|w| w.kind != Kind::Mark);
    Some(Cancel {
        mine: found.mine, unsure: found.unsure, speaker: who, quoted, rest, idle, said: shown(&slice(start, end)),
        at: note.when.clone().filter(|_| !note.on_screen).or(f.moments.first().cloned().filter(|_| own)),
        named: if found.which == Which::At { f.moments.get(own as usize).cloned() } else { None },
        which: found.which,
    })
}

struct Notes<'a> {
    notes: &'a [Note],
    cancels: &'a HashMap<usize, Cancel>,
    /// The proposals of each note.
    parts: Vec<Vec<usize>>,
    /// Where notes point, in the time they were written for: from, to and the note.
    places: Vec<(i64, i64, usize)>,
    /// Whether a note asks for something that can be taken back.
    asks: Vec<bool>,
    who: Vec<&'a str>,
    /// The notes of each person, in order.
    by: HashMap<&'a str, Vec<usize>>,
    /// The notes with the same words, for replies that quote one.
    words: HashMap<String, Vec<usize>>,
    named: bool,
}

fn suggests(p: &Proposal) -> bool {
    p.cancel.is_none() && (p.edit.is_some() || p.question.is_some() || p.class == Some(crate::rules::Class::Keep))
}

impl Notes<'_> {
    fn placed(&self, c: usize, m: &Moment) -> Vec<usize> {
        let mut l: Vec<usize> = self.places.iter().filter(|p| p.2 != c && (m.from >= p.0 && m.to <= p.1.max(p.0) || m.from <= p.0 && m.to >= p.1)).map(|p| p.2).collect();
        l.dedup();
        l
    }
    /// Notes with the same words as a quoted one.
    fn source(&self, c: usize, quoted: &str) -> Vec<usize> {
        self.words.get(&squash(quoted)).into_iter().flatten().copied().filter(|i| *i < c).collect()
    }

    /// The notes that a cancelling note plainly means. Nothing is guessed.
    fn resolve(&self, c: usize) -> Option<Vec<usize>> {
        let x = &self.cancels[&c];
        let me = self.who[c];
        let known = !me.is_empty() || !self.named;
        // The notes of the same person above this one.
        let own = &self.by[me];
        let own = &own[..own.partition_point(|i| *i < c)];
        let asking = |l: &[usize]| l.iter().copied().filter(|i| self.asks[*i]).collect::<Vec<_>>();
        if x.unsure {
            return None;
        }
        let mut list = if let Some(q) = &x.quoted {
            // A reply that quotes a note is about that note.
            Some(self.source(c, q)).filter(|l| l.len() == 1)
        } else {
            match &x.which {
                Which::That | Which::Last(_) | Which::First(_) => {
                    let pick = |len: usize| match x.which {
                        Which::First(n) => 0..n.min(len),
                        Which::Last(n) => len.saturating_sub(n)..len,
                        _ => len.saturating_sub(1)..len,
                    };
                    let (all, mine) = (pick(c).collect::<Vec<_>>(), own[pick(own.len())].to_vec());
                    let enough = mine.len() == match x.which { Which::Last(n) | Which::First(n) => n, _ => 1 };
                    let plain = Some(mine).filter(|l| known && enough && (x.mine || *l == all));
                    match (&x.which, &x.at) {
                        // A cancelling note with a time of its own can come from a list that is sorted by time.
                        (Which::That | Which::Last(_), Some(m)) => {
                            let there = self.placed(c, m);
                            plain.filter(|l| l.iter().all(|i| there.contains(i))).or(Some(there).filter(|l| x.which == Which::That && l.len() == 1 && l[0] < c))
                        }
                        _ => plain,
                    }
                }
                Which::Numbers(l) => {
                    let printed = self.notes.iter().any(|n| n.printed.is_some());
                    l.iter().map(|n| {
                        let by_place = n.checked_sub(1).filter(|i| *i < self.notes.len() && *i != c)?;
                        let by_print = if printed { (0..self.notes.len()).find(|i| self.notes[*i].printed == Some(*n) && *i != c)? } else { by_place };
                        (by_place == by_print).then_some(by_place)
                    }).collect()
                }
                Which::At => x.named.as_ref().map(|m| self.placed(c, m)).filter(|l| l.len() == 1 && l[0] < c),
                // The notes that were already taken back in it stay so.
                Which::All => return Some(asking(own)).filter(|l| known && !l.is_empty() && (x.mine || own.len() == c)),
                Which::One => Some(if x.mine && known && !own.is_empty() { asking(own) } else { asking(&(0..c).collect::<Vec<_>>()) }).filter(|l| l.len() == 1),
                Which::Vague => None,
            }
        }?;
        for i in list.clone() {
            if let (Some(q), _) = unquoted(&format!("{}\n", self.notes[i].text)) {
                let from = self.source(i, &q);
                if from.len() > 1 {
                    return None;
                }
                list.extend(from);
            }
        }
        list.sort_unstable();
        list.dedup();
        let clear = |i: &usize| *i != c && self.who[*i] == me && match self.cancels.get(i) {
            // "Never mind" after "never mind" can be said about either, and so can the same words twice.
            Some(other) => x.which != Which::That && list.len() == 1 && !other.said.eq_ignore_ascii_case(&x.said),
            None => self.asks[*i],
        };
        (!list.is_empty() && list.iter().all(clear)).then_some(list)
    }
}

fn names(all: &[Proposal], list: &[usize]) -> String {
    let mut ids: Vec<&str> = list.iter().take(6).map(|p| all[*p].id.as_str()).collect();
    if list.len() > 6 {
        return format!("notes {} and {} more", ids.join(", "), list.len() - 6);
    }
    let last = ids.pop().unwrap_or("");
    if ids.is_empty() { format!("note {last}") } else { format!("notes {} and {last}", ids.join(", ")) }
}

/// Take back the notes that cancelling notes plainly mean. The last note counts first, because it can cancel a cancel.
pub fn settle(all: &mut [Proposal], notes: &[Note], cancels: &HashMap<usize, Cancel>, answers: &HashMap<String, Answer>, own_time: bool) {
    if cancels.is_empty() {
        return;
    }
    let mut parts = vec![Vec::new(); notes.len()];
    let mut places = Vec::new();
    let mut asks = vec![false; notes.len()];
    for (k, p) in all.iter().enumerate() {
        parts[p.note - 1].push(k);
        let place = p.written.as_ref().map(|w| (w.from, w.to)).or((own_time && matches!(p.by, "time" | "shot")).then_some((p.from, p.to)));
        asks[p.note - 1] |= suggests(p);
        places.extend(place.filter(|_| p.cancel.is_none()).map(|w| (w.0, w.1, p.note - 1)));
    }
    let mut order: Vec<usize> = cancels.keys().copied().collect();
    order.sort_unstable_by(|a, b| b.cmp(a));
    let who: Vec<&str> = notes.iter().enumerate().map(|(i, n)| match cancels.get(&i) {
        Some(c) if n.author.is_empty() => c.speaker.as_str(),
        _ => n.author.as_str(),
    }).collect();
    let mut by: HashMap<&str, Vec<usize>> = HashMap::new();
    who.iter().enumerate().for_each(|(i, w)| by.entry(w).or_default().push(i));
    let mut words: HashMap<String, Vec<usize>> = HashMap::new();
    if notes.iter().any(|n| n.text.starts_with('>')) {
        notes.iter().enumerate().filter(|n| !n.1.text.starts_with('>')).for_each(|(i, n)| words.entry(squash(&n.text)).or_default().push(i));
    }
    let named = who.iter().any(|w| !w.is_empty());
    let book = Notes { notes, cancels, parts, places, asks, who, by, words, named };
    // Cancelling notes that a later one took back.
    let mut undone: HashSet<usize> = HashSet::new();
    for c in order {
        let me = *book.parts[c].iter().find(|p| all[**p].cancel.is_some()).unwrap();
        let can = |p: &Proposal| suggests(p) || p.taken_by.is_some() || p.cancel.is_some();
        let meant = || book.resolve(c).map(|l| l.iter().flat_map(|i| book.parts[*i].iter().copied()).filter(|p| can(&all[*p])).collect::<Vec<usize>>());
        let answer = answers.get(&all[me].id);
        let (targets, problem) = match answer {
            None if undone.contains(&c) => continue,
            None => (meant(), ""),
            Some(Answer::Yes) => (meant(), "Yes does not say which note. "),
            Some(Answer::No) => {
                all[me].summary = "Answered: this takes back nothing".into();
                all[me].taken_by = None;
                all[me].flags.retain(|f| *f != "withdrawn");
                continue;
            }
            Some(Answer::Words(_, text)) => {
                let text = text.to_lowercase();
                let ids = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !matches!(*w, "" | "note" | "notes" | "and" | "the"));
                let found: Vec<Vec<usize>> = ids.map(|id| (0..all.len()).filter(|p| *p != me && (all[*p].id == id || all[*p].note.to_string() == id) && can(&all[*p])).collect()).collect();
                let mut list = found.concat();
                list.sort_unstable();
                list.dedup();
                (Some(list).filter(|_| !found.is_empty() && found.iter().all(|f| !f.is_empty())), "That answer names no note with a request. ")
            }
        };
        let Some(targets) = targets else {
            all[me].question = Some(format!("{problem}Which note does this take back? Answer with its number, or no. Until then it takes back nothing"));
            continue;
        };
        // An answer on the note itself is a person's last word about it.
        let (told, open): (Vec<usize>, Vec<usize>) = targets.iter().partition(|p| !answers.is_empty() && answers.contains_key(&all[**p].id));
        let (mine, said) = (all[me].id.clone(), format!("\u{201c}{}\u{201d}", cancels[&c].said));
        if open.is_empty() {
            all[me].summary = format!("This may take back {}, and that was answered", names(all, &told));
            continue;
        }
        all[me].flags.push("withdrawn");
        // What a later note already took back is done.
        let open: Vec<usize> = open.into_iter().filter(|p| all[*p].taken_by.is_none()).collect();
        if open.is_empty() {
            all[me].summary = "Another note already took back what this means".into();
            continue;
        }
        for p in &open {
            let p = &mut all[*p];
            undone.extend(p.cancel);
            p.summary = match (p.cancel.is_some(), p.summary.is_empty()) {
                (true, _) => format!("Taken back by note {mine}, {said}, so it takes back nothing"),
                (_, true) => format!("Taken back by note {mine}, {said}"),
                _ => format!("Taken back by note {mine}, {said}. It was: {}", p.summary),
            };
            (p.edit, p.question, p.suggested) = (None, None, None);
            p.flags.push("withdrawn");
            p.taken_by = Some(mine.clone());
        }
        if !told.is_empty() {
            all[me].assumed.push(format!("An answer brought back {}", names(all, &told)));
        }
        all[me].summary = format!("Takes back {}", names(all, &open));
        all[me].takes = open.iter().map(|p| all[*p].id.clone()).collect();
        if cancels[&c].idle {
            all[me].assumed.push("The other words of this note were not read as a request".into());
        }
    }
}
