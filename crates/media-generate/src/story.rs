//! The story file: reading, checking and saving it.
use crate::{media, request, script, util::*};
use media_core::{local_path, media_file};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

pub const FORMAT: &str = "producer.story/1";
/// The text rates in movie-model.js.
pub const RATES: &[&str] = &["24000/1001", "24", "25", "30000/1001", "30", "48", "50", "60000/1001", "60", "100", "120"];
/// The words in media-script/src/shots.rs.
pub const FRAMINGS: &[&str] =
    &["wide", "aerial", "full", "group", "two_shot", "medium", "over_the_shoulder", "medium_close_up", "close_up", "insert", "point_of_view"];
pub const MOVEMENTS: &[&str] = &["static", "pan", "tilt", "push_in", "pull_out", "tracking", "handheld", "crane"];
const LIMIT: u64 = 64 << 20;

/// Fields of format 1. Anything else came from a newer Studio and is kept on save.
const KNOWN: &[&str] = &[
    "format", "id", "revision", "title", "logline", "rate", "width", "height", "script", "style", "bible", "scenes", "name", "realistic",
    "description", "traits", "references", "text", "locked", "kind", "person", "real", "subject", "wears", "file", "people", "subjects", "main",
    "number", "heading", "summary", "place", "time", "shots", "seconds", "framing", "movement", "covers", "cast", "character", "props", "dialogue",
    "delivery", "sound", "effects", "ambience", "music", "avoid", "start", "end", "from", "shot", "version", "frame", "target", "connection", "model",
    "mode", "size", "seed", "options", "edits", "auto_sha256", "use_references", "source", "library", "path", "in", "out", "move", "chosen", "kept",
    "inputs", "notes",
];

/// One story on disk, as last read.
pub struct Open {
    pub root: PathBuf,
    pub story: Value,
    pub versions: BTreeMap<String, Value>,
}

pub fn folder(args: &Value) -> Result<PathBuf> {
    Ok(local_path(&args["folder"])?)
}

pub fn rate(text: &str) -> f64 {
    let (a, b) = text.split_once('/').unwrap_or((text, "1"));
    a.parse::<f64>().unwrap_or(0.) / b.parse::<f64>().unwrap_or(1.)
}

/// Every shot with its scene, in story order.
pub fn shots(story: &Value) -> impl Iterator<Item = (&Value, &Value)> {
    list(story, "scenes").iter().flat_map(|s| list(s, "shots").iter().map(move |x| (s, x)))
}

pub fn shot_mut<'a>(story: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    let scenes = story["scenes"].as_array_mut()?;
    scenes.iter_mut().filter_map(|s| s["shots"].as_array_mut()).flatten().find(|x| x["id"] == id)
}

impl Open {
    pub fn read(root: &Path) -> Result<Open> {
        let file = root.join("story.json");
        if !file.is_file() {
            return Err(problem("no_story", "There is no story in this folder."));
        }
        let story = read_json(&file, LIMIT)?;
        if story["format"] != FORMAT {
            return Err(problem("newer_format", "This story was made by a different version of Studio and cannot be opened here."));
        }
        check(&story)?;
        Ok(Open { root: root.into(), story, versions: read_versions(root) })
    }

    pub fn shot(&self, id: &str) -> Result<(&Value, &Value)> {
        shots(&self.story).find(|x| x.1["id"] == id).ok_or_else(|| problem("no_shot", format!("There is no shot \"{id}\" in this story.")))
    }

    pub fn entry(&self, id: &str) -> Option<&Value> {
        if id == "style" {
            return Some(&self.story["style"]);
        }
        list(&self.story, "bible").iter().find(|b| b["id"] == id)
    }

    pub fn chosen(&self, shot: &Value) -> Option<&Value> {
        self.versions.get(shot["chosen"].as_str()?)
    }

    pub fn revision(&self) -> u64 {
        self.story["revision"].as_u64().unwrap_or(0)
    }

