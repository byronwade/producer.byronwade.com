#![allow(dead_code)]
use serde_json::{json, Value};
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    timed(preset, out, config).0
}

/// The result, and the processor seconds the job used. Clock time says more about what else the PC
/// is doing at that moment.
pub fn timed(preset: &str, out: &Path, config: Value) -> (Value, f64) {
    let start = std::time::Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-script"))
        .arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let mut text = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut text).unwrap();
    child.wait().unwrap();
    let used = processor(&child).unwrap_or(start.elapsed().as_secs_f64());
    (serde_json::from_slice(&text).unwrap(), used)
}

#[cfg(windows)]
fn processor(child: &std::process::Child) -> Option<f64> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetProcessTimes(process: *mut std::ffi::c_void, made: *mut u64, ended: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    }
    let mut t = [0u64; 4];
    let [made, ended, kernel, user] = &mut t;
    // SAFETY: the handle lives as long as the child, and each FILETIME is eight bytes.
    let ok = unsafe { GetProcessTimes(child.as_raw_handle(), made, ended, kernel, user) } != 0;
    ok.then(|| (t[2] + t[3]) as f64 / 1e7)
}
#[cfg(not(windows))]
fn processor(_: &std::process::Child) -> Option<f64> {
    None
}

/// A temporary folder that hands out new job folders.
pub struct Bench {
    pub dir: tempfile::TempDir,
    count: std::cell::Cell<usize>,
}

impl Bench {
    pub fn new() -> Self {
        Bench { dir: tempfile::tempdir().unwrap(), count: Default::default() }
    }
    pub fn file(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let p = self.dir.path().join(name);
        fs::write(&p, text).unwrap();
        p
    }
    /// The result, and the path of its receipt.
    pub fn run(&self, preset: &str, config: Value) -> (Value, PathBuf) {
        self.count.set(self.count.get() + 1);
        let out = self.dir.path().join(format!("job {}", self.count.get()));
        let r = job(preset, &out, config);
        (r, out.join("receipt.json"))
    }
    /// Like `ok`, with the processor seconds in place of the receipt's result.
    pub fn time(&self, preset: &str, config: Value) -> ((Value, PathBuf), f64) {
        self.count.set(self.count.get() + 1);
        let out = self.dir.path().join(format!("job {}", self.count.get()));
        let (r, used) = timed(preset, &out, config);
        assert!(r["error"].is_null(), "{}", r["error"]);
        ((r, out.join("receipt.json")), used)
    }
    pub fn ok(&self, preset: &str, config: Value) -> (Value, PathBuf) {
        let r = self.run(preset, config);
        assert!(r.0["error"].is_null(), "{}", r.0["error"]);
        r
    }
    pub fn text(&self, name: &str, text: &str) -> Value {
        let file = self.file(name, text);
        self.ok("script-parse", json!({"file": file})).0
    }
}

pub fn list(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap_or_else(|| panic!("not a list: {v}"))
}
pub fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not text: {v}"))
}
pub fn pages(set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pages").join(set)
}
/// The words at a line and column of a file, read without this crate's code.
pub fn at<'a>(source: &'a str, line: &Value, column: &Value) -> &'a str {
    let l = source.split('\n').nth(line.as_u64().unwrap() as usize - 1).unwrap();
    let i = l.char_indices().nth(column.as_u64().unwrap() as usize - 1).unwrap().0;
    &l[i..]
}
