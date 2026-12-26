//! Look through footage once and remember what each shot looks like. Only new and changed
//! files are read again, and each finished clip is saved at once, so a stopped job continues.
use crate::{
    model::{Eyes, Model, SIDE},
    media_file, number, rights, round, sample::{self, Plan},
    score::Everyday,
    store::{self, sql, yes, RECORD},
    Result,
};
use media_core::originals::Originals;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, Metadata},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicUsize, Ordering::Relaxed}, Mutex},
    time::{Instant, UNIX_EPOCH},
};

const VIDEO: &[&str] = &["mp4", "mov", "mkv", "avi", "m4v", "webm", "mts", "m2ts", "ts", "mxf", "mpg", "mpeg", "wmv", "flv", "3gp"];
const IMAGE: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "tif", "tiff"];

pub fn modified(m: &Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64)
}

pub fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE.contains(&e.to_ascii_lowercase().as_str()))
}

/// Files kept only in the cloud would download when read, so they are left alone.
fn online_only(m: &Metadata) -> bool {
    #[cfg(windows)]
    return std::os::windows::fs::MetadataExt::file_attributes(m) & 0x0044_1000 != 0;
    #[cfg(not(windows))]
    return { let _ = m; false };
}

type Shots = HashMap<String, Vec<(f64, f64)>>;

/// Results of the shots job, by source file.
fn known_shots(config: &Value) -> Result<Shots> {
    store::paths(config, "shots")?.into_iter().map(|p| {
        let bad = || format!("{} is not a shot list", p.display());
        let v: Value = serde_json::from_slice(&fs::read(media_file(&json!(p))?).map_err(|_| bad())?).map_err(|_| bad())?;
        let source = v["source"].as_str().ok_or_else(bad)?;
        let shots = v["shots"].as_array().ok_or_else(bad)?.iter()
            .map(|s| s["start"].as_f64().zip(s["end"].as_f64()).filter(|s| s.1 > s.0).ok_or_else(bad)).collect::<Result<Vec<_>>>()?;
        if shots.is_empty() || shots.windows(2).any(|w| w[1].0 < w[0].1 - 0.001) {
            return Err(bad());
        }
        Ok((store::key(Path::new(source)), shots))
    }).collect()
}

struct Work {
    path: PathBuf,
    key: String,
    size: i64,
    modified: i64,
    made: String,
}

/// Find the clips, without following links.
fn walk(roots: &[PathBuf], failed: &mut Vec<Value>) -> Vec<(PathBuf, Metadata)> {
    let mut found = Vec::new();
    let mut stack: Vec<(PathBuf, bool)> = roots.iter().rev().map(|p| (p.clone(), true)).collect();
    while let Some((path, asked)) = stack.pop() {
        if path.to_str().is_none() {
            failed.push(json!({"path": path.to_string_lossy(), "reason": "This name has a broken character in it. Rename it first."}));
            continue;
        }
        let Ok(m) = fs::symlink_metadata(&path) else {
            failed.push(json!({"path": path, "reason": "This file or folder cannot be found"}));
            continue;
        };
        if m.is_dir() {
            match fs::read_dir(&path) {
                Ok(list) => {
                    let mut inside: Vec<_> = list.flatten().map(|e| (e.path(), false)).collect();
                    inside.sort_by(|a, b| b.cmp(a));
                    stack.extend(inside);
                }
                Err(e) => failed.push(json!({"path": path, "reason": format!("Cannot open this folder: {e}")})),
            }
            continue;
        }
        let kind = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        if !m.is_file() || !(VIDEO.contains(&kind.as_str()) || IMAGE.contains(&kind.as_str())) {
            if asked {
                failed.push(json!({"path": path, "reason": "This is not a video or picture"}));
            }
        } else if online_only(&m) {
            failed.push(json!({"path": path, "reason": "This file is only online. Download it first."}));
        } else {
            found.push((path, m));
        }
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|f| seen.insert(store::key(&f.0)));
    found
}

fn hash(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let (mut sum, mut buffer) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match f.read(&mut buffer)? {
            0 => return Ok(format!("{:x}", sum.finalize())),
            n => sum.update(&buffer[..n]),
        }
    }
}

