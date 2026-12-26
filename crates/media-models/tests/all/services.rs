use crate::{docs::*, rig::*};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub fn service(id: &str) -> Service {
    all().into_iter().find(|s| s.id == id).unwrap()
}

/// One made-up rate for a second, given for each length and size that Luma makes.
pub fn luma_prices(amount: &str) -> Value {
    let rows = [5, 10].iter().flat_map(|s| ["720p", "1080p"].map(|z| json!({"when": {"seconds": s, "size": z}, "charges": [{"per": "output_second", "amount": amount}]})));
    rows.collect()
}

/// A stand-in service with its own plugin installed and a key saved.
pub fn with(id: &str) -> (Rig, Stand, Arc<Mutex<Play>>, String) {
    let play: Arc<Mutex<Play>> = Arc::default();
    let stand = serve(service(id), play.clone());
    let mut rig = Rig::new();
    let mut p = pointed(id, &stand.host);
    if id == "luma" {
        // Its price is not published, so the tests use made-up ones for each length and size.
        p["models"][0]["prices"] = luma_prices("0.01");
    }
    let plugin = rig.ready(&p);
    (rig, stand, play, plugin)
}

pub const FIRST: [(&str, &str); 6] = [("kling", "kling-4-0"), ("runway", "gen-4-5"), ("minimax", "h3"), ("seedance", "seedance-2-6"), ("luma", "ray-3-2"), ("replicate", "seedance-2-0")];

/// Every way of every model, at each size, shortest and longest, with the fewest and the most pictures.
/// The stand-in refuses anything its documentation does not allow.
#[test]
fn every_way_is_accepted_by_the_documented_rules() {
    let mut sent = 0;
    for (id, _) in FIRST {
        let (rig, _stand, play, plugin) = with(id);
        play.lock().unwrap().words = vec![service(id).words[3]];
        for model in manifest(id)["models"].as_array().unwrap() {
            for mode in model["modes"].as_array().unwrap() {
                let a = &mode["accepts"];
                let secs = |last: bool| match &mode["seconds"] {
                    Value::Array(l) => l[if last { l.len() - 1 } else { 0 }].clone(),
                    r => r[if last { "max" } else { "min" }].clone(),
                };
                for full in [false, true] {
                    let sizes = mode["sizes"].as_array().unwrap();
                    let some = if full { &sizes[sizes.len() - 1..] } else { &sizes[..] };
                    for size in some {
                        let mut r = request(&plugin, model["id"].as_str().unwrap());
                        r["target"]["mode"] = mode["id"].clone();
                        r["target"]["size"] = size.clone();
                        r["target"]["sound"] = json!(full);
                        r["seconds"] = secs(full);
                        r["avoid"] = json!(if full { "text, watermark" } else { "" });
                        for (k, name) in [("first_frame", "p01.png"), ("last_frame", "p02.png")] {
                            if a[k] == "required" || full && a[k] == "optional" {
                                r[k] = frame(name);
                            }
                        }
                        let most = if full { a["references"].as_u64().unwrap() } else { 0 };
                        r["references"] = (0..most.min(12)).map(|n| reference(&format!("ref-{n}"), &format!("p{:02}.png", n + 1))).collect();
                        let id = rig.go(&r);
                        let j = rig.ended(&id);
                        let wrong = &play.lock().unwrap().wrong;
                        assert!(wrong.is_empty(), "{plugin} {} {} {size}: {wrong:?}", model["id"], mode["id"]);
                        assert!(j["task_id"].is_string(), "{j}");
                        sent += 1;
                    }
                }
            }
        }
    }
    println!("{sent} requests accepted");
    assert!(sent > 150, "{sent}");
}

#[test]
fn a_clip_from_start_to_finish_at_every_service() {
    for (id, model) in FIRST {
        let (rig, stand, play, plugin) = with(id);
        let words = service(id).words;
        play.lock().unwrap().words = vec![words[0], words[1], words[2]];
        let j = rig.ended(&rig.go(&request(&plugin, model)));
        assert_eq!(j["state"], "finished", "{id}: {j}");
        assert_eq!(j["stand_in"], true);
        assert_eq!(j["made"]["stand_in"], true);
        assert_eq!(streams(j["file"].as_str().unwrap()), streams(fixtures().join("clip.mp4")), "{id}: the clip as it came");
        assert_eq!(j["made"]["task_id"], j["task_id"]);
        // Kling reports what it charged, in two parts. The others do not.
        let charged = if id == "kling" { json!("1.10") } else { Value::Null };
        assert_eq!(j["cost"]["charged"], charged, "{id}");
        assert_eq!(stand.seen().iter().filter(|r| r.method == "POST").count(), 1);
        let clips: Vec<_> = stand.seen().into_iter().filter(|r| r.path.starts_with("/files/")).collect();
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].query, "sign=a%20b", "a signed link is used as given");
        assert!(!clips[0].holds_key(), "{id}: a download never gets the key");
        // Events arrive on their own thread, a moment later.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !rig.events.lock().unwrap().iter().any(|e| e["job"]["state"] == "finished") && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let states: Vec<Value> = rig.events.lock().unwrap().iter().filter(|e| e["event"] == "job").map(|e| e["job"]["state"].clone()).collect();
        for s in ["queued", "sending", "waiting", "running", "downloading", "finished"] {
            assert!(states.contains(&json!(s)), "{id} never said {s}: {states:?}");
        }
    }
}

