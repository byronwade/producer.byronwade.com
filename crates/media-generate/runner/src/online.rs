//! Online models. All of it goes through the media-models program, as JSON lines.
//!
//! That program treats us as `Program`, so it refuses to start a request, spend or touch a key
//! for us. We can only prepare, look and file. A person starts online work in Studio.
use media_core::ff;
use media_generate::util::{bad, list, problem, text, Problem, Result};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, Stdio},
    sync::{
        mpsc::{channel, Receiver},
        Mutex,
    },
    time::{Duration, Instant},
};

struct Running {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Value>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Models {
    command: Vec<String>,
    timeout: Duration,
    running: Mutex<(u64, Option<Running>)>,
}

fn unavailable() -> Problem {
    problem("online_unavailable", "The part of Studio that talks to online models is not answering. Nothing was sent.")
}

impl Models {
    pub fn new(command: Vec<String>, timeout: Duration) -> Self {
        Models { command, timeout, running: Mutex::new((0, None)) }
    }

    fn start(&self) -> Result<Running> {
        let mut c = ff::command(&self.command[0]);
        // The program's own messages are not shown or kept, in case one ever held something private.
        let mut child = c.args(&self.command[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
            .map_err(|_| unavailable().with(json!({"started": false})))?;
        let (send, lines) = channel();
        let (input, out) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            loop {
                let mut line = Vec::new();
                match out.by_ref().take(64 << 20).read_until(b'\n', &mut line) {
                    Ok(1..) if line.ends_with(b"\n") => {}
                    _ => return,
                }
                // Events are only hints. We ask again instead.
                let v: Value = serde_json::from_slice(&line).unwrap_or_default();
                if !v["id"].is_null() && send.send(v).is_err() {
                    return;
                }
            }
        });
        Ok(Running { child, input, lines })
    }

    pub fn call(&self, action: &str, args: &Value) -> Result<Value> {
        let mut held = self.running.lock().unwrap_or_else(|e| e.into_inner());
        held.0 += 1;
        let id = held.0;
        if held.1.is_none() {
            held.1 = Some(self.start()?);
        }
        let p = held.1.as_mut().unwrap();
        let reply = (|| {
            writeln!(p.input, "{}", json!({"id": id, "action": action, "args": args})).and_then(|_| p.input.flush()).ok()?;
            let end = Instant::now() + self.timeout;
            loop {
                let v = p.lines.recv_timeout(end.saturating_duration_since(Instant::now())).ok()?;
                if v["id"] == id {
                    return Some(v);
                }
            }
        })();
        let Some(v) = reply else {
            // Start fresh next time. Nothing we may ask for can spend, so asking again is safe.
            held.1 = None;
            return Err(unavailable());
        };
        if v["error"].is_object() {
            let e = &v["error"];
            let code = match text(e, "code") {
                "person_only" => "person_only",
                _ => "online",
            };
            return Err(problem(code, text(e, "message")).with(json!({"code": e["code"], "details": e["details"]})));
        }
        Ok(v["result"].clone())
    }
}

/// "5.00" as millionths. Money is never a float.
pub fn money(s: &str) -> Option<u64> {
    let (whole, part) = s.split_once('.').unwrap_or((s, ""));
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 9 || part.len() > 6 || !digits(whole) || !digits(part) {
        return None;
    }
    Some(whole.parse::<u64>().ok()? * 1_000_000 + format!("{part:0<6}").parse::<u64>().ok()?)
}

pub fn check_limits(v: &Value) -> Result<()> {
    let all = v.as_object().filter(|o| !o.is_empty());
    let ok = all.is_some_and(|o| {
        o.values().all(|l| {
            let get = |k: &str| l[k].as_str().and_then(money).filter(|m| *m > 0);
            l.as_object().is_some_and(|l| l.len() == 3) && matches!((get("request"), get("day"), get("month")), (Some(r), Some(d), Some(m)) if r <= d && d <= m)
        })
    });
    if ok { Ok(()) } else { bad("Set a limit for each request, each day and each month, such as 5.00, 10.00 and 50.00") }
}

/// Why online work with this connection is still off, or nothing when it is ready.
pub fn off(models: Option<&Models>, allowed: &Value, connection: &str) -> Result<Option<Problem>> {
    let Some(models) = models else { return Ok(Some(problem("needs_permission", "Online models are not part of this installation."))) };
    let all = models.call("connections", &json!({}))?;
    let Some(c) = list(&all, "connections").iter().find(|c| c["id"] == connection) else {
        return Ok(Some(problem("unsupported", format!("No video model called \"{connection}\" is connected."))));
    };
    if c["key"] != "saved" {
        return Ok(Some(problem("needs_key", format!("Connect your own key for {} first.", c["name"].as_str().unwrap_or(connection)))));
    }
    if !allowed.is_object() {
        return Ok(Some(problem("over_limit", "Set a spending limit first. Online models stay off until you do.")));
    }
    // The limits that will really be used must be no higher than the ones the person confirmed.
    let now = models.call("limits", &json!({}))?["limits"].clone();
    let within = now.as_object().is_some_and(|o| {
        !o.is_empty() && o.iter().all(|(currency, l)| ["request", "day", "month"].iter().all(|k| {
            let read = |v: &Value| v[*k].as_str().and_then(money);
            matches!((read(l), read(&allowed[currency])), (Some(a), Some(b)) if a <= b)
        }))
    });
    Ok((!within).then(|| problem("over_limit", "The spending limit changed. Confirm it again before using online models.")))
}

/// Ask media-trust whether every real person in a request may be shown. Anything but a clear yes is a no.
pub struct Trust<'a> {
    pub tools: Option<&'a Path>,
    pub record: Option<&'a Path>,
    pub work: &'a Path,
}

