mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path};

fn code(r: Reply) -> &'static str {
    r.unwrap_err().code
}

#[test]
fn a_request_uses_the_same_words_in_the_same_order() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("100% story");
    lantern(&root);
    let r = request(&root, "s1-a");
    let ids: Vec<&str> = r["parts"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["style", "place", "character-mara", "camera", "action", "dialogue", "sound"]);
    let words: Vec<&str> = r["parts"].as_array().unwrap().iter().map(|p| p["text"].as_str().unwrap()).collect();
    assert_eq!(words[0], "Gouache painting, soft paper texture, warm lamplight. amber, slate blue and cream only.");
    assert_eq!(words[2], "Mara [[mara-front]]: A lighthouse keeper in her sixties. short silver hair. Wears Oilskin coat: long yellow oilskin coat, brass clasps.");
    assert_eq!(words[5], "Mara says, whispered: \"That was never lit.\"");
    assert_eq!((&r["aspect"], &r["makes"], &r["seconds"], &r["waiting"]), (&json!("16:9"), &json!("video"), &json!(2), &Value::Null));
    assert_eq!(r["references"][0]["sha256"], {
        let f = fs::read(r["references"][0]["path"].as_str().unwrap()).unwrap();
        json!(media_generate::util::hex(&<sha2::Sha256 as sha2::Digest>::digest(&f)))
    });
    let keys: Vec<&String> = r["inputs"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["lamp-room", "mara", "oilskin", "shot", "style"]);
    assert_eq!(r, request(&root, "s1-a"));
    let fields: Vec<&String> = r.as_object().unwrap().keys().collect();
    assert_eq!(fields, ["aspect", "avoid", "extends", "first_frame", "format", "inputs", "last_frame", "makes", "parts", "people", "realistic",
        "references", "revision", "seconds", "shot", "story", "target", "waiting"], "format 1 has exactly these fields");
    let two = call("shot-request", &root, json!({"shots": ["s1-b", "s1-a"], "mode": "omni"})).unwrap();
    assert_eq!((&two["requests"][0]["shot"], &two["requests"][1]["target"]["mode"]), (&json!("s1-b"), &json!("omni")));
    assert_eq!(code(call("shot-request", &root, json!({"shot": "nope"}))), "no_shot");
    assert_eq!(code(call("shot-request", &root, json!({"shot": "s1-a", "key": "x"}))), "not_valid");
}

#[test]
fn edits_stay_and_locked_traits_are_watched() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    let part = |r: &Value| r["parts"][2].clone();
    let auto = part(&request(&root, "s1-a"));
    let words = "Mara with short silver hair, soaked.";
    story["scenes"][0]["shots"][0]["edits"] = json!({"character-mara": {"text": words, "auto_sha256": auto["auto_sha256"]}});
    save(&root, &mut story);
    let p = part(&request(&root, "s1-a"));
    assert_eq!((&p["text"], &p["edited"], &p["source_changed"], &p["missing_traits"]), (&json!(words), &json!(true), &json!(false), &json!([])));
    story["bible"][0]["traits"][0]["text"] = json!("long white hair");
    save(&root, &mut story);
    let p = part(&request(&root, "s1-a"));
    assert_eq!((&p["text"], &p["source_changed"], &p["missing_traits"]), (&json!(words), &json!(true), &json!(["long white hair"])));
    assert!(p["auto"].as_str().unwrap().contains("long white hair"));
    story["bible"][0]["traits"][0]["locked"] = json!(false);
    save(&root, &mut story);
    assert_eq!(part(&request(&root, "s1-a"))["missing_traits"], json!([]));
}

