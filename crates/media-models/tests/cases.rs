//! ../media-generate/cases.json, played against the engine. The sample engine of the page plays the same file, so that the two
//! cannot differ in silence. The shipped Kling and Replicate plugins talk to a stand-in on 127.0.0.1, the keys are made up, and all
//! clips are STAND-IN fixtures.
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use rig::*;
use serde_json::{json, Value};
use std::{
    sync::{atomic::Ordering, Arc, Mutex},
    time::{Duration, Instant},
};

/// What the service has: its own number, Studio's number, and the step that says what it answers.
struct Clip {
    task: String,
    own: String,
    shot: String,
    says: Value,
}

struct Shop {
    api: Stand,
    elsewhere: Stand,
    /// The step of the order that comes next.
    order: Arc<Mutex<Value>>,
    clips: Arc<Mutex<Vec<Clip>>>,
}

impl Shop {
    fn new() -> Shop {
        fixtures();
        let elsewhere = Stand::new(|_| Resp::Raw(200, String::new(), clip()));
        let (order, clips): (Arc<Mutex<Value>>, Arc<Mutex<Vec<Clip>>>) = Default::default();
        let (host, next, all) = (elsewhere.host.clone(), order.clone(), clips.clone());
        let api = Stand::new(move |r| {
            if r.path.ends_with(".mp4") {
                return Resp::Raw(200, String::new(), clip());
            }
            if r.method == "POST" {
                let (step, body) = (next.lock().unwrap().clone(), r.json());
                let mut all = all.lock().unwrap();
                let task = format!("t{}", all.len());
                all.push(Clip { task: task.clone(), own: body["options"]["external_task_id"].as_str().unwrap_or("").into(), shot: shot_of(&step).into(), says: step.clone() });
                return match step["answer"].as_str() {
                    Some("lost") => Resp::Hang,
                    Some("busy") => Resp::Json(429, json!({"code": 1303, "message": "stand-in"})),
                    // Kling's answer, and Replicate's.
                    _ => ok(json!({"code": 0, "data": {"id": task, "status": "submitted"}, "id": task, "status": "starting"})),
                };
            }
            let about = |c: &&Clip| r.query.ends_with(&format!("={}", c.own)) || r.query.ends_with(&format!("={}", c.task)) || r.path.ends_with(&format!("/{}", c.task));
            let says = loop {
                let says = all.lock().unwrap().iter().find(about).map(|c| (c.task.clone(), c.says.clone()));
                if says.as_ref().is_none_or(|s| s.1["says"] != "wait") {
                    break says;
                }
                nap(2);
            };
            let Some((task, says)) = says else { return ok(json!({"code": 0, "data": []})) };
            let (state, word) = match says["says"].as_str() {
                Some("making") => ("processing", "processing"),
                Some("finished") => ("succeeded", "succeeded"),
                Some("failed") => ("failed", "failed"),
                Some("not there") => return ok(json!({"code": 0, "data": []})),
                Some("silence") => return Resp::Hang,
                _ => return Resp::Json(503, json!({"code": 5000, "message": "stand-in"})),
            };
            let host = if says["elsewhere"] == true { host.as_str() } else { r.header("host").unwrap() };
            let link = (state == "succeeded").then(|| format!("http://{host}/{task}.mp4"));
            if r.query.is_empty() {
                return ok(json!({"id": task, "status": word, "output": link}));
            }
            let bill = says["bill"].as_str().map(|b| b.split_once(' ').unwrap_or((b, "USD"))).map(|(amount, currency)| json!({"charge_type": "cash", "amount": amount, "currency": currency}));
            rig::about(r, json!({"id": task, "status": state, "billing": bill.into_iter().collect::<Vec<_>>(), "outputs": link.map(|url| json!({"type": "video", "url": url})).into_iter().collect::<Vec<_>>()}))
        });
        Shop { api, elsewhere, order, clips }
    }
}

fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn shot_of(step: &Value) -> &str {
    step["clip"].as_str().unwrap_or("one")
}

