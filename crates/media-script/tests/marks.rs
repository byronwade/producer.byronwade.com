//! Marks on shots after several revisions: each one must be true of the script as it is now.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const DOOR: &str = "The door slams shut.";
const HALL: &str = "Petra lights a candle on the stairs.";

/// Scenes as (heading, lines), with or without numbers of their own.
type Page<'a> = Vec<(&'a str, Vec<&'a str>)>;
/// What it is, three versions, and what the marks say after the second and the third.
type Case<'a> = (&'a str, [Page<'a>; 3], [Vec<String>; 2]);

fn write(b: &Bench, page: &[(&str, Vec<&str>)]) -> PathBuf {
    b.file("page.fountain", page.iter().map(|(h, l)| format!("{h}\n\n{}\n\n", l.join("\n\n"))).collect::<String>())
}

fn three<'a>(hall: &[&'a str], bridge: &[&'a str], barn: &[&'a str]) -> Page<'a> {
    vec![
        ("INT. HALL - DAY", [&[HALL], hall].concat()),
        ("EXT. BRIDGE - NIGHT", [&["Rain hammers the old iron rails."], bridge].concat()),
        ("INT. BARN - DAY", [&["Hay covers the broken cart."], barn].concat()),
    ]
}

fn approve(b: &Bench, page: &[(&str, Vec<&str>)]) -> PathBuf {
    b.ok("script-shots", json!({"file": write(b, page), "approve": true, "accept_omitted": true})).1
}

/// The new shot list, once the comparison is known to say the same about every shot.
fn both(b: &Bench, page: &[(&str, Vec<&str>)], previous: &Path) -> (Value, PathBuf) {
    let file = write(b, page);
    let (told, compared) = b.ok("script-compare", json!({"file": file, "previous": previous}));
    let (made, saved) = b.ok("script-shots", json!({"file": file, "previous": previous}));
    let said: Vec<(&Value, Vec<&Value>)> = list(&told["shots"]).iter().filter(|x| x["scene_status"] != "removed" && x["scene_status"] != "omitted")
        .map(|x| (&x["shot"], list(&x["scene_notes"]).iter().filter(|n| s(n).starts_with("The ")).chain(list(&x["reasons"])).collect())).collect();
    for (shot, why) in &said {
        let row = list(&told["shots"]).iter().find(|x| x["shot"] == **shot).unwrap();
        assert_eq!(row["affected"], !why.is_empty(), "{row}");
    }
    let marks: Vec<(&Value, Vec<&Value>)> = list(&made["shots"]).iter().filter(|x| said.iter().any(|y| *y.0 == x["id"])).map(|x| (&x["id"], list(&x["needs_check"]).iter().collect())).collect();
    let sorted = |mut v: Vec<(&Value, Vec<&Value>)>| { v.sort_by_key(|x| s(x.0).to_string()); format!("{v:#?}") };
    assert_eq!(sorted(said), sorted(marks));
    // A comparison in between, or the same file once more, changes nothing.
    for previous in [&compared, &saved] {
        let again = b.ok("script-shots", json!({"file": file, "previous": previous})).0;
        assert_eq!(again["shots"].to_string().replace("\"version\":1", "\"version\":0"), made["shots"].to_string().replace("\"version\":1", "\"version\":0"));
    }
    (made, saved)
}

fn marks(r: &Value) -> Vec<&str> {
    let mut all: Vec<&str> = list(&r["shots"]).iter().flat_map(|x| list(&x["needs_check"])).map(s).collect();
    all.dedup();
    all
}

fn uncovered(r: &Value, text: &str) -> bool {
    list(&r["omitted_beats"]).iter().any(|x| x["text"] == text)
}

