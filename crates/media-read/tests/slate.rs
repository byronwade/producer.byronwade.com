//! Reads slates held in front of moving footage and compares every field.
#![cfg(windows)]
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

const ROOM: &str = "gradients=s=160x90:r=10:c0=0x304050:c1=0x708060:c2=0x605040:n=3:speed=0.02:seed=5,scale=1280:720,noise=alls=10:allf=t";

struct Slate {
    scene: &'static str,
    take: &'static str,
    roll: &'static str,
    camera: &'static str,
    date: &'static str,
    /// The date as the file should report it.
    iso: &'static str,
    pen: &'static str,
}

const SLATES: [Slate; 5] = [
    Slate { scene: "24B", take: "3", roll: "A007", camera: "B", date: "2026-03-14", iso: "2026-03-14", pen: "arialbd.ttf" },
    Slate { scene: "101", take: "12", roll: "B012", camera: "A", date: "28 NOV 2025", iso: "2025-11-28", pen: "consolab.ttf" },
    Slate { scene: "7C", take: "1", roll: "3", camera: "C", date: "06/21/26", iso: "2026-06-21", pen: "arialbd.ttf" },
    Slate { scene: "56A", take: "8", roll: "A113", camera: "A", date: "2026-10-30", iso: "2026-10-30", pen: "segoeprb.ttf" },
    Slate { scene: "18", take: "5", roll: "C004", camera: "D", date: "17 JAN 2026", iso: "2026-01-17", pen: "segoepr.ttf" },
];

/// A clapper with boxes, drawn with its corner at x, y. `light` is a black slate with white pen.
fn board(s: &Slate, x: i32, y: i32, light: bool, when: &str) -> String {
    let (paper, ink) = if light { ("black", "white") } else { ("white", "black") };
    let mut f = vec![format!("drawbox={x}:{y}:800:520:color={paper}:t=fill{when}"), format!("drawbox={x}:{y}:800:80:color=gray:t=fill{when}")];
    for (bx, by, bw, bh) in [(0, 80, 270, 190), (270, 80, 260, 190), (530, 80, 270, 190), (0, 270, 400, 120), (400, 270, 400, 120), (0, 390, 400, 130), (400, 390, 400, 130)] {
        f.push(format!("drawbox={}:{}:{bw}:{bh}:color={ink}:t=4{when}", x + bx, y + by));
    }
    for (label, value, size, lx, ly) in [
        ("ROLL", s.roll, 76, 14, 94), ("SCENE", s.scene, 84, 284, 94), ("TAKE", s.take, 84, 544, 94),
        ("DIRECTOR", "J. Rivers", 40, 14, 284), ("CAMERA", s.camera, 48, 414, 284),
        ("DATE", s.date, 40, 14, 404), ("PROD", "Night Harbor", 40, 414, 404),
    ] {
        f.push(draw("arialbd.ttf", 24, ink, &(x + lx).to_string(), &(y + ly).to_string(), label, when));
        f.push(draw(s.pen, size, ink, &(x + lx + 22).to_string(), &(y + ly + 40).to_string(), value, when));
    }
    f.join(",")
}

fn film(filter: &str, seconds: u32, file: &Path) {
    let source = format!("{ROOM},trim=duration={seconds}");
    ffmpeg(&["-f", "lavfi", "-i", &source, "-vf", filter, "-c:v", "libx264", "-preset", "veryfast", "-crf", "24", "-pix_fmt", "yuv420p"], file);
}

fn field<'a>(clip: &'a Value, name: &str) -> &'a str {
    clip["fields"][name]["value"].as_str().unwrap_or("-")
}

