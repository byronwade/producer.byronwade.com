//! Corrections, names, projects and exports on a real conversation.
mod common;
use common::{score::*, *};
use serde_json::{json, Value};
use std::{collections::HashSet, path::PathBuf};

struct Case {
    dir: tempfile::TempDir,
    talk: Talk,
    first: Value,
    count: std::cell::Cell<usize>,
}

/// Made-up words at even steps, so every turn has some.
fn words(talk: &Talk) -> Value {
    let mut list = Vec::new();
    for (who, a, b) in &talk.truth {
        let mut t = *a;
        while t + 0.3 <= *b {
            list.push(json!({"text": format!("w{who}"), "start": t, "end": t + 0.25, "confidence": 0.9}));
            t += 0.3;
        }
    }
    json!(list)
}

impl Case {
    fn new(plan: &Plan, extra: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let talk = talk(plan);
        let file = dir.path().join("talk.wav");
        save(&file, &talk.sound);
        let mut config = json!({"file": file, "project": "Film one", "words": words(&talk)});
        config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let first = job("diarize", &dir.path().join("first"), config);
        assert!(first["error"].is_null(), "{first}");
        Case { dir, talk, first, count: 0.into() }
    }
    fn out(&self) -> PathBuf {
        self.count.set(self.count.get() + 1);
        self.dir.path().join(format!("out{}", self.count.get()))
    }
    fn on(&self, preset: &str, state: &Value, extra: Value) -> Value {
        let mut config = json!({"project": "Film one", "speakers_file": state["speakers_file"], "analysis": state["analysis"], "revision": state["revision"]});
        config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        job(preset, &self.out(), config)
    }
    fn edit(&self, state: &Value, changes: Value) -> Value {
        let r = self.on("edit-speakers", state, json!({"changes": changes}));
        assert!(r["error"].is_null(), "{r}");
        r
    }
    fn refused(&self, preset: &str, state: &Value, extra: Value, want: &str) {
        let r = self.on(preset, state, extra);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(want)), "wanted '{want}': {r}");
    }
    /// The voice that really speaks for most of this stretch.
    fn really(&self, start: f64, end: f64) -> usize {
        let mut time = [0.; 6];
        for (who, a, b) in &self.talk.truth {
            time[*who] += (b.min(end) - a.max(start)).max(0.);
        }
        (0..6).max_by(|a, b| time[*a].total_cmp(&time[*b])).unwrap()
    }
    fn der(&self, state: &Value) -> Score {
        let turns: Vec<_> = state["turns"].as_array().unwrap().iter()
            .map(|t| ((t["speaker"].as_str().unwrap().as_bytes()[0] - b'A') as usize, t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap())).collect();
        score(&self.talk.truth, &turns, self.talk.sound.len() as f64 / RATE as f64, 0.)
    }
}

fn turns(r: &Value) -> &Vec<Value> {
    r["turns"].as_array().unwrap()
}

fn doc(r: &Value) -> Value {
    serde_json::from_slice(&std::fs::read(r["speakers_file"].as_str().unwrap()).unwrap()).unwrap()
}

