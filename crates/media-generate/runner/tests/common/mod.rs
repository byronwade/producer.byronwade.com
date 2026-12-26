//! A stand-in ComfyUI on 127.0.0.1 and small FFmpeg patterns. Nothing here was made by an AI model.
#![allow(dead_code)]
use media_generate_runner::{Caller, Engine, Pace, Problem, Settings};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

pub fn ffmpeg(args: &[&str], out: &Path) {
    let done = Command::new("ffmpeg").args(["-hide_banner", "-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(out).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

const LABEL: &str = "drawtext=fontfile=C\\\\:/Windows/Fonts/arial.ttf:text=STAND-IN:x=2:y=2:fontsize=14:fontcolor=white:box=1:boxcolor=black";

pub fn webm(out: &Path, width: u32, height: u32, frames: u32) {
    let source = format!("testsrc=s={width}x{height}:r=16,{LABEL}");
    ffmpeg(&["-f", "lavfi", "-i", &source, "-frames:v", &frames.to_string(), "-c:v", "libvpx-vp9", "-crf", "50", "-b:v", "0", "-deadline", "realtime", "-cpu-used", "8"], out);
}

pub fn picture(out: &Path, width: u32, height: u32) {
    ffmpeg(&["-f", "lavfi", "-i", &format!("testsrc=s={width}x{height},{LABEL}"), "-frames:v", "1"], out);
}

/// How the stand-in misbehaves.
#[derive(Default, Clone)]
pub struct Tricks {
    /// Do the work asked for, then close without a reply.
    pub lose_submit: bool,
    /// Do the work asked for, then never answer.
    pub hang_submit: bool,
    /// Close without a reply and never keep the work.
    pub drop_submit: bool,
    pub submit_status: Option<u16>,
    /// Stay pending or running for ever.
    pub hold: Option<&'static str>,
    pub error: bool,
    pub no_output: bool,
    pub bad_name: bool,
    /// The first downloads break halfway.
    pub break_downloads: u32,
    pub false_length: bool,
    pub endless: bool,
    pub drip: bool,
    pub chunked: bool,
    pub api_node: bool,
    pub without_node: Option<&'static str>,
    pub without_file: Option<&'static str>,
    pub html: bool,
}

#[derive(Default)]
pub struct Shared {
    pub tricks: Tricks,
    pub result: Vec<u8>,
    pub jobs: BTreeMap<String, &'static str>,
    pub submitted: Vec<Value>,
    pub calls: Vec<String>,
    pub uploads: Vec<Vec<u8>>,
}

pub struct Comfy {
    pub port: u16,
    pub shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Comfy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

impl Comfy {
    pub fn new(result: Vec<u8>, tricks: Tricks) -> Comfy {
        Self::on(0, result, tricks)
    }

    pub fn on(port: u16, result: Vec<u8>, tricks: Tricks) -> Comfy {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Mutex::new(Shared { tricks, result, ..Default::default() }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, end) = (shared.clone(), stop.clone());
        std::thread::spawn(move || {
            for c in listener.incoming().flatten() {
                if end.load(Ordering::Relaxed) {
                    return;
                }
                let (s, end) = (s.clone(), end.clone());
                std::thread::spawn(move || answer(c, &s, &end));
            }
        });
        Comfy { port, shared, stop }
    }

    /// A port where nothing answers.
    pub fn closed_port() -> u16 {
        TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
    }

    pub fn submits(&self) -> usize {
        self.shared.lock().unwrap().submitted.len()
    }

    pub fn calls(&self, start: &str) -> usize {
        self.shared.lock().unwrap().calls.iter().filter(|c| c.starts_with(start)).count()
    }

    pub fn trick(&self, f: impl FnOnce(&mut Tricks)) {
        f(&mut self.shared.lock().unwrap().tricks)
    }
}

fn read(c: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let (mut all, mut block) = (Vec::new(), [0; 65536]);
    let head = loop {
        let n = c.read(&mut block).ok().filter(|n| *n > 0)?;
        all.extend_from_slice(&block[..n]);
        if let Some(i) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
    };
    let text = String::from_utf8_lossy(&all[..head]).to_string();
    let want: usize = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|n| n.parse().ok())).unwrap_or(0);
    let mut body = all[head + 4..].to_vec();
    while body.len() < want {
        let n = c.read(&mut block).ok().filter(|n| *n > 0)?;
        body.extend_from_slice(&block[..n]);
    }
    Some((text, body))
}

fn reply(c: &mut TcpStream, status: u16, v: &Value) {
    let b = v.to_string();
    let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len());
}

const FILES: &[&str] = &["wan2.1_t2v_1.3B_fp16.safetensors", "wan2.1_i2v_480p_14B_fp16.safetensors", "umt5_xxl_fp8_e4m3fn_scaled.safetensors",
    "wan_2.1_vae.safetensors", "clip_vision_h.safetensors", "sd_xl_base_1.0.safetensors"];

/// The inputs each node needs, by hand from ComfyUI's nodes.py and its Wan and video nodes.
fn node(class: &str, t: &Tricks) -> Value {
    let files: Vec<&str> = FILES.iter().copied().filter(|f| t.without_file != Some(*f)).collect();
    let file = json!([files, {}]);
    let any = json!(["ANY", {}]);
    let newer = |all: &[&str]| json!(["COMBO", {"options": all}]);
    let required = match class {
        "UNETLoader" => json!({"unet_name": file, "weight_dtype": [["default", "fp8_e4m3fn"], {}]}),
        "CLIPLoader" => json!({"clip_name": file, "type": [["stable_diffusion", "wan"], {}]}),
        "VAELoader" => json!({"vae_name": file}),
        "CLIPVisionLoader" => json!({"clip_name": file}),
        "CheckpointLoaderSimple" => json!({"ckpt_name": file}),
        "LoadImage" => json!({"image": [["example.png"], {"image_upload": true}]}),
        "CLIPVisionEncode" => json!({"clip_vision": any, "image": any, "crop": [["center", "none"], {}]}),
        "CLIPTextEncode" => json!({"text": any, "clip": any}),
        "ModelSamplingSD3" => json!({"model": any, "shift": any}),
        "EmptyHunyuanLatentVideo" => json!({"width": any, "height": any, "length": any, "batch_size": any}),
        "EmptyLatentImage" => json!({"width": any, "height": any, "batch_size": any}),
        "WanImageToVideo" => json!({"positive": any, "negative": any, "vae": any, "width": any, "height": any, "length": any, "batch_size": any}),
        "KSampler" => json!({"model": any, "seed": any, "steps": any, "cfg": any, "sampler_name": [["euler", "uni_pc", "dpmpp_2m"], {}],
            "scheduler": [["simple", "karras"], {}], "positive": any, "negative": any, "latent_image": any, "denoise": any}),
        "VAEDecode" => json!({"samples": any, "vae": any}),
        "SaveWEBM" => json!({"images": any, "filename_prefix": any, "codec": newer(&["vp9", "av1"]), "fps": any, "crf": any}),
        "SaveImage" => json!({"images": any, "filename_prefix": any}),
        _ => return Value::Null,
    };
    let mut n = json!({"input": {"required": required}, "name": class});
    if t.api_node && class.starts_with("Save") {
        n["api_node"] = json!(true);
    }
    n
}

fn answer(mut c: TcpStream, shared: &Mutex<Shared>, end: &AtomicBool) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
    let Some((head, body)) = read(&mut c) else { return };
    let mut first = head.split(' ');
    let (method, path) = (first.next().unwrap(), first.next().unwrap().to_owned());
    let mut s = shared.lock().unwrap();
    s.calls.push(format!("{method} {path} {}", String::from_utf8_lossy(&body[..body.len().min(300)])));
    let t = s.tricks.clone();
    if t.html {
        let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n<html>");
        return;
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    if path == "/system_stats" {
        return reply(&mut c, 200, &json!({"system": {"comfyui_version": "stand-in"}, "devices": [{"name": "STAND-IN card", "type": "cuda", "index": 0,
            "vram_total": 10_737_418_240u64, "vram_free": 9_000_000_000u64}]}));
    }
    if let Some(class) = path.strip_prefix("/object_info/") {
        let n = if t.without_node == Some(class) { Value::Null } else { node(class, &t) };
        return reply(&mut c, 200, &if n.is_null() { json!({}) } else { json!({class: n}) });
    }
    if path == "/upload/image" {
        let text = String::from_utf8_lossy(&body);
        let name = text.split("filename=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        s.uploads.push(body.clone());
        return reply(&mut c, 200, &json!({"name": name, "subfolder": "", "type": "input"}));
    }
    if path == "/prompt" {
        if let Some(status) = t.submit_status {
            return reply(&mut c, status, &json!({"error": {"type": "invalid_prompt", "message": "Stand-in refusal", "details": ""}, "node_errors": {}}));
        }
        s.submitted.push(v.clone());
        if t.drop_submit {
            return;
        }
        let id = v["prompt_id"].as_str().unwrap().to_owned();
        s.jobs.insert(id.clone(), t.hold.unwrap_or("done"));
        if t.lose_submit {
            return;
        }
        if t.hang_submit {
            drop(s);
            while !end.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
            }
            return;
        }
        return reply(&mut c, 200, &json!({"prompt_id": id, "number": 1, "node_errors": {}}));
    }
    if path == "/queue" && method == "GET" {
        let of = |state: &str| s.jobs.iter().filter(|j| *j.1 == state).map(|j| json!([1, j.0, {}, {}, []])).collect::<Vec<_>>();
        let (running, pending) = (of("running"), of("pending"));
        return reply(&mut c, 200, &json!({"queue_running": running, "queue_pending": pending}));
    }
    if path == "/queue" {
        for id in v["delete"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if s.jobs.get(id) == Some(&"pending") {
                s.jobs.remove(id);
            }
        }
        return reply(&mut c, 200, &json!({}));
    }
    if path == "/interrupt" {
        let id = v["prompt_id"].as_str().map(str::to_owned);
        for (k, state) in s.jobs.iter_mut() {
            if *state == "running" && id.as_ref().is_none_or(|i| i == k) {
                *state = "interrupted";
            }
        }
        return reply(&mut c, 200, &json!({}));
    }
    if let Some(id) = path.strip_prefix("/history/") {
        let entry = match s.jobs.get(id) {
            Some(&"interrupted") => json!({"outputs": {}, "status": {"status_str": "error", "completed": false,
                "messages": [["execution_interrupted", {"prompt_id": id}]]}}),
            Some(&"done") if t.error => json!({"outputs": {}, "status": {"status_str": "error", "completed": false,
                "messages": [["execution_error", {"node_type": "KSampler", "exception_message": "Allocation on device"}]]}}),
            Some(&"done") => {
                let name = if t.bad_name { "../../secret.webm" } else { "clip_00001_.webm" };
                // Every starter workflow saves from node 9.
                let out = if t.no_output { json!({}) } else {
                    json!({"9": {"images": [{"filename": name, "subfolder": "producer", "type": "output"}], "animated": [true]}})
                };
                json!({"outputs": out, "status": {"status_str": "success", "completed": true, "messages": []}})
            }
            _ => return reply(&mut c, 200, &json!({})),
        };
        return reply(&mut c, 200, &json!({id: entry}));
    }
    if path.starts_with("/view?") {
        let data = s.result.clone();
        let broken = t.break_downloads > 0;
        if broken {
            s.tricks.break_downloads -= 1;
        }
        drop(s);
        let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n");
        if t.endless || t.drip {
            let _ = c.write_all(b"\r\n");
            let block = vec![7u8; if t.drip { 1 } else { 65536 }];
            while !end.load(Ordering::Relaxed) && c.write_all(&block).is_ok() {
                if t.drip {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            return;
        }
        if t.chunked {
            let _ = c.write_all(b"Transfer-Encoding: chunked\r\n\r\n");
            for part in data.chunks(1000) {
                let _ = write!(c, "{:x}\r\n", part.len());
                let _ = c.write_all(part);
                let _ = c.write_all(b"\r\n");
            }
            let _ = c.write_all(b"0\r\n\r\n");
            return;
        }
        let length = data.len() + if t.false_length { 100 } else { 0 };
        let _ = write!(c, "Content-Length: {length}\r\n\r\n");
        let _ = c.write_all(if broken { &data[..data.len() / 2] } else { &data });
        return;
    }
    reply(&mut c, 404, &json!({}));
}

pub struct Bench {
    pub t: tempfile::TempDir,
    pub settings: Settings,
}

pub fn quick() -> Pace {
    let ms = Duration::from_millis;
    Pace { call: ms(1500), download: Duration::from_secs(60), check: ms(40), retry: ms(80), search: ms(60), give_up: Duration::from_secs(600) }
}

/// The starter workflows, marked as stand-ins.
pub fn stand_in_plugin(folder: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows");
    std::fs::create_dir_all(folder).unwrap();
    for f in ["text.json", "picture.json", "still.json"] {
        std::fs::copy(from.join(f), folder.join(f)).unwrap();
    }
    let mut p: Value = serde_json::from_slice(&std::fs::read(from.join("plugin.json")).unwrap()).unwrap();
    p["stand_in"] = json!(true);
    std::fs::write(folder.join("plugin.json"), p.to_string()).unwrap();
}

impl Bench {
    pub fn new(port: u16) -> Bench {
        let t = tempfile::tempdir().unwrap();
        stand_in_plugin(&t.path().join("plugin"));
        let mut settings = Settings::new(t.path().join("data"));
        settings.plugin = Some(t.path().join("plugin"));
        settings.port = port;
        settings.pace = quick();
        settings.keep_free = 1;
        let root = t.path().join("story");
        let mut s = story("story-create", &root, json!({"title": "Lantern", "rate": "24", "width": 1920, "height": 1080})).unwrap()["story"].clone();
        let shot = |id: &str, model: &str| json!({
            "id": id, "number": id, "kind": "generated", "seconds": 1, "framing": "wide", "movement": "static", "description": "A lantern glows", "covers": [],
            "cast": [], "props": [], "place": null, "dialogue": [], "sound": {"effects": "", "ambience": "", "music": ""}, "avoid": "", "start": {"from": "none"},
            "end": {"from": "none"}, "target": {"connection": "comfyui", "model": model, "mode": null, "size": "480p", "sound": false, "seed": 7, "options": {}},
            "edits": {}, "use_references": null, "source": null, "chosen": null, "kept": null, "notes": ""});
        s["scenes"] = json!([{"id": "s1", "number": "1", "heading": "INT. ROOM - NIGHT", "summary": "", "place": null, "time": "",
            "shots": [shot("a", "wan-2-1-small"), shot("b", "wan-2-1-small"), shot("c", "wan-2-1-small"), shot("p", "wan-2-1-picture")]}]);
        story("story-save", &root, json!({"base_revision": s["revision"], "story": s})).unwrap();
        Bench { t, settings }
    }

    pub fn root(&self) -> PathBuf {
        self.t.path().join("story")
    }

    pub fn engine(&self) -> Engine {
        Engine::new(self.settings.clone(), |_| {}).unwrap()
    }

    pub fn change(&self, f: impl FnOnce(&mut Value)) {
        let mut s = story("story-open", &self.root(), json!({})).unwrap()["story"].clone();
        f(&mut s);
        story("story-save", &self.root(), json!({"base_revision": s["revision"], "story": s})).unwrap();
    }

    pub fn request(&self, shot: &str) -> Value {
        story("shot-request", &self.root(), json!({"shot": shot})).unwrap()["requests"][0].clone()
    }

    pub fn prepare(&self, e: &Engine, requests: Value) -> Value {
        e.call(Caller::Person, "request-prepare", &json!({"story_folder": self.root(), "requests": requests})).unwrap()["quotes"].clone()
    }

    pub fn start(&self, e: &Engine, shot: &str) -> String {
        let q = self.prepare(e, json!([self.request(shot)]))[0].clone();
        assert!(q["refused"].is_null(), "{q}");
        begin(e, &q).unwrap()["jobs"][0]["id"].as_str().unwrap().into()
    }
}

pub fn begin(e: &Engine, q: &Value) -> Result<Value, Problem> {
    e.call(Caller::Person, "request-start", &json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": null}))
}

pub fn story(action: &str, root: &Path, mut args: Value) -> Result<Value, Problem> {
    args["folder"] = json!(root);
    media_generate::Stories::new().call(Caller::Person, action, &args)
}

pub fn job(e: &Engine, id: &str) -> Value {
    let all = e.call(Caller::Assistant, "jobs", &json!({})).unwrap();
    all["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id).unwrap().clone()
}

pub fn until(e: &Engine, id: &str, what: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(90);
    loop {
        let j = job(e, id);
        if what(&j) {
            return j;
        }
        assert!(Instant::now() < end, "still {j}");
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub fn over(e: &Engine, id: &str) -> Value {
    until(e, id, |j| ["finished", "failed", "cancelled"].contains(&j["state"].as_str().unwrap()))
}

/// 848 by 480 is what 480p at 16:9 becomes in multiples of 16, and one second is 17 frames.
pub fn good() -> Vec<u8> {
    made(848, 480, 17)
}

pub fn made(w: u32, h: u32, n: u32) -> Vec<u8> {
    let t = tempfile::tempdir().unwrap();
    webm(&t.path().join("a.webm"), w, h, n);
    std::fs::read(t.path().join("a.webm")).unwrap()
}
