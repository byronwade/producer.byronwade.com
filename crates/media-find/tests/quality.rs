//! AI-12 and AI-29 with the real picture model. The footage is drawn in code: 13 subjects
//! that were never used while choosing the limits, five shots each, mixed into 10 files
//! with shots of 14 other subjects. Drawings are easier than real footage.
mod common;
use common::{paint::*, *};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

const SHOT: f64 = 2.5;
const FILES: usize = 10;

/// Ways a person might ask, beside the plain name.
const OTHER_WORDS: [(&str, &str); 11] = [("a red car", "automobile on the road"), ("a birthday cake with candles", "birthday party"), ("a christmas tree", "decorated tree for the holidays"),
    ("an umbrella", "umbrella in the rain"), ("a city skyline at night", "buildings at night"), ("fireworks at night", "fireworks"), ("a rocket in space", "spaceship"),
    ("an ice cream cone", "ice cream"), ("a slice of watermelon", "watermelon"), ("a ladybug", "red beetle with black spots"), ("a lighthouse", "tower on the coast")];

/// Nothing like these was drawn. The second list is close to things that were.
const ABSENT: [&str; 26] = ["a dog running", "a person cooking", "a wedding", "a football match", "a laptop on a desk", "a guitar", "a crowd at a concert", "a swimming pool", "a bookshelf",
    "a baby", "a police officer", "a cup of coffee", "a dinosaur", "handwriting on paper", "a skateboard", "two people talking", "a man in a suit", "surgeon in an operating room",
    "a waterfall", "an elephant", "a factory", "a woman playing tennis", "a microphone", "a horse", "a desk lamp", "a pair of scissors"];
const NEAR: [&str; 12] = ["a delivery truck", "a castle", "a butterfly", "a spider", "a parachute", "an airplane", "a hamburger", "a wedding cake", "a campfire", "a palm tree", "a motorcycle", "a satellite"];

