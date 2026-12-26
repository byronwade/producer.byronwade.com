//! What a workflow may never do to a person's own files, and what it must notice about them.
mod common;
use common::*;
use media_flow::{files::{self, digest}, recipe};
use serde_json::{json, Value};
use std::fs;

#[test]
fn delivery_renders_again_when_the_projects_media_changed() {
    let b = Bench::new(&["media-deliver", "media-tools"]);
    let film = b.file("media/film.mov", "first version");
    let project = b.file("project.json", &json!({"format": "producer.project/1", "movie": {}, "paths": {"m1": film}, "files": []}).to_string());
    let inputs = json!({"project": project, "destination": b.home.path().join("finished")});
    let mut now = b.go(&json!("delivery"), &inputs);
    while now["status"] == "waiting" { now = b.decide(&now, json!({})) }
    assert_eq!(now["status"], "finished", "{:#}", now["message"]);
    b.calls();
    assert_eq!(b.again()["status"], "finished");
    assert!(b.calls().is_empty(), "control: nothing changed");
    fs::write(&film, "the corrected version").unwrap();
    b.again();
    let calls = b.calls();
    assert!(calls.contains(&"project-render".to_string()), "the old picture was delivered as current");
}

#[test]
fn delivery_receipt_names_the_media_in_the_project() {
    let b = Bench::new(&["media-deliver", "media-tools"]);
    let film = b.file("media/film.mov", "first version");
    let project = b.file("project.json", &json!({"format": "producer.project/1", "movie": {}, "paths": {"m1": film}, "files": []}).to_string());
    let now = b.go(&json!("delivery"), &json!({"project": project, "destination": b.home.path().join("finished")}));
    assert!(now["sources"].to_string().contains("film.mov"), "{}", now["sources"]);
}

/// Media is found through a project inside a project, and through paths written from the project's own folder.
#[test]
fn media_in_a_nested_project_counts_and_exports_are_not_originals() {
    let b = Bench::new(&["media-deliver", "media-tools"]);
    let film = b.file("job/media/film.mov", "first");
    b.file("job/inner.json", &json!({"format": "producer.project/1", "movie": {}, "paths": {"m1": "media/film.mov", "gone": "media/gone.mov", "loop": "outer.json"}}).to_string());
    let outer = b.file("job/outer.json", &json!({"format": "producer.project/1", "movie": {}, "paths": {"p": "inner.json"}}).to_string());
    let to = b.home.path().join("finished");
    let finish = |mut now: Value| {
        while now["status"] == "waiting" { now = b.decide(&now, json!({})) }
        assert_eq!(now["status"], "finished", "{:#}", now["message"]);
        now
    };
    let one = finish(b.go(&json!("delivery"), &json!({"project": outer, "destination": to})));
    let names = |v: &Value| {
        let mut all: Vec<_> = v["sources"].as_array().unwrap().iter().map(|s| s["file"].as_str().unwrap().rsplit(['/', '\\']).next().unwrap().to_string()).collect();
        all.sort();
        all
    };
    assert_eq!(names(&one), ["film.mov", "inner.json", "outer.json"]);
    b.calls();
    fs::write(&film, "second").unwrap();
    let two = finish(b.again());
    assert!(b.calls().contains(&"project-render".into()));
    assert_eq!(names(&two), names(&one));
    // An export that was deleted is made again under the next name, and its checks are about that file.
    let export = two["results"][0]["files"][0]["file"].as_str().unwrap().to_string();
    fs::remove_file(&export).unwrap();
    fs::File::create(&export).unwrap();
    let three = finish(b.again());
    let newest = three["results"][0]["files"][0]["file"].as_str().unwrap();
    assert_ne!(newest, export);
    let checked: Value = serde_json::from_slice(&fs::read(three["results"].as_array().unwrap().iter().find(|r| r["label"] == "Report").unwrap()["files"][0]["file"].as_str().unwrap()).unwrap()).unwrap();
    assert!(checked["checks"].as_array().unwrap().iter().all(|c| c["detail"] != "This file was not checked for faults"), "{checked:#}");
}

