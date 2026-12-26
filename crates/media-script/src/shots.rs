//! A first shot list from fixed coverage rules, and a person's edits on top of it.
use crate::{breakdown::{self, Item}, corrections, earlier, known_keys, lexicon as lex, load, matching, model::*, save};
use media_core::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
};

pub const FRAMINGS: &[&str] =
    &["wide", "aerial", "full", "group", "two_shot", "medium", "over_the_shoulder", "medium_close_up", "close_up", "insert", "point_of_view"];
pub const MOVEMENTS: &[&str] = &["static", "pan", "tilt", "push_in", "pull_out", "tracking", "handheld", "crane"];

/// The smallest piece of story a shot can cover: a sentence of action, or one speech.
pub struct Beat {
    pub id: String,
    pub line: usize,
    pub text: String,
    kind: BeatKind,
    who: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum BeatKind {
    Speech,
    VoiceOver,
    OffScreen,
    /// Words that no name stands above, such as a song or a speech cut in two.
    Unnamed,
    Graphic,
    /// The script itself names the shot.
    Asked(&'static str, &'static str),
    Move,
    Detail,
    Feeling,
    General,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shot {
    pub id: String,
    pub number: String,
    pub scene: String,
    pub framing: String,
    pub movement: String,
    pub subject: Vec<String>,
    pub description: String,
    pub covers: Vec<String>,
    pub lines: Vec<usize>,
    pub reason: String,
    /// "draft", "edited" or "added".
    pub origin: String,
    /// Worked out again from the script on every run, never carried forward.
    #[serde(default)]
    pub needs_check: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unchecked: Option<Unchecked>,
}

/// Kept with a marked shot until a person looks at it: what it covered when it was last right, and
/// the entry in `versions` that says how the script read then.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unchecked {
    version: usize,
    covers: Vec<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Style {
    coverage: String,
    movement: String,
    avoid: Vec<String>,
    max_shots_per_scene: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct Told {
    beat: String,
    line: usize,
    text: String,
    covered: bool,
}

/// A scene as it was when its shots were last looked at.
#[derive(Clone, Serialize, Deserialize)]
struct Row {
    scene: String,
    number: Option<String>,
    heading: Option<String>,
    line: usize,
    setting: Option<String>,
    place: Option<String>,
    time: Option<String>,
    beats: Vec<Told>,
    shots: usize,
    /// The style its shots were drafted with.
    style: Option<Style>,
}

impl Row {
    fn setting(&self) -> [&Option<String>; 3] {
        [&self.place, &self.time, &self.setting]
    }
}

/// What the next job must know about a shot list. The jobs in between hand it on untouched.
#[derive(Default, Deserialize)]
#[serde(default)]
struct List {
    style: Option<Style>,
    shots: Vec<Shot>,
    scenes: Vec<Row>,
    approved: bool,
    edited_scenes: HashSet<String>,
    orphaned_shots: Vec<Shot>,
    orphaned_scenes: Vec<Row>,
    /// Earlier scenes that marked shots are still measured against.
    versions: Vec<Vec<Row>>,
}

impl List {
    /// The scenes as this list knew them, those of waiting shots included.
    fn rows(&self) -> Vec<Row> {
        let waiting: HashSet<&str> = self.orphaned_scenes.iter().map(|r| r.scene.as_str()).collect();
        self.scenes.iter().filter(|r| !waiting.contains(r.scene.as_str())).chain(&self.orphaned_scenes).cloned().collect()
    }
}

/// The shot list in a result, whether that job made it or only passed it on.
pub(crate) fn carried(mut result: Value) -> Value {
    if result["preset"] != "script-shots" {
        return result["shot_list"].take();
    }
    ["style", "shots", "scenes", "approved", "edited_scenes", "orphaned_shots", "orphaned_scenes", "versions"].iter().filter_map(|k| Some((k.to_string(), result.get_mut(k)?.take()))).collect()
}

fn read_list(list: &Value) -> Result<Option<List>> {
    if list.is_null() {
        return Ok(None);
    }
    List::deserialize(list).map(Some).map_err(|_| "That earlier shot list cannot be read".into())
}

/// Sentences with their position. A period after "Mr" or an initial does not end one.
pub fn sentences(text: &str) -> Vec<(&str, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut c = text.char_indices().peekable();
    while let Some((i, ch)) = c.next() {
        if !matches!(ch, '.' | '!' | '?' | '…') {
            continue;
        }
        while c.peek().is_some_and(|n| matches!(n.1, '.' | '!' | '?' | '…' | '"' | '\'' | ')' | ']' | '\u{201d}' | '\u{2019}')) {
            c.next();
        }
        let Some(&(end, next)) = c.peek() else { break };
        let word = text[start..i].rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
        let short = ch == '.' && (matches!(word.to_lowercase().as_str(), "mr" | "mrs" | "ms" | "dr" | "st" | "lt" | "sgt" | "capt" | "prof" | "no" | "vs") || word.chars().count() == 1);
        let opens = text[end..].trim_start().starts_with(|c: char| !c.is_lowercase());
        if next.is_whitespace() && !short && opens {
            out.push((start, end));
            start = end;
        }
    }
    out.push((start, text.len()));
    out.into_iter()
        .map(|(a, b)| {
            let s = &text[a..b];
            (s.trim(), a + s.len() - s.trim_start().len())
        })
        .filter(|(s, _)| s.contains(char::is_alphanumeric))
        .collect()
}

const MOVES: &[&str] = &[
    "walk", "run", "enter", "exit", "drive", "chase", "race", "climb", "jump", "swim", "ride", "fly", "crawl", "sprint", "stride", "march", "dash", "leap", "charge", "flee",
    "stagger", "stumble", "dance", "hurry", "rush", "wander", "stroll", "dive", "swerve", "lead", "follow", "storm", "pace", "circle", "skate", "sneak", "limp", "gallop",
];
const FEELINGS: &[&str] = &[
    "smile", "cry", "weep", "freeze", "stare", "wince", "glare", "grin", "frown", "sob", "blush", "flinch", "gasp", "hesitate", "realize", "realise", "smirk", "scowl", "tremble",
    "sigh", "nod", "gulp", "blink", "pale", "shudder",
];

fn asked(text: &str) -> Option<(&'static str, &'static str)> {
    let t = text.trim_start_matches(['[', '(', '-', ' ']).to_uppercase();
    let has = |w: &str| t.contains(w);
    let opens = |w: &str| t.starts_with(w);
    let framing = if opens("EXTREME CLOSE") || opens("CLOSE ON") || opens("CLOSE-UP") || opens("CLOSE UP") || opens("CU ") || opens("ECU ") || opens("MACRO") {
        Some("close_up")
    } else if opens("INSERT") || opens("ON THE ") && t.contains(':') {
        Some("insert")
    } else if has("P.O.V.") || t.split(|c: char| !c.is_alphanumeric()).any(|w| w == "POV") {
        Some("point_of_view")
    } else if opens("AERIAL") || opens("DRONE SHOT") || opens("BIRD'S EYE") {
        Some("aerial")
    } else if opens("WIDE") || opens("ESTABLISHING") {
        Some("wide")
    } else if opens("ANGLE ON") || opens("B-ROLL") || opens("BROLL") || opens("MEDIUM SHOT") {
        Some("medium")
    } else {
        None
    };
    let movement = if has("WE PAN") || opens("PAN ") {
        Some("pan")
    } else if has("TRACKING SHOT") || opens("TRACK ") || has("WE FOLLOW") || has("DOLLY ALONG") {
        Some("tracking")
    } else if has("PUSH IN") || has("ZOOM IN") || has("DOLLY IN") {
        Some("push_in")
    } else if has("PULL BACK") || has("PULL OUT TO") || has("ZOOM OUT") {
        Some("pull_out")
    } else if has("HANDHELD") {
        Some("handheld")
    } else if has("CRANE UP") || has("CRANE SHOT") {
        Some("crane")
    } else {
        None
    };
    (framing.is_some() || movement.is_some()).then(|| (framing.unwrap_or("medium"), movement.unwrap_or("static")))
}

pub fn beats(scene: &Scene, items: &[Item]) -> Vec<Beat> {
    let mut out: Vec<Beat> = Vec::new();
    let mut used = HashSet::new();
    let mut i = 0;
    let e = &scene.elements;
    // Which items each element mentions, in reading order.
    let mut mentions: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    for (n, x) in items.iter().enumerate() {
        x.evidence.iter().for_each(|v| mentions.entry(&v.element).or_default().push((v.at, n)));
    }
    mentions.values_mut().for_each(|v| v.sort_unstable());
    while i < e.len() {
        let here = &e[i];
        i += 1;
        if here.speaker.is_some() {
            // One speech, brackets included, up to the next name.
            let (mut text, mut anchor, start) = (String::new(), None, i - 1);
            let mut k = start;
            while k < e.len() && e[k].speaker == here.speaker && (k == start || e[k].kind != Kind::Character) {
                if e[k].kind != Kind::Character {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text += &plain(&e[k].text);
                    if matches!(e[k].kind, Kind::Dialogue | Kind::Lyric) {
                        anchor = anchor.or(Some(k));
                    }
                }
                k += 1;
            }
            i = k;
            if text.is_empty() {
                text = plain(&here.text);
            }
            let who = here.speaker.clone().unwrap();
            let voice = here.extension.as_deref().unwrap_or("").replace('.', "");
            let kind = if voice.split(", ").any(|v| v == "VO" || v.starts_with("VOICE")) {
                BeatKind::VoiceOver
            } else if voice.split(", ").any(|v| v == "OS" || v == "OC" || v.starts_with("OFF")) {
                BeatKind::OffScreen
            } else {
                BeatKind::Speech
            };
            let anchor = &e[anchor.unwrap_or(start)];
            // Heard instead of seen is a different job for the camera, even with the same words.
            let heard = match kind {
                BeatKind::Speech => "",
                BeatKind::VoiceOver => " (V.O.)",
                _ => " (O.S.)",
            };
            let id = unique(short(&anchor.id, &format!("{}{heard}:{text}", who.to_uppercase())), &mut used);
            out.push(Beat { id, line: here.line, text, kind, who: vec![who] });
        } else if matches!(here.kind, Kind::Action | Kind::Shot) {
            for (text, at) in sentences(&here.text) {
                let line = here.line_at(at);
                let found = mentions.get(here.id.as_str()).map(Vec::as_slice).unwrap_or_default();
                let found = &found[found.partition_point(|f| f.0 < at)..found.partition_point(|f| f.0 < at + text.len())];
                let order: std::collections::BTreeSet<usize> = found.iter().map(|f| f.1).collect();
                let mine: Vec<&Item> = order.into_iter().map(|n| &items[n]).collect();
                let who: Vec<String> = mine.iter().filter(|x| x.category == "cast").map(|x| x.name.clone()).collect();
                let low = text.to_lowercase();
                let doing = |list: &[&str]| breakdown::tokens(text).iter().any(|w| !w.low.ends_with("ing") && lex::verb(&w.low, list).is_some());
                let graphic = ["on-screen text", "on screen text", "lower third", "title card", "super:", "chyron", "end card", "caption:", "text on screen", "pop-up text", "subtitle:"].iter().any(|w| low.contains(w));
                let prop = mine.iter().any(|x| x.category == "props");
                let kind = if graphic {
                    BeatKind::Graphic
                } else if let Some((f, m)) = asked(text) {
                    BeatKind::Asked(f, m)
                } else if doing(FEELINGS) && !who.is_empty() {
                    BeatKind::Feeling
                } else if prop && (doing(lex::HANDLE) || doing(&["put", "set", "read", "write", "open", "slide", "place", "strike", "type", "show", "drink", "eat"])) {
                    BeatKind::Detail
                } else if doing(MOVES) {
                    BeatKind::Move
                } else {
                    BeatKind::General
                };
                let id = unique(short(&here.id, &plain(text)), &mut used);
                out.push(Beat { id, line, text: plain(text), kind, who });
            }
        } else if matches!(here.kind, Kind::Dialogue | Kind::Lyric | Kind::Parenthetical | Kind::Centered) {
            let text = plain(&here.text);
            let id = unique(short(&here.id, &text), &mut used);
            let kind = if here.kind == Kind::Centered { BeatKind::Graphic } else { BeatKind::Unnamed };
            out.push(Beat { id, line: here.line, text, kind, who: vec![] });
        }
    }
    out
}

fn short(element: &str, text: &str) -> String {
    format!("{element}.{:06x}", hash(&[text]) >> 40)
}

struct Plan<'a> {
    beats: &'a [Beat],
    /// Priority when shots must be left out, and the shot.
    shots: Vec<(u8, Shot)>,
    scene: &'a Scene,
}

impl Plan<'_> {
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, priority: u8, framing: &str, movement: &str, subject: Vec<String>, description: String, covers: &[usize], reason: &str) {
        self.shots.push((priority, Shot {
            id: String::new(),
            number: String::new(),
            scene: self.scene.id.clone(),
            framing: framing.into(),
            movement: movement.into(),
            subject,
            description,
            covers: covers.iter().map(|i| self.beats[*i].id.clone()).collect(),
            lines: covers.iter().map(|i| self.beats[*i].line).collect(),
            reason: reason.into(),
            origin: "draft".into(),
            needs_check: vec![],
            unchecked: None,
        }));
    }
}

