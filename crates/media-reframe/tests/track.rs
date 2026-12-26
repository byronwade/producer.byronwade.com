mod common;
use common::*;
use media_reframe::Rect;
use serde_json::{json, Value};
use std::path::Path;

/// Compare the frames the tracker says it found with the truth. A true place of None means
/// the subject cannot be seen, so finding it there is a false claim.
struct Score {
    overlaps: Vec<(f64, f64, f64)>, // time, overlap, confidence
    claims: Vec<f64>,
    missed: usize,
    seen: usize,
}

fn score(result: &Value, name: &str, truth: impl Fn(f64) -> Option<Thing>) -> Score {
    let mut s = Score { overlaps: vec![], claims: vec![], missed: 0, seen: 0 };
    for r in rows(result) {
        let found = r.state == "found" || r.state == "person";
        match truth(r.time) {
            Some(t) => {
                s.seen += 1;
                match r.at.filter(|_| found) {
                    Some(b) => s.overlaps.push((r.time, b.overlap(&t.rect()), r.confidence)),
                    None => s.missed += 1,
                }
            }
            None if found => s.claims.push(r.time),
            None => {}
        }
    }
    let worst = s.overlaps.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    println!(
        "{name}: found {} of {} visible frames, mean overlap {:.3}, worst {:.3} at {:.2}s (confidence {:.2}), below half {}, mean confidence {:.2}, false claims {:?}",
        s.overlaps.len(), s.seen, s.mean(), worst.1, worst.0, worst.2, s.bad(), s.overlaps.iter().map(|o| o.2).sum::<f64>() / s.overlaps.len() as f64, s.claims
    );
    s
}

impl Score {
    fn mean(&self) -> f64 {
        self.overlaps.iter().map(|o| o.1).sum::<f64>() / self.overlaps.len().max(1) as f64
    }
    fn bad(&self) -> usize {
        self.overlaps.iter().filter(|o| o.1 < 0.5).count()
    }
}

fn start(dir: &Path, name: &str, file: &Path, first: Thing) -> Value {
    job("track", &dir.join(name), json!({"file": file, "box": boxed(first.rect())}))
}

/// A person walks, comes closer, and swings their legs.
#[test]
fn follows_motion_and_growth() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("walk.mp4");
    let at = |t: f64| Thing::new(Kind::Person(1), 320. + 200. * (t * 0.7).sin(), 190. + 15. * (t * 1.3).cos(), 110. + 14. * t);
    film(&src, 240, "1280x720", |t| Moment::new(1, vec![Thing::new(Kind::Person(4), 120., 200., 120.), at(t)]));
    let r = start(d.path(), "a", &src, at(0.));
    assert_eq!(r["unsure"], json!([]), "nothing alike came near and the look stayed the same");
    let s = score(&r, "walk and grow", |t| Some(at(t)));
    assert!(s.mean() > 0.75 && s.bad() == 0 && s.missed <= 2);
}

/// The camera pans, the light changes and the subject tilts.
#[test]
fn follows_with_a_moving_camera_and_light() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("pan.mp4");
    let at = |t: f64| Thing { tilt: 0.3 * (t * 1.1).sin(), ..Thing::new(Kind::Person(2), 300. + 120. * (t * 0.9).sin(), 180., 170.) };
    film(&src, 240, "1280x720", |t| Moment { room: 2, pan: (t * 90., 20. * t.sin()), light: 1. - 0.4 * (t * 0.8).sin().abs() as f32, things: vec![at(t)] });
    let r = start(d.path(), "a", &src, at(0.));
    // Tilting, the changing light and a small round shape against blotches do bring marks here. They are false alarms.
    println!("{}", r["unsure"]);
    assert!(!r["unsure"].to_string().contains("picked up again"), "never out of sight, so never picked up again");
    let s = score(&r, "pan, light and tilt", |t| Some(at(t)));
    assert!(s.mean() > 0.7 && s.bad() == 0 && s.missed <= 2);
}

/// A small ball crosses up to a third of its own room in a few frames, and bounces.
#[test]
fn follows_a_fast_ball() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("ball.mp4");
    let bounce = |x: f64, low: f64, high: f64| { let s = high - low; let p = (x / s).rem_euclid(2.); low + s * if p > 1. { 2. - p } else { p } };
    let at = |t: f64| Thing::new(Kind::Ball, bounce(60. + t * 420., 30., 610.), bounce(100. + t * 260., 30., 330.), 34.);
    film(&src, 180, "1280x720", |t| Moment::new(3, vec![at(t)]));
    let r = start(d.path(), "a", &src, at(0.));
    // Tilting, the changing light and a small round shape against blotches do bring marks here. They are false alarms.
    println!("{}", r["unsure"]);
    assert!(!r["unsure"].to_string().contains("picked up again"), "never out of sight, so never picked up again");
    let s = score(&r, "fast ball", |t| Some(at(t)));
    assert!(s.mean() > 0.7 && s.bad() <= 2 && s.missed <= 6);
}

