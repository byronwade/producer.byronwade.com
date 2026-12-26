//! What is installed, what is waiting, and the one file whose replacement switches versions.
//!
//! ROOT/versions/VERSION/   each version, complete and never changed after it is staged
//! ROOT/updates/state.json  which one starts next, with a second copy in state.copy.json
//! ROOT/updates/work/       a private folder for each download and each unpacking
//! ROOT/updates/holds/      files locked by running copies, so a crash can never leave a stale "busy"
use crate::{tree::{self, Inventory}, win, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::{hash_map::RandomState, BTreeMap},
    fs::{self, File, OpenOptions, TryLockError},
    hash::{BuildHasher, Hasher},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn say<E: std::fmt::Display>(what: &str) -> impl Fn(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Where tests stop the program to kill it. Release builds do not contain it.
#[cfg(debug_assertions)]
pub fn stage(name: &str) {
    use std::sync::Mutex;
    static SEEN: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());
    let Ok(want) = std::env::var("LOGICCUT_UPDATE_STOP_AT") else { return };
    let mut seen = SEEN.lock().unwrap();
    let count = seen.entry(name.into()).or_default();
    *count += 1;
    if want == name && *count == 1 || want == format!("{name}#{count}") {
        let _ = fs::write(std::env::var("LOGICCUT_UPDATE_STOPPED").unwrap(), name);
        std::thread::sleep(Duration::from_secs(600));
    }
}
#[cfg(not(debug_assertions))]
pub fn stage(_: &str) {}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    pub schema: u32,
    /// The version that starts next.
    pub current: String,
    /// The version to return to. Its files are never removed while it is named here.
    pub previous: Option<String>,
    /// Checked and staged, waiting for a restart.
    pub pending: Option<Pending>,
    /// The current version has started but has not said it is healthy yet.
    pub trial: Option<Trial>,
    pub failed: Vec<Failed>,
    pub feed: Seen,
    pub health_seconds: u64,
    pub versions: BTreeMap<String, Installed>,
    /// Goes up when someone cancels, so a download that is still running can tell.
    #[serde(default)]
    pub cancels: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installed {
    /// Folder inside ROOT. "." is a portable copy that was already there.
    pub folder: String,
    pub start: String,
    /// Hash of the signed archive it came from, because a release can be replaced under the same number.
    #[serde(default)]
    pub archive: String,
    /// It has been started here, so it may have saved files in its own folder. Until then the
    /// folder must hold exactly the staged files, and nothing falls back to it.
    #[serde(default)]
    pub ran: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub version: String,
    /// Someone asked for this version by name, so an automatic download does not replace it.
    #[serde(default)]
    pub chosen: bool,
    pub back: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trial {
    pub token: String,
    pub starts: u32,
    pub unhealthy: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Failed {
    pub version: String,
    #[serde(default)]
    pub archive: String,
    pub reason: String,
}
/// The newest release list ever accepted, so an older one is refused later.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Seen {
    pub sequence: u64,
    pub sha256: String,
}

impl State {
    fn sound(&self) -> bool {
        let known = |v: &String| self.versions.contains_key(v);
        self.schema == 1
            && known(&self.current)
            && self.previous.as_ref().is_none_or(known)
            && self.pending.as_ref().is_none_or(|p| known(&p.version))
            && (self.trial.is_none() || self.previous.is_some())
            && self.versions.iter().all(|(v, i)| {
                version(v).is_ok() && tree::safe_name(&i.start).is_ok() && (i.folder == "." || tree::safe_name(&i.folder).is_ok())
            })
    }
    /// Go back to a version that worked, but not to one in `tried`.
    pub fn revert(&mut self, tried: &[String]) -> Option<String> {
        let good = self.fallback(tried)?;
        self.failed.retain(|f| f.version != good);
        let bad = std::mem::replace(&mut self.current, good);
        (self.previous, self.trial, self.pending) = (None, None, None);
        Some(bad)
    }
    /// Remember that a version failed, so this build of it is not offered again by itself.
    pub fn blame(&mut self, version: &str, reason: &str) {
        self.failed.retain(|f| f.version != version);
        let archive = self.versions.get(version).map(|i| i.archive.clone()).unwrap_or_default();
        self.failed.push(Failed { version: version.into(), archive, reason: reason.into() });
    }
    /// The next best version that has run here: the previous one, then the newest, and ones that failed last.
    pub fn fallback(&self, tried: &[String]) -> Option<String> {
        let mut known: Vec<_> = self.versions.iter().filter(|(v, i)| i.ran && **v != self.current && !tried.contains(v)).map(|(v, _)| v).collect();
        known.sort_by(|a, b| version(b).unwrap().cmp_precedence(&version(a).unwrap()));
        known.sort_by_key(|v| (self.previous.as_ref() != Some(v), self.failed.iter().any(|f| f.version == **v)));
        known.first().map(|v| v.to_string())
    }
    pub fn new_trial(&mut self) {
        self.trial = Some(Trial { token: format!("{:016x}{:016x}", random(), random()), starts: 0, unhealthy: None });
    }
}

pub fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// Plain versions only: they become folder names, and Windows ignores letter case.
pub fn version(text: &str) -> Result<Version> {
    Version::parse(text)
        .ok()
        .filter(|v| v.build.is_empty() && text.len() <= 64 && !text.bytes().any(|b| b.is_ascii_uppercase()))
        .ok_or_else(|| format!("{text} is not a version this updater understands"))
}
pub fn newer(a: &str, b: &str) -> bool {
    matches!((version(a), version(b)), (Ok(a), Ok(b)) if a.cmp_precedence(&b).is_gt())
}

#[derive(Clone, Debug)]
pub struct Root(pub PathBuf);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Work {
    Open,
    Recording,
    Streaming,
    Rendering,
    Unsaved,
}
impl Work {
    pub const ALL: [(Work, &'static str); 5] = [
        (Work::Open, "open"),
        (Work::Recording, "recording"),
        (Work::Streaming, "streaming"),
        (Work::Rendering, "rendering"),
        (Work::Unsaved, "unsaved"),
    ];
    /// The work a hold's file name stands for: "recording-1234-0123456789abcdef" and nothing looser.
    fn of(name: &str) -> Option<Work> {
        let mut parts = name.splitn(3, '-');
        let (work, process, rest) = (parts.next()?, parts.next()?, parts.next()?);
        let number = process.parse::<u32>().is_ok_and(|n| n.to_string() == process);
        Self::ALL.iter().find(|w| w.1 == work && number && is_hex(rest, 16)).map(|w| w.0)
    }
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|w| w.0 == self).unwrap().1
    }
}

/// Says "this work is going on" until it is dropped or the process ends, however it ends.
#[derive(Debug)]
pub struct Hold(Option<File>, PathBuf);
impl Drop for Hold {
    fn drop(&mut self) {
        self.0 = None;
        let _ = fs::remove_file(&self.1);
    }
}

fn lock(path: &Path, patience: Duration) -> Result<File> {
    fs::create_dir_all(path.parent().unwrap()).map_err(say("The updates folder cannot be written"))?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(say("The updates folder cannot be written"))?;
    wait_for(&file, patience)?;
    Ok(file)
}
fn wait_for(file: &File, patience: Duration) -> Result<()> {
    let begin = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if begin.elapsed() < patience => std::thread::sleep(Duration::from_millis(20)),
            Err(TryLockError::WouldBlock) => return Err("Another update step is still running. Try again in a moment.".into()),
            Err(TryLockError::Error(e)) => return Err(say("The updates folder cannot be locked")(e)),
        }
    }
}

