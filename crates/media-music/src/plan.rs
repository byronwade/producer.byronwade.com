//! Which bars to play. Every allowed join passes the same quality limits, then a search over
//! output time finds the smoothest path to every reachable length at once.
use crate::{grid::{median, Grid}, listen::{difference, Beat}, Result};
use std::collections::HashSet;

pub struct Rules {
    pub limit: f64,
    pub phrase: usize,
    pub strict: bool,
    pub section: usize,
    pub intro: usize,
    pub ending: usize,
    pub most_joins: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    /// The bar line where playing stops, and the one where it goes on.
    pub from: usize,
    pub to: usize,
    pub cost: f64,
}

/// One reachable length and the joins that make it.
pub struct Route {
    pub seconds: f64,
    pub cost: f64,
    pub joins: Vec<Join>,
}

pub struct Bars<'a> {
    pub grid: &'a Grid,
    pub sound: &'a [Beat],
    pub seconds: f64,
}

impl Bars<'_> {
    pub fn count(&self) -> usize {
        self.grid.downs.len()
    }
    pub fn time(&self, bar: usize) -> f64 {
        self.grid.beats[self.grid.downs[bar]]
    }
    fn beat_length(&self, k: usize) -> f64 {
        let b = &self.grid.beats;
        if k + 1 < b.len() { b[k + 1] - b[k] } else { b[k] - b[k - 1] }
    }
    /// How different the music is on the two sides of a bar line.
    pub fn step(&self, bar: usize) -> f64 {
        let k = self.grid.downs[bar];
        if k == 0 { 0. } else { difference(&self.sound[k - 1], &self.sound[k]) }
    }
    pub fn jump(&self, from: usize, to: usize) -> f64 {
        difference(&self.sound[self.grid.downs[from] - 1], &self.sound[self.grid.downs[to]])
    }
    /// The bar before and the bar after, each compared with its counterpart. One good match makes
    /// a join sound like a passage the track already has; the other still counts a little.
    pub fn context(&self, from: usize, to: usize) -> f64 {
        let d = &self.grid.downs;
        let (a, b) = (d[from], d[to]);
        let side = |n: usize, at: &dyn Fn(usize, usize) -> usize| {
            (0..n).map(|k| difference(&self.sound[at(a, k)], &self.sound[at(b, k)])).sum::<f64>() / n.max(1) as f64
        };
        let before = (a - d[from - 1]).min(b - d[to - 1]);
        let last = self.sound.len();
        let after = d.get(from + 1).map_or(last, |x| *x).min(a + 8) - a;
        let after = after.min(d.get(to + 1).map_or(last, |x| *x).min(b + 8) - b);
        let (x, y) = (side(before, &|p, k| p - 1 - k), side(after, &|p, k| p + k));
        0.75 * x.min(y) + 0.25 * x.max(y)
    }
    /// A join needs a steady beat and nearly the same tempo on both sides.
    fn steady(&self, from: usize, to: usize) -> bool {
        let (a, b) = (self.grid.downs[from], self.grid.downs[to]);
        // Averaged over a few beats, because a single gap also holds the error of the beat list.
        let over = |x: usize, y: usize| (self.grid.beats[y] - self.grid.beats[x]) / (y - x) as f64;
        let before = over(a.saturating_sub(4), a);
        let after = if b + 1 < self.grid.beats.len() { over(b, (b + 4).min(self.grid.beats.len() - 1)) } else { before };
        let near = |x: f64, y: f64, by: f64| (x / y).ln().abs() < by;
        near(before, after, 0.025) && [a - 1, a, b - 1, b].iter().all(|k| near(self.beat_length(*k), before, 0.15))
    }
}

pub fn joins(bars: &Bars, rules: &Rules, banned: &HashSet<(usize, usize)>) -> Vec<Vec<Join>> {
    const KEEP: usize = 32;
    let n = bars.count();
    let steps: Vec<f64> = (1..n).map(|b| bars.step(b)).collect();
    let mut ordinary = steps.clone();
    ordinary.sort_by(f64::total_cmp);
    let usual = ordinary.get(ordinary.len() * 9 / 10).copied().unwrap_or(0.);
    let last = (n - 1).saturating_sub(rules.ending.max(rules.section));
    (0..n).map(|from| {
        if from < rules.intro.max(1) || from + 1 > n {
            return vec![];
        }
        let mut list: Vec<Join> = (1..=last).filter(|to| *to != from && !banned.contains(&(from, *to))).filter_map(|to| {
            let moved = to.abs_diff(from);
            if (rules.strict && !moved.is_multiple_of(rules.phrase)) || !bars.steady(from, to) {
                return None;
            }
            // Never a bigger change of sound than the track's own bar lines make.
            if bars.jump(from, to) > usual.max(steps[from - 1]).max(steps[to - 1]) * 1.02 + 0.01 {
                return None;
            }
            let cost = bars.context(from, to);
            let phrase = if moved.is_multiple_of(rules.phrase) { 0. } else if moved.is_multiple_of(2) { 0.12 } else { 0.25 };
            (cost <= rules.limit).then_some(Join { from, to, cost: cost + phrase })
        }).collect();
        list.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        list.truncate(KEEP);
        list
    }).collect()
}

