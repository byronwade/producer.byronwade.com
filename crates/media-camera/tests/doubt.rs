//! What was measured loosely, and what no check can see, must never be passed off as sure.
mod common;
use common::*;
use serde_json::{json, Value};

const SIZE: (usize, usize) = (640, 360);
const FRAMES: usize = 90;

/// A 2 m slide. `grow` is how much longer the lens is in the last picture than in the first.
fn slide(grow: f64, off: (f64, f64)) -> impl Fn(usize) -> View {
    move |i| {
        let k = i as f64 / (FRAMES - 1) as f64;
        let fov = 2. * ((55f64.to_radians() / 2.).tan() / (1. + grow * k)).atan().to_degrees();
        View { off, ..View::new([-0.6 + 2. * k, -4., 1.5], [0.1 + 0.35 * k, 4., 0.8], fov) }
    }
}
/// A longer slide with more turning, which shows more of the lens.
fn wide(i: usize) -> View {
    let k = i as f64 / (FRAMES - 1) as f64;
    View::new([-2.2 + 4.4 * k, -4. + 0.5 * k, 1.5 + 0.3 * k], [0., 4., 0.6], 55.)
}
fn film(name: &str, shot: &impl Fn(usize) -> View) -> Set {
    set(name, SIZE, FRAMES, |i| (shot(i), room()))
}
/// A spot marked once, on the nearest whole pixel, as with a mouse.
fn mark(shot: &impl Fn(usize) -> View, i: usize, p: V) -> Value {
    let q = shot(i).see(p, SIZE.0, SIZE.1).unwrap();
    json!({"frame": i, "x": q.0.round(), "y": q.1.round()})
}
fn warned(r: &Value, text: &str) -> bool {
    r["warnings"].as_array().unwrap_or_else(|| panic!("{r}")).iter().any(|w| w.as_str().unwrap().contains(text))
}
fn sure(r: &Value) -> usize {
    r["picks"].as_array().unwrap_or_else(|| panic!("{r}")).iter().filter(|p| p["sure"] == true).count()
}
/// Open floor of the room, in view through the whole slide.
const FLOOR: [V; 6] = [[-1.2, 1.2, 0.], [1.1, 1.3, 0.], [0.1, 1.2, 0.], [1., 2.6, 0.], [-1.2, 2.2, 0.], [0.6, 1.9, 0.]];
/// Upper front corners of two boxes. From here they stick to the wall behind.
const CORNERS: [V; 2] = [[-1.4, 3., 1.3], [1., 4., 2.2]];

/// Spots on the floor, on two boxes and on the far wall.
const AROUND: [V; 10] = [FLOOR[0], FLOOR[1], FLOOR[2], [-2., 3., 0.6], [1.7, 4., 1.1], [1.3, 4., 0.6], [0., 8., 1.6], [-2.5, 8., 1.9], [-4., 8., 2.], [-1., 8., 0.6]];

#[test]
fn nothing_is_sure_over_a_loose_ruler_and_later_jobs_know_it() {
    let shot = wide;
    let films = film("doubt-ruler", &shot);
    let solve = films.solve("solve", json!({}))["files"]["camera"].clone();
    let place = |name: &str, mut ask: Value, from: &Value| {
        ask["solve"] = from.clone();
        job("camera_place", &films.folder.path().join(name), ask)
    };
    let spot = |p: V| mark(&shot, 45, p);
    let ruler = |a: V, b: V| json!({"from": spot(a), "to": spot(b), "meters": long(sub(a, b))});
    let ground: Vec<Value> = [0, 1, 4, 3].map(|n| spot(FLOOR[n])).to_vec();

    // Control: with the size still a guess, the ground itself is measured well.
    let plain = place("plain", json!({"ground": ground}), &solve);
    assert!(sure(&plain) > 0, "{plain}");

    let loose = place("loose", json!({"ground": ground, "scale": ruler(CORNERS[0], CORNERS[1])}), &solve);
    println!("{}", loose["picks"]);
    assert!(sure(&loose) == 0 && warned(&loose, "from a ruler"), "{loose}");
    assert!(loose["picks"].as_array().unwrap().iter().all(|p| p["distance_doubt_percent"].is_null()), "{loose}");
    // Nothing about the ruler is asked in the next two jobs, and it still counts.
    let mut last = loose;
    for name in ["again", "and-again"] {
        last = place(name, json!({"origin": spot(FLOOR[4])}), &last["files"]["camera"]);
        assert!(sure(&last) == 0 && warned(&last, "from a ruler"), "{last}");
        assert!(last["unsure"].as_array().unwrap().contains(&json!("size")), "{last}");
    }
    // A better ruler settles it, because no distance rests on the old one any more.
    let good = place("good", json!({"origin": spot(FLOOR[4]), "scale": ruler(FLOOR[1], FLOOR[4])}), &last["files"]["camera"]);
    assert!(!warned(&good, "from a ruler") && sure(&good) > 0, "{good}");
    let real = long(sub(FLOOR[4], shot(45).eye));
    let got = good["picks"].as_array().unwrap().iter().find(|p| p["pick"] == "origin").unwrap()["distance"].as_f64().unwrap();
    assert!((got / real - 1.).abs() < 0.03, "{got} {real}");
}

