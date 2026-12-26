//! What the other engines and the app leave behind, read as plain JSON. Nothing here changes a file.
use crate::{store::{name, short}, text, Result};
use serde::Deserialize;
use serde_json::{json, Value};

pub const KINDS: [&str; 10] = ["line", "script_line", "scene", "shot", "source", "asset", "edit", "clip", "marker", "note"];
pub const LINE: usize = 0;
pub const SCRIPT_LINE: usize = 1;
pub const SCENE: usize = 2;
pub const SHOT: usize = 3;
pub const SOURCE: usize = 4;
pub const ASSET: usize = 5;
pub const EDIT: usize = 6;
pub const CLIP: usize = 7;
pub const MARKER: usize = 8;
pub const NOTE: usize = 9;

/// A pause this long, in milliseconds, ends a line of speech that has no full stops. A phrase does not run over it either.
const PAUSE: u32 = 2000;
/// A sentence is kept whole over a pause of up to this.
const LONG_PAUSE: u32 = 10_000;
/// The most words in a line, without full stops and with them.
const LONGEST: [usize; 2] = [60, 200];
/// Up to this many words of another voice, such as "Mm-hm", do not end the line they are said over.
const INTERJECTION: usize = 4;
/// A word this close to a turn, in seconds, still belongs to it. The same as in media-speakers.
const NEAR: f64 = 0.4;
/// Turns at least this uncertain should be checked. The same as in media-speakers.
const UNSURE: f64 = 0.3;

/// One entry of the index before it is saved.
#[derive(Default)]
pub struct Row {
    /// None for lines and shots, whose files give them no ID. They get one that later versions keep.
    pub id: Option<String>,
    pub kind: usize,
    pub parent: Option<String>,
    pub source: i64,
    pub start: f64,
    pub stop: f64,
    pub voice: i64,
    pub private: bool,
    pub text: String,
    /// The end of this line and the start of the next, for phrases that cross.
    pub run: String,
    pub extra: Value,
    pub words: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// Milliseconds.
    pub start: u32,
    pub end: u32,
    /// The start or end is probably wrong.
    pub doubt: bool,
    /// The speech engine ended a phrase here.
    pub last: bool,
}

const MARK: u32 = 1 << 31;

pub fn pack(words: &[Word]) -> Vec<u8> {
    words.iter().flat_map(|w| [w.start | if w.doubt { MARK } else { 0 }, w.end | if w.last { MARK } else { 0 }]).flat_map(u32::to_le_bytes).collect()
}

pub fn unpack(text: &str, times: &[u8]) -> Vec<Word> {
    let number = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    text.split(' ').zip(times.chunks_exact(8)).map(|(t, b)| {
        let (start, end) = (number(&b[..4]), number(&b[4..]));
        Word { text: t.into(), start: start & !MARK, end: end & !MARK, doubt: start & MARK > 0, last: end & MARK > 0 }
    }).collect()
}

#[derive(Deserialize)]
struct RawWord {
    text: String,
    start: f64,
    end: f64,
}

fn words(raw: Vec<RawWord>) -> Result<Vec<Word>> {
    let mut out = Vec::with_capacity(raw.len());
    for w in raw {
        if !(w.start >= 0. && w.end >= w.start && w.end < 2e6) {
            return Err("Some word times in this file are damaged".into());
        }
        // A space inside a word would be taken for two words.
        let text = w.text.split_whitespace().collect::<Vec<_>>().join("\u{a0}");
        out.push(Word { text, start: (w.start * 1000.).round() as u32, end: (w.end * 1000.).round() as u32, doubt: false, last: false });
    }
    Ok(out)
}

pub struct Transcript {
    pub source: String,
    pub seconds: f64,
    /// The frame rate, or None for a recording with no picture.
    pub video: Option<[u32; 2]>,
    pub words: Vec<Word>,
    pub sound: Sound,
}

