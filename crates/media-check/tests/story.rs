//! AI-53: faults put into made-up edits on purpose, and edits with no fault at all.
mod common;
use common::{stage::*, *};
use serde_json::{json, Value};
use std::path::Path;

fn look(dir: &Path, s: &Story, d: &mut Dice, change: impl FnOnce(&mut Value)) -> Value {
    let r = reel(&s.pieces, &dir.join("edit.mp4"), d);
    let mut config = settings(s, &r);
    change(&mut config);
    check("story-check", &dir.join("out"), &config).unwrap()
}
fn told(r: &Value) -> Vec<String> {
    r["flags"].as_array().unwrap().iter().map(|f| format!("{} [{}] {}", f["check"].as_str().unwrap(), f["sure"].as_str().unwrap(), f["message"].as_str().unwrap())).collect()
}
/// The one finding of a kind, with pictures that exist.
fn only(r: &Value, check: &str) -> Value {
    let all: Vec<&Value> = r["flags"].as_array().unwrap().iter().collect();
    assert_eq!(all.len(), 1, "{:#?}", told(r));
    assert_eq!(all[0]["check"], check, "{:#?}", told(r));
    for e in all[0]["evidence"].as_array().unwrap() {
        assert!(Path::new(e["picture"].as_str().unwrap()).is_file());
    }
    all[0].clone()
}

/// The acceptance test: a prop that vanishes between two shots, and a required shot that is not there.
#[test]
fn a_vanished_prop_and_a_missing_shot_are_found() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Dice(501);
    let mut s = story(&mut d);
    // The first shot of the second scene is the only one of 2A. It goes, with its title.
    s.pieces.remove(5);
    s.script["scenes"][1]["elements"].as_array_mut().unwrap().remove(0);
    let gone = s.pieces.iter().rposition(|p| p.scene == 2 && p.shot == "3C").unwrap();
    let lost = s.pieces[gone].take.props.remove(0);
    let from: f32 = s.pieces[..gone].iter().map(|p| p.seconds).sum();
    let r = look(dir.path(), &s, &mut d, |_| {});
    println!("{:#?}", told(&r));
    let flags = r["flags"].as_array().unwrap();
    assert_eq!(flags.len(), 2);
    assert_eq!((flags[0]["check"].as_str(), flags[0]["script"]["shot"].as_str(), flags[0]["sure"].as_str()), (Some("missing_shots"), Some("2A"), Some("high")));
    assert_eq!(flags[1]["measured"]["kind"], "object");
    let e = &flags[1]["evidence"];
    assert!(e[1]["time"].as_f64().unwrap() > from as f64 && e[1]["time"].as_f64().unwrap() < (from + s.pieces[gone].seconds) as f64);
    let b: Vec<f64> = (0..4).map(|i| e[1]["box"][i].as_f64().unwrap()).collect();
    let (x, y) = ((lost.at.0 + lost.size.0 / 2.) as f64 / W as f64, (lost.at.1 + lost.size.1 / 2.) as f64 / H as f64);
    assert!(b[0] < x && x < b[0] + b[2] && b[1] < y && y < b[1] + b[3], "{b:?} misses {x} {y}");
}

