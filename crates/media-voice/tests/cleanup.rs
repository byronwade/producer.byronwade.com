mod common;
use common::*;
use serde_json::json;
use std::path::Path;

/// Cleans mono sound and returns the result with the samples.
fn clean(d: &Path, name: &str, x: &[f64], mut config: serde_json::Value) -> (serde_json::Value, Vec<f64>) {
    let src = d.join(format!("{name}.wav"));
    save(&src, x, 1);
    let before = std::fs::read(&src).unwrap();
    config["file"] = json!(src);
    let r = job("cleanup", &d.join(name), config);
    assert!(r["error"].is_null(), "{name}: {r}");
    assert_eq!(before, std::fs::read(&src).unwrap(), "the source must not change");
    let y = load(&path(&r["output"]));
    assert_eq!(x.len(), y.len(), "{name}: the length must not change");
    leaves_the_choice(&r);
    (r, y)
}
/// Whatever happened, the original stays in use, and any change comes with something to listen to.
fn leaves_the_choice(r: &serde_json::Value) {
    let changed = ["noise", "hum", "echo"].iter().any(|s| r["applied"][s] != 0.0);
    assert!(r["in_use"] == "original" && (r["recommend"] == "original" || changed && r["recommend"] == "listen"), "{r}");
    assert_eq!(changed, r["comparison"].is_object(), "{r}");
    says_only_what_was_measured(r);
}
/// The tool cannot tell a voice, music, a fan and a machine apart, so it may say what it measured and what that may affect, never what the sound is.
fn says_only_what_was_measured(r: &serde_json::Value) {
    let mut said: Vec<&str> = vec![r["message"].as_str().unwrap()];
    said.extend(r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()));
    said.extend(r["comparison"]["places"].as_array().into_iter().flatten().map(|p| p["reason"].as_str().unwrap()));
    // What cleanup may touch is always the same open list. Outside it, no source may be named at all.
    let words = said.join(" ").to_lowercase().replace("speech, music or other sound you want to keep", "");
    let guesses = ["voice", "speech", "speak", "talk", "people", "music", "note", "instrument", "drum", "bass", "fan", "machine", "fridge", "traffic", "wind", "very live", "steady noise", "only be", "cleaner", "better", "worse"];
    let named: Vec<_> = guesses.iter().filter(|g| words.split(|c: char| !c.is_alphabetic()).any(|w| w.starts_with(**g)) || g.contains(' ') && words.contains(**g)).collect();
    assert!(named.is_empty(), "{named:?} in: {words}");
    // No pitch is named, and no warning sends a person to a stage that may do nothing.
    assert!(!words.contains(" hz") && !said[1..].iter().any(|s| s.contains("turn on") || s.contains("clean ")), "{said:?}");
    let message = said[0];
    if !r["comparison"].is_object() {
        // Whatever the reason, the same words.
        let kept = ["the same sound as the original", "only the sound that could be read"].map(|k| format!("Nothing was cleaned with these settings, and this copy holds {k}."));
        assert!(kept.iter().any(|k| k == message) && !said.iter().any(|s| s.contains("the comparison")), "{said:?}");
        // The one step that always runs stands apart, with the settings it needs, for a caller that has them.
        assert_eq!(r["next_step"], json!({"needs": ["room_tone", "noise"], "message": NEXT}), "{r}");
        return;
    }
    assert_eq!(r.get("next_step"), Some(&json!(null)), "{r}");
    // How much went is what the clips show, and a person is asked to listen to it.
    let gain = |k: &str| r["comparison"]["gain_db"][k].as_f64().unwrap();
    let quieter = gain("taken_out") - gain("original");
    match message.split_once(" dB quieter than the original. ") {
        Some((before, _)) => assert!((before.rsplit_once(" is about ").unwrap().1.parse::<f64>().unwrap() - quieter).abs() < 0.51, "{r}"),
        None if message.contains("too quiet to measure") => assert_eq!(quieter, 0., "{r}"),
        None => assert!(message.contains("about as loud as the original, or louder") && quieter < 0.51, "{r}"),
    }
    assert!(message.contains(" Listen to it") && !message.contains("turn on"), "{message}");
    // A loss is owned up to whenever a measured value is past its limit.
    let past = |value: &str, limit: f64| r["measured"][value].as_f64().is_some_and(|v| v > limit);
    let loss = past("voice_change_db", r["measured"]["voice_change_limit_db"].as_f64().unwrap()) || past("notes_taken", 1.);
    assert!((r["verdict"] == "possible loss") == loss && message.contains("may have taken out") == loss, "{r}");
}
/// What a person can do about a sound that was left alone.
const NEXT: &str = "If you hear something you do not want, find a part where you hear it by itself, mark that part as room tone, and turn on noise cleanup. You will then get short clips to compare.";
/// Cleanup ran, measured no loss, and asks the person to listen.
fn asks(r: &serde_json::Value) -> bool {
    leaves_the_choice(r);
    r["verdict"] == "cleaned" && r["recommend"] == "listen"
}
/// Level in the middle of the pauses, where only the room is heard.
fn quiet(clean: &[f64], x: &[f64]) -> f64 {
    let parts: Vec<f64> = pauses(clean, 0.3).iter().map(|(a, b)| power(&x[a + 7200..*b - 2400])).collect();
    db(parts.iter().sum::<f64>() / parts.len() as f64)
}

#[test]
fn the_test_meters_behave() {
    let x = voice("Zira");
    let noise = fan(x.len(), 4);
    let scores: Vec<f64> = [30., 15., 5., -5.].iter().map(|r| stoi(x, &add(x, &noise, *r))).collect();
    println!("STOI at 30, 15, 5 and -5 dB: {scores:.3?}");
    assert!((stoi(x, x) - 1.).abs() < 1e-9 && segmental(x, x) == 35. && distance(x, x) == 0.);
    assert!(scores.windows(2).all(|w| w[1] < w[0] - 0.005) && scores[0] > 0.98 && scores[3] < 0.8);
}

#[test]
fn steady_noise_drops_and_the_voice_stays() {
    let d = tempfile::tempdir().unwrap();
    for (name, seed) in [("David", 11), ("Zira", 77)] {
        let x = voice(name);
        for ratio in [25., 15., 5.] {
            let noisy = add(x, &fan(x.len(), seed), ratio);
            let (r, y) = clean(d.path(), &format!("{name}{ratio}"), &noisy, json!({}));
            let (s, t) = ((segmental(x, &noisy), segmental(x, &y)), (stoi(x, &noisy), stoi(x, &y)));
            let (l, q) = ((distance(x, &noisy), distance(x, &y)), quiet(x, &noisy) - quiet(x, &y));
            println!("{name} {ratio} dB: pauses {q:.1} dB quieter, segmental SNR {:.1} to {:.1}, STOI {:.3} to {:.3}, distance {:.1} to {:.1} dB, voice changed {} dB", s.0, s.1, t.0, t.1, l.0, l.1, r["measured"]["voice_change_db"]);
            assert!(asks(&r), "{r}");
            assert!(q >= 10. && s.1 >= s.0 + 1. && t.1 >= t.0 - 0.005 && l.1 < l.0);
        }
    }
}

#[test]
fn hum_is_found_and_removed_and_a_low_voice_is_not_hum() {
    let d = tempfile::tempdir().unwrap();
    for (name, base) in [("David", 50.03), ("Zira", 59.96)] {
        let x = voice(name);
        let level = [(1, 1.), (2, 0.5), (3, 0.6), (5, 0.3), (7, 0.2)];
        let hummed: Vec<f64> = add(x, &fan(x.len(), 5), 45.).iter().enumerate().map(|(i, s)| {
            s + level.iter().map(|(n, a)| a * 0.01 * (2. * std::f64::consts::PI * base * *n as f64 * i as f64 / RATE as f64 + *n as f64).sin()).sum::<f64>()
        }).collect();
        let (r, y) = clean(d.path(), &format!("hum{name}"), &hummed, json!({}));
        let (a, b) = *pauses(x, 0.3).iter().filter(|p| p.0 > RATE).max_by_key(|p| p.1 - p.0).unwrap();
        let drops: Vec<f64> = level.iter().map(|(n, _)| db(tone(&hummed[a + 2400..b], base * *n as f64)) - db(tone(&y[a + 2400..b], base * *n as f64))).collect();
        println!("{name}: found {}, lines fell {drops:.1?} dB, STOI {:.4}, segmental SNR {:.1} to {:.1}", r["found"]["hum"], stoi(x, &y), segmental(x, &hummed), segmental(x, &y));
        assert!((r["found"]["hum"]["hz"].as_f64().unwrap() - base).abs() < 0.05);
        assert!(drops.iter().all(|d| *d > 15.));
        assert!(stoi(x, &y) > 0.98);
        assert!(asks(&r), "{r}");
        for (case, sound) in [("plain", x.to_vec()), ("hiss", add(x, &fan(x.len(), 5), 20.))] {
            let (r, _) = clean(d.path(), &format!("no-hum-{case}{name}"), &sound, json!({}));
            assert!(r["found"]["hum"].is_null(), "{name} {case}: {}", r["found"]["hum"]);
        }
    }
}

#[test]
fn echo_softens_and_a_dry_voice_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    for (name, seed) in [("David", 21), ("Zira", 88)] {
        let x = voice(name);
        for seconds in [0.4, 0.8, 1.2] {
            let (wet, early) = room(x, seconds, 3., seed);
            let (r, y) = clean(d.path(), &format!("{name}{seconds}"), &wet, json!({}));
            // How loud the room still is 100 to 250 ms after each word group ends.
            let tail = |s: &[f64]| { let p: Vec<f64> = pauses(x, 0.3).iter().filter(|p| p.0 > RATE).map(|p| power(&s[p.0 + 4800..p.0 + 12000])).collect(); db(p.iter().sum::<f64>() / p.len() as f64) };
            println!("{name} {seconds} s: notes taken {}, read as {}, after {}, tails {:.1} dB quieter, segmental SNR {:.1} to {:.1}, STOI {:.3} to {:.3}, distance {:.1} to {:.1} dB", r["measured"]["notes_taken"], r["found"]["echo_decay_seconds"], r["measured"]["echo_decay_seconds_after"],
                tail(&wet) - tail(&y), segmental(&early, &wet), segmental(&early, &y), stoi(&early, &wet), stoi(&early, &y), distance(&early, &wet), distance(&early, &y));
            assert!(asks(&r), "{r}");
            assert!(tail(&wet) - tail(&y) >= 5. && stoi(&early, &y) > stoi(&early, &wet) + 0.02 && segmental(&early, &y) > segmental(&early, &wet) + 1.);
        }
        for ratio in [40., 20., 10.] {
            let (r, _) = clean(d.path(), &format!("{name}dry{ratio}"), &add(x, &fan(x.len(), 3), ratio), json!({}));
            println!("{name} dry with noise at {ratio} dB: read as {}", r["found"]["echo_decay_seconds"]);
            assert_eq!(r["applied"]["echo"], 0.0);
        }
    }
}

