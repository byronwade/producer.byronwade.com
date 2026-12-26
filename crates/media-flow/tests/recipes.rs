//! The shipped recipes, and what a checker must refuse.
mod common;
use common::*;
use media_flow::{catalog, recipe};
use serde_json::{json, Value};
use std::fs;

fn shipped(name: &str) -> Value {
    serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == name).unwrap().1).unwrap()
}

#[test]
fn every_shipped_recipe_is_valid_and_can_be_copied_and_changed() {
    let b = Bench::new(&[]);
    let all = b.job("flow-recipes", json!({}));
    assert_eq!(all["recipes"].as_array().unwrap().len(), 6);
    for r in all["recipes"].as_array().unwrap() {
        let checked = b.job("flow-check", json!({"recipe": r["copy"]}));
        assert_eq!(checked["problems"], json!([]), "{}", r["id"]);
        // An expert's copy with one more answer still passes, and one with a typing mistake does not.
        let text = fs::read_to_string(r["copy"].as_str().unwrap()).unwrap();
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["name"] = json!("Mine");
        assert_eq!(b.job("flow-check", json!({"recipe": v}))["valid"], true);
        v["steps"][0]["settigns"] = json!({});
        assert_eq!(b.job("flow-check", json!({"recipe": v}))["valid"], false);
    }
}

#[test]
fn mistakes_are_refused_before_anything_runs() {
    let good = shipped("rough-cut");
    assert!(recipe::problems(&good).is_empty());
    let cases: Vec<(&str, Value, &str)> = vec![
        ("/format", json!("producer.recipe/9"), "must say"),
        ("/steps/search/id", json!("listen"), "two steps are called"),
        ("/steps/search/id", json!("../up"), "small letters"),
        ("/steps/search/id", json!("con"), "small letters"),
        ("/steps/listen/engine", json!("powershell"), "not an engine a recipe may use"),
        ("/steps/listen/engine", json!("../media-tools"), "not an engine a recipe may use"),
        ("/steps/assembly/preset", json!("cleanup-apply"), "no preset"),
        ("/steps/listen/settings/sauce", json!(1), "does not read a setting"),
        ("/steps/listen/settings/source", json!({"$": "inputs.recrdings"}), "not one of the questions"),
        ("/steps/listen/settings/source", json!({"$": "steps.cut.output"}), "does not come earlier"),
        ("/steps/search/when", json!({"$": "inputs.topics"}), "may be skipped"),
        ("/steps/assembly/settings/project", json!({"$": "steps.movie.projct"}), "does not return"),
        ("/steps/assembly/settings/project", json!({"$": "item.x"}), "no meaning here"),
        ("/steps/assembly/settings/project", json!({"$": "same.listen.transcript"}), "same only works"),
        ("/steps/assembly/settings/project", json!({"$run": "del"}), "not a known kind"),
        ("/steps/assembly/settings/project", json!({"$new": "../a.txt"}), "plain file name"),
        ("/steps/movie/settings/title", json!({"$": "steps.listen.transcript"}), "repeated step"),
        ("/steps/selects/approve/adjust", json!(["volume"]), "cannot be adjusted"),
        ("/steps/selects/approve/show", json!([]), "so a person sees"),
        ("/steps/selects/expect", json!([{"at": {"$": "result.timeline"}, "say": "x"}]), "either"),
        ("/steps/selects/creates", json!(""), "needs creates"),
        ("/inputs/seconds/default", json!("long"), "does not fit"),
        ("/inputs/seconds/type", json!("password"), "needs a type"),
        ("/results", json!([]), "needs results"),
        ("/results/0/from", json!("C:/file"), "must point at a step"),
    ];
    let b = Bench::new(&[]);
    for (at, v, words) in &cases {
        let mut r = good.clone();
        // Steps are named here, and found by their place in the recipe.
        let mut at = at.to_string();
        if let Some(id) = at.strip_prefix("/steps/").and_then(|a| a.split('/').next()).map(str::to_string) {
            let n = good["steps"].as_array().unwrap().iter().position(|s| s["id"] == id.as_str()).unwrap();
            at = at.replacen(&id, &n.to_string(), 1);
        }
        let (parent, key) = at.rsplit_once('/').unwrap();
        match r.pointer_mut(parent).unwrap() {
            Value::Array(a) => a[key.parse::<usize>().unwrap()] = v.clone(),
            other => other[key] = v.clone(),
        }
        let found = recipe::problems(&r);
        assert!(found.iter().any(|p| p.contains(words)), "{at}: {found:?}");
        let refused = b.job("flow-run", b.ask(json!({"recipe": r, "inputs": {}})));
        assert!(refused["error"].as_str().unwrap().contains("mistake"), "{refused}");
    }
    assert!(!b.run.exists());
    println!("{} mistakes refused", cases.len());
    // Wrong answers are refused the same way.
    let film = b.file("a.mov", "x");
    for (inputs, words) in [
        (json!({}), "Recordings is needed first"),
        (json!({"recordings": [film], "topics": ["a"], "colour": 1}), "does not ask for"),
        (json!({"recordings": ["C:/nothing/here.mov"]}), "was not found"),
        (json!({"recordings": [film], "topics": ["a"], "seconds": 0}), "from 5 to 7200"),
        (json!({"recordings": [film], "topics": ["a"], "fillers": "some"}), "must be one of"),
    ] {
        let e = b.job("flow-plan", b.ask(json!({"recipe": "rough-cut", "inputs": inputs})));
        assert!(e["error"].as_str().unwrap().contains(words), "{e}");
    }
}