/// Replace a small file so that a reader sees either all of the old text or all of the new.
/// The working copy has a new name each time, so it never takes the place of someone's file.
pub fn replace(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{:016x}.new", random()));
    let mut file = win::new_file(Path::new(&new))?;
    let written = file.write_all(text).and_then(|_| file.sync_all());
    if written.is_ok() {
        stage("save-written");
        win::keep(&file);
    }
    drop(file);
    written.and_then(|_| win::move_patiently(Path::new(&new), path, true)).inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

/// Whether this is exactly `length` digits as this updater writes them.
pub fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Root {
    pub fn updates(&self) -> PathBuf {
        self.0.join("updates")
    }
    pub fn work(&self) -> PathBuf {
        self.updates().join("work")
    }
    pub fn versions(&self) -> PathBuf {
        self.0.join("versions")
    }
    pub fn folder(&self, installed: &Installed) -> PathBuf {
        if installed.folder == "." { self.0.clone() } else { self.0.join(&installed.folder) }
    }
    pub fn program(&self, installed: &Installed) -> PathBuf {
        self.folder(installed).join(&installed.start)
    }

    /// None means there is no usable record. A record that merely cannot be opened right now is an
    /// error, so it is never mistaken for a lost one.
    fn read(&self) -> Result<Option<State>> {
        for name in ["state.json", "state.copy.json"] {
            let path = self.updates().join(name);
            let mut tries = 0;
            let text = loop {
                match fs::read(&path) {
                    Ok(text) => break text,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => break Vec::new(),
                    Err(_) if tries < 20 => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => return Err(say("The update record cannot be read")(e)),
                }
                tries += 1;
            };
            if let Some(state) = serde_json::from_slice::<State>(&text).ok().filter(State::sound) {
                return Ok(Some(state));
            }
        }
        Ok(None)
    }
    fn save(&self, state: &State) -> Result<()> {
        let text = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
        // Only a record is ever replaced. Anything else under its name gets another one.
        for name in ["state.json", "state.copy.json"] {
            let path = self.updates().join(name);
            if fs::read(&path).is_ok_and(|old| serde_json::from_slice::<State>(&old).is_err()) {
                let aside = self.updates().join(format!("{name}.damaged-{:016x}", random()));
                win::move_patiently(&path, &aside, false).map_err(say("The damaged update record cannot be moved aside"))?;
            }
        }
        replace(&self.updates().join("state.json"), &text).map_err(say("The update record cannot be saved"))?;
        stage("save-one-copy");
        // The change has happened. A second copy that cannot be written must not make it look undone.
        let _ = replace(&self.updates().join("state.copy.json"), &text);
        stage("save-one-copy");
        Ok(())
    }
    /// The record as it is now, without waiting for the lock or needing to write.
    pub fn glance(&self) -> Option<State> {
        ["state.json", "state.copy.json"].iter().find_map(|name| {
            serde_json::from_slice::<State>(&fs::read(self.updates().join(name)).ok()?).ok().filter(State::sound)
        })
    }

    /// Both records are lost or damaged: start the newest complete version on trial, with the next one behind it.
    pub fn recover(&self) -> Option<State> {
        let mut found: Vec<(Version, Inventory, String)> = Vec::new();
        let mut folders = vec![".".to_owned()];
        folders.extend(self.version_folders().map(|name| format!("versions/{name}")));
        for folder in folders {
            let path = if folder == "." { self.0.clone() } else { self.0.join(&folder) };
            if let Ok(list) = Inventory::read(&path) {
                let named = folder == "." || list.adopted || folder.strip_prefix("versions/").is_some_and(|name| list.is_at(name));
                if let (true, Ok(v), Ok(())) = (named, version(&list.version), list.verify(&path, false)) {
                    found.push((v, list, folder));
                }
            }
        }
        found.sort_by(|a, b| b.0.cmp_precedence(&a.0));
        found.dedup_by(|a, b| a.1.version == b.1.version);
        let mut state = State { schema: 1, health_seconds: 60, ..Default::default() };
        state.current = found.first()?.1.version.clone();
        state.previous = found.get(1).map(|f| f.1.version.clone());
        for (_, list, folder) in found {
            state.feed.sequence = state.feed.sequence.max(list.sequence);
            state.versions.insert(list.version, Installed { folder, start: list.start, archive: list.archive, ran: true });
        }
        if state.previous.is_some() {
            state.new_trial();
        }
        Some(state)
    }

    fn version_folders(&self) -> impl Iterator<Item = String> {
        fs::read_dir(self.versions()).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).filter_map(|e| e.file_name().into_string().ok())
    }
    /// A complete copy of this build that is in `versions` already. `ran` gives folders the app may have saved files in.
    pub fn staged(&self, archive: &str, ran: impl Fn(&str) -> bool) -> Option<Installed> {
        self.version_folders().find_map(|name| {
            let (path, folder) = (self.versions().join(&name), format!("versions/{name}"));
            let list = Inventory::read(&path).ok().filter(|l| l.archive == archive && l.is_at(&name))?;
            let ran = ran(&folder);
            list.verify(&path, !ran).ok()?;
            Some(Installed { folder, start: list.start, archive: list.archive, ran })
        })
    }

    fn state_lock(&self) -> Result<File> {
        lock(&self.updates().join("state.lock"), Duration::from_secs(30))
    }
    /// Read, change and save the record while no other process can.
    pub fn change<T>(&self, work: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let _lock = self.state_lock()?;
        let found = self.read()?;
        // A normal start changes nothing, so it should not wait for the disk.
        let before = found.as_ref().and_then(|s| serde_json::to_string(s).ok());
        let mut state = found.or_else(|| self.recover()).ok_or("Updates are not set up in this folder yet")?;
        let result = work(&mut state)?;
        if before.is_none() || before != serde_json::to_string(&state).ok() {
            self.save(&state)?;
        }
        Ok(result)
    }
    pub fn state(&self) -> Result<State> {
        let _lock = self.state_lock()?;
        self.read()?.or_else(|| self.recover()).ok_or("Updates are not set up in this folder yet".into())
    }
    pub fn create(&self, state: &State, first: impl FnOnce() -> Result<()>) -> Result<()> {
        let _lock = self.state_lock()?;
        if self.read()?.is_some() {
            return Err("Updates are already set up in this folder".into());
        }
        first()?;
        self.save(state)
    }
    /// One download at a time. Held for the whole download, so it is separate from the record's lock.
    pub fn download_lock(&self, patience: Duration) -> Result<File> {
        lock(&self.updates().join("download.lock"), patience).map_err(|e| {
            if e.starts_with("Another") { "An update is already being downloaded".into() } else { e }
        })
    }

    pub fn hold(&self, work: Work) -> Result<Hold> {
        let dir = self.updates().join("holds");
        fs::create_dir_all(&dir).map_err(say("The updates folder cannot be written"))?;
        let path = dir.join(format!("{}-{}-{:016x}", work.name(), std::process::id(), random()));
        let file = File::create_new(&path).map_err(say("The updates folder cannot be written"))?;
        let hold = Hold(Some(file), path);
        wait_for(hold.0.as_ref().unwrap(), Duration::from_secs(1))?;
        Ok(hold)
    }
    /// What any running copy is doing now. An unreadable hold counts as busy.
    pub fn busy(&self) -> Vec<Work> {
        let mut busy = Vec::new();
        for entry in fs::read_dir(self.updates().join("holds")).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(work) = Work::of(&name) else { continue };
            // A shared lock, so that programs asking at the same moment do not see each other as work.
            let free = match File::open(entry.path()) {
                Ok(file) => file.try_lock_shared().is_ok(),
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
            if !free {
                busy.push(work);
            } else if entry.metadata().is_ok_and(|m| {
                // A hold is always empty.
                m.is_file() && m.len() == 0 && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 86400))
            }) {
                let _ = fs::remove_file(entry.path());
            }
        }
        busy.sort();
        busy.dedup();
        busy
    }

    /// Remove versions that nothing refers to. Only files this updater installed, and that are
    /// unchanged, are deleted. Anything a creator put beside them stays. `also` is one more folder to keep.
    pub fn prune(&self, also: &str) -> Result<()> {
        let keep = self.kept(also)?;
        stage("prune-forgotten");
        for name in self.version_folders().filter(|name| !keep.contains(&format!("versions/{name}"))) {
            let path = self.versions().join(&name);
            if let Some(list) = Inventory::read(&path).ok().filter(|l| l.is_at(&name)) {
                list.remove(&path);
            }
        }
        Ok(())
    }
    fn kept(&self, also: &str) -> Result<Vec<String>> {
        self.change(|s| {
            let mut keep = vec![s.current.clone()];
            keep.extend(s.previous.clone());
            keep.extend(s.pending.as_ref().map(|p| p.version.clone()));
            s.versions.retain(|v, i| keep.contains(v) || i.folder == "." || i.folder == also);
            Ok(s.versions.values().map(|i| i.folder.clone()).chain([also.to_owned()]).collect())
        })
    }
    /// Clear away everything no longer needed, and name the folders that stay because something in them is not ours.
    pub fn clean(&self) -> Result<Vec<String>> {
        self.prune("")?;
        tree::tidy(self, "", None);
        let keep = self.kept("")?;
        let mut left: Vec<_> = self.version_folders().map(|name| format!("versions/{name}")).filter(|f| !keep.contains(f)).collect();
        let work = fs::read_dir(self.work()).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
        left.extend(work.map(|e| format!("updates/work/{}", e.file_name().to_string_lossy())));
        left.sort();
        Ok(left)
    }
}
