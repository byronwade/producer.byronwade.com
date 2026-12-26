mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

const RATE: usize = 16000;

/// Add "um" and long pauses to a conversation, so there is something to tighten.
fn untidy() -> (Vec<Value>, Vec<Line>, f64) {
    let text: String = include_str!("data/unseen.txt").replace("On the last morning I", "On the last morning, um, I").replace("Three grown men", "Three, uh, grown men");
    let (mut words, mut lines, length) = dialogue(&text, 21);
    // Someone stops to think in the middle of two stories.
    let mut shift = 0.;
    let stops: Vec<f64> = lines.iter().filter(|l| l.text.starts_with("I ate cold beans") || l.text.starts_with("When the sun came")).map(|l| l.start).collect();
    for w in &mut words {
        shift = stops.iter().filter(|s| n(&w["start"]) >= **s - 1e-6).count() as f64 * 1.1;
        for k in ["start", "end"] {
            w[k] = json!(ms(n(&w[k]) + shift));
        }
    }
    for l in &mut lines {
        let by = stops.iter().filter(|s| l.start >= **s - 1e-6).count() as f64 * 1.1;
        (l.start, l.end) = (l.start + by, l.end + by);
    }
    (words, lines, length + shift)
}

/// A tone during every word and silence between words, so the sound itself says where words are.
fn sound(words: &[Value], length: f64, file: &Path) {
    let mut data = vec![0i16; (length * RATE as f64) as usize];
    for w in words {
        let (a, b) = ((n(&w["start"]) * RATE as f64) as usize, (n(&w["end"]) * RATE as f64) as usize);
        for (i, s) in data[a..b].iter_mut().enumerate() {
            *s = ((i as f64 * 440. * std::f64::consts::TAU / RATE as f64).sin() * 12000.) as i16;
        }
    }
    let bytes: Vec<u8> = data.iter().flat_map(|s| s.to_le_bytes()).collect();
    let raw = file.with_extension("raw");
    std::fs::write(&raw, bytes).unwrap();
    ffmpeg(&["-f", "s16le", "-ar", "16000", "-ac", "1", "-i", raw.to_str().unwrap()], file);
}

/// Render one shape of one version with plain FFmpeg, following only what the result says.
fn render(v: &Value, shape: &Value, size: [usize; 2], folder: &Path) -> (Vec<u8>, Vec<i16>) {
    let clips = track(&v["timeline"], "V1");
    let (mut args, mut graph) = (Vec::<String>::new(), String::new());
    for (k, (c, w)) in clips.iter().zip(items(&shape["windows"])).enumerate() {
        args.extend(["-ss".into(), c["in"].to_string(), "-t".into(), c["duration"].to_string(), "-i".into(), c["source"].as_str().unwrap().into()]);
        graph += &format!("[{k}:v]fps=30,trim=end_frame={},crop=iw*{}:ih*{}:iw*{}:ih*{},scale={}:{}:flags=neighbor,setsar=1[v{k}];[{k}:a]atrim=end={}[a{k}];", c["frames"], w["width"], w["height"], w["x"], w["y"], size[0], size[1], c["duration"]);
    }
    graph += &(0..clips.len()).map(|k| format!("[v{k}][a{k}]")).collect::<String>();
    graph += &format!("concat=n={}:v=1:a=1[v][a]", clips.len());
    let (picture, tone) = (folder.join(format!("{}.rgb", shape["shape"].as_str().unwrap())), folder.join(format!("{}.pcm", shape["shape"].as_str().unwrap())));
    args.extend(["-filter_complex", &graph, "-map", "[v]", "-pix_fmt", "rgb24", "-f", "rawvideo", picture.to_str().unwrap(), "-map", "[a]", "-f", "s16le", "-ac", "1", "-ar", "16000"].map(String::from));
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>(), &tone);
    let tone = std::fs::read(tone).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    (std::fs::read(picture).unwrap(), tone)
}

