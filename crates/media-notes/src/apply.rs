//! Applying the proposals a person approved, and taking them back.
//!
//! The change file keeps the movie from before the first approval, byte for byte, with the approved list.
//! Each run builds the movie from there again, so nothing drifts and any single change can be undone.
//!
//! Approved edits never clash, so no two of them change the same setting of a clip at the same moment.
use crate::{
    alone::{few, goes, pictures, time},
    conflicts::{self, Clash, Stand},
    movie::{apply, end, fingerprint, int, join, loudness, word, Clip, Clips, Edit, Movie, Outcome},
    propose::open,
    rules::Class,
    text::shown,
    Result, METHOD,
};
use serde_json::{json, Map, Value};
use std::{collections::{BTreeSet, HashMap, HashSet}, io::Write, path::Path};

const FILES: [&str; 4] = ["movie.json", "change.json", "report.txt", "report.csv"];

struct Item {
    id: String,
    note: usize,
    text: String,
    author: String,
    summary: String,
    class: Class,
    status: String,
    /// The cancelling note that took this back.
    taken_by: Option<String>,
    from: i64,
    to: i64,
    placed: bool,
    edit: Option<Edit>,
    /// What a person should look at before saying yes.
    check: Value,
    warnings: Vec<String>,
}

impl Item {
    fn stand(&self) -> Stand<'_> {
        Stand { id: &self.id, class: self.class, from: self.from, to: self.to, edit: self.edit.as_ref() }
    }
}

