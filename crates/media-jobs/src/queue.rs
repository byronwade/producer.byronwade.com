//! The queue itself: one lock for its state, one thread that decides (decide.rs), and one
//! per running engine (run.rs).
//!
//! Live recording must not wait for any of that, so process trees sit behind a lock of
//! their own that is never held across disk work. Lock `inner` before `trees`, never after.
//! A busy signal takes only `trees`; one more thread tells listeners about it afterwards.
use crate::{
    cache,
    events::{Events, Feed, Listeners},
    job::*,
    journal::{self, Journal},
    own::{self, Fresh},
    now_ms,
    process::{Level, Tree, Usage},
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

mod decide;
mod run;

const MOST_INTERRUPTIONS: u32 = 5;

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Cancel,
    Close,
    Stuck,
    Limit,
}

#[derive(Default)]
struct Live {
    stop: Option<Stop>,
    usage: Usage,
    /// Active time when something last moved.
    moved: f64,
    /// Its files when it was held, until it goes on. See cache::resting.
    resting: Option<Option<Vec<cache::Item>>>,
    /// Someone changed one of them before that, so it must not go on.
    disturbed: bool,
}

struct Item {
    job: Job,
    rec: Record,
    live: Option<Live>,
    after: Option<u64>,
    uses: Vec<String>,
    /// Seconds the latest run really ran, without time held or paused.
    active: f64,
    progress: Option<f64>,
    phase: String,
}

impl Item {
    /// The record as it must be found after a crash. A cancelled engine takes a moment to end,
    /// and nothing written in that moment may bring the job back.
    fn lasting(&self) -> Record {
        let mut rec = self.rec.clone();
        if self.live.as_ref().is_some_and(|l| l.stop == Some(Stop::Cancel)) {
            (rec.state, rec.ended_ms) = (State::Cancelled, now_ms());
        }
        rec
    }
    /// Whether its work folder holds a whole result that is not in its place yet.
    fn undelivered(&self) -> bool {
        self.job.output.is_some() && self.rec.folder.is_none()
            && self.rec.work.as_ref().is_some_and(|w| self.rec.finished || cache::read(w).is_some_and(|l| l.done))
    }
}

struct Slot {
    tree: Arc<Tree>,
    kinds: Vec<Kind>,
    paused: bool,
    /// It really stands still, which can last a little longer than the reason for it. See Inner::rest.
    held: Cell<bool>,
}
#[derive(Default)]
struct Trees {
    on: bool,
    mode: Option<Busy>,
    modes: BTreeMap<Kind, Busy>,
    running: HashMap<u64, Slot>,
    /// Busy signals listeners have not heard of yet.
    notes: Vec<Value>,
    closed: bool,
}
impl Trees {
    fn busy(&self, kinds: &[Kind]) -> Busy {
        let usual = || kinds.iter().filter_map(|k| self.modes.get(k)).max().copied().unwrap_or(Busy::Suspend);
        if self.on { self.mode.unwrap_or_else(usual) } else { Busy::Continue }
    }
    fn level(&self, slot: &Slot) -> Level {
        match self.busy(&slot.kinds) {
            _ if slot.paused => Level::Hold,
            Busy::Suspend => Level::Hold,
            Busy::Slow => Level::Slow,
            Busy::Continue => Level::Normal,
        }
    }
    /// Holding works at once. What is held goes on only when its files are `checked`, see Inner::rest.
    fn apply(&self, slot: &Slot, checked: bool) -> Level {
        let level = self.level(slot);
        if slot.held.get() && level != Level::Hold && !checked {
            return level;
        }
        if slot.tree.apply(level).is_ok() {
            slot.held.set(level == Level::Hold);
        } else if level == Level::Hold && slot.tree.apply(Level::Slow).is_ok() {
            return Level::Slow; // if Windows will not hold it, idle priority is the next best thing
        }
        level
    }
    fn held(&self, id: u64) -> bool {
        self.running.get(&id).is_some_and(|s| s.held.get())
    }
}

/// The job a folder was made for, and whether it may hold something of a person's. Such a folder is
/// looked at once more at the next start, and until then only named.
#[derive(Default)]
struct Junk {
    job: Option<u64>,
    left: bool,
    /// A finished result that never got to its place. Only a person deletes that.
    result: bool,
}

struct Inner {
    settings: Settings,
    items: BTreeMap<u64, Item>,
    waiting: BTreeSet<u64>,
    entries: BTreeMap<u64, Entry>,
    /// Work being done now, by cache key.
    keys: HashMap<String, u64>,
    turns: HashMap<String, u64>,
    served: u64,
    next: u64,
    used: u64,
    journal: Journal,
    dirty: bool,
    unsaved: bool,
    low: Option<u64>,
    /// Private folders to be deleted, also in the saved list until they are gone.
    junk: BTreeMap<PathBuf, Junk>,
    /// When there may be something to delete.
    sweep: Option<Instant>,
    /// A result that should have gone was open somewhere. Holds when to try again, and the newest result.
    blocked: Option<(Instant, Option<u64>)>,
    listeners: Listeners,
    seq: u64,
    closing: bool,
}

struct Shared {
    root: PathBuf,
    /// See cache::place.
    place: String,
    inner: Mutex<Inner>,
    wake: Condvar,
    idle: Condvar,
    trees: Mutex<Trees>,
    noted: Condvar,
    sweeping: AtomicBool,
    /// Test hook, see pretend_starting_is_slow.
    slow_start_ms: AtomicU64,
    /// Test hook, see pretend_outputs_are_on_another_drive.
    other_drive: AtomicBool,
}

