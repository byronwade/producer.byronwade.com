//! Time for long movies and long lists of notes.
mod common;
use common::*;
use serde_json::{json, Value};
use std::time::Instant;

/// Hours of movie with a cut every few seconds, and that many notes and words.
fn big(seconds: i64, clips: i64, notes: i64, words: i64) -> (Value, String, Value) {
    let mut m = movie();
    let n = seconds * 25 / clips;
    let list = m["clips"].as_array_mut().unwrap();
    list.retain(|c| c["track"] == "a1" || c["track"] == "a2");
    list.iter_mut().for_each(|c| c["n"] = json!(clips * n));
    list.extend((0..clips).map(|i| json!({"id": format!("c{i}"), "kind": "video", "track": "v1", "asset": SHOTS[i as usize % 10].1.replace('.', "-"), "name": format!("Scene {i}"), "at": i * n, "n": n, "src": 10, "speed": 1, "gain": 0})));
    for a in m["assets"].as_array_mut().unwrap() {
        a["duration"] = json!(seconds + 100);
    }
    let kinds = ["cut this", "- {b} cut this", "music is too loud", "this shot is too dark", "exposure +0.2 on this shot", "love this", "who is this?", "trim 5 frames off the end of this shot", "- {b} lower the music by 3 dB"];
    let text: Vec<String> = (0..notes).map(|i| {
        let at = i * (seconds - 10) / notes;
        let time = |s: i64| format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
        format!("{} {}", time(at), kinds[i as usize % kinds.len()].replace("{b}", &time(at + 2)))
    }).collect();
    let said: Vec<Value> = (0..words).map(|i| { let t = i as f64 * seconds as f64 / words as f64; let w = ["so", "we", "bake", "bread", "um"][i as usize % 5]; json!({"text": w, "start": t, "end": t + 0.2}) }).collect();
    (m, text.join("\n"), json!({"source": file("voice.wav"), "words": said}))
}

#[test]
fn long_movies_stay_quick() {
    for (seconds, clips, notes, words, limit) in [(600, 80, 60, 1500, 2.), (7200, 1500, 2000, 20_000, 10.), (4 * 3600, 5000, 20_000, 60_000, 60.)] {
        let (m, text, t) = big(seconds, clips, notes, words);
        let start = Instant::now();
        let r = run("review-notes", &json!({"movie": m, "notes": text, "transcript": t})).unwrap();
        let reading = start.elapsed().as_secs_f64();
        assert_eq!(r["counts"]["notes"], notes);
        let start = Instant::now();
        let done = run("apply-notes", &json!({"movie": m, "review": r, "approve": each(&r)}));
        let applying = start.elapsed().as_secs_f64();
        let count = done.unwrap()["applied"].as_array().unwrap().len();
        println!("{} min, {clips} clips, {notes} notes, {words} words: read {reading:.2} s, applied {applying:.2} s, {} ready, {} conflicts, {count} applied", seconds / 60, r["counts"]["ready"], r["counts"]["conflicts"]);
        assert!(reading < limit && applying < limit);
    }
}

fn whole_movie(notes: usize) -> f64 {
    let (m, _, _) = big(9000, 3000, 1, 1);
    let text: Vec<String> = (0..notes).map(|i| format!("Add 0.0{:03} saturation on the whole movie", i % 900 + 1)).collect();
    let start = Instant::now();
    let r = run("review-notes", &json!({"movie": m, "notes": text.join("\n")})).unwrap();
    let reading = start.elapsed().as_secs_f64();
    println!("3000 clips, {notes} color notes for the whole movie: read {reading:.2} s, {} ready, {} MB of JSON", r["counts"]["ready"], r.to_string().len() / 1_000_000);
    assert_eq!(r["counts"]["ready"], notes);
    reading
}

#[test]
fn many_notes_for_the_whole_movie_are_read() {
    assert!(whole_movie(500) < 30.);
}

#[test]
fn thousands_of_notes_for_the_whole_movie_are_quick() {
    assert!(whole_movie(2000) < 10.);
}

#[test]
fn thousands_of_cuts_beside_thousands_of_vague_notes_are_quick() {
    let notes: Vec<String> = (0..5000).map(|i| format!("frame {} to frame {} cut this", i, i + 1)).chain((0..5000).map(|_| "please see my notes on this".to_string())).collect();
    let start = Instant::now();
    let r = review(&notes.join("\n"));
    println!("5000 cuts and 5000 vague notes: {:.2} s, {} MB of JSON", start.elapsed().as_secs_f64(), r.to_string().len() >> 20);
    assert!(r["counts"]["ready"] == 5000 && r.to_string().len() < 20 << 20 && start.elapsed().as_secs() < 30);
}

#[test]
fn thousands_of_notes_that_take_back_others_are_quick() {
    let start = std::time::Instant::now();
    let list = |f: &dyn Fn(usize) -> String| (0..20_000).map(f).collect::<Vec<_>>().join("\n");
    let all = review(&list(&|i| if i % 2 == 0 { format!("0:{}-1:30 cut this", i / 2 % 50 + 10) } else { "Disregard all my notes".into() }));
    let unclear = review(&list(&|i| if i % 2 == 0 { "Remove shot 9".into() } else { "0:21 never mind".into() }));
    println!("20000 notes, half of them taking back others, read twice: {:.2} s", start.elapsed().as_secs_f64());
    assert_eq!((&all["counts"]["withdrawn"], &unclear["counts"]["questions"]), (&serde_json::json!(20_000), &serde_json::json!(10_000)));
    assert!(start.elapsed().as_secs() < 40);
}