/// How much more clearly a quarter has to match than the whole picture. Without it, parts of
/// a picture look like too many things. Of drawings shrunk to a third, 23 of 28 were still
/// found, against 16 with whole pictures only.
const PART: f32 = 1.;

/// The whole picture and, when it is large enough, its four quarters, where small
/// things are easier to see.
fn views(picture: &[u8], side: usize) -> Vec<Vec<u8>> {
    if side == SIDE {
        return vec![picture.to_vec()];
    }
    let at = |x: usize, y: usize, c: usize| picture[(y * side + x) * 3 + c];
    let each = |f: &dyn Fn(usize, usize, usize) -> u8| (0..SIDE * SIDE * 3).map(|i| f(i / 3 % SIDE, i / 3 / SIDE, i % 3)).collect::<Vec<u8>>();
    let half = |x: usize, y: usize, c: usize| {
        let sum: u16 = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|o| at(x * 2 + o.0, y * 2 + o.1, c) as u16).sum();
        ((sum + 2) / 4) as u8
    };
    let mut list = vec![each(&half)];
    for (left, top) in [(0, 0), (SIDE, 0), (0, SIDE), (SIDE, SIDE)] {
        list.push(each(&|x, y, c| at(x + left, y + top, c)));
    }
    list
}

#[derive(PartialEq)]
enum Done {
    Looked(usize, Option<String>),
    Copied,
    Moved,
    Touched,
}

struct Job<'a> {
    db: Mutex<Connection>,
    everyday: Everyday,
    plan: Plan,
    shots: &'a Shots,
}

impl Job<'_> {
    fn clip(&self, work: &Work, eyes: &mut dyn Eyes) -> Result<Done> {
        let sum = hash(&work.path).map_err(|e| format!("Cannot read this file: {e}"))?;
        let known = shots_of(&work.made).is_none();
        // The same footage may already be here under another name.
        let twin = {
            let db = self.db.lock().unwrap();
            let mut s = db.prepare("SELECT id, path, key, made FROM clips WHERE hash=? ORDER BY key<>?").map_err(sql)?;
            let rows = s.query_map(params![sum, work.key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql)?;
            let rows: Vec<(i64, String, String, String)> = rows.collect::<rusqlite::Result<_>>().map_err(sql)?;
            rows.into_iter().find(|r| r.3 == work.made || known && base(&r.3) == base(&work.made))
        };
        if let Some((id, path, key, _)) = twin {
            let mut db = self.db.lock().unwrap();
            let t = store::begin(&mut db)?;
            let own = key == work.key;
            let moved = !own && !Path::new(&path).exists();
            if own || moved {
                t.execute("DELETE FROM clips WHERE key=? AND id<>?", params![work.key, id]).map_err(sql)?;
                t.execute("UPDATE clips SET path=?, key=?, size=?, modified=? WHERE id=?",
                    params![work.path.to_string_lossy(), work.key, work.size, work.modified, id]).map_err(sql)?;
            } else {
                t.execute("INSERT OR REPLACE INTO clips(path,key,size,modified,hash,made,count,frames) SELECT ?,?,?,?,hash,made,count,frames FROM clips WHERE id=?",
                    params![work.path.to_string_lossy(), work.key, work.size, work.modified, id]).map_err(sql)?;
            }
            if moved {
                // Permission set on the file itself goes with it.
                t.execute("INSERT OR IGNORE INTO rights SELECT ?,?,allowed,note FROM rights WHERE key=?", params![work.key, work.path.to_string_lossy(), key]).map_err(sql)?;
                t.execute("DELETE FROM rights WHERE key=?", [&key]).map_err(sql)?;
                t.execute("UPDATE OR IGNORE refused SET rule=? WHERE rule=?", [&work.key, &key]).map_err(sql)?;
                t.execute("DELETE FROM refused WHERE rule=?", [&key]).map_err(sql)?;
            }
            rights::remember(&t, &work.key, &sum)?;
            t.commit().map_err(sql)?;
            return Ok(if own { Done::Touched } else if moved { Done::Moved } else { Done::Copied });
        }
        let mut vectors = Vec::new();
        let shots = self.shots.get(&work.key).map(|s| s.as_slice());
        let (mut frames, missing) = sample::clip(&work.path, &self.plan, shots, &mut |picture| {
            vectors.push(views(picture, self.plan.side()).iter().map(|v| eyes.look(v)).collect::<Result<Vec<_>>>()?);
            Ok(())
        })?;
        let count: usize = vectors.iter().map(Vec::len).sum();
        let mut blob = Vec::with_capacity(count * RECORD);
        for (frame, views) in frames.iter_mut().zip(&vectors) {
            for (i, vector) in views.iter().enumerate() {
                (frame.usual, frame.spread) = self.everyday.answer(vector);
                if i > 0 {
                    frame.usual += PART * frame.spread;
                }
                store::pack(&mut blob, frame, vector);
            }
        }
        let now = fs::metadata(&work.path).map_err(|e| e.to_string())?;
        if (now.len() as i64, modified(&now)) != (work.size, work.modified) {
            return Err("This file changed while it was being read. Run this job again.".into());
        }
        let mut db = self.db.lock().unwrap();
        let t = store::begin(&mut db)?;
        t.execute("INSERT OR REPLACE INTO clips(path,key,size,modified,hash,made,count,frames) VALUES(?,?,?,?,?,?,?,?)",
            params![work.path.to_string_lossy(), work.key, work.size, work.modified, sum, work.made, count as i64, blob]).map_err(sql)?;
        rights::remember(&t, &work.key, &sum)?;
        t.commit().map_err(sql)?;
        Ok(Done::Looked(count, missing))
    }
}