#[test]
fn full_slates() {
    let d = folder();
    let files: Vec<_> = SLATES.iter().enumerate().map(|(i, s)| {
        let file = d.path().join(format!("{i}.mp4"));
        film(&board(s, 240, 100, i % 2 == 1, ":enable='between(t,1,2.95)'"), 4, &file);
        file
    }).collect();
    let r = job("slate", &away().path().join("out"), json!({ "files": files }));
    let (mut right, mut wrong, mut guessed_wrong, mut printed) = (0, 0, 0, 0);
    for (i, (s, clip)) in SLATES.iter().zip(r["clips"].as_array().unwrap_or_else(|| panic!("{r}"))).enumerate() {
        assert_eq!(clip["found"], "slate", "{clip}");
        let frame = clip["frame"].as_i64().unwrap();
        assert!((10..30).contains(&frame), "the slate is on frames 10 to 29, not {frame}");
        for (name, want) in [("scene", s.scene), ("take", s.take), ("roll", s.roll), ("camera", s.camera), ("date", s.iso)] {
            let f = &clip["fields"][name];
            let ok = field(clip, name) == want;
            right += ok as u32;
            printed += (ok && i < 3) as u32;
            // A wrong value that is marked as a guess is a smaller fault than one stated as fact.
            if !ok {
                if f.is_null() || f["guess"] == true { guessed_wrong += 1 } else { wrong += 1 }
            }
            println!("{} {name}: want {want}, got {} (read {}, confidence {}, guess {})", s.pen, field(clip, name), f["text"], f["confidence"], f["guess"]);
            if !f.is_null() {
                assert!((10..30).contains(&f["frame"].as_i64().unwrap()));
            }
        }
    }
    println!("fields right {right} of 25. Printed {printed} of 15. Wrong but marked or missing {guessed_wrong}. Wrong and stated as fact {wrong}");
    assert!(printed == 15 && right >= 22 && wrong == 0);
}

/// Slates in a list layout, with other pens. The first eight found faults that were then fixed.
/// The last four were written after that and never used to change the reader, so their score is
/// the fair one. The one firm rule is that nothing wrong is stated as fact.
#[test]
fn list_slates() {
    let fresh = [
        Slate { scene: "33", take: "7", roll: "A019", camera: "B", date: "2026-05-09", iso: "2026-05-09", pen: "verdanab.ttf" },
        Slate { scene: "9D", take: "2", roll: "14", camera: "A", date: "4 AUG 2026", iso: "2026-08-04", pen: "comicbd.ttf" },
        Slate { scene: "118E", take: "21", roll: "C008", camera: "C", date: "12/30/25", iso: "2025-12-30", pen: "calibrib.ttf" },
        Slate { scene: "4", take: "10", roll: "B101", camera: "E", date: "2026-09-27", iso: "2026-09-27", pen: "segoeprb.ttf" },
        Slate { scene: "62", take: "4", roll: "A022", camera: "A", date: "2026-02-18", iso: "2026-02-18", pen: "tahomabd.ttf" },
        Slate { scene: "15F", take: "9", roll: "B006", camera: "B", date: "19 JUN 2026", iso: "2026-06-19", pen: "trebucbd.ttf" },
        Slate { scene: "207", take: "16", roll: "31", camera: "D", date: "11/25/26", iso: "2026-11-25", pen: "comic.ttf" },
        Slate { scene: "8H", take: "3", roll: "C117", camera: "C", date: "2026-07-08", iso: "2026-07-08", pen: "segoepr.ttf" },
        Slate { scene: "71", take: "6", roll: "A031", camera: "B", date: "2026-04-22", iso: "2026-04-22", pen: "cambriab.ttf" },
        Slate { scene: "3K", take: "11", roll: "27", camera: "A", date: "13 MAY 2026", iso: "2026-05-13", pen: "comicbd.ttf" },
        Slate { scene: "140", take: "5", roll: "C015", camera: "C", date: "08/29/26", iso: "2026-08-29", pen: "segoepr.ttf" },
        Slate { scene: "26M", take: "18", roll: "D009", camera: "D", date: "2026-03-07", iso: "2026-03-07", pen: "corbelb.ttf" },
    ];
    let d = folder();
    let files: Vec<_> = fresh.iter().enumerate().map(|(i, s)| {
        // Label on the left, value on its right, one field to a line.
        let mut f = vec!["drawbox=330:60:620:600:color=white:t=fill".to_string()];
        for (n, (label, value)) in [("SCENE", s.scene), ("TAKE", s.take), ("ROLL", s.roll), ("CAM", s.camera), ("DATE", s.date)].into_iter().enumerate() {
            let y = 80 + n * 114;
            f.push(draw("arialbd.ttf", 30, "black", "360", &(y + 24).to_string(), label, ""));
            f.push(draw(s.pen, 62, "black", "540", &y.to_string(), value, ""));
            f.push(format!("drawbox=330:{}:620:3:color=black:t=fill", y + 100));
        }
        let file = d.path().join(format!("{i}.mp4"));
        film(&f.join(","), 2, &file);
        file
    }).collect();
    let r = job("slate", &away().path().join("out"), json!({ "files": files }));
    let (mut right, mut wrong) = ([0; 3], 0);
    for (i, (s, clip)) in fresh.iter().zip(r["clips"].as_array().unwrap()).enumerate() {
        for (name, want) in [("scene", s.scene), ("take", s.take), ("roll", s.roll), ("camera", s.camera), ("date", s.iso)] {
            let f = &clip["fields"][name];
            println!("list {i} {} {name}: want {want}, got {} (confidence {}, guess {})", s.pen, field(clip, name), f["confidence"], f["guess"]);
            right[i / 4] += (field(clip, name) == want) as u32;
            wrong += (field(clip, name) != want && f["guess"] == false) as u32;
        }
    }
    println!("list slates: fields right {} and {} of 20, then {} of 20 on the untouched ones. Wrong and stated as fact {wrong}", right[0], right[1], right[2]);
    assert_eq!(wrong, 0);
}

