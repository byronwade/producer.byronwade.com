mod common;
use common::{paint::{self, Look, HOST}, *};
use media_thumbs::{files, formats, layers, people, picture::{Area, Picture}};
use serde_json::{json, Value};
use std::{path::Path, process::Command};

const WIDE: Look = Look { at: (0.36, 0.40), size: 0.34, room: [150., 160., 150.], shirt: [40., 60., 120.], smile: 1., ..HOST };

fn picture(folder: &Path, name: &str, p: &Picture) -> String {
    let f = folder.join(name);
    files::save(&f, &files::png(p).unwrap()).unwrap();
    f.to_str().unwrap().into()
}
/// The painted presenter's true shape: what changes when they leave the room.
fn cutout(folder: &Path, name: &str, l: Look, p: &Picture) -> String {
    let empty = paint::scene(&Look { empty: true, ..l }, p.w, p.h);
    let mut on: Vec<u8> = p.rgb.chunks_exact(3).zip(empty.rgb.chunks_exact(3)).map(|(a, b)| if (0..3).map(|i| a[i].abs_diff(b[i]) as u32).sum::<u32>() > 12 { 255 } else { 0 }).collect();
    // A shirt can match the room at a pixel here and there.
    for y in 0..p.h {
        let row = &mut on[y * p.w..(y + 1) * p.w];
        if let (Some(a), Some(b)) = (row.iter().position(|v| *v > 0), row.iter().rposition(|v| *v > 0)) { row[a..=b].fill(255) }
    }
    let f = folder.join(name);
    files::save(&f, &files::png_cut(p, &on).unwrap()).unwrap();
    f.to_str().unwrap().into()
}
fn yes(id: &str) -> Value {
    json!({"picture": id, "answer": "approved", "names": ["Painted presenter"], "approved_by": "Channel owner"})
}
fn open(f: &Value) -> Picture {
    files::open_png(Path::new(f.as_str().unwrap())).unwrap().0
}
/// Another program's reading of a file, at any size.
fn seen_by_ffmpeg(file: &Value, w: usize, h: usize) -> Picture {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i", file.as_str().unwrap(), "-vf", &format!("scale={w}:{h}:flags=area,format=rgb24"), "-f", "rawvideo", "-"]).output().unwrap();
    assert_eq!(out.stdout.len(), w * h * 3, "{}", String::from_utf8_lossy(&out.stderr));
    Picture::new(w, h, out.stdout)
}
fn light(p: &Picture, i: usize) -> f64 {
    let f = |v: u8| { let v = v as f64 / 255.; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
    0.2126 * f(p.rgb[i * 3]) + 0.7152 * f(p.rgb[i * 3 + 1]) + 0.0722 * f(p.rgb[i * 3 + 2])
}
fn differs(a: &Picture, b: &Picture, i: usize) -> u32 {
    (0..3).map(|k| a.rgb[i * 3 + k].abs_diff(b.rgb[i * 3 + k]) as u32).max().unwrap()
}
fn edit(design: &Value, folder: &Path, change: impl Fn(&mut Value)) -> (Value, String) {
    let mut v: Value = serde_json::from_slice(&std::fs::read(design.as_str().unwrap()).unwrap()).unwrap();
    change(&mut v);
    (v, folder.to_str().unwrap().into())
}
/// Whenever the full promise is not made, a reason is given, and never otherwise. Gives back the first design's reason.
fn reason(r: &Value) -> String {
    let designs = r["designs"].as_array().unwrap();
    for d in designs.iter().chain([r]) {
        let full = d["promise"].to_string().contains("No face was changed");
        assert!(if full { d["promise_limit"].is_null() } else { d["promise_limit"].as_str().is_some_and(|w| w.len() > 20 && w.ends_with('.')) }, "{} without a fitting reason: {}", d["promise"], d["promise_limit"]);
    }
    designs[0]["promise_limit"].as_str().unwrap_or("").into()
}
fn title(v: &mut Value) -> &mut Value {
    v["layers"].as_array_mut().unwrap().iter_mut().find(|l| l["type"] == "text").unwrap()
}

#[test]
fn makes_different_editable_designs_that_hold_up_when_small() {
    let t = tempfile::tempdir().unwrap();
    let host = paint::scene(&WIDE, 1920, 1080);
    let file = picture(t.path(), "host.png", &host);
    let mug = picture(t.path(), "mug.png", &paint::mug(1920, 1080, 0.45));
    let cut = cutout(t.path(), "cut.png", WIDE, &host);
    let before = [&file, &mug, &cut].map(|f| std::fs::read(f).unwrap());
    let mut config = json!({"title": "Is this desk worth it?", "short_title": "Worth it?", "pictures": [{"file": file, "cutout": cut}, mug], "type_variants": false});

    // Nothing is made before someone has answered.
    let asked = t.path().join("asked");
    let v = job("design", &asked, &config).unwrap();
    assert_eq!(v["status"], "needs_approval");
    assert_eq!(v["questions"].as_array().unwrap().len(), 2);
    assert_eq!(v["questions"][0]["faces_found"], if cfg!(windows) { json!(1) } else { Value::Null });
    let left: Vec<_> = std::fs::read_dir(&asked).unwrap().flatten().map(|f| f.file_name()).collect();
    assert_eq!(left, ["receipt.json"], "no picture may exist before approval");

    let ids = [0, 1].map(|i| v["questions"][i]["picture"].as_str().unwrap().to_string());
    config["people"] = json!([yes(&ids[0]), {"picture": ids[1], "answer": "nobody"}]);
    let made = t.path().join("made");
    let v = job("design", &made, &config).unwrap();
    assert_eq!(v["status"], "made", "{v:#}");
    let designs = v["designs"].as_array().unwrap();
    for size in ["youtube", "vertical", "square"] {
        let ready = designs.iter().filter(|d| d["format"] == size && d["ready"] == true).count();
        assert!(ready >= 4, "{size}: {ready} of {:#}", v["left_out"]);
    }
    keep("test-compare", &open(&v["compare"]));
    reason(&v);
    let mut limits: Vec<&Value> = designs.iter().map(|d| &d["promise_limit"]).collect();
    limits.dedup();
    assert!(limits.len() == 1 || v["promise_limit"].as_str().unwrap().contains("Each design says why"), "{}", v["promise_limit"]);

    for d in designs {
        let name = d["name"].as_str().unwrap();
        let f = formats::find(d["format"].as_str().unwrap()).unwrap();
        // The finished files, as another program reads them.
        for kind in ["png", "jpeg"] {
            let probe = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=width,height", "-of", "csv=p=0", d[kind].as_str().unwrap()]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), format!("{},{}", f.w, f.h), "{name}");
        }
        let png = std::fs::metadata(d["png"].as_str().unwrap()).unwrap().len();
        assert_eq!(d["png_bytes"], png);
        assert_eq!(d["png_fits"], png <= 2_000_000);
        assert_eq!(d["cautions"].to_string().contains("PNG"), png > 2_000_000);
        assert!(std::fs::metadata(d["jpeg"].as_str().unwrap()).unwrap().len() <= 2_000_000);
        assert!(d["different_from_others"].as_f64().unwrap() > 15., "{name} looks like another design: {}", d["different_from_others"]);
    }

    let mut checked = 0;
    // Take the title away. Whatever changed was the title, so its place and contrast can be measured from outside.
    for d in designs.iter().filter(|d| d["ready"] == true && ["cutout-youtube", "full-youtube", "behind-youtube", "headline-vertical", "full-square"].contains(&d["name"].as_str().unwrap())) {
        let name = d["name"].as_str().unwrap();
        let f = formats::find(d["format"].as_str().unwrap()).unwrap();
        let (bare, folder) = edit(&d["design"], &made, |v| title(v)["visible"] = json!(false));
        let r = job("render", &t.path().join(format!("bare-{name}")), &json!({"design": bare, "folder": folder})).unwrap();
        let (with, without) = (open(&d["png"]), open(&r["designs"][0]["png"]));
        for y in 0..f.h {
            for x in 0..f.w {
                if differs(&with, &without, y * f.w + x) > 8 {
                    let (sx, sy) = ((x as f64 + 0.5) / f.w as f64, (y as f64 + 0.5) / f.h as f64);
                    assert!(!f.covered.iter().any(|(a, _)| sx > a.x && sx < a.right() && sy > a.y && sy < a.bottom()), "{name}: title at {x},{y} is covered by the site");
                }
            }
        }
        let h = (168 * f.h + f.w / 2) / f.w;
        let (with, without) = (seen_by_ffmpeg(&d["png"], 168, h), seen_by_ffmpeg(&r["designs"][0]["png"], 168, h));
        let most = (0..168 * h).map(|i| differs(&with, &without, i)).max().unwrap() as f64;
        let mut all: Vec<f64> = (0..168 * h).filter(|i| differs(&with, &without, *i) as f64 > most * 0.75).map(|i| {
            let (a, b) = (light(&with, i), light(&without, i));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }).collect();
        all.sort_by(f64::total_cmp);
        let weak = all[all.len() / 10];
        println!("{name}: weakest contrast {} by Studio, {weak:.2} by this test over {} pixels", d["checks"]["titles"][0]["weakest_contrast"], all.len());
        assert!(weak > 4.5, "{name}: {weak}");
        checked += 1;
    }
    assert_eq!(checked, 5, "a design this test measures was not ready");

    // The person in the picture is the same person: only scaled, never flipped, smoothed or recolored.
    let d = designs.iter().find(|d| d["name"] == "cutout-youtube").unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(d["design"].as_str().unwrap()).unwrap()).unwrap();
    let l = saved["layers"].as_array().unwrap().iter().find(|l| l["type"] == "cutout").unwrap();
    let k = l["width"].as_f64().unwrap() / 1920.;
    assert!((l["height"].as_f64().unwrap() / 1080. - k).abs() < 1e-4);
    let done = open(&d["png"]);
    let face = paint::face(&WIDE, 1920, 1080).grown(-60.);
    let (mut sum, mut n) = (0., 0.);
    for y in (face.y as usize..face.bottom() as usize).step_by(3) {
        for x in (face.x as usize..face.right() as usize).step_by(3) {
            let (px, py) = (l["x"].as_f64().unwrap() + (x as f64 + 0.5) * k, l["y"].as_f64().unwrap() + (y as f64 + 0.5) * k);
            let (a, b) = (host.at(x, y), done.at(px as usize, py as usize));
            sum += (0..3).map(|i| (a[i] as f64 - b[i] as f64).abs()).sum::<f64>() / 3.;
            n += 1.;
        }
    }
    println!("face pixels differ by {:.2} levels of 255 on average over {n} points", sum / n);
    assert!(sum / n < 3.);

    assert!([&file, &mug, &cut].iter().zip(&before).all(|(f, b)| std::fs::read(f).unwrap() == *b), "a source was changed");
    assert!(job("design", &made, &config).unwrap_err().contains("new"), "a used folder must be refused");
}

