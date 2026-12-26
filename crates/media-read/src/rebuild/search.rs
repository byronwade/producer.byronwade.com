//! Finds which stretches of which sources could be on screen, then the cheapest way to
//! explain the whole video with them. Works on the steady grid, not on exact frames.
use super::small::{Bank, Crop, Resample, DESC, DH, DW, GRID, TH, THUMB, TW};
use std::collections::HashMap;

/// Look for matches four times a second.
pub const STEP: usize = 3;
/// What an unexplained moment costs. True matches cost far less, unrelated pictures more.
const NONE: f32 = 0.45;
const SWITCH: f32 = 0.5;
const REACH: usize = 10 * GRID as usize;

/// A source playing along a straight line: source time = speed * time + at.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub source: usize,
    pub crop: Crop,
    pub speed: f64,
    pub at: f64,
}

impl Line {
    pub fn source_time(&self, time: f64) -> f64 {
        self.speed * time + self.at
    }
    fn key(&self) -> Key {
        let c = self.crop;
        let q = |v: f64| (v * 1000.).round() as i64;
        (self.source, [q(c.x), q(c.y), q(c.w), q(c.h), c.flip as i64], (self.speed * 50.).round() as i64, (self.at * GRID).round() as i64)
    }
}

/// Search copies of every source for one way of framing it.
pub struct Set {
    pub crops: Vec<Crop>,
    pub banks: Vec<Bank>,
}

impl Set {
    pub fn new(thumbs: &[Vec<u8>], crops: Vec<Crop>) -> Self {
        let banks = parallel(thumbs.len(), |s| {
            let small = Resample::new(TW, TH, crops[s], DW, DH);
            let mut bank = Bank::default();
            thumbs[s].chunks_exact(THUMB).for_each(|t| bank.push(&small.run(t)));
            bank
        });
        Self { crops, banks }
    }
    /// The cost of showing a line at one moment, if the source reaches that far.
    pub fn cost(&self, finished: &Bank, line: &Line, step: usize) -> Option<f32> {
        let bank = &self.banks[line.source];
        let i = (line.source_time(step as f64 / GRID) * GRID).round();
        if i < 0. || i >= bank.len() as f64 {
            return None;
        }
        // Black fits everything, so leaving it unexplained is a little cheaper.
        Some(if finished.scale[step] == 0. { NONE + 0.1 } else { 1. - finished.like(step, bank, i as usize) })
    }
}

pub fn parallel<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4)).min(count);
    let mut all: Vec<(usize, T)> = std::thread::scope(|s| {
        let team: Vec<_> = (0..threads).map(|_| s.spawn(|| {
            let mut mine = Vec::new();
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= count {
                    return mine;
                }
                mine.push((i, work(i)));
            }
        })).collect();
        team.into_iter().flat_map(|t| t.join().expect("a worker stopped")).collect()
    });
    all.sort_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}

/// One place in a source that looks like one moment of the finished video.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub step: usize,
    pub source: usize,
    pub frame: usize,
    pub score: f32,
    /// Found from this moment alone, not from a run of moments.
    pub single: bool,
}

/// The best few, no two of them close together.
fn peaks(scores: &[f32], ends: &[usize], keep: usize, out: &mut Vec<(usize, usize, f32)>) {
    out.clear();
    let mut start = 0;
    for (source, end) in ends.iter().enumerate() {
        for (n, part) in scores[start..*end].chunks(6).enumerate() {
            let mut best = (0, f32::MIN);
            for (i, s) in part.iter().enumerate() {
                if *s > best.1 {
                    best = (i, *s);
                }
            }
            if out.len() < keep || best.1 > out[out.len() - 1].2 {
                let frame = n * 6 + best.0;
                match out.iter().position(|o| o.0 == source && o.1.abs_diff(frame) < 4) {
                    Some(i) if out[i].2 >= best.1 => continue,
                    Some(i) => { out.remove(i); }
                    None => {}
                }
                out.push((source, frame, best.1));
                out.sort_by(|a, b| b.2.total_cmp(&a.2));
                out.truncate(keep);
            }
        }
        start = *end;
    }
}

