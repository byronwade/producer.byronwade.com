mod common;
use common::*;
use media_jobs::{Job, Queue, Settings, State, Which};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, time::Duration};

const MB: u64 = 1 << 20;
fn open(mb: u64) -> (tempfile::TempDir, Queue) {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(Settings { cache_budget_bytes: mb * MB + 10_000, ..quick() }), false).unwrap();
    (d, q)
}
fn make(q: &Queue, tag: &str, more: Value) -> u64 {
    let mut config = json!({"tag": tag, "bytes": MB});
    config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let id = q.add(vec![job("quick", config)]).unwrap()[0];
    done(q);
    assert_eq!(state(q, id), State::Finished, "{}", find(q, id));
    id
}
fn folder(q: &Queue, id: u64) -> Option<PathBuf> {
    find(q, id)["folder"].as_str().map(PathBuf::from)
}
/// The size of all results on disk, measured here and not by the queue. Files may go meanwhile.
fn size(folder: &Path) -> u64 {
    let sizes = |f: PathBuf| fs::read_dir(f).into_iter().flatten().flatten().filter_map(|f| fs::metadata(f.path()).ok()).map(|m| m.len()).sum::<u64>();
    fs::read_dir(folder).unwrap().flatten().map(|f| sizes(f.path())).sum()
}

#[test]
fn removes_the_least_recently_used_and_stays_within_budget() {
    let (d, q) = open(3);
    let ids: Vec<_> = (0..3).map(|i| make(&q, &format!("r{i}"), json!({}))).collect();
    // Using the oldest again makes it the newest.
    let again = make(&q, "r0", json!({}));
    assert!(find(&q, again)["cached"] == true && folder(&q, again) == folder(&q, ids[0]));
    for i in 3..12 {
        make(&q, &format!("r{i}"), json!({}));
        until("the files to go", || size(&d.path().join("queue/cache")) <= 3 * MB + 10_000);
        if i == 3 {
            assert!(folder(&q, ids[1]).is_none() && folder(&q, ids[0]).is_some() && folder(&q, ids[2]).is_some());
            assert!(find(&q, ids[1])["message"].as_str().unwrap().contains("make room"));
        }
    }
    // A removed result can simply be made again.
    q.retry(&ids[1].into()).unwrap();
    done(&q);
    assert!(folder(&q, ids[1]).unwrap().join("result.bin").exists());
}

#[test]
fn reuses_work_only_when_nothing_changed() {
    let (d, q) = open(100);
    let (log_file, source) = (d.path().join("log"), d.path().join("source.mov"));
    fs::write(&source, b"first").unwrap();
    // Named outside the settings that matter: the log is a file too, so let it settle first.
    let runs = |f: &Path| fs::read_to_string(f).unwrap_or_default().lines().count();
    let count = d.path().join("count");
    let flaky = |fail: u64| json!({"file": source, "count_later": fail});
    let first = q.add(vec![job("quick", flaky(0))]).unwrap()[0];
    done(&q);
    let same = q.add(vec![job("quick", flaky(0))]).unwrap()[0];
    done(&q);
    assert!(find(&q, first)["cached"] == false && find(&q, same)["cached"] == true);
    for change in ["source", "settings", "result"] {
        match change {
            "source" => fs::write(&source, b"second!").unwrap(),
            "result" => fs::write(folder(&q, same).unwrap().join("receipt.json"), b"{}").unwrap(),
            _ => {}
        }
        let config = flaky(if change == "settings" { 1 } else { 0 });
        let id = q.add(vec![job("quick", config)]).unwrap()[0];
        done(&q);
        assert_eq!(find(&q, id)["cached"], change == "result", "{change}: the source changed, so its old result is no longer asked for");
    }
    // An edited result is not offered again, and the edited file is left where it is.
    let id = make(&q, "edit", json!({}));
    let result = folder(&q, id).unwrap().join("result.bin");
    fs::write(&result, b"touched up by hand").unwrap();
    let id = make(&q, "edit", json!({}));
    assert!(find(&q, id)["cached"] == false && fs::read(&result).unwrap() == b"touched up by hand");
    // Ten requests for the same work at once run it once.
    let ids = q.add((0..10).map(|_| job("flaky", json!({"count": format!("@{}", count.display()), "fail": 0}))).collect()).unwrap();
    done(&q);
    assert_eq!(fs::read_to_string(&count).unwrap(), "1");
    assert_eq!(ids.iter().filter(|i| find(&q, **i)["cached"] == true).count(), 9);
    // Settings that name a whole folder cannot be checked, so they always run.
    let folder_job = || q.add(vec![job("quick", json!({"sources": [d.path()], "log": log_file}))]).unwrap()[0];
    for _ in 0..2 { let id = folder_job(); done(&q); assert_eq!(find(&q, id)["cached"], false) }
    assert_eq!(runs(&log_file), 4);
}