#[test]
fn two_saves_from_one_revision_and_fields_from_a_newer_studio() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    let base = story["revision"].clone();
    // A newer Studio wrote these.
    let mut disk = story.clone();
    disk["future"] = json!({"a": 1});
    disk["bible"][0]["mood"] = json!("calm");
    fs::write(root.join("story.json"), disk.to_string()).unwrap();
    story["logline"] = json!("One");
    call("story-save", &root, json!({"base_revision": base, "story": story})).unwrap();
    let before = files(&root);
    story["logline"] = json!("Two");
    let e = call("story-save", &root, json!({"base_revision": base, "story": story})).unwrap_err();
    assert_eq!((e.code, &e.details["revision"]), ("changed_elsewhere", &json!(base.as_u64().unwrap() + 1)));
    assert_eq!(before, files(&root), "a refused save writes nothing");
    let now = reopen(&root)["story"].clone();
    assert_eq!((&now["logline"], &now["future"], &now["bible"][0]["mood"]), (&json!("One"), &json!({"a": 1}), &json!("calm")));

    let eight: Vec<_> = (0..8).map(|i| {
        let (root, mut story) = (root.clone(), now.clone());
        std::thread::spawn(move || {
            story["logline"] = json!(format!("Writer {i}"));
            call("story-save", &root, json!({"base_revision": story["revision"], "story": story})).is_ok()
        })
    }).collect();
    assert_eq!(eight.into_iter().map(|h| h.join().unwrap()).filter(|ok| *ok).count(), 1);

    fs::write(root.join("story.json"), disk.to_string().replace("logiccut.story/1", "logiccut.story/2")).unwrap();
    assert_eq!(code(call("story-open", &root, json!({}))), "newer_format");
    fs::write(root.join("story.json"), "{\"format\":").unwrap();
    assert_eq!(code(call("story-open", &root, json!({}))), "damaged");
}

#[test]
fn stories_that_cannot_work_are_refused() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let story = lantern(&root);
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut s = story.clone();
        change(&mut s);
        call("story-save", &root, json!({"base_revision": story["revision"], "story": s})).unwrap_err().message
    };
    let shot = |s: &mut Value, key: &str, v: Value| s["scenes"][0]["shots"][0][key] = v;
    assert!(refused(&|s| s["rate"] = json!("23.976")).contains("frame rate"));
    assert!(refused(&|s| s["width"] = json!(1921)).contains("even"));
    assert!(refused(&|s| s["bible"][1]["id"] = json!("mara")).contains("used twice"));
    assert!(refused(&|s| s["bible"][1]["id"] = json!("shot")).contains("used twice"));
    assert!(refused(&|s| s["bible"][0]["references"][0]["file"] = json!("files/../../secret.png")).contains("story folder"));
    assert!(refused(&|s| s["bible"][0]["references"][0]["file"] = json!("files/abcd.png")).contains("missing"));
    assert!(refused(&|s| s["bible"][0]["references"][0]["people"] = json!("real")).contains("Say who"));
    assert!(refused(&|s| shot(s, "cast", json!([{"character": "oilskin", "wears": null}]))).contains("cast"));
    assert!(refused(&|s| shot(s, "framing", json!("closeup"))).contains("framing"));
    assert!(refused(&|s| shot(s, "chosen", json!("s1-a-v9"))).contains("does not exist"));
    assert!(refused(&|s| shot(s, "start", json!({"from": "version", "shot": "s1-b", "version": "s1-b-v1", "frame": "last"}))).contains("does not exist"));
    assert!(refused(&|s| shot(s, "end", json!({"from": "previous"}))).contains("end frame"));
    assert_eq!(reopen(&root)["story"], story);
    assert_eq!(code(call("story-create", &root, json!({"title": "x", "rate": "24", "width": 16, "height": 16}))), "not_empty");
    assert_eq!(code(call("story-open", Path::new("relative"), json!({}))), "not_valid");
}