/// Compare chosen moments with every source frame. Neighboring moments are added up along
/// normal speed, which finds the right place even when single frames look alike.
pub fn hits(finished: &Bank, set: &Set, steps: &[usize]) -> Vec<Hit> {
    let mut ends = Vec::new();
    let total = set.banks.iter().fold(0, |sum, b| {
        ends.push(sum + b.len());
        sum + b.len()
    });
    if total == 0 {
        return Vec::new();
    }
    const PART: usize = 24;
    let found = parallel(steps.len().div_ceil(PART), |part| {
        let mine = &steps[part * PART..((part + 1) * PART).min(steps.len())];
        let mut rows: HashMap<usize, Vec<f32>> = HashMap::new();
        let (mut out, mut best, mut sum) = (Vec::new(), Vec::new(), vec![0f32; total]);
        for &step in mine {
            rows.retain(|s, _| *s + 2 * STEP >= step);
            for k in [-2i32, -1, 0, 1, 2] {
                let at = step as i32 + k * STEP as i32;
                if at < 0 || at as usize >= finished.len() || finished.scale[at as usize] == 0. {
                    continue;
                }
                rows.entry(at as usize).or_insert_with(|| {
                    let (d, scale) = (finished.get(at as usize), finished.scale[at as usize]);
                    set.banks.iter().flat_map(|b| {
                        b.data.chunks_exact(DESC).zip(&b.scale).map(move |(f, s)| super::small::dot(d, f) * s * scale)
                    }).collect()
                });
            }
            for reach in [0i32, 1, 2] {
                let used: Vec<i32> = (-reach..=reach).filter(|k| rows.contains_key(&((step as i32 + k * STEP as i32) as usize))).collect();
                if !used.contains(&0) || used.len() <= reach as usize {
                    continue;
                }
                sum.fill(0.);
                let mut start = 0;
                for end in &ends {
                    for k in &used {
                        let row = &rows[&((step as i32 + k * STEP as i32) as usize)][start..*end];
                        let shift = k * STEP as i32;
                        let (from, to) = (shift.max(0) as usize, (-shift).max(0) as usize);
                        if from.max(to) < row.len() {
                            sum[start + to..*end].iter_mut().zip(&row[from..]).for_each(|(s, r)| *s += r);
                        }
                    }
                    start = *end;
                }
                peaks(&sum, &ends, 4, &mut best);
                out.extend(best.iter().map(|b| Hit { step, source: b.0, frame: b.1, score: b.2 / used.len() as f32, single: reach == 0 }));
            }
        }
        out
    });
    found.into_iter().flatten().collect()
}

/// A line over the stretch where it is worth considering.
struct Piece {
    line: Line,
    key: usize,
    low: usize,
    costs: Vec<f32>,
}

/// A line, rounded: source, crop, speed and position.
type Key = (usize, [i64; 5], i64, i64);

#[derive(Default)]
pub struct Pool {
    pieces: Vec<Piece>,
    keys: HashMap<Key, (usize, Vec<usize>)>,
}

impl Pool {
    pub fn add(&mut self, finished: &Bank, set: &Set, line: Line, step: usize) {
        let count = self.keys.len();
        let (key, list) = self.keys.entry(line.key()).or_insert((count, Vec::new()));
        if list.iter().any(|i| (self.pieces[*i].low..self.pieces[*i].low + self.pieces[*i].costs.len()).contains(&step)) {
            return;
        }
        let walk = |steps: &mut dyn Iterator<Item = usize>| {
            let (mut costs, mut recent) = (Vec::new(), 0.35f32);
            for s in steps {
                let Some(c) = set.cost(finished, &line, s) else { break };
                recent += (c - recent) / 5.;
                costs.push(c);
                if recent > 0.6 {
                    break;
                }
            }
            costs
        };
        // Stop at a piece already known for the same line, so each moment is held once.
        let taken = |s: &usize| list.iter().any(|i| (self.pieces[*i].low..self.pieces[*i].low + self.pieces[*i].costs.len()).contains(s));
        let mut costs = walk(&mut (step.saturating_sub(REACH)..step).rev().take_while(|s| !taken(s)));
        let low = step - costs.len();
        costs.reverse();
        costs.extend(walk(&mut (step..(step + REACH).min(finished.len())).take_while(|s| !taken(s))));
        if costs.is_empty() {
            return;
        }
        list.push(self.pieces.len());
        self.pieces.push(Piece { line, key: *key, low, costs });
    }

