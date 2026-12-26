//! The steps between engines, checked against a slower or independent way to get the same answer.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Instant};

fn read(v: &Value) -> Value {
    serde_json::from_slice(&fs::read(v.as_str().unwrap()).unwrap()).unwrap()
}

#[test]
fn a_timeline_becomes_a_project_and_its_words_follow_the_clips() {
    let b = Bench::new(&[]);
    let (one, two) = (b.file("one.mov", "x"), b.file("two.mov", "y"));
    // 20,000 words in each of two recordings, about two hours each, and 900 clips jumping between them.
    let words = |tag: &str| (0..20_000).map(|i| json!({"text": format!("{tag}{i}"), "start": i as f64 * 0.36, "end": i as f64 * 0.36 + 0.3})).collect::<Vec<_>>();
    let (a, z) = (words("a"), words("z"));
    let scripts = [b.file("one.json", &json!({"source": one, "language": "en", "words": a}).to_string()), b.file("two.json", &json!({"source": two, "language": "en", "words": z}).to_string())];
    let (mut clips, mut at) = (Vec::new(), 0u64);
    let (mut expect, fps) = (Vec::new(), 30000. / 1001.);
    for i in 0..900u64 {
        let (file, all) = if i % 2 == 0 { (&one, &a) } else { (&two, &z) };
        let frames = 60 + i % 97;
        let from = ((i * 7919) % 7000) as f64 + 0.013;
        let to = from + frames as f64 / fps;
        for track in ["V1", "A1"] {
            clips.push(json!({"track": track, "source": file, "in": from, "out": to, "at": at as f64 / fps, "at_frame": at, "frames": frames}));
        }
        // The slow way: look at every word.
        for w in all {
            let (s, e) = (w["start"].as_f64().unwrap(), w["end"].as_f64().unwrap());
            if (s + e) / 2. >= from && (s + e) / 2. < to {
                expect.push((w["text"].clone(), at as f64 / fps + s.max(from) - from));
            }
        }
        at += frames;
    }
    let ask = json!({"timeline": {"fps": [30000, 1001], "clips": clips}, "title": "T", "width": 1920, "height": 1080, "transcripts": scripts});
    let clock = Instant::now();
    let r = b.job("make-project", ask.clone());
    let took = clock.elapsed();
    let p = read(&r["project"]);
    let m = &p["movie"];
    assert_eq!((&m["rate"], &r["frames"], &r["recordings"]), (&json!("30000/1001"), &json!(at), &json!(2)));
    for c in m["clips"].as_array().unwrap() {
        assert_eq!(c["mute"], c["kind"] == "video", "sound must come from the sound clips only");
    }
    let got = read(&r["words_file"]);
    let got = got["words"].as_array().unwrap();
    assert_eq!(got.len(), expect.len());
    let worst = got.iter().zip(&expect).map(|(g, (t, s))| { assert_eq!(&g["text"], t); (g["start"].as_f64().unwrap() - s).abs() }).fold(0., f64::max);
    assert!(worst <= 0.0006, "{worst}");
    println!("900 cuts and 40,000 words in {} ms; {} words moved, worst {worst:.4} s off", took.as_millis(), got.len());

    let mut bad = ask.clone();
    bad["timeline"]["clips"][2]["at_frame"] = json!(3);
    assert!(b.job("make-project", bad)["error"].as_str().unwrap().contains("overlap"));
    let mut bad = ask;
    bad["timeline"]["clips"][0]["source"] = json!("C:/gone.mov");
    assert!(b.job("make-project", bad)["error"].as_str().unwrap().contains("not found"));
}

