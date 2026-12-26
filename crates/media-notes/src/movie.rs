//! A saved Studio movie (`producer.movie/1`) and the edits that notes can make to it.
//!
//! Every edit is written in the frames of the movie it was made for, and approved edits are applied together,
//! once. So the order of approval cannot matter, and taking one back is the same as never approving it.
use crate::{time::Rate, Result};
use serde_json::{json, Map, Value};
use std::{cell::RefCell, collections::{HashMap, HashSet}, rc::Rc};

pub type Clip = Map<String, Value>;
/// The ids of the clips that one edit changes. Notes for the same stretch share one list.
pub type Clips = Rc<[String]>;
pub const FORMAT: &str = "producer.movie/1";
/// The lowest volume there is, which Studio also saves for silence, and the highest.
const GAIN: (f64, f64) = (-60., 18.);
const MOST_KEYS: usize = 128;

pub struct Movie {
    pub data: Value,
    pub rate: Rate,
    pub length: i64,
    roles: HashMap<String, (String, bool, bool)>,
    assets: HashMap<String, usize>,
    clips: HashMap<String, usize>,
    /// The clips of each track by time, with the longest of them, so a moment is found without reading them all.
    lanes: Vec<(Vec<usize>, i64)>,
    /// What is known about each shared list of clips, so thousands of notes for the whole movie read its clips once.
    groups: RefCell<HashMap<*const String, Rc<Group>>>,
}

pub struct Group {
    /// Held so that the address of the list stays its own.
    clips: Clips,
    /// The first clip that cannot be changed at all, in a sentence.
    trouble: Option<String>,
    /// From the first frame of these clips to their last.
    pub reach: (i64, i64),
    /// The lowest and highest value of each color setting that was asked for.
    shades: RefCell<HashMap<String, (f64, f64)>>,
}

pub fn int(c: &Clip, key: &str) -> i64 {
    c.get(key).and_then(Value::as_i64).unwrap_or(0)
}
pub fn num(c: &Clip, key: &str) -> f64 {
    c.get(key).and_then(Value::as_f64).unwrap_or(0.)
}
pub fn word<'a>(c: &'a Clip, key: &str) -> &'a str {
    c.get(key).and_then(Value::as_str).unwrap_or("")
}
pub fn end(c: &Clip) -> i64 {
    int(c, "at") + int(c, "n")
}
fn speed(c: &Clip) -> f64 {
    c.get("speed").and_then(Value::as_f64).unwrap_or(1.)
}
fn flag(c: &Value, key: &str) -> bool {
    c[key] == true
}

/// A short mark for "the same movie as before".
pub fn fingerprint(v: &Value) -> String {
    hash(&v.to_string())
}
fn hash(text: &str) -> String {
    format!("{:016x}", text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)))
}

impl Movie {
    pub fn new(data: Value) -> Result<Movie> {
        if data["format"] != FORMAT {
            return Err("Choose a saved Studio movie".into());
        }
        let rate = data["rate"].as_str().and_then(Rate::parse).ok_or("This movie has no frame rate that can be read")?;
        let list = |key: &str| data[key].as_array().ok_or(format!("This movie has no {key} list"));
        let mut roles = HashMap::new();
        for t in list("tracks")? {
            let id = t["id"].as_str().ok_or("A track in this movie has no id")?;
            roles.insert(id.to_string(), (t["role"].as_str().unwrap_or("").to_string(), flag(t, "locked"), t["nest"].is_string()));
        }
        let assets = list("assets")?.iter().enumerate().filter_map(|(i, a)| Some((a["id"].as_str()?.to_string(), i))).collect();
        let (mut clips, mut length) = (HashMap::new(), 0);
        for (i, c) in list("clips")?.iter().enumerate() {
            let c = c.as_object().ok_or("A clip in this movie cannot be read")?;
            let whole = |k: &str| c.get(k).and_then(Value::as_i64);
            let sound = whole("at").is_some_and(|v| (0..1 << 40).contains(&v)) && whole("n").is_some_and(|v| (1..1 << 40).contains(&v));
            if !sound || word(c, "id").is_empty() || !roles.contains_key(word(c, "track")) {
                return Err(format!("Clip {} in this movie has no usable id, track or time", i + 1));
            }
            if clips.insert(word(c, "id").to_string(), i).is_some() {
                return Err(format!("Two clips in this movie share the id {}", word(c, "id")));
            }
            length = length.max(end(c));
        }
        let mut lanes: HashMap<&str, (Vec<usize>, i64)> = HashMap::new();
        for (i, c) in data["clips"].as_array().into_iter().flatten().filter_map(Value::as_object).enumerate() {
            let lane = lanes.entry(word(c, "track")).or_default();
            lane.0.push(i);
            lane.1 = lane.1.max(int(c, "n"));
        }
        let mut lanes: Vec<(Vec<usize>, i64)> = lanes.into_values().collect();
        lanes.iter_mut().for_each(|l| l.0.sort_by_key(|i| data["clips"][*i]["at"].as_i64()));
        lanes.sort_unstable();
        Ok(Movie { rate, length, roles, assets, clips, lanes, data, groups: RefCell::default() })
    }

    /// The clips that play somewhere in a stretch, in the order of the file.
    pub fn during(&self, from: i64, to: i64) -> impl Iterator<Item = &Clip> {
        let get = |i: &usize| self.data["clips"][*i].as_object().unwrap();
        let mut list: Vec<usize> = Vec::new();
        for (lane, longest) in &self.lanes {
            let first = lane.partition_point(|i| int(get(i), "at") <= from - longest);
            list.extend(lane[first..].iter().take_while(|i| int(get(i), "at") < to).filter(|i| end(get(i)) > from));
        }
        list.sort_unstable();
        list.into_iter().map(move |i| self.data["clips"][i].as_object().unwrap())
    }

    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.data["clips"].as_array().into_iter().flatten().filter_map(Value::as_object)
    }
    pub fn clip(&self, id: &str) -> Option<&Clip> {
        self.data["clips"][*self.clips.get(id)?].as_object()
    }
    pub fn known(&self, clips: &Clips) -> Rc<Group> {
        self.groups.borrow_mut().entry(clips.as_ptr()).or_insert_with(|| {
            let found = || clips.iter().filter_map(|id| self.clip(id));
            let mut seen = HashSet::new();
            let trouble = clips.iter().find_map(|id| match self.clip(id) {
                // One edit would then do to a clip what several do.
                _ if !seen.insert(id) => Some("This edit names the same clip twice".to_string()),
                None => Some("That clip is not in this movie".to_string()),
                Some(c) => self.locked(c).then(|| "That track is locked. Unlock it in the movie first".to_string()),
            });
            let reach = found().fold((i64::MAX, 0), |s, c| (s.0.min(int(c, "at")), s.1.max(end(c))));
            Rc::new(Group { clips: clips.clone(), trouble, reach, shades: RefCell::default() })
        }).clone()
    }
    fn shades(&self, clips: &Clips, field: &str) -> (f64, f64) {
        let group = self.known(clips);
        if let Some(s) = group.shades.borrow().get(field) {
            return *s;
        }
        let s = group.clips.iter().filter_map(|id| self.clip(id)).map(|c| shade_now(c, field)).fold((f64::MAX, f64::MIN), |s, v| (s.0.min(v), s.1.max(v)));
        group.shades.borrow_mut().insert(field.into(), s);
        s
    }
    pub fn asset(&self, id: &str) -> &Value {
        self.assets.get(id).map_or(&Value::Null, |i| &self.data["assets"][*i])
    }
    pub fn role(&self, c: &Clip) -> &str {
        self.roles.get(word(c, "track")).map_or("", |r| &r.0)
    }
    pub fn locked(&self, c: &Clip) -> bool {
        self.roles.get(word(c, "track")).is_some_and(|r| r.1)
    }
    fn nested(&self, c: &Clip) -> bool {
        self.roles.get(word(c, "track")).is_some_and(|r| r.2)
    }
    /// The clip can be heard: a sound clip, or a video whose own sound is on.
    pub fn audible(&self, c: &Clip) -> bool {
        let own = || self.asset(word(c, "asset"))["audio"].as_array().is_some_and(|a| !a.is_empty());
        !matches!(c.get("mute"), Some(Value::Bool(true))) && (word(c, "kind") == "audio" || word(c, "kind") == "video" && own())
    }
    /// The seconds of source left after a clip's end. Stills and titles never run out.
    pub fn spare(&self, c: &Clip) -> f64 {
        if !matches!(word(c, "kind"), "video" | "audio") {
            return f64::MAX;
        }
        let used = num(c, "src") + int(c, "n") as f64 * speed(c) / self.rate.fps();
        self.asset(word(c, "asset"))["duration"].as_f64().map_or(0., |d| d - used)
    }
    pub fn group(&self, id: &str) -> Vec<&Clip> {
        let Some(c) = self.clip(id) else { return vec![] };
        match word(c, "group") {
            "" => vec![c],
            g => self.clips().filter(|x| word(x, "group") == g).collect(),
        }
    }
    /// Music, stills and titles run on through a cut instead of jumping.
    fn runs_on(&self, c: &Clip) -> bool {
        !matches!(word(c, "kind"), "video" | "audio") || self.role(c) == "music" && !matches!(c.get("reverse"), Some(Value::Bool(true)))
    }
}

