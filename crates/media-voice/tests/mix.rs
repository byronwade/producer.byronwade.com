mod common;
use common::*;
use serde_json::{json, Value};
use std::{f64::consts::PI, path::Path};

/// Chords, a bass line and noisy cymbals, busy where consonants live.
fn music(seconds: usize) -> Vec<f64> {
    let mut r = Random(1234);
    let notes = [[220., 277.2, 329.6], [196., 246.9, 293.7], [174.6, 220., 261.6], [196., 246.9, 370.]];
    let n = seconds * RATE;
    let hats = above(&(0..n).map(|_| r.flat()).collect::<Vec<_>>(), 2500.);
    (0..n).map(|i| {
        let t = i as f64 / RATE as f64;
        let chord = &notes[(t / 2.) as usize % 4];
        let beat = t % 0.5;
        let body: f64 = chord.iter().flat_map(|f| (1..9).map(move |h| (2. * PI * f * h as f64 * t).sin() / h as f64)).sum::<f64>() * (0.6 + 0.4 * (-beat * 4.).exp());
        body * 0.05 + (2. * PI * chord[0] / 4. * t).sin() * 0.12 + hats[i] * 0.25 * (-beat * 12.).exp()
    }).collect()
}
/// A short crash every three seconds.
fn effects(seconds: usize) -> Vec<f64> {
    let mut r = Random(99);
    (0..seconds * RATE).map(|i| { let t = i as f64 / RATE as f64 % 3.; r.flat() * 0.3 * (-t * 14.).exp() }).collect()
}

/// Ear weighting of BS.1770 from its published 48 kHz table, separate from the engine's.
fn weighted(x: &[f64]) -> Vec<f64> {
    let stages = [([1.53512485958697, -2.69169618940638, 1.19839281085285], [-1.69065929318241, 0.73248077421585]), ([1., -2., 1.], [-1.99004745483398, 0.99007225036621])];
    stages.iter().fold(x.to_vec(), |x, (b, a)| {
        let (mut z1, mut z2) = (0., 0.);
        x.iter().map(|i| { let o = b[0] * i + z1; z1 = b[1] * i - a[0] * o + z2; z2 = b[2] * i - a[1] * o; o }).collect()
    })
}
fn middle(file: &Path) -> Vec<f64> {
    let (l, r) = (ear(file, 0), ear(file, 1));
    l.iter().zip(&r).map(|(l, r)| (l + r) / 2.).collect()
}
/// Mean weighted level inside (or outside) speech, half a second clear of every edge outside.
fn level(x: &[f64], clean: &[f64], talking: bool) -> f64 {
    let w = weighted(x);
    let gaps = pauses(clean, 0.3);
    let mut parts = Vec::new();
    if talking {
        for p in gaps.windows(2) { parts.extend(&w[p[0].1..p[1].0]) }
    } else {
        for (a, b) in gaps.iter().filter(|p| p.1 - p.0 > RATE * 2) { parts.extend(&w[a + 57600..b - 24000]) }
    }
    db(power(&parts))
}
fn ok(d: &Path, name: &str, config: Value) -> Value {
    let r = job("mix", &d.join(name), config);
    assert!(r["error"].is_null(), "{name}: {r}");
    // The limiter may have worked too, the target may be the usual one, and tone is measured from both sides added together. So none of this may be said.
    let said = format!("{} {}", r["notes"], r["warnings"]);
    assert!(!["overall level", "you set", "typical", "next to the rest", "clean this track"].iter().any(|w| said.contains(w)), "{said}");
    r
}
/// The voice with a five second hole after its first sentence group.
fn talk(name: &str) -> Vec<f64> {
    let x = voice(name);
    let cut = pauses(x, 0.4)[2].0 + 4800;
    [&x[..cut], &vec![0.; RATE * 5], &x[cut..], &vec![0.; RATE]].concat()
}