#[test]
fn a_loose_ruler_end_counts_even_when_it_is_also_a_ground_pick() {
    let shot = wide;
    let films = film("doubt-end", &shot);
    let solve = films.solve("solve", json!({}));
    let spot = |p: V| mark(&shot, 45, p);
    let ground = [spot(FLOOR[0]), spot(FLOOR[1]), spot(FLOOR[4]), spot(CORNERS[1])];
    let r = job("camera_place", &films.folder.path().join("a"), json!({"solve": solve["files"]["camera"], "ground": ground,
        "scale": {"from": ground[1], "to": ground[3], "meters": long(sub(FLOOR[1], CORNERS[1]))}}));
    assert!(r["picks"].as_array().unwrap_or_else(|| panic!("{r}")).iter().all(|p| p["pick"] == "ground"), "{r}");
    assert!(sure(&r) == 0 && warned(&r, "from a ruler"), "{r}");
}

#[test]
fn a_camera_height_is_no_surer_than_the_ground_under_it() {
    let shot = wide;
    let films = film("doubt-height", &shot);
    let solve = films.solve("solve", json!({}))["files"]["camera"].clone();
    let place = |name: &str, mut ask: Value, from: &Value| {
        ask["solve"] = from.clone();
        job("camera_place", &films.folder.path().join(name), ask)
    };
    let spot = |p: V| mark(&shot, 45, p);
    let floor: Vec<Value> = FLOOR.iter().map(|p| spot(*p)).collect();
    // One of the spots is on top of a box.
    let bad = json!([floor[0], floor[1], floor[2], spot(CORNERS[0])]);
    let r = place("both", json!({"ground": bad, "camera_height": 1.5}), &solve);
    assert!(sure(&r) == 0 && warned(&r, "from a camera height"), "{r}");
    // Given one after the other, and with no pick at all in the job that sets the size.
    let r = place("ground", json!({"ground": bad}), &solve);
    assert!(warned(&r, "ground rests on picks"), "{r}");
    let r = place("height", json!({"camera_height": 1.5}), &r["files"]["camera"]);
    assert!(warned(&r, "from a camera height") && warned(&r, "ground rests on picks"), "{r}");
    let r = place("pick", json!({"origin": floor[2]}), &r["files"]["camera"]);
    assert!(sure(&r) == 0 && warned(&r, "from a camera height"), "{r}");
    // Nothing picked under the camera at all.
    let r = place("bare", json!({"camera_height": 1.5}), &solve);
    assert!(warned(&r, "from a camera height"), "{r}");
    // Nor with a spot on a floor whose slope is still a guess.
    let r = place("guess", json!({"origin": floor[4], "camera_height": 1.5}), &solve);
    assert!(sure(&r) == 0 && warned(&r, "from a camera height"), "{r}");
}