#[test]
fn documented_errors_are_explained_and_the_estimate_stays() {
    let mut other = Vec::new();
    for (id, model) in FIRST {
        for (name, status, body, kind) in (service(id).errors)() {
            let (rig, stand, play, plugin) = with(id);
            play.lock().unwrap().submit = vec![Resp::Json(status, body.clone())];
            let j = rig.ended(&rig.go(&request(&plugin, model)));
            if (&j["state"], &j["error"]["code"]) != (&json!("failed"), &json!(kind)) {
                other.push(format!("{id} {name}: {} {} {}", j["state"], j["error"], j["sends"]));
                continue;
            }
            assert!(j["error"]["message"].as_str().unwrap().ends_with('.'));
            assert!(!rig.said(&j["id"]).is_empty(), "{id} {name}: the service's own words are shown once");
            let posts = stand.seen().iter().filter(|r| r.method == "POST").count();
            assert_eq!((posts, &j["sends"]), (1, &json!(1)), "{id} {name}: nothing is sent twice");
            let estimate: f64 = j["cost"]["estimate"].as_str().unwrap().parse().unwrap();
            assert!((rig.counted() - estimate).abs() < 0.001 && j["offers"].as_array().unwrap().contains(&json!("cost")), "{id} {name}: {j}");
            let c = rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().find(|c| c["id"] == plugin.as_str()).unwrap().clone();
            assert_eq!(c["key"], if kind == "key_refused" { "refused" } else { "saved" });
        }
    }
    assert!(other.is_empty(), "{other:#?}");
}

#[test]
fn a_clip_that_fails_later_says_why_and_keeps_its_cost() {
    for (id, model) in FIRST {
        let (rig, _stand, play, plugin) = with(id);
        play.lock().unwrap().words = vec![service(id).words[3]];
        let j = rig.ended(&rig.go(&request(&plugin, model)));
        assert_eq!(j["state"], "failed");
        // Kling and Replicate give words but no code.
        assert_eq!(j["error"]["code"], if ["kling", "replicate"].contains(&id) { "failed" } else { "content" }, "{id}: {j}");
        assert!(!rig.said(&j["id"]).is_empty());
        assert!(rig.counted() > 0., "{id}");
    }
}

#[test]
fn an_expired_link_is_asked_for_again() {
    for (id, model) in FIRST {
        let (rig, stand, play, plugin) = with(id);
        play.lock().unwrap().links = vec![Resp::Raw(403, String::new(), b"<Error>Request has expired</Error>".to_vec()), Resp::Raw(404, String::new(), vec![])];
        let j = rig.ended(&rig.go(&request(&plugin, model)));
        assert_eq!(j["state"], "finished", "{id}: {j}");
        assert_eq!(stand.seen().iter().filter(|r| r.path.starts_with("/files/")).count(), 3);
        assert_eq!(stand.seen().iter().filter(|r| r.method == "POST").count(), 1, "never made again");
    }
}

