//! What a person sends at a review, and what they are told while a workflow runs.
mod common;
use common::*;
use media_flow::{catalog, recipe};
use serde_json::{json, Value};
use std::{fs, path::Path, thread, time::{Duration, Instant}};

/// What a page gets back from JSON.stringify(JSON.parse(text)): a whole number loses its ".0".
fn through_a_page(v: &Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() { Some(f) if f.fract() == 0. && f.abs() < 9e15 => json!(f as i64), _ => v.clone() },
        Value::Array(a) => a.iter().map(through_a_page).collect(),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), through_a_page(v))).collect()),
        _ => v.clone(),
    }
}

#[test]
fn clips_picked_on_a_page_are_accepted() {
    let b = Bench::new(&["media-assemble"]);
    let w = b.go(&picking(), &json!({"film": b.file("a.mov", "a")}));
    let clip = w["review"]["choices"]["clips"]["default"][0].clone();
    let page = through_a_page(&clip);
    let end = b.decide(&w, json!({"choices": {"clips": [page]}}));
    assert_eq!(end["status"], "finished", "{} offered {clip} sent {page}", end["message"]);
    // What goes on is the clip as it was offered, so nothing after it has to run again.
    assert_eq!(end["steps"][0]["approved"]["choices"]["clips"], json!([clip]));
    let mut other = through_a_page(&clip);
    other["out"] = json!(3);
    let w = b.go(&picking(), &json!({"film": b.file("b.mov", "b")}));
    assert!(b.decide(&w, json!({"choices": {"clips": [other]}}))["message"].as_str().unwrap().contains("choose only from"));
}

#[test]
fn a_bad_adjustment_can_be_corrected() {
    let b = Bench::new(&["media-library", "media-read"]);
    b.file("card/oven.mov", "a");
    b.file("card/b.mov", "b");
    let w = b.go(&json!("organize"), &json!({"folders": [b.home.path().join("card")]}));
    let bad = b.decide(&w, json!({"approve": false, "adjust": {"topics": {"Kitchen": "oven"}}}));
    assert_eq!(bad["message"], "Suggest bins and labels: Topics (Kitchen) must be a list");
    let good = b.decide(&w, json!({"approve": false, "adjust": {"topics": {"Kitchen": ["oven"]}}}));
    assert_eq!(good["status"], "waiting", "{}", good["message"]);
    assert_eq!(good["review"]["adjust"]["topics"], json!({"Kitchen": ["oven"]}));
    assert!(good["review"]["compare"][0]["after"].is_null() && good["review"]["compare"].to_string().contains("Topics/Kitchen"));
}

/// Some adjustments only turn out wrong inside the engine. The review stays open, and the newest decision counts.
#[test]
fn an_adjustment_an_engine_refuses_leads_back_to_the_review() {
    let b = Bench::new(&["media-assemble"]);
    let w = b.go(&picking(), &json!({"film": b.file("a.mov", "a")}));
    b.behave(json!({"selects": {"do": "fail", "say": "Nobody says that."}}));
    let bad = b.decide(&w, json!({"approve": false, "adjust": {"brief": "zebras"}}));
    assert_eq!((&bad["status"], &bad["review"]["shown"]), (&json!("waiting"), &w["review"]["shown"]));
    assert_eq!((&bad["review"]["problem"], &bad["message"]), (&json!("Nobody says that."), &json!("That change could not be used: Nobody says that. Good?")));
    // The first result can still be approved as it was.
    let twin = Bench { run: b.home.path().join("twin"), engines: b.engines.clone(), home: tempfile::tempdir().unwrap() };
    copy(&b.run, &twin.run);
    let plain = twin.decide(&bad, json!({}));
    assert_eq!((&plain["status"], &plain["steps"][0]["adjusted"]), (&json!("finished"), &Value::Null), "{}", plain["message"]);
    // Or adjusted another way, or tried again once the engine works.
    b.behave(json!({}));
    b.calls();
    let good = b.decide(&bad, json!({"approve": false, "adjust": {"brief": "trains"}}));
    assert_eq!((&good["status"], &good["review"]["problem"], &good["review"]["adjust"]["brief"]), (&json!("waiting"), &Value::Null, &json!("trains")));
    assert_eq!(b.calls(), ["selects"]);
    // Adjusting back to the first result asks about it again, and does not go around in circles.
    let first = b.decide(&good, json!({"approve": false, "adjust": {"brief": "boats"}}));
    assert_eq!((&first["status"], &first["review"]["shown"]), (&json!("waiting"), &w["review"]["shown"]));
    assert!(b.calls().is_empty());
    assert_eq!(b.decide(&first, json!({}))["status"], "finished");
}