/// Two men are taken for one speaker. Correcting one turn should find that man's other turns.
#[test]
fn one_correction_reaches_the_matching_turns_after_a_preview() {
    let (mut right, mut wrong, mut missed) = (0, 0, 0);
    for seed in [21, 22, 23] {
        let c = Case::new(&Plan { voices: &[DAVID, ZIRA, MARK], script: "held", seed, seconds: 180., overlap: 0.15, noise: 20. }, json!({"people": 2}));
        let who = |t: &Value| c.really(t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap());
        // The voice that shares a letter with someone who speaks more.
        let mut seedling = None;
        for s in c.first["speakers"].as_array().unwrap() {
            let own: Vec<&Value> = turns(&c.first).iter().filter(|t| t["speaker"] == s["id"]).collect();
            let time = |v: usize| own.iter().filter(|t| who(t) == v).map(|t| t["end"].as_f64().unwrap() - t["start"].as_f64().unwrap()).sum::<f64>();
            let mut order: Vec<usize> = (0..3).collect();
            order.sort_by(|a, b| time(*b).total_cmp(&time(*a)));
            if time(order[1]) > 5. {
                let long = own.iter().filter(|t| who(t) == order[1]).max_by_key(|t| ((t["end"].as_f64().unwrap() - t["start"].as_f64().unwrap()) * 1000.) as u64);
                seedling = long.map(|t| ((*t).clone(), order[1]));
            }
        }
        let (seedling, voice) = seedling.expect("two voices share a letter");
        let before = std::fs::read(c.first["speakers_file"].as_str().unwrap()).unwrap();
        let p = c.on("match-turns", &c.first, json!({"turn": seedling["id"], "to": "new"}));
        assert_eq!(p["changed"], false, "{p}");
        assert_eq!(before, std::fs::read(c.first["speakers_file"].as_str().unwrap()).unwrap(), "a preview changes nothing");
        let picked: HashSet<&str> = p["matches"].as_array().unwrap().iter().map(|m| m["turn"].as_str().unwrap()).collect();
        for t in turns(&c.first).iter().filter(|t| t["speaker"] == seedling["speaker"] && t["id"] != seedling["id"]) {
            match (picked.contains(t["id"].as_str().unwrap()), who(t) == voice) {
                (true, true) => right += 1,
                (true, false) => wrong += 1,
                (false, true) => missed += 1,
                _ => {}
            }
        }
        let change: Vec<&Value> = p["change"]["turns"].as_array().unwrap().iter().collect();
        assert!(p["unsure"].as_array().unwrap().iter().all(|u| !change.contains(&&u["turn"])), "unsure turns wait for a person");
        let after = c.edit(&c.first, json!([p["change"]]));
        let (a, b) = (c.der(&c.first), c.der(&after));
        println!("seed {seed}: {} likely, {} unsure. Before {}, after {}", picked.len(), p["unsure"].as_array().unwrap().len(), a.show(), b.show());
        assert_eq!(after["speakers"].as_array().unwrap().len(), 3);
        assert!(b.der() < a.der());
        assert_eq!(before, std::fs::read(c.first["speakers_file"].as_str().unwrap()).unwrap(), "the earlier result is kept");
    }
    println!("matching turns: {right} right, {wrong} wrong, {missed} missed");
    assert!(right as f64 / (right + wrong) as f64 >= 0.9 && right as f64 / (right + missed) as f64 >= 0.7);
}

#[test]
fn speakers_who_sound_alike_are_pointed_out() {
    let alike = |voices: &[usize]| {
        let c = Case::new(&Plan { voices, script: "held", seed: 501, seconds: 150., overlap: 0.3, noise: 10. }, json!({}));
        println!("{voices:?}: {} {}", c.first["voices"], c.first["reliability"]["reasons"]);
        c.first["reliability"]["reasons"].to_string().contains("sound alike")
    };
    assert!(alike(&[DAVID, MARK]), "two men in noise");
    assert!(!alike(&[DAVID, ZIRA]), "a man and a woman");
}

