//! The queue may delete, move or replace only what its own engines made.
mod common;
use common::*;
use media_jobs::{Job, Queue, Settings, State, Which};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, time::{Duration, Instant}};

fn steps() -> Value { json!({"steps": 12, "seconds": 0.05, "bytes": 10}) }
fn put(path: &Path) { fs::write(path, b"precious").unwrap(); }
/// Every file below a folder that still holds what a person wrote.
fn kept(folder: &Path) -> Vec<PathBuf> {
    contents(folder).into_iter().filter(|f| f.1.starts_with(b"precious")).map(|f| f.0).collect()
}
fn stop(q: &Queue, id: u64) {
    q.cancel(&id.into()).unwrap();
    until("the end", || over(q, id));
}
fn message(q: &Queue, id: u64) -> String { find(q, id)["message"].as_str().unwrap().into() }
fn folders(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root.join("cache")).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_dir()).collect()
}
/// The private folder of a job at work, once it holds some steps.
fn at_work(q: &Queue, id: u64) -> PathBuf {
    until("two steps", || find(q, id)["folder"].as_str().is_some_and(|f| Path::new(f).join("step-1").exists()));
    made(q, id)
}

/// The ways a person's file can land on or beside an engine's.
const WAYS: [&str; 5] = ["copy with its date", "write", "same size and date", "move", "new file"];
fn change(way: &str, folder: &Path) { change_file(way, folder, "step-0") }
fn change_file(way: &str, folder: &Path, name: &str) {
    let (target, mine) = (folder.join(name), folder.parent().unwrap().join("mine.tmp"));
    let old = fs::metadata(&target).unwrap();
    match way {
        "copy with its date" => {
            put(&mine);
            fs::File::options().write(true).open(&mine).unwrap().set_modified(old.modified().unwrap() - Duration::from_secs(86_400)).unwrap();
            fs::copy(&mine, &target).unwrap();
            fs::remove_file(&mine).unwrap();
        }
        "write" => put(&target),
        "same size and date" => {
            let mut text = b"precious".to_vec();
            text.resize((old.len() as usize).max(8), b' ');
            fs::write(&target, &text).unwrap();
            fs::File::options().write(true).open(&target).unwrap().set_modified(old.modified().unwrap()).unwrap();
        }
        "move" => {
            put(&mine);
            fs::rename(&mine, &target).unwrap();
        }
        _ => put(&folder.join("notes.txt")),
    }
}

#[test]
fn what_a_person_puts_in_a_private_folder_is_never_deleted_or_written_over() {
    for output in [false, true] {
        for resumable in [false, true] {
            for when in ["paused, cancelled", "paused, resumed", "busy, cancelled", "closed"] {
                // Without a way to go on from it, an untouched folder is cleared as soon as the queue opens.
                if when == "closed" && !resumable { continue }
                let d = tempfile::tempdir().unwrap();
                let (root, out) = (d.path().join("queue"), d.path().join("out"));
                let mut q = Queue::open(&root, Some(Settings { total: 5, limits: [(media_jobs::Kind::Decode, 5)].into(), ..quick() }), false).unwrap();
                let make = |n: usize| Job { resumable, ..if output { to(out.join(n.to_string()), "steps", json!({"steps": 40, "seconds": 0.25, "bytes": 10})) } else { job("steps", json!({"steps": 40, "seconds": 0.25, "bytes": 10, "n": n})) } };
                let ids = q.add((0..5).map(make).collect()).unwrap();
                let work: Vec<_> = ids.iter().map(|i| at_work(&q, *i)).collect();
                match when {
                    "closed" => q = { q.close(); Queue::open(&root, None, true).unwrap() },
                    "busy, cancelled" => {
                        let events = q.subscribe();
                        q.busy(true, None);
                        until("it to be told", || events.next(Some(Duration::from_secs(1))).is_some_and(|e| e["event"] == "busy"));
                    }
                    _ => { q.pause(&Which::All).unwrap(); }
                }
                let there: Vec<_> = work.iter().map(|w| w.exists()).collect();
                for (way, w) in WAYS.iter().zip(&work).filter(|w| w.1.exists()) { change(way, w) }
                match when {
                    "paused, resumed" => { q.resume(&Which::All).unwrap(); }
                    "closed" => { q.busy(false, None); }
                    _ => { q.cancel(&Which::All).unwrap(); }
                }
                if when.ends_with("cancelled") { until("the end", || ids.iter().all(|i| over(&q, *i))) } else { done(&q) }
                let about = format!("output {output}, resumable {resumable}, {when}");
                let states: Vec<_> = ids.iter().map(|i| state(&q, *i)).collect();
                assert!(states.iter().all(|s| *s == if when.ends_with("cancelled") { State::Cancelled } else { State::Finished }), "{about}: {states:?}");
                q.close();
                for _ in 0..2 { drop(Queue::open(&root, Some(Settings { cache_budget_bytes: 0, ..quick() }), false).unwrap()) }
                for (n, ((way, w), _)) in WAYS.iter().zip(&work).zip(&there).enumerate().filter(|t| *t.1.1) {
                    // A file added beside the engine's goes along when the finished folder is moved.
                    let went = output && when == "paused, resumed" && *way == "new file";
                    assert_eq!(kept(if went { out.join(n.to_string()) } else { w.clone() }.as_path()).len(), 1, "{about}, {way}");
                }
                assert!(there.iter().all(|t| *t), "{about}");
            }
        }
    }
}

