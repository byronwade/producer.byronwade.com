mod common;
use common::*;
use serde_json::{json, Value};

fn plan(film: Value) -> Result<Value, String> {
    let room = Room::new();
    job("codefilm_plan", &room.folder("out"), json!({ "film": film }))
}
fn fails(change: impl Fn(&mut Value), says: &str) {
    let mut film = small();
    change(&mut film);
    let e = plan(film).expect_err(says);
    assert!(e.contains(says), "said \"{e}\" and not \"{says}\"");
}

#[test]
fn a_plan_is_data_and_every_mistake_is_named() {
    plan(small()).unwrap();
    fails(|f| f["shots"][0]["settings"]["script"] = "alert(1)".into(), "no setting called \"script\"");
    fails(|f| f["code"] = "x".into(), "no setting called \"code\"");
    fails(|f| f["shots"][0]["recipe"] = "eval".into(), "recipe must be one of");
    fails(|f| f["shots"][0]["settings"]["lines"] = json!(["a\u{202e}b"]), "hidden character");
    fails(|f| f["shots"][0]["settings"]["lines"] = json!(["This line is far too long to be set large"]), "The most is 26");
    fails(|f| f["shots"][1]["id"] = "a".into(), "Two shots are both called");
    fails(|f| f["shots"][1]["settings"]["values"] = json!([{ "label": "x", "value": 0 }, { "label": "y", "value": 0 }]), "every value is zero");
    fails(|f| f["shots"][1]["settings"]["values"][0]["value"] = (-4).into(), "number from 0");
    fails(|f| f["shots"][1]["settings"]["source"] = Value::Null, "source is missing");
    fails(|f| f["shots"][0]["join"] = "wipe".into(), "nothing comes before it");
    fails(|f| f["shots"][1]["join"]["beats"] = 6.into(), "lasts longer than the shots");
    fails(|f| f["shots"][0]["ground"] = "#fff".into(), "ground must be one of");
    fails(|f| f["theme"] = "neon".into(), "theme must be one of");
    fails(|f| f["theme"] = json!({ "paper": "url(x)" }), "must be a color");
    fails(|f| f["format"] = json!({ "width": 481, "height": 270 }), "even width");
    fails(|f| f["fps"] = 31.into(), "fps must be");
    fails(|f| f["version"] = 2.into(), "newer version");
    fails(|f| f["shots"] = json!([]), "at least one shot");
    fails(|f| f["shots"][0]["bars"] = 4000.into(), "between 0.125 and 32");
    fails(|f| f["score"] = json!({ "mood": "sad" }), "mood must be one of");
}

