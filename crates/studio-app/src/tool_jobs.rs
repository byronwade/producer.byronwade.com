//! One path for every bundled tool: a listed name in, a private folder per
//! attempt, limits on the whole process tree, and a result that stays with the
//! project that asked for it. crates/CONNECTING.md explains how to add a tool.
use crate::{artifact_dir, movie::{exports::Origin, handoff}, Phase6, StudioResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::Manager;
use uuid::Uuid;

mod carry;
pub(crate) mod assemble;
pub(crate) mod check;
pub(crate) mod color;
mod copies;
mod cut;
pub(crate) mod interchange;
pub(crate) mod library;
pub(crate) mod master;
pub(crate) mod music;
pub(crate) mod notes;
pub(crate) mod proxy;
pub(crate) mod reframe;
pub(crate) mod run;
pub(crate) mod speakers;
pub(crate) mod speech;
pub(crate) mod steady;
pub(crate) mod sync;
pub(crate) mod thumbs;
pub(crate) mod tools;
pub(crate) mod voice;
use run::{Live, Stopped, Used};
use tools::{About, Takes, Tool, Why};

const FORMAT: &str = "producer.tool-job/1";
const RECORD: &str = "record.json";
const MAX_WAITING: usize = 10;
/// For each project. A job that still has files is never dropped.
const MAX_KEPT: usize = 200;
const CLOSED: &str = "Studio closed before this finished.";
const BUSY: &str = "Studio is busy with this project. Try again in a moment.";
const GONE: &str = "This job is no longer in the list.";
const IN_USE: &str = "Another program is using this job's file, or Windows denied access. Try again in a moment.";
const ELSEWHERE: &str = "Another Studio window is working on this. It appears here when it is ready.";
const HELD: &str = "Another program is using the files of an earlier job, so Studio cannot see what it heard. Try again in a moment.";
/// A virus scanner or a backup reads a file for a moment. Wait that long for it.
const PATIENCE: Duration = Duration::from_secs(2);
/// A folder that cannot be read for longer than this does not hold up new work. It is still
/// not a leftover: words that a person corrected can be in it.
const STUCK: Duration = Duration::from_secs(30);
/// For one record.
const LARGEST: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status { Queued, Running, Done, Failed, Cancelled, Interrupted }
impl Status {
    fn open(self) -> bool { matches!(self, Self::Queued | Self::Running) }
}
/// Kept in the job's own folder. It holds no path, only a sealed ticket.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: String,
    id: String,
    tool: String,
    project: String,
    /// The media ID or export job the person used this on.
    subject: String,
    about: About,
    asked: Value,
    source: Value,
    /// Optional verified reference media for tools such as shot matching and look copying.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    reference: Value,
    /// Optional verified secondary media sources for multi-track tools such as mix assistant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<Value>,
    status: Status,
    created: String,
    seconds: f64,
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Option<String>,
    /// The program's own words, without paths.
    #[serde(default)]
    detail: Option<String>,
    /// The source cannot be opened, so the same job cannot work.
    #[serde(default)]
    unreadable: bool,
    /// The words a person corrected. Only for a job that heard words.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    edits: Value,
    /// An earlier job of the same kind whose finished parts can be used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(default)]
    peak_memory: u64,
    #[serde(default)]
    processes: u32,
}
impl Record {
    /// Whether this is about the same recording. A clip that is pasted into another timeline gets
    /// a new media ID for the same file, and what a person corrected in its words goes with the
    /// file. Several microphones can record files of one size at one time, so the name counts too.
    fn of_same(&self, subject: &str, source: &Value, title: &str) -> bool {
        self.subject == subject || self.about.title == title && ["size", "modified"].iter().all(|k| !source[k].is_null() && self.source[k] == source[k])
    }
}
struct Job {
    record: Record,
    folder: PathBuf,
    stop: Arc<AtomicBool>,
    live: Arc<Mutex<Live>>,
    begun: Option<Instant>,
    /// Held while this Studio owns the job, so a second one leaves it alone.
    hold: Option<File>,
    /// Finished, but the disk still says it is running.
    unsaved: bool,
    resumable: bool,
}
fn check_resumable(record: &Record, folder: &Path) -> bool {
    record.tool == speech::TOOL
        && record.status == Status::Interrupted
        && folder.join("work/parts/00000.json").is_file()
}
impl Job {
    fn new(record: Record, folder: PathBuf, hold: Option<File>) -> Self {
        let resumable = check_resumable(&record, &folder);
        Self {
            record,
            folder,
            stop: Default::default(),
            live: Default::default(),
            begun: None,
            hold,
            unsaved: false,
            resumable,
        }
    }
    fn files(&self) -> &[Value] {
        self.record.result["files"].as_array().map_or(&[], Vec::as_slice)
    }
    /// Hours of listening are worth more than a few small files.
    fn resumable(&self) -> bool {
        self.resumable
    }
    fn view(&self) -> Value {
        let r = &self.record;
        let result = if r.tool == speech::TOOL { speech::brief(&r.result, &r.edits) } else { r.result.clone() };
        let live = self.live.lock().map(|l| l.clone()).unwrap_or_default();
        let running = r.status == Status::Running;
        json!({
            "id":r.id, "tool":r.tool, "subject":r.subject, "title":r.about.title, "status":r.status,
            "created":r.created, "asked":r.asked, "source":{"size":r.source["size"],"modified":r.source["modified"]},
            "reference":if r.reference.is_null() { Value::Null } else { json!({"id":r.reference["id"],"size":r.reference["size"],"modified":r.reference["modified"]}) },
            "sources":r.sources.iter().map(|s| json!({"id":s["id"],"size":s["size"],"modified":s["modified"]})).collect::<Vec<_>>(),
            "result":result, "resumable":!r.status.open() && self.resumable(), "error":r.error,
            "detail":r.detail, "unreadable":r.unreadable, "unsaved":self.unsaved,
            "bytes":self.files().iter().filter_map(|f| f["bytes"].as_u64()).sum::<u64>(),
            "seconds":self.begun.filter(|_|running).map_or(r.seconds, |t| t.elapsed().as_secs_f64()),
            "stage":running.then(|| live.stage.or_else(|| tools::find(&r.tool).ok().map(|t| t.stage.to_owned()))),
            "progress":live.progress.filter(|_|running),
        })
    }
    fn save(&self) -> StudioResult<()> {
        store(&self.folder, &self.record, Duration::ZERO)
    }
    fn finish(&mut self, status: Status, error: Option<String>) {
        self.record.status = status;
        self.record.error = error;
        if let Some(t) = self.begun.take() { self.record.seconds = t.elapsed().as_secs_f64(); }
        self.resumable = check_resumable(&self.record, &self.folder);
        self.unsaved = true;
        self.settle();
    }
    /// Write the outcome, and only then let go of what could rebuild it. A full
    /// or locked drive is tried again each time the page asks for the list.
    fn settle(&mut self) {
        if !self.unsaved || self.save().is_err() { return; }
        self.unsaved = false;
        let mut keep: Vec<String> = self.files().iter().filter_map(|f| f["name"].as_str().map(str::to_owned)).collect();
        if self.record.tool == reframe::TRACK && self.record.status == Status::Done {
            keep.push(reframe::TRACK_FILE.to_owned());
        }
        if self.record.tool == speakers::TOOL && self.record.status == Status::Done {
            keep.push(speakers::SPEAKERS_FILE.to_owned());
        }
        if self.record.tool == proxy::MAKE
            && self.record.status == Status::Done
            && self.record.result["discarded"] != true
        {
            keep.push(proxy::RECEIPT_FILE.to_owned());
        }
        if self.record.tool == thumbs::DESIGN && self.record.status == Status::Done {
            keep.push(thumbs::PRIVATE_DIR.to_owned());
        }
        if self.record.tool == master::BUILD && self.record.status == Status::Done {
            keep.push(master::MANIFEST_FILE.to_owned());
            keep.push(master::FRAMES_CSV_FILE.to_owned());
        }
        if !self.resumable() { clear(&self.folder, &keep); }
        self.hold = None;
    }
    /// The same Studio or an earlier one stopped before the outcome was written.
    fn recover(&mut self) {
        let files = self.folder.join("files");
        let answer = || {
            let file = self.folder.join("work/receipt.json");
            if fs::metadata(&file).ok()?.len() > 16 * 1024 * 1024 { return None; }
            handoff::linked(&self.record.source).ok()?;
            if !self.record.reference.is_null() {
                handoff::linked(&self.record.reference).ok()?;
            }
            for s in &self.record.sources {
                handoff::linked(s).ok()?;
            }
            let raw: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
            let tool = tools::find(&self.record.tool).ok()?;
            (tool.result)(&raw, &self.record.about, &files).ok().filter(|r| !failed(tool, r))
        };
        if let Some(result) = answer() {
            self.record.result = result;
            return self.finish(Status::Done, None);
        }
        self.record.result = tools::kept(&self.record.asked, &files);
        self.finish(Status::Interrupted, Some(CLOSED.into()));
    }
}
/// Ask again until it works or `wait` is over. Not for a list the page waits on.
/// On a full PC everything can stand still for seconds, and whatever is in the way with it.
/// So one look never uses up more than a small part of the wait.
fn again<T>(wait: Duration, mut ask: impl FnMut() -> Result<T, (bool, String)>) -> StudioResult<T> {
    let mut left = wait;
    loop {
        let began = Instant::now();
        match ask() {
            Ok(got) => return Ok(got),
            Err((later, e)) if !later || left.is_zero() => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(60)),
        }
        left = left.saturating_sub(began.elapsed().min(Duration::from_millis(250)));
    }
}
/// Windows does not replace a file that another program has open, and says why.
fn store(folder: &Path, record: &Record, wait: Duration) -> StudioResult<()> {
    let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    // It could not be read again.
    if bytes.len() > LARGEST { return Err("There is no room for more in this job.".into()); }
    again(wait, || crate::productions::replace(&folder.join(RECORD), &bytes).map_err(|e| match e.raw_os_error() {
        // Access denied, in use, and locked.
        Some(5 | 32 | 33) => (true, IN_USE.into()),
        Some(39 | 112) => (false, "The drive is full. Free some space and try again.".into()),
        _ => (false, format!("Studio could not save this job. {e}")),
    }))
}
/// A tool that makes files and made none did not work, whatever it answered.
fn failed(tool: &Tool, result: &Value) -> bool {
    tool.makes_files && result["files"].as_array().is_none_or(Vec::is_empty)
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}
/// A job's folder, or the folder of all jobs, can become a link after the list
/// was read. What lies behind it is not Studio's to delete.
fn apart(folder: &Path) -> StudioResult<()> {
    if folder.ancestors().take(2).any(is_link) { Err(crate::linked_media::LINKED.into()) } else { Ok(()) }
}

