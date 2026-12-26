//! Possible matches on real pictures, which this repository does not hold. Set PRODUCER_TEST_LIBRARY to
//! a folder with pictures and a questions.json: [{"query": "a dog", "right": ["dog.jpg"], "also": ["wolf.jpg"]}, ...].
//! "right" lists every picture that shows it, and is empty when none does. "also" lists doubtful ones, which
//! count for nothing. "within" limits the question to some of the pictures.
//!
//! The rules were chosen on 30 pictures with 31 present and 29 absent descriptions, and then tried on 34 other
//! pictures. The questions were written down before anything was scored. But two earlier
//! rules for people had been tried on those 34 before the last limit for people was set, so they do not
//! test that limit independently.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn name(m: &Value) -> &str {
    Path::new(m["file"].as_str().unwrap()).file_name().unwrap().to_str().unwrap()
}

#[test]
#[ignore = "needs PRODUCER_TEST_LIBRARY, PRODUCER_VISION_MODEL and PRODUCER_ONNXRUNTIME"]
fn possible_matches_help_and_absent_things_mostly_stay_absent() {
    let folder = PathBuf::from(std::env::var_os("PRODUCER_TEST_LIBRARY").expect("PRODUCER_TEST_LIBRARY"));
    let questions: Vec<Value> = serde_json::from_slice(&std::fs::read(folder.join("questions.json")).unwrap()).unwrap();
    let b = Bench::new();
    b.real("find-index", json!({"paths": [folder]}));
    // Present: found, only possible, neither. Absent: found, only possible, nothing at all.
    let (mut present, mut absent, mut shown) = ([0; 3], [0; 3], [0; 2]);
    for q in &questions {
        let within: Vec<PathBuf> = q["within"].as_array().into_iter().flatten().map(|f| folder.join(f.as_str().unwrap())).collect();
        let r = b.real("find-search", json!({"query": q["query"], "within": within}));
        let (moments, possible) = (r["moments"].as_array().unwrap(), r["possible"].as_array().unwrap());
        let right = |m: &&Value| q["right"].as_array().unwrap().iter().any(|f| f == name(m));
        let doubt = |m: &&Value| q["also"].as_array().into_iter().flatten().any(|f| f == name(m));
        let is_absent = q["right"] == json!([]);
        let place = if is_absent {
            if !moments.is_empty() { 0 } else if !possible.is_empty() { 1 } else { 2 }
        } else if moments.iter().take(3).any(|m| right(&m)) { 0 } else if possible.iter().any(|m| right(&m)) { 1 } else { 2 };
        if is_absent { absent[place] += 1 } else { present[place] += 1 }
        for m in possible.iter().filter(|m| !doubt(m)) { shown[usize::from(!right(&m))] += 1 }
        let list = |l: &[Value]| l.iter().take(3).map(|m| format!("{} {}{}", name(m), m["strength"], if right(&m) { " RIGHT" } else { "" })).collect::<Vec<_>>().join(", ");
        println!("{:34} {} | {} || {}", q["query"].as_str().unwrap(), ["found", "possible", "neither"][place], list(moments), list(possible));
    }
    let [all, none] = [present, absent].map(|l| l.iter().sum::<usize>());
    println!("PRESENT {all}: {} found, {} more as possible, {} missed. ABSENT {none}: {} with a found moment, {} with only possible ones, {} with nothing. POSSIBLE MATCHES {} right, {} wrong",
        present[0], present[1], present[2], absent[0], absent[1], absent[2], shown[0], shown[1]);
    assert!((present[0] + present[1]) * 10 >= all * 8, "too much is missed");
    assert!(absent[2] * 10 >= none * 6 && absent[0] * 10 <= none * 2, "too much is shown for things that are absent");
}
