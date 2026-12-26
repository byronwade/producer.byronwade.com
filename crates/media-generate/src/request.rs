//! From a shot to a request, always in the same order and always the same words.
//! Also what each version was made from, and so whether it is still up to date.
use crate::{story::{folder, private, rate, Open}, util::*};
use serde_json::{json, Map, Value};
use std::{collections::BTreeSet, fs};

/// One picture the request could send, with who it belongs to.
struct Picture<'a> {
    owner: &'a Value,
    role: &'static str,
    value: &'a Value,
}

/// Where a first or last frame comes from.
enum Frame {
    None,
    Waiting { shot: String, message: String },
    Ready { path: String, sha256: String, people: Value, subjects: Value, input: String },
}

/// The bible entries one shot uses.
struct Used<'a> {
    cast: Vec<(&'a Value, Vec<&'a Value>)>,
    place: Option<&'a Value>,
    props: Vec<&'a Value>,
}

fn used<'a>(open: &'a Open, scene: &'a Value, shot: &'a Value) -> Used<'a> {
    let get = |id: &Value| id.as_str().and_then(|i| open.entry(i));
    let cast = list(shot, "cast").iter().filter_map(|m| {
        let who = get(&m["character"])?;
        let wears = if m["wears"].is_null() { list(who, "wears") } else { list(m, "wears") };
        Some((who, wears.iter().filter_map(get).collect()))
    });
    Used {
        cast: cast.collect(),
        place: get(if shot["place"].is_null() { &scene["place"] } else { &shot["place"] }),
        props: list(shot, "props").iter().filter_map(get).collect(),
    }
}

fn subject(who: &Value) -> Result<&str> {
    who["person"]["subject"].as_str().filter(|s| !s.trim().is_empty())
        .ok_or_else(|| problem("person", format!("{} is a real person. Say who, so their permission can be checked.", text(who, "name"))))
}

