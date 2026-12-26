//! The one money rule, in random orders: from before it leaves, a paid request counts the highest of its price, its bills and what
//! the person entered, for the day and the month in which it was sent, for good. Studio is stopped, blocked and answered here, keys
//! and plugins go and come back, and the person types whatever they like. The only excuse is a request that never left. The service
//! is a stand-in on 127.0.0.1, the keys are made up, and all clips are STAND-IN fixtures.
#![cfg(windows)]
#[allow(dead_code)]
#[path = "all/rig.rs"]
mod rig;
use rig::*;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// What Studio's price table says for one clip, in thousandths.
const PRICE: i64 = 250;
const TWO: [&str; 2] = ["one", "two"];

fn cents(v: &Value) -> i64 {
    let Some(text) = v.as_str() else { return 0 };
    let (a, b) = text.split_once('.').unwrap_or((text, ""));
    a.parse::<i64>().unwrap() * 1000 + format!("{b:0<3}")[..3].parse::<i64>().unwrap()
}

fn text(n: i64) -> String {
    format!("{}.{:03}", n / 1000, n % 1000)
}

/// One clip at the service, and what Studio was told about its cost.
#[derive(Clone, Debug)]
struct Clip {
    own: String,
    /// The price that the person approved.
    price: i64,
    posts: usize,
    /// How the paid request is answered: a number, nothing, or an error.
    reply: &'static str,
    /// What the service will really charge, and how much of it is on the bill so far. None is no bill.
    charge: i64,
    bill: Option<i64>,
    units: bool,
    status: &'static str,
    found: bool,
    slow: bool,
    /// The day on which the request came in, the highest bill that Studio was told, and the highest amount that the person entered.
    sent: i64,
    told: i64,
    typed: Option<i64>,
    /// Studio was killed before it had saved what it was told.
    lost: bool,
}

impl Clip {
    /// The least that Studio has to count for it, on its own day. Nothing lowers it.
    fn need(&self) -> i64 {
        if self.posts == 0 { 0 } else { self.price.max(self.told).max(self.typed.unwrap_or(0)) }
    }

    /// Nobody said what it cost, so it counts on every later day too.
    fn carries(&self) -> bool {
        self.told == 0 && self.typed.is_none()
    }
}

/// While this lives, the record of one job cannot be saved, as on a full disk.
struct Block {
    _main: File,
    beside: PathBuf,
}

impl Block {
    fn new(jobs: &Path, id: &str) -> Option<Block> {
        use std::os::windows::fs::OpenOptionsExt;
        let main = std::fs::OpenOptions::new().read(true).share_mode(1).open(jobs.join(format!("{id}.json"))).ok()?;
        let beside = jobs.join(format!("{id}.later.json"));
        std::fs::create_dir(&beside).ok()?;
        Some(Block { _main: main, beside })
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.beside);
    }
}

#[derive(Default)]
struct Shop {
    clips: BTreeMap<String, Clip>,
    /// Counts the kills. A request from before one gets no answer.
    life: usize,
    day: i64,
    dead: bool,
    /// From the next question about this clip on, its record cannot be saved.
    trap: Option<(PathBuf, String)>,
    block: Option<Block>,
}

struct World {
    rig: Rig,
    shop: Arc<Mutex<Shop>>,
    stand: Stand,
    ids: BTreeMap<String, String>,
    plugins: Vec<Value>,
}

impl World {
    fn new(scale: f64) -> World {
        fixtures();
        let shop: Arc<Mutex<Shop>> = Arc::default();
        let at = shop.clone();
        let stand = Stand::new(move |r| serve(&at, r));
        let mut rig = Rig::new();
        rig.scale = scale;
        rig.reopen();
        // The tenth of a month at noon.
        let tenth = chrono::NaiveDate::from_ymd_opt(2027, 1, 10).unwrap().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap();
        rig.clock.store((tenth - chrono::Local::now()).num_seconds(), std::sync::atomic::Ordering::SeqCst);
        let plugins = TWO.map(|id| {
            let mut p: Value = serde_json::from_slice(&std::fs::read(crate_dir().join("examples/lumen/plugin.json")).unwrap()).unwrap();
            (p["id"], p["name"], p["stand_in"]) = (json!(id), json!(format!("Lumen {id}")), json!(true));
            (p["api_hosts"], p["file_hosts"]) = (json!([stand.host]), json!([stand.host]));
            p["models"][0]["modes"][0]["submit"]["body"]["own"] = json!({"$": "client_id"});
            p["calls"]["check"]["charged"] = json!({"at": "/bill", "amount": "/amount", "currency": "/currency"});
            p["calls"]["cancel"] = json!({"method": "DELETE", "path": "/v1/videos/{task_id}"});
            if id == "one" {
                p["calls"]["find"] = json!({"method": "GET", "path": "/v1/find", "query": {"own": {"$": "client_id"}}, "task_id": "/found/0/id"});
            }
            rig.ready(&p);
            p
        });
        World { rig, shop, stand, ids: BTreeMap::new(), plugins: plugins.into() }
    }

