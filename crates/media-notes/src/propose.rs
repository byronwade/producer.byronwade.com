//! From notes to proposals. A proposal has an exact edit, or one short question, or nothing to change.
use crate::{
    alone::{named, Beside},
    cancel::{self, Cancel},
    conflicts::{self, Stand},
    doubt,
    facts::{Amount, Facts, Heard, Moment, Story},
    follow::{Follow, Now},
    movie::{color_range, end, steady, fingerprint, int, num, word, Clip, Edit, Movie},
    number,
    read::{self, Note},
    rules::{self, Class},
    text::{find, has, shown, squash, Kind, Token},
    time::{Clock, Rate},
    Result, METHOD,
};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

/// Steps that are only ever suggested in a question, never made without an answer.
pub struct Steps {
    pub level: f64,
    pub color: f64,
    pub title: f64,
    pub breath: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Proposal {
    pub id: String,
    pub note: usize,
    pub class: Option<Class>,
    pub from: i64,
    pub to: i64,
    /// What placed it: time, shot, line, words, or nothing.
    pub by: &'static str,
    pub summary: String,
    pub edit: Option<Edit>,
    pub question: Option<String>,
    pub suggested: Option<Edit>,
    pub assumed: Vec<String>,
    pub warnings: Vec<String>,
    pub flags: Vec<&'static str>,
    /// The moment as the note gives it, in the movie it was written for.
    pub written: Option<Moment>,
    /// The note, counted from zero, when this is an order to take back another note.
    pub cancel: Option<usize>,
    /// The cancelling note that took this back.
    pub taken_by: Option<String>,
    /// The proposals that this took back.
    pub takes: Vec<String>,
}

/// The result of one rule.
enum Draft {
    Make(Edit, String),
    Ask(String, Option<Edit>),
}
use Draft::*;

fn ask(q: impl Into<String>) -> Draft {
    Ask(q.into(), None)
}

struct Work<'a, 'b> {
    story: &'b Story<'a>,
    steps: &'b Steps,
    f: Facts,
    class: Class,
    p: Proposal,
    /// The words of an answer to an earlier question.
    told: Vec<Token>,
}

const UP: &str = "up|raise|louder|boost|increase|bring back|bring it back|too quiet|too low|very quiet|is quiet|bit quiet|cant hear|cannot hear|hard to hear|inaudible|more music|more volume|higher";
const DOWN: &str = "down|lower|reduce|less|quieter|duck|dip|drop|softer|too loud|very loud|so loud|is loud|decrease|drowning|drowns|overpowering|bit loud|under";
/// Words that can only be about a change. "Under the voice" and "too loud" say nothing about what a number means.
const RAISES: &str = "raise|raised|louder|boost|increase|bump ~ up|turn ~ up|bring ~ up|push ~ up|up @db|up by|higher";
const LOWERS: &str = "lower|lowered|reduce|reduced|quieter|duck|dip|drop|softer|decrease|attenuate|less|turn ~ down|bring ~ down|pull ~ down|take ~ down|knock ~ down|knock ~ off|down @db|down by|down about @db|down another @db";
const DEFECT: &str = "hiss|hum|buzz|pops|pop|popping|click|clicks|clipping|clips|distorted|distortion|muffled|echo|echoey|crackle|noise|jumps|fade|cuts out|peaking|wind";

impl<'a> Work<'a, '_> {
    fn t(&self, frame: i64) -> String {
        self.story.clock.rate.clock(frame)
    }
    fn span(&self, a: i64, b: i64) -> String {
        format!("{} to {}", self.t(a), self.t(b))
    }
    fn long(&self, frames: i64) -> String {
        let r = self.story.clock.rate;
        if frames < 2 * r.nominal() && r.seconds(frames).fract().abs() > 1e-6 { format!("{frames} frames") } else { format!("{} s", (r.seconds(frames) * 100.).round() / 100.) }
    }
    fn has(&self, words: &'static str) -> bool {
        has(&self.f.rest, words)
    }
    fn place(&mut self, from: i64, to: i64, by: &'static str) {
        (self.p.from, self.p.to, self.p.by) = (from, to, by);
    }
    fn stretch(&self) -> Option<&Moment> {
        self.f.moments.iter().find(|m| m.to > m.from)
    }
    fn point(&self) -> Option<i64> {
        self.f.moments.first().map(|m| m.from)
    }
    fn shot_name(&self, i: usize) -> String {
        let name = shown(&self.story.shots[i].name);
        if name.is_empty() { format!("shot {}", i + 1) } else { format!("shot {} ({name})", i + 1) }
    }

    /// The one shot this note is about: named, or "this shot" at a time.
    fn shot(&self) -> Option<usize> {
        match self.f.shots[..] {
            [one] => Some(one),
            [] if self.f.this_shot => self.story.shot_at(self.point()?),
            _ => None,
        }
    }
    fn whole_clip(&self, i: usize, start: bool) -> bool {
        let s = &self.story.shots[i];
        self.story.movie.clip(&s.clip).is_some_and(|c| if start { int(c, "at") == s.from } else { end(c) == s.to })
    }

    fn run(&mut self) -> Draft {
        // Where the note points, before anything is decided about it.
        if let Some(m) = self.stretch().or(self.f.moments.first()).cloned() {
            self.place(m.from, m.to, "time");
            if m.rough {
                self.p.assumed.push(format!("\u{201c}{}\u{201d} is read as {}", shown(&m.said), self.t(m.from)));
            }
        }
        if let Some(i) = self.shot().or(if self.f.moments.is_empty() { self.f.shots.first().copied() } else { None }) {
            let s = &self.story.shots[i];
            // A stretch of time is more exact than the shot around it.
            if self.stretch().is_none() {
                self.place(s.from, s.to, "shot");
            }
        }
        if !self.class.acts() && self.class != Class::Unclear {
            return ask("");
        }
        if let Some(why) = self.f.trouble.first() {
            self.p.flags.push("unreadable-time");
            return ask(format!("{why}. What moment did you mean?"));
        }
        let length = self.story.movie.length;
        if self.p.by == "time" && (self.p.from > length || self.p.to > length || self.p.from == length && self.p.to == length && !self.f.moments[0].said.contains("end")) {
            let whole = self.p.from >= length;
            self.p.flags.push(if whole { "outside" } else { "partly-outside" });
            return ask(format!("{} is past the end of the movie, which is {} long. What moment did you mean?", self.t(if whole { self.p.from } else { self.p.to }), self.t(length)));
        }
        if let Some((a, b)) = rules::two_orders(&self.f.rest) {
            return ask(format!("This note seems to ask for two things: to {a} and to {b}. Which one first?"));
        }
        if let Some(which) = self.f.shared_name.clone().filter(|_| !matches!(self.class, Class::Replace | Class::Caption | Class::Title)) {
            return ask(format!("That name fits {which}. Which one do you mean?"));
        }
        match self.class {
            Class::Cut => self.cut(),
            Class::Trim => self.trim(),
            Class::Move => self.reorder(),
            Class::Level => self.level(),
            Class::Color => self.color(),
            Class::Caption | Class::Title => self.words(),
            Class::Replace => self.replace(),
            _ => ask(match self.point() {
                Some(p) => format!("What would you like changed at {}?", self.t(p)),
                None => "What would you like changed, and where?".into(),
            }),
        }
    }