#[test]
fn a_source_that_changes_between_two_steps_is_noticed() {
    let b = Bench::new(&["media-transcript", "media-tools", "media-deliver"]);
    let (a, other) = (b.file("a.mov", "old take"), b.file("b.mov", "other"));
    b.behave(json!({"qc": {"do": "slow", "ms": 3000}}));
    let c = begin(&b, &three_steps(), &json!({"a": a, "b": other}));
    until("the second step", || started(&b, "qc"));
    fs::write(&a, "a much newer take").unwrap();
    let done = finish(c);
    // Words from the old take and a picture from the new one do not belong together.
    assert_eq!(done["status"], "failed");
    assert!(done["message"].as_str().unwrap().contains("a.mov changed while this workflow was running"), "{}", done["message"]);
    assert_eq!(done["changed_originals"], json!([a]));
    b.behave(json!({}));
    b.calls();
    let new = b.again();
    assert_eq!((&new["status"], b.calls()), (&json!("finished"), vec!["transcribe".to_string(), "project-render".into()]));
    assert_eq!(new["steps"][2]["items"][0]["sources"][a.to_str().unwrap()], digest(b"a much newer take"));
    let video = |v: &Value| fs::read(v["results"][0]["files"][0]["file"].as_str().unwrap()).unwrap();
    // Put the old take back: the video of the newer one must not be offered as made from it.
    fs::write(&a, "old take").unwrap();
    let back = b.again();
    assert_eq!(b.calls(), ["project-render"]);
    assert_ne!(video(&back), video(&new));
    assert_eq!(back["steps"][2]["items"][0]["sources"][a.to_str().unwrap()], digest(b"old take"));
}

#[test]
fn a_folder_that_changed_is_not_called_unchanged() {
    let b = Bench::new(&["media-library", "media-read"]);
    let clip = b.file("card/a.mov", "a");
    b.file("card/b.mov", "b");
    b.behave(json!({"library-query": {"do": "slow", "ms": 1500}}));
    let c = begin(&b, &json!("organize"), &json!({"folders": [b.home.path().join("card")]}));
    until("the list step", || started(&b, "library-query"));
    fs::write(&clip, "damaged").unwrap();
    fs::remove_file(b.home.path().join("card/b.mov")).unwrap();
    let end = finish(c);
    let folder = end["sources"].as_array().unwrap().iter().find(|s| s["kind"] == "folder").unwrap();
    assert_eq!(folder["unchanged"], false, "{} {folder}", end["status"]);
    assert_eq!(end["original_preserved"], false);
    assert!(end["message"].as_str().unwrap().contains("changed after they were read: card"), "{}", end["message"]);
}

/// Memory cards give the same names to different recordings.
#[test]
fn a_changed_original_is_told_apart_from_another_with_its_name() {
    let b = Bench::new(&["media-transcript", "media-tools", "media-deliver"]);
    let (one, two) = (b.file("card A/clip.mov", "one"), b.file("card B/clip.mov", "two"));
    b.behave(json!({"project-render": {"do": "slow", "ms": 1500}}));
    let c = begin(&b, &three_steps(), &json!({"a": one, "b": two}));
    until("the last step", || started(&b, "project-render"));
    fs::write(&two, "another take").unwrap();
    let end = finish(c);
    assert!(end["message"].as_str().unwrap().contains("changed after they were read: card B/clip.mov."), "{}", end["message"]);
}

/// A color table changes the picture as much as the film does.
#[test]
fn delivery_renders_again_when_a_color_table_changed() {
    let b = Bench::new(&["media-deliver", "media-tools"]);
    let lut = b.file("job/looks/warm.cube", "warm");
    let project = b.file("job/p.json", &json!({"format": "producer.project/1", "movie": {}, "files": [{"id": "l1", "role": "lut", "path": "looks/warm.cube"}]}).to_string());
    let first = b.go(&json!("delivery"), &json!({"project": project, "destination": b.home.path().join("finished")}));
    assert!(first["sources"].to_string().contains("warm.cube"), "{}", first["sources"]);
    b.calls();
    b.again();
    assert!(b.calls().is_empty(), "control: nothing changed");
    fs::write(&lut, "cold").unwrap();
    b.again();
    assert!(b.calls().contains(&"project-render".into()));
}

