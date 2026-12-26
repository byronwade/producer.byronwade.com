//! Where the object is in each picture, read from a mask, a track or boxes a person gave.
use crate::{list, media_file, read_json, same_file, video::{measure, Grays, Info}, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A yes-or-no mask as runs along each row.
#[derive(Clone, Default)]
pub struct Spans {
    top: usize,
    rows: Vec<u32>,
    runs: Vec<(u16, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}
impl Area {
    pub fn grown(&self, by: usize, w: usize, h: usize) -> Area {
        Area { x0: self.x0.saturating_sub(by), y0: self.y0.saturating_sub(by), x1: (self.x1 + by).min(w), y1: (self.y1 + by).min(h) }
    }
    pub fn w(&self) -> usize {
        self.x1 - self.x0
    }
    pub fn h(&self) -> usize {
        self.y1 - self.y0
    }
}

impl Spans {
    pub fn new(a: Area, inside: impl Fn(usize, usize) -> bool) -> Spans {
        let mut s = Spans { top: a.y0, rows: vec![0], runs: vec![] };
        for y in a.y0..a.y1 {
            let mut from = None;
            for x in a.x0..=a.x1 {
                match (x < a.x1 && inside(x, y), from) {
                    (true, None) => from = Some(x),
                    (false, Some(f)) => {
                        s.runs.push((f as u16, x as u16));
                        from = None;
                    }
                    _ => {}
                }
            }
            s.rows.push(s.runs.len() as u32);
        }
        s
    }
    pub fn row(&self, y: usize) -> &[(u16, u16)] {
        match y.checked_sub(self.top).filter(|r| r + 1 < self.rows.len()) {
            Some(r) => &self.runs[self.rows[r] as usize..self.rows[r + 1] as usize],
            None => &[],
        }
    }
    pub fn has(&self, x: usize, y: usize) -> bool {
        self.row(y).iter().any(|r| (r.0 as usize..r.1 as usize).contains(&x))
    }
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }
    pub fn count(&self) -> usize {
        self.runs.iter().map(|r| (r.1 - r.0) as usize).sum()
    }
    pub fn area(&self) -> Option<Area> {
        let used = |r: &usize| self.rows[*r] < self.rows[*r + 1];
        let n = self.rows.len().saturating_sub(1);
        let (a, b) = ((0..n).find(used)?, (0..n).rev().find(used)?);
        let (x0, x1) = self.runs.iter().fold((usize::MAX, 0), |s, r| (s.0.min(r.0 as usize), s.1.max(r.1 as usize)));
        Some(Area { x0, x1, y0: self.top + a, y1: self.top + b + 1 })
    }
}

/// Distance in pixels to the nearest marked one, up to `far`, over an area. Good to a few percent.
pub fn distance(s: &Spans, a: Area, far: f32) -> Vec<f32> {
    let (w, h) = (a.w(), a.h());
    let mut d = vec![far; w * h];
    for y in a.y0..a.y1 {
        for r in s.row(y) {
            let (p, q) = ((r.0 as usize).clamp(a.x0, a.x1), (r.1 as usize).clamp(a.x0, a.x1));
            d[(y - a.y0) * w + p - a.x0..(y - a.y0) * w + q - a.x0].fill(0.);
        }
    }
    const S: f32 = 0.96;
    const D: f32 = 1.36;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = d[i];
            if v == 0. { continue }
            if x > 0 { v = v.min(d[i - 1] + S) }
            if y > 0 {
                v = v.min(d[i - w] + S);
                if x > 0 { v = v.min(d[i - w - 1] + D) }
                if x + 1 < w { v = v.min(d[i - w + 1] + D) }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut v = d[i];
            if v == 0. { continue }
            if x + 1 < w { v = v.min(d[i + 1] + S) }
            if y + 1 < h {
                v = v.min(d[i + w] + S);
                if x > 0 { v = v.min(d[i + w - 1] + D) }
                if x + 1 < w { v = v.min(d[i + w + 1] + D) }
            }
            d[i] = v;
        }
    }
    d
}

/// What is known about the object in one picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// The mask is where the object is, or a person said it is not in view.
    Sure,
    /// The mask is a guess. The picture is worked on, but nothing is taken from it.
    Guess,
    /// The object may be anywhere. Nothing is taken from it and nothing can be done to it.
    Lost,
}

type Boxed = (f64, Option<[f64; 4]>, State);

enum From {
    Pictures { path: PathBuf, repeats: bool },
    Boxes(Vec<Boxed>),
}

/// The mask for a job, whichever way it was given.
pub struct Marked {
    from: From,
    pub states: Vec<State>,
    /// False when nothing tells how sure the mask is.
    pub told: bool,
    pub kind: &'static str,
}

/// The part of the video a mask result covers, when it says so.
pub fn range(config: &Value) -> Result<(Option<f64>, Option<f64>)> {
    if config["mask"].is_string() {
        let path = media_core::local_path(&config["mask"])?;
        if path.extension().is_some_and(|e| e == "json") {
            let v = read_json(&media_file(&config["mask"])?)?;
            if v["matte"].is_object() {
                // The end is the last picture's own time, rounded.
                return Ok((v["start"].as_f64(), v["end"].as_f64().map(|e| e + 0.0015)));
            }
        }
    }
    Ok((None, None))
}

