//! Written by an independent reviewer. Each test states what should happen, so a failing test
//! is a reproduced problem. Everything runs against the stand-in server on 127.0.0.1 with small
//! FFmpeg patterns. Nothing here was made by an AI model.
mod common;
use common::*;
use media_generate::{util::hash_file, Stories};
use media_generate_runner::{Caller, Engine};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn finished(e: &Engine, b: &Bench, shot: &str) -> (String, std::path::PathBuf) {
    let id = b.start(e, shot);
    let j = over(e, &id);
    assert_eq!(j["state"], "finished", "{j}");
    (id, j["file"].as_str().unwrap().into())
}

fn open(b: &Bench) -> Value {
    story("story-open", &b.root(), json!({})).unwrap()
}

fn mara(real: bool) -> Value {
    json!({"id": "mara", "kind": "character", "name": "Mara", "description": "A keeper", "wears": [], "references": [],
        "person": {"real": real, "subject": if real { json!("mara-example") } else { Value::Null } },
        "traits": [{"id": "hair", "text": "short silver hair", "locked": true}]})
}

/// Adds a small picture to the story and returns its file name there.
fn add_picture(b: &Bench) -> Value {
    let file = b.t.path().join("reference.png");
    picture(&file, 848, 480);
    story("reference-add", &b.root(), json!({"file": file, "people": "invented", "subjects": []})).unwrap()["file"].clone()
}

// ---- Clips that disappear ----

#[cfg(windows)]
#[test]
fn a_clip_survives_a_start_while_its_record_is_held_by_another_program() {
    use std::os::windows::fs::OpenOptionsExt;
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let (id, file) = finished(&e, &b, "a");
    drop(e);
    drop(b.engine());
    assert!(file.exists(), "control: an ordinary restart keeps it");
    let record = b.settings.data_dir.join("jobs").join(format!("{id}.json"));
    let held = fs::File::options().read(true).share_mode(0).open(&record).unwrap();
    drop(b.engine());
    drop(held);
    assert!(record.exists(), "the record itself is intact");
    assert!(file.exists(), "a finished clip was deleted because its record was busy for a moment");
}

#[test]
fn a_clip_is_not_deleted_for_a_version_that_does_not_exist() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let (id, file) = finished(&e, &b, "a");
    assert_eq!(e.call(Caller::Program, "job-discard", &json!({"job": id})).unwrap_err().code, "person_only", "control");
    let r = e.call(Caller::Program, "job-filed", &json!({"job": id, "version": "nope-v9"}));
    assert_eq!(open(&b)["versions"], json!([]));
    assert!(file.exists(), "the only copy was deleted, and no version holds it: {r:?}");
}

#[test]
fn another_file_under_the_same_job_does_not_replace_the_real_clip() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let (id, file) = finished(&e, &b, "a");
    let real = hash_file(&file).unwrap();
    // An assistant can read job IDs and add versions.
    assert_eq!(e.call(Caller::Assistant, "jobs", &json!({})).unwrap()["jobs"][0]["id"], id);
    let other = b.t.path().join("other.webm");
    webm(&other, 320, 240, 5);
    let made = json!({"by": "connection", "connection": "comfyui", "model": "wan-2-1-small", "stand_in": true});
    let add = json!({"folder": b.root(), "shot": "b", "file": other, "made": made, "inputs": {}, "people": "none", "subjects": [], "job": id});
    Stories::new().call(Caller::Assistant, "version-add", &add).unwrap();
    let r = e.call(Caller::Program, "collect", &json!({})).unwrap();
    let kept = file.exists() || open(&b)["versions"].as_array().unwrap().iter().any(|v| v["sha256"] == real.as_str());
    assert!(kept, "the real clip is gone, and shot b's file stands in for it: {r}");
}

#[test]
fn a_clip_is_not_filed_in_a_different_story_at_the_same_place() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let (id, _) = finished(&e, &b, "a");
    let old = open(&b)["story"].clone();
    fs::rename(b.root(), b.t.path().join("moved")).unwrap();
    story("story-create", &b.root(), json!({"title": "Another film", "rate": "24", "width": 1920, "height": 1080})).unwrap();
    b.change(|s| s["scenes"] = old["scenes"].clone());
    assert_ne!(open(&b)["story"]["id"], old["id"]);
    let r = e.call(Caller::Program, "collect", &json!({})).unwrap();
    assert_eq!(r["filed"], json!([]), "job {id} belongs to \"{}\", but went into \"{}\"", old["id"], open(&b)["story"]["id"]);
}

// ---- Files outside the story ----

