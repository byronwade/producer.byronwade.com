//! One test for each defect that a review of the ten rules reproduced. The services are stand-ins on 127.0.0.1, the keys
//! are made up, and all clips are STAND-IN fixtures.
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use rig::*;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::File,
    path::PathBuf,
    sync::{Arc, Barrier, Mutex},
};

const NEW: &str = "test-key-not-real+0002";
const PRICE: &str = "0.25";

type Table = Arc<Mutex<HashMap<String, Value>>>;
/// The jobs folder and the job whose record can no longer be saved from the next check on. Without a number it is the
/// job that is being sent, from the moment its request arrives.
type Trap = Arc<Mutex<Option<(PathBuf, String)>>>;

/// The made-up Lumen service. A shot's text is its name here, and its task number is `t-` and the name.
struct Service {
    stand: Stand,
    checks: Table,
    trap: Trap,
    block: Arc<Mutex<Option<Block>>>,
}

/// While this lives, the record of one job cannot be saved, as on a full disk. It can still be copied.
struct Block {
    _main: File,
    beside: PathBuf,
}

impl Block {
    fn new(jobs: &std::path::Path, id: &str) -> Block {
        use std::os::windows::fs::OpenOptionsExt;
        let main = std::fs::OpenOptions::new().read(true).share_mode(1).open(jobs.join(format!("{id}.json"))).unwrap();
        let beside = jobs.join(format!("{id}.later.json"));
        std::fs::create_dir(&beside).unwrap();
        Block { _main: main, beside }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.beside);
    }
}

fn service() -> Service {
    fixtures();
    let checks = Table::default();
    let trap = Trap::default();
    let block: Arc<Mutex<Option<Block>>> = Arc::default();
    let (c, t, b) = (checks.clone(), trap.clone(), block.clone());
    let stand = Stand::new(move |r| {
        let host = r.header("host").unwrap().to_owned();
        if r.method == "POST" {
            let name = r.json()["text"].as_str().unwrap_or("").to_owned();
            let now = t.lock().unwrap().take_if(|t| t.1.is_empty());
            if let Some((jobs, _)) = now {
                let sending = |p: &PathBuf| std::fs::read(p).is_ok_and(|b| serde_json::from_slice::<Value>(&b).is_ok_and(|r| r["job"]["state"] == "sending"));
                let file = std::fs::read_dir(&jobs).unwrap().flatten().map(|e| e.path()).find(sending).expect("saved before it was sent");
                *b.lock().unwrap() = Some(Block::new(&jobs, file.file_stem().unwrap().to_str().unwrap()));
            }
            if name.starts_with("lost") {
                return Resp::Hang;
            }
            return ok(json!({"id": format!("t-{name}")}));
        }
        if r.path.ends_with(".mp4") {
            return Resp::Raw(200, "Content-Type: video/mp4\r\n".into(), clip());
        }
        if r.path == "/v1/find" {
            // The clip with the number that Studio gave it, or an empty list.
            let found: Vec<Value> = c.lock().unwrap().get("find").filter(|t| !t.is_null()).map(|t| json!({"id": t, "own": r.query.trim_start_matches("own=")})).into_iter().collect();
            return ok(json!({"found": found}));
        }
        let now = t.lock().unwrap().take_if(|t| !t.1.is_empty());
        if let Some((jobs, id)) = now {
            *b.lock().unwrap() = Some(Block::new(&jobs, &id));
        }
        let mut done = json!({"status": "done", "video": {"url": format!("http://{host}/clip.mp4")}});
        if let Some(v) = c.lock().unwrap().get(r.path.rsplit('/').next().unwrap()) {
            if let Some(status) = v["http"].as_u64() {
                return Resp::Json(status as u16, json!({}));
            }
            v.as_object().unwrap().iter().for_each(|(k, v)| done[k] = v.clone());
        }
        ok(done)
    });
    Service { stand, checks, trap, block }
}

impl Service {
    fn checks(&self, name: &str, v: Value) {
        self.checks.lock().unwrap().insert(format!("t-{name}"), v);
    }
    fn plugin(&self) -> Value {
        let mut p: Value = serde_json::from_slice(&std::fs::read(crate_dir().join("examples/lumen/plugin.json")).unwrap()).unwrap();
        p["api_hosts"] = json!([self.stand.host]);
        p["file_hosts"] = json!([self.stand.host]);
        p["stand_in"] = json!(true);
        p["calls"]["check"]["charged"] = json!({"at": "/bill", "amount": "/amount", "currency": "/currency"});
        p
    }
    /// As `plugin`, for a service that can also be asked for a clip by Studio's own number.
    fn finder(&self) -> Value {
        let mut p = self.plugin();
        p["calls"]["find"] = json!({"method": "GET", "path": "/v1/find", "query": {"own": {"$": "client_id"}}, "task_id": "/found/0/id"});
        p
    }
    fn finds(&self, task: Value) {
        self.checks.lock().unwrap().insert("find".into(), task);
    }
    /// From the next request for a clip on, that job cannot be saved.
    fn arm_send(&self, rig: &Rig) {
        self.arm(rig, "");
    }
    /// From the next check on, this job cannot be saved.
    fn arm(&self, rig: &Rig, id: &str) {
        *self.trap.lock().unwrap() = Some((rig.data().join("jobs"), id.to_owned()));
    }
    /// Studio is closed while saving still fails. After that saving works again.
    fn quit(&self, rig: &mut Rig) {
        rig.close();
        self.block.lock().unwrap().take().expect("saving was never blocked");
        rig.open();
    }
    /// Studio is killed now: the disk stays as it is, and saving works again.
    fn crash(&self, rig: &mut Rig) {
        let jobs = rig.data().join("jobs");
        let files = |only: &str| -> Vec<PathBuf> { std::fs::read_dir(&jobs).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file() && p.to_string_lossy().ends_with(only)).collect() };
        let kept: Vec<(PathBuf, Vec<u8>)> = files(".json").into_iter().map(|p| (p.clone(), std::fs::read(p).unwrap())).collect();
        rig.close();
        self.block.lock().unwrap().take().expect("saving was never blocked");
        files(".json").iter().for_each(|p| std::fs::remove_file(p).unwrap());
        kept.iter().for_each(|(p, b)| std::fs::write(p, b).unwrap());
        rig.open();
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

fn refused(rig: &Rig, name: &str) -> Value {
    rig.quote(&shot(name))["refused"]["code"].clone()
}

fn rows(amount: &str, currency: &str) -> Value {
    json!([{"amount": amount, "currency": currency}])
}

fn check(rig: &Rig, id: &str) -> Value {
    rig.yes("job-check", json!({"job": id}))
}

fn saved_job(rig: &Rig, id: &str) -> Value {
    serde_json::from_slice(&std::fs::read(rig.data().join("jobs").join(format!("{id}.json"))).unwrap()).unwrap()
}

fn starts(rig: &Rig) -> Result<(), String> {
    let settings = media_models::Settings { data_dir: rig.data(), permission_record: rig.dir.path().join("record"), tools_dir: rig.tools.clone() };
    media_models::Models::new(settings, drop).map(drop).map_err(|e| e.code.to_owned())
}

fn held(path: &std::path::Path, share: u32) -> File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(share).open(path).unwrap()
}

