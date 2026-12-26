//! The money and key rules of CONTRACT.md, each as one table that runs from the request to the count. The services are
//! stand-ins on 127.0.0.1, the keys are made up, and all pictures and clips are STAND-IN fixtures.
#![recursion_limit = "512"]
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use base64::{engine::general_purpose::STANDARD_NO_PAD as B64, Engine};
use rig::*;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const PRICE: &str = "1.175";
/// With every sign that needs an escape somewhere.
const OLD: &str = "made-up/\"old+key=0001";

fn cents(text: &str) -> i64 {
    let (a, b) = text.split_once('.').unwrap_or((text, ""));
    a.parse::<i64>().unwrap() * 1000 + format!("{b:0<3}")[..3].parse::<i64>().unwrap()
}

/// Everything that counts against the limits, in thousandths.
fn counted(rig: &Rig) -> i64 {
    let l = rig.yes("limits", json!({}));
    let of = |v: &Value| v.as_str().map_or(0, cents);
    of(&l["spent"]["USD"]["day"]) + of(&l["reserved"]["USD"]) + of(&l["unsettled"]["USD"]["day"])
}

/// A shot of its own whose text says which row of a table it is. The stand-in reads it back.
fn row(id: &str, tag: &str) -> Value {
    let mut r = request(id, "kling-4-0");
    let shot: String = tag.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(60).collect();
    (r["shot"], r["parts"]) = (json!(shot), json!([part("action", tag)]));
    r
}

fn tag(r: &Req) -> String {
    if r.method == "POST" { r.json()["prompt"].as_str().unwrap_or("").to_owned() } else { r.query.trim_start_matches("task_ids=").to_owned() }
}

fn plain_kling(host: &str) -> Value {
    let mut p = pointed("kling", host);
    p["calls"]["find"] = Value::Null;
    p
}

fn jobs(rig: &Rig) -> BTreeMap<String, Value> {
    rig.yes("jobs", json!({}))["jobs"].as_array().unwrap().iter().map(|j| (j["id"].as_str().unwrap().to_owned(), j.clone())).collect()
}

/// Every status, with a plain answer and with a task number in an odd place. Then a restart.
#[test]
fn every_status_from_200_to_599() {
    let odd = [json!({"id": "t-9"}), json!({"data": {"task": {"id": 7}}}), json!({"error": {"details": [{"jobId": "x1"}]}}), json!({"message": "Task 81234 already exists"}), json!({"raw": "{\"task_id\":\"t9\"}"})];
    let s = Stand::new(move |r| {
        let t = tag(r);
        let (status, sign) = t.split_once('-').unwrap();
        let (status, sign): (u16, usize) = (status.parse().unwrap(), sign.parse().unwrap());
        let mut body = json!({"code": if status == 429 { 1303 } else { 1201 }, "message": "Not possible now", "request_id": "17f20503-6c24-4c16-946b-35dbbce2af2f"});
        if sign > 0 {
            odd[sign - 1].as_object().unwrap().iter().for_each(|(k, v)| body[k] = v.clone());
        }
        // A stand-in that sends a body with every status, also where the standard has none.
        Resp::Raw(status, "Content-Type: application/json\r\n".into(), body.to_string().into_bytes())
    });
    let mut rig = Rig::new();
    let id = rig.ready(&plain_kling(&s.host));
    let mut rows = BTreeMap::new();
    for status in 200..=599 {
        for sign in [0, 1 + status % 5] {
            rows.insert(rig.go(&row(&id, &format!("{status}-{sign}"))), (status, sign));
        }
    }
    let check = |rig: &Rig, when: &str| {
        let all = jobs(rig);
        for (job, (status, sign)) in &rows {
            let j = &all[job];
            assert_eq!((j["cost"]["counted"].as_str().unwrap(), j["sends"].as_u64(), &j["offers"]), (PRICE, Some(1), &json!(["cost"])), "{when} {status} {sign}: {j}");
        }
        assert_eq!(counted(rig), rows.len() as i64 * cents(PRICE), "{when}");
    };
    rows.keys().for_each(|job| drop(rig.ended(job)));
    check(&rig, "at the end");
    rig.reopen();
    check(&rig, "after a restart");
    let mut posts = BTreeMap::new();
    s.seen().iter().filter(|r| r.method == "POST").for_each(|r| *posts.entry(tag(r)).or_insert(0) += 1);
    for (status, sign) in rows.values() {
        assert_eq!(posts[&format!("{status}-{sign}")], 1, "{status} {sign}");
    }
    println!("{} requests, none gave the money back", rows.len());
    // And neither does an amount of 0.
    let before = counted(&rig);
    rows.keys().take(40).for_each(|job| drop(rig.enter(&json!(job), "0")));
    assert_eq!(counted(&rig), before);
}

