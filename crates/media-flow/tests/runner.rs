//! The runner against stand-in engines. What ran is read from the engines' own log, not from the runner's word.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path, thread, time::{Duration, Instant}};

/// transcribe each recording -> choose (with approval) -> one more step after it.
fn small() -> Value {
    json!({
        "format": "producer.recipe/1", "id": "small", "name": "Small", "about": "For tests",
        "inputs": {
            "recordings": {"label": "Recordings", "type": "files", "least": 1, "required": true},
            "brief": {"label": "Topic", "type": "text", "default": "boats"},
            "loud": {"label": "Loudness", "type": "number", "default": -16}
        },
        "steps": [
            {"id": "listen", "title": "Listen", "engine": "media-transcript", "preset": "transcribe", "each": {"$": "inputs.recordings"}, "settings": {"source": {"$": "item"}}, "creates": "Transcripts"},
            {"id": "pick", "title": "Pick", "engine": "media-assemble", "preset": "selects", "creates": "A sequence",
                "settings": {"takes": {"$each": {"$": "steps.listen"}, "do": {"file": {"$": "it.item"}, "transcript": {"$": "it.result.transcript"}}}, "brief": {"$": "inputs.brief"}},
                "approve": {"question": "Good?", "show": [{"label": "Cut", "before": {"$": "inputs.recordings"}, "after": {"$": "result.timeline.clips"}}],
                    "choices": {"clips": {"label": "Clips", "type": "list", "default": {"$": "result.timeline.clips"}, "only_from": {"$": "result.timeline.clips"}}}, "adjust": ["brief"]}},
            {"id": "even", "title": "Even out", "engine": "media-tools", "preset": "qc", "settings": {"file": {"$": "inputs.recordings.0"}, "silence_db": {"$": "inputs.loud"}}, "creates": "Checks"},
            {"id": "build", "title": "Build", "engine": "media-deliver", "preset": "project-render", "settings": {"project": {"clips": {"$": "steps.pick.choices.clips"}}}, "creates": "A video"}
        ],
        "results": [{"label": "Video", "from": {"$": "steps.build.output"}}, {"label": "Checks", "from": {"$": "steps.even.passed"}}]
    })
}
const ENGINES: [&str; 4] = ["media-transcript", "media-assemble", "media-tools", "media-deliver"];

fn ready() -> (Bench, Value) {
    let b = Bench::new(&ENGINES);
    let files: Vec<_> = (1..=3).map(|n| b.file(&format!("card/{n}.mov"), &format!("recording {n}"))).collect();
    (b, json!({"recordings": files}))
}

#[test]
fn a_plan_comes_first_and_nothing_runs_without_it() {
    let (b, inputs) = ready();
    let plan = b.job("flow-plan", b.ask(json!({"recipe": small(), "inputs": inputs})));
    assert_eq!(plan["status"], "plan");
    let s = &plan["steps"];
    assert_eq!(s.as_array().unwrap().len(), 4);
    assert_eq!(s[0]["reads"].as_array().unwrap().len(), 3);
    assert!(s[0]["reads"][0].as_str().unwrap().ends_with("1.mov"));
    assert_eq!(s[0]["creates"], "Transcripts");
    assert_eq!(s[1]["approval"], true);
    assert!(s[3]["reads"].to_string().contains("Pick"));
    assert!(!b.run.exists(), "a plan writes nothing in the workflow folder");
    // Running without agreeing gives the same plan and starts nothing.
    let refused = b.job("flow-run", b.ask(json!({"recipe": small(), "inputs": inputs})));
    assert_eq!((&refused["status"], &refused["plan"]), (&json!("plan"), &plan["plan"]));
    let wrong = b.job("flow-run", b.ask(json!({"recipe": small(), "inputs": inputs, "plan": "abc"})));
    assert_eq!(wrong["status"], "plan");
    assert!(b.calls().is_empty() && !b.run.exists());
    // Changed answers need a new look at the plan.
    let first = b.job("flow-run", b.ask(json!({"recipe": small(), "inputs": inputs, "plan": plan["plan"]})));
    assert_eq!(first["status"], "waiting");
    let mut other = inputs.clone();
    other["brief"] = json!("trains");
    assert_eq!(b.job("flow-run", b.ask(json!({"inputs": other, "plan": plan["plan"]})))["status"], "plan");
}