/// A folder that changes while a step looks through it gives no result at all.
#[test]
fn a_folder_that_changes_during_its_own_scan_is_not_used() {
    let b = Bench::new(&["media-library", "media-read"]);
    b.file("card/a.mov", "a");
    b.behave(json!({"library-scan": {"do": "slow", "ms": 1500}}));
    let c = begin(&b, &json!("organize"), &json!({"folders": [b.home.path().join("card")]}));
    until("the scan", || started(&b, "library-scan"));
    b.file("card/b.mov", "b");
    let end = finish(c);
    assert_eq!(end["status"], "failed");
    assert!(end["message"].as_str().unwrap().contains("changed while this step was reading it"), "{}", end["message"]);
    b.behave(json!({}));
    assert_eq!(b.again()["status"], "waiting");
}

#[test]
fn a_damaged_original_is_not_reported_as_preserved() {
    let b = Bench::new(&["media-transcript", "media-tools", "media-deliver"]);
    let (a, other) = (b.file("a.mov", "old take"), b.file("b.mov", "other"));
    b.behave(json!({"transcribe": {"do": "edit-source"}}));
    let end = b.go(&three_steps(), &json!({"a": a, "b": other}));
    assert_eq!((fs::read_to_string(&a).unwrap().as_str(), &end["status"]), ("damaged", &json!("failed")));
    assert_eq!((&end["original_preserved"], &end["changed_originals"]), (&json!(false), &json!([a])), "{}", end["message"]);
}

#[test]
fn a_recipe_may_not_edit_a_library_in_place() {
    let b = Bench::new(&["media-library"]);
    let mine = b.file("my library.db", &json!({"clips": [], "changes": []}).to_string());
    let r = recipe_of(json!({"library": {"label": "Library", "type": "file", "required": true}}),
        json!([{"id": "mark", "title": "Mark", "engine": "media-library", "preset": "library-edit", "creates": "Tags",
            "settings": {"library": {"$": "inputs.library"}, "changes": [{"do": "tag", "tags": ["x"], "clips": [1]}]}}]),
        json!([{"label": "Library", "from": {"$": "steps.mark.library"}}]));
    let before = fs::read(&mine).unwrap();
    let found = recipe::problems(&r);
    assert!(found.len() == 1 && found[0].contains("changes the file"), "{found:?}");
    let refused = b.job("flow-run", b.ask(json!({"recipe": r, "inputs": {"library": mine}})));
    assert!(refused["error"].as_str().unwrap().contains("mistake"), "{refused}");
    // Only looking also marks the file, so that needs a copy too.
    let mut look = r.clone();
    look["steps"][0]["preset"] = json!("library-query");
    look["steps"][0]["settings"] = json!({"library": {"$": "inputs.library"}});
    assert!(!recipe::problems(&look).is_empty());
    // Control: a copy is changed, and the person's own file is not.
    let mut copy = r;
    copy["steps"][0]["settings"]["library"] = json!({"$copy": {"$": "inputs.library"}, "as": "library.db"});
    let end = b.go(&copy, &json!({"library": mine}));
    assert_eq!((&end["status"], &end["original_preserved"]), (&json!("finished"), &json!(true)), "{:#}", end["message"]);
    assert!(b.calls() == ["library-edit"] && fs::read(&mine).unwrap() == before, "the person's own library was changed");
}

#[test]
fn a_decision_cannot_place_a_file_outside_the_workflow() {
    let b = Bench::new(&["media-assemble"]);
    let film = b.file("card/a.mov", "a");
    let w = b.go(&picking(), &json!({"film": film}));
    let end = b.decide(&w, json!({"approve": false, "adjust": {"brief": {"$copy": film, "as": "x/../../../../card/planted.mov"}}}));
    assert!(!b.home.path().join("card/planted.mov").exists(), "a file was written among the recordings: {}", end["status"]);
    assert!(end["message"].as_str().unwrap().contains("plain answers"), "{}", end["message"]);
    // An answer that looks like a new file stays an answer.
    let r = recipe_of(json!({"film": {"label": "Film", "type": "file", "required": true}, "extra": {"label": "Extra", "type": "group", "default": {}}}),
        json!([{"id": "pick", "title": "Pick", "engine": "media-assemble", "preset": "selects", "creates": "A sequence", "settings": {"takes": [{"file": {"$": "inputs.film"}}], "brief": {"$": "inputs.extra"}}}]),
        json!([{"label": "Sequence", "from": {"$": "steps.pick.timeline"}}]));
    let b = Bench { run: b.home.path().join("two"), engines: b.engines.clone(), home: b.home };
    b.go(&r, &json!({"film": film, "extra": {"$copy": film, "as": "x/../../../../card/planted.mov"}}));
    assert!(!b.home.path().join("card/planted.mov").exists());
}

