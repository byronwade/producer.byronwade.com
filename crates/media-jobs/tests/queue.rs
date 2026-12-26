mod common;
use common::*;
use media_jobs::{Busy, Job, Kind, Priority, Queue, Settings, State, Which};
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::{collections::HashMap, fs, path::PathBuf, io::{BufRead, Write}, process::{Command, Stdio}, time::{Duration, Instant}};

fn open(settings: Settings) -> (tempfile::TempDir, Queue) {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(settings), false).unwrap();
    (d, q)
}

#[test]
fn four_hundred_short_jobs_each_run_once_within_the_limit() {
    let (d, q) = open(quick());
    let file = d.path().join("log");
    const N: usize = 400;
    let begin = Instant::now();
    let ids = q.add((0..N).map(|i| job("quick", tagged(i, &file, 0.))).collect()).unwrap();
    let added = begin.elapsed();
    done(&q);
    println!("{N} jobs, 4 at a time: accepted in {added:?}, finished in {:?}", begin.elapsed());
    assert!(ids.iter().all(|id| state(&q, *id) == State::Finished));
    let (mut now, mut most, mut starts) = (0i32, 0, HashMap::new());
    for (mark, tag, _) in log(&file) {
        if mark == "start" { now += 1; *starts.entry(tag).or_insert(0) += 1 } else { now -= 1 }
        most = most.max(now);
    }
    assert_eq!((starts.len(), starts.values().max()), (N, Some(&1)));
    assert!((2..=4).contains(&most), "{most} at once");
}