#[test]
fn keeps_the_voice_clear_under_the_limits() {
    let d = tempfile::tempdir().unwrap();
    for name in ["David", "Zira"] {
        let x = talk(name);
        let seconds = x.len() / RATE;
        let (v, m, e) = (d.path().join(format!("{name}-v.wav")), d.path().join(format!("{name}-m.wav")), d.path().join(format!("{name}-e.wav")));
        save(&v, &x, 1);
        save(&m, &music(seconds), 1);
        save(&e, &effects(seconds), 1);
        let sources = [&v, &m, &e].map(|f| std::fs::read(f).unwrap());
        let r = ok(d.path(), name, json!({"tracks": [{"file": v, "role": "voice"}, {"file": m, "role": "music"}, {"file": e, "role": "effects"}], "stems": true}));
        assert_eq!(sources, [&v, &m, &e].map(|f| std::fs::read(f).unwrap()), "tracks must not change");
        let stem = |i: usize| middle(&path(&r["stems"][i]));
        let (voice, music, effects) = (stem(0), stem(1), stem(2));
        let rest: Vec<f64> = music.iter().zip(&effects).map(|(a, b)| a + b).collect();
        let source: Vec<f64> = load(&m).iter().zip(load(&e)).map(|(a, b)| a + b).collect();
        let (was, now) = (level(&x, &x, true) - level(&source, &x, true), level(&voice, &x, true) - level(&rest, &x, true));
        let (output, before) = (path(&r["preview"]), path(&r["before_preview"]["file"]));
        let (loud, peak) = meter(&output);
        let same = meter(&before).0;
        let (s, t) = (stoi(&x, &middle(&before)[..x.len()]), stoi(&x, &middle(&output)[..x.len()]));
        let duck = level(&music, &x, false) - level(&music, &x, true);
        let steady = level(&load(&m), &x, false) - level(&load(&m), &x, true);
        println!("{name}: voice over the rest {was:.1} to {now:.1} dB (engine says {} to {}), STOI {s:.3} to {t:.3}, music back up {:.1} dB in pauses, {loud} LUFS, {peak} dBTP, before copy {same} LUFS", r["before"]["voice_over_rest_db"], r["after"]["voice_over_rest_db"], duck - steady);
        println!("{} {}", r["notes"], r["warnings"]);
        assert!(now >= 11. && now > was + 6. && t > s + 0.02);
        assert!((loud + 16.).abs() <= 0.3 && peak <= -1.4 && (loud - same).abs() < 0.3);
        assert!(duck - steady > 3.);
        assert!((r["after"]["voice_over_rest_db"].as_f64().unwrap() - now).abs() < 1.5);
        assert!(!d.path().join(name).join("preview.part").exists());
    }
}

