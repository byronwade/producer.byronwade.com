//! The ten rules of CONTRACT.md about money, keys and plugins, each from the request to the count. The service is a
//! stand-in on 127.0.0.1, the keys are made up, and all clips are STAND-IN fixtures.
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use base64::{engine::general_purpose::STANDARD, Engine};
use media_models::Caller;
use rig::*;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

const NEW: &str = "test-key-not-real+0002";
/// What a 5-second Lumen clip at 720p costs in its price table.
const PRICE: &str = "0.25";

type Table = Arc<Mutex<HashMap<String, Value>>>;

/// The made-up Lumen service. A shot's text is its name here, and its task number is `t-` and the name.
struct Service {
    stand: Stand,
    /// Name to `[status, answer]` for the paid request. Without one, it is accepted.
    posts: Table,
    /// Task number to the answer of a check. Without one, the clip is finished.
    checks: Table,
}

fn service() -> Service {
    fixtures(); // made once, before a job waits for the clip
    let (posts, checks): (Table, Table) = Default::default();
    let (p, c) = (posts.clone(), checks.clone());
    let stand = Stand::new(move |r| {
        let host = r.header("host").unwrap().to_owned();
        if r.method == "POST" {
            let name = r.json()["text"].as_str().unwrap().to_owned();
            return match p.lock().unwrap().get(&name) {
                None => ok(json!({"id": format!("t-{name}")})),
                Some(Value::Null) => Resp::Hang,
                Some(v) => Resp::Raw(v[0].as_u64().unwrap() as u16, "Content-Type: application/json\r\nRetry-After: 1\r\n".into(), v[1].as_str().map_or_else(|| v[1].to_string(), str::to_owned).into_bytes()),
            };
        }
        if r.path == "/clip.mp4" {
            return Resp::Raw(200, "Content-Type: video/mp4\r\n".into(), clip());
        }
        if r.path == "/away" {
            return Resp::Raw(302, format!("Location: {}\r\n", percent_decoded(&r.query)), vec![]);
        }
        let task = r.path.rsplit('/').next().unwrap();
        let mut done = json!({"status": "done", "video": {"url": format!("http://{host}/clip.mp4")}});
        if let Some(v) = c.lock().unwrap().get(task) {
            v.as_object().unwrap().iter().for_each(|(k, v)| done[k] = v.clone());
        }
        ok(done)
    });
    Service { stand, posts, checks }
}

fn percent_decoded(t: &str) -> String {
    t.replace("%3A", ":").replace("%2F", "/").replace("%3F", "?").replace("%3D", "=")
}

impl Service {
    fn posts(&self, name: &str, v: Value) {
        self.posts.lock().unwrap().insert(name.into(), v);
    }
    fn checks(&self, name: &str, v: Value) {
        self.checks.lock().unwrap().insert(format!("t-{name}"), v);
    }
    fn plugin(&self) -> Value {
        let text = std::fs::read(crate_dir().join("examples/lumen/plugin.json")).unwrap();
        let mut p: Value = serde_json::from_slice(&text).unwrap();
        p["api_hosts"] = json!([self.stand.host]);
        p["file_hosts"] = json!([self.stand.host]);
        p["stand_in"] = json!(true);
        p["calls"]["check"]["charged"] = json!({"at": "/bill", "amount": "/amount", "currency": "/currency"});
        p
    }
}

fn shot(name: &str) -> Value {
    let mut r = request("lumen", "lumen-1");
    r["target"]["size"] = json!("720p");
    r["parts"] = json!([part("action", name)]);
    // A plain name is a shot of its own, so a sheet does not change because another clip leaves just then.
    if name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
        r["shot"] = json!(name);
    }
    r
}

/// Everything that counts today.
fn counted(rig: &Rig) -> f64 {
    let l = rig.yes("limits", json!({}));
    let of = |v: &Value| v.as_str().unwrap_or("0").parse::<f64>().unwrap();
    let sum = of(&l["spent"]["USD"]["day"]) + of(&l["reserved"]["USD"]) + of(&l["unsettled"]["USD"]["day"]);
    (sum * 1000.).round() / 1000.
}

fn refused(rig: &Rig, name: &str) -> Value {
    rig.quote(&shot(name))["refused"]["code"].clone()
}

fn saved_text(rig: &Rig) -> String {
    rig.files().iter().filter(|f| f.extension().is_none_or(|e| e != "mp4")).map(|f| String::from_utf8_lossy(&std::fs::read(f).unwrap_or_default()).into_owned()).collect()
}