/// Whether a folder's list has a hash for this file, so that a new try can go on from it.
fn hashed(folder: &Path, name: &str) -> bool {
    let list: Value = fs::read(folder.with_extension("json")).ok().and_then(|l| serde_json::from_slice(&l).ok()).unwrap_or_default();
    list["items"].as_array().is_some_and(|all| all.iter().any(|i| i["path"] == name && i["sha256"] != ""))
}

#[test]
fn a_persons_file_survives_a_kill_and_the_restart() {
    for resumable in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let (root, out) = (d.path().join("queue"), d.path().join("out"));
        let mut p = Program::start(&root, &[]);
        p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0, "total": 10, "limits": {"decode": 10}}}));
        // Long enough that none is finished before the kill, also on a busy PC.
        let jobs: Vec<Value> = (0..10).map(|n| if n < 5 {
            json!({"engine": engine(), "preset": "steps", "config": {"steps": 100, "seconds": 0.3, "n": n}, "cache": true, "resumable": resumable})
        } else {
            json!({"engine": engine(), "preset": "steps", "config": {"steps": 100, "seconds": 0.3, "bytes": 10}, "output": out.join(n.to_string()), "resumable": resumable})
        }).collect();
        p.say(json!({"do": "add", "jobs": jobs}));
        until("steps", || root.join("cache").is_dir() && folders(&root).iter().filter(|f| f.join("step-9").exists()
            && (!resumable || hashed(f, "step-1"))).count() == 10);
        p.child.kill().unwrap();
        p.child.wait().unwrap();
        let work = folders(&root);
        for (n, w) in work.iter().enumerate() { change(WAYS[n % 5], w) }
        let q = Queue::open(&root, None, false).unwrap();
        done(&q);
        // A kill can also leave half a list, which is named too.
        until("the sweep", || work.iter().all(|w| q.snapshot()["left_alone"].as_array().unwrap().contains(&json!(w))));
        for id in 1..=10 {
            assert_eq!((state(&q, id), made(&q, id).join("receipt.json").exists()), (State::Finished, true), "{}", find(&q, id));
            // Only what an engine made, and what still is what it made, was gone on from.
            assert!(kept(&made(&q, id)).is_empty());
            let engines: std::collections::HashSet<_> = (0..40).map(|n| fs::read(made(&q, id).join(format!("step-{n}"))).unwrap()).collect();
            assert_eq!(engines.len(), 1 + resumable as usize, "resumable {resumable}: {}", find(&q, id));
        }
        assert_eq!(kept(&root.join("cache")).len(), 10, "resumable {resumable}");
        assert!(message(&q, 1).contains("left alone"), "{}", message(&q, 1));
    }
}

#[test]
fn a_place_that_is_taken_is_never_written_to() {
    for resumable in [false, true] {
        for what in ["files", "empty", "file", "link"] {
            for when in ["before", "during", "between tries"] {
                let d = tempfile::tempdir().unwrap();
                let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
                let (out, film) = (d.path().join("out"), d.path().join("film"));
                fs::create_dir(&film).unwrap();
                put(&film.join("a.mov"));
                let take = || match what {
                    "file" => put(&out),
                    "link" => junction(&out, &film),
                    _ => {
                        fs::create_dir(&out).unwrap();
                        if what == "files" { ["result.bin", "receipt.json", "step-0"].iter().for_each(|f| put(&out.join(f))) }
                    }
                };
                if when == "before" { take() }
                let id = q.add(vec![Job { resumable, ..to(out.clone(), "steps", if when == "before" { steps() } else { json!({"steps": 40, "seconds": 0.25, "bytes": 10}) }) }]).unwrap()[0];
                if when != "before" {
                    at_work(&q, id);
                    assert!(!out.exists(), "nothing appears there before it is finished");
                }
                match when {
                    "during" => take(),
                    "between tries" => {
                        stop(&q, id);
                        take();
                        q.retry(&id.into()).unwrap();
                    }
                    _ => {}
                }
                done(&q);
                let about = format!("{what}, {when}, resumable {resumable}: {}", find(&q, id));
                match what {
                    "file" => assert_eq!(fs::read(&out).unwrap(), b"precious", "{about}"),
                    "link" => assert_eq!(contents(&film).len(), 1, "{about}"),
                    "files" => assert_eq!((kept(&out).len(), contents(&out).len()), (3, 3), "{about}"),
                    _ => assert_eq!(fs::read_dir(&out).unwrap().count(), 0, "{about}"),
                }
                if when == "during" {
                    assert_eq!((state(&q, id), made(&q, id)), (State::Finished, d.path().join("out (2)")), "{about}");
                    assert_eq!(fs::read(d.path().join("out (2)/result.bin")).unwrap(), [7; 10]);
                } else {
                    assert!(state(&q, id) == State::Failed && message(&q, id).contains("Choose a new one"), "{about}");
                }
            }
        }
    }
}

