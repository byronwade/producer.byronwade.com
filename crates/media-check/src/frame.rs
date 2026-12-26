//! One exact frame, made the way the export will make it, before anyone waits for the export.
use crate::{
    document, layer::{is_picture, sits, touch, whole, Layers}, list, media, number, only, picture, picture::{Area, Difference, Picture},
    renderer::{Export, Renderer}, round, text, Originals, Result,
};
use serde_json::{json, Map, Value};
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};

const BOX: [u8; 3] = [255, 170, 60];

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, &["movie", "entries", "playhead", "profile", "options", "preview", "renderer", "python", "search_frames", "read_seconds"])?;
    let began = Instant::now();
    let movie = document(&config["movie"], "movie")?;
    if movie["format"] != "logiccut.movie/1" {
        return Err("Open a LogicCut movie to check".into());
    }
    let links = media::links(&config["entries"])?;
    let profile = match &config["profile"] { Value::Null => "web", v => v.as_str().ok_or("profile must be the name of an export format")? };
    let options = match &config["options"] { Value::Null => json!({}), v if v.is_object() => v.clone(), _ => return Err("options must be the export's options".into()) };
    let playhead = config["playhead"].as_i64().filter(|n| *n >= 0).ok_or("playhead must be a whole frame number from 0")?;
    let search = number(config, "search_frames", 3., 0., 12.)? as i64;
    let reading = number(config, "read_seconds", 120., 0., 36_000.)?;
    let preview = match &config["preview"] { Value::Null => None, v => Some(media_core::media_file(v)?) };
    let renderer = Renderer::find(config)?;
    beside_footage(output, &links)?;
    let originals = Originals::of(links.values().filter_map(Value::as_str).map(PathBuf::from).chain(preview.clone()).filter(|p| p.is_file()));

    // The renderer itself says what this export uses. It also refuses an edit it could not export.
    let plan = renderer.plan(output, &movie, &links, profile, &options)
        .map_err(|e| format!("This export would not start: {e}"))?;
    let (first, last) = (plan["first"].as_i64().unwrap_or(0), plan["last"].as_i64().unwrap_or(0));
    let fps = media::fps(&plan["fps"]);
    // The files matter to every export, also to one with no frame to show.
    let files = media::check(&renderer, output, &movie, &links, &plan, reading)?;
    let media_seconds = began.elapsed().as_secs_f64();

    let mut notes: Vec<String> = Vec::new();
    if files.unsure > 0 {
        notes.push(format!("{} no size and date from when it was added, so a replaced file can go unseen.", if files.unsure == 1 { "1 file has".into() } else { format!("{} files have", files.unsure) }));
    }
    if files.read < 0.999 {
        notes.push(if reading == 0. { "The files were found but not read, so damage inside them can go unseen.".into() } else { format!("Time ran out after reading {:.0} of 100 of the used footage, so damage in the rest can go unseen. Raise read_seconds to read more.", (files.read * 100.).floor()) });
    }
    // A playhead rests just past the last frame after the edit has played.
    let asked = playhead;
    let playhead = if playhead == last && last > first { last - 1 } else { playhead };
    if playhead != asked { notes.push("The playhead is at the end of the edit, so this shows the last frame.".into()) }
    let no_frame = if plan["has_picture"] != true {
        Some("This format has no picture. Choose a picture format to check a frame.".to_string())
    } else if !(first..last).contains(&playhead) {
        Some(if plan["still"] == true { "This format saves one frame. Set options.start to the playhead.".into() } else { format!("The playhead is outside this export, which runs from frame {first} to {}.", last - 1) })
    } else { None };
    let mut result = json!({
        "preset": "frame-check", "profile": profile,
        "ready_to_export": files.problems == 0,
        "media_read": (files.read * 100.).floor() / 100.,
        "media": files.rows, "media_problems": files.problems,
        "frame": {"number": playhead, "time": round(playhead as f64 / fps), "rendered": false},
        "export": {"first_frame": first, "last_frame": last - 1, "frames": last - first, "width": plan["width"], "height": plan["height"], "parts": plan["parts"]},
        "renderer": {"name": picture::name(&PathBuf::from(config["renderer"].as_str().unwrap_or("studio_movie.py"))), "sha256": renderer.sha256},
        "covers": "One frame. Movement, sound and the rest of the export are not checked.",
    });
    let export = Export { movie: &movie, paths: &links, profile, options: &options };
    let begun = Instant::now();
    let without = |why: &str| ["preview", "source"].map(|k| (k, json!({"result": "not checked", "why": why})));
    let made = match &no_frame {
        // Nothing is wrong with this export, so it can still be ready.
        Some(why) => {
            result["frame"]["why_not"] = json!(why);
            Ok(without(why).into())
        }
        None => finish(output, &export, &renderer, &plan, playhead, preview.as_deref(), search, &mut notes),
    };
    match made {
        Ok(found) => {
            for (k, v) in found {
                if k == "frame" {
                    for (a, b) in v.as_object().unwrap() { result["frame"][a] = b.clone() }
                } else {
                    result[k] = v;
                }
            }
        }
        // The list of missing media is the point of this check, so it survives a frame that cannot be made.
        Err(e) => {
            for (k, v) in without(&e) { result[k] = v }
            result["frame"]["why_not"] = json!(e);
            result["ready_to_export"] = json!(false);
        }
    }
    let seconds = json!({"media": round(media_seconds), "frame": round(begun.elapsed().as_secs_f64())});
    result["seconds"] = seconds;
    result["notes"] = json!(notes);
    result["summary"] = json!(summary(&result));
    originals.record(&mut result);
    if result["original_preserved"] == false {
        result["ready_to_export"] = json!(false);
        result["summary"] = json!("A source file changed while this check ran. Run it again.");
    }
    Ok(result)
}

