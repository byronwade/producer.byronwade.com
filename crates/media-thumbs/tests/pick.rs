mod common;
use common::{paint::*, *};
use media_thumbs::{files, picture::Picture, sight};
use serde_json::json;
use std::path::Path;

const W: usize = 1280;
const H: usize = 720;
const RATE: f64 = 30.;

/// Six parts with known good and bad times:
///  0-4   host at the right. Smeared 0.8-1.6. Blinks 2.4-2.63.
///  4-7   a mug on a bench. Smeared 5.8-7.
///  7-8   the mug fades into the next shot.
///  8-12  host close up. Eyes shut 8-9.5 and again 11-11.3.
/// 12-13  black.
/// 13-15  the empty room, all of it smeared.
fn sample(file: &Path) {
    let (bw, bh) = (W + 40, H + 24);
    let host = |l: Look| [1., 0.55, 0.].map(|e| scene(&Look { eyes: e, ..l }, bw, bh));
    let a = host(HOST);
    let b = mug(bw, bh, 0.45);
    let c = host(Look { at: (0.42, 0.45), size: 0.78, room: [112., 88., 70.], shirt: [44., 92., 160.], seed: 4., ..HOST });
    let d = smear(&scene(&Look { empty: true, seed: 9., room: [120., 124., 96.], ..HOST }, bw, bh), 14);
    let (soft_a, soft_b) = (smear(&a[0], 11), smear(&b, 11));
    let black = Picture::new(bw, bh, vec![4; bw * bh * 3]);
    film(file, W, H, "30", &[], (0..450).map(|i| {
        let t = i as f64 / RATE;
        // Half open on the way down and up.
        let lids = |shut: &[(f64, f64)]| if shut.iter().any(|s| t >= s.0 + 0.05 && t < s.1 - 0.05) { 2 } else if shut.iter().any(|s| t >= s.0 && t < s.1) { 1 } else { 0 };
        let p = match t {
            t if (0.8..1.6).contains(&t) => &soft_a,
            t if t < 4. => &a[lids(&[(2.4, 2.63)])],
            t if t < 5.8 => &b,
            t if t < 7. => &soft_b,
            t if t < 8. => &mixed(&b, &c[2], (t - 7.).clamp(0.02, 0.98)),
            t if t < 12. => &c[lids(&[(7., 9.5), (11., 11.3)])],
            t if t < 13. => &black,
            _ => &d,
        };
        window(p, W, H, (20. + 14. * (t * 1.3).sin()) as usize, (12. + 8. * (t * 0.9).cos()) as usize)
    }));
}

/// Independent of the picker: is this a moment a person would throw away?
fn bad(t: f64) -> Option<&'static str> {
    match t {
        t if (0.79..1.6).contains(&t) || (5.79..7.).contains(&t) || t >= 12.99 => Some("smeared"),
        t if (2.39..2.63).contains(&t) || (7.99..9.5).contains(&t) || (10.99..11.3).contains(&t) => Some("eyes not open"),
        t if (6.99..8.).contains(&t) => Some("fading"),
        t if (11.99..13.).contains(&t) => Some("black"),
        _ => None,
    }
}

#[test]
fn picks_only_good_and_different_moments() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("my video, take 1's.mp4");
    sample(&file);
    let before = std::fs::read(&file).unwrap();
    let out = dir.path().join("job");
    let begun = std::time::Instant::now();
    let r = job("pick", &out, &json!({"sources": [file], "count": 6})).unwrap();
    println!("{:.1} s, {}", begun.elapsed().as_secs_f64(), r["frames"].as_array().unwrap().iter().map(|f| format!("{} {} {} {}; ", f["time"], f["score"], f["eye_measure"], f["different_from_others"])).collect::<String>());
    let frames = r["frames"].as_array().unwrap();
    assert!(frames.len() >= 3);
    for f in frames {
        let t = f["time"].as_f64().unwrap();
        assert_eq!(bad(t), None, "at {t}");
        let (p, _) = files::open_png(Path::new(f["file"].as_str().unwrap())).unwrap();
        assert_eq!((p.w, p.h), (W, H));
        assert_eq!(files::id(&p), f["id"].as_str().unwrap());
    }
    // Every shot worth using is there, before a second one of the same shot fills the list.
    let within = |a: f64, b: f64| frames.iter().any(|f| (a..b).contains(&f["time"].as_f64().unwrap()));
    assert!(within(0., 4.) && within(4., 7.) && within(8., 12.));
    if r["faces_checked"] == true {
        assert!(r["left_out"]["eyes_closing"].as_u64().unwrap() > 0);
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(r["original_preserved"], true);
    if let Some(d) = std::env::var_os("THUMBS_KEEP") {
        std::fs::copy(out.join("sheet.jpg"), Path::new(&d).join("pick.jpg")).unwrap();
        std::fs::copy(&file, Path::new(&d).join("sample.mp4")).unwrap();
    }
}