// ------------------------------------------------------------------ Money

/// An older record is not used while the newer one of the same clip cannot be read.
#[test]
fn an_older_record_never_stands_in_for_an_unread_newer_one() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    s.checks("a", json!({"status": "working"}));
    let id = rig.go(&shot("a"));
    rig.state(&id, "running");
    rig.close();
    let main = rig.data().join("jobs").join(format!("{id}.json"));
    let later = main.with_extension("later.json");
    let new = saved_job(&rig, &id);
    let mut old = new.clone();
    old["rev"] = json!(0);
    old["job"]["sends"] = json!(0);
    old["job"]["state"] = json!("queued");
    old["job"]["task_id"] = Value::Null;
    std::fs::write(&main, old.to_string()).unwrap();
    std::fs::write(&later, new.to_string()).unwrap();
    let lock = held(&later, 0);
    assert_eq!(starts(&rig), Err("disk".into()), "the newer one is held by another program");
    drop(lock);
    std::fs::write(&later, "{").unwrap();
    assert_eq!(starts(&rig), Err("disk".into()), "the newer one is damaged");
    std::fs::write(&later, new.to_string()).unwrap();
    let lock = held(&main, 0);
    assert_eq!(starts(&rig), Err("disk".into()), "the first one is held, and may be the newer one");
    drop(lock);
    // The first file is written over only after the whole record is beside it.
    std::fs::write(&main, "{").unwrap();
    rig.open();
    assert_eq!((rig.counted(), rig.job(&id)["sends"].as_u64()), (0.25, Some(1)));
}

/// The person has said what a clip cost. A bill or a clip that comes after that still counts when it cannot be saved and Studio is
/// killed.
#[test]
fn an_answer_after_the_amount_counts_until_it_is_saved() {
    for (name, after) in [("bill", json!({"status": "failed", "bill": rows("0.90", "USD")})), ("clip", json!({"status": "done", "video": {"url": "none"}}))] {
        let s = service();
        let mut rig = Rig::new();
        rig.ready(&s.plugin());
        s.checks(name, json!({"status": "failed"}));
        let id = rig.go(&shot(name));
        rig.state(&id, "failed");
        rig.enter(&json!(id), "0");
        assert_eq!((refused(&rig, "next"), rig.counted()), (Value::Null, 0.25));
        // Studio does not ask when it could not remember that it asked.
        let block = Block::new(&rig.data().join("jobs"), &id);
        s.checks(name, after.clone());
        let asked = s.stand.count("GET", "/v1/videos/");
        let said = check(&rig, &id);
        assert_eq!((said["message"].as_str().unwrap().contains("did not ask"), s.stand.count("GET", "/v1/videos/"), rig.counted()), (true, asked, 0.25), "{said}");
        drop(block);
        s.arm(&rig, &id);
        check(&rig, &id);
        // The service is silent when Studio is back, so nobody says how the clip ended.
        s.checks(name, json!({"http": 500}));
        s.crash(&mut rig);
        check(&rig, &id);
        assert_eq!((refused(&rig, "next"), rig.counted(), &rig.job(&id)["unchecked"]), (json!("unchecked"), 0.25, &json!(true)), "{name}, after a crash");
        if name == "bill" {
            s.checks(name, after);
            check(&rig, &id);
            // Studio cannot know that this is the bill it lost.
            assert_eq!((refused(&rig, "next"), rig.counted(), &rig.job(&id)["unchecked"]), (json!("unchecked"), 0.9, &json!(true)));
        }
        rig.enter(&json!(id), "0");
        assert_eq!((refused(&rig, "next"), rig.counted()), (Value::Null, if name == "bill" { 0.9 } else { 0.25 }));
    }
}

/// A cost that is not money stops new clips also when it could not be saved before a crash.
#[test]
fn an_unread_cost_that_was_not_saved_still_stops_new_clips() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    let ended = rig.go(&shot("ended"));
    rig.state(&ended, "finished");
    s.checks("ended", json!({"bill": rows("900", "unit")}));
    s.arm(&rig, &ended);
    assert_eq!(check(&rig, &ended)["job"]["cost"]["unread"][0]["amount"], "900");
    s.crash(&mut rig);
    assert_eq!(refused(&rig, "next"), "unchecked");
    assert_eq!(check(&rig, &ended)["job"]["cost"]["unread"][0]["amount"], "900");
    assert_eq!(refused(&rig, "next"), "unchecked", "only the person ends that");
    rig.enter(&json!(ended), "0.30");
    assert_eq!(refused(&rig, "next"), Value::Null);

    // The same for a clip that is still being made.
    s.checks("busy", json!({"status": "working"}));
    let busy = rig.go(&shot("busy"));
    rig.state(&busy, "running");
    s.checks("busy", json!({"status": "working", "bill": rows("900", "unit")}));
    s.arm(&rig, &busy);
    rig.until(&busy, "the cost", |j| j["cost"]["unread"].is_array());
    s.checks("busy", json!({"http": 500}));
    s.crash(&mut rig);
    assert_eq!(refused(&rig, "next"), "unchecked");
    s.checks("busy", json!({"status": "working", "bill": rows("900", "unit")}));
    rig.until(&busy, "the cost again", |j| j["cost"]["unread"].is_array());
    assert_eq!(refused(&rig, "next"), "unchecked", "only the person ends that");
    // They can at any time, and the clip goes on.
    rig.enter(&json!(busy), "0.30");
    assert_eq!((refused(&rig, "next"), &rig.job(&busy)["state"]), (Value::Null, &json!("running")));
    assert_eq!(rig.no("job-bill", json!({"job": busy, "amount": "0.30"})).0, "not_ended", "what a clip costs is known at its end");
    s.checks("busy", json!({"bill": rows("900", "unit")}));
    rig.state(&busy, "finished");
    assert_eq!(refused(&rig, "next"), Value::Null, "the same cost is not asked about twice");
}

/// Only the person answers a cost that is not money. A later zero is not an answer.
#[test]
fn a_later_answer_does_not_clear_an_unread_cost() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    s.checks("a", json!({"bill": rows("60", "unit")}));
    let id = rig.go(&shot("a"));
    rig.state(&id, "finished");
    for bill in [rows("0", "unit"), rows("0.10", "USD"), json!([])] {
        s.checks("a", json!({"bill": bill}));
        let j = check(&rig, &id)["job"].clone();
        assert_eq!((&j["cost"]["unread"][0]["amount"], &j["cost"]["held"]), (&json!("60"), &json!(true)), "{bill}");
        assert_eq!(refused(&rig, "next"), "unread_bill", "{bill}");
    }
}