/// Ordinary footage, one picture at a time and with nobody helping to cut anything out.
#[test]
fn any_one_picture_gives_several_ready_designs() {
    let t = tempfile::tempdir().unwrap();
    let portrait = Look { at: (0.5, 0.42), size: 0.5, ..HOST };
    for (name, p) in [("view", paint::view(1920, 1200, true)), ("lake", paint::view(1920, 1080, false)), ("mug", paint::mug(1920, 1080, 0.45)), ("host", paint::scene(&HOST, 1920, 1080)), ("middle", paint::scene(&portrait, 1920, 1080))] {
        let (file, id) = (picture(t.path(), &format!("{name}.png"), &p), files::id(&p));
        let person = name == "host" || name == "middle";
        let answer = if person { yes(&id) } else { json!({"picture": id, "answer": "nobody"}) };
        let v = job("design", &t.path().join(name), &json!({"title": "I slept in a desert", "short_title": "Desert night", "pictures": [file], "engines": t.path(), "type_variants": false, "people": [answer]})).unwrap();
        keep(&format!("one-{name}"), &open(&v["compare"]));
        for size in ["youtube", "vertical", "square"] {
            let of = |ready: bool| v["designs"].as_array().unwrap().iter().filter(|d| d["format"] == size && d["ready"] == ready).map(|d| format!("{} {} {}", d["layout"], d["problems"], d["cautions"])).collect::<Vec<_>>();
            println!("{name} {size}: ready {:?}, not {:?}", of(true), of(false));
            assert!(of(true).len() >= 4, "{name} {size}: {:?} {:#}", of(false), v["left_out"]);
        }
        assert!(v["designs"].as_array().unwrap().iter().all(|d| d["different_from_others"].as_f64().unwrap() > 12.), "two designs look alike");
    }
}

