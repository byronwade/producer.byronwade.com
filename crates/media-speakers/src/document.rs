//! The saved result: turns, speakers and words for one recording in one project.
//! It never changes on disk. A correction writes a new one with the next revision number.
use crate::{
    own,
    reliability::{judge, step, Facts, Reliability},
};
use media_core::{media_file, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const FILE: &str = "speakers.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Speaker {
    /// A letter that never changes. After Z come AA, AB and so on.
    pub id: String,
    /// Only a person can set this.
    pub name: Option<String>,
    /// Talking time in seconds and number of turns.
    pub seconds: f64,
    pub turns: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub id: String,
    pub speaker: String,
    pub start: f64,
    pub end: f64,
    /// From 0 (sure) to 1 (a guess). None when the engine does not say.
    pub uncertainty: Option<f64>,
    /// The part of this turn where someone else talks too, from 0 to 1.
    pub overlap: f64,
    /// "program", or "person" once someone has decided it.
    pub by: String,
    /// Where this turn's sound sits among the others, while a job compares them. Always empty in new
    /// files. Older ones may still hold it, until their next edit.
    pub place: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub speaker: Option<String>,
    #[serde(default)]
    pub uncertainty: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format: String,
    pub project: String,
    /// Different for every analysis, so an edit cannot land on the wrong one.
    pub analysis: String,
    pub revision: u32,
    pub source: String,
    pub size: u64,
    /// Tells this recording from another one at the same place.
    #[serde(default)]
    pub fingerprint: String,
    pub track: usize,
    pub duration: f64,
    pub engine: String,
    pub trained_model: bool,
    pub reliability: Reliability,
    #[serde(default)]
    pub facts: Facts,
    pub speakers: Vec<Speaker>,
    pub turns: Vec<Turn>,
    pub words: Vec<Word>,
    /// Letters given out so far. A letter is never used twice.
    pub letters: usize,
    /// The number the next new turn gets.
    pub next_turn: usize,
    /// Every change a person made, oldest first.
    pub history: Vec<Value>,
}

const FORMAT: &str = "logiccut-speakers-1";

pub fn unnamed(id: &str) -> String {
    format!("Speaker {id}")
}

/// Two labels with the same key could be taken for one person in an export.
pub fn key(label: &str) -> String {
    label.replace('_', " ").split_whitespace().collect::<Vec<_>>().join("_").to_lowercase()
}

/// Refuse before any work is done, so nothing is lost.
pub fn room_for(folder: &Path, names: &[&str]) -> Result<()> {
    match names.iter().find(|n| folder.join(n).exists()) {
        Some(name) => Err(format!("This folder already holds {name}. It was left alone. Use a new folder.")),
        None => Ok(()),
    }
}

/// Save without ever replacing a file.
pub fn write_new(file: &Path, text: &str) -> Result<()> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let mut out = own::create(file).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => format!("This folder already holds {name}. It was left alone. Use a new folder."),
        _ => format!("Cannot save {name}: {e}"),
    })?;
    out.write_all(text.as_bytes()).map_err(|e| {
        let gone = own::discard(out, file).is_ok();
        format!("Cannot save {name}: {e}{}", if gone { "" } else { ". An unfinished file was left there." })
    })
}

/// The size of a file, and a hash of 64 parts spread over it. The hash must stay the same between
/// versions of this program, so it is FNV-1a and not Rust's own.
pub fn fingerprint(file: &Path) -> Result<(u64, String)> {
    const PART: u64 = 16 << 10;
    let look = || -> std::io::Result<(u64, u64)> {
        let mut f = File::open(file)?;
        let size = f.metadata()?.len();
        let (mut hash, mut part) = (0xcbf2_9ce4_8422_2325u64, Vec::new());
        let step = (size.saturating_sub(PART) / 63).max(PART);
        for at in (0..64).map(|i| i * step).take_while(|at| *at < size) {
            part.clear();
            f.seek(SeekFrom::Start(at))?;
            (&f).take(PART).read_to_end(&mut part)?;
            hash = part.iter().fold(hash, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3));
        }
        Ok((size, hash))
    };
    look().map(|(size, hash)| (size, format!("{hash:016x}"))).map_err(|e| format!("Cannot read the recording: {e}"))
}

pub fn project(config: &Value) -> Result<String> {
    config["project"].as_str().map(str::trim)
        .filter(|p| !p.is_empty() && p.chars().count() <= 200 && !p.chars().any(char::is_control))
        .map(str::to_string).ok_or("Say which project this belongs to".into())
}

impl Document {
    pub fn new(project: String, source: &Path) -> Self {
        Document {
            format: FORMAT.into(), project, analysis: String::new(), revision: 1, source: source.to_string_lossy().into(), size: 0,
            fingerprint: String::new(), track: 0, duration: 0., engine: String::new(), trained_model: false,
            reliability: Reliability::default(), facts: Facts::default(), speakers: vec![], turns: vec![], words: vec![], letters: 0,
            next_turn: 1, history: vec![],
        }
    }