/// Main pictures first, then the rest, both in the order of section 4. A list by hand replaces it,
/// and may name any picture in the bible, also of someone the shot does not list.
fn pictures<'a>(open: &'a Open, shot: &Value, u: &Used<'a>) -> Vec<Picture<'a>> {
    let mut owners: Vec<(&Value, &'static str)> = u.cast.iter().map(|c| (c.0, "character")).collect();
    owners.extend(u.place.map(|p| (p, "place")));
    owners.extend(u.cast.iter().flat_map(|c| c.1.iter().map(|w| (*w, "wardrobe"))));
    owners.extend(u.props.iter().map(|p| (*p, "prop")));
    owners.push((&open.story["style"], "style"));
    if shot["use_references"].is_array() {
        owners.extend(list(&open.story, "bible").iter().map(|b| (b, match text(b, "kind") {
            "place" => "place",
            "wardrobe" => "wardrobe",
            "prop" => "prop",
            _ => "character",
        })));
    }
    let mut seen = BTreeSet::new();
    owners.retain(|o| seen.insert(text(o.0, "id")));
    let of = |main: bool| {
        owners.iter().flat_map(move |(owner, role)| {
            let refs = list(owner, "references");
            let first = refs.iter().position(|r| r["main"] == true).unwrap_or(0);
            refs.iter().enumerate().filter(move |(i, _)| (*i == first) == main).map(move |(_, value)| Picture { owner, role, value })
        })
    };
    let all: Vec<Picture> = of(true).chain(of(false)).collect();
    match shot["use_references"].as_array() {
        None => all,
        Some(ids) => ids.iter().filter_map(|id| all.iter().find(|p| p.value["id"] == *id)).map(|p| Picture { ..*p }).collect(),
    }
}

/// `files/<hash>.<ext>` carries the hash of its own bytes.
fn file_hash(file: &str) -> &str {
    file.trim_start_matches("files/").split('.').next().unwrap_or("")
}

fn absolute(open: &Open, file: &str) -> String {
    open.root.join(file).to_string_lossy().replace('\\', "/")
}

fn frame(open: &Open, shot: &Value, end: &str) -> Frame {
    let f = &shot[end];
    let label = |id: &str| crate::story::shots(&open.story).find(|x| x.1["id"] == id).map_or(id.to_owned(), |x| text(x.1, "number").to_owned());
    let wait = |id: &str, message: String| Frame::Waiting { shot: id.into(), message };
    let of = |id: &str, which: &str| {
        let Some(v) = open.versions.get(id) else {
            return wait(text(f, "shot"), format!("The version this shot's {end} frame comes from is missing. Choose it again."));
        };
        let path = open.root.join("versions").join(id).join(format!("{which}.png"));
        match hash_file(&path) {
            Ok(sha256) => Frame::Ready {
                path: path.to_string_lossy().replace('\\', "/"), sha256, people: v["people"].clone(), subjects: v["subjects"].clone(),
                input: if which == "last" { id.into() } else { format!("{id}:{which}") },
            },
            Err(_) => wait(text(v, "shot"), format!("The {which} frame of {id} is missing.")),
        }
    };
    match f["from"].as_str() {
        Some("file") => Frame::Ready {
            path: absolute(open, text(f, "file")), sha256: file_hash(text(f, "file")).into(), people: f["people"].clone(),
            subjects: f["subjects"].clone(), input: hash_text(text(f, "file")),
        },
        Some("version") => of(text(f, "version"), text(f, "frame")),
        Some("previous") => {
            let all: Vec<&Value> = crate::story::shots(&open.story).map(|x| x.1).collect();
            let at = all.iter().position(|x| x["id"] == shot["id"]).unwrap_or(0);
            if at == 0 {
                return wait(text(shot, "id"), "This is the first shot, so there is no shot before it to continue from.".into());
            }
            let before = all[at - 1];
            match before["chosen"].as_str() {
                Some(id) => of(id, "last"),
                None => wait(text(before, "id"), format!("Shot {} needs a chosen version first, because this shot continues from it.", label(text(before, "id")))),
            }
        }
        _ => Frame::None,
    }
}

fn described(v: &Value) -> Value {
    json!({"name": v["name"], "description": v["description"],
        "traits": list(v, "traits").iter().map(|t| json!({"id": t["id"], "text": t["text"]})).collect::<Vec<_>>()})
}

/// What each source gives this shot. Its hash goes in `inputs`.
fn contributions(open: &Open, scene: &Value, shot: &Value) -> Map<String, Value> {
    let u = used(open, scene, shot);
    let sent = pictures(open, shot, &u);
    let give = |owner: &Value| {
        let mut v = described(owner);
        let mine = sent.iter().filter(|p| p.owner["id"] == owner["id"]);
        v["pictures"] = mine.map(|p| json!([p.value["id"], p.value["file"], p.value["people"], p.value["subjects"]])).collect();
        v
    };
    let mut out = Map::new();
    let style = &open.story["style"];
    let mut s = give(style);
    s["realistic"] = json!(style["realistic"] == true);
    out.insert("style".into(), s);
    for owner in u.cast.iter().flat_map(|c| std::iter::once(&c.0).chain(&c.1)).chain(&u.place).chain(&u.props) {
        let mut v = give(owner);
        if owner["person"]["real"] == true {
            v["person"] = owner["person"].clone();
        }
        out.insert(text(owner, "id").into(), v);
    }
    // Only the picture of these is used, so a change to their words does not matter here.
    for owner in sent.iter().map(|p| p.owner) {
        if !out.contains_key(text(owner, "id")) {
            let mut v = json!({"name": owner["name"], "pictures": give(owner)["pictures"]});
            if owner["person"]["real"] == true {
                v["person"] = owner["person"].clone();
            }
            out.insert(text(owner, "id").into(), v);
        }
    }
    let mut own = json!({"time": scene["time"]});
    for key in ["framing", "movement", "description", "dialogue", "sound", "avoid", "edits"] {
        // An empty value and a missing one say the same thing.
        let v = &shot[key];
        let empty = v.is_null() || *v == json!("") || *v == json!({}) || *v == json!([]);
        own[key] = if empty { Value::Null } else { v.clone() };
    }
    out.insert("shot".into(), own);
    for (key, end) in [("first_frame", "start"), ("last_frame", "end")] {
        match frame(open, shot, end) {
            Frame::Ready { input, .. } => out.insert(key.into(), json!(input)),
            Frame::Waiting { .. } => out.insert(key.into(), json!("")),
            Frame::None => None,
        };
    }
    out
}

/// Frames keep a version ID or file hash as it is. Everything else is hashed.
fn hashes(from: &Map<String, Value>) -> Value {
    object(from.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| json!(hash(v)), |s| json!(s)))))
}

