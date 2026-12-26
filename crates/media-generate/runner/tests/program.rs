//! The runner's own program, as it is started from a terminal. ComfyUI is a stand-in on 127.0.0.1.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{io::Write, path::Path, process::{Command, Stdio}};

fn run(args: &[&str], ask: &str) -> (bool, String, String) {
    let mut p = Command::new(env!("CARGO_BIN_EXE_media-generate-runner")).args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // A program that already refused has closed its input.
    let _ = p.stdin.take().unwrap().write_all(ask.as_bytes());
    let done = p.wait_with_output().unwrap();
    (done.status.success(), String::from_utf8_lossy(&done.stdout).into(), String::from_utf8_lossy(&done.stderr).into())
}

/// The port that `serve` uses, and whether ComfyUI answered there.
fn served(data: &Path, more: &[&str]) -> (Value, Value) {
    let args = [&["serve", "--data", data.to_str().unwrap()], more].concat();
    let (_, out, err) = run(&args, "{\"id\":1,\"action\":\"connections\",\"args\":{}}\n");
    let reply = out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["id"] == 1).unwrap_or_else(|| panic!("no answer: {out} {err}"));
    let c = &reply["result"]["connections"][0];
    (c["port"].clone(), c["state"].clone())
}

#[test]
fn serve_uses_the_port_it_is_given() {
    let c = Comfy::new(good(), Tricks::default());
    let dir = tempfile::tempdir().unwrap();
    let port = c.port.to_string();
    assert_eq!(served(dir.path(), &["--port", &port]), (json!(c.port), json!("ready")));
    assert_eq!(served(dir.path(), &[]).0, 8188, "it is for that run only");
    // It also comes before the port that was saved in Studio, and leaves that one alone.
    let saved = dir.path().join("settings.json");
    std::fs::write(&saved, "{\"port\":9}").unwrap();
    assert_eq!(served(dir.path(), &["--port", &port]), (json!(c.port), json!("ready")));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "{\"port\":9}");
    assert_eq!(served(dir.path(), &[]).0, 9);
}

#[test]
fn a_port_that_cannot_be_used_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_str().unwrap();
    for wrong in ["0", "65536", "-1", "comfy", ""] {
        for args in [vec!["serve", "--data", data, "--port", wrong], vec!["check", "--port", wrong]] {
            let (ok, out, err) = run(&args, "");
            assert_eq!((ok, out.as_str(), err.trim()), (false, "", "Choose a port from 1 to 65535"), "{args:?}");
        }
    }
}