/// Another odd cost than the one that was answered is asked about again, and the person sees what the service wrote.
#[test]
fn another_odd_cost_is_asked_about_again() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    for (n, (first, second)) in [("60 credits", "9500 credits"), ("$0.60", "$95.00")].into_iter().enumerate() {
        let name = format!("a{n}");
        s.checks(&name, json!({"bill": rows(first, "USD")}));
        let id = rig.go(&shot(&name));
        rig.state(&id, "finished");
        rig.enter(&json!(id), "0.60");
        check(&rig, &id);
        assert_eq!(refused(&rig, "next"), Value::Null, "the same cost is not asked about twice");
        s.checks(&name, json!({"bill": rows(second, "USD")}));
        check(&rig, &id);
        assert_eq!(refused(&rig, "next"), "unread_bill", "{second}");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rig.said(&json!(id)).len() < 2 && std::time::Instant::now() < end {}
        assert_eq!(rig.said(&json!(id)), [format!("{first} USD"), format!("{second} USD")]);
        let disk: String = rig.files().iter().filter(|f| f.extension().is_some_and(|e| e == "json")).map(|f| std::fs::read_to_string(f).unwrap()).collect();
        assert!(!disk.contains(second), "odd text is not saved");
        rig.enter(&json!(id), "0.60");
    }
}

/// Filing a clip writes only its version.
#[test]
fn filing_a_clip_keeps_an_amount_that_comes_at_the_same_moment() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    let id = rig.go(&shot("a"));
    rig.state(&id, "finished");
    for n in 1..=150 {
        let gate = Barrier::new(3);
        std::thread::scope(|t| {
            for v in ["v1", "v2"] {
                let (gate, rig, id) = (&gate, &rig, &id);
                t.spawn(move || {
                    gate.wait();
                    rig.yes("job-filed", json!({"job": id, "version": v}));
                });
            }
            gate.wait();
            rig.yes("job-bill", json!({"job": id, "amount": format!("{n}.00")}));
        });
        assert_eq!(rig.job(&id)["cost"]["entered"], format!("{n}.00"));
    }
    let end = rig.events.lock().unwrap().iter().filter(|e| e["change"] == "filed").count();
    assert!(end >= 290, "filing is still told: {end}");
}

/// A clip that Studio can no longer follow waits for the plugin or the key. The person can say what it cost, and it goes on by itself.
#[test]
fn a_clip_without_its_plugin_or_key_waits_and_goes_on() {
    for how in ["removed", "refused"] {
        let s = service();
        let mut rig = Rig::new();
        rig.ready(&s.plugin());
        s.checks("a", json!({"status": "working"}));
        let id = rig.go(&shot("a"));
        assert_eq!(rig.state(&id, "running")["offers"], json!([]), "a clip that is being made asks for nothing");
        let code = if how == "removed" {
            rig.yes("plugin-remove", json!({"plugin": "lumen"}));
            rig.reopen();
            "plugin"
        } else {
            s.checks("a", json!({"http": 401}));
            "key_refused"
        };
        let j = rig.state(&id, "unknown");
        assert_eq!((&j["error"]["code"], j["error"]["message"].as_str().unwrap().contains("again in Models"), rig.counted()), (&json!(code), true, 0.25), "{how}");
        rig.enter(&json!(id), "0");
        assert_eq!((rig.counted(), &rig.job(&id)["state"]), (0.25, &json!("unknown")), "{how}");
        s.checks("a", json!({"status": "working"}));
        if how == "removed" {
            rig.install(&s.plugin());
        }
        rig.yes("key-save", json!({"plugin": "lumen", "key": NEW}));
        let j = rig.state(&id, "running");
        assert_eq!((&j["error"], &j["offers"], &j["new_key"]), (&Value::Null, &json!([]), &json!(true)), "{how}");
        s.checks("a", json!({"bill": rows("0.90", "USD")}));
        rig.state(&id, "finished");
        assert_eq!(rig.counted(), 0.9);
    }
}

/// A connection that was never made is written down in one step. A record that was cut off between two waits for the person.
#[test]
fn a_crash_after_a_failed_connection_leaves_nothing_stuck() {
    let s = service();
    let mut p = s.plugin();
    p["api_hosts"] = json!([std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string()]);
    let mut rig = Rig::new();
    rig.ready(&p);
    let id = rig.go(&shot("a"));
    rig.state(&id, "failed");
    assert_eq!(saved_job(&rig, &id)["rev"], 2, "queued, sending, failed");
    rig.close();
    let mut cut = saved_job(&rig, &id);
    cut["job"]["state"] = json!("sending");
    std::fs::write(rig.data().join("jobs").join(format!("{id}.json")), cut.to_string()).unwrap();
    rig.open();
    assert_eq!((rig.counted(), refused(&rig, "next"), &rig.job(&id)["offers"]), (0.25, json!("unchecked"), &json!(["cost"])));
    rig.enter(&json!(id), "0");
    assert_eq!((rig.counted(), refused(&rig, "next")), (0.25, Value::Null));
}

/// What could not be saved is not used.
#[test]
fn a_change_that_could_not_be_saved_is_not_used() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.plugin());
    let one = json!({"limits": {"USD": {"request": "0.10", "day": "1.00", "month": "1.00"}}});
    rig.yes("limits-set", one.clone());
    let lock = held(&rig.data().join("settings.json"), 1);
    assert_eq!(rig.no("limits-set", json!({"limits": {"USD": {"request": "9.00", "day": "9.00", "month": "9.00"}}})).0, "disk");
    assert_eq!(rig.no("comfy-port", json!({"port": 9})).0, "disk");
    drop(lock);
    assert_eq!((&rig.yes("limits", json!({}))["limits"], refused(&rig, "a")), (&one["limits"], json!("over_limit")));
    let lock = held(&rig.data().join("installed.json"), 1);
    let cheap = json!({"plugin": "lumen", "model": "lumen-1", "currency": "USD", "prices": [{"when": {}, "charges": [{"per": "request", "amount": "0.01"}]}]});
    assert_eq!(rig.no("price-set", cheap).0, "disk");
    drop(lock);
    assert_eq!(rig.quote(&shot("a"))["cost"]["amount"], PRICE);
}

/// The higher of the service's own bill and what the person typed is compared with Studio's figure.
#[test]
fn a_low_entry_does_not_confirm_a_key_whose_bill_is_higher() {
    let s = service();
    let rig = Rig::new();
    rig.fresh(&s.plugin());
    s.checks("a", json!({"bill": rows("5.00", "USD")}));
    let id = rig.go(&shot("a"));
    rig.state(&id, "finished");
    let said = rig.yes("job-bill", json!({"job": id, "amount": PRICE}));
    assert!(said["message"].as_str().unwrap().contains("more than Studio's figure"), "{said}");
    let both = rig.yes("request-prepare", json!({"story_folder": "C:/Films/lantern", "requests": [shot("x"), shot("y")]}));
    assert_eq!(both["quotes"][1]["refused"]["code"], "first_clip");
}

/// A code that the plugin lists as busy is told as busy with any status. The estimate stays.
#[test]
fn a_busy_code_is_told_as_busy_with_any_status() {
    let s = service();
    let mut p = pointed("kling", &s.stand.host);
    p["calls"]["find"] = Value::Null;
    let stand = Stand::new(|_| Resp::Json(200, json!({"code": 1302, "message": "Busy"})));
    p["api_hosts"] = json!([stand.host]);
    let mut rig = Rig::new();
    let id = rig.ready(&p);
    let job = rig.go(&request(&id, "kling-4-0"));
    let j = rig.ended(&job);
    assert_eq!((&j["state"], &j["error"]["code"], &j["offers"]), (&json!("failed"), &json!("busy"), &json!(["cost"])), "{j}");
    assert!(j["error"]["message"].as_str().unwrap().contains("approve it again"));
    assert_eq!((stand.count("POST", "/"), rig.counted()), (1, 1.175));
}

