//! Sending an approved request once, following it, and bringing the clip home. Every step is on disk
//! before the network is used, so that a crash can cost time but not a second payment.
use crate::{
    bills,
    clean::Known,
    money,
    net::{encode, Ask, Fail, Url},
    plan::{Plan, Show},
    plugin::{Call, ErrorKind, Found, Loaded, Phase, Plugin},
    template::Fill,
    text,
    util::{is_id, parse_time, problem, read_json, read_patient, sha, stamp, write_within, Money, Result},
    Core, Held, State,
};
use serde_json::{json, Map, Value};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const MOST: u64 = 4 << 30;

/// When Studio looks for a clip whose answer was lost, in seconds after it begins.
const LOOKS: [f64; 5] = [5., 35., 125., 305., 595.];

pub fn over(rec: &Value) -> bool {
    matches!(rec["job"]["state"].as_str(), Some("finished" | "failed" | "cancelled"))
}

fn state(rec: &Value) -> &str {
    rec["job"]["state"].as_str().unwrap_or("")
}

fn put(rec: &mut Value, name: &str, words: &str) {
    let same = state(rec) == name;
    let j = &mut rec["job"];
    (j["state"], j["words"], j["error"], j["host"]) = (json!(name), json!(words), Value::Null, Value::Null);
    if !same {
        j["progress"] = Value::Null;
    }
}

/// It is not followed from here on.
fn finish_as(rec: &mut Value, name: &str, words: &str, error: Option<Value>) {
    put(rec, name, words);
    let j = &mut rec["job"];
    (j["error"], j["can_cancel"], j["progress"]) = (json!(error), json!(false), Value::Null);
}

pub struct Trouble {
    pub kind: ErrorKind,
    /// Studio's own sentence.
    pub message: String,
    /// The error code of the service, if it is a plain one. It is saved.
    pub code: Option<String>,
    /// The service's own words with every key taken out. They are shown once and never saved.
    pub words: Option<String>,
}

impl Trouble {
    fn own(kind: ErrorKind, message: String) -> Trouble {
        Trouble { kind, message, code: None, words: None }
    }

    pub(crate) fn said(words: Option<String>) -> Trouble {
        Trouble { words, ..Trouble::own(ErrorKind::Failed, String::new()) }
    }
}

/// What is asked about a job.
#[derive(Clone, Copy, PartialEq)]
pub enum What {
    Submit,
    Find,
    Check,
    /// As `Check`, for a clip that Studio does not follow. Only this can bring back one that ended.
    Again,
    Cancel,
}

pub struct Answer {
    pub status: u16,
    pub json: Value,
    pub problem: Option<Trouble>,
    /// Seconds the service asks to wait.
    pub retry: Option<u64>,
    /// Whether there is a word about the state of the clip, and what the plugin says that it means.
    pub says: bool,
    pub phase: Option<Phase>,
    /// The service says clearly that it has no such clip, or that the clip ended without one. No answer, an error or an odd
    /// answer never says that.
    pub nothing: bool,
}

impl Answer {
    pub(crate) fn key_refused(&self) -> bool {
        self.problem.as_ref().is_some_and(|t| t.kind == ErrorKind::KeyRefused)
    }

    /// Any word but an end means that the clip is being made.
    fn being_made(&self) -> bool {
        self.problem.is_none() && self.says && matches!(self.phase, None | Some(Phase::Waiting | Phase::Running))
    }
}

/// A request body as it is sent, and the same with a name in place of each picture.
#[derive(Clone, Copy)]
pub struct Body<'a> {
    pub bytes: &'a [u8],
    pub named: &'a Value,
}

pub fn address(l: &Loaded, call: &Call, about: Option<(&str, &str)>) -> Result<Url> {
    let mut values = Map::new();
    let mut path = call.path.clone();
    if let Some((task, client)) = about {
        path = path.replace("{task_id}", task);
        values.insert("task_id".into(), json!(task));
        values.insert("client_id".into(), json!(client));
    }
    let query = Fill { values: &values, tags: &[], picture: &|_, _| Value::Null }.fill(&call.query.clone().into())?;
    let pairs: Vec<String> = query.as_object().into_iter().flatten().map(|(k, v)| format!("{}={}", encode(k), encode(&plain(v)))).collect();
    let host = call.host.as_ref().unwrap_or(&l.plugin.api_hosts[0]);
    let scheme = if l.plugin.stand_in { "http" } else { "https" };
    let mark = if pairs.is_empty() { "" } else { "?" };
    Url::parse(&format!("{scheme}://{host}{path}{mark}{}", pairs.join("&"))).ok_or_else(|| problem("failed", "This plugin's address cannot be used."))
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

fn at<'a>(json: &'a Value, pointer: &Option<String>) -> Option<&'a Value> {
    json.pointer(pointer.as_deref()?).filter(|v| !v.is_null())
}

/// What went wrong, from the plugin's list: by code first, because one status can mean different things.
fn trouble(p: &Plugin, status: u16, code: Option<&Value>, message: Option<&Value>, known: &Known) -> Trouble {
    let list = p.errors.as_ref().map_or(&[][..], |e| &e.list);
    let by_code = code.and_then(|c| list.iter().find(|row| row.code.iter().any(|x| plain(x) == plain(c))));
    let row = by_code.or_else(|| list.iter().find(|row| row.http.contains(&status)));
    let n = &p.name;
    let (kind, say) = match (row, status) {
        (Some(row), _) => (row.kind, row.say.clone()),
        (None, 401) => (ErrorKind::KeyRefused, format!("{n} did not accept this key. Check it or make a new one.")),
        (None, 403) => (ErrorKind::NoAccess, format!("{n} does not allow this for your account.")),
        (None, 429) => (ErrorKind::Busy, format!("{n} is busy, or this account is at its limit.")),
        (None, 400..=499) => (ErrorKind::BadRequest, format!("{n} did not accept this request.")),
        (None, 500..) => (ErrorKind::ServiceDown, format!("{n} is not available right now.")),
        _ => (ErrorKind::Failed, format!("{n} reported a problem.")),
    };
    let code = code.filter(|c| c.is_string() || c.is_number()).map(plain).filter(|c| short(c, 64, b"._-") && !known.has(c));
    Trouble { kind, message: say, code, words: message.and_then(|m| known.words(&plain(m))) }
}

/// Whether a value says which clip it is about: the number is a whole value in it, under whatever name the service gives it.
fn holds(v: &Value, number: &str) -> bool {
    match v {
        Value::Object(o) => o.values().any(|v| holds(v, number)),
        Value::Array(a) => a.iter().any(|v| holds(v, number)),
        one => plain(one) == number,
    }
}

/// The place that a pointer is in: `/data/0` for `/data/0/id`.
fn around(pointer: &str) -> &str {
    &pointer[..pointer.rfind('/').unwrap_or(0)]
}

/// `about` is the task number, the job and what was asked.
pub fn read_answer(l: &Loaded, status: u16, retry: Option<u64>, bytes: &[u8], known: &Known, about: Option<(&str, &str, What)>) -> Answer {
    let p = &l.plugin;
    let empty = bytes.iter().all(u8::is_ascii_whitespace);
    let json: Option<Value> = if empty { Some(Value::Null) } else { serde_json::from_slice(bytes).ok() };
    let good = (200..300).contains(&status);
    let odd = |message: String| Some(Trouble::own(ErrorKind::Failed, message));
    let mut problem = match &json {
        _ if (300..400).contains(&status) => odd(format!("{} sent Studio to another address, which is not allowed.", p.name)),
        None if good => odd(format!("{} answered in a way Studio cannot read. The plugin may need an update.", p.name)),
        Some(j) if good && p.calls.iter().flat_map(|c| &c.good).all(|g| j.pointer(&g.at).is_some_and(|v| g.is.contains(v))) => None,
        j => {
            let j = j.as_ref().unwrap_or(&Value::Null);
            let e = p.errors.as_ref();
            Some(trouble(p, status, e.and_then(|e| at(j, &e.code)), e.and_then(|e| at(j, &e.message)), known))
        }
    };
    let mut json = json.unwrap_or_default();
    let check = p.calls.as_ref().map(|c| &c.check);
    // A service can ignore the number in a question and answer with another clip. The item that Studio reads must repeat the number,
    // unless the address itself names the clip. An answer about another clip teaches nothing: no number, no state and no bill.
    let place = p.calls.as_ref().zip(about).and_then(|(c, (task, job, what))| match what {
        What::Find => c.find.as_ref().map(|f| (around(&f.task_id), job)),
        What::Check | What::Again if !c.check.path.contains("{task_id}") => Some((around(&c.check.state), task)),
        _ => None,
    });
    let mut nothing = false;
    if let Some((item, number)) = place {
        match json.pointer(item).filter(|v| !v.is_null()) {
            Some(v) if !holds(v, number) => {
                json = Value::Null;
                problem = odd(format!("{} answered about another clip.", p.name));
            }
            // Only an empty list says that there is no such clip.
            None => nothing = json.pointer(around(item)).and_then(Value::as_array).is_some_and(Vec::is_empty),
            _ => {}
        }
    }
    let word = check.and_then(|k| json.pointer(&k.state)).filter(|v| v.is_string() || v.is_number()).map(plain);
    let phase = check.zip(word.as_ref()).and_then(|(k, w)| k.states.get(w).copied());
    let what = about.map(|a| a.2);
    let ended = matches!(what, Some(What::Check | What::Again)) && matches!(phase, Some(Phase::Failed | Phase::Cancelled));
    let nothing = problem.is_none() && (ended || what == Some(What::Find) && nothing);
    Answer { status, json, problem, retry, says: word.is_some(), phase, nothing }
}

