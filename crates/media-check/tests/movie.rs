//! The story check on a real Studio movie: Studio's renderer draws it, and each source file has its own transcript.
mod common;
use common::{stage::*, *};
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, path::Path};

/// One scene as a movie with a source file for each take.
fn film(dir: &Path, s: &Story) -> (Film, Value) {
    let mut film = Film::new(dir, W as u32, H as u32, "24");
    let mut long: BTreeMap<&str, (&Take, f32)> = BTreeMap::new();
    for p in &s.pieces {
        let e = long.entry(&p.name).or_insert((&p.take, 0.));
        e.1 = e.1.max(p.start + p.seconds + 0.3);
    }
    for (name, (take, seconds)) in long {
        let silent = dir.join(format!("silent-{name}.mp4"));
        record(take, seconds, &silent);
        let file = dir.join(format!("{}.mp4", name.trim_end_matches(".mov")));
        ffmpeg(&["-i", silent.to_str().unwrap(), "-f", "lavfi", "-i", "sine=300:sample_rate=48000", "-c:v", "copy", "-c:a", "aac", "-shortest", file.to_str().unwrap()]);
        film.asset(name.trim_end_matches(".mov"), &file);
    }
    let (mut at, mut labels, mut said) = (0, Map::new(), Map::new());
    for (i, p) in s.pieces.iter().enumerate() {
        let n = (p.seconds * 24.).round() as i64;
        film.clip(json!({"id": format!("c{i}"), "kind": "video", "asset": p.name.trim_end_matches(".mov"), "track": "v", "at": at, "n": n, "src": (p.start * 24.).round() / 24.}));
        labels.insert(format!("c{i}"), json!({"scene": (p.scene + 1).to_string(), "shot": p.shot}));
        if let Some(t) = &p.title {
            film.clip(json!({"id": format!("t{i}"), "kind": "title", "track": "x", "at": at, "n": n, "text": t, "x": 0, "y": 290, "w": 400, "h": 60, "size": 30}));
        }
        let words: Vec<&str> = p.says.iter().flat_map(|l| l.split_whitespace()).collect();
        let step = (p.seconds as f64 - 0.3) / words.len().max(1) as f64;
        let rows = said.entry(p.name.trim_end_matches(".mov").to_string()).or_insert_with(|| json!({"words": []}))["words"].as_array_mut().unwrap();
        rows.extend(words.iter().enumerate().map(|(k, w)| { let t = p.start as f64 + 0.15 + k as f64 * step; json!({"text": w, "start": t, "end": t + step * 0.9}) }));
        at += n;
    }
    let mut settings = film.settings();
    settings["script"] = s.script.clone();
    settings["labels"] = labels.into();
    settings["transcripts"] = said.into();
    (film, settings)
}

fn one_scene(seed: u64) -> Story {
    let mut s = story(&mut Dice(seed));
    s.pieces.truncate(5);
    s.script["scenes"].as_array_mut().unwrap().truncate(1);
    s
}

fn told(r: &Value) -> Vec<&str> {
    r["flags"].as_array().unwrap().iter().map(|f| f["message"].as_str().unwrap()).collect()
}

#[test]
fn a_real_movie_without_a_fault_is_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let (film, settings) = film(dir.path(), &one_scene(7001));
    let before: Vec<Vec<u8>> = film.entries.iter().map(|e| std::fs::read(e["path"].as_str().unwrap()).unwrap()).collect();
    let out = dir.path().join("out");
    let r = check("story-check", &out, &settings).unwrap();
    println!("{:#?} {}", told(&r), r["checks"]);
    assert!(r["flags"].as_array().unwrap().is_empty());
    // One scene has no order to check, and the result says so.
    for (name, c) in r["checks"].as_object().unwrap() { assert_eq!(c["result"], if name == "scene_order" { "not checked" } else { "nothing found" }) }
    assert_eq!((r["edit"]["shots"].as_u64(), r["edit"]["titles"].as_u64()), (Some(5), Some(1)));
    assert!(r["original_preserved"] == true && r["edit"]["words_heard"].as_u64().unwrap() > 20);
    for (e, b) in film.entries.iter().zip(before) { assert!(std::fs::read(e["path"].as_str().unwrap()).unwrap() == b) }
    // A second run into the same folder is refused and changes nothing.
    let receipt = std::fs::read(out.join("receipt.json")).unwrap();
    assert!(check("story-check", &out, &settings).is_err());
    assert_eq!(std::fs::read(out.join("receipt.json")).unwrap(), receipt);
}

