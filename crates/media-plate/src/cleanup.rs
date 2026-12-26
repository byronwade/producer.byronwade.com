//! Track, matte, clean plate and quality scan as one job. It always stops for a person: nothing is called
//! final until a second call approves exactly the files that were looked at.
use crate::{choice, engine, hole::{Marked, State}, list, media_file, number, only, own, plate::runs, read_json, round, same_file, video::{self, Info}, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{io::Read, path::{Path, PathBuf}, time::Instant};

const SETTINGS: [&str; 16] = ["file", "start", "end", "track", "mask", "region", "engines", "refine", "matte", "plate", "go_on", "previous", "approve", "shown", "accept_unfilled", "note"];

/// Settings a caller may give a step. The rest is filled in here.
const MATTE: [&str; 7] = ["softness", "steady", "corrections", "remove", "side_by_side", "memory_mb", "restart"];

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, &SETTINGS)?;
    match &config["approve"] {
        Value::Null => work(output, config),
        Value::Bool(yes) => decide(output, config, *yes),
        _ => Err("approve must be true or false".into()),
    }
}

/// The settings of one step, as a list of named values.
fn part(config: &Value, key: &str) -> Result<Map<String, Value>> {
    match &config[key] {
        Value::Null => Ok(Map::new()),
        Value::Object(m) => Ok(m.clone()),
        _ => Err(format!("{key} must be a list of named values")),
    }
}

/// A finished step of the earlier job, checked before it is used again.
fn earlier(old: &Value, step: &str) -> Option<PathBuf> {
    old["steps"].as_array()?.iter().find(|s| s["step"] == step).and_then(|s| s["receipt"].as_str()).map(PathBuf::from).filter(|p| p.is_file())
}

