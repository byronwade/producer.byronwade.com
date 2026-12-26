//! Preproduction from a script: read it, break it down, compare versions and draft shots.
//! Everything here follows fixed rules and word lists. No model reads the story, so results are
//! suggestions with their source words, and a person decides.
pub mod breakdown;
pub mod cues;
pub mod changes;
pub mod fdx;
pub mod lexicon;
pub mod matching;
pub mod model;
pub mod shots;
pub mod text;

use breakdown::{Correction, Item, CATEGORIES};
use cues::Answers;
use media_core::{media_file, Result};
use model::Script;
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Write, path::Path};

pub const JOBS: &[(&str, media_core::Job)] =
    &[("script-parse", parse), ("script-breakdown", break_down), ("script-compare", changes::run), ("script-shots", shots::run)];

pub(crate) const NOTE: &str = "Suggestions from word lists and fixed rules, not from understanding the story. Check them against the script.";

/// The text, and a warning when some of it could not be read.
fn decode(bytes: &[u8]) -> Result<(String, Option<String>)> {
    let wide = |b: &[u8], join: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.chunks_exact(2).map(|c| join([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units) + if b.len() % 2 == 1 { "\u{fffd}" } else { "" }
    };
    let mut unclear = None;
    let text = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => match std::str::from_utf8(bytes) {
            Ok(t) => t.to_string(),
            // A few bad characters in a newer file must not change how all the others are read.
            Err(_) if unicode_evidence(bytes).is_gt() => String::from_utf8_lossy(bytes).into_owned(),
            Err(_) => {
                if unicode_evidence(bytes).is_eq() && bytes.utf8_chunks().any(|c| !c.valid().is_ascii()) {
                    unclear = Some("The accented letters in this file could be read in two ways. Check them, or save the script as UTF-8.".to_string());
                }
                // Older Windows programs. The other bytes are the same as in Unicode.
                const HIGH: [char; 32] = [
                    '€', '\u{fffd}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{fffd}', 'Ž', '\u{fffd}', '\u{fffd}', '‘', '’', '“', '”', '•',
                    '–', '—', '˜', '™', 'š', '›', 'œ', '\u{fffd}', 'ž', 'Ÿ',
                ];
                bytes.iter().map(|b| if (0x80..0xa0).contains(b) { HIGH[*b as usize - 0x80] } else { *b as char }).collect()
            }
        },
    };
    if text.contains('\0') {
        return Err("This file is not a text script".into());
    }
    // Very old Mac files end lines with a carriage return only.
    let text = if text.contains('\n') { text } else { text.replace('\r', "\n") };
    let damage = text.find('\u{fffd}').map(|i| {
        let line = text[..i].matches('\n').count() + 1;
        format!("Some characters in this file are damaged and show as \u{fffd}. The first is on line {line}.")
    });
    Ok((text, damage.or(unclear)))
}

/// Accents in an older encoding stand alone. In UTF-8 they come in groups that are hard to hit by chance.
fn unicode_evidence(bytes: &[u8]) -> std::cmp::Ordering {
    let (mut good, mut bad, mut read) = (0, 0, 0);
    for part in bytes.utf8_chunks() {
        good += part.valid().chars().filter(|c| !c.is_ascii()).count();
        read += part.valid().len() + part.invalid().len();
        match part.invalid() {
            [] => {}
            // The first half of an accent, where the file was cut off.
            [b] if *b >= 0xc2 && read == bytes.len() => {}
            [_] => bad += 1,
            _ => good += 1,
        }
    }
    good.cmp(&bad)
}

pub fn parse_bytes(bytes: &[u8], format: &str) -> Result<Script> {
    parse_with(bytes, format, &Answers::default())
}

/// Read a script with a person's answers about names in capitals.
pub fn parse_with(bytes: &[u8], format: &str, answers: &Answers) -> Result<Script> {
    if bytes.starts_with(b"%PDF") {
        return Err("PDF pages cannot be read yet. Export the script as Fountain, Final Draft or text.".into());
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err("This is a word processor or archive file. Export the script as Fountain, Final Draft or text.".into());
    }
    let (source, damage) = decode(bytes)?;
    if source.trim().is_empty() {
        return Err("This script is empty".into());
    }
    let head = source.trim_start();
    let format = match format {
        _ if head.starts_with("<?xml") || head.starts_with("<FinalDraft") => "fdx",
        "fdx" => return Err("This file is not a Final Draft script".into()),
        // A text file that uses Fountain's own marks is Fountain.
        "txt" | "text" | "auto" | "" => if text::is_fountain(&source) { "fountain" } else { "text" },
        f => f,
    };
    let mut script = match format {
        "fdx" => fdx::read(&source, answers)?,
        "fountain" => text::read(&source, text::Dialect::Fountain, answers),
        "text" => text::read(&source, text::Dialect::Plain, answers),
        "markdown" => text::read(&source, text::Dialect::Markdown, answers),
        f => return Err(format!("Unknown format {f}. Use fountain, fdx, text or markdown")),
    };
    if script.scenes.is_empty() {
        return Err("No script text was found in this file".into());
    }
    script.warnings.extend(damage);
    script.names = answers.clone();
    Ok(script)
}