/// Bright hisses like s and t, which the synthetic voices lack above 8 kHz, and a buzz that fades after each like
/// a word ending: 60 dB in `fade` seconds, while the pitch falls by `glide` Hz.
fn words(fade: f64, glide: f64) -> (Vec<f64>, Vec<usize>) {
    let mut x = vec![0.; RATE * 20];
    let mut r = Random(31);
    let hiss = above(&(0..RATE * 20).map(|_| r.flat()).collect::<Vec<_>>(), 5000.);
    let marks: Vec<usize> = (0..18).map(|i| RATE + i * RATE).collect();
    for (n, at) in marks.iter().enumerate() {
        if n % 2 == 0 {
            let length = if n % 4 == 0 { 0.02 } else { 0.09 };
            for i in 0..(length * RATE as f64) as usize { x[at + i] = hiss[at + i] * 0.08 }
        }
        for i in 0..RATE / 2 {
            let t = i as f64 / RATE as f64;
            let turns = 140. * t - glide * t * t;
            let v: f64 = (1..12).map(|h| (2. * std::f64::consts::PI * h as f64 * turns).sin() / h as f64).sum();
            x[at + 4800 + i] += v * 0.12 * (t * 100.).min(1.) * 10f64.powf(-3. * (t - 0.1).max(0.) / fade);
        }
    }
    (x, marks)
}

#[test]
fn consonants_and_word_tails_survive() {
    let d = tempfile::tempdir().unwrap();
    let (x, marks) = words(0.2, 30.);
    let noise = fan(x.len(), 6);
    for ratio in [30., 20.] {
        let noisy = add(&x, &noise, ratio);
        let (r, y) = clean(d.path(), &format!("s{ratio}"), &noisy, json!({}));
        let (hx, hy) = (above(&x, 5000.), above(&y, 5000.));
        let mut kept = [Vec::new(), Vec::new()];
        for (n, at) in marks.iter().enumerate().filter(|m| m.0 % 2 == 0) {
            let part = *at..at + if n % 4 == 0 { 960 } else { 4320 };
            kept[(n % 4 != 0) as usize].push(db(power(&hy[part.clone()])) - db(power(&hx[part])));
        }
        // The tail while it falls from 15 to 27 dB under the start of the word.
        let tails: Vec<f64> = marks.iter().map(|at| { let p = at + 4800 + 7200..at + 4800 + 9120; let (a, b) = (&x[p.clone()], &y[p]); a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>() / a.iter().map(|a| a * a).sum::<f64>() }).collect();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        println!("{ratio} dB: 20 ms hisses {:+.1} dB, 90 ms hisses {:+.1} dB, word tails {:+.1} dB, voice changed {}", mean(&kept[0]), mean(&kept[1]), 20. * mean(&tails).log10(), r["measured"]["voice_change_db"]);
        assert!(mean(&kept[0]).abs() < 3. && mean(&kept[1]).abs() < 1.5 && 20. * mean(&tails).log10() > -3.);
    }
    // Known weakness: notes that fade as slowly as a room lose their tails at the default settings. The result has to admit it.
    let (sung, marks) = words(0.35, 0.);
    let (r, y) = clean(d.path(), "sung", &add(&sung, &noise, 30.), json!({}));
    let kept = marks.iter().map(|at| { let p = at + 13600..at + 16800; let (a, b) = (&sung[p.clone()], &y[p]); a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>() / a.iter().map(|a| a * a).sum::<f64>() }).sum::<f64>() / marks.len() as f64;
    println!("ringing notes: echo {}, tails {:+.1} dB, voice changed {}, says {}", r["applied"]["echo"], 20. * kept.abs().log10(), r["measured"]["voice_change_db"], r["verdict"]);
    assert!(r["applied"]["echo"] == 0.0 || r["recommend"] == "original");
}

#[test]
fn clean_speech_is_left_alone_and_harm_is_admitted() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        let x = voice(name);
        let (r, y) = clean(d.path(), &format!("{name}clean"), x, json!({}));
        assert_eq!((r["verdict"].as_str().unwrap(), r["recommend"].as_str().unwrap()), ("nothing found", "original"));
        assert!(x.iter().zip(&y).all(|(a, b)| *a as f32 as f64 == *b), "nothing to do means the same samples");
        let (r, y) = clean(d.path(), &format!("{name}forced"), x, json!({"noise": 1, "echo": 1}));
        println!("{name} clean, forced to full: segmental SNR {:.1}, STOI {:.4}, distance {:.2} dB, says {}", segmental(x, &y), stoi(x, &y), distance(x, &y), r["verdict"]);
        // Little is lost, and the result still says that nothing called for it.
        assert!(stoi(x, &y) > 0.99 && r["warnings"].to_string().contains("turned on noise and echo cleanup. The checks alone would have left it off"), "{r}");
        // Speech marked as room tone teaches the tool to remove speech.
        let noisy = add(x, &fan(x.len(), 9), 25.);
        let (r, y) = clean(d.path(), &format!("{name}marked"), &noisy, json!({"room_tone": {"start": 2, "end": 6}}));
        println!("{name} with speech marked as room tone: STOI {:.3} to {:.3}, voice changed {} dB, says {}, {}", stoi(x, &noisy), stoi(x, &y), r["measured"]["voice_change_db"], r["verdict"], r["warnings"]);
        assert!(stoi(x, &y) < stoi(x, &noisy) - 0.03);
        assert_eq!((r["verdict"].as_str().unwrap(), r["recommend"].as_str().unwrap()), ("possible loss", "original"));
        // The right half second teaches it properly.
        let (a, _) = *pauses(x, 0.45).iter().find(|p| p.0 > RATE).unwrap();
        let from = a as f64 / RATE as f64 + 0.1;
        let (r, y) = clean(d.path(), &format!("{name}tone"), &noisy, json!({"room_tone": {"start": from, "end": from + 0.3}}));
        println!("{name} with a real pause marked: pauses {:.1} dB quieter, STOI {:.3}", quiet(x, &noisy) - quiet(x, &y), stoi(x, &y));
        assert!(asks(&r), "{r}");
        assert!(quiet(x, &noisy) - quiet(x, &y) > 8.);
    }
}

/// New words, noise and rooms that played no part in tuning.
#[test]
fn unseen_material_holds_up() {
    let d = tempfile::tempdir().unwrap();
    for (name, seed) in [("David", 40961), ("Zira", 70423)] {
        let x = &speak(name, "unseen.txt");
        for ratio in [18., 8.] {
            let noisy = add(x, &fan(x.len(), seed), ratio);
            let (r, y) = clean(d.path(), &format!("{name}{ratio}"), &noisy, json!({}));
            let q = quiet(x, &noisy) - quiet(x, &y);
            println!("unseen {name} {ratio} dB: pauses {q:.1} dB quieter, segmental SNR {:.1} to {:.1}, STOI {:.3} to {:.3}, says {}", segmental(x, &noisy), segmental(x, &y), stoi(x, &noisy), stoi(x, &y), r["verdict"]);
            assert!(asks(&r) && q >= 10. && segmental(x, &y) >= segmental(x, &noisy) + 1. && stoi(x, &y) >= stoi(x, &noisy) - 0.005);
        }
        let (wet, early) = room(x, 0.6, 1., seed);
        let (r, y) = clean(d.path(), &format!("{name}room"), &wet, json!({}));
        println!("unseen {name} 0.6 s room: read as {}, segmental SNR {:.1} to {:.1}, STOI {:.3} to {:.3}, says {}", r["found"]["echo_decay_seconds"], segmental(&early, &wet), segmental(&early, &y), stoi(&early, &wet), stoi(&early, &y), r["verdict"]);
        assert!(asks(&r) && stoi(&early, &y) > stoi(&early, &wet) + 0.02);
        let dry = clean(d.path(), &format!("{name}dry"), x, json!({})).0;
        println!("unseen {name} dry: read as {}, says {}", dry["found"]["echo_decay_seconds"], dry["verdict"]);
        assert_eq!(dry["verdict"], "nothing found");
    }
}

#[test]
fn other_sample_rates_and_surround_work() {
    let d = tempfile::tempdir().unwrap();
    let x = &voice("Zira")[..RATE * 12];
    let noisy = add(x, &fan(x.len(), 15), 18.);
    let master = d.path().join("master.wav");
    save(&master, &noisy, 1);
    for (rate, layout, channels) in [(16000, "mono", 1), (44100, "stereo", 2), (96000, "mono", 1), (48000, "5.1", 6)] {
        let (src, back) = (d.path().join(format!("{rate}.wav")), d.path().join(format!("{rate}-back.wav")));
        let copies: String = (0..channels).map(|c| format!("|c{c}=c0")).collect();
        ffmpeg(&["-i", master.to_str().unwrap(), "-ar", &rate.to_string(), "-af", &format!("pan={layout}{copies}"), "-c:a", "pcm_f32le"], &src);
        let r = job("cleanup", &d.path().join(format!("o{rate}")), json!({"file": src}));
        assert!(asks(&r), "{r}");
        assert!(r["sample_rate"] == rate && r["channels"] == channels, "{r}");
        ffmpeg(&["-i", r["output"].as_str().unwrap(), "-af", "pan=mono|c0=c0", "-ar", "48000", "-c:a", "pcm_f32le"], &back);
        let mut y = load(&back);
        assert!(y.len().abs_diff(x.len()) < 100, "{} {}", y.len(), x.len());
        y.resize(x.len(), 0.);
        println!("{rate} Hz, {channels} channels: pauses {:.1} dB quieter, STOI {:.3} to {:.3}", quiet(x, &noisy) - quiet(x, &y), stoi(x, &noisy), stoi(x, &y));
        assert!(quiet(x, &noisy) - quiet(x, &y) > 8. && stoi(x, &y) > stoi(x, &noisy) - 0.01);
    }
}

