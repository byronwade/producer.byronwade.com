mod common;
use common::*;
use media_generate_runner::{Caller, Engine};
use serde_json::{json, Value};
use std::{fs, time::{Duration, Instant}};

fn files(b: &Bench) -> Vec<String> {
    fs::read_dir(b.settings.data_dir.join("files")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect()
}

fn words(j: &Value) -> &str {
    j["words"].as_str().unwrap()
}

#[test]
fn a_shot_goes_from_request_to_version() {
    let c = Comfy::new(good(), Tricks { chunked: true, ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let q = b.prepare(&e, json!([b.request("a")]))[0].clone();
    assert_eq!((&q["cost"]["amount"], &q["stand_in"], &q["leaves"]["to"][0]), (&json!("0"), &json!(true), &json!(format!("127.0.0.1:{}", c.port))));
    assert_eq!(q["leaves"]["settings"], json!({"width": 848, "height": 480, "frames": 17, "fps": 16, "seed": 7, "steps": 30}));
    assert_eq!(c.submits(), 0, "preparing sends nothing");
    let id = begin(&e, &q).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    let j = over(&e, &id);
    assert_eq!(j["state"], "finished", "{j}");
    let sent = c.shared.lock().unwrap().submitted[0].clone();
    assert_eq!(sent["prompt_id"], id);
    let p = &sent["prompt"];
    assert_eq!((&p["6"]["inputs"]["text"], &p["3"]["inputs"]["seed"], &p["40"]["inputs"]["length"]), (&q["leaves"]["text"], &json!(7), &json!(17)));
    let mut want: Value = serde_json::from_str(include_str!("../workflows/text.json")).unwrap();
    for (n, i) in [("6", "text"), ("3", "seed"), ("3", "steps"), ("40", "width"), ("40", "height"), ("40", "length")] {
        want[n]["inputs"][i] = p[n]["inputs"][i].clone();
    }
    assert_eq!(*p, want, "only the named inputs change");

    let r = e.call(Caller::Program, "collect", &json!({})).unwrap();
    assert_eq!((&r["filed"][0]["version"], &r["held"]), (&json!("a-v1"), &json!([])), "{r}");
    assert_eq!(e.call(Caller::Program, "collect", &json!({})).unwrap()["filed"], json!([]));
    assert_eq!((job(&e, &id)["version"].clone(), files(&b).len()), (json!("a-v1"), 0));
    let now = story("story-open", &b.root(), json!({})).unwrap();
    assert_eq!((&now["status"]["a"]["state"], &now["versions"][0]["made"]["stand_in"], &now["versions"][0]["media"]["seconds"]),
        (&json!("ready"), &json!(true), &json!(1.0625)));
}

#[test]
fn approvals_work_once_and_only_for_a_person() {
    let c = Comfy::new(good(), Tricks { hold: Some("pending"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let q = b.prepare(&e, json!([b.request("a")]))[0].clone();
    let ask = json!({"quotes": [{"id": q["id"], "digest": q["digest"]}], "approve": null});
    for who in [Caller::Program, Caller::Assistant] {
        for action in ["request-start", "job-cancel", "job-discard", "online-allow"] {
            assert_eq!(e.call(who, action, &ask).unwrap_err().code, "person_only");
        }
    }
    let wrong = json!({"quotes": [{"id": q["id"], "digest": "0"}], "approve": null});
    assert_eq!(e.call(Caller::Person, "request-start", &wrong).unwrap_err().code, "changed");
    // The plugin changed after the quote was shown.
    let file = b.t.path().join("plugin/text.json");
    let before = fs::read_to_string(&file).unwrap();
    fs::write(&file, before.replace("\"cfg\": 6", "\"cfg\": 9")).unwrap();
    assert_eq!(begin(&e, &q).unwrap_err().code, "changed");
    fs::write(&file, before).unwrap();
    assert_eq!(begin(&e, &q).unwrap_err().code, "not_found", "that approval is used up");
    let q = b.prepare(&e, json!([b.request("a")]))[0].clone();
    begin(&e, &q).unwrap();
    assert_eq!(begin(&e, &q).unwrap_err().code, "not_found");
    let mut r = b.request("a");
    r["parts"][0]["missing_traits"] = json!(["short silver hair"]);
    assert_eq!(b.prepare(&e, json!([r]))[0]["refused"]["code"], "missing_trait");
    let mut r = b.request("a");
    r["seconds"] = json!(9);
    assert_eq!(b.prepare(&e, json!([r]))[0]["refused"]["code"], "unsupported");
}

#[test]
fn results_that_are_not_what_was_asked_for_are_refused() {
    let still = {
        let t = tempfile::tempdir().unwrap();
        picture(&t.path().join("a.png"), 848, 480);
        fs::read(t.path().join("a.png")).unwrap()
    };
    let whole = good();
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("a page", b"<!DOCTYPE html><title>Sign in</title>".to_vec(), "wrong_type"),
        ("cut short", whole[..whole.len() * 2 / 3].to_vec(), ""),
        ("empty", Vec::new(), ""),
        ("a picture", still, "wrong_result"),
        ("wrong size", made(640, 480, 17), "wrong_result"),
        ("one frame short", made(848, 480, 16), "wrong_result"),
    ];
    let c = Comfy::new(whole.clone(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    for (name, bytes, code) in cases {
        c.shared.lock().unwrap().result = bytes;
        let id = b.start(&e, "a");
        let j = over(&e, &id);
        assert_eq!(j["state"], "failed", "{name}: {j}");
        assert!(code.is_empty() || j["error"]["code"] == code, "{name}: {j}");
        assert!(files(&b).is_empty(), "{name}: the bad file is deleted");
    }
    // The control: the same path with the right clip passes.
    c.shared.lock().unwrap().result = whole;
    let id = b.start(&e, "a");
    assert_eq!(over(&e, &id)["state"], "finished");
}

#[test]
fn false_answers_and_errors_end_clearly() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let run = |t: Tricks| {
        c.trick(|x| *x = t);
        let id = b.start(&e, "a");
        over(&e, &id)
    };
    let j = run(Tricks { no_output: true, ..Default::default() });
    assert!(j["error"]["message"].as_str().unwrap().contains("did not save a file"), "{j}");
    let j = run(Tricks { bad_name: true, ..Default::default() });
    assert_eq!(j["state"], "failed", "a name outside the output folder is never asked for");
    assert_eq!(c.calls("GET /view"), 0);
    let j = run(Tricks { error: true, ..Default::default() });
    assert!(j["error"]["message"].as_str().unwrap().contains("KSampler Allocation on device"), "{j}");
    let j = run(Tricks { submit_status: Some(400), ..Default::default() });
    assert_eq!(j["error"]["code"], "bad_request", "{j}");
    assert_eq!(c.submits(), 3);
    let j = run(Tricks { false_length: true, ..Default::default() });
    assert_eq!((&j["state"], c.calls("GET /view")), (&json!("failed"), 5), "tries again, then stops");
    let j = run(Tricks { break_downloads: 2, ..Default::default() });
    assert_eq!((&j["state"], c.submits()), (&json!("finished"), 5), "a broken download is fetched again, not made again");
}

#[test]
fn endless_and_dripping_replies_are_cut_off() {
    let c = Comfy::new(good(), Tricks { endless: true, ..Default::default() });
    let mut b = Bench::new(c.port);
    b.settings.largest_file = 3 << 20;
    let e = b.engine();
    let id = b.start(&e, "a");
    assert_eq!(over(&e, &id)["error"]["code"], "too_large");
    assert!(files(&b).is_empty());
    // A drip never goes quiet, so only stopping or the total deadline ends it. Stopping must be quick.
    c.trick(|t| *t = Tricks { drip: true, ..Default::default() });
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "downloading");
    std::thread::sleep(Duration::from_millis(300));
    let clock = Instant::now();
    drop(e);
    assert!(clock.elapsed() < Duration::from_secs(5));
    c.trick(|t| *t = Tricks::default());
    let e = b.engine();
    assert_eq!((over(&e, &id)["state"].clone(), c.submits()), (json!("finished"), 2), "the download continues after a restart");
}

#[test]
fn a_lost_reply_is_searched_for_and_never_sent_twice() {
    let c = Comfy::new(good(), Tricks { lose_submit: true, ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    assert_eq!((over(&e, &id)["state"].clone(), c.submits()), (json!("finished"), 1));
    // It takes the work and then says nothing.
    c.trick(|t| *t = Tricks { hang_submit: true, ..Default::default() });
    let id = b.start(&e, "a");
    assert_eq!((over(&e, &id)["state"].clone(), c.submits()), (json!("finished"), 2));

    // ComfyUI never kept it.
    c.trick(|t| *t = Tricks { drop_submit: true, ..Default::default() });
    let id = b.start(&e, "b");
    let j = until(&e, &id, |j| words(j).contains("before trying again"));
    assert_eq!(j["state"], "unknown");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(c.submits(), 3);
    drop(e);
    let e = b.engine();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!((job(&e, &id)["state"].clone(), c.submits()), (json!("unknown"), 3), "a restart does not send it either");
    // The person gives it up.
    let r = e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    assert_eq!((&r["stopped"], &r["job"]["state"]), (&json!(true), &json!("cancelled")), "{r}");

    // A 500 is not a clear no.
    c.trick(|t| *t = Tricks { submit_status: Some(500), ..Default::default() });
    let id = b.start(&e, "c");
    until(&e, &id, |j| j["state"] == "unknown");
}

#[test]
fn work_that_vanished_with_comfyui_fails_and_is_not_made_again() {
    let c = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| j["state"] == "running");
    c.shared.lock().unwrap().jobs.clear();
    let j = over(&e, &id);
    assert!(j["error"]["message"].as_str().unwrap().contains("closed or was cleared"), "{j}");
    assert_eq!(c.submits(), 1);
}

#[test]
fn only_our_own_work_is_cancelled() {
    let c = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    c.shared.lock().unwrap().jobs.insert("someone-else".into(), "running");
    let cancel = |id: &str| e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    let (id, waiting) = (b.start(&e, "a"), b.start(&e, "b"));
    until(&e, &id, |j| j["state"] == "running");
    assert_eq!(cancel(&waiting)["message"], "Stopped.");
    assert_eq!(c.submits(), 1, "one at a time, and a waiting job is never sent after a cancel");
    assert_eq!(cancel(&id)["stopped"], true);
    c.trick(|t| t.hold = Some("pending"));
    let id = b.start(&e, "c");
    until(&e, &id, |j| words(j) == "In ComfyUI's queue");
    assert_eq!(cancel(&id)["stopped"], true);
    let s = c.shared.lock().unwrap();
    assert_eq!(s.jobs.get("someone-else"), Some(&"running"));
    for call in s.calls.iter().filter(|c| c.starts_with("POST /interrupt") || c.starts_with("POST /queue")) {
        assert!(call.contains('-') && !call.contains("someone-else") && !call.contains("clear"), "{call}");
    }
}

#[test]
fn missing_parts_and_paid_nodes_are_named_before_anything_is_sent() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    for (t, code, name) in [
        (Tricks { api_node: true, ..Default::default() }, "api_node", "SaveWEBM"),
        (Tricks { without_node: Some("SaveWEBM"), ..Default::default() }, "unsupported", "SaveWEBM"),
        (Tricks { without_file: Some("wan_2.1_vae.safetensors"), ..Default::default() }, "unsupported", "wan_2.1_vae.safetensors"),
    ] {
        c.trick(|x| *x = t);
        let id = b.start(&e, "a");
        let j = over(&e, &id);
        assert!(j["error"]["code"] == code && j["error"]["message"].as_str().unwrap().contains(name), "{j}");
    }
    assert_eq!(c.submits(), 0);
}

#[test]
fn comfyui_can_start_later_and_recording_comes_first() {
    let port = Comfy::closed_port();
    let b = Bench::new(port);
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| words(j).contains("Start it and this will begin"));
    e.call(Caller::Program, "busy", &json!({"busy": true})).unwrap();
    // Let a try that had already begun give up on the closed port.
    std::thread::sleep(Duration::from_millis(3500));
    let c = Comfy::on(port, good(), Tricks::default());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(c.submits(), 0, "nothing starts while Studio is recording");
    e.call(Caller::Program, "busy", &json!({"busy": false})).unwrap();
    assert_eq!(over(&e, &id)["state"], "finished");
}

#[test]
fn space_is_bounded_until_clips_are_filed_or_discarded() {
    let clip = good();
    let c = Comfy::new(clip.clone(), Tricks::default());
    let mut b = Bench::new(c.port);
    b.settings.most_bytes = clip.len() as u64 + 10;
    let e = b.engine();
    let (one, two) = (b.start(&e, "a"), b.start(&e, "b"));
    assert_eq!(over(&e, &one)["state"], "finished");
    until(&e, &two, |j| words(j).contains("not enough space"));
    let used: u64 = fs::read_dir(b.settings.data_dir.join("files")).unwrap().flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    assert!(used <= b.settings.most_bytes);
    e.call(Caller::Person, "job-discard", &json!({"job": one})).unwrap();
    assert_eq!((over(&e, &two)["state"].clone(), c.submits()), (json!("finished"), 2));
}

#[test]
fn a_first_frame_is_sent_without_its_name_or_details() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    let file = b.t.path().join("private name.png");
    picture(&file, 848, 480);
    // A text note after the PNG header, which is where cameras and editors keep details.
    let mut bytes = fs::read(&file).unwrap();
    let note = b"Comment\0SECRET-PLACE";
    let mut chunk = (note.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(b"tEXt");
    chunk.extend_from_slice(note);
    let crc = chunk[4..].iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }));
    chunk.extend_from_slice(&(!crc).to_be_bytes());
    bytes.splice(33..33, chunk);
    fs::write(&file, &bytes).unwrap();
    let added = story("reference-add", &b.root(), json!({"file": file, "people": "invented", "subjects": []})).unwrap()["file"].clone();
    b.change(|s| s["scenes"][0]["shots"][3]["start"] = json!({"from": "file", "file": added, "people": "invented", "subjects": []}));
    let id = b.start(&e, "p");
    let j = over(&e, &id);
    assert_eq!((&j["state"], &j["people"]), (&json!("finished"), &json!("invented")), "{j}");
    let s = c.shared.lock().unwrap();
    let sent = &s.uploads[0];
    for secret in [&b"SECRET-PLACE"[..], b"private name", b"Lantern"] {
        assert!(!sent.windows(secret.len()).any(|w| w == secret));
    }
    let name = s.submitted[0]["prompt"]["52"]["inputs"]["image"].as_str().unwrap();
    assert!(name.starts_with("producer-") && String::from_utf8_lossy(sent).contains(name));
    drop(s);
    // Without the picture this model cannot work.
    b.change(|s| s["scenes"][0]["shots"][3]["start"] = json!({"from": "none"}));
    assert_eq!(b.prepare(&e, json!([b.request("p")]))[0]["refused"]["code"], "unsupported");
}

/// Uses the real media-trust program from this branch. PRODUCER_TOOLS can name another folder.
#[test]
fn real_people_need_permission_when_asked_and_when_sent() {
    let c = Comfy::new(good(), Tricks::default());
    let mut b = Bench::new(c.port);
    b.change(|s| {
        s["bible"] = json!([{"id": "mara", "kind": "character", "name": "Mara", "description": "A keeper", "person": {"real": true, "subject": "mara-example"},
            "traits": [], "wears": [], "references": []}]);
        s["scenes"][0]["shots"][0]["cast"] = json!([{"character": "mara", "wears": null}]);
    });
    let refused = |b: &Bench| b.prepare(&b.engine(), json!([b.request("a")]))[0]["refused"]["code"].clone();
    assert_eq!(refused(&b), "person", "no program and no record");
    let tools = std::env::var_os("PRODUCER_TOOLS").map(Into::into)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../media-trust/target/debug"));
    let program = tools.join("media-trust.exe");
    if !program.exists() {
        println!("SKIPPED the rest: media-trust is not built");
        return;
    }
    b.settings.tools_dir = Some(tools);
    b.settings.permission_record = Some(b.t.path().join("record"));
    assert_eq!(refused(&b), "person", "no record yet");
    let proof = b.t.path().join("release.txt");
    fs::write(&proof, "STAND-IN release").unwrap();
    let trust = |preset: &str, mut v: Value| {
        use std::{io::Write, process::Stdio};
        v["record"] = json!(b.t.path().join("record"));
        let out = b.t.path().join(format!("{preset}-{}", media_generate_runner::uuid()));
        let mut p = std::process::Command::new(&program).arg(preset).arg(out).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        p.stdin.take().unwrap().write_all(v.to_string().as_bytes()).unwrap();
        serde_json::from_slice::<Value>(&p.wait_with_output().unwrap().stdout).unwrap()
    };
    let project = b.request("a")["story"].clone();
    let g = trust("permission-grant", json!({"subject": "mara-example", "name": "Mara Example", "projects": project, "purposes": "film", "uses": ["likeness"],
        "expires": "2090-01-01", "verify": {"method": "signed_release", "confirmed_by": "Producer", "evidence": proof}}));
    assert_eq!(g["verified"], true, "{g}");
    let e = b.engine();
    let q = b.prepare(&e, json!([b.request("a")]))[0].clone();
    assert!(q["refused"].is_null(), "{q}");
    e.call(Caller::Program, "busy", &json!({"busy": true})).unwrap();
    let id = begin(&e, &q).unwrap()["jobs"][0]["id"].as_str().unwrap().to_owned();
    let r = trust("permission-revoke", json!({"grant": g["grant"], "reason": "Changed her mind"}));
    assert!(r["error"].is_null(), "{r}");
    e.call(Caller::Program, "busy", &json!({"busy": false})).unwrap();
    let j = over(&e, &id);
    assert_eq!((&j["error"]["code"], c.submits()), (&json!("person"), 0), "withdrawn while waiting: {j}");
}

/// Runs only as the program that gets killed below.
#[test]
#[ignore = "started by a_kill_during_submit_never_sends_twice"]
fn child() {
    let Ok(dir) = std::env::var("RUNNER_KILL_DIR") else { return };
    let mut s = media_generate_runner::Settings::new(format!("{dir}/data").into());
    s.plugin = Some(format!("{dir}/plugin").into());
    s.port = std::env::var("RUNNER_KILL_PORT").unwrap().parse().unwrap();
    s.pace = quick();
    s.pace.call = Duration::from_secs(60);
    let e = Engine::new(s, |_| {}).unwrap();
    let r: Value = serde_json::from_slice(&fs::read(format!("{dir}/request.json")).unwrap()).unwrap();
    let ask = json!({"story_folder": format!("{dir}/story"), "requests": [r]});
    let q = e.call(Caller::Person, "request-prepare", &ask).unwrap()["quotes"][0].clone();
    begin(&e, &q).unwrap();
    std::thread::sleep(Duration::from_secs(120));
}

#[test]
fn a_kill_during_submit_never_sends_twice() {
    // No reply comes, so at the kill Studio cannot know whether the work was accepted.
    let c = Comfy::new(good(), Tricks { hang_submit: true, ..Default::default() });
    let b = Bench::new(c.port);
    fs::write(b.t.path().join("request.json"), b.request("a").to_string()).unwrap();
    let (mut sending, mut start) = (0, 0);
    for ms in [0, 5, 20, 100, 1000] {
        let mut p = std::process::Command::new(std::env::current_exe().unwrap()).args(["child", "--ignored", "--exact"])
            .env("RUNNER_KILL_DIR", b.t.path()).env("RUNNER_KILL_PORT", c.port.to_string())
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        while c.submits() == start && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(ms));
        p.kill().unwrap();
        p.wait().unwrap();
        start += 1;
        assert_eq!(c.submits(), start);
        for f in fs::read_dir(b.settings.data_dir.join("jobs")).unwrap().flatten() {
            let v: Value = serde_json::from_slice(&fs::read(f.path()).unwrap_or_default()).unwrap_or_default();
            sending += usize::from(v["job"]["state"] == "sending");
        }
        let e = b.engine();
        let all = e.call(Caller::Person, "jobs", &json!({})).unwrap()["jobs"].clone();
        assert_eq!(all.as_array().unwrap().len(), start);
        for j in all.as_array().unwrap() {
            assert_eq!(over(&e, j["id"].as_str().unwrap())["state"], "finished");
        }
        assert_eq!(c.submits(), start, "killed {ms} ms after the submit arrived");
    }
    assert_eq!(sending, 5, "every kill lands between the submit and its answer");
}

