//! What a person changes by hand must hold, and what cannot be seen must not be claimed.
mod common;
#[path = "common/clips.rs"]
mod clips;
use clips::*;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

#[test]
fn a_new_correction_beats_the_old_one_on_the_same_frame() {
    let d = Dir::new("rv-fix");
    let src = clip(&d);
    let at = |x: f64| json!({"type": "rectangle", "x": x, "y": 0.3, "width": 0.2, "height": 0.4});
    ok("mask", &d.path().join("a"), json!({"file": src, "shape": at(0.4), "follow": "none", "corrections": [{"time": 0.5, "shape": at(0.05)}]}));
    // 0.51 seconds is the same frame as 0.5 at 30 frames a second.
    let r = ok("mask", &d.path().join("b"), json!({"file": src, "previous": d.path().join("a/receipt.json"), "corrections": [{"time": 0.51, "shape": at(0.7)}]}));
    let x = middle(&matte(&r)[15], 320);
    assert!((x - 0.8).abs() < 0.02, "the new shape is centered at 0.8, the matte at {x:.3}; notes {}", r["notes"]);
}

#[test]
fn saved_keyframes_keep_a_fade() {
    let d = Dir::new("rv-fade");
    let src = d.path().join("curve.mp4");
    let cloth = Cloth::new(11, [190., 150., 90.], 110., 16);
    // A curved way, so Studio adds its own keyframes between the two placed by hand.
    let top = |i: usize| (120. + 60. * (i as f64 * 0.15).sin()) as usize;
    film(&src, W, H, 40, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y, l, t) = (k % W, k / W, 40 + i * 6, top(i));
            p.copy_from_slice(&if (l..l + 120).contains(&x) && (t..t + 120).contains(&y) { cloth.at((x - l) as f64, (y - t) as f64) } else { [50., 60., 70.] });
        }
    });
    let at = |i: usize| {
        let mut s = square_at(i, 6);
        s["y"] = json!(top(i) as f64 / H as f64);
        s
    };
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": at(0), "follow": "position", "feather": 0, "corrections": [{"time": 39. / 30., "shape": at(39), "opacity": 0}]}));
    let keys: Value = serde_json::from_slice(&std::fs::read(r["keyframes"].as_str().unwrap()).unwrap()).unwrap();
    assert!(r["keyframe_count"].as_u64().unwrap() > 2, "the fixture must need keyframes in between");
    let again = ok("mask", &d.path().join("b"), json!({"file": src, "follow": "none", "feather": 0, "corrections": keys["keyframes"]}));
    let most = |m: &[f32]| m.iter().copied().fold(0., f32::max);
    let (a, b) = (matte(&r), matte(&again));
    let worst = (0..40).map(|i| (most(&a[i]) - most(&b[i])).abs()).fold(0., f32::max);
    assert!(worst < 0.03, "the redrawn strength is off by up to {worst:.2} of 1");
}

#[test]
fn a_covered_keyframe_after_a_hidden_one_does_not_follow_the_cover() {
    let d = Dir::new("rv-cover");
    let src = d.path().join("cover.mp4");
    let (cloth, wall) = (Cloth::new(11, [190., 150., 90.], 110., 16), Cloth::new(12, [80., 90., 130.], 110., 16));
    film(&src, W, H, 80, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y) = (k % W, k / W);
            let l = 60 + i * 4;
            let on = (l..l + 120).contains(&x) && (130..220).contains(&y);
            p.copy_from_slice(&if (300..440).contains(&x) { wall.at(x as f64, y as f64) } else if on { cloth.at((x - l) as f64, y as f64) } else { [50., 60., 70.] });
        }
    });
    let at = |i: usize| json!({"type": "rectangle", "x": (60 + i * 4) as f64 / W as f64, "y": 130. / H as f64, "width": 120. / W as f64, "height": 90. / H as f64});
    // The wall hides all of it around frame 62.
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": at(0), "feather": 0,
        "corrections": [{"time": 1.4, "hidden": true}, {"time": 62. / 30., "shape": at(62), "covered": true}]}));
    let m = matte(&r);
    let (got, want) = (left(&m[78]), 60 + 78 * 4);
    assert!(got.is_none_or(|g| (g - want).abs() < 10), "left edge at {got:?}, the subject's is at {want}; {}", r["stretches"]);
}