    /// The caller holds the story lock.
    pub fn write(&mut self) -> Result<()> {
        self.story["revision"] = json!(self.revision() + 1);
        write_atomic(&self.root.join("story.json"), format!("{:#}\n", self.story).as_bytes())
    }
}

/// Studio's own records: locks, seen file hashes and what each input hash stood for.
pub fn private(root: &Path) -> Result<PathBuf> {
    let dir = root.join(".studio");
    fs::create_dir_all(dir.join("inputs")).map_err(io("Cannot write in the story folder"))?;
    Ok(dir)
}

pub fn story_lock(root: &Path) -> Result<Lock> {
    if !root.join("story.json").is_file() {
        return Err(problem("no_story", "There is no story in this folder."));
    }
    lock(&private(root)?.join("story.lock"))
}

fn read_versions(root: &Path) -> BTreeMap<String, Value> {
    let Ok(dir) = fs::read_dir(root.join("versions")) else { return BTreeMap::new() };
    dir.flatten()
        .filter_map(|d| {
            let id = d.file_name().into_string().ok().filter(|n| is_id(n))?;
            let mut v = read_json(&d.path().join("version.json"), LIMIT).ok().filter(Value::is_object)?;
            keep_inside(&d.path(), &mut v);
            (v["id"] == id.as_str()).then_some((id, v))
        })
        .collect()
}

