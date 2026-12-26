//! A made-up show of 200 hours. Slow, so it runs only when asked:
//! cargo test --offline --release --test speed -- --ignored --nocapture
//! INDEX_SPEED_DIR keeps the show for another look. INDEX_SPEED_HOURS changes its length.
mod common;
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, process::{Command, Stdio}, time::Instant};

/// Repeatable, and good enough to spread words.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as f64 / (1u64 << 31) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
}

const COMMON: [&str; 24] = ["the", "and", "I", "to", "a", "of", "that", "it", "in", "was", "you", "we", "is", "they", "farm", "so", "but", "people", "know", "time", "my", "house", "day", "work"];
const PEOPLE: [&str; 12] = ["Ada", "Ben", "Cleo", "Dov", "Esme", "Finn", "Gus", "Hana", "Ivo", "June", "Kofi", "Lena"];

/// Words by rank, where the word at rank n is said about 1/n as often as the first, as in real speech.
fn word(d: &mut Dice) -> String {
    let rank = (30_000f64.powf(d.next())) as usize - 1;
    COMMON.get(rank).map(|w| w.to_string()).unwrap_or_else(|| {
        let mut n = rank * 7919 + 13;
        (0..3).map(|_| { let s = format!("{}{}", b"bdfgklmnprstvz"[n % 14] as char, b"aeiou"[n / 14 % 5] as char); n /= 70; s }).collect::<String>() + ["n", "r", "st", "l"][rank % 4]
    })
}