#[test]
fn versions_never_change_and_stale_says_why() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    let file = t.path().join("a.mp4");
    clip(&file, 48, "24", &[]);
    let v1 = add(&root, "s1-a", &file, "job-1").unwrap();
    add(&root, "s1-b", &file, "job-2").unwrap();
    assert_eq!((&v1["id"], &v1["number"], &v1["media"]["seconds"], &v1["media"]["rate"]), (&json!("s1-a-v1"), &json!(1), &json!(2), &json!("24")));
    assert_eq!((&v1["media"]["width"], &v1["people"], &v1["made"]["stand_in"], &v1["made"]["job"]), (&json!(320), &json!("invented"), &json!(true), &json!("job-1")));
    let kept = files(&root.join("versions"));

    let now = reopen(&root);
    assert_eq!(now["story"]["scenes"][0]["shots"][0]["chosen"], "s1-a-v1");
    assert!(now["story"]["revision"].as_u64() > story["revision"].as_u64(), "an older page must not save over the choice");
    for s in ["s1-a", "s1-b"] {
        assert_eq!(now["status"][s], json!({"state": "ready", "reasons": [], "too_short": false}));
    }
    story = now["story"].clone();
    story["bible"][0]["traits"][0]["text"] = json!("long white hair");
    let status = save(&root, &mut story);
    assert_eq!(status["s1-a"]["state"], "stale");
    assert_eq!(status["s1-a"]["reasons"], json!(["Mara's hair changed after this was made."]));
    assert_eq!(status["s1-b"]["state"], "ready", "Tom's shot does not use Mara");

    story["scenes"][0]["shots"][0]["kept"] = json!({"version": "s1-a-v1", "inputs": request(&root, "s1-a")["inputs"]});
    assert_eq!(save(&root, &mut story)["s1-a"]["state"], "ready");
    story["bible"][2]["description"] = json!("torn yellow coat");
    assert_eq!(save(&root, &mut story)["s1-a"]["state"], "stale", "keeping lasts until the next change");
    story["bible"][2]["description"] = json!("long yellow oilskin coat, brass clasps");
    story["bible"][0]["traits"][0]["text"] = json!("short silver hair");
    assert_eq!(save(&root, &mut story)["s1-a"]["state"], "ready", "changing back is up to date again");

    // Not part of what the picture was made from.
    story["scenes"][0]["shots"][0]["target"]["size"] = json!("720p");
    story["scenes"][0]["shots"][0]["notes"] = json!("Nice");
    story["bible"][0]["traits"][0]["locked"] = json!(false);
    assert_eq!(save(&root, &mut story)["s1-a"]["state"], "ready");
    story["scenes"][0]["shots"][0]["cast"] = json!([{"character": "mara", "wears": []}, {"character": "tom", "wears": null}]);
    story["scenes"][0]["shots"][0]["framing"] = json!("wide");
    let why = save(&root, &mut story)["s1-a"]["reasons"].clone();
    assert_eq!(why, json!(["Oilskin coat is no longer used in this shot.", "The framing changed after this was made.", "Tom was added after this was made."]));

    let v2 = add(&root, "s1-a", &file, "job-3").unwrap();
    assert_eq!(v2["id"], "s1-a-v2");
    assert_eq!(reopen(&root)["story"]["scenes"][0]["shots"][0]["chosen"], "s1-a-v1", "the person compares first");
    let after = files(&root.join("versions"));
    assert!(kept.iter().all(|f| after.contains(f)), "earlier versions keep every byte");
}

#[test]
fn a_job_is_filed_once_even_after_a_stop() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    lantern(&root);
    let file = t.path().join("a.mp4");
    clip(&file, 24, "24", &[]);
    let before = fs::read(root.join("story.json")).unwrap();
    let first = add(&root, "s1-a", &file, "job-1").unwrap();
    // The state left by a stop between moving the folder and saving the story, plus an unfinished copy.
    fs::write(root.join("story.json"), before).unwrap();
    fs::create_dir(root.join("versions/.new")).unwrap();
    fs::write(root.join("versions/.new/clip.mp4"), "half").unwrap();
    assert_eq!(add(&root, "s1-a", &file, "job-1").unwrap(), first);
    let now = reopen(&root);
    assert_eq!((now["versions"].as_array().unwrap().len(), &now["story"]["scenes"][0]["shots"][0]["chosen"]), (1, &json!("s1-a-v1")));
    assert!(!root.join("versions/.new").exists());

    // Many at once: every job gets its own number, and repeats get the same one.
    let jobs: Vec<_> = (0..6).map(|i| {
        let (root, file) = (root.clone(), file.clone());
        std::thread::spawn(move || add(&root, "s1-b", &file, &format!("many-{}", i % 3)).unwrap()["id"].as_str().unwrap().to_owned())
    }).collect();
    let mut ids: Vec<String> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids, ["s1-b-v1", "s1-b-v2", "s1-b-v3"]);
}

