//! What a note says in so many words: times, amounts, shots, quoted text and loudness.
use crate::{
    movie::{end, int, num, word, Clip, Clips, Movie},
    text::{squash, tokens, Kind, Token},
    time::{looks_like_time, Clock},
    Result,
};
use serde_json::Value;
use std::{cell::RefCell, collections::{HashMap, HashSet}, rc::Rc};

pub struct Shot {
    pub from: i64,
    pub to: i64,
    pub name: String,
    pub clip: String,
}

pub struct Spoken {
    pub text: String,
    pub from: i64,
    pub to: i64,
}

/// The movie as a reviewer sees and hears it.
pub struct Story<'a> {
    pub movie: &'a Movie,
    pub clock: Clock,
    pub shots: Vec<Shot>,
    /// Every distinctive word of a shot name, with the shots that carry it.
    names: Vec<(Vec<String>, Vec<usize>)>,
    by_word: HashMap<String, Vec<usize>>,
    pub words: Vec<Spoken>,
    index: HashMap<String, Vec<usize>>,
    /// The latest end of any word up to and including this one.
    ends: Vec<i64>,
    /// The pictures of each stretch that a color note named, and whether all of them lie inside it.
    pictures: RefCell<HashMap<(i64, i64), (Clips, bool)>>,
    /// The sounds of each stretch that a note named, by the roles that count.
    sounds: RefCell<HashMap<(i64, i64, Roles), Heard<'a>>>,
}

type Roles = &'static [&'static str];
/// Clips that can be heard, and their ids.
pub type Heard<'a> = (Rc<[&'a Clip]>, Clips);

fn stem(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |n| n.0)
}
fn same_file(a: &Value, path: &str) -> bool {
    let plain = |s: &str| s.replace('\\', "/").to_lowercase();
    let file = |s: &str| plain(s).rsplit('/').next().unwrap_or("").to_string();
    match a["path"].as_str() {
        Some(p) => plain(p) == plain(path),
        None => a["name"].as_str().is_some_and(|n| file(n) == file(path)),
    }
}

/// Movie frames that show a stretch of source time in one clip.
fn placed(m: &Movie, c: &crate::movie::Clip, from: f64, to: f64) -> Option<(i64, i64)> {
    let speed = c.get("speed").and_then(Value::as_f64).unwrap_or(1.);
    if speed <= 0. || c.get("reverse") == Some(&Value::Bool(true)) {
        return None;
    }
    let at = |t: f64| (t - num(c, "src")) * m.rate.fps() / speed;
    let (a, b) = ((at(from) + 1e-3).floor() as i64, (at(to) - 1e-3).ceil() as i64);
    let (a, b) = (a.max(0), b.min(int(c, "n")));
    (a < b).then(|| (a + int(c, "at"), b + int(c, "at")))
}

impl<'a> Story<'a> {
    pub fn new(movie: &'a Movie, clock: Clock, transcripts: &[Value], shot_lists: &[Value]) -> Result<(Story<'a>, Vec<String>)> {
        let mut hints = Vec::new();
        let mut s = Story { movie, clock, shots: shots(movie), names: vec![], by_word: HashMap::new(), words: vec![], index: HashMap::new(), ends: vec![], pictures: RefCell::default(), sounds: RefCell::default() };
        for list in shot_lists {
            s.split_shots(list, &mut hints)?;
        }
        s.name_shots();
        for t in transcripts {
            s.hear(t, &mut hints)?;
        }
        s.words.sort_by_key(|w| (w.from, w.to));
        s.words.dedup_by(|a, b| a.from == b.from && a.text == b.text);
        let mut last = 0;
        for (i, w) in s.words.iter().enumerate() {
            s.index.entry(w.text.clone()).or_default().push(i);
            last = last.max(w.to);
            s.ends.push(last);
        }
        Ok((s, hints))
    }

    /// Detected shots of one recording cut the clips that use it into smaller shots.
    fn split_shots(&mut self, list: &Value, hints: &mut Vec<String>) -> Result<()> {
        let items = list["shots"].as_array().or(list.as_array()).ok_or("A shot list needs a list of shots with start and end")?;
        let spans: Vec<(f64, f64, &str)> = items.iter().map(|s| {
            let t = |k: &str| s[k].as_f64().filter(|t| t.is_finite());
            Ok((t("start").ok_or("Each shot needs a start in seconds")?, t("end").ok_or("Each shot needs an end in seconds")?, s["name"].as_str().unwrap_or("")))
        }).collect::<Result<_>>()?;
        let source = list["source"].as_str();
        let mut found = false;
        let mut next = Vec::new();
        for shot in self.shots.drain(..) {
            let c = self.movie.clip(&shot.clip).unwrap();
            if source.is_some_and(|p| !same_file(self.movie.asset(word(c, "asset")), p)) {
                next.push(shot);
                continue;
            }
            found = true;
            // Shots of a source are in order, so a long recording cut into many clips stays quick.
            let first = spans.partition_point(|x| x.1 <= num(c, "src"));
            let mut parts: Vec<Shot> = spans[first..].iter().map_while(|x| Some((placed(self.movie, c, x.0, x.1)?, x.2)))
                .map(|(p, name)| Shot { from: p.0.max(shot.from), to: p.1.min(shot.to), name: if name.is_empty() { shot.name.clone() } else { name.into() }, clip: shot.clip.clone() })
                .filter(|p| p.from < p.to).collect();
            if parts.is_empty() {
                next.push(shot);
                continue;
            }
            parts[0].from = shot.from;
            for i in 1..parts.len() {
                parts[i - 1].to = parts[i].from;
            }
            parts.last_mut().unwrap().to = shot.to;
            parts.retain(|p| p.from < p.to);
            next.append(&mut parts);
        }
        if !found {
            hints.push("The shot list is for a recording that this movie does not use, so it was left out".into());
        }
        self.shots = next;
        Ok(())
    }

