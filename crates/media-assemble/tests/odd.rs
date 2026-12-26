mod common;
use common::*;
use serde_json::{json, Value};

/// Unusual but legal input must give a plain result or a plain error, never a crash.
#[test]
fn odd_input_is_handled() {
    let d = tempfile::tempdir().unwrap();
    let f = stub(d.path(), "a.mp4");
    let word = |t: &str, a: f64, b: f64, s: Value| json!({"text": t, "start": a, "end": b, "speaker": s});
    let sets = [
        ("no words", json!([])),
        ("one word", json!([word("Hello.", 0., 0.4, Value::Null)])),
        ("no length", json!([word("Hello", 1., 1., Value::Null), word("there.", 1., 1., Value::Null)])),
        ("two at once", json!([word("Yes", 0., 2., json!("A")), word("No", 0.5, 1., json!("B")), word("maybe.", 1.5, 3., json!("A")), word("Never!", 1.6, 2.9, json!("B"))])),
        ("other scripts", json!([word("\u{4f60}\u{597d}\u{3002}", 0., 1., Value::Null), word("\u{e9}t\u{e9}\u{2026}", 1.2, 2., Value::Null), word("\u{1f600}", 2.1, 2.2, Value::Null)])),
        ("ends at the end", json!([word("The", 9., 9.4, Value::Null), word("end.", 9.5, 10., Value::Null)])),
    ];
    let mut k = 0;
    for (name, words) in &sets {
        for (preset, extra) in [("script-assembly", json!({"beats": [{"text": "The end. Yes, maybe."}, {"text": "?!"}]})), ("selects", json!({"brief": "end never \u{e9}t\u{e9}"})), ("highlights", json!({"min_seconds": 1})), ("social", json!({"targets": [5], "minimum_score": 0})),
            ("multicam", json!({"cameras": [{"file": f, "speakers": ["A"], "duration": 10}]}))] {
            let mut c = extra.clone();
            for (key, v) in [("file", json!(f)), ("duration", json!(10)), ("words", words.clone()), ("fps", json!(23.976))] {
                c[key] = v;
            }
            k += 1;
            let r = job(preset, &d.path().join(k.to_string()), &c);
            assert!(r["error"].is_null() || r["error"].as_str().unwrap().contains("Speakers are needed"), "{name} {preset}: {r}");
            if !r["timeline"].is_null() {
                check_timeline(&r["timeline"], &[("a.mp4", 10.)], 1.);
            }
        }
    }
    // A finished folder is never written over.
    let again = job("selects", &d.path().join("2"), &json!({"brief": "end", "file": f, "duration": 10, "words": sets[5].1}));
    assert!(again["error"].as_str().unwrap().contains("already holds a result"), "{again}");
}

/// The saved transcript says 12 seconds, the file on disk holds 3 seconds, or nothing at all.
#[test]
fn a_shorter_or_empty_file_is_noticed() {
    let d = tempfile::tempdir().unwrap();
    let short = d.path().join("short.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=s=160x90:r=30:d=3", "-c:v", "libx264", "-preset", "ultrafast"], &short);
    let empty = d.path().join("empty.mp4");
    std::fs::write(&empty, b"").unwrap();
    let (words, _) = spoken("Some words come first here. More words go on after that for a while. Then we sold the boat.");
    for (name, file) in [("short", short), ("empty", empty)] {
        let r = job("selects", &d.path().join(name), &json!({"brief": "boat", "handle_seconds": 0, "transcript": {"source": file, "duration": 12., "words": words}}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains("but the recording is 3.0 seconds long") || e.contains("empty or damaged")), "{name}: used up to {} without a word", r["timeline"]["clips"][0]["out"]);
    }
}

