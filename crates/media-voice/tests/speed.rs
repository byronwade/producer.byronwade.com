//! Ten minutes of 48 kHz stereo. Run with: cargo test --release --test speed -- --ignored --nocapture --test-threads=1
mod common;
use common::*;
use serde_json::json;

#[test]
#[ignore]
fn ten_minutes() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("Zira");
    let (wet, _) = room(x, 0.6, 3., 5);
    let noisy = add(&wet, &fan(x.len(), 2), 20.);
    let (v, m) = (d.path().join("voice.wav"), d.path().join("music.wav"));
    save(&v, &(0..RATE * 600).flat_map(|i| [noisy[i % x.len()], noisy[(i + 40) % x.len()]]).collect::<Vec<_>>(), 2);
    ffmpeg(&["-f", "lavfi", "-i", "aevalsrc='0.2*sin(1400*t)|0.2*sin(1700*t)':d=600:s=48000"], &m);
    for (name, config) in [("cleanup", json!({"file": v})), ("mix", json!({"tracks": [{"file": v, "role": "voice"}, {"file": m, "role": "music"}]}))] {
        let from = std::time::Instant::now();
        let r = job(name, &d.path().join(name), config);
        assert!(r["error"].is_null(), "{r}");
        println!("{name}: 600 s of stereo in {:.1} s", from.elapsed().as_secs_f64());
    }
}
