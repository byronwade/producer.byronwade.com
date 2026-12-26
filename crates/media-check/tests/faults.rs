//! FILM-09: files that went missing or changed, and previews that do not show what the export shows.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn footage(folder: &Path, name: &str, hue: u32) -> PathBuf {
    let file = folder.join(name);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=24:d=4", "-f", "lavfi", "-i", "sine=300:d=4", "-vf", &format!("hue=h={hue}"), "-pix_fmt", "yuv420p", "-c:v", "libx264", "-crf", "16", "-g", "24",
        "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", file.to_str().unwrap()]);
    file
}
fn media<'a>(r: &'a Value, id: &str) -> &'a Value {
    r["media"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()
}
fn bytes(files: &[&Path]) -> Vec<Vec<u8>> {
    files.iter().map(|f| std::fs::read(f).unwrap()).collect()
}

#[test]
fn every_problem_with_media_is_listed_before_the_export() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 640, 360, "24");
    let shoot = dir.path().join("shoot");
    std::fs::create_dir(&shoot).unwrap();
    let names = ["good", "gone", "swapped", "cut", "unused", "muted", "unstamped"];
    let files: Vec<PathBuf> = names.iter().enumerate().map(|(i, n)| { let f = footage(&shoot, &format!("{n}.mkv"), i as u32 * 40); film.asset(n, &f); f }).collect();
    for (i, n) in ["good", "gone", "swapped", "cut", "unstamped"].iter().enumerate() {
        film.clip(json!({"id": n, "kind": "video", "asset": n, "track": "v", "at": i * 24, "n": 24, "src": 2.5}));
    }
    film.clip(json!({"id": "hidden", "kind": "video", "asset": "muted", "track": "v2", "at": 0, "n": 24, "src": 0, "hidden": true, "mute": true}));
    let mut config = film.settings();
    config["playhead"] = json!(6);
    let clean = check("frame-check", &dir.path().join("clean"), &config).unwrap();
    assert_eq!((clean["ready_to_export"].as_bool(), clean["media_problems"].as_u64()), (Some(true), Some(0)), "{clean:#}");
    assert_eq!(clean["source"]["result"], "same", "{:#}", clean["source"]);
    // Only the five visible or audible files matter to this export.
    assert_eq!(clean["media"].as_array().unwrap().len(), 5);

    std::fs::remove_file(&files[1]).unwrap();
    std::fs::remove_file(&files[4]).unwrap();
    std::fs::remove_file(&files[5]).unwrap();
    std::fs::remove_file(&files[2]).unwrap();
    std::fs::rename(footage(&shoot, "other.mkv", 200), &files[2]).unwrap();
    // A copy that stopped halfway, with the stamp it would have had.
    let half = std::fs::read(&files[3]).unwrap();
    std::fs::write(&files[3], &half[..half.len() / 2]).unwrap();
    let row = config["movie"]["assets"][3].as_object_mut().unwrap();
    row.insert("size".into(), json!(half.len() / 2));
    let stamp = std::fs::metadata(&files[3]).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    row.insert("modified".into(), json!(stamp.to_string()));
    let row = config["movie"]["assets"][6].as_object_mut().unwrap();
    row.remove("size");
    row.remove("modified");
    let r = check("frame-check", &dir.path().join("faults"), &config).unwrap();
    println!("{}\n{:#}", r["summary"], r["media"]);
    assert_eq!((r["ready_to_export"].as_bool(), r["media_problems"].as_u64()), (Some(false), Some(3)), "{r:#}");
    for (id, status) in [("good", "ok"), ("gone", "missing"), ("swapped", "changed"), ("cut", "unreadable"), ("unstamped", "ok")] {
        assert_eq!(media(&r, id)["status"], status, "{:#}", media(&r, id));
    }
    assert!(media(&r, "unstamped")["cannot_tell"].is_string());
    assert_eq!(media(&r, "gone")["first_frame"], 24);
    // The frame itself uses a good file, so it is still shown.
    assert_eq!(r["frame"]["rendered"], true, "{r:#}");

    // On the missing clip there is no frame, and the list is still complete.
    config["playhead"] = json!(30);
    let r = check("frame-check", &dir.path().join("on-gone"), &config).unwrap();
    assert_eq!((r["frame"]["rendered"].as_bool(), r["media_problems"].as_u64()), (Some(false), Some(3)));
    assert!(r["frame"]["why_not"].is_string());
}