#[test]
fn two_engines_and_damaged_records() {
    let c = Comfy::new(good(), Tricks::default());
    let b = Bench::new(c.port);
    let e = b.engine();
    assert_eq!(Engine::new(b.settings.clone(), |_| {}).err().unwrap().code, "already_running");
    let id = b.start(&e, "a");
    over(&e, &id);
    drop(e);
    let jobs = b.settings.data_dir.join("jobs");
    fs::write(jobs.join("broken.json"), "{\"job\":").unwrap();
    fs::write(b.settings.data_dir.join("files/left.part"), "half").unwrap();
    let e = b.engine();
    assert_eq!(job(&e, &id)["state"], "finished");
    assert!(jobs.join("broken.damaged").exists() && files(&b).len() == 1);
    drop(e);
    // The same folder, written another way.
    let mut settings = b.settings.clone();
    settings.data_dir = settings.data_dir.to_str().unwrap().to_uppercase().into();
    let e = Engine::new(settings, |_| {}).unwrap();
    assert_eq!(e.call(Caller::Program, "collect", &json!({})).unwrap()["filed"][0]["version"], "a-v1");
    let id = b.start(&e, "b");
    over(&e, &id);
    drop(e);
    fs::write(jobs.join(format!("{id}.json")), "").unwrap();
    drop(b.engine());
    drop(b.engine());
    assert_eq!(files(&b), [format!("{id}.webm")], "a clip outlives its damaged record");
}