    fn clip(&self, name: &str, f: impl FnOnce(&mut Clip)) {
        f(self.shop.lock().unwrap().clips.get_mut(name).unwrap());
    }

    /// Every clip is one of the same shot.
    fn quote(&self, connection: &str, name: &str) -> Value {
        let mut r = request(connection, "lumen-1");
        r["target"]["size"] = json!("720p");
        r["parts"] = json!([part("action", name)]);
        self.rig.quote(&r)
    }

    fn refused(&self) -> [Value; 2] {
        TWO.map(|c| self.quote(c, "next")["refused"]["code"].clone())
    }

    /// The least that the next clip has to cost: the price table, or the highest charge that Studio knows there. All clips are the same.
    fn figure(&self, connection: &str) -> i64 {
        let all = self.rig.yes("jobs", json!({}));
        let real = all["jobs"].as_array().unwrap().iter().filter(|j| j["connection"] == connection).map(|j| cents(&j["cost"]["charged"]).max(cents(&j["cost"]["entered"])));
        real.max().unwrap_or(0).max(PRICE)
    }

    /// Start a clip. Returns its job, or nothing when Studio refuses.
    fn start(&mut self, connection: &str, name: &str, clip: Clip) -> Option<String> {
        let (least, before) = (self.figure(connection), self.shop.lock().unwrap().clips.clone());
        let q = self.quote(connection, name);
        if !q["refused"].is_null() {
            return None;
        }
        // The sheet names every clip of this shot that was paid for before, with its time and at least what it counts.
        for (other, c) in before.iter().filter(|(_, c)| c.posts > 0) {
            let row = q["earlier"].as_array().unwrap().iter().find(|e| e["job"] == self.ids[other].as_str());
            assert!(row.is_some_and(|e| e["sent"].is_string() && e["service"].is_string() && cents(&e["amount"]) >= c.need()), "the sheet does not name {other}: {c:?} {:#}", q["earlier"]);
        }
        // A bill can come between two looks.
        let price = cents(&q["cost"]["amount"]);
        assert!((least..=self.figure(connection)).contains(&price), "the price is {price}, and an earlier clip cost {least}");
        self.shop.lock().unwrap().clips.insert(name.into(), Clip { price, ..clip });
        let id = self.rig.start(&q).ok()?["jobs"][0]["id"].as_str().unwrap().to_owned();
        self.ids.insert(name.into(), id.clone());
        Some(id)
    }

    /// The person says what a clip cost.
    fn enter(&self, name: &str, sum: i64) -> Result<(), String> {
        let v = self.rig.call("job-bill", json!({"job": self.ids[name], "amount": text(sum)})).map_err(|e| {
            assert!(["disk", "not_ended"].contains(&e.code), "{} {}", e.code, e.message);
            e.code.to_owned()
        })?;
        self.clip(name, |c| {
            c.typed = c.typed.max(Some(sum));
            // What was lost with the kill is not known to anyone here.
            if std::mem::take(&mut c.lost) {
                c.told = cents(&v["job"]["cost"]["charged"]);
            }
        });
        Ok(())
    }

    fn block(&self, name: &str, now: bool) {
        let (file, mut shop) = (self.rig.data().join("jobs").join(&self.ids[name]), self.shop.lock().unwrap());
        if shop.block.is_none() && now {
            shop.block = Block::new(file.parent().unwrap(), &self.ids[name]);
        } else if shop.block.is_none() {
            shop.trap = Some((file, name.into()));
        }
    }

    fn unblock(&self) {
        let mut shop = self.shop.lock().unwrap();
        (shop.trap, shop.block) = (None, None);
    }

