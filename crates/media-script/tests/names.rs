//! Names in capitals that could be a person or a place: people are never lost, doubt is always
//! shown, and one answer settles a name for the whole script and for later jobs.
mod common;
use common::*;
use serde_json::{json, Value};

fn who(r: &Value) -> Vec<&str> {
    list(&r["characters"]).iter().map(|c| s(&c["name"])).collect()
}
fn asked(r: &Value) -> Vec<(&str, &str)> {
    list(&r["unsure"]).iter().map(|u| (s(&u["name"]), s(&u["read_as"]))).collect()
}

#[test]
fn someone_who_only_talks_about_others_stays_a_speaker() {
    let b = Bench::new();
    for (name, says, story) in [
        ("OWEN", "Petra sleeps in the barn now.", "Rain."), ("LIO", "Petra hides the letters.", "Petra runs into Lio."), ("DAWN", "Petra drives the van.", "A door slams."),
        ("NIKO", "The baker leaves at five.", "Petra reaches Niko."), ("SABLE", "She keeps bees.", "Petra looks in. Sable."), ("TOWER", "Runway two is clear.", "Static."),
        ("TOWER", "The jet turns left.", "Static."), ("MIDNIGHT", "Petra hides the map.", "Static."),
    ] {
        let page = format!("INT. TOWER - DAWN\n\n{story}\n\nPETRA\nAre you sure?\n\n{name}\n{says}\n\nPETRA\nThank you.\n");
        for file in ["a.fountain", "a.txt", "a.md"] {
            let page = if file == "a.md" { page.replace("INT.", "## INT.") } else { page.clone() };
            let r = b.text(file, &page);
            assert_eq!(who(&r), ["PETRA", name], "{file}");
            assert_eq!(asked(&r), [("PETRA", "speaker"), (name, "speaker")], "{file}");
        }
    }
}

#[test]
fn repeated_places_are_asked_about_once() {
    let b = Bench::new();
    for uses in 1..=5 {
        for (file, sep) in [("a.fountain", "\n"), ("a.txt", "\n"), ("a.txt", ": ")] {
            for words in ["Trucks idle", "Crates everywhere.", "Mara doesn't look up.", "The stove hisses.", "A sign: \"Are you lost?\""] {
                let mut page = String::from("EXT. RIDGE - DAY\n\nMara walks to the quarry gate.\n\nMARA\nI can see you.\n\n");
                (0..uses).for_each(|_| page += &format!("QUARRY GATE{sep}{words}\n\nMARA\nI know.\n\n"));
                let r = b.text(file, &page);
                assert_eq!((who(&r), asked(&r)), (vec!["MARA", "QUARRY GATE"], vec![("MARA", "speaker"), ("QUARRY GATE", "speaker")]), "{uses} {file} {words}");
                assert_eq!((list(&r["unsure"][1]["lines"]).len(), list(&r["warnings"]).len()), (uses, 1));
                assert!(s(&r["unsure"][1]["question"]).ends_with("Does \"QUARRY GATE\" speak?"));
            }
        }
    }
    // In small letters after a colon, used three times.
    let r = b.text("b.txt", &format!("HOST: Hi.\n\n{}", "BASECAMP: trucks idle.\n\n".repeat(3)));
    assert_eq!(asked(&r), [("HOST", "speaker"), ("BASECAMP", "speaker")]);
}

/// What stands under a name never settles it. Each of these once hid the question.
#[test]
fn no_words_under_a_name_hide_the_question() {
    let b = Bench::new();
    for under in ["No one looks up.", "The wind knocks you sideways.", "An OK sign glows.", "Is that smoke?", "(empty now)\nTents flap.", "It's snowing.", "Thank you cards hang on a string."] {
        for name in ["BASECAMP", "BASECAMP (NIGHT)", "LOWER YARD", "LOWER YARD (OFFICE)", "BASECAMP (OFF SEASON)", "BASECAMP (VOICES INSIDE)"] {
            for file in ["a.fountain", "a.txt"] {
                let r = b.text(file, &format!("EXT. RIDGE - DAY\n\nThe basecamp smells of smoke. The lower yard floods.\n\nMARA (V.O.)\nI see it.\n\n{name}\n{under}\n\nMARA\nWe made it.\n"));
                assert_eq!(asked(&r), [(name.split(" (").next().unwrap(), "speaker")], "{name} {under}");
                assert_eq!(list(&r["warnings"]).len(), 1);
            }
        }
    }
}

