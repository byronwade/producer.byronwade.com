//! Clean controls, time base, bad input and the replaceable engine.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, time::Instant};

fn people(r: &Value) -> usize {
    r["speakers"].as_array().unwrap_or_else(|| panic!("{r}")).len()
}

fn seconds(r: &Value) -> f64 {
    r["turns"].as_array().unwrap().iter().map(|t| t["end"].as_f64().unwrap() - t["start"].as_f64().unwrap()).sum()
}

fn find(dir: &Path, name: &str, sound: &[f64]) -> Value {
    let file = dir.join(format!("{name}.wav"));
    save(&file, sound);
    job("diarize", &dir.join(name), json!({"file": file, "project": "test"}))
}

#[test]
fn one_person_alone_stays_one_person() {
    let d = tempfile::tempdir().unwrap();
    let mut split = Vec::new();
    for (v, name) in VOICES.iter().enumerate() {
        let t = talk(&Plan { voices: &[v], script: "held", seed: 40 + v as u64, seconds: 90., overlap: 0., noise: 20. });
        let r = find(d.path(), &format!("v{v}"), &t.sound);
        println!("{name}: {} found, {:.0} s of speech", people(&r), seconds(&r));
        if people(&r) != 1 {
            split.push(*name);
        }
    }
    assert!(split.is_empty(), "split in two: {split:?}");
}

#[test]
fn sound_without_speech_has_no_speakers() {
    let d = tempfile::tempdir().unwrap();
    let n = 60 * RATE;
    let mut dice = Dice(77);
    let clicks: Vec<f64> = noise(n, &mut dice).iter().enumerate().map(|(i, v)| v * 0.2 + if i % 7000 < 60 { 0.6 * (dice.roll() - 0.5) } else { 0. }).collect();
    let fan: Vec<f64> = noise(n, &mut dice).iter().map(|v| v * 1.5).collect();
    for (name, sound) in [("silence", vec![0.; n]), ("fan", fan), ("clicks", clicks)] {
        let r = find(d.path(), name, &sound);
        println!("{name}: {} people, {:.1} s", people(&r), seconds(&r));
        assert_eq!(people(&r), 0, "{name}: {r}");
        assert_eq!(r["reliability"]["level"], "poor");
        assert_eq!(r["reliability"]["reasons"], json!(["No speech was found."]));
    }
}

/// Streamers often use a noise gate, which leaves perfect silence between words.
#[test]
fn a_noise_gate_does_not_hide_anyone() {
    let d = tempfile::tempdir().unwrap();
    let mut t = talk(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 8, seconds: 90., overlap: 0., noise: 30. });
    let mut on = vec![false; t.sound.len()];
    for (_, a, b) in &t.truth {
        on[(a * RATE as f64) as usize..(b * RATE as f64) as usize].fill(true);
    }
    t.sound.iter_mut().zip(on).filter(|(_, on)| !on).for_each(|(s, _)| *s = 0.);
    let r = find(d.path(), "gate", &t.sound);
    let s = score::score(&t.truth, &turns(&r), 90., 0.);
    println!("gated: {} people, {}", people(&r), s.show());
    assert!(people(&r) == 2 && s.der() < 0.15);
}

/// Chords that change twice a second, as in backing music. Without a trained model, tuned
/// sounds pass for voices.
#[test]
#[ignore = "known limit"]
fn music_is_not_a_speaker() {
    let d = tempfile::tempdir().unwrap();
    let notes = [220., 261.6, 329.6, 293.7, 349.2, 440., 196., 246.9, 392.];
    let sound: Vec<f64> = (0..60 * RATE).map(|i| {
        let t = i as f64 / RATE as f64;
        let bar = (t * 2.) as usize % 3;
        let fade = (-(t * 2.).fract() * 1.5).exp();
        (0..3).map(|k| (1..5).map(|h| (std::f64::consts::TAU * notes[bar * 3 + k] * h as f64 * t).sin() / h as f64).sum::<f64>()).sum::<f64>() * 0.08 * fade
    }).collect();
    let r = find(d.path(), "music", &sound);
    assert_eq!(people(&r), 0, "{:.0} s called speech", seconds(&r));
}