    /// Open a result for the project it was made in. Any other project is refused.
    pub fn open(config: &Value) -> Result<Self> {
        let project = project(config)?;
        let data = std::fs::read(media_file(&config["speakers_file"]).map_err(|_| "Select a speakers.json file made by this app")?)
            .map_err(|e| format!("Cannot read the speakers: {e}"))?;
        let doc: Document = serde_json::from_slice(&data).map_err(|_| "This is not a speakers file this version can read")?;
        let known: HashSet<&str> = doc.speakers.iter().map(|s| s.id.as_str()).collect();
        if doc.format != FORMAT || doc.turns.iter().any(|t| t.end <= t.start || !known.contains(t.speaker.as_str())) {
            return Err("This is not a speakers file this version can read".into());
        }
        if doc.project != project {
            return Err("These speakers belong to another project. Names and voices are never shared between projects.".into());
        }
        Ok(doc)
    }

    pub fn save(&self, folder: &Path) -> Result<PathBuf> {
        let file = folder.join(FILE);
        write_new(&file, &serde_json::to_string(self).map_err(|e| e.to_string())?)?;
        Ok(file)
    }

    pub fn label(&self, id: &str) -> String {
        self.speakers.iter().find(|s| s.id == id).and_then(|s| s.name.clone()).unwrap_or_else(|| unnamed(id))
    }

    /// The recording these turns came from, if it is still there and still the same.
    pub fn recording(&self) -> Result<PathBuf> {
        let file = media_file(&Value::from(self.source.as_str())).map_err(|_| format!("The recording is no longer at {}", self.source))?;
        if self.same_recording(&fingerprint(&file)?) { Ok(file) } else { Err("The recording has changed since these speakers were found".into()) }
    }

    pub fn same_recording(&self, (size, print): &(u64, String)) -> bool {
        self.size == *size && (self.fingerprint.is_empty() || self.fingerprint == *print)
    }

    /// Bring everything that follows from the turns up to date.
    pub fn refresh(&mut self) {
        // Older files hold more about the voices than is kept now.
        self.turns.iter_mut().for_each(|t| t.place.clear());
        self.facts.apart.iter_mut().for_each(|p| p.2 = step(p.2));
        self.turns.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.id.cmp(&b.id)));
        let turns: Vec<(String, f64, f64)> = self.turns.iter().map(|t| (t.speaker.clone(), t.start, t.end)).collect();
        let longest = turns.iter().map(|t| t.2 - t.1).fold(0., f64::max);
        for (i, t) in self.turns.iter_mut().enumerate() {
            let first = turns.partition_point(|o| o.1 < t.start - longest);
            let mut shared: Vec<(f64, f64)> = turns[first..].iter().enumerate().take_while(|(_, o)| o.1 < t.end)
                .filter(|(k, o)| first + k != i && o.0 != t.speaker && o.2 > t.start)
                .map(|(_, o)| (o.1.max(t.start), o.2.min(t.end))).collect();
            shared.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (mut sum, mut upto) = (0., t.start);
            for (a, b) in shared {
                sum += (b - a.max(upto)).max(0.);
                upto = upto.max(b);
            }
            t.overlap = media_core::round(sum / (t.end - t.start).max(1e-3));
        }
        for s in &mut self.speakers {
            let mine = || self.turns.iter().filter(|t| t.speaker == s.id);
            s.seconds = media_core::round(mine().map(|t| t.end - t.start).sum());
            s.turns = mine().count();
        }
        // Each word belongs to the turn that covers most of it.
        for w in &mut self.words {
            let (from, to) = (w.start, w.end.max(w.start + 0.02));
            let first = self.turns.partition_point(|t| t.start < from - longest - NEAR);
            let mut near: Vec<(f64, &Turn)> = self.turns[first..].iter().take_while(|t| t.start < to + NEAR)
                .map(|t| ((t.end.min(to) - t.start.max(from)), t)).filter(|t| t.0 > -NEAR).collect();
            near.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1.end - a.1.start).total_cmp(&(b.1.end - b.1.start))));
            w.speaker = near.first().map(|n| n.1.speaker.clone());
            w.uncertainty = near.first().and_then(|(cover, t)| {
                let own = t.uncertainty?;
                // Two people talking over this word, or a word just outside the turn, is close to a guess.
                let rival = near.iter().skip(1).filter(|n| n.1.speaker != t.speaker).map(|n| n.0).fold(0., f64::max);
                let doubt = if *cover <= 0. { 0.5 } else { 0.5 * rival / cover };
                Some(media_core::round(own.max(doubt).min(1.)))
            });
        }
        self.reliability = judge(self);
    }
}

/// A word this close to a turn, in seconds, still belongs to it.
const NEAR: f64 = 0.4;

/// Words from a transcript file, or given directly. None when there are neither.
pub fn words(config: &Value) -> Result<Option<Vec<Word>>> {
    let list = match (&config["words"], &config["transcript"]) {
        (Value::Null, Value::Null) => return Ok(None),
        (Value::Null, file) => {
            let data = std::fs::read(media_file(file).map_err(|_| "Select an existing transcript file")?).map_err(|e| e.to_string())?;
            // Some editors put a mark in front of the text.
            let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
            match serde_json::from_slice(data).map_err(|_| "This transcript cannot be read")? {
                Value::Object(mut all) => all.remove("words").unwrap_or_default(),
                list => list,
            }
        }
        (list, _) => list.clone(),
    };
    let mut words: Vec<Word> = serde_json::from_value(list).map_err(|_| "The words must each have text, start and end")?;
    if words.iter().any(|w| !(w.start >= 0. && w.end >= w.start && w.end < 1e6)) {
        return Err("Each word must start before it ends".into());
    }
    words.iter_mut().for_each(|w| (w.speaker, w.uncertainty) = (None, None));
    words.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(Some(words))
}
