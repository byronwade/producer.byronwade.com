//! A first shooting schedule. Locked choices always stay, and every conflict is listed.
use crate::{
    date::{clock, iso, parse, time, weekday, weekday_from, weekday_name, DAY},
    id, linked, list, number, only_keys, privacy::is_dash, text, words, Result, UNNAMED,
};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Light {
    Day,
    Any,
    Night,
}

struct Scene {
    id: String,
    heading: Option<String>,
    place: usize,
    location: usize,
    light: Light,
    minutes: i64,
    cast: Vec<usize>,
    /// The day it must stay on, and the time if that is locked too.
    lock: Option<(usize, Option<i64>)>,
    /// The last date worth trying when no last date was given, so nothing waits months to save a day.
    until: i64,
}

/// When a person or a set can be used.
struct Free {
    name: String,
    days: Vec<bool>,
    hours: Option<(i64, i64)>,
    rest: i64,
}

struct Rules {
    call: i64,
    prep: i64,
    longest: i64,
    rest: i64,
    travel: i64,
    reset: i64,
    meal: i64,
    meal_after: i64,
    sun: (i64, i64),
    dark: (i64, i64),
    price: Price,
}

/// What each thing costs the draft, in hundredths.
struct Price {
    travel: i64,
    day: i64,
    reset: i64,
    cast: i64,
}

struct Job {
    scenes: Vec<Scene>,
    people: Vec<Free>,
    places: Vec<Free>,
    locations: Vec<Free>,
    dates: Vec<i64>,
    /// Dates that are only here because a scene is locked to them.
    forced: Vec<bool>,
    rules: Rules,
    notes: Vec<String>,
}

#[derive(Clone, Copy)]
struct Strip {
    scene: usize,
    start: i64,
    end: i64,
}

#[derive(Default, Clone)]
struct Laid {
    strips: Vec<Strip>,
    meals: Vec<i64>,
    broken: i64,
    travel: i64,
    reset: i64,
    idle: i64,
}

type Plan = Vec<Vec<usize>>;

fn within(hours: Option<(i64, i64)>, start: i64, end: i64) -> bool {
    hours.is_none_or(|(from, to)| {
        let to = if to <= from { to + DAY } else { to };
        let first = start.rem_euclid(DAY);
        let first = if first < from && to > DAY { first + DAY } else { first };
        first >= from && first + end - start <= to
    })
}

impl Job {
    fn hours(&self, light: Light) -> Option<(i64, i64)> {
        match light {
            Light::Day => Some(self.rules.sun),
            Light::Night => Some(self.rules.dark),
            Light::Any => None,
        }
    }

    /// Minutes needed to get from one scene to the next.
    fn turn(&self, from: Option<usize>, to: usize) -> i64 {
        let Some(from) = from else { return 0 };
        let (a, b) = (&self.scenes[from], &self.scenes[to]);
        if a.location != b.location { self.rules.travel } else if a.place != b.place { self.rules.reset } else { 0 }
    }

    fn open(&self, scene: usize, day: usize) -> bool {
        let s = &self.scenes[scene];
        self.dates[day] <= s.until && self.places[s.place].days[day] && self.locations[s.location].days[day] && s.cast.iter().all(|c| self.people[*c].days[day])
    }

    /// A quick sum that rules out a day too full in any order.
    fn fits(&self, scenes: impl Iterator<Item = usize> + Clone) -> bool {
        let sum = |light: Option<Light>| scenes.clone().map(|s| &self.scenes[s]).filter(|s| light.is_none_or(|l| s.light == l)).map(|s| s.minutes).sum::<i64>();
        let spots = scenes.clone().fold(0u128, |bits, s| bits | 1 << (self.scenes[s].location % 128)).count_ones() as i64;
        let (r, wide) = (&self.rules, |(a, b): (i64, i64)| if b <= a { b + DAY - a } else { b - a });
        let work = sum(None) + (spots - 1).max(0) * r.travel;
        work + r.prep <= r.longest && sum(Some(Light::Day)) <= wide(r.sun) && sum(Some(Light::Night)) <= wide(r.dark)
    }

    fn walk(&self, order: &[usize], fixed: &[usize], start: i64, day: usize) -> Laid {
        let mut out = Laid::default();
        let (mut now, mut fed) = (start, start);
        let (mut free, mut fixed) = (order.iter().copied().peekable(), fixed.iter().copied().peekable());
        let mut last = None;
        while free.peek().is_some() || fixed.peek().is_some() {
            let plan = |now: i64, fed: i64, scene: usize| {
                let s = &self.scenes[scene];
                let mut at = now + self.turn(last, scene);
                let eat = last.is_some() && at + s.minutes - fed > self.rules.meal_after;
                if eat {
                    at += self.rules.meal;
                }
                if let Some((from, _)) = self.hours(s.light) {
                    if !within(self.hours(s.light), at, at + s.minutes) && at.rem_euclid(DAY) < from {
                        at += from - at.rem_euclid(DAY);
                    }
                }
                (at, eat)
            };
            // A free scene goes ahead of the next locked time only if it is truly done by then.
            let pinned = fixed.peek().map(|f| (*f, self.scenes[*f].lock.unwrap().1.unwrap()));
            let ahead = free.peek().map(|s| (*s, plan(now, fed, *s))).filter(|(s, (at, _))| {
                pinned.is_none_or(|(f, t)| at + self.scenes[*s].minutes + self.turn(Some(*s), f) <= t)
            });
            let (scene, at) = if let Some((s, (at, eat))) = ahead {
                free.next();
                if eat {
                    out.meals.push(now);
                    fed = now + self.rules.meal;
                }
                (s, at)
            } else {
                let (s, at) = pinned.unwrap();
                fixed.next();
                let need = now + self.turn(last, s);
                if last.is_some() && need > at {
                    out.broken += 1;
                }
                if last.is_some() && at - need >= self.rules.meal {
                    out.meals.push(now);
                    fed = now + self.rules.meal;
                }
                (s, at)
            };
            let s = &self.scenes[scene];
            let end = at + s.minutes;
            if last.is_none() {
                fed = at;
            } else {
                out.idle += (at - now - self.turn(last, scene)).max(0);
                if end - fed > self.rules.meal_after {
                    out.broken += 1;
                }
            }
            if let Some(l) = last {
                let l: &Scene = &self.scenes[l];
                out.travel += (l.location != s.location) as i64;
                out.reset += (l.location == s.location && l.place != s.place) as i64;
            }
            out.broken += !within(self.hours(s.light), at, end) as i64;
            for f in [&self.places[s.place], &self.locations[s.location]].into_iter().chain(s.cast.iter().map(|c| &self.people[*c])) {
                out.broken += (!f.days[day]) as i64 + (!within(f.hours, at, end)) as i64;
            }
            out.strips.push(Strip { scene, start: at, end });
            // After locked scenes that overlap, the unit leaves from the one that ends last.
            if end >= now {
                (now, last) = (end, Some(scene));
            }
        }
        let long = now - out.strips.first().map_or(now, |s| s.start) + self.rules.prep;
        out.broken += (long > self.rules.longest) as i64;
        out
    }