#[test]
fn never_removes_what_is_in_use() {
    let (_d, q) = open(2);
    let ids: Vec<_> = ["open", "pinned", "wanted"].iter().map(|t| {
        let id = make(&q, t, json!({}));
        q.pin(id, true).unwrap(); // keep all three until each is in use its own way
        id
    }).collect();
    // One is open in a player, one stays pinned, one is needed by a job that has not run yet.
    let player = fs::File::open(folder(&q, ids[0]).unwrap().join("result.bin")).unwrap();
    let wanted = folder(&q, ids[2]).unwrap().join("result.bin");
    let later = q.add(vec![Job { paused: true, ..job("quick", json!({"file": wanted, "tag": "later"})) }]).unwrap()[0];
    let events = q.subscribe();
    q.pin(ids[0], false).unwrap();
    q.pin(ids[2], false).unwrap();
    for i in 0..4 { make(&q, &format!("more{i}"), json!({})); }
    for id in &ids { assert!(folder(&q, *id).unwrap().join("result.bin").exists(), "job {id}") }
    let over = std::iter::from_fn(|| events.next(Some(Duration::ZERO))).filter(|e| e["event"] == "cache").last().unwrap();
    println!("{over}");
    assert_eq!(over["over_budget"], true, "say so when results in use do not fit");
    // Once nobody needs them they go.
    drop(player);
    q.cancel(&later.into()).unwrap();
    make(&q, "last", json!({}));
    assert!(folder(&q, ids[0]).is_none() && folder(&q, ids[2]).is_none() && folder(&q, ids[1]).is_some());
}

#[test]
fn never_touches_originals_or_files_it_did_not_make() {
    let (d, q) = open(1);
    let media = d.path().join("media");
    fs::create_dir(&media).unwrap();
    for i in 0..5 { fs::write(media.join(format!("clip {i}.mov")), vec![i; 100_000]).unwrap() }
    let before = contents(&media);
    // Results made from the originals, one holding a file someone saved there, one a link back to the originals.
    let (a, b) = (make(&q, "a", json!({"file": media.join("clip 0.mov")})), make(&q, "b", json!({"file": media.join("clip 1.mov")})));
    let _ = a;
    let holds = folder(&q, b).unwrap();
    fs::write(holds.join("my notes.txt"), b"keep me").unwrap();
    let c = make(&q, "c", json!({}));
    let linked = folder(&q, c).unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(linked.join("originals")).arg(&media).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    // Someone's own folder and file beside the results.
    let other = d.path().join("queue/cache/holiday");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("video.mov"), b"mine").unwrap();
    for i in 0..6 { make(&q, &format!("more{i}"), json!({"file": media.join("clip 2.mov")})); }
    // An unfinished folder holding a link stays, and nobody follows it.
    let id = q.add(vec![job("steps", json!({"steps": 1000, "seconds": 0.02}))]).unwrap()[0];
    until("a start", || folder(&q, id).is_some_and(|f| f.join("step-0").exists()));
    let half = folder(&q, id).unwrap();
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(half.join("originals")).arg(&media).output().unwrap();
    assert!(made.status.success(), "{made:?} {}", find(&q, id));
    q.cancel(&id.into()).unwrap();
    until("the end", || state(&q, id) == State::Cancelled && find(&q, id)["message"].as_str().unwrap().contains("left alone"));
    assert!(half.join("originals").exists());
    q.close();
    drop(Queue::open(&d.path().join("queue"), None, false).unwrap());
    assert!(contents(&media) == before, "originals changed");
    assert!(fs::read(holds.join("my notes.txt")).unwrap() == b"keep me" && linked.exists() && fs::read(other.join("video.mov")).unwrap() == b"mine");
}