#[test]
fn two_views_side_by_side_stay_readable() {
    let t = tempfile::tempdir().unwrap();
    let all = [paint::view(1920, 1080, true), paint::view(1920, 1080, false)];
    let files: Vec<String> = all.iter().enumerate().map(|(i, p)| picture(t.path(), &format!("{i}.png"), p)).collect();
    let people: Vec<Value> = all.iter().map(|p| json!({"picture": files::id(p), "answer": "nobody"})).collect();
    let ask = |name: &str, colors: Value| job("design", &t.path().join(name), &json!({"title": "Desert night", "pictures": files, "layouts": ["moments"], "colors": colors, "people": people})).unwrap();
    // Red comes first here and thin white letters fade on it, so another color has to be tried.
    let v = ask("both", json!(["#CC161A", "#CC161B", "#FFD400"]));
    keep("moments", &open(&v["compare"]));
    assert_eq!(v["ready"], 3, "{:#}", v["designs"]);
    // Someone's only color is kept, and what is wrong with it is said.
    let v = ask("one", json!(["#CC161A"]));
    for d in v["designs"].as_array().unwrap() {
        assert!(d["ready"] == true || d["problems"].to_string().contains("stand out"), "{d:#}");
    }
}

#[test]
fn nobody_is_quietly_cropped_out() {
    let t = tempfile::tempdir().unwrap();
    let p = paint::crowd(1920, 1080);
    if media_thumbs::sight::Faces::new().find(&p).is_none() {
        return;
    }
    let file = picture(t.path(), "three.png", &p);
    let config = |names: [&str; 3]| json!({"title": "Three friends, one desk", "pictures": [file], "engines": t.path(), "type_variants": false, "people": [{"picture": files::id(&p), "answer": "approved", "names": names, "approved_by": "Channel owner"}]});
    let v = job("design", &t.path().join("same"), &config(["Sam", " sam", "SAM "])).unwrap();
    assert_eq!((v["status"].as_str(), &v["questions"][0]["faces_found"]), (Some("needs_approval"), &json!(3)));
    let v = job("design", &t.path().join("made"), &config(["Sam", "Ada", "Lee"])).unwrap();
    keep("crowd", &open(&v["compare"]));
    println!("{:#}", v["left_out"]);
    for d in v["designs"].as_array().unwrap() {
        println!("{} {} {}", d["name"], d["problems"], d["cautions"]);
        let missing = media_thumbs::sight::Faces::new().find(&open(&d["png"])).unwrap().len() < 3;
        assert!(d["ready"] == false || !missing || d["cautions"].to_string().contains("people"), "{}: someone is missing", d["name"]);
    }
    for size in ["youtube", "vertical", "square"] {
        assert!(v["designs"].as_array().unwrap().iter().any(|d| d["format"] == size && d["ready"] == true && d["checks"]["faces"] == 3), "{size}: nothing shows all three");
    }
}

