//! Each job on a feature-length script and one ten times longer. Also a script whose scenes all
//! share one heading, and one with no headings at all, which are the hard cases for matching.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

/// Pages cycled from the annotated scripts, with a different object, name and number each time.
fn script(scenes: usize, heading: impl Fn(usize) -> String) -> String {
    let mut bodies: Vec<String> = Vec::new();
    for set in ["tuning", "held", "fresh", "blind"] {
        let mut files: Vec<_> = fs::read_dir(pages(set)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().unwrap() == "fountain").collect();
        files.sort();
        for f in files {
            let text = fs::read_to_string(f).unwrap();
            let parts: Vec<&str> = text.split("\n\n").collect();
            parts.split(|p| p.starts_with("INT") || p.starts_with("EXT")).skip(1).for_each(|b| bodies.push(b.join("\n\n")));
        }
    }
    (0..scenes).map(|i| format!("{}\n\nOn table {} lies the page of day {}. {} waits.\n\n{}\n\n", heading(i), i * 7, i, ["Nell", "Theo", "Cass", "Imani"][i % 4], bodies[i % bodies.len()].trim())).collect()
}

#[test]
fn feature_and_season_length() {
    let b = Bench::new();
    let places = ["KITCHEN", "ROOF", "HARBOR", "LAB", "ATTIC", "STREET", "OFFICE"];
    let varied = |i: usize| format!("INT. {} {} - DAY #{}#", places[i % 7], i / 14, i + 1);
    let mut took: Vec<(String, f64)> = Vec::new();
    for (name, scenes, kind) in [("feature", 280, 0), ("ten features", 2800, 0), ("same heading", 2800, 1), ("no headings", 2800, 2)] {
        let make = |i: usize| match kind { 0 => varied(i), 1 => "INT. ROOM - DAY".into(), _ => format!("Part {i} begins.") };
        let text = script(scenes, make);
        // Every fifth scene edited, and the first one dropped.
        let new: String = text.split("On table ").enumerate().filter(|(i, _)| *i != 1).map(|(i, p)| if i == 0 { p.into() } else if i % 5 == 0 { format!("On table {}", p.replace("the", "a certain")) } else { format!("On table {p}") }).collect();
        let (old, new) = (b.file("old.fountain", &text), b.file("new.fountain", new));
        let time = |preset: &str, c: Value| b.time(preset, c);
        let ((r, _), parse) = time("script-parse", json!({"file": old}));
        let (_, breakdown) = time("script-breakdown", json!({"file": old}));
        let ((_, list), shots) = time("script-shots", json!({"file": old}));
        let ((c, _), compare) = time("script-compare", json!({"old": old, "file": new, "shots": list}));
        println!("{name}: {} KB, {} pages. parse {parse:.2} s, breakdown {breakdown:.2} s, shots {shots:.2} s, compare {compare:.2} s. {}", text.len() >> 10, r["eighths"].as_u64().unwrap() / 8, c["summary"]);
        took.extend([("parse", parse), ("breakdown", breakdown), ("shots", shots), ("compare", compare)].map(|(p, t)| (format!("{name} {p}"), t)));
    }
    let slow: Vec<_> = took.iter().filter(|t| t.1 > if t.0.starts_with("feature") { 2. } else { 15. }).collect();
    assert!(slow.is_empty(), "{slow:?}");
}

/// Half the scenes are new. Each one is checked against every old scene for where it came from.
#[test]
fn a_heavy_rewrite_compares_in_reasonable_time() {
    let mut seed = 9u64;
    let mut word = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        format!("{}{}", ["bar", "cor", "den", "fil", "gor", "hul", "jam", "kel", "lom", "mur"][(seed % 10) as usize], ["ta", "len", "rok", "mis", "dor", "pan", "gul", "nee", "sto", "wick"][(seed / 10 % 10) as usize])
    };
    let mut scene = |n: usize| {
        let mut line = || (0..9).map(|_| word()).collect::<Vec<_>>().join(" ") + ".";
        format!("INT. {}{n} - DAY\n\n{}\n\n", line().split(' ').next().unwrap().to_uppercase(), (0..20).map(|_| line()).collect::<Vec<_>>().join("\n\n"))
    };
    let (mut old, mut new) = (String::new(), String::new());
    for n in 0..400 {
        let kept = scene(n);
        old += &(kept.clone() + &scene(n));
        new += &(kept + &scene(n));
    }
    let b = Bench::new();
    let (old, new) = (b.file("old.fountain", old), b.file("new.fountain", new));
    let time = |a, z| b.time("script-compare", json!({"file": a, "old": z})).1;
    let (same, rewritten) = (time(&old, &old), time(&new, &old));
    println!("800 scenes: unchanged {same:.1} s, half rewritten {rewritten:.1} s");
    assert!(rewritten < 4. * same + 2., "unchanged {same:.1} s, half rewritten {rewritten:.1} s");
}

