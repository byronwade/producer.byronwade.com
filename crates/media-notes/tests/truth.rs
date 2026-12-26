//! What is written about an edit is true of the movie that comes out, also beside other edits.
//! The truth is read from the saved movie: every old clip carries its id as a mark, and all its parts keep it.
mod common;
use common::*;
use serde_json::{json, Value};

fn int(c: &Value, key: &str) -> i64 {
    c[key].as_i64().unwrap()
}
fn src(c: &Value) -> i64 {
    (c["src"].as_f64().unwrap() * 25.).round() as i64
}
fn clips(m: &Value) -> impl Iterator<Item = &Value> {
    m["clips"].as_array().unwrap().iter()
}
fn clip<'a>(m: &'a Value, id: &Value) -> &'a Value {
    clips(m).find(|c| c["id"] == *id).unwrap()
}
fn parts<'a>(m: &'a Value, id: &'a Value) -> impl Iterator<Item = &'a Value> {
    clips(m).filter(move |c| c["mark"] == *id)
}

/// The test movie with a sound effect, and with a voice that ends at 1:40, so that the shots after it can be held longer.
fn marked() -> Value {
    let mut m = movie();
    set(&mut m, "clips", "voice", "n", json!(2500));
    m["tracks"].as_array_mut().unwrap().push(json!({"id": "a3", "name": "Effects", "role": "sound"}));
    m["assets"].as_array_mut().unwrap().push(json!({"id": "horn-wav", "kind": "audio", "name": "horn.wav", "duration": 30, "audio": [{"channels": 2}]}));
    let list = m["clips"].as_array_mut().unwrap();
    list.push(json!({"id": "horn", "kind": "audio", "track": "a3", "asset": "horn-wav", "at": 1275, "n": 100, "src": 0, "speed": 1, "gain": 0}));
    list.iter_mut().for_each(|c| c["mark"] = c["id"].clone());
    m
}

/// The old frame that each new frame shows, by its shot and how far into it. Added time shows none.
fn shown(old: &Value, new: &Value) -> Vec<Option<i64>> {
    let mut out = Vec::new();
    for c in clips(new).filter(|c| c["track"] == "v1") {
        let o = clip(old, &c["mark"]);
        // A new file plays from its beginning.
        let first = if c["asset"] == o["asset"] { src(o) } else { 0 };
        out.resize(out.len().max((int(c, "at") + int(c, "n")) as usize), None);
        for k in 0..int(c, "n") {
            let into = src(c) - first + k;
            out[(int(c, "at") + k) as usize] = (0..int(o, "n")).contains(&into).then_some(int(o, "at") + into);
        }
    }
    out
}

fn clock(f: i64) -> String {
    let (seconds, part) = (f / 25, f % 25 * 4);
    format!("{}:{:02}{}", seconds / 60, seconds % 60, if part == 0 { String::new() } else { format!(".{part:02}") })
}
fn few(list: Vec<String>) -> String {
    if list.len() > 3 { format!("{} and {} more", list[..3].join(", "), list.len() - 3) } else { list.join(", ") }
}
fn times(mut spans: Vec<(i64, i64)>) -> String {
    spans.sort_unstable();
    let mut all: Vec<(i64, i64)> = Vec::new();
    for s in spans {
        match all.last_mut() {
            Some(l) if l.1 >= s.0 => l.1 = l.1.max(s.1),
            _ => all.push(s),
        }
    }
    if all.is_empty() { "Removed".into() } else { few(all.iter().map(|s| format!("{} to {}", clock(s.0), clock(s.1))).collect()) }
}