#[test]
fn a_shape_that_crosses_itself_has_no_seams() {
    let d = Dir::new("rv-star");
    let src = clip(&d);
    // Two overlapping loops drawn as one line. The strip where they overlap lies well inside.
    let p = |x: f64, y: f64| json!({"x": x, "y": y});
    let points = [p(0.1, 0.1), p(0.6, 0.1), p(0.6, 0.9), p(0.4, 0.9), p(0.4, 0.1), p(0.9, 0.1), p(0.9, 0.9), p(0.1, 0.9)];
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "end": 0.03, "follow": "none", "feather": 10, "shape": {"type": "path", "points": points}}));
    let m = &matte(&r)[0];
    let low = (64..256).map(|x| m[90 * 320 + x]).fold(1., f32::min);
    assert!(low > 0.99, "strength drops to {low:.2} in the middle of the shape");
}

#[test]
fn an_earlier_result_is_accepted_when_the_same_path_is_spelled_with_other_slashes() {
    let d = Dir::new("rv-slash");
    let src = clip(&d).to_str().unwrap().replace('/', "\\");
    ok("mask", &d.path().join("a"), json!({"file": src, "shape": oval(), "follow": "none"}));
    let r = job("mask", &d.path().join("b"), json!({"file": src.replace('\\', "/"), "previous": d.path().join("a/receipt.json")}));
    assert!(r["error"].is_null(), "{r}");
}

/// The subject goes behind a wall while a copy of it stands on the other side.
#[test]
fn a_look_alike_far_away_is_not_taken_for_the_hidden_subject() {
    let d = Dir::new("rv-twin");
    let src = d.path().join("twin.mp4");
    let (cloth, wall) = (Cloth::new(11, [190., 150., 90.], 110., 16), Cloth::new(12, [80., 90., 130.], 110., 16));
    film(&src, W, H, 60, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y) = (k % W, k / W);
            let l = 20 + i * 5;
            let on = |l: usize, t: usize| (l..l + 100).contains(&x) && (t..t + 80).contains(&y);
            p.copy_from_slice(&if (180..480).contains(&x) { wall.at(x as f64, y as f64) } else if on(l, 60) { cloth.at((x - l) as f64, (y - 60) as f64) }
                else if on(520, 260) { cloth.at((x - 520) as f64, (y - 260) as f64) } else { [50., 60., 70.] });
        }
    });
    let shape = json!({"type": "rectangle", "x": 20. / W as f64, "y": 60. / H as f64, "width": 100. / W as f64, "height": 80. / H as f64});
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": shape, "feather": 0}));
    // The copy covers 8000 pixels of the lower half, where the subject never goes.
    let there = matte(&r).iter().filter(|m| m[W * 200..].iter().sum::<f32>() > 4000.).count();
    assert_eq!(there, 0, "frames with the mask on the copy; {} notes {}", r["stretches"], r["notes"]);
}

#[test]
fn removing_and_redrawing_go_by_frame() {
    let d = Dir::new("frame");
    let src = clip(&d);
    let at = |x: f64| json!({"type": "rectangle", "x": x, "y": 0.3, "width": 0.2, "height": 0.4});
    let timed = |x: f64, t: f64| { let mut s = at(x); s["time"] = json!(t); s };
    ok("mask", &d.path().join("a"), json!({"file": src, "shape": at(0.4), "follow": "none", "corrections": [{"time": 0.5, "shape": at(0.05)}]}));
    let from = |name: &str, more: Value| {
        let mut c = json!({"file": src, "previous": d.path().join("a/receipt.json")});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        job("mask", &d.path().join(name), c)
    };
    let place = |r: &Value| middle(&matte(r)[15], 320);
    // 0.51 seconds shows the same frame as 0.5.
    let gone = from("b", json!({"remove": [0.51]}));
    assert!((place(&gone) - 0.5).abs() < 0.02 && gone["settings"]["corrections"] == json!([]), "{gone}");
    let redrawn = from("c", json!({"shape": timed(0.7, 0.51)}));
    assert!((place(&redrawn) - 0.8).abs() < 0.02, "{redrawn}");
    // Another frame's correction stays.
    assert!((place(&from("e", json!({"corrections": [{"time": 0.6, "shape": at(0.7)}]}))) - 0.15).abs() < 0.02);
    assert!(from("f", json!({"remove": [0.9]}))["error"].as_str().unwrap().contains("no earlier correction"));
}