    /// The best order for one day, given where the unit was and where it goes next.
    fn lay(&self, scenes: &[usize], day: usize, earliest: i64, from: Option<usize>, next: &[usize]) -> Laid {
        let mut fixed: Vec<usize> = scenes.iter().copied().filter(|s| matches!(self.scenes[*s].lock, Some((_, Some(_))))).collect();
        fixed.sort_by_key(|s| (self.scenes[*s].lock.unwrap().1, *s));
        let mut free: Vec<usize> = scenes.iter().copied().filter(|s| !fixed.contains(s)).collect();
        let s = |i: &usize| &self.scenes[*i];
        free.sort_by(|a, b| (s(a).location, s(a).light, s(a).place, &s(a).cast, a).cmp(&(s(b).location, s(b).light, s(b).place, &s(b).cast, b)));
        let mut blocks: Vec<Vec<usize>> = Vec::new();
        for i in free {
            match blocks.last_mut() {
                Some(b) if s(&b[0]).location == s(&i).location => b.push(i),
                _ => blocks.push(vec![i]),
            }
        }
        let lights: BTreeSet<Light> = blocks.iter().flatten().map(|i| s(i).light).collect();
        let base = fixed.first().map_or(earliest, |f| earliest.min(s(f).lock.unwrap().1.unwrap()));
        let mut best: Option<((i64, i64, i64, i64), Laid)> = None;
        let mut attempt = |order: &[usize]| {
            let mut consider = |laid: Laid| {
                let first = laid.strips.first().map(|x| s(&x.scene).location);
                let last = laid.strips.last().map(|x| s(&x.scene).location);
                let arrive = (from.is_some() && first != from) as i64;
                let leave = (!next.is_empty() && !next.iter().any(|n| Some(s(n).location) == last)) as i64;
                let score = (laid.broken, laid.travel + arrive + leave, laid.reset, laid.idle);
                if best.as_ref().is_none_or(|b| score < b.0) {
                    best = Some((score, laid));
                }
            };
            let laid = self.walk(order, &fixed, base, day);
            // Waiting for dark is wasted time, so start later, as long as daylight still holds.
            let night = laid.strips.iter().position(|x| s(&x.scene).light == Light::Night);
            if let (Some(n), true) = (night, fixed.is_empty() && laid.idle > 0) {
                let before = &laid.strips[..n];
                let sun = before.iter().filter(|x| s(&x.scene).light == Light::Day).map(|x| self.rules.sun.1 - x.end).min().unwrap_or(DAY).max(0);
                let wait = if n == 0 { 0 } else { laid.strips[n].start - before[n - 1].end - self.turn(Some(before[n - 1].scene), laid.strips[n].scene) };
                if wait.min(sun) > 0 {
                    consider(self.walk(order, &fixed, base + wait.min(sun), day));
                }
            }
            consider(laid);
        };
        let count = blocks.len();
        let mut order: Vec<usize> = (0..count).collect();
        let mut tries = 0;
        loop {
            let line: Vec<usize> = order.iter().flat_map(|b| blocks[*b].iter().copied()).collect();
            attempt(&line);
            if lights.len() > 1 && count > 1 {
                let mut split = line;
                split.sort_by_key(|i| s(i).light);
                attempt(&split);
            }
            tries += 1;
            // Days rarely hold more than four locations. Beyond that, a few orders are enough.
            if tries >= 24 || !next_order(&mut order) {
                break;
            }
        }
        best.map_or_else(Laid::default, |b| b.1)
    }

    /// A small change leaves most days as they were, so finished days are remembered.
    fn recall(&self, memo: &mut Memo, plan: &Plan, day: usize, earliest: i64, from: Option<usize>, next: &[usize]) -> Rc<Laid> {
        let scenes = plan[day].iter().fold(0u64, |sum, s| sum.wrapping_add(mixed(*s as u64)));
        let toward = next.iter().fold(0u128, |bits, s| bits | 1 << (self.scenes[*s].location % 128));
        memo.entry((day, scenes, earliest, from, toward)).or_insert_with(|| Rc::new(self.lay(&plan[day], day, earliest, from, next))).clone()
    }

