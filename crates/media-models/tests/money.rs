//! What counts against the limits when a bill is odd or a record cannot be saved. The services are stand-ins on 127.0.0.1,
//! the keys are made up, and all clips are STAND-IN fixtures.
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use rig::*;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const PRICE: &str = "1.175";

fn kling(host: &str, files: &[&str]) -> Value {
    let mut p = pointed("kling", host);
    if !files.is_empty() {
        p["file_hosts"] = json!(files);
    }
    p["calls"]["find"] = Value::Null;
    p
}

fn shot(id: &str) -> Value {
    request(id, "kling-4-0")
}

fn taken() -> Resp {
    ok(json!({"code": 0, "data": {"id": "t1"}}))
}

fn task(more: Value) -> Value {
    let mut t = json!({"id": "t1", "status": "processing"});
    more.as_object().unwrap().iter().for_each(|(k, v)| t[k] = v.clone());
    json!({"code": 0, "data": [t]})
}

fn done(url: &str) -> Value {
    task(json!({"status": "succeeded", "outputs": [{"type": "video", "url": url}]}))
}

type Now = Arc<Mutex<Value>>;

/// A service whose answer to a status check can be changed.
fn service() -> (Stand, Now) {
    let now: Now = Arc::new(Mutex::new(task(json!({}))));
    let answer = now.clone();
    (Stand::new(move |r| if r.method == "POST" { taken() } else { ok(answer.lock().unwrap().clone()) }), now)
}

fn say(now: &Now, v: Value) {
    *now.lock().unwrap() = v;
}

fn files(bytes: Vec<u8>) -> Stand {
    Stand::new(move |_| Resp::Raw(200, String::new(), bytes.clone()))
}

fn counted(j: &Value) -> &str {
    j["cost"]["counted"].as_str().unwrap()
}

fn cash(amount: &str, currency: &str) -> Value {
    json!({"charge_type": "cash", "amount": amount, "currency": currency})
}

fn next(rig: &Rig, id: &str) -> Value {
    rig.quote(&shot(id))["refused"]["code"].clone()
}

/// No size of bill and no failed save lowers what counts.
#[test]
fn a_count_survives_huge_bills_and_failed_saves() {
    let (s, now) = service();
    let bill = |rows: Value| json!({"code": 0, "data": [{"id": "t1", "status": "processing", "billing": rows}]});
    let cash = |a: &str| json!({"charge_type": "cash", "amount": a, "currency": "USD"});
    let mut rig = Rig::new();
    let id = rig.ready(&kling(&s.host, &[]));
    let job = rig.go(&shot(&id));
    *now.lock().unwrap() = bill(json!([cash("9.00")]));
    rig.until(&job, "the bill", |j| counted(j).starts_with("9"));
    *now.lock().unwrap() = bill(json!([cash("999999999"), cash("1")]));
    rig.until(&job, "the huge bill", |j| counted(j) == "1000000000.00");
    *now.lock().unwrap() = bill(json!([cash("99999999999999999999")]));
    rig.reopen();
    let j = rig.until(&job, "more than Studio can add up", |j| j["cost"]["unread"].is_array() || counted(j).len() > 13);
    assert!(counted(&j).len() >= 13, "{j}");
    assert_ne!(rig.quote(&shot(&id))["refused"], Value::Null);

    // Another program holds the job's file open while the bill comes.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let (s, now) = service();
        let mut rig = Rig::new();
        let id = rig.ready(&kling(&s.host, &[]));
        let job = rig.go(&shot(&id));
        rig.state(&job, "running");
        let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(rig.data().join(format!("jobs/{job}.json"))).unwrap();
        *now.lock().unwrap() = bill(json!([cash("9.00")]));
        rig.until(&job, "the bill", |j| counted(j).starts_with("9"));
        *now.lock().unwrap() = bill(json!([]));
        rig.close();
        drop(hold);
        rig.open();
        assert!(counted(&rig.job(&job)).starts_with('9'), "{}", rig.job(&job));
    }
}

/// A row that is still empty while the clip is made is no cost. At the end it is one that nobody can read.
#[test]
fn an_empty_row_waits_for_the_end() {
    let f = files(clip());
    for row in [json!({"charge_type": "cash", "amount": null, "currency": null}), json!({})] {
        for filled in [true, false] {
            let (s, now) = service();
            let mut rig = Rig::new();
            let id = rig.ready(&kling(&s.host, &[&f.host]));
            say(&now, task(json!({"billing": [row]})));
            let job = rig.go(&shot(&id));
            rig.state(&job, "running");
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(next(&rig, &id), Value::Null, "while it is made");
            let mut end = done(&format!("http://{}/c.mp4", f.host));
            end["data"][0]["billing"] = json!([if filled { cash(PRICE, "USD") } else { row.clone() }]);
            say(&now, end);
            let j = rig.state(&job, "finished");
            assert_eq!((j["cost"]["unread"].is_null(), j["cost"]["charged"] == PRICE), (filled, filled), "{row}: {}", j["cost"]);
            assert_eq!(next(&rig, &id), if filled { Value::Null } else { json!("unread_bill") }, "{row}");
        }
    }
}
