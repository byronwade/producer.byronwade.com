//! The local side of making shots: a queue that survives being killed, ComfyUI, and filing
//! every finished clip in its story exactly once. Online requests are only prepared and
//! filed here. See ../CONTRACT.md, sections 9 to 12, whose shapes are used unchanged.
mod cards;
pub mod comfy;
pub mod http;
pub mod online;
pub mod plugin;
mod report;
mod work;

pub use media_generate::{Caller, Problem};
pub use report::plain_report;

use media_generate::{util::*, Stories};
use online::{Models, Trust};
use plugin::Plugin;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    hash::{BuildHasher, Hasher},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// How long to wait for things. Tests use shorter waits.
#[derive(Clone, Debug)]
pub struct Pace {
    /// For one call to ComfyUI.
    pub call: Duration,
    /// For one whole download.
    pub download: Duration,
    /// Between two looks at running work.
    pub check: Duration,
    /// Between tries when ComfyUI is not there.
    pub retry: Duration,
    /// Between the five searches for a request whose reply was lost.
    pub search: Duration,
    /// Checking pauses after this long. The job stays.
    pub give_up: Duration,
}

#[derive(Clone)]
pub struct Settings {
    pub data_dir: PathBuf,
    /// A ComfyUI plugin folder. Without one, the starter workflows are used.
    pub plugin: Option<PathBuf>,
    pub port: u16,
    /// A port for this run only. It comes before the saved one and is never saved.
    pub port_now: Option<u16>,
    /// Where the media-trust program is.
    pub tools_dir: Option<PathBuf>,
    pub permission_record: Option<PathBuf>,
    /// The media-models program and its arguments.
    pub models: Option<Vec<String>>,
    /// How long that program may take to answer.
    pub models_wait: Duration,
    /// The most that finished clips may use here before they are filed.
    pub most_bytes: u64,
    pub largest_file: u64,
    /// Always left free on the disk.
    pub keep_free: u64,
    pub pace: Pace,
}

impl Settings {
    pub fn new(data_dir: PathBuf) -> Self {
        let s = Duration::from_secs;
        Settings {
            data_dir, plugin: None, port: 8188, port_now: None, tools_dir: None, permission_record: None, models: None, models_wait: s(60),
            most_bytes: 20 << 30, largest_file: 4 << 30, keep_free: 2 << 30,
            pace: Pace { call: s(15), download: s(1800), check: s(1), retry: s(5), search: s(120), give_up: s(120 * 60) },
        }
    }
}

const QUOTE_LIFE: u64 = 600;
const MOST_WAITING: usize = 500;
const RECORDS_KEPT: usize = 1000;
const ACTIVE: &[&str] = &["sending", "waiting", "running", "downloading"];
const OVER: &[&str] = &["finished", "failed", "cancelled"];

/// One job on disk: what everyone may see, and what is needed to carry on after a stop.
#[derive(Clone)]
struct Record {
    job: Value,
    own: Value,
}

struct Quote {
    made: u64,
    digest: String,
    request: Value,
    story_folder: Value,
    client_id: String,
    seed: u64,
}

struct State {
    jobs: BTreeMap<String, Record>,
    quotes: HashMap<String, Quote>,
    settings: Value,
    busy: bool,
    /// Records another program was holding when Studio started.
    held: Vec<PathBuf>,
}

type Listener = Box<dyn Fn(Value) + Send + Sync>;

struct Inner {
    s: Settings,
    state: Mutex<State>,
    wake: Condvar,
    stop: AtomicBool,
    tell: Listener,
    models: Option<Models>,
    filing: Mutex<()>,
}

pub struct Engine {
    inner: Arc<Inner>,
    worker: Option<JoinHandle<()>>,
    _only: fs::File,
}

/// A random version 4 UUID. The standard library seeds each `RandomState` from the system.
pub fn uuid() -> String {
    let n = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let (a, b) = (n() & !(0xf << 12) | (4 << 12), n() & !(0b11 << 62) | (0b10 << 62));
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", a >> 32, a >> 16 & 0xffff, a & 0xffff, b >> 48, b & 0xffff_ffff_ffff)
}

fn state_of(r: &Record) -> &str {
    text(&r.job, "state")
}

/// The place of a job in the order in which jobs were made. An older record has only the second.
fn place(r: &Record) -> (Option<u64>, Option<u64>, &str) {
    (r.own["order"].as_u64(), r.own["queued"].as_u64(), text(&r.job, "id"))
}

impl State {
    fn oldest_first(&self) -> Vec<&Record> {
        let mut all: Vec<_> = self.jobs.values().collect();
        all.sort_by(|a, b| place(a).cmp(&place(b)));
        all
    }
}