/// A new folder is made for each check, but never the footage folder itself.
pub fn beside_footage(output: &Path, links: &Map<String, Value>) -> Result<()> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let here = real(output);
    let clash = links.values().filter_map(Value::as_str).filter_map(|p| real(Path::new(p).parent()?)).any(|p| Some(p) == here);
    if clash { Err("Use a new empty folder for this check, not the folder with the footage.".into()) } else { Ok(()) }
}

fn summary(r: &Value) -> String {
    let mut all = Vec::new();
    match r["media_problems"].as_u64().unwrap_or(0) {
        0 if r["media_read"].as_f64().unwrap_or(0.) >= 1. => all.push("All media this export uses is in place. No damage was reported, but some damage cannot be seen this way.".to_string()),
        0 => all.push(format!("Every file is there, but only {:.0} of 100 of the used footage was read. Damage in the rest can go unseen.", r["media_read"].as_f64().unwrap_or(0.) * 100.)),
        n => {
            let of = |s: &str| r["media"].as_array().map_or(0, |m| m.iter().filter(|x| x["status"] == s).count());
            let parts: Vec<_> = ["missing", "changed", "unreadable"].iter().filter(|s| of(s) > 0).map(|s| format!("{} {s}", of(s))).collect();
            all.push(format!("Do not export yet. {n} media {} attention: {}.", if n == 1 { "file needs" } else { "files need" }, parts.join(", ")));
        }
    }
    match r["frame"]["why_not"].as_str() {
        Some(e) => all.push(format!("No frame was made: {e}")),
        None if r["frame"]["in_export"] == false => all.push("This frame is dropped by the new frame rate. A frame beside it plays instead.".into()),
        None => {}
    }
    if let Some(s) = r["preview"]["message"].as_str() { all.push(s.into()) }
    if let Some(s) = r["source"]["message"].as_str().filter(|_| r["source"]["result"] == "different") { all.push(s.into()) }
    all.join(" ")
}