#[test]
fn names_need_a_person_and_stay_in_their_project() {
    let c = Case::new(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 31, seconds: 60., overlap: 0.2, noise: 20. }, json!({}));
    let labels: Vec<_> = c.first["speakers"].as_array().unwrap().iter().map(|s| (s["label"].clone(), s["name"].clone())).collect();
    assert_eq!(labels, [(json!("Speaker A"), Value::Null), (json!("Speaker B"), Value::Null)]);
    let name = |n: &str, ok: bool| json!({"changes": [{"change": "name", "speaker": "A", "name": n, "confirmed": ok}]});
    c.refused("edit-speakers", &c.first, name("Ana", false), "Confirm that speaker A is Ana");
    c.refused("edit-speakers", &c.first, name("", true), "1 to 80 letters");
    c.refused("edit-speakers", &c.first, name("Ana\nB", true), "one line");
    let named = c.edit(&c.first, name("Ana", true)["changes"].clone());
    assert_eq!((&named["speakers"][0]["label"], &named["revision"]), (&json!("Ana"), &json!(2)));
    c.refused("edit-speakers", &named, json!({"changes": [{"change": "name", "speaker": "B", "name": "Ana", "confirmed": true}]}), "already called Ana");
    // The same recording in another project knows no names, and neither file opens in the other project.
    let other = job("diarize", &c.out(), json!({"file": c.dir.path().join("talk.wav"), "project": "Film two"}));
    assert!(other["speakers"].as_array().unwrap().iter().all(|s| s["name"].is_null()));
    assert!(!doc(&other).to_string().contains("Ana"));
    for (preset, extra) in [
        ("edit-speakers", name("Bo", true)), ("match-turns", json!({"turn": "t0001", "to": "B"})), ("export-speakers", json!({})),
    ] {
        let mut extra = extra;
        extra["project"] = json!("Film two");
        c.refused(preset, &named, extra, "belong to another project");
    }
    let r = job("diarize", &c.out(), json!({"file": c.dir.path().join("talk.wav"), "project": "Film two", "previous": named["speakers_file"]}));
    assert!(r["error"].as_str().unwrap().contains("another project"));
    // Neither file says how anybody sounds.
    assert!([&other, &c.first].iter().all(|r| turns(&doc(r)).iter().all(|t| t["place"] == json!([]))));
    // Nothing is left beside the job folders, and no result tells where a voice sits.
    assert!(!named.to_string().contains("place"));
}

#[test]
fn a_moved_turn_changes_the_next_export_only() {
    let c = Case::new(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 32, seconds: 60., overlap: 0.2, noise: 20. }, json!({}));
    let read = |r: &Value| -> Vec<(String, String)> {
        r["files"].as_array().unwrap_or_else(|| panic!("{r}")).iter()
            .map(|f| (f["format"].as_str().unwrap().into(), std::fs::read_to_string(f["file"].as_str().unwrap()).unwrap())).collect()
    };
    let named = c.edit(&c.first, json!([
        {"change": "name", "speaker": "A", "name": "=Zoë <Q> & 王", "confirmed": true}, {"change": "name", "speaker": "B", "name": "Bo \"B\" Ek", "confirmed": true}]));
    let one = c.on("export-speakers", &named, json!({}));
    let before = read(&one);
    let get = |list: &[(String, String)], f: &str| list.iter().find(|x| x.0 == f).unwrap().1.clone();
    assert_eq!(before.len(), 5);
    assert!(get(&before, "captions").contains("<v =Zoë &lt;Q&gt; &amp; 王>"));
    assert!(get(&before, "table").contains("\"'=Zoë <Q> & 王\"") && get(&before, "table").contains("\"Bo \"\"B\"\" Ek\""));
    assert!(get(&before, "rttm").lines().all(|l| l.split(' ').count() == 10));
    assert!(!before.iter().any(|f| f.1.contains("place")));
    // A turn of A's with words in it goes to B.
    let t = turns(&named).iter().filter(|t| t["speaker"] == "A" && t["overlap"] == 0.).max_by_key(|t| (t["end"].as_f64().unwrap() * 1000. - t["start"].as_f64().unwrap() * 1000.) as u64).unwrap();
    let moved = c.edit(&named, json!([{"change": "move", "turns": [t["id"]], "to": "B"}]));
    let after = read(&c.on("export-speakers", &moved, json!({})));
    assert_eq!(before, read(&one), "the first export is untouched");
    for (a, b) in before.iter().zip(&after) {
        assert_ne!(a.1, b.1, "{} should change", a.0);
    }
    let speaker_at = |f: &str, at: f64| {
        let v: Value = serde_json::from_str(f).unwrap();
        v["words"].as_array().unwrap().iter().find(|w| w["start"].as_f64().unwrap() >= at).unwrap()["speaker"].clone()
    };
    let middle = (t["start"].as_f64().unwrap() + t["end"].as_f64().unwrap()) / 2.;
    assert_eq!(speaker_at(&get(&before, "words"), middle), "=Zoë <Q> & 王");
    assert_eq!(speaker_at(&get(&after, "words"), middle), "Bo \"B\" Ek");
    // An edit made from an old view is refused.
    let mut old = moved.clone();
    old["revision"] = named["revision"].clone();
    c.refused("edit-speakers", &old, json!({"changes": [{"change": "confirm", "turns": [t["id"]]}]}), "have changed since you looked");
}