fn clip(text: &str) -> String {
    if text.chars().count() <= 90 {
        return text.into();
    }
    let cut: String = text.chars().take(87).collect();
    format!("{}...", cut.rsplit_once(' ').map_or(cut.as_str(), |c| c.0))
}

fn draft(scene: &Scene, beats: &[Beat], style: &Style) -> Vec<Shot> {
    let mut p = Plan { beats, shots: vec![], scene };
    if scene.omitted || beats.is_empty() {
        return vec![];
    }
    let of = |f: &dyn Fn(&Beat) -> bool| (0..beats.len()).filter(|i| f(&beats[*i])).collect::<Vec<usize>>();
    let light = style.coverage == "light";
    let full = style.coverage == "full";
    let lively = style.movement == "active";
    let place = scene.place.as_deref().or(scene.heading.as_deref()).unwrap_or("the scene");
    let speech = of(&|b| b.kind == BeatKind::Speech);
    let mut speakers: Vec<&String> = Vec::new();
    speech.iter().for_each(|i| if !speakers.contains(&&beats[*i].who[0]) { speakers.push(&beats[*i].who[0]) });
    let general = of(&|b| b.kind == BeatKind::General || light && matches!(b.kind, BeatKind::Move | BeatKind::Detail | BeatKind::Feeling));
    if !general.is_empty() || scene.setting.is_some() {
        let people: Vec<String> = general.iter().flat_map(|i| beats[*i].who.clone()).fold(vec![], |mut v, w| { if !v.contains(&w) { v.push(w) } v });
        let moves = if lively { "crane" } else if scene.setting.as_deref() == Some("EXT") { "pan" } else { "static" };
        p.add(1, "wide", moves, people, format!("{place}, the whole space"), &general, "Shows where we are");
    }
    for (i, b) in beats.iter().enumerate() {
        match b.kind {
            BeatKind::Asked(f, m) => p.add(0, f, m, b.who.clone(), clip(&b.text), &[i], "The script asks for it"),
            BeatKind::Move if !light => p.add(3, "full", if lively { "handheld" } else { "tracking" }, b.who.clone(), clip(&b.text), &[i], "Someone or something moves through the scene"),
            BeatKind::Detail if !light => p.add(5, "insert", "static", b.who.clone(), clip(&b.text), &[i], "An object matters here"),
            BeatKind::Feeling if !light => p.add(4, "close_up", if lively { "push_in" } else { "static" }, b.who.clone(), clip(&b.text), &[i], "A reaction to see up close"),
            _ => {}
        }
    }
    let everyone: Vec<String> = speakers.iter().map(|s| s.to_string()).collect();
    match speakers.len() {
        0 => {}
        1 => p.add(1, "medium", "static", everyone.clone(), format!("{} speaks", speakers[0]), &speech, "The only person who speaks"),
        2 => p.add(1, "two_shot", "static", everyone.clone(), format!("{} and {} talk", speakers[0], speakers[1]), &speech, "Holds the whole conversation"),
        n => p.add(1, "group", if lively { "tracking" } else { "static" }, everyone.clone(), format!("{n} people talk"), &speech, "Holds the whole conversation"),
    }
    for who in speakers.iter().filter(|_| !light) {
        let theirs = of(&|b| b.kind == BeatKind::Speech && b.who[0] == **who);
        if speakers.len() > 1 {
            let framing = if speakers.len() == 2 { "over_the_shoulder" } else { "medium" };
            p.add(2, framing, "static", vec![who.to_string()], format!("{who} speaks"), &theirs, "Lets you cut between speakers");
        }
        if full {
            p.add(6, "close_up", if style.movement == "none" { "static" } else { "push_in" }, vec![who.to_string()], format!("{who}, close"), &theirs, "For the strongest lines");
        }
    }
    let first = |s: &Shot| s.covers.first().and_then(|c| beats.iter().position(|b| b.id == *c)).unwrap_or(0);
    let mut shots = Vec::new();
    for (priority, mut s) in p.shots {
        if style.movement == "none" && s.reason != "The script asks for it" || style.avoid.contains(&s.movement) {
            s.movement = "static".into();
        }
        if style.avoid.contains(&s.framing) {
            let other: &[&str] = match s.framing.as_str() {
                "insert" | "medium_close_up" | "point_of_view" => &["close_up", "medium"],
                "close_up" | "over_the_shoulder" => &["medium_close_up", "medium"],
                "two_shot" | "group" | "aerial" => &["wide", "full", "medium"],
                "wide" => &["full", "medium"],
                _ => &["medium_close_up", "wide"],
            };
            match other.iter().find(|o| !style.avoid.iter().any(|a| a == *o)) {
                Some(o) => s.framing = o.to_string(),
                None => continue,
            }
        }
        shots.push((priority, s));
    }
    if shots.len() > style.max_shots_per_scene {
        shots.sort_by_key(|s| s.0);
        shots.truncate(style.max_shots_per_scene);
    }
    shots.sort_by_key(|(priority, s)| (*priority != 1 || s.framing != "wide", first(s), *priority));
    shots.into_iter().map(|s| s.1).collect()
}

