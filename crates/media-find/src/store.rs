//! The index: one SQLite row per clip, holding its sampled frames.
//!
//! An index is a folder that this program makes, and its database has a random name inside. SQLite
//! changes and deletes files named like its database plus "-journal", "-wal" or "-shm", so nobody
//! else's file can have such a name, now or while a job runs.
use crate::{local_path, model::WIDTH, Result};
use media_core::locate;
use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

/// "LCVF", stored in the SQLite header.
const APP: i32 = 0x4C43_5646;
const VERSION: i32 = 2;
const LOCK: &str = "making this index";

const SCHEMA: &str = "
CREATE TABLE clips(
  id INTEGER PRIMARY KEY, path TEXT NOT NULL, key TEXT NOT NULL UNIQUE, size INTEGER NOT NULL, modified INTEGER NOT NULL,
  hash TEXT NOT NULL, made TEXT NOT NULL, count INTEGER NOT NULL, frames BLOB NOT NULL);
CREATE INDEX clips_hash ON clips(hash);
CREATE TABLE rights(key TEXT PRIMARY KEY, path TEXT NOT NULL, allowed INTEGER NOT NULL, note TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE refused(hash TEXT NOT NULL, rule TEXT NOT NULL, PRIMARY KEY(hash, rule)) WITHOUT ROWID;
CREATE TABLE everyday(name TEXT PRIMARY KEY, vectors BLOB NOT NULL) WITHOUT ROWID;
";

pub fn sql(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "Another job is saving to this index. Try again in a moment.".into(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => "This index file is damaged. Make a new one.".into(),
        Some(ErrorCode::DiskFull) => "The disk is full. Clips finished before this one are saved.".into(),
        Some(ErrorCode::ReadOnly | ErrorCode::CannotOpen | ErrorCode::PermissionDenied) => "Cannot write to the index folder.".into(),
        _ => format!("Index error: {e}"),
    }
}

/// How a path is compared. Windows ignores case, and there are many ways to write one path:
/// either slash, doubled slashes, "." steps, and dots or spaces after a name.
pub fn key(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text: String = path.components().collect::<PathBuf>().to_string_lossy().into_owned();
    let text = if cfg!(windows) { text.to_lowercase() } else { text };
    text.trim_end_matches(std::path::MAIN_SEPARATOR).to_owned()
}

/// The path itself or anything inside it.
pub fn holds(folder: &str, file: &str) -> bool {
    let folder = folder.trim_end_matches(std::path::MAIN_SEPARATOR);
    file.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with(std::path::MAIN_SEPARATOR))
}

/// The database in an index folder: 32 random letters and digits, then ".db". Its first bytes are
/// read by hand, so that SQLite never opens one of another program.
fn database(folder: &Path) -> Result<Option<PathBuf>> {
    let named = |p: &Path| p.extension().is_some_and(|e| e == "db")
        && p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let head = |p: &Path| {
        let mut head = vec![];
        std::fs::File::open(p)?.take(72).read_to_end(&mut head).map(|_| head)
    };
    let list = std::fs::read_dir(folder).map_err(|e| format!("Cannot open the index folder: {e}"))?;
    let mut found = vec![];
    for path in list.flatten().map(|e| e.path()).filter(|p| named(p)) {
        // Another program can have it open for a moment. That must never look like no index at all.
        let mut read = head(&path);
        for _ in 0..50 {
            if read.is_ok() { break }
            std::thread::sleep(Duration::from_millis(100));
            read = head(&path);
        }
        let head = read.map_err(|e| format!("The index cannot be read right now. Try again in a moment. {e}"))?;
        if head.starts_with(b"SQLite format 3\0") && head.get(68..) == Some(&APP.to_be_bytes()) {
            found.push(path);
        }
    }
    if found.len() > 1 {
        return Err("This index folder holds more than one index. Nothing was changed. Keep one, or choose another folder.".into());
    }
    Ok(found.pop())
}