/// The queue's own cost, against starting the same engine directly. Pairs are interleaved,
/// so a change in what else the PC is doing touches both sides alike.
#[test]
#[ignore = "a measurement: cargo test --test queue -- --ignored overhead --nocapture"]
fn overhead_per_job() {
    let d = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-jobs")).arg("serve").arg(d.path().join("queue")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut stdin, mut out) = (c.stdin.take().unwrap(), std::io::BufReader::new(c.stdout.take().unwrap()).lines());
    let mut wait = |change: &str| loop {
        let v: Value = serde_json::from_str(&out.next().unwrap().unwrap()).unwrap();
        if v["change"] == change || v["event"] == change { return v["time_ms"].as_f64().unwrap_or(0.) }
    };
    writeln!(stdin, "{}", json!({"do": "settings", "settings": {"keep_free_bytes": 0}})).unwrap();
    wait("reply");
    let cpu = |pid: u32| -> f64 {
        let o = Command::new("powershell").args(["-NoProfile", "-Command", &format!("(Get-Process -Id {pid}).CPU")]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
    };
    let clock = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() * 1000.;
    let mut steps = [const { Vec::new() }; 4];
    let (mut direct, mut hidden, mut queued, start) = (Vec::new(), Vec::new(), Vec::new(), cpu(c.id()));
    const N: usize = 100;
    for i in 0..N {
        // As a program with its own console would start it, then without a window, as Studio must.
        for (flags, times) in [(0, &mut direct), (0x0800_0000, &mut hidden)] {
            let begin = Instant::now();
            let folder = d.path().join(format!("bare-{i}-{flags}"));
            fs::create_dir(&folder).unwrap();
            let mut b = Command::new(engine()).creation_flags(flags).arg("quick").arg(&folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            write!(b.stdin.take().unwrap(), "{}", json!({"n": i})).unwrap();
            assert!(b.wait_with_output().unwrap().status.success());
            times.push(begin.elapsed().as_secs_f64() * 1000.);
        }
        let (begin, sent) = (Instant::now(), clock());
        writeln!(stdin, "{}", json!({"do": "add", "jobs": [{"engine": engine(), "preset": "quick", "output": d.path().join(format!("queued-{i}")), "config": {"n": i}}]})).unwrap();
        let times = [sent, wait("added"), wait("started"), wait("finished"), clock()];
        queued.push(begin.elapsed().as_secs_f64() * 1000.);
        for (step, t) in steps.iter_mut().zip(times.windows(2)) { step.push(t[1] - t[0]) }
    }
    let used = (cpu(c.id()) - start) * 1000. / N as f64;
    let mut extra: Vec<f64> = queued.iter().zip(&hidden).map(|(q, d)| q - d).collect();
    for v in [&mut direct, &mut hidden, &mut queued, &mut extra] { v.sort_by(f64::total_cmp) }
    println!("{N} rounds: direct {:.1} ms, direct without a window {:.1} ms, queued {:.1} ms, middle difference of the last two {:.1} ms; the queue process used {used:.2} ms of processor time per job",
        direct[N / 2], hidden[N / 2], queued[N / 2], extra[N / 2]);
    let middle = steps.map(|mut v| { v.sort_by(f64::total_cmp); v[N / 2].round() });
    println!("middle ms: saved {}, started {}, engine from start to end {}, heard {}", middle[0], middle[1], middle[2], middle[3]);
    let _ = c.kill();
    let _ = c.wait();
}

#[test]
fn limits_hold_for_each_kind_and_for_work_that_needs_two() {
    let (d, q) = open(quick());
    let file = d.path().join("log");
    let sets: [&[Kind]; 4] = [&[Kind::Render], &[Kind::Gpu], &[Kind::Render, Kind::Gpu], &[Kind::Speech]];
    q.add((0..16).map(|i| Job { kind: sets[i % 4].to_vec(), ..job("quick", tagged(format!("{}-{i}", i % 4), &file, 1.5)) }).collect()).unwrap();
    done(&q);
    assert!(q.snapshot()["jobs"].as_array().unwrap().iter().all(|j| j["active_seconds"].as_f64().unwrap() > 0.2), "time worked stays visible");
    let mut on = [0; 4];
    let mut together = 0;
    for (mark, tag, _) in log(&file) {
        on[tag[..1].parse::<usize>().unwrap()] += if mark == "start" { 1 } else { -1 };
        assert!(on[0] + on[2] <= 1 && on[1] + on[2] <= 1 && on[3] <= 1, "{on:?}");
        together = together.max(on.iter().sum::<i32>());
    }
    assert_eq!(together, 3, "different kinds should overlap");
}

#[test]
fn failures_are_explained_and_only_retried_when_that_can_help() {
    let (d, q) = open(quick());
    let count = d.path().join("count");
    let make = |p: &str| job(p, json!({"tag": p, "fail": 2, "count": count}));
    let ids = q.add(vec![make("error"), make("crash"), make("garbage"), make("flaky"), make("huge"), make("orphan"), make("full"),
        Job { config: json!({"x": 1}), ..Job { preset: "nonsense".into(), ..make("quick") } }]).unwrap();
    done(&q);
    let seen: Vec<Value> = ids.iter().map(|id| find(&q, *id)).collect();
    for j in &seen { println!("{} after {} tries: {} {}", j["preset"], j["attempt"], j["state"], j["message"]) }
    let expect = [("failed", 1, "no sound"), ("failed", 3, "stopped unexpectedly"), ("failed", 3, "without a result"), ("finished", 3, ""),
        ("finished", 1, ""), ("finished", 1, ""), ("failed", 5, "disk was full"), ("failed", 3, "unknown preset")];
    for (j, (state, tries, text)) in seen.iter().zip(expect) {
        assert!(j["state"] == state && j["attempt"] == tries && j["message"].as_str().unwrap().contains(text), "{j}");
    }
    let receipt = |i: usize| -> Value { serde_json::from_slice(&fs::read(std::path::Path::new(seen[i]["folder"].as_str().unwrap()).join("receipt.json")).unwrap()).unwrap() };
    assert_eq!(receipt(4)["text"].as_str().unwrap().len(), 8 << 20);
    // No half-made folders stay behind.
    until("three folders and their lists", || fs::read_dir(d.path().join("queue/cache")).unwrap().count() == 6);
    // Fixed by hand, then tried again.
    assert_eq!(q.retry(&ids[1].into()).unwrap(), 1);
    done(&q);
    assert_eq!(find(&q, ids[1])["attempt"], 6);
}

#[test]
fn waits_longer_before_each_retry() {
    let (d, q) = open(Settings { first_delay_seconds: 0.4, attempts: 4, ..quick() });
    let events = q.subscribe();
    q.add(vec![job("flaky", json!({"count": d.path().join("count"), "fail": 9}))]).unwrap();
    done(&q);
    let (mut promised, mut waits) = (0, Vec::new());
    while let Some(e) = events.next(Some(Duration::ZERO)) {
        let at = e["time_ms"].as_u64().unwrap();
        if e["change"] == "retrying" {
            promised = e["job"]["retry_ms"].as_u64().unwrap();
            waits.push(promised.saturating_sub(at));
        } else if e["change"] == "started" {
            assert!((promised..promised + 3000).contains(&at) || promised == 0, "started {at}, promised {promised}");
        }
    }
    println!("waits before retries: {waits:?} ms");
    assert_eq!(waits.len(), 3);
    // Counted from the failure, so saving it first takes a little off.
    for (wait, want) in waits.iter().zip([400, 800, 1600]) { assert!((want - 390..=want).contains(wait), "{waits:?}") }
}

#[test]
fn a_stuck_engine_is_stopped_but_a_working_or_held_one_is_not() {
    let (_d, q) = open(Settings { stuck_seconds: 5., attempts: 2, ..quick() });
    let ids = q.add(vec![job("hang", json!({})), job("spin", json!({"seconds": 8})), Job { time_limit_seconds: Some(1.), ..job("spin", json!({"seconds": 60})) }]).unwrap();
    let begin = Instant::now();
    done(&q);
    let all: Vec<_> = ids.iter().map(|i| find(&q, *i)).collect();
    println!("{:?}: {} | {} | {}", begin.elapsed(), all[0]["message"], all[1]["state"], all[2]["message"]);
    assert!(all[0]["state"] == "failed" && all[0]["attempt"] == 2 && all[0]["message"].as_str().unwrap().contains("Nothing happened"));
    assert!(all[1]["state"] == "finished" && all[1]["attempt"] == 1);
    assert!(all[2]["state"] == "failed" && all[2]["attempt"] == 1 && all[2]["message"].as_str().unwrap().contains("longer than its limit"));
    // Held for longer than the stuck limit and its own time limit.
    let id = q.add(vec![Job { time_limit_seconds: Some(12.), ..job("spin", json!({"seconds": 1})) }]).unwrap()[0];
    until("a start", || q.busy(true, None).held == 1 || { q.busy(false, None); false });
    std::thread::sleep(Duration::from_secs(14));
    assert_eq!((state(&q, id), find(&q, id)["held"].clone()), (State::Running, json!(true)));
    q.busy(false, None);
    done(&q);
    assert_eq!((state(&q, id), find(&q, id)["attempt"].clone()), (State::Finished, json!(1)), "{}", find(&q, id));
}

/// Processor seconds of every test engine, read from Windows and not from the queue's own counters.
fn cpu() -> f64 {
    let o = Command::new("powershell").args(["-NoProfile", "-Command", "(Get-Process fake_engine -ErrorAction SilentlyContinue | Measure-Object CPU -Sum).Sum"]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse().unwrap_or(0.)
}

/// Runs alone: it adds up the processor time of every test engine on the PC.
#[test]
#[ignore = "run by itself: cargo test --test queue -- --ignored recording"]
fn a_recording_stops_everything_at_once() {
    let (_d, q) = open(quick());
    let ids = q.add((0..4).map(|i| job("tree", json!({"tag": i, "seconds": 300}))).collect()).unwrap();
    until("4 trees", || ids.iter().all(|i| state(&q, *i) == State::Running));
    let start = cpu();
    until("all to be working", || cpu() > start + 1.);
    let y = q.busy(true, None);
    let a = cpu();
    std::thread::sleep(Duration::from_millis(1500));
    let b = cpu();
    println!("held {} trees (16 processes) in {:?}; Windows counted {a} s of processor time, and {b} s 1.5 s later", y.held, y.took);
    assert!(y.held == 4 && a == b && a > 1.);
    q.busy(false, None);
    until("work to continue", || cpu() > b + 0.2);
    q.cancel(&Which::All).unwrap();
}

#[test]
fn a_recording_is_not_kept_waiting_by_a_busy_queue() {
    let (d, q) = open(quick());
    let file = d.path().join("log");
    q.add((0..3).map(|i| job("spin", json!({"tag": i, "seconds": 300}))).collect()).unwrap();
    // Constant saving, starting and finishing in the background while the signal flips.
    q.add((0..3000).map(|i| job("quick", tagged(i, &file, 0.))).collect()).unwrap();
    until("work", || log(&file).len() > 10);
    let (mut took, mut early) = (Vec::new(), 0);
    for _ in 0..60 {
        let y = q.busy(true, None);
        took.push(y.took);
        if took.len() % 10 == 0 {
            // Give anything that was just starting time to show itself, then nothing may move.
            std::thread::sleep(Duration::from_millis(300));
            let (a, _) = (log(&file).len(), std::thread::sleep(Duration::from_millis(400)));
            early += log(&file).len() - a;
        }
        q.busy(false, None);
        std::thread::sleep(Duration::from_millis(20));
    }
    took.sort();
    println!("60 signals: middle {:?}, slowest {:?}; {early} engines ran while held", took[30], took[59]);
    assert!(early == 0 && took[59] < Duration::from_millis(50), "{took:?}");
    // The gentle way: idle priority, and work goes on.
    let y = q.busy(true, Some(Busy::Slow));
    let a = log(&file).len();
    until("slow work", || log(&file).len() > a + 5);
    assert!(y.slowed >= 3 && y.held == 0, "{y:?}");
    q.cancel(&Which::All).unwrap();
    done(&q);
}

#[test]
fn opened_during_a_stream_nothing_starts() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(d.path(), Some(quick()), true).unwrap();
    let id = q.add(vec![job("quick", json!({}))]).unwrap()[0];
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(state(&q, id), State::Queued);
    q.busy(false, None);
    done(&q);
    assert_eq!(state(&q, id), State::Finished);
}

#[test]
fn pause_frees_the_place_and_continues_the_same_process() {
    let (d, q) = open(quick());
    let file = d.path().join("log");
    let render = |tag: &str, s: f64| Job { kind: vec![Kind::Render], ..job("quick", tagged(tag, &file, s)) };
    let long = q.add(vec![render("long", 1.)]).unwrap()[0];
    until("a start", || log(&file).len() == 1);
    q.pause(&long.into()).unwrap();
    let next = q.add(vec![render("next", 0.)]).unwrap()[0];
    until("the next job", || state(&q, next) == State::Finished);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!((state(&q, long), log(&file).len()), (State::Paused, 3));
    q.resume(&long.into()).unwrap();
    done(&q);
    let lines = log(&file);
    assert!(lines[3].0 == "end" && lines[3].2 == lines[0].2 && find(&q, long)["attempt"] == 1, "{lines:?}");
    // Paused before it ever ran, and paused from the start.
    let waiting = q.add(vec![Job { paused: true, ..render("later", 0.) }]).unwrap()[0];
    assert!(q.wait_idle(Duration::from_secs(1)) && state(&q, waiting) == State::Paused);
}

#[test]
fn cancel_ends_the_whole_tree_even_while_paused_or_held() {
    let (d, q) = open(quick());
    let file = d.path().join("log");
    for how in ["running", "paused", "held"] {
        let id = q.add(vec![job("tree", tagged(how, &file, 300.))]).unwrap()[0];
        until("a start", || log(&file).iter().any(|l| l.1 == how));
        std::thread::sleep(Duration::from_millis(200));
        match how { "paused" => { q.pause(&id.into()).unwrap(); } "held" => { q.busy(true, None); } _ => {} }
        let begin = Instant::now();
        q.cancel(&id.into()).unwrap();
        until("the end", || state(&q, id) == State::Cancelled);
        println!("cancelled while {how} in {:?}", begin.elapsed());
        assert!(!runs(log(&file).last().unwrap().2, &engine()) && find(&q, id)["folder"].is_null());
        q.busy(false, None);
    }
    until("the folder to empty", || fs::read_dir(d.path().join("queue/cache")).unwrap().count() == 0);
    q.close();
}

#[test]
fn urgent_work_goes_first_but_low_work_still_runs() {
    let (d, q) = open(Settings { total: 1, aging_seconds: 4., ..quick() });
    let file = d.path().join("log");
    let make = |tag: String, priority| Job { priority, group: "a".into(), ..job("quick", tagged(tag, &file, 0.05)) };
    let first = q.add(vec![Job { paused: false, ..make("block".into(), Priority::Normal) }]).unwrap();
    q.add(vec![make("low".into(), Priority::Low), make("normal".into(), Priority::Normal), make("urgent".into(), Priority::Urgent)]).unwrap();
    // More urgent work arrives than can ever be done.
    let begin = Instant::now();
    let mut n = 0;
    while !log(&file).iter().any(|l| l.1 == "low") {
        assert!(begin.elapsed() < Duration::from_secs(90), "low priority starved behind {n} urgent jobs");
        q.add((0..2).map(|_| { n += 1; make(format!("u{n}"), Priority::Urgent) }).collect()).unwrap();
        std::thread::sleep(Duration::from_millis(150));
    }
    let order: Vec<_> = log(&file).into_iter().filter(|l| l.0 == "start").map(|l| l.1).collect();
    println!("low ran after {:?}, {} urgent jobs had arrived, {} ran first", begin.elapsed(), n, order.len() - 1);
    let at = |t: &str| order.iter().position(|o| o == t).unwrap();
    assert!(at("urgent") < at("normal") && at("normal") < at("low"), "{order:?}");
    q.cancel(&Which::All).unwrap();
    assert_eq!(first.len(), 1);
}

#[test]
fn a_full_disk_holds_work_and_never_loses_an_accepted_job() {
    let (d, q) = open(Settings { keep_free_bytes: 1 << 60, ..quick() });
    let events = q.subscribe();
    let id = q.add(vec![job("quick", json!({}))]).unwrap()[0];
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state(&q, id), State::Queued);
    q.set_settings(quick()).unwrap();
    done(&q);
    let disk: Vec<_> = std::iter::from_fn(|| events.next(Some(Duration::ZERO))).filter(|e| e["event"] == "disk").map(|e| e["low"].clone()).collect();
    assert_eq!(disk, [true, false]);
    // Now the state file itself cannot be written, in the middle of a job.
    let slow = q.add(vec![job("quick", json!({"seconds": 0.5}))]).unwrap()[0];
    until("a start", || find(&q, slow)["folder"].is_string());
    q.pretend_disk_is_full(true);
    let refused = q.add(vec![job("quick", json!({"n": 1}))]).unwrap_err();
    println!("{refused}");
    until("the job to end", || state(&q, slow) == State::Finished);
    assert_eq!(q.snapshot()["saved"], false);
    assert_eq!(q.snapshot()["jobs"].as_array().unwrap().len(), 2);
    let copy = d.path().join("copy");
    fs::create_dir_all(&copy).unwrap();
    fs::copy(d.path().join("queue/jobs.log"), copy.join("jobs.log")).unwrap();
    q.pretend_disk_is_full(false);
    until("saving again", || q.snapshot()["saved"] == true);
    q.close();
    let q = Queue::open(&d.path().join("queue"), None, true).unwrap();
    assert!([id, slow].iter().all(|i| state(&q, *i) == State::Finished));
    // The file as it was during the fault still loads, with both accepted jobs in it.
    let old = Queue::open(&copy, None, true).unwrap();
    assert_eq!(old.snapshot()["jobs"].as_array().unwrap().len(), 2);
}

#[test]
fn output_folders_are_never_overwritten_or_deleted() {
    let (d, q) = open(quick());
    let to = |name: &str, preset: &str, config: Value| Job { cache: false, output: Some(d.path().join(name)), ..job(preset, config) };
    fs::create_dir(d.path().join("mine")).unwrap();
    fs::write(d.path().join("mine/original.mov"), b"precious").unwrap();
    let count = d.path().join("count");
    let ids = q.add(vec![to("mine", "quick", json!({})), to("new/deep", "quick", json!({"bytes": 10})),
        to("partial", "steps", json!({"steps": 3, "seconds": 0.05})), to("flaky", "flaky", json!({"count": count, "fail": 1}))]).unwrap();
    assert!(q.add(vec![to("new/deep/", "quick", json!({}))]).unwrap_err().contains("already using"));
    assert!(q.add(vec![to("queue/cache/x", "quick", json!({}))]).unwrap_err().contains("inside"));
    assert!(q.add(vec![Job { cache: false, ..job("quick", json!({})) }]).unwrap_err().contains("output folder"));
    assert!(q.add(vec![Job { engine: "no-such-engine".into(), ..job("quick", json!({})) }]).unwrap_err().contains("Cannot find"));
    done(&q);
    assert!(find(&q, ids[0])["message"].as_str().unwrap().contains("already holds files"));
    assert!(ids[1..].iter().all(|i| state(&q, *i) == State::Finished));
    assert_eq!(fs::read(d.path().join("mine/original.mov")).unwrap(), b"precious");
    // Stopped halfway: nothing was there yet, and a second try leads there all the same.
    let id = q.add(vec![to("half", "steps", json!({"steps": 20, "seconds": 0.05}))]).unwrap()[0];
    until("two steps", || find(&q, id)["progress"].as_f64().is_some_and(|p| p > 0.1));
    q.cancel(&id.into()).unwrap();
    until("the end", || state(&q, id) == State::Cancelled);
    assert!(!d.path().join("half").exists());
    q.retry(&id.into()).unwrap();
    done(&q);
    assert!(made(&q, id) == d.path().join("half") && d.path().join("half/step-19").exists());
}

#[test]
fn a_folder_that_already_held_files_is_never_taken_over() {
    let d = tempfile::tempdir().unwrap();
    let (root, mine) = (d.path().join("queue"), d.path().join("mine"));
    let original = mine.join("original.mov");
    fs::create_dir(&mine).unwrap();
    fs::write(&original, b"precious").unwrap();
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let id = q.add(vec![Job { cache: false, output: Some(mine.clone()), ..job("quick", json!({})) }]).unwrap()[0];
    let refused = |q: &Queue| {
        done(q);
        assert_eq!(state(q, id), State::Failed);
        assert!(find(q, id)["message"].as_str().unwrap().contains("already holds files"));
        assert_eq!(fs::read(&original).unwrap(), b"precious");
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 2, "nothing was moved aside");
    };
    refused(&q);
    for _ in 0..2 {
        q.retry(&id.into()).unwrap();
        refused(&q);
    }
    q.close();
    // Killed after the start was saved but before the folder was looked at, with someone's fresh receipt in it.
    rewrite(&root.join("jobs.log"), |v| {
        for path in ["/add/0", "/set"] {
            if let Some(rec) = v.pointer_mut(path) { (rec["state"], rec["ended_ms"]) = (json!("running"), json!(0)) }
        }
        true
    });
    fs::write(mine.join("receipt.json"), br#"{"tag": "someone else's"}"#).unwrap();
    let q = Queue::open(&root, None, false).unwrap();
    assert!(q.snapshot()["jobs"].as_array().unwrap().len() == 1, "the edited list was read");
    refused(&q);
}

#[test]
fn a_first_resumable_job_refuses_a_folder_that_holds_someones_files() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    for (name, resumable) in [("control", false), ("mine", true)] {
        let mine = d.path().join(name);
        fs::create_dir(&mine).unwrap();
        fs::write(mine.join("result.bin"), b"precious").unwrap();
        let id = q.add(vec![Job { resumable, ..to(mine.clone(), "quick", json!({"bytes": 10})) }]).unwrap()[0];
        assert!(within(30, || over(&q, id)));
        assert_eq!(fs::read(mine.join("result.bin")).unwrap(), b"precious", "{name}: {}", find(&q, id));
    }
}

