//! What a new version of the script changes for the people, things, shots and plans built on the old one.
use crate::{breakdown, corrections, earlier, load, matching, model::*, save, shots};
use media_core::{round, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let previous = earlier(&config["previous"])?;
    let list = earlier(&config["shots"])?;
    let mut names = list.as_ref().map(|p| p.0.names.clone()).unwrap_or_default();
    if let Some(p) = &previous {
        names.add(p.0.names.clone());
    }
    let mut new = load(config, "file", &names)?;
    // Both versions are read with the same answers, or a settled name would look like a change.
    let old_file = config.get("old").filter(|v| !v.is_null()).map(|_| load(config, "old", &names)).transpose()?;
    // Corrections and the shot list are handed on to the next job.
    let (mut fixes, mut shot_list) = (vec![], Value::Null);
    let list = match list {
        Some((script, result)) => {
            fixes = corrections(&result)?;
            shot_list = shots::carried(result);
            if !shot_list["shots"].is_array() {
                return Err("shots must be the receipt.json of a shot list".into());
            }
            Some(script)
        }
        None => None,
    };
    let mut old = match (previous, old_file, &list) {
        (Some(_), Some(_), _) => return Err("Choose either an old file or a previous result, not both".into()),
        (Some((script, result)), None, _) => {
            let newer = corrections(&result)?;
            fixes.retain(|f| !newer.contains(f));
            fixes.splice(0..0, newer);
            if shot_list.is_null() {
                shot_list = shots::carried(result);
            }
            script
        }
        (None, Some(script), _) => script,
        (None, None, Some(script)) => script.clone(),
        (None, None, None) => return Err("Select the old version of the script".into()),
    };
    // A saved version keeps the reading it was saved with.
    let answered = old.names.differ(&new.names);
    if !answered.is_empty() {
        new.warnings.push("Your answers about names are newer than the earlier version. Lines with those names may be read differently now, although their text is the same.".into());
    }
    if let Some(script) = &list {
        matching::inherit(script, &mut old);
    }
    let links = match &config["links"] {
        Value::Null => &[][..],
        v => v.as_array().ok_or("links must be a list")?,
    };
    let m = matching::inherit(&old, &mut new);
    let a = breakdown::build(&old, &fixes).scenes;
    let breakdown::Breakdown { scenes: b, unplaced } = breakdown::build(&new, &fixes);
    let names = |items: &[breakdown::Item]| -> HashMap<(String, String), Value> {
        items.iter().map(|i| ((i.category.clone(), i.name.to_lowercase()), json!({"category": i.category, "name": i.name, "line": i.evidence.first().map(|e| e.line)}))).collect()
    };
    let gone = |x: &HashMap<(String, String), Value>, y: &HashMap<(String, String), Value>| {
        let mut v: Vec<_> = x.iter().filter(|(k, _)| !y.contains_key(k)).collect();
        v.sort_by(|p, q| p.0.cmp(q.0));
        v.into_iter().map(|(_, v)| v.clone()).collect::<Vec<Value>>()
    };
    let from_old: HashMap<usize, &matching::Pair> = m.pairs.iter().map(|p| (p.old, p)).collect();
    let from_new: HashMap<usize, &matching::Pair> = m.pairs.iter().map(|p| (p.new, p)).collect();
    let mut scenes: Vec<Value> = Vec::new();
    let mut count: HashMap<&str, usize> = HashMap::new();
    // Scene ID to what happened to it, for links and shots.
    let mut fate: HashMap<&str, (&'static str, Vec<String>)> = HashMap::new();
    let mut renames: HashMap<(String, String), usize> = HashMap::new();
    let label = |s: &Scene| json!({"number": s.number, "heading": s.heading, "line": s.line});
    let side = |s: &Scene, i: usize| json!({"number": s.number, "heading": s.heading, "line": s.line, "position": i + 1});
    let old_matched = Sentences::of(old.scenes.iter().enumerate().filter(|(i, _)| from_old.contains_key(i)));
    let new_matched = Sentences::of(new.scenes.iter().enumerate().filter(|(j, _)| from_new.contains_key(j)));
    for (j, s) in new.scenes.iter().enumerate() {
        let Some(p) = from_new.get(&j) else {
            // Did it grow out of a scene that still exists?
            let source = old_matched.parent(s);
            *count.entry("added").or_default() += 1;
            scenes.push(json!({"scene": s.id, "status": "added", "new": side(s, j), "seen_before": m.revived.contains(&j), "split_from": source.map(|i| label(&old.scenes[i])),
                "items_added": gone(&names(&b[j]), &HashMap::new()), "items_removed": [], "moved": false, "renumbered": false}));
            continue;
        };
        let o = &old.scenes[p.old];
        let mut lines: Vec<Value> = Vec::new();
        let (ups, downs): (HashSet<usize>, HashSet<usize>) = p.elements.iter().copied().unzip();
        for (x, y) in &p.elements {
            let (e, f) = (&o.elements[*x], &s.elements[*y]);
            if e.kind == Kind::Character && !e.speaker.as_deref().unwrap_or("").eq_ignore_ascii_case(f.speaker.as_deref().unwrap_or("")) {
                *renames.entry((e.speaker.clone().unwrap_or_default(), f.speaker.clone().unwrap_or_default())).or_default() += 1;
            }
            if e.kind != f.kind || plain(&e.text) != plain(&f.text) {
                lines.push(json!({"change": "changed", "element": f.id, "kind": f.kind, "old_line": e.line, "new_line": f.line, "old_text": e.text, "new_text": f.text}));
            }
        }
        for e in o.elements.iter().enumerate().filter(|(x, _)| !ups.contains(x)).map(|(_, e)| e) {
            lines.push(json!({"change": "removed", "element": e.id, "kind": e.kind, "old_line": e.line, "new_line": null, "old_text": e.text, "new_text": null}));
        }
        for e in s.elements.iter().enumerate().filter(|(y, _)| !downs.contains(y)).map(|(_, e)| e) {
            lines.push(json!({"change": "added", "element": e.id, "kind": e.kind, "old_line": null, "new_line": e.line, "old_text": null, "new_text": e.text}));
        }
        lines.sort_by_key(|l| l["new_line"].as_u64().or(l["old_line"].as_u64()));
        let words = |s: &Scene| s.elements.iter().map(|e| e.text.as_str()).collect::<Vec<_>>().join("\n");
        let reread = !lines.is_empty() && answered.iter().any(|n| holds(s, n)) && holds(s, &words(o)) && holds(o, &words(s));
        if reread {
            lines.clear();
        }
        let omitted = s.omitted && !o.omitted;
        let status = if omitted { "omitted" } else if lines.is_empty() { "same" } else { "changed" };
        let renumbered = o.number != s.number;
        *count.entry(status).or_default() += 1;
        *count.entry("moved").or_default() += p.moved as usize;
        *count.entry("renumbered").or_default() += renumbered as usize;
        // "OMITTED" has no place or time to compare with.
        let what = if s.omitted || o.omitted { vec![] } else { setting_changes(o.setting(), s.setting()) };
        let mut notes = what.clone();
        if p.moved {
            notes.push(format!("Moved from position {} to {}", p.old + 1, j + 1));
        }
        if renumbered {
            notes.push(format!("Scene number {} is now {}", o.number.as_deref().unwrap_or("none"), s.number.as_deref().unwrap_or("none")));
        }
        let (x, y) = (names(&a[p.old]), names(&b[j]));
        fate.insert(&s.id, (status, notes.clone()));
        if reread {
            notes.push("The words are the same. An answer about names changed how they are read".into());
        }
        scenes.push(json!({"scene": s.id, "status": status, "old": side(o, p.old), "new": side(s, j), "moved": p.moved, "renumbered": renumbered,
            "notes": notes, "setting_changed": !what.is_empty(), "words_in_common": round(p.same), "eighths_change": s.eighths as i64 - o.eighths as i64,
            "items_added": gone(&y, &x), "items_removed": gone(&x, &y), "lines": lines}));
    }
    for (i, s) in old.scenes.iter().enumerate().filter(|(i, _)| !from_old.contains_key(i)) {
        let home = new_matched.parent(s);
        *count.entry("removed").or_default() += 1;
        fate.insert(&s.id, ("removed", home.map(|j| format!("Most of it is now in {}", new.scenes[j].heading.as_deref().unwrap_or("the opening"))).into_iter().collect()));
        scenes.push(json!({"scene": s.id, "status": "removed", "old": side(s, i), "merged_into": home.map(|j| label(&new.scenes[j])),
            "items_added": [], "items_removed": gone(&names(&a[i]), &HashMap::new()), "moved": false, "renumbered": false}));
    }
    let cast = people(&old, &new, &scenes, &a, &b, &renames);
    let assets = things(&scenes);
    // A list that only came along inside `previous` counts as much as one named in `shots`.
    let shots = shot_list["shots"].is_array().then(|| shots::affected(&shot_list, &new, &fate)).transpose()?;
    let unknown = shots.is_none().then_some("Which shots this affects is not known, because no shot list came with the old version. Select the result of a shot list as shots.");
    let mut linked = Vec::new();
    for l in links {
        let scene = match (l["scene"].as_str(), l["number"].as_str()) {
            (Some(id), _) => old.scenes.iter().position(|s| s.id == id),
            (None, Some(n)) => old.scenes.iter().position(|s| s.number.as_deref() == Some(n)),
            _ => return Err("Each link needs the ID or the number of a scene in the old script".into()),
        };
        let mut l = l.clone();
        if !l.is_object() {
            return Err("Each link must be an object".into());
        }
        let Some(i) = scene else {
            (l["affected"], l["reasons"]) = (json!(true), json!(["Its scene was not in the old script"]));
            linked.push(l);
            continue;
        };
        let id = old.scenes[i].id.as_str();
        let (status, notes) = &fate[id];
        let mut reasons = notes.clone();
        // Linked to one thing in the scene: only a change to that thing matters.
        let item = l["item"].as_str().map(str::to_lowercase);
        let hit = match &item {
            Some(name) => {
                let still = from_old.get(&i).is_some_and(|p| b[p.new].iter().any(|x| x.name.to_lowercase() == *name));
                let was = a[i].iter().any(|x| x.name.to_lowercase() == *name);
                if was && !still {
                    reasons.push(format!("{name} is no longer on the list for this scene"));
                } else if !was && !still {
                    reasons.push(format!("{name} was not found in this scene"));
                }
                !still
            }
            None => *status != "same",
        };
        if *status != "same" {
            reasons.insert(0, format!("The scene was {status}"));
        }
        (l["affected"], l["scene_status"]) = (json!(hit || !notes.is_empty()), json!(status));
        l["new_number"] = json!(from_old.get(&i).and_then(|p| new.scenes[p.new].number.clone()));
        (l["scene"], l["reasons"]) = (json!(id), json!(reasons));
        linked.push(l);
    }
    let of = |k: &str| count.get(k).copied().unwrap_or(0);
    save(output, &new)?;
    Ok(json!({"preset": "script-compare", "file": config["file"],
        "summary": {"same": of("same"), "changed": of("changed"), "added": of("added"), "removed": of("removed"), "omitted": of("omitted"),
            "moved": of("moved"), "renumbered": of("renumbered"), "shots_affected": shots.as_ref().map(|s| s.iter().filter(|x| x["affected"] == true).count()),
            "links_affected": linked.iter().filter(|x| x["affected"] == true).count()},
        "scenes": scenes, "cast": cast, "assets": assets, "shots": shots, "shots_note": unknown, "links": linked, "note": crate::NOTE,
        "corrections": fixes, "unplaced_corrections": unplaced, "shot_list": shot_list, "warnings": new.warnings, "unsure": new.unsure, "names": new.names}))
}

/// Which scenes hold which sentences, read once for all questions.
struct Sentences(HashMap<u64, Vec<usize>>);

impl Sentences {
    fn body(s: &Scene) -> HashSet<u64> {
        s.elements.iter().filter(|e| matches!(e.kind, Kind::Action | Kind::Dialogue | Kind::Shot)).flat_map(|e| shots::sentences(&e.text)).map(|(t, _)| hash(&[&plain(t).to_lowercase()])).collect()
    }

    fn of<'a>(scenes: impl Iterator<Item = (usize, &'a Scene)>) -> Self {
        let mut index: HashMap<u64, Vec<usize>> = HashMap::new();
        scenes.for_each(|(i, s)| Self::body(s).into_iter().for_each(|h| index.entry(h).or_default().push(i)));
        Sentences(index)
    }

    /// The scene that already holds most of this one, if there is one.
    fn parent(&self, s: &Scene) -> Option<usize> {
        let mine = Self::body(s);
        let mut hits: HashMap<usize, usize> = HashMap::new();
        mine.iter().filter_map(|h| self.0.get(h)).flatten().for_each(|i| *hits.entry(*i).or_default() += 1);
        let (i, n) = hits.into_iter().max_by_key(|(i, n)| (*n, *i))?;
        (n * 2 > mine.len()).then_some(i)
    }
}

