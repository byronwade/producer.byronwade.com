//! Titles and spoken lines alone, on many made-up scripts. No picture is needed for these.
mod common;
use common::stage::Dice;
use media_check::{edit, evidence::Flag, lines, script, titles};
use serde_json::{json, Value};

const NAMES: &[&str] = &["Eleanor", "Marcus", "Whitfield", "Tobias", "Ingrid", "Halvorsen", "Bellamy", "Odessa"];
const SUBJECTS: &[&str] = &["the captain", "my sister", "nobody", "the old man", "your father", "the driver", "everyone", "the doctor", "that woman", "the teacher", "a stranger", "the girl next door", "my brother", "the sheriff"];
const VERBS: &[&str] = &["found", "took", "sold", "buried", "remembers", "painted", "wanted", "carried", "forgot", "hid", "broke", "promised", "followed", "burned", "opened", "saw"];
const THINGS: &[&str] = &["the letter", "a boat", "the blue car", "those photographs", "the silver ring", "an empty box", "the radio", "every window", "the ladder", "a map", "his coat", "the piano", "the last ticket", "two horses", "the key", "that song"];
const PLACES: &[&str] = &["behind the church", "in the kitchen", "before the storm", "near the station", "under the bridge", "after the funeral", "at the harbor", "on the train", "during the war", "last winter", "by the river", "in the garden", "at midnight", "across the border"];

fn sentence(d: &mut Dice) -> String {
    let pick = |d: &mut Dice, l: &[&str]| l[d.below(l.len())].to_string();
    let who = if d.below(4) == 0 { NAMES[d.below(8)].to_string() } else { pick(d, SUBJECTS) };
    let mut s = format!("{who} {} {} {}", pick(d, VERBS), pick(d, THINGS), pick(d, PLACES));
    match d.below(6) {
        0 => s = format!("I told you {s}"),
        1 => s = format!("{s} and then {} {} {}", pick(d, SUBJECTS), pick(d, VERBS), pick(d, THINGS)),
        2 => s = pick(d, &["No.", "What?", "Come on.", "I know.", "Not tonight.", "Go home, please."]),
        _ => {}
    }
    s[..1].to_uppercase() + &s[1..] + if s.ends_with(['.', '?']) { "" } else { "." }
}

/// What a listener writes down: about one word in ten wrong, lost or added.
fn heard(line: &str, d: &mut Dice) -> Vec<String> {
    let mut out = Vec::new();
    for w in line.split_whitespace() {
        match d.below(30) {
            0 => {}
            1 => out.push(["and", "a", "her", "then"][d.below(4)].into()),
            2 => { out.push(w.to_string()); out.push("uh".into()) }
            _ => out.push(w.to_string()),
        }
    }
    out
}

struct Talk { script: script::Script, speech: edit::Speech, lost: Vec<String>, kept: usize }

fn talk(d: &mut Dice, lose: usize) -> Talk {
    let (mut scenes, mut words, mut lost, mut kept, mut t) = (vec![], vec![], vec![], 0, 0.);
    for scene in 0..8 {
        let mut elements = vec![];
        for _ in 0..12 + d.below(10) {
            let l = sentence(d);
            elements.push(json!({"kind": "dialogue", "speaker": NAMES[d.below(8)].to_uppercase(), "text": l}));
            if lose > 0 && d.below(lose) == 0 && l.split(' ').count() > 3 { lost.push(l); continue }
            kept += 1;
            for w in heard(&l, d) {
                words.push(json!({"text": w, "start": t, "end": t + 0.25, "confidence": 0.9}));
                t += 0.3;
            }
            t += d.between(0.2, 1.5) as f64;
        }
        scenes.push(json!({"id": format!("s{scene}"), "number": (scene + 1).to_string(), "heading": "INT. ROOM", "elements": elements}));
    }
    let edit = edit::Edit { fps: 24., duration: t, shots: vec![], seen: vec![], titles: vec![], knows_titles: false, sound: vec![] };
    Talk { script: script::read(&json!({"scenes": scenes}), &Value::Null).unwrap(), speech: edit::speech(&edit, &json!({"words": words}), &Value::Null).unwrap(), lost, kept }
}