/// Records from older versions, which had no count of clear refusals and sometimes none of sends. What was released there counts again.
#[test]
fn an_old_record_never_gives_money_back() {
    let s = Stand::new(|_| Resp::Json(500, json!({})));
    let mut rig = Rig::new();
    let id = rig.ready(&plain_kling(&s.host));
    let job = rig.go(&row(&id, "x"));
    rig.until(&job, "an end", |j| j["state"] == "unknown");
    rig.close();
    let folder = rig.data().join("jobs");
    let first: Value = serde_json::from_slice(&std::fs::read(folder.join(format!("{job}.json"))).unwrap()).unwrap();
    std::fs::remove_file(folder.join(format!("{job}.json"))).unwrap();
    let mut rows = Vec::new();
    for state in ["queued", "sending", "unknown", "needs_host", "finished", "failed", "cancelled"] {
        for sends in [None, Some(0), Some(1), Some(2)] {
            for (gone, charged) in [("", None), ("", Some("0.50")), ("", Some("3.50")), ("returned", None), ("released", None), ("released", Some("3.50"))] {
                let mut r = first.clone();
                let name = format!("old{}", rows.len());
                for k in ["finds", "ready", "expected"] {
                    r.as_object_mut().unwrap().remove(k);
                }
                for k in ["returned", "released"] {
                    r[k] = json!(k == gone);
                }
                r["job"]["id"] = json!(name);
                r["job"]["state"] = json!(state);
                r["job"]["error"] = Value::Null;
                r["job"]["cost"] = json!({"currency": "USD", "estimate": PRICE, "charged": charged});
                match sends {
                    Some(n) => r["job"]["sends"] = json!(n),
                    None => drop(r["job"].as_object_mut().unwrap().remove("sends")),
                }
                std::fs::write(folder.join(format!("{name}.json")), r.to_string()).unwrap();
                // Free only when it says that it never left and has no bill or clip. What the old version gave back by itself counts again.
                let free = ["queued", "failed", "cancelled"].contains(&state) && sends == Some(0) && charged.is_none();
                rows.push((name, if free { 0 } else { charged.map_or(0, cents).max(cents(PRICE)) }));
            }
        }
    }
    for turn in 0..2 {
        rig.open();
        for (name, want) in &rows {
            let j = rig.until(name, "to settle down", |j| !["queued", "sending"].contains(&j["state"].as_str().unwrap()));
            assert_eq!(cents(j["cost"]["counted"].as_str().unwrap()), *want, "turn {turn}: {j}");
        }
        assert_eq!(counted(&rig), rows.iter().map(|r| r.1).sum::<i64>(), "turn {turn}");
        rig.close();
    }
    println!("{} old records, read twice", rows.len());
}

