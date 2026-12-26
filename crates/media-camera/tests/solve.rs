mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

const SIZE: (usize, usize) = (1280, 720);

/// A hand-held walk past the scene: forward, sideways and a little shake.
fn walk(i: usize, frames: usize) -> View {
    let k = i as f64 / (frames - 1) as f64;
    let t = i as f64 / 30.;
    let shake = |a: f64, b: f64| 0.012 * (t * a).sin() + 0.008 * (t * b).cos();
    let eye = [-2.4 + 4.4 * k + shake(7., 13.), -4.5 + 1.6 * k + shake(5., 11.), 1.6 + 0.25 * (k * 3.).sin() + shake(9., 15.)];
    let look = [-0.4 + 0.9 * k + shake(8., 3.) * 3., 3. + shake(4., 9.), 0.7 + shake(6., 12.) * 3.];
    View { roll: 0.02 * (t * 2.).sin(), ..View::new(eye, look, 58.) }
}

/// Open spots on the floor: the zero, one along x, two more. Only the distance from
/// zero to the second is told to the job, as a person with a tape measure would.
const SPOTS: [V; 4] = [[-1.2, 1.2, 0.], [0.9, 1.4, 0.], [0.1, 0.4, 0.], [1.9, 3.2, 0.]];
/// The same, but where boxes meet the floor, which is what people like to click.
const CORNERS: [V; 4] = [[-1.4, 3., 0.], [1., 4., 0.], [0.3, 1.8, 0.], [3., 2., 0.]];

struct Drift {
    middle: f64,
    p95: f64,
    most: f64,
    slide: f64,
}
type Film<'a> = &'a dyn Fn(usize) -> (View, Vec<Block>);

/// Pick known spots as a person would, then measure where a virtual cube lands
/// compared with where the real one would be. No other use is made of the truth.
fn measure(folder: &Path, solve: &Value, film: Film, size: (usize, usize), spots: &[V; 4]) -> (Drift, Value, Value) {
    let frames = solve["frames"].as_u64().unwrap() as usize;
    let first = load(&solve["files"]["camera"])["first_frame"].as_u64().unwrap() as usize;
    let pick = |p: V| {
        // The picture nearest the middle where the spot stays in plain view for a while.
        let clear = |i: usize| (i.saturating_sub(14)..=(i + 14).min(frames - 1)).step_by(2).all(|i| film(i).0.clear(p, &film(i).1, size));
        let i = (0..frames).filter(|i| clear(*i)).min_by_key(|i| i.abs_diff(frames / 2)).unwrap();
        let q = film(i).0.see(p, size.0, size.1).unwrap();
        json!({"frame": first + i, "x": q.0, "y": q.1})
    };
    let picks = spots.map(pick);
    let placed = job("camera_place", folder, json!({"solve": solve["files"]["camera"], "ground": picks, "origin": picks[0], "x_axis": picks[1],
        "scale": {"from": picks[0], "to": picks[1], "meters": long(sub(spots[1], spots[0]))}, "preview": folder.ends_with("place")}));
    assert!(placed["error"].is_null(), "{placed}");
    let scene = load(&placed["files"]["camera"]);
    (drift(&scene, film, size, spots), placed, scene)
}
fn drift(scene: &Value, film: Film, size: (usize, usize), spots: &[V; 4]) -> Drift {
    let x = unit(sub(spots[1], spots[0]));
    let y = cross([0., 0., 1.], x);
    let (mut all, mut slide) = (vec![], vec![]);
    let frames = scene["camera"].as_array().unwrap().len();
    // A half-meter cube on the floor near the zero.
    for corner in 0..8 {
        let c = [0.6 + (corner & 1) as f64 * 0.5, 0.3 + (corner >> 1 & 1) as f64 * 0.5, (corner >> 2) as f64 * 0.5];
        let real = add(add(add(spots[0], x, c[0]), y, c[1]), [0., 0., 1.], c[2]);
        let mut first = None;
        for i in 0..frames {
            let Some(want) = film(i).0.see(real, size.0, size.1) else { continue };
            if want.0 < 0. || want.1 < 0. || want.0 > size.0 as f64 || want.1 > size.1 as f64 {
                continue;
            }
            let got = seen_by(scene, i, c);
            let e = (got.0 - want.0, got.1 - want.1);
            let from = *first.get_or_insert(e);
            all.push(e.0.hypot(e.1));
            slide.push((e.0 - from.0).hypot(e.1 - from.1));
        }
    }
    assert!(all.len() > frames * 3);
    Drift { middle: at(&mut all, 0.5), p95: at(&mut all, 0.95), most: at(&mut all, 1.), slide: at(&mut slide, 1.) }
}
fn show(name: &str, s: &Value, d: &Drift) {
    println!("{name}: lens {} (doubt {}%) rms {} px, marks {}, cube off by {:.2} median {:.2} p95 {:.2} max, slides {:.2} px, {} | {}",
        s["lens"]["fov_degrees"], s["lens"]["doubt_percent"], s["error"]["rms_pixels"], s["marks"], d.middle, d.p95, d.most, d.slide, s["seconds"], s["warnings"]);
}