/// One clear repeat is a different problem from room echo, and it is not solved here. This records what happens.
#[test]
fn a_single_slap_echo_is_not_handled() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("Zira");
    let slap: Vec<f64> = (0..x.len()).map(|i| x[i] + if i < 5760 { 0. } else { 0.4 * x[i - 5760] }).collect();
    for (case, config) in [("default", json!({})), ("forced", json!({"echo": 0.6}))] {
        let (r, y) = clean(d.path(), case, &slap, config);
        println!("slap echo, {case}: says {}, segmental SNR {:.1} to {:.1}, STOI {:.3} to {:.3}", r["verdict"], segmental(x, &slap), segmental(x, &y), stoi(x, &slap), stoi(x, &y));
        // Asked for by name it runs, and the person is the judge.
        assert_eq!(r["recommend"], if case == "default" { "original" } else { "listen" });
    }
}

/// Other people talking cannot be told from the voice's own quiet sounds by level. It must stay untouched, and the message must say what a person can do.
#[test]
fn a_talking_background_is_not_called_noise() {
    let d = tempfile::tempdir().unwrap();
    let (x, other) = (voice("David"), voice("Zira"));
    let crowd: Vec<f64> = (0..x.len()).map(|i| other[(i + RATE * 7) % other.len()]).collect();
    let (r, _) = clean(d.path(), "crowd", &add(x, &crowd, 15.), json!({}));
    println!("second voice behind: {} {}", r["verdict"], r["found"]);
    assert!(r["applied"]["noise"] == 0.0 && r["recommend"] == "original" && r["next_step"]["message"] == NEXT);
}

/// Noise that swells is steady enough to hear and too restless to learn, so nothing may be changed.
#[test]
fn a_moving_background_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("David");
    let swell: Vec<f64> = fan(x.len(), 15).iter().enumerate().map(|(i, n)| n * (1. + 0.9 * (i as f64 / RATE as f64 * 4.4).sin())).collect();
    let (r, _) = clean(d.path(), "swell", &add(x, &swell, 12.), json!({}));
    println!("swelling noise: {} {}", r["verdict"], r["found"]);
    assert!(r["applied"]["noise"] == 0.0 && r["verdict"] == "not cleaned" && r["found"]["steady_noise"] == false && r["found"]["may_be_music"] == false);
    // Turned on by hand it runs. Noise is there, so the warning may not say that none was found.
    let (r, _) = clean(d.path(), "swell forced", &add(x, &swell, 12.), json!({"noise": 0.6}));
    let warnings = r["warnings"].to_string();
    assert!(r["applied"]["noise"] == 0.6 && warnings.contains("turned on noise cleanup") && !warnings.contains("found"), "{r}");
}

/// Edited clips often hold stretches of pure digital silence. They must not hide the real room tone.
#[test]
fn silent_gaps_do_not_hide_the_noise() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("Zira");
    let noisy = add(x, &fan(x.len(), 15), 15.);
    let (mut cut, mut plain) = (noisy.clone(), x.to_vec());
    for at in [0, 9, 17, 25] {
        cut[at * RATE..at * RATE + RATE].fill(0.);
        plain[at * RATE..at * RATE + RATE].fill(0.);
    }
    let (r, y) = clean(d.path(), "gaps", &cut, json!({}));
    println!("silent gaps: {} says {}, segmental SNR {:.1} to {:.1}", r["found"], r["verdict"], segmental(&plain, &cut), segmental(&plain, &y));
    assert!(asks(&r) && segmental(&plain, &y) > segmental(&plain, &cut) + 2.);
}

#[test]
fn bypass_is_sample_identical() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("Zira");
    // Peaks well above full scale, which any integer file would clip.
    let hot: Vec<f64> = x[..RATE * 4].iter().flat_map(|s| [s * 9., s * -3.]).collect();
    let float = d.path().join("hot.wav");
    save(&float, &hot, 2);
    let cd = d.path().join("cd.flac");
    ffmpeg(&["-i", float.to_str().unwrap(), "-af", "volume=0.1", "-ar", "44100"], &cd);
    let movie = d.path().join("late.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=160x90:r=25:d=5", "-itsoffset", "0.5", "-i", cd.to_str().unwrap(), "-c:a", "aac"], &movie);
    assert!(floats(&float).iter().any(|s| s.abs() > 1.5));
    for (n, (file, config)) in [(&float, json!({"bypass": true})), (&float, json!({"amount": 0})), (&cd, json!({"bypass": true}))].into_iter().enumerate() {
        let mut config = config;
        config["file"] = json!(file);
        let r = job("cleanup", &d.path().join(format!("b{n}")), config);
        assert!(r["bypassed"] == true && r.get("next_step") == Some(&json!(null)), "{r}");
        let (a, b) = (floats(file), floats(&path(&r["output"])));
        assert!(a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.to_bits() == b.to_bits()));
    }
    // Sound that starts late keeps its place against the picture.
    let r = job("cleanup", &d.path().join("late"), json!({"file": movie, "bypass": true}));
    let y = floats(&path(&r["output"]));
    let first = y.iter().position(|s| s.abs() > 0.002).unwrap() as f64 / 2. / 44100.;
    let start = floats(&cd).iter().position(|s| s.abs() > 0.002).unwrap() as f64 / 2. / 44100. + 0.5;
    println!("late sound starts at {first:.3} s, expected {start:.3} s");
    assert!((first - start).abs() < 0.03);
}

#[test]
fn amount_is_gradual_stereo_stays_put_and_removed_adds_up() {
    let d = tempfile::tempdir().unwrap();
    let x = &voice("Zira")[..RATE * 15];
    let noisy = add(x, &fan(x.len(), 8), 18.);
    let drops: Vec<f64> = [0.2, 0.5, 1.].iter().map(|a| quiet(x, &noisy) - quiet(x, &clean(d.path(), &format!("a{a}"), &noisy, json!({"amount": a})).1)).collect();
    println!("pauses quieter by {drops:.1?} dB at amounts 0.2, 0.5 and 1");
    assert!(drops[0] > 2. && drops[1] > drops[0] + 3. && drops[2] > drops[1] + 3.);
    // The right side 6 dB down must stay 6 dB down.
    let other = add(x, &fan(x.len(), 80), 18.);
    let src = d.path().join("stereo.wav");
    save(&src, &noisy.iter().zip(&other).flat_map(|(a, b)| [*a, b * 0.5]).collect::<Vec<_>>(), 2);
    let r = job("cleanup", &d.path().join("stereo"), json!({"file": src, "removed": true}));
    let (out, gone) = (path(&r["output"]), path(&r["removed"]));
    let lean = db(spoken(&ear(&out, 1))) - db(spoken(&ear(&out, 0)));
    assert!((lean + 6.02).abs() < 0.2, "{lean}");
    let worst = floats(&src).iter().zip(floats(&out).iter().zip(floats(&gone))).map(|(a, (b, c))| (a - b - c).abs()).fold(0., f32::max);
    assert!(worst < 1e-6, "{worst}");
}

#[test]
fn refuses_what_it_cannot_do() {
    let d = tempfile::tempdir().unwrap();
    let make = |name: &str, args: &[&str]| { let f = d.path().join(name); ffmpeg(args, &f); f };
    let silent = make("silent.wav", &["-f", "lavfi", "-i", "anullsrc=d=4"]);
    let mute = make("mute.mp4", &["-f", "lavfi", "-i", "testsrc2=s=160x90:d=1"]);
    let short = make("short.wav", &["-f", "lavfi", "-i", "anoisesrc=d=0.2"]);
    let good = make("good.wav", &["-f", "lavfi", "-i", "anoisesrc=d=3:a=0.1"]);
    let text = d.path().join("notes.wav");
    std::fs::write(&text, "not sound").unwrap();
    let cases = [(json!({"file": silent}), "silent"), (json!({"file": mute}), "no sound"), (json!({"file": short}), "too short"), (json!({"file": text}), "Cannot read"),
        (json!({"file": d.path().join("gone.wav")}), "existing"), (json!({"file": good, "amount": 2}), "between"), (json!({"file": good, "amount": "lots"}), "between"),
        (json!({"file": good, "bypass": "yes"}), "true or false"), (json!({"file": good, "audio_track": 2}), "no such"),
        (json!({"file": good, "room_tone": {"start": 1}}), "room_tone"), (json!({"file": good, "room_tone": {"start": 1, "end": 1.19}}), "at least 0.2 seconds"), (json!({"file": good, "room_tone": {"start": 1, "end": 9}}), "past the end")];
    for (n, (config, expected)) in cases.into_iter().enumerate() {
        let out = d.path().join(format!("r{n}"));
        let r = job("cleanup", &out, config);
        let error = r["error"].as_str().unwrap_or_else(|| panic!("{expected}: {r}"));
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(!out.join("receipt.json").exists());
    }
}

