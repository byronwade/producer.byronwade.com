//! What is asked for, and which items answer it. Search, context packs and string-outs share this.
use crate::{read::*, store::{all, flag, key, one, only, sql, texts}, text::{count, real, sealed, tokens, EDGE, JOIN}, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// The settings that choose items, the same in every job that searches.
pub const ASK: [&str; 11] = ["words", "match", "also", "speaker", "recording", "from", "to", "kinds", "place", "used", "order"];

/// What the filters need to know of every item, kept together so a search reads it in one go.
#[derive(Clone, Copy)]
pub struct Spot {
    pub no: i64,
    pub kind: usize,
    pub private: bool,
    pub source: i64,
    pub voice: i64,
    pub start: f64,
    pub stop: f64,
}

const SPOT: usize = 32;

pub fn save_map(db: &Connection) -> Result<()> {
    // The index on items holds all of these, so the texts are not read.
    let mut spots = all(db, "SELECT no,kind,private,source,voice,start,stop FROM items INDEXED BY items_source", [], |r| Ok(Spot {
        no: r.get(0)?, kind: r.get(1)?, private: r.get(2)?, source: r.get(3)?, voice: r.get(4)?, start: r.get(5)?, stop: r.get(6)?,
    }))?;
    spots.sort_unstable_by_key(|s| s.no);
    let mut data = Vec::with_capacity(spots.len() * SPOT);
    for s in spots {
        for n in [s.no as u32, s.kind as u32 | if s.private { 256 } else { 0 }, s.source as u32, s.voice as u32] { data.extend(n.to_le_bytes()) }
        for n in [s.start, s.stop] { data.extend(n.to_le_bytes()) }
    }
    let list = all(db, "SELECT id,parent,source,start,stop,extra->>'at',extra->>'end',extra->>'speed',extra->>'reverse',extra->>'heard',extra->>'seen',ifnull(extra->>'track',''),extra->>'shown'
        FROM items WHERE unit IN (SELECT id FROM docs WHERE kind='edit') AND source>0 AND kind=7 AND extra->>'is'<>'image' ORDER BY parent,extra->>'at',id", [], |r| Ok((Clip {
        id: r.get(0)?, edit: r.get(1)?, source: r.get(2)?, from: r.get(3)?, to: r.get(4)?, at: r.get(5)?, end: r.get(6)?, speed: r.get(7)?, reverse: r.get(8)?, heard: r.get(9)?, seen: r.get(10)?, track: r.get(11)?,
    }, r.get::<_, Option<String>>(12)?)))?;
    // A camera that is on screen for parts of its clip is one entry for its sound and one for each part that is seen.
    let mut clips = Vec::with_capacity(list.len());
    for (c, shown) in list {
        let Some(parts) = shown.and_then(|s| serde_json::from_str::<Vec<[f64; 2]>>(&s).ok()) else { clips.push(c); continue };
        clips.extend(parts.iter().map(|p| c.part(p[0], p[1])));
        if c.heard { clips.push(Clip { seen: false, ..c }) }
    }
    db.execute("UPDATE map SET spots=?,clips=?", rusqlite::params![data, serde_json::to_vec(&clips).map_err(|e| e.to_string())?]).map(|_| ()).map_err(sql)
}

fn load_map(db: &Connection) -> Result<Vec<Spot>> {
    let data: Vec<u8> = one(db, "SELECT spots FROM map", [])?.unwrap_or_default();
    let int = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let real = |b: &[u8]| f64::from_le_bytes(b.try_into().unwrap());
    Ok(data.chunks_exact(SPOT).map(|b| {
        let kind = int(&b[4..8]);
        Spot { no: int(&b[..4]).into(), kind: (kind & 255) as usize, private: kind & 256 > 0, source: int(&b[8..12]).into(), voice: int(&b[12..16]).into(), start: real(&b[16..24]), stop: real(&b[24..]) }
    }).collect())
}

