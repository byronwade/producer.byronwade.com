//! Video models as plugins, on the person's own key. The only part of Studio here that goes online, and
//! only after a person approved the exact request and price. See ../media-generate/CONTRACT.md.
mod bills;
mod changes;
mod clean;
mod comfy;
mod jobs;
mod keys;
mod money;
mod names;
mod net;
mod pictures;
mod plan;
mod plugin;
mod request;
mod rows;
mod template;
mod trust;
mod util;

pub use util::Problem;

use keys::Keys;
use net::{Ask, Fail, Net, Reply, Url};
use plan::Plan;
use plugin::{included, Call, Kind, Loaded};
use request::Request;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
};
use util::{bad, is_currency, problem, read_json, show_money, stamp, write_json, Money, Result};

/// Who is asking. Only the app may say `Person`, and only for a call from Studio's own window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Caller {
    Person,
    Assistant,
    Program,
}

pub struct Settings {
    /// Studio's own folder for plugins, sealed keys, limits and finished clips.
    pub data_dir: PathBuf,
    /// The permission record that media-trust keeps.
    pub permission_record: PathBuf,
    /// The folder that holds the media-trust program.
    pub tools_dir: PathBuf,
}

pub struct Models {
    core: Arc<Core>,
    events: Option<JoinHandle<()>>,
}

/// The plugin, the amount and the currency of one paid clip.
type Cost = (String, Money, String);

struct Held {
    quote: Value,
    request: Request,
    story_folder: String,
    client_id: String,
    random: u64,
    /// The review it was shown in, which can hold a shot twice: once with each of two models.
    sheet: String,
    used: bool,
}

#[derive(Default)]
struct State {
    /// Plugin ID to what was agreed: digests, origin, own prices, and the hosts that the person allowed for its finished clips.
    installed: Map<String, Value>,
    limits: Value,
    port: u16,
    /// Job ID to `{"job": what others see, ...what only this crate needs}`.
    jobs: BTreeMap<String, Value>,
    quotes: HashMap<String, Held>,
    /// Jobs with a thread, and jobs whose thread should look again now.
    busy: HashSet<String>,
    /// Jobs whose last change is not on disk yet, and whether what is on disk says that an answer may be lost.
    unsaved: HashMap<String, bool>,
    poked: HashSet<String>,
    /// How many requests about a job are open right now.
    open: HashMap<String, usize>,
    /// The one ComfyUI job that may run.
    local: Option<String>,
    hold_local: bool,
    stop: bool,
}

struct Core {
    settings: Settings,
    included: Vec<Loaded>,
    net: Net,
    keys: Keys,
    state: Mutex<State>,
    wake: Condvar,
    /// Held while money is being reserved, so that two starts cannot use the same last dollar.
    starting: Mutex<()>,
    /// Jobs whose first file could not be replaced, so that it still says what it said before.
    late: Mutex<HashSet<String>>,
    /// Held while plugin files or keys change.
    changing: Mutex<()>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    events: Mutex<Option<VecDeque<Value>>>,
    more: Condvar,
    scale: f64,
    clock: Arc<AtomicI64>,
    _lock: std::fs::File,
}

const PERSON: &[&str] = &[
    "plugin-inspect", "plugin-install", "plugin-allow", "plugin-remove", "key-save", "key-remove", "key-forget", "key-test", "comfy-port", "request-start", "job-cancel", "job-check",
    "job-bill", "host-allow", "limits-set", "price-set",
];

fn only(args: &Value, keys: &[&str]) -> Result<()> {
    let empty = Map::new();
    let o = if args.is_null() { &empty } else { args.as_object().ok_or_else(|| problem("bad_request", "Arguments must be an object"))? };
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => bad(format!("Unknown setting \"{k}\"")),
        None => Ok(()),
    }
}

const KEY_IN_REQUEST: &str = "This holds one of your keys, or text that was once saved as one, in a place where no key belongs. Studio did not use it, and does not repeat it here.";
const KEY_IN_SHOT: &str = "This shot holds one of your keys. Take it out of the shot's text and settings first.";

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args[key].as_str().filter(|t| !t.is_empty()).ok_or_else(|| problem("bad_request", format!("\"{key}\" is needed")))
}

impl Models {
    /// `on_event` gets a snapshot first. It runs on its own thread and may call back into `call`.
    pub fn new(settings: Settings, on_event: impl FnMut(Value) + Send + 'static) -> Result<Models> {
        Models::with_clock(settings, on_event, 1., Arc::default())
    }