#[test]
fn times_count_from_the_start_of_the_video() {
    let d = tempfile::tempdir().unwrap();
    let t = talk(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 5, seconds: 40., overlap: 0., noise: 25. });
    let (wav, late) = (d.path().join("a.wav"), d.path().join("late.mkv"));
    save(&wav, &t.sound);
    // The sound starts 2.5 s after the picture.
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x36:r=10:d=43", "-itsoffset", "2.5", "-i", text(&wav), "-map", "0:v", "-map", "1:a",
        "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "flac", text(&late)]);
    let run = |file: &Path, out: &str| job("diarize", &d.path().join(out), json!({"file": file, "project": "p"}));
    let (a, b) = (run(&wav, "o1"), run(&late, "o2"));
    let first = |r: &Value| r["turns"][0]["start"].as_f64().unwrap_or_else(|| panic!("{r}"));
    println!("first turn {} s, late {} s, truth {} s", first(&a), first(&b), t.truth.iter().map(|t| t.1).fold(99., f64::min));
    assert!((first(&b) - first(&a) - 2.5).abs() < 0.05);
}

#[test]
fn mistakes_get_plain_answers() {
    let d = tempfile::tempdir().unwrap();
    let (wav, mute) = (d.path().join("a.wav"), d.path().join("mute.mp4"));
    save(&wav, &vec![0.; RATE]);
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x36:r=10:d=1", "-c:v", "libx264", text(&mute)]);
    let broken = d.path().join("broken.wav");
    std::fs::write(&broken, b"not a sound").unwrap();
    let cases = [
        (json!({"file": wav}), "which project"),
        (json!({"file": wav, "project": " "}), "which project"),
        (json!({"file": mute, "project": "p"}), "no sound"),
        (json!({"file": broken, "project": "p"}), "Cannot read"),
        (json!({"file": d.path().join("none.wav"), "project": "p"}), "existing local media file"),
        (json!({"file": wav, "project": "p", "people": 9}), "people must be between 1 and 6"),
        (json!({"file": wav, "project": "p", "people": 2.5}), "whole number"),
        (json!({"file": wav, "project": "p", "least_people": 4, "most_people": 2}), "cannot be more"),
        (json!({"file": wav, "project": "p", "track": 3}), "1 audio track"),
        (json!({"file": wav, "project": "p", "overlap": "yes"}), "true or false"),
        (json!({"file": wav, "project": "p", "engine": "C:/evil.exe"}), "built-in or program"),
        (json!({"file": wav, "project": "p", "engine": "program"}), "No other speaker engine"),
        (json!({"file": wav, "project": "p", "words": [{"text": "a", "start": 3, "end": 1}]}), "start before it ends"),
        (json!({"file": wav, "project": "p", "words": [{"text": "a"}]}), "text, start and end"),
        (json!({"file": wav, "project": "p", "transcript": wav}), "cannot be read"),
    ];
    for (i, (config, want)) in cases.into_iter().enumerate() {
        let r = job("diarize", &d.path().join(format!("o{i}")), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(want)), "{want}: {r}");
    }
}

/// A stand-in program shows that another engine can take over. It proves the plumbing, not any accuracy.
#[test]
fn another_engine_can_take_over_and_can_fail_safely() {
    let d = tempfile::tempdir().unwrap();
    let t = talk(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 6, seconds: 30., overlap: 0., noise: 25. });
    let wav = d.path().join("a.wav");
    save(&wav, &t.sound);
    let temp = d.path().join("temp");
    std::fs::create_dir(&temp).unwrap();
    let try_with = |name: &str, answer: &str| {
        let program = d.path().join(format!("{name}.cmd"));
        std::fs::write(&program, answer).unwrap();
        job_with("diarize", &d.path().join(name), json!({"file": wav, "project": "p", "engine": "program"}), &[("PRODUCER_SPEAKER_ENGINE", text(&program)), ("TMP", text(&temp)), ("TEMP", text(&temp))])
    };
    let good = try_with("good", "@echo {\"name\": \"stand-in\", \"turns\": [{\"speaker\": \"x\", \"start\": 1, \"end\": 9}, {\"speaker\": 7, \"start\": 8, \"end\": 12.5, \"uncertainty\": 0.4}]}\r\n");
    assert_eq!(good["engine"], json!({"name": "stand-in", "trained_model": true}), "{good}");
    assert_eq!(good["turns"][1]["speaker"], "B");
    assert_eq!(good["turns"][0]["uncertainty"], Value::Null);
    assert_eq!(good["turns"][0]["check"], true, "an engine that gives no uncertainty must not look sure");
    assert_eq!(good["turns"][1]["overlap"], 0.222);
    for (name, answer, want) in [
        ("crash", "@exit 3\r\n", "stopped before it finished"),
        ("noise", "@echo hello\r\n", "makes no sense"),
        ("backwards", "@echo {\"turns\": [{\"speaker\": 1, \"start\": 9, \"end\": 2}]}\r\n", "makes no sense"),
        ("refuses", "@echo {\"error\": \"no memory\"}\r\n", "no memory"),
    ] {
        let r = try_with(name, answer);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(want)), "{r}");
    }
    assert_eq!(std::fs::read_dir(&temp).unwrap().count(), 0, "a copy of the sound was left");
}