/// Where the words of a transcript cannot be relied on, in seconds.
#[derive(Default, Deserialize, serde::Serialize)]
pub struct Sound {
    /// Sound like speech that has no words.
    pub missed: Vec<[f64; 2]>,
    /// The background is nearly as loud as the voice.
    pub noisy: Vec<[f64; 2]>,
}

pub fn transcript(data: &[u8]) -> Result<Transcript> {
    #[derive(Deserialize)]
    struct Clock { rate: [u32; 2] }
    #[derive(Deserialize)]
    struct Segment { words: [usize; 2] }
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        source: String,
        #[serde(default)]
        duration: f64,
        video: Option<Clock>,
        #[serde(default)]
        segments: Vec<Segment>,
        words: Vec<RawWord>,
        #[serde(default)]
        uncertain_times: Vec<usize>,
        #[serde(default)]
        missed: Vec<[f64; 2]>,
        #[serde(default)]
        noisy: Vec<[f64; 2]>,
    }
    let raw: Raw = serde_json::from_slice(data).map_err(|_| "This file is not a LogicCut transcript")?;
    let mut words = words(raw.words)?;
    for i in raw.uncertain_times {
        if let Some(w) = words.get_mut(i) { w.doubt = true }
    }
    for s in raw.segments {
        if let Some(w) = s.words[1].checked_sub(1).and_then(|i| words.get_mut(i)) { w.last = true }
    }
    finish(&mut words);
    Ok(Transcript { source: raw.source, seconds: raw.duration, video: raw.video.map(|c| c.rate), words, sound: Sound { missed: raw.missed, noisy: raw.noisy } })
}

/// Empty words say nothing, but may end a phrase. Speech is kept in order of time.
fn finish(words: &mut Vec<Word>) {
    for i in 1..words.len() {
        if words[i].text.is_empty() && words[i].last { words[i - 1].last = true }
    }
    words.retain(|w| !w.text.is_empty());
    words.sort_by_key(|w| w.start);
    // No two start together, so the order of what was said holds however the words are read back.
    for i in 1..words.len() {
        let least = words[i - 1].start + 1;
        let w = &mut words[i];
        w.start = w.start.max(least);
        w.end = w.end.max(w.start);
    }
}

#[derive(Clone, Deserialize, serde::Serialize)]
pub struct Turn {
    pub speaker: String,
    pub start: f64,
    pub end: f64,
    pub unsure: bool,
}

pub struct Speakers {
    pub source: String,
    pub project: String,
    pub analysis: String,
    pub revision: u64,
    pub names: Vec<(String, Option<String>)>,
    pub turns: Vec<Turn>,
    pub words: Vec<Word>,
}

