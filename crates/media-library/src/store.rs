//! Opening the library file and the few rules every job shares.
use crate::{local_path, Result};
use rusqlite::{functions::FunctionFlags, Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

/// "LCML", stored in the SQLite header so another program's database is never touched.
const APP: i32 = 0x4C43_4D4C;
const VERSION: i32 = 2;

const SCHEMA: &str = "
CREATE TABLE info(revision INTEGER NOT NULL);
INSERT INTO info VALUES(0);
CREATE TABLE clips(
  id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, key TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
  folder TEXT NOT NULL, kind TEXT NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL, recorded INTEGER NOT NULL,
  seconds REAL, width INTEGER, height INTEGER, fps REAL, video TEXT, audio TEXT, channels INTEGER, sample_rate INTEGER, tracks INTEGER, file TEXT,
  missing INTEGER NOT NULL DEFAULT 0, changed INTEGER NOT NULL DEFAULT 0, problem TEXT,
  rating INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '', words TEXT NOT NULL DEFAULT '',
  sample TEXT NOT NULL, hash TEXT, facts TEXT);
CREATE INDEX clips_sample ON clips(sample);
CREATE INDEX clips_recorded ON clips(recorded);
CREATE TABLE tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL, fold TEXT NOT NULL UNIQUE);
CREATE TABLE clip_tags(clip INTEGER NOT NULL REFERENCES clips ON DELETE CASCADE,
  tag INTEGER NOT NULL REFERENCES tags ON DELETE CASCADE, PRIMARY KEY(clip, tag)) WITHOUT ROWID;
CREATE INDEX clip_tags_tag ON clip_tags(tag, clip);
CREATE TABLE bins(id INTEGER PRIMARY KEY, parent INTEGER NOT NULL, name TEXT NOT NULL, fold TEXT NOT NULL, UNIQUE(parent, fold));
CREATE TABLE clip_bins(bin INTEGER NOT NULL REFERENCES bins ON DELETE CASCADE,
  clip INTEGER NOT NULL REFERENCES clips ON DELETE CASCADE, PRIMARY KEY(bin, clip)) WITHOUT ROWID;
CREATE INDEX clip_bins_clip ON clip_bins(clip);
CREATE TABLE fields(clip INTEGER NOT NULL REFERENCES clips ON DELETE CASCADE, name TEXT NOT NULL, value TEXT NOT NULL,
  PRIMARY KEY(clip, name)) WITHOUT ROWID;
CREATE INDEX fields_name ON fields(name, value);
CREATE TABLE searches(fold TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE distinct_pairs(a INTEGER NOT NULL REFERENCES clips ON DELETE CASCADE,
  b INTEGER NOT NULL REFERENCES clips ON DELETE CASCADE, PRIMARY KEY(a, b)) WITHOUT ROWID;
CREATE TABLE prints(clip INTEGER PRIMARY KEY REFERENCES clips ON DELETE CASCADE, version INTEGER NOT NULL,
  still BLOB NOT NULL, picture BLOB NOT NULL, sound BLOB NOT NULL, problem TEXT, modified INTEGER);
CREATE TABLE looks(a INTEGER NOT NULL REFERENCES prints ON DELETE CASCADE, b INTEGER NOT NULL REFERENCES prints ON DELETE CASCADE,
  problem TEXT, at REAL, gap REAL, PRIMARY KEY(a, b)) WITHOUT ROWID;
CREATE INDEX looks_b ON looks(b);
";

pub fn sql(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "Another job is saving to this library. Try again in a moment.".into(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => "This library file is damaged. Use a backup copy.".into(),
        Some(ErrorCode::DiskFull) => "The disk is full. Nothing from this step was saved.".into(),
        Some(ErrorCode::ReadOnly | ErrorCode::CannotOpen | ErrorCode::PermissionDenied) => "Cannot write to the library file or its folder.".into(),
        _ => format!("Library error: {e}"),
    }
}

pub fn fold(text: &str) -> String {
    text.to_lowercase()
}

/// How a path is compared: Windows ignores case and accepts both slashes. Only true pairs
/// of letters are joined, since Windows keeps names apart that lowercase text would merge.
pub fn key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if !cfg!(windows) { return text.into_owned() }
    text.chars().map(|c| match c {
        '/' => '\\',
        c if c.is_ascii() => c.to_ascii_lowercase(),
        c => {
            let mut low = c.to_lowercase();
            match (low.next(), low.next()) { (Some(l), None) if l.to_uppercase().eq([c]) => l, _ => c }
        }
    }).collect()
}

/// Read the header by hand, so a file that is not ours is never opened by SQLite.
fn recognise(path: &Path) -> Result<()> {
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(100).read_to_end(&mut head)).map_err(|e| format!("Cannot read the library file: {e}"))?;
    if head.is_empty() {
        return Err("This library file is empty, so it was damaged or cut short. Put a backup copy in its place, or delete the empty file to start a new library.".into());
    }
    if head.len() < 100 || !head.starts_with(b"SQLite format 3\0") || head[68..72] != APP.to_be_bytes() {
        return Err("This file is not a Producer media library. Nothing was changed.".into());
    }
    match i32::from_be_bytes(head[60..64].try_into().unwrap()) {
        VERSION => Ok(()),
        1 => Err("This library was made by an early test version of Studio. Scan your folders into a new library file.".into()),
        v if v > VERSION => Err("This library was made by a newer version of Studio. Update Studio to open it.".into()),
        _ => Err("This library file is damaged. Use a backup copy.".into()),
    }
}