fn copy(from: &Path, to: &Path) {
    for p in media_flow::files::walk(from) {
        let new = to.join(p.strip_prefix(from).unwrap());
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        let _ = fs::copy(p, new);
    }
}

#[test]
fn a_failed_item_is_named() {
    let b = Bench::new(&["media-transcript"]);
    let films: Vec<_> = (0..20).map(|n| b.file(&format!("clip{n}.mov"), &format!("{n}"))).collect();
    let r = recipe_of(json!({"films": {"label": "Films", "type": "files", "required": true}}),
        json!([{"id": "listen", "title": "Listen", "engine": "media-transcript", "preset": "transcribe", "each": {"$": "inputs.films"}, "settings": {"source": {"$": "item"}}, "creates": "Words"}]),
        json!([{"label": "Words", "from": {"$": "steps.listen"}}]));
    b.behave(json!({"transcribe": {"do": "fail", "say": "This recording has no sound"}}));
    let end = b.go(&r, &json!({"films": films}));
    // By its whole path, because two memory cards give the same names.
    let named = format!("{}: This recording has no sound", films[0].display());
    assert_eq!((&end["message"], &end["steps"][0]["problem"]), (&json!(format!("Listen: {named}")), &json!(named)));
}

#[test]
fn stop_works_while_a_large_file_is_being_checked() {
    let b = Bench::new(&["media-transcript", "media-tools", "media-deliver"]);
    let (a, other) = (b.file("a.mov", ""), b.file("b.mov", "other"));
    fs::File::options().write(true).open(&a).unwrap().set_len(12 << 30).unwrap();
    let c = begin(&b, &three_steps(), &json!({"a": a, "b": other}));
    until("the run", || b.run.join("stops/0001.json").exists());
    thread::sleep(Duration::from_millis(500));
    let clock = Instant::now();
    assert_eq!(b.job("flow-stop", json!({"run": b.run}))["asked"], true);
    let end = finish(c);
    assert_eq!(end["status"], "stopped");
    println!("{} after {} ms", end["status"], clock.elapsed().as_millis());
    assert!(clock.elapsed() < Duration::from_secs(3), "{:?}", clock.elapsed());
}

/// Known limit: a finished result is still checked to its end after a stop, or the engine's work would be lost.
#[test]
#[ignore = "documents a limit: stop waits while a large new result is being checked"]
fn stop_works_while_a_large_result_is_being_checked() {
    let home = tempfile::tempdir().unwrap();
    let (made, stop) = (home.path().join("made.mov"), home.path().join("stop"));
    fs::File::create(&made).unwrap().set_len(12 << 30).unwrap();
    fs::write(&stop, "").unwrap();
    let mut sums = media_flow::files::Sums::open(home.path());
    sums.stop = Some(stop);
    let clock = Instant::now();
    sums.sum_made(&made).unwrap();
    assert!(clock.elapsed() < Duration::from_secs(3), "stop waited {} ms for 12 GB", clock.elapsed().as_millis());
}

