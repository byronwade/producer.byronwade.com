//! Approving everything makes no edit, whatever the notes say and whatever else was answered. Each edit says by itself what it does.
mod common;
use common::*;
use serde_json::{json, Value};

/// Every list of notes in the test sets, and every fourth one again with a note about words after it.
fn lists() -> Vec<String> {
    let sets = [
        include_str!("notes/takebacks.txt"), include_str!("notes/takebacks2.txt"), include_str!("notes/takebacks3.txt"), include_str!("notes/takebacks4.txt"), include_str!("notes/takebacks5.txt"),
        include_str!("notes/cancels.txt"), include_str!("notes/cancels2.txt"), include_str!("notes/cancels3.txt"), include_str!("notes/cancels4.txt"), include_str!("notes/cancels5.txt"),
        include_str!("notes/ordinary.txt"), include_str!("notes/ordinary2.txt"), include_str!("notes/ordinary3.txt"), include_str!("notes/twenty.txt"),
    ];
    let lists: Vec<String> = sets.iter().flat_map(|s| s.lines()).map(|l| l.split_once('|').map_or(l, |x| x.1).replace(" // ", "\n")).collect();
    let more: Vec<String> = lists.iter().step_by(4).map(|l| format!("{l}\n0:02 title should read \"Real bread\"")).collect();
    [lists, more].concat()
}

#[test]
fn approving_everything_makes_no_edit_and_lists_them_all() {
    let (mut runs, mut waited) = (0, 0);
    for (k, notes) in lists().into_iter().enumerate() {
        let first = review(&notes);
        let ids: Vec<(String, bool)> = first["proposals"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap().into(), p["edit"].is_object())).collect();
        // An answer to all notes but the edits, and in turn no answers or one of two to every note.
        let to = |say: &str, all: bool| ids.iter().filter(|i| all || !i.1).map(|i| (i.0.clone(), json!(say))).collect::<serde_json::Map<_, _>>().into();
        let tries: [Value; 2] = [to("yes", false), if k % 3 == 0 { json!({}) } else { to(["yes", "by 5 dB"][k % 2], true) }];
        for answers in tries {
            let r = media_notes::propose::job(std::path::Path::new(""), &json!({"movie": movie(), "notes": notes, "transcript": transcript(), "answers": answers})).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let done = run_in("apply-notes", dir.path(), &json!({"movie": movie(), "review": r, "approve": "all"})).unwrap();
            // Read from the saved movie, not from what the tool says about it.
            assert_eq!((read(&done["movie"]) == movie(), &done["applied"]), (true, &json!([])), "{answers} {notes}");
            let edits: Vec<&Value> = r["proposals"].as_array().unwrap().iter().filter(|p| p["edit"].is_object()).map(|p| &p["id"]).collect();
            assert_eq!(done["waiting"].as_array().unwrap().iter().map(|w| &w["id"]).collect::<Vec<_>>(), edits, "{answers} {notes}");
            (runs, waited) = (runs + 1, waited + edits.len());
        }
    }
    println!("{runs} answered lists: {waited} edits waited for their own yes, and none was made");
    assert!(runs > 1100 && waited > 1800);
}

#[test]
fn each_waiting_edit_shows_when_what_it_does_and_which_notes_may_cancel_it() {
    let r = review("Remove shot 5\n0:02 title should read \"How bread really works\"\n\u{1f44e}\nRemove shot 7\nSkip note 1");
    let p = &r["proposals"][0];
    let goes = "By itself, this takes 25 s out of the movie: Hands close-up. What only reaches into that time gets shorter";
    assert_eq!((&p["status"], &p["moment"]["timecode"]), (&json!("ready"), &json!("00:01:15:00")));
    assert_eq!(p["check"], json!({"time": "1:15 to 1:40", "goes": goes, "warnings": [], "notes": [4, 2], "more": 0, "unread_lines": [3]}));
    let dir = tempfile::tempdir().unwrap();
    let done = run_in("apply-notes", dir.path(), &json!({"movie": movie(), "review": r, "approve": "all"})).unwrap();
    assert_eq!((&done["applied"], [0, 1, 2].map(|i| &done["waiting"][i]["id"])), (&json!([]), [&json!("1"), &json!("2"), &json!("3")]));
    assert_eq!(done["waiting"][0]["check"], p["check"]);
    let report = std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("Waiting for its own yes") && report.contains(goes) && report.contains("Skip note 1"), "{report}");
    assert!(report.contains("The note says: Remove shot 5") && report.contains("Look at line 3, which was not read"), "{report}");
    // Its own id is what releases it, and later runs keep it.
    let one = run_in("apply-notes", &dir.path().join("one"), &json!({"change": done["change"], "approve": ["1"]})).unwrap();
    let all = run_in("apply-notes", &dir.path().join("all"), &json!({"change": one["change"], "approve": "all"})).unwrap();
    assert_eq!((&one["applied"], &all["applied"], &all["length_after"]), (&json!(["1"]), &json!(["1"]), &json!(7500 - 625)));
}

