mod common;
use common::*;
use serde_json::{json, Value};

const OLD: &str = "\
INT. KITCHEN - DAY #1#

MARA fills a kettle and sets out two mugs.

MARA
He said ten o'clock.

EXT. STREET - DAY #2#

A taxi waits. TOM (30) climbs out with a suitcase.

TOM
Keep the change.

INT. KITCHEN - DAY #3#

Tom puts the suitcase down. Mara pours the tea.

MARA
You kept the coat.

TOM
You kept the kettle.

INT. ATTIC - NIGHT #4#

Dust. A trunk under a sheet. Mara lifts out a violin with no strings.

She plucks the air where they should be. A floorboard creaks behind her.

EXT. GARDEN - DAWN #5#

Tom digs. The shovel strikes a tin box.

INT. HALLWAY - DAY #6#

Mara zips up her coat.

MARA
I'm going.
";

/// Scene 1 is new, old scene 4 moved to the front and was edited, old 5 is gone, old 3 lost a prop,
/// old 6 is untouched apart from its number.
const NEW: &str = "\
EXT. HARBOR - DAY #1#

A ferry docks in heavy rain. Gulls scream over the pier.

INT. ATTIC - NIGHT #2#

Dust. A trunk under a sheet. Mara lifts out a violin with no strings.

She plucks the air where they should be. A mirror falls behind her.

INT. KITCHEN - DAY #3#

MARA fills a kettle and sets out two mugs.

MARA
He said ten o'clock.

EXT. STREET - DAY #4#

A taxi waits. TOM (30) climbs out with a suitcase.

TOM
Keep the change.

INT. KITCHEN - DAY #5#

Mara pours the tea.

MARA
You kept the coat.

TOM
You kept the kettle.

INT. HALLWAY - DAY #6#

Mara zips up her coat.

MARA
I'm going.
";

fn row<'a>(r: &'a Value, side: &str, number: &str) -> &'a Value {
    list(&r["scenes"]).iter().find(|s| s[side]["number"] == number).unwrap_or_else(|| panic!("no {side} scene {number}"))
}

#[test]
fn known_revision_is_told_exactly() {
    let b = Bench::new();
    let (old, new) = (b.file("old.fountain", OLD), b.file("new.fountain", NEW));
    let (shots, list_at) = b.ok("script-shots", json!({"file": old, "coverage": "full"}));
    let links = json!([
        {"id": "day 1", "kind": "schedule", "number": "2"}, {"id": "day 2", "kind": "schedule", "number": "5"}, {"id": "day 3", "kind": "schedule", "number": "6"},
        {"id": "kettle.png", "kind": "asset", "number": "1", "item": "kettle"}, {"id": "box.png", "kind": "asset", "number": "5", "item": "tin box"},
        {"id": "trunk.png", "kind": "asset", "number": "4", "item": "trunk"}]);
    let r = b.ok("script-compare", json!({"old": old, "file": new, "shots": list_at, "links": links})).0;
    println!("{}", r["summary"]);
    // old number, new number, status, moved
    for (from, to, status, moved) in [("1", "3", "same", false), ("2", "4", "same", false), ("3", "5", "changed", false), ("4", "2", "changed", true), ("6", "6", "same", false)] {
        let x = row(&r, "old", from);
        assert_eq!((&x["new"]["number"], &x["status"], &x["moved"]), (&json!(to), &json!(status), &json!(moved)), "{x}");
    }
    assert_eq!(row(&r, "old", "5")["status"], "removed");
    assert_eq!(row(&r, "new", "1")["status"], "added");
    assert_eq!(list(&r["scenes"]).len(), 7);
    let attic = row(&r, "old", "4");
    assert_eq!(list(&attic["lines"]).len(), 1);
    assert_eq!((&attic["lines"][0]["change"], &attic["lines"][0]["old_line"], &attic["lines"][0]["new_line"]), (&json!("changed"), &json!(29), &json!(9)));
    assert!(list(&attic["items_added"]).iter().any(|i| i["name"] == "mirror"), "{attic}");
    assert!(list(&row(&r, "old", "3")["items_removed"]).iter().any(|i| i["name"] == "suitcase"));
    // Cast: Tom loses the garden, and nobody else changes scenes.
    let tom = list(&r["cast"]).iter().find(|c| c["name"] == "TOM").unwrap();
    assert_eq!((list(&tom["scenes_lost"]).len(), list(&tom["scenes_gained"]).len()), (1, 0));
    // Shots: exactly those whose words changed or whose scene is gone.
    for shot in list(&r["shots"]) {
        let original = list(&shots["shots"]).iter().find(|s| s["id"] == shot["shot"]).unwrap();
        let covered: Vec<&str> = list(&shots["scenes"]).iter().flat_map(|s| list(&s["beats"])).filter(|x| list(&original["covers"]).contains(&x["beat"])).map(|x| s(&x["text"])).collect();
        let hit = covered.iter().any(|t| ["Tom puts the suitcase", "A floorboard creaks", "Tom digs", "The shovel strikes"].iter().any(|w| t.contains(w)));
        let gone = s(&shot["number"]).starts_with('5');
        assert_eq!(shot["affected"], hit || gone, "{shot} covers {covered:?}");
    }
    let affected: Vec<(&str, bool)> = list(&r["links"]).iter().map(|l| (s(&l["id"]), l["affected"] == true)).collect();
    // Day 1 is still right in content, but its slate number changed, so the schedule must be told.
    assert_eq!(affected, [("day 1", true), ("day 2", true), ("day 3", false), ("kettle.png", true), ("box.png", true), ("trunk.png", true)]);
    assert_eq!(r["links"][0]["new_number"], "4");
    // Comparing with an earlier job gives the same answer as comparing with its file.
    let parsed = b.ok("script-parse", json!({"file": old})).1;
    let from_job = b.ok("script-compare", json!({"previous": parsed, "file": new, "shots": list_at, "links": links})).0;
    for part in ["summary", "scenes", "cast", "assets", "shots", "links"] {
        assert_eq!(from_job[part], r[part], "{part}");
    }
    let same = b.ok("script-compare", json!({"old": old, "file": old, "shots": list_at})).0;
    assert_eq!(same["summary"], json!({"same": 6, "changed": 0, "added": 0, "removed": 0, "omitted": 0, "moved": 0, "renumbered": 0, "shots_affected": 0, "links_affected": 0}));
    assert!(list(&same["cast"]).is_empty() && list(&same["assets"]).is_empty());
}

