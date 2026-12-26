mod common;
use common::*;
use media_jobs::{Job, Queue, Settings, State, Which};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashSet}, fs, path::Path, time::{Duration, Instant}};

/// Kill the real program again and again while it adds, runs, saves, cancels and clears its cache.
#[test]
fn survives_being_killed_at_any_moment() {
    let d = tempfile::tempdir().unwrap();
    let (folder, file, media) = (d.path().join("queue"), d.path().join("log"), d.path().join("media"));
    fs::create_dir(&media).unwrap();
    for i in 0..4 { fs::write(media.join(format!("{i}.mov")), vec![i; 200_000]).unwrap() }
    let before = contents(&media);
    // A name nobody else uses, so Windows' own list can show any survivor at all.
    let engine = d.path().join(format!("crash_{}.exe", std::process::id()));
    fs::copy(common::engine(), &engine).unwrap();
    let mut seed = 0x5eed_1234_u64;
    let (mut accepted, mut cancelled) = (BTreeMap::new(), HashSet::new());
    let (mut n, mut loads, mut reused, mut asked, mut unheard) = (0, Vec::new(), 0, HashSet::new(), 0);
    const KILLS: usize = 40;
    for round in 0..KILLS {
        let begin = Instant::now();
        let mut p = Program::start(&folder, &[]);
        let first = p.wait(|e| e["event"] == "snapshot");
        loads.push(begin.elapsed());
        // Everything accepted before is still known, and nothing cancelled came back.
        let known: BTreeMap<u64, String> = first["jobs"].as_array().unwrap().iter().map(|j| (j["id"].as_u64().unwrap(), j["state"].as_str().unwrap().into())).collect();
        for id in accepted.keys() { assert!(known.contains_key(id), "round {round} lost job {id}") }
        for id in &cancelled { assert_eq!(known[id], "cancelled", "round {round}") }
        p.say(json!({"do": "settings", "settings": {"total": 4, "limits": {"decode": 4}, "keep_free_bytes": 0, "first_delay_seconds": 0.05, "cache_budget_bytes": 2_000_000}}));
        let life = Duration::from_millis(30 + chance(&mut seed) % 700);
        let begin = Instant::now();
        while begin.elapsed() < life {
            // Enough to be caught at every stage, without a backlog that takes minutes to clear.
            let more = if n < 6 * (round + 1) { 1 + chance(&mut seed) % 3 } else { 0 };
            let tags: Vec<_> = (0..more).map(|_| { n += 1; format!("t{n}") }).collect();
            let preset = if chance(&mut seed).is_multiple_of(5) { "tree" } else { "quick" };
            let jobs: Vec<Value> = tags.iter().map(|t| json!({"engine": engine, "preset": preset, "cache": true, "kind": "decode",
                "config": {"tag": t, "log": file, "seconds": 0.02, "bytes": 300_000, "file": media.join("1.mov")}})).collect();
            if !p.say(json!({"do": "add", "jobs": jobs, "ref": tags})) { break }
            if chance(&mut seed).is_multiple_of(4) {
                if let Some(id) = accepted.keys().nth(chance(&mut seed) as usize % accepted.len().max(1)).copied() {
                    asked.insert(id);
                    p.say(json!({"do": "cancel", "jobs": [id], "ref": {"cancel": id}}));
                }
            }
            std::thread::sleep(Duration::from_millis(chance(&mut seed) % 60));
            for e in p.lines.try_iter() { note(&e, &mut accepted, &mut cancelled) }
        }
        p.child.kill().unwrap();
        p.child.wait().unwrap();
        // What it said before the kill still counts.
        while let Ok(e) = p.lines.recv_timeout(Duration::from_millis(20)) { note(&e, &mut accepted, &mut cancelled) }
        let recent = log(&file);
        for l in recent.iter().rev().take(40) {
            reused += (alive(l.2) && !runs(l.2, &engine)) as u32;
            until("an engine to end", || !runs(l.2, &engine));
        }
        if round % 5 == 4 { until("Windows to list none", || listed(&engine).is_empty()) }
    }
    let q = Queue::open(&folder, None, false).unwrap();
    q.resume(&Which::All).unwrap(); // some may have met five kills
    done(&q);
    let jobs = q.snapshot()["jobs"].as_array().unwrap().clone();
    let mut runs = BTreeMap::<String, [u32; 2]>::new();
    for (mark, tag, _) in log(&file) { runs.entry(tag).or_default()[(mark == "end") as usize] += 1 }
    for (id, tag) in &accepted {
        let j = jobs.iter().find(|j| j["id"] == *id).unwrap();
        // Killed between saving a cancel and answering it, the queue may rightly have done it.
        let quietly = j["state"] == "cancelled" && asked.contains(id) && !cancelled.contains(id);
        unheard += quietly as u32;
        let over = if cancelled.contains(id) || quietly { "cancelled" } else { "finished" };
        assert_eq!(j["state"], over, "{j}");
        if over == "finished" { assert!(runs[tag][1] >= 1, "{tag} is called finished but never ran to the end") }
    }
    let twice = runs.values().filter(|r| r[1] > 1).count();
    loads.sort();
    println!("{KILLS} kills: {} accepted jobs, {} cancelled (and {unheard} saved but not answered), {} engine starts, {twice} jobs ran to the end twice, {reused} checks met an id Windows had given away; opened in {:?} (middle) to {:?}",
        accepted.len(), cancelled.len(), runs.values().map(|r| r[0]).sum::<u32>(), loads[KILLS / 2], loads[KILLS - 1]);
    assert!(contents(&media) == before, "originals changed");
    assert_eq!(listed(&engine), "", "engines survived");
    // A result Windows had open is tried again every two seconds; a leak would never go.
    until("the cache to be within budget", || {
        let left: HashSet<String> = serde_json::from_value(q.snapshot()["left_alone"].clone()).unwrap();
        let sizes = fs::read_dir(folder.join("cache")).unwrap().flatten().filter(|f| !left.contains(&*f.path().to_string_lossy())).filter_map(|f| fs::metadata(f.path().join("result.bin")).ok());
        sizes.map(|m| m.len()).sum::<u64>() <= 2_000_000
    });
    let jobs = q.snapshot()["jobs"].as_array().unwrap().clone();
    // No stray folder: each one left belongs to a listed job or is named as left alone. A kill leaves
    // no list of what an engine had made by then, and without one nothing is deleted.
    let owned: HashSet<_> = jobs.iter().filter_map(|j| j["folder"].as_str().map(str::to_owned)).collect();
    let begin = Instant::now();
    until("the sweep", || {
        let left: HashSet<String> = serde_json::from_value(q.snapshot()["left_alone"].clone()).unwrap();
        let stray: Vec<_> = fs::read_dir(folder.join("cache")).unwrap().flatten().map(|f| f.path()).filter(|f| {
            let known = |f: &Path| owned.contains(&*f.to_string_lossy()) || left.contains(&*f.to_string_lossy());
            !known(f) && !known(&f.with_extension(""))
        }).collect();
        if stray.is_empty() { println!("{} folders of killed engines left alone", left.len()) }
        assert!(stray.is_empty() || begin.elapsed() < Duration::from_secs(60), "{stray:?}");
        stray.is_empty()
    });
    q.close();
}
fn note(e: &Value, accepted: &mut BTreeMap<u64, String>, cancelled: &mut HashSet<u64>) {
    if e["event"] != "reply" || e["ok"] != true { return }
    for (id, tag) in e["ids"].as_array().into_iter().flatten().zip(e["ref"].as_array().into_iter().flatten()) {
        accepted.insert(id.as_u64().unwrap(), tag.as_str().unwrap().into());
    }
    if e["changed"] == 1 { if let Some(id) = e["ref"]["cancel"].as_u64() { cancelled.insert(id); } }
}