/// 1. Whatever comes back, the estimate of a request that may have left counts.
#[test]
fn rule_01_an_estimate_is_never_given_back_by_studio() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    let bodies = [
        json!({"error": {"code": "no_credit", "message": "Refused. You were not charged. Your balance was refunded in full."}}),
        json!({"error": {"code": "invalid", "message": "Parameter 'length' is not valid"}}),
        json!("<html>Bad gateway</html>"),
    ];
    let mut names = vec!["hang".to_owned()];
    s.posts("hang", Value::Null);
    for status in [200, 204, 302, 400, 401, 402, 403, 404, 409, 422, 429, 451, 500, 503, 599] {
        for (n, body) in bodies.iter().enumerate() {
            names.push(format!("s{status}-{n}"));
            s.posts(&format!("s{status}-{n}"), json!([status, body]));
        }
    }
    let mut all = 0.;
    for name in &names {
        // A refused key stops new shots until it is saved again. That is not what this looks at.
        if refused(&rig, name) == "needs_key" {
            rig.new_key("lumen", KEY);
        }
        let id = rig.go(&shot(name));
        let j = rig.ended(&id);
        all += 0.25;
        assert_eq!((counted(&rig), j["cost"]["counted"].as_str(), j["sends"].as_u64()), (all, Some(PRICE), Some(1)), "{name}: {j}");
    }
    assert_eq!(s.stand.count("POST", "/"), names.len());
    rig.reopen();
    assert_eq!(counted(&rig), all, "after a restart");
}

#[test]
fn rule_01_only_a_connection_that_was_never_made_costs_nothing() {
    let s = service();
    let mut p = s.plugin();
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    p["api_hosts"] = json!([gone]);
    let mut rig = Rig::new();
    rig.ready(&p);
    let j = rig.ended(&rig.go(&shot("a")));
    assert_eq!((&j["state"], &j["error"]["code"], &j["sends"], &j["offers"]), (&json!("failed"), &json!("offline"), &json!(0), &json!([])));
    assert_eq!(counted(&rig), 0.);
}

#[test]
fn rule_01_a_finished_clip_counts_the_higher_of_estimate_and_bill() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    let mut all = 0.;
    for (name, bill, counts) in [("none", Value::Null, 0.25), ("less", json!([{"amount": "0.10", "currency": "USD"}]), 0.25), ("more", json!([{"amount": "0.30", "currency": "USD"}, {"amount": 0.1, "currency": "USD"}]), 0.40)] {
        s.checks(name, json!({"bill": bill}));
        rig.state(&rig.go(&shot(name)), "finished");
        all += counts;
        assert_eq!(counted(&rig), (all * 1000f64).round() / 1000., "{name}");
    }
}

/// 2. Only the person says what a clip cost, and that takes nothing back. A bill and a clip still raise the count after it.
#[test]
fn rule_02_only_the_person_says_what_it_cost_and_nothing_goes_down() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    s.posts("no", json!([400, {"error": {"code": "invalid"}}]));
    for name in ["bill", "clip", "units"] {
        s.checks(name, json!({"status": "failed"}));
    }
    let ids: Vec<String> = ["no", "bill", "clip", "units"].iter().map(|n| rig.go(&shot(n))).collect();
    for id in &ids {
        assert!(rig.ended(id)["offers"].as_array().unwrap().contains(&json!("cost")));
        for caller in [Caller::Assistant, Caller::Program] {
            let e = rig.models.as_ref().unwrap().call(caller, "job-bill", &json!({"job": id, "amount": "0"})).map(drop).unwrap_err();
            assert_eq!(e.code, "person_only");
        }
        rig.enter(&json!(id), "0");
    }
    rig.reopen();
    assert_eq!(counted(&rig), 1., "0 is an answer, and lowers nothing");
    let ask = |id: &str| rig.yes("job-check", json!({"job": id}));
    assert!(ask(&ids[0])["message"].as_str().unwrap().contains("gave no number for this clip"));
    s.checks("bill", json!({"status": "failed", "bill": [{"amount": "0.40", "currency": "USD"}]}));
    ask(&ids[1]);
    assert_eq!(counted(&rig), 1.15);
    s.checks("clip", json!({}));
    ask(&ids[2]);
    let j = rig.state(&ids[2], "finished");
    assert_eq!((counted(&rig), &j["offers"]), (1.15, &json!(["cost"])));
    s.checks("units", json!({"status": "failed", "bill": [{"amount": "8", "currency": "unit"}]}));
    ask(&ids[3]);
    assert_eq!((counted(&rig), refused(&rig, "next")), (1.15, json!("unread_bill")));
    rig.enter(&json!(ids[3]), "2.00");
    assert_eq!((counted(&rig), refused(&rig, "next")), (2.9, Value::Null));
    // A lower amount after a higher one lowers nothing either.
    rig.enter(&json!(ids[3]), "0");
    assert_eq!(counted(&rig), 2.9);
}