/// The items at a location that match `where`.
fn items<'a>(json: &'a Value, pointer: &str, only: &Map<String, Value>) -> Vec<&'a Value> {
    let all: Vec<&Value> = match json.pointer(pointer) {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(Value::Null) | None => vec![],
        Some(one) => vec![one],
    };
    all.into_iter().filter(|v| only.iter().all(|(k, want)| v.get(k) == Some(want))).collect()
}

fn result_url(json: &Value, found: &Found) -> Option<String> {
    items(json, &found.at, &found.only).into_iter().find_map(|v| v.pointer(&found.url)?.as_str().map(str::to_owned))
}

/// Letters, digits and these signs only, and not too long.
fn short(text: &str, most: usize, signs: &[u8]) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || signs.contains(&b))
}

/// A task number goes into an address and a file, so only one of a strict shape is used.
fn task_id(v: Option<&Value>, known: &Known) -> Option<String> {
    let id = v.filter(|v| v.is_string() || v.is_u64()).map(plain)?;
    (short(&id, 128, b"._:-") && id.bytes().any(|b| b.is_ascii_alphanumeric()) && !known.has(&id)).then_some(id)
}

#[derive(PartialEq)]
pub enum Woke {
    Time,
    Poked,
    Stop,
}

enum Got {
    File(PathBuf),
    /// The link leads to a host that neither the plugin names nor the person allowed. It is not opened.
    Held(String),
    /// The link is not HTTPS at a public address, or it holds a key. It is not opened, and nobody can allow it.
    Refused(String),
    /// The link no longer works. A new check gives a new one.
    Expired,
    Again(String),
    Bad(String),
    Stop,
}

/// The day on which a job counts: when its request left, or else when it was approved. It never moves.
pub(crate) fn money_day(rec: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    rec["day"].as_str().or_else(|| rec["job"]["started"].as_str()).and_then(parse_time)
}

impl Core {
    // -------------------------------------------------------------- Records

    pub(crate) fn job_dir(&self, id: &str) -> PathBuf {
        self.settings.data_dir.join("jobs").join(id)
    }

    /// Save a record. When another program holds the file, it goes beside it under another name first, and is then written
    /// over the held file if that is possible. The one with the higher `rev` is read at the next start, so a higher bill is
    /// not lost with the file that could not be replaced. `late` keeps the ones whose old file is still there.
    pub(crate) fn write_job(&self, rec: &Value) -> Result<()> {
        let id = rec["job"]["id"].as_str().unwrap_or("");
        let file = |end: &str| self.settings.data_dir.join("jobs").join(format!("{id}{end}.json"));
        let (main, beside) = (file(""), file(".later"));
        let text = serde_json::to_string_pretty(rec).unwrap_or_default();
        // Once it had to go beside, the first file is tried only once, so that nothing waits for it each time.
        let waiting = beside.exists();
        if write_within(&main, text.as_bytes(), if waiting { 0 } else { 20 }).is_err() {
            self.late.lock().unwrap().insert(id.to_owned());
            write_within(&beside, text.as_bytes(), 20)?;
            let over = || {
                let mut f = std::fs::OpenOptions::new().write(true).truncate(true).open(&main)?;
                std::io::Write::write_all(&mut f, text.as_bytes())?;
                f.sync_all()
            };
            if over().is_err() {
                return Ok(());
            }
        }
        self.late.lock().unwrap().remove(id);
        if beside.exists() {
            let _ = std::fs::remove_file(&beside);
        }
        Ok(())
    }