#[test]
fn signing_without_a_key_is_refused_before_anything_runs() {
    let b = Bench::new(&[]);
    let f = b.file("p.json", "{}");
    let e = b.job("flow-plan", b.ask(json!({"recipe": "delivery", "inputs": {"project": f, "destination": b.home.path().join("to"), "certificate": f}})));
    assert!(e["error"].as_str().unwrap().contains("is needed because you chose Signing certificate"), "{e}");
}

/// No recipe may reach anything that deletes, moves, replaces or publishes.
#[test]
fn nothing_dangerous_can_be_named() {
    for (engine, presets) in catalog::all() {
        for p in presets.as_object().unwrap().keys() {
            for word in ["apply", "restore", "discard", "delete", "remove", "publish", "upload", "relink"] {
                assert!(!p.contains(word), "{engine} {p}");
            }
        }
    }
    for change in ["forget", "delete_bin", "relink", "untag", "remove_from_bin"] {
        assert!(catalog::allowed("library-edit", &json!({"changes": [{"do": "tag"}, {"do": change}]})).is_err());
    }
    assert!(catalog::allowed("library-edit", &json!({"changes": [{"do": "tag"}]})).is_ok());
}

/// Every recipe from plan to finish with stand-in engines, approving each review as offered.
#[test]
fn all_six_run_to_the_end_with_stand_in_engines() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    let b = Bench::new(&engines);
    let clips: Vec<_> = (1..=3).map(|n| b.file(&format!("card/clip{n}.mov"), &format!("recording {n}"))).collect();
    let script = b.file("card/script.fountain", "INT. KITCHEN - DAY\n\nAna walks in.");
    let project = b.file("card/project.json", "{}");
    let before = everything(&b.home.path().join("card"));
    let to = b.home.path().join("finished");
    let cases = [
        ("rough-cut", json!({"recordings": clips, "topics": ["welcome", "boats"]}), 3, "transcribe transcribe transcribe search search selects project-render silence fillers edit preview captions-attach"),
        // One of the reviews says that the sound of the cameras is not heard, because nobody can tell whether these hold any.
        ("podcast", json!({"sound": clips[0], "cameras": [clips[1], clips[2]], "destination": to}), 6, "sync cleanup transcribe diarize multicam project-render silence fillers edit preview loudness captions-fit deliver"),
        ("social-versions", json!({"recording": clips[0], "lengths": [15, 30], "destination": to}), 2, "transcribe social project-render project-render reframe reframe captions-burn captions-burn deliver deliver"),
        ("delivery", json!({"project": project, "captions": script, "destination": to}), 2, "project-render qc captions-fit deliver qc"),
        ("delivery", json!({"project": project, "destination": to, "certificate": clips[0], "private_key": clips[1], "project_folder": b.home.path().join("card"), "origin": "camera"}), 2,
            "project-render qc deliver qc credentials-sign credentials-sign"),
        ("organize", json!({"folders": [b.home.path().join("card")], "topics": {"Clips": ["clip1"]}}), 1, "library-scan library-query library-query library-duplicates slate slate slate slate slate library-edit"),
        ("preproduction", json!({"script": script, "start_date": "2027-05-28"}), 3, "script-parse script-breakdown script-shots animatic schedule call-sheet"),
    ];
    for (i, (name, inputs, reviews, calls)) in cases.into_iter().enumerate() {
        let b = Bench { run: b.home.path().join(format!("{name}-{i}")), engines: b.engines.clone(), home: tempfile::tempdir().unwrap() };
        b.calls();
        let recipe = shipped(name);
        let mut now = b.go(&recipe, &inputs);
        let mut seen = 0;
        while now["status"] == "waiting" {
            seen += 1;
            assert!(!now["review"]["compare"].as_array().unwrap().is_empty());
            let extra = if now["review"]["step"] == "voices" {
                // This one has no safe default, so approving without an answer is refused.
                assert!(b.decide(&now, json!({}))["message"].as_str().unwrap().contains("is needed before"), "{now}");
                json!({"choices": {"shows": {"1": ["A"], "2": ["B"]}}})
            } else {
                json!({})
            };
            now = b.decide(&now, extra);
        }
        assert_eq!(now["status"], "finished", "{name}: {:#}", now["message"]);
        assert_eq!(seen, reviews, "{name}");
        assert_eq!(b.calls().join(" "), calls, "{name}");
        assert!(now["results"].as_array().unwrap().iter().any(|r| !r["files"].as_array().unwrap().is_empty()), "{name}");
        assert!(now["sources"].as_array().unwrap().iter().all(|s| s["unchanged"] == true), "{name}");
        for r in now["results"].as_array().unwrap() {
            // Values are traced as well as files. A list may be empty when nothing was found.
            let traced = |v: &Value| !v["through"].as_array().unwrap().is_empty() && !v["made_from"].as_array().unwrap().is_empty();
            let files = r["files"].as_array().unwrap();
            assert!(if files.is_empty() { r["value"] == json!([]) || traced(r) } else { files.iter().all(traced) }, "{name}: {r:#}");
        }
        if name == "preproduction" {
            let schedule = now["results"].as_array().unwrap().iter().find(|r| r["label"] == "Schedule").unwrap();
            assert_eq!(schedule["through"], json!(["List what every scene needs", "Get the scenes ready to schedule", "Draft the schedule"]));
            assert_eq!(schedule["made_from"][0]["file"], inputs["script"]);
        }
        if inputs["certificate"].is_string() {
            let signed = now["results"].as_array().unwrap().iter().find(|r| r["label"] == "Signed copies").unwrap();
            assert_eq!(signed["files"].as_array().unwrap().len(), 2);
        }
        if name == "rough-cut" {
            // The search is only shown to a person. Every other step is part of how the video was made.
            let through = now["results"][0]["files"][0]["through"].as_array().unwrap();
            let titles: Vec<_> = recipe["steps"].as_array().unwrap().iter().map(|s| s["title"].clone()).filter(|t| t != "Look for your topics").collect();
            assert_eq!(*through, titles);
        }
        // Control: again, with nothing changed.
        assert_eq!(b.again()["status"], "finished");
        assert_eq!(b.calls().len(), 0, "{name} ran something again");
        println!("{name}: {} steps, {reviews} reviews, {:.2} s", now["steps"].as_array().unwrap().len(), now["seconds"]);
    }
    assert_eq!(everything(&b.home.path().join("card")), before);
}