    fn name_shots(&mut self) {
        let mut all: Vec<(Vec<String>, Vec<usize>)> = Vec::new();
        let mut seen: HashMap<Vec<String>, usize> = HashMap::new();
        for (i, s) in self.shots.iter().enumerate() {
            let words: Vec<String> = s.name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
            if words.is_empty() || squash(&s.name).chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let k = *seen.entry(words.clone()).or_insert_with(|| { all.push((words, vec![])); all.len() - 1 });
            all[k].1.push(i);
        }
        for (k, n) in all.iter().enumerate() {
            for w in n.0.iter().collect::<HashSet<_>>() {
                self.by_word.entry(w.clone()).or_default().push(k);
            }
        }
        self.names = all;
    }

    fn hear(&mut self, t: &Value, hints: &mut Vec<String>) -> Result<()> {
        let list = t["words"].as_array().or(t.as_array()).ok_or("A transcript needs a list of words")?;
        let words: Vec<(String, f64, f64)> = list.iter().filter_map(|w| {
            let text = squash(w["text"].as_str()?);
            let (a, b) = (w["start"].as_f64()?, w["end"].as_f64()?);
            (!text.is_empty() && a.is_finite() && b >= a).then_some((text, a, b))
        }).collect();
        if words.len() * 2 < list.len() {
            return Err("Each transcript word needs text, start and end in seconds".into());
        }
        let m = self.movie;
        let Some(source) = t["source"].as_str().filter(|s| !s.is_empty()) else {
            // Without a recording, the words are already in movie time.
            let frame = |t: f64| (t * m.rate.fps() + 1e-3).floor() as i64;
            self.words.extend(words.into_iter().map(|(text, a, b)| Spoken { text, from: frame(a), to: frame(b).max(frame(a) + 1) }));
            return Ok(());
        };
        let mut found = false;
        for c in m.clips().filter(|c| m.audible(c) && same_file(m.asset(word(c, "asset")), source)) {
            found = true;
            let first = words.partition_point(|w| w.2 <= num(c, "src"));
            for w in &words[first..] {
                match placed(m, c, w.1, w.2) {
                    Some((from, to)) => self.words.push(Spoken { text: w.0.clone(), from, to }),
                    None if w.1 > num(c, "src") + int(c, "n") as f64 * 8. / m.rate.fps() => break,
                    None => {}
                }
            }
        }
        if !found {
            hints.push("The transcript is for a recording that this movie does not use, so it was left out".into());
        }
        Ok(())
    }

    /// The picture clips of a stretch, and whether it holds all of each. The list is made once.
    pub fn pictures(&self, from: i64, to: i64) -> (Clips, bool) {
        self.pictures.borrow_mut().entry((from, to)).or_insert_with(|| {
            let m = self.movie;
            let clips: Vec<_> = m.during(from, to).filter(|c| m.role(c) == "picture" && matches!(word(c, "kind"), "video" | "image")).collect();
            let whole = !clips.is_empty() && clips.iter().all(|c| from <= int(c, "at") && end(c) <= to);
            (clips.iter().map(|c| word(c, "id").to_string()).collect(), whole)
        }).clone()
    }