/// What this movie has to say about an edit, or None for a change of volume. With the old movie as the new one it is the line before.
fn line(old: &Value, new: &Value, e: &Value) -> Option<String> {
    let there = shown(old, new);
    let of = |id: &Value| -> String {
        let all: Vec<&Value> = parts(new, id).collect();
        match (e["op"].as_str().unwrap(), all.first()) {
            ("text", Some(c)) => format!("\u{201c}{}\u{201d}", c["text"].as_str().unwrap()),
            ("color", Some(c)) => { let field = e["field"].as_str().unwrap(); format!("{field} {}", c["grade"][field].as_f64().unwrap_or(0.)) }
            ("replace", Some(c)) => new["assets"].as_array().unwrap().iter().find(|a| a["id"] == c["asset"]).unwrap()["name"].as_str().unwrap().into(),
            _ => times(all.iter().map(|c| (int(c, "at"), int(c, "at") + int(c, "n"))).collect()),
        }
    };
    Some(match e["op"].as_str().unwrap() {
        "level" => return None,
        "remove" => there.iter().position(|f| *f == Some(int(e, "to"))).map_or("Removed".into(), |f| format!("Removed. {} in the old movie is {} in the new one", clock(int(e, "to")), clock(f as i64))),
        "move" => times((0..).zip(&there).filter(|(_, f)| f.is_some_and(|f| (int(e, "from")..int(e, "to")).contains(&f))).map(|(k, _)| (k, k + 1)).collect()),
        "add_text" => times(clips(new).filter(|c| c["mark"].is_null() && c["text"] == e["text"]).map(|c| (int(c, "at"), int(c, "at") + int(c, "n"))).collect()),
        _ => {
            let mut all: Vec<String> = e["clips"].as_array().cloned().unwrap_or(vec![e["clip"].clone()]).iter().map(of).collect();
            all.dedup();
            few(all)
        }
    })
}

/// Both lines about a volume, against every frame that the sound still plays on. `by` is how far the clip itself was moved.
fn volume(old: &Value, new: &Value, e: &Value, change: &Value, by: i64) {
    let there = shown(old, new);
    for (k, id) in e["clips"].as_array().unwrap().iter().enumerate() {
        let o = clip(old, id);
        let (a, b) = (int(e, "from").max(int(o, "at")), int(e, "to").min(int(o, "at") + int(o, "n")));
        // Music goes with the picture, and any other sound with itself.
        let heard = |t: i64| -> Vec<(&Value, i64)> {
            if o["track"] == "a2" {
                (0..).zip(&there).filter(|(_, f)| **f == Some(t + by)).flat_map(|(g, _)| parts(new, id).map(move |c| (c, g - int(c, "at")))).filter(|(c, k)| (0..int(c, "n")).contains(k)).collect()
            } else {
                parts(new, id).map(|c| (c, src(o) + t - int(o, "at") - src(c))).filter(|(c, k)| (0..int(c, "n")).contains(k)).collect()
            }
        };
        let (was, now) = (&change["before"]["clips"][id.as_str().unwrap()], &change["after"]["clips"][id.as_str().unwrap()]);
        let words = |side: &str| change[side]["text"].as_str().unwrap().split(", ").nth(k).unwrap().to_string();
        let says = |v: &Value| format!("{} dB at {}", v["db"].as_f64().unwrap(), clock(int(v, "frame")));
        if a >= b {
            assert_eq!((was, now, words("before"), words("after")), (&Value::Null, &Value::Null, "Does not play there".into(), "Does not play there".into()));
            continue;
        }
        let f = int(was, "frame");
        assert!((a..b).contains(&f) && gain(o, f - int(o, "at")) == was["db"].as_f64().unwrap() && words("before") == says(was), "{change}");
        if now.is_null() {
            assert!(words("after") == "Removed" && (a..b).all(|t| heard(t).is_empty()), "{change}");
        } else {
            let real: Vec<(i64, f64)> = heard(f).into_iter().map(|(c, k)| (int(c, "at") + k, gain(c, k))).collect();
            assert!(real.iter().any(|(g, db)| *g == int(now, "frame") && (db - now["db"].as_f64().unwrap()).abs() < 0.006) && words("after") == says(now), "{change} {real:?}");
        }
    }
}

