//! How often the rules are right, on notes and answers written by hand.
mod common;
use common::*;
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Default)]
struct Score {
    notes: usize,
    /// Kind: right, wrongly given, missed.
    kinds: BTreeMap<String, [usize; 3]>,
    all_kinds: usize,
    outcome: usize,
    moments: usize,
    exact: usize,
    near: usize,
    false_times: usize,
    /// An edit was proposed where the answer says to ask or to leave it.
    bold: Vec<String>,
    timid: Vec<String>,
    /// An edit of the wrong kind was proposed. This is the worst mistake.
    wrong_edits: Vec<String>,
    edits: usize,
    /// Edits with a hand-written answer for their values, and those that differ from it.
    values: usize,
    wrong_values: Vec<String>,
    misses: Vec<String>,
}

fn score(text: &str) -> Score {
    let mut s = Score::default();
    for line in text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').collect();
        let (note, kinds, moment, outcomes) = (f[0], f[1], f[2], f[3]);
        s.notes += 1;
        let r = review(note);
        let all = r["proposals"].as_array().unwrap();
        let word = |k: &str| all.iter().map(|p| p[k].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let (got, status) = (word("kind"), word("status"));
        let result: Vec<&str> = status.iter().map(|x| match x.as_str() { "ready" => "edit", "question" => "ask", _ => "none" }).collect();
        let want: Vec<&str> = kinds.split('+').collect();
        let wanted: Vec<&str> = outcomes.split('+').collect();
        for (g, _) in got.iter().zip(&result).filter(|x| *x.1 == "edit") {
            s.edits += 1;
            if !want.contains(&g.as_str()) {
                s.wrong_edits.push(note.into());
            }
        }
        if let (Some(answer), Some(p)) = (f.get(4), all.iter().find(|p| p["status"] == "ready")) {
            // Keys look like "from:250", and a value runs to the next key.
            let parts: Vec<&str> = answer.split(' ').collect();
            let mut keys: Vec<(String, String)> = Vec::new();
            for w in parts {
                match w.split_once(':') {
                    Some((k, v)) => keys.push((k.into(), v.into())),
                    None => { let l = keys.last_mut().unwrap(); l.1 = format!("{} {w}", l.1) }
                }
            }
            s.values += 1;
            let fits = |k: &str, v: &str| { let e = &p["edit"][k]; e.as_str().map_or(e.as_f64() == v.parse().ok() && e.is_number(), |e| e == v) };
            if !keys.iter().all(|(k, v)| fits(k, v)) {
                s.wrong_values.push(format!("{note} wanted {answer} got {}", p["edit"]));
            }
        }
        let mut left = got.clone();
        for w in &want {
            match left.iter().position(|g| g == w) {
                Some(i) => { left.remove(i); s.kinds.entry(w.to_string()).or_default()[0] += 1 }
                None => s.kinds.entry(w.to_string()).or_default()[2] += 1,
            }
        }
        for g in &left {
            s.kinds.entry(g.clone()).or_default()[1] += 1;
        }
        let good = got == want;
        s.all_kinds += good as usize;
        let same = result == wanted;
        s.outcome += same as usize;
        let edits = |r: &[&str]| r.iter().filter(|x| **x == "edit").count();
        if edits(&result) > edits(&wanted) {
            s.bold.push(note.into());
        } else if edits(&result) < edits(&wanted) {
            s.timid.push(note.into());
        }
        let places: Vec<(f64, f64, &str)> = all.iter().map(|p| &p["moment"]).filter(|m| m.is_object()).map(|m| (m["start"].as_f64().unwrap(), m["end"].as_f64().unwrap(), m["found_by"].as_str().unwrap())).collect();
        let placed;
        if moment == "-" {
            // Words may place a note, but no time may be read where none was written.
            let wrong = places.iter().any(|p| p.2 == "time");
            s.false_times += wrong as usize;
            placed = !wrong;
        } else {
            let (a, b) = moment.split_once('-').unwrap_or((moment, moment));
            let (a, b): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
            s.moments += 1;
            let close = |x: f64, y: f64| (x - y).abs() <= 0.061;
            let exact = places.iter().any(|p| close(p.0, a) && close(p.1, b));
            placed = exact || places.iter().any(|p| p.0 <= a + 0.061 && p.1 >= b - 0.061 || a <= p.0 + 0.061 && b >= p.1 - 0.061);
            s.exact += exact as usize;
            s.near += placed as usize;
        }
        if !(good && same && placed) {
            s.misses.push(format!("{line}\n      got {} {} {:?} {}", got.join("+"), result.join("+"), places, all.iter().map(|p| p["question"].as_str().or(p["summary"].as_str()).unwrap_or("")).collect::<Vec<_>>().join(" / ")));
        }
    }
    s
}