#[test]
fn a_long_wait_pauses_but_can_be_cancelled_and_a_restart_looks_again() {
    let c = Comfy::new(good(), Tricks { hold: Some("running"), ..Default::default() });
    let mut b = Bench::new(c.port);
    b.settings.pace.give_up = Duration::ZERO;
    let e = b.engine();
    let id = b.start(&e, "a");
    until(&e, &id, |j| words(j).contains("Choose Check"));
    let r = e.call(Caller::Person, "job-cancel", &json!({"job": id})).unwrap();
    assert_eq!((&r["stopped"], c.calls("POST /interrupt")), (&json!(true), 1), "{r}");
    // Closed for much longer than the wait.
    b.settings.pace.give_up = Duration::from_secs(600);
    drop(e);
    let e = b.engine();
    let id = b.start(&e, "b");
    until(&e, &id, |j| j["state"] == "running");
    drop(e);
    let file = b.settings.data_dir.join("jobs").join(format!("{id}.json"));
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    v["own"]["looking_since"] = json!(1);
    fs::write(&file, v.to_string()).unwrap();
    let e = b.engine();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(words(&job(&e, &id)), "ComfyUI is making this");
    *c.shared.lock().unwrap().jobs.get_mut(&id).unwrap() = "done";
    assert_eq!((over(&e, &id)["state"].clone(), c.submits()), (json!("finished"), 2));
}