#[test]
fn wide_and_tall_versions_hold_up_when_rendered() {
    let d = tempfile::tempdir().unwrap();
    let (words, lines, length) = untidy();
    let (wav, file) = (d.path().join("talk.wav"), d.path().join("talk.mkv"));
    sound(&words, length, &wav);
    // A red person who sits on the right, then moves to the left for good.
    let half = length / 2.;
    let person = format!("color=c=black:s=320x180:r=30:d={length},format=yuv444p,drawbox=x=220:y=60:w=40:h=80:c=red:t=fill:enable='lt(t,{half})',drawbox=x=30:y=60:w=40:h=80:c=red:t=fill:enable='gte(t,{half})'");
    ffmpeg(&["-f", "lavfi", "-i", &person, "-i", wav.to_str().unwrap(), "-c:v", "libx264", "-preset", "ultrafast", "-qp", "8", "-g", "30", "-c:a", "pcm_s16le"], &file);
    let subject = |a: f64, b: f64, x: f64| json!({"start": a, "end": b, "x": x / 320., "y": 60. / 180., "width": 40. / 320., "height": 80. / 180.});
    let config = json!({"file": file, "words": words, "targets": [15, 30, 60], "width": 320, "height": 180, "subjects": [subject(0., half - 0.01, 220.), subject(half, length, 30.)]});
    let r = ok("social", &d.path().join("a"), &config);
    let versions = items(&r["versions"]);
    println!("{} versions, unmet {}", versions.len(), r["unmet"]);
    assert!(!versions.is_empty());
    let (mut seen, mut clean) = (0, 0);
    for v in versions {
        let (target, seconds) = (n(&v["target"]), n(&v["seconds"]));
        check_timeline(&v["timeline"], &[("talk.mkv", length)], 1.);
        assert_eq!(cut_words(&v["timeline"], "talk.mkv", &words), 0);
        assert!(seconds <= target + 1e-6, "{seconds} is over {target}");
        // The whole setup and payoff survive, word for word.
        let caption: String = items(&v["captions"]["words"]).iter().map(|w| w["text"].as_str().unwrap()).collect::<Vec<_>>().join(" ");
        for part in ["setup", "payoff"] {
            assert!(caption.contains(v[part].as_str().unwrap()), "{part} is cut: {caption}");
        }
        assert!(!caption.contains(" um,") && !caption.contains(" uh,"), "{caption}");
        // Both ends sit between labeled sentences.
        for t in [n(&v["from"]), n(&v["to"])] {
            assert!(lines.iter().any(|l| (l.start - t).abs() < 0.01 || (l.end - t).abs() < 0.01), "{t} is not the edge of a sentence");
        }
        let clips = track(&v["timeline"], "A1");
        for (shape, size) in items(&v["shapes"]).iter().zip([[320usize, 180usize], [90, 160]]) {
            let (picture, tone) = render(v, shape, size, d.path());
            let frames = picture.len() / (size[0] * size[1] * 3);
            assert_eq!(frames as i64, v["timeline"]["frames"].as_i64().unwrap(), "length of the rendered picture");
            assert!((tone.len() as f64 / RATE as f64 - seconds).abs() < 0.04, "sound {} picture {seconds}", tone.len() as f64 / RATE as f64);
            // The person is never cropped: 40 by 80 source pixels at this scale.
            let scale = size[1] as f64 / 180.;
            let whole = 40. * 80. * scale * scale;
            let visible: Vec<f64> = picture.chunks(size[0] * size[1] * 3).map(|f| f.chunks(3).filter(|p| p[0] > 120 && p[1] < 100).count() as f64 / whole).collect();
            let worst = visible.iter().copied().fold(f64::MAX, f64::min);
            let share = visible.iter().filter(|v| **v > 0.93).count() as f64 / visible.len() as f64;
            // Captions must sit on their words: tone under each word, silence elsewhere.
            let level = |a: f64, b: f64| { let s = &tone[((a * RATE as f64) as usize).min(tone.len())..((b * RATE as f64) as usize).min(tone.len())]; s.iter().map(|x| (*x as f64).abs()).sum::<f64>() / s.len().max(1) as f64 };
            let list = items(&v["captions"]["words"]);
            let quiet_words = list.iter().filter(|w| level(n(&w["start"]) + 0.02, n(&w["end"]) - 0.02) < 6000.).count();
            let covered: f64 = list.iter().map(|w| n(&w["end"]) - n(&w["start"])).sum();
            let heard = tone.chunks(160).filter(|c| c.iter().any(|x| x.abs() > 3000)).count() as f64 / 100.;
            println!("{} for {target} s: {seconds:.2} s, {} cuts, person visible {:.0}%, {} words, {quiet_words} off the sound, {heard:.1} s of speech, {covered:.1} s captioned", shape["shape"].as_str().unwrap(), items(&v["joins"]).len(), worst * 100., list.len());
            // A person who moves inside one clip cannot stay in a fixed window. That must be said,
            // and the window must hold them for most of the clip.
            if shape["check"] == true {
                println!("  flagged for a check: the person is fully in the window for {:.0}% of it", share * 100.);
                assert!(share > 0.5, "the window misses the person");
            } else {
                assert!(worst > 0.93, "the person is cropped and nothing says so");
                clean += 1;
            }
            assert_eq!(quiet_words, 0);
            // A laugh is heard and has no caption, so it is counted from the source.
            let laughs: f64 = words.iter().filter(|w| w["text"].as_str().unwrap().starts_with('[')).map(|w| clips.iter().map(|c| (n(&w["end"]).min(n(&c["out"])) - n(&w["start"]).max(n(&c["in"]))).max(0.)).sum::<f64>()).sum();
            let covered = covered + laughs;
            assert!((heard - covered).abs() < 0.03 * covered + 0.3, "speech without captions");
            seen += 1;
        }
        println!("  hook: {} | {}", v["hook"]["text"].as_str().unwrap(), v["hook"]["reason"].as_str().unwrap());
    }
    assert_eq!(seen, versions.len() * 2);
    assert!(clean >= 4, "too few unflagged windows to call this a test");
}

