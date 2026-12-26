mod common;
use common::*;
use serde_json::{json, Value};
use std::process::Command;

/// Loudness and true peak as FFmpeg measures them.
fn measured(path: &std::path::Path) -> (f64, f64) {
    let out = Command::new("ffmpeg").args(["-hide_banner", "-i"]).arg(path).args(["-af", "ebur128=peak=true:framelog=quiet", "-f", "null", "-"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let read = |name: &str| text.rsplit(name).next().unwrap().split_whitespace().next().unwrap().parse().unwrap();
    (read("I:"), read("Peak:"))
}
fn film(score: Value) -> Value {
    let mut f = small();
    f["score"] = score;
    f["shots"].as_array_mut().unwrap().iter_mut().for_each(|s| s["bars"] = 2.into());
    f
}

#[test]
fn versions_differ_keep_their_stems_and_carry_a_record() {
    let room = Room::new();
    let out = room.folder("a");
    let made = job("codefilm_score", &out, json!({ "film": film(json!({ "mood": "bold" })), "versions": 2 })).unwrap();
    let mut mixes = Vec::new();
    for v in made["versions"].as_array().unwrap() {
        let folder = out.join(v["folder"].as_str().unwrap());
        let mix = wav(&folder.join("mix.wav"));
        assert_eq!(mix.len(), 12 * 48000 * 2);
        let mut sum = vec![0.; mix.len()];
        for name in media_codefilm::score::STEMS {
            let stem = wav(&folder.join(format!("{name}.wav")));
            assert!(stem.iter().any(|v| v.abs() > 0.003), "{name} is silent");
            sum.iter_mut().zip(&stem).for_each(|(a, b)| *a += b);
        }
        let worst = sum.iter().zip(&mix).map(|(a, b)| (a - b).abs()).fold(0., f64::max);
        assert!(worst < 2e-6, "stems miss the mix by {worst}");
        let (loud, peak) = measured(&folder.join("mix.wav"));
        assert!((loud + 14.).abs() <= 0.3 && peak <= -1., "{loud} LUFS, {peak} dB");
        // It ends in silence and never clicks at the ends.
        assert!(mix[..8].iter().chain(&mix[mix.len() - 8..]).all(|v| v.abs() < 0.001));
        let record: Value = serde_json::from_slice(&std::fs::read(folder.join("score.json")).unwrap()).unwrap();
        assert_eq!(record["files"].as_object().unwrap().len(), 7);
        assert_eq!(record["files"]["mix.wav"], media_codefilm::plan::hash(&std::fs::read(folder.join("mix.wav")).unwrap()));
        assert_eq!(record["cuts"], json!([4.0, 8.0]));
        mixes.push(mix);
    }
    let differ = mixes[0].iter().zip(&mixes[1]).map(|(a, b)| (a - b).abs()).sum::<f64>() / mixes[0].len() as f64;
    assert!(differ > 0.01, "the versions are nearly the same: {differ}");
    // The same seed gives the same file, and an earlier version is never written over.
    let again = job("codefilm_score", &room.folder("b"), json!({ "film": film(json!({ "mood": "bold" })), "versions": 1 })).unwrap();
    assert_eq!(again["versions"][0]["files"], made["versions"][0]["files"]);
    assert!(job("codefilm_score", &out, json!({ "film": film(json!({ "mood": "bold" })), "versions": 1 })).unwrap_err().contains("already holds"));
}

#[test]
fn loudness_follows_the_setting_in_every_mood() {
    let room = Room::new();
    for (mood, target) in [("calm", -23.), ("bright", -16.), ("tense", -14.), ("wonder", -11.)] {
        let out = room.folder(mood);
        job("codefilm_score", &out, json!({ "film": film(json!({ "mood": mood, "loudness": target })), "versions": 1 })).unwrap();
        let (loud, peak) = measured(&out.join("version-1/mix.wav"));
        assert!((loud - target).abs() <= 0.5 && peak <= -1., "{mood}: {loud} LUFS for {target}, {peak} dB");
    }
}

#[test]
fn effects_land_with_the_picture() {
    let room = Room::new();
    let out = room.folder("a");
    let mut f = film(json!({ "mood": "calm" }));
    f["shots"][1]["join"] = Value::Null;
    job("codefilm_score", &out, json!({ "film": f, "versions": 1 })).unwrap();
    let sound = wav(&out.join("version-1/effects.wav"));
    let power = |from: f64, to: f64| sound[(from * 96000.) as usize..(to * 96000.) as usize].iter().map(|v| v * v).sum::<f64>();
    // The end card's thud belongs to the cut at 8 seconds.
    let (before, after) = (power(7.95, 7.998), power(8., 8.048));
    assert!(after > before * 20., "before {before}, after {after}");
    // With effects at zero that stem is silent and the music is still there.
    let out = room.folder("b");
    f["score"]["effects"] = 0.into();
    job("codefilm_score", &out, json!({ "film": f, "versions": 1 })).unwrap();
    assert!(wav(&out.join("version-1/effects.wav")).iter().all(|v| *v == 0.) && wav(&out.join("version-1/mix.wav")).iter().any(|v| v.abs() > 0.1));
}

#[test]
fn eight_versions_are_eight_different_pieces() {
    let room = Room::new();
    const NAMES: [&str; 12] = ["C", "C sharp", "D", "E flat", "E", "F", "F sharp", "G", "A flat", "A", "B flat", "B"];
    let place = |name: &str| NAMES.iter().position(|n| *n == name).unwrap() as i32;
    let shots: Vec<_> = (0..10).map(|i| json!({ "id": i.to_string(), "recipe": "type", "bars": 1, "settings": { "lines": [i.to_string()] } })).collect();
    for mood in ["calm", "bright"] {
        let film = json!({ "title": "Ten", "fps": 12, "format": { "width": 240, "height": 240 }, "tempo": 80, "score": { "mood": mood }, "shots": shots });
        let made = job("codefilm_score", &room.folder(mood), json!({ "film": film, "versions": 8 })).unwrap();
        let versions = made["versions"].as_array().unwrap();
        // Chords counted from the home note, so the same piece in another key counts as the same piece.
        let chords: Vec<Vec<(i32, bool)>> = versions.iter().map(|v| {
            let home = place(v["key"].as_str().unwrap().rsplit_once(' ').unwrap().0);
            v["chords"].as_array().unwrap().iter().map(|c| { let c = c["chord"].as_str().unwrap(); ((place(c.trim_end_matches(" minor")) - home).rem_euclid(12), c.ends_with("minor")) }).collect()
        }).collect();
        for a in 0..8 {
            for b in 0..a {
                let shape = |i: usize| (&versions[i]["sections"], &versions[i]["led_by"]);
                assert!(chords[a] != chords[b] || shape(a) != shape(b), "{mood}: versions {} and {} are the same piece", b + 1, a + 1);
                // The same loop begun at another chord is still the same loop.
                let turned = (0..4).any(|k| (0..4).all(|n| chords[a][n] == chords[b][(n + k) % 4]));
                assert!(a > 5 || !turned, "{mood}: versions {} and {} share their chords", b + 1, a + 1);
            }
        }
        assert!(versions.iter().any(|v| v["sections"] != versions[0]["sections"]));
        // The seed alone brings a version back.
        let mut again = film.clone();
        again["score"]["seed"] = versions[4]["seed"].clone();
        let one = job("codefilm_score", &room.folder(&format!("{mood} again")), json!({ "film": again, "versions": 1 })).unwrap();
        assert_eq!(one["versions"][0]["files"], versions[4]["files"]);
        assert!(versions[0]["usage"]["terms"].as_str().unwrap().starts_with("Not set"));
    }
}

#[test]
fn a_sound_too_short_to_measure_says_so() {
    let room = Room::new();
    let film = json!({ "title": "Blink", "fps": 30, "format": { "width": 240, "height": 240 }, "tempo": 100, "shots": [{ "id": "a", "recipe": "type", "bars": 0.125, "settings": { "lines": ["A"] } }] });
    let out = room.folder("a");
    let v = job("codefilm_score", &out, json!({ "film": film, "versions": 1 })).unwrap()["versions"][0].clone();
    assert_eq!((&v["loudness_lufs"], &v["loudness_note"]), (&Value::Null, &json!("Too short to measure")));
    // It is not blown up to make a number either.
    let mix = wav(&out.join("version-1/mix.wav"));
    let level = (mix.iter().map(|v| v * v).sum::<f64>() / mix.len() as f64).sqrt();
    assert!(level > 0.005 && level < 0.3, "{level}");
}