#[test]
fn a_slow_download_ends_at_its_deadline_and_the_queue_goes_on() {
    let c = Comfy::new(good(), Tricks { drip: true, ..Default::default() });
    let mut b = Bench::new(c.port);
    b.settings.pace.download = Duration::from_millis(700);
    let e = b.engine();
    let (slow, next) = (b.start(&e, "a"), b.start(&e, "b"));
    let j = over(&e, &slow);
    assert_eq!((&j["state"], &j["error"]["code"], c.calls("GET /view")), (&json!("failed"), &json!("failed"), 5), "{j}");
    c.trick(|t| *t = Tricks::default());
    // The second may have met the slow server too, but it always ends.
    over(&e, &next);
    let id = b.start(&e, "c");
    assert_eq!(over(&e, &id)["state"], "finished");
}

#[test]
fn the_check_says_what_is_missing() {
    let c = Comfy::new(good(), Tricks { without_file: Some("wan2.1_t2v_1.3B_fp16.safetensors"), ..Default::default() });
    let b = Bench::new(c.port);
    let e = b.engine();
    let check = |args: Value| e.call(Caller::Assistant, "check", &args).unwrap();
    let r = check(json!({}));
    assert_eq!((&r["comfyui"]["state"], &r["workflows"][0]["ready"], &r["workflows"][1]["ready"]), (&json!("running"), &json!(false), &json!(true)), "{r}");
    assert_eq!(r["workflows"][0]["missing_files"], json!(["wan2.1_t2v_1.3B_fp16.safetensors"]));
    c.trick(|t| t.html = true);
    assert_eq!(check(json!({}))["comfyui"]["state"], "not_comfyui");
    // Not running, but its folder is known.
    let folder = b.t.path().join("ComfyUI");
    fs::create_dir_all(folder.join("models/vae")).unwrap();
    fs::write(folder.join("models/vae/wan_2.1_vae.safetensors"), "STAND-IN").unwrap();
    let r = check(json!({"port": Comfy::closed_port(), "folder": folder}));
    assert_eq!(r["comfyui"]["state"], "not_running");
    assert_eq!(r["workflows"][0]["missing_files"], json!(["wan2.1_t2v_1.3B_fp16.safetensors", "umt5_xxl_fp8_e4m3fn_scaled.safetensors"]));
    assert_eq!(c.submits(), 0);
}