/// Earlier answers about names in capitals, and those of this job on top.
fn answers(config: &Value, before: &Answers) -> Result<Answers> {
    let mut all = before.clone();
    if !config["names"].is_null() {
        known_keys(&config["names"], &["speakers", "places"], "names")?;
        let new: Answers = serde_json::from_value(config["names"].clone()).map_err(|_| "names must hold lists of names: speakers and places")?;
        if let Some(n) = new.speakers.iter().find(|n| new.places.iter().any(|p| cues::key(p) == cues::key(n))) {
            return Err(format!("\"{n}\" is in both speakers and places. Choose one."));
        }
        all.add(new);
    }
    Ok(all)
}

/// Read a script file. The answers given for an earlier version still hold.
pub(crate) fn load(config: &Value, key: &str, before: &Answers) -> Result<Script> {
    let path = media_file(&config[key]).map_err(|_| "Select an existing local script file".to_string())?;
    let size = std::fs::metadata(&path).map_err(|e| format!("Cannot read the script: {e}"))?.len();
    let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // Far more than any script, and still within the memory of a small PC. Final Draft's own
    // marks take up most of its files.
    let limit = if ending == "fdx" { 8 } else { 4 };
    if size > limit << 20 {
        return Err(format!("This file is too large to be a script. The limit is {limit} MB."));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("Cannot read the script: {e}"))?;
    let format = match &config["format"] {
        Value::Null => "auto",
        v => v.as_str().ok_or("format must be auto, fountain, fdx, text or markdown")?,
    };
    let format = match (format, ending.as_str()) {
        ("auto", "fountain" | "spmd") => "fountain",
        ("auto", "md" | "markdown") => "markdown",
        ("auto", "fdx") => "fdx",
        (f, _) => f,
    };
    let mut script = parse_with(&bytes, format, &answers(config, before)?)?;
    match &config["narrator"] {
        Value::Null => {}
        v => narrate(&mut script, v.as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or("narrator must be a name")?),
    }
    Ok(script)
}

/// In a video script without cues, the paragraphs are what the presenter says and the brackets are pictures.
fn narrate(script: &mut Script, name: &str) {
    for s in script.scenes.iter_mut().filter(|s| s.setting.is_none()) {
        for e in s.elements.iter_mut().filter(|e| e.kind == model::Kind::Action && !e.text.starts_with(['[', '('])) {
            (e.kind, e.speaker) = (model::Kind::Dialogue, Some(name.into()));
        }
    }
    model::summarize(script);
}

/// The script and result that an earlier job left behind.
pub(crate) fn earlier(value: &Value) -> Result<Option<(Script, Value)>> {
    if value.is_null() {
        return Ok(None);
    }
    let receipt = media_file(value).map_err(|_| "Select the receipt.json of an earlier script job".to_string())?;
    let bad = |_| "That earlier result cannot be read".to_string();
    let read = |p: &Path| std::fs::read(p).map_err(|_| "The earlier result is incomplete. Its script.json is missing.".to_string());
    let result: Value = serde_json::from_slice(&read(&receipt)?).map_err(bad)?;
    let script = serde_json::from_slice(&read(&receipt.with_file_name("script.json"))?).map_err(bad)?;
    Ok(Some((script, result)))
}

/// The last step of every job, so that a job that fails leaves nothing behind.
pub(crate) fn save(output: &Path, script: &Script) -> Result<()> {
    let text = serde_json::to_vec(script).map_err(|e| e.to_string())?;
    let file = std::fs::File::create_new(output.join("script.json")).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => "This folder already holds a script.json. Use a new folder.".to_string(),
        _ => format!("Cannot save the script: {e}"),
    })?;
    (&file).write_all(&text).map_err(|e| format!("Cannot save the script: {e}"))
}

