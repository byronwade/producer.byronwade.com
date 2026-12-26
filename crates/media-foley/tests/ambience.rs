mod common;
use common::*;
use serde_json::json;

const SCENES: [&str; 6] = ["room", "wind", "rain", "air", "traffic", "surf"];

#[test]
fn every_bed_loops_holds_its_level_and_sounds_different() {
    let d = tempfile::tempdir().unwrap();
    let mut shapes = Vec::new();
    for scene in SCENES {
        let r = good(job("ambience", &d.path().join(scene), json!({"scene": scene, "length": 40, "level_db": -30})));
        let x = sound(r["output"].as_str().unwrap().as_ref(), 2);
        assert_eq!(x[0].len(), 40 * RATE);
        let level = decibels(((rms(&x[0]).powi(2) + rms(&x[1]).powi(2)) / 2.).sqrt());
        let join = seam(&twice(&x[0]), x[0].len()).max(seam(&twice(&x[1]), x[1].len()));
        let repeat = repeats(&x[0], 12 * RATE);
        let apart = x[0].iter().zip(&x[1]).map(|(a, b)| (a * b) as f64).sum::<f64>() / x[0].len() as f64 / rms(&x[0]) / rms(&x[1]);
        println!("{scene}: {level:.2} dB, loop point {join:.1} deviations, strongest repeat {repeat:.3}, sides alike {apart:.2}, peak {}", r["layers"][0]["peak_db"]);
        assert!((level + 30.).abs() < 0.1 && join < 4.5 && repeat < 0.5 && apart < 0.95);
        let t = thirds(&x[0]);
        let mean = t.iter().map(|b| b.1).sum::<f64>() / t.len() as f64;
        shapes.push(t.iter().map(|b| b.1 - mean).collect::<Vec<_>>());
    }
    for i in 0..shapes.len() {
        for j in 0..i {
            let gap = shapes[i].iter().zip(&shapes[j]).map(|(a, b)| (a - b).abs()).sum::<f64>() / 26.;
            assert!(gap > 1.5, "{} and {} sound too alike: {gap:.2} dB", SCENES[i], SCENES[j]);
        }
    }
}

#[test]
fn a_description_makes_layers_that_add_up() {
    let d = tempfile::tempdir().unwrap();
    let get = |name: &str, seed: u32| good(job("ambience", &d.path().join(name), json!({"description": "heavy rain on a distant city street, purple", "length": 8, "seed": seed})));
    let r = get("a", 1);
    assert_eq!(r["layers"].as_array().unwrap().iter().map(|l| l["scene"].as_str().unwrap()).collect::<Vec<_>>(), ["rain", "traffic"]);
    println!("{}", r["ignored_words"]);
    assert!(r["ignored_words"].as_array().unwrap().contains(&json!("purple")));
    let mix = sound(r["output"].as_str().unwrap().as_ref(), 2);
    let parts: Vec<_> = r["layers"].as_array().unwrap().iter().map(|l| sound(l["output"].as_str().unwrap().as_ref(), 2)).collect();
    let worst = (0..mix[0].len()).map(|i| (mix[0][i] - parts[0][0][i] - parts[1][0][i]).abs()).fold(0., f32::max);
    assert!(worst < 1e-6, "{worst}");
    let bytes = |r: &serde_json::Value| std::fs::read(r["output"].as_str().unwrap()).unwrap();
    assert!(bytes(&r) == bytes(&get("b", 1)) && bytes(&r) != bytes(&get("c", 2)));
}

#[test]
fn strength_changes_the_sound() {
    let d = tempfile::tempdir().unwrap();
    // At one level, heavier rain is denser: its short peaks stand out less.
    let crest = |s: f64| {
        let r = good(job("ambience", &d.path().join(s.to_string()), json!({"scene": "rain", "strength": s, "length": 10})));
        let l = &r["layers"][0];
        l["peak_db"].as_f64().unwrap() - l["rms_db"].as_f64().unwrap()
    };
    let (light, heavy) = (crest(0.), crest(1.));
    println!("rain peaks over average: light {light:.1} dB, heavy {heavy:.1} dB");
    assert!(light > heavy + 3.);
}

#[test]
fn refuses_unknown_scenes() {
    let d = tempfile::tempdir().unwrap();
    let run = |n: &str, c| job("ambience", &d.path().join(n), c);
    refused(&run("a", json!({"scene": "jungle"})), "scene must be one of");
    refused(&run("b", json!({"description": "a purple elephant"})), "No known scene");
    refused(&run("c", json!({})), "Choose one of");
    refused(&run("d", json!({"scene": "rain", "strength": 4})), "strength");
    refused(&run("e", json!({"layers": [{"scene": "rain"}, {"scene": "rain"}]})), "once");
}