/// Every line of a report about approved edits, and that each sentence is still the one that the person said yes to.
fn hold(old: &Value, r: &Value, done: &Value) -> usize {
    let find = |id: &Value| r["proposals"].as_array().unwrap().iter().find(|p| p["id"] == *id).unwrap();
    let list = done["changes"].as_array().unwrap();
    let moved = |id: &Value| list.iter().map(|c| &find(&c["id"])["edit"]).filter(|e| e["op"] == "shift" && e["clips"].as_array().unwrap().contains(id)).map(|e| int(e, "by")).sum();
    for c in list {
        let p = find(&c["id"]);
        let e = &p["edit"];
        let (before, after) = (c["before"]["text"].as_str().unwrap(), c["after"]["text"].as_str().unwrap());
        match line(old, &done["movie"], e) {
            None => volume(old, &done["movie"], e, c, moved(&e["clips"][0])),
            Some(want) => {
                assert_eq!(after, want, "{} beside {}", c["change"], done["applied"]);
                match e["op"].as_str().unwrap() {
                    "add_text" => assert_eq!(before, "This is new"),
                    "remove" => assert!(before.starts_with(&format!("{} to {} (", clock(int(e, "from")), clock(int(e, "to")))), "{before}"),
                    _ => assert_eq!(before, line(old, old, e).unwrap()),
                }
            }
        }
        assert!(c["goes"] == p["check"]["goes"] && c["goes"].as_str().unwrap().starts_with("By itself, "), "{c}");
    }
    list.len()
}