#[test]
fn partial_and_end_slates() {
    let d = folder();
    let file = |n: &str| d.path().join(n);
    // The left edge of the slate is out of frame: the whole roll box and half of SCENE.
    film(&board(&SLATES[0], -312, 100, false, ""), 2, &file("cut.mp4"));
    // Held upside down in the last two seconds.
    film(&format!("{},hflip=enable='gte(t,6)',vflip=enable='gte(t,6)'", board(&SLATES[1], 240, 100, false, ":enable='gte(t,6)'")), 8, &file("end.mp4"));
    // A compact burned-in line, and a caption that only looks a little like a slate.
    film(&draw("consola.ttf", 44, "white", "60", "60", "SC 12A  TK 4  ROLL B003", ":box=1:boxcolor=black"), 2, &file("line.mp4"));
    film(&draw("arialbd.ttf", 60, "white", "300", "320", "Scene 5", ":borderw=3"), 2, &file("caption.mp4"));
    let files = ["cut.mp4", "end.mp4", "line.mp4", "caption.mp4"].map(file);
    let r = job("slate", &away().path().join("out"), json!({ "files": files, "head": 3, "tail": 2 }));
    let c = r["clips"].as_array().unwrap_or_else(|| panic!("{r}"));
    for clip in c {
        println!("{} {} upside down {}: {}", clip["found"], clip["place"], clip["upside_down"], clip["fields"].as_object().map_or(String::new(), |f| f.iter().map(|(k, v)| format!("{k}={} guess {} {} | ", v["value"], v["guess"], v["why"])).collect()));
    }
    assert_eq!((c[0]["found"].as_str(), field(&c[0], "take"), field(&c[0], "camera"), field(&c[0], "roll")), (Some("slate"), "3", "B", "-"));
    let scene = &c[0]["fields"]["scene"];
    assert!(scene.is_null() || scene["value"] == "24B" && scene["guess"] == true, "a cut-off label must be marked as a guess: {scene}");
    assert_eq!((c[1]["place"].as_str(), c[1]["upside_down"].as_bool()), (Some("tail"), Some(true)));
    assert_eq!((field(&c[1], "scene"), field(&c[1], "take"), field(&c[1], "date")), ("101", "12", "2025-11-28"));
    assert!(c[1]["frame"].as_i64().unwrap() >= 60);
    assert_eq!((field(&c[2], "scene"), field(&c[2], "take"), field(&c[2], "roll")), ("12A", "4", "B003"));
    assert_eq!(c[3]["found"], "partial");
}

