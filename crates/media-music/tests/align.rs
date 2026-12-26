mod common;
use common::*;
use serde_json::{json, Value};
use std::time::Instant;

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| if x.is_object() { x["time"].as_f64().unwrap() } else { x.as_f64().unwrap() }).collect()
}

/// The rules written out again, slowly, for every pair of a cut and a line of dialogue.
fn obeys(before: &[f64], after: &[f64], marks: &[f64], speech: &[(f64, f64)], limit: f64, shortest: f64, fps: Option<f64>) -> usize {
    let mut moved = 0;
    for (a, b) in before.iter().zip(after) {
        if a == b { continue }
        moved += 1;
        assert!((a - b).abs() <= limit + 1e-6, "{a} went to {b}");
        let near = marks.iter().map(|m| (m - b).abs()).fold(f64::MAX, f64::min);
        assert!(near <= fps.map_or(1e-9, |f| 1. / f), "{b} is {near} from a beat");
        if let Some(f) = fps { assert!((b * f - (b * f).round()).abs() < 1e-6, "{b} is not on a frame") }
        for (s, e) in speech {
            assert!(!(*s < *b && *b < *e), "{b} is inside dialogue {s}-{e}");
            assert!(a.max(*b) <= *s + 1e-9 || a.min(*b) >= *e - 1e-9, "{a} to {b} crosses dialogue {s}-{e}");
        }
    }
    let mut order: Vec<usize> = (0..before.len()).collect();
    order.sort_by(|x, y| before[*x].total_cmp(&before[*y]));
    for w in order.windows(2) {
        let (was, now) = (before[w[1]] - before[w[0]], after[w[1]] - after[w[0]]);
        assert!(now >= shortest.min(was) - 1e-6, "a shot went from {was} to {now}");
    }
    moved
}

fn half_seconds(n: usize) -> Vec<f64> {
    (0..n).map(|i| i as f64 * 0.5).collect()
}

#[test]
fn a_known_edit_and_an_exact_undo() {
    let d = tempfile::tempdir().unwrap();
    let beats: Vec<f64> = (0..40).map(|i| i as f64 * 0.5).collect();
    let downs: Vec<f64> = beats.iter().step_by(4).copied().collect();
    let cuts = json!([
        {"id": "exact", "time": 1.0}, {"id": "near", "time": 2.1}, {"id": "bar", "time": 3.8}, {"id": "speech", "time": 5.6},
        {"id": "beside speech", "time": 7.2}, {"id": "locked", "time": 9.1, "locked": true}, {"id": "refused", "time": 10.1, "approved": false},
        {"id": "video", "time": 0.1 + 12.0 + 0.2}, {"id": "sound", "time": 0.1 + 12.0 + 0.2}, {"id": "far", "time": 14.249999999999998}]);
    let r = job("align", &d.path().join("a"), json!({"cuts": cuts, "beats": beats, "downbeats": downs, "limit_ms": 200, "dialogue_margin_ms": 0,
        "protected": [{"start": 5.2, "end": 6.4}, {"start": 7.0, "end": 7.15}]}));
    let after = numbers(&r["after"]);
    println!("{after:?}");
    assert_eq!(after, [1., 2., 4., 5.6, 7.2, 9.1, 10.1, 12.5, 12.5, 14.249999999999998].map(|x| if x == 12.5 { 12.5 } else { x }));
    let why: Vec<_> = r["changes"].as_array().unwrap().iter().map(|c| c["reason"].as_str().unwrap_or("")).collect();
    assert_eq!(why, ["already on the beat", "", "", "already inside dialogue", "dialogue is in the way", "locked", "locked", "", "", "no beat within the limit"]);
    assert_eq!(r["after"][7]["id"], "video", "other fields travel with a cut");

    // Undo from the saved receipt gives back the same text, digit for digit.
    let receipt = d.path().join("a/receipt.json");
    let u = job("align-undo", &d.path().join("u"), json!({"result": receipt, "cuts": r["after"]}));
    assert_eq!(u["cuts"].to_string(), cuts.to_string());
    assert_eq!(u["restored"], 4);
    let mut touched = r["after"].clone();
    touched[0]["time"] = json!(1.01);
    let u = job("align-undo", &d.path().join("v"), json!({"result": receipt, "cuts": touched}));
    assert!(u["error"].as_str().unwrap().contains("changed after"));
}