#[test]
fn a_multicam_timeline_uses_the_reference_words() {
    let b = Bench::new(&[]);
    let (cam, sound) = (b.file("cam.mov", "x"), b.file("clean.wav", "y"));
    let words = b.file("w.json", &json!({"source": "other.wav", "words": [{"text": "a", "start": 9.0, "end": 9.4}, {"text": "b", "start": 10.5, "end": 11.0}, {"text": "c", "start": 13.0, "end": 13.4}]}).to_string());
    let r = b.job("make-project", json!({"reference_words": words, "timeline": {"fps": [25, 1], "starts_at": 10.0, "clips": [
        {"track": "V1", "source": cam, "in": 4.0, "out": 6.0002, "at": 0, "at_frame": 0, "frames": 50, "speed": 1.0001},
        {"track": "A1", "source": sound, "in": 10.0, "out": 12.0, "at": 0, "at_frame": 0, "frames": 50}]}}));
    let w = read(&r["words_file"]);
    assert_eq!(w["words"], json!([{"text": "b", "start": 0.5, "end": 1.0}]));
    assert_eq!(read(&r["project"])["movie"]["clips"][0]["speed"], 1.0001);
}

#[test]
fn filler_words_are_only_suggested_until_a_person_picks_them() {
    let b = Bench::new(&[]);
    let s = json!([{"range": [1, 2], "text": "um", "confidence": "high", "start": 1}, {"range": [5, 6], "text": "like", "confidence": "check", "start": 4}]);
    let r = b.job("make-filler-list", json!({"suggestions": s}));
    assert_eq!((&r["approved"], &r["suggested"]), (&json!([]), &json!([{"range": [1, 2], "text": "um"}])));
    assert_eq!(r["offered"].as_array().unwrap().len(), 2);
    let all = b.job("make-filler-list", json!({"suggestions": s, "include": "all"}));
    assert_eq!((&all["approved"], all["suggested"].as_array().unwrap().len()), (&json!([]), 2));
    let none = b.job("make-filler-list", json!({"suggestions": s, "include": "none"}));
    assert_eq!((&none["approved"], &none["suggested"]), (&json!([]), &json!([])));
    assert!(b.job("make-filler-list", json!({"suggestions": s, "includes": "none"}))["error"].is_string());
}

#[test]
fn people_are_matched_to_cameras_only_by_a_person() {
    let b = Bench::new(&[]);
    let ask = |shows: Value| b.job("make-camera-list", json!({"cameras": ["C:/1.mov", "C:/2.mov", "C:/3.mov"], "speakers": [{"id": "A"}, {"id": "B"}], "shows": shows}));
    let r = ask(json!({"1": ["A"]}));
    assert_eq!((&r["cameras"][0]["speakers"], &r["cameras"][1]["wide"]), (&json!(["A"]), &json!(true)));
    assert!(r["warnings"][0].as_str().unwrap().contains("for B"));
    // The program keeps the cameras' own frame rate, and says so when they differ.
    let film = |name: &str, fps: &str| {
        let p = b.home.path().join(name);
        media_core::ff::ffmpeg(|c| { c.args(["-f", "lavfi", "-i", &format!("color=s=64x64:r={fps}:d=1")]).arg(&p); }).unwrap();
        p
    };
    let (pal, ntsc) = (film("pal.mp4", "25"), film("ntsc.mp4", "30000/1001"));
    let rates = |files: Value| b.job("make-camera-list", json!({"cameras": files, "speakers": [], "shows": {}}));
    let same = rates(json!([pal, pal]));
    assert_eq!((&same["fps"], &same["warnings"]), (&json!([25, 1]), &json!([])));
    let mixed = rates(json!([ntsc, pal]));
    assert_eq!(mixed["fps"], json!([30000, 1001]));
    assert!(mixed["warnings"][0].as_str().unwrap().contains("different frame rates"));
    assert!(ask(json!({"4": ["A"]}))["error"].as_str().unwrap().contains("no camera"));
    assert!(ask(json!({"1": ["Z"]}))["error"].as_str().unwrap().contains("Nobody"));
}

