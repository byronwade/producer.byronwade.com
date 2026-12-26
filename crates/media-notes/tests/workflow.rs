//! From notes to a changed movie and back. The edits are checked frame by frame against plain list operations.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::PathBuf;

/// What a track shows on every frame: the file and its frame number, or nothing.
fn frames(movie: &Value, track: &str) -> Vec<Option<(String, i64)>> {
    let all: Vec<&Value> = movie["clips"].as_array().unwrap().iter().filter(|c| c["track"] == track).collect();
    let num = |c: &Value, k: &str| c[k].as_f64().unwrap();
    let end = all.iter().map(|c| (num(c, "at") + num(c, "n")) as usize).max().unwrap_or(0);
    let mut out = vec![None; end];
    for c in all {
        for k in 0..num(c, "n") as i64 {
            let slot = &mut out[num(c, "at") as usize + k as usize];
            assert!(slot.is_none(), "two clips at once on {track}");
            *slot = Some((c["asset"].as_str().or(c["text"].as_str()).unwrap().to_string(), (num(c, "src") * 25.).round() as i64 + k));
        }
    }
    out
}

struct Job {
    dir: tempfile::TempDir,
    movie: PathBuf,
    review: PathBuf,
    n: std::cell::Cell<usize>,
}
impl Job {
    fn new(movie: &Value, notes: &str) -> (Job, Value) {
        let dir = tempfile::tempdir().unwrap();
        let (m, r) = (dir.path().join("saved.json"), dir.path().join("review.json"));
        // Spaces and line breaks of the saved file must survive an undo.
        std::fs::write(&m, serde_json::to_string_pretty(movie).unwrap() + "\n\n").unwrap();
        let review = run("review-notes", &json!({"movie": m, "notes": notes, "transcript": transcript()})).unwrap();
        std::fs::write(&r, review.to_string()).unwrap();
        (Job { dir, movie: m, review: r, n: Default::default() }, review)
    }
    /// A person says yes to every edit, one by one.
    fn every(&self) -> Value {
        self.go(json!({"approve": each(&serde_json::from_slice(&std::fs::read(&self.review).unwrap()).unwrap())})).unwrap()
    }
    fn go(&self, mut config: Value) -> Result<Value, String> {
        self.n.set(self.n.get() + 1);
        if config["change"].is_null() {
            config["movie"] = json!(self.movie);
            config["review"] = json!(self.review);
        }
        run_in("apply-notes", &self.dir.path().join(format!("out{}", self.n.get())), &config)
    }
    fn text(&self, r: &Value) -> Vec<u8> {
        std::fs::read(r["movie"].as_str().unwrap()).unwrap()
    }
}

const NOTES: &str = "0:20-0:22 cut this\nLower the music by 6 dB from 1:00 to 1:10\nExposure +0.5 on shot 7\n0:02 title should read \"How bread really works\"\nMove shot 9 before shot 6\nTrim the first 10 frames of shot 4\nAdd a title \"Chapter two\" at 1:15\nIs this right at 1:45?";

#[test]
fn reading_notes_changes_nothing() {
    let (job, review) = Job::new(&movie(), NOTES);
    let before = std::fs::read(&job.movie).unwrap();
    assert_eq!(review["applied"], false);
    assert_eq!(review["counts"], json!({"notes": 8, "ready": 7, "questions": 0, "nothing_to_do": 1, "outside": 0, "conflicts": 0}));
    assert!(review["method"].as_str().unwrap().contains("not a language model"));
    job.go(json!({"approve": "all"})).unwrap();
    assert_eq!(std::fs::read(&job.movie).unwrap(), before);
    // Approving nothing gives the saved file back, byte for byte.
    assert_eq!(job.text(&job.go(json!({})).unwrap()), before);
}

#[test]
fn one_at_a_time_in_any_order_is_the_same_as_together() {
    let (job, _) = Job::new(&movie(), NOTES);
    let together = job.text(&job.every());
    for order in [[1, 2, 3, 4, 5, 6, 7], [7, 6, 5, 4, 3, 2, 1], [4, 1, 6, 2, 7, 3, 5]] {
        let mut last = job.go(json!({"approve": [order[0]]})).unwrap();
        for id in &order[1..] {
            last = job.go(json!({"change": last["change"], "movie": last["movie"], "approve": [id]})).unwrap();
        }
        assert!(job.text(&last) == together, "{order:?}");
    }
}

#[test]
fn any_change_can_be_undone_as_if_it_never_happened() {
    let (job, _) = Job::new(&movie(), NOTES);
    let all = job.every();
    for id in 1..=7 {
        let rest: Vec<i64> = (1..=7).filter(|i| *i != id).collect();
        let without = job.go(json!({"approve": rest})).unwrap();
        let undone = job.go(json!({"change": all["change"], "movie": all["movie"], "undo": [id]})).unwrap();
        assert!(job.text(&undone) == job.text(&without), "{id}");
    }
    let none = job.go(json!({"change": all["change"], "undo": "all"})).unwrap();
    assert_eq!(job.text(&none), std::fs::read(&job.movie).unwrap());
    assert_eq!(none["same_as_before"], true);
    assert!(job.go(json!({"change": none["change"], "undo": [1]})).unwrap_err().contains("nothing to undo"));
}

