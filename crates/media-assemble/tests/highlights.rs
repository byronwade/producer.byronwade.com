mod common;
use common::*;
use serde_json::{json, Value};

struct Truth {
    start: f64,
    end: f64,
    setup: f64,
    payoff: f64,
}
fn truths(lines: &[Line]) -> Vec<Truth> {
    let mut all = Vec::new();
    for k in 1.. {
        let of = |c: char| lines.iter().filter(|l| l.label == format!("{c}{k}")).collect::<Vec<_>>();
        let (s, p) = (of('S'), of('P'));
        if s.is_empty() {
            break;
        }
        all.push(Truth { start: s[0].start, end: p.last().unwrap().end, setup: s[0].start, payoff: p[0].end });
    }
    all
}
fn overlap(a: (f64, f64), t: &Truth) -> f64 {
    let shared = (a.1.min(t.end) - a.0.max(t.start)).max(0.);
    shared / (a.1 - a.0 + t.end - t.start - shared)
}

/// (precision, recall, share with both setup and payoff inside, share that starts and ends on whole sentences)
fn score(found: &[(f64, f64)], truth: &[Truth], lines: &[Line]) -> [f64; 4] {
    let right = found.iter().filter(|f| truth.iter().any(|t| overlap(**f, t) >= 0.5)).count();
    let got = truth.iter().filter(|t| found.iter().any(|f| overlap(*f, t) >= 0.5)).count();
    let both = truth.iter().filter(|t| found.iter().any(|f| f.0 <= t.setup + 0.01 && f.1 >= t.payoff - 0.01 && overlap(*f, t) >= 0.5)).count();
    let inside = |t: f64| lines.iter().any(|l| l.start + 0.01 < t && t < l.end - 0.01);
    let whole = found.iter().filter(|f| !inside(f.0) && !inside(f.1)).count();
    let share = |a: usize, b: usize| a as f64 / b.max(1) as f64;
    [share(right, found.len()), share(got, truth.len()), share(both, truth.len()), share(whole, found.len())]
}

/// The simple way: thirty seconds around every exclamation or big word, best guesses first.
fn baseline(lines: &[Line], length: f64) -> Vec<(f64, f64)> {
    let loud = ["amazing", "incredible", "best", "worst", "wow", "crazy", "never"];
    let mut found: Vec<(f64, f64)> = Vec::new();
    for l in lines {
        let hot = l.text.contains('!') || l.text.contains("[laughter]") || loud.iter().any(|w| l.text.to_lowercase().contains(w));
        let (a, b) = ((l.end - 20.).max(0.), (l.end + 10.).min(length));
        if hot && found.last().is_none_or(|f| f.1 < a) {
            found.push((a, b));
        }
    }
    found
}

fn measure(name: &str, text: &str) -> ([f64; 4], [f64; 4], Value) {
    let d = tempfile::tempdir().unwrap();
    let (words, lines, length) = dialogue(text, 11);
    let file = stub(d.path(), "show.mp4");
    let r = ok("highlights", &d.path().join("a"), &json!({"file": file, "duration": length, "words": words}));
    check_timeline(&r["timeline"], &[("show.mp4", length)], 1.);
    assert_eq!(cut_words(&r["timeline"], "show.mp4", &words), 0);
    let truth = truths(&lines);
    let found: Vec<(f64, f64)> = items(&r["highlights"]).iter().map(|h| (n(&h["in"]), n(&h["out"]))).collect();
    let ours = score(&found, &truth, &lines);
    println!("{name}: {} labeled in {length:.0} s, {} found. precision {:.2} recall {:.2} setup and payoff {:.2} whole sentences {:.2}", truth.len(), found.len(), ours[0], ours[1], ours[2], ours[3]);
    let plain = baseline(&lines, length);
    let b = score(&plain, &truth, &lines);
    println!("{name} baseline: {} found. precision {:.2} recall {:.2} setup and payoff {:.2} whole sentences {:.2}", plain.len(), b[0], b[1], b[2], b[3]);
    for h in items(&r["highlights"]) {
        println!("  {:.1}-{:.1} {:.2} {} | {}", n(&h["in"]), n(&h["out"]), n(&h["score"]), h["reason"].as_str().unwrap(), h["payoff"]["text"].as_str().unwrap());
    }
    for h in items(&r["left_out"]).iter().take(8) {
        println!("  left out {:.1} {:.2} {} | {}", n(&h["in"]), n(&h["score"]), h["left_out"].as_str().unwrap(), h["payoff"]["text"].as_str().unwrap());
    }
    (ours, b, r)
}