#[test]
fn split_merge_omit_and_rename() {
    let b = Bench::new();
    let base = "INT. LAB - DAY #1#\n\nAnna mixes the blue powder with water.\n\nThe beaker cracks on the steel bench.\n\nShe wraps her hand in a towel.\n\nSirens rise in the street outside.\n\nShe runs for the fire stairs.\n\nEXT. ROOF - DAY #2#\n\nWind tears at the antenna wires.\n\nOTTO\nJump, Anna. Trust the net below.\n\nINT. VAN - NIGHT #3#\n\nOtto drives without headlights.\n\nOTTO\nNobody followed us tonight.\n";
    let split = base.replace("Sirens rise", "INT. LAB CORRIDOR - DAY #1A#\n\nSirens rise").replace("OTTO", "VIKTOR").replace("Otto", "Viktor");
    let (one, two) = (b.file("1.fountain", base), b.file("2.fountain", &split));
    let r = b.ok("script-compare", json!({"old": one, "file": two})).0;
    assert_eq!(row(&r, "new", "1A")["split_from"]["number"], "1", "{r}");
    let otto = list(&r["cast"]).iter().find(|c| c["name"] == "OTTO").unwrap();
    assert_eq!((&otto["status"], &otto["maybe_renamed_to"]), (&json!("removed"), &json!("VIKTOR")));
    let back = b.ok("script-compare", json!({"old": two, "file": one})).0;
    assert_eq!(row(&back, "old", "1A")["merged_into"]["number"], "1");
    let omitted = b.file("3.fountain", base.split("EXT. ROOF").next().unwrap().to_string() + "OMITTED #2#\n\nINT. VAN" + base.split("INT. VAN").nth(1).unwrap());
    let r = b.ok("script-compare", json!({"old": one, "file": omitted})).0;
    assert_eq!(row(&r, "old", "2")["status"], "omitted", "{r}");
    assert_eq!(r["summary"]["same"], 2);
}

