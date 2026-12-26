//! ComfyUI on this computer. Studio never starts it, never downloads a model, and stops only its own work.
use crate::{
    jobs::{Trouble, Woke},
    net::{encode, Ask, Fail, Url},
    plan::{Plan, Post, Show},
    plugin::Loaded,
    util::{problem, Result},
    Core,
};
use serde_json::{json, Value};
use std::sync::Arc;

/// `/object_info` lists every installed node, which is far more than a service's answer.
const MOST: u64 = 64 << 20;

fn away() -> crate::Problem {
    problem("unsupported", "ComfyUI is not running on this computer. Start it, then try again.")
}

impl Core {
    fn comfy(&self, method: &str, path: &str, kind: &str, body: &[u8]) -> std::result::Result<(u16, Value), Fail> {
        let port = self.lock().port;
        self.comfy_at(&Url { https: false, host: "127.0.0.1".into(), port, path: path.into() }, method, kind, body)
    }

    fn comfy_at(&self, url: &Url, method: &str, kind: &str, body: &[u8]) -> std::result::Result<(u16, Value), Fail> {
        let headers = if body.is_empty() { vec![] } else { vec![("Content-Type".into(), kind.into())] };
        let reply = self.net.send(Ask { method, url, headers, key: None, body }, true)?;
        let status = reply.status;
        Ok((status, serde_json::from_slice(&reply.up_to(MOST)?).unwrap_or_default()))
    }

    fn comfy_get(&self, path: &str) -> Option<Value> {
        self.comfy("GET", path, "", &[]).ok().filter(|r| r.0 == 200).map(|r| r.1)
    }

    fn comfy_post(&self, path: &str, body: &Value) -> std::result::Result<(u16, Value), Fail> {
        self.comfy("POST", path, "application/json", body.to_string().as_bytes())
    }

    /// Its version, when something that answers like ComfyUI is there.
    pub(crate) fn comfy_version(&self) -> Result<Value> {
        self.comfy_get("/system_stats").filter(|v| v["system"].is_object()).map(|v| json!(v["system"]["comfyui_version"].as_str().and_then(|t| self.keys.known.words(t)))).ok_or_else(away)
    }

    pub(crate) fn comfy_port(&self, args: &Value) -> Result<Value> {
        let port = args["port"].as_u64().filter(|p| (1..=65535).contains(p)).ok_or_else(|| problem("bad_port", "A port is a number from 1 to 65535."))?;
        let mut st = self.lock();
        let limits = st.limits.clone();
        self.change_settings(&mut st, limits, port as u16)?;
        drop(st);
        self.emit(json!({"event": "connections"}));
        let found = self.comfy_version();
        Ok(json!({"state": if found.is_ok() { "ready" } else { "not_running" }, "version": found.unwrap_or_default()}))
    }

    /// Every step of the workflow must exist, stay on this computer, and have its model files.
    pub(crate) fn comfy_ready(&self, plan: &Plan) -> Result<()> {
        self.comfy_version()?;
        let known = self.comfy_get("/object_info").filter(|v| v.is_object()).ok_or_else(away)?;
        let flow = plan.body(Show::Hashed)?;
        let mut missing = Vec::new();
        for node in flow.as_object().into_iter().flat_map(|o| o.values()) {
            let class = node["class_type"].as_str().unwrap_or("");
            match known.get(class) {
                None => missing.push(class),
                Some(info) if info["api_node"] == true => {
                    return Err(problem("api_node", format!("This workflow uses \"{class}\", which goes online and may cost money. Studio does not run it.")));
                }
                Some(_) => {}
            }
        }
        missing.sort();
        missing.dedup();
        if !missing.is_empty() {
            return Err(problem("unsupported", format!("ComfyUI does not have these nodes: {}. Add them to ComfyUI first.", missing.join(", "))));
        }
        let gone: Vec<&str> = plan.mode().needs_files.iter().filter(|f| !lists(&known, f)).map(String::as_str).collect();
        if !gone.is_empty() {
            return Err(problem("unsupported", format!("ComfyUI does not have these files: {}. Add them to ComfyUI first.", gone.join(", "))));
        }
        Ok(())
    }

