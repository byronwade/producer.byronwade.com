mod common;
use common::film;
use media_thumbs::{files, footage, picture::Picture};
use std::{path::Path, process::Command};

/// Red top left, green top right, blue bottom left, gray bottom right.
fn corners(w: usize, h: usize) -> Picture {
    let c = |x: usize, y: usize| match (x * 2 < w, y * 2 < h) { (true, true) => [200, 30, 30], (false, true) => [30, 170, 40], (true, false) => [40, 50, 200], _ => [128; 3] };
    Picture::new(w, h, (0..w * h).flat_map(|i| c(i % w, i / w)).collect())
}
fn ffmpeg(args: &[&str]) {
    let o = Command::new("ffmpeg").args(["-v", "error", "-threads", "2"]).args(args).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
fn close(a: [u8; 3], b: [u8; 3], by: u8) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= by)
}
fn quarters(p: &Picture) -> [[u8; 3]; 4] {
    [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| p.at(p.w * x / 4, p.h * y / 4))
}

#[test]
fn footage_is_seen_as_a_player_shows_it() {
    let t = tempfile::tempdir().unwrap();
    let at = |n: &str| t.path().join(n);
    let s = |p: &Path| p.to_str().unwrap().to_string();
    let flat = at("flat.mp4");
    film(&flat, 640, 360, "25", &[], (0..10).map(|_| corners(640, 360)));
    let want = quarters(&corners(640, 360));

    let p = footage::open(&flat).unwrap().still(0.2).unwrap();
    assert_eq!((p.w, p.h), (640, 360));
    assert!(quarters(&p).iter().zip(want).all(|(a, b)| close(*a, b, 6)), "{:?}", quarters(&p));

    // A phone held upright.
    let turned = at("turned.mp4");
    ffmpeg(&["-display_rotation", "90", "-i", &s(&flat), "-c", "copy", &s(&turned)]);
    let p = footage::open(&turned).unwrap().still(0.2).unwrap();
    assert_eq!((p.w, p.h), (360, 640));
    let q = quarters(&p);
    assert!([want[1], want[3], want[0], want[2]].iter().zip(q).all(|(a, b)| close(*a, b, 6)), "{q:?}");

    // Wide pixels, as on old tapes.
    let tape = at("tape.mp4");
    ffmpeg(&["-i", &s(&flat), "-vf", "scale=320:360,setsar=2", "-c:v", "libx264", "-crf", "12", &s(&tape)]);
    let p = footage::open(&tape).unwrap().still(0.2).unwrap();
    assert!((p.w as f64 / p.h as f64 - 640. / 360.).abs() < 0.02, "{}x{}", p.w, p.h);

    // HDR: plain gray and color must come out neither washed out nor crushed.
    let hdr = at("hdr.mp4");
    ffmpeg(&["-i", &s(&flat), "-vf", "zscale=tin=709:min=709:pin=709:rin=tv:t=smpte2084:m=2020_ncl:p=2020:npl=203,format=yuv420p10le", "-c:v", "libx265", "-crf", "12", "-x265-params", "log-level=error:pools=2",
        "-color_primaries", "bt2020", "-color_trc", "smpte2084", "-colorspace", "bt2020nc", &s(&hdr)]);
    let f = footage::open(&hdr).unwrap();
    assert!(f.hdr);
    let q = quarters(&f.still(0.2).unwrap());
    println!("HDR comes out as {q:?} from {want:?}");
    assert!(q[0][0] > q[0][1] + 60 && q[1][1] > q[1][0] + 60 && q[2][2] > q[2][0] + 60, "{q:?}");
    assert!(close(q[3], want[3], 10) && q.iter().zip(want).all(|(a, b)| close(*a, b, 24)), "{q:?}");
}

#[test]
fn a_broken_or_missing_moment_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("short.mp4");
    film(&f, 320, 180, "25", &[], (0..10).map(|_| corners(320, 180)));
    assert!(footage::open(&f).unwrap().still(99.).is_err());
    let text = t.path().join("notes.mp4");
    std::fs::write(&text, "not a film").unwrap();
    assert!(footage::open(&text).is_err());
}

/// What a camera adds to a JPEG to say how it was held.
fn tagged(jpeg: &[u8], way: u8) -> Vec<u8> {
    let exif = [&b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0"[..], &[way], &[0, 0, 0, 0, 0, 0]].concat();
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, 0xE1, 0, exif.len() as u8 + 2]);
    out.extend(&exif);
    out.extend(&jpeg[2..]);
    out
}

