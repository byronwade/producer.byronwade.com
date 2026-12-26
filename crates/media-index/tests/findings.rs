//! Each test stands for a way the index once misled someone.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs};

const ROSA: &str = "I never told anybody that my brother took the money from the church fund.";

fn draft(s: &Show, config: Value) -> (Value, String) {
    let (v, out) = s.try_run("stringout", config).unwrap();
    (v, out.join("receipt.json").to_string_lossy().into_owned())
}

fn approve(s: &Show, file: &str, decision: Value) -> Result<(Value, Value), String> {
    let (v, out) = s.try_run("stringout-approve", json!({"draft": file, "reviewed": true, "decisions": [decision]}))?;
    Ok((v, serde_json::from_slice(&fs::read(out.join("timeline.json")).unwrap()).unwrap()))
}

/// One recording with only a transcript.
fn told(lines: &[(f64, &str)]) -> Show {
    let s = Show::new();
    let t = s.write("t.json", &transcript(&s.text("m/x.mp4"), lines));
    s.update(&[("transcript", &t)]);
    s
}

/// Rosa's sentence, with some words of the interviewer over it after its eighth word.
fn interrupted(over: &[&str], named: bool) -> Show {
    let s = Show::new();
    let a = s.text("m/rosa.mp4");
    let mut t = transcript(&a, &[(10., ROSA)]);
    let words = t["words"].as_array_mut().unwrap();
    let mut at = 12.85;
    for (i, w) in over.iter().enumerate() {
        words.insert(8 + i, json!({"text": w, "start": at, "end": at + 0.2, "confidence": 0.9}));
        at += 0.25;
    }
    // Her next word waits until the other has finished.
    let gap = (at - 13.2f64).max(0.);
    for w in words.iter_mut().skip(8 + over.len()) {
        for k in ["start", "end"] { w[k] = json!(w[k].as_f64().unwrap() + gap) }
    }
    t["segments"] = json!([]);
    let mut turns = vec![("A", 9.9, 20., 0.05)];
    if named { turns.push(("B", 12.84, at - 0.03, 0.05)) }
    let sp = speakers(&a, 1, &[("A", Some("Rosa")), ("B", Some("Interviewer"))], &turns, &t["words"]);
    let (t, sp) = (s.write("t.json", &t), s.write("s.json", &sp));
    s.update(&[("transcript", &t), ("speakers", &sp)]);
    s
}

fn said(v: &Value) -> String {
    v["doubts"].to_string()
}

#[test]
fn a_shortened_range_says_only_what_its_clip_plays() {
    let s = told(&[(3., "I did not take the farm money in June 1999 and I am sorry.")]);
    let (_, file) = draft(&s, json!({"words": "farm sorry", "match": "any"}));
    let (v, t) = approve(&s, &file, json!({"range": "r1", "keep": true, "in": 4.15, "out": 5.75})).unwrap();
    let kept = &v["kept"][0];
    assert_eq!((&kept["id"], &kept["text"]), (&json!("r1"), &json!("take the farm money")));
    for c in t["clips"].as_array().unwrap() { assert_eq!(c["about"], "take the farm money") }
    let words: Vec<_> = kept["matched"].as_array().unwrap().iter().map(|m| m["word"].clone()).collect();
    assert_eq!(words, ["farm"]);
    assert!(!kept.to_string().contains("\"June 1999\""), "{kept}");
    assert!(v["warnings"].to_string().contains("shortened"), "{}", v["warnings"]);
    assert!(said(kept).contains("starts in the middle of a sentence") && said(kept).contains("ends in the middle of a sentence"), "{kept}");
    // The silence before the first word is not a quote.
    assert!(approve(&s, &file, json!({"range": "r1", "keep": true, "out": 2.9})).unwrap_err().contains("no whole word"));
    // Cutting silence alone changes nothing that is said.
    let (v, _) = approve(&s, &file, json!({"range": "r1", "keep": true, "in": 2.9})).unwrap();
    assert_eq!((&v["kept"][0]["text"], &v["warnings"]), (&json!("I did not take the farm money in June 1999 and I am sorry."), &json!([])));
}

#[test]
fn a_pause_or_a_long_sentence_does_not_cut_a_quote() {
    let s = told(&[(10., "It is completely false to say that"), (16., "I stole the money from the church."), (30., "That is all."), (33., "Next question please.")]);
    let (v, _) = draft(&s, json!({"words": "stole money"}));
    assert_eq!(v["ranges"][0]["text"], "It is completely false to say that I stole the money from the church.");
    assert!(!said(&v["ranges"][0]).contains("middle of a sentence"));
    let long = format!("I would never say {} and burned the barn.", "and then we went to town again".repeat(12).replace("again", "again "));
    let long = long.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = told(&[(10., &long), (60., "Good. Fine. Okay.")]);
    let (v, _) = draft(&s, json!({"words": "burned barn"}));
    assert_eq!(v["ranges"][0]["text"], long);
}