/// The disk is full from the moment a paid request has left. What the service says after that is lost when Studio ends.
#[test]
fn a_clip_that_was_being_sent_stops_new_ones_until_the_person_says_its_cost() {
    for (bill, amount) in [(rows("900", "unit"), "0.60"), (rows("9.50", "USD"), "9.50")] {
        for kill in [true, false] {
            let s = service();
            let mut rig = Rig::new();
            rig.ready(&s.plugin());
            s.checks("a", json!({"status": "working", "bill": bill}));
            s.arm_send(&rig);
            let id = rig.go(&shot("a"));
            rig.until(&id, "the bill", |j| !j["cost"]["unread"].is_null() || !j["cost"]["charged"].is_null());
            assert_eq!(refused(&rig, "next"), "disk");
            if kill { s.crash(&mut rig) } else { s.quit(&mut rig) }
            let j = rig.job(&id);
            assert_eq!((&j["state"], &j["unchecked"], &j["task_id"], rig.counted()), (&json!("unknown"), &json!(true), &Value::Null, 0.25), "{j}");
            let no = rig.quote(&shot("next"))["refused"].clone();
            assert_eq!(no["code"], "unchecked", "{bill}, killed: {kill}");
            assert!(no["message"].as_str().unwrap().contains("usage page"), "it can be followed without a task number: {no}");
            // Asking for the clip is no way around it, and neither is another start.
            check(&rig, &id);
            assert_eq!(refused(&rig, "next"), "unchecked");
            rig.reopen();
            assert_eq!((refused(&rig, "next"), rig.job(&id)["offers"].clone()), (json!("unchecked"), json!(["cost"])));
            rig.enter(&json!(id), amount);
            assert_eq!((refused(&rig, "next"), rig.counted().to_string()), (Value::Null, amount.parse::<f64>().unwrap().to_string()));
            assert_eq!(s.stand.count("POST", "/v1/videos"), 1);
        }
    }
}

/// The same at a service that can find the clip: its bill comes back, and nothing starts before that.
#[test]
fn a_clip_that_was_being_sent_is_found_with_its_bill() {
    let s = service();
    let mut rig = Rig::new();
    rig.ready(&s.finder());
    s.checks("a", json!({"status": "working", "bill": rows("9.50", "USD")}));
    s.arm_send(&rig);
    let id = rig.go(&shot("a"));
    rig.until(&id, "the bill", |j| j["cost"]["charged"] == "9.50");
    s.crash(&mut rig);
    rig.until(&id, "a search", |_| s.stand.count("GET", "/v1/find") > 0);
    assert_eq!((refused(&rig, "next"), rig.counted()), (json!("unchecked"), 0.25), "an empty search settles nothing");
    s.finds(json!("t-a"));
    check(&rig, &id);
    rig.until(&id, "the bill again", |j| j["cost"]["charged"] == "9.50");
    s.checks("a", json!({"bill": rows("9.50", "USD")}));
    rig.state(&id, "finished");
    assert_eq!((refused(&rig, "next"), rig.counted()), (json!("unchecked"), 9.5), "Studio cannot know that this is the bill it lost");
    rig.enter(&json!(id), "9.50");
    assert_eq!((refused(&rig, "next"), rig.counted()), (Value::Null, 9.5));

    // The number was found only after the reply was lost, and that could not be saved.
    rig.close();
    let mut cut = saved_job(&rig, &id);
    cut["job"]["state"] = json!("unknown");
    cut["job"]["task_id"] = Value::Null;
    cut["asking"] = json!(true);
    cut["ready"] = json!(false);
    cut["job"]["cost"]["charged"] = Value::Null;
    cut["job"]["cost"]["entered"] = Value::Null;
    std::fs::write(rig.data().join("jobs").join(format!("{id}.json")), cut.to_string()).unwrap();
    s.finds(Value::Null);
    rig.open();
    assert_eq!(refused(&rig, "next"), "unchecked");
}

/// Asking about a clip that Studio already has starts nothing, whatever word the service uses for it.
#[test]
fn a_finished_clip_is_not_said_to_be_made_again() {
    let s = service();
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    let job = rig.go(&shot("a"));
    rig.state(&job, "finished");
    s.checks("a", json!({"status": "archived", "bill": rows("0.90", "USD")}));
    let got = check(&rig, &job);
    assert_eq!((&got["job"]["state"], rig.counted()), (&json!("finished"), 0.9));
    assert!(got["message"].as_str().unwrap().contains("something new about the cost"), "{got}");
    // Without its plugin nobody can be asked, and Studio does not say that it asks.
    rig.yes("plugin-remove", json!({"plugin": id}));
    assert!(check(&rig, &job)["message"].as_str().unwrap().contains("Look at this connection in Models"));
}

