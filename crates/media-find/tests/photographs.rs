//! AI-12 on real pictures or video, which this repository does not hold. Set LOGICCUT_TEST_PHOTOS
//! to a folder with the files and a queries.json such as {"beach.jpg": ["people running", "the sea"]}.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Measured on 9 photographs and 19 descriptions: 8 found with the usual limit, 4 more only
/// possible, 15 ranked first. No limit was set on these.
#[test]
#[ignore = "a known limit; needs LOGICCUT_TEST_PHOTOS, LOGICCUT_VISION_MODEL and LOGICCUT_ONNXRUNTIME"]
fn finds_what_real_pictures_show() {
    let folder = PathBuf::from(std::env::var_os("LOGICCUT_TEST_PHOTOS").expect("LOGICCUT_TEST_PHOTOS"));
    let wanted: Value = serde_json::from_slice(&std::fs::read(folder.join("queries.json")).unwrap()).unwrap();
    let b = Bench::new();
    b.real("find-index", json!({"paths": [folder]}));
    let (mut asked, mut found, mut maybe, mut first) = (0, 0, 0, 0);
    for (file, queries) in wanted.as_object().unwrap() {
        for query in queries.as_array().unwrap() {
            let r = b.real("find-search", json!({"query": query}));
            let is = |m: &Value| Path::new(m["file"].as_str().unwrap()).file_name().unwrap() == file.as_str();
            let top = b.real("find-search", json!({"query": query, "strictness": 0, "limit": 1}));
            let (moments, possible) = (r["moments"].as_array().unwrap(), r["possible"].as_array().unwrap());
            let here = moments.iter().any(is);
            println!("{file}: {query}: {}", if here { "found" } else if possible.iter().any(is) { "possible" } else { "missed" });
            asked += 1;
            found += here as usize;
            maybe += (!here && possible.iter().any(is)) as usize;
            first += top["moments"].as_array().unwrap().iter().next().is_some_and(is) as usize;
        }
    }
    println!("FOUND {found} of {asked}, and {maybe} more as possible matches; RANKED FIRST {first}");
    assert!(first * 4 >= asked * 3, "too few ranked first");
    assert!(found * 10 >= asked * 8, "too few found");
}
