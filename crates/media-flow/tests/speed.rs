//! Speed on realistic sizes. Run in release: cargo test --release --test speed -- --ignored --nocapture
mod common;
use common::*;
use serde_json::json;
use std::{fs, time::Instant};

#[test]
#[ignore]
fn three_hundred_recordings_and_a_long_transcript() {
    let b = Bench::new(&["media-transcript", "media-assemble"]);
    let files: Vec<_> = (0..300).map(|n| b.file(&format!("card/{n}.mov"), &format!("recording {n}"))).collect();
    // One is large, to time the checksum of a real camera file.
    let big = b.home.path().join("card/0.mov");
    let block: Vec<u8> = (0..1 << 24).map(|i: u32| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    let mut f = fs::File::create(&big).unwrap();
    for _ in 0..64 { std::io::Write::write_all(&mut f, &block).unwrap(); }
    drop(f);
    let r = json!({"format": "producer.recipe/1", "id": "s", "name": "S", "about": "s", "inputs": {"recordings": {"label": "R", "type": "files", "required": true}},
        "steps": [
            {"id": "listen", "title": "Listen", "engine": "media-assemble", "preset": "selects", "each": {"$": "inputs.recordings"}, "settings": {"takes": [{"file": {"$": "item"}}]}, "creates": "x"},
            {"id": "join", "title": "Join", "engine": "media-transcript", "preset": "search", "settings": {"query": "a", "transcripts": {"$each": {"$": "steps.listen"}, "do": {"$": "it.item"}}}, "creates": "x"}],
        "results": [{"label": "Hits", "from": {"$": "steps.join.hits"}}]});
    b.behave(json!({"selects": {"give": {"timeline": {"clips": [1]}}}, "search": {"give": {"hits": [1]}}}));
    let clock = Instant::now();
    let first = b.go(&r, &json!({"recordings": files}));
    assert_eq!(first["status"], "finished", "{:#}", first["message"]);
    println!("First run, 301 engine starts and 1 GB of checksums: {:.1} s, of which engines {:.1} s", clock.elapsed().as_secs_f64(), first["engine_seconds"]);
    let clock = Instant::now();
    let again = b.again();
    assert_eq!((state(&again, "listen"), &again["checksum_bytes"]), ("kept", &json!(0)));
    println!("Nothing changed: {} ms", clock.elapsed().as_millis());
    let clock = Instant::now();
    let plan = b.job("flow-plan", b.ask(json!({"recipe": r, "inputs": {"recordings": files}})));
    assert_eq!(state(&plan, "join"), "kept");
    println!("Plan: {} ms", clock.elapsed().as_millis());
}