/// A subject that goes behind a wall, and what else the picture holds at x = 520.
fn behind_a_wall(file: &Path, frames: usize, twin: usize) {
    let (cloth, wall) = (Cloth::new(11, [190., 150., 90.], 110., 16), Cloth::new(12, [80., 90., 130.], 110., 16));
    film(file, W, H, frames, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y) = (k % W, k / W);
            let l = 20 + i * 5;
            let on = |l: usize, t: usize| (l..l + 100).contains(&x) && (t..t + 80).contains(&y);
            p.copy_from_slice(&if (180..480).contains(&x) { wall.at(x as f64, y as f64) } else if on(l, 60) { cloth.at((x - l) as f64, (y - 60) as f64) }
                else if on(520, twin) { cloth.at((x - 520) as f64, (y - twin) as f64) } else { [50., 60., 70.] });
        }
    });
}

fn boxed(x: f64, y: f64, w: f64, h: f64) -> Value {
    json!({"x": x / W as f64, "y": y / H as f64, "width": w / W as f64, "height": h / H as f64})
}

#[test]
fn the_object_tool_does_not_jump_to_a_far_look_alike() {
    let d = Dir::new("twinobject");
    let src = d.path().join("twin.mp4");
    behind_a_wall(&src, 60, 260);
    let r = ok("object", &d.path().join("a"), json!({"file": src, "select": {"box": boxed(12., 52., 116., 96.)}}));
    let m = matte(&r);
    let there = m.iter().filter(|m| m[W * 200..].iter().sum::<f32>() > 400.).count();
    println!("{}", r["stretches"]);
    // Nothing covers it up to frame 12.
    assert!(there == 0 && r["found"].as_u64() >= Some(13), "{there} frames on the copy; {}", r["stretches"]);
}

/// The limit of any matching by looks: an exact copy where the subject was due to come out.
#[test]
#[ignore = "known limit: an exact copy right where the subject is expected is taken for it"]
fn a_look_alike_at_the_expected_place_is_not_taken_for_the_subject() {
    let d = Dir::new("twinnear");
    let src = d.path().join("twin.mp4");
    behind_a_wall(&src, 80, 60);
    let shape = json!({"type": "rectangle", "x": 20. / W as f64, "y": 60. / H as f64, "width": 100. / W as f64, "height": 80. / H as f64});
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": shape, "feather": 0}));
    let there = matte(&r)[40..80].iter().filter(|m| m[W * 100 + 520..W * 100 + 620].iter().sum::<f32>() > 80.).count();
    assert_eq!(there, 0, "{}", r["stretches"]);
}

#[test]
fn a_subject_found_again_after_a_gap_is_offered_for_review() {
    let d = Dir::new("again");
    let src = d.path().join("twin.mp4");
    behind_a_wall(&src, 80, 60);
    let shape = json!({"type": "rectangle", "x": 20. / W as f64, "y": 60. / H as f64, "width": 100. / W as f64, "height": 80. / H as f64});
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": shape, "feather": 0}));
    assert!(r["review"].to_string().contains("picked_up_again") && r["notes"].to_string().contains("the same one"), "{} {}", r["review"], r["notes"]);
}