fn show(name: &str, s: &Score) {
    println!("{name}: {} notes", s.notes);
    let (mut t, mut p, mut r) = ([0; 3], 0., 0.);
    for (k, v) in &s.kinds {
        let rate = |bad: usize| if v[0] + bad == 0 { 0. } else { v[0] as f64 / (v[0] + bad) as f64 };
        println!("  {k:9} precision {:.3} recall {:.3} (right {}, wrong {}, missed {})", rate(v[1]), rate(v[2]), v[0], v[1], v[2]);
        (0..3).for_each(|i| t[i] += v[i]);
        (p, r) = (p + rate(v[1]), r + rate(v[2]));
    }
    let n = s.kinds.len() as f64;
    println!("  all kinds precision {:.3} recall {:.3}, mean of kinds {:.3} / {:.3}", t[0] as f64 / (t[0] + t[1]) as f64, t[0] as f64 / (t[0] + t[2]) as f64, p / n, r / n);
    println!("  whole note right {}/{}, outcome right {}/{}", s.all_kinds, s.notes, s.outcome, s.notes);
    println!("  moment exact {}/{}, right place {}/{}, times read where none was written {}", s.exact, s.moments, s.near, s.moments, s.false_times);
    println!("  edits proposed {}, of the wrong kind {:?}", s.edits, s.wrong_edits);
    println!("  edit values right {}/{} {:?}", s.values - s.wrong_values.len(), s.values, s.wrong_values);
    println!("  edits proposed without being asked for {:?}\n  edits not proposed {:?}", s.bold, s.timid);
    for m in &s.misses {
        println!("    {m}");
    }
}

fn floor(s: &Score, kinds: f64, place: f64, outcome: f64, bold: usize) {
    assert!(s.all_kinds as f64 >= kinds * s.notes as f64 && s.near as f64 >= place * s.moments as f64 && s.outcome as f64 >= outcome * s.notes as f64);
    assert!(s.bold.len() <= bold && s.wrong_edits.is_empty());
}

#[test]
fn practice_notes() {
    let s = score(include_str!("notes/practice.txt"));
    show("practice", &s);
    assert!(s.notes >= 150);
    floor(&s, 0.98, 0.98, 0.98, 0);
}

#[test]
fn notes_are_never_the_same_in_both_sets() {
    // The careful sets hold the note in their second field.
    let set = |t: &'static str, field: usize| t.lines().map(|l| l.split('|').nth(field).unwrap().to_lowercase()).collect::<std::collections::HashSet<_>>();
    let sets = [
        set(include_str!("notes/practice.txt"), 0), set(include_str!("notes/heldout.txt"), 0), set(include_str!("notes/blind.txt"), 0),
        set(include_str!("notes/careful.txt"), 1), set(include_str!("notes/careful2.txt"), 1), set(include_str!("notes/careful3.txt"), 1), set(include_str!("notes/careful4.txt"), 1), set(include_str!("notes/careful5.txt"), 1), set(include_str!("notes/careful6.txt"), 1), set(include_str!("notes/levels.txt"), 1),
    ];
    for (i, a) in sets.iter().enumerate() {
        assert!(sets[i + 1..].iter().all(|b| a.is_disjoint(b)));
    }
}

#[test]
fn heldout_notes() {
    // The first run scored 99 of 103 before its misses were used to improve the rules.
    let s = score(include_str!("notes/heldout.txt"));
    show("held out", &s);
    floor(&s, 0.96, 0.98, 0.96, 0);
}

#[test]
fn blind_notes() {
    // The first run scored 86 of 110. That is the number to expect on new notes, not today's.
    let s = score(include_str!("notes/blind.txt"));
    show("blind", &s);
    floor(&s, 0.9, 0.95, 0.94, 1);
}

/// The fields of an edit that a hand-written answer names, such as "op:remove from:250".
fn fits(edit: &serde_json::Value, answer: &str) -> bool {
    answer.split(' ').all(|w| {
        let (k, v) = w.split_once(':').unwrap();
        edit[k].as_str().map_or(edit[k].is_number() && edit[k].as_f64() == v.parse().ok(), |e| e == v)
    })
}