    /// Keep an edit only when the words around it do not turn it into something else.
    fn sure(&self, draft: Draft, part: &[Token], whole: &[Token]) -> Draft {
        let Make(edit, summary) = draft else { return draft };
        if let Some(w) = doubt::against(part, whole, &edit) {
            // The opposite may be wanted, so nothing is suggested.
            return ask(format!("This note also says \u{201c}{}\u{201d}, so I am not sure what should change. What should be done, and from when to when?", shown(w)));
        }
        if matches!(self.class, Class::Trim | Class::Move | Class::Title | Class::Caption) && !self.f.amounts.is_empty() && doubt::reaches_length(part) {
            return ask("That names a length to reach. How much should be added or taken off?");
        }
        let story = self.story;
        // A shot can be meant by its name, but not when its number or a stretch of time says what to take.
        let by_name = self.stretch().is_none() || has(part, "shot|clip");
        let mut named: Vec<String> = self.f.shots.iter().filter(|_| !matches!(edit, Edit::Remove { .. }) || by_name && !part.iter().any(|t| t.kind == Kind::Number))
            .flat_map(|i| story.shots[*i].name.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase)).collect();
        if let Edit::Replace { asset, .. } = &edit {
            let name = story.movie.asset(asset)["name"].as_str().unwrap_or("").to_lowercase();
            named.extend(name.split(|c: char| !c.is_alphanumeric()).map(str::to_string));
            named.push(name.rsplit_once('.').map_or(name.clone(), |n| n.0.to_string()));
            named.push(name);
        }
        match doubt::unknown(part, &edit, self.class == Class::Trim, self.p.by == "line", &named) {
            Some(w) => Ask(format!("I don\u{2019}t know what \u{201c}{}\u{201d} means here. {summary}?", shown(w)), Some(edit)),
            None => Make(edit, summary),
        }
    }

    // ---- lines and pauses ----

    /// The spoken line a note quotes, or the text after "she says". Err holds the question to ask.
    fn line(&self) -> Option<std::result::Result<(usize, usize), String>> {
        let mut said: Vec<String> = self.f.quotes.clone();
        if said.is_empty() {
            let (_, j) = find(&self.f.rest, "says|say|said|saying|the line|the words")?;
            let from = self.f.rest.get(j)?.at.0;
            let stop = self.f.rest[j..].iter().find(|t| t.kind == Kind::Mark).map_or(self.f.raw.len(), |t| t.at.0);
            said.push(self.f.raw.get(from..stop)?.to_string());
        }
        let line = said.into_iter().find(|q| !squash(q).is_empty())?;
        let name = shown(&line);
        if self.story.words.is_empty() {
            return Some(Err(format!("I have no transcript to find \u{201c}{name}\u{201d}. At what time is it?")));
        }
        let all = self.story.find_line(&line);
        let near = |p: i64| {
            let s = self.story.clock.rate.frame(3.);
            all.iter().filter(|w| { let x = self.story.words_span(**w); x.0 - s <= p && p <= x.1 + s }).copied().collect::<Vec<_>>()
        };
        Some(match (&all[..], self.point().map(near).as_deref()) {
            ([], _) => Err(format!("I can\u{2019}t find \u{201c}{name}\u{201d} in what is said. At what time is it?")),
            (_, Some([one])) => Ok(*one),
            ([one], None) => Ok(*one),
            ([one], Some([])) => Err(format!("\u{201c}{name}\u{201d} is said at {}, not at {}. Which moment do you mean?", self.t(self.story.words_span(*one).0), self.t(self.point().unwrap()))),
            (many, _) => {
                let list: Vec<String> = many.iter().take(4).map(|w| self.t(self.story.words_span(*w).0)).collect();
                Err(format!("\u{201c}{name}\u{201d} is said {} times: at {}. Which one?", many.len(), list.join(", ")))
            }
        })
    }

    fn remove(&mut self, from: i64, to: i64, what: String) -> Draft {
        for at in [from, to] {
            // A cut in the middle of a word is heard at once.
            let i = self.story.words.partition_point(|w| w.to <= at + 1);
            if let Some(w) = self.story.words.get(i).filter(|w| w.from + 1 < at && at < w.to - 1) {
                self.p.warnings.push(format!("The cut at {} falls inside the word \u{201c}{}\u{201d}", self.t(at), w.text));
            }
        }
        Make(Edit::Remove { from, to }, format!("Remove {what}, {}, and close the gap ({} shorter)", self.span(from, to), self.long(to - from)))
    }

    fn cut(&mut self) -> Draft {
        let story = self.story;
        let near = story.clock.rate.frame(1.5);
        if self.has("every clip|every shot|all clips|all shots|the whole video|the whole movie|all of it|entire video") {
            return ask("That would remove the whole movie. Which part should go?");
        }
        if self.has("um|uh|er|erm|uhm") && !self.has("says|the line") {
            let Some(p) = self.point() else { return ask("Which one should come out? Give its time") };
            if self.stretch().is_none() {
                let first = story.words.partition_point(|w| w.to < p - near);
                let all: Vec<usize> = (first..story.words.len()).take_while(|i| story.words[*i].from <= p + near)
                    .filter(|i| matches!(story.words[*i].text.as_str(), "um" | "uh" | "er" | "erm" | "uhm" | "umm")).collect();
                let [i] = all[..] else {
                    return ask(if all.is_empty() { format!("I can\u{2019}t find that sound near {} in the transcript. What are its start and end?", self.t(p)) } else { format!("There are {} near {}. Which one? Give its start and end", all.len(), self.t(p)) });
                };
                let (a, b) = story.words_span((i, i + 1));
                self.place(a, b, "line");
                return self.remove(a, b, format!("\u{201c}{}\u{201d}", story.words[i].text));
            }
        }
        if self.has("pause|gap|silence|dead air|breath") && self.stretch().is_none() {
            let gap = if !self.f.quotes.is_empty() {
                match self.line() {
                    Some(Ok(w)) => Some(story.silence_before(if self.has("before") { w.0 } else { w.1 })),
                    Some(Err(q)) => return ask(q),
                    None => None,
                }
            } else {
                self.point().and_then(|p| {
                    let i = story.word_after(p);
                    let room = [i.checked_sub(1), Some(i), Some(i + 1)].into_iter().flatten().filter(|i| *i <= story.words.len()).map(|i| story.silence_before(i));
                    room.filter(|g| g.0 - near <= p && p <= g.1 + near && !story.words.is_empty()).max_by_key(|g| g.1 - g.0)
                })
            };
            let keep = story.clock.rate.frame(self.steps.breath);
            return match gap {
                Some((a, b)) if b - a > story.clock.rate.frame(5.) => Ask(format!("Nothing is said from {}. Remove all of that?", self.span(a, b)), Some(Edit::Remove { from: a + keep, to: b - keep })),
                Some((a, b)) if b - a > 2 * keep + 2 => {
                    self.place(a, b, "line");
                    if keep > 0 {
                        self.p.assumed.push(format!("{} s of quiet stays on each side", self.steps.breath));
                    }
                    self.remove(a + keep, b - keep, "the pause".into())
                }
                Some((a, _)) => ask(format!("The pause at {} is already very short. What should come out?", self.t(a))),
                None => ask("I can\u{2019}t find that pause. What are its start and end?"),
            };
        }
        if let Some(m) = self.stretch().cloned() {
            if self.p.flags.contains(&"on-screen") {
                return Ask(format!("Remove {}, the time this note was on screen?", self.span(m.from, m.to)), Some(Edit::Remove { from: m.from, to: m.to }));
            }
            if let Some(d) = self.f.amounts.first() {
                return ask(format!("Which {} of {} should come out? Give a start and an end", self.long(d.frames), self.span(m.from, m.to)));
            }
            return self.remove(m.from, m.to, "this part".into());
        }
        if !self.f.quotes.is_empty() || self.has("says|the line") {
            match self.line() {
                Some(Ok(w)) => {
                    let (a, b) = story.words_span(w);
                    self.place(a, b, "line");
                    if self.f.quotes.len() > 1 {
                        return ask("This note quotes more than one line. Which one should go?");
                    }
                    if self.has("after|before|until|from") && !self.has("says") {
                        return ask("What should come out, and up to where? Give a start and an end");
                    }
                    let said: Vec<&str> = story.words[w.0..w.1].iter().take(8).map(|w| w.text.as_str()).collect();
                    return self.remove(a, b, format!("the line \u{201c}{}\u{201d}", said.join(" ")));
                }
                Some(Err(q)) => return ask(q),
                None => {}
            }
        }
        if self.f.shots.len() > 1 {
            let list: Vec<String> = self.f.shots.iter().map(|s| (s + 1).to_string()).collect();
            return ask(format!("Remove one shot at a time. Which goes first, shot {}?", list.join(" or ")));
        }
        if let Some(i) = self.shot() {
            let s = &story.shots[i];
            let name = self.shot_name(i);
            if let Some(d) = self.f.amounts.first() {
                return ask(format!("Should {} come off the start or the end of {name}?", self.long(d.frames)));
            }
            if self.f.loose && !self.f.this_shot {
                return Ask(format!("Remove all of {name}?"), Some(Edit::Remove { from: s.from, to: s.to }));
            }
            return self.remove(s.from, s.to, name);
        }
        match (self.point(), self.f.amounts.first()) {
            (Some(p), Some(d)) => ask(format!("Should the {} come out before or after {}? Give a start and an end", self.long(d.frames), self.t(p))),
            (Some(p), None) => ask(format!("What should come out at {}? Give a start and an end, or say \u{201c}this shot\u{201d}", self.t(p))),
            _ => ask("Which part should come out? Give a start and an end, or a shot number"),
        }
    }

    fn trim(&mut self) -> Draft {
        let story = self.story;
        let mut amount: Option<Amount> = self.f.amounts.first().cloned();
        let longer = self.has("longer|extend|extended|breathe|linger|too short|feels rushed|hold on|hold the|hold this|hold");
        if longer && amount.is_none() && self.has("a beat") {
            return ask("How long is a beat here? Give seconds or frames");
        }
        // "The first 10 frames" of a named shot, read as the start of the movie, is that shot's edge.
        if amount.is_none() && self.shot().is_some() && !self.f.this_shot {
            if let Some(m) = self.stretch().filter(|m| m.said.contains("first") || m.said.contains("last")).cloned() {
                amount = Some(Amount { frames: m.to - m.from, edge: Some(m.said.contains("first")), said: m.said, rough: m.rough });
            }
        }
        let late = self.has("cut feels late|cut is late|cut comes late|cuts late");
        let early = self.has("cut feels early|cut is early|cut comes early");
        if let (true, Some(p), Some(d)) = (late || early, self.point(), &amount) {
            if let Some(i) = story.shots.iter().position(|s| (s.to - p).abs() <= story.clock.rate.nominal() / 2) {
                let s = &story.shots[i];
                let edit = if late { Edit::Remove { from: s.to - d.frames, to: s.to } } else { Edit::Extend { clip: s.clip.clone(), start: false, frames: d.frames } };
                let name = self.shot_name(i);
                return Ask(format!("{} {} the end of {name}?", if late { "Take" } else { "Add" }.to_string() + " " + &self.long(d.frames), if late { "off" } else { "to" }), Some(edit).filter(|e| e.problem(story.movie).is_none()));
            }
        }
        let Some(i) = self.shot() else {
            return match (self.stretch().cloned(), self.point()) {
                (Some(m), _) => ask(format!("How much of {} should go? Give the exact part to remove", self.span(m.from, m.to))),
                (None, Some(p)) => ask(match (&amount, story.shot_at(p)) {
                    (Some(d), Some(i)) => format!("Should {} {} the start or the end of {}?", self.long(d.frames), if longer { "be added to" } else { "come off" }, self.shot_name(i)),
                    (None, Some(i)) => format!("How much should {} {}, and at which end?", self.shot_name(i), if longer { "grow" } else { "lose" }),
                    _ => format!("What should be shorter at {}, and by how much?", self.t(p)),
                }),
                _ => ask("Which shot, how much, and at which end?"),
            };
        };
        let (from, to, clip) = (story.shots[i].from, story.shots[i].to, story.shots[i].clip.clone());
        let name = self.shot_name(i);
        let sooner = self.has("sooner|earlier|early");
        let later = self.has("later|late");
        // "A second at the end" of a named shot is about that shot and not the movie.
        let side = self.f.moments.iter().find(|m| !self.f.shots.is_empty() && m.said.to_lowercase().starts_with("at the")).map(|m| m.from == 0);
        let starts = self.has("start shot|start this|start the|start on|come in|begin|starts|start");
        let head = self.has("front|head|top|beginning|start") && !self.has("start shot ~ earlier");
        let tail = self.has("end|tail|back|come out|out point|get out");
        let edge = match amount.as_ref().and_then(|a| a.edge) {
            Some(e) => Some(e),
            None if side.is_some() => side,
            None if head != tail => Some(head),
            None if longer && !head => Some(false),
            None => None,
        };
        // Starting sooner shows more, and ending sooner shows less.
        let grows = longer || (starts && edge == Some(true) && sooner) || (edge == Some(false) && later && !self.has("off"));
        let Some(d) = amount else {
            let how = if grows { "How much longer should" } else { "How much shorter should" };
            return ask(format!("{how} {name} be, and at which end?"));
        };
        if d.rough {
            self.p.assumed.push(format!("\u{201c}{}\u{201d} is read as {}", shown(&d.said), self.long(d.frames)));
        }
        if d.frames <= 0 {
            return ask(format!("How much should change on {name}?"));
        }
        let cut = |start: bool| if start { Edit::Remove { from, to: from + d.frames } } else { Edit::Remove { from: to - d.frames, to } };
        if !grows && d.frames >= to - from {
            return ask(format!("{name} is only {} long. How much should come off?", self.long(to - from)));
        }
        match edge {
            None => Ask(format!("Take {} off the end of {name}? Or name the start", self.long(d.frames)), Some(cut(false))),
            Some(start) if grows => {
                if !self.whole_clip(i, start) {
                    return ask(format!("{name} is one part of a longer clip, so it can\u{2019}t grow there. What should change instead?"));
                }
                Make(Edit::Extend { clip, start, frames: d.frames }, format!("Show {} more at the {} of {name}", self.long(d.frames), if start { "start" } else { "end" }))
            }
            Some(start) => {
                let Edit::Remove { from, to } = cut(start) else { unreachable!() };
                let draft = self.remove(from, to, String::new());
                let Make(edit, _) = draft else { return draft };
                Make(edit, format!("Take {} off the {} of {name}", self.long(d.frames), if start { "start" } else { "end" }))
            }
        }
    }

    fn reorder(&mut self) -> Draft {
        let story = self.story;
        let m = story.movie;
        // "Back" alone means earlier to some people and later to others.
        let ahead = self.has("later|too early|push ~ back|forward");
        let by = self.f.amounts.first().map(|d| d.frames).filter(|_| ahead != self.has("earlier|sooner|too late")).map(|d| if ahead { d } else { -d });
        let words = self.has("caption|captions|subtitle|subtitles|title|titles|text|lower third|lower thirds|end card|chyron|title card");
        let sound = self.has("music|song|track|soundtrack|sound effect*|sfx|voiceover|narration|vo");
        if words || sound {
            let found = if words { self.text_clips() } else { self.sound_clips(0, m.length).map(|c| c.0.iter().copied().filter(|c| word(c, "kind") == "audio").collect()) };
            let what = if words { "title or caption" } else { "sound" };
            let clips: Vec<&Clip> = match found {
                Ok(c) => c,
                Err(q) => return ask(q),
            };
            let [one] = clips[..] else {
                return ask(if clips.is_empty() { format!("I can\u{2019}t find that {what}. At what time is it?") } else { format!("There are {} that fit. Which {what} should move? Give its time", clips.len()) });
            };
            if self.f.moments.is_empty() {
                self.place(int(one, "at"), end(one), "words");
            }
            let name = named(m, one);
            let Some(by) = by else {
                return ask(format!("How much {} should {name} come? It starts at {} now", if self.has("too early|later") { "later" } else if self.has("too late|earlier") { "earlier" } else { "earlier or later" }, self.t(int(one, "at"))));
            };
            let clips = [word(one, "id").to_string()].into();
            return Make(Edit::Shift { clips, by }, format!("Move {name} {} {}, from {} to {}", self.long(by.abs()), if by > 0 { "later" } else { "earlier" }, self.t(int(one, "at")), self.t((int(one, "at") + by).max(0))));
        }
        if self.has("swap|switch") && self.f.shots.len() == 2 {
            let (a, b) = (self.f.shots[0].min(self.f.shots[1]), self.f.shots[0].max(self.f.shots[1]));
            let (x, y) = (&story.shots[a], &story.shots[b]);
            let near = b == a + 1;
            return if near {
                Ask(format!("Play {} before {}?", self.shot_name(b), self.shot_name(a)), Some(Edit::Move { from: y.from, to: y.to, before: x.from }))
            } else {
                ask(format!("Moving one shot at a time is safer. Where should {} go first?", self.shot_name(b)))
            };
        }
        // "At the start" is where it goes, not where it is.
        let goal = self.f.moments.iter().find(|m| m.said.to_lowercase().starts_with("at the")).map(|m| m.from);
        self.f.moments.retain(|m| !m.said.to_lowercase().starts_with("at the"));
        if self.f.moments.is_empty() && self.p.by == "time" {
            self.place(0, 0, "");
        }
        let object = match self.stretch() {
            Some(s) => Some((s.from, s.to, "this part".to_string())),
            None => match self.f.shots[..] {
                [a] | [a, _] => Some((story.shots[a].from, story.shots[a].to, self.shot_name(a))),
                _ => self.shot().map(|a| (story.shots[a].from, story.shots[a].to, self.shot_name(a))),
            },
        };
        let Some((from, to, name)) = object else {
            return ask(match self.point() {
                Some(p) => format!("What should move from {}, and to where?", self.t(p)),
                None => "Which shot should move, and to where?".into(),
            });
        };
        self.place(from, to, if self.stretch().is_some() { "time" } else { "shot" });
        let other = match (self.stretch().is_some(), &self.f.shots[..]) {
            (true, [b]) | (false, [_, b]) => Some(*b),
            _ => None,
        };
        let before = match other {
            Some(b) if self.has("before|ahead of|in front of") => Some((story.shots[b].from, format!("before {}", self.shot_name(b)))),
            Some(b) if self.has("after|behind|following") => Some((story.shots[b].to, format!("after {}", self.shot_name(b)))),
            Some(_) => None,
            None if goal == Some(0) || self.has("the start|the beginning|the top|the very start|the very beginning|go first|be first|come first|open with|start with|up front|the front|last shot first") => Some((0, "to the start".into())),
            None if goal == Some(m.length) || self.has("the end|the very end|go last|be last|come last|last|end on|end with|finish on|finish with") => Some((m.length, "to the end".into())),
            None => None,
        };
        let Some((before, place)) = before else {
            return ask(format!("Where should {name} go? Name the shot it should come before"));
        };
        if from <= before && before <= to {
            return ask(format!("{name} is already there. Where should it go?"));
        }
        let split = m.clips().any(|c| matches!(word(c, "kind"), "audio" | "video") && m.role(c) != "music" && [from, to, before].iter().any(|f| int(c, "at") < *f && *f < end(c)));
        if split {
            self.p.warnings.push("Other sound or picture runs across these cuts and will be cut with them".into());
        }
        Make(Edit::Move { from, to, before }, format!("Move {name} {place}"))
    }

    /// Clips that can be heard in a stretch, by what the note calls them.
    fn sound_clips(&self, from: i64, to: i64) -> std::result::Result<Heard<'a>, String> {
        let m = self.story.movie;
        let here = |roles: &'static [&'static str]| self.story.sounds(from, to, roles);
        let music = self.has("music|song|track|soundtrack|score");
        let voice = self.has("voice|voices|vo|voiceover|voice over|narration|narrator|dialogue|dialog|speech|mic|hear her|hear him|hear them|her voice|his voice");
        let effects = self.has("sound effect*|sfx|effects|ambience");
        // "The music is drowning her out" and "duck the music under the voice" are about the music.
        let one = match (music, voice, effects) {
            (true, _, false) => here(&["music"]),
            (false, true, false) => {
                let spoken = here(&["dialogue"]);
                if spoken.0.is_empty() { here(&["picture"]) } else { spoken }
            }
            (false, false, true) => here(&["sound"]),
            (true, _, true) => return Err("Which sound do you mean: the music or the effects?".into()),
            _ if self.has("everything|all sound|all the sound|whole mix|overall|master") => here(&["music", "dialogue", "sound", "picture", "title"]),
            _ => {
                let mut roles: Vec<&str> = here(&["music", "dialogue", "sound", "picture"]).0.iter().map(|c| m.role(c)).collect();
                roles.sort_unstable();
                roles.dedup();
                match roles[..] {
                    [_] | [] => here(&["music", "dialogue", "sound", "picture"]),
                    _ => return Err("Which sound do you mean: the music, the voices or the effects?".into()),
                }
            }
        };
        if one.0.is_empty() {
            return Err(format!("I can\u{2019}t find {} there. Which track is it on?", if music { "music" } else if voice { "a voice" } else { "that sound" }));
        }
        Ok(one)
    }

    fn level(&mut self) -> Draft {
        let story = self.story;
        let length = story.movie.length;
        // An answer decides the direction when it names one. "Raise the music -6 dB" does not.
        let directs = [UP, DOWN, RAISES, LOWERS].into_iter().any(|w| has(&self.told, w));
        let words = if directs { &self.told } else { &self.f.rest };
        let (up, down) = (has(words, UP), has(words, DOWN) || directs && has(words, LOWERS));
        let (raises, lowers) = (has(words, RAISES), has(words, LOWERS));
        let by = self.has("by @db|by about @db|by around @db|by another @db");
        let mute = self.f.db.is_none() && !self.has("cuts out|drops out|dead silence|less") && self.has("mute|muted|silence|kill|no music|no sound|remove ~ music|cut the music|cut the sound|cut ~ audio|take out the music|take the music out|lose the music|drop the music out|without music");
        // The transcript can place a sound note: "when she says ...".
        if self.f.moments.is_empty() && self.has("when|says|while|during|line|where") {
            match self.line() {
                Some(Ok(w)) => {
                    let (a, b) = story.words_span(w);
                    self.place(a, b, "line");
                    self.f.moments.push(Moment { from: a, to: b, said: "that line".into(), rough: false });
                }
                Some(Err(q)) => return ask(q),
                None => {}
            }
        }
        let extent = if let Some(m) = self.stretch() {
            Some((m.from, m.to, self.span(m.from, m.to)))
        } else if let Some(i) = self.shot() {
            let s = &story.shots[i];
            Some((s.from, s.to, self.shot_name(i)))
        } else if self.f.whole || self.f.moments.is_empty() && self.has("turn everything|everything ~ down|everything ~ up|overall") {
            self.place(0, length, "all");
            Some((0, length, "the whole movie".into()))
        } else {
            None
        };
        let near = self.point().and_then(|p| story.shot_at(p));
        let guess = near.map(|i| (story.shots[i].from, story.shots[i].to, self.shot_name(i)));
        let place = extent.clone().or(guess);
        let (found, clips) = match self.sound_clips(place.as_ref().map_or(0, |p| p.0), place.as_ref().map_or(length, |p| p.1)) {
            Ok(c) => c,
            Err(q) => return ask(q),
        };
        let what = if self.has("music|song|track|soundtrack|score") { "the music" } else if self.has("everything|overall") { "all sound" } else if self.has("sound effect*|sfx|effects") { "the effects" } else if self.has("voice|voices|vo|voiceover|narration|narrator|dialogue|hear") { "the voice" } else { "the sound" };
        if mute {
            return match extent {
                Some((from, to, place)) => Make(Edit::Level { clips, from, to, db: None }, format!("Silence {what} in {place}")),
                None => Ask(format!("From when to when should {what} be silent?"), place.map(|p| Edit::Level { clips, from: p.0, to: p.1, db: None })),
            };
        }
        if self.f.many_db {
            return ask(format!("This note names more than one loudness. By how much should {what} change?"));
        }
        // "Set to" can answer without the number again.
        let sets = self.f.reach || has(&self.told, "set|set to|set it") && self.f.db.is_some_and(|d| d.1);
        if let (true, Some((level, minus))) = (sets, self.f.db) {
            let (from, to, name) = place.unwrap_or((0, length, "the whole movie".into()));
            if !minus && level != 0. {
                return ask(format!("Should {what} go up or down by {level} dB, or be set to -{level} dB?"));
            }
            let mut now = found.iter().map(|c| steady(c, from, to));
            let first = now.next().flatten();
            let told = has(&self.told, "set|to @db|at @db");
            return match first.filter(|f| now.all(|n| n == Some(*f))) {
                Some(v) if v == level => ask(format!("The volume of {what} is already set to {level} dB in {name}. What should change?")),
                Some(v) if told => Make(Edit::Level { clips, from, to, db: Some(((level - v) * 1000.).round() / 1000.) }, format!("Set the volume of {what} from {v} dB to {level} dB in {name}")),
                // A reviewer may read a meter instead, so this is asked and never assumed.
                Some(v) => Ask(format!("The volume of {what} is set to {v} dB in {name}. Set it to {level} dB?"), Some(Edit::Level { clips, from, to, db: Some(((level - v) * 1000.).round() / 1000.) })),
                None => ask(format!("The volume of {what} is not the same all through {name}. By how much should it change?")),
            };
        }
        if let Some((v, true)) = self.f.db {
            // Without a word for a change, "music -18 dB" can be the volume to set or the change to make.
            let (from, to, name) = place.clone().unwrap_or((0, length, "the whole movie".into()));
            let mut now = found.iter().map(|c| steady(c, from, to));
            let first = now.next().flatten().filter(|f| now.all(|n| n == Some(*f)));
            let is = first.map_or(format!("The volume of {what} is not the same all through {name}"), |f| format!("The volume of {what} is {f} dB in {name}"));
            if v < 0. && (!lowers && !by || raises) {
                return ask(format!("{is}. Should it be set to {v} dB, or lowered by {} dB?", -v));
            }
            if v > 0. && lowers && !raises {
                return ask(format!("{is}. Should it go up or down by {v} dB?"));
            }
        }
        let signed = match self.f.db {
            Some((v, true)) => Some(v),
            Some((v, false)) if up != down => Some(if up { v } else { -v }),
            _ => None,
        };
        if self.f.db.is_some_and(|d| d.0 == 0.) || self.f.db.is_some() && signed.is_none() {
            return ask(format!("Should {what} go up or down by that much?"));
        }
        if self.has(DEFECT) && signed.is_none() {
            return ask(format!("What should be done about {what}{}? A volume change will not repair it", self.point().map_or(String::new(), |p| format!(" at {}", self.t(p)))));
        }
        let amount = |v: f64| format!("{} {what} by {} dB", if v > 0. { "Raise" } else { "Lower" }, v.abs());
        match (signed, extent) {
            (Some(db), Some((from, to, place))) => Make(Edit::Level { clips, from, to, db: Some(db) }, format!("{} in {place}", amount(db))),
            (Some(db), None) => match place {
                Some((from, to, name)) => Ask(format!("{} in all of {name}?", amount(db)), Some(Edit::Level { clips, from, to, db: Some(db) })),
                None => Ask(format!("{} in the whole movie?", amount(db)), Some(Edit::Level { clips, from: 0, to: length, db: Some(db) })),
            },
            (None, _) if up != down => {
                let db = if up { self.steps.level } else { -self.steps.level };
                let (from, to, name) = place.unwrap_or((0, length, "the whole movie".into()));
                Ask(format!("{} in {name}?", amount(db)), Some(Edit::Level { clips, from, to, db: Some(db) }))
            }
            _ => ask(format!("What should change about {what}{}?", self.point().map_or(String::new(), |p| format!(" at {}", self.t(p))))),
        }
    }

    fn color(&mut self) -> Draft {
        let story = self.story;
        let m = story.movie;
        let named = [("exposure", "exposure"), ("contrast", "contrast"), ("saturation", "saturation"), ("temperature", "temperature|warmth"), ("tint", "tint")];
        let field = named.iter().find(|n| self.has(n.1)).map(|n| n.0);
        let wish: Option<(&str, f64)> = [
            ("too bright|overexposed|blown out|darker|darken|less exposure|less bright", "exposure", -1.),
            ("too dark|underexposed|brighter|brighten|looks dark|bit dark|more exposure|bright", "exposure", 1.),
            ("contrast ~ too high|less contrast|too contrasty|lower contrast|reduce contrast", "contrast", -1.),
            ("more contrast|increase contrast|flat|washed out|contrast ~ too low", "contrast", 1.),
            ("desaturat*|less saturation|less saturated|oversaturated|too saturated|colors ~ too strong|colours ~ too strong|less color", "saturation", -1.),
            ("more saturation|more saturated|vibrant|more color|more pop", "saturation", 1.),
            ("too warm|too orange|too yellow|orange|yellow|cooler|cool", "temperature", -1.),
            ("too cool|too cold|too blue|blue|warmer|warm", "temperature", 1.),
        ].into_iter().find(|w| self.has(w.0)).map(|w| (w.1, w.2));
        let extent = self.stretch().map(|s| (s.from, s.to)).or(self.shot().map(|i| (story.shots[i].from, story.shots[i].to)));
        let near = self.point().and_then(|p| story.shot_at(p));
        let Some((from, to)) = extent.or(near.map(|i| (story.shots[i].from, story.shots[i].to))).or(self.f.whole.then_some((0, m.length))) else {
            return ask("Which shot needs the color change?");
        };
        let (ids, whole) = story.pictures(from, to);
        let name = match story.shots.iter().position(|s| s.from == from && s.to == to) {
            Some(i) => self.shot_name(i),
            None => self.span(from, to),
        };
        // The number beside the setting, and not a shot number.
        let rest = &self.f.rest;
        let value = (0..rest.len()).filter(|i| rest[*i].kind == Kind::Number && !(*i > 0 && ["shot", "clip", "and", "take"].iter().any(|w| rest[*i - 1].is(w)))).find_map(|i| {
            let v: f64 = rest[i].text.replace(',', ".").parse().ok()?;
            let minus = i > 0 && rest[i - 1].is("-");
            let signed = minus || i > 0 && rest[i - 1].is("+");
            let to = i > signed as usize && rest[i - 1 - signed as usize].is("to");
            let percent = rest.get(i + 1).is_some_and(|t| t.is("%") || t.is("percent") || t.is("stop") || t.is("stops"));
            Some((if minus { -v } else { v }, signed, to, percent))
        });
        let Some((v, signed, set, other_unit)) = value else {
            let Some((field, sign)) = wish.or(field.and_then(|f| Some((f, if self.has("more|increase|raise|up|higher") { 1. } else if self.has("less|reduce|lower|down") { -1. } else { return None })))) else {
                return ask(format!("How should the color of {name} change?"));
            };
            let step = sign * if field == "exposure" { 2. * self.steps.color } else { self.steps.color };
            let edit = Edit::Color { clips: ids, field: field.into(), value: step, set: false };
            let every = if whole { "" } else { " Color changes whole clips." };
            return Ask(format!("Change {field} by {step:+} on {name}?{every}"), Some(edit));
        };
        let Some(field) = field.or(wish.map(|w| w.0)) else {
            return ask(format!("Which setting should change on {name}: exposure, contrast, saturation, temperature or tint?"));
        };
        let (low, high) = color_range(field).unwrap();
        if other_unit {
            return ask(format!("What value should {field} have on {name}? Studio counts from {low} to {high}"));
        }
        let down = !signed && (self.has("reduce|lower|less|decrease|down|drop|desaturat*") || wish.is_some_and(|w| w.0 == field && w.1 < 0.) && !self.has("increase|raise|more|up|bump"));
        let up = signed || set || self.has("increase|raise|more|up|bump|boost|add|by|higher") || wish.is_some();
        if !down && !up {
            return ask(format!("Should {field} on {name} go up or down?"));
        }
        let value = if down && !set { -v.abs() } else { v };
        let edit = Edit::Color { clips: ids, field: field.into(), value, set };
        if !whole {
            return Ask(format!("Color changes whole clips. Change {field} on every clip from {}?", self.span(from, to)), Some(edit));
        }
        if set {
            Make(edit, format!("Set {field} to {value} on {name}"))
        } else {
            Make(edit, format!("Change {field} by {value:+} on {name}"))
        }
    }

    /// Titles or captions a note can mean, by kind, place and time. Err holds the question.
    fn text_clips(&self) -> std::result::Result<Vec<&'a Clip>, String> {
        let m = self.story.movie;
        let caption = self.has("caption|captions|subtitle|subtitles|subs") || self.class == Class::Caption && !self.has("title|lower third|end card");
        let title = self.has("title|titles|lower third|lower thirds|end card|title card|chyron|text|credits|super");
        let kind = |c: &Clip| match word(c, "kind") {
            "caption" => caption || !title,
            "title" => title || !caption,
            _ => false,
        };
        let height = m.data["height"].as_f64().unwrap_or(1080.);
        let low = |c: &Clip| {
            let text = format!("{} {}", word(c, "name"), "").to_lowercase();
            text.contains("lower third") || !text.contains("title") && num(c, "y") + num(c, "h") / 2. >= height * 0.6
        };
        let last = |c: &Clip| end(c) * 10 >= m.length * 9 && int(c, "at") * 10 >= m.length * 8;
        let mut all: Vec<&Clip> = m.clips().filter(|c| kind(c)).collect();
        if self.has("lower third|lower thirds|chyron|name tag") {
            all.retain(|c| word(c, "kind") == "title" && low(c));
        } else if self.has("end card|end cards|end title|credits") {
            all.retain(|c| last(c));
        } else if self.has("title|title card") && self.f.moments.is_empty() {
            all.retain(|c| !low(c) && !last(c));
        }
        if let Some(mo) = self.f.moments.first() {
            let covers = |c: &&Clip| int(c, "at") < mo.to.max(mo.from + 1) && end(c) > mo.from;
            let near = |c: &&Clip| (int(c, "at") - mo.from).abs().min((end(c) - mo.from).abs()) <= self.story.clock.rate.nominal();
            let here: Vec<&Clip> = all.iter().copied().filter(|c| covers(c)).collect();
            all = if here.is_empty() { all.into_iter().filter(near).collect() } else { here };
        }
        Ok(all)
    }

    fn words(&mut self) -> Draft {
        let story = self.story;
        let m = story.movie;
        let quotes = self.f.quotes.clone();
        let empty = quotes.len() == 1 && !self.f.moments.is_empty() && self.text_clips().is_ok_and(|c| c.is_empty()) && !self.has("should|change|fix|typo|says|spelled|wrong|instead|remove|delete");
        let adding = empty || self.has("add|insert|put|place|include|new title|new caption|show") && !self.has("add captions|add subtitles") && !quotes.is_empty() && !self.has("should say|should read|change|instead");
        if adding {
            let mut text = quotes[quotes.len() - 1].clone();
            let mut at = self.stretch().map(|s| (s.from, s.to)).or(self.point().map(|p| (p, p)));
            if quotes.len() == 2 && self.has("after|when|as|before|while|under|over") {
                let spoken = quotes.iter().position(|q| story.find_line(q).len() == 1);
                let Some(k) = spoken else { return ask("I can\u{2019}t find one place where that line is said. At what time should the words appear?") };
                let (a, b) = story.words_span(story.find_line(&quotes[k])[0]);
                text = quotes[1 - k].clone();
                at = Some(if self.has("after") { (b, b) } else { (a, a) });
            } else if quotes.len() > 1 {
                return ask("This note quotes more than one text. Which one should be shown?");
            }
            let kind = if self.class == Class::Caption { "caption" } else { "title" };
            let Some((from, to)) = at.or(self.shot().map(|i| (story.shots[i].from, story.shots[i].from))) else {
                return ask(format!("When should \u{201c}{}\u{201d} appear?", shown(&text)));
            };
            self.place(from, to, if self.f.moments.is_empty() { "line" } else { "time" });
            if from >= m.length {
                return ask(format!("That is the last moment of the movie. When should \u{201c}{}\u{201d} appear?", shown(&text)));
            }
            let mut frames = to - from;
            if frames <= 0 {
                let full = self.f.amounts.first().map_or(story.clock.rate.frame(self.steps.title), |d| d.frames);
                frames = full.clamp(1, m.length - from);
                self.p.assumed.push(format!("It stays for {}", self.long(frames)));
                if frames < full {
                    self.p.warnings.push(format!("The movie ends there, so this stays for {} and not for {}", self.long(frames), self.long(full)));
                }
            }
            return Make(Edit::AddText { kind: kind.into(), from, frames, text: text.clone() }, format!("Show the {kind} \u{201c}{}\u{201d} from {}", shown(&text), self.span(from, from + frames)));
        }
        let clips = match self.text_clips() {
            Ok(c) => c,
            Err(q) => return ask(q),
        };
        // Which of two quotes is wrong is settled by what is on screen now.
        if let [a, b] = &quotes[..] {
            let holds = |c: &Clip, q: &str| find_words(word(c, "text"), q).len();
            let all: Vec<&Clip> = if clips.iter().any(|c| holds(c, a) + holds(c, b) > 0) { clips.clone() } else { m.clips().filter(|c| matches!(word(c, "kind"), "title" | "caption") && self.f.moments.is_empty()).collect() };
            let mut fits: Vec<(&Clip, String, &str)> = Vec::new();
            for c in all {
                for (old, new) in [(a, b), (b, a)] {
                    // "rest" also sits inside "restful", and the longer text is then the one on screen.
                    if holds(c, old) == 1 && (holds(c, new) == 0 || new.len() < old.len() && old.to_lowercase().contains(&new.to_lowercase())) {
                        fits.push((c, find_words(word(c, "text"), old)[0].clone(), new));
                    }
                }
            }
            return match &fits[..] {
                [(c, old, new)] => {
                    let id = word(c, "id").to_string();
                    self.settle(c);
                    Make(Edit::Text { clip: id, old: Some(old.clone()), text: new.to_string() }, format!("Change \u{201c}{}\u{201d} to \u{201c}{}\u{201d} in \u{201c}{}\u{201d}", shown(old), shown(new), clip_words(c)))
                }
                [] => ask(format!("I can\u{2019}t find \u{201c}{}\u{201d} on screen{}. Where is it?", shown(a), self.point().map_or(String::new(), |p| format!(" at {}", self.t(p))))),
                _ => ask(format!("Those words are on screen in {} places. Which one? Give its time", fits.len())),
            };
        }
        let what = if self.class == Class::Caption { "caption" } else { "title" };
        let [one] = clips[..] else {
            let place = self.point().map_or(String::new(), |p| format!(" at {}", self.t(p)));
            return ask(match clips.len() {
                0 => format!("I can\u{2019}t find a {what}{place}. What should it say, and when?"),
                _ if self.has("captions|subtitles|titles") => format!("What should change about the {what}s{place}?"),
                n => format!("There are {n} {what}s that fit{place}. Which one, and what should change?"),
            });
        };
        let id = word(one, "id").to_string();
        let now = clip_words(one);
        if self.has("remove|delete|lose|take ~ out|get rid of|drop|kill|scrap|cut|dont need|no title|no caption") && quotes.is_empty() {
            self.settle(one);
            return Make(Edit::Delete { clips: [id].into() }, format!("Remove the {what} \u{201c}{now}\u{201d}"));
        }
        if let [text] = &quotes[..] {
            if self.has("should say|should read|should be|to|change|reword|make it|instead|needs to say|must say|say|read") && find_words(word(one, "text"), text).is_empty() || self.has("should say|should read|change ~ to|make it|needs to say") {
                if word(one, "text") == text {
                    return ask(format!("The {what} already says \u{201c}{now}\u{201d}. What should change?"));
                }
                self.settle(one);
                return Make(Edit::Text { clip: id, old: None, text: text.clone() }, format!("Change the {what} from \u{201c}{now}\u{201d} to \u{201c}{}\u{201d}", shown(text)));
            }
        }
        if let Some(d) = self.f.amounts.first().filter(|_| self.has("longer|shorter")) {
            let by = if self.has("longer") { d.frames } else { -d.frames };
            let text = format!("Keep the {what} \u{201c}{now}\u{201d} on screen {} {}", self.long(d.frames), if by > 0 { "longer" } else { "less" });
            self.settle(one);
            return Make(Edit::Lengthen { clips: [id].into(), by }, text);
        }
        ask(if self.has("longer|too long|shorter|stay|stays") {
            format!("How much {} should the {what} \u{201c}{now}\u{201d} stay?", if self.has("too long|shorter") { "shorter" } else { "longer" })
        } else if self.has("bigger|smaller|font|size|color|position|covers|cover|hard to read") {
            format!("How should the {what} \u{201c}{now}\u{201d} look? Notes can only change its words and timing")
        } else {
            format!("The {what} says \u{201c}{now}\u{201d}. What should it say instead?")
        })
    }

    /// The words settled which title or caption this is, so the kind and place follow it.
    fn settle(&mut self, c: &Clip) {
        self.class = if word(c, "kind") == "caption" { Class::Caption } else { Class::Title };
        if self.f.moments.is_empty() {
            self.place(int(c, "at"), end(c), "words");
        }
    }

    fn replace(&mut self) -> Draft {
        let story = self.story;
        let m = story.movie;
        if self.has("audio|sound|voice|music|song|track") {
            return ask("Which sound file should be used instead, and from when to when?");
        }
        let shot = self.shot();
        let near = shot.or(self.point().and_then(|p| story.shot_at(p)));
        let current = near.and_then(|i| m.clip(&story.shots[i].clip));
        // Only media that is already in this movie can be named. A path in a note is just words.
        let path = self.f.raw.contains(['\\', '/']);
        let text = squash(&self.f.raw);
        let mut fits: Vec<(&str, &str, usize)> = m.data["assets"].as_array().into_iter().flatten().filter(|_| !path).filter_map(|a| {
            let (id, name) = (a["id"].as_str()?, a["name"].as_str()?);
            let short = squash(name.rsplit_once('.').map_or(name, |n| n.0));
            let same = current.is_some_and(|c| word(c, "asset") == id);
            (short.len() >= 4 && !same && matches!(a["kind"].as_str(), Some("video" | "image")) && text.contains(&short)).then_some((id, name, short.len()))
        }).collect();
        let longest = fits.iter().map(|f| f.2).max().unwrap_or(0);
        fits.retain(|f| f.2 == longest);
        let place = |w: &Self| near.map(|i| w.shot_name(i)).unwrap_or("this shot".into());
        let [(asset, name, _)] = fits[..] else {
            return ask(if fits.is_empty() { format!("What should replace {}? Name a file that is in this movie", place(self)) } else { "Two files have that name. Which one should be used?".into() });
        };
        let Some(i) = near else { return ask(format!("Which shot should {} replace?", shown(name))) };
        let s = &story.shots[i];
        let edit = Edit::Replace { clip: s.clip.clone(), asset: asset.into() };
        self.p.assumed.push(format!("{} plays from its beginning", shown(name)));
        if self.stretch().is_some() || shot.is_none() {
            return Ask(format!("Replace all of {} with {}?", place(self), shown(name)), Some(edit).filter(|e| e.problem(m).is_none()));
        }
        if !(self.whole_clip(i, true) && self.whole_clip(i, false)) {
            return ask(format!("{} is one part of a longer clip. Split it there first, or name another shot", place(self)));
        }
        Make(edit, format!("Replace {} with {}", place(self), shown(name)))
    }
}