#[test]
fn a_result_is_put_in_its_place_whole_with_the_right_paths() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    for other_drive in [false, true] {
        q.pretend_outputs_are_on_another_drive(other_drive);
        let out = d.path().join(format!("deep {other_drive}/out"));
        let id = q.add(vec![to(out.clone(), "steps", steps())]).unwrap()[0];
        done(&q);
        assert_eq!((state(&q, id), made(&q, id)), (State::Finished, out.clone()), "{}", find(&q, id));
        let receipt: Value = serde_json::from_slice(&fs::read(out.join("receipt.json")).unwrap()).unwrap();
        assert_eq!(fs::read(receipt["output"].as_str().unwrap()).unwrap(), [7; 10]);
        assert_eq!(contents(&out).len(), 12 + 3, "{:?}", contents(&out).keys());
        // Nothing stays beside it or behind.
        until("the sweep", || fs::read_dir(out.parent().unwrap()).unwrap().count() == 1 && fs::read_dir(root.join("cache")).unwrap().count() == 0);
    }
}

/// Killed at the worst moments of putting a result in its place.
#[test]
fn a_finished_result_is_delivered_after_a_crash_without_doing_the_work_again() {
    for when in ["moved, not saved", "listed, not moved"] {
        let d = tempfile::tempdir().unwrap();
        let (root, out, file) = (d.path().join("queue"), d.path().join("out"), d.path().join("log"));
        let q = Queue::open(&root, Some(quick()), false).unwrap();
        // Nothing is cleared away while this is on, so the list stays to be read.
        q.busy(true, Some(media_jobs::Busy::Continue));
        let id = q.add(vec![to(out.clone(), "quick", tagged("a", &file, 0.5))]).unwrap()[0];
        until("a start", || !log(&file).is_empty());
        let work = made(&q, id);
        std::thread::sleep(Duration::from_millis(50));
        let saved = fs::read(root.join("jobs.log")).unwrap();
        done(&q);
        let list = fs::read(work.with_extension("json")).unwrap();
        q.close();
        fs::write(root.join("jobs.log"), &saved).unwrap();
        fs::write(work.with_extension("json"), &list).unwrap();
        if when == "listed, not moved" { fs::rename(&out, &work).unwrap() }
        let q = Queue::open(&root, None, false).unwrap();
        done(&q);
        assert_eq!((state(&q, id), made(&q, id), log(&file).len()), (State::Finished, out.clone(), 2), "{when}: {}", find(&q, id));
        assert!(out.join("receipt.json").exists() && !d.path().join("out (2)").exists());
    }
}

#[test]
fn a_result_that_cannot_be_put_in_its_place_is_kept_and_delivered_later() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let (shelf, file) = (d.path().join("shelf"), d.path().join("log"));
    put(&shelf); // a file where a folder has to be
    let id = q.add(vec![to(shelf.join("out"), "quick", tagged("a", &file, 0.1))]).unwrap()[0];
    done(&q);
    assert!(state(&q, id) == State::Failed && message(&q, id).contains("The result is finished, but cannot be put in"), "{}", find(&q, id));
    q.close();
    let q = Queue::open(&root, None, false).unwrap();
    fs::remove_file(&shelf).unwrap();
    q.retry(&id.into()).unwrap();
    done(&q);
    assert_eq!((state(&q, id), log(&file).len()), (State::Finished, 2), "the engine ran once: {}", find(&q, id));
    assert!(shelf.join("out/receipt.json").exists());
}