/// 3A, 3B … skipping I and O, which look like digits on a slate.
fn letter(mut n: usize) -> String {
    const SET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut out = String::new();
    loop {
        out.insert(0, SET[n % SET.len()] as char);
        if n < SET.len() {
            return out;
        }
        n = n / SET.len() - 1;
    }
}

/// What a scene is called on a slate: its number, or its place in the script.
fn slate(scenes: &[Scene], i: usize) -> String {
    scenes[i].number.clone().unwrap_or((i + 1).to_string())
}

struct Board {
    beats: Vec<Vec<Beat>>,
    shots: Vec<Vec<Shot>>,
    /// Scenes a person has worked on. Their shots are never redrawn.
    touched: HashSet<String>,
    /// Shot IDs taken so far, those of cut scenes included.
    used: HashSet<String>,
}

const SETTABLE: &[&str] = &["framing", "movement", "description", "subject", "covers"];

fn wanted(v: &Value, key: &str, list: &[&str]) -> Result<Option<String>> {
    match &v[key] {
        Value::Null => Ok(None),
        x => x.as_str().filter(|x| list.contains(x)).map(|x| Some(x.into())).ok_or(format!("{key} must be one of: {}", list.join(", "))),
    }
}

impl Board {
    fn find(&self, id: &str) -> Result<(usize, usize)> {
        self.shots.iter().enumerate().find_map(|(i, s)| s.iter().position(|x| x.id == id).map(|k| (i, k))).ok_or("That shot is not in this list".into())
    }

