//! Shape masks: drawn by a person, moved by the picture, corrected by hand.
use crate::{
    choice, flag, follow::{span, within_reach, Follower, Match, Stack}, geom::{fit, Mat, Model, P}, list, media_file, number, range, render::{draw, Edge, Side}, round,
    shape::{self, Path}, stretches, time_of, video::{self, Info, Reader, Writer}, Result,
};
use serde_json::{json, Value};
use std::collections::VecDeque;

#[derive(Clone, Debug)]
struct Key {
    frame: usize,
    /// None means the person says there is nothing to mask from here.
    path: Option<Path>,
    /// The shape is right, but something is in front of it in this frame.
    covered: bool,
    feather: f64,
    opacity: f64,
}

/// One frame of the answer. No path means no mask.
#[derive(Clone)]
struct Row {
    path: Option<Path>,
    state: &'static str,
    confidence: f64,
}

const LOST: Row = Row { path: None, state: "lost", confidence: 0. };

/// Working size: big enough for about half a pixel at full HD, small enough to be quick.
fn small(info: &Info) -> (usize, usize) {
    let k = (960. / info.width.max(info.height) as f64).min(1.);
    (((info.width as f64 * k).round() as usize).max(16), ((info.height as f64 * k).round() as usize).max(16))
}

struct Seeker {
    follower: Follower,
    path: Path,
    last: Mat,
    recent: Vec<(usize, P)>,
    /// First frame of the current gap.
    gone: Option<usize>,
}

impl Seeker {
    /// Watch one frame, `i` steps from the key in either direction.
    fn see(&mut self, s: &Stack, i: usize, wait: usize, to_small: &Mat) -> Option<Match> {
        if self.gone.is_some_and(|g| i - g >= wait) {
            return None;
        }
        let c = to_small.at(shape::center(&self.path));
        let speed = match (self.recent.first(), self.recent.last()) {
            (Some(a), Some(b)) if b.0 > a.0 => [0, 1].map(|k| (b.1[k] - a.1[k]) / (b.0 - a.0) as f64),
            _ => [0., 0.],
        };
        let ahead = self.recent.last().map_or(0, |r| i - r.0).min(20) as f64;
        let guess = Mat::shift(speed[0] * ahead, speed[1] * ahead).after(&self.last);
        let mut m = self.follower.step(s, guess);
        if self.gone.is_some() {
            // Coming back from behind something needs firmer proof than carrying on.
            let (seen, at) = *self.recent.last().unwrap();
            let size = span(&self.path.iter().map(|p| self.last.at(to_small.at(*p))).collect::<Vec<_>>());
            let near = |p: P| within_reach(at, speed, size, i - seen, p);
            m = m.filter(|m| m.share > 0.4 && m.likeness > 0.78 && near(m.map.at(c))).or_else(|| self.follower.find(s, self.last, i, &near));
        }
        let Some(m) = m else {
            self.gone.get_or_insert(i);
            return None;
        };
        if self.gone.take().is_some() {
            self.recent.clear();
        }
        self.last = m.map;
        self.recent.push((i, m.map.at(c)));
        if self.recent.len() > 5 {
            self.recent.remove(0);
        }
        if self.follower.stale(&m) {
            let outline: Vec<P> = shape::flatten(&self.path).iter().map(|p| m.map.at(to_small.at(*p))).collect();
            self.follower.refresh(s, &m, &inside(&outline, s.0[0].w, s.0[0].h));
        }
        Some(m)
    }
}

fn inside(outline: &[P], w: usize, h: usize) -> Vec<bool> {
    let mut v = vec![0.; w * h];
    draw(outline, Edge::HARD, w, h, &mut v);
    v.iter().map(|a| *a > 0.5).collect()
}