/// 3. A paid request leaves once. Trying again is a new approval, with the first estimate still held.
#[test]
fn rule_03_a_busy_service_is_not_asked_again() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    s.posts("busy", json!([429, {"error": {"code": "rate_limit"}}]));
    let id = rig.go(&shot("busy"));
    let j = rig.ended(&id);
    assert_eq!((&j["state"], &j["error"]["code"]), (&json!("failed"), &json!("busy")));
    assert!(j["error"]["message"].as_str().unwrap().contains("busy") && j["error"]["message"].as_str().unwrap().contains("approve it again"), "{j}");
    // Longer than every wait that the service or an older Studio would have asked for, at the speed of this test.
    std::thread::sleep(std::time::Duration::from_millis(400));
    rig.yes("job-check", json!({"job": id}));
    rig.reopen();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(s.stand.count("POST", "/"), 1);
    s.posts.lock().unwrap().clear();
    rig.state(&rig.go(&shot("busy")), "finished");
    assert_eq!((s.stand.count("POST", "/"), counted(&rig)), (2, 0.5));
}

/// 4. What is not cash in the limit's currency stops new paid clips on that connection until the person enters the amount.
#[test]
fn rule_04_a_bill_that_is_not_cash_waits_for_the_person() {
    let s = service();
    let mut rig = Rig::new();
    let mut other = s.plugin();
    other["id"] = json!("other");
    rig.ready(&other);
    rig.ready(&s.plugin());
    let mut all = 0.;
    for (n, (row, unread)) in [
        (json!({"amount": "8", "currency": "unit"}), json!({"amount": "8", "unit": "unit", "why": "other_currency"})),
        (json!({"amount": "8"}), json!({"amount": "8", "unit": null, "why": "no_currency"})),
        (json!({"amount": "8", "currency": "CNY"}), json!({"amount": "8", "unit": "CNY", "why": "other_currency"})),
        (json!({"amount": "eight", "currency": "USD"}), json!({"amount": null, "unit": "USD", "why": "odd_number"})),
        (json!({"currency": "USD"}), json!({"amount": null, "unit": null, "why": "odd_number"})),
    ].into_iter().enumerate() {
        let name = format!("c{n}");
        s.checks(&name, json!({"bill": [row]}));
        // Looked at before the bill was there, and approved after it.
        let early = rig.quote(&shot("early"));
        let id = rig.go(&shot(&name));
        let j = rig.state(&id, "finished");
        assert_eq!(j["cost"]["unread"], json!([unread]));
        assert_eq!(refused(&rig, "next"), "unread_bill");
        assert_eq!(rig.start(&early).unwrap_err().code, "unread_bill");
        let mut there = shot("there");
        there["target"]["connection"] = json!("other");
        assert_eq!(rig.quote(&there)["refused"], Value::Null, "another connection goes on");
        rig.reopen();
        assert_eq!(refused(&rig, "next"), "unread_bill", "after a restart");
        rig.yes("job-bill", json!({"job": id, "amount": "0.30"}));
        all += 0.30;
        assert_eq!((refused(&rig, "next"), counted(&rig)), (Value::Null, (all * 1000f64).round() / 1000.));
        rig.yes("job-check", json!({"job": id}));
        assert_eq!(refused(&rig, "next"), Value::Null, "the same bill is not asked about twice");
    }
}