pub fn clip_words(c: &Clip) -> String {
    let text = shown(word(c, "text"));
    if text.chars().count() > 60 { text.chars().take(57).collect::<String>() + "\u{2026}" } else { text }
}

/// Every place where these words are in a text, as written there. Whole words only.
fn find_words(text: &str, want: &str) -> Vec<String> {
    let (hay, need): (Vec<char>, Vec<char>) = (text.chars().collect(), want.chars().collect());
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let edge = |i: Option<usize>| i.and_then(|i| hay.get(i)).is_none_or(|c| !c.is_alphanumeric());
    if need.is_empty() || need.len() > hay.len() {
        return vec![];
    }
    let hits = |same: &dyn Fn(char, char) -> bool| -> Vec<String> {
        (0..=hay.len() - need.len()).filter(|i| hay[*i..].iter().zip(&need).all(|(a, b)| same(*a, *b)) && edge(i.checked_sub(1)) && edge(Some(i + need.len())))
            .map(|i| hay[i..i + need.len()].iter().collect()).collect()
    };
    let exact = hits(&|a, b| a == b);
    if exact.is_empty() { hits(&|a, b| low(a) == low(b)) } else { exact }
}

pub enum Answer {
    Yes,
    No,
    Words(Option<Class>, String),
}

pub fn answers(v: &Value) -> Result<HashMap<String, Answer>> {
    let Some(map) = v.as_object() else {
        return if v.is_null() { Ok(HashMap::new()) } else { Err("answers must name each note, such as {\"3\": \"yes\"}".into()) };
    };
    map.iter().map(|(id, v)| {
        let text = v.as_str().or(v["text"].as_str()).unwrap_or("").trim();
        let kind = match v["kind"].as_str() {
            Some(k) => Some(Class::parse(k).filter(|c| *c != Class::Cancel).ok_or(format!("There is no kind of note called {k}"))?),
            None => None,
        };
        if text.is_empty() && kind.is_none() || text.chars().count() > 1000 {
            return Err(format!("The answer to note {id} must be a short text"));
        }
        Ok((id.clone(), match text.to_lowercase().trim_end_matches(['.', '!']) {
            "yes" | "y" | "ok" | "okay" | "sure" | "yes please" if kind.is_none() => Answer::Yes,
            "no" | "n" | "skip" | "never mind" | "leave it" | "nothing" | "ignore" if kind.is_none() => Answer::No,
            _ => Answer::Words(kind, text.to_string()),
        }))
    }).collect()
}

