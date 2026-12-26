//! The real engines on a ten-minute recording. They must have been built already, and it takes
//! minutes: cargo test --test engines -- --ignored --nocapture
mod common;
use common::*;
use media_jobs::{Job, Queue};
use serde_json::{json, Value};
use std::{fs, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, thread::sleep, time::{Duration, Instant}};

fn direct(engine: &Path, preset: &str, out: &Path, config: &Value) -> Value {
    let mut c = Command::new(engine).arg(preset).arg(out).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    write!(c.stdin.take().unwrap(), "{config}").unwrap();
    serde_json::from_slice(&c.wait_with_output().unwrap().stdout).unwrap()
}
/// Processor seconds of every ffmpeg started from our own copy, as Windows counts them, or None if there are none.
fn ffmpeg_time(folder: &Path) -> Option<f64> {
    let script = format!("(Get-Process ffmpeg -ErrorAction SilentlyContinue | Where-Object Path -like '{}*' | Measure-Object CPU -Sum).Sum", folder.display());
    let o = Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse().ok()
}
fn receipt(job: &Value) -> Value {
    serde_json::from_slice(&fs::read(Path::new(job["folder"].as_str().unwrap()).join("receipt.json")).unwrap()).unwrap()
}

#[test]
#[ignore = "needs the other engines built, and minutes"]
fn real_engines_yield_survive_a_kill_and_give_the_same_results() {
    let d = tempfile::tempdir().unwrap();
    let engines = d.path().join("engines");
    fs::create_dir(&engines).unwrap();
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for name in ["media-tools", "media-proxy"] {
        let built = ["release", "debug"].iter().map(|b| crates.join(format!("{name}/target/{b}/{name}.exe"))).find(|p| p.is_file());
        fs::copy(built.unwrap_or_else(|| panic!("build {name} first")), engines.join(format!("{name}.exe"))).unwrap();
    }
    for name in ["ffmpeg", "ffprobe"] {
        let o = Command::new("where").arg(name).output().unwrap();
        fs::copy(String::from_utf8_lossy(&o.stdout).lines().next().unwrap(), engines.join(format!("{name}.exe"))).unwrap();
    }
    let source = d.path().join("recording.mp4");
    let begin = Instant::now();
    common::ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=600", "-f", "lavfi", "-i", "sine=f=220:d=600,volume='0.03+0.05*abs(sin(t*2))':eval=frame",
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "30", "-c:a", "aac"], &source);
    println!("made a 10 minute 720p recording, {} MB, in {:?}", fs::metadata(&source).unwrap().len() >> 20, begin.elapsed());
    let before = fs::read(&source).unwrap();

    let work = [("loudness", json!({"file": source})), ("shots", json!({"file": source}))];
    let mut alone = Vec::new();
    for (preset, config) in &work {
        let begin = Instant::now();
        alone.push(direct(&engines.join("media-tools.exe"), preset, &d.path().join(format!("direct-{preset}")), config));
        println!("{preset} alone: {:.1} s", begin.elapsed().as_secs_f64());
    }

    let folder = d.path().join("queue");
    let start = || {
        let mut p = Program::start(&folder, &[]);
        p.say(json!({"do": "settings", "settings": {"engines": engines, "keep_free_bytes": 0, "limits": {"decode": 2}}}));
        assert_eq!(p.reply()["ok"], true);
        p
    };
    let mut p = start();
    let proxy = d.path().join("proxy");
    let mut jobs: Vec<Value> = work.iter().map(|(preset, config)| json!({"engine": "media-tools", "preset": preset, "config": config, "cache": true})).collect();
    jobs.push(json!({"engine": "media-proxy", "preset": "proxy-make", "config": {"source": source, "threads": 2, "gpu": false}, "kind": "render", "output": proxy}));
    let begin = Instant::now();
    p.say(json!({"do": "add", "jobs": jobs}));
    assert_eq!(p.reply()["ids"], json!([1, 2, 3]));
    common::until("ffmpeg to work", || ffmpeg_time(&engines).is_some_and(|t| t > 1.));

    // A recording starts.
    p.say(json!({"do": "busy", "on": true}));
    let yielded = p.reply();
    let a = ffmpeg_time(&engines);
    sleep(Duration::from_secs(5));
    let b = ffmpeg_time(&engines);
    println!("busy: {yielded}; ffmpeg processor seconds {a:?} then {b:?} five seconds later");
    assert!(a.is_some() && a == b);
    p.say(json!({"do": "busy", "on": false}));
    common::until("ffmpeg to go on", || ffmpeg_time(&engines).is_none_or(|t| t > b.unwrap()));

    // Studio is killed in the middle.
    p.child.kill().unwrap();
    p.child.wait().unwrap();
    common::until("ffmpeg to end", || ffmpeg_time(&engines).is_none());
    let mut p = start();
    // One may have finished just before the kill, and only the list tells.
    p.say(json!({"do": "list"}));
    let list = p.reply()["snapshot"]["jobs"].clone();
    println!("after the kill: {:?}", list.as_array().unwrap().iter().map(|j| j["state"].to_string()).collect::<Vec<_>>());
    let mut ended: Vec<Value> = list.as_array().unwrap().iter().filter(|j| j["state"] == "finished").cloned().collect();
    p.say(json!({"do": "finish"}));
    while ended.len() < 3 {
        let e = p.lines.recv_timeout(Duration::from_secs(400)).unwrap();
        match e["change"].as_str() {
            Some("finished") if ended.iter().all(|j| j["id"] != e["job"]["id"]) => ended.push(e["job"].clone()),
            Some("failed") => panic!("{e}"),
            Some("retrying") => println!("{e}"),
            _ => {}
        }
    }
    println!("all three through the queue, with 5 s held and one kill: {:.1} s", begin.elapsed().as_secs_f64());
    ended.sort_by_key(|j| j["id"].as_u64());
    for j in &ended { println!("  {} attempt {}, {} s active", j["preset"], j["attempt"], j["active_seconds"]) }
    let (loud, shots) = (receipt(&ended[0]), receipt(&ended[1]));
    let bytes = |v: &Value| fs::read(PathBuf::from(v["output"].as_str().unwrap())).unwrap();
    assert!(bytes(&loud) == bytes(&alone[0]), "the same sound to the byte");
    assert_eq!(shots["boundaries"], alone[1]["boundaries"]);
    assert!(proxy.join("receipt.json").is_file());
    assert!(fs::read(&source).unwrap() == before);
    assert!(p.child.wait().unwrap().success());
}

#[test]
#[ignore = "needs media-tools built"]
fn a_file_named_disk_full_is_not_a_full_disk_to_a_real_engine() {
    let d = tempfile::tempdir().unwrap();
    let real = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("media-tools").join("target/debug/media-tools.exe");
    let q = Queue::open(&d.path().join("queue"), Some(quick()), false).unwrap();
    for name in ["plain.mp4", "disk full.mp4"] {
        let source = d.path().join(name);
        fs::write(&source, b"not a video").unwrap();
        let id = q.add(vec![Job { engine: real.to_str().unwrap().into(), cache: true, ..Job::new("", "loudness", json!({"file": source})) }]).unwrap()[0];
        assert!(within(30, || over(&q, id)));
        println!("{name}: {} tries, {}", find(&q, id)["attempt"], find(&q, id)["message"]);
        assert_eq!(find(&q, id)["attempt"], 1);
    }
}