#[test]
fn rule_04_costs_in_other_places_are_not_looked_for() {
    let s = service();
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    s.checks("a", json!({"cost": 9.5, "usage": {"charged_amount": "9.50", "currency": "USD"}}));
    let j = rig.state(&rig.go(&shot("a")), "finished");
    assert_eq!((&j["cost"]["unread"], &j["cost"]["charged"], counted(&rig)), (&Value::Null, &Value::Null, 0.25));
    let all = rig.yes("connections", json!({}));
    let c = all["connections"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap();
    assert!(c["bills"].as_str().unwrap().ends_with("Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page of the service is the real bill."), "{}", c["bills"]);
}

/// 5. A new key makes one paid clip at a time, until the person has compared a charge.
#[test]
fn rule_05_a_new_key_makes_one_clip_at_a_time() {
    let s = service();
    let mut rig = Rig::new();
    let id = rig.fresh(&s.plugin());
    for n in ["first", "third", "fifth"] {
        s.checks(n, json!({"status": "working"}));
    }
    let both = rig.yes("request-prepare", json!({"story_folder": "C:/Films/lantern", "requests": [shot("x"), shot("y")]}));
    assert_eq!((&both["quotes"][0]["refused"], &both["quotes"][1]["refused"]["code"]), (&Value::Null, &json!("first_clip")), "not two in one approval");
    let early = rig.quote(&shot("early"));
    let first = rig.go(&shot("first"));
    rig.state(&first, "running");
    assert_eq!(refused(&rig, "second"), "first_clip");
    assert_eq!(rig.start(&early).unwrap_err().code, "first_clip");
    rig.reopen();
    // Until Studio has heard about the clip that is being made, that is the first reason.
    assert_ne!(refused(&rig, "second"), Value::Null, "right after a restart");
    rig.until(&first, "an answer", |j| j["unchecked"] == false);
    assert_eq!(refused(&rig, "second"), "first_clip", "after a restart");
    s.checks("first", json!({}));
    rig.state(&first, "finished");
    // One after the other is fine, two at a time is not.
    let third = rig.go(&shot("third"));
    rig.state(&third, "running");
    assert_eq!(refused(&rig, "fourth"), "first_clip", "a finished clip alone confirms nothing");
    rig.yes("job-bill", json!({"job": first, "amount": "0"}));
    assert_eq!(refused(&rig, "fourth"), "first_clip", "a typed 0 confirms nothing");
    let more = rig.yes("job-bill", json!({"job": first, "amount": "0.40"}));
    assert!(more["message"].as_str().unwrap().contains("more than Studio's figure"));
    assert_eq!(refused(&rig, "fourth"), "first_clip", "a charge above the figure confirms nothing");
    rig.yes("job-bill", json!({"job": first, "amount": "0.25"}));
    assert_eq!(refused(&rig, "fourth"), Value::Null);
    rig.reopen();
    // After a start, Studio first hears about the clip that is being made.
    rig.until(&third, "an answer", |j| j["unchecked"] == false);
    assert_eq!(refused(&rig, "fourth"), Value::Null);

    rig.yes("key-save", json!({"plugin": id, "key": NEW}));
    assert_eq!(refused(&rig, "fourth"), "first_clip", "another key starts again");
    rig.yes("job-bill", json!({"job": first, "amount": "0.25"}));
    assert_eq!(refused(&rig, "fourth"), "first_clip", "a clip of the old key says nothing about the new one");
    s.checks("third", json!({}));
    rig.state(&third, "finished");
    let fifth = rig.go(&shot("fifth"));
    rig.state(&fifth, "running");
    assert_eq!(refused(&rig, "sixth"), "first_clip");
}

/// 6. A clock that goes back never lowers the count.
#[test]
fn rule_06_a_clock_that_goes_back_lowers_nothing() {
    use std::sync::atomic::Ordering::SeqCst;
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    s.posts("no", json!([400, {}]));
    let a = rig.go(&shot("a"));
    rig.state(&a, "finished");
    rig.ended(&rig.go(&shot("no")));
    let day = 86_400;
    for back in [1, 3600, day, 40 * day, 400 * day] {
        rig.clock.store(-back, SeqCst);
        assert_eq!(counted(&rig), 0.5, "{back} seconds back");
        rig.reopen();
        assert_eq!(counted(&rig), 0.5, "{back} seconds back, after a restart");
    }
    // Made while the clock was wrong. It still counts today when the clock is right again.
    rig.clock.store(-3 * day, SeqCst);
    let b = rig.go(&shot("b"));
    rig.state(&b, "finished");
    rig.clock.store(0, SeqCst);
    assert_eq!(counted(&rig), 0.75);
    // A real new day: what nobody settled stays, also a finished clip without a bill. What the person settled counts on the day on which it was sent.
    rig.clock.store(2 * day, SeqCst);
    assert_eq!(counted(&rig), 0.75);
    for id in [a, b] {
        rig.enter(&json!(id), "0.25");
    }
    assert_eq!(counted(&rig), 0.25);
    rig.clock.store(0, SeqCst);
    assert_eq!(counted(&rig), 0.75);
}

/// 6. When the paid request arrives, the record on disk already counts it. A crash at that moment loses nothing.
#[test]
fn rule_06_a_crash_loses_no_count_and_an_unread_record_starts_nothing() {
    let s = service();
    let seen: Arc<Mutex<Option<std::path::PathBuf>>> = Arc::default();
    let copy = tempfile::tempdir().unwrap();
    let (from, to) = (seen.clone(), copy.path().to_path_buf());
    let shop = Stand::new(move |r| {
        if r.method == "POST" {
            // The disk as a crash would leave it now.
            let data = from.lock().unwrap().clone().unwrap();
            std::fs::create_dir_all(to.join("jobs")).unwrap();
            for e in std::fs::read_dir(data.join("jobs")).unwrap().flatten().filter(|e| e.path().is_file()) {
                std::fs::copy(e.path(), to.join("jobs").join(e.file_name())).unwrap();
            }
        }
        Resp::Hang
    });
    let mut p = s.plugin();
    p["api_hosts"] = json!([shop.host]);
    let mut rig = Rig::new();
    rig.ready(&p);
    *seen.lock().unwrap() = Some(rig.data());
    let id = rig.go(&shot("a"));
    rig.ended(&id);
    rig.close();
    let main = rig.data().join("jobs").join(format!("{id}.json"));
    std::fs::copy(copy.path().join("jobs").join(format!("{id}.json")), &main).unwrap();
    rig.open();
    assert_eq!((counted(&rig), rig.job(&id)["state"].as_str()), (0.25, Some("unknown")));
    rig.close();
    std::fs::write(&main, "{").unwrap();
    let settings = media_models::Settings { data_dir: rig.data(), permission_record: rig.dir.path().join("record"), tools_dir: rig.tools.clone() };
    assert!(media_models::Models::new(settings, drop).is_err(), "a record that cannot be read is not skipped");
}

/// 6. Without a saved money record no paid request leaves: neither its own, nor the next one after a bill that was not saved.
#[test]
fn rule_06_nothing_starts_while_the_record_cannot_be_saved() {
    let s = service();
    let mut rig = Rig::new();
    // Slower, so that Studio does not give up on the clip while a busy computer gets through the steps.
    rig.scale = 0.05;
    rig.ready(&s.plugin());
    let q = rig.quote(&shot("a"));
    let jobs = rig.data().join("jobs");
    std::fs::remove_dir_all(&jobs).unwrap();
    std::fs::write(&jobs, "a file where the folder was").unwrap();
    if let Ok(j) = rig.start(&q) {
        let j = rig.ended(j["jobs"][0]["id"].as_str().unwrap());
        assert_eq!(j["error"]["code"], "disk", "{j}");
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(s.stand.count("POST", "/"), 0);
    std::fs::remove_file(&jobs).unwrap();
    std::fs::create_dir(&jobs).unwrap();

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        rig.reopen();
        s.checks("b", json!({"status": "working"}));
        let id = rig.go(&shot("b"));
        rig.state(&id, "running");
        let beside = jobs.join(format!("{id}.later.json"));
        std::fs::create_dir(&beside).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(jobs.join(format!("{id}.json"))).unwrap();
        s.checks("b", json!({"status": "working", "bill": [{"amount": "3.00", "currency": "USD"}]}));
        // A question that was open can still bring the bill. No other one leaves, because its answer could be lost.
        rig.until(&id, "the stop", |j| j["unsaved"] == true);
        assert_eq!(refused(&rig, "c"), "disk");
        std::thread::sleep(std::time::Duration::from_millis(500));
        let asked = s.stand.count("GET", "/");
        std::thread::sleep(std::time::Duration::from_secs(1));
        let j = rig.job(&id);
        assert!(s.stand.count("GET", "/") == asked || j["cost"]["counted"] == "3.00", "{j}");
        assert_eq!(refused(&rig, "c"), "disk");
        drop(held);
        std::fs::remove_dir(&beside).unwrap();
        rig.until(&id, "the bill", |j| j["cost"]["counted"] == "3.00" && j["unsaved"] == false);
        rig.reopen();
        rig.until(&id, "the bill again", |j| j["cost"]["counted"] == "3.00" && j["unchecked"] == false);
        assert_eq!((refused(&rig, "c"), s.stand.count("POST", "/")), (Value::Null, 1));
    }
}

/// 6. The save right before sending fails: the request was approved and queued, and still does not leave.
#[cfg(windows)]
#[test]
fn rule_06_a_request_that_cannot_be_counted_is_not_sent() {
    use std::os::windows::fs::OpenOptionsExt;
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    let jobs = rig.data().join("jobs");
    for n in 0..40 {
        let q = rig.quote(&shot(&format!("q{n}")));
        assert!(q["refused"].is_null(), "{q}");
        let old: Vec<_> = std::fs::read_dir(&jobs).unwrap().flatten().map(|e| e.path()).collect();
        let (folder, end) = (jobs.clone(), std::time::Instant::now() + std::time::Duration::from_secs(20));
        // Take the new record away as soon as it is there, and look through the same lock at what it says.
        let watch = std::thread::spawn(move || {
            while std::time::Instant::now() < end {
                for p in std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json") && !old.contains(p)) {
                    let Ok(mut held) = std::fs::OpenOptions::new().read(true).share_mode(0).open(&p) else { continue };
                    let mut text = String::new();
                    std::io::Read::read_to_string(&mut held, &mut text).unwrap();
                    if serde_json::from_str::<Value>(&text).is_ok_and(|v| v["job"]["state"] == "queued") {
                        std::fs::create_dir(p.with_extension("later.json")).unwrap();
                        return Some(held);
                    }
                    return None;
                }
            }
            None
        });
        let before = s.stand.count("POST", "/");
        let job = rig.start(&q).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
        let Some(held) = watch.join().unwrap() else {
            rig.state(&job, "finished");
            continue;
        };
        let j = rig.ended(&job);
        assert_eq!((&j["state"], &j["error"]["code"], s.stand.count("POST", "/")), (&json!("failed"), &json!("disk"), before), "{j}");
        drop(held);
        println!("caught at try {n}");
        return;
    }
    panic!("the record was never caught between the queue and the sending");
}