/// Remove what an attempt left, except the finished files named in `keep`.
/// Only its own two folders, and never through a link.
fn clear(folder: &Path, keep: &[String]) {
    if apart(folder).is_err() { return; }
    let files = folder.join("files");
    if !keep.is_empty() {
        if !fs::symlink_metadata(&files).is_ok_and(|m| m.is_dir() && !m.is_symlink()) { return; }
        for item in fs::read_dir(&files).into_iter().flatten().flatten() {
            if !item.file_name().to_str().is_some_and(|n| keep.iter().any(|k| k == n)) { let _ = fs::remove_file(item.path()); }
        }
    }
    for part in if keep.is_empty() { &["work", "files"][..] } else { &["work"][..] } {
        let part = folder.join(part);
        for _ in 0..20 {
            if !fs::symlink_metadata(&part).is_ok_and(|m| m.is_dir() && !m.is_symlink()) { break; }
            if fs::remove_dir_all(&part).is_ok() { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
fn storage(root: &Path) -> StudioResult<PathBuf> {
    let base = artifact_dir(root);
    let dir = base.join("producer-jobs");
    fs::create_dir_all(&dir).map_err(|_| "Studio cannot write to its library.")?;
    let real = |p: &Path| p.canonicalize().map_err(|_| "The Studio library is unavailable.".to_owned());
    if is_link(&dir) || real(&dir)?.parent() != Some(real(&base)?.as_path()) {
        return Err("Choose an ordinary folder inside the Studio library.".into());
    }
    Ok(dir)
}
/// Every attempt gets a folder that did not exist before.
fn fresh(root: &Path) -> StudioResult<(String, PathBuf, File)> {
    let id = Uuid::new_v4().to_string();
    let folder = storage(root)?.join(&id);
    let make = |p: &Path| fs::create_dir(p).map_err(|_| "Studio cannot write to its library.".to_owned());
    make(&folder)?;
    let rest = || {
        crate::security::private_path(&folder, true)?;
        make(&folder.join("work"))?;
        make(&folder.join("files"))?;
        claim(&folder)
    };
    match rest() {
        Ok(hold) => Ok((id, folder, hold)),
        Err(e) => {
            clear(&folder, &[]);
            let _ = fs::remove_dir(&folder);
            Err(e)
        }
    }
}
fn claim(folder: &Path) -> StudioResult<File> {
    let file = File::options().create(true).truncate(false).write(true).open(folder.join("job.lock"))
        .map_err(|_| "Studio cannot write to its library.")?;
    file.try_lock().map_err(|_| "Another Studio window is using this job.")?;
    Ok(file)
}
/// Two Studios that start the same thing at the same moment make one job, not two.
fn alone(dir: &Path) -> Result<File, (bool, String)> {
    let file = File::options().create(true).truncate(false).write(true).open(dir.join("start.lock"))
        .map_err(|_| (true, "Studio cannot write to its library.".to_owned()))?;
    file.try_lock().map_err(|_| (true, "Another Studio window is starting a job. Try again in a moment.".to_owned()))?;
    Ok(file)
}
/// Take a whole job folder away. The caller has asked the person.
fn discard(folder: &Path, hold: File) -> StudioResult<()> {
    apart(folder)?;
    clear(folder, &[]);
    drop(hold);
    for name in [RECORD, "job.lock"] { let _ = fs::remove_file(folder.join(name)); }
    fs::remove_dir(folder).map_err(|_| "Some of these files are in use. Close them and try again.".into())
}
/// Free space on the library's drive, minus what a job needs and must leave.
fn enough(root: &Path, need: u64, reserve: u64) -> StudioResult<()> {
    let short = crate::storage::free(root).map_or(0, |free| need.saturating_add(reserve).saturating_sub(free));
    if short == 0 { return Ok(()); }
    let gb = |n: u64| format!("{:.1} GB", (n as f64 / 1e9).max(0.1));
    Err(if need > 1_000_000_000 {
        format!("This needs about {} and has to leave some room for recording. Free about {} on this drive first, or choose fewer versions.", gb(need), gb(short))
    } else {
        format!("The drive is almost full. Free about {} first.", gb(short))
    })
}
/// What a job folder says. A record that cannot be read now is not a record that is gone.
enum Found {
    Whole(Box<Record>),
    /// Closed to Studio: a program has it open, or Windows denies access.
    Held,
    /// There is no record, or not yet.
    Empty,
    Broken,
}
fn examine(folder: &Path) -> Found {
    let file = folder.join(RECORD);
    let bytes = fs::metadata(&file).and_then(|m| if m.len() > LARGEST as u64 { Ok(None) } else { fs::read(&file).map(Some) });
    read_record(folder, bytes)
}
fn migrate_legacy_record(record: &mut Record) {
    match record.tool.as_str() {
        "auto_color" => {
            record.tool = color::AUTO.into();
            if let Value::Object(asked) = &mut record.asked {
                for key in ["white_balance", "exposure", "strength"] {
                    if asked.get(key).is_some_and(Value::is_null) {
                        asked.remove(key);
                    }
                }
            }
        }
        "beats" => {
            record.tool = sync::BEATS.into();
            if let Value::Object(asked) = &mut record.asked {
                for key in ["audio_track", "min_bpm", "max_bpm"] {
                    if asked.get(key).is_some_and(Value::is_null) {
                        asked.remove(key);
                    }
                }
                if !asked.contains_key("audio_track") {
                    asked.insert("audio_track".into(), json!(0));
                }
            }
            if let Value::Object(res) = &mut record.result {
                let dur = res
                    .get("duration")
                    .and_then(Value::as_f64)
                    .filter(|n| n.is_finite() && *n >= 0.0);
                if res.get("seconds").is_none_or(Value::is_null) {
                    if let Some(d) = dur {
                        res.insert("seconds".into(), json!(d));
                    }
                }
                if !res.contains_key("guided") {
                    res.insert("guided".into(), json!(false));
                }
                if res.get("steady_seconds").is_none_or(Value::is_null) {
                    let steady = if res.get("steady_beat") == Some(&Value::Bool(true)) {
                        let mut has_section = false;
                        let mut sum = 0.0;
                        if let Some(sections) = res.get("sections").and_then(Value::as_array) {
                            for s in sections {
                                let start = s
                                    .get("start")
                                    .and_then(Value::as_f64)
                                    .filter(|n| n.is_finite() && *n >= 0.0);
                                let end = s
                                    .get("end")
                                    .and_then(Value::as_f64)
                                    .filter(|n| n.is_finite());
                                if let (Some(a), Some(b)) = (start, end) {
                                    if b >= a {
                                        has_section = true;
                                        sum += b - a;
                                    }
                                }
                            }
                        }
                        if has_section {
                            sum
                        } else {
                            res.get("seconds")
                                .and_then(Value::as_f64)
                                .or(dur)
                                .filter(|n| n.is_finite() && *n >= 0.0)
                                .unwrap_or(0.0)
                        }
                    } else {
                        0.0
                    };
                    res.insert("steady_seconds".into(), json!(steady));
                }
                if !res.contains_key("tempo") {
                    let tempo = res
                        .get("bpm")
                        .and_then(Value::as_f64)
                        .filter(|n| n.is_finite() && *n > 0.0)
                        .map_or_else(
                            || json!([]),
                            |bpm| json!([{"seconds": 0.0, "bpm": bpm}]),
                        );
                    res.insert("tempo".into(), tempo);
                }
            }
        }
        _ => {}
    }
}
fn read_record(folder: &Path, bytes: std::io::Result<Option<Vec<u8>>>) -> Found {
    let bytes = match bytes {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Found::Broken,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Found::Empty,
        Err(_) => return Found::Held,
    };
    let Ok(mut record) = serde_json::from_slice::<Record>(&bytes) else { return Found::Broken };
    migrate_legacy_record(&mut record);
    let own = Uuid::parse_str(&record.id).is_ok() && folder.file_name().and_then(|n| n.to_str()) == Some(&record.id);
    if own && record.format == FORMAT && tools::find(&record.tool).is_ok() { Found::Whole(Box::new(record)) } else { Found::Broken }
}
fn read(folder: &Path) -> Option<Record> {
    if fs::symlink_metadata(folder).ok()?.is_symlink() { return None; }
    match examine(folder) { Found::Whole(record) => Some(*record), _ => None }
}
pub(super) fn verified_track_job(job_folder: &Path, project: &str, subject: &str, source: &Value) -> bool {
    let Some(r) = read(job_folder) else { return false };
    if r.project != project || r.tool != reframe::TRACK || r.status != Status::Done {
        return false;
    }
    r.subject == subject
        || ["size", "modified"]
            .iter()
            .all(|k| !source[k].is_null() && r.source[k] == source[k])
}
pub(super) fn verified_speakers_job(job_folder: &Path, project: &str, subject: &str, source: &Value) -> bool {
    let Some(r) = read(job_folder) else { return false };
    if r.project != project || r.tool != speakers::TOOL || r.status != Status::Done {
        return false;
    }
    r.subject == subject
        || ["size", "modified"]
            .iter()
            .all(|k| !source[k].is_null() && r.source[k] == source[k])
}
/// Another Studio is still making this folder, or at work in it.
fn unfinished(folder: &Path) -> bool {
    let young = fs::metadata(folder).and_then(|m| m.created()).map_or(true, |t| t.elapsed().map_or(true, |t| t < 2 * STUCK));
    young || File::options().write(true).open(folder.join("job.lock")).is_ok_and(|lock| lock.try_lock().is_err())
}

#[derive(Default)]
struct Shelf {
    root: Option<PathBuf>,
    jobs: Vec<Job>,
    /// What another Studio is working on. This one only looks.
    away: Vec<Job>,
    working: bool,
    /// Job folders that no longer say what they are, with their size.
    lost: Vec<(PathBuf, u64)>,
    /// A broken record can still contain edits. Keep it, and check for a restored
    /// copy without parsing the same damaged file on every page refresh.
    damaged: HashMap<String, (Option<(u64, std::time::SystemTime)>, Instant)>,
    /// Folders that said what they are. They are not read again.
    seen: HashSet<String>,
    /// Folders that cannot be read now, and since when.
    held: HashMap<String, Instant>,
    /// Since when the words of the first project could not be copied.
    late: Option<Instant>,
    /// Stops the question about a cut that is being worked out. Only the newest one counts.
    quick: Option<Arc<AtomicBool>>,
}
impl Shelf {
    /// See what the library holds now. Another Studio adds jobs, finishes them and takes them
    /// away, and a program can keep a record closed for a while. So this is asked every time,
    /// and only what is new is read. A job that was running when Studio stopped keeps what it
    /// finished. It is never continued in the same folder.
    fn look(&mut self, root: &Path) -> StudioResult<()> {
        if self.root.as_deref() != Some(root) { *self = Self { working: self.working, ..Self::default() }; }
        let list = fs::read_dir(storage(root)?).map_err(|_| "The Studio library is unavailable.")?;
        let (mut here, mut found) = (HashSet::new(), Vec::new());
        self.away.clear();
        for item in list.flatten().take(20000) {
            let (folder, name) = (item.path(), item.file_name().to_string_lossy().into_owned());
            if Uuid::parse_str(&name).is_err() || !item.file_type().is_ok_and(|t| t.is_dir()) { continue; }
            here.insert(name.clone());
            if self.seen.contains(&name) { continue; }
            let stamp = || fs::metadata(folder.join(RECORD)).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
            if let Some((was, since)) = self.damaged.get(&name) {
                if since.elapsed() < Duration::from_secs(4) && stamp().as_ref() == was.as_ref() { continue; }
                self.damaged.remove(&name);
            }
            match examine(&folder) {
                Found::Whole(record) if !record.status.open() => found.push(Job::new(*record, folder, None)),
                Found::Whole(record) => {
                    // Held by a second Studio that is still working on it.
                    let Ok(hold) = claim(&folder) else {
                        self.away.push(Job::new(*record, folder, None));
                        continue;
                    };
                    #[cfg(all(windows, test))]
                    tests::between(&folder);
                    // It may have finished between the first look and the lock.
                    let Some(record) = read(&folder) else { continue };
                    let open = record.status.open();
                    let mut job = Job::new(record, folder, open.then_some(hold));
                    if open { job.recover(); }
                    found.push(job);
                }
                Found::Held => {
                    self.held.entry(name).or_insert_with(Instant::now);
                    continue;
                }
                Found::Broken => {
                    self.held.remove(&name);
                    self.damaged.insert(name, (stamp(), Instant::now()));
                    continue;
                }
                Found::Empty if unfinished(&folder) => continue,
                // Studio's other processing keeps its results in this place too. Those are no leftovers.
                Found::Empty if !["work", "files"].iter().any(|part| folder.join(part).is_dir()) => {}
                _ => {
                    let size = run::size(&folder, &mut 20000);
                    self.lost.push((folder, size));
                }
            }
            self.held.remove(&name);
            self.seen.insert(name);
        }
        let there = |folder: &Path| folder.file_name().and_then(|n| n.to_str()).is_some_and(|n| here.contains(n)) || folder.exists();
        self.jobs.retain(|j| j.record.status.open() || j.unsaved || there(&j.folder));
        self.lost.retain(|l| there(&l.0));
        self.seen.retain(|name| here.contains(name));
        self.held.retain(|name, _| here.contains(name));
        self.damaged.retain(|name, _| here.contains(name));
        if !found.is_empty() {
            self.jobs.append(&mut found);
            self.jobs.sort_by(|a, b| (&a.record.created, &a.record.id).cmp(&(&b.record.created, &b.record.id)));
            self.trim();
        }
        self.root = Some(root.to_owned());
        Ok(())
    }
    /// How many jobs could still turn up, because something keeps them closed at the moment.
    fn waiting(&self) -> usize { self.held.values().chain(&self.late).filter(|since| since.elapsed() < STUCK).count() }
    /// How many of them stay closed. New work goes on without what is in them, so the page says so.
    fn closed(&self) -> usize { self.damaged.len() + self.held.values().chain(&self.late).filter(|since| since.elapsed() >= STUCK).count() }
    /// Keep the newest of each project, and everything that still has files.
    fn trim(&mut self) {
        let mut count = HashMap::<String, usize>::new();
        let mut stay: Vec<bool> = self.jobs.iter().rev().map(|j| {
            let n = count.entry(j.record.project.clone()).or_default();
            *n += 1;
            *n <= MAX_KEPT || j.record.status.open() || j.unsaved || !j.files().is_empty() || j.record.tool == speech::TOOL && j.record.status == Status::Done
        }).collect();
        self.jobs.retain(|_| stay.pop().unwrap_or(true));
    }
    /// A waiting job names the one that is really in front of it.
    fn show(&self, job: &Job) -> Value {
        let mut view = job.view();
        let elsewhere = self.away.iter().any(|j| j.record.id == job.record.id);
        view["elsewhere"] = elsewhere.into();
        if job.record.status == Status::Queued && !elsewhere {
            view["behind"] = self.jobs.iter().find(|j| j.record.status == Status::Running)
                .map(|j| json!({"id":j.record.id,"tool":j.record.tool,"title":j.record.about.title,"own":j.record.project == job.record.project})).into();
        }
        view
    }
    fn job(&mut self, id: &Value, project: &str) -> StudioResult<&mut Job> {
        let this = |j: &Job| Some(j.record.id.as_str()) == id.as_str() && j.record.project == project;
        if self.away.iter().any(this) { return Err(ELSEWHERE.into()); }
        self.jobs.iter_mut().find(|j| this(j)).ok_or(GONE.into())
    }
}

struct Request {
    tool: &'static Tool,
    source: handoff::Source,
    subject: String,
    reference: Option<(String, handoff::Source)>,
    sources: Vec<(String, handoff::Source)>,
    about: About,
    asked: Value,
    /// The interrupted job this one continues.
    from: Option<String>,
    /// Even when the answer is there already.
    again: bool,
}

/// All tool jobs of this Studio. Clones share one queue.
#[derive(Clone, Default)]
pub struct Desk(Arc<Mutex<Shelf>>);
type Play = fn(&Path, &Path, &Tool, &Value, &AtomicBool, &Mutex<Live>) -> (Result<Value, Stopped>, Used);

impl Desk {
    fn shelf(&self, root: &Path) -> StudioResult<std::sync::MutexGuard<'_, Shelf>> {
        let mut shelf = self.0.lock().map_err(|_| "Reopen Studio before continuing.")?;
        let known = shelf.root.as_deref() == Some(root);
        // When the folder cannot be listed for a moment, what is known still counts.
        shelf.look(root).or_else(|e| if known { Ok(()) } else { Err(e) })?;
        shelf.jobs.iter_mut().for_each(Job::settle);
        Ok(shelf)
    }
    fn add(&self, root: &Path, project: &str, ask: Request, play: Play) -> StudioResult<Value> {
        // Refuse a bad request before anything is written.
        (ask.tool.settings)(&ask.asked, &ask.about)?;
        let dir = storage(root)?;
        enough(&dir, (ask.tool.need)(&ask.asked, &ask.about), ask.tool.limits.reserve)?;
        let _alone = again(2 * PATIENCE, || alone(&dir))?;
        let once = ask.tool.id == speech::TOOL && !ask.again;
        let mut shelf = again(PATIENCE, || {
            let shelf = self.shelf(root).map_err(|e| (false, e))?;
            // These very words could be in a folder that cannot be read now.
            if once && shelf.waiting() > 0 { Err((true, HELD.into())) } else { Ok(shelf) }
        })?;
        let source = ask.source.asset()?;
        let reference = match ask.reference {
            Some((id, src)) => {
                let mut ref_asset = src.asset()?;
                ref_asset["id"] = json!(id);
                ref_asset
            }
            None => Value::Null,
        };
        let sources_val: Vec<Value> = ask
            .sources
            .into_iter()
            .map(|(id, src)| {
                let mut item = src.asset()?;
                item["id"] = json!(id);
                Ok::<_, String>(item)
            })
            .collect::<StudioResult<_>>()?;
        // Only words are about the file alone. Cuts and versions stay with the clip they were made for.
        let same = |j: &Job| j.record.project == project && j.record.tool == ask.tool.id
            && if ask.tool.id == speech::TOOL { j.record.of_same(&ask.subject, &source, &ask.about.title) } else { j.record.subject == ask.subject };
        let same_ref = |j: &Job| {
            j.record.reference.is_null() == reference.is_null()
                && (reference.is_null()
                    || ["id", "size", "modified"].iter().all(|k| j.record.reference[k] == reference[k]))
        };
        let same_sources = |j: &Job| {
            j.record.sources.len() == sources_val.len()
                && j.record.sources.iter().zip(&sources_val).all(|(a, b)| {
                    ["id", "size", "modified"].iter().all(|k| a[k] == b[k])
                })
        };
        let twin = shelf.jobs.iter().chain(&shelf.away).find(|j| same(j) && same_ref(j) && same_sources(j) && j.record.status.open() && j.record.asked == ask.asked);
        if let Some(job) = twin { return Ok(shelf.show(job)); }
        let heard = shelf.jobs.iter().rev().find(|j| once && same(j) && j.record.status == Status::Done && speech::answers(&j.record.asked, &ask.asked)
            && ["size", "modified"].iter().all(|k| j.record.source[k] == source[k]));
        if let Some(job) = heard { return Ok(shelf.show(job)); }
        if shelf.jobs.iter().filter(|j| j.record.status.open()).count() >= MAX_WAITING {
            return Err("Ten jobs are already waiting. Let one finish first.".into());
        }
        let (id, folder, hold) = fresh(root)?;
        let job = Job::new(
            Record {
                format: FORMAT.into(), id, tool: ask.tool.id.into(), project: project.into(), subject: ask.subject,
                about: ask.about, asked: ask.asked, source, reference, sources: sources_val, status: Status::Queued,
                created: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                seconds: 0., result: Value::Null, error: None, detail: None, unreadable: false, edits: Value::Null, from: ask.from, peak_memory: 0, processes: 0,
            },
            folder, Some(hold),
        );
        if let Err(e) = store(&job.folder, &job.record, PATIENCE) {
            let Job { folder, hold, .. } = job;
            if let Some(hold) = hold { let _ = discard(&folder, hold); }
            return Err(e);
        }
        let view = shelf.show(&job);
        shelf.seen.insert(job.record.id.clone());
        shelf.jobs.push(job);
        shelf.trim();
        if !shelf.working {
            let (desk, root) = (self.clone(), root.to_owned());
            shelf.working = true;
            if std::thread::Builder::new().name("studio-tools".into()).spawn(move || desk.work(&root, play)).is_err() {
                shelf.working = false;
                if let Some(mut job) = shelf.jobs.pop() { job.finish(Status::Failed, None); }
                return Err("Studio could not start this job. Try again.".into());
            }
        }
        Ok(view)
    }
    /// One at a time, in order, on its own thread.
    fn work(&self, root: &Path, play: Play) {
        loop {
            let (id, folder, tool, record, stop, live) = {
                let Ok(mut shelf) = self.0.lock() else { return };
                let Some(job) = shelf.jobs.iter_mut().find(|j| j.record.status == Status::Queued) else {
                    shelf.working = false;
                    return;
                };
                let Ok(tool) = tools::find(&job.record.tool) else {
                    job.finish(Status::Failed, Some("Choose a tool in Studio.".into()));
                    continue;
                };
                job.record.status = Status::Running;
                job.resumable = false;
                job.begun = Some(Instant::now());
                (job.record.id.clone(), job.folder.clone(), tool, job.record.clone(), job.stop.clone(), job.live.clone())
            };
            // Waiting and running are the same to a later Studio, so work never depends on this.
            let _ = store(&folder, &record, PATIENCE);
            let (outcome, kept, used) = attempt(root, &folder, tool, &record, &stop, &live, play);
            let Ok(mut shelf) = self.0.lock() else { return };
            // The record already names its project. Whatever is open now does not matter.
            let Some(job) = shelf.jobs.iter_mut().find(|j| j.record.id == id) else { continue };
            let mut done = None;
            (job.record.peak_memory, job.record.processes) = (used.memory, used.processes);
            match outcome {
                Ok(result) => {
                    done = record.from.clone();
                    let none = failed(tool, &result);
                    let why = &result["failed"][0];
                    let same = result["failed"].as_array().is_some_and(|f| f.iter().all(|x| x["error"] == why["error"]));
                    let error = if same { why["error"].as_str() } else { None }.unwrap_or("None of the versions could be made.").to_owned();
                    if none { job.record.detail = why["detail"].as_str().filter(|_| same).map(str::to_owned); }
                    job.record.result = result;
                    if none { job.finish(Status::Failed, Some(error)); } else { job.finish(Status::Done, None); }
                }
                Err(why) => {
                    job.record.result = kept;
                    match why {
                        Stopped::Cancelled => job.finish(Status::Cancelled, None),
                        Stopped::Closing => job.finish(Status::Interrupted, Some(CLOSED.into())),
                        Stopped::Failed(raw) => {
                            if record.tool == speech::TOOL {
                                speech::invalidate_setup_cache();
                            }
                            // Parts that cannot be used once will not be usable later.
                            done = record.from.clone();
                            let Why { text, detail, unreadable } = tools::explain(tool.takes, &raw);
                            (job.record.detail, job.record.unreadable) = (detail, unreadable);
                            job.finish(Status::Failed, Some(text));
                        }
                    }
                }
            }
            // Every earlier attempt this one was built on, back to the first.
            while let Some(prev_id) = done.take() {
                if let Some(old) = shelf
                    .jobs
                    .iter_mut()
                    .find(|j| j.record.id == prev_id && !j.record.status.open())
                {
                    clear(&old.folder, &[]);
                    old.resumable = false;
                    done = old.record.from.clone();
                }
            }
        }
    }
    fn cancel(&self, root: &Path, project: &str, id: &Value) -> StudioResult<Value> {
        let mut shelf = self.shelf(root)?;
        let job = shelf.job(id, project)?;
        match job.record.status {
            Status::Queued => job.finish(Status::Cancelled, None),
            Status::Running => job.stop.store(true, Ordering::Release),
            _ => {}
        }
        Ok(job.view())
    }
    /// Take one finished job and its files away.
    fn remove(&self, root: &Path, project: &str, id: &Value) -> StudioResult<Value> {
        let mut shelf = self.shelf(root)?;
        let job = shelf.job(id, project)?;
        if job.record.status.open() { return Err("Cancel this first.".into()); }
        // Before the lock file: that one would also be written behind the link.
        apart(&job.folder)?;
        let hold = match job.hold.take() { Some(hold) => hold, None => claim(&job.folder)? };
        let (folder, id) = (job.folder.clone(), job.record.id.clone());
        let gone = discard(&folder, hold);
        // Without its record it could not be listed again, so it counts as lost.
        if gone.is_err() {
            let size = run::size(&folder, &mut 20000);
            shelf.lost.push((folder, size));
        }
        shelf.jobs.retain(|j| j.record.id != id);
        gone.map(|()| json!({"removed":true}))
    }
    /// Take away the folders that no longer say what they are.
    fn remove_lost(&self, root: &Path) -> StudioResult<Value> {
        let mut shelf = self.shelf(root)?;
        let mut busy = false;
        // All of them moved away together: nothing here can be removed now.
        if shelf.lost.first().and_then(|(folder, _)| folder.parent()).is_some_and(is_link) { return Err(crate::linked_media::LINKED.into()); }
        for (folder, size) in std::mem::take(&mut shelf.lost) {
            // One that became a link is not Studio's any more. It stays, and leaves the list.
            if apart(&folder).is_err() { continue; }
            let left = match examine(&folder) {
                // It can be read after all, so the next look lists it.
                Found::Whole(record) => { shelf.seen.remove(&record.id); false }
                Found::Held => true,
                // A record appeared after this folder was listed. Never delete it
                // as debris, even if it cannot be decoded.
                Found::Broken => {
                    if let Some(name) = folder.file_name().and_then(|n| n.to_str()) { shelf.seen.remove(name); }
                    false
                }
                _ => folder.exists() && !claim(&folder).is_ok_and(|hold| discard(&folder, hold).is_ok()),
            };
            busy |= left;
            if left { shelf.lost.push((folder, size)); }
        }
        if busy { return Err("Some of these files are in use. Close them and try again.".into()); }
        Ok(json!({"removed":true}))
    }
    fn list(&self, root: &Path, project: &str) -> StudioResult<Value> {
        let shelf = self.shelf(root)?;
        let mut jobs: Vec<_> = shelf.jobs.iter().rev().chain(&shelf.away).filter(|j| j.record.project == project).collect();
        jobs.sort_by(|a, b| b.record.created.cmp(&a.record.created));
        Ok(json!({"project":project,"jobs":jobs.into_iter().map(|j| shelf.show(j)).collect::<Vec<_>>(),"held":shelf.waiting(),"closed":shelf.closed(),
            "lost":{"count":shelf.lost.len(),"bytes":shelf.lost.iter().map(|l| l.1).sum::<u64>()}}))
    }
    /// A finished job that heard words, after every earlier one of the same recording, as they
    /// are on the disk now. Another Studio may have corrected them since this one looked.
    fn heard(&self, root: &Path, project: &str, id: &Value) -> StudioResult<Vec<(PathBuf, Record)>> {
        again(PATIENCE, || {
            let mut shelf = self.shelf(root).map_err(|e| (false, e))?;
            let this = shelf.job(id, project).map_err(|e| (false, e))?.record.clone();
            let same = |r: &Record| r.tool == speech::TOOL && r.status == Status::Done && r.project == project && r.of_same(&this.subject, &this.source, &this.about.title) && speech::track(&r.asked) == speech::track(&this.asked);
            if !same(&this) { return Err((false, "These words are not ready.".into())); }
            // Until its outcome is written, the copy in memory is the only whole one.
            let mut list: Vec<_> = shelf.jobs.iter().filter(|j| same(&j.record) && (&j.record.created, &j.record.id) <= (&this.created, &this.id))
                .map(|j| (j.folder.clone(), j.record.id.clone(), j.unsaved.then(|| j.record.clone()))).collect();
            drop(shelf);
            list.sort_by_key(|j| j.1 == this.id);
            let mut all = Vec::new();
            for (folder, id, unsaved) in list {
                match unsaved.map_or_else(|| examine(&folder), |r| Found::Whole(Box::new(r))) {
                    Found::Whole(record) => all.push((folder, *record)),
                    Found::Held => return Err((true, IN_USE.into())),
                    _ if id == this.id => return Err((false, GONE.into())),
                    _ => {}
                }
            }
            Ok(all)
        })
    }
    /// Every word of one finished job, with what the person corrected, also in earlier ones.
    fn words(&self, root: &Path, project: &str, id: &Value) -> StudioResult<Value> {
        let mut list = self.heard(root, project, id)?;
        let merged = carry::merged(&list);
        let (folder, record) = list.pop().ok_or(GONE)?;
        let (edits, kept) = merged.unwrap_or_else(|_| (record.edits.clone(), 0));
        if edits != record.edits && self.write_down(&folder, &record, &edits) {
            if let Ok(job) = self.shelf(root)?.job(id, project) { job.record.edits = edits.clone(); }
        }
        let mut all = record.result;
        all["edits"] = speech::shown(&edits);
        (all["lost"], all["kept"]) = (edits["lost"].clone(), json!(kept));
        Ok(all)
    }
    /// Only when nothing is in the way. Otherwise the next look comes to the same.
    fn write_down(&self, folder: &Path, before: &Record, edits: &Value) -> bool {
        let Ok(_hold) = claim(folder) else { return false };
        let Found::Whole(mut now) = examine(folder) else { return false };
        if now.edits != before.edits { return false; }
        now.edits = edits.clone();
        store(folder, &now, Duration::ZERO).is_ok()
    }
    /// Add one change to what is on the disk, and say it is saved only when it is.
    fn correct(&self, root: &Path, project: &str, args: &Value) -> StudioResult<Value> {
        let folder = self.heard(root, project, &args["id"])?.pop().ok_or(GONE)?.0;
        // An outcome that is not written yet still holds the lock, and is refused here.
        let hold = again(PATIENCE, || {
            drop(self.shelf(root));
            claim(&folder).map_err(|e| (true, e))
        })?;
        let mut list = self.heard(root, project, &args["id"])?;
        let (edits, kept) = carry::merged(&list)?;
        let mut record = list.pop().ok_or(GONE)?.1;
        let whole = args.get("edits").is_some();
        record.edits = if whole { speech::replaced(&edits, &args["edits"], &record.result)? } else { speech::amend(&edits, &args["change"], &record.result)? };
        store(&folder, &record, PATIENCE)?;
        drop(hold);
        let mut shelf = self.shelf(root)?;
        let job = shelf.job(&args["id"], project)?;
        job.record.edits = record.edits.clone();
        if whole { return Ok(job.view()); }
        Ok(json!({"job":job.view(),"edits":speech::shown(&record.edits),"lost":record.edits["lost"],"kept":kept}))
    }
    /// The length and the time of the newest jobs that heard words, in any project.
    fn paces(&self, root: &Path) -> StudioResult<Vec<[f64; 2]>> {
        Ok(self.shelf(root)?.jobs.iter().rev().map(|j| &j.record)
            .filter(|r| r.tool == speech::TOOL && r.status == Status::Done && r.from.is_none())
            .filter_map(|r| Some([r.result["duration"].as_f64()?, r.seconds])).take(30).collect())
    }
    fn file(&self, root: &Path, project: &str, args: &Value) -> StudioResult<(PathBuf, Option<String>)> {
        let mut shelf = self.shelf(root)?;
        let job = shelf.job(&args["id"], project)?;
        let made = args["index"].as_u64().and_then(|i| job.files().get(usize::try_from(i).ok()?))
            .filter(|_| !job.record.status.open()).ok_or("Choose a finished version.")?;
        let file = tools::owned(&job.folder.join("files"), made["name"].as_str().unwrap_or(""))?;
        if fs::metadata(&file).ok().map(|m| m.len()) != made["bytes"].as_u64() { return Err(handoff::DAMAGED.into()); }
        Ok((file, made["sha256"].as_str().map(str::to_owned)))
    }
}

/// The outcome, and any files that were finished before it stopped.
fn attempt(root: &Path, folder: &Path, tool: &Tool, record: &Record, stop: &AtomicBool, live: &Mutex<Live>, play: Play) -> (Result<Value, Stopped>, Value, Used) {
    let mut used = Used::default();
    let mut whole = false;
    let files = folder.join("files");
    let result = (|| {
        let source = handoff::linked(&record.source)?;
        let ref_src = (!record.reference.is_null()).then(|| handoff::linked(&record.reference)).transpose()?;
        let extra_sources: Vec<(String, handoff::Source)> = record
            .sources
            .iter()
            .map(|s| Ok::<_, String>((name(&s["id"])?, handoff::linked(s)?)))
            .collect::<StudioResult<_>>()?;
        let mut settings = (tool.settings)(&record.asked, &record.about)?;
        if !tool.source.is_empty() {
            settings[tool.source] = json!(source.path());
        }
        if let Some(r) = &ref_src {
            color::prepare(&mut settings, r.path());
        }
        if tool.id == voice::MIX {
            voice::prepare_mix(&mut settings, &extra_sources)?;
        }
        if tool.id == sync::CAMERAS {
            sync::prepare_cameras(&mut settings, &extra_sources)?;
        }
        if tool.id == reframe::REFRAME {
            reframe::prepare_reframe(folder, &record.project, &record.subject, &record.source, &mut settings)?;
        }
        if tool.id == speakers::TOOL {
            speakers::prepare_diarize(folder, record, &mut settings)?;
        }
        if tool.id == thumbs::PICK {
            thumbs::prepare_pick(&mut settings, source.path())?;
        }
        if tool.id == thumbs::DESIGN {
            thumbs::prepare_design(folder, record, source.path(), &mut settings)?;
        }
        if tool.id == music::RETIME {
            music::prepare_retime(folder, record, &mut settings)?;
        }
        if let Some(parts) = record.from.as_ref().and_then(|id| Some(folder.parent()?.join(id).join("work"))).filter(|p| p.join("parts").is_dir()) {
            settings["resume_from"] = json!(parts);
        }
        if tool.makes_files { settings["destination"] = json!(files); }
        if tool.id == cut::PAUSES { cut::prepare(folder, record, &mut settings); }
        // A long master may write more than the usual limit. The free space decides.
        let need = (tool.need)(&record.asked, &record.about);
        enough(folder, need, tool.limits.reserve)?;
        let limits = run::Limits { output: tool.limits.output.max(need.saturating_mul(2)), ..tool.limits };
        let (answer, spent) = play(root, folder, &Tool { limits, ..*tool }, &settings, stop, live);
        used = spent;
        // The answer is about the file(s) that were chosen, not replacements.
        let same = source
            .verify()
            .and_then(|()| ref_src.as_ref().map_or(Ok(()), handoff::Source::verify))
            .and_then(|()| extra_sources.iter().try_for_each(|(_, s)| s.verify()));
        whole = same.is_ok();
        let answer = answer?;
        same?;
        if tool.id == cut::PAUSES { cut::finish(folder, record); }
        Ok((tool.result)(&answer, &record.about, &files)?)
    })();
    let kept = if result.is_err() && whole && tool.makes_files { tools::kept(&record.asked, &files) } else { Value::Null };
    (result, kept, used)
}
fn play(root: &Path, folder: &Path, tool: &Tool, settings: &Value, stop: &AtomicBool, live: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
    let ready = || {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let program = run::program(tool.program, root, exe.parent().ok_or("Reinstall Studio.")?)?;
        let mut cmd = run::command(&program, tool.preset, &folder.join("work"), &crate::programs::find("ffmpeg"))?;
        if tool.id == speech::TOOL { speech::prepare(root, &mut cmd)?; }
        Ok::<_, String>(cmd)
    };
    match ready() {
        Ok(cmd) => run::run(cmd, settings.to_string().into_bytes(), folder, &folder.join("work"), tool.limits, stop, live),
        Err(e) => (Err(Stopped::Failed(e)), Used::default()),
    }
}

fn name(value: &Value) -> StudioResult<String> {
    value.as_str().filter(|s| !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)))
        .map(str::to_owned).ok_or("Choose a file in Studio.".into())
}
const SOUND: &[&str] = &["wav", "mp3", "m4a", "flac", "ogg", "opus", "aac", "aiff", "caf", "mp2", "ac3"];
const MOVIE: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "ts"];
const IMAGE: &[&str] = &["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "avif"];
fn asked(root: &Path, args: &Value, origin: &Origin) -> StudioResult<Request> {
    let known = ["tool", "media", "export", "reference", "sources", "settings", "again"];
    if args.as_object().is_none_or(|o| o.keys().any(|k| !known.contains(&k.as_str()))) {
        return Err("Choose a tool in Studio.".into());
    }
    let tool = tools::find(args["tool"].as_str().unwrap_or(""))?;
    let mut about = About::default();
    let (source, subject, mut title) = match tool.takes {
        Takes::Clip if args["export"].is_null() => {
            let asset = &args["media"];
            let source = handoff::linked(asset)?;
            let title = source.path().file_name().and_then(|n| n.to_str()).unwrap_or("Clip").to_owned();
            (source, name(&asset["id"])?, title)
        }
        Takes::Export if args["media"].is_null() => {
            let id = name(&args["export"])?;
            let (source, made) = handoff::export(root, &id, origin)?;
            (about.seconds, about.width, about.height, about.fps, about.silent) = (made.duration, made.width, made.height, made.fps, made.silent);
            (source, id, made.title)
        }
        _ => return Err("This tool works on something else.".into()),
    };
    let reference = if color::needs_reference(tool.id) {
        let ref_asset = &args["reference"];
        let ref_source = handoff::linked(ref_asset)?;
        let ref_ext = ref_source.path().extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if SOUND.contains(&ref_ext.as_str()) {
            return Err("Choose a video or image as the reference.".into());
        }
        Some((name(&ref_asset["id"])?, ref_source))
    } else if !args["reference"].is_null() {
        return Err("This tool does not take a reference clip.".into());
    } else {
        None
    };
    let settings = if args["settings"].is_null() { json!({}) } else { args["settings"].clone() };
    let sources = if voice::takes_sources(tool.id) || sync::takes_sources(tool.id) {
        let items = args["sources"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= voice::MAX_MIX_TRACKS.max(sync::MAX_SYNC_SOURCES))
            .ok_or("Choose 1 to 16 audio or video clips.")?;
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let id = name(&item["id"])?;
            if !seen.insert(id.clone()) {
                return Err("Each source clip must appear only once.".into());
            }
            let src = handoff::linked(item)?;
            let ext = src.path().extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if IMAGE.contains(&ext.as_str()) || ext == "gif" {
                return Err("Still images cannot be used here.".into());
            }
            out.push((id, src));
        }
        if voice::takes_sources(tool.id) {
            voice::validate_mix_sources(&settings, &out)?;
        } else {
            sync::validate_sources(&settings, &out)?;
        }
        if let Some(custom_title) = settings["title"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            title = custom_title.to_owned();
        }
        out
    } else if !args["sources"].is_null() {
        return Err("This tool does not take multiple source clips.".into());
    } else {
        Vec::new()
    };
    let kind = source.path().extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let (video, audio) = match kind.as_str() {
        k if SOUND.contains(&k) => (false, true),
        k if IMAGE.contains(&k) => (true, false),
        k if MOVIE.contains(&k) => (true, true),
        "gif" => (true, false),
        _ if tool.takes == Takes::Export => return Err("Choose a movie or sound export.".into()),
        _ => (true, true),
    };
    about.title = title.chars().filter(|c| !c.is_control()).take(100).collect();
    (about.video, about.audio) = (video, audio);
    Ok(Request { tool, source, subject, reference, sources, about, asked: settings, from: None, again: args["again"] == true })
}

