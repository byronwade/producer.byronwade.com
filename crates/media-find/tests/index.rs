//! Only what changed is read again, permissions hold, and nothing else is touched.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn files(r: &Value) -> Vec<String> {
    r["moments"].as_array().unwrap().iter().map(|m| Path::new(m["file"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned()).collect()
}
fn counts(r: &Value) -> [u64; 6] {
    ["found", "unchanged", "looked_at", "copied", "moved", "touched"].map(|k| r[k].as_u64().unwrap())
}

#[test]
fn only_changed_files_are_read_again() {
    let b = Bench::new();
    colored(&b.footage("a.mp4"), &["red", "blue"], 2.);
    colored(&b.footage("b.mp4"), &["green"], 2.);
    ffmpeg(&["-f", "lavfi", "-i", "color=blue:s=320x180", "-frames:v", "1"], &b.footage("c.png"));
    fs::write(b.footage("notes.txt"), "not footage").unwrap();
    let before = fs::read(b.footage("a.mp4")).unwrap();
    let go = || b.fake("find-index", json!({"paths": "footage"})).unwrap();
    assert_eq!(counts(&go()), [3, 0, 3, 0, 0, 0]);
    assert_eq!(counts(&go()), [3, 3, 0, 0, 0, 0]);
    let red = || b.fake("find-search", json!({"query": "red"})).unwrap();
    assert_eq!(files(&red()), ["a.mp4"]);

    // Only the date changed, then a copy, then a new name.
    fs::File::options().write(true).open(b.footage("b.mp4")).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    assert_eq!(counts(&go()), [3, 2, 0, 0, 0, 1]);
    fs::copy(b.footage("b.mp4"), b.footage("b2.mp4")).unwrap();
    assert_eq!(counts(&go()), [4, 3, 0, 1, 0, 0]);
    fs::rename(b.footage("a.mp4"), b.footage("z.mp4")).unwrap();
    let old = red();
    assert!(files(&old).is_empty() && old["notes"][0].as_str().unwrap().contains("changed or moved"), "{old}");
    assert_eq!(counts(&go()), [4, 3, 0, 0, 1, 0]);
    assert_eq!(files(&red()), ["z.mp4"]);

    // New contents under an old name.
    colored(&b.footage("b.mp4"), &["red"], 2.);
    assert_eq!(files(&red()), ["z.mp4"]);
    assert_eq!(counts(&go()), [4, 3, 1, 0, 0, 0]);
    assert_eq!(files(&red()).len(), 2);

    // Gone: hidden at once, and removed only when asked.
    fs::remove_file(b.footage("b.mp4")).unwrap();
    assert_eq!(files(&red()), ["z.mp4"]);
    assert_eq!(go()["clips"], 4);
    let r = b.fake("find-index", json!({"paths": "footage", "forget_missing": true})).unwrap();
    assert_eq!((&r["forgotten"], &r["clips"]), (&json!(1), &json!(3)));

    // Other settings or another model mean another look.
    assert_eq!(b.fake("find-index", json!({"paths": "footage", "every": 1})).unwrap()["looked_at"], 3);
    let other = b.fake_named("other", "find-search", json!({"query": "red"})).unwrap();
    assert!(files(&other).is_empty() && other["notes"][0].as_str().unwrap().contains("different picture model"), "{other}");
    assert_eq!(before, fs::read(b.footage("z.mp4")).unwrap());
}

#[test]
fn shot_lists_are_used_and_kept() {
    let b = Bench::new();
    let file = b.footage("a.mp4");
    colored(&file, &["red", "blue"], 2.);
    let list = b.dir.path().join("receipt.json");
    fs::write(&list, json!({"source": file, "shots": [{"start": 0., "end": 0.7}, {"start": 0.7, "end": 2.}, {"start": 2., "end": 4.}]}).to_string()).unwrap();
    b.fake("find-index", json!({"paths": "footage", "shots": [list]})).unwrap();
    let shots = |r: Value| r["moments"].as_array().unwrap().iter().map(|m| (m["shot"]["start"].as_f64().unwrap(), m["shot"]["end"].as_f64().unwrap())).collect::<Vec<_>>();
    let mut found = shots(b.fake("find-search", json!({"query": "red"})).unwrap());
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(found, [(0., 0.7), (0.7, 2.)]);
    assert_eq!(b.fake("find-index", json!({"paths": "footage"})).unwrap()["unchanged"], 1);
}

#[test]
fn refused_footage_is_never_suggested() {
    let b = Bench::new();
    fs::create_dir(b.footage("client")).unwrap();
    for (name, color) in [("mine.mp4", "red"), ("talk.mp4", "green"), ("client/secret.mp4", "0xe01010"), ("other.mp4", "0xc80a0a")] { colored(&b.footage(name), &[color], 4.) }
    fs::copy(b.footage("client/secret.mp4"), b.footage("copy.mp4")).unwrap();
    b.fake("find-index", json!({"paths": "footage"})).unwrap();
    b.rights(json!({"refuse": [b.footage("client")], "note": "Client has not signed"}));
    b.rights(json!({"allow": [b.footage("mine.mp4")], "note": "Shot by us"}));
    let line = json!([{"text": "It was painted red.", "start": 0., "end": 3.}]);
    let names = |config: Value| -> Vec<(String, String)> {
        let r = b.fake("find-suggest", config).unwrap();
        let mut n: Vec<_> = r["lines"][0]["suggestions"].as_array().unwrap().iter()
            .map(|s| (Path::new(s["file"].as_str().unwrap()).file_name().unwrap().to_str().unwrap().to_owned(), s["permission"].as_str().unwrap().to_owned())).collect();
        n.sort();
        n
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(names(json!({"lines": line, "per_line": 9})), [pair("mine.mp4", "allowed"), pair("other.mp4", "not confirmed")]);
    assert_eq!(names(json!({"lines": line, "only_allowed": true})), [pair("mine.mp4", "allowed")]);
    assert_eq!(names(json!({"lines": line, "exclude": [b.footage("mine.mp4")]})), [pair("other.mp4", "not confirmed")]);
    // Search still shows it, and says so.
    let r = b.fake("find-search", json!({"query": "red"})).unwrap();
    let refused = r["moments"].as_array().unwrap().iter().filter(|m| m["permission"] == "not allowed").count();
    assert_eq!((r["moments"].as_array().unwrap().len(), refused), (4, 2), "{r}");
    // A new file in a refused folder is refused too, and a renamed one stays refused.
    colored(&b.footage("client/new.mp4"), &["0xff2020"], 4.);
    b.rights(json!({"refuse": [b.footage("other.mp4")]}));
    fs::rename(b.footage("other.mp4"), b.footage("renamed.mp4")).unwrap();
    b.fake("find-index", json!({"paths": "footage"})).unwrap();
    assert_eq!(names(json!({"lines": line, "per_line": 9})), [pair("mine.mp4", "allowed")]);
}

#[test]
fn suggestions_fit_the_line_and_do_not_repeat() {
    let b = Bench::new();
    colored(&b.footage("reel.mp4"), &["red", "green", "0xd01010"], 5.);
    colored(&b.footage("talk.mp4"), &["red"], 5.);
    b.fake("find-index", json!({"paths": "footage"})).unwrap();
    let transcript = b.dir.path().join("talk.json");
    let line = |text: &str, start: f64, end: f64| json!({"text": text, "start": start, "end": end, "words": [0, 0]});
    fs::write(&transcript, json!({"source": b.footage("talk.mp4"), "words": [], "segments": [
        line("The barn was red.", 0., 3.), line("So yeah, let me know in the comments!", 3., 6.), line("In 2019 Maria saw the red barn in Lisbon.", 6., 9.), line("Red again.", 9., 12.)]}).to_string()).unwrap();
    let r = b.fake("find-suggest", json!({"transcript": transcript, "per_line": 1})).unwrap();
    let lines = r["lines"].as_array().unwrap();
    let first = |i: usize| &lines[i]["suggestions"][0];
    println!("{}", serde_json::to_string_pretty(&r).unwrap());
    assert!([0, 2].iter().all(|i| first(*i)["file"].as_str().unwrap().ends_with("reel.mp4")), "the talk itself is not its own supporting shot");
    let time = |i: usize| (first(i)["use"]["in"].as_f64().unwrap(), first(i)["use"]["out"].as_f64().unwrap());
    let shot = |t: (f64, f64)| if t.1 <= 5.001 { 0 } else if t.0 >= 9.999 { 2 } else { 9 };
    let mut shots = [shot(time(0)), shot(time(2))];
    shots.sort();
    assert_eq!(shots, [0, 2], "each red shot is used once");
    assert!((time(0).1 - time(0).0 - 3.).abs() < 0.01 && first(0)["covers_line"] == true);
    assert!(first(1).is_null() && first(3).is_null());
    let check = lines[2]["check"].as_str().unwrap();
    assert!(["2019", "Maria", "Lisbon"].iter().all(|w| check.contains(w)) && lines[0]["check"].is_null(), "{check}");
}

#[test]
fn problems_are_explained_and_nothing_is_overwritten() {
    let b = Bench::new();
    colored(&b.footage("good.mp4"), &["red"], 2.);
    fs::write(b.footage("broken.mp4"), vec![7u8; 9000]).unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1", "-c:a", "aac"], &b.footage("sound.mp4"));
    let r = b.fake("find-index", json!({"paths": "footage"})).unwrap();
    assert_eq!((r["looked_at"].as_u64(), r["failed"].as_array().unwrap().len()), (Some(1), 2), "{r}");

    let mine = b.dir.path().join("mine.db");
    fs::write(&mine, "somebody's own notes, long enough to look like a real file. ".repeat(9)).unwrap();
    let kept = fs::read(&mine).unwrap();
    let env = |c: Value, vars: &[(&str, &str)]| {
        let mut p = Command::new(env!("CARGO_BIN_EXE_media-find"));
        p.env_remove("PRODUCER_VISION_MODEL").env_remove("PRODUCER_ONNXRUNTIME").env_remove("PRODUCER_PYTHON").envs(vars.iter().copied());
        command(p, "find-search", &b.out(), &c)["error"].as_str().unwrap().to_owned()
    };
    assert!(env(json!({"index": mine, "query": "red"}), &[]).contains("not a visual search index"));
    assert_eq!(kept, fs::read(&mine).unwrap());
    assert!(env(json!({"index": b.index, "query": "red"}), &[]).contains("picture model, which is not installed"));
    // The files are there but nothing can run them.
    let model = b.dir.path().join("model");
    fs::create_dir(&model).unwrap();
    for f in ["vision_model_quantized.onnx", "text_model_quantized.onnx", "tokenizer.json"] { fs::write(model.join(f), "x").unwrap() }
    assert!(env(json!({"index": b.index, "query": "red", "model_folder": model}), &[]).contains("ONNX Runtime, which is not installed"));
    let fake = b.dir.path().join("onnxruntime.dll");
    fs::write(&fake, "x").unwrap();
    assert!(env(json!({"index": b.index, "query": "red", "model_folder": model}), &[("PRODUCER_ONNXRUNTIME", fake.to_str().unwrap())]).contains("could not be started"));
    assert!(env(json!({"index": b.dir.path().join("none"), "query": "red"}), &[]).contains("no visual search index here yet"));
    assert!(env(json!({"index": "//server/share/x", "query": "red"}), &[]).contains("Choose where"));
    assert!(env(json!({"index": b.index, "query": "  "}), &[]).contains("Describe what"));
    assert!(env(json!({"index": b.index, "query": "red", "limt": 3}), &[]).contains("no setting called \"limt\""));
}

#[test]
fn an_existing_progress_file_is_not_overwritten() {
    let b = Bench::new();
    colored(&b.footage("a.mp4"), &["red"], 1.);
    let out = b.dir.path().join("mine");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("progress.json"), "my own notes").unwrap();
    let open = |_: &Value| Ok(Box::new(Colors("colors")) as Box<dyn media_find::model::Model>);
    let _ = media_find::index::run(&out, &json!({"index": b.index, "paths": [b.footage("a.mp4")]}), &open);
    assert_eq!(fs::read_to_string(out.join("progress.json")).unwrap(), "my own notes");
}

#[test]
fn an_empty_file_is_not_turned_into_an_index() {
    let b = Bench::new();
    let mine = b.footage("take 4.mp4");
    fs::write(&mine, "").unwrap();
    let r = program("find-rights", &b.out(), &json!({"index": mine}));
    assert_eq!(fs::metadata(&mine).unwrap().len(), 0, "{r}");
}

#[cfg(windows)]
#[test]
fn one_file_with_a_broken_name_does_not_stop_the_rest() {
    use std::os::windows::ffi::OsStringExt;
    let b = Bench::new();
    colored(&b.footage("good.mp4"), &["red"], 1.);
    let mut name: Vec<u16> = "bad".encode_utf16().collect();
    name.push(0xD800);
    name.extend(".mp4".encode_utf16());
    fs::copy(b.footage("good.mp4"), b.dir.path().join("footage").join(std::ffi::OsString::from_wide(&name))).unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look(&b)));
    assert!(r.is_ok_and(|r| r["clips"].as_u64() >= Some(1)), "one odd name stopped the whole folder");
}