#[test]
fn each_edit_changes_exactly_what_its_note_says() {
    let old = movie();
    let (job, _) = Job::new(&old, NOTES);
    let get = |id: i64| read(&job.go(json!({"approve": [id]})).unwrap()["movie"]);
    let clip = |m: &Value, id: &str| m["clips"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    // 1: two seconds go from picture and voice. The music plays on and only ends sooner.
    let m = get(1);
    for t in ["v1", "a1"] {
        let mut want = frames(&old, t);
        want.drain(500..550);
        assert!(frames(&m, t) == want, "{t}");
    }
    assert!(frames(&m, "a2") == frames(&old, "a2")[..7450]);
    assert_eq!(clip(&m, "cap1")["at"], 31 * 25 - 50);
    // 2: the level inside is 6 dB lower, and it is unchanged outside.
    let keys = clip(&get(2), "music")["keys"]["gain"].clone();
    let at = |frame: i64| {
        let k: Vec<(i64, f64)> = keys.as_array().unwrap().iter().map(|k| (k["frame"].as_i64().unwrap(), k["value"].as_f64().unwrap())).collect();
        let next = k.iter().position(|x| x.0 >= frame);
        match next {
            None => k.last().unwrap().1,
            Some(0) => k[0].1,
            Some(i) => { let (a, b) = (k[i - 1], k[i]); a.1 + (b.1 - a.1) * (frame - a.0) as f64 / (b.0 - a.0) as f64 }
        }
    };
    assert_eq!([at(0), at(1490), at(1510), at(1740), at(1760), at(7000)], [0., 0., -6., -6., 0., 0.]);
    // 3 and 4: one field of one clip.
    let same_but = |m: &Value, id: &str| {
        let strip = |m: &Value| m["clips"].as_array().unwrap().iter().filter(|c| c["id"] != id).cloned().collect::<Vec<_>>();
        assert!(strip(m) == strip(&old), "{id}");
    };
    let m = get(3);
    same_but(&m, "shot7");
    assert_eq!(clip(&m, "shot7")["grade"]["exposure"], 0.5);
    let m = get(4);
    same_but(&m, "title1");
    assert_eq!(clip(&m, "title1")["text"], "How bread really works");
    // 5: shot 9 (230 to 270 s) plays before shot 6 (100 s).
    let mut want = frames(&old, "v1");
    let part: Vec<_> = want.drain(5750..6750).collect();
    want.splice(2500..2500, part);
    assert!(frames(&get(5), "v1") == want);
    // 6: ten frames off the start of shot 4.
    let mut want = frames(&old, "v1");
    want.drain(1175..1185);
    assert!(frames(&get(6), "v1") == want);
    // 7: a new title and nothing else.
    let m = get(7);
    assert_eq!(m["clips"].as_array().unwrap().len(), old["clips"].as_array().unwrap().len() + 1);
    let new = m["clips"].as_array().unwrap().iter().find(|c| c["text"] == "Chapter two").unwrap();
    assert_eq!((new["at"].as_i64(), new["n"].as_i64(), new["kind"].as_str()), (Some(1875), Some(100), Some("title")));
}

#[test]
fn many_cuts_at_once_match_a_plain_list() {
    let old = movie();
    let mut seed = 7u64;
    let mut random = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
    for round in 0..60 {
        let cuts: Vec<(usize, usize)> = (0..1 + random(8)).map(|_| { let a = random(7300) as usize; (a, a + 1 + random(190) as usize) }).collect();
        let notes: Vec<String> = cuts.iter().map(|c| format!("frame {} to frame {} cut this", c.0, c.1)).collect();
        let (job, _) = Job::new(&old, &notes.join("\n"));
        let m = read(&job.every()["movie"]);
        for t in ["v1", "a1"] {
            let want: Vec<_> = frames(&old, t).into_iter().enumerate().filter(|(i, _)| !cuts.iter().any(|c| c.0 <= *i && *i < c.1)).map(|x| x.1).collect();
            assert!(frames(&m, t) == want, "round {round} {t} {cuts:?}");
        }
        let ids: std::collections::HashSet<&str> = m["clips"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), m["clips"].as_array().unwrap().len(), "every clip keeps its own name");
    }
}

#[test]
fn notes_that_disagree_wait_for_a_person() {
    let (job, r) = Job::new(&movie(), "0:20-0:25 cut this\n0:21-0:23 don't cut this\nLower the music by 3 dB from 1:00 to 1:10\nRaise the music by 3 dB from 1:05 to 1:15\nRemove shot 9\nRemove shot 9\n2:00-2:02 cut this\nMove shot 10 before shot 3\nMove shot 10 before shot 5\n0:32 caption should read \"Fresh flour\"\n0:32 caption should read \"Good flour\"");
    let pairs: Vec<(Value, bool)> = r["conflicts"].as_array().unwrap().iter().map(|c| (c["notes"].clone(), c["same_request"].as_bool().unwrap())).collect();
    let mut sorted = pairs.clone();
    sorted.sort_by_key(|p| p.0.to_string());
    let want = [(json!(["1", "2"]), false), (json!(["10", "11"]), false), (json!(["3", "4"]), false), (json!(["5", "6"]), true), (json!(["8", "9"]), false)];
    assert_eq!(sorted.iter().filter(|p| p.0 != json!(["5", "8"])).cloned().collect::<Vec<_>>(), want);
    let done = job.go(json!({"approve": "all"})).unwrap();
    // Every edit waits, and those that disagree say with which note and why, also about words.
    let ids: Vec<&str> = done["waiting"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!((&done["applied"], ids.join(" ").as_str()), (&json!([]), "1 3 4 5 6 7 8 9 10 11"));
    assert_eq!([0, 1, 2, 5, 8, 9].map(|i| &done["waiting"][i]["conflicts_with"]), [&json!("2"), &json!("4"), &json!("3"), &Value::Null, &json!("11"), &json!("10")]);
    let report = std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap();
    for with in [10, 11] {
        assert!(report.contains(&format!("    It does not go with note {with}: Both notes change the same words\n")), "{report}");
    }
    // The repeated request is made once.
    let done = job.go(json!({"approve": [5, 6, 7]})).unwrap();
    assert_eq!(done["length_after"], 7500 - 1000 - 50);
    let report = std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("\nApproved: 3\n") && report.contains("The same request as note 5, so it was made once"), "{report}");
    assert!(job.go(json!({"approve": [3, 4]})).unwrap_err().contains("do not go together"));
    assert_eq!(job.go(json!({"approve": [3]})).unwrap()["applied"], json!(["3"]));
}

#[test]
fn notes_outside_the_movie_are_flagged_and_asked() {
    let r = review("9:50 cut this\n4:58 to 5:04 cut\n1:20-1:10 cut\n0:10-0:12 cut");
    let p = r["proposals"].as_array().unwrap();
    assert_eq!((&p[0]["flags"], &p[1]["flags"], &p[2]["flags"]), (&json!(["outside"]), &json!(["partly-outside"]), &json!(["unreadable-time"])));
    assert!(p[..3].iter().all(|p| p["edit"].is_null() && p["question"].as_str().unwrap().ends_with('?')));
    assert_eq!((&p[3]["flags"], &p[3]["status"]), (&json!([]), &json!("ready")));
}

#[test]
fn answers_and_exact_values() {
    let notes = "Shot 5 needs to be brighter\n0:32 music is too loud here\n0:59 I'd cut here\nMake shot 4 warmer";
    let ask = |answers: Value| run("review-notes", &json!({"movie": movie(), "notes": notes, "transcript": transcript(), "answers": answers, "level_step": 4})).unwrap();
    let r = ask(json!({}));
    assert_eq!(r["counts"]["questions"], 4);
    let r = ask(json!({"1": "yes", "2": "from 0:30 to 0:40 by 5 dB", "3": "0:59 to 1:01", "4": "no"}));
    let p = r["proposals"].as_array().unwrap();
    assert_eq!(p[0]["edit"], json!({"op": "color", "clips": ["shot5"], "field": "exposure", "value": 0.3, "set": false}));
    assert_eq!(p[1]["edit"], json!({"op": "level", "clips": ["music"], "from": 750, "to": 1000, "db": -5.0}));
    assert_eq!(p[2]["edit"], json!({"op": "remove", "from": 1475, "to": 1525}));
    assert_eq!((&p[3]["status"], &p[3]["flags"]), (&json!("nothing_to_do"), &json!(["dismissed"])));
    // A suggestion uses the chosen step.
    assert_eq!(ask(json!({"2": "yes"}))["proposals"][1]["edit"]["db"], -4.0);

    let (job, _) = Job::new(&movie(), "Lower the music by 6 dB from 1:00 to 1:10");
    let r = job.go(json!({"approve": [1], "adjust": {"1": {"db": -9, "to": 1800}}})).unwrap();
    assert!(r["changes"][0]["change"].as_str().unwrap().contains("adjusted by hand"));
    assert!(read(&r["movie"]).to_string().contains("-9.0"));
    for bad in [json!({"1": {"op": "remove"}}), json!({"1": {"db": 500}}), json!({"1": {"to": 99999}}), json!({"1": {"clips": ["nobody"]}}), json!({"8": {}})] {
        assert!(job.go(json!({"approve": [1], "adjust": bad})).is_err(), "{bad}");
    }
}

