mod common;
use common::*;
use media_generate_runner::Caller;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

struct Online {
    b: Bench,
    state: PathBuf,
}

impl Online {
    fn new() -> Online {
        let mut b = Bench::new(Comfy::closed_port());
        let state = b.t.path().join("models.json");
        let program = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join(format!("examples/stand_in_models{}", std::env::consts::EXE_SUFFIX));
        b.settings.models = Some(vec![program.to_str().unwrap().into(), state.to_str().unwrap().into()]);
        b.change(|s| {
            for shot in s["scenes"][0]["shots"].as_array_mut().unwrap() {
                shot["target"] = json!({"connection": "stand-in-video", "model": "pattern", "mode": null, "size": "480p", "sound": true, "seed": null, "options": {}});
            }
        });
        let o = Online { b, state };
        o.set(json!({
            "connections": [{"id": "stand-in-video", "name": "STAND-IN video model", "type": "http", "key": "none", "state": "needs_key", "stand_in": true}],
            "limits": {"USD": {"request": "5.00", "day": "10.00", "month": "50.00"}}, "jobs": []}));
        o
    }

    fn set(&self, v: Value) {
        fs::write(&self.state, v.to_string()).unwrap();
    }

    fn change(&self, f: impl FnOnce(&mut Value)) {
        let mut v: Value = serde_json::from_slice(&fs::read(&self.state).unwrap()).unwrap();
        f(&mut v);
        self.set(v);
    }

    fn calls(&self, action: &str) -> usize {
        fs::read_to_string(format!("{}.calls", self.state.display())).unwrap_or_default().lines().filter(|l| *l == action).count()
    }

    /// A finished online job, as the contract describes it.
    fn finished(&self, id: &str, shot: &str, file: &PathBuf, seconds: u64) -> Value {
        let r = self.b.request(shot);
        json!({"id": id, "story": r["story"], "story_folder": self.b.root(), "shot": shot, "extends": null, "connection": "stand-in-video", "model": "pattern",
            "mode": "text", "state": "finished", "words": "Ready", "progress": null, "started": "2026-12-22T10:00:00Z", "task_id": "t-1", "can_cancel": false,
            "stand_in": true, "file": file, "version": null, "cost": {"currency": "USD", "estimate": "1.175", "charged": null}, "error": null,
            "made": {"by": "connection", "connection": "stand-in-video", "model": "pattern", "stand_in": true, "settings": {"seconds": seconds, "size": "480p"},
                "cost": {"currency": "USD", "estimate": "1.175", "charged": null, "note": "Stand-in. Nothing was charged."}},
            "inputs": r["inputs"], "people": "none", "subjects": []})
    }
}

#[test]
fn online_stays_off_until_there_is_a_key_and_a_limit() {
    let o = Online::new();
    let e = o.b.engine();
    let ask = || o.b.prepare(&e, json!([o.b.request("a")]))[0].clone();
    assert_eq!(ask()["refused"]["code"], "needs_key");
    o.change(|s| s["connections"][0]["key"] = json!("saved"));
    assert_eq!(ask()["refused"]["code"], "over_limit", "a starting limit nobody confirmed is not a limit the person set");
    assert_eq!(o.calls("request-prepare"), 0);
    let limits = json!({"limits": {"USD": {"request": "5.00", "day": "10.00", "month": "50.00"}}});
    for who in [Caller::Assistant, Caller::Program] {
        assert_eq!(e.call(who, "online-allow", &limits).unwrap_err().code, "person_only");
    }
    e.call(Caller::Person, "online-allow", &limits).unwrap();
    let q = ask();
    assert_eq!((&q["id"], &q["refused"]), (&json!("online-0"), &Value::Null));
    // Raised behind the person's back.
    o.change(|s| s["limits"]["USD"]["day"] = json!("10.000001"));
    assert_eq!(ask()["refused"]["code"], "over_limit");
    o.change(|s| s["limits"]["USD"]["day"] = json!("9.00"));
    assert!(ask()["refused"].is_null(), "a lower limit is fine");
    drop(e);
    let e = o.b.engine();
    let all = o.b.prepare(&e, json!([o.b.request("a"), o.b.request("b")]));
    assert_eq!((&all[0]["shot"], &all[1]["shot"], &all[1]["refused"]), (&json!("a"), &json!("b"), &Value::Null), "remembered after a restart");
    e.call(Caller::Person, "online-off", &json!({})).unwrap();
    assert_eq!(o.b.prepare(&e, json!([o.b.request("a")]))[0]["refused"]["code"], "over_limit");
    // This engine never asks to start online work, not even for a person.
    let start = json!({"quotes": [{"id": "online-0", "digest": "d"}], "approve": {"total": "1.175", "currency": "USD"}});
    assert_eq!(e.call(Caller::Person, "request-start", &start).unwrap_err().code, "not_found");
    assert_eq!(o.calls("request-start"), 0);
}