/// A story folder can come from someone else. Forget a file that `version-add` could not have
/// written, so the version shows as missing and nothing outside the story is ever opened for it.
fn keep_inside(dir: &Path, v: &mut Value) {
    let plain = v["file"].as_str().is_some_and(|f| {
        f.split_once('.').is_some_and(|(name, ext)| matches!(name, "clip" | "picture") && !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
            && !fs::symlink_metadata(dir.join(f)).is_ok_and(|m| m.is_symlink())
    });
    // Only filmed footage stays where the person keeps it.
    let linked = v["kind"] == "filmed" && local_path(&v["path"]).is_ok();
    if !plain {
        v["file"] = Value::Null;
    }
    if !linked {
        v["path"] = Value::Null;
    }
}

/// Versions in story order, then by number. Versions of removed shots come last.
fn in_order(open: &Open) -> Vec<&Value> {
    let place: HashMap<&str, usize> = shots(&open.story).enumerate().map(|(i, x)| (text(x.1, "id"), i)).collect();
    let mut all: Vec<&Value> = open.versions.values().collect();
    all.sort_by_key(|v| (place.get(text(v, "shot")).copied().unwrap_or(usize::MAX), text(v, "shot").to_owned(), v["number"].as_u64()));
    all
}

fn view(open: &Open) -> Result<Value> {
    Ok(json!({"story": open.story, "versions": in_order(open), "status": request::status(open)?}))
}

pub fn create(args: &Value) -> Result<Value> {
    let root = folder(args)?;
    if root.exists() && fs::read_dir(&root).map_err(io("Cannot open this folder"))?.next().is_some() {
        return Err(problem("not_empty", "Choose a new or empty folder for the story."));
    }
    let title = args["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or("Give the story a title".to_string())?;
    let mut story = json!({
        "format": FORMAT, "id": slug(title, "story", &HashSet::new()), "revision": 1, "title": title, "logline": "",
        "rate": args["rate"], "width": args["width"], "height": args["height"], "script": null,
        "style": {"id": "style", "name": "", "realistic": false, "description": "", "traits": [], "references": []},
        "bible": [], "scenes": [],
    });
    if !args["shots"].is_null() {
        script::merge(&mut story, &args["shots"])?;
    }
    check(&story)?;
    fs::create_dir_all(&root).map_err(io("Cannot create the story folder"))?;
    let _held = lock(&private(&root)?.join("story.lock"))?;
    if root.join("story.json").exists() {
        return Err(problem("not_empty", "Choose a new or empty folder for the story."));
    }
    write_atomic(&root.join("story.json"), format!("{story:#}\n").as_bytes())?;
    Ok(json!({"story": story}))
}

pub fn open(args: &Value) -> Result<Value> {
    view(&Open::read(&folder(args)?)?)
}

/// Fail unless nobody else has saved since the caller last read the story.
pub fn same_revision(open: &Open, args: &Value) -> Result<()> {
    let Some(base) = args["base_revision"].as_u64() else { return bad("base_revision must be a whole number") };
    if base != open.revision() {
        return Err(problem("changed_elsewhere", "This story changed somewhere else. Open it again before saving.")
            .with(json!({"revision": open.revision()})));
    }
    Ok(())
}

pub fn save(args: &Value) -> Result<Value> {
    let root = folder(args)?;
    let mut new = args["story"].clone();
    if new["format"] != FORMAT {
        return Err(problem("newer_format", "This story format is not supported."));
    }
    check(&new)?;
    let _held = story_lock(&root)?;
    let mut open = Open::read(&root)?;
    same_revision(&open, args)?;
    if new["id"] != open.story["id"] {
        return bad("This is a different story. Open its own folder to save it.");
    }
    carry(&open.story, &mut new);
    new["revision"] = open.story["revision"].clone();
    for (_, shot) in shots(&new) {
        let known = |id: &Value, owner: &str| id.as_str().and_then(|i| open.versions.get(i)).is_some_and(|v| v["shot"] == owner);
        let number = text(shot, "number");
        if !shot["chosen"].is_null() && !known(&shot["chosen"], text(shot, "id")) {
            return bad(format!("Shot {number} chooses a version that does not exist"));
        }
        for end in ["start", "end"] {
            if shot[end]["from"] == "version" && !known(&shot[end]["version"], text(&shot[end], "shot")) {
                return bad(format!("Shot {number} uses a frame from a version that does not exist"));
            }
        }
    }
    let files = list(&new["style"], "references").iter().chain(list(&new, "bible").iter().flat_map(|b| list(b, "references")));
    for file in files.map(|r| text(r, "file")).chain(shots(&new).flat_map(|x| [text(&x.1["start"], "file"), text(&x.1["end"], "file")])) {
        if !file.is_empty() && !root.join(file).is_file() {
            return bad("A picture is missing from the story folder. Add it again.").map_err(|p| p.with(json!({"file": file})));
        }
    }
    open.story = new;
    open.write()?;
    Ok(json!({"revision": open.revision(), "status": request::status(&open)?}))
}

/// Keep fields this version does not know, matching list items by ID.
fn carry(old: &Value, new: &mut Value) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, was) in old {
                match new.get_mut(key) {
                    // The keys inside these are data, not fields.
                    Some(_) if matches!(key.as_str(), "options" | "edits" | "inputs" | "script") => {}
                    Some(now) => carry(was, now),
                    None if !KNOWN.contains(&key.as_str()) => {
                        new.insert(key.clone(), was.clone());
                    }
                    None => {}
                }
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            let by_id: HashMap<&str, &Value> = old.iter().filter_map(|v| Some((v["id"].as_str()?, v))).collect();
            for now in new {
                if let Some(was) = now["id"].as_str().and_then(|i| by_id.get(i)) {
                    carry(was, now);
                }
            }
        }
        _ => {}
    }
}

pub fn reference_add(args: &Value) -> Result<Value> {
    let root = folder(args)?;
    if !root.join("story.json").is_file() {
        return Err(problem("no_story", "There is no story in this folder."));
    }
    let from = media_file(&args["file"])?;
    people(&args["people"], &args["subjects"], "This picture")?;
    if args["people"].is_null() {
        return Err(problem("person", "Say whether this picture shows no one, an invented person or a real person."));
    }
    if fs::metadata(&from).map_err(io("Cannot read this picture"))?.len() > 200 << 20 {
        return bad("Choose a picture under 200 MB.");
    }
    let picture = media::inspect(&from)?;
    if picture.kind != "picture" {
        return bad("Choose a PNG, JPEG or WebP picture.");
    }
    fs::create_dir_all(root.join("files")).map_err(io("Cannot write in the story folder"))?;
    let _held = story_lock(&root)?;
    let part = root.join("files/.new");
    let mut f = fs::File::create(&part).map_err(io("Cannot copy this picture"))?;
    let (sha, _) = copy_hashed(&from, &mut f).and_then(|r| f.sync_all().map(|_| r)).map_err(io("Cannot copy this picture"))?;
    drop(f);
    let file = format!("files/{sha}.{}", picture.extension);
    if root.join(&file).exists() {
        let _ = fs::remove_file(&part);
    } else {
        fs::rename(&part, root.join(&file)).map_err(io("Cannot copy this picture"))?;
    }
    Ok(json!({"file": file, "sha256": sha, "width": picture.width, "height": picture.height}))
}