/// Every channel holds its own tone, so a lost or moved one shows.
#[test]
fn every_channel_survives() {
    let d = tempfile::tempdir().unwrap();
    for (n, (layout_name, channels)) in [("3.0", 3), ("quad", 4), ("5.1(side)", 6), ("7.1(wide)", 8), ("FL+BC+LFE", 3)].into_iter().enumerate() {
        let file = d.path().join(format!("{n}.wav"));
        let tones: Vec<String> = (0..channels).map(|c| format!("0.1*sin({}*t)", 2100 + c * 700)).collect();
        ffmpeg(&["-f", "lavfi", "-i", &format!("aevalsrc='{}':d=1:s=48000:c={layout_name}", tones.join("|")), "-c:a", "pcm_f32le"], &file);
        let named = !layout_name.contains('+');
        assert_eq!(layout(&file), format!("{channels},{}", if named { layout_name } else { "unknown" }));
        let r = job("cleanup", &d.path().join(format!("o{n}")), json!({"file": file, "bypass": true}));
        let output = path(&r["output"]);
        assert!(floats(&file) == floats(&output), "{layout_name}: not the same samples, but it says: {}", r["message"]);
        assert!(!named || layout(&file) == layout(&output), "each channel must stay with its speaker");
    }
    // The voice in the centre of a 3.0 recording, softer on the sides, cleaned for real.
    let x = &buzz(12, 150.);
    let sound: Vec<f64> = add(x, &fan(x.len(), 3), 20.).iter().flat_map(|s| [s * 0.5, s * 0.5, *s]).collect();
    let (raw, file) = (d.path().join("three.raw"), d.path().join("three.flac"));
    std::fs::write(&raw, sound.iter().flat_map(|s| (*s as f32).to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    ffmpeg(&["-f", "f32le", "-ar", "48000", "-channel_layout", "3.0", "-i", raw.to_str().unwrap()], &file);
    let r = job("cleanup", &d.path().join("three"), json!({"file": file}));
    let output = path(&r["output"]);
    // How much of the voice each channel holds.
    let shares = |f: &Path| -> Vec<f64> { let y = load(f); (0..3).map(|c| y.iter().skip(c).step_by(3).zip(x).map(|(a, b)| a * b).sum::<f64>() / x.iter().map(|b| b * b).sum::<f64>()).collect() };
    let (a, b) = (shares(&file), shares(&output));
    println!("3.0 cleaned: voice {a:.3?} to {b:.3?}, {}", r["verdict"]);
    assert!(asks(&r), "{r}");
    assert!(a.iter().zip(&b).all(|(a, b)| (20. * (b / a).log10()).abs() < 1.) && layout(&output) == "3,3.0");
}

/// A bass or organ note is music, not mains hum. Notes at exactly 60 or 100 Hz can only be told by how loud they are.
#[test]
fn held_notes_are_not_recommended_away() {
    let d = tempfile::tempdir().unwrap();
    let voice = voice("David");
    for hz in [49., 60., 98., 100., 103., 123.47, 349.23] {
        let x = held(20, hz);
        let (r, y) = clean(d.path(), &format!("note{hz}"), &x, json!({}));
        let lost = db(power(&x)) - db(power(&y));
        println!("held {hz} Hz: {lost:.1} dB lost, hum {}, says {}, {}", r["found"]["hum"]["hz"], r["verdict"], r["message"]);
        assert!(lost < 3. || r["recommend"] == "original", "{lost:.1} dB of the note is gone, and it says: {}", r["message"]);
        if hz == 60. || hz == 100. {
            continue;
        }
        assert!(r["found"]["hum"].is_null());
        // Quietly under a voice.
        let note: Vec<f64> = x.iter().map(|s| s * 0.5).collect();
        let (r, y) = clean(d.path(), &format!("under{hz}"), &voice.iter().zip(&note).map(|(a, b)| a * 0.8 + b).collect::<Vec<_>>(), json!({}));
        let kept = y.iter().zip(&note).map(|(a, b)| a * b).sum::<f64>() / note.iter().map(|a| a * a).sum::<f64>();
        println!("voice over {hz} Hz: {:.0}% of the note kept, tone {}, says {}, {}", kept * 100., r["found"]["steady_tone_hz"], r["verdict"], r["message"]);
        assert!(kept > 0.7 || r["recommend"] == "original");
    }
    // With real noise there too, cleanup runs and has to own up to the note.
    let both: Vec<f64> = voice.iter().zip(held(20, 98.)).zip(fan(20 * RATE, 6)).map(|((a, b), n)| a * 0.8 + b * 0.5 + n * 0.02).collect();
    let (r, _) = clean(d.path(), "both", &both, json!({}));
    println!("voice over 98 Hz and noise: noise stage {}, tone {}, says {}, {}", r["applied"]["noise"], r["found"]["steady_tone_hz"], r["verdict"], r["message"]);
    assert_eq!(r["recommend"], "original");
}

/// Sound at a number of decibels under the voice, measured where it plays.
fn under(voice: &[f64], sound: &[f64], down: f64) -> Vec<f64> {
    let on: Vec<f64> = sound.iter().copied().filter(|s| *s != 0.).collect();
    let gain = (spoken(voice) / power(&on) / 10f64.powf(down / 10.)).sqrt();
    sound.iter().map(|s| s * gain).collect()
}
/// Notes with harmonics that fall off, shaped over time.
fn notes(n: usize, pitches: &[f64], shape: impl Fn(f64) -> f64) -> Vec<f64> {
    (0..n).map(|i| {
        let t = i as f64 / RATE as f64;
        shape(t) * pitches.iter().flat_map(|f| (1..9).map(move |h| (2. * std::f64::consts::PI * f * h as f64 * t + f + h as f64).sin() / (h as f64).powf(1.2))).sum::<f64>()
    }).collect()
}

/// How much of one part of a sound cleanup took out, from 0 to 1.
fn share(before: &[f64], after: &[f64], part: &[f64]) -> f64 {
    before.iter().zip(after).zip(part).map(|((a, b), p)| (a - b) * p).sum::<f64>() / part.iter().map(|p| p * p).sum::<f64>()
}

/// Held notes, chords and drones under speech once lost most of their level, often with a recommendation to accept that.
#[test]
fn music_under_speech_is_left_in() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        let x = voice(name);
        let long: Vec<f64> = x.iter().chain(x).chain(x).copied().collect();
        let steady = |_: f64| 1.;
        let mut cases: Vec<(String, &[f64], Vec<f64>)> = Vec::new();
        for down in [12., 20., 30.] {
            cases.push((format!("98 Hz {down}"), x, under(x, &notes(x.len(), &[98.], steady), down)));
            cases.push((format!("220 Hz {down}"), x, under(x, &notes(x.len(), &[220.], steady), down)));
            cases.push((format!("chord {down}"), x, under(x, &notes(x.len(), &[146.8, 185., 220.], steady), down)));
        }
        cases.push(("flute".into(), x, under(x, &notes(x.len(), &[1174.7], steady), 20.)));
        cases.push(("swelling drone".into(), x, under(x, &notes(x.len(), &[73.4, 110.2], |t| 0.6 + 0.4 * (t * 0.9).sin()), 20.)));
        // Noise is learned 20 seconds at a time, so a note need not last the whole sound to be taken for it.
        cases.push(("note in the middle".into(), &long, under(&long, &notes(long.len(), &[130.8], |t| if (18. ..44.).contains(&t) { 1. } else { 0. }), 20.)));
        // At the pitch of the mains, but played: it swells, or it stops.
        cases.push(("swelling 60 Hz".into(), x, under(x, &notes(x.len(), &[60.], |t| 0.55 + 0.45 * (t * 0.7).sin()), 20.)));
        cases.push(("60 Hz in the middle".into(), &long, under(&long, &notes(long.len(), &[60.], |t| if (18. ..44.).contains(&t) { 1. } else { 0. }), 20.)));
        for (case, x, music) in cases {
            let both: Vec<f64> = x.iter().zip(&music).map(|(a, b)| a + b).collect();
            let (r, y) = clean(d.path(), &format!("{name}{case}"), &both, json!({}));
            let kept = 1. - share(&both, &y, &music);
            println!("{name} over {case}: {:.0}% kept, tone {}, {}, {}", kept * 100., r["found"]["steady_tone_hz"], r["recommend"], r["message"]);
            assert!(kept > 0.9 && r["recommend"] == "original" && r["found"]["may_be_music"] == true && r["verdict"] == "not cleaned" && r["found"]["steady_tone_hz"].is_number(), "{name} over {case}: {r}");
        }
        // Asked for by name, cleanup still runs, and still owns up.
        let music = under(x, &notes(x.len(), &[98.], steady), 20.);
        let (r, _) = clean(d.path(), &format!("{name}asked"), &x.iter().zip(&music).map(|(a, b)| a + b).collect::<Vec<_>>(), json!({"noise": 0.6}));
        assert!(r["applied"]["noise"] == 0.6 && r["verdict"] == "possible loss" && r["recommend"] == "original", "{r}");
    }
}

/// Music that starts, stops or changes chord over a fan looks like steady noise beforehand, so the result has to be judged too.
#[test]
fn music_taken_with_the_noise_is_not_recommended_away() {
    let d = tempfile::tempdir().unwrap();
    let chords = [[130.8, 164.8, 196.], [110., 146.8, 174.6], [98., 146.8, 246.9], [116.5, 174.6, 220.]];
    let mut harmed = 0;
    for name in ["David", "Zira"] {
        let x = voice(name);
        let room = add(x, &fan(x.len(), 41), 25.);
        let changing = |every: f64| {
            let parts: Vec<Vec<f64>> = chords.iter().enumerate().map(|(i, c)| notes(x.len(), c, |t| if (t / every) as usize % 4 == i { 1. } else { 0. })).collect();
            (0..x.len()).map(|i| parts.iter().map(|p| p[i]).sum()).collect::<Vec<f64>>()
        };
        let part = |from: f64, to: f64| notes(x.len(), &[146.8], move |t| if (from..to).contains(&t) { 1. } else { 0. });
        for (case, music) in [("chords every 3 s", changing(3.)), ("chords every 6 s", changing(6.)), ("a note for 8 s", part(6., 14.)), ("a note for 14 s", part(4., 18.))] {
            let music = under(x, &music, 22.);
            let both: Vec<f64> = room.iter().zip(&music).map(|(a, b)| a + b).collect();
            let (r, y) = clean(d.path(), &format!("{name}{case}"), &both, json!({}));
            let lost = share(&both, &y, &music);
            println!("{name} over {case}: {:.0}% lost, notes taken {}, {}, {}", lost * 100., r["measured"]["notes_taken"], r["recommend"], r["message"]);
            assert!(r["recommend"] == "original" && r["found"]["may_be_music"] == true && r["found"]["steady_tone_hz"].is_number(), "{name} over {case}: {r}");
            harmed += (lost > 0.05) as usize;
        }
        // The fan by itself is still cleaned.
        let (r, _) = clean(d.path(), &format!("{name}fan"), &room, json!({}));
        assert!(asks(&r) && r["found"]["may_be_music"] == false && r["measured"]["notes_taken"].as_f64().unwrap() < 1., "{name}: {r}");
    }
    assert!(harmed > 0, "none of this tested the check of the result");
}