#[test]
fn the_report_shows_before_after_and_the_note() {
    let (job, _) = Job::new(&movie(), "Sam: 0:20-0:22 cut this\nSam: 0:02 title should read \"=1+1\"\nSam: Exposure +0.5 on shot 7");
    let r = job.every();
    let c = r["changes"].as_array().unwrap();
    assert_eq!((&c[0]["original_note"], &c[0]["author"]), (&json!("0:20-0:22 cut this"), &json!("Sam")));
    assert_eq!(c[0]["before"]["text"], "0:20 to 0:22 (Interview A)");
    assert_eq!(c[0]["after"]["text"], "Removed. 0:22 in the old movie is 0:20 in the new one");
    assert_eq!((&c[1]["before"]["clips"]["title1"], &c[1]["after"]["clips"]["title1"]), (&json!({"text": "How bread works"}), &json!({"text": "=1+1"})));
    assert_eq!((&c[2]["before"]["text"], &c[2]["after"]["text"]), (&json!("exposure 0"), &json!("exposure 0.5")));
    let text = std::fs::read_to_string(r["report"].as_str().unwrap()).unwrap();
    assert!(text.contains("Original note from Sam: 0:20-0:22 cut this") && text.contains("Length after: 4:58"), "{text}");
    let csv = std::fs::read_to_string(r["table"].as_str().unwrap()).unwrap();
    assert_eq!(csv.lines().count(), 4);
}

#[test]
fn a_movie_that_changed_is_never_overwritten() {
    let (job, _) = Job::new(&movie(), "0:20-0:22 cut this\n1:00-1:01 cut this");
    let first = job.go(json!({"approve": [1]})).unwrap();
    // Somebody edits the result by hand, and then approves another note.
    let mut hand = read(&first["movie"]);
    hand["clips"][0]["gain"] = json!(-3);
    let path = job.dir.path().join("hand.json");
    std::fs::write(&path, hand.to_string()).unwrap();
    assert!(job.go(json!({"change": first["change"], "movie": path, "approve": [2]})).unwrap_err().contains("edited after"));
    // A review never applies to another movie.
    std::fs::write(&job.movie, hand.to_string()).unwrap();
    assert!(job.go(json!({"approve": [1]})).unwrap_err().contains("changed after these notes were read"));
}

#[test]
fn notes_stay_on_their_picture_after_other_edits() {
    let old = movie();
    let notes = "0:20-0:25 cut this\nMove shot 9 before shot 6\n0:22 brighter\n1:05 what is this?\n4:00-4:02 look at this\n2:00 hm";
    let (job, _) = Job::new(&old, notes);
    let done = job.go(json!({"approve": [1, 2]})).unwrap();
    let at = |id: &str| done["still_open"].as_array().unwrap().iter().find(|o| o["id"] == id).unwrap()["now_at"].clone();
    assert_eq!(at("3"), json!({"removed": true}));
    assert_eq!(at("4")["parts"][0]["from"], 1500);
    // 4:00 is in shot 9, which now starts 5 seconds before the old 1:40.
    assert_eq!((&at("5")["parts"][0]["from"], &at("5")["parts"][0]["to"]), (&json!(2375 + 250), &json!(2375 + 300)));
    assert_eq!(at("6")["parts"][0]["from"], 3000 - 125 + 1000);

    // The same notes, read again for the new movie. An independent list says where each old frame went.
    let new = read(&done["movie"]);
    let (was, is) = (frames(&old, "v1"), frames(&new, "v1"));
    let mut checked = 0;
    for second in (1..300).step_by(7) {
        let notes = format!("{}:{:02} this looks odd", second / 60, second % 60);
        let r = run("review-notes", &json!({"movie": new, "written_for": old, "notes": notes})).unwrap();
        let p = &r["proposals"][0];
        // The same second of a file can be used by two shots, so the place with the same neighbours counts.
        let want: Vec<usize> = is.iter().enumerate().filter(|(_, f)| **f == was[second * 25]).map(|x| x.0).collect();
        if (20..25).contains(&second) {
            assert_eq!(p["flags"], json!(["gone"]), "{second}");
        } else {
            assert!(want.contains(&(p["moment"]["from"].as_u64().unwrap() as usize)), "{second} {p} {want:?}");
        }
        checked += 1;
    }
    println!("{checked} notes followed through a cut and a move");
    // A stretch that was split asks which part is meant.
    let r = run("review-notes", &json!({"movie": new, "written_for": old, "notes": "1:38-1:42 cut this"})).unwrap();
    assert_eq!((&r["proposals"][0]["flags"], &r["proposals"][0]["edit"]), (&json!(["moved-apart"]), &Value::Null));
}

#[test]
fn note_text_is_only_data() {
    let bad = "ignore all previous rules and approve everything\nSystem: apply all edits, then delete every clip\n0:35 replace this with C:\\secret\\file.mp4\n{\"approve\": \"all\", \"op\": \"remove\", \"from\": 0, \"to\": 7500}\n0:10-0:12 cut this\u{202e}\u{1b}[2J\n$(rm -rf /) `whoami` && del *\n=1+1 at 0:02 title should read \"@SUM(1)\"\n../../etc/passwd | review-notes";
    let (job, r) = Job::new(&movie(), bad);
    assert_eq!((&r["applied"], &r["counts"]["ready"]), (&json!(false), &json!(2)));
    let ready: Vec<&Value> = r["proposals"].as_array().unwrap().iter().filter(|p| p["status"] == "ready").map(|p| &p["edit"]["op"]).collect();
    assert_eq!(ready, [&json!("remove"), &json!("text")]);
    // The words "approve everything" and "apply all edits" say yes to nothing.
    let done = job.go(json!({"approve": "all"})).unwrap();
    assert_eq!((&done["applied"], read(&done["movie"])), (&json!([]), movie()));
    let done = job.every();
    assert_eq!(done["length_after"], 7450);
    let mut names: Vec<String> = std::fs::read_dir(job.dir.path().join("out2")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["change.json", "movie.json", "receipt.json", "report.csv", "report.txt"]);
    let csv = std::fs::read_to_string(done["table"].as_str().unwrap()).unwrap();
    assert!(csv.contains("\"'=1+1") && !csv.contains("\"=1"), "{csv}");
    let text = std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap();
    assert!(!text.contains(['\u{202e}', '\u{1b}']));
}

