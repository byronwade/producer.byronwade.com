#![allow(dead_code)]
//! The movie that all note tests are about: 25 frames a second, 300 seconds, 10 shots.
use serde_json::{json, Value};
use std::path::Path;

pub const CUTS: [i64; 11] = [0, 12, 30, 47, 75, 100, 140, 180, 230, 270, 300];
pub const SHOTS: [(&str, &str); 10] = [
    ("Drone city", "drone.mp4"), ("Interview A", "interview_a.mp4"), ("Kitchen wide", "kitchen.mp4"), ("Interview A", "interview_a.mp4"), ("Hands close-up", "hands.mp4"),
    ("Interview B", "interview_b.mp4"), ("Street walk", "street.mp4"), ("Interview A", "interview_a.mp4"), ("Kitchen wide", "kitchen.mp4"), ("Sunset", "sunset.mp4"),
];
const LINES: [(f64, &str); 9] = [
    (13.0, "hi i'm jane and i bake bread"), (20., "um so every morning starts at four"), (50., "we got lucky with the weather that week"), (60., "anyway moving on"),
    (105., "the oven is older than i am"), (120., "we got lucky again"), (150., "it's the best part of the day"), (200., "so um you have to be patient"), (240., "and that is how bread works"),
];

/// A made-up folder. Notes never open media, so nothing needs to be there.
pub fn file(name: &str) -> String {
    if cfg!(windows) { format!("C:\\media\\{name}") } else { format!("/media/{name}") }
}

pub fn movie() -> Value {
    let mut names: Vec<&str> = SHOTS.iter().map(|s| s.1).collect();
    names.sort_unstable();
    names.dedup();
    names.extend(["broll_city.mp4", "take2.mp4"]);
    let mut assets: Vec<Value> = names.iter().map(|n| json!({"id": n.replace('.', "-"), "kind": "video", "name": n, "path": file(n), "duration": 90, "width": 1920, "height": 1080, "audio": []})).collect();
    for n in ["voice.wav", "music.wav"] {
        assets.push(json!({"id": n.replace('.', "-"), "kind": "audio", "name": n, "path": file(n), "duration": 300, "audio": [{"channels": 2}]}));
    }
    let track = |id: &str, name: &str, role: &str| json!({"id": id, "name": name, "role": role, "mute": false, "hidden": false, "locked": false, "solo": false, "gain": 0, "pan": 0});
    let mut clips: Vec<Value> = SHOTS.iter().enumerate().map(|(i, s)| json!({"id": format!("shot{}", i + 1), "kind": "video", "track": "v1", "asset": s.1.replace('.', "-"), "name": s.0,
        "at": CUTS[i] * 25, "n": (CUTS[i + 1] - CUTS[i]) * 25, "src": 10, "speed": 1, "gain": 0})).collect();
    for (id, track) in [("voice", "a1"), ("music", "a2")] {
        clips.push(json!({"id": id, "kind": "audio", "track": track, "asset": format!("{id}-wav"), "at": 0, "n": 7500, "src": 0, "speed": 1, "gain": 0}));
    }
    for (id, kind, from, to, y, text) in [
        ("title1", "title", 2, 7, 400, "How bread works"), ("lower1", "title", 14, 18, 850, "Jayne Baker"), ("endcard", "title", 292, 298, 400, "Thanks for wathcing"),
        ("cap1", "caption", 31, 34, 900, "We recieve the flour at dawn"), ("cap2", "caption", 34, 37, 900, "and then we let it rest"), ("cap3", "caption", 150, 153, 900, "Its the best part of the day"),
    ] {
        clips.push(json!({"id": id, "kind": kind, "track": if kind == "title" { "t1" } else { "t2" }, "at": from * 25, "n": (to - from) * 25, "src": 0, "speed": 1, "text": text, "x": 200, "y": y, "w": 1500, "h": 120, "size": 64}));
    }
    json!({"format": "logiccut.movie/1", "title": "How bread works", "width": 1920, "height": 1080, "rate": "25", "background": "#000000", "assets": assets,
        "tracks": [track("v1", "Picture", "picture"), track("t1", "Titles", "title"), track("t2", "Captions", "title"), track("a1", "Voice", "dialogue"), track("a2", "Music", "music")],
        "clips": clips, "markers": [], "nests": []})
}