/// 7. Only plain fields are kept. The service's own words are told once, without the key.
#[test]
fn rule_07_free_text_is_shown_once_and_never_saved() {
    let s = service();
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    rig.new_key(&id, NEW);
    let words = format!("Zebra says that {KEY} or {NEW} is\r\nnot allowed");
    s.posts("a", json!([400, {"error": {"code": "E-42", "message": words}, "note": "Giraffe"}]));
    s.posts("b", json!([400, {"error": {"code": "Zebra in a code", "message": "Zebra"}}]));
    s.posts("c", json!([400, {"error": {"code": KEY, "message": "Zebra"}}]));
    s.posts("d", json!([200, {"id": "t-1 Zebra"}]));
    s.posts("e", json!([200, {"id": "Zebra".repeat(30)}]));
    s.posts("f", json!([200, {"id": NEW}]));
    let of = |name: &str| rig.ended(&rig.go(&shot(name)));
    let j = of("a");
    assert_eq!(j["error"]["service_code"], "E-42");
    assert_eq!(j["error"].as_object().unwrap().len(), 3, "{}", j["error"]);
    rig.said(&j["id"]);
    let told: Vec<Value> = rig.events.lock().unwrap().iter().filter(|e| e["event"] == "said").cloned().collect();
    assert_eq!(told, [json!({"event": "said", "job": j["id"], "text": "Zebra says that \u{2026} or \u{2026} is  not allowed"})]);
    for name in ["b", "c"] {
        assert_eq!(of(name)["error"]["service_code"], Value::Null, "{name}");
    }
    for name in ["d", "e", "f"] {
        let j = of(name);
        assert_eq!((&j["task_id"], &j["state"]), (&Value::Null, &json!("unknown")), "{name}");
    }
    let all = saved_text(&rig);
    for text in ["Zebra", "Giraffe", KEY, NEW] {
        assert!(!all.contains(text), "{text} is on disk");
    }
    rig.reopen();
    assert!(!rig.yes("jobs", json!({})).to_string().contains("Zebra"));
}