/// a to z, then aa, ab and so on.
fn letters(k: usize) -> String {
    let last = (b'a' + (k % 26) as u8) as char;
    if k < 26 { last.into() } else { format!("{}{last}", letters(k / 26 - 1)) }
}

/// Every proposal for one note: usually one, or more when the note asks for separate things.
/// `skip` is set when the note also takes back another note, and counts the letters that uses up in front.
pub fn propose<'a>(n: usize, note: &Note, now: &Story<'a>, before: Option<(&Story<'a>, &Follow)>, steps: &Steps, answers: &HashMap<String, Answer>, skip: Option<usize>) -> Vec<Proposal> {
    let story = before.map_or(now, |b| b.0);
    let all = Facts::read(&note.text, story);
    let parts = rules::split(&all.rest);
    let many = parts.len() > 1;
    parts.iter().enumerate().map(|(k, (a, b))| {
        let id = if many || skip.is_some() { format!("{n}{}", letters(k + skip.unwrap_or(0))) } else { n.to_string() };
        let mut f = if many {
            let text = &note.text[all.rest[*a].at.0..all.rest[b - 1].at.1];
            Facts::read(text, story)
        } else {
            all.clone()
        };
        if many && f.moments.is_empty() && f.shots.is_empty() {
            // "Love the drone shot, but trim the start" is about one shot.
            f.moments = all.moments.first().cloned().into_iter().collect();
            f.shots = all.shots.first().copied().into_iter().collect();
            f.trouble.extend(all.trouble.iter().take(f.moments.is_empty() as usize).cloned());
            if f.whole && !(f.moments.is_empty() && f.shots.is_empty()) {
                // "Throughout" can mean the movie or the place that the note names, so neither is taken and a person is asked.
                (f.moments, f.shots, f.whole) = (Vec::new(), Vec::new(), false);
            }
        }
        if let Some(w) = &note.when {
            // An own time column is where the note belongs. A stretch in its words is more exact.
            if !f.moments.iter().any(|m| m.to > m.from) {
                f.moments.insert(0, w.clone());
            }
        }
        f.trouble.extend(note.trouble.clone().filter(|_| f.moments.is_empty()));
        let quoted = !f.quotes.is_empty();
        let mut class = rules::classify(&f.rest, quoted);
        let reply = answers.get(&id);
        let written = f.moments.iter().find(|m| m.to > m.from).or(f.moments.first()).cloned();
        let mut p = Proposal { id, note: n, written, ..Default::default() };
        if note.on_screen {
            p.flags.push("on-screen");
        }
        p.assumed.extend(note.reading.iter().chain(&f.readings).cloned());
        let mut stop = None;
        let known = p.assumed.len();
        if let Some((old, follow)) = before {
            stop = moved(&mut f, &mut p, old, now, follow);
        }
        // An answer is about the movie as it is now, so it comes after the note was carried over.
        let mut part = f.rest.clone();
        let mut told: Vec<Token> = Vec::new();
        if let Some(Answer::Words(kind, text)) = reply {
            let a = Facts::read(text, now);
            // The answer settles what was doubtful in the note, so only its own words can raise a doubt.
            if !a.rest.is_empty() {
                (part, told) = (a.rest.clone(), a.rest.clone());
            }
            class = kind.unwrap_or(if class.acts() { class } else { rules::classify(&a.rest, !a.quotes.is_empty()) });
            if !a.moments.is_empty() || !a.shots.is_empty() {
                p.assumed.truncate(known);
                if stop.take().is_some() {
                    p.flags.retain(|f| !matches!(*f, "gone" | "lost" | "moved-apart"));
                    (p.from, p.to, p.by) = (0, 0, "");
                    f.moments.clear();
                    f.shots.clear();
                }
            }
            p.assumed.extend(a.readings.iter().cloned());
            f = f.answer(a);
        }
        let mut w = Work { story: now, steps, f, class, p, told };
        let draft = match stop {
            Some(q) => ask(q),
            None => {
                let draft = w.run();
                w.sure(draft, &part, if w.told.is_empty() { &all.rest } else { &w.told })
            }
        };
        let (class, mut p) = (w.class, w.p);
        p.class = Some(class);
        p.flags.retain(|f| *f != "on-screen");
        finish(p, draft, class, now, reply)
    }).collect()
}

