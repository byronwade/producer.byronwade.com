use crate::{rig::*, services::*};
use base64::{engine::general_purpose::STANDARD, Engine};
use media_models::Caller;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::Ordering,
    time::Duration,
};

fn limits(rig: &Rig, request: &str, day: &str, month: &str) {
    rig.yes("limits-set", json!({"limits": {"USD": {"request": request, "day": day, "month": month}}}));
}

fn posts(s: &Stand) -> usize {
    s.count("POST", "/")
}

fn refused(q: &Value) -> &str {
    q["refused"]["code"].as_str().unwrap_or("")
}

#[test]
fn prices_are_exact_and_limits_hold() {
    let (rig, stand, play, plugin) = with("kling");
    play.lock().unwrap().words = vec!["submitted"];
    let mut r = request(&plugin, "kling-4-0");
    r["seconds"] = json!(4.5);
    let q = rig.quote(&r);
    assert_eq!((&q["seconds_wanted"], &q["seconds_made"], &q["cost"]["amount"], &q["cost"]["currency"]), (&json!(4.5), &json!(5), &json!("1.175"), &json!("USD")));
    for (request, day, month, ok) in [("1.17", "9", "9", false), ("9", "1.17", "9", false), ("9", "9", "1.17", false), ("1.175", "1.175", "1.175", true)] {
        limits(&rig, request, day, month);
        assert_eq!(refused(&rig.quote(&r)), if ok { "" } else { "over_limit" }, "{request} {day} {month}");
    }
    rig.yes("limits-set", json!({"limits": {}}));
    assert_eq!(refused(&rig.quote(&r)), "over_limit", "no limit set means no");

    // Two shots race for the last dollar.
    limits(&rig, "2", "2", "2");
    let quotes = ["s1-a", "s1-b"].map(|shot| {
        r["shot"] = json!(shot);
        rig.quote(&r)
    });
    let done: Vec<_> = std::thread::scope(|s| quotes.iter().map(|q| s.spawn(|| rig.start(q).map_err(|e| e.code))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    assert_eq!(done.iter().filter(|d| d.is_ok()).count(), 1);
    assert_eq!(done.iter().filter(|d| **d == Err("over_limit")).count(), 1);
    let job = done.iter().flatten().next().unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    rig.state(&job, "waiting");
    assert_eq!(rig.yes("limits", json!({}))["reserved"]["USD"], "1.175");
    assert_eq!(posts(&stand), 1);

    // Luma publishes no price, so nothing is sent until the person enters one.
    let stand = Stand::new(|_| ok(json!({"id": "x"})));
    let mut rig = Rig::new();
    let plugin = rig.ready(&pointed("luma", &stand.host));
    let r = request(&plugin, "ray-3-2");
    let q = rig.quote(&r);
    assert_eq!((refused(&q), &q["cost"]["known"]), ("price_unknown", &json!(false)));
    let price = json!([{"when": {"seconds": 5, "size": "1080p"}, "charges": [{"per": "output_second", "amount": "0.8"}]}]);
    rig.yes("price-set", json!({"plugin": plugin, "model": "ray-3-2", "prices": price, "currency": "USD"}));
    let q = rig.quote(&r);
    assert_eq!((refused(&q), &q["cost"]["amount"]), ("", &json!("4.00")));
    assert!(stand.seen().is_empty());
}

#[test]
fn only_the_exact_approved_request_is_sent() {
    let (rig, stand, play, plugin) = with("seedance");
    play.lock().unwrap().words = vec!["failed"];
    let mut r = request(&plugin, "seedance-2-6");
    let copy = rig.dir.path().join("frame.png");
    std::fs::copy(fixtures().join("p01.png"), &copy).unwrap();
    r["first_frame"] = frame("p01.png");
    r["first_frame"]["path"] = json!(copy);
    let start = |q: &Value| rig.start(q).map(|_| "started").unwrap_or_else(|e| e.code);
    let args = |q: &Value| json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": {"total": q["cost"]["amount"], "currency": "USD"}});

    let q = rig.quote(&r);
    for who in [Caller::Assistant, Caller::Program] {
        assert_eq!(rig.models.as_ref().unwrap().call(who, "request-start", &args(&q)).unwrap_err().code, "person_only");
    }
    // Changed text gives another digest, and the old approval does not carry over.
    let mut other = r.clone();
    other["parts"] = json!([part("action", "A lamp turns off.")]);
    let changed = rig.quote(&other);
    assert_ne!(changed["digest"], q["digest"]);
    let mut mixed = args(&changed);
    mixed["quotes"][0]["digest"] = q["digest"].clone();
    assert_eq!(rig.no("request-start", mixed).0, "changed");
    let mut total = args(&q);
    total["approve"]["total"] = json!("0.01");
    assert_eq!(rig.no("request-start", total).0, "changed");
    // Picture.
    std::fs::copy(fixtures().join("p02.png"), &copy).unwrap();
    assert_eq!(start(&q), "changed");
    std::fs::copy(fixtures().join("p01.png"), &copy).unwrap();
    // Price.
    let price = |amount: &str| rig.yes("price-set", json!({"plugin": plugin, "model": "seedance-2-6", "currency": "USD", "prices": [{"when": {}, "charges": [{"per": "output_second", "amount": amount}]}]}));
    price("0.01");
    assert_eq!(start(&q), "changed");
    rig.yes("price-set", json!({"plugin": plugin, "model": "seedance-2-6", "currency": "USD", "prices": []}));
    // Plugin.
    let p = pointed("seedance", &stand.host);
    let mut newer = p.clone();
    newer["version"] = json!("1.0.1");
    rig.install(&newer);
    assert_eq!(start(&q), "changed");
    rig.install(&p);
    // Age.
    rig.clock.store(601, Ordering::Relaxed);
    assert_eq!(start(&q), "expired");
    rig.clock.store(0, Ordering::Relaxed);
    assert!(stand.seen().is_empty(), "no connection was made");

    // The control: unchanged, with a random seed, it starts, once.
    assert!(q["seed"].is_u64());
    assert_eq!(start(&q), "started");
    assert_eq!(start(&q), "used");
    let j = rig.ended(rig.yes("jobs", json!({}))["jobs"][0]["id"].as_str().unwrap());
    assert_eq!(j["error"]["code"], "content");
    let sent: Vec<Value> = stand.seen().iter().filter(|r| r.method == "POST").map(Req::json).collect();
    assert_eq!((sent.len(), &sent[0]["seed"]), (1, &q["seed"]));
}

/// Finds a key as plain, URL-encoded or Base64 text, wherever it starts within the Base64.
fn holds(text: &[u8], key: &str) -> bool {
    let url: String = key.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let mut forms = vec![key.to_owned(), url];
    for pad in 0..3 {
        // The middle of the encoding is the same whatever stands around the key.
        let e = STANDARD.encode([&vec![b'~'; pad][..], key.as_bytes(), b"~~~"].concat());
        forms.push(e[4..e.len() - 8].to_owned());
        forms.push(e[4..e.len() - 8].replace('+', "-").replace('/', "_"));
    }
    forms.iter().any(|f| text.windows(f.len()).any(|w| w.eq_ignore_ascii_case(f.as_bytes())))
}

#[test]
fn a_key_never_reaches_a_file_an_event_or_a_reply() {
    let key = "test+key/not=real-0001";
    let forms = [key.to_owned(), "test%2Bkey%2Fnot%3Dreal-0001".into(), STANDARD.encode(key), STANDARD.encode(format!("Bearer {key}")), STANDARD.encode(format!("x{key}y"))];
    for f in &forms {
        assert!(holds(f.as_bytes(), key), "the search itself must work: {f}");
    }
    let echo = forms.join(" ");
    let other = Stand::new(|_| Resp::Raw(200, String::new(), b"no".to_vec()));
    let (said, elsewhere) = (echo.clone(), other.host.clone());
    // Each request names the way it should go wrong, and every answer repeats the key.
    let stand = Stand::new(move |r| {
        let task = r.path.rsplit('/').next().unwrap_or("").to_owned();
        let err = json!({"error": said, "failure": said, "failureCode": said});
        if r.method == "POST" {
            return match r.json()["promptText"].as_str().unwrap_or("") {
                // A coded key keeps the whole line back. A key as written is taken out of it.
                "refuse" => Resp::Json(400, err),
                "down" => Resp::Json(500, json!({"error": format!("The key {key} is wrong")})),
                "echo-task" => ok(json!({"id": key})),
                "text" => Resp::Raw(200, String::new(), said.clone().into_bytes()),
                "hang" => Resp::Hang,
                t => ok(json!({"id": t})),
            };
        }
        match task.as_str() {
            "fail" => ok(json!({"id": task, "status": "FAILED", "failure": said, "failureCode": said})),
            "odd" => ok(json!({"id": task, "status": said})),
            "gone" => Resp::Json(404, err),
            "link" => ok(json!({"id": task, "status": "SUCCEEDED", "output": [format!("http://{elsewhere}/{key}")]})),
            "private" => ok(json!({"id": task, "status": "SUCCEEDED", "output": [format!("http://{}.example.com/", "test+key")]})),
            _ => Resp::Json(401, err),
        }
    });
    let mut rig = Rig::new();
    let plugin = rig.ready(&pointed("runway", &stand.host));
    let mut replies = vec![rig.yes("key-save", json!({"plugin": plugin, "key": key})), rig.yes("key-test", json!({"plugin": plugin}))];
    rig.new_key(&plugin, key);
    for way in ["refuse", "down", "echo-task", "text", "hang", "fail", "gone", "link", "private", "odd"] {
        let mut r = request(&plugin, "gen-4-5");
        r["parts"] = json!([part("action", way)]);
        let id = rig.go(&r);
        if way == "odd" {
            rig.state(&id, "running");
        } else {
            replies.push(rig.ended(&id));
        }
    }
    for a in ["connections", "limits", "jobs"] {
        replies.push(rig.yes(a, json!({})));
    }
    replies.push(rig.no("request-prepare", json!({"story_folder": "x", "requests": [{"key": key}]})).1.into());
    rig.reopen();
    replies.push(rig.yes("jobs", json!({})));
    // Events arrive on their own thread. The control below needs this one.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < end && !rig.events.lock().unwrap().iter().any(|e| e["text"] == "The key \u{2026} is wrong") {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    rig.close();
    for r in &replies {
        assert!(!holds(r.to_string().as_bytes(), key), "{r}");
    }
    assert!(rig.events.lock().unwrap().iter().any(|e| e["event"] == "said" && e["text"] == "The key \u{2026} is wrong"), "the control: the echoed key was there to remove");
    for e in rig.events.lock().unwrap().iter() {
        assert!(!holds(e.to_string().as_bytes(), key), "{e}");
    }
    let files = rig.files();
    assert!(files.len() > 12, "{files:?}");
    for f in &files {
        assert!(!holds(&std::fs::read(f).unwrap_or_default(), key), "{}", f.display());
        assert!(!holds(f.to_string_lossy().as_bytes(), key));
    }
    assert!(stand.seen().iter().all(|r| r.header("authorization") == Some(&format!("Bearer {key}"))), "the control: the service did get it");
    assert!(other.seen().is_empty());
}

#[test]
fn a_saved_key_opens_only_for_its_own_plugin_and_hosts() {
    let (a, b) = (Stand::new(|_| ok(json!({"id": "x"}))), Stand::new(|_| ok(json!({"id": "x"}))));
    let mut rig = Rig::new();
    let one = rig.ready(&pointed("runway", &a.host));
    let two = rig.ready(&pointed("minimax", &b.host));
    let file = rig.data().join("keys.json");
    rig.close();
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let find = |v: &Value, id: &str| -> Vec<String> {
        // Wherever the store keeps an entry, it is an object named by the plugin.
        fn walk(v: &Value, id: &str, at: String, out: &mut Vec<String>) {
            if let Value::Object(o) = v {
                for (k, x) in o {
                    let p = format!("{at}/{k}");
                    if k == id { out.push(p.clone()) }
                    walk(x, id, p, out);
                }
            }
        }
        let mut out = vec![];
        walk(v, id, String::new(), &mut out);
        out
    };
    let (pa, pb) = (find(&saved, &one)[0].clone(), find(&saved, &two)[0].clone());
    let mut moved = saved.clone();
    let sealed = saved.pointer(&pa).unwrap()["sealed"].clone();
    assert!(sealed.is_string(), "{saved}");
    moved.pointer_mut(&pb).unwrap()["sealed"] = sealed;
    std::fs::write(&file, moved.to_string()).unwrap();
    rig.open();
    assert_eq!(rig.yes("key-test", json!({"plugin": one}))["sent_to"], a.host, "the control still works");
    let e = rig.call("key-test", json!({"plugin": two})).unwrap_err();
    assert_eq!(e.code, "needs_key", "{}", e.message);
    assert!(b.seen().is_empty());

    // The same key with the plugin's host changed on disk, and its digest made to match.
    rig.close();
    std::fs::write(&file, saved.to_string()).unwrap();
    let p = rig.data().join("plugins").join(&one).join("plugin.json");
    let text = std::fs::read_to_string(&p).unwrap().replace(&a.host, &b.host);
    std::fs::write(&p, text).unwrap();
    rig.open();
    assert!(rig.call("key-test", json!({"plugin": one})).is_err());
    assert!(b.seen().is_empty());
}

#[test]
fn a_clip_from_another_host_is_not_opened() {
    let far = Stand::new(|_| Resp::Raw(200, String::new(), clip()));
    for redirect in [false, true] {
        let (rig, _stand, play, plugin) = with("replicate");
        let link = format!("http://{}/there.mp4", far.host);
        if redirect {
            play.lock().unwrap().links = (0..3).map(|_| Resp::Raw(302, format!("Location: {link}\r\n"), vec![])).collect();
        } else {
            play.lock().unwrap().url = link;
        }
        let j = rig.state(&rig.go(&request(&plugin, "seedance-2-0")), "needs_host");
        assert_eq!(j["host"], json!(far.host), "the person sees which host it is");
    }
    assert!(far.seen().is_empty(), "a host that the plugin does not name is not opened");
    for bad in ["http://10.0.0.1/a.mp4", "http://169.254.169.254/latest", "https://localhost/a.mp4", "file:///c:/a.mp4", "ftp://a.example.com/a"] {
        let (rig, stand, play, plugin) = with("runway");
        play.lock().unwrap().url = bad.into();
        let j = rig.ended(&rig.go(&request(&plugin, "gen-4-5")));
        assert_eq!((&j["state"], &j["error"]["code"]), (&json!("failed"), &json!("host")), "{bad}");
        assert_eq!(posts(&stand), 1);
    }
}

#[test]
fn changed_copied_and_odd_plugins_are_caught() {
    let (a, b) = (Stand::new(|_| ok(json!({}))), Stand::new(|_| ok(json!({}))));
    let mut rig = Rig::new();
    let p = pointed("runway", &a.host);
    let id = rig.ready(&p);
    let look = |name: &str, p: &Value| rig.yes("plugin-inspect", json!({"folder": rig.write_plugin(name, p)}));
    let state = |id: &str| rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    assert_eq!(state(&id)["key"], "saved");

    // A price is not contact, so the key stays.
    let mut cheaper = p.clone();
    cheaper["version"] = json!("1.0.1");
    cheaper["models"][0]["prices"][0]["charges"][0]["amount"] = json!("0.11");
    assert!(!look("cheaper", &cheaper)["changes"].as_array().unwrap().is_empty());
    rig.install(&cheaper);
    assert_eq!(state(&id)["key"], "saved");

    // The same name from someone else gets a warning and no key.
    let mut twin = p.clone();
    twin["id"] = json!("runway-2");
    twin["name"] = json!("RUNWAY  Stand-In");
    twin["api_hosts"] = json!([b.host]);
    twin["file_hosts"] = json!([b.host]);
    let seen = look("twin", &twin);
    assert!(seen["warnings"].to_string().contains("already have a plugin named"), "{seen}");
    rig.install(&twin);
    assert_eq!(state("runway-2")["key"], "none");

    // A new host is shown, and deletes the key.
    let mut moved = p.clone();
    moved["api_hosts"] = json!([b.host]);
    let seen = look("moved", &moved);
    assert!(seen["warnings"].to_string().contains("must enter it again"), "{seen}");
    assert!(seen["changes"].to_string().contains(&b.host));
    assert_eq!(state(&id)["key"], "saved", "looking changes nothing");
    rig.install(&moved);
    assert_eq!(state(&id)["key"], "none");
    assert!(b.seen().is_empty());

    // Someone edits the installed copy.
    rig.install(&p);
    rig.yes("key-save", json!({"plugin": id, "key": KEY}));
    let file = rig.data().join("plugins").join(&id).join("plugin.json");
    let whole = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, whole.replace(&a.host, &b.host)).unwrap();
    assert_eq!(state(&id)["state"], "changed");
    assert_eq!(refused(&rig.quote(&request(&id, "gen-4-5"))), "needs_permission");
    assert!(rig.call("key-test", json!({"plugin": id})).is_err());
    assert!(a.seen().is_empty() && b.seen().is_empty());

    // The folder changes between looking and installing.
    let folder = rig.write_plugin("later", &p);
    let digest = rig.yes("plugin-inspect", json!({"folder": folder}))["digest"].clone();
    rig.write_plugin("later", &moved);
    assert_eq!(rig.no("plugin-install", json!({"folder": folder, "digest": digest})).0, "changed");

    // Files and hosts that are never accepted.
    for file in ["run.js", "setup.exe", "logo.svg", "a.dll"] {
        let folder = rig.write_plugin(&format!("with-{}", file.replace('.', "-")), &p);
        std::fs::write(folder.join(file), "x").unwrap();
        rig.no("plugin-inspect", json!({"folder": folder}));
    }
    let real = manifest("runway");
    type Edit = fn(&mut Value);
    let edits: [(&str, Edit); 11] = [
        ("any-com", |p| p["file_hosts"] = json!(["*.com"])),
        ("shared", |p| p["file_hosts"] = json!(["*.amazonaws.com"])),
        ("local", |p| p["api_hosts"] = json!(["127.0.0.1:80"])),
        ("address", |p| p["api_hosts"] = json!(["10.0.0.1"])),
        ("star-api", |p| p["api_hosts"] = json!(["*.example.com"])),
        ("typo", |p| p["modles"] = json!(1)),
        ("script", |p| p["models"][0]["modes"][0]["submit"]["script"] = json!("x")),
        ("cookie", |p| p["calls"]["headers"] = json!({"Cookie": "a"})),
        ("own-auth", |p| p["calls"]["headers"] = json!({"Authorization": "Bearer x"})),
        ("unused-picture", |p| p["models"][0]["modes"][0]["accepts"]["first_frame"] = json!("optional")),
        ("future", |p| p["format"] = json!("producer.plugin/2")),
    ];
    look("control", &real);
    for (name, edit) in edits {
        let mut p = real.clone();
        edit(&mut p);
        assert_ne!(p, real);
        let (code, why) = rig.no("plugin-inspect", json!({"folder": rig.write_plugin(name, &p)}));
        assert!(!why.is_empty(), "{name} {code}");
    }

    // Removing takes the key and the files.
    rig.yes("plugin-remove", json!({"plugin": id}));
    assert!(!rig.data().join("plugins").join(&id).exists());
    assert!(!std::fs::read_to_string(rig.data().join("keys.json")).unwrap().contains(&format!("\"{id}\"")));
}

#[test]
fn a_lost_reply_is_never_sent_twice() {
    // Kling can find it again. Error 5002 on a submit does not say whether the task was made.
    for lost in [Resp::Hang, Resp::Json(504, json!({"code": 5002, "message": "Server internal timeout", "request_id": "stand-in"}))] {
        let (rig, stand, play, plugin) = with("kling");
        play.lock().unwrap().submit = vec![lost];
        let id = rig.go(&request(&plugin, "kling-4-0"));
        let j = rig.state(&id, "finished");
        assert_eq!((posts(&stand), &j["task_id"]), (1, &json!("task-1")));
        let asked = stand.seen().iter().any(|r| r.method == "GET" && r.query.contains(&id));
        assert!(asked, "found by the number Studio gave it");
    }
    // Runway cannot, so it stays open until the person says, through a restart.
    let (mut rig, stand, play, plugin) = with("runway");
    play.lock().unwrap().submit = vec![Resp::Hang];
    let id = rig.go(&request(&plugin, "gen-4-5"));
    rig.state(&id, "unknown");
    rig.reopen();
    rig.yes("job-check", json!({"job": id}));
    std::thread::sleep(Duration::from_millis(300));
    let j = rig.job(&id);
    assert_eq!((posts(&stand), &j["state"]), (1, &json!("unknown")));
    assert!(j["error"]["message"].as_str().unwrap().contains("Check your Runway"));
    assert_eq!(rig.counted(), 0.6);
    rig.enter(&json!(id), "0");
    assert_eq!((rig.counted(), posts(&stand)), (0.6, 1));
}

/// Run by the next test in its own process, which is ended in the middle of a request.
#[test]
#[ignore]
fn child_that_is_ended() {
    let Ok(dir) = std::env::var("MODELS_TEST_DATA") else { return };
    let ask: Value = serde_json::from_str(&std::env::var("MODELS_TEST_REQUEST").unwrap()).unwrap();
    let settings = media_models::Settings { data_dir: dir.into(), permission_record: "C:/none".into(), tools_dir: "C:/none".into() };
    let m = media_models::Models::new(settings, |_| ()).map_err(|e| e.message).unwrap();
    let q = m.call(Caller::Person, "request-prepare", &json!({"story_folder": "C:/Films/lantern", "requests": [ask]})).map_err(|e| e.message).unwrap()["quotes"][0].clone();
    let args = json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": {"total": q["cost"]["amount"], "currency": "USD"}});
    m.call(Caller::Person, "request-start", &args).map_err(|e| e.message).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn studio_ends_in_the_middle_of_a_request() {
    let (arrived, wait) = std::sync::mpsc::channel();
    let arrived = std::sync::Mutex::new(arrived);
    let service = service("kling");
    let stand = Stand::new(move |r| match r.method.as_str() {
        "POST" => {
            arrived.lock().unwrap().send(()).unwrap();
            std::thread::sleep(Duration::from_secs(5));
            Resp::Hang
        }
        _ if r.path.starts_with("/files/") => Resp::Raw(200, String::new(), clip()),
        _ => about(r, (service.state)("succeeded", &format!("http://{}/files/a.mp4", r.header("host").unwrap()))["data"][0].clone()),
    });
    let mut rig = Rig::new();
    let plugin = rig.ready(&pointed("kling", &stand.host));
    rig.close();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "safety::child_that_is_ended"])
        .env("MODELS_TEST_DATA", rig.data()).env("MODELS_TEST_REQUEST", request(&plugin, "kling-4-0").to_string())
        .stdout(Stdio::null()).spawn().unwrap();
    wait.recv_timeout(Duration::from_secs(60)).expect("the request reached the service");
    child.kill().unwrap();
    child.wait().unwrap();
    let record = rig.files().into_iter().find(|f| f.parent().unwrap().ends_with("jobs")).unwrap();
    let on_disk: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    assert_eq!(on_disk["job"]["state"], "sending", "written before the network was used");
    rig.open();
    let id = on_disk["job"]["id"].as_str().unwrap();
    assert_eq!(rig.state(id, "finished")["task_id"], "task-1");
    assert_eq!(posts(&stand), 1, "exactly one paid request");
}

