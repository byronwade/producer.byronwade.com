mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

/// Every row that a person could see, without the numbers the database gives, for comparing two indexes.
fn rows(s: &Show, index: &str) -> BTreeMap<String, String> {
    let db = rusqlite::Connection::open(s.path(index)).unwrap();
    let mut q = db.prepare("SELECT i.id,i.kind,ifnull(i.parent,''),ifnull(s.id,''),i.start,i.stop,ifnull(v.id,'')||ifnull(v.name,''),i.private,i.text,ifnull(i.extra,''),ifnull(hex(i.words),''),f.text,f.run
        FROM items i JOIN fts f ON f.rowid=i.no LEFT JOIN sources s ON s.no=i.source LEFT JOIN voices v ON v.no=i.voice").unwrap();
    let list = q.query_map([], |r| Ok((r.get::<_, String>(0)?, format!("{:?}", (1..13).map(|i| r.get::<_, rusqlite::types::Value>(i).unwrap()).collect::<Vec<_>>())))).unwrap();
    let out: BTreeMap<_, _> = list.map(|r| r.unwrap()).collect();
    assert_eq!(db.query_row("SELECT count(*) FROM fts", [], |r| r.get::<_, usize>(0)).unwrap(), out.len());
    out
}

#[test]
fn every_hit_cites_its_file_time_and_words() {
    let (s, f) = built();
    let v = s.search(json!({"words": "apple trees", "kinds": "line"}));
    assert_eq!(texts(&v), [A[0].1]);
    let h = &v["hits"][0];
    assert_eq!(h["recording"]["file"], json!(f.a));
    // "apple" is the 7th word and "trees" the 8th, each 0.4 s after the one before.
    assert_eq!(h["matched"], json!([{"word": "apple", "how": "same word", "start": 12.4, "end": 12.7}, {"word": "trees", "how": "same word", "start": 12.8, "end": 13.1}]));
    assert_eq!(h["speaker"]["name"], "Rosa");
    assert_eq!(h["date"]["day"], "2026-03-09");
    // The date came through the library and no file is there to compare it with.
    assert_eq!(h["date"]["sure"], false);
    // The cut plays 10 to 20 s of the recording from its first frame. Picture and sound are one place.
    assert_eq!(h["in_edit"].as_array().unwrap().len(), 1);
    assert_eq!((h["in_edit"][0]["at"].as_f64(), h["in_edit"][0]["end"].as_f64()), (Some(0.), Some(3.9)));

    let v = s.search(json!({"words": "tree", "kinds": "script_line", "order": "best"}));
    assert_eq!(v["total"], 2);
    let line = v["hits"].as_array().unwrap().iter().find(|h| h["element"] == "dialogue").unwrap();
    assert_eq!((line["script"]["line"].as_f64(), &line["scene"]["number"], &line["matched"][0]["how"]), (Some(6.), &json!("1"), &json!("similar spelling")));
    assert!(line["script"]["file"].as_str().unwrap().ends_with("ep.fountain"));
}

#[test]
fn words_are_found_the_way_people_type_them() {
    let (s, _) = built();
    let count = |c: Value| s.search(c)["total"].as_u64().unwrap();
    assert_eq!(count(json!({"words": "cafe closed"})), 1);
    assert_eq!(count(json!({"words": "10000"})), 1);
    assert_eq!(count(json!({"words": "\"apple trees\"", "kinds": "line"})), 1);
    assert_eq!(count(json!({"words": "trees apple", "match": "phrase"})), 0);
    assert_eq!(count(json!({"words": "rained boils", "match": "any"})), 3);
    assert_eq!(count(json!({"words": "zebra"})), 0);
    // Nothing that is typed is a command to the search engine.
    for odd in ["AND OR NOT", "text: NEAR(a b)", "farm* ^x", "a\"b", "(((", "run:xjoinx"] {
        let _ = s.try_run("index-search", json!({"words": odd})).map_err(|e| assert!(e.starts_with("There are no words"), "{odd}: {e}"));
    }
    // The person said it without a stop, but the speech engine cut the phrase in two.
    let loose = s.write("in/c.json", &transcript(&s.text("c.wav"), LOOSE));
    s.update(&[("transcript", &loose)]);
    let v = s.search(json!({"words": "\"farming life was never\"", "recording": "c.wav"}));
    assert_eq!(v["total"], 1);
    let m = v["hits"][0]["matched"].as_array().unwrap();
    assert_eq!(m.iter().map(|m| m["word"].as_str().unwrap()).collect::<Vec<_>>(), ["farming", "life", "was", "never"]);
    // The words of the next line have their own times, and say which line they are in.
    assert_eq!((m[2]["start"].as_f64(), m[2]["next_line"].is_string(), m[1]["next_line"].is_null()), (Some(12.2), true, true));
    assert_eq!(count(json!({"words": "\"pay and then\""})), 0);
}

#[test]
fn alternatives_are_marked_as_such() {
    let (s, _) = built();
    let v = s.search(json!({"words": "farm", "also": {"farm": ["ranch"]}, "kinds": "line"}));
    let how: Vec<_> = v["hits"].as_array().unwrap().iter().flat_map(|h| h["matched"].as_array().unwrap()).map(|m| (m["word"].as_str().unwrap(), m["how"].as_str().unwrap())).collect();
    assert_eq!(how, [("farm", "same word"), ("farming", "similar spelling"), ("ranch", "alternative"), ("farm.", "same word")]);
}

#[test]
fn filters_by_speaker_day_recording_and_place() {
    let (s, f) = built();
    let total = |c: Value| s.search(c)["total"].as_u64().unwrap();
    assert_eq!(total(json!({"speaker": "rosa", "kinds": "line"})), 5);
    assert_eq!(total(json!({"speaker": "ROSA", "kinds": "script_line"})), 1);
    assert!(s.fail("index-search", json!({"speaker": "A"})).contains("different person in each recording"));
    assert!(s.fail("index-search", json!({"speaker": "Nobody"})).contains("No voice"));
    let unnamed = s.search(json!({"speaker": "Rosa"}));
    assert!(unnamed["warnings"][0].as_str().unwrap().contains("no name yet"));

    let v = s.search(json!({"words": "apple", "from": "2026-03-01", "to": "2026-03-31", "kinds": "line"}));
    assert_eq!((v["total"].as_u64(), v["undated_matches"].as_u64()), (Some(1), Some(1)));
    assert_eq!(total(json!({"words": "apple", "from": "2026-03-10", "kinds": "line"})), 0);
    assert!(s.fail("index-search", json!({"from": "2026-02-30"})).contains("day"));
    assert_eq!(total(json!({"recording": f.b, "kinds": "line"})), 2);
    assert_eq!(total(json!({"recording": "b.mp4", "kinds": "line"})), 2);

    // Lines at 10 and 15 s are in the first clip. 40 to 50 s of b plays backwards from 10 s to 15 s.
    let v = s.search(json!({"place": {"from": 0, "to": 10}, "kinds": "line"}));
    assert_eq!(texts(&v), [A[0].1, A[1].1]);
    let v = s.search(json!({"place": {"from": 10}, "kinds": "line"}));
    assert_eq!(texts(&v), [B[0].1, B[1].1]);
    // 47.0 to 48.9 s, backwards at double speed: 15 - (48.9 - 40) / 2 to 15 - (47 - 40) / 2.
    assert_eq!((v["hits"][1]["in_edit"][0]["at"].as_f64(), v["hits"][1]["in_edit"][0]["end"].as_f64()), (Some(10.55), Some(11.5)));
    let v = s.search(json!({"used": false, "kinds": "line"}));
    assert_eq!(texts(&v), [A[2].1, A[3].1, A[4].1, A[5].1]);
    assert_eq!(total(json!({"place": {"from": 1, "to": 3}, "kinds": "marker"})), 1);
}

#[test]
fn private_notes_are_shown_only_when_asked_for() {
    let (s, _) = built();
    let v = s.search(json!({"words": "orchard"}));
    assert_eq!((v["total"].as_u64(), v["private_matches"].as_u64()), (Some(1), Some(2)));
    assert_eq!(s.search(json!({"words": "orchard", "notes": true}))["total"], 3);
    let id = s.search(json!({"kinds": "note", "notes": true, "words": "MARKERNOTE", "match": "all"}))["hits"].as_array().unwrap().first().map(|h| h["id"].clone());
    assert!(s.fail("index-related", json!({"id": id.unwrap()})).contains("private note"));
}

#[test]
fn an_update_in_place_equals_a_new_index() {
    let (s, f) = built();
    let before = rows(&s, "show.lcindex");
    let same = s.run("index-update", json!({}));
    assert_eq!((same["updated"].as_bool(), same["unchanged_files"].as_u64(), &same["revision"]), (Some(false), Some(8), &json!(1)));
    assert_eq!(rows(&s, "show.lcindex"), before);

    // One line is corrected, one speaker is named, a clip moves and a marker goes.
    let mut lines = A.to_vec();
    lines[2].1 = "Nobody thought the orchard would last.";
    let t = transcript(&f.a, &lines);
    s.write("in/a.json", &t);
    s.write("in/a-speakers.json", &speakers(&f.a, 2, &[("A", Some("Rosa")), ("B", Some("Host"))], &[("A", 9.9, 26., 0.05), ("B", 29.9, 33., 0.05), ("A", 33.9, 41., 0.05), ("A", 59., 63., 0.6)], &t["words"]));
    let mut cut = movie(&f.a, &f.b);
    cut["clips"][2]["at"] = json!(300);
    cut["markers"] = json!([]);
    s.write("in/cut.json", &cut);
    let v = s.run("index-update", json!({"thorough": true}));
    assert_eq!(v["read"].as_array().unwrap().len(), 3);
    // The line, the clip and the length of the edit. The marker and its note.
    assert_eq!((&v["items"]["added"], &v["items"]["changed"], &v["items"]["removed"]), (&json!(0), &json!(3), &json!(2)), "{}", v["items"]);
    let after = rows(&s, "show.lcindex");
    let changed: Vec<_> = after.iter().filter(|(k, v)| before.get(*k) != Some(v)).map(|x| x.0).collect();
    // The host's line shows the new name without being written again.
    assert_eq!(changed.len(), 4, "{changed:?}");

    let inputs: Vec<Value> = f.inputs.iter().rev().map(|(k, p)| json!({"kind": k, "file": p})).collect();
    s.run("index-update", json!({"index": s.text("new.lcindex"), "inputs": inputs}));
    let fresh = rows(&s, "new.lcindex");
    let plain = |r: &BTreeMap<String, String>| { let mut v: Vec<String> = r.values().cloned().collect(); v.sort(); v };
    assert_eq!(plain(&after), plain(&fresh));
}

#[test]
fn lines_keep_their_id_through_a_new_transcript() {
    let (s, f) = built();
    let id = |w: &str| s.search(json!({"words": w, "kinds": "line"}))["hits"][0]["id"].clone();
    let (rain, farm, cafe) = (id("rained"), id("thought"), id("winter"));
    // Everything is 0.2 s later, one line is worded differently and a new one comes first.
    let mut lines: Vec<(f64, &str)> = A.iter().map(|l| (l.0 + 0.2, l.1)).collect();
    lines[2].1 = "Nobody ever thought that farm would last.";
    lines.insert(0, (2., "It rained for the whole of March 1987."));
    s.write("in/a.json", &transcript(&f.a, &lines));
    s.run("index-update", json!({"thorough": true}));
    assert_eq!((id("thought"), id("winter")), (farm, cafe));
    let v = s.search(json!({"words": "rained", "kinds": "line"}));
    assert_eq!(v["total"], 2);
    // The old one is at 15 s, not the new one at 2 s.
    assert_eq!(v["hits"][1]["id"], rain);
}

#[test]
fn a_file_that_is_gone_keeps_its_items_and_a_bad_one_changes_nothing() {
    let (s, f) = built();
    let before = rows(&s, "show.lcindex");
    fs::remove_file(s.path("in/b.json")).unwrap();
    fs::write(s.path("in/a.json"), "{ half a fi").unwrap();
    let v = s.run("index-update", json!({}));
    assert_eq!((v["missing_files"].as_array().unwrap().len(), v["problems"].as_array().unwrap().len()), (1, 1));
    assert_eq!(rows(&s, "show.lcindex"), before);

    // The speakers file holds the same words, so they go only when both are taken out.
    let doc = v["documents"].as_array().unwrap().iter().find(|d| d["kind"] == "transcript" && d["file"].as_str().unwrap().ends_with("b.json")).unwrap()["id"].clone();
    s.run("index-update", json!({"inputs": [], "remove": [doc]}));
    let left = s.search(json!({"recording": f.b, "kinds": "line"}));
    assert_eq!(left["total"], 2);
    let voices = left["hits"][0]["speaker"]["id"].as_str().unwrap().rsplit_once(':').unwrap().0;
    let v = s.run("index-update", json!({"inputs": [], "remove": [format!("speakers:{voices}")]}));
    assert!(v["warnings"].as_array().unwrap().is_empty());
    assert_eq!(s.search(json!({"recording": f.b, "kinds": "line"}))["total"], 0);
    assert!(s.fail("index-update", json!({"inputs": [], "remove": ["nothing"]})).contains("no document"));
}

#[test]
fn other_files_are_refused() {
    let (s, f) = built();
    fs::write(s.path("notes.txt"), "my notes").unwrap();
    assert!(s.fail("index-update", json!({"index": s.text("notes.txt"), "inputs": []})).contains("not a Producer index"));
    assert_eq!(fs::read_to_string(s.path("notes.txt")).unwrap(), "my notes");
    let db = rusqlite::Connection::open(s.path("other.db")).unwrap();
    db.execute_batch("CREATE TABLE a(b)").unwrap();
    drop(db);
    assert!(s.fail("index-search", json!({"index": s.text("other.db"), "words": "x"})).contains("not a Producer index"));
    assert!(s.fail("index-search", json!({"index": s.text("none.lcindex"), "words": "x"})).contains("no index here"));
    assert!(s.fail("index-search", json!({"wrods": "x"})).contains("wrods"));

    // Speakers of another project, or an older version of these.
    let words = transcript(&f.b, B)["words"].clone();
    let mut other = speakers(&f.b, 9, &[("A", Some("Eve"))], &[("A", 40., 50., 0.)], &words);
    other["project"] = json!("another");
    let p = s.write("in/other.json", &other);
    let v = s.run("index-update", json!({"inputs": [{"kind": "speakers", "file": p}]}));
    assert!(v["problems"][0]["problem"].as_str().unwrap().contains("another project"));
    let old = s.write("in/old.json", &speakers(&f.b, 0, &[("A", Some("Eve"))], &[("A", 40., 50., 0.)], &words));
    let v = s.run("index-update", json!({"inputs": [{"kind": "speakers", "file": old}]}));
    assert!(v["problems"][0]["problem"].as_str().unwrap().contains("newer version"));
    assert_eq!(s.search(json!({"speaker": "Ben", "kinds": "line"}))["total"], 2);
    // An encrypted production is not readable, and says so.
    fs::write(s.path("in/show.lcs"), [0u8, 159, 146, 150]).unwrap();
    let v = s.run("index-update", json!({"inputs": [{"kind": "edit", "file": s.text("in/show.lcs")}]}));
    assert_eq!(v["problems"].as_array().unwrap().len(), 1);
}

#[test]
fn a_change_of_speakers_alone_equals_a_new_index() {
    let (s, f) = built();
    let words = transcript(&f.a, A)["words"].clone();
    // The first voice now stops in the middle of a line.
    s.write("in/a-speakers.json", &speakers(&f.a, 5, &[("A", Some("Rosa")), ("B", Some("Host"))], &[("A", 9.9, 12.35, 0.), ("B", 12.35, 41., 0.), ("A", 59., 63., 0.)], &words));
    let v = s.run("index-update", json!({"thorough": true}));
    assert_eq!(v["read"].as_array().unwrap().len(), 1);
    assert_eq!(texts(&s.search(json!({"speaker": "Rosa", "kinds": "line"}))), ["We planted every one of these", A[5].1]);
    let inputs: Vec<Value> = f.inputs.iter().map(|(k, p)| json!({"kind": k, "file": p})).collect();
    s.run("index-update", json!({"index": s.text("new.lcindex"), "inputs": inputs}));
    let content = |i: &str| { let mut v: Vec<String> = rows(&s, i).into_values().collect(); v.sort(); v };
    assert_eq!(content("show.lcindex"), content("new.lcindex"));
}

#[test]
fn a_recording_given_by_hand_holds_when_the_file_is_read_again() {
    let s = Show::new();
    let mut t = transcript("", LOOSE);
    let file = s.write("in/c.json", &t);
    let v = s.run("index-update", json!({"inputs": [{"kind": "transcript", "file": file}]}));
    assert!(v["problems"][0]["problem"].as_str().unwrap().contains("Add \"recording\""));
    s.run("index-update", json!({"inputs": [{"kind": "transcript", "file": file, "recording": s.text("c.wav")}]}));
    t["words"][0]["text"] = json!("when");
    s.write("in/c.json", &t);
    assert_eq!(s.run("index-update", json!({"thorough": true}))["problems"], json!([]));
    assert_eq!(s.search(json!({"words": "when", "recording": "c.wav"}))["total"], 1);
}

#[test]
fn a_file_that_is_now_about_another_recording_moves_its_words() {
    let (s, f) = built();
    s.write("in/a.json", &transcript(&s.text("new.mp4"), LOOSE));
    let v = s.run("index-update", json!({"thorough": true}));
    assert_eq!(v["problems"], json!([]));
    assert_eq!(s.search(json!({"recording": "new.mp4", "kinds": "line"}))["total"], 4);
    // The speakers file of the first recording still says what was said in it.
    assert!(v["warnings"].to_string().contains("now come from its speakers file"));
    assert_eq!(s.search(json!({"recording": f.a, "kinds": "line"}))["total"], 6);
}

#[test]
fn a_date_from_the_library_is_never_called_sure() {
    let (s, f) = built();
    // The file is there, and its own date is today, not the day the library holds.
    fs::create_dir_all(s.path("SECRET-FOLDER")).unwrap();
    fs::write(&f.a, "x").unwrap();
    let mut lib: Value = serde_json::from_slice(&fs::read(s.path("in/lib.json")).unwrap()).unwrap();
    lib["revision"] = json!(2);
    s.write("in/lib.json", &lib);
    s.run("index-update", json!({"thorough": true}));
    let d = s.search(json!({"recording": f.a, "kinds": "asset"}))["hits"][0]["date"].clone();
    assert_eq!((&d["day"], &d["sure"]), (&json!("2026-03-09"), &json!(false)));
}

#[test]
fn the_app_and_the_assembly_engine_give_the_same_places() {
    let (s, f) = built();
    let m = movie(&f.a, &f.b);
    let place = |file: &str| {
        let index = s.text(&format!("{}.lcindex", file.len()));
        let v = s.run("index-update", json!({"index": index, "inputs": [{"kind": "edit", "file": file, "id": "cut"}, {"kind": "transcript", "file": s.text("in/a.json")}, {"kind": "transcript", "file": s.text("in/b.json")}]}));
        assert_eq!(v["problems"], json!([]));
        s.search(json!({"index": index, "kinds": "line", "used": true}))["hits"].as_array().unwrap().iter().map(|h| (h["text"].clone(), h["in_edit"][0]["at"].clone(), h["in_edit"][0]["end"].clone())).collect::<Vec<_>>()
    };
    let plain = place(&f.inputs[7].1);
    assert_eq!(plain.len(), 4);
    let edits = json!({"format": "producer.edits/1", "current": "main", "items": [{"id": "main", "version": 3, "data": m}]});
    assert_eq!(place(&s.write("in/edits-one.json", &edits)), plain);
    let production = json!({"format": "producer-production/1", "summary": {"title": "SECRET"}, "sceneCollection": {}, "edit": {"movie": edits}});
    assert_eq!(place(&s.write("in/production-one.json", &production)), plain);
}

#[test]
fn a_moved_recording_keeps_its_id_when_the_library_knows() {
    let (s, f) = built();
    let id = s.search(json!({"recording": f.b, "kinds": "source"}))["hits"][0]["recording"]["id"].clone();
    let home = s.dir.path().to_string_lossy().into_owned();
    let moved = s.text("elsewhere/b.mp4");
    s.write("in/lib.json", &library(&home, &[(1, &f.a, Some("2026-03-09T12:00:00Z")), (2, &moved, None)]));
    s.run("index-update", json!({"thorough": true}));
    let v = s.search(json!({"recording": moved, "kinds": "line"}));
    assert_eq!((v["total"].as_u64(), &v["hits"][0]["recording"]["id"], &v["hits"][0]["recording"]["file"]), (Some(2), &id, &json!(moved)));
}

#[test]
fn a_person_can_give_a_day_and_it_holds() {
    let (s, f) = built();
    s.run("index-update", json!({"inputs": [], "dates": [{"recording": f.b, "day": "2025-11-02"}]}));
    s.run("index-update", json!({"thorough": true}));
    let v = s.search(json!({"words": "apple", "kinds": "line", "to": "2025-12-31"}));
    assert_eq!((v["total"].as_u64(), &v["hits"][0]["date"]["sure"]), (Some(1), &json!(true)));
}

#[test]
fn related_items_say_what_is_stated_and_what_is_likely() {
    let (s, _) = built();
    let kinds = |v: &Value| v["related"].as_array().unwrap().iter().map(|r| (r["what"].as_str().unwrap().to_string(), r["how"].as_str().unwrap().to_string(), r["total"].as_u64().unwrap())).collect::<Vec<_>>();
    let one = |c: Value| s.search(c)["hits"][0]["id"].clone();
    let line = s.run("index-related", json!({"id": one(json!({"words": "planted", "kinds": "line"}))}));
    let own = |w: &str, h: &str, n: u64| (w.to_string(), h.to_string(), n);
    assert_eq!(kinds(&line), [own("recording", "stated", 1), own("line after", "stated", 1), own("shots", "stated", 1), own("clips", "stated", 2), own("script lines", "suggested", 1)]);
    let scene = s.run("index-related", json!({"id": one(json!({"kinds": "scene", "words": "orchard"}))}));
    assert_eq!(kinds(&scene), [own("script lines", "stated", 2), own("lines", "suggested", 1)]);
    let marker = s.run("index-related", json!({"id": one(json!({"kinds": "marker"}))}));
    // 2 s into the cut is 12 s in the recording.
    let heard = &marker["related"].as_array().unwrap().iter().find(|r| r["what"] == "lines").unwrap()["items"][0];
    assert_eq!(heard["text"], A[0].1);
    for kind in ["source", "asset", "edit", "clip", "shot", "script_line"] {
        let v = s.run("index-related", json!({"id": one(json!({"kinds": kind}))}));
        assert!(!v["related"].as_array().unwrap().is_empty(), "{kind}");
    }
    assert!(!line.to_string().contains("SECRET-LIBNOTE"));
    let voice = line["item"]["speaker"]["id"].clone();
    assert_eq!(s.run("index-related", json!({"id": voice}))["related"][0]["total"], 5);
}