    fn change(&self, s: &mut Shot, scene: usize, set: &Value) -> Result<()> {
        if let Some(f) = wanted(set, "framing", FRAMINGS)? {
            s.framing = f;
        }
        if let Some(m) = wanted(set, "movement", MOVEMENTS)? {
            s.movement = m;
        }
        match &set["description"] {
            Value::Null => {}
            v => s.description = v.as_str().ok_or("description must be text")?.trim().into(),
        }
        let list = |key: &str| -> Result<Option<Vec<String>>> {
            match &set[key] {
                Value::Null => Ok(None),
                v => serde_json::from_value(v.clone()).map(Some).map_err(|_| format!("{key} must be a list of text")),
            }
        };
        if let Some(who) = list("subject")? {
            s.subject = who;
        }
        if let Some(covers) = list("covers")? {
            if covers.iter().any(|c| !self.beats[scene].iter().any(|b| b.id == *c)) {
                return Err("A shot can only cover beats of its own scene".into());
            }
            s.covers = covers;
        }
        Ok(())
    }

    fn edit(&mut self, script: &Script, edit: &Value) -> Result<()> {
        let shot = || edit["shot"].as_str().ok_or("Choose the shot to edit".to_string());
        let after = match &edit["after"] {
            Value::Null => None,
            v => Some(v.as_str().ok_or("after must be the ID of a shot, or null")?),
        };
        let scene = match edit["do"].as_str().unwrap_or("") {
            "change" => {
                known_keys(edit, &["do", "shot", "set"], "This edit")?;
                known_keys(&edit["set"], SETTABLE, "set")?;
                if edit["set"].as_object().is_some_and(|s| s.values().all(Value::is_null)) {
                    return Err("Choose what to change about the shot".into());
                }
                let (i, k) = self.find(shot()?)?;
                let mut s = self.shots[i][k].clone();
                self.change(&mut s, i, &edit["set"])?;
                if s.origin == "draft" {
                    s.origin = "edited".into();
                }
                s.checked();
                self.shots[i][k] = s;
                i
            }
            "remove" => {
                known_keys(edit, &["do", "shot"], "This edit")?;
                let (i, k) = self.find(shot()?)?;
                self.shots[i].remove(k);
                i
            }
            "move" => {
                known_keys(edit, &["do", "shot", "after"], "This edit")?;
                let (i, k) = self.find(shot()?)?;
                let after = after.map(|a| self.find(a)).transpose()?;
                if after.is_some_and(|a| a.0 != i) {
                    return Err("A shot can only move within its own scene".into());
                }
                if after == Some((i, k)) {
                    return Err("A shot cannot follow itself".into());
                }
                let s = self.shots[i].remove(k);
                let at = after.map_or(0, |a| a.1 + (a.1 < k) as usize);
                self.shots[i].insert(at, s);
                i
            }
            "add" => {
                known_keys(edit, &[&["do", "scene", "after"], SETTABLE].concat(), "This edit")?;
                let i = script.scenes.iter().position(|s| Some(s.id.as_str()) == edit["scene"].as_str()).ok_or("Choose the scene for the new shot")?;
                let mut s = Shot {
                    id: String::new(),
                    number: String::new(),
                    scene: script.scenes[i].id.clone(),
                    framing: "medium".into(),
                    movement: "static".into(),
                    subject: vec![],
                    description: String::new(),
                    covers: vec![],
                    lines: vec![],
                    reason: "Added by you".into(),
                    origin: "added".into(),
                    needs_check: vec![],
                    unchecked: None,
                };
                self.change(&mut s, i, edit)?;
                s.id = self.mint(&s);
                let at = match after {
                    Some(a) => self.find(a).ok().filter(|a| a.0 == i).ok_or("The new shot must follow one of the same scene")?.1 + 1,
                    None => self.shots[i].len(),
                };
                self.shots[i].insert(at, s);
                i
            }
            other => return Err(format!("Unknown edit \"{other}\". Use change, remove, add or move")),
        };
        self.touched.insert(script.scenes[scene].id.clone());
        Ok(())
    }