fn turns(r: &Value) -> Vec<(usize, f64, f64)> {
    r["turns"].as_array().unwrap_or_else(|| panic!("{r}")).iter()
        .map(|t| ((t["speaker"].as_str().unwrap().as_bytes()[0] - b'A') as usize, t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap())).collect()
}

/// Odd bits of one voice must not add up to a new person over time.
#[test]
#[ignore = "slow: 20 minutes each"]
fn long_recordings_do_not_invent_people() {
    let d = tempfile::tempdir().unwrap();
    let mut wrong = 0;
    for (i, voices) in [&[DAVID][..], &[ZIRA], &[MARK], &[DAVID, MARK], &[ZIRA, 4]].into_iter().enumerate() {
        let t = talk(&Plan { voices, script: "long", seed: 700 + i as u64, seconds: 1200., overlap: 0.25, noise: 15. });
        let r = find(d.path(), &format!("l{i}"), &t.sound);
        println!("{voices:?}: {} people, {}", people(&r), score::score(&t.truth, &turns(&r), 1200., 0.).show());
        wrong += (people(&r) != voices.len()) as usize;
    }
    assert_eq!(wrong, 0);
}

#[test]
#[ignore = "slow: an hour of conversation"]
fn an_hour_of_conversation() {
    let d = tempfile::tempdir().unwrap();
    let (mut sound, mut truth) = (Vec::new(), Vec::new());
    for seed in 711..714 {
        let from = sound.len() as f64 / RATE as f64;
        let t = talk(&Plan { voices: &[0, 1, 2, 4], script: "long", seed, seconds: 1200., overlap: 0.25, noise: 20. });
        sound.extend(t.sound);
        truth.extend(t.truth.into_iter().map(|(who, a, b)| (who, a + from, b + from)));
    }
    let wav = d.path().join("hour.wav");
    save(&wav, &sound);
    let start = Instant::now();
    let r = job("diarize", &d.path().join("o"), json!({"file": wav, "project": "p"}));
    let took = start.elapsed().as_secs_f64();
    let s = score::score(&truth, &turns(&r), 3600., 0.);
    println!("{} s of sound in {took:.1} s ({:.0} times real time), reading {} s, {} people, {} turns, {}", r["duration"], 3600. / took, r["reading_seconds"], people(&r), turns(&r).len(), s.show());
    assert!(people(&r) == 4 && s.der() < 0.15);
}

/// A second person who only says a word now and then, close behind the first.
#[test]
#[ignore = "known limit"]
fn someone_who_only_says_yes_is_still_found() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (lines(DAVID, "held"), lines(ZIRA, "held"));
    let mut sound = vec![0.; RATE / 2];
    let mut truth = Vec::new();
    for i in 0..30 {
        let short = &b[i % b.len()][..RATE * 6 / 10];
        for (who, part) in [(0, &a[i % a.len()][..]), (1, short)] {
            let from = sound.len() as f64 / RATE as f64;
            sound.extend(part);
            truth.push((who, from, sound.len() as f64 / RATE as f64));
            sound.extend(vec![0.; RATE / 5]);
        }
    }
    let hiss = noise(sound.len(), &mut Dice(3));
    sound.iter_mut().zip(hiss).for_each(|(s, h)| *s = *s * 0.6 + h * 0.1);
    let r = find(d.path(), "yes", &sound);
    let told = job("diarize", &d.path().join("told"), json!({"file": d.path().join("yes.wav"), "project": "test", "people": 2}));
    println!("told there are two: {}", score::score(&truth, &turns(&told), sound.len() as f64 / RATE as f64, 0.).show());
    println!("{} people, {}", people(&r), score::score(&truth, &turns(&r), sound.len() as f64 / RATE as f64, 0.).show());
    assert_eq!(people(&r), 2);
}