#[test]
fn suggestions_for_a_library_never_state_a_guess_as_a_fact() {
    let b = Bench::new(&[]);
    let clip = |id: u64, name: &str, kind: &str| json!({"id": id, "path": format!("C:/a/{name}"), "name": name, "kind": kind, "tags": []});
    let said = b.file("t.json", &json!({"source": "C:/a/3.mov", "words": [{"text": "The"}, {"text": "Oven,"}, {"text": "door"}]}).to_string());
    let r = b.job("make-library-changes", json!({
        "clips": [clip(1, "1.mov", "video"), clip(2, "2.wav", "audio"), clip(3, "3.mov", "video"), clip(4, "ovenless.mov", "video")], "total": 4,
        "slates": [{"file": "C:\\a\\1.mov", "found": "slate", "fields": {"scene": {"value": "12A"}, "take": {"value": "3", "guess": true}}}, {"file": "C:/a/3.mov", "found": "none"}],
        "groups": [{"kind": "exact", "suggested_original": null, "others": [{"id": 1, "path": "C:/a/1.mov"}, {"id": 3, "path": "C:/a/3.mov"}]}],
        "topics": {"Kitchen": ["oven door", "sink"]}, "transcripts": [said]}));
    let text = r["changes"].to_string();
    assert_eq!(r["labels"][0]["label"], "Scene 12A");
    assert!(!text.contains("take 3") && text.contains("Check slate"));
    let bin = |name: &str| r["changes"].as_array().unwrap().iter().find(|c| c["bin"] == name).map(|c| c["clips"].clone());
    assert_eq!(bin("Topics/Kitchen"), Some(json!([3])), "whole words only");
    assert_eq!(r["topics"], json!([{"clip": 3, "file": "C:/a/3.mov", "bin": "Kitchen", "because": "oven door"}]), "two clips can have one name");
    assert_eq!(bin("Types/Sound"), Some(json!([2])));
    assert_eq!(bin("Scenes/Scene 12A"), Some(json!([1])));
    assert!(b.job("make-library-changes", json!({"clips": [], "total": 9}))["error"].as_str().unwrap().contains("holds 9 clips"));
}

/// The library names no original, so every file of a group is treated the same.
#[test]
fn no_copy_is_singled_out_among_files_that_look_alike() {
    let b = Bench::new(&[]);
    let file = |id: u64| json!({"id": id, "path": format!("C:/a/{id}.mov"), "relation": "near", "identical_to": if id == 2 { json!(["C:/a/3.mov"]) } else { json!([]) }});
    let clips: Vec<Value> = (1..=5).map(|id| json!({"id": id, "path": format!("C:/a/{id}.mov"), "name": "x", "kind": "video", "tags": []})).collect();
    let r = b.job("make-library-changes", json!({"clips": clips, "total": 5, "groups": [
        {"kind": "near", "suggested_original": null, "others": [file(1), file(2), file(3)]}, {"kind": "exact", "suggested_original": null, "others": [file(4), file(5)]}]}));
    let tagged = |tag: &str| r["changes"].as_array().unwrap().iter().find(|c| c["tags"] == json!([tag])).map(|c| c["clips"].clone());
    assert_eq!((tagged("Looks alike"), tagged("Same file twice")), (Some(json!([1, 2, 3])), Some(json!([4, 5]))));
    assert_eq!(r["duplicates"], json!([{"kind": "near", "clips": [1, 2, 3], "files": ["C:/a/1.mov", "C:/a/2.mov", "C:/a/3.mov"]}, {"kind": "exact", "clips": [4, 5], "files": ["C:/a/4.mov", "C:/a/5.mov"]}]));
    assert!(!r.to_string().contains("null") && !r.to_string().contains("original"), "{r}");
}

#[test]
fn a_delivery_check_reports_what_failed_and_what_was_never_checked() {
    let b = Bench::new(&[]);
    let f = b.file("a.mp4", "12345");
    let file = |bytes: u64, loud: Value, matrix: &str| json!({"file": "a.mp4", "path": f, "bytes": bytes, "loudness_on_target": loud, "checked": {"video_codec": "h264", "color_primaries": "bt709", "color_transfer": "bt709", "color_matrix": matrix}});
    let good = b.job("make-delivery-check", json!({"files": [file(5, json!(true), "bt709")], "qc": [{"file": f, "flags": []}], "captions": {"flags": []}}));
    assert_eq!((&good["passed"], &good["problems"], &good["not_checked"]), (&json!(true), &json!(0), &json!(0)));
    let bad = b.job("make-delivery-check", json!({"files": [file(6, json!(false), "unknown")], "qc": [{"file": f, "flags": [{"type": "black", "start": 0, "end": 2}]}], "captions": {"flags": [1]}}));
    assert_eq!(bad["problems"], 5, "{bad:#}");
    let bare = b.job("make-delivery-check", json!({"files": [file(5, Value::Null, "bt709")]}));
    assert_eq!(bare["not_checked"], 3, "nothing unchecked may look like a pass");
}