    fn next_day(&self) {
        self.shop.lock().unwrap().day += 1;
        self.rig.clock.fetch_add(86_400, std::sync::atomic::Ordering::SeqCst);
    }

    /// Studio is killed: the disk stays as it is, and no answer comes any more. Or it is closed, which cannot save either while
    /// saving is blocked. Then it is started again.
    fn stop(&mut self, kill: bool) {
        if !kill {
            self.rig.close();
        }
        {
            let mut shop = self.shop.lock().unwrap();
            shop.dead = true;
            shop.life += 1;
        }
        let jobs = self.rig.data().join("jobs");
        let files = || std::fs::read_dir(&jobs).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json")).collect::<Vec<_>>();
        let kept: Vec<_> = files().into_iter().filter_map(|p| (0..50).find_map(|_| std::fs::read(&p).ok().or_else(|| { nap(2); None })).map(|b| (p, b))).collect();
        self.rig.close();
        let blocked = self.shop.lock().unwrap().block.as_ref().map(|b| b.beside.to_string_lossy().into_owned()).unwrap_or_default();
        self.unblock();
        files().iter().for_each(|p| std::fs::remove_file(p).unwrap());
        kept.iter().for_each(|(p, b)| std::fs::write(p, b).unwrap());
        let mut newest: BTreeMap<String, Value> = BTreeMap::new();
        for v in kept.iter().map(|(_, b)| serde_json::from_slice::<Value>(b).unwrap()) {
            let id = v["job"]["id"].as_str().unwrap().to_owned();
            if newest.get(&id).is_none_or(|o| o["rev"].as_u64() < v["rev"].as_u64()) {
                newest.insert(id, v);
            }
        }
        let mut shop = self.shop.lock().unwrap();
        for (name, c) in &mut shop.clips {
            let Some(v) = self.ids.get(name).and_then(|id| newest.get(id)) else { continue };
            if c.need() <= cents(&v["job"]["cost"]["counted"]) {
                continue;
            }
            if !kill && !blocked.contains(&self.ids[name]) && v["asking"] == false && v["lost"] == false {
                // The close cut this answer off, so Studio never read it. It is told again at the next question.
                let known = cents(&v["job"]["cost"]["charged"]);
                let read = self.rig.events.lock().unwrap().iter().filter(|e| e["event"] == "job" && e["job"]["id"] == self.ids[name].as_str()).map(|e| cents(&e["job"]["cost"]["charged"])).max();
                assert!(read.unwrap_or(0) <= known, "a bill that Studio had read is gone after a normal close: {v}");
                c.told = known;
                continue;
            }
            c.lost = true;
            assert!(v["asking"] == true || v["lost"] == true, "the stop was not on disk before the request left: {c:?} {v}");
        }
        shop.dead = false;
        let lost = shop.clips.values().any(|c| c.lost);
        drop(shop);
        if kill || lost {
            self.rig.events.lock().unwrap().push(json!({"event": "killed"}));
        }
        // As if the person had compared a charge of each key, so that more than one clip is made at a time.
        let file = self.rig.data().join("installed.json");
        let mut all: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        all.as_object_mut().unwrap().values_mut().for_each(|p| p["key_checked"] = json!(true));
        std::fs::write(&file, all.to_string()).unwrap();
        self.rig.open();
    }