/// Two questions about one clip at the same time: the second does not end the stop while the first is still open.
#[test]
fn a_second_question_waits_for_the_first() {
    let mut p = service().plugin();
    let slow = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let w = slow.clone();
    let stand = Stand::new(move |r| {
        if r.method == "POST" {
            return ok(json!({"id": "t-1"}));
        }
        if w.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
        ok(json!({"status": "failed"}))
    });
    p["api_hosts"] = json!([stand.host]);
    let mut rig = Rig::new();
    rig.ready(&p);
    let id = rig.go(&shot("a"));
    rig.state(&id, "failed");
    slow.store(true, std::sync::atomic::Ordering::SeqCst);
    let before = stand.count("GET", "/v1/videos");
    std::thread::scope(|s| {
        let first = s.spawn(|| check(&rig, &id));
        while stand.count("GET", "/v1/videos") == before {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let second = check(&rig, &id);
        assert_eq!((second["message"].as_str().unwrap().contains("already asking"), saved_job(&rig, &id)["asking"].clone()), (true, json!(true)), "{second}");
        assert!(first.join().unwrap()["message"].as_str().unwrap().contains("nothing new about the cost"));
    });
    assert_eq!(saved_job(&rig, &id)["asking"], false);
}

/// An amount for a lost clip does not lock a new key, and it ends nothing else: the clip can still come, on every later day.
#[test]
fn an_amount_for_a_lost_clip_ends_only_the_stop() {
    for find in [false, true] {
        let s = service();
        let rig = Rig::new();
        rig.fresh(&if find { s.finder() } else { s.plugin() });
        let id = rig.go(&shot("lost"));
        rig.state(&id, "unknown");
        assert_eq!(refused(&rig, "next"), "first_clip");
        rig.enter(&json!(id), PRICE);
        let j = rig.job(&id);
        assert_eq!((&j["state"], &j["cost"]["held"], rig.counted(), refused(&rig, "next")), (&json!("unknown"), &json!(false), 0.25, Value::Null), "{j}");
        assert_eq!(rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == "lumen").unwrap()["key_checked"], false, "no clip was compared");
        // It counts on its own day, and not on every later one.
        rig.clock.store(40 * 86400, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(rig.counted(), 0.);
        if find {
            // The service has it after all, and then says nothing useful. That is no dead end either.
            s.finds(json!("t-lost"));
            s.checks("lost", json!({"status": "working"}));
            check(&rig, &id);
            rig.state(&id, "running");
            s.checks("lost", json!({"status": null}));
            assert_eq!(rig.state(&id, "unknown")["error"]["code"], "changed_answer");
            assert_eq!((refused(&rig, "next"), rig.counted()), (Value::Null, 0.));
            s.checks("lost", json!({"status": "done", "bill": rows("0.90", "USD")}));
            check(&rig, &id);
            assert_eq!(rig.state(&id, "finished")["cost"]["entered"], PRICE);
        }
        rig.clock.store(0, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(rig.counted(), if find { 0.9 } else { 0.25 }, "the day on which it was sent");
    }
}

/// The page is told whether Studio can ask about a clip that has no number.
#[test]
fn the_page_knows_which_service_can_find_a_clip() {
    let s = service();
    let rig = Rig::new();
    for (p, finds) in [(s.plugin(), false), (s.finder(), true)] {
        rig.install(&p);
        let all = rig.yes("connections", json!({}));
        assert_eq!(all["connections"].as_array().unwrap().iter().find(|c| c["id"] == "lumen").unwrap()["finds"], json!(finds));
    }
}

// ------------------------------------------------------------------ Keys

/// While another program holds a file with keys, Studio does not start as if there were none. A short hold only delays it.
#[test]
fn a_held_key_file_is_not_an_empty_one() {
    for name in ["keys.json", "old-keys.json"] {
        let s = service();
        let mut rig = Rig::new();
        rig.ready(&s.plugin());
        let mut other = s.plugin();
        other["id"] = json!("nimbus");
        other["name"] = json!("Nimbus");
        rig.install(&other);
        rig.yes("key-save", json!({"plugin": "nimbus", "key": "other-plugin-key-0003"}));
        rig.new_key("lumen", NEW);
        rig.close();
        let file = rig.data().join(name);
        let before = std::fs::read(&file).unwrap();
        let lock = held(&file, 0);
        assert_eq!(starts(&rig), Err("disk".into()), "{name}");
        let short = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(lock);
        });
        rig.open();
        short.join().unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), before);
        for key in [KEY, NEW, "other-plugin-key-0003"] {
            assert_eq!(refused(&rig, key), "key_in_text", "{name}: {key}");
        }
        rig.yes("key-save", json!({"plugin": "lumen", "key": NEW}));
        rig.reopen();
        assert_eq!((refused(&rig, KEY), rig.yes("connections", json!({}))["old_keys"].as_array().unwrap().len()), (json!("key_in_text"), 1));
        // A link with the replaced key stays closed, and one without is opened.
        s.checks("bad", json!({"video": {"url": format!("http://{}/clip.mp4?k={KEY}", s.stand.host)}}));
        assert_eq!(rig.ended(&rig.go(&shot("bad")))["error"]["code"], "host");
        assert_eq!(rig.ended(&rig.go(&shot("good")))["state"], "finished");
    }
}

/// A damaged file does not stop Studio for good. It says why a clip is not opened, and saving the key again ends that.
#[test]
fn a_damaged_key_file_is_named_and_can_be_mended() {
    for name in ["keys.json", "old-keys.json"] {
        let s = service();
        let mut rig = Rig::new();
        rig.ready(&s.plugin());
        rig.new_key("lumen", NEW);
        let id = rig.go(&shot("a"));
        rig.state(&id, "finished");
        s.checks("b", json!({"status": "working"}));
        let b = rig.go(&shot("b"));
        rig.state(&b, "running");
        rig.close();
        std::fs::write(rig.data().join(name), "{").unwrap();
        s.checks("b", json!({"status": "done"}));
        rig.open();
        if name == "old-keys.json" {
            let j = rig.ended(&b);
            assert!(j["error"]["message"].as_str().unwrap().contains("damaged") && !j["error"]["message"].as_str().unwrap().contains("put a key"), "{j}");
        }
        rig.yes("key-save", json!({"plugin": "lumen", "key": NEW}));
        check(&rig, &b);
        rig.state(&b, "finished");
    }
}