#[test]
fn hooks_limits_and_honest_refusals() {
    let d = tempfile::tempdir().unwrap();
    let (words, _, length) = untidy();
    let file = stub(d.path(), "talk.mp4");
    let base = json!({"file": file, "duration": length, "words": words, "targets": [40]});
    let r = ok("social", &d.path().join("1"), &base);
    assert!(items(&r["warnings"]).iter().any(|w| w.as_str().unwrap().contains("middle of the picture")));
    let tall = items(&r["versions"][0]["shapes"]).iter().find(|s| s["shape"] == "vertical").unwrap();
    assert!(tall["check"] == true && items(&tall["windows"]).iter().all(|w| w["check"] == true), "a guess must be marked");
    // A teaser plays first, comes from the same moment, and still fits.
    let mut tease = base.clone();
    tease["hook"] = json!("teaser");
    let r = ok("social", &d.path().join("2"), &tease);
    let v = &r["versions"][0];
    let first = track(&v["timeline"], "V1")[0];
    assert!(v["hook"]["kind"] == "teaser" && first["reason"].as_str().unwrap().starts_with("Teaser") && n(&v["seconds"]) <= 40., "{}", v["hook"]);
    assert_ne!(v["hook"]["text"], v["payoff"], "the teaser gives the ending away");
    // Tightening makes a difference and can be turned off.
    let mut loose = base.clone();
    loose["tighten"] = json!(false);
    let r = ok("social", &d.path().join("3"), &loose);
    assert!(items(&r["versions"]).iter().all(|v| items(&v["joins"]).iter().all(|j| n(&j["left_out"]) > -1e-6) && track(&v["timeline"], "V1").len() <= 2));
    // Too short for a whole story: say so instead of chopping one up.
    let mut tiny = base.clone();
    tiny["targets"] = json!([4]);
    tiny["least_fill"] = json!(0.9);
    let r = ok("social", &d.path().join("4"), &tiny);
    assert!(items(&r["versions"]).is_empty() && r["unmet"][0]["reason"].as_str().is_some(), "{r}");
    println!("{}", r["unmet"]);
    for (k, (key, value, part)) in [("targets", json!([1]), "targets must be"), ("shapes", json!(["round"]), "shapes must be"), ("hook", json!("loud"), "hook must be"), ("subjects", json!([{"x": 2}]), "Each subject needs")].into_iter().enumerate() {
        let mut bad = base.clone();
        bad[key] = value;
        let r = job("social", &d.path().join(format!("e{k}")), &bad);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(part)), "wanted {part}: {r}");
    }
}

fn timed(list: &[(&str, f64, f64, &str)]) -> Vec<Value> {
    list.iter().map(|w| json!({"text": w.0, "start": w.1, "end": w.2, "speaker": w.3})).collect()
}

/// A laugh written as one long word overlaps the talk that follows, with an "um" in it.
#[test]
fn social_never_makes_a_clip_of_negative_length() {
    let d = tempfile::tempdir().unwrap();
    let words = timed(&[
        ("Why", 1., 1.2, "A"), ("did", 1.25, 1.4, "A"), ("you", 1.45, 1.6, "A"), ("sell", 1.65, 1.9, "A"), ("the", 1.95, 2., "A"), ("boat?", 2.05, 2.4, "A"),
        ("[laughter]", 3., 6.2, "A"), ("Well", 3.2, 3.4, "B"), ("I", 3.45, 3.55, "B"), ("um", 3.8, 4., "B"), ("needed", 4.3, 4.6, "B"), ("the", 4.65, 4.7, "B"),
        ("money.", 4.75, 5., "B"), ("Um", 5.2, 5.4, "B"), ("it", 5.6, 5.7, "B"), ("turned", 5.75, 6., "B"), ("out", 6.05, 6.2, "B"), ("nobody", 6.25, 6.6, "B"),
        ("wanted", 6.65, 6.9, "B"), ("the", 6.95, 7., "B"), ("boat!", 7.05, 7.4, "B"),
    ]);
    let r = ok("social", &d.path().join("a"), &json!({"file": stub(d.path(), "a.mp4"), "duration": 30, "words": words, "targets": [15]}));
    assert!(!items(&r["versions"]).is_empty());
    for v in items(&r["versions"]) {
        check_timeline(&v["timeline"], &[("a.mp4", 30.)], 1.);
        assert!(repeats(&v["timeline"]) < 1e-6);
        for c in items(&v["timeline"]["clips"]) {
            assert!(n(&c["frames"]) > 0. && n(&c["out"]) > n(&c["in"]), "{} to {}, {} frames", c["in"], c["out"], c["frames"]);
        }
    }
}

/// A 180x320 upright phone video. A 9:16 window in it is the whole picture.
#[test]
fn upright_phone_video_is_framed_from_its_real_shape() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("phone.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=s=180x320:r=30:d=12", "-c:v", "libx264", "-preset", "ultrafast"], &file);
    let (words, _) = spoken("Have you ever sold a boat with a hole in it? I did that one summer. It turned out nobody wanted it!");
    let r = ok("social", &d.path().join("a"), &json!({"file": file, "words": words, "targets": [15], "least_fill": 0.1, "shapes": ["vertical"],
        "subjects": [{"start": 0, "end": 12, "x": 0.45, "y": 0.3, "width": 0.2, "height": 0.3}]}));
    let w = &r["versions"][0]["shapes"][0]["windows"][0];
    let shape = 180. * n(&w["width"]) / (320. * n(&w["height"]));
    assert!((shape - 9. / 16.).abs() < 0.01 && w["check"] == false, "a {shape:.2} wide sliver, called fine: {w}");
}

