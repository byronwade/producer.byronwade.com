//! A stand-in service on this computer, small labeled fixtures, and Studio's side around them.
use media_models::{Caller, Models, Problem, Settings};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{atomic::AtomicI64, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

/// Made up. It opens nothing anywhere.
pub const KEY: &str = "test-key-not-real-0001";

#[derive(Clone, Debug)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub query: String,
    pub head: String,
    pub body: Vec<u8>,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).filter_map(|l| l.split_once(": ")).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|x| x.1)
    }
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    pub fn holds_key(&self) -> bool {
        self.head.contains(KEY) || String::from_utf8_lossy(&self.body).contains(KEY)
    }
}

pub enum Resp {
    Json(u16, Value),
    /// Status, extra header lines, body.
    Raw(u16, String, Vec<u8>),
    /// Close without an answer.
    Hang,
}

pub fn ok(v: Value) -> Resp {
    Resp::Json(200, v)
}

/// Kling's answer about one clip. It repeats the number in the question, also when that is Studio's own.
#[allow(dead_code)]
pub fn about(r: &Req, mut item: Value) -> Resp {
    if let Some(own) = r.query.strip_prefix("external_task_ids=") {
        item["external_id"] = json!(own);
    }
    ok(json!({"code": 0, "data": [item]}))
}

type Handler = dyn Fn(&Req) -> Resp + Send + Sync;

pub struct Stand {
    pub host: String,
    pub log: Arc<Mutex<Vec<Req>>>,
}

fn read_request(s: &mut TcpStream) -> Option<Req> {
    let mut all = Vec::new();
    let mut b = vec![0; 64 << 10];
    let end = loop {
        if let Some(at) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        match s.read(&mut b) {
            Ok(n) if n > 0 => all.extend(&b[..n]),
            _ => return None,
        }
    };
    let head = String::from_utf8_lossy(&all[..end]).into_owned();
    let mut first = head.lines().next()?.split(' ');
    let (method, target) = (first.next()?.to_owned(), first.next()?.to_owned());
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut r = Req { method, path: path.into(), query: query.into(), head: head.clone(), body: all[end..].to_vec() };
    let long: usize = r.header("content-length").map_or(0, |n| n.parse().unwrap());
    while r.body.len() < long {
        let n = s.read(&mut b).ok().filter(|n| *n > 0)?;
        r.body.extend(&b[..n]);
    }
    Some(r)
}

impl Stand {
    pub fn new(handler: impl Fn(&Req) -> Resp + Send + Sync + 'static) -> Stand {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = l.local_addr().unwrap().to_string();
        let log: Arc<Mutex<Vec<Req>>> = Arc::default();
        let (seen, handler): (_, Arc<Handler>) = (log.clone(), Arc::new(handler));
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (Ok(mut s), seen, handler) = (s, seen.clone(), handler.clone()) else { continue };
                std::thread::spawn(move || {
                    let Some(r) = read_request(&mut s) else { return };
                    seen.lock().unwrap().push(r.clone());
                    let (status, extra, body) = match handler(&r) {
                        Resp::Json(status, v) => (status, "Content-Type: application/json\r\n".to_owned(), v.to_string().into_bytes()),
                        Resp::Raw(status, extra, body) => (status, extra, body),
                        Resp::Hang => return,
                    };
                    let _ = write!(s, "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\n\r\n", body.len()).and_then(|_| s.write_all(&body));
                });
            }
        });
        Stand { host, log }
    }

    pub fn seen(&self) -> Vec<Req> {
        self.log.lock().unwrap().clone()
    }

    pub fn count(&self, method: &str, path: &str) -> usize {
        self.seen().iter().filter(|r| r.method == method && r.path.starts_with(path)).count()
    }
}

pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ffmpeg(args: &[&str]) {
    let out = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).output().expect("ffmpeg is needed for these tests");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

const LABEL: &str = "drawtext=text=STAND-IN:fontcolor=white:box=1:boxcolor=black:fontsize=h/6:x=(w-tw)/2:y=(h-th)/2";

/// Fixtures shared by all tests: a clip, twelve pictures, and files that are not clips.
pub fn fixtures() -> &'static Path {
    static MADE: OnceLock<tempfile::TempDir> = OnceLock::new();
    MADE.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        let f = |n: &str| d.path().join(n).to_string_lossy().into_owned();
        ffmpeg(&["-f", "lavfi", "-i", &format!("testsrc=size=160x90:rate=12:duration=2,{LABEL}"), "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-metadata", "title=STAND-IN", &f("clip.mp4")]);
        ffmpeg(&["-f", "lavfi", "-i", &format!("testsrc=size=640x360:rate=1:duration=12,{LABEL}"), &f("p%02d.png")]);
        ffmpeg(&["-f", "lavfi", "-i", &format!("testsrc=size=640x360:rate=1:duration=1,{LABEL}"), "-frames:v", "1", &f("a.jpg")]);
        ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=640x360:rate=1:duration=1", "-frames:v", "1", "-c:v", "libwebp", &f("a.webp")]);
        ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=200x120:rate=1:duration=1", "-frames:v", "1", &f("small.png")]);
        ffmpeg(&["-f", "lavfi", "-i", "color=red:size=1200x300:rate=1:duration=1", "-frames:v", "1", &f("wide.png")]);
        ffmpeg(&["-f", "lavfi", "-i", "sine=duration=1", "-c:a", "aac", &f("sound.mp4")]);
        d
    })
    .path()
}