/// Remember what each hash stood for, so a later change can be described.
fn remember(open: &Open, from: &Map<String, Value>) -> Result<()> {
    let dir = private(&open.root)?.join("inputs");
    for v in from.values().filter(|v| v.is_object()) {
        let file = dir.join(format!("{}.json", hash(v)));
        if !file.exists() {
            fs::write(&file, v.to_string()).map_err(io("Cannot write in the story folder"))?;
        }
    }
    Ok(())
}

/// Why a version no longer matches its shot, one sentence for each reason.
fn changes(open: &Open, was: &Value, now: &Map<String, Value>) -> Vec<String> {
    let was = was.as_object().cloned().unwrap_or_default();
    // Nobody recorded what a chosen file or a finished render was made from.
    if was.is_empty() {
        return vec![];
    }
    let name = |id: &str| match id {
        "style" => "The style".into(),
        "shot" => "This shot".into(),
        "first_frame" => "The first frame".into(),
        "last_frame" => "The last frame".into(),
        _ => open.entry(id).map_or_else(|| id.to_owned(), |b| text(b, "name").to_owned()),
    };
    let current = hashes(now);
    let mut out = Vec::new();
    for id in was.keys().filter(|k| !now.contains_key(*k)) {
        out.push(format!("{} is no longer used in this shot.", name(id)));
    }
    for (id, v) in now {
        let Some(old) = was.get(id) else {
            out.push(format!("{} was added after this was made.", name(id)));
            continue;
        };
        if *old == current[id] {
            continue;
        }
        if !v.is_object() {
            out.push(format!("{} changed after this was made.", name(id)));
            continue;
        }
        let file = open.root.join(".studio/inputs").join(format!("{}.json", old.as_str().filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or("none")));
        let before = read_json(&file, 16 << 20).unwrap_or_default();
        let parts = if before.is_object() { differences(&before, v) } else { vec![] };
        if parts.is_empty() {
            out.push(format!("{} changed after this was made.", name(id)));
        } else if id == "shot" {
            out.extend(parts.iter().map(|p| format!("The {p} changed after this was made.")));
        } else {
            out.extend(parts.iter().map(|p| format!("{}'s {p} changed after this was made.", name(id))));
        }
    }
    out
}

fn differences(old: &Value, new: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (key, now) in new.as_object().into_iter().flatten() {
        let was = &old[key];
        if was == now {
            continue;
        }
        if key != "traits" {
            out.push(match key.as_str() { "edits" => "edited text", "avoid" => "text to avoid", "time" => "time of day", k => k }.to_string());
            continue;
        }
        let find = |l: &Value, id: &Value| l.as_array().into_iter().flatten().find(|t| t["id"] == *id).cloned();
        let ids: BTreeSet<&str> = [was, now].iter().flat_map(|l| l.as_array().into_iter().flatten()).filter_map(|t| t["id"].as_str()).collect();
        let changed: Vec<_> = ids.iter().filter(|id| find(was, &json!(id)) != find(now, &json!(id))).map(|id| id.replace('-', " ")).collect();
        out.extend(if changed.is_empty() { vec!["traits".into()] } else { changed });
    }
    out
}

/// A file's hash, remembered with its size and time so opening a story does not read every clip.
fn unchanged(path: &std::path::Path, want: &str, seen: &mut Value) -> bool {
    let Some(m) = fs::metadata(path).ok().filter(|m| m.is_file()) else { return false };
    let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_micros() as u64);
    let key = path.to_string_lossy().into_owned();
    let now = json!([m.len(), time]);
    if seen[&key][0] != now {
        let Ok(sha) = hash_file(path) else { return false };
        seen[&key] = json!([now, sha]);
    }
    seen[&key][1] == want
}

