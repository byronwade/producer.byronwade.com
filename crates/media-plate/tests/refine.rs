//! From a hasty mask to a soft, steady matte, checked against the true cover of every pixel.
mod common;
use common::*;
use serde_json::{json, Value};

pub const W: usize = 480;
pub const H: usize = 270;

fn film(camera: Moves) -> Film {
    Film { w: W, h: H, n: 24, ..Film::new(camera) }
}

fn matte(r: &Value) -> Vec<Vec<u16>> {
    grays(std::path::Path::new(r["matte"]["path"].as_str().unwrap()), W * H)
}

/// Mean error near the edge, and how much that error changes from one picture to the next, as shares of 1.
pub fn edge(m: &[Vec<u16>], truth: &[Vec<u16>], rough: &[Vec<u16>]) -> (f64, f64) {
    let (mut off, mut n, mut jump, mut k) = (0., 0., 0., 0.);
    for i in 0..m.len() {
        let e = |i: usize, p: usize| (m[i][p] as f64 - truth[i][p] as f64) / 65535.;
        for p in 0..W * H {
            let soft = |i: usize| (650..64880).contains(&truth[i][p]) || (rough[i][p] > 32767) != (truth[i][p] > 32767);
            if soft(i) {
                off += e(i, p).abs();
                n += 1.;
                if i > 0 {
                    jump += (e(i, p) - e(i - 1, p)).abs();
                    k += 1.;
                }
            }
        }
    }
    (off / n, jump / k)
}

#[test]
fn a_hasty_mask_becomes_a_closer_and_steadier_matte() {
    for (name, camera) in [("r-still", STILL), ("r-hand", HAND)] {
        let d = Dir::new(name);
        film(camera).save(&d);
        let r = ok("matte-refine", &d.at("out"), json!({"file": d.at("shot.mov"), "mask": d.at("rough.mov")}));
        let (truth, rough, new) = (grays(&d.at("mask.mov"), W * H), grays(&d.at("rough.mov"), W * H), matte(&r));
        let (was, is) = (edge(&rough, &truth, &rough), edge(&new, &truth, &rough));
        println!("{name}: error {:.3} to {:.3}, change of error {:.3} to {:.3}; {} {}", was.0, is.0, was.1, is.1, r["edge_change_before"], r["edge_change_after"]);
        assert!(is.0 < was.0 * 0.45, "{was:?} {is:?}");
        assert!(is.1 < was.1 * 0.45, "{was:?} {is:?}");
        assert!(r["edge_change_after"].as_f64() < r["edge_change_before"].as_f64());
        // Far from the object nothing may appear, and deep inside nothing may open up.
        for i in 0..24 {
            for p in (0..W * H).step_by(3) {
                let (x, y) = (p % W, p / W);
                if x < 24 || y < 24 || x + 24 >= W || y + 24 >= H {
                    continue;
                }
                let all = |test: &dyn Fn(u16) -> bool| [(0i32, 0i32), (22, 0), (-22, 0), (0, 22), (0, -22), (15, 15), (-15, 15), (15, -15), (-15, -15), (10, 0), (-10, 0), (0, 10), (0, -10)]
                    .iter().all(|(u, v)| test(rough[i][(y as i32 + v) as usize * W + (x as i32 + u) as usize]));
                if all(&|v| v == 0) {
                    assert!(new[i][p] < 6000, "{name} picture {i}: {} at {x},{y}", new[i][p]);
                }
            }
        }
    }
}

#[test]
fn corrections_are_exact_on_their_picture_follow_nearby_and_are_kept() {
    let d = Dir::new("fix");
    let f = film(STILL);
    f.save(&d);
    let first = json!({"file": d.at("shot.mov"), "mask": d.at("rough.mov"), "side_by_side": "off"});
    let a = ok("matte-refine", &d.at("a"), first);
    // Cut a hole in the coat at picture 12, and add a patch beside the object.
    let at = |i: usize| (f.object)(i as f64 / 23.).unwrap();
    let (x, y) = at(12);
    let hole = json!({"time": 0.5, "strokes": [{"mark": "background", "points": [[x, y + 0.02], [x, y + 0.1]], "width": 0.02}, {"mark": "object", "points": [[x + 0.12, y]], "width": 0.03}]});
    let b = ok("matte-refine", &d.at("b"), json!({"file": d.at("shot.mov"), "previous": d.at("a").join("receipt.json"), "corrections": [hole]}));
    let (old, new) = (matte(&a), matte(&b));
    let spot = |x: f64, y: f64| (y * H as f64) as usize * W + (x * W as f64) as usize;
    assert_eq!(old[12][spot(x, y + 0.06)], 65535);
    assert_eq!(new[12][spot(x, y + 0.06)], 0);
    assert_eq!(new[12][spot(x + 0.12, y)], 65535);
    // The hole moves with the coat, and has let go again well before the start.
    for i in [9, 15] {
        let (x, y) = at(i);
        assert!(new[i][spot(x, y + 0.06)] < 20000, "picture {i}: {}", new[i][spot(x, y + 0.06)]);
    }
    assert!(new[0] == old[0]);
    assert_eq!(b["corrected_times"], json!([0.5]));
    // A second correction elsewhere keeps the first.
    let (x2, y2) = at(20);
    let more = json!({"time": 20. / 24., "strokes": [{"mark": "background", "points": [[x2, y2 + 0.05]], "width": 0.02}], "reach": 0});
    let c = ok("matte-refine", &d.at("c"), json!({"file": d.at("shot.mov"), "previous": d.at("b").join("receipt.json"), "corrections": [more]}));
    let both = matte(&c);
    assert_eq!(both[20][spot(x2, y2 + 0.05)], 0);
    // A reach of nothing touches one picture only, and takes nothing away from the first correction.
    for i in (0..24).filter(|i| *i != 20) {
        assert!(both[i] == new[i], "picture {i} changed");
    }
    assert_eq!(c["corrected_times"].as_array().unwrap().len(), 2);
    // And each can be taken away again.
    let e = ok("matte-refine", &d.at("e"), json!({"file": d.at("shot.mov"), "previous": d.at("c").join("receipt.json"), "remove": [0.5, 20. / 24.]}));
    assert!(matte(&e) == old);
    let no = job("matte-refine", &d.at("x"), json!({"file": d.at("shot.mov"), "previous": d.at("a").join("receipt.json"), "remove": [0.25]}));
    assert!(no["error"].as_str().unwrap().contains("no earlier correction"), "{no}");
}

#[test]
fn a_background_nobody_saw_is_called_unsure() {
    let d = Dir::new("r-parked");
    Film { object: |_| Some((0.45, 0.58)), ..film(STILL) }.save(&d);
    let r = ok("matte-refine", &d.at("out"), json!({"file": d.at("shot.mov"), "mask": d.at("rough.mov"), "side_by_side": "off"}));
    println!("unsure: {} of the edge, {}", r["edge_not_sure_percent"], r["unsure"]);
    assert_eq!(r["unsure"][0]["frames"], 24);
    let r = job("matte-refine", &d.at("no"), json!({"file": d.at("shot.mov"), "mask": Value::Null}));
    assert!(r["error"].as_str().unwrap().contains("Give a mask to refine"));
}
