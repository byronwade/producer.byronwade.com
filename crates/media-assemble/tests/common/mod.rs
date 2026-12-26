#![allow(dead_code)]
//! Speech with known times, and checks that share no code with the engine.
use serde_json::{json, Value};
use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, sync::OnceLock};

pub fn job(preset: &str, out: &Path, config: &Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-assemble")).arg(preset).arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}
pub fn ok(preset: &str, out: &Path, config: &Value) -> Value {
    let r = job(preset, out, config);
    assert!(r["error"].is_null(), "{r}");
    r
}
pub fn ffmpeg(args: &[&str], file: &Path) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2", "-filter_threads", "2"]).args(args).arg(file).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}
/// A stand-in for a recording whose length is given: ten hours of a small wide picture and
/// silence. It is a real file, because the engine looks into every file it is given.
pub fn stub(folder: &Path, name: &str) -> PathBuf {
    static DATA: OnceLock<Vec<u8>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("stub.mkv");
        ffmpeg(&["-f", "lavfi", "-i", "color=s=160x90:r=0.02:d=36000", "-f", "lavfi", "-i", "anullsrc=r=10:cl=mono:n=100", "-t", "36000", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "pcm_u8"], &p);
        std::fs::read(p).unwrap()
    });
    let p = folder.join(name);
    std::fs::write(&p, data).unwrap();
    p
}
/// Whether a warning says this. Any warning at all proves nothing.
pub fn warned(r: &Value, part: &str) -> bool {
    items(&r["warnings"]).iter().any(|w| w.as_str().unwrap().contains(part))
}
/// Words of one person, spoken from half a second in, and when they end.
pub fn spoken(text: &str) -> (Vec<Value>, f64) {
    let mut words = vec![];
    let end = say(&mut words, text, "", 0.5, &mut Random(9));
    (words, end)
}
/// Seconds of the same recording that are heard more than once.
pub fn repeats(line: &Value) -> f64 {
    let mut spans: Vec<(&str, f64, f64)> = track(line, "A1").iter().map(|c| (c["source"].as_str().unwrap(), n(&c["in"]), n(&c["out"]))).collect();
    spans.sort_by(|a, b| a.0.cmp(b.0).then(a.1.total_cmp(&b.1)));
    let (mut total, mut last) = (0., ("", 0f64));
    for (file, a, b) in spans {
        total += if file == last.0 { (last.1.min(b) - a).max(0.) } else { 0. };
        last = (file, if file == last.0 { last.1.max(b) } else { b });
    }
    total
}
/// Several people who talk over each other far more than in a normal conversation.
pub fn crosstalk(seed: u64) -> (Vec<Value>, f64) {
    let (mut words, mut r, mut end) = (vec![], Random(seed), 0f64);
    let lines = ["Why did you sell the boat?", "It turned out nobody wanted the boat!", "Um, well, I, uh, needed the money.", "Have you ever painted a boat at night in the rain?", "[laughter]", "No way.", "We took the old road, um, because the bridge was closed and the night was long.", "The harbor closes at five."];
    for who in ["A", "B", "C"] {
        let mut t = 0.5 + 3. * r.next();
        for _ in 0..14 {
            t = say(&mut words, lines[(r.next() * lines.len() as f64) as usize], who, t, &mut r) + 2.5 * r.next();
            if r.next() < 0.2 {
                words.last_mut().unwrap()["end"] = json!(ms(t + 2.));
            }
        }
        end = end.max(t + 2.);
    }
    (words, ms(end + 1.))
}

pub struct Random(pub u64);
impl Random {
    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn normal(&mut self) -> f64 {
        (-2. * self.next().max(1e-12).ln()).sqrt() * (std::f64::consts::TAU * self.next()).cos()
    }
}