    fn mint(&mut self, s: &Shot) -> String {
        unique(short_id("t", &[&s.scene, &s.framing, &s.description, &s.covers.join(" ")]), &mut self.used)
    }

    /// Slate numbers and source lines, once every shot is in its place.
    fn number(&mut self, script: &Script) {
        for (i, (shots, beats)) in self.shots.iter_mut().zip(&self.beats).enumerate() {
            let lines: HashMap<&str, usize> = beats.iter().map(|b| (b.id.as_str(), b.line)).collect();
            let number = slate(&script.scenes, i);
            for (k, s) in shots.iter_mut().enumerate() {
                s.number = format!("{number}{}", letter(k));
                s.lines = s.covers.iter().filter_map(|c| lines.get(c.as_str()).copied()).collect();
                s.lines.sort_unstable();
                s.lines.dedup();
            }
        }
    }
}

impl Shot {
    /// A person has looked at it, so it is right as it stands now.
    fn checked(&mut self) {
        self.needs_check.clear();
        self.unchecked = None;
    }
}

fn style(config: &Value, before: Option<&Style>) -> Result<Style> {
    let mut s = before.cloned().unwrap_or(Style {
        coverage: "standard".into(),
        movement: "gentle".into(),
        avoid: vec![],
        max_shots_per_scene: 12,
    });
    if let Some(c) = wanted(config, "coverage", &["light", "standard", "full"])? {
        s.coverage = c;
    }
    if let Some(m) = wanted(config, "movement", &["none", "gentle", "active"])? {
        s.movement = m;
    }
    if !config["avoid"].is_null() {
        s.avoid = serde_json::from_value(config["avoid"].clone()).map_err(|_| "avoid must be a list of framings or movements")?;
        if let Some(a) = s.avoid.iter().find(|a| !FRAMINGS.contains(&a.as_str()) && !MOVEMENTS.contains(&a.as_str())) {
            return Err(format!("Unknown framing or movement {a}"));
        }
    }
    s.max_shots_per_scene = match &config["max_shots_per_scene"] {
        Value::Null => s.max_shots_per_scene,
        v => v.as_u64().filter(|n| (1..=100).contains(n)).ok_or("max_shots_per_scene must be a whole number between 1 and 100")? as usize,
    };
    Ok(s)
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let previous = earlier(&config["previous"])?;
    let mut script = load(config, "file", &previous.as_ref().map(|p| p.0.names.clone()).unwrap_or_default())?;
    let (mut fixes, mut before) = (vec![], None);
    if let Some((old, result)) = previous {
        matching::inherit(&old, &mut script);
        (fixes, before) = (corrections(&result)?, read_list(&carried(result))?);
    }
    let mut before = before.unwrap_or_default();
    let style = style(config, before.style.as_ref())?;
    let found = breakdown::build(&script, &fixes);
    let beats: Vec<Vec<Beat>> = script.scenes.iter().zip(&found.scenes).map(|(s, i)| beats(s, i)).collect();
    // Measured against the script that the list was made for. Other jobs may have run since then.
    let mut approved = before.approved;
    let known: HashSet<String> = before.scenes.iter().map(|r| r.scene.clone()).collect();
    let mut touched = std::mem::take(&mut before.edited_scenes);
    if approved {
        touched.extend(known.iter().cloned());
    }
    let was_gone: HashSet<String> = before.orphaned_scenes.iter().map(|r| r.scene.clone()).collect();
    let last = before.versions.len();
    let mut versions = std::mem::take(&mut before.versions);
    versions.push(before.rows());
    let texts: HashSet<&str> = versions[last].iter().flat_map(|r| &r.beats).map(|b| b.beat.as_str()).collect();
    let mut rows: HashMap<&str, &Row> = versions[last].iter().map(|r| (r.scene.as_str(), r)).collect();
    let mut kept: HashMap<String, Vec<Shot>> = HashMap::new();
    let mut used = HashSet::new();
    let now = Now::new(&script.scenes, &beats);
    let history = History::new(&now, &versions);
    for mut s in before.shots.into_iter().chain(before.orphaned_shots).filter(|s| touched.contains(&s.scene)) {
        used.insert(s.id.clone());
        let was = s.unchecked.take().unwrap_or_else(|| Unchecked { version: last, covers: s.covers.clone() });
        if now.live(&s.scene) {
            let j = history.judge(&s, &was);
            s.covers = j.covers;
            s.needs_check = [j.setting, j.lines].concat();
            s.unchecked = (!s.needs_check.is_empty()).then_some(was);
        } else {
            // It waits below, whole, and is measured when its scene is back.
            s.needs_check = old_mark(&s, &was, last).into_iter().collect();
            s.unchecked = Some(was);
        }
        kept.entry(s.scene.clone()).or_default().push(s);
    }
    let mut board = Board { shots: vec![], beats, touched, used };
    let mut changed = false;
    let mut styles: Vec<Option<Style>> = Vec::new();
    for (n, s) in script.scenes.iter().enumerate() {
        let beats = &board.beats[n];
        let (mut shots, mut style_used) = (vec![], None);
        // The shots of an omitted scene wait below, whole, until it comes back.
        if s.omitted {
        } else if board.touched.contains(&s.id) {
            shots = kept.remove(&s.id).unwrap_or_default();
            let row = rows.remove(s.id.as_str());
            let here: HashSet<&str> = beats.iter().map(|b| b.id.as_str()).collect();
            changed |= row.is_some_and(|r| !setting_changes(r.setting(), s.setting()).is_empty()) || was_gone.contains(&s.id) || beats.iter().any(|b| !texts.contains(b.id.as_str()));
            changed |= row.is_some_and(|r| r.beats.iter().any(|b| !here.contains(b.beat.as_str())));
            style_used = row.and_then(|r| r.style.clone());
        } else {
            changed |= !known.contains(&s.id);
            shots = draft(s, beats, &style);
            for shot in &mut shots {
                shot.id = board.mint(shot);
            }
            style_used = Some(style.clone());
        }
        styles.push(style_used);
        board.shots.push(shots);
    }
    // Shots a person worked on whose scene is gone. They wait here until it returns.
    let mut orphans: Vec<Shot> = kept.into_values().flatten().collect();
    // Each scene keeps the order of its shots.
    orphans.sort_by(|a, b| a.scene.cmp(&b.scene));
    let lonely: HashSet<&String> = orphans.iter().map(|s| &s.scene).collect();
    changed |= lonely.iter().any(|s| !was_gone.contains(*s));
    let mut orphaned_scenes: Vec<Row> = rows.into_values().filter(|r| lonely.contains(&r.scene)).cloned().collect();
    orphaned_scenes.sort_by(|a, b| a.scene.cmp(&b.scene));
    let mut lost: Vec<Value> = Vec::new();
    if approved && changed {
        approved = false;
        lost.push(json!("The script, or how its lines are read, changed after the list was approved. Check the marked shots and approve it again."));
    }
    if !config["edits"].is_null() {
        for e in config["edits"].as_array().ok_or("edits must be a list")? {
            board.edit(&script, e)?;
            approved = false;
        }
    }
    board.number(&script);
    let not_applied: Vec<&String> = script.scenes.iter().zip(&styles).filter(|(s, x)| !s.omitted && x.as_ref() != Some(&style)).map(|(s, _)| &s.id).collect();
    let mut warnings = script.warnings.clone();
    if !not_applied.is_empty() {
        let n = not_applied.len();
        warnings.push(format!("The style settings were not used for {n} scene{}, because you edited or approved {} shots.", if n == 1 { "" } else { "s" }, if n == 1 { "its" } else { "their" }));
    }
    let mut omitted: Vec<Value> = Vec::new();
    let mut scenes: Vec<Row> = Vec::new();
    for (((s, beats), shots), style) in script.scenes.iter().zip(&board.beats).zip(&board.shots).zip(&styles) {
        let covered: HashSet<&str> = shots.iter().flat_map(|s| s.covers.iter().map(String::as_str)).collect();
        for b in beats.iter().filter(|b| !covered.contains(b.id.as_str())) {
            let reason = match b.kind {
                BeatKind::VoiceOver => "Voice-over. Choose what the viewer sees.",
                BeatKind::OffScreen => "Heard but not seen. Choose who listens.",
                BeatKind::Unnamed => "The script does not say who this is. Choose what the viewer sees.",
                BeatKind::Graphic => "Made in editing, not filmed.",
                _ => "No shot covers this.",
            };
            omitted.push(json!({"beat": b.id, "scene": s.id, "line": b.line, "text": b.text, "reason": reason}));
        }
        let told = beats.iter().map(|b| Told { beat: b.id.clone(), line: b.line, text: b.text.clone(), covered: covered.contains(b.id.as_str()) }).collect();
        scenes.push(Row {
            scene: s.id.clone(),
            number: s.number.clone(),
            heading: s.heading.clone(),
            line: s.line,
            setting: s.setting.clone(),
            place: s.place.clone(),
            time: s.time.clone(),
            beats: told,
            shots: shots.len(),
            style: style.clone(),
        });
    }
    match &config["approve"] {
        Value::Null | Value::Bool(false) => {}
        Value::Bool(true) => {
            if !omitted.is_empty() && config["accept_omitted"] != true {
                return Err(format!("{} beats have no shot. Cover them, or accept leaving them out.", omitted.len()));
            }
            approved = true;
            lost.clear();
            board.shots.iter_mut().flatten().for_each(Shot::checked);
        }
        _ => return Err("approve must be true or false".into()),
    }
    let versions = still_needed(versions, board.shots.iter_mut().flatten().chain(&mut orphans));
    let shots: Vec<&Shot> = board.shots.iter().flatten().collect();
    let mut touched: Vec<&String> = board.touched.iter().collect();
    touched.sort();
    let total: usize = board.beats.iter().map(Vec::len).sum();
    save(output, &script)?;
    Ok(json!({"preset": "script-shots", "file": config["file"], "note": crate::NOTE, "style": style, "shots": shots, "scenes": scenes,
        "omitted_beats": omitted, "beats": total, "approved": approved, "approval_lost": lost, "edited_scenes": touched, "orphaned_shots": orphans,
        "orphaned_scenes": orphaned_scenes, "versions": versions, "style_not_applied": not_applied, "corrections": fixes, "unplaced_corrections": found.unplaced, "warnings": warnings, "unsure": script.unsure, "names": script.names}))
}

