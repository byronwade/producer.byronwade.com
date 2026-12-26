mod common;
use common::*;
use serde_json::{json, Value};
use std::{io::{Read, Write}, process::{Command, Stdio}, time::{Duration, Instant}};

#[test]
fn answers_every_command_and_pushes_every_change() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &["--busy"]);
    let first = p.wait(|_| true);
    assert!(first["event"] == "snapshot" && first["busy"] == true && first["settings"]["attempts"] == 3);
    let quick = json!({"engine": engine(), "preset": "quick", "cache": true, "name": "Proxy for \"clip é\"", "kind": ["render", "gpu"]});
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0, "limits": {"render": 2}}, "ref": 1}));
    let r = p.reply();
    assert!(r["ok"] == true && r["settings"]["limits"]["render"] == 2 && r["settings"]["limits"]["gpu"] == 1, "{r}");
    p.say(json!({"do": "add", "jobs": [quick], "ref": "a"}));
    let r = p.reply();
    assert_eq!((&r["ref"], &r["ids"]), (&json!("a"), &json!([1])));
    for bad in [json!({"do": "dance"}), json!({"do": "add", "jobs": [{"engine": "x"}]}), json!({"do": "cancel", "jobs": [99]}), json!([1]),
        json!({"do": "settings", "settings": {"limts": {}}}), json!({"do": "settings", "settings": {"total": 0}}), json!({"do": "add", "jobs": [{"engine": engine(), "preset": "quick", "kind": "magic"}]})] {
        p.say(bad);
        let r = p.reply();
        println!("{}", r["error"]);
        assert!(r["ok"] == false && r["error"].is_string());
    }
    p.child.stdin.as_mut().unwrap().write_all(b"not json\n").unwrap();
    assert_eq!(p.reply()["ok"], false);
    for (which, n) in [(json!("all"), 1), (json!({"group": "none"}), 0), (json!([1]), 0)] {
        p.say(json!({"do": "pause", "jobs": which}));
        assert_eq!(p.reply()["changed"], n);
    }
    p.say(json!({"do": "resume", "jobs": "all"}));
    p.say(json!({"do": "priority", "jobs": [1], "priority": "urgent"}));
    p.say(json!({"do": "busy", "on": false}));
    let mut changes = Vec::new();
    let mut last = 0;
    loop {
        let e = p.wait(|e| e["event"] != "reply");
        assert!(e["seq"].as_u64().unwrap() > last, "events in order");
        last = e["seq"].as_u64().unwrap();
        if e["event"] == "job" { changes.push(e["change"].as_str().unwrap().to_owned()) }
        if e["change"] == "finished" { assert_eq!(e["job"]["name"], "Proxy for \"clip é\""); break }
    }
    assert_eq!(changes, ["resumed", "priority", "started", "finished"]);
    p.say(json!({"do": "pin", "job": 1, "on": true}));
    assert_eq!(p.reply()["ok"], true);
    p.say(json!({"do": "forget", "jobs": "all"}));
    assert_eq!(p.reply()["changed"], 1);
    p.say(json!({"do": "list"}));
    assert_eq!(p.reply()["snapshot"]["jobs"], json!([]));
    p.say(json!({"do": "stop"}));
    assert!(p.child.wait().unwrap().success());
}

#[test]
fn a_whole_batch_can_be_piped_in() {
    let d = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-jobs")).arg("serve").arg(d.path()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = c.stdin.take().unwrap();
    let jobs: Vec<Value> = (0..5).map(|i| json!({"engine": engine(), "preset": "quick", "cache": true, "config": {"n": i}})).collect();
    write!(stdin, "{}\n{}\n{}\n", json!({"do": "settings", "settings": {"keep_free_bytes": 0}}), json!({"do": "add", "jobs": jobs}), json!({"do": "finish"})).unwrap();
    drop(stdin);
    let out = String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(out.lines().filter(|l| serde_json::from_str::<Value>(l).unwrap()["change"] == "finished").count(), 5);
}

#[test]
fn a_reader_that_stops_reading_holds_nothing_up() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("log");
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-jobs")).arg("serve").arg(d.path().join("q")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = c.stdin.take().unwrap();
    writeln!(stdin, "{}", json!({"do": "settings", "settings": {"keep_free_bytes": 0, "total": 4, "limits": {"decode": 4}}})).unwrap();
    // Names long enough to fill the pipe many times over.
    let jobs: Vec<Value> = (0..60).map(|i| json!({"engine": engine(), "preset": "quick", "cache": true, "name": "x".repeat(5000), "config": tagged(i, &file, 0.)})).collect();
    writeln!(stdin, "{}", json!({"do": "add", "jobs": jobs})).unwrap();
    until("all 60 without a single read", || log(&file).iter().filter(|l| l.0 == "end").count() == 60);
    writeln!(stdin, "{}", json!({"do": "finish"})).unwrap();
    drop(stdin);
    let mut out = String::new();
    c.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    assert!(c.wait().unwrap().success());
    let finished = out.lines().filter(|l| serde_json::from_str::<Value>(l).unwrap()["change"] == "finished").count();
    println!("read {} KB late, {finished} finishes in it", out.len() / 1024);
    assert_eq!(finished, 60);
}

#[test]
fn explains_wrong_use() {
    let o = Command::new(env!("CARGO_BIN_EXE_media-jobs")).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(!o.status.success() && v["error"].as_str().unwrap().starts_with("Usage"));
}

