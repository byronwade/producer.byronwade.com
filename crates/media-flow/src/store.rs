//! The workflow folder. Records are only ever added, each one complete or absent:
//!   requests/0001.json            what was asked: recipe, answers, and the plan that was agreed
//!   decisions/0001.json           what a person decided at an approval
//!   steps/<step>/0001/            one attempt, made by the engine
//!   steps/<step>/0001.json        written last, only when that attempt is finished and checked
//!   steps/<step>/0001.library.json   a new file the step was asked to make
//!   receipts/0001.json            the trace of each run
use crate::{
    files::{self, record},
    Result,
};
use media_core::local_path;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
};

const FORMAT: &str = "producer.workflow/1";
const LONGEST: usize = 150;

pub struct Folder {
    pub path: PathBuf,
    /// Held for as long as this program runs. Windows lets go of it after a crash.
    _lock: Option<File>,
}

fn numbered(folder: &Path) -> Vec<(u32, PathBuf)> {
    let mut all: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let digits = name.strip_suffix(".json")?;
        Some((digits.parse().ok()?, e.path()))
    }).collect();
    all.sort();
    all
}

pub fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

impl Folder {
    /// A folder that is empty, new, or already a workflow. Anything else is left alone.
    pub fn check(setting: &Value) -> Result<PathBuf> {
        let path = local_path(setting).map_err(|_| "Choose a folder for this workflow with \"run\"")?;
        // Engines add folders and file names of their own, and many Windows programs stop at 260 characters.
        if path.to_string_lossy().encode_utf16().count() > LONGEST {
            return Err(format!("The path of this workflow folder is too long. Choose one with at most {LONGEST} characters."));
        }
        let used = fs::read_dir(&path).is_ok_and(|mut d| d.next().is_some());
        let ours = read(&path.join("workflow.json")).is_some_and(|v| v["format"] == FORMAT);
        // A first run that was cut off right after making its folder leaves only the lock.
        let begun = path.join("in-use").is_file() && fs::read_dir(&path).is_ok_and(|mut d| d.all(|e| e.is_ok_and(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name == "in-use" || name.starts_with("workflow.json.")
        })));
        if path.is_file() || used && !ours && !begun {
            return Err("That folder already holds other files. Choose a new or empty folder for this workflow.".into());
        }
        Ok(path)
    }

    pub fn open(setting: &Value) -> Result<Folder> {
        let path = Self::check(setting)?;
        let bad = |e| format!("Cannot create the workflow folder: {e}");
        fs::create_dir_all(&path).map_err(bad)?;
        let lock = Self::lock(&path)?;
        if !path.join("workflow.json").exists() {
            record(&path.join("workflow.json"), &json!({"format": FORMAT}))?;
        }
        for f in ["requests", "decisions", "steps", "receipts", "stops"] {
            fs::create_dir_all(path.join(f)).map_err(bad)?;
        }
        Ok(Folder { path, _lock: Some(lock) })
    }

    fn lock(path: &Path) -> Result<File> {
        let file = File::options().create(true).truncate(false).read(true).write(true).open(path.join("in-use")).map_err(|e| format!("Cannot use the workflow folder: {e}"))?;
        file.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => "This workflow is already running. Wait for it, or stop it first.".to_string(),
            TryLockError::Error(e) => format!("Cannot use the workflow folder: {e}"),
        })?;
        Ok(file)
    }

    /// Looking only. Nothing is written and nothing is held.
    pub fn view(setting: &Value) -> Result<Folder> {
        let path = Self::check(setting)?;
        if !path.join("workflow.json").is_file() {
            return Err("There is no workflow in that folder yet".into());
        }
        Ok(Folder { path, _lock: None })
    }

    pub fn busy(&self) -> bool {
        File::open(self.path.join("in-use")).is_ok_and(|f| matches!(f.try_lock_shared(), Err(TryLockError::WouldBlock)))
    }

    pub fn latest(&self, kind: &str) -> Option<(u32, Value)> {
        numbered(&self.path.join(kind)).into_iter().rev().find_map(|(n, p)| Some((n, read(&p)?)))
    }

    pub fn all(&self, kind: &str) -> Vec<(u32, Value)> {
        numbered(&self.path.join(kind)).into_iter().filter_map(|(n, p)| Some((n, read(&p)?))).collect()
    }

    pub fn add(&self, kind: &str, v: &Value) -> Result<(u32, PathBuf)> {
        let folder = self.path.join(kind);
        let n = numbered(&folder).last().map_or(1, |l| l.0 + 1);
        let path = folder.join(format!("{n:04}.json"));
        record(&path, v)?;
        Ok((n, path))
    }

    pub fn stop_file(&self, run: u32) -> PathBuf {
        self.path.join("stops").join(format!("{run:04}"))
    }
}

/// Everything one step has finished before.
pub struct Shelf {
    pub folder: PathBuf,
    done: HashMap<String, (u32, Value)>,
    next: u32,
    /// Attempts that never finished. They are kept, and never used.
    pub unfinished: usize,
}

impl Shelf {
    pub fn open(run: &Path, step: &str) -> Shelf {
        let folder = run.join("steps").join(step);
        let (mut done, mut next, mut folders) = (HashMap::new(), 1, 0);
        for e in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(n) = name.split('.').next().and_then(|n| n.parse::<u32>().ok()) else { continue };
            next = next.max(n + 1);
            folders += usize::from(!name.contains('.'));
            if name.strip_suffix(".json").is_some_and(|n| n.parse::<u32>().is_ok()) {
                if let Some(v) = read(&e.path()) {
                    let key = v["fingerprint"].as_str().unwrap_or_default().to_string();
                    if done.get(&key).is_none_or(|(old, _)| *old < n) {
                        done.insert(key, (n, v));
                    }
                }
            }
        }
        let finished = numbered(&folder).len();
        Shelf { folder, done, next, unfinished: folders.saturating_sub(finished) }
    }

    pub fn begin(&mut self) -> Result<u32> {
        fs::create_dir_all(&self.folder).map_err(|e| format!("Cannot create the step folder: {e}"))?;
        self.next += 1;
        Ok(self.next - 1)
    }

    pub fn place(&self, n: u32) -> PathBuf {
        self.folder.join(format!("{n:04}"))
    }

    /// A finished attempt with the same fingerprint, whose files are all as they were left.
    pub fn find(&self, fingerprint: &str) -> Option<(u32, &Value)> {
        let (n, v) = self.done.get(fingerprint)?;
        v["files"].as_array()?.iter().all(|f| {
            let Some(path) = f["path"].as_str() else { return false };
            files::stamp(Path::new(path)).is_some_and(|s| Some(s.bytes) == f["bytes"].as_u64() && Some(&*s.changed) == f["changed"].as_str())
        }).then_some((*n, v))
    }

    pub fn result(&self, n: u32) -> Option<Value> {
        read(&self.place(n).join("receipt.json"))
    }

    pub fn seal(&mut self, n: u32, v: Value) -> Result<()> {
        record(&self.folder.join(format!("{n:04}.json")), &v)?;
        self.done.insert(v["fingerprint"].as_str().unwrap_or_default().into(), (n, v));
        Ok(())
    }
}