#[test]
fn names_the_writer_marked_are_not_asked_about() {
    let b = Bench::new();
    let r = b.text("a.fountain", "INT. DINER - DAY\n\nRain.\n\n@Ann\nSoup is cold.\n\nWAITER (O.S.)\nThe kitchen closes at ten.\n\nROLF (CONT'D)\nNobody came.\n\nANN\nI know.\n");
    assert_eq!((who(&r).len(), asked(&r), &r["warnings"]), (3, vec![], &json!([])));
}

/// "OTTO:" is a name, not the end of "CUT TO:".
#[test]
fn names_that_end_in_to_are_kept_once() {
    let b = Bench::new();
    for name in ["OTTO", "SANTO", "BENITO", "TITO", "ROBERTO", "ERNESTO", "AUGUSTO", "MR. DITTO"] {
        for (file, line) in [("a.txt", format!("{name}: We open at six.")), ("a.txt", format!("{name}:\nWe open at six.")), ("a.fountain", format!("{name}:\nWe open at six.")), ("a.md", format!("**{name}:** We open at six."))] {
            let r = b.text(file, &format!("MARA: Hello.\n\n{line}\n\n{name}\nAnd close at ten.\n\nCUT TO:\n\nMARA: Fine.\n"));
            let found = who(&r);
            assert_eq!(found.iter().filter(|n| n.contains("TO")).collect::<Vec<_>>(), [&name], "{file} {line}: {found:?}");
        }
    }
    // An answer brings back a name that looks like a label.
    let page = "MARA: Hello.\n\nTIP: We open at six.\n";
    let file = b.file("tip.txt", page);
    assert_eq!(who(&b.text("a.txt", page)), ["MARA"]);
    let r = b.ok("script-parse", json!({"file": file, "names": {"speakers": ["Tip", "MARA"]}})).0;
    assert_eq!((who(&r), &r["warnings"]), (vec!["MARA", "TIP"], &json!(["No scene headings were found, so the script is one scene."])));
}

/// A place stays out of the cast and out of the shots, and nothing says that the script changed.
#[test]
fn a_place_is_no_person_in_any_later_job() {
    let b = Bench::new();
    for name in ["BASECAMP", "QUARRY GATE", "HARBOR OFFICE", "RELAY STATION", "NORTH PIER", "SAWMILL"] {
        let file = b.file("a.fountain", format!("EXT. RIDGE - DAY\n\nWind.\n\nMARA\nI can see the tents.\n\n{name}\nTrucks idle.\n\nMARA\nWe made it.\n"));
        let (r, first) = b.ok("script-shots", json!({"file": file, "approve": true, "accept_omitted": true}));
        assert!(r["shots"].to_string().contains(name));
        let names = json!({"places": [name]});
        let (r, _) = b.ok("script-breakdown", json!({"file": file, "names": names}));
        let cast: Vec<&str> = list(&r["totals"]).iter().filter(|t| t["category"] == "cast").map(|t| s(&t["name"])).collect();
        assert_eq!(cast, ["MARA"], "{name}");
        let (r, _) = b.ok("script-shots", json!({"file": file, "names": names}));
        assert!(list(&r["shots"]).iter().all(|x| x["subject"].is_array() && !x["subject"].to_string().contains(name)), "{}", r["shots"]);
        let (r, _) = b.ok("script-compare", json!({"file": file, "shots": first, "names": names}));
        assert_eq!((&r["summary"]["same"], &r["summary"]["changed"]), (&json!(1), &json!(0)));
        assert!(!r.to_string().contains("no longer says") && r.to_string().contains("read differently now: Trucks idle."), "{}", r["shots"]);
        let (r, _) = b.ok("script-shots", json!({"file": file, "previous": first, "names": names}));
        assert!(r["approved"] == false && !r.to_string().contains("no longer says") && !r.to_string().contains("The script changed after"), "{}", r["approval_lost"]);
        // Another scene, where a line became speech, did change.
        let scene = "\nINT. HALL - DAY\n\nPETRA\n\nHello there.\n";
        let page = std::fs::read_to_string(&file).unwrap() + scene;
        let (old, new) = (b.file("old.fountain", &page), b.file("new.fountain", page.replace("PETRA\n\n", "PETRA\n")));
        let (_, saved) = b.ok("script-parse", json!({"file": old}));
        let (r, _) = b.ok("script-compare", json!({"file": new, "previous": saved, "names": names}));
        assert_eq!((&r["scenes"][0]["status"], &r["scenes"][1]["status"]), (&json!("same"), &json!("changed")));
        // Words in capitals right below do not make a new name of it.
        let file = b.file("c.fountain", format!("EXT. RIDGE - DAY\n\nWind.\n\nMARA\nI see.\n\n{name}\nTV flickers.\n\nMARA\nHm.\n\n{name}\nID badges hang.\n"));
        let (r, _) = b.ok("script-breakdown", json!({"file": file, "names": names}));
        assert_eq!(list(&r["totals"]).iter().filter(|t| t["category"] == "cast").map(|t| s(&t["name"])).collect::<Vec<_>>(), ["MARA"]);
        // A real change is still called one.
        let file = b.file("b.fountain", "EXT. RIDGE - DAY\n\nWind.\n\nMARA\nI can see the tents.\n\nMARA\nWe made it.\n");
        let (r, _) = b.ok("script-shots", json!({"file": file, "previous": first}));
        assert!(r["shots"].to_string().contains("The script no longer says: Trucks idle."));
    }
}

