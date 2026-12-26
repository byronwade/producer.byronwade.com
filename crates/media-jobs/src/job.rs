//! What a caller may ask for, and what the state file remembers.
use crate::Result;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Decode,
    Render,
    Speech,
    Gpu,
    Creative,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Queued,
    Running,
    Paused,
    Finished,
    Failed,
    Cancelled,
}
impl State {
    pub fn over(self) -> bool {
        matches!(self, State::Finished | State::Failed | State::Cancelled)
    }
}

/// What a live recording or stream does to background work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Busy {
    /// Keep going.
    Continue,
    /// Keep going on idle processor time only.
    Slow,
    /// Stop where it is, and start nothing new.
    Suspend,
}

/// One run of one engine. Only the engine and preset are always needed.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// A name such as "media-proxy", or the full path of an engine.
    pub engine: String,
    pub preset: String,
    #[serde(default = "empty")]
    pub config: Value,
    /// What the creator sees.
    #[serde(default)]
    pub name: String,
    /// One kind, or several when the work needs them together, such as render and gpu.
    #[serde(default = "decode", deserialize_with = "one_or_more")]
    pub kind: Vec<Kind>,
    /// Usually the project. Groups take turns, so one long batch cannot hold up the rest.
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub priority: Priority,
    /// The new folder the finished result is moved to. Nothing appears there before that, and
    /// nothing there is ever replaced or deleted.
    #[serde(default)]
    pub output: Option<PathBuf>,
    /// Keep the result in the cache and reuse it for the same work. Only for engines
    /// whose whole effect is the files in their own folder.
    #[serde(default)]
    pub cache: bool,
    /// The engine can continue from what an earlier try finished. It is given a new folder with copies
    /// of those files, or of some of them after a crash.
    #[serde(default)]
    pub resumable: bool,
    /// Time spent held or paused does not count.
    #[serde(default)]
    pub time_limit_seconds: Option<f64>,
    #[serde(default)]
    pub paused: bool,
}

fn empty() -> Value {
    Value::Object(Default::default())
}
fn decode() -> Vec<Kind> {
    vec![Kind::Decode]
}
fn one_or_more<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<Kind>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        One(Kind),
        More(Vec<Kind>),
    }
    let mut kinds = match Either::deserialize(d).map_err(|_| serde::de::Error::custom("kind must be decode, render, speech, gpu or creative"))? {
        Either::One(k) => vec![k],
        Either::More(k) => k,
    };
    kinds.sort();
    kinds.dedup();
    if kinds.is_empty() { Err(serde::de::Error::custom("Choose at least one kind of work")) } else { Ok(kinds) }
}

impl Job {
    pub fn new(engine: &str, preset: &str, config: Value) -> Job {
        Job {
            engine: engine.into(), preset: preset.into(), config, name: String::new(), kind: decode(), group: String::new(),
            priority: Priority::Normal, output: None, cache: false, resumable: false, time_limit_seconds: None, paused: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// How many jobs of each kind may run at once. 0 switches a kind off, and its jobs wait.
    pub limits: BTreeMap<Kind, u32>,
    pub total: u32,
    /// Waiting this long counts as one step of priority.
    pub aging_seconds: f64,
    pub attempts: u32,
    pub first_delay_seconds: f64,
    pub longest_delay_seconds: f64,
    /// Try again even when an engine explains why it failed.
    pub retry_engine_errors: bool,
    /// Stop a job that shows no processor use, disk use or progress for this long. 0 never does.
    pub stuck_seconds: f64,
    pub cache_budget_bytes: u64,
    /// Start nothing while the disk has less than this left.
    pub keep_free_bytes: u64,
    pub busy: BTreeMap<Kind, Busy>,
    /// Where engines named without a path are. Beside this program when empty.
    pub engines: Option<PathBuf>,
    /// How many finished, failed and cancelled jobs to remember.
    pub history: usize,
}

pub(crate) const KINDS: [Kind; 5] = [Kind::Decode, Kind::Render, Kind::Speech, Kind::Gpu, Kind::Creative];

impl Default for Settings {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get() as u32);
        let mut limits: BTreeMap<_, _> = KINDS.map(|k| (k, 1)).into();
        limits.insert(Kind::Decode, (cores / 8).clamp(1, 4));
        Settings {
            limits,
            total: (cores / 4).clamp(2, 6),
            aging_seconds: 120.,
            attempts: 3,
            first_delay_seconds: 2.,
            longest_delay_seconds: 300.,
            retry_engine_errors: false,
            stuck_seconds: 300.,
            cache_budget_bytes: 20 << 30,
            keep_free_bytes: 2 << 30,
            busy: KINDS.map(|k| (k, Busy::Suspend)).into(),
            engines: None,
            history: 1000,
        }
    }
}

