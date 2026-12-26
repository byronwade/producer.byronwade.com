//! Speed on realistic sizes. Run in release, one at a time.
mod common;
use common::{paint::*, *};
use media_find::store::{pack, Frame};
use serde_json::json;
use std::time::Instant;

#[test]
#[ignore = "needs PRODUCER_VISION_MODEL and PRODUCER_ONNXRUNTIME; writes about 600 MB"]
fn searches_200_000_pictures() {
    let b = Bench::new();
    colored(&b.footage("seed.mp4"), &["red"], 1.);
    // Real files for the results to point at, then their stored pictures are replaced
    // and each counts as different footage.
    for i in 1..400 { std::fs::copy(b.footage("seed.mp4"), b.footage(&format!("clip{i:03}.mp4"))).unwrap(); }
    b.real("find-index", json!({"paths": "footage"}));
    let mut db = rusqlite::Connection::open(database(&b.index)).unwrap();
    let mut r = Rng(3);
    // One stored view for each frame, as with small_things off, then five, as usual.
    for views in [1, 5] {
    let t = db.transaction().unwrap();
    for id in 1..=400 {
        let mut blob = Vec::new();
        for i in 0..500 {
            for _ in 0..views {
            let mut v: Vec<f32> = (0..512).map(|_| r.range(-1., 1.)).collect();
            let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.iter_mut().for_each(|x| *x /= length);
            let at = i as f64 * 4.;
            pack(&mut blob, &Frame { time: at, number: i * 120, start: at, end: at + 4., usual: 0., spread: 0.0129 }, &v);
            }
        }
        assert_eq!(t.execute("UPDATE clips SET count=?, frames=?, hash=id WHERE id=?", rusqlite::params![500 * views, blob, id]).unwrap(), 1);
    }
    t.commit().unwrap();
    println!("200,000 frames, {views} view(s) each: index file {} MB", std::fs::metadata(database(&b.index)).unwrap().len() / 1_000_000);
    for threads in [1, 4, 4, 4] {
        let begun = Instant::now();
        let r = b.real("find-search", json!({"query": "a sailboat on the sea", "threads": threads}));
        assert_eq!(r["searched_pictures"], 200_000 * views);
        println!("{threads} threads: whole program {:.2} s, prepare {} s, search {} s", begun.elapsed().as_secs_f64(), r["prepare_seconds"], r["search_seconds"]);
    }
    let words = ["boat", "car", "tree", "piano", "river", "castle", "bread", "horse", "ladder", "garden"];
    let lines: Vec<_> = (0..100).map(|i| json!({"text": format!("The {} stood beside a {}", words[i % 10], words[i / 10]), "start": i * 4, "end": i * 4 + 4})).collect();
    let r = b.real("find-suggest", json!({"lines": lines}));
    println!("suggest: {} lines, {} phrases, {} s", lines.len(), r["searched_phrases"], r["seconds"]);
    }
}

/// Twenty minutes of 1080p, made by repeating a 24-second cut 50 times without encoding it again.
#[test]
#[ignore = "needs PRODUCER_VISION_MODEL and PRODUCER_ONNXRUNTIME; takes minutes"]
fn indexes_long_footage() {
    let b = Bench::new();
    let short = b.dir.path().join("short.mp4");
    let graph = "mandelbrot=s=1920x1080:r=30:start_scale=0.4,trim=0:7,setpts=PTS-STARTPTS,format=yuv420p[a];testsrc2=s=1920x1080:r=30:d=6,format=yuv420p[b];\
        gradients=s=1920x1080:r=30:d=8:speed=0.05:seed=4,format=yuv420p[c];smptehdbars=s=1920x1080:r=30:d=3,format=yuv420p[d];[a][b][c][d]concat=n=4,noise=alls=6:allf=t";
    ffmpeg(&["-filter_complex", graph, "-c:v", "libx264", "-preset", "superfast", "-b:v", "8M", "-g", "60"], &short);
    ffmpeg(&["-stream_loop", "49", "-i", short.to_str().unwrap(), "-c", "copy"], &b.footage("long.mp4"));
    let size = std::fs::metadata(b.footage("long.mp4")).unwrap().len() / 1_000_000;
    for detail in ["quick", "normal"] {
        let r = b.real("find-index", json!({"paths": "footage", "detail": detail}));
        let seconds = r["seconds"].as_f64().unwrap();
        println!("{detail}: 1200 s of 1080p30 ({size} MB) in {seconds} s, {:.0} times real time, {} pictures, index {} bytes", 1200. / seconds, r["new_pictures"], r["index_bytes"]);
        assert_eq!(r["looked_at"], 1);
    }
    let r = b.real("find-index", json!({"paths": "footage"}));
    println!("again, unchanged: {} s", r["seconds"]);
    assert_eq!(r["unchanged"], 1);
}