pub fn speakers(data: &[u8]) -> Result<Speakers> {
    let bad = || "This is not a speakers file this version can read".to_string();
    let mut v: Value = serde_json::from_slice(data).map_err(|_| bad())?;
    if v["format"] != "logiccut-speakers-1" { return Err(bad()) }
    let own = |v: &Value| v.as_str().map(str::to_string).ok_or_else(bad);
    let names: Vec<(String, Option<String>)> = v["speakers"].as_array().ok_or_else(bad)?.iter()
        .map(|s| Ok((own(&s["id"])?, s["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)))).collect::<Result<_>>()?;
    // A person's own decision stands even where the program found the whole recording hard.
    let poor = v["reliability"]["level"] == "poor";
    let turns = v["turns"].as_array().ok_or_else(bad)?.iter().map(|t| {
        let (start, end) = t["start"].as_f64().zip(t["end"].as_f64()).filter(|(a, b)| 0. <= *a && a < b).ok_or_else(bad)?;
        let speaker = own(&t["speaker"])?;
        if !names.iter().any(|n| n.0 == speaker) { return Err(bad()) }
        let unsure = t["by"] != "person" && (poor || t["uncertainty"].as_f64().is_none_or(|u| u >= UNSURE));
        Ok(Turn { speaker, start, end, unsure })
    }).collect::<Result<_>>()?;
    let mut words = words(serde_json::from_value(v["words"].take()).map_err(|_| bad())?)?;
    finish(&mut words);
    Ok(Speakers { source: own(&v["source"])?, project: own(&v["project"])?, analysis: own(&v["analysis"])?, revision: v["revision"].as_u64().unwrap_or(0), names, turns, words })
}

/// Who says each word, as a place in `turns`, and whether that is doubtful.
fn who(words: &[Word], turns: &mut [Turn]) -> Vec<(Option<usize>, bool)> {
    turns.sort_by(|a, b| a.start.total_cmp(&b.start));
    let longest = turns.iter().map(|t| t.end - t.start).fold(0., f64::max);
    words.iter().map(|w| {
        let from = f64::from(w.start) / 1000.;
        let to = (f64::from(w.end) / 1000.).max(from + 0.02);
        let first = turns.partition_point(|t| t.start < from - longest - NEAR);
        let mut near: Vec<(f64, usize)> = turns[first..].iter().take_while(|t| t.start < to + NEAR).enumerate()
            .map(|(i, t)| (t.end.min(to) - t.start.max(from), first + i)).filter(|n| n.0 > -NEAR).collect();
        let length = |i: usize| turns[i].end - turns[i].start;
        near.sort_by(|a, b| b.0.total_cmp(&a.0).then(length(a.1).total_cmp(&length(b.1))));
        let Some(&(cover, best)) = near.first() else { return (None, false) };
        let rival = near.iter().filter(|n| turns[n.1].speaker != turns[best].speaker).map(|n| n.0).fold(0., f64::max);
        (Some(best), turns[best].unsure || cover <= 0. || rival >= cover * 0.5)
    }).collect()
}

/// "Dr." and "J." do not end a sentence.
pub fn ends(word: &str) -> bool {
    let word = word.trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}']);
    let Some(bare) = word.strip_suffix('.') else { return word.ends_with(['!', '?', '\u{3002}', '\u{ff01}', '\u{ff1f}', '\u{2026}']) };
    let low = bare.to_lowercase();
    !(["mr", "mrs", "ms", "dr", "st", "lt", "sgt", "capt", "prof", "vs", "jr", "sr"].contains(&low.as_str()) || bare.chars().count() == 1 && bare.chars().all(char::is_alphabetic) && bare != "I")
}

/// Cut speech into lines: whole sentences where the transcript has them, else the engine's phrases, and never more
/// than one voice. A few words of someone else do not end a line, and are named in it. `voice` gives the number of a
/// speaker's letter. A line that is still not whole says so in `extra`.
pub fn lines(source: i64, words: &[Word], turns: &mut [Turn], voice: impl Fn(&str) -> i64) -> Vec<Row> {
    let mut says: Vec<(i64, bool)> = who(words, turns).into_iter().map(|(t, unsure)| (t.map_or(0, |t| voice(&turns[t].speaker)), unsure)).collect();
    let gap = |a: usize, b: usize| words[b].start.saturating_sub(words[a].end);
    // Words of nobody, inside what one person says, are taken in and marked. Left out, they could turn a quote around.
    let mut i = 1;
    while i < words.len() {
        let to = i + says[i..].iter().take_while(|s| s.0 == 0).count();
        if to > i && to < words.len() && says[to].0 == says[i - 1].0 && gap(i - 1, to) <= PAUSE {
            let own = says[to].0;
            says[i..to].fill((own, true));
        }
        i = to.max(i + 1);
    }
    let sentences = words.iter().filter(|w| ends(&w.text)).count() * 60 > words.len();
    let (pause, longest) = if sentences { (LONG_PAUSE, LONGEST[1]) } else { (PAUSE, LONGEST[0]) };
    let mut taken = vec![false; words.len()];
    let mut parts: Vec<(Vec<usize>, Vec<&str>)> = Vec::new();
    for i in 0..words.len() {
        if taken[i] { continue }
        let (voice, mut part, mut over) = (says[i].0, vec![i], vec![]);
        while part.len() < longest {
            let last = part[part.len() - 1];
            if if sentences { ends(&words[last].text) } else { words[last].last } { break }
            let Some(next) = (last + 1..words.len()).take(INTERJECTION + 1).find(|j| says[*j].0 == voice) else { break };
            let between = last + 1..next;
            let goes_on = if between.is_empty() { gap(last, next) <= pause } else { voice != 0 && says[between.clone()].iter().all(|s| s.0 != 0) && gap(last, next) <= PAUSE };
            if !goes_on { break }
            over.extend(words[between].iter().map(|w| w.text.as_str()));
            part.push(next);
        }
        for w in &part { taken[*w] = true }
        parts.push((part, over));
    }
    let text = |p: &[usize]| p.iter().map(|i| words[*i].text.as_str()).collect::<Vec<_>>();
    let fits = |a: i64, b: i64| a == b || a == 0 || b == 0;
    let mut last_of: std::collections::HashMap<i64, usize> = Default::default();
    let mut out: Vec<Row> = Vec::with_capacity(parts.len());
    for (n, (part, over)) in parts.iter().enumerate() {
        let (first, last, voice) = (part[0], part[part.len() - 1], says[part[0]].0);
        // Only what one person may have said in one go can hold a phrase that crosses. `query::following` finds the same line.
        let run = parts[n + 1..].iter().take_while(|p| gap(last, p.0[0]) <= PAUSE).find(|p| fits(voice, says[p.0[0]].0)).map(|(next, _)| {
            let tail = text(&part[part.len().saturating_sub(text::EDGE)..]);
            text::flat_words(tail.into_iter().chain([text::JOIN]).chain(text(&next[..next.len().min(text::EDGE)])))
        }).unwrap_or_default();
        let before = if voice == 0 { n.checked_sub(1) } else { last_of.get(&voice).max(last_of.get(&0)).copied() }.map(|p| parts[p].0[parts[p].0.len() - 1]);
        last_of.insert(voice, n);
        let mut extra = serde_json::Map::new();
        if part.iter().any(|i| says[*i].1) { extra.insert("voice_unsure".into(), json!(true)); }
        if !over.is_empty() { extra.insert("over".into(), json!(over.join(" "))); }
        if !sentences { extra.insert("no_stops".into(), json!(true)); }
        if sentences && (words[first].text.starts_with(char::is_lowercase) || before.is_some_and(|b| gap(b, first) <= LONG_PAUSE && !ends(&words[b].text))) { extra.insert("mid_start".into(), json!(true)); }
        if sentences && !ends(&words[last].text) { extra.insert("mid_end".into(), json!(true)); }
        let own: Vec<Word> = part.iter().map(|i| words[*i].clone()).collect();
        out.push(Row {
            kind: LINE, source, voice, run,
            start: f64::from(own[0].start) / 1000., stop: f64::from(own.iter().map(|w| w.end).max().unwrap()) / 1000.,
            text: text(part).join(" "), extra: if extra.is_empty() { Value::Null } else { extra.into() }, words: pack(&own), ..Row::default()
        });
    }
    out
}

pub fn shots(v: &Value, source: i64) -> Result<Vec<Row>> {
    let bad = "This shot list cannot be read";
    let doubtful: Vec<f64> = v["boundaries"].as_array().into_iter().flatten().filter(|b| b["sure"] == false && b["by"] != "person").filter_map(|b| b["time"].as_f64()).collect();
    v["shots"].as_array().ok_or(bad)?.iter().map(|s| {
        let (start, stop) = s["start"].as_f64().zip(s["end"].as_f64()).filter(|(a, b)| 0. <= *a && a < b).ok_or(bad)?;
        let unsure = doubtful.iter().any(|t| *t == start || *t == stop);
        Ok(Row { kind: SHOT, source, start, stop, extra: if unsure { json!({"edges_unsure": true}) } else { Value::Null }, ..Row::default() })
    }).collect()
}

/// Scenes and lines. The writer's own notes, sections and synopses are kept apart as private.
pub fn script(v: &Value, doc: &str, mut voice: impl FnMut(&str) -> Result<i64>) -> Result<Vec<Row>> {
    let bad = "This script result cannot be read";
    let mut out = Vec::new();
    for s in v["scenes"].as_array().ok_or(bad)? {
        let id = format!("{doc}.{}", s["id"].as_str().ok_or(bad)?);
        let at = |v: &Value| v.as_f64().unwrap_or(0.);
        out.push(Row {
            id: Some(id.clone()), kind: SCENE, start: at(&s["line"]), stop: at(&s["end_line"]), text: s["heading"].as_str().unwrap_or_default().into(),
            extra: json!({"number": s["number"], "place": s["place"], "time": s["time"], "setting": s["setting"], "omitted": s["omitted"]}), ..Row::default()
        });
        for e in s["elements"].as_array().ok_or(bad)? {
            let kind = e["kind"].as_str().ok_or(bad)?;
            let text = e["text"].as_str().ok_or(bad)?;
            let private = matches!(kind, "note" | "section" | "synopsis");
            if matches!(kind, "heading" | "character" | "page_break") || text.trim().is_empty() { continue }
            out.push(Row {
                id: Some(format!("{doc}.{}", e["id"].as_str().ok_or(bad)?)), kind: if private { NOTE } else { SCRIPT_LINE }, parent: Some(id.clone()), private,
                start: at(&e["line"]), stop: at(&e["end_line"]), voice: e["speaker"].as_str().filter(|_| !private).map(&mut voice).transpose()?.unwrap_or(0),
                text: text.split_whitespace().collect::<Vec<_>>().join(" "), extra: json!({"element": kind}), ..Row::default()
            });
        }
    }
    Ok(out)
}

/// One timeline: its media, and its rows except for the source numbers, which `source` looks up.
pub struct Edit<'a> {
    pub id: String,
    pub data: &'a Value,
}

/// The timelines in a file of the app, or one from the assembly engine.
pub fn edits<'a>(v: &'a Value, doc: &str) -> Result<Vec<Edit<'a>>> {
    let bad = "Studio's index cannot read this edit";
    match v["format"].as_str() {
        Some("logiccut.movie/1") => Ok(vec![Edit { id: format!("{doc}.main"), data: v }]),
        Some("logiccut.edits/1") => v["items"].as_array().ok_or(bad)?.iter()
            .map(|i| Ok(Edit { id: format!("{doc}.{}", i["id"].as_str().filter(|i| plain_id(i)).ok_or(bad)?), data: &i["data"] })).collect(),
        // Only the movie. The scenes, devices and other rooms of a production are not about its story.
        Some("logiccut-production/1") => if v["edit"]["movie"].is_object() { edits(&v["edit"]["movie"], doc) } else { Ok(vec![]) },
        None if v["fps"].is_array() && v["clips"].is_array() => Ok(vec![Edit { id: format!("{doc}.main"), data: v }]),
        _ => Err(bad.into()),
    }
}

