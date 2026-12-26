//! What the other engines hand over: recordings with timed words, speakers and shot changes.
use crate::{local_path, media::{self, Media}, media_file, text, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(default = "sure")]
    pub confidence: f64,
    #[serde(default)]
    pub speaker: Option<String>,
}
fn sure() -> f64 {
    1.
}

#[derive(Clone, Debug, Deserialize)]
pub struct Turn {
    pub speaker: String,
    pub start: f64,
    pub end: f64,
}

/// One spoken sentence of one person. `words` are positions in the take's word list. They need
/// not be next to each other, because someone else can talk in between.
#[derive(Clone, Debug)]
pub struct Sentence {
    pub words: Vec<usize>,
    pub start: f64,
    pub end: f64,
    pub speaker: Option<String>,
    /// False when the person was cut off or trailed away.
    pub complete: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Take {
    pub id: String,
    pub file: String,
    pub duration: f64,
    pub fps: Option<(i64, i64)>,
    pub words: Vec<Word>,
    /// The latest end among the words up to each one. Words of two people can overlap.
    pub heard: Vec<f64>,
    pub sentences: Vec<Sentence>,
    /// Sentence ends came from pauses, because the transcript has no punctuation.
    pub by_pauses: bool,
    pub shots: Vec<f64>,
    pub note: String,
    pub scene: Option<String>,
    /// 0 to 5, or None when nobody rated it.
    pub rating: Option<f64>,
    pub media: Media,
    /// Things about the file that the person should know.
    pub warnings: Vec<String>,
}

impl Take {
    pub fn text(&self, words: &[usize]) -> String {
        words.iter().map(|w| self.words[*w].text.trim()).collect::<Vec<_>>().join(" ")
    }
    pub fn say(&self, sentence: usize) -> String {
        self.text(&self.sentences[sentence].words)
    }
    /// Cut sentences longer than this many seconds at their widest breaks. The parts are not
    /// whole sentences, and say so.
    pub fn split_long(&mut self, most: f64) {
        let words = &self.words;
        let mut out = Vec::with_capacity(self.sentences.len());
        for s in std::mem::take(&mut self.sentences) {
            if s.end - s.start <= most {
                out.push(s);
                continue;
            }
            let mut rest = &s.words[..];
            while !rest.is_empty() {
                let start = words[rest[0]].start;
                let fits = rest.iter().take_while(|w| words[**w].end - start <= most).count().max(1);
                let gap = |k: &usize| words[rest[*k]].start - words[rest[k - 1]].end;
                let cut = if fits == rest.len() { fits } else { (fits / 2 + 1..=fits).max_by(|a, b| gap(a).total_cmp(&gap(b))).unwrap_or(fits) };
                let part = rest[..cut].to_vec();
                rest = &rest[cut..];
                out.push(Sentence { start, end: words[part[cut - 1]].end, speaker: s.speaker.clone(), complete: false, words: part });
            }
        }
        out.sort_by(|a, b| a.start.total_cmp(&b.start));
        self.sentences = out;
    }
}

pub fn list<'a>(config: &'a Value, key: &str) -> Result<&'a [Value]> {
    match &config[key] {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => Err(format!("{key} must be a list")),
    }
}

pub fn flag(config: &Value, key: &str, default: bool) -> Result<bool> {
    match &config[key] {
        Value::Null => Ok(default),
        v => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}

/// An optional name from a fixed set. The first one is the default.
pub fn choice<'a>(config: &'a Value, key: &str, allowed: &[&'a str]) -> Result<&'a str> {
    match &config[key] {
        Value::Null => Ok(allowed[0]),
        v => v.as_str().filter(|s| allowed.contains(s)).ok_or_else(|| format!("{key} must be one of: {}", allowed.join(", "))),
    }
}

pub fn strings(config: &Value, key: &str) -> Result<Vec<String>> {
    list(config, key)?.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("{key} must be a list of names"))).collect()
}