#[test]
fn pictures_must_be_real_picture_files() {
    let room = Room::new();
    let text = room.dir.path().join("notes.png");
    std::fs::write(&text, "not a picture").unwrap();
    for (path, says) in [(text.to_string_lossy().into_owned(), "PNG, JPEG or WebP"), ("https://example.com/a.png".into(), "on this computer"), (room.dir.path().join("gone.png").to_string_lossy().into_owned(), "picture file")] {
        let mut f = small();
        f["shots"][1] = json!({ "id": "p", "recipe": "photo", "settings": { "picture": path } });
        let e = plan(f).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    // The compiled plan names pictures by content, so no path reaches the drawing page.
    let mut f = small();
    f["shots"][1] = json!({ "id": "p", "recipe": "photo", "settings": { "picture": room.picture("ok.png", "testsrc=s=64x36") } });
    let made = plan(f).unwrap().to_string();
    assert!(!made.contains("ok.png"));
}

#[test]
fn cuts_follow_the_tempo_map_even_when_it_changes() {
    let mut f = small();
    f["tempo"] = json!([{ "bar": 1, "bpm": 120, "beats": 4 }, { "bar": 2, "bpm": 90, "beats": 3 }]);
    f["fps"] = 30.into();
    for (i, bars) in [1., 1., 1.].iter().enumerate() {
        f["shots"][i]["bars"] = json!(bars);
    }
    let made = plan(f).unwrap();
    // Four beats at 120 last 2 seconds. Three beats at 90 also last 2 seconds.
    assert_eq!(made["shots"].as_array().unwrap().iter().map(|s| s["frames"].clone()).collect::<Vec<_>>(), vec![json!([0, 60]), json!([60, 120]), json!([120, 180])]);
    assert_eq!(made["warnings"], json!([]));
}

#[test]
fn an_off_beat_cut_and_a_repeated_shot_are_pointed_out() {
    let mut f = small();
    f["shots"][0]["bars"] = 0.55.into();
    f["shots"][1]["join"] = Value::Null;
    let warnings = plan(f).unwrap()["warnings"].clone();
    assert_eq!((&warnings[0]["check"], &warnings[0]["shot"]), (&json!("beat"), &json!("b")));
    let mut f = small();
    f["shots"][1]["bars"] = 1.25.into(); // long enough to read, so the repeat is the only fault
    let mut twin = f["shots"][0].clone();
    twin["id"] = "again".into();
    f["shots"].as_array_mut().unwrap().push(twin);
    let warnings = plan(f).unwrap()["warnings"].clone();
    assert_eq!((warnings.as_array().unwrap().len(), &warnings[0]["check"], &warnings[0]["shot"]), (1, &json!("repeated"), &json!("again")));
}

fn draft(brief: Value) -> Result<Value, String> {
    let room = Room::new();
    job("codefilm_draft", &room.folder("out"), json!({ "brief": brief }))
}

#[test]
fn a_brief_becomes_a_full_film_that_adds_no_claims() {
    let brief = json!({ "name": "Sorrel", "line": "Pressed on Tuesday", "opening": "Good soup starts early", "mood": "calm", "seed": 9,
        "product": { "model": "bottle", "color": "third", "label": "Sorrel" },
        "points": [{ "title": "Four leaves", "note": "Picked the same morning" }, { "title": "No sugar at all" }, { "title": "Back to the shop", "note": "We wash and refill the glass" }],
        "numbers": { "values": [{ "label": "2022", "value": 40 }, { "label": "2023", "value": 65 }], "source": "Sample numbers" } });
    let made = draft(brief.clone()).unwrap();
    assert_eq!((made["seconds"].as_f64(), &made["warnings"]), (Some(30.), &json!([])));
    let shots = made["film"]["shots"].as_array().unwrap();
    assert!(shots.len() >= 8, "{} shots", shots.len());
    // Every word on screen was in the brief.
    let given = brief.to_string();
    fn words(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => o.iter().filter(|(k, _)| ["caption", "note", "title", "line", "lines", "name", "small", "label", "source"].contains(&k.as_str())).for_each(|(_, v)| words(v, out)),
            Value::Array(a) => a.iter().for_each(|v| words(v, out)),
            Value::String(s) => out.extend(s.split_whitespace().map(Into::into)),
            _ => {}
        }
    }
    let mut seen = Vec::new();
    shots.iter().for_each(|s| words(&s["settings"], &mut seen));
    assert!(seen.len() > 20 && seen.iter().all(|w| given.contains(w.as_str())), "{seen:?}");
    // No two neighbors share a ground, and the same brief gives the same film.
    assert!(shots.windows(2).all(|w| w[0]["ground"] != w[1]["ground"]));
    assert_eq!(draft(brief.clone()).unwrap(), made);
}

