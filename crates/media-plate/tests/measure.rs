//! A table of how well every kind of shot comes out. Slow, so it runs only when asked for:
//! cargo test --release --test measure -- --ignored --nocapture
mod common;
use common::*;
use serde_json::json;

pub fn films() -> Vec<(&'static str, Film)> {
    let f = Film::new;
    vec![
        ("still", f(STILL)),
        ("pan", f(PAN)),
        ("zoom", f(ZOOM)),
        ("handheld", f(HAND)),
        ("light", Film { light: |t| (0.75 + 0.5 * t as f32, 0.25 * (t as f32 * 9.).sin()), ..f(HAND) }),
        ("slides", Film { back: Back::Slides, ..f(STILL) }),
        ("deep", Film { back: Back::Deep, ..f(PAN) }),
        ("water", Film { back: Back::Water, ..f(STILL) }),
        ("passer", Film { passer: Some(|t| (0.95 - 0.9 * t, 0.6)), ..f(HAND) }),
        ("parked", Film { object: |t| Some((0.42 + 0.05 * t, 0.58)), ..f(STILL) }),
    ]
}

#[test]
#[ignore = "a table to read, not a check"]
fn table() {
    let only = std::env::var("PLATE_ONLY").unwrap_or_default();
    println!("{:9} {:>6} {:>6} {:>6} {:>6} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>8} {:>7}", "shot", "dB", "floor", "off", "slow", "flick", "floor", "filled", "doubt", "empty", "hidden", "invented", "missed");
    for (name, film) in films() {
        if !only.is_empty() && !only.split(',').any(|o| o == name) {
            continue;
        }
        let d = Dir::new(name);
        film.save(&d);
        let _ = std::fs::remove_dir_all(d.at("out"));
        let r = ok("plate", &d.at("out"), json!({"file": d.at("shot.mov"), "mask": d.at("mask.mov")}));
        let s = score(&film, &d, &r);
        println!("{name:9} {:6.2} {:6.2} {:6.2} {:6.2} {:7.2} {:7.2} {:7.3} {:7.3} {:7.3} {:7} {:8} {:7}  check {}", s.db, s.floor_db, s.off, s.slow, s.flicker, s.flicker_floor, s.filled, s.doubt, s.empty, s.hidden, s.invented, s.missed,
            r["check"]["findings"].as_array().unwrap().iter().map(|f| f["what"].as_str().unwrap()).collect::<Vec<_>>().join(", "));
    }
}

/// Full HD, handheld. Prints wall time, which other work on the computer can only make longer.
#[test]
#[ignore = "a speed to read, not a check"]
fn speed() {
    let d = Dir::new("speed");
    let film = Film { w: 1920, h: 1080, ..Film::new(HAND) };
    film.save(&d);
    for (preset, mask) in [("plate", "mask.mov"), ("matte-refine", "rough.mov")] {
        let out = d.at(preset);
        let _ = std::fs::remove_dir_all(&out);
        let clock = std::time::Instant::now();
        let r = ok(preset, &out, json!({"file": d.at("shot.mov"), "mask": d.at(mask)}));
        let wall = clock.elapsed().as_secs_f64();
        println!("{preset}: {} pictures in {wall:.1} s, {:.2} a second, {}", film.n, film.n as f64 / wall, r["seconds_by_step"]);
        if preset == "plate" {
            println!("{:?}", score(&film, &d, &r));
        }
    }
}