#[test]
fn finish_ends_the_program_once_idle_with_stdin_still_open() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    p.say(json!({"do": "finish"}));
    assert_eq!(p.reply()["ok"], true);
    let ended = within(10, || p.child.try_wait().unwrap().is_some());
    let _ = p.child.kill();
    let _ = p.child.wait();
    assert!(ended, "idle with an empty list, still running 10 s after finish");
}

#[test]
fn one_bad_line_does_not_stop_the_program() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0}}));
    assert_eq!(p.reply()["ok"], true);
    // "é" as many Windows programs write it.
    p.child.stdin.as_mut().unwrap().write_all(b"{\"do\":\"list\",\"ref\":\"caf\xe9\"}\n").unwrap();
    let ended = within(5, || p.child.try_wait().unwrap().is_some());
    let status = p.child.try_wait().unwrap();
    let _ = p.child.kill();
    let replies = p.lines.iter().filter(|e| e["event"] == "reply").count();
    assert!(!ended, "the whole queue closed ({status:?}) with {replies} replies about it");
}

#[test]
fn a_huge_history_setting_is_refused_or_works() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0, "history": u64::MAX}}));
    if p.reply()["ok"] == false { p.say(json!({"do": "stop"})); return }
    p.say(json!({"do": "add", "jobs": [{"engine": engine(), "preset": "quick", "cache": true}]}));
    let begin = Instant::now();
    let mut finished = false;
    while begin.elapsed() < Duration::from_secs(10) && !finished {
        match p.lines.recv_timeout(Duration::from_secs(5)) { Ok(e) => finished = e["change"] == "finished", Err(_) => break }
    }
    p.say(json!({"do": "list", "ref": "after"}));
    let answered = std::iter::from_fn(|| p.lines.recv_timeout(Duration::from_secs(5)).ok()).any(|e| e["ref"] == "after");
    let _ = p.child.kill();
    let _ = p.child.wait();
    assert!(answered, "job finished: {finished}; after that the program answers nothing");
}

#[test]
fn a_line_that_is_not_utf8_is_answered_and_the_rest_goes_on() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    p.child.stdin.as_mut().unwrap().write_all(b"{\"do\":\"list\",\"ref\":7,\"x\":\"caf\xe9\"}\n").unwrap();
    let r = p.reply();
    assert!(r["ok"] == false && r["ref"] == 7 && r["error"].as_str().unwrap().contains("UTF-8"), "{r}");
    p.say(json!({"do": "list"}));
    assert_eq!(p.reply()["ok"], true);
    p.say(json!({"do": "stop"}));
    assert!(p.child.wait().unwrap().success());
}

#[test]
fn finish_does_what_was_asked_first_and_does_not_wait_for_what_cannot_run() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Program::start(d.path(), &[]);
    let one = |kind: &str, seconds: f64| json!({"engine": engine(), "preset": "quick", "cache": true, "kind": kind, "config": {"seconds": seconds}});
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0, "limits": {"gpu": 0}}}));
    p.say(json!({"do": "add", "jobs": [one("decode", 0.5), one("gpu", 0.)]}));
    p.say(json!({"do": "finish"}));
    // Still listening until then.
    p.say(json!({"do": "add", "jobs": [one("render", 0.6)]}));
    until("the end", || p.child.try_wait().unwrap().is_some());
    let seen: Vec<Value> = p.lines.iter().collect();
    assert_eq!(seen.iter().filter(|e| e["change"] == "finished").count(), 2);
    let off = seen.iter().find(|e| e["change"] == "added" && e["job"]["id"] == 2).unwrap();
    assert!(off["job"]["message"].as_str().unwrap().contains("gpu work is switched off"), "{off}");
}

/// What a recording waits for: from writing the line to reading the answer.
#[test]
fn a_recording_is_not_kept_waiting_by_a_long_list_in_the_program() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("log");
    let mut p = Program::start(&d.path().join("queue"), &[]);
    p.say(json!({"do": "settings", "settings": {"keep_free_bytes": 0, "total": 1}}));
    p.say(json!({"do": "add", "jobs": [{"engine": engine(), "preset": "spin", "cache": true, "config": tagged("spin", &file, 300.)}]}));
    until("the engine to work", || !log(&file).is_empty());
    for count in [0, 5000, 20_000] {
        let jobs: Vec<Value> = (0..count).map(|n| json!({"engine": engine(), "preset": "quick", "cache": true, "config": {"n": n, "of": count}})).collect();
        p.say(json!({"do": "add", "jobs": jobs, "ref": "add"}));
        // An "off" that is still waiting when the next recording starts must not undo it.
        p.say(json!({"do": "busy", "on": false, "ref": "off"}));
        let begin = Instant::now();
        p.say(json!({"do": "busy", "on": true, "ref": "on"}));
        let on = p.wait(|e| e["ref"] == "on");
        let took = begin.elapsed();
        println!("{count} jobs just added: answered in {took:?}, {on}");
        assert!(on["held"] == 1 && took < Duration::from_millis(400), "{took:?} {on}");
        if count > 0 {
            p.wait(|e| e["ref"] == "off");
            println!("  the list was ready after {:?}", begin.elapsed());
        }
        p.say(json!({"do": "list", "ref": "list"}));
        let list = p.wait(|e| e["ref"] == "list");
        assert!(list["snapshot"]["busy"] == true && list["snapshot"]["jobs"][0]["held"] == true);
        p.say(json!({"do": "busy", "on": false}));
        p.reply();
    }
    p.say(json!({"do": "stop"}));
    assert!(p.child.wait().unwrap().success());
}