#[test]
fn an_output_inside_the_queue_is_refused_however_it_is_spelled() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("queue");
    let q = Queue::open(&root, Some(quick()), false).unwrap();
    let mut wrong = vec![];
    for (n, before) in ["", ".\\", "\\"].into_iter().enumerate() {
        let path = PathBuf::from(format!("{}\\{before}queue\\trash\\{n}", d.path().display()));
        if q.add(vec![to(path, "quick", json!({"bytes": 10}))]).is_ok() { wrong.push(n) }
    }
    done(&q);
    let made = |n: &&usize| root.join("trash").join(n.to_string()).join("result.bin").exists();
    let before = wrong.iter().filter(made).count();
    q.close();
    drop(Queue::open(&root, None, true).unwrap());
    let left = wrong.iter().filter(made).count();
    assert!(wrong.is_empty(), "accepted spellings {wrong:?}; {before} finished results were there, {left} after the next start");
}

#[test]
fn two_jobs_never_share_one_output_folder() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    let file = d.path().join("log");
    let same = |s: &str| PathBuf::from(format!("{}\\{s}", d.path().display()));
    q.add(vec![to(same("out"), "quick", tagged("a", &file, 1.))]).unwrap();
    let second: Vec<_> = ["OUT", "out\\.", ".\\out", "\\out", "out."].into_iter().filter(|s| {
        q.add(vec![to(same(s), "quick", tagged("b", &file, 1.))]).is_ok()
    }).collect();
    done(&q);
    println!("{:?}", log(&file));
    assert!(second.is_empty(), "also accepted for the same folder: {second:?}");
}