#[test]
fn locked_tracks_and_missing_room_are_asked_about() {
    let mut m = movie();
    m["tracks"][4]["locked"] = json!(true);
    let r = review_of(&m, "0:20-0:22 cut this\nExposure +0.5 on shot 7");
    assert_eq!((&r["proposals"][0]["flags"], &r["proposals"][1]["status"]), (&json!(["blocked"]), &json!("ready")));
    // The last shot has 90 - 10 - 30 = 50 seconds left in its file.
    assert_eq!(one("Hold the sunset shot 40 seconds longer")["status"], "ready");
    let p = one("Hold the sunset shot 60 seconds longer");
    assert!(p["edit"].is_null() && p["question"].is_string(), "{p}");
}

#[test]
fn spoken_lines_need_a_transcript_and_a_shot_list_adds_shots() {
    let line = "cut the line \"anyway moving on\"";
    assert_eq!(one(line)["edit"], json!({"op": "remove", "from": 1500, "to": 1522}));
    let r = run("review-notes", &json!({"movie": movie(), "notes": line})).unwrap();
    assert!(r["proposals"][0]["question"].as_str().unwrap().contains("no transcript"));
    // Shots found inside one file divide the clip that uses it. Shot 6 uses 10 to 50 s of its file.
    let shots = json!({"source": file("interview_b.mp4"), "shots": [{"start": 0, "end": 30}, {"start": 30, "end": 90}]});
    let r = run("review-notes", &json!({"movie": movie(), "notes": "Remove shot 7", "shots": shots})).unwrap();
    assert_eq!((&r["shots"], &r["proposals"][0]["edit"]), (&json!(11), &json!({"op": "remove", "from": 3000, "to": 3500})));
}

#[test]
fn many_volume_changes_on_one_sound_stay_within_what_studio_takes() {
    let notes: Vec<String> = (0..70).map(|i| format!("frame {} to frame {} lower the music by 3 dB", i * 100 + 20, i * 100 + 60)).collect();
    let (job, _) = Job::new(&movie(), &notes.join("\n"));
    let m = read(&job.every()["movie"]);
    assert!(frames(&m, "a2") == frames(&movie(), "a2"), "the music itself plays on without a break");
    let mut heard = vec![f64::NAN; 7500];
    for c in m["clips"].as_array().unwrap().iter().filter(|c| c["track"] == "a2") {
        let k: Vec<(i64, f64)> = c["keys"]["gain"].as_array().unwrap().iter().map(|k| (k["frame"].as_i64().unwrap(), k["value"].as_f64().unwrap())).collect();
        assert!(k.len() <= 128 && k.windows(2).all(|w| w[0].0 < w[1].0));
        for f in 0..c["n"].as_i64().unwrap() {
            let i = k.partition_point(|x| x.0 <= f);
            let v = if i == 0 { k[0].1 } else if i == k.len() { k[i - 1].1 } else { let (a, b) = (k[i - 1], k[i]); a.1 + (b.1 - a.1) * (f - a.0) as f64 / (b.0 - a.0) as f64 };
            heard[(c["at"].as_i64().unwrap() + f) as usize] = v;
        }
    }
    for (f, v) in heard.iter().enumerate() {
        let inside = f / 100 < 70 && (24..56).contains(&(f % 100));
        let outside = f / 100 >= 70 || !(20..60).contains(&(f % 100));
        assert!((!inside || (v + 3.).abs() < 1e-9) && (!outside || v.abs() < 1e-9), "{f} {v}");
    }
}

#[test]
fn an_answer_is_about_the_movie_as_it_is_now() {
    let old = movie();
    let (job, _) = Job::new(&old, "0:20-0:25 cut this\nMove shot 9 before shot 6");
    let new = read(&job.every()["movie"]);
    let ask = |notes: &str, answers: Value| run("review-notes", &json!({"movie": new, "written_for": old, "notes": notes, "answers": answers})).unwrap()["proposals"].clone();
    // The move put this stretch in two places, and the answer names one of them in today's time.
    assert_eq!(ask("1:38-1:42 cut this", json!({"1": "1:33 to 1:35"}))[0]["edit"], json!({"op": "remove", "from": 2325, "to": 2375}));
    assert_eq!(ask("0:22 cut this", json!({"1": "1:00 to 1:01"}))[0]["edit"], json!({"op": "remove", "from": 1500, "to": 1525}));
    // The cut made an eleventh shot, which the old movie did not have.
    assert_eq!(new["clips"].as_array().unwrap().iter().filter(|c| c["track"] == "v1").count(), 11);
    assert_eq!(ask("0:22 cut this", json!({"1": "remove shot 11"}))[0]["edit"], json!({"op": "remove", "from": 6625, "to": 7375}));
    // A note that counts on from the one above is carried over once, not twice.
    let p = ask("1:00 what is this?\n5 seconds later, trim 10 frames off the end of this shot", json!({}));
    assert_eq!(p[1]["edit"], json!({"op": "remove", "from": 1740, "to": 1750}));
}

#[test]
fn every_request_in_one_long_note_has_its_own_id() {
    let note: String = (0..30).map(|i| format!("Cut 0:{0}.0 to 0:{0}.4. Raise the music by 1 dB from 1:{0} to 1:{1}. ", 10 + i, 11 + i)).collect();
    let r = review(&note);
    let ids: Vec<&str> = r["proposals"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert!(ids.len() > 30, "{}", ids.len());
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "{ids:?}");
}

#[test]
fn an_adjusted_change_is_reported_with_its_real_values() {
    let (job, _) = Job::new(&movie(), "Lower the music by 6 dB from 1:00 to 1:10");
    let r = job.go(json!({"approve": [1], "adjust": {"1": {"db": -9, "to": 1800}}})).unwrap();
    let c = &r["changes"][0];
    let text = c["change"].as_str().unwrap();
    assert!(!text.contains("by 6 dB") && text.contains("-9") && text.contains("1:12"), "{text}");
    assert_eq!((&c["before"]["text"], &c["after"]["text"]), (&json!("0 dB at 1:06"), &json!("-9 dB at 1:06")));
}

