mod common;
use common::*;
use serde_json::json;

/// Pinned lines start on time in the finished track, and nothing is cut to fit.
#[test]
fn keeps_line_timing_and_marks_everything_temporary() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("n");
    let r = job("narrate", &out, json!({"voices": {"Ben": "Zira"}, "lines": [
        {"id": "a", "text": "Welcome back to the workshop.", "start": 1.0, "end": 4.0, "shot": "12"},
        {"id": "b", "text": "Today we build a small table.", "start": 5.5, "speaker": "Ben"},
        {"id": "c", "text": "This one has far more words than anyone could say in the little time it was given here.", "start": 10, "seconds": 2},
        {"id": "d", "text": "Done.", "start": 20}]}));
    let heard = onsets(&out.join("temporary-narration.wav"));
    println!("asked 1, 5.5, 10, 20 and heard {heard:?}");
    for t in [1., 5.5, 10., 20.] {
        assert!(heard.iter().any(|h| (h - t).abs() < 0.05), "{t} in {heard:?}");
    }
    let l = r["lines"].as_array().unwrap();
    assert_eq!((l[0]["shot"].as_str(), l[1]["voice"].as_str().unwrap().contains("Zira")), (Some("12"), true));
    assert_eq!(l[0]["speed_change"], 1.0, "a line that fits keeps its natural speed");
    assert!(l[2]["over_by"].as_f64().unwrap() > 0. && l[2]["speed_change"].as_f64().unwrap() <= 1.4);
    let p = r["problems"].as_array().unwrap();
    assert!(p.len() == 1 && p[0]["line"] == "c" && p[0]["kind"] == "too_long", "{p:?}");
    // The whole long line is still there: the file is as long as the result says.
    for line in l {
        let file = line["file"].as_str().unwrap();
        assert!(file.contains("temporary") && line["temporary"] == true);
        let size = std::fs::metadata(file).unwrap().len() as f64;
        assert!((size / 96_000. - line["seconds"].as_f64().unwrap()).abs() < 0.01);
        assert!(String::from_utf8_lossy(&std::fs::read(file).unwrap()[..300]).contains("Temporary scratch narration"));
    }
    assert!(r["temporary"] == true && r["output"].as_str().unwrap().contains("temporary"));
}

#[test]
fn a_tight_line_speeds_up_and_an_overlap_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let words = "The quick brown fox jumps over the lazy dog near the river.";
    let natural = job("narrate", &d.path().join("a"), json!({"text": words}))["duration"].as_f64().unwrap();
    let slot = natural * 0.85;
    let r = job("narrate", &d.path().join("b"), json!({"lines": [{"text": words, "seconds": slot}]}));
    println!("natural {natural}, slot {slot:.2}, fitted {}", r["duration"]);
    assert!(r["duration"].as_f64().unwrap() <= slot && r["problems"] == json!([]));
    let r = job("narrate", &d.path().join("c"), json!({"lines": [{"text": words, "start": 0, "seconds": 9}, {"text": "Wait.", "start": 1}]}));
    assert_eq!(r["problems"][0]["kind"], "overlap");
}

/// Speech commands inside a script are words, not instructions.
#[test]
fn reads_scripts_and_never_obeys_markup() {
    let d = tempfile::tempdir().unwrap();
    let plain = job("narrate", &d.path().join("a"), json!({"text": "Hello there."}))["duration"].as_f64().unwrap();
    let marked = job("narrate", &d.path().join("b"), json!({"text": "<silence msec=\"20000\"/>Hello there."}))["duration"].as_f64().unwrap();
    assert!(marked > plain && marked < 15., "{plain} {marked}");
    let script = json!({"scenes": [{"id": "s1", "elements": [
        {"id": "e1", "kind": "action", "text": "Rain."}, {"id": "e2", "kind": "dialogue", "speaker": "ANN", "text": "We should\ngo."}]}]});
    let r = job("narrate", &d.path().join("c"), json!({"scenes": script["scenes"]}));
    assert_eq!((r["lines"].as_array().unwrap().len(), r["lines"][0]["text"].as_str(), r["lines"][0]["id"].as_str()), (1, Some("We should go."), Some("e2")));
}