/// Puts a hand-made version in the story, as a story folder from someone else could hold.
fn plant(b: &Bench, change: impl FnOnce(&mut Value)) {
    let clip = b.t.path().join("clip.webm");
    webm(&clip, 320, 240, 17);
    let made = json!({"by": "connection", "connection": "comfyui", "model": "wan-2-1-small", "stand_in": true});
    story("version-add", &b.root(), json!({"shot": "a", "file": clip, "made": made, "inputs": {}, "people": "none", "subjects": []})).unwrap();
    let file = b.root().join("versions/a-v1/version.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    change(&mut v);
    fs::write(&file, v.to_string()).unwrap();
}

#[test]
fn a_version_cannot_point_outside_its_folder() {
    let b = Bench::new(Comfy::closed_port());
    let outside = b.t.path().join("outside.webm");
    webm(&outside, 320, 240, 9);
    let hash = hash_file(&outside).unwrap();
    plant(&b, |v| {
        v["file"] = json!("../../../outside.webm");
        v["sha256"] = json!(hash);
    });
    let state = open(&b)["status"]["a"]["state"].clone();
    let list = story("edit-list", &b.root(), json!({})).unwrap();
    assert!(state != "ready" && list["clips"] == json!([]), "state {state}, and Edit is given {}", list["clips"]);
}

/// Only this computer is contacted: the share is on 127.0.0.1.
#[cfg(windows)]
#[test]
fn opening_a_story_never_follows_a_network_path() {
    let b = Bench::new(Comfy::closed_port());
    let outside = b.t.path().join("outside.webm");
    webm(&outside, 320, 240, 9);
    let hash = hash_file(&outside).unwrap();
    let share = format!("//127.0.0.1/{}", outside.to_str().unwrap().replace('\\', "/").replacen(':', "$", 1));
    if !Path::new(&share).is_file() {
        println!("SKIPPED: this computer's own share cannot be read here");
        return;
    }
    let refused = story("reference-add", &b.root(), json!({"file": share, "people": "none", "subjects": []})).unwrap_err();
    assert_eq!(refused.message, "Select a normal absolute local path", "control: network paths are refused elsewhere");
    plant(&b, |v| {
        v["file"] = Value::Null;
        v["path"] = json!(share);
        v["sha256"] = json!(hash);
    });
    let state = open(&b)["status"]["a"]["state"].clone();
    assert_ne!(state, "ready", "opening the story read {share} over the network");
}

#[test]
fn a_request_cannot_drop_the_permission_or_take_a_picture_from_anywhere() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    b.change(|s| {
        s["bible"] = json!([mara(true)]);
        s["scenes"][0]["shots"][0]["cast"] = json!([{"character": "mara", "wears": null}]);
    });
    let e = b.engine();
    let prepare = |r: &Value| e.call(Caller::Assistant, "request-prepare", &json!({"story_folder": b.root(), "requests": [r]})).unwrap()["quotes"][0].clone();
    let mut r = b.request("a");
    assert_eq!(prepare(&r)["refused"]["code"], "person", "control: a real person needs permission");
    r["people"] = json!([]);
    let dropped = prepare(&r);
    let private = b.t.path().join("not in the story.png");
    picture(&private, 848, 480);
    let mut r = b.request("p");
    r["first_frame"] = json!({"path": private, "sha256": hash_file(&private).unwrap(), "people": "none", "subjects": []});
    let elsewhere = prepare(&r);
    let mut sent = [0, 0];
    for (n, q) in [&dropped, &elsewhere].into_iter().enumerate() {
        if q["refused"].is_null() {
            let id = begin(&e, q).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
            over(&e, &id);
            sent[n] = if n == 0 { c.submits() } else { c.shared.lock().unwrap().uploads.len() };
        }
    }
    assert_eq!(sent, [0, 0], "jobs sent without the permission, and pictures from outside the story sent. The quote showed {} and {}", dropped["leaves"], elsewhere["leaves"]);
}

#[test]
fn a_photo_is_sent_without_its_camera_data() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let photo = b.t.path().join("photo.jpg");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=848x480", "-frames:v", "1", "-c:v", "mjpeg", "-pix_fmt", "yuvj420p"], &photo);
    // An Exif block with one text field, as a camera or phone writes it.
    let words = b"EXAMPLE-PLACE-AND-CAMERA\0";
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x0e\x01\x02\0".to_vec();
    exif.extend((words.len() as u32).to_le_bytes());
    exif.extend(26u32.to_le_bytes());
    exif.extend([0; 4]);
    exif.extend(words);
    let mut bytes = fs::read(&photo).unwrap();
    let mut block = vec![0xff, 0xe1];
    block.extend((exif.len() as u16 + 2).to_be_bytes());
    block.extend(exif);
    bytes.splice(2..2, block);
    fs::write(&photo, bytes).unwrap();
    // The ordinary way: add the photo to the story and start the shot from it.
    let added = story("reference-add", &b.root(), json!({"file": photo, "people": "none", "subjects": []})).unwrap()["file"].clone();
    b.change(|s| s["scenes"][0]["shots"][3]["start"] = json!({"from": "file", "file": added, "people": "none", "subjects": []}));
    let e = b.engine();
    let id = b.start(&e, "p");
    over(&e, &id);
    let s = c.shared.lock().unwrap();
    assert_eq!(s.uploads.len(), 1);
    assert!(!s.uploads[0].windows(13).any(|w| w == b"EXAMPLE-PLACE"), "the photo's Exif text was sent");
}