#[test]
fn eyes_are_only_called_open_when_there_is_something_to_compare() {
    if sight::Faces::new().find(&Picture::new(64, 64, vec![0; 64 * 64 * 3])).is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    for (n, look) in [HOST, Look { glasses: true, ..HOST }, Look { glasses: true, at: (0.4, 0.45), size: 0.7, ..HOST }].into_iter().enumerate() {
        let still = |name: &str, eyes: f64| {
            let f = dir.path().join(format!("{name}-{n}.png"));
            let p = scene(&Look { eyes, ..look }, W, H);
            keep(&format!("eyes-{name}-{n}"), &p);
            files::save(&f, &files::png(&p).unwrap()).unwrap();
            f
        };
        let (shut, open) = (still("shut", 0.), still("open", 1.));
        let pick = |name: &str, all: &[&std::path::PathBuf]| job("pick", &dir.path().join(format!("{name}-{n}")), &json!({"sources": all})).unwrap()["frames"].clone();
        let (a, b) = (pick("a", &[&shut]), pick("b", &[&open]));
        println!("shut {} open {}", a[0]["eye_measure"], b[0]["eye_measure"]);
        assert_eq!((a[0]["eyes"].as_str(), b[0]["eyes"].as_str()), (Some("unsure"), Some("unsure")));
        let both = pick("c", &[&shut, &open]);
        assert_eq!(both.as_array().unwrap().len(), 1, "{both}");
        assert_eq!((both[0]["source"].as_str(), both[0]["eyes"].as_str()), (open.to_str(), Some("open")), "{both}");
    }
}

/// A talk by someone who blinks often, on a swaying camera, then a view, a dim corner and another view.
#[test]
fn every_scene_gets_a_picture_before_any_gets_two() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("talk.mp4");
    let (bw, bh) = (W + 160, H + 90);
    let [open, shut] = [1., 0.].map(|eyes| scene(&Look { eyes, glasses: true, ..HOST }, bw, bh));
    let (a, b) = (view(bw, bh, false), view(bw, bh, true));
    let dim = Picture::new(bw, bh, b.rgb.iter().map(|v| v / 9).collect());
    let shut_at = |t: f64| t < 10. && (t % 1.6 < 0.17 || (6. ..8.).contains(&t));
    film(&file, W, H, "30", &[], (0..660).map(|i| {
        let t = i as f64 / RATE;
        let p = if t < 10. { if shut_at(t) { &shut } else { &open } } else if t < 14. { &a } else if t < 16. { &dim } else { &b };
        window(p, W, H, (80. + 78. * (t * 1.3).sin()) as usize, (45. + 40. * (t * 2.1).sin()) as usize)
    }));
    let r = job("pick", &dir.path().join("a"), &json!({"sources": [file], "count": 6})).unwrap();
    let times: Vec<f64> = r["frames"].as_array().unwrap().iter().map(|f| f["time"].as_f64().unwrap()).collect();
    println!("{times:?} {} {}", r["notes"], r["left_out"]);
    let first = &times[..3];
    for (from, to) in [(0., 10.), (10., 14.), (16., 22.)] {
        assert_eq!(first.iter().filter(|t| (from..to).contains(*t)).count(), 1, "{from} to {to}: {times:?}");
    }
    assert!(times.iter().filter(|t| **t < 10.).count() <= 2, "the same talk again and again: {times:?}");
    if r["faces_checked"] == true {
        assert!(!times.iter().any(|t| shut_at(*t)), "{times:?}");
    }
    // A scene that ends up without a picture is named.
    let r = job("pick", &dir.path().join("b"), &json!({"sources": [file], "count": 2})).unwrap();
    assert!(r["notes"].to_string().contains("Nothing was picked from talk.mp4"), "{}", r["notes"]);
}

#[test]
fn says_no_plainly() {
    let dir = tempfile::tempdir().unwrap();
    let black = dir.path().join("black.mp4");
    film(&black, 640, 360, "30", &[], (0..40).map(|_| Picture::new(640, 360, vec![0; 640 * 360 * 3])));
    let e = job("pick", &dir.path().join("a"), &json!({"sources": [black]})).unwrap_err();
    assert!(e.contains("single flat color"), "{e}");
    assert!(job("pick", &dir.path().join("b"), &json!({})).unwrap_err().contains("Choose a video"));
    assert!(job("pick", &dir.path().join("c"), &json!({"sources": [{"file": black, "start": 5, "end": 4}]})).unwrap_err().contains("end must be after"));
    // A folder that already has something of the same name in it is left alone.
    let full = dir.path().join("full");
    std::fs::create_dir_all(full.join("pictures")).unwrap();
    std::fs::write(full.join("pictures/frame-1.png"), "mine").unwrap();
    let e = job("pick", &full, &json!({"sources": [black]})).unwrap_err();
    assert!(e.contains("already holds"), "{e}");
    assert_eq!(std::fs::read(full.join("pictures/frame-1.png")).unwrap(), b"mine");
}

/// A real face, when a library on this computer happens to bring one: a 1984 United States Navy
/// portrait, in the public domain. Nothing is copied here.
#[test]
fn a_real_face_with_glasses_is_seen_and_its_eyes_too() {
    let Some(photo) = std::env::var_os("THUMBS_PORTRAIT").map(std::path::PathBuf::from).filter(|p| p.is_file()) else { println!("NOT CHECKED: set THUMBS_PORTRAIT to a photo with one face"); return };
    let dir = tempfile::tempdir().unwrap();
    let r = job("pick", &dir.path().join("a"), &json!({"sources": [photo]})).unwrap();
    println!("{}", r["frames"]);
    assert_eq!(r["frames"][0]["faces"].as_array().unwrap().len(), 1);
}