/// Where the picture's layer puts a source row, from the design file alone.
fn row(d: &Value, y: f64) -> (f64, f64) {
    let v: Value = serde_json::from_slice(&std::fs::read(d["design"].as_str().unwrap()).unwrap()).unwrap();
    let l = v["layers"].as_array().unwrap().iter().find(|l| l["type"] == "picture").unwrap().clone();
    let n = |v: &Value| v.as_f64().unwrap();
    (n(&l["y"]) + (y - n(&l["crop"]["y"])) * n(&l["height"]) / n(&l["crop"]["height"]), n(&l["y"]))
}

#[test]
fn a_headline_leaves_the_top_of_its_subject_on() {
    let t = tempfile::tempdir().unwrap();
    // Tall in the frame, so there is little to spare under the band.
    let look = Look { at: (0.5, 0.5), size: 0.62, ..HOST };
    let p = paint::scene(&look, 1200, 1200);
    let hair = 1200. * (0.5 - 0.31 * 1.08);
    let v = job("design", &t.path().join("a"), &json!({"title": "I tried it", "pictures": [picture(t.path(), "a.png", &p)], "layouts": ["headline"], "type_variants": false, "people": [yes(&files::id(&p))]})).unwrap();
    for d in v["designs"].as_array().unwrap() {
        let (at, top) = row(d, hair);
        println!("{}: hair at {at:.0}, band ends at {top:.0}, {}", d["name"], d["cautions"]);
        assert!(at >= top, "{}", d["name"]);
    }
    // A thing too tall for the space loses its foot, and that is said.
    let p = paint::mug(640, 427, 0.45);
    let v = job("design", &t.path().join("b"), &json!({"title": "I tried it", "pictures": [{"file": picture(t.path(), "b.png", &p), "subject": {"x": 0.25, "y": 0.1, "width": 0.5, "height": 0.85}}], "layouts": ["headline"], "formats": ["youtube"], "type_variants": false, "people": [{"picture": files::id(&p), "answer": "nobody"}]})).unwrap();
    let (at, top) = row(&v["designs"][0], 42.7);
    assert!(at >= top && v["designs"][0]["cautions"].to_string().contains("subject is cut off"), "{at} {top} {:#}", v["designs"][0]["cautions"]);
}

#[test]
fn a_blended_or_tinted_face_is_never_passed() {
    let t = tempfile::tempdir().unwrap();
    let p = paint::scene(&HOST, 1280, 720);
    let made = t.path().join("made");
    let v = job("design", &made, &json!({"title": "I tried it", "pictures": [picture(t.path(), "a.png", &p)], "layouts": ["full"], "formats": ["youtube"], "type_variants": false, "people": [yes(&files::id(&p))]})).unwrap();
    let d = &v["designs"][0];
    let found = d["checks"]["faces"] == 1;
    // The title lies over a picture of someone, so nothing is promised.
    assert_eq!((d["ready"].clone(), d["promise"].clone(), v["promise"].clone()), (json!(true), Value::Null, Value::Null), "{d:#}");
    assert!(!found || reason(&v).contains("lies over part of a picture with a person"), "{}", d["promise_limit"]);
    // With the picture alone it is, so each edit below is what takes the promise away.
    let bare = |v: &mut Value| v["layers"].as_array_mut().unwrap().retain(|l| l["type"] == "picture");
    let (new, folder) = edit(&d["design"], &made, bare);
    let r = job("render", &t.path().join("bare"), &json!({"design": new, "folder": folder})).unwrap();
    assert_eq!(r["designs"][0]["promise"].to_string().contains("No face was changed"), found, "{r:#}");
    reason(&r);
    let copy = |v: &mut Value, change: &dyn Fn(&mut Value)| { let mut l = v["layers"][0].clone(); change(&mut l); v["layers"].as_array_mut().unwrap().insert(1, l) };
    type Edit<'a> = (&'a str, &'a dyn Fn(&mut Value));
    let edits: [Edit; 6] = [
        ("ghost", &|v| copy(v, &|l| { l["opacity"] = json!(50); l["x"] = json!(l["x"].as_f64().unwrap() + 90.) })),
        ("nudge", &|v| copy(v, &|l| { l["opacity"] = json!(50); l["x"] = json!(l["x"].as_f64().unwrap() + 12.) })),
        ("tint", &|v| { v["background"] = json!("#00FF00"); v["layers"][0]["opacity"] = json!(50) }),
        ("wash", &|v| { let wash = json!({"type": "shape", "id": "wash", "x": 0, "y": 0, "width": 1280, "height": 720, "fill": "#FF0000", "opacity": 12}); v["layers"].as_array_mut().unwrap().push(wash) }),
        ("faint", &|v| v["layers"][0]["opacity"] = json!(99)),
        ("corner", &|v| { let dot = json!({"type": "shape", "id": "dot", "x": 0, "y": 0, "width": 30, "height": 30, "fill": "#FF0000"}); v["layers"].as_array_mut().unwrap().push(dot) }),
    ];
    for (name, change) in edits {
        let (new, folder) = edit(&d["design"], &made, |v| { bare(v); change(v) });
        let r = job("render", &t.path().join(name), &json!({"design": new, "folder": folder})).unwrap();
        let d = &r["designs"][0];
        assert!(d["promise"].is_null() && r["promise"].is_null(), "{name} still promises that nobody was changed");
        let why = reason(&r);
        let wrong = !["faint", "corner"].contains(&name);
        if found {
            assert_eq!(why.contains("see-through"), !["wash", "corner"].contains(&name), "{name}: {why}");
            assert_eq!(why.contains("face does not look"), wrong, "{name}: {why}");
            assert_eq!(why.contains("lies over part"), !["tint", "faint"].contains(&name), "{name}: {why}");
        }
        if found && wrong { assert!(d["ready"] == false && d["problems"].to_string().contains("face does not look"), "{name}: {}", d["problems"]) }
    }
}