/// The words of a text in order, whatever the spacing, the capitals and the marks around them.
fn spoken(text: &str) -> Vec<u64> {
    let word = |w: &str| {
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric());
        hash(&[if bare.is_empty() { w } else { bare }])
    };
    plain(text).to_lowercase().split(' ').map(word).collect()
}

/// Texts in scenes, searched without reading them again for each question.
#[derive(Default)]
struct Pages {
    words: Vec<u64>,
    places: HashMap<u64, Vec<usize>>,
    scenes: HashMap<String, std::ops::Range<usize>>,
}

impl Pages {
    fn add<'a>(&mut self, scene: &str, texts: impl Iterator<Item = &'a str>) {
        let start = self.words.len();
        texts.for_each(|t| self.words.extend(spoken(t)));
        (start..self.words.len()).for_each(|i| self.places.entry(self.words[i]).or_default().push(i));
        self.scenes.insert(scene.into(), start..self.words.len());
    }

    /// How often one scene, or the whole script, holds these words in this order.
    fn count(&self, line: &[u64], scene: Option<&str>) -> usize {
        let Some(range) = scene.map_or(Some(0..self.words.len()), |s| self.scenes.get(s).cloned()) else { return 0 };
        let within = |w: &u64| {
            let all = self.places.get(w).map(Vec::as_slice).unwrap_or_default();
            &all[all.partition_point(|i| *i < range.start)..all.partition_point(|i| *i < range.end)]
        };
        // The rarest word points at the few places worth a look.
        let Some((at, places)) = line.iter().map(within).enumerate().min_by_key(|w| w.1.len()) else { return 0 };
        places.iter().filter(|i| **i >= range.start + at && self.words[**i - at..range.end].starts_with(line)).count()
    }
}