/// Words with speech-like lengths. Returns the end time.
pub fn say(words: &mut Vec<Value>, text: &str, speaker: &str, start: f64, r: &mut Random) -> f64 {
    let mut t = start;
    for w in text.split_whitespace() {
        let length = 0.1 + 0.05 * w.len() as f64 + 0.05 * r.next();
        words.push(json!({"text": w, "start": ms(t), "end": ms(t + length), "confidence": 0.95, "speaker": if speaker.is_empty() { Value::Null } else { json!(speaker) }}));
        t += length + 0.02 + 0.05 * r.next() + if w.ends_with(',') { 0.15 } else if w.ends_with(['.', '?', '!']) { 0.3 + 0.15 * r.next() } else { 0. };
    }
    words.last().unwrap()["end"].as_f64().unwrap()
}
pub fn ms(t: f64) -> f64 {
    (t * 1000.).round() / 1000.
}

/// One labeled sentence of a hand-written conversation.
#[derive(Clone, Debug)]
pub struct Line {
    pub label: String,
    pub speaker: String,
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// Read "label|Speaker: text" and "[pause N]" lines and give every word a time.
pub fn dialogue(text: &str, seed: u64) -> (Vec<Value>, Vec<Line>, f64) {
    let (mut words, mut lines, mut t, mut r, mut last) = (Vec::new(), Vec::<Line>::new(), 0.8, Random(seed), String::new());
    for l in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        if let Some(p) = l.strip_prefix("[pause ") {
            t += p.trim_end_matches(']').parse::<f64>().unwrap();
            continue;
        }
        let (label, rest) = l.split_once('|').unwrap();
        let (speaker, said) = rest.split_once(": ").unwrap();
        t += 0.25 + 0.2 * r.next() + if speaker != last { 0.15 } else { 0. };
        let end = say(&mut words, said, speaker, t, &mut r);
        lines.push(Line { label: label.into(), speaker: speaker.into(), text: said.into(), start: ms(t), end });
        last = speaker.into();
        t = end;
    }
    (words, lines, ms(t + 1.5))
}

pub fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"))
}
pub fn items(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap_or_else(|| panic!("{v} is not a list"))
}
pub fn track<'a>(r: &'a Value, name: &str) -> Vec<&'a Value> {
    items(&r["clips"]).iter().filter(|c| c["track"] == name).collect()
}

/// Every timeline must be continuous, on whole frames, inside its sources, explained and with honest handles.
pub fn check_timeline(line: &Value, durations: &[(&str, f64)], handle: f64) {
    let fps = n(&line["fps"][0]) / n(&line["fps"][1]);
    let mut spots: Vec<(i64, i64)> = track(line, "V1").into_iter().chain(items(&line["gaps"])).map(|c| (c["at_frame"].as_i64().unwrap(), c["frames"].as_i64().unwrap())).collect();
    spots.sort();
    let mut at = 0;
    for (a, f) in spots {
        assert_eq!(a, at, "a hole or an overlap in the timeline");
        assert!(f > 0);
        at += f;
    }
    assert_eq!(at, line["frames"].as_i64().unwrap());
    for c in items(&line["clips"]) {
        assert!((n(&c["at"]) - n(&c["at_frame"]) / fps).abs() < 2e-6);
        assert!(c["reason"].as_str().is_some_and(|r| r.len() > 8), "no reason: {c}");
        assert!(c["source"].as_str().is_some_and(|r| !r.is_empty()), "no source: {c}");
        let Some((_, length)) = durations.iter().find(|d| c["source"].as_str().unwrap().ends_with(d.0)) else { continue };
        let (a, b) = (n(&c["in"]), n(&c["out"]));
        assert!(a >= 0. && b <= length + 1e-6 && b > a, "outside the source: {c}");
        assert!((n(&c["handles"]["before"]) - a.min(handle)).abs() < 2e-3, "{c}");
        assert!((n(&c["handles"]["after"]) - (length - b).clamp(0., handle)).abs() < 2e-3, "{c}");
    }
}
/// No cut may land inside a spoken word.
pub fn cut_words(line: &Value, source: &str, words: &[Value]) -> usize {
    track(line, "A1").iter().filter(|c| c["source"].as_str().unwrap().ends_with(source)).flat_map(|c| [n(&c["in"]), n(&c["out"])])
        .filter(|t| words.iter().any(|w| n(&w["start"]) + 0.002 < *t && *t < n(&w["end"]) - 0.002)).count()
}
