//! One shape for every script format. Everything knows the exact place it came from.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Heading,
    #[default]
    Action,
    Character,
    Parenthetical,
    Dialogue,
    Lyric,
    Transition,
    Centered,
    Shot,
    Section,
    Synopsis,
    Note,
    PageBreak,
}

impl Kind {
    /// Words the camera or the microphone will meet, as opposed to the writer's own notes.
    pub fn on_the_page(self) -> bool {
        !matches!(self, Kind::Section | Kind::Synopsis | Kind::Note | Kind::PageBreak)
    }
}

/// From this byte of the text onward, the words sit at this line and column of the file.
/// Lines and columns count from 1, and columns count characters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub at: usize,
    pub line: usize,
    pub column: usize,
}

/// Text put together from pieces of the file, for example around bold marks.
#[derive(Clone, Debug, Default)]
pub struct Rich {
    pub text: String,
    pub spans: Vec<Span>,
}

impl Rich {
    pub fn new(text: &str, line: usize, column: usize) -> Self {
        let mut r = Rich::default();
        r.push(text, line, column);
        r
    }

    /// Characters set to NUL were removed from the script but still count as columns.
    pub fn push(&mut self, text: &str, line: usize, column: usize) {
        let (mut line, mut column, mut joined) = (line, column, false);
        for c in text.chars() {
            match c {
                '\0' | '\r' => joined = false,
                _ => {
                    if !joined {
                        self.spans.push(Span { at: self.text.len(), line, column });
                        joined = true;
                    }
                    self.text.push(c);
                }
            }
            column += 1;
            if c == '\n' {
                (line, column, joined) = (line + 1, 1, false);
            }
        }
    }

    pub fn append(&mut self, other: Rich) {
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        let shift = self.text.len();
        self.text += &other.text;
        self.spans.extend(other.spans.into_iter().map(|s| Span { at: s.at + shift, ..s }));
    }

    pub fn trim(mut self) -> Self {
        self.text.truncate(self.text.trim_end().len());
        let cut = self.text.len() - self.text.trim_start().len();
        if cut > 0 {
            if let Some((line, column)) = locate(&self.text, &self.spans, cut) {
                self.spans.retain(|s| s.at > cut);
                self.spans.insert(0, Span { at: cut, line, column });
            }
            self.text.drain(..cut);
            self.spans.iter_mut().for_each(|s| s.at -= cut);
        }
        let len = self.text.len();
        self.spans.retain(|s| s.at < len.max(1));
        self
    }
}