    /// The clips with one of these roles that can be heard in a stretch. The list is made once.
    pub fn sounds(&self, from: i64, to: i64, roles: Roles) -> Heard<'a> {
        self.sounds.borrow_mut().entry((from, to, roles)).or_insert_with(|| {
            let m = self.movie;
            let clips: Rc<[&Clip]> = m.during(from, to).filter(|c| m.audible(c) && roles.contains(&m.role(c))).collect();
            let ids = clips.iter().map(|c| word(c, "id").to_string()).collect();
            (clips, ids)
        }).clone()
    }

    pub fn shot_at(&self, frame: i64) -> Option<usize> {
        let i = self.shots.partition_point(|s| s.from <= frame).checked_sub(1)?;
        (frame < self.shots[i].to).then_some(i)
    }

    /// Every place where a line is spoken, as word positions. One word in five may differ.
    pub fn find_line(&self, line: &str) -> Vec<(usize, usize)> {
        let want: Vec<String> = line.split_whitespace().map(squash).filter(|w| !w.is_empty()).collect();
        if want.is_empty() || want.len() > 200 {
            return vec![];
        }
        let allowed = want.len() / 5;
        let mut found = Vec::new();
        for (k, w) in want.iter().enumerate().take(allowed + 1) {
            for i in self.index.get(w).into_iter().flatten() {
                let Some(start) = i.checked_sub(k).filter(|s| s + want.len() <= self.words.len()) else { continue };
                let wrong = want.iter().zip(&self.words[start..]).filter(|(a, b)| **a != b.text).count();
                if wrong <= allowed {
                    found.push((start, start + want.len(), wrong));
                }
            }
        }
        let best = found.iter().map(|f| f.2).min().unwrap_or(0);
        let mut list: Vec<(usize, usize)> = found.into_iter().filter(|f| f.2 == best).map(|f| (f.0, f.1)).collect();
        list.sort_unstable();
        list.dedup();
        list
    }
    pub fn words_span(&self, w: (usize, usize)) -> (i64, i64) {
        (self.words[w.0].from, self.words[w.0..w.1].iter().map(|w| w.to).max().unwrap())
    }
    /// The silence before word `i`: from the end of all earlier speech to its start.
    pub fn silence_before(&self, i: usize) -> (i64, i64) {
        let from = if i == 0 { 0 } else { self.ends[i - 1] };
        (from, self.words.get(i).map_or(self.movie.length, |w| w.from).max(from))
    }
    pub fn word_after(&self, frame: i64) -> usize {
        self.words.partition_point(|w| w.from <= frame)
    }
}

/// The shots of the main picture track, or the camera choices of a multi-camera edit.
fn shots(m: &Movie) -> Vec<Shot> {
    let mut tracks: HashMap<&str, Vec<&crate::movie::Clip>> = HashMap::new();
    for c in m.clips().filter(|c| m.role(c) == "picture" && matches!(word(c, "kind"), "video" | "image" | "solid") && c.get("hidden") != Some(&Value::Bool(true))) {
        tracks.entry(word(c, "track")).or_default().push(c);
    }
    let name = |c: &crate::movie::Clip| match word(c, "name") {
        "" => m.asset(word(c, "asset"))["name"].as_str().map_or(String::new(), |n| stem(n).replace('_', " ")),
        n => n.to_string(),
    };
    for list in tracks.values_mut() {
        list.sort_by_key(|c| int(c, "at"));
    }
    if let Some(cuts) = m.data["angles"]["cuts"].as_array() {
        let at = |i: usize| cuts.get(i).map_or(m.length, |c| c["at"].as_i64().unwrap_or(0));
        return (0..cuts.len()).filter_map(|i| {
            let list = tracks.get(cuts[i]["track"].as_str()?)?;
            let c = list[..list.partition_point(|c| int(c, "at") <= at(i))].last()?;
            (at(i) < at(i + 1)).then(|| Shot { from: at(i), to: at(i + 1), name: name(c), clip: word(c, "id").into() })
        }).collect();
    }
    let main = tracks.into_iter().max_by_key(|(id, t)| (t.iter().map(|c| int(c, "n")).sum::<i64>(), std::cmp::Reverse(*id)));
    main.map_or(vec![], |(_, t)| t.into_iter().map(|c| Shot { from: int(c, "at"), to: end(c), name: name(c), clip: word(c, "id").into() }).collect())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    pub from: i64,
    /// The same as `from` for a single point.
    pub to: i64,
    pub said: String,
    /// From words such as "about a minute in".
    pub rough: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Amount {
    pub frames: i64,
    pub said: String,
    /// "the first 10 frames of shot 4" names the start, "the last" the end.
    pub edge: Option<bool>,
    pub rough: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub moments: Vec<Moment>,
    pub amounts: Vec<Amount>,
    /// Times that are written but cannot exist, in plain words.
    pub trouble: Vec<String>,
    /// How an unclear time was read.
    pub readings: Vec<String>,
    /// A change in decibels, and whether its sign was written.
    pub db: Option<(f64, bool)>,
    /// "To -18 dB" names the level itself and not a change.
    pub reach: bool,
    /// The note names more than one loudness.
    pub many_db: bool,
    pub quotes: Vec<String>,
    pub shots: Vec<usize>,
    /// A shot was only named by one word, such as "the hands".
    pub loose: bool,
    /// A name that several shots carry.
    pub shared_name: Option<String>,
    pub this_shot: bool,
    pub whole: bool,
    /// The words of the note, with one mark for each time, amount and quote.
    pub rest: Vec<Token>,
    pub raw: String,
}

pub fn small_number(w: &str) -> Option<f64> {
    const ONES: [&str; 20] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
    ONES.iter().position(|o| *o == w).map(|n| n as f64)
}
fn tens(w: &str) -> Option<f64> {
    ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"].iter().position(|o| *o == w).map(|n| n as f64 * 10. + 20.)
}
pub fn ordinal(w: &str) -> Option<usize> {
    const NAMES: [&str; 12] = ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth", "eleventh", "twelfth"];
    let digits = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    NAMES.iter().position(|o| *o == w).map(|n| n + 1)
        .or_else(|| (matches!(&w[digits.len()..], "st" | "nd" | "rd" | "th")).then(|| digits.parse().ok()).flatten().filter(|n| *n > 0))
}

struct Reader<'a> {
    t: &'a [Token],
    clock: &'a Clock,
}