pub fn version_file(open: &Open, v: &Value) -> std::path::PathBuf {
    match v["path"].as_str() {
        Some(p) => p.into(),
        None => open.root.join("versions").join(text(v, "id")).join(text(v, "file")),
    }
}

/// The versions whose media a version plays: its own, and those it extends.
pub fn segments<'a>(open: &'a Open, v: &'a Value) -> impl Iterator<Item = (Option<&'a Value>, &'a Value)> + 'a {
    list(v, "segments").iter().map(|s| (s["version"].as_str().and_then(|i| open.versions.get(i)), s))
}

pub fn length(v: &Value) -> f64 {
    list(v, "segments").iter().map(|s| s["out"].as_f64().unwrap_or(0.) - s["in"].as_f64().unwrap_or(0.)).sum()
}

pub fn status(open: &Open) -> Result<Value> {
    let cache = private(&open.root)?.join("seen.json");
    let mut seen = read_json(&cache, 64 << 20).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let before = seen.clone();
    let mut out = Map::new();
    for (scene, shot) in crate::story::shots(&open.story) {
        let from = contributions(open, scene, shot);
        let entry = |state: &str, reasons: Vec<String>, short: bool| json!({"state": state, "reasons": reasons, "too_short": short});
        let v = match open.chosen(shot) {
            Some(v) => v,
            None if shot["chosen"].is_string() => {
                out.insert(text(shot, "id").into(), entry("missing_file", vec!["The chosen version is missing or damaged.".into()], false));
                continue;
            }
            None => {
                let waiting = [frame(open, shot, "start"), frame(open, shot, "end")].into_iter().find_map(|f| match f {
                    Frame::Waiting { message, .. } => Some(message),
                    _ => None,
                });
                let made = open.versions.values().any(|v| v["shot"] == shot["id"]);
                let e = match waiting {
                    Some(why) => entry("waiting", vec![why], false),
                    None => entry("empty", if made { vec!["No version is chosen.".into()] } else { vec![] }, false),
                };
                out.insert(text(shot, "id").into(), e);
                continue;
            }
        };
        let missing = segments(open, v).any(|(part, _)| part.is_none_or(|p| !unchanged(&version_file(open, p), text(p, "sha256"), &mut seen)));
        let short = v["media"]["type"] == "video" && length(v) + 0.5 / rate(text(&open.story, "rate")) < shot["seconds"].as_f64().unwrap_or(0.);
        let kept = shot["kept"]["version"] == v["id"] && shot["kept"]["inputs"] == hashes(&from);
        let reasons = if missing {
            vec![if v["path"].is_string() { "The original file moved or changed.".into() } else { "The file of this version is missing or changed.".to_string() }]
        } else if kept {
            vec![]
        } else {
            changes(open, &v["inputs"], &from)
        };
        let state = if missing { "missing_file" } else if reasons.is_empty() { "ready" } else { "stale" };
        out.insert(text(shot, "id").into(), entry(state, reasons, short));
    }
    if seen != before {
        write_atomic(&cache, seen.to_string().as_bytes())?;
    }
    Ok(Value::Object(out))
}

/// "long yellow coat. brass clasps."
fn details(v: &Value) -> String {
    let mut all = vec![sentence(text(v, "description"))];
    all.extend(list(v, "traits").iter().map(|t| sentence(text(t, "text"))));
    all.retain(|s| !s.is_empty());
    all.join(" ")
}

fn locked(v: &Value) -> impl Iterator<Item = &str> {
    list(v, "traits").iter().filter(|t| t["locked"] == true).map(|t| text(t, "text").trim())
}