    /// Nothing that the service told Studio or that the person entered is missing, or no paid clip starts anywhere.
    fn look(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(300);
        loop {
            let clips = self.shop.lock().unwrap().clips.clone();
            let all = self.rig.yes("jobs", json!({}));
            let job = |name: &str| self.ids.get(name).and_then(|id| all["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id.as_str()));
            // Without a bill and without the person it is held, whatever the service says.
            let open = |j: &Value| j["cost"]["held"] == true || !matches!(j["state"].as_str(), Some("finished" | "failed" | "cancelled" | "unknown"));
            let short: Vec<_> = clips.iter().filter(|(n, c)| c.need() > 0 && !job(n).is_some_and(|j| cents(&j["cost"]["counted"]) >= c.need() && (!c.carries() || open(j)))).collect();
            let stopped = !self.refused().contains(&Value::Null);
            assert!(clips.values().all(|c| c.posts <= 1), "{what}: sent twice");
            // Only the person ends this, and they do nothing at this moment.
            assert!(stopped || !all["jobs"].as_array().unwrap().iter().any(|j| j["unchecked"] == true), "{what}: a clip is unchecked, and another can start");
            if short.iter().all(|(_, c)| c.lost) && (short.is_empty() || stopped) {
                let (count, day) = (self.rig.yes("limits", json!({})), self.shop.lock().unwrap().day);
                // These lives are shorter than what is left of the month.
                for (k, own) in [("day", day), ("month", -1)] {
                    let sum = cents(&count["spent"]["USD"][k]) + cents(&count["reserved"]["USD"]) + cents(&count["unsettled"]["USD"][k]);
                    let need: i64 = clips.values().filter(|c| !c.lost && (own < 0 || c.sent == own || c.carries())).map(Clip::need).sum();
                    assert!(sum >= need, "{what}: {sum} is counted for this {k}, and it must be {need}: {clips:#?}\n{all:#}");
                }
                break;
            }
            // An answer can still be on its way to the record.
            assert!(Instant::now() < end, "{what}: too little is counted, stopped {stopped}: {short:#?}\n{all:#}");
            nap(5);
        }
        self.no_fall(what);
    }

    /// No job ever counted less than before, whoever did what. A kill can take what was not saved.
    fn no_fall(&self, what: &str) {
        let mut was: BTreeMap<String, i64> = BTreeMap::new();
        for e in self.rig.events.lock().unwrap().iter() {
            if e["event"] == "killed" {
                was.clear();
            }
            if e["event"] == "job" {
                let (j, new) = (&e["job"], cents(&e["job"]["cost"]["counted"]));
                let old = was.insert(j["id"].as_str().unwrap().into(), new).unwrap_or(0);
                // A request that never left gives its estimate back.
                assert!(new >= old || j["sends"] == 0, "{what}: the count fell from {old} to {new}: {j}");
            }
        }
    }
}

fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn serve(at: &Mutex<Shop>, r: &Req) -> Resp {
    let host = r.header("host").unwrap().to_owned();
    if r.path.ends_with(".mp4") {
        return Resp::Raw(200, "Content-Type: video/mp4\r\n".into(), clip());
    }
    let mut shop = at.lock().unwrap();
    let (life, day) = (shop.life, shop.day);
    if shop.dead {
        return Resp::Hang;
    }
    let name = match (r.method.as_str(), r.path.as_str()) {
        ("POST", _) => r.json()["text"].as_str().unwrap().to_owned(),
        (_, "/v1/find") => shop.clips.iter().find(|c| r.query.contains(&format!("own={}", c.1.own)) && !c.1.own.is_empty()).map(|c| c.0.clone()).unwrap_or_default(),
        _ => r.path.rsplit('/').next().unwrap()[2..].to_owned(),
    };
    let Some(c) = shop.clips.get_mut(&name) else { return ok(json!({"found": []})) };
    if r.method == "POST" {
        c.posts += 1;
        (c.own, c.sent) = (r.json()["own"].as_str().unwrap().to_owned(), day);
    }
    if let Some((file, _)) = shop.trap.take_if(|t| t.1 == name) {
        shop.block = Block::new(file.parent().unwrap(), file.file_name().unwrap().to_str().unwrap());
    }
    while shop.clips[&name].slow {
        drop(shop);
        nap(3);
        shop = at.lock().unwrap();
        if shop.life != life {
            return Resp::Hang;
        }
    }
    let c = shop.clips.get_mut(&name).unwrap();
    let mut said = json!({"video": {"url": format!("http://{host}/clip.mp4")}});
    if let Some(n) = c.bill {
        said["bill"] = if c.units { json!([{"amount": "900", "currency": "unit"}]) } else { json!([{"amount": text(n), "currency": "USD"}]) };
    }
    let mut status = 200;
    match (r.method.as_str(), r.path.as_str()) {
        ("POST", _) => match c.reply {
            "nothing" => return Resp::Hang,
            "error" => status = 400,
            _ => said["id"] = json!(format!("t-{name}")),
        },
        ("DELETE", _) => {}
        _ if c.status == "broken" => return Resp::Json(503, json!({})),
        _ if c.status == "nothing" => return Resp::Hang,
        // A search is no bill, and Studio reads one there all the same.
        (_, "/v1/find") => said["found"] = if c.found { json!([{"id": format!("t-{name}"), "own": c.own}]) } else { json!([]) },
        _ => said["status"] = json!(c.status),
    }
    if !c.units {
        c.told = c.told.max(c.bill.unwrap_or(0));
    }
    Resp::Json(status, said)
}

/// A small generator, so that a seed gives the same orders again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.roll(of.len())]
    }
}

