//! Scenes and shots from a `script-shots` result, and bringing in a changed script without
//! losing anything a person wrote.
use crate::{story::*, util::*};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

/// The reasons `script-shots` gives to shots that cover speech.
const SPEECH: &[&str] = &["The only person who speaks", "Holds the whole conversation", "Lets you cut between speakers", "For the strongest lines"];
/// What a shot takes from the script. A field still equal to what the script last gave is the script's to change.
const FROM_SCRIPT: &[&str] = &["framing", "movement", "description", "covers", "cast", "dialogue", "seconds", "notes"];

#[derive(Default)]
pub struct Changes {
    added: Vec<String>,
    changed: Vec<String>,
    orphaned: Vec<String>,
}

/// "MARA" in a script reads better as "Mara" in the bible.
fn display(name: &str) -> String {
    if name.chars().any(char::is_lowercase) {
        return name.trim().into();
    }
    let mut start = true;
    name.trim().to_lowercase().chars().flat_map(|c| {
        let up = std::mem::replace(&mut start, !c.is_alphanumeric() && c != '\'');
        if up { c.to_uppercase().collect::<Vec<_>>() } else { vec![c] }
    }).collect()
}

/// "(whispered) That was never lit." is a delivery and a line.
fn speech(text: &str) -> (String, String) {
    let t = text.trim();
    match t.strip_prefix('(').and_then(|r| r.split_once(')')) {
        Some((how, line)) if !line.trim().is_empty() => (how.trim().into(), line.trim().into()),
        _ => (String::new(), t.into()),
    }
}