/// The review shows every pause with its reason, and a person can change each one by itself.
#[test]
fn each_pause_can_be_kept_or_shortened_at_the_review() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    let b = Bench::new(&engines);
    let words = json!([{"text": "Ready?", "start": 0.1, "end": 0.4}, {"text": "Yes.", "start": 1.6, "end": 1.9}, {"text": "We", "start": 3.1, "end": 3.3}, {"text": "drove.", "start": 3.4, "end": 3.8}, {"text": "Home.", "start": 5.0, "end": 5.4}]);
    let film = b.file("a.mov", "x");
    let heard = b.file("heard.json", &json!({"source": film, "language": "en", "words": words}).to_string());
    let clip = |t: &str| json!({"track": t, "source": film, "in": 0.0, "out": 6.0, "at": 0.0, "at_frame": 0, "frames": 150});
    let pause = |a: f64, b: f64| json!({"start": a, "end": b, "cut": [a + 0.25, b - 0.25], "safe": true, "listen": false, "sound_on_tracks": []});
    let silences = json!([pause(0.5, 1.5), pause(2.0, 3.0), pause(4.0, 5.0)]);
    let cuts: Vec<Value> = silences.as_array().unwrap().iter().map(|s| s["cut"].clone()).collect();
    b.behave(json!({
        "transcribe": {"give": {"transcript": heard, "language": "en"}},
        "selects": {"give": {"timeline": {"fps": [25, 1], "duration": 6.0, "clips": [clip("V1"), clip("A1")]}, "rejected": []}},
        "silence": {"give": {"op": {"op": "trim", "times": cuts}, "silences": silences, "seconds_saved": 1.5, "levels": heard}},
    }));
    let recipe: Value = serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == "rough-cut").unwrap().1).unwrap();
    let first = b.go(&recipe, &json!({"recordings": [film], "topics": ["home"]}));
    let review = b.decide(&first, json!({}));
    assert_eq!(review["review"]["step"], "tidy", "{review:#}");
    let shown = |label: &str| review["review"]["compare"].as_array().unwrap().iter().find(|c| c["label"] == label).unwrap()["value"].clone();
    assert_eq!((shown("Pauses that stay")[0]["cut"].clone(), shown("Pauses to shorten").as_array().unwrap().len()), (cuts[0].clone(), 2));
    assert!(shown("Pauses to shorten").as_array().unwrap().iter().all(|p| p["reason"].is_string() && p["before"].is_string() && p["after"].is_string()));
    assert_eq!(shown("Seconds saved by shorter pauses"), 1.0, "only what will really go");
    assert_eq!(review["review"]["choices"]["pauses"]["default"], json!([cuts[1], cuts[2]]));
    b.calls();
    // Restore the second pause, and shorten the first one that was going to stay.
    let done = b.decide(&review, json!({"choices": {"pauses": [cuts[0], cuts[2]]}}));
    assert_eq!(done["review"]["step"], "captions", "{done:#}");
    let log = fs::read_to_string(b.engines.join("calls.jsonl")).unwrap();
    let edit: Value = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).rfind(|c| c["preset"] == "edit").unwrap();
    assert_eq!(edit["settings"]["ops"][0]["times"], json!([cuts[0], cuts[2]]));
}

/// The expected length and its reason are shown before anything is rendered, also when nothing fits.
#[test]
fn social_lengths_are_explained_before_rendering() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    let recipe: Value = serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == "social-versions").unwrap().1).unwrap();
    let lengths = json!([{"target": 30, "seconds": 17.1, "short_by": 12.9, "moments": 1, "reason": "Whole moments fill 17.1 of the 30 seconds."}]);
    let version = json!({"target": 30, "title": "a", "timeline": {"clips": []}, "captions": {"words": []}});
    for (versions, unmet) in [(json!([version]), json!([])), (json!([]), json!([{"target": 60, "possible_seconds": 17.1, "reason": "Only 17.1 seconds are good enough."}]))] {
        let b = Bench::new(&engines);
        let film = b.file("a.mov", "x");
        b.behave(json!({"social": {"give": {"versions": versions, "lengths": lengths, "unmet": unmet}}}));
        let v = b.go(&recipe, &json!({"recording": film, "destination": b.home.path().join("finished")}));
        assert!(!b.calls().iter().any(|c| c == "project-render"), "nothing is rendered yet");
        if unmet == json!([]) {
            assert_eq!(v["review"]["step"], "moments", "{v:#}");
            assert!(v["review"]["compare"].as_array().unwrap().iter().any(|c| c["value"] == lengths), "{:#}", v["review"]["compare"]);
        } else {
            assert_eq!(v["status"], "failed", "{v:#}");
            assert!(v.to_string().contains("Try other lengths. Only 17.1 seconds are good enough."), "{v:#}");
        }
    }
}

