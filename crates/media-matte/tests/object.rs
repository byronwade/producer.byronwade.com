mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

const W: usize = 960;
const H: usize = 540;

/// A soft body that changes shape as it goes, over a sliding ground, behind posts.
struct Scene {
    ground: Cloth,
    skin: Cloth,
    post: Cloth,
    /// Left and right of each post.
    posts: Vec<(f32, f32)>,
    way: fn(f32) -> [f32; 2],
    /// Size of the changes in shape.
    wobble: f32,
    /// Width of the soft edge in pixels.
    soft: f32,
}

impl Scene {
    /// How much of this pixel the body covers, before anything passes in front.
    fn cover(&self, t: f32, x: usize, y: usize) -> f32 {
        let c = (self.way)(t);
        let (dx, dy) = (x as f32 + 0.5 - c[0], y as f32 + 0.5 - c[1]);
        let far = dx.hypot(dy);
        if far > 130. {
            return 0.;
        }
        let a = dy.atan2(dx);
        let r = 75. + self.wobble * ((3. * a + t * 0.12).sin() * 12. + (2. * a - t * 0.07).cos() * 10.);
        let bend = self.wobble * ((3. * a + t * 0.12).cos() * 36. - (2. * a - t * 0.07).sin() * 20.);
        (0.5 + (r - far) / (1. + (bend / r).powi(2)).sqrt() / self.soft).clamp(0., 1.)
    }
    /// Make the film and return the true visible matte of each frame.
    fn film(&self, file: &Path, frames: usize) -> Vec<Vec<f32>> {
        let mut truth = Vec::new();
        film(file, W, H, frames, |i, f| {
            let t = i as f32;
            let c = (self.way)(t);
            let mut m = vec![0f32; W * H];
            for y in 0..H {
                for x in 0..W {
                    let p = &mut f[(y * W + x) * 3..][..3];
                    if self.posts.iter().any(|q| x as f32 >= q.0 && (x as f32) < q.1) {
                        p.copy_from_slice(&self.post.at(x as f64, y as f64));
                        continue;
                    }
                    p.copy_from_slice(&self.ground.at(x as f64 + t as f64 * 0.6, y as f64));
                    let a = self.cover(t, x, y);
                    if a > 0. {
                        over(p, self.skin.at((x as f32 - c[0]) as f64 + 300., (y as f32 - c[1]) as f64 + 300.), a);
                        m[y * W + x] = a;
                    }
                }
            }
            truth.push(m);
        });
        truth
    }
}

/// The box a person would draw: a little loose.
fn box_around(m: &[f32], loose: usize) -> Value {
    let on: Vec<(usize, usize)> = (0..m.len()).filter(|i| m[*i] > 0.5).map(|i| (i % W, i / W)).collect();
    let (x0, x1) = (on.iter().map(|p| p.0).min().unwrap() - loose, on.iter().map(|p| p.0).max().unwrap() + loose);
    let (y0, y1) = (on.iter().map(|p| p.1).min().unwrap() - loose, on.iter().map(|p| p.1).max().unwrap() + loose);
    json!({"x": x0 as f64 / W as f64, "y": y0 as f64 / H as f64, "width": (x1 - x0) as f64 / W as f64, "height": (y1 - y0) as f64 / H as f64})
}

fn cover(m: &[f32]) -> f64 {
    m.iter().map(|v| *v as f64).sum()
}

fn orange() -> Cloth {
    Cloth::new(5, [205., 120., 60.], 60., 32)
}
fn green() -> Cloth {
    Cloth::new(6, [80., 120., 95.], 80., 64)
}