/// A phone stores an upright picture lying down, with a note to turn it.
#[test]
fn a_turned_picture_is_framed_as_it_is_shown() {
    let d = tempfile::tempdir().unwrap();
    let (flat, turned) = (d.path().join("flat.mp4"), d.path().join("turned.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "color=s=320x180:r=30:d=12", "-c:v", "libx264", "-preset", "ultrafast"], &flat);
    ffmpeg(&["-display_rotation", "90", "-i", flat.to_str().unwrap(), "-c", "copy"], &turned);
    let (words, _) = spoken("Have you ever sold a boat with a hole in it? I did that one summer. It turned out nobody wanted it!");
    let r = ok("social", &d.path().join("a"), &json!({"file": turned, "words": words, "targets": [15], "least_fill": 0.1, "width": 320, "height": 180}));
    let window = |shape: &str| items(&r["versions"][0]["shapes"]).iter().find(|s| s["shape"] == shape).unwrap()["windows"][0].clone();
    assert!(n(&window("vertical")["width"]) == 1. && n(&window("vertical")["height"]) == 1., "{}", window("vertical"));
    assert!((n(&window("horizontal")["height"]) - 81. / 256.).abs() < 1e-3, "{}", window("horizontal"));
    assert!(warned(&r, "do not match the file"));
}

const TALKS: [(&str, &str); 4] = [("baker", include_str!("data/social_baker.txt")), ("panel", include_str!("data/social_panel.txt")), ("solo", include_str!("data/social_solo.txt")), ("small talk", include_str!("data/social_smalltalk.txt"))];

/// Achieved length against asked length. Every version holds whole moments, says nothing twice, and
/// one that falls short says by how much and why before anything is rendered.
#[test]
fn versions_fill_the_length_or_say_why_not() {
    let d = tempfile::tempdir().unwrap();
    let file = stub(d.path(), "talk.mp4");
    let mut fills = std::collections::BTreeMap::<i64, Vec<f64>>::new();
    for (name, text) in TALKS {
        for seed in 1..=3 {
            let (words, lines, length) = dialogue(text, seed);
            let r = ok("social", &d.path().join(format!("{name}{seed}")), &json!({"file": file, "duration": length, "words": words, "targets": [10, 15, 30, 60]}));
            assert_eq!(items(&r["lengths"]).len(), 4, "every length is in the plan");
            for p in items(&r["lengths"]) {
                let target = n(&p["target"]);
                let made = items(&r["versions"]).iter().find(|v| v["target"] == p["target"]);
                let seconds = made.map_or(0., |v| n(&v["seconds"]) - n(&v["repeated_seconds"]));
                fills.entry(target as i64).or_default().push(seconds / target);
                assert!(seconds <= target && n(&p["short_by"]) >= 0.);
                let Some(v) = made else {
                    let u = items(&r["unmet"]).iter().find(|u| u["target"] == p["target"]).unwrap();
                    assert!(n(&u["possible_seconds"]) < target * 0.4 && u["reason"].as_str().unwrap().len() > 30, "{u}");
                    continue;
                };
                assert_eq!((&v["seconds"], &v["short_by"]), (&p["seconds"], &p["short_by"]));
                assert_eq!(v["why_short"].is_null(), seconds >= 0.97 * target, "{name} {target}: {seconds} {}", v["why_short"]);
                check_timeline(&v["timeline"], &[("talk.mp4", length)], 1.);
                assert_eq!((cut_words(&v["timeline"], "talk.mp4", &words), repeats(&v["timeline"]) <= n(&v["repeated_seconds"]) + 1e-6), (0, true));
                for part in items(&v["parts"]) {
                    let edge = |k: &str, of: fn(&Line) -> f64| lines.iter().find(|l| (of(l) - n(&part[k])).abs() < 0.01).unwrap_or_else(|| panic!("{} is inside a sentence", part[k]));
                    let opens = &edge("from", |l| l.start).text;
                    edge("to", |l| l.end);
                    assert!(n(&part["score"]) >= 0.34);
                    if items(&v["parts"]).len() > 1 {
                        assert!(!["And", "But", "So", "It", "He", "She", "They"].contains(&opens.split(' ').next().unwrap()), "an added moment leans on something that is missing: {opens}");
                    }
                }
            }
        }
    }
    for (target, all) in &mut fills {
        all.sort_by(f64::total_cmp);
        println!("{target} s: median {:.0}%, at least 85% in {} of {}, none in {}", 100. * all[all.len() / 2], all.iter().filter(|f| **f >= 0.85).count(), all.len(), all.iter().filter(|f| **f == 0.).count());
    }
    let middle = |t: i64| fills[&t][fills[&t].len() / 2];
    assert!(middle(30) >= 0.85 && middle(60) >= 0.8, "far shorter than asked: {fills:?}");
}

/// The first try of a line, and a sentence that breaks off, are never used to fill a length.
#[test]
fn a_length_is_never_filled_with_repeats_or_broken_speech() {
    let d = tempfile::tempdir().unwrap();
    let story = "A: Why did you sell the blue boat?\n|B: The engine was older than my father was.\n|B: Every summer I fixed one part and broke two others.\n";
    let make = |middle: &str| format!("|{story}{middle}|B: A museum came and put it behind glass.\n|A: No way!\n[pause 3]\n|A: It is late now.\n");
    let run = |name: &str, text: &str| {
        let (words, _, length) = dialogue(text, 4);
        let r = ok("social", &d.path().join(name), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [30], "least_fill": 0.1}));
        let said: String = items(&r["versions"]).iter().flat_map(|v| items(&v["captions"]["words"])).map(|w| w["text"].as_str().unwrap()).collect::<Vec<_>>().join(" ");
        (said, r)
    };
    let (said, _) = run("clean", &make(""));
    assert!(said.contains("blue boat") && said.contains("behind glass"), "control: {said}");
    // The question and the answer were both said again.
    let (said, r) = run("twice", &format!("|{story}{}", make("")));
    assert_eq!(said.matches("older than my father").count(), 1, "{said}");
    assert!(said.contains("behind glass") && r["versions"][0]["why_short"].as_str().unwrap().contains("says something again"), "{r}");
}

