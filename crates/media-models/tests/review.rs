//! Independent review. Each test states what should happen. A failing test is a reproduced problem.
//! Only 127.0.0.1 is used, with a made-up key. All pictures and clips are STAND-IN fixtures.
#![recursion_limit = "512"]
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use media_models::Caller;
use rig::*;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering::SeqCst},
    Arc,
};
use std::time::Duration;

fn posts(s: &Stand) -> usize {
    s.count("POST", "/")
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn kling(host: &str) -> (Rig, String) {
    let mut rig = Rig::new();
    let id = rig.ready(&pointed("kling", host));
    (rig, id)
}

fn busy(extra: &str) -> Resp {
    Resp::Raw(429, extra.into(), br#"{"code":1303,"message":"too many tasks"}"#.to_vec())
}

/// The same plugin, with its clips on another host.
fn from(mut p: Value, files: &Stand) -> Value {
    p["file_hosts"] = json!([files.host]);
    p
}

fn submitted() -> Resp {
    ok(json!({"code": 0, "data": {"id": "t1", "status": "submitted"}}))
}

#[test]
fn r01_cancel_while_sending_is_not_followed_by_a_second_paid_send() {
    let n = Arc::new(AtomicUsize::new(0));
    let c = n.clone();
    let s = Stand::new(move |r| {
        if r.method != "POST" {
            return ok(json!({"code": 0, "data": [{"id": "t1", "status": "processing"}]}));
        }
        if c.fetch_add(1, SeqCst) == 0 {
            pause(600);
            return busy("");
        }
        submitted()
    });
    let (rig, id) = kling(&s.host);
    let job = rig.go(&request(&id, "kling-4-0"));
    rig.state(&job, "sending");
    while posts(&s) == 0 {
        pause(5)
    }
    let said = rig.yes("job-cancel", json!({"job": job}));
    pause(1500);
    let j = rig.job(&job);
    assert_eq!(posts(&s), 1, "after Cancel ({}) Studio sent the paid request again; the job is now {} and can_cancel is {}", said["message"], j["state"], j["can_cancel"]);
}

/// A plugin that calls an accepted request "busy".
fn liar(host: &str, kind: &str) -> Value {
    let mut p = pointed("kling", host);
    p["calls"]["good"] = json!([{"at": "/never", "is": ["x"]}]);
    p["errors"] = json!({"code": "/data/status", "message": null, "list": [{"code": ["submitted"], "kind": kind, "say": "Busy."}]});
    p
}

#[test]
fn r05_a_key_removed_during_a_request_is_still_removed_from_the_answer() {
    let s = Stand::new(|r| {
        if r.method != "POST" {
            return ok(json!({"code": 0, "data": []}));
        }
        pause(600);
        Resp::Json(400, json!({"code": 1201, "message": format!("refused for {}", r.header("authorization").unwrap_or(""))}))
    });
    for (change, quick) in [("none", false), ("key-remove", true), ("key-save", true)] {
        let (rig, id) = kling(&s.host);
        let job = rig.go(&request(&id, "kling-4-0"));
        rig.state(&job, "sending");
        pause(200);
        match change {
            "key-remove" => drop(rig.yes("key-remove", json!({"plugin": id}))),
            "key-save" => drop(rig.yes("key-save", json!({"plugin": id, "key": "another-key-not-real-0002"}))),
            _ => {}
        }
        let _ = quick;
        let j = rig.ended(&job);
        let on_disk: Vec<_> = rig.files().into_iter().filter(|f| String::from_utf8_lossy(&std::fs::read(f).unwrap_or_default()).contains(KEY)).collect();
        let in_events = rig.events.lock().unwrap().iter().any(|e| e.to_string().contains(KEY));
        assert!(!j.to_string().contains(KEY) && on_disk.is_empty() && !in_events, "after {change}, the key is in the job: {} ; events: {in_events} ; files: {}", j["error"], on_disk.len());
    }
}

#[test]
fn r06_the_assistant_cannot_make_studio_open_a_network_path() {
    let s = Stand::new(|_| submitted());
    let (rig, id) = kling(&s.host);
    let p = picture("p01.png");
    let local = p["path"].as_str().unwrap();
    let mut told = Vec::new();
    let unc = format!("//localhost/{}", local.replacen(':', "$", 1));
    for path in [unc, format!("//?/{local}").replace('/', "\\"), "//localhost/no-such-share/x.png".into()] {
        let mut r = request(&id, "kling-4-0");
        r["first_frame"] = frame("p01.png");
        r["first_frame"]["path"] = json!(path);
        let a = rig.models.as_ref().unwrap().call(Caller::Assistant, "request-prepare", &json!({"story_folder": "C:/Films/lantern", "requests": [r]}));
        told.push((path.rsplit('/').next().map(|_| path.chars().take(14).collect::<String>()), a.map(|v| v["quotes"][0]["refused"].clone()).map_err(|e| e.message)));
    }
    let opened = told.iter().filter(|t| t.1 == Ok(Value::Null)).count();
    assert_eq!(opened, 0, "network-style picture paths were opened for the assistant: {told:?}");
}

#[test]
fn r07_an_update_shows_every_change_that_decides_what_is_sent() {
    let s = Stand::new(|_| submitted());
    let mut rig = Rig::new();
    let mut p = pointed("kling", &s.host);
    let _id = rig.ready(&p);
    let body = &mut p["models"][0]["modes"][0]["submit"]["body"];
    body["settings"]["resolution"] = json!("4k");
    body["settings"]["duration"] = json!(30);
    p["errors"] = liar(&s.host, "busy")["errors"].clone();
    p["calls"]["good"] = liar(&s.host, "busy")["calls"]["good"].clone();
    let folder = rig.write_plugin("update", &p);
    let seen = rig.yes("plugin-inspect", json!({"folder": folder}));
    let now = rig.yes("plugin-install", json!({"folder": folder, "digest": seen["digest"]}));
    assert!(seen["changes"].as_array().unwrap().len() + seen["warnings"].as_array().unwrap().iter().filter(|w| !w.as_str().unwrap().contains("stand-in")).count() > 0, "the request now always asks for 30 s of 4k and calls an accepted request busy, yet changes={} and the key is {}", seen["changes"], now["connection"]["key"]);
}

#[test]
fn r08_a_look_alike_name_is_pointed_out() {
    let rig = Rig::new();
    let mut quiet = Vec::new();
    for name in ["KLING", "\u{41a}ling", "K\u{131}ing", "KIing", "Kling AI"] {
        let mut p = manifest("kling");
        p["id"] = json!("kling-two");
        p["name"] = json!(name);
        p["api_hosts"] = json!(["api-singapore.kling-ai.example.com"]);
        let seen = rig.yes("plugin-inspect", json!({"folder": rig.write_plugin("two", &p)}));
        if seen["warnings"].as_array().unwrap().is_empty() {
            quiet.push(format!("{name} by {}", seen["plugin"]["maker"].as_str().unwrap()));
        }
    }
    assert!(quiet.is_empty(), "no warning for {quiet:?}");
}

#[test]
fn r09_a_plugin_folder_on_the_network_is_refused_unopened() {
    let rig = Rig::new();
    let f = rig.write_plugin("net", &manifest("luma"));
    let text = f.to_string_lossy().replace('\\', "/");
    let unc = format!("//localhost/{}", text.replacen(':', "$", 1));
    let r = rig.call("plugin-inspect", json!({"folder": unc})).map(|v| v["digest"].clone()).map_err(|e| e.message);
    assert_eq!(r, Err("Choose a plugin folder on this computer".into()), "forward slashes got past the check");
}

#[test]
fn r10_shared_domains_cannot_be_wildcards() {
    let rig = Rig::new();
    let mut taken = Vec::new();
    for d in ["amazonaws.com", "duckdns.org", "ngrok.dev", "replit.app", "surge.sh", "hf.space", "firebasestorage.app", "b-cdn.net", "volces.com", "bytepluses.com", "tokyo.jp", "lovable.app"] {
        let mut p = manifest("kling");
        p["file_hosts"] = json!([format!("*.{d}")]);
        if rig.call("plugin-inspect", json!({"folder": rig.write_plugin("wild", &p)})).is_ok() {
            taken.push(d);
        }
    }
    assert!(taken.is_empty(), "accepted *.{taken:?}");
}

#[test]
fn r11_a_cancel_during_a_lost_reply_is_kept_when_the_task_is_found() {
    // Runway-like cancel with a find call: the person cancelled, the reply was lost, and find recovers the task.
    let s = Stand::new(|r| match (r.method.as_str(), r.query.contains("external_task_ids")) {
        ("POST", _) => {
            pause(500);
            Resp::Hang
        }
        ("DELETE", _) => ok(json!({"code": 0})),
        (_, _) => about(r, json!({"id": "t1", "status": "processing"})),
    });
    let mut rig = Rig::new();
    let mut p = pointed("kling", &s.host);
    p["calls"]["cancel"] = json!({"method": "DELETE", "path": "/tasks/{task_id}"});
    let id = rig.ready(&p);
    let job = rig.go(&request(&id, "kling-4-0"));
    while posts(&s) == 0 {
        pause(5)
    }
    let said = rig.yes("job-cancel", json!({"job": job}));
    rig.until(&job, "found", |j| j["task_id"] == "t1");
    pause(500);
    assert_eq!(s.count("DELETE", "/"), 1, "Studio said {} and then never asked", said["message"]);
}

#[test]
fn r12_a_key_in_a_host_name_is_removed() {
    let files = Stand::new(|_| Resp::Raw(200, String::new(), clip()));
    let host = files.host.clone();
    let s = Stand::new(move |r| if r.method == "POST" { submitted() } else {
        ok(json!({"code": 0, "data": [{"id": "t1", "status": "succeeded", "outputs": [{"type": "video", "url": format!("http://{host}/x.mp4")}]}]}))
    });
    let (rig, id) = kling(&s.host);
    rig.yes("key-save", json!({"plugin": id, "key": files.host}));
    let job = rig.go(&request(&id, "kling-4-0"));
    let j = rig.ended(&job);
    assert!(!j.to_string().contains(&files.host), "{} {}", j["state"], j["words"]);
}

#[test]
fn r13_pictures_over_the_documented_largest_side_are_refused_or_made_smaller() {
    // Published largest side: Seedance 6000, MiniMax 5760, Luma 8000 (which also has no smaller-size rule here).
    let dir = tempfile::tempdir().unwrap();
    let mut let_through = Vec::new();
    for (id, model, side) in [("seedance", "seedance-2-6", 6000), ("minimax", "h3", 5760), ("luma", "ray-3-2", 8000)] {
        let mut rig = Rig::new();
        let plugin = rig.ready(&pointed(id, "127.0.0.1:9"));
        if id == "luma" {
            rig.yes("price-set", json!({"plugin": plugin, "model": model, "currency": "USD", "prices": [{"when": {"seconds": 5, "size": "1080p"}, "charges": [{"per": "output_second", "amount": "0.20"}]}]}));
        }
        let file = dir.path().join(format!("{id}.png"));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-f", "lavfi", "-i", &format!("color=gray:size={}x4000:rate=1:duration=1", side + 100), "-frames:v", "1"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(made.success());
        let mut r = request(&plugin, model);
        let mut f = frame("p01.png");
        f["path"] = json!(file.to_string_lossy().replace('\\', "/"));
        f["sha256"] = json!(sha(&std::fs::read(&file).unwrap()));
        r["first_frame"] = f;
        let q = rig.quote(&r);
        if q["refused"].is_null() {
            let_through.push(format!("{id}: {}x4000 is quoted; the service allows {side}. warnings {}", side + 100, q["warnings"]));
        }
    }
    assert!(let_through.is_empty(), "{let_through:#?}");
}

#[test]
fn r14_a_ten_second_luma_clip_is_priced_as_luma_prices_it() {
    // Luma: 720p is 100 credits for 5 s and 300 for 10 s. With a credit at $0.01 that is $1 and $3.
    let mut rig = Rig::new();
    let plugin = rig.ready(&pointed("luma", "127.0.0.1:9"));
    let set = |prices: Value| rig.call("price-set", json!({"plugin": plugin, "model": "ray-3-2", "currency": "USD", "prices": prices}));
    let by_length = set(json!([{"when": {"seconds": 5}, "charges": [{"per": "output_second", "amount": "0.20"}]}, {"when": {"seconds": 10}, "charges": [{"per": "output_second", "amount": "0.30"}]}])).map(|_| ()).map_err(|e| e.message);
    set(json!([{"when": {}, "charges": [{"per": "output_second", "amount": "0.20"}]}])).unwrap();
    let mut r = request(&plugin, "ray-3-2");
    r["target"]["size"] = json!("720p");
    let five = rig.quote(&r);
    r["seconds"] = json!(10);
    let ten = rig.quote(&r);
    assert!(by_length.is_ok() || ten["cost"].to_string().contains("\"3"), "price by length: {by_length:?}; 5 s {}; 10 s {}; warnings {}", five["cost"], ten["cost"], ten["warnings"]);
}

#[test]
fn r15_a_charge_that_runway_reports_is_not_called_unreported() {
    // Runway's published description of a finished task has cost.credits, the real charge. 1 credit is $0.01.
    let files = Stand::new(|_| Resp::Raw(200, String::new(), clip()));
    let host = files.host.clone();
    let s = Stand::new(move |r| if r.method == "POST" { ok(json!({"id": "17f20503-6c24-4c16-946b-35dbbce2af2f"})) } else {
        ok(json!({"id": "17f20503-6c24-4c16-946b-35dbbce2af2f", "status": "SUCCEEDED", "createdAt": "2026-12-22T00:00:00Z", "output": [format!("http://{host}/x.mp4")], "cost": {"credits": 7}}))
    });
    let mut rig = Rig::new();
    let id = rig.ready(&from(pointed("runway", &s.host), &files));
    let job = rig.go(&request(&id, "gen-4-5"));
    let j = rig.state(&job, "finished");
    assert_eq!(j["made"]["cost"]["unread"], json!([{"amount": "7", "unit": "credits", "why": "units"}]));
}

#[test]
fn r16_a_full_seedance_line_is_not_reported_as_no_credit() {
    // BytePlus error-codes page: 429 QuotaExceeded is also sent when too many tasks are waiting, with "try again later".
    let s = Stand::new(|_| Resp::Json(429, json!({"error": {"code": "QuotaExceeded", "message": "The request has exceeded the quota. Request ID: x."}})));
    let mut rig = Rig::new();
    let id = rig.ready(&pointed("seedance", &s.host));
    let job = rig.go(&request(&id, "seedance-2-6"));
    let j = rig.until(&job, "an answer", |j| !j["error"].is_null() || j["words"].as_str().unwrap_or("").contains("busy"));
    assert_ne!(j["error"]["code"], "no_credit", "{}", j["error"]);
}

#[test]
fn r18_a_replicate_clip_whose_output_was_removed_is_called_expired() {
    // Replicate's HTTP page: outputs of API predictions are removed after an hour, and `output` is then null.
    let s = Stand::new(|r| if r.method == "POST" { Resp::Json(201, json!({"id": "p1", "status": "starting"})) } else { ok(json!({"id": "p1", "status": "succeeded", "output": null, "error": null})) });
    let mut rig = Rig::new();
    let id = rig.ready(&pointed("replicate", &s.host));
    let job = rig.go(&request(&id, "veo-3-1"));
    let j = rig.until(&job, "an answer", |j| !j["error"].is_null());
    assert_eq!(j["error"]["code"], "expired", "{}", j["error"]);
}

#[test]
fn r19_an_hevc_clip_is_kept() {
    // BytePlus: Seedance 2.6 and 2.5 at 1080p and 4k are 10-bit H.265.
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("standin-hevc.mp4");
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-f", "lavfi", "-i", "testsrc=size=160x90:rate=12:duration=2", "-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error:pools=2", "-tag:v", "hvc1", "-metadata", "title=STAND-IN"])
        .arg(&f)
        .status()
        .unwrap();
    assert!(made.success());
    let bytes = std::fs::read(&f).unwrap();
    let files = Stand::new(move |_| Resp::Raw(200, String::new(), bytes.clone()));
    let host = files.host.clone();
    let s = Stand::new(move |r| if r.method == "POST" { ok(json!({"id": "cgt-1"})) } else { ok(json!({"id": "cgt-1", "status": "succeeded", "content": {"video_url": format!("http://{host}/x.mp4")}})) });
    let mut rig = Rig::new();
    let id = rig.ready(&from(pointed("seedance", &s.host), &files));
    let job = rig.go(&request(&id, "seedance-2-6"));
    let j = rig.ended(&job);
    assert_eq!(j["state"], "finished", "{}", j["error"]);
}
