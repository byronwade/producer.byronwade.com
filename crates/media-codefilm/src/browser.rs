//! The hidden browser that draws the frames, and the private door it talks through.
//!
//! The page can only reach this process: every other address is refused by the browser itself, the door
//! listens on this computer only, and each request must carry a random key.
use crate::{plan::Picture, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc},
    time::{Duration, Instant},
};

macro_rules! asset {
    ($name:literal) => {
        ($name, include_bytes!(concat!("../../../studio-ui/codefilm/", $name)).as_slice())
    };
}
/// Everything the page may load. Built in, so a changed file on disk cannot run here.
pub static ASSETS: &[(&str, &[u8])] = &[
    asset!("engine.html"), asset!("engine.js"), asset!("film.js"), asset!("kit.js"), asset!("text.js"), asset!("space.js"), asset!("vgpu.js"), asset!("vgpu-codefilm.min.js"), asset!("models.js"),
    asset!("inspect.js"), asset!("three.min.js"),
    asset!("recipes/type.js"), asset!("recipes/title.js"), asset!("recipes/product.js"), asset!("recipes/device.js"), asset!("recipes/map.js"), asset!("recipes/chart.js"), asset!("recipes/particles.js"), asset!("recipes/paper.js"), asset!("recipes/photo.js"), asset!("recipes/shader.js"), asset!("recipes/end.js"),
    ("Inter.woff2", include_bytes!("../../../studio-ui/Inter.woff2")),
    ("GeistMono.woff2", include_bytes!("../../../studio-ui/GeistMono.woff2")),
];
const RULES: &str = "default-src 'none'; script-src 'self'; font-src 'self'; connect-src 'self'; img-src 'self' blob:; worker-src 'none'; frame-ancestors 'none'";

/// Installed browsers of the same family as the app's own web view, best first.
fn find() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("STUDIO_BROWSER") {
        return Some(PathBuf::from(path)).filter(|p| p.is_file()).ok_or_else(|| "STUDIO_BROWSER does not point to a browser".into());
    }
    let mut places = Vec::new();
    for root in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(root) {
            places.push(Path::new(&root).join("Microsoft/Edge/Application/msedge.exe"));
            places.push(Path::new(&root).join("Google/Chrome/Application/chrome.exe"));
        }
    }
    places.extend(["/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/microsoft-edge", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].map(PathBuf::from));
    places.into_iter().find(|p| p.is_file()).ok_or_else(|| "Drawing a film needs Microsoft Edge or Google Chrome on this computer".into())
}

/// 128 random bits from the system, by way of the seeds that hash maps get.
fn random_key() -> String {
    use std::hash::{BuildHasher, RandomState};
    (0..2).map(|_| format!("{:016x}", RandomState::new().hash_one(std::process::id()))).collect()
}

pub enum Event {
    Frame(usize, Vec<u8>),
    Part(String, Value),
    Done(Value),
    Failed(String),
}
type Message = (Event, mpsc::SyncSender<bool>);

struct Door {
    key: String,
    host: String,
    work: Vec<u8>,
    pictures: HashMap<String, (PathBuf, &'static str, String)>,
    frame_bytes: usize,
    closed: AtomicBool,
}

/// Draw `work`, calling `handle` with each result in turn. Everything started here has ended when this returns.
pub fn draw(work: &Value, pictures: &[Picture], frame_bytes: usize, card: bool, mut handle: impl FnMut(Event) -> Result<()>) -> Result<Value> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Cannot start the drawing engine: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let door = Arc::new(Door {
        key: random_key(),
        host: format!("127.0.0.1:{port}"),
        work: work.to_string().into_bytes(),
        pictures: pictures.iter().map(|p| (p.id.clone(), (p.path.clone(), p.kind, p.id.clone()))).collect(),
        frame_bytes,
        closed: AtomicBool::new(false),
    });
    let (post, inbox) = mpsc::sync_channel::<Message>(1);
    let open = door.clone();
    let accept = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if open.closed.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(stream) = stream {
                let (door, post) = (open.clone(), post.clone());
                std::thread::spawn(move || drop(serve(&door, stream, &post)));
            }
        }
    });
    let result = listen(&door, card, &inbox, &mut handle);
    door.closed.store(true, Ordering::SeqCst);
    drop(inbox);
    drop(TcpStream::connect(&door.host)); // wake the listener so it can leave
    let _ = accept.join();
    result
}