fn start(s: &Stack, path: &Path, model: Model, to_small: &Mat) -> Option<Seeker> {
    let outline: Vec<P> = shape::flatten(path).iter().map(|p| to_small.at(*p)).collect();
    let follower = Follower::new(s, &inside(&outline, s.0[0].w, s.0[0].h), &outline, model)?;
    Some(Seeker { follower, path: path.clone(), last: Mat::ONE, recent: vec![(0, to_small.at(shape::center(path)))], gone: None })
}

/// Each frame's shape between two keys, or none while it cannot be seen.
type Run = Vec<Option<(Path, f64)>>;

struct Follow<'a> {
    info: &'a Info,
    folder: &'a std::path::Path,
    size: (usize, usize),
    model: Model,
    wait: usize,
    to_small: Mat,
}

impl Follow<'_> {
    fn carry(&self, path: &Path, m: &Mat) -> Path {
        let full = self.to_small.back().after(m).after(&self.to_small);
        path.iter().map(|p| full.at(*p)).collect()
    }

    fn all(&self, keys: &[Key]) -> Result<(Vec<Row>, Vec<f64>)> {
        let n = self.info.times.len();
        let (w, h) = self.size;
        let mut found: Run = vec![None; n];
        // Where the shape would be at each key if it had just been followed there.
        let mut arrive: Vec<Option<Path>> = vec![None; keys.len()];
        let (mut plain, mut seeker, mut from) = (Vec::new(), None::<Seeker>, 0);
        // What was followed until a person said it is hidden.
        let mut parked = None;
        let mut reader = Reader::new(self.info, keys[0].frame, n, w, h, false)?;
        let mut next = 0;
        for (i, slot) in found.iter_mut().enumerate().skip(keys[0].frame) {
            let picture = reader.read()?.ok_or("Cannot read every frame of this video")?;
            let key = keys.get(next).filter(|k| k.frame == i);
            if seeker.is_none() && key.is_none() {
                continue;
            }
            let s = Stack::new(w, h, picture);
            if let Some(k) = seeker.as_mut() {
                if let Some(m) = k.see(&s, i - from, self.wait, &self.to_small) {
                    let path = self.carry(&k.path, &m.map);
                    if key.is_some() {
                        arrive[next] = Some(path.clone());
                    }
                    *slot = Some((path, m.confidence));
                }
            }
            if let Some(k) = key {
                next += 1;
                if k.path.is_some() && k.covered && seeker.is_none() {
                    seeker = parked.take();
                }
                match (&k.path, k.covered, seeker.as_mut()) {
                    (Some(p), true, Some(old)) => {
                        // Trust the placed shape for where to look next, but not this picture.
                        let pairs: Vec<_> = old.path.iter().zip(p).map(|(a, b)| (self.to_small.at(*a), self.to_small.at(*b))).collect();
                        if let Some(m) = fit(if self.model == Model::Perspective { Model::All } else { self.model }, &pairs) {
                            old.last = m;
                            let here = (i - from, m.at(self.to_small.at(shape::center(&old.path))));
                            // Keep going at the speed it needed to get here.
                            old.recent = old.recent.last().copied().into_iter().chain([here]).collect();
                            old.gone = Some(i - from);
                        }
                    }
                    // Nothing to go by but the thing in front.
                    (Some(_), true, None) => {}
                    (Some(p), false, _) => {
                        parked = None;
                        seeker = start(&s, p, self.model, &self.to_small);
                        from = i;
                        if seeker.is_none() {
                            plain.push(self.info.times[i]);
                        }
                    }
                    (None, ..) => parked = seeker.take().or(parked),
                }
                *slot = None;
            }
        }
        // Join each stretch between keys so that it lands exactly on both.
        let mut rows = vec![LOST; n];
        for (j, key) in keys.iter().enumerate() {
            let (a, b) = (if j == 0 { 0 } else { keys[j - 1].frame }, key.frame);
            let Some(goal) = &key.path else { continue };
            let size = self.reach(goal);
            let before = if j > 0 { keys[..j].iter().rposition(|k| !k.covered) } else { None };
            if key.covered || (j > 0 && keys[j - 1].path.is_none()) {
                continue;
            }
            let origin = before.map(|b| keys[b].frame);
            let steady = arrive[j].as_ref().is_some_and(|p| shape::gap(p, goal) < size * 0.35);
            if let (true, Some(o)) = (steady, origin) {
                // The follower held on. Spread the correction over the whole stretch.
                let pairs: Vec<_> = arrive[j].as_ref().unwrap().iter().zip(goal).map(|(p, q)| (*p, *q)).collect();
                for (i, f) in found.iter_mut().enumerate().take(b).skip(o + 1) {
                    if let Some((path, _)) = f {
                        let k = (self.info.times[i] - self.info.times[o]) / (self.info.times[b] - self.info.times[o]);
                        for (p, (was, now)) in path.iter_mut().zip(&pairs) {
                            p[0] += (now[0] - was[0]) * k;
                            p[1] += (now[1] - was[1]) * k;
                        }
                    }
                }
            } else if b > a {
                self.join_back(&mut found, a, b, goal, size, j == 0)?;
            }
        }
        for (r, f) in rows.iter_mut().zip(found) {
            if let Some((path, confidence)) = f {
                *r = Row { path: Some(path), state: "found", confidence };
            }
        }
        for k in keys {
            rows[k.frame] = Row { path: k.path.clone(), state: if k.path.is_some() { "person" } else { "hidden" }, confidence: 1. };
        }
        for (j, k) in keys.iter().enumerate().filter(|k| k.1.path.is_none()) {
            let end = keys.get(j + 1).map_or(n, |k| k.frame);
            rows[k.frame..end].fill(Row { path: None, state: "hidden", confidence: 1. });
        }
        self.steady(&mut rows);
        self.bridge(&mut rows);
        Ok((rows, plain))
    }

    fn reach(&self, path: &Path) -> f64 {
        let c = shape::center(path);
        path.iter().map(|p| (p[0] - c[0]).hypot(p[1] - c[1])).fold(0., f64::max)
    }

    /// Follow backward from a key, and change over where the two directions agree best.
    fn join_back(&self, found: &mut Run, a: usize, b: usize, goal: &Path, size: f64, first: bool) -> Result<()> {
        let stop = if first { a } else { a + 1 };
        let (w, h) = self.size;
        let mut back: Run = vec![None; b - stop];
        let mut seeker = None;
        let mut alike = 0;
        video::backward(self.info, self.folder, b + 1, stop, self.size, false, |i, picture| {
            let s = Stack::new(w, h, picture);
            if i == b {
                seeker = start(&s, goal, self.model, &self.to_small);
                return seeker.is_some();
            }
            let k: &mut Seeker = seeker.as_mut().unwrap();
            if let Some(m) = k.see(&s, b - i, self.wait, &self.to_small) {
                let path = self.carry(&k.path, &m.map);
                let same = found[i].as_ref().is_some_and(|f| shape::gap(&f.0, &path) < size * 0.02);
                alike = if same { alike + 1 } else { 0 };
                back[i - stop] = Some((path, m.confidence));
            }
            // Once both directions have agreed for a while there is nothing left to learn.
            alike < 12 && k.gone.is_none_or(|g| b - i - g < self.wait)
        })?;
        let agree = (0..back.len()).filter_map(|k| Some((shape::gap(&back[k].as_ref()?.0, &found[k + stop].as_ref()?.0), k)))
            .min_by(|x, y| x.0.total_cmp(&y.0)).map(|x| x.1);
        let earliest = back.iter().position(|b| b.is_some()).unwrap_or(back.len());
        for (k, f) in back.into_iter().enumerate() {
            let i = k + stop;
            // Forward wins before the changeover, backward after, with a short blend.
            let share = agree.map_or(if k < earliest { 0. } else { 1. }, |c| ((k as f64 - c as f64) / 10. + 0.5).clamp(0., 1.));
            found[i] = match (found[i].take(), f) {
                (Some(x), Some(y)) => Some((shape::blend(&x.0, &y.0, share), x.1 + (y.1 - x.1) * share)),
                // A forward match past the changeover was following the wrong thing.
                (Some(x), None) if share < 1. => Some(x),
                (_, y) => y,
            };
        }
        Ok(())
    }

    /// Take out the small shake that comes from matching only a few squares, such as when the
    /// subject is partly covered. A short curve through the neighbors keeps real speeding up and turning.
    fn steady(&self, rows: &mut [Row]) {
        const SPAN: usize = 4;
        let n = rows.len();
        // The last few shapes as they were before this pass changed them.
        let mut old: VecDeque<Option<Path>> = VecDeque::new();
        for i in 0..n {
            if old.len() > SPAN {
                old.pop_front();
            }
            old.push_back(rows[i].path.clone());
            let trust = ((rows[i].confidence - 0.75) / 0.2).clamp(0., 1.);
            if rows[i].state != "found" || trust == 1. {
                continue;
            }
            let was = |j: usize| if j <= i { old[old.len() - 1 - (i - j)].as_ref() } else { rows[j].path.as_ref() };
            let seen = |j: &usize| was(*j).is_some();
            let from = (i.saturating_sub(SPAN)..i).rev().take_while(seen).last().unwrap_or(i);
            let to = (i + 1..(i + SPAN + 1).min(n)).take_while(seen).last().unwrap_or(i);
            if to - from < 4 {
                continue;
            }
            // Weighted least squares for a + bt + ct*t around this frame. Only a, its value here, is wanted.
            let at = |j: usize| (self.info.times[j] - self.info.times[i]) * self.info.rate.0 as f64 / self.info.rate.1 as f64;
            let weight = |j: usize| rows[j].confidence.max(0.05).powi(2);
            let mut m = [0.; 5];
            for j in from..=to {
                (0..5).for_each(|k| m[k] += weight(j) * at(j).powi(k as i32));
            }
            let (a, b, c) = (m[2] * m[4] - m[3] * m[3], m[2] * m[3] - m[1] * m[4], m[1] * m[3] - m[2] * m[2]);
            let whole = m[0] * a + m[1] * b + m[2] * c;
            if whole.abs() < 1e-9 {
                continue;
            }
            let mut path = was(i).unwrap().clone();
            for (n, p) in path.iter_mut().enumerate() {
                for (k, v) in p.iter_mut().enumerate() {
                    let fit: f64 = (from..=to).map(|j| {
                        let t = at(j);
                        weight(j) * (a + b * t + c * t * t) / whole * was(j).unwrap()[n][k]
                    }).sum();
                    *v = fit + (*v - fit) * trust;
                }
            }
            rows[i].path = Some(path);
        }
    }

    /// Carry the shape smoothly through short gaps, using its speed on both sides.
    fn bridge(&self, rows: &mut [Row]) {
        let t = &self.info.times;
        let known: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].path.is_some()).collect();
        let was: Vec<bool> = rows.iter().map(|r| r.path.is_some()).collect();
        for pair in known.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if b - a < 2 || b - a > self.wait + 1 || rows[a + 1..b].iter().any(|r| r.state == "hidden") {
                continue;
            }
            let speed = |from: usize, step: isize| -> Vec<P> {
                let mut far = from;
                for k in 1..=4 {
                    match from.checked_add_signed(step * k).filter(|i| *i < was.len() && was[*i]) {
                        Some(i) => far = i,
                        None => break,
                    }
                }
                let (p, q) = (rows[from].path.as_ref().unwrap(), rows[far].path.as_ref().unwrap());
                if far == from {
                    // A single placed shape has no speed of its own: go by the ones before and after it.
                    let at = known.partition_point(|k| *k < from);
                    let (e, f) = (known[at.saturating_sub(1)], known[(at + 1).min(known.len() - 1)]);
                    let (p, q) = (rows[e].path.as_ref().unwrap(), rows[f].path.as_ref().unwrap());
                    return p.iter().zip(q).map(|(p, q)| [(q[0] - p[0]) / (t[f] - t[e]), (q[1] - p[1]) / (t[f] - t[e])]).collect();
                }
                let dt = t[far] - t[from];
                p.iter().zip(q).map(|(p, q)| [(q[0] - p[0]) / dt, (q[1] - p[1]) / dt]).collect()
            };
            let (va, vb) = (speed(a, -1), speed(b, 1));
            let (pa, pb) = (rows[a].path.clone().unwrap(), rows[b].path.clone().unwrap());
            let span = t[b] - t[a];
            for i in a + 1..b {
                let s = (t[i] - t[a]) / span;
                let (h1, h2, h3, h4) = (2. * s * s * s - 3. * s * s + 1., s * s * s - 2. * s * s + s, 3. * s * s - 2. * s * s * s, s * s * s - s * s);
                let path = (0..pa.len()).map(|p| [0, 1].map(|k| h1 * pa[p][k] + h2 * span * va[p][k] + h3 * pb[p][k] + h4 * span * vb[p][k])).collect();
                rows[i] = Row { path: Some(path), state: "guess", confidence: 0. };
            }
        }
    }
}