/// Replace what this open file holds.
fn rewrite(mut file: &File, text: &str) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(text.as_bytes())?;
    file.set_len(text.len() as u64)
}

/// What a clip was made with is "model|plan|shots". The shots part is empty when Studio found them itself.
fn base(made: &str) -> &str {
    made.rsplit_once('|').map_or(made, |m| m.0)
}
fn shots_of(made: &str) -> Option<&str> {
    made.rsplit_once('|').map(|m| m.1).filter(|s| !s.is_empty())
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    run(output, config, &|c| Ok(Box::new(crate::model::Clip::new(c)?)))
}

pub type Open = dyn Fn(&Value) -> Result<Box<dyn Model>>;

pub fn run(output: &Path, config: &Value, open: &Open) -> Result<Value> {
    let begun = Instant::now();
    store::only(config, &["index", "paths", "shots", "detail", "small_things", "check_every", "every", "workers", "model_folder", "forget_missing"])?;
    let roots = store::paths(config, "paths")?;
    if roots.is_empty() {
        return Err("Choose files or folders to look through".into());
    }
    let quick = match config["detail"].as_str() {
        Some("quick") => true,
        Some("normal") => false,
        None if config["detail"].is_null() => false,
        _ => return Err("detail must be quick or normal".into()),
    };
    let parts = yes(config, "small_things", !quick)?;
    let plan = Plan { check: number(config, "check_every", 0.5, 0.04, 10.)?, every: number(config, "every", 4., 0.1, 600.)?, quick, parts };
    let workers = number(config, "workers", 2., 1., 16.)? as usize;
    let forget = yes(config, "forget_missing", false)?;
    let shots = known_shots(config)?;
    let mut db = store::open(output, config, true, &roots)?;
    let model = open(config)?;
    // Kept open, and nobody else can write in it or replace it until the job ends.
    let mut notes = File::options();
    notes.write(true).create_new(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut notes, 1);
    let notes = notes.open(output.join("progress.json")).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => "This job folder already holds a progress file. Use a new one.".into(),
        _ => format!("Cannot write to the job folder: {e}"),
    })?;
    let made = format!("{}|{}/{}/{}/{}", crate::score::name(model.as_ref()), plan.check, plan.every, if quick { "quick" } else { "normal" }, parts);

    let mut failed = Vec::new();
    let found = walk(&roots, &mut failed);
    let mut work = Vec::new();
    {
        let mut s = db.prepare("SELECT made FROM clips WHERE key=? AND size=? AND modified=?").map_err(sql)?;
        for (path, m) in &found {
            let key = store::key(path);
            let list = shots.get(&key).map(|s| format!("{:.12x}", Sha256::digest(format!("{s:?}")))).unwrap_or_default();
            let w = Work { path: path.clone(), key, size: m.len() as i64, modified: modified(m), made: format!("{made}|{list}") };
            let old: Option<String> = s.query_row(params![w.key, w.size, w.modified], |r| r.get(0)).optional().map_err(sql)?;
            if !old.is_some_and(|o| o == w.made || list.is_empty() && base(&o) == made) {
                work.push(w);
            }
        }
    }
    let originals_opened = work.len() + shots.len();
    let originals = Originals::of(work.iter().map(|w| w.path.clone()).chain(store::paths(config, "shots")?));
    let everyday = if work.is_empty() { Everyday::default() } else { Everyday::load(&mut db, model.as_ref())? };
    let job = Job { db: Mutex::new(db), everyday, plan, shots: &shots };
    let (next, finished) = (AtomicUsize::new(0), Mutex::new((Vec::new(), 0usize)));
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers.min(work.len())).map(|_| scope.spawn(|| -> Result<()> {
            // A few long files share out the workers that would have nothing to do.
            let mut eyes = model.eyes((workers / work.len()).max(1))?;
            while let Some(w) = work.get(next.fetch_add(1, Relaxed)) {
                let done = job.clip(w, eyes.as_mut());
                let mut list = finished.lock().unwrap();
                list.1 += matches!(done, Ok(Done::Looked(..))) as usize;
                list.0.push((w.path.clone(), done));
                let progress = json!({"done": list.0.len(), "total": work.len(), "clip": w.path, "seconds": round(begun.elapsed().as_secs_f64())});
                let _ = rewrite(&notes, &progress.to_string());
            }
            Ok(())
        })).collect();
        // Wait for them all before reporting the first problem.
        let ends: Vec<_> = threads.into_iter().map(|t| t.join().map_err(|_| "Indexing stopped unexpectedly".to_string())?).collect();
        ends.into_iter().collect::<Result<()>>()
    })?;
    let (done, looked) = finished.into_inner().unwrap();
    let count = |kind: Done| done.iter().filter(|d| d.1.as_ref().ok() == Some(&kind)).count();
    let frames: usize = done.iter().map(|d| if let Ok(Done::Looked(n, _)) = d.1 { n } else { 0 }).sum();
    let mut incomplete = Vec::new();
    for (path, d) in &done {
        match d {
            Err(reason) => failed.push(json!({"path": path, "reason": reason})),
            Ok(Done::Looked(_, Some(reason))) => incomplete.push(json!({"path": path, "reason": reason})),
            _ => {}
        }
    }
    let db = job.db.into_inner().unwrap();
    let mut forgotten = 0;
    if forget {
        let rows: Vec<(i64, String, String)> = db.prepare("SELECT id,path,key FROM clips").and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect()).map_err(sql)?;
        // Only inside folders that are really there: an unplugged drive is not a deleted clip.
        let here: Vec<String> = roots.iter().filter(|r| r.is_dir()).map(|r| store::key(r)).collect();
        for (id, path, key) in rows {
            if here.iter().any(|h| store::holds(h, &key)) && !Path::new(&path).exists() {
                forgotten += db.execute("DELETE FROM clips WHERE id=?", [id]).map_err(sql)?;
            }
        }
    }
    let (clips, total): (i64, i64) = db.query_row("SELECT count(*), ifnull(sum(count),0) FROM clips", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?;
    let bytes = fs::metadata(db.path().unwrap_or_default()).map(|m| m.len()).unwrap_or(0);
    let mut result = json!({"preset": "find-index", "index": config["index"], "found": found.len(), "unchanged": found.len() - work.len(),
        "looked_at": looked, "copied": count(Done::Copied), "moved": count(Done::Moved), "touched": count(Done::Touched), "forgotten": forgotten,
        "failed": failed, "incomplete": incomplete, "new_pictures": frames, "clips": clips, "pictures": total, "index_bytes": bytes,
        "originals_opened": originals_opened});
    originals.record(&mut result);
    result["seconds"] = json!(round(begun.elapsed().as_secs_f64()));
    Ok(result)
}
