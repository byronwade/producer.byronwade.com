//! The whole job: it stops for a person, keeps what the person did, and only then makes a final clip.
mod common;
use common::*;
use serde_json::{json, Value};

fn film() -> Film {
    Film { w: 480, h: 270, n: 24, ..Film::new(HAND) }
}

#[test]
fn it_stops_for_review_and_approves_only_what_was_shown() {
    let d = Dir::new("job");
    let f = film();
    f.save(&d);
    let r = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "mask": d.at("rough.mov"), "plate": {"grow": 5}}));
    assert_eq!(r["state"], "ready_for_review");
    assert!(!d.at("a").join("final.mov").exists());
    let s = score(&f, &d, &r);
    println!("job: {s:?} look at {}", r["look_at"]);
    assert!(s.db > 32. && s.invented == 0, "{s:?}");
    let receipt = d.at("a").join("receipt.json");
    let say = |name: &str, more: Value| {
        let mut c = json!({"previous": receipt, "approve": true});
        more.as_object().unwrap().iter().for_each(|(k, v)| c[k] = v.clone());
        job("cleanup", &d.at(name), c)
    };
    assert!(say("b", json!({}))["error"].as_str().unwrap().contains("shown code does not match"));
    assert!(say("b2", json!({"shown": r["shown"], "plate": {}}))["error"].as_str().unwrap().contains("takes only"));
    let no = say("c", json!({"shown": r["shown"], "approve": false, "note": "a hand is left"}));
    assert_eq!(no["state"], "declined");
    assert_eq!(std::fs::read_dir(d.at("c")).unwrap().count(), 1, "only the receipt");

    // A correction and a new plate. The strokes stay in the job from then on.
    let (x, y) = (f.object)(0.5).unwrap();
    let fix = json!({"time": 0.5, "strokes": [{"mark": "object", "points": [[x + 0.1, y]], "width": 0.02}]});
    let two = ok("cleanup", &d.at("two"), json!({"previous": receipt, "matte": {"corrections": [fix]}}));
    assert_ne!(two["shown"], r["shown"]);
    let three = ok("cleanup", &d.at("three"), json!({"previous": d.at("two").join("receipt.json"), "plate": {"grow": 6}}));
    assert_eq!(three["settings"]["matte"]["corrections"][0]["time"], 0.5);
    assert_eq!(three["settings"]["mask"], r["settings"]["mask"]);

    let yes = say("e", json!({"shown": r["shown"], "accept_unfilled": true}));
    assert_eq!(yes["state"], "approved", "{yes}");
    let clean = std::path::PathBuf::from(r["clean"].as_str().unwrap());
    assert_eq!(std::fs::read(d.at("e").join("final.mov")).unwrap(), std::fs::read(&clean).unwrap());
    // Change one byte of what was reviewed, and the approval no longer counts.
    let mut bytes = std::fs::read(&clean).unwrap();
    let n = bytes.len() / 2;
    bytes[n] ^= 1;
    std::fs::write(&clean, bytes).unwrap();
    assert!(say("g", json!({"shown": r["shown"], "accept_unfilled": true}))["error"].as_str().unwrap().contains("changed after they were made"));
    assert!(!d.at("g").join("final.mov").exists());
}

#[test]
fn an_unfinished_clip_needs_a_second_yes() {
    let d = Dir::new("open");
    Film { object: |_| Some((0.45, 0.58)), n: 12, w: 480, h: 270, ..Film::new(STILL) }.save(&d);
    let r = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov"), "refine": "off"}));
    assert_eq!(r["never_visible_percent"], 100.);
    let ask = json!({"previous": d.at("a").join("receipt.json"), "approve": true, "shown": r["shown"]});
    let no = job("cleanup", &d.at("b"), ask);
    assert!(no["error"].as_str().unwrap().contains("not finished"), "{no}");
}

#[test]
fn a_lost_object_stops_the_job_early() {
    let d = Dir::new("early");
    film().save(&d);
    let rows: Vec<Value> = (0..24).map(|i| json!([i as f64 / 24., 0.4, 0.3, 0.2, 0.5, 0.9, if i > 18 { "lost" } else { "found" }])).collect();
    std::fs::write(d.at("track.json"), json!({"source": d.at("shot.mov"), "fields": [], "frames": rows}).to_string()).unwrap();
    let r = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "mask": d.at("track.json")}));
    assert_eq!(r["state"], "needs_correction");
    assert_eq!(r["mask_lost"][0]["frames"], 5);
    assert!(!d.at("a").join("3-plate").exists());
}

/// Needs the mask tool: set MATTE_ENGINES to the folder that holds media-matte.
#[test]
#[ignore = "needs the media-matte program"]
fn it_tracks_with_the_real_mask_tool() {
    let Some(engines) = std::env::var_os("MATTE_ENGINES") else { panic!("set MATTE_ENGINES to the folder that holds media-matte") };
    let d = Dir::new("real");
    let f = Film { n: 36, ..film() };
    f.save(&d);
    let (x, y) = (f.object)(0.).unwrap();
    let select = json!({"time": 0, "box": {"x": x - 0.075, "y": y - 0.31, "width": 0.15, "height": 0.62}});
    let r = ok("cleanup", &d.at("a"), json!({"file": d.at("shot.mov"), "engines": std::path::Path::new(&engines), "go_on": true, "track": {"select": select}}));
    assert_eq!(r["state"], "ready_for_review");
    let s = score(&f, &d, &r);
    println!("real: {s:?}\nlost {} guessed {} look at {}\nsteps {}", r["mask_lost"], r["mask_guessed"], r["look_at"], r["steps"]);
    // Run again from this one: the track is used again and not made anew.
    let again = ok("cleanup", &d.at("b"), json!({"previous": d.at("a").join("receipt.json"), "plate": {"grow": 6}}));
    assert_eq!(again["steps"][0]["from_earlier_job"], true);
}