    /// Runs one local job from start to end, or picks it up again after a restart.
    pub(crate) fn run_local(&self, id: &str, plan: Option<Plan>) {
        if let Some(plan) = plan {
            loop {
                {
                    let mut st = self.lock();
                    // One at a time, in the order in which they were started.
                    let first = st.jobs.values().filter(|r| r["local"] == true && r["job"]["state"] == "queued").min_by_key(|r| r["order"].as_u64());
                    if !st.hold_local && st.local.is_none() && first.is_some_and(|r| r["job"]["id"] == id) {
                        st.local = Some(id.to_owned());
                        break;
                    }
                }
                if self.wait(id, 1.) == Woke::Stop || self.record(id).is_none_or(|r| r["job"]["state"] != "queued") {
                    return;
                }
            }
            if let Err(e) = self.send_local(id, &plan) {
                return self.fail(id, e.code, &e.message, None);
            }
        }
        self.follow_local(id);
    }

    fn send_local(&self, id: &str, plan: &Plan) -> Result<()> {
        let same = |l: &Loaded| l.digest == plan.loaded.digest;
        if !self.installed(&plan.loaded.plugin.id).is_ok_and(|(l, _)| same(&l)) {
            return Err(problem("changed", "The plugin changed after you looked at this. Look at the shot again."));
        }
        if self.lock().port != plan.port {
            return Err(problem("changed", "The port of ComfyUI changed after you looked at this. Look at the shot again."));
        }
        self.comfy_ready(plan)?;
        let request = crate::request::Request::read(&self.record(id).unwrap_or_default()["request"])?;
        if self.people(&request, false)? != plan.permissions {
            return Err(problem("person", "A permission changed after you looked at this. Look at the shot again."));
        }
        if !self.sending(id, "Sending to ComfyUI", None)? {
            return Ok(());
        }
        let post = |p: Post| self.comfy_at(&plan.comfy(p.path), "POST", &p.kind, &p.body);
        for p in &plan.pictures {
            match post(plan.upload(p)) {
                // Under another name, the workflow would not be the one that was shown.
                Ok((200, v)) if v["name"] == p.file() && v["subfolder"].as_str().unwrap_or("").is_empty() => {}
                Ok(_) => return Err(problem("bad_request", "ComfyUI did not take the picture as Studio sent it.")),
                Err(_) => return Err(away()),
            }
        }
        match post(plan.prompt()?.1) {
            Ok((200, v)) if v["prompt_id"] == id => {
                self.change(id, false, |r| {
                    r["job"]["task_id"] = json!(id);
                    r["made"]["task_id"] = json!(id);
                    r["job"]["state"] = json!("waiting");
                    r["job"]["words"] = json!("Waiting in line at ComfyUI");
                });
                Ok(())
            }
            Ok((_, v)) => {
                let words = v["error"]["message"].as_str().and_then(|t| self.keys.known.words(t));
                self.tell(id, Some(&Trouble::said(words)));
                Err(problem("bad_request", "ComfyUI did not accept this workflow."))
            }
            Err(Fail::NotSent(_)) => Err(away()),
            // It costs nothing to look for it by its own ID.
            Err(Fail::Unclear(_)) => Ok(()),
        }
    }