#[test]
fn spoken_lines_are_found_and_missing_ones_named() {
    let range = std::env::var("TEXT_SEEDS").unwrap_or("9000-9019".into());
    let (a, b) = range.split_once('-').unwrap();
    let (mut clean_lines, mut clean_wrong, mut gone, mut named, mut wrong, mut sure_wrong) = (0, 0, 0, 0, 0, 0);
    let begun = std::time::Instant::now();
    for seed in a.parse::<u64>().unwrap()..=b.parse().unwrap() {
        for lose in [0, 12] {
            let mut d = Dice(seed * 31 + lose as u64);
            let t = talk(&mut d, lose);
            let mut flags: Vec<Flag> = vec![];
            lines::check(&t.script, &t.speech, &mut flags);
            let hit = |f: &Flag| t.lost.iter().any(|l| f.script["text"] == l.as_str());
            for f in flags.iter().filter(|f| !hit(f)) { println!("{seed}/{lose} wrong, {:?}: {} {}", f.sure, f.message, f.because) }
            for l in t.lost.iter().filter(|l| !flags.iter().any(|f| f.script["text"] == l.as_str())) { println!("{seed}/{lose} not named: {l}") }
            sure_wrong += flags.iter().filter(|f| !hit(f) && f.sure == media_check::evidence::Sure::High).count();
            if lose == 0 { clean_lines += t.kept; clean_wrong += flags.len() } else {
                gone += t.lost.len();
                named += t.lost.iter().filter(|l| flags.iter().any(|f| f.script["text"] == l.as_str())).count();
                wrong += flags.iter().filter(|f| !hit(f)).count();
            }
        }
    }
    println!("complete edits: {clean_wrong} false alarms in {clean_lines} lines. Cut edits: {named} of {gone} missing lines named, {wrong} false alarms. Marked high: {sure_wrong} of all false alarms. {:.1}s", begun.elapsed().as_secs_f64());
    // A line can be misheard beyond recognition, so a few false alarms remain. None of them may claim to be sure.
    assert!(clean_wrong * 1000 <= clean_lines * 2 && wrong <= gone / 10);
    assert!(named * 10 >= gone * 9 && sure_wrong == 0);
}

fn cards(script: Value, shown: &[&str]) -> Vec<String> {
    let s = script::read(&script, &Value::Null).unwrap();
    let titles = shown.iter().enumerate().map(|(i, t)| edit::Title { text: t.to_string(), from: i as f64 * 4., to: i as f64 * 4. + 3., clip: i.to_string() }).collect();
    let e = edit::Edit { fps: 24., duration: 100., shots: vec![], seen: vec![], titles, knows_titles: true, sound: vec![] };
    let mut flags = vec![];
    titles::check(&s, &e, &mut flags);
    flags.iter().map(|f| format!("{:?} {}", f.sure, f.message)).collect()
}

#[test]
fn right_titles_are_left_alone() {
    let line = |t: &str| json!({"scenes": [{"id": "1", "elements": [{"kind": "action", "text": t}, {"kind": "dialogue", "speaker": "ELEANOR WHITFIELD", "text": "We met Tobias in Reykjavik with the Whitfields."}]}]});
    for (script, shown) in [
        ("SUPER: \"Three Days Later\"", vec!["THREE DAYS LATER\u{2026}"]),
        ("TITLE CARD: Marcus's Boat", vec!["Marcus\u{2019}s boat"]),
        ("SUPER: \"Harbor Road, Winter 1962\"", vec!["Harbor Road", "Winter 1962"]),
        ("SUPER: \"Day 1\"\nSUPER: \"Day 2\"", vec!["Day 1", "Day 2"]),
        ("SUPER: \"Day 1\"\nSUPER: \"Day 2\"", vec!["Day 1 - Day 2"]),
        ("LOWER THIRD: Eleanor Whitfield, Captain", vec!["Eleanor Whitfield\nCaptain"]),
        // Titles that the script never asked for are a choice, not a mistake.
        ("SUPER: \"The End\"", vec!["The End", "Directed by Ana Whitman", "Chapter 1", "Chapter 2", "Reykjavik", "The Whitfields", "Tobias's story", "Music by Marc Us", "Winner 2024", "whitefield flowers"]),
        ("She reads the title: a long book about nothing.", vec!["A film"]),
    ] {
        let found = cards(line(script), &shown);
        assert!(found.is_empty(), "{script} with {shown:?}: {found:#?}");
    }
}

#[test]
fn wrong_titles_are_named() {
    let script = json!({"scenes": [{"id": "1", "elements": [{"kind": "action", "text": "SUPER: \"Paris, 1943\""}, {"kind": "action", "text": "SUPER: \"The Northern Station\""}, {"kind": "action", "text": "SUPER: \"Six months earlier\""}, {"kind": "dialogue", "speaker": "HALVORSEN", "text": "Good morning, everyone."}]}]});
    let found = cards(script, &["Paris, 1934", "The Nothern Station", "Ingrid Halvorson"]);
    println!("{found:#?}");
    assert_eq!(found.len(), 4);
    assert!(found[0].contains("1934") && found[0].contains("does not agree"));
    assert!(found[1].starts_with("High") && found[1].contains("spelled differently"));
    assert!(found[2].contains("misspelled name"));
    assert!(found[3].contains("Six months earlier"));
}

