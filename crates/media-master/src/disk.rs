//! Hashes, free space, saving results and progress.
use crate::{desk::{self, Desk}, own::{self, rename_new, Fate, Id}, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

pub fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let (mut file, mut hash, mut buffer) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(hash)),
            n => hash.update(&buffer[..n]),
        }
    }
}

#[cfg(windows)]
fn free_space(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(folder: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
    }
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total, mut all) = (0, 0, 0);
    (unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut free, &mut total, &mut all) } != 0).then_some(free)
}
#[cfg(not(windows))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

pub fn need_space(folder: &Path, bytes: u64) -> Result<()> {
    match free_space(folder) {
        Some(free) if free < bytes + (256 << 20) => Err(format!(
            "Not enough free space: this needs about {:.1} GB and {:.1} GB is free",
            bytes as f64 / 1e9, free as f64 / 1e9)),
        _ => Ok(()),
    }
}

fn taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// Others may read it, and only this job may write to it.
fn lock(path: &Path) -> std::io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 1);
    o.open(path)
}

fn in_use(e: &std::io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(32)
}

fn pair(v: &Value) -> Option<Id> {
    Some((v[0].as_u64()?, v[1].as_u64()?))
}

/// Everything a job writes. Results get their real names only once they are whole and checked.
pub struct Work {
    pub desk: Arc<Desk>,
    output: PathBuf,
    names: Vec<String>,
    originals: Vec<PathBuf>,
}

impl Work {
    /// `names` are the files and folders the job will hand over, and `sources` are the files it reads.
    pub fn new(output: &Path, names: Vec<String>, sources: &[&Path]) -> Result<Work> {
        desk::taken(output, names.iter().map(String::as_str))?;
        let originals: Vec<PathBuf> = sources.iter().map(|p| p.to_path_buf()).collect();
        // This makes room. What stays is mentioned at the end, after one more try.
        desk::tidy(output, &originals);
        Ok(Work { desk: Arc::new(Desk::new(output)?), output: output.into(), names, originals })
    }

    /// Hand over every result. Returns what should be said about folders left behind.
    pub fn publish(self) -> Result<Vec<String>> {
        let files: Vec<(&str, &str)> = self.names.iter().map(|n| (n.as_str(), n.as_str())).collect();
        self.desk.publish(&self.output, &files)?;
        self.desk.clear();
        Ok(desk::tidy(&self.output, &self.originals))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.desk.clear();
    }
}

/// Leaves progress.json in the job folder for Studio to show, until the job ends.
pub struct Progress {
    folder: PathBuf,
    /// Kept open, which also shows other jobs that this one still runs.
    file: Option<(File, Id)>,
    last: Option<Instant>,
}

impl Drop for Progress {
    fn drop(&mut self) {
        if let Some((file, id)) = self.file.take() {
            drop(file);
            own::remove(&self.folder.join("progress.json"), id);
        }
    }
}

/// Always the same length, so a new state covers the old one in a single write.
fn state(done: f64, phase: &str, id: Id) -> String {
    let done = (done.clamp(0., 1.) * 1e4).round() / 1e4;
    format!("{:<200}", json!({"progress": done, "phase": phase, "this": id}).to_string())
}

impl Progress {
    pub fn new(folder: &Path) -> Result<Progress> {
        // A file that holds its own number was made here. Anything else is not ours, whatever it looks like.
        let clear = |path: &Path| -> std::io::Result<bool> {
            let mut file = lock(path)?;
            let mut text = String::new();
            let _ = (&mut file).take(1000).read_to_string(&mut text);
            let id = own::id_of(&file)?;
            let named = serde_json::from_str::<Value>(&text).ok().and_then(|v| pair(&v["this"]));
            drop(file);
            Ok(named == Some(id) && own::remove(path, id) == Fate::Gone)
        };
        for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if f.file_name().to_str().is_some_and(|n| n.starts_with("progress-") && n.ends_with(".tmp")) {
                let _ = clear(&f.path());
            }
        }
        let file = folder.join("progress.json");
        if taken(&file) {
            match clear(&file) {
                Ok(true) => {}
                Err(e) if in_use(&e) => return Err("Another job is still working in this folder. Wait for it, or use a new folder.".into()),
                _ => return Err("progress.json already exists in this folder, and nothing is ever replaced. Choose a new folder.".into()),
            }
        }
        Ok(Progress { folder: folder.into(), file: None, last: None })
    }

    /// It gets its name only once it is whole, so a stop can never leave one that is not known as ours.
    fn start(&self, done: f64, phase: &str) -> Option<(File, Id)> {
        let draft = self.folder.join(format!("progress-{:x}{:x}.tmp", UNIX_EPOCH.elapsed().ok()?.as_nanos(), std::process::id()));
        let mut o = OpenOptions::new();
        o.read(true).write(true).create_new(true);
        // Others may read it, and it may be renamed while it is open.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 1 | 4);
        let mut file = o.open(&draft).ok()?;
        let id = own::id_of(&file).ok()?;
        let named = file.write_all(state(done, phase, id).as_bytes()).and_then(|_| rename_new(&draft, &self.folder.join("progress.json")));
        if named.is_err() {
            drop(file);
            own::remove(&draft, id);
            return None;
        }
        Some((file, id))
    }

    pub fn say(&mut self, done: f64, phase: &str) {
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) && done < 1. {
            return;
        }
        if self.last.is_none() {
            self.file = self.start(done, phase);
        } else if let Some((file, id)) = &mut self.file {
            let _ = file.seek(SeekFrom::Start(0)).and_then(|_| file.write_all(state(done, phase, *id).as_bytes()));
        }
        self.last = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_progress_that_names_itself_is_cleared() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("progress.json");
        let mut p = Progress::new(d.path()).unwrap();
        p.say(0.5, "Working");
        assert!(Progress::new(d.path()).err().is_some_and(|e| e.contains("still working")) || !cfg!(windows));
        let text = fs::read(&file).unwrap();
        // Killed: the file is closed, but stays.
        p.file.take();
        drop(p);
        assert!(file.exists());
        // A copy over it keeps the number of the file, but not what is in it.
        let theirs = d.path().join("theirs.json");
        fs::write(&theirs, "{\"mine\": true}").unwrap();
        fs::copy(&theirs, &file).unwrap();
        assert!(Progress::new(d.path()).is_err() && fs::read(&file).unwrap() == b"{\"mine\": true}");
        fs::write(&theirs, &text).unwrap();
        fs::copy(&theirs, &file).unwrap();
        Progress::new(d.path()).unwrap();
        assert!(!file.exists());
        // A copy holds the number of another file.
        fs::write(&file, &text).unwrap();
        assert!(Progress::new(d.path()).err().unwrap().contains("already exists"));
        assert_eq!(fs::read(&file).unwrap(), text);
    }
}
