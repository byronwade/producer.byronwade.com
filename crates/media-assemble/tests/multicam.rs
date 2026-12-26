mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

/// The hand-labeled interview: turns, words, and the camera an editor would show from each moment.
struct Interview {
    turns: Vec<(String, f64, f64)>,
    words: Vec<Value>,
    shown: Vec<(f64, String)>,
    length: f64,
}
fn interview() -> Interview {
    let (mut turns, mut words, mut shown, mut t, mut r) = (vec![], vec![], Vec::<(f64, String)>::new(), 0f64, Random(4));
    for l in include_str!("data/interview.txt").lines().filter(|l| !l.starts_with('#')) {
        let mut p = l.splitn(5, ' ');
        let mut next = || p.next().unwrap();
        let (gap, who, long, cam, text) = (next().parse::<f64>().unwrap(), next(), next().parse::<f64>().unwrap(), next(), next());
        let start = t + gap;
        if cam != "=" {
            shown.push((if shown.is_empty() { 0. } else { start }, cam.into()));
        }
        turns.push((who.to_string(), ms(start), ms(start + long)));
        // Spread the words over the labeled length.
        let mut list = vec![];
        let end = say(&mut list, text, who, 0., &mut r);
        for mut w in list {
            for k in ["start", "end"] {
                w[k] = json!(ms(start + n(&w[k]) * long / end));
            }
            words.push(w);
        }
        t = t.max(start + long);
    }
    words.sort_by(|a, b| n(&a["start"]).total_cmp(&n(&b["start"])));
    Interview { turns, words, shown, length: t + 0.5 }
}
fn as_json(turns: &[(String, f64, f64)]) -> Value {
    turns.iter().map(|(s, a, b)| json!({"speaker": s, "start": a, "end": b})).collect()
}
fn cameras(folder: &Path, length: f64) -> Value {
    let cam = |id: &str, people: &[&str], wide: bool| json!({"id": id, "file": stub(folder, &format!("{id}.mp4")), "speakers": people, "wide": wide, "duration": length + 5.});
    json!([cam("Pat", &["Pat"], false), cam("Ana", &["Ana"], false), cam("Joe", &["Joe"], false), cam("wide", &["Pat", "Ana", "Joe"], true)])
}
fn at(cuts: &[(f64, String)], t: f64) -> &str {
    &cuts[cuts.partition_point(|c| c.0 <= t).max(1) - 1].1
}

struct Score {
    agree: f64,
    precision: f64,
    recall: f64,
    middle_ms: f64,
    worst_ms: f64,
    short: usize,
    cuts: usize,
}
fn score(cuts: &[(f64, String)], truth: &Interview) -> Score {
    let steps = (truth.length * 100.) as usize;
    let agree = (0..steps).filter(|i| at(cuts, *i as f64 / 100.) == at(&truth.shown, *i as f64 / 100.)).count() as f64 / steps as f64;
    let same = |a: &(f64, String), b: &(f64, String)| a.1 == b.1 && (a.0 - b.0).abs() <= 0.5;
    let (found, wanted) = (&cuts[1..], &truth.shown[1..]);
    let mut errors: Vec<f64> = wanted.iter().filter_map(|w| found.iter().filter(|f| same(f, w)).map(|f| (f.0 - w.0).abs() * 1000.).min_by(f64::total_cmp)).collect();
    errors.sort_by(f64::total_cmp);
    Score {
        agree, precision: found.iter().filter(|f| wanted.iter().any(|w| same(f, w))).count() as f64 / found.len().max(1) as f64,
        recall: errors.len() as f64 / wanted.len() as f64,
        middle_ms: errors.get(errors.len() / 2).copied().unwrap_or(f64::NAN), worst_ms: errors.last().copied().unwrap_or(f64::NAN),
        short: cuts.windows(2).filter(|w| w[1].0 - w[0].0 < 2. - 0.02).count(), cuts: found.len(),
    }
}
fn cuts(r: &Value) -> Vec<(f64, String)> {
    let mut all: Vec<(f64, String)> = Vec::new();
    for c in track(&r["timeline"], "V1") {
        if all.last().is_none_or(|l| l.1 != c["camera"].as_str().unwrap()) {
            all.push((n(&c["at"]), c["camera"].as_str().unwrap().into()));
        }
    }
    all
}
/// The simple way: always cut to whoever started talking last.
fn follow_the_voice(turns: &[(String, f64, f64)]) -> Vec<(f64, String)> {
    let mut all: Vec<(f64, String)> = Vec::new();
    for (who, start, _) in turns {
        if all.last().is_none_or(|l| l.1 != *who) {
            all.push((if all.is_empty() { 0. } else { *start }, who.clone()));
        }
    }
    all
}
fn show(name: &str, s: &Score) {
    println!("{name}: right camera {:.1}% of the time, {} cuts, precision {:.2} recall {:.2}, timing error median {:.0} ms worst {:.0} ms, {} shots under 2 s", s.agree * 100., s.cuts, s.precision, s.recall, s.middle_ms, s.worst_ms, s.short);
}