#[test]
fn a_replaced_picture_loses_its_promise_for_good() {
    let t = tempfile::tempdir().unwrap();
    let p = paint::scene(&HOST, 1280, 720);
    let made = t.path().join("made");
    let v = job("design", &made, &json!({"title": "I tried it", "pictures": [picture(t.path(), "a.png", &p)], "layouts": ["framed"], "formats": ["youtube"], "type_variants": false, "people": [yes(&files::id(&p))]})).unwrap();
    let d = &v["designs"][0];
    let same = job("render", &t.path().join("same"), &json!({"design": d["design"]})).unwrap();
    for v in [&v, &same] {
        reason(v);
        assert!(v["promise"].is_string() || media_thumbs::sight::Faces::new().find(&p).is_none(), "{v:#}");
        assert!(!v.to_string().contains("was replaced"), "{v:#}");
    }

    // The same person, squeezed to 70 percent of their width under the old file name.
    let narrow = p.sized(p.whole(), 896, 720);
    let mut thin = p.clone();
    (0..720).for_each(|y| thin.rgb[(y * 1280 + 192) * 3..][..896 * 3].copy_from_slice(&narrow.rgb[y * 896 * 3..][..896 * 3]));
    let swapped = t.path().join("swapped");
    std::fs::create_dir_all(swapped.join("pictures")).unwrap();
    picture(&swapped.join("pictures"), "picture-1.png", &thin);
    let (design, _) = edit(&d["design"], &made, |_| ());
    let asked = job("render", &t.path().join("asked"), &json!({"design": design, "folder": swapped})).unwrap();
    assert_eq!(asked["status"], "needs_approval");
    assert!(asked["notes"].to_string().contains("was replaced"), "{asked:#}");

    let first = job("render", &t.path().join("first"), &json!({"design": design, "folder": swapped, "people": [yes(&files::id(&thin))]})).unwrap();
    // The new design names the new picture, and must still remember.
    let second = job("render", &t.path().join("second"), &json!({"design": first["designs"][0]["design"]})).unwrap();
    for r in [&first, &second] {
        let d = &r["designs"][0];
        assert!(d["promise"].is_null() && r["promise"].is_null(), "{r:#}");
        assert!(reason(r).contains("was replaced"));
        assert!(d["cautions"].to_string().contains("was replaced") && r["notes"].to_string().contains("was replaced"), "{r:#}");
        let saved: Value = serde_json::from_slice(&std::fs::read(d["design"].as_str().unwrap()).unwrap()).unwrap();
        assert!(saved["pictures"][0]["from"].is_null(), "the old source is still named");
    }
}

#[test]
fn pictures_that_trade_file_names_trade_places() {
    let t = tempfile::tempdir().unwrap();
    let all = [paint::view(1280, 720, true), paint::view(1280, 720, false), paint::mug(1280, 720, 0.45)];
    let ids: Vec<String> = all.iter().map(files::id).collect();
    let given: Vec<String> = all.iter().enumerate().map(|(i, p)| picture(t.path(), &format!("{i}.png"), p)).collect();
    let made = t.path().join("made");
    let people: Vec<Value> = ids.iter().map(|id| json!({"picture": id, "answer": "nobody"})).collect();
    let v = job("design", &made, &json!({"title": "Desert night", "pictures": given, "layouts": ["moments"], "formats": ["youtube"], "type_variants": false, "people": people})).unwrap();
    // One layer for each picture, side by side, whatever the layout itself would use.
    let (design, folder) = edit(&v["designs"][0]["design"], &made, |v| {
        let one = v["layers"].as_array().unwrap().iter().find(|l| l["type"] == "picture").unwrap().clone();
        let mut entry = v["pictures"][0].clone();
        entry["cutout"] = Value::Null;
        v["people"] = json!(people);
        v["layers"] = json!((0..3).map(|i| {
            let mut l = one.clone();
            (l["id"], l["picture"]) = (json!(format!("p{i}")), json!(ids[i]));
            (l["x"], l["y"], l["width"], l["height"]) = (json!(i * 420), json!(0), json!(400), json!(720));
            l["crop"] = json!({"x": 440, "y": 0, "width": 400, "height": 720});
            l
        }).collect::<Vec<_>>());
        v["pictures"] = json!((0..3).map(|i| {
            let mut e = entry.clone();
            (e["id"], e["file"], e["from"]) = (json!(ids[i]), json!(format!("pictures/picture-{}.png", i + 1)), json!({"source": given[i], "time": null}));
            e
        }).collect::<Vec<_>>());
    });
    // Each strip as it should be, straight from the picture whose file has that number.
    let holds = |r: &Value, name: &str, order: [usize; 3]| {
        let d = &r["designs"][0];
        let done = open(&d["png"]);
        for (i, from) in order.into_iter().enumerate() {
            let strip = done.part(i * 420, 0, 400, 720);
            let shows: Vec<usize> = (0..3).filter(|k| strip.rgb == all[*k].part(440, 0, 400, 720).rgb).collect();
            assert_eq!(shows, [from], "{name}: place {i}");
        }
        assert_eq!(d["ready"], true, "{name}: {d:#}");
    };
    // As it was, two traded, all three passed around, and one file put in another's place.
    for (name, order) in [("same", [0, 1, 2]), ("traded", [1, 0, 2]), ("around", [1, 2, 0]), ("back", [2, 0, 1]), ("copied", [1, 1, 2])] {
        let other = t.path().join(format!("files-{name}"));
        std::fs::create_dir_all(other.join("pictures")).unwrap();
        order.iter().enumerate().for_each(|(i, k)| { std::fs::copy(&given[*k], other.join(format!("pictures/picture-{}.png", i + 1))).unwrap(); });
        let r = job("render", &t.path().join(name), &json!({"design": design, "folder": other})).unwrap();
        holds(&r, name, order);
        reason(&r);
        assert_eq!(r["designs"][0]["cautions"].to_string().contains("was replaced"), name != "same", "{name}");
        let again = job("render", &t.path().join(format!("{name}-again")), &json!({"design": r["designs"][0]["design"]})).unwrap();
        holds(&again, name, order);
        assert_eq!(again["designs"][0]["promise"].is_null(), r["designs"][0]["promise"].is_null());
    }
    assert!(Path::new(&folder).join("pictures").is_dir());
}