fn listen(door: &Door, card: bool, inbox: &mpsc::Receiver<Message>, handle: &mut impl FnMut(Event) -> Result<()>) -> Result<Value> {
    let mut browser = Browser::start(&format!("http://{}/{}/engine.html?key={}", door.host, door.key, door.key), card)?;
    // A shared or slow computer can need a long time for one frame, but not this long.
    const PATIENCE: Duration = Duration::from_secs(120);
    let mut last = Instant::now();
    loop {
        match inbox.recv_timeout(Duration::from_millis(500)) {
            Ok((event, reply)) => {
                last = Instant::now();
                let outcome = match event {
                    Event::Done(about) => {
                        let _ = reply.send(true);
                        return Ok(about);
                    }
                    Event::Failed(why) => Err(match why.split_once("plain:") {
                        Some((_, says)) => says.lines().next().unwrap_or_default().into(),
                        None => format!("The film could not be drawn: {}", why.lines().take(3).collect::<Vec<_>>().join(" ")),
                    }),
                    other => handle(other),
                };
                let _ = reply.send(outcome.is_ok());
                outcome?;
                last = Instant::now().max(last);
            }
            Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() > PATIENCE => return Err("The drawing engine stopped answering. Try again when the computer is less busy".into()),
            Err(mpsc::RecvTimeoutError::Timeout) if browser.ended() && last.elapsed() > Duration::from_secs(10) => return Err("The browser that draws the film closed early".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("The drawing engine closed".into()),
        }
    }
}

fn serve(door: &Door, stream: TcpStream, post: &mpsc::SyncSender<Message>) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(180)))?;
    let mut input = BufReader::with_capacity(1 << 18, stream.try_clone()?);
    let mut output = stream;
    loop {
        let mut line = String::new();
        if (&mut input).take(4096).read_line(&mut line)? == 0 || door.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let (method, path) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
        let (mut length, mut host) = (0usize, String::new());
        for _ in 0..100 {
            let mut header = String::new();
            (&mut input).take(8192).read_line(&mut header)?;
            let Some((name, value)) = header.split_once(':') else { break };
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(usize::MAX),
                "host" => host = value.trim().into(),
                _ => {}
            }
        }
        let path = path.split('?').next().unwrap_or_default();
        let Some(path) = path.strip_prefix('/').and_then(|p| p.strip_prefix(door.key.as_str())).and_then(|p| p.strip_prefix('/')).filter(|_| host == door.host) else {
            return answer(&mut output, "404 Not Found", "text/plain", b"");
        };
        if length > door.frame_bytes.max(16 << 20) {
            return answer(&mut output, "413 Too Large", "text/plain", b"");
        }
        if method == "GET" {
            if path == "work" {
                answer(&mut output, "200 OK", "application/json", &door.work)?;
            } else if let Some((name, bytes)) = ASSETS.iter().find(|a| a.0 == path) {
                let kind = match name.rsplit('.').next() {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript; charset=utf-8",
                    _ => "font/woff2",
                };
                answer(&mut output, "200 OK", kind, bytes)?;
            } else if let Some((file, kind, id)) = path.strip_prefix("picture/").and_then(|p| door.pictures.get(p)) {
                // The picture is part of the plan by content, so one that changed since must not slip in.
                match std::fs::read(file) {
                    Ok(bytes) if crate::plan::hash(&bytes) == *id => answer(&mut output, "200 OK", kind, &bytes)?,
                    _ => answer(&mut output, "409 Conflict", "text/plain", b"")?,
                }
            } else {
                answer(&mut output, "404 Not Found", "text/plain", b"")?;
            }
            continue;
        }
        let mut body = vec![0; length];
        input.read_exact(&mut body)?;
        let text = |b: &[u8]| serde_json::from_slice::<Value>(b).unwrap_or_default();
        let event = match path.split_once('/').unwrap_or((path, "")) {
            ("frame", n) if length == door.frame_bytes => n.parse().ok().map(|n| Event::Frame(n, body)),
            ("part", id) => Some(Event::Part(id.into(), text(&body))),
            ("done", _) => Some(Event::Done(text(&body))),
            ("failed", _) => Some(Event::Failed(String::from_utf8_lossy(&body).chars().take(600).collect())),
            _ => None,
        };
        let (reply, wait) = mpsc::sync_channel(1);
        let fine = event.is_some_and(|e| post.send((e, reply)).is_ok()) && wait.recv().unwrap_or(false);
        answer(&mut output, if fine { "200 OK" } else { "410 Gone" }, "text/plain", b"")?;
    }
}

