//! Removing an object, checked against backgrounds that are known.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;

fn film(camera: Moves) -> Film {
    Film { w: 480, h: 270, n: 24, ..Film::new(camera) }
}

fn go(name: &str, film: &Film, more: Value) -> (Dir, Value, Score) {
    let d = Dir::new(name);
    film.save(&d);
    let before = std::fs::read(d.at("shot.mov")).unwrap();
    let mut c = json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov")});
    more.as_object().unwrap().iter().for_each(|(k, v)| c[k] = v.clone());
    let r = ok("plate", &d.at("out"), c);
    assert_eq!(before, std::fs::read(d.at("shot.mov")).unwrap(), "the original must stay as it was");
    let s = score(film, &d, &r);
    println!("{name}: {s:?}");
    assert_eq!(s.wrong, 0, "called certain, but not the true background: {s:?}");
    (d, r, s)
}

fn text(v: &Value) -> PathBuf {
    v.as_str().unwrap().into()
}

#[test]
fn a_still_camera_gives_the_true_background() {
    let (d, r, s) = go("still", &film(STILL), json!({}));
    assert!(s.db > s.floor_db - 1. && s.empty == 0. && s.doubt == 0., "{s:?}");
    assert!(s.flicker < s.flicker_floor * 1.15, "{s:?}");
    assert_eq!(r["check"]["outside_change"], 0.);
    // The same, seen from outside the crate: past the hole and its soft edge nothing differs.
    let (a, b, m) = (luma(&d.at("shot.mov")), luma(&text(&r["clean"])), grays(&d.at("mask.mov"), 480 * 270));
    for i in 0..a.len() {
        for k in (0..480 * 270).filter(|k| a[i][*k] != b[i][*k]) {
            let (x, y) = (k % 480, k / 480);
            let near = (y.saturating_sub(8)..(y + 9).min(270)).any(|y| (x.saturating_sub(8)..(x + 9).min(480)).any(|x| m[i][y * 480 + x] > 1311));
            assert!(near, "picture {i} changed at {x},{y}, far from the object");
        }
    }
}

#[test]
fn moving_cameras_and_light_stay_close_to_the_true_background() {
    let light = Film { light: |t| (0.75 + 0.5 * t as f32, 0.2 * (t as f32 * 9.).sin()), ..film(HAND) };
    for (name, f, least) in [("pan", film(PAN), 33.), ("zoom", film(ZOOM), 33.), ("hand", film(HAND), 33.), ("light", light, 32.)] {
        let (_d, _r, s) = go(name, &f, json!({}));
        assert!(s.db > least && s.slow < 2.5, "{name} {s:?}");
        assert_eq!(s.invented, 0, "{name} {s:?}");
    }
}