#[derive(Clone, Copy)]
struct Span {
    frames: i64,
    next: usize,
    rough: bool,
}

impl Reader<'_> {
    fn is(&self, i: usize, words: &str) -> bool {
        self.t.get(i).is_some_and(|t| words.split('|').any(|w| t.is(w)))
    }
    fn skip(&self, mut i: usize, words: &str) -> usize {
        while self.is(i, words) {
            i += 1;
        }
        i
    }

    /// "ten", "forty five", "2.5", "a", "another", "half a", "a couple of", with the position after it.
    fn number(&self, i: usize) -> Option<(f64, usize, bool)> {
        let t = self.t.get(i).filter(|t| t.kind != Kind::Quote)?;
        if t.kind == Kind::Number {
            return t.text.replace(',', ".").parse::<f64>().ok().map(|n| (n, i + 1, false));
        }
        let w = t.text.as_str();
        if let Some(n) = small_number(w) {
            return Some((n, i + 1, false));
        }
        if let Some(n) = tens(w) {
            let j = self.skip(i + 1, "-");
            let one = self.t.get(j).and_then(|t| small_number(&t.text)).filter(|o| (1. ..10.).contains(o));
            return Some(one.map_or((n, i + 1, false), |o| (n + o, j + 1, false)));
        }
        match w {
            "half" => Some((0.5, self.skip(i + 1, "a|an"), false)),
            "a" | "an" if self.is(i + 1, "half") => Some((0.5, i + 2, false)),
            "a" | "an" | "one" | "another" if self.is(i + 1, "couple") => Some((2., self.skip(i + 2, "of|more"), true)),
            "couple" => Some((2., self.skip(i + 1, "of|more"), true)),
            "a" if self.is(i + 1, "few") => Some((3., i + 2, true)),
            "few" => Some((3., i + 1, true)),
            "a" | "an" | "another" => Some((1., i + 1, false)),
            _ => None,
        }
    }

    /// Frames in one unit. Single letters only count right after digits.
    fn unit(&self, i: usize, after_digits: bool) -> Option<f64> {
        self.t.get(i).filter(|t| t.kind == Kind::Word).and_then(|t| self.unit_word(&t.text, after_digits))
    }
    fn unit_word(&self, w: &str, short: bool) -> Option<f64> {
        let fps = self.clock.rate.fps();
        match w {
            "frame" | "frames" => Some(1.),
            "second" | "seconds" | "sec" | "secs" => Some(fps),
            "minute" | "minutes" | "min" | "mins" => Some(60. * fps),
            "hour" | "hours" => Some(3600. * fps),
            "f" | "fr" if short => Some(1.),
            "s" if short => Some(fps),
            "m" if short => Some(60. * fps),
            "h" if short => Some(3600. * fps),
            _ => None,
        }
    }

    /// 1m20s, 90s and 10f, written as one word.
    fn joined(&self, w: &str) -> Option<f64> {
        let (mut rest, mut total) = (w, 0.);
        while !rest.is_empty() {
            let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
            let letters = rest[digits..].find(|c: char| c.is_ascii_digit()).map_or(rest.len(), |n| n + digits);
            total += rest[..digits].parse::<f64>().ok()? * self.unit_word(&rest[digits..letters], true)?;
            rest = &rest[letters..];
        }
        Some(total)
    }

    /// A length of time such as "ten seconds", "1 more second", "a minute and a half" or "2 min 5 sec".
    fn length(&self, i: usize) -> Option<Span> {
        if let Some(t) = self.t.get(i).filter(|t| t.kind == Kind::Word && t.text.starts_with(|c: char| c.is_ascii_digit())) {
            if let Some(f) = self.joined(&t.text) {
                return Some(Span { frames: f.round() as i64, next: i + 1, rough: false });
            }
        }
        let (n, j, mut rough) = self.number(i)?;
        let j = self.skip(j, "more|-|full|whole|extra");
        let unit = self.unit(j, self.t[i].kind == Kind::Number)?;
        let (mut total, mut next) = (n * unit, j + 1);
        if self.is(next, "and") && self.is(next + 1, "a") && self.is(next + 2, "half") {
            return Some(Span { frames: (total + unit / 2.).round() as i64, next: next + 3, rough });
        }
        let k = self.skip(next, "and");
        if let Some((n, j, r)) = self.number(k).filter(|x| !self.is(k, "a|an|another") || x.0 == 0.5) {
            if let Some(small) = self.unit(j, self.t[k].kind == Kind::Number).filter(|u| *u < unit) {
                total += n * small;
                next = j + 1;
                rough |= r;
            }
        }
        if unit > 1. && n.fract() == 0. && n >= 1. && self.is(i.wrapping_sub(1), "about|around|roughly|maybe|like") {
            rough = true;
        }
        Some(Span { frames: total.round() as i64, next, rough })
    }
}

