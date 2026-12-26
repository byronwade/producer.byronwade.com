//! A finding is only worth reading with its times, its pictures and how sure it is.
use crate::{clock, picture::{self, Area, Picture}, round, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

const BOX: [u8; 3] = [255, 170, 60];
/// Past this many pictures a person needs a shorter list, not more files.
const MOST: usize = 240;

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
pub enum Sure {
    Low,
    Medium,
    High,
}
impl Sure {
    fn word(self) -> &'static str {
        match self { Sure::Low => "low", Sure::Medium => "medium", Sure::High => "high" }
    }
}

pub struct Moment {
    pub at: f64,
    pub shows: String,
    pub area: Option<Area>,
}

pub struct Flag {
    pub check: &'static str,
    pub sure: Sure,
    pub message: String,
    /// What this rests on, and what else could explain it.
    pub because: String,
    pub moments: Vec<Moment>,
    /// The place in the script, and anything measured.
    pub script: Value,
    pub measured: Value,
}

pub fn moment(at: f64, shows: impl Into<String>) -> Moment {
    Moment { at, shows: shows.into(), area: None }
}

/// What one check came to.
pub enum Outcome {
    Checked { count: usize, note: Option<String> },
    Not(String),
}

pub fn checked(count: usize) -> Outcome {
    Outcome::Checked { count, note: None }
}

/// Save the pictures of every finding and return the findings as JSON.
pub fn save(flags: Vec<Flag>, video: &Path, duration: f64, fps: f64, output: &Path) -> Result<Vec<Value>> {
    let folder = output.join("evidence");
    if !flags.is_empty() {
        std::fs::create_dir(&folder).map_err(|e| format!("Cannot make the evidence folder: {e}"))?;
    }
    let last = (duration - 1.5 / fps).max(0.);
    let frame = |t: f64| (t.clamp(0., last) * fps + 0.001).floor() as i64;
    let mut kept: HashMap<i64, Picture> = HashMap::new();
    let mut made = 0;
    let mut out = Vec::new();
    for (i, f) in flags.into_iter().enumerate() {
        let mut shown = Vec::new();
        for (k, m) in f.moments.iter().enumerate() {
            let n = frame(m.at);
            let mut row = json!({"time": round(n as f64 / fps), "clock": clock(n as f64 / fps), "frame": n, "shows": m.shows, "box": m.area.map(|a| a.map(|v| (v * 1e4).round() / 1e4)), "picture": null});
            if made < MOST {
                if let std::collections::hash_map::Entry::Vacant(e) = kept.entry(n) {
                    e.insert(picture::read(video, Some((n as f64 - 0.4) / fps), "null", [0; 3])?);
                }
                let mut p = kept[&n].clone();
                if let Some(a) = m.area { p.frame(a, BOX) }
                let file = folder.join(format!("{:03}-{}.png", i + 1, k + 1));
                p.save(&file)?;
                row["picture"] = json!(file);
                made += 1;
            }
            shown.push(row);
        }
        if kept.len() > 24 { kept.clear() }
        out.push(json!({"id": format!("F{}", i + 1), "check": f.check, "sure": f.sure.word(), "message": f.message, "because": f.because,
            "evidence": shown, "script": f.script, "measured": f.measured}));
    }
    Ok(out)
}