/// A film beside the output folder may have the same name. When the result has to go to another
/// folder than the one first asked for, its receipt still has to name that film.
#[test]
fn a_receipt_keeps_naming_a_source_called_like_the_output_folder() {
    for end in ["", r"\"] {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
        let shelf = d.path().join("shelf");
        let (trip, film) = (shelf.join("trip"), shelf.join("trip.mp4"));
        put(&shelf); // the disk is away
        let id = q.add(vec![to(format!("{}{end}", trip.display()).into(), "quick", json!({"bytes": 10, "tag": film}))]).unwrap()[0];
        done(&q);
        assert!(message(&q, id).contains("The result is finished, but cannot be put in"), "{}", find(&q, id));
        // It is back, and someone made the folder in the meantime.
        fs::remove_file(&shelf).unwrap();
        fs::create_dir_all(&trip).unwrap();
        put(&film);
        q.retry(&id.into()).unwrap();
        done(&q);
        let second = shelf.join("trip (2)");
        assert_eq!((state(&q, id), made(&q, id)), (State::Finished, second.clone()), "{}", find(&q, id));
        let receipt: Value = serde_json::from_slice(&fs::read(second.join("receipt.json")).unwrap()).unwrap();
        assert_eq!(receipt, json!({"tag": film, "output": second.join("result.bin")}), "asked for with {end:?} at the end");
    }
}

#[test]
fn only_whole_paths_in_a_receipt_are_readdressed() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("receipt.json");
    // Each as it stands in the receipt, and as it has to be once R:\my\trip is R:\my\trip (2).
    let cases = [
        (r"R:\\my\\trip", r"R:\\my\\trip (2)"),
        (r"R:\\my\\trip\\a.mp4", r"R:\\my\\trip (2)\\a.mp4"),
        (r"R:\\my\\trip/a.mp4", r"R:\\my\\trip (2)/a.mp4"),
        ("R:/my/trip", "R:/my/trip (2)"),
        ("R:/my/trip/a.mp4", "R:/my/trip (2)/a.mp4"),
        (r"R:/my/trip\\a.mp4", r"R:/my/trip (2)\\a.mp4"),
        (r#"-i \"R:\\my\\trip\" -i \"R:\\my\\trip.mp4\""#, r#"-i \"R:\\my\\trip (2)\" -i \"R:\\my\\trip.mp4\""#),
        (r"R:\\my\\trip\\R:\\my\\trip.mp4", r"R:\\my\\trip (2)\\R:\\my\\trip.mp4"),
    ];
    let others = [".mp4", " (2)", " (2)/a.mp4", r" (2)\\a.mp4", "-b/a.mp4", "s", "é.mp4", r"\u00e9.mp4"];
    let others = others.iter().flat_map(|o| [format!(r"R:\\my\\trip{o}"), format!("R:/my/trip{o}")]);
    let cases: Vec<_> = cases.iter().map(|c| (c.0.to_string(), c.1.to_string())).chain(others.map(|o| (o.clone(), o))).collect();
    let text = |side: fn(&(String, String)) -> &String| format!("{{\"n\": 1.50, \"paths\": [\n  \"{}\"\n]}}", cases.iter().map(side).cloned().collect::<Vec<_>>().join("\",\n  \""));
    for (from, to) in [(r"R:\my\trip", r"R:\my\trip (2)"), (r"R:\my\trip\", r"R:\my\trip (2)\")] {
        fs::write(&file, text(|c| &c.0)).unwrap();
        serde_json::from_str::<Value>(&text(|c| &c.0)).unwrap();
        media_jobs::cache::readdress(d.path(), Path::new(from), Path::new(to)).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), text(|c| &c.1), "{from}");
    }
}

#[test]
fn trying_again_goes_on_in_a_new_folder_from_what_was_finished() {
    let d = tempfile::tempdir().unwrap();
    let (root, file) = (d.path().join("queue"), d.path().join("log"));
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    for resumable in [false, true] {
        let work = json!({"steps": 12, "seconds": 0.1, "tag": resumable.to_string(), "log": file});
        let id = q.add(vec![Job { resumable, ..job("steps", work) }]).unwrap()[0];
        let first = at_work(&q, id);
        q.pause(&id.into()).unwrap();
        // Ended from outside, as by the task manager.
        let ended = std::process::Command::new("taskkill").args(["/F", "/PID", &log(&file).last().unwrap().2.to_string()]).output().unwrap();
        assert!(ended.status.success(), "{ended:?}");
        until("the end of it", || find(&q, id)["message"].as_str().unwrap().contains("unexpectedly"));
        q.resume(&id.into()).unwrap();
        done(&q);
        assert_ne!(made(&q, id), first);
        let engines: std::collections::HashSet<_> = (0..12).map(|n| fs::read(made(&q, id).join(format!("step-{n}"))).unwrap()).collect();
        assert_eq!((state(&q, id), engines.len()), (State::Finished, 1 + resumable as usize), "{}", find(&q, id));
        until("the first folder to go", || !first.exists() && !first.with_extension("json").exists());
    }
}