struct Shot { file: String, start: f64, subject: &'static str }

/// Mixed files, each shot slowly moving, compressed as usual.
fn footage(b: &Bench) -> Vec<Shot> {
    let mut list: Vec<(&'static str, u64)> = REPORTING.iter().flat_map(|s| (0..5).map(move |v| (*s, 100 + v))).chain(CHOOSING.iter().flat_map(|s| (0..2).map(move |v| (*s, 200 + v)))).collect();
    let mut r = Rng(77);
    // Two drawings of one subject in a row are too alike for a cut to be seen between them,
    // so such a pair would count as one shot. Shuffle until no file has one.
    loop {
        for i in (1..list.len()).rev() { list.swap(i, (r.next() * (i + 1) as f32) as usize) }
        if (FILES..list.len()).all(|i| list[i].0 != list[i - FILES].0) { break }
    }
    let mut truth = Vec::new();
    for f in 0..FILES {
        let name = format!("mix{f}.mp4");
        let (mut args, mut graph, mut joined) = (Vec::<String>::new(), String::new(), String::new());
        for (i, (subject, seed)) in list.iter().skip(f).step_by(FILES).enumerate() {
            let still = b.dir.path().join(format!("{f}-{i}.ppm"));
            let mut data = format!("P6\n{W} {H}\n255\n").into_bytes();
            data.extend(scene(subject, &mut Rng(seed * 7919 + subject.len() as u64)).0);
            std::fs::write(&still, data).unwrap();
            args.extend(["-loop", "1", "-framerate", "30", "-t", "2.5", "-i"].map(String::from));
            args.push(still.to_str().unwrap().into());
            graph += &format!("[{i}]scale=720:404,crop=640:360:x='20+t*{}':y=22,format=yuv420p[v{i}];", 6 + i % 3 * 6);
            joined += &format!("[v{i}]");
            truth.push(Shot { file: name.clone(), start: i as f64 * SHOT, subject });
        }
        args.extend(["-filter_complex".into(), format!("{graph}{joined}concat=n={}", joined.matches('[').count())]);
        args.extend(["-c:v", "libx264", "-preset", "veryfast", "-crf", "26"].map(String::from));
        ffmpeg(&args.iter().map(|a| a.as_str()).collect::<Vec<_>>(), &b.footage(&name));
    }
    truth
}

fn subject<'a>(truth: &'a [Shot], m: &Value) -> &'a Shot {
    let name = Path::new(m["file"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned();
    let time = m["time"].as_f64().unwrap();
    truth.iter().find(|s| s.file == name && time >= s.start && time < s.start + SHOT).unwrap()
}

#[test]
#[ignore = "needs LOGICCUT_VISION_MODEL and LOGICCUT_ONNXRUNTIME"]
fn finds_what_is_there_and_not_what_is_absent() {
    let b = Bench::new();
    let truth = footage(&b);
    let r = b.real("find-index", json!({"paths": "footage"}));
    println!("index: {r}");
    assert_eq!(r["failed"], json!([]));
    let search = |q: &str| b.real("find-search", json!({"query": q, "limit": 50}));

    let (mut five, mut right, mut wrong, mut all, mut asked, mut pieces) = (0., 0, 0, 0, 0, 0);
    let queries: Vec<(&str, &str)> = REPORTING.iter().map(|s| (*s, *s)).chain(OTHER_WORDS).collect();
    for (what, query) in &queries {
        let r = search(query);
        let found: Vec<&Value> = r["moments"].as_array().unwrap().iter().collect();
        let good = |m: &&&Value| subject(&truth, m).subject == *what;
        // Ranking alone: include what fell below the bar.
        let top = b.real("find-search", json!({"query": query, "limit": 50, "strictness": 0}));
        let mut first: Vec<&Shot> = Vec::new();
        for m in top["moments"].as_array().unwrap() {
            let s = subject(&truth, m);
            if first.len() < 5 && !first.iter().any(|f| std::ptr::eq(*f, s)) { first.push(s) }
        }
        let top5 = first.iter().filter(|s| s.subject == *what).count();
        // A shot that was cut in two is still one shot.
        let whole: std::collections::HashSet<*const Shot> = found.iter().filter(good).map(|m| subject(&truth, m) as *const Shot).collect();
        let hits = whole.len();
        pieces += found.iter().filter(good).count() - hits;
        let others: Vec<_> = found.iter().filter(|m| !good(m)).map(|m| (subject(&truth, m).subject, m["strength"].as_f64().unwrap())).collect();
        println!("{query:34} top five {top5}/5, found {hits}/5, wrong {others:?}");
        five += top5 as f64 / 5.;
        (right, wrong, all, asked) = (right + hits, wrong + others.len(), all + 5, asked + 1);
        for m in found.iter().filter(good) {
            let s = subject(&truth, m);
            assert!(m["shot"]["start"].as_f64().unwrap() >= s.start - 0.001 && m["shot"]["end"].as_f64().unwrap() <= s.start + SHOT + 0.001, "range leaves its shot: {m}");
            assert_eq!(m["frame"].as_f64().unwrap(), (m["time"].as_f64().unwrap() * 30.).round());
        }
    }
    let false_on = |list: &[&str]| list.iter().filter(|q| {
        let r = search(q);
        let m = r["moments"].as_array().unwrap();
        if let Some(m) = m.first() { println!("absent {q}: {} {} ({})", subject(&truth, m).subject, m["strength"], m["match"]) }
        assert!(!m.is_empty() || r["message"] == "Nothing in this footage clearly looks like that.");
        !m.is_empty()
    }).count();
    let (far, near) = (false_on(&ABSENT), false_on(&NEAR));
    println!("PRECISION AT 5 {:.3} over {asked} queries; FOUND {right}/{all} shots, plus {pieces} extra pieces of them; WRONG SHOTS {wrong}; ABSENT WITH A RESULT {far}/{} unrelated, {near}/{} look-alikes",
        five / asked as f64, ABSENT.len(), NEAR.len());
    // The names in the tracker's own example cannot work. That has to be said.
    let r = search("wide shot of John at night");
    assert!(r["notes"][0].as_str().unwrap().contains("John"), "{r}");
    assert!(five / asked as f64 >= 0.9 && right * 10 >= all * 8, "too few found");
    assert!(far <= 2 && near <= 4, "too many false matches");
}

#[test]
#[ignore = "needs LOGICCUT_VISION_MODEL and LOGICCUT_ONNXRUNTIME"]
fn suggests_fitting_shots_for_a_talk() {
    let b = Bench::new();
    let truth = footage(&b);
    b.real("find-index", json!({"paths": "footage"}));
    let refused = truth.iter().find(|s| s.subject == "a lighthouse").unwrap().file.clone();
    b.rights(json!({"refuse": [b.footage(&refused)], "note": "Borrowed"}));
    let talk: [(&str, &[&str]); 14] = [
        ("Hey everybody, welcome back to the channel.", &[]),
        ("So last summer we drove down to the coast, and there was this old lighthouse.", &["a lighthouse"]),
        ("Honestly I had no idea what I was doing.", &[]),
        ("My uncle had a red car that he loved more than anything.", &["a red car"]),
        ("He would play the piano every evening.", &["piano keys"]),
        ("And I think that is the reason it mattered so much to me.", &[]),
        ("On the fourth of July we watched the fireworks over the water.", &["fireworks at night"]),
        ("There were sunflowers all along the road.", &["a sunflower"]),
        ("We stopped for ice cream twice.", &["an ice cream cone"]),
        ("The budget was a problem, but we figured it out eventually.", &[]),
        ("Then it started raining and nobody had an umbrella.", &["an umbrella"]),
        ("For her birthday we got a cake with candles.", &["a birthday cake with candles"]),
        ("As a kid I wanted to fly a rocket to the moon.", &["a rocket in space", "the moon in the night sky"]),
        ("Let me know what you think in the comments below.", &[]),
    ];
    let lines: Vec<Value> = talk.iter().enumerate().map(|(i, l)| json!({"text": l.0, "start": i as f64 * 4., "end": i as f64 * 4. + 3.5})).collect();
    let r = b.real("find-suggest", json!({"lines": lines, "per_line": 3}));
    let (mut right, mut wrong, mut served, mut noise) = (0, 0, 0, 0);
    let mut seen = BTreeMap::new();
    for (line, (text, fits)) in r["lines"].as_array().unwrap().iter().zip(&talk) {
        let list = line["suggestions"].as_array().unwrap();
        let what: Vec<_> = list.iter().map(|s| (subject(&truth, s).subject, s["matched_words"].as_str().unwrap(), s["strength"].as_f64().unwrap())).collect();
        println!("{text}\n    {what:?}");
        for s in list {
            assert!(!s["file"].as_str().unwrap().ends_with(&refused), "a refused clip was suggested");
            *seen.entry((s["file"].to_string(), s["use"]["in"].to_string())).or_insert(0) += 1;
            let shot = subject(&truth, s);
            assert!(s["use"]["in"].as_f64().unwrap() >= shot.start - 0.001 && s["use"]["out"].as_f64().unwrap() <= shot.start + SHOT + 0.001);
        }
        let good = what.iter().filter(|w| fits.contains(&w.0)).count();
        if fits.is_empty() { noise += (!list.is_empty()) as usize } else { served += (good > 0) as usize }
        (right, wrong) = (right + good, wrong + list.len() - good);
    }
    println!("SUGGESTIONS right {right}, wrong {wrong}; visual lines served {served}/9; plain lines with a suggestion {noise}/5; {} s", r["seconds"]);
    assert!(seen.values().all(|n| *n == 1), "a shot was suggested twice");
    assert!(served >= 7 && right >= wrong * 4 && noise <= 1);
}