#[test]
fn ordinary_clips_have_no_slate() {
    let d = folder();
    let file = |n: &str| d.path().join(n);
    film("null", 3, &file("plain.mp4"));
    let lines = ["Every scene takes time to roll out", "Take the camera to the beach today", "Save the date: doors open at 7"];
    let prose = lines.iter().enumerate().map(|(i, t)| draw("arial.ttf", 44, "white", "80", &(200 + i * 90).to_string(), t, ":borderw=2")).collect::<Vec<_>>().join(",");
    film(&prose, 3, &file("prose.mp4"));
    std::fs::write(file("broken.mp4"), b"not a video").unwrap();
    let r = job("slate", &away().path().join("out"), json!({ "files": [file("plain.mp4"), file("prose.mp4"), file("broken.mp4")] }));
    println!("{r}");
    assert_eq!((r["none"].as_u64(), r["errors"].as_u64()), (Some(2), Some(1)), "one bad file must not stop the rest");
}

/// A name, then each piece of text with its place.
type Card<'a> = (&'a str, &'a [(&'a str, u32, u32)]);

fn cards(d: &Path, all: &[Card]) -> Value {
    let files: Vec<std::path::PathBuf> = all.iter().map(|(name, words)| {
        let mut f = vec!["drawbox=200:60:900:600:color=white:t=fill".to_string()];
        f.extend(words.iter().map(|(text, x, y)| {
            let label = ["SCENE", "TAKE", "ROLL", "DATE"].contains(text);
            draw("arialbd.ttf", if label { 30 } else { 62 }, "black", &x.to_string(), &(y + if label { 16 } else { 0 }).to_string(), text, "")
        }));
        let file = d.join(format!("{name}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", "color=0x506070:s=1280x720:r=10:d=1", "-vf", &f.join(","), "-pix_fmt", "yuv420p"], &file);
        file
    }).collect();
    job("slate", &away().path().join("out"), json!({ "files": files }))
}

#[test]
fn doubtful_slate_values_are_marked_as_guesses() {
    let d = folder();
    let r = cards(d.path(), &[
        ("date", &[("SCENE", 240, 90), ("24", 420, 90), ("TAKE", 240, 200), ("3", 420, 200), ("DATE", 240, 310), ("26-03-14", 420, 310)]),
        ("day", &[("SCENE", 240, 90), ("8 DAY", 420, 90), ("TAKE", 240, 200), ("3", 420, 200)]),
        ("ext", &[("SCENE", 240, 90), ("24 EXT", 420, 90), ("TAKE", 240, 200), ("3", 420, 200)]),
    ]);
    let mut wrong = Vec::new();
    for (i, field, want) in [(0, "date", "2026-03-14"), (1, "scene", "8"), (2, "scene", "24")] {
        let f = &r["clips"][i]["fields"][field];
        println!("{field}: want {want}, got {} from {} guess {}", f["value"], f["text"], f["guess"]);
        if !f.is_null() && f["value"] != want && f["guess"] == false {
            wrong.push(format!("{field} {want} given as {}", f["value"]));
        }
    }
    assert!(wrong.is_empty(), "wrong and stated as fact: {wrong:?}");
}

#[test]
fn a_recipe_is_not_a_slate() {
    let d = folder();
    let r = cards(d.path(), &[
        ("bake", &[("Roll 12 balls", 240, 90), ("Bake 20 minutes", 240, 200)]),
        ("eggs", &[("Take 2 eggs", 240, 90), ("Roll 10 mm thick", 240, 200)]),
    ]);
    for c in r["clips"].as_array().unwrap() {
        println!("{} {} {}", c["found"], c["fields"]["take"]["value"], c["fields"]["roll"]["value"]);
    }
    assert_eq!(r["slates"], 0);
}