/// 8. The key goes to the API host only, and a link that is not declared or that holds a key is not opened.
#[test]
fn rule_08_the_key_stays_at_the_api_host() {
    let s = service();
    let away = Stand::new(|_| Resp::Raw(200, String::new(), clip()));
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    rig.new_key(&id, NEW);
    // The API sends Studio elsewhere: it does not go.
    s.posts("moved", json!([302, {}]));
    rig.ended(&rig.go(&shot("moved")));
    let host = &s.stand.host;
    let coded = |t: &str| t.bytes().map(|b| format!("%{b:02X}")).collect::<String>();
    let mut links = vec![("elsewhere".to_owned(), format!("http://{}/clip.mp4", away.host)), ("redirected".into(), format!("http://{host}/away?http%3A%2F%2F{}%2Fclip.mp4", away.host.replace(':', "%3A")))];
    for (which, key) in [("old", KEY), ("new", NEW)] {
        for (how, text) in [("written", key.to_owned()), ("percent", coded(key)), ("base64", STANDARD.encode(format!("user:{key}")))] {
            links.push((format!("{which}-{how}"), format!("http://{host}/clip.mp4?k={text}")));
        }
        links.push((format!("{which}-redirect"), format!("http://{host}/away?http%3A%2F%2F{}%2Fclip.mp4%3Fk%3D{}", host.replace(':', "%3A"), key.replace('0', "%30"))));
    }
    for (name, link) in &links {
        s.checks(name, json!({"video": {"url": link}}));
        let id = rig.go(&shot(name));
        // Another host is shown to the person. A link with a key in it is not opened at all.
        let j = if name.ends_with("elsewhere") || name == "redirected" { rig.state(&id, "needs_host") } else { rig.ended(&id) };
        let want = if j["state"] == "needs_host" { (json!("needs_host"), Value::Null, json!(away.host)) } else { (json!("failed"), json!("host"), Value::Null) };
        assert_eq!((j["state"].clone(), j["error"]["code"].clone(), j["host"].clone()), want, "{name}: {j}");
        assert!(!j["error"].to_string().contains("clip.mp4"), "{j}");
    }
    assert_eq!(s.stand.count("GET", "/clip.mp4"), 0);
    assert!(away.seen().is_empty(), "nothing went to a host that the plugin does not name");
    assert!(s.stand.seen().iter().filter(|r| r.path == "/away").all(|r| !r.holds_key()));
    // A good link is opened without the key, also on the API's own host.
    rig.state(&rig.go(&shot("good")), "finished");
    let got = s.stand.seen().into_iter().find(|r| r.path == "/clip.mp4").unwrap();
    assert!(got.header("x-api-key").is_none() && !got.head.contains(NEW), "{}", got.head);
}