#[test]
fn a_map_is_always_said_to_be_invented() {
    let about = |made: &Value, check: &str| made["warnings"].as_array().unwrap().iter().filter(|w| w["check"] == check).map(|w| (w["shot"].as_str().unwrap().to_owned(), w["says"].as_str().unwrap().to_owned())).collect::<Vec<_>>();
    let brief = |places: Value| json!({ "name": "Harlow", "line": "Boats by hand", "seconds": 15, "places": { "places": places, "caption": "Three shops in Georgia" } });
    let made = draft(brief(json!([{ "name": "Atlanta" }, { "name": "Macon", "x": 0.4, "y": 0.5 }, { "name": "Savannah" }]))).unwrap();
    let maps = about(&made, "not a real map");
    assert!(maps.len() == 1 && maps[0].0 == "places" && maps[0].1.contains("Not a real map"), "{maps:?}");
    // Only the places that were given no position are named.
    let moved = about(&made, "made-up positions");
    assert!(moved.len() == 1 && moved[0].0 == "places" && moved[0].1.contains("Atlanta, Savannah") && !moved[0].1.contains("Macon"), "{moved:?}");
    // The plan is told again, since the draft may have been read by somebody else.
    assert_eq!(about(&plan(made["film"].clone()).unwrap(), "not a real map"), maps);
    // Typed positions do not make the coast real.
    let made = draft(brief(json!([{ "name": "Atlanta", "x": 0.2, "y": 0.2 }, { "name": "Macon", "x": 0.4, "y": 0.5 }]))).unwrap();
    assert_eq!((about(&made, "not a real map").len(), about(&made, "made-up positions").len()), (1, 0));
    // A film with no map says nothing about one.
    let made = plan(small()).unwrap();
    assert_eq!(about(&made, "not a real map").len() + about(&made, "made-up positions").len(), 0);
}

#[test]
fn a_thin_brief_gives_a_shorter_film_and_says_what_to_add() {
    for mood in ["calm", "bright", "bold", "tense", "wonder"] {
        for (seconds, line) in [(8, ""), (15, ""), (30, ""), (30, "Boats by hand"), (60, "Boats by hand"), (180, "Boats by hand")] {
            let made = draft(json!({ "name": "Harlow", "line": line, "mood": mood, "seconds": seconds })).unwrap();
            let shots = made["shots"].as_array().unwrap();
            // No shot outstays its welcome, and nothing appears that the brief does not mention.
            for s in shots {
                let long = s["seconds"][1].as_f64().unwrap() - s["seconds"][0].as_f64().unwrap();
                assert!(long <= 9. && s["recipe"] != "paper", "{mood} {seconds}: {s}");
            }
            assert!(made["film"]["shots"].as_array().unwrap().iter().all(|s| s["recipe"] != "particles" || s["settings"]["caption"] == "Harlow"));
            let real = made["seconds"].as_f64().unwrap();
            let bars = made["film"]["shots"].as_array().unwrap().iter().map(|s| s["bars"].as_f64().unwrap()).sum::<f64>();
            assert!((bars - bars.round()).abs() < 1e-9, "it ends inside a bar");
            let warnings = made["warnings"].as_array().unwrap();
            if (real - seconds as f64).abs() < 0.001 {
                assert!(warnings.is_empty(), "{warnings:?}");
            } else {
                assert!(real < seconds as f64 && warnings.len() == 1 && warnings[0]["check"] == "thin brief", "{mood} {seconds}: {warnings:?}");
                assert!(warnings[0]["says"].as_str().unwrap().contains("points, pictures, a product"));
            }
        }
    }
    // Scenery is there when it is asked for.
    let made = draft(json!({ "name": "Harlow", "scene": "coast", "seconds": 15 })).unwrap();
    assert!(made["film"]["shots"].as_array().unwrap().iter().any(|s| s["settings"]["scene"] == "coast"));
}