#[test]
fn each_other_fault_is_found_alone() {
    let mut report = Vec::new();
    let mut each = |name: &str, seed: u64, change: &dyn Fn(&mut Story, &mut Dice), settings: &dyn Fn(&mut Value), judge: &dyn Fn(&Value)| {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Dice(seed);
        let mut s = story(&mut d);
        change(&mut s, &mut d);
        let r = look(dir.path(), &s, &mut d, settings);
        println!("{name}: {:#?}", told(&r));
        report.push(name.to_string());
        judge(&r);
    };
    let last = |s: &Story, shot: &str| s.pieces.iter().rposition(|p| p.shot == shot).unwrap();
    each("exposure", 511, &|s, _| { let k = last(s, "2B"); s.pieces[k].take.gain *= 1.6 }, &|_| {}, &|r| {
        let f = only(r, "continuity");
        assert_eq!(f["measured"]["kind"], "exposure");
        assert!((f["measured"]["stops"].as_f64().unwrap() - 0.68).abs() < 0.15, "{f:#}");
    });
    each("color", 512, &|s, _| { let k = last(s, "3B"); s.pieces[k].take.tint = [1.09, 1., 0.88] }, &|_| {}, &|r| assert_eq!(only(r, "continuity")["measured"]["kind"], "color"));
    each("mirrored", 513, &|s, _| { let k = last(s, "1C"); s.pieces[k].take.mirror = true }, &|_| {}, &|r| assert_eq!(only(r, "continuity")["measured"]["kind"], "mirrored"));
    each("repeat", 514, &|s, _| { let mut p = s.pieces[3].clone(); p.says.clear(); s.pieces.insert(5, p) }, &|_| {}, &|r| assert_eq!(only(r, "repeated_shots")["sure"], "high"));
    each("repeat without file names", 515, &|s, _| { let mut p = s.pieces[3].clone(); p.says.clear(); s.pieces.insert(5, p) },
        &|c| for r in c["cuts"].as_array_mut().unwrap() { r.as_object_mut().unwrap().remove("source"); }, &|r| assert_eq!(only(r, "repeated_shots")["sure"], "medium"));
    each("scene order", 516, &|s, _| s.pieces.rotate_left(5), &|_| {}, &|r| {
        let f = only(r, "scene_order");
        assert_eq!(f["script"]["scene"], "1", "{f:#}");
    });
    each("scene order from lines", 517, &|s, _| s.pieces.rotate_left(5), &|c| for r in c["cuts"].as_array_mut().unwrap() { r.as_object_mut().unwrap().remove("scene"); }, &|r| assert_eq!(only(r, "scene_order")["sure"], "medium"));
    each("title", 518, &|_, _| {}, &|c| {
        let t = c["titles"][1]["text"].as_str().unwrap().to_string();
        let mut l: Vec<char> = t.chars().collect();
        let k = t.split(' ').next_back().map(|w| t.len() - w.len() + 1).unwrap();
        l.swap(k, k + 1);
        c["titles"][1]["text"] = json!(l.into_iter().collect::<String>());
    }, &|r| { only(r, "titles"); });
    each("line", 519, &|s, _| s.pieces[7].says.clear(), &|_| {}, &|r| { only(r, "missing_lines"); });
    each("direction", 520, &|s, _| {
        let k = s.pieces.iter().position(|p| p.scene == 1 && p.shot != "2A").unwrap();
        let who = s.pieces[k].take.who;
        for (p, way) in s.pieces[k..k + 2].iter_mut().zip([1., -1.]) {
            (p.take.who, p.take.walk, p.take.stand) = (who, way * 130., 320. - way * 260.);
            p.start = 0.;
            p.name = format!("walk{way}.mov");
        }
    }, &|_| {}, &|r| assert_eq!(only(r, "continuity")["measured"]["kind"], "direction"));
    println!("{} kinds of fault", report.len());
}