/// Moments that are joined can be turned off, and the plan says what that costs.
#[test]
fn joining_moments_is_a_choice() {
    let d = tempfile::tempdir().unwrap();
    let (words, _, length) = dialogue(TALKS[1].1, 1);
    let mut config = json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [60]});
    let joined = ok("social", &d.path().join("on"), &config)["versions"][0].clone();
    assert!(items(&joined["parts"]).len() > 1 && items(&joined["joins"]).iter().any(|j| j["new_moment"] == true));
    config["join_moments"] = json!(false);
    let single = ok("social", &d.path().join("off"), &config)["versions"][0].clone();
    assert!(items(&single["parts"]).len() == 1 && n(&single["seconds"]) < n(&joined["seconds"]));
    assert!(single["why_short"].as_str().unwrap().contains("turned off"));
}

/// Each story opens with S and lands with P, and the rest is small talk.
const FRESH: [(&str, &str); 2] = [("orchard", include_str!("data/social_orchard.txt")), ("tram", include_str!("data/social_tram.txt"))];

/// Nothing begins or stops in the middle of a story, and small talk is not sold as a moment.
#[test]
fn only_whole_stories_are_offered() {
    let d = tempfile::tempdir().unwrap();
    let mut made = 0;
    for (name, text) in FRESH {
        for seed in 1..=2 {
            let (words, lines, length) = dialogue(text, seed);
            let r = ok("social", &d.path().join(format!("{name}{seed}")), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [10, 20, 30, 45, 60]}));
            for v in items(&r["versions"]) {
                made += 1;
                for p in items(&v["parts"]) {
                    let labels: String = lines.iter().filter(|l| l.start > n(&p["from"]) - 0.01 && l.end < n(&p["to"]) + 0.01).map(|l| l.label.as_str()).collect();
                    assert!(labels.contains('S') && labels.contains('P'), "{name} {}: \"{}\" to \"{}\"", v["target"], p["setup"], p["payoff"]);
                }
            }
        }
    }
    assert!(made >= 8, "only {made} versions");
}

/// The numbers and the sentence that explains them agree, also with a line that plays twice.
#[test]
fn the_reason_agrees_with_the_numbers() {
    let d = tempfile::tempdir().unwrap();
    let (mut short, mut teasers) = (0, 0);
    for (name, text) in TALKS.into_iter().chain(FRESH) {
        let (words, _, length) = dialogue(text, 2);
        let r = ok("social", &d.path().join(name), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [20, 45, 60], "hook": "teaser"}));
        for v in items(&r["versions"]) {
            let (target, seconds, twice) = (n(&v["target"]), n(&v["seconds"]), n(&v["repeated_seconds"]));
            assert!((target - seconds - n(&v["short_by"])).abs() < 2e-3 && (seconds - n(&v["timeline"]["duration"])).abs() < 2e-3, "{v}");
            assert!((repeats(&v["timeline"]) - twice).abs() < 2e-3, "{} plays twice, {twice} is told", repeats(&v["timeline"]));
            teasers += (twice > 0.) as usize;
            let plan = items(&r["lengths"]).iter().find(|p| p["target"] == v["target"]).unwrap();
            assert_eq!((&plan["seconds"], &plan["short_by"]), (&v["seconds"], &v["short_by"]));
            let Some(why) = v["why_short"].as_str() else { continue };
            short += 1;
            assert!(why.contains(&format!("fills {:.1} of", seconds - twice)) && why.contains("play a line twice") == (twice > 0.), "{seconds} {twice}: {why}");
        }
    }
    assert!(short > 0 && teasers > 0);
}

/// People talk over the end of a story, and the next story starts there. The sound they share is
/// heard once, or the result says how much is heard twice.
#[test]
fn stories_that_overlap_are_joined_without_an_echo() {
    let d = tempfile::tempdir().unwrap();
    let mut joined = 0;
    for (name, text) in FRESH.into_iter().chain([("bakery", include_str!("data/social_bakery.txt"))]) {
        let text: String = text.lines().filter(|l| !l.starts_with('[')).map(|l| format!("{l}\n")).collect();
        for over in [0.04, 0.08, 0.13] {
            let (mut words, lines, length) = dialogue(&text, 3);
            // Everything from a question on moves up, so that it starts before the last word is over.
            let (mut k, mut shift, mut end) = (0, 0., 0.);
            for l in &lines {
                if l.text.ends_with('?') && k > 0 {
                    shift = l.start - end + over;
                }
                for w in &mut words[k..k + l.text.split(' ').count()] {
                    w["start"] = json!(ms(n(&w["start"]) - shift));
                    w["end"] = json!(ms(n(&w["end"]) - shift));
                }
                k += l.text.split(' ').count();
                end = l.end - shift;
            }
            let r = ok("social", &d.path().join(format!("{name}{over}")), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [30, 45, 60]}));
            for v in items(&r["versions"]) {
                joined += (items(&v["parts"]).len() > 1) as usize;
                assert!((repeats(&v["timeline"]) - n(&v["repeated_seconds"])).abs() < 2e-3, "{name} {over} {}: {} plays twice, {} is told", v["target"], repeats(&v["timeline"]), v["repeated_seconds"]);
            }
        }
    }
    assert!(joined > 0, "nothing was joined, so nothing was checked");
}

