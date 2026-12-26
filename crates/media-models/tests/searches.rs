//! What Studio does about a paid clip whose answer was lost, and what the next clip costs. The shipped Kling plugin talks to a
//! stand-in on 127.0.0.1, the keys are made up, and all clips are STAND-IN fixtures. What such a clip counts is in cases.json.
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use rig::*;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{atomic::Ordering, Arc, Mutex},
    time::{Duration, Instant},
};

const PRICE: &str = "1.175";

/// What the service says about the clip.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Say {
    /// A good answer with an empty list. Only this says that there is no such clip.
    Nothing,
    Clip(&'static str, Option<&'static str>),
    Error(u16),
    /// A good status with an error code inside.
    Code,
    Silent,
    /// The clip of somebody else, with a bill.
    Another,
    NoList,
}

struct Shop {
    stand: Stand,
    say: Arc<Mutex<Say>>,
}

impl Shop {
    /// `answers` says whether a paid request gets its number.
    fn new(answers: bool, say: Say) -> Shop {
        fixtures();
        let say = Arc::new(Mutex::new(say));
        let now = say.clone();
        let stand = Stand::new(move |r| {
            if r.path.ends_with(".mp4") {
                return Resp::Raw(200, String::new(), clip());
            }
            if r.method == "POST" {
                return if answers { ok(json!({"code": 0, "data": {"id": r.json()["options"]["external_task_id"], "status": "submitted"}})) } else { Resp::Hang };
            }
            let rows = |sum: Option<&str>| sum.map_or(json!([]), |a| json!([{"charge_type": "cash", "amount": a, "currency": "USD"}]));
            let task = r.query.strip_prefix("task_ids=").unwrap_or("t1");
            let say = *now.lock().unwrap();
            match say {
                Say::Nothing => ok(json!({"code": 0, "data": []})),
                Say::Clip(word, bill) => about(r, json!({"id": task, "status": word, "billing": rows(bill), "outputs": [{"type": "video", "url": format!("http://{}/a.mp4", r.header("host").unwrap())}]})),
                Say::Error(status) => Resp::Json(status, json!({"code": if status == 401 { 1000 } else { 5000 }, "message": "stand-in"})),
                Say::Code => ok(json!({"code": 1203, "message": "stand-in"})),
                Say::Silent => Resp::Hang,
                Say::Another => ok(json!({"code": 0, "data": [{"id": "t9", "external_id": "someone-else", "status": "succeeded", "billing": rows(Some("9.00"))}]})),
                Say::NoList => ok(json!({"code": 0, "data": null})),
            }
        });
        Shop { stand, say }
    }

    fn say(&self, say: Say) {
        *self.say.lock().unwrap() = say;
    }

    fn asked(&self) -> usize {
        self.stand.seen().iter().filter(|r| r.method == "GET" && !r.path.ends_with(".mp4")).count()
    }

    fn studio(&self) -> (Rig, String) {
        let mut rig = Rig::new();
        let id = rig.ready(&pointed("kling", &self.stand.host));
        (rig, id)
    }

    /// Every planned search is over, and no other one follows.
    fn quiet(&self, rig: &Rig, job: &str) -> Value {
        let j = rig.until(job, "the end of the searches", |j| j["looking"] == false);
        let asked = self.asked();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(self.asked(), asked, "{j}");
        j
    }
}

fn shot(id: &str) -> Value {
    request(id, "kling-4-0")
}

/// No answer, an error, a list that is not there, a refused key and the clip of somebody else never say that there is no such clip.
/// Only an empty list does, and only then does Studio say so.
#[test]
fn only_an_empty_list_is_called_not_there() {
    for say in [Say::Nothing, Say::Error(503), Say::Error(404), Say::Error(401), Say::Silent, Say::Code, Say::NoList, Say::Another] {
        let shop = Shop::new(false, say);
        let (rig, id) = shop.studio();
        let job = rig.go(&shot(&id));
        let refused = say == Say::Error(401);
        let j = rig.until(&job, "the searches", |j| j["looking"] == false && !j["searches"].as_array().unwrap().is_empty());
        let said: Vec<&Value> = j["searches"].as_array().unwrap().iter().map(|s| &s["said"]).collect();
        assert_eq!(said, [if say == Say::Nothing { "not_there" } else { "no_answer" }], "{say:?}: {j}");
        assert_eq!(j["searches"][0]["times"], if refused { 1 } else { 5 }, "{say:?}: {j}");
        assert_eq!((&j["state"], &j["error"]["code"], &j["task_id"], rig.counted()), (&json!("unknown"), &json!(if refused { "key_refused" } else { "unknown" }), &Value::Null, 1.175), "{say:?}: {j}");
        let words = rig.yes("job-check", json!({"job": job}))["message"].as_str().unwrap().to_owned();
        let want = match say {
            Say::Nothing => "does not have this clip now",
            Say::Error(401) => "did not accept your key",
            _ => "gave no clear answer about this clip",
        };
        assert!(words.contains(want), "{say:?}: {words}");
    }
}