/// Set STORY_SEEDS=from-to to measure more edits. Every flag here is a false alarm.
#[test]
fn edits_without_a_fault_stay_quiet() {
    let range = std::env::var("STORY_SEEDS").unwrap_or("900-903".into());
    let (a, b) = range.split_once('-').unwrap();
    let (mut edits, mut wrong, mut compared) = (0, Vec::new(), 0);
    for seed in a.parse::<u64>().unwrap()..=b.parse().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Dice(seed.wrapping_mul(65_537));
        let s = story(&mut d);
        let hide = seed % 2 == 1;
        let r = look(dir.path(), &s, &mut d, |c| if hide { for r in c["cuts"].as_array_mut().unwrap() { r.as_object_mut().unwrap().remove("source"); } });
        for (k, v) in r["checks"].as_object().unwrap() { assert_ne!(v["result"], "not checked", "{k}: {v}") }
        compared += r["checks"]["continuity"]["checked"].as_u64().unwrap();
        edits += 1;
        let t = told(&r);
        println!("edit {seed}: {} flags, {} pairs compared, {:.1}s {t:#?}", t.len(), r["checks"]["continuity"]["checked"], r["seconds"]["all"].as_f64().unwrap());
        if let (Ok(keep), false) = (std::env::var("STORY_KEEP"), t.is_empty()) {
            for f in r["flags"].as_array().unwrap() { for e in f["evidence"].as_array().unwrap() {
                let p = Path::new(e["picture"].as_str().unwrap());
                std::fs::copy(p, Path::new(&keep).join(format!("{seed}-{}", p.file_name().unwrap().to_str().unwrap()))).unwrap();
            } }
        }
        wrong.extend(t.into_iter().map(|t| (seed, t)));
    }
    println!("{edits} clean edits, {compared} shot pairs compared, {} false alarms", wrong.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Twelve pairs of shots in one film: a prop is taken away, moved, repainted or left alone.
/// Set PROP_SEEDS=from-to to measure more. The person may stand in front of the prop.
#[test]
fn prop_changes_are_measured() {
    let range = std::env::var("PROP_SEEDS").unwrap_or("70-70".into());
    let (a, b) = range.split_once('-').unwrap();
    let (mut seen, mut all, mut wrong, mut quiet) = ([0; 3], [0; 3], 0, 0);
    for seed in a.parse::<u64>().unwrap()..=b.parse().unwrap() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Dice(seed.wrapping_mul(99_991));
        let (mut pieces, mut change) = (vec![], vec![]);
        for scene in 0..12 {
            let (set, who) = (d.next() % 100_000, d.next() % 999);
            let props: Vec<Prop> = (0..3).map(|i| Prop { at: (30. + i as f32 * 200. + d.between(0., 90.), d.between(30., 230.)), size: (d.between(22., 50.), d.between(22., 50.)), color: std::array::from_fn(|_| d.between(0.05, 0.95)) }).collect();
            let (kind, which) = (d.below(4), d.below(3));
            for k in 0..2 {
                let mut take = Take::new(set, 0, who, &mut d);
                take.props = props.clone();
                if k == 1 {
                    match kind {
                        0 => { take.props.remove(which); }
                        1 => take.props[which].at.0 += 45.,
                        2 => take.props[which].color = take.props[which].color.map(|c| (c + 0.45) % 0.95),
                        _ => {}
                    }
                }
                pieces.push(Piece { take, name: format!("{scene}-{k}.mov"), start: 0.2, seconds: 1.8, scene, shot: format!("{}A", scene + 1), says: vec![], title: None });
            }
            // Where the prop was or went, as shares of the picture.
            let p = props[which];
            let wide = p.size.0 + if kind == 1 { 45. } else { 0. };
            change.push((kind, [(p.at.0 - 24.) / W as f32, (p.at.1 - 24.) / H as f32, (p.at.0 + wide + 24.) / W as f32, (p.at.1 + p.size.1 + 24.) / H as f32]));
        }
        let r = reel(&pieces, &dir.path().join("edit.mp4"), &mut d);
        let r = check("story-check", &dir.path().join("out"), &json!({"video": r.file, "cuts": r.cuts})).unwrap();
        let flags = r["flags"].as_array().unwrap();
        for (scene, (kind, place)) in change.iter().enumerate() {
            let (from, to) = (scene as f64 * 3.6 + 1.7, scene as f64 * 3.6 + 3.7);
            let mine: Vec<_> = flags.iter().filter(|f| f["evidence"][1]["time"].as_f64().is_some_and(|t| from < t && t < to)).collect();
            // A flag counts only when its box is on the prop that changed.
            let right = |f: &&&Value| {
                let b: Vec<f32> = f["evidence"][1]["box"].as_array().into_iter().flatten().map(|v| v.as_f64().unwrap() as f32).collect();
                *kind != 3 && b.len() == 4 && (place[0]..place[2]).contains(&(b[0] + b[2] / 2.)) && (place[1]..place[3]).contains(&(b[1] + b[3] / 2.))
            };
            let good = mine.iter().filter(right).count();
            wrong += mine.len() - good;
            println!("{seed}/{scene} {}: {}", ["taken away", "moved", "repainted", "unchanged"][*kind], mine.iter().map(|f| format!("{}{} {} {}", if right(&f) { "" } else { "WRONG " }, f["measured"]["kind"], f["sure"], f["evidence"][1]["box"])).collect::<Vec<_>>().join("; "));
            if *kind == 3 { quiet += 1 } else { all[*kind] += 1; seen[*kind] += (good > 0) as usize }
        }
        println!("{}", r["checks"]["continuity"]);
        if let Ok(keep) = std::env::var("STORY_KEEP") {
            std::fs::copy(dir.path().join("edit.mp4"), Path::new(&keep).join(format!("props-{seed}.mp4"))).unwrap();
        }
    }
    println!("taken away {}/{}, moved {}/{}, repainted {}/{}, {wrong} false alarms with {quiet} unchanged pairs", seen[0], all[0], seen[1], all[1], seen[2], all[2]);
    assert_eq!(wrong, 0);
    assert!(seen.iter().sum::<usize>() * 2 > all.iter().sum::<usize>(), "less than half of the changes were found");
}