/// every bill at every step, with a restart in between, for a clip that is made, fails or is cancelled there.
#[test]
fn no_bill_lowers_the_count_at_any_step() {
    let bills = [("missing", None), ("zero", Some("0")), ("low", Some("0.01")), ("same", Some("1.175")), ("high", Some("3.50"))];
    // No bill comes before all clips are ordered, so that each has the same estimate.
    let step = Arc::new(Mutex::new("order"));
    let (now, c) = (step.clone(), clip());
    let host: Arc<Mutex<String>> = Arc::default();
    let own = host.clone();
    let s = Stand::new(move |r| {
        if r.path.starts_with("/clip") {
            return Resp::Raw(200, String::new(), c.clone());
        }
        let t = tag(r);
        if r.method == "POST" {
            return ok(json!({"code": 0, "data": {"id": t, "status": "submitted"}}));
        }
        let parts: Vec<&str> = t.split('-').collect();
        let step = *now.lock().unwrap();
        let last = step == "end";
        let bill = if last { parts[2] } else if step == "order" { "missing" } else { parts[1] };
        let amount = bills.iter().find(|b| b.0 == bill).unwrap().1;
        let mut d = json!({"id": t, "status": if last { parts[0] } else { "processing" }, "outputs": [{"type": "video", "url": format!("http://{}/clip.mp4", own.lock().unwrap())}]});
        if let Some(a) = amount {
            d["billing"] = json!([{"charge_type": "cash", "amount": a, "currency": "USD"}]);
        }
        ok(json!({"code": 0, "data": [d]}))
    });
    *host.lock().unwrap() = s.host.clone();
    let mut rig = Rig::new();
    // Each question is written down before and after, so 50 clips at 250 times the real speed would only wait for the disk.
    rig.scale = 0.05;
    let id = rig.ready(&plain_kling(&s.host));
    let mut rows = Vec::new();
    for end in ["succeeded", "failed"] {
        for (during, d) in bills {
            for (after, a) in bills {
                rows.push((rig.go(&row(&id, &format!("{end}-{during}-{after}"))), end, d, a));
            }
        }
    }
    // A clip that has not left yet is not sent any more when an earlier one turns out to cost more.
    for (job, ..) in &rows {
        rig.until(job, "the order", |j| j["task_id"].is_string());
    }
    *step.lock().unwrap() = "processing";
    let least = |seen: &[Option<&str>]| seen.iter().flatten().map(|b| cents(b)).max().unwrap_or(0).max(cents(PRICE));
    for turn in 0..2 {
        for (job, _, d, _) in &rows {
            let want = least(&[*d]);
            let j = rig.until(job, "the bill", |j| j["state"] == "running" && (d.is_none() || !j["cost"]["charged"].is_null()));
            assert_eq!(cents(j["cost"]["counted"].as_str().unwrap()), want, "running, turn {turn}: {j}");
        }
        assert_eq!(counted(&rig), rows.iter().map(|r| least(&[r.2])).sum::<i64>());
        if turn == 0 {
            rig.reopen();
        }
    }
    *step.lock().unwrap() = "end";
    for turn in 0..2 {
        for (job, end, d, a) in &rows {
            let j = rig.ended(job);
            assert_eq!(j["state"], if *end == "succeeded" { "finished" } else { "failed" }, "{j}");
            assert_eq!(cents(j["cost"]["counted"].as_str().unwrap()), least(&[*d, *a]), "ended, turn {turn}, {d:?} then {a:?}: {j}");
            let highest = [d, a].into_iter().flatten().map(|b| cents(b)).max();
            assert_eq!(j["cost"]["charged"].as_str().map(cents), highest, "the highest bill is shown: {j}");
        }
        assert_eq!(counted(&rig), rows.iter().map(|r| least(&[r.2, r.3])).sum::<i64>());
        if turn == 0 {
            rig.reopen();
        }
    }
}

