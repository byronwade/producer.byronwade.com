#![allow(dead_code)]
//! A small made-up production, written the way the engines and the app write theirs.
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, sync::atomic::{AtomicUsize, Ordering}};

pub struct Show {
    pub dir: tempfile::TempDir,
    jobs: AtomicUsize,
}

impl Show {
    pub fn new() -> Self {
        Show { dir: tempfile::tempdir().unwrap(), jobs: AtomicUsize::new(0) }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn text(&self, name: &str) -> String {
        self.path(name).to_string_lossy().into_owned()
    }

    pub fn write(&self, name: &str, v: &Value) -> String {
        fs::create_dir_all(self.path(name).parent().unwrap()).unwrap();
        fs::write(self.path(name), v.to_string()).unwrap();
        self.text(name)
    }

    pub fn try_run(&self, preset: &str, mut config: Value) -> Result<(Value, PathBuf), String> {
        let out = self.path(&format!("job-{}", self.jobs.fetch_add(1, Ordering::Relaxed)));
        if config["index"].is_null() { config["index"] = json!(self.text("show.lcindex")) }
        media_core::run(media_index::JOBS, preset, &out, &config).map(|v| (v, out))
    }

    pub fn run(&self, preset: &str, config: Value) -> Value {
        self.try_run(preset, config).unwrap().0
    }

    pub fn fail(&self, preset: &str, config: Value) -> String {
        self.try_run(preset, config).unwrap_err()
    }

    pub fn update(&self, inputs: &[(&str, &str)]) -> Value {
        let inputs: Vec<Value> = inputs.iter().map(|(k, f)| json!({"kind": k, "file": f})).collect();
        let v = self.run("index-update", json!({"inputs": inputs}));
        assert_eq!(v["problems"], json!([]));
        v
    }

    pub fn search(&self, config: Value) -> Value {
        self.run("index-search", config)
    }
}

/// Lines of speech as (start in seconds, words). Each word lasts 0.3 s and starts 0.4 s after the one before.
pub fn transcript(source: &str, lines: &[(f64, &str)]) -> Value {
    let (mut words, mut segments) = (vec![], vec![]);
    for (start, text) in lines {
        let from = words.len();
        for (i, w) in text.split(' ').enumerate() {
            let at = start + i as f64 * 0.4;
            words.push(json!({"text": w, "start": at, "end": at + 0.3, "confidence": 0.9}));
        }
        segments.push(json!({"text": text, "start": start, "end": words.last().unwrap()["end"], "words": [from, words.len()]}));
    }
    json!({"source": source, "duration": 120., "language": "en", "engine": "test", "model": "test", "video": {"rate": [25, 1], "first": 0}, "segments": segments, "words": words, "uncertain_times": [], "missed": [], "noisy": []})
}

/// Turns as (letter, start, end, uncertainty), with a name for some letters.
pub fn speakers(source: &str, revision: u64, names: &[(&str, Option<&str>)], turns: &[(&str, f64, f64, f64)], words: &Value) -> Value {
    json!({"format": "producer-speakers-1", "project": "test-show", "analysis": "one", "revision": revision, "source": source, "size": 1, "fingerprint": "x", "track": 0, "duration": 120.,
        "reliability": {"level": "clear", "reasons": [], "note": "SECRET-RELIABILITY"}, "speakers": names.iter().map(|(l, n)| json!({"id": l, "name": n, "seconds": 1., "turns": 1})).collect::<Vec<_>>(),
        "turns": turns.iter().enumerate().map(|(i, t)| json!({"id": i, "speaker": t.0, "start": t.1, "end": t.2, "uncertainty": t.3, "overlap": false, "by": "program", "place": "whole"})).collect::<Vec<_>>(),
        "words": words, "history": [{"note": "SECRET-HISTORY"}]})
}

pub fn library(home: &str, clips: &[(i64, &str, Option<&str>)]) -> Value {
    json!({"preset": "library-query", "library": format!("{home}/lib.lcml"), "revision": 1, "query": {}, "total": clips.len(), "offset": 0, "clips": clips.iter().map(|(id, path, day)| json!({
        "id": id, "path": path, "name": Path::new(path).file_name().unwrap().to_string_lossy(), "kind": "video", "size": 10, "recorded_at": day, "seconds": 120., "width": 640, "height": 360, "fps": 25.,
        "video": "h264", "audio": "aac", "channels": 2, "sample_rate": 48000, "rating": 4, "note": "SECRET-LIBNOTE about the orchard", "missing": false, "changed": false, "problem": null,
        "tags": ["interview", "barn"], "fields": {"Release": "SECRET-FIELD"}})).collect::<Vec<_>>()})
}

pub fn script(file: &str) -> Value {
    let e = |id: &str, kind: &str, line: u32, text: &str, speaker: Value| json!({"id": id, "kind": kind, "text": text, "line": line, "end_line": line, "spans": [], "speaker": speaker});
    json!({"preset": "script-parse", "file": file, "scenes": [
        {"id": "sc1", "number": "1", "heading": "EXT. ORCHARD - DAY", "line": 3, "end_line": 9, "setting": "EXT", "place": "ORCHARD", "time": "DAY", "omitted": false, "speaking": ["ROSA"], "eighths": 2, "elements": [
            e("e1", "heading", 3, "EXT. ORCHARD - DAY", Value::Null), e("e2", "action", 4, "Rows of old trees in the rain.", Value::Null), e("e3", "character", 5, "ROSA", Value::Null),
            e("e4", "dialogue", 6, "We planted every one of these apple trees by hand.", json!("ROSA")), e("e5", "note", 7, "SECRET-SCRIPTNOTE cut this if long", Value::Null), e("e6", "synopsis", 8, "SECRET-SYNOPSIS", Value::Null)]},
        {"id": "sc2", "number": "2", "heading": "INT. KITCHEN - NIGHT", "line": 11, "end_line": 14, "setting": "INT", "place": "KITCHEN", "time": "NIGHT", "omitted": false, "speaking": [], "eighths": 1, "elements": [
            e("e7", "action", 12, "A kettle boils.", Value::Null)]}],
        "title_page": {"contact": "SECRET-TITLEPAGE"}, "characters": [], "revisions": [], "warnings": [], "unsure": []})
}

/// 25 fps. Clip v1 and its sound a1 play 10 to 20 s of `a` at 0. v2 plays 40 to 50 s of `b` backwards at double speed, at 10 s.
pub fn movie(a: &str, b: &str) -> Value {
    let clip = |id: &str, kind: &str, track: &str, asset: &str, at: u32, n: u32, src: f64, speed: f64, reverse: bool| json!({"id": id, "kind": kind, "track": track, "asset": asset, "at": at, "n": n, "src": src, "speed": speed, "reverse": reverse, "text": Value::Null});
    json!({"format": "producer.movie/1", "title": "Rough cut", "width": 640, "height": 360, "rate": "25",
        "assets": [{"id": "m1", "kind": "video", "path": a, "name": "a.mp4", "duration": 120., "audio": [{}], "grant": "SECRET-GRANT", "thumb": "SECRET-THUMB"}, {"id": "m2", "kind": "video", "path": b, "name": "b.mp4", "duration": 120., "audio": [{}]}],
        "tracks": [{"id": "V1", "name": "Picture", "role": "video"}, {"id": "A1", "name": "Voice", "role": "audio"}],
        "clips": [clip("v1", "video", "V1", "m1", 0, 250, 10., 1., false), clip("a1", "audio", "A1", "m1", 0, 250, 10., 1., false), clip("v2", "video", "V1", "m2", 250, 125, 40., 2., true)],
        "markers": [{"id": "k1", "name": "Check the light", "note": "SECRET-MARKERNOTE", "at": 50}], "nests": []})
}

pub struct Files {
    pub a: String,
    pub b: String,
    pub inputs: Vec<(&'static str, String)>,
}

pub const A: &[(f64, &str)] = &[
    (10., "We planted every one of these apple trees by hand."), (15., "It rained for the whole of March 1987."), (22., "Nobody thought the farm would last."), (30., "And what did your brothers say?"),
    (34., "They said the farming life was never going to pay us 10,000 dollars."), (60., "The café closed in the winter.")];
pub const B: &[(f64, &str)] = &[(41., "My ranch is smaller than the old farm."), (47., "I sold the apples myself.")];

/// Speech with no full stops, which the speech engine cut at 11.5 s in the middle of a sentence. A long pause follows.
pub const LOOSE: &[(f64, &str)] = &[(5., "what did they say"), (10., "they said the farming life"), (12.2, "was never going to pay"), (20., "and then we sold it")];

/// Two interviews, a script, a library and a cut.
pub fn production(s: &Show) -> Files {
    let home = s.dir.path().to_string_lossy().into_owned();
    let (a, b) = (s.text("SECRET-FOLDER/a.mp4"), s.text("SECRET-FOLDER/b.mp4"));
    let (ta, tb) = (transcript(&a, A), transcript(&b, B));
    let inputs = vec![
        ("transcript", s.write("in/a.json", &ta)), ("transcript", s.write("in/b.json", &tb)),
        ("speakers", s.write("in/a-speakers.json", &speakers(&a, 1, &[("A", Some("Rosa")), ("B", None)], &[("A", 9.9, 26., 0.05), ("B", 29.9, 33., 0.05), ("A", 33.9, 41., 0.05), ("A", 59., 63., 0.6)], &ta["words"]))),
        ("speakers", s.write("in/b-speakers.json", &speakers(&b, 1, &[("A", Some("Ben"))], &[("A", 40.9, 50., 0.05)], &tb["words"]))),
        ("shots", s.write("in/a-shots.json", &json!({"preset": "shots", "source": a, "duration": 120., "boundaries": [{"time": 20., "sure": true}], "joins": [], "shots": [{"start": 0., "end": 20.}, {"start": 20., "end": 120.}]}))),
        ("library", s.write("in/lib.json", &library(&home, &[(1, &a, Some("2026-03-09T12:00:00Z")), (2, &b, None)]))),
        ("script", s.write("in/script.json", &script(&s.text("SECRET-FOLDER/ep.fountain")))),
        ("edit", s.write("in/cut.json", &movie(&a, &b))),
    ];
    Files { a, b, inputs }
}

pub fn built() -> (Show, Files) {
    let s = Show::new();
    let f = production(&s);
    let refs: Vec<(&str, &str)> = f.inputs.iter().map(|(k, p)| (*k, p.as_str())).collect();
    s.update(&refs);
    (s, f)
}

pub fn texts(v: &Value) -> Vec<&str> {
    v["hits"].as_array().unwrap().iter().map(|h| h["text"].as_str().unwrap()).collect()
}