fn people(old: &Script, new: &Script, scenes: &[Value], a: &[Vec<breakdown::Item>], b: &[Vec<breakdown::Item>], renames: &HashMap<(String, String), usize>) -> Vec<Value> {
    let within = |script: &Script, lists: &[Vec<breakdown::Item>]| {
        let mut m: HashMap<String, (String, Vec<String>)> = HashMap::new();
        for (s, items) in script.scenes.iter().zip(lists) {
            for i in items.iter().filter(|i| i.category == "cast") {
                m.entry(i.name.to_lowercase()).or_insert_with(|| (i.name.clone(), vec![])).1.push(s.id.clone());
            }
        }
        m
    };
    let (x, y) = (within(old, a), within(new, b));
    // Only a change in who speaks or what is said by or around them touches a performer's scene.
    let touched: HashSet<&str> = scenes.iter().filter(|s| s["status"] == "changed").filter_map(|s| s["scene"].as_str()).collect();
    let mut names: Vec<&String> = x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))).collect();
    names.sort();
    let mut out = Vec::new();
    for n in names {
        let empty = (String::new(), vec![]);
        let (p, q) = (x.get(n).unwrap_or(&empty), y.get(n).unwrap_or(&empty));
        let gained: Vec<_> = q.1.iter().filter(|s| !p.1.contains(s)).collect();
        let lost: Vec<_> = p.1.iter().filter(|s| !q.1.contains(s)).collect();
        let changed: Vec<_> = q.1.iter().filter(|s| p.1.contains(s) && touched.contains(s.as_str())).collect();
        if gained.is_empty() && lost.is_empty() && changed.is_empty() {
            continue;
        }
        let status = if q.1.is_empty() { "removed" } else if p.1.is_empty() { "added" } else { "changed" };
        let renamed = (status == "removed").then(|| renames.iter().filter(|(k, _)| k.0.to_lowercase() == *n && !x.contains_key(&k.1.to_lowercase())).max_by_key(|r| r.1).map(|(k, _)| k.1.clone())).flatten();
        out.push(json!({"name": if p.0.is_empty() { &q.0 } else { &p.0 }, "status": status, "maybe_renamed_to": renamed,
            "scenes_gained": gained, "scenes_lost": lost, "scenes_changed": changed}));
    }
    out
}

fn things(scenes: &[Value]) -> Vec<Value> {
    let mut order: Vec<(String, String)> = Vec::new();
    let mut found: HashMap<(String, String), (Vec<Value>, Vec<Value>)> = HashMap::new();
    for s in scenes {
        for (list, added) in [("items_added", true), ("items_removed", false)] {
            for i in s[list].as_array().into_iter().flatten().filter(|i| i["category"] != "cast") {
                let key = (i["category"].as_str().unwrap_or("").to_string(), i["name"].as_str().unwrap_or("").to_string());
                let entry = found.entry(key.clone()).or_insert_with(|| {
                    order.push(key);
                    Default::default()
                });
                if added { &mut entry.0 } else { &mut entry.1 }.push(s["scene"].clone());
            }
        }
    }
    order.into_iter().map(|k| { let (a, r) = &found[&k]; json!({"category": k.0, "name": k.1, "scenes_added": a, "scenes_removed": r}) }).collect()
}