// ---- What a request silently leaves out ----

#[test]
fn a_picture_chosen_by_hand_is_sent_or_reported() {
    let b = Bench::new(Comfy::closed_port());
    let file = add_picture(&b);
    b.change(|s| {
        let mut m = mara(false);
        m["references"] = json!([{"id": "mara-front", "file": file, "people": "invented", "subjects": [], "main": true}]);
        s["bible"] = json!([m]);
        s["scenes"][0]["shots"][0]["cast"] = json!([{"character": "mara", "wears": null}]);
        s["scenes"][0]["shots"][0]["use_references"] = json!(["mara-front"]);
        // Shot b does not list Mara, but the person picked her picture for it.
        s["scenes"][0]["shots"][1]["use_references"] = json!(["mara-front"]);
    });
    assert_eq!(b.request("a")["references"][0]["id"], "mara-front", "control");
    let r = b.request("b");
    let q = b.prepare(&b.engine(), json!([r]))[0].clone();
    assert!(r["references"][0]["id"] == "mara-front" || !q["left_out"].as_array().unwrap().is_empty() || !q["warnings"].as_array().unwrap().is_empty(),
        "nothing says that the chosen picture is not used: references {}, left_out {}, warnings {}", r["references"], q["left_out"], q["warnings"]);
}

#[test]
fn a_mark_for_a_picture_that_is_not_sent_never_reaches_the_model() {
    let b = Bench::new(Comfy::closed_port());
    let file = add_picture(&b);
    b.change(|s| {
        let mut m = mara(false);
        m["references"] = json!([{"id": "mara-front", "file": file, "people": "invented", "subjects": [], "main": true}]);
        s["bible"] = json!([m]);
        s["scenes"][0]["shots"][0]["cast"] = json!([{"character": "mara", "wears": null}]);
    });
    let e = b.engine();
    let text = || b.prepare(&e, json!([b.request("a")]))[0]["leaves"]["text"].as_str().unwrap().to_owned();
    assert!(!text().contains("[["), "control: the automatic text loses its mark");
    let part = b.request("a")["parts"].as_array().unwrap().iter().find(|p| p["id"] == "character-mara").unwrap().clone();
    b.change(|s| {
        let words = format!("{} She smiles.", part["text"].as_str().unwrap());
        s["scenes"][0]["shots"][0]["edits"] = json!({"character-mara": {"text": words, "auto_sha256": part["auto_sha256"]}});
        s["scenes"][0]["shots"][0]["use_references"] = json!([]);
    });
    assert!(!text().contains("[["), "the prompt holds Studio's own mark: {}", text());
}

#[test]
fn asking_for_sound_that_will_not_be_made_is_reported() {
    let b = Bench::new(Comfy::closed_port());
    b.change(|s| s["scenes"][0]["shots"][0]["target"]["sound"] = json!(true));
    let r = b.request("a");
    assert_eq!(r["target"]["sound"], true);
    let q = b.prepare(&b.engine(), json!([r]))[0].clone();
    let said = format!("{} {} {}", q["warnings"], q["left_out"], q["refused"]).to_lowercase();
    assert!(said.contains("sound") || said.contains("silent"), "warnings {}, left_out {}, refused {}", q["warnings"], q["left_out"], q["refused"]);
}

// ---- The queue ----

#[test]
fn changing_the_port_does_not_lose_running_work() {
    let first = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let second = Comfy::new(good(), Tricks::default());
    let b = Bench::new(first.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "running");
    e.call(Caller::Person, "comfy-port", &json!({"port": second.port})).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let j = job(&e, &id);
    assert_eq!(first.shared.lock().unwrap().jobs.get(&id), Some(&"running"), "the first ComfyUI is still making it");
    assert_ne!(j["state"], "failed", "{}", j["error"]);
}

#[test]
fn a_cancel_after_changing_the_port_is_not_a_false_stop() {
    let first = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let second = Comfy::new(good(), Tricks::default());
    let b = Bench::new(first.port);
    let mut slow = b.settings.clone();
    // Time to press Cancel before the third look.
    slow.pace.check = Duration::from_millis(1000);
    let e = Engine::new(slow, |_| {}).unwrap();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "running");
    e.call(Caller::Person, "comfy-port", &json!({"port": second.port})).unwrap();
    let r = e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    let running = first.shared.lock().unwrap().jobs.get(&id) == Some(&"running");
    assert!(!(r["stopped"] == true && running), "it says \"{}\" while the first ComfyUI goes on", r["message"]);
}

