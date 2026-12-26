//! Works out who spoke when from the recording alone. No trained voice model is used.
//!
//! 1. Cut speech where its sound changes, and join the pieces that sound alike.
//! 2. Learn each group's voice, listen again from the start, and join groups that one
//!    voice explains as well as two. Long recordings do this in sections first.
//! 3. Learn what each pair would sound like talking at once by adding their sounds
//!    together, and listen again for that too.
use crate::{
    math::{Mixture, Random, Row, Stats, DIM},
    sound::{clean, runs, speech, Background, Bands, Shape, Sound},
};
use std::collections::HashMap;

pub struct Limits {
    pub least: usize,
    pub most: usize,
    /// A rough nudge around 1. Higher joins voices sooner. Lower usually splits more, but not
    /// always, so a known number of people is the better control.
    pub join: f64,
    pub overlap: bool,
}

/// What the recording sounds like, frame by frame.
pub struct Features {
    pub speech: Vec<bool>,
    pub rows: Vec<Row>,
    pub pitch: Vec<Option<f32>>,
    bands: Vec<Bands>,
    /// Speech level over background level, in decibels.
    pub over_noise: f32,
}

impl Features {
    pub fn of(sound: Sound) -> Self {
        let background = Background::of(&sound.power);
        let on = speech(&sound, &background);
        let shape = Shape::default();
        let (mut loud, mut noise) = (0f64, 0f64);
        for (i, power) in sound.power.iter().enumerate().filter(|(i, _)| on[*i]) {
            loud += power.iter().sum::<f32>() as f64;
            noise += background.at(i).iter().sum::<f32>() as f64;
        }
        let mut bands = sound.power;
        bands.iter_mut().enumerate().for_each(|(i, b)| *b = clean(b, background.at(i)));
        Features {
            rows: bands.iter().map(|b| shape.of(b)).collect(),
            speech: on,
            pitch: sound.pitch,
            bands,
            over_noise: (10. * (loud / noise.max(1e-9)).max(1.).log10()) as f32,
        }
    }
}

#[derive(Default)]
pub struct Heard {
    /// For each speaker, how sure we are that they speak in each frame, 0 to 1.
    pub active: Vec<Vec<f32>>,
    /// Who the best path through the recording picked: one or two speakers.
    pub path: Vec<Option<(u8, Option<u8>)>>,
}

/// Pitch counts for less than its number of frames, because it wanders within one voice.
const PITCH_WEIGHT: f64 = 0.35;
/// Neighboring frames repeat each other, so each one is worth less than a full vote.
const TRUST: f32 = 0.4;
/// What a change of speaker costs. Higher gives fewer, longer turns.
const SWITCH: f32 = 14.;
/// Two voices added together never sound quite like the real thing, so pairs get a small head start.
const PAIR_START: f32 = 0.5 * TRUST;
/// Scores are flattened by this much before they become a certainty.
const DOUBT: f32 = 3.;

#[derive(Clone, Default)]
struct Group {
    shape: Stats,
    pitch: (f64, f64, f64),
    pieces: Vec<(usize, usize)>,
}

fn spread(p: (f64, f64, f64)) -> f64 {
    // Held near a usual spread of a quarter octave.
    let mean = p.1 / p.0.max(1.);
    (((p.2 - p.1 * mean).max(0.) + 0.06 * 8.) / (p.0 + 8.)).ln()
}

impl Group {
    fn of(from: usize, to: usize, rows: &[Row], pitch: &[Option<f32>]) -> Self {
        let mut g = Group { pieces: vec![(from, to)], ..Default::default() };
        for i in from..to {
            g.shape.add(&rows[i]);
            if let Some(p) = pitch[i] {
                let p = p as f64;
                g.pitch = (g.pitch.0 + 1., g.pitch.1 + p, g.pitch.2 + p * p);
            }
        }
        g
    }
    fn join(&mut self, other: &Group) {
        self.shape.join(&other.shape);
        self.pitch = (self.pitch.0 + other.pitch.0, self.pitch.1 + other.pitch.1, self.pitch.2 + other.pitch.2);
        self.pieces.extend(&other.pieces);
    }
}

type Usual = [f64; DIM * (DIM + 1) / 2];

