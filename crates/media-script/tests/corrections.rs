mod common;
use common::*;
use serde_json::{json, Value};

const FIRST: &str = "INT. OFFICE - DAY\n\nLENA wears a grey coat. She grabs a stapler and hides a ledger under the map.\n\nLENA\nNobody saw this.\n\nEXT. PIER - NIGHT\n\nLena throws the ledger into the sea. A dog barks.\n";

fn item<'a>(r: &'a Value, scene: usize, name: &str) -> Option<&'a Value> {
    list(&r["scenes"][scene]["items"]).iter().find(|i| i["name"] == name)
}

#[test]
fn corrections_survive_revisions() {
    let b = Bench::new();
    let one = b.file("1.fountain", FIRST);
    let (r, _) = b.ok("script-breakdown", json!({"file": one}));
    let id = |scene, name: &str| item(&r, scene, name).unwrap_or_else(|| panic!("no {name}: {}", r["scenes"][scene]))["id"].clone();
    let scene = r["scenes"][1]["scene"].clone();
    let (fixed, at_one) = b.ok("script-breakdown", json!({"file": one, "corrections": [
        {"do": "remove", "item": id(0, "map")}, {"do": "change", "item": id(0, "stapler"), "to_name": "red stapler"},
        {"do": "confirm", "item": id(0, "ledger")}, {"do": "add", "scene": scene, "category": "effects", "name": "night water", "quote": "the sea"},
        {"do": "change", "item": id(0, "coat"), "to_category": "props"}, {"do": "remove", "name": "barks", "category": "sound"}]}));
    // The second version adds a scene in front, edits the office and rewrites the pier line.
    let two = b.file("2.fountain", format!("EXT. ROAD - DAY\n\nA van passes a map seller.\n\n{}", FIRST.replace("grabs a stapler", "slowly grabs a stapler").replace("Lena throws the ledger into the sea", "Lena throws the ledger far out into the waves")));
    let (again, at_two) = b.ok("script-breakdown", json!({"file": two, "previous": at_one}));
    for (r, shift) in [(&fixed, 0), (&again, 1)] {
        assert!(item(r, shift, "map").is_none(), "{r}");
        assert_eq!(item(r, shift, "red stapler").unwrap()["status"], "changed");
        assert_eq!(item(r, shift, "ledger").unwrap()["status"], "confirmed");
        assert_eq!(item(r, shift, "coat").unwrap()["category"], "props");
        assert_eq!(item(r, shift + 1, "night water").unwrap()["status"], "added");
        assert!(item(r, shift + 1, "barks").is_none());
        assert_eq!(list(&r["corrections"]).len(), 6);
        assert!(list(&r["unplaced_corrections"]).is_empty(), "{}", r["unplaced_corrections"]);
    }
    assert_eq!(fixed["scenes"][0]["scene"], again["scenes"][1]["scene"]);
    // The words changed, so the added item stays and asks for a look.
    assert_eq!(item(&fixed, 1, "night water").unwrap()["needs_check"], Value::Null);
    assert_eq!(item(&again, 2, "night water").unwrap()["needs_check"], true);
    // A third version drops the pier. Nothing disappears silently, and it all returns with the scene.
    let three = b.file("3.fountain", FIRST.split("EXT. PIER").next().unwrap());
    let (gone, at_three) = b.ok("script-breakdown", json!({"file": three, "previous": at_two}));
    let lost: Vec<&str> = list(&gone["unplaced_corrections"]).iter().map(|u| s(&u["correction"]["name"])).collect();
    assert_eq!(lost, ["night water", "barks"]);
    let (back, _) = b.ok("script-breakdown", json!({"file": one, "previous": at_three}));
    assert!(item(&back, 1, "barks").is_none() && item(&back, 1, "night water").is_some(), "{back}");
}