#[test]
fn the_notes_to_look_at_come_in_a_useful_order() {
    let seen = |notes: &str, k: usize| review(notes)["proposals"][k]["check"]["notes"].clone();
    // Notes that are no clean edit, then those at the same time, then the next one and the one above.
    assert_eq!(seen("Skip the next one\nRemove shot 5\nExposure +0.2 on shot 2\nExposure +0.2 on shot 3\nCorrection please\nThanks", 1), json!([5, 6, 3, 1]));
    let r = review("Thanks for this\nSkip the next one\nRemove shot 5");
    assert_eq!((&r["proposals"][2]["check"]["notes"], &r["proposals"][2]["check"]["more"]), (&json!([2]), &json!(1)));
    assert_eq!(seen("0:50-0:55 remove this\nmusic is odd\nExposure +0.2 on shot 9\n0:52 stays", 0), json!([2, 4]));
    // An edit inside another one is shown on both.
    let r = review("Remove shot 5\nExposure +0.2 on shot 2\nTrim the first 2 seconds of shot 5");
    assert_eq!((&r["proposals"][0]["check"]["notes"], &r["proposals"][2]["check"]["notes"]), (&json!([3, 2]), &json!([1])));
    // A note that needed an answer is still shown after it.
    let r = run("review-notes", &json!({"movie": movie(), "notes": "Remove shot 5\nExposure +0.2 on shot 2\nMusic too loud from 1:00 to 1:10", "answers": {"3": "by 5 dB"}})).unwrap();
    assert_eq!((&r["proposals"][2]["status"], &r["proposals"][0]["check"]["notes"]), (&json!("ready"), &json!([3, 2])));
    // Many other notes do not hide a take-back, in words the rules know or not.
    for (other, place) in [("Exposure +0.1 on shot 5\n", 0), ("please see my mail\n", 25)] {
        for back in ["Skip note 1", "Ignore my note about it"] {
            let r = review(&format!("Remove shot 5\n{}{back}", other.repeat(25)));
            let c = r["proposals"][0]["check"]["notes"].as_array().unwrap();
            assert!(c.iter().position(|n| *n == 27).is_some_and(|k| k <= place), "{back} {c:?}");
        }
    }
    // A long list is cut short and says so.
    let r = review(&format!("Remove shot 5\n{}", "please see my mail\n".repeat(80)));
    let c = &r["proposals"][0]["check"];
    assert_eq!((c["notes"].as_array().unwrap().len(), &c["more"]), (50, &json!(30)));
}

/// How many clicks a list takes: one for each edit.
#[test]
fn clicks_for_a_list_of_twenty_notes() {
    let clicks: Vec<usize> = include_str!("notes/twenty.txt").lines().map(|line| {
        let r = review(&line.replace(" // ", "\n"));
        assert_eq!(r["counts"]["notes"], 20, "{line}");
        let all = r["proposals"].as_array().unwrap();
        let edits: Vec<&Value> = all.iter().filter(|p| p["edit"].is_object()).collect();
        let shown = edits.iter().map(|p| p["check"]["notes"].as_array().unwrap().len()).sum::<usize>() as f64 / edits.len() as f64;
        println!("{} clicks. {} open questions besides. {shown:.1} notes shown beside each edit", edits.len(), all.iter().filter(|p| p["status"] == "question").count());
        edits.len()
    }).collect();
    assert_eq!(clicks, [10, 10, 6, 19, 20]);
}

/// Runs of apply-notes, each in a folder of its own.
fn runs() -> impl Fn(Value) -> Result<Value, String> {
    let (dir, count) = (tempfile::tempdir().unwrap(), std::cell::Cell::new(0));
    move |config| {
        count.set(count.get() + 1);
        run_in("apply-notes", &dir.path().join(count.get().to_string()), &config)
    }
}

/// The title at 0:14 as a card that fills the frame, with a background this solid.
fn card(background: Value) -> Value {
    let mut m = movie();
    for (k, v) in [("x", json!(0)), ("y", json!(0)), ("w", json!(1920)), ("h", json!(1080)), ("text", json!("Chapter one")), ("background", json!("#000000")), ("backgroundOpacity", background)] {
        set(&mut m, "clips", "lower1", k, v);
    }
    m
}
const HIDES: &str = ". There is a background, which can hide what is behind it";
const FIT: &str = "Words that do not fit are cut off";
/// Words that are there at the same time.
fn there(list: &str) -> String {
    format!(". In that time there is also {list}. These can hide each other")
}
/// The captions at 0:31 and 0:34.
const BOTH: &str = "the caption \u{201c}We recieve the flour at dawn\u{201d}, the caption \u{201c}and then we let it rest\u{201d}";

#[test]
fn new_and_longer_titles_and_captions_wait_and_say_what_they_do() {
    let longer = |seconds: i64, what: &str, more: String| format!("By itself, this stays {seconds} s longer: the {what}{more}");
    let new = |kind: &str, more: String| format!("By itself, a new {kind} is there for 4 s. {FIT}{more}");
    let works = "title \u{201c}How bread works\u{201d}";
    for (m, note, time, goes) in [
        (card(json!(1)), "0:15 hold the title 40 seconds longer", "0:14 to 0:58", longer(40, "title \u{201c}Chapter one\u{201d}", format!("{HIDES}{}", there(BOTH)))),
        (card(json!(0)), "0:15 hold the title 40 seconds longer", "0:14 to 0:58", longer(40, "title \u{201c}Chapter one\u{201d}", there(BOTH))),
        (movie(), "0:32 hold the caption 2 seconds longer", "0:31 to 0:36", longer(2, "caption \u{201c}We recieve the flour at dawn\u{201d}", format!("{HIDES}{}", there("the caption \u{201c}and then we let it rest\u{201d} on the same track")))),
        (movie(), "2:31 hold the caption 2 seconds longer", "2:30 to 2:35", longer(2, "caption \u{201c}Its the best part of the day\u{201d}", HIDES.into())),
        // The next title starts at 0:14.
        (movie(), "0:05 hold the title 7 seconds longer", "0:02 to 0:14", longer(7, works, String::new())),
        (movie(), "0:05 hold the title 8 seconds longer", "0:02 to 0:15", longer(8, works, there("the title \u{201c}Jayne Baker\u{201d} on the same track"))),
        // The movie ends at 5:00.
        (movie(), "4:55 hold the title 2 seconds longer", "4:52 to 5:00", longer(2, "title \u{201c}Thanks for wathcing\u{201d}", String::new())),
        (movie(), "4:55 hold the title 1 minute longer", "4:52 to 5:58", longer(60, "title \u{201c}Thanks for wathcing\u{201d}", ". The movie gets longer, from 5:00 to 5:58".into())),
        (movie(), "Add a caption \"Fresh bread\" at 1:00", "1:00 to 1:04", new("caption", HIDES.into())),
        (movie(), "Add a title \"Part two\" at 2:00", "2:00 to 2:04", new("title", String::new())),
        // Over a title, and behind the background of two captions.
        (movie(), "Add a title \"Part two\" at 0:03", "0:03 to 0:07", new("title", there(&format!("the {works}")))),
        (movie(), "Add a caption \"Fresh bread\" at 0:32", "0:32 to 0:36", new("caption", format!("{HIDES}{}", there(BOTH)))),
    ] {
        waits(&m, note, &goes);
        assert_eq!(review_of(&m, note)["proposals"][0]["check"]["time"], time, "{note}");
    }
}