/// Requests that are ready, and notes that must not become an edit but did.
fn careful(name: &str, text: &str) -> (usize, usize, Vec<String>) {
    let (mut plain, mut traps, mut fell, mut missed) = (0, 0, Vec::new(), Vec::new());
    for line in text.lines() {
        let f: Vec<&str> = line.split('|').collect();
        let r = review(f[1]);
        let edits: Vec<_> = r["proposals"].as_array().unwrap().iter().filter(|p| p["status"] == "ready").map(|p| &p["edit"]).collect();
        if f[0] == "edit" {
            plain += 1;
            if !matches!(edits[..], [e] if fits(e, f[2])) {
                missed.push(format!("  {} got {} {}", f[1], r["proposals"][0]["edit"], r["proposals"][0]["question"]));
            }
        } else {
            traps += 1;
            fell.extend(edits.first().map(|e| format!("  {} got {e}", f[1])));
        }
    }
    println!("{name}: {} of {plain} plain requests ready, {} of {traps} others became an edit\n{}\n{}", plain - missed.len(), fell.len(), missed.join("\n"), fell.join("\n"));
    (plain, plain - missed.len(), fell)
}

#[test]
fn careful_notes() {
    // Written before the rules that ask about words they do not know, by the same person. First run: 34 of 40 wrong edits.
    let (plain, ready, fell) = careful("careful", include_str!("notes/careful.txt"));
    assert!(fell.is_empty() && ready * 10 >= plain * 9);
}

#[test]
fn careful_notes_after_the_rules() {
    let (plain, ready, fell) = careful("careful, second set", include_str!("notes/careful2.txt"));
    let (more, good, fell_again) = careful("careful, third set", include_str!("notes/careful3.txt"));
    assert!(fell_again.is_empty() && good * 5 >= more * 4);
    let (more, good, fell_again) = careful("careful, fourth set", include_str!("notes/careful4.txt"));
    assert!(fell_again.is_empty() && good * 5 >= more * 4);
    let (more, good, fell_again) = careful("careful, fifth set", include_str!("notes/careful5.txt"));
    assert!(fell_again.is_empty() && good * 5 >= more * 4);
    let (more, good, fell_again) = careful("careful, sixth set", include_str!("notes/careful6.txt"));
    assert!(fell_again.is_empty() && good * 5 >= more * 4);
    assert!(fell.is_empty() && ready * 10 >= plain * 9);
}