pub struct Source {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub kind: Option<String>,
    pub sound: Option<bool>,
    pub seconds: Option<f64>,
    pub fps: Option<String>,
    pub day: Option<String>,
    pub day_from: Option<String>,
    /// When it was made, if the library knows and the day is the same one.
    pub taken: Option<String>,
    pub time: Option<String>,
}

impl Source {
    /// The day of a recording, and how far to trust it.
    pub fn date(&self) -> Value {
        let Some(day) = &self.day else { return Value::Null };
        let (from, sure) = match self.day_from.as_deref() {
            Some("person") => ("a person", true),
            Some("file") => ("the date of the file, which copying can change", false),
            _ => ("the library, which does not say how it knows", false),
        };
        let mut date = json!({"day": day, "from": from, "sure": sure});
        // The time always comes from the library, whoever gave the day.
        if let Some(time) = &self.time { date["time_in_library"] = json!(time) }
        date
    }
}

/// A clip on a timeline, and the part of its recording that it plays.
#[derive(Clone, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    pub edit: String,
    pub source: i64,
    pub from: f64,
    pub to: f64,
    pub at: f64,
    pub end: f64,
    pub speed: f64,
    pub reverse: bool,
    pub heard: bool,
    pub seen: bool,
    pub track: String,
}

impl Clip {
    /// Where the part of a recording between two moments plays on the timeline, if the clip holds any of it.
    pub fn place(&self, start: f64, stop: f64) -> Option<(f64, f64)> {
        if self.speed == 0. {
            return (start <= self.from && self.from < stop).then_some((self.at, self.end));
        }
        let (a, b) = (start.max(self.from), stop.min(self.to));
        // Under a hundredth of a second is rounding, not use.
        if b - a < 0.01 { return None }
        let (a, b) = ((a - self.from) / self.speed, (b - self.from) / self.speed);
        Some(if self.reverse { (self.end - b, self.end - a) } else { (self.at + a, self.at + b) })
    }

    /// The piece of this clip between two moments of the timeline, seen and not heard.
    fn part(&self, at: f64, end: f64) -> Clip {
        let (a, b) = if self.reverse { (self.end - end, self.end - at) } else { (at - self.at, end - self.at) };
        let (from, to) = (self.from + a * self.speed, self.from + b * self.speed);
        Clip { at, end, from, to, heard: false, seen: true, ..self.clone() }
    }

    /// Whether the clip lets this kind of item be heard or seen.
    pub fn shows(&self, kind: usize) -> bool {
        match kind { LINE => self.heard, SHOT => self.seen, _ => self.heard || self.seen }
    }
}

/// The parts of the index that every search needs.
pub struct Index<'a> {
    pub db: &'a Connection,
    pub sources: HashMap<i64, Source>,
    pub voices: HashMap<i64, (String, Option<String>, String)>,
    /// Where the words of a recording cannot be relied on.
    pub sound: HashMap<i64, Sound>,
    clips: std::cell::OnceCell<HashMap<i64, Vec<Clip>>>,
}