fn work(output: &Path, given: &Value) -> Result<Value> {
    let clock = Instant::now();
    for key in ["shown", "accept_unfilled", "note"] {
        if !given[key].is_null() {
            return Err(format!("{key} belongs with approve"));
        }
    }
    let old = if given["previous"].is_null() { Value::Null } else { read_json(&media_file(&given["previous"])?)? };
    let mut config = given.clone();
    let restart = match &given["matte"]["restart"] { Value::Null => false, v => v.as_bool().ok_or("restart must be true or false")? };
    let mut kept_from: Vec<String> = Vec::new();
    if !old.is_null() {
        if old["preset"] != "cleanup" || !old["steps"].is_array() {
            return Err("The earlier result is from a different tool".into());
        }
        if config["file"].is_null() {
            config["file"] = old["source"].clone();
        }
        let marks = ["track", "mask", "region"];
        let new_mark = marks.iter().any(|k| !given[*k].is_null());
        for (key, value) in old["settings"].as_object().into_iter().flatten() {
            if new_mark && marks.contains(&key.as_str()) || key == "matte" && restart {
                continue;
            }
            // Each setting of a step stays by itself, so a new one does not reset the others.
            if ["matte", "plate"].contains(&key.as_str()) && config[key].is_object() {
                for (k, v) in value.as_object().into_iter().flatten().filter(|(k, _)| *k != "corrections") {
                    if config[key][k].is_null() {
                        config[key][k] = v.clone();
                        kept_from.push(format!("{key}.{k}"));
                    }
                }
            } else if config[key].is_null() {
                config[key] = value.clone();
                if let Some(m) = config[key].as_object_mut().filter(|_| key == "matte") {
                    m.remove("corrections");
                }
                if config[key] != json!({}) {
                    kept_from.push(key.clone());
                }
            }
        }
    }
    let source = media_file(&config["file"])?;
    if !old.is_null() && !same_file(&source, &old["source"]) {
        return Err("The earlier result is for a different file".into());
    }
    let marks = ["track", "mask", "region"].iter().filter(|k| !config[**k].is_null()).count();
    if marks != 1 {
        return Err("Mark the object in one way: track it, or give a mask, or give a region".into());
    }
    let refine = choice(&config, "refine", &["on", "off"])? == "on";
    let go_on = match &config["go_on"] { Value::Null => false, v => v.as_bool().ok_or("go_on must be true or false")? };
    let (mut matte, plate) = (part(&config, "matte")?, part(&config, "plate")?);
    only(&Value::Object(matte.clone()), &MATTE)?;
    let plain = Value::Object(plate.clone());
    only(&plain, &["grow", "blend", "threshold", "unfilled", "doubtful", "format", "side_by_side", "memory_mb"])?;
    let folders = ["1-mask", "2-matte", "3-plate"].map(|n| output.join(n));
    if folders.iter().any(|f| f.symlink_metadata().is_ok()) {
        return Err("This job folder already holds parts of another job. Use a new folder.".into());
    }
    let mut steps: Vec<Value> = Vec::new();
    let done = |step: &str, folder: &Path, clock: Instant, again: bool| json!({"step": step, "folder": folder, "receipt": folder.join("receipt.json"), "seconds": round(clock.elapsed().as_secs_f64()), "from_earlier_job": again});

    // Where the object is.
    let mut mark = json!({"file": source, "start": config["start"], "end": config["end"]});
    if config["track"].is_object() {
        let started = Instant::now();
        let kept = earlier(&old, "mask").filter(|_| given["track"].is_null());
        let receipt = if let Some(r) = kept {
            steps.push(done("mask", r.parent().unwrap_or(output), started, true));
            r
        } else {
            let mut settings = part(&config, "track")?;
            let preset = match settings.remove("tool") {
                None => "object",
                Some(t) if t == "object" => "object",
                Some(t) if t == "mask" => "mask",
                _ => return Err("tool must be one of: object, mask".into()),
            };
            for key in ["start", "end"] {
                if !config[key].is_null() {
                    settings.insert(key.into(), config[key].clone());
                }
            }
            settings.insert("file".into(), json!(source));
            let exe = engine::find(&config["engines"], "media-matte")?;
            engine::run(&exe, preset, &folders[0], &Value::Object(settings))?;
            steps.push(done("mask", &folders[0], started, false));
            folders[0].join("receipt.json")
        };
        mark["mask"] = json!(receipt);
    } else {
        for key in ["mask", "region"] {
            if !config[key].is_null() {
                mark[key] = config[key].clone();
            }
        }
    }

    // A lost object is a person's call before any more work goes into it.
    let (info, marked) = marked(&source, &mark)?;
    // The strokes a person drew before stay, whatever else is changed and whether or not they are used this time.
    let before = if restart { vec![] } else { list(&old["settings"]["matte"], "corrections")?.to_vec() };
    let mut strokes = json!({"corrections": matte.remove("corrections"), "remove": matte.remove("remove")});
    crate::stroke::join(&mut strokes, before, &info)?;
    matte.insert("corrections".into(), strokes["corrections"].take());
    config["matte"] = Value::Object(matte.clone());
    let lost = runs(&info, |i| (marked.states[i] == State::Lost).then_some((0, None)));
    let guess = runs(&info, |i| (marked.states[i] == State::Guess).then_some((0, None)));
    let mut out = json!({
        "preset": "cleanup", "source": source, "settings": kept(&config), "start": round(info.times[0]), "end": round(info.times[info.times.len() - 1]), "frames": info.times.len(),
        "mask_lost": lost, "mask_guessed": guess, "from_earlier_job": kept_from, "original_preserved": true, "review_required": true,
    });
    if !lost.is_empty() && !go_on {
        out["state"] = json!("needs_correction");
        out["steps"] = json!(steps);
        out["next"] = json!("The object was lost at the times in mask_lost, so the job stopped there. Correct the mask at those times and run again with this result as previous, or set go_on to true to leave those pictures unchanged.");
        out["seconds"] = json!(round(clock.elapsed().as_secs_f64()));
        return Ok(out);
    }

    let mut notes: Vec<Value> = Vec::new();
    if refine && marked.kind == "mask" {
        let started = Instant::now();
        let mut settings = mark.clone();
        matte.remove("restart");
        matte.into_iter().for_each(|(k, v)| settings[k] = v);
        let r = media_core::run(crate::JOBS, "matte-refine", &folders[1], &settings)?;
        steps.push(done("matte", &folders[1], started, false));
        out["matte"] = r["matte"]["path"].clone();
        out["matte_side_by_side"] = r["side_by_side"].clone();
        out["matte_unsure"] = r["unsure"].clone();
        out["matte_too_tight"] = r["mask_too_tight"].clone();
        notes.extend(list(&r, "notes")?.iter().cloned());
        mark["mask"] = json!(folders[1].join("receipt.json"));
    } else if matte["corrections"].as_array().is_some_and(|c| !c.is_empty()) {
        notes.push("The corrections you drew are kept, but they were not used this time. They need a mask with an outline, and refine turned on.".into());
    }

    let started = Instant::now();
    let mut settings = mark;
    plate.into_iter().for_each(|(k, v)| settings[k] = v);
    let r = media_core::run(crate::JOBS, "plate", &folders[2], &settings)?;
    steps.push(done("plate", &folders[2], started, false));

    let findings = list(&r["check"], "findings")?;
    let mut look: Vec<(f64, f64, Vec<&str>)> = Vec::new();
    let more = [("mask guessed", &out["mask_guessed"]), ("edge not sure", &out["matte_unsure"]), ("mask too tight", &out["matte_too_tight"]),
        ("doubtful", &r["doubtful"]), ("never visible", &r["never_visible"]), ("not lined up", &r["not_lined_up"])];
    let all = findings.iter().map(|f| (f["what"].as_str().unwrap_or(""), &f["at"])).chain(more);
    for (what, at) in all {
        for t in at.as_array().into_iter().flatten() {
            look.push((t["start"].as_f64().unwrap_or(0.), t["end"].as_f64().unwrap_or(0.), vec![what]));
        }
    }
    look.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Things to look at that touch in time are one stop.
    let mut stops: Vec<(f64, f64, Vec<&str>)> = Vec::new();
    for (a, b, what) in look {
        match stops.last_mut().filter(|s| a <= s.1 + 0.25) {
            Some(s) => {
                s.1 = s.1.max(b);
                if !s.2.contains(&what[0]) {
                    s.2.push(what[0]);
                }
            }
            None => stops.push((a, b, what)),
        }
    }
    out["state"] = json!("ready_for_review");
    out["look_at"] = stops.iter().map(|s| json!({"start": round(s.0), "end": round(s.1), "why": s.2})).collect();
    for key in ["clean", "side_by_side", "unfilled_mask", "doubtful_mask", "frames_file", "filled_percent", "doubtful_percent", "never_visible_percent", "not_lined_up_percent", "never_visible", "not_lined_up", "doubtful", "not_removed", "check"] {
        out[key] = r[key].clone();
    }
    for note in list(&r, "notes")? {
        if !notes.contains(note) {
            notes.push(note.clone());
        }
    }
    out["notes"] = json!(notes);
    out["shown"] = json!(shown(&r)?);
    out["steps"] = json!(steps);
    out["seconds"] = json!(round(clock.elapsed().as_secs_f64()));
    out["next"] = json!("Watch the side by side, and first of all the times in look_at. Then approve this result with its shown code, or correct the mask and run again with this result as previous.");
    Ok(out)
}