#[test]
fn a_note_never_gives_the_opposite_or_a_far_larger_cut() {
    let cut = |from: i64, to: i64| json!({"op": "remove", "from": from * 25, "to": to * 25});
    // Each note, with the edit that it must not become. Another edit or a question is fine.
    let cases = [
        ("0:10-0:14 I would not cut this at all", cut(10, 14)),
        ("Cut everything except 0:12-0:15", cut(12, 15)),
        ("Can we keep 0:12-0:15 and lose the rest?", cut(12, 15)),
        ("0:12-0:15 was cut too tight, give it more room", cut(12, 15)),
        ("Last week I said to cut 0:12-0:15. Ignore that.", cut(12, 15)),
        ("0:12-0:16 cut 1 second from this", cut(12, 16)),
        ("Lose half of shot 2", cut(12, 30)),
        ("0:12-0:16 cut this in half", cut(12, 16)),
        ("Remove the logo from 0:10 to 0:12", cut(10, 12)),
        ("0:10-0:12 take out the stain on her shirt", cut(10, 12)),
        ("0:04-0:06 delete the watermark", cut(4, 6)),
        ("Remove the title animation at 0:03", json!({"op": "delete", "clips": ["title1"]})),
        ("Lower the music by 6 dB except from 0:10 to 0:20", json!({"op": "level", "clips": ["music"], "from": 250, "to": 500, "db": -6.0})),
    ];
    let wrong: Vec<&str> = cases.iter().filter(|(note, bad)| review(note)["proposals"].as_array().unwrap().iter().any(|p| p["edit"] == *bad)).map(|c| c.0).collect();
    assert!(wrong.is_empty(), "{} of {} notes became an edit that nobody asked for:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

#[test]
fn a_loudness_with_a_minus_is_asked_and_never_guessed() {
    let (plain, ready, fell) = careful("levels", include_str!("notes/levels.txt"));
    assert!(fell.is_empty() && ready == plain);
}

/// One letter for each proposal: ready, question, withdrawn, or nothing to do.
fn letters(r: &serde_json::Value) -> String {
    let mut out = String::new();
    let mut note = 0;
    for p in r["proposals"].as_array().unwrap() {
        let n = p["note"].as_u64().unwrap();
        out += if out.is_empty() { "" } else if n == note { "+" } else { " " };
        note = n;
        out += match p["status"].as_str().unwrap() { "ready" => "r", "question" => "q", "withdrawn" => "w", _ => "n" };
    }
    out
}

/// Lists with a direct "ignore the last note". A label says what the writer meant. "h" is an edit that may have been taken
/// back: it stays ready, and what protects it is that approving everything leaves it out (tests/alone.rs).
fn cancels(name: &str, text: &str) {
    let (mut wrong, mut asked, mut right, mut unclear, mut stopped) = (Vec::new(), 0, 0, 0, 0);
    for line in text.lines() {
        let (want, notes) = line.split_once('|').unwrap();
        let r = review(&notes.replace(" // ", "\n"));
        let got = letters(&r);
        assert_eq!(got.len(), want.len(), "{notes}");
        let pairs: Vec<(char, char)> = got.chars().zip(want.chars()).collect();
        // Taken back where nobody asked for it. A cancelling note that did its work is no loss.
        let cancels = r["proposals"].as_array().unwrap().iter().map(|p| p["kind"] == "cancel");
        if pairs.iter().filter(|x| !" +".contains(x.0)).zip(cancels).any(|((g, w), cancel)| *g == 'w' && !"wh".contains(*w) && !cancel) {
            wrong.push(format!("  {notes}\n    wanted {want} got {got}"));
        }
        stopped += pairs.iter().filter(|(g, w)| *g != 'r' && *w == 'r').count();
        asked += pairs.iter().filter(|(g, w)| *g != 'w' && *w == 'w').count();
        // The same request twice, or "never mind" twice. It keeps footage, and the note says who took it back.
        unclear += pairs.iter().filter(|(g, w)| *g == 'w' && *w == 'h').count();
        right += pairs.iter().filter(|(g, w)| *g == 'w' && *w == 'w').count();
    }
    println!("{name}: {right} notes withdrawn as meant, {asked} asked about instead, {unclear} withdrawn where the label is unsure, {stopped} clean edits not ready, {} lists with a note withdrawn that was not meant\n{}", wrong.len(), wrong.join("\n"));
    // The one clean edit that is asked about has a word the rules do not know, "undoes".
    assert!(wrong.is_empty() && stopped <= 1 && unclear <= 2 && asked * 10 <= right + asked);
}

#[test]
fn direct_orders_take_back_exactly_the_note_they_mean() {
    cancels("cancels", include_str!("notes/cancels.txt"));
    cancels("cancels, second set", include_str!("notes/cancels2.txt"));
    cancels("cancels, third set", include_str!("notes/cancels3.txt"));
    cancels("cancels, fourth set", include_str!("notes/cancels4.txt"));
    cancels("cancels, fifth set", include_str!("notes/cancels5.txt"));
}

#[test]
fn a_note_that_was_taken_back_in_any_way_is_not_made_by_approving_everything() {
    let mut lists = 0;
    for text in [include_str!("notes/takebacks.txt"), include_str!("notes/takebacks2.txt"), include_str!("notes/takebacks3.txt"), include_str!("notes/takebacks4.txt"), include_str!("notes/takebacks5.txt")] {
        for line in text.lines() {
            let (n, list) = line.split_once('|').map(|(n, l)| (n.parse::<u64>().unwrap(), l)).unwrap();
            let r = review(&list.replace(" // ", "\n"));
            let all = r["proposals"].as_array().unwrap();
            assert!(all.iter().any(|p| p["note"] == n && (p["edit"].is_object() || p["status"] == "withdrawn")), "no edit to take back: {line}");
            let dir = tempfile::tempdir().unwrap();
            let done = run_in("apply-notes", dir.path(), &json!({"movie": movie(), "review": r, "approve": "all"})).unwrap();
            assert_eq!((&done["changes"], read(&done["movie"]) == movie()), (&json!([]), true), "{line}");
            // A person who looks at the edit sees the note that takes it back.
            let p = all.iter().find(|p| p["note"] == n).unwrap();
            if p["edit"].is_object() && r["notes"].as_array().unwrap().len() > 1 {
                let c = &p["check"];
                assert!(c["notes"].as_array().unwrap().iter().any(|x| x.as_u64() != Some(n)) || c["unread_lines"] != json!([]), "{line} {c}");
            }
            lists += 1;
        }
    }
    println!("{lists} take-backs, and none of their edits was made");
    assert!(lists > 200);
}