fn items(review: &Value) -> Result<Vec<Item>> {
    let notes: HashMap<u64, &Value> = review["notes"].as_array().into_iter().flatten().filter_map(|n| Some((n["note"].as_u64()?, n))).collect();
    let list = review["proposals"].as_array().filter(|_| review["preset"] == "review-notes").ok_or("Choose the result of reading the notes")?;
    // Edits of the same clips share one list, as they do when the notes are read.
    let mut lists: HashSet<Clips> = HashSet::new();
    list.iter().map(|p| {
        let note = p["note"].as_u64().unwrap_or(0);
        let n = notes.get(&note).copied().unwrap_or(&Value::Null);
        // The status decides, so an edit that was put back by hand on an open or withdrawn note is never used.
        let ready = p["status"] == "ready" && p["withdrawn_by"].is_null();
        Ok(Item {
            id: p["id"].as_str().ok_or("A proposal in this review has no id")?.into(),
            note: note as usize,
            text: n["text"].as_str().unwrap_or("").into(),
            author: n["author"].as_str().unwrap_or("").into(),
            summary: p[if p["status"] == "question" { "question" } else { "summary" }].as_str().unwrap_or("").into(),
            class: p["kind"].as_str().and_then(Class::parse).unwrap_or(Class::Unclear),
            status: p["status"].as_str().unwrap_or("").into(),
            taken_by: p["withdrawn_by"].as_str().map(shown),
            from: p["moment"]["from"].as_i64().unwrap_or(0),
            to: p["moment"]["to"].as_i64().unwrap_or(0),
            placed: p["moment"].is_object(),
            check: p["check"].clone(),
            warnings: p["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(shown).collect(),
            edit: if !ready || p["edit"].is_null() { None } else { Some(Edit::parse(&p["edit"]).map_err(|why| format!("Note {}: {why}", shown(p["id"].as_str().unwrap_or(""))))?.sharing(&mut lists)) },
        })
    }).collect()
}

fn taken_back(id: &str, by: &str) -> String {
    format!("Note {id} was taken back by note {by}. To keep it, answer note {id} with yes and read the notes again")
}

enum Pick {
    All,
    Some(Vec<String>),
}
fn pick(v: &Value, name: &str) -> Result<Pick> {
    match v {
        Value::Null => Ok(Pick::Some(vec![])),
        Value::String(s) if s == "all" => Ok(Pick::All),
        Value::Array(a) => a.iter().map(|x| x.as_str().map(str::to_string).or(x.as_u64().map(|n| n.to_string())).ok_or(format!("{name} must list note ids"))).collect::<Result<_>>().map(Pick::Some),
        _ => Err(format!("{name} must be \"all\" or a list of note ids")),
    }
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    // The folder may be the one with the saved movie in it.
    if let Some(name) = FILES.iter().find(|f| output.join(f).symlink_metadata().is_ok()) {
        return Err(format!("This folder already has a file called {name}, and it was left as it is. Choose a new folder"));
    }
    // A change file continues earlier approvals. Otherwise this is the first one.
    let change = open(&config["change"], "change file")?;
    let ids = |list: &Value| -> BTreeSet<String> { list.as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect() };
    let (text, mut review, approved) = if change.is_null() {
        let text = match &config["movie"] {
            Value::String(_) => {
                let bytes = std::fs::read(crate::local_path(&config["movie"])?).map_err(|e| format!("Cannot open the movie: {e}"))?;
                String::from_utf8(bytes).map_err(|_| "Choose a saved Studio movie")?
            }
            Value::Null => return Err("Choose the movie that these notes are for".into()),
            v => v.to_string(),
        };
        (text, open(&config["review"], "review")?, BTreeSet::new())
    } else {
        if change["preset"] != "apply-notes" {
            return Err("Choose a change file made from approved notes".into());
        }
        let text = change["before"].as_str().ok_or("This change file does not hold the movie from before")?;
        (text.to_string(), change["review"].clone(), ids(&change["approved"]))
    };
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "Choose a saved Studio movie")?;
    let movie = Movie::new(data)?;
    if review["movie"] != fingerprint(&movie.data).as_str() {
        return Err("The movie changed after these notes were read. Read the notes again, with this movie and the earlier one, and they will follow".into());
    }
    let checked = !change.is_null() && !config["movie"].is_null();
    if checked && change["after"] != fingerprint(&open(&config["movie"], "movie")?).as_str() {
        return Err("The movie was edited after these notes were applied. Changing the approvals now would lose those edits. Undo them first, or read the notes again".into());
    }
    let changed = adjust(&mut review, &config["adjust"], &movie)?;
    let all = items(&review)?;
    let find = |id: &str| all.iter().find(|i| i.id == id);
    let known = |id: &String| find(id).map(|_| ()).ok_or(format!("There is no note {}", shown(id)));
    // Edits that were in the movie and were taken out by a change by hand. Each is listed until it gets a new yes or is undone.
    let mut held = ids(&change["held"]);
    let undo = match pick(&config["undo"], "undo")? {
        Pick::All => approved.union(&held).cloned().collect(),
        Pick::Some(list) => {
            for id in &list {
                known(id)?;
                if !approved.contains(id) && !held.contains(id) {
                    return Err(format!("Note {id} was not applied, so there is nothing to undo"));
                }
            }
            list.into_iter().collect()
        }
    };
    let mut now: BTreeSet<String> = approved.difference(&undo).cloned().collect();
    held.retain(|id| !undo.contains(id));
    let edits: Vec<&Item> = all.iter().filter(|i| i.edit.is_some()).collect();
    // Clashes are found again here, because an adjusted edit can meet other notes.
    let clashes = |stands: Vec<Stand>| {
        let (mut found, many) = conflicts::find(&movie, stands);
        found.retain(|c| !c.same);
        (found, many)
    };
    // Only the ones asked for are compared, so a long list of other clashes cannot hide one.
    let among = |ids: &[&BTreeSet<String>]| clashes(edits.iter().filter(|i| ids.iter().any(|s| s.contains(&i.id))).map(|i| i.stand()).collect());
    const MANY: &str = "Too many of these notes ask for the same change. Approve fewer of them";
    // A yes was for the edit as it was then, so one that was changed by hand needs a new one.
    held.extend(now.iter().filter(|id| changed.contains(*id)).cloned());
    now.retain(|id| !held.contains(id));
    // A change file from an older build can hold two edits that do not go together. A person chooses again.
    let (found, many) = among(&[&now]);
    if many {
        return Err(MANY.into());
    }
    held.extend(found.into_iter().flat_map(|c| [c.a, c.b]));
    now.retain(|id| !held.contains(id));
    // Nothing in a review or its notes can let an edit through, and neither can "all". Only its own id can.
    let approve = pick(&config["approve"], "approve")?;
    let every = matches!(approve, Pick::All);
    if let Pick::Some(list) = approve {
        for id in list {
            known(&id)?;
            if undo.contains(&id) {
                return Err(format!("Note {id} cannot be approved and undone at once"));
            }
            let item = find(&id).unwrap();
            if let Some(by) = &item.taken_by {
                return Err(taken_back(&id, by));
            }
            if item.edit.is_none() {
                return Err(match item.status.as_str() {
                    "question" => format!("Note {id} has an open question. Answer it first"),
                    "withdrawn" => format!("Note {id} was taken back by another note"),
                    _ => format!("Note {id} asks for no change"),
                });
            }
            now.insert(id);
        }
        let (found, many) = among(&[&now]);
        if let Some(c) = found.first() {
            return Err(format!("Notes {} and {} do not go together: {}. Approve one of them", c.a, c.b, c.why));
        }
        if many {
            return Err(MANY.into());
        }
    }
    // What does not go with an edit that waits. An edit that is in the movie is named first, because it keeps the other one out.
    let mut against: HashMap<String, (String, &str)> = HashMap::new();
    if every || !held.is_empty() {
        let placed = all.iter().filter(|i| i.taken_by.is_none() && i.status != "withdrawn" && (i.placed || i.edit.is_some()) && !undo.contains(&i.id));
        let (others, many) = clashes(placed.map(Item::stand).collect());
        if every && many {
            return Err("These notes disagree too often to approve together. Approve them one at a time".into());
        }
        let found: Vec<Clash> = among(&[&now, &held]).0.into_iter().chain(others).collect();
        for made in [true, false] {
            for c in found.iter().filter(|c| (now.contains(&c.a) || now.contains(&c.b)) == made) {
                against.entry(c.a.clone()).or_insert_with(|| (c.b.clone(), c.why));
                against.entry(c.b.clone()).or_insert_with(|| (c.a.clone(), c.why));
            }
        }
    }
    let waiting: Vec<Value> = edits.iter().filter(|i| !now.contains(&i.id) && (held.contains(&i.id) || every && !undo.contains(&i.id))).map(|i| {
        let (e, clash) = (i.edit.as_ref().unwrap(), against.get(&i.id));
        let mut check = if i.check.is_object() { i.check.clone() } else { json!({}) };
        // The edit may have been adjusted since the notes were read.
        (check["time"], check["goes"], check["warnings"]) = (json!(time(&movie, e)), json!(goes(&movie, e)), json!(i.warnings));
        json!({"id": i.id, "note": i.note, "change": i.summary, "check": check, "was_approved": held.contains(&i.id), "conflicts_with": clash.map(|c| &c.0), "why": clash.map(|c| c.1)})
    }).collect();
    held.retain(|id| !now.contains(id));
    // The order of notes, never the order of clicks. The same request from two people happens once.
    let mut use_now: Vec<&Item> = Vec::new();
    let mut repeated: HashMap<&str, &str> = HashMap::new();
    let mut seen: HashMap<String, &str> = HashMap::new();
    for i in edits.iter().filter(|i| now.contains(&i.id)) {
        match seen.get(&i.edit.as_ref().unwrap().json().to_string()) {
            Some(first) => drop(repeated.insert(&i.id, first)),
            None => {
                seen.insert(i.edit.as_ref().unwrap().json().to_string(), &i.id);
                use_now.push(i);
            }
        }
    }
    let list: Vec<&Edit> = use_now.iter().map(|i| i.edit.as_ref().unwrap()).collect();
    let done = apply(&movie, &list).map_err(|why| use_now.iter().find_map(|i| Some(format!("Note {}: {}", i.id, i.edit.as_ref()?.problem(&movie)?))).unwrap_or(why))?;
    let clean = list.is_empty();
    let after = if clean { text.clone() } else { serde_json::to_string(&done.data).map_err(|e| e.to_string())? };
    let new = Movie::new(done.data.clone())?;
    let report: Vec<Value> = edits.iter().filter(|i| now.contains(&i.id)).map(|i| {
        let e = i.edit.as_ref().unwrap();
        let (before, later) = compare(&movie, &new, &done, e);
        json!({"id": i.id, "note": i.note, "original_note": i.text, "author": i.author, "kind": i.class.name(), "change": i.summary,
            "goes": goes(&movie, e), "warnings": i.warnings, "before": before, "after": later, "same_as": repeated.get(i.id.as_str())})
    }).collect();
    let open_notes: Vec<Value> = all.iter().filter(|i| !now.contains(&i.id)).map(|i| {
        // Notes that are still open keep pointing at the same picture.
        let place = i.placed.then(|| place(&movie, &done, i.from, i.to));
        json!({"id": i.id, "note": i.note, "status": i.status, "now_at": place, "why": if i.edit.is_some() { "Not approved" } else { &i.summary }})
    }).collect();
    let r = movie.rate;
    let save = |name: &str, data: &str| -> Result<std::path::PathBuf> {
        let file = output.join(name);
        let new = std::fs::OpenOptions::new().write(true).create_new(true).open(&file);
        new.and_then(|mut f| f.write_all(data.as_bytes())).map_err(|e| format!("Cannot save {name}: {e}"))?;
        Ok(file)
    };
    let mut kept = json!({"preset": "apply-notes", "before": text, "review": review, "approved": now, "after": fingerprint(&done.data)});
    if !held.is_empty() {
        kept["held"] = json!(held);
    }
    let movie_file = save(FILES[0], &after)?;
    let change_file = save(FILES[1], &kept.to_string())?;
    let lengths = (r.clock(movie.length), r.clock(new.length));
    let report_file = save(FILES[2], &plain(&report, &waiting, &open_notes, &all, &done.warnings, &lengths))?;
    let table_file = save(FILES[3], &table(&report))?;
    Ok(json!({
        "preset": "apply-notes", "method": METHOD, "movie": movie_file, "change": change_file, "report": report_file, "table": table_file,
        "applied": now, "undone": undo, "waiting": waiting, "changes": report, "still_open": open_notes, "warnings": done.warnings,
        "length_before": movie.length, "length_after": new.length, "seconds_before": media_core::round(r.seconds(movie.length)), "seconds_after": media_core::round(r.seconds(new.length)),
        "same_as_before": clean, "current_movie_checked": checked, "original_preserved": true,
    }))
}

