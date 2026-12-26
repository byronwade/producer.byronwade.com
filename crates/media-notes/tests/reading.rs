//! Notes in the forms people paste and export.
mod common;
use common::*;
use serde_json::{json, Value};

/// Text, author and start in seconds of each note.
fn list(notes: &str, format: &str) -> Vec<(String, String, Option<f64>)> {
    let r = run("review-notes", &json!({"movie": movie(), "notes": notes, "format": format})).unwrap();
    rows(&r)
}
fn rows(r: &Value) -> Vec<(String, String, Option<f64>)> {
    let place = |n: &Value| r["proposals"].as_array().unwrap().iter().find(|p| p["note"] == *n).and_then(|p| p["moment"]["start"].as_f64());
    r["notes"].as_array().unwrap().iter().map(|n| (n["text"].as_str().unwrap().into(), n["author"].as_str().unwrap().into(), place(&n["note"]))).collect()
}
fn row(t: &str, a: &str, s: f64) -> (String, String, Option<f64>) {
    (t.into(), a.into(), Some(s))
}

#[test]
fn a_table_is_read_by_its_column_names() {
    let csv = "\u{feff}Author,Timecode In,Timecode Out,Comment\r\nSam,00:00:10:00,00:00:12:00,\"cut this, it \"\"drags\"\"\"\r\nKim,00:01:05:00,,\"love this\nmoment\"\r\nKim,00:01:10:00,,\r\n";
    let r = run("review-notes", &json!({"movie": movie(), "notes": csv})).unwrap();
    assert_eq!(rows(&r), [row("cut this, it \"drags\"", "Sam", 10.), row("love this\nmoment", "Kim", 65.)]);
    assert_eq!(r["proposals"][0]["edit"], json!({"op": "remove", "from": 250, "to": 300}));
    // The empty row is listed with its line, not lost.
    assert_eq!(r["skipped"], json!([{"line": 5, "why": "This row has no note"}]));
}

#[test]
fn tables_without_names_and_other_separators() {
    let want = [row("cut to black sooner", "", 10.), row("music up", "", 20.)];
    assert_eq!(list("0:10,cut to black sooner\n0:20,music up\n", "auto"), want);
    assert_eq!(list("Time\tNote\n0:10\tcut to black sooner\n0:20\tmusic up\n", "auto"), want);
    assert_eq!(list("time;note\n0:10;cut to black sooner\n0:20;music up\n", "auto"), want);
    assert_eq!(list("Frame,Note\n250,cut to black sooner\n500,music up\n", "auto"), want);
    // Ordinary sentences with commas are not a table.
    assert_eq!(list("At 0:10, cut this, please\nAt 0:20, music up, a lot\n", "auto").len(), 2);
}

#[test]
fn pasted_lists_threads_and_loose_times() {
    let text = "Round two notes:\n\n1. 0:10 cut this\n2) 0:20 - music up\n- [ ] 0:30 brighter\n   and warmer too\n\u{2022} [0:40] Sam: louder\n[0:50] Sam: love it\n\n1:00\ntrim this shot\n\n1:10\n";
    let r = run("review-notes", &json!({"movie": movie(), "notes": text})).unwrap();
    let got = rows(&r);
    let times: Vec<f64> = got.iter().map(|g| g.2.unwrap()).collect();
    assert_eq!(got.len(), 6);
    assert_eq!(times[..5], [10., 20., 30., 40., 50.]);
    assert!(got[2].0.ends_with("and warmer too") && got[3].1 == "Sam" && got[4].1 == "Sam");
    assert_eq!(got[5].0, "1:00 trim this shot");
    let skipped = r["skipped"].to_string();
    assert!(skipped.contains("heading") && skipped.contains("1:10"), "{skipped}");
}

#[test]
fn captions_place_a_note_but_never_decide_a_cut_alone() {
    let srt = "1\n00:00:10,000 --> 00:00:12,000\n<i>cut</i> this\n\n2\n00:00:20,000 --> 00:00:21,000\nmusic is\ntoo loud\n";
    let r = run("review-notes", &json!({"movie": movie(), "notes": srt})).unwrap();
    assert_eq!(rows(&r), [row("cut this", "", 10.), row("music is too loud", "", 20.)]);
    let p = &r["proposals"][0];
    assert!(p["edit"].is_null() && p["question"].is_string());
    assert_eq!(p["suggested"], json!({"op": "remove", "from": 250, "to": 300}));
    let vtt = "WEBVTT\n\nNOTE made by hand\n\n00:10.000 --> 00:12.000 align:start\ncut this\n";
    assert_eq!(list(vtt, "auto"), [row("cut this", "", 10.)]);
}