/// A long chat between two pauses looks like a topic. It is never presented as a story.
#[test]
fn a_long_chat_is_marked_as_possible_small_talk() {
    let d = tempfile::tempdir().unwrap();
    let mut chats = 0;
    for seed in 1..=2 {
        let (words, lines, length) = dialogue(include_str!("data/social_chat.txt"), seed);
        let r = ok("social", &d.path().join(seed.to_string()), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [15, 30, 45, 60]}));
        for v in items(&r["versions"]) {
            for p in items(&v["parts"]) {
                if lines.iter().any(|l| l.label.starts_with('P') && l.start > n(&p["from"]) && l.end < n(&p["to"]) + 0.01) {
                    continue;
                }
                chats += 1;
                assert!(p["may_be_talk"] == true && p["reason"].as_str().unwrap().contains("only small talk") && v["may_be_talk"] == true, "{p}");
                assert!(warned(&r, "may be only small talk"), "{}", r["warnings"]);
            }
        }
    }
    assert!(chats > 0);
}

const GOAT: &str = "|B: How did I end up with a goat on the roof?\n|B: My brother left a ladder against the wall in the spring.\n|B: The goat had been watching him for a week.\n|B: By the time I came home she was asleep next to the chimney!\n|B: So I called the fire service and they laughed.\n|B: They said they only do cats.\n|B: In the end my mother walked out with a bucket of apples and stood by the gate.\n|B: The goat came down on her own and nobody has moved the ladder since, it turned out she likes the view.\n";

/// A recording with one story has no next one, only longer cuts of the same.
#[test]
fn a_longer_cut_of_the_same_story_is_not_another_moment() {
    let d = tempfile::tempdir().unwrap();
    let run = |name: &str, text: &str, count: usize| {
        let (words, _, length) = dialogue(text, 4);
        ok("social", &d.path().join(name), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [15, 20, 25, 30, 40, 60], "count": count, "least_fill": 0.2}))
    };
    let mut short = 0;
    for (name, text) in [("one", GOAT.to_string()), ("told twice", format!("{GOAT}[pause 3]\n{GOAT}"))] {
        for count in [1, 2] {
            let r = run(&format!("{name}{count}"), &text, count);
            for v in items(&r["versions"]) {
                let Some(why) = v["why_short"].as_str() else { continue };
                short += 1;
                assert!(!why.contains("next one") && !why.contains("other moment"), "{name} {}: {why}", v["target"]);
            }
        }
    }
    assert!(short > 0);
    // Control: a second story that does not fit any more is told about, with its real length.
    let other = "[pause 3]\n|A: Why did you sell the blue boat?\n|A: The engine was older than my father was.\n|A: Every summer I fixed one part and broke two others.\n|A: A museum came and put it behind glass.\n|A: It turned out they had looked for one like it for eleven years.\n";
    let r = run("two", &format!("{GOAT}{other}"), 1);
    assert!(items(&r["versions"]).iter().any(|v| v["why_short"].as_str().is_some_and(|w| w.contains("The shortest other moment"))), "{}", r["lengths"]);
}

/// "It fills the length" is only said of a version that does.
#[test]
fn a_version_that_is_nearly_full_says_what_it_lacks() {
    let d = tempfile::tempdir().unwrap();
    let mut nearly = 0;
    for (name, text) in TALKS.into_iter().chain(FRESH) {
        let (words, _, length) = dialogue(text, 2);
        let r = ok("social", &d.path().join(name), &json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [20, 30, 45, 60]}));
        for p in items(&r["lengths"]).iter().filter(|p| n(&p["seconds"]) > 0.) {
            let share = n(&p["seconds"]) / n(&p["target"]);
            nearly += (0.85..0.97).contains(&share) as usize;
            assert_eq!(p["reason"].as_str().unwrap().contains("It fills the length"), share >= 0.97, "{share}: {}", p["reason"]);
        }
    }
    assert!(nearly > 0);
}