/// An ID made from a name, different from every ID in `taken`.
pub fn slug(name: &str, fallback: &str, taken: &HashSet<String>) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c)
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-')
        }
    }
    s.truncate(48);
    let s = s.trim_end_matches('-');
    let s = if s.is_empty() || matches!(s, "style" | "shot") { format!("{s}{}{fallback}", if s.is_empty() { "" } else { "-" }) } else { s.into() };
    (1..).map(|n| if n == 1 { s.clone() } else { format!("{s}-{n}") }).find(|id| !taken.contains(id)).unwrap()
}

/// Who a picture or clip shows. `null` means nobody has answered yet.
pub fn people(who: &Value, subjects: &Value, what: &str) -> Result<()> {
    let names = match subjects {
        Value::Null => 0,
        Value::Array(a) if a.iter().all(|s| s.as_str().is_some_and(|s| !s.trim().is_empty())) => a.len(),
        _ => return bad(format!("{what}: subjects must be a list of names")),
    };
    match who.as_str() {
        Some("real") if names == 0 => Err(problem("person", format!("{what} shows a real person. Say who it is."))),
        Some("none" | "invented") | None if names > 0 => bad(format!("{what} names a real person but is not marked as real")),
        Some("none" | "invented" | "real") => Ok(()),
        None if who.is_null() => Ok(()),
        _ => bad(format!("{what}: people must be none, invented or real")),
    }
}

/// A path that `reference-add` could have made, so a story cannot point outside its folder.
fn story_file(s: &str) -> bool {
    s.strip_prefix("files/").and_then(|n| n.split_once('.')).is_some_and(|(name, ext)| {
        (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(ext, "png" | "jpg" | "webp")
    })
}

struct Checker<'a> {
    ids: HashSet<&'a str>,
    kinds: HashMap<&'a str, &'a str>,
    references: HashSet<&'a str>,
}

/// Everything later code relies on, checked once with messages a person can act on.
pub fn check(story: &Value) -> Result<()> {
    if story["format"] != FORMAT || !story.is_object() {
        return Err(problem("newer_format", "This story format is not supported."));
    }
    let title = story["title"].as_str().filter(|t| !t.trim().is_empty()).ok_or("Give the story a title".to_string())?;
    if title.len() > 1000 || !story["id"].as_str().is_some_and(is_id) || story["revision"].as_u64().is_none() {
        return bad("The story needs a valid ID, title and revision");
    }
    if !story["rate"].as_str().is_some_and(|r| RATES.contains(&r)) {
        return bad(format!("Choose a frame rate: {}", RATES.join(", ")));
    }
    for side in ["width", "height"] {
        if !story[side].as_u64().is_some_and(|n| (16..=8192).contains(&n) && n % 2 == 0) {
            return bad("Width and height must be even numbers from 16 to 8192");
        }
    }
    texts(story, &["logline"], "The story")?;
    if !story["style"].is_object() || story["style"]["id"] != "style" {
        return bad("The story needs a style with the ID \"style\"");
    }
    flag(&story["style"], "realistic", "The style")?;
    let mut c = Checker { ids: HashSet::from(["style", "shot"]), kinds: HashMap::new(), references: HashSet::new() };
    c.described(&story["style"], "The style")?;
    for b in array(story, "bible", "The story")? {
        c.id(b, "The bible")?;
        let kind = text(b, "kind");
        if !["character", "wardrobe", "place", "prop"].contains(&kind) {
            return bad("Each bible entry is a character, wardrobe, place or prop");
        }
        c.kinds.insert(text(b, "id"), kind);
        c.described(b, text(b, "name"))?;
        if !b["person"].is_null() {
            flag(&b["person"], "real", text(b, "name"))?;
            texts(&b["person"], &["subject"], text(b, "name"))?;
        }
    }
    for b in list(story, "bible") {
        c.uses(b, "wears", "wardrobe", text(b, "name"))?;
    }
    for s in array(story, "scenes", "The story")? {
        c.id(s, "A scene")?;
        texts(s, &["number", "heading", "summary", "time"], "A scene")?;
        c.one(&s["place"], "place", "A scene")?;
        for x in array(s, "shots", "A scene")? {
            c.id(x, "A shot")?;
        }
    }
    let ids: HashSet<&str> = shots(story).map(|x| text(x.1, "id")).collect();
    for (_, x) in shots(story) {
        c.shot(x, &ids)?;
    }
    Ok(())
}

