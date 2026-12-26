//! Which scene and which line of a new version came from which one of the old version.
//! Scene numbers are only a hint: they change whenever a scene is added before them.
use crate::model::*;
use std::collections::{HashMap, HashSet};

pub struct Pair {
    pub old: usize,
    pub new: usize,
    /// Share of words in common, 0 to 1.
    pub same: f64,
    pub moved: bool,
    /// Old and new element positions.
    pub elements: Vec<(usize, usize)>,
}

pub struct Matches {
    pub pairs: Vec<Pair>,
    /// A line that now sits in another scene: old (scene, element), new (scene, element).
    pub carried: Vec<((usize, usize), (usize, usize))>,
    /// New scenes that a version before the old one already had.
    pub revived: HashSet<usize>,
}

fn key(e: &Element) -> u64 {
    hash(&[&format!("{:?}", e.kind), &plain(&e.text).to_lowercase()])
}

fn place(s: &Scene) -> String {
    format!("{} {}", s.setting.as_deref().unwrap_or(""), plain(s.place.as_deref().unwrap_or(""))).to_lowercase()
}

pub fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}').filter(|w| !w.is_empty()).map(str::to_lowercase)
}

/// Positions of a longest rising run: everything outside it has moved.
pub fn rising(v: &[usize]) -> HashSet<usize> {
    let (mut tails, mut back): (Vec<usize>, Vec<Option<usize>>) = (vec![], vec![None; v.len()]);
    for i in 0..v.len() {
        let at = tails.partition_point(|t| v[*t] < v[i]);
        back[i] = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let (mut keep, mut at) = (HashSet::new(), tails.last().copied());
    while let Some(i) = at {
        keep.insert(i);
        at = back[i];
    }
    keep
}

/// Word counts of one scene, sorted by word.
type Bag = Vec<(u32, u32)>;

struct Words {
    index: HashMap<String, u32>,
    weight: Vec<f64>,
}

impl Words {
    fn bag(&mut self, s: &Scene) -> Bag {
        let mut ids: Vec<u32> = Vec::new();
        for e in s.elements.iter().filter(|e| e.kind != Kind::Heading && e.kind.on_the_page()) {
            for w in words(&e.text) {
                let n = self.index.len() as u32;
                ids.push(*self.index.entry(w).or_insert(n));
            }
        }
        ids.sort_unstable();
        let mut bag: Bag = Vec::new();
        for id in ids {
            match bag.last_mut() {
                Some(l) if l.0 == id => l.1 += 1,
                _ => bag.push((id, 1)),
            }
        }
        bag
    }

    fn total(&self, a: &Bag) -> f64 {
        a.iter().map(|(w, n)| self.weight[*w as usize] * *n as f64).sum()
    }

    fn shared(&self, a: &Bag, b: &Bag) -> f64 {
        let (mut i, mut j, mut sum) = (0, 0, 0.);
        while i < a.len() && j < b.len() {
            match a[i].0.cmp(&b[j].0) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    sum += self.weight[a[i].0 as usize] * a[i].1.min(b[j].1) as f64;
                    (i, j) = (i + 1, j + 1);
                }
            }
        }
        sum
    }

    fn alike(&self, a: &Bag, b: &Bag) -> f64 {
        let all = self.total(a) + self.total(b);
        if all == 0. { 0. } else { 2. * self.shared(a, b) / all }
    }
}

/// Shared words without weights. In a script of one or two scenes nearly every word counts as common.
fn plainly(a: &Bag, b: &Bag) -> f64 {
    let count = |x: &Bag| x.iter().map(|w| w.1).sum::<u32>();
    let other: HashMap<u32, u32> = b.iter().copied().collect();
    let same: u32 = a.iter().map(|(id, n)| *n.min(other.get(id).unwrap_or(&0))).sum();
    2. * same as f64 / (count(a) + count(b)).max(1) as f64
}