/// Echo cleanup takes far more from held music than noise cleanup does, and it has its own check.
#[test]
fn music_in_a_live_room_is_not_recommended_away() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        let x = voice(name);
        let parts = [[130.8, 164.8, 196.], [110., 146.8, 174.6], [98., 146.8, 246.9]].iter().enumerate()
            .map(|(i, c)| notes(x.len(), c, |t| if (t / 4.) as usize % 3 == i { 1. } else { 0. })).collect::<Vec<_>>();
        let music = under(x, &(0..x.len()).map(|i| parts.iter().map(|p| p[i]).sum()).collect::<Vec<f64>>(), 20.);
        for seconds in [0.5, 0.9] {
            let both: Vec<f64> = x.iter().zip(&music).map(|(a, b)| a + b).collect();
            // Asked for by name, so that this checks the result and not what was found beforehand.
            let (r, y) = clean(d.path(), &format!("{name}{seconds}"), &room(&both, seconds, 3., 31).0, json!({"echo": 0.6, "noise": 0, "hum": 0}));
            let lost = share(&room(&both, seconds, 3., 31).0, &y, &room(&music, seconds, 3., 31).0);
            println!("{name} in a {seconds} s room: {:.0}% lost, notes taken {}, {}", lost * 100., r["measured"]["notes_taken"], r["message"]);
            assert!(lost > 0.05 && r["recommend"] == "original" && r["measured"]["notes_taken"].as_f64().unwrap() > 1., "{name} {seconds}: {r}");
        }
    }
}

/// One held note in a short clip, and a note close to a high multiple of the mains, once passed for a whine and for hum.
#[test]
fn a_note_in_a_short_clip_is_not_a_whine() {
    let d = tempfile::tempdir().unwrap();
    let mut harmed = 0;
    for name in ["David", "Zira"] {
        for (hz, seconds) in [(146.8, 4.5), (174.6, 4.5), (246.9, 6.), (659.3, 20.)] {
            let x = &voice(name)[..(seconds * RATE as f64) as usize];
            let music = under(x, &notes(x.len(), &[hz], |t| if (1. ..seconds - 0.7).contains(&t) && !(8. ..12.).contains(&t) { 1. } else { 0. }), 24.);
            let both: Vec<f64> = add(x, &fan(x.len(), 12), 24.).iter().zip(&music).map(|(a, b)| a + b).collect();
            let (r, y) = clean(d.path(), &format!("{name}{hz}"), &both, json!({}));
            let lost = share(&both, &y, &music);
            println!("{name} over {hz} Hz for {seconds} s: {:.0}% lost, notes taken {}, {}", lost * 100., r["measured"]["notes_taken"], r["message"]);
            assert_eq!(r["recommend"], "original", "{name} {hz}: {r}");
            harmed += (lost > 0.05) as usize;
        }
    }
    assert!(harmed > 0, "none of this tested the check of the result");
}

/// Hum often runs in one channel alone, or in both but upside down in one of them.
#[test]
fn hum_in_one_channel_is_removed_there_and_only_there() {
    let d = tempfile::tempdir().unwrap();
    for (name, base) in [("David", 50.02), ("Zira", 59.96)] {
        let x = voice(name);
        let hum: Vec<f64> = (0..x.len()).map(|i| [(1, 1.), (2, 0.3), (3, 0.5), (5, 0.2)].iter().map(|(n, a)| a * (2. * std::f64::consts::PI * base * *n as f64 * i as f64 / RATE as f64).sin()).sum()).collect();
        let (hiss, other) = (fan(x.len(), 5), fan(x.len(), 6));
        for (case, down, left, right) in [("left", 16., 1., 0.), ("right", 24., 0., 1.), ("upside down", 20., 1., -1.)] {
            let hum = under(x, &hum, down);
            let both: Vec<f64> = (0..x.len()).flat_map(|i| [x[i] + hum[i] * left + hiss[i] * 3e-4, x[i] + hum[i] * right + other[i] * 3e-4]).collect();
            let file = d.path().join(format!("{name}{case}.wav"));
            save(&file, &both, 2);
            let r = job("cleanup", &d.path().join(format!("{name}{case}")), json!({"file": file}));
            assert!(r["error"].is_null(), "{r}");
            // With the noise stage off, only the hum may go.
            let only = job("cleanup", &d.path().join(format!("{name}{case}only")), json!({"file": file, "noise": 0, "echo": 0}));
            let sides = [0, 1].map(|e| (ear(&file, e), ear(&path(&only["output"]), e)));
            println!("{name} {case}: {}, {}", r["found"]["hum"], r["message"]);
            assert!(asks(&r) && r["found"]["may_be_music"] == false, "{name} {case}: {r}");
            for ((before, after), has) in sides.iter().zip([left, right]) {
                if has == 0. {
                    let most = before.iter().zip(after).fold(0., |m: f64, (a, b)| m.max((a - b).abs()));
                    assert!(most < 1e-5, "{name} {case}: the channel without hum changed by {most}");
                } else {
                    let kept = 1. - share(before, after, &hum.iter().map(|h| h * has).collect::<Vec<_>>());
                    assert!(kept.abs() < 0.35, "{name} {case}: {kept:.2} of the hum is left");
                }
            }
        }
    }
}

/// Hum half buried in a fan seems to come and go, as a bass line does. The two cannot always be told apart, so some of it is left in and the result says what a person can do.
#[test]
fn faint_hum_under_a_fan_is_hum_or_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut left = 0;
    for (name, base) in [("David", 60.02), ("Zira", 60.02), ("David", 50.04), ("Zira", 50.04)] {
        let x = voice(name);
        for down in [28., 30., 31.] {
            for seed in [1, 3, 4] {
                let hum: Vec<f64> = (0..x.len()).map(|i| [(1, 1.), (3, 0.5), (5, 0.3)].iter().map(|(n, a)| a * (2. * std::f64::consts::PI * base * *n as f64 * i as f64 / RATE as f64 + seed as f64).sin()).sum()).collect();
                let both: Vec<f64> = add(x, &fan(x.len(), seed), 26.).iter().zip(under(x, &hum, down)).map(|(a, b)| a + b).collect();
                let (r, _) = clean(d.path(), &format!("{name}{base}{down}{seed}"), &both, json!({}));
                println!("{name} {base} Hz {down} dB down: {}, {}", r["found"]["hum"], r["message"]);
                assert!(asks(&r) || r["verdict"] == "not cleaned" && r["next_step"]["message"] == NEXT, "{name} {base} {down}: {r}");
                left += (r["verdict"] == "not cleaned") as usize;
            }
        }
    }
    println!("{left} of 36 left alone");
    assert!(left <= 12);
}

/// The other mistake: hum that is clearly hum must not be taken for music, with or without noise, or with only its even lines.
#[test]
fn plain_hum_under_speech_is_still_removed() {
    let d = tempfile::tempdir().unwrap();
    let odd: &[(u32, f64)] = &[(1, 1.), (2, 0.5), (3, 0.6), (5, 0.3), (7, 0.2)];
    let even: &[(u32, f64)] = &[(2, 1.), (4, 0.5), (6, 0.3), (8, 0.15)];
    for (name, base) in [("David", 59.97), ("Zira", 50.04)] {
        let x = voice(name);
        for (case, lines, down, noise) in [("loud", odd, 15., None), ("soft", odd, 30., None), ("with noise", odd, 20., Some(22.)), ("even lines", even, 20., None)] {
            let hum: Vec<f64> = (0..x.len()).map(|i| lines.iter().map(|(n, a)| a * (2. * std::f64::consts::PI * base * *n as f64 * i as f64 / RATE as f64 + *n as f64).sin()).sum()).collect();
            let hum = under(x, &hum, down);
            let room = noise.map_or(x.to_vec(), |ratio| add(x, &fan(x.len(), 8), ratio));
            let both: Vec<f64> = room.iter().zip(&hum).map(|(a, b)| a + b).collect();
            let (r, y) = clean(d.path(), &format!("{name}{case}"), &both, json!({}));
            let kept = 1. - share(&both, &y, &hum);
            println!("{name} over {case} hum: {:.0}% left, {}, {}", kept * 100., r["found"]["hum"], r["message"]);
            assert!(kept.abs() < 0.15 && asks(&r) && r["found"]["may_be_music"] == false, "{name} {case}: {r}");
            // Silence edited in is not hum that stops, even where a few samples of sound share a block with it.
            let mut cut = both;
            [3 * RATE + 1, 12 * RATE + 5, 21 * RATE + 30].iter().for_each(|at| cut[*at..at + RATE].fill(0.));
            let (r, _) = clean(d.path(), &format!("{name}{case}cut"), &cut, json!({}));
            println!("    with silent gaps: {}, {}", r["found"]["hum"], r["message"]);
            assert!(asks(&r) && r["found"]["may_be_music"] == false, "{name} {case}: {r}");
        }
    }
}

/// Fans and fridges whine a little. That is noise, not a held note, and must not spoil a good result.
#[test]
fn a_whining_fan_is_still_noise() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("David");
    for (ratio, under, hz) in [(20., 10., 87.), (10., 10., 87.), (20., 5., 87.), (20., 10., 700.), (10., 10., 700.), (20., 15., 700.)] {
        let noise = fan(x.len(), 6);
        let whine = (power(&noise) * 2. / 10f64.powf(under / 10.)).sqrt();
        let noise: Vec<f64> = noise.iter().enumerate().map(|(i, n)| n + whine * (2. * std::f64::consts::PI * hz * i as f64 / RATE as f64).sin()).collect();
        let (r, _) = clean(d.path(), &format!("whine{ratio}{under}{hz}"), &add(x, &noise, ratio), json!({}));
        println!("fan at {ratio} dB, {hz} Hz whine {under} dB under it: tone {}, says {}, {}", r["found"]["steady_tone_hz"], r["verdict"], r["message"]);
        assert!(asks(&r), "{r}");
    }
}

/// Known limit: a soft held note at exactly 60 Hz under a voice cannot be told from mains hum, so it is taken out and only the comparison shows it.
#[test]
#[ignore = "a limit, not a goal"]
fn a_soft_sixty_hertz_note_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let x: Vec<f64> = voice("David").iter().zip(held(20, 60.)).map(|(a, b)| a * 0.8 + b * 0.5).collect();
    let (r, _) = clean(d.path(), "sixty", &x, json!({}));
    assert_eq!(r["recommend"], "original", "{}", r["message"]);
}

