//! Run with: cargo build --release --examples; cargo test --release --test speed -- --ignored --nocapture
mod common;
use common::*;
use serde_json::json;
use std::{fs, time::Instant};

#[test]
#[ignore = "takes about a minute"]
fn a_realistic_release() {
    let mut w = World::new();
    let zip = w.dir.path().join("large.zip");
    let (files, bytes) = pack("large", &zip, &[pretend_app().to_str().unwrap(), "1.1.0", "600", "3000"]);
    w.publish_zip("1.1.0", "stable", &zip, files, bytes);
    println!("{files} files, {} MB, archive {} MB", bytes >> 20, fs::metadata(&zip).unwrap().len() >> 20);
    let begin = Instant::now();
    let r = w.job("update_download", json!({}));
    println!("download and stage: {:?}\n{r}", begin.elapsed());
    assert_eq!(r["state"], "ready");
    let time = |what: &str| {
        let begin = Instant::now();
        assert!(w.launcher().status().unwrap().success());
        println!("{what}: {:?}", begin.elapsed());
        w.wait_closed();
    };
    time("start that switches, with every file checked");
    assert!(w.started().last().unwrap().starts_with("1.1.0"));
    (0..5).for_each(|_| time("normal start"));
}