#[allow(clippy::too_many_arguments)]
fn finish(output: &Path, export: &Export, renderer: &Renderer, plan: &Value, at: i64, preview: Option<&Path>, search: i64, notes: &mut Vec<String>) -> Result<Vec<(&'static str, Value)>> {
    let mut one = export.options.clone();
    (one["start"], one["end"]) = (json!(at), json!(at + 1));
    // A frame has no sound. Only formats with both can leave it out.
    if plan["has_sound"] == true { one["silent"] = json!(true) }
    if one["silent"] == true {
        for k in ["sampleRate", "channels", "bus"] { one.as_object_mut().unwrap().remove(k); }
    }
    let limit = Duration::from_secs(600);
    let made = renderer.render(&output.join("export-frame"), export, (export.profile, one), limit)?;
    if made.color_unsure {
        notes.push("This part of the edit mixes footage with different color labels, and some of it could not be read. Colors in the export can differ from this frame.".into());
    }
    let made = made.file;
    let behind = background(export.movie);
    let linear = export.profile == "exr";
    let frame = if linear { None } else { Some(picture::read(&made, None, "null", behind).map_err(|e| format!("The exported frame was made but could not be read back. {e}"))?) };
    let mut out = Vec::new();
    let mut about = json!({"rendered": true, "file": made});
    let (n, r) = (at - plan["first"].as_i64().unwrap_or(0), media::fps(&plan["output_fps"]) / media::fps(&plan["fps"]));
    if let Some(k) = appears(n, &plan["fps"], &plan["output_fps"]) {
        about["export_frame"] = json!(k);
    } else {
        about["in_export"] = json!(false);
        notes.push(format!("The export changes the frame rate by {:.3}. This frame falls between two exported frames.", r));
    }
    if export.profile == "gif" {
        notes.push("A GIF shares 256 colors between all its frames. This frame had them to itself, so its colors in the whole export can be coarser.".into());
    }
    // What the edit looks like before the export format touches it, and its neighbors.
    let from = (at - search).max(plan["first"].as_i64().unwrap_or(0));
    let to = (at + search + 1).min(plan["last"].as_i64().unwrap_or(at + 1));
    let near = || -> Result<Vec<Picture>> {
        let options = json!({"start": from, "end": to, "silent": true, "width": plan["width"], "height": plan["height"]});
        let file = renderer.render(&output.join("edit-frames"), export, ("lossless", options), limit)?.file;
        let mut all = Vec::new();
        picture::frames(&file, &[], "null", 3, |w, h, rgb| { all.push(Picture { w, h, rgb }); Ok(true) })?;
        Ok(all)
    };
    let mut edit: Option<Vec<Picture>> = None;
    let frame = match frame {
        Some(f) => f,
        None => {
            notes.push("OpenEXR holds linear light, so the comparison uses the edit's picture just before it is converted.".into());
            let all = near()?;
            let f = all[(at - from) as usize].clone();
            edit = Some(all);
            f
        }
    };
    let shown = output.join("frame.png");
    frame.save(&shown)?;
    about["picture"] = json!(shown);
    out.push(("frame", about));
    if let Some(file) = preview {
        let mine = picture::read(file, None, "null", [0, 0, 0])?;
        let mut found = against(&frame, &mine, "preview");
        if found["result"] == "different" {
            let (a, b) = level(&frame, &mine, SMALL);
            let d = full(&frame, &mine);
            found["layers"] = layers(export.movie, plan, at, &d);
            let all = match edit { Some(all) => all, None => near()? };
            let scores: Vec<(i64, Difference)> = all.iter().enumerate().map(|(i, p)| (from + i as i64, { let (p, q) = level(p, &mine, SMALL); picture::compare(&p, &q) })).collect();
            // The search is at a small size. What it finds has to hold at full size too.
            let whole = |n: i64| full(&all[(n - from) as usize], &mine);
            let own = scores.iter().find(|s| s.0 == at);
            let best = scores.iter().min_by(|x, y| x.1.raw.total_cmp(&y.1.raw));
            if let (Some(own), Some(best)) = (own, best) {
                if best.0 != at && best.1.regions.is_empty() && best.1.raw < own.1.raw * 0.6 && whole(best.0).regions.is_empty() {
                    let by = best.0 - at;
                    found["looks_like_frame"] = json!(best.0);
                    found["message"] = json!(format!("The preview shows frame {}, which is {} {}. The export shows frame {at}.", best.0, crate::plural(by.unsigned_abs() as usize, "frame"), if by < 0 { "earlier" } else { "later" }));
                } else if own.1.same() && whole(at).same() {
                    found["cause"] = json!("export format");
                    found["message"] = json!("No difference was found between the preview and the edit, but the chosen export format changes the picture. Look at the marked places or choose another format.");
                    let size = |k: usize| found["compared_size"][k].as_u64().unwrap_or(0) as usize;
                    let size = (size(0), size(1));
                    sized(&mut found, size, &frame, "preview");
                }
            }
            let sheet = output.join("preview-and-export.png");
            marked(&b, &a, &d).save(&sheet)?;
            found["picture"] = json!(sheet);
            found["picture_shows"] = json!("Preview on the left, export on the right.");
            enlarged(output, "preview", &mine, &frame, &d, &mut found)?;
        }
        out.push(("preview", found));
    } else {
        out.push(("preview", json!({"result": "not checked", "why": "No preview picture was given."})));
    }
    out.push(("source", match source(export, plan, at, &frame, behind) {
        Ok((mine, covered, id)) => {
            let (a, b) = level(&frame, &mine, SMALL);
            // A title on top belongs there, so what is under it is left out instead of called the same or different.
            let open: Vec<bool> = (0..a.w * a.h).map(|i| {
                let (x, y) = ((i % a.w) as f64 / a.w as f64, (i / a.w) as f64 / a.h as f64);
                !covered.iter().any(|c| x >= c[0] - 0.01 && x <= c[0] + c[2] + 0.01 && y >= c[1] - 0.01 && y <= c[1] + c[3] + 0.01)
            }).collect();
            let share = open.iter().filter(|o| **o).count() as f64 / open.len() as f64;
            if share < 0.1 {
                return Ok([out, vec![("source", json!({"result": "not checked", "why": "Other layers cover nearly all of the source at this frame."}))]].concat());
            }
            let d = picture::compare_where(&a, &b, picture::Of::OneMoment, &|i| open[i]);
            let mut found = verdict(&d, "source");
            if !covered.is_empty() {
                let under = crate::plural(covered.len(), "layer");
                found["left_out"] = json!(covered);
                found["compared_share"] = json!(round(share));
                found["message"] = json!(if d.same() { format!("No difference was found between the source and the export outside the {under} on top.") } else { format!("{} The part under the {under} on top was not compared.", found["message"].as_str().unwrap_or("")) });
            }
            sized(&mut found, (a.w, a.h), &frame, "source");
            found["asset"] = json!(id);
            if found["result"] == "different" {
                let sheet = output.join("source-and-export.png");
                marked(&b, &a, &d).save(&sheet)?;
                found["picture"] = json!(sheet);
                found["picture_shows"] = json!("Source file on the left, export on the right.");
                enlarged(output, "source", &mine, &frame, &d, &mut found)?;
            }
            found
        }
        Err(why) => json!({"result": "not checked", "why": why}),
    }));
    Ok(out)
}