#[test]
fn retrying_one_job_does_not_move_another_jobs_finished_result() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(&d.path().join("queue"), Some(Settings { first_delay_seconds: 2., ..quick() }), false).unwrap();
    let project = d.path().join("project");
    let a = q.add(vec![to(project.clone(), "flaky", json!({"count": d.path().join("count"), "fail": 1}))]).unwrap()[0];
    assert!(within(20, || find(&q, a)["retry_ms"].is_u64()));
    let b = q.add(vec![to(project.join("proxy"), "quick", json!({"bytes": 10}))]).unwrap()[0];
    assert!(within(20, || state(&q, b) == State::Finished));
    done(&q);
    let names: Vec<_> = fs::read_dir(d.path()).unwrap().flatten().map(|f| f.file_name()).collect();
    assert!(made(&q, b).join("result.bin").exists(), "{} but {names:?}", find(&q, b));
}

#[test]
fn a_copy_of_a_paused_job_does_not_block_waiting_until_idle() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::open(d.path(), Some(quick()), false).unwrap();
    let work = || job("steps", json!({"steps": 20, "seconds": 0.05}));
    let a = q.add(vec![work()]).unwrap()[0];
    assert!(within(20, || find(&q, a)["progress"].is_number()));
    q.pause(&a.into()).unwrap();
    assert!(q.wait_idle(Duration::from_secs(1)), "control: a paused job alone is idle");
    let b = q.add(vec![Job { priority: Priority::Urgent, ..work() }]).unwrap()[0];
    let idle = q.wait_idle(Duration::from_secs(10));
    let seen = find(&q, b);
    q.cancel(&Which::All).unwrap();
    assert!(idle, "still waiting after 10 s: {seen}");
}