#[test]
fn the_preview_is_compared_with_the_export() {
    let dir = tempfile::tempdir().unwrap();
    let shoot = dir.path().join("shoot");
    std::fs::create_dir(&shoot).unwrap();
    let file = footage(&shoot, "a.mp4", 0);
    let mut film = Film::new(dir.path(), 640, 360, "24");
    film.asset("a", &file);
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": 72, "src": 0.5}));
    let bare = film.export("bare", "lossless", json!({"silent": true}));
    film.clip(json!({"id": "t", "kind": "title", "track": "x", "at": 0, "n": 72, "text": "Harbor Road", "x": 60, "y": 240, "w": 400, "h": 80, "size": 44}));
    let titled = film.export("titled", "lossless", json!({"silent": true}));
    let still = |name: &str, from: &Path, n: usize, filter: &str, extra: &[&str]| {
        let out = shoot.join(name);
        let filter = format!("select=eq(n\\,{n}){filter}");
        ffmpeg(&[&["-i", from.to_str().unwrap(), "-vf", &filter, "-frames:v", "1"], extra, &[out.to_str().unwrap()]].concat());
        out
    };
    let ask = |name: &str, preview: &Path| {
        let mut config = film.settings();
        (config["playhead"], config["preview"], config["read_seconds"]) = (json!(30), json!(preview), json!(0));
        let r = check("frame-check", &dir.path().join(name), &config).unwrap();
        println!("{name}: {} {}", r["preview"]["result"], r["preview"]["message"]);
        // The title is on top on purpose. It is named, and it does not count in the answer or its number.
        let source = &r["source"];
        assert_eq!((source["result"].as_str(), source["left_out"].as_array().unwrap().len()), (Some("same"), 1), "{source:#}");
        assert!(source["average_difference"].as_f64().unwrap() < 2. && source["message"].as_str().unwrap().contains("outside the 1 layer"), "{source:#}");
        r["preview"].clone()
    };
    // Previews that are right, however they were saved.
    for (name, p) in [("exact", still("exact.png", &titled, 30, "", &[])), ("jpeg", still("shot.jpg", &titled, 30, ",scale=out_color_matrix=bt601:out_range=pc,format=yuvj420p", &["-q:v", "4"])), ("half-size", still("half.png", &titled, 30, ",scale=320:180", &[])), ("large", still("large.png", &titled, 30, ",scale=1280:720:flags=bilinear", &[]))] {
        assert_eq!(ask(name, &p)["result"], "same", "{name}");
    }
    let r = ask("frame-late", &still("late.png", &titled, 32, "", &[]));
    assert_eq!((r["result"].as_str(), r["looks_like_frame"].as_i64()), (Some("different"), Some(32)), "{r:#}");
    let r = ask("no-title", &still("untitled.png", &bare, 30, "", &[]));
    assert_eq!(r["result"], "different");
    assert!(r["layers"].as_array().unwrap().iter().any(|l| l["clip"] == "t"), "{r:#}");
    for area in r["regions"].as_array().unwrap() {
        assert!(area["box"][1].as_f64().unwrap() > 0.6, "the title is at the bottom: {area}");
    }
    let r = ask("darker", &still("dark.png", &titled, 30, ",eq=brightness=-0.06", &[]));
    assert!(r["result"] == "different" && r["whole_picture_shift"].is_number(), "{r:#}");
    let r = ask("other-shape", &still("tall.png", &titled, 30, ",crop=200:360", &[]));
    assert_eq!(r["result"], "not checked");
}

#[test]
fn bad_requests_stop_and_nothing_of_a_person_is_touched() {
    let dir = tempfile::tempdir().unwrap();
    let shoot = dir.path().join("shoot");
    std::fs::create_dir(&shoot).unwrap();
    let file = footage(&shoot, "a.mp4", 0);
    let mut film = Film::new(dir.path(), 640, 360, "60");
    film.asset("a", &file);
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": 48, "src": 0.5}));
    let before = bytes(&[&file]);
    let mut config = film.settings();
    config["playhead"] = json!(10);
    for (i, (key, value)) in [("playhead", json!(-1)), ("playhead", json!(2.5)), ("read_seconds", json!(-1)), ("profile", json!("film")), ("preview", json!("//server/share/a.png")), ("typo", json!(1)), ("movie", json!({"format": "other"}))].into_iter().enumerate() {
        let mut bad = config.clone();
        bad[key] = value.clone();
        let e = check("frame-check", &dir.path().join(format!("bad{i}")), &bad).expect_err(&format!("{key} {value}"));
        println!("{key}: {e}");
    }
    assert!(check("frame-check", &shoot, &config).is_err(), "the footage folder is not a place for results");
    assert_eq!(std::fs::read_dir(&shoot).unwrap().count(), 1);

    // Every second frame is dropped at 30 frames a second, and the program works the way Studio starts it.
    (config["options"], config["playhead"]) = (json!({"frameRate": "30"}), json!(11));
    let out = dir.path().join("program");
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_media-check"));
    c.args(["frame-check", out.to_str().unwrap()]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped());
    let mut child = low(&mut c).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    let r: Value = serde_json::from_slice(&done.stdout).unwrap();
    assert!(done.status.success(), "{r:#}");
    assert_eq!((r["frame"]["in_export"].as_bool(), r["frame"]["rendered"].as_bool(), r["original_preserved"].as_bool()), (Some(false), Some(true), Some(true)), "{r:#}");
    assert!(out.join("receipt.json").is_file());
    assert_eq!(before, bytes(&[&file]));
}