#[test]
fn a_file_added_while_the_engine_runs_is_not_counted_as_a_result() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let ids = q.add([false, true].map(|resumable| Job { resumable, ..job("steps", json!({"steps": 30, "seconds": 0.05, "n": resumable})) }).into()).unwrap();
    for id in &ids { put(&at_work(&q, *id).join("notes.txt")) }
    done(&q);
    assert!(ids.iter().all(|i| state(&q, *i) == State::Finished));
    let again = q.add([false, true].map(|resumable| Job { resumable, ..job("steps", json!({"steps": 300, "seconds": 0.05, "n": resumable})) }).into()).unwrap();
    for id in &again { put(&at_work(&q, *id).join("notes.txt")) }
    let events = q.subscribe();
    q.cancel(&Which::All).unwrap();
    until("the end", || again.iter().all(|i| over(&q, *i) && message(&q, *i).contains("left alone")));
    assert!(std::iter::from_fn(|| events.next(Some(Duration::ZERO))).any(|e| e["event"] == "cache" && !e["left_alone"].as_array().is_none_or(Vec::is_empty)));
    q.set_settings(Settings { cache_budget_bytes: 0, ..quick() }).unwrap();
    q.close();
    drop(Queue::open(&root, None, true).unwrap());
    assert_eq!(kept(&root).len(), 4);
}

/// Fresh ways to change a finished result, each of which once passed for the queue's own file.
#[test]
fn a_finished_result_someone_changed_is_never_removed() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let ids = q.add((0..5).map(|n| job("steps", json!({"steps": 2, "seconds": 0.01, "n": n}))).collect()).unwrap();
    done(&q);
    let made: Vec<_> = ids.iter().map(|i| made(&q, *i)).collect();
    for (way, f) in WAYS.iter().zip(&made) { change(way, f) }
    q.set_settings(Settings { cache_budget_bytes: 0, ..quick() }).unwrap();
    until("all to be named", || q.snapshot()["left_alone"].as_array().unwrap().len() == 5);
    q.close();
    drop(Queue::open(&root, None, false).unwrap());
    for (way, f) in WAYS.iter().zip(&made) { assert_eq!(kept(f).len(), 1, "{way}") }
    // Once the person has deleted one, the queue forgets it.
    fs::remove_dir_all(&made[0]).unwrap();
    let q = Queue::open(&root, None, false).unwrap();
    until("four", || q.snapshot()["left_alone"].as_array().unwrap().len() == 4 && !made[0].with_extension("json").exists());
}

#[test]
fn copies_of_results_and_other_folders_in_the_queues_own_folder_stay() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let id = q.add(vec![job("quick", json!({"bytes": 1000}))]).unwrap()[0];
    done(&q);
    let result = made(&q, id);
    q.close();
    // Exact copies with their dates, also with a name as the queue would choose, and with the list.
    let copies = ["trash/1", "cache/2024-12", "cache/0123456789abcdef0123456789abcdef"].map(|n| root.join(n));
    for to in &copies {
        fs::create_dir_all(to).unwrap();
        for f in ["result.bin", "receipt.json"] {
            fs::copy(result.join(f), to.join(f)).unwrap();
            fs::File::options().write(true).open(to.join(f)).unwrap().set_modified(fs::metadata(result.join(f)).unwrap().modified().unwrap()).unwrap();
        }
    }
    fs::copy(result.with_extension("json"), copies[2].with_extension("json")).unwrap();
    fs::create_dir_all(root.join("trash/wedding/photos")).unwrap();
    fs::create_dir(d.path().join("films")).unwrap();
    junction(&root.join(r"trash\films"), &d.path().join("films"));
    for name in ["jobs.new", "trash/wedding/video.mov", "trash/video.mov", "cache/holiday.json"] { put(&root.join(name)); }
    let q = Queue::open(&root, Some(Settings { cache_budget_bytes: 0, ..quick() }), false).unwrap();
    q.add(vec![job("error", json!({}))]).unwrap();
    done(&q);
    until("the result itself to go", || !result.exists());
    q.close();
    drop(Queue::open(&root, None, true).unwrap());
    for to in &copies { assert_eq!(contents(to).len(), 2, "{to:?}") }
    assert_eq!(kept(&root).len(), 4, "{:?}", kept(&root));
    for name in ["films", "wedding/photos"] { assert!(root.join("trash").join(name).exists(), "{name}"); }
}

