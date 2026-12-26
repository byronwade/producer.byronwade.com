//! What the independent review found, tested from a second side. The service is a stand-in on 127.0.0.1, the key is
//! made up, and all pictures and clips are STAND-IN fixtures.
#![recursion_limit = "512"]
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use rig::*;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    },
    time::Duration,
};

const TASK: &str = "17f20503-6c24-4c16-946b-35dbbce2af2f";

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Everything that counts today.
fn counted(rig: &Rig) -> f64 {
    let l = rig.yes("limits", json!({}));
    [&l["spent"]["USD"]["day"], &l["reserved"]["USD"], &l["unsettled"]["USD"]["day"]].iter().map(|v| v.as_str().map_or(0., |t| t.parse::<f64>().unwrap())).sum()
}

fn first(answer: impl Fn() -> Resp + Send + Sync + 'static) -> Stand {
    let n = AtomicUsize::new(0);
    Stand::new(move |r| match r.method.as_str() {
        "POST" if n.fetch_add(1, SeqCst) == 0 => answer(),
        "POST" => ok(json!({"code": 0, "data": {"id": "t1", "status": "submitted"}})),
        // It has no request before it took one.
        _ if n.load(SeqCst) < 2 && r.query.contains("external_task_ids") => ok(json!({"code": 0, "data": []})),
        _ => about(r, json!({"id": "t1", "status": "processing"})),
    })
}

