//! Fingerprints of files, and saving that survives a power cut.
use crate::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub bytes: u64,
    /// Nanoseconds since 1970, as text so JSON keeps every digit.
    pub changed: String,
}

pub fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let changed = m.modified().ok()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()).to_string();
    Some(Stamp { bytes: m.len(), changed })
}

pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The same value always gives the same text: serde_json keeps keys in order.
pub fn key(v: &Value) -> String {
    digest(plain(v).to_string().as_bytes())
}

/// The same value with whole numbers written one way. A page sends 2.0 back as 2.
pub fn plain(v: &Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0. && f.abs() < 9e15 => json!(f as i64),
            _ => v.clone(),
        },
        Value::Array(a) => a.iter().map(plain).collect(),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), plain(v))).collect()),
        _ => v.clone(),
    }
}

/// One way of writing a path. Windows does not tell capital letters or the two slashes apart.
pub fn one_name(path: &Path) -> PathBuf {
    let path: PathBuf = path.components().collect();
    if cfg!(windows) { path.to_string_lossy().to_lowercase().into() } else { path }
}

/// Whether a path is in a folder, by name alone.
pub fn within(path: &Path, folder: &Path) -> bool {
    one_name(path).starts_with(one_name(folder))
}

/// Where a path really leads, even when its last folders do not exist yet.
pub fn real(path: &Path) -> PathBuf {
    path.ancestors().find_map(|a| Some(a.canonicalize().ok()?.join(path.strip_prefix(a).ok()?))).unwrap_or_else(|| path.into())
}

/// The files that a project, an edit or another list names, and the files those name in turn.
pub fn named(v: &Value, base: Option<&Path>, found: &mut BTreeSet<PathBuf>) {
    let one = |t: &str, found: &mut BTreeSet<PathBuf>| {
        let path = base.map_or_else(|| t.into(), |b| b.join(t));
        if t.len() > 1000 || !path.is_absolute() || !path.is_file() || !found.insert(path.clone()) {
            return;
        }
        let json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) && path.metadata().is_ok_and(|m| m.len() < 1 << 28);
        if let Some(v) = json.then(|| fs::read(&path).ok()).flatten().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            named(&v, path.parent(), found);
        }
    };
    match v {
        // A project keeps its media in paths and its color tables in files, and may write both from its own folder.
        Value::Object(m) if ["paths", "movie"].iter().any(|k| m.get(*k).is_some_and(Value::is_object)) => {
            let media = v["paths"].as_object().into_iter().flatten().map(|(_, v)| v);
            for v in media.chain(v["files"].as_array().into_iter().flatten().map(|f| &f["path"])) {
                match v { Value::String(t) => one(t, found), v => named(v, base, found) }
            }
        }
        Value::Object(m) => m.values().for_each(|v| named(v, base, found)),
        Value::Array(a) => a.iter().for_each(|v| named(v, base, found)),
        Value::String(t) if Path::new(t).is_absolute() => one(t, found),
        _ => {}
    }
}

/// Checksums already worked out. A file is read again only when its size or date changed.
#[derive(Default)]
pub struct Sums {
    known: HashMap<PathBuf, (Stamp, String)>,
    save: Option<PathBuf>,
    fresh: Vec<Value>,
    pub bytes_read: u64,
    /// Reading a large file ends early when this file appears.
    pub stop: Option<PathBuf>,
}