fn behind_pole(t: f64) -> (Thing, Thing) {
    (Thing::new(Kind::Person(1), 100. + 80. * t, 190., 150.), Thing::new(Kind::Pole, 330., 180., 700.))
}

/// Fully hidden by a wide pole for a moment, then seen again on the other side.
#[test]
fn comes_back_after_being_hidden() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("pole.mp4");
    film(&src, 180, "1280x720", |t| { let (a, b) = behind_pole(t); Moment::new(4, vec![a, b]) });
    let r = start(d.path(), "a", &src, behind_pole(0.).0);
    println!("{}", r["stretches"]);
    // Share of the person's width that shows beside the pole.
    let shown = |t: f64| { let (a, b) = behind_pole(t); (a.rect().w * a.rect().h - a.rect().common(&b.rect())) / (a.rect().w * a.rect().h) };
    let s = score(&r, "behind a pole", |t| (shown(t) > 0.05).then(|| behind_pole(t).0));
    let after: Vec<_> = rows(&r).into_iter().filter(|r| r.time > 4.2).collect();
    assert!(after.iter().all(|r| r.state == "found" && r.at.unwrap().overlap(&behind_pole(r.time).0.rect()) > 0.6));
    assert!(after.iter().all(|a| doubted(&r, a.time)) && !doubted(&r, 1.), "{}", r["unsure"]);
    assert!(s.claims.is_empty(), "claimed to see a hidden person: {:?}", s.claims);
    // The joins say they are guesses, and still land near the truth.
    let guesses: Vec<_> = rows(&r).into_iter().filter(|r| r.state == "guess").collect();
    assert!(!guesses.is_empty() && guesses.iter().all(|g| g.confidence < 0.5 && g.at.unwrap().overlap(&behind_pole(g.time).0.rect()) > 0.5));
}

/// Whether the result says that it may have followed someone else at this time.
fn doubted(result: &Value, time: f64) -> bool {
    let at = |v: &Value| v.as_f64().unwrap();
    result["unsure"].as_array().unwrap().iter().any(|u| u["followed"] == true && (at(&u["start"]) - 0.01..=at(&u["end"]) + 0.01).contains(&time))
}

/// Out of sight for a moment in one shot. Whoever is there next stands right where the subject would be.
#[test]
fn whoever_comes_back_in_the_same_place_is_unsure() {
    let d = tempfile::tempdir().unwrap();
    for (room, gap) in [(1, 5), (2, 5), (3, 5), (4, 5), (6, 8), (7, 8), (8, 8), (9, 8)] {
        let src = d.path().join(format!("{room}.mp4"));
        let at = |t: f64| Thing::new(Kind::Person(3), 200. + 60. * t, 190., 150.);
        film(&src, 75, "1280x720", |t| Moment::new(room, if (30..30 + gap).contains(&((t * 30.).round() as i32)) { vec![] } else { vec![at(t)] }));
        let r = start(d.path(), &room.to_string(), &src, at(0.));
        println!("{room} {gap}: {} | {}", r["unsure"], r["stretches"]);
        let back: Vec<_> = rows(&r).into_iter().filter(|r| r.time > 1.6).collect();
        assert!(back.len() == 26 && back.iter().all(|b| b.at.is_some() && doubted(&r, b.time)) && !doubted(&r, 0.5), "{room}: {}", r["unsure"]);
    }
}

/// The subject walks out for good. Other people stay in the picture.
#[test]
fn stops_when_the_subject_leaves() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("leaves.mp4");
    let at = |t: f64| Thing::new(Kind::Person(1), 400. + 110. * t, 190., 150.);
    film(&src, 300, "1280x720", |t| Moment::new(5, vec![Thing::new(Kind::Person(3), 150. + 20. * t, 200., 140.), Thing::new(Kind::Person(6), 500., 170., 120.), at(t)]));
    let r = start(d.path(), "a", &src, at(0.));
    let s = score(&r, "walks out", |t| (at(t).x < W as f64 + 20.).then(|| at(t)));
    println!("last seen {}, {} | {}", r["last_seen"], r["note"], r["stretches"]);
    assert!(s.claims.is_empty() && s.bad() == 0, "{:?}", s.claims);
    let seen = r["last_seen"].as_f64().unwrap();
    assert!((1.6..2.5).contains(&seen), "{seen}");
}