/// AI-32: select an object, then judge its edges under motion and part of it hidden. Save an editable matte.
#[test]
fn follows_a_changing_shape_behind_a_post_and_a_wall() {
    let d = Dir::new("swim");
    let src = d.path().join("swim.mp4");
    // A post hides part of it, then a wall hides all of it.
    let s = Scene { ground: green(), skin: orange(), post: Cloth::new(7, [90., 80., 130.], 60., 32), posts: vec![(280., 330.), (520., 740.)],
        way: |t| [130. + t * 5., 270. + 50. * (t * 0.05).sin()], wobble: 1., soft: 3. };
    let truth = s.film(&src, 145);
    let r = ok("object", &d.path().join("a"), json!({"file": src, "select": {"box": box_around(&truth[0], 10)}}));
    println!("{}", r["stretches"]);
    let got = matte(&r);
    let sc = score(&got, &truth, W);
    let full = cover(&truth[0]);
    // Frames where at least a quarter of it can be seen.
    let clear: Vec<usize> = (0..145).filter(|i| cover(&truth[*i]) > full * 0.98).collect();
    let part: Vec<usize> = (0..145).filter(|i| (full * 0.25..full * 0.98).contains(&cover(&truth[*i]))).collect();
    let gone: Vec<usize> = (0..145).filter(|i| cover(&truth[*i]) == 0.).collect();
    let pick = |v: &[f64], l: &[usize]| -> Vec<f64> { l.iter().map(|i| v[*i]).collect() };
    println!("first cut IoU {:.4}, edge {:.2} px", sc.iou[0], sc.mean[0]);
    for (name, l) in [("in the clear", &clear), ("part hidden", &part)] {
        println!("{name} ({} frames): IoU mean {:.4} worst {:.4} | edge mean {:.2} px, worst p95 {:.2} px | flicker {:.3} px, without movement {:.3} px", l.len(),
            mean(&pick(&sc.iou, l)), low(&pick(&sc.iou, l)), mean(&pick(&sc.mean, l)), high(&pick(&sc.p95, l)),
            mean(&l.iter().filter(|i| **i > 0).map(|i| sc.flicker[i - 1]).collect::<Vec<_>>()),
            mean(&l.iter().filter(|i| **i > 0).map(|i| sc.jitter[i - 1]).collect::<Vec<_>>()));
    }
    println!("worst frames {:?}", { let mut v: Vec<_> = sc.iou.iter().enumerate().map(|(i, v)| (i, (v * 1e3) as i32, (cover(&truth[i]) / full * 100.) as i32)).collect(); v.sort_by_key(|v| v.1); v.truncate(20); v });
    let ghost = gone.iter().map(|i| cover(&got[*i]) / full).fold(0., f64::max);
    println!("fully hidden for {} frames, most matte shown there {:.4} of the object", gone.len(), ghost);
    assert!(low(&pick(&sc.iou, &clear)) > 0.95 && low(&pick(&sc.iou, &part)) > 0.85);
    assert!(mean(&pick(&sc.mean, &clear)) < 1.0 && ghost < 0.02);
    // It is back by the time a quarter of it shows again.
    assert_eq!(r["lost"], 0);

    // The saved outline is a mask: draw it with the mask tool, and move one keyframe by hand.
    let keys: Value = serde_json::from_slice(&std::fs::read(r["keyframes"].as_str().unwrap()).unwrap()).unwrap();
    let mut keys = keys["keyframes"].clone();
    let redraw = |name: &str, keys: &Value| matte(&ok("mask", &d.path().join(name), json!({"file": src, "follow": "none", "feather": 3, "corrections": keys})));
    let drawn = redraw("b", &keys);
    // One closed path cannot show an object that a post cuts in two.
    let whole: Vec<f64> = clear.iter().map(|i| iou(&drawn[*i], &got[*i])).collect();
    println!("{} keyframes redraw the clear frames with IoU mean {:.4} worst {:.4}", r["keyframe_count"], mean(&whole), low(&whole));
    assert!(low(&whole) > 0.95);
    for p in keys[0]["shape"]["points"].as_array_mut().unwrap() {
        p["x"] = json!(p["x"].as_f64().unwrap() + 0.1);
    }
    let edited = redraw("c", &keys);
    assert!(iou(&edited[0], &drawn[0]) < 0.3 && iou(&edited[144], &drawn[144]) > 0.999);
}

/// The object's colors are nearly those of the ground. Texture and movement are all there is.
#[test]
fn measures_a_ground_of_similar_color() {
    let d = Dir::new("alike");
    for (name, skin, least) in [
        ("close colors", Cloth::new(5, [125., 125., 85.], 60., 32), 0.9),
        ("same colors, other texture", Cloth::new(9, [82., 120., 95.], 80., 32), 0.75),
    ] {
        let src = d.path().join(format!("{name}.mp4"));
        let s = Scene { ground: green(), skin, post: orange(), posts: vec![(420., 460.)], way: |t| [200. + t * 4., 270. + 30. * (t * 0.06).sin()], wobble: 0.5, soft: 2. };
        let truth = s.film(&src, 90);
        // A box and two strokes, as a person would add when colors are close.
        let line = |r: f64| (0..=24).map(|k| { let a = k as f64 * 0.2618; [(200. + r * a.cos()) / W as f64, (270. + r * a.sin()) / H as f64] }).collect::<Vec<_>>();
        let select = json!({"box": box_around(&truth[0], 8), "strokes": [{"points": line(45.), "width": 0.03}, {"points": line(112.), "background": true}]});
        let r = ok("object", &d.path().join(name), json!({"file": src, "select": select}));
        let got = matte(&r);
        let sc = score(&got, &truth, W);
        println!("{name}: first cut IoU {:.4}; {}", sc.iou[0], r["stretches"]);
        sc.say(name);
        let mut worst: Vec<_> = (0..90).map(|i| ((sc.iou[i] * 100.) as i32, i, (cover(&truth[i]) / cover(&truth[0]) * 100.) as i32)).collect();
        worst.sort();
        println!("worst (IoU, frame, share to be seen): {:?}", &worst[..15]);
        assert!(low(&sc.iou) >= least, "{name}");
        // The result must own up to it.
        assert!(r["close_color_frames"].as_u64().unwrap() > 9 && r["notes"][0].as_str().unwrap().contains("same colors"), "{}", r["notes"]);
    }
}

