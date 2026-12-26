//! Listening a second time, and matching turns after their edges changed.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

#[test]
fn a_replaced_recording_does_not_inherit_names_and_turns() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let r = find(&wav, &d.path().join("o1"), json!({}));
    let last = turns_of(&r).last().unwrap()["id"].clone();
    let e = edit(&saved(&r), &d.path().join("o2"), json!([{"change": "name", "speaker": "A", "name": "Ana", "confirmed": true}, {"change": "confirm", "turns": [last]}]));
    let other = talk(&Plan { voices: &[MARK, ZIRA], script: "held", seed: 9002, seconds: 20., overlap: 0., noise: 25. });
    save(&wav, &other.sound);
    let again = job("diarize", &d.path().join("o3"), json!({"file": wav, "project": "p", "previous": saved(&e)}));
    assert!(again["error"].is_string(), "{} s of new sound got {} and a turn that ends at {}", again["duration"], again["speakers"][0]["name"], turns_of(&again).last().unwrap()["end"]);
}

#[test]
fn listening_again_keeps_joined_speakers_joined() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let r = find(&wav, &d.path().join("o1"), json!({}));
    let e = edit(&saved(&r), &d.path().join("o2"), json!([{"change": "join", "speaker": "B", "into": "A"}]));
    let again = find(&wav, &d.path().join("o3"), json!({"previous": saved(&e)}));
    let ids: Vec<&Value> = again["speakers"].as_array().unwrap().iter().map(|s| &s["id"]).collect();
    assert_eq!(ids, ["A"]);
}

#[test]
fn listening_again_keeps_trimmed_and_removed_sound_out() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let r = find(&wav, &d.path().join("o1"), json!({}));
    let t = turns_of(&r).into_iter().find(|t| t["speaker"] == "B" && at(t, "end") - at(t, "start") > 1.5).unwrap();
    let (start, end) = (at(&t, "start"), at(&t, "end"));
    let heard = |r: &Value, from: f64| turns_of(r).iter().map(|t| (at(t, "end").min(end) - at(t, "start").max(from)).max(0.)).sum::<f64>();
    let trim = edit(&saved(&r), &d.path().join("o2"), json!([{"change": "times", "turn": t["id"], "start": start, "end": start + 0.8}]));
    let gone = edit(&saved(&r), &d.path().join("o3"), json!([{"change": "remove", "turns": [t["id"]]}, {"change": "join", "speaker": "B", "into": "A"}]));
    assert_eq!((heard(&trim, start + 0.8), heard(&gone, start)), (0., 0.));
    let trim = find(&wav, &d.path().join("o4"), json!({"previous": saved(&trim)}));
    let gone = find(&wav, &d.path().join("o5"), json!({"previous": saved(&gone), "people": 1}));
    assert!(heard(&trim, start + 0.8) < 0.1 && heard(&gone, start) < 0.1, "{:.2} s of trimmed and {:.2} s of removed sound came back", heard(&trim, start + 0.8), heard(&gone, start));
}

#[test]
fn half_of_a_split_turn_is_not_matched_to_the_other_half() {
    let d = tempfile::tempdir().unwrap();
    // Without the quiet at each end of a line, so that Zira can answer in the same breath.
    let tight = |voice: usize, line: usize| -> Vec<f64> {
        let l = lines(voice, "held").swap_remove(line);
        let loud = |s: &f64| s.abs() > 0.01;
        l[l.iter().position(loud).unwrap()..=l.iter().rposition(loud).unwrap()].to_vec()
    };
    let mut sound = vec![0.; RATE / 2];
    let mut change = 0.;
    for i in 0..8 {
        if i == 5 {
            change = sound.len() as f64 / RATE as f64 - 0.05;
        }
        sound.extend(tight(if i == 5 { ZIRA } else { DAVID }, i));
        sound.extend(vec![0.; RATE * if i == 4 { 1 } else { 8 } / 10]);
    }
    let hiss = noise(sound.len(), &mut Dice(4));
    sound.iter_mut().zip(hiss).for_each(|(s, h)| *s = *s * 0.6 + h * 0.05);
    let wav = d.path().join("a.wav");
    save(&wav, &sound);
    let r = find(&wav, &d.path().join("o1"), json!({"people": 1}));
    let t = turns_of(&r).into_iter().find(|t| at(t, "start") < change - 0.1 && at(t, "end") > change + 0.1).expect("one turn holds both people");
    let split = edit(&saved(&r), &d.path().join("o2"), json!([{"change": "split", "turn": t["id"], "at": change}]));
    let p = job("match-turns", &d.path().join("o3"), json!({"project": "p", "speakers_file": saved(&split), "turn": split["changed"][0]["new_turn"], "to": "new"}));
    assert!(!p["change"]["turns"].as_array().unwrap().contains(&t["id"]), "{}", p["matches"]);
}