impl Sums {
    /// One JSON line per file. A line cut short by a crash is ignored and that file is read again.
    pub fn open(folder: &Path) -> Sums {
        let save = folder.join("checksums.jsonl");
        let mut known = HashMap::new();
        for line in fs::read_to_string(&save).unwrap_or_default().lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if let (Some(p), Some(bytes), Some(changed), Some(sum)) = (v["path"].as_str(), v["bytes"].as_u64(), v["changed"].as_str(), v["sha256"].as_str()) {
                known.insert(p.into(), (Stamp { bytes, changed: changed.into() }, sum.to_string()));
            }
        }
        Sums { known, save: Some(save), ..Sums::default() }
    }

    pub fn cached(&self, path: &Path) -> Option<String> {
        let (held, sum) = self.known.get(path)?;
        (stamp(path)? == *held).then(|| sum.clone())
    }

    pub fn sum(&mut self, path: &Path) -> Result<String> {
        if let Some(sum) = self.cached(path) {
            return Ok(sum);
        }
        let name = path.display();
        let bad = |e: std::io::Error| format!("Cannot read {name}: {e}");
        let before = stamp(path).ok_or_else(|| format!("{name} is missing"))?;
        let mut file = File::open(path).map_err(bad)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 20];
        for part in 0u64.. {
            if part % 16 == 0 && self.stop.as_ref().is_some_and(|s| s.exists()) {
                return Err("Stopped by request".into());
            }
            match file.read(&mut buffer).map_err(bad)? {
                0 => break,
                n => {
                    hash.update(&buffer[..n]);
                    self.bytes_read += n as u64;
                }
            }
        }
        if stamp(path).as_ref() != Some(&before) {
            return Err(format!("{name} changed while it was being read. Wait until it is finished, then run again."));
        }
        let sum = hex(&hash.finalize());
        self.fresh.push(json!({"path": path, "bytes": before.bytes, "changed": before.changed, "sha256": sum}));
        self.known.insert(path.into(), (before, sum.clone()));
        Ok(sum)
    }

    /// For a file that was just made. Its step is finished, so a stop must not throw the work away.
    pub fn sum_made(&mut self, path: &Path) -> Result<String> {
        let stop = self.stop.take();
        let sum = self.sum(path);
        self.stop = stop;
        sum
    }

    /// Only a time saver, so a failed save is not an error.
    pub fn keep(&mut self) {
        let Some(save) = &self.save else { return };
        if self.fresh.is_empty() {
            return;
        }
        // The leading line break keeps a torn last line from spoiling the next one.
        let text: String = self.fresh.drain(..).map(|v| format!("\n{v}")).collect();
        if let Ok(mut f) = File::options().create(true).append(true).open(save) {
            let _ = f.write_all(text.as_bytes());
        }
    }
}

/// Names, sizes and dates of everything in a folder. Reading every clip on a card would take too long.
pub fn listing(folder: &Path) -> Result<String> {
    let (mut open, mut all) = (vec![folder.to_path_buf()], Vec::new());
    while let Some(next) = open.pop() {
        let entries = fs::read_dir(&next).map_err(|e| format!("Cannot read the folder {}: {e}", next.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => open.push(path),
                Ok(t) if t.is_file() => {
                    let s = entry.metadata().ok().map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())));
                    all.push(format!("{}|{s:?}", path.display()));
                }
                _ => {}
            }
        }
    }
    all.sort_unstable();
    Ok(digest(all.join("\n").as_bytes()))
}

pub fn walk(folder: &Path) -> Vec<PathBuf> {
    let (mut open, mut all) = (vec![folder.to_path_buf()], Vec::new());
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => open.push(entry.path()),
                Ok(t) if t.is_file() => all.push(entry.path()),
                _ => {}
            }
        }
    }
    all.sort();
    all
}

/// Write a record that is either complete or not there at all, and never replaces another.
pub fn record(path: &Path, v: &Value) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bad = |e: std::io::Error| format!("Cannot save the workflow record {name}: {e}");
    let unique = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let part = path.with_file_name(format!("{name}.{}-{unique}.part", std::process::id()));
    let mut f = File::create_new(&part).map_err(bad)?;
    f.write_all(serde_json::to_string_pretty(v).map_err(|e| e.to_string())?.as_bytes()).and_then(|_| f.sync_all()).map_err(bad)?;
    drop(f);
    rename_new(&part, path).map_err(bad)
}

fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        // Written this way, Windows takes paths longer than 260 characters.
        let wide = |p: &Path| std::path::absolute(p).map(|p| {
            let long = if p.as_os_str().to_string_lossy().starts_with(r"\\") { "" } else { r"\\?\" };
            long.encode_utf16().chain(p.as_os_str().encode_wide()).chain([0]).collect::<Vec<u16>>()
        });
        let (from, to) = (wide(from)?, wide(to)?);
        // Write-through, and no replace flag.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 8) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::hard_link(from, to)?;
        fs::remove_file(from)
    }
}