/// Evidence that two groups are different voices. Below 0 they are more likely the same.
fn evidence(a: &Group, b: &Group, usual: &Usual, join: f64) -> f64 {
    let size = |g: &Group| g.shape.count * g.shape.volume(usual) + PITCH_WEIGHT * g.pitch.0 * spread(g.pitch);
    let mut both = Group { shape: a.shape.clone(), pitch: a.pitch, pieces: Vec::new() };
    both.shape.join(&b.shape);
    both.pitch = (a.pitch.0 + b.pitch.0, a.pitch.1 + b.pitch.1, a.pitch.2 + b.pitch.2);
    let free = (DIM + DIM * (DIM + 1) / 2 + 2) as f64;
    0.5 * (size(&both) - size(a) - size(b)) - join * 0.25 * free * both.shape.count.ln()
}

/// Join the two most alike groups until none are alike or `least` are left.
fn gather(mut groups: Vec<Group>, least: usize, usual: &Usual, join: f64) -> Vec<Group> {
    let n = groups.len();
    let mut table = vec![f64::MAX; n * n];
    for i in 0..n {
        for j in 0..i {
            table[i * n + j] = evidence(&groups[i], &groups[j], usual, join);
        }
    }
    let mut alive: Vec<usize> = (0..n).collect();
    while alive.len() > least {
        let mut best = (0., 0, 0);
        for (x, i) in alive.iter().enumerate() {
            for j in &alive[..x] {
                if table[i * n + j] < best.0 {
                    best = (table[i * n + j], *i, *j);
                }
            }
        }
        let (value, i, j) = best;
        if value >= 0. {
            break;
        }
        let gone = std::mem::take(&mut groups[i]);
        groups[j].join(&gone);
        alive.retain(|k| *k != i);
        for k in &alive {
            if *k != j {
                table[j.max(*k) * n + j.min(*k)] = evidence(&groups[j], &groups[*k], usual, join);
            }
        }
    }
    alive.into_iter().map(|i| std::mem::take(&mut groups[i])).collect()
}

/// Cut speech where the sound just before differs most from the sound just after.
fn pieces(on: &[bool], rows: &[Row]) -> Vec<(usize, usize)> {
    const SIDE: usize = 50;
    const LONGEST: usize = 200;
    let mut out = Vec::new();
    for (from, to) in runs(on, |v| *v) {
        let far = |at: usize| -> f32 {
            let side = |r: &[Row]| -> (Row, Row) {
                let n = r.len() as f32;
                let mean: Row = std::array::from_fn(|d| r.iter().map(|x| x[d]).sum::<f32>() / n);
                (mean, std::array::from_fn(|d| r.iter().map(|x| (x[d] - mean[d]).powi(2)).sum::<f32>() / n + 0.05))
            };
            let (a, b) = (side(&rows[at.saturating_sub(SIDE).max(from)..at]), side(&rows[at..(at + SIDE).min(to)]));
            (0..DIM).map(|d| (a.0[d] - b.0[d]).powi(2) / (a.1[d] * b.1[d]).sqrt()).sum()
        };
        let steps: Vec<(usize, f32)> = (from + 20..to.saturating_sub(20)).step_by(3).map(|i| (i, far(i))).collect();
        let mut cuts = vec![from];
        for (k, (at, value)) in steps.iter().enumerate() {
            let near = &steps[k.saturating_sub(9)..(k + 10).min(steps.len())];
            if *value > 4. && near.iter().all(|n| n.1 <= *value) && at - cuts[cuts.len() - 1] >= 25 {
                cuts.push(*at);
            }
        }
        cuts.push(to);
        for w in cuts.windows(2) {
            let parts = (w[1] - w[0]).div_ceil(LONGEST);
            for p in 0..parts {
                out.push((w[0] + (w[1] - w[0]) * p / parts, w[0] + (w[1] - w[0]) * (p + 1) / parts));
            }
        }
    }
    out
}

/// One voice: the shapes it makes and the pitches it uses.
struct Voice {
    shape: Mixture,
    pitch: [f32; PITCHES],
}

const PITCHES: usize = 24;

fn pitch_bin(p: f32) -> usize {
    // Two octaves and a half from 75 Hz.
    (((p + 0.42) * 9.) as isize).clamp(0, PITCHES as isize - 1) as usize
}

