//! Runs Studio's own movie renderer. There is no second renderer here, on purpose.
use crate::{ff, local_path, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const PLAN: &str = include_str!("plan.py");
const MISSING: &str = "Studio's movie renderer was not found. Set renderer to the full path of studio_movie.py.";

pub struct Renderer {
    script: PathBuf,
    python: PathBuf,
    /// Which renderer made the frame, so it can be compared with the one that makes the export.
    pub sha256: String,
}

fn beside(names: &[&str]) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).take(6).flat_map(|root| names.iter().map(move |n| root.join(n))).find(|p| p.is_file())
}

impl Renderer {
    pub fn find(config: &Value) -> Result<Self> {
        let given = |key: &str, var: &str| -> Result<Option<PathBuf>> {
            match &config[key] {
                Value::Null => Ok(std::env::var_os(var).map(PathBuf::from)),
                v => local_path(v).map(Some),
            }
        };
        let script = given("renderer", "STUDIO_MOVIE_RENDERER")?.or_else(|| beside(&["scripts/studio_movie.py"])).ok_or(MISSING)?;
        let python = given("python", "PRODUCER_PYTHON")?
            .or_else(|| beside(&["bin/python/python.exe", ".runtime/Scripts/python.exe", "bin/python3", ".runtime/bin/python3"]))
            .unwrap_or_else(|| if cfg!(windows) { "python".into() } else { "python3".into() });
        let bytes = std::fs::read(&script).map_err(|_| MISSING)?;
        let sha256 = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self { script, python, sha256 })
    }

    fn command(&self, folder: &Path) -> Command {
        let mut c = Command::new(&self.python);
        c.args(["-I", "-B", "-X", "utf8"]).current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        c.env_remove("FFREPORT").env_remove("AV_LOG_FORCE_COLOR");
        for (name, var) in [("ffmpeg", "STUDIO_FFMPEG"), ("ffprobe", "STUDIO_FFPROBE")] {
            // The same FFmpeg that this program reads the result with.
            c.env(var, ff::command(name).get_program());
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
        c
    }

    fn talk(&self, mut c: Command, request: &Value, limit: Duration) -> Result<Value> {
        let mut child = c.spawn().map_err(|_| "Python was not found. Studio's movie renderer needs it.")?;
        let (mut to, mut from) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let text = request.to_string();
        let writer = std::thread::spawn(move || to.write_all(text.as_bytes()));
        let reader = std::thread::spawn(move || {
            let mut all = Vec::new();
            from.read_to_end(&mut all).map(|_| all)
        });
        let begun = Instant::now();
        while child.try_wait().map_err(|e| e.to_string())?.is_none() {
            if begun.elapsed() > limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The movie renderer took too long and was stopped.".into());
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let _ = writer.join();
        let bytes = reader.join().map_err(|_| "Could not read the renderer's answer")?.map_err(|e| e.to_string())?;
        // It reports its own errors with exit code 0.
        let answer: Value = serde_json::from_slice(&bytes).map_err(|_| "The movie renderer stopped without an answer.")?;
        match answer["error"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(answer),
        }
    }

    /// What this export would use, decided by the renderer's own rules. Reads no media.
    pub fn plan(&self, folder: &Path, movie: &Value, paths: &Map<String, Value>, profile: &str, options: &Value) -> Result<Value> {
        let mut c = self.command(folder);
        c.args(["-c", PLAN]).arg(&self.script);
        self.talk(c, &json!({"do": "plan", "movie": movie, "paths": paths, "profile": profile, "options": options}), Duration::from_secs(180))
    }

    /// What the renderer's own reader says about these files now.
    pub fn inspect(&self, folder: &Path, files: &[(String, String)]) -> Result<Vec<Value>> {
        let mut all = Vec::new();
        for part in files.chunks(32) {
            let mut c = self.command(folder);
            c.arg(&self.script);
            let entries: Vec<_> = part.iter().map(|(id, path)| json!({"id": id, "path": path, "thumb": false})).collect();
            let mut found = self.talk(c, &json!({"action": "inspect", "args": {"entries": entries}}), Duration::from_secs(900))?;
            if let Value::Array(rows) = found["entries"].take() {
                all.extend(rows);
            }
        }
        Ok(all)
    }

    /// Render a part of the edit in its own new folder, as the whole export would.
    pub fn render(&self, folder: &Path, export: &Export, render: (&str, Value), limit: Duration) -> Result<Made> {
        std::fs::create_dir(folder).map_err(|e| format!("Cannot make a private folder for this check: {e}"))?;
        let mut c = self.command(folder);
        c.args(["-c", PLAN]).arg(&self.script);
        let request = json!({"do": "render", "movie": export.movie, "paths": export.paths, "profile": export.profile, "options": export.options,
            "render": {"profile": render.0, "options": render.1}});
        let made = self.talk(c, &request, limit)?;
        let name = made["name"].as_str().ok_or("The movie renderer gave no file name")?;
        Ok(Made { file: folder.join(name), color_unsure: made["color_unsure"] == true })
    }
}

pub struct Made {
    pub file: PathBuf,
    /// The export mixes footage with different color labels, and how it will mix them is not known.
    pub color_unsure: bool,
}

/// The export that a check stands in for.
pub struct Export<'a> {
    pub movie: &'a Value,
    pub paths: &'a Map<String, Value>,
    pub profile: &'a str,
    pub options: &'a Value,
}

#[cfg(windows)]
mod system {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> isize;
        pub fn CreateJobObjectW(security: *const u8, name: *const u16) -> isize;
        pub fn SetInformationJobObject(job: isize, class: i32, info: *const u64, size: u32) -> i32;
        pub fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
    }
}

/// Stop the renderer and FFmpeg when this program is stopped. Only for the command line: it covers the whole process.
pub fn stop_children_with_this_process() {
    #[cfg(windows)]
    unsafe {
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION with only KILL_ON_JOB_CLOSE set, at byte 16.
        // The handle stays open until the process ends, and Windows closes it then.
        const SIZE: usize = if cfg!(target_pointer_width = "64") { 144 } else { 112 };
        let mut info = [0u64; SIZE / 8];
        info[2] = 0x2000;
        let job = system::CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job != 0 && system::SetInformationJobObject(job, 9, info.as_ptr(), SIZE as u32) != 0 {
            system::AssignProcessToJobObject(job, system::GetCurrentProcess());
        }
    }
}