/// The whole sentence about a longer or new title, written again from the movie that comes out.
#[test]
fn what_is_said_about_a_title_is_what_the_new_movie_shows() {
    let (mut runs, mut said) = (0, [0; 4]);
    for background in [Value::Null, json!(0), json!(0.01), json!(1)] {
        let all = ["title1", "lower1", "endcard", "cap1", "cap2", "cap3"];
        let mut m = movie();
        for id in all.iter().filter(|_| !background.is_null()) {
            set(&mut m, "clips", id, "backgroundOpacity", background.clone());
        }
        let longer = all.iter().map(|id| json!([id])).chain([json!(["lower1", "cap2"]), json!(["endcard", "cap1", "title1"])]).flat_map(|c| [1, 50, 174, 175, 176, 1000, 7000].map(|by| ("0:15 hold the title 1 second longer", json!({"clips": c, "by": by}))));
        let new = ["title", "caption"].into_iter().flat_map(|k| [(0, 1), (400, 100), (800, 5000), (7475, 25), (7475, 26), (7499, 9000)].map(|(from, n)| ("Add a title \"Part two\" at 2:00", json!({"kind": k, "from": from, "frames": n}))));
        for (note, values) in longer.chain(new) {
            let (_, done, report) = go(&m, note, json!({"approve": ["1"], "adjust": {"1": values}}));
            let clips = done["movie"]["clips"].as_array().unwrap();
            let span = |c: &Value| (c["at"].as_i64().unwrap(), c["at"].as_i64().unwrap() + c["n"].as_i64().unwrap());
            let old = |id: &Value| m["clips"].as_array().unwrap().iter().find(|o| o["id"] == *id);
            let name = |c: &Value| format!("the {} \u{201c}{}\u{201d}", c["kind"].as_str().unwrap(), c["text"].as_str().unwrap());
            // The clips of this edit, each with the time that it did not have before.
            let more: Vec<(&Value, (i64, i64))> = match values["clips"].as_array() {
                Some(ids) => ids.iter().map(|id| clips.iter().find(|c| c["id"] == *id).unwrap()).map(|c| (c, (span(old(&c["id"]).unwrap()).1, span(c).1))).collect(),
                None => clips.iter().filter(|c| old(&c["id"]).is_none()).map(|c| (c, span(c))).collect(),
            };
            let few = |l: Vec<String>| if l.len() > 3 { format!("{} and {} more", l[..3].join(", "), l.len() - 3) } else { l.join(", ") };
            // Each other clip with words once, in the order of the movie.
            let mut others: Vec<(&Value, String)> = Vec::new();
            for (c, t) in &more {
                for o in clips.iter().filter(|o| !o["text"].is_null() && o["id"] != c["id"]) {
                    let was = old(&o["id"]).map(&span);
                    if was.is_some_and(|w| w.0 < t.1 && t.0 < w.1) && !others.iter().any(|x| x.0 == o) {
                        others.push((o, name(o) + if o["track"] == c["track"] { " on the same track" } else { "" }));
                    }
                }
            }
            let hides = more.iter().any(|(c, _)| c["backgroundOpacity"].as_f64().unwrap_or(if c["kind"] == "caption" { 0.72 } else { 0. }) > 0.);
            let length = |name: &str| report.split(&format!("Length {name}: ")).nth(1).unwrap().lines().next().unwrap().to_string();
            let grows = done["length_after"].as_i64() > done["length_before"].as_i64();
            let seconds = (more[0].1.1 - more[0].1.0) as f64 / 25.;
            let mut want = match more[0].0 {
                c if values["clips"].is_null() => format!("By itself, a new {} is there for {seconds} s. {FIT}", c["kind"].as_str().unwrap()),
                _ => format!("By itself, this stays {seconds} s longer: {}", few(more.iter().map(|x| name(x.0)).collect())),
            };
            let (tracks, many) = (others.iter().any(|x| x.1.ends_with("same track")), !others.is_empty());
            want += if hides { HIDES } else { "" };
            want += &if many { there(&few(others.into_iter().map(|x| x.1).collect())) } else { String::new() };
            want += &if grows { format!(". The movie gets longer, from {} to {}", length("before"), length("after")) } else { String::new() };
            assert_eq!(done["changes"][0]["goes"], want, "{values} {background}");
            for (k, fact) in [hides, many, tracks, grows].into_iter().enumerate() {
                said[k] += fact as usize;
            }
            runs += 1;
        }
    }
    println!("{runs} longer or new titles: {} with a background, {} beside other words, {} of them on the same track, {} past the end", said[0], said[1], said[2], said[3]);
    assert!(runs == 272 && said.iter().all(|n| (40..260).contains(n)));
}

#[test]
fn a_title_or_sound_that_moves_says_that_it_makes_no_room_and_when_the_movie_gets_longer() {
    let m = movie();
    waits(&m, "start the music 2 seconds later", "By itself, the time of music.wav changes. Nothing else moves out of its way. The movie gets longer, from 5:00 to 5:02");
    waits(&m, "Move the title at 4:53 five seconds later", "By itself, the time of the title \u{201c}Thanks for wathcing\u{201d} changes. Nothing else moves out of its way. The movie gets longer, from 5:00 to 5:03");
    waits(&m, "Move the title at 0:02 one second later", "By itself, the time of the title \u{201c}How bread works\u{201d} changes. Nothing else moves out of its way");
}

