//! Everything a person writes has to come out whole, readable and true, in any language and at any allowed length.
mod common;
use common::*;
use media_codefilm::{browser, plan};
use serde_json::{json, Value};
use std::process::Command;

fn film(size: [usize; 2], shots: Value) -> Value {
    json!({ "title": "Words", "format": { "width": size[0], "height": size[1] }, "fps": 12, "tempo": 120, "score": false, "shots": shots })
}
fn render(room: &Room, name: &str, film: Value) -> Value {
    job("codefilm_render", &room.folder(name), json!({ "film": film, "quality": "draft" })).unwrap()["checks"].clone()
}
/// Findings of these kinds, as sentences.
fn faults(checks: &Value, kinds: &[&str]) -> Vec<String> {
    checks["findings"].as_array().unwrap().iter().filter(|f| kinds.is_empty() || kinds.contains(&f["check"].as_str().unwrap())).map(|f| format!("{}: {}", f["shot"], f["says"])).collect()
}
/// One frame as red, green and blue.
fn pixels(room: &Room, name: &str, film: &Value, frames: &[usize]) -> Vec<Vec<u8>> {
    let folder = room.folder(name);
    let made = job("codefilm_stills", &folder, json!({ "film": film, "frames": frames })).unwrap();
    made["stills"].as_array().unwrap().iter().map(|s| Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(folder.join(s["file"].as_str().unwrap())).args(["-pix_fmt", "rgb24", "-f", "rawvideo", "-"]).output().unwrap().stdout).collect()
}
const WIDE: [usize; 2] = [480, 270];
const TALL: [usize; 2] = [270, 480];

#[test]
fn a_chart_shows_the_number_it_was_given() {
    let room = Room::new();
    let given = [("12.6", 12.6), ("99.6", 99.6), ("0.04", 0.04), ("999,960", 999960.), ("1B", 1e9), ("1,234,567", 1234567.), ("2.5M", 2.5e6), ("0.0000001", 1e-7)];
    let shots: Vec<_> = given.iter().enumerate().map(|(i, (_, v))| json!({ "id": i.to_string(), "recipe": "chart", "bars": 0.75, "settings": { "values": [{ "label": "One", "value": v }, { "label": "Two", "value": 0 }], "unit": "kg", "source": "Made up for a test" } })).collect();
    let checks = render(&room, "a", film(WIDE, json!(shots)));
    for (i, (says, _)) in given.iter().enumerate() {
        let id = json!(i.to_string());
        assert!(checks["words"].as_array().unwrap().iter().any(|w| w["shot"] == id && w["text"] == format!("{says} kg")), "{says} is not on screen: {}", checks["words"]);
    }
}

#[test]
fn names_in_any_script_are_drawn_whole() {
    let room = Room::new();
    let type_in = |text: &str, style: &str| json!({ "id": "t", "recipe": "type", "bars": 2, "settings": { "lines": [text], "style": style } });
    let still = |name: &str, shot: Value| job("codefilm_stills", &room.folder(name), json!({ "film": film(WIDE, json!([shot])), "frames": [40] })).unwrap()["stills"][0]["pixels_sha256"].clone();
    // A line set in one piece is right by construction. Moving letters must come to rest as exactly the same picture.
    for (name, text) in [("arabic", "\u{642}\u{648}\u{627}\u{631}\u{628}"), ("hindi", "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}"), ("hebrew", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}")] {
        assert_eq!(still(&format!("{name} drop"), type_in(text, "drop")), still(&format!("{name} rise"), type_in(text, "rise")), "{name}");
    }
    // An accent typed as its own mark is the same letter.
    let end = |name: &str| json!({ "id": "e", "recipe": "end", "bars": 2, "settings": { "name": name } });
    assert_eq!(still("apart", end("Cafe\u{301}")), still("whole", end("Caf\u{e9}")));
    assert_eq!(still("apart type", type_in("Cafe\u{301}", "drop")), still("whole type", type_in("Caf\u{e9}", "drop")));
    // A name read from the right stands at the right.
    let frame = &pixels(&room, "side", &film(WIDE, json!([end("\u{647}\u{644}")])), &[40])[0];
    let dark = |from: usize, to: usize| frame.chunks(3).enumerate().filter(|(i, p)| (from..to).contains(&(i % WIDE[0])) && p[0] < 60).count();
    assert!(dark(240, 480) > 20 * dark(0, 240).max(1), "{} left, {} right", dark(0, 240), dark(240, 480));
}