#[test]
fn a_kind_switched_off_does_not_stop_the_other_kinds() {
    let d = tempfile::tempdir().unwrap();
    let mut settings = Settings { aging_seconds: 0.2, ..quick() };
    settings.limits.insert(Kind::Gpu, 0);
    let q = Queue::open(d.path(), Some(settings), false).unwrap();
    let both = q.add(vec![Job { kind: vec![Kind::Render, Kind::Gpu], ..job("quick", json!({"n": 0})) }]).unwrap()[0];
    let plain = |n: u64| Job { kind: vec![Kind::Render], ..job("quick", json!({"n": n})) };
    let first = q.add(vec![plain(1)]).unwrap()[0];
    assert!(within(20, || state(&q, first) == State::Finished), "control: runs before the other has aged");
    std::thread::sleep(Duration::from_secs(1));
    let second = q.add(vec![plain(2)]).unwrap()[0];
    let ran = within(10, || state(&q, second) == State::Finished);
    q.cancel(&both.into()).unwrap();
    let after = within(10, || state(&q, second) == State::Finished);
    assert!(ran, "render work waited 10 s behind a job that can never start; once that was cancelled it ran: {after}");
}

#[test]
fn pause_and_resume_keep_within_the_limit() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("log");
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    let mut worst = vec![];
    for round in 0..20 {
        let make = |t: &str| Job { kind: vec![Kind::Render], ..job("quick", tagged(format!("{t}{round}"), &file, 0.4)) };
        let ids = q.add(vec![make("a"), make("b")]).unwrap();
        while state(&q, ids[0]) != State::Running { std::hint::spin_loop() }
        q.pause(&ids[0].into()).unwrap();
        while state(&q, ids[1]) == State::Queued { std::hint::spin_loop() }
        q.resume(&ids[0].into()).unwrap();
        done(&q);
        let marks: Vec<_> = log(&file).into_iter().filter(|l| l.1.ends_with(&format!("{round}")) && l.1[1..] == round.to_string()).map(|l| l.0 + &l.1).collect();
        // Resumed while b runs, a may only continue once b has ended.
        let at = |m: String| marks.iter().position(|x| *x == m).unwrap();
        if at(format!("starta{round}")) < at(format!("endb{round}")) && at(format!("enda{round}")) < at(format!("endb{round}")) && at(format!("startb{round}")) < at(format!("enda{round}")) { worst.push(marks) }
    }
    assert!(worst.is_empty(), "two render engines ran at once with a limit of 1 in {} of 20 rounds: {:?}", worst.len(), worst[0]);
}