/// When cutting every silence would take out most of a recording, a person is asked before anything is cut.
#[test]
fn a_large_cut_waits_for_a_person() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    for name in ["rough-cut", "podcast"] {
        let recipe: Value = serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == name).unwrap().1).unwrap();
        for confirm in [true, false] {
            let b = Bench::new(&engines);
            let film = b.file("a.mov", "x");
            b.behave(json!({"silence": {"large": true}}));
            let inputs = if name == "podcast" { json!({"cameras": [film, b.silent("b.mov")], "sound": film, "destination": b.home.path().join("finished")}) } else { json!({"recordings": [film], "topics": ["home"]}) };
            let mut v = b.go(&recipe, &inputs);
            while v["review"]["step"] != "pauses" {
                assert_ne!(v["review"]["step"], "tidy", "{name}: nobody was asked");
                let extra = if v["review"]["step"] == "voices" { json!({"choices": {"shows": {"1": ["A"], "2": ["B"]}}}) } else { json!({}) };
                v = b.decide(&v, extra);
            }
            assert_eq!(v["review"]["adjust"], json!({"confirm_large_cut": null, "cut_music": null}));
            let shown = v["review"]["compare"].to_string();
            assert!(shown.contains("1.8 of 2.0") && shown.contains("music") && shown.contains("0.9"), "{shown}");
            assert_eq!(b.again()["review"]["step"], "pauses", "it keeps waiting");
            b.calls();
            let next = b.decide(&v, if confirm { json!({"approve": false, "adjust": {"confirm_large_cut": true}}) } else { json!({}) });
            assert_eq!(next["review"]["step"], "tidy", "{next:#}");
            assert_eq!(next["review"]["choices"]["pauses"]["default"].as_array().unwrap().len(), confirm as usize);
            assert_eq!(next["review"]["choices"]["fillers"]["default"], json!([]), "filler words wait for a person");
            assert_eq!(b.calls().iter().filter(|c| *c == "silence").count(), confirm as usize);
            // Going on later asks nothing again and runs nothing twice.
            assert_eq!((b.again()["review"]["step"].clone(), b.calls().len()), (json!("tidy"), 0));
        }
    }
}

/// Run a shipped recipe with stand-ins up to the review of one step, approving everything before it as offered.
fn up_to(b: &Bench, name: &str, step: &str) -> Value {
    let recipe: Value = serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == name).unwrap().1).unwrap();
    let film = b.file("a.mov", "x");
    let inputs = if name == "podcast" { json!({"cameras": [film, b.silent("b.mov")], "sound": film, "destination": b.home.path().join("finished")}) } else { json!({"recordings": [film], "topics": ["home"]}) };
    onward(b, b.go(&recipe, &inputs), step)
}

fn onward(b: &Bench, mut v: Value, step: &str) -> Value {
    while v["review"]["step"] != step {
        let extra = if v["review"]["step"] == "voices" { json!({"choices": {"shows": {"1": ["A"], "2": ["B"]}}}) } else { json!({}) };
        v = b.decide(&v, extra);
    }
    v
}

fn settings(b: &Bench, preset: &str) -> Value {
    let log = fs::read_to_string(b.engines.join("calls.jsonl")).unwrap();
    log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).rfind(|c| c["preset"] == preset).unwrap()["settings"].clone()
}

fn shown(v: &Value, label: &str) -> Value {
    v["review"]["compare"].as_array().unwrap().iter().find(|c| c["label"].as_str().unwrap().starts_with(label)).unwrap_or_else(|| panic!("no {label}: {v:#}"))["value"].clone()
}

