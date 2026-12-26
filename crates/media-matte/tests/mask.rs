mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

const W: usize = 960;
const H: usize = 540;
type Move = fn(f64) -> [f64; 9];

/// Where a point of the sign sits in frame-0 pixels after this frame's true movement.
fn at(m: &[f64; 9], p: [f64; 2]) -> [f64; 2] {
    let w = m[6] * p[0] + m[7] * p[1] + m[8];
    [(m[0] * p[0] + m[1] * p[1] + m[2]) / w, (m[3] * p[0] + m[4] * p[1] + m[5]) / w]
}
fn back(m: &[f64; 9]) -> [f64; 9] {
    let c = |a: usize, b: usize, c: usize, d: usize| m[a] * m[d] - m[b] * m[c];
    [c(4, 5, 7, 8), -c(1, 2, 7, 8), c(1, 2, 4, 5), -c(3, 5, 6, 8), c(0, 2, 6, 8), -c(0, 2, 3, 5), c(3, 4, 6, 7), -c(0, 1, 6, 7), c(0, 1, 3, 4)]
}
/// Turn and resize about the sign's middle, then move.
fn about(cx: f64, cy: f64, size: f64, turn: f64, dx: f64, dy: f64) -> [f64; 9] {
    let (c, s) = (size * turn.cos(), size * turn.sin());
    [c, -s, cx + dx - c * cx + s * cy, s, c, cy + dy - s * cx - c * cy, 0., 0., 1.]
}

/// The sign: 180 by 128, middle at (x, y) in the first frame.
struct Sign {
    x: f64,
    y: f64,
    go: Move,
    pillar: Option<(f64, f64)>,
}
impl Sign {
    fn corners(&self) -> [[f64; 2]; 4] {
        [[-90., -64.], [90., -64.], [90., 64.], [-90., 64.]].map(|c| [self.x + c[0], self.y + c[1]])
    }
    /// Smoothly antialiased cover of the moving sign.
    fn cover(&self, frame: usize) -> Vec<f32> {
        let m = (self.go)(frame as f64);
        let b = back(&m);
        let mut v = vec![0f32; W * H];
        for y in 0..H {
            for x in 0..W {
                let mut n = 0;
                let far = at(&b, [x as f64 + 0.5, y as f64 + 0.5]);
                let (u, w) = ((far[0] - self.x).abs(), (far[1] - self.y).abs());
                if u < 82. && w < 56. {
                    n = 16;
                } else if u < 98. && w < 72. {
                    for k in 0..16 {
                        let p = at(&b, [x as f64 + (k % 4) as f64 / 4. + 0.125, y as f64 + (k / 4) as f64 / 4. + 0.125]);
                        n += ((p[0] - self.x).abs() <= 90. && (p[1] - self.y).abs() <= 64.) as u32;
                    }
                }
                v[y * W + x] = n as f32 / 16.;
            }
        }
        v
    }
    fn film(&self, file: &Path, frames: usize) -> Vec<Vec<f32>> {
        let ground = Cloth::new(1, [90., 110., 90.], 70., 64);
        let face = Cloth::new(2, [150., 90., 70.], 130., 32);
        let post = Cloth::new(3, [80., 80., 120.], 90., 32);
        let truth: Vec<_> = (0..frames).map(|i| self.cover(i)).collect();
        film(file, W, H, frames, |i, f| {
            let b = back(&(self.go)(i as f64));
            for y in 0..H {
                for x in 0..W {
                    let p = &mut f[(y * W + x) * 3..][..3];
                    p.copy_from_slice(&ground.at(x as f64 + i as f64 * 0.7, y as f64));
                    let a = truth[i][y * W + x];
                    if a > 0. {
                        let q = at(&b, [x as f64 + 0.5, y as f64 + 0.5]);
                        over(p, face.at(q[0], q[1]), a);
                    }
                    if self.pillar.is_some_and(|(l, r)| (x as f64) >= l && (x as f64) < r) {
                        p.copy_from_slice(&post.at(x as f64, y as f64));
                    }
                }
            }
        });
        truth
    }
    fn shape(&self) -> Value {
        let c = self.corners()[0];
        json!({"type": "rectangle", "x": c[0] / W as f64, "y": c[1] / H as f64, "width": 180. / W as f64, "height": 128. / H as f64})
    }
    fn true_shape(&self, frame: usize) -> Value {
        let m = (self.go)(frame as f64);
        json!({"type": "path", "points": self.corners().map(|c| { let p = at(&m, c); json!({"x": p[0] / W as f64, "y": p[1] / H as f64}) })})
    }
}