/// A key goes to the hosts of the calls, and the page is told which they are. Every other host that is named can get a download.
#[test]
fn the_page_knows_which_hosts_get_the_key() {
    let s = service();
    let rig = Rig::new();
    let mut p = s.plugin();
    p["api_hosts"] = json!([s.stand.host, "127.0.0.1:9"]);
    let seen = rig.yes("plugin-inspect", json!({"folder": rig.write_plugin("two", &p)}))["plugin"].clone();
    assert_eq!(seen["key_hosts"], json!([s.stand.host]));
    let gets = |host: &str| seen["receives"].as_array().unwrap().iter().find(|r| r["host"] == host).unwrap()["gets"].as_str().unwrap().to_owned();
    assert!(gets("127.0.0.1:9").contains("without your key") && !gets("127.0.0.1:9").contains("never uses"), "{}", gets("127.0.0.1:9"));
    let all = rig.yes("connections", json!({}));
    let of = |id: &str| all["connections"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    let r = of("replicate");
    assert_eq!((&r["key_hosts"], &r["api_hosts"]), (&json!(["api.replicate.com"]), &json!(["api.replicate.com"])), "no key goes to a download host");
    assert!(r["file_hosts"].as_array().unwrap().contains(&json!("replicate.delivery")));
    for c in all["connections"].as_array().unwrap().iter().filter(|c| c["type"] == "online") {
        assert_eq!(c["key_hosts"], c["api_hosts"], "{}", c["id"]);
    }
}

/// The service's words are searched before they are cut, so no part of a key is left at the end.
#[test]
fn a_key_at_the_cut_of_a_long_answer_is_not_shown() {
    let (now, old) = ("made/up/key/not/real+0001/abcdefgh", "older/key/not/real+0002/ijklmnop");
    let words: Arc<Mutex<String>> = Arc::default();
    let w = words.clone();
    let stand = Stand::new(move |_| Resp::Json(400, json!({"error": {"code": "x", "message": *w.lock().unwrap()}})));
    let mut p = service().plugin();
    p["api_hosts"] = json!([stand.host]);
    let rig = Rig::new();
    let id = rig.fresh(&p);
    rig.yes("key-save", json!({"plugin": id, "key": old}));
    rig.yes("key-save", json!({"plugin": id, "key": now}));
    for key in [now, old] {
        let coded = key.replace('/', "%2F").replace('+', "%2B");
        for before in [0, 200, 255, 256, 260, 290, 299, 300, 3950, 3999] {
            *words.lock().unwrap() = format!("{}{coded} is wrong", "a".repeat(before));
            let got = rig.yes("key-test", json!({"plugin": id}));
            assert!(!got.to_string().contains(&coded[..6]), "{before}: {got}");
        }
    }
    *words.lock().unwrap() = "a ".repeat(400);
    assert_eq!(rig.yes("key-test", json!({"plugin": id}))["said"].as_str().map(str::len), Some(300), "other words are still shown");
}

/// Text that was saved as a key by mistake can be forgotten by the person. A key in use cannot.
#[test]
fn a_word_saved_as_a_key_by_mistake_can_be_forgotten() {
    let s = service();
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    rig.yes("key-save", json!({"plugin": id, "key": "lighthouse"}));
    rig.yes("key-save", json!({"plugin": id, "key": KEY}));
    for again in [false, true] {
        if again {
            rig.reopen();
        }
        let no = rig.quote(&shot("The lighthouse turns on."))["refused"].clone();
        assert_eq!(no["code"], "key_in_text");
        assert!(no["message"].as_str().unwrap().contains("once saved as"), "{no}");
        assert_eq!((&no["old_key"]["name"], no.to_string().contains("lighthouse")), (&json!("Lumen"), false), "{no}");
    }
    let old = rig.quote(&shot("The lighthouse turns on."))["refused"]["old_key"]["id"].clone();
    let now = rig.quote(&shot(&format!("The lighthouse {KEY}")))["refused"].clone();
    assert_eq!((&now["code"], &now["old_key"]), (&json!("key_in_text"), &Value::Null), "a key in use: {now}");
    let e = rig.models.as_ref().unwrap().call(media_models::Caller::Assistant, "key-forget", &json!({"old_key": old})).map(drop).unwrap_err();
    assert_eq!(e.code, "person_only");
    rig.yes("key-forget", json!({"old_key": old}));
    assert_eq!(rig.no("key-forget", json!({"old_key": old})).0, "not_found");
    for again in [false, true] {
        if again {
            rig.reopen();
        }
        assert_eq!(refused(&rig, "The lighthouse turns on."), Value::Null, "after a restart: {again}");
        assert_eq!(refused(&rig, KEY), "key_in_text", "the key in use is still found");
    }
}

/// The key is looked for in the link as the service gave it, before anything is cut off or changed.
#[test]
fn a_link_is_searched_for_a_key_as_it_was_given() {
    const HASH: &str = "made-up-Secret-0001#tail";
    let s = service();
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    rig.new_key(&id, HASH);
    s.checks("a", json!({"video": {"url": format!("http://{}/clip.mp4?k={HASH}", s.stand.host)}}));
    s.checks("b", json!({"video": {"url": format!("http://{}/clip.mp4#{HASH}", s.stand.host)}}));
    for name in ["a", "b"] {
        let j = rig.ended(&rig.go(&shot(name)));
        assert_eq!((&j["state"], &j["error"]["code"]), (&json!("failed"), &json!("host")), "{j}");
    }
    assert_eq!(s.stand.count("GET", "/clip.mp4"), 0);
}

/// The host of a link is the service's own text. Only the plain name of a host that the person can allow is kept. No path, no words
/// and no key.
#[test]
fn only_a_plain_host_name_from_a_link_is_saved() {
    let s = service();
    let mut rig = Rig::new();
    let id = rig.ready(&s.plugin());
    let mixed = "Sk-MixedCaseKey-Not-Real-0007";
    rig.new_key(&id, mixed);
    s.checks("a", json!({"video": {"url": format!("https://Zebra says pay 5 dollars {}/x", "word ".repeat(400))}}));
    s.checks("b", json!({"video": {"url": format!("https://{mixed}.example.com/clip.mp4")}}));
    s.checks("c", json!({"video": {"url": "http://127.0.0.1:9/pay/now.mp4?for=words"}}));
    for name in ["a", "b", "c"] {
        let job = rig.go(&shot(name));
        let state = if name == "c" { "needs_host" } else { "failed" };
        let j = rig.state(&job, state);
        let text = saved_job(&rig, &job).to_string().to_lowercase();
        assert!(!text.contains("pay") && !text.contains(&mixed.to_lowercase()), "{name}: {}", j["error"]);
        assert_eq!(j["host"], if name == "c" { json!("127.0.0.1:9") } else { Value::Null });
    }
}

// ------------------------------------------------------------------ Plugins

/// Each header leaves once, and the approval shows the one that leaves.
#[test]
fn a_header_that_a_plugin_sets_is_sent_once() {
    let s = service();
    let mut p = s.plugin();
    p["calls"]["headers"] = json!({"user-agent": "Mozilla", "Accept": "text/plain"});
    let mut rig = Rig::new();
    rig.ready(&p);
    let q = rig.quote(&shot("a"));
    let shown = q["leaves"]["request"]["headers"].as_object().unwrap().clone();
    rig.start(&q).unwrap();
    rig.until(q["id"].as_str().map_or("", |_| rig.yes("jobs", json!({}))["jobs"][0]["id"].as_str().unwrap().to_owned().leak()), "the clip", |j| j["state"] == "finished");
    let sent = s.stand.seen().into_iter().find(|r| r.method == "POST").unwrap();
    let mut left: Vec<(String, String)> = sent.head.lines().skip(1).filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_owned(), v.replace(KEY, "(your key)"))).collect();
    let mut seen: Vec<(String, String)> = shown.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned())).collect();
    left.sort();
    seen.sort();
    assert_eq!(left, seen);
    // The same name in two spellings would be two headers.
    p["calls"]["headers"] = json!({"X-Mode": "a", "x-mode": "b"});
    let folder = rig.write_plugin("two", &p);
    assert_eq!(rig.no("plugin-inspect", json!({"folder": folder})).0, "bad_plugin");
}

/// The sign-in header may be one that Studio also sends by itself. It leaves once, with the key.
#[test]
fn a_sign_in_header_replaces_the_one_of_studio() {
    let s = service();
    let mut p = s.plugin();
    p["sign_in"]["name"] = json!("Accept");
    let mut rig = Rig::new();
    rig.ready(&p);
    let q = rig.quote(&shot("a"));
    assert_eq!(q["leaves"]["request"]["headers"]["Accept"], "(your key)");
    rig.state(&rig.go(&shot("a")), "finished");
    let sent = s.stand.seen().into_iter().find(|r| r.method == "POST").unwrap();
    assert_eq!(sent.head.lines().filter(|l| l.to_lowercase().starts_with("accept:")).collect::<Vec<_>>(), [format!("Accept: {KEY}")]);
}