fn cut_scene(t: f64) -> Option<Thing> {
    match t {
        t if t < 2. => Some(Thing::new(Kind::Person(2), 200. + 60. * t, 190., 150.)),
        t if t < 3.5 => None,
        t => Some(Thing::new(Kind::Person(2), 470. - 50. * (t - 3.5), 200., 200.)),
    }
}

/// A cut to a shot without the subject, then a cut to a closer view elsewhere.
#[test]
fn finds_the_subject_again_across_cuts() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("cuts.mp4");
    film(&src, 180, "1280x720", |t| Moment::new(if t < 2. { 6 } else if t < 3.5 { 7 } else { 8 },
        cut_scene(t).into_iter().chain((2. ..3.5).contains(&t).then(|| Thing::new(Kind::Person(5), 330., 190., 150.))).collect()));
    let r = start(d.path(), "a", &src, cut_scene(0.).unwrap());
    println!("cuts {} stretches {}", r["cuts"], r["stretches"]);
    let s = score(&r, "across cuts", cut_scene);
    assert_eq!(r["cuts"], json!([2.0, 3.5]));
    assert!(s.claims.is_empty() && s.bad() == 0 && s.missed <= 3 && s.mean() > 0.7);
    // Told to give up at once, it must not come back.
    let brief = job("track", &d.path().join("b"), json!({"file": src, "box": boxed(cut_scene(0.).unwrap().rect()), "wait": 0.5}));
    assert!(brief["last_seen"].as_f64().unwrap() < 2.);
}

/// Two people in the same clothes pass, one behind the other. Nothing in the picture says
/// which is which, so a person may have to say. What they say must hold, in both directions.
#[test]
fn corrections_repair_the_track_and_survive_later_passes() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("twins.mp4");
    let at = |t: f64| Thing::new(Kind::Person(1), 120. + 80. * t, 185., 150.);
    // The other one turns round behind the pole, so carrying on at the same pace is wrong too.
    let other = |t: f64| Thing::new(Kind::Person(1), if t < 2.2 { 560. - 100. * t } else { 340. + 90. * (t - 2.2) }, 195., 150.);
    let mine = |t: f64| Thing { x: if t < 2.6 { at(t).x } else { 328. - 80. * (t - 2.6) }, ..at(t) };
    film(&src, 180, "1280x720", |t| Moment::new(9, vec![other(t), mine(t), Thing::new(Kind::Pole, 330., 180., 700.)]));
    let before = start(d.path(), "a", &src, mine(0.));
    let clear = |t: f64| ((mine(t).x - 330.).abs() > 85.).then(|| mine(t));
    // Nobody could tell these two apart, but every frame on the wrong one is marked.
    let wrong: Vec<f64> = rows(&before).iter().filter(|r| r.time > 2.6 && r.at.is_some_and(|b| b.overlap(&mine(r.time).rect()) < 0.3)).map(|r| r.time).collect();
    assert!(wrong.len() > 30 && wrong.iter().all(|t| doubted(&before, *t)), "{}", before["unsure"]);
    let s = score(&before, "same clothes, uncorrected", clear);
    let fix = |t: f64| { let mut b = boxed(mine(t).rect()); b["time"] = t.into(); b };
    let fixed = job("track", &d.path().join("b"), json!({"file": src, "previous": d.path().join("a/receipt.json"), "corrections": [fix(4.5)]}));
    let f = score(&fixed, "same clothes, one correction", clear);
    println!("wrong frames before {}, after {}", s.bad(), f.bad());
    assert!(f.bad() < 5 && f.missed < 40);
    let again = job("track", &d.path().join("c"), json!({"file": src, "previous": d.path().join("b/receipt.json")}));
    assert_eq!(read(&again["track"])["frames"], read(&fixed["track"])["frames"]);
    assert_eq!(again["corrections"], fixed["corrections"]);
    let row = rows(&again).into_iter().find(|r| (r.time - 4.5).abs() < 0.01).unwrap();
    assert!(row.state == "person" && row.at.unwrap().overlap(&mine(4.5).rect()) > 0.99);
    // Taking the correction away goes back to the first answer.
    let undone = job("track", &d.path().join("d"), json!({"file": src, "previous": d.path().join("c/receipt.json"), "remove": [4.5]}));
    assert_eq!(read(&undone["track"])["frames"], read(&before["track"])["frames"]);
}

