//! cargo test --release --test speed -- --ignored --nocapture
mod common;
use common::*;
use serde_json::json;
use std::time::Instant;

/// One minute of 1080p, 1800 frames: a drawn six-second scene played ten times.
#[test]
#[ignore = "takes about a minute"]
fn a_minute_of_1080p() {
    let d = tempfile::tempdir().unwrap();
    let (once, src) = (d.path().join("once.mp4"), d.path().join("minute.mp4"));
    let at = |t: f64| Thing::new(Kind::Person(1), 320. + 200. * (t * std::f64::consts::TAU / 6.).sin(), 190., 150.);
    film(&once, 180, "1920x1080", |t| Moment::new(1, vec![at(t)]));
    ffmpeg(&["-stream_loop", "9", "-i", once.to_str().unwrap(), "-c", "copy"], &src);
    let timed = |preset: &str, name: &str, config| {
        let start = Instant::now();
        let r = job(preset, &d.path().join(name), config);
        assert!(r["error"].is_null(), "{r}");
        let took = start.elapsed().as_secs_f64();
        println!("{name}: {took:.1} s for {} frames, {:.0} frames a second", r["frames"], r["frames"].as_f64().unwrap() / took);
        r
    };
    let start = Instant::now();
    ffmpeg(&["-i", src.to_str().unwrap(), "-f", "null"], std::path::Path::new("-"));
    println!("FFmpeg only reading the file with two threads: {:.1} s", start.elapsed().as_secs_f64());
    let t = timed("track", "track", json!({"file": src, "box": boxed(at(0.).rect())}));
    assert!(t["found"].as_f64().unwrap() / t["frames"].as_f64().unwrap() > 0.99);
    let track = d.path().join("track/receipt.json");
    timed("reframe", "plan from a track", json!({"file": src, "track": track, "render": false}));
    timed("reframe", "plan without a subject", json!({"file": src, "render": false}));
    timed("reframe", "9x16 fill to 1080x1920", json!({"file": src, "track": track}));
    timed("reframe", "9x16 fit to 1080x1920", json!({"file": src, "mode": "fit"}));
}