#[test]
fn a_job_list_that_may_be_someone_elses_is_never_lost() {
    for text in [&b"1234"[..], b"1234567890\n", b"my own log\n", b"0123456789abcdef my build notes\n", b"deadbeef"] {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("jobs.log"), text).unwrap();
        let opened = Queue::open(d.path(), Some(quick()), true).is_ok();
        assert!(fs::read_dir(d.path()).unwrap().flatten().any(|f| f.path().is_file() && fs::read(f.path()).is_ok_and(|t| t == text)), "{text:?}, opened {opened}");
    }
}

/// From before folders had random names. The jobs stay known, and nothing of them is deleted.
#[test]
fn the_list_of_an_earlier_version_opens_and_its_folders_stay() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let id = q.add(vec![job("quick", json!({"bytes": 1000}))]).unwrap()[0];
    done(&q);
    let old = root.join("cache").join("1-1");
    fs::rename(made(&q, id), &old).unwrap();
    q.close();
    rewrite(&root.join("jobs.log"), |v| {
        for path in ["/add/0", "/set", "/cache"] {
            if let Some(rec) = v.pointer_mut(path) {
                rec["folder"] = json!(old);
                rec.as_object_mut().unwrap().retain(|k, _| k != "work" && k != "half");
            }
        }
        true
    });
    let q = Queue::open(&root, Some(Settings { cache_budget_bytes: 0, ..quick() }), false).unwrap();
    assert_eq!((state(&q, id), old.join("result.bin").exists()), (State::Finished, true));
    until("it to be named", || q.snapshot()["left_alone"] == json!([old]));
}

#[test]
fn started_is_said_only_once_there_is_an_engine() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    q.pretend_starting_is_slow(Duration::from_millis(1500));
    let file = d.path().join("log");
    let events = q.subscribe();
    let begin = Instant::now();
    let work = || job("quick", tagged("a", &file, 0.2));
    q.add(vec![work()]).unwrap();
    let heard = |change: &str| std::iter::from_fn(|| events.next(Some(Duration::from_secs(60)))).take_while(|e| e["change"] != change).filter(|e| e["change"] == "started").count();
    heard("started");
    assert!(begin.elapsed() >= Duration::from_millis(1500), "said after {:?}, before Windows started anything", begin.elapsed());
    heard("finished");
    // An engine that is not there never starts.
    let copy = d.path().join("gone.exe");
    fs::copy(engine(), &copy).unwrap();
    q.add(vec![Job { engine: copy.to_str().unwrap().into(), paused: true, ..job("quick", json!({})) }]).unwrap();
    fs::remove_file(&copy).unwrap();
    q.resume(&Which::All).unwrap();
    assert_eq!(heard("failed"), 0);
}

/// How an engine can be held, and let go again.
const HOLDS: [&str; 4] = ["recording", "recording, then slow", "settings", "pause"];
fn hold(q: &Queue, how: &str) {
    let events = q.subscribe();
    match how {
        "settings" => {
            q.set_settings(Settings { busy: [(media_jobs::Kind::Decode, media_jobs::Busy::Continue)].into(), ..q.settings() }).unwrap();
            q.busy(true, None);
            q.set_settings(Settings { busy: [(media_jobs::Kind::Decode, media_jobs::Busy::Suspend)].into(), ..q.settings() }).unwrap();
        }
        "pause" => { q.pause(&Which::All).unwrap(); }
        _ => {
            q.busy(true, None);
            until("it to be told", || events.next(Some(Duration::from_secs(1))).is_some_and(|e| e["event"] == "busy" && e["on"] == true));
        }
    }
}
fn release(q: &Queue, how: &str) {
    match how {
        "settings" => q.set_settings(Settings { busy: [(media_jobs::Kind::Decode, media_jobs::Busy::Continue)].into(), ..q.settings() }).unwrap(),
        "pause" => { q.resume(&Which::All).unwrap(); }
        "recording" => { q.busy(false, None); }
        _ => { q.busy(true, Some(media_jobs::Busy::Slow)); }
    }
}
fn roomy(total: u32) -> Settings {
    Settings { total, limits: [(media_jobs::Kind::Decode, total)].into(), ..quick() }
}
/// Everything a queue does later that could delete something: clean up now, and at two more starts.
fn clean_up(q: Queue, root: &Path) -> Queue {
    q.busy(false, None);
    q.set_settings(Settings { cache_budget_bytes: 0, ..q.settings() }).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    q.close();
    for _ in 0..2 {
        let q = Queue::open(root, None, false).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        q.close();
    }
    Queue::open(root, None, false).unwrap()
}