pub fn times(config: &Value, key: &str) -> Result<Vec<f64>> {
    let mut all = list(config, key)?.iter().map(|v| v.as_f64().filter(|t| *t >= 0. && *t < 1e6)).collect::<Option<Vec<_>>>().ok_or_else(|| format!("{key} must be times in seconds"))?;
    all.sort_by(f64::total_cmp);
    Ok(all)
}

/// Pairs of times, such as stretches a person marked.
pub fn spans(config: &Value, key: &str) -> Result<Vec<(f64, f64)>> {
    let bad = || format!("{key} must be a list of [start, end] times in seconds");
    let all = Vec::<(f64, f64)>::deserialize(if config[key].is_null() { return Ok(vec![]) } else { &config[key] }).map_err(|_| bad())?;
    if all.iter().any(|(a, b)| !(*a >= 0. && b > a && *b < 1e6)) { Err(bad()) } else { Ok(all) }
}

/// A name or a number that someone gave a thing. Anything else is an error, never a silent default.
pub fn label(v: &Value, what: &str) -> Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone()).filter(|s| !s.is_empty())),
        Value::Number(n) => Ok(Some(n.to_string())),
        _ => Err(format!("{what} must be text or a number")),
    }
}

/// Settings may hold a result directly, or the path of the file it was saved in.
pub fn open(value: &Value, what: &str) -> Result<Value> {
    if !value.is_string() {
        return Ok(value.clone());
    }
    let data = std::fs::read(local_path(value)?).map_err(|e| format!("Cannot open the {what}: {e}"))?;
    serde_json::from_slice(&data).map_err(|_| format!("The {what} cannot be read"))
}

pub fn turns(value: &Value) -> Result<Vec<Turn>> {
    if value.is_null() {
        return Ok(vec![]);
    }
    let mut all = Vec::<Turn>::deserialize(value).map_err(|_| "Each turn needs a speaker, a start and an end in seconds")?;
    if all.iter().any(|t| !(t.start >= 0. && t.end >= t.start && t.end < 1e6)) {
        return Err("A turn ends before it starts".into());
    }
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(all)
}

/// Whole-number rate from [30000, 1001] or a plain number such as 23.976.
pub fn rate(v: &Value) -> Result<Option<(i64, i64)>> {
    let bad = "fps must be a frame rate such as 30 or [30000, 1001]";
    Ok(match v {
        Value::Null => None,
        Value::Array(a) => {
            let n = |i: usize| a.get(i).and_then(Value::as_i64).filter(|n| (1..=1_000_000).contains(n));
            let pair = (n(0).ok_or(bad)?, n(1).ok_or(bad)?);
            Some(pair).filter(|p| (1. ..=1000.).contains(&(p.0 as f64 / p.1 as f64))).ok_or(bad)?.into()
        }
        v => {
            let f = v.as_f64().filter(|f| (1. ..=1000.).contains(f)).ok_or(bad)?;
            let whole = f.round();
            Some(if (f - whole).abs() < 1e-6 {
                (whole as i64, 1)
            } else if (f - whole * 1000. / 1001.).abs() < 0.005 {
                (whole as i64 * 1000, 1001)
            } else {
                ((f * 1000.).round() as i64, 1000)
            })
        }
    })
}

pub fn words(value: &Value, name: &str) -> Result<Vec<Word>> {
    let mut words = Vec::<Word>::deserialize(value).map_err(|_| format!("{name}: each word needs text, a start and an end in seconds"))?;
    words.retain(|w| !w.text.trim().is_empty());
    if let Some(w) = words.iter().find(|w| !(w.start >= 0. && w.end >= w.start - 0.001 && w.end < 1e6)) {
        return Err(format!("{name}: the word {} has a time that makes no sense", text::quote(&w.text)));
    }
    words.sort_by(|a, b| a.start.total_cmp(&b.start));
    words.iter_mut().for_each(|w| w.end = w.end.max(w.start));
    Ok(words)
}