#[test]
fn follows_the_interview_like_the_labels() {
    let d = tempfile::tempdir().unwrap();
    let v = interview();
    let base = json!({"turns": as_json(&v.turns), "words": v.words, "cameras": cameras(d.path(), v.length), "end": v.length, "reactions": false, "audio": stub(d.path(), "mix.wav")});
    let r = ok("multicam", &d.path().join("a"), &base);
    check_timeline(&r["timeline"], &[], 1.);
    let s = score(&cuts(&r), &v);
    println!("{} s, {} turns, {} labeled cuts", v.length.round(), v.turns.len(), v.shown.len() - 1);
    show("exact turns", &s);
    let plain = score(&follow_the_voice(&v.turns), &v);
    show("follow the voice", &plain);
    for (t, c) in cuts(&r) {
        println!("  {t:.2} {c} (label {})", at(&v.shown, t + 0.01));
    }
    assert!(s.short == 0 && s.agree > plain.agree);

    // Turns as a real speaker detector gives them: edges off by about 0.12 s, some short remarks lost, false blips.
    let mut total = [0f64; 10];
    for seed in 0..12 {
        let mut r = Random(100 + seed);
        let mut turns: Vec<(String, f64, f64)> = v.turns.iter().filter_map(|(who, a, b)| {
            let lost = b - a < 1. && r.next() < 0.3;
            let (a, b) = (a + 0.12 * r.normal(), b + 0.12 * r.normal());
            (!lost).then(|| (who.clone(), a.max(0.), b.max(a + 0.1)))
        }).collect();
        for _ in 0..6 {
            let (a, who) = (r.next() * (v.length - 1.), ["Pat", "Ana", "Joe"][(r.next() * 3.) as usize]);
            turns.push((who.into(), a, a + 0.2 + 0.3 * r.next()));
        }
        turns.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut noisy = base.clone();
        noisy["turns"] = as_json(&turns);
        let out = ok("multicam", &d.path().join(format!("n{seed}")), &noisy);
        for (k, s) in [score(&cuts(&out), &v), score(&follow_the_voice(&turns), &v)].iter().enumerate() {
            for (j, x) in [s.agree, s.precision, s.recall, s.middle_ms, s.short as f64].into_iter().enumerate() {
                total[k * 5 + j] += x / 12.;
            }
        }
    }
    for (name, k) in [("noisy turns", 0), ("noisy, follow the voice", 5)] {
        println!("{name}, mean of 12: right camera {:.1}%, precision {:.2} recall {:.2}, median timing error {:.0} ms, {:.1} shots under 2 s", total[k] * 100., total[k + 1], total[k + 2], total[k + 3], total[k + 4]);
    }
    assert_eq!(total[4], 0., "the hold must survive bad input");
    assert!(total[0] > total[5]);
}