/// Carry the moments and shots of a note over to the movie as it is now.
fn moved(f: &mut Facts, p: &mut Proposal, old: &Story, now: &Story, follow: &Follow) -> Option<String> {
    let clock = |frame| now.clock.rate.clock(frame);
    for m in &mut f.moments {
        if m.from > old.movie.length || m.to > old.movie.length {
            continue;
        }
        let was = m.clone();
        match follow.moment(m.from, m.to) {
            Now::Same(x) => (m.from, m.to) = x,
            Now::Shorter(x) => {
                (m.from, m.to) = x;
                p.assumed.push("Part of this stretch was already removed".into());
            }
            Now::Split(list) => {
                p.flags.push("moved-apart");
                (p.from, p.to, p.by) = (list[0].0, list[0].1, "time");
                let places: Vec<String> = list.iter().take(4).map(|s| format!("{} to {}", clock(s.0), clock(s.1))).collect();
                return Some(format!("An edit since this note put that part in {} places: {}. Which one?", list.len(), places.join(", ")));
            }
            Now::Gone => {
                p.flags.push("gone");
                return Some(String::new());
            }
            Now::Unknown => {
                p.flags.push("lost");
                return Some("I can\u{2019}t follow this note through the newer edit. What time is it at now?".into());
            }
        }
        if was.from != m.from {
            p.assumed.push(format!("Moved from {} to {} with the edits since then", old.clock.rate.clock(was.from), clock(m.from)));
        }
    }
    let mut shots = Vec::new();
    for s in &f.shots {
        match follow.shot(old, now, *s) {
            Some(n) => shots.push(n),
            None => {
                p.flags.push("gone");
                return Some(String::new());
            }
        }
    }
    f.shots = shots;
    None
}

