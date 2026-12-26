//! Files that are not ours stay as they are, and what a job says about the originals is checked.
mod common;
use common::*;
use media_find::{index, model::{Eyes, Model, Reader}, search, suggest};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Arc, time::Instant};

fn beside(index: &Path, end: &str) -> PathBuf {
    let mut name = index.as_os_str().to_owned();
    name.push(end);
    name.into()
}

type Act = Arc<dyn Fn(&str) + Send + Sync>;
/// A model that does something to the disk at each step of its work.
struct Meddler(Act);
struct Hands(Act, Box<dyn Eyes>);
struct Tongue(Act, Box<dyn Reader>);
impl Eyes for Hands {
    fn look(&mut self, picture: &[u8]) -> Result<Vec<f32>, String> {
        (self.0)("look");
        self.1.look(picture)
    }
}
impl Reader for Tongue {
    fn read(&mut self, text: &str) -> Result<Vec<f32>, String> {
        (self.0)("read");
        self.1.read(text)
    }
}
impl Model for Meddler {
    fn identity(&self) -> &str { "colors" }
    fn eyes(&self, n: usize) -> Result<Box<dyn Eyes>, String> {
        (self.0)("eyes");
        Ok(Box::new(Hands(self.0.clone(), Colors("colors").eyes(n)?)))
    }
    fn reader(&self) -> Result<Box<dyn Reader>, String> {
        (self.0)("reader");
        Ok(Box::new(Tongue(self.0.clone(), Colors("colors").reader()?)))
    }
}
fn run_while(b: &Bench, preset: &str, out: &Path, act: impl Fn(&str) + Send + Sync + 'static) -> Result<Value, String> {
    let act: Act = Arc::new(act);
    fs::create_dir_all(out).unwrap();
    let open = move |_: &Value| { act("open"); Ok(Box::new(Meddler(act.clone())) as Box<dyn Model>) };
    match preset {
        "find-search" => search::run(out, &json!({"index": b.index, "query": "red"}), &open),
        "find-suggest" => suggest::run(out, &json!({"index": b.index, "lines": [{"text": "red barn", "start": 0, "end": 1}]}), &open),
        _ => index::run(out, &json!({"index": b.index, "paths": [b.dir.path().join("footage")], "workers": 1}), &open),
    }
}
fn index_while(b: &Bench, out: &Path, act: impl Fn() + Send + Sync + 'static) -> Result<Value, String> {
    run_while(b, "find-index", out, move |step| if step == "look" { act() })
}

/// Named as SQLite would name its own files if the index were its database.
#[test]
fn files_beside_the_index_are_kept_whenever_they_appear_and_do_not_stop_a_job() {
    let mut tried = 0;
    for preset in ["find-index", "find-search", "find-suggest"] {
        for moment in ["before", "open", "reader", "read", "eyes", "look"] {
            let b = Bench::new();
            picture(&b.footage("a.png"), "red");
            // The first job makes the index, and the rest have something new to look at.
            if preset != "find-index" || moment == "before" { look(&b); }
            if moment == "before" { picture(&b.footage("b.png"), "0xe00000") }
            let mine: Vec<(PathBuf, Vec<u8>)> = ["-journal", "-wal", "-shm"].into_iter().zip([b"my own notes".to_vec(), vec![0; 4096], vec![]])
                .map(|(end, bytes)| (beside(&b.index, end), bytes)).collect();
            let put = { let mine = mine.clone(); move || mine.iter().for_each(|(f, bytes)| fs::write(f, bytes).unwrap()) };
            if moment == "before" { put() }
            let r = run_while(&b, preset, &b.out(), move |step| if step == moment { put() });
            if !mine[0].0.exists() { continue }
            tried += 1;
            assert!(r.is_ok(), "{preset} at {moment}: {r:?}");
            for (file, bytes) in &mine { assert_eq!(fs::read(file).ok().as_ref(), Some(bytes), "{preset} at {moment}: {}", file.display()) }
        }
    }
    assert!(tried >= 11, "only {tried} moments were reached");
}