#[test]
fn what_was_never_shown_is_marked_and_listed_and_never_filled() {
    let f = Film { object: |t| Some((0.42 + 0.05 * t, 0.58)), ..film(STILL) };
    let (d, r, s) = go("parked", &f, json!({}));
    assert!(s.hidden > 500, "the fixture must hide something for good: {s:?}");
    assert_eq!(s.invented, 0, "{s:?}");
    assert!(s.empty > 0.3, "{s:?}");
    let v: Value = serde_json::from_slice(&std::fs::read(text(&r["frames_file"])).unwrap()).unwrap();
    let mask = luma(&text(&r["unfilled_mask"]));
    for (row, m) in v["frames"].as_array().unwrap().iter().zip(&mask) {
        let count = m.iter().filter(|p| **p > 128).count() as u64;
        assert_eq!(row[5].as_u64().unwrap() + row[6].as_u64().unwrap(), count, "the list and the mask must agree");
        let sum: u64 = (3..7).map(|i| row[i].as_u64().unwrap()).sum();
        assert_eq!(sum, row[2].as_u64().unwrap(), "every pixel of the hole has one fate");
    }
    assert!(r["never_visible"].as_array().unwrap().iter().any(|n| n["area"].is_object()));
    assert!(r["never_visible_percent"].as_f64().unwrap() > 20.);
    // It is striped in the clip, so nobody can take it for background.
    let (clean, truth) = (luma(&text(&r["clean"])), luma(&d.at("truth.mov")));
    let off: Vec<f64> = (0..480 * 270).filter(|k| mask[5][*k] > 128).map(|k| (clean[5][k] as f64 - truth[5][k] as f64).abs()).collect();
    assert!(off.iter().sum::<f64>() / off.len() as f64 > 15.);
    // Asked to, it leaves the original there instead, and still says so.
    let k = ok("plate", &d.at("keep"), json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov"), "unfilled": "keep"}));
    let (same, shot) = (luma(&text(&k["clean"])), luma(&d.at("shot.mov")));
    assert!((0..480 * 270).filter(|k| mask[5][*k] > 128).all(|k| same[5][k] == shot[5][k]));
    assert_eq!(k["never_visible_percent"], r["never_visible_percent"]);
}

#[test]
fn nothing_is_taken_from_across_a_cut() {
    // The same wall twice, once with nobody in front: only another shot shows what is hidden.
    let d = Dir::new("cut");
    let (w, h) = (480, 270);
    let hidden = Film { n: 12, object: |_| Some((0.45, 0.58)), ..film(STILL) };
    let other = Film { n: 12, object: |_| None, ..film(|_| [5000., 900., 0., 1., 0.]) };
    let mut shot = pipe(&d.at("shot.mov"), "rgb24", w, h, &["-c:v", "ffv1", "-pix_fmt", "yuv420p"]);
    let mut mask = pipe(&d.at("mask.mov"), "gray16le", w, h, &["-c:v", "ffv1"]);
    for f in [&hidden, &other] {
        for i in 0..12 {
            use std::io::Write;
            let (rgb, m) = f.draw(i, true, true);
            shot.stdin.as_mut().unwrap().write_all(&rgb).unwrap();
            mask.stdin.as_mut().unwrap().write_all(&m.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        }
    }
    for mut c in [shot, mask] {
        drop(c.stdin.take());
        assert!(c.wait().unwrap().success());
    }
    let r = ok("plate", &d.at("out"), json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov")}));
    assert_eq!(r["scene_changes"], json!([0.5]));
    assert_eq!(r["never_visible_percent"], 100.);
    assert_eq!(r["filled_percent"], 0.);
}

#[test]
fn a_track_that_loses_the_object_leaves_those_pictures_alone() {
    let f = film(STILL);
    let d = Dir::new("lost");
    f.save(&d);
    let rows: Vec<Value> = (0..24).map(|i| {
        let (x, y) = (f.object)(i as f64 / 23.).unwrap();
        let state = if (10..14).contains(&i) { "lost" } else { "found" };
        json!([i as f64 / 24., x - 0.07, y - 0.3, 0.14, 0.58, if state == "lost" { 0. } else { 0.9 }, state])
    }).collect();
    std::fs::write(d.at("track.json"), json!({"source": d.at("shot.mov"), "fields": ["time", "x", "y", "width", "height", "confidence", "state"], "frames": rows}).to_string()).unwrap();
    let r = ok("plate", &d.at("out"), json!({"file": d.at("shot.mov"), "mask": d.at("track.json")}));
    assert_eq!(r["not_removed"][0]["frames"], 4);
    let (a, b) = (luma(&d.at("shot.mov")), luma(&text(&r["clean"])));
    for i in 0..24 {
        assert_eq!(a[i] == b[i], (10..14).contains(&i), "picture {i}");
    }
    // The lost pictures still show the object, so nothing may have come from them.
    let truth = luma(&d.at("truth.mov"));
    let m = grays(&d.at("mask.mov"), 480 * 270);
    let worst = (0..24).filter(|i| !(10..14).contains(i)).map(|i| {
        let e: Vec<f64> = (0..480 * 270).filter(|k| m[i][*k] > 30000).map(|k| (b[i][k] as f64 - truth[i][k] as f64).powi(2)).collect();
        (e.iter().sum::<f64>() / e.len() as f64).sqrt()
    }).fold(0., f64::max);
    assert!(worst < 4., "{worst}");
}

#[test]
fn water_is_called_doubtful_and_not_right() {
    // The shorter one moves twice as fast, too fast to be followed from picture to picture.
    for n in [24, 48] {
        let (_d, r, s) = go(&format!("water{n}"), &Film { back: Back::Water, n, ..film(STILL) }, json!({}));
        assert!(s.filled == 0., "{s:?}");
        assert_eq!(r["scene_changes"], json!([]), "there is no cut in this film");
        assert_eq!(r["never_visible_percent"], 0., "it cannot know that: {}", r["view_lost"]);
        println!("water{n}: view lost {} times, {}% not lined up", r["view_lost"].as_array().unwrap().len(), r["not_lined_up_percent"]);
        assert!(r["check"]["findings"].as_array().unwrap().iter().any(|f| f["what"] == "moving background" || f["what"] == "not filled"), "{r}");
        assert!(n == 24 || s.doubt > 0.8, "{s:?}");
    }
}

#[test]
fn the_sound_stays_with_the_part_that_was_asked_for() {
    let d = Dir::new("sound");
    film(STILL).save(&d);
    let run = |args: &[&str]| {
        let o = std::process::Command::new(args[0]).args(&args[1..]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o.stdout
    };
    let (shot, loud) = (d.at("shot.mov"), d.at("loud.mov"));
    // Silent for the first half second, then a tone.
    run(&["ffmpeg", "-v", "error", "-i", shot.to_str().unwrap(), "-f", "lavfi", "-i", "aevalsrc=if(gte(t\\,0.5)\\,0.5*sin(2764*t)\\,0):s=48000:d=1", "-c:v", "copy", "-c:a", "pcm_s16le", loud.to_str().unwrap()]);
    let r = ok("plate", &d.at("out"), json!({"file": loud, "region": {"x": 0.1, "y": 0.1, "width": 0.1, "height": 0.1}, "start": 0.25}));
    let heard = run(&["ffmpeg", "-v", "error", "-i", r["clean"].as_str().unwrap(), "-map", "0:a", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"]);
    let heard: Vec<i16> = heard.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let first = heard.iter().position(|v| v.unsigned_abs() > 1000).unwrap() as f64 / 48000.;
    println!("sound: {} s long, tone from {first} s", heard.len() as f64 / 48000.);
    assert!((first - 0.25).abs() < 0.02, "the tone starts at {first}");
    assert!((heard.len() as f64 / 48000. - 0.75).abs() < 0.05);
}

#[test]
fn someone_who_walks_by_behind_the_object_is_never_called_right() {
    let f = Film { passer: Some(|t| (0.95 - 0.9 * t, 0.6)), ..film(HAND) };
    let (_d, r, _s) = go("passer", &f, json!({}));
    let v: Value = serde_json::from_slice(&std::fs::read(text(&r["frames_file"])).unwrap()).unwrap();
    // While the two overlap at all, no pixel of the hole may count as filled for certain.
    for (i, row) in v["frames"].as_array().unwrap().iter().enumerate() {
        let t = i as f64 / 23.;
        let apart = ((f.object)(t).unwrap().0 - (0.95 - 0.9 * t)).abs();
        if apart < 0.06 {
            assert_eq!(row[3], 0, "picture {i} is called filled, {apart} apart");
        }
    }
}

#[test]
fn bad_requests_get_plain_answers_and_leave_nothing_behind() {
    let d = Dir::new("bad");
    let f = Film { n: 6, ..film(STILL) };
    f.save(&d);
    let shot = d.at("shot.mov");
    let ask = |name: &str, c: Value| {
        let r = job("plate", &d.at(name), c);
        let left: Vec<_> = std::fs::read_dir(d.at(name)).map(|f| f.flatten().map(|f| f.file_name()).collect()).unwrap_or_default();
        assert!(left.is_empty(), "{name} left {left:?}");
        r["error"].as_str().unwrap_or_else(|| panic!("{name}: {r}")).to_string()
    };
    assert!(ask("e1", json!({"file": shot})).contains("Mark the object first"));
    assert!(ask("e2", json!({"file": shot, "mask": d.at("mask.mov"), "grwo": 3})).contains("grwo is not a setting"));
    assert!(ask("e3", json!({"file": shot, "region": {"x": 0.9, "y": 0.1, "width": 0.4, "height": 0.2}})).contains("must stay inside"));
    let none = Film { object: |_| None, n: 6, ..film(STILL) };
    let e = Dir::new("empty");
    none.save(&e);
    assert!(ask("e4", json!({"file": shot, "mask": e.at("mask.mov")})).contains("mask is empty"));
    let small = Dir::new("small");
    Film { w: 320, h: 180, ..f.clone() }.save(&small);
    assert!(ask("e5", json!({"file": shot, "mask": small.at("mask.mov")})).contains("same size"));
    let short = Dir::new("short");
    Film { n: 4, ..f.clone() }.save(&short);
    assert!(ask("e6", json!({"file": shot, "mask": short.at("mask.mov")})).contains("4 pictures"));
    // A file that is already there stays as it is.
    std::fs::create_dir(d.at("full")).unwrap();
    std::fs::write(d.at("full").join("clean.mov"), "mine").unwrap();
    let r = job("plate", &d.at("full"), json!({"file": shot, "mask": d.at("mask.mov")}));
    assert!(r["error"].as_str().unwrap().contains("already holds clean.mov"));
    assert_eq!(std::fs::read(d.at("full").join("clean.mov")).unwrap(), b"mine");
}
