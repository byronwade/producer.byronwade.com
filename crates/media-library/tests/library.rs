//! NLE-04: find, tag and organize a mixed library, reopen it, and keep it through interruptions.
mod common;
use common::*;
use media_library::store;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, io::Write, path::Path, process::{Command, Stdio}, time::{Duration, Instant}};

fn make(path: &Path, options: &str) {
    let s = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-threads", "2"]).args(options.split_whitespace()).arg(path).status().unwrap();
    assert!(s.success(), "{options}");
}

fn mixed(folder: &Path) {
    for d in ["Beach trip", "Studio/Raw", ".hidden"] { fs::create_dir_all(folder.join(d)).unwrap() }
    let v = |size: &str, rate: &str, long: &str, more: &str| format!("-f lavfi -i testsrc2=s={size}:r={rate}:d={long} {more} -c:v libx264 -preset ultrafast");
    make(&folder.join("Beach trip/GOPR0123.mp4"), &v("1280x720", "30000/1001", "2", "-metadata creation_time=2025-06-01T12:00:00Z"));
    make(&folder.join("Beach trip/Été à la plage.mov"), &v("640x360", "24000/1001", "3", "-metadata creation_time=2025-06-02T12:00:00Z"));
    make(&folder.join("Studio/Raw/interview_A.mkv"), &v("1920x1080", "60", "1", "-f lavfi -i sine=d=1 -shortest"));
    make(&folder.join("Studio/Raw/tall.mp4"), &v("360x640", "30", "1", ""));
    make(&folder.join("Studio/Raw/voice.wav"), "-f lavfi -i sine=d=5:r=48000 -ac 2");
    make(&folder.join("Studio/cover.png"), "-f lavfi -i color=red:s=800x600 -frames:v 1");
    fs::write(folder.join("Studio/broken.mp4"), b"not a film").unwrap();
    fs::write(folder.join("Studio/notes.txt"), b"ignored").unwrap();
    fs::copy(folder.join("Studio/cover.png"), folder.join(".hidden/secret.png")).unwrap();
}

fn set(names: &[&str]) -> BTreeSet<String> { names.iter().map(|n| n.to_string()).collect() }