#[test]
fn reactions_silence_locks_and_missing_cameras() {
    let d = tempfile::tempdir().unwrap();
    let mix = stub(d.path(), "mix.wav");
    let turns = json!([{"speaker": "A", "start": 0.5, "end": 40.}, {"speaker": "B", "start": 17., "end": 17.6}, {"speaker": "B", "start": 48., "end": 60.}]);
    let cam = |id: &str, people: Value, extra: Value| {
        let mut v = json!({"id": id, "file": stub(d.path(), &format!("{id}.mp4")), "speakers": people, "duration": 70.});
        extra.as_object().unwrap().iter().for_each(|(k, x)| v[k] = x.clone());
        v
    };
    let base = json!({"turns": turns, "audio": mix, "fps": 25, "end": 60., "cameras": [cam("a", json!(["A"]), json!({})), cam("b", json!(["B"]), json!({})), cam("all", json!(["A", "B"]), json!({"wide": true}))]});
    let shot = |r: &Value, t: f64| track(&r["timeline"], "V1").into_iter().find(|c| n(&c["at"]) <= t && t < n(&c["at"]) + n(&c["duration"])).cloned().unwrap_or(Value::Null);
    let r = ok("multicam", &d.path().join("1"), &base);
    // B says something short while listening, so that is where the reaction goes.
    let c = shot(&r, 17.3);
    assert!(c["camera"] == "b" && c["kind"] == "reaction" && c["reason"].as_str().unwrap().contains("makes a sound"), "{c}");
    let shots = track(&r["timeline"], "V1");
    assert!(shots.iter().all(|c| n(&c["duration"]) >= 2. - 1e-6), "a shot is shorter than the hold");
    assert!(shots.iter().filter(|c| c["camera"] == "a").all(|c| n(&c["duration"]) <= 18.1), "a long shot was not broken up");
    // Silence keeps the picture until the next voice, or goes wide when asked.
    assert_ne!(shot(&r, 46.)["camera"], "all");
    let mut quiet = base.clone();
    quiet["silence"] = json!("wide");
    assert_eq!(shot(&ok("multicam", &d.path().join("2"), &quiet), 46.)["camera"], "all");
    // The other angles stay one click away.
    assert_eq!(items(&c["other_angles"]).len(), 2);
    // A lock beats every rule, and a camera that was off is never used.
    let mut fixed = base.clone();
    fixed["locks"] = json!([{"camera": "all", "start": 5., "end": 11.}]);
    fixed["cameras"][1]["unusable"] = json!([[50., 55.]]);
    let r = ok("multicam", &d.path().join("3"), &fixed);
    assert!((5..11).all(|t| shot(&r, t as f64 + 0.5)["camera"] == "all"));
    assert!((50..55).all(|t| shot(&r, t as f64 + 0.5)["camera"] != "b"));
    assert!(!items(&shot(&r, 52.)["other_angles"]).iter().any(|o| o["camera"] == "b"));
    // Nothing was filming between 20 and 30: an honest gap, not a frozen or wrong picture.
    let mut dark = base.clone();
    for c in dark["cameras"].as_array_mut().unwrap() {
        c["unusable"] = json!([[20., 30.]]);
    }
    let r = ok("multicam", &d.path().join("4"), &dark);
    let gap = &items(&r["timeline"]["gaps"])[0];
    assert!((n(&gap["at"]) - 20.).abs() < 0.05 && (n(&gap["duration"]) - 10.).abs() < 0.09, "{gap}");
    check_timeline(&r["timeline"], &[], 1.);
    for (k, (config, part)) in [
        (json!({"turns": [], "cameras": base["cameras"]}), "Speakers are needed"),
        (json!({"turns": base["turns"]}), "at least one camera"),
        (json!({"turns": base["turns"], "cameras": base["cameras"], "min_hold": -1}), "min_hold must be"),
        (json!({"turns": base["turns"], "cameras": base["cameras"], "locks": [{"camera": "z", "start": 1, "end": 2}]}), "not here: z"),
    ].into_iter().enumerate() {
        let r = job("multicam", &d.path().join(format!("e{k}")), &config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(part)), "wanted {part}: {r}");
    }
}