/// Behind a pillar wider than the sign, turning and growing on a curved way.
const WALK: Sign = Sign {
    x: 150., y: 225., pillar: Some((390., 592.)),
    go: |t| about(150., 225., 1. + t * 0.0025, (t * 0.05).sin() * 0.25, t * 4.9, 45. * (t * 0.045).sin()),
};

/// NLE-20: follow a moving mask across an occlusion, correct a keyframe, compare the matte and final edge.
#[test]
fn follows_through_an_occlusion_and_keeps_a_corrected_keyframe() {
    let d = Dir::new("walk");
    let src = d.path().join("walk.mp4");
    let truth = WALK.film(&src, 130);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": WALK.shape(), "feather": 0}));
    println!("{}", r["stretches"]);
    let first = score(&matte(&r), &truth, W);
    first.say("walk, no help");
    let state = |r: &Value, name: &str| -> Vec<(usize, usize)> {
        r["stretches"].as_array().unwrap().iter().filter(|s| s["state"] == name)
            .map(|s| ((s["start"].as_f64().unwrap() * 30.).round() as usize, (s["end"].as_f64().unwrap() * 30.).round() as usize)).collect()
    };
    let guess = state(&r, "guess");
    assert!(guess.len() == 1 && r["lost"] == 0, "{}", r["stretches"]);
    let (g0, g1) = guess[0];
    let seen: Vec<usize> = (0..130).filter(|i| *i < g0 || *i > g1).collect();
    let worst = |s: &Score, list: &[usize]| list.iter().map(|i| s.iou[*i]).fold(1., f64::min);
    println!("while seen: worst IoU {:.4}, worst p95 edge {:.2} px", worst(&first, &seen), seen.iter().map(|i| first.p95[*i]).fold(0., f64::max));
    assert!(worst(&first, &seen) > 0.96);
    let shake = |v: &[f64], list: &[usize]| mean(&list.iter().filter(|i| **i > 0).map(|i| v[i - 1]).collect::<Vec<_>>());
    // While hidden the place is a guess, so it is off by a steady pixel or so. The plain measure
    // counts that as flicker because the edge is moving; the other shows it does not shake.
    let unseen: Vec<usize> = (g0..=g1).collect();
    println!("flicker {:.3} px while seen, {:.3} px while hidden; without movement {:.3} and {:.3} px",
        shake(&first.flicker, &seen), shake(&first.flicker, &unseen), shake(&first.jitter, &seen), shake(&first.jitter, &unseen));
    assert!(shake(&first.flicker, &seen) < 0.35 && shake(&first.jitter, &unseen) < 0.35 && mean(&first.jitter) < 0.35);

    // Place the shape by hand in the middle of the hidden part.
    let k = (g0 + g1) / 2;
    let fix = json!({"time": k as f64 / 30., "shape": WALK.true_shape(k), "covered": true});
    let r2 = ok("mask", &d.path().join("b"), json!({"file": src, "previous": d.path().join("a/receipt.json"), "corrections": [fix]}));
    let second = score(&matte(&r2), &truth, W);
    second.say("walk, one keyframe placed by hand");
    let hidden: Vec<usize> = (g0..=g1).collect();
    println!("while hidden: worst IoU {:.4} before, {:.4} after", worst(&first, &hidden), worst(&second, &hidden));
    assert!(second.iou[k] > 0.995 && second.p95[k] <= 1.);
    assert!(worst(&second, &hidden) > worst(&first, &hidden) && worst(&second, &hidden) > 0.93);
    assert!(worst(&second, &seen) > 0.96);

    // A later pass with nothing new keeps the correction.
    let r3 = ok("mask", &d.path().join("c"), json!({"file": src, "previous": d.path().join("b/receipt.json"), "matte": "png8"}));
    let third = score(&matte(&r3), &truth, W);
    assert!(third.iou[k] > 0.995 && r3["settings"]["corrections"].as_array().unwrap().len() == 1);

    // The saved keyframes alone redraw the same matte.
    let keys: Value = serde_json::from_slice(&std::fs::read(r2["keyframes"].as_str().unwrap()).unwrap()).unwrap();
    let r4 = ok("mask", &d.path().join("d"), json!({"file": src, "follow": "none", "feather": 0, "corrections": keys["keyframes"]}));
    let same = score(&matte(&r4), &matte(&r2), W);
    println!("{} keyframes for 130 frames redraw it with worst IoU {:.4}", r2["keyframe_count"], low(&same.iou));
    assert!(low(&same.iou) > 0.985);
}