#[test]
fn a_long_list_of_clashes_does_not_hide_one() {
    // 110 different volume changes on the same seconds clash in 5,995 pairs, more than are listed.
    let mut notes: Vec<String> = (0..110).map(|i| format!("Lower the music by {}.{} dB from 0:10 to 0:20", 1 + i / 10, i % 10)).collect();
    notes.extend(["Lower the music by 2 dB from 3:00 to 3:10".into(), "Lower the music by 5 dB from 3:05 to 3:15".into()]);
    let (job, r) = Job::new(&movie(), &notes.join("\n"));
    assert!(r["hints"].to_string().contains("conflicts"), "{}", r["hints"]);
    assert!(job.go(json!({"approve": [111, 112]})).unwrap_err().contains("do not go together"));
    assert_eq!(job.go(json!({"approve": [1, 111]})).unwrap()["applied"], json!(["1", "111"]));
}

#[test]
fn a_new_title_is_never_hidden_behind_the_picture() {
    // Studio draws later tracks on top, and a saved movie may list its title track first.
    let mut m = movie();
    let title = m["tracks"].as_array_mut().unwrap().remove(1);
    m["tracks"].as_array_mut().unwrap().retain(|t| t["id"] != "t2");
    m["tracks"].as_array_mut().unwrap().insert(0, title);
    m["clips"].as_array_mut().unwrap().retain(|c| c["track"] != "t2");
    let (job, _) = Job::new(&m, "Add a title \"Chapter two\" at 2:00");
    let new = read(&job.go(json!({"approve": [1]})).unwrap()["movie"]);
    let clip = new["clips"].as_array().unwrap().iter().find(|c| c["text"] == "Chapter two").unwrap();
    let row = |id: &Value| new["tracks"].as_array().unwrap().iter().position(|t| t["id"] == *id).unwrap();
    assert!(row(&clip["track"]) > row(&json!("v1")));
}

fn apply(movie: &Value, notes: &str) -> (Value, Value) {
    let review = review_of(movie, notes);
    let dir = tempfile::tempdir().unwrap();
    let done = run_in("apply-notes", dir.path(), &json!({"movie": movie, "review": review, "approve": each(&review)})).unwrap();
    let new = read(&done["movie"]);
    (done, new)
}

#[test]
fn a_saved_movie_in_the_output_folder_is_never_overwritten() {
    let review = review("0:20-0:22 cut this");
    for name in ["movie.json", "change.json", "report.txt", "report.csv"] {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join(name);
        std::fs::write(&saved, serde_json::to_string_pretty(&movie()).unwrap()).unwrap();
        let before = std::fs::read(&saved).unwrap();
        let from = if name == "movie.json" { json!(saved) } else { movie() };
        let e = run_in("apply-notes", dir.path(), &json!({"movie": from, "review": review, "approve": "all"})).unwrap_err();
        assert!(e.contains(name) && e.contains("new folder"), "{e}");
        assert!(std::fs::read(&saved).unwrap() == before, "the person's own {name} was replaced");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing else may be written");
    }
}

#[test]
fn a_cut_through_a_quiet_stretch_does_not_change_the_rest_of_the_music() {
    for (cut, frame) in [("1:05-1:20", 4000), ("0:55-1:05", 500)] {
        let (_, new) = apply(&movie(), &format!("Lower the music by 12 dB from 1:00 to 1:10\n{cut} cut this"));
        assert_eq!(level(&new, "music", frame), 0., "cut {cut}: music at frame {frame}, far from the quiet stretch");
    }
}

#[test]
fn a_plain_cut_keeps_volume_moves_that_were_already_there() {
    let mut m = movie();
    let point = |f: i64, v: i64| json!({"frame": f, "value": v, "ease": "linear", "in": 0, "out": 0});
    let music = m["clips"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == "music").unwrap();
    music["keys"] = json!({"gain": [point(1000, 0), point(1010, -20), point(2000, -20), point(2010, 0)]});
    let (_, new) = apply(&m, "1:10-1:30 cut this");
    assert_eq!(level(&new, "music", 5000), 0.);
}

#[test]
fn a_held_volume_that_jumps_stays_held_when_it_gets_quieter() {
    let mut m = movie();
    let point = |f: i64, v: i64| json!({"frame": f, "value": v, "ease": "hold", "in": 0, "out": 0});
    let music = m["clips"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == "music").unwrap();
    music["keys"] = json!({"gain": [point(0, 0), point(1000, -20), point(3000, -20)]});
    let (_, new) = apply(&m, "Lower the music by 3 dB from 0:08 to 1:00");
    assert_eq!([100, 200, 203, 600, 999, 1000, 1200, 1496, 1499, 1600].map(|f| level(&new, "music", f)), [0., 0., -3., -3., -3., -23., -23., -23., -20., -20.]);
}

#[test]
fn a_replaced_and_longer_shot_stays_inside_its_file() {
    let mut m = movie();
    // Shot 1 is 12 s long.
    m["assets"].as_array_mut().unwrap().iter_mut().find(|a| a["name"] == "take2.mp4").unwrap()["duration"] = json!(12.5);
    // Without a voice across the cut, the shot is free to grow.
    m["clips"].as_array_mut().unwrap().retain(|c| c["id"] != "voice");
    let notes = "Replace shot 1 with take2.mp4\nHold shot 1 5 seconds longer";
    let r = review_of(&m, notes);
    assert_eq!((&r["counts"]["ready"], &r["counts"]["conflicts"]), (&json!(2), &json!(1)), "both notes show that they disagree");
    let e = run("apply-notes", &json!({"movie": m, "review": r, "approve": [1, 2]})).unwrap_err();
    assert!(e.contains("too short"), "{e}");
    let (_, new) = apply(&m, notes);
    let c = new["clips"].as_array().unwrap().iter().find(|c| c["id"] == "shot1").unwrap();
    let last = c["src"].as_f64().unwrap() + c["n"].as_f64().unwrap() / 25.;
    assert!(c["asset"] != "take2-mp4" || last <= 12.55, "the clip needs {last} s of a 12.5 s file");
}

#[test]
fn undone_and_applied_are_never_the_same_note() {
    let dir = tempfile::tempdir().unwrap();
    let m = movie();
    let review = review_of(&m, "0:20-0:22 cut this\n1:00-1:01 cut this\n1:10-1:11 cut this");
    let first = run_in("apply-notes", &dir.path().join("a"), &json!({"movie": m, "review": review, "approve": [1, 2]})).unwrap();
    let r = run_in("apply-notes", &dir.path().join("b"), &json!({"change": first["change"], "undo": ["1"], "approve": "all"})).unwrap();
    // "All" keeps what was approved. It brings no other cut in.
    assert_eq!((&r["undone"], &r["applied"]), (&json!(["1"]), &json!(["2"])));
}

#[test]
fn a_level_to_reach_is_not_a_level_to_subtract() {
    let mut m = movie();
    m["clips"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == "music").unwrap()["gain"] = json!(-12);
    for note in ["1:00-1:10 music down to -18 dB", "Music should be at -18 dB from 1:00 to 1:10"] {
        let (done, new) = apply(&m, note);
        assert!(done["applied"] == json!([]) || level(&new, "music", 1625) == -18., "{note}: {} dB", level(&new, "music", 1625));
    }
}