/// One approved change, in frames of the movie it was proposed for.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Take out a stretch and close the gap.
    Remove { from: i64, to: i64 },
    /// Show more of a clip and make room for it.
    Extend { clip: String, start: bool, frames: i64 },
    /// Move a stretch so that it plays just before another frame.
    Move { from: i64, to: i64, before: i64 },
    /// Slide clips without closing or opening gaps.
    Shift { clips: Clips, by: i64 },
    /// Keep a title or caption on screen longer, or shorter.
    Lengthen { clips: Clips, by: i64 },
    Delete { clips: Clips },
    /// Change loudness inside a stretch. No amount means silence.
    Level { clips: Clips, from: i64, to: i64, db: Option<f64> },
    /// Add to a color setting, or set it.
    Color { clips: Clips, field: String, value: f64, set: bool },
    /// New words for a title or caption: all of them, or only the part in `old`.
    Text { clip: String, old: Option<String>, text: String },
    AddText { kind: String, from: i64, frames: i64, text: String },
    Replace { clip: String, asset: String },
}

impl Edit {
    pub fn json(&self) -> Value {
        match self {
            Edit::Remove { from, to } => json!({"op": "remove", "from": from, "to": to}),
            Edit::Extend { clip, start, frames } => json!({"op": "extend", "clip": clip, "edge": if *start { "start" } else { "end" }, "frames": frames}),
            Edit::Move { from, to, before } => json!({"op": "move", "from": from, "to": to, "before": before}),
            Edit::Shift { clips, by } => json!({"op": "shift", "clips": clips[..], "by": by}),
            Edit::Lengthen { clips, by } => json!({"op": "lengthen", "clips": clips[..], "by": by}),
            Edit::Delete { clips } => json!({"op": "delete", "clips": clips[..]}),
            Edit::Level { clips, from, to, db } => json!({"op": "level", "clips": clips[..], "from": from, "to": to, "db": db}),
            Edit::Color { clips, field, value, set } => json!({"op": "color", "clips": clips[..], "field": field, "value": value, "set": set}),
            Edit::Text { clip, old, text } => json!({"op": "text", "clip": clip, "old": old, "text": text}),
            Edit::AddText { kind, from, frames, text } => json!({"op": "add_text", "kind": kind, "from": from, "frames": frames, "text": text}),
            Edit::Replace { clip, asset } => json!({"op": "replace", "clip": clip, "asset": asset}),
        }
    }

    pub fn parse(v: &Value) -> Result<Edit> {
        let bad = |k: &str| format!("This edit needs a usable \u{201c}{k}\u{201d}");
        let frame = |k: &str| v[k].as_i64().filter(|n| n.abs() < 1 << 40).ok_or_else(|| bad(k));
        let text = |k: &str| v[k].as_str().map(str::to_string).ok_or_else(|| bad(k));
        let value = |k: &str| v[k].as_f64().ok_or_else(|| bad(k));
        let clips = || -> Result<Clips> {
            let list = v["clips"].as_array().ok_or_else(|| bad("clips"))?;
            list.iter().map(|c| c.as_str().map(str::to_string).ok_or_else(|| bad("clips"))).collect()
        };
        Ok(match v["op"].as_str().unwrap_or("") {
            "remove" => Edit::Remove { from: frame("from")?, to: frame("to")? },
            "extend" => Edit::Extend { clip: text("clip")?, start: match v["edge"].as_str() { Some("start") => true, Some("end") => false, _ => return Err(bad("edge")) }, frames: frame("frames")? },
            "move" => Edit::Move { from: frame("from")?, to: frame("to")?, before: frame("before")? },
            "shift" => Edit::Shift { clips: clips()?, by: frame("by")? },
            "lengthen" => Edit::Lengthen { clips: clips()?, by: frame("by")? },
            "delete" => Edit::Delete { clips: clips()? },
            "level" => Edit::Level { clips: clips()?, from: frame("from")?, to: frame("to")?, db: if v["db"].is_null() { None } else { Some(value("db")?) } },
            "color" => Edit::Color { clips: clips()?, field: text("field")?, value: value("value")?, set: v["set"].as_bool().ok_or_else(|| bad("set"))? },
            "text" => Edit::Text { clip: text("clip")?, old: if v["old"].is_null() { None } else { Some(text("old")?) }, text: text("text")? },
            "add_text" => Edit::AddText { kind: text("kind")?, from: frame("from")?, frames: frame("frames")?, text: text("text")? },
            "replace" => Edit::Replace { clip: text("clip")?, asset: text("asset")? },
            _ => return Err("This edit is not one that notes can make".into()),
        })
    }

    /// The lowest and the highest color setting of these clips, each before and after a color change.
    pub fn shades(&self, m: &Movie) -> Option<[(f64, f64); 2]> {
        let Edit::Color { clips, field, value, set } = self else { return None };
        let (low, high) = m.shades(clips, field);
        let after = |now: f64| Some((now, shade(now, field, *value, *set).ok()?));
        Some([after(low)?, after(high)?])
    }
    pub fn changes_time(&self) -> bool {
        matches!(self, Edit::Remove { .. } | Edit::Extend { .. } | Edit::Move { .. })
    }
    pub fn clip_ids(&self) -> Vec<&str> {
        match self {
            Edit::Shift { clips, .. } | Edit::Lengthen { clips, .. } | Edit::Delete { clips } | Edit::Level { clips, .. } | Edit::Color { clips, .. } => clips.iter().map(String::as_str).collect(),
            Edit::Extend { clip, .. } | Edit::Text { clip, .. } | Edit::Replace { clip, .. } => vec![clip],
            _ => vec![],
        }
    }

    /// Use the same list as an earlier edit of the same clips.
    pub fn sharing(mut self, lists: &mut HashSet<Clips>) -> Edit {
        if let Edit::Shift { clips, .. } | Edit::Lengthen { clips, .. } | Edit::Delete { clips } | Edit::Level { clips, .. } | Edit::Color { clips, .. } = &mut self {
            match lists.get(clips) {
                Some(known) => *clips = known.clone(),
                None => drop(lists.insert(clips.clone())),
            }
        }
        self
    }