    /// Every record on disk, each once, as it was last saved, and the ones of an older Studio that must be written again.
    pub(crate) fn read_jobs(dir: &Path) -> Result<(std::collections::BTreeMap<String, Value>, Vec<String>)> {
        let disk = |e: std::io::Error| problem("disk", format!("Studio could not open its model folder: {e}"));
        let mut all = std::collections::BTreeMap::<String, Value>::new();
        let (mut damaged, mut old) = (Vec::new(), Vec::new());
        let files = std::fs::read_dir(dir).map_err(disk)?.collect::<std::io::Result<Vec<_>>>().map_err(disk)?;
        for path in files.iter().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json") && !p.is_dir()) {
            let text = read_patient(&path).map_err(|e| problem("disk", format!("Studio could not read one of its records of a clip, so it does not know what was spent. Another program may be using the file. Close it, then start Studio again. ({})", e.kind())))?;
            let Ok(mut rec) = serde_json::from_slice::<Value>(&text) else {
                damaged.push(path);
                continue;
            };
            let before = rec.clone();
            money::adopt(&mut rec);
            let Some(id) = rec["job"]["id"].as_str().map(str::to_owned) else {
                return Err(problem("disk", "Studio could not read one of its records of a clip, so it does not know what was spent."));
            };
            if rec != before {
                old.push(id.clone());
            }
            if all.get(&id).is_none_or(|old| rec["rev"].as_u64() > old["rev"].as_u64()) {
                all.insert(id, rec);
            }
        }
        // A damaged record may hold money that was spent, so it stops here and is not skipped. Only a first file with a
        // whole one beside it will do: it is written over in place after the other was saved, so the other is the newest.
        let whole = |p: &PathBuf| read_json(&p.with_extension("later.json")).is_ok_and(|r| r["job"]["id"].is_string());
        match damaged.iter().find(|p| p.to_string_lossy().ends_with(".later.json") || !whole(p)) {
            Some(p) => Err(problem("disk", format!("Studio's file {} is damaged, so it does not know what was spent.", p.file_name().unwrap_or_default().to_string_lossy()))),
            None => Ok((all, old)),
        }
    }

    /// Jobs whose newest record is still in a file beside the first one, from before this start.
    pub(crate) fn beside(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".later.json").map(str::to_owned)).collect()
    }

    /// Save again what could not be saved. True when nothing is left.
    pub(crate) fn save_late(&self) -> bool {
        let mut ids: std::collections::HashSet<String> = self.lock().unsaved.keys().cloned().collect();
        ids.extend(self.late.lock().unwrap().iter().cloned());
        ids.iter().for_each(|id| drop(self.alter(id, true, false, |_| {})));
        self.lock().unsaved.is_empty()
    }

    pub(crate) fn new_job(&self, plan: &Plan, h: &Held, order: u64) -> Value {
        let (p, r) = (&plan.loaded.plugin, &h.request);
        let (amount, currency) = plan.cost.clone().unwrap_or((Money(0), "USD".into()));
        let (people, subjects) = r.shows();
        let mut rec = json!({
            "job": {
                "id": h.client_id, "story": r.story, "story_folder": h.story_folder, "shot": r.shot, "extends": r.extends, "connection": p.id, "service": p.name, "model": plan.model().id, "mode": plan.mode().id,
                "state": "queued", "words": "Waiting to be sent", "progress": null, "started": stamp(self.now()), "task_id": null, "sends": 0, "can_cancel": true, "stand_in": p.stand_in,
                "file": null, "version": null, "cost": {"currency": currency, "estimate": amount.to_string(), "charged": null, "entered": null, "unread": null}, "unsaved": false, "error": null,
                "host": null, "searches": [], "looking": false, "new_key": false
            },
            "rev": 0, "order": order, "name": p.name, "local": !p.online(), "finds": p.finds(), "ready": false, "answered": null, "print": null, "asking": false, "lost": false, "expected": null, "key_gen": null, "day": null, "cancel": false, "still": r.makes == crate::plugin::Makes::Picture,
            "made": plan.made, "inputs": r.inputs, "people": people, "subjects": subjects, "request": r
        });
        money::show(&mut rec);
        rec
    }

    pub(crate) fn record(&self, id: &str) -> Option<Value> {
        self.lock().jobs.get(id).cloned()
    }

    /// Change a job on disk, in memory and for listeners. A finished job changes only when `reopen` is set.
    /// Returns false when the change was not made.
    pub(crate) fn change(&self, id: &str, reopen: bool, f: impl FnOnce(&mut Value)) -> bool {
        self.alter(id, reopen, false, f).unwrap_or(false)
    }

    /// The last step before a request leaves. The price, the limits and the open bills of this moment decide, in the same
    /// lock as the save that counts it. When it cannot be written down, it does not happen, and nothing may be sent.
    pub(crate) fn sending(&self, id: &str, words: impl Into<String>, plan: Option<&Plan>) -> Result<bool> {
        let words = words.into();
        let mut st = self.lock();
        let (mut day, mut gen, mut expected) = (self.now(), Value::Null, None);
        if let Some(plan) = plan {
            let p = &plan.loaded.plugin;
            // As long as Studio itself would wait for a clip there.
            expected = p.calls.as_ref().map(|c| stamp(self.now() + chrono::TimeDelta::minutes(c.check.give_up_minutes as i64)));
            let own = st.installed.get(&p.id).map_or(Value::Null, |r| r["prices"].clone());
            if plan.cost_now(&own, &money::past(st.jobs.values(), &p.id), self.now()) != plan.cost {
                return Err(problem("changed", "The price of this shot changed after you approved it. Look at the price again."));
            }
            if let Some((amount, currency)) = &plan.cost {
                self.room(&st, &(p.id.clone(), *amount, currency.clone()), &[], Some(id))?;
            }
            gen = st.installed.get(&p.id).map_or(Value::Null, |r| r["key_gen"].clone());
            // A clock that was set back does not put this clip on a day that is already past.
            day = st.jobs.values().filter_map(money_day).fold(day, |a, b| a.max(b));
        }
        let saved = self.alter_in(&mut st, id, false, true, |r| {
            put(r, "sending", &words);
            r["asking"] = json!(plan.is_some());
            r["job"]["sends"] = json!(1);
            r["day"] = json!(stamp(day));
            r["key_gen"] = gen;
            r["expected"] = json!(expected);
        });
        if plan.is_some() && saved.as_ref().is_ok_and(|s| *s) {
            *st.open.entry(id.to_owned()).or_default() += 1;
        }
        saved.map_err(|_| problem("disk", "Studio could not save this request, so it did not send it. Nothing was charged. Make some room on your disk, then try again."))
    }

    fn alter(&self, id: &str, reopen: bool, must_save: bool, f: impl FnOnce(&mut Value)) -> Result<bool> {
        self.alter_in(&mut self.lock(), id, reopen, must_save, f)
    }

    pub(crate) fn alter_in(&self, st: &mut State, id: &str, reopen: bool, must_save: bool, f: impl FnOnce(&mut Value)) -> Result<bool> {
        let Some(old) = st.jobs.get(id).filter(|r| reopen || !over(r)) else { return Ok(false) };
        let mut rec = old.clone();
        f(&mut rec);
        money::show(&mut rec);
        if rec == *old && !must_save && !st.unsaved.contains_key(id) && !self.late.lock().unwrap().contains(id) {
            return Ok(true);
        }
        let money = |r: &Value| (r["job"]["cost"].clone(), over(r));
        // What the person can do now is a change of state too. The page draws its buttons only for that.
        let moved = ["state", "words", "error", "offers", "unchecked", "searches", "looking", "host", "wait", "new_key"].iter().any(|k| rec["job"][k] != old["job"][k]);
        let money = money(&rec) != money(old);
        let told = rec["job"] == old["job"];
        rec["rev"] = json!(old["rev"].as_u64().unwrap_or(0) + 1);
        rec["job"]["unsaved"] = json!(false);
        // A full disk must not stop a clip that is already paid for. The state in memory continues, the person is told,
        // and it is saved again at the next change, while waiting, and when Studio closes. Until then the disk says
        // "sending", which is never read as "nothing was sent".
        let saved = self.write_job(&rec);
        if must_save {
            saved?;
            st.unsaved.remove(id);
        } else if saved.is_err() {
            rec["job"]["unsaved"] = json!(true);
            let noted = money::asking(old) || money::lost(old);
            st.unsaved.entry(id.to_owned()).or_insert(noted);
        } else {
            st.unsaved.remove(id);
        }
        if !told || rec["job"]["unsaved"] != st.jobs[id]["job"]["unsaved"] {
            self.emit(json!({"event": "job", "change": if moved { "state" } else { "progress" }, "job": rec["job"]}));
        }
        if money {
            self.emit(json!({"event": "limits"}));
        }
        st.jobs.insert(id.to_owned(), rec);
        Ok(true)
    }

    pub(crate) fn set(&self, id: &str, name: &str, words: impl Into<String>) -> bool {
        let words = words.into();
        self.change(id, false, |r| put(r, name, &words))
    }

    /// End a job, because the service said so or because nothing was sent. What it counts from now on is decided in money.rs.
    pub(crate) fn end(&self, id: &str, name: &str, words: &str, error: Option<Value>) -> bool {
        self.change(id, false, |r| finish_as(r, name, words, error))
    }

    /// `t` is what the service said, if it said something. Its words are told once to who listens now, and are not saved.
    pub(crate) fn fail(&self, id: &str, code: &str, message: &str, t: Option<&Trouble>) {
        let words = if ["host", "bad_file"].contains(&code) { "Not downloaded" } else { "Not made" };
        self.end(id, "failed", words, Some(json!({"code": code, "message": message, "service_code": t.and_then(|t| t.code.as_ref())})));
        self.tell(id, t);
    }

    /// Studio cannot tell how this stands. The person can look again, or say what it cost.
    fn unsure(&self, id: &str, code: &str, message: &str, t: Option<&Trouble>) {
        self.end(id, "unknown", "Needs a look", Some(json!({"code": code, "message": message, "service_code": t.and_then(|t| t.code.as_ref())})));
        self.tell(id, t);
    }

    /// Studio needs the plugin or its key before it can ask about this clip again. `go_on` continues when it is there.
    fn blocked(&self, id: &str, why: &str) {
        let Some(rec) = self.record(id) else { return };
        let (name, goal) = (name(&rec), if rec["job"]["task_id"].is_null() { "look for this clip" } else { "get this clip" });
        let what = match why {
            "plugin" => format!("Add {name} again in Models"),
            "key" => format!("Add your {name} key in Models"),
            "key_refused" => format!("{name} did not accept your key. Add it again in Models"),
            // Nothing that the person could add changes this.
            _ => {
                self.change(id, false, unblock);
                return;
            }
        };
        self.unsure(id, why, &format!("{what}, so that Studio can {goal}."), None);
    }

    pub(crate) fn tell(&self, id: &str, t: Option<&Trouble>) {
        if let Some(words) = t.and_then(|t| t.words.as_ref()) {
            self.emit(json!({"event": "said", "job": id, "text": words}));
        }
    }

    /// Wait without holding anything. A person's click, a saved key or closing Studio ends it early.
    pub(crate) fn wait(&self, id: &str, seconds: f64) -> Woke {
        self.save_late();
        let end = Instant::now() + Duration::from_secs_f64(seconds * self.scale);
        let mut st = self.lock();
        loop {
            if st.stop {
                return Woke::Stop;
            }
            if st.poked.remove(id) {
                return Woke::Poked;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Woke::Time;
            }
            st = self.wake.wait_timeout(st, left).unwrap().0;
        }
    }

    pub(crate) fn stopping(&self) -> bool {
        self.lock().stop
    }

    /// Give the job a thread, or wake the one it has.
    pub(crate) fn spawn(self: &Arc<Self>, id: &str, plan: Option<Plan>) {
        let mut st = self.lock();
        if st.stop {
            return;
        }
        if !st.busy.insert(id.to_owned()) {
            st.poked.insert(id.to_owned());
            self.wake.notify_all();
            return;
        }
        drop(st);
        let (core, id) = (self.clone(), id.to_owned());
        let run = move || {
            let mut plan = plan;
            loop {
                core.run(&id, plan.take());
                let mut st = core.lock();
                // Someone asked again while this was ending.
                if st.stop || !st.poked.remove(&id) {
                    st.busy.remove(&id);
                    if st.local.as_ref() == Some(&id) {
                        st.local = None;
                    }
                    core.wake.notify_all();
                    return;
                }
            }
        };
        let mut threads = self.threads.lock().unwrap();
        threads.retain(|t| !t.is_finished());
        threads.push(std::thread::spawn(run));
    }

    fn run(&self, id: &str, plan: Option<Plan>) {
        let Some(rec) = self.record(id) else { return };
        if rec["local"] == true {
            if !over(&rec) {
                self.run_local(id, plan);
            }
            return;
        }
        let there = match plan {
            Some(_) if over(&rec) => return,
            Some(plan) => self.submit(id, plan),
            None => self.look(id),
        };
        if there {
            self.follow(id);
        }
    }

    /// Settle what was in progress when Studio stopped. Returns the jobs that continue.
    pub(crate) fn after_restart(&self) -> Vec<String> {
        let ids: Vec<String> = self.lock().jobs.keys().cloned().collect();
        for id in &ids {
            self.change(id, true, |r| {
                let local = r["local"] == true;
                if money::asking(r) && !local {
                    r["lost"] = json!(true);
                }
                r["asking"] = json!(false);
                match state(r) {
                    "queued" if !money::left(r) => finish_as(r, "failed", "Not made", Some(json!({"code": "closed", "message": "Studio closed before this was sent. Nothing was charged.", "service_code": null}))),
                    "queued" | "sending" => {
                        let maybe = maybe(name(r));
                        finish_as(r, "unknown", "Needs a look", Some(maybe));
                        r["lost"] = json!(!local);
                    }
                    _ => {}
                }
            });
        }
        // A clip that the service did not have when it had to be ready is not looked for at every start.
        let time = |v: &Value| v.as_str().and_then(parse_time);
        let gone = |r: &Value| r["job"]["searches"].as_array().and_then(|s| s.last()).is_some_and(|s| s["said"] == "not_there" && time(&s["at"]) > time(&r["expected"]));
        ids.into_iter().filter(|id| self.record(id).is_some_and(|r| !over(&r) && !gone(&r))).collect()
    }

    /// A plugin or its key came, went or changed, or the person allowed a host. Every clip of it that has not ended is looked at
    /// again, whatever its state is and whatever the person entered.
    pub(crate) fn go_on(self: &Arc<Self>, plugin: &str) {
        let ids: Vec<String> = self.lock().jobs.iter().filter(|(_, r)| r["job"]["connection"] == plugin && money::left(r) && !over(r)).map(|x| x.0.clone()).collect();
        ids.iter().for_each(|id| self.spawn(id, None));
    }

    /// How Studio can ask about a clip: by the number of the service, or else by its own. `Err` says what is missing. A service
    /// without a search comes first, because no key changes that. A key that was refused is tried all the same.
    fn way(&self, id: &str, rec: &Value) -> std::result::Result<(Call, What), &'static str> {
        let lost = rec["job"]["task_id"].is_null();
        let there = self.installed(rec["job"]["connection"].as_str().unwrap_or("")).ok();
        let Some((l, calls)) = there.as_ref().and_then(|(l, _)| Some((l, l.plugin.calls.as_ref()?))) else {
            return Err(if lost && rec["finds"] == false { "no_search" } else { "plugin" });
        };
        self.change(id, true, |r| r["finds"] = json!(calls.find.is_some()));
        let way = if lost { (calls.find.as_ref().ok_or("no_search")?.call(), What::Find) } else { (calls.check.call(), What::Again) };
        if self.keys.none(l) { Err("key") } else { Ok(way) }
    }

    /// Ask about a clip in the way that `way` found.
    fn ask(&self, rec: &Value, call: &Call, what: What) -> Result<std::result::Result<Answer, Fail>> {
        let j = &rec["job"];
        let text = |k: &str| j[k].as_str().unwrap_or("");
        self.ask_service(text("connection"), None, call, None, Some((text("task_id"), text("id"), what)))
    }

    // -------------------------------------------------------------- Sending

    /// Returns true when there is a task to follow.
    fn submit(&self, id: &str, plan: Plan) -> bool {
        let p = &plan.loaded.plugin;
        let name = p.name.clone();
        let Some(s) = &plan.mode().submit else { return false };
        let (body, named) = match plan.body(Show::Real).and_then(|b| Ok((b.to_string().into_bytes(), plan.body(Show::Named)?))) {
            Ok(b) => b,
            Err(e) => return self.not_sent(id, e.code, &e.message),
        };
        let call = Call { method: s.method, host: s.host.clone(), path: s.path.clone(), query: Map::new() };
        // A permission can be withdrawn at any time, so it is asked for again right before sending.
        let rec = self.record(id).unwrap_or_default();
        let sound = plan.values.get("sound").is_some_and(|s| *s == true);
        match crate::request::Request::read(&rec["request"]).and_then(|r| self.people(&r, sound)) {
            Ok(v) if v == plan.permissions => {}
            Ok(_) => return self.not_sent(id, "person", "A permission changed after you approved this. Look at the shot again."),
            Err(e) => return self.not_sent(id, e.code, &e.message),
        }
        if state(&rec) != "queued" || self.stopping() {
            return false;
        }
        match self.sending(id, format!("Sending to {name}"), Some(&plan)) {
            Ok(true) => {}
            Ok(false) => return false,
            Err(e) if e.code == "disk" => return self.not_sent(id, e.code, &e.message),
            // Another bill came in, or the person changed a limit, after this was approved.
            Err(e) => return self.not_sent(id, e.code, &format!("{} It was not sent.", e.message)),
        }
        // It leaves here, once. Whatever comes back, Studio does not send it again and does not give the estimate back.
        let answer = match self.ask_service(&p.id, Some(&plan.loaded.digest), &call, Some(Body { bytes: &body, named: &named }), Some(("", id, What::Submit))) {
            Err(e) => return self.never_left(id, &plan.loaded, e.code, &e.message),
            Ok(Err(Fail::NotSent(why))) => return self.never_left(id, &plan.loaded, "offline", &format!("{}. It was not sent, and nothing was charged.", why.trim_end_matches('.'))),
            Ok(Err(Fail::Unclear(_))) => {
                self.end(id, "unknown", "Needs a look", Some(maybe(&name)));
                self.learn(id, &plan.loaded, What::Submit, None);
                return self.look(id);
            }
            Ok(Ok(a)) => a,
        };
        if self.known_there(id) {
            return true;
        }
        match &answer.problem {
            // A code that the plugin lists as busy says so with any status.
            Some(t) if (400..500).contains(&answer.status) || t.kind == ErrorKind::Busy => {
                let again = if t.kind == ErrorKind::Busy { " Studio does not send it again by itself. To try again, approve it again." } else { "" };
                self.fail(id, t.kind.code(), &format!("{}{again}", t.message), Some(t));
            }
            t => {
                let mut error = maybe(&name);
                error["service_code"] = json!(t.as_ref().and_then(|t| t.code.as_ref()));
                self.end(id, "unknown", "Needs a look", Some(error));
                self.tell(id, t.as_ref());
            }
        }
        self.look(id)
    }

    /// The service gave a number for this job, so there is a task to follow.
    fn known_there(&self, id: &str) -> bool {
        self.record(id).is_some_and(|r| !over(&r) && !r["job"]["task_id"].is_null())
    }

    /// The connection was never made, so nothing can have left. This is the only way that an estimate stops counting by itself.
    /// It is one save, so that a crash leaves either all of it or none.
    fn never_left(&self, id: &str, l: &Loaded, code: &str, message: &str) -> bool {
        self.change(id, false, |r| {
            r["job"]["sends"] = json!(0);
            r["asking"] = json!(false);
            finish_as(r, "failed", "Not made", Some(json!({"code": code, "message": message, "service_code": null})));
        });
        self.learn(id, l, What::Submit, None);
        false
    }

    fn not_sent(&self, id: &str, code: &str, message: &str) -> bool {
        self.fail(id, code, message, None);
        false
    }

    /// Look for a clip whose answer was lost. Nothing is sent again, and an amount that the person entered does not end this. A
    /// click, a saved key or a plugin that came back begins the looks anew. True when there is a clip to follow.
    fn look(&self, id: &str) -> bool {
        let (mut began, mut done) = (Instant::now(), 0);
        let there = loop {
            let Some(rec) = self.record(id).filter(|r| !over(r)) else { break false };
            if !rec["job"]["task_id"].is_null() {
                break true;
            }
            if state(&rec) != "unknown" || done >= LOOKS.len() {
                break false;
            }
            let call = match self.way(id, &rec) {
                Ok(way) => way.0,
                Err(why) => {
                    self.blocked(id, why);
                    break false;
                }
            };
            self.change(id, false, |r| {
                unblock(r);
                r["job"]["looking"] = json!(true);
            });
            let left = LOOKS[done] - began.elapsed().as_secs_f64() / self.scale;
            if left > 0. {
                match self.wait(id, left) {
                    Woke::Stop => return false,
                    Woke::Poked => (began, done) = (Instant::now(), 0),
                    Woke::Time => {}
                }
                continue;
            }
            match self.ask(&rec, &call, What::Find) {
                // It could not be written down, so nothing was asked. That was no search.
                Err(e) if e.code == "disk" => {
                    if self.wait(id, 5.) == Woke::Stop {
                        return false;
                    }
                }
                Ok(Ok(a)) if a.key_refused() => {
                    self.blocked(id, "key_refused");
                    break false;
                }
                _ => done += 1,
            }
        };
        self.change(id, true, |r| r["job"]["looking"] = json!(false));
        there
    }

    /// Follow a clip that the service made and Studio does not have. On disk first: from here on it counts as one that is being made.
    fn fetch(&self, id: &str) -> Result<bool> {
        self.alter(id, true, true, |r| if over(r) { put(r, "running", "Checking again") })
    }

    // -------------------------------------------------------------- Following

    fn follow(&self, id: &str) {
        let mut began = Instant::now();
        let (mut odd, mut refused, mut quiet, mut broken) = (0, 0, 0u32, 0);
        let mut wait = 0f64;
        loop {
            if wait > 0. && self.wait(id, wait) == Woke::Stop {
                return;
            }
            // Cancel was pressed before there was a task to stop. The mark is on disk, so this also works after a restart.
            // It stays until the service was really asked, so a check that fails first is tried again.
            if self.record(id).is_some_and(|r| r["cancel"] == true && !over(&r)) && self.cancel_there(id).is_ok_and(|x| x.2) {
                self.change(id, false, |r| r["cancel"] = json!(false));
            }
            let Some(rec) = self.record(id).filter(|r| !over(r)) else { return };
            let job = &rec["job"];
            let (plugin, task) = (job["connection"].as_str().unwrap_or(""), job["task_id"].as_str().unwrap_or(""));
            let name = name(&rec).to_owned();
            let Ok((l, own)) = self.installed(plugin) else { return self.blocked(id, "plugin") };
            // It waits for the person, who allows its host or not. Until then nothing is asked.
            let held = state(&rec) == "needs_host";
            if held && !named(&l.plugin, &own["hosts"], job["host"].as_str().unwrap_or("")) {
                return;
            }
            if self.keys.none(&l) {
                return self.blocked(id, "key");
            }
            self.change(id, false, unblock);
            if held {
                // Allowed. A link can have expired, so the service is asked for the clip again first.
                self.set(id, "running", "Checking again");
            }
            let Some(calls) = &l.plugin.calls else { return };
            let k = &calls.check;
            if began.elapsed().as_secs_f64() > k.give_up_minutes as f64 * 60. * self.scale {
                return self.unsure(id, "slow", &format!("{name} is taking longer than usual. The clip may still be on its way. Check again later."), None);
            }
            wait = k.every_seconds as f64;
            let answer = match self.ask_service(plugin, None, &k.call(), None, Some((task, id, What::Check))) {
                Err(e) if e.code == "disk" => {
                    self.change(id, false, |r| r["job"]["words"] = json!("Waiting until Studio can save its records"));
                    // Nothing was asked, so this is not the service being slow.
                    began = Instant::now();
                    continue;
                }
                Err(e) => return self.unsure(id, e.code, &e.message, None),
                Ok(Err(_)) => {
                    quiet += 1;
                    wait = (wait * f64::from(1 << quiet.min(4))).min(120.);
                    continue;
                }
                Ok(Ok(a)) => a,
            };
            if let Some(t) = &answer.problem {
                match t.kind {
                    ErrorKind::KeyRefused => return self.blocked(id, "key_refused"),
                    ErrorKind::NoAccess => return self.unsure(id, t.kind.code(), &format!("{} Look in your {name} account.", t.message), Some(t)),
                    ErrorKind::Busy | ErrorKind::ServiceDown => {
                        quiet += 1;
                        wait = answer.retry.map_or((wait * f64::from(1 << quiet.min(4))).min(120.), |s| s.clamp(1, 600) as f64);
                    }
                    _ => {
                        refused += 1;
                        if refused >= 5 {
                            return self.unsure(id, t.kind.code(), &format!("{name} no longer answers about this clip. Look in your {name} account."), Some(t));
                        }
                    }
                }
                continue;
            }
            quiet = 0;
            let j = &answer.json;
            if !answer.says {
                odd += 1;
                if odd >= 5 {
                    return self.unsure(id, "changed_answer", &format!("{name} changed how it answers, so Studio cannot follow this clip. Look in your {name} account, and update the plugin."), None);
                }
                continue;
            }
            let progress = k.progress.as_ref().and_then(|p| j.pointer(p)?.as_f64()).filter(|p| (0. ..=1.).contains(p)).map(|p| (p * 1000.).round() / 1000.);
            match answer.phase.unwrap_or(Phase::Running) {
                Phase::Waiting => {}
                Phase::Running => {
                    self.change(id, false, |r| r["job"]["progress"] = json!(progress));
                }
                Phase::Cancelled => {
                    self.end(id, "cancelled", &format!("Cancelled at {name}"), None);
                    return;
                }
                Phase::Failed => {
                    let t = trouble(&l.plugin, 0, at(j, &k.failure.code), at(j, &k.failure.message), &self.keys.known);
                    let say = if t.kind == ErrorKind::Failed && at(j, &k.failure.code).is_none() { format!("{name} could not make this clip.") } else { t.message.clone() };
                    return self.fail(id, t.kind.code(), &say, Some(&t));
                }
                Phase::Finished => {
                    let Some(url) = result_url(j, &k.result) else {
                        odd += 1;
                        if odd >= 5 {
                            if let (Some(gone), Some(Value::Null)) = (&k.result.gone, j.pointer(&k.result.at)) {
                                self.end(id, "failed", "No longer available", Some(json!({"code": "expired", "message": gone, "service_code": null})));
                                return;
                            }
                            return self.unsure(id, "changed_answer", &format!("{name} says this clip is finished, but Studio cannot find it in the answer. Look in your {name} account, and update the plugin."), None);
                        }
                        continue;
                    };
                    self.set(id, "downloading", "Downloading the clip");
                    match self.download(id, &l, &rec, &url) {
                        Got::File(file) => return self.finish(id, &file),
                        Got::Stop => return,
                        Got::Held(host) => {
                            let mut st = self.lock();
                            // The person can have allowed it for another clip in this moment.
                            if !st.installed.get(plugin).is_some_and(|own| named(&l.plugin, &own["hosts"], &host)) {
                                let _ = self.alter_in(&mut st, id, false, false, |r| {
                                    finish_as(r, "needs_host", "Allow its address", None);
                                    r["job"]["host"] = json!(host);
                                });
                                return;
                            }
                        }
                        Got::Refused(why) => return self.fail(id, "host", &why, None),
                        Got::Bad(why) => return self.fail(id, "bad_file", &why, None),
                        Got::Expired if broken < 5 => {
                            broken += 1;
                            wait = 2.;
                        }
                        Got::Again(_) if broken < 5 => {
                            broken += 1;
                            wait = f64::from(2 << broken);
                        }
                        Got::Expired => return self.unsure(id, "expired", &format!("The link to this clip has expired. Look in your {name} account."), None),
                        Got::Again(why) => return self.unsure(id, "offline", &format!("The clip is ready, but Studio could not download it: {why}. Check again when you are online."), None),
                    }
                }
            }
        }
    }

    // -------------------------------------------------------------- Asking

    /// Write down that a question about a job leaves, before it does. When that cannot be saved, nothing is asked, unless what
    /// is on disk already says that an answer may be missing.
    pub(crate) fn open(&self, id: &str) -> Result<()> {
        let mut st = self.lock();
        if !st.open.contains_key(id) {
            if let Err(e) = self.alter_in(&mut st, id, true, true, |r| r["asking"] = json!(true)) {
                let Some(r) = st.unsaved.get(id).is_some_and(|noted| *noted).then(|| st.jobs.get_mut(id)).flatten() else { return Err(e) };
                r["asking"] = json!(true);
                money::show(r);
            }
        }
        *st.open.entry(id.to_owned()).or_default() += 1;
        Ok(())
    }

    /// Keep what an answer says, in the one save that also ends the question. A bill counts in any answer, and each search for a
    /// lost clip is written down as it was answered.
    pub(crate) fn learn(&self, id: &str, l: &Loaded, what: What, a: Option<&Answer>) {
        let known = &self.keys.known;
        let calls = l.plugin.calls.as_ref();
        let own = self.record(id).and_then(|r| r["job"]["cost"]["currency"].as_str().map(str::to_owned)).unwrap_or_default();
        let place = calls.and_then(|c| c.check.charged.as_ref());
        let (mut bill, texts) = a.zip(place).map(|(a, place)| bills::read(&a.json, place, &own, matches!(a.phase, Some(Phase::Finished | Phase::Failed | Phase::Cancelled)))).unwrap_or_default();
        for row in &mut bill.unread {
            for part in ["amount", "unit"] {
                if row[part].as_str().is_some_and(|t| known.has(t)) {
                    row[part] = Value::Null;
                }
            }
        }
        let number = calls.zip(a).and_then(|(c, a)| match what {
            What::Submit => task_id(a.json.pointer(&c.submitted.task_id), known),
            What::Find if a.problem.is_none() => task_id(a.json.pointer(&c.find.as_ref()?.task_id), known),
            _ => None,
        });
        let odd = bill.unread.iter().any(|r| r["amount"].is_null());
        let mut new = false;
        let mut st = self.lock();
        let left = st.open.remove(id).map_or(0, |n| n - 1);
        if left > 0 {
            st.open.insert(id.to_owned(), left);
        }
        let _ = self.alter_in(&mut st, id, true, false, |r| {
            r["asking"] = json!(left > 0);
            if bill != bills::Bill::default() {
                new = !texts.is_empty() && money::new_text(r, sha(json!(texts).to_string().as_bytes()));
                money::report(r, bill);
                keep_receipt(r);
            }
            let making = |r: &mut Value, state: &str, words: String| {
                put(r, state, &words);
                r["job"]["can_cancel"] = json!(calls.is_some_and(|c| c.cancel.is_some()));
            };
            let name = &l.plugin.name;
            if what == What::Find {
                let nothing = a.is_some_and(|a| a.nothing);
                searched(r, if number.is_some() { "found" } else if nothing { "not_there" } else { "no_answer" }, stamp(self.now()));
            }
            // The clip can end, as by a cancel, while an older question is still open. That answer is no news.
            let ended = matches!(state(r), "finished" | "downloading" | "needs_host") || what == What::Check && over(r);
            if let Some(task) = number.filter(|_| !ended) {
                making(r, "waiting", format!("Waiting in line at {name}"));
                r["job"]["task_id"] = json!(task);
                r["made"]["task_id"] = json!(task);
            }
            let Some(a) = a else { return };
            let asked = matches!(what, What::Check | What::Again);
            match a.phase {
                Some(Phase::Finished) if asked && a.problem.is_none() => r["ready"] = json!(true),
                Some(Phase::Waiting) if asked && a.being_made() && !ended => making(r, "waiting", format!("Waiting in line at {name}")),
                _ if asked && a.being_made() && !ended => making(r, "running", format!("{name} is making the clip")),
                _ => {}
            }
        });
        drop(st);
        // An amount that has not the shape of a number is not saved, but the person can see it once.
        if new && odd {
            self.tell(id, Some(&Trouble::said(known.words(&texts.join(", ")))));
        }
    }

    fn download(&self, id: &str, l: &Loaded, rec: &Value, first: &str) -> Got {
        let p = &l.plugin;
        let (mut to, mut from): (String, Option<Url>) = (first.to_owned(), None);
        for _ in 0..=5 {
            // As the service wrote it, before anything is cut off or changed, and before a name is looked up.
            let key = || Got::Refused(if self.keys.known.unsure() {
                format!("Studio's list of replaced keys is damaged, so it cannot tell whether the address of this clip holds one, and did not open it. Save your {0} key again in Models, then check this clip again. The clip is still at {0}.", p.name)
            } else {
                format!("{0} put a key in the address of this clip, or text that was once saved as one, so Studio did not open it. The clip is still at {0}.", p.name)
            });
            if self.keys.known.holds(&to) {
                return key();
            }
            let odd = || Got::Refused(format!("{0} gave an address that Studio does not open: it is not a normal HTTPS address on the internet. The clip is still at {0}.", p.name));
            let Some(url) = from.map_or_else(|| Url::parse(&to), |f| f.join(&to)) else { return odd() };
            if self.keys.known.holds(&format!("{}{}", url.name(), url.path)) {
                return key();
            }
            if !safe(p, &url) {
                return odd();
            }
            // What the plugin names and what the person allows at this moment, for a redirect too.
            if !self.lock().installed.get(&p.id).is_some_and(|own| named(p, &own["hosts"], &url.name())) {
                return Got::Held(url.name());
            }
            // Never with the key, wherever the file is.
            let reply = match self.net.send(Ask { method: "GET", url: &url, headers: vec![], key: None, body: &[] }, p.stand_in) {
                Ok(r) => r,
                Err(_) if self.stopping() => return Got::Stop,
                Err(Fail::NotSent(_)) => return Got::Again("its server could not be reached".into()),
                Err(Fail::Unclear(_)) => return Got::Again("the connection to its server broke".into()),
            };
            match reply.status {
                200 => return self.keep(id, reply, rec["still"] == true, &p.name),
                301 | 302 | 303 | 307 | 308 => {
                    to = reply.header("location").unwrap_or("").to_owned();
                    from = Some(url);
                }
                400..=499 => return Got::Expired,
                s => return Got::Again(format!("its server answered with error {s}")),
            }
        }
        Got::Bad(format!("{} sent Studio from address to address without giving the clip.", p.name))
    }

    /// Save a reply as a new file and make sure that it is what was asked for.
    pub(crate) fn keep_reply(&self, id: &str, reply: crate::net::Reply, still: bool, name: &str) -> std::result::Result<PathBuf, (bool, String)> {
        let dir = self.job_dir(id);
        let part = dir.join("part");
        let _ = std::fs::remove_file(&part);
        let mut last = Instant::now();
        let saved = std::fs::create_dir_all(&dir).and_then(|_| std::fs::OpenOptions::new().write(true).create_new(true).open(&part)).and_then(|mut f| {
            reply.save(&mut f, MOST, |done, whole| {
                if last.elapsed() >= Duration::from_millis(250) {
                    last = Instant::now();
                    if let Some(w) = whole.filter(|w| *w > 0) {
                        self.change(id, false, |r| r["job"]["progress"] = json!((done as f64 / w as f64 * 1000.).round() / 1000.));
                    }
                }
                !self.stopping()
            })
        });
        let drop_part = || drop(std::fs::remove_file(&part));
        if let Err(e) = saved {
            drop_part();
            let large = e.kind() == std::io::ErrorKind::InvalidData;
            return Err((!large, if large { format!("The file from {name} is damaged or larger than 4 GB, so it was deleted.") } else { format!("the download broke off ({})", e.kind()) }));
        }
        let Some(ext) = media_type(&part, still) else {
            drop_part();
            return Err((false, format!("{name} sent a file that is not a {} Studio can open, so it was deleted.", if still { "picture" } else { "video" })));
        };
        let file = dir.join(format!("clip.{ext}"));
        let _ = std::fs::remove_file(&file);
        std::fs::rename(&part, &file).map_err(|e| (true, format!("the file could not be saved ({})", e.kind())))?;
        Ok(file)
    }

    fn keep(&self, id: &str, reply: crate::net::Reply, still: bool, name: &str) -> Got {
        match self.keep_reply(id, reply, still, name) {
            Ok(file) => Got::File(file),
            Err(_) if self.stopping() => Got::Stop,
            Err((true, why)) => Got::Again(why),
            Err((false, why)) => Got::Bad(why),
        }
    }

    pub(crate) fn finish(&self, id: &str, file: &Path) {
        let now = self.now();
        self.change(id, false, |r| {
            let took = r["job"]["started"].as_str().and_then(parse_time).map(|t| (now - t).num_milliseconds().max(0) as f64 / 1000.);
            r["made"]["job"] = json!(id);
            r["made"]["seconds_taken"] = json!(took);
            r["made"]["cost"] = receipt(r);
            for k in ["made", "inputs", "people", "subjects"] {
                r["job"][k] = r[k].clone();
            }
            let j = &mut r["job"];
            j["state"] = json!("finished");
            j["words"] = json!("Finished");
            j["progress"] = json!(1);
            j["file"] = json!(file.to_string_lossy().replace('\\', "/"));
            j["can_cancel"] = json!(false);
            j["error"] = Value::Null;
        });
    }

    // -------------------------------------------------------------- Actions

    pub(crate) fn jobs(&self, story: Option<&str>) -> Value {
        let st = self.lock();
        let mut all: Vec<&Value> = st.jobs.values().filter(|r| story.is_none_or(|s| r["job"]["story"] == s)).collect();
        all.sort_by_key(|r| r["order"].as_u64());
        json!({"jobs": all.iter().map(|r| &r["job"]).collect::<Vec<_>>()})
    }

    fn job(&self, id: &str) -> Result<Value> {
        self.record(id).ok_or_else(|| problem("not_found", "There is no such job."))
    }

    fn shown_job(&self, id: &str) -> Result<Value> {
        Ok(json!({"job": self.job(id)?["job"]}))
    }

    /// Ask the service to stop. It is checked first, because at some services this same call deletes a finished clip.
    /// Returns whether it stopped, what to say, and whether there is nothing left to ask.
    fn cancel_there(&self, id: &str) -> Result<(bool, String, bool)> {
        let rec = self.job(id)?;
        let (plugin, task) = (rec["job"]["connection"].as_str().unwrap_or(""), rec["job"]["task_id"].as_str().unwrap_or(""));
        let (l, _) = self.installed(plugin)?;
        let name = &l.plugin.name;
        let Some(calls) = &l.plugin.calls else { return Ok((false, String::new(), true)) };
        let Some(cancel) = &calls.cancel else { return Ok((false, format!("{name} cannot stop a clip that has started, and may still charge for it."), true)) };
        let unsure = |asked| Ok((false, format!("{name} did not confirm that it stopped, and may still charge for this clip. Studio keeps checking."), asked));
        match self.ask_service(plugin, None, &calls.check.call(), None, Some((task, id, What::Check)))? {
            Ok(a) if a.problem.is_none() => {
                if matches!(a.phase, Some(Phase::Finished | Phase::Failed | Phase::Cancelled)) {
                    return Ok((false, "It had already ended.".into(), true));
                }
            }
            _ => return unsure(false),
        }
        match self.ask_service(plugin, None, cancel, None, Some((task, id, What::Cancel)))? {
            Ok(a) if a.problem.is_none() => {
                self.end(id, "cancelled", &format!("Cancelled at {name}"), None);
                Ok((true, format!("Cancelled. {name} may still charge for what it had already made."), true))
            }
            _ => unsure(true),
        }
    }

    pub(crate) fn job_cancel(self: &Arc<Self>, id: &str) -> Result<Value> {
        let rec = self.job(id)?;
        let name = name(&rec).to_owned();
        let mut stopped = false;
        // Decided under one lock, so a job is never both sent and reported as "nothing was sent".
        self.change(id, false, |r| match state(r) {
            "queued" => {
                stopped = true;
                stop_unsent(r);
            }
            "sending" => r["cancel"] = json!(true),
            _ => {}
        });
        let message = if stopped {
            "Cancelled. Nothing was sent.".to_owned()
        } else if rec["local"] == true && !over(&rec) {
            stopped = self.cancel_local(id);
            if stopped { "Cancelled.".into() } else { "ComfyUI did not stop it. Studio keeps checking.".to_owned() }
        } else {
            match state(&self.job(id)?) {
                "sending" => format!("This is already on its way to {name}. Studio will ask it to stop if it can, and it may still charge for it."),
                "waiting" | "running" => {
                    let said;
                    (stopped, said, _) = self.cancel_there(id)?;
                    said
                }
                "unknown" => format!("Studio does not know whether {name} received this. Look in your {name} account."),
                "downloading" => "The clip is already made.".into(),
                _ => "This has already ended.".into(),
            }
        };
        self.spawn(id, None);
        let mut out = self.shown_job(id)?;
        out["stopped"] = json!(stopped);
        out["message"] = json!(message);
        Ok(out)
    }

    /// Look at a clip again that Studio does not follow. One that was made and that Studio does not have is fetched, without paying again.
    pub(crate) fn job_check(self: &Arc<Self>, id: &str) -> Result<Value> {
        let rec = self.job(id)?;
        let ask = rec["local"] != true && !to_fetch(&rec) && !money::moving(&rec) && state(&rec) != "needs_host";
        let mut message = ask.then(|| self.ask_again(id, &rec));
        if to_fetch(&self.job(id)?) && self.fetch(id).is_err() {
            message = Some("Studio could not save its record of this clip, so it did not fetch it. Make some room on your disk, then try again.".into());
        }
        if !over(&self.job(id)?) {
            self.spawn(id, None);
        }
        let mut out = self.shown_job(id)?;
        out["message"] = json!(message);
        Ok(out)
    }

    /// Ask the service now, because a bill or a clip can come late. Returns what to tell the person.
    fn ask_again(&self, id: &str, rec: &Value) -> String {
        let name = name(rec);
        if self.lock().open.contains_key(id) {
            return format!("Studio is already asking {name} about this clip.");
        }
        let page = format!("look at the usage page of your {name} account.");
        let unclear = format!("{name} gave no clear answer about this clip. Try again later, or {page}");
        let found = rec["job"]["task_id"].is_null();
        let mut now = rec.clone();
        // A search only finds the number of the service. The next question uses it.
        let answer = loop {
            let (call, what) = match self.way(id, &now) {
                Ok(way) => way,
                Err("no_search") => return format!("{name} gave no number for this clip, so Studio cannot ask about it. To know what it cost, {page}"),
                Err(_) => return format!("Studio could not ask {name}. Look at this connection in Models."),
            };
            let answer = match self.ask(&now, &call, what) {
                Err(e) if e.code == "disk" => return format!("Studio could not save its record of this clip, so it did not ask {name}. Make some room on your disk, then try again."),
                Err(_) => return format!("Studio could not ask {name}. Look at this connection in Models."),
                Ok(a) => a.ok(),
            };
            if answer.as_ref().is_some_and(Answer::key_refused) {
                return format!("{name} did not accept your key, so Studio could not ask about this clip. Add the key again in Models.");
            }
            if what == What::Again {
                break answer.filter(|a| a.problem.is_none());
            }
            now = self.record(id).unwrap_or_default();
            if now["job"]["task_id"].is_null() {
                return match answer {
                    Some(a) if a.nothing => format!("{name} does not have this clip now. To know what it cost, {page}"),
                    _ => unclear,
                };
            }
        };
        // What an answer can change about the money.
        let facts = |r: &Value| [&r["job"]["cost"]["charged"], &r["job"]["cost"]["unread"], &r["ready"]].map(Value::clone);
        match &answer {
            Some(a) if a.being_made() && state(rec) != "finished" => format!("{name} is still making this clip. Studio follows it again."),
            _ if found || answer.is_some() && self.record(id).is_some_and(|r| to_fetch(&r)) => format!("{name} has this clip. Studio follows it again."),
            None => unclear,
            Some(_) if self.record(id).is_some_and(|r| facts(&r) != facts(rec)) => format!("{name} says something new about the cost of this clip."),
            Some(_) => format!("{name} says nothing new about the cost of this clip."),
        }
    }

    /// "What did it cost?" The person says it, and 0 is an answer too. It ends the stop and the carry-over onto later days, and
    /// nothing else: Studio goes on looking for the clip, and the answer to an open question still counts. For the first clip of
    /// a new key it is also the comparison that ends "one clip at a time".
    pub(crate) fn job_bill(&self, args: &Value) -> Result<Value> {
        let (id, amount) = (text(args, "job")?, text(args, "amount")?);
        let sum = Money::parse(amount).ok_or_else(|| problem("bad_request", "Enter an amount such as 1.20."))?;
        let mut st = self.lock();
        let rec = st.jobs.get(id).ok_or_else(|| problem("not_found", "There is no such job."))?;
        if !money::offers(rec).contains(&"cost") {
            return Err(problem("not_ended", "Enter the amount when this clip has ended."));
        }
        let figure = rec["job"]["cost"]["estimate"].as_str().and_then(Money::stored).unwrap_or_default();
        let (plugin, gen, made, name) = (rec["job"]["connection"].as_str().unwrap_or("").to_owned(), rec["key_gen"].clone(), money::made(rec), name(rec).to_owned());
        self.alter_in(&mut st, id, true, true, |r| {
            money::enter(r, sum);
            keep_receipt(r);
        })?;
        // The service's own bill counts here too, when it is higher than what was typed.
        let sum = st.jobs.get(id).map_or(sum, money::known);
        let mut message = None;
        let new = st.installed.get(&plugin).is_some_and(|r| r["key_checked"] != true && r["key_gen"] == gen);
        if new && made && sum > Money(0) && sum <= figure {
            self.agree(&mut st, |all| all.get_mut(&plugin).into_iter().for_each(|r| r["key_checked"] = json!(true)))?;
            message = Some(format!("The charge fits Studio's figure. {name} can now make more than one clip at a time."));
        } else if made && sum > figure {
            message = Some(format!("{name} charged more than Studio's figure, so Studio raises its figure for the next clips of this model by as much. You can correct the price in Models."));
        }
        drop(st);
        self.emit(json!({"event": "limits"}));
        let mut out = self.shown_job(id)?;
        out["message"] = json!(message);
        Ok(out)
    }

    pub(crate) fn job_filed(&self, args: &Value) -> Result<Value> {
        let (id, version) = (text(args, "job")?, text(args, "version")?);
        // One lock from reading to writing, so that a bill or an amount that comes now is not written over.
        let mut st = self.lock();
        let mut rec = st.jobs.get(id).cloned().ok_or_else(|| problem("not_found", "There is no such job."))?;
        if state(&rec) != "finished" || !is_id(version) {
            return Err(problem("bad_request", "Only a finished clip can be filed as a version."));
        }
        rec["job"]["version"] = json!(version);
        rec["job"]["unsaved"] = json!(false);
        rec["rev"] = json!(rec["rev"].as_u64().unwrap_or(0) + 1);
        self.write_job(&rec)?;
        st.unsaved.remove(id);
        self.emit(json!({"event": "job", "change": "filed", "job": rec["job"]}));
        st.jobs.insert(id.to_owned(), rec);
        drop(st);
        self.shown_job(id)
    }
}

