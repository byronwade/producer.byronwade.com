//! What a person decided must live through any order of jobs, and through scenes that go and return.
mod common;
use common::*;
use serde_json::{json, Value};
use std::fs;

const TWO: &str = "INT. OFFICE - DAY\n\nLena hides a ledger under the map.\n\nEXT. PIER - NIGHT\n\nA dog barks.\n";
const PIER: &str = "EXT. PIER - NIGHT\n\nA dog barks.\n";

fn names(r: &Value) -> Vec<&str> {
    list(&r["scenes"]).iter().flat_map(|x| list(&x["items"])).map(|i| s(&i["name"])).collect()
}

fn mine(r: &Value) -> bool {
    list(&r["shots"]).iter().any(|x| x["description"] == "My own framing")
}

#[test]
fn a_script_json_already_in_the_folder_is_not_overwritten() {
    let b = Bench::new();
    let folder = b.dir.path().join("my film");
    fs::create_dir(&folder).unwrap();
    let mine = folder.join("script.json");
    let words = "INT. KITCHEN - DAY\n\nThe only copy of this draft.\n";
    fs::write(&mine, words).unwrap();
    job("script-parse", &folder, json!({"file": mine}));
    assert_eq!(fs::read_to_string(&mine).unwrap(), words);
}

#[test]
fn jobs_refuse_a_used_folder_and_failed_ones_leave_nothing() {
    let b = Bench::new();
    let f = b.file("1.fountain", TWO);
    let (_, list_at) = b.ok("script-shots", json!({"file": f}));
    for (preset, config) in [("script-parse", json!({"file": f})), ("script-breakdown", json!({"file": f})), ("script-shots", json!({"file": f})), ("script-compare", json!({"file": f, "old": f}))] {
        let out = b.dir.path().join(format!("used {preset}"));
        fs::create_dir(&out).unwrap();
        fs::write(out.join("script.json"), "mine").unwrap();
        let r = job(preset, &out, config);
        assert!(s(&r["error"]).contains("already holds a script.json"), "{r}");
        assert_eq!(fs::read_to_string(out.join("script.json")).unwrap(), "mine");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    }
    // The same folder works once the settings are right.
    let out = b.dir.path().join("again");
    assert!(job("script-compare", &out, json!({"file": f, "shots": list_at, "links": [{"id": 1}]}))["error"].is_string());
    assert!(job("script-compare", &out, json!({"file": f, "shots": list_at}))["error"].is_null());
}

#[test]
fn corrections_survive_a_parse_or_compare_in_between() {
    let b = Bench::new();
    let f = b.file("1.fountain", TWO);
    let (_, fixed) = b.ok("script-breakdown", json!({"file": f, "corrections": [{"do": "remove", "name": "map", "category": "props"}]}));
    for step in ["script-parse", "script-compare"] {
        let (_, middle) = b.ok(step, json!({"file": f, "previous": fixed}));
        let r = b.ok("script-breakdown", json!({"file": f, "previous": middle})).0;
        assert!(!names(&r).contains(&"map"), "{step} lost the correction");
    }
}

#[test]
fn edited_shots_survive_a_breakdown_in_between() {
    let b = Bench::new();
    let f = b.file("1.fountain", TWO);
    let (r, one) = b.ok("script-shots", json!({"file": f}));
    let edit = json!([{"do": "change", "shot": r["shots"][0]["id"], "set": {"description": "My own framing"}}]);
    let (_, two) = b.ok("script-shots", json!({"file": f, "previous": one, "edits": edit}));
    let (_, three) = b.ok("script-breakdown", json!({"file": f, "previous": two}));
    let r = b.ok("script-shots", json!({"file": f, "previous": three})).0;
    assert!(list(&r["shots"]).iter().any(|x| x["description"] == "My own framing"));
}