/// An expert's exact values for a proposal, such as {"4": {"db": -6}}. Gives the ids of the edits that are not the same any more.
fn adjust(review: &mut Value, changes: &Value, movie: &Movie) -> Result<HashSet<String>> {
    let mut changed = HashSet::new();
    let Some(changes) = changes.as_object() else {
        return if changes.is_null() { Ok(changed) } else { Err("adjust must name each note, such as {\"4\": {\"db\": -6}}".into()) };
    };
    for (id, fields) in changes {
        let p = review["proposals"].as_array_mut().into_iter().flatten().find(|p| p["id"] == id.as_str()).ok_or(format!("There is no note {}", shown(id)))?;
        if let Some(by) = p["withdrawn_by"].as_str() {
            return Err(taken_back(id, &shown(by)));
        }
        let mut edit = p["edit"].as_object().filter(|_| p["status"] == "ready").cloned().ok_or(format!("Note {id} has no edit to adjust. Answer its question first"))?;
        for (k, v) in fields.as_object().ok_or("Give the values to adjust by name")? {
            if k == "op" || !edit.contains_key(k) {
                return Err(format!("Note {id} has no value called {}", shown(k)));
            }
            edit.insert(k.clone(), v.clone());
        }
        let bad = |why: String| format!("Note {id}: {why}");
        let edit = Edit::parse(&edit.into()).map_err(bad)?;
        if Edit::parse(&p["edit"]).map_err(bad)? != edit {
            changed.insert(id.clone());
        }
        edit.problem(movie).map_or(Ok(()), |why| Err(bad(why)))?;
        p["edit"] = edit.json();
        // Warnings can need the transcript, so they are not found again. They tell of the edit as it was first proposed.
        if p["adjusted"] != true {
            for w in p["warnings"].as_array_mut().into_iter().flatten() {
                *w = json!(format!("Before the change by hand: {}", w.as_str().unwrap_or("")));
            }
        }
        p["adjusted"] = json!(true);
        // The old words name the old values, so they are written again.
        p["summary"] = json!(format!("{} (adjusted by hand)", describe(movie, &edit)));
    }
    Ok(changed)
}