#[test]
fn stops_honestly_and_picks_up_from_a_later_keyframe() {
    // Behind the pillar for good at frame 60, out again only much later than the wait.
    let s = Sign { x: 190., y: 250., pillar: Some((465., 750.)),
        go: |t| about(190., 250., 1., 0., if t < 60. { t * 6.4 } else if t < 110. { 384. } else { 384. - (t - 110.) * 6.8 }, 0.) };
    let d = Dir::new("gone");
    let src = d.path().join("gone.mp4");
    let truth = s.film(&src, 160);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": s.shape(), "feather": 0, "wait": 1}));
    println!("{} {}", r["stretches"], r["notes"]);
    let last = (r["last_seen"].as_f64().unwrap() * 30.).round() as usize;
    assert!((40..62).contains(&last), "{last}");
    let m = matte(&r);
    assert!(m[last + 1..].iter().all(|f| f.iter().all(|a| *a == 0.)), "a lost mask must be empty");
    assert!(r["notes"][0].as_str().unwrap().contains("lost"));
    // The same clip with the shape held instead.
    let held = matte(&ok("mask", &d.path().join("h"), json!({"file": src, "shape": s.shape(), "wait": 1, "when_lost": "hold"})));
    assert!(iou(&held[159], &held[last]) > 0.999);
    // One new keyframe near the end is followed both ways.
    let fixed = ok("mask", &d.path().join("b"), json!({"file": src, "previous": d.path().join("a/receipt.json"),
        "corrections": [{"time": 150. / 30., "shape": s.true_shape(150)}]}));
    println!("{}", fixed["stretches"]);
    let after = score(&matte(&fixed), &truth, W);
    let tail: Vec<f64> = after.iou[135..].to_vec();
    println!("after a late keyframe: worst IoU over the last 25 frames {:.4}", low(&tail));
    assert!(low(&tail) > 0.96);
    assert!(fixed["lost"].as_u64().unwrap() > 40 && low(&after.iou[..45]) > 0.96);
    // Or the person says it is hidden, and nothing is guessed there.
    let r = ok("mask", &d.path().join("c"), json!({"file": src, "shape": s.shape(), "corrections": [{"time": 1.5, "hidden": true}]}));
    assert!(matte(&r)[45..].iter().all(|f| f.iter().all(|a| *a == 0.)) && r["lost"] == 0);
}

#[test]
fn every_kind_of_following_matches_its_movement() {
    let d = Dir::new("moves");
    let moves: [(&str, Move, f64); 6] = [
        ("position", |t| about(375., 250., 1., 0., t * 4., 40. * (t * 0.1).sin()), 0.975),
        ("position_scale", |t| about(375., 250., 1. + t * 0.012, 0., t * 1.5, 0.), 0.975),
        ("position_rotation", |t| about(375., 250., 1., t * 0.03, t * 2., 0.), 0.975),
        ("all", |t| about(375., 250., 1. - t * 0.007, -t * 0.025, t * 2., t), 0.975),
        ("perspective", |t| {
            let (g, k) = (t * 1.5e-5, 1. - t * 0.003);
            // Tilts away on the right while it slides.
            let m = [k, 0., 0., 0., 1., 0., g, g * 0.4, 1.];
            let o = at(&m, [375., 250.]);
            let (dx, dy) = (375. - o[0] + t, 250. - o[1]);
            [m[0] + dx * m[6], dx * m[7], dx, dy * m[6], m[4] + dy * m[7], dy, m[6], m[7], 1.]
        }, 0.97),
        // Nothing moves, so nothing should.
        ("all", |_| about(375., 250., 1., 0., 0., 0.), 0.995),
    ];
    for (i, (follow, go, least)) in moves.into_iter().enumerate() {
        let s = Sign { x: 375., y: 250., go, pillar: None };
        let src = d.path().join(format!("{i}.mp4"));
        let truth = s.film(&src, 50);
        // Drawn on a middle frame, so it must follow both ways.
        let mut shape = s.true_shape(30);
        shape["time"] = json!(1.0);
        let r = ok("mask", &d.path().join(i.to_string()), json!({"file": src, "shape": shape, "follow": follow, "feather": 0, "matte": "video8"}));
        let sc = score(&matte(&r), &truth, W);
        sc.say(follow);
        assert!(low(&sc.iou) > least, "{follow} {}", r["stretches"]);
        assert_eq!((r["lost"].as_u64(), r["guessed"].as_u64()), (Some(0), Some(0)));
    }
}