/// Only for one job at a time: whoever gets here first makes the index, and the rest find it.
fn make(folder: &Path) -> Result<PathBuf> {
    let fail = |e: std::io::Error| format!("Cannot create the index: {e}");
    std::fs::create_dir_all(folder).map_err(fail)?;
    let ours = |name: &std::ffi::OsStr| name == LOCK || Path::new(name).extension().is_some_and(|e| e == "unfinished");
    let others = std::fs::read_dir(folder).map_err(fail)?.flatten().any(|e| !ours(&e.file_name()));
    // In this order: another job can finish making the index between the two.
    if others && database(folder)?.is_none() {
        return Err("There are other files in this folder, and it is not a visual search index. Nothing was changed. Choose a new or empty folder.".into());
    }
    // Windows and Linux let go of the lock when a job is stopped by force.
    let lock = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(folder.join(LOCK)).map_err(fail)?;
    lock.lock().map_err(fail)?;
    if let Some(path) = database(folder)? {
        return Ok(path);
    }
    let empty = || -> rusqlite::Result<(Vec<u8>, String)> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(&format!("PRAGMA page_size=16384; BEGIN; {SCHEMA} PRAGMA application_id={APP}; PRAGMA user_version={VERSION}; COMMIT;"))?;
        Ok((db.serialize("main")?.to_vec(), db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?))
    };
    let (bytes, name) = empty().map_err(sql)?;
    let (part, path) = (folder.join(&name).with_extension("unfinished"), folder.join(&name).with_extension("db"));
    std::fs::File::create_new(&part).and_then(|mut f| f.write_all(&bytes).and_then(|_| f.sync_all())).map_err(fail)?;
    std::fs::rename(&part, &path).map_err(fail)?;
    Ok(path)
}

/// Open the index for a job. `footage` is what the job was asked about, which the index may not know yet.
pub fn open(output: &Path, config: &Value, create: bool, footage: &[PathBuf]) -> Result<Connection> {
    apart(output, footage)?;
    let folder: PathBuf = local_path(&config["index"]).map_err(|_| "Choose where the visual search index is kept")?;
    if holds(&key(output), &key(&folder)) || holds(&key(&folder), &key(output)) {
        return Err("Keep the index and the job folder apart. Job folders can be thrown away.".into());
    }
    if folder.is_file() {
        return Err("This is a file, not a visual search index. An index is a folder now, and one from an early test version has to be made again. Nothing was changed.".into());
    }
    let path = match if folder.exists() { database(&folder)? } else { None } {
        Some(path) => path,
        None if create => make(&folder)?,
        None => return Err("There is no visual search index here yet. Index some footage first.".into()),
    };
    let connect = || Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql);
    let mut db = connect()?;
    // SQLite settles for reading only while a virus scanner or a backup has the file open.
    for _ in 0..50 {
        if !db.is_readonly("main").map_err(sql)? { break }
        std::thread::sleep(Duration::from_millis(100));
        db = connect()?;
    }
    db.busy_timeout(Duration::from_secs(10)).map_err(sql)?;
    // Memory mapping saves copying the whole index through SQLite's own cache.
    // Emptying the journal after each save, not deleting it, gives other programs less to get in the way of.
    db.execute_batch("PRAGMA journal_mode=TRUNCATE; PRAGMA synchronous=FULL; PRAGMA mmap_size=4294967296;").map_err(sql)?;
    match db.pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0)).map_err(sql)? {
        VERSION => {}
        v if v > VERSION => return Err("This index was made by a newer version of Studio. Update Studio to open it.".into()),
        _ => return Err("This index was made by an early test version. Make a new one.".into()),
    }
    let clips: HashSet<PathBuf> = db.prepare("SELECT path FROM clips").and_then(|mut s| {
        s.query_map([], |r| Ok(Path::new(r.get_ref(0)?.as_str()?).parent().unwrap_or(Path::new("")).to_path_buf()))?.collect()
    }).map_err(sql)?;
    apart(output, &clips)?;
    Ok(db)
}

/// Start saving.
pub fn begin(db: &mut Connection) -> Result<Transaction<'_>> {
    db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql)
}

/// A job folder must not be in a folder of footage or around one, or job files would end up with
/// the clips. A file counts for the folder it is in.
fn apart<'a>(output: &Path, footage: impl IntoIterator<Item = &'a PathBuf>) -> Result<()> {
    let output = locate(output)?;
    for path in footage {
        let folder = if path.is_file() { path.parent().unwrap_or(path) } else { path };
        // A folder that is gone, or on a drive that is not plugged in, has nothing to protect now.
        if std::fs::canonicalize(folder).is_ok_and(|real| output.starts_with(&real) || real.starts_with(&output)) {
            return Err(format!("The job folder must be apart from the footage in {}. Choose another folder, so that nothing is written between your clips.", folder.display()));
        }
    }
    Ok(())
}