#[test]
fn shots_of_a_cut_scene_come_back_with_it() {
    let b = Bench::new();
    let (f, cut) = (b.file("1.fountain", TWO), b.file("2.fountain", PIER));
    let (r, one) = b.ok("script-shots", json!({"file": f}));
    let edit = json!([{"do": "change", "shot": r["shots"][0]["id"], "set": {"description": "My own framing"}}]);
    let (_, two) = b.ok("script-shots", json!({"file": f, "previous": one, "edits": edit}));
    let (r, three) = b.ok("script-shots", json!({"file": cut, "previous": two}));
    assert_eq!(list(&r["orphaned_shots"]).len(), 1);
    let back = b.ok("script-shots", json!({"file": f, "previous": three})).0;
    assert!(back["scenes"][0]["shots"].as_u64() > Some(0), "the restored scene has no shots at all");
    let still = b.ok("script-shots", json!({"file": cut, "previous": three})).0;
    assert_eq!(list(&still["orphaned_shots"]).len(), 1, "the handed back shot is gone after one more job");
}

#[test]
fn a_new_scene_does_not_take_over_old_corrections() {
    let b = Bench::new();
    let r = b.ok("script-breakdown", json!({"file": b.file("1.fountain", TWO)})).0;
    let map = list(&r["scenes"][0]["items"]).iter().find(|i| i["name"] == "map").unwrap()["id"].clone();
    let (_, one) = b.ok("script-breakdown", json!({"file": b.file("1.fountain", TWO), "corrections": [{"do": "remove", "item": map}]}));
    let (_, two) = b.ok("script-breakdown", json!({"file": b.file("2.fountain", PIER), "previous": one}));
    let other = format!("{PIER}\nINT. OFFICE - DAY\n\nThree pirates burn a map over candles while thunder rolls outside.\n");
    let r = b.ok("script-breakdown", json!({"file": b.file("3.fountain", other), "previous": two})).0;
    assert!(names(&r).contains(&"map"), "{:?}", names(&r));
}

/// The same, when the new scene replaces the old one in a single step.
#[test]
fn another_scene_in_the_same_room_is_not_a_revision() {
    let b = Bench::new();
    let fix = json!([{"do": "remove", "name": "map", "category": "props"}]);
    let r = b.ok("script-breakdown", json!({"file": b.file("1.fountain", TWO)})).0;
    let map = list(&r["scenes"][0]["items"]).iter().find(|i| i["name"] == "map").unwrap()["id"].clone();
    let (_, one) = b.ok("script-breakdown", json!({"file": b.file("1.fountain", TWO), "corrections": [{"do": "remove", "item": map}]}));
    let other = b.file("2.fountain", format!("INT. OFFICE - DAY\n\nThree pirates burn a map over candles while thunder rolls outside.\n\n{PIER}"));
    let r = b.ok("script-breakdown", json!({"file": other, "previous": one})).0;
    assert!(names(&r).contains(&"map"), "{:?}", names(&r));
    assert_eq!(list(&r["unplaced_corrections"]).len(), 1);
    // A correction for the whole script does hold for new scenes.
    let (_, all) = b.ok("script-breakdown", json!({"file": b.file("1.fountain", TWO), "corrections": fix}));
    assert!(!names(&b.ok("script-breakdown", json!({"file": other, "previous": all})).0).contains(&"map"));
}