impl Engine {
    pub fn new(s: Settings, on_event: impl Fn(Value) + Send + Sync + 'static) -> Result<Engine> {
        for d in ["jobs", "files"] {
            fs::create_dir_all(s.data_dir.join(d)).map_err(io("Cannot open Studio's work folder"))?;
        }
        let only = fs::File::options().create(true).truncate(false).write(true).open(s.data_dir.join("engine.lock")).map_err(io("Cannot open Studio's work folder"))?;
        if only.try_lock().is_err() {
            return Err(problem("already_running", "Another copy of Studio is already making clips from this folder."));
        }
        let file = s.data_dir.join("settings.json");
        let settings = if file.exists() { patient(&mut 10, || read_json(&file, 1 << 20)).unwrap_or_default() } else { Value::Null };
        let settings = if settings.is_object() { settings } else { json!({}) };
        let (jobs, held) = load(&s.data_dir);
        let models = s.models.clone().filter(|m| !m.is_empty()).map(|m| Models::new(m, s.models_wait));
        let inner = Arc::new(Inner {
            s, state: Mutex::new(State { jobs, quotes: HashMap::new(), settings, busy: false, held }), wake: Condvar::new(), stop: AtomicBool::new(false),
            tell: Box::new(on_event), models, filing: Mutex::new(()),
        });
        let work = inner.clone();
        // Looking for ComfyUI can take seconds, so the first event comes from the worker too.
        let worker = std::thread::Builder::new().name("comfyui".into()).spawn(move || {
            let connections = work.local().unwrap_or_else(|_| json!([]));
            let jobs: Vec<Value> = work.lock().oldest_first().into_iter().map(|r| r.job.clone()).collect();
            (work.tell)(json!({"event": "snapshot", "jobs": jobs, "connections": connections}));
            work::run(&work)
        }).map_err(io("Cannot start"))?;
        Ok(Engine { inner, worker: Some(worker), _only: only })
    }