#[test]
fn damaged_and_mislabeled_media_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    lantern(&root);
    let good = t.path().join("good.mp4");
    clip(&good, 48, "24", &["-c:v", "libx264", "-movflags", "+faststart", "-g", "12", "-pix_fmt", "yuv420p"]);
    let bytes = fs::read(&good).unwrap();
    let cut = t.path().join("cut.mp4");
    fs::write(&cut, &bytes[..bytes.len() * 2 / 3]).unwrap();
    let page = t.path().join("page.mp4");
    fs::write(&page, "<!DOCTYPE html><title>Sign in</title>").unwrap();
    assert_eq!(code(add(&root, "s1-a", &cut, "a")), "damaged_media");
    assert_eq!(code(add(&root, "s1-a", &page, "b")), "wrong_type");
    assert!(reopen(&root)["versions"].as_array().unwrap().is_empty());
    assert!(!root.join("versions/.new").exists());
    let renamed = t.path().join("clip.dat");
    fs::write(&renamed, &bytes).unwrap();
    assert_eq!(add(&root, "s1-a", &renamed, "c").unwrap()["file"], "clip.mp4", "the contents decide the type");
    let mut unanswered = json!({"shot": "s1-a", "file": good, "made": made(), "inputs": {}, "people": null, "subjects": []});
    assert_eq!(code(call("version-add", &root, unanswered.clone())), "person");
    unanswered["made"]["api_key"] = json!("test-key-not-real-0001");
    assert_eq!(code(call("version-add", &root, unanswered)), "not_valid");
}

#[test]
fn first_and_last_frames_are_exact() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("50% done");
    lantern(&root);
    let base = t.path();
    let uneven = "select='not(mod(n,3))+lt(n,10)',setpts=PTS";
    let cases: [(&str, u32, u32, Vec<&str>); 5] = [
        ("b-frames.mp4", 47, 46, vec!["-c:v", "libx264", "-crf", "4", "-bf", "4", "-g", "250", "-pix_fmt", "yuv420p"]),
        ("one.mp4", 1, 0, vec!["-c:v", "libx264", "-crf", "4", "-pix_fmt", "yuv420p"]),
        ("vp9.webm", 25, 24, vec!["-c:v", "libvpx-vp9", "-crf", "10", "-b:v", "0", "-deadline", "realtime", "-cpu-used", "8"]),
        ("prores.mov", 13, 12, vec!["-c:v", "prores_ks"]),
        // Source frames 0 to 9, then every third up to 48.
        ("uneven.mp4", 23, 48, vec!["-vf", uneven, "-fps_mode", "passthrough", "-c:v", "libx264", "-crf", "4", "-pix_fmt", "yuv420p"]),
    ];
    for (i, (name, frames, last, more)) in cases.iter().enumerate() {
        let file = base.join(name);
        clip(&file, *frames, "24", more);
        let v = add(&root, "s1-a", &file, &format!("job-{i}")).unwrap();
        let dir = root.join("versions").join(v["id"].as_str().unwrap());
        assert_eq!((frame_number(&dir.join("first.png")), frame_number(&dir.join("last.png"))), (0, *last), "{name}");
    }
}

