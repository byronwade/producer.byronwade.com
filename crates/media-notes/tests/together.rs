//! Approved edits that are changed by hand never add up without a new yes, and an edit that was taken out stays in sight.
mod common;
use common::*;
use serde_json::{json, Value};

/// One change file after another, each made from an earlier one.
struct Steps(tempfile::TempDir, std::cell::Cell<usize>);
impl Steps {
    fn new() -> Steps {
        Steps(tempfile::tempdir().unwrap(), Default::default())
    }
    /// Every edit, each with its own yes.
    fn start(&self, notes: &str) -> Value {
        let r = review(notes);
        self.go(json!({"movie": movie(), "approve": each(&r), "review": r})).unwrap()
    }
    fn go(&self, config: Value) -> Result<Value, String> {
        self.1.set(self.1.get() + 1);
        run_in("apply-notes", &self.0.path().join(self.1.get().to_string()), &config)
    }
    fn then(&self, last: &Value, more: Value) -> Value {
        self.on(last, more).unwrap()
    }
    fn on(&self, last: &Value, more: Value) -> Result<Value, String> {
        let mut config = json!({"change": last["change"], "movie": last["movie"]});
        config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.go(config)
    }
}

/// The lowest volume and the strongest color setting in the saved movie.
fn worst(done: &Value) -> (f64, f64) {
    let m = read(&done["movie"]);
    let clips = || m["clips"].as_array().unwrap().iter();
    let low = clips().flat_map(|c| c["keys"]["gain"].as_array().into_iter().flatten().map(|k| &k["value"]).chain([&c["gain"]])).filter_map(Value::as_f64).fold(0., f64::min);
    let shade = clips().flat_map(|c| c["grade"].as_object().into_iter().flatten()).filter_map(|g| g.1.as_f64()).fold(0., |s: f64, v| s.max(v.abs()));
    (low, shade)
}
fn waits(done: &Value) -> Vec<&str> {
    done["waiting"].as_array().unwrap().iter().map(|w| w["id"].as_str().unwrap()).collect()
}
fn report(done: &Value) -> String {
    std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap()
}

const VOICE: &str = "Lower the voice by 20 dB from 0:10 to 0:30\nLower the voice by 20 dB from 0:35 to 0:50";
const SHOTS_5_6_7: &str = "Contrast -0.5 on shot 5\nContrast -0.5 on shot 6\nContrast -0.5 on shot 7";
const WORDS: &str = "0:32 caption should read \"Fresh flour\"\n0:35 caption should read \"It rests\"";

#[test]
fn edits_that_were_moved_onto_each_other_never_add_up() {
    let s = Steps::new();
    let third = format!("{VOICE}\nLower the voice by 20 dB from 0:55 to 1:10");
    for (notes, adjust, stay, out, why) in [
        (VOICE, json!({"1": {"to": 1080}}), json!(["2"]), vec!["1"], "Both notes change the loudness of the same sound"),
        (&third, json!({"1": {"to": 1500}, "3": {"from": 900}}), json!(["2"]), vec!["1", "3"], "Both notes change the loudness of the same sound"),
        (&third, json!({"1": {"to": 1500}, "2": {"to": 1500}, "3": {"from": 900}}), json!([]), vec!["1", "2", "3"], "Both notes change the loudness of the same sound"),
        (SHOTS_5_6_7, json!({"2": {"clips": ["shot5"], "value": -0.4}}), json!(["1", "3"]), vec!["2"], "Both notes change the same color setting"),
        (SHOTS_5_6_7, json!({"2": {"clips": ["shot5", "shot6", "shot7"]}}), json!(["1", "3"]), vec!["2"], "Both notes change the same color setting"),
        (WORDS, json!({"1": {"clip": "cap2"}}), json!(["2"]), vec!["1"], "Both notes change the same words"),
        (WORDS, json!({"1": {"clip": "cap3"}, "2": {"clip": "cap3"}}), json!([]), vec!["1", "2"], "Both notes change the same words"),
    ] {
        let first = s.start(notes);
        assert_eq!(first["waiting"], json!([]));
        for approve in [json!("all"), Value::Null, json!([])] {
            let r = s.then(&first, json!({"adjust": adjust, "approve": approve}));
            assert!(worst(&r).0 >= -20. && worst(&r).1 <= 0.5, "{adjust} {approve}: {:?}", worst(&r));
            // "All" adds nothing: it also lists what waits, and that is the same here.
            assert_eq!((&r["applied"], waits(&r)), (&stay, out.clone()), "{adjust} {approve}");
            for w in r["waiting"].as_array().unwrap() {
                assert_eq!((&w["was_approved"], &w["why"]), (&json!(true), &json!(why)), "{w}");
                assert_eq!(w["check"]["goes"].as_str().unwrap().starts_with("By itself, this changes only the words"), notes == WORDS, "{w}");
                let line = format!("It does not go with note {}: {why}", w["conflicts_with"].as_str().unwrap());
                assert!(report(&r).contains(&line), "{}", report(&r));
            }
            // Later runs keep saying so.
            for approve in [json!("all"), Value::Null] {
                let later = s.then(&r, json!({"approve": approve}));
                assert_eq!((&later["applied"], &later["waiting"]), (&stay, &r["waiting"]), "{approve}");
            }
        }
    }
}