#[test]
fn a_state_file_cut_at_any_byte_still_opens() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(d.path(), Some(quick()), true).unwrap();
    for i in 0..6 {
        q.add(vec![Job { name: format!("Reel é {i}"), ..job("quick", json!({"n": i})) }]).unwrap();
    }
    q.cancel(&2.into()).unwrap();
    q.close();
    let whole = fs::read(d.path().join("jobs.log")).unwrap();
    let ends: Vec<usize> = whole.iter().enumerate().filter(|b| *b.1 == b'\n').map(|b| b.0 + 1).collect();
    let copy = d.path().join("copy");
    fs::create_dir_all(copy.join("cache")).unwrap();
    let count = |data: &[u8]| {
        fs::write(copy.join("jobs.log"), data).unwrap();
        let q = Queue::open(&copy, None, true).unwrap();
        let s = q.snapshot();
        s["jobs"].as_array().unwrap().iter().map(|j| (j["id"].as_u64().unwrap(), j["name"].as_str().unwrap().to_owned())).collect::<Vec<_>>()
    };
    let full = count(&whole);
    assert_eq!(full.len(), 6);
    // Every line boundary and its neighbours, then every 37th byte.
    let mut cuts: Vec<usize> = ends.iter().flat_map(|e| [e.saturating_sub(1), *e, (*e + 1).min(whole.len())]).chain((0..whole.len()).step_by(37)).collect();
    cuts.sort();
    cuts.dedup();
    for cut in &cuts {
        let lines = ends.iter().filter(|e| *e <= cut).count();
        let got = count(&whole[..*cut]);
        assert_eq!(got, full[..got.len()], "cut at {cut}");
        assert!(got.len() + 2 >= lines.min(8), "cut at {cut}: {lines} whole lines but {} jobs", got.len());
    }
    // Damage in the middle costs that one line, and the damaged file is kept for study.
    let mut bad = whole.clone();
    let at = ends[4] + 40;
    bad[at] ^= 0x20;
    assert_eq!(count(&bad).len(), 5);
    assert!(fs::read_dir(&copy).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("jobs.damaged-")));
    println!("{} cuts of a {} byte file", cuts.len(), whole.len());
}

