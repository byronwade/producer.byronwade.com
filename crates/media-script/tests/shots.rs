mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::HashSet, fs};

/// Covered and omitted beats must be all beats, once, counted from the raw lists.
fn balanced(r: &Value) {
    let all: Vec<&str> = list(&r["scenes"]).iter().flat_map(|x| list(&x["beats"])).map(|x| s(&x["beat"])).collect();
    let covered: HashSet<&str> = list(&r["shots"]).iter().flat_map(|x| list(&x["covers"])).map(s).collect();
    let omitted: HashSet<&str> = list(&r["omitted_beats"]).iter().map(|x| s(&x["beat"])).collect();
    assert_eq!(all.len(), all.iter().collect::<HashSet<_>>().len(), "repeated beat");
    assert!(covered.is_disjoint(&omitted));
    assert_eq!(covered.union(&omitted).copied().collect::<HashSet<_>>(), all.iter().copied().collect::<HashSet<_>>());
    let ids: HashSet<&str> = list(&r["shots"]).iter().map(|x| s(&x["id"])).collect();
    assert_eq!(ids.len(), list(&r["shots"]).len(), "repeated shot");
}

#[test]
fn every_page_and_style_accounts_for_every_beat() {
    let b = Bench::new();
    for page in ["tuning", "held", "fresh", "blind"].iter().flat_map(|f| fs::read_dir(pages(f)).unwrap()).map(|e| e.unwrap().path()).filter(|p| p.extension().unwrap() != "items") {
        let mut counts = Vec::new();
        for style in [json!({"coverage": "light"}), json!({}), json!({"coverage": "full"}), json!({"coverage": "full", "max_shots_per_scene": 2}), json!({"movement": "none"}), json!({"avoid": ["insert", "close_up", "tracking"]})] {
            let mut c = style.clone();
            c["file"] = json!(page);
            let r = b.ok("script-shots", c).0;
            balanced(&r);
            let shots = list(&r["shots"]);
            if style["max_shots_per_scene"] == 2 {
                assert!(list(&r["scenes"]).iter().all(|x| x["shots"].as_u64().unwrap() <= 2));
            }
            if style["movement"] == "none" {
                assert!(shots.iter().all(|x| x["movement"] == "static" || x["reason"] == "The script asks for it"));
            }
            if style["avoid"].is_array() {
                assert!(shots.iter().all(|x| x["framing"] != "insert" && x["framing"] != "close_up" && x["movement"] != "tracking"));
            }
            counts.push(format!("{} shots {} of {} beats omitted", shots.len(), list(&r["omitted_beats"]).len(), r["beats"]));
        }
        println!("{}: {counts:?}", page.file_name().unwrap().to_string_lossy());
    }
}

const SCRIPT: &str = "INT. DINER - NIGHT #4#\n\nRain on the windows. ELI walks to the counter.\n\nHe picks up a menu. CLOSE ON the price, crossed out.\n\nELI\nCoffee.\n\nRUTH\nIt's closed.\n\nELI (V.O.)\nIt was never closed.\n\nEli smiles.\n\nEXT. DINER - DAY #5#\n\nEmpty lot.\n";

#[test]
fn coverage_framing_and_movement() {
    let b = Bench::new();
    let r = b.ok("script-shots", json!({"file": b.file("d.fountain", SCRIPT)})).0;
    let got: Vec<String> = list(&r["shots"]).iter().map(|x| format!("{} {} {} {}", s(&x["number"]), s(&x["framing"]), s(&x["movement"]), x["lines"])).collect();
    println!("{got:#?}");
    assert_eq!(got, ["4A wide static [3]", "4B full tracking [3]", "4C insert static [5]", "4D close_up static [5]", "4E two_shot static [7,10]", "4F over_the_shoulder static [7]", "4G over_the_shoulder static [10]", "4H close_up static [16]", "5A wide pan [20]"]);
    let omitted = list(&r["omitted_beats"]);
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0]["text"] == "It was never closed." && s(&omitted[0]["reason"]).starts_with("Voice-over"));
}