/// The exported frame that shows edit frame `n`, both counted from the start of the export.
fn appears(n: i64, from: &Value, to: &Value) -> Option<i64> {
    let i = |v: &Value, k: usize| v[k].as_i64().unwrap_or(1) as i128;
    // r = to / from. Exported frame k shows edit frame floor(k / r).
    let (up, down) = (i(to, 0) * i(from, 1), i(to, 1) * i(from, 0));
    let k = (n as i128 * up + down - 1).div_euclid(down);
    ((k * down).div_euclid(up) == n as i128).then_some(k as i64)
}

fn background(movie: &Value) -> [u8; 3] {
    let s = movie["background"].as_str().unwrap_or("#000000");
    [1, 3, 5].map(|i| s.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0))
}

/// As wide as pictures are when a whole frame is judged at once, and in the sheets a person looks at.
const SMALL: usize = 1280;

/// Both pictures at the smaller of their sizes, so enlarging adds no difference.
fn level(a: &Picture, b: &Picture, most: usize) -> (Picture, Picture) {
    let w = a.w.min(b.w).clamp(16, most);
    let h = (w * a.h / a.w).max(16);
    (a.sized(w, h), b.sized(w, h))
}

/// Every point that both pictures have. A wrong digit in a caption is gone from a smaller copy.
fn full(a: &Picture, b: &Picture) -> Difference {
    let (a, b) = level(a, b, usize::MAX);
    picture::compare_full(&a, &b, SMALL)
}

/// The smallest type, in points of the compared picture, in which every wrong digit was found when this was measured,
/// in white on dark, colored and middle gray backgrounds. On light gray some were missed at any size up to 32.
const SURE: usize = 24;

/// Say at what size two pictures were compared, and what that leaves out.
fn sized(found: &mut Value, (w, h): (usize, usize), frame: &Picture, what: &str) {
    found["compared_size"] = json!([w, h]);
    let mut limits = Vec::new();
    if w < frame.w { limits.push(format!("The export is {} by {}, so finer detail, such as small text, was not compared with the {what}.", frame.w, frame.h)) }
    if found["result"] == "same" || found["cause"] == "export format" { limits.push(format!("One wrong letter or digit can go unseen in text smaller than about {SURE} points at this size, or in larger text that is nearly as light or dark as what is behind it. Read such text yourself.")) }
    let say = format!("{} Compared at {w} by {h}.", text(found, "message"));
    found["message"] = json!([vec![say], limits.clone()].concat().join(" "));
    if !limits.is_empty() { found["limits"] = json!(limits.join(" ")) }
}

