mod common;
use common::*;
use serde_json::{json, Value};

/// The shape `script-shots` returned for a small two-scene script, repeated to make ten shots.
fn script(scenes: usize) -> Value {
    let (mut list, mut shots) = (Vec::new(), Vec::new());
    for n in 1..=scenes {
        let beat = |k: usize| format!("e{n}.{k}");
        let id = format!("sc{n}");
        list.push(json!({"scene": id, "number": null, "heading": format!("INT. ROOM {n} - NIGHT"), "line": 1, "shots": 5, "beats": [
            {"beat": beat(1), "line": 1, "text": "MARA climbs.", "covered": true},
            {"beat": beat(2), "line": 2, "text": "(whispered) That was never lit, not in all my thirty years up here.", "covered": true},
            {"beat": beat(3), "line": 3, "text": "Then who lit it?", "covered": true}]}));
        let mut shot = |k: usize, framing: &str, who: &[&str], text: &str, covers: &[usize], reason: &str| shots.push(json!({
            "id": format!("t{n}{k}"), "number": format!("{n}{}", ["A", "B", "C", "D", "E"][k]), "scene": format!("sc{n}"), "framing": framing, "movement": "static",
            "subject": who, "description": text, "covers": covers.iter().map(|c| beat(*c)).collect::<Vec<_>>(), "lines": [1], "reason": reason, "origin": "draft", "needs_check": []}));
        shot(0, "wide", &[], "ROOM, the whole space", &[], "Shows where we are");
        shot(1, "full", &["MARA"], "MARA climbs.", &[1], "Someone or something moves through the scene");
        shot(2, "two_shot", &["MARA", "TOM"], "MARA and TOM talk", &[2, 3], "Holds the whole conversation");
        shot(3, "over_the_shoulder", &["MARA"], "MARA speaks", &[2], "Lets you cut between speakers");
        shot(4, "over_the_shoulder", &["TOM"], "TOM speaks", &[3], "Lets you cut between speakers");
    }
    json!({"preset": "script-shots", "scenes": list, "shots": shots, "omitted_beats": []})
}

fn shot<'a>(story: &'a Value, id: &str) -> &'a Value {
    story["scenes"].as_array().unwrap().iter().flat_map(|s| s["shots"].as_array().unwrap()).find(|s| s["id"] == id).unwrap()
}

#[test]
fn ten_shots_from_a_script() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let story = call("story-create", &root, json!({"title": "The Lantern", "rate": "24", "width": 1920, "height": 1080, "shots": script(2)})).unwrap()["story"].clone();
    let names: Vec<&str> = story["bible"].as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Mara", "Tom"], "one entry for each name");
    assert_eq!(reopen(&root)["status"].as_object().unwrap().len(), 10);
    assert_eq!((&story["scenes"][1]["heading"], &story["scenes"][1]["time"]), (&json!("INT. ROOM 2 - NIGHT"), &json!("night")));
    let talk = shot(&story, "t12");
    assert_eq!(talk["dialogue"], json!([
        {"character": "mara", "text": "That was never lit, not in all my thirty years up here.", "delivery": "whispered"},
        {"character": "tom", "text": "Then who lit it?", "delivery": ""}]));
    // 16 words: 16 / 2.5 + 0.8 = 7.2, rounded up to 7.5.
    assert_eq!((&talk["seconds"], &shot(&story, "t10")["seconds"], &shot(&story, "t13")["seconds"]), (&json!(7.5), &json!(3), &json!(6)));
    assert!(talk["notes"].as_str().unwrap().contains("estimate"));
    assert_eq!(talk["cast"], json!([{"character": "mara", "wears": null}, {"character": "tom", "wears": null}]));
}

#[test]
fn a_new_script_never_replaces_a_persons_words() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = call("story-create", &root, json!({"title": "L", "rate": "24", "width": 640, "height": 360, "shots": script(2)})).unwrap()["story"].clone();
    story["scenes"][0]["shots"][1]["description"] = json!("My own words");
    story["bible"][0]["name"] = json!("Margaret");
    save(&root, &mut story);
    let clip_file = t.path().join("a.mp4");
    clip(&clip_file, 24, "24", &[]);
    add(&root, "t24", &clip_file, "one").unwrap();
    let base = reopen(&root)["story"]["revision"].clone();

    let mut new = script(3);
    new["shots"][1]["description"] = json!("MARA runs.");
    new["shots"][1]["framing"] = json!("wide");
    new["shots"][3]["description"] = json!("MARA shouts");
    let gone = new["shots"].as_array_mut().unwrap().remove(9);
    assert_eq!(gone["id"], "t24");
    let r = call("script-update", &root, json!({"base_revision": base, "shots": new})).unwrap();
    assert_eq!((r["added"].as_array().unwrap().len(), &r["changed"], &r["orphaned"]), (5, &json!(["t11", "t13"]), &json!(["t24"])));
    let now = &r["story"];
    assert_eq!((&shot(now, "t11")["description"], &shot(now, "t11")["framing"]), (&json!("My own words"), &json!("wide")));
    assert_eq!((&shot(now, "t13")["description"], &shot(now, "t24")["chosen"]), (&json!("MARA shouts"), &json!("t24-v1")));
    assert_eq!(now["bible"].as_array().unwrap().len(), 2, "a renamed character is not added again");
    assert_eq!(now["scenes"].as_array().unwrap().len(), 3);
    let again = call("script-update", &root, json!({"base_revision": now["revision"], "shots": new})).unwrap();
    assert_eq!((&again["added"], &again["changed"]), (&json!([]), &json!([])));
    assert_eq!(call("script-update", &root, json!({"base_revision": base, "shots": new})).unwrap_err().code, "changed_elsewhere");
}
