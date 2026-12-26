//! An edit list on whole frames. Clips point into the untouched recordings and keep spare
//! footage on both sides, so every cut can still be moved.
use crate::{input::Take, number, round, Result};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate(pub i64, pub i64);

impl Rate {
    pub fn fps(self) -> f64 {
        self.0 as f64 / self.1 as f64
    }
    pub fn time(self, frame: i64) -> f64 {
        frame as f64 * self.1 as f64 / self.0 as f64
    }
    /// The epsilon keeps a time that is already on a frame from moving to its neighbor.
    pub fn floor(self, t: f64) -> i64 {
        (t * self.fps() + 1e-3).floor() as i64
    }
    pub fn ceil(self, t: f64) -> i64 {
        (t * self.fps() - 1e-3).ceil() as i64
    }
    pub fn nearest(self, t: f64) -> i64 {
        (t * self.fps()).round() as i64
    }
    /// The rate asked for, else that of the recordings, else 30.
    pub fn choose(config: &Value, takes: &[Take]) -> Result<Rate> {
        let (n, d) = crate::input::rate(&config["fps"])?.or_else(|| takes.iter().find_map(|t| t.fps)).unwrap_or((30, 1));
        Ok(Rate(n, d))
    }
}

/// Room kept around words, and spare footage kept around clips.
#[derive(Clone, Copy)]
pub struct Margins {
    pub before: f64,
    pub after: f64,
    pub handle: f64,
}
impl Margins {
    pub fn read(config: &Value) -> Result<Margins> {
        Ok(Margins {
            before: number(config, "room_before", 0.12, 0., 3.)?,
            after: number(config, "room_after", 0.25, 0., 3.)?,
            handle: number(config, "handle_seconds", 1., 0., 30.)?,
        })
    }
}

/// When a run of words starts and ends, whoever says them.
pub fn span(take: &Take, first: usize, last: usize) -> (f64, f64) {
    (take.words[first].start, take.words[first..=last].iter().map(|x| x.end).fold(0., f64::max))
}

/// Source frames that hold these words with some room, without touching the words on either
/// side and without a flash of the next shot.
pub fn around(take: &Take, first: usize, last: usize, m: &Margins, rate: Rate) -> (i64, i64) {
    let w = &take.words;
    let (start, end) = span(take, first, last);
    let before = first.checked_sub(1).map_or(0., |k| take.heard[k]).min(start);
    let after = w[last + 1..].iter().map(|x| x.start).find(|s| *s >= end).unwrap_or(take.duration);
    let mut from = (start - m.before).max(before);
    let mut to = (end + m.after).min(after).min(take.duration);
    if let Some(cut) = take.shots.iter().rev().find(|s| **s <= start).filter(|s| **s > from) {
        from = *cut;
    }
    if let Some(cut) = take.shots.iter().find(|s| **s >= end).filter(|s| **s < to) {
        to = *cut;
    }
    // Prefer whole frames inside the free space. When there is none, keep the word whole.
    let a = if rate.time(rate.floor(from)) >= before - 1e-6 { rate.floor(from) } else { rate.ceil(from).min(rate.floor(start)) };
    let b = if rate.time(rate.ceil(to)) <= after.min(take.duration) + 1e-6 { rate.ceil(to) } else { rate.floor(to).max(rate.ceil(end)) };
    let end = rate.floor(take.duration);
    let a = a.min(end - 1).max(0);
    (a, b.min(end).max(a + 1))
}

/// Neighbors in a recording can share the quiet between them. Split it, so no moment plays twice.
/// Where words leave no whole frame free, one frame stays shared rather than clipping a word.
pub fn untangle(pieces: &mut [Piece], takes: &[Take], rate: Rate) {
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|i| (pieces[*i].take, pieces[*i].from));
    for pair in order.windows(2) {
        let (a, b) = (&pieces[pair[0]], &pieces[pair[1]]);
        if a.take != b.take || a.to <= b.from || a.to >= b.to {
            continue;
        }
        let t = &takes[a.take];
        let quiet = |f: &i64| {
            let at = rate.time(*f);
            t.words.partition_point(|w| w.start < at - 0.002).checked_sub(1).is_none_or(|k| t.heard[k] <= at + 0.002)
        };
        let middle = (a.to + b.from) / 2;
        // Anything longer than the room around words is speech that really overlaps.
        let cut = (b.from.max(a.from + 1)..=a.to).take(1000).filter(quiet).min_by_key(|f| (f - middle).abs());
        if let Some(cut) = cut {
            pieces[pair[0]].to = cut;
            pieces[pair[1]].from = cut;
        }
    }
}

