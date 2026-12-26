//! Notes that cannot both be followed, found in one pass over time.
use crate::{
    movie::{end, int, word, Edit, Movie},
    rules::Class,
};
use std::collections::{BTreeMap, HashSet};

/// What one note wants, and where.
pub struct Stand<'a> {
    pub id: &'a str,
    pub class: Class,
    pub from: i64,
    pub to: i64,
    pub edit: Option<&'a Edit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clash {
    pub a: String,
    pub b: String,
    pub same: bool,
    pub why: &'static str,
}

/// More pairs than this help nobody.
pub const MOST: usize = 5000;

/// The frames that an edit touches. A clip that is not in the movie has none.
pub fn reach(m: &Movie, e: &Edit) -> (i64, i64) {
    let (from, to) = match e {
        Edit::Remove { from, to } | Edit::Level { from, to, .. } => (*from, *to),
        Edit::Move { from, to, before } => ((*from).min(*before), (*to).max(*before)),
        Edit::AddText { from, frames, .. } => (*from, from + frames),
        Edit::Extend { clip, start, .. } => m.clip(clip).map_or((0, 0), |c| if *start { (int(c, "at"), int(c, "at") + 1) } else { (end(c) - 1, end(c)) }),
        e => match e.clips() {
            Some(clips) => m.known(clips).reach,
            None => e.clip_ids().iter().filter_map(|c| m.clip(c)).fold((i64::MAX, 0), |s, c| (s.0.min(int(c, "at")), s.1.max(end(c)))),
        },
    };
    (from.min(to), to)
}

pub fn find(m: &Movie, mut stands: Vec<Stand>) -> (Vec<Clash>, bool) {
    for s in &mut stands {
        if let Some(e) = s.edit {
            (s.from, s.to) = reach(m, e);
        }
        s.to = s.to.max(s.from + 1);
    }
    let mut order: Vec<usize> = (0..stands.len()).collect();
    order.sort_by_key(|i| stands[*i].from);
    let (mut open, mut found): (BTreeMap<(i64, usize), usize>, Vec<Clash>) = Default::default();
    for i in order {
        let s = &stands[i];
        open = open.split_off(&(s.from + 1, 0));
        for j in open.values() {
            let (a, b) = if *j < i { (&stands[*j], s) } else { (s, &stands[*j]) };
            if let Some((same, why)) = clash(m, a, b) {
                if found.len() == MOST {
                    return (found, true);
                }
                found.push(Clash { a: a.id.into(), b: b.id.into(), same, why });
            }
        }
        // Kind words that nothing can clash with still count, because a removal can.
        open.insert((s.to, i), i);
    }
    (found, false)
}

fn clash(m: &Movie, a: &Stand, b: &Stand) -> Option<(bool, &'static str)> {
    if let (Some(x), Some(y)) = (a.edit, b.edit) {
        if x == y {
            return Some((true, "These notes ask for the same change"));
        }
        return edits(m, x, y).or_else(|| edits(m, y, x)).map(|why| (false, why));
    }
    let (edit, other) = match (a.edit, b.edit) {
        (Some(e), None) => (e, b),
        (None, Some(e)) => (e, a),
        _ => return None,
    };
    spared(edit, other.class, other.from, other.to).map(|why| (false, why))
}

/// Does a note without an edit speak for what this edit removes?
pub fn spared(edit: &Edit, class: Class, from: i64, to: i64) -> Option<&'static str> {
    let Edit::Remove { from: a, to: b } = edit else { return None };
    let shared = (*b).min(to) - (*a).max(from);
    match class {
        Class::Keep if shared > 0 => Some("One note wants to keep what the other removes"),
        // Praise for a whole minute does not protect every second of it.
        Class::Praise if shared * 2 >= to - from => Some("One note likes what the other removes"),
        _ => None,
    }
}

fn edits(m: &Movie, x: &Edit, y: &Edit) -> Option<&'static str> {
    use Edit::*;
    let shared = |a: &Edit, b: &Edit| {
        if let (Some(a), Some(b)) = (a.clips(), b.clips()) {
            if std::rc::Rc::ptr_eq(a, b) {
                return !a.is_empty();
            }
        }
        let (a, b) = (a.clip_ids(), b.clip_ids());
        if a.len().min(b.len()) < 8 {
            return a.iter().any(|c| b.contains(c));
        }
        let b: HashSet<&str> = b.into_iter().collect();
        a.iter().any(|c| b.contains(c))
    };
    match (x, y) {
        (Remove { from, to }, Extend { .. }) => {
            let (a, b) = reach(m, y);
            (*from < b && a < *to).then_some("One note shortens this shot and the other makes it longer")
        }
        (Remove { from, to }, Move { from: a, to: b, before }) => (from < b && a < to || from < before && before < to).then_some("One note moves what the other removes"),
        (Remove { .. }, Remove { .. }) => None,
        (Remove { from, to }, _) => {
            let (a, b) = reach(m, y);
            (*from <= a && b <= *to).then_some("One note changes what the other removes")
        }
        (Move { from, to, before }, Move { from: a, to: b, before: other }) => {
            let crossed = from < b && a < to || from < other && other < to || a < before && before < b || before == other;
            crossed.then_some("Both notes move the same part")
        }
        (Move { from, to, .. }, Extend { .. }) => {
            let (a, b) = reach(m, y);
            (*from < b && a < *to).then_some("Both notes change the time of the same shot")
        }
        (Extend { clip, start, .. }, Extend { clip: c, start: s, .. }) => (clip == c && start == s).then_some("Both notes change the time of the same shot"),
        (Level { from, to, .. }, Level { from: a, to: b, .. }) => (from < b && a < to && shared(x, y)).then_some("Both notes change the loudness of the same sound"),
        (Color { field, .. }, Color { field: other, .. }) => (field == other && shared(x, y)).then_some("Both notes change the same color setting"),
        (Text { old, .. }, Text { old: other, .. }) => {
            let apart = matches!((old, other), (Some(a), Some(b)) if !a.contains(b.as_str()) && !b.contains(a.as_str()));
            (!apart && shared(x, y)).then_some("Both notes change the same words")
        }
        (Shift { .. }, Shift { .. }) | (Lengthen { .. }, Lengthen { .. }) => shared(x, y).then_some("Both notes change the time of the same clip"),
        (Replace { clip, asset }, Extend { clip: c, start, frames }) => {
            let same = m.group(clip).iter().any(|x| word(x, "id") == c);
            (same && !Edit::fits(m, clip, asset, *start, *frames)).then_some("The new media is too short to make this shot longer too")
        }
        (Replace { .. }, Replace { .. }) => shared(x, y).then_some("Both notes replace the same shot"),
        (Delete { .. }, _) => shared(x, y).then_some("One note changes what the other removes"),
        _ => None,
    }
}