pub fn alike(a: &str, b: &str) -> f64 {
    let mut left: HashMap<String, i32> = HashMap::new();
    let (mut n, mut same) = (0, 0);
    for w in words(a) {
        *left.entry(w).or_default() += 1;
        n += 1;
    }
    for w in words(b) {
        n += 1;
        if let Some(c) = left.get_mut(&w).filter(|c| **c > 0) {
            *c -= 1;
            same += 1;
        }
    }
    if n == 0 { 0. } else { 2. * same as f64 / n as f64 }
}

pub fn compare(old: &Script, new: &Script) -> Matches {
    let (a, b) = (&old.scenes, &new.scenes);
    let mut to_new: Vec<Option<(usize, f64)>> = vec![None; a.len()];
    let mut taken = vec![false; b.len()];
    // Untouched scenes, in order when there are several alike.
    let whole = |s: &Scene| hash(&s.elements.iter().map(|e| key(e).to_string()).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>());
    let mut exact: HashMap<u64, std::collections::VecDeque<usize>> = HashMap::new();
    for (j, s) in b.iter().enumerate().filter(|(_, s)| !s.omitted) {
        exact.entry(whole(s)).or_default().push_back(j);
    }
    for (i, s) in a.iter().enumerate() {
        if let Some(j) = exact.get_mut(&whole(s)).and_then(|q| q.pop_front()) {
            to_new[i] = Some((j, 1.));
            taken[j] = true;
        }
    }
    // The rest by the words they share. Rare words point at the candidates.
    let mut w = Words { index: HashMap::new(), weight: vec![] };
    let left: Vec<Bag> = a.iter().map(|s| w.bag(s)).collect();
    let right: Vec<Bag> = b.iter().map(|s| w.bag(s)).collect();
    let mut spread = vec![0u32; w.index.len()];
    left.iter().chain(&right).flatten().for_each(|(id, _)| spread[*id as usize] += 1);
    let all = (a.len() + b.len()) as f64;
    w.weight = spread.iter().map(|n| (all / *n as f64).ln() + 0.1).collect();
    let mut holders: Vec<Vec<u32>> = vec![vec![]; spread.len()];
    let mut places: HashMap<String, Vec<usize>> = HashMap::new();
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    for (j, s) in b.iter().enumerate().filter(|(j, _)| !taken[*j]) {
        right[j].iter().for_each(|(id, _)| holders[*id as usize].push(j as u32));
        places.entry(place(s)).or_default().push(j);
        if let Some(n) = &s.number {
            numbers.insert(n, j);
        }
    }
    let open: Vec<usize> = (0..a.len()).filter(|i| to_new[*i].is_none() && !a[*i].omitted).collect();
    let mut choices: Vec<(f64, f64, usize, usize)> = Vec::new();
    for &i in &open {
        let mut near: HashSet<usize> = HashSet::new();
        let mut hits: HashMap<u32, f64> = HashMap::new();
        for (id, _) in left[i].iter().filter(|(id, _)| holders[*id as usize].len() <= 40) {
            holders[*id as usize].iter().for_each(|j| *hits.entry(*j).or_default() += w.weight[*id as usize]);
        }
        let mut best: Vec<_> = hits.into_iter().collect();
        best.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
        near.extend(best.iter().take(12).map(|x| x.0 as usize));
        let here = place(&a[i]);
        let same_place = places.get(&here).map(Vec::as_slice).unwrap_or_default();
        let at = same_place.partition_point(|j| *j * a.len() < i * b.len());
        near.extend(&same_place[at.saturating_sub(6)..(at + 6).min(same_place.len())]);
        near.extend(a[i].number.as_deref().and_then(|n| numbers.get(n)));
        for j in near {
            let same = w.alike(&left[i], &right[j]);
            let home = place(&b[j]) == here;
            // The same place with none of the same words is another scene, not a revision.
            let bare = left[i].is_empty() && right[j].is_empty();
            if !b[j].omitted && (same >= 0.4 || home && (same >= 0.15 || bare || plainly(&left[i], &right[j]) >= 0.35)) {
                let number = a[i].number.is_some() && a[i].number == b[j].number;
                let drift = (i as f64 / a.len() as f64 - j as f64 / b.len() as f64).abs();
                choices.push((same + 0.2 * home as u8 as f64 + 0.05 * number as u8 as f64 - 0.05 * drift, same, i, j));
            }
        }
    }
    choices.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.2, x.3).cmp(&(y.2, y.3))));
    for (_, same, i, j) in choices {
        if to_new[i].is_none() && !taken[j] {
            to_new[i] = Some((j, same));
            taken[j] = true;
        }
    }
    // "OMITTED" keeps the number of the scene it replaces. Without one, it pairs with an "OMITTED"
    // between the same neighbors.
    let mut before = None;
    for i in 0..a.len() {
        if to_new[i].is_none() && (a[i].number.is_some() || a[i].omitted) {
            let range = if a[i].number.is_some() {
                0..b.len()
            } else {
                let after = to_new[i..].iter().flatten().next().map_or(b.len(), |m| m.0);
                before.map_or(0, |j| j + 1)..after
            };
            if let Some(j) = range.into_iter().find(|j| !taken[*j] && b[*j].omitted && b[*j].number == a[i].number) {
                to_new[i] = Some((j, 0.));
                taken[j] = true;
            }
        }
        before = to_new[i].map(|m| m.0).or(before);
    }
    let found: Vec<(usize, usize, f64)> = to_new.iter().enumerate().filter_map(|(i, m)| m.map(|(j, s)| (i, j, s))).collect();
    let still = rising(&found.iter().map(|f| f.1).collect::<Vec<_>>());
    let pairs: Vec<Pair> = found
        .iter()
        .enumerate()
        .map(|(n, &(i, j, same))| Pair { old: i, new: j, same, moved: !still.contains(&n), elements: align(&a[i].elements, &b[j].elements) })
        .collect();
    // Lines cut from one scene and pasted into another.
    let (mut old_used, mut new_used) = (HashSet::new(), HashSet::new());
    for p in &pairs {
        for (x, y) in &p.elements {
            old_used.insert((p.old, *x));
            new_used.insert((p.new, *y));
        }
    }
    let mut loose: HashMap<u64, std::collections::VecDeque<(usize, usize)>> = HashMap::new();
    let travels = |e: &Element| matches!(e.kind, Kind::Action | Kind::Dialogue | Kind::Shot) && e.text.len() >= 12;
    for (i, s) in a.iter().enumerate() {
        for (x, e) in s.elements.iter().enumerate().filter(|(x, e)| travels(e) && !old_used.contains(&(i, *x))) {
            loose.entry(key(e)).or_default().push_back((i, x));
        }
    }
    let mut carried = Vec::new();
    for (j, s) in b.iter().enumerate() {
        for (y, e) in s.elements.iter().enumerate().filter(|(y, e)| travels(e) && !new_used.contains(&(j, *y))) {
            if let Some(from) = loose.get_mut(&key(e)).and_then(|q| q.pop_front()) {
                carried.push((from, (j, y)));
            }
        }
    }
    Matches { pairs, carried, revived: HashSet::new() }
}