pub fn locate(text: &str, spans: &[Span], at: usize) -> Option<(usize, usize)> {
    let s = spans[..spans.partition_point(|s| s.at <= at)].last()?;
    Some((s.line, s.column + text[s.at..at].chars().count()))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Element {
    pub id: String,
    pub kind: Kind,
    pub text: String,
    pub line: usize,
    pub end_line: usize,
    pub spans: Vec<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// "V.O.", "O.S." and the like, on a character cue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    /// 1 is the left and 2 the right side of dialogue spoken together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dual: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// A scene number, on a heading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
}

impl Element {
    pub fn new(kind: Kind, rich: Rich) -> Self {
        let line = rich.spans.first().map_or(1, |s| s.line);
        let end_line = rich.spans.last().map_or(line, |s| s.line);
        Element { kind, text: rich.text, line, end_line, spans: rich.spans, ..Default::default() }
    }

    pub fn place(&self, at: usize) -> (usize, usize) {
        locate(&self.text, &self.spans, at).unwrap_or((self.line, 1))
    }

    pub fn line_at(&self, at: usize) -> usize {
        self.spans[..self.spans.partition_point(|s| s.at <= at)].last().map_or(self.line, |s| s.line)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    pub number: Option<String>,
    /// Nothing when the script starts without a heading.
    pub heading: Option<String>,
    pub line: usize,
    pub end_line: usize,
    /// INT, EXT or INT/EXT.
    pub setting: Option<String>,
    pub place: Option<String>,
    pub time: Option<String>,
    pub omitted: bool,
    pub speaking: Vec<String>,
    /// Estimated length in eighths of a page.
    pub eighths: usize,
    /// The heading comes first when there is one.
    pub elements: Vec<Element>,
}

impl Scene {
    pub fn setting(&self) -> [&Option<String>; 3] {
        [&self.place, &self.time, &self.setting]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Field {
    pub key: String,
    pub value: String,
    pub line: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Character {
    pub name: String,
    pub scenes: Vec<String>,
    pub speeches: usize,
    pub words: usize,
    pub line: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Script {
    pub format: String,
    pub title_page: Vec<Field>,
    pub scenes: Vec<Scene>,
    pub characters: Vec<Character>,
    pub revisions: Vec<String>,
    pub warnings: Vec<String>,
    /// Names in capitals that could be a person or a place, each with a question.
    #[serde(default)]
    pub unsure: Vec<crate::cues::Unsure>,
    /// What a person answered. Later jobs take it from here.
    #[serde(default)]
    pub names: crate::cues::Answers,
    /// Scenes of earlier versions that are gone, so they can come back as themselves.
    /// Only kept in script.json.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired: Vec<Scene>,
}

/// FNV-1a: small, and the same on every machine and Rust version, so saved IDs stay valid.
pub fn hash(parts: &[&str]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in parts.iter().flat_map(|p| p.bytes().chain([0x1f])) {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    h
}

pub fn short_id(prefix: &str, parts: &[&str]) -> String {
    format!("{prefix}{:010x}", hash(parts) >> 24)
}

pub fn unique(mut id: String, used: &mut HashSet<String>) -> String {
    let (base, mut n) = (id.clone(), 2);
    while !used.insert(id.clone()) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Same words, whatever the spacing or quote style.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            c => c,
        }));
    }
    out
}

/// Any of these makes a part of a heading a time.
const TIMES: &str = " DAY NIGHT MORNING AFTERNOON EVENING DAWN DUSK NOON MIDDAY MIDNIGHT SUNRISE SUNSET TWILIGHT DAYBREAK NIGHTFALL LATER EARLIER CONTINUOUS CONT SAME \
MOMENTS HOUR FLASHBACK PRESENT ";
/// These may stand beside one. Any other word, as in "NEXT ROOM" or "MORNING ROOM", makes it a place.
const BESIDE: &str = " DAYS NIGHTS TIME MAGIC GOLDEN BLUE LATE EARLY THAT NEXT THE A AN FEW MINUTES HOURS SECONDS WEEKS MONTHS YEARS WEEK MONTH YEAR MINUTE SECOND PRE POST MID \
AM PM AT AFTER BEFORE TO AND OR OF FOR FIRST LAST LIGHT FOLLOWING ONE TWO THREE FOUR FIVE SIX SEVEN EIGHT NINE TEN TWENTY THIRTY \
MONDAY TUESDAY WEDNESDAY THURSDAY FRIDAY SATURDAY SUNDAY RAIN RAINING RAINY SNOW SNOWING STORM STORMY FOG FOGGY SUNNY OVERCAST ";

pub fn is_time(part: &str) -> bool {
    let part = part.to_uppercase();
    // "DAY (FLASHBACK)", "NIGHT, HEAVY WIND": what follows only adds to it.
    let bare = part.split(['(', ',']).next().unwrap_or("").trim();
    let known = |list: &str, w: &str| list.contains(&format!(" {w} "));
    let words: Vec<&str> = bare.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let clock = |w: &&str| w.len() > 2 && matches!(w.trim_start_matches(|c: char| c.is_ascii_digit()), "AM" | "PM");
    bare.ends_with(" LATER")
        || (words.iter().any(|w| known(TIMES, w) || clock(w)) || words.len() > 1 && matches!(words[words.len() - 1], "AM" | "PM")) && words.iter().all(|w| known(TIMES, w) || known(BESIDE, w) || w.starts_with(|c: char| c.is_ascii_digit()))
}

/// A heading with one kind of dash between its parts.
pub fn heading_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut c = text.chars().peekable();
    while let Some(x) = c.next() {
        let dashes = x == '-' && c.peek() == Some(&'-');
        while dashes && c.next_if_eq(&'-').is_some() {}
        if dashes || x == '\u{2014}' { out += " - " } else { out.push(x) }
    }
    plain(&out)
}

/// Whether a line opens a scene, and how long the INT or EXT part is.
pub fn slug(text: &str) -> Option<(&'static str, usize)> {
    let t = text.as_bytes();
    for (word, setting) in [
        ("INT./EXT", "INT/EXT"), ("EXT./INT", "INT/EXT"), ("INT/EXT", "INT/EXT"), ("EXT/INT", "INT/EXT"), ("I./E", "INT/EXT"), ("I/E", "INT/EXT"),
        ("INTERIOR", "INT"), ("EXTERIOR", "EXT"), ("INT", "INT"), ("EXT", "EXT"), ("EST", "EXT"),
    ] {
        let n = word.len();
        if t.len() > n && t[..n].eq_ignore_ascii_case(word.as_bytes()) && matches!(t[n], b'.' | b' ' | b':' | b'-') {
            let rest = text[n..].trim_start_matches(['.', ' ', ':', '-']);
            // "INT. / EXT. CAR"
            if let Some((_, k)) = rest.strip_prefix('/').and_then(|r| slug(r.trim_start()).map(|(s, k)| (s, r.len() - r.trim_start().len() + k + 1))) {
                return Some(("INT/EXT", text.len() - rest.len() + k));
            }
            return (!rest.is_empty()).then_some((setting, text.len() - rest.len()));
        }
    }
    None
}

fn read_heading(scene: &mut Scene) {
    let Some(text) = scene.heading.as_deref().map(heading_words) else { return };
    let upper = text.to_uppercase();
    scene.omitted = upper.trim_end_matches('.') == "OMITTED" || upper.trim_end_matches('.') == "OMIT";
    if scene.omitted {
        return;
    }
    let (setting, skip) = slug(&text).map_or((None, 0), |(s, n)| (Some(s.to_string()), n));
    let mut parts: Vec<&str> = text[skip..].split(" - ").map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() > 1 && setting.is_some() {
        if let Some(i) = parts.iter().skip(1).position(|p| is_time(p)).map(|i| i + 1) {
            scene.time = Some(parts.split_off(i).join(" - ").to_uppercase());
        }
    }
    scene.setting = setting;
    scene.place = Some(parts.join(" - ")).filter(|p| !p.is_empty());
}

fn wrapped(text: &str, width: usize) -> usize {
    text.lines().map(|l| l.chars().count().div_ceil(width).max(1)).sum()
}

/// Rows on a standard 55-row page, blank rows included.
fn rows(e: &Element) -> usize {
    match e.kind {
        Kind::Heading => 2 + wrapped(&e.text, 60),
        Kind::Character => 2,
        Kind::Dialogue | Kind::Lyric => wrapped(&e.text, 35),
        Kind::Parenthetical => wrapped(&e.text, 25),
        k if k.on_the_page() => 1 + wrapped(&e.text, 60),
        _ => 0,
    }
}

/// Group elements into scenes, name the speakers and give everything an ID.
pub fn assemble(format: &str, title_page: Vec<Field>, elements: Vec<Element>, warnings: Vec<String>) -> Script {
    let mut scenes: Vec<Scene> = Vec::new();
    let mut waiting: Vec<Element> = Vec::new();
    for e in elements {
        if e.kind == Kind::Heading {
            // An opening "FADE IN:" belongs to the first scene, not to a scene of its own.
            let mut scene = Scene { number: e.number.clone(), heading: Some(e.text.clone()), line: e.line, ..Default::default() };
            scene.elements.push(e);
            scene.elements.append(&mut waiting);
            scenes.push(scene);
        } else if let Some(scene) = scenes.last_mut() {
            scene.elements.push(e);
        } else if matches!(e.kind, Kind::Action | Kind::Character | Kind::Dialogue | Kind::Shot) {
            waiting.push(e);
            let line = waiting[0].line;
            scenes.push(Scene { line, elements: std::mem::take(&mut waiting), ..Default::default() });
        } else {
            waiting.push(e);
        }
    }
    if !waiting.is_empty() {
        scenes.push(Scene { line: waiting[0].line, elements: waiting, ..Default::default() });
    }
    let mut script = Script { format: format.into(), title_page, scenes, warnings, ..Default::default() };
    if script.scenes.iter().all(|s| s.heading.is_none()) {
        script.warnings.push("No scene headings were found, so the script is one scene.".into());
    }
    let mut used = HashSet::new();
    let mut seen: HashMap<u64, usize> = HashMap::new();
    let mut mint = |prefix: &str, a: &str, b: &str| {
        let n = seen.entry(hash(&[prefix, a, b])).or_default();
        *n += 1;
        unique(short_id(prefix, &[a, b, &n.to_string()]), &mut used)
    };
    for s in &mut script.scenes {
        read_heading(s);
        s.id = mint("s", "scene", &s.heading.as_deref().map(|h| plain(h).to_uppercase()).unwrap_or_default());
        s.end_line = s.elements.iter().map(|e| e.end_line).max().unwrap_or(s.line);
        s.eighths = (s.elements.iter().map(rows).sum::<usize>() * 8).div_ceil(55).max(1);
        for e in &mut s.elements {
            e.id = mint("e", &format!("{:?}", e.kind), &plain(&e.text));
        }
    }
    summarize(&mut script);
    script
}

/// What changed about where and when a scene plays.
pub fn setting_changes(old: [&Option<String>; 3], new: [&Option<String>; 3]) -> Vec<String> {
    let mut out = Vec::new();
    for ((name, x), y) in ["place", "time", "interior or exterior"].iter().zip(old).zip(new) {
        if x.as_deref().map(str::to_uppercase) != y.as_deref().map(str::to_uppercase) {
            out.push(format!("The {name} changed from {} to {}", x.as_deref().unwrap_or("nothing"), y.as_deref().unwrap_or("nothing")));
        }
    }
    out
}

/// Speakers and revision names, one spelling for each person.
pub fn summarize(script: &mut Script) {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut people: Vec<Character> = Vec::new();
    let mut revisions: Vec<String> = Vec::new();
    for s in &mut script.scenes {
        s.speaking.clear();
        for e in &mut s.elements {
            if let Some(r) = &e.revision {
                if !revisions.contains(r) {
                    revisions.push(r.clone());
                }
            }
            let Some(name) = &e.speaker else { continue };
            let i = *index.entry(plain(name).to_uppercase()).or_insert_with(|| {
                people.push(Character { name: name.clone(), scenes: vec![], speeches: 0, words: 0, line: e.line });
                people.len() - 1
            });
            let p = &mut people[i];
            e.speaker = Some(p.name.clone());
            p.speeches += (e.kind == Kind::Character) as usize;
            if matches!(e.kind, Kind::Dialogue | Kind::Lyric) {
                p.words += e.text.split_whitespace().count();
            }
            if p.scenes.last() != Some(&s.id) {
                p.scenes.push(s.id.clone());
                s.speaking.push(p.name.clone());
            }
        }
    }
    script.characters = people;
    script.revisions = revisions;
}

/// Whether a scene still holds these words, however its lines are read.
pub fn holds(scene: &Scene, words: &str) -> bool {
    let bare = |t: &str| plain(t).chars().filter(|c| !c.is_whitespace() && *c != ':').collect::<String>();
    scene.elements.iter().map(|e| bare(&e.text)).collect::<String>().contains(&bare(words))
}

/// "MARA (V.O.)" is Mara, heard as a voice-over.
pub fn cue(text: &str) -> (String, Option<String>) {
    let (mut name, mut extension, mut depth) = (String::new(), String::new(), 0);
    for c in text.trim_end().trim_end_matches('^').chars() {
        match c {
            '(' => {
                depth += 1;
                if !extension.is_empty() {
                    extension.push_str(", ");
                }
            }
            ')' => depth -= (depth > 0) as i32,
            c if depth > 0 => extension.push(c),
            c => name.push(c),
        }
    }
    // "OTTO:" on a line of its own is the same person as "OTTO".
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches([' ', ':']).to_string();
    (name, Some(extension.trim().to_uppercase()).filter(|e| !e.is_empty()))
}