#[test]
fn scenes_reach_the_scheduler_without_the_ones_marked_omitted() {
    let b = Bench::new(&[]);
    let r = b.job("make-schedule-scenes", json!({"scenes": [
        {"scene": "s1", "number": "1", "heading": "INT. HALL - DAY", "place": "HALL", "setting": "INT", "time": "DAY", "eighths": 5, "omitted": false, "line": 3, "items": [{"category": "cast", "name": "ANA"}, {"category": "props", "name": "Rope"}]},
        {"scene": "s2", "number": "2", "omitted": true, "items": []}]}));
    assert_eq!(r["scenes"], json!([{"id": "s1", "number": "1", "heading": "INT. HALL - DAY", "place": "HALL", "setting": "INT", "time": "DAY", "eighths": 5, "cast": ["ANA"]}]));
    assert_eq!(r["skipped_scenes"], json!(["2"]));
}

#[test]
fn a_storyboard_card_moves_only_when_the_shot_does() {
    let b = Bench::new(&[]);
    let shot = |m: &str| json!({"id": m, "description": "She opens the box with a small knife", "subject": ["ANA", "BEN"], "framing": "wide", "movement": m});
    let r = b.job("make-shot-cards", json!({"shots": [shot("static"), shot("push_in"), shot("tracking")]}));
    let moves: Vec<_> = r["shots"].as_array().unwrap().iter().map(|s| s["move"].as_str().unwrap()).collect();
    assert_eq!(moves, ["none", "push_in", "none"]);
    assert_eq!(r["shots"][0]["label"], "Shot 1, wide");
    assert_eq!((&r["shots"][0]["title"], &r["shots"][0]["seconds"]), (&json!("ANA, BEN"), &json!(3.2)));
}

#[test]
fn trimming_a_clip_at_the_review_trims_the_picture() {
    let b = Bench::new(&[]);
    let film = b.file("a.mov", "a");
    let clip = |out: f64| json!({"track": "V1", "source": film, "in": 0.0, "out": out, "at": 0.0, "at_frame": 0, "frames": 100, "duration": 4.0});
    let frames = |out: f64| {
        let v = b.job("make-project", json!({"timeline": {"fps": [25, 1], "clips": [clip(out)]}, "width": 640, "height": 360}));
        (v["frames"].as_u64(), v["error"].clone())
    };
    assert_eq!(frames(4.).0, Some(100), "control");
    assert_eq!(frames(2.), (Some(50), Value::Null));
    assert_eq!(frames(3.96).0, Some(99), "one frame counts");
    assert_eq!(frames(4.004).0, Some(100), "rounding does not");
    let mut moved = clip(4.);
    moved["at"] = json!(1.0);
    let v = b.job("make-project", json!({"timeline": {"fps": [25, 1], "clips": [moved]}, "width": 640, "height": 360}));
    assert!(v["error"].as_str().unwrap().contains("has two places"), "{v}");
}