#[test]
fn clearing_up_while_results_keep_going_never_stops_the_queue() {
    let (d, q) = open(100);
    q.add((0..60).map(|i| job("quick", json!({"tag": i, "bytes": 1000}))).collect()).unwrap();
    done(&q);
    let total = q.snapshot()["cache"]["bytes"].as_u64().unwrap();
    // Each one leaves something to delete while the last deletion is still ending.
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for left in (0..60).rev() {
            q.set_settings(Settings { cache_budget_bytes: total * left / 60, ..q.settings() }).unwrap();
        }
        let _ = told.send(q);
    });
    let q = heard.recv_timeout(Duration::from_secs(60)).expect("the queue stopped answering");
    until("the folders to go", || fs::read_dir(d.path().join("queue/cache")).unwrap().count() == 0);
    make(&q, "after", json!({}));
}

#[test]
fn a_result_that_was_open_for_a_moment_is_removed_soon_after() {
    let (d, q) = open(2);
    let first = make(&q, "r0", json!({}));
    let held = fs::File::open(folder(&q, first).unwrap().join("result.bin")).unwrap(); // a virus scanner, or a preview
    // The list of files must also be over budget with nothing else happening afterwards.
    make(&q, "r1", json!({}));
    let locked = [fs::File::open(folder(&q, first + 1).unwrap().join("result.bin")).unwrap()];
    make(&q, "r2", json!({}));
    assert!(size(&d.path().join("queue/cache")) > 2 * MB + 10_000);
    drop((held, locked));
    until("the cache to be within budget", || q.snapshot()["cache"]["bytes"].as_u64().unwrap() <= 2 * MB + 10_000);
    assert!(folder(&q, first).is_none() && folder(&q, first + 2).is_some());
}

#[test]
fn opening_a_queue_in_a_folder_with_its_own_trash_keeps_those_files() {
    let d = tempfile::tempdir().unwrap();
    let mine = d.path().join("trash").join("wedding").join("video.mov");
    fs::create_dir_all(mine.parent().unwrap()).unwrap();
    fs::write(&mine, b"precious").unwrap();
    drop(Queue::open(d.path(), Some(quick()), true));
    assert!(mine.exists(), "a first open deleted a file the queue never made");
}

#[test]
fn a_dated_folder_beside_the_results_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let mine = d.path().join("cache").join("2024-12").join("video.mov");
    for _ in 0..3 {
        drop(Queue::open(d.path(), Some(quick()), true).unwrap());
        if !mine.exists() && !d.path().join("marker").exists() {
            fs::create_dir_all(mine.parent().unwrap()).unwrap();
            fs::write(&mine, b"mine").unwrap();
            fs::write(d.path().join("marker"), b"").unwrap();
        }
    }
    assert!(mine.exists(), "deleted at a later start");
}

#[test]
fn a_result_someone_added_to_stays_even_without_its_file_list() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let ids = q.add((0..2).map(|n| job("quick", json!({"n": n, "bytes": 1000}))).collect()).unwrap();
    done(&q);
    let notes: Vec<_> = ids.iter().map(|i| made(&q, *i).join("my notes.txt")).collect();
    notes.iter().for_each(|n| fs::write(n, "keep").unwrap());
    // Over budget, the queue reports both folders as left alone. One loses the odd file it does not know.
    q.set_settings(Settings { cache_budget_bytes: 0, ..quick() }).unwrap();
    fs::remove_file(notes[1].parent().unwrap().with_extension("json")).unwrap();
    q.forget(&Which::All).unwrap();
    q.close();
    drop(Queue::open(&root, None, true).unwrap());
    assert!(notes[0].exists(), "control");
    assert!(notes[1].exists(), "someone's own file was deleted at the next start");
}