#[test]
fn missing_sound_in_a_damaged_file_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let wav = d.path().join("v.wav");
    save(&wav, &add(&buzz(20, 150.), &fan(20 * RATE, 3), 20.), 1);
    let make = |name: &str, args: &[&str]| { let f = d.path().join(name); ffmpeg(&[&["-i", wav.to_str().unwrap()], args].concat(), &f); f };
    let mkv = make("v.mkv", &["-c:a", "aac"]);
    let flac = make("v.flac", &[]);
    let bytes = std::fs::read(&mkv).unwrap();
    let cut = d.path().join("cut.mkv");
    std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
    let scramble = |from: &Path, name: &str| {
        let (mut bytes, mut r, f) = (std::fs::read(from).unwrap(), Random(5), d.path().join(name));
        let n = bytes.len();
        bytes[n * 2 / 5..n * 3 / 5].iter_mut().for_each(|b| *b = (r.flat() * 127.) as u8);
        std::fs::write(&f, bytes).unwrap();
        f
    };
    let broken = [cut.clone(), scramble(&mkv, "bad.mkv"), scramble(&flac, "bad.flac")];
    // Whole files of many kinds, some with no length of their own or a picture that outlasts the sound.
    let fine = [wav.clone(), mkv, flac, make("v.mp3", &[]), make("plain.mp3", &["-write_xing", "0", "-q:a", "5"]), make("v.aac", &[]), make("v.opus", &[]), make("v.m4a", &[]),
        make("film.mp4", &["-f", "lavfi", "-i", "testsrc2=s=64x64:r=10:d=30"]), make("film.mkv", &["-f", "lavfi", "-i", "testsrc2=s=64x64:r=10:d=30"])];
    for (n, (file, bad)) in broken.iter().map(|f| (f, true)).chain(fine.iter().map(|f| (f, false))).enumerate() {
        for bypass in [false, true] {
            let r = job("cleanup", &d.path().join(format!("o{n}{bypass}")), json!({"file": file, "bypass": bypass}));
            println!("{} bypass {bypass}: {} s, {}", file.file_name().unwrap().to_string_lossy(), r["duration"], r["warnings"]);
            assert!(r["error"].is_null(), "{r}");
            assert_eq!(!r["warnings"].as_array().unwrap().is_empty(), bad, "{r}");
            assert!(!bad || !r["message"].as_str().unwrap().contains("same sound"), "{}", r["message"]);
            assert!(bad || !bypass || r["message"].as_str().unwrap().contains("same sound"), "{}", r["message"]);
        }
    }
    let r = job("mix", &d.path().join("mix"), json!({"tracks": [{"file": cut, "role": "voice"}], "preview": false}));
    assert!(r["warnings"].to_string().contains("cut: This file says it lasts"), "{r}");
    let r = job("mix", &d.path().join("again"), json!({"settings": r["settings"], "preview": false}));
    assert!(r["warnings"].to_string().contains("cut: This file says it lasts"), "{r}");
}

/// A job folder left by a stopped run may hold files. The disk is not full, and nothing is replaced.
#[test]
fn files_already_in_the_folder_survive() {
    let d = tempfile::tempdir().unwrap();
    let voice = d.path().join("voice.wav");
    save(&voice, &buzz(3, 150.), 1);
    for (n, name) in ["cleaned.wav", "cleaned.wav.part", "removed.wav", "comparison-original.wav", "comparison-cleaned.wav", "comparison-taken-out.wav"].into_iter().enumerate() {
        let out = d.path().join(format!("job{n}"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join(name), "left over").unwrap();
        let r = job("cleanup", &out, json!({"file": voice, "bypass": n < 2, "removed": true}));
        let error = r["error"].as_str().unwrap();
        assert!(!error.contains("disk space") && error.contains(name), "{r}");
        assert_eq!(std::fs::read_to_string(out.join(name)).unwrap(), "left over");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
    }
}

#[test]
fn a_stopped_job_leaves_nothing_that_looks_finished() {
    let d = tempfile::tempdir().unwrap();
    let voice = d.path().join("voice.wav");
    save(&voice, &buzz(150, 150.), 1);
    let left = stopped("cleanup", &d.path().join("job"), json!({"file": voice, "bypass": true}), "cleaned.wav.part", 1 << 20);
    println!("a stopped cleanup leaves {left:?}");
    assert_eq!(left, ["cleaned.wav.part"]);
}

/// Dry speech at other speeds and pitches holds no background at all.
#[test]
fn dry_speech_is_not_said_to_have_a_background() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        for (case, filter) in [("fast", "atempo=1.7"), ("slow", "atempo=0.7"), ("high", "asetrate=57600,aresample=48000"), ("low", "asetrate=38400,aresample=48000")] {
            let (plain, file) = (d.path().join(format!("{name}{case}p.wav")), d.path().join(format!("{name}{case}.wav")));
            save(&plain, voice(name), 1);
            ffmpeg(&["-i", plain.to_str().unwrap(), "-af", filter, "-c:a", "pcm_f32le"], &file);
            let r = job("cleanup", &d.path().join(format!("{name}{case}")), json!({"file": file}));
            println!("dry {name} {case}: {}, noise read as {}, spread {}", r["verdict"], r["found"]["noise_db"], r["found"]["noise_spread_db"]);
            assert_eq!((r["verdict"].as_str().unwrap(), &r["warnings"]), ("nothing found", &json!([])));
        }
    }
    // The fast voice itself, spoken at that speed, which once read as a restless background.
    let (r, _) = clean(d.path(), "spoken", &speak_at("Zira", "script.txt", 6), json!({}));
    println!("dry Zira spoken fast: {}, noise read as {}, spread {}", r["verdict"], r["found"]["noise_db"], r["found"]["noise_spread_db"]);
    assert_eq!((r["verdict"].as_str().unwrap(), &r["warnings"]), ("nothing found", &json!([])));
}

#[test]
fn noise_in_only_part_of_a_sound_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("David");
    let (half, n) = (x.len() / 2, x.len());
    let whole = add(x, &fan(n, 12), 17.);
    for (case, noisy) in [("first", 0..half), ("second", half..n)] {
        let y: Vec<f64> = (0..n).map(|i| if noisy.contains(&i) { whole[i] } else { x[i] }).collect();
        let (r, _) = clean(d.path(), case, &y, json!({}));
        println!("noise in the {case} half, split at {:.1} s: {}, {}", half as f64 / RATE as f64, r["verdict"], r["warnings"]);
        assert!(r["verdict"] == "not cleaned" && r["warnings"][0].as_str().unwrap().contains("the quietest moments are louder"));
        // Doing what the message says works, with a pause from the part that the warning names.
        let (a, b) = *pauses(x, 0.4).iter().find(|p| p.0 > RATE && noisy.contains(&p.0) && noisy.contains(&p.1)).unwrap();
        let mark = json!({"start": a as f64 / RATE as f64 + 0.1, "end": b as f64 / RATE as f64});
        let (r, z) = clean(d.path(), &format!("{case}marked"), &y, json!({"noise": 0.6, "room_tone": mark}));
        println!("    with a pause marked: pauses {:.1} dB quieter, {}", quiet(x, &y) - quiet(x, &z), r["message"]);
        assert!(r["comparison"].is_object() && quiet(x, &y) - quiet(x, &z) > 8., "{r}");
    }
}

/// A short passage of music in a longer sound has to be in the comparison, and its files have to be true.
#[test]
fn the_comparison_holds_what_was_taken() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        let x: Vec<f64> = voice(name).iter().chain(voice(name)).copied().collect();
        let (from, to) = (31., 36.);
        let note = under(&x, &notes(x.len(), &[293.7, 370.], |t| if (from..to).contains(&t) { 1. } else { 0. }), 20.);
        let sound: Vec<f64> = add(&x, &fan(x.len(), 21), 26.).iter().zip(&note).map(|(a, b)| a + b).collect();
        for channels in [1, 2] {
            // The second channel is the first turned over, which a sum of the two would hide.
            let both: Vec<f64> = if channels == 1 { sound.clone() } else { sound.iter().flat_map(|s| [*s, -s]).collect() };
            let file = d.path().join(format!("{name}{channels}.wav"));
            save(&file, &both, channels);
            let r = job("cleanup", &d.path().join(format!("{name}{channels}")), json!({"file": file, "noise": 0.6}));
            let c = &r["comparison"];
            println!("{name}, {channels} channels: {c}");
            let files = ["original", "cleaned", "taken_out"].map(|k| path(&c["files"][k]));
            let cleaned = load(&path(&r["output"]));
            let taken: Vec<f64> = both.iter().zip(&cleaned).map(|(a, b)| a - b).collect();
            let places = c["places"].as_array().unwrap();
            assert_eq!(places.len(), 3);
            let shared = |p: &serde_json::Value| p["end"].as_f64().unwrap().min(to) - p["start"].as_f64().unwrap().max(from);
            assert!(places.iter().any(|p| p["kind"] == "tone" && shared(p) > 2.) && places.iter().all(|p| p["reason"].as_str().unwrap().contains("Listen for anything")), "{name}: {c}");
            for ((file, whole), key) in files.iter().zip([&both, &cleaned, &taken]).zip(["original", "cleaned", "taken_out"]) {
                let (clip, gain) = (load(file), 10f64.powf(c["gain_db"][key].as_f64().unwrap() / 20.));
                assert!((clip.len() as f64 / (channels * RATE) as f64 - c["seconds"].as_f64().unwrap()).abs() < 0.001 && clip.len() <= 10 * channels * RATE);
                for p in places {
                    let at = |k: &str| (p[k].as_f64().unwrap() * RATE as f64).round() as usize * channels;
                    // Past the short fades, the clip is the sound itself at another level.
                    let (skip, length) = (RATE / 100 * channels, at("end") - at("start"));
                    let off = (skip..length - skip).map(|i| (clip[at("at") + i] - whole[at("start") + i] * gain).abs()).fold(0., f64::max);
                    assert!(off < 1e-3, "{key} is {off} away from the sound at {}", p["start"]);
                }
                let ((loud, peak), first) = (meter(file), meter(&files[0]).0);
                println!("  {key}: {loud} LUFS, peak {peak}");
                assert!((loud - first).abs() <= 0.3 && peak < 0., "{key}: {loud} and {first} LUFS, peak {peak}");
            }
        }
    }
}