#[test]
fn every_kind_of_edit_works_and_bad_ones_change_nothing() {
    let c = Case::new(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 33, seconds: 60., overlap: 0.2, noise: 20. }, json!({}));
    let t = turns(&c.first).iter().find(|t| t["end"].as_f64().unwrap() - t["start"].as_f64().unwrap() > 2.).unwrap().clone();
    let (start, end) = (t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap());
    let split = c.edit(&c.first, json!([{"change": "split", "turn": t["id"], "at": start + 1.}]));
    let new = split["changed"][0]["new_turn"].clone();
    let get = |r: &Value, id: &Value| turns(r).iter().find(|t| &t["id"] == id).cloned();
    assert_eq!(get(&split, &t["id"]).unwrap()["end"], json!(((start + 1.) * 1000.).round() / 1000.));
    assert_eq!(get(&split, &new).unwrap()["end"], json!(end));
    let third = c.edit(&split, json!([{"change": "move", "turns": [new], "to": "new"}, {"change": "times", "turn": new, "start": start + 1.2, "end": end}]));
    assert_eq!(get(&third, &new).unwrap()["speaker"], "C");
    assert_eq!(get(&third, &new).unwrap()["by"], "person");
    let joined = c.edit(&third, json!([{"change": "join", "speaker": "C", "into": "A"}, {"change": "add", "speaker": "new", "start": 1, "end": 2}]));
    let ids: Vec<_> = joined["speakers"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
    assert_eq!(ids, ["A", "B", "D"], "a letter is never used twice");
    let gone = c.edit(&joined, json!([{"change": "remove", "turns": [joined["changed"][1]["turn"]]}]));
    assert_eq!(gone["speakers"].as_array().unwrap().len(), 2);
    assert_eq!(doc(&gone)["history"].as_array().unwrap().len(), 4);
    for (change, want) in [
        (json!([{"change": "move", "turns": ["t9999"], "to": "A"}]), "no turn t9999"),
        (json!([{"change": "move", "turns": [t["id"]], "to": "Q"}]), "no speaker Q"),
        (json!([{"change": "join", "speaker": "A", "into": "A"}]), "two different"),
        (json!([{"change": "split", "turn": t["id"], "at": 59}]), "inside it"),
        (json!([{"change": "times", "turn": t["id"], "start": 5, "end": 4}]), "start before it ends"),
        (json!([{"change": "add", "speaker": "A", "start": 5, "end": 400}]), "inside the recording"),
        (json!([{"change": "dance"}]), "must be name"),
        (json!([]), "Say what to change"),
    ] {
        c.refused("edit-speakers", &c.first, json!({"changes": change}), want);
    }
}