    fn lay_all(&self, plan: &Plan, memo: &mut Memo) -> (Vec<Rc<Laid>>, i64) {
        let r = &self.rules;
        let used: Vec<usize> = (0..plan.len()).filter(|d| !plan[*d].is_empty()).collect();
        let nothing = Rc::new(Laid::default());
        let mut out = vec![nothing; plan.len()];
        let mut cost = 0;
        let (mut at, mut free_from) = (None, i64::MIN / 2);
        let mut seen: Vec<(i64, i64)> = vec![(-1, i64::MIN / 2); self.people.len()];
        for (n, &d) in used.iter().enumerate() {
            let next = used.get(n + 1).map_or(&[][..], |d| &plan[*d][..]);
            let zero = self.dates[d] * DAY;
            // After a late night the next call moves back to protect the rest.
            let earliest = (r.call + r.prep).max(free_from + r.rest + r.prep - zero);
            let laid = self.recall(memo, plan, d, earliest, at, next);
            let first = laid.strips[0];
            let wrap = laid.strips.iter().map(|s| s.end).max().unwrap() + zero;
            let mut broken = laid.broken + (first.start - r.prep + zero < free_from + r.rest) as i64;
            let travel = laid.travel + at.is_some_and(|a| a != self.scenes[first.scene].location) as i64;
            let mut today: Vec<usize> = Vec::new();
            for strip in &laid.strips {
                for &c in &self.scenes[strip.scene].cast {
                    if !today.contains(&c) {
                        today.push(c);
                        broken += (strip.start - r.prep + zero < seen[c].1 + self.people[c].rest) as i64;
                    }
                }
            }
            for strip in &laid.strips {
                for &c in &self.scenes[strip.scene].cast {
                    seen[c].1 = if seen[c].0 == d as i64 { seen[c].1.max(strip.end + zero) } else { strip.end + zero };
                    seen[c].0 = d as i64;
                }
            }
            cost += broken * 100_000_000 + travel * r.price.travel + r.price.day + laid.reset * r.price.reset + today.len() as i64 * r.price.cast + laid.idle / 6 + d as i64;
            at = laid.strips.last().map(|s| self.scenes[s.scene].location);
            free_from = wrap;
            out[d] = laid;
        }
        (out, cost)
    }
}

type Memo = HashMap<(usize, u64, i64, Option<usize>, u128), Rc<Laid>>;

/// Spreads small numbers over 64 bits, so a sum of them identifies a set.
fn mixed(n: u64) -> u64 {
    let n = (n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    n ^ (n >> 31)
}

/// The next arrangement in order, or false after the last one.
fn next_order(order: &mut [usize]) -> bool {
    let Some(i) = (1..order.len()).rev().find(|i| order[i - 1] < order[*i]) else { return false };
    let j = (i..order.len()).rev().find(|j| order[*j] > order[i - 1]).unwrap();
    order.swap(i - 1, j);
    order[i..].reverse();
    true
}

/// Leaving a scene out costs far more than any wish, but less than breaking a rule.
const LEFT_OUT: i64 = 1_000_000;

/// A fixed number of tries, not a clock, so the same scenes always give the same schedule.
const TRIES: usize = 22_000;

struct Search<'a> {
    job: &'a Job,
    plan: Plan,
    out: BTreeSet<usize>,
    cost: i64,
    left: usize,
    memo: Memo,
}

impl Search<'_> {
    fn price(&mut self) -> i64 {
        self.left = self.left.saturating_sub(1);
        self.job.lay_all(&self.plan, &mut self.memo).1 + self.out.len() as i64 * LEFT_OUT
    }

    /// Days worth trying. A run of empty, equally open days needs only its first.
    fn days(&self, scenes: &[usize], not: usize) -> Vec<usize> {
        let open = |d: usize| scenes.iter().all(|s| self.job.open(*s, d));
        (0..self.plan.len()).filter(|&d| d != not && open(d) && !(self.plan[d].is_empty() && d > 0 && d - 1 != not && self.plan[d - 1].is_empty() && open(d - 1))).collect()
    }

    /// Put scenes on their best day if that is better than where they are now.
    fn settle(&mut self, scenes: &[usize]) -> bool {
        let home = self.plan.iter().position(|d| d.contains(&scenes[0]));
        let take = |plan: &mut Plan| plan.iter_mut().for_each(|d| d.retain(|s| !scenes.contains(s)));
        take(&mut self.plan);
        let was_out = self.out.clone();
        self.out.retain(|s| !scenes.contains(s));
        let mut best = None;
        for d in self.days(scenes, home.unwrap_or(usize::MAX)) {
            if self.left == 0 {
                break;
            }
            if !self.job.fits(self.plan[d].iter().chain(scenes).copied()) {
                continue;
            }
            self.plan[d].extend(scenes);
            let price = self.price();
            if price < self.cost && best.is_none_or(|(b, _)| price < b) {
                best = Some((price, d));
            }
            take(&mut self.plan);
        }
        match (best, home) {
            (Some((price, d)), _) => {
                self.plan[d].extend(scenes);
                self.cost = price;
                true
            }
            (None, home) => {
                if let Some(h) = home {
                    self.plan[h].extend(scenes);
                }
                self.out = was_out;
                false
            }
        }
    }

    fn run(&mut self) {
        let job = self.job;
        let mut order: Vec<usize> = self.out.iter().copied().collect();
        let open = |s: usize| (0..job.dates.len()).filter(|d| job.open(s, *d)).count();
        // Whole locations go in together, starting with the hardest to fit.
        let mut tight: HashMap<usize, usize> = HashMap::new();
        for &s in &order {
            let e = tight.entry(job.scenes[s].location).or_insert(usize::MAX);
            *e = (*e).min(open(s));
        }
        order.sort_by_key(|s| (tight[&job.scenes[*s].location], job.scenes[*s].location, open(*s), job.scenes[*s].light, job.scenes[*s].place, Reverse(job.scenes[*s].minutes), *s));
        self.cost = self.price();
        for s in order {
            self.settle(&[s]);
        }
        // Every scene has had its chance. Improving the draft is what gets a limit.
        self.left = TRIES;
        loop {
            let before = self.cost;
            for s in self.out.clone() {
                self.settle(&[s]);
            }
            for d in 0..self.plan.len() {
                let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for &s in self.plan[d].iter().filter(|s| job.scenes[**s].lock.is_none()) {
                    groups.entry(job.scenes[s].location).or_default().push(s);
                }
                for group in groups.values().filter(|g| g.len() > 1) {
                    self.settle(group);
                }
            }
            for s in 0..job.scenes.len() {
                if job.scenes[s].lock.is_none() {
                    self.settle(&[s]);
                }
            }
            self.swap_days();
            self.swap_scenes();
            if self.cost >= before || self.left == 0 {
                return;
            }
        }
    }

    fn swap_days(&mut self) {
        let loose = |d: &Vec<usize>| d.iter().all(|s| self.job.scenes[*s].lock.is_none());
        let used: Vec<usize> = (0..self.plan.len()).filter(|d| !self.plan[*d].is_empty() && loose(&self.plan[*d])).collect();
        for (n, &a) in used.iter().enumerate() {
            for &b in &used[n + 1..] {
                if self.left == 0 || !self.plan[a].iter().all(|s| self.job.open(*s, b)) || !self.plan[b].iter().all(|s| self.job.open(*s, a)) {
                    continue;
                }
                self.plan.swap(a, b);
                let price = self.price();
                if price < self.cost { self.cost = price } else { self.plan.swap(a, b) }
            }
        }
    }

    fn swap_scenes(&mut self) {
        let loose: Vec<usize> = (0..self.job.scenes.len()).filter(|s| self.job.scenes[*s].lock.is_none() && !self.out.contains(s)).collect();
        let mut home: HashMap<usize, usize> = self.plan.iter().enumerate().flat_map(|(d, l)| l.iter().map(move |s| (*s, d))).collect();
        for (n, &a) in loose.iter().enumerate() {
            for &b in &loose[n + 1..] {
                let (x, y) = (home[&a], home[&b]);
                // Two scenes at one location with one cast are the same to every rule but length.
                if self.left == 0 || x == y || !self.job.open(a, y) || !self.job.open(b, x) {
                    continue;
                }
                let after = |day: usize, gone: usize, new: usize| self.job.fits(self.plan[day].iter().copied().filter(move |s| *s != gone).chain([new]));
                if !after(x, a, b) || !after(y, b, a) {
                    continue;
                }
                let trade = |plan: &mut Plan, x: usize, a: usize, y: usize, b: usize| {
                    let i = plan[x].iter().position(|s| *s == a).unwrap();
                    let j = plan[y].iter().position(|s| *s == b).unwrap();
                    (plan[x][i], plan[y][j]) = (b, a);
                };
                trade(&mut self.plan, x, a, y, b);
                let price = self.price();
                if price < self.cost {
                    self.cost = price;
                    home.extend([(a, y), (b, x)]);
                } else {
                    trade(&mut self.plan, x, b, y, a);
                }
            }
        }
    }
}