    pub fn call(&self, caller: Caller, action: &str, args: &Value) -> Result<Value> {
        let me = &self.inner;
        let person = ["request-start", "job-cancel", "job-check", "job-discard", "comfy-port", "online-allow", "online-off"];
        if person.contains(&action) && caller != Caller::Person {
            return Err(problem("person_only", "Only you can do this, in Studio's own window."));
        }
        if ["job-filed", "collect", "busy"].contains(&action) && caller == Caller::Assistant {
            return Err(problem("person_only", "An assistant cannot do this."));
        }
        if action == "collect" && !args["accept"].is_null() && caller != Caller::Person {
            return Err(problem("person_only", "Only you can accept a clip that Studio held back."));
        }
        let keys: &[&str] = match action {
            "check" => &["port", "folder"],
            "connections" | "limits" | "online-off" => &[],
            "collect" => &["accept"],
            "comfy-port" => &["port"],
            "request-prepare" => &["story_folder", "requests"],
            "request-start" => &["quotes", "approve"],
            "jobs" => &["story"],
            "job-cancel" | "job-check" | "job-discard" => &["job"],
            "job-filed" => &["job", "version"],
            "online-allow" => &["limits"],
            "busy" => &["busy"],
            _ => return Err(problem("unknown_action", format!("Unknown action \"{action}\""))),
        };
        only_keys(args, keys, action)?;
        match action {
            "check" => {
                let port = if args["port"].is_null() { me.port() } else { port(args)? };
                let allowed = me.lock().settings["online"].clone();
                report::report(&me.s, &me.plugin()?, port, args["folder"].as_str().map(PathBuf::from), me.models.as_ref(), &allowed)
            }
            "connections" => {
                let mut out = json!({"connections": me.local()?});
                match me.models.as_ref().map(|m| m.call("connections", &json!({}))) {
                    None => {}
                    // This engine runs ComfyUI, so only online connections come from there.
                    Some(Ok(online)) => out["connections"].as_array_mut().unwrap()
                        .extend(list(&online, "connections").iter().filter(|c| c["type"] != "comfyui").cloned()),
                    Some(Err(e)) if e.details["started"] == false => out["online"] = absent(&e),
                    // It ran and then failed. The local list still goes along.
                    Some(Err(e)) => return Err(Problem { details: json!({"connections": out["connections"], "cause": e.details}), ..e }),
                }
                Ok(out)
            }
            "limits" => match &me.models {
                Some(m) => m.call("limits", &json!({})).map(|mut l| {
                    l["confirmed"] = me.lock().settings["online"].clone();
                    l
                }),
                None => Ok(json!({"limits": {}, "spent": {}, "reserved": {}, "confirmed": null})),
            },
            "comfy-port" => {
                let port = port(args)?;
                me.set("port", json!(port))?;
                let r = me.comfy(port, &|| false).about();
                Ok(match r {
                    Ok(v) => json!({"state": "ready", "version": v["system"]["comfyui_version"]}),
                    Err(_) => json!({"state": "not_running", "version": null}),
                })
            }
            "online-allow" => {
                online::check_limits(&args["limits"])?;
                me.set("online", args["limits"].clone())?;
                (me.tell)(json!({"event": "limits"}));
                Ok(json!({"confirmed": args["limits"]}))
            }
            "online-off" => {
                me.set("online", Value::Null)?;
                (me.tell)(json!({"event": "limits"}));
                Ok(json!({"confirmed": null}))
            }
            "busy" => {
                let Some(busy) = args["busy"].as_bool() else { return bad("busy must be true or false") };
                me.lock().busy = busy;
                me.wake.notify_all();
                Ok(json!({"busy": busy}))
            }
            "request-prepare" => me.prepare(args),
            "request-start" => me.start(args),
            "jobs" => me.jobs(args),
            "job-cancel" => me.cancel(args),
            "job-check" => me.check_again(args),
            "job-discard" => me.discard(args),
            "job-filed" => me.filed(text(args, "job"), text(args, "version")).map(|job| json!({"job": job})),
            _ => me.collect(list(args, "accept")),
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.inner.wake.notify_all();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn port(args: &Value) -> Result<u16> {
    args["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).ok_or_else(|| problem("not_valid", "Choose a port from 1 to 65535"))
}

/// What a list says when its online half is missing.
fn absent(e: &Problem) -> Value {
    json!({"state": "not_answering", "code": e.code, "message": e.message})
}

/// Whether a file could not be read just now, which says nothing about what is in it.
fn unreadable(e: &Problem) -> bool {
    matches!(e.code, "disk" | "disk_full")
}

/// A virus scanner or a backup can hold a file for a moment. `tries` is shared by all files.
fn patient<T>(tries: &mut u32, read: impl Fn() -> Result<T>) -> Result<T> {
    loop {
        match read() {
            Err(e) if unreadable(&e) && *tries > 0 => *tries -= 1,
            r => return r,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read_record(data: &Path, path: &Path) -> Result<Record> {
    let v = read_json(path, 64 << 20)?;
    let (mut job, mut own) = (v["job"].clone(), v["own"].clone());
    let id = text(&job, "id");
    if !job.is_object() || !own.is_object() || !is_id(id) || path.file_stem().is_none_or(|s| s != id) {
        return Err(problem("damaged", "This job record cannot be read."));
    }
    // The wait starts again with Studio, and the folder may have moved.
    own["looking_since"] = json!(now_seconds());
    if let Some(name) = job["file"].as_str().and_then(|f| Path::new(f).file_name()).map(|n| n.to_owned()) {
        job["file"] = json!(slashes(&data.join("files").join(name)));
    }
    Ok(Record { job, own })
}

/// Keep it for a person to look at. A damaged job is never sent again.
fn set_aside(path: &Path) {
    let _ = fs::rename(path, path.with_extension("damaged"));
}

/// Read every job, and clear away partial files and files that belong to no job. Also returns
/// the records that another program is holding.
fn load(data: &Path) -> (BTreeMap<String, Record>, Vec<PathBuf>) {
    let (mut jobs, mut held, mut unsure, mut tries, mut whole) = (BTreeMap::new(), Vec::new(), HashSet::new(), 10, true);
    let Ok(records) = fs::read_dir(data.join("jobs")) else { return (jobs, held) };
    for e in records {
        let Ok(e) = e else {
            whole = false;
            continue;
        };
        let path = e.path();
        let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        match path.extension().and_then(|x| x.to_str()) {
            Some("damaged") => drop(unsure.insert(id)),
            Some("json") => match patient(&mut tries, || read_record(data, &path)) {
                Ok(r) => drop(jobs.insert(id, r)),
                Err(e) => {
                    unsure.insert(id);
                    if unreadable(&e) { held.push(path) } else { set_aside(&path) }
                }
            },
            _ => {}
        }
    }
    for e in fs::read_dir(data.join("files")).into_iter().flatten().flatten() {
        let path = e.path();
        let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // A clip is deleted only when every record was seen and none could be its own.
        let wanted = !whole || unsure.contains(&id) || jobs.get(&id).is_some_and(|r: &Record| r.job["file"].is_string());
        if !wanted || path.extension().is_some_and(|x| x == "part") {
            let _ = fs::remove_file(path);
        }
    }
    (jobs, held)
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn port(&self) -> u16 {
        self.s.port_now.unwrap_or_else(|| self.lock().settings["port"].as_u64().map_or(self.s.port, |p| p as u16))
    }

    fn comfy<'a>(&self, port: u16, stop: &'a dyn Fn() -> bool) -> comfy::Comfy<'a> {
        comfy::Comfy { port, timeout: self.s.pace.call, download: self.s.pace.download, stop }
    }

    fn plugin(&self) -> Result<Plugin> {
        self.s.plugin.as_deref().map_or_else(|| Ok(Plugin::starter()), Plugin::open)
    }

    fn set(&self, key: &str, value: Value) -> Result<()> {
        let mut st = self.lock();
        let mut new = st.settings.clone();
        new[key] = value;
        write_atomic(&self.s.data_dir.join("settings.json"), new.to_string().as_bytes())?;
        st.settings = new;
        Ok(())
    }

    fn local(&self) -> Result<Value> {
        let p = self.plugin()?;
        let port = self.port();
        let running = self.comfy(port, &|| false).about().is_ok();
        let mut c = p.about.clone();
        c["key"] = json!("none");
        c["online"] = json!(false);
        c["port"] = json!(port);
        c["state"] = json!(if running { "ready" } else { "not_running" });
        Ok(json!([c]))
    }

    /// Change a job on disk first, then here, then tell the page.
    fn change(&self, id: &str, what: &str, f: impl FnOnce(&mut Record)) -> Result<Value> {
        self.change_in(self.lock(), id, what, f)
    }

    /// The same, for a caller that first looked at the state and needs it to stay so.
    fn change_in(&self, mut st: MutexGuard<'_, State>, id: &str, what: &str, f: impl FnOnce(&mut Record)) -> Result<Value> {
        let Some(old) = st.jobs.get(id) else { return Err(problem("no_job", "This job is not in the list any more.")) };
        let mut new = old.clone();
        f(&mut new);
        self.keep(&new)?;
        let job = new.job.clone();
        st.jobs.insert(id.into(), new);
        drop(st);
        (self.tell)(json!({"event": "job", "change": what, "job": job}));
        Ok(job)
    }

    /// Take in records that could not be read at the start.
    fn read_held(&self) {
        let held = std::mem::take(&mut self.lock().held);
        for path in held {
            match read_record(&self.s.data_dir, &path) {
                Ok(r) => {
                    let job = r.job.clone();
                    self.lock().jobs.insert(text(&job, "id").into(), r);
                    (self.tell)(json!({"event": "job", "change": "added", "job": job}));
                }
                Err(e) if unreadable(&e) => {
                    if path.exists() {
                        self.lock().held.push(path);
                    }
                }
                Err(_) => set_aside(&path),
            }
        }
    }

    fn keep(&self, r: &Record) -> Result<()> {
        let v = json!({"job": r.job, "own": r.own});
        write_atomic(&self.s.data_dir.join("jobs").join(format!("{}.json", text(&r.job, "id"))), v.to_string().as_bytes())
    }

    fn trust(&self) -> Trust<'_> {
        Trust { tools: self.s.tools_dir.as_deref(), record: self.s.permission_record.as_deref(), work: &self.s.data_dir }
    }

    /// Everything a local quote shows and everything its digest covers.
    fn quote(&self, r: &Value, client_id: &str, seed: u64) -> Result<(Value, String, plugin::Plan, Value, Vec<Value>, Plugin)> {
        check_request(r)?;
        let plugin = self.plugin()?;
        let plan = plugin.plan(r, seed)?;
        let grants = self.trust().check(r, plan.mode["sound"] != "never")?;
        let mut pictures = Vec::new();
        for role in ["first_frame", "last_frame"] {
            let p = &r[role];
            if p.is_null() {
                continue;
            }
            let path = media_core::media_file(&p["path"])?;
            if hash_file(&path).map_err(io("Cannot read a picture"))? != text(p, "sha256") {
                return Err(problem("changed", "A picture changed after this request was made. Prepare it again."));
            }
            let limits = &plan.mode["pictures"];
            let look = media_generate::media::probe(&path)?;
            let size = fs::metadata(&path).map_or(0, |m| m.len());
            let ratio = look.width as f64 / look.height.max(1) as f64;
            let most = limits["max_mb"].as_u64().unwrap_or(50) << 20;
            if look.kind != "picture" || size > most || look.width.min(look.height) < limits["min_side"].as_u64().unwrap_or(16)
                || ratio < limits["aspect_min"].as_f64().unwrap_or(0.) || ratio > limits["aspect_max"].as_f64().unwrap_or(f64::MAX) {
                return Err(problem("unsupported", "This model cannot use a picture of this size or shape."));
            }
            pictures.push(json!({"name": if role == "first_frame" { "First frame" } else { "Last frame" }, "role": role, "path": p["path"], "bytes": size,
                "sha256": p["sha256"]}));
        }
        let flow = plugin.fill(&plan);
        let port = self.port();
        let digest = hash(&json!([flow, pictures.iter().map(|p| &p["sha256"]).collect::<Vec<_>>(), port, plugin.digest, grants, client_id, r["extends"], r["shot"]]));
        let view = json!({
            "shot": r["shot"], "online": false, "stand_in": plugin.about["stand_in"] == true, "connection": plugin.id(), "model": plan.model["name"],
            "mode": plan.mode["id"], "mode_name": plan.mode["name"], "seconds_wanted": r["seconds"], "seconds_made": plan.seconds.map(num),
            "size": plan.size, "aspect": plan.aspect, "seed": seed,
            "cost": {"known": true, "currency": null, "amount": "0", "how": "Made on this computer", "checked": null, "source": null, "old": false},
            "leaves": {"to": [format!("127.0.0.1:{port}")], "text": plan.prompt, "pictures": pictures, "settings": plan.settings,
                "also": "Nothing leaves this computer. ComfyUI's own add-ons may go online, and Studio cannot check what they do."},
            "left_out": plan.left_out, "warnings": plan.warnings, "refused": null, "digest": digest,
        });
        Ok((view, digest, plan, flow, grants, plugin))
    }

    fn prepare(&self, args: &Value) -> Result<Value> {
        let folder = media_core::local_path(&args["story_folder"])?;
        let requests = list(args, "requests");
        if requests.is_empty() || requests.len() > 100 {
            return bad("Choose between 1 and 100 shots");
        }
        let mine = self.plugin()?.id().to_owned();
        let (mut quotes, mut online) = (vec![Value::Null; requests.len()], Vec::new());
        let refused = |r: &Value, e: Problem, online: bool| json!({"id": null, "digest": null, "shot": r["shot"], "connection": text(&r["target"], "connection"),
            "online": online, "refused": {"code": e.code, "message": e.message}});
        let mut silent: Option<Problem> = None;
        for (i, r) in requests.iter().enumerate() {
            let to = text(&r["target"], "connection");
            if to != mine {
                let off = match &silent {
                    Some(e) => Err(Problem::clone(e)),
                    None => online::off(self.models.as_ref(), &self.lock_settings("online"), to),
                };
                // One long wait is enough for all of these shots.
                silent = off.as_ref().err().filter(|e| e.code == "online_unavailable").cloned();
                match off.and_then(|off| off.map_or_else(|| same_request(&args["story_folder"], r), Err)) {
                    Err(e) => quotes[i] = refused(r, e, true),
                    Ok(()) => online.push(i),
                }
                continue;
            }
            let (id, client_id) = (format!("q-{}", uuid()), uuid());
            let seed = r["target"]["seed"].as_u64().unwrap_or_else(|| u64::from_str_radix(&uuid()[..8], 16).unwrap_or(1));
            quotes[i] = match self.quote(r, &client_id, seed).and_then(|q| same_request(&args["story_folder"], r).map(|_| q)) {
                Err(e) => refused(r, e, false),
                Ok((mut view, digest, ..)) => {
                    let made = now_seconds();
                    view["id"] = json!(id);
                    view["expires"] = json!(stamp(made + QUOTE_LIFE));
                    let mut st = self.lock();
                    st.quotes.retain(|_, q| q.made + QUOTE_LIFE > made);
                    if st.quotes.len() >= 1000 {
                        return bad("Too many requests are waiting for an answer. Start or leave some first.");
                    }
                    st.quotes.insert(id, Quote { made, digest, request: r.clone(), story_folder: json!(slashes(&folder)), client_id, seed });
                    view
                }
            };
        }
        let mut out = json!({"total": {"amount": "0", "currency": null}, "limits": {"limits": {}, "spent": {}, "reserved": {}}});
        if !online.is_empty() {
            let ask: Vec<&Value> = online.iter().map(|i| &requests[*i]).collect();
            let r = self.models.as_ref().unwrap().call("request-prepare", &json!({"story_folder": args["story_folder"], "requests": ask})).and_then(|r| {
                let whole = list(&r, "quotes").len() == online.len();
                if whole { Ok(r) } else { Err(problem("online", "The answer from online models does not match these shots. Nothing was sent.")) }
            });
            match r {
                Ok(r) => {
                    for (i, q) in online.iter().zip(list(&r, "quotes")) {
                        quotes[*i] = q.clone();
                    }
                    out["total"] = r["total"].clone();
                    out["limits"] = r["limits"].clone();
                }
                // Shots made on this computer can still go ahead.
                Err(e) => for i in online {
                    quotes[i] = refused(&requests[i], e.clone(), true);
                },
            }
        }
        out["quotes"] = json!(quotes);
        Ok(out)
    }

    fn lock_settings(&self, key: &str) -> Value {
        self.lock().settings[key].clone()
    }

    fn start(&self, args: &Value) -> Result<Value> {
        let asked = list(args, "quotes");
        if asked.is_empty() {
            return bad("Choose at least one quote");
        }
        let mut found = Vec::new();
        {
            let mut st = self.lock();
            let live = |q: &Quote| q.made + QUOTE_LIFE > now_seconds();
            for a in asked {
                only_keys(a, &["id", "digest"], "A quote")?;
                match st.quotes.get(text(a, "id")) {
                    None => return Err(problem("not_found", "This quote was already used, has expired or belongs to an online model. Online requests are started from Studio's Models page.")),
                    Some(q) if !live(q) => return Err(problem("expired", "This quote is more than 10 minutes old. Prepare it again.")),
                    Some(q) if q.digest != text(a, "digest") => return Err(problem("changed", "This request changed. Look at it again before starting.")),
                    _ => {}
                }
            }
            if !args["approve"].is_null() {
                return bad("Local requests cost nothing, so there is no price to approve.");
            }
            if st.jobs.values().filter(|r| state_of(r) == "queued").count() + asked.len() > MOST_WAITING {
                return Err(problem("queue_full", "Too many clips are waiting already. Let some finish first."));
            }
            // An approval works once, whatever happens next.
            for a in asked {
                found.extend(st.quotes.remove(text(a, "id")));
            }
        }
        if found.len() != asked.len() {
            return bad("The same quote is listed twice");
        }
        let mut records = Vec::new();
        for q in &found {
            let (view, digest, plan, flow, grants, plugin) = self.quote(&q.request, &q.client_id, q.seed)?;
            if digest != q.digest {
                return Err(problem("changed", "This request changed. Look at it again before starting."));
            }
            same_request(&q.story_folder, &q.request)?;
            records.push(record(q, &view, &plan, flow, &grants, &plugin));
        }
        let (mut jobs, mut saved) = (Vec::new(), Ok(()));
        {
            let mut st = self.lock();
            let first = st.jobs.values().filter_map(|r| r.own["order"].as_u64()).max().map_or(0, |n| n + 1);
            for (n, mut r) in (first..).zip(records) {
                r.own["order"] = json!(n);
                saved = self.keep(&r);
                if saved.is_err() {
                    break;
                }
                jobs.push(r.job.clone());
                st.jobs.insert(text(&r.job, "id").into(), r);
            }
        }
        for job in &jobs {
            (self.tell)(json!({"event": "job", "change": "added", "job": job}));
        }
        self.wake.notify_all();
        saved.map(|()| json!({"jobs": jobs}))
    }

    fn jobs(&self, args: &Value) -> Result<Value> {
        let story = &args["story"];
        let mut all: Vec<Value> = self.lock().oldest_first().into_iter().map(|r| r.job.clone()).collect();
        all.retain(|j| story.is_null() || j["story"] == *story);
        let mut out = json!({});
        if let Some(m) = &self.models {
            let ask = if story.is_null() { json!({}) } else { json!({"story": story}) };
            match m.call("jobs", &ask) {
                Ok(online) => all.extend(list(&online, "jobs").iter().cloned()),
                Err(e) => out["online"] = absent(&e),
            }
        }
        // Both lists are in the order in which their jobs were made, and jobs of the same second stay in it.
        all.sort_by(|a, b| text(a, "started").cmp(text(b, "started")));
        out["jobs"] = json!(all);
        Ok(out)
    }

    fn cancel(&self, args: &Value) -> Result<Value> {
        let id = text(args, "job");
        let before = self.lock().jobs.get(id).cloned().ok_or_else(|| problem("no_job", "This job is not in the list any more."))?;
        let state = state_of(&before);
        if OVER.contains(&state) {
            return Ok(json!({"job": before.job, "stopped": state == "cancelled", "message": "This job is already over."}));
        }
        self.change(id, "state", |r| {
            r.own["cancel"] = json!(true);
            r.own["looking_since"] = json!(now_seconds());
            r.own["paused"] = json!(false);
            r.own["searches"] = json!(0);
            r.own["next_search"] = json!(0);
            r.own["closed"] = json!(0);
            // Nothing was sent yet, so this is always clean.
            if state_of(r) == "queued" && r.own["sending"] != true {
                finish(r, "cancelled", "Cancelled before it started", None);
            }
        })?;
        self.wake.notify_all();
        // The worker stops it and checks that it stopped.
        let end = Instant::now() + self.s.pace.call.min(Duration::from_secs(10));
        loop {
            let r = self.lock().jobs.get(id).cloned().unwrap_or_else(|| before.clone());
            let (state, over) = (state_of(&r).to_owned(), Instant::now() > end);
            let message = match state.as_str() {
                "cancelled" => "Stopped.",
                "finished" | "failed" | "downloading" => "It finished before it could be stopped.",
                _ if over => "ComfyUI has not stopped it yet. Studio keeps trying.",
                _ => {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
            };
            return Ok(json!({"job": r.job, "stopped": state == "cancelled", "message": message}));
        }
    }

    /// Delete a finished clip nobody wants, so it stops using space here.
    fn discard(&self, args: &Value) -> Result<Value> {
        let _one = self.filing.lock().unwrap_or_else(|e| e.into_inner());
        let id = text(args, "job");
        let r = self.lock().jobs.get(id).cloned().ok_or_else(|| problem("no_job", "This job is not in the list any more."))?;
        if state_of(&r) != "finished" || r.job["version"].is_string() {
            return Err(problem("not_finished", "Only a finished clip that is not in a story yet can be discarded."));
        }
        let job = self.change(id, "state", |r| {
            finish(r, "cancelled", "Discarded", None);
            r.job["file"] = Value::Null;
        })?;
        if let Some(f) = r.job["file"].as_str() {
            let _ = fs::remove_file(f);
        }
        self.wake.notify_all();
        Ok(json!({"job": job}))
    }

    fn check_again(&self, args: &Value) -> Result<Value> {
        let id = text(args, "job");
        if let Some(r) = self.lock().jobs.get(id).filter(|r| OVER.contains(&state_of(r))) {
            return Ok(json!({"job": r.job}));
        }
        let job = self.change(id, "state", |r| {
            r.own["paused"] = json!(false);
            r.own["searches"] = json!(0);
            r.own["next_search"] = json!(0);
            r.own["looking_since"] = json!(now_seconds());
        })?;
        self.wake.notify_all();
        Ok(json!({"job": job}))
    }

    /// Note which version a job became. Nothing is deleted until the story is seen to hold it.
    fn filed(&self, id: &str, version: &str) -> Result<Value> {
        if !is_id(version) {
            return bad("Name the version this job became");
        }
        if !self.lock().jobs.contains_key(id) {
            if let Some(m) = &self.models {
                let all = m.call("jobs", &json!({}))?;
                let j = list(&all, "jobs").iter().find(|j| j["id"] == id).ok_or_else(|| problem("no_job", "This job is not in the list any more."))?;
                in_story(j, version)?;
                return m.call("job-filed", &json!({"job": id, "version": version})).map(|r| r["job"].clone());
            }
        }
        let mut file = None;
        let job = {
            let r = self.lock().jobs.get(id).cloned().ok_or_else(|| problem("no_job", "This job is not in the list any more."))?;
            if state_of(&r) != "finished" {
                return Err(problem("not_finished", "This job has not finished."));
            }
            in_story(&r.job, version)?;
            if r.job["version"].is_string() {
                return Ok(r.job);
            }
            self.change(id, "filed", |r| {
                file = r.job["file"].as_str().map(PathBuf::from);
                r.job["version"] = json!(version);
                r.job["file"] = Value::Null;
            })?
        };
        // The story holds its own copy now.
        if let Some(f) = file {
            let _ = fs::remove_file(f);
        }
        self.tidy();
        self.wake.notify_all();
        Ok(job)
    }

    /// Forget the oldest finished records, never one whose clip has not been filed.
    fn tidy(&self) {
        let mut st = self.lock();
        let done: Vec<String> = st.oldest_first().into_iter()
            .filter(|r| r.job["version"].is_string() || matches!(state_of(r), "failed" | "cancelled"))
            .map(|r| text(&r.job, "id").into()).collect();
        for id in done.iter().take(done.len().saturating_sub(RECORDS_KEPT)) {
            let _ = fs::remove_file(self.s.data_dir.join("jobs").join(format!("{id}.json")));
            st.jobs.remove(id);
        }
    }

    /// Put every finished clip in its story. Safe to call at any time and as often as wanted:
    /// a story keeps one version for one job.
    fn collect(&self, accept: &[Value]) -> Result<Value> {
        let _one = self.filing.lock().unwrap_or_else(|e| e.into_inner());
        let mut ready: Vec<(Value, bool)> = self.lock().oldest_first().into_iter().map(|r| (r.job.clone(), false)).collect();
        let mut held = Vec::new();
        if let Some(m) = &self.models {
            match m.call("jobs", &json!({})) {
                Ok(v) => ready.extend(list(&v, "jobs").iter().filter(|j| j["connection"] != "comfyui").map(|j| (j.clone(), true))),
                Err(e) => held.push(json!({"job": null, "code": e.code, "message": e.message})),
            }
        }
        ready.retain(|(j, _)| j["state"] == "finished" && j["version"].is_null());
        let mut filed = Vec::new();
        for (j, online) in ready {
            let done = (|| {
                media_generate::same_story(&j["story_folder"], text(&j, "story"))?;
                if online {
                    look_twice(&j, accept.contains(&j["id"]), self.s.largest_file)?;
                }
                let mut add = json!({"folder": j["story_folder"], "shot": j["shot"], "file": j["file"], "made": j["made"], "inputs": j["inputs"],
                    "people": j["people"], "subjects": j["subjects"], "job": j["id"]});
                if j["extends"].is_string() {
                    add["extends"] = j["extends"].clone();
                }
                let v = Stories::new().call(Caller::Program, "version-add", &add)?["version"]["id"].clone();
                self.filed(text(&j, "id"), v.as_str().unwrap_or(""))?;
                Ok::<_, Problem>(v)
            })();
            match done {
                Ok(v) => filed.push(json!({"job": j["id"], "shot": j["shot"], "version": v})),
                Err(e) => held.push(json!({"job": j["id"], "code": e.code, "message": e.message})),
            }
        }
        Ok(json!({"filed": filed, "held": held}))
    }
}

/// Fail unless this job is, or may now be called, this version of its own story.
fn in_story(j: &Value, version: &str) -> Result<()> {
    if j["version"].is_string() {
        return if j["version"] == version { Ok(()) } else { Err(problem("already_filed", "This job already became another version.")) };
    }
    let file = media_core::media_file(&j["file"])?;
    media_generate::holds(&j["story_folder"], text(j, "story"), text(j, "shot"), text(j, "id"), version, &file)
}

/// A request has to be what its story says now. Without this, whoever hands it over could leave
/// out a real person or bring in a picture from anywhere. The model and its settings are free to
/// differ, because the quote shows them.
fn same_request(folder: &Value, r: &Value) -> Result<()> {
    let (action, mut ask) = ("shot-request", json!({"folder": folder, "shot": r["shot"]}));
    let action = if r["extends"].is_null() { action } else {
        let next = list(r, "parts").iter().find(|p| p["id"] == "action").map_or("", |p| text(p, "text"));
        ask["version"] = r["extends"].clone();
        ask["seconds"] = r["seconds"].clone();
        ask["text"] = json!(next);
        "extend-request"
    };
    let now = Stories::new().call(Caller::Program, action, &ask)?;
    let compared = |r: &Value| {
        let mut r = r.clone();
        r["target"] = Value::Null;
        r["revision"] = Value::Null;
        // The same folder can be written in several ways.
        let same = |p: &mut Value| if let Some(s) = p["path"].as_str() {
            let s = s.replace('\\', "/");
            p["path"] = json!(if cfg!(windows) { s.to_lowercase() } else { s });
        };
        r["references"].as_array_mut().into_iter().flatten().for_each(same);
        ["first_frame", "last_frame"].iter().for_each(|f| same(&mut r[*f]));
        r
    };
    if compared(&now["requests"][0]) != compared(r) {
        return Err(problem("changed", "This request is not what the story says now. Prepare the shot again."));
    }
    Ok(())
}

/// A clip that was paid for is never thrown away here, only held back with a reason.
/// A person may accept one that opens but does not match.
fn look_twice(j: &Value, accepted: bool, largest: u64) -> Result<()> {
    let file = media_core::media_file(&j["file"])?;
    if fs::metadata(&file).map_or(0, |m| m.len()) > largest {
        return Err(problem("too_large", "This file is larger than Studio allows."));
    }
    let m = media_generate::media::inspect(&file)?;
    if accepted {
        return Ok(());
    }
    let settings = &j["made"]["settings"];
    if let Some(want) = plugin::sizes(text(settings, "size")) {
        let short = m.width.min(m.height) as f64;
        if (short / want as f64 - 1.).abs() > 0.1 {
            return Err(problem("wrong_size", format!("The result is {} by {}, but {} was asked for. Look at it before using it.", m.width, m.height, text(settings, "size"))));
        }
    }
    if let Some(want) = settings["seconds"].as_f64() {
        if m.kind != "video" {
            return Err(problem("wrong_type", "A clip was asked for, but a picture came back."));
        }
        if (m.seconds - want).abs() > (want * 0.1).max(0.5) {
            return Err(problem("wrong_length", format!("The clip is {} seconds long, but {want} were asked for. Look at it before using it.", num(m.seconds))));
        }
    }
    Ok(())
}

fn check_request(r: &Value) -> Result<()> {
    only_keys(r, &["format", "story", "shot", "revision", "makes", "target", "parts", "avoid", "seconds", "aspect", "first_frame", "last_frame", "extends",
        "references", "realistic", "people", "inputs", "waiting"], "A request")?;
    if r["format"] != "logiccut.request/1" || !r["shot"].as_str().is_some_and(is_id) || !r["story"].as_str().is_some_and(is_id) || !r["inputs"].is_object() {
        return bad("This request cannot be read. Prepare the shot again.");
    }
    only_keys(&r["target"], &["connection", "model", "mode", "size", "sound", "seed", "options"], "A target")?;
    if r["waiting"].is_object() {
        return Err(problem("waiting", text(&r["waiting"], "message")));
    }
    if let Some(p) = list(r, "parts").iter().find(|p| !list(p, "missing_traits").is_empty()) {
        let traits: Vec<&str> = list(p, "missing_traits").iter().filter_map(Value::as_str).collect();
        return Err(problem("missing_trait", format!("The text for {} left out \"{}\". Put it back, or unlock it.", text(p, "label"), traits.join("\", \""))));
    }
    Ok(())
}

fn record(q: &Quote, view: &Value, plan: &plugin::Plan, flow: Value, grants: &[Value], plugin: &Plugin) -> Record {
    let r = &q.request;
    let id = &q.client_id;
    let mut subjects: Vec<&str> = list(r, "people").iter().map(|p| text(p, "subject")).collect();
    let mut shown: Vec<&str> = list(r, "parts").iter().filter(|p| text(p, "id").starts_with("character-")).map(|_| "invented").collect();
    for f in ["first_frame", "last_frame"].map(|f| &r[f]).into_iter().filter(|f| f.is_object()) {
        shown.push(text(f, "people"));
        subjects.extend(list(f, "subjects").iter().filter_map(Value::as_str));
    }
    subjects.sort();
    subjects.dedup();
    let people = if !subjects.is_empty() { "real" } else if shown.contains(&"invented") { "invented" } else { "none" };
    let frame = |f: &str| if r[f].is_object() { json!({"sha256": r[f]["sha256"]}) } else { Value::Null };
    let made = json!({
        "by": "connection", "connection": plugin.id(), "plugin_version": plugin.about["version"], "plugin_digest": plugin.digest,
        "model": plan.model["id"], "mode": plan.mode["id"], "seed": q.seed,
        "settings": {"seconds": plan.seconds.map(num), "size": plan.size, "aspect": plan.aspect, "options": plan.options}, "prompt": plan.prompt,
        "parts": r["parts"], "references": [], "first_frame": frame("first_frame"), "last_frame": frame("last_frame"), "permissions": grants,
        "job": id, "task_id": null, "seconds_taken": null,
        "cost": {"currency": null, "estimate": null, "charged": null, "note": "Made on this computer. No charge."}, "stand_in": view["stand_in"],
    });
    let job = json!({
        "id": id, "story": r["story"], "story_folder": q.story_folder, "shot": r["shot"], "extends": r["extends"], "connection": plugin.id(),
        "model": plan.model["id"], "mode": plan.mode["id"], "state": "queued", "words": "Waiting its turn", "progress": null, "started": now(),
        "task_id": null, "can_cancel": true, "stand_in": view["stand_in"], "file": null, "version": null,
        "cost": {"currency": null, "estimate": null, "charged": null}, "error": null,
    });
    let names: Vec<&Value> = ["first_frame", "last_frame"].iter().filter_map(|f| plan.values.get(*f)).collect();
    let own = json!({
        "request": r, "flow": flow, "output": plan.mode["workflow"]["output"], "pictures": view["leaves"]["pictures"],
        "names": names,
        "needs_files": plan.mode["needs_files"], "uploads": plugin::uploads(&plan.mode).iter().map(|u| json!([u.0, u.1])).collect::<Vec<_>>(),
        "expect": {"kind": plan.mode["makes"], "width": plan.values["width"], "height": plan.values["height"], "frames": plan.values.get("frames"),
            "fps": plan.settings["fps"]},
        "sound": plan.mode["sound"], "made": made, "inputs": r["inputs"], "people": people, "subjects": subjects, "cancel": false,
    });
    Record { job, own }
}

fn finish(r: &mut Record, state: &str, words: &str, error: Option<Problem>) {
    r.job["state"] = json!(state);
    r.job["words"] = json!(words);
    r.job["can_cancel"] = json!(false);
    r.job["progress"] = Value::Null;
    r.job["error"] = error.map_or(Value::Null, |e| json!({"code": e.code, "message": e.message}));
}