/// The same for a longer shot. It grows by all that was asked and the movie by no more, and all that played still plays.
#[test]
fn what_is_said_about_a_longer_shot_is_what_the_new_movie_shows() {
    let plays = |m: &Value| -> std::collections::BTreeSet<(String, i64)> {
        m["clips"].as_array().unwrap().iter().flat_map(|c| {
            let first = (c["src"].as_f64().unwrap() * 25.).round() as i64;
            let what = format!("{} {}", c["track"], if c["asset"].is_null() { &c["text"] } else { &c["asset"] });
            (first..first + c["n"].as_i64().unwrap()).map(move |f| (what.clone(), f))
        }).collect()
    };
    let without = |ids: &[&str]| { let mut m = movie(); m["clips"].as_array_mut().unwrap().retain(|c| !ids.iter().any(|i| c["id"] == *i)); m };
    let mut room = without(&["voice"]);
    set(&mut room, "assets", "music-wav", "duration", json!(400));
    // No sound, music that is recorded to the end of the movie and past it, and music that plays on after the last picture.
    let movies = [without(&["voice", "music"]), without(&["voice"]), room, without(&["voice", "shot10", "endcard"])];
    let (mut grown, mut less) = (0, 0);
    for m in &movies {
        let old = plays(m);
        for (shot, edge, seconds) in (1..=9).flat_map(|s| [("start", 1), ("start", 10), ("end", 1), ("end", 7), ("end", 30)].map(|(e, n)| (s, e, n))) {
            let by = |approve: Value| go(m, &format!("Hold shot {shot} 1 second longer"), json!({"adjust": {"1": {"edge": edge, "frames": seconds * 25}}, "approve": approve})).1;
            let (held, done) = (by(json!("all")), by(json!(["1"])));
            // Music that plays past this edge plays on through the added time, so its recording can run out.
            let music = m["clips"].as_array().unwrap().iter().any(|c| c["id"] == "music") && (shot, edge) != (1, "start");
            let early = if music { ". This can end early: music.wav" } else { "" };
            let said = format!("By itself, this gets {seconds} s longer: {}{early}. The movie can get longer, from 5:00 up to 5:{seconds:02}", SHOTS[shot - 1].0);
            assert_eq!((&held["applied"], &held["movie"]), (&json!([]), m));
            assert_eq!((&held["waiting"][0]["check"]["goes"], &done["changes"][0]["goes"]), (&json!(said), &json!(said)));
            let length = |m: &Value| m["clips"].as_array().unwrap().iter().find(|c| c["id"] == format!("shot{shot}")).unwrap()["n"].as_i64().unwrap();
            assert_eq!(length(&done["movie"]), length(m) + seconds * 25, "{said}");
            let more = done["length_after"].as_i64().unwrap() - 7500;
            assert!((0..=seconds * 25).contains(&more) && old.is_subset(&plays(&done["movie"])), "{said}: {more}");
            (grown, less) = (grown + (more == seconds * 25) as usize, less + (more < seconds * 25) as usize);
        }
    }
    println!("180 longer shots: {grown} made the movie longer by as much, {less} by less");
    assert!(grown + less == 180 && grown > 100 && less > 20);
}

#[test]
fn a_title_that_covers_the_picture_never_gets_longer_without_a_new_yes() {
    let (m, next) = (card(json!(1)), runs());
    let first = next(json!({"movie": m, "review": review_of(&m, "0:15 hold the title 1 second longer"), "approve": ["1"]})).unwrap();
    let mut change = first["change"].clone();
    for seconds in [40, 80, 81] {
        let goes = format!("By itself, this stays {seconds} s longer: the title \u{201c}Chapter one\u{201d}{HIDES}{}", there(BOTH));
        let mut held = Value::Null;
        for approve in [Value::Null, json!([]), json!("all")] {
            held = next(json!({"change": change, "adjust": {"1": {"by": seconds * 25}}, "approve": approve})).unwrap();
            assert_eq!((&held["applied"], read(&held["movie"]) == m), (&json!([]), true), "{seconds} {approve}");
            let w = &held["waiting"][0];
            assert_eq!((&w["was_approved"], &w["check"]["goes"]), (&json!(true), &json!(goes)));
            let report = std::fs::read_to_string(held["report"].as_str().unwrap()).unwrap();
            assert!(report.contains(&format!("What it does: {goes}\n")) && report.contains("until it gets a new yes"), "{report}");
        }
        let yes = next(json!({"change": held["change"], "approve": ["1"]})).unwrap();
        let title = read(&yes["movie"])["clips"].as_array().unwrap().iter().find(|c| c["id"] == "lower1").unwrap().clone();
        assert_eq!((&yes["applied"], &title["n"]), (&json!(["1"]), &json!(100 + seconds * 25)));
        change = yes["change"].clone();
    }
}

#[test]
fn longer_words_wait_and_say_that_they_can_be_cut_off() {
    let (m, words) = (card(json!(1)), ["many more words"; 40].join(" "));
    let note = format!("0:15 title should read \"{words}\"");
    waits(&m, &note, &format!("By itself, this changes only the words. {FIT}"));
    // The background is as large as the clip, however many words are in it.
    let (_, done, _) = go(&m, &note, json!({"approve": ["1"]}));
    let mut want = m.clone();
    set(&mut want, "clips", "lower1", "text", json!(words));
    assert_eq!(done["movie"], want);
}