#[test]
fn a_changed_answer_format_never_pays_twice() {
    for (id, model) in FIRST {
        // After a submit: a good answer without a task number may still have been accepted.
        let (rig, stand, play, plugin) = with(id);
        play.lock().unwrap().submit = vec![ok(json!({"code": 0, "result": {"job": "1"}}))];
        play.lock().unwrap().words = vec!["other"];
        let job = rig.go(&request(&plugin, model));
        if id == "kling" {
            // Kling can look the request up by Studio's own number.
            rig.until(&job, "a task number", |j| j["task_id"] == "task-1");
        } else {
            let j = rig.ended(&job);
            assert_eq!(j["state"], "unknown", "{id}: {j}");
            assert!(j["error"]["message"].as_str().unwrap().contains("before trying again"));
        }
        assert_eq!(stand.seen().iter().filter(|r| r.method == "POST").count(), 1);
        assert!(rig.counted() > 0., "it still counts");
    }
    // While following: the state moves to another name.
    let sent = Arc::new(Mutex::new(0));
    let n = sent.clone();
    let stand = Stand::new(move |r| {
        if r.method == "POST" {
            *n.lock().unwrap() += 1;
            return ok(json!({"id": "t-1"}));
        }
        ok(json!({"id": "t-1", "phase": "done"}))
    });
    let mut rig = Rig::new();
    let plugin = rig.ready(&pointed("runway", &stand.host));
    let j = rig.ended(&rig.go(&request(&plugin, "gen-4-5")));
    assert_eq!((&j["state"], &j["error"]["code"]), (&json!("unknown"), &json!("changed_answer")));
    assert_eq!(*sent.lock().unwrap(), 1);
    // A page instead of data.
    let stand = Stand::new(|_| Resp::Raw(200, "Content-Type: text/html\r\n".into(), b"<html>Welcome</html>".to_vec()));
    let mut rig = Rig::new();
    let plugin = rig.ready(&pointed("runway", &stand.host));
    assert_eq!(rig.ended(&rig.go(&request(&plugin, "gen-4-5")))["state"], "unknown");
}

fn b64(name: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    // FFmpeg adds a print size (pHYs: 9 bytes and 12 around them). Studio sends pictures without it.
    let mut b = std::fs::read(fixtures().join(name)).unwrap();
    let at = b.windows(4).position(|w| w == b"pHYs").unwrap() - 4;
    b.drain(at..at + 21);
    STANDARD.encode(b)
}

fn body(rig: &Rig, stand: &Stand, r: &Value) -> (String, Value) {
    let q = rig.quote(r);
    let id = rig.start(&q).map_err(|e| e.message).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    if !rig.ended(&id)["cost"]["unread"].is_null() {
        rig.enter(&json!(id), "1.10");
    }
    let post = stand.seen().into_iter().rev().find(|r| r.method == "POST").unwrap();
    let mut b = post.json();
    if b["options"]["external_task_id"] == id.as_str() {
        b["options"]["external_task_id"] = json!("CLIENT");
    }
    (post.path, b)
}

/// Written by hand from Kling's pages for 4.0: text, picture and reference video.
#[test]
fn kling_bodies_equal_its_documentation() {
    let (rig, stand, _play, plugin) = with("kling");
    let mut r = request(&plugin, "kling-4-0");
    r["target"]["mode"] = json!("text");
    r["seconds"] = json!(4.5);
    r["avoid"] = json!("text, watermark");
    assert_eq!(body(&rig, &stand, &r), ("/text-to-video/kling-4.0".into(), json!({
        "prompt": "A lamp turns on.\nAvoid: text, watermark",
        "settings": {"resolution": "1080p", "aspect_ratio": "16:9", "duration": 5}, "options": {"external_task_id": "CLIENT"}})));

    r["target"]["mode"] = json!("image");
    r["avoid"] = json!("");
    r["first_frame"] = frame("p01.png");
    r["last_frame"] = frame("p02.png");
    assert_eq!(body(&rig, &stand, &r), ("/image-to-video/kling-4.0".into(), json!({
        "contents": [{"type": "prompt", "text": "A lamp turns on."}, {"type": "first_frame", "url": b64("p01.png")}, {"type": "last_frame", "url": b64("p02.png")}],
        "settings": {"resolution": "1080p", "duration": 5}, "options": {"external_task_id": "CLIENT"}})));

    // Eleven references and no frames: ten are sent, and the eleventh is named.
    let mut r = request(&plugin, "kling-4-0");
    r["references"] = (1..=11).map(|n| reference(&format!("ref-{n}"), &format!("p{n:02}.png"))).collect();
    r["parts"] = json!([part("style", "Gouache."), part("character-mara", "Mara [[ref-1]]: silver hair. With [[ref-10]] and [[ref-11]].")]);
    let q = rig.quote(&r);
    assert_eq!((&q["mode"], &q["left_out"]), (&json!("omni"), &json!([{"id": "ref-11", "name": "ref-11"}])));
    assert_eq!(q["leaves"]["pictures"].as_array().unwrap().len(), 10);
    let (path, b) = body(&rig, &stand, &r);
    let mut contents = vec![json!({"type": "prompt", "text": "Gouache.\nMara @image_1: silver hair. With @image_10 and."})];
    contents.extend((1..=10).map(|n| json!({"type": "refer_image", "id": format!("image_{n}"), "url": b64(&format!("p{n:02}.png"))})));
    assert_eq!((path.as_str(), b), ("/omni-video/kling-4.0", json!({"contents": contents,
        "settings": {"resolution": "1080p", "aspect_ratio": "16:9", "duration": 5, "audio": "native"}, "options": {"external_task_id": "CLIENT"}})));

    // Sound is a choice on 3.0, and sent as a word.
    let mut r = request(&plugin, "kling-3-0");
    r["target"]["size"] = json!("720p");
    r["target"]["options"] = json!({"multi-shot": true});
    assert_eq!(body(&rig, &stand, &r).1["settings"], json!({"resolution": "720p", "aspect_ratio": "16:9", "duration": 5, "audio": "off", "multi_shot": true}));
}