/// A clip that is ready but was not saved stays counted, whatever the person enters.
#[test]
fn a_ready_clip_that_was_not_saved_stays_counted() {
    let ways = [("nobody there", "http://127.0.0.1:9/x.mp4", "unknown"), ("not a clip", "/words", "failed"), ("gone", "/gone", "unknown"), ("another host", "http://127.0.0.1:10/x.mp4", "needs_host")];
    for (name, link, state) in ways {
        let host: Arc<Mutex<String>> = Arc::default();
        let own = host.clone();
        let s = Stand::new(move |r| match (r.method.as_str(), r.path.as_str()) {
            ("POST", _) => ok(json!({"code": 0, "data": {"id": "t1"}})),
            (_, "/words") => Resp::Raw(200, String::new(), b"no clip".to_vec()),
            (_, "/gone") => Resp::Raw(404, String::new(), vec![]),
            _ => {
                let url = if link.starts_with('/') { format!("http://{}{link}", own.lock().unwrap()) } else { link.into() };
                ok(json!({"code": 0, "data": [{"id": "t1", "status": "succeeded", "outputs": [{"type": "video", "url": url}]}]}))
            }
        });
        *host.lock().unwrap() = s.host.clone();
        let mut rig = Rig::new();
        let mut p = plain_kling(&s.host);
        p["file_hosts"] = json!([s.host, "127.0.0.1:9"]);
        let id = rig.ready(&p);
        let job = rig.go(&row(&id, "x"));
        for _ in 0..2 {
            let j = rig.state(&job, state);
            assert_eq!((counted(&rig), j["offers"].as_array().unwrap().contains(&json!("cost"))), (cents(PRICE), true), "{name}: {j}");
            rig.enter(&json!(job), "0");
            assert_eq!(counted(&rig), cents(PRICE), "{name}");
            rig.close();
            let n = rig.events.lock().unwrap().len();
            rig.open();
            // The next start tries a clip that has not ended once more, before it is at rest again.
            let tried = || rig.events.lock().unwrap()[n..].iter().any(|e| e["job"]["state"] == "downloading");
            rig.until(&job, "the next try", |_| state != "unknown" || tried());
        }
    }
}

/// M5: only the approved call may go to an address that makes clips.
#[test]
fn no_other_call_goes_to_a_paid_address() {
    let rig = Rig::new();
    let mut n = 0;
    for call in ["cancel", "check", "find", "test"] {
        for method in ["POST", "PUT", "DELETE"] {
            for path in ["/text-to-video/kling-4.0", "/text-to-video/kling-4.0/", "//text-to-video//kling-4.0", "/text-to-video/./kling-4.0", "/x/../text-to-video/kling-4.0", "/text-to-video/kling-4%2E0", "/TEXT-TO-VIDEO/kling-4.0", "/text-to-video/{task_id}", "/{task_id}/kling-4.0"] {
                let mut p = pointed("kling", "127.0.0.1:9");
                let c = json!({"method": method, "path": path});
                if p["calls"][call].is_null() { p["calls"][call] = c } else { p["calls"][call]["method"] = c["method"].clone(); p["calls"][call]["path"] = c["path"].clone() }
                let (code, _) = rig.no("plugin-inspect", json!({"folder": rig.write_plugin("bad", &p)}));
                assert_eq!(code, "bad_plugin", "{call} {method} {path}");
                n += 1;
            }
        }
    }
    println!("{n} calls refused");
}

/// The approval shows the whole body, whatever is in it, and exactly that is sent. Studio does not judge it.
#[test]
fn what_is_approved_is_what_is_sent() {
    let s = Stand::new(|r| if r.method == "POST" { ok(json!({"code": 0, "data": {"id": "t1"}})) } else { ok(json!({"code": 0, "data": [{"id": "t1", "status": "processing"}]})) });
    for more in [json!({}), json!({"list": [[{"count": 4}]]}), json!({"extra": {"duration": "auto"}}), json!({"raw": "{\"n\": 3}"}), json!({"line": "one\nCost: $0.00"})] {
        let mut rig = Rig::new();
        let mut p = plain_kling(&s.host);
        for m in p["models"][0]["modes"].as_array_mut().unwrap() {
            more.as_object().unwrap().iter().for_each(|(k, v)| m["submit"]["body"][k] = v.clone());
        }
        let id = rig.ready(&p);
        let q = rig.quote(&row(&id, "x"));
        let before = s.seen().len();
        let job = rig.start(&q).map_err(|e| e.message).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
        rig.state(&job, "running");
        let sent = s.seen()[before..].iter().find(|r| r.method == "POST").unwrap().json();
        assert_eq!(sent, q["leaves"]["request"]["body"], "{more}");
    }
}