#[test]
fn an_approval_shows_before_and_after_takes_edits_and_lapses_when_the_work_changes() {
    let (b, inputs) = ready();
    let w = b.go(&small(), &inputs);
    assert_eq!(w["review"]["compare"][0]["after"].as_array().unwrap().len(), 2);
    assert_eq!(w["review"]["adjust"]["brief"], "boats");
    assert_eq!(state(&w, "build"), "not started");
    assert_eq!(b.calls(), ["transcribe", "transcribe", "transcribe", "selects"]);
    // Waiting is not agreement, and asking again runs nothing.
    assert_eq!(b.again()["status"], "waiting");
    assert!(b.calls().is_empty());
    // Refusals: a code for something else, a made-up clip, an unknown choice.
    let bad = |extra: Value| b.decide(&w, extra);
    assert_eq!(bad(json!({"shown": "older"}))["status"], "waiting");
    assert!(bad(json!({"choices": {"clips": [{"track": "V1"}]}})).to_string().contains("choose only from what was offered"));
    assert!(bad(json!({"choices": {"music": 1}})).to_string().contains("no choice called"));
    assert!(bad(json!({"approve": true, "adjust": {"brief": "x"}}))["status"] == "failed");
    assert_eq!(bad(json!({"approve": false, "note": "Not yet"}))["status"], "waiting");
    assert!(b.calls().is_empty());

    // Adjusting runs only this step again and asks again.
    let w2 = b.decide(&w, json!({"approve": false, "adjust": {"brief": "trains"}}));
    assert_eq!(w2["status"], "waiting");
    assert_ne!(w2["review"]["shown"], w["review"]["shown"]);
    assert_eq!(b.calls(), ["selects"]);
    // Approve with one clip taken out: the next step gets exactly that.
    let keep = json!([w2["review"]["compare"][0]["after"][1]]);
    let done = b.decide(&w2, json!({"choices": {"clips": keep}}));
    assert_eq!(done["status"], "finished", "{:#}", done["message"]);
    let record: Value = serde_json::from_slice(&fs::read(done["steps"][3]["items"][0]["record"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(record["settings"]["project"]["clips"], keep);
    assert_eq!(done["steps"][1]["approved"]["choices"]["clips"], keep);
    // The engine's own receipt was not touched by the edit.
    let own: Value = serde_json::from_slice(&fs::read(Path::new(done["steps"][1]["items"][0]["folder"].as_str().unwrap()).join("receipt.json")).unwrap()).unwrap();
    assert_eq!(own["timeline"]["clips"].as_array().unwrap().len(), 2);
    b.calls();
    assert_eq!(b.again()["status"], "finished");
    assert!(b.calls().is_empty());
    // A changed original makes the old approval lapse.
    fs::write(b.home.path().join("card/2.mov"), "a new recording").unwrap();
    let w3 = b.again();
    assert_eq!((&w3["status"], &w3["review"]["changed_since_last_decision"]), (&json!("waiting"), &json!(true)));
    assert_eq!(b.calls(), ["transcribe", "selects"]);
}

#[test]
fn only_changed_steps_run_again() {
    let (b, mut inputs) = ready();
    let done = b.decide(&b.go(&small(), &inputs), json!({}));
    assert_eq!(done["status"], "finished", "{:#}", done["message"]);
    assert_eq!(b.calls().len(), 6);
    // Control: nothing changed, nothing runs, and the same results come back.
    let same = b.again();
    assert_eq!(same["results"], done["results"]);
    assert!(b.calls().is_empty());
    // Touching a file without changing it does not count.
    let first = b.home.path().join("card/1.mov");
    fs::write(&first, "recording 1").unwrap();
    assert_eq!(b.again()["status"], "finished");
    assert!(b.calls().is_empty());
    // One answer that only one step reads.
    inputs["loud"] = json!(-14);
    let plan = b.job("flow-plan", b.ask(json!({"recipe": small(), "inputs": inputs})));
    assert_eq!((state(&plan, "listen"), state(&plan, "pick"), state(&plan, "even"), state(&plan, "build")), ("kept", "kept", "will run", "kept"));
    assert_eq!(b.go(&small(), &inputs)["status"], "finished");
    assert_eq!(b.calls(), ["qc"]);
    // Going back to the old answer finds the old work.
    inputs["loud"] = json!(-16);
    b.go(&small(), &inputs);
    assert!(b.calls().is_empty());
    // One more recording: only that one is transcribed.
    let extra = b.file("card/4.mov", "recording 4");
    inputs["recordings"].as_array_mut().unwrap().push(json!(extra));
    b.go(&small(), &inputs);
    assert_eq!(b.calls(), ["transcribe", "selects"]);
    // A different version of one engine runs its steps again.
    let tools = b.engines.join(format!("media-tools{}", std::env::consts::EXE_SUFFIX));
    let mut bytes = fs::read(&tools).unwrap();
    bytes.extend(b"v2");
    fs::remove_file(&tools).unwrap();
    fs::write(&tools, bytes).unwrap();
    let w = b.again();
    b.decide(&w, json!({}));
    assert_eq!(b.calls(), ["qc", "project-render"].iter().filter(|c| **c != "project-render" || w["status"] == "waiting").copied().collect::<Vec<_>>());
    // A result somebody changed is not trusted.
    let end = b.again();
    fs::write(end["results"][0]["files"][0]["file"].as_str().unwrap(), "edited by hand").unwrap();
    assert_eq!(b.again()["status"], "finished");
    assert_eq!(b.calls(), ["project-render"]);
}

#[test]
fn a_missing_or_failing_engine_stops_with_a_reason_and_keeps_the_rest() {
    let (b, inputs) = ready();
    let deliver = b.engines.join(format!("media-deliver{}", std::env::consts::EXE_SUFFIX));
    fs::rename(&deliver, b.home.path().join("away")).unwrap();
    let plan = b.job("flow-plan", b.ask(json!({"recipe": small(), "inputs": inputs})));
    assert_eq!(plan["missing_engines"], json!(["media-deliver"]));
    let end = b.decide(&b.go(&small(), &inputs), json!({}));
    assert_eq!(end["status"], "failed");
    assert!(end["message"].as_str().unwrap().contains("media-deliver is not installed"), "{}", end["message"]);
    assert_eq!((state(&end, "listen"), state(&end, "even")), ("kept", "ran"));
    fs::rename(b.home.path().join("away"), &deliver).unwrap();
    b.calls();

    for (act, words) in [
        (json!({"do": "fail", "say": "The disk is full"}), "Build: The disk is full"),
        (json!({"do": "crash"}), "stopped unexpectedly. It said: out of memory in the decoder"),
        (json!({"do": "garbage"}), "without a readable answer"),
        (json!({"do": "no-receipt"}), "no complete receipt"),
        (json!({"do": "torn-receipt"}), "no complete receipt"),
    ] {
        b.behave(json!({"project-render": act}));
        let end = b.again();
        assert_eq!(end["status"], "failed");
        assert!(end["message"].as_str().unwrap().contains(words), "{} / {words}", end["message"]);
        assert_eq!(state(&end, "pick"), "kept");
        assert_eq!(b.calls(), ["project-render"], "earlier results are kept");
    }
    b.behave(json!({}));
    let end = b.again();
    assert_eq!(end["status"], "finished");
    assert_eq!(b.calls(), ["project-render"]);
    // Five broken attempts are still there to look at, and none was used.
    assert_eq!(end["steps"][3]["unfinished_folders"], 5);
}

#[test]
fn an_answer_that_says_it_is_incomplete_is_not_a_success() {
    let b = Bench::new(&["media-deliver"]);
    let film = b.file("film.mov", "film");
    let r = json!({"format": "producer.recipe/1", "id": "x", "name": "X", "about": "x", "inputs": {"film": {"label": "Film", "type": "file", "required": true}, "to": {"label": "To", "type": "new_folder", "required": true}},
        "steps": [{"id": "send", "title": "Export", "engine": "media-deliver", "preset": "deliver", "settings": {"file": {"$": "inputs.film"}, "title": "A", "destination": {"$": "inputs.to"}, "targets": ["master"]}, "creates": "Files",
            "expect": [{"at": {"$": "result.complete"}, "is": true, "say": "Some exports did not finish."}]}],
        "results": [{"label": "Files", "from": {"$": "steps.send.files"}}]});
    let to = b.home.path().join("finished");
    b.behave(json!({"deliver": {"give": {"complete": false, "files": []}}}));
    let end = b.go(&r, &json!({"film": film, "to": to}));
    assert_eq!(end["status"], "failed");
    assert!(end["message"].as_str().unwrap().contains("Some exports did not finish."));
    b.behave(json!({}));
    let end = b.again();
    // Files placed outside the workflow folder are traced and checked too.
    let made = end["results"][0]["files"][0]["file"].as_str().unwrap().to_string();
    assert!(Path::new(&made).starts_with(&to));
    b.calls();
    b.again();
    assert!(b.calls().is_empty());
    fs::remove_file(made).unwrap();
    b.again();
    assert_eq!(b.calls(), ["deliver"], "a delivery that is gone is made again");
}

#[test]
fn a_source_that_an_engine_changes_is_caught() {
    let (b, inputs) = ready();
    b.behave(json!({"transcribe": {"do": "edit-source"}}));
    let end = b.go(&small(), &inputs);
    assert_eq!(end["status"], "failed");
    assert!(end["message"].as_str().unwrap().contains("changed while this step was reading it"));
}

/// Kill the runner again and again at different moments. Finished work must never run twice.
#[test]
fn it_carries_on_after_a_crash_from_the_last_good_step() {
    let b = Bench::new(&ENGINES);
    let files: Vec<_> = (0..12).map(|n| b.file(&format!("card/{n}.mov"), &format!("recording {n}"))).collect();
    let before = everything(&b.home.path().join("card"));
    b.behave(json!({"transcribe": {"do": "slow", "ms": 500}}));
    let ask = b.ask(json!({"recipe": small(), "inputs": {"recordings": files}}));
    let plan = b.job("flow-plan", ask.clone());
    let sealed = || fs::read_dir(b.run.join("steps/listen")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".json")).count();
    let mut kills = 0;
    let done = loop {
        let mut ask = ask.clone();
        ask["plan"] = plan["plan"].clone();
        let had = sealed();
        let mut c = start("flow-run", &b.out(), &ask);
        if kills == 8 {
            break finish(c);
        }
        // Crash at any moment, soon after one more recording is finished, or in the middle of an engine's work.
        let begun = || fs::read_to_string(b.engines.join("calls.jsonl")).unwrap_or_default().lines().count();
        let started = begun();
        while c.try_wait().unwrap().is_none() && match kills % 3 { 0 => false, 1 => sealed() == had, _ => begun() == started } {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(if kills % 3 == 2 { 50 } else { kills * 97 % 400 }));
        c.kill().unwrap();
        c.wait().unwrap();
        kills += 1;
    };
    assert_eq!(done["status"], "waiting");
    // Every start that was not sealed was cut off by a crash; each crash can cost one start at most.
    let runs = b.calls().iter().filter(|c| *c == "transcribe").count();
    assert!(runs > 12 && runs as u64 <= 12 + kills, "{runs} starts after {kills} crashes");
    assert_eq!(sealed(), 12, "each recording was finished exactly once");
    assert_eq!(b.decide(&done, json!({}))["status"], "finished");
    assert_eq!(everything(&b.home.path().join("card")), before);
    println!("{kills} crashes, {runs} starts for 12 recordings");
}

#[test]
fn stop_ends_the_engine_and_its_helper_and_a_second_run_is_refused() {
    let (b, inputs) = ready();
    b.behave(json!({"selects": {"do": "hang"}}));
    let mut ask = b.ask(json!({"recipe": small(), "inputs": inputs}));
    ask["plan"] = b.job("flow-plan", ask.clone())["plan"].clone();
    let c = start("flow-run", &b.out(), &ask);
    let clock = Instant::now();
    while !b.engines.join("hanging").exists() {
        assert!(clock.elapsed() < Duration::from_secs(60));
        thread::sleep(Duration::from_millis(20));
    }
    assert!(b.again()["error"].as_str().unwrap().contains("already running"));
    let s = b.job("flow-status", json!({"run": b.run}));
    assert_eq!((&s["running"], &s["progress"]["step"]), (&json!(true), &json!("pick")));
    let clock = Instant::now();
    assert_eq!(b.job("flow-stop", json!({"run": b.run}))["asked"], true);
    let end = finish(c);
    println!("stopped in {} ms", clock.elapsed().as_millis());
    assert_eq!(end["status"], "stopped");
    assert_eq!(state(&end, "listen"), "ran");
    // Windows refuses to delete a program that is still running, so this shows the helper is gone too.
    #[cfg(windows)]
    fs::remove_file(b.engines.join("media-assemble.exe")).unwrap();
    let s = b.job("flow-status", json!({"run": b.run}));
    assert_eq!((&s["running"], &s["last"]["status"]), (&json!(false), &json!("stopped")));
    assert_eq!(b.job("flow-stop", json!({"run": b.run}))["asked"], false);
}

#[test]
fn the_receipt_leads_every_result_back_to_its_originals() {
    let (b, inputs) = ready();
    let done = b.decide(&b.go(&small(), &inputs), json!({}));
    let file = &done["results"][0]["files"][0];
    let sum = |p: &str| media_flow::files::digest(&fs::read(p).unwrap());
    assert_eq!(file["sha256"], sum(file["file"].as_str().unwrap()));
    assert_eq!(file["through"], json!(["Listen", "Pick", "Build"]));
    assert_eq!(file["made_from"].as_array().unwrap().len(), 3);
    for s in done["sources"].as_array().unwrap() {
        assert_eq!((&s["sha256"], &s["unchanged"]), (&json!(sum(s["file"].as_str().unwrap())), &json!(true)));
    }
    assert_eq!(done["results"][1]["value"], true);
    // Each transcript names only its own recording.
    let items = done["steps"][0]["items"].as_array().unwrap();
    assert!(items.iter().all(|i| i["sources"].as_object().unwrap().len() == 1), "{items:?}");
    let saved: Value = serde_json::from_slice(&fs::read(done["saved"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(saved["results"], done["results"]);
}

#[test]
fn folders_that_are_not_ours_are_left_alone() {
    let (b, inputs) = ready();
    let mut ask = b.ask(json!({"recipe": small(), "inputs": inputs}));
    ask["run"] = json!(b.home.path().join("card"));
    assert!(b.job("flow-run", ask.clone())["error"].as_str().unwrap().contains("already holds other files"));
    ask["run"] = json!(r"\\server\share\run");
    assert!(b.job("flow-run", ask)["error"].is_string());
    assert!(b.job("flow-status", json!({"run": b.home.path().join("nothing")}))["error"].as_str().unwrap().contains("no workflow"));
}
