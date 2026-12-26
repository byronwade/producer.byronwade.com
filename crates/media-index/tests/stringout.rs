mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

fn draft(s: &Show, config: Value) -> (Value, String) {
    let (v, out) = s.try_run("stringout", config).unwrap();
    (v, out.join("receipt.json").to_string_lossy().into_owned())
}

fn keep(v: &Value) -> Vec<Value> {
    v["ranges"].as_array().unwrap().iter().map(|r| json!({"range": r["id"], "keep": true})).collect()
}

#[test]
fn a_draft_gives_ranges_with_context_dates_and_doubts() {
    let (s, _) = built();
    let (v, _) = draft(&s, json!({"words": "farm rained", "match": "any", "speaker": "Rosa"}));
    assert_eq!((v["review_required"].as_bool(), v["timeline"].is_null()), (Some(true), true));
    let r = v["ranges"].as_array().unwrap();
    assert_eq!(r.iter().map(|r| r["text"].as_str().unwrap()).collect::<Vec<_>>(), [A[1].1, A[2].1, A[4].1]);
    // Words from 15.0 to 18.1 s, with 0.2 s on each side.
    assert_eq!((r[0]["in"].as_f64(), r[0]["out"].as_f64()), (Some(14.8), Some(18.3)));
    assert_eq!((&r[0]["before"]["text"], &r[0]["after"]["text"]), (&json!(A[0].1), &json!(A[2].1)));
    assert_eq!((&r[0]["possible_dates"], &r[1]["possible_dates_nearby"]), (&json!(["March 1987"]), &json!(["March 1987"])));
    assert_eq!(r[0]["date"]["day"], "2026-03-09");
    let doubts = r[0]["doubts"].to_string();
    assert!(doubts.contains("Check the day") && doubts.contains("not verified"));
    assert_eq!((r[0]["in_edit"].as_array().unwrap().len(), r[1]["in_edit"].as_array().unwrap().len()), (1, 0));
}

#[test]
fn ranges_join_only_when_nothing_lies_between_and_never_reach_another_word() {
    let (s, _) = built();
    let loose = s.write("in/c.json", &transcript(&s.text("c.wav"), LOOSE));
    s.update(&[("transcript", &loose)]);
    // The two halves of one sentence, 0.3 s apart.
    let (v, _) = draft(&s, json!({"words": "farming pay", "match": "any", "handles": 5, "recording": "c.wav"}));
    assert_eq!(v["ranges"].as_array().unwrap().len(), 1);
    assert_eq!(v["ranges"][0]["text"], format!("{} {}", LOOSE[1].1, LOOSE[2].1));
    // The line before ends at 6.5 s and this starts at 10 s. It gets half of the silence.
    assert_eq!(v["ranges"][0]["in"].as_f64(), Some(8.25));
    // A phrase over both halves brings both.
    let (v, _) = draft(&s, json!({"words": "\"life was never\"", "recording": "c.wav"}));
    assert_eq!(v["ranges"][0]["lines"].as_array().unwrap().len(), 2);
    let (v, _) = draft(&s, json!({"words": "farming pay", "match": "any", "join": 0, "recording": "c.wav"}));
    assert_eq!(v["ranges"].as_array().unwrap().len(), 2);
    // An uncertain voice is kept and flagged.
    let (v, _) = draft(&s, json!({"words": "winter"}));
    assert!(v["ranges"][0]["doubts"].to_string().contains("Check who is speaking"));
}