#[test]
fn settings_can_be_edited_and_played_back() {
    let d = tempfile::tempdir().unwrap();
    let x = &talk("Zira")[..RATE * 20];
    let (v, m) = (d.path().join("v.wav"), d.path().join("m.wav"));
    save(&v, x, 1);
    save(&m, &music(20), 1);
    let first = ok(d.path(), "first", json!({"tracks": [{"file": v, "role": "voice"}, {"file": m, "role": "music"}], "stems": true}));
    let again = ok(d.path(), "again", json!({"settings": first["settings"], "stems": true}));
    assert_eq!(first["settings"], again["settings"]);
    let worst = |a: &Value, b: &Value| floats(&path(a)).iter().zip(floats(&path(b))).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
    assert!(worst(&first["preview"], &again["preview"]) < 1e-3, "the same settings give the same mix");
    let mut edited = first["settings"].clone();
    let gain = edited["tracks"][1]["gain_db"].as_f64().unwrap();
    edited["tracks"][1]["gain_db"] = json!(gain - 3.);
    edited["tracks"][0]["eq"] = json!([{"type": "peak", "hz": 1000, "q": 1, "db": 6}]);
    edited["master"]["gain_db"] = json!(-10);
    let r = ok(d.path(), "edited", json!({"settings": edited, "stems": true}));
    let drop = db(power(&middle(&path(&first["stems"][1])))) - db(power(&middle(&path(&r["stems"][1]))));
    let gains = [r["master"]["gain_db"].as_f64().unwrap(), drop];
    println!("music moved by {drop:.2} dB for a 3 dB edit, master stayed at {} dB, on target {}", gains[0], r["master"]["on_target"]);
    assert!((drop - 3.).abs() < 0.05 && gains[0] == -10.);
    assert!(worst(&first["stems"][0], &r["stems"][0]) > 0.01, "the EQ edit is heard");
    let mut muted = first["settings"].clone();
    muted["tracks"][1]["mute"] = json!(true);
    let r = ok(d.path(), "muted", json!({"settings": muted, "preview": false}));
    assert!(r["preview"].is_null() && r["after"]["voice_over_rest_db"].is_null());

    let bad = |path: &str, value: Value| { let mut s = first["settings"].clone(); *s.pointer_mut(path).unwrap() = value; s };
    for (n, (settings, expected)) in [(bad("/tracks/0/gain_db", json!("loud")), "gain_db for v"), (bad("/tracks/1/role", json!("noise")), "role"), (bad("/tracks/1/file", json!("C:/gone.wav")), "existing"),
        (bad("/speech", json!([[5, 2]])), "speech range"), (bad("/master/target_lufs", json!(0)), "target_lufs"), (bad("/tracks", json!([])), "1 to 64"),
        (bad("/tracks/0/eq", json!([{"type": "peak", "hz": 5, "q": 1, "db": 2}])), "hz for the EQ of v"), (bad("/tracks/1/duck", json!(7)), "duck for m")].into_iter().enumerate() {
        let r = job("mix", &d.path().join(format!("bad{n}")), json!({"settings": settings}));
        assert!(r["error"].as_str().unwrap_or_default().contains(expected), "{expected}: {r}");
    }
}

#[test]
fn centres_a_voice_and_matches_two_speakers() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (voice("David"), voice("Zira"));
    let n = RATE * 24;
    let turn = |x: &[f64], odd: bool, by: f64| -> Vec<f64> { x[..n].iter().enumerate().map(|(i, s)| if ((i / (RATE * 6)) % 2 == 1) == odd { s * by } else { 0. }).collect() };
    let (left, lean) = (turn(a, false, 1.), turn(b, true, 0.3));
    let (f, g) = (d.path().join("host.wav"), d.path().join("guest.wav"));
    save(&f, &left.iter().flat_map(|s| [*s, 0.]).collect::<Vec<_>>(), 2);
    save(&g, &lean.iter().flat_map(|s| [s * 0.7, *s]).collect::<Vec<_>>(), 2);
    let r = ok(d.path(), "two", json!({"tracks": [{"file": f, "role": "voice"}, {"file": g, "role": "voice"}]}));
    let out = path(&r["preview"]);
    let (l, right) = (weighted(&ear(&out, 0)), weighted(&ear(&out, 1)));
    let part = |x: &[f64], odd: usize| -> f64 { db(spoken(&(0..2).flat_map(|k| x[(k * 2 + odd) * RATE * 6 + 9600..][..RATE * 6 - 19200].to_vec()).collect::<Vec<_>>())) };
    let (host, guest) = ((part(&l, 0), part(&right, 0)), (part(&l, 1), part(&right, 1)));
    println!("host {host:.1?}, guest {guest:.1?}, notes {}", r["notes"]);
    assert_eq!(r["settings"]["tracks"][0]["channels"], "left");
    assert!((host.0 - host.1).abs() < 0.3 && (guest.0 - guest.1).abs() < 0.5 && (host.0 - guest.0).abs() < 2.);
}