/// Distances between turns, or between speakers, would come out alike in every project with the same
/// people. So a new file holds none, and an edit takes them out of an older one.
#[test]
fn nothing_saved_tells_how_a_voice_sounds() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let check = |r: &Value| {
        for file in [saved(r), saved(r).with_file_name("receipt.json")] {
            let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert!(turns_of(&doc).iter().all(|t| t["place"].as_array().is_none_or(Vec::is_empty)), "{}", file.display());
            for pair in doc["facts"]["apart"].as_array().into_iter().flatten() {
                assert!([1., 2., 3.].contains(&pair[2].as_f64().unwrap()), "{pair}");
            }
            assert!(doc["voices"].as_array().into_iter().flatten().all(|v| v["alike"].is_boolean() && v.as_object().unwrap().len() == 3));
        }
    };
    let r = find(&wav, &d.path().join("o1"), json!({}));
    assert_eq!(r["voices"].as_array().unwrap().len(), 1);
    check(&r);
    with(&saved(&r), |doc| {
        doc["turns"][0]["place"] = json!([1.5, 2.5]);
        doc["facts"]["apart"][0][2] = json!(5.4321);
    });
    check(&edit(&saved(&r), &d.path().join("o2"), json!([{"change": "confirm", "turns": ["t0001"]}])));
    // Matching hears the voices again, and keeps that to itself.
    let p = job("match-turns", &d.path().join("o3"), json!({"project": "p", "speakers_file": saved(&find(&wav, &d.path().join("o4"), json!({}))), "turn": "t0001", "to": "new"}));
    assert_eq!(p["preset"], "match-turns", "{p}");
    for file in fs::read_dir(d.path().join("o3")).unwrap() {
        let text = fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(!text.contains("\"place\"") && !text.contains("\"apart\""), "{text}");
    }
}

/// The same length and size, so only the sound tells them apart.
#[test]
fn a_replaced_recording_of_the_same_size_is_noticed() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let size = fs::metadata(&wav).unwrap().len();
    let r = find(&wav, &d.path().join("o1"), json!({}));
    let again = |out: &str| job("diarize", &d.path().join(out), json!({"file": wav, "project": "p", "previous": saved(&r)}));
    assert_eq!(again("o2")["revision"], 2, "the same recording is fine");
    save(&wav, &talk(&Plan { voices: &[MARK, ZIRA], script: "held", seed: 9002, seconds: 60., overlap: 0., noise: 25. }).sound);
    assert_eq!(fs::metadata(&wav).unwrap().len(), size);
    assert!(again("o3")["error"].as_str().is_some_and(|e| e.contains("has changed")));
}

#[test]
fn listening_again_keeps_the_words() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let r = find(&wav, &d.path().join("o1"), json!({"words": [{"text": "hello", "start": 1, "end": 2}]}));
    let kept = find(&wav, &d.path().join("o2"), json!({"previous": saved(&r)}));
    assert_eq!((&kept["words"], &kept["words_from"]), (&json!(1), &json!("previous")));
    let none = find(&wav, &d.path().join("o3"), json!({"previous": saved(&r), "words": []}));
    assert_eq!((&none["words"], &none["words_from"]), (&json!(0), &json!("settings")));
}
