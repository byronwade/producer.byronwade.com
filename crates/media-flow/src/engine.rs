//! Running one engine: settings in, one JSON answer out, and nothing left running afterwards.
use crate::{list, Result};
use media_core::local_path;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Longest answer that is read. A transcript of a ten-hour recording stays well below it.
const LONGEST: u64 = 512 << 20;

pub struct Engines(Vec<PathBuf>);

impl Engines {
    /// The folder or folders the app gives, or the folder this program is in.
    pub fn new(setting: &Value) -> Result<Engines> {
        let folders = match setting {
            Value::Null => vec![std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).ok_or("Cannot find the engine folder")?],
            Value::String(_) => vec![local_path(setting)?],
            _ => list(setting, "engines")?.iter().map(local_path).collect::<Result<_>>()?,
        };
        Ok(Engines(folders))
    }

    pub fn find(&self, name: &str) -> Result<PathBuf> {
        if name == "media-flow" {
            return std::env::current_exe().map_err(|e| e.to_string());
        }
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        self.0.iter().map(|f| f.join(&file)).find(|p| p.is_file())
            .ok_or_else(|| format!("The engine {name} is not installed. Install or repair LogicCut Studio, then continue. Everything finished so far is kept."))
    }
}

pub enum End {
    Done(Value),
    Failed(String),
    Stopped,
}

pub fn run(exe: &Path, preset: &str, folder: &Path, settings: &Value, minutes: Option<f64>, stop: &dyn Fn() -> bool) -> End {
    let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut c = Command::new(exe);
    c.arg(preset).arg(folder).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return End::Failed(format!("{name} could not be started: {e}")),
    };
    // Engines wait for their settings, so none has started a helper yet and every helper joins the group.
    let group = Group::hold(&child);
    let (mut input, output, errors) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let text = settings.to_string();
    let write = thread::spawn(move || {
        let _ = input.write_all(text.as_bytes());
    });
    let read = thread::spawn(move || {
        let mut all = Vec::new();
        let _ = output.take(LONGEST).read_to_end(&mut all);
        all
    });
    let complain = thread::spawn(move || tail(errors));

    let (started, mut wait) = (Instant::now(), 2);
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Err(e) => break Err(End::Failed(format!("{name} could not be watched: {e}"))),
            Ok(None) if stop() => break Err(End::Stopped),
            Ok(None) if minutes.is_some_and(|m| started.elapsed().as_secs_f64() > m * 60.) => {
                break Err(End::Failed(format!("{name} took longer than the {} minutes this step allows, so it was stopped", minutes.unwrap_or_default())))
            }
            Ok(None) => {
                thread::sleep(Duration::from_millis(wait));
                wait = (wait * 2).min(100);
            }
        }
    };
    if ended.is_err() {
        let _ = child.kill();
    }
    // Ends anything the engine left behind, which would otherwise hold the pipes open for good.
    drop(group);
    let _ = child.wait();
    let _ = write.join();
    let (answer, last) = (read.join().unwrap_or_default(), complain.join().unwrap_or_default());
    let status = match ended {
        Ok(s) => s,
        Err(end) => return end,
    };
    let said = String::from_utf8_lossy(&answer);
    let answer: Value = match serde_json::from_str(said.trim()) {
        Ok(v @ Value::Object(_)) => v,
        _ if status.success() => return End::Failed(format!("{name} finished without a readable answer. Its version may not match this workflow.")),
        _ => {
            let why = if last.is_empty() { String::new() } else { format!(" It said: {last}") };
            return End::Failed(format!("{name} stopped unexpectedly.{why}"));
        }
    };
    if let Some(e) = answer["error"].as_str() {
        return End::Failed(e.into());
    }
    if !status.success() {
        return End::Failed(format!("{name} stopped unexpectedly after it answered, so its result was not used"));
    }
    // The answer and the receipt must be the same thing, or the receipt cannot be trusted later.
    let receipt = std::fs::read(folder.join("receipt.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if receipt.as_ref() != Some(&answer) {
        return End::Failed(format!("{name} left no complete receipt, so its result was not used"));
    }
    End::Done(answer)
}

/// The last words of a program that broke.
fn tail(mut from: impl Read) -> String {
    let (mut kept, mut buffer) = (Vec::new(), [0; 4096]);
    while let Ok(n @ 1..) = from.read(&mut buffer) {
        kept.extend_from_slice(&buffer[..n]);
        let extra = kept.len().saturating_sub(2000);
        kept.drain(..extra);
    }
    let text = String::from_utf8_lossy(&kept);
    text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim().chars().take(300).collect()
}

/// Windows ends everything in this group when the handle closes, even if this program is killed.
struct Group {
    #[cfg(windows)]
    handle: isize,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateJobObjectW(security: *const u8, name: *const u16) -> isize;
    fn SetInformationJobObject(job: isize, class: i32, info: *const u64, size: u32) -> i32;
    fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

impl Group {
    #[cfg(windows)]
    fn hold(child: &Child) -> Group {
        use std::os::windows::io::AsRawHandle;
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION with only KILL_ON_JOB_CLOSE set, at byte 16.
        const SIZE: usize = if cfg!(target_pointer_width = "64") { 144 } else { 112 };
        let mut info = [0u64; SIZE / 8];
        info[2] = 0x2000;
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle != 0 && SetInformationJobObject(handle, 9, info.as_ptr(), SIZE as u32) != 0 {
                AssignProcessToJobObject(handle, child.as_raw_handle() as isize);
            }
            Group { handle }
        }
    }
    #[cfg(not(windows))]
    fn hold(_: &Child) -> Group {
        Group {}
    }
}

#[cfg(windows)]
impl Drop for Group {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe { CloseHandle(self.handle) };
        }
    }
}

/// Which program did the work, by its contents and not only its name.
pub fn identity(name: &str, path: &Path, sum: &str) -> Value {
    json!({"engine": name, "program": path, "sha256": sum})
}