#[test]
fn closing_and_crashing_continue_an_engine_from_its_own_steps() {
    let d = tempfile::tempdir().unwrap();
    let steps = json!({"steps": 30, "seconds": 0.05});
    let mut p = Program::start(&d.path().join("queue"), &[]);
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0}}));
    p.say(json!({"do": "add", "jobs": [{"engine": engine(), "preset": "steps", "config": steps, "cache": true, "resumable": true},
        {"engine": engine(), "preset": "steps", "config": steps, "output": d.path().join("out"), "resumable": true, "kind": "render"}]}));
    let halfway = |e: &Value| e["change"] == "progress" && e["job"]["progress"].as_f64().unwrap() > 0.3;
    let seen = p.wait(halfway);
    println!("{seen}");
    assert!(seen["job"]["seconds_left"].as_f64().is_some_and(|s| s > 0.3 && s < 20.));
    p.child.kill().unwrap();
    p.child.wait().unwrap();
    // Then an ordinary close, by the end of stdin.
    let mut p = Program::start(&d.path().join("queue"), &[]);
    p.wait(|e| halfway(e) && e["job"]["progress"].as_f64().unwrap() > 0.6);
    drop(p.child.stdin.take());
    let begin = Instant::now();
    assert!(p.child.wait().unwrap().success());
    println!("closed in {:?}", begin.elapsed());
    let q = Queue::open(&d.path().join("queue"), None, false).unwrap();
    done(&q);
    for id in [1, 2] {
        let j = find(&q, id);
        let folder = std::path::Path::new(j["folder"].as_str().unwrap());
        let by: Vec<_> = (0..30).map(|n| fs::read_to_string(folder.join(format!("step-{n}"))).unwrap()).collect();
        let engines = by.iter().collect::<HashSet<_>>().len();
        assert!(j["state"] == "finished" && by.windows(2).filter(|w| w[0] != w[1]).count() == engines - 1 && (2..=3).contains(&engines), "{engines} {j}");
    }
}

