//! Turns a short brief of facts into a complete film plan. It arranges what it is given and never adds a claim.
use crate::{check, cues, plan::{self, LIBRARY}, score::sound::Dice, Result};
use media_core::{number, round};
use serde_json::{json, Value};
use std::path::Path;

/// A shot before its length is known: what it is, how many beats it would like and the most seconds it can hold.
struct Slot {
    shot: Value,
    /// The part of the brief it came from, for messages.
    from: String,
    likes: f64,
    most: f64,
    /// Added to fill time, so it is the first to go.
    spare: bool,
}

fn slot(id: &str, from: &str, recipe: &str, likes: f64, settings: Value) -> Slot {
    // Past this, a picture of its kind has shown all it has.
    let most = match recipe { "type" | "particles" => 5., "paper" => 6., "title" | "photo" | "end" => 7., "product" => 8., _ => 9. };
    Slot { shot: json!({ "id": id, "recipe": recipe, "settings": settings }), from: from.into(), likes, most, spare: false }
}

/// The longest line of large type.
const WIDE: usize = 26;

/// A line broken into parts that each carry a beat, as even in length as the words allow. Nothing if a word is too long.
fn lines(text: &str) -> Option<Vec<String>> {
    let words: Vec<_> = text.split_whitespace().collect();
    let broken = |width: usize| {
        let mut out: Vec<String> = Vec::new();
        for w in &words {
            match out.last_mut() {
                Some(last) if last.chars().count() + 1 + w.chars().count() <= width => {
                    last.push(' ');
                    last.push_str(w);
                }
                _ => out.push((*w).into()),
            }
        }
        out
    };
    (words.len().div_ceil(2).clamp(1, 4)..=5).find_map(|rows| (1..=WIDE).map(broken).find(|l| l.len() <= rows && l.iter().all(|r| r.chars().count() <= WIDE)))
}

/// The most of `text` that fits, ending on a whole word.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.into();
    }
    let head: String = text.chars().take(most - 2).collect();
    format!("{}...", head.rsplit_once(' ').map_or(&head[..], |h| h.0).trim_end_matches([',', ':', ';', '.', ' ']))
}

/// The fewest beats in which everything written in a shot can be read, even with a join at both ends.
fn least(shot: &Value, beat: f64) -> f64 {
    let first = if shot["settings"]["view"] == "close" { 2 } else { 3 };
    (first..128).find(|n| {
        let mut s = shot.clone();
        s["seconds"] = (*n as f64 * beat).into();
        s["beats"] = (0..*n).map(|i| i as f64 * beat).collect();
        s["hits"] = cues::hits(&s, *n as f64);
        let all = cues::writing(&s);
        // Each part has to stay long enough, and so has the shot for reading one part after another.
        let whole: String = all.iter().flat_map(|w| [&w.0, " "]).collect();
        cues::reading(&whole) <= (*n as f64 - 1.) * beat && all.iter().all(|(text, from, to)| to.min((*n as f64 - 0.5) * beat) - from.max(0.5 * beat) >= cues::reading(text) + 0.15)
    }).unwrap_or(128) as f64
}