fn state(name: &str, confidence: f64, mask: bool) -> State {
    match name {
        // The mask tool only says hidden when a person did. The object tool also says it by itself.
        "person" | "hidden_by_person" | "keyed" => State::Sure,
        "hidden" if mask => State::Sure,
        "found" | "part_hidden" if confidence >= 0.4 => State::Sure,
        "found" | "part_hidden" | "guess" => State::Guess,
        _ => State::Lost,
    }
}

impl Marked {
    pub fn read(config: &Value, info: &Info) -> Result<Marked> {
        let n = info.times.len();
        match (&config["mask"], &config["region"]) {
            (Value::Null, Value::Null) => Err("Mark the object first: give a mask, a track, or a region".into()),
            (Value::Null, _) => Marked::region(config, info),
            (Value::String(_), Value::Null) => {
                let path = media_core::local_path(&config["mask"])?;
                if path.extension().is_none_or(|e| e != "json") {
                    if !path.exists() {
                        return Err("The mask file is not there".into());
                    }
                    return Marked::pictures(path, vec![State::Sure; n], false, info);
                }
                let v = read_json(&media_file(&config["mask"])?)?;
                if v["preset"] == "track" || v["fields"].is_array() && v["frames"].is_array() && v["matte"].is_null() {
                    return Marked::track(v, info);
                }
                if !v["matte"].is_object() {
                    return Err("This result holds no mask".into());
                }
                if !same_file(&info.file, &v["source"]) {
                    return Err("This mask was made for a different video".into());
                }
                let mut states = Vec::with_capacity(n);
                for s in list(&v, "stretches")? {
                    let (count, name) = (s["frames"].as_u64().unwrap_or(0) as usize, s["state"].as_str().unwrap_or(""));
                    let one = state(name, s["confidence"].as_f64().unwrap_or(0.), v["preset"] == "mask" || v["mask_preset"] == "mask");
                    states.extend(std::iter::repeat_n(one, count.min(n)));
                }
                let told = !states.is_empty();
                // A mask refined here keeps the states of the one it came from.
                if !told {
                    states = vec![State::Sure; n];
                }
                if states.len() != n {
                    return Err(format!("The mask covers {} pictures and this part of the video has {n}. Use the same start and end as for the mask.", states.len()));
                }
                Marked::pictures(media_core::local_path(&v["matte"]["path"])?, states, told, info)
            }
            _ => Err("Give a mask or a region, not both".into()),
        }
    }

    fn pictures(path: PathBuf, states: Vec<State>, told: bool, info: &Info) -> Result<Marked> {
        let (w, h, count) = measure(&path)?;
        if (w, h) != (info.layout.w, info.layout.h) {
            return Err(format!("The mask is {w} by {h} and the video is {} by {}. They must be the same size.", info.layout.w, info.layout.h));
        }
        let repeats = !path.is_dir() && count == info.written();
        if !repeats && count != info.times.len() {
            return Err(format!("The mask has {count} pictures and this part of the video has {}. Use the same start and end as for the mask.", info.times.len()));
        }
        Ok(Marked { from: From::Pictures { path, repeats }, states, told, kind: "mask" })
    }

    fn track(v: Value, info: &Info) -> Result<Marked> {
        let data = if v["preset"] == "track" { read_json(&media_file(&v["track"])?)? } else { v };
        if !same_file(&info.file, &data["source"]) {
            return Err("This track was made for a different video".into());
        }
        let mut boxes = Vec::new();
        for f in list(&data, "frames")? {
            let n = |i: usize| f[i].as_f64();
            let at = (|| Some([n(1)?, n(2)?, n(3)?, n(4)?]))();
            let s = match (f[6].as_str(), at) {
                (_, None) => State::Lost,
                (Some("found" | "person"), _) if n(5) >= Some(0.4) || f[6] == "person" => State::Sure,
                (Some("found" | "guess"), _) => State::Guess,
                // The box in such a row is only the last place it was seen.
                _ => State::Lost,
            };
            boxes.push((n(0).ok_or("This track cannot be read")?, at, s));
        }
        for u in data["unsure"].as_array().into_iter().flatten() {
            let (a, b) = (u["start"].as_f64().unwrap_or(0.), u["end"].as_f64().unwrap_or(f64::MAX));
            boxes.iter_mut().filter(|x| x.2 == State::Sure && x.0 >= a - 0.001 && x.0 <= b + 0.001).for_each(|x| x.2 = State::Guess);
        }
        if boxes.is_empty() {
            return Err("This track holds no pictures".into());
        }
        // Each picture takes the row at its own time. One without a row is not known.
        let mut picked = Vec::new();
        for t in &info.times {
            let i = boxes.partition_point(|b| b.0 < t - 0.002);
            picked.push(boxes.get(i).filter(|b| (b.0 - t).abs() < 0.002).copied().unwrap_or((*t, None, State::Lost)));
        }
        let states = picked.iter().map(|b| b.2).collect();
        Ok(Marked { from: From::Boxes(picked), states, told: true, kind: "track" })
    }