/// Control: in a finer picture the ground is measured well enough, in one job or in two.
#[test]
fn a_camera_height_over_well_measured_ground_is_sure() {
    let films = set("doubt-fine", (1280, 720), FRAMES, |i| (wide(i), room()));
    let solve = films.solve("solve", json!({}))["files"]["camera"].clone();
    let spots = [[-2., 1.6, 0.], [1.8, 1.4, 0.], [-1.2, 2.2, 0.], [1., 2.6, 0.]];
    let ground = spots.map(|p| {
        let q = wide(45).see(p, 1280, 720).unwrap();
        json!({"frame": 45, "x": q.0.round(), "y": q.1.round()})
    });
    let place = |name: &str, ask: Value| job("camera_place", &films.folder.path().join(name), ask);
    let r = place("one", json!({"solve": solve, "ground": ground, "camera_height": 1.5}));
    assert!(sure(&r) == 4 && r["unsure"] == json!([]), "{r}");
    for (said, p) in r["picks"].as_array().unwrap().iter().zip(spots) {
        let off = said["distance"].as_f64().unwrap() / long(sub(p, wide(45).eye)) - 1.;
        println!("{:.1}% off, says {}%", off * 100., said["distance_doubt_percent"]);
        assert!(off.abs() < 0.04, "{said}");
    }
    let r = place("first", json!({"solve": solve, "ground": ground}));
    let r = place("then", json!({"solve": r["files"]["camera"], "camera_height": 1.5}));
    assert!(r["unsure"] == json!([]) && !warned(&r, "from a camera height"), "{r}");
}

/// The same slide in a finer picture, where ground picks are measured well enough to be sure.
const FINE: (usize, usize) = (1280, 720);
fn fine() -> (Set, Value) {
    let films = set("doubt-fine", FINE, FRAMES, |i| (wide(i), room()));
    let solve = films.solve("solve", json!({}))["files"]["camera"].clone();
    (films, solve)
}
fn fine_mark_in(i: usize, p: V) -> Value {
    let q = wide(i).see(p, FINE.0, FINE.1).unwrap();
    json!({"frame": i, "x": q.0.round(), "y": q.1.round()})
}
fn fine_mark(p: V) -> Value {
    fine_mark_in(45, p)
}
/// Marked in two pictures, so that even a spot on a box is measured closely.
fn twice(p: V) -> Value {
    let mut v = fine_mark_in(20, p);
    v["also"] = fine_mark_in(70, p);
    v
}
/// On the front of a box, 0.4 m up.
fn on_box() -> Value {
    twice([0., 1.8, 0.4])
}
const GROUND: [V; 4] = [[-2., 1.6, 0.], [1.8, 1.4, 0.], [-1.2, 2.2, 0.], [1., 2.6, 0.]];
/// How high the camera is in the first picture.
const HIGH: f64 = 1.5;

/// How far off the distance to a spot on the floor is, and whether it is called sure.
fn floor_spot(films: &Set, name: &str, from: &Value) -> (f64, bool, Value) {
    let r = job("camera_place", &films.folder.path().join(name), json!({"solve": from, "x_axis": fine_mark(GROUND[3])}));
    let said = r["picks"].as_array().unwrap_or_else(|| panic!("{name}: {r}"))[0].clone();
    let off = said["distance"].as_f64().unwrap() / long(sub(GROUND[3], wide(45).eye)) - 1.;
    println!("{name}: {:.1}% off, sure {}, unsure {}", off * 100., said["sure"], r["unsure"]);
    (off, said["sure"] == true, r)
}