/// Studio looks again at each start, when a refused key is saved again, and when somebody clicks. After its time is over and a clear
/// answer that it is not there, only a click does.
#[test]
fn a_lost_clip_is_looked_for_again() {
    let shop = Shop::new(false, Say::Nothing);
    let (mut rig, id) = shop.studio();
    let job = rig.go(&shot(&id));
    rig.until(&job, "a search", |j| j["searches"][0]["times"] == 5);
    shop.quiet(&rig, &job);
    rig.enter(&json!(job), "0");
    let again = |rig: &Rig, what: &str, before: usize, times: usize| {
        let end = Instant::now() + Duration::from_secs(300);
        while shop.asked() < before + times {
            assert!(Instant::now() < end, "{what}: only {} of {times} searches", shop.asked() - before);
            std::thread::sleep(Duration::from_millis(5));
        }
        shop.quiet(rig, &job)
    };
    let before = shop.asked();
    rig.reopen();
    again(&rig, "a start", before, 5);
    // The files of the plugin can go and come back without Studio, for example through a virus scanner.
    let (here, away) = (rig.data().join("plugins").join(&id), rig.data().join("away"));
    let carry = |from: &Path, to: &Path| std::fs::rename(from, to).unwrap();
    rig.close();
    carry(&here, &away);
    let before = shop.asked();
    rig.open();
    let j = rig.until(&job, "the plugin to be missed", |j| j["error"]["code"] == "plugin");
    assert_eq!((&j["offers"], shop.asked()), (&json!(["cost"]), before));
    carry(&away, &here);
    rig.yes("job-check", json!({"job": job}));
    assert_eq!(again(&rig, "the plugin is back", before, 5)["error"]["code"], "unknown");
    shop.say(Say::Error(401));
    rig.yes("job-check", json!({"job": job}));
    rig.until(&job, "a refused key", |j| j["error"]["code"] == "key_refused");
    shop.say(Say::Nothing);
    let before = shop.asked();
    rig.yes("key-save", json!({"plugin": id, "key": KEY}));
    again(&rig, "the key is saved again", before, 5);
    // Its time is over since the last look, so the next start looks once more, and the one after that does not.
    rig.clock.store(3 * 86_400, Ordering::SeqCst);
    let before = shop.asked();
    rig.reopen();
    again(&rig, "the first start after its time", before, 5);
    let before = shop.asked();
    rig.reopen();
    shop.quiet(&rig, &job);
    assert_eq!(shop.asked(), before, "it is over");
    shop.say(Say::Clip("succeeded", Some("3.00")));
    rig.yes("job-check", json!({"job": job}));
    let j = rig.state(&job, "finished");
    assert_eq!((&j["cost"]["entered"], &j["cost"]["counted"], rig.counted(), shop.stand.count("POST", "/")), (&json!("0.00"), &json!("3.00"), 0., 1));
    rig.clock.store(0, Ordering::SeqCst);
    assert_eq!(rig.counted(), 3., "the day on which it was sent");
}