/// What a person does to a sequence at the review: change the order, trim, remove. No hole is left behind.
#[test]
fn an_edited_sequence_plays_end_to_end_with_its_words() {
    let b = Bench::new(&[]);
    let film = b.file("a.mov", "a");
    let words: Vec<_> = (0..12).map(|s| json!({"text": format!("w{s}"), "start": s as f64 + 0.2, "end": s as f64 + 0.6})).collect();
    let script = b.file("t.json", &json!({"source": film, "language": "en", "words": words}).to_string());
    // Three moments of 2 seconds, at 0, 4 and 8 in the recording.
    let pair = |n: u64| ["V1", "A1"].map(|t| json!({"track": t, "link": n + 1, "source": film, "in": n as f64 * 4., "out": n as f64 * 4. + 2., "at": n as f64 * 2., "at_frame": n * 50, "frames": 50}));
    let lay = |clips: Vec<Value>, on: bool| {
        let v = b.job("make-project", json!({"timeline": {"fps": [25, 1], "clips": clips}, "width": 640, "height": 360, "transcripts": [script], "end_to_end": on}));
        assert!(v["error"].is_null(), "{v}");
        let p = read(&v["project"]);
        let at: Vec<_> = p["movie"]["clips"].as_array().unwrap().iter().map(|c| (c["src"].as_f64().unwrap(), c["at"].as_u64().unwrap(), c["n"].as_u64().unwrap())).collect();
        let said: Vec<_> = read(&v["words_file"])["words"].as_array().unwrap().iter().map(|w| (w["text"].as_str().unwrap().to_string(), w["start"].as_f64().unwrap())).collect();
        (at, said)
    };
    let all = |order: &[u64]| order.iter().flat_map(|n| pair(*n)).collect::<Vec<_>>();
    assert_eq!(lay(all(&[0, 1, 2]), true), lay(all(&[0, 1, 2]), false), "control: an untouched sequence stays as it was");
    let mut edited = all(&[2, 0]);
    edited[0]["out"] = json!(9.0);
    edited[1]["out"] = json!(9.0);
    let (at, said) = lay(edited, true);
    assert_eq!(at, [(8., 0, 25), (8., 0, 25), (0., 25, 50), (0., 25, 50)]);
    assert_eq!(said, [("w8".to_string(), 0.2), ("w0".into(), 1.2), ("w1".into(), 2.2)]);
    // A clip split in two keeps one link, and both parts play.
    let mut split = all(&[0, 0]);
    for c in &mut split[..2] { c["out"] = json!(1.0) }
    for c in &mut split[2..] { c["in"] = json!(1.0) }
    assert_eq!(lay(split, true).0, [(0., 0, 25), (0., 0, 25), (1., 25, 25), (1., 25, 25)]);
}

#[test]
fn cameras_with_unusual_rates_are_mentioned() {
    let b = Bench::new(&[]);
    let film = |name: &str, rate: &str| {
        let p = b.home.path().join(name);
        media_core::ff::ffmpeg(|f| { f.args(["-f", "lavfi", "-i", &format!("testsrc=s=64x36:r={rate}:d=1"), "-threads", "2"]).arg(&p); }).unwrap();
        p
    };
    let (web, slow, cam, pal) = (film("web.mp4", "15"), film("slow.mp4", "240"), film("cam.mp4", "30"), film("pal.mp4", "25"));
    let ask = |a: &Path, c: &Path| b.job("make-camera-list", json!({"cameras": [a, c], "shows": {}, "speakers": []}));
    assert!(ask(&pal, &cam)["warnings"].to_string().contains("different frame rates"), "control");
    for first in [&web, &slow] {
        let v = ask(first, &cam);
        assert!(v["warnings"].to_string().contains("different frame rates"), "{v}");
    }
    assert_eq!((&ask(&web, &cam)["fps"], &ask(&web, &web)["warnings"]), (&json!([15, 1]), &json!([])), "the program follows the first camera");
    let broken = b.file("broken.mp4", "x");
    assert!(ask(&broken, &cam)["warnings"].to_string().contains("frame rate of Camera 1 could not be read"));
}

/// Words with a pause of the seconds in brackets, and the pauses as the editor reports them.
fn talk(text: &str) -> (Value, Value) {
    let (mut words, mut silences, mut t) = (vec![], vec![], 0.5);
    for w in text.split_whitespace() {
        match w.strip_prefix('<').and_then(|w| w.strip_suffix('>')) {
            Some(s) => {
                let long: f64 = s.parse().unwrap();
                silences.push(json!({"start": t, "end": t + long, "cut": [t + 0.2, t + long - 0.3], "pause_kept": 0.5, "sentence_end": true, "safe": true, "listen": false, "sound_on_tracks": []}));
                t += long;
            }
            None => {
                words.push(json!({"text": w, "start": t, "end": t + 0.3}));
                t += 0.35;
            }
        }
    }
    (json!(words), json!(silences))
}