/// A box drawn in the middle works backwards too, a hidden mark stops it, and a range is kept.
#[test]
fn works_backwards_and_respects_hidden_marks() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("middle.mp4");
    let at = |t: f64| Thing::new(Kind::Person(2), 320. + 200. * (t * 0.8).sin(), 190., 140.);
    film(&src, 180, "1280x720", |t| Moment::new(1, vec![at(t)]));
    let mut b = boxed(at(4.).rect());
    b["time"] = 4.0.into();
    let s = score(&job("track", &d.path().join("a"), json!({"file": src, "box": b})), "from the middle", |t| Some(at(t)));
    assert!(s.missed <= 1 && s.mean() > 0.75 && s.bad() == 0);
    let marked = job("track", &d.path().join("b"), json!({"file": src, "box": b, "start": 1.0, "end": 5.5, "corrections": [{"time": 4.8, "hidden": true}]}));
    let list = rows(&marked);
    assert!((list[0].time - 1.).abs() < 0.001 && list.len() == 135, "{} {}", list[0].time, list.len());
    assert!(list.iter().all(|r| (r.at.is_some()) == (r.time < 4.79)));
    // Straight lines between the sparse keyframes stay close to the full track.
    let keys = marked["keyframes"].as_array().unwrap();
    println!("{} keyframes for {} frames", keys.len(), list.len());
    for r in list.iter().filter(|r| r.at.is_some()) {
        let i = keys.iter().rposition(|k| k["time"].as_f64().unwrap() <= r.time + 0.001).unwrap();
        let get = |i: usize| { let k = &keys[i.min(keys.len() - 1)]; (k["time"].as_f64().unwrap(), media_reframe::Rect { x: k["x"].as_f64().unwrap(), y: k["y"].as_f64().unwrap(), w: k["width"].as_f64().unwrap(), h: k["height"].as_f64().unwrap() }) };
        let ((t0, a), (t1, b)) = (get(i), get(i + 1));
        let line = a.mix(&b, if t1 > t0 { (r.time - t0) / (t1 - t0) } else { 0. });
        assert!(line.overlap(&r.at.unwrap()) > 0.85, "{}", r.time);
    }
}

#[test]
fn explains_bad_requests() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("plain.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1", "-pix_fmt", "yuv420p"], &src);
    let sound = d.path().join("sound.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1"], &sound);
    let b = json!({"x": 0.2, "y": 0.2, "width": 0.2, "height": 0.2});
    for (n, (config, words)) in [
        (json!({"file": src}), "Draw a box"),
        (json!({"file": src, "box": {"x": 0.9, "y": 0.2, "width": 0.3, "height": 0.2}}), "must stay inside"),
        (json!({"file": src, "box": b, "corrections": [{"time": 9, "x": 0.1, "y": 0.1, "width": 0.1, "height": 0.1}]}), "past the end"),
        (json!({"file": src, "box": b, "start": 2, "end": 1}), "after the start"),
        (json!({"file": sound, "box": b}), "no video"),
        (json!({"file": d.path().join("none.mp4"), "box": b}), "existing local media"),
        (json!({"file": src, "box": b, "wait": "long"}), "wait must be"),
        (json!({"file": src, "box": b, "corrections": [{"time": 0.5, "hidden": "yes"}]}), "hidden must be"),
    ].into_iter().enumerate() {
        let r = job("track", &d.path().join(format!("e{n}")), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(words)), "{words}: {r}");
    }
}

/// A cut, after which either the same person or someone else is in the picture. Returns how
/// often the same person was picked up, and which others were taken for them.
fn after_a_cut(people: std::ops::Range<u64>, light: f32) -> (usize, Vec<(u64, u64)>) {
    let d = tempfile::tempdir().unwrap();
    let (mut right, mut wrong) = (0, vec![]);
    let next = |p: u64| if p + 1 == people.end { people.start } else { p + 1 };
    for first in people.clone() {
        for second in [first, next(first)] {
            let src = d.path().join(format!("{first}-{second}.mp4"));
            let at = |t: f64| if t < 0.7 { Thing::new(Kind::Person(first), 200. + 60. * t, 190., 150.) } else { Thing::new(Kind::Person(second), 430. - 40. * t, 180., 175.) };
            film(&src, 45, "640x360", |t| Moment { light: if t < 0.7 { 1. } else { light }, ..Moment::new(first + if t < 0.7 { 0 } else { 20 }, vec![at(t)]) });
            let r = start(d.path(), &format!("{first}-{second}-job"), &src, at(0.));
            let list = rows(&r);
            let after: Vec<_> = list.iter().filter(|r| r.time > 0.71 && r.state == "found").collect();
            let there = after.iter().filter(|r| r.at.unwrap().overlap(&at(r.time).rect()) > 0.5).count();
            if first == second { right += (there > 18) as usize } else if !after.is_empty() { wrong.push((first, second)) }
        }
    }
    println!("people {people:?}, light {light}: same person picked up {right} of {}, others taken for them {wrong:?}", people.end - people.start);
    (right, wrong)
}