    /// The list of clips that this edit changes, when it names several.
    pub fn clips(&self) -> Option<&Clips> {
        match self {
            Edit::Shift { clips, .. } | Edit::Lengthen { clips, .. } | Edit::Delete { clips } | Edit::Level { clips, .. } | Edit::Color { clips, .. } => Some(clips),
            _ => None,
        }
    }

    /// Whether a clip that gets other media can still be made longer.
    pub fn fits(m: &Movie, clip: &str, asset: &str, start: bool, frames: i64) -> bool {
        let (Some(c), a) = (m.clip(clip), m.asset(asset)) else { return true };
        // New media plays from its beginning, so there is nothing before it.
        a["kind"] == "image" || !start && a["duration"].as_f64().is_some_and(|d| d + 1e-6 >= (int(c, "n") + frames) as f64 * speed(c) / m.rate.fps())
    }

    /// Why this edit cannot be made to this movie, in a sentence, or nothing.
    pub fn problem(&self, m: &Movie) -> Option<String> {
        self.check(m).err()
    }
    fn check(&self, m: &Movie) -> Result<()> {
        let need = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_string()) };
        match (self, self.clips()) {
            (_, Some(clips)) => m.known(clips).trouble.clone().map_or(Ok(()), Err)?,
            (Edit::Extend { clip, .. } | Edit::Text { clip, .. } | Edit::Replace { clip, .. }, _) => {
                let c = m.clip(clip).ok_or("That clip is not in this movie")?;
                need(!m.locked(c), "That track is locked. Unlock it in the movie first")?;
            }
            _ => {}
        }
        need(!self.clips().is_some_and(|c| c.is_empty()), "This edit names no clip")?;
        match self {
            Edit::Remove { from, to } => {
                need(0 <= *from && from < to && *to <= m.length, "That stretch is not inside the movie")?;
                need(to - from < m.length, "That would remove the whole movie")?;
            }
            Edit::Move { from, to, before } => {
                need(0 <= *from && from < to && *to <= m.length && (0..=m.length).contains(before), "That stretch is not inside the movie")?;
                need(before < from || before > to, "It is already there")?;
            }
            Edit::Extend { clip, start, frames } => {
                need(*frames > 0, "Choose one frame or more")?;
                let group = m.group(clip);
                let at = if *start { int(group[0], "at") } else { end(group[0]) };
                for c in &group {
                    let need_seconds = *frames as f64 * speed(c) / m.rate.fps();
                    let media = matches!(word(c, "kind"), "video" | "audio");
                    let reverse = matches!(c.get("reverse"), Some(Value::Bool(true)));
                    let room = if *start != reverse { num(c, "src") } else { m.spare(c) };
                    need(!media || room + 1e-6 >= need_seconds, &format!("The recording has only {:.2} more seconds there", room.max(0.)))?;
                }
                let linked: HashSet<&str> = group.iter().map(|c| word(c, "id")).collect();
                let across = m.during(at - 1, at + 1).find(|c| int(c, "at") < at && end(c) > at && !m.runs_on(c) && !linked.contains(word(c, "id")));
                need(across.is_none(), "Other sound or picture runs across that cut, so a longer shot would leave a hole in it")?;
            }
            Edit::Shift { clips, by } => {
                need(*by != 0, "Choose how far to move it")?;
                need(clips.iter().filter_map(|c| m.clip(c)).all(|c| int(c, "at") + by >= 0), "That would start before the movie does")?;
            }
            Edit::Lengthen { clips, by } => {
                // A longer picture could cover another one, and a longer sound would play over the rest.
                need(clips.iter().filter_map(|c| m.clip(c)).all(|c| matches!(word(c, "kind"), "title" | "caption")), "Only a title or caption can be kept on screen longer or shorter")?;
                need(*by != 0 && clips.iter().filter_map(|c| m.clip(c)).all(|c| int(c, "n") + by > 0), "That leaves nothing on screen")?;
            }
            Edit::Level { from, to, db, .. } => {
                need(0 <= *from && from < to && *to <= m.length, "That stretch is not inside the movie")?;
                need(db.is_none_or(|d| d.is_finite() && d != 0. && d.abs() <= 78.), "Choose a change between 0 and 78 dB")?;
            }
            Edit::Color { field, value, .. } => {
                let (low, high) = color_range(field).ok_or("Studio has no color control with that name")?;
                need((low..=high).contains(value), &format!("{field} goes from {low} to {high}"))?;
            }
            Edit::Text { clip, old, text } => {
                need(old.is_some() || !text.trim().is_empty(), "Type the words to show")?;
                need(text.chars().count() <= 4096, "Those words are too long for one title")?;
                need(matches!(word(m.clip(clip).unwrap(), "kind"), "title" | "caption"), "That clip has no words to change")?;
            }
            Edit::AddText { kind, from, frames, text } => {
                need(!text.trim().is_empty() && text.chars().count() <= 4096, "Type the words to show")?;
                need(kind == "title" || kind == "caption", "Choose a title or a caption")?;
                need(*from >= 0 && *frames > 0 && *from < m.length, "That moment is not inside the movie")?;
            }
            Edit::Replace { clip, asset } => {
                let (c, a) = (m.clip(clip).unwrap(), m.asset(asset));
                need(!a.is_null(), "That media is not in this movie")?;
                need(a["kind"] == word(c, "kind") || word(c, "kind") == "video" && a["kind"] == "image", "Choose the same kind of media")?;
                let length = int(c, "n") as f64 * speed(c) / m.rate.fps();
                need(a["kind"] == "image" || a["duration"].as_f64().is_some_and(|d| d + 1e-6 >= length), "That media is shorter than this shot")?;
            }
            Edit::Delete { .. } => {}
        }
        if let Edit::Color { clips, field, value, set } = self {
            // When the lowest and the highest setting stay inside the limits, all of them do.
            let (low, high) = m.shades(clips, field);
            if shade(low, field, *value, *set).and(shade(high, field, *value, *set)).is_err() {
                for id in clips.iter() {
                    shade(shade_now(m.clip(id).unwrap(), field), field, *value, *set)?;
                }
            }
        }
        if let Edit::Level { .. } | Edit::Text { .. } = self {
            for id in self.clip_ids() {
                let c = m.clip(id).unwrap();
                if let Edit::Level { from, to, db, .. } = self {
                    // Most clips only get another number, so they are not copied to find out.
                    if *from <= int(c, "at") && end(c) <= *to && keys(c, "gain").is_empty() {
                        gain(num(c, "gain"), *db)?;
                        continue;
                    }
                }
                self.touch(m, c.clone())?;
            }
        }
        Ok(())
    }

    /// The clip with this edit's own changes. Its place in the movie is settled later.
    fn touch(&self, m: &Movie, mut c: Clip) -> Result<Clip> {
        match self {
            Edit::Level { from, to, db, .. } => level(&mut c, *from, *to, *db)?,
            Edit::Color { field, value, set, .. } => {
                let next = shade(shade_now(&c, field), field, *value, *set)?;
                let mut grade = c.get("grade").and_then(Value::as_object).cloned().unwrap_or_default();
                grade.insert(field.clone(), json!(next));
                c.insert("grade".into(), grade.into());
            }
            Edit::Text { old, text, .. } => {
                let now = word(&c, "text");
                let next = match old {
                    Some(old) if now.matches(old.as_str()).count() == 1 => now.replacen(old.as_str(), text, 1),
                    Some(old) => return Err(format!("\u{201c}{old}\u{201d} is not there exactly once")),
                    None => text.clone(),
                };
                if next.trim().is_empty() {
                    return Err("That would leave no words. Remove the title instead".into());
                }
                c.insert("text".into(), json!(next));
            }
            Edit::Replace { asset, .. } => {
                let (new, old) = (m.asset(asset), m.asset(word(&c, "asset")));
                c.insert("asset".into(), json!(asset));
                c.insert("kind".into(), new["kind"].clone());
                c.insert("src".into(), json!(0));
                c.remove("reverse");
                if c.get("name").and_then(Value::as_str) == old["name"].as_str() {
                    c.remove("name");
                }
                c.remove("crop");
                c.insert("audioTrack".into(), json!(0));
            }
            Edit::Shift { by, .. } => drop(c.insert("at".into(), json!(int(&c, "at") + by))),
            Edit::Lengthen { by, .. } => {
                let (at, last) = (int(&c, "at"), end(&c) + by);
                c = trim(&c, at, last, m.rate);
            }
            _ => {}
        }
        Ok(c)
    }
}

