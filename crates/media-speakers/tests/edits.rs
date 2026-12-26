//! Corrections and exports on small speakers.json files written by hand.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

/// The same file with other parts changed.
#[test]
fn a_speakers_file_already_in_the_output_folder_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("kept"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 6., 9., 0.1)]));
    let before = fs::read(&file).unwrap();
    let r = edit(&file, file.parent().unwrap(), json!([{"change": "remove", "turns": ["t0001"]}]));
    assert!(before == fs::read(&file).unwrap(), "the only copy was overwritten, with original_preserved {}", r["original_preserved"]);
}

#[test]
fn moving_a_short_turn_does_not_approve_a_long_one() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 2., 0.1), by_program(2, "B", 1.5, 25., 0.9)]));
    let r = edit(&file, &d.path().join("out"), json!([{"change": "move", "turns": ["t0001"], "to": "B"}]));
    let late = turns_of(&r).into_iter().find(|t| at(t, "end") > 20.).unwrap();
    assert_eq!(late["check"], true, "nobody has checked 2 to 25 s: {late}");
}

#[test]
fn two_people_never_share_a_label() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 6., 9., 0.1)]));
    let labels = |names: Value, out: &str| {
        let r = edit(&file, &d.path().join(out), names);
        if r["error"].is_string() {
            return vec!["refused".to_string(), String::new()];
        }
        let e = job("export-speakers", &d.path().join(format!("{out}-files")), json!({"project": "p", "speakers_file": saved(&r), "formats": ["rttm"]}));
        fs::read_to_string(e["files"][0]["file"].as_str().unwrap()).unwrap().lines().map(|l| l.split(' ').nth(7).unwrap().to_string()).collect()
    };
    let name = |who: &str, name: &str| json!({"change": "name", "speaker": who, "name": name, "confirmed": true});
    let one = labels(json!([name("A", "Speaker B")]), "o1");
    let two = labels(json!([name("A", "Ana B"), name("B", "Ana_B")]), "o2");
    assert!(one[0] != one[1] && two[0] != two[1], "{one:?} {two:?}");
}

#[test]
fn warnings_do_not_name_a_speaker_who_was_joined() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 9., 0.1), by_program(2, "B", 10., 19., 0.1)]));
    let r = edit(&file, &d.path().join("out"), json!([{"change": "join", "speaker": "B", "into": "A"}]));
    assert!(!r["reliability"]["reasons"].to_string().contains("A and B"), "{}", r["reliability"]["reasons"]);
}

#[test]
fn other_warnings_stay_until_they_no_longer_apply() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 9., 0.1), by_program(2, "B", 10., 19., 0.1), by_program(3, "C", 20., 29., 0.1), by_program(4, "D", 30., 32., 0.1)]));
    with(&file, |doc| {
        doc["speakers"] = ["A", "B", "C", "D"].iter().map(|id| json!({"id": id, "name": null, "seconds": 1, "turns": 1})).collect();
        doc["facts"] = json!({"apart": [["A", "B", 1.5], ["A", "C", 4.0], ["B", "C", 1.8]], "over_noise": 9.0, "people_given": false, "problems": []});
    });
    let reasons = |r: &Value| r["reliability"]["reasons"].to_string();
    let named = edit(&file, &d.path().join("o1"), json!([{"change": "name", "speaker": "A", "name": "Ana", "confirmed": true}]));
    for want in ["A and B sound alike", "B and C sound alike", "four or more people", "a few seconds of speaker D", "background"] {
        assert!(reasons(&named).contains(want), "{want}: {}", reasons(&named));
    }
    // B's closeness to C is now A's.
    let joined = edit(&file, &d.path().join("o2"), json!([{"change": "join", "speaker": "B", "into": "A"}, {"change": "join", "speaker": "D", "into": "A"}]));
    assert_eq!(joined["reliability"]["reasons"], json!(["Speakers A and C sound alike, so check for turns given to the wrong one.", "There is a lot of background sound."]));
}

#[test]
fn a_persons_turn_is_cut_out_of_the_programs_turn() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 20., 0.6), by_program(2, "B", 30., 31., 0.1)]));
    let r = edit(&file, &d.path().join("out"), json!([{"change": "add", "speaker": "A", "start": 5, "end": 6}, {"change": "confirm", "turns": ["t0003"]}]));
    let got: Vec<_> = turns_of(&r).iter().filter(|t| t["speaker"] == "A").map(|t| (t["id"].clone(), at(t, "start"), at(t, "end"), t["check"].clone())).collect();
    assert_eq!(got, [(json!("t0001"), 1., 5., json!(true)), (json!("t0003"), 5., 6., json!(false)), (json!("t0004"), 6., 20., json!(true))], "{r}");
}

