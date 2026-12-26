//! Which waiting job goes next. Plain decisions, no side effects.
//!
//! Every wait of `aging_ms` lifts a job one step of priority, up to the top one, and
//! at the same step groups take turns by who was served longest ago. A new arrival can
//! never have an earlier turn than a job already waiting at the top, so nothing starves.
use crate::job::{Kind, Settings};
use std::collections::{BTreeMap, HashMap};

pub struct Waiting<'a> {
    pub id: u64,
    pub kinds: &'a [Kind],
    pub group: &'a str,
    pub priority: u64,
    pub queued_ms: u64,
}

#[derive(Default)]
pub struct Load {
    pub kinds: BTreeMap<Kind, u32>,
    pub total: u32,
}
impl Load {
    pub fn add(&mut self, kinds: &[Kind]) {
        self.total += 1;
        for k in kinds {
            *self.kinds.entry(*k).or_default() += 1;
        }
    }
    fn full(&self, settings: &Settings, kind: Kind) -> bool {
        self.kinds.get(&kind).copied().unwrap_or(0) >= settings.limit(kind)
    }
}

const TOP: u64 = 3;

pub fn pick(waiting: &[Waiting], load: &Load, settings: &Settings, turns: &HashMap<String, u64>, now: u64) -> Option<u64> {
    if load.total >= settings.total {
        return None;
    }
    let aging = (settings.aging_seconds * 1000.).max(1.) as u64;
    let level = |w: &Waiting| (w.priority + now.saturating_sub(w.queued_ms) / aging).min(TOP);
    // A group never served takes its turn from when its job arrived.
    let rank = |w: &Waiting| (TOP - level(w), turns.get(w.group).map_or(w.queued_ms, |t| (*t).max(w.queued_ms)), w.queued_ms, w.id);
    let fits = |w: &Waiting| !w.kinds.iter().any(|k| load.full(settings, *k));
    // Work that needs two kinds together would lose each one to smaller jobs forever.
    // Once it is first in line at the top step, what it needs is kept free for it.
    // Never for work that needs a kind that is switched off: that would hold up the rest for good.
    let first = waiting.iter().filter(|w| settings.off(w.kinds).is_none()).min_by_key(|w| rank(w))?;
    let kept: &[Kind] = if level(first) == TOP && !fits(first) { first.kinds } else { &[] };
    waiting.iter().filter(|w| fits(w) && !w.kinds.iter().any(|k| kept.contains(k))).min_by_key(|w| rank(w)).map(|w| w.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job<'a>(id: u64, kinds: &'a [Kind], group: &'a str, priority: u64, queued_ms: u64) -> Waiting<'a> {
        Waiting { id, kinds, group, priority, queued_ms }
    }
    /// One simulated slot per kind; each job lasts `length` ms, and `arrive` adds new ones each step.
    fn wait_of_first(length: u64, first: Waiting<'static>, mut arrive: impl FnMut(u64, u64) -> Vec<Waiting<'static>>) -> u64 {
        let settings = Settings { total: 4, limits: [(Kind::Decode, 1), (Kind::Render, 1), (Kind::Gpu, 1)].into(), aging_seconds: 10., ..Settings::default() };
        let (id, mut first, mut waiting, mut turns, mut running, mut next) = (first.id, Some(first), vec![], HashMap::new(), Vec::<(u64, &[Kind])>::new(), 1000);
        for now in (0..10_000_000).step_by(100) {
            running.retain(|r| r.0 > now);
            waiting.extend(first.take_if(|w| w.queued_ms <= now));
            for w in arrive(now, next) { next = next.max(w.id + 1); waiting.push(w) }
            loop {
                let mut load = Load::default();
                running.iter().for_each(|r| load.add(r.1));
                let Some(p) = pick(&waiting, &load, &settings, &turns, now) else { break };
                if p == id { return now }
                let w = waiting.swap_remove(waiting.iter().position(|w| w.id == p).unwrap());
                turns.insert(w.group.to_string(), now);
                running.push((now + length, w.kinds));
            }
        }
        panic!("starved");
    }

    #[test]
    fn low_priority_survives_an_endless_urgent_stream() {
        // Two urgent jobs arrive for every one that can run.
        let waited = wait_of_first(1000, job(1, &[Kind::Render], "a", 0, 0),
            |now, n| if now % 500 == 0 { vec![job(n, &[Kind::Render], "a", 3, now)] } else { vec![] });
        println!("low waited {waited} ms against endless urgent work, aging 10 s");
        assert!((20_000..40_000).contains(&waited), "{waited}");
        // The same from ever new groups, which have never had a turn.
        let waited = wait_of_first(1000, job(1, &[Kind::Render], "a", 0, 0),
            |now, n| if now % 500 == 0 { vec![job(n, &[Kind::Render], Box::leak(n.to_string().into_boxed_str()), 3, now)] } else { vec![] });
        assert!(waited < 70_000, "{waited}");
    }

    #[test]
    fn work_needing_two_kinds_is_not_starved_by_either() {
        // Render and GPU jobs overlap, so both are never free together by luck.
        let waited = wait_of_first(1000, job(1, &[Kind::Render, Kind::Gpu], "a", 1, 200), |now, n| {
            let mut plenty = Vec::new();
            // Always two of each in line, and the two kinds half a second out of step.
            if now % 500 == 0 { plenty.push(job(n, &[Kind::Render], "b", 1, now)) }
            if now % 500 == 100 { plenty.push(job(n, &[Kind::Gpu], "c", 1, now)) }
            plenty
        });
        println!("a render and GPU job waited {waited} ms");
        assert!((1000..60_000).contains(&waited), "{waited}");
    }

    #[test]
    fn a_full_kind_does_not_hold_up_others_and_groups_take_turns() {
        let settings = Settings { total: 9, limits: [(Kind::Decode, 1), (Kind::Render, 1)].into(), ..Settings::default() };
        let mut load = Load::default();
        load.add(&[Kind::Render]);
        let list = [job(1, &[Kind::Render], "a", 3, 0), job(2, &[Kind::Decode], "a", 0, 5)];
        assert_eq!(pick(&list, &load, &settings, &HashMap::new(), 10), Some(2));
        // A batch of 500 arrived first; the small project still gets every second place.
        let mut list: Vec<_> = (1..=500).map(|i| job(i, &[Kind::Decode], "big", 1, 0)).chain((501..=505).map(|i| job(i, &[Kind::Decode], "small", 1, 1))).collect();
        let (mut turns, mut order) = (HashMap::new(), Vec::new());
        for now in 2..14 {
            let id = pick(&list, &Load::default(), &settings, &turns, now).unwrap();
            let w = list.remove(list.iter().position(|w| w.id == id).unwrap());
            turns.insert(w.group.to_string(), now);
            order.push(id);
        }
        assert_eq!(order, [1, 501, 2, 502, 3, 503, 4, 504, 5, 505, 6, 7]);
    }
}