/// Pauses that may hold a voice are named with their number and place, and approving everything as offered cuts none of them.
#[test]
fn pauses_to_listen_to_are_named_and_never_cut_by_default() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    for name in ["rough-cut", "podcast"] {
        for add in [false, true] {
            let b = Bench::new(&engines);
            b.behave(json!({"silence": {"listen": true}}));
            let v = up_to(&b, name, "pauses");
            let said = v["message"].as_str().unwrap();
            assert_eq!(v["review"]["question"], said);
            assert!(!said.contains("no pause is suggested") && !said.contains("large part") && !said.contains('{'), "{said}");
            assert!(said.contains("2 of the pauses") && said.contains("at 0:01.1 and 0:01.7") && said.contains("another sound track"), "{said}");
            let places = shown(&v, "Listen here first");
            assert_eq!(places.as_array().unwrap().len(), 2);
            let film = shown(&v, "Video these times are in");
            assert_eq!(film, settings(&b, "silence")["file"]);

            let tidy = b.decide(&v, json!({}));
            assert_eq!(tidy["review"]["step"], "tidy", "{tidy:#}");
            let first = json!([[0.5, 0.7]]);
            assert_eq!(tidy["review"]["choices"]["pauses"]["default"], first);
            let listen = shown(&tidy, "Pauses to listen to first");
            assert_eq!(json!([listen[0]["cut"], listen[1]["cut"]]), places);
            assert!(listen[0]["reason"].as_str().unwrap().contains("sound track 2"), "{listen}");
            // A person who heard one of them can still add it. Only that one goes too.
            let picked = json!([first[0], places[1]]);
            let end = b.decide(&tidy, if add { json!({"choices": {"pauses": picked}}) } else { json!({}) });
            assert_ne!(end["status"], "failed", "{end:#}");
            assert_eq!(settings(&b, "edit")["ops"][0]["times"], if add { picked } else { first }, "{name}");
        }
    }
}

/// The same with the real editor beside this crate, on a recording where a guest talks on a second track in one of
/// two pauses. Run by hand, after building media-textedit, because that crate changes on its own. MEDIA_TEXTEDIT_DIR can
/// name another folder it was built in.
#[test]
#[ignore]
fn the_real_editor_leads_to_the_same_questions() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    let b = Bench::new(&engines);
    let exe = format!("media-textedit{}", std::env::consts::EXE_SUFFIX);
    let built = std::env::var_os("MEDIA_TEXTEDIT_DIR").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../media-textedit/target/debug"), Into::into);
    fs::copy(built.join(&exe), b.engines.join(&exe)).unwrap();
    let film = b.home.path().join("two.mka");
    let burst = |when: &str| format!("aevalsrc=exprs='if({when},0.3*(random(0)*2-1),0)':s=48000:d=9");
    media_core::ff::ffmpeg(|f| {
        f.args(["-f", "lavfi", "-i", &burst("lt(t,2)+between(t,3.5,5.5)+gt(t,7)"), "-f", "lavfi", "-i", &burst("between(t,5.9,6.6)")]);
        f.args(["-map", "0:a", "-map", "1:a", "-c:a", "pcm_s16le"]).arg(&film);
    }).unwrap();
    b.behave(json!({"project-render": {"give": {"output": film, "duration": 9}}}));
    let v = up_to(&b, "rough-cut", "pauses");
    println!("{}\n{:#}", v["message"], v["review"]["compare"]);
    assert!(v["message"].as_str().unwrap().contains("1 of the pauses that were found may hold more than silence"), "{}", v["message"]);
    let heard = shown(&v, "Listen here first");
    assert!(heard[0][0].as_f64().unwrap() > 5.5 && heard[0][1].as_f64().unwrap() < 7., "{heard}");
    let tidy = b.decide(&v, json!({}));
    let default = tidy["review"]["choices"]["pauses"]["default"].clone();
    assert!(default.as_array().unwrap().len() == 1 && default[0][1].as_f64().unwrap() < 3.5, "{default}");
    assert!(shown(&tidy, "Pauses to listen to first")[0]["reason"].as_str().unwrap().contains("sound track 2"), "{tidy:#}");
}

