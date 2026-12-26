//! The index file and the few rules every job shares.
use crate::{local_path, Result};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

/// "LCIX", stored in the SQLite header so another program's database is never touched.
const APP: i32 = 0x4C43_4958;
/// Raise this when the tables, or the way lines are cut, change.
const VERSION: i32 = 2;

const SCHEMA: &str = "
CREATE TABLE info(revision INTEGER NOT NULL, title TEXT NOT NULL, project TEXT);
INSERT INTO info VALUES(0,'',NULL);
CREATE TABLE docs(id TEXT PRIMARY KEY, kind TEXT NOT NULL, key TEXT NOT NULL UNIQUE, file TEXT NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL,
  hash TEXT NOT NULL, source INTEGER, data TEXT, given TEXT) WITHOUT ROWID;
CREATE TABLE sources(no INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, name TEXT NOT NULL, path TEXT, kind TEXT, sound INTEGER, seconds REAL, fps TEXT,
  day TEXT, day_from TEXT, taken TEXT);
CREATE TABLE aliases(key TEXT PRIMARY KEY, source INTEGER NOT NULL) WITHOUT ROWID;
-- The words in each speakers file, for when it is the only one left with them.
CREATE TABLE spoken(source INTEGER PRIMARY KEY, text TEXT NOT NULL, times BLOB NOT NULL);
-- Days a person gave, kept while a recording is out of the index. The place is a hash, so no folder stays behind.
CREATE TABLE given(place TEXT PRIMARY KEY, day TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE voices(no INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, owner TEXT NOT NULL, source INTEGER NOT NULL, letter TEXT NOT NULL, name TEXT);
CREATE TABLE items(no INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, unit TEXT NOT NULL, kind INTEGER NOT NULL, parent TEXT, source INTEGER NOT NULL,
  start REAL NOT NULL, stop REAL NOT NULL, voice INTEGER NOT NULL, private INTEGER NOT NULL, text TEXT NOT NULL, extra TEXT, words BLOB, hash TEXT NOT NULL);
CREATE INDEX items_source ON items(source, kind, start, stop, voice, private);
CREATE INDEX items_unit ON items(unit, start);
CREATE INDEX items_parent ON items(parent) WHERE parent IS NOT NULL;
CREATE INDEX items_edit ON items(id) WHERE kind=6;
-- `exact` holds the words of `text` as they are spelled, for what stands between quotes.
CREATE VIRTUAL TABLE fts USING fts5(text, run, exact, tokenize='porter unicode61 remove_diacritics 2');
INSERT INTO fts(fts,rank) VALUES('secure-delete',1);
CREATE TABLE map(spots BLOB NOT NULL, clips BLOB NOT NULL);
INSERT INTO map VALUES(x'', x'5b5d');
";

pub fn sql(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "Another job is saving to this index. Try again in a moment.".into(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => "This index is damaged. Delete it and build it again. Your media and project files are not affected.".into(),
        Some(ErrorCode::DiskFull) => "The disk is full. Nothing from this step was saved.".into(),
        Some(ErrorCode::ReadOnly | ErrorCode::CannotOpen | ErrorCode::PermissionDenied) => "Cannot open the index file or write to its folder.".into(),
        _ => format!("Index error: {e}"),
    }
}

/// How a path is compared: Windows ignores case and accepts both slashes.
pub fn key(path: &str) -> String {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    if !cfg!(windows) { return path.into() }
    path.chars().map(|c| match c {
        '/' => '\\',
        c if c.is_ascii() => c.to_ascii_lowercase(),
        // Only true pairs of letters. Windows keeps apart names that lowercase text would merge.
        c => {
            let mut low = c.to_lowercase();
            match (low.next(), low.next()) { (Some(l), None) if l.to_uppercase().eq([c]) => l, _ => c }
        }
    }).collect()
}

/// FNV-1a: small, and the same on every machine and Rust version, so saved IDs stay valid.
pub fn hash(parts: &[&str]) -> u64 {
    parts.iter().flat_map(|p| p.bytes().chain([0x1f])).fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

pub fn short(parts: &[&str]) -> String {
    format!("{:010x}", hash(parts) >> 24)
}

pub fn name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).into()
}