/// The limits were set on people 1 to 8, so others are the fair test.
#[test]
fn tells_the_subject_from_other_people_after_a_cut() {
    let (right, wrong) = after_a_cut(9..21, 1.);
    assert!(right >= 11 && wrong.len() <= 1);
}

#[test]
fn a_darker_shot_after_a_cut() {
    let (right, wrong) = after_a_cut(9..15, 0.75);
    assert!(right >= 5 && wrong.len() <= 1);
}

/// Persons 2 and 3 wear shirts of one color in two brightnesses.
#[test]
fn same_color_in_another_brightness_is_someone_else() {
    let (right, wrong) = after_a_cut(1..9, 1.);
    assert!(right >= 7 && wrong.is_empty());
}

/// Someone in the same color, lighter or darker, is not followed. The result says where they are.
#[test]
fn a_lighter_or_darker_lookalike_is_unsure() {
    let d = tempfile::tempdir().unwrap();
    for (n, (p, lighter)) in [(9, 50.), (11, -50.), (12, 60.), (14, -45.)].into_iter().enumerate() {
        let src = d.path().join(format!("{n}.mp4"));
        let at = |t: f64| if t < 0.7 { Thing::new(Kind::Person(p), 200. + 60. * t, 190., 150.) } else { Thing::new(Kind::Alike(p, p + 100, lighter), 430. - 40. * t, 180., 175.) };
        film(&src, 45, "640x360", |t| Moment::new(p + if t < 0.7 { 0 } else { 20 }, vec![at(t)]));
        let r = start(d.path(), &format!("{n}-job"), &src, at(0.));
        println!("{p} {lighter}: {} | {}", r["unsure"], r["note"]);
        assert!(rows(&r).iter().all(|r| r.time < 0.69 || r.at.is_none()), "{p} {lighter}: followed someone else");
        let u = &r["unsure"][0];
        let seen = Rect { x: u["x"].as_f64().unwrap(), y: u["y"].as_f64().unwrap(), w: u["width"].as_f64().unwrap(), h: u["height"].as_f64().unwrap() };
        let start = u["start"].as_f64().unwrap();
        assert!((0.69..0.9).contains(&start) && seen.overlap(&at(start).rect()) > 0.5, "{r}");
        assert!(r["note"].as_str().unwrap().contains("may be someone else"), "{r}");
    }
}

/// Someone can look so much alike that nothing tells them apart. So whoever is picked up after a cut is
/// unsure until a person says who it is, and a video made from the track says so too.
#[test]
fn whoever_is_picked_up_after_a_cut_is_unsure_until_confirmed() {
    let d = tempfile::tempdir().unwrap();
    let mut followed = 0;
    for (n, (p, second)) in [(1, Kind::Alike(1, 101, 30.)), (5, Kind::Alike(5, 105, -45.)), (16, Kind::Alike(16, 116, 20.)), (3, Kind::Person(3)), (17, Kind::Person(17))].into_iter().enumerate() {
        let src = d.path().join(format!("{n}.mp4"));
        let at = |t: f64| if t < 0.7 { Thing::new(Kind::Person(p), 200. + 60. * t, 190., 150.) } else { Thing::new(second, 430. - 40. * t, 180., 175.) };
        film(&src, 45, "640x360", |t| Moment::new(p + if t < 0.7 { 0 } else { 20 }, vec![at(t)]));
        let r = start(d.path(), &format!("{n}-job"), &src, at(0.));
        let after: Vec<_> = rows(&r).into_iter().filter(|r| r.time > 0.69 && r.at.is_some()).collect();
        println!("{p}: {} frames, {} | {}", after.len(), r["unsure"], r["note"]);
        if after.is_empty() {
            continue;
        }
        followed += 1;
        assert!(after.iter().all(|a| doubted(&r, a.time)) && !doubted(&r, 0.5), "{r}");
        assert!(r["note"].as_str().unwrap().contains("may be someone else"), "{r}");
        // The reframed video carries the warning, for its subject and for anyone it keeps in view.
        for (k, config) in [json!({"file": src, "track": r["track"], "render": false}), json!({"file": src, "keep": [{"track": r["track"], "name": "Guest"}], "render": false}),
            json!({"file": src, "track": r["track"], "render": false, "mode": "fit"})].into_iter().enumerate() {
            let v = job("reframe", &d.path().join(format!("{n}-{k}")), config);
            assert!(after.iter().all(|a| doubted(&v, a.time)), "{v}");
            assert_eq!(v["unsure"][0]["of"], if k == 1 { "Guest" } else { "subject" });
            assert!(v["note"].as_str().unwrap().contains("may be someone else") && v["advice"].to_string().contains("may be someone else"), "{v}");
        }
        // The part before the cut is sure.
        let v = job("reframe", &d.path().join(format!("{n}-early")), json!({"file": src, "track": r["track"], "end": 0.6, "render": false}));
        assert!(v["unsure"].as_array().unwrap().is_empty() && !v["note"].as_str().unwrap().contains("may be someone else"), "{v}");
        // A box from a person settles the whole shot, before and after it.
        let mut fix = boxed(at(1.2).rect());
        fix["time"] = 1.2.into();
        let r = job("track", &d.path().join(format!("{n}-fixed")), json!({"file": src, "previous": d.path().join(format!("{n}-job/receipt.json")), "corrections": [fix]}));
        assert!(r["unsure"].as_array().unwrap().is_empty(), "{}", r["unsure"]);
        assert!(rows(&r).iter().filter(|r| r.time > 0.9 && r.at.is_some()).count() > 15, "{r}");
    }
    assert!(followed >= 3, "too few were followed to test this");
}