#[test]
fn a_stroke_selects_and_a_later_stroke_repairs() {
    let d = Dir::new("strokes");
    let src = d.path().join("two.mp4");
    // The body wears a second color that the first stroke does not touch.
    let s = Scene { ground: green(), skin: orange(), post: orange(), posts: vec![], way: |t| [300. + t * 3., 270.], wobble: 0.6, soft: 2. };
    let truth = {
        let mut truth = Vec::new();
        film(&src, W, H, 70, |i, f| {
            let t = i as f32;
            let c = (s.way)(t);
            let mut m = vec![0f32; W * H];
            for y in 0..H {
                for x in 0..W {
                    let p = &mut f[(y * W + x) * 3..][..3];
                    p.copy_from_slice(&s.ground.at(x as f64, y as f64));
                    let a = s.cover(t, x, y);
                    let q = ((x as f32 - c[0]) as f64 + 300., (y as f32 - c[1]) as f64 + 300.);
                    let mut skin = s.skin.at(q.0, q.1);
                    if y as f32 - c[1] > 20. {
                        skin = [skin[2], skin[1] * 0.4, skin[0]];
                    }
                    over(p, skin, a);
                    m[y * W + x] = a;
                }
            }
            truth.push(m);
        });
        truth
    };
    let at = |x: f32, y: f32| [x / W as f32, y / H as f32];
    // One short stroke on the top half, drawn on a middle frame.
    let r = ok("object", &d.path().join("a"), json!({"file": src, "select": {"time": 1., "strokes": [{"points": [at(360., 235.), at(420., 240.)]}]}}));
    let first = score(&matte(&r), &truth, W);
    first.say("one stroke");
    // A second stroke on the missed part, on a later frame.
    let r = ok("object", &d.path().join("b"), json!({"file": src, "previous": d.path().join("a/receipt.json"),
        "corrections": [{"time": 40. / 30., "strokes": [{"points": [at(390., 310.), at(450., 312.)]}]}]}));
    println!("{}", r["stretches"]);
    let second = score(&matte(&r), &truth, W);
    second.say("after one repair");
    // It mends everything after the first selection, not only what follows the stroke.
    println!("from the first selection on: worst IoU {:.4}", low(&second.iou[31..]));
    assert!(low(&second.iou[31..]) > 0.95 && mean(&second.iou[..]) > mean(&first.iou));
    // The matte is empty from where a person says the object is gone.
    let r = ok("object", &d.path().join("c"), json!({"file": src, "previous": d.path().join("b/receipt.json"), "corrections": [{"time": 2., "hidden": true}], "matte": "png16"}));
    assert_eq!(r["settings"]["corrections"].as_array().unwrap().len(), 2);
    assert!(matte(&r)[60..].iter().all(|f| cover(f) == 0.));
}

#[test]
fn a_still_object_stays_still_and_one_that_leaves_is_reported() {
    let d = Dir::new("still");
    let src = d.path().join("still.mp4");
    let s = Scene { ground: green(), skin: orange(), post: orange(), posts: vec![], way: |_| [450., 270.], wobble: 0., soft: 2. };
    let truth = s.film(&src, 40);
    let sc = score(&matte(&ok("object", &d.path().join("a"), json!({"file": src, "select": {"box": box_around(&truth[0], 10)}}))), &truth, W);
    sc.say("still, with camera noise");
    assert!(low(&sc.iou) > 0.98 && mean(&sc.flicker) < 0.15);

    let src = d.path().join("leaves.mp4");
    let s = Scene { way: |t| [650. + t * 9., 270.], ..s };
    let truth = s.film(&src, 90);
    let r = ok("object", &d.path().join("b"), json!({"file": src, "select": {"box": box_around(&truth[0], 10)}, "wait": 1}));
    println!("{} {}", r["stretches"], r["notes"]);
    let got = matte(&r);
    assert!(got[50..].iter().all(|f| cover(f) == 0.) && r["lost"].as_u64() > Some(5));
    assert!(r["notes"][0].as_str().unwrap().contains("not seen again"));
}

#[test]
fn refuses_bad_settings_in_plain_words() {
    let d = Dir::new("badobject");
    let src = d.path().join("flat.mp4");
    film(&src, 320, 180, 10, |_, f| f.fill(120.));
    let b = json!({"x": 0.3, "y": 0.3, "width": 0.3, "height": 0.4});
    let bad = [
        (json!({"file": src}), "Draw a box"),
        (json!({"file": src, "select": {}}), "Draw a box"),
        (json!({"file": src, "select": {"box": {"x": 0.9, "y": 0.3, "width": 0.3, "height": 0.4}}}), "stay inside"),
        (json!({"file": src, "select": {"strokes": [{"points": [[2, 2]]}]}}), "stroke needs points"),
        (json!({"file": src, "select": {"box": b, "time": 44}}), "outside"),
        (json!({"file": src, "select": {"box": b}, "detail": "huge"}), "detail must be one of"),
        (json!({"file": src, "select": {"box": b}, "matte": "gif"}), "matte must be one of"),
    ];
    for (i, (config, words)) in bad.into_iter().enumerate() {
        let r = job("object", &d.path().join(i.to_string()), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(words)), "{words}: {r}");
    }
}
