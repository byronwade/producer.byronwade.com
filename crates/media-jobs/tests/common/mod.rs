#![allow(dead_code)]
use std::{path::PathBuf, process::Command};

pub fn engine() -> PathBuf {
    let file = PathBuf::from(env!("CARGO_BIN_EXE_media-jobs")).with_file_name("examples").join("fake_engine.exe");
    assert!(file.is_file(), "run: cargo build --examples (a plain cargo test does it for you)");
    file
}
/// Asks the kernel whether the process has ended.
pub fn alive(pid: u32) -> bool {
    media_jobs::process::priority_class(pid).is_some()
}
/// The program a process is running, or None once it has ended.
pub fn program(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    if !alive(pid) { return None }
    let (mut name, mut length) = ([0u16; 1024], 1024);
    let ok = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() { return None }
        let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut length);
        CloseHandle(process);
        ok
    };
    // Unknown is not the same as gone.
    Some(if ok == 0 { PathBuf::from("unknown") } else { std::ffi::OsString::from_wide(&name[..length as usize]).into() })
}
/// By program as well as id: Windows soon gives an ended engine's id to something else.
pub fn runs(pid: u32, engine: &Path) -> bool {
    program(pid).is_some_and(|p| p.file_name() == engine.file_name())
}
/// PowerShell's process list, as an outside check: the ids of everything running this program.
pub fn listed(program: &std::path::Path) -> String {
    let name = program.file_stem().unwrap().to_string_lossy();
    // The count of all processes proves the list itself was read.
    let script = format!("$p = Get-Process; $p.Count; ($p | Where-Object Name -eq '{name}').Id");
    let o = Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    let (count, found) = text.split_once('\n').expect("a process list");
    assert!(count.trim().parse::<u32>().unwrap() > 20);
    found.split_whitespace().collect::<Vec<_>>().join(" ")
}

use media_jobs::{Job, Kind, Queue, Settings, State};
use serde_json::{json, Value};
use std::{path::Path, time::{Duration, Instant}};

/// Settings for tests: quick retries, and no opinion about this PC's free space.
pub fn quick() -> Settings {
    Settings { first_delay_seconds: 0.05, keep_free_bytes: 0, total: 4, limits: [(Kind::Decode, 4), (Kind::Render, 1), (Kind::Gpu, 1), (Kind::Speech, 1)].into(), ..Settings::default() }
}
pub fn job(preset: &str, config: Value) -> Job {
    Job { cache: true, ..Job::new(engine().to_str().unwrap(), preset, config) }
}
pub fn find(q: &Queue, id: u64) -> Value {
    q.snapshot()["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id).unwrap_or_else(|| panic!("no job {id}")).clone()
}
pub fn state(q: &Queue, id: u64) -> State {
    serde_json::from_value(find(q, id)["state"].clone()).unwrap()
}
pub fn until(what: &str, mut test: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !test() {
        assert!(begin.elapsed() < Duration::from_secs(120), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(3));
    }
}
pub fn done(q: &Queue) {
    // However slow the PC is, something must end every two minutes.
    let over = || q.snapshot()["jobs"].as_array().unwrap().iter().filter(|j| j["ended_ms"].is_u64()).count();
    let mut before = over();
    while !q.wait_idle(Duration::from_secs(120)) {
        let now = over();
        assert!(now > before, "nothing ended for two minutes, {now} are done: {}", q.snapshot());
        before = now;
    }
}
/// True once `test` holds, false when `seconds` have passed.
pub fn within(seconds: u64, mut test: impl FnMut() -> bool) -> bool {
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(seconds) {
        if test() { return true }
        std::thread::sleep(Duration::from_millis(3));
    }
    false
}
pub fn to(output: PathBuf, preset: &str, config: Value) -> Job {
    Job { cache: false, output: Some(output), ..job(preset, config) }
}
/// The folder a job's result is in.
pub fn made(q: &Queue, id: u64) -> PathBuf {
    find(q, id)["folder"].as_str().expect("a result folder").into()
}
pub fn over(q: &Queue, id: u64) -> bool {
    find(q, id)["ended_ms"].is_u64()
}
pub fn junction(link: &Path, target: &Path) {
    let done = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(done.status.success(), "{done:?}");
}
/// What the engines themselves wrote: (start or end, tag, process).
pub fn log(file: &Path) -> Vec<(String, String, u32)> {
    std::fs::read_to_string(file).unwrap_or_default().lines().map(|l| {
        let p: Vec<_> = l.split(' ').collect();
        (p[0].into(), p[1].into(), p[2].parse().unwrap())
    }).collect()
}
pub fn tagged(tag: impl ToString, file: &Path, seconds: f64) -> Value {
    json!({"tag": tag.to_string(), "log": file, "seconds": seconds})
}

/// The real program, driven the way Studio would drive it.
pub struct Program {
    pub child: std::process::Child,
    pub lines: std::sync::mpsc::Receiver<Value>,
}
impl Program {
    pub fn start(folder: &Path, extra: &[&str]) -> Program {
        use std::{io::BufRead, process::Stdio};
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-jobs")).arg("serve").arg(folder).args(extra)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        let (send, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || for l in out.lines().map_while(Result::ok) {
            // A kill can cut the last line short.
            if let Ok(v) = serde_json::from_str(&l) { let _ = send.send(v); }
        });
        Program { child, lines }
    }
    pub fn say(&mut self, command: Value) -> bool {
        use std::io::Write;
        self.child.stdin.as_mut().unwrap().write_all(format!("{command}\n").as_bytes()).is_ok()
    }
    pub fn reply(&self) -> Value {
        self.wait(|e| e["event"] == "reply")
    }
    pub fn wait(&self, test: impl Fn(&Value) -> bool) -> Value {
        let (begin, mut others) = (Instant::now(), Vec::new());
        loop {
            let left = Duration::from_secs(120).saturating_sub(begin.elapsed());
            match self.lines.recv_timeout(left) {
                Ok(v) if test(&v) => return v,
                Ok(v) => others.push(v),
                Err(e) => panic!("no such event in 120 s ({e}), but {others:?}"),
            }
        }
    }
}
/// A small repeatable source of chance.
pub fn chance(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13; *seed ^= *seed >> 7; *seed ^= *seed << 17;
    *seed
}
/// Every file below a folder with its contents, to prove nothing changed.
pub fn contents(folder: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    for item in std::fs::read_dir(folder).unwrap().flatten() {
        let p = item.path();
        if p.is_dir() { all.extend(contents(&p)) } else { all.insert(p.clone(), std::fs::read(&p).unwrap()); }
    }
    all
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// Rewrite a saved job list as an earlier moment would have left it. Return false to drop a line.
pub fn rewrite(list: &Path, mut change: impl FnMut(&mut Value) -> bool) {
    use sha2::Digest;
    let mut text = String::new();
    for line in std::fs::read_to_string(list).unwrap().lines() {
        let mut v: Value = serde_json::from_str(&line[17..]).unwrap();
        if change(&mut v) {
            let body = v.to_string();
            let sum: String = sha2::Sha256::digest(body.as_bytes())[..8].iter().map(|b| format!("{b:02x}")).collect();
            text += &format!("{sum} {body}\n");
        }
    }
    std::fs::write(list, text).unwrap();
}