#[test]
fn listening_again_keeps_names_and_decisions() {
    let c = Case::new(&Plan { voices: &[DAVID, ZIRA, MARK], script: "held", seed: 34, seconds: 90., overlap: 0.2, noise: 20. }, json!({}));
    let first = turns(&c.first);
    let one = first.iter().find(|t| t["speaker"] == "A" && t["overlap"] == 0. && t["end"].as_f64().unwrap() - t["start"].as_f64().unwrap() > 1.5).unwrap();
    let drop = first.iter().rev().find(|t| t["speaker"] == "B").unwrap();
    let edited = c.edit(&c.first, json!([
        {"change": "name", "speaker": "B", "name": "Zira", "confirmed": true}, {"change": "move", "turns": [one["id"]], "to": "B"},
        {"change": "remove", "turns": [drop["id"]]}]));
    let again = job("diarize", &c.out(), json!({"file": c.dir.path().join("talk.wav"), "project": "Film one", "previous": edited["speakers_file"], "pause": 0.5, "words": words(&c.talk)}));
    assert!(again["error"].is_null(), "{again}");
    let b = again["speakers"].as_array().unwrap().iter().find(|s| s["id"] == "B").unwrap();
    assert_eq!(b["name"], "Zira");
    let kept = turns(&again).iter().find(|t| t["id"] == one["id"]).unwrap();
    assert_eq!((&kept["speaker"], &kept["by"]), (&json!("B"), &json!("person")));
    let (a, z) = (drop["start"].as_f64().unwrap(), drop["end"].as_f64().unwrap());
    assert!(!turns(&again).iter().any(|t| t["speaker"] == "B" && t["start"].as_f64().unwrap() < z - 0.3 && t["end"].as_f64().unwrap() > a + 0.3), "a removed turn stays gone");
    assert_eq!(again["revision"], 3);
    let ids: HashSet<_> = turns(&again).iter().map(|t| t["id"].to_string()).collect();
    assert_eq!(ids.len(), turns(&again).len(), "every turn has its own number");
}

/// Trimming a turn throws away what was measured for it, so the recording is heard again to match it.
#[test]
fn a_trimmed_turn_still_finds_the_matching_turns() {
    let c = Case::new(&Plan { voices: &[DAVID, ZIRA, MARK], script: "held", seed: 21, seconds: 180., overlap: 0.15, noise: 20. }, json!({"people": 2}));
    let span = |t: &Value| (t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap());
    let who = |t: &Value| c.really(span(t).0, span(t).1);
    let long = |t: &Value| span(t).1 - span(t).0;
    // The letter that two voices share, and the longest turn of the one who speaks less.
    let (letter, voice) = c.first["speakers"].as_array().unwrap().iter().find_map(|s| {
        let mut time: Vec<(f64, usize)> = (0..3).map(|v| (turns(&c.first).iter().filter(|t| t["speaker"] == s["id"] && who(t) == v).map(long).sum(), v)).collect();
        time.sort_by(|a, b| b.0.total_cmp(&a.0));
        (time[1].0 > 5.).then(|| (s["id"].clone(), time[1].1))
    }).expect("two voices share a letter");
    let seed = turns(&c.first).iter().filter(|t| t["speaker"] == letter && who(t) == voice).max_by(|a, b| long(a).total_cmp(&long(b))).unwrap();
    let trimmed = c.edit(&c.first, json!([{"change": "times", "turn": seed["id"], "start": span(seed).0 + 0.1, "end": span(seed).1 - 0.1}]));
    assert_eq!(doc(&trimmed)["turns"].as_array().unwrap().iter().find(|t| t["id"] == seed["id"]).unwrap()["place"], json!([]));
    let p = c.on("match-turns", &trimmed, json!({"turn": seed["id"], "to": "new"}));
    let picked: HashSet<&str> = p["matches"].as_array().unwrap_or_else(|| panic!("{p}")).iter().map(|m| m["turn"].as_str().unwrap()).collect();
    let (mut right, mut wrong, mut missed) = (0, 0, 0);
    for t in turns(&trimmed).iter().filter(|t| t["speaker"] == letter && t["id"] != seed["id"]) {
        match (picked.contains(t["id"].as_str().unwrap()), who(t) == voice) {
            (true, true) => right += 1,
            (true, false) => wrong += 1,
            (false, true) => missed += 1,
            _ => {}
        }
    }
    println!("matching a trimmed turn: {right} right, {wrong} wrong, {missed} missed");
    assert!(right > 0 && right as f64 / (right + wrong) as f64 >= 0.9 && right as f64 / (right + missed) as f64 >= 0.7);
}