/// Plain keyframes with no following.
fn between(info: &Info, keys: &[Key]) -> Vec<Row> {
    info.times.iter().enumerate().map(|(i, t)| {
        let j = keys.partition_point(|k| k.frame <= i);
        let near = &keys[j.max(1) - 1];
        let Some(p) = &near.path else { return Row { path: None, state: "hidden", confidence: 1. } };
        let path = match keys.get(j).filter(|_| j > 0).and_then(|k| Some((k.frame, k.path.as_ref()?))) {
            Some((f, q)) => shape::blend(p, q, (t - info.times[near.frame]) / (info.times[f] - info.times[near.frame])),
            None => p.clone(),
        };
        Row { path: Some(path), state: if i == near.frame { "person" } else { "keyed" }, confidence: 1. }
    }).collect()
}

pub fn run(output: &std::path::Path, config: &Value) -> Result<Value> {
    let source = media_file(&config["file"])?;
    let given = !config["shape"].is_null();
    let (mut all, earlier) = crate::with_earlier("mask", &source, config)?;
    let config = &all;
    let kind = choice(config, "matte", &video::MATTES)?.to_string();
    video::claim(output, &kind)?;
    let (from, to) = range(config)?;
    let model = match choice(config, "follow", &["all", "none", "position", "position_scale", "position_rotation", "perspective"])? {
        "none" => None,
        "position" => Some(Model::Position),
        "position_scale" => Some(Model::Scale),
        "position_rotation" => Some(Model::Rotation),
        "perspective" => Some(Model::Perspective),
        _ => Some(Model::All),
    };
    let feather = number(config, "feather", 2., 0., 1000.)?;
    let side = match choice(config, "feather_side", &["both", "inside", "outside"])? {
        "inside" => Side::Inside,
        "outside" => Side::Outside,
        _ => Side::Both,
    };
    let opacity = number(config, "opacity", 1., 0., 1.)?;
    let edge = Edge { feather, side, grow: number(config, "grow", 0., -1000., 1000.)?, opacity, invert: flag(config, "invert")? };
    let hold = choice(config, "when_lost", &["hide", "hold"])? == "hold";
    let wait = number(config, "wait", 4., 0., 60.)?;
    let slack = number(config, "keyframe_slack", 0.5, 0., 50.)?;
    if config["shape"].is_null() && list(config, "corrections")?.is_empty() && earlier.is_empty() {
        return Err("Draw a shape first".into());
    }
    let info = video::open(&source, from, to)?;
    crate::join(&mut all, earlier, &info, "shape", given)?;
    let config = &all;
    let fixes = list(config, "corrections")?;
    let (w, h) = (info.width as f64, info.height as f64);

    let mut keys: Vec<Key> = Vec::new();
    if !config["shape"].is_null() {
        let at = if config["shape"]["time"].is_null() { 0 } else { info.frame_at(time_of(&config["shape"])?)? };
        keys.push(Key { frame: at, path: Some(shape::read(&config["shape"], w, h)?), covered: false, feather, opacity });
    }
    for f in fixes {
        let frame = info.frame_at(time_of(f)?)?;
        let hidden = flag(f, "hidden")?;
        let path = if hidden { None } else { Some(shape::read(&f["shape"], w, h)?) };
        keys.retain(|k| k.frame != frame);
        keys.push(Key { frame, path, covered: flag(f, "covered")?, feather: number(f, "feather", feather, 0., 1000.)?, opacity: number(f, "opacity", opacity, 0., 1.)? });
    }
    keys.sort_by_key(|k| k.frame);
    let mut sizes = keys.iter().filter_map(|k| k.path.as_ref()).map(|p| p.len());
    let first = sizes.next().ok_or("Draw a shape first")?;
    if sizes.any(|s| s != first) {
        return Err("Every keyframe of a mask needs the same number of points as the first shape".into());
    }
    crate::fits(info.times.len(), first * 2)?;
    // A covered key only makes sense after a clear one.
    if keys.iter().find(|k| k.path.is_some()).is_some_and(|k| k.covered) {
        return Err("The first shape must be drawn where the subject can be seen".into());
    }

    let mut weak = Vec::new();
    let rows = match model {
        None => between(&info, &keys),
        Some(model) => {
            let size = small(&info);
            let to_small = Mat::scale(size.0 as f64 / w, size.1 as f64 / h);
            let (rows, plain) = Follow { info: &info, folder: output, size, model, wait: info.seconds(wait), to_small }.all(&keys)?;
            weak = plain;
            rows
        }
    };

    // Draw the matte from the shapes alone, a few frames at a time.
    let mut held: Vec<Option<&Path>> = rows.iter().map(|r| r.path.as_ref()).collect();
    if hold {
        for i in 1..held.len() {
            if held[i].is_none() && rows[i].state == "lost" {
                held[i] = held[i - 1];
            }
        }
        for i in (0..held.len() - 1).rev() {
            if held[i].is_none() && rows[i].state == "lost" {
                held[i] = held[i + 1];
            }
        }
    }
    let soft = |i: usize| -> Edge {
        let j = keys.partition_point(|k| k.frame <= i);
        let a = &keys[j.max(1) - 1];
        let b = keys.get(j).unwrap_or(a);
        let k = if b.frame > a.frame && i >= a.frame { (i - a.frame) as f64 / (b.frame - a.frame) as f64 } else { 0. };
        Edge { feather: a.feather + (b.feather - a.feather) * k, opacity: a.opacity + (b.opacity - a.opacity) * k, ..edge }
    };
    let mut writer = Writer::new(&info, output, &kind)?;
    let many = crate::workers();
    let mut frames = vec![vec![0f32; info.width * info.height]; many];
    for chunk in (0..rows.len()).collect::<Vec<_>>().chunks(many) {
        std::thread::scope(|s| {
            for (i, frame) in chunk.iter().zip(&mut frames) {
                let (held, soft, info) = (&held, &soft, &info);
                s.spawn(move || {
                    let outline = held[*i].map(|p| shape::flatten(p)).unwrap_or_default();
                    draw(&outline, soft(*i), info.width, info.height, frame);
                });
            }
        });
        for f in &frames[..chunk.len()] {
            writer.add(f)?;
        }
    }
    let matte = writer.finish(&info)?;

    let state: Vec<&'static str> = rows.iter().map(|r| r.state).collect();
    let keyframes = keyframes(&info, &held, &state, &keys, &soft, slack);
    let confidence: Vec<f64> = rows.iter().map(|r| r.confidence).collect();
    let spans = stretches(&info.times, &state, &confidence);
    let again = if model.is_some() { crate::picked_up(&info.times, &state, &confidence, &[]) } else { Vec::new() };
    let review: Vec<&Value> = spans.iter().filter(|s| s["state"] == "guess" || s["state"] == "lost" || (s["state"] == "found" && s["confidence"].as_f64() < Some(0.4))).chain(&again).collect();
    let count = |k: &str| state.iter().filter(|s| **s == k).count();
    let lost = state.iter().rposition(|s| *s != "lost").filter(|i| i + 1 < state.len()).map(|i| round(info.times[i]));
    let mut notes = info.notes(&kind)?;
    let shapes: Vec<(usize, &Path)> = keys.iter().filter_map(|k| Some((k.frame, k.path.as_ref()?))).collect();
    if let Some(k) = shapes.windows(2).find(|k| shape::reordered(k[0].1, k[1].1)) {
        notes.push(format!("The shape at {} seconds seems to list its points in another order, which twists the mask. Keep the same first point and direction.", round(info.times[k[1].0])));
    }
    if !weak.is_empty() {
        notes.push("There is too little detail inside the shape to follow. Make it larger, include an edge, or add keyframes by hand.".to_string());
    }
    if let Some(t) = lost {
        notes.push(format!("The subject was lost after {t} seconds. Add a keyframe where it can be seen again."));
    }
    notes.extend(crate::picked_up_note("subject", &again));
    let mut settings = config.clone();
    let map = settings.as_object_mut().ok_or("Settings must be a list of named values")?;
    ["file", "previous", "remove"].iter().for_each(|k| { map.remove(*k); });
    let file = output.join("keyframes.json");
    let saved = json!({"source": source, "width": info.width, "height": info.height, "keyframes": keyframes});
    video::save(&file, &saved.to_string())?;
    Ok(json!({
        "preset": "mask", "source": source, "settings": settings, "matte": matte, "keyframes": file, "keyframe_count": keyframes.len(),
        "frames": rows.len(), "start": round(info.times[0]), "end": round(*info.times.last().unwrap()),
        "found": count("found") + count("person"), "guessed": count("guess"), "lost": count("lost"), "last_seen": lost,
        "stretches": spans, "review": review, "notes": notes, "original_preserved": info.untouched(), "review_required": true,
    }))
}