#[test]
fn edit_approve_then_revise() {
    let b = Bench::new();
    let f = b.file("d.fountain", SCRIPT);
    let (r, one) = b.ok("script-shots", json!({"file": f}));
    let id = |n: &str| list(&r["shots"]).iter().find(|x| x["number"] == n).unwrap()["id"].clone();
    let voice = r["omitted_beats"][0]["beat"].clone();
    let scene = r["scenes"][0]["scene"].clone();
    // Approval needs an answer about the beat nobody covers.
    let refused = b.run("script-shots", json!({"file": f, "previous": one, "approve": true})).0;
    assert!(s(&refused["error"]).contains("1 beats have no shot"), "{refused}");
    let (e, two) = b.ok("script-shots", json!({"file": f, "previous": one, "edits": [
        {"do": "remove", "shot": id("4C")},
        {"do": "change", "shot": id("4E"), "set": {"framing": "medium", "movement": "push_in", "description": "Across the counter"}},
        {"do": "add", "scene": scene, "framing": "wide", "description": "Neon through rain", "covers": [voice]},
        {"do": "move", "shot": id("4H"), "after": null}]}));
    balanced(&e);
    let shots = list(&e["shots"]);
    assert_eq!((&shots[0]["id"], &shots[0]["number"]), (&id("4H"), &json!("4A")));
    let edited = shots.iter().find(|x| x["id"] == id("4E")).unwrap();
    assert_eq!((&edited["framing"], &edited["movement"], &edited["origin"]), (&json!("medium"), &json!("push_in"), &json!("edited")));
    let left: Vec<&str> = list(&e["omitted_beats"]).iter().map(|x| s(&x["text"])).collect();
    assert_eq!(left, ["He picks up a menu."]);
    let (ok, three) = b.ok("script-shots", json!({"file": f, "previous": two, "approve": true, "accept_omitted": true}));
    assert_eq!((&ok["approved"], &ok["shots"]), (&json!(true), &e["shots"]));
    // Unchanged script: still approved, still the same list.
    let same = b.ok("script-shots", json!({"file": f, "previous": three})).0;
    assert_eq!((&same["approved"], &same["shots"]), (&json!(true), &e["shots"]));
    // One line changes in the script: the approved list is kept, marked, and no longer approved.
    let new = b.file("d2.fountain", SCRIPT.replace("It's closed.", "Kitchen's closed, love."));
    let r = b.ok("script-shots", json!({"file": new, "previous": three})).0;
    balanced(&r);
    assert_eq!(r["approved"], false);
    assert_eq!(list(&r["shots"]).len(), shots.len());
    let marked: Vec<&Value> = list(&r["shots"]).iter().filter(|x| !list(&x["needs_check"]).is_empty()).collect();
    assert_eq!(marked.len(), 2, "{marked:#?}");
    assert!(marked.iter().all(|x| s(&x["needs_check"][0]).contains("It's closed.")));
    assert!(list(&r["omitted_beats"]).iter().any(|x| x["text"] == "Kitchen's closed, love."));
    // The diner scene is cut: its shots are handed back, not lost.
    let cut = b.file("d3.fountain", "EXT. DINER - DAY #5#\n\nEmpty lot.\n");
    let r = b.ok("script-shots", json!({"file": cut, "previous": three})).0;
    assert_eq!(list(&r["orphaned_shots"]).len(), shots.len() - 1);
}