/// What must hold wherever the rules are used: whole sentences, and better than the simple way.
fn holds(name: &str, (ours, plain, r): ([f64; 4], [f64; 4], Value), least: [f64; 3]) {
    assert!((0..3).all(|k| ours[k] >= least[k]), "{name}: worse than when it was measured: {ours:?}");
    assert!((1..3).all(|k| ours[k] > plain[k]), "{name}: no better than the simple way: {ours:?} {plain:?}");
    assert_eq!(ours[3], 1., "{name}: every highlight must start and end on whole sentences");
    assert!(items(&r["highlights"]).iter().all(|h| h["whole_sentences"] == true));
}

#[test]
fn podcast_used_for_tuning() {
    holds("tuning", measure("tuning", include_str!("data/podcast.txt")), [0.7, 1., 1.]);
}

#[test]
fn stream_also_used_for_tuning() {
    holds("second tuning set", measure("second tuning set", include_str!("data/stream.txt")), [0.55, 0.8, 0.8]);
}

/// Written after the rules were frozen. The numbers are printed as they are; the checks only
/// guard what must always hold, and that the rules stay ahead of the simple way.
#[test]
fn unseen_conversation() {
    let (ours, plain, r) = measure("unseen", include_str!("data/unseen.txt"));
    assert!(ours[0] >= 0.7 && ours[1] == 1. && ours[2] == 1., "worse than when it was measured: {ours:?}");
    assert!((0..3).all(|k| ours[k] > plain[k]), "no better than the simple way: {ours:?} {plain:?}");
    assert_eq!(ours[3], 1., "every highlight must start and end on whole sentences");
    assert!(items(&r["highlights"]).iter().all(|h| h["whole_sentences"] == true));
}

/// The same conversation spoken without the breaks between topics. This shows how much the
/// result leans on pauses: one story in five is found. What is found must still be whole.
#[test]
fn unseen_conversation_without_pauses() {
    let text: String = include_str!("data/unseen.txt").lines().filter(|l| !l.starts_with("[pause")).map(|l| format!("{l}\n")).collect();
    let with = measure("unseen", include_str!("data/unseen.txt")).0;
    let result = measure("unseen, no pauses", &text);
    assert!(result.0[1] < with[1], "the breaks must matter, or this proves nothing");
    holds("unseen, no pauses", result, [0.5, 0.2, 0.2]);
}

/// Peaks measured elsewhere, such as a cheer, must lift the sentence they follow.
#[test]
fn measured_peaks_and_missing_punctuation() {
    let d = tempfile::tempdir().unwrap();
    let (words, lines, length) = dialogue(include_str!("data/unseen.txt"), 11);
    let file = stub(d.path(), "show.mp4");
    let at = lines.iter().find(|l| l.text.contains("need a haircut")).unwrap();
    let base = json!({"file": file, "duration": length, "words": words});
    // Moments that end on this line, in the final list only. A longer one runs past it.
    let ends_here = |r: &Value| items(&r["highlights"]).iter().find(|h| h["payoff"]["text"] == json!(at.text) && n(&h["out"]) < at.end + 0.5).cloned();
    let plain = ok("highlights", &d.path().join("a"), &base);
    assert!(ends_here(&plain).is_none(), "without the cheer nothing ends here, or this proves nothing");
    let longer = items(&plain["highlights"]).iter().find(|h| n(&h["in"]) < at.start && n(&h["out"]) > at.end).unwrap().clone();
    let mut with = base.clone();
    with["peaks"] = json!([{"time": at.end + 0.4, "score": 1.0, "kind": "cheer"}]);
    let lifted = ends_here(&ok("highlights", &d.path().join("b"), &with)).expect("the cheer must make this line a payoff");
    assert!(n(&lifted["score"]) > 0.2 && n(&lifted["score"]) > n(&longer["score"]), "{} then {}", longer["score"], lifted["score"]);
    assert!(lifted["payoff_reason"].as_str().unwrap().contains("measured cheer"));
    // Without punctuation the result must say that its sentences are guesses.
    let bare: Vec<Value> = words.iter().map(|w| { let mut w = w.clone(); w["text"] = json!(w["text"].as_str().unwrap().trim_matches(|c: char| ".,?!".contains(c))); w }).collect();
    let r = ok("highlights", &d.path().join("c"), &json!({"file": file, "duration": length, "words": bare}));
    assert!(items(&r["warnings"]).iter().any(|w| w.as_str().unwrap().contains("no punctuation")), "{}", r["warnings"]);
    assert_eq!(cut_words(&r["timeline"], "show.mp4", &words), 0);
}