fn pick<T: Copy>(list: &[T], most: usize, random: &mut Random) -> Vec<T> {
    if list.len() <= most {
        list.to_vec()
    } else {
        (0..most).map(|_| list[random.below(list.len())]).collect()
    }
}

fn learn(frames: &[usize], rows: &[Row], pitch: &[Option<f32>], parts: usize, random: &mut Random) -> Voice {
    let some: Vec<Row> = pick(frames, 12_000, random).into_iter().map(|i| rows[i]).collect();
    let mut bins = [0.5f32; PITCHES];
    for p in frames.iter().filter_map(|i| pitch[*i]) {
        bins[pitch_bin(p)] += 1.;
    }
    // A voice that reaches one pitch can reach its neighbors.
    let soft: [f32; PITCHES] = std::array::from_fn(|k| {
        (k.saturating_sub(2)..(k + 3).min(PITCHES)).map(|j| bins[j] / (1 << j.abs_diff(k)) as f32).sum()
    });
    let total: f32 = soft.iter().sum();
    Voice { shape: Mixture::train(&some, parts, random), pitch: soft.map(|b| (b / total).max(2e-3).ln()) }
}

impl Voice {
    fn score(&self, row: &Row, pitch: Option<f32>) -> f32 {
        TRUST * (self.shape.score(row) + pitch.map_or(0., |p| PITCH_WEIGHT as f32 * self.pitch[pitch_bin(p)]))
    }
}

/// Scores of every voice for each speech frame, or nothing in silence.
fn listen(voices: &[Voice], on: &[bool], rows: &[Row], pitch: &[Option<f32>]) -> Vec<f32> {
    let k = voices.len();
    let mut out = vec![0f32; rows.len() * k];
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    let size = rows.len().div_ceil(workers).max(1);
    std::thread::scope(|s| {
        for (w, part) in out.chunks_mut(size * k).enumerate() {
            s.spawn(move || {
                for (i, line) in part.chunks_mut(k).enumerate() {
                    let i = i + w * size;
                    if on[i] {
                        line.iter_mut().zip(voices).for_each(|(o, v)| *o = v.score(&rows[i], pitch[i]));
                    }
                }
            });
        }
    });
    out
}

/// The cheapest path through the scores. Changing voice costs less across a pause.
fn follow(scores: &[f32], k: usize, on: &[bool]) -> Vec<Option<u8>> {
    let n = on.len();
    let mut from = vec![0u8; n * k];
    let mut total = vec![0f32; k];
    let mut quiet = 0usize;
    for i in 0..n {
        if !on[i] {
            quiet += 1;
            (0..k).for_each(|s| from[i * k + s] = s as u8);
            continue;
        }
        let cost = SWITCH / (1. + quiet as f32 / 15.).min(3.);
        quiet = 0;
        let best = (0..k).max_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap();
        let jump = total[best] - cost;
        for s in 0..k {
            from[i * k + s] = if jump > total[s] { best as u8 } else { s as u8 };
            total[s] = total[s].max(jump) + scores[i * k + s];
        }
        let top = total.iter().copied().fold(f32::MIN, f32::max);
        total.iter_mut().for_each(|t| *t -= top);
    }
    let mut state = (0..k).max_by(|a, b| total[*a].total_cmp(&total[*b])).unwrap_or(0) as u8;
    let mut out = vec![None; n];
    for i in (0..n).rev() {
        if on[i] {
            out[i] = Some(state);
        }
        state = from[i * k + state as usize];
    }
    out
}