/// The new script, indexed once for every version it is measured against.
struct Now<'a> {
    scenes: &'a [Scene],
    at: HashMap<&'a str, usize>,
    beats: &'a [Vec<Beat>],
    /// Beat to scene and text.
    beat: HashMap<&'a str, (usize, &'a str)>,
    /// Beats by their words, scene by scene, and by their element.
    said: HashMap<Vec<u64>, Vec<(usize, Vec<&'a str>)>>,
    parts: HashMap<&'a str, Vec<&'a Beat>>,
    pages: Pages,
}

impl<'a> Now<'a> {
    fn new(scenes: &'a [Scene], beats: &'a [Vec<Beat>]) -> Self {
        let mut n = Now { scenes, at: HashMap::new(), beats, beat: HashMap::new(), said: HashMap::new(), parts: HashMap::new(), pages: Pages::default() };
        for (i, (s, beats)) in scenes.iter().zip(beats).enumerate() {
            n.at.insert(&s.id, i);
            n.pages.add(&s.id, s.elements.iter().filter(|e| e.kind.on_the_page()).map(|e| e.text.as_str()));
            for b in beats {
                n.beat.insert(&b.id, (i, &b.text));
                n.parts.entry(element(&b.id)).or_default().push(b);
                let said = n.said.entry(spoken(&b.text)).or_default();
                match said.last_mut() {
                    Some(x) if x.0 == i => x.1.push(&b.id),
                    _ => said.push((i, vec![&b.id])),
                }
            }
        }
        n
    }

    fn live(&self, scene: &str) -> bool {
        self.at.get(scene).is_some_and(|i| !self.scenes[*i].omitted)
    }
}

/// Where each line of an earlier version is in the new script: still here, moved to a scene,
/// changed, or gone.
struct Lines<'a> {
    now: &'a Now<'a>,
    rows: HashMap<&'a str, &'a Row>,
    was: HashMap<&'a str, &'a str>,
    /// Lines that stand in their scene under a new ID, such as one that was cut and put back.
    back: HashMap<(&'a str, &'a str), &'a str>,
    /// Beats that this version did not have, by element and by words.
    fresh: HashMap<&'a str, Vec<&'a str>>,
    copies: HashMap<Vec<u64>, Vec<usize>>,
    before: Pages,
}

impl<'a> Lines<'a> {
    fn new(now: &'a Now<'a>, rows: &'a [Row]) -> Self {
        let mut l = Lines { now, rows: HashMap::new(), was: HashMap::new(), back: HashMap::new(), fresh: HashMap::new(), copies: HashMap::new(), before: Pages::default() };
        let mut had: HashMap<Vec<u64>, HashMap<&str, usize>> = HashMap::new();
        for r in rows {
            l.rows.insert(&r.scene, r);
            l.before.add(&r.scene, r.beats.iter().map(|b| b.text.as_str()));
            for b in &r.beats {
                l.was.insert(&b.beat, &b.text);
                *had.entry(spoken(&b.text)).or_default().entry(&r.scene).or_default() += 1;
            }
            let Some(i) = now.at.get(r.scene.as_str()) else { continue };
            let old: HashSet<&str> = r.beats.iter().map(|b| b.beat.as_str()).collect();
            let mut new: HashMap<(&str, &str), VecDeque<&str>> = HashMap::new();
            now.beats[*i].iter().filter(|b| !old.contains(b.id.as_str())).for_each(|b| new.entry((reading(&b.id), &b.text)).or_default().push_back(&b.id));
            for b in r.beats.iter().filter(|b| now.beat.get(b.beat.as_str()).is_none_or(|x| x.0 != *i)) {
                if let Some(id) = new.get_mut(&(reading(&b.beat), b.text.as_str())).and_then(VecDeque::pop_front) {
                    l.back.insert((&r.scene, &b.beat), id);
                }
            }
        }
        for b in rows.iter().flat_map(|r| &r.beats) {
            let e = element(&b.beat);
            if !l.fresh.contains_key(e) {
                let new = now.parts.get(e).into_iter().flatten().filter(|b| !l.was.contains_key(b.id.as_str())).map(|b| b.text.as_str()).collect();
                l.fresh.insert(e, new);
            }
        }
        for (words, had) in had {
            // Only a scene that says it more often than before can have received it.
            let got = |(i, beats): &&(usize, Vec<&str>)| beats.len() > had.get(now.scenes[*i].id.as_str()).copied().unwrap_or(0) && beats.iter().any(|b| !l.was.contains_key(b));
            let to = now.said.get(&words).into_iter().flatten().filter(got).map(|x| x.0).collect();
            l.copies.insert(words, to);
        }
        l
    }

    /// The ID that a line of this scene has now, or what became of it.
    fn find(&self, scene: &'a str, beat: &'a str) -> std::result::Result<&'a str, String> {
        let now = self.now;
        let moved = |i: usize, text: &str| Err(format!("This line moved to scene {}: {text}", slate(now.scenes, i)));
        let at = now.beat.get(beat);
        if at.is_some_and(|x| now.scenes[x.0].id == scene) {
            return Ok(beat);
        }
        if let Some(id) = self.back.get(&(scene, beat)) {
            return Ok(id);
        }
        if let Some((i, text)) = at {
            return moved(*i, text);
        }
        let Some(text) = self.was.get(beat) else { return Err("A line of this shot is not in the script".into()) };
        let words = spoken(text);
        let here = now.pages.count(&words, Some(scene));
        let changed = || Err(format!("This line changed or is read differently now: {text}"));
        if here > 0 && here >= self.before.count(&words, Some(scene)) {
            return changed();
        }
        if let Some(i) = self.copies.get(&words).into_iter().flatten().find(|i| now.scenes[**i].id != scene) {
            return moved(*i, text);
        }
        if self.fresh.get(element(beat)).into_iter().flatten().any(|t| matching::alike(t, text) >= 0.4) {
            return changed();
        }
        // The same words may stand somewhere else, and always have.
        Err(if now.pages.count(&words, None) > 0 { format!("This line is gone from its scene: {text}") } else { format!("The script no longer says: {text}") })
    }
}