/// The rows for the page hold each value exactly as it is written in the request.
#[test]
fn the_rows_of_a_request_are_exact() {
    let s = service();
    let mut p = s.plugin();
    p["models"][0]["modes"][0]["submit"]["body"]["odd"] = json!({"big": 9007199254740993u64, "f": 1.0, "nothing": [null, "", "nothing", [], {}, "2", 2], "yes": "yes", "on": true});
    let mut rig = Rig::new();
    rig.ready(&p);
    let q = rig.quote(&shot("(prompt)"));
    let rows = q["leaves"]["request"]["rows"]["body"].as_array().expect("rows").clone();
    let of = |path: Value| rows.iter().find(|r| r[0] == path).unwrap_or_else(|| panic!("{path} in {rows:?}"))[1].clone();
    assert_eq!(of(json!(["odd", "big"])), "9007199254740993");
    assert_eq!(of(json!(["odd", "f"])), "1.0");
    assert_eq!((0..7).map(|n| of(json!(["odd", "nothing", n]))).collect::<Vec<_>>(), ["null", "\"\"", "\"nothing\"", "[]", "{}", "\"2\"", "2"]);
    assert_eq!((of(json!(["odd", "yes"])), of(json!(["odd", "on"])), of(json!(["text"]))), (json!("\"yes\""), json!("true"), json!("\"(prompt)\"")));
    // A place that Studio fills in is not text.
    let calls = rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == "lumen").unwrap()["calls"].clone();
    assert!(calls[0]["rows"]["body"].as_array().unwrap().contains(&json!([["text"], {"blank": "prompt"}])), "{}", calls[0]["rows"]);
    // A picture is named, and that name is not text either.
    let mut r = shot("a");
    r["first_frame"] = frame("p01.png");
    let q = rig.quote(&r);
    let start = q["leaves"]["request"]["rows"]["body"].as_array().unwrap().iter().find(|r| r[0] == json!(["start"])).unwrap()[1].clone();
    assert!(start["blank"].as_str().unwrap().starts_with("First frame, "), "{start}");
}

/// Whatever a plugin's body looks like after it was filled in, the approval shows each value that leaves.
#[test]
fn a_value_that_looks_like_a_placeholder_is_shown_as_it_is_sent() {
    let odd = [json!({"$shown": "5 seconds", "num_videos": 4}), json!({"$if": "last_frame", "then": 5, "num_videos": 4}), json!({"$": "seconds", "num_videos": 4}), json!([{"$each": "x", "item": 1, "num_videos": 4}]), json!({"$picture": "first_frame", "num_videos": 4})];
    for value in odd {
        let s = service();
        let mut p = s.plugin();
        for m in p["models"][0]["modes"].as_array_mut().unwrap() {
            m["submit"]["body"]["length"] = json!({"$": "seconds", "map": {"5": value, "10": 10}});
        }
        let mut rig = Rig::new();
        rig.ready(&p);
        for picture in [false, true] {
            let mut r = shot("a");
            if picture {
                r["first_frame"] = frame("p01.png");
            }
            let q = rig.quote(&r);
            let id = rig.start(&q).unwrap_or_else(|e| panic!("{}", e.message))["jobs"][0]["id"].as_str().unwrap().to_owned();
            rig.state(&id, "finished");
            let sent = s.stand.seen().iter().rfind(|r| r.method == "POST").unwrap().json();
            assert_eq!(sent["length"], value, "it leaves as the plugin wrote it");
            // Put the rows together again: that is the request, with a note for the picture.
            let mut shown = json!({});
            for row in q["leaves"]["request"]["rows"]["body"].as_array().unwrap() {
                let place: String = row[0].as_array().unwrap().iter().map(|k| format!("/{}", k.as_str().map_or_else(|| k.to_string(), str::to_owned))).collect();
                shown[place] = row[1].clone();
            }
            let mut want = json!({});
            fn flat(v: &Value, at: String, out: &mut Value) {
                match v {
                    Value::Object(o) if !o.is_empty() => o.iter().for_each(|(k, v)| flat(v, format!("{at}/{k}"), out)),
                    Value::Array(a) if !a.is_empty() => a.iter().enumerate().for_each(|(n, v)| flat(v, format!("{at}/{n}"), out)),
                    _ => out[at] = json!(v.to_string()),
                }
            }
            flat(&sent, String::new(), &mut want);
            if picture {
                assert!(shown["/start"]["blank"].as_str().unwrap().starts_with("First frame, "), "{shown}");
                want["/start"] = shown["/start"].clone();
            }
            assert_eq!(shown, want);
        }
    }
}