    /// For tests: shorter waits, and a clock that can be moved by whole seconds.
    #[doc(hidden)]
    pub fn with_clock(settings: Settings, mut on_event: impl FnMut(Value) + Send + 'static, scale: f64, clock: Arc<AtomicI64>) -> Result<Models> {
        let dir = &settings.data_dir;
        if !dir.is_absolute() {
            return bad("Studio's data folder must be a full path");
        }
        let disk = |e: std::io::Error| problem("disk", format!("Studio could not open its model folder: {e}"));
        std::fs::create_dir_all(dir.join("plugins")).map_err(disk)?;
        std::fs::create_dir_all(dir.join("jobs")).map_err(disk)?;
        std::fs::create_dir_all(dir.join("temp")).map_err(disk)?;
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock")).map_err(disk)?;
        lock.try_lock().map_err(|_| problem("in_use", "Another copy of Studio is using these models."))?;
        // Saves that were cut off. The files they were meant to replace are whole, and one may hold a sealed key.
        for folder in [dir.clone(), dir.join("jobs")] {
            for entry in std::fs::read_dir(folder).map_err(disk)?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "tmp")) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        // What is left of a download that was cut off.
        for entry in std::fs::read_dir(dir.join("jobs")).map_err(disk)?.flatten().filter(|e| e.path().is_dir()) {
            for file in std::fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if name == "part" {
                    std::fs::remove_file(file.path()).map_err(disk)?;
                }
            }
        }
        for entry in std::fs::read_dir(dir.join("temp")).into_iter().flatten().flatten() {
            let _ = if entry.path().is_dir() { std::fs::remove_dir_all(entry.path()) } else { std::fs::remove_file(entry.path()) };
        }
        let mut state = State { limits: json!({"USD": {"request": "5.00", "day": "10.00", "month": "50.00"}}), port: 8188, ..State::default() };
        if let Value::Object(o) = read_json(&dir.join("installed.json"))? {
            state.installed = o;
        }
        let saved = read_json(&dir.join("settings.json"))?;
        if saved["limits"].is_object() {
            state.limits = saved["limits"].clone();
        }
        if let Some(p) = saved["comfy_port"].as_u64() {
            state.port = p as u16;
        }
        let old;
        (state.jobs, old) = Core::read_jobs(&dir.join("jobs"))?;
        let core = Arc::new(Core {
            keys: Keys::new(dir)?,
            settings,
            included: included(),
            net: Net::default(),
            state: Mutex::new(state),
            wake: Condvar::new(),
            starting: Mutex::default(),
            late: Mutex::default(),
            changing: Mutex::default(),
            threads: Mutex::default(),
            events: Mutex::new(Some(VecDeque::new())),
            more: Condvar::new(),
            scale,
            clock,
            _lock: lock,
        });
        // What was saved beside a file that was held open takes its place now.
        for id in Core::beside(&core.settings.data_dir.join("jobs")) {
            core.late.lock().unwrap().insert(id);
        }
        core.late.lock().unwrap().extend(old);
        core.save_late();
        core.upgrade_included()?;
        let resume = core.after_restart();
        core.emit(json!({"event": "snapshot"}));
        let sender = core.clone();
        let events = std::thread::spawn(move || {
            while let Some(e) = sender.next_event() {
                on_event(e);
            }
        });
        resume.iter().for_each(|id| core.spawn(id, None));
        Ok(Models { core, events: Some(events) })
    }

    pub fn call(&self, caller: Caller, action: &str, args: &Value) -> Result<Value> {
        let c = &self.core;
        if PERSON.contains(&action) && caller != Caller::Person || action == "job-filed" && caller == Caller::Assistant {
            return Err(problem("person_only", "Only you can do this, in Studio's own window."));
        }
        let known = &c.keys.known;
        // These can be saved, and an answer can repeat them.
        if !matches!(action, "key-save" | "request-prepare") && known.anywhere(args) {
            return Err(problem("key_in_text", KEY_IN_REQUEST));
        }
        let done = match action {
            "connections" => only(args, &[]).map(|_| json!({"connections": c.connections(), "old_keys": c.keys.known.old_keys()})),
            "plugin-inspect" => only(args, &["folder"]).and_then(|_| c.inspect(args)),
            "plugin-install" => only(args, &["folder", "digest"]).and_then(|_| c.install(args)),
            "plugin-allow" => only(args, &["plugin", "digest"]).and_then(|_| c.allow(args)),
            "plugin-remove" => only(args, &["plugin"]).and_then(|_| c.remove(args)),
            "key-save" => only(args, &["plugin", "key"]).and_then(|_| c.key_save(args)),
            "key-remove" => only(args, &["plugin"]).and_then(|_| c.key_remove(args)),
            "key-forget" => only(args, &["old_key"]).and_then(|_| c.key_forget(args)),
            "key-test" => only(args, &["plugin"]).and_then(|_| c.key_test(args)),
            "comfy-port" => only(args, &["port"]).and_then(|_| c.comfy_port(args)),
            "price-set" => only(args, &["plugin", "model", "prices", "currency"]).and_then(|_| c.price_set(args)),
            "limits" => only(args, &[]).map(|_| c.limits()),
            "limits-set" => only(args, &["limits"]).and_then(|_| c.limits_set(args)),
            "request-prepare" => only(args, &["story_folder", "requests"]).and_then(|_| c.prepare(args)),
            "request-start" => only(args, &["quotes", "approve"]).and_then(|_| c.start(args)),
            "jobs" => only(args, &["story"]).map(|_| c.jobs(args["story"].as_str())),
            "job-cancel" => only(args, &["job"]).and_then(|_| c.job_cancel(text(args, "job")?)),
            "job-check" => only(args, &["job"]).and_then(|_| c.job_check(text(args, "job")?)),
            "job-bill" => only(args, &["job", "amount"]).and_then(|_| c.job_bill(args)),
            "host-allow" => only(args, &["plugin", "host", "allow"]).and_then(|_| c.host_allow(args)),
            "job-filed" => only(args, &["job", "version"]).and_then(|_| c.job_filed(args)),
            _ => bad(format!("There is no action named \"{action}\"")),
        };
        // An error can quote what it was given: a field, a file name, a line of a plugin.
        done.map_err(|e| self.safe(e))
    }

    /// An error that does not repeat a key.
    fn safe(&self, e: Problem) -> Problem {
        if self.core.keys.known.anywhere(&json!([e.message, e.details])) { problem("key_in_text", KEY_IN_REQUEST) } else { e }
    }

    /// While Studio records or is live, a new local job waits.
    pub fn hold_local(&self, hold: bool) {
        self.core.lock().hold_local = hold;
        self.core.wake.notify_all();
    }
}

/// Stops waiting requests at once. Jobs continue from their saved state next time.
impl Drop for Models {
    fn drop(&mut self) {
        self.core.lock().stop = true;
        self.core.wake.notify_all();
        self.core.net.stop();
        loop {
            let Some(t) = self.core.threads.lock().unwrap().pop() else { break };
            let _ = t.join();
        }
        self.core.save_late();
        *self.core.events.lock().unwrap() = None;
        self.core.more.notify_all();
        // The last handle may be dropped by the listener itself.
        if let Some(t) = self.events.take().filter(|t| t.thread().id() != std::thread::current().id()) {
            let _ = t.join();
        }
    }
}

