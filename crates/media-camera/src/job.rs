//! The camera_solve job: read the shot, follow it, solve it, and write the scene.
use crate::{
    bundle::straight,
    export::{vacant, Point, Scene},
    flag, media_file, number, place, preview, round,
    solve::{check, path, sway, Lens, Shot, CHECKS},
    track::{Ignore, Tracker},
    video, Result,
};
use serde_json::{json, Value};
use std::{path::Path, time::Instant};

/// Lenses further apart than this are different lenses.
const LENS: f64 = 0.05;

/// Fewer marks than this say nothing about a picture.
const FEW: usize = 24;

/// Ten minutes at 30 pictures a second. One shot is rarely a tenth of this.
const MOST: usize = 18_000;

/// Focal length as a share of the picture's width, if the person knows it.
fn lens(config: &Value) -> Result<Option<f64>> {
    if !config["fov_degrees"].is_null() {
        if !config["focal_mm"].is_null() {
            return Err("Give the lens as focal_mm or as fov_degrees, not both".into());
        }
        let fov = number(config, "fov_degrees", 60., 3., 150.)?;
        return Ok(Some(0.5 / (fov.to_radians() / 2.).tan()));
    }
    let sensor = number(config, "sensor_mm", 36., 1., 100.)?;
    if config["focal_mm"].is_null() {
        return if config["sensor_mm"].is_null() { Ok(None) } else { Err("A sensor width needs a focal length too".into()) };
    }
    let share = number(config, "focal_mm", 35., 1., 2000.)? / sensor;
    if (0.13..=20.).contains(&share) { Ok(Some(share)) } else { Err("This focal length does not fit this sensor width".into()) }
}