fn dates_in(value: &Value, key: &str) -> Result<Vec<(i64, i64)>> {
    list(value, key)?
        .iter()
        .map(|v| {
            let one = |v: &Value| parse(v.as_str().ok_or(format!("{key} must hold dates"))?);
            let (from, to) = if v.is_object() { (one(&v["from"])?, one(&v["to"])?) } else { (one(v)?, one(v)?) };
            if from <= to { Ok((from, to)) } else { Err(format!("A range in {key} ends before it starts")) }
        })
        .collect()
}

fn span(value: &Value, key: &str, default: Option<(i64, i64)>) -> Result<Option<(i64, i64)>> {
    if value[key].is_null() {
        return Ok(default);
    }
    let one = |k: &str| time(value[key][k].as_str().ok_or(format!("{key} needs a from and a to time"))?);
    Ok(Some((one("from")?, one("to")?)))
}

/// Names match whatever their capitals.
#[derive(Default)]
struct Names {
    find: HashMap<String, usize>,
    all: Vec<String>,
}

impl Names {
    fn id(&mut self, name: &str) -> usize {
        *self.find.entry(name.to_lowercase()).or_insert_with(|| {
            self.all.push(name.to_string());
            self.all.len() - 1
        })
    }
}

fn free(config: &Value, key: &str, names: &Names, dates: &[i64], rest: i64, notes: &mut Vec<String>) -> Result<Vec<Free>> {
    let mut all: Vec<Free> = names.all.iter().map(|n| Free { name: n.clone(), days: vec![true; dates.len()], hours: None, rest }).collect();
    let map = match &config[key] {
        Value::Null => return Ok(all),
        Value::Object(m) => m,
        _ => return Err(format!("{key} must match names to their dates")),
    };
    for (name, v) in map {
        only_keys(v, &["available", "unavailable", "hours", "rest_hours", "location"]).map_err(|e| format!("{name}: {e}"))?;
        let Some(&i) = names.find.get(&name.trim().to_lowercase()) else {
            notes.push(format!("{name} is in {key} but not in any scene."));
            continue;
        };
        let (yes, no) = (dates_in(v, "available")?, dates_in(v, "unavailable")?);
        let hit = |l: &[(i64, i64)], d: i64| l.iter().any(|(a, b)| (*a..=*b).contains(&d));
        all[i].days = dates.iter().map(|d| (v["available"].is_null() || hit(&yes, *d)) && !hit(&no, *d)).collect();
        all[i].hours = span(v, "hours", None)?;
        all[i].rest = (number(v, "rest_hours", rest as f64 / 60., 0., 48.)? * 60.) as i64;
    }
    Ok(all)
}

/// Every dash as a plain hyphen, so "FIELD \u2013 NIGHT" and "FIELD -- NIGHT" read like "FIELD - NIGHT".
fn dashed(text: &str) -> String {
    text.chars().map(|c| if is_dash(c) { '-' } else { c }).collect::<String>().replace("---", "-").replace("--", "-")
}