/// Cutting a scene the way a numbered script does, for two versions, and then bringing it back.
#[test]
fn an_omitted_scene_returns_with_its_corrections_and_shots() {
    let b = Bench::new();
    for (number, cut) in [(" #7#", "OMITTED #7#"), ("", "OMITTED")] {
        let whole = TWO.replace("OFFICE - DAY", &format!("OFFICE - DAY{number}"));
        let (f, cut) = (b.file("1.fountain", &whole), b.file("2.fountain", format!("{cut}\n\n{PIER}")));
        let r = b.ok("script-breakdown", json!({"file": f})).0;
        let map = list(&r["scenes"][0]["items"]).iter().find(|i| i["name"] == "map").unwrap()["id"].clone();
        let (_, a) = b.ok("script-breakdown", json!({"file": f, "corrections": [{"do": "remove", "item": map}]}));
        let (first, a) = b.ok("script-shots", json!({"file": f, "previous": a}));
        let edit = json!([{"do": "change", "shot": first["shots"][0]["id"], "set": {"description": "My own framing"}}]);
        let (edited, a) = b.ok("script-shots", json!({"file": f, "previous": a, "edits": edit}));
        let (gone, a) = b.ok("script-shots", json!({"file": cut, "previous": a}));
        assert!(!mine(&gone) && list(&gone["orphaned_shots"]).iter().any(|x| x["description"] == "My own framing"), "{gone}");
        assert_eq!(list(&gone["unplaced_corrections"]).len(), 1);
        let (_, a) = b.ok("script-breakdown", json!({"file": cut, "previous": a}));
        let (told, a) = b.ok("script-compare", json!({"file": f, "previous": a}));
        // Without a number, nothing ties the "OMITTED" line to the scene it stood for.
        assert_eq!((&told["summary"]["removed"], list(&told["unplaced_corrections"]).len()), (&json!(number.is_empty() as u8), 0), "{told}");
        let back = b.ok("script-shots", json!({"file": f, "previous": a})).0;
        assert_eq!(back["shots"], edited["shots"], "number {number:?}");
        assert!(list(&back["orphaned_shots"]).is_empty());
        assert_eq!(back["scenes"][0]["scene"], edited["scenes"][0]["scene"]);
    }
}

/// The approval belongs to the script it was given for, not to whatever the last job read.
#[test]
fn approval_is_measured_against_the_approved_script() {
    let b = Bench::new();
    let f = b.file("1.fountain", TWO);
    let (_, one) = b.ok("script-shots", json!({"file": f, "approve": true, "accept_omitted": true}));
    let (_, two) = b.ok("script-breakdown", json!({"file": f, "previous": one}));
    assert_eq!(b.ok("script-shots", json!({"file": f, "previous": two})).0["approved"], true);
    let new = b.file("2.fountain", TWO.replace("under the map", "behind the map"));
    let (_, two) = b.ok("script-breakdown", json!({"file": new, "previous": one}));
    let r = b.ok("script-shots", json!({"file": new, "previous": two})).0;
    assert_eq!(r["approved"], false);
    assert!(list(&r["shots"]).iter().any(|x| x["needs_check"][0].as_str().is_some_and(|n| n.contains("Lena hides a ledger under the map."))), "{}", r["shots"]);
    // Approved again after a cut, the list stays approved while nothing else changes.
    let cut = b.file("3.fountain", PIER);
    let (r, three) = b.ok("script-shots", json!({"file": cut, "previous": one}));
    assert_eq!(r["approved"], false);
    let (_, four) = b.ok("script-shots", json!({"file": cut, "previous": three, "approve": true, "accept_omitted": true}));
    let (r, five) = b.ok("script-shots", json!({"file": cut, "previous": four}));
    assert_eq!((&r["approved"], list(&r["orphaned_shots"]).len()), (&json!(true), 1));
    // The returning scene needs a new look, and has its shots.
    let r = b.ok("script-shots", json!({"file": f, "previous": five})).0;
    assert_eq!((&r["approved"], r["scenes"][0]["shots"].as_u64()), (&json!(false), Some(1)));
}

/// Past 24 shots the slate goes from 4Z to 4AA, which sorts before 4B as text.
#[test]
fn a_long_scene_returns_in_its_own_order() {
    let b = Bench::new();
    let lines: String = (0..30).map(|i| format!("CLOSE ON lamp number {i}.\n\n")).collect();
    let (f, cut) = (b.file("1.fountain", format!("INT. HALL - DAY\n\n{lines}{PIER}")), b.file("2.fountain", PIER));
    let (r, a) = b.ok("script-shots", json!({"file": f, "max_shots_per_scene": 40, "approve": true, "accept_omitted": true}));
    assert!(r["scenes"][0]["shots"].as_u64() > Some(26));
    let (_, a) = b.ok("script-shots", json!({"file": cut, "previous": a}));
    let (_, a) = b.ok("script-shots", json!({"file": cut, "previous": a}));
    assert_eq!(b.ok("script-shots", json!({"file": f, "previous": a})).0["shots"], r["shots"]);
}