#[test]
fn filmed_shots_link_the_original_and_notice_changes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    let file = t.path().join("camera.mp4");
    clip(&file, 48, "24", &[]);
    let original = fs::read(&file).unwrap();
    let shot = &mut story["scenes"][0]["shots"][0];
    shot["kind"] = json!("filmed");
    shot["source"] = json!({"path": file, "in": 0.5, "out": 1.5});
    shot["seconds"] = json!(1);
    save(&root, &mut story);
    let args = json!({"shot": "s1-a", "file": file, "made": {"by": "file"}, "inputs": {}, "people": null, "subjects": []});
    let v = call("version-add", &root, args).unwrap()["version"].clone();
    assert_eq!((&v["kind"], &v["file"], &v["made"]["model"], &v["segments"][0]["in"]), (&json!("filmed"), &Value::Null, &Value::Null, &json!(0.5)));
    let dir = root.join("versions/s1-a-v1");
    assert_eq!((frame_number(&dir.join("first.png")), frame_number(&dir.join("last.png"))), (12, 35));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3, "the original is not copied");
    assert_eq!(fs::read(&file).unwrap(), original);
    assert_eq!(reopen(&root)["status"]["s1-a"]["state"], "ready");
    let cut = call("edit-list", &root, json!({"scenes": ["s1"]})).unwrap();
    assert_eq!((&cut["clips"][0]["src"], &cut["clips"][0]["n"]), (&json!(0.5), &json!(24)));

    // Nobody said who is in it, so the next shot cannot start from its last frame.
    let mut story = reopen(&root)["story"].clone();
    story["scenes"][0]["shots"][1]["start"] = json!({"from": "previous"});
    save(&root, &mut story);
    assert_eq!(code(call("shot-request", &root, json!({"shot": "s1-b"}))), "person");

    clip(&file, 40, "24", &[]);
    let now = reopen(&root)["status"]["s1-a"].clone();
    assert_eq!((&now["state"], &now["reasons"][0]), (&json!("missing_file"), &json!("The original file moved or changed.")));
}

#[test]
fn continuing_waits_for_the_shot_before_and_extending_joins_nothing() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    lantern(&root);
    let r = request(&root, "s2-a");
    assert_eq!((&r["waiting"]["for_shot"], &r["first_frame"]), (&json!("s1-b"), &Value::Null));
    assert_eq!(reopen(&root)["status"]["s2-a"]["state"], "waiting");
    let file = t.path().join("a.mp4");
    clip(&file, 24, "24", &[]);
    add(&root, "s1-b", &file, "one").unwrap();
    assert_eq!(reopen(&root)["status"]["s2-a"]["state"], "empty", "ready to review, across scenes");
    let r = request(&root, "s2-a");
    assert_eq!((&r["waiting"], &r["inputs"]["first_frame"], &r["first_frame"]["people"]), (&Value::Null, &json!("s1-b-v1"), &json!("invented")));
    assert_eq!(frame_number(Path::new(r["first_frame"]["path"].as_str().unwrap())), 23);

    // Extend 1B by a second, twice.
    let mut last = "s1-b-v1".to_string();
    for (i, total) in [(2u64, 47u64), (3, 70)] {
        let r = call("extend-request", &root, json!({"shot": "s1-b", "version": last, "seconds": 1, "text": "Tom sits down"})).unwrap()["requests"][0].clone();
        assert_eq!((&r["extends"], &r["seconds"], &r["last_frame"]), (&json!(last), &json!(1), &Value::Null));
        assert!(r["parts"].as_array().unwrap().iter().any(|p| p["id"] == "action" && p["text"] == "Tom sits down."));
        let v = call("version-add", &root, json!({"shot": "s1-b", "file": file, "made": made(), "inputs": r["inputs"], "people": "invented",
            "subjects": [], "extends": last, "job": format!("more-{i}")})).unwrap()["version"].clone();
        assert_eq!(v["segments"].as_array().unwrap().len() as u64, i);
        last = v["id"].as_str().unwrap().into();
        let mut story = reopen(&root)["story"].clone();
        story["scenes"][0]["shots"][1]["chosen"] = json!(last);
        story["scenes"][0]["shots"][1]["seconds"] = json!(total as f64 / 24.);
        let status = save(&root, &mut story);
        assert_eq!(status["s1-b"], json!({"state": "ready", "reasons": [], "too_short": false}));
        let cut = call("edit-list", &root, json!({})).unwrap();
        let clips: Vec<_> = cut["clips"].as_array().unwrap().iter().filter(|c| c["shot"] == "s1-b").collect();
        assert_eq!(clips.iter().map(|c| c["n"].as_u64().unwrap()).sum::<u64>(), total, "each repeated first frame is skipped");
        assert_eq!(clips[1]["src"], json!(0.041667));
    }
    assert_eq!(code(call("extend-request", &root, json!({"shot": "s1-a", "version": "s1-b-v1", "seconds": 1, "text": "x"}))), "no_version");
}