pub fn plain_id(id: &str) -> bool {
    (1..=96).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn rate(v: &Value) -> Option<[u32; 2]> {
    let (n, d) = match v {
        Value::Array(a) => (a.first()?.as_u64()?, a.get(1)?.as_u64()?),
        Value::String(s) => { let (n, d) = s.split_once('/').unwrap_or((s, "1")); (n.parse().ok()?, d.parse().ok()?) }
        v => {
            // 29.97 and the like come from a whole number of thousandths.
            let f = v.as_f64()?;
            if (f - f.round()).abs() < 1e-6 { (f.round() as u64, 1) } else if (f * 1.001 - (f * 1.001).round()).abs() < 2e-3 { ((f * 1.001).round() as u64 * 1000, 1001) } else { return None }
        }
    };
    (n > 0 && d > 0 && n < 1 << 31 && d < 1 << 31).then_some([n as u32, d as u32])
}

/// Several cameras on one timeline, of which one is seen at a time.
struct Angles<'a> {
    tracks: Vec<&'a str>,
    master: Option<&'a str>,
    cuts: Vec<(u64, &'a str)>,
}

fn angles(v: &Value) -> Result<Option<Angles<'_>>> {
    if v.is_null() { return Ok(None) }
    let bad = "The camera angles of this edit cannot be read";
    let tracks = v["tracks"].as_array().ok_or(bad)?.iter().map(|t| t.as_str().ok_or(bad)).collect::<std::result::Result<_, _>>()?;
    let mut cuts = v["cuts"].as_array().ok_or(bad)?.iter().map(|c| c["at"].as_u64().zip(c["track"].as_str()).ok_or(bad)).collect::<std::result::Result<Vec<_>, _>>()?;
    cuts.sort_by_key(|c| c.0);
    if cuts.first().is_none_or(|c| c.0 != 0) { return Err(bad.into()) }
    Ok(Some(Angles { tracks, master: v["master"].as_str(), cuts }))
}