/// Real files. Each camera has its own color, start and clock error, and shows its own time as a
/// bar code. The edit is rendered here by plain FFmpeg, then read back frame by frame.
#[test]
fn rendered_pictures_match_the_edit_through_offset_and_drift() {
    let d = tempfile::tempdir().unwrap();
    // Camera seconds per reference second, and where the camera starts on the reference clock.
    let setup = [("red", -3.217, 1.0005), ("green", 1.448, 0.9995), ("blue", -0.6, 1.)];
    // Ten vertical bars hold the frame number in binary, so any frame can name itself.
    let bars: String = (0..10).map(|b| format!(",drawbox=x={}:y=20:w=16:h=20:c=white:t=fill:enable='gte(mod(floor(n/{}),2),1)'", b * 16, 1 << b)).collect();
    let people = [vec!["A"], vec!["B"], vec!["A", "B"]];
    let mut sync = vec![];
    let mut cams = vec![];
    for (i, (color, offset, speed)) in setup.iter().enumerate() {
        let file = d.path().join(format!("{color}.mkv"));
        ffmpeg(&["-f", "lavfi", "-i", &format!("color=c={color}:s=160x40:r=30:d=30,format=yuv444p{bars}"), "-c:v", "libx264", "-preset", "ultrafast", "-qp", "10"], &file);
        sync.push(json!({"file": file, "synced": true, "offset_seconds": offset, "speed": speed}));
        cams.push(json!({"id": color, "file": file, "speakers": (&people[i]), "wide": i == 2}));
    }
    let mix = stub(d.path(), "mix.wav");
    let turns = json!([{"speaker": "A", "start": 0.4, "end": 5.03}, {"speaker": "B", "start": 5.31, "end": 11.4}, {"speaker": "A", "start": 11.72, "end": 17.}, {"speaker": "B", "start": 14., "end": 20.77}]);
    let r = ok("multicam", &d.path().join("a"), &json!({"turns": turns, "cameras": cams, "sync": {"reference": mix, "cameras": sync}, "end": 20., "fps": 30}));
    let clips = track(&r["timeline"], "V1");
    let mut graph = String::new();
    let mut args: Vec<String> = vec![];
    for (k, c) in clips.iter().enumerate() {
        args.extend(["-i".into(), c["source"].as_str().unwrap().into()]);
        // Show the source frame that is on screen at each moment of the edit.
        graph += &format!("[{k}:v]setpts='(PTS*TB-{})/{}/TB',fps=30:start_time=0:round=near,trim=end_frame={},setpts=PTS-STARTPTS[v{k}];", n(&c["in"]), n(&c["speed"]), c["frames"]);
    }
    graph += &(0..clips.len()).map(|k| format!("[v{k}]")).collect::<String>();
    graph += &format!("concat=n={}:v=1[out]", clips.len());
    args.extend(["-filter_complex", &graph, "-map", "[out]", "-pix_fmt", "rgb24", "-f", "rawvideo"].map(String::from));
    let raw = d.path().join("out.rgb");
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>(), &raw);
    let data = std::fs::read(raw).unwrap();
    let size = 160 * 40 * 3;
    assert_eq!(data.len() / size, r["timeline"]["frames"].as_u64().unwrap() as usize);
    let (mut worst, mut changes, mut last) = (0f64, vec![], usize::MAX);
    for (f, p) in data.chunks(size).enumerate() {
        let pixel = |x: usize, y: usize| { let i = (y * 160 + x) * 3; [p[i], p[i + 1], p[i + 2]] };
        let base = pixel(80, 6);
        let cam = (0..3).max_by_key(|c| base[*c]).unwrap();
        let number: usize = (0..10).map(|b| if pixel(b * 16 + 8, 30).iter().all(|c| *c > 128) { 1 << b } else { 0 }).sum();
        // Which moment of the event this frame was filmed, from the camera's own clock.
        let event = setup[cam].1 + number as f64 / 30. / setup[cam].2;
        worst = worst.max((event - f as f64 / 30.).abs());
        if cam != last {
            changes.push((f as f64 / 30., setup[cam].0));
            last = cam;
        }
    }
    println!("rendered: {changes:?}, worst picture to sound error {:.1} ms", worst * 1000.);
    assert!(worst <= 0.0334, "a picture is more than one frame from its sound: {worst}");
    let want = [(0., "red"), (5.31, "green"), (11.72, "red"), (14., "blue"), (17., "green")];
    assert_eq!(changes.len(), want.len(), "{changes:?}");
    for (c, w) in changes.iter().zip(want) {
        assert!(c.1 == w.1 && (c.0 - w.0).abs() <= 0.0168, "{c:?} should be {w:?}");
    }
}

