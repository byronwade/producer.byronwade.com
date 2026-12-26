//! One engine from start to end, on its own thread.
use super::*;
use std::{io::{self, Read, Write}, process::{Command, Stdio}, sync::mpsc};

/// One JSON result should be small. This only stops an engine gone wrong.
const MOST_OUTPUT: u64 = 64 << 20;
const MOST_DISK_FAILURES: u32 = 5;

/// How one run ended.
pub(super) enum End {
    /// How large the result is, and where.
    Done(u64, PathBuf),
    Reuse(u64),
    /// The same work is already running as another job.
    Wait(u64),
    Failed(String),
    Again(String),
    Disk(String),
    Stopped,
}

fn disk_full(text: &str) -> bool {
    let text = text.to_lowercase();
    ["os error 112", "os error 39", "not enough space", "no space left", "disk full", "disk is full"].iter().any(|t| text.contains(t))
}
fn trouble(what: &str, e: io::Error) -> End {
    let text = format!("{what}: {e}");
    if e.kind() == io::ErrorKind::StorageFull || disk_full(&text) { End::Disk(text) } else { End::Again(text) }
}
/// The same for an engine's own words, where a recording may be called "disk full.mp4".
fn engine_disk_full(text: &str, job: &Job, folder: &Path) -> bool {
    fn names(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::String(s) => found.push(s.to_lowercase()),
            Value::Array(a) => a.iter().for_each(|v| names(v, found)),
            Value::Object(o) => o.values().for_each(|v| names(v, found)),
            _ => {}
        }
    }
    let mut text = text.to_lowercase();
    if !disk_full(&text) {
        return false;
    }
    let mut found = vec![folder.to_string_lossy().to_lowercase()];
    names(&job.config, &mut found);
    // Engines may print a path with other slashes, doubled ones, or only its last part.
    for name in found {
        for part in name.split(['/', '\\']).filter(|p| disk_full(p)) {
            text = text.replace(part, "");
        }
    }
    disk_full(&text)
}