#[test]
fn a_quote_that_is_still_cut_says_so_and_can_be_made_whole() {
    let over = ["Hold", "on,", "say", "that", "again", "for", "me."];
    let s = interrupted(&over, true);
    let (v, file) = draft(&s, json!({"words": "money", "speaker": "Rosa"}));
    let r = &v["ranges"][0];
    assert_eq!(r["text"], "the money from the church fund.");
    assert!(said(r).contains("starts in the middle of a sentence"), "{r}");
    // Her own words are shown, not only the interruption.
    assert_eq!(r["before"]["text"], "Hold on, say that again for me.");
    assert_eq!(r["same_speaker_before"]["text"], "I never told anybody that my brother took");
    assert_eq!(r["widest"]["in"], 10.);
    let (v, t) = approve(&s, &file, json!({"range": "r1", "keep": true, "in": 10.})).unwrap();
    let kept = &v["kept"][0];
    assert_eq!(kept["text"], ROSA);
    assert!(!said(kept).contains("middle of a sentence") && said(kept).contains("Someone else is heard"), "{kept}");
    // The clip also plays the interviewer, and says so.
    assert_eq!(t["clips"][0]["about"], "I never told anybody that my brother took [Hold on, say that again for me.] the money from the church fund.");
    assert!(approve(&s, &file, json!({"range": "r1", "keep": true, "in": 9.})).unwrap_err().contains("can start at 10"));
    // Search says it as well.
    assert!(said(&s.search(json!({"words": "church"}))["hits"][0]).contains("starts in the middle of a sentence"));
    // With no full stops at all, nobody can know.
    let s = told(&LOOSE[1..2]);
    assert!(said(&s.search(json!({"words": "farming"}))["hits"][0]).contains("no full stops"));
    assert!(said(&draft(&s, json!({"words": "farming"})).0["ranges"][0]).contains("no full stops"));
}

#[test]
fn a_short_interjection_does_not_hide_a_sentence() {
    let s = interrupted(&["Mm-hm."], true);
    for q in ["\"brother took the money\"", "never money"] {
        let v = s.search(json!({"words": q, "speaker": "Rosa"}));
        assert_eq!(texts(&v), [ROSA], "{q}");
        assert_eq!(v["hits"][0]["also_heard"], "Mm-hm.");
    }
    let (v, _) = draft(&s, json!({"words": "money"}));
    assert_eq!((&v["ranges"][0]["text"], &v["ranges"][0]["heard"]), (&json!(ROSA), &json!("I never told anybody that my brother took [Mm-hm.] the money from the church fund.")));
    assert!(said(&v["ranges"][0]).contains("Someone else is heard"));
    assert_eq!(texts(&s.search(json!({"speaker": "Interviewer", "kinds": "line"}))), ["Mm-hm."]);
    // A phrase still crosses where the interruption is too long to join over, with the right words and times.
    let s = interrupted(&["Right,", "yes,", "I", "see", "that."], true);
    let v = s.search(json!({"words": "\"brother took the money\""}));
    let m = v["hits"][0]["matched"].as_array().unwrap();
    assert_eq!(m.iter().map(|m| m["word"].as_str().unwrap()).collect::<Vec<_>>(), ["brother", "took", "the", "money"]);
    assert_eq!(m[2]["next_line"], s.search(json!({"words": "church"}))["hits"][0]["id"]);
}

#[test]
fn a_word_nobody_is_known_to_say_is_never_dropped_from_a_quote() {
    let s = interrupted(&["not"], false);
    let v = s.search(json!({"words": "church"}));
    // Her turn covers the word, so this holds. Now cut the turn around it.
    assert!(v["hits"][0]["text"].as_str().unwrap().contains("took not the"));
    let s = Show::new();
    let a = s.text("m/x.mp4");
    let t = transcript(&a, &[(10., "I did never ever ever ever take the money.")]);
    // Nobody has the four words in the middle.
    let sp = speakers(&a, 1, &[("A", Some("Rosa"))], &[("A", 9.9, 10.71, 0.), ("A", 12.39, 14., 0.)], &t["words"]);
    let (t, sp) = (s.write("t.json", &t), s.write("s.json", &sp));
    s.update(&[("transcript", &t), ("speakers", &sp)]);
    let v = s.search(json!({"words": "money", "speaker": "Rosa"}));
    assert_eq!(texts(&v), ["I did never ever ever ever take the money."]);
    assert!(said(&v["hits"][0]).contains("Check who is speaking"));
}

