//! Precision and recall against pages annotated by hand, all original.
//!
//! "blind" is the figure to quote: those pages were written and annotated after the rules were
//! frozen, measured once, and nothing was adjusted to them. "fresh" was the first blind set. It
//! scored 0.81 precision and 0.56 recall, was then used to improve the rules, and no longer counts.
//! "held-out" was written before the rules but with the author still remembering it. Rules and pages
//! have the same author, so scripts by other people may score lower.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

fn stem(w: &str) -> String {
    let w = w.to_lowercase();
    let w = w.trim_end_matches("'s");
    if w.ends_with("ss") { w.into() } else { w.trim_end_matches("es").trim_end_matches('s').into() }
}
fn head(name: &str) -> String {
    stem(name.split(|c: char| c.is_whitespace() || c == '-').next_back().unwrap_or(""))
}
fn same(category: &str, a: &str, b: &str) -> bool {
    let words = |t: &str| t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>();
    match category {
        "sets" => words(a) == words(b),
        "cast" => {
            let (a, b) = (words(a), words(b));
            a.iter().all(|w| b.contains(w)) || b.iter().all(|w| a.contains(w))
        }
        _ => head(a) == head(b),
    }
}

/// Category to (right, suggested, expected).
type Score = BTreeMap<String, [usize; 3]>;

fn score(set: &str, confidence: &str, show: bool) -> Score {
    let bench = Bench::new();
    let mut total = Score::new();
    let mut files: Vec<_> = fs::read_dir(pages(set)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().unwrap() == "items").collect();
    files.sort();
    for items in files {
        let page = ["fountain", "md", "txt"].iter().map(|x| items.with_extension(x)).find(|p| p.exists()).unwrap();
        let truth: Vec<(usize, String, String)> = fs::read_to_string(&items).unwrap().lines().map(|l| {
            let mut p = l.split('|');
            (p.next().unwrap().parse().unwrap(), p.next().unwrap().into(), p.next().unwrap().into())
        }).collect();
        let (r, _) = bench.ok("script-breakdown", json!({"file": page, "confidence": confidence}));
        let mut hit = vec![false; truth.len()];
        let mut wrong: Vec<String> = Vec::new();
        for (i, scene) in list(&r["scenes"]).iter().enumerate() {
            for item in list(&scene["items"]) {
                let (category, name) = (s(&item["category"]), s(&item["name"]));
                let row = total.entry(category.into()).or_default();
                row[1] += 1;
                let found = truth.iter().enumerate().find(|(k, t)| !hit[*k] && t.0 == i + 1 && t.1 == category && same(category, name, &t.2));
                match found {
                    Some((k, _)) => { hit[k] = true; row[0] += 1; }
                    None => wrong.push(format!("{}|{category}|{name} ({})", i + 1, s(&item["reason"]))),
                }
            }
        }
        truth.iter().for_each(|t| total.entry(t.1.clone()).or_default()[2] += 1);
        if show {
            let missed: Vec<_> = truth.iter().zip(&hit).filter(|t| !t.1).map(|(t, _)| format!("{}|{}|{}", t.0, t.1, t.2)).collect();
            println!("{}\n  missed {missed:?}\n  extra {wrong:?}", page.file_name().unwrap().to_string_lossy());
        }
    }
    total
}

fn print(name: &str, score: &Score) -> (f64, f64) {
    let all = score.values().fold([0; 3], |a, r| [a[0] + r[0], a[1] + r[1], a[2] + r[2]]);
    for (c, r) in score.iter().map(|(c, r)| (c.as_str(), *r)).chain([("ALL", all)]) {
        println!("{name:8} {c:9} right {:3} of {:3} suggested and {:3} expected: precision {:.2} recall {:.2}", r[0], r[1], r[2], r[0] as f64 / r[1].max(1) as f64, r[0] as f64 / r[2].max(1) as f64);
    }
    (all[0] as f64 / all[1] as f64, all[0] as f64 / all[2] as f64)
}

#[test]
fn breakdown_against_annotated_pages() {
    print("tuning", &score("tuning", "low", true));
    let show = std::env::var("SHOW_HELD_OUT").is_ok();
    let (precision, recall) = print("held-out", &score("held", "low", show));
    let fresh = print("fresh", &score("fresh", "low", true));
    let blind = print("blind", &score("blind", "low", true));
    let strict = print("medium+", &score("blind", "medium", false));
    println!("blind {blind:?}, seen {fresh:?}, without low confidence {strict:?}");
    // Floors well under the measured values, to catch a regression.
    assert!(precision > 0.6 && recall > 0.6);
}

#[test]
fn every_suggestion_quotes_the_file() {
    let bench = Bench::new();
    let mut checked = 0;
    for set in ["tuning", "held", "fresh", "blind"] {
        for page in fs::read_dir(pages(set)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().unwrap() != "items") {
            let source = fs::read_to_string(&page).unwrap();
            let (r, _): (Value, _) = bench.ok("script-breakdown", json!({"file": page}));
            for v in list(&r["scenes"]).iter().flat_map(|s| list(&s["items"])).flat_map(|i| list(&i["evidence"])) {
                let quote = s(&v["quote"]).split('\n').next().unwrap();
                assert!(at(&source, &v["line"], &v["column"]).starts_with(quote), "{page:?} {v}");
                checked += 1;
            }
        }
    }
    println!("{checked} quotes found at their line and column");
    assert!(checked > 250);
}