/// How likely each state is in each frame, given everything before and after it.
fn belief(scores: &[f32], k: usize, on: &[bool]) -> Vec<f32> {
    let n = on.len();
    let stay = (-SWITCH / DOUBT).exp();
    let mut ahead = vec![1f32 / k as f32; n * k];
    let pass = |list: &mut [f32], order: &mut dyn Iterator<Item = usize>, last: bool, before: Option<&[f32]>| {
        let mut now = vec![1f32 / k as f32; k];
        for i in order {
            if on[i] {
                if last {
                    // The later half joins what the first pass knew.
                    let first = &before.unwrap()[i * k..(i + 1) * k];
                    let line = &mut list[i * k..(i + 1) * k];
                    let mut sum = 0.;
                    for s in 0..k {
                        line[s] = first[s] * now[s];
                        sum += line[s];
                    }
                    line.iter_mut().for_each(|v| *v /= sum.max(1e-30));
                }
                let row = &scores[i * k..(i + 1) * k];
                let top = row.iter().copied().fold(f32::MIN, f32::max);
                let lift: f32 = if last {
                    (0..k).map(|s| now[s] * ((row[s] - top) / DOUBT).exp()).sum::<f32>() * stay
                } else {
                    now.iter().sum::<f32>() * stay
                };
                let mut sum = 0.;
                for s in 0..k {
                    let heard = ((row[s] - top) / DOUBT).exp();
                    now[s] = if last { now[s] * heard + lift } else { (now[s] + lift) * heard };
                    sum += now[s];
                }
                now.iter_mut().for_each(|v| *v = (*v / sum.max(1e-30)).max(1e-20));
                if !last {
                    list[i * k..(i + 1) * k].copy_from_slice(&now);
                }
            }
        }
    };
    pass(&mut ahead, &mut (0..n), false, None);
    let mut out = vec![0f32; n * k];
    pass(&mut out, &mut (0..n).rev(), true, Some(&ahead));
    out
}

fn share_out(path: &[Option<u8>], k: usize, from: usize) -> Vec<Vec<usize>> {
    let mut lists = vec![Vec::new(); k];
    for (i, p) in path.iter().enumerate() {
        if let Some(p) = p {
            lists[*p as usize].push(from + i);
        }
    }
    lists
}

fn parts_for(frames: usize) -> usize {
    (frames / 60).clamp(1, 16)
}

/// How much better each voice explains frames of its own than the other voice does, per frame.
/// Every voice is judged on frames it did not learn from, so one voice against itself is near 0.
pub fn differ(a: &[usize], b: &[usize], rows: &[Row], pitch: &[Option<f32>], random: &mut Random) -> f32 {
    // Turns of about a second and a half go to each side in turn.
    let mut half = |list: &[usize], side: usize| -> Vec<usize> {
        let mine: Vec<usize> = list.chunks(75).skip(side).step_by(2).flatten().copied().collect();
        pick(if mine.is_empty() { list } else { &mine }, 4000, random)
    };
    let (a, b) = ([half(a, 0), half(a, 1)], [half(b, 0), half(b, 1)]);
    let parts = parts_for(a[0].len().min(b[0].len())).min(6);
    let mut train = |l: &[usize]| learn(l, rows, pitch, parts, random);
    let (va, vb) = ([train(&a[0]), train(&a[1])], [train(&b[0]), train(&b[1])]);
    let mut out = 0.;
    for side in 0..2 {
        let gain = |list: &[usize], own: &Voice, other: &Voice| {
            list.iter().map(|i| own.score(&rows[*i], pitch[*i]) - other.score(&rows[*i], pitch[*i])).sum::<f32>() / list.len().max(1) as f32
        };
        out += gain(&a[1 - side], &va[side], &vb[side]) + gain(&b[1 - side], &vb[side], &va[side]);
    }
    out / 4. / TRUST
}

/// What two people would sound like talking at once, made by adding their sounds together.
fn together(features: &Features, a: (&[usize], &Voice), b: (&[usize], &Voice), parts: usize, random: &mut Random) -> Voice {
    let shape = Shape::default();
    let mixed: Vec<Row> = (0..3000).map(|_| {
        let (x, y) = (&features.bands[a.0[random.below(a.0.len())]], &features.bands[b.0[random.below(b.0.len())]]);
        shape.of(&std::array::from_fn(|d| x[d] + y[d]))
    }).collect();
    let pitch = std::array::from_fn(|p| ((a.1.pitch[p].exp() + b.1.pitch[p].exp()) / 2.).ln());
    Voice { shape: Mixture::train(&mixed, parts, random), pitch }
}