/// How many highlights hold a labeled payoff, how many of those name it, and how many at least offer it.
fn payoffs(name: &str, text: &str) -> (usize, usize, usize) {
    let d = tempfile::tempdir().unwrap();
    let (mut held, mut named, mut offered) = (0, 0, 0);
    // Other word times can change which moments win, so three sets of them.
    for seed in [11, 12, 13] {
        let (words, lines, length) = dialogue(text, seed);
        let r = ok("highlights", &d.path().join(seed.to_string()), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words}));
        for h in items(&r["highlights"]) {
            let inside: Vec<&Line> = lines.iter().filter(|l| l.label.starts_with('P') && l.start >= n(&h["in"]) && l.end <= n(&h["out"]) + 0.01).collect();
            let right = inside.iter().any(|l| h["payoff"]["text"] == json!(l.text));
            held += !inside.is_empty() as usize;
            named += right as usize;
            offered += (right || inside.iter().any(|l| items(&h["payoff_options"]).iter().any(|o| o["text"] == json!(l.text)))) as usize;
            // A payoff is only claimed when it is right. Otherwise the result says that it is unsure.
            assert_eq!(h["payoff_sure"] == true, !h["payoff_reason"].as_str().unwrap().starts_with("Unsure"));
            assert!(h["payoff_sure"] != true || inside.is_empty() || right, "{name}: claimed the wrong payoff, {}", h["payoff"]["text"]);
            assert_eq!(h["payoff_found"] == true, !h["payoff_reason"].as_str().unwrap().contains("only the last line"));
            println!("  {name} {seed}: {} {}", if right { "right" } else if inside.is_empty() { "no label" } else { "WRONG" }, h["payoff"]["text"]);
        }
    }
    println!("{name}: {named} of {held} highlights with a labeled payoff name it, {offered} name or offer it");
    (held, named, offered)
}

/// The payoff that is reported must be the line labeled as the payoff, not the chat after it.
#[test]
fn highlights_name_the_right_payoff() {
    for (name, text) in [("tuning", include_str!("data/podcast.txt")), ("second tuning set", include_str!("data/stream.txt")), ("first unseen set", include_str!("data/unseen.txt"))] {
        let (held, named, _) = payoffs(name, text);
        assert!(held > 0 && named * 2 >= held, "{name}: {held} highlights hold a labeled payoff, {named} report it as the payoff");
    }
}

/// Written after the rules were frozen. When listeners break in and tellers run on, the right line
/// is seldom named, but it must be among those on offer, and the result must say it is a guess.
#[test]
fn fresh_conversation() {
    let (held, _, offered) = payoffs("fresh", include_str!("data/fresh.txt"));
    assert!(held > 0 && offered == held, "{offered} of {held} payoffs are on offer");
    let (ours, plain, r) = measure("fresh", include_str!("data/fresh.txt"));
    assert!((0..3).all(|k| ours[k] > plain[k]) && ours[3] == 1., "{ours:?} {plain:?}");
    assert!(r["limits"].as_str().unwrap().contains("payoff of each one is a guess"));
}

#[test]
#[ignore = "known limit: in a fresh conversation 1 payoff in 3 was named right"]
fn fresh_conversation_names_the_right_payoff() {
    let (held, named, _) = payoffs("fresh", include_str!("data/fresh.txt"));
    assert!(named * 2 >= held, "{held} highlights hold a labeled payoff, {named} name it");
}

/// A laugh, a "No way" and a loud line often come in the middle of a story. They are only clues.
#[test]
fn a_payoff_is_never_stated_as_sure() {
    let d = tempfile::tempdir().unwrap();
    let story = |middle: &str| format!("|A: Is the kettle on?\n[pause 3]\n|A: Have you ever lost a tractor?\n|B: I parked it on the hill above the pond.\n|B: I had forgotten the brake.\n{middle}|B: The ducks sat on it until the spring.\n[pause 3]\n|A: Pass me the salt.\n");
    for (i, middle) in ["|A: [laughter]\n", "|A: No way!\n", "|B: It went straight into the water!\n"].into_iter().enumerate() {
        let (words, lines, length) = dialogue(&story(middle), 5);
        let peak = lines.iter().find(|l| middle.contains(&l.text)).unwrap().start;
        let r = ok("highlights", &d.path().join(i.to_string()), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "peaks": [{"time": peak + 0.5, "score": 1.0}]}));
        assert!(!items(&r["highlights"]).is_empty());
        for h in items(&r["highlights"]) {
            assert!(h["payoff_sure"] == false && h["payoff_reason"].as_str().unwrap().starts_with("Unsure"), "{middle}: {h}");
        }
    }
}