impl Trust<'_> {
    /// Returns the grants used, for the digest and the version's record.
    pub fn check(&self, r: &Value, sound: bool) -> Result<Vec<Value>> {
        let person = |m: String| problem("person", m);
        let mut need: std::collections::BTreeMap<String, std::collections::BTreeSet<&str>> = Default::default();
        for p in list(r, "people") {
            let uses = need.entry(text(p, "subject").into()).or_insert_with(|| ["likeness"].into());
            uses.extend(list(p, "uses").iter().filter_map(Value::as_str));
            if sound && p["speaks"] == true {
                uses.insert("voice_clone");
            }
        }
        let frames = ["first_frame", "last_frame"].map(|f| &r[f]);
        for (picture, frame) in list(r, "references").iter().map(|p| (p, false)).chain(frames.into_iter().filter(|f| f.is_object()).map(|f| (f, true))) {
            match text(picture, "people") {
                "none" | "invented" => continue,
                "real" => {}
                _ => return Err(person("Say who each picture shows before it can be used.".into())),
            }
            if frame && r["realistic"] != false {
                return Err(person("A realistic clip cannot start or end on a real person's picture.".into()));
            }
            if list(picture, "subjects").is_empty() {
                return Err(person("Say who each picture of a real person shows.".into()));
            }
            for s in list(picture, "subjects").iter().filter_map(Value::as_str) {
                let Some(uses) = need.get_mut(s) else { return Err(person(format!("{s} is in a picture but is not listed in this request."))) };
                if frame {
                    uses.insert("face_change");
                }
            }
        }
        let mut grants = Vec::new();
        for (subject, uses) in need {
            let no = |why: &str| person(format!("Studio could not confirm {subject}'s permission. {why}"));
            let (Some(tools), Some(record)) = (self.tools, self.record) else { return Err(no("Add it in Permissions first.")) };
            let ask = json!({"record": record, "subjects": [subject], "project": r["story"], "purpose": "film", "uses": uses, "item": r["shot"]});
            let out = self.work.join(format!("permission-{}", crate::uuid()));
            let answer = (|| {
                let program = tools.join(format!("media-trust{}", std::env::consts::EXE_SUFFIX));
                let mut p = ff::command(program.to_str()?).arg("permission-check").arg(&out).arg("--json-result")
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
                p.stdin.take()?.write_all(ask.to_string().as_bytes()).ok()?;
                let (send, get) = channel();
                let mut from = p.stdout.take()?.take(1 << 20);
                std::thread::spawn(move || {
                    let mut text = String::new();
                    let _ = from.read_to_string(&mut text);
                    let _ = send.send(text);
                });
                let text = get.recv_timeout(Duration::from_secs(60));
                let _ = p.kill();
                let _ = p.wait();
                serde_json::from_str::<Value>(&text.ok()?).ok()
            })();
            let _ = std::fs::remove_dir_all(&out);
            match answer {
                Some(a) if a["allowed"] == true => grants.extend(list(&a, "grants").iter().cloned()),
                Some(a) => return Err(no(a["refused"][0]["reason"].as_str().unwrap_or("The permission record cannot be read."))),
                None => return Err(no("The permission check did not run.")),
            }
        }
        Ok(grants)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_is_exact() {
        assert_eq!(money("1.175"), Some(1_175_000));
        assert_eq!(money("5"), Some(5_000_000));
        for no in ["", ".5", "1e3", "-1", "1.0000001", "1,5", "NaN"] {
            assert_eq!(money(no), None, "{no}");
        }
        assert!(check_limits(&json!({"USD": {"request": "5.00", "day": "10.00", "month": "50.00"}})).is_ok());
        assert!(check_limits(&json!({"USD": {"request": "50.00", "day": "10.00", "month": "50.00"}})).is_err());
        assert!(check_limits(&json!({})).is_err());
    }
}