fn words(name: &str) -> &'static str {
    match name {
        "wide" => "Wide shot",
        "aerial" => "Aerial shot",
        "full" => "Full shot, head to toe",
        "group" => "Group shot",
        "two_shot" => "Two-shot",
        "medium" => "Medium shot",
        "over_the_shoulder" => "Over-the-shoulder shot",
        "medium_close_up" => "Medium close-up",
        "close_up" => "Close-up",
        "insert" => "Insert, a close view of an object",
        "point_of_view" => "Point-of-view shot",
        "static" => "the camera does not move",
        "pan" => "the camera pans slowly",
        "tilt" => "the camera tilts slowly",
        "push_in" => "the camera pushes in slowly",
        "pull_out" => "the camera pulls out slowly",
        "tracking" => "the camera tracks alongside",
        "handheld" => "handheld camera",
        "crane" => "the camera rises on a crane",
        _ => "",
    }
}

fn parts<'a>(open: &'a Open, scene: &Value, shot: &Value, sent: &[Picture], u: &Used<'a>, action: Option<&str>) -> Vec<Value> {
    let marks = |v: &Value| sent.iter().filter(|p| p.owner["id"] == v["id"]).map(|p| format!(" [[{}]]", text(p.value, "id"))).collect::<String>();
    let named = |v: &Value| match details(v).as_str() {
        "" => format!("{}{}.", text(v, "name"), marks(v)),
        all => format!("{}{}: {all}", text(v, "name"), marks(v)),
    };
    let mut out: Vec<(String, String, String, String, Vec<&'a str>)> = Vec::new();
    let mut add = |id: String, source: &str, label: &str, auto: String, locked: Vec<&'a str>| {
        if !auto.trim().is_empty() {
            out.push((id, source.into(), label.into(), auto, locked));
        }
    };
    let style = &open.story["style"];
    let look = marks(style);
    let look = if look.is_empty() { look } else { format!(" Match the look of{look}.") };
    add("style".into(), "style", "Style", format!("{}{look}", details(style)).trim().into(), locked(style).collect());
    if let Some(p) = u.place {
        let time = scene["time"].as_str().filter(|t| !t.trim().is_empty()).map(|t| format!(" Time: {}", sentence(t))).unwrap_or_default();
        let traits = locked(p).collect();
        add("place".into(), text(p, "id"), "Place", named(p) + &time, traits);
    }
    for (who, wears) in &u.cast {
        let mut auto = named(who);
        for w in wears {
            auto += &format!(" Wears {}", named(w));
        }
        let traits = locked(who).chain(wears.iter().flat_map(|w| locked(w))).collect();
        add(format!("character-{}", text(who, "id")), text(who, "id"), text(who, "name"), auto, traits);
    }
    for p in &u.props {
        let traits = locked(p).collect();
        add(format!("prop-{}", text(p, "id")), text(p, "id"), text(p, "name"), named(p), traits);
    }
    let camera: Vec<&str> = [words(text(shot, "framing")), words(text(shot, "movement"))].into_iter().filter(|w| !w.is_empty()).collect();
    add("camera".into(), "shot", "Camera", sentence(&camera.join(", ")), vec![]);
    add("action".into(), "shot", "Action", sentence(action.unwrap_or(text(shot, "description"))), vec![]);
    let lines = list(shot, "dialogue").iter().filter(|d| !text(d, "text").trim().is_empty()).map(|d| {
        let who = d["character"].as_str().and_then(|i| open.entry(i)).map_or("", |b| text(b, "name"));
        let how = Some(text(d, "delivery").trim()).filter(|t| !t.is_empty()).map(|t| format!(", {t}")).unwrap_or_default();
        format!("{who} says{how}: \"{}\"", text(d, "text").trim())
    });
    // An extension carries on after the lines already spoken.
    let lines = if action.is_some() { String::new() } else { lines.collect::<Vec<_>>().join("\n") };
    add("dialogue".into(), "shot", "Dialogue", lines, vec![]);
    let sound = [("Sounds", "effects"), ("Ambience", "ambience"), ("Music", "music")].iter()
        .filter(|(_, k)| !text(&shot["sound"], k).trim().is_empty()).map(|(l, k)| format!("{l}: {}", sentence(text(&shot["sound"], k))));
    add("sound".into(), "shot", "Sound", sound.collect::<Vec<_>>().join(" "), vec![]);

    let finish = |(id, source, label, auto, locked): (String, String, String, String, Vec<&str>)| {
        let edit = if action.is_some() && id == "action" { &Value::Null } else { &shot["edits"][&id] };
        let auto_sha = hash_text(&auto);
        let words = edit["text"].as_str().unwrap_or(&auto).to_owned();
        let missing: Vec<&str> = locked.into_iter().filter(|t| !words.contains(t)).collect();
        json!({"id": id, "source": source, "label": label, "auto": auto, "auto_sha256": auto_sha, "text": words, "edited": edit.is_object(),
            "source_changed": edit.is_object() && edit["auto_sha256"] != auto_sha, "missing_traits": missing})
    };
    out.into_iter().map(finish).collect()
}