#[test]
fn markers_in_an_edit_list() {
    let edl = "TITLE: Cut 3\nFCM: NON-DROP FRAME\n\n001  001      V     C        00:00:10:00 00:00:10:01 00:00:10:00 00:00:10:01\n |C:ResolveColorBlue |M:cut this shot |D:1\n\n* LOC: 00:00:20:00 RED     music up\n";
    assert_eq!(list(edl, "auto"), [row("cut this shot", "", 0.), row("music up", "", 20.)]);
    let r = run("review-notes", &json!({"movie": movie(), "notes": edl})).unwrap();
    // "This shot" is the shot at the marker, not the one frame of the marker.
    assert_eq!(r["proposals"][0]["edit"], json!({"op": "remove", "from": 0, "to": 300}));
}

#[test]
fn files_in_other_encodings_and_files_that_are_not_notes() {
    let dir = tempfile::tempdir().unwrap();
    let go = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        run("review-notes", &json!({"movie": movie(), "notes_file": path}))
    };
    let text = "0:10 cut the caf\u{e9} line";
    let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let old: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
    for (name, bytes) in [("wide.txt", wide), ("old.txt", old), ("new.txt", text.into())] {
        assert_eq!(go(name, &bytes).unwrap()["notes"][0]["text"], text, "{name}");
    }
    assert!(go("picture.png", &[0x89, b'P', b'N', b'G', 0, 0, 0xff, 0, 1]).is_err());
    assert_eq!(go("empty.txt", b" \n\n").unwrap_err(), "There are no notes in this text");
    assert!(go("long.txt", "a".repeat(5000).as_bytes()).unwrap_err().contains("4,000 characters"));
    assert!(go("many.txt", "0:10 cut\n".repeat(20_001).as_bytes()).unwrap_err().contains("20000"));
}

#[test]
fn wrong_settings_give_plain_errors() {
    for (config, said) in [
        (json!({"movie": movie()}), "Paste the notes"),
        (json!({"movie": movie(), "notes": "cut", "notes_file": file("a.txt")}), "Paste the notes"),
        (json!({"movie": {"format": "other"}, "notes": "cut"}), "Studio"),
        (json!({"movie": movie(), "notes": "cut", "format": "pdf"}), "Choose auto"),
        (json!({"movie": movie(), "notes": "cut", "format": 5}), "Choose auto"),
        (json!({"movie": movie(), "notes": "cut", "format": ["csv"]}), "Choose auto"),
        (json!({"movie": movie(), "notes": "cut", "level_step": "3"}), "level_step"),
        (json!({"movie": movie(), "notes": "cut", "answers": {"7": "yes"}}), "no note 7"),
        (json!({"movie": "movie.json", "notes": "cut"}), "local path"),
        (json!({"movie": movie(), "notes": "cut", "transcript": {"words": ["um", "so"]}}), "transcript word"),
    ] {
        let e = run("review-notes", &config).unwrap_err();
        assert!(e.contains(said), "{e}");
    }
}

#[test]
fn a_reaction_never_lends_its_time_to_the_next_note() {
    let r = run("review-notes", &json!({"movie": movie(), "notes": "1:05 \u{1f44d}\n1:20 cut this shot\n2:00\n2:10 cut this shot\n??\n2:20\n\ncut this shot"})).unwrap();
    let ready: Vec<&Value> = r["proposals"].as_array().unwrap().iter().map(|p| &p["edit"]).filter(|e| !e.is_null()).collect();
    // 1:20 is in shot 5, and 2:10 is in shot 6.
    assert_eq!(ready, [&json!({"op": "remove", "from": 1875, "to": 2500}), &json!({"op": "remove", "from": 2500, "to": 3500})]);
    let lines: Vec<i64> = r["skipped"].as_array().unwrap().iter().map(|s| s["line"].as_i64().unwrap()).collect();
    assert_eq!(lines, [3, 5, 6], "{}", r["skipped"]);
}