#[test]
fn the_lines_about_edits_that_meet_are_true() {
    let m = marked();
    for (notes, id, before, after) in [
        // A quieter sound that also starts later.
        ("Lower the sfx by 3 dB from 0:50 to 0:56\nStart the sfx 6 seconds later", "1", "0 dB at 0:53", "-3 dB at 0:59"),
        ("Lower the sfx by 3 dB from 0:50 to 0:56\nStart the sfx 6 seconds later", "2", "0:51 to 0:55", "0:57 to 1:01"),
        ("Lower the music by 6 dB from 0:10 to 0:30\nStart the music 3 seconds later", "1", "0 dB at 0:20", "-6 dB at 0:23"),
        // A cut in the middle of a quieter stretch.
        ("Lower the music by 6 dB from 0:10 to 0:30\n0:18-0:23 cut this", "1", "0 dB at 0:14", "-6 dB at 0:14"),
        ("Lower the voice by 6 dB from 0:10 to 0:30\n0:16-0:22 cut this", "1", "0 dB at 0:26", "-6 dB at 0:20"),
        // Edits that add time to a shot, a title or a cut.
        ("1:50-1:55 cut this\nHold shot 6 one second longer", "2", "1:40 to 2:20", "1:40 to 2:16"),
        ("Add a title \"Part two\" at 2:18\nHold shot 6 two seconds longer", "1", "This is new", "2:18 to 2:24"),
        ("Add a title \"Part two\" at 2:06\n2:07-2:09 cut this", "1", "This is new", "2:06 to 2:08"),
        ("2:20-2:25 cut this\nHold shot 6 two seconds longer", "1", "2:20 to 2:25 (Street walk)", "Removed. 2:25 in the old movie is 2:22 in the new one"),
        // The time after the cut goes too.
        ("0:20-0:22 cut this\n0:22-0:24 cut this", "1", "0:20 to 0:22 (Interview A)", "Removed"),
        // The same words are on screen already.
        ("Add a title \"Jayne Baker\" at 0:21", "1", "This is new", "0:21 to 0:25"),
    ] {
        let r = review_of(&m, notes);
        let ids: Vec<&Value> = r["proposals"].as_array().unwrap().iter().filter(|p| p["edit"].is_object()).map(|p| &p["id"]).collect();
        let (r, done, report) = go(&m, notes, json!({"approve": ids}));
        let c = done["changes"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap();
        assert_eq!((c["before"]["text"].as_str().unwrap(), c["after"]["text"].as_str().unwrap()), (before, after), "{notes}");
        assert!(report.contains(&format!("  Before: {before}\n  After: {after}\n")), "{report}");
        hold(&m, &r, &done);
    }
}

#[test]
fn the_lines_about_any_handful_of_edits_are_true() {
    let m = marked();
    let notes = "0:20-0:22 cut this\n0:05-0:08 cut this\n1:45-1:50 cut this\n3:00-3:05 cut this\n1:55-2:05 cut this\n0:52-0:53 cut this\n2:19-2:21 cut this\n\
        Trim 2 seconds off the end of shot 3\nTrim the first 10 frames of shot 4\nRemove shot 8\nRemove shot 5\n\
        Hold shot 6 2 seconds longer\nHold shot 7 1 second longer\nHold shot 9 3 seconds longer\nMove shot 9 before shot 6\nMove shot 2 after shot 3\n\
        Start the sfx 6 seconds later\nStart the music 3 seconds later\nMove the title at 0:15 two seconds later\n\
        0:15 hold the title 2 seconds longer\n0:35 hold the caption 1 second longer\n4:55 hold the title 3 seconds longer\n\
        Add a title \"Part two\" at 1:57\nAdd a caption \"Fresh bread\" at 2:18\nAdd a title \"Part three\" at 3:48\n\
        Lower the music by 6 dB from 0:10 to 0:30\nRaise the music by 3 dB from 1:50 to 2:25\nMute the music from 4:00 to 4:10\nLower the sfx by 3 dB from 0:50 to 0:56\nRaise the voice by 2 dB from 0:40 to 1:00\n\
        Exposure +0.2 on shot 2\nSet contrast to 0.3 on shot 8\nReplace shot 10 with take2.mp4\n0:02 title should read \"Real bread\"\n2:31 caption should read \"The best part\"\n0:32 remove this caption";
    let r = review_of(&m, notes);
    let ready: Vec<&Value> = r["proposals"].as_array().unwrap().iter().filter(|p| p["edit"].is_object()).collect();
    let mut seed = 23u64;
    let mut random = |n: usize| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as usize % n };
    let dir = tempfile::tempdir().unwrap();
    let (mut lines, mut kinds) = (0, std::collections::BTreeMap::new());
    for run in 0..250 {
        let mut some: Vec<&Value> = Vec::new();
        for _ in 0..2 + random(5) {
            let p = ready[random(ready.len())];
            let meets = |a: &Value, b: &Value| a["conflicts_with"].as_array().unwrap().contains(&b["id"]);
            if !some.iter().any(|q| q["id"] == p["id"] || meets(p, q) || meets(q, p)) {
                some.push(p);
            }
        }
        let ids: Vec<&Value> = some.iter().map(|p| &p["id"]).collect();
        let mut done = run_in("apply-notes", &dir.path().join(run.to_string()), &json!({"movie": m, "review": r, "approve": ids})).unwrap();
        done["movie"] = read(&done["movie"]);
        lines += hold(&m, &r, &done);
        some.iter().for_each(|p| *kinds.entry(p["edit"]["op"].to_string()).or_insert(0) += 1);
    }
    println!("{lines} lines about 250 handfuls of {} notes, none untrue: {kinds:?}", ready.len());
    assert!(lines > 700 && kinds.len() == 11 && kinds.values().all(|n| *n > 15), "{kinds:?}");
}