pub fn clip() -> Vec<u8> {
    std::fs::read(fixtures().join("clip.mp4")).unwrap()
}

/// What the picture and the sound of a file are, whatever its notes say: one line for each stream.
pub fn streams(file: impl AsRef<std::ffi::OsStr>) -> String {
    let out = std::process::Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-i"]).arg(file).args(["-map", "0", "-c", "copy", "-f", "streamhash", "-"]).output().unwrap();
    let hashes = String::from_utf8(out.stdout).unwrap().lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n");
    assert!(!hashes.is_empty());
    hashes
}

pub fn sha(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// A picture as the story crate describes it.
pub fn picture(name: &str) -> Value {
    let path = fixtures().join(name);
    json!({"path": path.to_string_lossy().replace('\\', "/"), "sha256": sha(&std::fs::read(&path).unwrap())})
}

pub fn frame(name: &str) -> Value {
    let mut p = picture(name);
    p["people"] = json!("invented");
    p["subjects"] = json!([]);
    p
}

pub fn reference(id: &str, name: &str) -> Value {
    let mut p = frame(name);
    p["id"] = json!(id);
    p["role"] = json!("character");
    p["name"] = json!(id);
    p
}

pub fn part(id: &str, text: &str) -> Value {
    json!({"id": id, "source": id, "label": id, "auto": text, "auto_sha256": sha(text.as_bytes()), "text": text, "edited": false, "source_changed": false, "missing_traits": []})
}

pub fn request(connection: &str, model: &str) -> Value {
    json!({
        "format": "logiccut.request/1", "story": "lantern", "shot": "s1-a", "revision": 12, "makes": "video",
        "target": {"connection": connection, "model": model, "mode": null, "size": null, "sound": null, "seed": null, "options": {}},
        "parts": [part("action", "A lamp turns on.")], "avoid": "", "seconds": 5, "aspect": "16:9", "first_frame": null, "last_frame": null, "extends": null,
        "references": [], "realistic": false, "people": [], "inputs": {"style": "9b1c"}, "waiting": null
    })
}

pub fn manifest(id: &str) -> Value {
    let p = crate_dir().join("plugins").join(id).join("plugin.json");
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

/// The shipped plugin, pointed at this computer. Only the ID, hosts and mark change.
pub fn pointed(id: &str, host: &str) -> Value {
    let mut p = manifest(id);
    p["id"] = json!(format!("{id}-stand-in"));
    p["name"] = json!(format!("{} stand-in", p["name"].as_str().unwrap()));
    p["api_hosts"] = json!([host]);
    p["file_hosts"] = json!([host]);
    p["stand_in"] = json!(true);
    p
}

pub struct Rig {
    pub models: Option<Models>,
    pub dir: tempfile::TempDir,
    pub events: Arc<Mutex<Vec<Value>>>,
    pub clock: Arc<AtomicI64>,
    pub tools: PathBuf,
    pub scale: f64,
}

impl Rig {
    pub fn new() -> Rig {
        let mut r = Rig { models: None, dir: tempfile::tempdir().unwrap(), events: Arc::default(), clock: Arc::default(), tools: std::env::temp_dir().join("no-tools-here"), scale: 0.004 };
        r.open();
        r
    }

    pub fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn open(&mut self) {
        let sink = self.events.clone();
        let settings = Settings { data_dir: self.data(), permission_record: self.dir.path().join("record"), tools_dir: self.tools.clone() };
        self.models = Some(Models::with_clock(settings, move |e| sink.lock().unwrap().push(e), self.scale, self.clock.clone()).map_err(|e| e.message).unwrap());
    }

    pub fn close(&mut self) {
        self.models = None;
    }

    pub fn reopen(&mut self) {
        self.close();
        self.open();
    }

    pub fn call(&self, action: &str, args: Value) -> Result<Value, Problem> {
        self.models.as_ref().unwrap().call(Caller::Person, action, &args)
    }

    pub fn yes(&self, action: &str, args: Value) -> Value {
        self.call(action, args).unwrap_or_else(|e| panic!("{action}: {} {}", e.code, e.message))
    }

    pub fn no(&self, action: &str, args: Value) -> (String, String) {
        let e = self.call(action, args.clone()).map(|v| panic!("{action} {args} should be refused, got {v}")).unwrap_err();
        (e.code.into(), e.message)
    }

    pub fn write_plugin(&self, name: &str, p: &Value) -> PathBuf {
        let d = self.dir.path().join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), p.to_string()).unwrap();
        d
    }

    /// Look, then install, as a person does.
    pub fn install(&self, p: &Value) -> String {
        let folder = self.write_plugin(p["id"].as_str().unwrap(), p);
        let seen = self.yes("plugin-inspect", json!({"folder": folder}));
        self.yes("plugin-install", json!({"folder": folder, "digest": seen["digest"]}));
        p["id"].as_str().unwrap().into()
    }

    /// Installed, with a new key and wide limits.
    pub fn fresh(&self, p: &Value) -> String {
        let id = self.install(p);
        self.yes("key-save", json!({"plugin": id, "key": KEY}));
        self.yes("limits-set", json!({"limits": {"USD": {"request": "100.00", "day": "100000.00", "month": "100000.00"}}}));
        id
    }

    pub fn ready(&mut self, p: &Value) -> String {
        let id = self.fresh(p);
        self.trust(&id);
        id
    }

    /// As if the person had compared the first charge of this key long ago.
    pub fn trust(&mut self, id: &str) {
        self.close();
        let file = self.data().join("installed.json");
        let mut all: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        all[id]["key_checked"] = json!(true);
        std::fs::write(&file, all.to_string()).unwrap();
        self.open();
    }

    #[allow(dead_code)]
    pub fn new_key(&mut self, id: &str, key: &str) {
        self.yes("key-save", json!({"plugin": id, "key": key}));
        self.trust(id);
    }

    pub fn quote(&self, r: &Value) -> Value {
        self.yes("request-prepare", json!({"story_folder": "C:/Films/lantern", "requests": [r]}))["quotes"][0].clone()
    }

    pub fn start(&self, q: &Value) -> Result<Value, Problem> {
        assert_eq!(q["refused"], Value::Null, "{}", q["refused"]);
        let approve = json!({"total": q["cost"]["amount"], "currency": q["cost"]["currency"]});
        self.call("request-start", json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": approve}))
    }

    /// Prepare, approve and start one shot. Returns the job ID.
    pub fn go(&self, r: &Value) -> String {
        let q = self.quote(r);
        self.start(&q).unwrap_or_else(|e| panic!("{} {}", e.code, e.message))["jobs"][0]["id"].as_str().unwrap().into()
    }

    pub fn job(&self, id: &str) -> Value {
        self.yes("jobs", json!({}))["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id).unwrap().clone()
    }

    pub fn until(&self, id: &str, what: &str, good: impl Fn(&Value) -> bool) -> Value {
        // Long, because on a busy computer starting FFmpeg alone was seen to take 9 seconds, and some tests need 50 starts.
        let end = Instant::now() + Duration::from_secs(300);
        loop {
            let j = self.job(id);
            if good(&j) {
                return j;
            }
            assert!(Instant::now() < end, "waited for {what}, but the job is {j}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn state(&self, id: &str, state: &str) -> Value {
        self.until(id, state, |j| j["state"] == state)
    }

    pub fn ended(&self, id: &str) -> Value {
        self.until(id, "an end", |j| ["finished", "failed", "cancelled", "unknown"].contains(&j["state"].as_str().unwrap()))
    }

    /// The person says what a clip cost.
    #[allow(dead_code)]
    pub fn enter(&self, id: &Value, amount: &str) -> Value {
        let j = self.yes("job-bill", json!({"job": id, "amount": amount}))["job"].clone();
        assert_eq!((&j["cost"]["unread"], &j["unchecked"]), (&Value::Null, &json!(false)));
        j
    }

    /// Everything that counts against the daily limit.
    pub fn counted(&self) -> f64 {
        let l = self.yes("limits", json!({}));
        let sum: f64 = [&l["spent"]["USD"]["day"], &l["reserved"]["USD"], &l["unsettled"]["USD"]["day"]].iter().map(|v| v.as_str().map_or(0., |t| t.parse().unwrap())).sum();
        (sum * 1000.).round() / 1000.
    }

    /// The live words of a service about this job. They are shown once and never saved.
    pub fn said(&self, id: &Value) -> Vec<String> {
        // Events arrive on their own thread, a moment later.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < end && !self.events.lock().unwrap().iter().any(|e| e["event"] == "said" && e["job"] == *id) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.events.lock().unwrap().iter().filter(|e| e["event"] == "said" && e["job"] == *id).map(|e| e["text"].as_str().unwrap().to_owned()).collect()
    }

    /// Every file under the data folder.
    pub fn files(&self) -> Vec<PathBuf> {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
            }
        }
        let mut out = Vec::new();
        walk(&self.data(), &mut out);
        out
    }
}