/// Someone alike comes near, or takes the subject's place. Which one is followed afterwards cannot be known,
/// so the time from which to check is marked. One person alone in the picture brings no mark.
#[test]
fn lookalikes_and_a_new_look_are_unsure() {
    let d = tempfile::tempdir().unwrap();
    for k in 1..5 {
        let at = |t: f64| Thing::new(Kind::Person(k), 140. + (50. + 6. * k as f64) * t, 190., 130. + 4. * k as f64);
        // They meet at about 3 seconds.
        let other = |t: f64| Thing::new(if k % 2 == 0 { Kind::Person(k) } else { Kind::Alike(k, k + 20, 0.) }, 500. - 70. * t, 195., 140.);
        let swap = |t: f64| if t < 1.5 { at(t) } else { Thing { kind: Kind::Alike(k, k + 20, if k % 2 == 0 { 0. } else { 30. }), ..at(t) } };
        let scene = |name: &str, things: &dyn Fn(f64) -> Vec<Thing>| {
            let src = d.path().join(format!("{name}{k}.mp4"));
            film(&src, 100, "640x360", |t| Moment::new(10 + k, things(t)));
            let r = start(d.path(), &format!("{name}{k}"), &src, at(0.));
            println!("{name} {k}: {}", r["unsure"]);
            r
        };
        assert_eq!(scene("alone", &|t| vec![at(t)])["unsure"], json!([]));
        let near = scene("crossing", &|t| vec![at(t), other(t)]);
        let from = near["unsure"][0]["start"].as_f64().unwrap();
        assert!((0.5..2.5).contains(&from) && doubted(&near, 3.2) && near["unsure"][0]["reason"].as_str().unwrap().contains("much the same"), "{near}");
        let new = scene("swap", &|t| vec![swap(t)]);
        let from = new["unsure"][0]["start"].as_f64().unwrap();
        assert!((1.45..1.7).contains(&from) && doubted(&new, 3.2) && new["unsure"][0]["reason"].as_str().unwrap().contains("look of what was followed changed"), "{new}");
        assert!(rows(&new).iter().any(|r| r.time > 2. && r.confidence > 0.9), "a good match is no proof");
    }
}

/// With or without anything to doubt, and for every kind of result.
#[test]
fn every_result_says_to_watch_it() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    let says = |v: &Value| {
        let n = v["note"].as_str().unwrap_or_default();
        assert!(["by appearance only", "cannot tell people or things that look alike apart", "Watch the whole result before you use it", "not who it is"].iter().all(|w| n.contains(w)), "{v}");
    };
    let t = job("track", &d.path().join("t"), json!({"file": src, "box": {"x": 0.3, "y": 0.3, "width": 0.2, "height": 0.3}}));
    says(&t);
    says(&read(&t["track"]));
    let guest = json!([{"name": "Guest", "track": t["track"]}]);
    for (n, more) in [json!({"track": t["track"]}), json!({"track": t["track"], "mode": "fit"}), json!({"keep": guest, "render": false}), json!({"render": false})].into_iter().enumerate() {
        let mut c = more;
        c["file"] = json!(src);
        c["long_side"] = 320.into();
        says(&job("reframe", &d.path().join(n.to_string()), c));
    }
}

/// A track from before doubts were kept is not taken for a sure one.
#[test]
fn an_older_track_does_not_pass_as_sure() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    let t = job("track", &d.path().join("t"), json!({"file": src, "box": {"x": 0.3, "y": 0.3, "width": 0.2, "height": 0.3}}));
    let mut data: Value = serde_json::from_slice(&std::fs::read(t["track"].as_str().unwrap()).unwrap()).unwrap();
    data.as_object_mut().unwrap().remove("unsure").unwrap();
    let old = d.path().join("old.json");
    std::fs::write(&old, data.to_string()).unwrap();
    let r = job("reframe", &d.path().join("r"), json!({"file": src, "track": old, "render": false}));
    assert!(r["note"].as_str().is_some_and(|n| n.contains("earlier version")), "{r}");
}

