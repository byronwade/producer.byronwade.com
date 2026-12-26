//! What the edit should contain: a script from Studio's script reader, or a short brief written as JSON.
use crate::{list, local_path, text, words, Result};
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, path::PathBuf};

#[derive(Default)]
pub struct Script {
    pub scenes: Vec<Scene>,
    pub lines: Vec<Line>,
    pub shots: Vec<Wanted>,
    pub titles: Vec<Title>,
    /// Names of people and places, as written.
    pub names: Vec<String>,
    /// Every word of the script, in lower case.
    pub vocabulary: HashSet<String>,
}
pub struct Scene {
    pub id: String,
    pub number: String,
    pub heading: String,
    pub line: Option<u64>,
    /// The script allows this scene to be cut together with others.
    pub intercut: bool,
}
pub struct Line {
    pub scene: Option<usize>,
    pub text: String,
    pub speaker: String,
    pub line: Option<u64>,
}
pub struct Wanted {
    pub scene: Option<usize>,
    pub id: String,
    pub number: String,
    pub text: String,
    pub line: Option<u64>,
    pub required: bool,
    pub files: Vec<PathBuf>,
    pub references: Vec<PathBuf>,
}
pub struct Title {
    pub scene: Option<usize>,
    pub text: String,
    pub line: Option<u64>,
}

impl Scene {
    pub fn name(&self) -> String {
        if self.heading.is_empty() { format!("scene {}", self.number) } else { format!("scene {} ({})", self.number, self.heading) }
    }
}
impl Wanted {
    pub fn name(&self) -> String {
        let n = if self.number.is_empty() { &self.id } else { &self.number };
        if self.text.is_empty() { format!("Shot {n}") } else { format!("Shot {n} ({})", self.text) }
    }
}

/// "012a" and "12A" name the same shot.
pub fn mark(s: &str) -> String {
    let s = words::one_form(s.trim()).to_uppercase();
    let t = s.trim_start_matches('0');
    if t.starts_with(|c: char| c.is_ascii_digit()) { t.into() } else { s }
}

pub fn name_of(v: &Value) -> String {
    v.as_str().map(|s| words::one_form(s.trim())).or_else(|| v.as_i64().map(|n| n.to_string())).unwrap_or_default()
}

/// The words on a card that the script asks for, such as SUPER: "Paris, 1943".
fn card(line: &str) -> Option<String> {
    const LEADS: &[&str] = &["SUPER", "SUPERIMPOSE", "TITLE", "TITLES", "TITLE CARD", "MAIN TITLE", "CHYRON", "ON SCREEN", "ON-SCREEN TEXT", "LOWER THIRD", "END TITLE", "CARD"];
    let (lead, rest) = line.trim().split_once([':', '\u{2013}', '\u{2014}'])?;
    if !LEADS.contains(&lead.trim().to_uppercase().as_str()) { return None }
    let rest = rest.trim();
    let quoted = rest.split(['"', '\u{201c}', '\u{201d}']).nth(1).filter(|s| !s.trim().is_empty());
    Some(quoted.unwrap_or(rest).trim().to_string()).filter(|s| !s.is_empty())
}