impl Angles<'_> {
    /// The frames between two moments at which this camera is the one that is seen.
    fn shown(&self, track: &str, from: u64, to: u64) -> Vec<(u64, u64)> {
        let mut out: Vec<(u64, u64)> = Vec::new();
        let first = self.cuts.partition_point(|c| c.0 <= from).saturating_sub(1);
        for (i, cut) in self.cuts.iter().enumerate().skip(first).take_while(|c| c.1.0 < to).filter(|c| c.1.1 == track) {
            let (a, b) = (cut.0.max(from), self.cuts.get(i + 1).map_or(to, |c| c.0.min(to)));
            match out.last_mut() {
                Some(l) if l.1 == a => l.1 = b,
                _ => out.push((a, b)),
            }
        }
        out
    }
}

/// Volume at the bottom of its range, -60 dB, is as good as silence. A clip whose volume moves is as loud as its loudest key.
fn silent(clip: &Value, track: &Value, edit: &Value) -> bool {
    let level = |v: &Value| v.as_f64().unwrap_or(0.);
    let own = clip["keys"]["gain"].as_array().filter(|k| !k.is_empty()).map_or(level(&clip["gain"]), |k| k.iter().map(|k| level(&k["value"])).fold(f64::MIN, f64::max));
    let track = level(&track["gain"]);
    let master = level(&edit["master"]);
    [own, track, master, own + track + master].iter().any(|v| *v <= -60.)
}