/// These two look clearly like themselves only up to 1.6 seconds after the cut.
#[test]
fn is_found_from_the_first_frame_after_a_cut() {
    let d = tempfile::tempdir().unwrap();
    for (p, size) in [(10, 105.), (6, 130.)] {
        let src = d.path().join(format!("{p}.mp4"));
        let at = |t: f64| if t < 1. { Thing::new(Kind::Person(p), 200. + 60. * t, 190., 150.) } else { Thing::new(Kind::Person(p), 430. - 40. * t, 185., size) };
        film(&src, 90, "640x360", |t| Moment { pan: if t < 1. { (0., 0.) } else { (170., 40.) }, ..Moment::new(p, vec![at(t)]) });
        let r = start(d.path(), &format!("{p}-job"), &src, at(0.));
        let s = score(&r, &format!("person {p} after a cut"), |t| Some(at(t)));
        assert_eq!(r["cuts"], json!([1.0]));
        assert!(s.missed <= 1 && s.bad() == 0, "{}", r["stretches"]);
    }
}


/// Nothing already in the job folder may be replaced.
#[test]
fn a_track_file_already_in_the_job_folder_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    std::fs::write(d.path().join("track.json"), "mine").unwrap();
    let r = job("track", d.path(), json!({"file": src, "box": {"x": 0.3, "y": 0.3, "width": 0.2, "height": 0.3}}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("already holds track.json")), "{r}");
    assert_eq!(std::fs::read(d.path().join("track.json")).unwrap(), b"mine");
}

/// The box was drawn on the frame at 0. A later pass from 2 seconds may not claim a person put it there.
#[test]
fn a_new_start_does_not_move_the_first_box_in_time() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    let first = job("track", &d.path().join("a"), json!({"file": src, "box": {"x": 0.3, "y": 0.3, "width": 0.2, "height": 0.3}}));
    assert_eq!(first["box"]["time"], 0.0, "{first}");
    let again = |name: &str, more: Value| {
        let mut c = json!({"file": src, "previous": d.path().join("a/receipt.json"), "start": 2});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        job("track", &d.path().join(name), c)
    };
    let r = again("b", json!({}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("draw a new box")), "{r}");
    // A new box belongs to the new start.
    let r = again("c", json!({"box": {"x": 0.4, "y": 0.4, "width": 0.2, "height": 0.3}}));
    let list = rows(&r);
    assert!(list[0].state == "person" && (list[0].time - 2.).abs() < 0.001 && (list[0].at.unwrap().x - 0.4).abs() < 1e-6 && r["box"]["time"] == 2.0);
}

/// A box drawn midway is followed back to the start in every kind of file, to the right place.
#[test]
fn works_backwards_in_every_kind_of_file() {
    let d = tempfile::tempdir().unwrap();
    let at = |t: f64| Thing::new(Kind::Person(2), 200. + 45. * t, 190., 140.);
    let master = d.path().join("master.mp4");
    film(&master, 180, "640x360", |t| Moment::new(1, vec![at(t)]));
    let m = master.to_str().unwrap();
    let mut b = boxed(at(5.).rect());
    b["time"] = 5.0.into();
    for (name, codec) in [("a.avi", &["-c:v", "mpeg4", "-q:v", "3"][..]), ("b.avi", &["-c:v", "mjpeg", "-q:v", "3"]), ("c.mkv", &["-c", "copy"]), ("d.ts", &["-c", "copy"]), ("e.webm", &["-c:v", "libvpx", "-b:v", "2M", "-deadline", "realtime", "-cpu-used", "8"])] {
        let src = d.path().join(name);
        ffmpeg(&[&["-i", m], codec].concat(), &src);
        // 180 frames, so the way back takes more than one read from the middle of the file.
        let s = score(&job("track", &d.path().join(format!("{name}-job")), json!({"file": src, "box": b})), name, |t| Some(at(t)));
        assert!(s.seen == 180 && s.missed <= 1 && s.bad() == 0 && s.mean() > 0.75, "{name}");
    }
}