fn two_people(d: &std::path::Path) -> Value {
    let cam = |id: &str, offset: f64| json!({"id": id, "file": stub(d, &format!("{id}.mp4")), "speakers": [id], "duration": 60, "offset_seconds": offset});
    json!({"turns": [{"speaker": "A", "start": 0, "end": 10}, {"speaker": "B", "start": 10, "end": 20}, {"speaker": "A", "start": 20, "end": 30}],
        "cameras": [cam("A", 0.), cam("B", -5.)], "audio": stub(d, "mix.wav"), "handle_seconds": 0})
}

/// Camera B started 5 seconds early, so its sound at zero is 5 seconds into its file.
#[test]
fn multicam_sound_from_a_camera_uses_its_offset() {
    let d = tempfile::tempdir().unwrap();
    let mut c = two_people(d.path());
    c["audio"] = c["cameras"][1]["file"].clone();
    let r = ok("multicam", &d.path().join("a"), &c);
    let (sound, picture) = (track(&r["timeline"], "A1")[0], track(&r["timeline"], "V1").into_iter().find(|v| v["camera"] == "B").unwrap());
    assert_eq!(n(&sound["in"]) - n(&sound["at"]), n(&picture["in"]) - n(&picture["at"]), "sound and picture of one file are apart");
}

#[test]
fn multicam_sound_stays_inside_its_recording() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("mix2.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=5"], &file);
    let mut c = two_people(d.path());
    c["audio"] = json!(file);
    let r = ok("multicam", &d.path().join("a"), &c);
    let out = n(&track(&r["timeline"], "A1")[0]["out"]);
    assert!(out <= 5.001 && warned(&r, "The sound recording ends before the edit does"), "a 5 second recording is used up to {out} seconds without a warning");
}

/// A person's lock may be impossible, but they have to be told.
#[test]
fn multicam_says_when_a_lock_was_not_kept() {
    let d = tempfile::tempdir().unwrap();
    for (name, unusable, locks) in [
        ("shorter than the hold", json!([]), json!([{"camera": "B", "start": 4, "end": 5}, {"camera": "A", "start": 5, "end": 6}, {"camera": "B", "start": 6, "end": 7}])),
        ("camera unusable", json!([[7, 13]]), json!([{"camera": "B", "start": 3, "end": 7}])),
    ] {
        let mut c = two_people(d.path());
        c["cameras"][1]["unusable"] = unusable;
        c["locks"] = locks;
        let r = ok("multicam", &d.path().join(name), &c);
        let v = track(&r["timeline"], "V1");
        let kept = items(&c["locks"]).iter().all(|l| {
            let middle = (n(&l["start"]) + n(&l["end"])) / 2.;
            v.iter().any(|v| v["camera"] == l["camera"] && n(&v["at"]) <= middle && middle < n(&v["at"]) + n(&v["duration"]))
        });
        assert!(kept || warned(&r, "Your lock on"), "{name}: the lock was dropped without a word");
    }
}

/// The documented default is the transcript's rate.
#[test]
fn multicam_uses_the_rate_of_the_transcript() {
    let d = tempfile::tempdir().unwrap();
    let mut c = two_people(d.path());
    c["transcript"] = json!({"source": c["audio"], "duration": 60, "video": {"rate": [25, 1]}, "words": []});
    assert_eq!(ok("multicam", &d.path().join("a"), &c)["timeline"]["fps"], json!([25, 1]));
}