#[test]
fn a_title_asked_for_twice_is_one_title() {
    let script = json!({"titles": ["The Northern Station"], "scenes": [{"id": "1", "elements": [{"kind": "action", "text": "SUPER: \"The Northern Station\""}]}]});
    assert_eq!(cards(script.clone(), &["The Nothern Station"]).len(), 1);
    assert_eq!(cards(script.clone(), &["Harbor Road"]).len(), 1);
    assert!(cards(script, &["The Northern Station"]).is_empty());
}

fn range(name: &str, usual: &str) -> std::ops::RangeInclusive<u64> {
    let range = std::env::var(name).unwrap_or(usual.into());
    let (a, b) = range.split_once('-').unwrap();
    a.parse().unwrap()..=b.parse().unwrap()
}

const WHO: &[&str] = &["船长", "我妹妹", "那个老人", "你父亲", "司机", "医生", "老师", "我哥哥", "警察", "邻居的女儿"];
const WHEN: &[&str] = &["昨天晚上", "去年冬天", "暴风雨以前", "战争的时候", "今天早上", "葬礼以后", "半夜里", "明天下午"];
const WHERE: &[&str] = &["在厨房", "在码头", "在教堂后面", "在桥下面", "在火车上", "在花园里", "在车站旁边", "在河边"];
const DID: &[&str] = &["找到了", "卖掉了", "埋了", "画了", "忘记了", "藏起了", "打破了", "带走了", "烧掉了", "看见了"];
const WHAT: &[&str] = &["那封信", "一条船", "蓝色的汽车", "旧照片", "银戒指", "空盒子", "收音机", "一张地图", "他的大衣", "最后一张票", "两匹马", "钥匙"];

/// Scripts in Chinese, heard with about one character in twenty wrong or lost.
#[test]
fn chinese_lines_are_found_and_missing_ones_named() {
    let (mut lines, mut wrong, mut gone, mut named, mut high) = (0, 0, 0, 0, 0);
    for seed in range("TEXT_SEEDS", "9000-9019") {
        let mut d = Dice(seed * 37 + 5);
        let (mut scenes, mut words, mut lost, mut t) = (vec![], vec![], vec![], 0.);
        for scene in 0..6 {
            let mut elements = vec![];
            for _ in 0..12 + d.below(8) {
                let l = [WHO, WHEN, WHERE, DID, WHAT].map(|p| p[d.below(p.len())]).concat();
                elements.push(json!({"kind": "dialogue", "speaker": "ANA", "text": format!("{l}。")}));
                lines += 1;
                if seed % 2 == 1 && d.below(12) == 0 { lost.push(format!("{l}。")); continue }
                let mut said = String::new();
                for c in l.chars() { match d.below(40) { 0 => {} 1 => said.push('是'), _ => said.push(c) } }
                let c: Vec<char> = said.chars().collect();
                for w in c.chunks(1 + d.below(3)) { words.push(json!({"text": w.iter().collect::<String>(), "start": t, "end": t + 0.25})); t += 0.3 }
                t += 0.6;
            }
            scenes.push(json!({"id": scene.to_string(), "number": (scene + 1).to_string(), "heading": "ROOM", "elements": elements}));
        }
        let edit = edit::Edit { fps: 24., duration: t, shots: vec![], seen: vec![], titles: vec![], knows_titles: false, sound: vec![] };
        let speech = edit::speech(&edit, &json!({"words": words}), &Value::Null).unwrap();
        let mut flags: Vec<Flag> = vec![];
        lines::check(&script::read(&json!({"scenes": scenes}), &Value::Null).unwrap(), &speech, &mut flags);
        let hit = |f: &&Flag| lost.iter().any(|l| f.script["text"] == l.as_str());
        for f in flags.iter().filter(|f| !hit(f)) { println!("{seed} wrong, {:?}: {} {}", f.sure, f.message, f.because) }
        wrong += flags.iter().filter(|f| !hit(f)).count();
        high += flags.iter().filter(|f| !hit(f) && f.sure == media_check::evidence::Sure::High).count();
        gone += lost.len();
        named += lost.iter().filter(|l| flags.iter().any(|f| f.script["text"] == l.as_str())).count();
    }
    println!("Chinese: {wrong} false alarms in {lines} lines, {high} of them high. {named} of {gone} missing lines named.");
    assert!(wrong * 1000 <= lines * 5 && high == 0 && named * 10 >= gone * 9);
}