fn against(frame: &Picture, other: &Picture, what: &str) -> Value {
    let (a, b) = (frame.w as f64 / frame.h as f64, other.w as f64 / other.h as f64);
    if (a / b - 1.).abs() > 0.02 {
        return json!({"result": "not checked", "why": format!("The {what} is {} by {} and the export is {} by {}, so their shapes differ. Send only the picture, without the panels around it.", other.w, other.h, frame.w, frame.h)});
    }
    let mut found = verdict(&full(frame, other), what);
    let w = frame.w.min(other.w).max(16);
    sized(&mut found, (w, (w * frame.h / frame.w).max(16)), frame, what);
    found
}

fn verdict(d: &Difference, what: &str) -> Value {
    let regions: Vec<_> = d.regions.iter().take(12).map(|r| {
        let kind = if r.detail > 6. { "only in the export" } else if r.detail < -6. { "only in the other picture" } else { "looks different" };
        json!({"box": r.area.map(|v| (v * 1e4).round() / 1e4), "where": place(&r.area), "share": round(r.share * 100.) / 100., "average_difference": round(r.by), "kind": kind})
    }).collect();
    let mut say = Vec::new();
    if let Some([size, y, b, r]) = d.shift {
        let mut words = Vec::new();
        if y.abs() > 1.5 { words.push(if y > 0. { "brighter" } else { "darker" }) }
        if (r - b).abs() > 2. { words.push(if r > b { "warmer" } else { "cooler" }) }
        let words = if words.is_empty() { "different in color".into() } else { words.join(" and ") };
        say.push(format!("The whole export is {words} than the {what}, by about {size:.0} of 255."));
    }
    if !d.regions.is_empty() {
        say.push(format!("The {what} and the export differ in {}: {}.", crate::plural(d.regions.len(), "place"), d.regions.iter().take(3).map(|r| place(&r.area)).collect::<Vec<_>>().join(", ")));
    }
    json!({"result": if d.same() { "same" } else { "different" }, "average_difference": round(d.raw), "regions": regions,
        "whole_picture_shift": d.shift.map(|s| round(s[0])),
        "message": if d.same() { format!("No difference was found between the {what} and the export.") } else { say.join(" ") }})
}

pub fn place(a: &Area) -> String {
    if a[2] > 0.7 && a[3] > 0.7 { return "most of the picture".into() }
    let (x, y) = (a[0] + a[2] / 2., a[1] + a[3] / 2.);
    let row = if y < 0.36 { "top" } else if y > 0.64 { "bottom" } else { "middle" };
    let column = if x < 0.36 { " left" } else if x > 0.64 { " right" } else if row == "middle" { "" } else { " center" };
    format!("{row}{column}")
}

fn marked(left: &Picture, right: &Picture, d: &Difference) -> Picture {
    let (mut l, mut r) = (left.clone(), right.clone());
    for region in d.regions.iter().take(12) {
        l.frame(region.area, BOX);
        r.frame(region.area, BOX);
    }
    l.beside(&r)
}

/// Small places again, close up and without a box, from the pictures at full size.
fn enlarged(output: &Path, what: &str, left: &Picture, right: &Picture, d: &Difference, found: &mut Value) -> Result<()> {
    let small: Vec<Area> = d.regions.iter().map(|r| r.area).filter(|a| a[2] < 0.2 && a[3] < 0.2).take(6).collect();
    let mut files = Vec::new();
    for (i, a) in small.iter().enumerate() {
        // Twice the place itself, and enough around it to know where it is.
        let (w, h) = ((a[2] * 2.).max(0.12), (a[3] * 2.).max(0.12));
        let area = [(a[0] + a[2] / 2. - w / 2.).clamp(0., 1. - w), (a[1] + a[3] / 2. - h / 2.).clamp(0., 1. - h), w, h];
        let (l, r) = (left.cut(area), right.cut(area));
        let tall = (640 * r.h / r.w.max(1)).clamp(16, 1280);
        let file = output.join(format!("{what}-close-{}.png", i + 1));
        l.sized(640, tall).beside(&r.sized(640, tall)).save(&file)?;
        files.push(file);
    }
    if !files.is_empty() { found["close_ups"] = json!(files) }
    Ok(())
}