fn describe(m: &Movie, e: &Edit) -> String {
    let r = m.rate;
    let span = |a: i64, b: i64| format!("{} to {}", r.clock(a), r.clock(b));
    let ids = e.clip_ids();
    let starts: Vec<String> = ids.iter().take(3).filter_map(|c| m.clip(c)).map(|c| r.clock(int(c, "at"))).collect();
    let clips = format!("{} at {}{}", if ids.len() == 1 { "the clip" } else { "the clips" }, starts.join(", "), if ids.len() > 3 { " and more" } else { "" });
    match e {
        Edit::Remove { from, to } => format!("Remove {}", span(*from, *to)),
        Edit::Move { from, to, before } => format!("Move {} to {}", span(*from, *to), r.clock(*before)),
        Edit::Extend { start, frames, .. } => format!("Add {frames} frames at the {} of {clips}", if *start { "start" } else { "end" }),
        Edit::Shift { by, .. } => format!("Start {clips} {} frames {}", by.abs(), if *by < 0 { "earlier" } else { "later" }),
        Edit::Lengthen { by, .. } => format!("Show {clips} {} frames {}", by.abs(), if *by < 0 { "shorter" } else { "longer" }),
        Edit::Delete { .. } => format!("Remove {clips}"),
        Edit::Level { from, to, db: Some(db), .. } => format!("Change the loudness of {clips} by {db:+} dB in {}", span(*from, *to)),
        Edit::Level { from, to, .. } => format!("Silence {clips} in {}", span(*from, *to)),
        Edit::Color { field, value, set, .. } => format!("{field} {} for {clips}", if *set { format!("set to {value}") } else { format!("changed by {value:+}") }),
        Edit::Text { old: Some(old), text, .. } => format!("Change \u{201c}{}\u{201d} to \u{201c}{}\u{201d}", shown(old), shown(text)),
        Edit::Text { text, .. } => format!("Change the words to \u{201c}{}\u{201d}", shown(text)),
        Edit::AddText { kind, from, frames, text } => format!("Add the {kind} \u{201c}{}\u{201d} in {}", shown(text), span(*from, from + frames)),
        Edit::Replace { asset, .. } => format!("Replace {clips} with {}", shown(m.asset(asset)["name"].as_str().unwrap_or(""))),
    }
}

