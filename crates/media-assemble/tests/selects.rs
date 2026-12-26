mod common;
use common::*;
use serde_json::{json, Value};

fn shows(folder: &std::path::Path) -> (Vec<Value>, Vec<Vec<Line>>, Vec<f64>) {
    let (mut takes, mut lines, mut lengths) = (vec![], vec![], vec![]);
    for (i, text) in [include_str!("data/podcast.txt"), include_str!("data/unseen.txt")].iter().enumerate() {
        let (w, l, d) = dialogue(text, 3 + i as u64);
        takes.push(json!({"id": format!("Show {}", i + 1), "file": stub(folder, &format!("show{}.mp4", i + 1)), "duration": d, "words": w}));
        lines.push(l);
        lengths.push(d);
    }
    (takes, lines, lengths)
}

/// Lines a person would want for each brief, picked by hand from the dialogues.
const WANTED: &[(&str, &[(usize, &str)])] = &[
    ("wood and plywood", &[(0, "pile of old plywood"), (0, "keep any of the wood"), (0, "expensive wood before"), (0, "ruin cheap wood"), (1, "in a plywood box")]),
    ("what a boat costs, hours and materials", &[(0, "what a boat should cost"), (0, "add up the materials")]),
    ("the photo of the fox on the car", &[(1, "waiting for one fox"), (1, "pack up the car"), (1, "photo on my phone")]),
    ("salt in the stew", &[(1, "making a lentil stew"), (1, "It needs salt"), (1, "always needs salt")]),
    ("which camera and lens", &[(1, "What camera do you carry"), (1, "one long lens"), (1, "lens weighs"), (1, "Every time I bring the camera")]),
];

#[test]
fn finds_what_was_asked_and_keeps_the_rest() {
    let d = tempfile::tempdir().unwrap();
    let (takes, lines, lengths) = shows(d.path());
    let small = ["and", "a", "what", "the", "of", "on", "in", "which"];
    let (mut ours, mut plain) = ([0usize; 3], [0usize; 3]);
    for (k, (brief, want)) in WANTED.iter().enumerate() {
        let r = ok("selects", &d.path().join(k.to_string()), &json!({"brief": brief, "takes": takes}));
        check_timeline(&r["timeline"], &[("show1.mp4", lengths[0]), ("show2.mp4", lengths[1])], 1.);
        for (i, t) in takes.iter().enumerate() {
            assert_eq!(cut_words(&r["timeline"], &format!("show{}.mp4", i + 1), items(&t["words"])), 0);
        }
        let spot = |(show, part): &(usize, &str)| { let l = lines[*show].iter().find(|l| l.text.contains(part)).unwrap_or_else(|| panic!("{part}")); (*show, l.start, l.end) };
        let truth: Vec<_> = want.iter().map(spot).collect();
        let hit = |c: &Value, t: &(usize, f64, f64)| c["take"] == json!(format!("Show {}", t.0 + 1)) && n(&c["in"]) <= t.1 + 0.04 && n(&c["out"]) >= t.2 - 0.04;
        let clips = track(&r["timeline"], "V1");
        ours[0] += clips.iter().filter(|c| truth.iter().any(|t| hit(c, t))).count();
        ours[1] += clips.len();
        ours[2] += truth.iter().filter(|t| clips.iter().any(|c| hit(c, t))).count();
        // The simple way: every line that holds one of the words.
        let keys: Vec<&str> = brief.split([' ', ',']).filter(|w| !w.is_empty() && !small.contains(w)).collect();
        let found: Vec<(usize, f64, f64)> = lines.iter().enumerate().flat_map(|(s, all)| all.iter().filter(|l| keys.iter().any(|k| l.text.to_lowercase().contains(k))).map(move |l| (s, l.start, l.end))).collect();
        plain[0] += found.iter().filter(|f| truth.contains(f)).count();
        plain[1] += found.len();
        plain[2] += truth.iter().filter(|t| found.contains(t)).count();
        println!("{brief}: {:?}", clips.iter().map(|c| c["about"]["text"].as_str().unwrap()).collect::<Vec<_>>());
    }
    let total: usize = WANTED.iter().map(|w| w.1.len()).sum();
    let rate = |x: [usize; 3]| (x[0] as f64 / x[1] as f64, x[2] as f64 / total as f64);
    let ((p, r), (plain_p, plain_r)) = (rate(ours), rate(plain));
    println!("selects: precision {p:.2} recall {r:.2}. word search: precision {plain_p:.2} recall {plain_r:.2}");
    assert!(p >= 0.9 && r == 1. && p > plain_p + 0.2, "worse than when it was measured");
}