#[test]
fn a_run_that_stops_names_the_note() {
    let next = runs();
    // The first line makes two edits. The number is the one that the report shows.
    let (notes, ids) = ("Remove shot 9. Also exposure +0.2 on shot 2\n0:15 hold the title 1 second longer\nExposure +0.2 on shot 3", json!(["1a", "1b", "2", "3"]));
    let first = next(json!({"movie": movie(), "review": review(notes), "approve": ids})).unwrap();
    assert!(std::fs::read_to_string(first["report"].as_str().unwrap()).unwrap().contains("\nNote 1b: Change exposure"));
    for (edit, why) in [
        (json!({"op": "lengthen", "clips": ["shot1"], "by": 25}), "Only a title or caption can be kept on screen longer or shorter"),
        (json!({"op": "lengthen", "clips": ["nobody"], "by": 25}), "That clip is not in this movie"),
        (json!({"op": "lengthen", "clips": ["lower1"]}), "This edit needs a usable \u{201c}by\u{201d}"),
        (json!({"op": "widen"}), "This edit is not one that notes can make"),
    ] {
        let (never, why) = (format!("Nothing, because this cannot be made. {why}"), Err(format!("Note 1b: {why}")));
        // As an earlier build saved it.
        let mut old = read(&first["change"]);
        old["review"]["proposals"][1]["edit"] = edit.clone();
        for more in [json!({}), json!({"approve": []}), json!({"approve": "all"}), json!({"undo": ["1a"]})] {
            let mut config = json!({"change": old});
            config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            assert_eq!(next(config), why, "{edit} {more}");
        }
        let mut bad = review(notes);
        bad["proposals"][1]["edit"] = edit;
        assert_eq!(next(json!({"movie": movie(), "review": bad, "approve": ids})), why);
        // "All" does not make it, so nothing stops. What waits says why it never can be made.
        if bad["proposals"][1]["edit"]["by"] == 25 {
            let left = next(json!({"movie": movie(), "review": bad, "approve": "all"})).unwrap();
            assert_eq!((&left["waiting"][1]["check"]["goes"], read(&left["movie"]) == movie()), (&json!(never), true));
        }
    }
    // A wrong value by hand.
    assert_eq!(next(json!({"change": first["change"], "adjust": {"2": {"by": "long"}}})), Err("Note 2: This edit needs a usable \u{201c}by\u{201d}".to_string()));
}

#[test]
fn every_change_of_volume_needs_its_own_yes_and_says_what_it_can_do() {
    let plain = movie();
    let with = |gain: i64| { let mut m = movie(); set(&mut m, "clips", "music", "gain", json!(gain)); m };
    // The music starts at 0:20, in the middle of the stretch.
    let mut late = movie();
    set(&mut late, "clips", "music", "at", json!(500));
    set(&mut late, "clips", "music", "n", json!(7000));
    let says = |how: &str, name: &str| format!("By itself, up to 20 s of sound {how}: {name}. What can still be heard then depends on the sound. The first and last 3 frames can differ");
    let quieter = |db: &str, name: &str| says(&format!("gets up to {db} dB quieter"), name);
    let louder = |db: &str, name: &str| says(&format!("gets up to {db} dB louder"), name);
    for (m, note, says) in [
        (&plain, "Lower the voice by 1 dB from 0:10 to 0:30", quieter("1", "voice.wav")),
        (&plain, "Lower the voice by 20 dB from 0:10 to 0:30", quieter("20", "voice.wav")),
        (&plain, "Raise the voice by 1 dB from 0:10 to 0:30", louder("1", "voice.wav")),
        (&plain, "Raise the music by 18 dB from 0:10 to 0:30", louder("18", "music.wav")),
        (&with(-40), "Raise the music by 30 dB from 0:10 to 0:30", louder("30", "music.wav")),
        (&late, "Lower the music by 2.5 dB from 0:10 to 0:30", quieter("2.5", "music.wav")),
        // These stop at -60 dB, the lowest there is.
        (&plain, "Lower the voice by 78 dB from 0:10 to 0:30", quieter("78", "voice.wav")),
        (&with(-20), "Lower the music by 50 dB from 0:10 to 0:30", quieter("50", "music.wav")),
        (&late, "Mute the music from 0:10 to 0:30", says("is turned all the way down", "music.wav")),
    ] {
        waits(m, note, &says);
    }
}

#[test]
fn a_yes_to_a_replaced_shot_names_everything_that_goes_and_that_the_settings_stay() {
    // Shot 5 is Hands close-up, 25 s long.
    let sound = json!([{"channels": 2}]);
    let make = |old: bool, new: bool| {
        let mut m = movie();
        if old { set(&mut m, "assets", "hands-mp4", "audio", sound.clone()); }
        if new { set(&mut m, "assets", "take2-mp4", "audio", sound.clone()); }
        m
    };
    let mut muted = make(true, true);
    set(&mut muted, "clips", "shot5", "mute", json!(true));
    let mut rich = make(true, false);
    let kept = [("speed", json!(0.5)), ("grade", json!({"exposure": 0.3})), ("x", json!(100)), ("gain", json!(-6)), ("keys", json!({"gain": [{"frame": 0, "value": -6}, {"frame": 9, "value": 0}]}))];
    for (key, value) in [("crop", json!({"x": 0.1, "y": 0, "w": 0.9, "h": 1})), ("reverse", json!(true))].iter().chain(&kept) {
        set(&mut rich, "clips", "shot5", key, value.clone());
    }
    let says = |out: &str, sound: &str| format!("By itself, this takes out Hands close-up{out}. take2.mp4 plays in its place {sound}, and keeps the settings that were there, such as speed, color, position and volume. Sound in a clip of its own stays as it is");
    let (quiet, loud) = ("without sound", "with its own sound");
    for (m, want) in [
        (make(true, false), says(", its 25 s of sound", quiet)),
        (make(true, true), says(", its 25 s of sound", loud)),
        (make(false, false), says("", quiet)),
        (make(false, true), says("", loud)),
        (muted, says("", quiet)),
        (rich, says(", its 25 s of sound, its crop, its backward play", quiet)),
    ] {
        let (r, held, before) = go(&m, "Replace shot 5 with take2.mp4", json!({"approve": "all"}));
        assert_eq!((&r["proposals"][0]["check"]["goes"], &held["waiting"][0]["check"]["goes"]), (&json!(want), &json!(want)));
        let (_, done, after) = go(&m, "Replace shot 5 with take2.mp4", json!({"approve": ["1"]}));
        assert_eq!((&done["applied"], &done["changes"][0]["goes"]), (&json!(["1"]), &json!(want)));
        let line = format!("What it does: {want}\n");
        assert!(before.contains(&line) && after.contains(&line), "{before}\n{after}");
        let clip = done["movie"]["clips"].as_array().unwrap().iter().find(|c| c["id"] == "shot5").unwrap();
        assert!(clip["asset"] == "take2-mp4" && clip["crop"].is_null() && clip["reverse"].is_null(), "{clip}");
        let old = m["clips"].as_array().unwrap().iter().find(|c| c["id"] == "shot5").unwrap();
        assert!(kept.iter().all(|(key, _)| clip[key] == old[key]), "{clip}");
        let others = |m: &Value| m["clips"].as_array().unwrap().iter().filter(|c| c["id"] != "shot5").cloned().collect::<Vec<_>>();
        assert_eq!(others(&done["movie"]), others(&m));
    }
}