#[test]
fn a_finished_online_clip_is_filed_once() {
    let o = Online::new();
    let file = o.b.t.path().join("clip.webm");
    webm(&file, 848, 480, 17);
    o.change(|s| s["jobs"] = json!([o.finished("job-1", "a", &file, 1)]));
    let e = o.b.engine();
    let collect = || e.call(Caller::Program, "collect", &json!({})).unwrap();
    assert_eq!(collect()["filed"][0]["version"], "a-v1");
    assert_eq!(collect()["filed"], json!([]));
    // Studio stopped after filing, before telling media-models.
    o.change(|s| s["jobs"][0]["version"] = Value::Null);
    assert_eq!(collect()["filed"][0]["version"], "a-v1", "the same job is the same version");
    let now = story("story-open", &o.b.root(), json!({})).unwrap();
    assert_eq!((now["versions"].as_array().unwrap().len(), &now["versions"][0]["made"]["cost"]["estimate"]), (1, &json!("1.175")));
}

#[test]
fn a_paid_clip_that_looks_wrong_is_held_and_never_deleted() {
    let o = Online::new();
    let (short, small, broken, still) = (o.b.t.path().join("short.webm"), o.b.t.path().join("small.webm"), o.b.t.path().join("broken.webm"), o.b.t.path().join("still.png"));
    webm(&short, 848, 480, 17);
    webm(&small, 320, 240, 17);
    picture(&still, 848, 480);
    let whole = fs::read(&short).unwrap();
    fs::write(&broken, &whole[..whole.len() / 2]).unwrap();
    o.change(|s| s["jobs"] = json!([o.finished("job-1", "a", &short, 5), o.finished("job-2", "a", &small, 1), o.finished("job-3", "b", &broken, 1), o.finished("job-4", "b", &still, 1)]));
    let e = o.b.engine();
    let r = e.call(Caller::Program, "collect", &json!({})).unwrap();
    let codes: Vec<&str> = r["held"].as_array().unwrap().iter().map(|h| h["code"].as_str().unwrap()).collect();
    assert_eq!(codes[..2], ["wrong_length", "wrong_size"], "{r}");
    assert_eq!((codes.len(), codes[3], &r["filed"]), (4, "wrong_type", &json!([])), "{r}");
    assert!([&short, &small, &broken, &still].iter().all(|f| f.exists()));
    let yes = json!({"accept": ["job-1", "job-3"]});
    assert_eq!(e.call(Caller::Program, "collect", &yes).unwrap_err().code, "person_only");
    let r = e.call(Caller::Person, "collect", &yes).unwrap();
    assert_eq!(r["filed"], json!([{"job": "job-1", "shot": "a", "version": "a-v1"}]), "a file that does not open cannot be accepted: {r}");
}

#[test]
fn a_silent_or_broken_program_is_an_answer_too() {
    let mut o = Online::new();
    o.b.settings.models_wait = std::time::Duration::from_secs(12);
    o.change(|s| s["connections"][0]["key"] = json!("saved"));
    let e = o.b.engine();
    for trick in ["silent", "crash"] {
        o.change(|s| s["trick"] = json!(trick));
        assert_eq!(e.call(Caller::Person, "connections", &json!({})).unwrap_err().code, "online_unavailable", "{trick}");
        let r = e.call(Caller::Person, "check", &json!({})).unwrap();
        assert_eq!(r["online"]["state"], "not_answering");
    }
    // Lines that are not answers are skipped, and it starts again by itself.
    o.change(|s| s["trick"] = json!("noise"));
    let all = e.call(Caller::Person, "connections", &json!({})).unwrap();
    assert_eq!(all["connections"].as_array().unwrap().len(), 2, "{all}");
    let r = e.call(Caller::Person, "check", &json!({})).unwrap();
    assert!(r["lines"].to_string().contains("stays off until you set a spending limit"), "{r}");
}