#[test]
fn leaves_a_good_mix_nearly_alone() {
    let d = tempfile::tempdir().unwrap();
    let x = &talk("David")[..RATE * 20];
    let (v, m) = (d.path().join("v.wav"), d.path().join("m.wav"));
    save(&v, x, 1);
    save(&m, &music(20).iter().map(|s| s * 0.05).collect::<Vec<_>>(), 1);
    let r = ok(d.path(), "good", json!({"tracks": [{"file": v, "role": "voice"}, {"file": m, "role": "music"}]}));
    println!("{} {}", r["notes"], r["settings"]["tracks"]);
    assert!(r["settings"]["tracks"][1]["duck"].is_null());
    for t in r["settings"]["tracks"].as_array().unwrap() { assert!(t["gain_db"] == 0.0 && t["eq"] == json!([])) }
    assert_eq!(r["notes"], json!(["No changes to the tracks are suggested."]));
    // Milder faults, printed only: these can stay under the limit for a correction.
    for (case, filter) in [("mildly boomy", "equalizer=f=250:t=q:w=0.7:g=12"), ("mildly dull", "treble=g=-14:f=2500")] {
        let f = d.path().join(format!("{case}.wav"));
        ffmpeg(&["-i", v.to_str().unwrap(), "-af", filter, "-c:a", "pcm_f32le"], &f);
        let r = ok(d.path(), case, json!({"tracks": [{"file": f, "role": "voice"}], "preview": false}));
        println!("{case}: {}", r["settings"]["tracks"][0]["eq"]);
    }
    // Boomy and dull versions of the same voice do get EQ, and only gentle EQ.
    for (case, filter, hz) in [("boomy", "equalizer=f=250:t=q:w=0.7:g=15", 250.), ("dull", "treble=g=-20:f=2000", 3200.), ("rumbling", "aeval=val(0)+0.05*sin(2*PI*31*t)", 75.)] {
        let f = d.path().join(format!("{case}.wav"));
        ffmpeg(&["-i", v.to_str().unwrap(), "-af", filter, "-c:a", "pcm_f32le"], &f);
        let r = ok(d.path(), case, json!({"tracks": [{"file": f, "role": "voice"}], "preview": false}));
        let eq = r["settings"]["tracks"][0]["eq"].as_array().unwrap().clone();
        println!("{case}: {eq:?} {}", r["notes"]);
        // The numbers are measured. How it sounds is for a person to say.
        assert!(!["boomy", "dull", "harsh", "rumble"].iter().any(|w| r["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().split_once(": ").unwrap().1.contains(w))), "{}", r["notes"]);
        assert!(eq.iter().any(|b| b["hz"] == hz) && eq.iter().all(|b| b["type"] == "high_pass" || b["db"].as_f64().unwrap().abs() <= 3.));
    }
}

#[test]
fn copes_with_odd_tracks() {
    let d = tempfile::tempdir().unwrap();
    let x = &voice("Zira")[..RATE * 12];
    let (v, m, s) = (d.path().join("v.wav"), d.path().join("m.mp3"), d.path().join("s.wav"));
    save(&v, x, 1);
    let long = d.path().join("long.wav");
    save(&long, &music(20), 1);
    ffmpeg(&["-i", long.to_str().unwrap(), "-ar", "44100", "-ac", "2", "-b:a", "192k"], &m);
    ffmpeg(&["-f", "lavfi", "-i", "anullsrc=d=4"], &s);
    let r = ok(d.path(), "late", json!({"tracks": [{"file": v, "role": "voice", "start": 3.5}, {"file": m, "role": "music"}, {"file": s, "role": "effects"}]}));
    let first = r["settings"]["speech"][0][0].as_f64().unwrap();
    let real = 3.5 + x.iter().position(|s| s.abs() > 0.01).unwrap() as f64 / RATE as f64;
    println!("speech found at {first} s, really {real:.2} s, length {}, {}", r["duration"], r["warnings"]);
    assert!((first - real).abs() < 0.12 && (r["duration"].as_f64().unwrap() - 20.).abs() < 0.1);
    assert!(r["warnings"].to_string().contains("s is silent"));
    let r = ok(d.path(), "alone", json!({"tracks": [{"file": m, "role": "music"}], "target_lufs": -14, "true_peak": -1}));
    let (loud, peak) = meter(&path(&r["preview"]));
    println!("music alone {loud} LUFS {peak} dBTP, {}", r["warnings"]);
    assert!((loud + 14.).abs() <= 0.3 && peak <= -0.9 && r["warnings"].to_string().contains("No voice"));
    // Loud target with sharp peaks: the ceiling must still hold.
    let spiky = d.path().join("spiky.wav");
    save(&spiky, &effects(12).iter().map(|s| s * 3.).collect::<Vec<_>>(), 1);
    let r = ok(d.path(), "spiky", json!({"tracks": [{"file": v, "role": "voice"}, {"file": spiky, "role": "effects"}], "target_lufs": -10, "true_peak": -1}));
    let (loud, peak) = meter(&path(&r["preview"]));
    println!("loud and spiky: {loud} LUFS {peak} dBTP, limiter {}, {}", r["master"], r["warnings"]);
    assert!(peak <= -0.9);

    for (n, (config, expected)) in [(json!({}), "Add 1 to 64"), (json!({"tracks": [{"file": v}]}), "role"), (json!({"tracks": [{"file": s, "role": "voice"}]}), "silent"),
        (json!({"tracks": [{"file": v, "role": "voice"}], "target_lufs": -3}), "target_lufs"), (json!({"tracks": [{"file": d.path().join("none.wav"), "role": "voice"}]}), "existing")].into_iter().enumerate() {
        let out = d.path().join(format!("bad{n}"));
        let r = job("mix", &out, config);
        assert!(r["error"].as_str().unwrap_or_default().contains(expected), "{expected}: {r}");
        assert!(!out.join("receipt.json").exists() && !out.join("before.part").exists());
    }
}

/// Two microphones in one stereo file: the host on the left, a guest on the right.
#[test]
fn a_guest_in_the_other_ear_is_kept_and_centred() {
    let d = tempfile::tempdir().unwrap();
    // A short answer in a long interview, a longer one that only tips the balance, and a word spoken over the host.
    for (case, seconds, over) in [("short", 3, false), ("long", 20, false), ("over", 3, true)] {
        let file = d.path().join(format!("{case}.wav"));
        let (host, guest) = (buzz(100, 130.), buzz(seconds, 210.));
        let at = 50 * RATE;
        let part = at..at + guest.len();
        let sound: Vec<f64> = (0..host.len()).flat_map(|i| {
            if part.contains(&i) { [if over { host[i] } else { 0. }, guest[i - at] * 0.5] } else { [host[i], 0.] }
        }).collect();
        save(&file, &sound, 2);
        let r = ok(d.path(), case, json!({"tracks": [{"file": file, "role": "voice"}]}));
        let (l, right) = (ear(&path(&r["preview"]), 0), ear(&path(&r["preview"]), 1));
        // The guest's own part of each ear, measured against what went in.
        let share = |x: &[f64]| x[part.clone()].iter().zip(&guest).map(|(a, b)| a * b).sum::<f64>() / guest.iter().map(|g| g * g).sum::<f64>();
        let kept = [share(&l), share(&right)].map(|s| 20. * s.abs().max(1e-9).log10());
        let host = [&l, &right].map(|x| db(power(&x[..at])));
        println!("{case}: guest plays at {kept:.1?} dB, host at {host:.1?} dB, {}", r["notes"]);
        assert!(kept.iter().all(|k| *k > -12.) && (kept[0] - kept[1]).abs() < 0.5 && (host[0] - host[1]).abs() < 0.5);
        assert!(!r["notes"].to_string().contains("left out"), "{}", r["notes"]);
        let again = ok(d.path(), &format!("{case}-again"), json!({"settings": r["settings"], "preview": false}));
        assert_eq!(r["settings"], again["settings"]);
    }
    // One microphone with only hiss on the other side really is in one ear.
    let (host, mut hiss) = (buzz(20, 130.), Random(8));
    let file = d.path().join("hiss.wav");
    save(&file, &host.iter().flat_map(|s| [*s, hiss.flat() * 0.0008]).collect::<Vec<_>>(), 2);
    let r = ok(d.path(), "hiss", json!({"tracks": [{"file": file, "role": "voice"}], "preview": false}));
    assert!(r["settings"]["tracks"][0]["channels"] == "left" && r["notes"].to_string().contains("the right side is left out"), "{}", r["notes"]);
    // A faint copy on the other side is not a second person, and opposite sides must not be added into silence.
    for (case, by, side) in [("bleed", 0.056, "mixed"), ("opposite", -1., "both"), ("wide", 0.7, "both")] {
        let file = d.path().join(format!("{case}.wav"));
        save(&file, &host.iter().flat_map(|s| [*s, s * by]).collect::<Vec<_>>(), 2);
        let r = ok(d.path(), case, json!({"tracks": [{"file": file, "role": "voice"}], "preview": false}));
        println!("{case}: {} {} {}", r["settings"]["tracks"][0]["channels"], r["notes"], r["warnings"]);
        assert_eq!(r["settings"]["tracks"][0]["channels"], side);
        assert!(!r["notes"].to_string().contains("at different times"));
        assert_eq!(r["warnings"].to_string().contains("when its two sides play as one"), case == "opposite");
    }
}

/// With one side upside down the two cancel out, which changes the measured tone but not the voice. A target nobody asked for is not theirs either.
#[test]
fn notes_and_warnings_say_only_what_was_done() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("v.wav");
    save(&file, &voice("David")[..RATE * 20].iter().flat_map(|s| [*s, -s]).collect::<Vec<_>>(), 2);
    let r = ok(d.path(), "upside", json!({"tracks": [{"file": file, "role": "voice"}], "preview": false}));
    println!("one side upside down: {} {}", r["notes"], r["warnings"]);
    assert!(r["notes"].as_array().unwrap().iter().any(|n| n == "v: turned down below 75 Hz."), "{r}");
    // Lone clicks reach the ceiling long before they are loud enough.
    let mut random = Random(5);
    save(&file, &(0..RATE * 12).map(|i| random.flat() * 0.9 * (-((i % (RATE * 3)) as f64) / 40.).exp()).collect::<Vec<_>>(), 1);
    let r = ok(d.path(), "clicks", json!({"tracks": [{"file": file, "role": "effects"}], "preview": false}));
    println!("lone clicks: {} {} {}", r["master"], r["notes"], r["warnings"]);
    let warnings = r["warnings"].to_string();
    assert!(r["master"]["on_target"] == false && warnings.contains("The target was a loudness of -16.0 LUFS with peaks no higher than -1.5 dB."), "{r}");
    assert!(warnings.contains("No voice track has enough sound to measure, so no changes to the tracks are suggested."), "{r}");
    let t = &r["settings"]["tracks"][0];
    assert!(t["gain_db"] == 0.0 && t["balance_db"] == 0.0 && t["channels"] == "both" && t["eq"] == json!([]) && t["duck"].is_null(), "{t}");
}

/// With the overall gain set by hand the target changes nothing, so nobody may be sent there. Where the step is suggested, it has to help.
#[test]
fn a_quieter_target_is_suggested_only_where_it_helps() {
    let d = tempfile::tempdir().unwrap();
    let (v, m) = (d.path().join("v.wav"), d.path().join("m.wav"));
    save(&v, &voice("David")[..RATE * 15], 1);
    save(&m, &music(15), 1);
    let first = ok(d.path(), "first", json!({"tracks": [{"file": v, "role": "voice"}, {"file": m, "role": "music"}], "target_lufs": -9, "preview": false}));
    let by_hand = first["master"]["gain_db"].as_f64().unwrap().round();
    for (n, gain) in [json!(null), json!(by_hand)].into_iter().enumerate() {
        let deepest = [-9., -20.].map(|target| {
            let mut settings = first["settings"].clone();
            settings["master"]["gain_db"] = gain.clone();
            settings["master"]["target_lufs"] = json!(target);
            let r = ok(d.path(), &format!("{n} {target}"), json!({"settings": settings, "preview": false}));
            let (deepest, warnings) = (r["master"]["limiter_deepest_db"].as_f64().unwrap(), r["warnings"].to_string());
            println!("overall gain {gain}, target {target}: limited by {deepest} dB, {warnings}");
            assert_eq!(warnings.contains("The loudest peaks were turned down by up to"), deepest > 6., "{r}");
            assert_eq!(warnings.contains("try a quieter target"), deepest > 6. && gain.is_null(), "{r}");
            deepest
        });
        assert!(deepest[0] > 6. && if gain.is_null() { deepest[1] < deepest[0] - 6. } else { deepest[1] == deepest[0] }, "{deepest:?}");
    }
}

#[test]
fn files_already_in_the_folder_survive() {
    let d = tempfile::tempdir().unwrap();
    let voice = d.path().join("voice.wav");
    save(&voice, &buzz(6, 150.), 1);
    let mine = "{\"mine\": \"edited by hand\"}";
    for name in ["settings.json", "before.part", "preview.wav", "before.wav", "stem-voice.wav"] {
        let out = d.path().join(name.replace('.', "-"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join(name), mine).unwrap();
        let r = job("mix", &out, json!({"tracks": [{"file": voice, "role": "voice"}], "stems": true}));
        assert_eq!(std::fs::read_to_string(out.join(name)).unwrap(), mine);
        assert!(r["error"].as_str().unwrap().contains(name) && !r.to_string().contains("disk space"), "{r}");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
    }
}

#[test]
fn a_stopped_mix_leaves_no_scratch_files() {
    let d = tempfile::tempdir().unwrap();
    let voice = d.path().join("voice.wav");
    save(&voice, &buzz(120, 150.), 1);
    let left = stopped("mix", &d.path().join("job"), json!({"tracks": [{"file": voice, "role": "voice"}]}), "preview.part", 1 << 20);
    println!("a stopped mix leaves {left:?}");
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn tracks_with_the_same_file_name_can_be_told_apart() {
    let d = tempfile::tempdir().unwrap();
    let (voice, music_file) = (d.path().join("voice.wav"), |n: &str| d.path().join(n).join("music.wav"));
    save(&voice, &buzz(12, 150.), 1);
    for (n, by) in [("a", 1.), ("b", 2.)] {
        std::fs::create_dir(d.path().join(n)).unwrap();
        save(&music_file(n), &music(12).iter().map(|s| s * by).collect::<Vec<_>>(), 1);
    }
    let r = ok(d.path(), "same", json!({"tracks": [{"file": voice, "role": "voice"}, {"file": music_file("a"), "role": "music"}, {"file": music_file("b"), "role": "music"}], "preview": false}));
    let lines = r["automation"].as_array().unwrap();
    println!("{} {}", r["automation"], r["notes"]);
    assert_eq!(lines.len(), 3);
    for (i, line) in lines.iter().enumerate() {
        assert!(line["index"] == i && line["track"] == r["settings"]["tracks"][i]["name"]);
    }
    assert!(lines[0]["points"] == json!([]) && lines[1]["track"] == "music" && lines[2]["track"] == "music 2");
}

/// Mixes bursts of noise from 18 kHz up, near the ceiling. Returns the real peak in dBTP and the engine's word on it.
fn bright(top: Option<f64>, seed: u64) -> (f64, bool) {
    let d = tempfile::tempdir().unwrap();
    let (n, mut gate) = (RATE * 8, Random(4242 + seed));
    let on: Vec<bool> = (0..80).map(|_| gate.flat() > 0.).collect();
    let sides = [seed, seed + 1000].map(|seed| {
        let mut r = Random(seed);
        let high = above(&(0..n).map(|_| r.flat()).collect::<Vec<_>>(), 18000.);
        let over = top.map_or(vec![0.; n], |hz| above(&high, hz));
        high.iter().zip(&over).enumerate().map(|(i, (a, b))| if on[i / 4800] { a - b } else { 0. }).collect::<Vec<f64>>()
    });
    let most = sides.iter().flatten().fold(0., |m: f64, s| m.max(s.abs()));
    let file = d.path().join("bright.wav");
    save(&file, &sides[0].iter().zip(&sides[1]).flat_map(|(l, r)| [l * 0.9 / most, r * 0.9 / most]).collect::<Vec<_>>(), 2);
    let r = ok(d.path(), "bright", json!({"tracks": [{"file": file, "role": "music"}], "target_lufs": -9, "true_peak": -0.5}));
    let peak = [0, 1].map(|e| 20. * peak16(&ear(&path(&r["preview"]), e)).log10()).into_iter().fold(-99., f64::max);
    println!("bright sound up to {top:?}: {peak:.2} dBTP looking 16 times finer, engine says {} at {} LUFS, {}", r["after"]["true_peak"], r["after"]["lufs"], r["master"]);
    (peak, r["master"]["on_target"] == true)
}

/// Meters that look at only three points between samples read low here.
#[test]
fn the_ceiling_holds_for_very_bright_sound() {
    assert!(bright(Some(21500.), 77).0 <= -0.5);
}

/// Noise right up to 24 kHz, cut on and off hard. The loudness may fall short here, but the ceiling must hold.
#[test]
fn the_ceiling_holds_right_up_to_24_khz() {
    let results = [77, 5, 901].map(|seed| bright(None, seed));
    assert!(results.iter().all(|r| r.0 <= -0.5), "{results:?}");
    assert!(results.iter().any(|r| r.1), "{results:?}");
}

/// Sound close under 24 kHz peaks far between samples. A mix may miss its target there, but may not say it hit it.
#[test]
fn never_on_target_above_the_ceiling() {
    let d = tempfile::tempdir().unwrap();
    let n = RATE * 8;
    let mut hit = 0;
    for (low, seed) in [(18000., 11), (22800., 5), (22800., 9), (22800., 11), (23300., 5), (23300., 9)] {
        let mut gate = Random(99 + seed);
        let on: Vec<bool> = (0..n / 2400 + 1).map(|_| gate.flat() > 0.).collect();
        let sides = [seed + 7, seed + 700].map(|seed| {
            let mut r = Random(seed);
            // Twice through the same filter, so that little is left lower down.
            above(&above(&(0..n).map(|_| r.flat()).collect::<Vec<_>>(), low), low)
        });
        let most = sides.iter().flatten().fold(0., |m: f64, s| m.max(s.abs()));
        let both: Vec<f64> = (0..n).flat_map(|i| [if on[i / 2400] { sides[0][i] } else { 0. }, sides[1][i] * 0.8]).map(|s| s * 0.9 / most).collect();
        let name = format!("top{low}{seed}");
        let file = d.path().join(format!("{name}.wav"));
        save(&file, &both, 2);
        let r = ok(d.path(), &name, json!({"tracks": [{"file": file, "role": "music"}], "target_lufs": -9, "true_peak": -0.5}));
        let peak = [0, 1].map(|e| 20. * peak16(&ear(&path(&r["preview"]), e)).log10()).into_iter().fold(-99., f64::max);
        let said = r["after"]["true_peak"].as_f64().unwrap();
        println!("from {low} Hz, {seed}: {peak:.3} dBTP looking 16 times finer, engine says {said}, on target {}", r["master"]["on_target"]);
        assert!(peak <= -0.5 || r["master"]["on_target"] == false, "{peak} {r}");
        assert!(peak - said < 0.1, "{peak} {r}");
        let told = r["warnings"].to_string().contains("The target was a loudness of -9.0 LUFS with peaks no higher than -0.5 dB.");
        assert_eq!(told, r["master"]["on_target"] == false, "{r}");
        hit += (r["master"]["on_target"] == true) as usize;
    }
    assert!(hit > 0, "nothing reached its target, so nothing was tested");
}
