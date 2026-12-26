//! ComfyUI's public HTTP routes, as its server.py and documentation described them on December 21, 2026.
use crate::http::{escape, send, Ask, Fault, Limits};
use media_generate::util::{list, problem, text, Result};
use serde_json::{json, Value};
use std::{io::Write, time::Duration};

const REPLY: u64 = 4 << 20;
/// The queue lists the whole workflow of every waiting job, so a long one is large.
const QUEUE: u64 = 64 << 20;

pub struct Comfy<'a> {
    pub port: u16,
    pub timeout: Duration,
    /// For a whole download.
    pub download: Duration,
    pub stop: &'a dyn Fn() -> bool,
}

/// Where our work is now.
#[derive(Debug)]
pub enum Place {
    Pending,
    Running,
    /// Its history entry.
    Done(Value),
    /// ComfyUI answered and does not know it.
    Gone,
}

pub enum Sent {
    /// The ID ComfyUI uses for it.
    Yes(String),
    /// A clear no, before any work began.
    No(String),
    NotRunning,
    Unclear,
}

impl Comfy<'_> {
    fn ask(&self, method: &str, path: &str, kind: &str, body: &[u8], bytes: u64) -> std::result::Result<(u16, Value), Fault> {
        let mut out = Vec::new();
        let limits = Limits { total: self.timeout, quiet: self.timeout, bytes, stop: self.stop };
        let status = send(self.port, &Ask { method, path, kind, body }, &limits, &mut out)?;
        Ok((status, serde_json::from_slice(&out).unwrap_or_default()))
    }

    fn get(&self, path: &str) -> std::result::Result<Value, Fault> {
        self.get_up_to(path, REPLY)
    }

    fn get_up_to(&self, path: &str, bytes: u64) -> std::result::Result<Value, Fault> {
        match self.ask("GET", path, "", b"", bytes)? {
            (200, v) if v.is_object() => Ok(v),
            (status, _) => Err(Fault::Unclear(format!("status {status}"))),
        }
    }

    fn post(&self, path: &str, body: &Value) -> std::result::Result<(u16, Value), Fault> {
        self.ask("POST", path, "application/json", body.to_string().as_bytes(), REPLY)
    }

    /// Version and devices. A different program on this port does not pass.
    pub fn about(&self) -> std::result::Result<Value, Fault> {
        let v = self.get("/system_stats")?;
        if v["system"].is_object() && v["devices"].is_array() { Ok(v) } else { Err(Fault::Unclear("this is not ComfyUI".into())) }
    }

    /// One node type's details, or null when this ComfyUI does not have it.
    pub fn node(&self, class: &str) -> std::result::Result<Value, Fault> {
        Ok(self.get(&format!("/object_info/{}", escape(class)))?[class].clone())
    }

    /// Give ComfyUI a picture under a name made from its contents. No original name is sent.
    pub fn upload(&self, name: &str, bytes: &[u8]) -> std::result::Result<bool, Fault> {
        let edge = "producer-7f0b5b1f6a1d4c0c";
        let mut body = Vec::with_capacity(bytes.len() + 512);
        body.extend_from_slice(format!("--{edge}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{name}\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
        body.extend_from_slice(bytes);
        for (key, value) in [("type", "input"), ("overwrite", "true")] {
            body.extend_from_slice(format!("\r\n--{edge}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}").as_bytes());
        }
        body.extend_from_slice(format!("\r\n--{edge}--\r\n").as_bytes());
        let (status, v) = self.ask("POST", "/upload/image", &format!("multipart/form-data; boundary={edge}"), &body, REPLY)?;
        Ok(status == 200 && v["name"] == name && text(&v, "subfolder").is_empty())
    }

    pub fn submit(&self, id: &str, workflow: &Value) -> Sent {
        match self.post("/prompt", &json!({"prompt": workflow, "prompt_id": id, "client_id": id})) {
            Err(Fault::Never) => Sent::NotRunning,
            Ok((200, v)) => match v["prompt_id"].as_str().filter(|p| task_id(p)) {
                Some(p) => Sent::Yes(p.into()),
                None => Sent::Unclear,
            },
            Ok((400, v)) if v["error"].is_object() || v["node_errors"].is_object() => Sent::No(why(&v)),
            _ => Sent::Unclear,
        }
    }

    /// History, then the queue, then history again, because work can finish between two questions.
    pub fn find(&self, id: &str) -> std::result::Result<Place, Fault> {
        let history = || self.get(&format!("/history/{}", escape(id))).map(|v| v[id].clone());
        let done = history()?;
        if done.is_object() {
            return Ok(Place::Done(done));
        }
        let queue = self.get_up_to("/queue", QUEUE)?;
        // Each entry is [number, prompt_id, ...].
        let has = |key: &str| list(&queue, key).iter().any(|e| e[1] == id);
        if !(queue["queue_running"].is_array() && queue["queue_pending"].is_array()) {
            return Err(Fault::Unclear("the queue cannot be read".into()));
        }
        if has("queue_running") {
            return Ok(Place::Running);
        }
        if has("queue_pending") {
            return Ok(Place::Pending);
        }
        let done = history()?;
        Ok(if done.is_object() { Place::Done(done) } else { Place::Gone })
    }

    /// Take our own work out of the queue. Other work is never touched.
    pub fn remove(&self, id: &str) -> bool {
        self.post("/queue", &json!({"delete": [id]})).is_ok_and(|r| r.0 == 200)
    }

    /// Only call this when `find` has just said our work is running. An older ComfyUI
    /// ignores the ID and stops whatever is running.
    pub fn interrupt(&self, id: &str) -> bool {
        self.post("/interrupt", &json!({"prompt_id": id})).is_ok_and(|r| r.0 == 200)
    }

    pub fn download(&self, file: &Value, limit: u64, out: &mut dyn Write) -> std::result::Result<u16, Fault> {
        let path = format!("/view?filename={}&subfolder={}&type={}", escape(text(file, "filename")), escape(text(file, "subfolder")), escape(text(file, "type")));
        let limits = Limits { total: self.download, quiet: self.timeout, bytes: limit, stop: self.stop };
        send(self.port, &Ask { method: "GET", path: &path, kind: "", body: b"" }, &limits, out)
    }
}

/// A task ID the contract allows in an address.
pub fn task_id(s: &str) -> bool {
    (1..=200).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

fn short(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(300).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn why(v: &Value) -> String {
    let nodes = v["node_errors"].as_object().into_iter().flatten().flat_map(|(_, n)| list(n, "errors").iter().map(move |e| {
        format!("{}: {} {}", text(n, "class_type"), text(e, "message"), text(e, "details"))
    }));
    let all: Vec<String> = nodes.take(3).collect();
    short(&if all.is_empty() { text(&v["error"], "message").to_owned() } else { all.join("; ") })
}

pub enum Outcome {
    File(Value),
    Interrupted,
    Failed(String),
}

/// What a history entry says happened, trusting nothing about its shape.
pub fn outcome(entry: &Value, node: &str) -> Outcome {
    let messages = list(&entry["status"], "messages");
    let said = |name: &str| messages.iter().find(|m| m[0] == name).map(|m| &m[1]);
    if said("execution_interrupted").is_some() {
        return Outcome::Interrupted;
    }
    if entry["status"]["status_str"] != "success" || entry["status"]["completed"] == false {
        let e = said("execution_error").unwrap_or(&Value::Null);
        let words = short(&format!("{} {}", text(e, "node_type"), text(e, "exception_message")));
        return Outcome::Failed(if words.is_empty() { "ComfyUI could not finish this.".into() } else { format!("ComfyUI stopped with an error. It said: \"{words}\"") });
    }
    // Every saving node lists its files under a key of its own choice. SaveVideo and SaveWEBM use "images".
    let files = entry["outputs"][node].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_array()).flatten();
    let safe = |f: &&Value| {
        let (name, sub) = (text(f, "filename"), text(f, "subfolder"));
        let plain = |s: &str| !s.contains("..") && !s.contains([':', '\0']) && !s.starts_with(['/', '\\']);
        f["type"] == "output" && !name.is_empty() && !name.contains(['/', '\\']) && plain(name) && plain(sub)
    };
    let mut files = files.filter(|f| f["filename"].is_string());
    match files.find(safe) {
        Some(f) => Outcome::File(json!({"filename": f["filename"], "subfolder": text(f, "subfolder"), "type": "output"})),
        None => Outcome::Failed("ComfyUI said it finished, but it did not save a file.".into()),
    }
}

/// The choices of a node input, in the older and the newer way ComfyUI writes them.
pub fn choices(spec: &Value) -> Option<Vec<&str>> {
    let all = spec[0].as_array().or_else(|| (spec[0] == "COMBO").then(|| spec[1]["options"].as_array()).flatten())?;
    Some(all.iter().filter_map(Value::as_str).collect())
}

#[derive(Default, Debug)]
pub struct Missing {
    pub nodes: Vec<String>,
    pub files: Vec<String>,
    pub online: Vec<String>,
    pub settings: Vec<String>,
}

impl Missing {
    pub fn check(&self) -> Result<()> {
        let refuse = |code, words: String, names: &[String]| Err(problem(code, format!("{words}: {}.", names.join(", "))).with(json!({"names": names})));
        if !self.online.is_empty() {
            return refuse("api_node", "This workflow uses nodes that go online and may cost money, so Studio will not run it".into(), &self.online);
        }
        if !self.nodes.is_empty() {
            return refuse("unsupported", "ComfyUI does not have these nodes. Update ComfyUI or install them there".into(), &self.nodes);
        }
        if !self.files.is_empty() {
            return refuse("unsupported", "ComfyUI does not have these files. Add them to its models folder, then try again".into(), &self.files);
        }
        if !self.settings.is_empty() {
            return refuse("unsupported", "This workflow does not fit this version of ComfyUI. Export it again there".into(), &self.settings);
        }
        Ok(())
    }
}

impl Comfy<'_> {
    /// Look up every node of a workflow. `ours` are inputs Studio fills in with a picture it uploads itself.
    pub fn missing(&self, workflow: &Value, needs: &[Value], ours: &[(String, String)]) -> std::result::Result<Missing, Fault> {
        let mut out = Missing::default();
        let mut seen = std::collections::BTreeMap::new();
        let mut offered = std::collections::BTreeSet::new();
        for (id, node) in workflow.as_object().into_iter().flatten() {
            let class = text(node, "class_type");
            if !seen.contains_key(class) {
                seen.insert(class.to_owned(), self.node(class)?);
            }
            let info = &seen[class];
            let name = class.to_owned();
            if !info.is_object() {
                if !out.nodes.contains(&name) {
                    out.nodes.push(name);
                }
                continue;
            }
            if info["api_node"] == true && !out.online.contains(&name) {
                out.online.push(name);
                continue;
            }
            for (group, required) in [("required", true), ("optional", false)] {
                for (key, spec) in info["input"][group].as_object().into_iter().flatten() {
                    if ours.iter().any(|o| o.0 == *id && o.1 == *key) {
                        continue;
                    }
                    let value = &node["inputs"][key];
                    if value.is_null() && required {
                        out.settings.push(format!("{class} {key}"));
                    }
                    let Some(all) = choices(spec) else { continue };
                    offered.extend(all.iter().map(|s| s.to_string()));
                    if let Some(v) = value.as_str().filter(|v| !all.contains(v)) {
                        if v.contains('.') { out.files.push(v.into()) } else { out.settings.push(format!("{class} {key} {v}")) }
                    }
                }
            }
        }
        for f in needs.iter().filter_map(Value::as_str).filter(|f| !offered.contains(*f)) {
            if out.nodes.is_empty() && !out.files.iter().any(|x| x == f) {
                out.files.push(f.into());
            }
        }
        Ok(out)
    }
}