#[test]
fn a_face_nobody_found_is_never_vouched_for() {
    let t = tempfile::tempdir().unwrap();
    // Nothing here looks like a face, as when a real person is missed.
    let p = paint::mug(1280, 720, 0.45);
    let looks = media_thumbs::sight::Faces::new().find(&p).is_some();
    let file = picture(t.path(), "a.png", &p);
    let id = files::id(&p);
    for (name, answer) in [("approved", yes(&id)), ("nobody", json!({"picture": id, "answer": "nobody"}))] {
        let made = t.path().join(name);
        let v = job("design", &made, &json!({"title": "I tried it", "pictures": [file], "layouts": ["framed"], "formats": ["youtube"], "type_variants": false, "people": [answer]})).unwrap();
        let d = &v["designs"][0];
        assert_eq!(d["checks"]["faces"], 0);
        for said in [&d["promise"], &v["promise"]] {
            assert!(said.is_string() == looks && !said.to_string().contains("face"), "{name}: {said}");
        }
        let limit = if name == "approved" { "so it could not check that face" } else { "none to check" };
        assert!(!looks || reason(&v).contains(limit), "{name}: {}", d["promise_limit"]);
        let layer = |kind: &str| json!({"type": "shape", "id": kind, "x": 0, "y": 0, "width": 1280, "height": 720, "fill": "#00C040", "opacity": if kind == "tint" { 55 } else { 100 }});
        let (tint, folder) = edit(&d["design"], &made, |v| v["layers"].as_array_mut().unwrap().push(layer("tint")));
        let r = job("render", &t.path().join(format!("{name}-tint")), &json!({"design": tint, "folder": folder})).unwrap();
        assert!(!r["promise"].to_string().contains("face"), "{name}: {}", r["promise"]);
        assert_eq!(reason(&r).contains("lies over part"), name == "approved", "{name}: {}", r["promise_limit"]);
        assert!(name == "nobody" || (r["promise"].is_null() && r["designs"][0]["promise"].is_null()), "{name}: {}", r["promise"]);
        // The same color behind the picture covers nothing.
        let (behind, folder) = edit(&d["design"], &made, |v| v["layers"].as_array_mut().unwrap().insert(0, layer("behind")));
        let r = job("render", &t.path().join(format!("{name}-behind")), &json!({"design": behind, "folder": folder})).unwrap();
        assert_eq!(r["promise"].is_string(), looks, "{name}");
    }
}

/// A slant that is off in its last digit once a design is opened again can turn a pixel.
#[test]
fn a_saved_design_keeps_every_digit() {
    let slants: Vec<f64> = (1..2000).map(|w| w as f64 * 0.09).collect();
    assert!(slants.contains(&(1280. * 0.09)));
    for some in slants.chunks(20) {
        let list: Vec<Value> = some.iter().enumerate().map(|(i, s)| json!({"id": format!("s{i}"), "type": "shape", "fill": "#102030", "x": 1.27, "y": 3.09, "width": 700.13, "height": 300.41, "slant": s})).collect();
        let first = json!({"kind": "producer_thumbnail", "version": 1, "name": "a", "format": "youtube", "width": 1280, "height": 720, "background": "#000000", "layers": list});
        let saved = layers::Design::read(&first).unwrap().write();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.json");
        std::fs::write(&file, saved.to_string()).unwrap();
        let opened: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved, opened);
    }
}