/// The included plugins give a price in nearly every mode, size and length.
#[test]
fn included_plugins_ask_for_what_was_priced() {
    let (mut quotes, mut all, mut modes) = (0, std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    for name in ["kling", "runway", "minimax", "seedance", "luma", "replicate"] {
        let mut rig = Rig::new();
        let p = pointed(name, "127.0.0.1:9");
        let id = rig.ready(&p);
        for m in p["models"].as_array().unwrap() {
            if m["prices"].as_array().is_none_or(Vec::is_empty) {
                let _ = rig.call("price-set", json!({"plugin": id, "model": m["id"], "currency": "USD", "prices": [{"when": {}, "charges": [{"per": "output_second", "amount": "0.20"}]}]}));
            }
            for mode in m["modes"].as_array().unwrap() {
                all.insert(format!("{name} {} {}", m["id"], mode["id"]));
                for size in ["480p", "720p", "1080p", "1440p", "4k"] {
                    for seconds in [4, 5, 6, 8, 10, 15] {
                        for aspect in ["16:9", "9:16", "1:1"] {
                            let mut r = request(&id, m["id"].as_str().unwrap());
                            r["target"]["mode"] = mode["id"].clone();
                            (r["target"]["size"], r["seconds"], r["aspect"]) = (json!(size), json!(seconds), json!(aspect));
                            let takes = &mode["accepts"];
                            if takes["first_frame"] == "required" { r["first_frame"] = frame("p01.png"); }
                            if ["required", "optional"].contains(&takes["last_frame"].as_str().unwrap()) { r["last_frame"] = frame("p02.png"); }
                            if takes["references"].as_u64() > Some(0) { r["references"] = json!([reference("r1", "p03.png"), reference("r2", "p04.png")]); }
                            let q = rig.quote(&r);
                            if q["refused"].is_null() {
                                quotes += 1;
                                modes.insert(format!("{name} {} {}", m["id"], mode["id"]));
                            }
                        }
                    }
                }
            }
        }
    }
    println!("{quotes} quotes in {} of {} modes. No price for {:?}", modes.len(), all.len(), all.difference(&modes).collect::<Vec<_>>());
    assert!(modes.len() * 10 >= all.len() * 9, "too few modes gave a price: {modes:?}");
}

/// the test names the host that really gets the key, and a key typed into a shot is stopped.
#[test]
fn a_key_goes_where_the_page_says() {
    let (a, b) = (Stand::new(|_| ok(json!({"code": 0}))), Stand::new(|_| ok(json!({"code": 0}))));
    let mut rig = Rig::new();
    let mut p = plain_kling(&a.host);
    p["api_hosts"] = json!([a.host, b.host]);
    p["calls"]["test"]["host"] = json!(b.host);
    let id = rig.ready(&p);
    rig.new_key(&id, OLD);
    let c = rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == id.as_str()).unwrap().clone();
    let t = rig.yes("key-test", json!({"plugin": id}));
    let got: Vec<&String> = [&a, &b].into_iter().filter(|s| s.seen().iter().any(|r| r.head.contains(OLD))).map(|s| &s.host).collect();
    assert_eq!((json!(got), &c["test_host"]), (t["hosts"].clone(), &json!(b.host)));
    for f in [OLD.to_owned(), OLD.bytes().map(|b| format!("%{b:02X}")).collect(), B64.encode(OLD)] {
        let q = rig.quote(&row(&id, &format!("A lamp named {f} turns on.")));
        assert_eq!(q["refused"]["code"], "key_in_text", "{f}");
        assert!(!q["refused"].to_string().contains("key=0001"));
    }
}
