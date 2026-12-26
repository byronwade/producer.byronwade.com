//! The story behind a film made with AI: its plan, its bible, the requests built from them,
//! and every version ever made. See CONTRACT.md.
//!
//! This crate opens no network connection and never sees a key. Sending requests belongs
//! to `media-models`, and to the separate `runner` crate for ComfyUI on this computer.
mod handoff;
pub mod media;
mod request;
mod script;
mod story;
pub mod util;
mod versions;

pub use story::{FRAMINGS, MOVEMENTS, RATES};
pub use util::Problem;
pub use versions::{free_space, holds, same_story};

use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use util::{bad, only_keys, problem, Result};

/// Who is asking. Only the app may say `Person`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Person,
    Assistant,
    Program,
}

#[derive(Default)]
pub struct Stories;

impl Stories {
    pub fn new() -> Self {
        Stories
    }

    /// No story action spends money or handles a key, so every caller may use all of them.
    pub fn call(&self, _caller: Caller, action: &str, args: &Value) -> Result<Value> {
        type Action = fn(&Value) -> Result<Value>;
        let (run, keys): (Action, &[&str]) = match action {
            "story-create" => (story::create, &["title", "rate", "width", "height", "shots"]),
            "story-open" => (story::open, &[]),
            "story-save" => (story::save, &["base_revision", "story"]),
            "script-update" => (script::update, &["base_revision", "shots"]),
            "reference-add" => (story::reference_add, &["file", "people", "subjects"]),
            "shot-request" => (request::shots, &["shot", "shots", "mode"]),
            "version-add" => (versions::add, &["shot", "file", "made", "inputs", "people", "subjects", "extends", "job"]),
            "extend-request" => (request::extend, &["shot", "version", "seconds", "text"]),
            "animatic-settings" => (handoff::animatic, &["scenes"]),
            "edit-list" => (handoff::edit_list, &["scenes"]),
            _ => return Err(problem("unknown_action", format!("Unknown action \"{action}\""))),
        };
        let mut allowed = vec!["folder"];
        allowed.extend(keys);
        only_keys(args, &allowed, action)?;
        run(args)
    }
}

/// JSON lines on stdin and stdout: `{"id":1,"action":"..","args":{}}` in, a result or an error out.
pub fn serve(call: impl Fn(&str, &Value) -> Result<Value>) {
    const LIMIT: u64 = 64 << 20;
    let mut input = std::io::stdin().lock();
    loop {
        let mut line = Vec::new();
        match input.by_ref().take(LIMIT + 1).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(n) if n as u64 > LIMIT => return,
            Ok(_) => {}
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let ask: Value = serde_json::from_slice(&line).unwrap_or_default();
        let none = json!({});
        let result = only_keys(&ask, &["id", "action", "args"], "A request").and_then(|_| match ask["action"].as_str() {
            Some(action) => call(action, ask.get("args").unwrap_or(&none)),
            None => bad("Name an action"),
        });
        let reply = match result {
            Ok(r) => json!({"id": ask["id"], "result": r}),
            Err(e) => json!({"id": ask["id"], "error": e.value()}),
        };
        let mut out = std::io::stdout().lock();
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            return;
        }
    }
}