/// The nearest usual shape, or the exact one.
fn aspect(story: &Value) -> String {
    let (w, h) = (story["width"].as_u64().unwrap_or(16), story["height"].as_u64().unwrap_or(9));
    let shape = w as f64 / h as f64;
    let usual = [("21:9", 21. / 9.), ("16:9", 16. / 9.), ("9:16", 9. / 16.), ("1:1", 1.), ("4:3", 4. / 3.), ("3:4", 0.75), ("3:2", 1.5), ("2:3", 2. / 3.)];
    if let Some(a) = usual.iter().find(|a| (a.1 / shape - 1.).abs() < 0.025) {
        return a.0.into();
    }
    let (mut a, mut b) = (w, h);
    while b > 0 {
        (a, b) = (b, a % b);
    }
    format!("{}:{}", w / a, h / a)
}

fn build(open: &Open, scene: &Value, shot: &Value, mode: &Value, more: Option<(&Value, f64, &str)>) -> Result<Value> {
    let number = text(shot, "number");
    let makes = match text(shot, "kind") {
        "generated" => "video",
        "still" => "picture",
        kind => return Err(problem("wrong_kind", format!("Shot {number} is {kind}, so there is nothing to generate."))),
    };
    let u = used(open, scene, shot);
    let sent = pictures(open, shot, &u);
    let realistic = open.story["style"]["realistic"] == true;
    let mut people: Vec<Value> = Vec::new();
    let mut need = |subject: &str, speaks: bool, face: bool| {
        let at = people.iter().position(|p| p["subject"] == subject).unwrap_or_else(|| {
            people.push(json!({"subject": subject, "uses": ["likeness"], "speaks": false}));
            people.len() - 1
        });
        people[at]["speaks"] = json!(speaks || people[at]["speaks"] == true);
        if face && !list(&people[at], "uses").contains(&json!("face_change")) {
            people[at]["uses"].as_array_mut().unwrap().push(json!("face_change"));
        }
    };
    for (who, _) in u.cast.iter().filter(|c| c.0["person"]["real"] == true) {
        let speaks = more.is_none() && list(shot, "dialogue").iter().any(|d| d["character"] == who["id"] && !text(d, "text").trim().is_empty());
        need(subject(who)?, speaks, false);
    }
    for p in &sent {
        if p.value["people"].is_null() {
            return Err(problem("person", format!("Say who the picture of {} shows before it can be used.", text(p.owner, "name"))));
        }
        if p.owner["person"]["real"] == true {
            need(subject(p.owner)?, false, false);
        }
        list(p.value, "subjects").iter().filter_map(Value::as_str).for_each(|s| need(s, false, false));
    }
    let (start, end) = match more {
        Some((base, ..)) => {
            let mut from = shot.clone();
            from["start"] = json!({"from": "version", "shot": shot["id"], "version": base["id"], "frame": "last"});
            (frame(open, &from, "start"), Frame::None)
        }
        None => (frame(open, shot, "start"), frame(open, shot, "end")),
    };
    let mut waiting = Value::Null;
    let mut ends = [Value::Null, Value::Null];
    for (slot, (f, which)) in ends.iter_mut().zip([(start, "first"), (end, "last")]) {
        match f {
            Frame::None => {}
            Frame::Waiting { shot, message } => waiting = json!({"for_shot": shot, "message": message}),
            Frame::Ready { path, sha256, people: who, subjects, .. } => {
                if who.is_null() {
                    return Err(problem("person", format!("Say who the {which} frame of shot {number} shows before it can be used.")));
                }
                if who == "real" && realistic {
                    return Err(problem("person", format!("Shot {number} cannot start or end on a real person's picture in a realistic style. Studio does not make realistic video of real people this way.")));
                }
                subjects.as_array().into_iter().flatten().filter_map(Value::as_str).for_each(|s| need(s, false, true));
                *slot = json!({"path": path, "sha256": sha256, "people": who, "subjects": if subjects.is_null() { json!([]) } else { subjects }});
            }
        }
    }
    let mut target = shot["target"].clone();
    if target.is_object() && !mode.is_null() {
        target["mode"] = mode.clone();
    }
    let from = contributions(open, scene, shot);
    remember(open, &from)?;
    let references: Vec<Value> = sent.iter().map(|p| {
        let file = text(p.value, "file");
        json!({"id": p.value["id"], "path": absolute(open, file), "sha256": file_hash(file), "role": p.role, "name": p.owner["name"],
            "people": p.value["people"], "subjects": list(p.value, "subjects")})
    }).collect();
    let [first, last] = ends;
    Ok(json!({
        "format": "logiccut.request/1", "story": open.story["id"], "shot": shot["id"], "revision": open.revision(), "makes": makes,
        "target": target, "parts": parts(open, scene, shot, &sent, &u, more.map(|m| m.2)), "avoid": text(shot, "avoid"),
        "seconds": num(more.map_or_else(|| shot["seconds"].as_f64().unwrap_or(0.), |m| m.1)), "aspect": aspect(&open.story),
        "first_frame": first, "last_frame": last, "extends": more.map(|m| &m.0["id"]), "references": references, "realistic": realistic,
        "people": people, "inputs": more.map_or_else(|| hashes(&from), |m| m.0["inputs"].clone()), "waiting": waiting,
    }))
}