pub fn read(v: &Value, shots: &Value) -> Result<Script> {
    if !v.is_object() {
        return Err("script must be the JSON from Studio's script reader, or a brief with scenes, lines, shots or titles".into());
    }
    let mut s = Script::default();
    let mut raw: Vec<String> = Vec::new();
    for (i, row) in list(&v["scenes"], "scenes")?.iter().enumerate() {
        if row["omitted"] == true { continue }
        let number = name_of(&row["number"]);
        let id = Some(name_of(&row["id"])).filter(|x| !x.is_empty()).unwrap_or_else(|| if number.is_empty() { (i + 1).to_string() } else { number.clone() });
        let at = s.scenes.len();
        let mut intercut = row["intercut"] == true;
        let heading = text(row, "heading").to_string();
        for e in list(&row["elements"], "elements")? {
            let (kind, words) = (text(e, "kind"), text(e, "text"));
            if matches!(kind, "section" | "synopsis" | "note" | "page_break") { continue }
            raw.push(words.into());
            intercut |= kind != "dialogue" && words.to_uppercase().contains("INTERCUT");
            if matches!(kind, "dialogue" | "lyric") {
                s.lines.push(Line { scene: Some(at), text: words.into(), speaker: text(e, "speaker").into(), line: e["line"].as_u64() });
            } else if kind != "heading" {
                s.titles.extend(words.lines().filter_map(card).map(|t| Title { scene: Some(at), text: t, line: e["line"].as_u64() }));
            }
        }
        s.scenes.push(Scene { number: if number.is_empty() { (at + 1).to_string() } else { number }, id, heading, line: row["line"].as_u64(), intercut });
        within(&mut s, row, Some(at))?;
    }
    within(&mut s, v, None)?;
    // A drafted shot list holds suggestions, so its shots are required only where a person said so.
    let drafted = shots["shots"].is_array();
    let rows = if drafted { &shots["shots"] } else { shots };
    for row in list(rows, "shots")? { wanted(&mut s, row, None, !drafted)? }
    for c in list(&v["characters"], "characters")? {
        s.names.push(c["name"].as_str().or(c.as_str()).unwrap_or("").to_string());
    }
    s.names.extend(s.lines.iter().map(|l| l.speaker.clone()));
    for n in list(&v["names_to_spell"], "names_to_spell")? { s.names.push(n.as_str().unwrap_or("").to_string()) }
    raw.extend(s.lines.iter().map(|l| l.text.clone()).chain(s.titles.iter().map(|t| t.text.clone())).chain(s.scenes.iter().map(|x| x.heading.clone())).chain(s.shots.iter().map(|x| x.text.clone())).chain(s.names.iter().cloned()));
    for t in &raw {
        // A capital in the middle of a sentence marks a name.
        let mut start = true;
        for w in t.split_whitespace() {
            let clean = w.trim_matches(|c: char| !c.is_alphanumeric());
            let small = clean.chars().skip(1).any(char::is_lowercase);
            if !start && small && clean.starts_with(char::is_uppercase) { s.names.push(clean.into()) }
            start = w.ends_with(['.', '!', '?', ':', '"', '\u{201d}']);
        }
    }
    s.vocabulary = raw.iter().flat_map(|t| words::split(t)).collect();
    s.names.retain(|n| !n.trim().is_empty());
    s.names.sort();
    s.names.dedup();
    if s.lines.is_empty() && s.shots.is_empty() && s.titles.is_empty() && s.scenes.is_empty() {
        return Err("This script has no scenes, lines, shots or titles to check against".into());
    }
    Ok(s)
}

/// Lines, shots and titles written directly in a brief or in one of its scenes.
fn within(s: &mut Script, v: &Value, scene: Option<usize>) -> Result<()> {
    let place = |s: &Script, row: &Value| scene.or_else(|| find(&s.scenes, &name_of(&row["scene"])));
    for row in list(&v["lines"], "lines")? {
        let words = row.as_str().unwrap_or(text(row, "text")).trim().to_string();
        if words.is_empty() { return Err("Each line in the brief needs its text".into()) }
        s.lines.push(Line { scene: place(s, row), text: words, speaker: text(row, "speaker").into(), line: row["line"].as_u64() });
    }
    for row in list(&v["titles"], "titles")? {
        let words = row.as_str().unwrap_or(text(row, "text")).trim().to_string();
        if words.is_empty() { return Err("Each title in the brief needs its text".into()) }
        s.titles.push(Title { scene: place(s, row), text: words, line: row["line"].as_u64() });
    }
    for row in list(&v["shots"], "shots")? { wanted(s, row, scene, true)? }
    Ok(())
}

fn wanted(s: &mut Script, row: &Value, scene: Option<usize>, usual: bool) -> Result<()> {
    let (id, number) = (name_of(&row["id"]), name_of(&row["number"]));
    if id.is_empty() && number.is_empty() { return Err("Each shot in the brief needs an id or a number".into()) }
    let paths = |key: &str| -> Result<Vec<PathBuf>> {
        let v = &row[key];
        if v.is_string() { Ok(vec![local_path(v)?]) } else { list(v, key)?.iter().map(local_path).collect() }
    };
    let required = match &row["required"] { Value::Null => usual, v => v.as_bool().ok_or("required must be true or false")? };
    s.shots.push(Wanted { scene: scene.or_else(|| find(&s.scenes, &name_of(&row["scene"]))), id, number, text: text(row, "description").into(),
        line: row["line"].as_u64().or(row["lines"][0].as_u64()), required, files: paths("files")?, references: paths("reference")? });
    Ok(())
}

/// A scene by its ID first, then by its number.
pub fn find(scenes: &[Scene], name: &str) -> Option<usize> {
    if name.is_empty() { return None }
    let by: HashMap<_, _> = scenes.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    by.get(name).copied().or_else(|| scenes.iter().position(|s| mark(&s.number) == mark(name)))
}