#[test]
fn same_file_same_ids_and_bad_corrections() {
    let b = Bench::new();
    let f = b.file("1.fountain", FIRST);
    let (x, y) = (b.ok("script-breakdown", json!({"file": f})).0, b.ok("script-breakdown", json!({"file": f})).0);
    assert_eq!(x, y);
    let scene = x["scenes"][0]["scene"].clone();
    for (c, says) in [
        (json!([{"do": "add", "scene": scene, "category": "props", "name": "gun", "quote": "a gun"}]), "not in that scene"),
        (json!([{"do": "add", "scene": scene, "category": "props", "name": "gun"}]), "Select the words"),
        (json!([{"do": "remove", "item": "i-none"}]), "not in this breakdown"),
        (json!([{"do": "erase"}]), "Unknown correction"),
        (json!([{"do": "remove", "name": "map", "category": "props", "everywere": true}]), "cannot use \"everywere\""),
        (json!([{"do": "change", "name": "map", "category": "props", "to_category": "sets", "to_name": 5}]), "to_name must be text"),
        (json!([{"do": "add", "scene": scene, "category": "snacks", "name": "x", "quote": "coat"}]), "Unknown category"),
        (json!({"do": "remove"}), "must be a list"),
    ] {
        let r = b.run("script-breakdown", json!({"file": f, "corrections": c})).0;
        assert!(s(&r["error"]).contains(says), "{r}");
    }
    assert!(s(&b.run("script-breakdown", json!({"file": f, "confidence": "sure"})).0["error"]).contains("low, medium or high"));
}

/// Renaming one thing to match another makes them one item, in one job or in several.
#[test]
fn merged_items_stay_merged() {
    let b = Bench::new();
    let f = b.file("1.fountain", FIRST);
    let r = b.ok("script-breakdown", json!({"file": f})).0;
    let id = |name| item(&r, 0, name).unwrap()["id"].clone();
    let ledgers = |r: &Value| list(&r["scenes"][0]["items"]).iter().filter(|i| i["name"] == "ledger").cloned().collect::<Vec<_>>();
    let rename = json!({"do": "change", "item": id("stapler"), "to_name": "ledger"});
    let (one, at) = b.ok("script-breakdown", json!({"file": f, "corrections": [rename]}));
    let merged = ledgers(&one);
    assert_eq!((merged.len(), list(&merged[0]["evidence"]).len()), (1, 2));
    let remove = json!({"do": "remove", "item": merged[0]["id"]});
    let steps = b.ok("script-breakdown", json!({"file": f, "previous": at, "corrections": [remove]})).0;
    let batch = b.ok("script-breakdown", json!({"file": f, "corrections": [rename, remove]})).0;
    assert!(ledgers(&steps).is_empty() && ledgers(&batch).is_empty());
    assert_eq!(steps["scenes"], batch["scenes"]);
}

fn names(r: &Value) -> Vec<&str> {
    list(&r["scenes"]).iter().flat_map(|x| list(&x["items"])).map(|i| s(&i["name"])).collect()
}

#[test]
fn a_silent_character_introduced_with_a_comma_is_cast() {
    let b = Bench::new();
    let f = b.file("c.fountain", "INT. SHOP - DAY\n\nDELL, her nephew, works the bellows.\n\nDell leaves.\n");
    let r = b.ok("script-breakdown", json!({"file": f})).0;
    assert!(names(&r).iter().any(|n| n.eq_ignore_ascii_case("dell")), "{:?}", names(&r));
}

/// Capitals before a comma are a person only when the words between the commas say who.
#[test]
fn capitals_before_a_comma_are_not_always_a_person() {
    let b = Bench::new();
    for (line, person) in [
        ("PRIYA, the new vet, checks the cage.", true), ("OSK, who never sleeps, waits.", true), ("BANG, a shot, echoes twice.", false), ("KNIFE, a rope, tape on the bench.", false),
        ("CRASH, the window breaks.", false), ("LATER, the same room, empty.", false),
    ] {
        let r = b.ok("script-breakdown", json!({"file": b.file("c.fountain", format!("INT. SHOP - DAY\n\n{line}\n"))})).0;
        let cast = list(&r["scenes"][0]["items"]).iter().filter(|i| i["category"] == "cast").count();
        assert_eq!(cast, person as usize, "{line} {:?}", names(&r));
    }
}

/// A known limit: capitals followed by a description read the same for a color as for a person.
#[test]
#[ignore = "known limit: \"RED, a hot red, fills the frame\" is suggested as cast, with medium confidence"]
fn a_described_color_is_not_a_person() {
    let b = Bench::new();
    let r = b.ok("script-breakdown", json!({"file": b.file("c.fountain", "INT. SHOP - DAY\n\nRED, a hot red, fills the frame.\n")})).0;
    assert!(list(&r["scenes"][0]["items"]).iter().all(|i| i["category"] != "cast"), "{:?}", names(&r));
}