/// Read the header by hand, so a file that is not ours is never opened by SQLite.
fn recognise(path: &Path) -> Result<()> {
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(100).read_to_end(&mut head)).map_err(|e| format!("Cannot read the index file: {e}"))?;
    if head.len() < 100 || !head.starts_with(b"SQLite format 3\0") || head[68..72] != APP.to_be_bytes() {
        return Err("This file is not a Producer index. Nothing was changed.".into());
    }
    match i32::from_be_bytes(head[60..64].try_into().unwrap()) {
        VERSION => Ok(()),
        v if v > VERSION => Err("This index was made by a newer version of Studio. Update Studio to open it.".into()),
        _ => Err("This index was made by an earlier version of Studio. Build it again in a new file.".into()),
    }
}

/// Build the file beside its place and then name it, so a stopped job never leaves half of one there.
fn create(path: &Path) -> Result<()> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(format!(".new-{}-{:?}", std::process::id(), std::thread::current().id()));
    let draft = PathBuf::from(draft);
    let made = Connection::open(&draft).and_then(|db| {
        db.execute_batch(&format!("PRAGMA page_size=8192; PRAGMA synchronous=FULL; BEGIN; {SCHEMA} PRAGMA application_id={APP}; PRAGMA user_version={VERSION}; COMMIT;"))
    }).map_err(sql);
    let named = made.and_then(|_| std::fs::hard_link(&draft, path)
        .or_else(|e| if path.exists() { Ok(()) } else { std::fs::rename(&draft, path).map_err(|_| e) })
        .map_err(|e| format!("Cannot create the index file: {e}")));
    let _ = std::fs::remove_file(&draft);
    named
}

/// Open for reading, or for writing when `write` is set. What is removed is wiped, since private notes are kept here.
/// The second value says whether the file is new.
pub fn open(output: &Path, config: &Value, write: bool) -> Result<(Connection, bool)> {
    let path = local_path(&config["index"]).map_err(|_| "Choose where the index file is kept")?;
    let inside = key(&output.to_string_lossy()) + std::path::MAIN_SEPARATOR_STR;
    if key(&path.to_string_lossy()).starts_with(&inside) {
        return Err("Keep the index outside the job folder. Job folders can be thrown away.".into());
    }
    let new = !path.is_file();
    if new {
        if !write || path.exists() {
            return Err("There is no index here yet. Build it first.".into());
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("Cannot create the index folder: {e}"))?;
        }
        create(&path)?;
    }
    recognise(&path)?;
    // Even a reader may have to undo a write that was cut short.
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql)?;
    db.busy_timeout(Duration::from_secs(10)).map_err(sql)?;
    db.execute_batch(&format!("PRAGMA synchronous=FULL; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-65536; PRAGMA mmap_size=1073741824; PRAGMA query_only={};", !write)).map_err(sql)?;
    Ok((db, new))
}

pub fn begin(db: &mut Connection, write: bool) -> Result<Transaction<'_>> {
    db.transaction_with_behavior(if write { TransactionBehavior::Immediate } else { TransactionBehavior::Deferred }).map_err(sql)
}

pub fn revision(db: &Connection) -> Result<i64> {
    db.query_row("SELECT revision FROM info", [], |r| r.get(0)).map_err(sql)
}

pub fn one<T: rusqlite::types::FromSql>(db: &Connection, query: &str, with: impl rusqlite::Params) -> Result<Option<T>> {
    db.prepare_cached(query).and_then(|mut s| s.query_row(with, |r| r.get(0)).optional()).map_err(sql)
}

pub fn all<T>(db: &Connection, query: &str, with: impl rusqlite::Params, row: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    db.prepare_cached(query).and_then(|mut s| s.query_map(with, row)?.collect()).map_err(sql)
}

/// Refuse misspelled settings instead of quietly ignoring them.
pub fn only(value: &Value, what: &str, names: &[&str]) -> Result<()> {
    let map = value.as_object().ok_or_else(|| format!("{what} must be a group of settings"))?;
    match map.keys().find(|k| !names.contains(&k.as_str())) {
        Some(k) => Err(format!("{what} has no setting called \"{k}\"")),
        None => Ok(()),
    }
}

/// One name or a list of names.
pub fn texts(value: &Value, what: &str) -> Result<Vec<String>> {
    let one = |v: &Value| v.as_str().map(str::trim).filter(|t| !t.is_empty() && t.chars().count() <= 400).map(str::to_string);
    let list = match value {
        Value::Null => Some(vec![]),
        Value::Array(a) => a.iter().map(one).collect(),
        v => one(v).map(|t| vec![t]),
    };
    list.ok_or_else(|| format!("{what} must be a name or a list of names"))
}

pub fn flag(config: &Value, key: &str) -> Result<bool> {
    match &config[key] {
        Value::Null => Ok(false),
        v => v.as_bool().ok_or_else(|| format!("{key} must be true or false")),
    }
}