#[test]
fn no_words_of_a_note_vanish_in_silence() {
    let mut gone = Vec::new();
    for notes in [
        "0:04, cut the pause here, it drags\n0:10, title should say Hello, please",
        "Feedback, round 2\n0:04-0:06 cut this\n0:10 title should say Hello, world",
        "0:04-0:06 cut this\n0:10 change the arrow --> to a dot\n0:12-0:13 cut this",
    ] {
        let r = review(notes);
        let kept = format!("{}{}", r["notes"], r["skipped"]);
        let lost: Vec<&str> = ["drags", "please", "world", "0:04", "arrow"].into_iter().filter(|w| notes.contains(w) && !kept.contains(w)).collect();
        // A line that was left out may also be named by its number.
        let named = |line: usize| r["notes"].as_array().unwrap().iter().chain(r["skipped"].as_array().unwrap()).any(|n| n["line"] == line);
        if !(lost.is_empty() || lost == ["0:04"] && named(1)) {
            gone.push(format!("lost {lost:?} from {notes:?}, skipped {}", r["skipped"]));
        }
    }
    assert!(gone.is_empty(), "{}", gone.join("\n"));
}

#[test]
fn an_old_windows_file_keeps_its_dashes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, b"0:20\x960:22 cut this \x85").unwrap();
    let r = run("review-notes", &json!({"movie": movie(), "notes_file": file})).unwrap();
    assert_eq!(r["proposals"][0]["edit"], json!({"op": "remove", "from": 500, "to": 550}), "{}", r["notes"][0]);
}

#[test]
fn what_a_format_leaves_out_is_named() {
    let read = |notes: &str| review(notes);
    // One marker sign inside a plain list does not make it an edit list.
    let r = read("0:04-0:06 cut this\n0:10 what does |M: mean here?\n0:12-0:13 cut this");
    assert_eq!((&r["format"], r["notes"].as_array().unwrap().len()), (&json!("text"), 3));
    // In a real one, a line that is no marker is named, and a word in capitals is not a color.
    let r = read("TITLE: Cut 3\n* LOC: 00:00:20:00 RED music up\n* LOC: 00:00:30:00 NEVER cut this shot\n0:40 cut this too");
    assert_eq!((&r["format"], &r["notes"][1]["text"], &r["proposals"][1]["kind"]), (&json!("markers"), &json!("NEVER cut this shot"), &json!("keep")));
    assert!(r["skipped"].to_string().contains("0:40 cut this too"), "{}", r["skipped"]);
    // Cells past the last column belong to the note, and unread columns are named.
    let r = read("Status,Time,Note\nopen,0:10,title should say Hello, world\nopen,0:20-0:22,cut this\n");
    assert_eq!(r["notes"][0]["text"], "title should say Hello, world");
    assert!(r["skipped"].to_string().contains("Status"), "{}", r["skipped"]);
    let r = read("Time,Note,Author\n0:10,cut this, it drags,Sam\n");
    assert_eq!((&r["notes"][0]["text"], &r["notes"][0]["author"]), (&json!("cut this, it drags"), &json!("Sam")));
    // A second column of times is the end of a stretch.
    assert_eq!(read("0:10,0:12,cut this\n0:20,0:22,cut this\n")["proposals"][0]["edit"], json!({"op": "remove", "from": 250, "to": 300}));
    // Captions keep an arrow in their words, and a line that is not a caption is named.
    let r = read("1\n00:00:10,000 --> 00:00:12,000\nmake a --> b\nand cut\n\nlost words\n2\n00:00:20,000 --> 00:00:21,000\nmusic up\n");
    assert_eq!((&r["format"], &r["notes"][0]["text"]), (&json!("captions"), &json!("make a --> b and cut")));
    assert!(r["skipped"].to_string().contains("lost words"));
}

#[test]
fn a_wide_row_keeps_every_word_of_its_note() {
    let r = review("Time,Note,Author\n0:10-0:12,cut this, except the last bit,Sam\n0:20-0:22,cut this,Kim\n");
    assert_eq!((&r["notes"][0]["text"], &r["notes"][0]["author"]), (&json!("cut this, except the last bit"), &json!("Sam")));
    assert_eq!((&r["proposals"][0]["status"], &r["proposals"][1]["status"]), (&json!("question"), &json!("ready")));
    assert_eq!(r["notes"][1]["author"], "Kim");
}