/// `codefilm_draft`: a brief in, a checked plan out. Nothing is drawn, so it can be read and changed first.
pub fn job(_: &Path, config: &Value) -> Result<Value> {
    plan::only(config, "The request", &["brief", "sources"])?;
    let b = &config["brief"];
    plan::only(b, "The brief", &["name", "line", "small", "opening", "seconds", "format", "fps", "theme", "mood", "seed", "product", "points", "pictures", "screen", "places", "numbers", "scene"])?;
    if b["name"].as_str().is_none_or(|n| n.trim().is_empty()) {
        return Err("The brief needs a name to end on".into());
    }
    let said = |k: &str, most: usize| if b[k].is_null() { Ok(String::new()) } else { plan::words(&b[k], &format!("The brief's {k}"), most, true).map(|v| v.as_str().unwrap().to_owned()) };
    let (name, line, small, opening) = (&said("name", 40)?, &said("line", 120)?, &said("small", 60)?, &said("opening", 120)?);
    let seconds = number(b, "seconds", 30., 8., 180.)?;
    let seed = number(b, "seed", 1., 0., u32::MAX as f64)?;
    if seed.fract() != 0. {
        return Err("The brief's seed must be a whole number".into());
    }
    let seed = seed as u64;
    let mut dice = Dice::new(seed, "draft");
    let mood = b["mood"].as_str().unwrap_or("bright");
    let pace = match mood { "calm" => 76., "tense" => 88., "wonder" => 96., "bold" => 120., _ => 108. };
    // Whole bars, with the tempo nudged so the film is exactly as long as asked.
    let mut bars = (seconds * pace / 240.).round().max(2.);
    let tempo = bars * 240. / seconds;
    let beat = 60. / tempo;

    let list = |k: &str, most: usize| -> Result<Vec<Value>> {
        match &b[k] {
            Value::Null => Ok(vec![]),
            Value::Array(a) if a.len() <= most => Ok(a.clone()),
            _ => Err(format!("The brief's {k} must be a list of up to {most}")),
        }
    };
    let (points, pictures) = (list("points", 8)?, list("pictures", 6)?);
    let product = &b["product"];

    let mut slots = Vec::new();
    let (first, from) = if opening.is_empty() { (line, "line") } else { (opening, "opening") };
    if !first.is_empty() {
        slots.push(match lines(first) {
            Some(rows) => slot("opening", from, "type", 4., json!({ "lines": rows, "style": if first.chars().count() < 12 { "wave" } else { ["rise", "drop"][dice.pick(2)] } })),
            None if first.chars().count() <= 48 => slot("opening", from, "title", 5., json!({ "title": first, "place": "middle" })),
            None => return Err(format!("The brief's {from} does not fit in five rows of {WIDE} characters. Use fewer or shorter words")),
        });
    }
    let mut shown = pictures.iter().enumerate().map(|(i, p)| slot(&format!("picture {}", i + 1), &format!("picture {}", i + 1), "photo", 5., p.clone()));
    slots.extend(shown.next());
    if !product.is_null() {
        plan::only(product, "The brief's product", &["model", "color", "label", "caption", "note"])?;
        let mut hero = product.clone();
        if hero["caption"].is_null() {
            hero["caption"] = name.as_str().into();
        }
        slots.push(slot("product", "product", "product", 7., hero));
    }
    let mut points = points.iter().enumerate().map(|(i, p)| -> Result<Slot> {
        plan::only(p, &format!("Point {}", i + 1), &["title", "note"])?;
        let title = p["title"].as_str().unwrap_or("");
        let id = format!("point {}", i + 1);
        Ok(if let Some(rows) = lines(title).filter(|_| p["note"].is_null() && i % 2 == 1) {
            slot(&id, &id, "type", 4., json!({ "lines": rows, "style": (["drop", "rise"][i / 2 % 2]), "size": "medium" }))
        } else {
            slot(&id, &id, "title", 5., json!({ "title": title, "line": p["note"].as_str().unwrap_or(""), "place": (["low", "high", "middle"][i % 3]) }))
        })
    }).collect::<Result<Vec<_>>>()?.into_iter();
    slots.extend(points.next());
    if !b["screen"].is_null() {
        slots.push(slot("screen", "screen", "device", 6., b["screen"].clone()));
    }
    slots.extend(shown.next());
    slots.extend(points.next());
    let mut moved = Vec::new();
    if !b["places"].is_null() {
        let mut m = b["places"].clone();
        // Places without a position are set out along a gentle path.
        let n = m["places"].as_array().map_or(0, Vec::len).max(2) - 1;
        for (i, p) in m["places"].as_array_mut().into_iter().flatten().enumerate() {
            if p["x"].is_null() && p["y"].is_null() && p.is_object() {
                p["x"] = round(0.1 + 0.75 * i as f64 / n as f64).into();
                p["y"] = round(if i % 2 == 0 { 0.72 } else { 0.36 } + 0.1 * (dice.roll() - 0.5)).into();
                moved.push(p["name"].as_str().unwrap_or("").trim().to_owned());
            }
        }
        slots.push(slot("places", "places", "map", 5., m));
    }
    slots.extend(points.next());
    if !b["numbers"].is_null() {
        slots.push(slot("numbers", "numbers", "chart", 5., b["numbers"].clone()));
    }
    slots.extend(shown);
    slots.extend(points);
    if let Some(scene) = b["scene"].as_str() {
        slots.push(slot("scene", "scene", "paper", 4., json!({ "scene": scene })));
    }

    // Other views of what was given fill the time the facts leave. Nothing is shown that the brief does not mention.
    let wanted = ((seconds / 3.4).round() as usize).clamp(3, 40);
    let mut extra = Vec::new();
    if !product.is_null() {
        let look = |view: &str, turn: [i32; 2]| json!({ "model": product["model"], "color": product["color"], "label": product["label"], "view": view, "turn": turn });
        extra.push(("close", "product", 3., look("close", [26, 6])));
        extra.push(("above", "product", 4., look("top", [-20, 24])));
    }
    extra.push(("gather", "name", 4., json!({ "form": "gather", "caption": name, "count": (name.chars().count() * 250).clamp(1600, 4000) })));
    for (id, from, likes, settings) in extra {
        if slots.len() + 1 >= wanted {
            break;
        }
        // The close view follows the product, and the view from above comes back to it later.
        let hero = slots.iter().position(|s| s.shot["id"] == "product").unwrap_or(0);
        let at = match id { "close" => hero + 1, "above" => hero + 4, _ => 1 }.min(slots.len());
        slots.insert(at, Slot { spare: true, ..slot(id, from, if from == "name" { "particles" } else { "product" }, likes, settings) });
    }
    if slots.is_empty() {
        slots.push(slot("opening", "name", "title", 4., json!({ "title": name })));
    }
    slots.push(slot("name", "name", "end", 5., json!({ "name": name, "line": if opening.is_empty() { "" } else { line }, "small": small })));

    let theme = if b["theme"].is_null() { json!(LIBRARY["themes"].as_object().unwrap().keys().next()) } else { b["theme"].clone() };
    let whole = |shots: Vec<Value>| json!({
        "version": 1, "title": cut(&if line.is_empty() { name.clone() } else { format!("{name}: {line}") }, 80), "format": b["format"], "fps": b["fps"], "tempo": tempo,
        "theme": theme, "seed": seed, "score": { "mood": mood }, "shots": shots,
    });
    // Checked once before the lengths are known, which also fills in every default.
    let known = plan::compile(&whole(slots.iter().map(|s| s.shot.clone()).collect())).map_err(|e| {
        slots.iter().fold(e, |e, s| e.replace(&format!("Shot {}", s.shot["id"]), &format!("The brief's {}", s.from)))
    })?;

    // Share the beats out: nobody gets fewer than it takes to read the words, or more than it can hold.
    let mut slots: Vec<(Slot, f64)> = slots.into_iter().zip(known.shots()).map(|(s, shot)| (s, least(shot, beat))).collect();
    let need = |slots: &[(Slot, f64)]| slots.iter().map(|s| s.1).sum::<f64>();
    while need(&slots) > bars * 4. {
        let Some(at) = slots.iter().rposition(|s| s.0.spare) else {
            // In whole bars at the tempo a longer film would have.
            let enough = (need(&slots) / 4.).ceil() * 240. / pace + 2.;
            return Err(format!("There is more in this brief than {seconds:.0} seconds can hold. Give it {:.0} seconds, or take something out", enough.ceil()));
        };
        slots.remove(at);
    }
    let most: Vec<f64> = slots.iter().map(|(s, least)| (s.most / beat).floor().max(*least)).collect();
    let mut thin = None;
    if most.iter().sum::<f64>() < bars * 4. {
        // Better a shorter film than one that waits.
        bars = (most.iter().sum::<f64>() / 4.).floor();
        let more: Vec<_> = [("points", "points"), ("pictures", "pictures"), ("product", "a product"), ("screen", "a screen"), ("places", "places"), ("numbers", "numbers"), ("opening", "an opening line")].into_iter().filter(|m| b[m.0].is_null()).map(|m| m.1).collect();
        let more = if more.is_empty() { "more points or pictures".into() } else { more.join(", ") };
        let fills = bars * 4. * beat;
        thin = Some(check::finding("thin brief", &Value::Null, fills, format!("This brief fills about {fills:.0} seconds, not {seconds:.0}, so the film is shorter. To fill it, add any of these: {more}"), fills));
    }
    let mut beats: Vec<f64> = slots.iter().map(|s| s.1).collect();
    while beats.iter().sum::<f64>() < bars * 4. {
        let i = (0..beats.len()).filter(|i| beats[*i] < most[*i]).max_by(|a, b| (slots[*a].0.likes / beats[*a]).total_cmp(&(slots[*b].0.likes / beats[*b]))).unwrap();
        beats[i] += 1.;
    }
    let slots: Vec<Slot> = slots.into_iter().map(|s| s.0).collect();

    let moves = ["push", "right", "pull", "drift", "left", "push"];
    let kinds = match mood { "calm" => ["dissolve", "slide"], "bold" => ["blinds", "zoom"], "tense" => ["wipe", "slide"], "wonder" => ["slide", "iris"], _ => ["slide", "wipe"] };
    let turn = dice.pick(6);
    let (mut before, mut since) = ("", 0);
    let mut shots = Vec::new();
    for (i, (s, beats)) in slots.iter().zip(&beats).enumerate() {
        let recipe = s.shot["recipe"].as_str().unwrap();
        let order: &[&str] = match recipe {
            "type" => &["second", "accent", "ink"],
            "product" => &["third", "second", "paper", "ink"],
            "device" | "paper" => &["paper", "second"],
            "map" => &["third", "paper"],
            "chart" => &["ink", "paper"],
            "end" => &["accent", "ink"],
            "particles" => &["accent", "ink", "paper"],
            _ => &["paper", "ink", "second"],
        };
        // A product also needs a ground that is not its own color.
        let own = if recipe == "product" { s.shot["settings"]["color"].as_str().unwrap_or("accent") } else { "" };
        let ground = order.iter().find(|g| **g != before && **g != own).unwrap();
        before = ground;
        let mut shot = s.shot.clone();
        shot["bars"] = (beats / 4.).into();
        shot["ground"] = (*ground).into();
        shot["camera"] = if recipe == "chart" { json!({ "move": "push", "amount": 0.5 }) } else { moves[(i + turn) % 6].into() };
        since += 1;
        // Most changes are straight cuts, so a join is an event.
        if i > 0 && since >= 3 && *beats >= 3. {
            since = 0;
            shot["join"] = json!({ "kind": kinds[i / 3 % 2], "beats": 1, "direction": (["left", "up"][i / 3 % 2]) });
        }
        shots.push(shot);
    }
    let made = whole(shots);
    let film = plan::compile(&made)?;
    let mut warnings = check::plan(&film);
    if !moved.is_empty() {
        let start = film.shots().iter().find(|s| s["id"] == "places").map_or(0., |s| s["start"].as_f64().unwrap() / film.fps);
        warnings.as_array_mut().unwrap().push(check::finding("made-up positions", &json!("places"), start, format!("The brief gave no position for these places, so Studio made one up: {}", moved.join(", ")), moved.len() as f64));
    }
    warnings.as_array_mut().unwrap().extend(thin);
    Ok(json!({ "film": made, "shots": film.table(), "seconds": round(film.seconds), "warnings": warnings, "added": slots.iter().filter(|s| s.spare).map(|s| s.shot["id"].clone()).collect::<Vec<_>>() }))
}

#[cfg(test)]
mod tests {
    use super::{cut, lines};

    #[test]
    fn lines_break_evenly_and_keep_every_word() {
        let lines = |t| lines(t).unwrap();
        assert_eq!(lines("No sugar at all"), ["No sugar", "at all"]);
        assert_eq!(lines("Good soup starts early"), ["Good soup", "starts early"]);
        assert_eq!(lines("Listen."), ["Listen."]);
        let long = "A much longer line of words that has to be set in four rows";
        assert_eq!(lines(long).len(), 4);
        assert_eq!(lines(long).join(" "), long);
        assert_eq!(lines("Straightforwardnesses and telecommunications infrastructure").len(), 3);
        assert_eq!(super::lines("Donaudampfschifffahrtsgesellschaft"), None);
    }

    #[test]
    fn a_long_title_ends_on_a_whole_word() {
        assert_eq!(cut("Short", 80), "Short");
        assert_eq!(cut("One two, three", 12), "One two...");
    }
}
