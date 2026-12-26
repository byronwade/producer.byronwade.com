#![allow(dead_code)]
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst}, Arc, Mutex},
    time::{Duration, Instant},
};

pub fn output(command: &mut Command) -> Vec<u8> {
    let done = command.stderr(Stdio::piped()).stdout(Stdio::piped()).output().unwrap();
    assert!(done.status.success(), "{command:?}: {}", String::from_utf8_lossy(&done.stderr));
    done.stdout
}

/// A throwaway key made by OpenSSL. All signing in the tests is OpenSSL's, none is this crate's.
pub struct Key(PathBuf);
impl Key {
    pub fn new(dir: &Path, name: &str) -> Self {
        let path = dir.join(format!("{name}.pem"));
        output(Command::new("openssl").args(["genpkey", "-algorithm", "ed25519", "-out"]).arg(&path));
        Self(path)
    }
    pub fn public(&self) -> String {
        let der = output(Command::new("openssl").args(["pkey", "-pubout", "-outform", "DER", "-in"]).arg(&self.0));
        base64(&der[der.len() - 32..])
    }
    pub fn sign(&self, id: &str, data: &[u8]) -> String {
        let file = self.0.with_extension("tosign");
        fs::write(&file, data).unwrap();
        let raw = output(Command::new("openssl").args(["pkeyutl", "-sign", "-rawin", "-inkey"]).arg(&self.0).arg("-in").arg(&file));
        format!("{id} {}\n", base64(&raw))
    }
}
fn base64(data: &[u8]) -> String {
    use base64::Engine;
    base64::prelude::BASE64_STANDARD.encode(data)
}
/// Windows' own hashing.
pub fn certutil(p: &Path) -> String {
    let o = output(Command::new("certutil").arg("-hashfile").arg(p).arg("SHA256"));
    String::from_utf8_lossy(&o).lines().nth(1).unwrap().replace(' ', "").trim().to_owned()
}