#[test]
fn matches_with_no_known_speaker_are_counted() {
    let s = Show::new();
    let (a, b) = (s.text("m/rosa.mp4"), s.text("m/ben.mp4"));
    let ta = transcript(&a, &[(10., "We sold the orchard in spring.")]);
    let files = [("transcript", s.write("a.json", &ta)), ("transcript", s.write("b.json", &transcript(&b, &[(10., "My name is Rosa and we sold the orchard."), (20., "It was cold.")]))),
        ("speakers", s.write("as.json", &speakers(&a, 1, &[("A", Some("Rosa"))], &[("A", 9., 20., 0.)], &ta["words"])))];
    s.update(&files.iter().map(|f| (f.0, f.1.as_str())).collect::<Vec<_>>());
    let ask = json!({"words": "orchard", "speaker": "Rosa"});
    for preset in ["index-search", "stringout"] {
        let v = s.run(preset, ask.clone());
        assert_eq!(v["no_speaker_matches"], 1, "{preset}");
        assert!(v["warnings"].to_string().contains("1 matching line in 1 recording has no known speaker"), "{}", v["warnings"]);
    }
    assert_eq!(s.run("index-context", ask)["left_out"]["no_known_speaker"], 1);
    assert_eq!(s.search(json!({"words": "orchard", "speaker": "Rosa", "recording": a}))["warnings"], json!([]));
}

fn context(s: &Show, config: Value) -> (Value, String) {
    let (v, out) = s.try_run("index-context", config).unwrap();
    (v, fs::read_to_string(out.join("context.json")).unwrap())
}

#[test]
fn short_paths_do_not_reach_a_pack() {
    let s = Show::new();
    let a = s.text("Hidden Client/a.mp4");
    let mut m = movie(&a, &a);
    m["title"] = json!("Hidden/Cut.lcs");
    m["tracks"][0]["name"] = json!("HiddenTrack/raw");
    m["clips"][1]["text"] = json!("Users/hidden-smith");
    m["markers"] = ["Hidden-case/rosa.mov", "swap with HiddenX/day1.mp4", "hidden-smith/Desktop", "D:hidden rushes", "Hidden Client / day one", "and/or"].iter().enumerate()
        .map(|(i, n)| json!({"id": format!("k{i}"), "name": n, "note": "", "at": i})).collect();
    let mut lib = library(&s.text("home"), &[(1, &a, None)]);
    lib["clips"][0]["tags"] = json!(["HiddenX/raw"]);
    let files = [("transcript", s.write("a.json", &transcript(&a, &[(3., "It is in Hidden/Smith okay."), (12., "Open hidden/plan.txt and wait."), (30., "He works 24/7 and she does and/or not.")]))), ("edit", s.write("e.json", &m)), ("library", s.write("l.json", &lib))];
    s.update(&files.iter().map(|f| (f.0, f.1.as_str())).collect::<Vec<_>>());
    let (v, p) = context(&s, json!({"kinds": ["marker", "clip", "edit", "line", "asset", "source"], "limit_bytes": 200_000}));
    assert!(!p.to_lowercase().contains("hidden"), "{p}");
    assert!(v["left_out"]["looks_like_a_file_path"].as_u64().unwrap() >= 11, "{v}");
    // A line that is used on the track with the bad name is there without that name.
    assert!(p.contains("He works 24/7") && !p.contains("HiddenTrack"));
    let line = json!({"words": "works", "kinds": "line"});
    s.write("e.json", &{ let mut m = m.clone(); m["clips"][0]["n"] = json!(1000); m });
    s.run("index-update", json!({"thorough": true}));
    assert_eq!(s.search(line.clone())["hits"][0]["in_edit"][0]["tracks"], json!(["HiddenTrack/raw"]));
    let (v, q) = context(&s, line);
    assert_eq!((v["items"].as_u64(), q.contains("\"tracks\":[]")), (Some(1), true), "{q}");
    // What only has a stroke in it still gets through.
    assert!(p.contains("24/7") && p.contains("\"text\":\"and/or\""), "{p}");
}

#[test]
fn a_pack_says_nothing_about_what_private_notes_hold() {
    let (s, _) = built();
    let ask = |w: &str| { let (v, p) = context(&s, json!({"words": w})); (v.to_string().replace(w, ""), p.replace(w, "")) };
    // One is in a private note, and the other, just as long, is nowhere.
    assert_eq!(s.search(json!({"words": "libnote"}))["private_matches"], 2);
    let (a, b) = (ask("libnote"), ask("zzbnote"));
    assert_eq!(a, b);
    assert!(a.1.contains("rivate notes are never included"));
}