/// A script of scenes that all share one heading, shuffled and edited by a known plan.
#[test]
fn matches_scenes_by_content_not_number() {
    let b = Bench::new();
    let words = ["lamp", "river", "copper", "orchid", "engine", "saddle", "ticket", "violet", "marble", "whistle", "ledger", "candle", "anchor", "pepper", "velvet", "magnet", "harbor", "tunnel", "garlic", "mirror"];
    let mut seed = 11u64;
    let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % n as u64) as usize };
    let scenes: Vec<Vec<String>> = (0..120).map(|_| (0..6).map(|_| format!("The {} meets the {} near a {}.", words[next(20)], words[next(20)], words[next(20)])).collect()).collect();
    let write = |order: &[(usize, Vec<String>)]| order.iter().enumerate().map(|(n, (_, l))| format!("INT. ROOM - DAY #{}#\n\n{}\n\n", n + 1, l.join("\n\n"))).collect::<String>();
    let old: Vec<(usize, Vec<String>)> = scenes.iter().cloned().enumerate().collect();
    let mut new = old.clone();
    for (_, l) in new.iter_mut().step_by(3) {
        l[2] = "Something else entirely happens here now.".into();
        l.remove(4);
    }
    for _ in 0..12 {
        let s = new.remove(next(new.len()));
        new.insert(next(new.len()), s);
    }
    new.drain(40..45);
    let r = b.ok("script-compare", json!({"old": b.file("o.fountain", write(&old)), "file": b.file("n.fountain", write(&new))})).0;
    let (mut right, mut wrong) = (0, 0);
    for s in list(&r["scenes"]).iter().filter(|s| s["old"].is_object() && s["new"].is_object()) {
        let at = |k: &str| s[k]["position"].as_u64().unwrap() as usize - 1;
        if new[at("new")].0 == at("old") { right += 1 } else { wrong += 1 }
    }
    println!("identical headings: {right} of {} scenes matched, {wrong} wrong, moved {}", new.len(), r["summary"]["moved"]);
    assert_eq!((right, wrong), (115, 0));
    assert_eq!(r["summary"]["removed"], 5);
}

#[test]
fn a_script_compared_with_itself_has_no_changes() {
    let b = Bench::new();
    let f = b.file("o.fountain", "INT. A - DAY\n\nHello there.\n\nOMITTED\n\nINT. B - DAY\n\nBye now.\n");
    let r = b.ok("script-compare", json!({"file": f, "old": f})).0;
    assert_eq!((&r["summary"]["added"], &r["summary"]["removed"]), (&json!(0), &json!(0)));
}

#[test]
fn omitted_lines_without_numbers_pair_between_their_neighbors() {
    let b = Bench::new();
    let scene = |n: &str, t: &str| format!("INT. {n} - DAY\n\n{t}\n\n");
    let (one, two, three) = (scene("A", "Hello there."), scene("B", "Bye now."), scene("C", "The lamp falls over."));
    let file = |n: &str, parts: &[&str]| b.file(n, parts.concat());
    let omit = "OMITTED\n\n";
    let old = file("1.fountain", &[&one, omit, &two, omit, omit, &three]);
    for (new, want) in [(vec![one.as_str(), omit, &two, omit, omit, &three], (0, 0)), (vec![&one, &two, omit, omit, &three], (0, 1)), (vec![&one, omit, omit, &two, omit, omit, &three], (1, 0))] {
        let r = b.ok("script-compare", json!({"old": old, "file": file("2.fountain", &new)})).0;
        assert_eq!((&r["summary"]["added"], &r["summary"]["removed"], &r["summary"]["moved"]), (&json!(want.0), &json!(want.1), &json!(0)), "{}", r["summary"]);
    }
}

#[test]
fn clear_errors() {
    let b = Bench::new();
    let f = b.file("a.fountain", OLD);
    let says = |c: Value| s(&b.run("script-compare", c).0["error"]).to_string();
    assert!(says(json!({"file": f})).contains("old version"));
    assert!(says(json!({"file": f, "old": f, "links": [{"id": 1}]})).contains("Each link"));
    assert!(says(json!({"file": f, "previous": f})).contains("incomplete") || says(json!({"file": f, "previous": f})).contains("cannot be read"));
}

/// The shot list that came with the old version is judged without being named a second time.
#[test]
fn a_previous_result_brings_its_own_shot_list() {
    let b = Bench::new();
    let (old, new) = (b.file("old.fountain", OLD), b.file("new.fountain", NEW));
    let (_, made) = b.ok("script-shots", json!({"file": old, "coverage": "full"}));
    let (_, passed_on) = b.ok("script-breakdown", json!({"file": old, "previous": made}));
    let named = b.ok("script-compare", json!({"old": old, "file": new, "shots": made})).0;
    assert!(named["summary"]["shots_affected"].as_u64() > Some(0));
    for previous in [&made, &passed_on] {
        let r = b.ok("script-compare", json!({"previous": previous, "file": new})).0;
        assert_eq!((&r["shots"], &r["summary"], &r["shots_note"]), (&named["shots"], &named["summary"], &Value::Null));
    }
    // Without a list the answer is a reason, not an empty field.
    let parsed = b.ok("script-parse", json!({"file": old})).1;
    for c in [json!({"previous": parsed, "file": new}), json!({"old": old, "file": new})] {
        let r = b.ok("script-compare", c).0;
        assert!(r["shots"].is_null() && r["summary"]["shots_affected"].is_null() && s(&r["shots_note"]).contains("no shot list"), "{}", r["shots_note"]);
    }
}