#[test]
fn a_cut_names_everything_that_goes_completely() {
    const REST: &str = "What only reaches into that time gets shorter";
    for (notes, answers) in [("Remove shot 1", json!({})), ("0:03 cut this shot?", json!({"1": "remove shot 1"}))] {
        let r = run("review-notes", &json!({"movie": movie(), "notes": notes, "answers": answers})).unwrap();
        assert_eq!(r["proposals"][0]["check"]["goes"], format!("By itself, this takes 12 s out of the movie: Drone city. This goes completely: the title \u{201c}How bread works\u{201d}. {REST}"), "{}", r["proposals"][0]);
    }
    // A title that is only cut into stays, and many are counted.
    assert_eq!(one("0:01-0:05 cut this")["check"]["goes"], format!("By itself, this takes 4 s out of the movie: Drone city. {REST}"));
    let mut m = movie();
    let title = m["clips"].as_array().unwrap().iter().find(|c| c["id"] == "title1").unwrap().clone();
    for i in 0..4 {
        let mut t = title.clone();
        (t["id"], t["at"], t["n"]) = (json!(format!("extra{i}")), json!(200 + i * 20), json!(10));
        m["clips"].as_array_mut().unwrap().push(t);
    }
    assert!(review_of(&m, "Remove shot 1")["proposals"][0]["check"]["goes"].as_str().unwrap().ends_with(&format!(" and 2 more. {REST}")));
    // A sound that plays only in that time, also when it fills it, and one that reaches out of it.
    let mut m = movie();
    m["tracks"].as_array_mut().unwrap().push(json!({"id": "a3", "name": "Effects", "role": "sound"}));
    m["assets"].as_array_mut().unwrap().extend(["horn", "steam"].map(|n| json!({"id": n, "kind": "audio", "name": format!("{n}.wav"), "duration": 30, "audio": [{"channels": 2}]})));
    m["clips"].as_array_mut().unwrap().extend([("horn", 1275, 100), ("steam", 1350, 100)].map(|(id, at, n)| json!({"id": id, "kind": "audio", "track": "a3", "asset": id, "at": at, "n": n, "src": 0, "speed": 1, "gain": 0})));
    for (note, long) in [("0:50-0:56 cut this", 6), ("0:51-0:55 cut this", 4)] {
        waits(&m, note, &format!("By itself, this takes {long} s out of the movie: Interview A. This goes completely: horn.wav. {REST}"));
        let (_, done, _) = go(&m, note, json!({"approve": ["1"]}));
        let left: Vec<&Value> = done["movie"]["clips"].as_array().unwrap().iter().map(|c| &c["id"]).collect();
        let gone: Vec<&Value> = m["clips"].as_array().unwrap().iter().map(|c| &c["id"]).filter(|id| !left.contains(id)).collect();
        assert_eq!(gone, [&json!("horn")]);
    }
}

#[test]
fn warnings_reach_everything_a_person_reads() {
    // The cut starts inside the first word of a line, and the move cuts the voice.
    for (note, warning) in [("0:50.1 to 0:55 cut this", "falls inside the word"), ("Move shot 9 before shot 6", "will be cut with them")] {
        let (r, held, before) = go(&movie(), note, json!({"approve": "all"}));
        let list = &r["proposals"][0]["warnings"];
        assert!(list[0].as_str().is_some_and(|w| w.contains(warning)), "{note}: {}", r["proposals"][0]);
        let (_, done, after) = go(&movie(), note, json!({"approve": ["1"]}));
        assert!([&r["proposals"][0]["check"]["warnings"], &held["waiting"][0]["check"]["warnings"], &done["changes"][0]["warnings"]].iter().all(|w| *w == list), "{note}");
        let line = format!("Warning: {}\n", list[0].as_str().unwrap());
        assert!(before.contains(&line) && after.contains(&line), "{before}\n{after}");
    }
    // After a change by hand, a warning says that it is about the edit from before.
    let (_, held, _) = go(&movie(), "0:50.1 to 0:55 cut this", json!({"approve": "all", "adjust": {"1": {"from": 1300}}}));
    let c = &held["waiting"][0]["check"];
    assert!(c["warnings"][0].as_str().unwrap().starts_with("Before the change by hand: The cut at") && c["goes"].as_str().unwrap().starts_with("By itself, this takes 3 s out of the movie"), "{c}");
}