#[test]
fn a_falling_line_stays_off_the_line_above() {
    let room = Room::new();
    let shot = json!({ "id": "d", "recipe": "type", "bars": 2, "camera": "hold", "settings": { "lines": ["Haul", "Hold"], "style": "drop" } });
    // The second line starts to fall at frame 12. Until then the upper half holds only the first.
    let seen = pixels(&room, "a", &film(WIDE, json!([shot])), &[11, 12, 13, 14, 15, 16, 17]);
    let upper = |f: &[u8]| f[..WIDE[0] * 3 * 134].to_vec();
    assert!(apart(&seen[0], &seen[6]) > 2., "the second line never came");
    for (i, f) in seen.iter().enumerate() {
        let changed = upper(&seen[0]).iter().zip(upper(f)).filter(|(a, b)| a.abs_diff(*b) > 60).count();
        assert_eq!(changed, 0, "frame {}", 11 + i);
    }
}

#[test]
fn the_bar_on_an_end_card_misses_every_tail() {
    let room = Room::new();
    let f = film(WIDE, json!([{ "id": "e", "recipe": "end", "bars": 2, "ground": "paper", "settings": { "name": "Ngjpqy" } }]));
    let frame = &pixels(&room, "a", &f, &[40])[0];
    let rows: Vec<&[u8]> = frame.chunks(WIDE[0] * 3).collect();
    let bar = rows.iter().rposition(|row| row.chunks(3).filter(|p| p[0] > 200 && p[1] < 130).count() > WIDE[0] / 2).expect("no bar was found");
    // Nothing else is on this card, so any ink under the bar is a tail that ran through it.
    assert!(rows[bar + 1..].iter().all(|row| row.chunks(3).all(|p| p[0] > 90)), "a letter crosses the bar");
}

#[test]
fn crowded_places_are_all_named_and_hidden_names_are_reported() {
    let room = Room::new();
    let place = |name: &str, x: f64, y: f64| json!({ "name": name, "x": x, "y": y });
    let crowd = json!([{ "id": "m", "recipe": "map", "bars": 2, "settings": { "places": [place("North landing stage", 0.5, 0.5), place("South landing stage", 0.52, 0.52), place("West landing stage", 0.48, 0.5), place("East landing stage", 0.5, 0.46)], "caption": "All in one place" } }]);
    for size in [WIDE, TALL] {
        let checks = render(&room, &format!("{size:?}"), film(size, crowd.clone()));
        assert_eq!(faults(&checks, &["covered words", "cut-off words", "faint words"]), Vec::<String>::new());
    }
    // More names than there is room for, which a plan cannot ask for. Those underneath have to be reported.
    let made = plan::compile(&film(WIDE, crowd)).unwrap();
    let mut page = made.page.clone();
    page["shots"][0]["settings"]["places"] = (0..90).map(|i| place(&format!("Landing stage {i}"), 0.5, 0.5)).collect();
    let mut words = Value::Null;
    browser::draw(&json!({ "film": page, "parts": [{ "id": "0", "frames": (24..40).collect::<Vec<_>>(), "check": [39] }] }), &[], WIDE[0] * WIDE[1] * 4, false, |e| {
        if let browser::Event::Part(_, notes) = e {
            words = notes["words"].clone();
        }
        Ok(())
    }).unwrap();
    let hidden = words.as_array().unwrap().iter().filter(|w| w["covered"] == true).count();
    assert!((20..90).contains(&hidden), "{hidden} of 90 names were reported as hidden");
}