/// Ray-traced rooms from room.py. Folders are named s1-c0-t0: room, camera and take, with mug or light for a fault.
#[test]
#[ignore = "needs pictures from room.py in STORY_ROOMS"]
fn traced_rooms() {
    let rooms = std::path::PathBuf::from(std::env::var("STORY_ROOMS").expect("STORY_ROOMS"));
    let mut found = Vec::new();
    for room in std::env::var("STORY_ROOM_SEEDS").unwrap_or("11,12,13".into()).split(',') {
        for kind in ["t1", "mug", "light"] {
            let dir = tempfile::tempdir().unwrap();
            let shots = ["c0-t0", "c1-t0", &format!("c0-{kind}"), "c1-t1"];
            let mut cuts = vec![];
            for (i, s) in shots.iter().enumerate() {
                let from = rooms.join(format!("s{room}-{s}")).join("%04d.png");
                ffmpeg(&["-framerate", "24", "-i", from.to_str().unwrap(), "-frames:v", "48", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-crf", "21", dir.path().join(format!("{i}.mp4")).to_str().unwrap()]);
                cuts.push(json!({"id": s, "start": i as f64 * 2., "end": i as f64 * 2. + 2., "scene": "1"}));
            }
            std::fs::write(dir.path().join("list.txt"), (0..4).map(|i| format!("file {i}.mp4\n")).collect::<String>()).unwrap();
            let edit = dir.path().join("edit.mp4");
            ffmpeg(&["-f", "concat", "-i", dir.path().join("list.txt").to_str().unwrap(), "-c", "copy", edit.to_str().unwrap()]);
            let out = dir.path().join("out");
            let r = check("story-check", &out, &json!({"video": edit, "cuts": cuts})).unwrap();
            println!("room {room} {kind}: {:?} {}", told(&r), r["checks"]["continuity"]);
            if let Ok(keep) = std::env::var("STORY_KEEP") {
                for f in r["flags"].as_array().unwrap() { for e in f["evidence"].as_array().unwrap() {
                    let p = Path::new(e["picture"].as_str().unwrap());
                    std::fs::copy(p, Path::new(&keep).join(format!("room{room}-{kind}-{}", p.file_name().unwrap().to_str().unwrap()))).unwrap();
                } }
            }
            found.push((kind, r["flags"].as_array().unwrap().clone()));
        }
    }
    for (kind, flags) in &found {
        let kinds: Vec<&str> = flags.iter().filter_map(|f| f["measured"]["kind"].as_str()).collect();
        match *kind {
            "t1" => assert!(flags.is_empty(), "a clean room was flagged: {kinds:?}"),
            "mug" => assert_eq!(kinds, ["object"]),
            _ => assert_eq!(kinds, ["exposure"]),
        }
    }
}