/// A shot is made again only by a sheet that names every earlier clip of it as it is now. One sheet may make a shot twice, for two
/// models, because it shows both. Two sheets at once may not.
#[test]
fn a_shot_is_made_again_only_by_a_sheet_that_names_its_earlier_clips() {
    let shop = Shop::new(false, Say::Nothing);
    let (rig, id) = shop.studio();
    let sent = || shop.stand.count("POST", "/");
    let old = rig.quote(&shot(&id));
    assert_eq!(old["earlier"], json!([]));
    let job = rig.go(&shot(&id));
    let j = rig.state(&job, "unknown");
    assert_eq!(rig.start(&old).unwrap_err().code, "changed", "it does not name the clip that was sent since");
    let named = rig.quote(&shot(&id));
    assert_eq!(named["earlier"], json!([{"job": job, "service": "Kling stand-in", "sent": j["sent"], "currency": "USD", "amount": PRICE, "why": "lost", "today": true}]));
    rig.enter(&json!(job), "2");
    assert_eq!(rig.start(&named).unwrap_err().code, "changed", "the earlier clip counts more now");
    let now = rig.quote(&shot(&id));
    assert_eq!((&now["earlier"][0]["amount"], &now["earlier"][0]["why"], &now["earlier"][0]["sent"]), (&json!("2.00"), &json!("typed"), &j["sent"]));
    assert_eq!(sent(), 1);
    let second = rig.start(&now).unwrap()["jobs"][0]["id"].clone();
    rig.state(second.as_str().unwrap(), "unknown");
    assert_eq!((rig.quote(&shot(&id))["earlier"].as_array().unwrap().len(), sent()), (2, 2));

    let ask = |model: &str| {
        let mut r = request(&id, model);
        r["shot"] = json!("twice");
        r
    };
    let start = |quotes: &[Value]| {
        let total: f64 = quotes.iter().map(|q| q["cost"]["amount"].as_str().unwrap().parse::<f64>().unwrap()).sum();
        let quotes: Vec<Value> = quotes.iter().map(|q| json!({"id": q["id"], "digest": q["digest"]})).collect();
        rig.call("request-start", json!({"quotes": quotes, "approve": {"total": format!("{total:.3}"), "currency": "USD"}}))
    };
    let sheet = rig.yes("request-prepare", json!({"story_folder": "C:/Films/lantern", "requests": [ask("kling-4-0"), ask("kling-4-0-flash")]}));
    let both = sheet["quotes"].as_array().unwrap();
    assert!(both.iter().all(|q| q["refused"].is_null() && q["warnings"].to_string().contains("makes this shot more than once")), "{both:#?}");
    let before = sent();
    let apart = start(&[rig.quote(&ask("kling-4-0")), rig.quote(&ask("kling-4-0-flash"))]).unwrap_err();
    assert_eq!((apart.code, sent()), ("bad_request", before), "{}", apart.message);
    let made = start(both).unwrap()["jobs"].clone();
    assert_eq!(made.as_array().unwrap().len(), 2);
    made.as_array().unwrap().iter().for_each(|j| drop(rig.state(j["id"].as_str().unwrap(), "unknown")));
    // Half of a sheet is void once its other half was sent.
    let sheet = rig.yes("request-prepare", json!({"story_folder": "C:/Films/lantern", "requests": [ask("kling-4-0"), ask("kling-4-0-flash")]}));
    let half = sheet["quotes"].as_array().unwrap();
    assert_eq!(half[0]["earlier"].as_array().unwrap().len(), 2, "{half:#?}");
    start(&half[1..]).unwrap();
    assert_eq!(start(&half[..1]).unwrap_err().code, "changed");
}

/// The price of the next clip follows the highest real charge, also for another length. A corrected entry lowers it again.
#[test]
fn the_next_price_follows_the_highest_real_charge() {
    let shop = Shop::new(true, Say::Clip("succeeded", Some("3.00")));
    let (mut rig, id) = shop.studio();
    let price = |rig: &Rig| {
        [("kling-4-0", 5), ("kling-4-0", 10), ("kling-4-0-flash", 5)].map(|(model, seconds)| {
            let mut r = shot(&id);
            (r["target"]["model"], r["seconds"]) = (json!(model), json!(seconds));
            rig.quote(&r)["cost"].clone()
        })
    };
    let amounts = |rig: &Rig| price(rig).map(|c| c["amount"].as_str().unwrap().to_owned());
    let listed = amounts(&rig);
    assert_eq!(listed[..2], [PRICE, "2.35"]);
    rig.state(&rig.go(&shot(&id)), "finished");
    let raised = ["3.00".to_owned(), "6.00".into(), listed[2].clone()];
    assert_eq!(amounts(&rig), raised);
    assert!(price(&rig)[0]["how"].as_str().unwrap().contains("because an earlier clip cost more"));
    rig.reopen();
    assert_eq!(amounts(&rig), raised, "after a restart");
    shop.say(Say::Clip("succeeded", Some("1.00")));
    let b = json!(rig.go(&shot(&id)));
    rig.state(b.as_str().unwrap(), "finished");
    assert_eq!(amounts(&rig), raised, "a lower charge changes nothing");
    // What was approved at another price does not start.
    let q = rig.quote(&shot(&id));
    rig.enter(&b, "30.00");
    assert_eq!((rig.start(&q).unwrap_err().code, amounts(&rig)[0].as_str()), ("changed", "30.00"));
    rig.enter(&b, "1.00");
    assert_eq!(amounts(&rig), raised, "a mistyped charge can be corrected");
}