impl<'a> Index<'a> {
    pub fn load(db: &'a Connection) -> Result<Self> {
        let sources = all(db, "SELECT no,id,name,path,kind,sound,seconds,fps,day,day_from,CASE WHEN date(taken,'localtime')=day THEN taken END,CASE WHEN date(taken,'localtime')=day THEN strftime('%H:%M',taken,'localtime') END FROM sources", [], |r| Ok((r.get(0)?, Source {
            id: r.get(1)?, name: r.get(2)?, path: r.get(3)?, kind: r.get(4)?, sound: r.get(5)?, seconds: r.get(6)?, fps: r.get(7)?, day: r.get(8)?, day_from: r.get(9)?, taken: r.get(10)?, time: r.get(11)?,
        })))?.into_iter().collect();
        let voices = all(db, "SELECT no,id,name,letter FROM voices", [], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?.into_iter().collect();
        let sound = all(db, "SELECT source,data FROM docs WHERE kind='transcript' AND data IS NOT NULL", [], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?
            .into_iter().filter_map(|(no, d)| Some((no, serde_json::from_str(&d).ok()?))).collect();
        Ok(Index { db, sources, voices, sound, clips: Default::default() })
    }

    /// Clips by recording, in the order of the timelines.
    pub fn clips(&self) -> Result<&HashMap<i64, Vec<Clip>>> {
        if let Some(c) = self.clips.get() { return Ok(c) }
        let mut by: HashMap<i64, Vec<Clip>> = HashMap::new();
        let data: Vec<u8> = one(self.db, "SELECT clips FROM map", [])?.unwrap_or_default();
        let list: Vec<Clip> = serde_json::from_slice(&data).map_err(|_| "This index is damaged. Delete it and build it again.")?;
        for c in list { by.entry(c.source).or_default().push(c) }
        Ok(self.clips.get_or_init(|| by))
    }

    /// Where this part of a recording is used. Linked picture and sound are one place.
    pub fn places(&self, kind: usize, source: i64, start: f64, stop: f64) -> Result<Vec<Value>> {
        type Place<'c> = (&'c str, f64, f64, Vec<&'c str>, Vec<&'c str>);
        let mut out: Vec<Place> = Vec::new();
        for c in self.clips()?.get(&source).into_iter().flatten().filter(|c| c.shows(kind)) {
            let Some((at, end)) = c.place(start, stop) else { continue };
            match out.iter_mut().find(|p| p.0 == c.edit && (p.1 - at).abs() < 1e-6 && (p.2 - end).abs() < 1e-6) {
                Some(p) => { p.3.push(&c.track); p.4.push(&c.id) }
                None => out.push((&c.edit, at, end, vec![&c.track], vec![&c.id])),
            }
        }
        Ok(out.into_iter().map(|(edit, at, end, tracks, clips)| json!({"edit": edit, "at": crate::round(at), "end": crate::round(end), "tracks": tracks, "clips": clips})).collect())
    }

    pub fn noisy(&self, source: i64, start: f64, stop: f64) -> bool {
        self.sound.get(&source).is_some_and(|s| s.noisy.iter().any(|n| n[0] < stop && n[1] > start))
    }

    pub fn speaker(&self, voice: i64) -> Value {
        self.voices.get(&voice).map_or(Value::Null, |(id, name, letter)| json!({"id": id, "name": name, "letter": letter}))
    }

    /// A recording by its ID, its path, or its file name when only one has it.
    pub fn recording(&self, which: &str) -> Result<i64> {
        if let Some(no) = one(self.db, "SELECT no FROM sources WHERE id=?1 UNION ALL SELECT source FROM aliases WHERE key=?2 LIMIT 1", [which, &key(which)])? { return Ok(no) }
        let same: Vec<_> = self.sources.iter().filter(|s| s.1.name.to_lowercase() == which.to_lowercase()).collect();
        match same[..] {
            [(no, _)] => Ok(*no),
            [] => Err(format!("There is no recording called {} in this index", crate::store::name(which))),
            _ => Err(format!("{} recordings are called {which}. Use the ID of one: {}", same.len(), same.iter().take(5).map(|s| s.1.id.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }
}

/// The line that a phrase can run on into: the next one that the same person may have said. `read::lines` joins the same two.
pub fn following(db: &Connection, unit: &str, voice: i64, start: f64) -> Result<Option<(String, Vec<Word>)>> {
    Ok(all(db, "SELECT id,text,words FROM items WHERE unit=?1 AND start>?2 AND (?3=0 OR voice=?3 OR voice=0) ORDER BY start LIMIT 1", rusqlite::params![unit, start, voice],
        |r| Ok((r.get(0)?, unpack(&r.get::<_, String>(1)?, &r.get::<_, Vec<u8>>(2)?))))?.pop())
}

/// A day as YYYY-MM-DD that is really in the calendar.
pub fn day(db: &Connection, value: &Value) -> Result<String> {
    let bad = "Write a day as year-month-day, such as 2026-03-09";
    let text = value.as_str().filter(|t| t.len() == 10).ok_or(bad)?;
    let same: Option<String> = db.query_row("SELECT date(?,'+0 days')", [text], |r| r.get(0)).map_err(sql)?;
    same.filter(|s| s == text).ok_or_else(|| bad.into())
}

/// The search as the search engine takes it. Everything a person typed is quoted, so nothing in it is a command.
#[derive(Default)]
pub struct Words {
    /// Rows that answer.
    pub find: String,
    /// To mark what matched: words in any form, words between quotes, and alternatives. Empty where there are none.
    pub loose: String,
    pub quoted: String,
    pub others: String,
    /// The typed words as they are spelled.
    pub typed: HashSet<String>,
    exact: Vec<Exact>,
    /// The parts that are not between quotes, with their alternatives.
    free: String,
    any: bool,
}

/// Something between quotes. The search engine finds more than this, so the words themselves are looked at.
struct Exact {
    words: Vec<String>,
    /// Its alternatives, which do as well.
    others: String,
}

fn phrase(tokens: &[String]) -> String {
    let quoted = |t: &[String]| format!("\"{}\"", t.join(" "));
    let mut any = vec![format!("text:{}", quoted(tokens))];
    for i in 1..tokens.len() {
        if i <= EDGE && tokens.len() - i <= EDGE {
            any.push(format!("run:\"{} {JOIN} {}\"", tokens[..i].join(" "), tokens[i..].join(" ")));
        }
    }
    format!("({})", any.join(" OR "))
}

fn words(config: &Value) -> Result<Option<Words>> {
    let text = match &config["words"] {
        Value::Null => return if config["also"].is_null() { Ok(None) } else { Err("also needs words to stand beside".into()) },
        v => v.as_str().filter(|t| t.chars().count() <= 500).ok_or("words must be text of up to 500 letters")?,
    };
    let how = match &config["match"] {
        Value::Null => "all",
        v => v.as_str().filter(|m| ["all", "any", "phrase"].contains(m)).ok_or("match must be all, any or phrase")?,
    };
    // Between quotes is a phrase. The rest is words.
    let marks = |c: char| matches!(c, '"' | '\u{201c}' | '\u{201d}');
    let parts: Vec<(Vec<String>, bool)> = if how == "phrase" { vec![(tokens(text), text.contains(marks))] } else {
        text.split(marks).enumerate().flat_map(|(i, p)| if i % 2 == 1 { vec![(tokens(p), true)] } else { p.split_whitespace().map(|w| (tokens(w), false)).collect() }).collect()
    };
    let (parts, strict): (Vec<Vec<String>>, Vec<bool>) = parts.into_iter().filter(|p| !p.0.is_empty()).unzip();
    if parts.is_empty() { return Err("There are no words to search for in this text".into()) }
    let mut also: HashMap<Vec<String>, Vec<Vec<String>>> = HashMap::new();
    if !config["also"].is_null() {
        for (word, others) in config["also"].as_object().ok_or("also must give each word its alternatives, such as {\"farm\": [\"ranch\"]}")? {
            let word = tokens(word);
            if !parts.contains(&word) { return Err("Each entry in also must be one of the words searched for".into()) }
            also.entry(word).or_default().extend(texts(others, "also")?.iter().map(|o| tokens(o)).filter(|o| !o.is_empty()));
        }
    }
    let typed: Vec<String> = parts.iter().map(|p| phrase(p)).collect();
    let others: Vec<String> = parts.iter().map(|p| also.get(p).into_iter().flatten().map(|o| phrase(o)).collect::<Vec<_>>().join(" OR ")).collect();
    let full: Vec<String> = typed.iter().zip(&others).map(|(own, o)| if o.is_empty() { own.clone() } else { format!("({own} OR {o})") }).collect();
    let free = full.iter().zip(&strict).filter(|p| !*p.1).map(|p| p.0.as_str()).collect::<Vec<_>>().join(" OR ");
    let pick = |quoted: bool| typed.iter().zip(&strict).filter(|t| *t.1 == quoted).map(|t| t.0.as_str()).collect::<Vec<_>>().join(" OR ");
    // The spelling is taken from the text itself, part by part in the same order.
    let spelled: Vec<Vec<String>> = if how == "phrase" { vec![real(text)] } else {
        text.split(marks).enumerate().flat_map(|(i, p)| if i % 2 == 1 { vec![real(p)] } else { p.split_whitespace().map(real).collect() }).filter(|p| !p.is_empty()).collect()
    };
    Ok(Some(Words {
        find: full.join(if how == "any" { " OR " } else { " AND " }), loose: pick(false), quoted: pick(true), others: others.iter().filter(|o| !o.is_empty()).cloned().collect::<Vec<_>>().join(" OR "),
        typed: spelled.concat().into_iter().collect(), any: how == "any", free,
        exact: spelled.into_iter().zip(others).zip(strict).filter(|e| e.1).map(|((words, others), _)| Exact { words, others }).collect(),
    }))
}

/// Tells whether a row that the search engine found holds what stands between quotes, word for word.
struct Check<'a> {
    db: &'a Connection,
    words: &'a Words,
    /// Rows that an "any" search found by a part that is not between quotes.
    loose: HashSet<i64>,
    /// For each part between quotes, the rows that hold it or one of its alternatives.
    inside: Vec<HashSet<i64>>,
}

impl<'a> Check<'a> {
    fn new(db: &'a Connection, words: &'a Words) -> Result<Self> {
        let rows = |q: &str| -> Result<HashSet<i64>> {
            if q.is_empty() { return Ok(HashSet::new()) }
            Ok(all(db, "SELECT rowid FROM fts WHERE fts MATCH ?", [q], |r| r.get(0))?.into_iter().collect())
        };
        Ok(Check { db, words, loose: if words.any && !words.exact.is_empty() { rows(&words.free)? } else { HashSet::new() }, inside: words.exact.iter().map(|e| {
            let own = format!("exact:\"{}\"", sealed(&e.words));
            rows(&if e.others.is_empty() { own } else { format!("{own} OR {}", e.others) })
        }).collect::<Result<_>>()? })
    }

    fn holds(&self, s: &Spot) -> Result<bool> {
        if self.words.exact.is_empty() || self.loose.contains(&s.no) { return Ok(true) }
        for (e, inside) in self.words.exact.iter().zip(&self.inside) {
            let is = inside.contains(&s.no) || self.crosses(s, &e.words)?;
            if is == self.words.any { return Ok(is) }
        }
        Ok(!self.words.any)
    }

    /// Whether the phrase starts in this line and ends in the next.
    fn crosses(&self, s: &Spot, want: &[String]) -> Result<bool> {
        if want.len() < 2 || s.kind != LINE { return Ok(false) }
        let (run, unit, text): (String, String, String) = self.db.prepare_cached("SELECT f.run,i.unit,i.text FROM fts f, items i WHERE f.rowid=?1 AND i.no=?1").and_then(|mut q| q.query_row([s.no], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))).map_err(sql)?;
        if run.is_empty() { return Ok(false) }
        let Some((_, next)) = following(self.db, &unit, s.voice, s.start)? else { return Ok(false) };
        let words: Vec<&str> = text.split(' ').collect();
        let mut both = real(&words[words.len().saturating_sub(EDGE)..].join(" "));
        let edge = both.len();
        both.extend(next.iter().take(EDGE).flat_map(|w| real(&w.text)));
        Ok((0..edge).any(|i| i + want.len() > edge && both[i..].starts_with(want)))
    }
}

pub struct Answer {
    /// The items found, in order.
    pub found: Vec<Spot>,
    pub words: Option<Words>,
    /// Matches with no day, when days were asked for.
    pub undated: usize,
    /// Private notes that match and were not shown.
    pub private: usize,
    /// Lines that match in every other way, but have no known speaker, when one was asked for.
    pub nobody: usize,
    /// Items with words spelled much like the ones between quotes, which were left out.
    pub similar: usize,
    /// Recordings that were searched and have speech with no words.
    pub silent: Vec<i64>,
    pub order: &'static str,
    pub warnings: Vec<String>,
}

impl Answer {
    /// Where a person has to listen, since no search can find anything there.
    pub fn listen(&self, index: &Index) -> Vec<Value> {
        self.silent.iter().map(|no| json!({"recording": {"id": index.sources[no].id, "name": index.sources[no].name}, "parts": index.sound[no].missed})).collect()
    }
}

/// More than this are not ranked, since ranking reads every match.
const RANKED: usize = 20_000;

pub fn ask(index: &Index, config: &Value, kinds: Option<&[usize]>, notes: bool) -> Result<Answer> {
    let db = index.db;
    let words = words(config)?;
    let mut warnings = Vec::new();
    let kinds: Vec<usize> = match (kinds, texts(&config["kinds"], "kinds")?) {
        (Some(k), given) if given.is_empty() => k.to_vec(),
        (None, given) if given.is_empty() => (0..KINDS.len()).collect(),
        (limit, given) => given.iter().map(|g| KINDS.iter().position(|k| k == g).filter(|k| limit.is_none_or(|l| l.contains(k))).ok_or_else(|| format!("There is no kind called {g} here. Use: {}", KINDS.join(", ")))).collect::<Result<_>>()?,
    };
    let speakers = texts(&config["speaker"], "speaker")?;
    let mut voices = HashSet::new();
    for s in &speakers {
        let low = s.to_lowercase();
        let same: Vec<i64> = index.voices.iter().filter(|(_, v)| v.0 == *s || v.1.as_ref().is_some_and(|n| n.to_lowercase() == low)).map(|v| *v.0).collect();
        if same.is_empty() {
            return Err(if s.chars().count() == 1 { format!("Voice {s} is a different person in each recording. Use its full ID, such as src-…:{s}, or give the voice a name.") } else { format!("No voice in this index is called {s}") });
        }
        voices.extend(same);
    }
    if !speakers.is_empty() {
        let unnamed: HashSet<&str> = index.voices.values().filter(|v| v.1.is_none()).filter_map(|v| v.0.split(':').next()).collect();
        if !unnamed.is_empty() { warnings.push(format!("{} recordings have voices with no name yet. The person may speak there too.", unnamed.len())) }
    }
    let recordings: HashSet<i64> = texts(&config["recording"], "recording")?.iter().map(|r| index.recording(r)).collect::<Result<_>>()?;
    let edge = |k: &str| if config[k].is_null() { Ok(None) } else { day(db, &config[k]).map(Some) };
    let (from, to) = (edge("from")?, edge("to")?);
    if from.is_some() && to.is_some() && from > to { return Err("The first day is after the last day".into()) }
    let dated = from.is_some() || to.is_some();
    let place = &config["place"];
    let used = match &config["used"] { Value::Null => None, _ => Some(flag(config, "used")?) };
    // Parts of recordings that the asked piece of the timeline plays.
    let mut inside: HashMap<i64, Vec<&Clip>> = HashMap::new();
    let mut direct = HashSet::new();
    let (mut first, mut last) = (0., 1e9);
    if !place.is_null() {
        only(place, "A place", &["edit", "from", "to"])?;
        first = crate::number(place, "from", 0., 0., 1e9)?;
        last = crate::number(place, "to", 1e9, 0., 1e9)?;
        let edit = match &place["edit"] { Value::Null => None, v => Some(v.as_str().ok_or("edit must be the ID of an edit")?) };
        let known: Vec<String> = all(db, "SELECT id FROM items WHERE kind=6 ORDER BY id", [], |r| r.get(0))?;
        let edit = match edit {
            Some(e) => known.iter().find(|k| *k == e || k.strip_suffix(".main") == Some(e)).ok_or_else(|| format!("There is no edit called {e} in this index"))?,
            None if known.len() == 1 => &known[0],
            None => return Err(format!("Say which edit: {}", known.iter().take(10).cloned().collect::<Vec<_>>().join(", "))),
        };
        for c in index.clips()?.values().flatten().filter(|c| c.edit == *edit && c.at < last && c.end > first) { inside.entry(c.source).or_default().push(c) }
        let here = all(db, "SELECT no FROM items WHERE parent=?1 AND ((kind=7 AND extra->>'at'<?3 AND extra->>'end'>?2) OR (kind=8 AND start>=?2 AND start<?3))", rusqlite::params![edit, first, last], |r| r.get::<_, i64>(0))?;
        direct.extend(here);
    }
    if used.is_some() { index.clips()?; }

    let map = load_map(db)?;
    let mut answer = Answer { found: vec![], undated: 0, private: 0, nobody: 0, similar: 0, silent: vec![], order: "date", warnings, words };
    let check = answer.words.as_ref().map(|w| Check::new(db, w)).transpose()?;
    let mut nobody_in = HashSet::new();
    let (mut found, mut undated, mut private, mut nobody, mut similar) = (vec![], 0, 0, 0, 0);
    let mut keep = |s: &Spot| -> Result<()> {
        if !kinds.contains(&s.kind) && (notes || !s.private) { return Ok(()) }
        let unknown = !speakers.is_empty() && !voices.contains(&s.voice);
        if unknown && (s.kind != LINE || s.voice != 0) || !recordings.is_empty() && !recordings.contains(&s.source) { return Ok(()) }
        if !place.is_null() && !direct.contains(&s.no) {
            let there = matches!(s.kind, LINE | SHOT) && inside.get(&s.source).into_iter().flatten().filter(|c| c.shows(s.kind)).any(|c| c.place(s.start, s.stop).is_some_and(|(a, b)| a < last && b > first));
            if !there { return Ok(()) }
        }
        if let Some(used) = used {
            if !matches!(s.kind, LINE | SHOT | SOURCE | ASSET) { return Ok(()) }
            let whole = !matches!(s.kind, LINE | SHOT);
            let is = index.clips()?.get(&s.source).into_iter().flatten().any(|c| c.shows(s.kind) && (whole || c.place(s.start, s.stop).is_some()));
            if is != used { return Ok(()) }
        }
        let day = index.sources.get(&s.source).and_then(|x| x.day.as_ref());
        if day.is_some_and(|day| from.as_ref().is_some_and(|f| day < f) || to.as_ref().is_some_and(|t| day > t)) { return Ok(()) }
        // Last, since it reads the text.
        let exact = check.as_ref().map_or(Ok(true), |c| c.holds(s))?;
        if s.private && !notes { private += usize::from(exact) }
        else if !exact { similar += 1 }
        else if unknown { nobody += 1; nobody_in.insert(s.source); }
        else if dated && day.is_none() { undated += 1 }
        else { found.push(*s) }
        Ok(())
    };
    match &answer.words {
        None => for s in &map { keep(s)? },
        Some(w) => {
            let mut rows = all(db, "SELECT rowid FROM fts WHERE fts MATCH ?", [&w.find], |r| r.get::<_, i64>(0))?;
            // With both lists in the same order, one pass joins them.
            rows.sort_unstable();
            let mut at = 0;
            for no in rows {
                while at < map.len() && map[at].no < no { at += 1 }
                if let Some(s) = map.get(at).filter(|s| s.no == no) { keep(s)? }
            }
        }
    }
    drop(check);
    (answer.found, answer.undated, answer.private, answer.nobody, answer.similar) = (found, undated, private, nobody, similar);
    let have = |n: usize, one: &'static str, more: &'static str| if n == 1 { one } else { more };
    if nobody > 0 {
        answer.warnings.push(format!("{} in {} {} no known speaker. The person may speak there too.", count(nobody, "matching line"), count(nobody_in.len(), "recording"), have(nobody, "has", "have")));
    }
    if similar > 0 { answer.warnings.push(format!("{} {} words that are only spelled much alike. Search without quotes to see {}.", count(similar, "more match"), have(similar, "has", "have"), have(similar, "it", "them"))) }
    if kinds.contains(&LINE) {
        answer.silent = index.sound.iter().filter(|(no, s)| !s.missed.is_empty() && (recordings.is_empty() || recordings.contains(no)) && (place.is_null() || inside.contains_key(no)))
            .filter(|(no, _)| index.sources.get(no).is_some_and(|x| x.day.as_ref().is_none_or(|d| from.as_ref().is_none_or(|f| d >= f) && to.as_ref().is_none_or(|t| d <= t)))).map(|s| *s.0).collect();
        answer.silent.sort_by_key(|no| (&index.sources[no].name, *no));
        let n = answer.silent.len();
        if n > 0 {
            let names: Vec<&str> = answer.silent.iter().take(3).map(|no| index.sources[no].name.as_str()).collect();
            answer.warnings.push(format!("{} {} speech with no words, which no search can find. Listen there too: {}{}.", count(n, "recording"), have(n, "has", "have"), names.join(", "), if n > 3 { " and others" } else { "" }));
        }
    }
    let best = match config["order"].as_str() {
        None if config["order"].is_null() => false,
        Some("date") => false,
        Some("best") => true,
        _ => return Err("order must be date or best".into()),
    };
    let ranked = match &answer.words {
        Some(w) if best && answer.found.len() <= RANKED => {
            let rank: HashMap<i64, f64> = all(db, "SELECT rowid,bm25(fts) FROM fts WHERE fts MATCH ?", [&w.find], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect();
            answer.found.sort_by(|a, b| rank[&a.no].total_cmp(&rank[&b.no]).then(a.no.cmp(&b.no)));
            answer.order = "best";
            true
        }
        _ => {
            if best { answer.warnings.push("There are too many matches to rank, or no words to rank by, so they are in order of date.".into()) }
            false
        }
    };
    if !ranked {
        // By day, then recording, then time. What has no day comes after what has.
        let mut order: Vec<(&i64, &Source)> = index.sources.iter().collect();
        // A day goes by the clock only when the time of every recording found in it is known.
        let mut days: HashMap<&String, (usize, bool)> = HashMap::new();
        for s in answer.found.iter().map(|s| s.source).collect::<HashSet<_>>().iter().filter_map(|no| index.sources.get(no)) {
            if let Some(day) = &s.day { let d = days.entry(day).or_insert((0, true)); d.0 += 1; d.1 &= s.taken.is_some(); }
        }
        let by_name = |s: &Source| s.day.as_ref().and_then(|d| days.get(d)).is_some_and(|d| !d.1);
        let when = |s: &'_ Source| if by_name(s) { None } else { s.taken.clone() };
        order.sort_by_cached_key(|s| (s.1.day.is_none(), s.1.day.clone(), when(s.1), s.1.name.clone(), s.1.id.clone()));
        let shared = |clock: bool| days.values().filter(|d| d.0 > 1 && d.1 == clock).count();
        if shared(true) > 0 { answer.warnings.push("Recordings of the same day are in the order of the time the library gives them. That can be the time a file was copied, so check it.".into()) }
        if shared(false) > 0 { answer.warnings.push(format!("On {}, the time of some recordings is not known, so recordings of that day are in order of file name.", count(shared(false), "day"))) }
        let place: HashMap<i64, usize> = order.iter().enumerate().map(|(i, s)| (*s.0, i)).collect();
        answer.found.sort_by_cached_key(|s| (place.get(&s.source).copied().unwrap_or(usize::MAX), s.kind, (s.start * 1000.) as i64, s.no));
    }
    Ok(answer)
}