/// Refuse misspelled settings instead of quietly ignoring them.
pub fn only(config: &Value, names: &[&str]) -> Result<()> {
    let map = config.as_object().ok_or("Settings must be a group of named values")?;
    match map.keys().find(|k| !names.contains(&k.as_str())) {
        Some(k) => Err(format!("There is no setting called \"{k}\"")),
        None => Ok(()),
    }
}

pub fn yes(config: &Value, name: &str, default: bool) -> Result<bool> {
    match &config[name] {
        Value::Null => Ok(default),
        v => v.as_bool().ok_or_else(|| format!("{name} must be true or false")),
    }
}

/// A list of paths, or nothing.
pub fn paths(config: &Value, name: &str) -> Result<Vec<PathBuf>> {
    match &config[name] {
        Value::Null => Ok(vec![]),
        Value::Array(list) => list.iter().map(local_path).collect(),
        _ => Err(format!("{name} must be a list of files or folders")),
    }
}

/// One sampled picture. `start` and `end` are the shot it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub time: f64,
    pub number: u64,
    pub start: f64,
    pub end: f64,
    /// How this picture answers everyday descriptions in general. See `score`.
    pub usual: f32,
    pub spread: f32,
}

const HEAD: usize = 52;
/// Bytes for one frame: where it is, then one byte for each number of its vector.
pub const RECORD: usize = HEAD + WIDTH;

pub fn pack(out: &mut Vec<u8>, frame: &Frame, vector: &[f32]) {
    // One number is always several times larger than the rest. Kept apart, it no longer
    // forces a coarse step on the others, and one byte each loses almost nothing.
    let big = (0..vector.len()).max_by(|a, b| vector[*a].abs().total_cmp(&vector[*b].abs())).unwrap();
    let step = vector.iter().enumerate().filter(|v| v.0 != big).fold(1e-9f32, |m, v| m.max(v.1.abs())) / 127.;
    out.extend(frame.time.to_le_bytes());
    out.extend(frame.number.to_le_bytes());
    out.extend(frame.start.to_le_bytes());
    out.extend(frame.end.to_le_bytes());
    for v in [frame.usual, frame.spread, step, vector[big]] {
        out.extend(v.to_le_bytes());
    }
    out.extend((big as u32).to_le_bytes());
    out.extend(vector.iter().enumerate().map(|(i, v)| if i == big { 0 } else { (v / step).round() as i8 as u8 }));
}

fn four(record: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(record[at..at + 4].try_into().unwrap())
}

pub fn head(record: &[u8]) -> Frame {
    let eight = |at: usize| record[at..at + 8].try_into().unwrap();
    Frame {
        time: f64::from_le_bytes(eight(0)),
        number: u64::from_le_bytes(eight(8)),
        start: f64::from_le_bytes(eight(16)),
        end: f64::from_le_bytes(eight(24)),
        usual: four(record, 32),
        spread: four(record, 36),
    }
}

/// A description's vector in whole numbers, which compare several times faster.
pub struct Wanted {
    exact: Vec<f32>,
    whole: [i16; WIDTH],
    step: f32,
}

impl Wanted {
    pub fn new(vector: Vec<f32>) -> Self {
        let step = vector.iter().fold(1e-9f32, |m, v| m.max(v.abs())) / 16000.;
        let mut whole = [0; WIDTH];
        whole.iter_mut().zip(&vector).for_each(|(w, v)| *w = (v / step).round() as i16);
        Self { exact: vector, whole, step }
    }

    /// How alike a description and a stored picture are, from -1 to 1.
    pub fn likeness(&self, record: &[u8]) -> f32 {
        let big = u32::from_le_bytes(record[48..52].try_into().unwrap()) as usize % WIDTH;
        // 512 products of at most 127 by 16000 stay inside 32 bits.
        let sum: i32 = record[HEAD..RECORD].iter().zip(&self.whole).map(|(a, b)| (*a as i8 as i16 as i32) * *b as i32).sum();
        sum as f32 * self.step * four(record, 40) + four(record, 44) * self.exact[big]
    }
}