/// People who talk over each other all the time. No clip may be empty or leave its recording.
/// The same seconds may only play twice where a script asks for two lines said at once, and then
/// the result says so.
#[test]
fn crosstalk_never_repeats_or_reverses() {
    let d = tempfile::tempdir().unwrap();
    let talks: Vec<_> = (0..16).map(crosstalk).collect();
    let names: Vec<String> = (0..talks.len()).map(|i| format!("talk{i}.mp4")).collect();
    let takes: Vec<Value> = talks.iter().zip(&names).map(|((words, length), name)| json!({"file": stub(d.path(), name), "duration": length, "words": words})).collect();
    let lengths: Vec<(&str, f64)> = names.iter().zip(&talks).map(|(n, t)| (n.as_str(), t.1)).collect();
    let reel = json!({"brief": "boat harbor bridge money", "seconds": 3000, "minimum_match": 0.01, "takes": takes});
    for (preset, c) in [("selects", reel), ("highlights", json!({"takes": takes, "count": 500, "minimum_score": 0}))] {
        let r = ok(preset, &d.path().join(preset), &c);
        let clips = track(&r["timeline"], "A1").len();
        check_timeline(&r["timeline"], &lengths, 1.);
        let most = clips as f64 / 30.;
        println!("{preset}: {clips} clips from {} talks, {:.3} s heard twice", talks.len(), repeats(&r["timeline"]));
        // Where words leave no free frame, neighbors share one. Never more.
        assert!(clips > talks.len() && repeats(&r["timeline"]) <= most * 0.2, "{preset}: {:.2} s play twice", repeats(&r["timeline"]));
    }
    let (mut doubled, mut seconds) = (0, 0.);
    for (i, take) in takes.iter().enumerate() {
        let r = ok("script-assembly", &d.path().join(format!("a{i}")), &json!({"beats": ["Why did you sell the boat?", "It turned out nobody wanted the boat!", "Have you ever painted a boat at night in the rain?", "We took the old road because the bridge was closed and the night was long.", "The harbor closes at five."], "takes": [take]}));
        check_timeline(&r["timeline"], &lengths, 1.);
        let again = repeats(&r["timeline"]);
        doubled += (again > 1e-6) as usize;
        seconds += again;
        assert_eq!(again > 1e-6, warned(&r, "play twice"), "{again:.2} s, {}", r["warnings"]);
    }
    println!("script-assembly: {doubled} of {} talks play {seconds:.1} s twice in all, and say so", takes.len());
    let mut versions = 0;
    for (i, take) in takes.iter().enumerate().take(5) {
        let mut c = take.clone();
        c["targets"] = json!([10, 30]);
        (c["count"], c["minimum_score"], c["hook"]) = (json!(5), json!(0), json!("opening"));
        for v in items(&ok("social", &d.path().join(format!("s{i}")), &c)["versions"]) {
            check_timeline(&v["timeline"], &lengths, 1.);
            assert!(repeats(&v["timeline"]) < 1e-6, "{v}");
            versions += 1;
        }
    }
    assert!(versions >= 10, "only {versions} versions were checked");
}

/// A sound recording is welcome, but it has no picture to put on the picture track.
#[test]
fn files_without_picture_or_with_other_lengths_are_explained() {
    let d = tempfile::tempdir().unwrap();
    let sound = d.path().join("talk.m4a");
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=9"], &sound);
    let (words, _) = spoken("Have you ever sold a boat with a hole in it? I did that one summer. It turned out nobody wanted it!");
    for (preset, extra) in [("selects", json!({"brief": "boat"})), ("highlights", json!({"min_seconds": 2})), ("social", json!({"targets": [15], "least_fill": 0.1})), ("script-assembly", json!({"beats": ["I did that one summer."]}))] {
        let mut c = extra.clone();
        (c["file"], c["words"], c["duration"]) = (json!(sound), json!(words), json!(12));
        let r = ok(preset, &d.path().join(preset), &c);
        let line = if preset == "social" { &r["versions"][0]["timeline"] } else { &r["timeline"] };
        assert!(track(line, "V1").is_empty() && !track(line, "A1").is_empty(), "{preset}: {line}");
        assert!(warned(&r, "has no picture") && warned(&r, "holds 9.0 seconds, not the 12.0"), "{preset}: {}", r["warnings"]);
    }
    let r = job("multicam", &d.path().join("m"), &json!({"turns": [{"speaker": "A", "start": 0, "end": 5}], "cameras": [{"id": 1, "file": sound, "speakers": ["A"]}]}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("1 has no picture")), "{r}");
}