impl Settings {
    pub fn limit(&self, kind: Kind) -> u32 {
        self.limits.get(&kind).copied().unwrap_or(1)
    }
    /// A kind this work needs that is switched off, so it cannot start for now.
    pub(crate) fn off(&self, kinds: &[Kind]) -> Option<Kind> {
        kinds.iter().copied().find(|k| self.limit(*k) == 0)
    }
    pub(crate) fn check(&self) -> Result<()> {
        let real = |v: f64| v.is_finite() && (0. ..=31_536_000.).contains(&v);
        if self.total == 0 || self.attempts == 0 {
            return Err("total and attempts must be at least 1".into());
        }
        if ![self.aging_seconds, self.first_delay_seconds, self.longest_delay_seconds, self.stuck_seconds].into_iter().all(real) {
            return Err("Times must be between 0 seconds and a year".into());
        }
        if self.aging_seconds < 0.001 {
            return Err("aging_seconds must be more than 0, or low priority jobs could wait forever".into());
        }
        Ok(())
    }
    /// The wait before the next try: doubling, up to the longest.
    pub(crate) fn delay_ms(&self, failures: u32) -> u64 {
        let seconds = self.first_delay_seconds * 2f64.powi(failures.saturating_sub(1).min(30) as i32);
        (seconds.min(self.longest_delay_seconds) * 1000.) as u64
    }
}

/// Which jobs a command is about.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    All,
    Group(String),
    #[serde(untagged)]
    Ids(Vec<u64>),
}
impl From<u64> for Which {
    fn from(id: u64) -> Self {
        Which::Ids(vec![id])
    }
}

/// The part of a job that changes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Record {
    pub id: u64,
    pub state: State,
    pub priority: Priority,
    /// Every start counts.
    pub attempt: u32,
    pub failures: u32,
    pub disk_failures: u32,
    /// Times the queue itself ended while this job ran.
    pub interruptions: u32,
    pub queued_ms: u64,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub retry_ms: u64,
    /// Where the finished result is.
    pub folder: Option<PathBuf>,
    /// The private folder of the last try, until its files have been used or are to be deleted.
    #[serde(default)]
    pub work: Option<PathBuf>,
    /// The work folder holds a whole result, on its way to the output folder.
    #[serde(default)]
    pub finished: bool,
    /// A folder being filled from another one. After a crash it is of no use.
    #[serde(default)]
    pub half: Option<PathBuf>,
    /// The folder of an earlier try that may hold someone's files, which this job must still mention when it ends.
    #[serde(default)]
    pub left: Option<PathBuf>,
    /// Where the output folder really is. See cache::place.
    #[serde(default)]
    pub place: String,
    /// Names the work, for the cache. See cache::key.
    pub key: String,
    pub cached: bool,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub id: u64,
    pub key: String,
    pub folder: PathBuf,
    pub bytes: u64,
    /// Higher is more recent.
    pub used: u64,
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Line {
    Next(u64),
    Settings(Settings),
    Add(Box<(Record, Job)>),
    Set(Record),
    Forget(Vec<u64>),
    Cache(Entry),
    Uncache(u64),
    /// A private folder that is to be deleted, if it holds only what its list says.
    Junk(PathBuf),
    /// A private folder with a finished result that never got to its place. It is never deleted.
    Keep(PathBuf),
    /// It is gone.
    Cleared(PathBuf),
}