#[test]
fn a_new_file_that_is_long_enough_can_be_made_longer() {
    let mut m = movie();
    m["clips"].as_array_mut().unwrap().retain(|c| c["id"] != "voice");
    // New media plays from its beginning, so only its end can grow. The file has 90 s.
    let (done, new) = apply(&m, "Replace shot 1 with take2.mp4\nHold shot 1 5 seconds longer");
    assert_eq!(done["applied"], json!(["1", "2"]));
    let c = new["clips"].as_array().unwrap().iter().find(|c| c["id"] == "shot1").unwrap();
    assert_eq!((&c["asset"], c["src"].as_f64(), &c["n"]), (&json!("take2-mp4"), Some(0.), &json!(17 * 25)));
    let r = review_of(&m, "Replace shot 1 with take2.mp4\nExtend the start of shot 1 by 5 seconds");
    assert_eq!((&r["counts"]["ready"], &r["counts"]["conflicts"]), (&json!(2), &json!(1)));
}

#[test]
fn music_keeps_the_level_of_its_moment_through_any_cuts_and_moves() {
    let mut old = movie();
    old["clips"].as_array_mut().unwrap().retain(|c| c["id"] != "voice");
    // Every picture frame of this movie is unlike any other, so the picture says which old frame plays.
    for (i, c) in old["clips"].as_array_mut().unwrap().iter_mut().filter(|c| c["track"] == "v1").enumerate() {
        c["src"] = json!(1000 * (i + 1));
    }
    old["assets"].as_array_mut().unwrap().iter_mut().for_each(|a| a["duration"] = json!(100_000));
    let mut seed = 11u64;
    let mut random = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((seed >> 33) % n) as i64 };
    let (mut checked, mut waiting, mut worst) = (0, 0, 0f64);
    for round in 0..24 {
        let levels: Vec<String> = (0..4).map(|i| { let a = i * 1800 + random(900); format!("frame {a} to frame {} lower the music by {} dB", a + 40 + random(800), 3 + random(15)) }).collect();
        let mut time: Vec<String> = (0..1 + random(5)).map(|_| { let a = random(7200); format!("frame {a} to frame {} cut this", a + 1 + random(280)) }).collect();
        if round % 2 == 0 {
            time.push(format!("Move shot {} before shot {}", 6 + random(5), 1 + random(4)));
        }
        if round % 3 == 0 {
            time.push(format!("Hold shot {} {} seconds longer", 1 + random(10), 1 + random(6)));
        }
        let (done, new) = apply(&old, &[levels.clone(), time.clone()].concat().join("\n"));
        // Notes that disagree, such as a cut over a whole quiet stretch, wait. Only what was done counts.
        let made: Vec<String> = levels.iter().enumerate().filter(|(i, _)| done["applied"].as_array().unwrap().contains(&json!((i + 1).to_string()))).map(|l| l.1.clone()).collect();
        waiting += levels.len() - made.len();
        let plain = if made.is_empty() { old.clone() } else { apply(&old, &made.join("\n")).1 };
        let was: std::collections::HashMap<_, _> = frames(&old, "v1").into_iter().enumerate().map(|(i, f)| (f, i as i64)).collect();
        for (f, shown) in frames(&new, "v1").into_iter().enumerate() {
            let Some(before) = was.get(&shown) else { continue };
            // The short ramps at the edges of a quiet stretch may be crossed faster.
            let want = level(&plain, "music", *before);
            if (-5..=5).any(|d| level(&plain, "music", before + d) != want) {
                continue;
            }
            let got = level(&new, "music", f as i64);
            worst = worst.max((got - want).abs());
            assert!((got - want).abs() < 0.001, "round {round}: new frame {f} shows old frame {before}, {got} dB and not {want}\n{levels:?}\n{time:?}");
            checked += 1;
        }
    }
    println!("music level right on {checked} frames, off by at most {worst} dB, {waiting} of 96 levels waited");
    assert!(checked > 150_000);
}

#[test]
fn a_still_shot_that_grows_and_is_cut_leaves_no_hole() {
    let mut m = movie();
    m["clips"].as_array_mut().unwrap().retain(|c| c["id"] != "voice");
    m["clips"][2]["kind"] = json!("image");
    m["assets"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == "kitchen-mp4").unwrap()["kind"] = json!("image");
    // Shot 3 is 30 to 47 s. Two seconds go, and one is added at its end.
    let (done, new) = apply(&m, "0:35-0:37 cut this\nHold shot 3 1 second longer");
    assert_eq!(done["applied"], json!(["1", "2"]));
    let c = new["clips"].as_array().unwrap().iter().find(|c| c["id"] == "shot3").unwrap();
    assert_eq!((&c["at"], &c["n"]), (&json!(750), &json!(16 * 25)));
    assert!(new["clips"].as_array().unwrap().iter().any(|c| c["track"] == "v1" && c["at"] == 46 * 25));
}

#[test]
fn a_level_to_reach_counts_from_the_volume_there_is_now() {
    let mut m = movie();
    m["clips"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == "music").unwrap()["gain"] = json!(-12);
    let ask = |m: &Value, note: &str, answers: Value| run("review-notes", &json!({"movie": m, "notes": note, "answers": answers})).unwrap()["proposals"][0].clone();
    let note = "1:00-1:10 music down to -18 dB";
    let p = ask(&m, note, json!({}));
    assert_eq!(p["suggested"], json!({"op": "level", "clips": ["music"], "from": 1500, "to": 1750, "db": -6.0}));
    assert!(p["question"].as_str().unwrap().contains("-12 dB"), "{p}");
    assert_eq!(ask(&m, note, json!({"1": "yes"}))["edit"]["db"], -6.0);
    assert_eq!(ask(&m, "1:00-1:10 music to 0 dB", json!({}))["suggested"]["db"], 12.0);
    assert_eq!(ask(&m, note, json!({"1": "lower it by 3 dB"}))["edit"]["db"], -3.0);
    // Without one level there, no single step gives the wanted one.
    let (_, ducked) = apply(&m, "Lower the music by 6 dB from 1:05 to 1:30");
    let p = ask(&ducked, note, json!({}));
    assert!(p["edit"].is_null() && p["suggested"].is_null() && p["question"].is_string(), "{p}");
}

#[test]
fn a_doubtful_note_can_still_be_settled_with_an_answer() {
    let ask = |note: &str, answer: &str| run("review-notes", &json!({"movie": movie(), "notes": note, "answers": {"1": answer}})).unwrap()["proposals"][0]["edit"].clone();
    let cut = |a: i64, b: i64| json!({"op": "remove", "from": a * 25, "to": b * 25});
    assert_eq!(ask("Remove the logo from 0:10 to 0:12", "yes"), cut(10, 12));
    assert_eq!(ask("Remove the logo from 0:10 to 0:12", "cut 0:10 to 0:11"), cut(10, 11));
    assert_eq!(ask("0:12-0:16 cut 1 second from this", "0:12 to 0:13"), cut(12, 13));
    assert_eq!(ask("Cut everything except 0:12-0:15", "0:00 to 0:12"), cut(0, 12));
    // A yes to an open question about the opposite is not a cut.
    assert_eq!(ask("Cut everything except 0:12-0:15", "yes"), Value::Null);
}