/// The light a time of day needs, and the word that said so. Whole words only: a nightclub is not a night.
fn time_of_day(text: &str) -> Option<(Light, &str)> {
    let find = |list: &[&str]| text.split(|c: char| !c.is_alphanumeric()).find(|w| list.contains(w));
    let night = find(&["NIGHT", "NIGHTTIME", "EVENING", "MIDNIGHT"]).map(|w| (Light::Night, w));
    let day = || find(&["DAY", "DAYTIME", "DAYLIGHT", "MORNING", "NOON", "MIDDAY", "AFTERNOON"]).map(|w| (Light::Day, w));
    night.or_else(day).or_else(|| find(&["DAWN", "DUSK", "SUNSET", "SUNRISE", "MAGIC", "TWILIGHT"]).map(|w| (Light::Any, w)))
}

/// The light a scene needs. A scene that does not say takes it from the one before, and is listed as assumed.
fn light(s: &Value, last: &mut Light, name: &str, notes: &mut Vec<String>, assumed: &mut Vec<String>) -> Result<Light> {
    if let Some(l) = text(s, "light")? {
        return match l.to_lowercase().as_str() {
            "day" => Ok(Light::Day),
            "night" => Ok(Light::Night),
            "any" => Ok(Light::Any),
            _ => Err(format!("Scene {name}: light must be day, night or any")),
        };
    }
    let heading = dashed(text(s, "heading")?.unwrap_or("")).to_uppercase();
    let when = text(s, "time")?.unwrap_or("").to_uppercase();
    // The time comes after the place, usually last: "EXT. FIELD - NIGHT", or without the dash.
    let parts: Vec<&str> = heading.split(" - ").collect();
    let end = heading.split(|c: char| !c.is_alphanumeric()).rfind(|w| !w.is_empty()).unwrap_or("");
    let found = time_of_day(&when).or_else(|| parts[1..].iter().rev().find_map(|p| time_of_day(p))).or_else(|| time_of_day(end));
    let own = found.map_or(*last, |f| f.0);
    *last = own;
    let setting = text(s, "setting")?.map_or(heading.clone(), str::to_uppercase);
    if setting.starts_with("INT") && !setting.contains("EXT") {
        return Ok(Light::Any); // A room can be lit or blacked out.
    }
    let carries = |t: &str| ["CONTINUOUS", "LATER", "SAME", "MOMENTS"].iter().any(|w| t.contains(w));
    match found {
        Some((Light::Any, word)) => notes.push(format!("Scene {name} needs {} light. Lock its time by hand.", word.to_lowercase())),
        None if !carries(&when) && !carries(&heading) => assumed.push(name.into()),
        _ => {}
    }
    Ok(own)
}