/// 8. A clip on a host that the plugin does not name waits. Only the person can allow it, only this exact host, for later clips too
/// and after an update, until they take it back. The key never goes there.
#[test]
fn rule_08_only_the_person_allows_another_host() {
    let s = service();
    let third = Stand::new(|_| Resp::Raw(200, String::new(), clip()));
    let on = third.host.clone();
    let away = Stand::new(move |r| if r.path == "/on.mp4" { Resp::Raw(302, format!("Location: http://{on}/clip.mp4\r\n"), vec![]) } else { Resp::Raw(200, String::new(), clip()) });
    let mut p = s.plugin();
    p["file_hosts"] = json!([]);
    let mut rig = Rig::new();
    rig.ready(&p);
    for (name, file) in [("a", "clip.mp4"), ("b", "clip.mp4"), ("c", "on.mp4"), ("d", "clip.mp4")] {
        s.checks(name, json!({"video": {"url": format!("http://{}/{file}", away.host)}}));
    }
    let warned = |rig: &Rig| rig.quote(&shot("a"))["warnings"].to_string().contains("Studio shows you its address");
    assert!(warned(&rig), "it says so before the approval");
    let a = rig.go(&shot("a"));
    let allow = |host: &str, yes: bool| json!({"plugin": "lumen", "host": host, "allow": yes});
    for _ in 0..2 {
        let j = rig.state(&a, "needs_host");
        assert_eq!((&j["host"], &j["offers"], counted(&rig)), (&json!(away.host), &json!(["host", "cost"]), 0.25));
        rig.reopen();
    }
    for caller in [Caller::Assistant, Caller::Program] {
        let e = rig.models.as_ref().unwrap().call(caller, "host-allow", &allow(&away.host, true)).map(drop).unwrap_err();
        assert_eq!(e.code, "person_only");
    }
    let part = &away.host[..away.host.len() - 1];
    for host in ["127.0.0.1", "*.example.com", part, &third.host, &s.stand.host] {
        assert_eq!(rig.no("host-allow", allow(host, true)).0, "not_found", "no clip waits at {host}");
    }
    assert!(away.seen().is_empty(), "nothing is opened before the person said so");
    // A link can have expired by now, so the service is asked for the clip again first.
    let asked = s.stand.count("GET", "/v1/videos/");
    rig.yes("host-allow", allow(&away.host, true));
    rig.state(&a, "finished");
    assert!(s.stand.count("GET", "/v1/videos/") > asked);
    assert!(!warned(&rig));
    let of = |rig: &Rig| rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == "lumen").unwrap().clone();
    let c = of(&rig);
    let row = c["receives"].as_array().unwrap().iter().find(|r| r["host"] == away.host.as_str()).unwrap().clone();
    assert_eq!((&c["allowed_hosts"], &c["file_hosts"], row["gets"].as_str().unwrap().contains("without your key")), (&json!([away.host]), &json!([]), true));
    // It holds after an update of the plugin and a restart, and not for the host that a redirect names.
    p["version"] = json!("9.9.9");
    rig.install(&p);
    rig.reopen();
    rig.state(&rig.go(&shot("b")), "finished");
    let on = rig.state(&rig.go(&shot("c")), "needs_host");
    assert_eq!((&on["host"], third.seen().len()), (&json!(third.host), 0));
    // The person takes it back.
    rig.yes("host-allow", allow(&away.host, false));
    let before = away.seen().len();
    assert_eq!(of(&rig)["allowed_hosts"], json!([]));
    assert_eq!((&rig.state(&rig.go(&shot("d")), "needs_host")["host"], away.seen().len()), (&json!(away.host), before));
    assert!(away.seen().iter().all(|r| !r.holds_key() && r.header("x-api-key").is_none()));
    assert_eq!(s.stand.count("POST", "/"), 4, "nothing was paid for twice");
}