fn shade_now(c: &Clip, field: &str) -> f64 {
    c.get("grade").and_then(|g| g[field].as_f64()).unwrap_or(0.)
}
/// A color setting after a change, inside what Studio takes.
fn shade(now: f64, field: &str, value: f64, set: bool) -> Result<f64> {
    let (low, high) = color_range(field).ok_or("Studio has no color control with that name")?;
    let next = (if set { value } else { now + value } * 1000.).round() / 1000.;
    if (low..=high).contains(&next) { Ok(next) } else { Err(format!("{field} would pass its limit of {}", if next > high { high } else { low })) }
}

pub fn color_range(field: &str) -> Option<(f64, f64)> {
    match field {
        "exposure" => Some((-2., 2.)),
        "saturation" => Some((-1., 2.)),
        "contrast" | "temperature" | "tint" => Some((-1., 1.)),
        _ => None,
    }
}

fn keys<'a>(c: &'a Clip, name: &str) -> &'a [Value] {
    c.get("keys").and_then(|k| k[name].as_array()).map_or(&[], Vec::as_slice)
}
fn put_keys(c: &mut Clip, name: &str, list: Vec<Value>) {
    let all = c.entry("keys").or_insert_with(|| json!({}));
    all[name] = list.into();
}
fn key_frame(k: &Value) -> i64 {
    k["frame"].as_i64().unwrap_or(0)
}
fn key_value(k: &Value) -> f64 {
    k["value"].as_f64().unwrap_or(0.)
}

/// The loudness of a clip at a frame of the movie, in decibels.
pub fn loudness(c: &Clip, frame: i64) -> f64 {
    (sample(c, "gain", frame - int(c, "at")) * 100.).round() / 100.
}

/// The one loudness of a clip all through a stretch, or None when it changes there.
pub fn steady(c: &Clip, from: i64, to: i64) -> Option<f64> {
    let (from, to) = (from.max(int(c, "at")), to.min(end(c)));
    let (first, at) = (loudness(c, from), int(c, "at"));
    let same = |v: f64| (v - first).abs() < 0.005;
    let points = keys(c, "gain").iter().filter(|k| (from..to).contains(&(at + key_frame(k)))).all(|k| same(key_value(k)));
    (points && same(loudness(c, to - 1))).then_some(first)
}

/// The value of an animated control at a frame inside the clip, as Studio reads it.
fn sample(c: &Clip, name: &str, local: i64) -> f64 {
    let points = keys(c, name);
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return num(c, name) };
    if local <= key_frame(first) {
        return key_value(first);
    }
    let i = points.partition_point(|k| key_frame(k) <= local);
    if i == points.len() {
        return key_value(last);
    }
    let (a, b) = (&points[i - 1], &points[i]);
    let ease = a["ease"].as_str().unwrap_or("");
    if ease == "hold" {
        return key_value(a);
    }
    let t = (local - key_frame(a)) as f64 / (key_frame(b) - key_frame(a)) as f64;
    let (m, n) = (a["out"].as_f64().unwrap_or(0.), b["in"].as_f64().unwrap_or(0.));
    let v = if matches!(ease, "smooth" | "custom") { t * (m + t * (3. - 2. * m - n + t * (m + n - 2.))) } else { t };
    key_value(a) + v * (key_value(b) - key_value(a))
}

/// A gain after a change, or silence, inside what Studio takes.
fn gain(old: f64, db: Option<f64>) -> Result<f64> {
    match db.map_or(GAIN.0, |d| ((old + d) * 1000.).round() / 1000.) {
        v if v > GAIN.1 => Err(format!("Loudness stops at +{} dB, and this would be +{v}", GAIN.1)),
        v => Ok(v.max(GAIN.0)),
    }
}

/// Add to the gain between two movie frames. Only part of a clip gets short ramps, so it never clicks.
fn level(c: &mut Clip, from: i64, to: i64, db: Option<f64>) -> Result<()> {
    let (n, at) = (int(c, "n"), int(c, "at"));
    let (a, b) = ((from - at).max(0), (to - at).min(n));
    if a >= b {
        return Ok(());
    }
    let new = |old: f64| gain(old, db);
    let old = keys(c, "gain");
    if a == 0 && b == n {
        if old.is_empty() {
            let v = new(num(c, "gain"))?;
            c.insert("gain".into(), json!(v));
        } else {
            let list = old.iter().cloned().map(|mut k| { k["value"] = json!(new(key_value(&k))?); Ok(k) }).collect::<Result<_>>()?;
            put_keys(c, "gain", list);
        }
        return Ok(());
    }
    if b - a < 5 {
        return Err("Choose a stretch of five frames or more for a volume change".into());
    }
    if old.iter().any(|k| matches!(k["ease"].as_str(), Some("smooth" | "custom"))) {
        return Err("This sound already has curved volume moves. Change them by hand".into());
    }
    let ramp = 3.min((b - a - 1) / 2 - 1);
    let point = |frame: i64, value: f64, ease: &str| json!({"frame": frame, "value": value, "ease": ease, "in": 0, "out": 0});
    // Only the points in this stretch are replaced, so many notes on one long sound stay quick.
    let (low, high) = (old.partition_point(|k| key_frame(k) < a), old.partition_point(|k| key_frame(k) < b));
    let mut list: Vec<Value> = Vec::new();
    if a > 0 {
        list.push(point(a, sample(c, "gain", a), "linear"));
    }
    let first = if a > 0 { a + ramp } else { 0 };
    let last = if b < n { b - 1 - ramp } else { b - 1 };
    // What follows a new point keeps its shape, so a volume that is held and then jumps never turns into a slope.
    let shape = |points: usize| old[..points].last().and_then(|k| k["ease"].as_str()).unwrap_or("linear");
    list.push(point(first, new(sample(c, "gain", first))?, shape(old.partition_point(|k| key_frame(k) <= first))));
    for k in old[low..high].iter().filter(|k| (first + 1..last).contains(&key_frame(k))) {
        let mut k = k.clone();
        k["value"] = json!(new(key_value(&k))?);
        list.push(k);
    }
    if last > first {
        // Existing points in between keep their distance to each other.
        list.push(point(last, new(sample(c, "gain", last))?, "linear"));
    }
    if b < n {
        list.push(point(b - 1, sample(c, "gain", b - 1), shape(high)));
    }
    match c.get_mut("keys").and_then(|k| k["gain"].as_array_mut()) {
        Some(all) => drop(all.splice(low..high, list)),
        None => put_keys(c, "gain", list),
    }
    Ok(())
}

