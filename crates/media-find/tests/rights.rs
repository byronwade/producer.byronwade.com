//! Refused footage stays refused, whatever happens to the file.
mod common;
use common::*;
use serde_json::json;
use std::fs;

#[test]
fn a_clip_moved_out_of_a_refused_folder_stays_refused() {
    let b = Bench::new();
    fs::create_dir(b.footage("client")).unwrap();
    colored(&b.footage("client/secret.mp4"), &["red"], 3.);
    look(&b);
    b.rights(json!({"refuse": [b.footage("client")], "note": "Client has not signed"}));
    assert!(suggested(&b).is_empty(), "control");
    fs::rename(b.footage("client/secret.mp4"), b.footage("b-roll 7.mp4")).unwrap();
    assert_eq!(look(&b)["moved"], 1);
    assert!(suggested(&b).is_empty(), "refused footage was suggested: {:?}", suggested(&b));
}

#[test]
fn a_copy_stays_refused_when_the_original_is_deleted() {
    let b = Bench::new();
    colored(&b.footage("secret.mp4"), &["red"], 3.);
    fs::copy(b.footage("secret.mp4"), b.footage("copy.mp4")).unwrap();
    look(&b);
    b.rights(json!({"refuse": [b.footage("secret.mp4")]}));
    assert!(suggested(&b).is_empty(), "control");
    fs::remove_file(b.footage("secret.mp4")).unwrap();
    b.fake("find-index", json!({"paths": "footage", "forget_missing": true})).unwrap();
    assert!(suggested(&b).is_empty(), "refused footage was suggested: {:?}", suggested(&b));
}

#[test]
fn a_refused_clip_stays_refused_when_its_old_name_is_reused() {
    let b = Bench::new();
    colored(&b.footage("a.mp4"), &["red"], 3.);
    look(&b);
    b.rights(json!({"refuse": [b.footage("a.mp4")]}));
    assert!(suggested(&b).is_empty(), "control");
    fs::rename(b.footage("a.mp4"), b.footage("old.mp4")).unwrap();
    colored(&b.footage("a.mp4"), &["green"], 3.);
    look(&b);
    assert!(suggested(&b).is_empty(), "refused footage was suggested: {:?}", suggested(&b));
}

#[test]
fn a_refusal_works_however_the_folder_is_written() {
    let b = Bench::new();
    fs::create_dir(b.footage("client")).unwrap();
    colored(&b.footage("client/secret.mp4"), &["red"], 3.);
    look(&b);
    let plain = b.dir.path().display().to_string();
    let mut leaks = vec![];
    for odd in [format!("{plain}/footage/client/"), format!("{plain}/footage//client"), format!("{plain}/footage/./client")] {
        b.rights(json!({"refuse": [odd]}));
        if !suggested(&b).is_empty() { leaks.push(odd.clone()) }
        b.rights(json!({"clear": [odd]}));
    }
    assert!(leaks.is_empty(), "accepted, but did nothing: {leaks:?}");
}

/// Remembering must not go too far: each way of lifting a refusal still works.
#[test]
fn a_refusal_can_be_lifted() {
    let b = Bench::new();
    fs::create_dir(b.footage("client")).unwrap();
    colored(&b.footage("client/a.mp4"), &["red"], 2.);
    colored(&b.footage("mine.mp4"), &["0xd01010"], 2.);
    look(&b);
    // Clearing the rule.
    let r = b.rights(json!({"refuse": [b.footage("client")]}));
    assert_eq!((&r["rules"][0]["clips"], suggested(&b)), (&json!(1), vec!["mine.mp4".to_string()]), "{r}");
    let r = b.rights(json!({"clear": [b.footage("client")]}));
    assert_eq!((&r["still_refused"], suggested(&b).len()), (&json!([]), 2), "{r}");
    // Moved out, then allowed by name. Allowing the folder around it is not enough.
    b.rights(json!({"refuse": [b.footage("client")]}));
    fs::rename(b.footage("client/a.mp4"), b.footage("b.mp4")).unwrap();
    look(&b);
    let r = b.rights(json!({"allow": [b.dir.path().join("footage")]}));
    assert_eq!((r["still_refused"].as_array().unwrap().len(), suggested(&b)), (1, vec!["mine.mp4".to_string()]), "{r}");
    let r = b.rights(json!({"allow": [b.footage("b.mp4")]}));
    assert_eq!((&r["still_refused"], suggested(&b).len()), (&json!([]), 2), "{r}");
    // Allowing one copy while another is still refused lifts nothing, and says so.
    fs::copy(b.footage("b.mp4"), b.footage("client/again.mp4")).unwrap();
    look(&b);
    let r = b.rights(json!({"allow": [b.footage("b.mp4")]}));
    assert_eq!((r["still_refused"].as_array().unwrap().len(), suggested(&b)), (1, vec!["mine.mp4".to_string()]), "{r}");
}

#[test]
fn a_renamed_clip_keeps_one_rule_that_can_be_cleared() {
    let b = Bench::new();
    colored(&b.footage("a.mp4"), &["red"], 2.);
    look(&b);
    b.rights(json!({"refuse": [b.footage("a.mp4")]}));
    fs::rename(b.footage("a.mp4"), b.footage("b.mp4")).unwrap();
    look(&b);
    assert!(suggested(&b).is_empty());
    let r = b.rights(json!({"clear": [b.footage("b.mp4")]}));
    assert_eq!((&r["rules"], suggested(&b)), (&json!([]), vec!["b.mp4".to_string()]), "{r}");
}