/// People laugh and say "no way" in small talk too, and small talk also starts with a question.
#[test]
fn small_talk_with_a_laugh_is_marked_and_nothing_is_claimed_about_it() {
    let d = tempfile::tempdir().unwrap();
    let laugh = "|A: Can we do the outside shots now?\n|A: It looks like rain.\n|B: It always looks like rain when you are here.\n|A: [laughter]\n|B: Give me two minutes.\n|B: I need my coat.\n|A: Take the green one.\n|A: It is by the door.\n";
    let cable = "|A: Did you bring the long cable with you today?\n|B: I did not.\n|B: I thought that you had it!\n|A: No way.\n|B: It must be in the van.\n|B: I will go and look for it.\n|A: Bring the tape as well, please.\n";
    for (name, chat) in [("laugh", laugh), ("cable", cable)] {
        let (words, lines, length) = dialogue(&format!("{chat}[pause 2.5]\n{GOAT}"), 4);
        let story = lines.iter().find(|l| l.text.contains("goat on the roof")).unwrap().start;
        let config = json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [15, 30, 60], "count": 3});
        let r = ok("social", &d.path().join(name), &config);
        let (mut chats, mut stories) = (0, 0);
        for v in items(&r["versions"]) {
            for p in items(&v["parts"]) {
                let (talk, why) = (n(&p["to"]) < story, p["reason"].as_str().unwrap());
                chats += talk as usize;
                stories += !talk as usize;
                assert_eq!(p["may_be_talk"], talk, "{p}");
                assert_eq!((why.contains("only small talk"), why.contains("It asks") || why.contains("ends")), (talk, !talk), "{why}");
                if talk {
                    assert!(v["may_be_talk"] == true && warned(&r, "may be only small talk"));
                    let clips = track(&v["timeline"], "A1");
                    assert!(clips.iter().filter(|c| n(&c["in"]) < story).all(|c| !c["reason"].as_str().unwrap().contains("ends just before a pause")), "{clips:?}");
                }
            }
        }
        assert!(chats > 0 && stories > 0, "{name}: {chats} chats, {stories} stories: {}", r["lengths"]);
        // The same moment in the list of highlights.
        let h = ok("highlights", &d.path().join(format!("{name}-h")), &json!({"file": config["file"], "duration": length, "words": words}));
        for h in items(&h["highlights"]).iter().chain(items(&h["left_out"])).filter(|h| n(&h["out"]) < story) {
            assert!(h["may_be_talk"] == true && h["reason"].as_str().unwrap().contains("only small talk"), "{h}");
        }
    }
}

/// A version that was left out as too short is not one of the "other versions".
#[test]
fn versions_that_were_left_out_are_not_counted() {
    let d = tempfile::tempdir().unwrap();
    let boat = "[pause 3]\n|A: Why did you sell the blue boat?\n|A: The engine was older than my father was.\n|A: It turned out a museum had looked for one like it for eleven years.\n";
    let (words, _, length) = dialogue(&format!("{GOAT}{boat}"), 4);
    let base = json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [45], "count": 2, "join_moments": false});
    let run = |name: &str, least: f64| {
        let mut c = base.clone();
        c["least_fill"] = json!(least);
        ok("social", &d.path().join(name), &c)
    };
    let both = run("both", 0.1);
    let mut fills: Vec<f64> = items(&both["versions"]).iter().map(|v| n(&v["seconds"]) / 45.).collect();
    fills.sort_by(f64::total_cmp);
    assert!(fills.len() == 2 && items(&both["versions"]).iter().all(|v| v["why_short"].as_str().unwrap().contains("Other versions use")), "{}", both["lengths"]);
    let r = run("one", (fills[0] + fills[1]) / 2.);
    assert_eq!(items(&r["versions"]).len(), 1);
    assert!(!r["lengths"].to_string().contains("Other versions use"), "{}", r["lengths"]);
}

const VIOLIN: &str = "|A: How did you find the lost violin?\n|A: An old man called me from a village in the north.\n|A: He had kept the violin wrapped in a blue blanket.\n{again}|A: I drove there through the snow the same night.\n|A: It turned out he had played it at my wedding!\n";
const RETAKE: &str = "|A: He had kept the violin wrapped in an old blue blanket.\n";

/// A story that is left out because of a repeated line was found, and the person can repair it.
#[test]
fn a_story_with_a_repeated_line_is_named_not_denied() {
    let d = tempfile::tempdir().unwrap();
    let run = |name: &str, text: &str, more: Value| {
        let (words, lines, length) = dialogue(text, 4);
        let mut c = json!({"file": stub(d.path(), "a.mp4"), "duration": length, "words": words, "targets": [15, 30, 60]});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        (ok("social", &d.path().join(name), &c), lines)
    };
    let denied = "Nothing with a clear start";
    let clock = |t: f64| format!("{}:{:02}", t as i64 / 60, t as i64 % 60);
    for (name, again) in [("retake", RETAKE), ("sorry", "|A: Sorry, he had kept the violin wrapped in a blue blanket.\n")] {
        let (r, lines) = run(name, &VIOLIN.replace("{again}", again), json!({}));
        assert!(items(&r["versions"]).is_empty());
        println!("{name}: {:#}", r["lengths"]);
        for p in items(&r["lengths"]) {
            let why = p["reason"].as_str().unwrap();
            assert!(!why.contains(denied) && why.contains("the same line twice"), "{name} {}: {why}", p["target"]);
            for l in &lines[2..4] {
                assert!(why.contains(&format!("\u{201c}{}\u{201d} at {}", l.text, clock(l.start))), "{name}: {why}");
            }
            // What stands in the way besides the repeat, so nobody repairs it for nothing.
            assert_eq!((why.contains("there is room for"), why.contains("you set as the least"), why.contains("try again")), (p["target"] == 15., p["target"] == 60., p["target"] == 30.), "{why}");
        }
        assert_eq!(items(&r["unmet"]).iter().map(|u| &u["reason"]).collect::<Vec<_>>(), items(&r["lengths"]).iter().map(|u| &u["reason"]).collect::<Vec<_>>());
    }
    // A repeat that is a question can start a shorter story. When that one is too short, the repeat is still the reason.
    let host = "|B: He had kept the violin wrapped in a blue blanket?\n";
    let (r, _) = run("host", &VIOLIN.replace("{again}", host), json!({"targets": [30], "least_fill": 0.6}));
    let why = r["lengths"][0]["reason"].as_str().unwrap();
    assert!(items(&r["versions"]).is_empty() && why.contains("This version fills") && why.contains("the same line twice") && why.contains("blanket?\u{201d} at 0:"), "{why}");
    // Doing what the reason says works.
    let (r, _) = run("once", &VIOLIN.replace("{again}", ""), json!({"targets": [30]}));
    assert!(items(&r["versions"]).len() == 1 && !r["lengths"].to_string().contains("line twice"), "{}", r["lengths"]);
    // A longer story without a repeat is not the shortest one that was found.
    let both = format!("{}[pause 3]\n{GOAT}", VIOLIN.replace("{again}", RETAKE));
    let (r, _) = run("both", &both, json!({"targets": [22], "tighten": true}));
    assert!(items(&r["versions"]).is_empty() && r["lengths"][0]["reason"].as_str().unwrap().contains("the same line twice"), "{}", r["lengths"]);
    // Where nothing was found, that is still what it says.
    let (r, _) = run("none", "|A: The van is blue.\n|A: The road is long and flat here.\n|A: We have two bags in the back.\n", json!({"targets": [30]}));
    assert!(r["lengths"][0]["reason"].as_str().unwrap().contains(denied), "{}", r["lengths"]);
}