/// Settle the draft: check that it can be made, and apply a yes or a no.
fn finish(mut p: Proposal, draft: Draft, class: Class, story: &Story, reply: Option<&Answer>) -> Proposal {
    let m = story.movie;
    if p.flags.contains(&"gone") {
        p.summary = "This part is no longer in the movie, so there is nothing to change".into();
        return p;
    }
    if matches!(reply, Some(Answer::No)) {
        p.summary = "Answered: leave it as it is".into();
        p.flags.push("dismissed");
        return p;
    }
    if !class.acts() && class != Class::Unclear {
        p.summary = match class {
            Class::Question => "Read as a question for a person. No change is proposed",
            Class::Keep => "Read as a wish to keep this as it is. No change is proposed",
            _ => "Read as praise. No change is proposed",
        }.into();
        return p;
    }
    let (edit, question) = match draft {
        Make(edit, summary) => {
            p.summary = summary;
            (Some(edit), None)
        }
        Ask(q, suggested) => {
            p.suggested = suggested.filter(|e| e.problem(m).is_none() && locked(m, e).is_none());
            if matches!(reply, Some(Answer::Yes)) && p.suggested.is_some() {
                p.summary = format!("{} Yes", q);
                (p.suggested.take(), None)
            } else {
                (None, Some(q))
            }
        }
    };
    p.question = question;
    if let Some(e) = edit {
        match e.problem(m).or(locked(m, &e)) {
            Some(why) => {
                p.flags.push("blocked");
                p.question = Some(format!("{}. What should happen instead?", why.trim_end_matches('.')));
                p.summary.clear();
            }
            None => p.edit = Some(e),
        }
    }
    p
}