/// Compare the catalog with the engines beside this one: every setting and result it lists must appear in their
/// source. Run by hand, because those crates change on their own.
#[test]
#[ignore]
fn the_catalog_matches_the_engines_source() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut wrong = Vec::new();
    for (engine, presets) in catalog::all() {
        let source: String = media_flow::files::walk(&crates.join(engine).join("src")).iter().filter_map(|p| fs::read_to_string(p).ok()).collect();
        for (preset, e) in presets.as_object().unwrap() {
            for word in std::iter::once(preset.as_str()).chain(["settings", "gives"].iter().flat_map(|k| e[*k].as_str().unwrap().split_whitespace())) {
                // Results may also be fields of a struct.
                if !source.contains(&format!("\"{word}\"")) && !source.contains(&format!("pub {word}:")) && !source.contains(&format!(" {word}: ")) {
                    wrong.push(format!("{engine} {preset}: {word}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn answers_of_the_wrong_kind_are_refused_at_the_plan() {
    let b = Bench::new(&[]);
    let f = b.file("script.fountain", "INT. KITCHEN - DAY\n\nAna walks in.");
    let plan = |recipe: &str, inputs: Value| b.job("flow-plan", b.ask(json!({"recipe": recipe, "inputs": inputs})));
    let to = b.home.path().join("to");
    let accepted: Vec<&str> = [
        ("a start date that is no date", plan("preproduction", json!({"script": f, "start_date": "next Tuesday"}))),
        ("a length that is a word", plan("social-versions", json!({"recording": f, "destination": to, "lengths": ["long"]}))),
        ("a topic that is a number", plan("rough-cut", json!({"recordings": [f], "topics": [7, {}]}))),
        ("half a version", plan("social-versions", json!({"recording": f, "destination": to, "count": 1.5}))),
        ("a file as the finished folder", plan("social-versions", json!({"recording": f, "destination": f}))),
    ].into_iter().filter(|(_, v)| v["error"].is_null()).map(|(n, _)| n).collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
    // Every other question a person fills in by hand, with a control for each.
    let films = json!([f]);
    for (name, base, key, good, bad) in [
        ("preproduction", json!({"script": f, "start_date": "2027-05-28"}), "start_date", json!(["2028-02-29", "2027-5-3"]), json!(["2027-02-29", "28-05-2027", "2027-13-01", ""])),
        ("preproduction", json!({"script": f, "start_date": "2027-05-28"}), "call_time", json!(["7:30", "7 AM", "7:30 p.m.", "26:00"]), json!(["7", "early", "13:00 PM", "07:60", "-1:00"])),
        ("preproduction", json!({"script": f, "start_date": "2027-05-28"}), "size", json!(["1920x1080"]), json!(["1080p", "1281x720", "0x0"])),
        ("preproduction", json!({"script": f, "start_date": "2027-05-28"}), "weekdays", json!([["saturday"]]), json!([["someday"], [1], []])),
        ("podcast", json!({"sound": f, "cameras": films, "destination": to}), "exports", json!([["podcast"]]), json!([["mp3"], [7]])),
        ("podcast", json!({"sound": f, "cameras": films, "destination": to}), "people", json!([2]), json!([2.5, "two"])),
        ("podcast", json!({"sound": f, "cameras": films, "destination": to}), "language", json!(["en"]), json!(["English"])),
        ("delivery", json!({"project": f, "destination": to}), "exports", json!([["master"], [{"preset": "square", "quality": 20}]]), json!([["8k"], [{"name": "x"}], [3]])),
        ("delivery", json!({"project": f, "destination": to}), "destination", json!([to]), json!([f.join("inside")])),
        ("organize", json!({"folders": [b.home.path().join("engines")]}), "topics", json!([{"Kitchen": ["oven"]}]), json!([{"Kitchen": "oven"}, {"Kitchen": [""]}])),
        ("social-versions", json!({"recording": f, "destination": to}), "lengths", json!([[3, 600.0]]), json!([[2], [601]])),
    ] {
        for (tries, ok) in [(good, true), (bad, false)] {
            for v in tries.as_array().unwrap() {
                let mut inputs = base.clone();
                inputs[key] = v.clone();
                let answer = plan(name, inputs);
                assert_eq!(answer["error"].is_null(), ok, "{name} {key} {v}: {}", answer["error"]);
            }
        }
    }
}