#[test]
fn real_people_need_answers() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    let ask = |story: &mut Value| {
        save(&root, story);
        call("shot-request", &root, json!({"shot": "s1-a"})).map(|r| r["requests"][0].clone())
    };
    story["bible"][0]["person"] = json!({"real": true, "subject": null});
    assert_eq!(code(ask(&mut story)), "person");
    story["bible"][0]["person"]["subject"] = json!("Mara Example");
    assert_eq!(ask(&mut story).unwrap()["people"], json!([{"subject": "Mara Example", "uses": ["likeness"], "speaks": true}]));
    let picture = story["bible"][0]["references"][0]["file"].clone();
    story["bible"][0]["references"][0]["people"] = Value::Null;
    assert_eq!(code(ask(&mut story)), "person");
    story["bible"][0]["references"][0]["people"] = json!("invented");
    story["scenes"][0]["shots"][0]["start"] = json!({"from": "file", "file": picture, "people": "real", "subjects": ["Sam Example"]});
    let people = ask(&mut story).unwrap()["people"].clone();
    assert_eq!(people[1], json!({"subject": "Sam Example", "uses": ["likeness", "face_change"], "speaks": false}));
    story["style"]["realistic"] = json!(true);
    let e = ask(&mut story).unwrap_err();
    assert!(e.code == "person" && e.message.contains("realistic"), "{e:?}");
}

#[test]
fn the_animatic_uses_only_settings_its_job_knows() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    lantern(&root);
    let file = t.path().join("a.mp4");
    clip(&file, 24, "24", &[]);
    add(&root, "s1-a", &file, "one").unwrap();
    let a = call("animatic-settings", &root, json!({})).unwrap();
    assert_eq!((&a["fps"], &a["size"], a["shots"].as_array().unwrap().len()), (&json!(24), &json!("1920x1080"), 3));
    let s = &a["shots"][0];
    assert!(s["image"].as_str().unwrap().ends_with("versions/s1-a-v1/first.png"));
    assert_eq!((&s["move"], &s["caption"], &a["shots"][1]["image"]), (&json!("push_in"), &json!("That was never lit."), &Value::Null));
    for key in s.as_object().unwrap().keys() {
        assert!(["id", "number", "scene", "title", "description", "image", "seconds", "caption", "move"].contains(&key.as_str()), "{key}");
    }
    assert_eq!(code(call("animatic-settings", &root, json!({"scenes": ["s9"]}))), "no_scene");
}