impl Facts {
    pub fn read(text: &str, story: &Story) -> Facts {
        let t = tokens(text);
        let mut f = Facts { raw: text.to_string(), ..Default::default() };
        f.quotes = t.iter().filter(|t| t.kind == Kind::Quote).map(|t| t.text.clone()).collect();
        let mut used: Vec<Option<&str>> = vec![None; t.len()];
        f.times(&t, text, &story.clock, &mut used);
        f.loudness(&t, &mut used);
        for (i, t) in t.iter().enumerate() {
            match used[i] {
                Some("") => f.rest.last_mut().unwrap().at.1 = t.at.1,
                Some(mark) => f.rest.push(Token { kind: Kind::Mark, text: mark.into(), at: t.at }),
                None => f.rest.push(t.clone()),
            }
        }
        f.find_shots(story);
        let whole = "whole video|whole movie|whole thing|entire video|entire movie|entire thing|throughout|everywhere|all the way through|across the board|the whole time";
        f.whole = crate::text::has(&f.rest, whole);
        f
    }

    fn times(&mut self, t: &[Token], text: &str, clock: &Clock, used: &mut [Option<&'static str>]) {
        let r = Reader { t, clock };
        let said = |a: usize, b: usize| text[t[a].at.0..t[b - 1].at.1].to_string();
        let mut i = 0;
        while i < t.len() {
            if used[i].is_some() || t[i].kind == Kind::Quote {
                i += 1;
                continue;
            }
            let Some((what, next)) = self.one_time(&r, i, clock) else {
                i += 1;
                continue;
            };
            let next = next.min(t.len()).max(i + 1);
            let mark = match what {
                What::Moment(from, to, rough) => {
                    self.moments.push(Moment { from, to, said: said(i, next), rough });
                    "@t"
                }
                What::Amount(frames, edge, rough) => {
                    self.amounts.push(Amount { frames, said: said(i, next), edge, rough });
                    "@d"
                }
                What::Bad(why) => {
                    self.trouble.push(why);
                    "@t"
                }
            };
            used[i] = Some(mark);
            used[i + 1..next].fill(Some(""));
            i = next;
        }
    }

    /// A written point such as 1:05 or "frame 750".
    fn point(&mut self, r: &Reader, i: usize) -> Option<std::result::Result<(i64, usize), (String, usize)>> {
        let t = r.t.get(i)?;
        if r.is(i, "frame|frames") {
            let n = r.t.get(i + 1).filter(|n| n.kind == Kind::Number && r.unit(i + 2, true).is_none())?;
            return n.text.parse().ok().map(|n| Ok((n, i + 2)));
        }
        if t.kind != Kind::Number || !looks_like_time(&t.text) || r.is(i + 1, "am|pm") {
            return None;
        }
        // 9:16 is a tall picture unless it is used like a time.
        let film = matches!(t.text.as_str(), "2:39" | "2:35" | "1:85") && crate::text::has(r.t, "aspect|ratio|crop|cropped|letterbox|bars|widescreen|anamorphic|scope|make it|format");
        if (film || matches!(t.text.as_str(), "9:16" | "16:10")) && i > 0 && !r.is(i - 1, "at|@|from|to|-|around|until|by|near|and|after|before|[|(") {
            return None;
        }
        match r.clock.read(&t.text) {
            Ok(None) => None,
            Err(why) => Some(Err((why, i + 1))),
            Ok(Some(read)) => {
                self.readings.extend(read.note);
                Some(Ok((read.frame, i + 1)))
            }
        }
    }

    fn one_time(&mut self, r: &Reader, i: usize, clock: &Clock) -> Option<(What, usize)> {
        let last = clock.length;
        let everything = |i: usize| (1..=3).any(|k| i >= k && r.is(i - k, "everything|all|anything|rest|stuff"));
        // "at the end", but not "the end of shot 3" or "the end card".
        if r.is(i, "at|to|until|till|by") && r.is(i + 1, "the") {
            let j = r.skip(i + 2, "very");
            let point = r.is(j, "start|beginning|top").then_some(0).or(r.is(j, "end").then_some(last));
            if let Some(p) = point.filter(|_| r.is(i, "at") && !r.is(j + 1, "of|card|credits|title|screen|by|.")) {
                return Some((What::Moment(p, p, false), j + 1));
            }
            if let Some(p) = point.filter(|_| r.is(i, "at") && r.is(j + 1, ".") && r.is(j, "end")) {
                return Some((What::Moment(p, p, false), j + 1));
            }
        }
        if r.is(i, "halfway|midway") || r.is(i, "half") && r.is(i + 1, "way") {
            let j = r.skip(i + 1, "way|through|in|into");
            return Some((What::Moment(last / 2, last / 2, true), j));
        }
        let parts = [("one third|a third", 1. / 3.), ("two thirds|2 thirds", 2. / 3.), ("a quarter|one quarter", 0.25), ("three quarters|3 quarters", 0.75)];
        for (names, share) in parts {
            for name in names.split('|') {
                let (a, b) = name.split_once(' ').unwrap();
                let j = r.skip(i + 1, "-");
                if r.is(i, a) && r.is(j, b) && r.is(j + 1, "of") && r.is(j + 3, "way") {
                    let p = (last as f64 * share).round() as i64;
                    return Some((What::Moment(p, p, true), r.skip(j + 4, "through|in|into")));
                }
            }
        }
        // "the first 5 seconds", "last minute", "the first 10 frames of shot 4"
        if r.is(i, "first|opening|initial|last|final|closing") {
            let head = r.is(i, "first|opening|initial");
            let one = r.unit(i + 1, false).filter(|_| !r.is(i + 1, "second|frame")).map(|u| Span { frames: u.round() as i64, next: i + 2, rough: false });
            if let Some(d) = r.length(i + 1).or(one) {
                let shot = r.is(d.next, "of|from|off|on|in") && (d.next + 1..d.next + 5).any(|k| r.is(k, "shot|clip|this|that|it"));
                let what = if shot { What::Amount(d.frames, Some(head), d.rough) } else if head { What::Moment(0, d.frames, d.rough) } else { What::Moment((last - d.frames).max(0), last, d.rough) };
                return Some((what, d.next));
            }
        }
        if let Some(p) = self.point(r, i) {
            let (a, j) = match p {
                Err((why, j)) => return Some((What::Bad(why), j)),
                Ok(p) => p,
            };
            let moving = (1..=3).any(|k| i >= k && r.is(i - k, "move|shift|bring|put|slide|push|relocate"));
            let between = i > 0 && r.is(i - 1, "between");
            let link = r.is(j, "-|through|thru|until|till|til|->") || r.is(j, "to") && !moving || between && r.is(j, "and");
            if link {
                let k = r.skip(j + 1, "to|the|about|around|very");
                if r.is(k, "end|finish") && !r.is(k + 1, "of") {
                    return Some((What::Moment(a, last, false), k + 1));
                }
                if let Some(p) = self.point(r, k) {
                    return Some(match p {
                        Err((why, j)) => (What::Bad(why), j),
                        Ok((b, j)) if b < a => (What::Bad(format!("The end, {}, comes before the start, {}", clock.rate.clock(b), clock.rate.clock(a))), j),
                        Ok((b, j)) => (What::Moment(a, b, false), j),
                    });
                }
                // 1:10-15 means 1:10 to 1:15.
                let t = &r.t[i].text;
                if let Some((m, s)) = t.split_once(':').filter(|x| x.1.len() == 2 && r.is(j, "-")) {
                    if let Some(e) = r.t.get(j + 1).filter(|e| e.kind == Kind::Number && e.text.len() == 2 && *e.text > *s && r.unit(j + 2, true).is_none()) {
                        if let Ok(Some(b)) = clock.read(&format!("{m}:{}", e.text)) {
                            self.readings.push(format!("Read {t}-{} as {t} to {m}:{}", e.text, e.text));
                            return Some((What::Moment(a, b.frame, false), j + 2));
                        }
                    }
                }
                if let Some(d) = r.length(k).filter(|d| clock.frame_ok(a, d.frames)) {
                    return Some((What::Moment(a, d.frames, d.rough), d.next));
                }
            }
            if let Some(w) = open_ended(r, i, j, a, last, &everything) {
                return Some(w);
            }
            return Some((What::Moment(a, a, false), j));
        }
        let d = r.length(i)?;
        let j = d.next;
        // Which way a length points is in the words around it.
        let before = |words: &str| i > 0 && (r.is(i - 1, words) || r.is(i - 1, "about|around|the|roughly") && i > 1 && r.is(i - 2, words));
        if (r.is(j, "from|before") || r.is(j, "to") && r.is(j + 1, "go")) && r.is(j + 1, "the") && r.is(r.skip(j + 2, "very"), "end") && !r.is(r.skip(j + 2, "very") + 1, "of") {
            let p = (last - d.frames).max(0);
            return Some((What::Moment(p, p, d.rough), r.skip(j + 2, "very") + 1));
        }
        if r.is(j, "from|after") && r.is(j + 1, "the") && r.is(j + 2, "start|beginning") && !r.is(j + 3, "of") {
            return Some((What::Moment(d.frames, d.frames, d.rough), j + 3));
        }
        let trims = (1..=2).any(|k| i >= k && r.is(i - k, "trim|cut|take|shave|chop|by|for|lose|add|only|hold|another"));
        let mark = r.is(j, "mark") || r.is(j, "in|into") && !trims;
        let alone = i == 0 && (r.is(j, ":|-|,") || r.t[i].kind == Kind::Word && r.t[i].text.starts_with(|c: char| c.is_ascii_digit()));
        if mark || alone || before("at|@|near|after") && !r.is(j, "later|earlier|longer|shorter|sooner|off") {
            let j = if r.is(j, "mark") { j + 1 } else { r.skip(j, "in|into") };
            let a = d.frames;
            if r.is(j, "to|-|until|till|through") || i > 0 && before("between") && r.is(j, "and") {
                let k = r.skip(j + 1, "the|about");
                if let Some(Ok((b, j))) = self.point(r, k) {
                    return Some(if b < a { (What::Bad("The end of that stretch comes before its start".into()), j) } else { (What::Moment(a, b, d.rough), j) });
                }
                if let Some(e) = r.length(k).filter(|e| e.frames > a) {
                    return Some((What::Moment(a, e.frames, d.rough || e.rough), r.skip(e.next, "mark")));
                }
            }
            return Some(open_ended(r, i, j, a, last, &everything).unwrap_or((What::Moment(a, a, d.rough || r.is(i.wrapping_sub(1), "about|around")), j)));
        }
        Some((What::Amount(d.frames, None, d.rough), j))
    }

    fn loudness(&mut self, t: &[Token], used: &mut [Option<&'static str>]) {
        for i in 0..t.len() {
            if used[i].is_some() {
                continue;
            }
            let joined = t[i].text.strip_suffix("db").and_then(|n| n.parse::<f64>().ok()).filter(|_| t[i].kind == Kind::Word);
            let unit = t.get(i + 1).is_some_and(|u| ["db", "dbs", "decibels", "decibel"].iter().any(|w| u.is(w)));
            let written = if t[i].kind == Kind::Number { t[i].text.replace(',', ".").parse().ok() } else { small_number(&t[i].text) };
            let Some(n) = joined.or(written.filter(|_| unit)) else { continue };
            let sign = i.checked_sub(1).map(|p| t[p].text.as_str()).filter(|s| matches!(*s, "-" | "+" | "minus" | "plus"));
            self.db = Some(match sign {
                Some("-" | "minus") => (-n, true),
                Some(_) => (n, true),
                None => (n, false),
            });
            let first = i - sign.is_some() as usize;
            let near = |k: usize, words: &str| first.checked_sub(k).is_some_and(|j| words.split('|').any(|w| t[j].is(w)));
            let link = "to|at|be|is|reach|hit|of";
            self.reach = near(1, link) || near(1, "about|around|roughly|approx|exactly|just|only") && near(2, link) || near(1, "around");
            self.many_db = t[i + 1 + joined.is_none() as usize..].iter().any(|t| matches!(t.text.as_str(), "db" | "dbs" | "decibels") || t.text.strip_suffix("db").is_some_and(|n| n.parse::<f64>().is_ok()));
            if sign.is_some() {
                used[i - 1] = Some("@db");
            }
            used[i] = Some(if sign.is_some() { "" } else { "@db" });
            if joined.is_none() {
                used[i + 1] = Some("");
            }
            return;
        }
    }

    fn find_shots(&mut self, story: &Story) {
        let t = &self.rest;
        let is = |i: usize, words: &str| t.get(i).is_some_and(|t| words.split('|').any(|w| t.is(w)));
        let count = story.shots.len();
        // Shots with the place where the note names them, because "4 after 6" is not "6 after 4".
        let mut found: Vec<(usize, usize)> = Vec::new();
        let mut add = |n: usize, at: usize| if n < count && !found.iter().any(|f| f.1 == n) { found.push((at, n)) };
        for i in 0..t.len() {
            if is(i, "shot|clip|shots|clips") {
                let mut j = i + 1;
                let number = |j: usize| t.get(j).filter(|t| t.kind != Kind::Quote).and_then(|t| t.text.parse::<usize>().ok().or(small_number(&t.text).map(|n| n as usize))).filter(|n| *n > 0);
                while let Some(n) = number(j) {
                    if n > count {
                        self.trouble.push(format!("There is no shot {n}. This movie has {count} shots"));
                    }
                    add(n - 1, j);
                    j += 1;
                    // "Shots 7 to 9" names shot 8 too.
                    if let Some(last) = number(j + 1).filter(|_| is(i, "shots|clips") && is(j, "to|-|through|thru|until")) {
                        (n..(last - 1).min(count)).for_each(|k| add(k, j));
                    }
                    let more = is(j, "and|,|&|-|or") || is(i, "shots|clips") && is(j, "to|through|thru|until");
                    if !(more && t.get(j + 1).is_some_and(|t| t.text.parse::<usize>().is_ok())) {
                        break;
                    }
                    j += 1;
                }
                let back = i.checked_sub(1);
                if let Some(b) = back {
                    if is(b, "last|final") && i >= 3 && is(i - 2, "to") && is(i - 3, "second|next") || is(b, "penultimate") {
                        add(count.wrapping_sub(2), b);
                    } else if is(b, "last|final") {
                        add(count.wrapping_sub(1), b);
                    } else if let Some(n) = ordinal(&t[b].text) {
                        add(n - 1, b);
                    } else if is(b, "this|that") {
                        self.this_shot = true;
                    }
                }
            }
            if is(i, "intro|opening") && !is(i + 1, "shot|clip|title|card|credits|line") {
                add(0, i);
            }
            if is(i, "outro") {
                add(count.wrapping_sub(1), i);
            }
        }
        // Shots by name: the whole name, or one word that only this name has.
        const COMMON: &[&str] = &["shot", "clip", "take", "scene", "wide", "close", "medium", "angle", "camera", "video", "final", "interview", "music", "title", "audio", "with", "from", "part", "main", "raw"];
        let (mut shared, mut partial) = (None, Vec::new());
        if t.iter().any(|t| t.kind == Kind::Word) {
            let words: Vec<(usize, &str)> = t.iter().enumerate().filter(|(_, t)| matches!(t.kind, Kind::Word | Kind::Number)).map(|(i, t)| (i, t.text.as_str())).collect();
            let named = |name: &[String]| -> bool {
                let whole = squash(&name.concat()).len() >= 4 && words.windows(name.len()).any(|w| w.iter().zip(name).all(|(a, b)| a.1 == b));
                whole && !(name.len() == 1 && COMMON.contains(&name[0].as_str()))
            };
            let first = words.iter().filter_map(|w| story.by_word.get(w.1)).flatten().filter(|k| named(&story.names[**k].0));
            let mut hit: Vec<usize> = first.copied().collect();
            if hit.is_empty() {
                hit = words.iter().filter(|(i, w)| w.len() >= 4 && !COMMON.contains(w) && (*i > 0 && is(i - 1, "the|this|that") || is(i + 1, "shot|clip|footage|scene")))
                    .filter_map(|(_, w)| story.by_word.get(*w).filter(|k| k.len() == 1).map(|k| k[0])).collect();
            }
            hit.sort_unstable();
            hit.dedup();
            if !hit.iter().any(|k| named(&story.names[*k].0)) && !words.iter().any(|w| ["shot", "clip", "footage", "scene"].contains(&w.1)) {
                partial = hit.iter().flat_map(|k| story.names[*k].1.clone()).collect();
            }
            for h in hit.iter().map(|k| &story.names[*k]) {
                let place = words.iter().find(|w| h.0.iter().any(|n| n == w.1)).map_or(0, |w| w.0);
                if let [one] = h.1[..] {
                    add(one, place);
                } else if let Some(at) = self.moments.first().and_then(|m| h.1.iter().find(|i| story.shots[**i].from <= m.from && m.from < story.shots[**i].to)) {
                    add(*at, place);
                } else {
                    let list: Vec<String> = h.1.iter().take(5).map(|i| (i + 1).to_string()).collect();
                    shared = Some(format!("shots {}", list.join(", ")));
                }
            }
        }
        self.shared_name = shared.filter(|_| found.is_empty());
        self.this_shot |= crate::text::has(t, "this one|this scene|this bit of");
        self.loose = found.iter().any(|f| partial.contains(&f.1));
        found.sort_unstable();
        self.shots = found.into_iter().map(|f| f.1).collect();
    }

    /// What an answer says replaces what the note left open.
    pub fn answer(mut self, a: Facts) -> Facts {
        let empty = |f: &Facts| f.moments.is_empty();
        // An exact stretch leaves no length open, such as "cut 1 second from this".
        let answered = a.moments.iter().any(|m| m.to > m.from);
        if !empty(&a) {
            self.moments = a.moments;
            self.trouble.clear();
        }
        if !a.amounts.is_empty() || answered {
            self.amounts = a.amounts;
        }
        if !a.shots.is_empty() {
            self.shots = a.shots;
            self.shared_name = None;
            self.trouble.clear();
        }
        self.trouble.extend(a.trouble);
        self.readings.extend(a.readings);
        if a.db.is_some() {
            (self.db, self.reach, self.many_db) = (a.db, a.reach, a.many_db);
        }
        self.quotes.extend(a.quotes);
        self.this_shot |= a.this_shot;
        self.whole |= a.whole;
        self.rest.push(Token { kind: Kind::Mark, text: ".".into(), at: (self.raw.len(), self.raw.len()) });
        self.rest.extend(a.rest);
        self.raw = format!("{}\n{}", self.raw, a.raw);
        self
    }
}

enum What {
    Moment(i64, i64, bool),
    Amount(i64, Option<bool>, bool),
    Bad(String),
}

/// "everything after 4:50", "from 4:40 onwards", "everything before 0:03".
fn open_ended(r: &Reader, i: usize, j: usize, a: i64, last: i64, everything: &dyn Fn(usize) -> bool) -> Option<(What, usize)> {
    let onwards = r.is(j, "onwards|onward|forward|forwards") || r.is(j, "on") && i > 0 && r.is(i - 1, "from");
    if onwards && a <= last {
        return Some((What::Moment(a, last, false), j + 1));
    }
    if i == 0 || !everything(i) || a > last {
        return None;
    }
    if r.is(i - 1, "after|past|from") {
        return Some((What::Moment(a, last, false), j));
    }
    (r.is(i - 1, "before|until|till") || r.is(i - 1, "to") && i > 1 && r.is(i - 2, "up")).then_some((What::Moment(0, a, false), j))
}

impl Clock {
    fn frame_ok(&self, a: i64, b: i64) -> bool {
        a < b && b <= self.length
    }
}