#[test]
fn random_edits_never_break_a_rule_and_always_undo() {
    let d = tempfile::tempdir().unwrap();
    let mut r = Random(4242);
    let (mut moved, mut all) = (0, 0);
    for round in 0..60 {
        let mut t = r.next();
        let beats: Vec<f64> = (0..400).map(|_| { t += 0.35 + r.next() * 0.3; t }).collect();
        let mut s = 0.;
        let speech: Vec<(f64, f64)> = (0..60).map(|_| { let a = s + r.next() * 3.; s = a + r.next() * 2.; (a, s) }).collect();
        let cuts: Vec<f64> = (0..120).map(|_| r.next() * t).collect();
        let (limit, shortest) = (0.05 + r.next() * 0.5, r.next() * 0.8);
        let fps = [None, Some(25.), Some(30000. / 1001.)][round % 3];
        let c = json!({"cuts": cuts, "beats": beats, "limit_ms": limit * 1000., "shortest_shot": shortest, "fps": fps,
            "protected": speech.iter().map(|p| json!({"start": p.0, "end": p.1})).collect::<Vec<_>>()});
        let a = job("align", &d.path().join(format!("{round}")), c);
        moved += obeys(&cuts, &numbers(&a["after"]), &beats, &speech, limit, shortest, fps);
        all += cuts.len();
        let u = job("align-undo", &d.path().join(format!("u{round}")), json!({"result": a}));
        assert!(numbers(&u["cuts"]).iter().zip(&cuts).all(|(a, b)| a.to_bits() == b.to_bits()));
    }
    println!("{moved} of {all} random cuts moved, no rule broken, every undo identical");
    assert!(moved * 4 > all);
}

#[test]
fn close_cuts_are_solved_together() {
    let d = tempfile::tempdir().unwrap();
    // Taken one at a time, the first cut would take the beat at 2.0 and strand the second.
    let r = job("align", &d.path().join("a"), json!({"cuts": [1.76, 2.1], "beats": [1.5, 2.0], "limit_ms": 300}));
    assert_eq!(r["after"], json!([1.5, 2.0]));
    let r = job("align", &d.path().join("b"), json!({"cuts": [1.95, 2.1], "beats": [1.0, 2.0, 3.0], "limit_ms": 300}));
    assert_eq!(r["moved"], 0, "either move would shorten a shot that is already very short");
    let r = job("align", &d.path().join("c"), json!({"cuts": [1.95, 2.1], "beats": [1.0, 2.0, 3.0], "limit_ms": 300, "shortest_shot": 0.05}));
    assert_eq!(r["after"], json!([2.0, 2.1]), "one beat takes one cut");
}

#[test]
fn options_and_errors() {
    let d = tempfile::tempdir().unwrap();
    let beats: Vec<f64> = (0..20).map(|i| i as f64).collect();
    let go = |n: &str, c: Value| job("align", &d.path().join(n), c);
    let r = go("a", json!({"cuts": [12.4], "beats": beats, "snap_to": "half-beats"}));
    assert_eq!(r["after"], json!([12.5]));
    let r = go("b", json!({"cuts": [12.9], "beats": beats, "music_start": 10, "music_from": 4.25, "limit_ms": 300}));
    assert_eq!(r["after"], json!([12.75]));
    let r = go("c", json!({"cuts": [5.1, 8.1], "beats": beats, "downbeats": [0, 4, 8, 12, 16], "snap_to": "downbeats"}));
    assert_eq!(r["after"], json!([5.1, 8.0]));
    assert_eq!(go("d", json!({"cuts": [], "beats": beats}))["moved"], 0);
    for (i, (c, want)) in [
        (json!({"cuts": ["x"], "beats": beats}), "Cut 1 has no time"),
        (json!({"cuts": [1]}), "Run beat detection"),
        (json!({"cuts": [1], "beats": []}), "No steady beat"),
        (json!({"cuts": [1], "beats": beats, "fps": "fast"}), "fps must be"),
        (json!({"cuts": [1], "beats": beats, "snap_to": 4}), "snap_to must be"),
        (json!({"cuts": [1], "beats": beats, "beats_per_bar": 3.7}), "beats_per_bar must be a whole number"),
        (json!({"cuts": [1], "beats": beats, "protected": [{"start": 3}]}), "needs a start and an end"),
    ].into_iter().enumerate() {
        let r = go(&format!("e{i}"), c);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(want)), "{want}: {r}");
    }
}

