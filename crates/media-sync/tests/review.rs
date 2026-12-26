//! Independent review of NLE-11 and AI-27. Each test states the right behaviour for a fault
//! that was reproduced, so a failure here is a fault that is still open.
mod common;
use common::*;
use serde_json::{json, Value};

fn part(samples: &[f32], from: f64, to: f64) -> &[f32] {
    &samples[(from * RATE as f64) as usize..(to * RATE as f64) as usize]
}

/// AVCHD (.mts) and .ts files do not start at zero. Sound that begins 1.5 s after the picture
/// must keep its place, exactly as it does in MP4.
#[test]
fn late_sound_in_a_transport_stream_keeps_its_place() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = speech(&d.join("ref.wav"), 90., 900, "slt");
    let sound = write_wav(&d.join("part.wav"), part(&read_wav(&reference), 30., 80.));
    let camera = d.join("late.ts");
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x64:r=25:d=52", "-itsoffset", "1.5", "-i", text(&sound), "-map", "0:v", "-map", "1:a",
        "-c:v", "mpeg4", "-c:a", "aac", text(&camera)]);
    let r = run("sync", &d.join("job"), &json!({"reference": reference, "cameras": [camera]})).unwrap();
    let c = &r["cameras"][0];
    // The AAC packet of lead-in moves things by up to 22 ms at most.
    assert!((c["offset_seconds"].as_f64().unwrap() - 28.5).abs() < 0.03, "picture and sound were pulled apart: {c}");
}

/// A 30 ms dropout: someone told to "split it there" needs to know where.
#[test]
fn a_paused_camera_says_where_it_paused() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = speech(&d.join("ref.wav"), 180., 900, "slt");
    let all = read_wav(&reference);
    let camera = write_wav(&d.join("cam.wav"), &[part(&all, 10., 97.), part(&all, 97.03, 175.)].concat());
    let r = run("sync", &d.join("job"), &json!({"reference": reference, "cameras": [camera]})).unwrap();
    let c = &r["cameras"][0];
    let warnings = c["warnings"].to_string();
    assert!(warnings.contains("0.030"), "{c}");
    assert!(["1:26", "1:27", "1:28", "86.", "87."].iter().any(|t| warnings.contains(t)), "the break at 87 s is not given: {warnings}");
}

/// A stopped job leaves a file behind. Trying again must say so, not talk about a pipe.
#[test]
fn an_existing_copy_is_kept_and_named() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = speech(&d.join("ref.wav"), 40., 900, "slt");
    let job = d.join("job");
    std::fs::create_dir(&job).unwrap();
    let kept = job.join("aligned-1.wav");
    std::fs::write(&kept, "someone's file").unwrap();
    let r = run("sync", &job, &json!({"reference": reference, "cameras": [reference], "render": true}));
    assert_eq!(std::fs::read(&kept).unwrap(), b"someone's file");
    let said = r.map_or_else(|e| e, |r| r["cameras"][0]["reason"].to_string());
    assert!(said.contains("already") || said.contains("exists"), "{said}");
}

fn groove(bpm: f64, kick: &str, snare: &str, hat: &str) -> (Mix, Vec<f64>) {
    let mut m = Mix::new(40., 31);
    let mut beats = vec![];
    for i in 0.. {
        let t = 0.6 + i as f64 * 15. / bpm;
        if t > 39.5 { break }
        if i % 4 == 0 { beats.push(t) }
        let on = |p: &str| p.as_bytes()[i % p.len()] == b'x';
        if on(kick) { m.kick(t, 0.6) }
        if on(snare) { m.snare(t, 0.4) }
        if on(hat) { m.hat(t, 0.15) }
    }
    m.noise(0.002);
    (m, beats)
}

fn hear(m: &Mix, extra: Value) -> Result<Value, String> {
    let folder = tempfile::tempdir().unwrap();
    let mut config = json!({"file": write_wav(&folder.path().join("music.wav"), &m.samples)});
    config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let mut r = run("beats", &folder.path().join("job"), &config)?;
    r["file"] = Value::Null;
    Ok(r)
}