/// Put a `script-shots` result into the story.
pub fn merge(story: &mut Value, result: &Value) -> Result<Changes> {
    if !result["shots"].is_array() || !result["scenes"].is_array() {
        return bad("Choose a shot list made from a script");
    }
    let mut taken: HashSet<String> = list(story, "bible").iter().chain(list(story, "scenes")).map(|v| text(v, "id").to_owned()).collect();
    taken.extend(shots(story).map(|x| text(x.1, "id").to_owned()));
    taken.extend(list(story, "bible").iter().flat_map(|b| list(b, "references")).chain(list(&story["style"], "references")).map(|r| text(r, "id").to_owned()));
    taken.extend(list(result, "shots").iter().map(|s| text(s, "id").to_owned()));
    taken.extend(list(result, "scenes").iter().map(|s| text(s, "scene").to_owned()));

    // One bible entry per name. The link is remembered, so a renamed character stays the same one.
    let mut names: Map<String, Value> = story["script"]["characters"].as_object().cloned().unwrap_or_default();
    let has = |story: &Value, id: &Value| list(story, "bible").iter().any(|b| b["id"] == *id);
    for name in list(result, "shots").iter().flat_map(|s| list(s, "subject")).filter_map(Value::as_str).filter(|n| !n.trim().is_empty()) {
        if names.get(name).is_some_and(|id| has(story, id)) {
            continue;
        }
        let same = list(story, "bible").iter().find(|b| b["kind"] == "character" && text(b, "name").eq_ignore_ascii_case(name.trim()));
        let id = match same {
            Some(b) => text(b, "id").to_owned(),
            None => {
                let id = slug(name, "character", &taken);
                taken.insert(id.clone());
                story["bible"].as_array_mut().ok_or("The bible must be a list".to_string())?.push(json!({
                    "id": id, "kind": "character", "name": display(name), "description": "",
                    "person": {"real": false, "subject": null}, "traits": [], "wears": [], "references": []}));
                id
            }
        };
        names.insert(name.into(), json!(id));
    }

    // A shot list gives each beat's words but not its speaker. A shot of one speaker does.
    let mut beats: HashMap<&str, &str> = HashMap::new();
    for b in list(result, "scenes").iter().flat_map(|s| list(s, "beats")) {
        beats.insert(text(b, "beat"), text(b, "text"));
    }
    let mut speaker: HashMap<&str, &str> = HashMap::new();
    let mut spoken: HashSet<&str> = HashSet::new();
    for s in list(result, "shots").iter().filter(|s| SPEECH.contains(&text(s, "reason"))) {
        for beat in list(s, "covers").iter().filter_map(Value::as_str) {
            spoken.insert(beat);
            if let [Value::String(who)] = list(s, "subject") {
                speaker.insert(beat, who);
            }
        }
    }

    // Someone may have deleted the one-speaker shot since. What it told us still holds.
    let mut speakers: Map<String, Value> = story["script"]["speakers"].as_object().cloned().unwrap_or_default();
    speakers.extend(speaker.into_iter().map(|(beat, who)| (beat.to_owned(), json!(who))));

    let before: Map<String, Value> = story["script"]["shots"].as_object().cloned().unwrap_or_default();
    let mut baseline = before.clone();
    let mut changes = Changes::default();
    let present: HashSet<String> = shots(story).map(|x| text(x.1, "id").to_owned()).collect();
    // Where the next new shot of each scene goes: after the script shot before it.
    let mut after: HashMap<String, usize> = HashMap::new();
    let mut scene_at = 0;
    for s in list(result, "scenes") {
        let id = text(s, "scene");
        if !is_id(id) {
            return bad("This shot list has a scene without a valid ID");
        }
        let heading = text(s, "heading");
        let number = s["number"].as_str().map(str::to_owned);
        let given = story["script"]["scenes"][id].clone();
        let scenes = story["scenes"].as_array_mut().ok_or("The scenes must be a list".to_string())?;
        if let Some(at) = scenes.iter().position(|x| x["id"] == id) {
            if scenes[at]["heading"] == given {
                scenes[at]["heading"] = json!(heading);
            }
            scene_at = at + 1;
        } else {
            let time = heading.rsplit_once(" - ").map(|t| t.1.trim().to_lowercase());
            let number = number.unwrap_or_else(|| (scene_at + 1).to_string());
            scenes.insert(scene_at, json!({"id": id, "number": number, "heading": heading, "summary": "", "place": null, "time": time, "shots": []}));
            scene_at += 1;
        }
    }
    for s in list(result, "shots") {
        let id = text(s, "id");
        if !is_id(id) {
            return bad("This shot list has a shot without a valid ID");
        }
        let covers = list(s, "covers");
        let cast: Vec<Value> = list(s, "subject").iter().filter_map(|n| names.get(n.as_str()?)).map(|c| json!({"character": c, "wears": null})).collect();
        let (mut dialogue, mut words, mut notes) = (Vec::new(), 0, vec!["The length is an estimate.".to_string()]);
        for beat in covers.iter().filter_map(Value::as_str).filter(|b| spoken.contains(b)) {
            let (delivery, line) = speech(beats.get(beat).copied().unwrap_or(""));
            words += line.split_whitespace().count();
            match speakers.get(beat).and_then(Value::as_str).and_then(|w| names.get(w)) {
                Some(who) => dialogue.push(json!({"character": who, "text": line, "delivery": delivery})),
                None => notes.push(format!("Choose who says: \"{line}\"")),
            }
        }
        let seconds = if words == 0 { 3. } else { (words as f64 / 2.5 + 0.8).max(3.) };
        let mut seen = HashSet::new();
        let cast: Vec<Value> = cast.into_iter().filter(|c| seen.insert(c.to_string())).collect();
        let given = json!({"framing": s["framing"], "movement": s["movement"], "description": s["description"], "covers": covers, "cast": cast,
            "dialogue": dialogue, "seconds": num((seconds * 2. - 1e-9).ceil() / 2.), "notes": notes.join(" ")});
        let was = &before.get(id).cloned().unwrap_or_default();
        if present.contains(id) {
            let shot = shot_mut(story, id).unwrap();
            let mut touched = false;
            for key in FROM_SCRIPT {
                if shot[*key] == was[*key] && shot[*key] != given[*key] {
                    shot[*key] = given[*key].clone();
                    touched = true;
                }
            }
            shot["number"] = s["number"].clone();
            if touched {
                changes.changed.push(id.into());
            }
            let scene = story["scenes"].as_array().unwrap().iter().find(|c| list(c, "shots").iter().any(|x| x["id"] == id)).unwrap();
            let at = list(scene, "shots").iter().position(|x| x["id"] == id).unwrap();
            after.insert(text(scene, "id").into(), at + 1);
        } else {
            let scene = story["scenes"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == s["scene"]);
            let Some(scene) = scene else { return bad("This shot list has a shot outside its scenes") };
            let place = after.entry(text(scene, "id").into()).or_insert(0);
            let mut shot = json!({"id": id, "number": s["number"], "kind": "generated", "props": [], "place": null,
                "sound": {"effects": "", "ambience": "", "music": ""}, "avoid": "", "start": {"from": "none"}, "end": {"from": "none"},
                "target": null, "edits": {}, "use_references": null, "source": null, "chosen": null, "kept": null});
            for key in FROM_SCRIPT {
                shot[*key] = given[*key].clone();
            }
            scene["shots"].as_array_mut().unwrap().insert(*place, shot);
            *place += 1;
            changes.added.push(id.into());
        }
        baseline.insert(id.into(), given);
    }
    let now: HashSet<&str> = list(result, "shots").iter().map(|s| text(s, "id")).collect();
    // Never removed here. The person decides, because these may hold work.
    changes.orphaned = before.keys().filter(|id| !now.contains(id.as_str()) && present.contains(*id)).cloned().collect();
    let headings = object(list(result, "scenes").iter().map(|s| (text(s, "scene").into(), s["heading"].clone())));
    story["script"] = json!({"characters": names, "shots": baseline, "scenes": headings, "speakers": speakers});
    Ok(changes)
}

pub fn update(args: &Value) -> Result<Value> {
    let root = folder(args)?;
    let _held = story_lock(&root)?;
    let mut open = Open::read(&root)?;
    same_revision(&open, args)?;
    let changes = merge(&mut open.story, &args["shots"])?;
    check(&open.story)?;
    open.write()?;
    Ok(json!({"story": open.story, "added": changes.added, "changed": changes.changed, "orphaned": changes.orphaned}))
}
