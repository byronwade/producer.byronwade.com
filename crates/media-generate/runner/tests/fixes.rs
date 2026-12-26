//! More checks for the problems in review.rs, against the stand-in server on 127.0.0.1 and small
//! FFmpeg patterns. Nothing here was made by an AI model.
mod common;
use common::*;
use media_generate_runner::Caller;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

const ONE_CLIP: &str = "a-v1";

fn versions(b: &Bench) -> Vec<Value> {
    story("story-open", &b.root(), json!({})).unwrap()["versions"].as_array().unwrap().clone()
}

fn finished(b: &Bench, e: &media_generate_runner::Engine, shot: &str) -> (String, std::path::PathBuf) {
    let id = b.start(e, shot);
    let j = over(e, &id);
    assert_eq!(j["state"], "finished", "{j}");
    (id, j["file"].as_str().unwrap().into())
}

fn stand_in_models(b: &mut Bench, trick: &str) {
    let state = b.t.path().join("models.json");
    fs::write(&state, json!({"trick": trick, "connections": [], "limits": {}, "jobs": []}).to_string()).unwrap();
    let program = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join(format!("examples/stand_in_models{}", std::env::consts::EXE_SUFFIX));
    b.settings.models = Some(vec![program.to_str().unwrap().into(), state.to_str().unwrap().into()]);
    // This wait includes the start of the program, which took up to half a second on a busy PC.
    b.settings.models_wait = Duration::from_secs(5);
}

#[test]
fn a_clip_is_let_go_only_for_the_version_that_holds_it() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let (id, file) = finished(&b, &e, "a");
    let j = job(&e, &id);
    let filed = |v: &str| e.call(Caller::Program, "job-filed", &json!({"job": id, "version": v}));
    let add = |shot: &str, job: &str| {
        let args = json!({"shot": shot, "file": file, "made": j["made"], "inputs": j["inputs"], "people": j["people"], "subjects": [], "job": job});
        story("version-add", &b.root(), args).unwrap()["version"]["id"].as_str().unwrap().to_owned()
    };
    // The same bytes, but of another shot and of another job.
    assert_eq!((add("b", &id).as_str(), add("a", "another-job").as_str()), ("b-v1", ONE_CLIP));
    for wrong in ["b-v1", ONE_CLIP] {
        assert_eq!(filed(wrong).unwrap_err().code, "no_version", "{wrong}");
    }
    assert_eq!(add("a", &id), "a-v2");
    let copy = b.root().join("versions/a-v2/clip.webm");
    let whole = fs::read(&copy).unwrap();
    fs::write(&copy, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(filed("a-v2").unwrap_err().code, "no_version", "the story's copy is broken");
    assert!(file.exists());
    fs::write(&copy, whole).unwrap();
    assert_eq!(filed("a-v2").unwrap()["job"]["version"], "a-v2");
    assert!(!file.exists());
    assert!(filed("a-v2").is_ok(), "saying it twice is fine");
    assert_eq!(filed(ONE_CLIP).unwrap_err().code, "already_filed");
}

#[cfg(windows)]
#[test]
fn a_held_record_comes_back_by_itself() {
    use std::os::windows::fs::OpenOptionsExt;
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let (id, file) = finished(&b, &e, "a");
    drop(e);
    let held = fs::File::options().read(true).share_mode(0).open(b.settings.data_dir.join("jobs").join(format!("{id}.json"))).unwrap();
    let e = b.engine();
    assert_eq!(e.call(Caller::Person, "jobs", &json!({})).unwrap()["jobs"], json!([]));
    drop(held);
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(job(&e, &id)["state"], "finished");
    assert_eq!(e.call(Caller::Program, "collect", &json!({})).unwrap()["filed"][0]["version"], ONE_CLIP);
    assert!(!file.exists());
}

#[test]
fn a_silent_online_part_does_not_stop_local_work() {
    let c = Comfy::new(good(), Tricks::default());
    let mut b = Bench::new(c.port);
    stand_in_models(&mut b, "silent");
    let e = b.engine();
    let mut online = b.request("b");
    online["target"] = json!({"connection": "stand-in-video", "model": "pattern", "mode": null, "size": "480p", "sound": true, "seed": null, "options": {}});
    let q = b.prepare(&e, json!([online, online, b.request("a"), online]));
    let code = |n: usize| q[n]["refused"]["code"].as_str().unwrap_or("none");
    assert_eq!([code(0), code(1), code(2), code(3)], ["online_unavailable", "online_unavailable", "none", "online_unavailable"], "{q}");
    let asked = fs::read_to_string(b.t.path().join("models.json.calls")).unwrap();
    assert_eq!(asked.lines().count(), 1, "one wait for all of them, not one each: {asked}");
    let id = begin(&e, &q[2]).unwrap()["jobs"][0]["id"].clone();
    let r = e.call(Caller::Person, "jobs", &json!({})).unwrap();
    assert_eq!((&r["jobs"][0]["id"], &r["online"]["state"]), (&id, &json!("not_answering")), "{r}");
    let e = e.call(Caller::Person, "connections", &json!({})).unwrap_err();
    assert_eq!((e.code, &e.details["connections"][0]["id"]), ("online_unavailable", &json!("comfyui")));
}