fn recording(dir: &Path, i: usize, d: &mut Dice, extra: &str) -> [(&'static str, String); 3] {
    let source = dir.join(format!("media/tape-{i:03}.mov")).to_string_lossy().into_owned();
    let (mut words, mut segments, mut turns, mut t, mut who) = (vec![], vec![], vec![], 1., 0);
    while words.len() < 9000 {
        let (from, start) = (words.len(), t);
        for k in 0..6 + d.below(14) {
            let mut w = if from == 0 && k == 3 && !extra.is_empty() { extra.to_string() } else { word(d) };
            if k == 5 && d.next() < 0.6 { w += "." }
            words.push(json!({"text": w, "start": (t * 100f64).round() / 100., "end": ((t + 0.25) * 100f64).round() / 100., "confidence": 0.9}));
            t += 0.36;
        }
        segments.push(json!({"text": "", "start": start, "end": t, "words": [from, words.len()]}));
        turns.push(json!({"id": turns.len(), "speaker": (["A", "B", "C", "D"][who]), "start": start - 0.05, "end": t, "uncertainty": 0.1, "overlap": false, "by": "program", "place": "whole"}));
        if d.next() < 0.4 { who = d.below(4) }
        t += 0.4;
    }
    let names: Vec<Value> = ["A", "B", "C", "D"].iter().enumerate().map(|(k, l)| json!({"id": l, "name": (PEOPLE[(i * 5 + k * 3) % 12]), "seconds": 1, "turns": 1})).collect();
    let shots: Vec<Value> = (0..600).map(|k| json!({"start": k as f64 * 6., "end": k as f64 * 6. + 6.})).collect();
    let save = |name: String, v: Value| { let p = dir.join(name); fs::write(&p, v.to_string()).unwrap(); p.to_string_lossy().into_owned() };
    [
        ("transcript", save(format!("t-{i}.json"), json!({"source": source, "duration": 3700., "language": "en", "video": {"rate": [25, 1], "first": 0}, "segments": segments, "words": words, "uncertain_times": []}))),
        ("speakers", save(format!("s-{i}.json"), json!({"format": "producer-speakers-1", "project": "p", "analysis": "a", "revision": 1, "source": source, "reliability": {"level": "clear"}, "speakers": names, "turns": turns, "words": words}))),
        ("shots", save(format!("c-{i}.json"), json!({"preset": "shots", "source": source, "duration": 3700., "boundaries": [], "shots": shots}))),
    ]
}

/// A new process each time, with everything it does: start, open, search, write the receipt.
fn call(dir: &Path, n: &mut usize, preset: &str, config: &Value) -> (f64, Value) {
    *n += 1;
    let begin = Instant::now();
    let mut c = Command::new(env!("CARGO_BIN_EXE_media-index")).arg(preset).arg(dir.join(format!("out-{}-{n}", std::process::id()))).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let out = c.wait_with_output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(out.status.success(), "{v}");
    (begin.elapsed().as_secs_f64() * 1000., v)
}

#[test]
#[ignore]
fn two_hundred_hours() {
    let temp = tempfile::tempdir().unwrap();
    let dir = std::env::var("INDEX_SPEED_DIR").map(Into::into).unwrap_or(temp.path().to_path_buf());
    let hours: usize = std::env::var("INDEX_SPEED_HOURS").ok().and_then(|h| h.parse().ok()).unwrap_or(200);
    fs::create_dir_all(&dir).unwrap();
    let mut d = Dice(7);
    let mut inputs = Vec::new();
    for i in 0..hours { inputs.extend(recording(&dir, i, &mut d, "")) }
    let tape = |i: usize| dir.join(format!("media/tape-{i:03}.mov")).to_string_lossy().into_owned();
    let clips: Vec<Value> = (0..hours).map(|i| json!({"id": i, "path": tape(i), "kind": "video", "recorded_at": format!("2026-{:02}-{:02}T10:00:00Z", 1 + i % 12, 1 + i % 28), "seconds": 3700., "fps": 25., "channels": 2, "tags": ["show"], "fields": {}})).collect();
    let cut: Vec<Value> = (0..4000).map(|k| json!({"id": format!("c{k}"), "kind": "video", "track": "V1", "asset": format!("m{}", k * 37 % hours), "at": k * 100, "n": 100, "src": (k * 53 % 3500) as f64, "speed": 1})).collect();
    let assets: Vec<Value> = (0..hours).map(|i| json!({"id": format!("m{i}"), "kind": "video", "path": tape(i), "duration": 3700., "audio": [{}]})).collect();
    for (kind, name, v) in [("library", "lib.json", json!({"library": dir.join("l.lcml"), "query": {}, "total": hours, "offset": 0, "clips": clips})),
        ("edit", "cut.json", json!({"format": "producer.movie/1", "title": "Show", "rate": "25", "assets": assets, "tracks": [{"id": "V1", "name": "V1"}], "clips": cut, "markers": []}))] {
        fs::write(dir.join(name), v.to_string()).unwrap();
        inputs.push((kind, dir.join(name).to_string_lossy().into_owned()));
    }
    let index = dir.join(format!("speed-{}.lcindex", std::process::id()));
    let (n, inputs) = (&mut 0, inputs.iter().map(|(k, f)| json!({"kind": k, "file": f})).collect::<Vec<_>>());
    let (ms, v) = call(&dir, n, "index-update", &json!({"index": index, "inputs": inputs}));
    assert_eq!(v["problems"], json!([]));
    println!("first build: {:.1} s, {}, {} MB", ms / 1000., v["counts"], fs::metadata(&index).unwrap().len() >> 20);

    let (ms, v) = call(&dir, n, "index-update", &json!({"index": index}));
    assert_eq!(v["updated"], false);
    println!("nothing changed: {ms:.0} ms");
    let [t, s, _] = recording(&dir, 7, &mut Dice(99), "zanzibar");
    let (ms, v) = call(&dir, n, "index-update", &json!({"index": index}));
    println!("one hour replaced: {:.2} s, {}", ms / 1000., v["items"]);
    // One corrected word in one hour is the usual change.
    for f in [t.1, s.1] { let x = fs::read_to_string(&f).unwrap().replacen("zanzibar", "zanzibari", 1); fs::write(&f, x).unwrap(); }
    let (ms, v) = call(&dir, n, "index-update", &json!({"index": index}));
    println!("one word changed: {:.2} s, {}", ms / 1000., v["items"]);

    let mut worst = 0f64;
    for (what, q) in [
        ("common word", json!({"words": "the"})), ("two common words", json!({"words": "the farm"})), ("common phrase", json!({"words": "\"the farm\""})), ("one exact word", json!({"words": "\"the\""})), ("rare word", json!({"words": "zanzibari"})),
        ("no match", json!({"words": "qqqqq"})), ("word, speaker, days", json!({"words": "farm", "speaker": "Ada", "from": "2026-02-01", "to": "2026-06-30"})), ("speaker only", json!({"speaker": "Ada", "kinds": "line"})),
        ("word in a place of the edit", json!({"words": "the", "place": {"from": 600, "to": 900}})), ("word not used yet", json!({"words": "farm", "used": false})),
        ("alternatives", json!({"words": "farm", "also": {"farm": ["house", "work"]}})), ("common word, best first", json!({"words": "farm", "order": "best"})), ("everything", json!({"kinds": "line"})),
    ] {
        let mut q = q;
        q["index"] = json!(index);
        let mut runs: Vec<(f64, Value)> = (0..11).map(|_| call(&dir, n, "index-search", &q)).collect();
        let first = runs[0].0;
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The search from opening the index to the last hit. The rest is Windows starting a program, which waits its turn on a busy PC.
        let mut own: Vec<f64> = runs.iter().map(|r| r.1["milliseconds"].as_f64().unwrap()).collect();
        own.sort_by(f64::total_cmp);
        worst = worst.max(own[5]);
        println!("{what}: {} hits, search median {:.0} ms, slowest {:.0} ms; whole program median {:.0} ms, slowest {:.0} ms, first {first:.0} ms", runs[5].1["total"], own[5], own[10], runs[5].0, runs[10].0);
    }
    let (ms, v) = call(&dir, n, "index-context", &json!({"index": index, "words": "farm"}));
    println!("context pack: {ms:.0} ms, {} bytes", v["bytes"]);
    let (ms, v) = call(&dir, n, "stringout", &json!({"index": index, "words": "farm", "speaker": "Ada", "limit": 200}));
    println!("string-out: {ms:.0} ms, {} ranges", v["ranges"].as_array().unwrap().len());
    // A long scene, with 200 lines that were said.
    let said = call(&dir, n, "index-search", &json!({"index": index, "words": "farm", "limit": 200})).1;
    let elements: Vec<Value> = said["hits"].as_array().unwrap().iter().enumerate().map(|(i, h)| json!({"id": format!("d{i}"), "kind": "dialogue", "text": h["text"], "line": i + 1, "end_line": i + 1, "speaker": "ADA"})).collect();
    let script = dir.join("scene.json");
    fs::write(&script, json!({"file": dir.join("ep.fountain"), "title": "Ep", "scenes": [{"id": "s1", "number": "1", "heading": "INT. BARN - DAY", "elements": elements, "line": 1, "end_line": 201}]}).to_string()).unwrap();
    let (_, v) = call(&dir, n, "index-update", &json!({"index": index, "inputs": [{"kind": "script", "file": script}]}));
    assert_eq!(v["problems"], json!([]));
    let scene = call(&dir, n, "index-search", &json!({"index": index, "kinds": "scene"})).1["hits"][0]["id"].clone();
    for _ in 0..3 {
        let (ms, v) = call(&dir, n, "index-related", &json!({"index": index, "id": scene}));
        println!("related to a scene of {} lines: {ms:.0} ms, {}", elements.len(), v["related"].as_array().unwrap().iter().find(|r| r["what"] == "lines").map_or(&Value::Null, |r| &r["total"]));
    }
    assert!(worst < 100., "the slowest median is {worst:.0} ms");
}