/// What a person can see of the speech, without the IDs.
fn speech(s: &Show, index: &str) -> Vec<String> {
    s.search(json!({"index": s.text(index), "kinds": "line"}))["hits"].as_array().unwrap().iter()
        .map(|h| format!("{} {} {} {} {}", h["text"], h["start"], h["end"], h["speaker"]["name"], h["doubts"])).collect()
}

#[test]
fn taking_a_document_out_leaves_what_the_others_say() {
    // Speech with full stops and speech without, and two words that start together.
    let mut plain = transcript("x", &[(5., "The secret farm story."), (9., "He never said that.")]);
    plain["words"][5]["start"] = plain["words"][4]["start"].clone();
    for (n, t) in [plain, transcript("x", LOOSE)].into_iter().enumerate() {
        let s = Show::new();
        let a = s.text("m/x.mp4");
        let mut t = t;
        t["source"] = json!(a);
        let files = [("transcript", s.write("t.json", &t)), ("speakers", s.write("s.json", &speakers(&a, 1, &[("A", Some("Rosa"))], &[("A", 4., 11., 0.)], &t["words"])))];
        let give = |index: &str, which: &[usize]| s.run("index-update", json!({"index": s.text(index), "inputs": which.iter().map(|i| json!({"kind": files[*i].0, "file": files[*i].1})).collect::<Vec<_>>()}));
        let id = |v: &Value, kind: &str| v["documents"].as_array().unwrap().iter().find(|d| d["kind"] == kind).unwrap()["id"].clone();
        for (gone, left) in [("transcript", 1), ("speakers", 0)] {
            for order in [[0, 1], [1, 0]] {
                let name = format!("{n}-{gone}-{}.lcindex", order[0]);
                give(&name, &order[..1]);
                let v = give(&name, &order[1..]);
                s.run("index-update", json!({"index": s.text(&name), "inputs": [], "remove": [id(&v, gone)]}));
                let fresh = format!("fresh-{name}");
                give(&fresh, &[left]);
                assert!(!speech(&s, &fresh).is_empty());
                assert_eq!(speech(&s, &name), speech(&s, &fresh), "{name}");
                // The last one takes the words with it, and nothing is left to find.
                let v = s.run("index-update", json!({"index": s.text(&name), "inputs": []}));
                let v = s.run("index-update", json!({"index": s.text(&name), "inputs": [], "remove": [id(&v, files[left].0)]}));
                assert_eq!((&v["counts"], &v["documents"]), (&json!({}), &json!([])));
            }
        }
    }
}

/// Two cameras with sound over the same 10 s, and speech and one shot in each.
fn cameras(change: impl Fn(&mut Value)) -> Show {
    let s = Show::new();
    let (a, b) = (s.text("m/a.mp4"), s.text("m/b.mp4"));
    let mut m = movie(&a, &b);
    let clip = |id: &str, track: &str, asset: &str| json!({"id": id, "kind": "video", "track": track, "asset": asset, "at": 0, "n": 250, "src": 0., "speed": 1., "reverse": false, "text": null});
    m["tracks"] = json!([{"id": "V1", "name": "V1", "role": "picture"}, {"id": "V2", "name": "V2", "role": "picture"}]);
    m["clips"] = json!([clip("c1", "V1", "m1"), clip("c2", "V2", "m2")]);
    m["markers"] = json!([]);
    change(&mut m);
    let shots = |src: &str| json!({"preset": "shots", "source": src, "duration": 120., "boundaries": [], "shots": [{"start": 0., "end": 120.}]});
    let files = [("transcript", s.write("a.json", &transcript(&a, &[(3., "Rosa farm here.")]))), ("transcript", s.write("b.json", &transcript(&b, &[(3., "Ben farm here.")]))),
        ("shots", s.write("sa.json", &shots(&a))), ("shots", s.write("sb.json", &shots(&b))), ("edit", s.write("e.json", &m))];
    s.update(&files.iter().map(|f| (f.0, f.1.as_str())).collect::<Vec<_>>());
    s
}

