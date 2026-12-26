//! The deciding thread: what starts next, what is stuck, and what can be tidied up.
use super::*;
use crate::plan;

const TICK: Duration = Duration::from_millis(250);
const LOW_THERE: &str = "Waiting for more space on the output drive.";

/// The few shapes engines use for progress.json, as a part of one.
fn progress(folder: &Path) -> Option<(f64, String)> {
    let v: Value = serde_json::from_slice(&fs::read(folder.join("progress.json")).ok()?).ok()?;
    let part = v["progress"].as_f64().or_else(|| {
        let total = v["total"].as_f64().filter(|t| *t > 0.)?;
        Some(v["done"].as_f64().or(v["seconds"].as_f64())? / total)
    })?;
    Some((part.clamp(0., 1.), v["phase"].as_str().unwrap_or_default().into()))
}

impl Shared {
    pub(super) fn decide(self: &Arc<Self>) {
        let (mut last, mut flushed, mut sweeper) = (Instant::now(), Instant::now(), None::<JoinHandle<()>>);
        loop {
            self.sample(last.elapsed().as_secs_f64().min(1.));
            last = Instant::now();
            let mut q = self.lock();
            q.rest(&self.trees); // a recording may have held some, or let some go
            if q.closing && q.items.values().all(|i| i.live.is_none()) {
                break;
            }
            q.tidy();
            if let Some((_, newest)) = q.blocked.filter(|b| b.0 <= Instant::now()) {
                self.evict(&mut q, newest, 0);
            }
            let mut wait = self.start_ready(&mut q);
            if q.items.values().any(|i| i.rec.state == State::Running && i.live.is_some()) && !self.all_held() {
                wait = wait.min(TICK);
            }
            if q.unsaved || q.sweep.is_some() || q.blocked.is_some() {
                wait = wait.min(Duration::from_secs(2));
            }
            let quiet = !self.trees.lock().unwrap().on || q.low.is_some();
            if q.sweep.is_some_and(|t| t <= Instant::now()) && quiet && !self.sweeping.swap(true, Ordering::AcqRel) {
                q.sweep = None;
                let shared = self.clone();
                sweeper.take().map(JoinHandle::join);
                sweeper = Some(std::thread::spawn(move || {
                    shared.sweep();
                    // Only under the lock: the decider joins this thread while holding it.
                    let _q = shared.lock();
                    shared.sweeping.store(false, Ordering::Release);
                    shared.wake.notify_all();
                }));
            }
            // Finishes are flushed in passing: losing one to a power cut only repeats a check.
            if q.dirty && flushed.elapsed() > Duration::from_secs(1) {
                q.dirty = false;
                if let Some(file) = q.journal.handle() {
                    drop(q);
                    let _ = file.sync_data();
                    flushed = Instant::now();
                    continue;
                }
            }
            if q.dirty {
                wait = wait.min(Duration::from_secs(1));
            }
            drop(self.wake.wait_timeout(q, wait).unwrap());
        }
        sweeper.map(JoinHandle::join);
    }

    fn all_held(&self) -> bool {
        let trees = self.trees.lock().unwrap();
        !trees.running.is_empty() && trees.running.keys().all(|id| trees.held(*id))
    }

    /// Progress, running time, and engines that stopped getting anywhere.
    fn sample(&self, passed: f64) {
        let running: Vec<(u64, Option<PathBuf>)> = self.lock().items.values()
            .filter(|i| i.rec.state == State::Running && i.live.is_some()).map(|i| (i.rec.id, i.rec.work.clone())).collect();
        for (id, folder) in running {
            let tree = {
                let trees = self.trees.lock().unwrap();
                match trees.running.get(&id) {
                    Some(slot) if !trees.held(id) => slot.tree.clone(),
                    _ => continue,
                }
            };
            let (usage, now) = (tree.usage(), folder.and_then(|f| progress(&f)));
            let mut q = self.lock();
            let (stuck, attempts) = (q.settings.stuck_seconds, q.settings.attempts);
            let Some(item) = q.items.get_mut(&id) else { continue };
            let Some(live) = item.live.as_mut().filter(|_| item.rec.state == State::Running) else { continue };
            item.active += passed;
            let news = now.is_some_and(|(part, phase)| {
                let new = item.progress != Some(part) || item.phase != phase;
                (item.progress, item.phase) = (Some(part), phase);
                new
            });
            let quiet = item.active - live.moved;
            // A waiting program still ticks over, so ignore less than a hundredth of one core.
            if news || usage.io != live.usage.io || usage.cpu_seconds - live.usage.cpu_seconds > (quiet * 0.01).max(0.02) {
                (live.usage, live.moved) = (usage, item.active);
            } else if stuck > 0. && quiet > stuck && live.stop.is_none() {
                live.stop = Some(Stop::Stuck);
                let more = item.rec.failures + 1 < attempts;
                item.rec.message = format!("Nothing happened for {quiet:.0} seconds, so it was stopped.{}", if more { " It will try again." } else { "" });
                tree.kill();
            }
            if item.job.time_limit_seconds.is_some_and(|limit| item.active > limit) && live.stop.is_none() {
                live.stop = Some(Stop::Limit);
                tree.kill();
            }
            if news {
                self.tell(&mut q, id, "progress");
            }
        }
    }