/// Two overlapping decisions by a person become one turn, and later changes in the same request find it.
#[test]
fn a_turn_that_was_joined_to_another_can_still_be_used() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 30., 31., 0.1)]));
    let r = edit(&file, &d.path().join("out"), json!([{"change": "confirm", "turns": ["t0001"]}, {"change": "add", "speaker": "A", "start": 4, "end": 8},
        {"change": "move", "turns": ["t0001", "t0003"], "to": "B"}]));
    assert_eq!((&r["changed"][1]["turn"], &r["joined_turns"]), (&json!("t0001"), &json!([{"turn": "t0003", "into": "t0001"}])), "{r}");
    let t = &turns_of(&r)[0];
    assert_eq!((&t["id"], &t["speaker"], at(t, "start"), at(t, "end")), (&json!("t0001"), &json!("B"), 1., 8.));
}

#[test]
fn joining_says_when_a_name_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 6., 9., 0.1)]));
    let r = edit(&file, &d.path().join("out"), json!([{"change": "name", "speaker": "B", "name": "Bo", "confirmed": true}, {"change": "join", "speaker": "B", "into": "A"}]));
    assert_eq!(r["changed"][1]["notice"], "The name Bo is no longer used. This speaker is now Speaker A.", "{r}");
    assert_eq!(r["speakers"][0]["name"], Value::Null, "only a person can name A");
}

#[test]
fn letters_go_on_after_z_and_never_match_a_name() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 6., 9., 0.1)]));
    with(&file, |doc| doc["letters"] = json!(25));
    let r = edit(&file, &d.path().join("out"), json!([{"change": "name", "speaker": "A", "name": "speaker_AA", "confirmed": true},
        {"change": "add", "speaker": "new", "start": 10, "end": 11}, {"change": "add", "speaker": "new", "start": 12, "end": 13}]));
    let ids: Vec<&Value> = r["speakers"].as_array().unwrap_or_else(|| panic!("{r}")).iter().map(|s| &s["id"]).collect();
    assert_eq!(ids, ["A", "B", "Z", "AB"]);
    for name in ["Speaker C", "Unknown  speaker", "speaker b"] {
        let r = edit(&file, &d.path().join("no"), json!([{"change": "name", "speaker": "A", "name": name, "confirmed": true}]));
        assert!(r["error"].as_str().is_some_and(|e| e.contains("Pick another name")), "{name}: {r}");
    }
}

#[test]
fn exports_are_all_or_nothing_and_captions_stay_whole() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 6., 9., 0.1)]));
    with(&file, |doc| doc["words"] = json!([{"text": "one\n\ntwo", "start": 1, "end": 2, "speaker": "A"}, {"text": "three", "start": 2, "end": 3, "speaker": "A"}]));
    let export = |out: &str, formats: Value| job("export-speakers", &d.path().join(out), json!({"project": "p", "speakers_file": file, "formats": formats}));
    let r = export("twice", json!(["text", "captions", "text"]));
    assert_eq!(r["files"].as_array().unwrap_or_else(|| panic!("{r}")).len(), 2);
    let vtt = fs::read_to_string(r["files"][1]["file"].as_str().unwrap()).unwrap();
    assert_eq!(vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\n<v Speaker A>one two three</v>\n\n");
    fs::create_dir(d.path().join("full")).unwrap();
    fs::write(d.path().join("full/speakers.csv"), "mine").unwrap();
    let r = export("full", json!(["text", "table"]));
    assert!(r["error"].as_str().unwrap().contains("already holds speakers.csv"), "{r}");
    assert_eq!(fs::read_to_string(d.path().join("full/speakers.csv")).unwrap(), "mine");
    assert!(!d.path().join("full/speakers.txt").exists());
}

#[test]
fn matching_a_hand_made_turn_without_its_recording_says_why() {
    let d = tempfile::tempdir().unwrap();
    let file = document(&d.path().join("in"), json!([by_program(1, "A", 1., 5., 0.1), by_program(2, "B", 6., 9., 0.1), by_program(3, "A", 10., 12., 0.1)]));
    let ask = |out: &str| job("match-turns", &d.path().join(out), json!({"project": "p", "speakers_file": file, "turn": "t0001", "to": "new"}));
    assert!(ask("o1")["error"].as_str().unwrap().contains("no longer at C:/talk.wav"));
    // A measured turn can still be matched. The one that cannot be is named.
    with(&file, |doc| doc["turns"][0]["place"] = json!([1., 2.]));
    let r = ask("o2");
    assert_eq!((&r["not_compared"], &r["matches"]), (&json!(["t0003"]), &json!([])), "{r}");
}