#[test]
fn every_change_of_color_needs_its_own_yes_and_says_what_it_can_hide() {
    let with = |grades: &[(&str, Value)]| { let mut m = movie(); for (id, g) in grades { set(&mut m, "clips", id, "grade", g.clone()); } m };
    let plain = movie();
    let sets = |field: &str, names: &str, now: &str, was: &str, then: &str| format!("By itself, this sets {field} of {names} to {now}. It was {was} before. {then}");
    const SEE: &str = "What can still be seen then depends on the picture";
    const FLAT: &str = "At -1 the picture is one flat color";
    let hands = |field: &str, was: &str, now: &str| sets(field, "Hands close-up", now, was, SEE);
    let flat = |was: &str| sets("contrast", "Hands close-up", "-1", was, FLAT);
    let gray = |was: &str| sets("saturation", "Hands close-up", "-1", was, "At -1 no recorded color is left");
    let whole = "Drone city, Interview A, Kitchen wide and 7 more";
    for (m, note, says) in [
        // This one turns a dark shot black.
        (&plain, "Contrast +0.5 on shot 5", hands("contrast", "0", "0.5")),
        (&plain, "Contrast -0.1 on shot 5", hands("contrast", "0", "-0.1")),
        (&plain, "Contrast -1 on shot 5", flat("0")),
        (&plain, "Shot 5 needs less contrast, take it down 1", flat("0")),
        (&plain, "Reduce the contrast by 1 on shot 5", flat("0")),
        (&plain, "Set contrast to -1 on shot 5", flat("0")),
        (&plain, "Contrast -0.95 on shot 5", hands("contrast", "0", "-0.95")),
        (&plain, "Saturation -1 on shot 5", gray("0")),
        (&plain, "Saturation +2 on shot 5", hands("saturation", "0", "2")),
        (&plain, "Exposure -0.1 on shot 5", hands("exposure", "0", "-0.1")),
        (&plain, "Exposure +2 on shot 5", hands("exposure", "0", "2")),
        (&plain, "Tint -1 on shot 5", hands("tint", "0", "-1")),
        // The result counts, and not only the step.
        (&with(&[("shot5", json!({"contrast": -0.8}))]), "Contrast -0.2 on shot 5", flat("-0.8")),
        (&with(&[("shot5", json!({"contrast": 1}))]), "Set contrast to -1 on shot 5", flat("1")),
        (&with(&[("shot5", json!({"saturation": 2}))]), "Set saturation to -1 on shot 5", gray("2")),
        // A step back can hide the picture too, when another setting is not neutral.
        (&with(&[("shot5", json!({"contrast": 0.5, "exposure": 0.5}))]), "Set exposure to 0 on shot 5", hands("exposure", "0.5", "0")),
        // Many clips, and one of them is enough.
        (&plain, "Contrast -0.4 on the whole movie", sets("contrast", whole, "-0.4", "0", SEE)),
        (&with(&[("shot2", json!({"contrast": -0.7})), ("shot5", json!({"contrast": 0.7}))]), "Set contrast to -0.6 on the whole movie", sets("contrast", whole, "-0.6", "between -0.7 and 0.7", SEE)),
        (&with(&[("shot5", json!({"contrast": -0.6}))]), "Contrast -0.4 on the whole movie", sets("contrast", whole, "between -1 and -0.4", "between -0.6 and 0", FLAT)),
    ] {
        waits(m, note, &says);
    }
    // It can have that value already. Then both numbers are the same, and so is the movie.
    let there = with(&[("shot5", json!({"exposure": 0.4}))]);
    let (r, done, _) = go(&there, "Set exposure to 0.4 on shot 5", json!({"approve": ["1"]}));
    let says = json!(hands("exposure", "0.4", "0.4"));
    assert_eq!((&r["proposals"][0]["check"]["goes"], &done["changes"][0]["goes"], &done["movie"]), (&says, &says, &there));
}

