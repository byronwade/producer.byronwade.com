//! A film plan is data: checked field by field against the library, never code. This turns one into exact frames.
use crate::{cues, tempo::Tempo, Result};
use media_core::{number, round};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::PathBuf, sync::LazyLock};

pub static LIBRARY: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../../studio-ui/codefilm/library.json")).expect("the library is valid JSON"));

const LONGEST: f64 = 600.;
const MOST_SHOTS: usize = 80;

pub struct Picture {
    pub id: String,
    pub path: PathBuf,
    pub kind: &'static str,
}

pub struct Film {
    /// What the drawing page receives. Pictures appear in it by content, never by path.
    pub page: Value,
    pub pictures: Vec<Picture>,
    pub tempo: Tempo,
    pub bars: f64,
    pub seconds: f64,
    pub fps: f64,
    pub frames: usize,
    pub width: usize,
    pub height: usize,
    pub score: Value,
    /// Where each cut falls, in bars, before it is moved to a whole frame.
    pub cuts: Vec<f64>,
}

pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Refuse names we do not know, so a typing mistake is never quietly ignored.
pub fn only(value: &Value, what: &str, names: &[&str]) -> Result<()> {
    let map = value.as_object().ok_or_else(|| format!("{what} must be a set of named values"))?;
    match map.keys().find(|k| !names.contains(&k.as_str())) {
        Some(k) => Err(format!("{what} has no setting called \"{}\". Use: {}", short(k), names.join(", "))),
        None => Ok(()),
    }
}
fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(40).collect()
}
fn keys(value: &Value) -> Vec<&str> {
    value.as_object().map(|m| m.keys().map(String::as_str).collect()).unwrap_or_default()
}
fn one_of(value: &Value, what: &str, names: &[&str]) -> Result<String> {
    value.as_str().filter(|v| names.contains(v)).map(Into::into).ok_or_else(|| format!("{what} must be one of: {}", names.join(", ")))
}
fn color(value: &Value, what: &str) -> Result<String> {
    let text = value.as_str().unwrap_or_default().to_ascii_lowercase();
    if text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(text)
    } else {
        Err(format!("{what} must be a color such as #1a2b3c"))
    }
}
/// Plain printable words of a sensible length. Control and direction marks could hide or reorder text.
pub fn words(value: &Value, what: &str, max: usize, empty: bool) -> Result<Value> {
    let text = value.as_str().ok_or_else(|| format!("{what} must be text"))?.trim();
    let count = text.chars().count();
    if text.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')) {
        return Err(format!("{what} has a hidden character in it. Type it again"));
    }
    if count > max {
        return Err(format!("{what} has {count} characters. The most is {max}"));
    }
    if count == 0 && !empty {
        return Err(format!("{what} is empty"));
    }
    Ok(text.into())
}

struct Reader {
    pictures: Vec<Picture>,
}

impl Reader {
    fn picture(&mut self, value: &Value, what: &str) -> Result<Value> {
        let path = media_core::media_file(value).map_err(|_| format!("{what} must be a picture file on this computer"))?;
        let mut file = File::open(&path).map_err(|e| media_core::plain(&path, &e))?;
        if file.metadata().map_err(|e| media_core::plain(&path, &e))?.len() > 80 << 20 {
            return Err(format!("{what} is larger than 80 MB. Use a smaller copy"));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| media_core::plain(&path, &e))?;
        let kind = match &bytes[..] {
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            [0xff, 0xd8, 0xff, ..] => "image/jpeg",
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
            _ => return Err(format!("{what} must be a PNG, JPEG or WebP picture")),
        };
        let id = hash(&bytes);
        if !self.pictures.iter().any(|p| p.id == id) {
            if self.pictures.len() == 40 {
                return Err("A film can use up to 40 pictures".into());
            }
            self.pictures.push(Picture { id: id.clone(), path, kind });
        }
        Ok(id.into())
    }