/// What a clip cost, for its receipt. It never says that nothing was charged: only what Studio found.
fn receipt(rec: &Value) -> Value {
    let cost = &rec["job"]["cost"];
    let note = if rec["local"] == true {
        "Made on this computer."
    } else if !cost["entered"].is_null() {
        "Entered by you from the usage page of the service."
    } else if !cost["unread"].is_null() {
        "Estimate. The service gave a cost that is not money in this currency."
    } else if cost["charged"].is_null() {
        "Estimate. The usage page of the service is the real bill."
    } else {
        "Charge reported by the service."
    };
    json!({"currency": cost["currency"], "estimate": cost["estimate"], "charged": cost["charged"], "entered": cost["entered"], "unread": cost["unread"], "counted": money::counted(rec).to_string(), "note": note})
}

/// A cost that is learned after the clip was made goes into its receipt too.
fn keep_receipt(rec: &mut Value) {
    if !rec["made"]["cost"].is_null() {
        rec["made"]["cost"] = receipt(rec);
        if rec["job"]["made"].is_object() {
            rec["job"]["made"]["cost"] = rec["made"]["cost"].clone();
        }
    }
}

/// A clip is opened only over HTTPS at a public address. A stand-in for tests is on this computer.
fn safe(p: &Plugin, url: &Url) -> bool {
    if p.stand_in { url.loopback() } else { url.https && url.port == 443 && crate::plugin::host_ok(&url.host) }
}

