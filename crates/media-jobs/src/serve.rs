//! The program: commands as JSON lines on stdin, events as JSON lines on stdout.
use crate::{events::Feed, process::Hurry, Busy, Job, Priority, Queue, Result, Settings, Which};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{BufRead, Write},
    path::Path,
    sync::{
        mpsc::{channel, RecvTimeoutError, Sender},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Add { jobs: Vec<Job> },
    Cancel { jobs: Which },
    Pause { jobs: Which },
    Resume { jobs: Which },
    Retry { jobs: Which },
    Forget { jobs: Which },
    Priority { jobs: Which, priority: Priority },
    Busy { on: bool, mode: Option<Busy> },
    Pin { job: u64, on: bool },
    Settings { settings: Value },
    List,
    /// Close once everything is done, whether or not stdin ends first. Commands still work until then.
    Finish,
    Stop,
}

/// Only the settings named change; limits and busy change one kind at a time.
fn merged(old: Settings, new: Value) -> Result<Settings> {
    let mut all = serde_json::to_value(old).map_err(|e| e.to_string())?;
    for (key, value) in new.as_object().ok_or("Settings must be a JSON object")? {
        match (all.get_mut(key), value) {
            (Some(Value::Object(old)), Value::Object(new)) => old.extend(new.clone()),
            _ => all[key] = value.clone(),
        }
    }
    serde_json::from_value(all).map_err(|e| format!("Invalid settings: {e}"))
}

fn act(queue: &Queue, command: Command) -> Result<Value> {
    let changed = |n: usize| json!({ "changed": n });
    Ok(match command {
        Command::Add { jobs } => json!({ "ids": queue.add(jobs)? }),
        Command::Cancel { jobs } => changed(queue.cancel(&jobs)?),
        Command::Pause { jobs } => changed(queue.pause(&jobs)?),
        Command::Resume { jobs } => changed(queue.resume(&jobs)?),
        Command::Retry { jobs } => changed(queue.retry(&jobs)?),
        Command::Forget { jobs } => changed(queue.forget(&jobs)?),
        Command::Priority { jobs, priority } => changed(queue.set_priority(&jobs, priority)?),
        Command::Busy { on, mode } => {
            let y = queue.busy(on, mode);
            json!({"held": y.held, "slowed": y.slowed, "took_us": y.took.as_micros() as u64})
        }
        Command::Pin { job, on } => queue.pin(job, on).map(|_| json!({}))?,
        Command::Settings { settings } => {
            queue.set_settings(merged(queue.settings(), settings)?)?;
            json!({ "settings": queue.settings() })
        }
        Command::List => json!({ "snapshot": queue.snapshot() }),
        Command::Finish | Command::Stop => json!({}),
    })
}

/// One line, and the caller's own mark for it. Text that is not UTF-8 may still carry a mark.
fn parse(line: &[u8]) -> (Value, Result<Command>) {
    let text = String::from_utf8_lossy(line);
    let broken = matches!(text, std::borrow::Cow::Owned(_));
    let mut value = match serde_json::from_str::<Value>(&text) {
        Ok(v) => v,
        Err(e) if !broken => return (Value::Null, Err(format!("Not a JSON command: {e}"))),
        Err(_) => Value::Null,
    };
    let reference = value.as_object_mut().and_then(|v| v.remove("ref")).unwrap_or_default();
    if broken {
        return (reference, Err("This line is not UTF-8 text, so it was ignored".into()));
    }
    (reference, serde_json::from_value(value).map_err(|e| format!("Unknown command: {e}")))
}

fn reply(feed: &Feed, reference: Value, result: Result<Value>) {
    let mut reply = result.map_or_else(|e| json!({"ok": false, "error": e}), |mut v| {
        v["ok"] = json!(true);
        v
    });
    reply["event"] = json!("reply");
    reply["ref"] = reference;
    feed.push(&Arc::new(reply));
}

/// Reads stdin on its own thread, so that a recording that starts is never behind other work:
/// "busy" with "on" is done and answered here at once. All else waits its turn, with the number
/// of such signals before it, so that an older "off" cannot undo a newer "on".
fn read(queue: Weak<Queue>, feed: Arc<Feed>, signals: Arc<Mutex<u64>>, send: Sender<(u64, Vec<u8>)>) {
    let _first = Hurry::new();
    let (mut input, mut seen) = (std::io::stdin().lock(), 0);
    loop {
        let mut line = Vec::new();
        if !input.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            return;
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        // Long lines are never a signal, and take time to read.
        if line.len() < 1000 {
            if let (reference, Ok(command @ Command::Busy { on: true, .. })) = parse(&line) {
                let Some(queue) = queue.upgrade() else { return };
                let mut signals = signals.lock().unwrap();
                *signals += 1;
                seen = *signals;
                reply(&feed, reference, act(&queue, command));
                continue;
            }
        }
        if send.send((seen, line)).is_err() {
            return;
        }
    }
}

pub fn serve(root: &Path, busy: bool) -> Result<()> {
    crate::process::keep_own_pipes();
    let queue = Arc::new(Queue::open(root, None, busy)?);
    let events = queue.subscribe();
    let feed = events.feed.clone();
    // A reader that stops reading holds up only this thread.
    let writer = std::thread::spawn(move || {
        let mut out = std::io::stdout();
        while let Some(event) = events.next(None) {
            if writeln!(out, "{event}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    });
    let signals = Arc::new(Mutex::new(0));
    let (send, lines) = channel();
    let (weak, to, count) = (Arc::downgrade(&queue), feed.clone(), signals.clone());
    std::thread::spawn(move || read(weak, to, count, send));
    let mut finish = false;
    loop {
        // After "finish", look now and then whether everything is done.
        let (seen, line) = match lines.recv_timeout(Duration::from_millis(if finish { 100 } else { 3_600_000 })) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) if finish && queue.wait_idle(Duration::ZERO) => break,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                // Without "finish", the end of stdin means Studio has gone: stop, and keep the rest for next time.
                while finish && !queue.wait_idle(Duration::from_secs(3600)) {}
                break;
            }
        };
        let (reference, command) = parse(&line);
        let stop = matches!(command, Ok(Command::Stop));
        finish |= matches!(command, Ok(Command::Finish));
        let result = match command {
            Ok(command @ Command::Busy { on: false, .. }) => {
                let signals = signals.lock().unwrap();
                // Another recording has started since.
                if *signals > seen { Ok(json!({"held": 0, "slowed": 0, "took_us": 0, "ignored": true})) } else { act(&queue, command) }
            }
            command => command.and_then(|c| act(&queue, c)),
        };
        reply(&feed, reference, result);
        if stop {
            break;
        }
    }
    queue.shut();
    let _ = writer.join();
    Ok(())
}