pub fn transcript() -> Value {
    let words: Vec<Value> = LINES.iter().flat_map(|(at, line)| line.split(' ').enumerate().map(move |(i, w)| json!({"text": w, "start": at + i as f64 * 0.3, "end": at + i as f64 * 0.3 + 0.25}))).collect();
    json!({"source": file("voice.wav"), "words": words})
}

pub fn run(preset: &str, config: &Value) -> Result<Value, String> {
    let dir = tempfile::tempdir().unwrap();
    run_in(preset, dir.path(), config)
}
pub fn run_in(preset: &str, dir: &Path, config: &Value) -> Result<Value, String> {
    media_core::run(media_notes::JOBS, preset, dir, config)
}
pub fn review(notes: &str) -> Value {
    review_of(&movie(), notes)
}
pub fn review_of(movie: &Value, notes: &str) -> Value {
    run("review-notes", &json!({"movie": movie, "notes": notes, "transcript": transcript()})).unwrap()
}
/// The one proposal of a one-line note.
pub fn one(notes: &str) -> Value {
    review(notes)["proposals"][0].clone()
}
pub fn read(v: &Value) -> Value {
    serde_json::from_slice(&std::fs::read(v.as_str().unwrap()).unwrap()).unwrap()
}
/// The ids of all edits that no other note speaks against, as a person who says yes to each of them would send.
pub fn each(review: &Value) -> Value {
    review["proposals"].as_array().unwrap().iter().filter(|p| p["status"] == "ready" && p["conflicts_with"] == json!([])).map(|p| p["id"].clone()).collect()
}
pub fn set(m: &mut Value, list: &str, id: &str, key: &str, value: Value) {
    m[list].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == id).unwrap()[key] = value;
}
/// Notes read and then applied. Gives the review, the result and the words of the report.
pub fn go(m: &Value, notes: &str, extra: Value) -> (Value, Value, String) {
    let r = review_of(m, notes);
    let dir = tempfile::tempdir().unwrap();
    let mut config = json!({"movie": m, "review": r});
    config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let mut done = run_in("apply-notes", dir.path(), &config).unwrap();
    let report = std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap();
    done["movie"] = read(&done["movie"]);
    (r, done, report)
}
/// The edit of this note waits for its own yes, alone or among others, and says this in every place.
pub fn waits(m: &Value, note: &str, says: &str) {
    let line = format!("What it does: {says}\n");
    for more in ["", "\nSkip note 1", "\nExposure +0.2 on shot 9\nSkip note 1"] {
        let (r, done, report) = go(m, &format!("{note}{more}"), json!({"approve": "all"}));
        let (p, w) = (&r["proposals"][0], &done["waiting"][0]);
        assert_eq!((&p["status"], &w["id"], &done["movie"]), (&json!("ready"), &json!("1"), m), "{note}{more}: {p}");
        assert_eq!((&p["check"]["goes"], &w["check"]["goes"]), (&json!(says), &json!(says)), "{note}{more}");
        assert!(report.contains(&line), "{report}");
    }
    let (_, done, report) = go(m, note, json!({"approve": ["1"]}));
    assert_eq!((&done["applied"], &done["changes"][0]["goes"], done["movie"] == *m), (&json!(["1"]), &json!(says), false), "{note}");
    assert!(report.contains(&line), "{report}");
}
/// The volume of a clip on one of its own frames, from straight lines between its points, or steps where they are held.
pub fn gain(c: &Value, f: i64) -> f64 {
    let k: Vec<(i64, f64, bool)> = c["keys"]["gain"].as_array().into_iter().flatten().map(|k| (k["frame"].as_i64().unwrap(), k["value"].as_f64().unwrap(), k["ease"] == "hold")).collect();
    match k.iter().position(|x| x.0 >= f) {
        _ if k.is_empty() => c["gain"].as_f64().unwrap(),
        None => k[k.len() - 1].1,
        Some(0) => k[0].1,
        Some(i) if k[i - 1].2 && f < k[i].0 => k[i - 1].1,
        Some(i) => k[i - 1].1 + (k[i].1 - k[i - 1].1) * (f - k[i - 1].0) as f64 / (k[i].0 - k[i - 1].0) as f64,
    }
}
/// The volume of a clip on a frame of the movie.
pub fn level(movie: &Value, id: &str, frame: i64) -> f64 {
    let c = movie["clips"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap();
    gain(c, frame - c["at"].as_i64().unwrap())
}