const TITLE: &[&str] = &["harbor", "winter", "three", "days", "later", "the", "old", "mill", "of", "station", "north", "captain", "never", "again", "chapter", "one", "1962", "road", "house", "at", "sea"];

/// Cards that are right, shown the many ways a person sets them.
#[test]
fn right_cards_in_many_forms_are_quiet() {
    let (mut cards_seen, mut wrong) = (0, 0);
    for seed in range("TEXT_SEEDS", "9000-9019") {
        let mut d = Dice(seed * 41 + 3);
        let (mut asked, mut shown) = (vec![], vec![]);
        for _ in 0..8 {
            let words: Vec<&str> = (0..2 + d.below(4)).map(|_| TITLE[d.below(TITLE.len())]).collect();
            asked.push(words.join(" "));
            match d.below(5) {
                0 => shown.push(words.join(" ").to_uppercase()),
                1 => shown.push(format!("{}\u{2026}", words.join("\n"))),
                // Set as two titles, one after the other.
                2 => { let k = 1 + d.below(words.len() - 1); shown.push(words[..k].join(" ")); shown.push(words[k..].join(" ")) }
                // It builds up word by word.
                3 => (1..=words.len()).for_each(|k| shown.push(words[..k].join(" "))),
                _ => shown.push(format!("\u{201c}{}\u{201d}", words.join(" "))),
            }
            if d.below(4) == 0 { shown.push(["Directed by Ana Whitman", "Music by Marc Us", "12 March", "Reykjavik"][d.below(4)].into()) }
        }
        cards_seen += asked.len();
        let found = cards(json!({"titles": asked}), &shown.iter().map(String::as_str).collect::<Vec<_>>());
        if !found.is_empty() { println!("{seed}: {found:#?}") }
        wrong += found.len();
    }
    println!("titles: {wrong} false alarms in {cards_seen} right cards");
    assert_eq!(wrong, 0);
}

/// The same talk, recorded as two or three sources. In some edits a person starts before the last one is done.
#[test]
fn lines_from_several_voices_are_found_and_missing_ones_named() {
    let mut held = true;
    for early in [0, 4] {
        let (mut lines_said, mut clean_wrong, mut gone, mut named, mut wrong, mut high) = (0, 0, 0, 0, 0, 0);
        for seed in range("TEXT_SEEDS", "9000-9019") {
            for lose in [0, 12] {
                let mut d = Dice(seed * 43 + lose as u64);
                let mut t = talk(&mut d, lose);
                let voices = 2 + d.below(2);
                let (mut voice, mut earlier, mut last, mut began) = (0, 0., 0., 0.);
                for h in &mut t.speech.words {
                    if h.from - last > 0.15 {
                        let long = last - began;
                        let other = (voice + 1 + d.below(voices - 1)) % voices;
                        earlier = if early > 0 && d.below(early) == 0 { h.from - last + long * 0.6 } else { 0. };
                        (voice, began) = (other, h.from);
                    }
                    last = h.to;
                    (h.from, h.to) = (h.from - earlier, h.to - earlier);
                    h.voice = voice;
                }
                t.speech.words.sort_by(|a, b| a.from.total_cmp(&b.from));
                let mut flags: Vec<Flag> = vec![];
                lines::check(&t.script, &t.speech, &mut flags);
                let hit = |f: &&Flag| t.lost.iter().any(|l| f.script["text"] == l.as_str());
                let bad = flags.iter().filter(|f| !hit(f)).count();
                high += flags.iter().filter(|f| !hit(f) && f.sure == media_check::evidence::Sure::High).count();
                if lose == 0 { lines_said += t.kept; clean_wrong += bad } else {
                    gone += t.lost.len();
                    named += t.lost.iter().filter(|l| flags.iter().any(|f| f.script["text"] == l.as_str())).count();
                    wrong += bad;
                }
            }
        }
        println!("voices, {}: {clean_wrong} false alarms in {lines_said} lines. {named} of {gone} missing lines named, {wrong} false alarms. High: {high}.", if early > 0 { "one line in four starts early" } else { "one after the other" });
        held &= named * 10 >= gone * 9 && high == 0 && clean_wrong * 1000 <= lines_said * if early > 0 { 20 } else { 2 };
    }
    assert!(held);
}