fn beats(r: &Value) -> Vec<&str> {
    list(&r["scenes"]).iter().flat_map(|x| list(&x["beats"])).map(|b| s(&b["text"])).collect()
}
fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Checked against the marks a person put on each line, not against this program's own list.
#[test]
fn every_line_a_person_marked_as_story_is_in_a_beat() {
    let b = Bench::new();
    let (mut found, mut lost) = (0, Vec::new());
    for page in fs::read_dir(pages("lines")).unwrap().map(|e| e.unwrap().path()) {
        let marked = fs::read_to_string(&page).unwrap();
        let (codes, source): (Vec<&str>, Vec<&str>) = marked.trim_end_matches('\n').split('\n').map(|l| l.split_once('\t').unwrap()).unzip();
        let name = page.file_name().unwrap().to_string_lossy().into_owned();
        let r = b.ok("script-shots", json!({"file": b.file(&name, source.join("\n"))})).0;
        let all = words(&beats(&r).join(" "));
        for (code, line) in codes.iter().zip(&source).filter(|(c, _)| c.starts_with(['A', 'D', 'P', 'L', 'G', 'O'])) {
            // A note or the address of a link after the words is not story.
            let line = line.split("[[").next().unwrap().split("](").next().unwrap();
            if all.contains(&words(line)) { found += 1 } else { lost.push(format!("{name} {code} {line}")) }
        }
    }
    // The other pages have no marks. Everything but headings, names, notes, cuts and the title counts.
    let (marked, sets) = (found, ["tuning", "held", "fresh", "blind"]);
    for page in sets.iter().flat_map(|f| fs::read_dir(pages(f)).unwrap()).map(|e| e.unwrap().path()).filter(|p| p.extension().unwrap() == "fountain") {
        let source = fs::read_to_string(&page).unwrap();
        let all = words(&beats(&b.ok("script-shots", json!({"file": page})).0).join(" "));
        let body = &source[source.find("INT.").into_iter().chain(source.find("EXT.")).min().unwrap()..];
        for line in body.lines().filter(|l| !l.starts_with(['#', '=', '>', '.', '@']) && !l.starts_with("[[") && !l.starts_with("INT") && !l.starts_with("EXT")) {
            // A name on its own line, with or without "(V.O.)".
            let name = line.split('(').next().unwrap();
            if words(line).is_empty() || !name.is_empty() && !name.contains(char::is_lowercase) {
                continue;
            }
            if all.contains(&words(line)) { found += 1 } else { lost.push(format!("{page:?} {line}")) }
        }
    }
    println!("{marked} marked lines and {} others are in a beat, {} are not", found - marked, lost.len());
    assert!(lost.is_empty() && marked >= 29 && found > 200, "{marked} {found} {lost:#?}");
}

#[test]
fn lyrics_and_interrupted_speech_are_beats() {
    let b = Bench::new();
    let song = b.file("s.fountain", "INT. STAGE - NIGHT\n\nThe band starts.\n\n~I left my heart on platform nine\n\nThey bow.\n");
    let r = b.ok("script-shots", json!({"file": song})).0;
    let text: String = [("Scene Heading", "INT. BAR - DAY"), ("Character", "ANN"), ("Dialogue", "One."), ("Action", "She drinks."), ("Dialogue", "Two.")]
        .iter().map(|(k, t)| format!("<Paragraph Type=\"{k}\"><Text>{t}</Text></Paragraph>")).collect();
    let bar = b.ok("script-shots", json!({"file": b.file("s.fdx", format!("<FinalDraft><Content>{text}</Content></FinalDraft>"))})).0;
    assert!(beats(&r).iter().any(|t| t.contains("platform nine")), "{:?}", beats(&r));
    assert!(beats(&bar).contains(&"Two."), "{:?}", beats(&bar));
}

const TWO: &str = "INT. OFFICE - DAY\n\nLena hides a ledger under the map.\n\nEXT. PIER - NIGHT\n\nA dog barks.\n";

#[test]
fn approval_is_lost_when_the_scene_moves_to_another_place_and_time() {
    let b = Bench::new();
    let (_, one) = b.ok("script-shots", json!({"file": b.file("1.fountain", TWO), "approve": true, "accept_omitted": true}));
    let new = b.file("2.fountain", TWO.replace("INT. OFFICE - DAY", "EXT. DESERT - NIGHT"));
    let r = b.ok("script-shots", json!({"file": new, "previous": one})).0;
    assert_eq!(r["approved"], false, "still approved with \"{}\"", s(&r["shots"][0]["description"]));
}

#[test]
fn a_voice_that_leaves_the_picture_ends_the_approval() {
    let b = Bench::new();
    let (_, one) = b.ok("script-shots", json!({"file": b.file("d.fountain", SCRIPT), "approve": true, "accept_omitted": true}));
    let new = b.file("d2.fountain", SCRIPT.replace("RUTH\n", "RUTH (O.S.)\n"));
    let r = b.ok("script-shots", json!({"file": new, "previous": one})).0;
    assert_eq!(r["approved"], false);
    assert!(list(&r["omitted_beats"]).iter().any(|x| x["text"] == "It's closed."));
}

