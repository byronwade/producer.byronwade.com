use crate::rig::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const OURS: &str = "producer-";

#[derive(Default)]
struct Comfy {
    /// Our prompt ID, once it is in line.
    ours: Option<String>,
    prompt: Value,
    state: &'static str,
    interrupted: Vec<Value>,
    deleted: Vec<Value>,
    api_node: bool,
    no_node: bool,
}

/// Answers as ComfyUI's own server does. Someone else's job is always in line too.
fn server(c: Arc<Mutex<Comfy>>) -> Stand {
    Stand::new(move |r| {
        let mut c = c.lock().unwrap();
        let ours = c.ours.clone().unwrap_or_default();
        match (r.method.as_str(), r.path.as_str()) {
            ("GET", "/system_stats") => ok(json!({"system": {"os": "stand-in", "comfyui_version": "0.0-stand-in"}, "devices": []})),
            ("GET", "/object_info") => {
                let mut v = json!({});
                for n in ["CLIPTextEncode", "KSampler", "LatentVideo", "LoadImage", "SaveVideo"] {
                    v[n] = json!({"input": {"required": {}}, "api_node": false});
                }
                v["LoadModel"] = json!({"input": {"required": {"name": [["example-video-model.safetensors"], {}]}}});
                if c.api_node { v["KSampler"]["api_node"] = json!(true) }
                if c.no_node { v.as_object_mut().unwrap().remove("SaveVideo"); }
                ok(v)
            }
            ("POST", "/upload/image") => {
                assert!(r.header("content-type").unwrap().starts_with("multipart/form-data; boundary="));
                let text = String::from_utf8_lossy(&r.body);
                let name = text.split("filename=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
                assert!(name.starts_with(OURS));
                ok(json!({"name": name, "subfolder": "", "type": "input"}))
            }
            ("POST", "/prompt") => {
                let b = r.json();
                c.ours = Some(b["prompt_id"].as_str().unwrap().into());
                c.prompt = b["prompt"].clone();
                ok(json!({"prompt_id": b["prompt_id"], "number": 2, "node_errors": {}}))
            }
            ("POST", "/queue") => {
                c.deleted.push(r.json());
                c.state = "deleted";
                Resp::Raw(200, String::new(), vec![])
            }
            ("POST", "/interrupt") => {
                c.interrupted.push(r.json());
                c.state = "interrupted";
                Resp::Raw(200, String::new(), vec![])
            }
            ("GET", "/queue") => {
                let (other, mine) = (json!([0, "someone-else", {}, {}, []]), json!([1, ours, {}, {}, []]));
                ok(match c.state {
                    "pending" => json!({"queue_running": [other], "queue_pending": [mine]}),
                    "running" => json!({"queue_running": [mine], "queue_pending": [other]}),
                    _ => json!({"queue_running": [other], "queue_pending": []}),
                })
            }
            ("GET", p) if p.starts_with("/history/") => ok(match c.state {
                "done" => json!({ours.clone(): {"outputs": {"9": {"images": [{"filename": "a b.mp4", "subfolder": "video", "type": "output"}], "animated": [true]}}, "status": {"status_str": "success", "completed": true, "messages": []}}}),
                "interrupted" => json!({ours.clone(): {"outputs": {}, "status": {"status_str": "error", "completed": false, "messages": [["execution_interrupted", {}]]}}}),
                "error" => json!({ours.clone(): {"outputs": {}, "status": {"status_str": "error", "completed": false, "messages": [["execution_error", {"exception_message": "Out of memory"}]]}}}),
                _ => json!({}),
            }),
            ("GET", "/view") => {
                assert_eq!(r.query, "filename=a%20b.mp4&subfolder=video&type=output");
                Resp::Raw(200, String::new(), clip())
            }
            _ => Resp::Json(404, json!({})),
        }
    })
}

fn start(state: &'static str) -> (Rig, Stand, Arc<Mutex<Comfy>>, Value) {
    let c = Arc::new(Mutex::new(Comfy { state, ..Comfy::default() }));
    let stand = server(c.clone());
    let rig = Rig::new();
    let plugin = json!({
        "format": "producer.plugin/1", "id": "my-comfy", "version": "1.0.0", "type": "comfyui", "name": "My ComfyUI", "maker": "Test", "about": "A workflow for tests.",
        "links": {"docs": null, "get_key": null, "terms": null, "privacy": null}, "unconfirmed": [],
        "models": [{"id": "example", "name": "Example model", "license": {"name": "Example", "url": "https://example.com/license", "commercial": "check"}, "prices": [], "modes": [{
            "id": "video", "name": "Picture to video", "makes": "video", "accepts": {"first_frame": "required", "last_frame": "no", "references": 0},
            "prompt_max": 4000, "seconds": {"min": 1, "max": 5, "step": 1}, "sizes": ["480p"], "aspects": ["16:9", "9:16"], "sound": "never", "seed": true, "options": [],
            "pictures": {"send_as": "upload", "types": ["png"], "max_mb": 50, "min_side": 64, "aspect_min": 0.25, "aspect_max": 4, "max_total": 1},
            "workflow": {"file": "video.json", "output": "9", "set": [
                {"node": "6", "input": "text", "value": "prompt"}, {"node": "3", "input": "seed", "value": "seed"}, {"node": "12", "input": "width", "value": "width"},
                {"node": "12", "input": "height", "value": "height"}, {"node": "12", "input": "length", "value": "frames", "fps": 16, "multiple": 4, "plus": 1},
                {"node": "15", "input": "image", "value": "first_frame"}]},
            "needs_files": ["example-video-model.safetensors"]}]}]
    });
    let flow = json!({
        "1": {"class_type": "LoadModel", "inputs": {"name": "example-video-model.safetensors"}}, "3": {"class_type": "KSampler", "inputs": {"seed": 0, "steps": 4}},
        "6": {"class_type": "CLIPTextEncode", "inputs": {"text": ""}}, "12": {"class_type": "LatentVideo", "inputs": {"width": 0, "height": 0, "length": 0}},
        "15": {"class_type": "LoadImage", "inputs": {"image": ""}}, "9": {"class_type": "SaveVideo", "inputs": {"video": ["3", 0]}}
    });
    let folder = rig.write_plugin("my-comfy", &plugin);
    std::fs::write(folder.join("video.json"), flow.to_string()).unwrap();
    let seen = rig.yes("plugin-inspect", json!({"folder": folder}));
    rig.yes("plugin-install", json!({"folder": folder, "digest": seen["digest"]}));
    let port: u16 = stand.host.rsplit(':').next().unwrap().parse().unwrap();
    assert_eq!(rig.yes("comfy-port", json!({"port": port})), json!({"state": "ready", "version": "0.0-stand-in"}));
    let mut r = request("my-comfy", "example");
    r["seconds"] = json!(3);
    r["target"]["seed"] = json!(7);
    r["first_frame"] = frame("p01.png");
    (rig, stand, c, r)
}

fn go(rig: &Rig, r: &Value) -> String {
    let q = rig.quote(r);
    assert_eq!((&q["refused"], &q["online"]), (&Value::Null, &json!(false)), "{q}");
    rig.yes("request-start", json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": null}))["jobs"][0]["id"].as_str().unwrap().into()
}

#[test]
fn a_local_run_from_start_to_finish() {
    let (rig, _stand, c, r) = start("running");
    rig.models.as_ref().unwrap().hold_local(true);
    let id = go(&rig, &r);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(rig.job(&id)["state"], "queued", "it waits while Studio records");
    rig.models.as_ref().unwrap().hold_local(false);
    rig.state(&id, "running");
    c.lock().unwrap().state = "done";
    let j = rig.ended(&id);
    assert_eq!(j["state"], "finished", "{j}");
    assert_eq!(std::fs::read(j["file"].as_str().unwrap()).unwrap(), clip());
    let p = c.lock().unwrap().prompt.clone();
    assert_eq!((&p["6"]["inputs"]["text"], &p["3"]["inputs"]), (&json!("A lamp turns on."), &json!({"seed": 7, "steps": 4})));
    // 480 x 16 / 9 is 853.3, and the nearest multiple of 16 is 848. 3 seconds at 16 fps is 48, and the next 4k + 1 is 49.
    assert_eq!(p["12"]["inputs"], json!({"width": 848, "height": 480, "length": 49}));
    assert!(p["15"]["inputs"]["image"].as_str().unwrap().starts_with(OURS));
}

/// One at a time, and none passes another that was started before it.
#[test]
fn clips_on_this_computer_are_made_in_the_order_in_which_they_were_started() {
    let (rig, stand, _c, r) = start("done");
    rig.models.as_ref().unwrap().hold_local(true);
    let ids: Vec<String> = (0..6)
        .map(|n| {
            let mut one = r.clone();
            one["shot"] = json!(format!("s{n}-a"));
            go(&rig, &one)
        })
        .collect();
    rig.models.as_ref().unwrap().hold_local(false);
    ids.iter().for_each(|id| assert_eq!(rig.ended(id)["state"], "finished"));
    let sent: Vec<Value> = stand.log.lock().unwrap().iter().filter(|r| r.path == "/prompt").map(|r| r.json()["prompt_id"].clone()).collect();
    assert_eq!(sent, ids);
}

#[test]
fn cancelling_stops_only_our_own_work() {
    let (rig, _stand, c, r) = start("running");
    let id = go(&rig, &r);
    rig.state(&id, "running");
    rig.yes("job-cancel", json!({"job": id}));
    assert_eq!(rig.ended(&id)["state"], "cancelled");
    assert_eq!(c.lock().unwrap().interrupted, [json!({"prompt_id": id})]);
    // Waiting behind someone else: taken out of the line, and nothing is interrupted.
    let (rig, _stand, c, r) = start("pending");
    let id = go(&rig, &r);
    rig.state(&id, "waiting");
    assert_eq!(rig.yes("job-cancel", json!({"job": id}))["stopped"], true);
    let c = c.lock().unwrap();
    assert_eq!((&c.deleted, c.interrupted.len()), (&vec![json!({"delete": [id]})], 0));
}

#[test]
fn what_cannot_run_is_named() {
    let (mut rig, stand, c, r) = start("running");
    let why = |rig: &Rig| rig.quote(&r)["refused"].clone();
    c.lock().unwrap().api_node = true;
    assert_eq!(why(&rig)["code"], "api_node");
    assert!(why(&rig)["message"].as_str().unwrap().contains("KSampler"));
    (c.lock().unwrap().api_node, c.lock().unwrap().no_node) = (false, true);
    assert!(why(&rig)["message"].as_str().unwrap().contains("SaveVideo"));
    c.lock().unwrap().no_node = false;
    assert_eq!(why(&rig), Value::Null, "the control");
    assert_eq!(stand.count("POST", "/prompt"), 0);
    // A failure says what ComfyUI said.
    let id = go(&rig, &r);
    c.lock().unwrap().state = "error";
    let j = rig.ended(&id);
    assert_eq!((&j["state"], rig.said(&j["id"])), (&json!("failed"), vec!["Out of memory".to_owned()]));
    // A restart picks the work up again, and does not queue it twice.
    c.lock().unwrap().state = "running";
    let id = go(&rig, &r);
    rig.state(&id, "running");
    rig.reopen();
    c.lock().unwrap().state = "done";
    assert_eq!(rig.ended(&id)["state"], "finished");
    assert_eq!(stand.count("POST", "/prompt"), 2);
    // Not running at all.
    assert_eq!(rig.no("comfy-port", json!({"port": 0})).0, "bad_port");
    rig.yes("comfy-port", json!({"port": 9}));
    assert!(why(&rig)["message"].as_str().unwrap().contains("not running"));
}