#[test]
fn a_mark_is_true_after_the_second_revision() {
    let b = Bench::new();
    let moved = |n: usize, t: &str| vec![format!("This line moved to scene {n}: {t}")];
    let on_top = |mut p: Page<'static>| { p.insert(0, ("EXT. ROAD - DAY", vec!["A bus idles by the milestone."])); p };
    let numbered = |p: Page<'static>| -> Page<'static> { p.into_iter().map(|(h, l)| (match h { "INT. HALL - DAY" => "INT. HALL - DAY #4#", "EXT. BRIDGE - NIGHT" => "EXT. BRIDGE - NIGHT #7#", "INT. BARN - DAY" => "INT. BARN - DAY #9#", h => h }, l)).collect() };
    let yes = "MARA\nYes.";
    let gone = |t: &str| vec![format!("The script no longer says: {t}")];
    let first = || three(&[DOOR], &[], &[]);
    let second = || three(&[], &[DOOR], &[]);
    let (heavy, song) = ("The heavy door slams.", "Owls call from the rafters.");
    let read = |t: &str| vec![format!("This line changed or is read differently now: {t}")];
    let cases: Vec<Case> = vec![
        ("a scene is added on top", [first(), second(), on_top(second())], [moved(2, DOOR), moved(3, DOOR)]),
        ("it comes back", [first(), second(), first()], [moved(2, DOOR), vec![]]),
        ("it moves on", [first(), second(), three(&[], &[], &[DOOR])], [moved(2, DOOR), moved(3, DOOR)]),
        ("it is cut", [numbered(first()), numbered(second()), numbered(three(&[], &[], &[]))], [moved(7, DOOR), gone(DOOR)]),
        ("numbers of their own hold", [numbered(first()), numbered(second()), on_top(numbered(second()))], [moved(7, DOOR), moved(7, DOOR)]),
        ("cut, then put back", [first(), three(&[], &[], &[]), first()], [gone(DOOR), vec![]]),
        ("cut, then put elsewhere", [first(), three(&[], &[], &[]), three(&[], &[], &[DOOR])], [gone(DOOR), moved(3, DOOR)]),
        ("a short line moves, then something else changes", [three(&[yes], &[], &[]), three(&[], &[yes], &[]), three(&[], &[yes], &[song])], [moved(2, "Yes."), moved(2, "Yes.")]),
        ("a short line comes back", [three(&[yes], &[], &[]), three(&[], &[yes], &[]), three(&[yes], &[], &[])], [moved(2, "Yes."), vec![]]),
        ("reworded, then something else changes", [first(), three(&[heavy], &[], &[]), three(&[heavy], &[], &[song])], [read(DOOR), read(DOOR)]),
        ("reworded, then as it was", [first(), three(&[heavy], &[], &[]), first()], [read(DOOR), vec![]]),
    ];
    for (name, [one, two, three], [after_two, after_three]) in cases {
        println!("{name}");
        let (r, saved) = both(&b, &two, &approve(&b, &one));
        assert_eq!(marks(&r), after_two, "{name}");
        let (r, _) = both(&b, &three, &saved);
        assert_eq!(marks(&r), after_three, "{name}");
        if after_three.is_empty() {
            assert!(!uncovered(&r, DOOR) && !uncovered(&r, "Yes."), "{name}: {}", r["omitted_beats"]);
            assert_eq!(r["versions"], json!([]), "{name}");
        }
    }
}

/// The time of a scene is a mark like any other.
#[test]
fn a_changed_setting_is_measured_again_too() {
    let b = Bench::new();
    let at = |time: &'static str| vec![(time, vec![HALL, DOOR]), ("EXT. BRIDGE - NIGHT", vec!["Rain hammers the old iron rails."])];
    let (day, night, dusk) = (at("INT. HALL - DAY"), at("INT. HALL - NIGHT"), at("INT. HALL - DUSK"));
    let (r, saved) = both(&b, &night, &approve(&b, &day));
    assert_eq!(marks(&r), ["The time changed from DAY to NIGHT"]);
    assert_eq!(marks(&both(&b, &dusk, &saved).0), ["The time changed from DAY to DUSK"]);
    assert_eq!(marks(&both(&b, &day, &saved).0), Vec::<&str>::new());
}

/// Once a person has looked, the shot is measured from there.
#[test]
fn an_approved_or_edited_shot_starts_afresh() {
    let b = Bench::new();
    let (one, two) = (three(&[DOOR], &[], &[]), three(&[], &[DOOR], &[]));
    let (r, saved) = both(&b, &two, &approve(&b, &one));
    let marked = list(&r["shots"]).iter().find(|x| !list(&x["needs_check"]).is_empty()).unwrap()["id"].clone();
    for done in [json!({"approve": true, "accept_omitted": true}), json!({"edits": [{"do": "change", "shot": marked, "set": {"framing": "wide"}}]})] {
        let mut c = done.clone();
        (c["file"], c["previous"]) = (json!(write(&b, &two)), json!(saved));
        let (r, fresh) = b.ok("script-shots", c);
        assert_eq!((marks(&r).len(), &r["versions"]), (0, &json!([])));
        assert!(marks(&both(&b, &two, &fresh).0).is_empty());
        assert!(marks(&both(&b, &three(&[], &[], &[DOOR]), &fresh).0).iter().all(|m| *m == format!("This line moved to scene 3: {DOOR}")));
    }
}

#[test]
fn shots_that_waited_for_their_scene_are_measured_when_it_returns() {
    let b = Bench::new();
    let pages = |hall: Option<&[&'static str]>, bridge: &[&'static str]| {
        let mut p = three(hall.unwrap_or_default(), bridge, &[]);
        if hall.is_none() {
            p[0] = ("OMITTED", vec![]);
        }
        p
    };
    let first = approve(&b, &pages(Some(&["She hums an old song.", DOOR]), &[]));
    let (r, marked) = both(&b, &pages(Some(&["She hums an old song."]), &[DOOR]), &first);
    assert_eq!(marks(&r), [format!("This line moved to scene 2: {DOOR}")]);
    for previous in [&first, &marked] {
        let (away, saved) = both(&b, &pages(None, &[DOOR]), previous);
        assert!(marks(&away).is_empty() && !list(&away["orphaned_shots"]).is_empty());
        assert_eq!(marks(&both(&b, &pages(Some(&["She hums an old song."]), &[DOOR]), &saved).0), [format!("This line moved to scene 2: {DOOR}")]);
        assert_eq!(marks(&both(&b, &pages(Some(&["She hums an old song.", DOOR]), &[]), &saved).0), Vec::<&str>::new());
    }
}