/// The part of a key list that a trimmed clip keeps. A curve cut in the middle keeps its exact shape.
fn crop_keys(c: &Clip, name: &str, first: i64, length: i64) -> Vec<Value> {
    let (all, last, n) = (keys(c, name), first + length - 1, int(c, "n"));
    if all.is_empty() {
        return vec![];
    }
    let mut list: Vec<Value> = all.iter().filter(|k| (first..=last).contains(&key_frame(k))).cloned().collect();
    if first > 0 && list.first().is_none_or(|k| key_frame(k) != first) {
        list.insert(0, json!({"frame": first, "value": sample(c, name, first)}));
    }
    if last < n - 1 && list.last().is_none_or(|k| key_frame(k) != last) {
        list.push(json!({"frame": last, "value": sample(c, name, last)}));
    }
    for i in 0..list.len().saturating_sub(1) {
        let (a, b) = (list[i].clone(), list[i + 1].clone());
        let hi = all.partition_point(|k| key_frame(k) <= key_frame(&a));
        if hi == 0 || hi == all.len() {
            continue;
        }
        let (p, q) = (&all[hi - 1], &all[hi]);
        if key_frame(&a) == key_frame(p) && key_frame(&b) == key_frame(q) {
            continue;
        }
        let ease = p["ease"].as_str().unwrap_or("linear");
        list[i]["ease"] = json!(ease);
        if !matches!(ease, "smooth" | "custom") || key_value(&a) == key_value(&b) {
            continue;
        }
        let (m, n) = (p["out"].as_f64().unwrap_or(0.), q["in"].as_f64().unwrap_or(0.));
        let span = (key_frame(q) - key_frame(p)) as f64;
        let scale = (key_frame(&b) - key_frame(&a)) as f64 / span * ((key_value(q) - key_value(p)) / (key_value(&b) - key_value(&a)));
        let slope = |k: &Value| {
            let u = (key_frame(k) - key_frame(p)) as f64 / span;
            ((m + u * (2. * (3. - 2. * m - n) + u * 3. * (m + n - 2.))) * scale).clamp(0., 4.)
        };
        list[i]["out"] = json!(slope(&a));
        list[i + 1]["in"] = json!(slope(&b));
        list[i]["ease"] = json!("custom");
    }
    for k in &mut list {
        k["frame"] = json!(key_frame(k) - first);
    }
    list
}

/// A kept stretch: old start, old end, new start, and its place in the old order.
type Part = (i64, i64, i64, usize);

/// The keys of a clip after its parts were cut or put in another order. Each part keeps the values that it had.
/// Keys on both sides of a cut simply move closer together, unless the cut took a key out between them.
fn follow_keys(c: &Clip, name: &str, parts: &[Part], start: i64, layout: &Layout) -> Vec<Value> {
    let (all, at) = (keys(c, name), int(c, "at"));
    if all.is_empty() {
        return vec![];
    }
    let before = |frame: i64| all.partition_point(|k| at + key_frame(k) < frame);
    let mut sections: Vec<Vec<Part>> = Vec::new();
    for p in parts {
        match sections.last_mut().filter(|s| { let l = s[s.len() - 1]; l.1 <= p.0 && l.3 + 1 == p.3 && before(l.1) == before(p.0) }) {
            Some(s) => s.push(*p),
            None => sections.push(vec![*p]),
        }
    }
    let mut list: Vec<Value> = Vec::new();
    for s in &sections {
        let (first, last) = (s[0].0 - at, s[s.len() - 1].1 - at);
        let mut part = crop_keys(c, name, first, last - first);
        // The crop leaves out a point where the clip itself starts or ends, but this part may now play in the middle.
        for (edge, i) in [(0, 0), (last - first - 1, part.len())] {
            if sections.len() > 1 && !part.iter().any(|k| key_frame(k) == edge) {
                part.insert(if i == 0 { 0 } else { part.len() }, json!({"frame": edge, "value": sample(c, name, first + edge), "ease": "linear", "in": 0, "out": 0}));
            }
        }
        for k in &mut part {
            let old = key_frame(k) + first + at;
            let p = s[s.partition_point(|p| p.1 <= old)];
            k["frame"] = json!(p.2 + old - p.0 - start);
        }
        if let Some(l) = list.last_mut() {
            l["ease"] = json!("linear");
        }
        list.append(&mut part);
    }
    for w in parts.windows(2) {
        let (from, to) = (w[0].2 + w[0].1 - w[0].0, w[1].2);
        if from < to {
            let early = layout.rooms.iter().any(|r| r.start && (from..to).contains(&r.new));
            hold_keys(&mut list, from - start, to - start, early);
        }
    }
    list
}

/// Time was added from one frame to another. A short ramp there must not become a slow slide: it plays after the
/// added time, or before it when a shot got an earlier start, so the added time sounds like the shot it belongs to.
fn hold_keys(list: &mut Vec<Value>, from: i64, to: i64, early: bool) {
    let (gap, i) = (to - from, list.partition_point(|k| key_frame(k) < from));
    let old = |k: &Value| key_frame(k) - if key_frame(k) >= to { gap } else { 0 };
    let ramp = |a: usize| old(&list[a + 1]) - old(&list[a]) <= 5 && key_value(&list[a]) != key_value(&list[a + 1]);
    let across = i > 0 && i < list.len() && ramp(i - 1);
    let side = if early { i } else { i.wrapping_sub(1) };
    if side >= list.len() || !across && (old(&list[side]) - from).abs() > 2 {
        return;
    }
    let mut r = side;
    while if early { r + 1 < list.len() && ramp(r) } else { r > 0 && ramp(r - 1) } {
        if early { r += 1 } else { r -= 1 }
    }
    if r == side && !across {
        return;
    }
    let mut twin = list[r].clone();
    let by = if early { -gap } else { gap };
    let moved = if early { i..r } else { r + 1..i };
    twin["frame"] = json!(key_frame(&twin) + by);
    for k in &mut list[moved] {
        k["frame"] = json!(key_frame(k) + by);
    }
    if early {
        twin["ease"] = json!("linear");
        list.insert(r, twin);
    } else {
        list[r]["ease"] = json!("linear");
        list.insert(r + 1, twin);
    }
}

const FADES: [&str; 5] = ["fadeIn", "audioIn", "slideIn", "fadeOut", "audioOut"];

/// New edges for a clip, by the same rules as Studio's own trim: source, keys and fades follow.
fn trim(c: &Clip, start: i64, finish: i64, rate: Rate) -> Clip {
    let (head, tail, n) = (start - int(c, "at"), finish - end(c), finish - start);
    let mut out = c.clone();
    out.insert("at".into(), json!(start));
    out.insert("n".into(), json!(n));
    if head == 0 && tail == 0 {
        return out;
    }
    if matches!(word(c, "kind"), "video" | "audio") {
        let frames = if matches!(c.get("reverse"), Some(Value::Bool(true))) { -tail } else { head };
        if frames != 0 {
            out.insert("src".into(), json!((num(c, "src") + frames as f64 * speed(c) / rate.fps()).max(0.)));
        }
    }
    if let Some(all) = c.get("keys").and_then(Value::as_object) {
        let cropped: Map<String, Value> = all.keys().map(|k| (k.clone(), crop_keys(c, k, head, n).into())).collect();
        out.insert("keys".into(), cropped.into());
    }
    let mut fx = Map::new();
    for k in FADES.into_iter().filter(|k| c.get(*k).is_some_and(|v| !v.is_null())) {
        let old = c.get("fx").map_or(&Value::Null, |f| &f[k]);
        let (length, offset) = if old.is_object() { (old["length"].as_i64().unwrap_or(0), old["offset"].as_i64().unwrap_or(0)) } else { (int(c, k), 0) };
        let offset = (offset + if k.ends_with("Out") { -tail } else { head }).clamp(0, length);
        let left = (length - offset).clamp(0, n);
        out.insert(k.into(), json!(left));
        if left > 0 && (length > n || offset > 0) {
            fx.insert(k.into(), json!({"length": length, "offset": offset}));
        }
    }
    out.insert("fx".into(), fx.into());
    out
}