/// What the test server does wrong, if anything.
#[derive(Default, Clone)]
pub struct Fault {
    /// Close the connection after this many body bytes, for the first `drops` requests.
    pub drop_after: usize,
    pub drops: usize,
    pub ignore_range: bool,
    pub wrong_range: bool,
    pub refuse_range: bool,
    /// Send without a length and never stop.
    pub endless: bool,
    pub bytes_per_second: usize,
    pub silent: bool,
    /// Send a web page, without a length, in place of the file.
    pub page: bool,
    pub busy_answers: usize,
    pub redirect: Option<String>,
}
type Files = std::collections::HashMap<String, (Arc<Vec<u8>>, Fault)>;
#[derive(Default)]
pub struct Served {
    files: Mutex<Files>,
    pub log: Mutex<Vec<String>>,
    pub sent: AtomicU64,
    faults: AtomicUsize,
}
pub struct Server {
    pub port: u16,
    pub state: Arc<Served>,
}
impl Server {
    pub fn new() -> Self {
        let (listener, state) = (TcpListener::bind("127.0.0.1:0").unwrap(), Arc::new(Served::default()));
        let (port, shared) = (listener.local_addr().unwrap().port(), state.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || serve(stream, &shared));
            }
        });
        Self { port, state }
    }
    pub fn url(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/{name}", self.port)
    }
    pub fn put(&self, name: &str, data: Vec<u8>, fault: Fault) {
        self.state.faults.store(0, SeqCst);
        self.state.files.lock().unwrap().insert(format!("/{name}"), (Arc::new(data), fault));
    }
    pub fn fault(&self, name: &str, fault: Fault) {
        self.state.faults.store(0, SeqCst);
        self.state.files.lock().unwrap().get_mut(&format!("/{name}")).unwrap().1 = fault;
    }
    pub fn clear(&self) -> (Vec<String>, u64) {
        (std::mem::take(&mut *self.state.log.lock().unwrap()), self.state.sent.swap(0, SeqCst))
    }
}
fn serve(stream: TcpStream, state: &Served) -> Option<()> {
    let mut lines = BufReader::new(stream.try_clone().ok()?).lines();
    let first = lines.next()?.ok()?;
    let path = first.split(' ').nth(1)?.to_owned();
    let mut from = None;
    for line in lines {
        let line = line.ok()?;
        if line.is_empty() {
            break;
        }
        if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
            from = range.trim_end_matches('-').parse::<usize>().ok();
        }
    }
    state.log.lock().unwrap().push(format!("{path} {from:?}"));
    let mut out = stream;
    let Some((data, fault)) = state.files.lock().unwrap().get(&path).cloned() else {
        return write!(out, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
    };
    if fault.silent {
        std::thread::sleep(Duration::from_secs(20));
        return None;
    }
    if let Some(to) = fault.redirect {
        return write!(out, "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
    }
    if state.faults.load(SeqCst) < fault.busy_answers {
        state.faults.fetch_add(1, SeqCst);
        return write!(out, "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
    }
    if fault.page {
        return write!(out, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<h1>Back soon</h1>").ok();
    }
    if fault.endless {
        write!(out, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").ok()?;
        loop {
            out.write_all(&[7; 65536]).ok()?;
            state.sent.fetch_add(65536, SeqCst);
        }
    }
    let from = from.filter(|_| !fault.ignore_range);
    if from.is_some() && fault.refuse_range {
        return write!(out, "HTTP/1.1 416 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok();
    }
    let body = &data[from.unwrap_or(0)..];
    match from {
        Some(at) => write!(out, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\n", at + fault.wrong_range as usize, data.len() - 1, data.len()),
        None => write!(out, "HTTP/1.1 200 OK\r\n"),
    }
    .ok()?;
    write!(out, "Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).ok()?;
    let mut limit = body.len();
    if fault.drops > 0 && state.faults.fetch_add(1, SeqCst) < fault.drops {
        limit = limit.min(fault.drop_after);
    }
    for chunk in body[..limit].chunks(if fault.bytes_per_second > 0 { 1 << 12 } else { 1 << 16 }) {
        out.write_all(chunk).ok()?;
        state.sent.fetch_add(chunk.len() as u64, SeqCst);
        // Read each time, so a test can let a slow download go on.
        let speed = state.files.lock().unwrap()[&path].1.bytes_per_second;
        if speed > 0 {
            std::thread::sleep(Duration::from_secs_f64(chunk.len() as f64 / speed as f64));
        }
    }
    Some(())
}

pub fn python() -> Command {
    Command::new("python")
}
pub fn pack(kind: &str, out: &Path, args: &[&str]) -> (u64, u64) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/pack.py");
    let text = String::from_utf8(output(python().arg(script).arg(kind).arg(out).args(args))).unwrap();
    let mut n = text.split_whitespace().map(|n| n.parse().unwrap());
    (n.next().unwrap(), n.next().unwrap())
}

/// A made-up install: version 1.0.0 as a flat portable folder, with a creator's work beside and inside it.
pub struct World {
    pub dir: tempfile::TempDir,
    pub server: Server,
    pub key: Key,
    pub root: PathBuf,
    pub releases: Vec<Value>,
    pub sequence: u64,
    jobs: AtomicUsize,
}
pub fn pretend_app() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_media-update")).parent().unwrap().join("examples").join(if cfg!(windows) { "pretend_app.exe" } else { "pretend_app" })
}
impl World {
    /// Generous, because a loaded PC can need seconds just to start a program.
    pub fn new() -> Self {
        Self::waiting(30)
    }
    pub fn waiting(health_seconds: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("LogicCut Studio é");
        fs::create_dir_all(root.join("projects")).unwrap();
        fs::copy(pretend_app(), root.join("app.exe")).unwrap();
        fs::write(root.join("version.txt"), "1.0.0").unwrap();
        fs::copy(env!("CARGO_BIN_EXE_studio-launcher"), root.join("LogicCut Studio.exe")).unwrap();
        fs::write(root.join("projects/film.logiccut"), vec![5; 300_000]).unwrap();
        fs::write(root.join("settings.json"), r#"{"theme":"obsidian"}"#).unwrap();
        fs::create_dir_all(dir.path().join("AppData")).unwrap();
        fs::write(dir.path().join("AppData/stream.json"), "{}").unwrap();
        let world = Self { key: Key::new(dir.path(), "main"), server: Server::new(), dir, root, releases: vec![], sequence: 0, jobs: 0.into() };
        let r = world.job("update_setup", json!({"version": "1.0.0", "start": "app.exe", "health_seconds": health_seconds}));
        assert_eq!((&r["state"], &r["current"]), (&json!("current"), &json!("1.0.0")), "{r}");
        world
    }
    /// Publish a release on the test server. `behaves` is what its program does when started.
    pub fn release(&mut self, version: &str, channel: &str, behaves: &str) {
        let src = self.dir.path().join(format!("src-{version}"));
        fs::create_dir_all(src.join("obs-runtime/bin")).unwrap();
        fs::copy(pretend_app(), src.join("app.exe")).unwrap();
        fs::write(src.join("version.txt"), version).unwrap();
        fs::write(src.join("behaves.txt"), behaves).unwrap();
        fs::write(src.join("obs-runtime/bin/obs.dll"), noise(3_000_000, version.len() as u64 + behaves.len() as u64)).unwrap();
        for i in 0..30 {
            fs::write(src.join(format!("obs-runtime/part {i}.txt")), format!("{version} {i}").repeat(50)).unwrap();
        }
        let zip = self.dir.path().join(format!("{version}.zip"));
        let (files, bytes) = pack("folder", &zip, &[src.to_str().unwrap()]);
        self.publish_zip(version, channel, &zip, files, bytes);
    }
    pub fn publish_zip(&mut self, version: &str, channel: &str, zip: &Path, files: u64, unpacked: u64) {
        let name = format!("LogicCut-Studio-v{version}-win64.zip");
        let data = fs::read(zip).unwrap();
        self.releases.retain(|r| r["version"] != version);
        self.releases.push(json!({"version": version, "channel": channel, "notes": format!("What changed in {version}"), "published": "2026-12-21",
            "platforms": {"windows-x86_64": {"url": self.server.url(&name), "bytes": data.len(), "sha256": certutil(zip),
                "unpacked_bytes": unpacked, "files": files, "start": "app.exe"}}}));
        self.server.put(&name, data, Fault::default());
        self.publish();
    }
    pub fn list(&self) -> Value {
        json!({"schema": 1, "app": "logiccut-studio", "sequence": self.sequence, "releases": self.releases})
    }
    pub fn publish(&mut self) {
        self.sequence += 1;
        let list = self.list();
        self.publish_list(&list);
    }
    pub fn publish_list(&self, list: &Value) {
        let data = serde_json::to_vec_pretty(list).unwrap();
        self.server.put("releases.json.sig", self.key.sign("main", &data).into_bytes(), Fault::default());
        self.server.put("releases.json", data, Fault::default());
    }
    pub fn fault(&self, version: &str, fault: Fault) {
        self.server.fault(&format!("LogicCut-Studio-v{version}-win64.zip"), fault);
    }
    pub fn command(&self, preset: &str, extra: Value) -> Child {
        self.spawn(preset, extra, &[])
    }
    pub fn spawn(&self, preset: &str, extra: Value, env: &[(&str, &str)]) -> Child {
        let mut config = json!({"root": self.root, "feed": self.server.url("releases.json"), "keys": {"main": self.key.public()},
            "busy": {"recording": false, "streaming": false, "rendering": false, "unsaved": false}});
        config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let out = self.dir.path().join(format!("job{}", self.jobs.fetch_add(1, SeqCst)));
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-update"))
            .arg(preset).arg(out).arg("--json-result").envs(env.iter().copied())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
        child
    }
    pub fn job(&self, preset: &str, extra: Value) -> Value {
        let done = self.command(preset, extra).wait_with_output().unwrap();
        serde_json::from_slice(&done.stdout).unwrap()
    }
    pub fn launcher(&self) -> Command {
        let mut c = Command::new(self.root.join("LogicCut Studio.exe"));
        c.env("LOGICCUT_QUIET", "1").stdout(Stdio::null()).stderr(Stdio::null());
        c
    }
    /// Start the app the way a person does, and return the version that really ran last.
    pub fn open(&self) -> String {
        let before = self.started().len();
        let status = self.launcher().status().unwrap();
        assert!(status.success(), "the launcher failed; {}", self.job("update_status", json!({})));
        // A loaded PC can take a while to get from the launcher's exit to the program's first line.
        let current = self.job("update_status", json!({}))["current"].as_str().unwrap().to_owned();
        let ran = || self.started().get(before..).and_then(|new| Some(new.last()?.split(' ').next()?.to_owned()));
        let begin = Instant::now();
        while ran().as_ref() != Some(&current) {
            assert!(begin.elapsed() < Duration::from_secs(30), "{current} is recorded, but {:?} ran", ran());
            std::thread::sleep(Duration::from_millis(20));
        }
        self.wait_closed();
        println!("opened {current}; {}", fs::read_to_string(self.root.join("updates/starts.log")).unwrap_or_default().lines().last().unwrap_or(""));
        current
    }
    pub fn wait_closed(&self) {
        let begin = Instant::now();
        while self.job("update_status", json!({}))["busy"].as_array().is_none_or(|b| !b.is_empty()) {
            assert!(begin.elapsed() < Duration::from_secs(20), "still busy");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    pub fn started(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("started.log")).unwrap_or_default().lines().map(str::to_owned).collect()
    }
    /// Hash and time of everything that belongs to the creator, or that came with version 1.0.0.
    pub fn precious(&self) -> Vec<(String, std::time::SystemTime)> {
        ["projects/film.logiccut", "settings.json", "app.exe", "version.txt", "../AppData/stream.json"]
            .iter()
            .map(|f| self.root.join(f))
            .map(|p| (certutil(&p), fs::metadata(&p).unwrap().modified().unwrap()))
            .collect()
    }
}
pub fn status(w: &World) -> Value {
    w.job("update_status", json!({}))
}
pub fn installed(w: &mut World, version: &str) {
    w.release(version, "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], *version);
    assert_eq!(w.open(), version);
}
pub fn wait_for(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !done() {
        assert!(begin.elapsed() < Duration::from_secs(seconds), "never happened: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}
/// Too slow to end by itself while a test does something else. `Fault::default()` lets it go on.
pub fn slow(w: &World, version: &str) {
    w.fault(version, Fault { bytes_per_second: 1_000, ..Default::default() });
}
pub fn downloading(w: &World, extra: Value) -> Child {
    let child = w.command("update_download", extra);
    wait_for("the download begins", 30, || parts(w).iter().any(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0)));
    child
}
/// The archives in the private folders, whole or not.
pub fn parts(w: &World) -> Vec<PathBuf> {
    fs::read_dir(w.root.join("updates/work")).into_iter().flatten().flatten().map(|e| e.path().join("update.zip")).filter(|p| p.exists()).collect()
}
/// Every file below a folder with its contents.
pub fn walk(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fs::read_dir(dir).into_iter().flatten().flatten().flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![(e.path(), fs::read(e.path()).unwrap())] }).collect()
}
/// Where the record says a version is.
pub fn folder(w: &World, version: &str) -> PathBuf {
    let record: Value = serde_json::from_slice(&fs::read(w.root.join("updates/state.json")).unwrap()).unwrap();
    w.root.join(record["versions"][version]["folder"].as_str().unwrap())
}
/// Run a preset, and kill it for real at a named step.
pub fn killed_at(w: &World, preset: &str, step: &str) {
    let note = w.dir.path().join("note");
    let _ = fs::remove_file(&note);
    let mut child = w.spawn(preset, json!({}), &[("LOGICCUT_UPDATE_STOP_AT", step), ("LOGICCUT_UPDATE_STOPPED", note.to_str().unwrap())]);
    wait_for(step, 120, || { assert!(child.try_wait().unwrap().is_none(), "{step} was never reached"); note.exists() });
    child.kill().unwrap();
    child.wait().unwrap();
}
pub fn answer(child: Child) -> Value {
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap_or_else(|e| panic!("no JSON result ({e}), {}, stdout {:?}", done.status, String::from_utf8_lossy(&done.stdout)))
}
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut seed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        v.extend_from_slice(&seed.to_le_bytes());
    }
    v.truncate(len);
    v
}