#[test]
fn part_covered_and_look_alike_grounds_do_not_pull_the_mask() {
    // A narrow post crosses in front, never hiding all of the sign.
    let s = Sign { x: 190., y: 250., pillar: Some((450., 510.)), go: |t| about(190., 250., 1., (t * 0.06).sin() * 0.1, t * 5.2, 0.) };
    let d = Dir::new("post");
    let src = d.path().join("post.mp4");
    let truth = s.film(&src, 110);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": s.shape(), "feather": 0}));
    let sc = score(&matte(&r), &truth, W);
    sc.say("narrow post");
    println!("{}", r["stretches"]);
    assert!(low(&sc.iou) > 0.955 && r["lost"] == 0);
}

#[test]
fn refuses_bad_settings_in_plain_words() {
    let d = Dir::new("bad");
    let src = d.path().join("flat.mp4");
    film(&src, 320, 180, 20, |_, f| f.fill(120.));
    let shape = json!({"type": "ellipse", "x": 0.3, "y": 0.3, "width": 0.3, "height": 0.4});
    let bad = [
        (json!({"file": src}), "Draw a shape"),
        (json!({"file": d.path().join("none.mp4"), "shape": shape}), "existing"),
        (json!({"file": src, "shape": {"type": "star"}}), "rectangle, ellipse or path"),
        (json!({"file": src, "shape": {"type": "ellipse", "x": 0.3}}), "needs"),
        (json!({"file": src, "shape": shape, "follow": "magic"}), "follow must be one of"),
        (json!({"file": src, "shape": shape, "feather": -3}), "feather must be between"),
        (json!({"file": src, "shape": shape, "corrections": [{"time": 99, "hidden": true}]}), "outside"),
        (json!({"file": src, "shape": shape, "corrections": [{"time": 0.3, "shape": {"type": "path", "points": [{"x": 0, "y": 0}, {"x": 1, "y": 0}, {"x": 0, "y": 1}]}}]}), "same number of points"),
        (json!({"file": src, "shape": shape, "start": 5}), "no frames"),
    ];
    for (i, (config, words)) in bad.into_iter().enumerate() {
        let r = job("mask", &d.path().join(i.to_string()), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(words)), "{words}: {r}");
    }
    // Nothing to follow on a flat picture: it must say so, not pretend.
    let r = ok("mask", &d.path().join("flat"), json!({"file": src, "shape": shape}));
    assert!(r["notes"][0].as_str().unwrap().contains("too little detail") && r["lost"] == 19, "{r}");
    // Without following, the same shape simply stays.
    let r = ok("mask", &d.path().join("still"), json!({"file": src, "shape": shape, "follow": "none"}));
    let m = matte(&r);
    assert!(m.len() == 20 && m[0] == m[19] && m[0].iter().any(|a| *a > 0.9));
}