/// Lines that are heard, and the seconds of the edit where each camera is seen.
fn used(s: &Show) -> (Vec<String>, Vec<(String, f64, f64)>) {
    let v = s.search(json!({"used": true, "kinds": ["line", "shot"]}));
    let unused = s.search(json!({"used": false, "kinds": ["line", "shot"]}));
    assert_eq!(v["total"].as_u64().unwrap() + unused["total"].as_u64().unwrap(), 4);
    let hits = v["hits"].as_array().unwrap();
    (hits.iter().filter(|h| h["kind"] == "line").map(|h| h["text"].as_str().unwrap().to_string()).collect(),
        hits.iter().filter(|h| h["kind"] == "shot").flat_map(|h| h["in_edit"].as_array().unwrap().iter().map(|p| (h["recording"]["name"].as_str().unwrap().to_string(), p["at"].as_f64().unwrap(), p["end"].as_f64().unwrap()))).collect())
}

#[test]
fn only_what_the_edit_plays_counts_as_used() {
    let all = |f: f64, t: f64| vec![("a.mp4".to_string(), 0., 10.), ("b.mp4".to_string(), f, t)];
    let both = vec!["Rosa farm here.".to_string(), "Ben farm here.".to_string()];
    assert_eq!(used(&cameras(|_| ())), (both.clone(), all(0., 10.)));
    // Solo is about sound only.
    assert_eq!(used(&cameras(|m| m["tracks"][0]["solo"] = json!(true))), (both[..1].to_vec(), all(0., 10.)));
    for silent in [|m: &mut Value| { m["clips"][1]["gain"] = json!(-30); m["tracks"][1]["gain"] = json!(-20); m["master"] = json!(-12) }, |m: &mut Value| m["clips"][1]["gain"] = json!(-60), |m: &mut Value| m["tracks"][1]["gain"] = json!(-60)] {
        assert_eq!(used(&cameras(silent)), (both[..1].to_vec(), all(0., 10.)));
    }
    // Sound that is brought up later is heard.
    assert_eq!(used(&cameras(|m| { m["clips"][1]["gain"] = json!(-60); m["clips"][1]["keys"] = json!({"gain": [{"frame": 0, "value": -60}, {"frame": 50, "value": 0}]}) })).0, both);
    // One camera at a time, and the sound of the master.
    let s = cameras(|m| m["angles"] = json!({"tracks": ["V1", "V2"], "master": "V1", "cuts": [{"at": 0, "track": "V1"}]}));
    assert_eq!(used(&s), (both[..1].to_vec(), all(0., 10.)[..1].to_vec()));
    let s = cameras(|m| m["angles"] = json!({"tracks": ["V1", "V2"], "master": "V2", "cuts": [{"at": 0, "track": "V1"}, {"at": 100, "track": "V2"}, {"at": 150, "track": "V1"}]}));
    assert_eq!(used(&s), (both[1..].to_vec(), vec![("a.mp4".into(), 0., 4.), ("a.mp4".into(), 6., 10.), ("b.mp4".into(), 4., 6.)]));
    // A camera clip in parts is still one clip.
    let shot = s.search(json!({"kinds": "shot", "recording": "a.mp4"}))["hits"][0]["id"].clone();
    let v = s.run("index-related", json!({"id": shot}));
    assert_eq!(v["related"].as_array().unwrap().iter().find(|r| r["what"] == "clips").unwrap()["total"], 1);
    // No master: every camera is heard. A reversed clip shows its end first.
    let s = cameras(|m| { m["angles"] = json!({"tracks": ["V1", "V2"], "master": null, "cuts": [{"at": 0, "track": "V2"}, {"at": 50, "track": "V1"}]}); m["clips"][1]["reverse"] = json!(true); m["clips"][1]["speed"] = json!(2.) });
    let shot = json!({"preset": "shots", "source": s.text("m/b.mp4"), "duration": 120., "boundaries": [], "shots": [{"start": 0., "end": 16.}, {"start": 16., "end": 18.}, {"start": 18., "end": 120.}]});
    s.write("sb.json", &shot);
    s.run("index-update", json!({"thorough": true}));
    // The first 2 s of the edit play 20 to 16 s of the camera.
    let v = s.search(json!({"used": true, "kinds": "shot", "recording": "b.mp4"}));
    let at: Vec<_> = v["hits"].as_array().unwrap().iter().map(|h| (h["start"].as_f64().unwrap(), h["in_edit"][0]["at"].as_f64().unwrap(), h["in_edit"][0]["end"].as_f64().unwrap())).collect();
    assert_eq!(at, [(16., 1., 2.), (18., 0., 1.)]);
}