fn place(m: &Movie, done: &Outcome, from: i64, to: i64) -> Value {
    let r = m.rate;
    let list = done.layout.stretch(from, to.max(from + 1).min(m.length.max(from + 1)));
    let parts: Vec<Value> = list.iter().map(|s| json!({"from": s.0, "to": if to > from { s.1 } else { s.0 }, "at": r.clock(s.0)})).collect();
    if parts.is_empty() && from < m.length { json!({"removed": true}) } else { json!({"removed": false, "parts": parts}) }
}

/// What the edit changed, read from the two movies and not from the proposal.
fn compare(old: &Movie, new: &Movie, done: &Outcome, e: &Edit) -> (Value, Value) {
    let r = old.rate;
    let times = |list: &[(i64, i64)]| if list.is_empty() { "Removed".to_string() } else { few(list.iter().map(|s| format!("{} to {}", r.clock(s.0), r.clock(s.1)))) };
    // All that is left of a clip, where it really plays now.
    let plays = |id: &str| join(done.parts.get(id).into_iter().flatten().map(|p| (p.0, p.1)).collect());
    let (mut a, mut b, mut lines) = (Map::new(), Map::new(), (Vec::new(), Vec::new()));
    match e {
        Edit::Remove { from, to } => {
            let next = done.layout.map(*to);
            let then = next.map_or(String::new(), |f| format!(". {} in the old movie is {} in the new one", r.clock(*to), r.clock(f)));
            return (json!({"from": from, "to": to, "text": format!("{} ({})", times(&[(*from, *to)]), pictures(old, *from, *to))}), json!({"next": next, "text": format!("Removed{then}")}));
        }
        Edit::Move { from, to, .. } => {
            let now = done.layout.stretch(*from, *to);
            return (json!({"from": from, "to": to, "text": times(&[(*from, *to)])}), json!({"parts": now, "text": times(&now)}));
        }
        Edit::AddText { .. } => {
            let now = plays(word(&done.changed[&e.json().to_string()], "id"));
            return (json!({"text": "This is new"}), json!({"parts": now, "text": times(&now)}));
        }
        Edit::Level { from, to, .. } => {
            for id in e.clip_ids() {
                let Some(x) = old.clip(id) else { continue };
                // The middle of what still plays, away from the short slides at the ends. A move of the clip itself counts first.
                let (first, last, by) = ((*from).max(int(x, "at")), (*to).min(end(x)), int(&done.changed[id], "at") - int(x, "at"));
                let heard = done.heard(id, first + by, last + by);
                let before = (first < last).then(|| heard.map_or((first + last) / 2, |h| h.0 - by)).map(|f| (f, loudness(x, f)));
                let later = heard.and_then(|(_, f, now)| Some((f, loudness(new.clip(now)?, f))));
                let none = if before.is_some() { "Removed" } else { "Does not play there" };
                for (at, lines, clips) in [(before, &mut lines.0, &mut a), (later, &mut lines.1, &mut b)] {
                    lines.push(at.map_or(none.into(), |(f, db)| format!("{db} dB at {}", r.clock(f))));
                    clips.insert(id.into(), at.map_or(Value::Null, |(f, db)| json!({"frame": f, "db": db})));
                }
            }
        }
        e => {
            for id in e.clip_ids() {
                let (Some(x), y) = (old.clip(id), new.clip(id)) else { continue };
                let show = |c: &Clip, at: &[(i64, i64)]| match e {
                    Edit::Text { .. } => format!("\u{201c}{}\u{201d}", shown(word(c, "text"))),
                    Edit::Color { field, .. } => format!("{field} {}", c.get("grade").and_then(|g| g[field].as_f64()).unwrap_or(0.)),
                    Edit::Replace { .. } => shown(old.asset(word(c, "asset"))["name"].as_str().unwrap_or("")),
                    _ => times(at),
                };
                lines.0.push(show(x, &[(int(x, "at"), end(x))]));
                lines.1.push(y.map_or("Removed".into(), |y| show(y, &plays(id))));
                // Only the fields that differ, so the report never claims more than what happened.
                let keys: BTreeSet<&String> = x.keys().chain(y.into_iter().flat_map(|y| y.keys())).collect();
                let differ: Vec<&String> = keys.into_iter().filter(|k| x.get(*k) != y.and_then(|y| y.get(*k))).collect();
                let take = |c: Option<&Clip>| c.map_or(Value::Null, |c| differ.iter().map(|k| ((*k).clone(), c.get(*k).cloned().unwrap_or(Value::Null))).collect::<Map<_, _>>().into());
                a.insert(id.into(), take(Some(x)));
                b.insert(id.into(), take(y));
            }
            lines.0.dedup();
            lines.1.dedup();
        }
    }
    (json!({"clips": a, "text": few(lines.0.into_iter())}), json!({"clips": b, "text": few(lines.1.into_iter())}))
}