/// A line said twice makes plain talk score like a story. Without the repeat there is none.
#[test]
fn plain_talk_that_repeats_itself_is_not_a_story() {
    let d = tempfile::tempdir().unwrap();
    let file = stub(d.path(), "a.mp4");
    let run = |name: String, lines: &[&str], least: f64| {
        let (words, _, length) = dialogue(&lines.iter().map(|l| format!("|A: {l}\n")).collect::<String>(), 3);
        ok("social", &d.path().join(name), &json!({"file": file, "duration": length, "words": words, "targets": [15, 30], "least_fill": least}))
    };
    let talk = ["The shed is green and stands near the road.", "There are nine boxes on the lower shelf today.", "The river is about two miles from this house.", "My sister works at the bakery on the corner.", "The fence along the field is made of oak."];
    for i in 0..talk.len() {
        for (name, copies) in [("twice", 1), ("three", 2)] {
            let mut lines = talk.to_vec();
            lines.extend(vec![talk[i]; copies]);
            let r = run(format!("{name}{i}"), &lines, 0.4);
            assert!(items(&r["versions"]).is_empty());
            for p in items(&r["lengths"]) {
                assert!(p["reason"].as_str().unwrap().contains("Nothing with a clear start"), "{name} {i}: {}", p["reason"]);
            }
        }
    }
    // Controls: a real story with a repeat is still named, and the copy it says to cut is the right one.
    let story = ["How did you lose the whole orchard in one night?", "The frost came down the valley just after midnight.", "We lit forty small fires between the rows of trees.", "My brother drove the tractor up and down until dawn.", "It turned out the oldest trees had survived after all!"];
    for i in 1..story.len() - 1 {
        for at in i + 1..story.len() {
            let mut lines = story.to_vec();
            lines.insert(at, story[i]);
            let why = run(format!("s{i}{at}"), &lines, 0.4)["lengths"][1]["reason"].as_str().unwrap().to_string();
            assert!(why.contains("A story that fits was found") && why.contains("Cut one of them out"), "{i} {at}: {why}");
            for (way, cut) in [("a", i), ("b", at)] {
                let mut once = lines.clone();
                once.remove(cut);
                assert!(!items(&run(format!("c{i}{at}{way}"), &once, 0.4)["versions"]).is_empty(), "the advice does not work: {i} {at}");
            }
        }
    }
    // Only the first question opens the story well enough here, so it names the copy to cut.
    let mut lines = story.to_vec();
    lines.insert(3, story[0]);
    let strict = |name: &str, lines: &[&str]| {
        let (words, _, length) = dialogue(&lines.iter().map(|l| format!("|A: {l}\n")).collect::<String>(), 3);
        ok("social", &d.path().join(name), &json!({"file": file, "duration": length, "words": words, "targets": [30], "minimum_score": 0.9}))
    };
    let r = strict("named", &lines);
    assert!(r["lengths"][0]["reason"].as_str().unwrap().contains("Cut the second one out"), "{}", r["lengths"][0]["reason"]);
    for (name, cut, works) in [("cut_first", 0, false), ("cut_second", 3, true)] {
        let mut once = lines.clone();
        once.remove(cut);
        assert_eq!(!items(&strict(name, &once)["versions"]).is_empty(), works, "{name}");
    }
    // Without the repeat it would be too short, so nobody is told to cut it for nothing.
    let once = n(&run("once".into(), &story, 0.4)["versions"][0]["seconds"]);
    let mut lines = story.to_vec();
    lines.insert(2, story[1]);
    let r = run("short".into(), &lines, once / 30. + 0.04);
    let why = r["lengths"][1]["reason"].as_str().unwrap();
    assert!(why.contains("Without the repeat it fills only about") && !why.contains("try again"), "{why}");
}