/// Frames that are played more than once.
pub fn twice(pieces: &[Piece]) -> i64 {
    let mut spans: Vec<_> = pieces.iter().map(|p| (p.take, p.from, p.to)).collect();
    spans.sort_unstable();
    let (mut total, mut last) = (0, (usize::MAX, 0));
    for (take, from, to) in spans {
        let seen = if take == last.0 { last.1 } else { from };
        total += (seen.min(to) - from).max(0);
        last = (take, seen.max(to));
    }
    total
}

#[derive(Clone, Debug)]
pub struct Piece {
    pub take: usize,
    /// Source frames, first and one past the last.
    pub from: i64,
    pub to: i64,
    pub reason: String,
    pub about: Value,
}

pub struct Timeline {
    pub rate: Rate,
    pub handle: f64,
    pub at: i64,
    pub clips: Vec<Value>,
    pub gaps: Vec<Value>,
    /// Clips with less spare footage than asked for.
    pub short: usize,
    links: usize,
}

impl Timeline {
    pub fn new(rate: Rate, handle: f64) -> Timeline {
        Timeline { rate, handle, at: 0, clips: vec![], gaps: vec![], short: 0, links: 0 }
    }

    /// Put a piece at the end as linked picture and sound. Returns the pair's number.
    pub fn push(&mut self, takes: &[Take], p: &Piece) -> usize {
        let t = &takes[p.take];
        self.links += 1;
        let (from, to) = (self.rate.time(p.from), self.rate.time(p.to));
        let spare = (from.min(self.handle), (t.duration - to).clamp(0., self.handle));
        self.short += (spare.0.min(spare.1) < self.handle - 0.05) as usize;
        for (track, _) in [("V1", t.media.video), ("A1", t.media.audio)].into_iter().filter(|x| x.1.is_some()) {
            self.clips.push(json!({
                "id": format!("{track}-{}", self.links), "link": self.links, "track": track, "take": t.id, "source": t.file,
                "in": fine(from), "out": fine(to), "at": fine(self.rate.time(self.at)), "duration": fine(to - from),
                "at_frame": self.at, "frames": p.to - p.from,
                "handles": {"before": round(spare.0), "after": round(spare.1)}, "reason": p.reason, "about": p.about,
            }));
        }
        self.at += p.to - p.from;
        self.links
    }

    pub fn gap(&mut self, seconds: f64, reason: &str) {
        let frames = self.rate.ceil(seconds).max(1);
        self.gaps.push(json!({"at": fine(self.rate.time(self.at)), "duration": fine(self.rate.time(frames)), "at_frame": self.at, "frames": frames, "reason": reason}));
        self.at += frames;
    }

    pub fn json(&self) -> Value {
        json!({"fps": [self.rate.0, self.rate.1], "frames": self.at, "duration": fine(self.rate.time(self.at)), "clips": self.clips, "gaps": self.gaps})
    }
}

/// Microseconds. Milliseconds are too coarse to name a frame at some rates.
pub fn fine(t: f64) -> f64 {
    (t * 1e6).round() / 1e6
}

/// Let cuts land on the beat by moving the end of each piece into silence, never into a word.
/// Returns how many cuts are now on a beat.
pub fn to_beats(pieces: &mut [Piece], takes: &[Take], beats: &[f64], rate: Rate, reach: f64) -> usize {
    let (mut at, mut hits) = (0i64, 0);
    let count = pieces.len();
    let starts: std::collections::BTreeSet<(usize, i64)> = pieces.iter().map(|p| (p.take, p.from)).collect();
    for p in pieces.iter_mut().take(count.saturating_sub(1)) {
        let t = &takes[p.take];
        let (from, to) = (rate.time(p.from), rate.time(p.to));
        let i = t.words.partition_point(|w| w.start < to - 1e-6);
        let spoken = t.words[..i].iter().rev().take(12).map(|w| w.end).fold(from, f64::max);
        let free = t.words.get(i).map_or(t.duration, |w| w.start);
        let next_shot = t.shots.iter().find(|s| **s >= to - 1e-6).copied().unwrap_or(f64::MAX);
        let low = rate.ceil(spoken).max(rate.ceil(to - reach)).max(p.from + 1);
        let next_piece = starts.range((p.take, p.to)..=(p.take, i64::MAX)).next().map_or(i64::MAX, |s| s.1);
        let high = rate.floor(free.min(next_shot)).min(rate.floor(to + reach)).min(next_piece);
        let end = at + p.to - p.from;
        let k = beats.partition_point(|b| rate.nearest(*b) < end);
        let near = [k.checked_sub(1), Some(k)].into_iter().flatten().filter_map(|k| beats.get(k)).map(|b| p.to + rate.nearest(*b) - end);
        if let Some(best) = near.filter(|f| (low..=high).contains(f)).min_by_key(|f| (f - p.to).abs()) {
            if best != p.to {
                p.reason += &format!(" The end moved {:.0} ms to land on a beat.", rate.time(best - p.to) * 1000.);
            }
            p.to = best;
            hits += 1;
        }
        at += p.to - p.from;
    }
    hits
}