#[test]
fn a_photo_taken_sideways_is_sent_upright() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let photo = b.t.path().join("photo.jpg");
    // The left half is black. Turned a quarter clockwise, as orientation 6 asks, the top half is.
    ffmpeg(&["-f", "lavfi", "-i", "color=white:s=640x480,drawbox=w=320:h=480:color=black:t=fill", "-frames:v", "1", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p"], &photo);
    let mut bytes = fs::read(&photo).unwrap();
    let mut block = b"\xff\xe1\x00\x22Exif\0\0MM\x00\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    block.extend([6, 0, 0, 0, 0, 0, 0]);
    bytes.splice(2..2, block);
    fs::write(&photo, bytes).unwrap();
    let added = story("reference-add", &b.root(), json!({"file": photo, "people": "none", "subjects": []})).unwrap()["file"].clone();
    b.change(|s| s["scenes"][0]["shots"][3]["start"] = json!({"from": "file", "file": added, "people": "none", "subjects": []}));
    let e = b.engine();
    let id = b.start(&e, "p");
    over(&e, &id);
    let body = c.shared.lock().unwrap().uploads[0].clone();
    let at = body.windows(8).position(|w| w == b"\x89PNG\r\n\x1a\n").unwrap();
    let png = b.t.path().join("sent.png");
    fs::write(&png, &body[at..]).unwrap();
    let raw = b.t.path().join("sent.raw");
    ffmpeg(&["-i", png.to_str().unwrap(), "-pix_fmt", "gray", "-f", "rawvideo"], &raw);
    let (w, h) = (u32::from_be_bytes(body[at + 16..at + 20].try_into().unwrap()) as usize, u32::from_be_bytes(body[at + 20..at + 24].try_into().unwrap()) as usize);
    let raw = fs::read(raw).unwrap();
    assert_eq!((w, h), (480, 640));
    assert!(raw[w * 100 + 240] < 60 && raw[w * 540 + 240] > 200, "top {}, bottom {}", raw[w * 100 + 240], raw[w * 540 + 240]);
}

#[test]
fn work_at_a_closed_old_port_does_not_hold_up_the_rest() {
    let first = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let second = Comfy::new(good(), Tricks::default());
    let b = Bench::new(first.port);
    let e = b.engine();
    let old = b.start(&e, "a");
    until(&e, &old, |j| j["state"] == "running");
    e.call(Caller::Person, "comfy-port", &json!({"port": second.port})).unwrap();
    let new = b.start(&e, "b");
    drop(first);
    assert_eq!(over(&e, &new)["state"], "finished");
    assert_eq!((&job(&e, &old)["state"], second.submits()), (&json!("failed"), 1));
}

#[test]
fn recording_that_begins_in_the_middle_of_the_checks_stops_the_job() {
    let c = Comfy::new(good(), Tricks::default());
    let mut b = Bench::new(c.port);
    b.settings.pace.call = Duration::from_secs(10);
    let e = b.engine();
    b.start(&e, "a");
    // Holding the lock stops the stand-in's next answer, so the job stays inside its checks.
    let held = loop {
        let s = c.shared.lock().unwrap();
        if s.calls.iter().any(|c| c.starts_with("GET /object_info")) {
            break s;
        }
        drop(s);
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(held.submitted.len(), 0, "control: caught before it was sent");
    e.call(Caller::Program, "busy", &json!({"busy": true})).unwrap();
    drop(held);
    std::thread::sleep(Duration::from_secs(3));
    let list = e.call(Caller::Person, "jobs", &json!({})).unwrap();
    assert_eq!((c.submits(), &list["jobs"][0]["state"]), (0, &json!("queued")));
    e.call(Caller::Program, "busy", &json!({"busy": false})).unwrap();
    let id = list["jobs"][0]["id"].as_str().unwrap();
    assert_eq!((&over(&e, id)["state"], c.submits()), (&json!("finished"), 1));
}

/// All of these are asked for within a second or two, so the time alone does not say which one is first.
#[test]
fn clips_are_made_in_the_order_in_which_they_were_asked_for() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let ids = |list: &Value, key: &str| -> Vec<String> { list.as_array().unwrap().iter().map(|j| j[key].as_str().unwrap().to_owned()).collect() };
    let listed = |e: &media_generate_runner::Engine| ids(&e.call(Caller::Person, "jobs", &json!({})).unwrap()["jobs"], "id");
    e.call(Caller::Program, "busy", &json!({"busy": true})).unwrap();
    let mut asked = Vec::new();
    for shots in [["a", "b", "c", "a"], ["c", "a", "b", "b"]] {
        let quotes = b.prepare(&e, shots.iter().map(|s| b.request(s)).collect());
        let quotes: Vec<Value> = quotes.as_array().unwrap().iter().map(|q| json!({"id": q["id"], "digest": q["digest"]})).collect();
        asked.extend(ids(&e.call(Caller::Person, "request-start", &json!({"quotes": quotes, "approve": null})).unwrap()["jobs"], "id"));
    }
    assert_eq!(listed(&e), asked);
    drop(e);
    // A record from before jobs had a number was made before all that have one.
    let old = asked.pop().unwrap();
    let file = b.settings.data_dir.join("jobs").join(format!("{old}.json"));
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    v["own"]["order"] = Value::Null;
    v["own"]["queued"] = json!(1_700_000_000);
    v["job"]["started"] = json!("2023-11-14T22:13:20Z");
    fs::write(&file, v.to_string()).unwrap();
    asked.insert(0, old);
    let e = b.engine();
    asked.push(b.start(&e, "c"));
    assert_eq!(listed(&e), asked, "after a restart");
    for id in &asked {
        assert_eq!(over(&e, id)["state"], "finished");
    }
    assert_eq!(ids(&json!(c.shared.lock().unwrap().submitted), "prompt_id"), asked);
    let filed = e.call(Caller::Program, "collect", &json!({})).unwrap();
    assert_eq!(ids(&filed["filed"], "job"), asked, "their versions are in this order too: {filed}");
}

#[test]
fn a_queue_too_long_to_read_still_gets_the_cancel() {
    let c = Comfy::new(good(), Tricks { hold: Some("pending"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "waiting");
    let names: Vec<String> = (0..65).map(|n| format!("{n}{}", "x".repeat(1 << 20))).collect();
    c.shared.lock().unwrap().jobs.extend(names.iter().map(|n| (n.clone(), "pending")));
    let r = e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    println!("while too long: {}", r["message"]);
    until(&e, &id, |_| c.calls("POST /queue") > 0);
    assert_ne!(job(&e, &id)["state"], "cancelled", "nobody has seen it stop yet");
    c.shared.lock().unwrap().jobs.retain(|k, _| !names.contains(k));
    assert_eq!((&over(&e, &id)["state"], c.calls("POST /interrupt")), (&json!("cancelled"), 0));
}

#[test]
fn a_request_may_change_its_model_but_nothing_the_story_says() {
    let b = Bench::new(Comfy::closed_port());
    let clip = b.t.path().join("clip.webm");
    webm(&clip, 848, 480, 17);
    let made = json!({"by": "connection", "connection": "comfyui", "model": "wan-2-1-picture", "stand_in": true});
    story("version-add", &b.root(), json!({"shot": "p", "file": clip, "made": made, "inputs": {}, "people": "none", "subjects": []})).unwrap();
    let e = b.engine();
    let ask = |r: &Value| b.prepare(&e, json!([r]))[0]["refused"]["code"].clone();
    let mut r = b.request("a");
    r["target"]["seed"] = json!(99);
    r["revision"] = json!(1);
    assert_eq!(ask(&r), Value::Null);
    r["realistic"] = json!(true);
    assert_eq!(ask(&r), "changed");

    let more = story("extend-request", &b.root(), json!({"shot": "p", "version": "p-v1", "seconds": 1, "text": "The lantern goes out"})).unwrap()["requests"][0].clone();
    assert_eq!(ask(&more), Value::Null);
    let mut other = more.clone();
    let elsewhere = b.t.path().join("elsewhere.png");
    fs::copy(Path::new(more["first_frame"]["path"].as_str().unwrap()), &elsewhere).unwrap();
    other["first_frame"]["path"] = json!(elsewhere);
    assert_eq!(ask(&other), "changed", "the same picture, but not the story's own file");

    // The story moved on after the quote was shown.
    let q = b.prepare(&e, json!([b.request("a")]))[0].clone();
    b.change(|s| s["scenes"][0]["shots"][0]["description"] = json!("A lantern breaks"));
    assert_eq!(begin(&e, &q).unwrap_err().code, "changed");
    assert_eq!(versions(&b).len(), 1);
}