fn array<'a>(v: &'a Value, key: &str, what: &str) -> Result<&'a [Value]> {
    match &v[key] {
        Value::Null => Ok(&[]),
        Value::Array(a) => Ok(a),
        _ => bad(format!("{what}: {key} must be a list")),
    }
}

fn texts(v: &Value, keys: &[&str], what: &str) -> Result<()> {
    match keys.iter().find(|k| !(v[**k].is_null() || v[**k].as_str().is_some_and(|s| s.len() <= 100_000))) {
        Some(k) => bad(format!("{what}: {k} must be text")),
        None => Ok(()),
    }
}

fn flag(v: &Value, key: &str, what: &str) -> Result<()> {
    if v[key].is_null() || v[key].is_boolean() { Ok(()) } else { bad(format!("{what}: {key} must be true or false")) }
}

impl<'a> Checker<'a> {
    fn id(&mut self, v: &'a Value, what: &str) -> Result<()> {
        let Some(id) = v["id"].as_str().filter(|i| is_id(i)) else { return bad(format!("{what} has an item without a valid ID")) };
        if !self.ids.insert(id) {
            return bad(format!("The ID \"{id}\" is used twice"));
        }
        Ok(())
    }

    fn described(&mut self, v: &'a Value, what: &str) -> Result<()> {
        texts(v, &["name", "description"], what)?;
        let mut seen = HashSet::new();
        for t in array(v, "traits", what)? {
            let (Some(id), Some(words)) = (t["id"].as_str().filter(|i| is_id(i)), t["text"].as_str()) else {
                return bad(format!("{what} has a trait without an ID or text"));
            };
            flag(t, "locked", what)?;
            if !seen.insert(id) || words.trim().is_empty() && t["locked"] == true {
                return bad(format!("{what}: check the trait \"{id}\""));
            }
        }
        for r in array(v, "references", what)? {
            self.id(r, what)?;
            self.references.insert(text(r, "id"));
            flag(r, "main", what)?;
            if !r["file"].as_str().is_some_and(story_file) {
                return bad(format!("{what} has a picture that is not in the story folder"));
            }
            people(&r["people"], &r["subjects"], &format!("A picture of {what}"))?;
        }
        Ok(())
    }

    fn one(&self, v: &Value, kind: &str, what: &str) -> Result<()> {
        if v.is_null() || v.as_str().and_then(|i| self.kinds.get(i)) == Some(&kind) {
            return Ok(());
        }
        bad(format!("{what} uses a {kind} that is not in the bible"))
    }

    fn uses(&self, v: &Value, key: &str, kind: &str, what: &str) -> Result<()> {
        array(v, key, what)?.iter().try_for_each(|i| if i.is_null() { bad(format!("{what}: {key} has an empty item")) } else { self.one(i, kind, what) })
    }