#[test]
fn a_soft_cutout_comes_back_pixel_for_pixel() {
    let t = tempfile::tempdir().unwrap();
    for (n, w, h) in [(0, 1601, 1003), (1, 1537, 911)] {
        let look = Look { at: (0.47, 0.41), size: 0.37, ..WIDE };
        let p = paint::scene(&look, w, h);
        let hard = files::open_png(Path::new(&cutout(t.path(), &format!("hard-{n}.png"), look, &p))).unwrap().1.unwrap();
        let soft: Vec<u8> = (0..w * h).map(|i| { let (x, y) = (i % w, i / w); let mut sum = 0; for q in y.saturating_sub(2)..(y + 3).min(h) { for r in x.saturating_sub(2)..(x + 3).min(w) { sum += hard[q * w + r] as u32 } } (sum / 25) as u8 }).collect();
        let cut = t.path().join(format!("soft-{n}.png"));
        files::save(&cut, &files::png_cut(&p, &soft).unwrap()).unwrap();
        let v = job("design", &t.path().join(format!("made-{n}")), &json!({"title": "I tried it", "pictures": [{"file": picture(t.path(), &format!("{n}.png"), &p), "cutout": cut}], "type_variants": false, "people": [yes(&files::id(&p))]})).unwrap();
        for d in v["designs"].as_array().unwrap() {
            let name = d["name"].as_str().unwrap();
            let r = job("render", &t.path().join(format!("again-{n}-{name}")), &json!({"design": d["design"]})).unwrap();
            let (a, b) = (open(&d["png"]), open(&r["designs"][0]["png"]));
            let off = (0..a.w * a.h).filter(|i| differs(&a, &b, *i) > 0).count();
            assert_eq!(off, 0, "{name} from {w}x{h}: pixels that differ");
        }
    }
}