#[test]
fn rejects_stay_available_and_choices_stick() {
    let d = tempfile::tempdir().unwrap();
    let (mut a, mut b, mut r) = (vec![], vec![], Random(8));
    let mut t = say(&mut a, "The battery lasts two full days when you turn the radio off.", "", 1., &mut r);
    t = say(&mut a, "It charges in an hour. We tested the battery in the snow and it died at noon.", "", t + 5., &mut r);
    t = say(&mut a, "My cousin sells boats.", "", t + 5., &mut r);
    let e = say(&mut b, "The battery lasts two whole days when you turn the radio off.", "", 1., &mut r);
    let takes = json!([{"id": "A", "file": stub(d.path(), "a.mp4"), "duration": t + 3., "words": a}, {"id": "B", "file": stub(d.path(), "b.mp4"), "duration": e + 0.4, "words": b, "rating": 5}]);
    let base = json!({"brief": "battery", "takes": takes});
    let r1 = ok("selects", &d.path().join("1"), &base);
    let clips = track(&r1["timeline"], "V1");
    assert_eq!(clips.len(), 2, "{r1}");
    // The rated version wins, and the other version hangs under it with its own times.
    assert_eq!(clips[1]["take"], "B");
    let other = &clips[1]["about"]["alternatives"][0];
    assert!(other["take"] == "A" && n(&other["out"]) > n(&other["in"]) && other["source"].as_str().unwrap().ends_with("a.mp4"), "{}", clips[1]);
    assert!(clips[0]["about"]["text"].as_str().unwrap().starts_with("We tested"), "{}", clips[0]);
    assert!(items(&r1["warnings"]).iter().any(|w| w.as_str().unwrap().contains("handles are shorter")), "clip B has under half a second after it");
    let (keep, drop) = (other["id"].clone(), clips[0]["about"]["id"].clone());
    let mut again = base.clone();
    again["include"] = json!([keep]);
    again["exclude"] = json!([drop]);
    let r2 = ok("selects", &d.path().join("2"), &again);
    let ids: Vec<&Value> = track(&r2["timeline"], "V1").iter().map(|c| &c["about"]["id"]).collect();
    assert!(ids.contains(&&keep) && !ids.contains(&&drop), "{ids:?}");
    assert!(items(&r2["rejected"]).iter().any(|x| x["id"] == drop && x["reason"].as_str().unwrap().contains("You left")));
    // Every moment is on one side or the other, in both passes.
    for r in [&r1, &r2] {
        assert_eq!(track(&r["timeline"], "V1").len() + items(&r["rejected"]).len(), r["counts"]["moments"].as_u64().unwrap() as usize);
    }
    // A word nobody said is reported instead of quietly ignored.
    let r3 = ok("selects", &d.path().join("3"), &json!({"brief": "battery drone", "takes": takes}));
    assert_eq!(r3["not_found"], json!(["drone"]));
    let r4 = ok("selects", &d.path().join("4"), &json!({"brief": "helicopter", "takes": takes}));
    assert!(track(&r4["timeline"], "V1").is_empty() && !items(&r4["warnings"]).is_empty());
    assert!(job("selects", &d.path().join("5"), &json!({"brief": "the and of", "takes": takes}))["error"].as_str().unwrap().contains("Say what to look for"));
}

/// Words are compared as they are written, so "Wi-Fi" is no proof that nobody says "wifi".
#[test]
fn a_word_that_is_not_found_is_not_denied() {
    let d = tempfile::tempdir().unwrap();
    let (words, end) = spoken("The Wi-Fi code is on the wall behind the plant. OK, the lift goes up to the fourth floor. Send an e-mail to the desk if you get lost.");
    for (i, brief) in ["wifi code", "4th floor", "okay lift", "send email"].iter().enumerate() {
        let r = ok("selects", &d.path().join(i.to_string()), &json!({"brief": brief, "file": stub(d.path(), "a.mp4"), "duration": end + 2., "words": words}));
        assert!(items(&r["not_found"]).len() == 1 && items(&r["warnings"]).iter().any(|w| w.as_str().unwrap().contains(r["not_found"][0].as_str().unwrap())), "{}", r["warnings"]);
        let shown = format!("{} {} {}", r["warnings"], r["timeline"]["clips"], r["rejected"]);
        assert!(!shown.contains("Nobody says") && !shown.contains("but not"), "{shown}");
    }
    // A moment with one of two words does not deny the other.
    let r = ok("selects", &d.path().join("two"), &json!({"brief": "desk plant", "file": stub(d.path(), "a.mp4"), "duration": end + 2., "words": words}));
    let shown = format!("{} {}", r["timeline"]["clips"], r["rejected"]);
    assert!(shown.contains("desk") && shown.contains("plant") && !shown.contains("but not"), "{shown}");
}

