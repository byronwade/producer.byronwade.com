mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

/// Everything the job left behind and said.
fn everything(result: &Value, out: &std::path::Path) -> String {
    fs::read_dir(out).unwrap().map(|f| fs::read_to_string(f.unwrap().path()).unwrap()).collect::<String>() + &result.to_string()
}

fn pack(out: &std::path::Path) -> Value {
    serde_json::from_slice(&fs::read(out.join("context.json")).unwrap()).unwrap()
}

#[test]
fn nothing_private_and_no_folder_gets_out() {
    let (s, f) = built();
    // Places of files hidden in things that are otherwise fine to show.
    let mut lines = A.to_vec();
    lines.push((70., "Look in C:\\SECRET-SPOKEN\\apples for the apple photos."));
    s.write("in/a.json", &transcript(&f.a, &lines));
    let mut lib: Value = serde_json::from_slice(&fs::read(s.path("in/lib.json")).unwrap()).unwrap();
    lib["clips"][1]["tags"] = json!(["/home/SECRET-TAG/apple"]);
    s.write("in/lib.json", &lib);
    let mut cut = movie(&f.a, &f.b);
    cut["markers"][0]["name"] = json!("apple at ~/SECRET-MARKER/x");
    s.write("in/cut.json", &cut);
    s.run("index-update", json!({"thorough": true}));

    let ask = [json!({"words": "apple farm orchard secret check rough", "match": "any"}), json!({"kinds": ["line", "script_line", "scene", "shot", "source", "asset", "edit", "clip", "marker", "note"]}), json!({"words": "secret libnote", "match": "any"})];
    // The fixture does hold the secrets, and a search for the person does show them.
    assert!(s.search(json!({"words": "libnote", "notes": true})).to_string().contains("SECRET-FOLDER"));
    let home = s.dir.path().file_name().unwrap().to_string_lossy().into_owned();
    let mut held = 0;
    for mut q in ask {
        q["limit_bytes"] = json!(200_000);
        let (v, out) = s.try_run("index-context", q).unwrap();
        let all = everything(&v, &out);
        assert!(!all.contains("SECRET-"), "{all}");
        assert!(!all.contains(&home) && !all.contains("lcindex") && !all.contains(":\\"));
        held += v["left_out"]["looks_like_a_file_path"].as_u64().unwrap();
        assert!(v["left_out"]["private_notes"].is_null());
    }
    assert!(held >= 5, "{held}");
    let e = s.fail("index-context", json!({"recording": f.a}));
    assert!(e.contains("place of a file") && !e.contains("SECRET"));
    let note = s.search(json!({"kinds": "note", "notes": true}))["hits"][0]["id"].clone();
    s.fail("index-context", json!({"ids": note}));
    assert!(s.fail("index-context", json!({"words": "x", "notes": true})).contains("no setting"));
}

#[test]
fn a_pack_is_never_over_its_limit_and_counts_what_it_left() {
    let s = Show::new();
    let lines: Vec<String> = (0..300).map(|i| format!("Apfel {i} \u{6771}\u{4eac} \u{1f34e} \u{201c}gr\u{fc}n\u{201d} {}", "wörter ".repeat(i % 17).trim())).map(|l| l.trim().to_string()).collect();
    let spoken: Vec<(f64, &str)> = lines.iter().enumerate().map(|(i, l)| (i as f64 * 15., l.as_str())).collect();
    let a = s.text("a.mp4");
    let t = s.write("a.json", &transcript(&a, &spoken));
    s.update(&[("transcript", &t)]);
    let mut last = 0;
    for limit in (1000..60_000).step_by(1777) {
        let (v, out) = s.try_run("index-context", json!({"words": "apfel", "limit_bytes": limit})).unwrap();
        let bytes = fs::metadata(out.join("context.json")).unwrap().len() as usize;
        assert!(bytes <= limit && v["bytes"].as_u64() == Some(bytes as u64), "{bytes} of {limit}");
        let p = pack(&out);
        let items = p["items"].as_array().unwrap().len();
        assert_eq!(items as u64 + p["left_out"]["no_room"].as_u64().unwrap(), 300);
        assert!(items >= last);
        // It is filled, not just small.
        assert!(limit - bytes < 700 || items == 300, "{bytes} of {limit}");
        last = items;
    }
    assert!(last > 100);
}

#[test]
fn a_pack_cites_what_it_holds() {
    let (s, _) = built();
    let (_, out) = s.try_run("index-context", json!({"words": "apple"})).unwrap();
    let p = pack(&out);
    let line = p["items"].as_array().unwrap().iter().find(|i| i["kind"] == "line" && i["speaker"]["name"] == "Rosa").unwrap();
    assert_eq!((line["recording"]["name"].as_str(), line["start"].as_f64(), &line["matched"][0]["word"]), (Some("a.mp4"), Some(10.), &json!("apple")));
    assert!(line["recording"]["file"].is_null());
    // The id leads back to the same thing.
    assert_eq!(s.run("index-related", json!({"id": line["id"]}))["item"]["text"], line["text"]);
    assert!(s.fail("index-context", json!({})).contains("what the pack is about"));
}