#[test]
fn a_percent_sign_in_a_name_reads_that_file() {
    let b = Bench::new();
    picture(&b.footage("take1.png"), "green");
    picture(&b.footage("blue.png"), "blue");
    fs::rename(b.footage("blue.png"), b.footage("take%d.png")).unwrap();
    let r = look(&b);
    let found = b.fake("find-search", json!({"query": "blue"})).unwrap();
    println!("{r}\n{found}");
    let green = b.fake("find-search", json!({"query": "green"})).unwrap();
    assert!(found["moments"].as_array().unwrap().len() == 1 && green["moments"].as_array().unwrap().len() == 1, "index {r}\nblue {found}\ngreen {green}");
}

#[test]
fn a_cut_off_video_does_not_promise_missing_footage() {
    let b = Bench::new();
    let whole = b.dir.path().join("whole.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=red:s=640x360:r=30:d=20,noise=alls=20:allf=t", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-movflags", "+faststart"], &whole);
    let bytes = fs::read(&whole).unwrap();
    fs::write(b.footage("cut off.mp4"), &bytes[..bytes.len() * 3 / 10]).unwrap();
    let r = look(&b);
    let found = b.fake("find-search", json!({"query": "red"})).unwrap();
    println!("{r}\n{found}");
    assert!(r["incomplete"][0]["reason"].as_str().unwrap().starts_with("Only 6 of 20 seconds"), "{r}");
    let end = found["moments"][0]["shot"]["end"].as_f64().unwrap_or(0.);
    assert!(end < 8. || !r["failed"].as_array().unwrap().is_empty(), "about 6 of 20 s are there, but the shot is said to end at {end}, exact {}", found["moments"][0]["shot"]["exact"]);
}

#[test]
fn jobs_that_start_together_share_one_new_index() {
    let b = Bench::new();
    let outs: Vec<_> = (0..6).map(|_| b.out()).collect();
    std::thread::scope(|s| for (i, out) in outs.iter().enumerate() {
        let index = &b.index;
        s.spawn(move || {
            let r = program("find-rights", out, &json!({"index": index, "refuse": [index.with_file_name(format!("{i}.mp4"))]}));
            assert_eq!(r["changed"], 1, "{r}");
        });
    });
    assert_eq!(b.rights(json!({}))["rules"].as_array().unwrap().len(), 6);
}