    fn shot(&self, x: &Value, ids: &HashSet<&str>) -> Result<()> {
        let what = &format!("Shot {}", x["number"].as_str().unwrap_or(text(x, "id")));
        texts(x, &["number", "description", "avoid", "notes", "chosen"], what)?;
        let kind = text(x, "kind");
        if !["generated", "animated", "filmed", "still"].contains(&kind) {
            return bad(format!("{what} must be generated, animated, filmed or still"));
        }
        if !x["seconds"].as_f64().is_some_and(|s| s > 0. && s <= 3600.) {
            return bad(format!("{what} needs a length in seconds"));
        }
        for (key, words) in [("framing", FRAMINGS), ("movement", MOVEMENTS)] {
            if !x[key].is_null() && !x[key].as_str().is_some_and(|w| words.contains(&w)) {
                return bad(format!("{what}: {key} must be one of {}", words.join(", ")));
            }
        }
        let mut cast = HashSet::new();
        for m in array(x, "cast", what)? {
            let who = m["character"].as_str().unwrap_or("");
            if self.kinds.get(who) != Some(&"character") || !cast.insert(who) {
                return bad(format!("{what} has someone in its cast who is not in the bible, or is listed twice"));
            }
            self.uses(m, "wears", "wardrobe", what)?;
        }
        self.uses(x, "props", "prop", what)?;
        self.one(&x["place"], "place", what)?;
        if array(x, "covers", what)?.iter().any(|c| !c.is_string()) {
            return bad(format!("{what}: covers must be a list of text"));
        }
        for d in array(x, "dialogue", what)? {
            if d["character"].is_null() || d["text"].as_str().is_none() {
                return bad(format!("{what} has a line without a speaker or text"));
            }
            self.one(&d["character"], "character", what)?;
            texts(d, &["delivery"], what)?;
        }
        texts(&x["sound"], &["effects", "ambience", "music"], what)?;
        for end in ["start", "end"] {
            let f = &x[end];
            let ok = match f["from"].as_str() {
                None => f.is_null(),
                Some("none") => true,
                Some("previous") => end == "start",
                Some("file") => {
                    people(&f["people"], &f["subjects"], &format!("{what}: its {end} frame"))?;
                    f["file"].as_str().is_some_and(story_file)
                }
                Some("version") => {
                    f["version"].as_str().is_some_and(is_id) && f["shot"].as_str().is_some_and(|s| ids.contains(s))
                        && matches!(f["frame"].as_str(), Some("first" | "last"))
                }
                _ => false,
            };
            if !ok {
                return bad(format!("{what}: choose its {end} frame again"));
            }
        }
        let t = &x["target"];
        if !t.is_null() {
            let names = ["connection", "model"].iter().all(|k| t[*k].as_str().is_some_and(is_id));
            if !names || !(t["options"].is_null() || t["options"].is_object()) || !(t["seed"].is_null() || t["seed"].is_u64()) {
                return bad(format!("{what}: choose its video model again"));
            }
            texts(t, &["mode", "size"], what)?;
            flag(t, "sound", what)?;
        }
        match &x["edits"] {
            Value::Null => {}
            Value::Object(o) if o.values().all(|e| e["text"].is_string() && e["auto_sha256"].is_string()) => {}
            _ => return bad(format!("{what} has an edit without its text")),
        }
        if !x["use_references"].is_null() && array(x, "use_references", what)?.iter().any(|r| !r.as_str().is_some_and(|r| self.references.contains(r))) {
            return bad(format!("{what} uses a picture that is not in the bible"));
        }
        let s = &x["source"];
        if s.is_null() {
            return Ok(());
        }
        let seconds = |k: &str| s[k].is_null() || s[k].as_f64().is_some_and(|n| (0. ..=86400.).contains(&n));
        let ok = match kind {
            "animated" => s["library"].is_string(),
            "filmed" => {
                let range = s["in"].as_f64().unwrap_or(0.) < s["out"].as_f64().unwrap_or(f64::MAX);
                local_path(&s["path"]).is_ok() && seconds("in") && seconds("out") && range
            }
            "still" => s["move"].is_null() || s["move"].is_string(),
            _ => true,
        };
        if ok { Ok(()) } else { bad(format!("{what}: choose its source again")) }
    }
}