#[test]
fn a_job_can_be_cancelled_after_comfyui_was_closed() {
    let c = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "running");
    drop(c);
    std::thread::sleep(Duration::from_millis(200));
    e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    // A closed port takes about two seconds to say so on Windows. This allows several looks.
    std::thread::sleep(Duration::from_secs(12));
    let j = job(&e, &id);
    assert_eq!(j["state"], "cancelled", "{}", j["words"]);
}

#[test]
fn a_long_comfyui_queue_does_not_stop_a_cancel() {
    let c = Comfy::new(good(), Tricks { hold: Some("pending"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "waiting");
    // ComfyUI lists the whole workflow of every waiting job. Long names stand in for that size.
    for n in 0..5 {
        c.shared.lock().unwrap().jobs.insert(format!("{n}{}", "x".repeat(1 << 20)), "pending");
    }
    let r = e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    assert_eq!((&r["stopped"], c.calls("POST /queue")), (&json!(true), 1), "{} {}", r["message"], r["job"]["words"]);
}

#[test]
fn nothing_is_sent_once_recording_has_begun() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let q = b.prepare(&e, json!([b.request("a")]))[0].clone();
    // ComfyUI is slow to answer the first question about this job.
    let slow = c.shared.lock().unwrap();
    begin(&e, &q).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    e.call(Caller::Program, "busy", &json!({"busy": true})).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    drop(slow);
    let clock = Instant::now();
    while c.submits() == 0 && clock.elapsed() < Duration::from_secs(12) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let list = e.call(Caller::Person, "jobs", &json!({})).unwrap();
    println!("submits {}, job: {} {}", c.submits(), list["jobs"][0]["state"], list["jobs"][0]["words"]);
    assert_eq!(c.submits(), 0, "a new job was sent to the graphics card after recording began");
}

#[test]
fn local_jobs_stay_visible_when_the_online_part_is_broken() {
    let c = Comfy::new(good(), Tricks::default());
    let mut b = Bench::new(c.port);
    b.settings.models = Some(vec![b.t.path().join("missing.exe").to_str().unwrap().into()]);
    let e = b.engine();
    let q = e.call(Caller::Person, "request-prepare", &json!({"story_folder": b.root(), "requests": [b.request("a")]})).unwrap()["quotes"][0].clone();
    let id = begin(&e, &q).unwrap()["jobs"][0]["id"].clone();
    let r = e.call(Caller::Person, "jobs", &json!({}));
    let seen = r.as_ref().is_ok_and(|r| r["jobs"].as_array().unwrap().iter().any(|j| j["id"] == id));
    let connections = e.call(Caller::Person, "connections", &json!({}));
    assert!(seen && connections.is_ok(), "jobs: {:?}; connections: {:?}", r.err().map(|e| e.message), connections.err().map(|e| e.message));
}

#[test]
fn studio_can_close_while_a_long_wrong_result_is_checked() {
    // One second repeated 1,500 times without encoding it again. Its header already gives a wrong size.
    let t = tempfile::tempdir().unwrap();
    let (one, long) = (t.path().join("one.mp4"), t.path().join("long.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30", "-frames:v", "30", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"], &one);
    ffmpeg(&["-stream_loop", "1499", "-i", one.to_str().unwrap(), "-c", "copy"], &long);
    let c = Comfy::new(fs::read(&long).unwrap(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "downloading");
    std::thread::sleep(Duration::from_secs(4));
    let still = job(&e, &id)["state"].clone();
    let clock = Instant::now();
    drop(e);
    let took = clock.elapsed();
    assert!(took < Duration::from_secs(10), "closing took {:.0} seconds (state before: {still}, {} MB)", took.as_secs_f64(), fs::metadata(&long).unwrap().len() >> 20);
}

#[test]
fn one_odd_record_does_not_stop_studio() {
    let b = Bench::new(Comfy::closed_port());
    drop(b.engine());
    fs::write(b.settings.data_dir.join("jobs/odd.json"), "[]").unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(b.engine())));
    assert!(r.is_ok(), "the program crashed at start");
}

#[test]
fn check_does_not_say_comfyui_is_stopped_when_it_only_uses_another_port() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(Comfy::closed_port());
    let folder = b.t.path().join("ComfyUI");
    fs::create_dir_all(folder.join("models/vae")).unwrap();
    let e = b.engine();
    let check = |port: u16| e.call(Caller::Person, "check", &json!({"folder": folder, "port": port})).unwrap();
    assert_eq!(check(c.port)["comfyui"]["state"], "running", "control: it is running");
    let lines = check(b.settings.port)["lines"].to_string();
    assert!(!lines.contains("but it is not running. Start it"), "{lines}");
}
