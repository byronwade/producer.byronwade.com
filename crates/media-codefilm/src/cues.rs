//! What happens inside each shot, and on which beat. The picture and the sound effects both read this list.
use serde_json::{json, Value};

/// Beats at which `n` things arrive, evenly and on a musical step, leaving the end of the shot still.
fn spread(n: usize, first: f64, beats: f64, share: f64, steps: &[f64]) -> Vec<f64> {
    let room = (beats * share - first).max(0.);
    let step = steps.iter().copied().find(|s| (n.max(2) - 1) as f64 * s <= room + 1e-9).unwrap_or(room / n.max(1) as f64);
    (0..n).map(|i| first + i as f64 * step).collect()
}

/// `sound` names a sound effect, or is empty for a silent moment.
pub fn hits(shot: &Value, count: f64) -> Value {
    let (set, beats) = (&shot["settings"], shot["beats"].as_array().unwrap());
    let seconds = shot["seconds"].as_f64().unwrap();
    let time = |beat: f64| {
        let i = (beat.floor() as usize).min(beats.len() - 1);
        let at = beats[i].as_f64().unwrap();
        let next = beats.get(i + 1).and_then(Value::as_f64).unwrap_or(seconds);
        // The last beat of a shot can be cut short, so its fraction uses the length of the one before.
        let long = if i + 1 < beats.len() || i == 0 { next - at } else { at - beats[i - 1].as_f64().unwrap() };
        ((at + (beat - i as f64) * long) * 1e6).round() / 1e6
    };
    let mut out = Vec::new();
    let mut add = |name: &str, beat: f64, sound: &str, level: f64| {
        let t = time(beat);
        if t < seconds {
            out.push(json!({ "name": name, "t": t, "sound": sound, "level": level }));
        }
    };
    let len = |name: &str| set[name].as_array().map_or(0, Vec::len);
    let said = |name: &str| set[name].as_str().is_some_and(|s| !s.is_empty());
    // Captions wait for the picture to be seen first.
    let caption = if count >= 6. { 2. } else if count >= 3. { 1. } else { 0. };
    match shot["recipe"].as_str().unwrap() {
        "type" => {
            let swap = set["style"] == "swap";
            let share = if swap { 0.8 } else { 0.55 };
            for (i, b) in spread(len("lines"), 0., count, share, if seconds / count > 0.55 { &[1., 0.5, 0.25] } else { &[2., 1., 0.5, 0.25] }).into_iter().enumerate() {
                let sound = if set["style"] == "wave" { "swell" } else if set["style"] == "drop" { "thud" } else { "tick" };
                add("line", b, sound, if i == 0 { 1. } else { 0.7 });
            }
        }
        "title" => {
            add("title", 0., "thud", 0.8);
            add("line", 1f64.min(count * 0.4), "", 0.);
        }
        "product" => {
            if said("caption") {
                add("caption", caption, "click", 0.7);
            }
        }
        "device" => {
            for b in spread(len("rows"), 0.5, count, 0.5, &[0.5, 0.25]) {
                add("row", b, "tick", 0.45);
            }
            if set["tap"].as_u64().unwrap_or(0) > 0 || !set["picture"].is_null() {
                add("tap", (count * 0.62).round().clamp(0.5, (count - 0.75).max(0.5)), "click", 1.);
            }
            if said("caption") {
                add("caption", caption.min(1.), "", 0.);
            }
        }
        "map" => {
            for b in spread(len("places"), 0.5, count, 0.66, &[1.5, 1., 0.5, 0.25]) {
                add("place", b, "pin", 0.8);
            }
            if said("caption") {
                add("caption", 0.5, "", 0.);
            }
        }
        "chart" => {
            let n = len("values");
            for (i, b) in spread(n, 0.25, count, 0.5, &[0.5, 0.25, 0.125]).into_iter().enumerate() {
                add("bar", b, "bar", 0.35 + 0.4 * i as f64 / n as f64);
            }
            add("mark", (count * 0.5).round().min((count - 0.75).max(0.5)), "ping", 0.9);
        }
        "particles" => {
            add("form", 0., "air", 0.9);
            if said("caption") {
                add("caption", caption, "", 0.);
            }
        }
        "paper" => {
            for b in spread(5, 0., count, 0.55, &[0.5, 0.25]) {
                add("layer", b, "paper", 0.8);
            }
            if said("caption") {
                add("caption", (count * 0.5).floor().max(0.5), "", 0.);
            }
        }
        "photo" => {
            if said("caption") {
                add("caption", caption.min(1.), "", 0.);
            }
        }
        "shader" => {
            add("shader", 0., "swell", 0.7);
            if said("caption") {
                add("caption", caption.min(1.), "", 0.);
            }
        }
        _ => {
            add("name", 0., "thud", 1.);
            add("line", 1f64.min(count * 0.35), "", 0.);
            add("small", 1.5f64.min(count * 0.5), "", 0.);
        }
    }
    out.into()
}