/// Stretches where two people talk at once sound like a third person. Find such a group.
fn mixture_of_others(lists: &[Vec<usize>], features: &Features, random: &mut Random) -> Option<usize> {
    let Features { rows, pitch, .. } = features;
    let voices: Vec<Voice> = lists.iter().map(|l| learn(l, rows, pitch, parts_for(l.len()).min(8), random)).collect();
    let mut order: Vec<usize> = (0..lists.len()).collect();
    order.sort_by_key(|i| lists[*i].len());
    for (at, k) in order.iter().enumerate() {
        let sides: [Vec<usize>; 2] = std::array::from_fn(|s| lists[*k].chunks(75).skip(s).step_by(2).flatten().copied().collect());
        if sides[1].is_empty() {
            continue;
        }
        let parts = parts_for(sides[0].len()).min(6);
        let own: Vec<Voice> = sides.iter().map(|s| learn(s, rows, pitch, parts, random)).collect();
        let score = |v: &Voice, list: &[usize]| list.iter().map(|i| v.score(&rows[*i], pitch[*i])).sum::<f32>();
        let alone = score(&own[0], &sides[1]) + score(&own[1], &sides[0]);
        for (x, i) in order[at + 1..].iter().enumerate() {
            for j in &order[at + 1..][..x] {
                let both = together(features, (&lists[*i], &voices[*i]), (&lists[*j], &voices[*j]), 12, random);
                let gain = (alone - score(&both, &lists[*k])) / lists[*k].len() as f32 / TRUST;
                if gain < 0.6 {
                    return Some(*k);
                }
            }
        }
    }
    None
}

/// Frames of speech in one section, about two and a half minutes. Voices are told apart
/// section by section, because odd bits of one voice pile up in long recordings until they
/// look like somebody else.
const SECTION: usize = 7500;

struct Listener<'a> {
    features: &'a Features,
    on: &'a [bool],
    usual: Usual,
    random: Random,
}