    /// One value against its entry in the library.
    fn value(&mut self, given: Option<&Value>, rule: &Value, what: &str) -> Result<Value> {
        let kind = rule["type"].as_str().unwrap_or_default();
        let given = match (given, rule.get("default")) {
            (None | Some(Value::Null), Some(other)) => return Ok(other.clone()),
            (None | Some(Value::Null), None) => return Err(format!("{what} is missing")),
            (Some(v), _) => v,
        };
        let limits = || (rule["low"].as_f64().unwrap_or(0.), rule["high"].as_f64().unwrap_or(0.));
        match kind {
            "text" => words(given, what, rule["max"].as_u64().unwrap_or(40) as usize, rule.get("default").is_some()),
            "choice" => {
                let names: Vec<_> = rule["of"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                one_of(given, what, &names).map(Into::into)
            }
            "number" | "whole" => {
                let (low, high) = limits();
                let n = given.as_f64().filter(|n| (low..=high).contains(n) && (kind == "number" || n.fract() == 0.));
                n.map(|_| given.clone()).ok_or_else(|| format!("{what} must be a {} from {low} to {high}", if kind == "whole" { "whole number" } else { "number" }))
            }
            "flag" => given.is_boolean().then(|| given.clone()).ok_or_else(|| format!("{what} must be true or false")),
            "color" => match given.as_str() {
                Some(name) if LIBRARY["grounds"].as_array().is_some_and(|g| g.iter().any(|x| x == name)) => Ok(given.clone()),
                _ => color(given, what).map(Into::into),
            },
            "picture" => self.picture(given, what),
            "list" => {
                let list = given.as_array().ok_or_else(|| format!("{what} must be a list"))?;
                let (min, max) = (rule["min"].as_u64().unwrap_or(0) as usize, rule["max"].as_u64().unwrap_or(1) as usize);
                if !(min..=max).contains(&list.len()) {
                    return Err(if min == max { format!("{what} needs {min} items") } else { format!("{what} needs {min} to {max} items") });
                }
                list.iter().enumerate().map(|(i, v)| self.value(Some(v), &rule["of"], &format!("{what}, item {}", i + 1))).collect()
            }
            "group" => self.group(given, &rule["fields"], what),
            _ => unreachable!("the library has an unknown type"),
        }
    }

    fn group(&mut self, given: &Value, rules: &Value, what: &str) -> Result<Value> {
        only(given, what, &keys(rules))?;
        let mut out = Map::new();
        for (name, rule) in rules.as_object().into_iter().flatten() {
            out.insert(name.clone(), self.value(given.get(name), rule, &format!("{what}: {name}"))?);
        }
        Ok(out.into())
    }
}

/// The same number for the same words, on every computer.
pub fn seed_of(seed: u64, name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5 ^ seed as u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

fn size(plan: &Value) -> Result<(usize, usize)> {
    match &plan["format"] {
        Value::Null => Ok((1920, 1080)),
        Value::String(name) => {
            let known = &LIBRARY["formats"][name];
            let side = |i: usize| known[i].as_u64().map(|v| v as usize);
            side(0).zip(side(1)).ok_or_else(|| format!("format must be one of: {}, or a width and height", keys(&LIBRARY["formats"]).join(", ")))
        }
        custom => {
            only(custom, "format", &["width", "height"])?;
            let side = |name| number(custom, name, 0., 240., 3840.).ok().filter(|v| v % 2. == 0. && *v > 0.);
            match (side("width"), side("height")) {
                (Some(w), Some(h)) if w * h <= 3840. * 2160. && (0.4..=2.6).contains(&(w / h)) => Ok((w as usize, h as usize)),
                _ => Err("A format needs an even width and height from 240 to 3840, no longer than 2.6 to 1".into()),
            }
        }
    }
}

pub fn compile(plan: &Value) -> Result<Film> {
    only(plan, "The film", &["version", "title", "format", "fps", "tempo", "theme", "seed", "score", "finish", "shots"])?;
    if !plan["version"].is_null() && plan["version"] != 1 {
        return Err("This film plan was made for a newer version of Studio".into());
    }
    let title = words(&plan["title"], "The film's title", 80, false)?;
    let (width, height) = size(plan)?;
    let fps = number(plan, "fps", 30., 12., 60.)?;
    if ![12., 24., 25., 30., 50., 60.].contains(&fps) {
        return Err("fps must be 12, 24, 25, 30, 50 or 60".into());
    }
    let seed = number(plan, "seed", 1., 0., u32::MAX as f64)?;
    if seed.fract() != 0. {
        return Err("seed must be a whole number".into());
    }
    let tempo = Tempo::read(&plan["tempo"])?;
    let theme = match &plan["theme"] {
        Value::Null => LIBRARY["themes"]["harbor"].clone(),
        Value::String(name) => LIBRARY["themes"].get(name).cloned().ok_or_else(|| format!("theme must be one of: {}, or five colors", keys(&LIBRARY["themes"]).join(", ")))?,
        own => own.clone(),
    };
    let mut colors = Map::new();
    let names = ["paper", "ink", "accent", "second", "third"];
    only(&theme, "The theme", &["about", "paper", "ink", "accent", "second", "third"])?;
    for name in names {
        colors.insert(name.into(), color(&theme[name], &format!("The theme's {name}"))?.into());
    }

    let list = plan["shots"].as_array().filter(|l| !l.is_empty()).ok_or("A film needs at least one shot")?;
    if list.len() > MOST_SHOTS {
        return Err(format!("A film can have up to {MOST_SHOTS} shots"));
    }
    let mut reader = Reader { pictures: Vec::new() };
    let (mut shots, mut cuts, mut bar) = (Vec::<Value>::new(), Vec::new(), 0.);
    let frame = |bar: f64| (tempo.seconds(bar) * fps).round() as usize;
    for (i, shot) in list.iter().enumerate() {
        let number_name = format!("Shot {}", i + 1);
        only(shot, &number_name, &["id", "recipe", "bars", "ground", "settings", "camera", "join"])?;
        let id = words(&shot["id"], &format!("{number_name}: id"), 40, false)?;
        if shots.iter().any(|s| s["id"] == id) {
            return Err(format!("Two shots are both called {id}. Each needs its own name"));
        }
        let what = format!("Shot {}", id);
        let recipe = one_of(&shot["recipe"], &format!("{what}: recipe"), &keys(&LIBRARY["recipes"]))?;
        let bars = number(shot, "bars", 1., 0.125, 32.).map_err(|_| format!("{what}: bars must be between 0.125 and 32"))?;
        let empty = json!({});
        let settings = if shot["settings"].is_null() { &empty } else { &shot["settings"] };
        let settings = reader.group(settings, &LIBRARY["recipes"][&recipe]["settings"], &what)?;
        fits(&what, &recipe, &settings)?;
        let ground = match &shot["ground"] {
            Value::Null => "paper".into(),
            g if g.as_str().is_some_and(|g| names.contains(&g)) => g.clone(),
            _ => return Err(format!("{what}: ground must be one of: {}", names.join(", "))),
        };
        let camera = match &shot["camera"] {
            Value::Null => json!({ "move": "push", "amount": 1 }),
            Value::String(_) => json!({ "move": shot["camera"], "amount": 1 }),
            c => c.clone(),
        };
        only(&camera, &format!("{what}: camera"), &["move", "amount"])?;
        let camera = json!({
            "move": one_of(&camera["move"], &format!("{what}: camera move"), &keys(&LIBRARY["moves"]))?,
            "amount": number(&camera, "amount", 1., 0., 2.).map_err(|e| format!("{what}: camera {e}"))?,
        });

        let (from, to) = (tempo.seconds(bar), tempo.seconds(bar + bars));
        let (start, end) = (frame(bar), frame(bar + bars));
        if end < start + 3 {
            return Err(format!("{what} is shorter than three frames"));
        }
        if to > LONGEST {
            return Err("A film can be up to 10 minutes long".into());
        }
        // A beat is counted from the shot's own start, so moving a shot never changes its picture.
        let step = 1. / tempo.beats_in(bar);
        let beats: Vec<f64> = (0..).map(|n| n as f64 * step).take_while(|b| *b < bars - 1e-9).map(|b| (tempo.seconds(bar + b) - from) * 1e6).map(|v| v.round() / 1e6).collect();
        let join = join(&shot["join"], &what, i, bar, step, &tempo, fps, start, end, shots.last())?;
        let count = beats.len() as f64;
        let mut page = json!({
            "id": id, "recipe": recipe, "settings": settings, "ground": ground, "camera": camera, "seed": seed_of(seed as u64, id.as_str().unwrap()),
            "start": start, "end": end, "seconds": ((to - from) * 1e6).round() / 1e6, "beats": beats, "join": join,
        });
        page["hits"] = cues::hits(&page, count);
        shots.push(page);
        bar += bars;
        cuts.push(bar);
    }
    cuts.pop();
    let frames = frame(bar);
    let finish = match &plan["finish"] {
        Value::Null => "none".to_string(),
        f => one_of(f, "finish", &keys(&LIBRARY["finishes"]))?,
    };
    let score = crate::score::settings(&plan["score"], seed as u64)?;
    let pictures: Vec<_> = reader.pictures.iter().map(|p| &p.id).collect();
    let page = json!({ "title": title, "width": width, "height": height, "fps": fps, "frames": frames, "seed": seed, "finish": finish, "theme": { "colors": colors }, "pictures": pictures, "shots": shots });
    Ok(Film { page, pictures: reader.pictures, bars: bar, seconds: tempo.seconds(bar), tempo, fps, frames, width, height, score, cuts })
}

/// Rules that involve more than one setting.
fn fits(what: &str, recipe: &str, settings: &Value) -> Result<()> {
    if recipe == "device" && settings["picture"].is_null() && settings["rows"].as_array().is_none_or(|r| r.len() < 2) {
        return Err(format!("{what} needs two to five rows, or a screenshot"));
    }
    if recipe == "chart" {
        let values = settings["values"].as_array().unwrap();
        if settings["mark"].as_u64().unwrap_or(0) as usize > values.len() {
            return Err(format!("{what}: mark points past the last value"));
        }
        if values.iter().all(|v| v["value"].as_f64() == Some(0.)) {
            return Err(format!("{what}: every value is zero, so there is nothing to show"));
        }
    }
    if recipe == "particles" && settings["form"] == "gather" && settings["caption"] == "" {
        return Err(format!("{what} needs a caption for the marks to gather into"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn join(given: &Value, what: &str, index: usize, bar: f64, step: f64, tempo: &Tempo, fps: f64, start: usize, end: usize, before: Option<&Value>) -> Result<Value> {
    let given = match given {
        Value::Null => return Ok(Value::Null),
        Value::String(_) => json!({ "kind": given }),
        g => g.clone(),
    };
    only(&given, &format!("{what}: join"), &["kind", "beats", "direction"])?;
    let kind = one_of(&given["kind"], &format!("{what}: join"), &keys(&LIBRARY["joins"]))?;
    if kind == "cut" {
        return Ok(Value::Null);
    }
    if index == 0 {
        return Err(format!("{what} is the first shot, so nothing comes before it to join"));
    }
    let direction = match &given["direction"] {
        Value::Null => "right".to_string(),
        d => one_of(d, &format!("{what}: join direction"), &["right", "left", "up", "down"])?,
    };
    let beats = number(&given, "beats", 1., 0.25, 8.).map_err(|e| format!("{what}: join {e}"))?;
    // Half before the beat and half after, so the change peaks on it.
    let long = (tempo.seconds(bar + beats * step) - tempo.seconds(bar)) * fps / 2.;
    let half = (long.round() as usize).max(1);
    let room = before.map_or(0, |b| {
        let used = b["join"]["to"].as_u64().unwrap_or(b["start"].as_u64().unwrap_or(0));
        start.saturating_sub(used as usize)
    });
    if half + 1 >= room || half * 2 > end - start {
        return Err(format!("{what}: the join lasts longer than the shots around it allow. Use fewer beats"));
    }
    Ok(json!({ "kind": kind, "direction": direction, "from": start - half, "to": start + half }))
}

impl Film {
    pub fn shots(&self) -> &[Value] {
        self.page["shots"].as_array().unwrap()
    }

    /// The same film at half the size, for a quick look. A small format stays as it is.
    pub fn halve(&mut self) {
        if self.width.min(self.height) >= 480 {
            (self.width, self.height) = (self.width / 4 * 2, self.height / 4 * 2);
            self.page["width"] = self.width.into();
            self.page["height"] = self.height.into();
        }
    }

    /// A table a person or an assistant can read.
    pub fn table(&self) -> Value {
        let mut bar = 0.;
        let ends = self.cuts.iter().copied().chain([self.bars]);
        self.shots().iter().zip(ends).map(|(s, end)| {
            let row = json!({
                "id": s["id"], "recipe": s["recipe"], "bar": round(bar + 1.), "bars": round(end - bar), "seconds": [round(self.tempo.seconds(bar)), round(self.tempo.seconds(end))],
                "frames": [s["start"], s["end"]], "join": s["join"]["kind"].as_str().unwrap_or("cut"),
            });
            bar = end;
            row
        }).collect()
    }

    /// How far each cut had to move to land on a whole frame, at most.
    pub fn rounding_ms(&self) -> f64 {
        self.cuts.iter().zip(&self.shots()[1..]).map(|(bar, s)| (self.tempo.seconds(*bar) - s["start"].as_f64().unwrap() / self.fps).abs() * 1000.).fold(0., f64::max)
    }
}