/// Where each frame of the first movie goes in the new one.
#[derive(Clone, Debug)]
pub struct Layout {
    /// Kept stretches in their first order: old start, old end, new start.
    pieces: Vec<(i64, i64, i64)>,
    /// Added room: old frame it opens at, its new start, its length, and the clips that fill it.
    rooms: Vec<Room>,
    pub length: i64,
}
#[derive(Clone, Debug)]
struct Room {
    at: i64,
    new: i64,
    n: i64,
    clip: String,
    start: bool,
}

impl Layout {
    /// `last` is where the last clip ends, which can be later than the movie did before these edits.
    pub fn new(m: &Movie, edits: &[&Edit], last: i64) -> Result<Layout> {
        // Cut the movie at every place an edit names, then drop, reorder and open those parts.
        let mut marks = vec![0, last.max(m.length)];
        for e in edits {
            match e {
                Edit::Remove { from, to } => marks.extend([*from, *to]),
                Edit::Move { from, to, before } => marks.extend([*from, *to, *before]),
                Edit::Extend { clip, start, .. } => marks.push(edge(m, clip, *start)?),
                _ => {}
            }
        }
        marks.sort_unstable();
        marks.dedup();
        let index = |f: i64| marks.binary_search(&f).unwrap();
        let mut gone = vec![0i32; marks.len() + 1];
        for e in edits {
            if let Edit::Remove { from, to } = e {
                gone[index(*from)] += 1;
                gone[index(*to)] -= 1;
            }
        }
        let mut depth = 0;
        let removed: Vec<bool> = (0..marks.len()).map(|i| { depth += gone[i]; depth > 0 }).collect();
        let mut order: Vec<usize> = (0..marks.len() - 1).collect();
        for e in edits {
            if let Edit::Move { from, to, before } = e {
                let (a, b) = (index(*from), index(*to));
                let (moved, mut rest): (Vec<usize>, Vec<usize>) = order.iter().partition(|p| (a..b).contains(p));
                let spot = if *before == marks[marks.len() - 1] { rest.len() } else { rest.iter().position(|p| *p == index(*before)).unwrap_or(rest.len()) };
                rest.splice(spot..spot, moved);
                order = rest;
            }
        }
        let mut extends: Vec<(i64, &str, bool, i64)> = Vec::new();
        for e in edits {
            if let Edit::Extend { clip, start, frames } = e {
                let at = edge(m, clip, *start)?;
                let same = extends.iter_mut().find(|x| x.0 == at && x.2 == *start && m.group(x.1).iter().any(|c| word(c, "id") == clip.as_str()));
                match same {
                    Some(x) => x.3 += frames,
                    None => extends.push((at, clip, *start, *frames)),
                }
            }
        }
        let (mut now, mut pieces, mut rooms) = (0, Vec::new(), Vec::new());
        for p in order {
            let (a, b) = (marks[p], marks[p + 1]);
            // Room at a start goes before its part, and room at an end goes after it.
            let mut open = |at: i64, start: bool, now: &mut i64| {
                for x in extends.iter().filter(|x| x.0 == at && x.2 == start) {
                    rooms.push(Room { at, new: *now, n: x.3, clip: x.1.to_string(), start });
                    *now += x.3;
                }
            };
            if removed[p] {
                continue;
            }
            open(a, true, &mut now);
            pieces.push((a, b, now));
            now += b - a;
            open(b, false, &mut now);
        }
        pieces.sort_unstable();
        if now == 0 {
            return Err("Together these changes would remove the whole movie".into());
        }
        Ok(Layout { pieces, rooms, length: now })
    }

    fn piece(&self, frame: i64) -> Option<usize> {
        let i = self.pieces.partition_point(|p| p.0 <= frame).checked_sub(1)?;
        (frame < self.pieces[i].1).then_some(i)
    }
    /// The new frame that shows what this old frame showed, or None when it was taken out.
    pub fn map(&self, frame: i64) -> Option<i64> {
        self.piece(frame).map(|i| self.pieces[i].2 + frame - self.pieces[i].0)
    }
    /// The parts of one clip's stay, in their new order.
    fn within(&self, r: &Run) -> Vec<Part> {
        let first = self.pieces.partition_point(|p| p.1 <= r.old.0);
        let mut list: Vec<Part> = self.pieces[first..].iter().enumerate().take_while(|(_, p)| p.0 < r.old.1)
            .map(|(i, p)| (p.0.max(r.old.0), p.1.min(r.old.1), p.2 + p.0.max(r.old.0) - p.0, first + i))
            .filter(|p| r.new <= p.2 && p.2 < r.new + r.n).collect();
        list.sort_unstable_by_key(|p| p.2);
        list
    }
    /// The parts of an old stretch in the new movie, joined where they still play together.
    pub fn stretch(&self, from: i64, to: i64) -> Vec<(i64, i64)> {
        let i = self.pieces.partition_point(|p| p.1 <= from);
        join(self.pieces[i..].iter().take_while(|p| p.0 < to).map(|p| (p.2 + from.max(p.0) - p.0, p.2 + to.min(p.1) - p.0)).collect())
    }
}

/// Stretches in order. Two that follow each other without a gap become one.
pub fn join(mut list: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    list.sort_unstable();
    let mut joined: Vec<(i64, i64)> = Vec::new();
    for s in list {
        match joined.last_mut().filter(|l| l.1 == s.0) {
            Some(l) => l.1 = s.1,
            None => joined.push(s),
        }
    }
    joined
}

fn edge(m: &Movie, clip: &str, start: bool) -> Result<i64> {
    let c = m.clip(clip).ok_or("That clip is not in this movie")?;
    Ok(if start { int(c, "at") } else { end(c) })
}

/// One continuous stay of a clip in the new movie.
struct Run {
    new: i64,
    n: i64,
    old: (i64, i64),
    piece: usize,
    room: (i64, i64),
}

pub struct Outcome {
    pub data: Value,
    pub layout: Layout,
    /// The clips with other settings or a time of their own, before cuts and added time move them. New words go by their edit.
    pub changed: HashMap<String, Clip>,
    /// The start, end and id of each part of a clip in the new movie, in order, by the id that the clip had.
    pub parts: HashMap<String, Vec<(i64, i64, String)>>,
    pub warnings: Vec<String>,
}

impl Outcome {
    /// The middle of the longest part of a clip that still plays in an old stretch: its old frame, its new one, and the id there.
    pub fn heard(&self, id: &str, from: i64, to: i64) -> Option<(i64, i64, &str)> {
        let (all, pieces) = (self.parts.get(id)?, &self.layout.pieces);
        pieces[pieces.partition_point(|p| p.1 <= from)..].iter().take_while(|p| p.0 < to).flat_map(|p| {
            let by = p.2 - p.0;
            let (a, b) = (p.0.max(from) + by, p.1.min(to) + by);
            all[all.partition_point(|q| q.1 <= a)..].iter().take_while(move |q| q.0 < b).map(move |q| (q.0.max(a), q.1.min(b), by, q.2.as_str()))
        }).max_by_key(|x| x.1 - x.0).map(|(a, b, by, id)| ((a + b) / 2 - by, (a + b) / 2, id))
    }
}