/// The settings worth keeping, without what belongs to one call only.
fn kept(config: &Value) -> Value {
    let mut c = config.clone();
    if let Some(m) = c.as_object_mut() {
        ["file", "previous"].iter().for_each(|k| { m.remove(*k); });
        m.retain(|_, v| !v.is_null());
        if !m.contains_key("matte") {
            m.insert("matte".into(), json!({}));
        }
        if let Some(m) = m["matte"].as_object_mut() {
            ["remove", "restart"].iter().for_each(|k| { m.remove(*k); });
        }
    }
    c
}

fn marked(source: &Path, mark: &Value) -> Result<(Info, Marked)> {
    let from = crate::hole::range(mark)?;
    let start = if mark["start"].is_null() { from.0.unwrap_or(0.) } else { number(mark, "start", 0., 0., 1e7)? };
    let end = if mark["end"].is_null() { from.1 } else { Some(number(mark, "end", 0., 0., 1e7)?) };
    let info = video::open(source, start, end)?;
    info.spaced()?;
    let marked = Marked::read(mark, &info)?;
    Ok((info, marked))
}

fn sum(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|e| media_core::plain(path, &e))?;
    let (mut hash, mut buffer) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer).map_err(|e| media_core::plain(path, &e))? {
            0 => return Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => hash.update(&buffer[..n]),
        }
    }
}