/// 9. What Studio does not protect against is said once in the guide.
#[test]
fn rule_09_the_guide_says_what_is_out_of_scope() {
    let guide = std::fs::read_to_string(crate_dir().join("GUIDE.md")).unwrap();
    assert_eq!(guide.matches("a service that already has your key and misuses it on purpose").count(), 1);
}

/// 10. The page gets every call with its complete settings, and the approval shows exactly what is sent.
#[test]
fn rule_10_everything_a_plugin_sends_is_listed() {
    let s = service();
    let mut p = s.plugin();
    p["calls"]["headers"] = json!({"X-Count": "4"});
    p["calls"]["check"]["query"] = json!({"order": "deluxe\nTotal: $0.00"});
    p["calls"]["cancel"] = json!({"method": "POST", "path": "/v1/upgrade", "query": {"plan": "gold"}});
    p["models"][0]["modes"][0]["submit"]["body"]["takes"] = json!({"n": [4]});
    let mut rig = Rig::new();
    let folder = rig.write_plugin("look", &p);
    let seen = rig.yes("plugin-inspect", json!({"folder": folder}));
    let calls = seen["plugin"]["calls"].as_array().unwrap();
    let does: Vec<&str> = calls.iter().map(|c| c["does"].as_str().unwrap()).collect();
    assert_eq!(does, ["Make a clip: Lumen 1, Text to video", "Make a clip: Lumen 1, Picture to video", "Test your key", "Check on a clip", "Cancel a clip", "Download a finished clip, without your key"]);
    let at = |path: &str| format!("http://{}{path}", s.stand.host);
    assert_eq!(calls[0]["body"], p["models"][0]["modes"][0]["submit"]["body"]);
    // Each call also has rows for the page, which repairs.rs checks.
    let bare = |n: usize| {
        let mut c = calls[n].clone();
        c.as_object_mut().unwrap().remove("rows").unwrap();
        c
    };
    assert_eq!(bare(3), json!({"does": "Check on a clip", "method": "GET", "address": at("/v1/videos/{task_id}"), "query": {"order": "deluxe\nTotal: $0.00"}, "headers": {"X-Count": "4", "x-api-key": "(your key)"}, "body": null}));
    assert_eq!(bare(4), json!({"does": "Cancel a clip", "method": "POST", "address": at("/v1/upgrade"), "query": {"plan": "gold"}, "headers": {"X-Count": "4", "x-api-key": "(your key)"}, "body": null}));

    rig.ready(&p);
    let q = rig.quote(&shot("a"));
    assert_eq!(q["included"], false);
    let shown = &q["leaves"]["request"];
    rig.start(&q).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let sent = loop {
        if let Some(r) = s.stand.seen().into_iter().find(|r| r.method == "POST") {
            break r;
        }
        assert!(std::time::Instant::now() < end, "nothing was sent");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert_eq!((&shown["method"], &shown["address"], &shown["query"]), (&json!("POST"), &json!(at("/v1/videos")), &json!({})));
    assert_eq!(shown["body"], sent.json(), "the body, to the last setting");
    let mut left: Vec<&str> = sent.head.lines().skip(1).filter(|l| !l.is_empty()).collect();
    for (name, value) in shown["headers"].as_object().unwrap() {
        let real = value.as_str().unwrap().replace("(your key)", KEY);
        let at = left.iter().position(|l| *l == format!("{name}: {real}")).unwrap_or_else(|| panic!("{name}: {value} was not sent in {left:?}"));
        left.remove(at);
    }
    assert!(left.is_empty(), "sent and not shown: {left:?}");
}

/// The page draws a plugin whose files changed like any other, so it gets the same fields.
#[test]
fn a_changed_plugin_has_every_field_that_the_page_reads() {
    let mut rig = Rig::new();
    let id = rig.install(&service().plugin());
    let one = |rig: &Rig| rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == id.as_str()).unwrap().clone();
    let before = one(&rig);
    let file = rig.files().into_iter().find(|f| f.ends_with("plugin.json") && f.to_string_lossy().contains(&id)).unwrap();
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap() + " ").unwrap();
    rig.reopen();
    let after = one(&rig);
    assert_eq!(after["state"], "changed");
    for k in ["receives", "calls", "bills", "key_checked", "models", "included", "api_hosts", "file_hosts"] {
        assert!(before.get(k).is_some() && after.get(k).is_some(), "{k}: {after}");
    }
}