    /// Where our job is in ComfyUI's line.
    fn place(&self, id: &str) -> Option<&'static str> {
        let q = self.comfy_get("/queue")?;
        let has = |list: &str| q[list].as_array().is_some_and(|l| l.iter().any(|x| x[1] == id));
        Some(if has("queue_running") { "running" } else if has("queue_pending") { "waiting" } else { "gone" })
    }

    fn follow_local(&self, id: &str) {
        let mut gone = 0;
        loop {
            let Some(rec) = self.record(id).filter(|r| !crate::jobs::over(r)) else { return };
            let done = self.comfy_get(&format!("/history/{id}")).map(|h| h[id].clone()).filter(|h| !h.is_null());
            if let Some(h) = done {
                return self.collect(id, &rec, &h);
            }
            match self.place(id) {
                Some("running") => {
                    self.set(id, "running", "ComfyUI is making the clip");
                }
                Some("waiting") => {
                    self.set(id, "waiting", "Waiting in line at ComfyUI");
                }
                Some(_) => gone += 1,
                None => {}
            }
            if gone >= 5 {
                return self.fail(id, "failed", "ComfyUI no longer has this job. It may have been restarted.", None);
            }
            if self.wait(id, 1.) == Woke::Stop {
                return;
            }
        }
    }

    fn collect(&self, id: &str, rec: &Value, h: &Value) {
        if h["status"]["status_str"] == "error" {
            let messages = h["status"]["messages"].as_array().cloned().unwrap_or_default();
            if rec["cancel"] == true || messages.iter().any(|m| m[0] == "execution_interrupted") {
                self.end(id, "cancelled", "Cancelled", None);
                return;
            }
            let why = messages.iter().find_map(|m| m[1]["exception_message"].as_str()).and_then(|t| self.keys.known.words(t));
            return self.fail(id, "failed", "ComfyUI could not finish this workflow.", Some(&Trouble::said(why)));
        }
        let connection = rec["job"]["connection"].as_str().unwrap_or("");
        let output = self.installed(connection).ok().and_then(|(l, _)| {
            let modes = l.plugin.models.iter().filter(|m| rec["job"]["model"] == m.id).flat_map(|m| &m.modes);
            let mut mine = modes.filter(|m| rec["job"]["mode"] == m.id);
            mine.next()?.workflow.as_ref().map(|w| w.output.clone())
        });
        let still = rec["still"] == true;
        let kinds: &[&str] = if still { &["images"] } else { &["video", "videos", "gifs", "images"] };
        let files = &h["outputs"][output.as_deref().unwrap_or("")];
        let file = kinds.iter().find_map(|k| files[*k].as_array()?.iter().find(|f| f["filename"].is_string() && f["type"] != "temp"));
        let Some(f) = file else { return self.fail(id, "failed", "ComfyUI finished, but the workflow saved no clip.", None) };
        let part = |k: &str| encode(f[k].as_str().unwrap_or(""));
        self.set(id, "downloading", "Copying the clip");
        let port = self.lock().port;
        let url = Url { https: false, host: "127.0.0.1".into(), port, path: format!("/view?filename={}&subfolder={}&type={}", part("filename"), part("subfolder"), part("type")) };
        let saved = self.net.send(Ask { method: "GET", url: &url, headers: vec![], key: None, body: &[] }, true)
            .map_err(|_| "ComfyUI did not give the clip.".to_owned())
            .and_then(|r| if r.status == 200 { self.keep_reply(id, r, still, "ComfyUI").map_err(|e| e.1) } else { Err("ComfyUI did not give the clip.".into()) });
        match saved {
            Ok(file) => self.finish(id, &file),
            Err(_) if self.stopping() => {}
            Err(why) => self.fail(id, "bad_file", &why, None),
        }
    }

    /// Takes our job out of the line, or interrupts it by its ID. Older versions of ComfyUI ignore the ID and
    /// stop whatever runs, so it is asked only while our own job is the one that runs.
    pub(crate) fn cancel_local(self: &Arc<Self>, id: &str) -> bool {
        self.change(id, false, |r| r["cancel"] = json!(true));
        match self.place(id) {
            Some("waiting") => {
                let done = self.comfy_post("/queue", &json!({"delete": [id]}));
                if done.is_ok_and(|r| r.0 == 200) && self.place(id) == Some("gone") {
                    return self.end(id, "cancelled", "Cancelled", None);
                }
                false
            }
            Some("running") => self.comfy_post("/interrupt", &json!({"prompt_id": id})).is_ok_and(|r| r.0 == 200),
            _ => false,
        }
    }
}

/// Whether any node offers this file in one of its lists.
fn lists(v: &Value, file: &str) -> bool {
    match v {
        Value::String(s) => s == file || s.rsplit(['/', '\\']).next() == Some(file),
        Value::Array(a) => a.iter().any(|x| lists(x, file)),
        Value::Object(o) => o.values().any(|x| lists(x, file)),
        _ => false,
    }
}