impl Shared {
    pub(super) fn run(&self, id: u64, job: &Job) -> End {
        let engine = match engine_path(&self.lock().settings, &job.engine) {
            Ok(e) => e,
            Err(e) => return End::Failed(e),
        };
        let mut key = None;
        if job.cache {
            key = cache::key(&engine, job);
            if let Some(end) = key.as_ref().and_then(|k| self.already_done(id, k)) {
                return end;
            }
        }
        let previous = self.lock().items[&id].rec.work.clone();
        if let Some(end) = job.output.as_ref().and_then(|output| self.already_there(id, output, previous.as_deref())) {
            return end;
        }
        let folder = &match self.attempt(id, job, previous) {
            Ok(folder) => folder,
            Err(e) => return trouble("Cannot create the job folder", e),
        };
        let mut command = Command::new(&engine);
        command.arg(&job.preset).arg(folder).arg("--json-result");
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        std::thread::sleep(Duration::from_millis(self.slow_start_ms.load(Ordering::Relaxed)));
        let (mut child, tree) = match Tree::start(&mut command) {
            Ok((child, tree)) => (child, Arc::new(tree)),
            Err(e) => return End::Again(format!("Cannot start the engine: {e}")),
        };
        {
            let q = &mut *self.lock();
            let item = &q.items[&id];
            if item.live.as_ref().is_none_or(|l| l.stop.is_some()) {
                tree.kill();
                let _ = child.wait();
                return End::Stopped;
            }
            let mut trees = self.trees.lock().unwrap();
            let slot = Slot { tree: tree.clone(), kinds: job.kind.clone(), paused: item.rec.state != State::Running, held: Cell::new(false) };
            trees.apply(&slot, false);
            trees.running.insert(id, slot);
            drop(trees);
            self.tell(q, id, "started"); // only now is there an engine
            self.wake.notify_all(); // the decider may have found nothing to watch, and gone to sleep
        }
        let (mut stdin, stdout, mut stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let config = job.config.to_string();
        let (ended, end) = mpsc::channel::<()>();
        let (status, text, log) = std::thread::scope(|s| {
            s.spawn(move || stdin.write_all(config.as_bytes()));
            let text = s.spawn(|| {
                let mut text = Vec::new();
                let _ = stdout.take(MOST_OUTPUT + 1).read_to_end(&mut text);
                if text.len() as u64 > MOST_OUTPUT {
                    tree.kill();
                }
                text
            });
            let log = s.spawn(move || {
                let (mut tail, mut part) = (Vec::new(), [0; 4096]);
                while let Ok(n @ 1..) = stderr.read(&mut part) {
                    tail.extend_from_slice(&part[..n]);
                    tail.drain(..tail.len().saturating_sub(4096));
                }
                String::from_utf8_lossy(&tail).into_owned()
            });
            if job.resumable {
                s.spawn(move || {
                    let least = Duration::from_millis(250);
                    let mut pause = least;
                    while end.recv_timeout(pause) == Err(mpsc::RecvTimeoutError::Timeout) {
                        let begin = Instant::now();
                        if self.at_work(id) {
                            // What a crash would leave to go on from.
                            let _ = cache::write(folder, false, None, |i| cache::settled(i) && end.try_recv() == Err(mpsc::TryRecvError::Empty));
                        }
                        pause = least.max(begin.elapsed() * 20);
                    }
                });
            }
            let status = child.wait();
            drop(ended);
            // Also ends anything the engine left running, which would hold the pipes open.
            tree.kill();
            (status, text.join().unwrap_or_default(), log.join().unwrap_or_default())
        });
        self.trees.lock().unwrap().running.remove(&id);
        // It can also be ended while it is held.
        let live = self.lock().items.get_mut(&id).and_then(|i| Some((i.live.as_ref()?.disturbed, i.live.as_mut()?.resting.take())));
        if live.is_none_or(|(before, resting)| before || resting.is_some_and(|r| cache::disturbed(folder, &r))) {
            return End::Again(format!("Someone changed a file while this was paused. {}", left_alone(folder)));
        }
        // Without this list the folder stays. A good result gets its own list below. Closing Studio
        // must not take long, so a large file that was just finished is made again later.
        let begin = Instant::now();
        let _ = cache::write(folder, false, None, |_| job.resumable && begin.elapsed() < Duration::from_secs(2));

        if text.len() as u64 > MOST_OUTPUT {
            return End::Failed("The engine returned far too much text".into());
        }
        let result: Option<Value> = serde_json::from_slice(&text).ok().filter(Value::is_object);
        if let Some(error) = result.as_ref().and_then(|v| v["error"].as_str()) {
            let again = self.lock().settings.retry_engine_errors;
            return match error {
                e if engine_disk_full(e, job, folder) => End::Disk(e.into()),
                e if again => End::Again(e.into()),
                e => End::Failed(e.into()),
            };
        }
        let good = status.as_ref().is_ok_and(|s| s.success());
        let Some(result) = result.filter(|_| good) else {
            let last = log.lines().rev().find(|l| !l.trim().is_empty() && !l.starts_with("note:")).unwrap_or_default().trim();
            let what = match status {
                Ok(s) if s.success() => "The engine ended without a result".to_string(),
                Ok(s) => format!("The engine stopped unexpectedly ({s})"),
                Err(e) => format!("The engine could not run: {e}"),
            };
            let text = if last.is_empty() { format!("{what}.") } else { format!("{what}: {last}") };
            return if engine_disk_full(&log, job, folder) { End::Disk(text) } else { End::Again(text) };
        };
        // Engines usually leave their own.
        let receipt = folder.join("receipt.json");
        if !receipt.exists() {
            let written = Fresh::new(folder, "receipt", "part").and_then(|mut f| f.file().write_all(result.to_string().as_bytes()).and_then(|_| f.place(&receipt, false)));
            if let Err(e) = written {
                return trouble("Cannot save the result", e);
            }
        }
        if let Some(output) = &job.output {
            return self.deliver(id, folder, output, folder);
        }
        let list = cache::write(folder, true, None, |_| !self.stopping(id));
        // A source that changed while it was being read must not be served from the cache later.
        if key.is_some() && cache::key(&engine, job) != key {
            self.lock().items.get_mut(&id).unwrap().rec.key.clear();
        }
        match list {
            Ok(list) => End::Done(list.bytes(), folder.clone()),
            Err(e) => trouble("Cannot keep this result in the cache", e),
        }
    }

    fn stopping(&self, id: u64) -> bool {
        self.lock().items[&id].live.as_ref().is_none_or(|l| l.stop.is_some())
    }
    fn at_work(&self, id: u64) -> bool {
        !self.stopping(id) && !self.trees.lock().unwrap().held(id)
    }

    /// The same work, finished earlier or running now.
    fn already_done(&self, id: u64, key: &str) -> Option<End> {
        let found = {
            let mut q = self.lock();
            // A paused one may never go on, so then this does the work itself.
            if let Some(other) = q.keys.get(key).copied().filter(|o| *o != id && q.moving(*o)) {
                return Some(End::Wait(other));
            }
            q.keys.insert(key.into(), id);
            q.items.get_mut(&id).unwrap().rec.key = key.into();
            q.save_job(id, false);
            q.entries.values().filter(|e| e.key == key).max_by_key(|e| e.used).map(|e| (e.id, e.folder.clone()))
        };
        let (entry, folder) = found?;
        if cache::read(&folder).is_some_and(|list| cache::matches(&folder, &list)) {
            return Some(End::Reuse(entry));
        }
        // Edited or damaged. Stop offering it, and leave the files to whoever changed them.
        let mut q = self.lock();
        q.entries.remove(&entry);
        let line = q.junk(folder, Some(entry), true);
        q.save(&[line, Line::Uncache(entry)], false);
        None
    }

    /// A new private folder for this try, with copies of what an earlier one finished if the engine
    /// can go on from there. The earlier folder is only read.
    fn attempt(&self, id: u64, job: &Job, previous: Option<PathBuf>) -> io::Result<PathBuf> {
        let folder = self.new_folder();
        // Saved before it exists, so that after a crash it is known.
        self.set_half(id, folder.clone())?;
        own::as_engine(|| fs::create_dir(&folder))?;
        if let Some((old, list)) = previous.as_ref().filter(|_| job.resumable).and_then(|old| Some((old, cache::read(old)?))) {
            cache::copy(old, &folder, &list, || !self.stopping(id))?;
        }
        let q = &mut *self.lock();
        let spare = self.discard(q, id);
        let rec = &mut q.items.get_mut(&id).unwrap().rec;
        (rec.work, rec.half, rec.finished) = (Some(folder.clone()), None, false);
        if let Some(Line::Keep(old)) = &spare {
            rec.left = Some(old.clone()); // its end still has to mention it
        }
        let mut lines = vec![Line::Set(q.items[&id].lasting())];
        lines.extend(spare);
        q.save(&lines, false);
        Ok(folder)
    }
    fn set_half(&self, id: u64, folder: PathBuf) -> io::Result<()> {
        let q = &mut *self.lock();
        if let Some(old) = q.items.get_mut(&id).unwrap().rec.half.replace(folder) {
            let line = q.junk(old, Some(id), false);
            q.save(&[line], false);
        }
        if q.save_job(id, false) { Ok(()) } else { Err(io::ErrorKind::StorageFull.into()) }
    }

    /// A result that an earlier try finished but could not put in its place, or a place that is taken.
    fn already_there(&self, id: u64, output: &Path, work: Option<&Path>) -> Option<End> {
        if let Some((work, list)) = work.and_then(|w| Some((w, cache::read(w).filter(|l| l.done)?))) {
            if let Some(to) = list.to.as_ref().filter(|to| cache::matches(to, &list)) {
                return Some(End::Done(list.bytes(), to.clone())); // stopped right after it was moved
            }
            if cache::matches(work, &list) {
                return Some(self.deliver(id, work, output, list.to.as_deref().unwrap_or(work)));
            }
        }
        fs::symlink_metadata(output).ok()?;
        let empty = fs::read_dir(output).is_ok_and(|mut d| d.next().is_none());
        Some(End::Failed(format!("The output folder already {}. Choose a new one.", if empty { "exists" } else { "holds files" })))
    }

    /// Move a finished result to a name that is not there yet: the one asked for or, when someone took
    /// that in the meantime, the next free one. `was` is where the paths in its files lead now.
    fn deliver(&self, id: u64, work: &Path, output: &Path, was: &Path) -> End {
        if self.stopping(id) {
            return End::Stopped;
        }
        // Whatever goes wrong from here on, this is a whole result.
        self.lock().items.get_mut(&id).unwrap().rec.finished = true;
        let name = output.file_name().unwrap_or_default().to_string_lossy();
        let mut was = was.to_path_buf();
        let mut put = || -> io::Result<(u64, PathBuf)> {
            if was == work {
                cache::write(work, true, None, |_| false)?; // so that it need not be made again
            }
            let mut n = 0;
            loop {
                n += 1;
                let to = if n == 1 { output.to_path_buf() } else { output.with_file_name(format!("{name} ({n})")) };
                if fs::symlink_metadata(&to).is_ok() {
                    continue;
                }
                cache::readdress(work, &was, &to)?;
                was.clone_from(&to);
                let list = cache::write(work, true, Some(&to), |_| false)?;
                fs::create_dir_all(output.parent().unwrap_or(output))?;
                let moved = if self.other_drive.load(Ordering::Relaxed) { Err(io::ErrorKind::CrossesDevices.into()) } else { own::move_new(work, &to) };
                let moved = moved.or_else(|e| if e.kind() == io::ErrorKind::CrossesDevices { self.copy_over(id, work, &to) } else { Err(e) });
                match moved {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {} // someone was faster
                    moved => return moved.map(|_| (list.bytes(), to)),
                }
            }
        };
        match put() {
            Ok((bytes, to)) => End::Done(bytes, to),
            Err(e) => match trouble(&format!("The result is finished, but cannot be put in {}", output.display()), e) {
                End::Disk(text) => End::Disk(format!("{text}. {}", kept_result(work))),
                End::Again(text) => End::Again(format!("{text}. {}", kept_result(work))),
                end => end,
            },
        }
    }

    /// The same for another drive: a copy beside the place it goes to, checked while it is made.
    fn copy_over(&self, id: u64, work: &Path, to: &Path) -> io::Result<()> {
        let half = to.with_file_name(format!("{}.{}.part", to.file_name().unwrap_or_default().to_string_lossy(), own::name()));
        self.set_half(id, half.clone())?;
        let list = cache::write(work, true, Some(to), |_| !self.stopping(id))?;
        fs::create_dir(&half)?;
        if !cache::copy(work, &half, &list, || !self.stopping(id))? {
            return Err(io::Error::other("a file changed while it was being copied"));
        }
        own::move_new(&half, to)
    }

    pub(super) fn finish(&self, id: u64, end: End) {
        let mut guard = self.lock();
        let q = &mut *guard;
        q.keys.retain(|_, v| *v != id);
        q.stop_waiting_for(id);
        let after = match end {
            End::Wait(other) if q.moving(other) && q.keys.values().any(|v| *v == other) => Some(other),
            _ => None,
        };
        let (attempts, now) = (q.settings.attempts, now_ms());
        let item = q.items.get_mut(&id).unwrap();
        let stop = item.live.take().and_then(|l| l.stop);
        // Paused engines cannot end by themselves, but one can be killed from outside.
        let waiting = if item.rec.state == State::Paused { State::Paused } else { State::Queued };
        let rec = &mut item.rec;
        let end = match (stop, end) {
            (Some(Stop::Cancel), _) | (Some(Stop::Close), End::Failed(_) | End::Again(_) | End::Disk(_)) => End::Stopped,
            (Some(Stop::Stuck), End::Failed(_) | End::Again(_) | End::Disk(_)) => End::Again(rec.message.clone()),
            (Some(Stop::Limit), End::Failed(_) | End::Again(_) | End::Disk(_)) => {
                End::Failed(format!("This took longer than its limit of {} seconds.", item.job.time_limit_seconds.unwrap_or_default()))
            }
            (_, end) => end,
        };
        let mut lines = Vec::new();
        let (state, change) = match end {
            End::Done(bytes, folder) => {
                (rec.failures, rec.disk_failures, rec.interruptions) = (0, 0, 0);
                rec.message.clear();
                rec.folder = Some(folder.clone());
                if item.job.cache {
                    rec.work = None; // it stays there as the result
                    q.used += 1;
                    let entry = Entry { id, key: rec.key.clone(), folder, bytes, used: q.used, pinned: false };
                    lines.push(Line::Cache(entry.clone()));
                    q.entries.insert(id, entry);
                }
                item.progress = Some(1.);
                (State::Finished, "finished")
            }
            End::Reuse(entry) if q.entries.contains_key(&entry) => {
                q.used += 1;
                let e = q.entries.get_mut(&entry).unwrap();
                e.used = q.used;
                (rec.folder, rec.cached) = (Some(e.folder.clone()), true);
                rec.message = "Already done. The earlier result was used.".into();
                lines.push(Line::Cache(e.clone()));
                item.progress = Some(1.);
                (State::Finished, "finished")
            }
            End::Reuse(_) => (waiting, "waiting"), // removed in the meantime
            End::Wait(_) => {
                item.after = after;
                rec.message = "Waiting for the same work to finish.".into();
                (waiting, "waiting")
            }
            End::Stopped if stop == Some(Stop::Cancel) => {
                rec.message.clear();
                (State::Cancelled, "cancelled")
            }
            End::Stopped => (waiting, "waiting"),
            End::Failed(message) => {
                rec.message = message;
                (State::Failed, "failed")
            }
            End::Again(message) => {
                rec.failures += 1;
                rec.message = message;
                if rec.failures >= attempts {
                    if attempts > 1 {
                        rec.message += &format!(" It was tried {attempts} times.");
                    }
                    (State::Failed, "failed")
                } else {
                    rec.retry_ms = now + q.settings.delay_ms(rec.failures);
                    (waiting, "retrying")
                }
            }
            End::Disk(message) => {
                rec.disk_failures += 1;
                if rec.disk_failures >= MOST_DISK_FAILURES {
                    rec.message = format!("The disk was full {MOST_DISK_FAILURES} times: {message}");
                    (State::Failed, "failed")
                } else {
                    rec.retry_ms = now + q.settings.delay_ms(rec.disk_failures);
                    rec.message = format!("The disk is full, so this will try again: {message}");
                    (waiting, "retrying")
                }
            }
        };
        // Kept to go on from, or because only the way to its place is missing.
        let keep = !matches!(state, State::Finished | State::Cancelled) && (item.job.resumable || item.undelivered());
        if let Some(folder) = item.rec.half.take() {
            lines.push(q.junk(folder, Some(id), false));
        }
        if !keep {
            lines.extend(self.discard(q, id));
        }
        q.set_state(id, state);
        let rec = &mut q.items.get_mut(&id).unwrap().rec;
        if let Some(folder) = rec.left.take_if(|_| state.over()) {
            rec.message = format!("{} {}", rec.message, left_alone(&folder)).trim().into();
        }
        lines.push(Line::Set(q.items[&id].lasting()));
        q.save(&lines, false);
        self.tell(q, id, change);
        let item = &q.items[&id];
        if state.over() && (item.job.cache || !item.uses.is_empty()) {
            let newest = q.entries.values().find(|e| state == State::Finished && item.rec.folder.as_ref() == Some(&e.folder)).map(|e| e.id);
            self.evict(q, newest, 0);
        }
        self.forget_old(q);
        self.wake.notify_all();
        self.idle.notify_all();
    }
}