/// The measure of shaking must see a shake, and must not be fooled by movement.
#[test]
fn the_flicker_measure_is_sound() {
    let square = |x: f32| -> Vec<f32> { (0..300 * 200).map(|i| {
        let (u, v) = ((i % 300) as f32, (i / 300) as f32);
        let side = |p: f32, lo: f32| (p + 1. - lo).clamp(0., 1.) * (lo + 80. - p).clamp(0., 1.);
        side(u, x) * side(v, 60.)
    }).collect() };
    let run = |off: &dyn Fn(usize) -> f32| {
        let truth: Vec<_> = (0..12).map(|i| square(40. + i as f32 * 5.)).collect();
        let got: Vec<_> = (0..12).map(|i| square(40. + i as f32 * 5. + off(i))).collect();
        score(&got, &truth, 300)
    };
    let (steady, shaking) = (run(&|_| 1.), run(&|i| (i % 2) as f32));
    println!("steady 1 px off: plain {:.3}, without movement {:.3}; shaking by 1 px: {:.3} and {:.3}",
        mean(&steady.flicker), mean(&steady.jitter), mean(&shaking.flicker), mean(&shaking.jitter));
    // Only two of the four sides shift, so half a pixel on average is right.
    assert!(mean(&steady.jitter) < 0.02 && mean(&steady.flicker) > 0.5);
    assert!((0.35..0.65).contains(&mean(&shaking.jitter)));
}

/// Editors pair a matte with its clip by time, not by counting frames.
#[test]
fn the_matte_lines_up_by_time() {
    let d = Dir::new("times");
    for rate in ["30/1", "30000/1001", "24000/1001", "60/1"] {
        let name = rate.replace('/', "_");
        let src = d.path().join(format!("{name}.mp4"));
        let made = std::process::Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-f", "lavfi", "-i", &format!("testsrc2=s=320x180:r={rate}")])
            .args(["-frames:v", "70", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-threads", "2"]).arg(&src).status().unwrap();
        assert!(made.success());
        let r = ok("mask", &d.path().join(name), json!({"file": src, "follow": "none", "shape": {"type": "ellipse", "x": 0.2, "y": 0.2, "width": 0.4, "height": 0.4}}));
        let times = |file: &str| -> Vec<f64> {
            let out = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "packet=pts_time", "-of", "csv=p=0", file]).output().unwrap();
            let mut t: Vec<f64> = String::from_utf8(out.stdout).unwrap().lines().filter_map(|l| l.trim_matches(',').parse().ok()).collect();
            t.sort_by(f64::total_cmp);
            t
        };
        let (a, b) = (times(src.to_str().unwrap()), times(r["matte"]["path"].as_str().unwrap()));
        assert_eq!((a.len(), b.len()), (70, 70));
        let off = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).fold(0., f64::max);
        println!("{rate}: worst difference in time {off:.6} s");
        assert!(off < 2e-6, "{rate}");
    }
}

/// Phones and screen recorders drop frames. The matte must still line up in time, also for a part of the clip.
#[test]
fn uneven_frames_and_a_chosen_part_line_up() {
    let d = Dir::new("uneven");
    let (all, src) = (d.path().join("all.mp4"), d.path().join("uneven.mp4"));
    let s = Sign { x: 190., y: 250., pillar: None, go: |t| about(190., 250., 1., 0., t * 6., 0.) };
    let truth = s.film(&all, 50);
    // Every third frame is missing: 0, 2, 3, 5, 6, 8...
    let made = std::process::Command::new("ffmpeg").args(["-v", "error", "-threads", "2", "-i"]).arg(&all)
        .args(["-vf", "select=not(eq(mod(n\\,3)\\,1))", "-fps_mode", "vfr", "-c:v", "libx264", "-crf", "17", "-threads", "2"]).arg(&src).status().unwrap();
    assert!(made.success());
    let mut shape = s.true_shape(12);
    shape["time"] = json!(12. / 30.);
    let r = ok("mask", &d.path().join("a"), json!({"file": src, "shape": shape, "follow": "position", "feather": 0, "start": 0.4, "end": 1.2, "matte": "video8"}));
    let got = matte(&r);
    assert_eq!((r["matte"]["even_frame_times"].as_bool(), r["matte"]["frame_rate"].as_str(), r["frames"].as_u64()), (Some(false), Some("30/1"), Some(16)));
    let shown = |i: usize| if i % 3 == 1 { i - 1 } else { i };
    let same: Vec<f64> = got.iter().enumerate().map(|(k, m)| iou(m, &truth[shown(12 + k)])).collect();
    println!("uneven times: {} matte frames for {} source frames, IoU mean {:.4} worst {:.4}", got.len(), r["frames"], mean(&same), low(&same));
    assert!(got.len() >= 23 && low(&same) > 0.97);
}