#[test]
fn a_longer_shot_names_what_stays_with_it_and_can_hide_it() {
    // A card that fills the frame and a still on a second picture track, both over the end of shot 6.
    let mut m = marked();
    m["tracks"].as_array_mut().unwrap().insert(1, json!({"id": "v2", "name": "B-roll", "role": "picture"}));
    m["assets"].as_array_mut().unwrap().push(json!({"id": "map-png", "kind": "image", "name": "map.png", "duration": 0, "audio": []}));
    m["clips"].as_array_mut().unwrap().extend([
        json!({"id": "card", "mark": "card", "kind": "title", "track": "t1", "at": 3450, "n": 100, "src": 0, "speed": 1, "text": "Chapter two", "x": 0, "y": 0, "w": 1920, "h": 1080, "size": 64, "background": "#000000", "backgroundOpacity": 1}),
        json!({"id": "still", "mark": "still", "kind": "image", "track": "v2", "asset": "map-png", "at": 3400, "n": 200, "src": 0, "speed": 1, "gain": 0}),
    ]);
    let note = "Hold shot 6 two seconds longer";
    let stay = "This can stay longer with it and hide it: the title \u{201c}Chapter two\u{201d}, map.png. ";
    let says = |over: &str| format!("By itself, this gets 2 s longer: Interview B. {over}This can end early: music.wav. The movie can get longer, from 5:00 up to 5:02");
    waits(&m, note, &says(stay));
    // They are there for all of the added time.
    let (_, done, _) = go(&m, note, json!({"approve": ["1"]}));
    for (id, n) in [("card", 150), ("still", 250), ("shot6", 1050)] {
        assert_eq!(parts(&done["movie"], &json!(id)).map(|c| int(c, "n")).sum::<i64>(), n, "{id}");
    }
    // Words that end with the shot do not stay with it.
    set(&mut m, "clips", "card", "n", json!(50));
    m["clips"].as_array_mut().unwrap().retain(|c| c["id"] != "still");
    waits(&m, note, &says(""));
    let (_, done, _) = go(&m, note, json!({"approve": ["1"]}));
    assert_eq!(int(clip(&done["movie"], &json!("card")), "n"), 50);
}

#[test]
fn a_moved_shot_says_that_what_runs_across_its_edges_can_be_split() {
    // These words are on screen for 2 s of shot 6 and 2 s of shot 7.
    let mut m = marked();
    m["clips"].as_array_mut().unwrap().push(json!({"id": "over", "mark": "over", "kind": "title", "track": "t1", "at": 3450, "n": 100, "src": 0, "speed": 1, "text": "Main Street", "x": 200, "y": 400, "w": 1500, "h": 120, "size": 64}));
    for (note, name) in [("Move shot 7 before shot 6", "Street walk"), ("Move shot 6 after shot 7", "Interview B"), ("Move shot 9 before shot 7", "Kitchen wide")] {
        waits(&m, note, &format!("By itself, 40 s plays at another time: {name}. Titles and sounds that run across its start, its end or its new place can be split"));
        let (_, done, _) = go(&m, note, json!({"approve": ["1"]}));
        assert_eq!(parts(&done["movie"], &json!("over")).map(|c| int(c, "n")).collect::<Vec<_>>(), [50, 50], "{note}");
    }
}

#[test]
fn a_caption_that_goes_moves_nothing_else() {
    let (m, note) = (marked(), "0:32 remove this caption");
    waits(&m, note, "By itself, this takes out all of the caption \u{201c}We recieve the flour at dawn\u{201d}. Nothing else moves");
    let (_, done, _) = go(&m, note, json!({"approve": ["1"]}));
    assert!(clips(&done["movie"]).eq(clips(&m).filter(|c| c["id"] != "cap1")));
    // Beside a cut other things do move, so the line that names the change does not say it.
    let (_, _, report) = go(&m, &format!("{note}\n0:20-0:22 cut this"), json!({"approve": ["1", "2"]}));
    assert!(report.contains("\nNote 1: Remove the caption \u{201c}We recieve the flour at dawn\u{201d}\n"), "{report}");
}

#[test]
fn a_change_of_volume_is_exact_but_for_the_first_and_last_3_frames() {
    let mut seed = 31u64;
    let mut random = |n: i64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as i64 % n };
    let (mut slides, mut most) = (0, 0f64);
    for _ in 0..60 {
        // Points that a person made, many of them held, close to the ends of the change.
        let (from, n) = (300 + random(900), 10 + random(300));
        let mut at: Vec<i64> = [from, from, from + n, from + n, 1000].map(|f| f - 4 + random(9)).to_vec();
        at.sort_unstable();
        at.dedup();
        let keys: Vec<Value> = at.iter().map(|f| json!({"frame": f, "value": -random(30), "ease": if random(3) > 0 { "hold" } else { "linear" }, "in": 0, "out": 0})).collect();
        let mut m = movie();
        set(&mut m, "clips", "music", "keys", json!({"gain": keys}));
        let (_, done, _) = go(&m, "Lower the music by 3 dB from 0:10 to 0:30", json!({"approve": ["1"], "adjust": {"1": {"from": from, "to": from + n}}}));
        assert!(done["changes"][0]["goes"].as_str().unwrap().ends_with("gets up to 3 dB quieter: music.wav. What can still be heard then depends on the sound. The first and last 3 frames can differ"), "{done}");
        for f in 0..2100 {
            let (was, now) = (level(&m, "music", f), level(&done["movie"], "music", f));
            let inside = (from..from + n).contains(&f);
            if inside && (f < from + 3 || f >= from + n - 3) {
                (slides, most) = (slides + ((was - 3. - now).abs() > 0.001) as usize, most.max(was - 3. - now));
            } else {
                assert!((if inside { was - 3. } else { was } - now).abs() < 0.001, "frame {f} of {from} to {}: {was} dB became {now}, {keys:?}", from + n);
            }
        }
    }
    println!("60 changes by 3 dB: {slides} frames differ, all in the first and last 3, by up to {most:.2} dB more");
    assert!(slides > 20 && most > 1.);
}