#[test]
fn a_yes_by_name_still_cannot_join_two_edits_that_clash() {
    let s = Steps::new();
    let first = s.start(VOICE);
    let e = s.on(&first, json!({"adjust": {"1": {"to": 1080}}, "approve": ["1"]})).unwrap_err();
    assert!(e.contains("Notes 1 and 2 do not go together"), "{e}");
    // Both were moved, and the person chooses one.
    let r = s.then(&first, json!({"adjust": {"1": {"to": 1080}, "2": {"to": 1300}}, "approve": ["2"]}));
    assert_eq!((&r["applied"], waits(&r)), (&json!(["2"]), vec!["1"]));
    let r = s.then(&r, json!({"undo": ["2"], "approve": ["1"]}));
    assert_eq!((&r["applied"], waits(&r)), (&json!(["1"]), vec![]));
}

#[test]
fn an_edit_that_names_a_clip_twice_is_refused() {
    let s = Steps::new();
    for (notes, clips) in [(VOICE, json!(["voice", "voice", "voice"])), (SHOTS_5_6_7, json!(["shot5", "shot5"]))] {
        let first = s.start(notes);
        let e = s.on(&first, json!({"adjust": {"1": {"clips": clips}}, "approve": "all"})).unwrap_err();
        assert!(e.contains("same clip twice"), "{e}");
    }
}

#[test]
fn an_edit_that_was_taken_out_is_listed_until_it_gets_a_yes_or_an_undo() {
    let s = Steps::new();
    let first = s.start(&format!("{VOICE}\n0:50-0:52 cut this\n{WORDS}"));
    let whole = json!(["1", "2", "3", "4", "5"]);
    // Out because it clashes, or because the yes was for something else.
    for (id, there, back) in [("1", json!({"to": 1080}), json!({"to": 750})), ("1", json!({"db": -60}), json!({"db": -20})), ("3", json!({"to": 1500}), json!({"to": 1300})), ("4", json!({"clip": "cap2"}), json!({"clip": "cap1"}))] {
        let out = s.then(&first, json!({"adjust": {id: there}}));
        assert_eq!(waits(&out), [id]);
        let same = s.then(&out, json!({}));
        assert_eq!((waits(&same), &same["waiting"][0]["was_approved"], &same["applied"]), (vec![id], &json!(true), &out["applied"]));
        let home = s.then(&same, json!({"adjust": {id: back}}));
        assert_eq!((waits(&home), &home["waiting"][0]["why"], &home["applied"]), (vec![id], &Value::Null, &out["applied"]));
        assert!(report(&home).contains("until it gets a new yes"));
        // Only its own id is a new yes, for words too.
        assert_eq!(s.then(&home, json!({"approve": [id]}))["applied"], whole);
        let all = s.then(&home, json!({"approve": "all"}));
        assert_eq!((waits(&all), &all["applied"], read(&all["movie"])), (vec![id], &out["applied"], read(&home["movie"])));
        // Taking it back is an answer too, and then it is an ordinary note again.
        for undo in [json!([id]), json!("all")] {
            let gone = s.then(&home, json!({"undo": undo}));
            assert!(waits(&gone).is_empty() && gone["undone"].as_array().unwrap().contains(&json!(id)), "{gone}");
            assert!(waits(&s.then(&gone, json!({}))).is_empty());
            assert!(s.on(&gone, json!({"undo": [id]})).unwrap_err().contains("nothing to undo"));
        }
    }
}

#[test]
fn a_change_file_that_already_holds_two_clashing_edits_is_put_right() {
    let s = Steps::new();
    let first = s.start(VOICE);
    // As an earlier build saved it: both approved after the first one was moved onto the second.
    let mut saved = read(&first["change"]);
    saved["review"]["proposals"][0]["edit"]["to"] = json!(1080);
    saved["review"]["proposals"][0]["adjusted"] = json!(true);
    saved.as_object_mut().unwrap().remove("held");
    for approve in [json!("all"), Value::Null] {
        // Nothing says which one was changed, so a person chooses.
        let r = s.go(json!({"change": saved, "approve": approve})).unwrap();
        assert_eq!((&r["applied"], waits(&r), worst(&r).0), (&json!([]), vec!["1", "2"], 0.));
        assert_eq!(s.then(&r, json!({"approve": ["2"]}))["applied"], json!(["2"]));
    }
}

#[test]
fn the_same_request_twice_is_made_once_until_one_of_them_changes() {
    let s = Steps::new();
    let twice = "Lower the voice by 20 dB from 0:10 to 0:30\nLower the voice by 20 dB from 0:10 to 0:30";
    let first = s.start(twice);
    assert_eq!((&first["applied"], worst(&first).0), (&json!(["1", "2"]), -20.));
    let r = s.then(&first, json!({"adjust": {"1": {"db": -19}}, "approve": "all"}));
    assert_eq!((&r["applied"], waits(&r), worst(&r).0), (&json!(["2"]), vec!["1"], -20.));
}