#[test]
fn a_walk_is_solved_and_a_cube_stays_put() {
    let truth = |i| walk(i, 120);
    let shot = |i| (truth(i), room());
    let set = set("walk", SIZE, 120, shot);
    let before = std::fs::read(&set.file).unwrap();
    let s = set.solve("solve", json!({}));
    assert!(s["error"]["rms_pixels"].is_number(), "{s}");
    let (d, placed, scene) = measure(&set.folder.path().join("place"), &s, &shot, SIZE, &SPOTS);
    show("walk", &s, &d);
    println!("{}", placed["picks"]);
    let (c, ..) = measure(&set.folder.path().join("place-corners"), &s, &shot, SIZE, &CORNERS);
    show("walk, picked on box corners", &s, &c);
    assert!(c.most < 5. && c.slide < 2.);
    assert!(s["error"]["rms_pixels"].as_f64().unwrap() < 0.6);
    assert!((s["lens"]["fov_degrees"].as_f64().unwrap() - 58.).abs() < 0.6);
    assert!(d.most < 2.5 && d.slide < 1.5 && d.middle < 1.5);
    // The preview has its cube where the camera file says it should be.
    let shown = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(placed["files"]["preview"].as_str().unwrap())
        .args(["-vf", "select=eq(n\\,60)", "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout;
    let orange: Vec<(f64, f64)> = (0..960 * 540).filter(|i| shown[i * 3] as i32 - shown[i * 3 + 2] as i32 > 90).map(|i| ((i % 960) as f64, (i / 960) as f64)).collect();
    // Its side is 8% of the usual distance from the first camera to a point.
    let eye0 = [0, 1, 2].map(|k| scene["camera"][0][k].as_f64().unwrap());
    let mut far: Vec<f64> = scene["points"].as_array().unwrap().iter().map(|p| long(sub([0, 1, 2].map(|k| p[k].as_f64().unwrap()), eye0))).collect();
    let side = at(&mut far, 0.5) * 0.08;
    let corners: Vec<_> = (0..8).map(|i| {
        let q = seen_by(&scene, 60, [((i & 1) as f64 - 0.5) * side, ((i >> 1 & 1) as f64 - 0.5) * side, (i >> 2) as f64 * side]);
        (q.0 * 0.75, q.1 * 0.75)
    }).collect();
    let edges = |l: &[(f64, f64)]| l.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |e, p| [e[0].min(p.0), e[1].min(p.1), e[2].max(p.0), e[3].max(p.1)]);
    let (drawn, want) = (edges(&orange), edges(&corners));
    println!("preview: cube drawn at {drawn:.1?}, should be {want:.1?}");
    assert!(orange.len() > 200 && drawn.iter().zip(want).all(|(a, b)| (a - b).abs() < 3.));

    // Size and height, which pixels alone would hide.
    let eye = truth(0).eye;
    let got: Vec<f64> = (0..3).map(|k| scene["camera"][0][k].as_f64().unwrap()).collect();
    assert!((got[2] - eye[2]).abs() < 0.03, "{got:?} {eye:?}");
    let far = long(sub(eye, SPOTS[0]));
    assert!((long([got[0], got[1], got[2]]) / far - 1.).abs() < 0.01);
    assert_eq!(std::fs::read(&set.file).unwrap(), before);

    // A known lens, given either way, is kept exactly.
    let k = set.solve("known", json!({"focal_mm": 18. / 29f64.to_radians().tan(), "start": 1., "end": 3.}));
    assert_eq!((k["lens"]["fov_degrees"].as_f64(), k["frames"].as_u64(), k["lens"]["by"].as_str()), (Some(58.), Some(60), Some("person")));
    let (d, ..) = measure(&set.folder.path().join("place-known"), &k, &|i| shot(i + 30), SIZE, &SPOTS);
    show("known lens, part", &k, &d);
    assert!(d.most < 2.5);
}

const HALF: (usize, usize) = (960, 540);

/// Something large that wanders about on its own.
fn van(i: usize) -> Block {
    let t = i as f64 / 30.;
    let (x, y) = (-1.9 + 0.75 * t, 0.2 + 0.35 * (t * 1.7).sin());
    Block { low: [x, y, 0.1 + 0.05 * (t * 5.).sin()], high: [x + 1.7, y + 0.6, 1.75 + 0.05 * (t * 5.).sin()], look: 9 }
}

#[test]
fn a_large_moving_subject_does_not_bend_the_path() {
    let truth = |i| walk(i, 100);
    let shot = |i| (truth(i), [room(), vec![van(i)]].concat());
    let set = set("van", HALF, 100, shot);
    let s = set.solve("solve", json!({}));
    assert!(s["error"]["rms_pixels"].is_number(), "{s}");
    // Not one kept point may be riding on the van for long.
    let scene = load(&s["files"]["camera"]);
    let riding = scene["points"].as_array().unwrap().iter().filter(|p| {
        let n = |k: usize| p[k].as_f64().unwrap();
        let (a, b) = (n(4) as usize, (n(5) as usize).min(99));
        b - a > 15 && (a..=b).step_by(5).all(|i| {
            let q = seen_by(&scene, i, [n(0), n(1), n(2)]);
            let v = van(i);
            let c: Vec<_> = (0..8).filter_map(|k| truth(i).see([[v.low[0], v.high[0]][k & 1], [v.low[1], v.high[1]][k >> 1 & 1], [v.low[2], v.high[2]][k >> 2]], HALF.0, HALF.1)).collect();
            let range = |f: fn(&(f64, f64)) -> f64| c.iter().map(f).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
            let (x, y) = (range(|c| c.0), range(|c| c.1));
            q.0 > x.0 + 15. && q.0 < x.1 - 15. && q.1 > y.0 + 15. && q.1 < y.1 - 15.
        })
    }).count();
    let (d, ..) = measure(&set.folder.path().join("place"), &s, &shot, HALF, &SPOTS);
    show("van", &s, &d);
    let kept = scene["points"].as_array().unwrap().len();
    println!("points riding on the van: {riding} of {kept}");
    assert!(d.most < 3. && riding == 0);
    assert!(s["marks"]["refused"].as_u64().unwrap() > 20);

    // The same area can be left out by hand.
    let s = set.solve("ignored", json!({"ignore": [{"x": 0, "y": 0, "w": 480, "h": 540, "end": 1.5}]}));
    assert!(s["error"]["rms_pixels"].is_number(), "{s}");
}

#[test]
fn a_moving_camera_over_a_flat_floor_is_not_called_a_pan() {
    let truth = |i: usize| {
        let k = i as f64 / 89.;
        View::new([-1.5 + 3. * k, -2.5 + 0.4 * k, 1.7], [-0.3 + 1.5 * k, 2., 0.], 58.)
    };
    let shot = |i| (truth(i), floor());
    let set = set("floor", HALF, 90, shot);
    for (name, lens) in [("known", json!({"fov_degrees": 58})), ("unknown", json!({}))] {
        let s = set.solve(name, lens);
        assert!(s["error"]["rms_pixels"].is_number(), "{s}");
        let (d, ..) = measure(&set.folder.path().join(format!("place-{name}")), &s, &shot, HALF, &SPOTS);
        show(&format!("flat floor, {name} lens"), &s, &d);
        assert!(d.most < 4.);
    }
}

#[test]
fn an_upright_phone_shot_is_solved() {
    let size = (540, 960);
    let truth = |i: usize| {
        let k = i as f64 / 79.;
        View::new([-1.6 + 2.6 * k, -4.2 + 0.8 * k, 1.5 + 0.2 * k], [0.4 + 0.2 * k, 3., 0.5], 40.)
    };
    let shot = |i| (truth(i), room());
    let set = set("phone", size, 80, shot);
    let s = set.solve("solve", json!({}));
    assert!(s["error"]["rms_pixels"].is_number(), "{s}");
    let (d, ..) = measure(&set.folder.path().join("place"), &s, &shot, size, &[[-0.6, 0.6, 0.], [0.7, 1.2, 0.], [0.2, 0.2, 0.], [0.7, 2.8, 0.]]);
    show("upright", &s, &d);
    assert!(d.most < 3. && (s["lens"]["fov_degrees"].as_f64().unwrap() - 40.).abs() < 1.);
}

fn refused(s: &Value, word: &str) {
    println!("{word}: {}", s["error"]);
    assert!(s["error"].as_str().is_some_and(|e| e.contains(word)), "{s}");
}

#[test]
fn shots_without_depth_are_refused_and_say_why() {
    let eye = [-1., -3., 1.6];
    let pan = |i: usize| View::new(eye, add(eye, [(i as f64 * 0.008 - 0.3).sin(), (i as f64 * 0.008 - 0.3).cos(), -0.12 + 0.0007 * i as f64], 1.), 58.);
    let s = set("pan", HALF, 80, |i| (pan(i), room()));
    refused(&s.solve("a", json!({})), "tripod");
    refused(&s.solve("b", json!({"fov_degrees": 58})), "tripod");
    let s = set("pan-van", HALF, 80, |i| (pan(i), [room(), vec![van(i)]].concat()));
    refused(&s.solve("a", json!({})), "tripod");
    let still = View::new(eye, [0., 3., 0.8], 58.);
    let s = set("still-van", HALF, 60, |i| (still, [room(), vec![van(i)]].concat()));
    refused(&s.solve("a", json!({})), "stands still");
    let zoom = |i: usize| View { fov: 60. - i as f64 * 0.4, ..still };
    let s = set("zoom", HALF, 60, |i| (zoom(i), room()));
    refused(&s.solve("a", json!({})), "zooms");
    let blank = |i: usize| View::new([i as f64 * 0.03, -3., 40.], [i as f64 * 0.03, 200., 60.], 58.);
    let s = set("blank", HALF, 40, |i| (blank(i), room()));
    refused(&s.solve("a", json!({})), "too little detail");
}

#[test]
fn a_cut_is_named_and_each_side_can_be_solved() {
    let truth = |i: usize| if i < 60 { walk(i, 120) } else { walk(139 - i, 140) };
    let turned = |i: usize| View { eye: [4. - i as f64 * 0.03, 0., 2.], look: [-2., 3. , 0.5], ..truth(0) };
    let shot = |i: usize| if i < 60 { truth(i) } else { turned(i) };
    let s = set("cut", HALF, 120, |i| (shot(i), room()));
    refused(&s.solve("a", json!({})), "at 2 s");
    for (name, part) in [("b", json!({"end": 2.})), ("c", json!({"start": 2.}))] {
        let r = s.solve(name, part);
        assert_eq!(r["frames"], 60, "{r}");
    }
}

#[test]
fn a_bent_lens_is_pointed_out() {
    let truth = |i| walk(i, 100);
    let bent = |i| (View { bend: -0.08, ..truth(i) }, room());
    let s = set("bent", HALF, 100, bent);
    let r = s.solve("a", json!({}));
    assert!(r["error"]["rms_pixels"].is_number(), "{r}");
    let (d, ..) = measure(&s.folder.path().join("place"), &r, &bent, HALF, &SPOTS);
    show("bent lens", &r, &d);
    assert!(r["warnings"].to_string().contains("bend"));

    // The corrected copy is a plain lens again, and the picks are made on it.
    let f = s.solve("b", json!({"flatten": true}));
    assert!(f["files"]["video"].is_string(), "{f}");
    let before = d.most;
    let (d, ..) = measure(&s.folder.path().join("place-flat"), &f, &|i| (truth(i), room()), HALF, &SPOTS);
    show("bent lens, corrected", &f, &d);
    assert!(d.most < 4. && d.most < before / 2.);
}

#[test]
fn bad_requests_get_plain_answers() {
    let truth = |i| walk(i, 120);
    let s = set("walk", SIZE, 120, |i| (truth(i), room()));
    refused(&s.solve("a", json!({"start": 1., "end": 1.1})), "longer part");
    refused(&s.solve("b", json!({"focal_mm": 35, "fov_degrees": 60})), "not both");
    refused(&s.solve("c", json!({"sensor_mm": 24})), "focal length");
    refused(&s.solve("d", json!({"quality": "best"})), "quality");
    refused(&s.solve("e", json!({"ignore": [{"x": 3}]})), "ignored area");
    refused(&job("camera_solve", &s.folder.path().join("f"), json!({"file": "nowhere.mp4"})), "path");
    let text = s.folder.path().join("camera.json");
    std::fs::write(&text, "{}").unwrap();
    refused(&job("camera_place", &s.folder.path().join("g"), json!({"solve": text, "camera_height": 2})), "not a camera solve");

    let r = s.solve("solve", json!({"quality": "fast", "end": 2}));
    let place = |name: &str, mut v: Value| {
        v["solve"] = r["files"]["camera"].clone();
        job("camera_place", &s.folder.path().join(name), v)
    };
    let pick = |p: V| {
        let q = truth(20).see(p, SIZE.0, SIZE.1).unwrap();
        json!({"time": 20. / 30., "x": q.0, "y": q.1})
    };
    refused(&place("h", json!({})), "Pick at least one");
    refused(&place("i", json!({"ground": [pick(SPOTS[0]), pick(SPOTS[1])]})), "three or more");
    let line = [0., 0.5, 1.].map(|k| pick([-0.5 + k, 1.2, 0.]));
    refused(&place("j", json!({"ground": line})), "one line");
    refused(&place("k", json!({"scale": {"from": pick(SPOTS[0]), "to": pick(SPOTS[0]), "meters": 1}})), "same spot");
    refused(&place("l", json!({"origin": {"time": 9., "x": 5, "y": 5}})), "outside the solved part");
    let ok = place("m", json!({"camera_height": 1.8}));
    assert!((ok["first_camera"][2].as_f64().unwrap() - 1.8).abs() < 1e-3, "{ok}");
    // Placing again builds on what was placed before.
    let again = job("camera_place", &s.folder.path().join("n"), json!({"solve": ok["files"]["camera"], "origin": pick(SPOTS[2])}));
    assert_eq!((again["placement"]["scale"].as_str(), again["placement"]["origin"].as_str()), (Some("camera height"), Some("picked")), "{again}");
    // A spot marked by hand in two pictures works too.
    let q = truth(55).see(SPOTS[2], SIZE.0, SIZE.1).unwrap();
    let mut two = pick(SPOTS[2]);
    two["also"] = json!({"frame": 55, "x": q.0, "y": q.1});
    let hand = place("o", json!({"origin": two}));
    assert_eq!(hand["picks"][0]["by"], "two pictures", "{hand}");
    let reuse = place("o", json!({"camera_height": 1.8}));
    refused(&reuse, "already holds a result");
}

/// The top corner of a box has nothing but a far wall around it, and one picture is not enough.
#[test]
fn raised_corners_need_two_pictures_and_say_so() {
    let truth = |i| walk(i, 120);
    let shot = |i| (truth(i), room());
    let set = set("walk", SIZE, 120, shot);
    let s = set.solve("solve", json!({}));
    let tops: [V; 2] = [[-1.4, 3., 1.3], [2.5, 4., 2.2]];
    // Whole pixels, as a mouse gives.
    let pick = |p: V, i: usize| truth(i).see(p, SIZE.0, SIZE.1).map(|q| json!({"frame": i, "x": q.0.round(), "y": q.1.round()})).unwrap();
    let floor = SPOTS.map(|p| pick(p, 60));
    let place = |name: &str, two: bool| {
        let ends = tops.map(|p| {
            let mut v = pick(p, 30);
            if two {
                v["also"] = pick(p, 90);
            }
            v
        });
        job("camera_place", &set.folder.path().join(name), json!({"solve": s["files"]["camera"], "ground": floor, "origin": floor[0], "x_axis": floor[1],
            "scale": {"from": ends[0], "to": ends[1], "meters": long(sub(tops[1], tops[0]))}}))
    };
    let off = |placed: &Value| drift(&load(&placed["files"]["camera"]), &shot, SIZE, &SPOTS);
    let warned = |placed: &Value| placed["warnings"].to_string().contains("may be far off: scale");
    let (one, two) = (place("one", false), place("two", true));
    show("raised corners, one picture", &s, &off(&one));
    show("raised corners, two pictures", &s, &off(&two));
    assert!(warned(&one) && !warned(&two), "{one} {two}");
    let d = off(&two);
    assert!(d.most < 2.5 && d.slide < 1.5);
}

#[test]
fn other_settings_do_what_they_say() {
    let truth = |i| walk(i, 120);
    let set = set("walk", SIZE, 120, |i| (truth(i), room()));
    let fov = |s: &Value| s["lens"]["fov_degrees"].as_f64().unwrap_or_else(|| panic!("{s}"));
    let fast = set.solve("fast", json!({"quality": "fast"}));
    let fine = set.solve("fine", json!({"quality": "fine", "points": 1000, "preview": true}));
    // A wrong lens is put right when asked to.
    let refined = set.solve("refined", json!({"fov_degrees": 52, "refine_lens": true}));
    println!("fast {} fine {} refined {}", fov(&fast), fov(&fine), fov(&refined));
    assert!([&fast, &fine, &refined].iter().all(|s| (fov(s) - 58.).abs() < 0.6));
    assert!(fine["points"].as_u64() > fast["points"].as_u64() && Path::new(fine["files"]["preview"].as_str().unwrap()).exists());
    let brief = set.solve("brief", json!({"start": 1, "end": 1.3}));
    assert!(brief["warnings"].to_string().contains("moves little") && brief["lens"]["bend_percent"] == 0., "{brief}");
    // A tracked point can be the zero.
    let placed = job("camera_place", &set.folder.path().join("point"), json!({"solve": fast["files"]["camera"], "origin": {"point": 5}}));
    let p = &load(&placed["files"]["camera"])["points"][5];
    assert!((0..3).all(|k| p[k].as_f64().unwrap().abs() < 1e-3), "{p}");
}