#[test]
fn pauses_that_mean_something_stay_and_the_others_are_shortened() {
    let b = Bench::new(&[]);
    let one = |text: &str| {
        let (words, silences) = talk(text);
        let p = b.job("make-filler-list", json!({"silences": silences, "words": words}))["pauses"].clone();
        let row = p["keep"].get(0).or(p["remove"].get(0)).unwrap().clone();
        assert_eq!(p["keep"].as_array().unwrap().len() + p["remove"].as_array().unwrap().len(), 1);
        assert_eq!(p["times"].as_array().unwrap().is_empty(), p["keep"][0].is_object());
        (p["keep"][0].is_object(), row["reason"].as_str().unwrap().to_string())
    };
    for (text, why) in [
        ("Would you do it again? <1.4> Yes, I would.", "question"),
        ("She said, \u{201c}who is there?\u{201d} <1.2> Nobody was.", "question"),
        ("I opened the box and guess what <1.1> it was empty.", "guess what"),
        ("We tested nine of them and the winner is <1.6> the cheap one.", "the winner is"),
        ("They looked for the ring all day. <1.3> Turns out the dog had it.", "turns out"),
        ("He came home late. <1.2> The parrot told her everything. [laughter]", "laugh"),
        ("There is one more thing\u{2026} <1.5> We are moving.", "left hanging"),
    ] {
        let (stays, reason) = one(text);
        assert!(stays && reason.contains(why), "{text}: {reason}");
    }
    // Controls: an ordinary break, a stumble, someone who thinks, and dead air.
    for (text, why) in [
        ("We drove north. <1.4> The road was wet.", "Nothing shows"),
        ("We drove <1.1> north on the old road.", "Nothing shows"),
        ("Would you do it again? <1.4> Um, I think so.", "sounds like thinking"),
        ("Is it on? <7> Yes, it is.", "very long"),
        ("I turned out the light. <1.2> We left the town.", "Nothing shows"),
    ] {
        let (stays, reason) = one(text);
        assert!(!stays && reason.contains(why), "{text}: {reason}");
    }
}