fn ignored(config: &Value, info: &video::Info, small: (usize, usize), first: usize) -> Result<Vec<Ignore>> {
    let list = match &config["ignore"] {
        Value::Null => return Ok(vec![]),
        Value::Array(a) if a.len() <= 64 => a,
        _ => return Err("ignore must be a list of up to 64 areas".into()),
    };
    list.iter().map(|v| {
        let n = |k: &str| v[k].as_f64().filter(|n| n.is_finite()).ok_or_else(|| "Each ignored area needs x, y, w and h in the video's own pixels".to_owned());
        let (kx, ky) = (small.0 as f64 / info.w as f64, small.1 as f64 / info.h as f64);
        let (x, y, w, h) = (n("x")?, n("y")?, n("w")?, n("h")?);
        let at = |k: &str, default: usize| match &v[k] {
            Value::Null => Ok(default),
            t => t.as_f64().filter(|t| *t >= 0.).map(|t| ((t * info.fps()).round() as usize).saturating_sub(first)).ok_or("Ignored areas need times in seconds"),
        };
        if w == 0. || h == 0. {
            return Err("An ignored area needs a width and a height".into());
        }
        // An area may have been dragged from any corner.
        let span = |a: f64, b: f64, k: f64| ((a.min(b) * k) as f32, (a.max(b) * k) as f32);
        Ok(Ignore { x: span(x, x + w, kx), y: span(y, y + h, ky), frames: (at("start", 0)?, at("end", usize::MAX)?) })
    }).collect()
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let begun = Instant::now();
    let source = media_file(&config["file"])?;
    let known = lens(config)?;
    let (refine, force, flatten) = (flag(config, "refine_lens")?, flag(config, "force")?, flag(config, "flatten")?);
    let show = flag(config, "preview")?;
    let long = match config["quality"].as_str() {
        None if config["quality"].is_null() => 1280.,
        Some("fast") => 960.,
        Some("balanced") => 1280.,
        Some("fine") => 1920.,
        _ => return Err("quality must be fast, balanced or fine".into()),
    };
    vacant(output, &[("flat.mp4", flatten), ("preview.mp4", show)])?;
    let marks = number(config, "points", 400., 100., 2000.)? as usize;
    let info = video::info(&source)?;
    let fps = info.fps();
    let mut first = (number(config, "start", 0., 0., 1e6)? * fps).round() as usize;
    let end = (!config["end"].is_null()).then(|| number(config, "end", 0., 0., 1e6)).transpose()?;
    // Some files do not say how long they are.
    let length = if info.duration > 0. { info.duration } else { f64::MAX };
    let wanted = ((end.unwrap_or(f64::MAX).min(length) * fps).round() as usize).saturating_sub(first);
    let stated = end.is_some() || info.duration > 0.;
    if wanted < 8 {
        return Err("Choose a longer part of this video. A camera move needs at least a few tenths of a second.".into());
    }
    if stated && wanted > MOST {
        return Err("This is too long to be one shot. Set start and end around a single shot.".into());
    }

    let small = info.small(long);
    let mut tracker = Tracker::new(small, marks, ignored(config, &info, small, first)?);
    let mut reader = video::frames(&source, &info, first, small, "gray")?;
    let mut px = vec![0; small.0 * small.1];
    let limit = if end.is_some() { wanted } else { MOST };
    while tracker.frames < limit && reader.next(&mut px)? {
        tracker.add(&px);
        if let Some(b) = tracker.breaks.first() {
            let t = round((first + b) as f64 / fps);
            return Err(format!("The picture changes completely at {t} s, as at a cut or a flash. Solve one shot at a time: set end to {t}, or start from there."));
        }
    }
    drop(reader);
    let (mut frames, mut counts) = (tracker.frames, std::mem::take(&mut tracker.counts));
    let stops = (first + frames) as f64 / fps;
    let short = info.duration > 0. && wanted.saturating_sub(frames) as f64 > (0.25 * fps).max(3.);
    let mut tracks = tracker.finish();
    // A shot may open or close on black. No camera can be found for a picture with nothing in it.
    let seen = |n: &usize| *n >= FEW;
    let (from, to) = (counts.iter().position(seen).unwrap_or(0), counts.iter().rposition(seen).unwrap_or(frames - 1));
    let blank = (from, frames - 1 - to);
    if blank != (0, 0) {
        tracks.retain_mut(|t| t.crop(from, to));
        counts = counts[from..=to].to_vec();
        (first, frames) = (first + from, to + 1 - from);
    }
    if frames < 8 {
        return Err("This part of the video has too few pictures to solve".into());
    }
    let followed = begun.elapsed().as_secs_f64();

    // From here on, positions are in square pixels.
    let size = (small.0 as f64, small.0 as f64 * info.h as f64 / info.wide());
    let tall = (size.1 / small.1 as f64) as f32;
    tracks.iter_mut().flat_map(|t| t.path.iter_mut().flatten()).for_each(|q| q.1 *= tall);
    let start = first as f64 / fps;
    let given = known.is_some() && !refine;
    let near = known.map(|k| k * size.0);
    let lens = near.filter(|_| given).map_or(Lens::Free(near), Lens::Known);
    let mut s = path(&Shot { tracks: &tracks, frames, size, fps, start }, lens, force)?;
    let bend = s.bend;
    let (mut plate, mut offset, mut shape) = (source.clone(), 0, info.clone());
    if flatten && bend != 0. {
        let half = size.0.max(size.1) / 2.;
        for q in tracks.iter_mut().flat_map(|t| t.path.iter_mut().flatten()) {
            let f = straight((q.0 as f64, q.1 as f64), bend, half);
            *q = (f.0 as f32, f.1 as f32);
        }
        s = path(&Shot { tracks: &tracks, frames, size, fps, start }, lens, force)?;
        // The scene now belongs to the corrected copy, which holds just this shot.
        (plate, offset) = (output.join("flat.mp4"), first);
        video::flatten(&source, &info, first, frames, bend, &plate)?;
        shape = video::info(&plate)?;
    }

    let checks = check(&Shot { tracks: &tracks, frames, size, fps, start }, &mut s, force)?;
    let (sway, lenses) = sway(&Shot { tracks: &tracks, frames, size, fps, start }, &s);
    let degrees = |f: f64| (0.5 * size.0 / f).atan().to_degrees() * 2.;
    let (low, high) = checks.iter().map(|c| c.f).chain(lenses).fold((s.f, s.f), |r, f| (r.0.min(f), r.1.max(f)));
    let lens_doubt = if checks.len() < CHECKS { 1. } else { (high / s.f).max(s.f / low) - 1. };

    let scale = info.w as f64 / size.0;
    let deep = |p: &crate::solve::Spot| p.angle > 1.;
    let points: Vec<Point> = s.points.iter().filter(|p| deep(p)).map(|p| {
        let t = &tracks[p.track];
        Point { at: p.at, miss: p.miss * scale, from: t.first, to: t.first + t.path.len() - 1 }
    }).collect();
    // Whatever may put things in the wrong place has to be said again when something is placed.
    let mut cautions: Vec<String> = Vec::new();
    let mut doubt = |yes: bool, text: &str| if yes { cautions.push(text.into()) };
    doubt(s.rms > 1. * size.0.max(size.1) / 1280., "The marks fit the camera path only roughly. Look closely at the result before using it.");
    doubt(s.forced, "The camera travels too little in this shot for depth to be measured. You asked for a result anyway, so its path and depth may be far from the truth.");
    doubt(s.zoom > 0., "The lens seems to zoom or refocus a little during this shot. The solve uses one lens throughout, so the path and placed objects may be far off. Use a part where the lens stays the same.");
    doubt(s.depth < 0.5 || s.angle < 2., "The camera moves little compared with the distance to the scene, so depth is unsure.");
    // Lenses found from separate marks. All on one side of the lens in use means that it is wrong.
    let odd = checks.len() == CHECKS && lens_doubt > LENS && (checks.iter().all(|c| c.f > 1.02 * s.f) || checks.iter().all(|c| c.f < 0.98 * s.f));
    doubt(odd && given, "The shot fits another lens better than the one you entered. Check the lens, or leave it out.");
    let range = format!("This shot cannot show which lens it was filmed with. Lenses from {:.0} to {:.0} degrees wide fit about as well, so depth and distances may be off. A move with more travel and more turning shows it.", degrees(high), degrees(low));
    doubt(lens_doubt > LENS && !(odd && given), if checks.len() < CHECKS { "There are too few marks in this shot to check the lens and the distances." } else { &range });
    let flaws = format!("A lens that changes slightly during the shot, or a picture cropped off center, hardly shows in the marks. Here it could put distances off by about {:.0} percent, so none of them is sure. A longer move with more turning helps.", sway * 100.);
    doubt(sway >= place::MOST, &flaws);
    doubt(s.refused * 2 > s.judged, "More than half of the marks did not obey one camera move. Cover moving subjects with ignored areas and compare.");
    doubt(bend != 0. && !flatten, "Straight lines may bend in this lens. Objects placed near the edges of the picture may slide. Solve again with flatten to also make a corrected copy of the shot that fits exactly.");
    doubt(counts.iter().min().is_some_and(|n| *n < 40), "Part of the shot has very few marks to follow. The path may be loose there.");
    let mut scene = Scene {
        source: plate.to_string_lossy().into_owned(),
        info: shape, first, offset, small, focal: s.f / size.0,
        cams: s.cams, misses: s.misses.iter().map(|m| m * scale).collect(), points, placement: Value::Null, cautions, checks: vec![], sway, unsure: vec![], ground: None,
    };
    place::guess(&mut scene);
    for c in checks {
        let points = s.points.iter().zip(c.points).filter(|p| deep(p.0)).map(|p| p.1);
        let mut c = scene.other(c.f / size.0, c.cams, points);
        place::line_up(&scene, &mut c);
        scene.checks.push(c);
    }
    let mut files = scene.save(output)?;
    if plate != source {
        files["video"] = json!(plate);
    }

    if show {
        let path = output.join("preview.mp4");
        preview::make(&scene, &path)?;
        files["preview"] = json!(path);
    }

    let mut warnings = scene.cautions.clone();
    let mut warn = |yes: bool, text: &str| if yes { warnings.push(text.into()) };
    warn(short, &format!("This video stops at {} s, although it should last longer. It may be damaged or unfinished. Only the part before that was solved.", round(stops)));
    warn(blank.0 > 0, &format!("There is nothing to follow at the start of this part, so the solve begins at {} s.", round(first as f64 / fps)));
    warn(blank.1 > 0, &format!("There is nothing to follow at the end of this part, so the solve ends at {} s.", round((first + frames) as f64 / fps)));
    warn(offset > 0, &format!("The corrected copy holds only this shot. Mark spots on the corrected copy, but give their times as in the original video: add {} s to the copy's own time.", round(first as f64 / fps)));
    warn(info.uneven, "This video's frame rate varies. The solve uses an even rate, so make an even copy before opening it in Blender.");
    warn(info.turned, "This video is stored sideways, as phones do. If Blender shows it sideways, make an upright copy.");
    warn(true, "The size of the scene is a guess. Use camera_place to pick the ground, zero and a known distance.");
    let worst = scene.misses.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
    let solved = begun.elapsed().as_secs_f64() - followed;
    Ok(json!({
        "preset": "camera_solve", "source": source, "start": round(first as f64 / fps), "end": round((first + frames) as f64 / fps),
        "frames": frames, "fps": round(fps), "size": [info.w, info.h],
        "lens": {"focal_mm": round(scene.lens_mm()), "sensor_mm": 36, "fov_degrees": round(degrees(s.f)), "from_degrees": round(degrees(high)), "to_degrees": round(degrees(low)),
            "by": if given { "person" } else { "measured" }, "doubt_percent": round(lens_doubt.min(1.) * 100.),
            "bend_percent": round(bend * 100.), "flattened": plate != source},
        "error": {"rms_pixels": round(s.rms * scale), "median_pixels": round(s.median * scale), "p95_pixels": round(s.p95 * scale),
            "worst_time": round((first + worst.0) as f64 / fps), "worst_pixels": round(*worst.1)},
        "marks": {"followed": s.judged, "used": s.judged - s.refused, "refused": s.refused},
        "points": scene.points.len(), "keyframes": s.keys,
        "depth": {"known_share": round(s.depth), "angle_degrees": round(s.angle)},
        "placement": scene.placement, "files": files, "warnings": warnings,
        "seconds": {"follow": round(followed), "solve": round(solved)},
        "original_preserved": true, "review_required": true}))
}