/// What the new script means for one shot.
struct Judged {
    /// The lines that are still in its scene.
    covers: Vec<String>,
    setting: Vec<String>,
    lines: Vec<String>,
}

/// The shot list and the comparison both ask here, so they give the same answer. A shot is measured
/// against the version in which it was last right, however many versions came after it.
struct History<'a>(Vec<Lines<'a>>);

impl<'a> History<'a> {
    /// The last version is the one the list itself was made for.
    fn new(now: &'a Now<'a>, versions: &'a [Vec<Row>]) -> Self {
        History(versions.iter().map(|v| Lines::new(now, v)).collect())
    }

    fn judge(&self, shot: &Shot, was: &Unchecked) -> Judged {
        let last = self.0.len() - 1;
        let lines = &self.0[was.version.min(last)];
        let mut j = Judged { covers: vec![], setting: vec![], lines: old_mark(shot, was, last).into_iter().collect() };
        if let (Some(r), Some(i)) = (lines.rows.get(shot.scene.as_str()), lines.now.at.get(shot.scene.as_str())) {
            j.setting = setting_changes(r.setting(), lines.now.scenes[*i].setting());
        }
        for c in &was.covers {
            match lines.find(&shot.scene, c) {
                Ok(id) => j.covers.push(id.into()),
                Err(why) => j.lines.push(why),
            }
        }
        j
    }
}

const OLD_MARK: &str = "This shot was marked in an earlier version and has not been checked since";

/// Lists saved before marks were measured again hold only the finished sentence, which may be wrong by now.
fn old_mark(shot: &Shot, was: &Unchecked, last: usize) -> Option<String> {
    (was.version >= last && !shot.needs_check.is_empty() || shot.needs_check.iter().any(|n| n == OLD_MARK)).then(|| OLD_MARK.into())
}

/// Only the versions that a marked shot still needs, and only the parts of them that its lines ask about.
fn still_needed<'s>(versions: Vec<Vec<Row>>, shots: impl Iterator<Item = &'s mut Shot>) -> Vec<Vec<Row>> {
    let mut asked: Vec<Vec<&mut Unchecked>> = versions.iter().map(|_| vec![]).collect();
    let mut scenes: Vec<HashSet<&str>> = versions.iter().map(|_| HashSet::new()).collect();
    let last = versions.len() - 1;
    for s in shots {
        if let Some(u) = &mut s.unchecked {
            let v = u.version.min(last);
            scenes[v].insert(&s.scene);
            asked[v].push(u);
        }
    }
    let mut out = Vec::new();
    for ((mut rows, asked), scenes) in versions.into_iter().zip(asked).zip(scenes).filter(|x| !x.0 .1.is_empty()) {
        let covers: HashSet<&str> = asked.iter().flat_map(|u| &u.covers).map(String::as_str).collect();
        let elements: HashSet<&str> = covers.iter().map(|c| element(c)).collect();
        let words: HashSet<Vec<u64>> = rows.iter().flat_map(|r| &r.beats).filter(|b| covers.contains(b.beat.as_str())).map(|b| spoken(&b.text)).collect();
        for r in rows.iter_mut().filter(|r| !scenes.contains(r.scene.as_str())) {
            r.beats.retain(|b| elements.contains(element(&b.beat)) || words.contains(&spoken(&b.text)));
        }
        rows.retain(|r| !r.beats.is_empty() || scenes.contains(r.scene.as_str()));
        asked.into_iter().for_each(|u| u.version = out.len());
        out.push(rows);
    }
    out
}

/// The element that a beat is part of.
fn element(beat: &str) -> &str {
    beat.rsplit_once('.').map_or(beat, |b| b.0)
}

/// How a beat is read: its words, who says them and whether they are seen, without the count of copies.
fn reading(beat: &str) -> &str {
    let end = beat.rsplit_once('.').map_or(beat, |b| b.1);
    end.split_once('-').map_or(end, |e| e.0)
}

/// Which shots of an existing list a new version touches.
pub(crate) fn affected(list: &Value, new: &Script, fate: &HashMap<&str, (&'static str, Vec<String>)>) -> Result<Vec<Value>> {
    let mut list = read_list(list)?.unwrap_or_default();
    let beats: Vec<Vec<Beat>> = new.scenes.iter().map(|s| beats(s, &[])).collect();
    let last = list.versions.len();
    let mut versions = std::mem::take(&mut list.versions);
    versions.push(list.rows());
    let now = Now::new(&new.scenes, &beats);
    let history = History::new(&now, &versions);
    // Shots that waited for their scene count again once it is back.
    let shots = list.shots.iter().chain(list.orphaned_shots.iter().filter(|s| now.live(&s.scene)));
    Ok(shots
        .map(|s| {
            // The list may be older than the version compared with, so the script itself decides.
            let gone = if !now.at.contains_key(s.scene.as_str()) { Some("removed") } else if !now.live(&s.scene) { Some("omitted") } else { None };
            let (status, mut notes) = fate.get(s.scene.as_str()).cloned().unwrap_or(("added", vec![]));
            let status = gone.unwrap_or(status);
            let (mut setting, mut reasons) = (vec![], vec![format!("Its scene was {status}")]);
            if gone.is_none() {
                let was = s.unchecked.clone().unwrap_or_else(|| Unchecked { version: last, covers: s.covers.clone() });
                let j = history.judge(s, &was);
                (setting, reasons) = (j.setting, j.lines);
                // Its own record of the place and time counts, not that of the version in between.
                notes.retain(|n| !n.starts_with("The "));
                notes.splice(0..0, setting.iter().cloned());
            }
            json!({"shot": s.id, "number": s.number, "scene": s.scene, "scene_status": status, "affected": !reasons.is_empty() || !setting.is_empty(), "reasons": reasons, "scene_notes": notes})
        })
        .collect())
}