#[test]
fn hears_a_click_track_and_refuses_music() {
    let d = tempfile::tempdir().unwrap();
    let mut truth = Vec::new();
    let mut x = vec![0f32; (62. * RATE) as usize];
    let mut t = 0.7;
    while t < 60. {
        // Third beat first: the bar starts on click 3. Tempo rises from 100 to 130.
        let accent = truth.len() % 3 == 2;
        let at = (t * RATE) as usize;
        for i in 0..900 {
            x[at + i] += (0.5 * (i as f64 / RATE * std::f64::consts::TAU * if accent { 1600. } else { 1000. }).sin() * (-(i as f64) / 200.).exp()) as f32;
        }
        truth.push(t);
        t += 60. / (100. + t / 2.);
    }
    let f = d.path().join("click.wav");
    wav(&f, &x, &x);
    let r = job("clicks", &d.path().join("a"), json!({"file": f}));
    let got = numbers(&r["beats"]);
    let r_beats = r["beats"].clone();
    assert_eq!(got.len(), truth.len(), "{r}");
    let worst = got.iter().zip(&truth).map(|(a, b)| (a - b).abs()).fold(0., f64::max);
    println!("{} clicks, worst {:.2} ms, beats per bar {}", got.len(), worst * 1000., r["beats_per_bar"]);
    assert!(worst < 0.002);
    assert_eq!(r["beats_per_bar"], 3);
    assert!((numbers(&r["downbeats"])[0] - truth[2]).abs() < 0.002);
    let r = job("align", &d.path().join("b"), json!({"file": f, "cuts": [truth[20] + 0.1]}));
    assert!((numbers(&r["after"])[0] - truth[20]).abs() < 0.002);

    // Opposite sides cancel in a mono mix, but the clicks are still there.
    let opposite: Vec<f32> = x.iter().map(|v| -v).collect();
    wav(&f, &x, &opposite);
    assert_eq!(job("clicks", &d.path().join("o"), json!({"file": f}))["beats"], r_beats);

    let s = song("iab.", |_| 120., 3);
    s.save(&f);
    assert!(job("clicks", &d.path().join("c"), json!({"file": f}))["error"].as_str().unwrap().contains("not a plain click track"));
    ffmpeg(&["-f", "lavfi", "-i", "anullsrc=d=5"], &d.path().join("s.wav"));
    assert!(job("clicks", &d.path().join("d"), json!({"file": d.path().join("s.wav")}))["error"].as_str().unwrap().contains("silent"));
}

#[test]
fn ten_thousand_cuts() {
    let d = tempfile::tempdir().unwrap();
    let mut r = Random(1);
    let beats: Vec<f64> = (0..40_000).map(|i| i as f64 * 0.5).collect();
    let cuts: Vec<f64> = (0..10_000).map(|_| r.next() * 20_000.).collect();
    let lines: Vec<(f64, f64)> = (0..5000).map(|i| (i as f64 * 4., i as f64 * 4. + 1.7)).collect();
    let speech: Vec<Value> = lines.iter().map(|l| json!({"start": l.0, "end": l.1})).collect();
    let begun = Instant::now();
    let a = job("align", &d.path().join("a"), json!({"cuts": cuts, "beats": beats, "protected": speech}));
    let took = begun.elapsed().as_secs_f64();
    println!("10,000 cuts on 40,000 beats with 5,000 lines: {} moved in {took:.2} s", a["moved"]);
    assert!(a["error"].is_null(), "{}", a["error"]);
    let moved = obeys(&cuts, &numbers(&a["after"]), &beats, &lines, 0.2, 0.3, None);
    assert_eq!(a["moved"], moved);
    assert!(moved > 2000, "{moved}");
    // Usually well under a second. The limit is loose because other work shares the computer.
    assert!(took < 20., "{took}");
}