#[test]
fn pauses_marked_in_a_script_stay_and_missing_ones_are_named() {
    let b = Bench::new(&[]);
    let (words, silences) = talk("We drove north all night. <1.4> The road was wet. <5> My brother was gone. <1.2> I never saw the boat again.");
    let ask = |script: Value| b.job("make-filler-list", json!({"silences": silences, "words": words, "script": script}))["pauses"].clone();
    let kept = |p: &Value| p["keep"].as_array().unwrap().iter().map(|k| k["after"].as_str().unwrap().split(' ').next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(kept(&ask(Value::Null)), Vec::<String>::new(), "control");
    let play = b.file("a.fountain", "INT. CAR - NIGHT\n\nJO\nWe drove north all night. The road was wet.\n(a long beat)\nMy brother was gone.\n\nBeat.\n\nJO\nI never saw the boat again.\n(pause)\nThe end came quickly.");
    let p = ask(json!(play));
    assert_eq!(kept(&p), ["My", "I"], "{p:#}");
    assert!(p["notes"][0].as_str().unwrap().contains("The end came quickly") && p["notes"].as_array().unwrap().len() == 2 && p["notes"][1].as_str().unwrap().contains("take out any that were meant"), "{}", p["notes"]);
    // Final Draft, and brackets in plain text. "He could not beat them" is no mark.
    let draft = b.file("a.fdx", "<?xml version=\"1.0\"?><FinalDraft><Content><Paragraph Type=\"Dialogue\"><Text>The road was wet.</Text></Paragraph>\n<Paragraph Type=\"Parenthetical\"><Text>(beat)</Text></Paragraph>\n<Paragraph Type=\"Dialogue\"><Text>My brother was gone.</Text></Paragraph></Content></FinalDraft>");
    assert_eq!(kept(&ask(json!(draft))), ["My"]);
    let plain = b.file("a.txt", "We drove north all night. [pause] The road was wet. He could not beat them (they beat everyone they ever met). My brother was gone.");
    assert_eq!(kept(&ask(json!(plain))), ["The"]);
    let scan = b.file("a.pdf", "%PDF-1.7 (beat)");
    assert!(ask(json!(scan))["notes"][0].as_str().unwrap().contains("cannot be read as text"));
}

/// Only a cut the editor calls safe is suggested. What it cannot tell stays, and says why.
#[test]
fn a_pause_that_may_hold_sound_is_never_suggested() {
    let b = Bench::new(&[]);
    let (words, mut silences) = talk("We drove north. <1.4> The road was wet. <1.4> Was it far? <1.4> It was. <1.4> We slept. <1.4> The end.");
    silences[1].as_object_mut().unwrap().extend(json!({"safe": false, "listen": true, "sound_on_tracks": [1, 2]}).as_object().unwrap().clone());
    silences[2].as_object_mut().unwrap().extend(json!({"safe": false, "listen": true, "sound_on_tracks": [1]}).as_object().unwrap().clone());
    // An older or damaged result that does not say.
    silences[3].as_object_mut().unwrap().remove("safe");
    let p = b.job("make-filler-list", json!({"silences": silences, "words": words}))["pauses"].clone();
    assert_eq!(p["times"], json!([silences[0]["cut"], silences[4]["cut"]]), "{p:#}");
    assert_eq!((p["seconds_saved"].as_f64(), p["seconds_kept"].as_f64()), (Some(1.8), Some(2.7)));
    let why: Vec<&str> = p["listen"].as_array().unwrap().iter().map(|r| r["reason"].as_str().unwrap()).collect();
    assert_eq!(why, ["There may be sound here on sound tracks 2, 3, such as a guest.", "There may be sound here on sound track 2, such as a guest. It follows a question.", "It may hold more than an empty room."]);
    assert!(p["listen"][0]["before"].as_str().unwrap().ends_with("wet.") && p["notes"].to_string().contains("Listen to each one"));
}

/// One mark is one pause. Words that come up again before other pauses do not keep those too.
#[test]
fn a_mark_keeps_the_pause_that_fits_it_best() {
    let b = Bench::new(&[]);
    let kept = |said: &str, script: &str| {
        let (words, silences) = talk(said);
        let p = b.job("make-filler-list", json!({"silences": silences, "words": words, "script": b.file("s.txt", script)}))["pauses"].clone();
        let firsts: Vec<String> = p["keep"].as_array().unwrap().iter().map(|k| k["after"].as_str().unwrap().split(' ').next().unwrap().into()).collect();
        (firsts, p)
    };
    let table = "We put it on the table. <1.5> He sat it on the table. <1.5> She left it on the table. <1.5> The end.";
    let (firsts, p) = kept(table, "We put it on the table. (beat)\nHe sat it on the table.");
    assert_eq!(firsts, ["He"], "{p:#}");
    assert!(p["remove"][0]["reason"].as_str().unwrap().contains("another place fits it better"), "{p:#}");
    assert_eq!(kept(table, "She left it on the table. (beat)\nThat was all.").0, ["The"]);
    let doors = "I went to the old house. <1.4> Nobody came to the old house. <1.4> Then we sold the old house. <1.4> It rained.";
    assert_eq!(kept(doors, "Nobody came to the old house.\n[pause]\nThen we sold the old house. It rained.").0, ["Then"]);
    // Two marks are two pauses.
    assert_eq!(kept(table, "We put it on the table. (beat)\nHe sat it on the table. (beat)\nShe left it on the table.").0, ["He", "She"]);
    // Nothing tells these two apart, so both stay and the notes say so.
    let (firsts, p) = kept("Give me the key. <1.5> No. <3> Give me the key. <1.5> No.", "Give me the key. (beat)\nNo.");
    assert_eq!(firsts, ["No.", "No."], "{p:#}");
    assert!(p["notes"].to_string().contains("2 places equally well"), "{}", p["notes"]);
}