pub struct Queue {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    _lock: fs::File,
}

/// What a busy signal did, and how long it took to do it.
#[derive(Clone, Copy, Debug)]
pub struct Yielded {
    pub held: usize,
    pub slowed: usize,
    pub took: Duration,
}

fn engine_path(settings: &Settings, name: &str) -> Result<PathBuf> {
    let plain = !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "..";
    let path = if plain {
        let folder = settings.engines.clone().or_else(|| Some(std::env::current_exe().ok()?.parent()?.into()));
        folder.unwrap_or_default().join(name).with_extension("exe")
    } else {
        media_core::local_path(&json!(name))?
    };
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) || !path.is_file() {
        return Err(format!("Cannot find the engine {name}"));
    }
    Ok(path)
}

fn kept_result(folder: &Path) -> String {
    format!("The finished result is kept in {}.", folder.display())
}
fn left_alone(folder: &Path) -> String {
    format!("{} was left alone, because it may hold something of yours. Delete it yourself if you do not need it.", folder.display())
}

impl Inner {
    fn emit(&mut self, mut event: Value) {
        self.seq += 1;
        event["seq"] = json!(self.seq);
        event["time_ms"] = json!(now_ms());
        self.listeners.send(event);
    }

    /// A change the memory already holds. If the disk refuses it, the whole state is
    /// written again later, and nothing new starts until that works.
    fn save(&mut self, lines: &[Line], sync: bool) -> bool {
        if self.unsaved {
            return false;
        }
        match self.journal.append(lines, sync) {
            Ok(()) => {
                self.dirty |= !sync;
                true
            }
            Err(e) => {
                self.unsaved = true;
                self.emit(json!({"event": "disk", "saved": false, "message": format!("Cannot save the job list: {e}")}));
                false
            }
        }
    }
    fn save_job(&mut self, id: u64, sync: bool) -> bool {
        let line = Line::Set(self.items[&id].lasting());
        self.save(&[line], sync)
    }

    fn lines(&self) -> Vec<Line> {
        let mut lines = vec![Line::Next(self.next), Line::Settings(self.settings.clone())];
        lines.extend(self.items.values().map(|i| Line::Add(Box::new((i.lasting(), i.job.clone())))));
        lines.extend(self.entries.values().cloned().map(Line::Cache));
        lines.extend(self.junk.iter().map(|(f, j)| if j.result { Line::Keep(f.clone()) } else { Line::Junk(f.clone()) }));
        lines
    }

    /// Rewrite the file after a failure, or once most of its lines are out of date.
    fn tidy(&mut self) {
        let worth = self.journal.lines > 2000 + 4 * (self.items.len() + self.entries.len());
        if !(self.unsaved || worth) {
            return;
        }
        let lines = self.lines();
        match self.journal.rewrite(&lines) {
            Ok(()) if self.unsaved => {
                self.unsaved = false;
                self.dirty = false;
                self.emit(json!({"event": "disk", "saved": true, "message": "The job list is saved again."}));
            }
            Ok(()) => self.dirty = false,
            Err(e) => {
                if !std::mem::replace(&mut self.unsaved, true) {
                    self.emit(json!({"event": "disk", "saved": false, "message": format!("Cannot save the job list: {e}")}));
                }
            }
        }
    }

    fn matching(&self, which: &Which) -> Result<Vec<u64>> {
        match which {
            Which::All => Ok(self.items.keys().copied().collect()),
            Which::Group(g) => Ok(self.items.iter().filter(|i| i.1.job.group == *g).map(|i| *i.0).collect()),
            Which::Ids(ids) => match ids.iter().find(|id| !self.items.contains_key(id)) {
                Some(id) => Err(format!("There is no job {id}")),
                None => Ok(ids.clone()),
            },
        }
    }

    fn set_state(&mut self, id: u64, state: State) {
        let item = self.items.get_mut(&id).unwrap();
        item.rec.state = state;
        if state.over() {
            item.rec.ended_ms = now_ms();
        }
        if state == State::Queued { self.waiting.insert(id) } else { self.waiting.remove(&id) };
    }

    /// Whether a job is getting somewhere or will in time, without anyone doing anything.
    fn moving(&self, id: u64) -> bool {
        self.items.get(&id).is_some_and(|i| match i.rec.state {
            State::Running => true,
            State::Queued => self.settings.off(&i.job.kind).is_none(),
            _ => false,
        })
    }
    fn stop_waiting_for(&mut self, id: u64) {
        self.items.values_mut().filter(|i| i.after == Some(id)).for_each(|i| i.after = None);
    }
    /// The places of output folders that unfinished jobs will use.
    fn taken(&self) -> HashSet<String> {
        self.items.values().filter(|i| !i.rec.state.over() && i.job.output.is_some()).map(|i| i.rec.place.clone()).collect()
    }

    /// Have a private folder deleted, or only named when it is `left`. The line to save with that.
    fn junk(&mut self, folder: PathBuf, job: Option<u64>, left: bool) -> Line {
        self.junk.insert(folder.clone(), Junk { job, left, result: false });
        self.sweep.get_or_insert_with(Instant::now);
        Line::Junk(folder)
    }
    /// Never delete this finished result, only name it.
    fn keep(&mut self, folder: PathBuf, job: Option<u64>) -> Line {
        self.junk.insert(folder.clone(), Junk { job, left: true, result: true });
        Line::Keep(folder)
    }