fn answer(out: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nContent-Security-Policy: {RULES}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n\r\n", body.len());
    out.write_all(head.as_bytes())?;
    out.write_all(body)
}

struct Browser {
    child: Child,
    home: PathBuf,
    #[cfg(windows)]
    group: isize,
}

impl Browser {
    fn start(address: &str, card: bool) -> Result<Browser> {
        let program = find()?;
        // Its own empty profile, so the person's open browser, history and extensions are never involved.
        let home = std::env::temp_dir().join(format!("producer-film-{}", random_key()));
        std::fs::create_dir(&home).map_err(|e| format!("Cannot make a temporary folder: {e}"))?;
        let mut c = Command::new(&program);
        c.args(["--headless=new", "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--disable-sync", "--disable-background-networking",
            "--disable-component-update", "--disable-default-apps", "--disable-domain-reliability", "--disable-breakpad", "--no-pings", "--mute-audio", "--no-proxy-server",
            "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1", "--disable-background-timer-throttling", "--disable-renderer-backgrounding",
            "--disable-backgrounding-occluded-windows", "--force-color-profile=srgb", "--disable-lcd-text", "--font-render-hinting=none", "--window-size=400,300"]);
        if card {
            c.args(["--ignore-gpu-blocklist", "--enable-gpu", "--use-gl=angle", "--use-angle=d3d11"]);
        } else {
            c.args(["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--disable-gpu-compositing", "--disable-gpu-rasterization"]);
        }
        c.arg(format!("--user-data-dir={}", home.display())).arg(address);
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000 | 0x4000); // no window, below normal priority
        #[cfg(windows)]
        let group = system::group();
        let child = match c.spawn() {
            Ok(child) => child,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&home);
                return Err(format!("Cannot start the browser that draws the film: {e}"));
            }
        };
        #[cfg(windows)]
        unsafe {
            system::AssignProcessToJobObject(group, std::os::windows::io::AsRawHandle::as_raw_handle(&child) as isize);
        }
        Ok(Browser { child, home, #[cfg(windows)] group })
    }
    fn ended(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)) | Err(_))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            system::TerminateJobObject(self.group, 1);
            system::CloseHandle(self.group);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Windows keeps the files of an ended program busy for a moment.
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.home).is_ok() || !self.home.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateJobObjectW(security: *const c_void, name: *const u16) -> isize;
        pub fn SetInformationJobObject(job: isize, class: i32, info: *const c_void, size: u32) -> i32;
        pub fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        pub fn TerminateJobObject(job: isize, code: u32) -> i32;
        pub fn LockFile(file: isize, low: u32, high: u32, count: u32, count_high: u32) -> i32;
        pub fn CloseHandle(handle: isize) -> i32;
        pub fn GetCurrentProcess() -> isize;
    }
    /// A group of programs that Windows ends together, even if this one is stopped by force.
    pub fn group() -> isize {
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION with only KILL_ON_JOB_CLOSE set, at byte 16.
        const SIZE: usize = if cfg!(target_pointer_width = "64") { 144 } else { 112 };
        let mut info = [0u64; SIZE / 8];
        info[2] = 0x2000;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job != 0 {
                SetInformationJobObject(job, 9, info.as_ptr().cast(), SIZE as u32);
            }
            job
        }
    }
}

/// The one graphics card slot that every render on this computer shares (see scripts/studio_look_run.py).
/// Windows frees it even if this program is stopped by force.
pub struct Slot(#[allow(dead_code)] std::fs::File);

impl Slot {
    /// None when another render still holds the card after `wait`.
    pub fn take(wait: Duration) -> Option<Slot> {
        let root = std::env::var_os("LOCALAPPDATA").map(|r| PathBuf::from(r).join("Temp")).unwrap_or_else(std::env::temp_dir);
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(root.join("producer-render.lock")).ok()?;
        let began = Instant::now();
        loop {
            #[cfg(windows)]
            let held = unsafe { system::LockFile(std::os::windows::io::AsRawHandle::as_raw_handle(&file) as isize, 1 << 20, 0, 1, 0) != 0 };
            #[cfg(not(windows))]
            let held = file.try_lock().is_ok();
            if held {
                return Some(Slot(file));
            }
            if began.elapsed() >= wait {
                return None;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Call once at the start of a program that only runs film jobs. The handle stays open until it ends.
pub fn end_children_with_this_process() {
    #[cfg(windows)]
    unsafe {
        system::AssignProcessToJobObject(system::group(), system::GetCurrentProcess());
    }
}