/// The answer as few editable keyframes. Given back as corrections with follow set to none, they redraw the same mask.
fn keyframes(info: &Info, paths: &[Option<&Path>], state: &[&str], keys: &[Key], soft: &dyn Fn(usize) -> Edge, slack: f64) -> Vec<Value> {
    let (w, h) = (info.width as f64, info.height as f64);
    let (mut out, mut a) = (Vec::new(), 0);
    // Every key carries its own edge, or a fade would jump at the ones Studio adds.
    let mut add = |i: usize, mut key: Value, by: &str| {
        let edge = soft(i);
        key["time"] = json!(crate::fine(info.times[i]));
        key["feather"] = json!(edge.feather);
        key["opacity"] = json!(edge.opacity);
        key["by"] = json!(by);
        out.push(key);
    };
    for b in 1..=paths.len() {
        if b < paths.len() && paths[b].is_some() == paths[a].is_some() {
            continue;
        }
        if paths[a].is_some() {
            let run: Vec<&Path> = paths[a..b].iter().flatten().copied().collect();
            let mut keep = shape::sparse(&info.times[a..b], &run, slack);
            keep.extend(keys.iter().filter(|k| k.frame >= a && k.frame < b).map(|k| k.frame - a));
            keep.sort_unstable();
            keep.dedup();
            for i in keep {
                add(a + i, json!({"shape": shape::write(run[i], w, h)}), if state[a + i] == "person" { "person" } else { "studio" });
            }
        } else {
            add(a, json!({"hidden": true}), if state[a] == "hidden" { "person" } else { "studio" });
        }
        a = b;
    }
    out
}