#[test]
fn a_result_finished_just_before_a_crash_is_not_made_again() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    let file = d.path().join("log");
    let id = q.add(vec![job("quick", tagged("a", &file, 0.4))]).unwrap()[0];
    until("a start", || !log(&file).is_empty());
    std::thread::sleep(Duration::from_millis(100)); // the start is on disk by now
    let saved = fs::read(d.path().join("queue/jobs.log")).unwrap();
    done(&q);
    q.close();
    // Exactly what a crash between the engine's end and our note of it leaves behind.
    fs::write(d.path().join("queue/jobs.log"), &saved).unwrap();
    let q = Queue::open(&d.path().join("queue"), None, false).unwrap();
    assert_eq!((state(&q, id), log(&file).len()), (State::Finished, 2));
    // Changed since: the job runs again, in a new folder, and this one stays.
    let folder = std::path::PathBuf::from(find(&q, id)["folder"].as_str().unwrap());
    q.close();
    fs::write(d.path().join("queue/jobs.log"), saved).unwrap();
    fs::write(folder.join("receipt.json"), br#"{"tag": "a", "out"#).unwrap();
    let q = Queue::open(&d.path().join("queue"), None, false).unwrap();
    done(&q);
    assert_eq!((state(&q, id), log(&file).len(), folder.exists()), (State::Finished, 4, true));
}

#[test]
fn an_eviction_cut_short_at_any_step_leaves_no_mess() {
    let d = tempfile::tempdir().unwrap();
    let (root, original) = (d.path().join("queue"), d.path().join("original.mov"));
    fs::write(&original, vec![9; 100_000]).unwrap();
    let settings = Settings { cache_budget_bytes: 10_000_000, ..quick() };
    let q = Queue::open(&root, Some(settings.clone()), false).unwrap();
    let ids = q.add((0..4).map(|n| job("quick", json!({"n": n, "bytes": 1_000_000, "file": original}))).collect()).unwrap();
    done(&q);
    let folders: Vec<_> = ids.iter().map(|i| std::path::PathBuf::from(find(&q, *i)["folder"].as_str().unwrap())).collect();
    q.close();
    // Killed with the deletion half done.
    fs::remove_file(folders[0].join("receipt.json")).unwrap();
    rewrite(&root.join("jobs.log"), |v| {
        for path in ["/add/0", "/set"] {
            if let Some(rec) = v.pointer_mut(path).filter(|r| r["id"] == ids[0]) { rec["folder"] = Value::Null }
        }
        if v["cache"]["id"] == ids[0] { *v = json!({"junk": folders[0]}) }
        true
    });
    let q = Queue::open(&root, None, false).unwrap();
    until("the rest to go", || !folders[0].exists() && !folders[0].with_extension("json").exists());
    assert!(find(&q, ids[0])["folder"].is_null() && q.snapshot()["cache"]["results"] == 3);
    assert_eq!(q.snapshot()["cache"]["bytes"].as_u64().unwrap() / 1_000_000, 3);
    // A smaller budget at the next start applies at once.
    q.close();
    let q = Queue::open(&root, Some(Settings { cache_budget_bytes: 1_500_000, ..settings }), false).unwrap();
    until("one to be left", || folders.iter().filter(|f| f.exists()).count() == 1);
    q.retry(&ids[0].into()).unwrap();
    done(&q);
    assert!(state(&q, ids[0]) == State::Finished && fs::read(&original).unwrap() == vec![9; 100_000]);
}

#[test]
fn a_job_that_keeps_taking_studio_down_is_paused() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0}}));
    p.say(json!({"do": "add", "jobs": [{"engine": engine(), "preset": "hang", "cache": true}]}));
    for _ in 0..5 {
        p.wait(|e| e["change"] == "started" || e["event"] == "snapshot" && e["jobs"][0]["state"] == "running");
        std::thread::sleep(Duration::from_millis(50));
        p.child.kill().unwrap();
        p.child.wait().unwrap();
        p = Program::start(d.path(), &[]);
    }
    let first = p.wait(|e| e["event"] == "snapshot");
    println!("{}", first["jobs"][0]["message"]);
    assert_eq!(first["jobs"][0]["state"], "paused");
    p.child.kill().unwrap();
}