#[test]
fn undo_does_not_throw_away_later_changes_to_a_cut() {
    let d = tempfile::tempdir().unwrap();
    let r = job("align", &d.path().join("a"), json!({"cuts": [{"time": 1.1, "id": "a", "title": "old"}], "beats": half_seconds(20)}));
    let mut now = r["after"].clone();
    now[0]["title"] = json!("new name");
    let u = job("align-undo", &d.path().join("u"), json!({"result": r, "cuts": now}));
    assert!(u["error"].is_string() || u["cuts"][0]["title"] == "new name", "the new name is lost without a word: {u}");
    // Only the time goes back. Whole numbers may return from the app as 1 or 1.0.
    assert_eq!(u["cuts"], json!([{"time": 1.1, "id": "a", "title": "new name"}]));
    let whole = |n: &str, t: Value| job("align-undo", &d.path().join(n), json!({"result": r, "cuts": [{"time": t, "id": "a"}]}));
    assert_eq!(whole("int", json!(1))["cuts"], whole("float", json!(1.0))["cuts"]);
    // Another cut in the same place, a lost cut and a cut locked since are all refused.
    for (n, cuts, want) in [("other", json!([{"time": 1.0, "id": "b"}]), "changed after"), ("none", json!([]), "changed after"),
        ("locked", json!([{"time": 1.0, "id": "a", "locked": true}]), "Unlock it")] {
        let u = job("align-undo", &d.path().join(n), json!({"result": r, "cuts": cuts}));
        assert!(u["error"].as_str().is_some_and(|e| e.contains(want)), "{want}: {u}");
    }
}

#[test]
fn cuts_do_not_snap_to_beats_before_the_music_starts() {
    let d = tempfile::tempdir().unwrap();
    // The music comes in at 10 s, from 4 s into the track. Nothing plays at 8 s.
    let r = job("align", &d.path().join("a"), json!({"cuts": [8.1], "beats": half_seconds(60), "music_start": 10, "music_from": 4}));
    assert_eq!(r["after"], json!([8.1]), "{}", r["changes"]);
    let r = job("align", &d.path().join("b"), json!({"cuts": [9.9, 10.6], "beats": half_seconds(60), "music_start": 10, "music_from": 4}));
    assert_eq!(r["after"], json!([10.0, 10.5]), "the first beat that is heard still counts");
}

#[test]
fn two_cuts_never_land_on_one_beat() {
    let d = tempfile::tempdir().unwrap();
    let r = job("align", &d.path().join("a"), json!({"cuts": [5.9, {"time": 6.0, "locked": true}], "beats": half_seconds(20), "shortest_shot": 0}));
    assert_ne!(r["after"][0], r["after"][1]["time"], "the shot between them is gone");
    let r = job("align", &d.path().join("b"), json!({"cuts": [5.9, {"time": 6.0, "locked": true}], "beats": half_seconds(20), "shortest_shot": 0, "fps": 25}));
    assert!(r["after"][0].as_f64().unwrap() <= 5.96 + 1e-9, "at least one frame stays: {}", r["after"]);
}

#[test]
fn a_lock_of_the_wrong_type_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let r = job("align", &d.path().join("a"), json!({"cuts": [{"time": 1.1, "locked": "true"}], "beats": half_seconds(20)}));
    assert!(r["error"].is_string() || r["moved"] == 0, "a cut marked locked was moved: {}", r["after"]);
    for (i, (key, v)) in [("locked", json!(1)), ("locked", json!("yes")), ("approved", json!("false")), ("approved", json!(0))].into_iter().enumerate() {
        let r = job("align", &d.path().join(format!("{i}")), json!({"cuts": [0.5, {"time": 1.1, key: v}], "beats": half_seconds(20)}));
        assert_eq!(r["error"], format!("Cut 2: {key} must be true or false"));
    }
    let r = job("align", &d.path().join("null"), json!({"cuts": [{"time": 1.1, "locked": null, "approved": true}], "beats": half_seconds(20)}));
    assert_eq!(r["moved"], 1);
}