#[test]
fn a_file_changed_during_any_kind_of_hold_is_kept_and_named() {
    for how in HOLDS {
        for (output, resumable) in [(false, false), (false, true), (true, false)] {
            for cancel in [true, false] {
                let d = tempfile::tempdir().unwrap();
                let root = d.path().join("queue");
                let q = Queue::open(&root, Some(roomy(5)), false).unwrap();
                let make = |n: usize| {
                    let config = json!({"steps": if cancel { 60 } else { 12 }, "seconds": 0.2, "bytes": 10, "n": n});
                    Job { resumable, ..if output { to(d.path().join(n.to_string()), "steps", config) } else { job("steps", config) } }
                };
                let ids = q.add((0..5).map(make).collect()).unwrap();
                let work: Vec<_> = ids.iter().map(|i| at_work(&q, *i)).collect();
                hold(&q, how);
                for (way, w) in WAYS.iter().zip(&work) { change(way, w) }
                release(&q, how);
                if cancel {
                    std::thread::sleep(Duration::from_millis(600)); // it goes on, or would
                    q.cancel(&Which::All).unwrap();
                    until("the end", || ids.iter().all(|i| over(&q, *i)));
                } else {
                    done(&q);
                    assert!(ids.iter().all(|i| state(&q, *i) == State::Finished), "{}", q.snapshot());
                }
                let about = format!("{how}, output {output}, resumable {resumable}, cancel {cancel}");
                let q = clean_up(q, &root);
                for (way, w) in WAYS.iter().zip(&work[..4]) { assert!(w.exists() && kept(w).len() == 1, "deleted: {about}, {way}") }
                until("all to be named", || {
                    let named = q.snapshot()["left_alone"].to_string();
                    work[..4].iter().all(|w| named.contains(&*w.file_name().unwrap().to_string_lossy()))
                });
                q.close();
                assert_eq!(kept(d.path()).len(), 5, "{about}: {:?}", kept(d.path()));
            }
        }
    }
}

#[test]
fn a_file_the_engine_still_has_open_is_kept_when_someone_changes_it() {
    for how in ["pause", "recording"] {
        for then in ["cancel", "go on", "cancel while held"] {
            let d = tempfile::tempdir().unwrap();
            let root = d.path().join("queue");
            let q = Queue::open(&root, Some(roomy(4)), false).unwrap();
            let ids = q.add((0..4).map(|n| job("open", json!({"steps": if then == "go on" { 15 } else { 80 }, "seconds": 0.2, "n": n}))).collect()).unwrap();
            let work: Vec<_> = ids.iter().map(|i| at_work(&q, *i)).collect();
            hold(&q, how);
            // The last way is a new file, which needs no engine that has it open.
            for (way, w) in WAYS.iter().zip(&work) {
                change_file(way, w, "result.bin");
                assert_eq!(kept(w).len(), 1, "{way} has to land");
            }
            if then != "cancel while held" { release(&q, how) }
            if then == "go on" { done(&q) } else {
                if then == "cancel" { std::thread::sleep(Duration::from_millis(600)) }
                q.cancel(&Which::All).unwrap();
                until("the end", || ids.iter().all(|i| over(&q, *i)));
            }
            let q = clean_up(q, &root);
            assert!(work.iter().all(|w| w.exists()), "{how}, {then}");
            until("all to be named", || q.snapshot()["left_alone"].as_array().unwrap().len() == 4);
            let named = q.snapshot()["left_alone"].to_string();
            for (way, w) in WAYS.iter().zip(&work) {
                assert!(w.exists() && kept(w).len() == 1, "{how}, {then}, {way}");
                assert!(named.contains(&*w.file_name().unwrap().to_string_lossy()), "{how}, {then}, {way}: {named}");
            }
        }
    }
}

/// The other side of it: engines nobody touched go on, and leave nothing behind.
#[test]
fn holding_and_letting_go_disturbs_nothing_by_itself() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(roomy(4)), false).unwrap();
    let make = |steps: u32| vec![
        job("steps", json!({"steps": steps, "seconds": 0.02})),
        Job { resumable: true, ..job("steps", json!({"steps": steps, "seconds": 0.02, "n": 1})) },
        job("open", json!({"steps": steps, "seconds": 0.02})),
        job("open", json!({"steps": steps / 4, "seconds": 0.01, "part": 1 << 20})),
    ];
    let ids = q.add(make(400)).unwrap();
    ids.iter().for_each(|i| drop(at_work(&q, *i)));
    for n in 0..24 {
        let how = HOLDS[n % 4];
        hold(&q, how);
        std::thread::sleep(Duration::from_millis(40));
        release(&q, how);
        std::thread::sleep(Duration::from_millis(60));
        q.busy(false, None);
    }
    done(&q);
    for id in &ids {
        let j = find(&q, *id);
        assert!(j["state"] == "finished" && j["attempt"] == 1, "{j}");
    }
    let ids = q.add(make(4000)).unwrap();
    let work: Vec<_> = ids.iter().map(|i| at_work(&q, *i)).collect();
    hold(&q, "recording");
    q.cancel(&Which::All).unwrap();
    until("the end", || ids.iter().all(|i| over(&q, *i)));
    q.busy(false, None);
    until("the folders to go", || work.iter().all(|w| !w.exists()));
    assert_eq!(q.snapshot()["left_alone"], json!([]));
}

