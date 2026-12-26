//! Stop the program for real at every step, and check that a working version always starts.
#![cfg_attr(not(debug_assertions), allow(dead_code))] // The named steps exist only in debug builds.
mod common;
use common::*;
use serde_json::json;
use std::{fs, path::Path, process::Child, time::{Duration, Instant}};

/// Looked at without this crate's code: a complete version folder is on disk right now.
fn complete_versions(w: &World) -> Vec<String> {
    let mut found = Vec::new();
    if certutil(&w.root.join("app.exe")) == certutil(&pretend_app()) {
        found.push("1.0.0".to_owned());
    }
    for entry in fs::read_dir(w.root.join("versions")).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let src = w.dir.path().join(format!("src-{name}"));
        if src.is_dir() && fs::read_dir(src.join("obs-runtime")).unwrap().flatten().all(|f| {
            f.path().is_dir() || fs::read(f.path()).ok() == fs::read(entry.path().join("obs-runtime").join(f.file_name())).ok()
        }) && certutil(&src.join("app.exe")) == certutil(&entry.path().join("app.exe")) {
            found.push(name);
        }
    }
    found
}
fn stop_at(child: &mut Child, note: &Path) -> bool {
    let begin = Instant::now();
    while !note.exists() {
        if child.try_wait().unwrap().is_some() {
            return false;
        }
        // Windows alone can need half a minute to start a new program on a loaded PC.
        assert!(begin.elapsed() < Duration::from_secs(120));
        std::thread::sleep(Duration::from_millis(5));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    true
}
fn check_after(w: &World, at: &str, allowed: &[&str]) {
    assert!(!complete_versions(w).is_empty(), "{at}: no complete version on disk");
    let ran = w.open();
    assert!(allowed.contains(&ran.as_str()), "{at}: {ran} started");
}

#[cfg(debug_assertions)]
#[test]
fn killed_at_every_step_of_a_download() {
    let steps = ["list-checked", "save-written", "save-one-copy", "save-one-copy#2", "list-remembered", "prune-forgotten", "download-half", "downloaded",
        "checked", "unpack-half", "unpacked", "listed", "staged", "save-written#3", "save-written#4", "save-one-copy#3", "save-one-copy#4", "ready"];
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let precious = w.precious();
    for step in steps {
        let note = w.dir.path().join("stopped");
        let _ = fs::remove_file(&note);
        // Begin again without the waiting update, so each step is reached.
        w.job("update_cancel", json!({}));
        assert!(!w.root.join("versions/1.1.0").exists());
        // A new number, so the list has to be remembered again.
        w.publish();
        let mut child = w.spawn("update_download", json!({}), &[("PRODUCER_UPDATE_STOP_AT", step), ("PRODUCER_UPDATE_STOPPED", note.to_str().unwrap())]);
        assert!(stop_at(&mut child, &note), "{step} was never reached");
        assert!(!complete_versions(&w).is_empty(), "{step}");
        let s = w.job("update_status", json!({}));
        assert_eq!(s["current"], "1.0.0", "{step}: {s}");
        // The next attempt finishes the job.
        let r = w.job("update_download", json!({}));
        assert_eq!(r["state"], "ready", "{step}: {r}");
        assert!(complete_versions(&w).contains(&"1.1.0".to_owned()), "{step}");
        println!("killed at {step}: next run ready, resumed {} bytes", r["resumed_bytes"]);
        assert_eq!((fs::read_dir(w.root.join("updates/work")).unwrap().count(), &r["left_alone"]), (0, &json!([])), "{step}: nothing of the stopped run is left");
    }
    check_after(&w, "all", &["1.1.0"]);
    assert_eq!(w.precious(), precious);
}

#[cfg(debug_assertions)]
#[test]
fn started_right_after_a_kill_during_download() {
    for step in ["download-half", "unpack-half", "listed", "staged", "save-written#3", "save-written#4", "save-one-copy#3", "ready"] {
        let mut w = World::new();
        w.release("1.1.0", "stable", "well");
        let note = w.dir.path().join("stopped");
        let mut child = w.spawn("update_download", json!({}), &[("PRODUCER_UPDATE_STOP_AT", step), ("PRODUCER_UPDATE_STOPPED", note.to_str().unwrap())]);
        assert!(stop_at(&mut child, &note), "{step}");
        check_after(&w, step, if matches!(step, "save-one-copy#3" | "save-written#4" | "ready") { &["1.1.0"] } else { &["1.0.0"] });
    }
}

#[cfg(debug_assertions)]
#[test]
fn killed_at_every_step_of_a_start() {
    // A good version, and one that crashes: the steps of going back are only reached by the second.
    for (behaves, steps, end) in [
        ("well", &["apply-checked", "save-written", "save-one-copy", "save-written#2", "save-one-copy#2", "switched", "started"][..], "1.1.0"),
        ("crashes", &["switched", "started", "before-return", "save-written#3", "save-one-copy#3", "save-written#4", "returned"][..], "1.0.0"),
    ] {
        for step in steps {
            let mut w = World::new();
            w.release("1.1.0", "stable", behaves);
            assert_eq!(w.job("update_download", json!({}))["state"], "ready");
            let precious = w.precious();
            let note = w.dir.path().join("stopped");
            let mut child = w.launcher().env("PRODUCER_UPDATE_STOP_AT", step).env("PRODUCER_UPDATE_STOPPED", &note).spawn().unwrap();
            assert!(stop_at(&mut child, &note), "{behaves}/{step} was never reached");
            assert!(complete_versions(&w).contains(&"1.0.0".to_owned()));
            w.wait_closed();
            check_after(&w, step, &[end]);
            check_after(&w, step, &[end]);
            let s = w.job("update_status", json!({}));
            assert_eq!((&s["state"], &s["current"]), (&json!("current"), &json!(end)), "{behaves}/{step}: {s}");
            assert_eq!(w.precious(), precious);
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn killed_while_removing_an_old_version() {
    for step in ["prune-forgotten", "prune-files-gone"] {
        let mut w = World::new();
        for v in ["1.1.0", "1.2.0"] {
            w.release(v, "stable", "well");
            w.job("update_download", json!({}));
            assert_eq!(w.open(), v);
        }
        w.release("1.3.0", "stable", "well");
        w.release("1.2.5", "stable", "well");
        w.job("update_download", json!({}));
        w.job("update_download", json!({"version": "1.2.5"}));
        // 1.3.0 is now unused and is removed by this.
        let note = w.dir.path().join("stopped");
        let mut child = w.spawn("update_cancel", json!({}), &[("PRODUCER_UPDATE_STOP_AT", step), ("PRODUCER_UPDATE_STOPPED", note.to_str().unwrap())]);
        assert!(stop_at(&mut child, &note), "{step}");
        let whole = complete_versions(&w);
        assert!(whole.contains(&"1.2.0".to_owned()) && whole.contains(&"1.1.0".to_owned()), "{step}: {whole:?}");
        check_after(&w, step, &["1.2.0"]);
        assert_eq!(w.job("update_download", json!({}))["ready"], "1.3.0");
        assert_eq!(w.open(), "1.3.0");
    }
}

/// Kills at times nobody chose, over the whole path from check to first start.
#[test]
fn killed_at_arbitrary_times() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let precious = w.precious();
    let begin = Instant::now();
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    let mut whole = begin.elapsed();
    let (mut finished, mut stopped) = (0, 0);
    // The PC's load changes how long a run takes, so go on until 40 kills really landed inside one.
    while stopped < 40 {
        assert!(finished < 200, "only {stopped} kills landed inside a download");
        w.job("update_cancel", json!({}));
        let mut child = w.command("update_download", json!({}));
        let delay = whole * ((finished + stopped) * 7 % 20) / 20;
        std::thread::sleep(delay);
        if child.try_wait().unwrap().is_some() {
            finished += 1;
            whole = whole.min(delay);
        } else {
            stopped += 1;
        }
        let _ = child.kill();
        child.wait().unwrap();
        let s = w.job("update_status", json!({}));
        assert_eq!(s["current"], "1.0.0", "{s}");
        assert!(complete_versions(&w).contains(&"1.0.0".to_owned()));
    }
    println!("download of at most {whole:?}: {stopped} killed on the way, {finished} had finished");
    let r = w.job("update_download", json!({}));
    for (path, text) in walk(&w.root.join("updates/work")) { println!("{path:?} {}", if path.extension().is_some_and(|e| e == "list") { String::from_utf8(text).unwrap() } else { text.len().to_string() }) }
    assert_eq!((&r["state"], &r["left_alone"]), (&json!("ready"), &json!([])), "{r}");
    assert_eq!(w.precious(), precious);
}

/// The same for the first start, over the time one really takes here.
#[test]
fn first_start_killed_at_arbitrary_times() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let precious = w.precious();
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    let begin = Instant::now();
    assert!(w.launcher().status().unwrap().success());
    let mut whole = begin.elapsed();
    w.wait_closed();
    // Only two unanswered starts are allowed, so either version may be the one in use.
    let (mut new, mut old, mut before, mut trying, mut healthy) = (0, 0, 0, 0, 0);
    let rounds = 24;
    for round in 0..rounds {
        let s = w.job("update_status", json!({}));
        if s["current"] == "1.1.0" {
            w.job("update_back", json!({}));
            assert_eq!(w.open(), "1.0.0");
        }
        assert_eq!(w.job("update_download", json!({"version": "1.1.0"}))["ready"], "1.1.0");
        let mut child = w.launcher().spawn().unwrap();
        let delay = whole * (round * 7 % rounds) / rounds;
        std::thread::sleep(delay);
        // The first start here can be far slower than the rest, so learn how long one really takes.
        if child.try_wait().unwrap().is_some() {
            whole = whole.min(delay);
        }
        let _ = child.kill();
        child.wait().unwrap();
        let record: serde_json::Value = serde_json::from_slice(&fs::read(w.root.join("updates/state.json")).unwrap()).unwrap();
        match (record["current"] == "1.1.0", record["trial"].is_null()) {
            (false, _) => before += 1,
            (true, false) => trying += 1,
            (true, true) => healthy += 1,
        }
        w.wait_closed();
        assert!(complete_versions(&w).contains(&"1.0.0".to_owned()));
        match w.open().as_str() {
            "1.1.0" => new += 1,
            "1.0.0" => old += 1,
            other => panic!("{other}"),
        }
        assert_eq!(w.job("update_status", json!({}))["state"], "current");
    }
    println!("first start of {whole:?} killed {rounds} times, {before} before the switch, {trying} after it, {healthy} after the answer: then {new} on 1.1.0, {old} on 1.0.0");
    assert!(before > 0 && trying > 0, "the kills must land on both sides of the switch");
    assert_eq!(w.precious(), precious);
}