    /// The only way for an engine that was held, for whatever reason, to go on. Its files are looked at
    /// as soon as it is held, and again before it is let go: what changed was changed by someone else,
    /// and the engine might write over it. Then it is ended, and a new try takes over.
    fn rest(&mut self, trees: &Mutex<Trees>) {
        for item in self.items.values_mut() {
            let (Some(live), Some(work)) = (&mut item.live, &item.rec.work) else { continue };
            if live.stop.is_some() || live.disturbed {
                continue;
            }
            let stay = {
                let trees = trees.lock().unwrap();
                let Some(slot) = trees.running.get(&item.rec.id).filter(|s| s.held.get()) else { continue };
                trees.level(slot) == Level::Hold
            };
            if stay {
                live.resting.get_or_insert_with(|| cache::resting(work));
                continue;
            }
            live.disturbed = live.resting.as_ref().is_some_and(|r| cache::disturbed(work, r));
            let trees = trees.lock().unwrap();
            let Some(slot) = trees.running.get(&item.rec.id) else { continue };
            if live.disturbed {
                slot.tree.kill();
                continue;
            }
            trees.apply(slot, true);
            if !slot.held.get() {
                live.resting = None; // or it was held once more in the meantime
            }
        }
    }

    fn cache_bytes(&self) -> u64 {
        self.entries.values().map(|e| e.bytes).sum()
    }
    fn cache_state(&self) -> Value {
        json!({"bytes": self.cache_bytes(), "budget_bytes": self.settings.cache_budget_bytes, "results": self.entries.len()})
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }
    fn new_folder(&self) -> PathBuf {
        self.root.join("cache").join(own::name())
    }

    fn view(&self, item: &Item, settings: &Settings) -> Value {
        let (r, j) = (&item.rec, &item.job);
        let off = settings.off(&j.kind).filter(|_| r.state == State::Queued);
        let message = off.map_or_else(|| r.message.clone(), |k| format!("Waiting, because {} work is switched off in the settings.", format!("{k:?}").to_lowercase()));
        let active = item.active;
        let left = item.progress.filter(|p| *p > 0.02 && r.state == State::Running).map(|p| media_core::round(active * (1. - p) / p));
        json!({
            "id": r.id, "name": if j.name.is_empty() { &j.preset } else { &j.name }, "engine": j.engine, "preset": j.preset,
            "kind": j.kind, "group": j.group, "priority": r.priority, "state": r.state,
            "held": r.state == State::Running && self.trees.lock().unwrap().held(r.id),
            "progress": item.progress, "phase": item.phase, "active_seconds": media_core::round(active), "seconds_left": left,
            "attempt": r.attempt, "message": message, "folder": r.folder.as_ref().or(r.work.as_ref().filter(|_| !r.state.over())), "cached": r.cached,
            "queued_ms": r.queued_ms, "ended_ms": (r.ended_ms > 0).then_some(r.ended_ms),
            "retry_ms": (r.state == State::Queued && r.retry_ms > now_ms()).then_some(r.retry_ms),
        })
    }
    fn tell(&self, q: &mut Inner, id: u64, change: &str) {
        let job = self.view(&q.items[&id], &q.settings);
        q.emit(json!({"event": "job", "change": change, "job": job}));
    }
    fn snapshot(&self, q: &Inner) -> Value {
        let busy = self.trees.lock().unwrap().on;
        json!({
            "event": "snapshot", "seq": q.seq, "time_ms": now_ms(), "busy": busy, "saved": !q.unsaved,
            "low_disk": q.low.is_some(), "cache": q.cache_state(), "settings": q.settings,
            "left_alone": q.junk.iter().filter(|j| j.1.left).map(|j| j.0).collect::<Vec<_>>(),
            "jobs": q.items.values().map(|i| self.view(i, &q.settings)).collect::<Vec<_>>(),
        })
    }

    /// Delete what is to be deleted, on a thread of its own: files are read once more before that.
    fn sweep(&self) {
        let folders: Vec<PathBuf> = self.lock().junk.iter().filter(|j| !j.1.left).map(|j| j.0.clone()).collect();
        for folder in folders {
            let end = cache::remove(&folder, || !self.lock().closing);
            let q = &mut *self.lock();
            match end {
                Ok(()) => {
                    q.junk.remove(&folder);
                    q.save(&[Line::Cleared(folder)], false);
                }
                Err(cache::Kept::Open) => q.sweep = Some(Instant::now() + Duration::from_secs(2)),
                Err(cache::Kept::Unsure) => {
                    let Some(junk) = q.junk.get_mut(&folder) else { continue };
                    junk.left = true;
                    if let Some(id) = junk.job.filter(|id| q.items.contains_key(id)) {
                        let rec = &mut q.items.get_mut(&id).unwrap().rec;
                        rec.message = format!("{} {}", rec.message, left_alone(&folder)).trim().into();
                        rec.left = Some(folder.clone()).filter(|_| !rec.state.over()); // the end writes its own message
                        q.save_job(id, false);
                        self.tell(q, id, "left_alone");
                    }
                    self.report_left(q, vec![folder]);
                }
            }
        }
    }
    fn report_left(&self, q: &mut Inner, folders: Vec<PathBuf>) {
        let mut event = q.cache_state();
        event["event"] = json!("cache");
        event["removed"] = json!([]);
        event["left_alone"] = json!(folders);
        event["over_budget"] = json!(q.cache_bytes() > q.settings.cache_budget_bytes);
        q.emit(event);
    }
    /// Emits what busy signals had no time for.
    fn announce(&self) {
        loop {
            let notes = {
                let mut trees = self.noted.wait_while(self.trees.lock().unwrap(), |t| t.notes.is_empty() && !t.closed).unwrap();
                if trees.notes.is_empty() {
                    return;
                }
                std::mem::take(&mut trees.notes)
            };
            let q = &mut *self.lock();
            q.rest(&self.trees); // from here on, a change is someone else's, or the engine goes on
            notes.into_iter().for_each(|n| q.emit(n));
            // Under the lock, or the decider could miss it just before it goes to sleep.
            self.wake.notify_all();
        }
    }