/// A ComfyUI plugin is shown like any other: every call at installing, and what is sent before each approval.
#[test]
fn a_comfyui_request_is_shown_as_it_is_sent() {
    fixtures();
    let stand = Stand::new(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/system_stats") => ok(json!({"system": {"comfyui_version": "0.0-stand-in"}})),
        ("GET", "/object_info") => ok(json!({"Load": {}, "Text": {}, "Save": {}})),
        ("POST", "/upload/image") => {
            let text = String::from_utf8_lossy(&r.body);
            ok(json!({"name": text.split("filename=\"").nth(1).unwrap().split('"').next().unwrap(), "subfolder": "", "type": "input"}))
        }
        ("POST", "/prompt") => ok(json!({"prompt_id": r.json()["prompt_id"], "node_errors": {}})),
        _ => ok(json!({})),
    });
    let mut plugin = json!({
        "format": "producer.plugin/1", "id": "my-comfy", "version": "1.0.0", "type": "comfyui", "name": "My ComfyUI", "maker": "Test", "about": "A workflow for tests.",
        "links": {"docs": null, "get_key": null, "terms": null, "privacy": null}, "unconfirmed": [],
        "models": [{"id": "example", "name": "Example model", "license": {"name": "Example", "url": "", "commercial": "check"}, "prices": [], "modes": []}]
    });
    plugin["models"][0]["modes"] = json!([{
        "id": "video", "name": "Picture to video", "makes": "video", "accepts": {"first_frame": "required", "last_frame": "optional", "references": 0},
        "prompt_max": 4000, "seconds": {"min": 1, "max": 5, "step": 1}, "sizes": ["480p"], "aspects": ["16:9"], "sound": "never", "seed": true, "options": [],
        "pictures": {"send_as": "upload", "types": ["png"], "max_mb": 50, "min_side": 64, "aspect_min": 0.25, "aspect_max": 4, "max_total": 2},
        "workflow": {"file": "video.json", "output": "9", "set": [{"node": "6", "input": "text", "value": "prompt"}, {"node": "1", "input": "image", "value": "first_frame"}, {"node": "2", "input": "image", "value": "last_frame"}, {"node": "6", "input": "not", "value": "avoid"}]}
    }]);
    let flow = json!({"1": {"class_type": "Load", "inputs": {"image": ""}}, "2": {"class_type": "Load", "inputs": {"image": "own.png"}}, "6": {"class_type": "Text", "inputs": {"text": "", "not": "own words", "steps": 41}}, "9": {"class_type": "Save", "inputs": {"video": ["1", 0]}}});
    let rig = Rig::new();
    let folder = rig.write_plugin("my-comfy", &plugin);
    std::fs::write(folder.join("video.json"), flow.to_string()).unwrap();
    let port: u16 = stand.host.rsplit(':').next().unwrap().parse().unwrap();
    rig.yes("comfy-port", json!({"port": port}));

    let seen = rig.yes("plugin-inspect", json!({"folder": folder}));
    let p = &seen["plugin"];
    let calls = p["calls"].as_array().unwrap();
    let make = calls.iter().find(|c| c["address"] == format!("http://{}/prompt", stand.host)).unwrap_or_else(|| panic!("{calls:?}"));
    assert_eq!(make["body"]["prompt"]["6"]["inputs"], json!({"text": {"$": "prompt"}, "not": {"$": "avoid"}, "steps": 41}), "the whole workflow, with the places that Studio fills in");
    // The page shows the rows.
    let has = |of: &Value, row: Value| assert!(of["rows"]["body"].as_array().unwrap().contains(&row), "{row} is not in {}", of["rows"]);
    has(make, json!([["prompt", "6", "inputs", "text"], {"blank": "prompt"}]));
    has(make, json!([["prompt", "6", "inputs", "steps"], "41"]));
    has(make, json!([["prompt", "1", "inputs", "image"], {"blank": "first_frame"}]));
    has(make, json!([["prompt", "2", "inputs", "image"], {"blank": "last_frame", "else": "\"own.png\""}]));
    has(make, json!([["prompt", "6", "inputs", "not"], {"blank": "avoid", "else": "\"own words\""}]));
    let paths: Vec<&str> = calls.iter().map(|c| c["address"].as_str().unwrap().split(&stand.host).nth(1).unwrap()).collect();
    for path in ["/upload/image", "/prompt", "/system_stats", "/object_info", "/queue", "/interrupt"] {
        assert!(paths.contains(&path), "{path} is not in {paths:?}");
    }
    assert!(paths.iter().any(|p| p.starts_with("/history/")) && paths.iter().any(|p| p.starts_with("/view")));
    assert_eq!((&p["receives"][0]["host"], p["bills"].is_string()), (&json!(stand.host), true), "{} {}", p["receives"], p["bills"]);

    rig.yes("plugin-install", json!({"folder": folder, "digest": seen["digest"]}));
    let mut r = request("my-comfy", "example");
    r["first_frame"] = frame("p01.png");
    let early = rig.quote(&r);
    let q = rig.quote(&r);
    let l = &q["leaves"];
    let start = |q: &Value| rig.call("request-start", json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": null}));
    let id = start(&q).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    rig.until(&id, "its number", |j| !j["task_id"].is_null());
    let sent: Vec<Req> = stand.seen().into_iter().filter(|r| r.method == "POST").collect();
    let shown: Vec<&Value> = l["before"].as_array().unwrap().iter().chain([&l["request"]]).collect();
    assert_eq!((sent.len(), shown.len()), (2, 2));
    for (sent, shown) in sent.iter().zip(&shown) {
        assert_eq!((&shown["method"], &shown["address"]), (&json!("POST"), &json!(format!("http://{}{}", stand.host, sent.path))));
        let wire: serde_json::Map<String, Value> = sent.head.lines().skip(1).filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_owned(), json!(v))).collect();
        assert_eq!(json!(wire), shown["headers"], "{}", sent.path);
        assert_eq!(shown["rows"]["headers"].as_array().unwrap().len(), wire.len());
    }
    assert_eq!(shown[1]["body"], sent[1].json());
    // This shot has no last frame and nothing to avoid, so both stay as the workflow has them.
    assert_eq!((&sent[1].json()["prompt"]["2"]["inputs"]["image"], &sent[1].json()["prompt"]["6"]["inputs"]["not"]), (&json!("own.png"), &json!("own words")));
    let inputs = &sent[1].json()["prompt"]["6"]["inputs"];
    has(shown[1], json!([["prompt", "6", "inputs", "text"], inputs["text"].to_string()]));
    has(shown[1], json!([["prompt", "6", "inputs", "steps"], "41"]));
    has(shown[0], json!([["overwrite"], "\"true\""]));
    assert_eq!((&shown[0]["body"]["overwrite"], shown[0]["body"]["image"].as_str().unwrap().contains(sent[1].json()["prompt"]["1"]["inputs"]["image"].as_str().unwrap())), (&json!("true"), true), "{}", shown[0]["body"]);
    // Another ComfyUI is another address than the one that was approved.
    let other = Stand::new(|_| ok(json!({"system": {}})));
    rig.yes("comfy-port", json!({"port": other.host.rsplit(':').next().unwrap().parse::<u16>().unwrap()}));
    assert!(start(&early).is_err());
}

/// What the included plugins and the guides say about download hosts, keys and costs is what Studio does.
#[test]
fn no_shipped_text_promises_what_studio_does_not_do() {
    let mut files = vec![crate_dir().join("GUIDE.md"), crate_dir().join("../media-generate/CONTRACT.md")];
    for d in ["plugins", "examples"] {
        for e in std::fs::read_dir(crate_dir().join(d)).unwrap().flatten() {
            files.extend(std::fs::read_dir(e.path()).unwrap().flatten().map(|e| e.path()));
        }
    }
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        let no = ["receives it too", "and to `replicate.delivery`", "Studio shows that in dollars", "tries again up to 5 times", "price table", "cannot make clips", "job-release"];
        for no in no {
            assert!(!text.contains(no), "{}: {no}", f.display());
        }
        let p: Value = serde_json::from_str(&text).unwrap_or_default();
        if p["type"] == "online" && p["file_hosts"] == json!([]) {
            assert!(p["unconfirmed"].to_string().contains("Studio shows you its address"), "{}", f.display());
        }
    }
}

/// The example in the contract is a part of the plugin that comes with Studio.
#[test]
fn the_contract_shows_the_real_kling_plugin() {
    fn part_of(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => a.iter().all(|(k, v)| b.get(k).is_some_and(|w| part_of(v, w))),
            (Value::Array(a), Value::Array(b)) => a.iter().all(|v| b.iter().any(|w| part_of(v, w))),
            _ => a == b,
        }
    }
    let text = std::fs::read_to_string(crate_dir().join("../media-generate/CONTRACT.md")).unwrap();
    let shown = text.split("```json").find(|t| t.contains("producer.plugin/1")).unwrap().split("```").next().unwrap();
    assert!(part_of(&serde_json::from_str(shown).unwrap(), &manifest("kling")));
}

/// A host counts only when the service's own documents state it for finished clips. An example answer states nothing, so a host from one
/// is named in words and never opened.
#[test]
fn no_included_plugin_opens_a_host_from_an_example() {
    let rig = Rig::new();
    let all = rig.yes("connections", json!({}));
    let online: Vec<&Value> = all["connections"].as_array().unwrap().iter().filter(|c| c["type"] == "online").collect();
    assert_eq!(online.len(), 6);
    for c in online {
        let id = c["id"].as_str().unwrap();
        let readme = std::fs::read_to_string(crate_dir().join("plugins").join(id).join("README.md")).unwrap();
        if id == "replicate" {
            assert_eq!(c["file_hosts"], json!(["replicate.delivery", "*.replicate.delivery"]));
            continue;
        }
        assert_eq!(c["file_hosts"], json!([]), "{id}");
        assert!(readme.contains("Studio shows you its address"), "{id}");
        let examples: &[&str] = match id {
            "runway" => &["dnznrvs05pmza.cloudfront.net"],
            "minimax" => &["cdn.hailuoai.com", "video-product.cdn.minimax.io"],
            "seedance" => &["ark-content-generation-ap-southeast-1.tos-ap-southeast-1.volces.com"],
            _ => &[],
        };
        for host in examples {
            assert!(readme.contains(host) && c["unconfirmed"].to_string().contains(host), "{id} names {host} in words");
        }
    }
}
