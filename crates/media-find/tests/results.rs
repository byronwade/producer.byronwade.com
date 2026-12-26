//! Search and suggestions give what is there, whole, and inside its own shot.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

#[test]
fn a_line_longer_than_the_shot_does_not_crash() {
    // Ordinary cuts at 30 frames a second.
    let times = |n: u32| (n as f64 / 30. * 1e6).round() / 1e6;
    let mut bad = (0..600).flat_map(|a| (a + 45..a + 150).map(move |z| (times(a), times(z)))).filter(|s| s.1 - (s.1 - s.0) < s.0);
    let shot = bad.next().unwrap();
    let count = 1 + bad.count();
    println!("{count} of {} ordinary shots; first {shot:?}", 600 * 105);
    let b = Bench::new();
    let file = b.footage("a.mp4");
    colored(&file, &["red"], 24.);
    let list = b.dir.path().join("receipt.json");
    fs::write(&list, json!({"source": file, "shots": [{"start": 0., "end": shot.0}, {"start": shot.0, "end": shot.1}, {"start": shot.1, "end": 24.}]}).to_string()).unwrap();
    b.fake("find-index", json!({"paths": "footage", "shots": [list], "every": 0.5})).unwrap();
    let ask = |end: f64| b.fake("find-suggest", json!({"per_line": 20, "lines": [{"text": "It was painted red.", "start": 0., "end": end}]}));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ask(12.)));
    assert!(r.is_ok(), "find-suggest crashed on the shot {shot:?}");
}

#[test]
fn clips_that_are_gone_do_not_hide_the_ones_that_are_here() {
    let b = Bench::new();
    fs::create_dir(b.footage("old")).unwrap();
    picture(&b.footage("old/0.png"), "red");
    for i in 1..160 { fs::copy(b.footage("old/0.png"), b.footage(&format!("old/{i}.png"))).unwrap(); }
    picture(&b.footage("here.png"), "0xb03030");
    look(&b);
    let ask = || b.fake("find-search", json!({"query": "red"})).unwrap();
    let inside = b.fake("find-search", json!({"query": "red", "within": [b.footage("here.png")]})).unwrap();
    assert_eq!(inside["moments"].as_array().unwrap().len(), 1, "control");
    fs::remove_dir_all(b.footage("old")).unwrap();
    let r = ask();
    assert_eq!(r["moments"].as_array().unwrap().len(), 1, "{r}");
}

#[test]
fn a_repeated_subject_does_not_run_out_while_shots_are_left() {
    let b = Bench::new();
    // Made in RGB: as ordinary video colors, some of these reds would come out identical.
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=320x180,format=gbrp,geq=r='255-N':g=0:b=0", "-frames:v", "80"], &b.footage("%d.png"));
    let contents: std::collections::HashSet<_> = fs::read_dir(b.footage("")).unwrap().map(|f| fs::read(f.unwrap().path()).unwrap()).collect();
    assert_eq!(contents.len(), 80);
    look(&b);
    let lines: Vec<Value> = (0..70).map(|i| json!({"text": "It was painted red.", "start": i, "end": i + 1})).collect();
    let r = b.fake("find-suggest", json!({"lines": lines, "per_line": 1})).unwrap();
    let served = r["lines"].as_array().unwrap().iter().filter(|l| l["suggestions"][0].is_object()).count();
    assert_eq!(served, 70, "80 fitting shots for 70 lines, but only {served} lines were served");
}

#[test]
fn copies_of_one_shot_are_not_offered_as_different_shots() {
    let b = Bench::new();
    colored(&b.footage("a.mp4"), &["red"], 3.);
    fs::copy(b.footage("a.mp4"), b.footage("backup.mp4")).unwrap();
    look(&b);
    assert_eq!(suggested(&b).len(), 1, "{:?}", suggested(&b));
}

#[test]
fn a_suggested_cut_does_not_begin_in_the_shot_before() {
    let b = Bench::new();
    // Green for 40 frames, then red: the cut is at 1.33333 s.
    ffmpeg(&["-f", "lavfi", "-i", "color=green:s=320x180:r=30:d=5,drawbox=c=red:t=fill:enable='gte(n,40)'", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &b.footage("a.mp4"));
    look(&b);
    let r = b.fake("find-suggest", json!({"lines": [{"text": "It was painted red.", "start": 0., "end": 9.}]})).unwrap();
    let start = r["lines"][0]["suggestions"][0]["use"]["in"].as_f64().unwrap();
    let shown = (start * 30. + 1e-6).floor();
    assert!(shown >= 40., "in is {start}, when frame {shown} of the green shot is still on screen");
}

/// What only might fit is kept apart, never counted as found, and never there for something else.
#[test]
fn possible_matches_are_a_list_of_their_own() {
    let b = Bench::new();
    for (name, color) in [("1.png", "red"), ("2.png", "0xe00000"), ("3.png", "0xd00000"), ("4.png", "0xc00000"), ("blue.png", "blue")] { picture(&b.footage(name), color) }
    look(&b);
    let ask = |query: &str| b.fake("find-search", json!({"query": query})).unwrap();
    let count = |r: &Value| (r["moments"].as_array().unwrap().len(), r["possible"].as_array().unwrap().len());
    let sure = ask("red");
    assert_eq!((count(&sure), sure["notes"].as_array().unwrap().len()), ((4, 0), 1), "{sure}");
    assert!(sure["notes"][0].as_str().unwrap().contains("Some are wrong"));
    // People fit even less than pink does, so they are told apart in another way.
    for (query, from, to) in [("pink", 3., 3.7), ("a person", 1., 3.)] {
        let r = ask(query);
        assert_eq!(count(&r), (0, 3), "{r}");
        assert_eq!(r["message"], "Nothing in this footage clearly looks like that.");
        assert!(r["notes"].to_string().contains("many of them are wrong"));
        for m in r["possible"].as_array().unwrap() {
            assert!(m["match"] == "possible" && !m["file"].as_str().unwrap().ends_with("blue.png"), "{m}");
            assert!((from..to).contains(&m["strength"].as_f64().unwrap()), "{m}");
        }
    }
    let none = ask("green");
    assert_eq!((count(&none), &none["notes"]), ((0, 0), &json!([])), "{none}");
}
