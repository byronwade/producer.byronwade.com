//! Score results against a clean reference, and recommend one only if it beats the simple ways.
use crate::{known_keys, media_file, number, round, score::Score, video::Source, Result};
use serde_json::{json, Value};
use std::path::Path;

pub fn run(_folder: &Path, config: &Value) -> Result<Value> {
    known_keys(config, &["reference", "versions", "threads"])?;
    let threads = number(config, "threads", 4., 1., 64.)? as usize;
    let reference = Source::open(&media_file(&config["reference"])?, false)?;
    let versions = config["versions"].as_array().filter(|v| !v.is_empty()).ok_or("Add at least one version to compare")?;
    let mut list = Vec::new();
    for (i, v) in versions.iter().enumerate() {
        known_keys(v, &["name", "file", "baseline"])?;
        let name = match &v["name"] {
            Value::Null => format!("Version {}", i + 1),
            name => name.as_str().ok_or("name must be text")?.to_owned(),
        };
        let baseline = if v["baseline"].is_null() { false } else { v["baseline"].as_bool().ok_or("baseline must be true or false")? };
        let other = Source::open(&media_file(&v["file"])?, false)?;
        if other.layout != reference.layout {
            return Err(format!("{name} has a different size or color format than the reference"));
        }
        if other.len() != reference.len() {
            return Err(format!("{name} has {} frames, but the reference has {}", other.len(), reference.len()));
        }
        let (mut a, mut b) = (reference.read(0, 2)?, other.read(0, 2)?);
        let mut s = Score::default();
        for _ in 0..reference.len() {
            s.add(&a.next(&reference.times)?, &b.next(&other.times)?, reference.layout.unit() as f64, threads);
        }
        list.push((name, baseline, s));
    }
    let fair: Vec<&Score> = list.iter().filter(|v| v.1).map(|v| &v.2).collect();
    let mut best: Option<&(String, bool, Score)> = None;
    for v in list.iter().filter(|v| !v.1) {
        // A win has to be real on both measures of brightness, and may not add shimmer or harm the color.
        // Color errors under about one step cannot be seen, so they never decide.
        let wins = !fair.is_empty() && fair.iter().all(|b| {
            v.2.psnr() > b.psnr() + 0.1 && v.2.ssim() > b.ssim() + 0.0005 && v.2.flicker() <= b.flicker() * 1.05 + 0.02
                && v.2.psnr_color() > b.psnr_color().min(48.) - 0.1 && v.2.flicker_color() <= b.flicker_color().max(1.) * 1.05
        });
        if wins && best.is_none_or(|b| v.2.psnr() > b.2.psnr()) {
            best = Some(v);
        }
    }
    let reason = match (&best, fair.is_empty()) {
        (Some(b), _) => format!("{} beats every simple method on accuracy and structure, with no loss of color and no added flicker.", b.0),
        (None, true) => "Mark at least one version as a baseline to get a recommendation.".into(),
        (None, false) => "Nothing clearly beats the simple methods here, so none is recommended.".into(),
    };
    let rows: Vec<Value> = list.iter().map(|(name, baseline, s)| {
        // Identical pictures have no finite PSNR.
        let finite = |v: f64| if v > 120. { Value::Null } else { json!(round(v)) };
        json!({"name": name, "baseline": baseline, "identical": s.identical(), "psnr": finite(s.psnr()), "psnr_worst_frame": finite(s.worst()),
            "psnr_color": finite(s.psnr_color()), "ssim": (s.ssim() * 1e5).round() / 1e5, "flicker": round(s.flicker()), "flicker_color": round(s.flicker_color())})
    }).collect();
    Ok(json!({"preset": "compare", "reference": reference.path, "frames": reference.len(), "versions": rows,
        "recommended": best.map(|b| &b.0), "reason": reason, "original_preserved": true}))
}