/// Zero may go on top of anything. A camera height is still the height over the picked ground.
#[test]
fn a_camera_height_is_measured_from_the_picked_ground_in_any_order() {
    let (films, solve) = fine();
    let ask = |step: char| match step {
        'g' => ("ground", json!(GROUND.map(fine_mark))),
        // The far wall, taken for the ground. It is measured closely, and it is the wrong thing.
        'w' => ("ground", json!([[-1.8, 8., 2.9], [0.8, 8., 2.9], [-0.8, 8., 0.7], [0.4, 8., 0.7]].map(fine_mark))),
        'o' => ("origin", on_box()),
        // On the far wall, 1 m up.
        'p' => ("origin", fine_mark([0., 8., 1.])),
        'x' => ("x_axis", fine_mark(GROUND[1])),
        'r' => ("scale", json!({"from": fine_mark(GROUND[0]), "to": fine_mark(GROUND[1]), "meters": 1})),
        // The top of one small box.
        'b' => ("ground", json!([[-0.4, 1.8, 0.6], [0.3, 1.8, 0.6], [0.3, 2.4, 0.6]].map(twice))),
        _ => ("camera_height", json!(HIGH)),
    };
    // Orders that begin alike share their first jobs.
    let mut known = std::collections::HashMap::<String, Value>::new();
    let mut go = |jobs: &[&str]| {
        let mut last = Value::Null;
        for (n, steps) in jobs.iter().enumerate() {
            let name = jobs[..=n].join("-");
            if let Some(old) = known.get(&name) {
                last = old.clone();
                continue;
            }
            let mut config = json!({"solve": if n == 0 { &solve } else { &last["files"]["camera"] }});
            for step in steps.chars() {
                let (key, value) = ask(step);
                config[key] = value;
            }
            last = job("camera_place", &films.folder.path().join(&name), config);
            assert!(last["files"].is_object(), "{jobs:?}: {last}");
            known.insert(name, last.clone());
        }
        last
    };
    // Every way to share the three steps out over one, two or three jobs, then some with more
    // between, then the ground picked again after the height.
    let orders: [&[&str]; 21] = [
        &["goh"], &["g", "oh"], &["o", "gh"], &["h", "go"], &["go", "h"], &["gh", "o"], &["oh", "g"],
        &["g", "o", "h"], &["g", "h", "o"], &["o", "g", "h"], &["o", "h", "g"], &["h", "g", "o"], &["h", "o", "g"],
        &["g", "o", "p", "h"], &["g", "o", "x", "h"], &["g", "r", "o", "h"], &["g", "ox", "r", "h"],
        &["w", "h", "g"], &["w", "h", "go"], &["g", "h", "g"], &["b", "h", "gh"],
    ];
    let mut wrong = vec![];
    for jobs in orders {
        let name = jobs.join("-");
        let when = |c: char| jobs.iter().rposition(|j| j.contains(c)).unwrap();
        let mut r = go(jobs);
        if when('g') > when('h') {
            // The height was not measured from this ground, and picking it later does not change that.
            let (_, sure, after) = floor_spot(&films, &format!("{name}-early"), &r["files"]["camera"]);
            if sure || !warned(&r, "ive the camera height again") || !warned(&after, "ive the camera height again") {
                wrong.push(format!("{name} early: {r}"));
            }
            r = job("camera_place", &films.folder.path().join(format!("{name}-again")), json!({"solve": r["files"]["camera"], "camera_height": HIGH}));
        }
        let (off, sure, after) = floor_spot(&films, &format!("{name}-end"), &r["files"]["camera"]);
        // Zero is wherever it was put, and the file says how high the camera is over the ground.
        let scene = load(&after["files"]["camera"]);
        let over = scene["camera"][0][2].as_f64().unwrap() - scene["ground_height"].as_f64().unwrap_or(f64::NAN);
        if off.abs() > 0.04 || !sure || after["unsure"] != json!([]) || (over - HIGH).abs() > 1e-6 {
            wrong.push(format!("{name}: {:.1}% off, camera {over} over the ground, {after}", off * 100.));
        }
    }
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

/// Without picked ground there is nothing to measure a camera height from, and the answer says what to pick.
#[test]
fn a_camera_height_without_picked_ground_is_unsure_and_says_what_to_pick() {
    let (films, solve) = fine();
    let place = |name: &str, mut ask: Value, from: &Value| {
        ask["solve"] = from.clone();
        let r = job("camera_place", &films.folder.path().join(name), ask);
        assert!(r["files"].is_object(), "{name}: {r}");
        r
    };
    let unsized_yet = |r: &Value| r["unsure"].as_array().unwrap().contains(&json!("size")) && warned(r, "Pick three or more spots on the ground");
    // Never picked, with zero left alone or put on a box.
    let r = place("bare", json!({"camera_height": HIGH}), &solve);
    assert!(unsized_yet(&r), "{r}");
    let r = place("box", json!({"origin": on_box(), "camera_height": HIGH}), &solve);
    assert!(unsized_yet(&r) && sure(&r) == 0, "{r}");

    // As an older version saved it: the ground was picked, but where it was is not in the file.
    let ground = place("ground", json!({"ground": GROUND.map(fine_mark)}), &solve);
    let zero = place("zero", json!({"origin": on_box()}), &ground["files"]["camera"]);
    let older = |name: &str, r: &Value| {
        let mut v = load(&r["files"]["camera"]);
        assert!(v["ground_height"].is_number() && v["unsure"] == json!([]), "{r}");
        v.as_object_mut().unwrap().remove("ground_height");
        v["checks"].as_array_mut().unwrap().iter_mut().for_each(|c| drop(c.as_object_mut().unwrap().remove("ground_height")));
        let file = films.folder.path().join(name);
        std::fs::write(&file, v.to_string()).unwrap();
        json!(file)
    };
    let r = place("older-height", json!({"camera_height": HIGH}), &older("older-zero.json", &zero));
    assert!(unsized_yet(&r), "{r}");
    let (_, called, after) = floor_spot(&films, "older-height-spot", &r["files"]["camera"]);
    assert!(!called && unsized_yet(&after), "{after}");
    // The height was already in it, so it may have been measured from the box.
    let sized = place("sized", json!({"camera_height": HIGH}), &zero["files"]["camera"]);
    let (_, called, after) = floor_spot(&films, "older-sized-spot", &older("older-sized.json", &sized));
    assert!(!called && unsized_yet(&after), "{after}");
    // Doing what the answer says settles it.
    let r = place("settle", json!({"ground": GROUND.map(fine_mark)}), &after["files"]["camera"]);
    assert!(sure(&r) == 0 && warned(&r, "Give the camera height again"), "{r}");
    let r = place("settled", json!({"camera_height": HIGH}), &r["files"]["camera"]);
    let (off, called, r) = floor_spot(&films, "settled-spot", &r["files"]["camera"]);
    assert!(called && off.abs() < 0.04 && r["unsure"] == json!([]), "{r}");
    // A ruler owes nothing to the ground, so an older scene sized by one is left alone.
    let ruler = place("ruler", json!({"scale": {"from": fine_mark(GROUND[0]), "to": fine_mark(GROUND[1]), "meters": long(sub(GROUND[0], GROUND[1]))}}), &zero["files"]["camera"]);
    let (off, called, r) = floor_spot(&films, "older-ruler-spot", &older("older-ruler.json", &ruler));
    assert!(called && off.abs() < 0.04, "{r}");
}

/// The four checks share one idea of the lens, so where that is wrong they agree on the wrong place.
#[test]
fn small_flaws_of_the_lens_are_part_of_the_doubt() {
    let (mut clean, mut wrong) = (0, 0);
    for (name, grow, off) in [("plain", 0., (0., 0.)), ("longer", 0.007, (0., 0.)), ("shorter", -0.007, (0., 0.)), ("aside", 0., (24., 12.)), ("other-side", 0., (-24., 0.))] {
        let shot = slide(grow, off);
        let films = film(&format!("doubt-{name}"), &shot);
        let s = films.solve("solve", json!({}));
        let r = job("camera_place", &films.folder.path().join("a"), json!({"solve": s["files"]["camera"], "ground": AROUND.map(|p| mark(&shot, 45, p))}));
        assert!(r["picks"].is_array(), "{name}: {r} {s}");
        let scene = load(&r["files"]["camera"]);
        let eye = |i: usize| [0, 1, 2].map(|k| scene["camera"][i][k].as_f64().unwrap());
        // No size is given, so distances are held against how far the camera went.
        let k = 2. / long(sub(eye(FRAMES - 1), eye(0)));
        let mut worst = 0f64;
        for (p, said) in AROUND.iter().zip(r["picks"].as_array().unwrap()) {
            let off = (said["distance"].as_f64().unwrap() * k / long(sub(*p, shot(45).eye)) - 1.).abs() * 100.;
            // A spot that nothing backs was never sure, whatever the lens.
            if !said["distance_doubt_percent"].is_null() {
                worst = worst.max(off);
            }
            println!("   {off:.1}% off, says {} and sure {}", said["distance_doubt_percent"], said["sure"]);
            assert!(said["sure"] == false || off < 5., "{name}: {off:.1}% off, {said}");
        }
        let lens = (55f64.to_radians() / 2.).tan() / (s["lens"]["fov_degrees"].as_f64().unwrap().to_radians() / 2.).tan() - 1.;
        println!("{name}: worst {worst:.1}%, lens {:.1}% off, {}", lens * 100., s["lens"]);
        if worst > 5. {
            wrong += 1;
            assert!(warned(&s, "cropped off center") && warned(&r, "cropped off center"), "{name}: {s}");
        }
        // The lens itself is no surer.
        assert!(lens.abs() < 0.03 || warned(&s, "cropped off center"), "{name}: {s}");
        if name == "plain" {
            clean = sure(&r);
        }
    }
    // Films without the fault are still of use, and the others really have it.
    assert!(clean > 0 && wrong > 0, "{clean} {wrong}");
}