#[test]
fn every_map_says_in_the_picture_that_it_is_not_real() {
    let room = Room::new();
    let places = json!([{ "name": "Atlanta", "x": 0.1, "y": 0.95 }, { "name": "Macon", "x": 0.45, "y": 0.4 }, { "name": "Savannah", "x": 0.85, "y": 0.7 }]);
    let map = |id: &str, ground: &str, more: Value| { let mut set = more; set["places"] = places.clone(); json!({ "id": id, "recipe": "map", "bars": 2, "ground": ground, "settings": set }) };
    let shots = json!([map("plain", "third", json!({})), map("told", "paper", json!({ "caption": "Three shops in Georgia", "note": "Open every day" }))]);
    for size in [WIDE, TALL, [620, 240]] {
        let checks = render(&room, &format!("{size:?}"), film(size, shots.clone()));
        for id in ["plain", "told"] {
            let mark = checks["words"].as_array().unwrap().iter().find(|w| w["shot"] == id && w["text"] == "Not a real map").unwrap_or_else(|| panic!("{id} at {size:?} does not say so"));
            // There for all 48 frames, whole, uncovered, and readable in the finished pixels.
            assert_eq!((mark["frames"].as_f64(), mark["clear"].as_f64(), mark["cut"].as_f64(), &mark["covered"]), (Some(48.), Some(48.), Some(0.), &json!(false)), "{id} at {size:?}: {mark}");
            assert!(mark["contrast"].as_f64().unwrap() >= 4.5, "{id} at {size:?}: {mark}");
        }
        assert_eq!(faults(&checks, &["covered words", "cut-off words", "faint words", "small words"]), Vec::<String>::new(), "{size:?}");
    }
}

#[test]
fn a_cut_out_of_another_shape_is_refused() {
    let room = Room::new();
    let ask = |name: &str, size: &str| {
        let shot = json!({ "id": "p", "recipe": "photo", "bars": 1, "settings": { "picture": room.picture(&format!("{name}-back.png"), "testsrc2=s=320x180"), "cutout": room.picture(&format!("{name}-front.png"), &format!("color=red:s={size}")) } });
        job("codefilm_stills", &room.folder(name), json!({ "film": film(WIDE, json!([shot])), "frames": [5] }))
    };
    let e = ask("tall", "120x180").unwrap_err();
    assert!(e.contains("cut-out must be the same shape as the picture"), "{e}");
    ask("same", "640x360").unwrap();
}

/// Ordinary words, cut to an exact number of letters.
fn long(most: usize) -> String {
    let all = "Every morning somebody walks along quayside checking moorings while gulls complain about breakfast and weather keeps arriving sideways through yards";
    let text: String = all.chars().take(most).collect();
    if text.ends_with(' ') { format!("{}s", text.trim_end()) } else { text }
}
/// Settings with everything as long as the library allows.
fn fullest(rules: &Value, picture: &str) -> Value {
    fn value(rule: &Value, picture: &str) -> Value {
        match rule["type"].as_str().unwrap() {
            "text" => long(rule["max"].as_u64().unwrap() as usize).into(),
            "list" if rule["of"]["type"] == "number" => rule["default"].clone(),
            "list" => (0..rule["max"].as_u64().unwrap()).map(|i| {
                let mut v = value(&rule["of"], picture);
                // Names in one list differ, and places have to be somewhere.
                if v.is_object() {
                    let k = if v.get("label").is_none() { "name" } else { "label" };
                    let text = v[k].as_str().unwrap().to_owned();
                    v[k] = format!("{}{}", &text[..text.len() - 2], 10 + i).into();
                    if v.get("x").is_some() { (v["x"], v["y"]) = ((0.1 + 0.16 * i as f64).into(), (0.2 + 0.3 * (i % 3) as f64).into()); }
                    if v.get("value").is_some() { v["value"] = (123456789 + i).into(); }
                }
                v
            }).collect(),
            "group" => fullest(&rule["fields"], picture),
            "picture" => picture.into(),
            _ => rule["default"].clone(),
        }
    }
    let mut out = json!({});
    rules.as_object().unwrap().iter().filter(|(k, _)| *k != "cutout").for_each(|(k, rule)| out[k] = value(rule, picture));
    out
}