/// Build the library beside its place and then name it, so a stopped job never leaves half of one there.
fn create(path: &Path) -> Result<()> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(format!(".new-{}-{:?}", std::process::id(), std::thread::current().id()));
    let draft = PathBuf::from(draft);
    let made = Connection::open(&draft).and_then(|db| {
        db.execute_batch(&format!("PRAGMA synchronous=FULL; BEGIN; {SCHEMA} PRAGMA application_id={APP}; PRAGMA user_version={VERSION}; COMMIT;"))
    }).map_err(sql);
    // A link cannot replace a library another job made meanwhile. Disks without links get a plain rename.
    let named = made.and_then(|_| std::fs::hard_link(&draft, path)
        .or_else(|e| if path.exists() { Ok(()) } else { std::fs::rename(&draft, path).map_err(|_| e) })
        .map_err(|e| format!("Cannot create the library file: {e}")));
    let _ = std::fs::remove_file(&draft);
    named
}

pub fn open(output: &Path, config: &Value, create_new: bool) -> Result<Connection> {
    let path: PathBuf = local_path(&config["library"]).map_err(|_| "Choose where the library file is kept")?;
    if key(&path).starts_with(&(key(output) + if cfg!(windows) { "\\" } else { "/" })) {
        return Err("Keep the library outside the job folder. Job folders can be thrown away.".into());
    }
    if !path.is_file() {
        if !create_new || path.exists() {
            return Err("There is no library here yet. Scan a folder first.".into());
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("Cannot create the library folder: {e}"))?;
        }
        create(&path)?;
    }
    recognise(&path)?;
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql)?;
    setup(&db).map_err(sql)?;
    Ok(db)
}

fn setup(db: &Connection) -> rusqlite::Result<()> {
    db.busy_timeout(Duration::from_secs(10))?;
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-65536;")?;
    db.create_scalar_function("fold", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |c| Ok(fold(&c.get::<String>(0)?)))?;
    db.execute_batch("CREATE TEMP TABLE chosen(id INTEGER PRIMARY KEY)")
}

/// Refuse to write to a damaged library, since a change could make it worse. Fingerprints
/// can fill gigabytes and can be made again, so only a full check reads those.
pub fn sound(db: &mut Connection) -> Result<()> {
    for table in ["info", "clips", "tags", "clip_tags", "bins", "clip_bins", "fields", "searches", "distinct_pairs"] {
        let state: String = db.query_row(&format!("PRAGMA quick_check({table})"), [], |r| r.get(0)).map_err(sql)?;
        if state != "ok" { return Err("This library file is damaged. Use a backup copy.".into()) }
    }
    upgrade(db).map_err(sql)
}

/// Add what a library made by an earlier build lacks, and drop what is no longer used.
fn upgrade(db: &mut Connection) -> rusqlite::Result<()> {
    let has = |db: &Connection, table: &str, column: &str| db.query_row("SELECT count(*) FROM pragma_table_info(?) WHERE name=?", [table, column], |r| r.get::<_, i64>(0)).map(|n| n > 0);
    let old = |db: &Connection| Ok::<_, rusqlite::Error>(!has(db, "clips", "facts")? || has(db, "proofs", "clip")? || has(db, "answers", "a")?);
    if !old(db)? { return Ok(()) }
    let t = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (table, column, kind) in [("clips", "facts", "TEXT"), ("prints", "modified", "INTEGER"), ("looks", "at", "REAL"), ("looks", "gap", "REAL")] {
        if !has(&t, table, column)? { t.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))? }
    }
    if has(&t, "proofs", "clip")? {
        t.execute_batch("UPDATE prints SET modified=(SELECT modified FROM proofs WHERE proofs.clip=prints.clip); DROP TABLE proofs")?;
    }
    t.execute_batch("DROP TABLE IF EXISTS answers; UPDATE info SET revision=revision+1")?;
    t.commit()
}

pub fn begin(db: &mut Connection) -> Result<Transaction<'_>> {
    db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql)
}

pub fn revision(db: &Connection) -> Result<i64> {
    db.query_row("SELECT revision FROM info", [], |r| r.get(0)).map_err(sql)
}

/// Commit, counting the change.
pub fn save(t: Transaction) -> Result<()> {
    t.execute("UPDATE info SET revision=revision+1", []).map_err(sql)?;
    t.commit().map_err(sql)
}

/// Rebuild the searchable text of every clip in `chosen`.
pub fn index_chosen(db: &Connection) -> Result<()> {
    db.execute("UPDATE clips SET words=fold(name||' '||folder||' '||note
        ||' '||ifnull((SELECT group_concat(name,' ') FROM clip_tags JOIN tags ON tags.id=tag WHERE clip=clips.id),'')
        ||' '||ifnull((SELECT group_concat(value,' ') FROM fields WHERE clip=clips.id),''))
        WHERE id IN (SELECT id FROM chosen)", []).map_err(sql)?;
    Ok(())
}

/// Refuse misspelled settings instead of quietly ignoring them.
pub fn only(value: &Value, what: &str, names: &[&str]) -> Result<()> {
    let map = value.as_object().ok_or_else(|| format!("{what} must be a group of settings"))?;
    match map.keys().find(|k| !names.contains(&k.as_str())) {
        Some(k) => Err(format!("{what} has no setting called \"{k}\"")),
        None => Ok(()),
    }
}

pub fn texts(value: &Value, what: &str) -> Result<Vec<String>> {
    let bad = || format!("{what} must be a list of names");
    value.as_array().ok_or_else(bad)?.iter().map(|v| text(v, what).map_err(|_| bad())).collect()
}

pub fn text(value: &Value, what: &str) -> Result<String> {
    let t = value.as_str().map(str::trim).filter(|t| !t.is_empty() && t.chars().count() <= 200 && !t.contains(char::is_control));
    t.map(str::to_owned).ok_or_else(|| format!("{what} needs a name of up to 200 characters"))
}
