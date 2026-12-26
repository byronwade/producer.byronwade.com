#![allow(dead_code)]
//! Small made-up footage, and Studio's real renderer called without this crate's help.
pub mod stage;
use serde_json::{json, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

pub fn low(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(c, 0x0800_0000 | 0x4000);
    c
}

/// The renderer from this checkout, or from the branch that holds it until they are merged.
pub fn renderer() -> PathBuf {
    static AT: OnceLock<PathBuf> = OnceLock::new();
    AT.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let own = std::path::absolute(root.join("scripts/studio_movie.py")).unwrap();
        if own.is_file() { return own }
        let out = Command::new("git").arg("-C").arg(&root).args(["show", "app/connect-tools:scripts/studio_movie.py"]).output().expect("git is needed to find the renderer");
        assert!(out.status.success() && out.stdout.len() > 10_000, "scripts/studio_movie.py is not here and not on app/connect-tools. These tests need the real renderer.");
        let folder = std::env::temp_dir().join(format!("media-check-renderer-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("studio_movie.py");
        std::fs::write(&file, out.stdout).unwrap();
        file
    }).clone()
}

pub fn ffmpeg(args: &[&str]) {
    let mut c = Command::new("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-n", "-threads", "2"]).args(args);
    let out = low(&mut c).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Studio's worker, exactly as the app starts it.
pub fn worker(folder: &Path, request: &Value) -> Value {
    std::fs::create_dir_all(folder).unwrap();
    let mut c = Command::new("python");
    c.args(["-I", "-B", "-X", "utf8"]).arg(renderer()).current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = low(&mut c).spawn().unwrap();
    child.stdin.take().unwrap().write_all(request.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)))
}

/// A movie under construction, with the stamps that Studio keeps for each file.
pub struct Film {
    pub folder: PathBuf,
    pub movie: Value,
    pub entries: Vec<Value>,
}

impl Film {
    pub fn new(folder: &Path, w: u32, h: u32, rate: &str) -> Self {
        let tracks = json!([{"id": "v", "role": "picture"}, {"id": "v2", "role": "picture"}, {"id": "x", "role": "title"}, {"id": "a", "role": "dialogue"}, {"id": "m", "role": "music"}]);
        Film { folder: folder.into(), entries: vec![], movie: json!({"format": "logiccut.movie/1", "title": "Test", "rate": rate, "width": w, "height": h, "tracks": tracks, "assets": [], "clips": []}) }
    }

    /// Add a file the way Studio does: its own reader looks at it first.
    pub fn asset(&mut self, id: &str, file: &Path) {
        let mut found = worker(&self.folder.join("inspect"), &json!({"action": "inspect", "args": {"entries": [{"id": id, "path": file, "thumb": false}]}}));
        let row = found["entries"][0].take();
        assert!(row["error"].is_null(), "{row}");
        self.movie["assets"].as_array_mut().unwrap().push(row);
        self.entries.push(json!({"id": id, "path": file}));
    }

    pub fn clip(&mut self, c: Value) {
        self.movie["clips"].as_array_mut().unwrap().push(c);
    }

    pub fn export(&self, name: &str, profile: &str, options: Value) -> PathBuf {
        let folder = self.folder.join(name);
        let made = worker(&folder, &json!({"action": "render", "args": {"movie": self.movie, "entries": self.entries, "profile": profile, "options": options}}));
        folder.join(made["name"].as_str().unwrap_or_else(|| panic!("{made}")))
    }

    pub fn settings(&self) -> Value {
        json!({"movie": self.movie, "entries": self.entries, "renderer": renderer()})
    }
}

/// Every frame of a file as RGB, read by FFmpeg alone.
pub fn pixels(file: &Path, w: usize, h: usize) -> Vec<Vec<u8>> {
    let mut c = Command::new("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2", "-i"]).arg(file).args(["-map", "0:V:0", "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]);
    let out = low(&mut c).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    out.stdout.chunks_exact(w * h * 3).map(<[u8]>::to_vec).collect()
}

/// Average difference per value, 0 to 255.
pub fn far(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / a.len() as f64
}

pub fn check(preset: &str, out: &Path, config: &Value) -> Result<Value, String> {
    media_core::run(media_check::JOBS, preset, out, config)
}