impl Core {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::Utc::now() + chrono::TimeDelta::seconds(self.clock.load(Ordering::Relaxed))
    }

    // -------------------------------------------------------------- Events

    fn emit(&self, event: Value) {
        if let Some(q) = self.events.lock().unwrap().as_mut() {
            if q.len() > 500 {
                q.clear();
                q.push_back(json!({"event": "snapshot"}));
            }
            q.push_back(event);
            self.more.notify_all();
        }
    }

    fn next_event(&self) -> Option<Value> {
        let mut events = self.events.lock().unwrap();
        let e = loop {
            match events.as_mut()?.pop_front() {
                Some(e) => break e,
                None => events = self.more.wait(events).unwrap(),
            }
        };
        drop(events);
        // Built when it is delivered, so that it is current.
        Some(if e["event"] == "snapshot" { json!({"event": "snapshot", "jobs": self.jobs(None)["jobs"], "connections": self.connections()}) } else { e })
    }

    // -------------------------------------------------------------- Plugins

    fn folder(&self, id: &str) -> PathBuf {
        self.settings.data_dir.join("plugins").join(id)
    }

    fn save_installed(&self, st: &State) -> Result<()> {
        write_json(&self.settings.data_dir.join("installed.json"), &Value::Object(st.installed.clone()))
    }

    /// Change what was agreed about the plugins. What cannot be saved is not used either.
    fn agree(&self, st: &mut State, f: impl FnOnce(&mut Map<String, Value>)) -> Result<()> {
        let before = st.installed.clone();
        f(&mut st.installed);
        self.save_installed(st).inspect_err(|_| st.installed = before)
    }

    /// The installed plugin, read again and compared with what the person agreed to.
    fn installed(&self, id: &str) -> Result<(Loaded, Value)> {
        let name = |id: &str| self.included.iter().find(|p| p.plugin.id == id).map(|p| p.plugin.name.clone());
        let Some(rec) = self.lock().installed.get(id).cloned() else {
            return Err(match name(id) {
                Some(n) => problem("needs_permission", format!("Allow {n} in Models first.")),
                None => problem("unsupported", "This connection is not installed. Choose another in Models."),
            });
        };
        match Loaded::read(&self.folder(id)) {
            Ok(l) if rec["digest"] == l.digest && l.plugin.id == id => Ok((l, rec)),
            _ => Err(problem("changed", format!("{}'s files changed. Install it again.", rec["name"].as_str().unwrap_or(id)))),
        }
    }

    /// After a Studio update: the same contact is replaced quietly, any other waits for the person.
    fn upgrade_included(&self) -> Result<()> {
        for p in &self.included {
            let id = &p.plugin.id;
            let Some(rec) = self.lock().installed.get(id).cloned() else { continue };
            if rec["origin"] == "included" && rec["digest"] != p.digest && rec["contact_digest"] == p.contact_digest() && self.installed(id).is_ok() {
                self.put(p, "included")?;
            }
        }
        Ok(())
    }

    /// Copy a plugin in and remember its digests. The old copy is replaced last.
    fn put(&self, p: &Loaded, origin: &str) -> Result<()> {
        let _change = self.changing.lock().unwrap();
        let id = &p.plugin.id;
        let (dir, part) = (self.folder(id), self.settings.data_dir.join("temp").join(format!("{id}-{}", util::uuid()?)));
        p.write(&part)?;
        let mut st = self.lock();
        let old = st.installed.get(id).cloned().unwrap_or_default();
        if !old.is_null() && old["key_digest"] != p.plugin.key_digest() {
            self.keys.remove(id, old["name"].as_str().unwrap_or(""), &stamp(self.now()))?;
        }
        let mut rec = json!({"name": p.plugin.name, "digest": p.digest, "contact_digest": p.contact_digest(), "key_digest": p.plugin.key_digest(), "origin": origin,
            "prices": {}, "hosts": [], "key_refused": false, "key_gen": null, "key_checked": false});
        for k in ["prices", "hosts", "key_refused", "key_gen", "key_checked"] {
            // What belongs to the key stays with the key. The person's own prices and hosts stay with every version.
            if !old[k].is_null() && (k == "prices" || k == "hosts" || old["key_digest"] == rec["key_digest"]) {
                rec[k] = old[k].clone();
            }
        }
        let mut tries = 0;
        loop {
            let moved = if dir.exists() { std::fs::remove_dir_all(&dir) } else { Ok(()) }.and_then(|_| std::fs::rename(&part, &dir));
            match moved {
                Ok(()) => break,
                Err(e) if tries >= 40 => return Err(problem("disk", format!("Studio could not save the plugin: {e}"))),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
            }
            tries += 1;
        }
        self.agree(&mut st, |all| drop(all.insert(id.clone(), rec)))
    }

    fn connection(&self, id: &str) -> Value {
        let shipped = self.included.iter().find(|p| p.plugin.id == id);
        let found = self.installed(id);
        let rec = self.lock().installed.get(id).cloned().unwrap_or_default();
        let (state, loaded) = match &found {
            Ok((l, _)) => (None, Some(l)),
            Err(e) if e.code == "changed" => (Some("changed"), shipped),
            Err(_) => (Some("needs_permission"), shipped),
        };
        let Some(l) = loaded else {
            return json!({"id": id, "version": "", "type": "online", "name": rec["name"], "maker": "", "about": "This plugin's files changed. Install it again.", "links": {},
                "api_hosts": [], "file_hosts": [], "sign_in": null, "pricing": null, "unconfirmed": [], "models": [], "stand_in": false, "included": false, "digest": "",
                "receives": [], "key_hosts": [], "allowed_hosts": rec["hosts"], "finds": false, "calls": [], "bills": "", "key_checked": false, "readme": null, "key": "none", "saved": null, "state": "changed", "update": null});
        };
        let mut v = shown(l, self.lock().port);
        let allowed = rec["hosts"].as_array().cloned().unwrap_or_default();
        if let Some(rows) = v["receives"].as_array_mut() {
            rows.extend(allowed.iter().map(|h| json!({"host": h, "gets": "The request for a finished clip, without your key. You allowed this host"})));
        }
        v["allowed_hosts"] = json!(allowed);
        let saved = self.keys.saved(l);
        v["included"] = json!(if rec.is_null() { shipped.is_some() } else { rec["origin"] == "included" });
        v["digest"] = json!(l.digest);
        v["key"] = json!(match &saved {
            None => "none",
            Some(_) if rec["key_refused"] == true => "refused",
            Some(_) => "saved",
        });
        v["saved"] = json!(saved);
        v["key_checked"] = json!(rec["key_checked"] == true);
        v["state"] = json!(state.unwrap_or_else(|| match l.plugin.kind {
            Kind::Comfyui => if self.comfy_version().is_ok() { "ready" } else { "not_running" },
            Kind::Online => if saved.is_some() { "ready" } else { "needs_key" },
        }));
        // The person's own prices replace the plugin's, and say so.
        let mut all_own = true;
        for m in v["models"].as_array_mut().into_iter().flatten() {
            let own = &rec["prices"][m["id"].as_str().unwrap_or("")];
            if own.is_null() {
                all_own = false;
                continue;
            }
            m["prices"] = own["prices"].clone();
            m["pricing"] = json!({"currency": own["currency"], "checked": own["checked"], "source": "", "yours": true});
        }
        if all_own {
            v["pricing"] = v["models"][0]["pricing"].clone();
        }
        let newer = shipped.filter(|s| rec["origin"] == "included" && rec["digest"] != s.digest);
        v["update"] = json!(newer.map(|s| json!({"digest": s.digest, "version": s.plugin.version, "changes": changes::between(l, s)})));
        v
    }

    fn connections(&self) -> Vec<Value> {
        let mut ids: Vec<String> = self.included.iter().map(|p| p.plugin.id.clone()).collect();
        ids.extend(self.lock().installed.keys().filter(|k| !self.included.iter().any(|p| p.plugin.id == **k)).cloned());
        ids.iter().map(|id| self.connection(id)).collect()
    }

    fn read_folder(&self, args: &Value) -> Result<Loaded> {
        // The path is judged before the disk is asked, because asking about a network path contacts that computer.
        match media_core::local_path(&args["folder"]) {
            Ok(folder) if folder.is_dir() => Loaded::read(&folder),
            _ => bad("Choose a plugin folder on this computer"),
        }
    }

    fn inspect(&self, args: &Value) -> Result<Value> {
        let new = self.read_folder(args)?;
        self.no_key_in(&new)?;
        let id = &new.plugin.id;
        let old = self.installed(id).map(|x| x.0).ok();
        let old = old.as_ref().or_else(|| self.included.iter().find(|p| p.plugin.id == *id));
        let mut warnings = Vec::new();
        let (name, hosts) = (&new.plugin.name, [&new.plugin.api_hosts[..], &new.plugin.file_hosts[..]].concat());
        for c in self.connections().iter().filter(|c| c["id"] != *id) {
            let other = c["name"].as_str().unwrap_or("");
            if names::same(other, name) {
                warnings.push(format!("You already have a plugin named {other}. This is a different one, and it does not get that plugin's key."));
            } else if names::near(other, name) {
                warnings.push(format!("Its name is like {other}, but it is a different plugin. It does not get that plugin's key."));
            }
            let theirs = c["api_hosts"].as_array().into_iter().chain(c["file_hosts"].as_array()).flatten();
            if let Some(h) = theirs.filter_map(Value::as_str).find(|h| hosts.iter().any(|x| x == h)) {
                warnings.push(format!("It uses {h}, as {other} does. It does not get that plugin's key."));
            }
        }
        if let Some(old) = old {
            if self.keys.saved(old).is_some() && old.plugin.key_digest() != new.plugin.key_digest() {
                warnings.push("It sends your key somewhere else, or in another way. Your saved key will be deleted, and you must enter it again.".into());
            }
            if self.lock().installed.get(id).is_none_or(|r| r["origin"] == "included") && self.included.iter().any(|p| p.plugin.id == *id && p.digest != new.digest) {
                warnings.push(format!("This replaces the {} plugin included with Studio. Studio has not checked it.", old.plugin.name));
            }
        }
        if names::near("LogicCut", &new.plugin.maker) && !self.included.iter().any(|p| p.digest == new.digest) {
            warnings.push(format!("It says it was made by {}, but it did not come with Studio. Studio cannot tell who made it.", new.plugin.maker));
        }
        if new.plugin.stand_in {
            warnings.push("This is a stand-in for tests. It makes no real clips.".into());
        }
        Ok(json!({"digest": new.digest, "plugin": shown(&new, self.lock().port), "changes": old.map_or(vec![], |o| changes::between(o, &new)), "warnings": warnings}))
    }

    /// Whether a plugin holds a key, in its files or in what they say.
    fn holds_key(p: &Loaded, known: &clean::Known) -> bool {
        p.files.values().any(|f| known.has(&String::from_utf8_lossy(f))) || known.anywhere(&json!(p.plugin))
    }

    /// A plugin may not hold a key: Studio would send it, and show it. This names no place.
    fn no_key_in(&self, p: &Loaded) -> Result<()> {
        if Self::holds_key(p, &self.keys.known) {
            return Err(problem("key_in_text", "This plugin's files hold one of your keys or text that was once saved as one, or they are too long to check, so Studio does not use it."));
        }
        Ok(())
    }

    fn install(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let p = self.read_folder(args)?;
        self.no_key_in(&p)?;
        if args["digest"] != p.digest {
            return Err(problem("changed", "This folder changed after you looked at it. Look again."));
        }
        self.put(&p, "folder")?;
        self.changed_connection(&p.plugin.id)
    }

    fn allow(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "plugin")?;
        let p = self.included.iter().find(|p| p.plugin.id == id).ok_or_else(|| problem("not_found", "This plugin is not included with Studio."))?;
        if args["digest"] != p.digest {
            return Err(problem("changed", "This plugin changed. Look at it again."));
        }
        self.put(p, "included")?;
        self.changed_connection(id)
    }

    /// Tell listeners, go on with the clips of this plugin, and return its new state.
    fn changed_connection(self: &Arc<Self>, id: &str) -> Result<Value> {
        self.emit(json!({"event": "connections"}));
        self.go_on(id);
        Ok(json!({"connection": self.connection(id)}))
    }

    fn known(&self, id: &str) -> Result<()> {
        if self.lock().installed.contains_key(id) { Ok(()) } else { Err(problem("not_found", "This plugin is not installed.")) }
    }

    /// The person allows one exact host for the finished clips of a plugin, because a clip waits there, or takes that back. The service
    /// is asked for the clip again first, because a link can have expired. The key never goes to this host.
    fn host_allow(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let (id, host) = (text(args, "plugin")?, text(args, "host")?);
        let allow = args["allow"].as_bool().ok_or_else(|| problem("bad_request", "\"allow\" is true or false"))?;
        self.known(id)?;
        let mut st = self.lock();
        let waits = |r: &Value| r["job"]["connection"] == id && r["job"]["state"] == "needs_host" && r["job"]["host"] == host;
        if allow && !st.jobs.values().any(waits) {
            return Err(problem("not_found", "No finished clip of this plugin waits at that address."));
        }
        self.agree(&mut st, |all| {
            let Some(own) = all.get_mut(id) else { return };
            let mut hosts = own["hosts"].as_array().cloned().unwrap_or_default();
            hosts.retain(|h| h != host);
            hosts.extend(allow.then(|| json!(host)));
            own["hosts"] = json!(hosts);
        })?;
        drop(st);
        self.changed_connection(id)
    }

    fn remove(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "plugin")?;
        self.known(id)?;
        let _change = self.changing.lock().unwrap();
        self.drop_key(id)?;
        let mut st = self.lock();
        self.agree(&mut st, |all| drop(all.remove(id)))?;
        drop(st);
        let _ = std::fs::remove_dir_all(self.folder(id));
        self.emit(json!({"event": "connections"}));
        self.go_on(id);
        Ok(json!({"removed": true}))
    }

    fn price_set(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let (id, model, currency) = (text(args, "plugin")?, text(args, "model")?, text(args, "currency")?);
        let (l, _) = self.installed(id)?;
        let m = l.plugin.models.iter().find(|m| m.id == model).ok_or_else(|| problem("not_found", "This plugin has no such model."))?;
        let no = |e: String| problem("bad_price", format!("This price cannot be used: {e}."));
        let rows: Vec<plugin::Price> = serde_json::from_value(args["prices"].clone()).map_err(|e| no(e.to_string()))?;
        plugin::check_prices(&rows, &m.modes.iter().flat_map(|x| &x.options).map(|o| o.id.as_str()).collect()).map_err(no)?;
        if !is_currency(currency) {
            return Err(no("a currency is a code such as USD".into()));
        }
        // Only a way or a choice that this model has. Anything else would be kept as text that nobody reads.
        for (k, v) in rows.iter().flat_map(|r| &r.when) {
            let known = match k.as_str() {
                "size" | "sound" | "seconds" => true,
                "mode" => m.modes.iter().any(|x| *v == x.id),
                k => m.modes.iter().flat_map(|x| &x.options).any(|o| o.id == k && o.takes(v)),
            };
            if !known {
                return Err(no(format!("{} has no \"{k}\" with that value", m.name)));
            }
        }
        let mut st = self.lock();
        // An empty list goes back to the plugin's own price.
        let own = if rows.is_empty() { Value::Null } else { json!({"currency": currency, "checked": self.now().format("%Y-%m-%d").to_string(), "prices": rows}) };
        self.agree(&mut st, |all| all.get_mut(id).into_iter().for_each(|r| r["prices"][model] = own.clone()))?;
        drop(st);
        self.changed_connection(id)
    }

    // -------------------------------------------------------------- Keys

    fn key_save(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "plugin")?;
        let (l, _) = self.installed(id)?;
        if !l.plugin.online() {
            return Err(problem("unsupported", "This plugin takes no key."));
        }
        let _change = self.changing.lock().unwrap();
        let key = Keys::check(args["key"].as_str().unwrap_or(""))?;
        // Looked at alone first: what is not saved is not remembered as a key.
        let only = clean::Known::only(key);
        if self.included.iter().any(|p| Self::holds_key(p, &only)) {
            return Err(problem("bad_key", format!("This is not a key. The same text is in the plugins that come with Studio. Copy the key itself from your {} account.", l.plugin.name)));
        }
        let ids: Vec<String> = self.lock().installed.keys().cloned().collect();
        if ids.iter().filter_map(|id| self.installed(id).ok()).any(|(p, _)| Self::holds_key(&p, &only)) {
            return Err(problem("key_in_text", "A plugin you installed holds this text in its files, so Studio did not save it. If it is your key, make a new key at the service and remove that plugin."));
        }
        // On disk before the key is, so that a new key is never taken for one that was checked.
        {
            let mut st = self.lock();
            let gen = util::uuid()?;
            self.agree(&mut st, |all| {
                if let Some(r) = all.get_mut(id) {
                    r["key_gen"] = json!(gen);
                    r["key_checked"] = json!(false);
                    r["key_refused"] = json!(false);
                }
            })?;
            self.keys.save(&l, key, stamp(self.now()))?;
            // Studio does not compare keys, so it says only that one was saved after these clips left.
            let sent: Vec<String> = st.jobs.iter().filter(|(_, r)| r["job"]["connection"] == id && money::left(r) && (money::open(r) || !jobs::over(r))).map(|x| x.0.clone()).collect();
            for job in sent {
                let _ = self.alter_in(&mut st, &job, true, false, |r| r["job"]["new_key"] = json!(true));
            }
        }
        self.changed_connection(id)?;
        Ok(json!({"key": "saved"}))
    }

    fn drop_key(&self, id: &str) -> Result<()> {
        let name = self.lock().installed.get(id).and_then(|r| r["name"].as_str().map(str::to_owned)).unwrap_or_default();
        self.keys.remove(id, &name, &stamp(self.now()))
    }

    fn key_remove(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "plugin")?;
        self.known(id)?;
        let _change = self.changing.lock().unwrap();
        self.drop_key(id)?;
        self.set_refused(id, false);
        self.emit(json!({"event": "connections"}));
        self.go_on(id);
        Ok(json!({"key": "none"}))
    }

    fn set_refused(&self, id: &str, refused: bool) {
        let mut st = self.lock();
        let Some(rec) = st.installed.get_mut(id).filter(|r| r["key_refused"] != refused) else { return };
        // This holds even if it cannot be saved: it only stops new clips.
        rec["key_refused"] = json!(refused);
        let _ = self.save_installed(&st);
        drop(st);
        self.emit(json!({"event": "connections"}));
    }

    fn key_test(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let id = text(args, "plugin")?;
        let (l, _) = self.installed(id)?;
        let name = &l.plugin.name;
        let Some(call) = l.plugin.calls.as_ref().and_then(|c| c.test.clone()) else {
            return Err(problem("unsupported", format!("{name} has no free way to test a key. Your first clip will show whether it works.")));
        };
        // Redirects are never followed here, so this is every host that gets the key now.
        let sent_to = test_host(&l.plugin).unwrap_or_default();
        let answer = self.ask_service(id, None, &call, None, None)?;
        let mut said = None;
        let (ok, message) = match answer {
            Err(f) => (false, format!("{}. Your key was not tested.", f.text().trim_end_matches('.'))),
            Ok(a) => match a.problem {
                None => (true, format!("{name} accepted this key.")),
                Some(p) => {
                    said = p.words;
                    (false, p.message)
                }
            },
        };
        if ok {
            self.set_refused(id, false);
            self.changed_connection(id)?;
        }
        Ok(json!({"ok": ok, "message": message, "said": said, "sent_to": sent_to, "hosts": [sent_to]}))
    }

    // -------------------------------------------------------------- Requests to a service

    /// The one place a key is added to a request. The plugin's files are read and compared again each time.
    /// Only an approved request, which names the digest that was approved, may go to an address that costs money.
    fn send(&self, id: &str, digest: Option<&str>, method: &str, url: &Url, body: Option<jobs::Body>) -> Result<(Loaded, std::result::Result<Reply, Fail>)> {
        let (l, _) = self.installed(id)?;
        if digest.is_some_and(|d| d != l.digest) {
            return Err(problem("changed", format!("{} changed after you approved this. Look at the price again.", l.plugin.name)));
        }
        if digest.is_none() && l.plugin.paid(method, url) {
            return Err(problem("paid_address", format!("{}'s plugin wanted to use the address that makes clips for something else, so Studio did not send it. Nothing was charged.", l.plugin.name)));
        }
        let key = self.keys.sign(&l, url)?;
        let headers = l.plugin.headers(body.is_some());
        // The key that is about to go was read just now, so one that was saved while this waited is found too.
        let known = &self.keys.known;
        if headers.iter().any(|(k, v)| known.has(&format!("{k}: {v}"))) || known.has(&url.path) || body.is_some_and(|b| known.anywhere(b.named)) {
            return Err(problem("key_in_text", format!("This request to {} holds one of your keys, or text that was once saved as one, outside the sign-in header, so Studio did not send it.", l.plugin.name)));
        }
        let reply = self.net.send(Ask { method, url, headers, key: Some(key), body: body.map_or(&[], |b| b.bytes) }, l.plugin.stand_in);
        Ok((l, reply))
    }

    /// Send one call and read the answer. `Err` inside means the service could not be asked. `about` is the task number, the
    /// job and what is asked. What the answer says about the job is saved before anyone judges it: even a refusal can hold a bill.
    fn ask_service(&self, id: &str, digest: Option<&str>, call: &Call, body: Option<jobs::Body>, about: Option<(&str, &str, jobs::What)>) -> Result<std::result::Result<jobs::Answer, Fail>> {
        let (l, _) = self.installed(id)?;
        let url = jobs::address(&l, call, about.map(|a| (a.0, a.1)))?;
        // The paid request was already written down, together with what it counts, and `submit` says how it ended without an answer.
        let question = about.filter(|a| a.2 != jobs::What::Submit);
        if let Some((_, job, _)) = question {
            self.open(job)?;
        }
        let answer = self.send(id, digest, call.method.text(), &url, body).map(|(_, reply)| {
            let reply = reply?;
            let (status, retry) = (reply.status, reply.header("retry-after").and_then(|t| t.parse::<u64>().ok()));
            Ok(jobs::read_answer(&l, status, retry, &reply.bytes()?, &self.keys.known, about))
        });
        match (&answer, about, question) {
            (Ok(Ok(a)), Some((_, job, what)), _) => self.learn(job, &l, what, Some(a)),
            (_, _, Some((_, job, what))) => self.learn(job, &l, what, None),
            _ => {}
        }
        if matches!(&answer, Ok(Ok(a)) if a.key_refused()) {
            self.set_refused(id, true);
        }
        answer
    }

    // -------------------------------------------------------------- Money

    /// Whether a job was sent today, and whether it was this month.
    fn days(&self, rec: &Value) -> [bool; 2] {
        use chrono::{Datelike, Local};
        let now = self.now().with_timezone(&Local);
        // A time that cannot be read, or that is still to come because the clock was put back, counts as now.
        let at = jobs::money_day(rec).map(|t| t.with_timezone(&Local)).filter(|at| *at <= now).unwrap_or(now);
        [at.date_naive() == now.date_naive(), (at.year(), at.month()) == (now.year(), now.month())]
    }

    /// What counts in one currency: today, this month, for clips on their way, and for older clips whose cost nobody knows yet,
    /// from before today and from before this month. One job can be left out.
    fn used(&self, st: &State, currency: &str, but: Option<&str>) -> [Money; 5] {
        let mut sum = [Money::default(); 5];
        for rec in st.jobs.iter().filter(|(id, r)| but != Some(id) && r["job"]["cost"]["currency"] == currency).map(|x| x.1) {
            let ([day, month], open) = (self.days(rec), money::daily(rec));
            let counts = if open && money::moving(rec) { [false, false, true, false, false] } else { [day, month, false, open && !day, open && !month] };
            sum.iter_mut().zip(counts).filter(|(_, yes)| *yes).for_each(|(s, _)| *s = *s + money::counted(rec));
        }
        sum
    }

    fn limits(&self) -> Value {
        let st = self.lock();
        let used = st.jobs.values().filter_map(|r| r["job"]["cost"]["currency"].as_str());
        let mut all: Vec<&str> = st.limits.as_object().into_iter().flat_map(|o| o.keys()).map(String::as_str).chain(used).collect();
        all.sort();
        all.dedup();
        let (mut spent, mut reserved, mut unsettled) = (json!({}), json!({}), json!({}));
        for c in all {
            let [day, month, held, old_day, old_month] = self.used(&st, c, None).map(|m| m.to_string());
            spent[c] = json!({"day": day, "month": month});
            reserved[c] = json!(held);
            unsettled[c] = json!({"day": old_day, "month": old_month});
        }
        json!({"limits": st.limits, "spent": spent, "reserved": reserved, "unsettled": unsettled})
    }

    /// What cannot be saved is not used either.
    fn change_settings(&self, st: &mut State, limits: Value, port: u16) -> Result<()> {
        write_json(&self.settings.data_dir.join("settings.json"), &json!({"limits": limits, "comfy_port": port}))?;
        (st.limits, st.port) = (limits, port);
        Ok(())
    }

    fn limits_set(&self, args: &Value) -> Result<Value> {
        let no = || problem("bad_limit", "A limit is an amount such as 10.00, for one request, a day and a month.");
        let limits = args["limits"].as_object().ok_or_else(no)?;
        for (currency, l) in limits {
            let l = l.as_object().ok_or_else(no)?;
            let good = is_currency(currency) && l.len() == 3 && ["request", "day", "month"].iter().all(|k| l.get(*k).and_then(Value::as_str).and_then(Money::parse).is_some());
            if !good {
                return Err(no());
            }
        }
        let mut st = self.lock();
        let port = st.port;
        self.change_settings(&mut st, args["limits"].clone(), port)?;
        drop(st);
        self.emit(json!({"event": "limits"}));
        Ok(json!({"limits": args["limits"]}))
    }

    /// Whether this cost still fits, after `before` from the same approval. The job that asks for itself is left out as `but`.
    fn room(&self, st: &State, (plugin, amount, currency): &Cost, before: &[Cost], but: Option<&str>) -> Result<()> {
        let (plugin, amount) = (plugin.as_str(), *amount);
        let no = |m: String| Err(problem("over_limit", m));
        let l = &st.limits[currency];
        let limit = |k: &str| l[k].as_str().and_then(Money::parse);
        let (Some(request), Some(day), Some(month)) = (limit("request"), limit("day"), limit("month")) else {
            return no(format!("Set a spending limit for {currency} first."));
        };
        if amount > request {
            return no(format!("This is over your limit of {} for one request.", show_money(request, currency)));
        }
        if !st.unsaved.is_empty() {
            return Err(problem("disk", "Studio could not save what an earlier clip cost, so it starts no paid clip. Make some room on your disk, then try again."));
        }
        // An answer that was lost can have brought a cost on any connection.
        if let Some(name) = st.jobs.values().find(|r| money::lost(r)).map(|r| r["name"].as_str().unwrap_or("the service")) {
            return Err(problem("unchecked", format!("Studio was closed before it had saved what {name} says about an earlier clip. It starts no paid clip until you say what that one cost. Look at the usage page of {name}.")));
        }
        let mine = || st.jobs.iter().filter(|(id, r)| but != Some(id) && r["job"]["connection"] == plugin && r["local"] != true).map(|x| x.1);
        let name = st.installed.get(plugin).and_then(|r| r["name"].as_str()).unwrap_or("The service");
        // A cost that is not cash in this currency may be higher than what counts.
        if mine().any(money::unread) {
            return Err(problem("unread_bill", format!("{name} gave a cost that is not money in {currency}. Enter the amount from its usage page first. Until then Studio starts no paid clip there.")));
        }
        // Until the person has compared one real charge of this key, a wrong price can cost one clip and not many.
        let waits = |r: &Value| !jobs::over(r) && !money::moving(r) && money::open(r);
        if st.installed.get(plugin).is_none_or(|r| r["key_checked"] != true) && (mine().any(|r| money::moving(r) || waits(r)) || before.iter().any(|b| b.0 == plugin)) {
            let next = if mine().any(waits) { "Get the clip that Studio does not have yet, or say what it cost, first." } else { "Compare the charge of the first finished clip with Studio's figure to end that." };
            return Err(problem("first_clip", format!("This {name} key is new, so Studio makes one clip at a time. {next}")));
        }
        let before: Money = before.iter().filter(|b| b.2 == *currency).map(|b| b.1).sum();
        let [today, this_month, held, old_day, old_month] = self.used(st, currency, but);
        for (used, limit, word) in [(today + old_day, day, "today"), (this_month + old_month, month, "this month")] {
            if used + held + before + amount > limit {
                return no(format!("This would pass your limit of {} for {word}.", show_money(limit, currency)));
            }
        }
        Ok(())
    }

    // -------------------------------------------------------------- Quotes

    fn people(&self, r: &Request, sound: bool) -> Result<Value> {
        let needs = trust::needs(r, sound)?;
        trust::ask(&self.settings.tools_dir, &self.settings.permission_record, &self.settings.data_dir.join("temp"), r, &needs)
    }

    /// Why a shot is not used: it holds a key, or text that a person can take off the list of old keys.
    fn key_in_shot(&self, v: &Value) -> Problem {
        let Some(old) = self.keys.old_in(v) else { return problem("key_in_text", KEY_IN_SHOT) };
        let name = old["name"].as_str().unwrap_or("");
        let what = if name.is_empty() { "a key".into() } else { format!("your {name} key") };
        let mut e = problem("key_in_text", format!("This shot holds text that was once saved as {what} and later replaced or removed. If it was a real key, take it out of the shot. If it is ordinary text that was saved by mistake, let Studio forget it."));
        e.details = json!({"old_key": old});
        e
    }

    /// Take a text off the list of old keys. Studio cannot say which text it was, only when it was replaced.
    fn key_forget(&self, args: &Value) -> Result<Value> {
        let id = text(args, "old_key")?;
        let _one = self.changing.lock().unwrap();
        self.keys.forget(id)?;
        self.emit(json!({"event": "connections"}));
        Ok(json!({"forgotten": true, "old_keys": self.keys.known.old_keys()}))
    }

    /// Every paid request that was already sent for this shot, or that is about to be, the oldest first. The person sees on the
    /// approval sheet what each one counts and what Studio knows about it, because making the shot again can cost twice.
    fn earlier(&self, r: &Request) -> Vec<Value> {
        let st = self.lock();
        let mut all: Vec<&Value> = st.jobs.values().filter(|j| j["job"]["story"] == r.story && j["job"]["shot"] == r.shot && j["local"] != true && (money::left(j) || !jobs::over(j))).collect();
        all.sort_by_key(|j| j["order"].as_u64());
        let row = |rec: &&Value| {
            let j = &rec["job"];
            let why = match j["state"].as_str() {
                _ if money::moving(rec) => "making",
                Some("needs_host") => "host",
                _ if money::open(rec) => if j["state"] == "unknown" { "lost" } else { "no_bill" },
                _ if money::billed(rec) => "billed",
                _ => "typed",
            };
            let sent = if rec["day"].is_null() { &j["started"] } else { &rec["day"] };
            json!({"job": j["id"], "service": j["service"], "sent": sent, "currency": j["cost"]["currency"], "amount": money::counted(rec).to_string(), "why": why, "today": money::daily(rec) || self.days(rec)[0]})
        };
        all.iter().map(row).collect()
    }

    /// What the person approves: this request at this price, next to these earlier ones of the same shot.
    fn approval(plan: &Plan, quote: &Value) -> Result<String> {
        let earlier: Vec<Value> = quote["earlier"].as_array().into_iter().flatten().map(|e| json!([e["job"], e["sent"], e["amount"], e["currency"]])).collect();
        Ok(util::digest(&json!([plan.digest()?, earlier])))
    }

    /// One shot, from scratch. `prepare` shows it. `start` compares it with what was shown.
    fn plan(&self, r: &Request, folder: &str, client_id: &str, random: u64) -> (Value, Option<Plan>, Vec<Problem>) {
        let id = r.target.as_ref().and_then(|t| t.connection.clone()).unwrap_or_default();
        let t = r.target.as_ref();
        let mut quote = json!({"id": "", "digest": "", "expires": stamp(self.now() + chrono::TimeDelta::minutes(10)), "story": r.story, "shot": r.shot, "online": false, "stand_in": false,
            "connection": t.and_then(|t| t.connection.as_ref()), "model": null, "mode": null, "mode_name": null, "seconds_wanted": r.seconds, "seconds_made": null,
            "size": t.and_then(|t| t.size.as_ref()), "aspect": r.aspect, "seed": null, "cost": {"known": false},
            "leaves": {"to": [], "text": "", "pictures": [], "settings": {}, "also": ""}, "left_out": [], "warnings": [], "earlier": self.earlier(r), "refused": null});
        // All of it is saved with the clip, also what no service gets.
        if self.keys.known.anywhere(&json!([r, folder])) {
            for k in ["shot", "connection", "size", "aspect"] {
                if quote[k].as_str().is_some_and(|t| self.keys.known.has(t)) {
                    quote[k] = Value::Null;
                }
            }
            return (quote, None, vec![self.key_in_shot(&json!([r, folder]))]);
        }
        if id.is_empty() {
            return (quote, None, vec![problem("unsupported", "Choose a model for this shot.")]);
        }
        let mut stops = Vec::new();
        let (loaded, rec) = match self.installed(&id) {
            Ok(x) => x,
            Err(e) => {
                // A plugin that is not allowed yet can still show what the shot would cost.
                stops.push(if e.code == "changed" { problem("needs_permission", e.message) } else { e });
                match self.included.iter().position(|p| p.plugin.id == id) {
                    Some(at) => (self.included[at].clone(), Value::Null),
                    None => return (quote, None, stops),
                }
            }
        };
        let p = &loaded.plugin;
        quote["online"] = json!(p.online());
        quote["stand_in"] = json!(p.stand_in);
        quote["included"] = json!(self.included.iter().any(|i| i.digest == loaded.digest) || rec["origin"] == "included");
        if p.online() && stops.is_empty() {
            if self.keys.saved(&loaded).is_none() {
                stops.push(problem("needs_key", format!("Add your {} key in Models first.", p.name)));
            } else if rec["key_refused"] == true {
                stops.push(problem("needs_key", format!("{} did not accept your key. Add it again in Models.", p.name)));
            }
        }
        // Nobody knows the address yet, so the clip will wait there until the person allows it.
        let asks = (p.online() && p.file_hosts.is_empty() && rec["hosts"].as_array().is_none_or(Vec::is_empty))
            .then(|| format!("{0} does not say in its documentation where it keeps finished clips. When this clip is ready, Studio shows you its address and downloads it after you allow that.", p.name));
        let (port, past) = {
            let st = self.lock();
            (st.port, money::past(st.jobs.values(), &id))
        };
        let ask = plan::Ask { loaded, own: &rec["prices"], past: &past, client_id, random, port, now: self.now(), people: &|r, sound| self.people(r, sound) };
        let (plan, more) = plan::make(ask, r, &mut quote);
        stops.extend(more);
        if let (Some(asks), Some(all)) = (asks, quote["warnings"].as_array_mut()) {
            all.push(json!(asks));
        }
        if let Some(plan) = &plan {
            // A key belongs in the sign-in header only, and what leaves is not changed on the way.
            let in_body = plan.loaded.plugin.online() && plan.body(plan::Show::Named).is_ok_and(|b| self.keys.known.anywhere(&json!([b, plan.headers()])));
            if in_body {
                quote["leaves"] = json!({"to": [], "text": "", "pictures": [], "settings": {}, "also": ""});
                let body = plan.body(plan::Show::Named).unwrap_or_default();
                stops.insert(0, self.key_in_shot(&body));
            }
        }
        if let Some(p) = plan.as_ref().filter(|p| !p.loaded.plugin.online()) {
            stops.extend(self.comfy_ready(p).err());
        }
        (quote, plan, stops)
    }

    fn prepare(&self, args: &Value) -> Result<Value> {
        self.save_late();
        let folder = text(args, "story_folder")?;
        let requests = args["requests"].as_array().filter(|r| (1..=200).contains(&r.len())).ok_or_else(|| problem("bad_request", "Choose 1 to 200 shots"))?;
        let requests = requests.iter().map(Request::read).collect::<Result<Vec<_>>>()?;
        let mut quotes = Vec::new();
        let mut costs: Vec<Cost> = Vec::new();
        let sheet = util::uuid()?;
        for r in requests {
            let (client_id, random) = (util::uuid()?, u32::from_le_bytes(util::random::<4>()?) as u64 >> 1);
            let (mut quote, plan, mut stops) = self.plan(&r, folder, &client_id, random);
            quote["id"] = json!(format!("q-{}", util::uuid()?));
            if let (Some(plan), true) = (&plan, stops.is_empty()) {
                if let Some((amount, currency)) = &plan.cost {
                    let cost = (plan.loaded.plugin.id.clone(), *amount, currency.clone());
                    match self.room(&self.lock(), &cost, &costs, None) {
                        Err(e) => stops.push(e),
                        Ok(()) => costs.push(cost),
                    }
                }
                quote["digest"] = json!(Self::approval(plan, &quote)?);
            }
            match stops.into_iter().next() {
                Some(e) => {
                    quote["refused"] = json!({"code": if e.code == "changed" { "unsupported" } else { e.code }, "message": e.message});
                    if !e.details["old_key"].is_null() {
                        quote["refused"]["old_key"] = e.details["old_key"].clone();
                    }
                }
                None => {
                    let held = Held { quote: quote.clone(), request: r, story_folder: folder.into(), client_id, random, sheet: sheet.clone(), used: false };
                    self.lock().quotes.insert(quote["id"].as_str().unwrap_or("").into(), held);
                }
            }
            quotes.push(quote);
        }
        let paid: Vec<_> = quotes.iter().filter(|q| q["refused"].is_null() && q["online"] == true).map(|q| [q["story"].clone(), q["shot"].clone()]).collect();
        for q in quotes.iter_mut().filter(|q| q["refused"].is_null() && q["online"] == true) {
            if let (true, Some(all)) = (paid.iter().filter(|p| **p == [q["story"].clone(), q["shot"].clone()]).count() > 1, q["warnings"].as_array_mut()) {
                all.push(json!("This approval makes this shot more than once, and each clip is charged."));
            }
        }
        let now = self.now();
        self.lock().quotes.retain(|_, h| h.quote["expires"].as_str().and_then(util::parse_time).is_some_and(|t| now < t + chrono::TimeDelta::hours(1)));
        // Two currencies have no one total, so they cannot share an approval.
        let one = costs.first().filter(|f| costs.iter().all(|c| c.2 == f.2));
        let total = one.map(|f| json!({"currency": f.2, "amount": costs.iter().map(|c| c.1).sum::<Money>().to_string()}));
        Ok(json!({"quotes": quotes, "total": total, "limits": self.limits()}))
    }

    fn start(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let _one = self.starting.lock().unwrap();
        self.save_late();
        let asked = args["quotes"].as_array().filter(|q| !q.is_empty()).ok_or_else(|| problem("bad_request", "Choose what to make"))?;
        let mut ready: Vec<(String, Plan, [String; 3])> = Vec::new();
        let mut costs: Vec<Cost> = Vec::new();
        for q in asked {
            only(q, &["id", "digest"])?;
            let id = text(q, "id")?;
            if ready.iter().any(|r| r.0 == id) {
                return bad("The same shot is listed twice");
            }
            let (request, folder, client_id, random, digest, expires, sheet) = {
                let st = self.lock();
                let h = st.quotes.get(id).ok_or_else(|| problem("expired", "This review is no longer open. Look at the price again."))?;
                if h.used {
                    return Err(problem("used", "This approval was already used. Look at the price again."));
                }
                (h.request.clone(), h.story_folder.clone(), h.client_id.clone(), h.random, h.quote["digest"].clone(), h.quote["expires"].as_str().and_then(util::parse_time), h.sheet.clone())
            };
            if expires.is_none_or(|e| self.now() >= e) {
                return Err(problem("expired", "This price is more than 10 minutes old. Look at it again."));
            }
            let changed = || problem("changed", "This shot changed after you looked at it. Look at the price again.");
            if q["digest"] != digest {
                return Err(changed());
            }
            let (quote, plan, stops) = self.plan(&request, &folder, &client_id, random);
            if let Some(e) = stops.into_iter().next() {
                return Err(e);
            }
            let plan = plan.ok_or_else(changed)?;
            if Self::approval(&plan, &quote)? != digest {
                return Err(changed());
            }
            // The sheet of a second one could not name the first, unless one sheet shows both.
            let of = [request.story, request.shot, sheet];
            if plan.cost.is_some() && ready.iter().any(|r| r.1.cost.is_some() && r.2[..2] == of[..2] && r.2[2] != of[2]) {
                return bad("One shot is made once per approval.");
            }
            if let Some((amount, currency)) = &plan.cost {
                if costs.first().is_some_and(|c| c.2 != *currency) {
                    return Err(problem("bad_request", "Start shots with different currencies one at a time."));
                }
                let cost = (plan.loaded.plugin.id.clone(), *amount, currency.clone());
                self.room(&self.lock(), &cost, &costs, None)?;
                costs.push(cost);
            }
            ready.push((id.to_owned(), plan, of));
        }
        let total = costs.first().map(|c| (costs.iter().map(|c| c.1).sum::<Money>(), &c.2));
        match total {
            None if !args["approve"].is_null() => return Err(problem("changed", "Nothing here costs money. Look at it again.")),
            None => {}
            Some((amount, currency)) => {
                only(&args["approve"], &["total", "currency"])?;
                let said = args["approve"]["total"].as_str().and_then(Money::parse);
                if said != Some(amount) || args["approve"]["currency"] != *currency {
                    return Err(problem("changed", "The total changed. Look at the price again."));
                }
            }
        }
        // Everything is checked. Now nothing here fails for one shot after money was reserved for another.
        let mut started = Vec::new();
        {
            let mut st = self.lock();
            let first = st.jobs.values().filter_map(|r| r["order"].as_u64()).max().map_or(0, |n| n + 1);
            let mut records = Vec::new();
            for (n, (quote_id, plan, _)) in ready.iter().enumerate() {
                let h = st.quotes.get(quote_id).ok_or_else(|| problem("expired", "This review is no longer open. Look at the price again."))?;
                records.push(self.new_job(plan, h, first + n as u64));
            }
            // A key that was saved while this was looked at is found here.
            if records.iter().any(|r| self.keys.known.anywhere(r)) {
                return Err(problem("key_in_text", KEY_IN_SHOT));
            }
            for rec in &records {
                self.write_job(rec)?;
            }
            for ((quote_id, plan, _), rec) in ready.into_iter().zip(records) {
                if let Some(h) = st.quotes.get_mut(&quote_id) {
                    h.used = true;
                }
                let id = rec["job"]["id"].as_str().unwrap_or("").to_owned();
                self.emit(json!({"event": "job", "change": "added", "job": rec["job"]}));
                started.push((id.clone(), rec["job"].clone(), plan));
                st.jobs.insert(id, rec);
            }
        }
        self.emit(json!({"event": "limits"}));
        let jobs: Vec<Value> = started.iter().map(|s| s.1.clone()).collect();
        for (id, _, plan) in started {
            self.spawn(&id, Some(plan));
        }
        Ok(json!({"jobs": jobs}))
    }
}