pub(crate) fn corrections(result: &Value) -> Result<Vec<Correction>> {
    match &result["corrections"] {
        Value::Null => Ok(vec![]),
        v => serde_json::from_value(v.clone()).map_err(|_| "The corrections of that earlier result cannot be read".into()),
    }
}

/// Settings a person gave, checked so that a typing mistake is never ignored.
pub(crate) fn known_keys(value: &Value, keys: &[&str], what: &str) -> Result<()> {
    let map = value.as_object().ok_or(format!("{what} must be an object"))?;
    match map.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("{what} cannot use \"{k}\". Use: {}", keys.join(", "))),
        None => Ok(()),
    }
}

fn parse(output: &Path, config: &Value) -> Result<Value> {
    let previous = earlier(&config["previous"])?;
    let mut script = load(config, "file", &previous.as_ref().map(|p| p.0.names.clone()).unwrap_or_default())?;
    let (mut fixes, mut list) = (vec![], Value::Null);
    if let Some((old, result)) = previous {
        matching::inherit(&old, &mut script);
        (fixes, list) = (corrections(&result)?, shots::carried(result));
    }
    let mut result = serde_json::to_value(&script).map_err(|e| e.to_string())?;
    result.as_object_mut().unwrap().remove("retired");
    // Not used here, but the next job needs them.
    (result["corrections"], result["shot_list"]) = (json!(fixes), list);
    result["preset"] = json!("script-parse");
    result["file"] = config["file"].clone();
    result["eighths"] = json!(script.scenes.iter().map(|s| s.eighths).sum::<usize>());
    save(output, &script)?;
    Ok(result)
}

fn break_down(output: &Path, config: &Value) -> Result<Value> {
    let least = match &config["confidence"] {
        Value::Null => "low",
        v => v.as_str().filter(|c| ["low", "medium", "high"].contains(c)).ok_or("confidence must be low, medium or high")?,
    };
    let previous = earlier(&config["previous"])?;
    let mut script = load(config, "file", &previous.as_ref().map(|p| p.0.names.clone()).unwrap_or_default())?;
    let (mut fixes, mut list) = (vec![], Value::Null);
    if let Some((old, result)) = previous {
        matching::inherit(&old, &mut script);
        (fixes, list) = (corrections(&result)?, shots::carried(result));
    }
    breakdown::correct(&script, &mut fixes, &config["corrections"])?;
    let mut found = breakdown::build(&script, &fixes);
    let mut hidden = 0;
    for items in &mut found.scenes {
        let before = items.len();
        items.retain(|i| i.status != "suggested" || breakdown::rank(&i.confidence) >= breakdown::rank(least));
        hidden += before - items.len();
    }
    let totals = totals(&script, &found.scenes);
    let counts: BTreeMap<&str, usize> = CATEGORIES.iter().map(|c| (*c, totals.iter().filter(|t| t["category"] == *c).count())).collect();
    let scenes: Vec<Value> = script
        .scenes
        .iter()
        .zip(&found.scenes)
        .map(|(s, items)| {
            json!({"scene": s.id, "number": s.number, "heading": s.heading, "line": s.line, "end_line": s.end_line, "setting": s.setting,
                "place": s.place, "time": s.time, "eighths": s.eighths, "omitted": s.omitted, "items": items})
        })
        .collect();
    save(output, &script)?;
    Ok(json!({"preset": "script-breakdown", "file": config["file"], "note": NOTE, "scenes": scenes, "totals": totals, "counts": counts,
        "corrections": fixes, "shot_list": list, "unplaced_corrections": found.unplaced, "hidden_low_confidence": hidden, "warnings": script.warnings, "unsure": script.unsure, "names": script.names}))
}

/// Each thing once, with the scenes that need it.
fn totals(script: &Script, scenes: &[Vec<Item>]) -> Vec<Value> {
    let mut all: BTreeMap<(usize, String), (String, Vec<&str>, bool)> = BTreeMap::new();
    for (s, items) in script.scenes.iter().zip(scenes) {
        for i in items {
            let order = CATEGORIES.iter().position(|c| *c == i.category).unwrap_or(CATEGORIES.len());
            let entry = all.entry((order, i.name.to_lowercase())).or_insert_with(|| (i.name.clone(), vec![], false));
            if entry.1.last() != Some(&s.id.as_str()) {
                entry.1.push(&s.id);
            }
            entry.2 |= i.status != "suggested";
        }
    }
    all.into_iter().map(|((c, _), (name, scenes, decided))| json!({"category": CATEGORIES[c], "name": name, "scenes": scenes, "decided": decided})).collect()
}