#[test]
fn a_real_movie_with_faults_names_each_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = one_scene(7002);
    let card = s.pieces[0].title.clone().unwrap();
    // One letter doubled in the title, a line nobody says, and a sign that has another text and color.
    s.pieces[0].title = Some(format!("{}{}", card, card.chars().last().unwrap()));
    let lost = s.script["scenes"][0]["elements"].as_array().unwrap().iter().filter(|e| e["kind"] == "dialogue" && e["text"].as_str().unwrap().len() > 20).nth(2).unwrap()["text"].clone();
    s.pieces[3].says.clear();
    let sign = s.pieces[4].take.props[2];
    s.pieces[4].take.props[2].color = sign.color.map(|c| if c > 0.5 { c - 0.45 } else { c + 0.45 });
    s.pieces[4].name = "changed.mov".into();
    let (_, mut settings) = film(dir.path(), &s);
    let starts: Vec<f64> = s.pieces.iter().scan(0., |t, p| { let a = *t; *t += (p.seconds as f64 * 24.).round() / 24.; Some(a) }).collect();
    let area = json!([sign.at.0 / W as f32, sign.at.1 / H as f32, sign.size.0 / W as f32, sign.size.1 / H as f32]);
    let signs = [(2, "OPEN"), (4, "CLOSED")].map(|(k, t)| json!({"text": t, "start": starts[k] + 0.1, "end": starts[k] + 1.5, "confidence": 0.95, "box": area}));
    settings["screen_text"] = json!({"text": signs});
    let r = check("story-check", &dir.path().join("out"), &settings).unwrap();
    println!("{:#?}", told(&r));
    let flags = r["flags"].as_array().unwrap();
    let kinds: Vec<&str> = flags.iter().map(|f| f["check"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["titles", "missing_lines", "continuity"]);
    assert_eq!(flags[1]["script"]["text"], lost);
    assert_eq!(flags[2]["measured"]["kind"], "text");
    assert!(flags[2]["message"].as_str().unwrap().contains("CLOSED"));
    for f in flags { for e in f["evidence"].as_array().unwrap() { assert!(Path::new(e["picture"].as_str().unwrap()).is_file()) } }
}

#[test]
fn a_reference_picture_finds_the_shot_or_its_absence() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Dice(7003);
    let s = story(&mut d);
    let still = |k: usize, name: &str| {
        let (video, picture) = (dir.path().join(format!("{name}.mp4")), dir.path().join(format!("{name}.png")));
        record(&s.pieces[k].take, 0.5, &video);
        ffmpeg(&["-i", video.to_str().unwrap(), "-frames:v", "1", picture.to_str().unwrap()]);
        picture
    };
    let (there, gone) = (still(1, "there"), still(6, "gone"));
    // Only the first scene is in the edit, and no clip has a name.
    let r = reel(&s.pieces[..5], &dir.path().join("edit.mp4"), &mut d);
    let cuts: Vec<Value> = r.cuts.iter().map(|c| json!({"start": c["start"], "end": c["end"]})).collect();
    let brief = json!({"shots": [{"id": "P1", "reference": [there]}, {"id": "P2", "reference": [gone]}]});
    let r = check("story-check", &dir.path().join("out"), &json!({"video": r.file, "cuts": cuts, "script": brief, "checks": ["missing_shots"]})).unwrap();
    println!("{:#?} {}", told(&r), r["checks"]);
    assert_eq!(r["flags"].as_array().unwrap().len(), 1);
    assert_eq!(r["flags"][0]["script"]["shot"], "P2");
}