/// Whether the plugin names this host, or the person allowed exactly this one for it.
fn named(p: &Plugin, allowed: &Value, host: &str) -> bool {
    p.file_hosts.iter().any(|h| crate::plugin::host_matches(h, host)) || p.api_hosts.iter().any(|h| h == host) || allowed.as_array().into_iter().flatten().any(|h| h == host)
}

/// Each search for a clip that was lost, as it was answered: found, not there, or no answer. The same answer in a row is one entry.
fn searched(rec: &mut Value, said: &str, at: String) {
    let mut all = rec["job"]["searches"].as_array().cloned().unwrap_or_default();
    let same = all.pop_if(|s| s["said"] == said).and_then(|s| s["times"].as_u64()).unwrap_or(0);
    all.push(json!({"said": said, "at": at, "times": same + 1}));
    rec["job"]["searches"] = json!(all[all.len().saturating_sub(20)..]);
}

/// Cancelled while nothing was at the service.
fn stop_unsent(rec: &mut Value) {
    put(rec, "cancelled", "Cancelled");
    rec["job"]["can_cancel"] = json!(false);
}

/// The plugin and its key are there, so the clip no longer asks for them.
fn unblock(rec: &mut Value) {
    if matches!(rec["job"]["error"]["code"].as_str(), Some("plugin" | "key" | "key_refused")) {
        let lost = rec["job"]["task_id"].is_null().then(|| maybe(name(rec)));
        finish_as(rec, "unknown", "Needs a look", lost);
    }
}