/// Runs only when LOGICCUT_MOVIE_MODEL names studio-ui/movie-model.js, which is not on this branch yet.
#[test]
fn the_edit_list_fits_movie_model() {
    let Some(model) = std::env::var_os("LOGICCUT_MOVIE_MODEL") else {
        println!("SKIPPED: set LOGICCUT_MOVIE_MODEL to the path of movie-model.js");
        return;
    };
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    story["rate"] = json!("24000/1001");
    save(&root, &mut story);
    let file = t.path().join("a.mp4");
    clip(&file, 30, "24", &[]);
    add(&root, "s1-a", &file, "one").unwrap();
    let cut = call("edit-list", &root, json!({})).unwrap();
    assert_eq!((&cut["clips"][0]["n"], &cut["gaps"][0]["at"], &cut["problems"][0]["shot"]), (&json!(29), &json!(29), &json!("s1-a")));
    let list = t.path().join("cut.json");
    fs::write(&list, cut.to_string()).unwrap();
    let script = r#"
      const m=require(process.argv[1]),cut=JSON.parse(require('fs').readFileSync(process.argv[2]));
      const d=m.fresh(cut.title,cut.width,cut.height,cut.rate),t=d.tracks[0].id;
      const seq=m.sequence(d),before=JSON.stringify(seq.data);
      seq.mutate('Add story',d=>{
        cut.clips.forEach((c,i)=>{const a={id:'a'+i,kind:c.kind,duration:1.25,path:c.path,audio:[]};d.assets.push(a);
          d.clips.push({...m.assetClip(d,a,t,c.at,c.src),n:c.n});});
        cut.gaps.forEach(g=>d.clips.push({...m.titleClip(d,t,g.at,g.label),n:g.n}));
        m.validate(d,true);});
      const at=seq.data.clips.map(c=>[c.at,c.n]);
      seq.undo?seq.undo():seq.history();
      console.log(JSON.stringify({at,undone:JSON.stringify(seq.data)===before}));"#;
    let out = std::process::Command::new("node").args(["-e", script]).arg(model).arg(&list).output().unwrap();
    let got: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(got, json!({"at": [[0, 29], [29, 48], [77, 48]], "undone": true}));
}

#[test]
fn json_lines_answer_every_line() {
    use std::{io::Write, process::{Command, Stdio}};
    let mut p = Command::new(env!("CARGO_BIN_EXE_media-generate")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    p.stdin.take().unwrap().write_all(b"{\"id\":1,\"action\":\"nope\",\"args\":{}}\nnot json\n\n{\"id\":3,\"action\":\"story-open\",\"args\":{\"folder\":\"C:/none/here\"}}\n").unwrap();
    let out = String::from_utf8(p.wait_with_output().unwrap().stdout).unwrap();
    let lines: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.iter().map(|l| l["error"]["code"].as_str().unwrap()).collect::<Vec<_>>(), ["unknown_action", "not_valid", "no_story"]);
}

/// The contract keeps sockets and keys out of this crate.
#[test]
fn nothing_here_opens_a_connection() {
    for f in fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap().flatten() {
        let s = fs::read_to_string(f.path()).unwrap();
        assert!(!s.contains("std::net") && !s.contains("TcpStream"), "{:?}", f.path());
    }
}

#[test]
fn a_job_id_does_not_make_two_files_the_same_version() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    lantern(&root);
    let (one, two) = (t.path().join("one.mp4"), t.path().join("two.mp4"));
    clip(&one, 24, "24", &[]);
    clip(&two, 30, "24", &[]);
    let id = |shot: &str, file: &Path| add(&root, shot, file, "job-1").unwrap()["id"].as_str().unwrap().to_owned();
    let got = [id("s1-a", &two), id("s1-a", &one), id("s1-b", &one), id("s1-a", &one), id("s1-a", &two)];
    assert_eq!(got, ["s1-a-v1", "s1-a-v2", "s1-b-v1", "s1-a-v2", "s1-a-v1"]);
}