#[test]
fn only_one_queue_may_use_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(d.path(), Some(Settings::default()), true).unwrap();
    assert!(Queue::open(d.path(), None, true).err().unwrap().contains("already using"));
    q.close();
    Queue::open(d.path(), None, true).unwrap();
}

#[test]
fn a_cancelled_result_left_by_a_crash_is_cleared_unless_someone_added_to_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let ids = q.add((0..2).map(|n| job("quick", json!({"n": n, "bytes": 1000}))).collect()).unwrap();
    done(&q);
    let folders: Vec<_> = ids.iter().map(|i| made(&q, *i)).collect();
    q.close();
    // Cancelled just as the result was completed, then killed before the folder was cleared.
    rewrite(&root.join("jobs.log"), |v| {
        for path in ["/add/0", "/set"] {
            if let Some(rec) = v.pointer_mut(path) { (rec["state"], rec["work"], rec["folder"]) = (json!("cancelled"), rec["folder"].take(), Value::Null) }
        }
        v.get("cache").is_none()
    });
    fs::write(folders[1].join("my notes.txt"), "keep").unwrap();
    let q = Queue::open(&root, None, false).unwrap();
    assert!(ids.iter().all(|i| state(&q, *i) == State::Cancelled) && q.snapshot()["cache"]["results"] == 0);
    assert!(within(30, || !folders[0].exists()), "a leftover nobody lists would use space for good");
    assert!(folders[1].join("my notes.txt").exists());
}

#[test]
fn a_result_cut_short_while_being_listed_is_made_again() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let work = || job("quick", json!({"bytes": 1000}));
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let id = q.add(vec![work()]).unwrap()[0];
    done(&q);
    let folder = std::path::PathBuf::from(find(&q, id)["folder"].as_str().unwrap());
    q.close();
    // Killed while the list of files was half written.
    fs::write(folder.with_extension("json"), "[{").unwrap();
    rewrite(&root.join("jobs.log"), |v| {
        for path in ["/add/0", "/set"] {
            if let Some(rec) = v.pointer_mut(path) { unfinished(rec) }
        }
        v.get("cache").is_none()
    });
    let q = Queue::open(&root, None, false).unwrap();
    done(&q);
    // Nobody can tell what is in the first folder any more, so it stays, and is named.
    assert!(state(&q, id) == State::Finished && find(&q, id)["attempt"] == 2 && find(&q, id)["message"].as_str().unwrap().contains("left alone"), "{}", find(&q, id));
    let again = made(&q, id);
    let same = q.add(vec![work()]).unwrap()[0];
    done(&q);
    assert_eq!(find(&q, same)["cached"], true);
    q.set_settings(Settings { cache_budget_bytes: 0, ..quick() }).unwrap();
    until("the result to go", || !again.exists());
    assert!(folder.join("receipt.json").exists());
}

/// A finished job in the cache as it was before its end was written down.
fn unfinished(rec: &mut Value) {
    (rec["state"], rec["ended_ms"], rec["work"], rec["folder"]) = (json!("running"), json!(0), rec["folder"].take(), Value::Null);
}

#[test]
fn a_cancel_that_was_not_saved_says_so() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), true).unwrap();
    let id = q.add(vec![job("quick", json!({}))]).unwrap()[0];
    q.pretend_disk_is_full(true);
    let answer = q.cancel(&id.into());
    // The file as a kill at this moment would leave it.
    let copy = d.path().join("copy");
    fs::create_dir_all(&copy).unwrap();
    fs::copy(root.join("jobs.log"), copy.join("jobs.log")).unwrap();
    q.pretend_disk_is_full(false);
    let after = state(&Queue::open(&copy, None, true).unwrap(), id);
    assert!(answer.is_err() || after == State::Cancelled, "cancel answered {answer:?}, but after a crash the job is {after:?}");
}