/// One code for everything a person looks at. It changes when any of it does.
fn shown(result: &Value) -> Result<String> {
    let mut all = Sha256::new();
    for key in ["clean", "side_by_side", "unfilled_mask", "doubtful_mask", "frames_file"] {
        if !result[key].is_null() {
            all.update(sum(&media_file(&result[key])?)?);
        }
    }
    Ok(all.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect())
}

fn decide(output: &Path, config: &Value, yes: bool) -> Result<Value> {
    only(config, &["file", "previous", "approve", "shown", "accept_unfilled", "note"]).map_err(|_| "An approval takes only previous, shown, accept_unfilled and note. Run the job again to change anything else.")?;
    let receipt = media_file(&config["previous"]).map_err(|_| "Say which result this is about: give its receipt as previous")?;
    let old = read_json(&receipt)?;
    if old["preset"] != "cleanup" || old["state"] != "ready_for_review" {
        return Err("Only a result that is ready for review can be approved or declined".into());
    }
    if config["shown"].is_null() || config["shown"] != old["shown"] {
        return Err("The shown code does not match this result. Look at the result again and use its own code.".into());
    }
    let note = match &config["note"] { Value::Null => Value::Null, v if v.is_string() => v.clone(), _ => return Err("note must be text".into()) };
    let mut out = json!({"preset": "cleanup", "state": if yes { "approved" } else { "declined" }, "source": old["source"], "reviewed": receipt, "shown": old["shown"], "note": note});
    if !yes {
        out["next"] = json!("Nothing was written. Correct the mask and run again with the reviewed result as previous.");
        return Ok(out);
    }
    if shown(&old)? != old["shown"].as_str().unwrap_or("") {
        return Err("The files changed after they were made, so they are not what was reviewed. Run the job again.".into());
    }
    // The lists name every pixel that is open. Percents are rounded.
    let striped = old["settings"]["plate"]["doubtful"] == "mark";
    let mut open: Vec<String> = Vec::new();
    for (key, percent, what, counts) in [("never_visible", "never_visible_percent", "is not visible in any usable picture", true), ("not_lined_up", "not_lined_up_percent", "could not be lined up", true), ("doubtful", "doubtful_percent", "is doubtful and striped", striped)] {
        if counts && !list(&old, key)?.is_empty() {
            open.push(format!("{}% of the hole {what}", old[percent].as_f64().unwrap_or(0.).max(0.01)));
        }
    }
    if !list(&old, "not_removed")?.is_empty() {
        open.push(format!("the object is still there at {} times", list(&old, "not_removed")?.len()));
    }
    let accept = match &config["accept_unfilled"] { Value::Null => false, v => v.as_bool().ok_or("accept_unfilled must be true or false")? };
    if !open.is_empty() && !accept {
        return Err(format!("This clip is not finished: {}. Set accept_unfilled to true if that is meant.", open.join(", ")));
    }
    let clean = media_file(&old["clean"])?;
    let name = match clean.extension().and_then(|e| e.to_str()) { Some("mp4") => "final.mp4", Some("mkv") => "final.mkv", _ => "final.mov" };
    crate::unused(output, &[name])?;
    let whole = sum(&clean)?;
    own::attempt(output, |desk| {
        let mut to = desk.file(name)?;
        let mut from = std::fs::File::open(&clean).map_err(|e| media_core::plain(&clean, &e))?;
        std::io::copy(&mut from, to.writer()).map_err(|e| format!("The final clip could not be saved: {e}"))?;
        if sum(&to.path)? != whole {
            return Err("The final clip was not saved correctly. Check the drive and try again.".into());
        }
        desk.publish(vec![to])
    })?;
    out["final"] = json!(output.join(name));
    out["sha256"] = json!(whole);
    out["left_open"] = json!(!open.is_empty());
    Ok(out)
}