    /// Bring the cache within its budget, least recently used first, or free `need` bytes.
    fn evict(&self, q: &mut Inner, newest: Option<u64>, need: u64) {
        let again = q.blocked.take().is_some_and(|b| b.1 == newest);
        let (mut total, budget, mut freed) = (q.cache_bytes(), q.settings.cache_budget_bytes, 0);
        if total <= budget && need == 0 && newest.is_none() {
            return;
        }
        let used: HashSet<String> = q.items.values().filter(|i| !i.rec.state.over()).flat_map(|i| i.uses.iter().cloned()).collect();
        let mut order: Vec<_> = q.entries.values().map(|e| (e.used, e.id)).collect();
        order.sort();
        let (mut removed, mut kept, mut lines) = (Vec::new(), Vec::new(), Vec::new());
        for (_, id) in order {
            if total <= budget && freed >= need {
                break;
            }
            let entry = &q.entries[&id];
            if entry.pinned || newest == Some(id) || used.contains(&*entry.folder.file_name().unwrap_or_default().to_string_lossy()) {
                continue;
            }
            let (folder, bytes) = (entry.folder.clone(), entry.bytes);
            // Only the dates are looked at here. The files are read before they are deleted.
            let free = cache::read(&folder).ok_or(cache::Kept::Unsure).and_then(|list| cache::hold(&folder, &list).map(drop));
            if folder.exists() && free == Err(cache::Kept::Open) {
                q.blocked = Some((Instant::now() + Duration::from_secs(2), newest));
                continue;
            }
            lines.push(q.junk(folder.clone(), Some(id), folder.exists() && free.is_err()));
            if folder.exists() && free.is_err() {
                // Someone added or changed a file here. It is theirs now.
                kept.push(folder);
            } else {
                freed += bytes;
                removed.push(id);
                for item in q.items.values_mut().filter(|i| i.rec.folder.as_ref() == Some(&folder)) {
                    item.rec.folder = None;
                    item.rec.message = REMOVED.into();
                    lines.push(Line::Set(item.lasting()));
                }
            }
            total -= bytes;
            q.entries.remove(&id);
            lines.push(Line::Uncache(id));
        }
        if lines.is_empty() && (newest.is_none() || again) {
            return;
        }
        q.save(&lines, false);
        let mut event = q.cache_state();
        event["event"] = json!("cache");
        event["removed"] = json!(removed);
        event["left_alone"] = json!(kept);
        event["over_budget"] = json!(total > budget);
        q.emit(event);
    }

    /// A job no longer needs its work folder. A finished result in it that never got to its place stays.
    fn discard(&self, q: &mut Inner, id: u64) -> Option<Line> {
        let item = q.items.get_mut(&id)?;
        let undelivered = item.undelivered();
        let folder = item.rec.work.take()?;
        if !undelivered || !folder.exists() {
            return Some(q.junk(folder, Some(id), false));
        }
        if !item.rec.message.contains(&*folder.to_string_lossy()) {
            item.rec.message = format!("{} {}", item.rec.message, kept_result(&folder)).trim().into();
        }
        self.report_left(q, vec![folder.clone()]);
        Some(q.keep(folder, Some(id)))
    }

    fn forget_old(&self, q: &mut Inner) {
        let over = q.items.values().filter(|i| i.rec.state.over()).count();
        // In steps, so a long history is not searched after every job.
        if over <= q.settings.history.saturating_add(q.settings.history / 10) {
            return;
        }
        let mut old: Vec<_> = q.items.values().filter(|i| i.rec.state.over() && i.live.is_none()).map(|i| (i.rec.ended_ms, i.rec.id)).collect();
        old.sort();
        old.truncate(over - q.settings.history);
        self.forget(q, old.into_iter().map(|o| o.1).collect());
    }
    fn forget(&self, q: &mut Inner, ids: Vec<u64>) -> bool {
        let mut lines = vec![Line::Forget(ids.clone())];
        for id in &ids {
            lines.extend(self.discard(q, *id));
            q.items.remove(id);
        }
        let saved = q.save(&lines, false);
        q.emit(json!({"event": "forgotten", "ids": ids}));
        saved
    }
}

fn can_rerun(item: &Item) -> bool {
    matches!(item.rec.state, State::Failed | State::Cancelled) || item.rec.state == State::Finished && item.rec.folder.is_none()
}

/// The change stands either way, but nobody may believe it is safe when it is not.
fn told(saved: bool, count: usize) -> Result<usize> {
    if saved || count == 0 { Ok(count) } else { Err(UNSAVED.into()) }
}
const UNSAVED: &str = "This was done, but it could not be saved. If Studio stops before there is room on the disk, it will be undone.";
const REMOVED: &str = "This result was removed to make room. Run it again if you need it.";