fn read(config: &Value) -> Result<Job> {
    let mut notes = Vec::new();
    let script = if config["script"].is_null() { config.clone() } else { linked(&config["script"])? };
    let raw: Vec<&Value> = list(&script, "scenes")?.iter().filter(|s| s["omitted"] != true).collect();
    if raw.is_empty() {
        return Err("Give at least one scene to schedule".into());
    }
    if raw.len() > 1000 {
        return Err("Schedule at most 1,000 scenes at a time".into());
    }
    let hours = |key: &str, default: f64, low: f64, high: f64| number(config, key, default, low, high).map(|h| (h * 60.).round() as i64);
    let minutes = |key: &str, default: f64| number(config, key, default, 0., 600.).map(|m| m.round() as i64);
    let wish = &config["priorities"];
    if !wish.is_null() {
        only_keys(wish, &["moves", "days", "set_changes", "cast_days"])?;
    }
    let price = |key: &str, default: f64| number(wish, key, default, 0., 100.).map(|p| (p * 100.) as i64);
    let rules = Rules {
        call: text(config, "call")?.map_or(Ok(420), time)?,
        prep: minutes("prep_minutes", 30.)?,
        longest: hours("day_hours", 12., 1., 24.)?,
        rest: hours("rest_hours", 11., 0., 48.)?,
        travel: minutes("move_minutes", 45.)?,
        reset: minutes("set_change_minutes", 15.)?,
        meal: minutes("meal_minutes", 60.)?,
        meal_after: hours("meal_after_hours", 6., 1., 24.)?,
        sun: span(config, "daylight", Some((420, 1080)))?.unwrap(),
        dark: span(config, "darkness", Some((1140, 330)))?.unwrap(),
        price: Price { travel: price("moves", 10.)?, day: price("days", 4.)?, reset: price("set_changes", 1.)?, cast: price("cast_days", 0.5)? },
    };
    let eighth = number(config, "minutes_per_eighth", 15., 1., 240.)?;

    let (mut people, mut places, mut spots, mut scenes) = (Names::default(), Names::default(), Names::default(), Vec::new());
    let given: HashSet<String> = raw.iter().filter_map(|s| id(&s["number"]).or_else(|| id(&s["id"]))).collect();
    let mut taken = HashSet::new();
    let mut last = Light::Day;
    let (mut guessed, mut assumed) = (Vec::new(), Vec::new());
    for (i, s) in raw.iter().enumerate() {
        only_keys(s, &["id", "number", "heading", "set", "place", "location", "setting", "time", "light", "minutes", "eighths", "cast", "speaking", "lock", "omitted",
            "line", "end_line", "elements", "description", "title", "extras", "props", "notes"]).map_err(|e| format!("Scene {}: {e}", i + 1))?;
        let name = id(&s["number"]).or_else(|| id(&s["id"])).unwrap_or_else(|| {
            let row = (i + 1).to_string();
            if given.contains(&row) { format!("in row {row}") } else { row }
        });
        if !taken.insert(name.clone()) {
            return Err(format!("Two scenes share the number {name}"));
        }
        let set = text(s, "set")?.or(text(s, "place")?).unwrap_or(UNNAMED);
        let known = config["sets"].as_object().and_then(|m| m.iter().find(|(k, _)| k.to_lowercase() == set.to_lowercase())).and_then(|(_, v)| v["location"].as_str());
        // "House - Kitchen" is a room at the house.
        let spot = text(s, "location")?.or(known).map_or_else(|| dashed(set).split(" - ").next().unwrap().trim().to_string(), str::to_string);
        let minutes = if !s["minutes"].is_null() {
            number(s, "minutes", 0., 1., 1440.).map_err(|_| format!("Scene {name} needs a length from 1 to 1,440 minutes"))?
        } else if !s["eighths"].is_null() {
            (number(s, "eighths", 0., 0., 800.)? * eighth).clamp(5., 1440.)
        } else {
            guessed.push(name.clone());
            60.
        };
        let mut cast: Vec<usize> = words(s, if s["cast"].is_null() { "speaking" } else { "cast" })?.iter().map(|c| people.id(c)).collect();
        cast.sort_unstable();
        cast.dedup();
        scenes.push(Scene { heading: text(s, "heading")?.or(text(s, "description")?).map(str::to_string), place: places.id(set), location: spots.id(&spot),
            light: light(s, &mut last, &name, &mut notes, &mut assumed)?, minutes: minutes.round() as i64, cast, lock: None, until: i64::MAX, id: name });
    }
    if !guessed.is_empty() {
        notes.push(format!("No length given, so 60 minutes was used for scene {}.", guessed.join(", ")));
    }

    if !assumed.is_empty() {
        notes.push(format!("No time of day was found for scene {}. Each one uses the light of the scene before it, or daylight at the start. Set the light by hand if that is wrong.", assumed.join(", ")));
    }

    let mut locks: Vec<(usize, i64, Option<i64>)> = Vec::new();
    let both = raw.iter().enumerate().map(|(i, s)| (Some(i), &s["lock"])).chain(list(config, "locks")?.iter().map(|l| (None, l)));
    for (own, l) in both.filter(|(_, l)| !l.is_null()) {
        only_keys(l, if own.is_some() { &["date", "start"] } else { &["scene", "date", "start"] })?;
        let i = match own {
            Some(i) => i,
            None => {
                let name = id(&l["scene"]).ok_or("Each lock needs a scene")?;
                let hits: Vec<usize> = (0..scenes.len()).filter(|i| scenes[*i].id == name || id(&raw[*i]["id"]).as_ref() == Some(&name)).collect();
                match hits[..] {
                    [i] => i,
                    [] => return Err(format!("Scene {name} is locked but is not in the list")),
                    [a, b, ..] => return Err(format!("The lock on {name} could mean scene {} or scene {}. Put the lock on the scene itself.", scenes[a].id, scenes[b].id)),
                }
            }
        };
        if locks.iter().any(|x| x.0 == i) {
            return Err(format!("Scene {} is locked twice", scenes[i].id));
        }
        locks.push((i, parse(text(l, "date")?.ok_or(format!("The lock on scene {} needs a date", scenes[i].id))?)?, text(l, "start")?.map(time).transpose()?));
    }

    let first = parse(text(config, "start")?.ok_or("Choose the first possible shooting date")?)?;
    let week = if config["weekdays"].is_null() { vec![0, 1, 2, 3, 4] } else { words(config, "weekdays")?.iter().map(|w| weekday_from(w)).collect::<Result<_>>()? };
    let off = dates_in(config, "days_off")?;
    let end = text(config, "end")?.map(parse).transpose()?;
    if end.is_some_and(|e| e < first) || end.is_some_and(|e| e - first > 1000) {
        return Err("The last shooting date must come after the first, within about three years".into());
    }
    let total: i64 = scenes.iter().map(|s| s.minutes).sum();
    let guess = (total as f64 / (rules.longest as f64 * 0.6)).ceil() as usize * 2 + 10;
    let works = |d: &i64| week.contains(&weekday(*d)) && !off.iter().any(|(a, b)| (*a..=*b).contains(d));
    let normal: BTreeSet<i64> = (first..=end.unwrap_or(first + 2000)).filter(works).collect();
    let mut dates = normal.clone();
    dates.extend(locks.iter().map(|l| l.1));
    if dates.is_empty() {
        return Err("There are no shooting dates between the first and last date".into());
    }
    let mut dates: Vec<i64> = dates.into_iter().collect();
    let mut people = free(config, "people", &people, &dates, 0, &mut notes)?;
    let mut places = free(config, "sets", &places, &dates, 0, &mut notes)?;
    let mut locations = free(config, "locations", &spots, &dates, 0, &mut notes)?;
    if end.is_none() {
        // Years of dates would be slow to search. Keep the first ones, and the first ones each scene can use.
        let some = guess.min(400);
        let mut keep: Vec<bool> = dates.iter().map(|d| !normal.contains(d) || locks.iter().any(|l| l.1 == *d)).collect();
        let usual: Vec<usize> = (0..dates.len()).filter(|d| normal.contains(&dates[*d])).take(some).collect();
        usual.iter().for_each(|d| keep[*d] = true);
        for s in &mut scenes {
            let open = |d: &usize| normal.contains(&dates[*d]) && places[s.place].days[*d] && locations[s.location].days[*d] && s.cast.iter().all(|c| people[*c].days[*d]);
            let own: Vec<usize> = (0..dates.len()).filter(open).take(some).collect();
            own.iter().for_each(|d| keep[*d] = true);
            s.until = own.last().max(usual.last()).map_or(i64::MAX, |d| dates[*d]);
        }
        let thin = |days: &mut Vec<bool>| *days = days.iter().zip(&keep).filter(|d| *d.1).map(|d| *d.0).collect();
        [&mut people, &mut places, &mut locations].into_iter().flatten().for_each(|f| thin(&mut f.days));
        dates = dates.iter().zip(&keep).filter(|d| *d.1).map(|d| *d.0).collect();
    }
    for (i, date, start) in locks {
        scenes[i].lock = Some((dates.binary_search(&date).unwrap(), start));
    }
    let forced = dates.iter().map(|d| !normal.contains(d)).collect();
    Ok(Job { scenes, people, places, locations, dates, forced, rules, notes })
}

fn conflict(kind: &str, date: i64, scenes: &[&str], who: Option<&str>, message: String) -> Value {
    json!({"kind": kind, "date": iso(date), "scenes": scenes, "who": who, "message": message})
}