/// Give each word the speaker whose turn covers most of it.
fn name_speakers(words: &mut [Word], turns: &[Turn]) {
    let (mut next, mut open): (usize, Vec<&Turn>) = (0, vec![]);
    for w in words.iter_mut().filter(|w| w.speaker.is_none()) {
        while next < turns.len() && turns[next].start <= w.end {
            open.push(&turns[next]);
            next += 1;
        }
        open.retain(|t| t.end >= w.start);
        let shared = |t: &&Turn| t.end.min(w.end) - t.start.max(w.start);
        w.speaker = open.iter().filter(|t| shared(t) >= 0.).max_by(|a, b| shared(a).total_cmp(&shared(b))).map(|t| t.speaker.clone());
    }
}

const PAUSE: f64 = 0.7;

/// Whether a word closes a sentence. "No." is short for number only in front of one.
fn ends(words: &[Word], i: usize) -> bool {
    let number = || words.get(i + 1).is_some_and(|w| w.text.starts_with(|c: char| c.is_ascii_digit()));
    text::ends_sentence(&words[i].text) || words[i].text.eq_ignore_ascii_case("no.") && !number()
}

fn sentences(words: &[Word]) -> (Vec<Sentence>, bool) {
    let marked = (0..words.len()).filter(|i| ends(words, *i)).count();
    let by_pauses = words.len() > 25 && marked * 60 < words.len();
    let mut people: Vec<(Option<&str>, Vec<usize>)> = Vec::new();
    let mut found = Vec::new();
    let mut close = |list: &mut Vec<usize>, complete: bool| {
        if let (Some(a), Some(b)) = (list.first(), list.last()) {
            found.push(Sentence { start: words[*a].start, end: words[*b].end, speaker: words[*a].speaker.clone(), complete, words: std::mem::take(list) });
        }
    };
    for (i, w) in words.iter().enumerate() {
        let at = people.iter().position(|p| p.0 == w.speaker.as_deref()).unwrap_or_else(|| {
            people.push((w.speaker.as_deref(), vec![]));
            people.len() - 1
        });
        let mine = &mut people[at].1;
        // A long break means the thought ended or was dropped, whatever the punctuation says.
        let gap = mine.last().map_or(0., |l| w.start - words[*l].end);
        if by_pauses && gap > PAUSE || gap > 3. {
            close(mine, by_pauses);
        }
        // Written sounds stand alone.
        if text::sound(&w.text).is_some() {
            close(mine, false);
            mine.push(i);
            close(mine, true);
            continue;
        }
        mine.push(i);
        if !by_pauses && ends(words, i) {
            close(mine, true);
        }
    }
    for (_, mut rest) in people {
        close(&mut rest, by_pauses);
    }
    found.sort_by(|a, b| a.start.total_cmp(&b.start));
    (found, by_pauses)
}