#[test]
fn only_what_a_person_approved_reaches_the_timeline() {
    let (s, f) = built();
    let (v, file) = draft(&s, json!({"words": "farm rained", "match": "any"}));
    assert_eq!(v["ranges"].as_array().unwrap().len(), 4);
    let all = keep(&v);
    let ask = |d: &[Value], reviewed: bool| json!({"draft": file, "decisions": d, "reviewed": reviewed});
    assert!(s.fail("stringout-approve", ask(&all, false)).contains("A person has to read"));
    assert!(s.fail("stringout-approve", ask(&all[1..], true)).contains("not decided yet: r1"));
    let mut twice = all.clone();
    twice.push(all[0].clone());
    assert!(s.fail("stringout-approve", ask(&twice, true)).contains("decided twice"));
    // "rained" is said from 15.4 to 15.7 s.
    let mut cut = all.clone();
    cut[0]["in"] = json!(15.5);
    assert!(s.fail("stringout-approve", ask(&cut, true)).contains("inside the word \"rained\""));
    cut[0]["in"] = json!(1.);
    assert!(s.fail("stringout-approve", ask(&cut, true)).contains("can start at 10 seconds at the earliest"));

    // The last first, one dropped, one trimmed to "for the whole of March 1987."
    let mut order = vec![all[3].clone(), all[0].clone(), all[2].clone(), all[1].clone()];
    order[1]["in"] = json!(15.75);
    order[3]["keep"] = json!(false);
    let (v, out) = s.try_run("stringout-approve", ask(&order, true)).unwrap();
    let t: Value = serde_json::from_slice(&fs::read(out.join("timeline.json")).unwrap()).unwrap();
    let picture: Vec<&Value> = t["clips"].as_array().unwrap().iter().filter(|c| c["track"] == "V1").collect();
    assert_eq!(picture.iter().map(|c| c["source"].as_str().unwrap()).collect::<Vec<_>>(), [f.b.as_str(), &f.a, &f.a]);
    assert_eq!(picture[1]["in"], 15.75);
    assert_eq!(t["clips"].as_array().unwrap().len(), 6);
    let mut at = 0;
    for c in picture {
        assert_eq!(c["at_frame"], at);
        at += c["frames"].as_u64().unwrap();
    }
    assert_eq!((t["frames"].as_u64(), &v["dropped"]), (Some(at), &json!(["r2"])));
}

#[test]
fn a_review_of_something_that_changed_is_refused() {
    let (s, f) = built();
    let (v, file) = draft(&s, json!({"words": "rained"}));
    let ask = json!({"draft": file, "decisions": keep(&v), "reviewed": true});
    // A change elsewhere does not spoil the review.
    s.run("index-update", json!({"inputs": [], "dates": [{"recording": f.b, "day": "2025-01-01"}]}));
    s.run("stringout-approve", ask.clone());
    let mut lines = A.to_vec();
    lines[1].1 = "It never rained for the whole of March 1987.";
    s.write("in/a.json", &transcript(&f.a, &lines));
    s.run("index-update", json!({"thorough": true}));
    assert!(s.fail("stringout-approve", ask).contains("changed since it was reviewed"));
    // Nor does one that was altered by hand.
    let (v, file) = draft(&s, json!({"words": "rained"}));
    let mut own: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    own["ranges"][0]["out"] = json!(99.);
    let file = s.write("own.json", &own);
    assert!(s.fail("stringout-approve", json!({"draft": file, "decisions": keep(&v), "reviewed": true})).contains("changed since"));
}

#[test]
fn a_range_that_may_hold_another_voice_says_so() {
    let s = Show::new();
    let c = s.text("c.wav");
    let t = transcript(&c, LOOSE);
    let (words, voices) = (s.write("c.json", &t), s.write("cs.json", &speakers(&c, 1, &[("A", Some("Rosa"))], &[("A", 9.9, 11.7, 0.)], &t["words"])));
    s.update(&[("transcript", &words), ("speakers", &voices)]);
    // Her turn ends before the second half of the sentence. Nobody is known to say that part.
    let (v, _) = draft(&s, json!({"words": "\"life was never\"", "speaker": "Rosa"}));
    let r = &v["ranges"][0];
    assert!(r["lines"].as_array().unwrap().len() > 1, "{r}");
    assert!(r["doubts"].to_string().contains("may be someone else"), "{r}");
}

#[test]
fn an_approved_timeline_read_back_shows_its_lines_as_used() {
    let (s, _) = built();
    let (v, file) = draft(&s, json!({"words": "winter smaller", "match": "any"}));
    let (_, out) = s.try_run("stringout-approve", json!({"draft": file, "decisions": keep(&v), "reviewed": true})).unwrap();
    s.run("index-update", json!({"inputs": [{"kind": "edit", "file": out.join("timeline.json"), "id": "strung"}]}));
    let hits = s.search(json!({"place": {"edit": "strung"}, "kinds": "line"}));
    assert_eq!(texts(&hits), [A[5].1, B[0].1]);
    let at = |h: &Value| h["in_edit"].as_array().unwrap().iter().find(|p| p["edit"] == "strung.main").unwrap()["at"].as_f64().unwrap();
    // Each starts after 0.2 s of silence. The first range lasts 0.2 + 2.3 + 0.2 s.
    let (a, b) = (at(&hits["hits"][0]), at(&hits["hits"][1]));
    assert!((a - 0.2).abs() < 0.03 && (b - 2.9).abs() < 0.03, "{a} {b}");
}