#[test]
fn no_change_is_called_safe_when_it_was_not_saved() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(quick()), true).unwrap();
    let ids = q.add((0..2).map(|n| job("quick", json!({"n": n}))).collect()).unwrap();
    let (a, b) = (Which::from(ids[0]), Which::from(ids[1]));
    q.cancel(&b).unwrap();
    // Nothing is saved from here on: the queue tries again only every two seconds, and that fails too.
    q.pretend_disk_is_full(true);
    let answers = [q.pause(&a), q.resume(&a), q.set_priority(&a, media_jobs::Priority::High), q.retry(&b), q.cancel(&b), q.forget(&b)];
    for answer in &answers { assert!(answer.as_ref().is_err_and(|e| e.contains("could not be saved")), "{answers:?}") }
    // It was done all the same, and nothing to do is no failure.
    assert_eq!(find(&q, ids[0])["priority"], "high");
    assert_eq!(q.pause(&Which::Group("none".into())), Ok(0));
    q.pretend_disk_is_full(false);
    until("saving again", || q.snapshot()["saved"] == true);
    assert_eq!(q.pause(&a), Ok(1));
}

/// The dangerous moments are those between starting an engine and containing it.
#[test]
fn no_engine_outlives_a_kill_while_engines_are_being_started() {
    let d = tempfile::tempdir().unwrap();
    // A name nobody else uses, so Windows' own list can show any survivor at all.
    let engine = d.path().join(format!("start_{}.exe", std::process::id()));
    fs::copy(common::engine(), &engine).unwrap();
    let (mut started, mut kills, mut early) = (0, 0, 0);
    for round in 0..60u64 {
        let folder = d.path().join(format!("q{round}"));
        let mut p = Program::start(&folder, &[]);
        p.say(json!({"do": "settings", "settings": {"total": 6, "limits": {"decode": 6}, "keep_free_bytes": 0}}));
        p.reply();
        let jobs: Vec<Value> = ["hang", "tree", "hang", "tree", "hang", "tree"].iter()
            .map(|preset| json!({"engine": engine, "preset": preset, "cache": true, "config": {"seconds": 600, "n": round}})).collect();
        p.say(json!({"do": "add", "jobs": jobs}));
        // "started" comes when the first engine is already contained, so every other round begins
        // counting as soon as the jobs are accepted, before there is any.
        let heard = round % 2 != 0;
        if heard { p.wait(|e| e["change"] == "started"); } else { p.reply(); }
        if round % 3 == 0 { p.say(json!({"do": "busy", "on": true})); }
        // From then on, in steps of half a millisecond.
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_micros(500 * round) { std::hint::spin_loop() }
        p.child.kill().unwrap();
        p.child.wait().unwrap();
        kills += 1;
        let folders = fs::read_dir(folder.join("cache")).unwrap().flatten().filter(|f| f.path().is_dir()).count();
        started += folders;
        // Killed between making the first folder and hearing of the first engine.
        early += u32::from(folders > 0 && !heard && !p.lines.iter().any(|e| e["change"] == "started"));
        if round % 20 == 19 {
            until("Windows to list none", || listed(&engine).is_empty());
        }
    }
    println!("{kills} kills within 30 ms of a start, {started} job folders made, {early} kills before the first engine was reported, no engine left");
    assert!(started > 60, "the kills came too early to show anything");
}

#[test]
fn a_file_added_to_a_result_before_the_restart_is_not_counted_as_the_engines() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let ids = q.add([false, true].map(|resumable| Job { resumable, ..job("quick", json!({"bytes": 1000, "n": resumable})) }).into()).unwrap();
    done(&q);
    let folders: Vec<_> = ids.iter().map(|i| made(&q, *i)).collect();
    q.close();
    // Killed after the results were complete but before that was written down.
    rewrite(&root.join("jobs.log"), |v| {
        for path in ["/add/0", "/set"] {
            if let Some(rec) = v.pointer_mut(path) { unfinished(rec) }
        }
        v.get("cache").is_none()
    });
    for f in &folders { fs::write(f.join("my notes.txt"), "keep").unwrap() }
    let q = Queue::open(&root, None, false).unwrap();
    done(&q);
    assert!(ids.iter().all(|i| state(&q, *i) == State::Finished));
    q.set_settings(Settings { cache_budget_bytes: 0, ..quick() }).unwrap();
    q.close();
    drop(Queue::open(&root, None, true).unwrap());
    for f in &folders { assert!(f.join("my notes.txt").exists(), "{f:?}") }
}