#[test]
fn cuts_land_on_the_beat_without_touching_words() {
    let d = tempfile::tempdir().unwrap();
    let (takes, _, lengths) = shows(d.path());
    let beats: Vec<f64> = (0..400).map(|i| 0.13 + i as f64 * 60. / 128.).collect();
    let base = json!({"brief": "boat wood fox camera salt bread lens cow saw", "takes": takes, "minimum_match": 0.05, "seconds": 120});
    let mut with = base.clone();
    with["beats"] = json!(beats);
    let on = |r: &Value| {
        let clips = track(&r["timeline"], "V1");
        let cuts: Vec<f64> = clips.iter().skip(1).map(|c| n(&c["at"])).collect();
        (cuts.iter().filter(|c| beats.iter().any(|b| (b - **c).abs() <= 0.0175)).count(), cuts.len())
    };
    let (plain, r) = (ok("selects", &d.path().join("a"), &base), ok("selects", &d.path().join("b"), &with));
    check_timeline(&r["timeline"], &[("show1.mp4", lengths[0]), ("show2.mp4", lengths[1])], 1.);
    println!("cuts on a beat: {:?} with beats, {:?} without. reported {}", on(&r), on(&plain), r["counts"]["cuts_on_beat"]);
    assert_eq!(on(&r).0, r["counts"]["cuts_on_beat"].as_u64().unwrap() as usize);
    assert!(on(&r).0 > on(&plain).0);
    for (i, t) in takes.iter().enumerate() {
        assert_eq!(cut_words(&r["timeline"], &format!("show{}.mp4", i + 1), items(&t["words"])), 0);
    }
}

/// Words may run up to two seconds past the end. The clips must not.
#[test]
fn clips_stay_inside_the_recording() {
    let d = tempfile::tempdir().unwrap();
    let (words, end) = spoken("We sold the boat by the harbor.");
    let length = end - 1.5;
    let r = ok("selects", &d.path().join("a"), &json!({"brief": "boat harbor", "file": stub(d.path(), "a.mp4"), "duration": length, "words": words}));
    let out = n(&r["timeline"]["clips"][0]["out"]);
    assert!(out <= length + 1e-6 && warned(&r, "after the end of the recording"), "the recording ends at {length}, the clip at {out}");
}

/// Without punctuation or a pause the whole talk is one sentence.
#[test]
fn selects_keep_to_their_length_limits() {
    let d = tempfile::tempdir().unwrap();
    let (words, end) = spoken(&"we walked along the harbor road and talked about boats while gulls circled overhead ".repeat(60));
    let r = ok("selects", &d.path().join("a"), &json!({"brief": "harbor", "seconds": 20, "max_moment_seconds": 25, "handle_seconds": 0, "file": stub(d.path(), "a.mp4"), "duration": end + 2., "words": words}));
    let long = n(&r["timeline"]["duration"]);
    assert!(long > 5. && long <= 20. && warned(&r, "no punctuation") && warned(&r, "only part of a sentence"), "asked for a 20 second reel, got {long} seconds and no warning");
}

/// One person tells a long story while another takes a phone call.
#[test]
fn a_reel_does_not_play_the_same_seconds_twice() {
    let d = tempfile::tempdir().unwrap();
    let (mut words, mut r) = (vec![], Random(2));
    let story = "We took the old harbor road because the bridge was closed and the night was cold and long and my brother kept on singing about fish while the engine coughed and rattled and we counted every single lamp along the water until we finally reached the little cafe by the lighthouse where everyone was waiting for us with soup.";
    let end = say(&mut words, story, "A", 1., &mut r);
    let mut t = 3.;
    for s in ["Hold on please.", "Yes I am here.", "No not yet.", "The harbor office closes at five.", "Thank you."] {
        t = say(&mut words, s, "B", t, &mut r) + 0.5;
    }
    let r = ok("selects", &d.path().join("a"), &json!({"brief": "harbor", "file": stub(d.path(), "a.mp4"), "duration": end + 2., "words": words}));
    assert!(repeats(&r["timeline"]) < 0.05, "{:.1} seconds play twice", repeats(&r["timeline"]));
}