/// Written by hand from each service's own example.
#[test]
fn other_bodies_equal_their_documentation() {
    let uri = |n: &str| format!("data:image/png;base64,{}", b64(n));
    let picture = |id: &str, model: &str, edit: &dyn Fn(&mut Value)| {
        let (rig, stand, _play, plugin) = with(id);
        let mut r = request(&plugin, model);
        r["first_frame"] = frame("p01.png");
        r["target"]["seed"] = json!(7);
        edit(&mut r);
        body(&rig, &stand, &r)
    };
    assert_eq!(picture("runway", "gen-4-5", &|_| ()), ("/v1/image_to_video".into(), json!({
        "model": "gen4.5", "promptText": "A lamp turns on.", "promptImage": [{"uri": uri("p01.png"), "position": "first"}], "ratio": "1280:720", "duration": 5, "seed": 7})));
    assert_eq!(picture("runway", "veo-3-1", &|r| { r["last_frame"] = frame("p02.png"); r["avoid"] = json!("text"); r["target"]["sound"] = json!(true) }), ("/v1/image_to_video".into(), json!({
        "model": "veo3.1", "promptText": "A lamp turns on.", "promptImage": [{"uri": uri("p01.png"), "position": "first"}, {"uri": uri("p02.png"), "position": "last"}],
        "ratio": "1920:1080", "duration": 6, "audio": true, "negativePrompt": "text", "seed": 7})));
    assert_eq!(picture("minimax", "h3", &|r| r["target"]["seed"] = Value::Null), ("/v2/video_generation".into(), json!({
        "model": "MiniMax-H3", "content": [{"type": "text", "text": "A lamp turns on."}, {"type": "image_url", "image_url": {"url": uri("p01.png")}, "role": "first_frame"}],
        "resolution": "768P", "duration": 5, "generate_audio": false})));
    assert_eq!(picture("seedance", "seedance-2-6", &|_| ()), ("/api/v3/contents/generations/tasks".into(), json!({
        "model": "dreamina-seedance-2-6-261215", "content": [{"type": "text", "text": "A lamp turns on."}, {"type": "image_url", "image_url": {"url": uri("p01.png")}, "role": "first_frame"}],
        "resolution": "1080p", "ratio": "adaptive", "duration": 5, "seed": 7, "generate_audio": false, "watermark": false})));
    assert_eq!(picture("luma", "ray-3-2", &|r| r["target"]["seed"] = Value::Null), ("/v1/generations".into(), json!({
        "model": "ray-3.2", "type": "video", "prompt": "A lamp turns on.", "video": {"resolution": "1080p", "duration": "5s", "start_frame": {"data": b64("p01.png"), "media_type": "image/png"}}})));
    assert_eq!(picture("replicate", "veo-3-1", &|_| ()), ("/v1/models/google/veo-3.1/predictions".into(), json!({
        "input": {"prompt": "A lamp turns on.", "aspect_ratio": "16:9", "duration": 6, "resolution": "1080p", "generate_audio": false, "seed": 7, "image": uri("p01.png")}})));
}

/// The key test uses each service's free read, and sends only the key.
#[test]
fn testing_a_key_makes_nothing() {
    for (id, _) in FIRST {
        let (rig, stand, _play, plugin) = with(id);
        let t = rig.yes("key-test", json!({"plugin": plugin}));
        assert_eq!((&t["ok"], &t["sent_to"]), (&json!(true), &json!(stand.host)), "{id}: {t}");
        let seen = stand.seen();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].method == "GET" && seen[0].body.is_empty());
        rig.yes("key-save", json!({"plugin": plugin, "key": "test-key-not-real-wrong"}));
        let t = rig.yes("key-test", json!({"plugin": plugin}));
        assert_eq!(t["ok"], false);
        assert!(t["message"].as_str().unwrap().contains("did not accept this key"), "{t}");
    }
}