fn number(v: &Value) -> f64 {
    v.as_str().map_or(0., |t| (t.parse::<f64>().unwrap() * 1e6).round() / 1e6)
}

/// One case: Studio, the stand-in, and the person at the controls.
struct Play {
    rig: Rig,
    shop: Shop,
    plugin: Value,
}

impl Play {
    fn request(&self, shot: &str) -> Value {
        let blind = self.plugin["id"] == "replicate-stand-in";
        let mut r = request(self.plugin["id"].as_str().unwrap(), if blind { "veo-3-1-fast" } else { "kling-4-0" });
        (r["shot"], r["parts"]) = (json!(shot), json!([part("action", shot)]));
        if blind {
            (r["seconds"], r["target"]["sound"]) = (json!(8), json!(true));
        }
        r
    }

    fn limit(&self, day: &Value) {
        self.rig.yes("limits-set", json!({"limits": {"USD": {"request": "5.00", "day": day, "month": "1000.00"}}}));
    }

    fn step(&self, step: &Value, price: &Value) {
        let (rig, id, shot) = (&self.rig, &self.plugin["id"], shot_of(step));
        let job = || self.newest(shot)["id"].clone();
        match step["do"].as_str().unwrap() {
            "order" => {
                *self.shop.order.lock().unwrap() = step.clone();
                let q = rig.quote(&self.request(shot));
                assert_eq!(number(&q["cost"]["amount"]), number(price));
                rig.start(&q).unwrap_or_else(|e| panic!("{} {}", e.code, e.message));
            }
            "service" => self.shop.clips.lock().unwrap().iter_mut().rfind(|c| c.shot == shot).unwrap().says = step.clone(),
            "look" => {
                let (was, n) = (self.newest(shot)["looking"] == true, rig.events.lock().unwrap().len());
                let j = rig.yes("job-check", json!({"job": job()}))["job"].clone();
                // For a clip that is still lost, Studio begins to look again on a thread of its own, a moment after the answer.
                let begun = || rig.events.lock().unwrap()[n..].iter().any(|e| e["job"]["looking"] == true);
                while !was && j["state"] == "unknown" && j["task_id"].is_null() && !begun() {
                    nap(2);
                }
            }
            "cost" => drop(rig.yes("job-bill", json!({"job": job(), "amount": step["amount"]}))),
            "limit" => self.limit(&step["amount"]),
            "key" if step["there"] == true => drop(rig.yes("key-save", json!({"plugin": id, "key": KEY}))),
            "key" => drop(rig.yes("key-remove", json!({"plugin": id}))),
            "plugin" if step["there"] == true => {
                rig.install(&self.plugin);
                rig.yes("key-save", json!({"plugin": id, "key": KEY}));
            }
            "plugin" => drop(rig.yes("plugin-remove", json!({"plugin": id}))),
            "allow" => drop(rig.yes("host-allow", json!({"plugin": id, "host": self.shop.elsewhere.host, "allow": step["yes"]}))),
            "day" => drop(rig.clock.fetch_add(86_400, Ordering::Relaxed)),
            "month" => drop(rig.clock.fetch_add(31 * 86_400, Ordering::Relaxed)),
            other => panic!("nobody knows the step {other}"),
        }
    }

    fn newest(&self, shot: &str) -> Value {
        self.rig.yes("jobs", json!({}))["jobs"].as_array().unwrap().iter().rfind(|j| j["shot"] == shot).cloned().unwrap_or_default()
    }

    fn facts(&self, shot: &str) -> Value {
        let (l, sheet, job) = (self.rig.yes("limits", json!({})), self.rig.quote(&self.request(shot)), self.newest(shot));
        let counts = |k: &str| ((number(&l["spent"]["USD"][k]) + number(&l["reserved"]["USD"]) + number(&l["unsettled"]["USD"][k])) * 1e6).round() / 1e6;
        let list = |v: &Value, f: &dyn Fn(&Value) -> Value| v.as_array().into_iter().flatten().map(f).collect::<Vec<_>>();
        json!({
            "sent": self.shop.clips.lock().unwrap().len(), "day": counts("day"), "month": counts("month"), "next": self.rig.quote(&self.request("next"))["refused"]["code"], "elsewhere": self.shop.elsewhere.seen().len(),
            "state": job["state"], "code": job["error"]["code"], "offers": list(&job["offers"], &Value::clone), "looking": job["looking"] == true, "searches": list(&job["searches"], &|s| s["said"].clone()),
            "new_key": job["new_key"] == true, "earlier": list(&sheet["earlier"], &|e| json!([number(&e["amount"]), e["why"], e["today"]])),
        })
    }
}