/// A list saved by an earlier build holds only the sentence. It is not repeated as if it were known.
#[test]
fn an_old_finished_sentence_is_not_repeated() {
    let b = Bench::new();
    let (_, saved) = both(&b, &three(&[], &[DOOR], &[]), &approve(&b, &three(&[DOOR], &[], &[])));
    let mut old: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    fn strip(v: &mut Value) {
        match v {
            Value::Object(o) => { o.remove("unchecked"); o.remove("versions"); o.values_mut().for_each(strip) }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut old);
    std::fs::write(&saved, old.to_string()).unwrap();
    let (r, saved) = both(&b, &three(&[], &[], &[DOOR]), &saved);
    assert_eq!(marks(&r), ["This shot was marked in an earlier version and has not been checked since"]);
    assert_eq!(marks(&both(&b, &three(&[], &[], &[]), &saved).0), marks(&r));
}

/// Six revisions in a row by a known plan: lines move, go and return, and scenes appear on top. The
/// plan alone says where each line is, without this crate's code.
#[test]
fn random_revisions_never_leave_an_untrue_mark() {
    let words = ["lamp", "river", "copper", "orchid", "engine", "saddle", "ticket", "violet", "marble", "whistle", "ledger", "candle", "anchor", "pepper", "velvet", "magnet", "harbor", "tunnel", "garlic", "mirror"];
    let mut seed = 77u64;
    let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % n as u64) as usize };
    let (mut checked, mut seen) = (0, [0; 3]);
    for _ in 0..4 {
        let b = Bench::new();
        const N: usize = 5;
        let fixed: Vec<String> = (0..N + 6).map(|i| format!("Nobody moves the {} beside stone {i}.\n\nWind bends reed {i} toward the {}.", words[i], words[19 - i])).collect();
        let lines: Vec<(usize, String)> = (0..12).map(|i| (i % N, if i % 4 == 3 { format!("MARA\n{}{i}.", words[i]) } else { format!("Old{i} {}s{i} drift{i} past{i} {}s{i}.", words[i], words[next(20)]) })).collect();
        // No two lines share a word, so a cut line is never taken for a reworded one.
        // Scenes in order, and the scene of each line.
        let (mut order, mut at): (Vec<usize>, Vec<Option<usize>>) = ((0..N).collect(), lines.iter().map(|l| Some(l.0)).collect());
        let page = |order: &[usize], at: &[Option<usize>]| -> String {
            order.iter().map(|k| format!("INT. ROOM {} - DAY\n\n{}\n\n{}", words[*k], fixed[*k], lines.iter().zip(at).filter(|(_, a)| **a == Some(*k)).map(|(l, _)| format!("{}\n\n", l.1)).collect::<String>())).collect()
        };
        let (_, mut saved) = b.ok("script-shots", json!({"file": b.file("p.fountain", page(&order, &at)), "approve": true, "accept_omitted": true}));
        for round in 0..6 {
            for _ in 0..3 {
                let l = next(lines.len());
                at[l] = match next(4) { 0 => None, 1 => Some(lines[l].0), _ => Some(order[next(order.len())]) };
            }
            if next(2) == 0 {
                order.insert(0, N + round);
            }
            let file = b.file("p.fountain", page(&order, &at));
            let told = b.ok("script-compare", json!({"file": file, "previous": saved})).0;
            let (r, new) = b.ok("script-shots", json!({"file": file, "previous": saved}));
            // Drafts of a scene nobody has worked on are drawn anew, so only approved ones carry marks.
            for (x, y) in list(&told["shots"]).iter().filter(|t| list(&r["edited_scenes"]).contains(&t["scene"])).map(|t| (t, list(&r["shots"]).iter().find(|m| m["id"] == t["shot"]).unwrap())) {
                assert_eq!(x["reasons"], y["needs_check"]);
            }
            let mut said: Vec<&str> = list(&r["shots"]).iter().flat_map(|x| list(&x["needs_check"])).map(s).collect();
            said.sort();
            said.dedup();
            let mut want: Vec<String> = lines.iter().zip(&at).filter(|(l, a)| **a != Some(l.0)).map(|(l, a)| {
                let text = l.1.trim_start_matches("MARA\n");
                a.map_or(format!("The script no longer says: {text}"), |a| format!("This line moved to scene {}: {text}", order.iter().position(|o| *o == a).unwrap() + 1))
            }).collect();
            want.sort();
            assert_eq!(said, want, "round {round}");
            (checked, seen[0], seen[1]) = (checked + lines.len(), seen[0] + want.iter().filter(|w| w.contains("moved")).count(), seen[1] + want.iter().filter(|w| w.contains("no longer")).count());
            seen[2] = seen[2].max(list(&r["versions"]).len());
            saved = new;
        }
    }
    println!("{checked} lines checked: {} moved, {} gone, up to {} earlier versions kept", seen[0], seen[1], seen[2]);
    assert!(seen[0] > 50 && seen[1] > 20);
}
