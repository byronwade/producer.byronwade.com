#![allow(dead_code)]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

pub struct Bench {
    pub home: tempfile::TempDir,
    pub engines: PathBuf,
    pub run: PathBuf,
}

static JOB: AtomicU32 = AtomicU32::new(0);

pub fn start(preset: &str, out: &Path, config: &Value) -> Child {
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-flow")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    c
}

pub fn finish(c: Child) -> Value {
    let out = c.wait_with_output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text} {}", String::from_utf8_lossy(&out.stderr)))
}

impl Bench {
    /// A folder of stand-in engines under the names given.
    pub fn new(names: &[&str]) -> Bench {
        let home = tempfile::tempdir().unwrap();
        let engines = home.path().join("engines");
        fs::create_dir(&engines).unwrap();
        let from = Path::new(env!("CARGO_BIN_EXE_media-flow")).parent().unwrap().join("examples").join(format!("stand-in{}", std::env::consts::EXE_SUFFIX));
        assert!(from.is_file(), "Build the stand-in first: cargo build --example stand-in");
        for n in names {
            let to = engines.join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
            fs::copy(&from, &to).unwrap();
        }
        let run = home.path().join("run");
        Bench { engines, run, home }
    }

    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let p = self.home.path().join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }

    /// A recording with a sound track in which nothing can be heard.
    pub fn silent(&self, name: &str) -> PathBuf {
        let p = self.home.path().join(name);
        media_core::ff::ffmpeg(|c| { c.args(["-f", "lavfi", "-i", "anullsrc=d=2"]).arg(&p); }).unwrap();
        p
    }

    pub fn out(&self) -> PathBuf {
        self.home.path().join(format!("job-{}", JOB.fetch_add(1, Ordering::Relaxed)))
    }

    pub fn job(&self, preset: &str, config: Value) -> Value {
        finish(start(preset, &self.out(), &config))
    }

    pub fn behave(&self, v: Value) {
        fs::write(self.engines.join("behave.json"), v.to_string()).unwrap();
    }

    /// Settings for flow-run in this bench.
    pub fn ask(&self, extra: Value) -> Value {
        let mut v = json!({"run": self.run, "engines": self.engines});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    }

    /// Show the plan, agree to it, and run.
    pub fn go(&self, recipe: &Value, inputs: &Value) -> Value {
        let mut ask = self.ask(json!({"recipe": recipe, "inputs": inputs}));
        let plan = self.job("flow-plan", ask.clone());
        ask["plan"] = plan["plan"].clone();
        assert!(ask["plan"].is_string(), "{plan}");
        let v = self.job("flow-run", ask);
        assert!(v["status"].is_string(), "{v:#}");
        v
    }

    pub fn again(&self) -> Value {
        self.job("flow-run", self.ask(json!({})))
    }

    pub fn decide(&self, waiting: &Value, extra: Value) -> Value {
        assert_eq!(waiting["status"], "waiting", "{:#}", waiting["message"]);
        let mut d = json!({"step": waiting["review"]["step"], "shown": waiting["review"]["shown"], "approve": true});
        d.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.job("flow-run", self.ask(json!({"decisions": [d]})))
    }

    /// Presets the stand-ins were really started with, since the last call.
    pub fn calls(&self) -> Vec<String> {
        let file = self.engines.join("calls.jsonl");
        let text = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::remove_file(file);
        text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["preset"].as_str().unwrap().to_string()).collect()
    }
}

pub fn state<'a>(v: &'a Value, step: &str) -> &'a str {
    v["steps"].as_array().unwrap().iter().find(|s| s["step"] == step).unwrap()["state"].as_str().unwrap()
}

/// Every file in a folder with its contents.
pub fn everything(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all: Vec<_> = media_flow::files::walk(folder).into_iter().map(|p| { let b = fs::read(&p).unwrap(); (p, b) }).collect();
    all.sort();
    all
}

pub fn recipe_of(inputs: Value, steps: Value, results: Value) -> Value {
    json!({"format": "logiccut.recipe/1", "id": "review", "name": "Review", "about": "For tests", "inputs": inputs, "steps": steps, "results": results})
}

/// Transcribe one recording, look at another one, then render the first.
pub fn three_steps() -> Value {
    recipe_of(
        json!({"a": {"label": "First", "type": "file", "required": true}, "b": {"label": "Second", "type": "file", "required": true}}),
        json!([
            {"id": "listen", "title": "Listen", "engine": "media-transcript", "preset": "transcribe", "settings": {"source": {"$": "inputs.a"}}, "creates": "Words"},
            {"id": "look", "title": "Look", "engine": "media-tools", "preset": "qc", "settings": {"file": {"$": "inputs.b"}}, "creates": "Checks"},
            {"id": "build", "title": "Build", "engine": "media-deliver", "preset": "project-render", "settings": {"project": {"clip": {"$": "inputs.a"}}}, "creates": "A video"}
        ]),
        json!([{"label": "Video", "from": {"$": "steps.build.output"}}]),
    )
}

/// Agree to the plan and start, without waiting for the end.
pub fn begin(b: &Bench, recipe: &Value, inputs: &Value) -> Child {
    let mut ask = b.ask(json!({"recipe": recipe, "inputs": inputs}));
    ask["plan"] = b.job("flow-plan", ask.clone())["plan"].clone();
    start("flow-run", &b.out(), &ask)
}

pub fn until(what: &str, ok: impl Fn() -> bool) {
    let clock = Instant::now();
    while !ok() {
        assert!(clock.elapsed() < Duration::from_secs(60), "waited too long for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

pub fn started(b: &Bench, preset: &str) -> bool {
    fs::read_to_string(b.engines.join("calls.jsonl")).unwrap_or_default().contains(&format!("\"preset\":\"{preset}\""))
}

/// One step with an approval that offers clips to pick from and a brief to adjust.
pub fn picking() -> Value {
    recipe_of(
        json!({"film": {"label": "Film", "type": "file", "required": true}, "brief": {"label": "Topic", "type": "text", "default": "boats"}}),
        json!([{"id": "pick", "title": "Pick", "engine": "media-assemble", "preset": "selects", "creates": "A sequence",
            "settings": {"takes": [{"file": {"$": "inputs.film"}}], "brief": {"$": "inputs.brief"}},
            "approve": {"question": "Good?", "show": [{"label": "Clips", "value": {"$": "result.timeline.clips"}}], "adjust": ["brief"],
                "choices": {"clips": {"label": "Clips", "type": "list", "default": {"$": "result.timeline.clips"}, "only_from": {"$": "result.timeline.clips"}}}}}]),
        json!([{"label": "Sequence", "from": {"$": "steps.pick.timeline"}}]),
    )
}