fn play(case: &Value, table: &Value) {
    let shop = Shop::new();
    let blind = case["service"] == "blind";
    let mut plugin = pointed(if blind { "replicate" } else { "kling" }, &shop.api.host);
    // At the speed of these tests an hour lasts 14 seconds, and on a busy computer a step can take longer.
    plugin["calls"]["check"]["give_up_minutes"] = json!(2880);
    let mut rig = Rig::new();
    // The tenth of a month at noon, so that a day later is never another month.
    let tenth = chrono::NaiveDate::from_ymd_opt(2027, 1, 10).unwrap().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap();
    rig.clock.store((tenth - chrono::Local::now()).num_seconds(), Ordering::Relaxed);
    if case["key"] == "new" { rig.fresh(&plugin) } else { rig.ready(&plugin) };
    let me = Play { rig, shop, plugin };
    me.limit(&case["limit"]);
    let mut all = std::collections::BTreeMap::<String, Value>::new();
    let mut money = table["first"].clone();
    for (n, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let shot = shot_of(step);
        // What a step does not name is as it was: the money for all clips, and the rest for this clip.
        let mut want = all.get(shot).cloned().unwrap_or_else(|| table["first"].clone());
        for k in ["sent", "day", "month", "next", "elsewhere"] {
            want[k] = money[k].clone();
        }
        let before = number(&want["day"]);
        for (k, v) in step["then"].as_object().unwrap() {
            assert!(!want.get(k).unwrap_or_else(|| panic!("nobody knows the fact {k}")).is_null() || ["next", "state", "code"].contains(&k.as_str()));
            want[k] = v.clone();
        }
        let mut shown = want.clone();
        (shown["day"], shown["month"]) = (json!(number(&want["day"])), json!(number(&want["month"])));
        shown["earlier"].as_array_mut().unwrap().iter_mut().for_each(|e| e[0] = json!(number(&e[0])));
        let floor = before.min(number(&want["day"]));
        me.step(step, &table["price"][case["service"].as_str().unwrap()]);
        let end = Instant::now() + Duration::from_secs(300);
        loop {
            let is = me.facts(shot);
            assert!(is["day"].as_f64().unwrap() >= floor, "{} step {n}: the day fell to {}", case["name"], is["day"]);
            if is == shown {
                // And it stays so.
                nap(50);
                assert_eq!(me.facts(shot), shown, "{} step {n}: a moment later", case["name"]);
                break;
            }
            assert!(Instant::now() < end, "{}, step {n} {step}\n  is     {is}\n  should {shown}", case["name"]);
            nap(5);
        }
        money = want.clone();
        all.insert(shot.into(), want);
    }
    assert!(me.shop.elsewhere.seen().iter().all(|r| !r.holds_key()), "the key went to another host");
    assert!(me.rig.events.lock().unwrap().iter().all(|e| e["job"]["state"] != "needs_host" || e["job"]["host"] == me.shop.elsewhere.host.as_str()), "an event without its host");
}

#[test]
fn every_case_counts_as_the_table_says() {
    let table: Value = serde_json::from_slice(&std::fs::read(crate_dir().join("../media-generate/cases.json")).unwrap()).unwrap();
    let cases = table["cases"].as_array().unwrap();
    assert!(cases.len() > 10);
    let good = |case: &Value| {
        println!("{}", case["name"]);
        std::panic::catch_unwind(|| play(case, &table)).is_ok()
    };
    assert!(cases.iter().filter(|c| !good(c)).count() == 0, "see above");
}