#[test]
fn a_finished_result_that_cannot_be_delivered_is_never_deleted() {
    for then in ["forgotten", "trimmed", "cancelled", "odd receipt, forgotten"] {
        let d = tempfile::tempdir().unwrap();
        let (root, shelf, file) = (d.path().join("queue"), d.path().join("shelf"), d.path().join("log"));
        let settings = Settings { first_delay_seconds: if then == "cancelled" { 60. } else { 0.05 }, history: if then == "trimmed" { 1 } else { 1000 }, ..quick() };
        let q = Queue::open(&root, Some(settings), false).unwrap();
        put(&shelf); // a file where a folder has to be
        let odd = then.starts_with("odd");
        let output = if odd { d.path().join("free") } else { shelf.join("out") };
        let events = q.subscribe();
        let id = q.add(vec![to(output.clone(), "quick", json!({"bytes": 5000, "log": file, "odd_receipt": odd}))]).unwrap()[0];
        until("a failed delivery", || message(&q, id).contains("The result is finished, but cannot be put in"));
        if then != "cancelled" { done(&q) }
        assert_eq!(log(&file).len(), 2, "the engine ran once");
        let there = |root: &Path| contents(&root.join("cache")).into_iter().filter(|f| f.1 == [7; 5000]).map(|f| f.0.parent().unwrap().to_path_buf()).collect::<Vec<_>>();
        let work = there(&root).pop().expect("the result");
        let said = message(&q, id);
        match then {
            "trimmed" => {
                q.add((0..3).map(|n| job("error", json!({"n": n}))).collect()).unwrap();
                done(&q);
                assert!(!q.snapshot()["jobs"].as_array().unwrap().iter().any(|j| j["id"] == id));
            }
            "cancelled" => {
                stop(&q, id);
            }
            _ => { q.forget(&id.into()).unwrap(); }
        }
        let named = q.snapshot()["left_alone"].clone();
        let told = std::iter::from_fn(|| events.next(Some(Duration::ZERO))).any(|e| e["event"] == "cache" && e["left_alone"] == json!([work]));
        let q = clean_up(q, &root);
        assert!(work.exists(), "deleted: {then}");
        assert!(said.contains(&*work.to_string_lossy()), "it says where the result is: {said}");
        assert_eq!((named, told), (json!([work]), true), "{then}");
        assert_eq!((there(&root), q.snapshot()["left_alone"].clone()), (vec![work.clone()], json!([work])), "{then}");
        q.close();
        // Once a person has moved it away, nothing of it is left.
        fs::rename(&work, d.path().join("rescued")).unwrap();
        let q = Queue::open(&root, None, false).unwrap();
        until("its list to go", || q.snapshot()["left_alone"] == json!([]) && !work.with_extension("json").exists());
    }
}

/// Unfinished work of a forgotten job is still cleared away, and so is a result that was delivered late.
#[test]
fn what_is_no_finished_result_or_was_delivered_is_still_cleared_away() {
    let d = tempfile::tempdir().unwrap();
    let (root, shelf) = (d.path().join("queue"), d.path().join("shelf"));
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    q.pretend_outputs_are_on_another_drive(true);
    put(&shelf);
    let late = q.add(vec![to(shelf.join("out"), "quick", json!({"bytes": 5000}))]).unwrap()[0];
    let failed = q.add(vec![Job { resumable: true, ..to(d.path().join("b"), "error", json!({})) }]).unwrap()[0];
    done(&q);
    assert_eq!((state(&q, late), state(&q, failed)), (State::Failed, State::Failed));
    fs::remove_file(&shelf).unwrap();
    q.retry(&late.into()).unwrap();
    done(&q);
    assert_eq!((state(&q, late), fs::read(shelf.join("out/result.bin")).unwrap()), (State::Finished, vec![7; 5000]));
    q.forget(&Which::All).unwrap();
    until("the sweep", || fs::read_dir(root.join("cache")).unwrap().count() == 0);
    assert_eq!(q.snapshot()["left_alone"], json!([]));
}