#[test]
fn a_word_that_is_only_spelled_alike_is_not_the_same_word() {
    let s = told(&[(5., "We'll fix the roof."), (10., "The well ran dry."), (15., "He'll be home."), (25., "It is a new house."), (30., "The news came on the radio."), (40., "Business was good."), (45., "She was busy."), (55., "I don\u{2019}t know the news today.")]);
    let how = |q: &str| s.search(json!({"words": q}))["hits"].as_array().unwrap().iter().map(|h| (h["text"].as_str().unwrap().to_string(), h["matched"][0]["how"].as_str().unwrap().to_string())).collect::<Vec<_>>();
    let own = |t: &str, h: &str| (t.to_string(), h.to_string());
    assert_eq!(how("well"), [own("We'll fix the roof.", "similar spelling"), own("The well ran dry.", "same word")]);
    assert_eq!(how("hell"), [own("He'll be home.", "similar spelling")]);
    assert_eq!(how("busy"), [own("Business was good.", "similar spelling"), own("She was busy.", "same word")]);
    assert_eq!(how("don't"), [own("I don\u{2019}t know the news today.", "same word")]);
    // Quotes mean these words and no others, and what they leave out is counted.
    for q in ["\"well\"", "\"WELL ran\""] { assert_eq!(texts(&s.search(json!({"words": q}))), ["The well ran dry."], "{q}") }
    let v = s.search(json!({"words": "\"news\""}));
    assert_eq!(v["total"], 2);
    assert!(v["warnings"].to_string().contains("1 more match"), "{}", v["warnings"]);
    assert_eq!(s.search(json!({"words": "\"the news\" radio"}))["total"], 1);
    assert_eq!(s.search(json!({"words": "\"news\" roof", "match": "any"}))["total"], 3);
    assert_eq!(s.search(json!({"words": "\"news\"", "also": {"news": ["house"]}}))["total"], 3);
    // An alternative of a word without quotes counts beside a quoted one.
    let v = s.search(json!({"words": "\"news\" roof", "match": "any", "also": {"roof": ["house"]}}));
    assert_eq!((v["total"].as_u64(), v["similar_matches"].as_u64()), (Some(4), Some(0)));
    // Accents and other alphabets are spelling too.
    let s2 = told(&[(5., "The caf\u{e9} closed."), (10., "They sell cafe chairs."), (15., "\u{41c}\u{43e}\u{439} \u{434}\u{43e}\u{43c} \u{442}\u{430}\u{43c}.")]);
    for (q, n) in [("cafe", 2), ("\"cafe\"", 1), ("\"CAF\u{c9} closed\"", 1), ("\"\u{43c}\u{43e}\u{439} \u{434}\u{43e}\u{43c}\"", 1), ("\"\u{43c}\u{43e}\u{438}\"", 0)] { assert_eq!(s2.search(json!({"words": q}))["total"], n, "{q}") }
    // In a string-out a loose match is in doubt.
    let (v, _) = draft(&s, json!({"words": "busy"}));
    assert!(said(&v["ranges"][0]).contains("Business") && !said(&v["ranges"][1]).contains("spelling"), "{}", v["ranges"]);
}