#[test]
fn a_version_with_a_strange_path_is_missing_but_the_story_still_works() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    lantern(&root);
    let file = t.path().join("a.mp4");
    clip(&file, 24, "24", &[]);
    let sha = add(&root, "s1-a", &file, "one").unwrap()["sha256"].clone();
    let record = root.join("versions/s1-a-v1/version.json");
    let good: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    let local = file.to_str().unwrap().replace('\\', "/");
    let odd = [(json!("../../../a.mp4"), Value::Null), (json!(local), Value::Null), (json!("clip.mp4:x"), Value::Null), (json!(".."), Value::Null),
        (json!("clip.mp4/../../../../a.mp4"), Value::Null), (Value::Null, json!(local)), (Value::Null, json!("//127.0.0.1/none/a.mp4"))];
    for (name, path) in odd {
        let mut v = good.clone();
        (v["file"], v["path"], v["sha256"]) = (name.clone(), path.clone(), sha.clone());
        fs::write(&record, v.to_string()).unwrap();
        let now = reopen(&root);
        assert_eq!((&now["status"]["s1-a"]["state"], &now["versions"][0]["file"], &now["versions"][0]["path"]), (&json!("missing_file"), &Value::Null, &Value::Null), "{name} {path}");
        assert_eq!(call("edit-list", &root, json!({})).unwrap()["clips"], json!([]));
        save(&root, &mut now["story"].clone());
    }
    fs::write(&record, good.to_string()).unwrap();
    assert_eq!(reopen(&root)["status"]["s1-a"]["state"], "ready");
}

#[test]
fn a_picture_chosen_by_hand_brings_its_person_along() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("s");
    let mut story = lantern(&root);
    let used = |r: &Value, id: &str| r["references"].as_array().unwrap().iter().any(|p| p["id"] == id);
    let who = story["bible"].as_array().unwrap().iter().position(|b| b["id"] == "mara").unwrap();
    let picture = story["bible"][who]["references"][0]["id"].as_str().unwrap().to_owned();
    // A shot that does not list Mara.
    let shot = story["scenes"].as_array().unwrap().iter().enumerate().flat_map(|(i, s)| s["shots"].as_array().unwrap().iter().enumerate().map(move |(j, x)| (i, j, x.clone())))
        .find(|(_, _, x)| x["kind"] == "generated" && x["cast"].as_array().unwrap().iter().all(|c| c["character"] != "mara") && x["start"]["from"] != "previous");
    let (i, j, x) = shot.expect("a generated shot without Mara");
    let id = x["id"].as_str().unwrap().to_owned();
    assert!(!used(&request(&root, &id), &picture), "only a choice by hand brings it in");
    story["scenes"][i]["shots"][j]["use_references"] = json!([picture]);
    save(&root, &mut story);
    let r = request(&root, &id);
    assert!(used(&r, &picture) && r["inputs"]["mara"].is_string(), "{r}");
    assert_eq!(r["people"], json!([]));
    story["bible"][who]["description"] = json!("Other words");
    save(&root, &mut story);
    assert_eq!(request(&root, &id)["inputs"]["mara"], r["inputs"]["mara"], "her words are not in this shot");
    story["bible"][who]["person"] = json!({"real": true, "subject": "mara-example"});
    save(&root, &mut story);
    let now = request(&root, &id);
    assert_eq!(now["people"][0]["subject"], "mara-example");
    assert_ne!(now["inputs"]["mara"], r["inputs"]["mara"]);
}

#[test]
fn the_cut_names_the_cost_that_counts() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("a.mp4");
    clip(&file, 30, "24", &[]);
    // A bill below the estimate, a charge the person entered, and nothing known yet.
    for (n, (charged, entered, counted, want)) in [(Some("0.50"), None, "1.175", "1.175 USD"), (None, Some("2.40"), "2.40", "2.40 USD"), (None, None, "1.175", "1.175 USD (estimate)")].into_iter().enumerate() {
        let root = t.path().join(format!("s{n}"));
        lantern(&root);
        let mut made = made();
        made["cost"] = json!({"currency": "USD", "estimate": "1.175", "charged": charged, "entered": entered, "counted": counted, "note": ""});
        let args = json!({"shot": "s1-a", "file": file, "made": made, "inputs": request(&root, "s1-a")["inputs"], "people": "invented", "subjects": [], "job": "one"});
        call("version-add", &root, args).unwrap();
        let cut = call("edit-list", &root, json!({})).unwrap();
        assert_eq!(cut["record"][0]["cost"], want);
    }
}