/// Whatever a person already has at the place chosen for the index.
#[test]
fn a_place_that_is_taken_is_refused_and_left_as_it_was() {
    let b = Bench::new();
    let at = |name: &str| b.dir.path().join(name);
    // An early index was a file, and other programs also name databases with 32 letters.
    b.rights(json!({}));
    fs::copy(database(&b.index), at("early.lcvisual")).unwrap();
    for name in ["words", "photos", "other"] { fs::create_dir(at(name)).unwrap() }
    fs::write(at("words/letter.txt"), "dear").unwrap();
    fs::write(at("photos/index.db"), "SQLite format 3").unwrap();
    let theirs = at("other/0123456789abcdef0123456789abcdef.db");
    Connection::open(&theirs).unwrap().execute_batch("CREATE TABLE t(x)").unwrap();
    fs::write(beside(&theirs, "-journal"), "not a journal").unwrap();
    let files = || -> Vec<(PathBuf, Vec<u8>)> { ["", "words", "photos", "other"].iter().flat_map(|d| fs::read_dir(at(d)).unwrap().map(|e| e.unwrap().path()))
        .filter(|p| p.is_file()).map(|p| (p.clone(), fs::read(p).unwrap())).collect() };
    let before = files();
    for (place, why) in [("early.lcvisual", "made again"), ("words", "other files"), ("photos", "other files"), ("other", "other files")] {
        let r = program("find-rights", &b.out(), &json!({"index": at(place), "refuse": [b.footage("x.mp4")]}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains(why)), "{place}: {r}");
        assert!(files() == before, "{place}");
    }
    // An empty folder is fine, and so is one where making an index was cut short.
    fs::create_dir(at("empty")).unwrap();
    fs::create_dir(at("cut short")).unwrap();
    fs::write(at("cut short/ab.unfinished"), "SQLite").unwrap();
    for place in ["empty", "cut short"] {
        assert_eq!(program("find-rights", &b.out(), &json!({"index": at(place), "refuse": [b.footage("x.mp4")]}))["changed"], 1, "{place}");
    }
}

/// As a virus scanner or a backup does.
#[cfg(windows)]
#[test]
fn a_program_that_reads_the_index_for_a_moment_does_not_stop_a_job() {
    let b = Bench::new();
    b.rights(json!({}));
    let db = database(&b.index);
    // Others may read it, or not even that.
    for (i, share) in [1, 0].into_iter().enumerate() {
        let hold = || {
            let mut how = fs::File::options();
            std::os::windows::fs::OpenOptionsExt::share_mode(how.read(true), share);
            how.open(&db).unwrap()
        };
        let held = hold();
        std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(2)); drop(held) });
        assert_eq!(b.rights(json!({"refuse": [b.footage(&format!("{i}.mp4"))]}))["changed"], 1);
        // For much longer: the job stops, and never takes the index for a missing one.
        let held = hold();
        let r = b.fake("find-index", json!({"paths": "footage"}));
        let said = program("find-rights", &b.out(), &json!({"index": b.index, "refuse": [b.footage("y.mp4")]}))["error"].to_string();
        assert!(said.contains(if share == 1 { "Cannot write" } else { "cannot be read right now" }), "{said} {r:?}");
        drop(held);
        assert_eq!(database(&b.index), db);
        assert_eq!(b.rights(json!({}))["rules"].as_array().unwrap().len(), i + 1);
    }
}

/// Stopped at any moment, while saving or not: the next job goes on from what was saved.
#[test]
fn an_index_survives_jobs_that_are_stopped_by_force() {
    let b = Bench::new();
    let start = |i: u32| {
        // A long note makes saving take a good part of the time.
        let config = json!({"index": b.index, "refuse": (0..200).map(|n| b.footage(&format!("{i}-{n}.mp4"))).collect::<Vec<_>>(), "note": "x".repeat(500)});
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-find")).arg("find-rights").arg(b.out()).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
        child
    };
    let begun = Instant::now();
    start(999).wait().unwrap();
    let usual = begun.elapsed();
    let (mut killed, mut journals) = (0, 0);
    for i in 0..30 {
        let mut child = start(i);
        std::thread::sleep(usual * (i + 1) / 30);
        killed += child.try_wait().unwrap().is_none() as u32;
        let _ = child.kill();
        child.wait().unwrap();
        journals += fs::metadata(beside(&database(&b.index), "-journal")).is_ok_and(|m| m.len() > 0) as u32;
        let rules = b.rights(json!({}))["rules"].as_array().unwrap().len();
        assert_eq!(rules % 200, 0, "round {i}: half of a job was saved");
    }
    println!("{killed} of 30 jobs were stopped, {journals} while saving");
    assert!(killed > 5);
    let ok: String = Connection::open(database(&b.index)).unwrap().query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(ok, "ok");
}