/// Changes of time that a locked track or a nested movie does not allow.
fn locked(m: &Movie, e: &Edit) -> Option<String> {
    if !e.changes_time() {
        return None;
    }
    let from = match e {
        Edit::Move { from, before, .. } => *from.min(before),
        Edit::Extend { clip, start, .. } => m.clip(clip).map_or(0, |c| if *start { int(c, "at") } else { end(c) }),
        _ => conflicts::reach(m, e).0,
    };
    let has_nest = m.data["nests"].as_array().is_some_and(|n| !n.is_empty());
    let held = m.data["tracks"].as_array().into_iter().flatten().any(|t| t["locked"] == true && !t["nest"].is_string());
    // Only a trial can tell whether a nested movie stays whole.
    let trial = if has_nest { crate::movie::apply(m, &[e]).err() } else { None };
    let blocked = held && if has_nest { trial.is_some() } else { m.clips().any(|c| m.locked(c) && end(c) > from) };
    if blocked { Some("A locked track runs through this part. Unlock it in the movie first".into()) } else { trial }
}

/// A value given in the settings, or the file it names.
pub fn open(v: &Value, what: &str) -> Result<Value> {
    if !v.is_string() {
        return Ok(v.clone());
    }
    let bytes = std::fs::read(crate::local_path(v)?).map_err(|e| format!("Cannot open the {what}: {e}"))?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|_| format!("The {what} is not a saved Studio file"))
}

fn several(v: &Value, what: &str) -> Result<Vec<Value>> {
    match v {
        Value::Null => Ok(vec![]),
        // A list of files or of whole objects, but not a bare list of words or shots.
        Value::Array(a) if a.iter().all(|x| x.is_string() || x["words"].is_array() || x["shots"].is_array()) => a.iter().map(|x| open(x, what)).collect(),
        v => Ok(vec![open(v, what)?]),
    }
}

pub fn clock(config: &Value, m: &Movie) -> Result<Clock> {
    let drop = match &config["drop_frame"] {
        Value::Null => None,
        Value::Bool(b) => Some(*b),
        _ => return Err("drop_frame must be true or false".into()),
    };
    if drop == Some(true) && !m.rate.can_drop() {
        return Err("Only 29.97 and 59.94 frames a second have drop-frame timecode".into());
    }
    let mut clock = Clock { rate: m.rate, length: m.length, start: (0, 0), drop };
    if !config["start_timecode"].is_null() {
        let text = config["start_timecode"].as_str().ok_or("start_timecode must look like 01:00:00:00")?;
        clock.length = i64::MAX;
        let count = |drop: bool| Clock { drop: Some(drop), ..clock }.read(text)?.map(|r| r.frame).ok_or("start_timecode must look like 01:00:00:00".to_string());
        let plain = count(false)?;
        clock.start = (plain, if m.rate.can_drop() { count(true).unwrap_or(plain) } else { plain });
        clock.length = m.length;
    }
    Ok(clock)
}

fn spot(p: &Proposal, clock: &Clock) -> Value {
    if p.by.is_empty() {
        return Value::Null;
    }
    let r: Rate = clock.rate;
    json!({"from": p.from, "to": p.to, "start": media_core::round(r.seconds(p.from)), "end": media_core::round(r.seconds(p.to)),
        "timecode": clock.show(p.from), "timecode_end": clock.show(p.to), "found_by": p.by})
}