#[test]
fn only_the_edit_that_was_changed_last_goes_out() {
    let s = Steps::new();
    let first = s.start(VOICE);
    let second = s.then(&first, json!({"adjust": {"2": {"db": -15}}, "approve": ["2"]}));
    assert_eq!((&second["applied"], waits(&second)), (&json!(["1", "2"]), vec![]));
    let third = s.then(&second, json!({"adjust": {"1": {"to": 1080}}, "approve": "all"}));
    assert_eq!((&third["applied"], waits(&third)), (&json!(["2"]), vec!["1"]));
}

#[test]
fn more_clashes_than_are_listed_never_let_one_through() {
    let s = Steps::new();
    let notes: Vec<String> = (0..110).map(|i| format!("frame {} to frame {} lower the voice by {} dB", i * 60, i * 60 + 50, 10 + i % 10)).collect();
    let first = s.start(&notes.join("\n"));
    assert_eq!(first["applied"].as_array().unwrap().len(), 110);
    let adjust: serde_json::Map<String, Value> = (0..110).map(|i| ((i + 1).to_string(), json!({"from": i, "to": 7000}))).collect();
    let out = s.then(&first, json!({"adjust": adjust}));
    assert_eq!((&out["applied"], waits(&out).len(), worst(&out).0), (&json!([]), 110, 0.));
    for (approve, why) in [(json!("all"), "disagree too often"), (first["applied"].clone(), "do not go together")] {
        for from in [&first, &out] {
            assert!(s.on(from, json!({"adjust": adjust, "approve": approve})).unwrap_err().contains(why));
        }
    }
    // As an earlier build could save it: all of them approved, and all in one place.
    let mut saved = read(&out["change"]);
    (saved["approved"], saved["held"]) = (first["applied"].clone(), json!([]));
    for approve in [json!("all"), Value::Null] {
        assert!(s.go(json!({"change": saved, "approve": approve})).unwrap_err().contains("Too many"));
    }
}

/// Many random lists, changed by hand again and again, against a sum that is written out here.
#[test]
fn no_row_of_changes_by_hand_and_yeses_adds_up() {
    let mut seed = 5u64;
    let mut random = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((seed >> 33) % n) as i64 };
    let (mut runs, mut waited, mut again, mut refused) = (0, 0, 0, 0);
    for _ in 0..60 {
        let s = Steps::new();
        let notes: Vec<String> = (0..6).map(|i| if i < 3 { format!("Lower the voice by {} dB from 0:{} to 0:{}", 5 + random(16), 10 + i * 15, 20 + i * 15) } else { format!("Contrast -0.{} on shot {}", 1 + random(5), i + 2) }).collect();
        let mut last = s.start(&notes.join("\n"));
        assert_eq!(last["applied"].as_array().unwrap().len(), 6);
        for _ in 0..6 {
            let mut adjust = json!({});
            for _ in 0..1 + random(3) {
                let i = random(6);
                let from = 250 + random(40) * 25;
                adjust[(i + 1).to_string()] = match (i < 3, random(4)) {
                    (true, 0) => json!({"db": -(1 + random(20))}),
                    (true, _) => json!({"from": from, "to": from + 50 + random(500)}),
                    (false, 0) => json!({"value": -(1 + random(5)) as f64 / 10.}),
                    (false, _) => json!({"clips": [format!("shot{}", 4 + random(5))]}),
                };
            }
            // Everything, nothing, or by name some of those that just changed or still wait.
            let known: std::collections::BTreeSet<&str> = waits(&last).into_iter().chain(adjust.as_object().unwrap().keys().map(String::as_str)).collect();
            let named: Vec<&str> = known.into_iter().filter(|_| random(3) > 0).collect();
            let approve = [json!("all"), Value::Null, json!(named), json!(named)][random(4) as usize].clone();
            let done = match s.on(&last, json!({"adjust": adjust, "approve": approve})) {
                Ok(done) => done,
                Err(e) => {
                    // Two that meet are never both made, whoever says yes.
                    assert!(approve.is_array() && e.contains("do not go together"), "{e}");
                    refused += 1;
                    continue;
                }
            };
            assert!(worst(&done).0 >= -20. && worst(&done).1 <= 0.5, "{notes:?} {adjust}: {:?}", worst(&done));
            // Whatever was in the movie, or waited for a new yes, is in it or waits now.
            let seen = |r: &Value| -> std::collections::BTreeSet<String> {
                let again = r["waiting"].as_array().unwrap().iter().filter(|w| w["was_approved"] == true).map(|w| w["id"].to_string());
                r["applied"].as_array().unwrap().iter().map(Value::to_string).chain(again).collect()
            };
            assert!(seen(&done).is_superset(&seen(&last)), "{notes:?} {adjust}");
            (runs, waited, again) = (runs + 1, waited + waits(&done).len(), again + approve.as_array().map_or(0, Vec::len));
            last = done;
        }
    }
    println!("{runs} runs after changes by hand, {waited} times an edit waited, {again} yeses by name were taken and {refused} lists of them refused");
    assert!(waited > 200 && again > 100 && refused > 20);
}
