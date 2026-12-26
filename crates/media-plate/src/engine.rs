//! Running the mask tool: settings in, one JSON answer out, and nothing left running afterwards.
use crate::{read_json, Result};
use serde_json::Value;
use std::{io::Write, path::{Path, PathBuf}, process::{Child, Command, Stdio}};

/// The program, in the folder the app gives or beside this one.
pub fn find(folder: &Value, name: &str) -> Result<PathBuf> {
    let folder = match folder {
        Value::Null => std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).ok_or("Cannot find the engine folder")?,
        _ => media_core::local_path(folder)?,
    };
    let file = folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if file.is_file() { Ok(file) } else { Err(format!("The engine {name} is not installed there. Give a finished mask instead, or repair LogicCut Studio.")) }
}

pub fn run(exe: &Path, preset: &str, folder: &Path, settings: &Value) -> Result<Value> {
    let name = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut c = Command::new(exe);
    c.arg(preset).arg(folder).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    let mut child = c.spawn().map_err(|e| format!("{name} could not be started: {e}"))?;
    // It waits for its settings, so it has started no helper yet and every helper joins the group.
    let group = Group::hold(&child);
    let mut input = child.stdin.take().unwrap();
    let text = settings.to_string();
    let send = std::thread::spawn(move || { let _ = input.write_all(text.as_bytes()); });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = send.join();
    drop(group);
    let answer: Value = serde_json::from_slice(&out.stdout).map_err(|_| format!("{name} stopped without an answer"))?;
    if let Some(e) = answer["error"].as_str() {
        return Err(e.into());
    }
    // The answer and the receipt must be the same thing, or the receipt cannot be trusted later.
    if !out.status.success() || read_json(&folder.join("receipt.json")).ok().as_ref() != Some(&answer) {
        return Err(format!("{name} left no complete receipt, so its result was not used"));
    }
    Ok(answer)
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