/// Each reason has its own words, and a reason this recipe does not know is not explained as another one.
#[test]
fn the_question_fits_the_reason() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    for name in ["rough-cut", "podcast"] {
        let b = Bench::new(&engines);
        b.behave(json!({"silence": {"large": true}}));
        let v = up_to(&b, name, "pauses");
        assert!(v["message"].as_str().unwrap().contains("no pause is suggested"), "{}", v["message"]);
        // Asked to see them anyway, the engine can still find some to listen to.
        b.behave(json!({"silence": {"listen": true}}));
        let v = b.decide(&v, json!({"approve": false, "adjust": {"confirm_large_cut": true}}));
        assert_eq!(v["review"]["step"], "pauses");
        assert!(v["message"].as_str().unwrap().contains("2 of the pauses"), "{}", v["message"]);

        let b = Bench::new(&engines);
        let levels = b.file("levels", "x");
        b.behave(json!({"silence": {"give": {"op": {"times": []}, "silences": [], "levels": levels, "needs_confirmation": {"reason": "new", "seconds": 1, "share": 0.1, "listen": []}}}}));
        let v = up_to(&b, name, "pauses");
        assert!(v["message"].as_str().unwrap().starts_with("Something about these pauses needs a look"), "{}", v["message"]);
    }
}

/// The person's own sound goes on unless they pick the cleaned one.
#[test]
fn cleaned_sound_is_used_only_when_a_person_picks_it() {
    let engines: Vec<&str> = catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect();
    for pick in [false, true] {
        let b = Bench::new(&engines);
        let v = up_to(&b, "podcast", "voice");
        assert_eq!((shown(&v, "Suggested"), shown(&v, "In use now")), (json!("listen"), json!("original")));
        assert!(shown(&v, "Short comparison")["files"]["taken_out"].is_string());
        // With cleanup turned off there are no measurements and nothing to compare, and the review still opens.
        let off = b.decide(&v, json!({"approve": false, "adjust": {"amount": 0}}));
        assert_eq!((&off["review"]["step"], shown(&off, "Suggested")), (&json!("voice"), json!("original")), "{off:#}");
        assert_eq!(off["review"]["choices"]["sound"]["default"], v["review"]["choices"]["sound"]["default"]);
        let v = b.decide(&off, json!({"approve": false, "adjust": {"amount": 0.5}}));
        let sound = &v["review"]["choices"]["sound"];
        let (cleaned, own) = (sound["only_from"][0].clone(), sound["only_from"][1].clone());
        assert_eq!(sound["default"], own);
        let v = b.decide(&v, if pick { json!({"choices": {"sound": cleaned}}) } else { json!({}) });
        onward(&b, v, "switch");
        assert_eq!(settings(&b, "multicam")["audio"], if pick { cleaned } else { own });
    }
}

#[test]
fn a_question_that_depends_on_the_result_is_checked() {
    let good: Value = serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == "rough-cut").unwrap().1).unwrap();
    let k = good["steps"].as_array().unwrap().iter().position(|s| s["id"] == "pauses").unwrap();
    let at = json!({"$": "result.needs_confirmation"});
    for (question, words) in [
        (json!([]), "in words"),
        (json!(7), "in words"),
        (json!([{"at": at, "is": "a", "say": "A"}]), "except the last one"),
        (json!([{"say": "A"}, {"say": "B"}]), "except the last one"),
        (json!([{"at": at, "say": "A"}, {"say": "B"}]), "except the last one"),
        (json!([{"at": {"$": "result.needs_confirmatoin"}, "is": "a", "say": "A"}, {"say": "B"}]), "does not return"),
        (json!([{"say": "{count} pauses"}]), "together with"),
        (json!([{"say": " "}]), "in words"),
    ] {
        let mut r = good.clone();
        r["steps"][k]["approve"]["question"] = question.clone();
        let found = format!("{:?}", recipe::problems(&r));
        assert!(found.contains(words), "{question}: {found}");
    }
}

#[test]
fn an_approval_that_is_not_always_asked_has_no_choices() {
    let mut r: Value = serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == "rough-cut").unwrap().1).unwrap();
    let k = r["steps"].as_array().unwrap().iter().position(|s| s["id"] == "pauses").unwrap();
    assert!(recipe::problems(&r).is_empty());
    r["steps"][k]["approve"]["choices"] = json!({"a": {"label": "A", "type": "text", "default": "x"}});
    assert!(format!("{:?}", recipe::problems(&r)).contains("not always asked"));
    r["steps"][k]["approve"]["choices"] = Value::Null;
    r["steps"][k]["approve"]["when"] = json!({"$": "result.needs_confirmatoin"});
    assert!(format!("{:?}", recipe::problems(&r)).contains("does not return"));
}