impl Listener<'_> {
    /// How different two groups are for their size. Below 1 they are taken for one voice.
    fn apart(&mut self, a: &[usize], b: &[usize]) -> f32 {
        // A little speech holds only some of a voice's sounds, so it always looks more different.
        let fair = 1. + 20. / (a.len().min(b.len()) as f32).sqrt();
        differ(a, b, &self.features.rows, &self.features.pitch, &mut self.random) / fair
    }

    /// Groups of pieces that sound alike.
    fn sort(&self, pieces: &[(usize, usize)], limits: &Limits) -> Vec<Vec<usize>> {
        let (rows, pitch) = (&self.features.rows, &self.features.pitch);
        // Short pieces say little about a voice. They find their speaker in a later step.
        let long: Vec<_> = pieces.iter().filter(|p| p.1 - p.0 >= 40).copied().collect();
        let start = if long.is_empty() { pieces } else { &long };
        // Blocks keep long recordings from comparing every piece with every other.
        let mut groups: Vec<Group> = Vec::new();
        for block in start.chunks(200) {
            let block = block.iter().map(|p| Group::of(p.0, p.1, rows, pitch)).collect();
            groups.extend(gather(block, limits.least.max(1), &self.usual, limits.join));
        }
        let groups = gather(groups, limits.least.max(1), &self.usual, limits.join);
        let mut lists: Vec<Vec<usize>> = groups.iter().map(|g| g.pieces.iter().flat_map(|p| p.0..p.1).collect()).collect();
        // Voices heard for under a second and a half are left to the others.
        lists.sort_by_key(|l| std::cmp::Reverse(l.len()));
        while lists.len() > limits.least.max(1) && lists[lists.len() - 1].len() < 75 {
            lists.pop();
        }
        lists
    }

    /// Join groups that one voice explains as well as two, and listen to this part again.
    fn settle(&mut self, mut lists: Vec<Vec<usize>>, limits: &Limits, part: std::ops::Range<usize>) -> Vec<Vec<usize>> {
        let features = self.features;
        lists.sort_by_key(|l| std::cmp::Reverse(l.len()));
        lists.truncate(24);
        // Join on whole pieces first. Listening again too early would teach extra groups to
        // specialize in certain sounds, and then they no longer look like one voice.
        let mut listened = false;
        // A group gets a new name whenever it changes, so nothing is compared twice.
        let mut known: HashMap<(usize, usize), f32> = HashMap::new();
        let mut names: Vec<usize> = (0..lists.len()).collect();
        let mut newest = lists.len();
        loop {
            let mut best = (f32::MAX, 0, 0);
            for i in 0..lists.len() {
                for j in 0..i {
                    let d = *known.entry((names[i], names[j])).or_insert_with(|| self.apart(&lists[i], &lists[j]));
                    if d < best.0 {
                        best = (d, i, j);
                    }
                }
            }
            if lists.len() > limits.least.max(1) && (lists.len() > limits.most || best.0 < limits.join as f32) {
                let gone = lists.remove(best.1);
                names.remove(best.1);
                lists[best.2].extend(gone);
                (names[best.2], newest) = (newest, newest + 1);
                continue;
            }
            if limits.overlap && lists.len() > limits.least.max(1) {
                if let Some(k) = mixture_of_others(&lists, features, &mut self.random) {
                    lists.remove(k);
                    names.remove(k);
                    continue;
                }
            }
            if listened {
                return lists;
            }
            listened = true;
            for _ in 0..4 {
                let (on, rows, pitch) = (&self.on[part.clone()], &features.rows[part.clone()], &features.pitch[part.clone()]);
                let voices: Vec<Voice> = lists.iter().map(|l| learn(l, &features.rows, &features.pitch, parts_for(l.len()), &mut self.random)).collect();
                let path = follow(&listen(&voices, on, rows, pitch), voices.len(), on);
                let next = share_out(&path, voices.len(), part.start);
                // Someone the person asked for is not dropped for being hard to hear.
                let spare = next.iter().filter(|l| l.len() >= 75).count() >= limits.least;
                lists = lists.into_iter().zip(next).filter_map(|(old, new)| match new.len() {
                    75.. => Some(new),
                    _ if spare => (!new.is_empty()).then_some(new),
                    _ => Some(old),
                }).collect();
            }
            names = (newest..newest + lists.len()).collect();
            newest += lists.len();
        }
    }

    /// The frames of each voice.
    fn people(&mut self, pieces: &[(usize, usize)], limits: &Limits) -> Vec<Vec<usize>> {
        let n = self.on.len();
        let mut sections: Vec<Vec<(usize, usize)>> = vec![vec![]];
        let mut size = 0;
        let mut left: usize = pieces.iter().map(|p| p.1 - p.0).sum();
        for p in pieces {
            if size >= SECTION && left >= SECTION / 3 {
                sections.push(vec![]);
                size = 0;
            }
            sections.last_mut().unwrap().push(*p);
            size += p.1 - p.0;
            left -= p.1 - p.0;
        }
        if sections.len() > 1 {
            let local = Limits { least: 1, ..*limits };
            let mut all: Vec<Vec<usize>> = Vec::new();
            for section in &sections {
                let lists = self.sort(section, &local);
                let part = section[0].0..section[section.len() - 1].1;
                let found = self.settle(lists, &local, part);
                let before = all.len();
                for list in found {
                    let near = (0..before).map(|i| (self.apart(&all[i], &list), i)).min_by(|a, b| a.0.total_cmp(&b.0));
                    match near.filter(|n| n.0 < limits.join as f32) {
                        Some((_, i)) => all[i].extend(list),
                        None => all.push(list),
                    }
                }
            }
            let lists = self.settle(all, limits, 0..n);
            if lists.len() >= limits.least {
                return lists;
            }
        }
        let lists = self.sort(pieces, limits);
        self.settle(lists, limits, 0..n)
    }
}

/// A speaker who is only another voice's odd sounds. They are hardly ever heard alone, or they
/// speak in scraps cut from someone else's flow with no pause. Gives the one heard least.
fn nobody(path: &[Option<(u8, Option<u8>)>], k: usize) -> Option<usize> {
    let has = |i: usize, s: usize| path[i].is_some_and(|(a, b)| a as usize == s || b.is_some_and(|b| b as usize == s));
    (0..k).filter_map(|s| {
        // A turn goes on through the speaker's own pauses.
        let (mut mine, mut all): (Vec<(usize, usize)>, usize) = (Vec::new(), 0);
        for (from, to) in runs(path, |p| p.is_some_and(|(a, b)| a as usize == s || b.is_some_and(|b| b as usize == s))) {
            all += to - from;
            match mine.last_mut().filter(|t| path[t.1..from].iter().all(Option::is_none)) {
                Some(t) => t.1 = to,
                None => mine.push((from, to)),
            }
        }
        let alone = path.iter().filter(|p| **p == Some((s as u8, None))).count();
        // The other speaker stops exactly where this one starts, or the other way around.
        let swap = |inside: usize, outside: usize| (0..k).any(|o| o != s && has(outside, o) && !has(inside, o));
        let cut = mine.iter().filter(|r| (r.0 > 0 && swap(r.0, r.0 - 1)) || (r.1 < path.len() && swap(r.1 - 1, r.1))).count();
        let scraps = all < mine.len() * 75 && cut * 5 > mine.len() * 3;
        (alone * 4 < all || scraps).then_some((alone, s))
    }).min().map(|m| m.1)
}