    /// Start everything that fits, and return how long until something else may be due.
    fn start_ready(self: &Arc<Self>, q: &mut Inner) -> Duration {
        let long = Duration::from_secs(3600);
        let (mut checked, mut wait) = (false, long);
        while !q.closing && !q.unsaved && !q.waiting.is_empty() {
            let now = now_ms();
            let mut load = plan::Load::default();
            for item in q.items.values().filter(|i| i.rec.state == State::Running) {
                load.add(&item.job.kind);
            }
            if load.total >= q.settings.total {
                return wait;
            }
            // Asked once, so a long list never holds the lock a busy signal needs.
            let barred: Vec<Kind> = {
                let trees = self.trees.lock().unwrap();
                KINDS.into_iter().filter(|k| trees.busy(&[*k]) == Busy::Suspend).collect()
            };
            let picked = {
                let ready: Vec<_> = q.waiting.iter().map(|id| &q.items[id])
                    .filter(|i| {
                        if i.rec.retry_ms > now {
                            wait = wait.min(Duration::from_millis(i.rec.retry_ms - now));
                        }
                        i.rec.retry_ms <= now && i.after.is_none() && !i.job.kind.iter().any(|k| barred.contains(k))
                    })
                    .map(|i| plan::Waiting { id: i.rec.id, kinds: &i.job.kind, group: &i.job.group, priority: i.rec.priority as u64, queued_ms: i.rec.queued_ms })
                    .collect();
                plan::pick(&ready, &load, &q.settings, &q.turns, now)
            };
            let Some(id) = picked else { return wait };
            if !std::mem::replace(&mut checked, true) && self.short_of_space(q) {
                return wait.min(Duration::from_secs(5));
            }
            let floor = q.settings.keep_free_bytes;
            let item = q.items.get_mut(&id).unwrap();
            if item.live.is_none() && item.job.output.as_ref().is_some_and(|o| cache::free_space(o).is_ok_and(|free| free < floor)) {
                item.rec.retry_ms = now + 5000;
                if item.rec.message != LOW_THERE {
                    item.rec.message = LOW_THERE.into();
                    self.tell(q, id, "waiting");
                }
                continue;
            }
            if !self.start(q, id) {
                return Duration::from_secs(2);
            }
        }
        wait
    }

    fn short_of_space(&self, q: &mut Inner) -> bool {
        let Ok(free) = cache::free_space(&self.root) else { return false };
        let floor = q.settings.keep_free_bytes;
        if free >= floor {
            if q.low.take().is_some() {
                q.emit(json!({"event": "disk", "low": false, "free_bytes": free, "message": "There is enough disk space again."}));
            }
            return false;
        }
        if !q.entries.is_empty() && q.sweep.is_none() && !self.sweeping.load(Ordering::Acquire) {
            self.evict(q, None, floor - free);
        }
        if q.low.replace(free).is_none() {
            q.emit(json!({"event": "disk", "low": true, "free_bytes": free, "keep_free_bytes": floor,
                "message": "The disk is nearly full. Waiting jobs start again once there is room."}));
        }
        true
    }

    fn start(self: &Arc<Self>, q: &mut Inner, id: u64) -> bool {
        q.served = (q.served + 1).max(now_ms());
        let (served, group) = (q.served, q.items[&id].job.group.clone());
        if q.turns.len() > 10_000 {
            q.turns.retain(|_, t| *t + 86_400_000 > served);
        }
        q.turns.insert(group, served);
        let item = q.items.get_mut(&id).unwrap();
        if item.live.is_some() {
            // Paused earlier and still in memory: let it go on.
            q.set_state(id, State::Running);
            q.save_job(id, false);
            if let Some(slot) = self.trees.lock().unwrap().running.get_mut(&id) {
                slot.paused = false;
            }
            q.rest(&self.trees);
            if q.items[&id].live.as_ref().is_some_and(|l| !l.disturbed) {
                self.tell(q, id, "continued");
            }
            return true;
        }
        let before = item.rec.clone();
        let rec = &mut item.rec;
        rec.attempt += 1;
        rec.started_ms = now_ms();
        rec.message.clear();
        (item.active, item.progress, item.phase) = (0., None, String::new());
        q.set_state(id, State::Running);
        if !q.save_job(id, false) {
            q.items.get_mut(&id).unwrap().rec = before;
            q.set_state(id, State::Queued);
            return false;
        }
        let item = q.items.get_mut(&id).unwrap();
        item.live = Some(Live::default());
        let (job, shared) = (item.job.clone(), self.clone());
        std::thread::spawn(move || {
            let end = shared.run(id, &job);
            shared.finish(id, end);
        });
        true
    }
}