pub fn edit(e: &Edit, mut source: impl FnMut(&Value) -> Result<i64>) -> Result<Vec<Row>> {
    let bad = "Studio's index cannot read this edit";
    let d = e.data;
    let own = d["format"] == "logiccut.movie/1";
    let fps = rate(if own { &d["rate"] } else { &d["fps"] }).ok_or("This edit has no frame rate")?;
    let rate = f64::from(fps[0]) / f64::from(fps[1]);
    let clips = d["clips"].as_array().ok_or(bad)?;
    let cameras = if own { angles(&d["angles"])? } else { None };
    let solo = d["tracks"].as_array().into_iter().flatten().any(|t| t["solo"] == true);
    let find = |list: &'static str, id: &Value| d[list].as_array().into_iter().flatten().find(|x| x["id"] == *id);
    let (mut rows, mut end) = (vec![], 0u64);
    let mut known: std::collections::HashMap<String, (i64, Value)> = Default::default();
    if own {
        for a in d["assets"].as_array().ok_or(bad)? {
            known.insert(a["id"].as_str().ok_or(bad)?.into(), (source(a)?, a.clone()));
        }
    }
    for c in clips {
        let id = c["id"].as_str().ok_or(bad)?;
        let (at, n, from, speed, src, about, track);
        if own {
            (at, n) = c["at"].as_u64().zip(c["n"].as_u64()).ok_or(bad)?;
            (from, speed) = (c["src"].as_f64().unwrap_or(0.), c["speed"].as_f64().unwrap_or(1.));
            let asset = c["asset"].as_str().and_then(|a| known.get(a));
            (src, about) = (asset.map_or(0, |a| a.0), asset.map(|a| a.1.clone()).unwrap_or_default());
            track = find("tracks", &c["track"]).cloned().unwrap_or_default();
        } else {
            (at, n) = c["at_frame"].as_u64().zip(c["frames"].as_u64()).ok_or(bad)?;
            (from, speed) = (c["in"].as_f64().ok_or(bad)?, 1.);
            src = source(&json!({"path": c["source"]}))?;
            (about, track) = (Value::Null, json!({"name": c["track"]}));
        }
        end = end.max(at + n);
        let kind = if own { c["kind"].as_str().unwrap_or_default() } else if c["track"].as_str().is_some_and(|t| t.starts_with('V')) { "video" } else { "audio" };
        // Whether its sound plays. A picture clip of the assembly engine always has its own sound clip.
        let sound = own && kind == "video" && about["audio"].as_array().is_some_and(|a| !a.is_empty()) || kind == "audio";
        // The same rules as the app: solo tracks silence the others, and of a set of cameras only the master is heard.
        let row = c["track"].as_str().unwrap_or_default();
        let camera = cameras.as_ref().filter(|a| a.tracks.contains(&row));
        let heard = sound && speed != 0. && c["mute"] != true && track["mute"] != true && (!solo || track["solo"] == true)
            && camera.is_none_or(|a| a.master.is_none_or(|m| m == row)) && !silent(c, &track, d);
        let shown = kind != "audio" && c["hidden"] != true && track["hidden"] != true;
        let spans = camera.filter(|_| shown).map(|a| a.shown(row, at, at + n));
        let seen = shown && spans.as_ref().is_none_or(|s| !s.is_empty());
        let part = spans.filter(|s| !s.is_empty() && s[..] != [(at, at + n)]);
        let title = about["name"].as_str().filter(|n| about["path"].as_str().is_none_or(|p| name(p) != *n));
        let place = at as f64 / rate;
        let timed = src > 0 && kind != "image";
        rows.push(Row {
            id: Some(format!("{}.{id}", e.id)), kind: CLIP, parent: Some(e.id.clone()), source: src,
            // Titles and stills have no moment in a recording.
            start: if timed { from } else { 0. }, stop: if timed { from + n as f64 / rate * speed } else { 0. },
            text: c["text"].as_str().or(title).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" "),
            extra: json!({"at": place, "end": (at + n) as f64 / rate, "speed": speed, "reverse": c["reverse"] == true, "is": kind, "track": track["name"], "heard": heard, "seen": seen}),
            ..Row::default()
        });
        if let Some(part) = part {
            rows.last_mut().unwrap().extra["shown"] = part.iter().map(|(a, b)| json!([*a as f64 / rate, *b as f64 / rate])).collect();
        }
    }
    for m in d["markers"].as_array().into_iter().flatten() {
        let id = format!("{}.{}", e.id, m["id"].as_str().ok_or(bad)?);
        let at = m["at"].as_f64().ok_or(bad)? / rate;
        let text = |v: &Value| v.as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        rows.push(Row { id: Some(id.clone()), kind: MARKER, parent: Some(e.id.clone()), start: at, stop: at, text: text(&m["name"]), ..Row::default() });
        if !text(&m["note"]).is_empty() {
            rows.push(Row { id: Some(format!("{id}.note")), kind: NOTE, parent: Some(id), private: true, text: text(&m["note"]), ..Row::default() });
        }
    }
    rows.push(Row {
        id: Some(e.id.clone()), kind: EDIT, stop: end as f64 / rate, text: d["title"].as_str().unwrap_or_default().trim().into(), extra: json!({"fps": fps}), ..Row::default()
    });
    Ok(rows)
}