/// Apply edits to a movie and return a new one. The given movie is not changed.
pub fn apply(m: &Movie, edits: &[&Edit]) -> Result<Outcome> {
    let mut changed: HashMap<String, Clip> = HashMap::new();
    let mut deleted: HashSet<&str> = HashSet::new();
    let mut added: Vec<Clip> = Vec::new();
    let mut tracks: Vec<Value> = m.data["tracks"].as_array().cloned().unwrap_or_default();
    let mut spots: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    if edits.iter().any(|e| matches!(e, Edit::AddText { .. })) {
        for c in m.clips() {
            spots.entry(word(c, "track").into()).or_default().push((int(c, "at"), end(c)));
        }
    }
    // Loudness is written against where a clip was, so it goes before moves.
    let place = |e: &Edit| matches!(e, Edit::Shift { .. } | Edit::Lengthen { .. });
    for e in edits.iter().filter(|e| !place(e)).chain(edits.iter().filter(|e| place(e))) {
        e.check(m)?;
        match e {
            Edit::Delete { clips } => deleted.extend(clips.iter().map(String::as_str)),
            Edit::AddText { kind, from, frames, text } => {
                added.push(new_text(m, &mut tracks, &mut spots, kind, *from, *frames, text));
                changed.insert(e.json().to_string(), added[added.len() - 1].clone());
            }
            e if e.changes_time() => {}
            e => {
                for id in e.clip_ids() {
                    let c = changed.remove(id).unwrap_or_else(|| m.clip(id).unwrap().clone());
                    changed.insert(id.into(), e.touch(m, c)?);
                }
            }
        }
    }
    let time: Vec<&Edit> = edits.iter().copied().filter(|e| e.changes_time()).collect();
    // Several notes can each fit a new file and still be too much for it together.
    for e in edits {
        if let Edit::Replace { clip, asset } = e {
            let ids: HashSet<&str> = m.group(clip).iter().map(|c| word(c, "id")).collect();
            let more = |edge: bool| edits.iter().filter_map(|e| match e { Edit::Extend { clip, start, frames } if *start == edge && ids.contains(clip.as_str()) => Some(*frames), _ => None }).sum::<i64>();
            let (before, after) = (more(true), more(false));
            if before + after > 0 && !Edit::fits(m, clip, asset, before > 0, before + after) {
                return Err("The new media for a shot is too short to make that shot longer too".into());
            }
        }
    }
    let last = changed.values().map(end).max().unwrap_or(0);
    let layout = Layout::new(m, &time, last)?;
    let mut warnings = Vec::new();
    let mut clips: Vec<Value> = Vec::with_capacity(m.clips.len());
    let mut parts: HashMap<String, Vec<(i64, i64, String)>> = HashMap::new();
    let mut firsts: HashMap<&str, usize> = HashMap::new();
    let mut rebuilt: Vec<(&Clip, Vec<Run>)> = Vec::new();
    let base: Vec<Clip> = m.clips().filter(|c| !deleted.contains(word(c, "id"))).map(|c| changed.get(word(c, "id")).unwrap_or(c).clone()).chain(added).collect();
    let fills: Vec<(i64, HashSet<&str>, usize)> = layout.rooms.iter().enumerate()
        .map(|(i, r)| (r.at, m.group(&r.clip).iter().map(|c| word(c, "id")).collect(), i)).collect();
    for c in &base {
        let runs = runs(m, &layout, &fills, c);
        if !word(c, "group").is_empty() {
            if let Some(first) = runs.iter().map(|r| r.piece).min() {
                let e = firsts.entry(word(c, "group")).or_insert(first);
                *e = first.min(*e);
            }
        }
        rebuilt.push((c, runs));
    }
    let mut used: HashSet<String> = m.clips.keys().cloned().chain(tracks.iter().filter_map(|t| t["id"].as_str().map(str::to_string))).collect();
    for (c, runs) in rebuilt {
        if m.nested(c) && (runs.len() > 1 || runs.iter().any(|r| r.n != int(c, "n"))) {
            return Err("This change crosses a nested movie. Trim the nested movie or detach it first".into());
        }
        if m.locked(c) && !m.nested(c) && !(runs.len() == 1 && runs[0].new == int(c, "at") && runs[0].n == int(c, "n")) {
            return Err("A locked track crosses this change. Unlock it first".into());
        }
        for (i, r) in runs.iter().enumerate() {
            let mut next = build(m, &layout, c, r, &mut warnings);
            if i > 0 {
                let mut id = hash(&format!("{}/{}", word(c, "id"), r.old.0));
                while !used.insert(id.clone()) {
                    id = hash(&id);
                }
                next.insert("id".into(), json!(id));
            }
            if firsts.get(word(c, "group")).is_some_and(|f| *f != r.piece) {
                next.insert("group".into(), json!(hash(&format!("{}/{}", word(c, "group"), r.piece))));
            }
            for p in if keys(&next, "gain").len() > MOST_KEYS { divide(&next, m.rate) } else { vec![next] } {
                parts.entry(word(c, "id").into()).or_default().push((int(&p, "at"), end(&p), word(&p, "id").into()));
                clips.push(p.into());
            }
        }
    }
    parts.values_mut().for_each(|p| p.sort_unstable());
    let mut data = m.data.clone();
    data["clips"] = clips.into();
    data["tracks"] = tracks.into();
    if !time.is_empty() {
        around(m, &layout, &mut data)?;
    }
    Ok(Outcome { data, layout, changed, parts, warnings })
}

/// Studio takes 128 points on one clip. Past that, a sound becomes several clips that play without a break.
fn divide(c: &Clip, rate: Rate) -> Vec<Clip> {
    let (at, last) = (int(c, "at"), end(c));
    let (points, size) = (keys(c, "gain").to_vec(), MOST_KEYS - 8);
    let mut bare = c.clone();
    put_keys(&mut bare, "gain", vec![]);
    let mark = |i: usize| points.get(i * size).filter(|_| i > 0).map(|k| at + key_frame(k));
    (0..points.len().div_ceil(size)).map(|i| {
        let (a, b) = (mark(i).unwrap_or(at), mark(i + 1).unwrap_or(last));
        // One point more on each side gives the exact value at the seam.
        let near = &points[(i * size).saturating_sub(1)..((i + 1) * size + 1).min(points.len())];
        let mut whole = bare.clone();
        put_keys(&mut whole, "gain", near.to_vec());
        let mut part = trim(&whole, a, b, rate);
        if i > 0 {
            part.insert("id".into(), json!(hash(&format!("{}/part/{a}", word(c, "id")))));
        }
        part
    }).collect()
}

