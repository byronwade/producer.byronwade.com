//! The event stream. Readers block until something changes, so nothing has to poll.
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, Weak},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Inner {
    waiting: VecDeque<Arc<Value>>,
    closed: bool,
    behind: bool,
}
#[derive(Default)]
pub(crate) struct Feed {
    inner: Mutex<Inner>,
    ready: Condvar,
}

/// Far more than an interface that is reading at all will ever leave waiting.
const MOST: usize = 20_000;

fn progress_of(event: &Value) -> Option<&Value> {
    (event["event"] == "job" && event["change"] == "progress").then(|| &event["job"]["id"])
}

impl Feed {
    /// Only the newest progress of a job is kept for a slow reader. Other events are never dropped:
    /// a reader that falls far behind gets a whole new snapshot instead.
    pub fn push(&self, event: &Arc<Value>) {
        let mut inner = self.inner.lock().unwrap();
        let reply = event["event"] == "reply"; // answers one command, so no snapshot replaces it
        if inner.behind && !reply {
            return;
        }
        if let Some(id) = progress_of(event) {
            // Search only back to the job's last change of state, so order is kept.
            let old = inner.waiting.iter().rposition(|e| e["event"] == "job" && e["job"]["id"] == *id);
            if let Some(old) = old.filter(|i| progress_of(&inner.waiting[*i]).is_some()) {
                inner.waiting[old] = event.clone();
                return;
            }
        }
        if inner.waiting.len() >= MOST && !reply {
            inner.waiting.retain(|e| e["event"] == "reply");
            inner.behind = true;
        } else {
            inner.waiting.push_back(event.clone());
        }
        self.ready.notify_one();
    }
    pub fn restart(&self, snapshot: Value) {
        let mut inner = self.inner.lock().unwrap();
        inner.behind = false;
        inner.waiting.push_front(Arc::new(snapshot));
        self.ready.notify_one();
    }
    pub fn close(&self) {
        self.inner.lock().unwrap().closed = true;
        self.ready.notify_all();
    }
}

type Snapshot = Box<dyn Fn(&Feed) + Send + Sync>;

/// One reader's own copy of the stream. The first event is always a full snapshot.
pub struct Events {
    pub(crate) feed: Arc<Feed>,
    pub(crate) snapshot: Snapshot,
}

impl Events {
    /// The next event, or None once the queue has closed or `wait` has passed.
    pub fn next(&self, wait: Option<Duration>) -> Option<Arc<Value>> {
        let until = wait.map(|w| Instant::now() + w);
        let mut inner = self.feed.inner.lock().unwrap();
        loop {
            if inner.behind {
                drop(inner);
                (self.snapshot)(&self.feed);
                inner = self.feed.inner.lock().unwrap();
            }
            if let Some(event) = inner.waiting.pop_front() {
                return Some(event);
            }
            if inner.closed {
                return None;
            }
            inner = match until {
                None => self.feed.ready.wait(inner).unwrap(),
                Some(t) => {
                    let left = t.checked_duration_since(Instant::now())?;
                    self.feed.ready.wait_timeout(inner, left).unwrap().0
                }
            };
        }
    }
}

/// Everyone listening. Readers that were dropped fall out by themselves.
#[derive(Default)]
pub(crate) struct Listeners(Vec<Weak<Feed>>);
impl Listeners {
    pub fn add(&mut self, feed: &Arc<Feed>) {
        self.0.push(Arc::downgrade(feed));
    }
    pub fn send(&mut self, event: Value) {
        let event = Arc::new(event);
        self.0.retain(|f| f.upgrade().inspect(|f| f.push(&event)).is_some());
    }
    pub fn close(&mut self) {
        self.0.drain(..).filter_map(|f| f.upgrade()).for_each(|f| f.close());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_slow_reader_loses_only_old_progress_and_a_dead_one_costs_little() {
        let feed = Arc::new(Feed::default());
        let events = Events { feed: feed.clone(), snapshot: Box::new(|f| f.restart(json!({"event": "snapshot"}))) };
        let job = |change: &str, id: u64, n: u64| Arc::new(json!({"event": "job", "change": change, "job": {"id": id, "n": n}}));
        feed.push(&job("started", 1, 0));
        for n in 0..1000 { feed.push(&job("progress", 1, n)); feed.push(&job("progress", 2, n)) }
        feed.push(&job("finished", 1, 0));
        let seen: Vec<_> = std::iter::from_fn(|| events.next(Some(Duration::ZERO))).map(|e| (e["change"].as_str().unwrap().to_owned(), e["job"]["n"].as_u64().unwrap())).collect();
        assert_eq!(seen, [("started".into(), 0), ("progress".into(), 999), ("progress".into(), 999), ("finished".into(), 0)]);
        for n in 0..MOST as u64 + 5 { feed.push(&job("finished", n, 0)) }
        assert_eq!(events.next(None).unwrap()["event"], "snapshot");
        assert!(events.next(Some(Duration::ZERO)).is_none());
    }
}