#[test]
fn a_change_by_hand_is_told_with_its_new_values_and_its_clip() {
    let m = marked();
    for (note, by_hand, line) in [
        ("4:55 hold the end card 5 seconds longer", json!({"by": 1000}), "Show the clip at 4:52 1000 frames longer"),
        ("Add a title \"Part two\" at 0:03", json!({"text": "Part three", "frames": 500}), "Add the title \u{201c}Part three\u{201d} in 0:03 to 0:23"),
        ("Exposure +0.2 on shot 2", json!({"value": 0.9}), "exposure changed by +0.9 for the clip at 0:12"),
        // Other sound plays on in this time, so the line says which clip it means.
        ("0:50-0:56 lower the sfx by 3 dB", json!({"db": -9}), "Change the loudness of the clip at 0:51 by -9 dB in 0:50 to 0:56"),
        ("0:50-0:56 mute the sfx", json!({"from": 1300}), "Silence the clip at 0:51 in 0:52 to 0:56"),
    ] {
        let line = format!("{line} (adjusted by hand)");
        for (yes, list) in [(json!("all"), "waiting"), (json!(["1"]), "changes")] {
            let (_, done, report) = go(&m, note, json!({"approve": yes, "adjust": {"1": by_hand}}));
            assert_eq!(done[list][0]["change"], line.as_str(), "{note}");
            assert!(report.contains(&format!("Note 1: {line}\n")), "{report}");
        }
    }
}

#[test]
fn a_shot_with_a_new_file_and_another_volume_has_both() {
    let mut m = movie();
    for file in ["hands-mp4", "take2-mp4"] {
        set(&mut m, "assets", file, "audio", json!([{"channels": 2}]));
    }
    let own = json!({"approve": ["1", "2"], "adjust": {"2": {"clips": ["shot5"]}}});
    let (_, done, report) = go(&m, "Replace shot 5 with take2.mp4\nLower the music by 4 dB from 1:20 to 1:30", own);
    assert!(report.contains("  Before: hands.mp4\n  After: take2.mp4\n") && report.contains("  Before: 0 dB at 1:25\n  After: -4 dB at 1:25\n"), "{report}");
    let shot = clip(&done["movie"], &json!("shot5"));
    assert_eq!((&shot["asset"], int(shot, "at"), int(shot, "n"), level(&done["movie"], "shot5", 2125)), (&json!("take2-mp4"), 1875, 625, -4.));
}

#[test]
fn a_sound_that_moves_is_called_by_its_name() {
    for (note, says) in [
        ("Start the voiceover 2 seconds later", "Move voice.wav 2 s later, from 0:00 to 0:02"),
        ("Start the sfx 6 seconds later", "Move horn.wav 6 s later, from 0:51 to 0:57"),
        ("Start the music 3 seconds later", "Move music.wav 3 s later, from 0:00 to 0:03"),
    ] {
        let m = marked();
        let (r, held, before) = go(&m, note, json!({"approve": "all"}));
        let (_, done, after) = go(&m, note, json!({"approve": ["1"]}));
        assert_eq!([&r["proposals"][0]["summary"], &held["waiting"][0]["change"], &done["changes"][0]["change"]], [&json!(says); 3]);
        assert!(before.contains(&format!("Note 1: {says}\n")) && after.contains(&format!("Note 1: {says}\n")), "{before}\n{after}");
    }
}