pub fn find(features: &Features, limits: &Limits) -> Heard {
    let Features { speech: on, rows, pitch, .. } = features;
    let n = rows.len();
    let cut = pieces(on, rows);
    // Words fade in and out below the level that finds them.
    let mut wider = on.clone();
    for (a, b) in runs(on, |v| *v) {
        wider[a.saturating_sub(2)..(b + 2).min(n)].fill(true);
    }
    let on = &wider;
    if cut.is_empty() {
        return Heard { active: vec![], path: vec![None; n] };
    }
    // The usual shape inside one piece, which is nearly always one voice.
    let mut usual = [0f64; DIM * (DIM + 1) / 2];
    let mut weight = 0.;
    for p in cut.iter().filter(|p| p.1 - p.0 >= 40) {
        let g = Group::of(p.0, p.1, rows, pitch);
        usual.iter_mut().zip(g.shape.covariance()).for_each(|(u, c)| *u += c * g.shape.count);
        weight += g.shape.count;
    }
    if weight == 0. {
        let g = Group::of(cut[0].0, cut[0].1, rows, pitch);
        (usual, weight) = (g.shape.covariance(), 1.);
    }
    usual.iter_mut().for_each(|u| *u /= weight);
    (0..DIM).for_each(|i| usual[i * (i + 1) / 2 + i] += 1e-3);

    let mut listener = Listener { features, on, usual, random: Random(0x9E37_79B9_7F4A_7C15) };
    let mut lists = listener.people(&cut, limits);
    let mut random = listener.random;
    let (states, scores, path) = loop {
        let k = lists.len();
        let mut states: Vec<(u8, Option<u8>)> = (0..k as u8).map(|i| (i, None)).collect();
        if limits.overlap {
            states.extend((0..k as u8).flat_map(|i| (0..i).map(move |j| (j, Some(i)))));
        }
        let (mut scores, mut path) = (Vec::new(), Vec::new());
        for pass in 0..2 {
            if pass > 0 {
                // Learn each voice again from where it speaks alone.
                for (s, list) in lists.iter_mut().enumerate() {
                    let alone: Vec<usize> = (0..n).filter(|i| path[*i] == Some(s as u8)).collect();
                    if alone.len() >= 75 {
                        *list = alone;
                    }
                }
            }
            let mut voices: Vec<Voice> = lists.iter().map(|l| learn(l, rows, pitch, parts_for(l.len()), &mut random)).collect();
            for (a, b) in &states[k..] {
                let (a, b) = (*a as usize, b.unwrap() as usize);
                voices.push(together(features, (&lists[a], &voices[a]), (&lists[b], &voices[b]), 24, &mut random));
            }
            scores = listen(&voices, on, rows, pitch);
            scores.chunks_mut(states.len()).for_each(|l| l[k..].iter_mut().for_each(|v| *v += PAIR_START));
            path = follow(&scores, states.len(), on);
        }
        let odd = nobody(&path.iter().map(|p| p.map(|p| states[p as usize])).collect::<Vec<_>>(), k);
        match odd.filter(|_| k > limits.least.max(1)) {
            Some(s) => {
                lists.remove(s);
            }
            None => break (states, scores, path),
        }
    };
    let (k, wide) = (lists.len(), states.len());
    let sure = belief(&scores, wide, on);
    let mut active = vec![vec![0f32; n]; k];
    for i in (0..n).filter(|i| on[*i]) {
        for (s, state) in states.iter().enumerate() {
            let p = sure[i * wide + s];
            active[state.0 as usize][i] += p;
            if let Some(b) = state.1 {
                active[b as usize][i] += p;
            }
        }
    }
    let path = path.into_iter().map(|p| p.map(|p| states[p as usize])).collect();
    Heard { active, path }
}