#[test]
fn results_survive_a_root_written_in_other_letters() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    let id = q.add(vec![job("quick", json!({"bytes": 1000}))]).unwrap()[0];
    done(&q);
    q.pin(id, true).unwrap();
    let result = made(&q, id).join("result.bin");
    q.close();
    drop(Queue::open(&d.path().join("queue"), None, true).unwrap());
    assert!(result.exists(), "control: the same spelling keeps it");
    let q = Queue::open(&d.path().join("Queue"), None, true).unwrap();
    assert!(result.exists(), "a pinned result was deleted, and the queue says {} with cache {}", find(&q, id), q.snapshot()["cache"]);
}

#[test]
fn a_folder_that_is_not_the_queues_own_is_refused_untouched() {
    let d = tempfile::tempdir().unwrap();
    let mine = d.path().join("media");
    fs::create_dir(&mine).unwrap();
    fs::write(mine.join("video.mov"), b"precious").unwrap();
    let root = d.path().join("linked");
    fs::create_dir(&root).unwrap();
    junction(&root.join("cache"), &mine);
    assert!(Queue::open(&root, Some(quick()), true).err().unwrap().contains("a link"));
    // Linked only later, in a queue that is already ours.
    let root = d.path().join("later");
    drop(Queue::open(&root, Some(quick()), true).unwrap());
    fs::remove_dir(root.join("cache")).unwrap();
    junction(&root.join("cache"), &mine);
    assert!(Queue::open(&root, None, true).is_err());
    assert_eq!(fs::read(mine.join("video.mov")).unwrap(), b"precious");
    // Another program's file of the same name.
    let root = d.path().join("other");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("jobs.log"), "2024-12-01 printed 3 pages\n").unwrap();
    assert!(Queue::open(&root, Some(quick()), true).err().unwrap().contains("jobs.log"));
    assert_eq!(fs::read(root.join("jobs.log")).unwrap(), b"2024-12-01 printed 3 pages\n");
    // Zeros, as a power cut can leave, are no reason to refuse.
    fs::write(root.join("jobs.log"), [0; 5000]).unwrap();
    drop(Queue::open(&root, Some(quick()), true).unwrap());
}

#[test]
fn results_survive_moving_the_queue_or_reaching_it_through_a_link() {
    let d = tempfile::tempdir().unwrap();
    let (first, second, link) = (d.path().join("first"), d.path().join("second"), d.path().join("link"));
    let q = Queue::open(&first, Some(quick()), false).unwrap();
    let id = make(&q, "a", json!({}));
    q.pin(id, true).unwrap();
    let name = made(&q, id).file_name().unwrap().to_owned();
    q.close();
    fs::rename(&first, &second).unwrap();
    junction(&link, &second);
    for root in [&second, &link, &second] {
        let q = Queue::open(root, None, false).unwrap();
        assert_eq!(made(&q, id), root.join("cache").join(&name));
        assert!(made(&q, id).join("result.bin").exists());
        let same = make(&q, "a", json!({}));
        assert_eq!(find(&q, same)["cached"], true);
        // Named through the link, it is still the same result, and in use.
        let used = link.join("cache").join(&name).join("result.bin");
        let later = q.add(vec![Job { paused: true, ..job("quick", json!({"file": used, "tag": "later"})) }]).unwrap()[0];
        q.pin(id, false).unwrap();
        q.set_settings(Settings { cache_budget_bytes: 0, ..quick() }).unwrap();
        assert!(made(&q, id).join("result.bin").exists());
        q.pin(id, true).unwrap();
        q.set_settings(quick()).unwrap();
        q.cancel(&later.into()).unwrap();
    }
}
