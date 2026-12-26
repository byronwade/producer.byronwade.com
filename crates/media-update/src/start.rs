//! What happens when someone starts LogicCut Studio: finish a waiting update, watch its first start,
//! and return to the previous version if it does not come up well.
use crate::{
    feed::PROGRAM,
    store::{newer, say, stage, Hold, Installed, Root, State, Work},
    tree::Inventory,
    win::{self, Family},
    Result,
};
use serde::Serialize;
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const ROOT: &str = "LOGICCUT_UPDATE_ROOT";
pub const TOKEN: &str = "LOGICCUT_UPDATE_TOKEN";
/// Starts allowed without an answer. Two, so a power cut during the first one does not condemn a good version.
const STARTS: u32 = 2;
/// How long to wait for another program that has ours open.
const HELD: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub started: String,
    /// This start switched to a new version.
    pub updated: bool,
    /// The new version said it is healthy.
    pub healthy: bool,
    /// The version that was given up.
    pub returned_from: Option<String>,
    /// Why the expected version was not started, or why the start could not be recorded.
    pub reason: Option<String>,
    /// Why a waiting update was left for later.
    pub waiting_for: Vec<Work>,
}

/// Runs under the record's lock. Decides what to start, and records it before it starts.
fn decide(root: &Root, s: &mut State, report: &mut Report, busy: &dyn Fn() -> Vec<Work>) -> Result<(Installed, Option<String>)> {
    let ask = || {
        let mut working = root.busy();
        working.extend(busy());
        working.sort();
        working.dedup();
        working
    };
    let working = ask();
    if let Some(trial) = &s.trial {
        if working.is_empty() {
            let reason = trial.unhealthy.clone().or((trial.starts >= STARTS).then(|| "It did not finish starting".into()));
            if let Some(reason) = reason {
                report.returned_from = s.revert(&[]);
                if let Some(bad) = &report.returned_from {
                    s.blame(bad, &reason);
                }
                report.reason = Some(reason);
            }
        }
    } else if let Some(pending) = s.pending.clone() {
        if !pending.back && !newer(&pending.version, &s.current) {
            s.pending = None;
        } else if !working.is_empty() {
            report.waiting_for = working.clone();
        } else {
            let installed = &s.versions[&pending.version];
            let folder = root.folder(installed);
            let checked = Inventory::read(&folder).and_then(|list| list.verify(&folder, !installed.ran));
            // Checking a large version takes seconds. Work that began meanwhile keeps the update waiting.
            report.waiting_for = ask();
            match checked {
                Ok(()) if !report.waiting_for.is_empty() => {}
                Ok(()) => {
                    stage("apply-checked");
                    s.pending = None;
                    let old = std::mem::replace(&mut s.current, pending.version.clone());
                    if pending.back {
                        // The version left behind stays, but is not offered again by itself.
                        s.failed.retain(|f| f.version != pending.version);
                        s.blame(&old, "You went back from this version");
                    }
                    // Also when going back: a version that worked once may not work any more.
                    s.new_trial();
                    s.versions.get_mut(&pending.version).unwrap().ran = true;
                    s.previous = Some(old);
                    report.updated = true;
                }
                Err(e) => {
                    s.pending = None;
                    report.reason = Some(format!("Version {} was not started. {e}.", pending.version));
                }
            }
        }
    }
    let mut token = None;
    if let Some(trial) = s.trial.as_mut().filter(|_| working.is_empty()) {
        trial.starts += 1;
        token = Some(trial.token.clone());
    }
    Ok((s.versions[&s.current].clone(), token))
}

fn spawn(root: &Root, installed: &Installed, token: Option<&str>, args: &[std::ffi::OsString]) -> std::io::Result<Child> {
    let program = root.program(installed);
    let mut command = Command::new(&program);
    command.args(args).current_dir(program.parent().unwrap_or(&root.0)).env(ROOT, &root.0).env_remove(TOKEN);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(token) = token {
        command.env(TOKEN, token);
    }
    win::keep_output_private();
    let begin = Instant::now();
    loop {
        match command.spawn() {
            Err(e) if win::is_held(&e) && begin.elapsed() < HELD => std::thread::sleep(Duration::from_millis(200)),
            done => return done,
        }
    }
}