#[cfg(windows)]
#[test]
fn a_workflow_folder_inside_the_footage_is_refused_in_any_case() {
    let b = Bench::new(&["media-library", "media-read"]);
    b.file("card/a.mov", "a");
    b.file("card/b.mov", "b");
    let inputs = json!({"folders": [b.home.path().join("card")]});
    let ask = |run: &str| b.job("flow-plan", json!({"recipe": "organize", "inputs": inputs, "engines": b.engines, "run": b.home.path().join(run)}));
    assert!(ask("card/run").to_string().contains("not inside the folders"), "control");
    for run in ["CARD/run", "Card/a/b/run", "card/new/../run"] {
        let e = ask(run);
        assert!(e["error"].is_string(), "{run}: {}", e["status"]);
    }
    assert!(ask("CARD/run").to_string().contains("not inside the folders"));
    assert_eq!(ask("card two/run")["status"], "plan", "control: a name that only starts the same");
}

#[cfg(windows)]
#[test]
fn a_long_workflow_folder_either_works_or_is_refused_before_engines_run() {
    let b = Bench::new(&["media-transcript", "media-tools", "media-deliver"]);
    let (a, other) = (b.file("a.mov", "a"), b.file("b.mov", "b"));
    // Room for the first records, and not for the record of a step with a longer name.
    let long = b.home.path().join("n".repeat(194 - b.home.path().to_string_lossy().len()));
    let mut r = three_steps();
    for at in ["/steps/0", "/steps/1", "/steps/2"] {
        let id = format!("{}-with-a-longer-name", r.pointer(at).unwrap()["id"].as_str().unwrap());
        r.pointer_mut(at).unwrap()["id"] = json!(id);
    }
    r["results"][0]["from"] = json!({"$": "steps.build-with-a-longer-name.output"});
    println!("workflow folder: {} characters", long.to_string_lossy().len());
    let b = Bench { run: long, engines: b.engines.clone(), home: b.home };
    let end = finish(begin(&b, &r, &json!({"a": a, "b": other})));
    let calls = b.calls();
    println!("{} {} {} after {calls:?}", end["status"], end["message"], end["error"]);
    assert!(end["status"] == "finished" || calls.is_empty(), "the engine's work was lost: {}", end["message"]);
    assert!(end["error"].as_str().unwrap().contains("too long"), "{end}");
}

#[test]
fn a_record_can_be_saved_where_the_path_is_longer_than_windows_likes() {
    let home = tempfile::tempdir().unwrap();
    let deep = home.path().join("n".repeat(120)).join("m".repeat(120));
    fs::create_dir_all(&deep).unwrap();
    let at = deep.join("0001.json");
    assert!(at.to_string_lossy().len() > 260);
    files::record(&at, &json!({"a": 1})).unwrap();
    assert_eq!(fs::read_to_string(&at).unwrap().replace(char::is_whitespace, ""), "{\"a\":1}");
    assert!(files::record(&at, &json!({"a": 2})).is_err(), "a record is never replaced");
}

/// A file that another program holds was not changed, and nobody could check it either.
#[cfg(windows)]
#[test]
fn an_original_that_cannot_be_read_is_not_called_changed() {
    use std::os::windows::fs::OpenOptionsExt;
    let b = Bench::new(&["media-assemble"]);
    let film = b.file("a.mov", "a");
    let mut ask = b.ask(json!({"recipe": picking(), "inputs": {"film": film}}));
    ask["plan"] = b.job("flow-plan", ask.clone())["plan"].clone();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&film).unwrap();
    let end = b.job("flow-run", ask);
    drop(held);
    assert_eq!((&end["status"], &end["changed_originals"], &end["original_preserved"]), (&json!("failed"), &json!([]), &Value::Null), "{end:#}");
    assert!(end["message"].as_str().unwrap().contains(&format!("Cannot read {}", film.display())), "{}", end["message"]);
    assert!(end["sources"][0]["unchanged"].is_null() && b.calls().is_empty());
    assert_eq!(b.again()["original_preserved"], true);
}