fn runs(m: &Movie, layout: &Layout, fills: &[(i64, HashSet<&str>, usize)], c: &Clip) -> Vec<Run> {
    let (at, last, on) = (int(c, "at"), end(c), m.runs_on(c));
    let first = layout.pieces.partition_point(|p| p.1 <= at);
    let mut list: Vec<Run> = layout.pieces[first..].iter().enumerate().take_while(|(_, p)| p.0 < last).map(|(i, p)| {
        let (a, b) = (at.max(p.0), last.min(p.1));
        Run { new: p.2 + a - p.0, n: b - a, old: (a, b), piece: first + i, room: (0, 0) }
    }).collect();
    if list.is_empty() {
        return list;
    }
    for (frame, ids, i) in fills {
        let room = &layout.rooms[*i];
        if ids.contains(word(c, "id")) {
            for r in &mut list {
                if room.start && r.old.0 == *frame {
                    r.room.0 += room.n;
                } else if !room.start && r.old.1 == *frame {
                    r.room.1 += room.n;
                }
            }
        } else if on && at < *frame && *frame < last {
            list.push(Run { new: room.new, n: room.n, old: (*frame, *frame), piece: usize::MAX, room: (0, 0) });
        }
    }
    list.sort_by_key(|r| r.new);
    let mut joined: Vec<Run> = Vec::new();
    for r in list {
        match joined.last_mut() {
            Some(l) if l.new + l.n == r.new && l.room.1 == 0 && r.room.0 == 0 && (on || l.old.1 == r.old.0) => {
                l.n += r.n;
                l.old = (l.old.0.min(r.old.0), l.old.1.max(r.old.1));
                l.piece = l.piece.min(r.piece);
                l.room.1 = r.room.1;
            }
            _ => joined.push(r),
        }
    }
    // A stretch of added room alone holds nothing of the clip.
    joined.retain(|r| r.piece != usize::MAX);
    joined.sort_by_key(|r| r.old.0);
    joined
}

fn build(m: &Movie, layout: &Layout, c: &Clip, r: &Run, warnings: &mut Vec<String>) -> Clip {
    let parts = layout.within(r);
    let still = parts.windows(2).all(|w| w[1].2 - w[1].0 == w[0].2 - w[0].0);
    if still && r.old.1 - r.old.0 == r.n {
        let mut out = trim(c, r.old.0 - r.room.0, r.old.1 + r.room.1, m.rate);
        out.insert("at".into(), json!(r.new - r.room.0));
        return out;
    }
    // The clip plays on across a change of time. Its start and its fades stay, and only its length differs.
    let mut out = trim(c, r.old.0 - r.room.0, r.old.1 + r.room.1, m.rate);
    let (start, full) = (r.new - r.room.0, r.n + r.room.0 + r.room.1);
    let mut n = full;
    if matches!(word(c, "kind"), "video" | "audio") && speed(c) > 0. {
        let most = ((m.spare(&out) + int(&out, "n") as f64 * speed(c) / m.rate.fps()) * m.rate.fps() / speed(c) + 1e-6).floor() as i64;
        if most < n {
            warnings.push(format!("The music ends {:.2} seconds early, because its recording is not long enough", m.rate.seconds(n - most)));
            n = most.max(1);
        }
    }
    out.insert("at".into(), json!(start));
    out.insert("n".into(), json!(n));
    if let Some(all) = c.get("keys").and_then(Value::as_object) {
        // An animated value stays with the moment it was made for.
        let moved: Map<String, Value> = all.keys().map(|name| {
            let mut whole = Clip::from_iter([("n".to_string(), json!(full)), ("keys".to_string(), json!({}))]);
            put_keys(&mut whole, name, follow_keys(c, name, &parts, start, layout));
            (name.clone(), crop_keys(&whole, name, 0, n).into())
        }).collect();
        out.insert("keys".into(), moved.into());
    }
    for k in FADES {
        if int(&out, k) > n {
            out.insert(k.into(), json!(n));
            if let Some(fx) = out.get_mut("fx").and_then(Value::as_object_mut) {
                fx.remove(k);
            }
        }
    }
    out
}

/// Markers, camera choices and nested movies follow the same layout.
fn around(m: &Movie, layout: &Layout, data: &mut Value) -> Result<()> {
    if let Some(list) = m.data["markers"].as_array() {
        let mut next: Vec<Value> = list.iter().filter_map(|k| {
            let at = k["at"].as_i64()?;
            let new = layout.map(at).or((at >= m.length).then_some(at + layout.length - m.length))?;
            let mut k = k.clone();
            k["at"] = json!(new);
            Some(k)
        }).collect();
        next.sort_by_key(|k| k["at"].as_i64());
        data["markers"] = next.into();
    }
    if let Some(cuts) = m.data["angles"]["cuts"].as_array() {
        let mut parts = layout.pieces.clone();
        parts.sort_by_key(|p| p.2);
        let at = |c: &Value| c["at"].as_i64().unwrap_or(0);
        let mut next: Vec<Value> = Vec::new();
        for (a, b, new) in parts {
            let i = cuts.partition_point(|c| at(c) <= a);
            let shown = cuts[i.saturating_sub(1)..].iter().take_while(|c| at(c) < b);
            for c in shown {
                if next.last().is_none_or(|l| l["track"] != c["track"]) {
                    let mut c = c.clone();
                    c["at"] = json!(if next.is_empty() { 0 } else { new + at(&c).max(a) - a });
                    next.push(c);
                }
            }
        }
        data["angles"]["cuts"] = next.into();
    }
    if let Some(list) = m.data["nests"].as_array() {
        for (i, n) in list.iter().enumerate() {
            let (at, length) = (n["at"].as_i64().unwrap_or(0), n["n"].as_i64().unwrap_or(0));
            let whole = layout.map(at).filter(|_| layout.stretch(at, at + length).iter().map(|s| s.1 - s.0).eq([length]));
            data["nests"][i]["at"] = json!(whole.ok_or("This change crosses a nested movie. Trim the nested movie or detach it first")?);
        }
    }
    Ok(())
}

/// A new title or caption with Studio's own starting look, on a graphics track with room for it.
fn new_text(m: &Movie, tracks: &mut Vec<Value>, spots: &mut HashMap<String, Vec<(i64, i64)>>, kind: &str, from: i64, n: i64, text: &str) -> Clip {
    let free = |t: &Value| {
        let id = t["id"].as_str().unwrap_or("");
        t["role"] == "title" && !flag(t, "locked") && !flag(t, "hidden") && !spots.get(id).is_some_and(|s| s.iter().any(|(a, b)| *a < from + n && from < *b))
    };
    let id = hash(&format!("{kind}/{from}/{n}/{text}"));
    // Later tracks are drawn on top, so only a track after every picture will show the words.
    let above = tracks.iter().rposition(|t| t["role"] == "picture").map_or(0, |i| i + 1);
    let track = tracks[above..].iter().find(|t| free(t)).and_then(|t| t["id"].as_str()).map(str::to_string).unwrap_or_else(|| {
        let track = hash(&format!("track/{id}/{}", tracks.len()));
        let name = format!("Graphics {}", tracks.iter().filter(|t| t["role"] == "title").count() + 1);
        tracks.push(json!({"id": track, "name": name, "role": "title", "mute": false, "hidden": false, "locked": false, "solo": false, "gain": 0, "pan": 0}));
        track
    });
    spots.entry(track.clone()).or_default().push((from, from + n));
    let id = (0..).map(|i| if i == 0 { id.clone() } else { hash(&format!("{id}{i}")) }).find(|i| !m.clips.contains_key(i) && !spots.contains_key(&format!("#{i}"))).unwrap();
    spots.insert(format!("#{id}"), vec![]);
    let (w, h, caption) = (m.data["width"].as_f64().unwrap_or(1920.), m.data["height"].as_f64().unwrap_or(1080.), kind == "caption");
    let px = |v: f64| v.round() as i64;
    let v = json!({"id": id, "kind": kind, "track": track, "at": from, "n": n, "text": text, "color": "#FFFFFF",
        "size": px(h * if caption { 0.043 } else { 0.086 }).max(4), "font": if caption { "Sans" } else { "Bold" }, "align": "center",
        "background": "#000000", "backgroundOpacity": if caption { 0.72 } else { 0. },
        "x": px(w * 0.06), "y": px(h * if caption { 0.80 } else { 0.37 }), "w": px(w * 0.88), "h": px(h * if caption { 0.135 } else { 0.26 })});
    v.as_object().unwrap().clone()
}
