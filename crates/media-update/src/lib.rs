//! App updates. A signed list says what exists, a download is checked and staged beside the running
//! version, and the next start switches to it. The previous version stays until the new one has proved itself.
pub mod feed;
pub mod fetch;
pub mod start;
pub mod store;
pub mod tree;
pub mod win;

use feed::{accept, choose, failed_before, obstacle, Channel, Feed, Keys, Package, PLATFORM};
use fetch::{Got, Options, Web};
use media_core::{local_path, number, Job, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::{copy, Read, Seek, SeekFrom},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use store::{say, stage, version, Installed, Pending, Root, State, Work};
use tree::{Entry, Inventory, Limits, Work as Attempt, LIST, PART};

pub const JOBS: &[(&str, Job)] = &[
    ("update_setup", setup),
    ("update_status", status),
    ("update_check", check),
    ("update_download", download),
    ("update_cancel", cancel),
    ("update_back", back),
    ("update_restart", restart),
    ("update_start", start_app),
];
/// The launcher's name in the install folder, and what the app passes when it restarts itself.
pub const LAUNCHER: &str = if cfg!(windows) { "LogicCut Studio.exe" } else { "logiccut-studio-launcher" };
pub const AFTER_CLOSE: &str = "--start-after-close";

fn root(config: &Value) -> Result<Root> {
    let root = local_path(&config["root"]).map_err(|_| "Select the folder LogicCut Studio is in")?;
    if root.is_dir() { Ok(Root(root)) } else { Err("Select the folder LogicCut Studio is in".into()) }
}
fn text<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match &config[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(format!("{key} must be text")),
    }
}
fn flag(config: &Value, key: &str, default: bool) -> Result<bool> {
    match &config[key] {
        Value::Null => Ok(default),
        Value::Bool(b) => Ok(*b),
        _ => Err(format!("{key} must be true or false")),
    }
}

/// Adopt the copy that is already installed. Nothing is moved.
fn setup(_: &Path, config: &Value) -> Result<Value> {
    let root = root(config)?;
    let name = text(config, "version")?.ok_or("Enter the version that is installed")?;
    let (version, folder) = (version(name)?.to_string(), text(config, "folder")?.unwrap_or("."));
    let start = text(config, "start")?.unwrap_or(feed::PROGRAM);
    if tree::safe_name(start).is_err() || folder != "." && tree::safe_name(folder).is_err() {
        return Err("The program must be inside the LogicCut Studio folder".into());
    }
    let installed = Installed { folder: folder.into(), start: start.into(), archive: String::new(), ran: true };
    let path = root.folder(&installed);
    let mut program = fs::File::open(path.join(start)).map_err(|e| format!("Cannot open {start}: {e}"))?;
    let (sha256, bytes) = tree::hash(&mut program).map_err(say("Cannot read the program"))?;
    let state = State {
        schema: 1,
        current: version.clone(),
        health_seconds: number(config, "health_seconds", 60., 1., 600.)? as u64,
        versions: [(version.clone(), installed)].into(),
        ..Default::default()
    };
    let list = Inventory { version, start: start.into(), sequence: 0, archive: String::new(), adopted: true, folder: String::new(), files: vec![Entry { name: start.into(), bytes, sha256 }] };
    root.create(&state, || {
        let place = path.join(LIST);
        if place.exists() && Inventory::read(&path).is_err() {
            return Err(format!("There is already another file named {LIST} in the LogicCut Studio folder. Move it, then try again."));
        }
        let text = serde_json::to_vec(&list).map_err(|e| e.to_string())?;
        store::replace(&place, &text).map_err(say("The file list cannot be saved"))
    })?;
    Ok(describe(&root, &state, "update_setup"))
}

fn describe(root: &Root, s: &State, preset: &str) -> Value {
    let state = match (&s.trial, &s.pending) {
        (Some(_), _) => "trying",
        (_, Some(_)) => "ready",
        _ => "current",
    };
    json!({"preset": preset, "state": state, "current": s.current, "previous": s.previous,
        "ready": s.pending.as_ref().map(|p| &p.version), "failed": s.failed, "busy": root.busy(),
        "health_seconds": s.health_seconds, "list_number": s.feed.sequence})
}
fn status(_: &Path, config: &Value) -> Result<Value> {
    let root = root(config)?;
    Ok(describe(&root, &root.state()?, "update_status"))
}

fn channel(config: &Value) -> Result<Channel> {
    match text(config, "channel")? {
        None | Some("stable") => Ok(Channel::Stable),
        Some("preview") => Ok(Channel::Preview),
        _ => Err("Channel must be stable or preview".into()),
    }
}