/// Wrong is allowed. Wrong, sure of itself and with no hint of doubt is not.
#[test]
fn high_confidence_means_right() {
    let mut false_claims = vec![];
    for (name, kick, snare, hat) in [
        ("funk", "x..x..x...x..x..", "....x..x.x..x..x", "xxxxxxxxxxxxxxxx"),
        ("one drop", "........x.......", "........x.......", "..x...x...x...x."),
        ("half time", "x.....x...x.....", "........x.......", "x.x.x.x.x.x.x.x."),
        ("four on the floor", "x...x...x...x...", "....x.......x...", "x.x.x.x.x.x.x.x."), // control
    ] {
        for bpm in [76., 103., 140.] {
            let (m, beats) = groove(bpm, kick, snare, hat);
            let r = hear(&m, json!({})).unwrap();
            let (f, sure) = (score(&beats, &numbers(&r["beats"]), 0.07).0, r["confidence"].as_f64().unwrap());
            println!("{name} {bpm}: {} F {f:.2} confidence {sure}", r["bpm"]);
            if name == "four on the floor" {
                assert!(f > 0.95, "control");
            } else if sure > 0.8 && f < 0.9 {
                false_claims.push(format!("{name} {bpm}: said {} at {sure}, F {f:.2}", r["bpm"]));
            }
        }
    }
    assert!(false_claims.is_empty(), "{false_claims:#?}");
}

/// There is no way to correct a wrong grid, and an attempt is dropped without a word.
/// Rename the keys here to whatever the finished setting is called.
#[test]
fn a_tapped_tempo_is_used_or_refused_never_ignored() {
    let (m, _) = groove(140., "x.....x...x.....", "........x.......", "x.x.x.x.x.x.x.x.");
    let plain = hear(&m, json!({})).unwrap();
    for hint in [json!({"tempo": 140}), json!({"known_beats": [0.6, 1.0286]})] {
        if let Ok(r) = hear(&m, hint.clone()) {
            assert_ne!(r, plain, "{hint} changed nothing and gave no error");
        }
    }
}

/// Two different songs at 118 and 119 BPM that use the same sampled drums. For a stretch the
/// hits nearly line up. That is not a shared recording, however low the confidence shown.
#[test]
fn songs_that_share_a_drum_kit_are_not_synced() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let hit = |f: fn(&mut Mix)| {
        let mut m = Mix::new(0.25, 3);
        f(&mut m);
        m.samples
    };
    let kit = [hit(|m| m.kick(0., 0.6)), hit(|m| m.snare(0., 0.4)), hit(|m| m.hat(0., 0.15))];
    let song = |seconds: f64, bpm: f64, roots: &[f64], seed: u64| {
        let mut m = Mix::new(seconds, seed);
        for i in 0..(seconds * bpm / 15.) as usize {
            let t = i as f64 * 15. / bpm;
            for (sound, pattern) in kit.iter().zip(["x.....x.x.......", "....x.......x...", "x.x.x.x.x.x.x.x."]) {
                if pattern.as_bytes()[i % 16] == b'x' {
                    let at = (t * RATE as f64) as usize;
                    m.samples[at..].iter_mut().zip(sound).for_each(|(s, v)| *s += v);
                }
            }
            if i % 4 == 0 {
                m.chord(t, 57. / bpm, roots[i / 4 % roots.len()], 0.45);
            }
        }
        m.noise(0.002);
        m.samples
    };
    let reference = write_wav(&d.join("ref.wav"), &song(120., 118., &[220., 174.6, 261.6, 196.], 5));
    let cameras: Vec<_> = [[110., 146.8, 130.8], [164.8, 246.9, 130.8], [146.8, 110., 164.8], [246.9, 220., 146.8]].iter().enumerate()
        .map(|(n, roots)| write_wav(&d.join(format!("cam-{n}.wav")), &song(20., 119., roots, 60 + n as u64))).collect();
    let r = run("sync", &d.join("job"), &json!({"reference": reference, "cameras": cameras})).unwrap();
    let wrong: Vec<_> = r["cameras"].as_array().unwrap().iter().filter(|c| c["synced"] == true)
        .map(|c| format!("placed at {} s with confidence {}", c["offset_seconds"], c["confidence"])).collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}