fn gap(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} minutes"),
        (1, 0) => "1 hour".into(),
        (h, 0) => format!("{h} hours"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Read the finished schedule afresh and list everything wrong with it.
fn check(job: &Job, laid: &[Rc<Laid>]) -> Vec<Value> {
    let r = &job.rules;
    let mut out = Vec::new();
    let mut crew: Option<i64> = None;
    let mut last: Vec<Option<i64>> = vec![None; job.people.len()];
    for (d, day) in laid.iter().enumerate().filter(|(_, l)| !l.strips.is_empty()) {
        let (date, zero) = (job.dates[d], job.dates[d] * DAY);
        let name = |s: &Strip| job.scenes[s.scene].id.as_str();
        let weekday = weekday_name(date);
        if job.forced[d] {
            let all: Vec<&str> = day.strips.iter().map(name).collect();
            out.push(conflict("day_off", date, &all, None, format!("Scene {} is locked to {weekday} {}, which is not a shooting day.", all.join(", "), iso(date))));
        }
        for s in &day.strips {
            let scene = &job.scenes[s.scene];
            let named = scene.cast.iter().map(|c| ("person_away", "person_hours", &job.people[*c]));
            let mut spots = vec![("place_closed", "place_hours", &job.places[scene.place])];
            if job.locations[scene.location].name.to_lowercase() != job.places[scene.place].name.to_lowercase() {
                spots.push(("place_closed", "place_hours", &job.locations[scene.location]));
            }
            for (away, hours, f) in named.chain(spots) {
                if !f.days[d] {
                    out.push(conflict(away, date, &[name(s)], Some(&f.name), format!("{} is not available on {}, but scene {} is set for that day.", f.name, iso(date), name(s))));
                } else if !within(f.hours, s.start, s.end) {
                    let (a, b) = f.hours.unwrap();
                    out.push(conflict(hours, date, &[name(s)], Some(&f.name),
                        format!("Scene {} runs {} to {}, but {} is only available {} to {}.", name(s), clock(s.start), clock(s.end), f.name, clock(a), clock(b))));
                }
            }
            if !within(job.hours(scene.light), s.start, s.end) {
                let (word, (a, b)) = if scene.light == Light::Day { ("daylight", r.sun) } else { ("darkness", r.dark) };
                out.push(conflict("light", date, &[name(s)], None,
                    format!("Scene {} needs {word} ({} to {}) but runs {} to {}.", name(s), clock(a), clock(b), clock(s.start), clock(s.end))));
            }
        }
        let mut order = day.strips.clone();
        order.sort_by_key(|s| (s.start, s.end));
        let mut fed = order[0].start;
        if order[0].end - fed > r.meal_after {
            out.push(conflict("no_meal", date, &[name(&order[0])], None,
                format!("Scene {} runs {} with no meal break. Split it, or plan a break inside it.", name(&order[0]), gap(order[0].end - fed))));
            fed = order[0].end;
        }
        // The scene that ends last so far. Locked scenes can overlap, so it need not be the one before.
        let mut far = order[0];
        for (n, p) in order.iter().enumerate().skip(1) {
            for q in order[..n].iter().filter(|q| q.end > p.start) {
                let both: Vec<&str> = job.scenes[p.scene].cast.iter().filter(|c| job.scenes[q.scene].cast.contains(c)).map(|c| job.people[*c].name.as_str()).collect();
                let twice = if both.is_empty() { String::new() } else { format!(" Both need {}.", both.join(", ")) };
                out.push(conflict("overlap", date, &[name(q), name(p)], None, format!("Scenes {} and {} overlap by {}.{twice}", name(q), name(p), gap(q.end.min(p.end) - p.start))));
            }
            let (need, have) = (job.turn(Some(far.scene), p.scene), p.start - far.end);
            if (0..need).contains(&have) {
                out.push(conflict("no_time_to_move", date, &[name(&far), name(p)], None,
                    format!("There are {} between scenes {} and {}, but the change takes {}.", gap(have), name(&far), name(p), gap(need))));
            }
            if have >= need + r.meal {
                fed = far.end + r.meal;
            }
            if p.end - fed > r.meal_after {
                out.push(conflict("no_meal", date, &[name(p)], None, format!("There is no meal break before scene {} ends at {}.", name(p), clock(p.end))));
                fed = p.end;
            }
            if p.end >= far.end {
                far = *p;
            }
        }
        let (call, wrap) = (order[0].start - r.prep, order.iter().map(|s| s.end).max().unwrap());
        if wrap - call > r.longest {
            let all: Vec<&str> = order.iter().map(name).collect();
            out.push(conflict("long_day", date, &all, None, format!("{weekday} {} lasts {}, over the limit of {}.", iso(date), gap(wrap - call), gap(r.longest))));
        }
        if let Some(rest) = crew.map(|c| call + zero - c).filter(|g| *g < r.rest) {
            out.push(conflict("short_rest", date, &[name(&order[0])], Some("Everyone"),
                format!("Everyone has {} of rest before {}, but needs {}.", gap(rest.max(0)), iso(date), gap(r.rest))));
        }
        for (c, person) in job.people.iter().enumerate() {
            let own: Vec<&Strip> = order.iter().filter(|s| job.scenes[s.scene].cast.contains(&c)).collect();
            let Some(first) = own.first() else { continue };
            if let Some(rest) = last[c].map(|w| first.start - r.prep + zero - w).filter(|g| *g < person.rest) {
                out.push(conflict("short_rest", date, &[name(first)], Some(&person.name),
                    format!("{} has {} of rest before {}, but needs {}.", person.name, gap(rest.max(0)), iso(date), gap(person.rest))));
            }
            last[c] = own.iter().map(|s| s.end + zero).max();
        }
        crew = Some(wrap + zero);
    }
    out
}

/// Why a scene has no day, counted over every date.
fn reasons(job: &Job, plan: &Plan, scene: usize) -> Value {
    let s = &job.scenes[scene];
    let mut away: BTreeMap<String, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut plan = plan.clone();
    let base = check(job, &job.lay_all(&plan, &mut Memo::new()).0);
    let days = (0..job.dates.len()).filter(|d| job.dates[*d] <= s.until);
    let n = days.clone().count();
    for d in days {
        let all = s.cast.iter().map(|c| &job.people[*c]).chain([&job.places[s.place], &job.locations[s.location]]);
        let gone: BTreeSet<&str> = all.filter(|f| !f.days[d]).map(|f| f.name.as_str()).collect();
        if !gone.is_empty() {
            gone.into_iter().for_each(|n| *away.entry(n.into()).or_default() += 1);
            continue;
        }
        plan[d].push(scene);
        let new: BTreeSet<&str> = check(job, &job.lay_all(&plan, &mut Memo::new()).0).iter().filter(|c| !base.contains(c)).map(|c| match c["kind"].as_str().unwrap() {
            "long_day" => "the day would run too long",
            "short_rest" => "people would not get enough rest",
            "light" => "the light would be wrong",
            "no_meal" => "there would be no meal break",
            "person_hours" | "place_hours" => "it would fall outside someone's hours",
            _ => "it would clash with a locked scene",
        }).collect();
        plan[d].pop();
        new.into_iter().for_each(|k| *kinds.entry(k).or_default() += 1);
    }
    let mut why: Vec<String> = away.iter().map(|(who, k)| format!("{who} is not available on {k} of {n} dates")).collect();
    why.extend(kinds.iter().map(|(what, k)| format!("on {k} of {n} dates {what}")));
    json!({"scene": s.id, "heading": s.heading, "minutes": s.minutes, "reasons": why})
}

pub fn run(_: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &["scenes", "script", "people", "sets", "locations", "locks", "start", "end", "weekdays", "days_off", "call", "prep_minutes", "day_hours",
        "rest_hours", "move_minutes", "set_change_minutes", "meal_minutes", "meal_after_hours", "daylight", "darkness", "minutes_per_eighth", "priorities", "title"])?;
    let mut job = read(config)?;
    let mut plan: Plan = vec![Vec::new(); job.dates.len()];
    for (i, s) in job.scenes.iter().enumerate() {
        if let Some((d, _)) = s.lock {
            plan[d].push(i);
        }
    }
    let out = (0..job.scenes.len()).filter(|i| job.scenes[*i].lock.is_none()).collect();
    let mut search = Search { job: &job, plan, out, cost: 0, left: usize::MAX, memo: Memo::new() };
    search.run();
    let (plan, left_out) = (search.plan, search.out);
    let (laid, _) = job.lay_all(&plan, &mut Memo::new());
    let conflicts = check(&job, &laid);

    let mut days = Vec::new();
    let (mut moves, mut resets, mut at) = (0, 0, None);
    for (d, day) in laid.iter().enumerate().filter(|(_, l)| !l.strips.is_empty()) {
        let first = day.strips[0];
        let here = &job.scenes[first.scene].location;
        let arrive = at.is_some_and(|a| a != *here) as i64;
        at = day.strips.last().map(|s| job.scenes[s.scene].location);
        moves += day.travel + arrive;
        resets += day.reset;
        let mut cast: BTreeMap<usize, (i64, i64)> = BTreeMap::new();
        let strips: Vec<_> = day.strips.iter().map(|s| {
            let scene = &job.scenes[s.scene];
            for &c in &scene.cast {
                let e = cast.entry(c).or_insert((s.start, s.end));
                *e = (e.0.min(s.start), e.1.max(s.end));
            }
            json!({"scene": scene.id, "heading": scene.heading, "set": job.places[scene.place].name, "location": job.locations[scene.location].name,
                "light": match scene.light { Light::Day => "day", Light::Night => "night", Light::Any => "any" },
                "start": clock(s.start), "end": clock(s.end), "start_minute": s.start, "end_minute": s.end, "minutes": scene.minutes,
                "cast": scene.cast.iter().map(|c| &job.people[*c].name).collect::<Vec<_>>(),
                "locked": match scene.lock { None => Value::Null, Some((_, None)) => "date".into(), Some(_) => "time".into() }})
        }).collect();
        let wrap = day.strips.iter().map(|s| s.end).max().unwrap();
        let call = first.start - job.rules.prep;
        days.push(json!({"number": days.len() + 1, "date": iso(job.dates[d]), "weekday": weekday_name(job.dates[d]), "call": clock(call), "call_minute": call,
            "first_shot": clock(first.start), "wrap": clock(wrap), "wrap_minute": wrap, "meals": day.meals.iter().map(|m| clock(*m)).collect::<Vec<_>>(), "meal_minutes": day.meals,
            "moves": day.travel, "scenes": strips,
            "cast": cast.iter().map(|(c, (a, b))| json!({"name": job.people[*c].name, "call": clock(a - job.rules.prep), "call_minute": a - job.rules.prep, "on_set": clock(*a), "on_set_minute": a, "wrap": clock(*b), "wrap_minute": b})).collect::<Vec<_>>()}));
    }
    if !left_out.is_empty() && text(config, "end")?.is_none() {
        let to = iso(*job.dates.last().unwrap());
        job.notes.push(format!("No last date was given, so {} dates up to {to} were tried. Give a last date to try every day until then.", job.dates.len()));
    }
    let missed: Vec<_> = left_out.iter().map(|s| reasons(&job, &plan, *s)).collect();
    Ok(json!({"preset": "schedule", "title": text(config, "title")?, "draft": true, "days": days, "unscheduled": missed, "conflicts": conflicts, "notes": job.notes,
        "totals": {"scenes": job.scenes.len(), "scheduled": job.scenes.len() - left_out.len(), "days": laid.iter().filter(|l| !l.strips.is_empty()).count(),
            "moves": moves, "set_changes": resets, "conflicts": conflicts.len()},
        "review_required": true}))
}