#[test]
fn photos_are_upright_and_in_shape_however_the_phone_was_held() {
    let t = tempfile::tempdir().unwrap();
    let plain = files::jpeg(&corners(640, 360), 2_000_000).unwrap().0;
    let [a, b, c, d] = quarters(&corners(640, 360));
    // Top left, top right, bottom left and bottom right as they should look, from the EXIF standard.
    for (way, want) in [(1, [a, b, c, d]), (2, [b, a, d, c]), (3, [d, c, b, a]), (4, [c, d, a, b]), (5, [a, c, b, d]), (6, [c, a, d, b]), (7, [d, b, c, a]), (8, [b, d, a, c])] {
        let f = t.path().join(format!("{way}.jpg"));
        std::fs::write(&f, tagged(&plain, way)).unwrap();
        let p = footage::open(&f).unwrap().still(0.).unwrap();
        assert_eq!((p.w, p.h), if way < 5 { (640, 360) } else { (360, 640) }, "held way {way}");
        assert!(quarters(&p).iter().zip(want).all(|(a, b)| close(*a, b, 6)), "held way {way}: {:?}", quarters(&p));
    }
}

#[test]
fn hidden_color_in_a_see_through_picture_stays_hidden() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("logo.png");
    let (w, h) = (400, 300);
    let inside = |i: usize| ((i % w) as f64 - 200.).hypot((i / w) as f64 - 150.) < 90.;
    let p = Picture::new(w, h, (0..w * h).flat_map(|i| if inside(i) { [30, 60, 160] } else { [255, 0, 255] }).collect());
    files::save(&f, &files::png_cut(&p, &(0..w * h).map(|i| inside(i) as u8 * 255).collect::<Vec<_>>()).unwrap()).unwrap();
    for size in [(400, 300), (133, 100)] {
        let mut got = None;
        footage::open(&f).unwrap().frames(0., 0., footage::Which::All, size, |_, p| { got = Some(p); true }).unwrap();
        let p = got.unwrap();
        assert!(close(p.at(size.0 / 2, size.1 / 2), [30, 60, 160], 2) && close(p.at(3, 3), [255; 3], 0));
        assert!(p.rgb.chunks_exact(3).all(|c| c[0] <= c[1].saturating_add(3)), "magenta shows at {size:?}");
    }
}

#[test]
fn damage_is_noticed_and_never_handed_on() {
    let t = tempfile::tempdir().unwrap();
    let at = |n: &str| t.path().join(n);
    let photo = common::paint::view(1280, 720, true);
    let whole = files::jpeg(&photo, 2_000_000).unwrap().0;
    std::fs::write(at("cut.jpg"), &whole[..whole.len() * 2 / 5]).unwrap();
    std::fs::write(at("whole.jpg"), &whole).unwrap();
    let ask = |file: &Path, out: &str| common::job("design", &at(out), &serde_json::json!({"title": "Hi", "pictures": [file]}));
    let e = ask(&at("cut.jpg"), "a").unwrap_err();
    assert!(e.contains("damaged"), "{e}");
    assert_eq!(ask(&at("whole.jpg"), "b").unwrap()["status"], "needs_approval");
    let r = common::job("pick", &at("c"), &serde_json::json!({"sources": [at("cut.jpg"), at("whole.jpg")]})).unwrap();
    assert_eq!(r["frames"].as_array().unwrap().len(), 1);
    assert_eq!(r["left_out"]["damaged"], 1);
    assert!(r["notes"].to_string().contains("damaged"));

    // A film with a bad patch: what is handed on is what the undamaged film shows.
    let film_at = at("film.mp4");
    film(&film_at, 640, 360, "30", &["-g", "30", "-bf", "2"], (0..240).map(|i| common::window(&photo, 640, 360, i * 2, 100 + i / 2)));
    let mut bytes = std::fs::read(&film_at).unwrap();
    let n = bytes.len() * 2 / 5;
    bytes[n..n + 6000].iter_mut().for_each(|b| *b = b.wrapping_mul(7).wrapping_add(13));
    std::fs::write(at("hurt.mp4"), bytes).unwrap();
    let read = |f: &str| { let mut all = std::collections::BTreeMap::new(); footage::open(&at(f)).unwrap().frames(0., 9., footage::Which::All, (160, 90), |t, p| { all.insert((t * 30.).round() as i64, p); true }).unwrap(); all };
    let (good, hurt) = (read("film.mp4"), read("hurt.mp4"));
    let worst = hurt.iter().map(|(t, p)| p.rgb.iter().zip(&good[t].rgb).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / p.rgb.len() as f64).fold(0., f64::max);
    println!("damaged film: {} of {} frames handed on, the worst {worst:.2} of 255 off", hurt.len(), good.len());
    assert_eq!(good.len(), 240);
    assert!(hurt.len() > 60 && hurt.len() < 235 && worst < 1.);
    assert!(hurt.keys().any(|t| *t > 200), "good frames after the damage are used again");
}