/// Every piece of writing in a shot, with the moment it has settled and the moment it goes, in seconds from the shot's
/// start. The film check measures the same thing afterwards from what was drawn.
pub fn writing(shot: &Value) -> Vec<(String, f64, f64)> {
    let (set, seconds) = (&shot["settings"], shot["seconds"].as_f64().unwrap());
    // Something that never arrives settles only as the shot ends.
    let at = |name: &str, i: usize| shot["hits"].as_array().into_iter().flatten().filter(|h| h["name"] == name).nth(i).and_then(|h| h["t"].as_f64()).unwrap_or(seconds);
    let words = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let list = |name: &str| set[name].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    let mut add = |text: String, from: f64, to: f64| if !text.is_empty() { out.push((text, from, to)) };
    match shot["recipe"].as_str().unwrap() {
        "type" => for (i, l) in list("lines").iter().enumerate() {
            let text = words(l);
            let slow = if set["style"] == "drop" { 0.028 * text.chars().count() as f64 } else { 0.2 };
            add(text, at("line", i) + slow, if set["style"] == "swap" { at("line", i + 1) } else { seconds });
        },
        "title" => {
            add(words(&set["title"]), at("title", 0) + 0.4, seconds);
            add(words(&set["line"]), at("line", 0) + 0.3, seconds);
        }
        "device" => {
            add(words(&set["title"]), 0., seconds);
            // What a row opens covers the lower rows.
            let gone = if set["tap"].as_u64().unwrap_or(0) > 0 { at("tap", 0) + 0.3 } else { seconds };
            for (i, r) in list("rows").iter().enumerate() {
                for k in ["name", "note"] {
                    add(words(&r[k]), at("row", i) + 0.2, if i > 2 { gone } else { seconds });
                }
            }
            add(words(&set["caption"]), at("caption", 0) + 0.3, seconds);
        }
        "chart" => {
            let values = list("values");
            values.iter().enumerate().for_each(|(i, v)| add(words(&v["label"]), at("bar", i) + 0.1, seconds));
            add(words(&set["caption"]), 0.4, seconds);
            add(words(&set["source"]), 0.4, seconds);
            // The number itself is written by the drawing. It counts as one word, beside its unit.
            add(format!("0 {}", words(&set["unit"])), at("mark", 0) + 0.2, seconds);
        }
        "end" => {
            let name = words(&set["name"]);
            let long = 0.035 * name.chars().count() as f64;
            add(name, at("name", 0) + long, seconds);
            add(words(&set["line"]), at("line", 0) + 0.3, seconds);
            add(words(&set["small"]), at("small", 0) + 0.25, seconds);
        }
        // Marks gather into these words. They are the picture.
        "particles" if set["form"] == "gather" => {}
        _ => {
            if shot["recipe"] == "map" {
                // Drawn by map.js in every map.
                add("Not a real map".into(), 0., seconds);
            }
            list("places").iter().enumerate().for_each(|(i, p)| add(words(&p["name"]), at("place", i) + 0.35, seconds));
            add(words(&set["caption"]), at("caption", 0) + 0.45, seconds);
            add(words(&set["note"]), at("caption", 0) + 0.65, seconds);
        }
    }
    out
}

/// The time it takes to find some words and read them once.
pub fn reading(text: &str) -> f64 {
    0.25 + text.split_whitespace().count() as f64 / 4.
}