#[test]
fn says_what_is_wrong_in_plain_words() {
    let d = tempfile::tempdir().unwrap();
    for (i, (config, part)) in [
        (json!({}), "Give the words once"),
        (json!({"text": "  \n "}), "no words to read"),
        (json!({"lines": [{"text": "Hi", "voice": "Nobody"}]}), "There is no voice called Nobody"),
        (json!({"lines": [{"text": "..."}]}), "nothing to say"),
        (json!({"lines": [{"text": "Hi", "start": 3, "end": 2}]}), "ends before it starts"),
        (json!({"lines": [{"text": "Hi", "id": 1}, {"text": "Yo", "id": "1"}]}), "share the ID 1"),
        (json!({"text": "Hi", "sped": 2}), "Unknown setting: sped"),
    ].into_iter().enumerate() {
        let e = fails("narrate", &d.path().join(i.to_string()), config);
        assert!(e.contains(part), "{e}");
    }
}

/// 150 lines is a ten-minute video.
#[test]
fn measures_a_long_script() {
    let d = tempfile::tempdir().unwrap();
    let text = (0..150).map(|i| format!("Step {i}. Fit the next board and check that it sits flat.")).collect::<Vec<_>>().join("\n");
    let begin = std::time::Instant::now();
    let r = job("narrate", &d.path().join("a"), json!({ "text": text }));
    println!("150 lines, {} seconds of speech in {:.1?}", r["duration"], begin.elapsed());
    assert_eq!(r["problems"], json!([]));
}

/// The job accepts a folder that already holds files, so it must not replace or delete them.
#[test]
fn narration_keeps_a_file_already_called_draft_wav() {
    let d = tempfile::tempdir().unwrap();
    let own = d.path().join("draft.wav");
    std::fs::write(&own, "my only recording").unwrap();
    raw("narrate", d.path(), &json!({"text": "Hello there."}));
    assert_eq!(std::fs::read_to_string(&own).ok().as_deref(), Some("my only recording"));
}

#[test]
fn a_silent_beat_in_a_script_does_not_stop_the_narration() {
    let d = tempfile::tempdir().unwrap();
    let say = |id: &str, text: &str| json!({"id": id, "kind": "dialogue", "speaker": "ANN", "text": text});
    let r = raw("narrate", &d.path().join("a"), &json!({"scenes": [{"id": "s1", "elements": [say("1", "Hello there."), say("2", "..."), say("3", "Bye.")]}]})).0;
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn every_overlap_between_lines_is_listed() {
    let d = tempfile::tempdir().unwrap();
    let long = "This is a rather long line that goes on for quite some time, and it does not stop until everybody has fallen asleep at the table.";
    let r = job("narrate", &d.path().join("a"), json!({"lines": [{"id": "A", "text": long, "start": 0, "seconds": 20}, {"id": "B", "text": "One.", "start": 1}, {"id": "C", "text": "Two.", "start": 4}]}));
    assert!(r["lines"][0]["end"].as_f64().unwrap() > 4.5);
    assert!(r["problems"].as_array().unwrap().iter().any(|p| p["line"] == "C"), "{}", r["problems"]);
}

/// A folder that holds someone's files is refused where the names would clash, and nothing in it changes.
#[test]
fn never_touches_files_that_were_there_before() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("lines")).unwrap();
    let own = d.path().join("lines/draft.wav");
    std::fs::write(&own, "mine").unwrap();
    let e = fails("narrate", d.path(), json!({"text": "Hello there."}));
    assert!(e.contains("already holds lines") && e.contains("new folder"), "{e}");
    assert_eq!((std::fs::read_to_string(&own).unwrap().as_str(), std::fs::read_dir(d.path()).unwrap().count()), ("mine", 1));
    // Nothing temporary is left after a good run either.
    let out = d.path().join("good");
    job("narrate", &out, json!({"text": "Hello there."}));
    assert_eq!((std::fs::read_dir(&out).unwrap().count(), std::fs::read_dir(out.join("lines")).unwrap().count()), (3, 1));
}

#[test]
fn skipped_beats_are_named() {
    let d = tempfile::tempdir().unwrap();
    let r = job("narrate", &d.path().join("a"), json!({"text": "Hello.\n...\nBye."}));
    assert_eq!((r["lines"].as_array().unwrap().len(), &r["skipped"]), (2, &json!([{"text": "..."}])));
    assert!(fails("narrate", &d.path().join("b"), json!({"text": "...\n--"})).contains("no words to read"));
}

/// The size is known before anything is spoken, so no huge file is written first.
#[test]
fn a_line_pinned_too_late_is_refused_at_once() {
    let d = tempfile::tempdir().unwrap();
    for (i, start) in [45_000., 86_400., 44_739.].into_iter().enumerate() {
        let out = d.path().join(i.to_string());
        let e = fails("narrate", &out, json!({"lines": [{"text": "Hi there", "start": start}]}));
        assert!(e.contains("Line 1 comes too late") && !out.join("temporary-narration.wav").exists(), "{e}");
    }
}