fn layers(movie: &Value, plan: &Value, at: i64, d: &Difference) -> Value {
    let clips = active(movie, plan, at);
    json!(clips.into_iter().filter_map(|c| {
        let area = sits(movie, c);
        let hit = area.as_ref().is_none_or(|a| d.regions.iter().any(|r| touch(&r.area, a)));
        hit.then(|| json!({"clip": c["id"], "kind": c["kind"], "text": c["text"], "moves": area.is_none()}))
    }).collect::<Vec<_>>())
}

/// Visible clips at a frame, the bottom one first, in the renderer's order.
fn active<'a>(movie: &'a Value, plan: &Value, at: i64) -> Vec<&'a Value> {
    let clips = list(&movie["clips"], "clips").unwrap_or_default();
    let by: std::collections::HashMap<_, _> = clips.iter().filter_map(|c| Some((c["id"].as_str()?, c))).collect();
    plan["slots"].as_array().into_iter().flatten().filter(|s| s[3] == true).filter_map(|s| by.get(s[0].as_str()?).copied())
        .filter(|c| { let a = c["at"].as_i64().unwrap_or(0); a <= at && at < a + c["n"].as_i64().unwrap_or(0) }).collect()
}

/// The source picture that a plain clip shows at this frame, read without the renderer.
/// Also the areas that other layers cover, and the media ID.
fn source(export: &Export, plan: &Value, at: i64, frame: &Picture, behind: [u8; 3]) -> std::result::Result<(Picture, Vec<Area>, String), String> {
    let stack = active(export.movie, plan, at);
    // The same rule as the story check: a logo or a texture over the shot is not the shot.
    let known = Layers::new(export.movie, export.paths);
    let full = |c: &Value| is_picture(c) && sits(export.movie, c).as_ref().is_some_and(whole);
    let Some(under) = stack.iter().rposition(|c| full(c) && known.solid(c)).or_else(|| stack.iter().rposition(|c| full(c))) else {
        return Err("No full-size picture clip is under the playhead.".into());
    };
    let c = stack[under];
    let v = |k: &str, d: f64| c[k].as_f64().unwrap_or(d);
    let (offset, left) = (at - c["at"].as_i64().unwrap_or(0), c["at"].as_i64().unwrap_or(0) + c["n"].as_i64().unwrap_or(0) - 1 - at);
    let fading = |k: &str, frames: i64| c[k].as_i64().unwrap_or(0) > frames;
    let grade = c["grade"].as_object().is_some_and(|g| g.values().any(|x| x.as_f64().is_some_and(|n| n != 0.) || x.as_str().is_some_and(|s| s != "neutral")));
    let effects = [
        (grade, "a color adjustment"), (v("blur", 0.) > 0., "blur"), (v("sharpen", 0.) > 0., "sharpening"), (v("opacity", 1.) < 1., "transparency"),
        (c["key"].is_string(), "a color key"), (c["mirror"] == true || c["flip"] == true, "a mirrored picture"), (c["crop"].is_object(), "a crop"),
        (!matches!(text(c, "fit"), "" | "contain"), "a different fit"), (fading("fadeIn", offset) || fading("fadeOut", left), "a fade"),
    ];
    if let Some((_, what)) = effects.iter().find(|e| e.0) {
        return Err(format!("This clip has {what}, so it is meant to differ from its source."));
    }
    let covered: Option<Vec<Area>> = stack[under + 1..].iter().map(|c| known.area(c)).collect();
    let covered = covered.ok_or("A layer above this clip moves, so the source cannot be compared.")?;
    let id = text(c, "asset").to_string();
    let asset = export.movie["assets"].as_array().into_iter().flatten().find(|a| a["id"] == id.as_str()).ok_or("The clip has no media item.")?;
    let file = PathBuf::from(export.paths.get(&id).and_then(Value::as_str).ok_or("The clip is not linked to a file.")?);
    let moment = if c["kind"] == "image" { None } else {
        let rate = media::steady(asset).ok_or("This source has an uneven frame rate, so its exact frame is not certain.")?;
        let speed = v("speed", 1.);
        let step = if c["reverse"] == true { left } else { offset };
        let t = v("src", 0.) + if speed == 0. { 0. } else { step as f64 * speed / media::fps(&plan["fps"]) };
        Some((((t * rate + 1e-5).floor() - 0.4) / rate).max(0.))
    };
    let (w, h) = (frame.w, frame.h);
    let filter = format!("scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos,format=rgba,pad={w}:{h}:-1:-1:color=0x{:02x}{:02x}{:02x}", behind[0], behind[1], behind[2]);
    Ok((picture::read(&file, moment, &filter, behind)?, covered, id))
}