impl Queue {
    /// Open or create a queue in its own folder, and carry on with whatever was left.
    /// Without settings, the ones used last time apply. Say `busy` when a recording or stream
    /// is already live, so that nothing starts first.
    pub fn open(root: &Path, settings: Option<Settings>, busy: bool) -> Result<Queue> {
        let root = std::path::absolute(root).map_err(|e| e.to_string())?;
        let results = root.join("cache");
        if cache::is_link(&results) {
            return Err("The cache folder of the job list cannot be a link to another folder".into());
        }
        fs::create_dir_all(&results).map_err(|e| format!("Cannot create the job list folder: {e}"))?;
        let lock = fs::OpenOptions::new().write(true).create(true).truncate(false).open(root.join("lock")).map_err(|e| format!("Cannot open the job list: {e}"))?;
        // A copy that just crashed can take a moment to let go.
        let begin = Instant::now();
        while lock.try_lock().is_err() {
            if begin.elapsed() > Duration::from_secs(3) {
                return Err("Another copy of Studio is already using this job list.".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let path = root.join("jobs.log");
        let loaded = journal::read::<Line>(&path).map_err(|e| format!("Cannot read the job list: {e}"))?;
        if loaded.foreign {
            return Err("The file jobs.log in this folder belongs to something else. Choose an empty folder for the job list.".into());
        }
        // Windows removes this file as soon as it is dropped.
        if !Fresh::new(&results, "probe", "part").is_ok_and(|mut f| own::marked(f.file())) {
            return Err("The job list needs a folder on a drive formatted as NTFS. Elsewhere it cannot tell its own files from yours.".into());
        }
        let place = cache::place(&root);
        // By name only: the queue's folder may since have been moved, or be spelled another way.
        let here = |folder: &Path| match folder.file_name() {
            Some(name) if folder.parent().and_then(Path::file_name).is_some_and(|n| n == "cache") => results.join(name),
            _ => folder.into(), // half a copy on another drive
        };
        if loaded.damaged {
            // The file is about to be written afresh, and what could not be read may be somebody's.
            fs::File::create_new(root.join(format!("jobs.damaged-{}", own::name()))).and_then(|mut to| std::io::copy(&mut fs::File::open(&path)?, &mut to))
                .map_err(|e| format!("The job list is damaged, and a copy of it cannot be saved: {e}"))?;
        }
        let mut q = Inner {
            settings: Settings::default(), items: BTreeMap::new(), waiting: BTreeSet::new(), entries: BTreeMap::new(),
            keys: HashMap::new(), turns: HashMap::new(), served: 0, next: 1, used: 0,
            journal: Journal::none(), dirty: false, unsaved: false, low: None, junk: BTreeMap::new(), sweep: None, blocked: None,
            listeners: Listeners::default(), seq: 0, closing: false,
        };
        for line in loaded.lines {
            match line {
                Line::Next(n) => q.next = q.next.max(n),
                Line::Settings(s) => q.settings = s,
                Line::Add(add) => {
                    let (rec, job) = *add;
                    q.next = q.next.max(rec.id + 1);
                    let uses = cache::uses(&place, &job.config);
                    q.items.insert(rec.id, Item { job, rec, live: None, after: None, uses, active: 0., progress: None, phase: String::new() });
                }
                Line::Set(rec) => {
                    if let Some(item) = q.items.get_mut(&rec.id) {
                        item.rec = rec;
                    }
                }
                Line::Forget(ids) => ids.iter().for_each(|id| {
                    q.items.remove(id);
                }),
                Line::Cache(mut e) => {
                    q.used = q.used.max(e.used);
                    e.folder = here(&e.folder);
                    q.entries.insert(e.id, e);
                }
                Line::Junk(folder) => {
                    q.junk(here(&folder), None, false);
                }
                Line::Keep(folder) => {
                    let folder = here(&folder);
                    // Once the person has moved it away, its list can go.
                    if folder.exists() { q.keep(folder, None) } else { q.junk(folder, None, false) };
                }
                Line::Cleared(folder) => {
                    q.junk.remove(&here(&folder));
                }
                Line::Uncache(id) => {
                    q.entries.remove(&id);
                }
            }
        }
        for item in q.items.values_mut() {
            match &item.job.output {
                Some(o) if item.rec.place.is_empty() => item.rec.place = cache::place(o),
                Some(_) => {}
                None => item.rec.folder = item.rec.folder.as_deref().map(here),
            }
            item.rec.work = item.rec.work.as_deref().map(here);
        }
        if let Some(s) = settings {
            s.check()?;
            q.settings = s;
        }
        let gone: Vec<Entry> = q.entries.extract_if(.., |_, e| !e.folder.is_dir()).map(|e| e.1).collect();
        gone.into_iter().for_each(|e| drop(q.junk(e.folder, None, false))); // its list
        // Killed between keeping a file and naming it. Nothing says what these are, so they are only named.
        let parts = fs::read_dir(&results).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "part"));
        parts.for_each(|p| drop(q.junk(p, None, false)));
        let shared = Shared {
            root: root.clone(), place, inner: Mutex::new(q), wake: Condvar::new(), idle: Condvar::new(),
            trees: Mutex::default(), noted: Condvar::new(), sweeping: AtomicBool::new(false), slow_start_ms: AtomicU64::new(0), other_drive: AtomicBool::new(false),
        };
        {
            let q = &mut *shared.lock();
            shared.recover(q);
            let lines = q.lines();
            q.journal = Journal::create(&path, &lines).map_err(|e| format!("Cannot save the job list: {e}"))?;
            *shared.trees.lock().unwrap() = Trees { on: busy, modes: q.settings.busy.clone(), ..Trees::default() };
            shared.evict(q, None, 0);
        }
        let shared = Arc::new(shared);
        let (decider, teller) = (shared.clone(), shared.clone());
        let threads = vec![std::thread::spawn(move || decider.decide()), std::thread::spawn(move || teller.announce())];
        Ok(Queue { shared, threads: Mutex::new(threads), _lock: lock })
    }

    pub fn add(&self, mut jobs: Vec<Job>) -> Result<Vec<u64>> {
        let settings = self.settings();
        // All that asks the disk comes before the lock.
        let mut looked_up = Vec::new();
        for job in &mut jobs {
            engine_path(&settings, &job.engine)?;
            if job.preset.is_empty() || job.preset.starts_with('-') || !job.config.is_object() {
                return Err("Each job needs a preset, and settings as a JSON object".into());
            }
            if job.kind.is_empty() {
                return Err("Choose at least one kind of work".into());
            }
            if job.time_limit_seconds.is_some_and(|t| t.is_nan() || t <= 0.) {
                return Err("time_limit_seconds must be more than 0".into());
            }
            let mut place = String::new();
            match &mut job.output {
                Some(_) if job.cache => return Err("Choose either an output folder or the cache, not both".into()),
                None if !job.cache => return Err("Choose an output folder, or keep the result in the cache".into()),
                Some(o) => {
                    let full = media_core::local_path(&json!(o))?;
                    // A colon further on names a hidden part of a file, or the same folder once more.
                    if full.components().any(|c| matches!(c, std::path::Component::Normal(n) if n.to_string_lossy().contains(':'))) {
                        return Err("Select a normal absolute local path".into());
                    }
                    *o = std::path::absolute(full).map_err(|e| e.to_string())?;
                    place = cache::place(o);
                    if cache::overlap(&place, &self.shared.place) {
                        return Err("The output folder cannot be inside the job list's own folder, or around it".into());
                    }
                }
                None => {}
            }
            looked_up.push((place, cache::uses(&self.shared.place, &job.config)));
        }
        let now = now_ms();
        let q = &mut *self.shared.lock();
        if q.closing {
            return Err("The job list is closing".into());
        }
        let mut taken = q.taken();
        let outputs = jobs.iter().zip(&looked_up).filter_map(|(j, l)| Some((j.output.as_ref()?, &l.0)));
        if let Some((o, _)) = outputs.into_iter().find(|(_, place)| !taken.insert(place.to_string())) {
            return Err(format!("Another job is already using the output folder {}", o.display()));
        }
        let (places, uses): (Vec<_>, Vec<_>) = looked_up.into_iter().unzip();
        let lines: Vec<Line> = jobs.into_iter().zip(places).enumerate().map(|(n, (job, place))| Line::Add(Box::new((Record {
            id: q.next + n as u64, state: if job.paused { State::Paused } else { State::Queued }, priority: job.priority,
            attempt: 0, failures: 0, disk_failures: 0, interruptions: 0, queued_ms: now, started_ms: 0, ended_ms: 0, retry_ms: 0,
            folder: None, work: None, finished: false, half: None, left: None, place, key: String::new(), cached: false, message: String::new(),
        }, job)))).collect();
        // Accepted means saved. Otherwise nothing is added at all.
        if !q.save(&lines, true) {
            return Err("The job list could not be saved, so nothing was added. Check the free disk space.".into());
        }
        let mut ids = Vec::new();
        for (line, uses) in lines.into_iter().zip(uses) {
            let Line::Add(add) = line else { continue };
            let (rec, job) = *add;
            let (id, state) = (rec.id, rec.state);
            q.items.insert(id, Item { job, rec, live: None, after: None, uses, active: 0., progress: None, phase: String::new() });
            q.set_state(id, state);
            q.next = id + 1;
            self.shared.tell(q, id, "added");
            ids.push(id);
        }
        self.shared.wake.notify_all();
        Ok(ids)
    }

    /// Saved first, then stopped, so a crash cannot bring a cancelled job back. If it could not
    /// be saved, the job is cancelled all the same, and the error says what may happen.
    pub fn cancel(&self, which: &Which) -> Result<usize> {
        let q = &mut *self.shared.lock();
        let ids: Vec<u64> = q.matching(which)?.into_iter().filter(|id| !q.items[id].rec.state.over()).collect();
        let mut lines = Vec::new();
        for id in &ids {
            if let Some(live) = &mut q.items.get_mut(id).unwrap().live {
                live.stop = Some(Stop::Cancel);
            } else {
                lines.extend(self.shared.discard(q, *id));
                q.set_state(*id, State::Cancelled);
            }
        }
        lines.extend(ids.iter().map(|id| Line::Set(q.items[id].lasting())));
        let saved = lines.is_empty() || q.save(&lines, true);
        for id in &ids {
            if q.items[id].live.is_none() {
                self.shared.tell(q, *id, "cancelled");
            } else if let Some(slot) = self.shared.trees.lock().unwrap().running.get(id) {
                slot.tree.kill();
            }
        }
        self.shared.wake.notify_all();
        self.shared.idle.notify_all();
        told(saved, ids.len())
    }

    /// A paused engine stays in memory but gives its place to the next job.
    pub fn pause(&self, which: &Which) -> Result<usize> {
        self.change(which, "paused", |q, id| {
            let item = &q.items[&id];
            let stopping = item.live.as_ref().is_some_and(|l| l.stop.is_some());
            if stopping || !matches!(item.rec.state, State::Queued | State::Running) {
                return false;
            }
            let mut trees = self.shared.trees.lock().unwrap();
            if let Some(slot) = trees.running.get_mut(&id) {
                slot.paused = true;
            }
            if let Some(slot) = trees.running.get(&id) {
                trees.apply(slot, false);
            }
            drop(trees);
            q.rest(&self.shared.trees);
            q.set_state(id, State::Paused);
            q.stop_waiting_for(id); // copies of this work do it themselves
            true
        })
    }

    /// Continues where it stopped as soon as there is a place for it.
    pub fn resume(&self, which: &Which) -> Result<usize> {
        self.change(which, "resumed", |q, id| {
            let item = q.items.get_mut(&id).unwrap();
            if item.rec.state != State::Paused {
                return false;
            }
            (item.rec.interruptions, item.rec.retry_ms) = (0, 0);
            item.rec.message.clear();
            q.set_state(id, State::Queued);
            true
        })
    }

    /// Run failed or cancelled jobs again from a clean count, or one whose cached result was removed.
    pub fn retry(&self, which: &Which) -> Result<usize> {
        let q = &mut *self.shared.lock();
        let mut taken = q.taken();
        for item in q.matching(which)?.iter().map(|id| &q.items[id]).filter(|i| can_rerun(i)) {
            if item.job.output.is_some() && !taken.insert(item.rec.place.clone()) {
                return Err("Another job is already using that output folder".into());
            }
        }
        self.change_in(q, which, "added", |q, id| {
            let item = q.items.get_mut(&id).unwrap();
            if !can_rerun(item) {
                return false;
            }
            let rec = &mut item.rec;
            (rec.cached, rec.folder) = (false, None);
            (rec.failures, rec.disk_failures, rec.interruptions, rec.retry_ms, rec.ended_ms) = (0, 0, 0, 0, 0);
            rec.queued_ms = now_ms();
            rec.message.clear();
            q.set_state(id, State::Queued);
            true
        })
    }

    pub fn set_priority(&self, which: &Which, priority: Priority) -> Result<usize> {
        self.change(which, "priority", |q, id| {
            let rec = &mut q.items.get_mut(&id).unwrap().rec;
            !rec.state.over() && std::mem::replace(&mut rec.priority, priority) != priority
        })
    }

    fn change(&self, which: &Which, name: &str, change: impl FnMut(&mut Inner, u64) -> bool) -> Result<usize> {
        self.change_in(&mut self.shared.lock(), which, name, change)
    }
    fn change_in(&self, q: &mut Inner, which: &Which, name: &str, mut change: impl FnMut(&mut Inner, u64) -> bool) -> Result<usize> {
        let mut ids = q.matching(which)?;
        ids.retain(|id| change(q, *id));
        let lines: Vec<_> = ids.iter().map(|id| Line::Set(q.items[id].lasting())).collect();
        let saved = lines.is_empty() || q.save(&lines, true);
        for id in &ids {
            self.shared.tell(q, *id, name);
        }
        self.shared.wake.notify_all();
        self.shared.idle.notify_all();
        told(saved, ids.len())
    }

    /// A recording or stream is live, or has ended. Everything has already given way when this
    /// returns, and it never waits for the job list, however busy that is. What was held goes on
    /// shortly afterwards, once its files are checked. Without a mode, each kind of work follows
    /// its own setting.
    pub fn busy(&self, on: bool, mode: Option<Busy>) -> Yielded {
        let begin = Instant::now();
        let _first = crate::process::Hurry::new();
        let mut done = Yielded { held: 0, slowed: 0, took: Duration::ZERO };
        let mut trees = self.shared.trees.lock().unwrap();
        (trees.on, trees.mode) = (on, mode);
        for slot in trees.running.values().filter(|s| !s.paused) {
            match trees.apply(slot, false) {
                Level::Hold => done.held += 1,
                Level::Slow => done.slowed += 1,
                Level::Normal => {}
            }
        }
        done.took = begin.elapsed();
        trees.notes.push(json!({"event": "busy", "on": on, "held": done.held, "slowed": done.slowed, "took_us": done.took.as_micros() as u64}));
        self.shared.noted.notify_one();
        done
    }

    /// Never remove this cached result, or allow it again.
    pub fn pin(&self, job: u64, on: bool) -> Result<()> {
        let q = &mut *self.shared.lock();
        let folder = q.items.get(&job).and_then(|i| i.rec.folder.clone());
        let entry = q.entries.values_mut().find(|e| e.id == job || Some(&e.folder) == folder.as_ref()).ok_or("That job has no result in the cache")?;
        entry.pinned = on;
        let line = Line::Cache(entry.clone());
        if !q.save(&[line], true) {
            return Err("The job list could not be saved. Check the free disk space.".into());
        }
        self.shared.evict(q, None, 0);
        Ok(())
    }

    /// Drop finished, failed and cancelled jobs from the list. Their results stay, also one that
    /// could not be put in its place: that is named in left_alone from then on.
    pub fn forget(&self, which: &Which) -> Result<usize> {
        let q = &mut *self.shared.lock();
        let ids: Vec<_> = q.matching(which)?.into_iter().filter(|id| q.items[id].rec.state.over() && q.items[id].live.is_none()).collect();
        let count = ids.len();
        told(self.shared.forget(q, ids), count)
    }

    pub fn settings(&self) -> Settings {
        self.shared.lock().settings.clone()
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        settings.check()?;
        let q = &mut *self.shared.lock();
        if !q.save(&[Line::Settings(settings.clone())], true) {
            return Err("The settings could not be saved. Check the free disk space.".into());
        }
        {
            let mut trees = self.shared.trees.lock().unwrap();
            trees.modes = settings.busy.clone();
            trees.running.values().for_each(|slot| {
                trees.apply(slot, false);
            });
        }
        q.settings = settings;
        q.rest(&self.shared.trees);
        // What they wait for may have been switched off. If not, they soon wait again.
        q.items.values_mut().for_each(|i| i.after = None);
        self.shared.evict(q, None, 0);
        q.emit(json!({"event": "settings", "settings": q.settings}));
        self.shared.wake.notify_all();
        self.shared.idle.notify_all();
        Ok(())
    }

    pub fn snapshot(&self) -> Value {
        self.shared.snapshot(&self.shared.lock())
    }

    pub fn subscribe(&self) -> Events {
        let feed = Arc::new(Feed::default());
        let mut q = self.shared.lock();
        feed.restart(self.shared.snapshot(&q));
        q.listeners.add(&feed);
        // Weak, so a forgotten reader cannot keep the queue's folder locked.
        let shared = Arc::downgrade(&self.shared);
        Events { feed, snapshot: Box::new(move |feed| {
            if let Some(shared) = shared.upgrade() {
                let q = shared.lock();
                feed.restart(shared.snapshot(&q));
            }
        }) }
    }

    /// Wait until nothing is left to do except paused jobs, and jobs of a kind that is switched
    /// off. False when `wait` ran out first.
    pub fn wait_idle(&self, wait: Duration) -> bool {
        let q = self.shared.lock();
        let active = |q: &mut Inner| q.items.keys().any(|id| q.moving(*id));
        !self.shared.idle.wait_timeout_while(q, wait, active).unwrap().1.timed_out()
    }

    /// Stop every engine and keep the unfinished jobs for next time.
    pub fn close(self) {
        self.shut();
    }
    pub(crate) fn shut(&self) {
        let threads = std::mem::take(&mut *self.threads.lock().unwrap());
        if threads.is_empty() {
            return;
        }
        {
            let q = &mut *self.shared.lock();
            q.closing = true;
            let mut trees = self.shared.trees.lock().unwrap();
            trees.closed = true;
            self.shared.noted.notify_all();
            for (id, item) in q.items.iter_mut() {
                if let Some(live) = &mut item.live {
                    live.stop = live.stop.or(Some(Stop::Close));
                    if let Some(slot) = trees.running.get(id) {
                        slot.tree.kill();
                    }
                }
            }
            self.shared.wake.notify_all();
        }
        for thread in threads {
            let _ = thread.join();
        }
        let q = &mut *self.shared.lock();
        if q.unsaved {
            q.tidy();
        }
        if let Some(file) = q.journal.handle() {
            let _ = file.sync_data();
        }
        q.listeners.close();
    }

    /// Test hook: make every write to the state file fail halfway, as a full disk does.
    #[doc(hidden)]
    pub fn pretend_disk_is_full(&self, full: bool) {
        self.shared.lock().journal.full = full;
    }
    /// Test hook: finished results have to be copied to their place, as from one drive to another.
    #[doc(hidden)]
    pub fn pretend_outputs_are_on_another_drive(&self, yes: bool) {
        self.shared.other_drive.store(yes, Ordering::Relaxed);
    }
    /// Test hook: make Windows take this long to start each engine, as a busy PC can.
    #[doc(hidden)]
    pub fn pretend_starting_is_slow(&self, by: Duration) {
        self.shared.slow_start_ms.store(by.as_millis() as u64, Ordering::Relaxed);
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.shut();
    }
}

impl Shared {
    /// Sort out what a crash left behind.
    fn recover(&self, q: &mut Inner) {
        let ids: Vec<u64> = q.items.keys().copied().collect();
        for id in ids {
            let item = q.items.get_mut(&id).unwrap();
            let (rec, cached, resumable) = (&mut item.rec, item.job.cache, item.job.resumable);
            let half = rec.half.take();
            let mut spare = false;
            if rec.state.over() {
                spare = rec.state == State::Cancelled; // just before the crash
                if cached && rec.folder.as_ref().is_some_and(|f| !f.is_dir()) {
                    rec.folder = None; // removed for room just before the crash
                    rec.message = REMOVED.into();
                }
            } else {
                // The engine may have finished without anyone left to write that down. A result
                // that goes elsewhere is found and moved when the job starts again.
                let whole = rec.work.as_ref().and_then(|w| Some((w.clone(), cache::read(w).filter(|l| l.done)?)));
                if let Some((folder, list)) = whole.as_ref().filter(|(w, l)| cached && cache::matches(w, l)) {
                    q.used += 1;
                    q.entries.insert(id, Entry { id, key: rec.key.clone(), folder: folder.clone(), bytes: list.bytes(), used: q.used, pinned: false });
                    (rec.folder, rec.work) = (rec.work.take(), None);
                    rec.message = rec.left.take().map(|f| left_alone(&f)).unwrap_or_default();
                    q.set_state(id, State::Finished);
                } else {
                    let mut state = if rec.state == State::Paused { State::Paused } else { State::Queued };
                    if rec.state == State::Running {
                        rec.interruptions += 1;
                        if rec.interruptions >= MOST_INTERRUPTIONS {
                            state = State::Paused;
                            rec.message = format!("Paused, because Studio stopped unexpectedly {MOST_INTERRUPTIONS} times during this job. Resume it to try again.");
                        }
                    }
                    spare = !resumable && (cached || whole.is_none());
                    q.set_state(id, state);
                }
            }
            // The list is written afresh right after this.
            if spare { self.discard(q, id); }
            if let Some(folder) = half { q.junk(folder, Some(id), false); }
        }
    }
}