#[derive(Clone, Copy)]
struct State {
    time: f64,
    cost: f32,
    joins: u16,
    before: u32,
    join: Option<Join>,
}

const NONE: u32 = u32::MAX;

/// The best route to every reachable length up to `longest` seconds, shortest first.
/// `avoid` marks bars that must not be played.
pub fn routes(bars: &Bars, joins: &[Vec<Join>], rules: &Rules, avoid: &[bool], longest: f64) -> Result<Vec<Route>> {
    let n = bars.count();
    let tail = bars.seconds - bars.time(n - 1);
    let mut skipped = vec![0usize; n + 1];
    for b in 0..n {
        skipped[b + 1] = skipped[b] + avoid[b] as usize;
    }
    let playable = |a: usize, b: usize| skipped[b] == skipped[a];
    let start = rules.intro.max(1).min(n - 1);
    if !playable(0, start) || avoid[n - 1] || !playable((n - 1).saturating_sub(rules.ending), n) {
        return Err("The start or the ending of the track is in a part you asked to avoid. Both are always kept.".into());
    }
    let shortest = (1..n).map(|b| bars.time(b) - bars.time(b - 1)).fold(f64::MAX, f64::min);
    // Coarser steps on very long tracks keep memory level. The exact time travels with each state.
    let step = (longest * n as f64 / 1e6).max(0.02).min(shortest / 2.);
    // Counted in floating point, because a broken beat list can ask for more than any integer holds.
    if (longest / step + 2.) * n as f64 > 6e7 {
        return Err("This track and length are too long for one pass. Use a shorter track or length.".into());
    }
    let columns = (longest / step) as usize + 2;
    let mut table = vec![NONE; columns * n];
    let mut states: Vec<State> = Vec::new();
    let put = |table: &mut Vec<u32>, states: &mut Vec<State>, bar: usize, s: State| {
        let column = (s.time / step) as usize;
        if s.time > longest || column >= columns {
            return;
        }
        let cell = &mut table[column * n + bar];
        if *cell == NONE {
            *cell = states.len() as u32;
            states.push(s);
        } else if s.cost < states[*cell as usize].cost {
            states[*cell as usize] = s;
        }
    };
    put(&mut table, &mut states, start, State { time: bars.time(start), cost: 0., joins: 0, before: NONE, join: None });
    for column in 0..columns {
        for bar in 0..n - 1 {
            let id = table[column * n + bar];
            if id == NONE {
                continue;
            }
            let s = states[id as usize];
            if playable(bar, bar + 1) {
                put(&mut table, &mut states, bar + 1, State { time: s.time + bars.time(bar + 1) - bars.time(bar), before: id, join: None, ..s });
            }
            if s.joins as usize >= rules.most_joins {
                continue;
            }
            for j in &joins[bar] {
                // A whole section plays before the next join.
                let to = j.to + rules.section.max(1);
                if to < n && playable(j.to, to) {
                    let time = s.time + bars.time(to) - bars.time(j.to);
                    put(&mut table, &mut states, to, State { time, cost: s.cost + j.cost as f32 + 0.04, joins: s.joins + 1, before: id, join: Some(*j) });
                }
            }
        }
    }
    let mut out = Vec::new();
    for column in 0..columns {
        let mut id = table[column * n + n - 1];
        if id == NONE {
            continue;
        }
        let end = states[id as usize];
        let mut list = Vec::new();
        while id != NONE {
            let s = states[id as usize];
            list.extend(s.join);
            id = s.before;
        }
        list.reverse();
        out.push(Route { seconds: end.time + tail, cost: end.cost as f64, joins: list });
    }
    Ok(out)
}

/// The usual length of a bar.
pub fn bar_length(bars: &Bars) -> f64 {
    median((1..bars.count()).map(|b| bars.time(b) - bars.time(b - 1)).collect())
}