/// What a job that was stopped while saving leaves behind. The index must be whole again.
#[test]
fn a_real_journal_still_repairs_the_index() {
    let b = Bench::new();
    picture(&b.footage("a.png"), "red");
    look(&b);
    let other = b.dir.path().join("copy.lcvisual");
    fs::create_dir(&other).unwrap();
    let (real, copy) = (database(&b.index), other.join(database(&b.index).file_name().unwrap()));
    let journal = beside(&real, "-journal");
    let db = Connection::open(&real).unwrap();
    db.execute_batch("PRAGMA cache_size=1; PRAGMA cache_spill=1; BEGIN IMMEDIATE; UPDATE clips SET path='x'; DELETE FROM everyday;").unwrap();
    db.execute_batch("INSERT INTO rights SELECT 'k'||value, hex(zeroblob(9000)), 0, '' FROM (WITH RECURSIVE n(value) AS (SELECT 1 UNION ALL SELECT value+1 FROM n WHERE value<60) SELECT value FROM n);").unwrap();
    assert!(journal.exists());
    fs::copy(&real, &copy).unwrap();
    fs::copy(&journal, beside(&copy, "-journal")).unwrap();
    drop(db);
    let half = fs::read(&copy).unwrap();
    let r = program("find-rights", &b.out(), &json!({"index": other}));
    assert_eq!((&r["error"], &r["rules"]), (&json!(null), &json!([])), "{r}");
    assert!(fs::read(&copy).unwrap() != half && !beside(&copy, "-journal").exists(), "control: there was nothing to repair");
    let db = Connection::open(&copy).unwrap();
    assert_eq!(db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
    assert!(db.query_row("SELECT path FROM clips", [], |r| r.get::<_, String>(0)).unwrap().ends_with("a.png"));

    // Before the journal is safely on the disk its mark is still zeros. SQLite ignores it then.
    let db = Connection::open(&real).unwrap();
    db.execute_batch("BEGIN IMMEDIATE; UPDATE clips SET path='x';").unwrap();
    let early = fs::read(&journal).unwrap();
    assert!(early[..12] == [0; 12]);
    db.execute_batch("ROLLBACK").unwrap();
    drop(db);
    fs::write(&journal, early).unwrap();
    assert_eq!(b.rights(json!({"refuse": [b.footage("a.png")]}))["changed"], 1);
    assert_eq!(b.fake("find-search", json!({"query": "red"})).unwrap()["moments"].as_array().unwrap().len(), 1);
}

#[test]
fn a_job_says_when_an_original_changed() {
    let b = Bench::new();
    for (name, color) in [("a.png", "red"), ("b.png", "blue")] { picture(&b.footage(name), color) }
    let still = look(&b);
    assert_eq!((&still["original_preserved"], &still["originals_opened"]), (&json!(true), &json!(2)), "{still}");
    assert!(still["original_checked"].as_str().unwrap().contains("64 KB"));
    let changed = |act: fn(&Path)| {
        for (name, color) in [("a.png", "green"), ("b.png", "red")] { picture(&b.footage(name), color) }
        fs::OpenOptions::new().append(true).open(b.footage("a.png")).and_then(|mut f| std::io::Write::write_all(&mut f, &[b.out().as_os_str().len() as u8; 9])).unwrap();
        let file = b.footage("b.png");
        index_while(&b, &b.out(), move || act(&file)).unwrap()
    };
    let edited = changed(|f| fs::write(f, "edited by somebody").unwrap());
    assert_eq!(edited["original_preserved"], false, "{edited}");
    let gone = changed(|f| { let _ = fs::remove_file(f); });
    assert_eq!(gone["original_preserved"], false, "{gone}");
}

#[test]
fn job_folders_must_be_apart_from_footage() {
    let b = Bench::new();
    fs::create_dir_all(b.footage("day 1")).unwrap();
    picture(&b.footage("day 1/a.png"), "red");
    let (footage, day) = (b.dir.path().join("footage"), b.footage("day 1"));
    let count = |f: &Path| fs::read_dir(f).unwrap().count();
    let refused = |preset: &str, out: &Path, config: Value| {
        let r = program(preset, out, &config);
        assert!(r["error"].as_str().is_some_and(|e| e.starts_with("The job folder")), "{preset} in {}: {r}", out.display());
        assert_eq!((count(&footage), count(&day)), (1, 1), "{preset} wrote between the clips");
    };
    let shouted = PathBuf::from(footage.to_str().unwrap().to_uppercase());
    // Before anything is indexed, only the job's own settings tell where the footage is.
    for out in [&footage, &day] {
        for change in ["allow", "refuse", "clear"] {
            refused("find-rights", out, json!({"index": b.index, change: [footage]}));
            refused("find-rights", out, json!({"index": b.index, change: [b.footage("day 1/a.png")]}));
        }
    }
    for (out, paths) in [(&footage, json!([footage])), (&day, json!([footage])), (&day, json!([b.footage("day 1/a.png")])),
        (&footage, json!([b.footage("day 1/a.png")])), (&footage, json!([b.dir.path().join("footage/./")]))] {
        refused("find-index", out, json!({"index": b.index, "paths": paths}));
    }
    if cfg!(windows) { refused("find-index", &shouted, json!({"index": b.index, "paths": [footage]})) }
    assert!(!b.index.exists());
    look(&b);
    for out in [&footage, &day] { refused("find-rights", out, json!({"index": b.index, "refuse": [day]})) }
    assert_eq!(b.rights(json!({}))["rules"], json!([]), "a refused job still changed something");
    for (preset, config) in [("find-search", json!({"query": "red"})), ("find-suggest", json!({"lines": [{"text": "red barn", "start": 0, "end": 1}]}))] {
        let mut config = config;
        config["index"] = json!(b.index);
        let open = |_: &Value| Ok(Box::new(Colors("colors")) as Box<dyn Model>);
        let e = if preset == "find-search" { media_find::search::run(&day, &config, &open) } else { media_find::suggest::run(&day, &config, &open) };
        assert!(e.unwrap_err().starts_with("The job folder"));
    }
    // A new folder between the clips. It is made before a job can look at it, so it stays, but empty.
    for (i, (preset, more)) in [("find-index", json!({"paths": [b.footage("day 1/a.png")]})), ("find-rights", json!({})), ("find-search", json!({"query": "red"})),
        ("find-suggest", json!({"lines": [{"text": "red barn", "start": 0, "end": 1}]}))].into_iter().enumerate() {
        let (out, mut config) = (day.join(format!("job {i}")), more);
        config["index"] = json!(b.index);
        let r = program(preset, &out, &config);
        assert!(r["error"].as_str().is_some_and(|e| e.starts_with("The job folder")), "{preset}: {r}");
        assert_eq!(count(&out), 0, "{preset}");
        fs::remove_dir(&out).unwrap();
    }
    // Beside the footage is fine.
    assert!(b.fake("find-index", json!({"paths": "footage"})).is_ok());
}

/// Studio reads the progress file while a job runs. Nobody can put their own work where the job writes.
#[cfg(windows)]
#[test]
fn nobody_can_save_over_the_progress_file_while_a_job_writes_in_it() {
    let b = Bench::new();
    for name in ["a.png", "b.png"] { picture(&b.footage(name), "red") }
    let out = b.out();
    let notes = out.join("progress.json");
    index_while(&b, &out, move || {
        assert!(fs::read_to_string(&notes).is_ok());
        assert!(fs::write(&notes, "my own notes").is_err() && fs::remove_file(&notes).is_err());
    }).unwrap();
    assert!(fs::read_to_string(out.join("progress.json")).unwrap().contains("\"done\":2"));
}