/// One recording with its words. `transcript` is a saved transcript, or give `words` directly.
pub fn take(v: &Value, name: &str, need_words: bool) -> Result<Take> {
    let saved = open(&v["transcript"], "transcript")?;
    let file = if v["file"].is_null() { &saved["source"] } else { &v["file"] };
    let file = media_file(file).map_err(|e| format!("{name}: {e}"))?;
    let list = if v["words"].is_null() { &saved["words"] } else { &v["words"] };
    if list.is_null() && need_words {
        return Err(format!("{name} has no words. Make a transcript of it first"));
    }
    let mut words = if list.is_null() { vec![] } else { words(list, name)? };
    name_speakers(&mut words, &turns(&v["turns"])?);
    let media = media::look(&file).map_err(|e| format!("{name}: {e}"))?;
    let given = [&v["duration"], &saved["duration"]].into_iter().find_map(|d| d.as_f64().filter(|d| *d > 0. && *d < 1e6));
    let spoken = words.iter().map(|w| w.end).fold(0., f64::max);
    let cut_off = media.cut_off(&file).map(|m| format!("{name}: {m}"));
    let mut warnings: Vec<String> = media.check(&file).map(|m| format!("{name}: {m}")).into_iter().collect();
    let duration = match (media.length(), given) {
        (0., None) => return Err(format!("{name}: its length cannot be read. Give its duration")),
        (0., Some(d)) => {
            warnings.push(format!("{name}: its length could not be checked, so the given {d:.1} seconds were used as they are."));
            d
        }
        (real, given) => {
            if let Some(d) = given.filter(|d| *d > real + 1. && cut_off.is_none()) {
                warnings.push(format!("{name}: the file holds {real:.1} seconds, not the {d:.1} seconds that were given. Check that it is the right file."));
            }
            given.map_or(real, |d| d.min(real))
        }
    };
    // Speech engines can run a hair past the end. More than that is the wrong transcript.
    if spoken > duration + 2. {
        return Err(cut_off.unwrap_or_else(|| format!("{name}: its words run to {spoken:.1} seconds, but the recording is {duration:.1} seconds long")));
    }
    // What was never recorded cannot be played. A sentence that begins in time keeps its late
    // words, and its clip stops at the end. One that begins later is left out.
    let late = words.iter().filter(|w| w.start >= duration).count();
    if spoken > duration {
        let lost: HashSet<usize> = sentences(&words).0.into_iter().filter(|s| s.start >= duration).flat_map(|s| s.words).collect();
        words = words.into_iter().enumerate().filter(|(i, _)| !lost.contains(i)).map(|(_, w)| Word { start: w.start.min(duration), end: w.end.min(duration), ..w }).collect();
    }
    if late > 0 {
        warnings.push(format!("{name}: {late} word(s) are timed after the end of the recording. Clips stop where it ends, so check the last one."));
    }
    if media.video.is_none() {
        warnings.push(format!("{name} has no picture, so its clips are sound only."));
    }
    if media.audio.is_none() && !words.is_empty() {
        warnings.push(format!("{name} has no sound, so its clips are picture only. Its words must come from another recording."));
    }
    let (sentences, by_pauses) = sentences(&words);
    let shots = match &v["shots"] {
        Value::Null => vec![],
        shots => {
            let shots = open(shots, "shot list")?;
            let all = shots["shots"].as_array().or(shots.as_array()).ok_or("shots must be a list of shots")?;
            let mut all: Vec<f64> = all.iter().filter_map(|s| s["start"].as_f64().or(s.as_f64())).filter(|t| *t > 0.05).collect();
            all.sort_by(f64::total_cmp);
            all
        }
    };
    let rating = match &v["rating"] {
        Value::Null => None,
        r => Some(r.as_f64().filter(|r| (0. ..=5.).contains(r)).ok_or("rating must be between 0 and 5")?),
    };
    Ok(Take {
        id: label(&v["id"], "A take's id")?.unwrap_or_else(|| name.to_string()),
        file: file.to_string_lossy().into(),
        duration,
        fps: rate(&v["fps"])?.or(rate(&saved["video"]["rate"])?),
        heard: words.iter().scan(0f64, |most, w| { *most = most.max(w.end); Some(*most) }).collect(),
        words, sentences, by_pauses, shots, rating, media, warnings,
        note: [&v["note"], &v["description"]].iter().filter_map(|n| n.as_str()).collect::<Vec<_>>().join(" "),
        scene: label(&v["scene"], "A take's scene")?,
    })
}

/// The recordings under `takes`, or the single one described by the settings themselves.
pub fn takes(config: &Value, need_words: bool) -> Result<Vec<Take>> {
    let given = list(config, "takes")?;
    if given.is_empty() {
        if config["file"].is_null() && config["transcript"].is_null() {
            return Err("Add at least one recording".into());
        }
        return Ok(vec![take(config, "This recording", need_words)?]);
    }
    let all = media::each(given, |i, v| take(v, &format!("Take {}", i + 1), need_words)).into_iter().collect::<Result<Vec<_>>>()?;
    let mut seen = HashSet::new();
    match all.iter().find(|t| !seen.insert(&t.id)) {
        Some(t) => Err(format!("Two takes are both called {}", t.id)),
        None => Ok(all),
    }
}