#[test]
fn words_that_a_later_note_takes_back_are_not_made_by_approving_everything() {
    let m = movie();
    for back in [
        "Ignore my note about the caption", "Forget the caption change", "Scratch that first one", "Actually the caption was right", "Leave the captions as they are please",
        "On reflection the original wording is better", "Never mind note 1", "The spelling is fine, he says it that way", "Please don't touch any of the captions",
        "We decided to keep all on-screen text unchanged", "Sorry, wrong video for that first note", "The captions come from the client, hands off", "note 1: no longer needed",
        "I take back the caption thing", "Hold off on text changes until legal has looked",
    ] {
        let (r, done, report) = go(&m, &format!("0:32 caption should read \"Fresh flour\"\n0:50-0:52 cut this\n{back}"), json!({"approve": "all"}));
        assert_eq!((&done["applied"], &done["movie"]), (&json!([]), &m), "{back}");
        // The person sees the later note beside the words, or the words are taken back already.
        let p = &r["proposals"][0];
        assert!(p["status"] == "withdrawn" || p["check"]["notes"].as_array().unwrap().contains(&json!(3)), "{back}: {p}");
        assert!(report.contains(&format!("Note 3: {back}\n")), "{report}");
    }
}

#[test]
fn a_note_without_a_change_is_in_the_report_with_the_reason() {
    let notes = "Keep the end card on screen 5 seconds longer\n0:20-0:22 cut this\nLove the ending\nIs this right at 1:45?\n1:05 this looks odd";
    let (_, done, report) = go(&movie(), notes, json!({"approve": ["2"]}));
    let list = report.split_once("\nNo change was made for these\n").unwrap().1;
    for (id, why) in [("1", "Read as a wish to keep this as it is. No change is proposed"), ("3", "Read as praise. No change is proposed"), ("4", "Read as a question for a person. No change is proposed")] {
        let note = notes.lines().nth(id.parse::<usize>().unwrap() - 1).unwrap();
        assert!(list.contains(&format!("  Note {id}: {note}\n    {why}\n")), "{list}");
    }
    // An open question comes with its text, and nothing that was made is in this list.
    let open = done["still_open"].as_array().unwrap().iter().find(|o| o["id"] == "5").unwrap();
    assert!(open["why"].as_str().unwrap().ends_with('?') && list.contains(&format!("  Note 5: 1:05 this looks odd\n    {}\n", open["why"].as_str().unwrap())), "{list}");
    assert!(!list.contains("Note 2"), "{list}");
}

#[test]
fn a_sound_or_title_that_gets_less_time_than_wanted_says_so() {
    // The music is recorded for exactly as long as the movie was.
    let (_, done, report) = go(&marked(), "Hold shot 6 two seconds longer", json!({"approve": ["1"]}));
    let music = clip(&done["movie"], &json!("music"));
    assert_eq!((int(music, "at") + int(music, "n"), &done["length_after"]), (7500, &json!(7550)));
    assert!(report.contains("\nWarning: The music ends 2.00 seconds early, because its recording is not long enough\n"), "{report}");
    let note = "At 4:57 add the title \"The end\" for 6 seconds";
    let warning = "The movie ends there, so this stays for 3 s and not for 6 s";
    let (r, held, before) = go(&movie(), note, json!({"approve": "all"}));
    assert_eq!((&r["proposals"][0]["check"]["warnings"], &held["waiting"][0]["check"]["warnings"]), (&json!([warning]), &json!([warning])));
    let (_, done, after) = go(&movie(), note, json!({"approve": ["1"]}));
    assert!(before.contains(&format!("Warning: {warning}\n")) && after.contains(&format!("Warning: {warning}\n")), "{before}\n{after}");
    assert_eq!(clips(&done["movie"]).find(|c| c["text"] == "The end").unwrap()["n"], 75);
}