    fn region(config: &Value, info: &Info) -> Result<Marked> {
        let mut keys: Vec<(f64, [f64; 4])> = Vec::new();
        let given = if config["region"].is_object() { std::slice::from_ref(&config["region"]) } else { list(config, "region")? };
        for r in given {
            let n = |k: &str| r[k].as_f64().filter(|v| (0. ..=1.).contains(v));
            let b = (|| Some([n("x")?, n("y")?, n("width")?, n("height")?]))().filter(|b| b[2] > 0. && b[3] > 0. && b[0] + b[2] <= 1.0001 && b[1] + b[3] <= 1.0001)
                .ok_or("A region needs x, y, width and height as shares of the picture from 0 to 1, and must stay inside it")?;
            let t = if r["time"].is_null() { info.times[0] } else { info.times[info.at(r["time"].as_f64().ok_or("time must be in seconds")?)?] };
            keys.push((t, b));
        }
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        if keys.is_empty() {
            return Err("Mark the object first: the region is empty".into());
        }
        let boxes = info.times.iter().map(|t| {
            let j = keys.partition_point(|k| k.0 <= *t);
            let (a, b) = (keys[j.max(1) - 1], keys[j.min(keys.len() - 1)]);
            let k = if b.0 > a.0 { ((t - a.0) / (b.0 - a.0)).clamp(0., 1.) } else { 0. };
            (*t, Some([0, 1, 2, 3].map(|i| a.1[i] + (b.1[i] - a.1[i]) * k)), State::Sure)
        }).collect();
        Ok(Marked { from: From::Boxes(boxes), states: vec![State::Sure; info.times.len()], told: true, kind: "region" })
    }

    pub fn open<'a>(&'a self, info: &'a Info) -> Result<Masks<'a>> {
        let grays = match &self.from {
            From::Pictures { path, .. } => Some(Grays::new(path, info.layout.w, info.layout.h)?),
            From::Boxes(_) => None,
        };
        Ok(Masks { marked: self, info, grays, next: 0 })
    }

    pub fn file(&self) -> Option<&Path> {
        match &self.from {
            From::Pictures { path, .. } => Some(path),
            From::Boxes(_) => None,
        }
    }
    pub fn json(&self) -> Value {
        json!({"kind": self.kind, "file": self.file(), "says_when_unsure": self.told && self.kind != "region"})
    }
}

/// One full-size mask for each picture, 0 to 65535, in order.
pub struct Masks<'a> {
    marked: &'a Marked,
    info: &'a Info,
    grays: Option<Grays>,
    next: usize,
}
impl Masks<'_> {
    pub fn mask(&mut self) -> Result<Vec<u16>> {
        let i = self.next;
        self.next += 1;
        let (w, h) = (self.info.layout.w, self.info.layout.h);
        match (&self.marked.from, &mut self.grays) {
            (From::Boxes(b), _) => {
                let mut m = vec![0; w * h];
                if let Some([x, y, bw, bh]) = b[i].1 {
                    let edge = |v: f64, k: usize| (v * k as f64).clamp(0., k as f64);
                    let (x0, x1, y0, y1) = (edge(x, w).floor() as usize, edge(x + bw, w).ceil() as usize, edge(y, h).floor() as usize, edge(y + bh, h).ceil() as usize);
                    (y0..y1).for_each(|y| m[y * w + x0..y * w + x1].fill(65535));
                }
                Ok(m)
            }
            (From::Pictures { repeats, .. }, Some(g)) => {
                let m = g.picture().ok_or("The mask ends too early or cannot be read")?;
                if *repeats {
                    for _ in 1..self.info.repeat(i) {
                        g.picture().ok_or("The mask ends too early or cannot be read")?;
                    }
                }
                Ok(m)
            }
            _ => Err("The mask cannot be read".into()),
        }
    }
}

/// The marked pixels of one mask: everything the object touches, however lightly.
pub fn core(mask: &[u16], w: usize, h: usize, least: u16) -> Spans {
    let used = |y: &usize| mask[y * w..(y + 1) * w].iter().any(|v| *v > least);
    let (Some(y0), Some(y1)) = ((0..h).find(used), (0..h).rev().find(used)) else { return Spans::default() };
    Spans::new(Area { x0: 0, x1: w, y0, y1: y1 + 1 }, |x, y| mask[y * w + x] > least)
}

/// Marked pixels and everything within `by` of them.
pub fn wider(s: &Spans, by: f32, w: usize, h: usize) -> Spans {
    let Some(a) = s.area() else { return Spans::default() };
    let a = a.grown(by.ceil() as usize + 1, w, h);
    let d = distance(s, a, by + 2.);
    Spans::new(a, |x, y| d[(y - a.y0) * a.w() + x - a.x0] <= by)
}