/// A steady tone, noise that swells and clicks are each left alone for another reason. The one step a person is given has to act on all three.
#[test]
fn the_next_step_does_something() {
    let d = tempfile::tempdir().unwrap();
    let said = voice("Zira");
    // Two seconds without speech, so that a person has something to mark.
    let cut = pauses(said, 0.4)[1].0 + 4800;
    let x = [&said[..cut], &vec![0.; RATE * 2], &said[cut..]].concat();
    let (n, mut r) = (x.len(), Random(17));
    let t = |i: usize| i as f64 / RATE as f64;
    let tone: Vec<f64> = (0..n).map(|i| (2. * std::f64::consts::PI * 410. * t(i)).sin()).collect();
    let swell: Vec<f64> = fan(n, 15).iter().enumerate().map(|(i, v)| v * (1. + 0.9 * (t(i) * 4.4).sin())).collect();
    let clicks: Vec<f64> = (0..n).map(|i| r.flat() * (-(t(i) % 0.24) * 220.).exp()).collect();
    for (case, sound, verdict, least) in [("tone", tone, "not cleaned", 12.), ("swell", swell, "not cleaned", 8.), ("clicks", clicks, "nothing found", 1.)] {
        let both: Vec<f64> = x.iter().zip(under(&x, &sound, 14.)).map(|(a, b)| a + b).collect();
        let (r, _) = clean(d.path(), case, &both, json!({}));
        assert_eq!(r["verdict"], verdict, "{r}");
        let part = cut + RATE / 5..cut + RATE * 9 / 5;
        let (r, y) = clean(d.path(), &format!("{case} marked"), &both, json!({"noise": 0.6, "room_tone": {"start": t(part.start), "end": t(part.end)}}));
        let fell = db(power(&both[part.clone()])) - db(power(&y[part]));
        println!("{case}: the marked part is {fell:.1} dB quieter, {}", r["message"]);
        assert!(r["comparison"].is_object() && fell > least, "{r}");
    }
}

/// Speech with a part of about two seconds, past the middle, in which nobody speaks. Returns the sound and the inside of that part.
fn with_a_hole(name: &str) -> (Vec<f64>, std::ops::Range<usize>) {
    let said = voice(name);
    let cut = pauses(said, 0.4).iter().find(|p| p.0 > said.len() / 2).unwrap().0 + 4800;
    ([&said[..cut], &vec![0.; RATE * 2], &said[cut..]].concat(), cut + RATE / 5..cut + RATE * 9 / 5)
}
fn mark(part: &std::ops::Range<usize>) -> serde_json::Value {
    json!({"start": part.start as f64 / RATE as f64, "end": part.end as f64 / RATE as f64})
}

/// Hum that may be a note is left in. Noise cleanup had then learned the marked part without it, so the step a person is given did nothing to that hum.
#[test]
fn marked_hum_goes_when_it_was_left_in() {
    let d = tempfile::tempdir().unwrap();
    let lines = [(1, 1.), (2, 0.6), (3, 0.45), (5, 0.25)];
    let whine = |t: f64| (2. * std::f64::consts::PI * 1240. * t).sin();
    for (name, base) in [("David", 60.), ("Zira", 50.)] {
        let (x, part) = with_a_hole(name);
        let from = x.len() as f64 / RATE as f64 * 0.4;
        let hum = |shape: &dyn Fn(f64) -> f64| -> Vec<f64> { (0..x.len()).map(|i| {
            let t = i as f64 / RATE as f64;
            shape(t) * lines.iter().map(|(n, a)| a * (2. * std::f64::consts::PI * base * *n as f64 * t + *n as f64).sin()).sum::<f64>()
        }).collect() };
        for (case, sound, down, other) in [("starts late", hum(&|t| if t > from { 1. } else { 0. }), 20., 0.), ("as loud as the voice", hum(&|_| 1.), 0., 0.), ("beside a whine", hum(&|_| 1.), 20., 0.004)] {
            let both: Vec<f64> = x.iter().zip(under(&x, &sound, down)).enumerate().map(|(i, (a, b))| a + b + other * whine(i as f64 / RATE as f64)).collect();
            let (r, _) = clean(d.path(), &format!("{name} {case}"), &both, json!({}));
            assert!(r["verdict"] == "not cleaned" && r["found"]["hum"].is_object(), "this has to be hum that was left in: {r}");
            // The step, made of the settings it says it needs.
            let have = json!({"room_tone": mark(&part), "noise": 0.6});
            let step: serde_json::Map<_, _> = r["next_step"]["needs"].as_array().unwrap().iter().map(|k| (k.as_str().unwrap().to_string(), have[k.as_str().unwrap()].clone())).collect();
            let (r, y) = clean(d.path(), &format!("{name} {case} marked"), &both, step.into());
            let fell: Vec<f64> = lines.iter().map(|(n, _)| db(tone(&both[part.clone()], base * *n as f64)) - db(tone(&y[part.clone()], base * *n as f64))).collect();
            println!("{name}, {base} Hz hum, {case}: the lines fell {fell:.1?} dB, segmental SNR {:.1} to {:.1}, {}", segmental(&x, &both), segmental(&x, &y), r["message"]);
            assert!(fell.iter().all(|f| *f > 15.) && segmental(&x, &y) > segmental(&x, &both) + 1., "{r}");
            // Marking the hum does what asking for hum cleanup by name does.
            let named = clean(d.path(), &format!("{name} {case} named"), &both, json!({"room_tone": mark(&part), "noise": 0.6, "hum": 0.6})).1;
            assert!(y == named, "{name} {case}");
            if case == "starts late" {
                // A part without it says nothing about the hum, which may still be a note.
                let early = pauses(&x, 0.3).into_iter().find(|p| p.0 > RATE && (p.1 + 2 * RATE) as f64 / (RATE as f64) < from).unwrap();
                let (r, y) = clean(d.path(), &format!("{name} early"), &both, json!({"room_tone": mark(&(early.0 + 1200..early.1 - 1200)), "noise": 0.6}));
                let kept = db(tone(&both[part.clone()], base)) - db(tone(&y[part.clone()], base));
                println!("{name}, marked before the hum starts: it fell {kept:.2} dB");
                assert!(kept.abs() < 1. && r["applied"]["hum"] == 0.0, "{r}");
            }
        }
    }
}

/// The marked part was held against every frequency at its own quietest, added up. No moment of a sound is that quiet, so most music was "much louder".
#[test]
fn a_marked_part_is_held_against_a_real_moment() {
    let d = tempfile::tempdir().unwrap();
    let chords = [[130.8, 164.8, 196.], [110., 146.8, 174.6], [98., 146.8, 246.9], [116.5, 174.6, 220.]];
    for name in ["David", "Zira"] {
        let (x, part) = with_a_hole(name);
        let (n, end) = (x.len(), x.len() as f64 / RATE as f64);
        let struck: Vec<Vec<f64>> = chords.iter().enumerate().map(|(i, c)| notes(n, c, |t| if (t / 1.5) as usize % 4 == i { (-(t % 0.5) * 2.).exp() * ((t % 0.5) * 200.).min(1.) } else { 0. })).collect();
        let music: Vec<f64> = (0..n).map(|i| struck.iter().map(|p| p[i]).sum()).collect();
        let organ: Vec<f64> = chords.iter().enumerate().map(|(i, c)| notes(n, c, |t| if (t / 1.5) as usize % 4 == i { 1. } else { 0. })).fold(vec![0.; n], |sum, one| sum.iter().zip(one).map(|(a, b)| a + b).collect());
        // A steady hum, which is filtered out here, and a fan under it that only runs for the second half.
        let hum: Vec<f64> = (0..n).map(|i| (1..6).map(|h| (2. * std::f64::consts::PI * 60. * (h * i) as f64 / RATE as f64 + h as f64).sin() / h as f64).sum()).collect();
        let late: Vec<f64> = fan(n, 14).iter().enumerate().map(|(i, v)| if i as f64 / RATE as f64 > end * 0.4 { *v } else { 0. }).collect();
        let mains: Vec<f64> = under(&x, &hum, 14.).iter().zip(under(&x, &late, 24.)).map(|(a, b)| a + b).collect();
        for (case, back) in [("struck chords", under(&x, &music, 14.)), ("an organ", under(&x, &organ, 18.)), ("hum and a late fan", mains)] {
            let both: Vec<f64> = x.iter().zip(back).map(|(a, b)| a + b).collect();
            let steps: Vec<f64> = both.chunks_exact(480).map(power).collect();
            let quietest = steps.windows(20).map(|w| w.iter().sum::<f64>() / 20.).fold(f64::MAX, f64::min);
            // Where a sentence was spoken, for the other half of the test.
            let talk = part.end + RATE..part.end + RATE * 5 / 2;
            for (what, marked, warned) in [("a pause", part.clone(), false), ("speech", talk, true)] {
                let over = db(power(&both[marked.clone()])) - db(quietest);
                let (r, _) = clean(d.path(), &format!("{name} {case} {what}"), &both, json!({"noise": 0.6, "room_tone": mark(&marked)}));
                println!("{name} over {case}, {what} marked: {over:.1} dB over the quietest fifth of a second, {}", r["warnings"]);
                assert!(if warned { over > 10. } else { over < 5. }, "{over}");
                assert_eq!(r["warnings"].to_string().contains("much louder than the quietest"), warned, "{r}");
            }
        }
    }
}

/// The meter hears nothing under -70 LUFS, so what went from a quiet recording was "too quiet to measure" or a few decibels off.
#[test]
fn a_quiet_recording_gets_a_true_number() {
    let d = tempfile::tempdir().unwrap();
    for (name, ratio) in [("David", 20.), ("Zira", 28.)] {
        let x = voice(name);
        let noisy = add(x, &fan(x.len(), 12), ratio);
        let mut told = Vec::new();
        for level in [-20., -40., -50.] {
            let gain = 10f64.powf((level - db(spoken(x))) / 20.);
            let sound: Vec<f64> = noisy.iter().map(|s| s * gain).collect();
            let (r, y) = clean(d.path(), &format!("{name}{level}"), &sound, json!({"noise": 0.6}));
            let c = &r["comparison"];
            // The same places taken again from the two files, and turned up into the range of FFmpeg's meter.
            let gone: Vec<f64> = sound.iter().zip(&y).map(|(a, b)| a - b).collect();
            let read = |s: &[f64], up: f64| {
                let clip: Vec<f64> = c["places"].as_array().unwrap().iter().flat_map(|p| {
                    let at = |k: &str| (p[k].as_f64().unwrap() * RATE as f64).round() as usize;
                    s[at("start")..at("end")].iter().map(|v| v * 10f64.powf(up / 20.)).chain(vec![0.; RATE * 3 / 10]).collect::<Vec<_>>()
                }).collect();
                let file = d.path().join("clip.wav");
                save(&file, &clip, 1);
                meter(&file).0 - up
            };
            let truth = read(&sound, -20. - level) - read(&gone, 20. - level);
            let message = r["message"].as_str().unwrap();
            println!("{name} at {level} dB, noise {ratio} dB under: {truth:.1} dB quieter by FFmpeg's meter, {message}");
            let said: f64 = message.split_once(" dB quieter").unwrap_or_else(|| panic!("no number: {message}")).0.rsplit(' ').next().unwrap().parse().unwrap();
            assert!((said - truth).abs() <= 1., "says {said}, is {truth:.1}");
            told.push(said);
        }
        assert!(told.iter().all(|t| (t - told[0]).abs() <= 1.), "{told:?}");
    }
}