#[test]
fn an_approved_edit_that_is_changed_by_hand_needs_a_new_yes() {
    let run = runs();
    let notes = "Lower the music by 6 dB from 0:10 to 0:30\nContrast -0.1 on shot 5\n0:50-0:52 cut this\nExposure +0.2 on shot 9\n2:31 hold the caption 1 second longer\nAdd a title \"Part two\" at 3:00\n0:32 caption should read \"Fresh flour\"";
    let all = ["1", "2", "3", "4", "5", "6", "7"];
    let next = |config: Value| run(config).unwrap();
    let first = next(json!({"movie": movie(), "review": review(notes), "approve": all}));
    assert_eq!((&first["applied"], &first["waiting"]), (&json!(all), &json!([])));
    let sound = |how: &str| format!("By itself, up to 20 s of sound {how}: music.wav. What can still be heard then depends on the sound. The first and last 3 frames can differ");
    let contrast = |now: &str, then: &str| format!("By itself, this sets contrast of Hands close-up to {now}. It was 0 before. {then}");
    let words = format!("By itself, this changes only the words. {FIT}");
    for (id, values, goes) in [
        ("5", json!({"by": 1000}), format!("By itself, this stays 40 s longer: the caption \u{201c}Its the best part of the day\u{201d}{HIDES}")),
        ("6", json!({"frames": 3500}), format!("By itself, a new title is there for 140 s. {FIT}{}. The movie gets longer, from 5:00 to 5:20", there("the title \u{201c}Thanks for wathcing\u{201d}"))),
        ("1", json!({"db": -60}), sound("gets up to 60 dB quieter")),
        ("1", json!({"db": null}), sound("is turned all the way down")),
        ("1", json!({"db": 3}), sound("gets up to 3 dB louder")),
        // Less than before, but not what the yes was for.
        ("1", json!({"db": -1}), sound("gets up to 1 dB quieter")),
        ("2", json!({"value": -1}), contrast("-1", "At -1 the picture is one flat color")),
        ("2", json!({"value": 0.5}), contrast("0.5", "What can still be seen then depends on the picture")),
        // The yes was for two seconds.
        ("3", json!({"to": 1500}), "By itself, this takes 10 s out of the movie: Interview A. What only reaches into that time gets shorter".into()),
        // Other words, and the same words on another caption.
        ("7", json!({"text": "Flour"}), words.clone()),
        ("7", json!({"clip": "cap2"}), words),
    ] {
        let rest: Vec<&str> = all.into_iter().filter(|i| *i != id).collect();
        let without = next(json!({"change": first["change"], "undo": [id]}));
        for approve in [Value::Null, json!([]), json!("all"), json!(["4"])] {
            let r = next(json!({"change": first["change"], "movie": first["movie"], "adjust": {id: values}, "approve": approve}));
            assert_eq!(r["applied"], json!(rest), "{id} {values} {approve}");
            assert_eq!(read(&r["movie"]), read(&without["movie"]), "{id} {values} {approve}");
            let w = r["waiting"].as_array().unwrap();
            assert_eq!((w.len(), &w[0]["id"], &w[0]["was_approved"], &w[0]["check"]["goes"]), (1, &json!(id), &json!(true), &json!(goes)), "{approve}");
            let report = std::fs::read_to_string(r["report"].as_str().unwrap()).unwrap();
            assert!(report.contains(&goes) && report.contains("until it gets a new yes"), "{report}");
            // It stays out in later runs, until its own id comes.
            let later = next(json!({"change": r["change"], "approve": "all"}));
            assert_eq!((&later["applied"], &later["waiting"][0]["id"]), (&json!(rest), &json!(id)));
            let yes = next(json!({"change": later["change"], "approve": [id]}));
            assert_eq!((&yes["applied"], &yes["waiting"]), (&json!(all), &json!([])));
        }
        // The new values and the new yes can come together.
        let yes = next(json!({"change": first["change"], "adjust": {id: values}, "approve": [id]}));
        assert_eq!((&yes["applied"], &yes["waiting"]), (&json!(all), &json!([])));
        let gone = next(json!({"change": first["change"], "adjust": {id: values}, "undo": [id]}));
        assert_eq!((&gone["applied"], &gone["waiting"]), (&json!(rest), &json!([])));
    }
    // An edit that gets the values it had stays approved.
    for (id, values) in [("3", json!({"from": 1250, "to": 1300})), ("1", json!({})), ("7", json!({"text": "Fresh flour"}))] {
        let r = next(json!({"change": first["change"], "adjust": {id: values}}));
        assert_eq!((&r["applied"], &r["waiting"], read(&r["movie"])), (&json!(all), &json!([]), read(&first["movie"])), "{id} {values}");
    }
}

#[test]
fn only_titles_and_captions_can_be_made_longer_this_way() {
    // A second picture track above the first, with four seconds of other picture and a still.
    let mut m = movie();
    let shot = |id: &str, kind: &str, at: i64| json!({"id": id, "kind": kind, "track": "v2", "asset": "drone-mp4", "at": at, "n": 100, "src": 10, "speed": 1, "gain": 0});
    m["tracks"].as_array_mut().unwrap().insert(1, json!({"id": "v2", "name": "B-roll", "role": "picture"}));
    m["clips"].as_array_mut().unwrap().extend([shot("broll", "video", 500), shot("still", "image", 3000)]);
    let next = runs();
    let r = review_of(&m, "0:15 hold the title 1 second longer");
    let first = next(json!({"movie": m, "review": r, "approve": ["1"]})).unwrap();
    assert_eq!((&r["proposals"][0]["edit"], &first["applied"]), (&json!({"op": "lengthen", "clips": ["lower1"], "by": 25}), &json!(["1"])));
    let why = Err("Note 1: Only a title or caption can be kept on screen longer or shorter".to_string());
    for clips in [json!(["broll"]), json!(["still"]), json!(["shot1"]), json!(["voice"]), json!(["lower1", "broll"]), json!(["broll", "lower1"])] {
        for by in [1000, 1, -1, -50] {
            for approve in [Value::Null, json!("all"), json!(["1"])] {
                let values = json!({"1": {"clips": clips, "by": by}});
                assert_eq!(next(json!({"change": first["change"], "adjust": values, "approve": approve})), why, "{values} {approve}");
                assert_eq!(next(json!({"movie": m, "review": r, "adjust": values, "approve": approve})), why, "{values} {approve}");
            }
        }
    }
    // A review or a change file that already holds such an edit cannot make it, and it can still be undone. "All" leaves it out.
    let edit = json!({"op": "lengthen", "clips": ["broll"], "by": 1000});
    let mut bad = r.clone();
    bad["proposals"][0]["edit"] = edit.clone();
    assert_eq!(next(json!({"movie": m, "review": bad, "approve": ["1"]})), why);
    let left = next(json!({"movie": m, "review": bad, "approve": "all"})).unwrap();
    assert_eq!((&left["applied"], &left["waiting"][0]["id"], &left["same_as_before"]), (&json!([]), &json!("1"), &json!(true)));
    let mut old = read(&first["change"]);
    old["review"]["proposals"][0]["edit"] = edit;
    assert_eq!(next(json!({"change": old, "approve": "all"})), why);
    let undone = next(json!({"change": old, "undo": ["1"]})).unwrap();
    assert_eq!((read(&undone["movie"]), &undone["same_as_before"]), (m.clone(), &json!(true)));
    // Titles and captions still get longer together, and all pictures and sounds stay as they were.
    let words = next(json!({"change": first["change"], "adjust": {"1": {"clips": ["lower1", "cap2"], "by": 50}}, "approve": ["1"]})).unwrap();
    assert_eq!((&words["applied"], &words["waiting"]), (&json!(["1"]), &json!([])));
    for (new, old) in read(&words["movie"])["clips"].as_array().unwrap().iter().zip(m["clips"].as_array().unwrap()) {
        let more = if ["lower1", "cap2"].iter().any(|i| old["id"] == *i) { 50 } else { 0 };
        assert!(new["n"] == json!(old["n"].as_i64().unwrap() + more) && (more > 0 || new == old), "{new}");
    }
}