#[test]
fn organize_reopen_and_find() {
    let mut b = Bench::new();
    mixed(&b.media());
    let s = b.scan();
    assert_eq!((&s["added"], &s["unreadable"], &s["clips"]), (&json!(7), &json!(1), &json!(7)), "{s}");
    b.job("library-edit", json!({"changes": [
        {"do": "tag", "where": {"text": "beach"}, "tags": ["Summer", "travel"]},
        {"do": "tag", "where": {"text": "GOPR0123"}, "tags": ["summer", "Drone"]},
        {"do": "add_to_bin", "where": {"kind": "audio"}, "bin": "Film/Sound"},
        {"do": "add_to_bin", "where": {"text": "interview"}, "bin": "Film/Day 1"},
        {"do": "describe", "where": {"text": "interview"}, "rating": 4, "note": "Best answer about lighthouses", "fields": {"scene": "12", "camera": "B"}},
        {"do": "save_search", "name": "Drone days", "query": {"tags": ["drone"], "min_height": 700}},
    ]})).unwrap();

    // Each job opens the file again. This one does it from another program, over stdin.
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-library")).arg("library-query").arg(b.root.join("jobs/outside")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(settings(&b.library(), json!({"search": "drone days", "overview": true})).to_string().as_bytes()).unwrap();
    let r: Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(r["total"], 1);
    assert_eq!(r["clips"][0]["tags"], json!(["Drone", "Summer", "travel"]));
    assert_eq!(r["overview"]["tags"], json!({"Drone": 1, "Summer": 2, "travel": 2}));
    assert_eq!(r["overview"]["bins"], json!([{"bin": "Film", "clips": 0}, {"bin": "Film/Day 1", "clips": 1}, {"bin": "Film/Sound", "clips": 1}]));

    let (beach, plage, talk) = ("GOPR0123.mp4", "Été à la plage.mov", "interview_A.mkv");
    for (query, expected) in [
        (json!({"text": "plage ÉTÉ"}), set(&[plage])),
        (json!({"text": "LIGHTHOUSE"}), set(&[talk])),
        (json!({"text": "summer"}), set(&[beach, plage])),
        (json!({"tags": ["SUMMER"], "without_tags": ["drone"]}), set(&[plage])),
        (json!({"any_tags": ["drone", "none"]}), set(&[beach])),
        (json!({"untagged": true, "kind": "video"}), set(&[talk, "tall.mp4", "broken.mp4"])),
        (json!({"bin": "film"}), set(&[talk, "voice.wav"])),
        (json!({"bin": "Film/Sound"}), set(&["voice.wav"])),
        (json!({"min_seconds": 1.5, "max_seconds": 3.5}), set(&[beach, plage])),
        (json!({"min_width": 1280}), set(&[beach, talk])),
        (json!({"min_height": 640, "max_width": 400}), set(&["tall.mp4"])),
        (json!({"fps": 29.97}), set(&[beach])),
        (json!({"fps": 30}), set(&["tall.mp4"])),
        (json!({"min_fps": 59.94}), set(&[talk])),
        (json!({"from": "2025-06-01", "to": "2025-06-01"}), set(&[beach])),
        (json!({"to": "2025-06-30"}), set(&[beach, plage])),
        (json!({"fields": {"scene": "12"}, "min_rating": 4}), set(&[talk])),
        (json!({"status": "unreadable"}), set(&["broken.mp4"])),
        (json!({"kind": "image"}), set(&["cover.png"])),
        (json!({"text": "100% _"}), set(&[])),
        (json!({"text": "'; DROP TABLE clips"}), set(&[])),
    ] {
        assert_eq!(b.find(query.clone()).into_iter().collect::<BTreeSet<_>>(), expected, "{query}");
    }
    // A saved search is live, and bins and tags go without touching clips.
    b.job("library-edit", json!({"changes": [{"do": "tag", "where": {"text": "interview"}, "tags": ["Drone"]}, {"do": "move_bin", "bin": "Film/Day 1", "to": "Day one"},
        {"do": "delete_bin", "bin": "Film"}, {"do": "untag", "where": {}, "tags": ["travel"]}]})).unwrap();
    assert_eq!(b.job("library-query", json!({"search": "Drone days"})).unwrap()["total"], 2);
    assert_eq!(b.find(json!({"bin": "Day one"})), [talk]);
    assert_eq!(b.find(json!({"text": "travel"})), Vec::<String>::new());
    assert_eq!(b.find(json!({})).len(), 7);
}