/// 14.0 less 13.8 falls a hair short of 0.2 seconds in a computer, and was refused as shorter.
#[test]
fn a_marked_part_of_exactly_a_fifth_of_a_second_is_taken() {
    let d = tempfile::tempdir().unwrap();
    let noise: Vec<f64> = fan(RATE * 15, 4).iter().map(|s| s * 0.05).collect();
    for (start, end) in [(13.8, 14.), (1.1, 1.3), (0., 0.2)] {
        let (r, _) = clean(d.path(), &format!("{start}"), &noise, json!({"noise": 0.6, "room_tone": {"start": start, "end": end}}));
        println!("{start} to {end}, which is {} seconds: {}", end - start, r["verdict"]);
        assert!(r["applied"]["noise"] == 0.6 && r["comparison"].is_object(), "{r}");
    }
}

/// When nothing could be measured, and when nearly everything went, the clips get the same gain. The message has to keep the two apart.
#[test]
fn nearly_everything_is_not_called_too_quiet() {
    let d = tempfile::tempdir().unwrap();
    let x = &voice("Zira")[..RATE * 8];
    let hum: Vec<f64> = x.iter().enumerate().map(|(i, s)| s * 0.003 + 0.3 * (2. * std::f64::consts::PI * 60. * i as f64 / RATE as f64).sin()).collect();
    let (r, y) = clean(d.path(), "hum", &hum, json!({"hum": 1, "noise": 0, "echo": 0}));
    println!("hum alone: {:.1} dB went, {}, {}", db(power(&hum)) - db(power(&y)), r["comparison"]["gain_db"], r["message"]);
    assert!(db(power(&hum)) - db(power(&y)) > 20. && !r["message"].as_str().unwrap().contains("too quiet"), "{r}");
    // Silence marked as room tone leaves noise cleanup nothing to take.
    let mut gap = x.to_vec();
    gap[RATE..RATE * 2].fill(0.);
    let (r, _) = clean(d.path(), "silence", &gap, json!({"noise": 0.6, "room_tone": {"start": 1.2, "end": 1.8}}));
    println!("silence marked: {}, {}", r["comparison"]["gain_db"], r["message"]);
    assert!(r["message"].as_str().unwrap().contains("too quiet to measure"), "{r}");
    // With the hum out, next to nothing may be left. That does not make the sound itself silent.
    let mut hiss = Random(23);
    let mains: Vec<f64> = (0..RATE * 8).map(|i| hiss.flat() * 1e-4 + (1..9).map(|n| 0.2 / n as f64 * (2. * std::f64::consts::PI * 60. * (n * i) as f64 / RATE as f64 + n as f64).sin()).sum::<f64>()).collect();
    let file = d.path().join("mains.wav");
    save(&file, &mains, 1);
    let r = job("cleanup", &d.path().join("mains"), json!({"file": file, "hum": 1}));
    println!("hum at {:.0} dB and hardly anything else: {}", db(power(&mains)), r["error"]);
    assert_eq!(r["error"], "Apart from any hum, this sound is silent or too quiet to clean. Nothing was changed.");
}

/// Up to ten seconds is played whole, and there is nothing to compare when nothing changed.
#[test]
fn a_short_sound_is_compared_whole() {
    let d = tempfile::tempdir().unwrap();
    let x = &voice("Zira")[..7 * RATE];
    let (r, _) = clean(d.path(), "short", &add(x, &fan(x.len(), 3), 20.), json!({"noise": 0.6}));
    let place = &r["comparison"]["places"][0];
    assert!(r["comparison"]["places"].as_array().unwrap().len() == 1 && place["kind"] == "whole" && place["start"] == 0.0 && place["end"] == 7.0, "{r}");
    let (r, _) = clean(d.path(), "dry", voice("Zira"), json!({}));
    assert!(r["comparison"].is_null() && std::fs::read_dir(d.path().join("dry")).unwrap().all(|f| !f.unwrap().file_name().to_string_lossy().starts_with("comparison")), "{r}");
}

/// A bass line or a kick near the pitch of the mains comes and goes. It was once taken out as hum.
/// One limit stays: a machine bass that repeats every half second in step with the mains is still taken.
#[test]
fn a_pulsing_bass_is_not_taken_as_hum() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        let x = voice(name);
        for hz in [50., 60.] {
            for (case, falls, harmonics) in [("bass", 4., 3), ("kick", 7., 1)] {
                // Each note starts at its own point in the wave, as a played one does.
                let played: Vec<f64> = (0..x.len()).map(|i| {
                    let (n, u) = ((i / 28800) as f64, (i % 28800) as f64 / RATE as f64);
                    let swing = |h: i32| (2. * std::f64::consts::PI * hz * h as f64 * u + n * n * h as f64).sin() * 0.4f64.powi(h - 1);
                    if u < 0.45 { (1..=harmonics).map(swing).sum::<f64>() * (-u * falls).exp() * (u / 0.005).min(1.) } else { 0. }
                }).collect();
                let line = under(x, &played, 20.);
                for sides in ["mono", "left"] {
                    let noisy = add(x, &fan(x.len(), 33), 26.);
                    let left: Vec<f64> = noisy.iter().zip(&line).map(|(a, b)| a + b).collect();
                    let file = d.path().join(format!("{name}{hz}{case}{sides}.wav"));
                    if sides == "mono" { save(&file, &left, 1) } else { save(&file, &left.iter().zip(&noisy).flat_map(|(a, b)| [*a, *b]).collect::<Vec<_>>(), 2) }
                    let r = job("cleanup", &file.with_extension("job"), json!({"file": file}));
                    println!("{name}, {case} at {hz} Hz, {sides}: hum cleanup {}, {}", r["applied"]["hum"], r["verdict"]);
                    assert!(r["applied"]["hum"] == 0.0, "{r}");
                }
            }
        }
    }
}

/// Music under speech was once reported as damage to the voice, as steady noise to clean, or as something only the voice could lose.
#[test]
fn music_is_never_reported_as_something_else() {
    let d = tempfile::tempdir().unwrap();
    let (x, n) = (voice("Zira"), voice("Zira").len());
    // Struck notes that ring on, as bells do.
    let bells: Vec<f64> = [(784., 0), (988., 1), (1175., 2), (880., 3)].iter().map(|(hz, turn)| notes(n, &[*hz], move |t| {
        let u = t % 2.8 - *turn as f64 * 0.7;
        if u > 0. { (-u * 2.).exp() * (u * 200.).min(1.) } else { 0. }
    })).fold(vec![0.; n], |sum, one| sum.iter().zip(one).map(|(a, b)| a + b).collect());
    let pad = notes(n, &[196., 246.9, 293.7], |t| 0.6 + 0.4 * (t * 1.2).sin().abs());
    let mix = |music: &[f64]| x.iter().zip(music).map(|(a, b)| a + b).collect::<Vec<f64>>();
    let half = |s: &[f64]| -> Vec<f64> { s.iter().enumerate().map(|(i, v)| if i < n / 2 { *v } else { 0. }).collect() };
    let wet = room(&mix(&under(x, &bells, 12.)), 0.7, 3., 5).0;
    let mut told = 0;
    for (case, sound, config) in [("room", wet.clone(), json!({})), ("room forced", wet, json!({"noise": 0.6, "echo": 1})), ("half", mix(&half(&under(x, &pad, 14.))), json!({})),
        ("echo", mix(&under(x, &pad, 12.)), json!({"echo": 0.6})), ("all", mix(&under(x, &pad, 12.)), json!({"noise": 0.6, "hum": 0.6, "echo": 0.6}))] {
        // Every message is checked for a named source inside.
        let (r, _) = clean(d.path(), case, &sound, config);
        println!("{case}: {}, changed {}, {}, {}", r["verdict"], r["measured"]["voice_change_db"], r["message"], r["warnings"]);
        assert_eq!(r["recommend"], "original", "{r}");
        told += r["measured"]["voice_change_db"].as_f64().is_some_and(|c| c > 2.) as usize;
    }
    assert!(told > 0, "none of this tested the measured change");
}

/// A person's own choices are not findings about the sound.
#[test]
fn a_setting_is_not_reported_as_a_finding() {
    let d = tempfile::tempdir().unwrap();
    let x = voice("David");
    let noisy = add(x, &fan(x.len(), 9), 15.);
    let (r, _) = clean(d.path(), "decay", x, json!({"echo": 0.6, "echo_decay": 1.}));
    assert!(r["applied"]["echo_decay_seconds"] == 1.0 && r["warnings"].as_array().unwrap().len() == 1 && r["warnings"].to_string().contains("turned on echo cleanup. The checks alone would have left it off"), "{r}");
    // Noise is there, but the person turned that stage off.
    let (r, _) = clean(d.path(), "off", &noisy, json!({"noise": 0}));
    assert!(r["found"]["steady_noise"] == true && r["verdict"] == "not cleaned" && r["message"].as_str().unwrap().contains("with these settings"), "{r}");
    // Speech marked as room tone, at amounts that change it only a little.
    for amount in [0.1, 0.2] {
        let (r, _) = clean(d.path(), &format!("marked{amount}"), &noisy, json!({"amount": amount, "room_tone": {"start": 2, "end": 6}}));
        println!("marked at {amount}: {}, {}, {}", r["recommend"], r["message"], r["warnings"]);
        assert!(r["warnings"].to_string().contains("much louder than the quietest"), "{r}");
    }
}