/// The host that gets the key when it is tested.
fn test_host(p: &plugin::Plugin) -> Option<String> {
    let call = p.calls.as_ref()?.test.as_ref()?;
    call.host.clone().or_else(|| p.api_hosts.first().cloned())
}

/// A plugin as the page needs it: what it can do and what each host receives, without the request templates.
fn shown(l: &Loaded, port: u16) -> Value {
    let p = &l.plugin;
    let mut v = json!(p);
    for k in ["calls", "errors", "format"] {
        v.as_object_mut().map(|o| o.remove(k));
    }
    for m in v["models"].as_array_mut().into_iter().flatten() {
        let mut files = Vec::new();
        for x in m["modes"].as_array_mut().into_iter().flatten() {
            x.as_object_mut().map(|o| (o.remove("submit"), o.remove("workflow")));
            files.extend(x["needs_files"].as_array().into_iter().flatten().cloned());
        }
        files.dedup();
        m["needs_files"] = files.into();
    }
    v["test_host"] = json!(test_host(p));
    v["headers"] = json!(p.calls.as_ref().map(|c| &c.headers));
    v["finds"] = json!(p.finds());
    v["key_hosts"] = json!(p.key_hosts());
    if p.online() {
        v["calls"] = json!(p.every_call());
        v["bills"] = json!(p.bills_in_words());
        v["receives"] = p.receives().iter().map(|(h, gets)| json!({"host": h, "gets": gets})).collect();
    } else {
        v["calls"] = json!(l.local_calls(port));
        v["bills"] = json!("ComfyUI runs on this computer, so no service charges for a clip. Studio refuses workflow steps that ComfyUI marks as going online. It cannot check what other add-ons do.");
        v["receives"] = json!([{"host": format!("127.0.0.1:{port}"), "gets": "The workflow, the text, the settings and the pictures. This is ComfyUI on this computer. It gets no key"}]);
    }
    v["readme"] = json!(l.readme());
    v
}

/// Serve JSON lines on standard input and output, as `Program`. Keys are never accepted here.
pub fn serve(settings: Settings) -> Result<()> {
    use std::io::{BufRead, Write};
    let say = |v: Value| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}").and_then(|_| out.flush());
    };
    let models = Models::new(settings, say)?;
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let asked: Value = serde_json::from_str(&line).unwrap_or_default();
        let done = only(&asked, &["id", "action", "args"]).and_then(|_| models.call(Caller::Program, text(&asked, "action")?, &asked["args"])).map_err(|e| models.safe(e));
        // Answers can be written to a log, so a key is not sent back in the ID either.
        let id = if models.core.keys.known.anywhere(&asked["id"]) { Value::Null } else { asked["id"].clone() };
        say(match done {
            Ok(result) => json!({"id": id, "result": result}),
            Err(e) => json!({"id": id, "error": {"code": e.code, "message": e.message, "details": e.details}}),
        });
    }
    Ok(())
}