/// The object is in frames 0 to 19 and 32 to 49, with another scene in between.
#[test]
fn another_scene_is_not_cut_out_and_the_object_is_found_after_it() {
    let d = Dir::new("scenes");
    let src = d.path().join("cut.mp4");
    let (cloth, here) = (Cloth::new(11, [190., 150., 90.], 110., 16), Cloth::new(21, [90., 110., 90.], 90., 32));
    // The other scene shares both sets of colors.
    let (warm, cool) = (Cloth::new(31, [190., 150., 90.], 110., 32), Cloth::new(32, [90., 110., 90.], 90., 64));
    let away = |i: usize| (20..32).contains(&i);
    film(&src, W, H, 50, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y) = (k % W, k / W);
            let l = 200 + i * 2;
            p.copy_from_slice(&if away(i) {
                if (x / 90 + y / 70) % 2 == 0 { warm.at(x as f64, y as f64) } else { cool.at(x as f64, y as f64) }
            } else if (l..l + 120).contains(&x) && (120..220).contains(&y) { cloth.at((x - l) as f64, y as f64) } else { here.at(x as f64, y as f64) });
        }
    });
    let r = ok("object", &d.path().join("a"), json!({"file": src, "select": {"box": boxed(192., 112., 136., 116.)}}));
    println!("{}", r["stretches"]);
    let truth = |i: usize| -> Vec<f32> { (0..W * H).map(|k| (!away(i) && (200 + i * 2..320 + i * 2).contains(&(k % W)) && (120..220).contains(&(k / W))) as u8 as f32).collect() };
    let m = matte(&r);
    let false_area = (20..32).map(|i| m[i].iter().sum::<f32>()).fold(0., f32::max);
    let worst = |a: usize, b: usize| (a..b).map(|i| iou(&m[i], &truth(i))).fold(1., f64::min);
    println!("most matte in the other scene {false_area} px; worst IoU before {:.3}, from 3 frames after {:.3}", worst(0, 20), worst(35, 50));
    let change = |i: usize| (i as f64 / 30. * 1000.).round() / 1000.;
    assert_eq!(r["scene_changes"], json!([change(20), change(32)]));
    assert!(false_area == 0. && worst(0, 20) > 0.95 && worst(35, 50) > 0.95);
    // The match after the cut is offered for a look, unless the person has confirmed that scene.
    let again = |r: &Value| -> Vec<Value> { r["review"].as_array().unwrap().iter().filter(|s| s["state"] == "picked_up_again").map(|s| s["start"].clone()).collect() };
    let told = |r: &Value| r["notes"].to_string().contains("the same one");
    assert!(again(&r).len() == 1 && again(&r)[0].as_f64() >= Some(change(32)) && told(&r), "{} {}", r["review"], r["notes"]);
    let there = |i: usize| { let mut b = json!({"box": boxed(192. + i as f64 * 2., 112., 136., 116.)}); b["time"] = json!(change(i)); b };
    let confirmed = ok("object", &d.path().join("b"), json!({"file": src, "select": {"box": boxed(192., 112., 136., 116.)}, "corrections": [there(36)]}));
    assert!(again(&confirmed).is_empty() && !told(&confirmed), "{} {}", confirmed["review"], confirmed["notes"]);
    // Drawn only in the last scene, the first one is the doubtful one.
    let back = ok("object", &d.path().join("c"), json!({"file": src, "select": there(40)}));
    assert!(again(&back) == [json!(0.)] && told(&back), "{} {}", back["review"], back["notes"]);
}

/// A quick camera move changes the whole picture too, but it is no cut.
#[test]
fn a_fast_camera_move_is_not_taken_for_a_cut() {
    let d = Dir::new("pan");
    let src = d.path().join("pan.mp4");
    let (cloth, here) = (Cloth::new(11, [190., 150., 90.], 110., 16), Cloth::new(21, [90., 110., 90.], 90., 32));
    let left = |i: usize| 60 + i * 12;
    film(&src, W, H, 30, |i, f| {
        for (k, p) in f.chunks_exact_mut(3).enumerate() {
            let (x, y) = (k % W, k / W);
            p.copy_from_slice(&if (left(i)..left(i) + 120).contains(&x) && (120..220).contains(&y) { cloth.at((x - left(i)) as f64, y as f64) } else { here.at(x as f64 - i as f64 * 12., y as f64) });
        }
    });
    let r = ok("object", &d.path().join("a"), json!({"file": src, "select": {"box": boxed(52., 112., 136., 116.)}}));
    let m = matte(&r);
    let low = (0..30).map(|i| iou(&m[i], &(0..W * H).map(|k| ((left(i)..left(i) + 120).contains(&(k % W)) && (120..220).contains(&(k / W))) as u8 as f32).collect::<Vec<_>>())).fold(1., f64::min);
    println!("fast camera move: worst IoU {low:.3}; {}", r["stretches"]);
    assert!(low > 0.95);
}