fn new_clip(d: &mut Dice) -> Clip {
    let charge = d.one(&[0, 100, 250, 400, 9500]);
    let (reply, bill) = (d.one(&["number", "number", "number", "nothing", "error"]), d.one(&[None, None, Some(0), Some(charge)]));
    Clip { reply, bill, units: d.roll(12) == 0, found: d.roll(2) == 0, ..plain(charge) }
}

fn random_life(seed: u64, steps: usize, tally: &mut BTreeMap<String, usize>) {
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    // All planned searches take 6 seconds, 1.2 or 0.4. At the last speed Studio also gives up on a clip that takes long.
    let mut w = World::new([0.01, 0.002, 0.0007][seed as usize % 3]);
    let mut done = Vec::new();
    for step in 0..steps {
        let some = (!w.ids.is_empty()).then(|| { let n = d.roll(w.ids.len()); w.ids.iter().nth(n).map(|(a, b)| (a.clone(), b.clone())).unwrap() });
        // What the person types can be what the usage page shows, or anything else.
        let enter = |w: &World, d: &mut Dice, name: &str| {
            let charge = w.shop.lock().unwrap().clips[name].charge;
            let sum = d.one(&[0, 0, charge, charge, charge / 2, 10]);
            format!("{sum} for {name}: {:?}", w.enter(name, sum))
        };
        let what = match (d.roll(24), some) {
            (0..=3, _) | (_, None) => {
                let (name, c) = (format!("c{step}"), new_clip(&mut d));
                if w.start(d.one(&TWO), &name, c).is_some() {
                    format!("start {name}")
                } else {
                    w.shop.lock().unwrap().clips.remove(&name);
                    // Only the person ends the stop after a kill. They look at the usage page now and then.
                    let all = w.rig.yes("jobs", json!({}));
                    let lost = w.ids.iter().find(|(_, id)| all["jobs"].as_array().unwrap().iter().any(|j| j["id"] == id.as_str() && j["unchecked"] == true)).map(|x| x.0.clone());
                    lost.filter(|_| d.roll(3) > 0).map_or("start refused".into(), |name| format!("start refused, entered {}", enter(&w, &mut d, &name)))
                }
            }
            (4..=8, Some((name, _))) => {
                let (status, more, unit) = (d.one(&["queued", "working", "working", "odd", "failed", "failed", "done", "broken", "nothing"]), d.roll(3), d.roll(3));
                w.clip(&name, |c| {
                    c.status = status;
                    c.found |= unit == 0;
                    if more > 0 { c.bill = c.bill.max(Some(if more == 1 { c.charge } else { c.charge / 2 })); }
                });
                format!("{name} says {status}")
            }
            (9..=10, Some((_, id))) => format!("check: {:?}", w.rig.call("job-check", json!({"job": id})).map(|_| ()).map_err(|e| e.code)),
            (11..=13, Some((name, _))) => format!("enter {}", enter(&w, &mut d, &name)),
            (14, Some((name, id))) => {
                // The person asks again, and types while the answer is on its way. Both count.
                w.clip(&name, |c| c.slow = true);
                let typed = std::thread::scope(|s| {
                    let ask = s.spawn(|| drop(w.rig.call("job-check", json!({"job": id}))));
                    nap(60);
                    let typed = enter(&w, &mut d, &name);
                    w.clip(&name, |c| c.slow = false);
                    ask.join().unwrap();
                    typed
                });
                format!("enter during a question {typed}")
            }
            (15, Some((name, _))) => { let now = d.roll(2) == 0; w.block(&name, now); format!("saving {name} fails, now {now}") }
            (16, _) => { w.unblock(); "saving works".into() }
            (17, Some((name, id))) => {
                // The bill is told once, cannot be saved, and Studio is killed. After that the service is silent about it.
                w.unblock();
                w.block(&name, false);
                w.clip(&name, |c| c.bill = Some(c.charge));
                drop(w.rig.call("job-check", json!({"job": id})));
                nap(60);
                w.stop(true);
                w.clip(&name, |c| c.bill = None);
                format!("bill of {name} and kill, lost {}", w.shop.lock().unwrap().clips[&name].lost)
            }
            (18, _) => { w.stop(true); "kill".into() }
            (19, Some((name, id))) if d.roll(2) == 0 => format!("cancel {name}: {}", w.rig.call("job-cancel", json!({"job": id})).map_or_else(|e| e.code.to_owned(), |_| "ok".into())),
            (20, _) => { w.next_day(); "next day".into() }
            (21..=23, _) => {
                // The key or the whole plugin goes, or comes back.
                let n = d.roll(2);
                let (id, there) = (json!({"plugin": TWO[n]}), w.rig.yes("connections", json!({}))["connections"].as_array().unwrap().iter().any(|c| c["id"] == TWO[n] && c["key"] != "none"));
                if there {
                    let action = d.one(&["key-remove", "plugin-remove"]);
                    w.rig.yes(action, id);
                    action.into()
                } else {
                    w.rig.install(&w.plugins[n]);
                    w.rig.yes("key-save", json!({"plugin": TWO[n], "key": KEY}));
                    w.stop(false);
                    "key is back".into()
                }
            }
            _ => { w.stop(false); "restart".into() }
        };
        *tally.entry(what.split_whitespace().filter(|t| !t.starts_with('c') || t.len() > 4).collect::<Vec<_>>().join(" ")).or_default() += 1;
        done.push(what);
        nap([0, 0, 15, 60][d.roll(4)]);
        w.look(&format!("seed {seed}, after {done:#?}"));
    }
    w.unblock();
    assert!(w.stand.count("POST", "/") <= w.ids.len(), "seed {seed}: more requests than clips that were approved");
}