/// One version to start, and how.
struct Next {
    version: String,
    installed: Installed,
    /// Set when this is a first start that has to be watched.
    token: Option<String>,
    /// Tells a second launcher that this first start is being watched.
    hold: Option<Hold>,
    wait: Duration,
}
impl Next {
    fn plain(s: &State, version: String) -> Self {
        Self { installed: s.versions[&version].clone(), version, token: None, hold: None, wait: Duration::ZERO }
    }
}

/// The record cannot be changed, for example on a full or read-only drive. That must not keep a working
/// version from starting, so start one without trying anything new.
fn unrecorded(root: &Root, tried: &[String]) -> Option<Next> {
    let Some(s) = root.glance().or_else(|| root.recover()) else {
        // A copy that was just unpacked. The app sets updates up itself, because it knows its version.
        let installed = Installed { folder: ".".into(), start: PROGRAM.into(), archive: String::new(), ran: false };
        let there = tried.is_empty() && root.program(&installed).is_file();
        return there.then(|| Next { version: String::new(), installed, token: None, hold: None, wait: Duration::ZERO });
    };
    let unproven = s.trial.is_some() && root.busy().is_empty();
    let current = Some(s.current.clone()).filter(|v| !tried.contains(v));
    let version = if unproven { s.fallback(tried).or(current) } else { current.or_else(|| s.fallback(tried)) };
    version.map(|v| Next::plain(&s, v))
}

/// `busy` is asked before the staged version is checked and again right before switching. Holds from running copies are always counted too.
pub fn start(root: &Root, args: &[std::ffi::OsString], busy: &dyn Fn() -> Vec<Work>) -> Result<Report> {
    let mut report = Report::default();
    // Every pass starts something or adds one more version to these.
    let mut tried: Vec<String> = Vec::new();
    let mut problem = None;
    loop {
        // Kept only if it could be recorded.
        let mut now = report.clone();
        let next = root.change(|s| {
            let (installed, token) = decide(root, s, &mut now, busy)?;
            if tried.contains(&s.current) {
                return Ok(s.fallback(&tried).map(|v| Next::plain(s, v)));
            }
            let hold = token.as_ref().map(|_| root.hold(Work::Open)).transpose()?;
            Ok(Some(Next { version: s.current.clone(), installed, token, hold, wait: Duration::from_secs(s.health_seconds) }))
        });
        let next = match next {
            Ok(next) => {
                report = now;
                next
            }
            Err(why) => {
                let next = unrecorded(root, &tried);
                report.reason.get_or_insert_with(|| why.clone());
                let missing = next.is_none() && tried.is_empty();
                problem.get_or_insert(if missing { "LogicCut Studio was not found. Keep this launcher in the LogicCut Studio folder.".into() } else { why });
                next
            }
        };
        let Some(Next { version, installed, token, hold, wait }) = next else {
            return Err(problem.unwrap_or_else(|| "LogicCut Studio could not start".into()));
        };
        stage("switched");
        report.started = version.clone();
        // `lost`: a proven version needs repair. `blame`: a new version, not another program, is the problem.
        let (why, lost, blame) = match spawn(root, &installed, token.as_deref(), args) {
            Err(e) => (say("LogicCut Studio could not start")(&e), win::is_broken(&e), !matches!(e.raw_os_error(), Some(32 | 33))),
            Ok(child) => {
                stage("started");
                let Some(token) = &token else { return Ok(report) };
                match watch(root, child, token, wait)? {
                    Seen::Healthy => {
                        report.healthy = true;
                        return Ok(report);
                    }
                    Seen::ClosedEarly => return Ok(report),
                    Seen::Bad(reason) => (reason, false, true),
                }
            }
        };
        drop(hold);
        stage("before-return");
        tried.push(version.clone());
        // If this cannot be saved, `tried` still leads to another version for now.
        let given_up = root.change(|s| {
            // A proven version keeps its place unless its program is gone, and is never blamed, so the
            // next download can repair it. A first start that another launcher watches is left to that one.
            if s.current != version || token.is_none() && (!lost || s.trial.is_some()) {
                return Ok(None);
            }
            let bad = s.revert(&tried);
            if bad.is_some() && blame && token.is_some() {
                s.blame(&version, &why);
            }
            Ok(bad)
        });
        stage("returned");
        if let Ok(Some(bad)) = given_up {
            report.returned_from = Some(bad);
        }
        report.updated = false;
        report.reason = Some(why.clone());
        problem = Some(why);
    }
}

