//! Plain word matching for short descriptions. It knows the words listed here and nothing else.
use crate::hits::{MATERIALS, SURFACES as GROUND};
use serde_json::{json, Map, Value};

/// Each word sets one field to a value.
type Entry = (&'static str, &'static str, f64, &'static str);

const SOUNDS: &[(&str, &str)] = &[
    ("footstep", "footstep"), ("step", "footstep"), ("walk", "footstep"), ("run", "footstep"), ("boot", "footstep"), ("shoe", "footstep"),
    ("impact", "impact"), ("hit", "impact"), ("knock", "impact"), ("bang", "impact"), ("thud", "impact"), ("drop", "impact"), ("punch", "impact"), ("slam", "impact"), ("clink", "impact"),
    ("cloth", "cloth"), ("fabric", "cloth"), ("rustle", "cloth"), ("jacket", "cloth"), ("sleeve", "cloth"),
    ("whoosh", "whoosh"), ("swish", "whoosh"), ("swing", "whoosh"), ("swoosh", "whoosh"),
];

const SURFACES: &[(&str, &str)] = &[
    ("wood", "wood"), ("floorboard", "wood"), ("door", "wood"), ("table", "wood"), ("concrete", "concrete"), ("street", "concrete"), ("sidewalk", "concrete"), ("pavement", "concrete"),
    ("stone", "stone"), ("tile", "tile"), ("gravel", "gravel"), ("path", "gravel"), ("grass", "grass"), ("lawn", "grass"), ("leaves", "grass"), ("snow", "snow"), ("metal", "metal"), ("steel", "metal"),
    ("carpet", "carpet"), ("rug", "carpet"), ("water", "water"), ("puddle", "water"), ("glass", "glass"), ("body", "soft"), ("punch", "soft"), ("soft", "soft"),
];

const SHADES: &[Entry] = &[
    ("heavy", "weight", 0.85, ""), ("big", "weight", 0.85, ""), ("boot", "weight", 0.7, ""), ("light", "weight", 0.2, ""), ("small", "weight", 0.2, ""), ("soft", "weight", 0.25, ""), ("quiet", "weight", 0.2, ""),
    ("close", "distance", 0.6, ""), ("near", "distance", 0.8, ""), ("distant", "distance", 12., ""), ("far", "distance", 12., ""), ("away", "distance", 8., ""),
];

const SCENES: &[(&str, &str)] = &[
    ("room", "room"), ("quiet", "room"), ("bedroom", "room"), ("house", "room"), ("wind", "wind"), ("breeze", "wind"), ("gust", "wind"), ("storm", "wind"), ("storm", "rain"), ("rain", "rain"), ("drizzle", "rain"), ("shower", "rain"),
    ("air", "air"), ("conditioning", "air"), ("conditioner", "air"), ("vent", "air"), ("office", "air"), ("fan", "air"), ("traffic", "traffic"), ("city", "traffic"), ("street", "traffic"), ("road", "traffic"), ("highway", "traffic"),
    ("surf", "surf"), ("beach", "surf"), ("ocean", "surf"), ("sea", "surf"), ("wave", "surf"),
];

const STRENGTHS: &[(&str, f64)] = &[("light", 0.2), ("gentle", 0.2), ("soft", 0.2), ("quiet", 0.2), ("drizzle", 0.1), ("breeze", 0.2), ("steady", 0.5), ("heavy", 0.9), ("strong", 0.9), ("busy", 0.9), ("rough", 0.9), ("storm", 0.9)];

fn split(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Whether a word is this entry, or a simple ending of it.
fn is(word: &str, entry: &str) -> bool {
    word.strip_prefix(entry).is_some_and(|rest| matches!(rest, "" | "s" | "es" | "y" | "ing" | "en" | "ning" | "ping" | "ting" | "ming" | "ier" | "er" | "steps"))
}

fn small(word: &str) -> bool {
    matches!(word, "a" | "an" | "the" | "of" | "on" | "in" | "at" | "with" | "and" | "to" | "some" | "sound" | "sounds" | "by" | "from")
}

/// Settings for one foley sound, and the words that meant nothing. `kind` is the sound when it is already chosen by hand.
pub fn sound(text: &str, kind: Option<&str>) -> (Map<String, Value>, Vec<String>) {
    let (mut out, mut lost, mut surfaces) = (Map::new(), Vec::new(), Vec::new());
    for w in split(text) {
        let named = SOUNDS.iter().find(|e| is(&w, e.0));
        let surface = SURFACES.iter().find(|e| is(&w, e.0));
        let shade = SHADES.iter().find(|e| is(&w, e.0));
        if let Some(e) = named {
            out.entry("kind").or_insert(e.1.into());
        }
        if let Some(e) = surface {
            surfaces.push(e);
        }
        if let Some(e) = shade {
            out.entry(e.1).or_insert(e.2.into());
        }
        if named.is_none() && surface.is_none() && shade.is_none() && !small(&w) {
            lost.push(w);
        }
    }
    // "Soft" and "punch" say what was struck only when nothing else does.
    surfaces.sort_by_key(|e| matches!(e.0, "soft" | "punch"));
    let kind = kind.or(out.get("kind").and_then(Value::as_str)).unwrap_or("footstep");
    let fits = |e: &&&(&str, &str)| if kind == "impact" { MATERIALS.contains(&e.1) } else { GROUND.contains(&e.1) };
    match surfaces.iter().find(fits) {
        Some(e) => {
            out.insert("surface".into(), e.1.into());
        }
        None => lost.extend(surfaces.iter().filter(|e| !matches!(e.0, "soft" | "punch")).map(|e| e.0.to_owned())),
    }
    (out, lost)
}

/// Ambience layers, and the words that meant nothing. A strength word belongs to the next scene named.
pub fn scene(text: &str) -> (Vec<Value>, Vec<String>) {
    let (mut out, mut lost, mut strength): (Vec<Value>, _, _) = (Vec::new(), Vec::new(), None);
    for w in split(text) {
        let force = STRENGTHS.iter().find(|e| is(&w, e.0)).map(|e| e.1);
        strength = force.or(strength);
        let mut known = force.is_some();
        for e in SCENES.iter().filter(|e| is(&w, e.0)) {
            // "Quiet" describes another scene unless it is the only word.
            if w == "quiet" && split(text).len() > 1 {
                continue;
            }
            known = true;
            if !out.iter().any(|l| l["scene"] == e.1) {
                out.push(json!({"scene": e.1, "strength": strength.unwrap_or(0.5)}));
            }
        }
        if known && force.is_none() {
            strength = None;
        }
        if !known && !small(&w) {
            lost.push(w);
        }
    }
    (out, lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_become_settings() {
        let (s, lost) = sound("Heavy boots on gravel, far away", None);
        assert_eq!((s["kind"].as_str(), s["surface"].as_str(), s["weight"].as_f64(), s["distance"].as_f64()), (Some("footstep"), Some("gravel"), Some(0.85), Some(12.)));
        assert!(lost.is_empty(), "{lost:?}");
        let (l, lost) = scene("heavy rain on a busy street with a purple breeze");
        assert_eq!(l, vec![json!({"scene": "rain", "strength": 0.9}), json!({"scene": "traffic", "strength": 0.9}), json!({"scene": "wind", "strength": 0.2})]);
        assert_eq!(lost, ["purple"]);
        assert!(scene("a purple elephant").0.is_empty());
    }
}