/// Unchanged elements first, then edited ones between them.
fn align(a: &[Element], b: &[Element]) -> Vec<(usize, usize)> {
    let (x, y): (Vec<u64>, Vec<u64>) = (a.iter().map(key).collect(), b.iter().map(key).collect());
    let mut start = 0;
    while start < x.len().min(y.len()) && x[start] == y[start] {
        start += 1;
    }
    let mut end = 0;
    while end < x.len().min(y.len()) - start && x[x.len() - 1 - end] == y[y.len() - 1 - end] {
        end += 1;
    }
    let mut same: Vec<(usize, usize)> = (0..start).map(|i| (i, i)).collect();
    let (m, n) = (x.len() - start - end, y.len() - start - end);
    if m * n <= 4_000_000 {
        let mut best = vec![0u32; (m + 1) * (n + 1)];
        let at = |i: usize, j: usize| i * (n + 1) + j;
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                best[at(i, j)] = if x[start + i] == y[start + j] { best[at(i + 1, j + 1)] + 1 } else { best[at(i + 1, j)].max(best[at(i, j + 1)]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < m && j < n {
            if x[start + i] == y[start + j] {
                same.push((start + i, start + j));
                (i, j) = (i + 1, j + 1);
            } else if best[at(i + 1, j)] >= best[at(i, j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    } else {
        // A very long scene: hold on to the lines that appear once in both versions.
        let mut once: HashMap<u64, (usize, usize, usize)> = HashMap::new();
        x[start..start + m].iter().for_each(|k| once.entry(*k).or_default().0 += 1);
        for (j, k) in y[start..start + n].iter().enumerate() {
            if let Some(o) = once.get_mut(k) {
                *o = (o.0, o.1 + 1, start + j);
            }
        }
        let anchors: Vec<(usize, usize)> =
            (start..start + m).filter_map(|i| once.get(&x[i]).filter(|o| o.0 == 1 && o.1 == 1).map(|o| (i, o.2))).collect();
        let keep = rising(&anchors.iter().map(|p| p.1).collect::<Vec<_>>());
        same.extend(anchors.iter().enumerate().filter(|(n, _)| keep.contains(n)).map(|(_, p)| *p));
    }
    same.extend((0..end).rev().map(|k| (x.len() - 1 - k, y.len() - 1 - k)));
    let mut out = Vec::with_capacity(same.len());
    let (mut i, mut j) = (0, 0);
    for (p, q) in same.into_iter().chain([(x.len(), y.len())]) {
        while i < p && j < q {
            // The nearest later line of the same kind that reads alike.
            let found = (j..q.min(j + 40)).find(|k| {
                a[i].kind == b[*k].kind
                    && (matches!(a[i].kind, Kind::Heading) || matches!(a[i].kind, Kind::Character) && p - i == q - k || alike(&a[i].text, &b[*k].text) >= 0.4)
            });
            if let Some(k) = found {
                out.push((i, k));
                j = k + 1;
            }
            i += 1;
        }
        if p < x.len() && q < y.len() {
            out.push((p, q));
        }
        (i, j) = (p + 1, q + 1);
    }
    out
}

/// New scene to retired scene: the same place and mostly the same words. A heading alone is not
/// enough, because a new scene may play in the same room.
fn revive(old: &Script, new: &Script, m: &Matches) -> Vec<(usize, usize)> {
    let paired: HashSet<usize> = m.pairs.iter().map(|p| p.new).collect();
    // A scene under "OMITTED" still has its ID. It is free again once that line is gone.
    let live: HashSet<&str> = m.pairs.iter().map(|p| old.scenes[p.old].id.as_str()).collect();
    let mut w = Words { index: HashMap::new(), weight: vec![] };
    let count = |b: &Bag| b.iter().map(|x| x.1).sum::<u32>();
    // The retired scenes in one place, and which of them hold each word how often.
    #[derive(Default)]
    struct Home {
        scenes: Vec<(usize, u32)>,
        holders: HashMap<u32, Vec<(usize, u32)>>,
    }
    let mut homes: HashMap<String, Home> = HashMap::new();
    for (r, s) in old.retired.iter().enumerate().filter(|(_, s)| !live.contains(s.id.as_str())) {
        let (home, bag) = (homes.entry(place(s)).or_default(), w.bag(s));
        bag.iter().for_each(|(id, n)| home.holders.entry(*id).or_default().push((home.scenes.len(), *n)));
        home.scenes.push((r, count(&bag)));
    }
    let (mut out, mut back) = (Vec::new(), HashSet::new());
    for (j, s) in new.scenes.iter().enumerate().filter(|(j, s)| !s.omitted && !paired.contains(j)) {
        let Some(home) = homes.get(&place(s)) else { continue };
        let bag = w.bag(s);
        let (mine, mut same) = (count(&bag), vec![0; home.scenes.len()]);
        for (id, n) in &bag {
            home.holders.get(id).into_iter().flatten().for_each(|(at, m)| same[*at] += n.min(m));
        }
        let share = |at: usize, theirs: u32| if mine + theirs == 0 { 1. } else { 2. * same[at] as f64 / (mine + theirs) as f64 };
        let open = home.scenes.iter().enumerate().filter(|(_, x)| !back.contains(&x.0)).map(|(at, x)| (x.0, share(at, x.1)));
        if let Some((r, _)) = open.filter(|x| x.1 >= 0.5).max_by(|x, y| x.1.total_cmp(&y.1)) {
            back.insert(r);
            out.push((j, r));
        }
    }
    out
}

/// Give the new version the IDs of the old one wherever they are the same scene or line.
/// A new ID never repeats one that an earlier version used.
pub fn inherit(old: &Script, new: &mut Script) -> Matches {
    let mut m = compare(old, new);
    let ids = |s: &Scene| std::iter::once(s.id.clone()).chain(s.elements.iter().map(|e| e.id.clone())).collect::<Vec<_>>();
    let mut used: HashSet<String> = old.scenes.iter().chain(&old.retired).chain(&new.retired).flat_map(ids).collect();
    let mut kept: HashSet<(usize, Option<usize>)> = HashSet::new();
    let mut given: HashSet<String> = HashSet::new();
    for p in &m.pairs {
        new.scenes[p.new].id = old.scenes[p.old].id.clone();
        kept.insert((p.new, None));
        for (x, y) in &p.elements {
            new.scenes[p.new].elements[*y].id = old.scenes[p.old].elements[*x].id.clone();
            given.insert(old.scenes[p.old].elements[*x].id.clone());
            kept.insert((p.new, Some(*y)));
        }
    }
    for ((i, x), (j, y)) in &m.carried {
        new.scenes[*j].elements[*y].id = old.scenes[*i].elements[*x].id.clone();
        given.insert(old.scenes[*i].elements[*x].id.clone());
        kept.insert((*j, Some(*y)));
    }
    let revived = revive(old, new, &m);
    for (j, r) in &revived {
        let (s, was) = (&mut new.scenes[*j], &old.retired[*r]);
        s.id = was.id.clone();
        kept.insert((*j, None));
        for (x, y) in align(&was.elements, &s.elements) {
            // A line that lives on in another scene stays there.
            if !kept.contains(&(*j, Some(y))) && given.insert(was.elements[x].id.clone()) {
                s.elements[y].id = was.elements[x].id.clone();
                kept.insert((*j, Some(y)));
            }
        }
    }
    for (j, s) in new.scenes.iter_mut().enumerate() {
        if !kept.contains(&(j, None)) {
            s.id = unique(std::mem::take(&mut s.id), &mut used);
        }
        for (y, e) in s.elements.iter_mut().enumerate() {
            if !kept.contains(&(j, Some(y))) {
                e.id = unique(std::mem::take(&mut e.id), &mut used);
            }
        }
    }
    // What this version no longer has, the newest copy first.
    let to: HashMap<usize, usize> = m.pairs.iter().map(|p| (p.old, p.new)).collect();
    let gone = old.scenes.iter().enumerate().filter(|(i, s)| !s.omitted && to.get(i).is_none_or(|j| new.scenes[*j].omitted)).map(|(_, s)| s);
    let mut seen: HashSet<&str> = new.scenes.iter().filter(|s| !s.omitted).map(|s| s.id.as_str()).collect();
    new.retired = gone.chain(&old.retired).chain(&new.retired).filter(|s| seen.insert(&s.id)).cloned().collect();
    // An "OMITTED" line that turned back into its scene is one scene with a history, not two.
    for (j, r) in revived {
        m.revived.insert(j);
        if let Some(i) = old.scenes.iter().position(|s| s.omitted && s.id == old.retired[r].id) {
            m.pairs.push(Pair { old: i, new: j, same: 0., moved: false, elements: vec![] });
        }
    }
    summarize(new);
    m
}