#[test]
fn a_new_style_says_where_it_was_not_used() {
    let b = Bench::new();
    let f = b.file("d.fountain", SCRIPT);
    let (r, one) = b.ok("script-shots", json!({"file": f, "names": {"speakers": ["RUTH"]}}));
    assert!(list(&r["style_not_applied"]).is_empty() && list(&r["warnings"]).is_empty());
    let edit = json!([{"do": "change", "shot": r["shots"][0]["id"], "set": {"movement": "pan"}}]);
    let (e, two) = b.ok("script-shots", json!({"file": f, "previous": one, "edits": edit}));
    assert!(list(&e["style_not_applied"]).is_empty());
    let (r, three) = b.ok("script-shots", json!({"file": f, "previous": two, "avoid": ["wide"]}));
    assert_eq!(r["style_not_applied"], json!([r["scenes"][0]["scene"]]));
    assert!(s(&r["warnings"][0]).contains("not used for 1 scene"), "{}", r["warnings"]);
    let framing = |r: &Value, scene: usize| list(&r["shots"]).iter().find(|x| x["scene"] == r["scenes"][scene]["scene"]).unwrap()["framing"].clone();
    assert_eq!((framing(&r, 0), framing(&r, 1)), (json!("wide"), json!("full")));
    // It keeps saying so, until the style is the one those shots were made with.
    assert_eq!(list(&b.ok("script-shots", json!({"file": f, "previous": three})).0["style_not_applied"]).len(), 1);
    assert!(list(&b.ok("script-shots", json!({"file": f, "previous": three, "avoid": []})).0["warnings"]).is_empty());
}

#[test]
fn wrong_types_in_an_edit_are_refused() {
    let b = Bench::new();
    let f = b.file("1.fountain", "INT. SHOP - DAY\n\nEli walks in.\n\nELI\nHi.\n");
    let (r, one) = b.ok("script-shots", json!({"file": f}));
    let (first, last) = (&r["shots"][0]["id"], &list(&r["shots"]).last().unwrap()["id"]);
    for edit in [json!({"do": "change", "shot": first, "set": {"description": 5}}), json!({"do": "move", "shot": last, "after": 7})] {
        let r = b.run("script-shots", json!({"file": f, "previous": one, "edits": [edit]})).0;
        assert!(r["error"].is_string(), "accepted {edit}");
    }
}

#[test]
fn bad_edits_are_refused() {
    let b = Bench::new();
    let f = b.file("d.fountain", SCRIPT);
    let (r, one) = b.ok("script-shots", json!({"file": f}));
    let (first, other) = (&r["shots"][0]["id"], list(&r["shots"]).last().unwrap()["id"].clone());
    let far = r["scenes"][1]["beats"][0]["beat"].clone();
    for (c, says) in [
        (json!({"edits": [{"do": "change", "shot": first, "set": {"framing": "huge"}}]}), "framing must be one of"),
        (json!({"edits": [{"do": "change", "shot": first, "set": {"covers": [far]}}]}), "its own scene"),
        (json!({"edits": [{"do": "move", "shot": first, "after": other}]}), "own scene"),
        (json!({"edits": [{"do": "remove", "shot": "t-none"}]}), "not in this list"),
        (json!({"edits": [{"do": "change", "shot": first, "set": {"framng": "wide"}}]}), "cannot use \"framng\""),
        (json!({"edits": [{"do": "change", "shot": first, "framing": "wide"}]}), "cannot use \"framing\""),
        (json!({"edits": [{"do": "change", "shot": first, "set": {}}]}), "what to change"),
        (json!({"edits": [{"do": "change", "shot": first}]}), "must be an object"),
        (json!({"edits": [{"do": "move", "shot": first, "atfer": null}]}), "cannot use \"atfer\""),
        (json!({"edits": [{"do": "add", "scene": r["scenes"][0]["scene"], "after": 3}]}), "after must be"),
        (json!({"coverage": "lots"}), "coverage must be one of"),
        (json!({"max_shots_per_scene": 0}), "between 1 and 100"),
        (json!({"avoid": ["blurry"]}), "Unknown framing"),
    ] {
        let mut config = c;
        (config["file"], config["previous"]) = (json!(f), json!(one));
        let r = b.run("script-shots", config).0;
        assert!(s(&r["error"]).contains(says), "{r}");
    }
}