/// Tags are for finding things. Notes and a person's own fields can hold anything, so they are private.
pub fn asset(doc: &str, c: &Value, source: i64) -> Result<Vec<Row>> {
    let id = format!("{doc}.{}", c["id"].as_i64().ok_or("This library list cannot be read")?);
    let tags: Vec<&str> = c["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut rows = vec![Row {
        id: Some(id.clone()), kind: ASSET, source, text: tags.join(", "),
        extra: json!({"is": c["kind"], "rating": c["rating"], "tags": tags, "missing": c["missing"]}), ..Row::default()
    }];
    let fields = c["fields"].as_object().into_iter().flatten().filter_map(|(k, v)| Some(format!("{k}: {}", v.as_str()?)));
    let note: Vec<String> = c["note"].as_str().map(str::to_string).filter(|n| !n.trim().is_empty()).into_iter().chain(fields).collect();
    if !note.is_empty() {
        let text = note.join(". ").split_whitespace().collect::<Vec<_>>().join(" ");
        rows.push(Row { id: Some(format!("{id}.note")), kind: NOTE, parent: Some(id), source, private: true, text, ..Row::default() });
    }
    Ok(rows)
}

pub fn default_id(kind: &str, key: &str) -> String {
    format!("{kind}-{}", short(&[key]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Speech at random: voices that interrupt, words of nobody, pauses, full stops and none.
    #[test]
    fn every_word_is_in_one_line_of_one_voice() {
        let mut seed = 5u64;
        let mut dice = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
        for round in 0..400 {
            let (mut words, mut turns, mut at) = (Vec::<Word>::new(), Vec::<Turn>::new(), 0);
            for i in 0..dice(300) as usize {
                at += [30, 60, 100, 1500, 4000, 12_000][if dice(8) == 0 { dice(6) as usize } else { dice(3) as usize }];
                let speaker = ["A", "B", "C", "-"][if dice(4) == 0 { dice(4) as usize } else { 0 }];
                let stop = if round % 3 > 0 && dice(9) == 0 { "." } else { "" };
                if speaker != "-" { turns.push(serde_json::from_value(json!({"speaker": speaker, "start": f64::from(at) / 1000., "end": f64::from(at + 200) / 1000., "uncertainty": 0., "overlap": false, "unsure": false})).unwrap()) }
                words.push(Word { text: format!("w{i}{stop}"), start: at, end: at + 200, doubt: false, last: dice(12) == 0 });
                at += 200;
            }
            let number = |l: &str| i64::from(l.as_bytes()[0] - b'A') + 1;
            let owner: Vec<_> = who(&words, &mut turns).into_iter().map(|(t, _)| t.map_or(0, |t| number(&turns[t].speaker))).collect();
            let rows = lines(1, &words, &mut turns, number);
            let mut seen = Vec::new();
            for r in &rows {
                let own = unpack(&r.text, &r.words);
                assert_eq!(own.len(), r.text.split(' ').count());
                assert!(own.len() <= LONGEST[1] && own.windows(2).all(|w| w[0].start < w[1].start));
                for w in own {
                    let i: usize = w.text.trim_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
                    // Only a word of nobody may be taken in, and then the line says so.
                    assert!(owner[i] == r.voice || owner[i] == 0 && r.extra["voice_unsure"] == true, "{i} {}", r.text);
                    seen.push(i);
                }
            }
            assert!(rows.windows(2).all(|r| r[0].start < r[1].start));
            seen.sort_unstable();
            assert_eq!(seen, (0..words.len()).collect::<Vec<_>>());
        }
    }
}