/// The service made this clip after all, and Studio does not have it.
fn to_fetch(rec: &Value) -> bool {
    over(rec) && rec["ready"] == true && state(rec) != "finished"
}

fn name(rec: &Value) -> &str {
    rec["name"].as_str().unwrap_or("The service")
}

/// No clear answer came to a request that may cost money.
fn maybe(name: &str) -> Value {
    json!({"code": "unknown", "message": format!("{name} may have received this, and may have charged for it. Check your {name} account before trying again."), "service_code": null})
}

/// Look at the first bytes, then let ffprobe open it. Playlists and other files that point elsewhere never pass.
fn media_type(file: &Path, still: bool) -> Option<&'static str> {
    use std::io::Read;
    if still {
        return crate::pictures::clean(&std::fs::read(file).ok()?).map(|p| p.kind);
    }
    let mut head = [0; 12];
    std::fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    let ext = if head[4..8] == *b"ftyp" { "mp4" } else if head[..4] == [0x1a, 0x45, 0xdf, 0xa3] { "webm" } else { return None };
    let p = media_core::ff::probe(file).ok()?;
    (p.video.is_some() && p.duration > 0.).then_some(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_is_opened_only_over_https_on_a_named_or_allowed_host() {
        let all = crate::plugin::included();
        let p = &all.iter().find(|l| !l.plugin.file_hosts.is_empty()).unwrap().plugin;
        let theirs = p.file_hosts[0].replace("*.", "a.");
        let allowed = json!(["cdn.example.com"]);
        let may = |url: &str| Url::parse(url).is_some_and(|u| safe(p, &u) && named(p, &allowed, &u.name()));
        for host in [theirs.as_str(), "cdn.example.com", "CDN.Example.com"] {
            assert!(may(&format!("https://{host}/clip.mp4")));
            for no in [format!("http://{host}/clip.mp4"), format!("http://{host}:443/clip.mp4"), format!("https://{host}:8443/clip.mp4"), format!("https://x.{host}.example.org/clip.mp4")] {
                assert!(!may(&no), "{no}");
            }
        }
        for no in ["https://elsewhere.example.com/clip.mp4", "https://a.cdn.example.com/clip.mp4", "https://example.com/clip.mp4", "http://127.0.0.1:80/clip.mp4"] {
            assert!(!may(no), "{no}");
        }
    }
}