impl Phase6 {
    /// Everything the page can ask of the tools. `project` names the project on
    /// the page, and it has to be the one that is really open.
    pub(crate) fn tool_request(&self, desk: &Desk, action: &str, args: &Value, project: &Value, owner: usize) -> StudioResult<Value> {
        let (open, copied, origin) = {
            // A save or an edit holds the project for a moment. Opening one can take longer.
            let session = again(PATIENCE, || self.project_session.try_lock().map_err(|e| match e {
                std::sync::TryLockError::WouldBlock => (true, BUSY.into()),
                std::sync::TryLockError::Poisoned(_) => (false, "Reopen Studio before continuing.".into()),
            }))?;
            (session.saved(project)?, session.copied(), Origin::new(session.here()))
        };
        let root = &self.root;
        // The list does not wait for a file that is in use. A new listening does.
        if ["watch", "start"].contains(&action) { desk.inherit(root, &open, &copied, if action == "start" { PATIENCE } else { Duration::ZERO }); }
        match action {
            "watch" => desk.list(root, &open),
            "start" => desk.add(root, &open, asked(root, args, &origin)?, play),
            "cancel" => desk.cancel(root, &open, &args["id"]),
            "retry" => {
                let again = {
                    let mut shelf = desk.shelf(root)?;
                    let job = shelf.job(&args["id"], &open)?;
                    let from = if job.resumable() { Some(job.record.id.clone()) } else { job.record.from.clone() };
                    let r = &job.record;
                    if r.status.open() { return Err("This is still running.".into()); }
                    let reference = if !r.reference.is_null() {
                        Some((name(&r.reference["id"])?, handoff::linked(&r.reference)?))
                    } else {
                        None
                    };
                    let sources = r
                        .sources
                        .iter()
                        .map(|s| Ok::<_, String>((name(&s["id"])?, handoff::linked(s)?)))
                        .collect::<StudioResult<Vec<_>>>()?;
                    Request { tool: tools::find(&r.tool)?, source: handoff::linked(&r.source)?, subject: r.subject.clone(), reference, sources, about: r.about.clone(), asked: r.asked.clone(), from, again: true }
                };
                desk.add(root, &open, again, play)
            }
            "remove" => desk.remove(root, &open, &args["id"]),
            "remove-lost" => desk.remove_lost(root),
            "speech" => Ok(speech::describe(root, desk.paces(root)?)),
            "words" => desk.words(root, &open, &args["id"]),
            "correct" => desk.correct(root, &open, args),
            "fit" => speech::fit(root, args),
            "cut" => desk.cut(root, &open, args, cut::go),
            "cut-stop" => desk.stop_cut(),
            "speakers-edit" => desk.edit_speakers(root, &open, args, speakers::run_sub),
            "speakers-match" => desk.match_speakers(root, &open, args, speakers::run_sub),
            "speakers-export" => desk.export_speakers(root, &open, args, owner, speakers::run_sub),
            "proxy-check" => desk.check_proxy(root, &open, args, proxy::run_sub),
            "proxy-discard" => desk.discard_proxy(root, &open, args, proxy::run_sub),
            "proxy-relink" => desk.relink_media(root, &open, args, proxy::run_sub),
            "thumbs-render" => desk.render_thumb(root, &open, args, thumbs::run_sub),
            "interchange-export" => desk.interchange_export(root, &open, args, interchange::run_sub),
            "interchange-import" => desk.interchange_import(root, &open, args, interchange::run_sub),
            "interchange-convert" => desk.interchange_convert(root, &open, args, interchange::run_sub),
            "interchange-save" => desk.interchange_save(root, &open, args, owner),
            "music-lengths" => desk.music_lengths(root, &open, args, music::run_sub),
            "music-align" => desk.music_align(root, &open, args, music::run_sub),
            "library-scan" => desk.library_scan(root, &open, args, library::run_sub),
            "library-stop" => desk.stop_library(),
            "library-query" => desk.library_query(root, &open, args, library::run_sub),
            "library-edit" => desk.library_edit(root, &open, args, library::run_sub),
            "library-check" => desk.library_check(root, &open, args, library::run_sub),
            "library-backup-save" => desk.library_backup_save(root, &open, args, owner),
            "library-duplicates" => desk.library_duplicates(root, &open, args, library::run_sub),
            "library-prepare-import" => desk.library_prepare_import(root, &open, args),
            "check-frame" => desk.check_frame(root, &open, args, check::run_sub),
            "check-story" => desk.check_story(root, &open, args, check::run_sub),
            "check-stop" => desk.stop_check(),
            "assemble-run" => desk.assemble_run(root, &open, args, assemble::run_sub),
            "assemble-stop" => desk.stop_assemble(),
            "notes-review" => desk.notes_review(root, &open, args, notes::run_sub),
            "notes-apply" => desk.notes_apply(root, &open, args, notes::run_sub),
            "notes-report-save" => desk.notes_report_save(root, &open, args, owner),
            "notes-stop" => desk.stop_notes(),
            "master-verify" => desk.master_verify(root, &open, args, master::run_sub),
            "master-save-sidecar" => desk.master_save_sidecar(root, &open, args, owner),
            // Where the page may play this version from. The command opens the way.
            "look" => {
                let file = desk.file(root, &open, args)?.0;
                Ok(json!({"path":file.to_str().map(|p| p.strip_prefix(r"\\?\").unwrap_or(p)).ok_or("Choose a finished version.")?}))
            }
            "save" => {
                let (file, sha256) = desk.file(root, &open, args)?;
                handoff::save_copy(owner, &file, sha256.as_deref())
            }
            _ => Err("Choose a tool in Studio.".into()),
        }
    }
}

#[tauri::command]
pub async fn studio_tool(
    window: tauri::Window,
    phase: tauri::State<'_, Phase6>,
    desk: tauri::State<'_, Desk>,
    action: String,
    args: Option<Value>,
    project: Option<Value>,
) -> StudioResult<Value> {
    if window.label() != "main" {
        return Err("Use this tool in the main Studio window.".into());
    }
    // Only the file dialog holds up closing. A running tool never does.
    let lease = matches!(action.as_str(), "save" | "speakers-export" | "interchange-save" | "library-backup-save" | "notes-report-save" | "master-save-sidecar").then(crate::claim_write).transpose()?;
    #[cfg(windows)]
    let owner = if matches!(action.as_str(), "save" | "speakers-export" | "interchange-save" | "library-backup-save" | "notes-report-save" | "master-save-sidecar") { window.hwnd().map_err(|e| e.to_string())?.0 as usize } else { 0 };
    #[cfg(not(windows))]
    let owner = 0;
    let (phase, desk) = (phase.inner().clone(), desk.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        let _lease = lease;
        let answer = phase.tool_request(&desk, &action, &args.unwrap_or_default(), &project.unwrap_or_default(), owner)?;
        if let Some(path) = answer["path"].as_str().filter(|_| action == "look") {
            let scope = window.asset_protocol_scope();
            if !scope.is_allowed(path) { scope.allow_file(path).map_err(|e| e.to_string())?; }
        }
        Ok(answer)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    use crate::StudioState;

    struct Home { dir: tempfile::TempDir, phase: Phase6, studio: StudioState, media: Value }
    fn home() -> Home {
        let dir = tempfile::tempdir().unwrap();
        let studio = StudioState::mock().unwrap();
        let phase = Phase6::new(studio.clone(), dir.path().into());
        let media = link(&dir.path().join("clip.mp4"), "asset-1");
        Home { dir, phase, studio, media }
    }
    fn link(file: &Path, id: &str) -> Value {
        fs::write(file, b"\0\0\0 not really a movie").unwrap();
        let real = file.canonicalize().unwrap();
        let path = real.to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
        json!({"id":id,"path":path,"grant":crate::phase6::protect(&format!("producer.movie.media/1\n{path}")).unwrap()})
    }
    impl Home {
        fn save(&self, title: &str, open: &Value) -> Value {
            let mut args = json!({"title":title,"edit":{}});
            if !open.is_null() { args["open"] = open.clone(); }
            let saved = self.phase.production_request("save", args).unwrap();
            json!({"id":saved["id"],"open":open})
        }
        fn go(&self, desk: &Desk, action: &str, args: Value, project: &Value) -> StudioResult<Value> {
            self.phase.tool_request(desk, action, &args, project, 0)
        }
        fn add(&self, desk: &Desk, project: &Value, play: Play) -> StudioResult<Value> {
            let ask = asked(self.dir.path(), &json!({"tool":"shots","media":self.media}), &Origin::default())?;
            desk.add(self.dir.path(), project["id"].as_str().unwrap(), ask, play)
        }
        fn folder(&self, job: &Value) -> PathBuf {
            storage(self.dir.path()).unwrap().join(job["id"].as_str().unwrap())
        }
    }
    impl Drop for Home { fn drop(&mut self) { let _ = self.studio.shutdown(); } }
    fn until(what: impl Fn() -> bool) {
        for _ in 0..400 { if what() { return; } std::thread::sleep(Duration::from_millis(25)); }
        panic!("it did not happen in time");
    }
    fn found(_: &Path, folder: &Path, _: &Tool, _: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        fs::write(folder.join("work/receipt.json"), "{}").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        (Ok(json!({"duration":4.0,"boundaries":[{"time":2.0,"type":"cut","start":2.0,"end":2.0,"sure":true}]})), Used::default())
    }
    fn waits(_: &Path, folder: &Path, _: &Tool, _: &Value, stop: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        fs::write(folder.join("work/part.bin"), "half").unwrap();
        while !stop.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(10)); }
        (Err(Stopped::Cancelled), Used::default())
    }

    #[test]
    fn a_request_during_a_save_waits_for_it_instead_of_failing() {
        let h = home();
        let desk = Desk::default();
        let project = h.save("A", &Value::Null);
        let held = h.phase.project_session.lock().unwrap();
        std::thread::scope(|s| {
            let asked = s.spawn(|| h.go(&desk, "watch", Value::Null, &project));
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
            asked.join().unwrap().unwrap();
        });
        // Something that keeps the project for long still gets an answer.
        let held = h.phase.project_session.lock().unwrap();
        std::thread::scope(|s| {
            let asked = s.spawn(|| h.go(&desk, "watch", Value::Null, &project));
            assert_eq!(asked.join().unwrap().unwrap_err(), BUSY);
        });
        drop(held);
    }
    #[test]
    fn a_raw_path_or_a_made_up_ticket_never_reaches_a_tool() {
        let h = home();
        let desk = Desk::default();
        let project = h.save("A", &Value::Null);
        let secret = h.dir.path().join("secret.mp4");
        fs::write(&secret, b"private").unwrap();
        let path = h.media["path"].clone();
        let other = crate::phase6::protect(path.as_str().unwrap()).unwrap();
        for media in [
            json!({"id":"a","path":path}), json!({"id":"a","path":path,"grant":""}), json!({"id":"a","path":path,"grant":"Zm9yZ2Vk"}),
            json!({"id":"a","path":path,"grant":other}), json!(path), json!({"id":"../a","grant":h.media["grant"]}),
            json!({"id":"a","grant":h.media["grant"],"size":1}),
        ] {
            assert!(h.go(&desk, "start", json!({"tool":"shots","media":media}), &project).is_err(), "{media}");
        }
        // A path beside a good ticket is ignored. The ticket decides.
        let mut mixed = h.media.clone();
        mixed["path"] = json!(secret);
        assert_eq!(handoff::linked(&mixed).unwrap().path().file_name().unwrap(), "clip.mp4");
        for args in [
            json!({"tool":"qc","media":h.media}), json!({"tool":"shots","media":h.media,"program":"cmd.exe"}),
            json!({"tool":"shots","media":h.media,"settings":{"file":secret}}), json!({"tool":"check","media":h.media}),
            json!({"tool":"check","export":"not-a-job"}), json!({"tool":"shots","export":"x"}), json!({}), json!(null),
        ] {
            assert!(h.go(&desk, "start", args.clone(), &project).is_err(), "{args}");
        }
        assert_eq!(fs::read_dir(storage(h.dir.path()).unwrap()).unwrap().count(), 0);
    }
    #[test]
    fn a_late_result_stays_with_the_project_that_asked() {
        let h = home();
        let desk = Desk::default();
        assert!(h.go(&desk, "watch", json!({}), &json!({})).is_err(), "an unsaved project owns nothing");
        let a = h.save("A", &Value::Null);
        let job = h.add(&desk, &a, found).unwrap();
        // B opens while the job for A is still running.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open":next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        until(|| read(&h.folder(&job)).unwrap().status == Status::Done);
        assert_eq!(h.go(&desk, "watch", json!({}), &b).unwrap()["jobs"], json!([]));
        assert!(h.go(&desk, "watch", json!({}), &a).is_err());
        for action in ["cancel", "retry", "save"] {
            assert!(h.go(&desk, action, json!({"id":job["id"],"index":0}), &b).is_err());
        }
        let back = h.phase.production_request("open", json!({"id":a["id"]})).unwrap();
        h.phase.production_request("activate", json!({"open":back["open"],"id":a["id"]})).unwrap();
        let list = h.go(&desk, "watch", json!({}), &json!({"id":a["id"],"open":back["open"]})).unwrap();
        assert_eq!(list["jobs"][0]["result"]["cuts"][0]["time"], 2.0);
        assert!(!fs::read_to_string(h.folder(&job).join(RECORD)).unwrap().contains("clip.mp4\",\"path"));
    }
    #[test]
    fn results_survive_a_restart_and_an_unfinished_job_runs_again_in_a_new_folder() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let done = h.add(&Desk::default(), &project, found).unwrap();
        until(|| read(&h.folder(&done)).unwrap().status == Status::Done);
        let first = Desk::default();
        let job = h.add(&first, &project, waits).unwrap();
        let folder = h.folder(&job);
        until(|| folder.join("work/part.bin").exists());
        // A second Studio sees a job that is still being worked on, and must not take it.
        let second = Desk::default();
        let seen = h.go(&second, "watch", json!({}), &project).unwrap()["jobs"].clone();
        assert_eq!((seen.as_array().unwrap().len(), &seen[0]["id"], &seen[0]["elsewhere"], &seen[1]["elsewhere"]), (2, &job["id"], &json!(true), &json!(false)));
        for action in ["cancel", "retry", "remove"] {
            assert_eq!(h.go(&second, action, json!({"id":job["id"]}), &project).unwrap_err(), ELSEWHERE);
        }
        assert!(folder.join("work/part.bin").exists());
        // Studio ends without a word: the lock goes, the record still says running.
        first.0.lock().unwrap().jobs.iter_mut().for_each(|j| j.hold = None);
        let again = Desk::default();
        let list = h.go(&again, "watch", json!({}), &project).unwrap();
        assert_eq!(list["jobs"][0]["status"], "interrupted");
        assert_eq!(list["jobs"][1]["result"]["cuts"].as_array().unwrap().len(), 1);
        assert!(!folder.join("work").exists());
        let next = h.go(&again, "retry", json!({"id":job["id"]}), &project).unwrap();
        assert_ne!(next["id"], job["id"]);
        assert!(h.folder(&next).join("work").exists());
        first.0.lock().unwrap().jobs.iter().for_each(|j| j.stop.store(true, Ordering::Release));
    }
    #[test]
    fn the_queue_is_short_repeats_are_one_job_and_cancel_leaves_nothing() {
        let h = home();
        let desk = Desk::default();
        let project = h.save("A", &Value::Null);
        let one = h.add(&desk, &project, waits).unwrap();
        assert_eq!(h.add(&desk, &project, waits).unwrap()["id"], one["id"]);
        let mut last = Value::Null;
        for i in 0..MAX_WAITING - 1 {
            let mut media = h.media.clone();
            media["id"] = json!(format!("asset-{}", i + 2));
            let ask = asked(h.dir.path(), &json!({"tool":"shots","media":media}), &Origin::default()).unwrap();
            last = desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, waits).unwrap();
        }
        let mut media = h.media.clone();
        media["id"] = json!("one-more");
        let ask = asked(h.dir.path(), &json!({"tool":"shots","media":media}), &Origin::default()).unwrap();
        assert!(desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, waits).is_err());
        assert_eq!(h.go(&desk, "cancel", json!({"id":last["id"]}), &project).unwrap()["status"], "cancelled");
        assert!(!h.folder(&last).join("work").exists());
        until(|| h.folder(&one).join("work/part.bin").exists());
        h.go(&desk, "cancel", json!({"id":one["id"]}), &project).unwrap();
        until(|| read(&h.folder(&one)).unwrap().status == Status::Cancelled);
        // The durable status is saved first. Observe completion of settle()
        // through the same lock as the caller before inspecting the files.
        let settled = desk.0.lock().unwrap();
        assert!(!h.folder(&one).join("work").exists());
        drop(settled);
        desk.0.lock().unwrap().jobs.iter().for_each(|j| j.stop.store(true, Ordering::Release));
        until(|| !desk.0.lock().unwrap().working);
    }
    #[test]
    fn a_source_that_changes_during_the_job_gives_no_result() {
        fn swaps(root: &Path, a: &Path, b: &Tool, c: &Value, d: &AtomicBool, e: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            fs::write(root.join("clip.mp4"), b"\0\0\0 another take, longer").unwrap();
            found(root, a, b, c, d, e)
        }
        let h = home();
        let desk = Desk::default();
        let project = h.save("A", &Value::Null);
        let job = h.add(&desk, &project, swaps).unwrap();
        until(|| read(&h.folder(&job)).unwrap().status == Status::Failed);
        let record = read(&h.folder(&job)).unwrap();
        assert!(record.result.is_null() && record.error.unwrap().contains("changed"));
    }

    fn transcript(folder: &Path) {
        let t = json!({"duration":9.0,"language":"en","model":"small","words":[{"text":"Hello","start":0.0,"end":0.5,"confidence":0.9},
            {"text":"there","start":0.6,"end":0.9,"confidence":0.9}],"segments":[{"words":[0,2]}],"uncertain_times":[],"missed":[],"noisy":[]});
        fs::write(folder.join("work/transcript.json"), t.to_string()).unwrap();
    }
    fn hears(_: &Path, folder: &Path, _: &Tool, _: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        transcript(folder);
        (Ok(json!({"warnings":[]})), Used::default())
    }
    /// Finishes one part, then waits. A continued job hears the rest at once.
    fn slow(_: &Path, folder: &Path, _: &Tool, settings: &Value, stop: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        assert!(settings["file"].is_null() && settings["source"].is_string());
        if let Some(earlier) = settings["resume_from"].as_str() {
            assert!(Path::new(earlier).join("parts/00000.json").is_file());
            transcript(folder);
            return (Ok(json!({"warnings":[]})), Used::default());
        }
        fs::create_dir(folder.join("work/parts")).unwrap();
        fs::write(folder.join("work/parts/00000.json"), "{}").unwrap();
        while !stop.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(10)); }
        (Err(Stopped::Cancelled), Used::default())
    }
    fn listen(h: &Home, desk: &Desk, project: &Value, play: Play) -> Value {
        let ask = asked(h.dir.path(), &json!({"tool":"words","media":h.media,"settings":{"track":0}}), &Origin::default()).unwrap();
        desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, play).unwrap()
    }
    #[test]
    fn corrected_words_are_kept_and_the_list_stays_small() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let desk = Desk::default();
        let job = listen(&h, &desk, &project, hears);
        until(|| read(&h.folder(&job)).unwrap().status == Status::Done);
        let list = h.go(&desk, "watch", json!({}), &project).unwrap();
        assert_eq!(list["jobs"][0]["result"], json!({"duration":9.0,"count":2,"edited":0}));
        assert!(!h.folder(&job).join("work").exists());
        let edits = json!({"fix":{"0":"Hallo"},"add":[]});
        assert_eq!(fix(&h, &desk, &project, &job, 0, "Hallo").unwrap()["edits"], edits);
        assert!(fix(&h, &desk, &project, &job, 9, "x").is_err());
        // They are there after a restart, and not lost among many later jobs.
        let again = Desk::default();
        let all = h.go(&again, "words", json!({"id":job["id"]}), &project).unwrap();
        assert_eq!((&all["words"][0][0], &all["edits"]), (&json!("Hello"), &edits));
        {
            let mut shelf = again.shelf(h.dir.path()).unwrap();
            let one = read(&h.folder(&job)).unwrap();
            for _ in 0..MAX_KEPT + 5 {
                let other = Record { tool: "shots".into(), id: Uuid::new_v4().to_string(), ..one.clone() };
                shelf.jobs.push(Job::new(other, h.dir.path().join("none"), None));
            }
            shelf.trim();
        }
        assert!(h.go(&again, "words", json!({"id":job["id"]}), &project).is_ok());
        assert!(h.go(&again, "words", json!({"id":"x"}), &project).is_err());
    }
    fn fix(h: &Home, desk: &Desk, project: &Value, job: &Value, word: usize, text: &str) -> StudioResult<Value> {
        h.go(desk, "correct", json!({"id":job["id"],"change":{"word":word,"text":text}}), project)
    }
    /// Reads the record without leave to replace it, as a scanner or a backup does.
    fn reader(folder: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        File::options().read(true).share_mode(3).open(folder.join(RECORD)).unwrap()
    }
    #[test]
    fn two_studios_keep_each_others_corrections() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let (one, two) = (Desk::default(), Desk::default());
        let job = listen(&h, &one, &project, hears);
        until(|| read(&h.folder(&job)).unwrap().status == Status::Done);
        let open = |d: &Desk| h.go(d, "words", json!({"id":job["id"]}), &project).unwrap()["edits"].clone();
        assert!(open(&one).is_null() && open(&two).is_null());
        fix(&h, &one, &project, &job, 0, "Hallo").unwrap();
        let both = json!({"fix":{"0":"Hallo","1":"you"},"add":[]});
        assert_eq!(fix(&h, &two, &project, &job, 1, "you").unwrap()["edits"], both);
        assert_eq!(read(&h.folder(&job)).unwrap().edits, both);
        assert_eq!(open(&one), both, "the first one sees it when it looks again");
        // At the same moment, many times.
        std::thread::scope(|s| for (d, w) in [(&one, 0), (&two, 1)] {
            let (h, project, job) = (&h, &project, &job);
            s.spawn(move || for n in 0..15 { fix(h, d, project, job, w, &format!("take {n}")).unwrap(); });
        });
        assert_eq!(read(&h.folder(&job)).unwrap().edits["fix"], json!({"0":"take 14","1":"take 14"}));
    }
    #[test]
    fn a_program_that_reads_the_record_for_a_moment_loses_nothing() {
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        let job = listen(&h, &desk, &project, hears);
        let folder = h.folder(&job);
        until(|| read(&folder).unwrap().status == Status::Done);
        let held = reader(&folder);
        let brief = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(600)); drop(held); });
        fix(&h, &desk, &project, &job, 0, "Hallo").unwrap();
        brief.join().unwrap();
        assert_eq!(read(&folder).unwrap().edits["fix"]["0"], "Hallo");
        // One that does not let go is named, and what was saved before stays.
        let held = reader(&folder);
        let why = fix(&h, &desk, &project, &job, 1, "you").unwrap_err();
        assert!(why.contains("Another program") && !why.contains("free space"), "{why}");
        drop(held);
        assert_eq!(h.go(&desk, "words", json!({"id":job["id"]}), &project).unwrap()["edits"]["fix"], json!({"0":"Hallo"}));
        assert!(fs::read_dir(&folder).unwrap().flatten().all(|f| !f.file_name().to_str().unwrap().ends_with(".tmp")));
    }
    #[test]
    fn a_job_starts_while_another_program_reads_its_record() {
        fn both(a: &Path, b: &Path, tool: &Tool, c: &Value, d: &AtomicBool, e: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            if tool.id == speech::TOOL { hears(a, b, tool, c, d, e) } else { waits(a, b, tool, c, d, e) }
        }
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        // The first one keeps the thread busy, so the second is still waiting when it is read.
        let first = h.add(&desk, &project, both).unwrap();
        until(|| state(&desk, &first) == Status::Running);
        let job = listen(&h, &desk, &project, both);
        let held = reader(&h.folder(&job));
        h.go(&desk, "cancel", json!({"id":first["id"]}), &project).unwrap();
        until(|| !state(&desk, &job).open());
        assert_eq!(state(&desk, &job), Status::Done, "{:?}", h.go(&desk, "watch", json!({}), &project));
        drop(held);
        h.go(&desk, "watch", json!({}), &project).unwrap();
        assert_eq!(read(&h.folder(&job)).unwrap().status, Status::Done);
    }
    #[test]
    fn an_interrupted_job_that_heard_words_goes_on_where_it_stopped() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let first = Desk::default();
        let job = listen(&h, &first, &project, slow);
        let part = h.folder(&job).join("work/parts/00000.json");
        until(|| part.exists());
        first.0.lock().unwrap().jobs.iter_mut().for_each(|j| j.hold = None);
        let again = Desk::default();
        let seen = h.go(&again, "watch", json!({}), &project).unwrap()["jobs"][0].clone();
        assert_eq!((&seen["status"], &seen["resumable"]), (&json!("interrupted"), &json!(true)));
        assert!(part.exists());
        // The real request path decides what to continue. Only the program is a stand-in.
        let next = {
            let mut shelf = again.shelf(h.dir.path()).unwrap();
            let j = shelf.job(&job["id"], project["id"].as_str().unwrap()).unwrap();
            assert!(j.resumable());
            let mut ask = asked(h.dir.path(), &json!({"tool":"words","media":h.media,"settings":{"track":0}}), &Origin::default()).unwrap();
            ask.from = Some(j.record.id.clone());
            ask
        };
        let next = again.add(h.dir.path(), project["id"].as_str().unwrap(), next, slow).unwrap();
        until(|| read(&h.folder(&next)).unwrap().status == Status::Done);
        until(|| !part.exists());
        assert_ne!(next["id"], job["id"]);
        // Cancelling means the person does not want it, so nothing is kept.
        let ask = asked(h.dir.path(), &json!({"tool":"words","media":h.media,"settings":{"track":0},"again":true}), &Origin::default()).unwrap();
        let third = again.add(h.dir.path(), project["id"].as_str().unwrap(), ask, slow).unwrap();
        let part = h.folder(&third).join("work/parts/00000.json");
        until(|| part.exists());
        h.go(&again, "cancel", json!({"id":third["id"]}), &project).unwrap();
        until(|| !part.exists());
        first.0.lock().unwrap().jobs.iter().for_each(|j| j.stop.store(true, Ordering::Release));
    }

    fn seen(h: &Home, desk: &Desk, project: &Value) -> Value { h.go(desk, "watch", json!({}), project).unwrap() }
    fn heard(h: &Home, desk: &Desk, project: &Value, job: &Value) -> Value { h.go(desk, "words", json!({"id":job["id"]}), project).unwrap() }
    /// A finished job that heard words.
    fn spoken(h: &Home, desk: &Desk, project: &Value, play: Play) -> Value {
        let job = listen(h, desk, project, play);
        until(|| read(&h.folder(&job)).is_some_and(|r| r.status == Status::Done));
        job
    }
    /// The same request with "Listen again".
    fn once_more(h: &Home, desk: &Desk, project: &Value, play: Play) -> Value {
        let ask = asked(h.dir.path(), &json!({"tool":"words","media":h.media,"settings":{"track":0},"again":true}), &Origin::default()).unwrap();
        let job = desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, play).unwrap();
        until(|| read(&h.folder(&job)).is_some_and(|r| !r.status.open()));
        job
    }
    fn copy(h: &Home, title: &str) -> Value {
        let saved = h.phase.production_request("save", json!({"title":title,"edit":{},"copy":true})).unwrap();
        json!({"id":saved["id"],"open":null})
    }
    /// Nobody can read the record, as while a program copies it.
    fn shut(folder: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        File::options().read(true).share_mode(0).open(folder.join(RECORD)).unwrap()
    }
    fn folders(h: &Home) -> Vec<String> {
        fs::read_dir(storage(h.dir.path()).unwrap()).unwrap().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().into_string().unwrap()).collect()
    }
    /// Hears when it is told to go on.
    fn later(_: &Path, folder: &Path, _: &Tool, _: &Value, stop: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        fs::write(folder.join("work/part.bin"), "half").unwrap();
        while !stop.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(5)); }
        transcript(folder);
        (Ok(json!({"warnings":[]})), Used::default())
    }
    #[test]
    fn two_studios_on_one_project_listen_once_and_see_the_same_words() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let (one, two) = (Desk::default(), Desk::default());
        // Both have looked before there was anything.
        assert_eq!((&seen(&h, &one, &project)["jobs"], &seen(&h, &two, &project)["jobs"]), (&json!([]), &json!([])));
        let job = listen(&h, &one, &project, later);
        until(|| h.folder(&job).join("work/part.bin").exists());
        let there = seen(&h, &two, &project)["jobs"][0].clone();
        assert_eq!((&there["id"], &there["elsewhere"], &there["status"]), (&job["id"], &json!(true), &json!("running")));
        let same = listen(&h, &two, &project, hears);
        assert_eq!((&same["id"], &same["elsewhere"]), (&job["id"], &json!(true)));
        assert!(h.go(&two, "words", json!({"id":job["id"]}), &project).is_err());
        go_on(&one);
        until(|| seen(&h, &two, &project)["jobs"][0]["status"] == "done");
        let done = seen(&h, &two, &project)["jobs"].clone();
        assert_eq!((done.as_array().unwrap().len(), &done[0]["elsewhere"]), (1, &json!(false)));
        // The words are there, so a click gets them and nothing listens again.
        assert_eq!(listen(&h, &two, &project, finds_nothing)["id"], job["id"]);
        fix(&h, &two, &project, &job, 0, "Hallo").unwrap();
        assert_eq!(heard(&h, &one, &project, &job)["edits"]["fix"], json!({"0":"Hallo"}));
        assert_eq!(folders(&h), [job["id"].as_str().unwrap()]);
        // Another sound track, another language, and "Listen again" are something else.
        for settings in [json!({"track":1}), json!({"track":0,"language":"de"})] {
            let ask = asked(h.dir.path(), &json!({"tool":"words","media":h.media,"settings":settings}), &Origin::default()).unwrap();
            let other = two.add(h.dir.path(), project["id"].as_str().unwrap(), ask, hears).unwrap();
            assert_ne!(other["id"], job["id"]);
            until(|| !state(&two, &other).open());
        }
        assert_ne!(once_more(&h, &two, &project, hears)["id"], job["id"]);
    }
    #[test]
    fn a_click_in_three_studios_at_the_same_moment_makes_one_job() {
        for _ in 0..4 {
            let h = home();
            let project = h.save("A", &Value::Null);
            let desks = [Desk::default(), Desk::default(), Desk::default()];
            desks.iter().for_each(|d| assert_eq!(seen(&h, d, &project)["jobs"], json!([])));
            let ids: Vec<Value> = std::thread::scope(|s| {
                let all: Vec<_> = desks.iter().map(|d| s.spawn(|| listen(&h, d, &project, hears)["id"].clone())).collect();
                all.into_iter().map(|t| t.join().unwrap()).collect()
            });
            assert_eq!((&ids[1], &ids[2]), (&ids[0], &ids[0]));
            assert_eq!(folders(&h).len(), 1);
            until(|| desks.iter().all(|d| !d.0.lock().unwrap().working));
        }
    }
    #[test]
    fn a_pc_that_stands_still_does_not_use_up_the_wait() {
        let mut looks = 0;
        let got = again(Duration::from_millis(600), || {
            looks += 1;
            if looks == 3 { return Ok(looks); }
            std::thread::sleep(Duration::from_millis(900));
            Err((true, HELD.into()))
        });
        assert_eq!(got, Ok(3));
        // What stays in the way is still named, and a list the page waits on is looked at once.
        let count = |wait: Duration, later: bool| {
            let mut looks = 0;
            assert_eq!(again(wait, || { looks += 1; Err::<(), _>((later, HELD.into())) }).unwrap_err(), HELD);
            looks
        };
        assert_eq!((count(Duration::ZERO, true), count(PATIENCE, false)), (1, 1));
        assert!((2..=5).contains(&count(Duration::from_millis(200), true)));
    }
    #[test]
    fn a_record_in_use_is_neither_missing_nor_heard_again() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let first = Desk::default();
        let job = spoken(&h, &first, &project, hears);
        fix(&h, &first, &project, &job, 0, "Hallo").unwrap();
        let folder = h.folder(&job);
        let held = shut(&folder);
        let desk = Desk::default();
        let list = seen(&h, &desk, &project);
        assert_eq!((&list["jobs"], &list["held"], &list["lost"]["count"]), (&json!([]), &json!(1), &json!(0)));
        let click = |desk: &Desk| h.go(desk, "start", json!({"tool":"words","media":h.media,"settings":{"track":0}}), &project);
        assert_eq!(click(&desk).unwrap_err(), HELD);
        h.go(&desk, "remove-lost", json!({}), &project).unwrap();
        // For a moment only: the same click waits and gets the words.
        let brief = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(700)); drop(held); });
        assert_eq!(click(&desk).unwrap()["id"], job["id"]);
        brief.join().unwrap();
        let list = seen(&h, &desk, &project);
        assert_eq!((&list["held"], &list["jobs"][0]["result"]["edited"]), (&json!(0), &json!(1)));
        // Words that are listed are never shown without what cannot be read now.
        let held = shut(&folder);
        assert_eq!(h.go(&desk, "words", json!({"id":job["id"]}), &project).unwrap_err(), IN_USE);
        assert_eq!(fix(&h, &desk, &project, &job, 1, "you").unwrap_err(), IN_USE);
        // Something that never lets go does not stop all work, and is not offered for removal.
        let late = Desk::default();
        assert_eq!(seen(&h, &late, &project)["held"], 1);
        let long = Instant::now().checked_sub(STUCK).unwrap();
        late.0.lock().unwrap().held.values_mut().for_each(|since| *since = long);
        let list = seen(&h, &late, &project);
        assert_eq!((&list["held"], &list["closed"], &list["lost"]["count"]), (&json!(0), &json!(1), &json!(0)));
        let other = spoken(&h, &late, &project, hears);
        assert_ne!(other["id"], job["id"]);
        drop(held);
        // And the corrections in it arrive in the newer words as soon as it can be read.
        assert_eq!(heard(&h, &late, &project, &other)["edits"]["fix"], json!({"0":"Hallo"}));
        assert_eq!(seen(&h, &late, &project)["closed"], 0);
    }
    #[test]
    fn a_damaged_record_is_not_a_leftover_and_a_restored_copy_reappears() {
        let h = home();
        let project = h.save("Voices", &Value::Null);
        let first = Desk::default();
        let job = spoken(&h, &first, &project, hears);
        fix(&h, &first, &project, &job, 0, "Hallo").unwrap();
        let file = h.folder(&job).join(RECORD);
        let saved = fs::read(&file).unwrap();
        for broken in [vec![0; saved.len()], saved[..saved.len() / 2].to_vec(), b"{".to_vec()] {
            fs::write(&file, &broken).unwrap();
            let desk = Desk::default();
            let list = seen(&h, &desk, &project);
            assert_eq!((&list["closed"], &list["lost"]["count"]), (&json!(1), &json!(0)));
            h.go(&desk, "remove-lost", json!({}), &project).unwrap();
            assert_eq!(fs::read(&file).unwrap(), broken);
            fs::write(&file, &saved).unwrap();
            until(|| seen(&h, &desk, &project)["closed"] == 0);
            assert_eq!(heard(&h, &desk, &project, &job)["edits"]["fix"], json!({"0":"Hallo"}));
        }
    }
    #[test]
    fn a_record_that_windows_does_not_open_is_never_a_leftover() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let job = spoken(&h, &Desk::default(), &project, hears);
        fix(&h, &Desk::default(), &project, &job, 0, "Hallo").unwrap();
        // Classify an explicit Windows PermissionDenied error. Then hold a
        // temporary file lock through the actual list and removal operations.
        let folder = h.folder(&job);
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(matches!(read_record(&folder, Err(denied)), Found::Held));
        let locked = shut(&folder);
        let desk = Desk::default();
        assert_eq!(seen(&h, &desk, &project)["held"], 1);
        let long = Instant::now().checked_sub(STUCK).unwrap();
        desk.0.lock().unwrap().held.values_mut().for_each(|since| *since = long);
        let list = seen(&h, &desk, &project);
        let removed = h.go(&desk, "remove-lost", json!({}), &project);
        drop(locked);
        assert_eq!((&list["held"], &list["closed"], &list["lost"]["count"]), (&json!(0), &json!(1), &json!(0)), "it can hold corrections, so it is not offered for removal");
        removed.unwrap();
        assert_eq!(heard(&h, &desk, &project, &job)["edits"]["fix"], json!({"0":"Hallo"}));
    }
    #[test]
    fn the_same_file_under_a_new_id_has_the_same_words() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let desk = Desk::default();
        let job = spoken(&h, &desk, &project, hears);
        fix(&h, &desk, &project, &job, 0, "Hallo").unwrap();
        // A clip that was pasted into another timeline. Its file has another ID there.
        let start = |media: &Value, again: bool, play: Play| {
            let ask = asked(h.dir.path(), &json!({"tool":"words","media":media,"settings":{"track":0},"again":again}), &Origin::default()).unwrap();
            let job = desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, play).unwrap();
            until(|| read(&h.folder(&job)).is_some_and(|r| r.status == Status::Done));
            job
        };
        let mut pasted = h.media.clone();
        pasted["id"] = json!("asset-2");
        assert_eq!(start(&pasted, false, hears)["id"], job["id"], "nothing listens again");
        // Listened to again there, the correction goes along. Neither ID is lost.
        let second = start(&pasted, true, hears);
        assert_ne!(second["id"], job["id"]);
        assert_eq!(heard(&h, &desk, &project, &second)["edits"]["fix"], json!({"0":"Hallo"}));
        // Another microphone of the same take: another name, but the same size and time.
        let (one, two) = (h.dir.path().join("clip.mp4"), h.dir.path().join("guest.mp4"));
        let other = link(&two, "asset-3");
        let time = fs::metadata(&one).unwrap().modified().unwrap();
        File::options().write(true).open(&two).unwrap().set_modified(time).unwrap();
        assert_eq!(fs::metadata(&two).unwrap().len(), fs::metadata(&one).unwrap().len());
        let third = start(&other, false, hears);
        assert!(third["id"] != job["id"] && third["id"] != second["id"], "it is not the same recording");
        assert!(heard(&h, &desk, &project, &third)["edits"].is_null());
        // Cuts are still for one clip.
        let cuts = |media: &Value| h.go(&desk, "start", json!({"tool":"shots","media":media}), &project).unwrap()["id"].clone();
        assert_ne!(cuts(&h.media), cuts(&pasted));
    }
    #[test]
    fn pages_from_before_can_still_correct() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let desk = Desk::default();
        let job = spoken(&h, &desk, &project, hears);
        let send = |edits: Value| h.go(&desk, "correct", json!({"id":job["id"],"edits":edits}), &project);
        let answer = send(json!({"fix":{"0":"Hallo"},"add":[]})).unwrap();
        assert_eq!((&answer["id"], &answer["result"]["edited"]), (&job["id"], &json!(1)), "they read the job back");
        send(json!({"fix":{"1":"you"},"add":[]})).unwrap();
        assert_eq!(heard(&h, &Desk::default(), &project, &job)["edits"], json!({"fix":{"1":"you"},"add":[],"former":{"0":["Hallo"]}}));
        assert!(send(json!({"fix":{"9":"x"},"add":[]})).is_err());
        assert!(send(json!({"fix":{"0":"x".repeat(10_001)},"add":[]})).is_err());
        // What such a page got is what it sends back.
        let edits = heard(&h, &desk, &project, &job)["edits"].clone();
        send(edits.clone()).unwrap();
        assert_eq!(heard(&h, &desk, &project, &job)["edits"], edits);
    }
    #[test]
    fn a_folder_that_is_being_made_is_left_alone() {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let h = home();
        let project = h.save("A", &Value::Null);
        let desk = Desk::default();
        let hour = std::time::SystemTime::now() - Duration::from_secs(3600);
        let make = |inside: &str| {
            let folder = storage(h.dir.path()).unwrap().join(Uuid::new_v4().to_string());
            fs::create_dir_all(folder.join(inside)).unwrap();
            folder
        };
        let age = |folder: &Path| File::options().access_mode(0x100).custom_flags(0x0200_0000).open(folder).unwrap().set_times(fs::FileTimes::new().set_created(hour)).unwrap();
        let folder = make("");
        assert_eq!(seen(&h, &desk, &project)["lost"]["count"], 0);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "a lock here would stop the Studio that makes it");
        // Studio's other processing works here too. Its folder stays empty for as long as it thinks.
        age(&folder);
        for file in [None, Some("master.wav")] {
            if let Some(name) = file { fs::write(folder.join(name), b"sound").unwrap(); }
            for desk in [&desk, &Desk::default()] {
                assert_eq!(seen(&h, desk, &project)["lost"]["count"], 0, "{file:?}");
                h.go(desk, "remove-lost", json!({}), &project).unwrap();
                assert_eq!(fs::read_dir(&folder).unwrap().count(), file.iter().count());
            }
        }
        // It never got further, or something still works in it.
        let folder = make("work");
        age(&folder);
        let hold = claim(&folder).unwrap();
        assert_eq!(seen(&h, &desk, &project)["lost"]["count"], 0);
        drop(hold);
        assert_eq!(seen(&h, &desk, &project)["lost"]["count"], 1);
        h.go(&desk, "remove-lost", json!({}), &project).unwrap();
        assert!(!folder.exists() && seen(&h, &desk, &project)["lost"]["count"] == 0);
        // What another Studio took away is not listed any longer.
        let (one, job) = made(&h, &project);
        assert_eq!(seen(&h, &desk, &project)["jobs"][0]["id"], job["id"]);
        h.go(&desk, "remove", json!({"id":job["id"]}), &project).unwrap();
        assert_eq!(seen(&h, &one, &project)["jobs"], json!([]));
        // Nothing is written that could not be read again.
        let job = spoken(&h, &desk, &project, hears);
        let mut record = read(&h.folder(&job)).unwrap();
        record.error = Some("x".repeat(LARGEST));
        assert!(store(&h.folder(&job), &record, Duration::ZERO).is_err() && read(&h.folder(&job)).unwrap().error.is_none());
    }
    #[test]
    fn a_copy_starts_with_the_words_and_what_was_corrected_in_them() {
        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let job = spoken(&h, &desk, &a, hears);
        fix(&h, &desk, &a, &job, 0, "Hallo").unwrap();
        let b = copy(&h, "B");
        let list = seen(&h, &desk, &b)["jobs"].clone();
        assert_eq!((list.as_array().unwrap().len(), &list[0]["status"], &list[0]["result"]["edited"]), (1, &json!("done"), &json!(1)));
        assert_ne!(list[0]["id"], job["id"]);
        assert_eq!(listen(&h, &desk, &b, finds_nothing)["id"], list[0]["id"], "nothing listens again");
        // From now on each has its own.
        fix(&h, &desk, &b, &list[0], 1, "you").unwrap();
        assert_eq!(read(&h.folder(&job)).unwrap().edits["fix"], json!({"0":"Hallo"}));
        assert_eq!(heard(&h, &desk, &b, &list[0])["edits"]["fix"], json!({"0":"Hallo","1":"you"}));
        assert!(h.go(&desk, "words", json!({"id":job["id"]}), &b).is_err());
        // A copy of the copy, opened by two Studios at once. One set of words, once.
        let c = copy(&h, "C");
        let desks = [Desk::default(), Desk::default()];
        std::thread::scope(|s| desks.iter().for_each(|d| { s.spawn(|| seen(&h, d, &c)); }));
        for d in &desks {
            let list = seen(&h, d, &c)["jobs"].clone();
            assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
            assert_eq!(heard(&h, d, &c, &list[0])["edits"]["fix"], json!({"0":"Hallo","1":"you"}));
        }
        assert!(folders(&h).len() == 3 && folders(&h).iter().all(|n| Uuid::parse_str(n).is_ok()));
        // Words that were heard after the copy was made belong to the project that asked.
        let back = h.phase.production_request("open", json!({"id":a["id"]})).unwrap();
        h.phase.production_request("activate", json!({"open":back["open"],"id":a["id"]})).unwrap();
        let a = json!({"id":a["id"],"open":back["open"]});
        std::thread::sleep(Duration::from_millis(5));
        once_more(&h, &desk, &a, hears);
        let next = h.phase.production_request("open", json!({"id":b["id"]})).unwrap();
        h.phase.production_request("activate", json!({"open":next["open"],"id":b["id"]})).unwrap();
        let b = json!({"id":b["id"],"open":next["open"]});
        assert_eq!(seen(&h, &desk, &b)["jobs"].as_array().unwrap().len(), 1);
        // A project that is not a copy has none.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open":next["open"]})).unwrap();
        assert_eq!(seen(&h, &desk, &h.save("D", &next["open"]))["jobs"], json!([]));
    }
    #[test]
    fn a_copy_waits_for_words_that_are_in_use_instead_of_listening_again() {
        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let job = spoken(&h, &desk, &a, hears);
        // Several listenings, so that what one took over from the other is known in the copy too.
        fix(&h, &desk, &a, &job, 0, "Hallo").unwrap();
        let second = once_more(&h, &desk, &a, hears);
        assert_eq!(heard(&h, &desk, &a, &second)["kept"], 1);
        h.go(&desk, "correct", json!({"id":second["id"],"change":{"word":0}}), &a).unwrap();
        let b = copy(&h, "B");
        let held = shut(&h.folder(&job));
        let list = seen(&h, &desk, &b);
        assert!(list["held"] == 1 && list["jobs"].as_array().unwrap().len() < 2, "{list}");
        let click = || h.go(&desk, "start", json!({"tool":"words","media":h.media,"settings":{"track":0}}), &b);
        assert_eq!(click().unwrap_err(), HELD);
        drop(held);
        let list = seen(&h, &desk, &b);
        assert_eq!((&list["held"], list["jobs"].as_array().unwrap().len()), (&json!(0), 2));
        // Taken back in the newer words of the first project. It does not come back here.
        let all = heard(&h, &desk, &b, &list["jobs"][0]);
        assert_eq!((all["edits"]["fix"].as_object().map_or(0, |f| f.len()), &all["kept"]), (0, &json!(0)), "{all}");
        assert_eq!(click().unwrap()["id"], list["jobs"][0]["id"]);
    }
    #[test]
    fn corrections_go_with_the_recording_into_newer_words() {
        fn others(_: &Path, folder: &Path, _: &Tool, _: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let t = json!({"duration":9.0,"language":"en","model":"small","words":[{"text":"Nothing","start":4.0,"end":4.5,"confidence":0.9}],"segments":[{"words":[0,1]}],"uncertain_times":[],"missed":[],"noisy":[]});
            fs::write(folder.join("work/transcript.json"), t.to_string()).unwrap();
            (Ok(json!({"warnings":[]})), Used::default())
        }
        let h = home();
        let project = h.save("A", &Value::Null);
        let (desk, two) = (Desk::default(), Desk::default());
        let job = spoken(&h, &desk, &project, hears);
        fix(&h, &desk, &project, &job, 0, "Hallo").unwrap();
        // The same name, another file.
        fs::write(h.dir.path().join("clip.mp4"), b"\0\0\0 not really a movie, and longer").unwrap();
        let next = spoken(&h, &desk, &project, hears);
        assert_ne!(next["id"], job["id"]);
        let all = heard(&h, &desk, &project, &next);
        assert_eq!((&all["edits"]["fix"], &all["kept"], &all["lost"]), (&json!({"0":"Hallo"}), &json!(1), &Value::Null));
        assert_eq!(read(&h.folder(&next)).unwrap().edits["fix"], json!({"0":"Hallo"}), "it is on the disk before anything else is changed");
        assert_eq!(heard(&h, &desk, &project, &next)["kept"], 0, "it is said once");
        assert_eq!(seen(&h, &desk, &project)["jobs"][0]["result"]["edited"], 1);
        // Another Studio still works with the older words. Both ways in find that too.
        fix(&h, &two, &project, &job, 1, "you").unwrap();
        assert_eq!(heard(&h, &desk, &project, &next)["edits"]["fix"], json!({"0":"Hallo","1":"you"}));
        fix(&h, &two, &project, &job, 1, "ya").unwrap();
        assert_eq!(fix(&h, &desk, &project, &next, 0, "Hey").unwrap()["edits"]["fix"], json!({"0":"Hey","1":"ya"}));
        // A recording in which nobody says that any more.
        fs::write(h.dir.path().join("clip.mp4"), b"\0\0\0 cut").unwrap();
        let last = spoken(&h, &desk, &project, others);
        let all = heard(&h, &desk, &project, &last);
        assert_eq!((&all["edits"]["fix"], &all["lost"]), (&json!({}), &json!([[0.0,"Hello","Hey"],[0.6,"there","ya"]])));
        let answer = h.go(&desk, "correct", json!({"id":last["id"],"change":{"seen":true}}), &project).unwrap();
        assert!(answer["lost"].is_null() && heard(&h, &Desk::default(), &project, &last)["lost"].is_null());
    }

    /// Two versions, the second still being written. Ends when it is told to.
    fn makes(_: &Path, folder: &Path, _: &Tool, _: &Value, stop: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        half(folder);
        while !stop.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(5)); }
        (Err(Stopped::Cancelled), Used::default())
    }
    fn half(folder: &Path) {
        fs::write(folder.join("files/Film_delivery_v01.json"), r#"{"path":"C:/Users/Jo"}"#).unwrap();
        fs::write(folder.join("files/Film_vertical_v01.producer-part.mp4"), b"half").unwrap();
        fs::write(folder.join("files/Film_square_v01.mp4"), b"an hour of encoding").unwrap();
    }
    fn complete(_: &Path, folder: &Path, _: &Tool, _: &Value, stop: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        half(folder);
        while !stop.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(5)); }
        let answer = json!({"files":[{"target":"square","file":"Film_square_v01.mp4","bytes":19,"sha256":"ab","path":"C:/Users/Jo/x.mp4","checked":{}}],"failed":[]});
        fs::write(folder.join("work/receipt.json"), answer.to_string()).unwrap();
        (Ok(answer), Used::default())
    }
    fn versions(h: &Home, desk: &Desk, project: &Value, play: Play) -> Value {
        let source = handoff::linked(&h.media).unwrap();
        let ask = Request { tool: tools::find("versions").unwrap(), source, subject: "export-1".into(), reference: None, sources: Vec::new(),
            about: About { title: "Film".into(), video: true, audio: true, ..About::default() }, asked: json!({"places":["square","vertical"],"framing":"fit"}), from: None, again: false };
        desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, play).unwrap()
    }
    fn state(desk: &Desk, job: &Value) -> Status {
        desk.0.lock().unwrap().jobs.iter().find(|j| json!(j.record.id) == job["id"]).unwrap().record.status
    }
    fn go_on(desk: &Desk) { desk.0.lock().unwrap().jobs.iter().for_each(|j| j.stop.store(true, Ordering::Release)); }
    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder.join("files")).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
    /// Another Studio finishing at the worst moment: what to write, and where.
    static BETWEEN: Mutex<Option<(PathBuf, Vec<u8>)>> = Mutex::new(None);
    pub(super) fn between(folder: &Path) {
        let mut plan = BETWEEN.lock().unwrap();
        if plan.as_ref().is_some_and(|p| p.0 == folder) {
            let (at, bytes) = plan.take().unwrap();
            fs::write(at.join(RECORD), bytes).unwrap();
        }
    }
    /// A job that finished, seen by this desk.
    fn made(h: &Home, project: &Value) -> (Desk, Value) {
        let desk = Desk::default();
        let job = versions(h, &desk, project, complete);
        go_on(&desk);
        until(|| state(&desk, &job) == Status::Done);
        (desk, job)
    }
    /// Copies of a finished job, as another project's or an older history.
    fn history(h: &Home, from: &Value, count: usize, change: impl Fn(&mut Record)) {
        let base = read(&h.folder(from)).unwrap();
        for _ in 0..count {
            let mut r = base.clone();
            r.id = Uuid::new_v4().to_string();
            change(&mut r);
            let folder = storage(h.dir.path()).unwrap().join(&r.id);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join(RECORD), serde_json::to_vec(&r).unwrap()).unwrap();
        }
    }

    #[test]
    fn a_finished_version_survives_a_save_that_failed() {
        use std::os::windows::fs::OpenOptionsExt;
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        let list = |d: &Desk| h.go(d, "watch", json!({}), &project).unwrap()["jobs"].clone();
        let job = versions(&h, &desk, &project, complete);
        let folder = h.folder(&job);
        until(|| folder.join("files/Film_square_v01.mp4").exists());
        // A reader without delete sharing stops the write, as a full drive does.
        let held = File::options().read(true).share_mode(1).open(folder.join(RECORD)).unwrap();
        go_on(&desk);
        until(|| state(&desk, &job) == Status::Done);
        assert_eq!(list(&desk)[0]["unsaved"], true, "the page has to say so");
        assert_eq!(read(&folder).unwrap().status, Status::Running);
        // Studio ends before it could write.
        desk.0.lock().unwrap().jobs.iter_mut().for_each(|j| j.hold = None);
        drop(held);
        let again = list(&Desk::default());
        assert_eq!((&again[0]["status"], &again[0]["result"]["files"][0]["label"]), (&json!("done"), &json!("Square")));
        assert_eq!(names(&folder), ["Film_square_v01.mp4"]);
        // The first one writes it on the next look, if it lives.
        assert_eq!(list(&desk)[0]["unsaved"], false);
        assert!(!folder.join("work").exists());
        assert!(!fs::read_to_string(folder.join(RECORD)).unwrap().contains("Users/Jo"));
    }
    #[test]
    fn a_second_studio_looks_again_once_it_has_the_lock() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let (one, job) = made(&h, &project);
        let folder = h.folder(&job);
        let done = fs::read(folder.join(RECORD)).unwrap();
        // The first look still says running. The job finishes and lets go before the second.
        let mut r = read(&folder).unwrap();
        r.status = Status::Running;
        fs::write(folder.join(RECORD), serde_json::to_vec(&r).unwrap()).unwrap();
        *BETWEEN.lock().unwrap() = Some((folder.clone(), done.clone()));
        let list = h.go(&Desk::default(), "watch", json!({}), &project).unwrap();
        assert!(BETWEEN.lock().unwrap().is_none(), "the order was not tested");
        assert_eq!(list["jobs"][0]["status"], "done");
        assert_eq!(fs::read(folder.join(RECORD)).unwrap(), done);
        assert!(one.file(h.dir.path(), project["id"].as_str().unwrap(), &json!({"id":job["id"],"index":0})).is_ok());
    }
    #[test]
    fn versions_that_were_finished_are_kept_when_the_job_stops() {
        fn breaks(_: &Path, folder: &Path, _: &Tool, _: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            half(folder);
            (Err(Stopped::Failed(run::FULL.into())), Used::default())
        }
        fn swaps(root: &Path, folder: &Path, b: &Tool, c: &Value, d: &AtomicBool, e: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let answer = breaks(root, folder, b, c, d, e);
            fs::write(root.join("clip.mp4"), b"\0\0\0 another take, longer").unwrap();
            answer
        }
        let h = home();
        let project = h.save("A", &Value::Null);
        let at = |job: &Value| h.go(&Desk::default(), "watch", json!({}), &project).unwrap()["jobs"].as_array().unwrap().iter().find(|j| j["id"] == job["id"]).unwrap().clone();
        // Cancelled, interrupted and failed.
        let desk = Desk::default();
        let job = versions(&h, &desk, &project, makes);
        until(|| h.folder(&job).join("files/Film_square_v01.mp4").exists());
        go_on(&desk);
        until(|| state(&desk, &job) == Status::Cancelled);
        let first = Desk::default();
        let cut = versions(&h, &first, &project, makes);
        until(|| h.folder(&cut).join("files/Film_square_v01.mp4").exists());
        first.0.lock().unwrap().jobs.iter_mut().for_each(|j| j.hold = None);
        let desk = Desk::default();
        assert_eq!(h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"][0]["status"], "interrupted");
        let full = versions(&h, &desk, &project, breaks);
        until(|| state(&desk, &full) == Status::Failed);
        for job in [&job, &cut, &full] {
            let now = at(job);
            assert_eq!(now["result"]["files"].as_array().unwrap().len(), 1, "{now}");
            assert_eq!((&now["result"]["files"][0]["label"], &now["bytes"]), (&json!("Square"), &json!(19)));
            assert_eq!(names(&h.folder(job)), ["Film_square_v01.mp4"]);
            assert!(desk.file(h.dir.path(), project["id"].as_str().unwrap(), &json!({"id":job["id"],"index":0})).is_ok());
        }
        assert!(at(&full)["error"].as_str().unwrap().contains("almost full"));
        // A source that changed still gives nothing.
        let swapped = versions(&h, &desk, &project, swaps);
        until(|| state(&desk, &swapped) == Status::Failed);
        assert!(at(&swapped)["result"].is_null() && names(&h.folder(&swapped)).is_empty());
        go_on(&first);
    }
    #[test]
    fn a_job_that_made_nothing_is_not_ready() {
        fn none(_: &Path, _: &Path, _: &Tool, _: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            (Ok(json!({"files":[],"failed":[{"target":"square","error":"No luck"},{"target":"vertical","error":"Too odd"}]})), Used::default())
        }
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        let job = versions(&h, &desk, &project, none);
        until(|| !desk.0.lock().unwrap().jobs[0].record.status.open());
        let r = read(&h.folder(&job)).unwrap();
        assert_eq!((r.status, r.error.as_deref()), (Status::Failed, Some("None of the versions could be made.")));
        assert_eq!(r.result["failed"][1]["error"], "Too odd");
    }
    #[test]
    fn versions_are_listed_until_the_person_removes_them() {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let h = home();
        let project = h.save("A", &Value::Null);
        let (_, job) = made(&h, &project);
        // Another project works a lot, and so does this one.
        history(&h, &job, 205, |r| { r.created = "2099-01-01T00:00:00.000Z".into(); r.project = "other".into(); });
        history(&h, &job, 205, |r| { r.created = "2099-01-01T00:00:00.000Z".into(); r.result = Value::Null; });
        let lost = storage(h.dir.path()).unwrap().join(Uuid::new_v4().to_string());
        fs::create_dir_all(lost.join("files")).unwrap();
        // An abandoned result has no record at all. A broken record can
        // still hold a person's work, even if only its first byte is readable.
        fs::write(lost.join("files/a.mp4"), vec![0; 5001]).unwrap();
        let hour = std::time::SystemTime::now() - Duration::from_secs(3600);
        File::options().access_mode(0x100).custom_flags(0x0200_0000).open(&lost).unwrap()
            .set_times(fs::FileTimes::new().set_created(hour)).unwrap();
        let damaged = storage(h.dir.path()).unwrap().join(Uuid::new_v4().to_string());
        fs::create_dir_all(damaged.join("files")).unwrap();
        fs::write(damaged.join(RECORD), b"{").unwrap();
        fs::write(damaged.join("files/a.mp4"), vec![0; 5000]).unwrap();
        let desk = Desk::default();
        let list = h.go(&desk, "watch", json!({}), &project).unwrap();
        let jobs = list["jobs"].as_array().unwrap();
        assert_eq!(jobs.len(), MAX_KEPT + 1);
        assert_eq!((&jobs[MAX_KEPT]["id"], &jobs[MAX_KEPT]["bytes"]), (&job["id"], &json!(19)));
        assert_eq!(list["lost"], json!({"count":1,"bytes":5001}));
        assert_eq!(list["closed"], 1);
        assert!(desk.remove(h.dir.path(), "other", &job["id"]).is_err(), "another project cannot remove it");
        let open = h.add(&desk, &project, waits).unwrap();
        assert!(h.go(&desk, "remove", json!({"id":open["id"]}), &project).is_err());
        go_on(&desk);
        h.go(&desk, "remove", json!({"id":job["id"]}), &project).unwrap();
        assert!(!h.folder(&job).exists());
        h.go(&desk, "remove-lost", json!({}), &project).unwrap();
        assert!(!lost.exists());
        assert_eq!(fs::read(damaged.join(RECORD)).unwrap(), b"{".to_vec());
        assert_eq!(fs::read(damaged.join("files/a.mp4")).unwrap(), vec![0; 5000]);
        assert_eq!(h.go(&desk, "watch", json!({}), &project).unwrap()["lost"]["count"], 0);
        // Only this library's own folders can be named.
        for id in ["..", "", "../movies"] { assert!(h.go(&desk, "remove", json!({"id":id}), &project).is_err()); }
    }
    #[test]
    fn a_job_needs_room_and_leaves_some() {
        assert!(enough(Path::new("C:\\"), 0, 0).is_ok());
        let short = enough(Path::new("C:\\"), u64::MAX / 2, 0).unwrap_err();
        assert!(short.contains("GB") && short.contains("fewer versions"), "{short}");
        assert!(enough(Path::new("C:\\"), 0, u64::MAX).unwrap_err().contains("almost full"));
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        let film = About { title: "Film".into(), video: true, seconds: 1e9, width: 3840, height: 2160, fps: 30., ..About::default() };
        let ask = Request { tool: tools::find("versions").unwrap(), source: handoff::linked(&h.media).unwrap(), subject: "e".into(), reference: None, sources: Vec::new(), about: film, asked: json!({"places":["master"],"framing":"fit"}), from: None, again: false };
        assert!(desk.add(h.dir.path(), project["id"].as_str().unwrap(), ask, makes).unwrap_err().contains("on this drive first"));
        assert_eq!(fs::read_dir(storage(h.dir.path()).unwrap()).unwrap().count(), 0);
    }
    #[test]
    fn a_version_that_changed_is_not_offered() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let (desk, job) = made(&h, &project);
        let file = || desk.file(h.dir.path(), project["id"].as_str().unwrap(), &json!({"id":job["id"],"index":0}));
        assert_eq!(file().unwrap().1.as_deref(), Some("ab"));
        assert!(h.go(&desk, "look", json!({"id":job["id"],"index":0}), &project).unwrap()["path"].as_str().unwrap().ends_with("Film_square_v01.mp4"));
        fs::write(h.folder(&job).join("files/Film_square_v01.mp4"), b"cut").unwrap();
        assert_eq!(file().unwrap_err(), handoff::DAMAGED);
    }
    #[test]
    fn an_export_is_used_only_in_its_own_project() {
        use crate::movie::exports::tests::finished;
        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let here = || Origin::new(h.phase.project_session.lock().unwrap().here());
        let id = finished(h.dir.path(), &here(), "film.mp4", b"\0\0\0 film of A");
        let ask = asked(h.dir.path(), &json!({"tool":"check","export":id}), &here()).unwrap();
        assert_eq!((ask.about.seconds, ask.about.silent, ask.about.title.as_str()), (4., true, "Film of A"));
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open":next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        for tool in [json!({"tool":"check","export":id}), json!({"tool":"versions","export":id,"settings":{"places":["square"],"framing":"fit"}})] {
            assert!(h.go(&desk, "start", tool, &b).unwrap_err().contains("another project"));
        }
        let _ = a;
        assert_eq!(fs::read_dir(storage(h.dir.path()).unwrap()).unwrap().count(), 0);
    }
    #[test]
    fn a_failure_says_what_to_do_and_shows_no_path() {
        fn broken(_: &Path, _: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let file = settings["file"].as_str().unwrap();
            (Err(Stopped::Failed(format!("Cannot read this media: [mov @ 0000] moov atom not found {file}: Invalid data"))), Used::default())
        }
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        let job = h.add(&desk, &project, broken).unwrap();
        until(|| state(&desk, &job) == Status::Failed);
        let seen = h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"][0].clone();
        assert_eq!((seen["error"].as_str(), seen["unreadable"].as_bool()), (Some("Studio cannot read this file. It may be damaged."), Some(true)));
        let user = h.dir.path().parent().unwrap().file_name().unwrap().to_str().unwrap().to_owned();
        for text in [seen.to_string(), fs::read_to_string(h.folder(&job).join(RECORD)).unwrap()] {
            assert!(!text.contains("clip.mp4: ") && !text.contains(&format!("{user}\\")), "{text}");
        }
    }
    #[test]
    fn a_text_file_named_like_a_movie_reads_no_other_file() {
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        fs::write(h.dir.path().join("private.mp4"), b"\0\0\0 private").unwrap();
        fs::write(h.dir.path().join("clip.mp4"), "ffconcat version 1.0\nfile private.mp4\n").unwrap();
        assert!(h.add(&desk, &project, finds_nothing).unwrap_err().contains("text, not a recording"));
        // Nor when it takes the place of the clip while the job waits.
        let h = home();
        let project = h.save("A", &Value::Null);
        let first = versions(&h, &desk, &project, waits);
        until(|| state(&desk, &first) == Status::Running);
        let job = h.add(&desk, &project, finds_nothing).unwrap();
        fs::write(h.dir.path().join("clip.mp4"), "ffconcat version 1.0\nfile private.mp4\n").unwrap();
        go_on(&desk);
        until(|| !state(&desk, &job).open());
        assert_eq!(state(&desk, &job), Status::Failed);
    }
    fn finds_nothing(_: &Path, _: &Path, _: &Tool, _: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
        panic!("the program must not start")
    }
    #[test]
    fn a_waiting_job_names_only_a_job_that_is_really_running() {
        let h = home();
        let (desk, project) = (Desk::default(), h.save("A", &Value::Null));
        let one = h.add(&desk, &project, waits).unwrap();
        assert!(one["behind"].is_null(), "nothing is in front of the first");
        until(|| state(&desk, &one) == Status::Running);
        let two = versions(&h, &desk, &project, waits);
        assert_eq!((&two["behind"]["id"], &two["behind"]["title"], &two["behind"]["own"]), (&one["id"], &json!("clip.mp4"), &json!(true)));
        go_on(&desk);
        until(|| !desk.0.lock().unwrap().working);
    }
    #[test]
    fn a_record_from_before_these_fields_still_opens() {
        let h = home();
        let project = h.save("A", &Value::Null);
        let (_, job) = made(&h, &project);
        let file = h.folder(&job).join(RECORD);
        let mut old: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        for key in ["detail", "unreadable"] { old.as_object_mut().unwrap().remove(key); }
        for key in ["seconds", "width", "height", "fps", "silent"] { old["about"].as_object_mut().unwrap().remove(key); }
        fs::write(&file, old.to_string()).unwrap();
        assert_eq!(h.go(&Desk::default(), "watch", json!({}), &project).unwrap()["jobs"][0]["status"], "done");
    }
    #[test]
    fn clearing_never_follows_a_link() {
        let d = tempfile::tempdir().unwrap();
        let (job, other) = (d.path().join("job"), d.path().join("other"));
        fs::create_dir_all(job.join("work")).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(other.join("original.mp4"), b"x").unwrap();
        for at in [job.join("files"), job.join("work").join("inner")] {
            assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&at).arg(&other).output().unwrap().status.success());
        }
        assert!(tools::owned(&job.join("files"), "original.mp4").is_err());
        clear(&job, &["kept.mp4".into()]);
        clear(&job, &[]);
        assert!(other.join("original.mp4").exists() && !job.join("work").exists());
    }
    #[test]
    fn reference_media_is_validated_hidden_and_verified() {
        fn color_ok(_: &Path, folder: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            assert!(settings["reference"]["file"].as_str().is_some_and(|p| p.ends_with("ref.mp4")));
            fs::write(folder.join("work/receipt.json"), "{}").unwrap();
            (Ok(json!({
                "shots":[{
                    "file": settings["file"],
                    "grade":{"exposure":0.2,"contrast":0.0,"temperature":0.1,"tint":0.0,"saturation":0.0,"look":"neutral"},
                    "slider_difference":0.4,
                    "measured":{"distance_before":10.0,"distance_after":2.0,"shared_colors":0.9,"exposure_stops":0.2},
                    "warnings":[]
                }],
                "warnings":[]
            })), Used::default())
        }
        fn swap_ref(root: &Path, folder: &Path, tool: &Tool, settings: &Value, stop: &AtomicBool, live: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let res = color_ok(root, folder, tool, settings, stop, live);
            fs::write(root.join("ref.mp4"), b"\0\0\0 replaced reference").unwrap();
            res
        }
        let h = home();
        let desk = Desk::default();
        let project = h.save("Color", &Value::Null);
        let ref_media = link(&h.dir.path().join("ref.mp4"), "asset-ref");
        let audio_ref = link(&h.dir.path().join("voice.wav"), "asset-wav");
        // Missing, forged, audio-only, or unexpected reference must fail cleanly.
        for bad in [
            json!({"tool":"match-color","media":h.media}),
            json!({"tool":"copy-look","media":h.media,"reference":{"id":"r","path":ref_media["path"]}}),
            json!({"tool":"match-color","media":h.media,"reference":audio_ref}),
            json!({"tool":"shots","media":h.media,"reference":ref_media}),
            json!({"tool":"auto-color","media":h.media,"reference":ref_media}),
        ] {
            assert!(h.go(&desk, "start", bad.clone(), &project).is_err(), "{bad}");
        }
        let req = asked(h.dir.path(), &json!({"tool":"match-color","media":h.media,"reference":ref_media,"settings":{}}), &Origin::default()).unwrap();
        let job = desk.add(h.dir.path(), project["id"].as_str().unwrap(), req, color_ok).unwrap();
        until(|| state(&desk, &job) == Status::Done);
        let view = h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"][0].clone();
        assert_eq!(view["reference"]["id"], "asset-ref");
        assert!(view["reference"].get("grant").is_none());
        assert!(!view.to_string().contains("ref.mp4"));
        let disk = fs::read_to_string(h.folder(&job).join(RECORD)).unwrap();
        assert!(!disk.contains("ref.mp4"));
        assert_eq!(view["result"]["grade"]["exposure"], 0.2);

        // Changing the reference file mid-job discards the stale result.
        let req2 = asked(h.dir.path(), &json!({"tool":"match-color","media":h.media,"reference":ref_media,"settings":{}}), &Origin::default()).unwrap();
        let stale = desk.add(h.dir.path(), project["id"].as_str().unwrap(), req2, swap_ref).unwrap();
        until(|| !state(&desk, &stale).open());
        assert_eq!(state(&desk, &stale), Status::Failed);
        assert!(h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"].as_array().unwrap().iter().find(|j| j["id"] == stale["id"]).unwrap()["result"].is_null());
    }
    #[test]
    fn multi_source_media_is_validated_hidden_and_verified() {
        fn mix_ok(_: &Path, folder: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let tracks = settings["tracks"].as_array().unwrap();
            assert_eq!(tracks.len(), 2);
            assert!(tracks[0]["file"].as_str().is_some_and(|p| p.ends_with("voice.wav")));
            assert!(tracks[1]["file"].as_str().is_some_and(|p| p.ends_with("music.wav")));
            assert!(tracks[0].get("asset_id").is_none());
            fs::write(folder.join("work/preview.wav"), b"RIFFwav-after").unwrap();
            fs::write(folder.join("work/before.wav"), b"RIFFwav-before").unwrap();
            let answer = json!({
                "preset": "mix",
                "preview": folder.join("work/preview.wav"),
                "before_preview": {"file": folder.join("work/before.wav"), "lufs": -16.0, "gain_db": -1.0},
                "stems": [],
                "settings": {
                    "version": 1,
                    "tracks": [
                        {"name": "Voice", "role": "voice", "file": tracks[0]["file"], "audio_track": 0, "start": 0.0, "mute": false, "gain_db": 0.0, "balance_db": 0.0, "channels": "both", "eq": [], "duck": null},
                        {"name": "Music", "role": "music", "file": tracks[1]["file"], "audio_track": 0, "start": 0.0, "mute": false, "gain_db": -9.0, "balance_db": 0.0, "channels": "both", "eq": [], "duck": {"depth_db": 5.0, "lookahead_ms": 60.0, "attack_ms": 150.0, "hold_ms": 350.0, "release_ms": 600.0}}
                    ],
                    "speech": [[0.5, 2.0]],
                    "master": {"target_lufs": -16.0, "true_peak": -1.5, "gain_db": null}
                },
                "automation": [],
                "notes": [],
                "warnings": [],
                "before": {"lufs": -14.0, "true_peak": -0.5, "voice_over_rest_db": 4.0},
                "after": {"lufs": -16.0, "true_peak": -1.6, "voice_over_rest_db": 15.0},
                "master": {"gain_db": -1.0, "on_target": true, "limiter_deepest_db": 0.2, "limiter_busy_share": 0.0},
                "duration": 4.0
            });
            fs::write(folder.join("work/receipt.json"), answer.to_string()).unwrap();
            (Ok(answer), Used::default())
        }
        fn swap_secondary(root: &Path, folder: &Path, tool: &Tool, settings: &Value, stop: &AtomicBool, live: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let res = mix_ok(root, folder, tool, settings, stop, live);
            fs::write(root.join("music.wav"), b"RIFF\x24\x00\x00\x00WAVE replaced music track").unwrap();
            res
        }
        let h = home();
        let desk = Desk::default();
        let project = h.save("Mix", &Value::Null);
        let voice_path = h.dir.path().join("voice.wav");
        let music_path = h.dir.path().join("music.wav");
        fs::write(&voice_path, b"RIFF\x24\x00\x00\x00WAVEfmt voice").unwrap();
        fs::write(&music_path, b"RIFF\x24\x00\x00\x00WAVEfmt music").unwrap();
        let voice_media = json!({"id":"asset-voice","path":voice_path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"),"grant":crate::phase6::protect(&format!("producer.movie.media/1\n{}", voice_path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"))).unwrap()});
        let music_media = json!({"id":"asset-music","path":music_path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"),"grant":crate::phase6::protect(&format!("producer.movie.media/1\n{}", music_path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"))).unwrap()});
        let settings = json!({
            "title": "Podcast Mix",
            "tracks": [
                {"asset_id": "asset-voice", "role": "voice", "name": "Voice", "audio_track": 0, "start": 0.0},
                {"asset_id": "asset-music", "role": "music", "name": "Music", "audio_track": 0, "start": 0.0}
            ]
        });
        for bad in [
            json!({"tool":"voice-mix","media":voice_media,"settings":settings}),
            json!({"tool":"voice-mix","media":voice_media,"sources":[voice_media,{"id":"asset-music","path":music_path}],"settings":settings}),
            json!({"tool":"voice-mix","media":voice_media,"sources":[voice_media],"settings":settings}),
            json!({"tool":"voice-mix","media":voice_media,"sources":[voice_media,voice_media],"settings":settings}),
            json!({"tool":"shots","media":h.media,"sources":[voice_media]}),
        ] {
            assert!(h.go(&desk, "start", bad.clone(), &project).is_err(), "{bad}");
        }
        let req = asked(h.dir.path(), &json!({"tool":"voice-mix","media":voice_media,"sources":[voice_media,music_media],"settings":settings}), &Origin::default()).unwrap();
        let job = desk.add(h.dir.path(), project["id"].as_str().unwrap(), req, mix_ok).unwrap();
        until(|| state(&desk, &job) == Status::Done);
        let view = h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"][0].clone();
        assert_eq!(view["sources"].as_array().unwrap().len(), 2);
        assert!(view["sources"][0].get("grant").is_none());
        let text = view.to_string();
        assert!(!text.contains("voice.wav") && !text.contains("music.wav"));
        let disk = fs::read_to_string(h.folder(&job).join(RECORD)).unwrap();
        assert!(!disk.contains("voice.wav") && !disk.contains("music.wav"));

        let req2 = asked(h.dir.path(), &json!({"tool":"voice-mix","media":voice_media,"sources":[voice_media,music_media],"settings":settings}), &Origin::default()).unwrap();
        let stale = desk.add(h.dir.path(), project["id"].as_str().unwrap(), req2, swap_secondary).unwrap();
        until(|| !state(&desk, &stale).open());
        assert_eq!(state(&desk, &stale), Status::Failed);
        assert!(h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"].as_array().unwrap().iter().find(|j| j["id"] == stale["id"]).unwrap()["result"].is_null());
    }
    #[test]
    fn sync_multi_source_is_validated_hidden_and_verified() {
        fn sync_ok(_: &Path, folder: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            assert!(settings["reference"]["file"].as_str().is_some_and(|p| p.ends_with("ref.wav")));
            assert!(settings["cameras"][0]["file"].as_str().is_some_and(|p| p.ends_with("cam.wav")));
            assert!(settings["reference"].get("asset_id").is_none());
            let answer = json!({
                "preset": "sync",
                "reference": settings["reference"]["file"],
                "synced": 1,
                "refused": 0,
                "cameras": [{
                    "file": settings["cameras"][0]["file"],
                    "synced": true,
                    "method": "waveform",
                    "offset_seconds": 2.0,
                    "drift_ppm": 0.0,
                    "speed": 1.0,
                    "confidence": 0.95,
                    "residual": {"start": {"camera_seconds": 0.0, "ms": 0.1}, "end": {"camera_seconds": 10.0, "ms": -0.1}, "worst_ms": 0.1},
                    "overlap": {"camera_start": 0.0, "camera_end": 10.0, "seconds": 10.0, "matched_from": 0.0, "matched_to": 10.0},
                    "parts": [],
                    "windows": {"tested": 10, "with_sound": 10, "matched": 10, "steady": 10},
                    "warnings": []
                }]
            });
            fs::write(folder.join("work/receipt.json"), answer.to_string()).unwrap();
            (Ok(answer), Used::default())
        }
        fn swap_cam(root: &Path, folder: &Path, tool: &Tool, settings: &Value, stop: &AtomicBool, live: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            let res = sync_ok(root, folder, tool, settings, stop, live);
            fs::write(root.join("cam.wav"), b"RIFF\x24\x00\x00\x00WAVE replaced cam").unwrap();
            res
        }
        let h = home();
        let desk = Desk::default();
        let project = h.save("Sync", &Value::Null);
        let ref_path = h.dir.path().join("ref.wav");
        let cam_path = h.dir.path().join("cam.wav");
        fs::write(&ref_path, b"RIFF\x24\x00\x00\x00WAVEfmt ref").unwrap();
        fs::write(&cam_path, b"RIFF\x24\x00\x00\x00WAVEfmt cam").unwrap();
        let ref_clean = ref_path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
        let cam_clean = cam_path.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
        let ref_media = json!({"id":"asset-ref","path":ref_clean,"grant":crate::phase6::protect(&format!("producer.movie.media/1\n{ref_clean}")).unwrap()});
        let cam_media = json!({"id":"asset-cam","path":cam_clean,"grant":crate::phase6::protect(&format!("producer.movie.media/1\n{cam_clean}")).unwrap()});
        let settings = json!({
            "title": "Scene Sync",
            "reference": {"asset_id": "asset-ref", "audio_track": 0},
            "cameras": [{"asset_id": "asset-cam", "audio_track": 0, "name": "Cam B"}],
            "method": "auto",
            "render": false
        });
        let req = asked(h.dir.path(), &json!({"tool":"sync-cameras","media":ref_media,"sources":[ref_media,cam_media],"settings":settings}), &Origin::default()).unwrap();
        let job = desk.add(h.dir.path(), project["id"].as_str().unwrap(), req, sync_ok).unwrap();
        until(|| state(&desk, &job) == Status::Done);
        let view = h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"][0].clone();
        assert!(!view.to_string().contains("ref.wav") && !view.to_string().contains("cam.wav"));
        assert!(view["sources"][0].get("grant").is_none());
        let disk = fs::read_to_string(h.folder(&job).join(RECORD)).unwrap();
        assert!(!disk.contains("ref.wav") && !disk.contains("cam.wav"));
        let req2 = asked(h.dir.path(), &json!({"tool":"sync-cameras","media":ref_media,"sources":[ref_media,cam_media],"settings":settings}), &Origin::default()).unwrap();
        let stale = desk.add(h.dir.path(), project["id"].as_str().unwrap(), req2, swap_cam).unwrap();
        until(|| !state(&desk, &stale).open());
        assert_eq!(state(&desk, &stale), Status::Failed);
        assert!(h.go(&desk, "watch", json!({}), &project).unwrap()["jobs"].as_array().unwrap().iter().find(|j| j["id"] == stale["id"]).unwrap()["result"].is_null());
    }
    #[test]
    fn reframe_track_job_id_is_validated_scoped_and_hidden() {
        fn track_ok(_: &Path, folder: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            assert!(settings["box"]["width"].as_f64().is_some());
            fs::write(folder.join("work/track.json"), b"{\"frames\":[[0,0.1,0.2,0.2,0.3,1.0,\"person\"]]}").unwrap();
            let answer = json!({
                "preset": "track",
                "source": settings["file"],
                "source_mark": "m1",
                "track": folder.join("work/track.json"),
                "box": settings["box"],
                "corrections": [],
                "frames": 1,
                "duration": 0.0,
                "found": 1,
                "guessed": 0,
                "lost": 0,
                "last_seen": null,
                "damaged": false,
                "cuts": [],
                "stretches": [],
                "review": [],
                "unsure": [],
                "keyframes": [],
                "note": "Watch every result.",
                "review_required": true
            });
            fs::write(folder.join("work/receipt.json"), answer.to_string()).unwrap();
            (Ok(answer), Used::default())
        }
        fn reframe_ok(_: &Path, folder: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            assert!(settings["track"].as_str().is_some_and(|p| p.ends_with("track.json")));
            assert!(settings.get("track_job_id").is_none());
            let answer = json!({
                "preset": "reframe",
                "source": settings["file"],
                "source_mark": "m1",
                "damaged": false,
                "aspect": "9:16",
                "mode": "fill",
                "output": null,
                "camera": folder.join("work/camera.json"),
                "width": 1080,
                "height": 1920,
                "fps": 30.0,
                "frames": 30,
                "followed": "subject",
                "subject_visible": {"percent": 100.0, "frames_fully_visible_percent": 100.0, "worst_percent": 100.0, "worst_time": 0.0, "frames": 30},
                "keep": [],
                "clear_area_covered_percent": 0.0,
                "shots": [],
                "path": [],
                "keyframes": [],
                "motion": {"max_speed": 0.2, "max_acceleration": 0.5, "speed_limit": 1.5, "acceleration_limit": 3.0, "still_percent": 20.0},
                "advice": [],
                "unsure": [],
                "note": "Watch every result.",
                "review_required": true
            });
            fs::write(folder.join("work/receipt.json"), answer.to_string()).unwrap();
            (Ok(answer), Used::default())
        }
        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let t_req = asked(
            h.dir.path(),
            &json!({"tool":"track-subject","media":h.media,"settings":{"box":{"x":0.1,"y":0.2,"width":0.2,"height":0.3,"time":0.0}}}),
            &Origin::default(),
        ).unwrap();
        let t_job = desk.add(h.dir.path(), a["id"].as_str().unwrap(), t_req, track_ok).unwrap();
        until(|| state(&desk, &t_job) == Status::Done);
        // track.json stays private in files/, work/ is cleaned, and `look` is refused.
        assert!(h.folder(&t_job).join("files/track.json").is_file());
        assert!(!h.folder(&t_job).join("work").exists());
        assert!(h.go(&desk, "look", json!({"id": t_job["id"], "index": 0}), &a).is_err());

        // Reject raw path settings.
        for bad in [
            json!({"tool":"reframe-video","media":h.media,"settings":{"track":h.folder(&t_job).join("files/track.json")}}),
            json!({"tool":"reframe-video","media":h.media,"settings":{"previous":h.folder(&t_job).join("record.json")}}),
            json!({"tool":"reframe-video","media":h.media,"settings":{"file":h.media["path"]}}),
        ] {
            assert!(h.go(&desk, "start", bad.clone(), &a).is_err(), "{bad}");
        }

        // Same project resolves track_job_id cleanly without leaking paths in record.json.
        let r_req = asked(
            h.dir.path(),
            &json!({"tool":"reframe-video","media":h.media,"settings":{"aspect":"9:16","mode":"fill","track_job_id":t_job["id"],"render":false}}),
            &Origin::default(),
        ).unwrap();
        let r_job = desk.add(h.dir.path(), a["id"].as_str().unwrap(), r_req, reframe_ok).unwrap();
        until(|| state(&desk, &r_job) == Status::Done);
        let disk = fs::read_to_string(h.folder(&r_job).join(RECORD)).unwrap();
        let dir_esc = h.dir.path().to_string_lossy().replace('\\', "\\\\");
        assert!(!disk.contains("track.json") && !disk.contains(&dir_esc) && !disk.contains(r"\\clip.mp4") && !disk.contains("/clip.mp4"));

        // Different project cannot reference A's track job.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open":next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        let b_req = asked(
            h.dir.path(),
            &json!({"tool":"reframe-video","media":h.media,"settings":{"aspect":"9:16","mode":"fill","track_job_id":t_job["id"],"render":false}}),
            &Origin::default(),
        ).unwrap();
        let b_job = desk.add(h.dir.path(), b["id"].as_str().unwrap(), b_req, reframe_ok).unwrap();
        until(|| !state(&desk, &b_job).open());
        assert_eq!(state(&desk, &b_job), Status::Failed);
    }
    #[test]
    fn speakers_find_edit_match_and_isolation() {
        fn diarize_ok(_: &Path, folder: &Path, _: &Tool, settings: &Value, _: &AtomicBool, _: &Mutex<Live>) -> (Result<Value, Stopped>, Used) {
            assert_eq!(settings["engine"], "built-in");
            assert!(settings["project"].is_string());
            let doc = json!({"format":"producer-speakers-1","project":settings["project"],"analysis":"0123456789abcdef","revision":1});
            fs::write(folder.join("work/speakers.json"), doc.to_string()).unwrap();
            let answer = json!({
                "preset": "diarize",
                "speakers_file": folder.join("work/speakers.json"),
                "project": settings["project"],
                "analysis": "0123456789abcdef",
                "revision": 1,
                "source": settings["file"],
                "duration": 10.0,
                "engine": {"name": "built-in", "trained_model": false},
                "speakers": [
                    {"id": "A", "name": null, "label": "Speaker A", "seconds": 5.0, "turns": 1},
                    {"id": "B", "name": null, "label": "Speaker B", "seconds": 5.0, "turns": 1}
                ],
                "turns": [
                    {"id": "t0001", "speaker": "A", "start": 0.5, "end": 5.5, "uncertainty": 0.1, "overlap": 0.0, "by": "program", "check": false},
                    {"id": "t0002", "speaker": "B", "start": 5.6, "end": 10.0, "uncertainty": 0.4, "overlap": 0.0, "by": "program", "check": true}
                ],
                "words": 0,
                "words_without_speaker": 0,
                "voices": [{"a": "A", "b": "B", "alike": false}],
                "speech_over_background_db": 20.0,
                "reliability": {"level": "clear", "reasons": [], "note": "Found without a trained voice model."},
                "review_required": true
            });
            fs::write(folder.join("work/receipt.json"), answer.to_string()).unwrap();
            (Ok(answer), Used::default())
        }
        fn sub_ok(_: &Path, folder: &Path, preset: &str, settings: &Value) -> Result<Value, Stopped> {
            match preset {
                "edit-speakers" => {
                    assert_eq!(settings["changes"][0]["confirmed"], true);
                    let doc = json!({"format":"producer-speakers-1","project":settings["project"],"analysis":"0123456789abcdef","revision":2});
                    fs::write(folder.join("work/speakers.json"), doc.to_string()).unwrap();
                    Ok(json!({
                        "preset": "edit-speakers",
                        "speakers_file": folder.join("work/speakers.json"),
                        "project": settings["project"],
                        "analysis": "0123456789abcdef",
                        "revision": 2,
                        "duration": 10.0,
                        "engine": {"name": "built-in", "trained_model": false},
                        "speakers": [
                            {"id": "A", "name": "Maya", "label": "Maya", "seconds": 5.0, "turns": 1},
                            {"id": "B", "name": null, "label": "Speaker B", "seconds": 5.0, "turns": 1}
                        ],
                        "turns": [
                            {"id": "t0001", "speaker": "A", "start": 0.5, "end": 5.5, "uncertainty": 0.1, "overlap": 0.0, "by": "program", "check": false},
                            {"id": "t0002", "speaker": "B", "start": 5.6, "end": 10.0, "uncertainty": 0.4, "overlap": 0.0, "by": "program", "check": true}
                        ],
                        "words": 0,
                        "words_without_speaker": 0,
                        "reliability": {"level": "clear", "reasons": [], "note": "Found without a trained voice model."},
                        "changed": [{"change": "name", "speaker": "A", "name": "Maya"}],
                        "joined_turns": [],
                        "review_required": true
                    }))
                }
                "match-turns" => Ok(json!({
                    "preset": "match-turns",
                    "project": settings["project"],
                    "analysis": "0123456789abcdef",
                    "revision": 2,
                    "turn": {"turn": "t0001", "speaker": "A", "start": 0.5, "end": 5.5, "alike": 1.0, "text": ""},
                    "to": settings["to"],
                    "matches": [],
                    "unsure": [],
                    "not_compared": [],
                    "seconds": 0.0,
                    "change": {"change": "move", "turns": ["t0001"], "to": settings["to"]},
                    "review_required": true
                })),
                _ => Err(Stopped::Failed("unexpected".into())),
            }
        }
        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let a_id = a["id"].as_str().unwrap();
        let req = asked(
            h.dir.path(),
            &json!({"tool":"find-speakers","media":h.media,"settings":{"people":2}}),
            &Origin::default(),
        ).unwrap();
        let job = desk.add(h.dir.path(), a_id, req, diarize_ok).unwrap();
        until(|| state(&desk, &job) == Status::Done);
        // speakers.json stays private inside files/, work/ is cleaned, `look` is refused.
        assert!(h.folder(&job).join("files/speakers.json").is_file());
        assert!(!h.folder(&job).join("work").exists());
        assert!(h.go(&desk, "look", json!({"id": job["id"], "index": 0}), &a).is_err());

        // Require confirmed: true when naming a speaker.
        assert!(desk.edit_speakers(
            h.dir.path(), a_id,
            &json!({"id": job["id"], "analysis": "0123456789abcdef", "revision": 1, "changes": [{"change":"name","speaker":"A","name":"Maya"}]}),
            sub_ok
        ).is_err());

        // Edit succeeds, persists revision 2, preserves voices/speech_over_background_db, and leaks no paths.
        let edited = desk.edit_speakers(
            h.dir.path(), a_id,
            &json!({"id": job["id"], "analysis": "0123456789abcdef", "revision": 1, "changes": [{"change":"name","speaker":"A","name":"Maya","confirmed":true}]}),
            sub_ok
        ).unwrap();
        assert_eq!(edited["job"]["result"]["revision"], 2);
        assert_eq!(edited["job"]["result"]["speakers"][0]["label"], "Maya");
        assert_eq!(edited["job"]["result"]["speech_over_background_db"], 20.0);
        assert!(!edited.to_string().contains("speakers.json"));

        // Match preview verifies source and returns clean result without paths.
        let matched = desk.match_speakers(
            h.dir.path(), a_id,
            &json!({"id": job["id"], "turn": "t0001", "to": "B"}),
            sub_ok
        ).unwrap();
        assert_eq!(matched["revision"], 2);
        assert!(!matched.to_string().contains("speakers.json"));

        // Cross-project edit and previous_job_id are refused.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open":next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        let b_id = b["id"].as_str().unwrap();
        assert!(desk.edit_speakers(
            h.dir.path(), b_id,
            &json!({"id": job["id"], "analysis": "0123456789abcdef", "revision": 2, "changes": [{"change":"confirm","turns":["t0001"]}]}),
            sub_ok
        ).is_err());
        let b_req = asked(
            h.dir.path(),
            &json!({"tool":"find-speakers","media":h.media,"settings":{"previous_job_id":job["id"]}}),
            &Origin::default(),
        ).unwrap();
        let b_job = desk.add(h.dir.path(), b_id, b_req, diarize_ok).unwrap();
        until(|| !state(&desk, &b_job).open());
        assert_eq!(state(&desk, &b_job), Status::Failed);
    }

    #[test]
    fn proxy_make_check_discard_relink_and_isolation() {
        fn make_ok(
            _: &Path,
            folder: &Path,
            _: &Tool,
            _: &Value,
            _: &AtomicBool,
            _: &Mutex<Live>,
        ) -> (Result<Value, Stopped>, Used) {
            let work = folder.join("work");
            let bytes = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom";
            fs::write(work.join(proxy::PROXY_FILE), bytes).unwrap();
            fs::write(work.join(proxy::RECEIPT_FILE), b"{\"preset\":\"proxy-make\"}").unwrap();
            let sha = {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(bytes))
            };
            (
                Ok(json!({
                    "preset": "proxy-make",
                    "source": {"path": "C:\\private\\clip.mp4", "bytes": 24, "modified_ms": 1, "sha256": "a".repeat(64), "duration": 4.0},
                    "proxy": {"file": proxy::PROXY_FILE, "path": work.join(proxy::PROXY_FILE), "id": "b".repeat(32), "bytes": bytes.len(), "sha256": sha, "width": 640, "height": 360},
                    "video": {"frames": 120, "frame_rate": "30/1", "average_frame_rate": "30/1", "variable_frame_rate": false, "time_base": "1/30000", "start_timecode": null, "rotation": 0.0, "source_time_at_zero": 0.0},
                    "audio_tracks": 1,
                    "gpu": false,
                    "frame_times_match": true,
                    "source_damaged": false,
                    "times_smaller": 1.0,
                    "speed": 2.0,
                    "notes": []
                })),
                Used::default(),
            )
        }
        fn sub_ok(_: &Path, _: &Path, preset: &str, settings: &Value) -> Result<Value, Stopped> {
            match preset {
                "proxy-check" => Ok(json!({
                    "preset": "proxy-check",
                    "status": "ready",
                    "message": "The proxy and its original match.",
                    "edit_with": "C:\\secret\\proxy.mp4",
                    "export_with": "C:\\secret\\clip.mp4",
                    "source_time_at_zero": 0.0,
                    "reconnected": settings.get("source").is_some(),
                    "checked": "content"
                })),
                "proxy-discard" => Ok(json!({
                    "preset": "proxy-discard",
                    "deleted": "C:\\secret\\proxy.mp4",
                    "freed_bytes": 24,
                    "original_preserved": true
                })),
                "relink" => {
                    let folder = settings["folders"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(Value::as_str)
                        .map(PathBuf::from)
                        .find(|p| p.file_name().and_then(|n| n.to_str()) == Some("takes"))
                        .unwrap();
                    let hit = folder.join("renamed.mp4");
                    let bad = folder.join("note.mp4");
                    assert_eq!(settings["missing"][0]["sha256"], "a".repeat(64));
                    Ok(json!({
                        "preset": "relink",
                        "items": [
                            {"id": "m1", "path": "clip.mp4", "status": "matched", "message": "The content is identical.", "match": hit, "proof": "content", "candidates": [], "candidate_count": 0},
                            {"id": "m2", "path": "other.mp4", "status": "matched", "message": "The content is identical.", "match": bad, "proof": "content", "candidates": [], "candidate_count": 0}
                        ],
                        "matched": 2, "choose": 0, "not_found": 0,
                        "searched_files": 2, "read_files": 2, "read_bytes": 48, "probed_files": 0,
                        "skipped_folders": [{"folder": folder, "reason": "Skipped"}],
                        "seconds": 0.01
                    }))
                }
                _ => Err(Stopped::Failed("unexpected".into())),
            }
        }
        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let a_id = a["id"].as_str().unwrap();
        let req = asked(
            h.dir.path(),
            &json!({"tool": "make-proxy", "media": h.media, "settings": {"height": 360}}),
            &Origin::default(),
        )
        .unwrap();
        let job = desk.add(h.dir.path(), a_id, req, make_ok).unwrap();
        until(|| state(&desk, &job) == Status::Done);

        // proxy.mp4 and receipt.json staged; receipt.json never exposed via look or record.json.
        assert!(h.folder(&job).join("files/proxy.mp4").is_file());
        assert!(h.folder(&job).join("files/receipt.json").is_file());
        assert!(!h.folder(&job).join("work").exists());
        assert!(h.go(&desk, "look", json!({"id": job["id"], "index": 0}), &a).is_ok());
        assert!(h.go(&desk, "look", json!({"id": job["id"], "index": 1}), &a).is_err());
        let rec_text = fs::read_to_string(h.folder(&job).join("record.json")).unwrap();
        assert!(!rec_text.contains("receipt.json"));
        assert!(!rec_text.contains("C:\\\\private"));

        // proxy-check strips edit_with/export_with paths.
        let checked = desk
            .check_proxy(h.dir.path(), a_id, &json!({"id": job["id"], "quick": false}), sub_ok)
            .unwrap();
        assert_eq!(checked["check"]["status"], "ready");
        assert_eq!(checked["check"]["edit_ready"], true);
        assert!(!checked.to_string().contains("C:\\\\secret"));

        // Relink seals valid candidate tickets, downgrades text playlists, and strips skipped paths.
        let takes = artifact_dir(h.dir.path()).join("takes");
        fs::create_dir_all(&takes).unwrap();
        fs::write(takes.join("renamed.mp4"), b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom").unwrap();
        fs::write(takes.join("note.mp4"), b"ffconcat version 1.0\nfile x.mp4\n").unwrap();
        let relink = desk
            .relink_media(
                h.dir.path(),
                a_id,
                &json!({
                    "items": [
                        {"id": "m1", "name": "clip.mp4", "size": 24, "proxy_job_id": job["id"]},
                        {"id": "m2", "name": "other.mp4", "size": 31}
                    ],
                    "library": true
                }),
                sub_ok,
            )
            .unwrap();
        assert_eq!(relink["items"][0]["status"], "matched");
        assert_eq!(relink["items"][0]["match"]["file_name"], "renamed.mp4");
        assert_eq!(relink["items"][1]["status"], "not_found");
        assert_eq!(relink["matched"], 1);
        assert_eq!(relink["not_found"], 1);
        assert_eq!(relink["skipped_folders"]["count"], 1);
        let relink_text = relink.to_string();
        assert!(!relink_text.contains(&takes.to_string_lossy().replace('\\', "\\\\")));
        let ticket = relink["items"][0]["match"]["ticket"].as_str().unwrap();
        assert!(handoff::unseal_relink(ticket, h.dir.path()).is_ok());

        // Discard proxy on A while A is active, then confirm cross-project isolation on B.
        let discarded = desk
            .discard_proxy(h.dir.path(), a_id, &json!({"id": job["id"]}), sub_ok)
            .unwrap();
        assert_eq!(discarded["freed_bytes"], 24);
        assert_eq!(discarded["job"]["result"]["discarded"], true);
        assert_eq!(discarded["job"]["result"]["files"], json!([]));
        assert!(!h.folder(&job).join("files/receipt.json").exists());

        // Cross-project check/discard/relink rejected.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open": next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        let b_id = b["id"].as_str().unwrap();
        assert!(desk.check_proxy(h.dir.path(), b_id, &json!({"id": job["id"]}), sub_ok).is_err());
        assert!(desk.discard_proxy(h.dir.path(), b_id, &json!({"id": job["id"]}), sub_ok).is_err());
        assert!(desk
            .relink_media(
                h.dir.path(),
                b_id,
                &json!({"items": [{"id": "m1", "name": "clip.mp4", "size": 24, "proxy_job_id": job["id"]}], "library": true}),
                sub_ok,
            )
            .is_err());
    }

    #[test]
    fn thumbs_pick_design_consent_render_and_isolation() {
        fn pick_ok(
            _: &Path,
            folder: &Path,
            _: &Tool,
            settings: &Value,
            _: &AtomicBool,
            _: &Mutex<Live>,
        ) -> (Result<Value, Stopped>, Used) {
            assert!(settings["sources"].is_array());
            let work = folder.join("work");
            fs::create_dir_all(work.join("pictures")).unwrap();
            fs::write(work.join("sheet.jpg"), b"\xff\xd8\xff\xe0sheet").unwrap();
            fs::write(work.join("pictures/frame-1.png"), b"\x89PNG\r\n\x1a\nf1").unwrap();
            (
                Ok(json!({
                    "preset": "pick",
                    "sheet": work.join("sheet.jpg"),
                    "frames": [{
                        "file": work.join("pictures/frame-1.png"),
                        "id": "pic1",
                        "time": 1.0,
                        "width": 1280,
                        "height": 720,
                        "score": 0.9,
                        "sharpness": 0.8,
                        "light": 0.7,
                        "eyes": "no face found",
                        "faces": [],
                        "subject": {"x": 0.1, "y": 0.1, "width": 0.5, "height": 0.5},
                        "subject_by": "color and detail",
                        "subject_sure": 0.8,
                        "why": "Sharp"
                    }],
                    "looked_at": 10, "compared_closely": 5, "shots": 2,
                    "left_out": {"eyes_closing": 0, "fading": 0, "blank": 0, "damaged": 0},
                    "faces_checked": true, "notes": [], "people": "Approval required."
                })),
                Used::default(),
            )
        }
        fn design_needs_approval(
            _: &Path,
            _: &Path,
            _: &Tool,
            _: &Value,
            _: &AtomicBool,
            _: &Mutex<Live>,
        ) -> (Result<Value, Stopped>, Used) {
            (
                Ok(json!({
                    "preset": "design",
                    "status": "needs_approval",
                    "questions": [{"picture": "pic1", "faces_found": 0, "question": "Any person?", "answers": ["approved","nobody","not_real"]}],
                    "designs": [],
                    "notes": ["Nothing was made yet."]
                })),
                Used::default(),
            )
        }
        fn design_ok(
            _: &Path,
            folder: &Path,
            _: &Tool,
            settings: &Value,
            _: &AtomicBool,
            _: &Mutex<Live>,
        ) -> (Result<Value, Stopped>, Used) {
            assert!(settings["pictures"][0]["file"].as_str().unwrap().ends_with("frame-1.png"));
            let work = folder.join("work");
            fs::create_dir_all(work.join("pictures")).unwrap();
            fs::create_dir_all(work.join("finished")).unwrap();
            fs::create_dir_all(work.join("designs")).unwrap();
            fs::write(work.join("compare.png"), b"\x89PNG\r\n\x1a\ncmp").unwrap();
            fs::write(work.join("pictures/picture-1.png"), b"\x89PNG\r\n\x1a\np1").unwrap();
            fs::write(work.join("finished/full-youtube.jpg"), b"\xff\xd8\xff\xe0v1").unwrap();
            fs::write(work.join("finished/full-youtube.png"), b"\x89PNG\r\n\x1a\nv1").unwrap();
            fs::write(
                work.join("designs/full-youtube.json"),
                serde_json::to_vec(&json!({
                    "kind": "producer_thumbnail", "version": 1, "name": "full", "format": "youtube",
                    "background": "#000000", "people": [{"picture": "pic1", "answer": "nobody"}],
                    "layers": [{"id": "title", "type": "text", "text": "Cut", "typeface": "solid", "capitals": false, "align": "left", "ink": "#FFFFFF", "outline": 0, "outlineInk": "#000000", "label": null, "visible": true}]
                }))
                .unwrap(),
            )
            .unwrap();
            (
                Ok(json!({
                    "preset": "design", "status": "made",
                    "designs": [{
                        "name": "full-youtube", "layout": "full", "format": "youtube",
                        "width": 1280, "height": 720, "ready": true, "png_fits": true,
                        "jpeg_quality": 92, "jpeg_limit": 2000000, "problems": [], "cautions": [],
                        "promise": "Every picture is a real frame.", "promise_limit": null
                    }],
                    "left_out": [], "notes": [], "faces_checked": true,
                    "promise": "Every picture is a real frame.", "promise_limit": null
                })),
                Used::default(),
            )
        }
        fn render_ok(_: &Path, tmp: &Path, preset: &str, settings: &Value) -> Result<Value, Stopped> {
            assert_eq!(preset, "render");
            assert_eq!(settings["design"]["layers"][0]["text"], "Updated");
            let work = tmp.join("work");
            fs::create_dir_all(work.join("finished")).unwrap();
            fs::create_dir_all(work.join("designs")).unwrap();
            let jpg = work.join("finished/full-youtube.jpg");
            let png = work.join("finished/full-youtube.png");
            let des = work.join("designs/full-youtube.json");
            fs::write(&jpg, b"\xff\xd8\xff\xe0v2longer").unwrap();
            fs::write(&png, b"\x89PNG\r\n\x1a\nv2longer").unwrap();
            fs::write(&des, serde_json::to_vec(&settings["design"]).unwrap()).unwrap();
            Ok(json!({
                "preset": "render", "status": "made",
                "designs": [{
                    "name": "full-youtube", "layout": "full", "format": "youtube",
                    "width": 1280, "height": 720, "ready": true, "png_fits": true,
                    "jpeg_quality": 92, "jpeg_limit": 2000000, "problems": [], "cautions": [],
                    "jpeg": jpg, "png": png, "design": des,
                    "promise": "Every picture is a real frame.", "promise_limit": null
                }]
            }))
        }

        let h = home();
        let desk = Desk::default();
        let a = h.save("A", &Value::Null);
        let a_id = a["id"].as_str().unwrap();

        let p_req = asked(h.dir.path(), &json!({"tool": "pick-thumbs", "media": h.media, "settings": {"count": 4}}), &Origin::default()).unwrap();
        let p_job = desk.add(h.dir.path(), a_id, p_req, pick_ok).unwrap();
        until(|| state(&desk, &p_job) == Status::Done);
        assert!(h.folder(&p_job).join("files/sheet.jpg").is_file());
        assert!(h.folder(&p_job).join("files/frame-1.png").is_file());
        assert!(h.go(&desk, "look", json!({"id": p_job["id"], "index": 1}), &a).is_ok());

        let d_req1 = asked(
            h.dir.path(),
            &json!({"tool": "design-thumbs", "media": h.media, "settings": {"title": "Cut", "pictures": [{"pick_job_id": p_job["id"], "frame_index": 1}]}}),
            &Origin::default(),
        )
        .unwrap();
        let d_job1 = desk.add(h.dir.path(), a_id, d_req1, design_needs_approval).unwrap();
        until(|| state(&desk, &d_job1) == Status::Done);
        assert_eq!(read(&h.folder(&d_job1)).unwrap().result["status"], "needs_approval");

        let d_req2 = asked(
            h.dir.path(),
            &json!({"tool": "design-thumbs", "media": h.media, "settings": {"title": "Cut", "pictures": [{"pick_job_id": p_job["id"], "frame_index": 1}], "people": [{"picture": "pic1", "answer": "nobody"}]}}),
            &Origin::default(),
        )
        .unwrap();
        let d_job2 = desk.add(h.dir.path(), a_id, d_req2, design_ok).unwrap();
        until(|| state(&desk, &d_job2) == Status::Done);
        assert!(h.folder(&d_job2).join("files/private/designs/full-youtube.json").is_file());
        assert!(h.go(&desk, "look", json!({"id": d_job2["id"], "index": 1}), &a).is_ok());
        assert!(h.go(&desk, "look", json!({"id": d_job2["id"], "index": 9}), &a).is_err());
        let rec_text = fs::read_to_string(h.folder(&d_job2).join("record.json")).unwrap();
        assert!(!rec_text.contains("private") && !rec_text.contains(".json"));

        let rendered = desk
            .render_thumb(
                h.dir.path(),
                a_id,
                &json!({"id": d_job2["id"], "design": "full-youtube", "edits": {"text": "Updated"}}),
                render_ok,
            )
            .unwrap();
        assert_eq!(rendered["design"]["revision"], 2);
        assert_eq!(rendered["design"]["editable"]["text_layer"]["text"], "Updated");

        // Cross-project render and pick_job_id rejected.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open": next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        let b_id = b["id"].as_str().unwrap();
        assert!(desk.render_thumb(h.dir.path(), b_id, &json!({"id": d_job2["id"], "design": "full-youtube", "edits": {"text": "No"}}), render_ok).is_err());
        let b_req = asked(
            h.dir.path(),
            &json!({"tool": "design-thumbs", "media": h.media, "settings": {"title": "Cut", "pictures": [{"pick_job_id": p_job["id"], "frame_index": 1}]}}),
            &Origin::default(),
        )
        .unwrap();
        let b_job = desk.add(h.dir.path(), b_id, b_req, design_ok).unwrap();
        until(|| !state(&desk, &b_job).open());
        assert_eq!(state(&desk, &b_job), Status::Failed);
    }

    #[test]
    fn interchange_export_import_convert_and_isolation() {
        let h = home();
        let staged_exe = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/media-interchange.exe");
        let bin_dir = h.dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::copy(&staged_exe, bin_dir.join("media-interchange.exe")).unwrap();
        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open": opened["open"]})).unwrap();
        let a = h.save("A", &opened["open"]);
        let a_id = a["id"].as_str().unwrap();

        let movie = json!({
            "format": "producer.movie/1",
            "title": "Roundtrip Demo",
            "width": 1280,
            "height": 720,
            "rate": "30",
            "assets": [{
                "id": "ast1",
                "kind": "video",
                "name": "clip.mp4",
                "grant": h.media["grant"],
                "size": fs::metadata(h.media["path"].as_str().unwrap()).unwrap().len(),
                "modified": fs::metadata(h.media["path"].as_str().unwrap()).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos().to_string(),
                "duration": 10.0,
                "audio": [{"channels": 2}],
                "offline": false
            }],
            "tracks": [
                {"id": "v1", "name": "Picture", "role": "picture", "hidden": false, "mute": false},
                {"id": "t1", "name": "Titles", "role": "title", "hidden": false, "mute": false}
            ],
            "clips": [
                {"id": "c1", "track": "v1", "asset": "ast1", "kind": "video", "at": 0, "n": 60, "src": 0.0, "speed": 1.0},
                {"id": "c2", "track": "t1", "kind": "title", "at": 10, "n": 30, "text": "Title"}
            ],
            "markers": [{"id": "m1", "name": "Start", "at": 0}]
        });

        let mut otio_token = String::new();
        for fmt in ["otio", "fcp7", "fcpxml", "edl"] {
            let exported = desk
                .interchange_export(
                    h.dir.path(),
                    a_id,
                    &json!({"movie": movie, "format": fmt, "verify": true}),
                    interchange::run_sub,
                )
                .unwrap();
            assert_eq!(exported["format"], fmt);
            assert_eq!(exported["verified_roundtrip"]["ok"], true, "{fmt}: {exported}");
            let dump = exported.to_string();
            assert!(!dump.contains(&h.dir.path().to_string_lossy().to_string()), "{fmt} leaked temp dir");
            if fmt == "otio" {
                let imported = desk
                    .interchange_import(
                        h.dir.path(),
                        a_id,
                        &json!({"stage_token": exported["save_token"]}),
                        interchange::run_sub,
                    )
                    .unwrap();
                assert_eq!(imported["movie"]["format"], "producer.movie/1");
                assert_eq!(imported["movie"]["assets"][0]["offline"], true);
                assert!(imported["movie"]["clips"].as_array().unwrap().len() >= 1);
                otio_token = exported["save_token"].as_str().unwrap().to_owned();
            }
        }

        // AAF refused cleanly.
        assert!(desk
            .interchange_export(h.dir.path(), a_id, &json!({"movie": movie, "format": "aaf"}), interchange::run_sub)
            .unwrap_err()
            .contains("AAF is not supported"));

        // EDL missing rate rejected cleanly through media-interchange.
        let edl = h.dir.path().join("no_rate.edl");
        fs::write(&edl, b"TITLE: Test\n001  AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00\n").unwrap();
        let grant = handoff::seal_timeline(&edl, h.dir.path()).unwrap();
        assert!(desk
            .interchange_import(h.dir.path(), a_id, &json!({"timeline_grant": grant}), interchange::run_sub)
            .unwrap_err()
            .contains("EDL frame rate"));

        // Convert EDL -> FCPXML with explicit rate works and verifies roundtrip.
        let conv = desk
            .interchange_convert(
                h.dir.path(),
                a_id,
                &json!({"timeline_grant": grant, "format": "fcpxml", "rate": 30, "verify": true}),
                interchange::run_sub,
            )
            .unwrap();
        assert_eq!(conv["format"], "fcpxml");
        assert_eq!(conv["verified_roundtrip"]["ok"], true);

        // Cross-project save token rejected.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open": next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        let b_id = b["id"].as_str().unwrap();
        assert!(desk.interchange_import(h.dir.path(), b_id, &json!({"stage_token": otio_token}), interchange::run_sub).is_err());
    }

    #[test]
    fn music_retime_lengths_align_and_isolation() {
        let h = home();
        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open": opened["open"]})).unwrap();
        let a = h.save("A", &opened["open"]);
        let a_id = a["id"].as_str().unwrap();

        let beats_ok: Play = |_, folder, _, _, _, _| {
            let answer = json!({
                "seconds": 24.0,
                "steady_beat": true,
                "guided": false,
                "beats": [0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0],
                "downbeats": [0.0, 2.0, 4.0],
                "tempo": [{"seconds": 0.0, "bpm": 120.0}],
                "sections": [],
            });
            let _ = fs::write(folder.join("work/receipt.json"), answer.to_string());
            (Ok(answer), Used::default())
        };
        let retime_ok: Play = |_, folder, _, settings, _, _| {
            assert!(settings["beats"].is_array());
            fs::write(folder.join("work/music.wav"), b"RIFF0000WAVEfmt ").unwrap();
            let answer = json!({
                "preset": "retime",
                "source_seconds": 24.0,
                "target_seconds": 16.0,
                "seconds": 16.0,
                "length_error_seconds": 0.0,
                "speed_change_percent": 0.0,
                "sections": [],
                "joins": [{"at": 8.0, "source_from": 8.0, "source_to": 16.0, "beat_error_ms": 0.2, "beat_measured_from": "sound"}],
                "largest_beat_error_ms": 0.2,
                "largest_join_jump": 0.05,
                "ordinary_bar_jump": {"usual": 0.05, "largest": 0.1},
                "whole_phrases": true,
                "beats": [0.0, 0.5, 1.0, 1.5, 2.0],
                "downbeats": [0.0, 2.0],
                "downbeats_guessed": false,
                "ending_kept": true,
                "clean": true,
                "peak": 0.8,
                "notes": [],
            });
            (Ok(answer), Used::default())
        };
        let lengths_sub: music::RunSub = |_, _, preset, settings| {
            assert_eq!(preset, "lengths");
            assert!(settings["beats"].is_array());
            Ok(json!({
                "preset": "lengths",
                "seconds": 24.0,
                "bars": 12,
                "bar_seconds": 2.0,
                "lengths": [{"seconds": 16.0, "joins": 1, "roughness": 0.05, "whole_phrases": true}],
                "downbeats_guessed": false,
            }))
        };
        let align_sub: music::RunSub = |_, _, preset, settings| {
            assert_eq!(preset, "align");
            assert!(settings["beats"].is_array());
            Ok(json!({
                "preset": "align",
                "limit_ms": 200.0,
                "snap_to": "beats",
                "changes": [
                    {"index": 0, "id": "c1", "before": 2.1, "after": 2.0, "shift_ms": -100.0, "moved": true, "reason": null, "beat": 2.0, "downbeat": true, "off_beat_ms": 0.0},
                    {"index": 1, "id": "c2", "before": 4.9, "after": 4.9, "shift_ms": 0.0, "moved": false, "reason": "already inside dialogue", "beat": null, "downbeat": false, "off_beat_ms": null},
                ],
                "moved": 1,
                "on_beat": 1,
                "left_alone": 1,
                "downbeats_guessed": false,
                "protected_ranges": 1,
            }))
        };

        let b_req = asked(h.dir.path(), &json!({"tool": "beat-detect", "media": h.media}), &Origin::default()).unwrap();
        let b_job = desk.add(h.dir.path(), a_id, b_req, beats_ok).unwrap();
        until(|| state(&desk, &b_job) == Status::Done);

        let r_req = asked(
            h.dir.path(),
            &json!({"tool": "retime-music", "media": h.media, "settings": {"seconds": 16.0, "beats_job_id": b_job["id"]}}),
            &Origin::default(),
        )
        .unwrap();
        let r_job = desk.add(h.dir.path(), a_id, r_req, retime_ok).unwrap();
        until(|| state(&desk, &r_job) == Status::Done);
        assert!(h.folder(&r_job).join("files/retimed.wav").is_file());
        assert!(h.go(&desk, "look", json!({"id": r_job["id"], "index": 0}), &a).is_ok());
        let rec_text = fs::read_to_string(h.folder(&r_job).join("record.json")).unwrap();
        assert!(!rec_text.contains(&h.dir.path().to_string_lossy().to_string()));

        let lens = desk
            .music_lengths(
                h.dir.path(),
                a_id,
                &json!({"media": h.media, "beats_job_id": b_job["id"]}),
                lengths_sub,
            )
            .unwrap();
        assert_eq!(lens["lengths"][0]["seconds"], 16.0);

        let aligned = desk
            .music_align(
                h.dir.path(),
                a_id,
                &json!({
                    "beats_job_id": b_job["id"],
                    "cuts": [{"id": "c1", "time": 2.1}, {"id": "c2", "time": 4.9}],
                    "fps": "30",
                    "protected": [{"start": 4.5, "end": 5.5}],
                }),
                align_sub,
            )
            .unwrap();
        assert_eq!(aligned["moved"], 1);
        assert_eq!(aligned["changes"][1]["reason"], "already inside dialogue");

        // Cross-project beats_job_id rejected.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase.production_request("activate", json!({"open": next["open"]})).unwrap();
        let b = h.save("B", &next["open"]);
        let b_id = b["id"].as_str().unwrap();
        assert!(desk.music_lengths(h.dir.path(), b_id, &json!({"media": h.media, "beats_job_id": b_job["id"]}), lengths_sub).is_err());
        assert!(desk.music_align(h.dir.path(), b_id, &json!({"beats_job_id": b_job["id"], "cuts": [{"id": "c1", "time": 2.1}]}), align_sub).is_err());
    }

    fn write_test_wav(path: &Path, freq_hz: f64, seconds: f64) {
        let sr = 48_000u32;
        let frames = (sr as f64 * seconds) as usize;
        let data_len = (frames * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_len as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_len).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&1u16.to_le_bytes()); // mono
        buf.extend_from_slice(&sr.to_le_bytes());
        buf.extend_from_slice(&(sr * 2).to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let t = i as f64 / sr as f64;
            let s = (0.4 * (2.0 * std::f64::consts::PI * freq_hz * t).sin() * 32767.0) as i16;
            buf.extend_from_slice(&s.to_le_bytes());
        }
        fs::write(path, buf).unwrap();
    }

    #[test]
    fn library_scan_query_edit_check_duplicates_and_isolation() {
        let h = home();
        let staged_exe =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/media-library.exe");
        let bin_dir = h.dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::copy(&staged_exe, bin_dir.join("media-library.exe")).unwrap();
        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": opened["open"]}))
            .unwrap();
        let a = h.save("A", &opened["open"]);
        let a_id = a["id"].as_str().unwrap();

        let ext = tempfile::tempdir().unwrap();
        let alpha = ext.path().join("Alpha.wav");
        let alpha_copy = ext.path().join("AlphaCopy.wav");
        let beta = ext.path().join("Beta.wav");
        write_test_wav(&alpha, 440.0, 1.0);
        fs::copy(&alpha, &alpha_copy).unwrap();
        write_test_wav(&beta, 660.0, 1.0);

        let folder_grant = handoff::seal_folder(ext.path(), h.dir.path()).unwrap();
        let ext_text = ext.path().to_string_lossy().to_string();
        let root_text = h.dir.path().to_string_lossy().to_string();

        // Empty query before first scan.
        let empty = h
            .go(&desk, "library-query", json!({"overview": true}), &a)
            .unwrap();
        assert_eq!(empty["exists"], false);
        assert_eq!(empty["clips"].as_array().unwrap().len(), 0);

        // Scan external media folder.
        let scan = h
            .go(
                &desk,
                "library-scan",
                json!({"folders": [folder_grant]}),
                &a,
            )
            .unwrap();
        assert_eq!(scan["added"], 3);
        assert_eq!(scan["clips"], 3);
        let scan_str = scan.to_string();
        assert!(!scan_str.contains(&ext_text) && !scan_str.contains(&root_text) && !scan_str.contains("library.lclib"));

        // Query + overview + zero leaked paths.
        let q = h
            .go(
                &desk,
                "library-query",
                json!({"overview": true, "sort": "name"}),
                &a,
            )
            .unwrap();
        assert_eq!(q["exists"], true);
        assert_eq!(q["total"], 3);
        let q_str = q.to_string();
        assert!(!q_str.contains(&ext_text) && !q_str.contains(&root_text) && !q_str.contains("library.lclib"));
        let clips = q["clips"].as_array().unwrap();
        let alpha_id = clips.iter().find(|c| c["name"] == "Alpha.wav").unwrap()["id"]
            .as_i64()
            .unwrap();
        let copy_id = clips
            .iter()
            .find(|c| c["name"] == "AlphaCopy.wav")
            .unwrap()["id"]
            .as_i64()
            .unwrap();

        // Edit: tag, bin, rating, saved search.
        let ed = h
            .go(
                &desk,
                "library-edit",
                json!({
                    "changes": [
                        {"do": "tag", "clips": [alpha_id], "tags": ["hero"]},
                        {"do": "add_to_bin", "clips": [alpha_id], "bin": "Selects/Day 1"},
                        {"do": "describe", "clips": [alpha_id], "rating": 5, "note": "Clean take"},
                        {"do": "save_search", "name": "Hero Takes", "query": {"tags": ["hero"]}},
                    ]
                }),
                &a,
            )
            .unwrap();
        assert!(ed["revision"].as_i64().unwrap() > 0);
        assert!(!ed.to_string().contains(&root_text));

        // Saved search resolves.
        let hero = h
            .go(
                &desk,
                "library-query",
                json!({"search": "Hero Takes", "overview": true}),
                &a,
            )
            .unwrap();
        assert_eq!(hero["total"], 1);
        assert_eq!(hero["clips"][0]["name"], "Alpha.wav");
        assert_eq!(hero["clips"][0]["rating"], 5);

        // Relink raw path rejected.
        assert!(h
            .go(
                &desk,
                "library-edit",
                json!({"changes": [{"do": "relink", "clip": alpha_id, "path": alpha.to_string_lossy()}]}),
                &a,
            )
            .is_err());

        // Check + backup creates token without leaking paths.
        let chk = h
            .go(&desk, "library-check", json!({"backup": true}), &a)
            .unwrap();
        assert_eq!(chk["clips"], 3);
        assert_eq!(chk["missing"], 0);
        let backup_token = chk["backup"]["token"].as_str().unwrap().to_owned();
        assert!(!chk.to_string().contains(&ext_text) && !chk.to_string().contains(&root_text));

        // Duplicates detects Alpha.wav & AlphaCopy.wav as exact copy.
        let dupes = h
            .go(&desk, "library-duplicates", json!({"quick": true}), &a)
            .unwrap();
        let d_str = dupes.to_string();
        assert!(!d_str.contains(&ext_text) && !d_str.contains(&root_text) && !d_str.contains("library.lclib"));
        assert_eq!(dupes["groups"].as_array().unwrap().len(), 1);
        assert_eq!(dupes["groups"][0]["kind"], "exact");

        // Mark not_duplicates -> disappears on rerun.
        h.go(
            &desk,
            "library-edit",
            json!({"changes": [{"do": "not_duplicates", "clips": [alpha_id, copy_id]}]}),
            &a,
        )
        .unwrap();
        let dupes2 = h
            .go(&desk, "library-duplicates", json!({"quick": true}), &a)
            .unwrap();
        assert_eq!(dupes2["groups"].as_array().unwrap().len(), 0);

        // Prepare import seals relink ticket without leaking raw path.
        let prep = h
            .go(
                &desk,
                "library-prepare-import",
                json!({"clip_ids": [alpha_id]}),
                &a,
            )
            .unwrap();
        assert_eq!(prep["tickets"].as_array().unwrap().len(), 1);
        assert!(!prep.to_string().contains(&ext_text));

        // Cross-project isolation: project B sees empty library, cannot use A's backup token or clip IDs.
        let next = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": next["open"]}))
            .unwrap();
        let b = h.save("B", &next["open"]);
        let b_id = b["id"].as_str().unwrap();
        assert_ne!(a_id, b_id);
        let b_q = h
            .go(&desk, "library-query", json!({"overview": true}), &b)
            .unwrap();
        assert_eq!(b_q["exists"], false);
        assert!(h
            .go(&desk, "library-backup-save", json!({"token": backup_token}), &b)
            .is_err());
        assert!(h
            .go(
                &desk,
                "library-prepare-import",
                json!({"clip_ids": [alpha_id]}),
                &b,
            )
            .is_err());
    }

    #[test]
    fn check_frame_story_and_path_isolation() {
        let h = home();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bin_dir = h.dir.path().join("bin");
        let scripts_dir = h.dir.path().join("scripts");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&scripts_dir).unwrap();
        fs::copy(
            repo.join("target/debug/media-check.exe"),
            bin_dir.join("media-check.exe"),
        )
        .unwrap();
        fs::copy(
            repo.join("scripts/studio_movie.py"),
            scripts_dir.join("studio_movie.py"),
        )
        .unwrap();
        fs::copy(
            repo.join("scripts/studio_movie_exchange.py"),
            scripts_dir.join("studio_movie_exchange.py"),
        )
        .unwrap();

        let media_dir = tempfile::tempdir().unwrap();
        let shot_a = media_dir.path().join("ShotA.mp4");
        let shot_b = media_dir.path().join("ShotB.mp4");
        let ffmpeg = crate::programs::find("ffmpeg");
        for (dest, expr) in [
            (&shot_a, "testsrc2=s=320x180:r=30:d=2"),
            (&shot_b, "smptebars=s=320x180:r=30:d=2"),
        ] {
            let status = std::process::Command::new(&ffmpeg)
                .args([
                    "-hide_banner", "-nostdin", "-v", "error", "-y",
                    "-f", "lavfi", "-i", expr,
                    "-c:v", "libx264", "-crf", "23", "-preset", "veryfast", "-pix_fmt", "yuv420p",
                    "-threads", "2",
                ])
                .arg(dest)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let stamp_asset = |id: &str, name: &str, path: &Path| {
            let real = path.canonicalize().unwrap();
            let plain = real.to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
            let meta = fs::metadata(&real).unwrap();
            let modified = meta
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string();
            let grant = crate::phase6::protect(&format!("producer.movie.media/1\n{plain}")).unwrap();
            json!({
                "id": id, "name": name, "kind": "video", "path": plain, "grant": grant,
                "size": meta.len(), "modified": modified, "duration": 2.0,
                "width": 320, "height": 180, "fps": "30", "video": "h264", "audio": []
            })
        };

        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": opened["open"]}))
            .unwrap();
        let proj = h.save("Check", &opened["open"]);
        let media_root = media_dir.path().to_string_lossy().to_string();
        let root_str = h.dir.path().to_string_lossy().to_string();

        let movie = json!({
            "format": "producer.movie/1",
            "title": "Check Cut",
            "width": 320, "height": 180, "rate": "30", "background": "#000000",
            "assets": [
                stamp_asset("a1", "ShotA.mp4", &shot_a),
                stamp_asset("a2", "ShotB.mp4", &shot_b),
            ],
            "tracks": [
                {"id": "v1", "name": "Picture", "role": "picture", "hidden": false, "mute": false, "solo": false, "locked": false},
                {"id": "t1", "name": "Titles", "role": "title", "hidden": false, "mute": false, "solo": false, "locked": false},
            ],
            "clips": [
                {"id": "c1", "track": "v1", "kind": "video", "asset": "a1", "name": "ShotA", "at": 0, "n": 60, "src": 0.0, "speed": 1.0, "gain": 1.0},
                {"id": "c2", "track": "v1", "kind": "video", "asset": "a2", "name": "ShotB", "at": 60, "n": 60, "src": 0.0, "speed": 1.0, "gain": 1.0},
                {"id": "c3", "track": "v1", "kind": "video", "asset": "a1", "name": "ShotA", "at": 120, "n": 60, "src": 0.0, "speed": 1.0, "gain": 1.0},
                {"id": "ti1", "track": "t1", "kind": "title", "name": "Title", "text": "Pariss, 1943", "at": 0, "n": 60, "x": 0.0, "y": 0.0, "w": 320.0, "h": 180.0, "opacity": 1.0},
            ],
            "markers": []
        });

        // Script with forbidden `files` key is rejected before spawning media-check.
        assert!(h
            .go(
                &desk,
                "check-story",
                json!({"movie": movie, "script": {"shots": [{"id": "1", "files": [shot_a.to_string_lossy()]}]}}),
                &proj,
            )
            .is_err());

        // Frame check renders inline PNG proof and leaks zero raw paths.
        let fr = h
            .go(
                &desk,
                "check-frame",
                json!({"movie": movie, "playhead": 15, "profile": "web", "read_seconds": 30.0}),
                &proj,
            )
            .unwrap();
        assert_eq!(fr["ready_to_export"], true, "{fr}");
        assert!(fr["frame"]["picture_data"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        let fr_str = fr.to_string();
        assert!(
            !fr_str.contains(&media_root)
                && !fr_str.contains(&root_str)
                && !fr_str.contains("studio_movie.py"),
            "frame-check leaked raw path"
        );

        // Story check flags repeated shot & misspelled title with inline evidence PNGs and zero leaked paths.
        let st = h
            .go(
                &desk,
                "check-story",
                json!({
                    "movie": movie,
                    "script": {"titles": ["Paris, 1943"], "names_to_spell": ["Paris"]},
                    "checks": ["repeated_shots", "titles"],
                }),
                &proj,
            )
            .unwrap();
        let st_str = st.to_string();
        assert!(
            !st_str.contains(&media_root)
                && !st_str.contains(&root_str)
                && !st_str.contains("studio_movie.py"),
            "story-check leaked raw path"
        );
        let flags = st["flags"].as_array().unwrap();
        assert!(!flags.is_empty(), "expected flags: {st}");
        assert!(flags.iter().any(|f| f["check"] == "repeated_shots"), "{st}");
        assert!(flags.iter().any(|f| f["check"] == "titles"), "{st}");
        assert!(flags
            .iter()
            .flat_map(|f| f["evidence"].as_array().into_iter().flatten())
            .any(|ev| ev["picture_data"]
                .as_str()
                .is_some_and(|s| s.starts_with("data:image/png;base64,"))));
    }

    #[test]
    fn assemble_all_presets_and_path_isolation() {
        let h = home();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bin_dir = h.dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::copy(
            repo.join("target/debug/media-assemble.exe"),
            bin_dir.join("media-assemble.exe"),
        )
        .unwrap();

        let media_dir = tempfile::tempdir().unwrap();
        let take_a = media_dir.path().join("TakeA.mp4");
        let take_b = media_dir.path().join("TakeB.mp4");
        let ffmpeg = crate::programs::find("ffmpeg");
        for (dest, expr, freq) in [
            (&take_a, "testsrc2=s=320x180:r=30:d=12", "440"),
            (&take_b, "smptebars=s=320x180:r=30:d=12", "550"),
        ] {
            let status = std::process::Command::new(&ffmpeg)
                .args([
                    "-hide_banner", "-nostdin", "-v", "error", "-y",
                    "-f", "lavfi", "-i", expr,
                    "-f", "lavfi", "-i", &format!("sine=frequency={freq}:duration=12"),
                    "-c:v", "libx264", "-crf", "24", "-preset", "veryfast", "-pix_fmt", "yuv420p",
                    "-c:a", "aac", "-shortest", "-threads", "2",
                ])
                .arg(dest)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let stamp_media = |id: &str, name: &str, path: &Path| {
            let real = path.canonicalize().unwrap();
            let plain = real.to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
            let meta = fs::metadata(&real).unwrap();
            let modified = meta
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string();
            let grant = crate::phase6::protect(&format!("producer.movie.media/1\n{plain}")).unwrap();
            json!({
                "id": id, "name": name, "grant": grant,
                "size": meta.len(), "modified": modified,
            })
        };
        let media_a = stamp_media("a1", "TakeA.mp4", &take_a);
        let media_b = stamp_media("a2", "TakeB.mp4", &take_b);
        let words = json!([
            {"text": "One", "start": 0.2, "end": 0.5, "speaker": "Alice"},
            {"text": "time", "start": 0.5, "end": 0.8, "speaker": "Alice"},
            {"text": "we", "start": 0.8, "end": 1.0, "speaker": "Alice"},
            {"text": "built", "start": 1.0, "end": 1.4, "speaker": "Alice"},
            {"text": "a", "start": 1.4, "end": 1.5, "speaker": "Alice"},
            {"text": "camera", "start": 1.5, "end": 2.0, "speaker": "Alice"},
            {"text": "rig", "start": 2.0, "end": 2.4, "speaker": "Alice"},
            {"text": "in", "start": 2.4, "end": 2.6, "speaker": "Alice"},
            {"text": "the", "start": 2.6, "end": 2.8, "speaker": "Alice"},
            {"text": "garage.", "start": 2.8, "end": 3.4, "speaker": "Alice"},
            {"text": "It", "start": 4.2, "end": 4.4, "speaker": "Alice"},
            {"text": "turned", "start": 4.4, "end": 4.8, "speaker": "Alice"},
            {"text": "out", "start": 4.8, "end": 5.1, "speaker": "Alice"},
            {"text": "amazing", "start": 5.1, "end": 5.6, "speaker": "Alice"},
            {"text": "and", "start": 5.6, "end": 5.9, "speaker": "Alice"},
            {"text": "it", "start": 5.9, "end": 6.1, "speaker": "Alice"},
            {"text": "worked", "start": 6.1, "end": 6.6, "speaker": "Alice"},
            {"text": "on", "start": 6.6, "end": 6.8, "speaker": "Alice"},
            {"text": "the", "start": 6.8, "end": 7.0, "speaker": "Alice"},
            {"text": "first", "start": 7.0, "end": 7.4, "speaker": "Alice"},
            {"text": "try!", "start": 7.4, "end": 7.9, "speaker": "Alice"},
            {"text": "Welcome", "start": 8.4, "end": 8.9, "speaker": "Bob"},
            {"text": "back", "start": 8.9, "end": 9.3, "speaker": "Bob"},
            {"text": "everyone.", "start": 9.3, "end": 9.9, "speaker": "Bob"}
        ]);

        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": opened["open"]}))
            .unwrap();
        let proj = h.save("Assemble", &opened["open"]);
        let media_root = media_dir.path().to_string_lossy().to_string();
        let root_str = h.dir.path().to_string_lossy().to_string();
        let check_clean = |label: &str, v: &Value| {
            let s = v.to_string();
            assert!(!s.contains(&media_root) && !s.contains(&root_str) && !s.contains(r":\"), "{label} leaked path: {s}");
        };

        // Reject raw path inputs.
        assert!(h
            .go(
                &desk,
                "assemble-run",
                json!({"preset": "script-assembly", "takes": [{"media": {"id": "a1", "file": take_a.to_string_lossy()}}], "beats": [{"text": "hello"}]}),
                &proj,
            )
            .is_err());

        // 1. script-assembly
        let sc = h
            .go(
                &desk,
                "assemble-run",
                json!({
                    "preset": "script-assembly",
                    "takes": [{"media": media_a, "id": "Take A", "words": words}],
                    "beats": [{"text": "One time we built a camera rig in the garage."}],
                }),
                &proj,
            )
            .unwrap();
        check_clean("script-assembly", &sc);
        assert_eq!(sc["timeline"]["clips"][0]["asset_id"], "a1");
        assert!(sc["timeline"]["clips"][0].get("source").is_none());

        // 2. selects
        let sel = h
            .go(
                &desk,
                "assemble-run",
                json!({
                    "preset": "selects",
                    "takes": [{"media": media_a, "id": "Take A", "words": words}],
                    "options": {"brief": "camera garage", "seconds": 30},
                }),
                &proj,
            )
            .unwrap();
        check_clean("selects", &sel);
        assert_eq!(sel["timeline"]["clips"][0]["asset_id"], "a1");

        // 3. multicam
        let mc = h
            .go(
                &desk,
                "assemble-run",
                json!({
                    "preset": "multicam",
                    "cameras": [
                        {"media": media_a, "id": "Cam 1", "speakers": ["Alice"]},
                        {"media": media_b, "id": "Cam 2", "speakers": ["Bob"]},
                    ],
                    "audio_media": media_a,
                    "turns": [
                        {"speaker": "Alice", "start": 0.0, "end": 5.5},
                        {"speaker": "Bob", "start": 5.5, "end": 10.5},
                    ],
                    "options": {"pace": "normal", "min_hold": 1.5, "reactions": false},
                }),
                &proj,
            )
            .unwrap();
        check_clean("multicam", &mc);
        assert!(mc["timeline"]["clips"].as_array().unwrap().len() >= 2);
        assert!(mc["timeline"]["clips"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("source").is_none() && c.get("asset_id").is_some()));

        // 4. highlights
        let hl = h
            .go(
                &desk,
                "assemble-run",
                json!({
                    "preset": "highlights",
                    "takes": [{"media": media_a, "id": "Take A", "words": words}],
                    "options": {"min_seconds": 3, "max_seconds": 12, "minimum_score": 0.0, "count": 3},
                }),
                &proj,
            )
            .unwrap();
        check_clean("highlights", &hl);
        assert_eq!(hl["preset"], "highlights");

        // 5. social
        let soc = h
            .go(
                &desk,
                "assemble-run",
                json!({
                    "preset": "social",
                    "recording": {"media": media_a, "id": "Take A", "words": words},
                    "options": {"targets": [8], "shapes": ["horizontal", "vertical"], "minimum_score": 0.0, "least_fill": 0.2},
                }),
                &proj,
            )
            .unwrap();
        check_clean("social", &soc);
        assert_eq!(soc["preset"], "social");
    }

    #[test]
    fn notes_review_apply_undo_and_path_isolation() {
        let h = home();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bin_dir = h.dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::copy(
            repo.join("target/debug/media-notes.exe"),
            bin_dir.join("media-notes.exe"),
        )
        .unwrap();

        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": opened["open"]}))
            .unwrap();
        let proj = h.save("Notes", &opened["open"]);

        let movie = json!({
            "format": "producer.movie/1",
            "title": "Notes Cut",
            "width": 640, "height": 360, "rate": "30", "background": "#000000",
            "assets": [
                {"id": "a1", "name": "ShotA.mp4", "kind": "video", "path": r"C:\Secret\ShotA.mp4", "grant": "secret-1", "duration": 6.0, "width": 640, "height": 360, "audio": [{"index": 0}]},
                {"id": "a2", "name": "ShotB.mp4", "kind": "video", "path": r"C:\Secret\ShotB.mp4", "grant": "secret-2", "duration": 6.0, "width": 640, "height": 360, "audio": [{"index": 0}]},
            ],
            "tracks": [
                {"id": "v1", "name": "Picture", "role": "picture", "hidden": false, "mute": false, "solo": false, "locked": false, "gain": 0, "pan": 0},
                {"id": "t1", "name": "Titles", "role": "title", "hidden": false, "mute": false, "solo": false, "locked": false, "gain": 0, "pan": 0},
            ],
            "clips": [
                {"id": "c1", "track": "v1", "kind": "video", "asset": "a1", "name": "ShotA", "at": 0, "n": 90, "src": 0, "speed": 1, "x": 0, "y": 0, "w": 640, "h": 360, "fit": "contain", "audioTrack": 0},
                {"id": "c2", "track": "v1", "kind": "video", "asset": "a2", "name": "ShotB", "at": 90, "n": 90, "src": 0, "speed": 1, "x": 0, "y": 0, "w": 640, "h": 360, "fit": "contain", "audioTrack": 0},
                {"id": "ti1", "track": "t1", "kind": "title", "name": "Title", "text": "How bread works", "at": 0, "n": 60, "x": 38, "y": 133, "w": 563, "h": 94, "color": "#FFFFFF", "size": 31, "font": "Bold", "align": "center", "background": "#000000", "backgroundOpacity": 0},
            ],
            "markers": []
        });

        let notes_text = "0:01-0:02 cut this\n0:00 title should read \"How bread really works\"\nShot 1 needs to be brighter\n0:04-0:05 cut this\nActually ignore the last note";
        let rev = h
            .go(
                &desk,
                "notes-review",
                json!({"movie": movie, "notes": notes_text}),
                &proj,
            )
            .unwrap();
        let rev_str = rev.to_string();
        assert!(!rev_str.contains(r"C:\Secret") && !rev_str.contains("secret-1"));
        assert_eq!(rev["applied"], false);
        assert!(rev["method"].as_str().unwrap().contains("not a language model"));
        let sid = rev["session_id"].as_str().unwrap().to_owned();
        let props = rev["proposals"].as_array().unwrap();
        assert_eq!(props[0]["status"], "ready");
        assert_eq!(props[1]["status"], "ready");
        assert_eq!(props[2]["status"], "question");
        assert_eq!(props[3]["status"], "withdrawn");
        assert_eq!(props[4]["status"], "withdrawn");

        // Answering the open question resolves it to ready.
        let rev_ans = h
            .go(
                &desk,
                "notes-review",
                json!({"movie": movie, "notes": notes_text, "answers": {"3": "yes"}}),
                &proj,
            )
            .unwrap();
        assert_eq!(rev_ans["proposals"][2]["status"], "ready");

        // approve: "all" is rejected.
        assert!(h
            .go(&desk, "notes-apply", json!({"session_id": sid, "approve": "all"}), &proj)
            .is_err());

        // Apply note 1 alone.
        let a1 = h
            .go(&desk, "notes-apply", json!({"session_id": sid, "approve": ["1"]}), &proj)
            .unwrap();
        let a1_str = a1.to_string();
        assert!(!a1_str.contains(r"C:\Secret") && !a1_str.contains("movie.json") && !a1_str.contains("change.json"));
        assert_eq!(a1["applied"], json!(["1"]));
        assert_eq!(a1["length_after"], 150);
        assert!(a1["report_text"].as_str().unwrap().contains("Note 1"));

        // Simulate JS JSON round-trip (0.0 -> 0) before applying note 2.
        let mut js_roundtrip = a1["edited_movie"].clone();
        if let Some(clips) = js_roundtrip["clips"].as_array_mut() {
            for c in clips {
                if c.get("src").and_then(Value::as_f64) == Some(0.0) {
                    c["src"] = json!(0);
                }
            }
        }
        let a2 = h
            .go(
                &desk,
                "notes-apply",
                json!({"session_id": sid, "approve": ["2"], "current_movie": js_roundtrip}),
                &proj,
            )
            .unwrap();
        assert_eq!(a2["applied"], json!(["1", "2"]));
        let new_title = a2["edited_movie"]["clips"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "ti1")
            .unwrap()["text"]
            .as_str()
            .unwrap();
        assert_eq!(new_title, "How bread really works");

        // Manual drift is rejected cleanly.
        let mut drifted = a2["edited_movie"].clone();
        drifted["clips"][0]["gain"] = json!(-3);
        let drift_err = h
            .go(
                &desk,
                "notes-apply",
                json!({"session_id": sid, "approve": ["2"], "current_movie": drifted}),
                &proj,
            )
            .unwrap_err();
        assert!(drift_err.contains("edited after these notes were applied"), "{drift_err}");

        // Undo note 1 while keeping note 2.
        let u1 = h
            .go(
                &desk,
                "notes-apply",
                json!({"session_id": sid, "undo": ["1"], "current_movie": a2["edited_movie"]}),
                &proj,
            )
            .unwrap();
        assert_eq!(u1["applied"], json!(["2"]));
        assert_eq!(u1["length_after"], 180);

        // Cross-project session_id is rejected.
        let other_opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": other_opened["open"]}))
            .unwrap();
        let other_proj = h.save("OtherNotes", &other_opened["open"]);
        assert!(h
            .go(&desk, "notes-apply", json!({"session_id": sid, "approve": ["1"]}), &other_proj)
            .is_err());
    }

    #[test]
    fn master_inspect_build_verify_review_and_isolation() {
        let h = home();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bin_dir = h.dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::copy(
            repo.join("target/debug/media-master.exe"),
            bin_dir.join("media-master.exe"),
        )
        .unwrap();

        let media_dir = tempfile::tempdir().unwrap();
        let clip_path = media_dir.path().join("Sample.mp4");
        let ffmpeg = crate::programs::find("ffmpeg");
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-hide_banner", "-nostdin", "-v", "error", "-y",
                "-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=2",
                "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
                "-c:v", "libx264", "-crf", "22", "-preset", "veryfast", "-pix_fmt", "yuv420p",
                "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709",
                "-c:a", "aac", "-shortest", "-threads", "2",
            ])
            .arg(&clip_path)
            .status()
            .unwrap();
        assert!(status.success());

        let media_json = {
            let real = clip_path.canonicalize().unwrap();
            let plain = real.to_str().unwrap().trim_start_matches(r"\\?\").to_owned();
            let grant = crate::phase6::protect(&format!("producer.movie.media/1\n{plain}")).unwrap();
            let meta = fs::metadata(&real).unwrap();
            let modified = meta
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string();
            json!({"id": "asset-master-1", "path": plain, "grant": grant, "size": meta.len(), "modified": modified})
        };
        let media_root = media_dir.path().to_string_lossy().to_string();
        let desk = Desk::default();
        let opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": opened["open"]}))
            .unwrap();
        let proj = h.save("Master", &opened["open"]);

        let wait_done = |id: &str| {
            let mut last = Value::Null;
            for _ in 0..800 {
                let list = h.go(&desk, "watch", json!({}), &proj).unwrap();
                if let Some(j) = list["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id) {
                    last = j.clone();
                    if matches!(j["status"].as_str(), Some("done" | "failed" | "cancelled")) {
                        return last;
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("job {id} did not finish: {last}");
        };

        // 1. master-inspect
        let insp_start = h
            .go(
                &desk,
                "start",
                json!({"tool": master::INSPECT, "media": media_json, "settings": {}}),
                &proj,
            )
            .unwrap();
        let insp = wait_done(insp_start["id"].as_str().unwrap());
        assert_eq!(insp["status"], "done", "{insp}");
        assert_eq!(insp["result"]["color"], "bt709");
        assert_eq!(insp["result"]["histogram"]["percent"].as_array().unwrap().len(), 64);
        assert!(!insp["result"].to_string().contains(&media_root));

        // 2. master-build (prores-422)
        let build_start = h
            .go(
                &desk,
                "start",
                json!({"tool": master::BUILD, "media": media_json, "settings": {"format": "prores-422", "color": "keep", "name": "scene1"}}),
                &proj,
            )
            .unwrap();
        let build = wait_done(build_start["id"].as_str().unwrap());
        assert_eq!(build["status"], "done", "{build}");
        assert_eq!(build["result"]["files"][0]["name"], "scene1.mov");
        assert!(!build["result"].to_string().contains(&media_root));
        let build_id = build["id"].as_str().unwrap();
        let build_dir = h.folder(&build).join("files");
        assert!(build_dir.join("scene1.mov").is_file());
        assert!(build_dir.join(master::MANIFEST_FILE).is_file());
        assert!(build_dir.join(master::FRAMES_CSV_FILE).is_file());

        // Verify manifest
        let ver = h
            .go(&desk, "master-verify", json!({"job_id": build_id}), &proj)
            .unwrap();
        assert_eq!(ver["ok"], true, "{ver}");
        assert_eq!(ver["files"], 2);
        assert_eq!(ver["missing"], json!([]));
        assert_eq!(ver["changed"], json!([]));
        assert_eq!(ver["extra"], json!([]));

        // 3. master-review
        let rev_start = h
            .go(
                &desk,
                "start",
                json!({"tool": master::REVIEW, "media": media_json, "settings": {"watermark": "TEST WATERMARK", "timecode": true, "height": 180}}),
                &proj,
            )
            .unwrap();
        let rev = wait_done(rev_start["id"].as_str().unwrap());
        assert_eq!(rev["status"], "done", "{rev}");
        assert_eq!(rev["result"]["watermark"], "TEST WATERMARK");
        assert_eq!(rev["result"]["timecode_shown"], true);
        assert_eq!(rev["result"]["files"][0]["name"], master::REVIEW_FILE);
        assert!(!rev["result"].to_string().contains(&media_root));
        assert!(h.folder(&rev).join("files").join(master::REVIEW_FILE).is_file());

        // Cross-project master-verify rejected.
        let other_opened = h.phase.production_request("new", json!({})).unwrap();
        h.phase
            .production_request("activate", json!({"open": other_opened["open"]}))
            .unwrap();
        let other_proj = h.save("OtherMaster", &other_opened["open"]);
        assert!(h
            .go(&desk, "master-verify", json!({"job_id": build_id}), &other_proj)
            .is_err());
    }

    #[test]
    fn legacy_phase2a_auto_color_and_beats_records_list_reuse_recover_and_retry() {
        let h = home();
        let desk = Desk::default();
        let proj = h.save("LegacyPhase2A", &Value::Null);
        let proj_id = proj["id"].as_str().unwrap();
        let jobs_dir = storage(h.dir.path()).unwrap();
        let source = handoff::linked(&h.media).unwrap().asset().unwrap();

        let write_legacy = |tool: &str,
                            status: &str,
                            created: &str,
                            asked: Value,
                            result: Value,
                            error: Option<&str>|
         -> (String, PathBuf) {
            let id = Uuid::new_v4().to_string();
            let folder = jobs_dir.join(&id);
            fs::create_dir_all(folder.join("work")).unwrap();
            fs::create_dir_all(folder.join("files")).unwrap();
            // Exact 4402b94 Record shape: omits `reference` and `sources`.
            let record = json!({
                "format": FORMAT,
                "id": id,
                "tool": tool,
                "project": proj_id,
                "subject": "asset-1",
                "about": {
                    "title": "clip.mp4",
                    "video": true,
                    "audio": true,
                    "seconds": 0.0,
                    "width": 0,
                    "height": 0,
                    "fps": 0.0,
                    "silent": false
                },
                "asked": asked,
                "source": source,
                "status": status,
                "created": created,
                "seconds": 1.25,
                "result": result,
                "error": error,
                "detail": null,
                "unreadable": false,
                "peak_memory": 0,
                "processes": 0
            });
            fs::write(folder.join(RECORD), serde_json::to_vec(&record).unwrap()).unwrap();
            (id, folder)
        };

        // 1. Done legacy auto_color record preserves result fields cleanly.
        let (ac_done_id, _) = write_legacy(
            "auto_color",
            "done",
            "2026-12-27T10:00:01.000Z",
            json!({"white_balance": "auto", "exposure": true, "strength": 1.0}),
            json!({
                "grade": {"exposure": 0.4, "contrast": 0.1, "temperature": -0.05, "tint": 0.0, "saturation": 0.08, "look": "neutral"},
                "if_not_intended": {"exposure": 0.3, "contrast": 0.0, "temperature": 0.12, "tint": 0.0, "saturation": 0.0, "look": "cool"},
                "slider_difference": 1.2,
                "measured": {"frames": 24, "exposure_stops": 0.4, "blown_percent": 0.5, "black_percent": 0.0, "by": "picture", "light": "even"},
                "warnings": [{"code": "note", "message": "Kept even light."}]
            }),
            None,
        );

        // 2. Failed legacy auto_color with explicit null optional fields retries cleanly.
        let (ac_failed_id, _) = write_legacy(
            "auto_color",
            "failed",
            "2026-12-27T10:00:02.000Z",
            json!({"white_balance": null, "exposure": null, "strength": null}),
            Value::Null,
            Some("Temporary error."),
        );

        // 3. Done legacy beats record on track 0 normalizes asked/result and is reusable by music::prepare_retime.
        let (beats_done_id, _) = write_legacy(
            "beats",
            "done",
            "2026-12-27T10:00:03.000Z",
            json!({}),
            json!({
                "duration": 30.0,
                "steady_beat": true,
                "bpm": 120.0,
                "confidence": 0.91,
                "reason": null,
                "beats": [0.5, 1.0, 1.5],
                "downbeats": [0.5, 2.5],
                "sections": [{"start": 0.5, "end": 10.0, "bpm": 120.0, "beats": 20, "confidence": 0.91, "beats_per_bar": 4}]
            }),
            None,
        );

        // 4. Failed legacy beats with explicit null audio_track retries cleanly.
        let (beats_failed_id, _) = write_legacy(
            "beats",
            "failed",
            "2026-12-27T10:00:04.000Z",
            json!({"audio_track": null, "min_bpm": 70.0, "max_bpm": 150.0}),
            Value::Null,
            Some("Temporary error."),
        );

        // 5. Running legacy beats record with a valid work/receipt.json recovers to done.
        let (beats_recover_id, beats_recover_dir) = write_legacy(
            "beats",
            "running",
            "2026-12-27T10:00:05.000Z",
            json!({}),
            Value::Null,
            None,
        );
        fs::write(
            beats_recover_dir.join("work/receipt.json"),
            serde_json::to_vec(&json!({
                "seconds": 12.0,
                "steady_beat": true,
                "guided": false,
                "bpm": 110.0,
                "beats": [0.5, 1.0, 1.5],
                "downbeats": [0.5],
                "tempo": [],
                "sections": []
            }))
            .unwrap(),
        )
        .unwrap();

        // 6. Failed legacy auto_color record with tampered forbidden key is still rejected on retry.
        let (ac_bad_id, _) = write_legacy(
            "auto_color",
            "failed",
            "2026-12-27T10:00:06.000Z",
            json!({"file": "C:/secret.mp4"}),
            Value::Null,
            Some("Bad."),
        );

        // Listing loads every legacy record without marking any as closed/damaged.
        let listed = h.go(&desk, "watch", json!({}), &proj).unwrap();
        assert_eq!(listed["closed"], 0, "{listed}");
        let jobs = listed["jobs"].as_array().unwrap();
        let find_job = |id: &str| jobs.iter().find(|j| j["id"] == id).unwrap().clone();

        let ac_done = find_job(&ac_done_id);
        assert_eq!(ac_done["tool"], "auto-color");
        assert_eq!(ac_done["status"], "done");
        assert_eq!(ac_done["result"]["grade"]["exposure"], 0.4);
        assert_eq!(ac_done["result"]["if_not_intended"]["look"], "cool");
        assert_eq!(ac_done["result"]["measured"]["by"], "picture");
        assert_eq!(ac_done["result"]["warnings"][0]["message"], "Kept even light.");

        let beats_done = find_job(&beats_done_id);
        assert_eq!(beats_done["tool"], "beat-detect");
        assert_eq!(beats_done["status"], "done");
        assert_eq!(beats_done["asked"]["audio_track"], 0);
        assert_eq!(beats_done["result"]["seconds"], 30.0);
        assert_eq!(beats_done["result"]["guided"], false);
        assert_eq!(beats_done["result"]["steady_seconds"], 9.5);
        assert_eq!(beats_done["result"]["tempo"], json!([{"seconds": 0.0, "bpm": 120.0}]));

        // Verify music::prepare_retime reuses the migrated legacy beats job.
        let dummy_retime_folder = jobs_dir.join(Uuid::new_v4().to_string());
        let dummy_record = Record {
            format: FORMAT.into(),
            id: Uuid::new_v4().to_string(),
            tool: music::RETIME.into(),
            project: proj_id.into(),
            subject: "asset-1".into(),
            about: About { title: "clip.mp4".into(), video: true, audio: true, ..About::default() },
            asked: json!({}),
            source: source.clone(),
            reference: Value::Null,
            sources: Vec::new(),
            status: Status::Running,
            created: "2026-12-27T10:01:00.000Z".into(),
            seconds: 0.0,
            result: Value::Null,
            error: None,
            detail: None,
            unreadable: false,
            edits: Value::Null,
            from: None,
            peak_memory: 0,
            processes: 0,
        };
        let mut retime_settings = json!({"seconds": 16.0, "beats_job_id": beats_done_id});
        music::prepare_retime(&dummy_retime_folder, &dummy_record, &mut retime_settings).unwrap();
        assert_eq!(retime_settings["beats"], json!([0.5, 1.0, 1.5]));
        assert_eq!(retime_settings["downbeats"], json!([0.5, 2.5]));

        // Running legacy beats record recovered to done with canonical tool ID.
        let beats_recovered = find_job(&beats_recover_id);
        assert_eq!(beats_recovered["tool"], "beat-detect");
        assert_eq!(beats_recovered["status"], "done");
        assert_eq!(beats_recovered["result"]["bpm"], 110.0);

        // Retry accepts both legacy failed records and canonicalizes the new job tool IDs.
        let ac_retried = h.go(&desk, "retry", json!({"id": ac_failed_id}), &proj).unwrap();
        assert_eq!(ac_retried["tool"], "auto-color");
        assert_ne!(ac_retried["id"], ac_failed_id);

        let beats_retried = h.go(&desk, "retry", json!({"id": beats_failed_id}), &proj).unwrap();
        assert_eq!(beats_retried["tool"], "beat-detect");
        assert_ne!(beats_retried["id"], beats_failed_id);

        // Tampered legacy asked payload is still rejected on retry.
        assert!(h.go(&desk, "retry", json!({"id": ac_bad_id}), &proj).is_err());

        // New start submissions using legacy IDs remain strictly rejected.
        assert!(h
            .go(&desk, "start", json!({"tool": "auto_color", "media": h.media}), &proj)
            .is_err());
        assert!(h
            .go(&desk, "start", json!({"tool": "beats", "media": h.media}), &proj)
            .is_err());

        until(|| !desk.0.lock().unwrap().working);
    }
}