#[test]
fn ordinary_names_and_sentences_are_taken_and_refusals_name_the_brief() {
    let long = "We have been building wooden boats by hand on this one slip beside the river since our grandfather";
    for brief in [json!({ "name": "Harlow's Boatyard & Stores" }), json!({ "name": "Harlow", "line": long }), json!({ "name": "Harlow", "line": long, "opening": "Good morning" }), json!({ "name": "Harlow", "line": "Straightforwardnesses and telecommunications infrastructure" }),
        json!({ "name": "Harlow", "line": "Donaudampfschifffahrtsgesellschaft" }), json!({ "name": "The Original Harlow Boatyard & Sail Loft", "line": long })] {
        let made = draft(brief.clone()).unwrap_or_else(|e| panic!("{brief}: {e}"));
        assert!(made["film"]["title"].as_str().unwrap().chars().count() <= 80);
        let shown = made["film"]["shots"].to_string();
        assert!(brief["line"].as_str().unwrap_or("").split_whitespace().all(|w| shown.contains(w)), "a word was lost from {brief}");
    }
    let says = |brief: Value, what: &str| {
        let e = draft(brief).unwrap_err();
        assert!(e.starts_with(what) && !e.contains("Shot"), "{e}");
    };
    says(json!({ "name": "Harlow", "line": "x ".repeat(80) }), "The brief's line has 159 characters");
    says(json!({ "name": "Harlow", "opening": "Donaudampfschifffahrtsgesellschaft and Donaudampfschifffahrtsgesellschaft" }), "The brief's opening does not fit");
    says(json!({ "name": "Harlow", "points": [{ "title": "word ".repeat(12) }] }), "The brief's point 1: title has");
    says(json!({ "name": "Harlow", "product": { "model": "box", "label": "A label that is long" } }), "The brief's product: label has");
    says(json!({ "name": "Harlow", "seed": 1.5 }), "The brief's seed must be a whole number");
}

#[test]
fn a_third_of_a_bar_is_on_the_beat_and_hurried_words_are_seen_before_drawing() {
    let mut f = small();
    f["tempo"] = json!([{ "bpm": 100, "beats": 3 }]);
    f["shots"][1]["join"] = Value::Null;
    (f["shots"][0]["bars"], f["shots"][1]["bars"], f["shots"][2]["bars"]) = (1.3333.into(), 1.6667.into(), 1.into());
    assert_eq!(plan(f.clone()).unwrap()["warnings"], json!([]));
    f["shots"][0]["bars"] = 1.3.into();
    assert_eq!(plan(f).unwrap()["warnings"][0]["check"], "beat");
    let mut f = small();
    f["shots"][0]["settings"]["lines"] = json!(["A kettle that sings", "every single morning", "until the tea is made"]);
    let warnings = plan(f).unwrap()["warnings"].clone();
    assert!(warnings.as_array().unwrap().iter().any(|w| w["check"] == "quick words" && w["shot"] == "a"), "{warnings}");
}

#[test]
fn a_brief_with_too_much_or_too_little_says_so() {
    assert!(draft(json!({ "line": "x" })).unwrap_err().contains("needs a name"));
    let points: Vec<_> = (0..8).map(|i| json!({ "title": format!("Point number {i} is here"), "note": "With a sentence that takes a good while to read from start to end" })).collect();
    let e = draft(json!({ "name": "Sorrel", "points": points, "seconds": 12 })).unwrap_err();
    assert!(e.contains("more in this brief than 12 seconds"), "{e}");
    assert!(draft(json!({ "name": "Sorrel", "shell": "x" })).unwrap_err().contains("no setting called"));
}

#[test]
fn shader_recipe_and_finish_settings_are_validated() {
    let mut f = small();
    f["finish"] = "filmic".into();
    f["shots"][0] = json!({
        "id": "sh",
        "recipe": "shader",
        "bars": 1,
        "ground": "ink",
        "settings": { "style": "aurora", "energy": 1.2, "scale": 1.5, "caption": "Harbor light", "note": "WGSL field" }
    });
    assert!(plan(f).is_ok());

    fails(|f| f["finish"] = "neon".into(), "finish must be one of");
    fails(|f| f["shots"][0] = json!({ "id": "sh", "recipe": "shader", "settings": { "style": "plasma" } }), "style must be one of");
    fails(|f| f["shots"][0] = json!({ "id": "sh", "recipe": "shader", "settings": { "energy": 9 } }), "energy must be a number");
    fails(|f| f["shots"][0] = json!({ "id": "sh", "recipe": "shader", "settings": { "scale": 0.05 } }), "scale must be a number");
}