/// 500 edits in one job must cost little more than none.
#[test]
fn many_edits_in_one_job() {
    let b = Bench::new();
    let f = b.file("s.fountain", script(1000, |i| format!("INT. ROOM {i} - DAY")));
    let (r, at) = b.ok("script-shots", json!({"file": f}));
    let edits: Vec<Value> = list(&r["shots"]).iter().step_by(4).take(500).map(|x| json!({"do": "change", "shot": x["id"], "set": {"description": "Mine"}})).collect();
    let (_, none) = b.time("script-shots", json!({"file": f, "previous": at}));
    let (_, many) = b.time("script-shots", json!({"file": f, "previous": at, "edits": edits}));
    println!("{} shots: no edits {none:.1} s, {} edits {many:.1} s", list(&r["shots"]).len(), edits.len());
    assert!(edits.len() == 500 && many < 2. * none + 1., "{none:.1} s and {many:.1} s");
}

/// Every version replaces half the scenes in the same room, so the list of cut scenes keeps growing.
#[test]
fn cut_scenes_do_not_slow_down_later_versions() {
    let b = Bench::new();
    let mut fresh = 0;
    let mut scene = || {
        fresh += 1;
        let line = |l: usize| (0..9).map(|w| format!("word{fresh}x{}", l * 9 + w)).collect::<Vec<_>>().join(" ");
        format!("INT. ROOM - DAY\n\n{}.\n\n", (0..20).map(line).collect::<Vec<_>>().join(".\n\n"))
    };
    let mut scenes: Vec<String> = (0..600).map(|_| scene()).collect();
    let (mut previous, mut took) = (Value::Null, Vec::new());
    for version in 0..4 {
        let f = b.file(&format!("{version}.fountain"), scenes.concat());
        let ((_, at), used) = b.time("script-breakdown", json!({"file": f, "previous": previous}));
        let kept: Value = serde_json::from_str(&fs::read_to_string(at.with_file_name("script.json")).unwrap()).unwrap();
        assert_eq!(kept["retired"].as_array().map_or(0, Vec::len), 300 * version);
        took.push(used);
        previous = json!(at);
        scenes.iter_mut().step_by(2).for_each(|s| *s = scene());
    }
    println!("600 scenes, versions 1 to 4: {took:.1?} s");
    assert!(took[3] < 3. * took[1] + 1., "{took:.1?}");
}

/// One endless scene in which an answer about a name changes how every second line is read.
#[test]
fn many_lost_lines_in_one_scene_are_explained_quickly() {
    let b = Bench::new();
    let lines: String = (0..3000).map(|i| format!("{}\nLine number {i} of the long talk goes here.\n\n", ["BASECAMP", "MARA"][i % 2])).collect();
    let f = b.file("s.fountain", format!("INT. HALL - DAY\n\n{lines}"));
    let (_, at) = b.ok("script-shots", json!({"file": f}));
    let (_, plain) = b.time("script-compare", json!({"file": f, "previous": at}));
    let ((r, _), answered) = b.time("script-compare", json!({"file": f, "previous": at, "names": {"places": ["BASECAMP"]}}));
    println!("3,000 names in one scene: compare {plain:.1} s, after an answer {answered:.1} s");
    assert!(list(&r["shots"]).iter().any(|x| list(&x["reasons"]).len() >= 1500));
    assert!(answered < 3. * plain + 2., "{plain:.1} s and {answered:.1} s");
}