fn trust_tools() -> PathBuf {
    let dir = std::env::var_os("MEDIA_TRUST_DIR").map_or_else(|| crate_dir().join("../media-trust/target/debug"), PathBuf::from);
    let dir = std::fs::canonicalize(&dir).map(|d| PathBuf::from(d.to_string_lossy().trim_start_matches("\\\\?\\"))).unwrap_or(dir);
    assert!(dir.join(format!("media-trust{}", std::env::consts::EXE_SUFFIX)).is_file(), "Build crates/media-trust first, or set MEDIA_TRUST_DIR");
    dir
}

fn trust(tools: &Path, action: &str, ask: Value) -> Value {
    let out = tempfile::tempdir().unwrap();
    let mut c = Command::new(tools.join("media-trust")).arg(action).arg(out.path().join("out")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(ask.to_string().as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success(), "{action} {}", String::from_utf8_lossy(&o.stdout));
    serde_json::from_slice(&o.stdout).unwrap()
}
use std::io::Write;

#[test]
fn real_people_need_a_recorded_permission() {
    let (mut rig, stand, play, plugin) = with("kling");
    let tools = trust_tools();
    let mut r = request(&plugin, "kling-4-0");
    r["target"]["sound"] = json!(true);

    // Unanswered.
    r["first_frame"] = frame("p01.png");
    r["first_frame"]["people"] = Value::Null;
    assert_eq!(refused(&rig.quote(&r)), "person");
    // Real, and media-trust is missing.
    let real = |r: &mut Value| {
        r["first_frame"] = Value::Null;
        r["references"] = json!([reference("ref-1", "p01.png")]);
        r["references"][0]["people"] = json!("real");
        r["references"][0]["subjects"] = json!(["Test Person"]);
        r["people"] = json!([{"subject": "Test Person", "uses": ["likeness"], "speaks": true}]);
    };
    real(&mut r);
    let q = rig.quote(&r);
    assert!(q["refused"]["message"].as_str().unwrap().contains("could not check"), "{}", q["refused"]);
    // Real, with media-trust but no permission.
    rig.tools = tools.clone();
    rig.reopen();
    assert_eq!(refused(&rig.quote(&r)), "person");
    // Permission for likeness and voice.
    let record = rig.dir.path().join("record");
    let release = rig.dir.path().join("release.txt");
    std::fs::write(&release, "STAND-IN release for a made-up person").unwrap();
    let grant = trust(&tools, "permission-grant", json!({
        "record": record, "kind": "person", "subject": "Test Person", "name": "Test Person", "projects": ["lantern"], "purposes": ["film"], "uses": ["likeness", "voice_clone"], "expires": "2099-01-01",
        "verify": {"method": "signed_release", "confirmed_by": "Test Producer", "evidence": release}}));
    let q = rig.quote(&r);
    assert_eq!(q["refused"], Value::Null, "{} after {grant}", q["refused"]);
    // Leaving them out of the list of people does not help.
    let mut hidden = r.clone();
    hidden["people"] = json!([]);
    assert_eq!(refused(&rig.quote(&hidden)), "person");
    // Their picture cannot become a frame in a realistic style, even with permission.
    let mut face = r.clone();
    face["references"] = json!([]);
    face["first_frame"] = frame("p01.png");
    face["first_frame"]["people"] = json!("real");
    face["first_frame"]["subjects"] = json!(["Test Person"]);
    face["realistic"] = json!(true);
    assert_eq!(refused(&rig.quote(&face)), "person");
    assert!(stand.seen().is_empty());

    // The control: they speak, permission is there, and it starts unchanged.
    let id = rig.start(&q).map_err(|e| e.message).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    let j = rig.ended(&id);
    assert_eq!(j["state"], "finished", "{j}");
    assert_eq!(j["made"]["permissions"][0]["subject"], "Test Person");
    assert_eq!(j["subjects"], json!(["Test Person"]));

    rig.enter(&j["id"], "1.10");

    // Taken back between the quote and the start.
    let q = rig.quote(&r);
    assert_eq!(q["refused"], Value::Null);
    let busy = rig.quote(&r);
    trust(&tools, "permission-revoke", json!({"record": record, "subject": "Test Person", "reason": "Changed their mind", "revoked_by": "Test Person"}));
    assert_eq!(rig.start(&q).unwrap_err().code, "person");
    assert_eq!(rig.start(&busy).unwrap_err().code, "person");
    assert_eq!(posts(&stand), 1);
    drop(play);
}

#[test]
fn cancelling_says_what_really_happened() {
    let (rig, stand, play, plugin) = with("kling");
    // Kling has no call for it.
    play.lock().unwrap().words = vec!["processing"];
    let id = rig.go(&request(&plugin, "kling-4-0"));
    rig.state(&id, "running");
    let c = rig.yes("job-cancel", json!({"job": id}));
    assert!(c["stopped"] == false && c["message"].as_str().unwrap().contains("may still charge"), "{c}");
    assert_eq!(rig.job(&id)["state"], "running");
    assert_eq!(posts(&stand), 1);

    for id in ["runway", "minimax", "seedance", "replicate"] {
        let model = FIRST.iter().find(|f| f.0 == id).unwrap().1;
        let (rig, _stand, play, plugin) = with(id);
        play.lock().unwrap().words = vec![service(id).words[0]];
        let job = rig.go(&request(&plugin, model));
        rig.state(&job, "waiting");
        let c = rig.yes("job-cancel", json!({"job": job}));
        assert_eq!((&c["stopped"], &c["job"]["state"]), (&json!(true), &json!("cancelled")), "{id}: {c}");
        assert!(play.lock().unwrap().cancelled);
        assert_ne!(rig.yes("limits", json!({}))["spent"]["USD"]["day"], "0.00", "it may still be charged");
        // Finished meanwhile: the same call would delete the clip, so it is not made.
        let mut p = play.lock().unwrap();
        (p.cancelled, p.words) = (false, vec![service(id).words[0]]);
        drop(p);
        let job = rig.go(&request(&plugin, model));
        rig.state(&job, "waiting");
        play.lock().unwrap().words = vec![service(id).words[2]];
        rig.yes("job-cancel", json!({"job": job}));
        assert_eq!(rig.ended(&job)["state"], "finished", "{id}");
        assert!(!play.lock().unwrap().cancelled, "{id}");
    }
}

#[test]
fn a_download_that_is_not_a_clip_is_deleted_and_can_be_fetched_again() {
    let sound = std::fs::read(fixtures().join("sound.mp4")).unwrap();
    let playlist = b"#EXTM3U\n#EXTINF:1,\nfile:///c:/windows/win.ini\n".to_vec();
    for bad in [b"<html>Sign in</html>".to_vec(), playlist, sound, clip()[..200].to_vec(), vec![]] {
        let (rig, stand, play, plugin) = with("runway");
        play.lock().unwrap().links = vec![Resp::Raw(200, String::new(), bad)];
        let id = rig.go(&request(&plugin, "gen-4-5"));
        let j = rig.ended(&id);
        assert_eq!((&j["state"], &j["error"]["code"]), (&json!("failed"), &json!("bad_file")), "{j}");
        assert!(!rig.files().iter().any(|f| f.parent().unwrap().ends_with(&id)), "nothing is left");
        rig.yes("job-check", json!({"job": id}));
        assert_eq!(rig.state(&id, "finished")["error"], Value::Null);
        assert_eq!(posts(&stand), 1, "without paying again");
    }
}

#[test]
fn a_running_clip_survives_a_restart_and_a_missing_key() {
    let (mut rig, stand, play, plugin) = with("runway");
    play.lock().unwrap().words = vec!["RUNNING"];
    let id = rig.go(&request(&plugin, "gen-4-5"));
    assert_eq!(rig.until(&id, "progress", |j| j["progress"] == 0.4)["state"], "running");
    rig.yes("key-remove", json!({"plugin": plugin}));
    rig.until(&id, "a pause", |j| j["error"]["code"] == "key");
    play.lock().unwrap().words = vec!["SUCCEEDED"];
    rig.reopen();
    rig.yes("key-save", json!({"plugin": plugin, "key": KEY}));
    let j = rig.state(&id, "finished");
    assert_eq!(posts(&stand), 1);
    rig.yes("job-filed", json!({"job": id, "version": "s1-a-v1"}));
    assert_eq!(rig.job(&id)["version"], "s1-a-v1");
    assert_eq!(j["made"]["cost"]["note"], "Estimate. The usage page of the service is the real bill.");
}

#[test]
fn pictures_leave_without_hidden_details() {
    let secret = b"HOME-ADDRESS-12";
    let has = |b: &[u8]| b.windows(secret.len()).any(|w| w == secret);
    let dir = tempfile::tempdir().unwrap();
    let png = std::fs::read(fixtures().join("p01.png")).unwrap();
    let mut chunk = (secret.len() as u32 + 2).to_be_bytes().to_vec();
    chunk.extend(b"tEXta\0");
    chunk.extend(secret);
    chunk.extend([0; 4]);
    let with_text = [&png[..33], &chunk, &png[33..], &secret[..]].concat();
    let jpg = std::fs::read(fixtures().join("a.jpg")).unwrap();
    let segment = |mark: u8, start: &[u8]| [&[0xff, mark][..], &((start.len() + secret.len() + 2) as u16).to_be_bytes(), start, secret].concat();
    let with_exif = [&jpg[..2], &segment(0xe1, b"Exif\0\0"), &segment(0xfe, b""), &jpg[2..], &secret[..]].concat();
    let webp = std::fs::read(fixtures().join("a.webp")).unwrap();
    let mut with_xmp = [&webp[..], b"XMP ", &(secret.len() as u32).to_le_bytes(), secret, b"\0"].concat();
    let size = (with_xmp.len() as u32 - 8).to_le_bytes();
    with_xmp[4..8].copy_from_slice(&size);
    for (name, bytes) in [("a.png", with_text), ("a.jpg", with_exif), ("a.webp", with_xmp)] {
        assert!(has(&bytes), "the control");
        let file = dir.path().join(name);
        std::fs::write(&file, &bytes).unwrap();
        for id in ["runway", "luma"] { // Luma takes only PNG, so the others are changed first.
            let (rig, stand, play, plugin) = with(id);
            let mut r = request(&plugin, FIRST.iter().find(|f| f.0 == id).unwrap().1);
            r["first_frame"] = frame("p01.png");
            r["first_frame"]["path"] = json!(file);
            r["first_frame"]["sha256"] = json!(sha(&bytes));
            rig.ended(&rig.go(&r));
            assert!(play.lock().unwrap().wrong.is_empty(), "{name} {:?}", play.lock().unwrap().wrong);
            let b = stand.seen().iter().find(|r| r.method == "POST").unwrap().json();
            let sent = if id == "runway" { b["promptImage"][0]["uri"].clone() } else { b["video"]["start_frame"]["data"].clone() };
            let sent = STANDARD.decode(sent.as_str().unwrap().rsplit(',').next().unwrap()).unwrap();
            assert!(!has(&sent), "{id} {name}");
            let out = dir.path().join("sent.bin");
            std::fs::write(&out, &sent).unwrap();
            let size = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=width,height", "-of", "csv=p=0"]).arg(&out).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&size.stdout).trim(), "640,360", "{id} {name}");
        }
    }
}

/// GUIDE.md's worked example, installed as it is, and then run against the answers that the guide shows.
#[test]
fn the_guide_works() {
    let mut rig = Rig::new();
    let example = crate_dir().join("examples/lumen");
    let seen = rig.yes("plugin-inspect", json!({"folder": example}));
    assert_eq!(seen["warnings"], json!([]));
    rig.yes("plugin-install", json!({"folder": example, "digest": seen["digest"]}));
    let guide = std::fs::read_to_string(crate_dir().join("GUIDE.md")).unwrap();
    let mut p: Value = serde_json::from_slice(&std::fs::read(example.join("plugin.json")).unwrap()).unwrap();
    // Each piece of JSON in the guide is really in the example.
    let mut blocks = 0;
    for block in guide.split("```json\n").skip(1).map(|b| b.split("```").next().unwrap()) {
        let piece: Value = serde_json::from_str(&format!("{{{block}}}")).unwrap_or_else(|e| panic!("{e} in {block}"));
        for (k, v) in piece.as_object().unwrap() {
            let real = match k.as_str() {
                "body" => {
                    let mut b = p["models"][0]["modes"][0]["submit"]["body"].clone();
                    b.as_object_mut().unwrap().remove("seed");
                    b
                }
                "submitted" | "check" => p["calls"][k].clone(),
                "workflow" => continue, // the ComfyUI part, tested in comfy.rs
                _ => p[k].clone(),
            };
            assert_eq!(v, &real, "{k}");
            blocks += 1;
        }
    }
    assert!(blocks >= 6);

    let stand = Stand::new(|r| match (r.method.as_str(), r.path.as_str()) {
        _ if r.path.starts_with("/v_") => Resp::Raw(200, String::new(), clip()),
        _ if r.header("x-api-key") != Some(KEY) => Resp::Json(401, json!({})),
        ("GET", "/v1/account") => ok(json!({})),
        ("POST", "/v1/videos") => ok(json!({"id": "v_81"})),
        _ => ok(json!({"status": "done", "video": {"url": format!("http://{}/v_81.mp4", r.header("host").unwrap())}})),
    });
    p["id"] = json!("lumen-stand-in");
    p["stand_in"] = json!(true);
    p["api_hosts"] = json!([stand.host]);
    p["file_hosts"] = json!([stand.host]);
    let id = rig.ready(&p);
    assert_eq!(rig.yes("key-test", json!({"plugin": id}))["ok"], true);
    let q = rig.quote(&request(&id, "lumen-1"));
    assert_eq!(q["cost"]["amount"], "0.50");
    let job = rig.start(&q).map_err(|e| e.message).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(rig.ended(&job)["state"], "finished");
    let mut body = stand.seen().iter().find(|r| r.method == "POST").unwrap().json();
    assert!(body.as_object_mut().unwrap().remove("seed").unwrap().is_u64());
    assert_eq!(body, json!({"model": "lumen-1", "text": "A lamp turns on.", "length": 5, "height": 1080, "shape": "16:9"}));
}

/// Other programs may look and prepare, and nothing more.
#[test]
fn the_program_answers_lines_and_takes_no_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-models")).arg(dir.path().join("data")).arg(dir.path().join("record")).arg(dir.path()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let ask = [
        json!({"id": 1, "action": "connections"}).to_string(),
        json!({"id": 2, "action": "key-save", "args": {"plugin": "kling", "key": KEY}}).to_string(),
        json!({"id": 3, "action": "request-start", "args": {}}).to_string(),
        "not json".into(),
        json!({"id": 5, "action": "request-prepare", "args": {"story_folder": "C:/Films/lantern", "requests": [request("kling", "kling-4-0")]}}).to_string(),
    ];
    c.stdin.take().unwrap().write_all((ask.join("\n") + "\n").as_bytes()).unwrap();
    let out = String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap();
    let lines: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let reply = |id: Value| lines.iter().find(|l| l["id"] == id && l["event"].is_null()).unwrap().clone();
    let all = reply(json!(1))["result"]["connections"].clone();
    let ids: Vec<&str> = all.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids[0], "kling", "Kling is first");
    assert_eq!(ids.len(), 6, "{ids:?}");
    assert!(all.as_array().unwrap().iter().all(|c| c["state"] == "needs_permission" && c["key"] == "none"), "nothing is on until a person allows it");
    assert_eq!(reply(json!(2))["error"]["code"], "person_only");
    assert_eq!(reply(json!(3))["error"]["code"], "person_only");
    assert_eq!(reply(Value::Null)["error"]["code"], "bad_request");
    let q = &reply(json!(5))["result"]["quotes"][0];
    assert_eq!((refused(q), &q["cost"]["amount"]), ("needs_permission", &json!("1.175")), "the price shows before anything is allowed");
    assert!(!out.contains(KEY));
}
