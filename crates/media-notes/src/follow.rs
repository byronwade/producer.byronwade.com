//! Keeping a note on the same picture after the movie was edited: old frame, to source time, to new frame.
use crate::{
    facts::Story,
    movie::{end, int, num, word, Clip, Movie},
};
use std::collections::HashMap;

pub struct Follow<'a> {
    old: &'a Movie,
    new: &'a Movie,
    /// Clips of the old movie by time: picture first, then sound, then the rest.
    layers: [Vec<&'a Clip>; 3],
    longest: [i64; 3],
    by_asset: HashMap<&'a str, Vec<&'a Clip>>,
}

fn speed(c: &Clip) -> f64 {
    c.get("speed").and_then(serde_json::Value::as_f64).unwrap_or(1.)
}
fn reversed(c: &Clip) -> bool {
    c.get("reverse") == Some(&serde_json::Value::Bool(true))
}

impl<'a> Follow<'a> {
    pub fn new(old: &'a Movie, new: &'a Movie) -> Follow<'a> {
        let mut layers = [Vec::new(), Vec::new(), Vec::new()];
        for c in old.clips() {
            let k = match (old.role(c), word(c, "kind")) {
                ("picture", _) => 0,
                ("dialogue", "audio") => 1,
                _ => 2,
            };
            layers[k].push(c);
        }
        layers.iter_mut().for_each(|l| l.sort_by_key(|c| int(c, "at")));
        let longest = [0, 1, 2].map(|k| layers[k].iter().map(|c| int(c, "n")).max().unwrap_or(0));
        let mut by_asset: HashMap<&str, Vec<&Clip>> = HashMap::new();
        for c in new.clips().filter(|c| !word(c, "asset").is_empty()) {
            by_asset.entry(word(c, "asset")).or_default().push(c);
        }
        Follow { old, new, layers, longest, by_asset }
    }

    /// Where an old stretch plays now, joined where it still plays in one piece. Empty when it is gone.
    pub fn stretch(&self, from: i64, to: i64) -> Option<Vec<(i64, i64)>> {
        for (layer, longest) in self.layers.iter().zip(self.longest) {
            let first = layer.partition_point(|c| int(c, "at") <= from - longest);
            let here: Vec<&&Clip> = layer[first..].iter().take_while(|c| int(c, "at") < to).filter(|c| end(c) > from).collect();
            if here.is_empty() {
                continue;
            }
            let mut found: Vec<(i64, i64)> = here.iter().flat_map(|c| self.one(c, from.max(int(c, "at")), to.min(end(c)))).collect();
            found.sort_unstable();
            let mut joined: Vec<(i64, i64)> = Vec::new();
            for s in found {
                match joined.last_mut().filter(|l| s.0 <= l.1) {
                    Some(l) => l.1 = l.1.max(s.1),
                    None => joined.push(s),
                }
            }
            return Some(joined);
        }
        None
    }

    fn one(&self, c: &Clip, from: i64, to: i64) -> Vec<(i64, i64)> {
        let fps = self.old.rate.fps();
        if word(c, "asset").is_empty() || speed(c) <= 0. || reversed(c) || word(c, "kind") == "image" {
            // Titles, stills and special motion follow their own clip.
            let Some(n) = self.new.clip(word(c, "id")) else { return vec![] };
            let (a, b) = (from - int(c, "at") + int(n, "at"), to - int(c, "at") + int(n, "at"));
            return if a < end(n) { vec![(a, b.min(end(n)))] } else { vec![] };
        }
        let source = |f: i64| num(c, "src") + (f - int(c, "at")) as f64 * speed(c) / fps;
        let (a, b) = (source(from), source(to));
        let place = |n: &Clip| {
            if speed(n) <= 0. || reversed(n) {
                return None;
            }
            let at = |t: f64| ((t - num(n, "src")) * self.new.rate.fps() / speed(n)).round() as i64;
            let (x, y) = (at(a).max(0), at(b).min(int(n, "n")));
            (x < y).then(|| (x + int(n, "at"), y + int(n, "at")))
        };
        // The same footage can be used twice. A clip that already had another name back then is another use of it.
        let mine = |n: &Clip| word(n, "id") == word(c, "id") || self.old.clip(word(n, "id")).is_none();
        let all: Vec<&&Clip> = self.by_asset.get(word(c, "asset")).into_iter().flatten().filter(|n| self.new.role(n) == self.old.role(c) && mine(n)).collect();
        let spans: Vec<(&&&Clip, (i64, i64))> = all.iter().filter_map(|n| Some((n, place(n)?))).collect();
        let covered: i64 = spans.iter().map(|s| s.1 .1 - s.1 .0).sum();
        if covered > to - from {
            if let Some(same) = spans.iter().find(|s| word(s.0, "id") == word(c, "id")) {
                return vec![same.1];
            }
        }
        spans.into_iter().map(|s| s.1).collect()
    }
}

pub enum Now {
    Same((i64, i64)),
    Shorter((i64, i64)),
    Split(Vec<(i64, i64)>),
    Gone,
    Unknown,
}

impl Follow<'_> {
    pub fn moment(&self, from: i64, to: i64) -> Now {
        let point = from == to;
        let (a, b) = if point && from >= self.old.length { (from - 1, from) } else { (from, to.max(from + 1)) };
        match self.stretch(a, b).as_deref() {
            None => Now::Unknown,
            Some([]) => Now::Gone,
            Some([one]) if point => Now::Same((one.0, one.0)),
            Some([one]) if one.1 - one.0 == b - a => Now::Same(*one),
            Some([one]) => Now::Shorter(*one),
            Some(many) => Now::Split(many.to_vec()),
        }
    }
    pub fn shot(&self, old: &Story, new: &Story, shot: usize) -> Option<usize> {
        let s = &old.shots[shot];
        // The most of this shot that is still there decides which shot it is now.
        self.stretch(s.from, s.to)?.into_iter().max_by_key(|x| x.1 - x.0).and_then(|x| new.shot_at((x.0 + x.1) / 2))
    }
}