fn busy(extra: &str) -> Resp {
    Resp::Raw(429, extra.into(), br#"{"code":1303,"message":"too many tasks"}"#.to_vec())
}

#[test]
fn a_cancel_that_meets_a_busy_answer_ends_the_job_and_keeps_the_money_held() {
    let s = first(|| {
        pause(500);
        busy("")
    });
    let mut rig = Rig::new();
    let id = rig.ready(&pointed("kling", &s.host));
    let job = rig.go(&request(&id, "kling-4-0"));
    while s.count("POST", "/") == 0 {
        pause(5);
    }
    rig.yes("job-cancel", json!({"job": job}));
    assert_eq!(rig.ended(&job)["state"], "failed");
    assert_eq!((s.count("POST", "/"), counted(&rig)), (1, 1.175));
}

#[test]
fn an_accepted_request_is_counted_whatever_the_plugin_says_about_it() {
    // The plugin points at the wrong place for the task, or the service uses a name nobody knows. The plugin then calls
    // the accepted request busy, or an error.
    let answers = [(200, json!({"id": "t1", "status": "submitted"})), (200, json!({"ticket": "t1", "status": "submitted"})), (202, json!({"status": "submitted"})), (500, json!({"status": "submitted"})), (503, json!({"status": "submitted"}))];
    for (kind, (status, data)) in ["busy", "failed", "bad_request", "content", "no_credit", "key_refused", "service_down"].iter().flat_map(|k| answers.iter().map(move |a| (*k, a.clone()))) {
        let shown = format!("{kind} {status} {data}");
        let s = Stand::new(move |r| if r.method == "POST" { Resp::Json(status, json!({"code": 0, "data": data})) } else { ok(json!({"code": 0, "data": []})) });
        let mut rig = Rig::new();
        let mut p = pointed("kling", &s.host);
        p["calls"]["good"] = json!([{"at": "/never", "is": ["x"]}]);
        p["calls"]["submitted"]["task_id"] = json!("/nowhere");
        p["errors"] = json!({"code": "/data/status", "message": null, "list": [{"code": ["submitted"], "kind": kind, "say": "Try later."}]});
        let id = rig.ready(&p);
        let job = rig.go(&request(&id, "kling-4-0"));
        let j = rig.ended(&job);
        pause(60);
        assert_eq!((s.count("POST", "/"), &j["sends"], counted(&rig)), (1, &json!(1), 1.175), "{shown}: {j}");
        assert!(["unknown", "failed"].contains(&j["state"].as_str().unwrap()), "{shown}: {j}");
        assert!(j["state"] == "failed" || j["error"]["message"].as_str().unwrap().contains("Check your"), "{shown}: {j}");
        // No answer is good for this plugin, so none can say that the service has no such clip.
        assert!(rig.job(&job)["searches"].as_array().unwrap().iter().all(|s| s["said"] == "no_answer"), "{shown}");
        // The person's answer ends the hold, and the estimate still counts on this day.
        rig.enter(&json!(job), "0");
        assert_eq!((&rig.job(&job)["cost"]["held"], counted(&rig)), (&json!(false), 1.175), "{shown}");
        assert_eq!(s.count("POST", "/"), 1);
    }
}

#[test]
fn a_cancel_mark_survives_a_restart() {
    let up = Arc::new(AtomicUsize::new(0));
    let ready = up.clone();
    let s = Stand::new(move |r| match r.method.as_str() {
        "POST" => {
            pause(400);
            Resp::Hang
        }
        "DELETE" => ok(json!({"code": 0})),
        _ if ready.load(SeqCst) == 0 => ok(json!({"code": 0, "data": []})),
        _ => about(r, json!({"id": "t1", "status": "processing"})),
    });
    let mut rig = Rig::new();
    let mut p = pointed("kling", &s.host);
    p["calls"]["cancel"] = json!({"method": "DELETE", "path": "/tasks/{task_id}"});
    let id = rig.ready(&p);
    let job = rig.go(&request(&id, "kling-4-0"));
    while s.count("POST", "/") == 0 {
        pause(5);
    }
    rig.yes("job-cancel", json!({"job": job}));
    rig.state(&job, "unknown");
    rig.close();
    up.store(1, SeqCst);
    rig.open();
    assert_eq!(rig.state(&job, "cancelled")["task_id"], "t1");
    assert_eq!((s.count("DELETE", "/"), s.count("POST", "/")), (1, 1));
}

#[test]
fn a_cancel_mark_stays_until_the_service_was_asked() {
    // The reply is lost, the task is found, and then the first checks of it fail.
    let checks = AtomicUsize::new(0);
    let s = Stand::new(move |r| match r.method.as_str() {
        "POST" => {
            pause(400);
            Resp::Hang
        }
        "DELETE" => ok(json!({"code": 0})),
        _ if r.query.contains("external_task_ids") => about(r, json!({"id": "t1", "status": "processing"})),
        _ => match checks.fetch_add(1, SeqCst) {
            0 => Resp::Json(503, json!({"code": 5000, "message": "down"})),
            1 => Resp::Hang,
            _ => ok(json!({"code": 0, "data": [{"id": "t1", "status": "processing"}]})),
        },
    });
    let mut rig = Rig::new();
    let mut p = pointed("kling", &s.host);
    p["calls"]["cancel"] = json!({"method": "DELETE", "path": "/tasks/{task_id}"});
    let id = rig.ready(&p);
    let job = rig.go(&request(&id, "kling-4-0"));
    while s.count("POST", "/") == 0 {
        pause(5);
    }
    rig.yes("job-cancel", json!({"job": job}));
    rig.state(&job, "cancelled");
    assert_eq!((s.count("DELETE", "/"), s.count("POST", "/")), (1, 1));
}

#[test]
fn leftovers_of_a_cut_off_save_are_removed() {
    let mut rig = Rig::new();
    rig.close();
    let left = [rig.data().join("keys.7.tmp"), rig.data().join("jobs").join("x.3.tmp")];
    left.iter().for_each(|f| std::fs::write(f, "half").unwrap());
    rig.open();
    assert!(left.iter().all(|f| !f.exists()));
}

#[test]
fn an_update_lists_what_is_sent_and_how_answers_are_read() {
    let mut rig = Rig::new();
    let mut p = pointed("kling", "127.0.0.1:9");
    p["maker"] = json!("Someone");
    rig.ready(&p);
    let look = |p: &Value| rig.yes("plugin-inspect", json!({"folder": rig.write_plugin("update", p)}))["changes"].clone();
    assert_eq!(look(&p), json!([]), "the same plugin has no changes");
    let mut q = p.clone();
    q["models"][0]["modes"][0]["submit"]["body"]["settings"]["duration"] = json!(30);
    let rows = look(&q);
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert!(rows[0]["what"].as_str().unwrap().ends_with("submit, body, settings, duration") && rows[0]["new"] == "30", "{rows}");
    let mut q = p.clone();
    q["calls"]["good"] = json!([{"at": "/never", "is": ["x"]}]);
    q["errors"]["list"][0]["kind"] = json!("busy");
    let rows = look(&q).to_string();
    assert!(rows.contains("Answers and checks, good") && rows.contains("What errors mean, list, 1, kind"), "{rows}");
}

#[test]
fn a_copied_name_and_a_borrowed_maker_are_each_pointed_out() {
    let rig = Rig::new();
    let look = |name: &str, maker: &str| {
        let mut p = manifest("kling");
        p["id"] = json!("kling-two");
        p["name"] = json!(name);
        p["maker"] = json!(maker);
        p["api_hosts"] = json!(["api.example.com"]);
        rig.yes("plugin-inspect", json!({"folder": rig.write_plugin("two", &p)}))["warnings"].to_string()
    };
    for name in ["KLING", "\u{41a}ling", "K\u{131}ing", "KIing", "Kling AI"] {
        let w = look(name, "Someone");
        assert!(w.contains("Kling") && w.contains("different") && !w.contains("made by"), "{name}: {w}");
    }
    assert!(look("Clip Maker", "LogicCut Studio").contains("did not come with Studio"));
    assert!(look("Clip Maker", "L\u{43e}gicCut").contains("did not come with Studio"));
    assert_eq!(look("Clip Maker", "Someone"), "[]");
}

#[test]
fn network_paths_are_refused_in_every_spelling() {
    let mut rig = Rig::new();
    let id = rig.ready(&pointed("kling", "127.0.0.1:9"));
    let local = picture("p01.png")["path"].as_str().unwrap().to_owned();
    let share = format!("//localhost/{}", local.replacen(':', "$", 1));
    let began = std::time::Instant::now();
    for path in [share.clone(), share.replace('/', "\\"), share.replacen("//", "\\/", 1), format!("//?/{local}"), format!("//./{local}"), local.replacen("p01", "x/../p01", 1), "p01.png".into()] {
        let mut r = request(&id, "kling-4-0");
        r["first_frame"] = frame("p01.png");
        r["first_frame"]["path"] = json!(path);
        let q = rig.quote(&r);
        assert!(q["refused"]["message"].as_str().is_some_and(|m| m.contains("not on this computer")), "{path}: {}", q["refused"]);
        assert_eq!(rig.no("plugin-inspect", json!({"folder": path})).1, "Choose a plugin folder on this computer");
    }
    // Asking about a share that is not there takes Windows many seconds, so a quick answer shows that nobody asked.
    let mut r = request(&id, "kling-4-0");
    r["first_frame"] = frame("p01.png");
    r["first_frame"]["path"] = json!("//192.0.2.1/share/x.png");
    assert_eq!(refused(&rig.quote(&r)), "unsupported");
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

fn refused(quote: &Value) -> &str {
    quote["refused"]["code"].as_str().unwrap_or("")
}

#[test]
fn runway_credits_are_shown_and_the_person_says_what_they_cost() {
    for (status, credits, enters, counts) in [("FAILED", 7, "0.07", 0.07), ("CANCELLED", 72, "0.72", 0.72)] {
        let s = Stand::new(move |r| if r.method == "POST" { ok(json!({"id": TASK})) } else {
            ok(json!({"id": TASK, "status": status, "createdAt": "2026-12-22T00:00:00Z", "failure": "stand-in failure", "cost": {"credits": credits}}))
        });
        let mut rig = Rig::new();
        let id = rig.ready(&pointed("runway", &s.host));
        let j = rig.ended(&rig.go(&request(&id, "gen-4-5")));
        assert_eq!((&j["cost"]["unread"], counted(&rig)), (&json!([{"amount": credits.to_string(), "unit": "credits", "why": "units"}]), 0.6), "{j}");
        assert_eq!(refused(&rig.quote(&request(&id, "gen-4-5"))), "unread_bill");
        rig.yes("job-bill", json!({"job": j["id"], "amount": enters}));
        assert_eq!((refused(&rig.quote(&request(&id, "gen-4-5"))), counted(&rig)), ("", f64::max(counts, 0.6)));
    }
}

#[test]
fn a_price_that_depends_on_length_and_size_is_incomplete_until_it_is_known() {
    let mut rig = Rig::new();
    let id = rig.ready(&pointed("luma", "127.0.0.1:9"));
    let set = |prices: Value| rig.yes("price-set", json!({"plugin": id, "model": "ray-3-2", "currency": "USD", "prices": prices}));
    let rate = |when: Value, per: &str, amount: &str| json!({"when": when, "charges": [{"per": per, "amount": amount}]});
    let shot = |seconds: u32| {
        let mut r = request(&id, "ray-3-2");
        (r["target"]["size"], r["seconds"]) = (json!("720p"), json!(seconds));
        r
    };
    let quote = |seconds: u32| {
        let q = rig.quote(&shot(seconds));
        (q["cost"]["amount"].as_str().unwrap_or("none").to_owned(), refused(&q).to_owned())
    };
    let known = |a: &str| (a.to_owned(), String::new());
    let unknown = || ("none".to_owned(), "price_unknown".to_owned());
    // One price for all, or one that leaves out the size or the length, is too low for some clips. No amount is shown for it.
    for flat in [json!({}), json!({"size": "720p"}), json!({"seconds": 10})] {
        set(json!([rate(flat.clone(), "output_second", "0.20")]));
        assert_eq!([quote(5), quote(10)], [unknown(), unknown()], "{flat}");
    }
    let q = rig.quote(&shot(10));
    assert_eq!(q["cost"], json!({"known": false, "missing": "10 seconds at 720p"}));
    assert_eq!(q["refused"]["message"], "The price of Luma Ray 3.2 is incomplete. Enter what 10 seconds at 720p costs in Models.");
    // A quote that is refused cannot be started, and nothing is added up for it.
    rig.no("request-start", json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": null}));
    // With only one known, the other stays unknown and is not part of the total.
    set(json!([rate(json!({"size": "720p", "seconds": 5}), "request", "1.00")]));
    let both = rig.yes("request-prepare", json!({"story_folder": rig.dir.path(), "requests": [shot(5), shot(10)]}));
    assert_eq!((&both["total"]["amount"], refused(&both["quotes"][1])), (&json!("1.00"), "price_unknown"), "{both}");
    set(json!([rate(json!({"size": "720p", "seconds": 5}), "output_second", "0.20"), rate(json!({"size": "720p", "seconds": 10.0}), "output_second", "0.30")]));
    assert_eq!([quote(5), quote(10)], [known("1.00"), known("3.00")]);
    set(json!([rate(json!({"size": "720p", "seconds": 5}), "request", "1.00"), rate(json!({"size": "720p", "seconds": 10}), "request", "3.00")]));
    assert_eq!([quote(5), quote(10)], [known("1.00"), known("3.00")]);
    // The real price meets the limit that the low one slipped under.
    rig.yes("limits-set", json!({"limits": {"USD": {"request": "2.50", "day": "10.00", "month": "20.00"}}}));
    assert_eq!([quote(5).1, quote(10).1], ["", "over_limit"]);
}

#[test]
fn what_must_be_known_before_a_key_is_entered_is_shown() {
    let rig = Rig::new();
    let all = rig.yes("connections", json!({}));
    let of = |id: &str| all["connections"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    let s = of("seedance");
    for place in [&s["about"], &s["unconfirmed"], &s["readme"]] {
        let t = place.to_string();
        assert!(t.contains("USD 30") && t.contains("savings plan") && t.contains("resource pack"), "{t}");
    }
    let r = of("replicate");
    assert!(r["unconfirmed"].to_string().contains("an hour") && r["readme"].as_str().unwrap().contains("within an hour"));
}