/// Two versions later, a shot is still behind if its scene moved to the night one version ago.
#[test]
fn shots_are_judged_from_when_the_list_was_made() {
    let b = Bench::new();
    let page = |time: &str, end: &str| format!("INT. BOATHOUSE - {time}\n\nWren coils a wet rope beside the hull.\n\nThe lamp swings over the workbench.\n\nEXT. SLIPWAY - DAY\n\nGulls pick at the nets.\n\n{end}\n");
    let f = |n: &str, t: String| b.file(n, t);
    let made = b.ok("script-shots", json!({"file": f("1.fountain", page("DAY", "A bell rings."))})).1;
    let (first, second) = b.ok("script-compare", json!({"previous": made, "file": f("2.fountain", page("NIGHT", "A bell rings."))}));
    let r = b.ok("script-compare", json!({"previous": second, "file": f("3.fountain", page("NIGHT", "A horn sounds."))})).0;
    let inside = |r: &Value| list(&r["shots"]).iter().filter(|x| s(&x["number"]).starts_with('1')).map(|x| x["affected"] == true).collect::<Vec<_>>();
    assert!(!inside(&first).is_empty() && inside(&first).iter().all(|a| *a) && inside(&r) == inside(&first), "{}", r["shots"]);
}

type Case = (&'static str, [String; 3], [String; 3], Vec<&'static str>);

/// One answer for each line of a shot, whichever job gives it: still here, moved, changed or gone.
#[test]
fn a_line_that_moved_changed_or_went_is_told_the_same_by_both_jobs() {
    let b = Bench::new();
    let page = |one: &str, two: &str, three: &str| format!("INT. HALL - DAY #4#\n\nPetra lights a candle on the stairs.\n\n{one}\n\nEXT. BRIDGE - NIGHT #7#\n\nRain hammers the old iron rails.\n\n{two}\n\nINT. BARN - DAY #9#\n\nHay covers the broken cart.\n\n{three}\n");
    let (door, talk) = ("The door slams shut.", "MARA\nThe bridge is out.");
    let speak = |who: &str, words: &str| format!("{who}\n{words}");
    // Old scenes, new scenes, and what each marked shot says. No mark means every line is still here.
    let cases: Vec<Case> = vec![
        ("same", [door.into(), talk.into(), "".into()], [door.into(), talk.into(), "".into()], vec![]),
        ("moved action", [door.into(), "".into(), "".into()], ["".into(), door.into(), "".into()], vec!["This line moved to scene 7: The door slams shut."]),
        ("moved speech", [talk.into(), "".into(), "".into()], ["".into(), "".into(), talk.into()], vec!["This line moved to scene 9: The bridge is out."]),
        ("moved short line", [speak("MARA", "Yes."), "".into(), "".into()], ["".into(), speak("MARA", "Yes."), "".into()], vec!["This line moved to scene 7: Yes."]),
        // One of two copies moves.
        ("moved copy", ["Bang.\n\nA pause.\n\nBang.".into(), "".into(), "".into()], ["Bang.\n\nA pause.".into(), "Bang.".into(), "".into()], vec!["This line moved to scene 7: Bang."]),
        ("changed", [talk.into(), "".into(), "".into()], [speak("MARA", "The bridge is out, love."), "".into(), "".into()], vec!["This line changed or is read differently now: The bridge is out."]),
        ("reworded", [door.into(), "".into(), "".into()], ["The heavy door slams.".into(), "".into(), "".into()], vec!["This line changed or is read differently now: The door slams shut."]),
        ("gone", [door.into(), "".into(), "".into()], ["".into(), "".into(), "".into()], vec!["The script no longer says: The door slams shut."]),
        // Scene 7 always said it, so nothing moved there.
        ("gone, said elsewhere", [speak("MARA", "Yes."), speak("MARA", "Yes."), "".into()], ["".into(), speak("MARA", "Yes."), "".into()], vec!["This line is gone from its scene: Yes."]),
    ];
    for (name, old, new, want) in cases {
        let write = |n: &str, p: &[String; 3]| b.file(n, page(&p[0], &p[1], &p[2]));
        let (old, new) = (write("old.fountain", &old), write("new.fountain", &new));
        let (made, saved) = b.ok("script-shots", json!({"file": old, "approve": true, "accept_omitted": true}));
        let (told, compared) = b.ok("script-compare", json!({"file": new, "previous": saved}));
        let (redone, _) = b.ok("script-shots", json!({"file": new, "previous": saved}));
        let (after, _) = b.ok("script-shots", json!({"file": new, "previous": compared}));
        let marks = |r: &Value, id: &str, why: &str| -> Vec<(String, Value)> { list(&r["shots"]).iter().map(|x| (s(&x[id]).to_string(), x[why].clone())).collect() };
        let answers = marks(&told, "shot", "reasons");
        assert_eq!(answers, marks(&redone, "id", "needs_check"), "{name}");
        assert_eq!(answers, marks(&after, "id", "needs_check"), "{name}");
        assert_eq!(answers.len(), list(&made["shots"]).len());
        let mut said: Vec<&str> = answers.iter().flat_map(|a| list(&a.1)).map(s).collect();
        let marked = answers.iter().filter(|a| !list(&a.1).is_empty()).count();
        said.dedup();
        assert_eq!(said, want, "{name}");
        assert_eq!((&told["summary"]["shots_affected"], &redone["approved"]), (&json!(marked), &json!(want.is_empty())), "{name}");
    }
}