pub fn job(_output: &Path, config: &Value) -> Result<Value> {
    let movie = Movie::new(open(&config["movie"], "movie")?)?;
    if movie.length == 0 {
        return Err("This movie is empty".into());
    }
    let clock = clock(config, &movie)?;
    let steps = Steps {
        level: number(config, "level_step", 3., 0.5, 24.)?,
        color: number(config, "color_step", 0.15, 0.01, 0.5)?,
        title: number(config, "title_seconds", 4., 0.2, 60.)?,
        breath: number(config, "pause_keep", 0.15, 0., 2.)?,
    };
    let transcripts = several(&config["transcript"], "transcript")?;
    let shot_lists = several(&config["shots"], "shot list")?;
    let (story, mut hints) = Story::new(&movie, clock, &transcripts, &shot_lists)?;
    let earlier = if config["written_for"].is_null() { None } else { Some(Movie::new(open(&config["written_for"], "earlier movie")?)?) };
    if earlier.as_ref().is_some_and(|o| o.rate != movie.rate) {
        return Err("The earlier movie has another frame rate. Use the version that these notes were written for".into());
    }
    let old = match &earlier {
        Some(o) => Some(Story::new(o, Clock { length: o.length, ..clock }, &transcripts, &shot_lists)?.0),
        None => None,
    };
    let follow = earlier.as_ref().map(|o| Follow::new(o, &movie));
    let bytes;
    let text = match (&config["notes"], &config["notes_file"]) {
        (Value::String(s), Value::Null) => s.as_str(),
        (Value::Null, file) if !file.is_null() => {
            let file = crate::local_path(file)?;
            let size = std::fs::metadata(&file).map_err(|e| format!("Cannot open the notes: {e}"))?.len();
            if size > 16 << 20 {
                return Err("This notes file is larger than 16 MB".into());
            }
            bytes = read::decode(&std::fs::read(&file).map_err(|e| format!("Cannot open the notes: {e}"))?)?;
            &bytes
        }
        _ => return Err("Paste the notes, or choose one notes file".into()),
    };
    let format = match &config["format"] {
        Value::Null => "auto",
        v => v.as_str().ok_or("Choose auto, text, csv, captions or markers")?,
    };
    let written = Clock { length: earlier.as_ref().map_or(movie.length, |o| o.length), ..clock };
    let notes = read::read(text, format, &written)?;
    let answers = answers(&config["answers"])?;
    let before = old.as_ref().zip(follow.as_ref());
    let mut all: Vec<Proposal> = Vec::new();
    // "10 seconds later" counts from the note above it.
    let mut last: Option<Moment> = None;
    let mut cancels: HashMap<usize, Cancel> = HashMap::new();
    for (i, note) in notes.list.iter().enumerate() {
        // "Ignore the last note" is settled when all notes are known. What else that note asks for is read as usual.
        let order = cancel::read(note, old.as_ref().unwrap_or(&story));
        let beside;
        let (note, skip) = match order.as_ref().map(|c| &c.rest) {
            Some(Some((text, after))) => {
                beside = Note { text: text.clone(), ..note.clone() };
                (Some(&beside), Some(*after as usize))
            }
            Some(None) => (None, None),
            None => (Some(note), None),
        };
        let mut found = Vec::new();
        if let Some(note) = note {
            let follows = last.as_ref().and_then(|l| later(note, l, old.as_ref().unwrap_or(&story)));
            found = propose(i + 1, follows.as_ref().unwrap_or(note), &story, before, &steps, &answers, skip);
        }
        // With an earlier movie, all counting happens in its time.
        let place = |p: &Proposal| if before.is_some() { p.written.clone() } else { (p.by == "time").then(|| Moment { from: p.from, to: p.to, said: String::new(), rough: false }) };
        last = found.iter().find_map(place).or(last);
        if let Some(c) = order {
            let k = if skip == Some(1) { 0 } else { found.len() };
            let id = if skip.is_some() { format!("{}{}", i + 1, letters(k)) } else { (i + 1).to_string() };
            found.insert(k, Proposal { id, note: i + 1, class: Some(Class::Cancel), cancel: Some(i), ..Default::default() });
            cancels.insert(i, c);
        }
        all.extend(found);
    }
    let known: std::collections::HashSet<&str> = all.iter().map(|p| p.id.as_str()).collect();
    if let Some(id) = answers.keys().find(|k| !known.contains(k.as_str())) {
        return Err(format!("There is no note {} to answer", shown(id)));
    }
    cancel::settle(&mut all, &notes.list, &cancels, &answers, before.is_none());
    let outside = all.iter().filter(|p| p.flags.contains(&"outside")).count();
    if outside * 2 > all.len() && clock.start.0 == 0 {
        hints.push("Most of these times are past the end of the movie. If the timecode starts at another number, such as 01:00:00:00, set start_timecode".into());
    }
    let stands = all.iter().filter(|p| p.taken_by.is_none() && (!p.by.is_empty() || p.edit.is_some()))
        .map(|p| Stand { id: &p.id, class: p.class.unwrap(), from: p.from, to: p.to, edit: p.edit.as_ref() }).collect();
    let (clashes, more) = conflicts::find(&movie, stands);
    if more {
        hints.push(format!("Only the first {} conflicts are listed", conflicts::MOST));
    }
    let mut beside: HashMap<&str, Vec<&str>> = HashMap::new();
    for c in clashes.iter().filter(|c| !c.same) {
        beside.entry(&c.a).or_default().push(&c.b);
        beside.entry(&c.b).or_default().push(&c.a);
    }
    let count = |f: &dyn Fn(&Proposal) -> bool| all.iter().filter(|p| f(p)).count();
    let beside_it = Beside::new(&movie, &notes, &all, &|id| answers.contains_key(id));
    let list: Vec<Value> = all.iter().map(|p| {
        let status = if p.flags.contains(&"withdrawn") { "withdrawn" } else if p.edit.is_some() { "ready" } else if p.question.is_some() { "question" } else { "nothing_to_do" };
        let mut item = json!({"id": p.id, "note": p.note, "kind": p.class.unwrap().name(), "status": status, "moment": spot(p, &clock), "summary": p.summary, "question": p.question,
            "assumed": p.assumed, "warnings": p.warnings, "flags": p.flags, "conflicts_with": beside.get(p.id.as_str()).cloned().unwrap_or_default()});
        // An edit can name thousands of clips. The json macro would copy each of them once more, so they are moved in.
        item["edit"] = p.edit.as_ref().map_or(Value::Null, Edit::json);
        if let Some(e) = &p.edit {
            item["check"] = beside_it.check(&movie, p, e);
        }
        if let Some(by) = &p.taken_by {
            item["withdrawn_by"] = json!(by);
        }
        if !p.takes.is_empty() {
            item["withdraws"] = json!(p.takes);
        }
        item["suggested"] = p.suggested.as_ref().map_or(Value::Null, Edit::json);
        item
    }).collect();
    let mut result = json!({
        "preset": "review-notes", "method": METHOD, "format": notes.format, "movie": fingerprint(&movie.data),
        "notes": notes.list.iter().enumerate().map(|(i, n)| json!({"note": i + 1, "text": n.text, "author": n.author, "line": n.line, "time": n.when.as_ref().map(|w| &w.said)})).collect::<Vec<_>>(),
        "conflicts": clashes.iter().map(|c| json!({"notes": [c.a, c.b], "same_request": c.same, "why": c.why})).collect::<Vec<_>>(),
        "skipped": notes.skipped.iter().map(|s| json!({"line": s.0, "why": s.1})).collect::<Vec<_>>(),
        "counts": {"notes": notes.list.len(), "ready": count(&|p| p.edit.is_some()), "questions": count(&|p| p.question.is_some()),
            "nothing_to_do": count(&|p| p.edit.is_none() && p.question.is_none() && !p.flags.contains(&"withdrawn")), "outside": outside, "conflicts": clashes.iter().filter(|c| !c.same).count()},
        "shots": story.shots.len(), "transcript_words": story.words.len(),
        "clock": {"rate": movie.data["rate"], "start": config["start_timecode"], "drop_frame": clock.drop, "length": movie.length},
        "hints": hints, "applied": false, "original_preserved": true, "review_required": true,
    });
    let withdrawn = count(&|p| p.flags.contains(&"withdrawn"));
    if withdrawn > 0 {
        result["counts"]["withdrawn"] = json!(withdrawn);
    }
    result["proposals"] = list.into();
    Ok(result)
}

/// "5 seconds later, cut this" follows the moment of the note above.
fn later(note: &Note, last: &Moment, story: &Story) -> Option<Note> {
    if note.when.is_some() {
        return None;
    }
    let f = Facts::read(&note.text, story);
    let first = f.rest.iter().position(|t| t.kind != Kind::Mark || t.is("@d"))?;
    let next = f.rest.get(first + 1)?;
    if !f.moments.is_empty() || !f.rest[first].is("@d") || !(next.is("later") || next.is("after") && f.rest.get(first + 2).is_some_and(|t| t.is("that"))) {
        return None;
    }
    let at = last.to + f.amounts[0].frames;
    let text = note.text[next.at.1..].trim_start_matches([',', ':', ' ']).to_string();
    (!text.is_empty()).then(|| Note { text, when: Some(Moment { from: at, to: at, said: f.amounts[0].said.clone(), rough: false }), ..note.clone() })
}