#[test]
fn the_longest_words_allowed_fit_every_recipe() {
    let room = Room::new();
    let picture = room.picture("plain.png", "color=0x9ab0a8:s=320x180");
    let mut shots = Vec::new();
    for (recipe, about) in plan::LIBRARY["recipes"].as_object().unwrap() {
        let mut add = |id: &str, change: Value| {
            let mut settings = fullest(&about["settings"], &picture);
            change.as_object().unwrap().iter().for_each(|(k, v)| settings[k] = v.clone());
            shots.push(json!({ "id": format!("{recipe}{id}"), "recipe": recipe, "bars": 1.5, "ground": if recipe == "chart" { "ink" } else { "paper" }, "settings": settings }));
        };
        match recipe.as_str() {
            "product" => ["hero", "close"].map(|v| add(v, json!({ "view": v, "model": "box" }))).into_iter().collect(),
            "device" => ["phone", "window"].map(|f| add(f, json!({ "frame": f, "picture": null, "tap": 0 }))).into_iter().collect(),
            _ => add("", json!({})),
        }
    }
    for size in [WIDE, TALL] {
        let checks = render(&room, &format!("{size:?}"), film(size, json!(shots)));
        assert_eq!(faults(&checks, &["cut-off words", "covered words", "small words", "faint words"]), Vec::<String>::new(), "{size:?}");
    }
}

#[test]
fn a_label_stays_in_a_close_view_in_every_shape() {
    let room = Room::new();
    let shots: Vec<_> = ["box", "bottle", "phone"].map(|m| json!({ "id": m, "recipe": "product", "bars": 1, "camera": "drift", "ground": "paper", "settings": { "model": m, "color": "accent", "label": "Harlow & Sons", "view": "close", "turn": [26, 6] } })).into();
    for size in [WIDE, TALL] {
        let checks = render(&room, &format!("{size:?}"), film(size, json!(shots)));
        for m in ["box", "bottle", "phone"] {
            let label = checks["words"].as_array().unwrap().iter().find(|w| w["shot"] == m).unwrap_or_else(|| panic!("the label on the {m} was not measured"));
            assert_eq!((&label["text"], label["cut"].as_f64(), label["frames"].as_f64()), (&json!("Harlow & Sons"), Some(0.), Some(24.)), "{m} at {size:?}");
        }
    }
}

#[test]
fn a_drafted_film_passes_its_own_checks_in_both_shapes() {
    let room = Room::new();
    for size in [WIDE, TALL] {
        let brief = json!({ "name": "Harlow", "line": "Wooden boats, built slowly", "opening": "Some things take a winter", "small": "Harlow is made up for this test", "theme": "stage", "mood": "calm", "seed": 31, "seconds": 40, "fps": 12, "format": { "width": size[0], "height": size[1] },
            "product": { "model": "box", "color": "second", "label": "Harlow", "caption": "The repair kit", "note": "Oak, copper and pitch" },
            "points": [{ "title": "Two builders", "note": "The same two on every hull" }, { "title": "One boat a year" }],
            "screen": { "title": "This week", "rows": [{ "name": "Plank the port side", "note": "Monday" }, { "name": "Steam the ribs", "note": "Wednesday" }, { "name": "Second coat", "note": "Friday" }], "caption": "Follow along" },
            "places": { "places": [{ "name": "Slipway" }, { "name": "Timber shed" }, { "name": "River mouth" }], "caption": "Down to the water" },
            "numbers": { "values": [{ "label": "Oak", "value": 12.6 }, { "label": "Larch", "value": 7.4 }, { "label": "Copper", "value": 0.04 }], "unit": "%", "caption": "What a hull is made of", "source": "Invented numbers" } });
        let made = job("codefilm_draft", &room.folder(&format!("draft {size:?}")), json!({ "brief": brief })).unwrap();
        // The map is the only thing to be warned about: it is invented, and so are the positions on it.
        assert_eq!(made["warnings"].as_array().unwrap().iter().map(|w| (w["check"].as_str().unwrap(), w["shot"].as_str().unwrap())).collect::<Vec<_>>(), [("not a real map", "places"), ("made-up positions", "places")]);
        assert!(made["film"]["shots"].as_array().unwrap().len() >= 8);
        let mut f = made["film"].clone();
        f["score"] = false.into();
        assert_eq!(faults(&render(&room, &format!("{size:?}"), f), &[]), Vec::<String>::new(), "{size:?}");
    }
}

#[test]
fn a_preview_is_the_same_film_at_half_the_size() {
    let room = Room::new();
    let mut f = small();
    f["format"] = json!({ "width": 1080, "height": 606 });
    let made = job("codefilm_render", &room.folder("a"), json!({ "film": f, "quality": "preview" })).unwrap();
    assert_eq!((&made["width"], &made["height"], &made["frames"]), (&json!(540), &json!(302), &json!(48)));
    assert_eq!(made["quality"], "preview");
}