fn plain(report: &[Value], waiting: &[Value], open: &[Value], all: &[Item], warnings: &[String], lengths: &(String, String)) -> String {
    let s = |v: &Value| shown(v.as_str().unwrap_or(""));
    let list = |v: &Value, indent: &str| v.as_array().into_iter().flatten().map(|w| format!("{indent}Warning: {}\n", s(w))).collect::<String>();
    let text: HashMap<u64, &str> = all.iter().map(|i| (i.note as u64, i.text.as_str())).collect();
    let quote = |n: u64| {
        let said = shown(text.get(&n).unwrap_or(&""));
        format!("{}{}", said.chars().take(120).collect::<String>(), if said.chars().count() > 120 { "\u{2026}" } else { "" })
    };
    let mut out = format!("Change report\n{METHOD}\nLength before: {}\nLength after: {}\nApproved: {}\n{}", lengths.0, lengths.1, report.len(), list(&json!(warnings), ""));
    for r in report {
        out += &format!("\nNote {}: {}\n", s(&r["id"]), s(&r["change"]));
        let who = s(&r["author"]);
        out += &format!("  Original note{}: {}\n", if who.is_empty() { String::new() } else { format!(" from {who}") }, s(&r["original_note"]));
        out += &format!("  Before: {}\n  After: {}\n", s(&r["before"]["text"]), s(&r["after"]["text"]));
        out += &format!("  What it does: {}\n", s(&r["goes"]));
        out += &list(&r["warnings"], "  ");
        if let Some(first) = r["same_as"].as_str() {
            out += &format!("  The same request as note {first}, so it was made once\n");
        }
    }
    if !waiting.is_empty() {
        out += "\nWaiting for its own yes\n";
        for w in waiting {
            out += &format!("  Note {}: {}\n    Time: {}\n    What it does: {}\n", s(&w["id"]), s(&w["change"]), s(&w["check"]["time"]), s(&w["check"]["goes"]));
            if w["was_approved"] == true {
                out += "    It was approved before, and it is out of the movie until it gets a new yes\n";
            }
            if let Some(why) = w["why"].as_str() {
                out += &format!("    It does not go with note {}: {}\n", s(&w["conflicts_with"]), shown(why));
            }
            out += &list(&w["check"]["warnings"], "    ");
            out += &format!("    The note says: {}\n", quote(w["note"].as_u64().unwrap_or(0)));
            for n in w["check"]["notes"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                out += &format!("    Look at note {n}: {}\n", quote(n));
            }
            for line in w["check"]["unread_lines"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                out += &format!("    Look at line {line}, which was not read as a note\n");
            }
            if let Some(more) = w["check"]["more"].as_u64().filter(|n| *n > 0) {
                out += &format!("    And {more} more notes\n");
            }
        }
    }
    let waits: HashSet<&str> = waiting.iter().filter_map(|w| w["id"].as_str()).collect();
    let rest: Vec<&Value> = open.iter().filter(|o| !waits.contains(o["id"].as_str().unwrap_or(""))).collect();
    if !rest.is_empty() {
        out += "\nNo change was made for these\n";
        for o in rest {
            out += &format!("  Note {}: {}\n    {}\n", s(&o["id"]), quote(o["note"].as_u64().unwrap_or(0)), s(&o["why"]));
        }
    }
    out
}

/// A table for a spreadsheet. A cell never starts as a formula.
fn table(report: &[Value]) -> String {
    let cell = |v: &Value| {
        let text = shown(v.as_str().unwrap_or(""));
        let safe = if text.starts_with(['=', '+', '-', '@']) { format!("'{text}") } else { text };
        format!("\"{}\"", safe.replace('"', "\"\""))
    };
    let mut out = String::from("\u{feff}Note,Author,Original note,Change,Before,After\r\n");
    for r in report {
        let row = [&r["id"], &r["author"], &r["original_note"], &r["change"], &r["before"]["text"], &r["after"]["text"]].map(cell);
        out += &(row.join(",") + "\r\n");
    }
    out
}
