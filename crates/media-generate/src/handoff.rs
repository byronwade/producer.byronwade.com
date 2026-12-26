//! What the film becomes next: an animatic, or clips in Edit.
use crate::{request, story::{self, Open}, util::*};
use serde_json::{json, Value};
use std::collections::HashSet;

/// Shots of the chosen scenes, or of the whole story.
fn chosen_shots<'a>(open: &'a Open, args: &'a Value) -> Result<Vec<(&'a Value, &'a Value)>> {
    let scenes: Option<HashSet<&str>> = match &args["scenes"] {
        Value::Null => None,
        Value::Array(a) => Some(a.iter().map(|s| s.as_str().unwrap_or("")).collect()),
        _ => return bad("scenes must be a list"),
    };
    if let Some(id) = scenes.iter().flatten().find(|id| !list(&open.story, "scenes").iter().any(|s| s["id"] == **id)) {
        return Err(problem("no_scene", format!("There is no scene \"{id}\" in this story.")));
    }
    Ok(story::shots(&open.story).filter(|x| scenes.as_ref().is_none_or(|s| s.contains(text(x.0, "id")))).collect())
}

fn spoken(shot: &Value) -> String {
    list(shot, "dialogue").iter().map(|d| text(d, "text").trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

pub fn animatic(args: &Value) -> Result<Value> {
    let open = Open::read(&story::folder(args)?)?;
    let shots = chosen_shots(&open, args)?.into_iter().map(|(scene, shot)| {
        let place = if shot["place"].is_null() { &scene["place"] } else { &shot["place"] };
        let set = place.as_str().and_then(|p| open.entry(p)).and_then(|p| {
            let refs = list(p, "references");
            refs.iter().find(|r| r["main"] == true).or(refs.first())
        });
        let image = match open.chosen(shot) {
            Some(v) => Some(open.root.join("versions").join(text(v, "id")).join("first.png")),
            None => set.map(|r| open.root.join(text(r, "file"))),
        };
        let mut out = json!({"id": shot["id"], "number": text(shot, "number"), "scene": scene["id"], "title": text(scene, "heading"),
            "description": text(shot, "description"), "seconds": shot["seconds"],
            "move": match text(shot, "movement") {
                "push_in" => "push_in",
                "pull_out" => "pull_out",
                "pan" | "tracking" => "pan_right",
                "tilt" | "crane" => "tilt_up",
                _ => "none",
            }});
        if let Some(i) = image.filter(|i| i.is_file()) {
            out["image"] = json!(i.to_string_lossy().replace('\\', "/"));
        }
        let caption = spoken(shot);
        if !caption.is_empty() {
            out["caption"] = json!(caption);
        }
        out
    });
    let shots: Vec<Value> = shots.collect();
    let size = format!("{}x{}", open.story["width"], open.story["height"]);
    Ok(json!({"title": open.story["title"], "fps": num(story::rate(text(&open.story, "rate"))), "size": size, "shots": shots}))
}

/// "1A Mara lifts the lantern"
fn label(shot: &Value) -> String {
    let mut out = text(shot, "number").to_owned();
    for word in text(shot, "description").split_whitespace() {
        if out.chars().count() + word.chars().count() > 48 {
            break;
        }
        out = format!("{out} {word}");
    }
    out.trim().trim_end_matches(['.', ',', ';', ':']).into()
}

pub fn edit_list(args: &Value) -> Result<Value> {
    let open = Open::read(&story::folder(args)?)?;
    let status = request::status(&open)?;
    let fps = story::rate(text(&open.story, "rate"));
    let frames = |seconds: f64| (seconds * fps + 1e-3).floor() as u64;
    let (mut clips, mut gaps, mut record, mut problems) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut at = 0u64;
    for (_, shot) in chosen_shots(&open, args)? {
        let id = text(shot, "id");
        let number = text(shot, "number");
        let want = ((shot["seconds"].as_f64().unwrap_or(0.) * fps).round() as u64).max(1);
        let state = &status[id];
        let v = open.chosen(shot).filter(|_| state["state"] != "missing_file");
        let Some(v) = v else {
            let missing = state["state"] == "missing_file";
            if missing {
                problems.push(json!({"shot": id, "message": format!("Shot {number}: {}", state["reasons"][0].as_str().unwrap_or("its file is missing."))}));
            }
            gaps.push(json!({"shot": id, "at": at, "n": want, "label": format!("{number} {}", if missing { "File missing" } else { "Not made yet" })}));
            at += want;
            continue;
        };
        let stale = state["state"] == "stale";
        let picture = v["media"]["type"] == "picture";
        let mut left = want;
        let mut place = |part: &Value, source: f64, n: u64| {
            let path = request::version_file(&open, part).to_string_lossy().replace('\\', "/");
            clips.push(json!({"shot": id, "version": v["id"], "label": label(shot), "kind": if picture { "image" } else { "video" }, "path": path,
                "at": at, "n": n, "src": num(source), "audio": part["media"]["sound"] == true, "stale": stale}));
            at += n;
        };
        if picture {
            place(v, 0., want);
            left = 0;
        }
        for (part, s) in request::segments(&open, v).filter(|_| !picture) {
            let (from, to) = (s["in"].as_f64().unwrap_or(0.), s["out"].as_f64().unwrap_or(0.));
            let n = frames(to - from).min(left);
            if n > 0 {
                place(part.unwrap_or(v), from, n);
                left -= n;
            }
        }
        if left > 0 {
            problems.push(json!({"shot": id, "message": format!("Shot {number} is {left} frames shorter than planned.")}));
        }
        let cost = &v["made"]["cost"];
        let known = ["charged", "entered"].iter().any(|k| !cost[k].is_null());
        let money = |k: &str| cost[k].as_str().map(|a| format!("{a} {}", text(cost, "currency")));
        record.push(json!({"shot": id, "version": v["id"], "kind": v["kind"], "model": v["made"]["model"],
            "cost": if known { money("counted").or_else(|| money("charged")) } else { money("estimate").map(|m| m + " (estimate)") }, "stand_in": v["made"]["stand_in"] == true}));
    }
    Ok(json!({"format": "producer.cut/1", "story": open.story["id"], "revision": open.revision(), "title": open.story["title"], "rate": open.story["rate"],
        "width": open.story["width"], "height": open.story["height"], "clips": clips, "gaps": gaps, "record": record, "problems": problems}))
}