#[test]
fn multicam_without_a_usable_camera_is_explained() {
    let d = tempfile::tempdir().unwrap();
    let mut c = two_people(d.path());
    for i in 0..2 {
        c["cameras"][i]["unusable"] = json!([[0, 60]]);
    }
    let r = ok("multicam", &d.path().join("a"), &c);
    assert!(n(&r["shortest_shot"]) == 0. && warned(&r, "have no picture"), "no shots, yet shortest_shot is {} and warnings are {}", r["shortest_shot"], r["warnings"]);
}

/// Every other preset refuses this word with a plain sentence.
#[test]
fn multicam_refuses_an_impossible_word_time() {
    let d = tempfile::tempdir().unwrap();
    let mut c = two_people(d.path());
    c["turns"] = Value::Null;
    c["words"] = json!([{"text": "Hello", "start": 0, "end": 1e300, "speaker": "A"}, {"text": "there.", "start": 5, "end": 6, "speaker": "B"}]);
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_media-assemble")).arg("multicam").arg(d.path().join("a"))
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), c.to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(serde_json::from_slice::<Value>(&out.stdout).is_ok_and(|r| r["error"].as_str().is_some_and(|e| e.contains("makes no sense"))), "no JSON result: {}", String::from_utf8_lossy(&out.stderr));
}

/// A lock on its own is kept, and says nothing. One that is backwards is refused.
#[test]
fn locks_that_can_be_kept_are_kept_quietly() {
    let d = tempfile::tempdir().unwrap();
    let mut c = two_people(d.path());
    c["locks"] = json!([{"camera": "B", "start": 3, "end": 7}]);
    let r = ok("multicam", &d.path().join("a"), &c);
    assert!(track(&r["timeline"], "V1").iter().any(|v| v["camera"] == "B" && n(&v["at"]) <= 3.02 && n(&v["at"]) + n(&v["duration"]) >= 6.98));
    assert!(!warned(&r, "Your lock"), "{}", r["warnings"]);
    // Cameras may have numbers for names, also in a lock.
    c["cameras"][1]["id"] = json!(2);
    c["locks"][0]["camera"] = json!(2);
    let r = ok("multicam", &d.path().join("n"), &c);
    assert!(track(&r["timeline"], "V1").iter().any(|v| v["camera"] == "2" && v["reason"] == "You locked this camera here."), "{}", r["timeline"]);
    c["locks"] = json!([{"camera": 2, "start": 7, "end": 3}]);
    assert!(job("multicam", &d.path().join("b"), &c)["error"].as_str().is_some_and(|e| e.contains("ends before it starts")));
}

/// A recorder that was started late leaves silence at the front, in the right place.
#[test]
fn synced_sound_starts_where_it_was_recorded() {
    let d = tempfile::tempdir().unwrap();
    let mut c = two_people(d.path());
    let (a, b, mix) = (c["cameras"][0]["file"].clone(), c["cameras"][1]["file"].clone(), c["audio"].clone());
    c["sync"] = json!({"reference": a, "cameras": [{"file": b, "synced": true, "offset_seconds": -5}, {"file": mix, "synced": true, "offset_seconds": 4, "speed": 1.001}]});
    let r = ok("multicam", &d.path().join("a"), &c);
    let sound = track(&r["timeline"], "A1")[0];
    assert!(n(&sound["at"]) == 4. && n(&sound["in"]) == 0. && n(&sound["speed"]) == 1.001 && warned(&r, "starts after the edit"), "{sound}");
    assert!((n(&sound["out"]) - n(&sound["duration"]) * 1.001).abs() < 1e-3);
    c["sync"]["cameras"].as_array_mut().unwrap().pop();
    assert!(warned(&ok("multicam", &d.path().join("b"), &c), "not in the sync result"));
    c["sync"]["cameras"].as_array_mut().unwrap().push(json!({"file": mix, "synced": false}));
    assert!(job("multicam", &d.path().join("c"), &c)["error"].as_str().is_some_and(|e| e.contains("not in sync")));
}