#[test]
fn asking_twice_makes_it_once_and_accents_get_capitals() {
    let t = tempfile::tempdir().unwrap();
    let p = paint::mug(1280, 720, 0.45);
    let v = job("design", &t.path().join("a"), &json!({"title": "Crème brûlée café", "pictures": [picture(t.path(), "a.png", &p)], "formats": ["youtube", "youtube"], "layouts": ["headline", "headline"], "people": [{"picture": files::id(&p), "answer": "nobody"}]})).unwrap();
    assert_eq!(v["designs"].as_array().unwrap().len(), 1);
    let lines = v["designs"][0]["checks"]["titles"][0]["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join(" ");
    assert_eq!(lines, "CRÈME BRÛLÉE CAFÉ");
}

#[test]
fn an_edit_changes_only_what_was_edited() {
    let t = tempfile::tempdir().unwrap();
    let host = paint::scene(&HOST, 1280, 720);
    let file = picture(t.path(), "host.png", &host);
    let id = files::id(&host);
    let made = t.path().join("made");
    let v = job("design", &made, &json!({"title": "I tried it", "pictures": [file], "layouts": ["headline"], "formats": ["youtube"], "people": [yes(&id)]})).unwrap();
    let d = &v["designs"][0];
    let was = open(&d["png"]);

    let same = job("render", &t.path().join("same"), &json!({"design": d["design"]})).unwrap();
    assert!(open(&same["designs"][0]["png"]).rgb == was.rgb, "an untouched design must come out the same");
    // And again from the copy, since a design must survive being passed on.
    let again = job("render", &t.path().join("again"), &json!({"design": same["designs"][0]["design"]})).unwrap();
    assert!(open(&again["designs"][0]["png"]).rgb == was.rgb);

    let mut at = Area::new(0., 0., 1., 1.);
    let (new, folder) = edit(&d["design"], &made, |v| title(v)["text"] = json!("100% \"real\": it's {n} \\ %{pts}"));
    if let Some(l) = new["layers"].as_array().unwrap().iter().find(|l| l["type"] == "text") {
        at = Area::new(l["x"].as_f64().unwrap(), l["y"].as_f64().unwrap(), l["width"].as_f64().unwrap(), l["height"].as_f64().unwrap()).grown(2.);
    }
    let r = job("render", &t.path().join("new"), &json!({"design": new, "folder": folder})).unwrap();
    let now = open(&r["designs"][0]["png"]);
    keep("test-signs", &now);
    let mut changed = 0;
    for i in 0..was.w * was.h {
        if differs(&was, &now, i) > 0 {
            let (x, y) = ((i % was.w) as f64, (i / was.w) as f64);
            assert!(x >= at.x && x <= at.right() && y >= at.y && y <= at.bottom(), "{x},{y} changed outside the title");
            changed += 1;
        }
    }
    assert!(changed > 5000);
    let lines = r["designs"][0]["checks"]["titles"][0]["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join(" ");
    assert_eq!(lines, "100% \"REAL\": IT'S {N} \\ %{PTS}");

    // Another face in the same file name needs its own answer.
    let swapped = t.path().join("swapped");
    std::fs::create_dir_all(swapped.join("pictures")).unwrap();
    picture(&swapped.join("pictures"), "picture-1.png", &paint::scene(&Look { smile: 1., ..HOST }, 1280, 720));
    let (v, _) = edit(&d["design"], &made, |_| ());
    let r = job("render", &t.path().join("swap"), &json!({"design": v, "folder": swapped})).unwrap();
    assert_eq!(r["status"], "needs_approval");

    let refuse = |name: &str, change: &dyn Fn(&mut Value), says: &str| {
        let (v, folder) = edit(&d["design"], &made, change);
        let out = t.path().join(name);
        let e = job("render", &out, &json!({"design": v, "folder": folder})).unwrap_err();
        assert!(e.contains(says), "{name}: {e}");
        assert!(!out.join("finished").exists() && !out.join("work").exists());
    };
    refuse("stretch", &|v| v["layers"][0]["width"] = json!(1500), "stretched");
    refuse("outside", &|v| v["pictures"][0]["file"] = json!("../host.png"), "own folder");
    refuse("anywhere", &|v| v["pictures"][0]["file"] = json!("C:/host.png"), "own folder");
    refuse("letters", &|v| title(v)["text"] = json!("Hi \u{10FFFD}"), "font");
    refuse("color", &|v| v["background"] = json!("blue"), "color");
    refuse("version", &|v| v["version"] = json!(2), "open");
}

#[test]
fn other_scripts_and_long_titles_are_drawn_or_plainly_flagged() {
    let t = tempfile::tempdir().unwrap();
    let mug = paint::mug(1280, 720, 0.45);
    let file = picture(t.path(), "mug.png", &mug);
    let people = json!([{"picture": files::id(&mug), "answer": "nobody"}]);
    let run = |name: &str, title: &str, layout: &str| job("design", &t.path().join(name), &json!({"title": title, "pictures": [file], "layouts": [layout], "formats": ["youtube"], "type_variants": false, "people": people})).unwrap();
    if cfg!(windows) {
        for (name, title) in [("japanese", "机を自分で作ってみた！"), ("arabic", "كيف صنعت مكتبي"), ("hindi", "मैंने मेज़ बनाई"), ("accents", "ÉTÉ À ÅRHUS")] {
            let v = run(name, title, "headline");
            keep(&format!("test-{name}"), &open(&v["designs"][0]["png"]));
            assert_eq!(v["designs"][0]["ready"], true, "{:#}", v["designs"]);
        }
    }
    let emoji = job("design", &t.path().join("emoji"), &json!({"title": "I built it 🔥", "pictures": [file], "layouts": ["headline"], "formats": ["youtube"], "type_variants": false, "people": people}));
    println!("emoji: {:?}", emoji.as_ref().map(|v| v["designs"][0]["checks"]["titles"].clone()));
    if let Ok(v) = &emoji { keep("test-emoji", &open(&v["designs"][0]["png"])) }
    let long = "Everything I learned while rebuilting my very small home studio over eleven long months with almost no money at all";
    let v = run("long", long, "headline");
    let d = &v["designs"][0];
    assert_eq!(v["status"], "needs_work");
    assert!(d["problems"][0].as_str().unwrap().contains("too small to read"), "{d:#}");
    let lines = d["checks"]["titles"][0]["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect::<Vec<_>>().join(" ");
    assert_eq!(lines, long.to_uppercase(), "no word may be dropped");

    // Without the cutout tool, the reason is given.
    let config = json!({"title": "Hi", "pictures": [file], "layouts": ["cutout", "headline"], "formats": ["youtube"], "engines": t.path(), "people": people});
    let v = job("design", &t.path().join("no-tool"), &config).unwrap();
    assert!(v["left_out"][0]["why"].as_str().unwrap().contains("not installed"), "{v:#}");
}

#[test]
fn an_answer_has_to_fit_its_picture() {
    use media_thumbs::layers::Shot;
    let shot = |id: &str, faces: usize| Shot { id: id.into(), picture: Picture::new(1, 1, vec![0; 3]), faces: vec![Area::new(0., 0., 1., 1.); faces], cut: None, about: None };
    let open = |faces: usize, a: Value| people::open_questions(&[shot("a", faces)], true, &a).unwrap().len();
    assert_eq!(open(1, json!([yes("a")])), 0);
    assert_eq!(open(0, json!([{"picture": "a", "answer": "nobody"}])), 0);
    assert_eq!(open(1, json!([{"picture": "a", "answer": "not_real", "approved_by": "Me"}])), 0);
    for (faces, a) in [
        (0, Value::Null), (1, json!([])), (1, json!([yes("b")])), (2, json!([yes("a")])), (1, json!([{"picture": "a", "answer": "nobody"}])),
        (1, json!([{"picture": "a", "answer": true}])), (1, json!([{"picture": "a", "answer": "approved"}])), (1, json!([{"picture": "a", "answer": "not_real"}])),
        (1, json!([{"picture": "a", "answer": "approved", "names": [" "], "approved_by": "Me"}])), (1, json!([{"picture": "a", "answer": "approved", "names": ["B"], "approved_by": ""}])),
    ] {
        assert_eq!(open(faces, a.clone()), 1, "{faces} {a}");
    }
    assert!(people::open_questions(&[shot("a", 1)], true, &json!(true)).is_err());
}

#[test]
fn even_noise_fits_the_size_limit() {
    let mut seed = 7u32;
    let rgb = (0..1280 * 720 * 3).map(|_| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as u8 }).collect();
    let p = Picture::new(1280, 720, rgb);
    let (all, best) = files::jpeg(&p, 2_000_000).unwrap();
    let (bytes, quality) = files::jpeg(&p, 900_000).unwrap();
    println!("noise: {} bytes at quality {best}, {} at quality {quality} when 900,000 is the most", all.len(), bytes.len());
    assert!(all.len() <= 2_000_000 && bytes.len() <= 900_000 && quality < best);
}