/// Set ONE_RULE_SEEDS to `first..last` for other orders.
#[test]
fn the_count_is_never_below_what_studio_was_told() {
    let range = std::env::var("ONE_RULE_SEEDS").unwrap_or("1..13".into());
    let (a, b) = range.split_once("..").unwrap();
    let mut tally = BTreeMap::new();
    for seed in a.parse::<u64>().unwrap()..b.parse().unwrap() {
        random_life(seed, 40, &mut tally);
        println!("seed {seed} passed");
    }
    println!("{tally:#?}");
}

/// A clip that the service accepts and charges, and that is still being made.
fn plain(charge: i64) -> Clip {
    Clip { own: String::new(), price: PRICE, posts: 0, reply: "number", charge, bill: None, units: false, status: "working", found: false, slow: false, sent: 0, told: 0, typed: None, lost: false }
}

fn one_job(connection: &str, c: Clip) -> (World, String) {
    let mut w = World::new(0.01);
    let id = w.start(connection, "a", c).unwrap();
    (w, id)
}

/// A bill that was read but could not be saved is lost in a crash. Only the person ends the stop after that, on every connection:
/// Studio cannot know whether a later bill is the one that was lost.
#[test]
fn a_bill_that_was_lost_stops_every_connection() {
    for entered in [9500, 0] {
        let (mut w, id) = one_job("two", plain(9500));
        w.rig.state(&id, "running");
        w.block("a", false);
        w.clip("a", |c| c.bill = Some(9500));
        w.rig.until(&id, "the bill", |j| cents(&j["cost"]["charged"]) == 9500);
        assert_eq!(w.refused(), ["disk", "disk"].map(|c| json!(c)));
        w.clip("a", |c| c.bill = None);
        w.stop(true);
        let stop = |w: &World, when: &str| {
            let j = w.rig.job(&id);
            assert_eq!((w.refused(), &j["unchecked"], &j["cost"]["entered"]), (["unchecked", "unchecked"].map(|c| json!(c)), &json!(true), &Value::Null), "{when}");
            assert!(j["offers"].as_array().unwrap().contains(&json!("cost")), "{when}: {}", j["offers"]);
            assert!(w.quote("one", "next")["refused"]["message"].as_str().unwrap().contains("Lumen two"), "it names the service that has the clip");
        };
        stop(&w, "after the crash");
        // Not a bill: still being made, a zero, and an end without a cost.
        let asked = w.stand.count("GET", "/");
        while w.stand.count("GET", "/") < asked + 3 { nap(5); }
        stop(&w, "still being made");
        w.clip("a", |c| c.bill = Some(0));
        w.rig.until(&id, "a zero", |j| j["cost"]["charged"].is_string());
        stop(&w, "a zero");
        w.clip("a", |c| c.status = "failed");
        w.rig.state(&id, "failed");
        w.rig.reopen();
        stop(&w, "it failed, and a restart");
        for (n, units, counted) in [(400, false, 0.4), (400, true, 0.4), (9500, false, 9.5)] {
            w.clip("a", |c| (c.bill, c.units) = (Some(n), units));
            w.rig.yes("job-check", json!({"job": id}));
            assert_eq!(w.rig.counted(), counted);
            stop(&w, "another bill");
        }
        w.rig.enter(&json!(id), &text(entered));
        assert_eq!((w.rig.counted(), w.refused(), &w.rig.job(&id)["unchecked"]), (9.5, [Value::Null, Value::Null], &json!(false)));
    }
}