/// Get the list, check its signature before reading it, and remember its number.
fn read_feed(root: &Root, config: &Value) -> Result<(Web, Feed, State)> {
    let keys = config["keys"].as_object().ok_or("No update key is set, so updates cannot be checked safely")?;
    let keys = Keys::new(keys.iter().map(|(id, key)| (id.as_str(), key.as_str().unwrap_or(""))))?;
    let address = text(config, "feed")?.ok_or("No update address is set")?;
    let stall = number(config, "stall_seconds", 30., 1., 300.)?;
    root.state()?;
    let (web, url) = Web::new(address, Duration::from_secs_f64(stall))?;
    let mut signature = url.clone();
    signature.set_path(&format!("{}.sig", url.path()));
    let mut tries = 0;
    let data = loop {
        let (data, signatures) = (web.small(url.clone(), 1 << 20)?, web.small(signature.clone(), 1 << 14)?);
        if keys.verify(&data, &signatures) {
            break data;
        }
        // The two files may have been replaced between the two requests, so look once more.
        tries += 1;
        if tries == 2 {
            return Err("The release list is not signed by LogicCut Studio, so it was refused".into());
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    stage("list-checked");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (feed, state) = root.change(|s| {
        let feed = accept(&data, s, now)?;
        // A staged release that has been withdrawn, or replaced under the same number, must not start.
        let listed = |v: &String| feed.releases.iter().any(|r| r.version == *v && r.platforms.get(PLATFORM).is_some_and(|p| p.sha256 == s.versions[v].archive));
        if s.pending.as_ref().is_some_and(|p| !p.back && !listed(&p.version)) {
            s.pending = None;
        }
        Ok((feed, s.clone()))
    })?;
    stage("list-remembered");
    Ok((web, feed, state))
}

fn check(_: &Path, config: &Value) -> Result<Value> {
    let (root, channel) = (root(config)?, channel(config)?);
    let (_, feed, state) = read_feed(&root, config)?;
    let update = choose(&feed, &state, channel, None)?.map(|r| &r.version);
    let mut order: Vec<_> = feed.releases.iter().collect();
    order.sort_by_key(|r| std::cmp::Reverse(version(&r.version).unwrap()));
    let releases: Vec<_> = order
        .iter()
        .map(|r| {
            let why = obstacle(r, &state);
            json!({"version": r.version, "channel": r.channel, "notes": r.notes, "published": r.published,
                "bytes": r.platforms.get(PLATFORM).map(|p| p.bytes), "can_install": why.is_none(), "reason": why,
                "failed_before": failed_before(r, &state)})
        })
        .collect();
    let mut result = describe(&root, &state, "update_check");
    result["update"] = json!(update);
    result["releases"] = json!(releases);
    Ok(result)
}

/// Check, download, verify and stage, without touching the running version.
fn download(_: &Path, config: &Value) -> Result<Value> {
    let (root, channel, asked) = (root(config)?, channel(config)?, text(config, "version")?);
    let live = flag(config, "download_while_live", false)?;
    let rate = number(config, "limit_mbit", 0., 0., 100_000.)?;
    if rate > 0. && rate < 0.1 {
        return Err("limit_mbit must be 0 for no limit, or at least 0.1".into());
    }
    let options = Options {
        retries: number(config, "retries", 5., 0., 100.)? as u32,
        bytes_per_second: (rate > 0.).then_some((rate * 125_000.) as u64),
    };
    let before = root.state()?;
    // The creator's last word counts, also when it comes while this is running.
    let canceled = |s: &State| {
        let back = s.pending.as_ref().is_some_and(|p| p.back);
        (s.cancels != before.cancels).then_some(if back { "You chose to go back instead" } else { "The download was canceled" })
    };
    let mut stop = || {
        !live && root.busy().iter().any(|w| matches!(w, Work::Recording | Work::Streaming)) || root.glance().is_some_and(|s| canceled(&s).is_some())
    };
    let _lock = root.download_lock(Duration::ZERO)?;
    let (web, feed, state) = read_feed(&root, config)?;
    // A version chosen by name stays the choice until it is installed, canceled or withdrawn.
    let kept = before.pending.as_ref().filter(|p| p.chosen).map(|p| p.version.as_str());
    let kept = kept.filter(|v| feed.releases.iter().any(|r| r.version == *v && obstacle(r, &state).is_none()));
    let asked = asked.or(kept);
    let finish = |name: &str, extra: Value| {
        let mut result = describe(&root, &root.state()?, "update_download");
        result["state"] = json!(name);
        result.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        Ok(result)
    };
    // The end of it, also for what a stopped run left.
    let end = |name: &str, mut extra: Value| {
        extra["left_alone"] = json!(root.clean()?);
        finish(name, extra)
    };
    if state.trial.is_some() {
        return Err("The last update has not finished its first start yet".into());
    }
    let Some(release) = choose(&feed, &state, channel, asked)? else {
        return end(if state.pending.is_some() { "ready" } else { "current" }, json!({}));
    };
    let pending = Pending { version: release.version.clone(), chosen: asked.is_some(), back: false };
    if let Some(waiting) = state.pending.as_ref().filter(|p| p.version == release.version) {
        if pending.chosen && !waiting.chosen && !waiting.back {
            root.change(|s| {
                s.pending.iter_mut().filter(|p| p.version == pending.version).for_each(|p| p.chosen = true);
                Ok(())
            })?;
        }
        return end("ready", json!({}));
    }
    // A return the creator asked for is not replaced by an automatic download.
    if asked.is_none() && state.pending.as_ref().is_some_and(|p| p.back) {
        return end("ready", json!({}));
    }
    let package = &release.platforms[PLATFORM];
    // An earlier run may have been stopped just before it could say the version is ready.
    let ready = root.staged(&package.sha256, |folder| state.versions.get(&release.version).is_some_and(|i| i.ran && i.folder == folder));
    root.prune(ready.as_ref().map_or("", |i| &i.folder))?;
    let give_up = |why: &str| end("canceled", json!({"version": release.version, "reason": why}));
    let mut extra = json!({"version": release.version, "bytes": package.bytes});
    let installed = match ready {
        Some(installed) => installed,
        None => match fetch_and_stage(&root, &web, &release.version, package, feed.sequence, &options, &mut stop, &mut extra)? {
            Staged::Folder(name) => Installed { folder: format!("versions/{name}"), start: package.start.clone(), archive: package.sha256.clone(), ran: false },
            Staged::Stopped(bytes) => {
                if let Some(why) = canceled(&root.state()?) {
                    return give_up(why);
                }
                return finish("paused", json!({"version": release.version, "bytes": package.bytes, "downloaded": bytes,
                    "reason": "You are recording or streaming. The download continues from here afterwards."}));
            }
        },
    };
    stage("staged");
    let refused = root.change(|s| {
        // Much can have happened since the download began, even a restart into another version.
        if let Some(why) = canceled(s).map(str::to_owned).or_else(|| obstacle(release, s)) {
            return Ok(Some(why));
        }
        s.versions.insert(release.version.clone(), installed);
        s.failed.retain(|f| f.version != release.version);
        s.pending = Some(pending);
        Ok(None)
    })?;
    if let Some(why) = refused {
        return give_up(&why);
    }
    stage("ready");
    end("ready", extra)
}

enum Staged {
    /// The name in `versions`.
    Folder(String),
    /// `stop` said so after this many bytes.
    Stopped(u64),
}

/// Download, check and unpack, each in a new private folder.
#[allow(clippy::too_many_arguments)]
fn fetch_and_stage(root: &Root, web: &Web, version: &str, package: &Package, sequence: u64, options: &Options, stop: &mut dyn FnMut() -> bool, extra: &mut Value) -> Result<Staged> {
    let problem = say::<std::io::Error>("The download cannot be saved");
    let begin = Instant::now();
    let mut earlier = tree::earlier(root, &package.sha256);
    let (attempt, archive) = loop {
        tree::tidy(root, &package.sha256, None);
        let need = package.bytes + package.unpacked_bytes + (64 << 20);
        let free = win::free_space(&root.0).map_err(say("Cannot see how much space is free"))?;
        if free < need {
            return Err(format!("The update needs {} MB of free space. {} MB is free.", need >> 20, free >> 20));
        }
        let attempt = Attempt::new(root, &package.sha256, true)?;
        let mut file = win::own_file(&attempt.folder.join(PART)).map_err(&problem)?;
        if let Some(old) = earlier.take() {
            copy(&mut old.take(package.bytes), &mut file).map_err(&problem)?;
        }
        // What is left of earlier attempts is in the new file now.
        tree::tidy(root, "", None);
        let got = web.large(&package.url, &mut file, package.bytes, options, stop);
        stage("downloaded");
        let checking = Instant::now();
        file.seek(SeekFrom::Start(0)).map_err(&problem)?;
        let (sha256, bytes) = tree::hash(&mut file).map_err(&problem)?;
        let good = sha256 == package.sha256;
        attempt.finish(&file, &Entry { name: PART.into(), bytes, sha256 }).map_err(&problem)?;
        let Got::All { resumed, attempts } = got? else { return Ok(Staged::Stopped(bytes)) };
        (extra["resumed_bytes"], extra["attempts"]) = (json!(resumed), json!(attempts));
        if good {
            extra["check_seconds"] = json!(media_core::round(checking.elapsed().as_secs_f64()));
            extra["download_seconds"] = json!(media_core::round((checking - begin).as_secs_f64()));
            break (attempt, file);
        }
        drop((attempt, file));
        // What an earlier run left may have been damaged on disk. A clean download gets no second chance.
        if resumed == 0 {
            tree::tidy(root, "", None);
            return Err("The update was refused. It is not the file that was signed.".into());
        }
    };
    tree::tidy(root, "", Some(&archive));
    if stop() {
        return Ok(Staged::Stopped(package.bytes));
    }
    stage("checked");
    let begin = Instant::now();
    let list = Inventory { version: version.into(), start: package.start.clone(), sequence, archive: package.sha256.clone(), adopted: false, folder: String::new(), files: Vec::new() };
    let result = tree::stage_version(root, &archive, &attempt.folder.join(PART), list, &Limits { files: package.files, bytes: package.unpacked_bytes });
    extra["unpack_seconds"] = json!(media_core::round(begin.elapsed().as_secs_f64()));
    if result.is_err() {
        // The download is still good, unlike what was unpacked.
        tree::tidy(root, &package.sha256, None);
    }
    result.map(Staged::Folder)
}

/// Forget a waiting update and stop a running download. It can be downloaded again.
fn cancel(_: &Path, config: &Value) -> Result<Value> {
    let root = root(config)?;
    root.change(|s| {
        s.pending = None;
        s.cancels += 1;
        Ok(())
    })?;
    // A running download notices within a second. One that is waiting for a silent server
    // notices later, and then clears up after itself.
    let lock = root.download_lock(Duration::from_secs(5));
    let left = if lock.is_ok() { root.clean()? } else { vec![] };
    let mut result = describe(&root, &root.state()?, "update_cancel");
    result["left_alone"] = json!(left);
    Ok(result)
}

/// Use the kept previous version from the next start.
fn back(_: &Path, config: &Value) -> Result<Value> {
    let root = root(config)?;
    let state = root.change(|s| {
        if s.trial.is_some() {
            return Err("The last update has not finished its first start yet".into());
        }
        let version = s.previous.clone().ok_or("There is no earlier version to go back to")?;
        s.pending = Some(Pending { version, chosen: true, back: true });
        s.cancels += 1;
        Ok(s.clone())
    })?;
    Ok(describe(&root, &state, "update_back"))
}

/// What the app says it is doing. Every answer is required, so a forgotten one can never look like "not busy".
fn busy(config: &Value) -> Result<Vec<Work>> {
    let mut busy = Vec::new();
    for (work, name) in &Work::ALL[1..] {
        match config["busy"][name].as_bool() {
            Some(true) => busy.push(*work),
            Some(false) => {}
            None => return Err(format!("Say whether the app is busy: busy.{name} must be true or false")),
        }
    }
    Ok(busy)
}

/// May the app close and restart into the waiting version now?
pub fn may_restart(root: &Root, busy: &dyn Fn() -> Vec<Work>) -> Result<(Option<String>, Vec<Work>)> {
    let ready = root.state()?.pending.map(|p| p.version);
    let mut waiting: Vec<_> = root.busy().into_iter().filter(|w| *w != Work::Open).chain(busy()).collect();
    waiting.sort();
    waiting.dedup();
    Ok((ready, waiting))
}
fn restart(_: &Path, config: &Value) -> Result<Value> {
    let (root, busy) = (root(config)?, busy(config)?);
    let (ready, waiting) = may_restart(&root, &|| busy.clone())?;
    Ok(json!({"preset": "update_restart", "restart": ready.is_some() && waiting.is_empty(), "ready": ready, "waiting_for": waiting}))
}

/// The launcher as a preset, for the app's own tests and scripts.
fn start_app(_: &Path, config: &Value) -> Result<Value> {
    let (root, busy) = (root(config)?, busy(config)?);
    let args = match &config["args"] {
        Value::Null => Some(vec![]),
        Value::Array(list) => list.iter().map(|a| a.as_str().map(Into::into)).collect(),
        _ => None,
    };
    let args: Vec<_> = args.ok_or("args must be a list of text")?;
    let report = start::start(&root, &args, &|| busy.clone())?;
    let mut result = serde_json::to_value(report).map_err(|e| e.to_string())?;
    result["preset"] = json!("update_start");
    Ok(result)
}