/// A different, longer video saved over the first one is not what was tracked.
#[test]
fn a_track_is_refused_after_the_file_was_replaced() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    let old = d.path().join("t/receipt.json");
    let b = json!({"x": 0.3, "y": 0.3, "width": 0.2, "height": 0.3});
    let t = job("track", &d.path().join("t"), json!({"file": src, "box": b}));
    // The same bytes saved again are still the same video.
    std::fs::write(&src, std::fs::read(&src).unwrap()).unwrap();
    let same = job("reframe", &d.path().join("same"), json!({"file": src, "track": t["track"], "render": false}));
    assert_eq!(same["followed"], "subject", "{same}");
    ffmpeg(&["-f", "lavfi", "-i", "mandelbrot=s=640x360:r=30", "-t", "8", "-pix_fmt", "yuv420p"], &src);
    for (n, (preset, config)) in [
        ("reframe", json!({"file": src, "track": t["track"], "render": false})),
        ("reframe", json!({"file": src, "keep": [{"track": old}], "render": false})),
        ("reframe", json!({"file": src, "previous": d.path().join("same/receipt.json"), "render": false})),
        ("track", json!({"file": src, "previous": old})),
    ].into_iter().enumerate() {
        let r = job(preset, &d.path().join(format!("a{n}")), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains("has changed")), "{r}");
    }
}

/// A small subject that goes out of sight must not take many times longer than a large one.
#[test]
fn looking_for_a_small_subject_stays_quick() {
    let d = tempfile::tempdir().unwrap();
    let run = |size: usize| {
        let src = d.path().join(format!("{size}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", "color=c=0x406080:s=1280x720:r=30:d=2", "-f", "lavfi", "-i", "mandelbrot=s=320x320:r=30", "-filter_complex",
            &format!("[0]noise=alls=20:allf=t[a];[1]trim=duration=2,scale={size}:{size}[b];[a][b]overlay=x=600:y=300:enable='lt(t,0.5)',format=yuv420p")], &src);
        let start = std::time::Instant::now();
        let r = job("track", &d.path().join(format!("{size}-job")), json!({"file": src, "box": {"x": 0.46875, "y": 0.416667, "width": size as f64 / 1280., "height": size as f64 / 720.}}));
        assert!(r["error"].is_null(), "{r}");
        start.elapsed().as_secs_f64()
    };
    let (large, others) = (run(300), [35, 20, 13, 7].map(|s| (s, run(s))));
    println!("60 frames: {large:.1} s for a 300 pixel subject, others {others:.1?}");
    assert!(others.iter().all(|o| o.1 < large * 4.), "{others:.1?} against {large:.1} s");
}

/// Quick is no use if it does not find them. Small people, out of the picture for a second and back elsewhere.
#[test]
fn finds_a_small_subject_again() {
    let d = tempfile::tempdir().unwrap();
    for (size, people) in [(20., 1..5u64), (32., 1..5)] {
        let (mut right, mut wrong) = (0, 0);
        for p in people.clone() {
            let src = d.path().join(format!("{size}-{p}.mp4"));
            let at = |t: f64| if t < 1. { Some(Thing::new(Kind::Person(p), 200. + 30. * t, 190., size)) } else if t < 2. { None } else { Some(Thing::new(Kind::Person(p), 470. - 30. * (t - 2.), 120., size)) };
            film(&src, 90, "1280x720", |t| Moment::new(if t < 1. { p } else if t < 2. { p + 10 } else { p + 20 }, at(t).into_iter().collect()));
            let s = score(&start(d.path(), &format!("{size}-{p}-job"), &src, at(0.).unwrap()), &format!("{size} high, person {p}"), at);
            right += s.overlaps.iter().filter(|o| o.0 > 2. && o.1 > 0.5).count().min(1);
            wrong += s.claims.len() + s.bad();
        }
        println!("{size} pixels of 360 high: found again {right} of 4, wrong frames {wrong}");
        assert!(right >= 4 && wrong == 0);
    }
}

/// The length is known at the start, so nobody waits for an answer that was certain.
#[test]
fn too_long_is_said_at_once() {
    let d = tempfile::tempdir().unwrap();
    let (once, src) = (d.path().join("once.mp4"), d.path().join("long.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "color=c=gray:s=64x36:r=60:d=100", "-pix_fmt", "yuv420p", "-preset", "ultrafast"], &once);
    ffmpeg(&["-stream_loop", "166", "-i", once.to_str().unwrap(), "-c", "copy"], &src);
    let b = json!({"x": 0.3, "y": 0.3, "width": 0.3, "height": 0.3});
    let start = std::time::Instant::now();
    let r = job("track", &d.path().join("a"), json!({"file": src, "box": b}));
    println!("refused after {:.1} s", start.elapsed().as_secs_f64());
    assert!(r["error"].as_str().is_some_and(|e| e.contains("too long")) && start.elapsed().as_secs_f64() < 15., "{r}");
    // A short part of the same file is fine.
    let r = job("track", &d.path().join("b"), json!({"file": src, "box": b, "start": 16000, "end": 16001}));
    assert_eq!(r["frames"], 60, "{r}");
}