#[test]
fn recordings_of_one_day_follow_the_clock() {
    let s = Show::new();
    let names = ["GX01.mp4", "C0012.mp4", "B7.mp4"].map(|n| s.text(&format!("m/{n}")));
    let (day, clips) = ("2026-03-09T", ["Morning farm talk.", "Evening farm talk.", "Lost farm talk."]);
    let times = [format!("{day}15:00:00Z"), format!("{day}19:00:00Z")];
    let mut files: Vec<(&str, String)> = (0..3).map(|i| ("transcript", s.write(&format!("{i}.json"), &transcript(&names[i], &[(5., clips[i])])))).collect();
    files.push(("library", s.write("l.json", &library(&s.text("home"), &[(1, &names[0], Some(&times[0])), (2, &names[1], Some(&times[1])), (3, &names[2], None)]))));
    s.update(&files.iter().map(|f| (f.0, f.1.as_str())).collect::<Vec<_>>());
    let order = |v: &Value| v["ranges"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let (v, _) = draft(&s, json!({"words": "farm"}));
    assert_eq!(order(&v), clips);
    assert!(v["warnings"].to_string().contains("time the library gives"), "{}", v["warnings"]);
    // The third was made the same day, and nobody knows when.
    let today = v["ranges"][0]["date"]["day"].clone();
    s.run("index-update", json!({"inputs": [], "dates": [{"recording": names[2], "day": today}]}));
    let (v, _) = draft(&s, json!({"words": "farm"}));
    assert_eq!(order(&v), [clips[2], clips[1], clips[0]]);
    assert!(v["warnings"].to_string().contains("order of file name"), "{}", v["warnings"]);
}

#[test]
fn a_number_is_not_a_date() {
    let s = told(&[(3., "We sold 2000 apples."), (8., "June said the farm made 1800 dollars."), (14., "They left in 1987 or 1988.")]);
    let (v, _) = draft(&s, json!({"words": "apples farm left", "match": "any", "join": 0}));
    let r = v["ranges"].as_array().unwrap();
    assert_eq!(r.iter().map(|r| r["possible_dates"].clone()).collect::<Vec<_>>(), [json!([]), json!(["June"]), json!(["1987", "1988"])]);
    assert!(!said(&r[0]).contains("mention a date") && said(&r[1]).contains("may mention a date"));
}

#[test]
fn speech_with_no_words_is_not_passed_over() {
    let s = Show::new();
    let a = s.text("m/a.mp4");
    let mut t = transcript(&a, &[(3., "Hello there."), (50., "It was loud here.")]);
    t["missed"] = json!([[20., 45.]]);
    t["noisy"] = json!([[49., 60.]]);
    let (t, b) = (s.write("a.json", &t), s.write("b.json", &transcript(&s.text("m/b.mp4"), &[(3., "Good day.")])));
    let v = s.update(&[("transcript", &t), ("transcript", &b)]);
    assert!(v["warnings"].to_string().contains("25 seconds of speech"), "{}", v["warnings"]);
    for preset in ["index-search", "stringout"] {
        let v = s.run(preset, json!({"words": "farm"}));
        assert!(v["warnings"].to_string().contains("1 recording has speech with no words"), "{}", v["warnings"]);
        assert_eq!(v["speech_with_no_words"], json!([{"recording": {"id": v["speech_with_no_words"][0]["recording"]["id"], "name": "a.mp4"}, "parts": [[20., 45.]]}]));
    }
    assert!(context(&s, json!({"words": "farm"})).1.contains("speech with no words"));
    // Not where it does not matter.
    assert_eq!(s.search(json!({"words": "farm", "recording": "b.mp4"}))["warnings"], json!([]));
    assert!(said(&s.search(json!({"words": "loud"}))["hits"][0]).contains("noisy") && !said(&s.search(json!({"words": "hello"}))["hits"][0]).contains("noisy"));
    assert!(said(&draft(&s, json!({"words": "loud"})).0["ranges"][0]).contains("noisy"));
}

#[test]
fn a_library_result_saved_over_another_takes_nothing_out() {
    let s = Show::new();
    let (home, p) = (s.text("home"), ["a", "b", "c"].map(|n| s.text(&format!("m/{n}.mp4"))));
    let list = |n: usize, query: Value| { let mut l = library(&home, &p[..n].iter().enumerate().map(|(i, p)| (i as i64, p.as_str(), None)).collect::<Vec<_>>()); l["query"] = query; s.write("lib.json", &l) };
    let file = list(2, json!({}));
    s.run("index-update", json!({"inputs": [{"kind": "library", "file": file}], "dates": [{"recording": p[0], "day": "1999-01-02"}]}));
    let found = || s.search(json!({"words": "barn"}))["total"].as_u64().unwrap();
    let day = || s.search(json!({"recording": p[0], "kinds": "source"}))["hits"][0]["date"]["day"].clone();
    // Full, one search, another search, and full again, at the same place.
    for (n, query, want) in [(1, json!({"search": "barn"}), 2), (2, json!({"search": "bar"}), 2), (3, json!({}), 3), (2, json!({}), 2)] {
        list(n, query.clone());
        let v = s.run("index-update", json!({"thorough": true}));
        assert_eq!((v["problems"].clone(), found(), day()), (json!([]), want, json!("1999-01-02")), "{n} {query} {v}");
    }
    // A day that a person gave comes back with the recording, though nothing else of it was kept.
    let id = s.run("index-update", json!({}))["documents"][0]["id"].clone();
    assert_eq!(s.run("index-update", json!({"inputs": [], "remove": [id]}))["counts"], json!({}));
    s.update(&[("library", &file)]);
    assert_eq!(day(), "1999-01-02");
}

#[test]
fn an_edit_keeps_its_id_when_it_is_sent_again() {
    let (s, f) = built();
    let send = |id: Option<&str>| { let mut i = json!({"kind": "edit", "file": f.inputs[7].1}); if let Some(id) = id { i["id"] = json!(id) } s.run("index-update", json!({"inputs": [i]})) };
    let ids = |v: &Value| v["documents"].as_array().unwrap().iter().filter(|d| d["kind"] == "edit").map(|d| d["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let v = send(Some("cut"));
    assert_eq!(ids(&v), ["cut"]);
    assert!(v["warnings"].to_string().contains("It is now cut"), "{}", v["warnings"]);
    let mut m = movie(&f.a, &f.b);
    m["clips"][0]["n"] = json!(240);
    s.write("in/cut.json", &m);
    let v = send(None);
    assert_eq!((ids(&v), &v["items"]["changed"], &v["items"]["removed"], &v["warnings"]), (vec!["cut".to_string()], &json!(1), &json!(0), &json!([])));
}

#[test]
fn a_recording_that_may_have_a_picture_is_not_cut_as_sound() {
    let s = Show::new();
    let a = s.text("m/x.mp4");
    let t = transcript(&a, &[(5., "The farm story.")]);
    let sp = s.write("s.json", &speakers(&a, 1, &[("A", Some("Rosa"))], &[("A", 4., 9., 0.)], &t["words"]));
    s.update(&[("speakers", &sp)]);
    let (v, file) = draft(&s, json!({"words": "farm"}));
    assert!(said(&v["ranges"][0]).contains("whether x.mp4 has a picture"));
    let e = s.fail("stringout-approve", json!({"draft": file, "reviewed": true, "fps": 25, "decisions": [{"range": "r1", "keep": true}]}));
    assert!(e.contains("does not know whether x.mp4 has a picture"), "{e}");
    // Sound beside picture leaves a hole, and says so.
    let mut radio = transcript(&s.text("m/r.wav"), &[(5., "A farm on the radio.")]);
    radio["video"] = Value::Null;
    let (t, r) = (s.write("t.json", &t), s.write("r.json", &radio));
    s.update(&[("transcript", &t), ("transcript", &r)]);
    let (_, file) = draft(&s, json!({"words": "farm"}));
    let v = s.run("stringout-approve", json!({"draft": file, "reviewed": true, "decisions": [{"range": "r1", "keep": true}, {"range": "r2", "keep": true}]}));
    assert!(v["warnings"].to_string().contains("no picture"), "{}", v["warnings"]);
}

#[test]
fn a_long_scene_compares_some_of_its_lines_and_says_so() {
    let s = Show::new();
    let lines: Vec<String> = (0..150).map(|i| format!("We counted alpha{i} beta{i} gamma{i} delta{i}{}.", " again".repeat(i % 3))).collect();
    let spoken: Vec<(f64, &str)> = lines.iter().enumerate().map(|(i, l)| (i as f64 * 5., l.as_str())).collect();
    let mut sc = script(&s.text("ep.fountain"));
    sc["scenes"][0]["elements"] = lines.iter().enumerate().map(|(i, l)| json!({"id": format!("d{i}"), "kind": "dialogue", "text": l, "line": i + 1, "end_line": i + 1, "speaker": "ROSA"})).collect();
    let (t, f) = (s.write("t.json", &transcript(&s.text("m/a.mp4"), &spoken)), s.write("s.json", &sc));
    s.update(&[("transcript", &t), ("script", &f)]);
    let scene = s.search(json!({"kinds": "scene"}))["hits"][0]["id"].clone();
    let v = s.run("index-related", json!({"id": scene}));
    let near = v["related"].as_array().unwrap().iter().find(|r| r["how"] == "suggested").unwrap();
    assert_eq!((near["compared"].as_u64(), near["of"].as_u64(), near["total"].as_u64()), (Some(60), Some(150), Some(60)));
}

#[test]
fn removed_text_is_not_left_in_the_file() {
    let s = Show::new();
    let a = s.text("m/QUAGGAFOLDER/a.mp4");
    let mut l = library(&s.text("home"), &[(1, &a, None)]);
    l["clips"][0]["note"] = json!("ZEBRASECRET is his password");
    let file = s.write("l.json", &l);
    let id = s.update(&[("library", &file)])["documents"][0]["id"].clone();
    let holds = |w: &str| { let b = fs::read(s.path("show.lcindex")).unwrap(); let w = w.to_lowercase(); b.windows(w.len()).any(|x| x.to_ascii_lowercase() == w.as_bytes()) };
    assert!(holds("ZEBRASECRET") && holds("QUAGGAFOLDER"));
    // A note that is worded anew leaves nothing of the old one.
    l["clips"][0]["note"] = json!("OKAPISECRET is his password");
    s.write("l.json", &l);
    s.run("index-update", json!({"thorough": true}));
    assert!(holds("OKAPISECRET") && !holds("ZEBRASECRET"));
    s.run("index-update", json!({"inputs": [], "remove": [id]}));
    let left: BTreeSet<&str> = ["OKAPISECRET", "QUAGGAFOLDER"].into_iter().filter(|w| holds(w)).collect();
    assert_eq!(left, BTreeSet::new());
}
