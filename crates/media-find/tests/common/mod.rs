#![allow(dead_code)]
pub mod paint;

use media_find::{model::{Eyes, Model, Reader, WIDTH}, index, search, suggest};
use serde_json::{json, Value};
use std::{cell::Cell, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// Run the real program, as Studio does.
pub fn program(preset: &str, out: &Path, config: &Value) -> Value {
    command(Command::new(env!("CARGO_BIN_EXE_media-find")), preset, out, config)
}
pub fn command(mut c: Command, preset: &str, out: &Path, config: &Value) -> Value {
    let mut child = c.arg(preset).arg(out).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

/// The database inside an index folder.
pub fn database(index: &Path) -> PathBuf {
    let mut found = std::fs::read_dir(index).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "db"));
    (found.next().unwrap(), assert!(found.next().is_none())).0
}

/// A stand-in that only knows colors, for everything that is not about accuracy. Red things look a
/// little pink, and a little less like people.
pub struct Colors(pub &'static str);
struct Sight;
const NAMES: [&str; 3] = ["red", "green", "blue"];

fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter_mut().for_each(|x| *x /= length);
    v
}
impl Eyes for Sight {
    fn look(&mut self, picture: &[u8]) -> Result<Vec<f32>, String> {
        let mut v = vec![0.01; WIDTH];
        for pixel in picture.chunks_exact(3) {
            let low = *pixel.iter().min().unwrap() as f32;
            for c in 0..3 { v[c] += (pixel[c] as f32 - low) / picture.len() as f32 }
        }
        Ok(unit(v))
    }
}
impl Reader for Sight {
    fn read(&mut self, text: &str) -> Result<Vec<f32>, String> {
        let mut v = vec![0.; WIDTH];
        match NAMES.iter().position(|n| text.contains(n)) {
            Some(c) => v[c] = 1.,
            None => {
                let sum = text.bytes().fold(7usize, |h, b| h.wrapping_mul(31) + b as usize);
                v[3 + sum % 500] = 1.;
                v[3 + sum / 7 % 500] += 0.5;
                if text == "pink" { v[0] = 0.0185 }
                if ["person", "people"].iter().any(|p| text.contains(p)) && !text.contains("no people") { v[0] = 0.0135 }
            }
        }
        Ok(unit(v))
    }
}
impl Model for Colors {
    fn identity(&self) -> &str { self.0 }
    fn eyes(&self, _: usize) -> Result<Box<dyn Eyes>, String> { Ok(Box::new(Sight)) }
    fn reader(&self) -> Result<Box<dyn Reader>, String> { Ok(Box::new(Sight)) }
}

pub struct Bench {
    pub dir: tempfile::TempDir,
    pub index: PathBuf,
    runs: Cell<u32>,
}
impl Bench {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("footage")).unwrap();
        Self { index: dir.path().join("find.lcvisual"), dir, runs: Cell::new(0) }
    }
    pub fn footage(&self, name: &str) -> PathBuf {
        self.dir.path().join("footage").join(name)
    }
    pub fn out(&self) -> PathBuf {
        self.runs.set(self.runs.get() + 1);
        self.dir.path().join(format!("job{}", self.runs.get()))
    }
    fn with(&self, mut config: Value) -> Value {
        config["index"] = json!(self.index);
        if config["paths"] == "footage" { config["paths"] = json!([self.dir.path().join("footage")]) }
        config
    }
    /// With the stand-in model.
    pub fn fake(&self, preset: &str, config: Value) -> Result<Value, String> {
        self.fake_named("colors", preset, config)
    }
    pub fn fake_named(&self, model: &'static str, preset: &str, config: Value) -> Result<Value, String> {
        let open = move |_: &Value| Ok(Box::new(Colors(model)) as Box<dyn Model>);
        let run = match preset { "find-index" => index::run, "find-search" => search::run, "find-suggest" => suggest::run, _ => panic!() };
        let out = self.out();
        std::fs::create_dir(&out).unwrap();
        run(&out, &self.with(config), &open)
    }
    pub fn real(&self, preset: &str, config: Value) -> Value {
        let r = program(preset, &self.out(), &self.with(config));
        assert!(r["error"].is_null(), "{r}");
        r
    }
    pub fn rights(&self, config: Value) -> Value {
        self.real("find-rights", config)
    }
}

/// A plain-color clip with a little movement.
pub fn colored(file: &Path, colors: &[&str], seconds: f64) {
    let graph: String = colors.iter().enumerate().map(|(i, c)| format!("color={c}:s=320x180:r=30:d={seconds},drawbox=x='mod(t*60\\,200)':y=40:w=40:h=40:c=gray:t=fill[v{i}];")).collect();
    let joined: String = (0..colors.len()).map(|i| format!("[v{i}]")).collect();
    ffmpeg(&["-filter_complex", &format!("{graph}{joined}concat=n={}", colors.len()), "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"], file);
}

/// One picture of a plain color.
pub fn picture(file: &Path, color: &str) {
    ffmpeg(&["-f", "lavfi", "-i", &format!("color={color}:s=320x180"), "-frames:v", "1", "-update", "1"], file);
}
pub fn look(b: &Bench) -> Value {
    b.fake("find-index", json!({"paths": "footage"})).unwrap()
}
/// The names of everything suggested for a line about something red.
pub fn suggested(b: &Bench) -> Vec<String> {
    let line = json!([{"text": "It was painted red.", "start": 0., "end": 3.}]);
    let r = b.fake("find-suggest", json!({"lines": line, "per_line": 9})).unwrap();
    let mut n: Vec<_> = r["lines"][0]["suggestions"].as_array().unwrap().iter()
        .map(|s| Path::new(s["file"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned()).collect();
    n.sort();
    n
}