/// Nothing tells this card from a slate that holds only a take and a roll, so it is not called one.
#[test]
fn a_bare_recipe_is_not_a_slate() {
    let d = folder();
    let r = cards(d.path(), &[
        ("bare", &[("Take 2", 240, 90), ("Roll 10", 240, 200)]),
        // Controls: a scene or a roll with its camera letter is not something a recipe has.
        ("scene", &[("SCENE", 240, 90), ("5", 420, 90), ("TAKE", 240, 200), ("2", 420, 200)]),
        ("roll", &[("Take 2", 240, 90), ("Roll A010", 240, 200)]),
    ]);
    let c = &r["clips"];
    assert_eq!((&c[0]["found"], &c[1]["found"], &c[2]["found"]), (&json!("partial"), &json!("slate"), &json!("slate")), "{r}");
    assert!(c[0]["reason"].as_str().unwrap().contains("recipes"), "{r}");
    assert_eq!((field(&c[0], "take"), field(&c[0], "roll")), ("2", "10"), "what was read is still given");
}

/// A label left of a large value makes Windows see tilted text, and each reading a different tilt.
/// The boxes then lay beside each other and one number counted as two.
#[test]
fn a_number_beside_int_is_read_once() {
    let d = folder();
    let r = cards(d.path(), &[
        ("int", &[("SCENE", 240, 90), ("12", 420, 90), ("INT", 560, 90), ("TAKE", 240, 200), ("3", 420, 200), ("ROLL", 240, 310), ("A007", 420, 310)]),
        ("twice", &[("SCENE", 240, 90), ("1212", 420, 90), ("TAKE", 240, 200), ("3", 420, 200), ("ROLL", 240, 310), ("A007", 420, 310)]),
    ]);
    for (clip, want) in r["clips"].as_array().unwrap().iter().zip(["12", "1212"]) {
        assert_eq!((field(clip, "scene"), field(clip, "take"), field(clip, "roll")), (want, "3", "A007"), "{clip}");
        let b = &clip["fields"]["scene"]["box"];
        let (left, top) = (b[0].as_f64().unwrap() * 1280., b[1].as_f64().unwrap() * 720.);
        assert!((left - 424.).abs() < 10. && (top - 90.).abs() < 14., "the box is at {left:.0}, {top:.0}");
    }
}

/// A recording from a browser does not say how long it is, so its end has to be measured.
#[test]
fn an_end_slate_is_found_when_the_length_is_not_stated() {
    let d = folder();
    let (file, live) = (d.path().join("end.mp4"), d.path().join("live.mkv"));
    film(&board(&SLATES[0], 240, 100, false, ":enable='gte(t,18)'"), 20, &file);
    ffmpeg(&["-i", file.to_str().unwrap(), "-c", "copy", "-f", "matroska", "-live", "1"], &live);
    let r = job("slate", &away().path().join("out"), json!({ "files": [file, live] }));
    for c in r["clips"].as_array().unwrap() {
        assert_eq!((&c["found"], &c["place"], field(c, "scene")), (&json!("slate"), &json!("tail"), "24B"), "{c}");
        assert!((180..200).contains(&c["frame"].as_i64().unwrap()));
    }
}

#[test]
fn a_clip_that_cannot_be_read_to_its_end_says_so() {
    let d = folder();
    let (whole, part) = (d.path().join("whole.mp4"), d.path().join("part.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=10:d=30", "-movflags", "+faststart", "-pix_fmt", "yuv420p"], &whole);
    let bytes = std::fs::read(&whole).unwrap();
    std::fs::write(&part, &bytes[..bytes.len() * 6 / 10]).unwrap();
    let r = job("slate", &away().path().join("out"), json!({ "files": [whole, part] }));
    println!("{}", r["clips"][1]["warnings"]);
    assert_eq!(r["clips"][0]["warnings"], json!([]));
    assert!(r["clips"][1]["warnings"][0].as_str().unwrap().contains("incomplete"));
}