fn shots_of(args: &Value) -> Result<Vec<&str>> {
    let many = args["shots"].as_array().map(|a| a.iter().map(|s| s.as_str().unwrap_or("")).collect::<Vec<_>>());
    match (args["shot"].as_str(), many) {
        (Some(one), None) => Ok(vec![one]),
        (None, Some(many)) if !many.is_empty() => Ok(many),
        _ => bad("Choose one shot, or a list of shots"),
    }
}

pub fn shots(args: &Value) -> Result<Value> {
    let ids = shots_of(args)?;
    if !(args["mode"].is_null() || args["mode"].as_str().is_some_and(is_id)) {
        return bad("Choose the way this model works again");
    }
    let open = Open::read(&folder(args)?)?;
    let one = |id: &&str| open.shot(id).and_then(|(scene, shot)| build(&open, scene, shot, &args["mode"], None));
    Ok(json!({"requests": ids.iter().map(one).collect::<Result<Vec<_>>>()?}))
}

/// Carry on from the last frame of a version, as a new clip.
pub fn extend(args: &Value) -> Result<Value> {
    let seconds = args["seconds"].as_f64().filter(|s| *s > 0. && *s <= 3600.).ok_or("Say how many seconds to add".to_string())?;
    let words = args["text"].as_str().filter(|t| !t.trim().is_empty()).ok_or("Say what happens next".to_string())?;
    let open = Open::read(&folder(args)?)?;
    let (scene, shot) = open.shot(text(args, "shot"))?;
    let base = open.versions.get(text(args, "version")).filter(|v| v["shot"] == shot["id"] && v["media"]["type"] == "video");
    let Some(base) = base else { return Err(problem("no_version", "Choose a finished clip of this shot to extend.")) };
    if shot["kind"] != "generated" {
        return Err(problem("wrong_kind", "Only a generated shot can be extended."));
    }
    Ok(json!({"requests": [build(&open, scene, shot, &Value::Null, Some((base, seconds, words)))?]}))
}