    /// The cheapest path: which line, if any, explains each moment.
    pub fn path(&self, length: usize) -> Vec<(usize, usize, Option<Line>)> {
        let mut starts: Vec<Vec<usize>> = vec![Vec::new(); length + 1];
        for (i, p) in self.pieces.iter().enumerate() {
            starts[p.low].push(i);
        }
        const NOBODY: u32 = u32::MAX;
        // For each piece and moment, which piece came before.
        let mut back: Vec<Vec<u32>> = self.pieces.iter().map(|p| Vec::with_capacity(p.costs.len())).collect();
        let mut back_none: Vec<u32> = Vec::with_capacity(length);
        let mut live: Vec<(usize, f32)> = Vec::new();
        let mut none = 0f32;
        // Lines that ended at the last moment, so the same line can carry on for free.
        let mut ended: HashMap<usize, (usize, f32)> = HashMap::new();
        for (step, new) in starts.iter().enumerate().take(length) {
            let best = live.iter().copied().chain(ended.values().copied()).min_by(|a, b| a.1.total_cmp(&b.1));
            let (from, low) = match best {
                Some((i, c)) if c < none => (i as u32, c),
                _ => (NOBODY, none),
            };
            let mut next = Vec::with_capacity(live.len());
            let mut closing = HashMap::new();
            let fresh = new.iter().map(|i| {
                let same = ended.get(&self.pieces[*i].key).copied();
                same.map_or((*i, f32::MAX, NOBODY), |(p, c)| (*i, c, p as u32))
            });
            for (i, own, before) in live.iter().map(|(i, c)| (*i, *c, *i as u32)).chain(fresh) {
                let p = &self.pieces[i];
                let (total, before) = if own <= low + SWITCH { (own, before) } else { (low + SWITCH, from) };
                let total = total + p.costs[step - p.low];
                back[i].push(before);
                if step + 1 < p.low + p.costs.len() {
                    next.push((i, total));
                } else {
                    closing.insert(p.key, (i, total));
                }
            }
            let (total, before) = if none <= low + SWITCH { (none, NOBODY) } else { (low + SWITCH, from) };
            back_none.push(before);
            none = total + NONE;
            (live, ended) = (next, closing);
        }
        let last = live.iter().copied().chain(ended.values().copied()).min_by(|a, b| a.1.total_cmp(&b.1));
        let mut now = last.filter(|l| l.1 < none).map_or(NOBODY, |l| l.0 as u32);
        let mut runs: Vec<(usize, usize, u32)> = Vec::new();
        for step in (0..length).rev() {
            let key = |i: u32| if i == NOBODY { usize::MAX } else { self.pieces[i as usize].key };
            match runs.last_mut() {
                Some(r) if key(r.2) == key(now) => r.0 = step,
                _ => runs.push((step, step + 1, now)),
            }
            now = if now == NOBODY { back_none[step] } else {
                back[now as usize][step - self.pieces[now as usize].low]
            };
        }
        runs.reverse();
        runs.into_iter().map(|(a, b, i)| (a, b, (i != NOBODY).then(|| self.pieces[i as usize].line))).collect()
    }
}

/// A clip played faster, slower, backwards or frozen: hits that fall on one sloping line.
pub fn slope(hits: &[Hit], crops: &[Crop], from: usize, to: usize) -> Option<Line> {
    // Hits by moment, best first. Long stretches are thinned, since a line needs few points.
    let mut moments: Vec<Vec<&Hit>> = Vec::new();
    for h in hits.iter().filter(|h| h.single && (from..to).contains(&h.step)) {
        match moments.last_mut() {
            Some(m) if m[0].step == h.step => m.push(h),
            _ => moments.push(vec![h]),
        }
    }
    let every = moments.len().div_ceil(40).max(1);
    let moments: Vec<Vec<&Hit>> = moments.into_iter().step_by(every).collect();
    if moments.len() < 5 {
        return None;
    }
    let mut best: Option<(f64, Line)> = None;
    for (i, first) in moments.iter().enumerate() {
        for second in moments[i + 1..].iter().filter(|m| m[0].step >= first[0].step + 3 * STEP) {
            for (a, b) in first.iter().flat_map(|a| second.iter().map(move |b| (a, b))).filter(|(a, b)| a.source == b.source) {
                let speed = (b.frame as f64 - a.frame as f64) / (b.step - a.step) as f64;
                if speed.abs() > 8. {
                    continue;
                }
                let line = Line { source: a.source, crop: crops[a.source], speed, at: (a.frame as f64 - speed * a.step as f64) / GRID };
                let reach = 1.6 * speed.abs().max(1.);
                // Each moment counts once, by its best hit on the line. Runners-up count less.
                let score: f64 = moments.iter().map(|m| {
                    m.iter().filter(|h| h.source == a.source).map(|h| {
                        let miss = (line.source_time(h.step as f64 / GRID) * GRID - h.frame as f64).abs() / reach;
                        (1. - miss).max(0.) * (-10. * (m[0].score - h.score) as f64).exp()
                    }).fold(0., f64::max)
                }).sum();
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, line));
                }
            }
        }
    }
    best.filter(|b| b.0 > 0.5 * moments.len() as f64).map(|b| b.1)
}