#[test]
fn missing_moved_and_changed_clips() {
    let mut b = Bench::new();
    let m = b.media();
    mixed(&m);
    b.scan();
    b.job("library-edit", json!({"changes": [{"do": "tag", "where": {}, "tags": ["keep"]}]})).unwrap();
    let again = b.scan();
    assert_eq!((&again["read"], &again["added"], &again["changed"]), (&json!(0), &json!(0), &json!(0)));

    fs::rename(m.join("Beach trip/GOPR0123.mp4"), m.join("Studio/renamed.mp4")).unwrap();
    let aside = b.root.join("aside.wav");
    fs::rename(m.join("Studio/Raw/voice.wav"), &aside).unwrap();
    make(&b.root.join("new.mp4"), "-f lavfi -i testsrc2=s=320x180:d=4 -c:v libx264");
    fs::copy(b.root.join("new.mp4"), m.join("Studio/Raw/tall.mp4")).unwrap();
    // A check sees trouble without reading media, and does not guess about moves.
    let c = b.job("library-check", json!({"backup": true})).unwrap();
    assert_eq!((&c["missing"], &c["changed"]), (&json!(2), &json!(1)), "{c}");
    let s = b.scan();
    assert_eq!((&s["read"], &s["moved"], &s["changed"], &s["added"], &s["missing"]), (&json!(2), &json!(1), &json!(1), &json!(0), &json!(1)), "{s}");
    assert_eq!(b.find(json!({"status": "missing"})), ["voice.wav"]);
    assert_eq!(b.find(json!({"status": "changed", "min_seconds": 3.9})), ["tall.mp4"]);
    assert_eq!(b.find(json!({"tags": ["keep"], "text": "renamed"})), ["renamed.mp4"]);
    assert_eq!(b.find(json!({"tags": ["keep"]})).len(), 7);

    let id = |b: &mut Bench, t: &str| b.job("library-query", json!({"query": {"text": t}})).unwrap()["clips"][0]["id"].clone();
    let (tall, voice) = (id(&mut b, "tall"), id(&mut b, "voice"));
    let refused = b.job("library-edit", json!({"changes": [{"do": "forget", "clips": [voice]}, {"do": "forget", "clips": [tall]}]})).unwrap_err();
    assert!(refused.contains("Only missing"));
    assert_eq!(b.find(json!({})).len(), 7, "half an edit was saved");
    b.job("library-edit", json!({"changes": [{"do": "relink", "clip": voice, "path": aside}, {"do": "accept_change", "clips": [tall]}]})).unwrap();
    assert_eq!(b.find(json!({"status": "ok"})).len(), 6);
    // A whole folder that goes away, such as an unplugged drive, keeps its entries and comes back.
    fs::rename(&m, b.root.join("unplugged")).unwrap();
    let gone = b.scan();
    assert_eq!((&gone["clips"], &gone["missing"]), (&json!(7), &json!(6)));
    fs::rename(b.root.join("unplugged"), &m).unwrap();
    let back = b.scan();
    assert_eq!((&back["returned"], &back["missing"], &back["read"]), (&json!(6), &json!(0), &json!(0)));
    // The backup is a complete library of its own.
    let backup = Connection::open(c["backup"].as_str().unwrap()).unwrap();
    assert_eq!(backup.query_row("SELECT count(*) FROM clip_tags", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
}

fn start(b: &Bench, preset: &str, job: usize, more: Value) -> std::process::Child {
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-library")).arg(preset).arg(b.root.join(format!("jobs/kill{job}"))).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(settings(&b.library(), more).to_string().as_bytes()).unwrap();
    c
}

fn whole(b: &Bench) -> bool {
    let db = Connection::open(b.library()).unwrap();
    db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap() == "ok"
}

#[test]
fn killed_jobs_lose_nothing_that_was_saved() {
    let mut b = Bench::new();
    let m = b.media();
    // Not WAV: those are read from their headers so quickly that a scan is over before it can be stopped.
    make(&b.root.join("one.aiff"), "-f lavfi -i sine=d=0.2");
    let wave = fs::read(b.root.join("one.aiff")).unwrap();
    for i in 0..150u32 {
        let mut w = wave.clone();
        let n = w.len();
        w[n - 4..].copy_from_slice(&i.to_le_bytes());
        fs::write(m.join(format!("clip{i:03}.aiff")), w).unwrap();
    }
    let (mut seen, mut cut_short) = (0, 0);
    for round in 0..5u64 {
        let mut c = start(&b, "library-scan", round as usize, json!({"folders": [m], "threads": 2}));
        // Wait until this scan has saved something, then stop it at an awkward moment soon after.
        while c.try_wait().unwrap().is_none() && b.job("library-query", json!({"limit": 0})).map_or(0, |r| r["total"].as_u64().unwrap()) == seen {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(170 * round));
        cut_short += c.try_wait().unwrap().is_none() as usize;
        let _ = c.kill();
        c.wait().unwrap();
        if b.library().exists() && fs::metadata(b.library()).unwrap().len() > 0 {
            assert!(whole(&b));
            let n = b.job("library-query", json!({"limit": 0})).map_or(0, |r| r["total"].as_u64().unwrap());
            assert!(n >= seen, "saved clips were lost");
            seen = n;
        }
    }
    let s = b.scan();
    println!("Read the rest at {:.1} clips a second", s["read"].as_f64().unwrap() / s["seconds"].as_f64().unwrap());
    println!("Scans killed while working: {cut_short} of 5, {seen} clips already saved, {} left to read", s["read"]);
    assert!(cut_short >= 2 && seen > 0);
    assert_eq!((s["clips"].as_u64(), s["read"].as_u64()), (Some(150), Some(150 - seen)));

    // An edit killed at any moment is all there or not there at all.
    let (mut none, mut all) = (0, 0);
    let clock = Instant::now();
    start(&b, "library-edit", 99, json!({"changes": [{"do": "tag", "where": {}, "tags": (0..40).map(|t| format!("t{t}")).collect::<Vec<_>>()}]})).wait().unwrap();
    let usual = clock.elapsed();
    for round in 0..40 {
        let tags: Vec<_> = (0..40).map(|t| format!("r{round}t{t}")).collect();
        let mut c = start(&b, "library-edit", 100 + round, json!({"changes": [{"do": "tag", "where": {}, "tags": tags}]}));
        std::thread::sleep(usual * round as u32 / 30);
        let _ = c.kill();
        c.wait().unwrap();
        assert!(whole(&b));
        let n: i64 = Connection::open(b.library()).unwrap().query_row("SELECT count(*) FROM clip_tags JOIN tags ON tags.id=tag WHERE name LIKE ?", [format!("r{round}t%")], |r| r.get(0)).unwrap();
        match n { 0 => none += 1, 6_000 => all += 1, _ => panic!("{n} of 6000 tags were saved") }
    }
    println!("Edits killed: {none} left nothing, {all} were already complete, 0 half done");
    assert!(none > 0 && all > 0);
}

/// Copy the files as they stand in the middle of a write, which is what a power cut leaves behind.
#[test]
fn a_write_cut_off_on_disk_is_undone() {
    let mut b = Bench::new();
    let out = b.root.join("jobs/x");
    let mut db = store::open(&out, &settings(&b.library(), json!({})), true).unwrap();
    let fill = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<5000) INSERT INTO clips(path,key,name,folder,kind,size,modified,recorded,sample,words)
        SELECT 'p'||i,'p'||i,'p'||i,'','video',1,1,1,'s'||i,'before' FROM n";
    let t = store::begin(&mut db).unwrap();
    t.execute_batch(fill).unwrap();
    store::save(t).unwrap();
    let clean = fs::read(b.library()).unwrap();
    db.execute_batch("PRAGMA cache_size=10; PRAGMA cache_spill=ON").unwrap();
    let t = store::begin(&mut db).unwrap();
    t.execute("UPDATE clips SET words='after', note=hex(randomblob(200))", []).unwrap();
    let journal = b.root.join("shared/clips.lclib-journal");
    let cut = b.root.join("cut");
    fs::create_dir(&cut).unwrap();
    // SQLite holds a byte-range lock on the database, so read around it as a disk image would.
    let copy = Command::new("cmd").args(["/c", "copy", "/b"]).arg(b.library()).arg(cut.join("clips.lclib")).stdout(Stdio::null()).status().unwrap();
    let torn = fs::read(cut.join("clips.lclib")).unwrap_or_default();
    assert!(copy.success() && torn != clean, "the fixture must catch the file half written");
    fs::copy(&journal, cut.join("clips.lclib-journal")).unwrap();
    drop(t);
    drop(db);
    let r = media_core::run(media_library::JOBS, "library-query", &b.root.join("jobs/y"), &json!({"library": cut.join("clips.lclib"), "query": {"text": "before"}, "limit": 0})).unwrap();
    assert_eq!((&r["total"], &r["revision"]), (&json!(5000), &json!(1)));
    assert_eq!(b.job("library-query", json!({"query": {"text": "before"}, "limit": 0})).unwrap()["total"], 5000);
}

#[test]
fn refuses_what_it_should() {
    let mut b = Bench::new();
    let m = b.media();
    fs::create_dir(b.root.join("shared")).unwrap();
    let missing = b.job("library-query", json!({})).unwrap_err();
    assert!(missing.contains("Scan a folder first") && !b.library().exists());
    assert!(b.job("library-scan", json!({"folders": [b.root.join("typo")]})).unwrap_err().contains("does not exist"));
    assert!(!b.library().exists());
    // Someone else's files stay exactly as they are.
    Connection::open(b.library()).unwrap().execute_batch("CREATE TABLE theirs(x); INSERT INTO theirs VALUES(1)").unwrap();
    for text in [fs::read(b.library()).unwrap(), b"My diary".to_vec(), vec![0; 4096]] {
        fs::write(b.library(), &text).unwrap();
        for (job, more) in [("library-scan", json!({"folders": [m]})), ("library-edit", json!({"changes": [{"do": "create_bin", "bin": "x"}]})), ("library-query", json!({}))] {
            assert!(b.job(job, more).unwrap_err().contains("not a Producer media library"));
        }
        assert_eq!(fs::read(b.library()).unwrap(), text);
    }
    fs::remove_file(b.library()).unwrap();
    let inside = b.root.join("jobs/in/clips.lclib");
    assert!(media_core::run(media_library::JOBS, "library-scan", &b.root.join("jobs/in"), &json!({"library": inside, "folders": [m]})).unwrap_err().contains("outside the job folder"));

    b.scan();
    let first = b.job("library-query", json!({})).unwrap()["revision"].clone();
    b.job("library-edit", json!({"changes": [{"do": "create_bin", "bin": "A/B"}], "expected_revision": first})).unwrap();
    for (changes, says) in [
        (json!([{"do": "create_bin", "bin": "C"}, {"do": "tag", "clips": [99], "tags": ["x"]}]), "not in this library"),
        (json!([{"do": "move_bin", "bin": "A", "to": "A/B/C"}]), "inside itself"),
        (json!([{"do": "create_bin", "bin": "A//B"}]), "needs a name"),
        (json!([{"do": "save_search", "name": "x", "query": {"colour": "red"}}]), "no setting called \"colour\""),
        (json!([{"do": "erase"}]), "does not know"),
        (json!([]), "nothing to change"),
    ] {
        let e = b.job("library-edit", json!({"changes": changes})).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    assert!(b.job("library-edit", json!({"changes": [{"do": "create_bin", "bin": "D"}], "expected_revision": first})).unwrap_err().contains("changed since"));
    for (query, says) in [(json!({"from": "2026-02-31"}), "Dates"), (json!({"kind": "film"}), "Kind"), (json!({"min_seconds": "5"}), "min_seconds"), (json!({"bin": "Z"}), "no bin")] {
        let e = b.job("library-query", json!({"query": query})).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    let bins = b.job("library-query", json!({"overview": true})).unwrap()["overview"]["bins"].clone();
    assert_eq!(bins, json!([{"bin": "A", "clips": 0}, {"bin": "A/B", "clips": 0}]));
}

/// Run by hand: cargo test --test library -- --ignored --nocapture
#[test]
#[ignore]
fn fifty_thousand_clips() {
    let mut b = Bench::new();
    let m = b.media();
    let out = b.root.join("jobs/x");
    let mut r = Random(9);
    let words = ["beach", "drone", "interview", "city", "night", "forest", "studio", "crowd", "sunset", "train"];
    let start = Instant::now();
    let mut db = store::open(&out, &settings(&b.library(), json!({})), true).unwrap();
    let t = store::begin(&mut db).unwrap();
    // Name, seconds, width, frame rate, day, tag number: kept here to check answers without SQL.
    let mut truth = Vec::new();
    for i in 0..50_000i64 {
        let folder = m.join(format!("day{:03}", i % 250));
        if i < 250 { fs::create_dir(&folder).unwrap() }
        let mut pick = |n: usize| (r.next() * n as f32) as usize;
        let (a, z, tag) = (words[pick(10)], words[pick(10)], pick(40));
        let (seconds, width, fps, day) = (1 + pick(600) as i64, [1280, 1920, 3840][pick(3)], [23.976, 25., 29.97, 30., 60.][pick(5)], pick(700) as i64);
        let path = folder.join(format!("{a}_{z}_{i:05}.mp4"));
        fs::write(&path, i.to_le_bytes()).unwrap();
        let time = fs::metadata(&path).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        t.prepare_cached("INSERT INTO clips(id,path,key,name,folder,kind,size,modified,recorded,seconds,width,height,fps,video,audio,sample) VALUES(?,?,?,?,?,'video',8,?,unixepoch('2024-01-01',?,'12:00'),?,?,?,?,'h264','aac',?)").unwrap()
            .execute(rusqlite::params![i + 1, path.to_str().unwrap(), store::key(&path), name, folder.to_str().unwrap(), time, format!("+{day} days"), seconds, width, width * 9 / 16, fps, format!("s{i}")]).unwrap();
        t.execute("INSERT OR IGNORE INTO tags(id,name,fold) VALUES(?1,'tag'||?1,'tag'||?1)", [tag as i64 + 1]).unwrap();
        t.prepare_cached("INSERT INTO clip_tags VALUES(?,?)").unwrap().execute([i + 1, tag as i64 + 1]).unwrap();
        t.prepare_cached("INSERT INTO chosen VALUES(?)").unwrap().execute([i + 1]).unwrap();
        truth.push((name, seconds, width, fps, day, tag));
    }
    store::index_chosen(&t).unwrap();
    store::save(t).unwrap();
    drop(db);
    println!("Made 50,000 files and entries in {:.1} s, library {} MB", start.elapsed().as_secs_f64(), fs::metadata(b.library()).unwrap().len() >> 20);
    let s = b.scan();
    println!("Rescan, nothing changed: {} s, {} read", s["seconds"], s["read"]);
    assert_eq!((&s["read"], &s["found"], &s["missing"]), (&json!(0), &json!(50_000), &json!(0)));
    let c = b.job("library-check", json!({})).unwrap();
    println!("Check: {} s", c["seconds"]);
    type Row = (String, i64, i64, f64, i64, usize);
    type Test = Box<dyn Fn(&Row) -> bool>;
    let tests: Vec<(&str, Value, Test)> = vec![
        ("everything", json!({}), Box::new(|_| true)),
        ("two words", json!({"text": "drone night"}), Box::new(|c| c.0.contains("drone") && c.0.contains("night"))),
        ("part of a number", json!({"text": "4321"}), Box::new(|c| c.0.contains("4321"))),
        ("one tag", json!({"tags": ["tag7"]}), Box::new(|c| c.5 == 6)),
        ("length, size and rate", json!({"min_seconds": 60, "max_seconds": 90, "min_width": 3840, "fps": 29.97}), Box::new(|c| (60..=90).contains(&c.1) && c.2 == 3840 && c.3 == 29.97)),
        ("one month", json!({"from": "2024-03-01", "to": "2024-03-31"}), Box::new(|c| (60..=90).contains(&c.4))),
        ("all together", json!({"text": "beach", "tags": ["tag3"], "kind": "video", "min_seconds": 100, "fps": 60, "from": "2024-02-01"}), Box::new(|c| c.0.contains("beach") && c.5 == 2 && c.1 >= 100 && c.3 == 60. && c.4 >= 31)),
    ];
    for (title, query, test) in tests {
        let mut expected: Vec<&String> = truth.iter().filter(|c| test(c)).map(|c| &c.0).collect();
        expected.sort();
        let mut times: Vec<f64> = Vec::new();
        let mut last = Value::Null;
        for _ in 0..5 {
            let t = Instant::now();
            last = b.job("library-query", json!({"query": query, "limit": 200})).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1000.);
        }
        times.sort_by(f64::total_cmp);
        assert_eq!(last["total"], expected.len(), "{title}");
        let got: Vec<_> = last["clips"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert_eq!(got, expected.iter().take(200).map(|s| s.as_str()).collect::<Vec<_>>(), "{title}");
        println!("Query, {title}: {} found, median {:.0} ms, slowest {:.0} ms (whole job, file opened each time)", expected.len(), times[2], times[4]);
    }
    let t = Instant::now();
    b.job("library-edit", json!({"changes": [{"do": "tag", "where": {}, "tags": ["everything"]}]})).unwrap();
    println!("Tag all 50,000: {:.0} ms", t.elapsed().as_secs_f64() * 1000.);
    for (i, c) in truth.iter().enumerate().take(500) { fs::remove_file(m.join(format!("day{:03}", i % 250)).join(&c.0)).unwrap() }
    let s = b.scan();
    println!("Rescan, 500 removed: {} s, {} missing", s["seconds"], s["newly_missing"]);
    assert_eq!(s["newly_missing"], 500);
    assert_eq!(b.job("library-query", json!({"query": {"status": "missing"}, "limit": 0})).unwrap()["total"], 500);
}