enum Seen {
    Healthy,
    /// Someone closed the app before it finished starting. That says nothing about its health.
    ClosedEarly,
    Bad(String),
}

fn watch(root: &Root, mut child: Child, token: &str, wait: Duration) -> Result<Seen> {
    let family = Family::of(&child);
    let begin = Instant::now();
    loop {
        let ended = child.try_wait().map_err(|e| e.to_string())?;
        match root.state().map(|s| s.trial.filter(|t| t.token == token)) {
            // The record is busy. The app is running, so keep watching.
            Err(_) => {}
            Ok(None) => return Ok(Seen::Healthy),
            Ok(Some(trial)) => {
                if let Some(reason) = trial.unhealthy {
                    // It asked for this, but may still need a moment to close its files.
                    let polite = Instant::now();
                    while child.try_wait().is_ok_and(|e| e.is_none()) && (polite.elapsed() < Duration::from_secs(5) || working(root)) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    family.kill(&mut child);
                    return Ok(Seen::Bad(reason));
                }
            }
        }
        if let Some(status) = ended {
            if status.success() {
                return Ok(Seen::ClosedEarly);
            }
            // Helpers it started may still have the camera, a port or a file.
            family.kill(&mut child);
            return Ok(Seen::Bad(format!("It closed while starting ({status})")));
        }
        if begin.elapsed() > wait && !working(root) {
            family.kill(&mut child);
            return Ok(Seen::Bad(format!("It did not finish starting within {} seconds", wait.as_secs())));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
/// A late version that is already recording or streaming is never closed.
fn working(root: &Root) -> bool {
    root.busy().iter().any(|w| *w != Work::Open)
}

/// The app's side. Keep this for as long as the app runs.
#[derive(Debug)]
pub struct Running {
    root: Root,
    token: Option<String>,
    /// None when the updates folder cannot be written. Then nothing can be updated either.
    _open: Option<Hold>,
}
impl Running {
    /// None when the app was not started by the launcher.
    pub fn begin() -> Result<Option<Self>> {
        let Some(root) = std::env::var_os(ROOT) else { return Ok(None) };
        let root = Root(root.into());
        Ok(Some(Self { _open: root.hold(Work::Open).ok(), token: std::env::var(TOKEN).ok(), root }))
    }
    pub fn root(&self) -> &Root {
        &self.root
    }
    fn answer(&self, unhealthy: Option<&str>) -> Result<()> {
        let Some(token) = &self.token else { return Ok(()) };
        self.root.change(|s| {
            if let Some(trial) = s.trial.as_mut().filter(|t| t.token == *token) {
                match unhealthy {
                    Some(reason) => trial.unhealthy = Some(reason.into()),
                    None => s.trial = None,
                }
            }
            Ok(())
        })
    }
    /// Call once the window, the engine and the project list work. Until then the update can be undone.
    pub fn healthy(&self) -> Result<()> {
        self.answer(None)
    }
    /// Call when a startup check fails, then close.
    pub fn unhealthy(&self, reason: &str) -> Result<()> {
        self.answer(Some(reason))
    }
}

/// Wait for the closing copy to finish. Used when the app restarts itself for an update.
pub fn wait_until_closed(root: &Root, patience: Duration) -> bool {
    let begin = Instant::now();
    while !root.busy().is_empty() {
        if begin.elapsed() > patience {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Start the launcher so that it waits for this copy to close. Close the app after this succeeds.
pub fn relaunch(launcher: &Path) -> Result<()> {
    win::keep_output_private();
    Command::new(launcher).arg(crate::AFTER_CLOSE).env_remove(ROOT).env_remove(TOKEN).spawn().map(drop).map_err(say("The launcher could not start"))
}