const PAGE: &str = "EXT. RIDGE - DAY\n\nWind.\n\nMARA\nI can see the tents.\n\nQUARRY\nCrates everywhere.\n\nOWEN\nMara sleeps in the barn now.\n\nKITCHEN\nThe kettle boils.\n\nINT. KITCHEN - DAY\n\nQUARRY\nLights out.\n\nHOB\nThe tide turns.\n";

#[test]
fn one_answer_settles_a_name_for_every_job() {
    let b = Bench::new();
    let file = b.file("a.fountain", PAGE);
    let names = json!({"speakers": ["owen", "KITCHEN:", "MARA"], "places": ["Quarry"]});
    let (r, receipt) = b.ok("script-parse", json!({"file": file, "names": names}));
    assert_eq!((who(&r), asked(&r)), (vec!["MARA", "OWEN", "KITCHEN", "HOB"], vec![("HOB", "speaker")]));
    assert_eq!(r["names"], names);
    let actions = list(&r["scenes"]).iter().flat_map(|x| list(&x["elements"])).filter(|e| e["kind"] == "action" && s(&e["text"]).starts_with("QUARRY\n")).count();
    assert_eq!(actions, 2);
    // Later jobs need no second answer, and a newer one replaces it.
    let mut last = receipt;
    for preset in ["script-breakdown", "script-shots", "script-compare", "script-breakdown"] {
        let (r, next) = b.ok(preset, json!({"file": file, "previous": last}));
        assert_eq!((asked(&r), &r["names"]), (vec![("HOB", "speaker")], &names), "{preset}");
        last = next;
    }
    let r = b.ok("script-parse", json!({"file": file, "previous": last, "names": {"speakers": ["QUARRY"], "places": ["HOB"]}})).0;
    assert_eq!((who(&r), asked(&r)), (vec!["MARA", "QUARRY", "OWEN", "KITCHEN"], vec![]));
    // A saved version was read before the new answer, and the result says so.
    let warned = |r: &Value| list(&r["warnings"]).iter().any(|w| s(w).contains("newer than the earlier version"));
    assert!(warned(&b.ok("script-compare", json!({"file": file, "previous": last, "names": {"places": ["HOB"]}})).0));
    assert!(!warned(&b.ok("script-compare", json!({"file": file, "previous": last})).0));
    // Two files compared with one answer show no change in the cast.
    let r = b.ok("script-compare", json!({"file": file, "old": file, "names": names})).0;
    assert_eq!((&r["summary"]["changed"], &r["summary"]["added"]), (&json!(0), &json!(0)));
}

#[test]
fn answers_count_in_final_draft_and_mistakes_are_plain() {
    let b = Bench::new();
    let p = |k: &str, t: &str| format!("<Paragraph Type=\"{k}\"><Text>{t}</Text></Paragraph>");
    let xml = format!("<FinalDraft><Content>{}{}{}{}{}</Content></FinalDraft>", p("Scene Heading", "INT. A - DAY"), p("Character", "QUARRY"), p("Dialogue", "Crates."), p("Character", "ANN"), p("Dialogue", "Hi."));
    let file = b.file("a.fdx", xml);
    assert_eq!(who(&b.ok("script-parse", json!({"file": file})).0), ["QUARRY", "ANN"]);
    assert_eq!(who(&b.ok("script-parse", json!({"file": file, "names": {"places": ["QUARRY"]}})).0), ["ANN"]);
    let r = b.ok("script-parse", json!({"file": file, "names": {"places": ["QUARY"]}})).0;
    assert!(s(&r["warnings"][0]).contains("You answered for \"QUARY\""), "{}", r["warnings"]);
    for (names, says) in [(json!({"place": ["A"]}), "cannot use \"place\""), (json!({"places": "A"}), "lists of names"), (json!({"places": ["Ann"], "speakers": ["ANN"]}), "in both speakers and places"), (json!(["A"]), "must be an object")] {
        let r = b.run("script-parse", json!({"file": file, "names": names})).0;
        assert!(s(&r["error"]).contains(says), "{r}");
    }
}
