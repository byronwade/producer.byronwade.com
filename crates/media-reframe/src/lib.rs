//! Follow a chosen subject, and reframe a video around it.
//! Settings, results and how files are handled: `src/help.txt`, which `media-reframe --help` prints.
pub mod camera;
pub mod follow;
pub mod interest;
pub mod matcher;
pub mod os;
mod own;
pub mod reframe;
pub mod render;
pub mod track;
mod ts;
pub mod video;

pub(crate) use media_core::{ff, media_file, number, round, Result};
use serde_json::Value;
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub const JOBS: &[(&str, media_core::Job)] = &[("track", track::run), ("reframe", reframe::run)];

/// Part of the picture, as shares of its width and height from the top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn cx(&self) -> f64 {
        self.x + self.w / 2.
    }
    pub fn cy(&self) -> f64 {
        self.y + self.h / 2.
    }
    pub fn common(&self, o: &Rect) -> f64 {
        let w = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let h = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        w.max(0.) * h.max(0.)
    }
    /// Shared area over total area: 1 is the same box, 0 is apart.
    pub fn overlap(&self, o: &Rect) -> f64 {
        let c = self.common(o);
        c / (self.w * self.h + o.w * o.h - c).max(1e-12)
    }
    pub fn mix(&self, o: &Rect, k: f64) -> Rect {
        let f = |a: f64, b: f64| a + (b - a) * k;
        Rect { x: f(self.x, o.x), y: f(self.y, o.y), w: f(self.w, o.w), h: f(self.h, o.h) }
    }

    pub(crate) fn read(v: &Value) -> Result<Rect> {
        let get = |k: &str| v[k].as_f64().filter(|n| (0. ..=1.).contains(n));
        match (get("x"), get("y"), get("width"), get("height")) {
            (Some(x), Some(y), Some(w), Some(h)) if w >= 0.005 && h >= 0.005 && x + w <= 1.0001 && y + h <= 1.0001 => Ok(Rect { x, y, w, h }),
            _ => Err("A box needs x, y, width and height as shares of the picture from 0 to 1, and must stay inside it".into()),
        }
    }
}

pub(crate) fn fine(v: f64) -> f64 {
    (v * 1e5).round() / 1e5
}

/// Whole microseconds, so a later step can find the same frame.
pub(crate) fn micros(time: f64) -> f64 {
    (time * 1e6).round() / 1e6
}

/// An optional list. Anything else under that name is an error.
pub(crate) fn list<'a>(config: &'a Value, key: &str) -> Result<&'a [Value]> {
    match &config[key] {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => Err(format!("{key} must be a list")),
    }
}

pub(crate) fn time_of(v: &Value) -> Result<f64> {
    v.as_f64().filter(|t| *t >= 0. && *t < 1e7).ok_or_else(|| "Every time must be a number of seconds from 0".into())
}

pub(crate) fn times(config: &Value, key: &str) -> Result<Vec<f64>> {
    list(config, key)?.iter().map(time_of).collect()
}

/// An optional name from a fixed set.
pub(crate) fn choice<'a>(config: &'a Value, key: &str, allowed: &[&'a str]) -> Result<&'a str> {
    match &config[key] {
        Value::Null => Ok(allowed[0]),
        v => v.as_str().filter(|s| allowed.contains(s)).ok_or_else(|| format!("{key} must be one of: {}", allowed.join(", "))),
    }
}

/// Stop before any work if a file this job would make is already there.
pub(crate) fn unused(output: &Path, names: &[&str]) -> Result<()> {
    match names.iter().find(|n| output.join(n).symlink_metadata().is_ok()) {
        Some(n) => Err(format!("This job folder already holds {n}. Use a new one.")),
        None => Ok(()),
    }
}

/// Tells one video from another saved under the same name: its size and samples from all through it.
pub(crate) fn mark(file: &Path) -> Result<String> {
    const PART: u64 = 1 << 14;
    let read = || -> std::io::Result<String> {
        let mut f = std::fs::File::open(file)?;
        let size = f.metadata()?.len();
        let (mut hash, mut part) = (0xcbf29ce484222325u64, Vec::new());
        for i in 0..32 {
            f.seek(SeekFrom::Start(size.saturating_sub(PART) / 31 * i))?;
            part.clear();
            (&f).take(PART).read_to_end(&mut part)?;
            hash = part.iter().fold(hash, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
        }
        Ok(format!("{size}-{hash:016x}"))
    };
    read().map_err(|e| format!("Cannot read this video: {e}"))
}

/// An earlier result of the same preset for the same file.
pub(crate) fn earlier(config: &Value, preset: &str, source: &Path, mark: &str) -> Result<Option<Value>> {
    if config["previous"].is_null() {
        return Ok(None);
    }
    let old = read_json(&media_file(&config["previous"])?)?;
    if old["preset"] != preset || old["source"] != serde_json::json!(source) {
        return Err("The earlier result is for a different file or a different tool".into());
    }
    if old["source_mark"] != mark {
        return Err("This video has changed since the earlier result. Start again without it.".into());
    }
    Ok(Some(old))
}

pub(crate) fn read_json(file: &Path) -> Result<Value> {
    let text = std::fs::read(file).map_err(|e| format!("Cannot open the earlier result: {e}"))?;
    serde_json::from_slice(&text).map_err(|_| "The earlier result cannot be read".into())
}

/// Corrections by time: new ones first, then earlier ones that were neither replaced nor removed.
pub(crate) fn keep_corrections(new: &[Value], old: &Value, removed: &[f64]) -> Result<Vec<Value>> {
    let near = |a: f64, b: f64| (a - b).abs() < 0.02;
    let mut all: Vec<(f64, Value)> = Vec::new();
    for v in new {
        let t = time_of(&v["time"])?;
        all.retain(|o| !near(o.0, t));
        all.push((t, v.clone()));
    }
    for v in old.as_array().into_iter().flatten() {
        let t = time_of(&v["time"])?;
        if !all.iter().any(|o| near(o.0, t)) && !removed.iter().any(|r| near(*r, t)) {
            all.push((t, v.clone()));
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(all.into_iter().map(|a| a.1).collect())
}