/// The person had entered 0 for a lost clip. A search finds it, that cannot be saved, and Studio is killed. The count is as before,
/// and nothing starts until the person looks again.
#[test]
fn a_found_clip_that_was_lost_still_counts() {
    let (mut w, id) = one_job("one", Clip { reply: "nothing", ..plain(9500) });
    w.rig.state(&id, "unknown");
    w.enter("a", 0).unwrap();
    assert_eq!((w.rig.counted(), w.refused()), (0.25, [Value::Null, Value::Null]));
    w.block("a", false);
    w.clip("a", |c| c.found = true);
    // Studio looks for it by itself too.
    let _ = w.rig.call("job-check", json!({"job": id}));
    w.rig.until(&id, "the clip", |j| !j["task_id"].is_null());
    assert_eq!((w.rig.counted(), w.refused()), (0.25, ["disk", "disk"].map(|c| json!(c))));
    w.clip("a", |c| c.found = false);
    w.stop(true);
    assert_eq!((w.rig.counted(), w.refused()), (0.25, ["unchecked", "unchecked"].map(|c| json!(c))));
}

/// As long as nobody knows what a clip cost, it counts on every day. That the clip was made ends that not. A bill or the person
/// does, and from then on it counts on the day on which it was sent, and in its month.
#[test]
fn a_finished_clip_without_a_bill_counts_on_every_day() {
    for person in [false, true] {
        let (mut w, id) = one_job("two", plain(400));
        w.rig.state(&id, "running");
        w.next_day();
        assert_eq!(w.rig.counted(), 0.25);
        w.clip("a", |c| c.status = "done");
        w.rig.state(&id, "finished");
        for when in ["finished", "a day later", "a restart, and another day"] {
            let j = w.rig.job(&id);
            assert_eq!((w.rig.counted(), &j["cost"]["held"], &j["offers"]), (0.25, &json!(true), &json!(["look", "cost"])), "{when}, without a bill");
            if when != "finished" { w.rig.reopen(); }
            w.next_day();
        }
        let sum = if person {
            w.enter("a", 100).unwrap();
            0.25
        } else {
            w.clip("a", |c| c.bill = Some(400));
            w.rig.yes("job-check", json!({"job": id}));
            0.4
        };
        assert_eq!((w.rig.counted(), &w.rig.job(&id)["cost"]["held"]), (0., &json!(false)), "today has room again, by the person {person}");
        assert_eq!(w.rig.yes("limits", json!({}))["spent"]["USD"]["month"].as_str().unwrap().parse(), Ok(sum), "and its month keeps it");
        // On the day on which it was sent nothing fell.
        w.rig.clock.fetch_sub(4 * 86_400, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(w.rig.counted(), sum, "the day on which it was sent, by the person {person}");
    }
}

/// A check that was asked before the cancel is answered after it. That is no news, so the clip stays cancelled, and counts.
#[test]
fn an_older_answer_does_not_undo_a_cancel() {
    let (w, id) = one_job("two", plain(400));
    w.rig.state(&id, "running");
    let asked = |method: &str| w.stand.count(method, "/v1/videos/t-a");
    w.clip("a", |c| c.slow = true);
    let before = asked("GET");
    while asked("GET") == before { nap(2); }
    std::thread::scope(|s| {
        // The cancel asks first whether the clip goes on. Both questions wait for the same answer.
        let stop = s.spawn(|| w.rig.yes("job-cancel", json!({"job": id})));
        nap(100);
        w.clip("a", |c| c.slow = false);
        stop.join().unwrap();
    });
    nap(500);
    let j = w.rig.job(&id);
    assert_eq!((&j["state"], w.rig.counted(), &j["cost"]["held"]), (&json!("cancelled"), 0.25, &json!(true)), "{j}");
}