/// Without scene numbers, a scene is known by its place in the script, as on the slates.
#[test]
fn a_moved_line_names_a_scene_without_a_number_by_its_position() {
    let b = Bench::new();
    let page = |one: &str, two: &str| b.file("a.fountain", format!("INT. HALL - DAY\n\nPetra lights a candle.\n\n{one}\n\nEXT. BRIDGE - NIGHT\n\nRain hammers the rails.\n\n{two}\n"));
    let saved = b.ok("script-shots", json!({"file": page("The door slams shut.", "")})).1;
    let r = b.ok("script-compare", json!({"file": page("", "The door slams shut."), "previous": saved})).0;
    assert_eq!((&r["summary"]["shots_affected"], &r["shots"][0]["reasons"]), (&json!(1), &json!(["This line moved to scene 2: The door slams shut."])));
}

/// Shots of an omitted scene still cover a line that a shot of another scene covers by now.
#[test]
fn a_line_covered_in_two_scenes_is_judged_for_each_of_them() {
    let b = Bench::new();
    let door = "The door slams shut.";
    let hall = |line: &str| format!("INT. HALL - DAY #4#\n\nPetra lights a candle on the stairs.\n\nShe hums an old song.\n\n{line}\n\n");
    let bridge = |line: &str| format!("EXT. BRIDGE - NIGHT #7#\n\nRain hammers the old iron rails.\n\n{line}\n");
    let file = |n: &str, one: String, two: String| b.file(n, one + &two);
    let saved = b.ok("script-shots", json!({"file": file("1.fountain", hall(door), bridge("")), "approve": true, "accept_omitted": true})).1;
    let second = file("2.fountain", "OMITTED #4#\n\n".into(), bridge(door));
    let (r, saved) = b.ok("script-shots", json!({"file": second, "previous": saved}));
    let shot = list(&r["shots"]).iter().find(|x| x["number"] == "7A").unwrap();
    let beats: Vec<&Value> = list(&r["scenes"]).iter().find(|x| x["number"] == "7").unwrap()["beats"].as_array().unwrap().iter().map(|x| &x["beat"]).collect();
    assert!(beats.len() == 2 && list(&r["orphaned_shots"]).iter().any(|x| list(&x["covers"]).contains(beats[1])), "{r}");
    let saved = b.ok("script-shots", json!({"file": second, "previous": saved, "edits": [{"do": "change", "shot": shot["id"], "set": {"covers": beats}}]})).1;
    let third = file("3.fountain", hall(""), bridge(door));
    let r = b.ok("script-shots", json!({"file": third, "previous": saved})).0;
    let now = |n: &str| list(&r["shots"]).iter().find(|x| x["number"] == n).unwrap();
    assert_eq!((&now("7A")["covers"], &now("7A")["needs_check"]), (&json!(beats), &json!([])));
    assert_eq!(now("4A")["needs_check"], json!(["This line moved to scene 7: The door slams shut."]));
    let told = b.ok("script-compare", json!({"file": third, "previous": saved})).0;
    assert_eq!(list(&told["shots"]).iter().find(|x| x["shot"] == shot["id"]).unwrap()["reasons"], json!([]));
}