/// Wall time of the whole call, which is what a recording waits for.
#[test]
fn busy_returns_at_once_while_a_long_list_is_being_saved() {
    let d = tempfile::tempdir().unwrap();
    let q = std::sync::Arc::new(Queue::open(d.path(), Some(quick()), true).unwrap());
    let jobs: Vec<_> = (0..20_000).map(|n| Job { name: "x".repeat(200), ..job("quick", json!({"n": n})) }).collect();
    let (other, begin) = (q.clone(), Instant::now());
    let adding = std::thread::spawn(move || { other.add(jobs).unwrap(); });
    let (mut slowest, mut inside) = (Duration::ZERO, Duration::ZERO);
    while !adding.is_finished() {
        let begin = Instant::now();
        let y = q.busy(true, None);
        if begin.elapsed() > slowest { (slowest, inside) = (begin.elapsed(), y.took) }
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("adding took {:?}", begin.elapsed());
    adding.join().unwrap();
    assert!(slowest < Duration::from_millis(100), "busy() took {slowest:?} to return, and reported {inside:?}");
}

#[test]
fn a_name_about_a_full_disk_is_told_apart_from_a_full_disk() {
    let (d, q) = open(quick());
    let named = |preset: &str, name: &str| job(preset, json!({"file": d.path().join(name).join("no space left.mp4")}));
    let ids = q.add(vec![named("unreadable", "disk full"), named("full", "disk full"), named("full", "plain")]).unwrap();
    done(&q);
    let tries: Vec<_> = ids.iter().map(|id| find(&q, *id)["attempt"].as_u64().unwrap()).collect();
    assert_eq!(tries, [1, 5, 5], "{}", find(&q, ids[0]));
}

#[test]
fn another_name_for_a_folder_is_still_that_folder() {
    let (d, q) = open(quick());
    let real = d.path().join("real");
    fs::create_dir(&real).unwrap();
    junction(&d.path().join("link"), &real);
    junction(&d.path().join("way in"), &d.path().join("queue"));
    q.add(vec![to(real.join("out"), "quick", json!({"seconds": 1}))]).unwrap();
    let refused = |path: &str| q.add(vec![to(d.path().join(path), "quick", json!({}))]).unwrap_err();
    assert!(refused("link/out").contains("already using"));
    assert!(refused("way in/cache/x").contains("inside"));
    assert!(refused("queue::$INDEX_ALLOCATION/x").contains("normal"));
    // Beside the queue, with a name that only begins the same.
    let beside = q.add(vec![to(d.path().join("queue 2"), "quick", json!({"bytes": 10}))]).unwrap()[0];
    done(&q);
    assert!(made(&q, beside).join("result.bin").exists());
}

#[test]
fn trying_again_never_moves_a_result_made_there_since() {
    let (d, q) = open(quick());
    let (project, count) = (d.path().join("project"), d.path().join("count"));
    for (inside, resumable) in [("proxy", false), ("other", true)] {
        let _ = fs::remove_file(&count);
        let project = project.join(inside);
        let a = q.add(vec![Job { resumable, ..to(project.clone(), "flaky", json!({"count": count, "fail": 3, "bytes": 5})) }]).unwrap()[0];
        done(&q);
        assert_eq!(state(&q, a), State::Failed);
        let b = q.add(vec![to(project.join("inside"), "quick", json!({"bytes": 10}))]).unwrap()[0];
        done(&q);
        let result = made(&q, b).join("result.bin");
        // Even once the queue has forgotten whose it is.
        q.forget(&b.into()).unwrap();
        q.retry(&a.into()).unwrap();
        done(&q);
        assert!(result.exists() && state(&q, a) == State::Failed, "{}", find(&q, a));
        assert!(find(&q, a)["message"].as_str().unwrap().contains("already holds files"));
    }
}

#[test]
fn a_copy_that_already_waits_goes_on_when_the_first_is_paused() {
    let (_d, q) = open(quick());
    let work = || job("steps", json!({"steps": 20, "seconds": 0.05}));
    let ids = q.add(vec![work(), work()]).unwrap();
    // Either of the two may be the one that got to it first.
    let waits = |n: usize| find(&q, ids[n])["message"].as_str().unwrap().contains("same work");
    until("the copy to wait", || waits(0) || waits(1));
    let first = waits(0) as usize;
    q.pause(&ids[first].into()).unwrap();
    done(&q);
    assert_eq!((state(&q, ids[first]), state(&q, ids[1 - first])), (State::Paused, State::Finished));
    q.resume(&ids[first].into()).unwrap();
    done(&q);
    assert_eq!(state(&q, ids[first]), State::Finished);
}

#[test]
fn an_engine_started_beside_a_paused_one_is_still_watched() {
    let (d, q) = open(quick());
    let file = d.path().join("log");
    let paused = q.add(vec![job("hang", tagged("a", &file, 0.))]).unwrap()[0];
    until("a start", || !log(&file).is_empty());
    q.pause(&paused.into()).unwrap();
    // Longer than the decider stays awake to flush the list, so it finds nothing to watch.
    q.pretend_starting_is_slow(Duration::from_secs(3));
    let id = q.add(vec![Job { time_limit_seconds: Some(1.), ..job("hang", json!({"n": 1})) }]).unwrap()[0];
    let ended = within(30, || over(&q, id));
    assert!(ended, "never stopped: {}", find(&q, id));
    assert!(find(&q, id)["message"].as_str().unwrap().contains("longer than its limit"));
}