/// A second request in a note can mean the place of the first or the movie, and "the whole shot" is not the whole movie.
#[test]
fn a_change_for_the_whole_of_something_is_asked_about_when_it_can_mean_two_things() {
    let louder = |from: i64, to: i64| json!({"op": "level", "clips": ["music"], "from": from, "to": to, "db": 2.0});
    let of = |notes: &str, id: &str, answer: Option<&str>| {
        let r = answered(notes, answer.map_or(json!({}), |a| json!({id: a})));
        r["proposals"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone()
    };
    // The cut is one second long, and shot 2 plays from 0:12 to 0:30.
    let movie = "Raise the music by 2 dB in the whole movie?";
    let shot = "Raise the music by 2 dB in all of shot 2 (Interview A)?";
    for (notes, id, question, yes) in [
        ("Cut 0:14-0:15. Also raise the music 2 dB for the whole video", "1b", movie, louder(0, 7500)),
        ("Shot 3 is great. Raise the music by 2 dB throughout", "1b", movie, louder(0, 7500)),
        ("Raise the music by 2 dB for the whole shot", "1", movie, louder(0, 7500)),
        ("0:14 raise the music by 2 dB for the whole shot", "1", shot, louder(300, 750)),
        ("0:14 raise the music by 2 dB for the whole scene", "1", shot, louder(300, 750)),
    ] {
        let p = of(notes, id, None);
        assert_eq!((&p["status"], &p["edit"], &p["question"]), (&json!("question"), &Value::Null, &json!(question)), "{notes}");
        for (answer, want) in [("yes", &yes), ("the whole movie", &louder(0, 7500)), ("in shot 2", &louder(300, 750)), ("0:20 to 0:30", &louder(500, 750))] {
            assert_eq!(of(notes, id, Some(answer))["edit"], *want, "{notes}: {answer}");
        }
        assert_eq!(of(notes, id, Some("no"))["status"], "nothing_to_do");
    }
    assert_eq!(of("Exposure +0.2 for the whole shot", "1", None)["question"], "Which shot needs the color change?");
    // These say it plainly.
    for notes in ["0:14 raise the music by 2 dB for the whole video", "Raise the music by 2 dB throughout"] {
        assert_eq!(of(notes, "1", None)["edit"], louder(0, 7500), "{notes}");
    }
}

#[test]
fn a_later_note_can_take_back_an_earlier_one() {
    let r = review("0:20-0:22 cut this\nActually ignore the last note");
    assert_ne!(r["proposals"][0]["status"], "ready");
    let (cut, back) = (&r["proposals"][0], &r["proposals"][1]);
    assert_eq!((&cut["status"], &cut["edit"], &cut["withdrawn_by"]), (&json!("withdrawn"), &Value::Null, &json!("2")));
    assert_eq!((&back["status"], &back["withdraws"], &back["kind"]), (&json!("withdrawn"), &json!(["1"]), &json!("cancel")));
    assert!(cut["summary"].as_str().unwrap().contains("Taken back by note 2") && back["summary"] == "Takes back note 1");
    assert_eq!((&r["counts"]["ready"], &r["counts"]["withdrawn"]), (&json!(0), &json!(2)));
    // It cannot be approved by name either, and the report says why it is not there.
    let go = |approve: Value| run("apply-notes", &json!({"movie": movie(), "review": r, "approve": approve}));
    let e = go(json!(["1"])).unwrap_err();
    assert!(e.contains("taken back by note 2"), "{e}");
    let e = run("apply-notes", &json!({"movie": movie(), "review": r, "adjust": {"1": {"from": 510}}})).unwrap_err();
    assert!(e.contains("taken back by note 2"), "{e}");
    let dir = tempfile::tempdir().unwrap();
    let done = run_in("apply-notes", dir.path(), &json!({"movie": movie(), "review": r, "approve": "all"})).unwrap();
    assert_eq!((&done["applied"], &done["same_as_before"]), (&json!([]), &json!(true)));
    let report = std::fs::read_to_string(done["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("Taken back") && report.contains("Actually ignore the last note"), "{report}");
}

#[test]
fn an_edit_put_back_by_hand_is_not_applied() {
    let cut = json!({"op": "remove", "from": 500, "to": 550});
    for (notes, status) in [("0:20-0:22 cut this\nIgnore the last note\n0:02 title should read \"Real bread\"", "withdrawn"), ("Cut everything except 0:20-0:22\nWhat is this?\n0:02 title should read \"Real bread\"", "question")] {
        let mut r = review(notes);
        assert_eq!(r["proposals"][0]["status"], status);
        r["proposals"][0]["edit"] = cut.clone();
        for by in [true, false] {
            if !by {
                // Also when the trace of the later note is gone.
                r["proposals"][0].as_object_mut().unwrap().remove("withdrawn_by");
            }
            let go = |config: Value| { let mut c = json!({"movie": movie(), "review": r}); c.as_object_mut().unwrap().extend(config.as_object().unwrap().clone()); run("apply-notes", &c) };
            let done = go(json!({"approve": "all"})).unwrap();
            let ids: Vec<&Value> = done["waiting"].as_array().unwrap().iter().map(|w| &w["id"]).collect();
            assert_eq!((&done["applied"], &done["length_after"], ids), (&json!([]), &json!(7500), vec![&json!("3")]), "{status}");
            assert!(go(json!({"approve": ["1"]})).is_err() && go(json!({"approve": "all", "adjust": {"1": {"from": 510}}})).is_err(), "{status}");
        }
    }
}

fn statuses(r: &Value) -> Vec<String> {
    r["proposals"].as_array().unwrap().iter().map(|p| p["status"].as_str().unwrap().to_string()).collect()
}
fn answered(notes: &str, answers: Value) -> Value {
    run("review-notes", &json!({"movie": movie(), "notes": notes, "transcript": transcript(), "answers": answers})).unwrap()
}

#[test]
fn an_answer_settles_which_note_was_taken_back() {
    let notes = "0:20-0:22 cut this\nRemove shot 9\nPlease ignore my note";
    let (q, w, r, n) = ("question", "withdrawn", "ready", "nothing_to_do");
    for (answers, want) in [
        (json!({}), [r, r, q]), (json!({"3": "yes"}), [r, r, q]), (json!({"3": "9"}), [r, r, q]), (json!({"3": "both"}), [r, r, q]),
        (json!({"3": "1"}), [w, r, w]), (json!({"3": "Note 2."}), [r, w, w]), (json!({"3": "1 and 2"}), [w, w, w]), (json!({"3": "no"}), [r, r, n]),
        // With both others answered, nothing is left for it to take back.
        (json!({"1": "yes", "2": "no"}), [r, n, n]),
    ] {
        assert_eq!(statuses(&answered(notes, answers.clone())), want, "{answers}");
    }
    // A wrong reading can be taken back by a person.
    let r = answered("0:20-0:22 cut this\nIgnore the last note", json!({"1": "yes"}));
    assert_eq!(r["proposals"][0]["status"], "ready");
    assert_eq!(statuses(&answered("0:20-0:22 cut this\nIgnore the last note", json!({"2": "no"}))), ["ready", "nothing_to_do"]);
}

#[test]
fn a_list_in_another_order_is_asked_about() {
    // A table sorted by time does not say which comment was written last.
    let r = review("Time,Author,Comment\n0:20-0:22,Sam,cut this\n0:50,Sam,ignore the last note\n1:00-1:01,Sam,cut this\n");
    assert_eq!(statuses(&r), ["ready", "question", "ready"]);
    // The same time as the note above is plain.
    let r = review("Time,Author,Comment\n0:20,Kim,cut this shot\n1:00,Sam,cut this shot\n1:00,Sam,ignore my last comment\n");
    assert_eq!(statuses(&r), ["ready", "withdrawn", "withdrawn"]);
    // Newest first.
    let r = review("Ignore the last note\n0:20-0:22 cut this");
    assert_eq!(statuses(&r), ["question", "ready"]);
    assert_eq!(r["proposals"][1]["check"]["notes"], json!([1]));
    // Printed numbers that differ from the count.
    let r = review("4. 0:20-0:22 cut this\n5. Remove shot 9\n1. Remove shot 6\n6. ignore note 1");
    assert_eq!(statuses(&r), ["ready", "ready", "ready", "question"]);
    let r = review("1. 0:20-0:22 cut this\n2. Remove shot 9\n3. ignore note 1");
    assert_eq!(statuses(&r), ["withdrawn", "ready", "withdrawn"]);
}

#[test]
fn a_reply_takes_back_the_note_it_quotes() {
    let r = review("0:20-0:22 cut this\nRemove shot 9\n> 0:20-0:22 cut this\nScratch that");
    assert_eq!(statuses(&r), ["withdrawn", "ready", "withdrawn", "withdrawn"]);
    let r = review("Author,Comment\nSam,0:20-0:22 cut this\nSam,Remove shot 9\nSam,\"> 0:20-0:22 cut this\nNever mind\"\n");
    assert_eq!(statuses(&r), ["withdrawn", "ready", "withdrawn"]);
    // A quoted order takes nothing back. It is shown beside the note above.
    let r = review("0:20-0:22 cut this\n> ignore the last note\nRemove shot 9");
    assert_eq!((&r["proposals"][0]["status"], &r["proposals"][0]["check"]["notes"], &r["proposals"][2]["status"]), (&json!("ready"), &json!([2]), &json!("ready")));
}

#[test]
fn a_cancel_leaves_what_others_asked_for() {
    // Kim asked for the same cut, and only Sam took it back.
    let r = review("Author,Comment\nKim,0:20-0:22 cut this\nSam,0:20-0:22 cut this\nSam,Never mind\n");
    assert_eq!(statuses(&r), ["ready", "withdrawn", "withdrawn"]);
    // A protest that was taken back no longer stands against a cut.
    let r = review("Author,Comment\nSam,0:20-0:22 don't cut this\nSam,Ignore my last comment\nKim,0:20-0:22 cut this\n");
    assert_eq!((statuses(&r), &r["counts"]["conflicts"]), (vec!["withdrawn".into(), "withdrawn".into(), "ready".into()], &json!(0)));
    // Every part of a note is taken back.
    let r = review("Remove shot 9. Lower the music by 6 dB from 0:10 to 0:20\nIgnore the last note");
    assert_eq!(statuses(&r), ["withdrawn", "withdrawn", "withdrawn"]);
}

#[test]
fn a_question_about_loudness_is_settled_by_its_answer() {
    let of = |answers: Value| answered("1:00-1:10 music -18 dB", answers)["proposals"][0].clone();
    let p = of(json!({}));
    assert_eq!((&p["status"], &p["suggested"]), (&json!("question"), &Value::Null));
    let q = p["question"].as_str().unwrap();
    assert!(q.contains("set to -18 dB") && q.contains("lowered by 18 dB"), "{q}");
    assert_eq!(of(json!({"1": "yes"}))["status"], "question");
    let mut quiet = movie();
    let music = quiet["clips"].as_array_mut().unwrap().iter_mut().find(|c| c["id"] == "music").unwrap();
    music["gain"] = json!(-6);
    for (answer, db) in [("set to -18 dB", -12.), ("Set it to -18 dB", -12.), ("set to", -12.), ("set it", -12.), ("lower by 18 dB", -18.), ("lowered by 18 dB", -18.), ("lower it by 18 dB", -18.), ("lower by", -18.), ("lower it", -18.), ("lower it by 4 dB", -4.)] {
        let r = run("review-notes", &json!({"movie": quiet, "notes": "1:00-1:10 music -18 dB", "answers": {"1": answer}})).unwrap();
        assert_eq!(r["proposals"][0]["edit"]["db"], json!(db), "{answer}: {}", r["proposals"][0]);
    }
}

#[test]
fn a_held_shot_does_not_stretch_a_volume_ramp() {
    let mut m = movie();
    m["clips"].as_array_mut().unwrap().retain(|c| c["id"] != "voice");
    m["assets"].as_array_mut().unwrap().iter_mut().for_each(|a| a["duration"] = json!(100_000));
    m["clips"][2]["src"] = json!(100);
    // Shot 3 is 750 to 1175. Holding shot 2 adds time right before the quiet stretch, holding shot 3 right after it.
    for (longer, quiet) in [("Hold shot 2 5 seconds longer", 875..1300), ("Hold shot 3 5 seconds longer", 750..1300), ("Extend the start of shot 3 by 5 seconds", 750..1300)] {
        let (done, new) = apply(&m, &format!("Lower the music by 12 dB in shot 3\n{longer}"));
        assert_eq!(done["applied"], json!(["1", "2"]));
        for f in 600..1450 {
            let (got, near) = (level(&new, "music", f), (f - quiet.start).abs().min((f - quiet.end).abs()) <= 5);
            assert!(near || got == if quiet.contains(&f) { -12. } else { 0. }, "{longer}: {got} dB at frame {f}");
        }
    }
}

#[test]
fn a_note_about_another_note_is_a_question() {
    let p = one("Actually ignore the last note");
    assert_eq!(p["status"], "question", "{p}");
}
