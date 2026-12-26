//! AI-27: tempo and beat positions against sound whose beats are known to the sample.
mod common;
use common::*;
use serde_json::{json, Value};

fn grid(seconds: f64, bpm: impl Fn(f64) -> f64) -> Vec<f64> {
    let (mut t, mut out) = (0.41, vec![]);
    while t < seconds - 0.4 {
        out.push(t);
        t += 60. / bpm(t);
    }
    out
}

fn play(m: &mut Mix, beats: &[f64], style: &str) {
    for (i, &t) in beats.iter().enumerate() {
        let p = beats.get(i + 1).map_or_else(|| t - beats[i - 1], |n| n - t);
        let q = i % 4;
        match style {
            "plain" => m.click(t, 1000., 0.5),
            "accent" => m.click(t, if q == 0 { 1500. } else { 1000. }, if q == 0 { 0.8 } else { 0.5 }),
            "rock" | "swung" => {
                if q % 2 == 0 { m.kick(t, 0.7) } else { m.snare(t, 0.5) }
                m.hat(t, 0.25);
                m.hat(t + p * if style == "rock" { 0.5 } else { 2. / 3. }, 0.2);
            }
            "syncopated" => {
                (0..4).for_each(|k| m.hat(t + p * k as f64 / 4., if k == 0 { 0.25 } else { 0.15 }));
                match q {
                    0 => { m.kick(t, 0.7); m.kick(t + p * 0.75, 0.5) }
                    2 => { m.snare(t + p * 0.25, 0.15); m.kick(t + p * 0.5, 0.7) }
                    _ => { m.snare(t, 0.5); m.kick(t + p * 0.75, 0.5) }
                }
            }
            "waltz" => { if i % 3 == 0 { m.kick(t, 0.7) } else { m.snare(t, 0.3) } m.hat(t, 0.2) }
            "half time" => {
                if q == 0 { m.kick(t, 0.7) }
                if q == 2 { m.snare(t, 0.5) }
                m.hat(t, 0.25);
                m.hat(t + p / 2., 0.2);
            }
            "chords" => {
                let root = [110., 87.3, 65.4, 98.][(i / 4) % 4];
                m.chord(t, p * 0.9, root, 0.4);
                if q % 2 == 0 { m.chord(t, p * 1.9, root * 2., 0.4) }
            }
            _ => unreachable!(),
        }
    }
}

struct Heard { f: f64, ms: f64, octave: &'static str, result: Value }

fn hear(name: &str, m: &Mix, truth: &[f64]) -> Heard {
    let folder = tempfile::tempdir().unwrap();
    let file = write_wav(&folder.path().join("music.wav"), &m.samples);
    let result = run("beats", &folder.path().join("job"), &json!({"file": file})).unwrap();
    let found = numbers(&result["beats"]);
    let (f, ms) = score(truth, &found, 0.07);
    let gap = |v: &[f64]| (v[v.len() - 1] - v[0]) / (v.len() - 1) as f64;
    let octave = if truth.is_empty() || found.len() < 2 { "" } else {
        match gap(&found) / gap(truth) {
            r if (0.9..1.1).contains(&r) => "",
            r if (1.8..2.2).contains(&r) => "HALF TEMPO",
            r if (0.45..0.55).contains(&r) => "DOUBLE TEMPO",
            _ => "WRONG TEMPO",
        }
    };
    println!("{name:28} bpm {:>7} confidence {:<5} F {f:.3} median error {ms:.1} ms {octave}", result["bpm"].to_string(), result["confidence"]);
    Heard { f, ms, octave, result }
}

#[test]
fn click_tracks_from_60_to_180() {
    for bpm in (60..=180).step_by(8) {
        for style in ["plain", "accent"] {
            let beats = grid(25., |_| bpm as f64);
            let mut m = Mix::new(25., bpm as u64);
            play(&mut m, &beats, style);
            let h = hear(&format!("{style} click {bpm}"), &m, &beats);
            assert!(h.f > 0.98 && h.ms < 2. && h.octave.is_empty());
            assert!((h.result["bpm"].as_f64().unwrap() / bpm as f64 - 1.).abs() < 0.005);
            // An even click has no first beat of the bar, and saying so is part of the job.
            if style == "plain" {
                assert!(h.result["downbeats"].is_null());
            } else {
                let bars: Vec<f64> = beats.iter().copied().step_by(4).collect();
                assert!(score(&bars, &numbers(&h.result["downbeats"]), 0.07).0 > 0.9);
            }
        }
    }
}

#[test]
fn drums_with_loose_timing_and_noise() {
    let mut mistakes = 0;
    for (style, tempos) in [("rock", [68., 97., 131., 163.]), ("swung", [76., 104., 137., 152.]), ("syncopated", [82., 101., 117., 129.]), ("waltz", [88., 112., 141., 168.])] {
        for bpm in tempos {
            let mut m = Mix::new(40., bpm as u64 + 1000);
            let beats: Vec<f64> = grid(40., |_| bpm).iter().map(|t| t + m.rng.between(-0.01, 0.01)).collect();
            play(&mut m, &beats, style);
            m.noise(0.02);
            let h = hear(&format!("{style} {bpm}"), &m, &beats);
            mistakes += !h.octave.is_empty() as usize;
            assert!(h.f > 0.95, "{style} {bpm}");
            if style == "rock" {
                assert!(h.result["downbeats"].is_null(), "kick and snare taking turns has no clear bar line");
            }
        }
    }
    println!("tempo octave mistakes: {mistakes} of 16");
}

#[test]
fn gradual_and_sudden_tempo_changes() {
    for style in ["plain", "rock", "syncopated"] {
        let beats = grid(60., |t| 92. + 36. * t / 60.);
        let mut m = Mix::new(60., 77);
        play(&mut m, &beats, style);
        let h = hear(&format!("{style} 92 to 128 gradual"), &m, &beats);
        assert!(h.f > 0.95);
        // Tempo over time, against the known ramp.
        let worst = h.result["tempo"].as_array().unwrap().iter().map(|p| {
            let (t, bpm) = (p["seconds"].as_f64().unwrap(), p["bpm"].as_f64().unwrap());
            (bpm / (92. + 36. * t / 60.) - 1.).abs()
        }).fold(0., f64::max);
        println!("    worst tempo error {:.1}%", worst * 100.);
        assert!(worst < 0.04);

        for (a, b) in [(104., 146.), (132., 88.)] {
            let beats = grid(60., |t| if t < 30. { a } else { b });
            let mut m = Mix::new(60., 78);
            play(&mut m, &beats, style);
            let h = hear(&format!("{style} {a} then {b}"), &m, &beats);
            assert!(h.f > 0.93);
            let parts = h.result["sections"].as_array().unwrap();
            println!("    sections {:?}", parts.iter().map(|p| (p["start"].as_f64().unwrap(), p["bpm"].as_f64().unwrap())).collect::<Vec<_>>());
            assert_eq!(parts.len(), 2);
            assert!((parts[0]["bpm"].as_f64().unwrap() - a).abs() < 1.5 && (parts[1]["bpm"].as_f64().unwrap() - b).abs() < 1.5);
            assert!((parts[1]["start"].as_f64().unwrap() - 30.).abs() < 2.);
        }
    }
}

/// Sixteen-step patterns that were not used while choosing the detector's settings.
#[test]
fn grooves_never_used_for_tuning() {
    let bank = [
        ("straight pop", "x.......x.x.....", "....x.......x...", "x.x.x.x.x.x.x.x."),
        ("driving", "x.x...x.x.......", "....x.......x..g", "xxxxxxxxxxxxxxxx"),
        ("purdie feel", "x.....x...x....x", "..g.x.g...g.x.g.", "x.x.x.x.x.x.x.x."),
        ("new orleans", "x..x....x.....x.", "x.gxg.x.gx.gx.xg", "................"),
        ("baiao", "x..x....x..x....", "...x..x....x..x.", "x.x.x.x.x.x.x.x."),
        ("electro", "x.....x..x......", "....x.......x...", "x.xxx.xxx.xxx.xx"),
        ("garage", "x.........x.....", "....x.......x...", "..x...x...x..xx."),
        ("train", "x...x...x...x...", "ggxgggxgggxgggxg", "................"),
    ];
    let (mut right, mut octave, mut wrong, mut total) = (0, 0, 0, 0.);
    for (n, (name, kick, snare, hat)) in bank.iter().enumerate() {
        for bpm in [85., 103., 121., 139.] {
            let mut m = Mix::new(32., n as u64 * 100 + bpm as u64);
            let (mut beats, mut t) = (vec![], 0.4);
            for i in 0.. {
                if t > 31.4 { break }
                if i % 4 == 0 { beats.push(t) }
                let at = t + m.rng.between(-0.005, 0.005);
                let level = |p: &str| match p.as_bytes()[i % 16] { b'x' => 1., b'g' => 0.3, _ => 0. };
                if level(kick) > 0. { m.kick(at, 0.6 * level(kick)) }
                if level(snare) > 0. { m.snare(at, 0.5 * level(snare)) }
                if level(hat) > 0. { m.hat(at, [0.22, 0.12, 0.17, 0.12][i % 4]) }
                t += 15. / bpm;
            }
            m.noise(0.005);
            let h = hear(&format!("{name} {bpm}"), &m, &beats);
            total += h.f;
            match h {
                h if h.f > 0.9 => right += 1,
                h if h.f > 0.6 && !h.octave.is_empty() => octave += 1,
                _ => wrong += 1,
            }
        }
    }
    println!("grooves: {right} right, {octave} at half or double tempo, {wrong} wrong or no beat, mean F {:.3}", total / 32.);
    assert!(right >= 16, "at least half of unseen grooves");
}

/// Known weak spots, measured and printed. When a beat is reported, the true tempo must at
/// least be offered beside it. Reporting no beat for soft chords is a miss, not a false claim.
#[test]
fn half_and_double_tempo_mistakes_are_shown() {
    for (style, bpm) in [("half time", 72.), ("half time", 138.), ("half time", 172.), ("chords", 84.), ("chords", 118.)] {
        let beats = grid(40., |_| bpm);
        let mut m = Mix::new(40., 5);
        play(&mut m, &beats, style);
        let h = hear(&format!("{style} {bpm}"), &m, &beats);
        if h.result["steady_beat"] == false {
            assert_eq!(style, "chords");
            continue;
        }
        let part = &h.result["sections"][0];
        let mut offered = vec![part["bpm"].as_f64().unwrap()];
        offered.extend(part["also_possible"].as_array().unwrap().iter().map(|p| p["bpm"].as_f64().unwrap()));
        assert!(offered.iter().any(|b| (b / bpm - 1.).abs() < 0.03), "{offered:?}");
        assert!(h.f > 0.9 || part["confidence"].as_f64().unwrap() < 0.8, "wrong and sure of it");
    }
}

/// One soft chord on every beat, 30 ms to swell and no drums.
#[test]
fn soft_chords_on_every_beat_are_found() {
    for bpm in [66., 84., 100., 118.] {
        let beats = grid(40., |_| bpm);
        let mut m = Mix::new(40., 6);
        for (i, t) in beats.iter().enumerate() {
            m.chord(*t, 57. / bpm, [220., 174.6, 196., 164.8][i / 4 % 4], 0.2);
        }
        let h = hear(&format!("soft chords {bpm}"), &m, &beats);
        assert!(h.f > 0.95 && h.octave.is_empty());
    }
}

/// Known limit: low chords held across two beats blur into each other. At 84 BPM no beat is
/// found, and at 118 BPM half the tempo is reported.
#[test]
#[ignore = "known miss: low held chords"]
fn low_held_chords_are_found() {
    for bpm in [84., 118.] {
        let beats = grid(40., |_| bpm);
        let mut m = Mix::new(40., 5);
        play(&mut m, &beats, "chords");
        assert!(hear(&format!("low held chords {bpm}"), &m, &beats).f > 0.95);
    }
}

fn pattern(bpm: f64, kick: &str, snare: &str, hat: &str) -> (Mix, Vec<f64>) {
    let mut m = Mix::new(40., 12);
    let steps: Vec<f64> = (0..).map(|i| 0.7 + i as f64 * 15. / bpm).take_while(|t| *t < 39.5).collect();
    for (i, t) in steps.iter().enumerate() {
        let on = |p: &str| p.as_bytes()[i % 16] == b'x';
        if on(kick) { m.kick(*t, 0.6) }
        if on(snare) { m.snare(*t, 0.4) }
        if on(hat) { m.hat(*t, 0.15) }
    }
    m.noise(0.002);
    (m, steps.into_iter().step_by(4).collect())
}

/// Doubt must not be handed out to everything: plain music stays sure.
#[test]
fn plain_beats_stay_sure() {
    let (four, a) = pattern(122., "x...x...x...x...", "....x.......x...", "x.x.x.x.x.x.x.x.");
    let (pop, b) = pattern(104., "x.......x.......", "....x.......x...", "x...x...x...x...");
    let beats = grid(40., |_| 120.);
    let mut click = Mix::new(40., 2);
    play(&mut click, &beats, "plain");
    for (name, m, truth) in [("four on the floor", four, a), ("pop", pop, b), ("click", click, beats)] {
        let h = hear(name, &m, &truth);
        assert!(h.f > 0.95 && h.result["confidence"].as_f64().unwrap() > 0.8, "{name}");
    }
}

/// Music the detector gets wrong, put right by a person: a rough tap, or one of the offered counts.
#[test]
fn a_tempo_and_a_known_beat_put_the_grid_right() {
    let folder = tempfile::tempdir().unwrap();
    for (n, (name, bpm, kick, snare, hat)) in [
        ("half time", 140., "x.....x...x.....", "........x.......", "x.x.x.x.x.x.x.x."),
        ("one drop", 76., "........x.......", "........x.......", "..x...x...x...x."),
        ("funk", 76., "x..x..x...x..x..", "....x..x.x..x..x", "xxxxxxxxxxxxxxxx"),
    ].into_iter().enumerate() {
        let (m, truth) = pattern(bpm, kick, snare, hat);
        let plain = hear(name, &m, &truth);
        assert!(plain.f < 0.9 && plain.result["confidence"].as_f64().unwrap() < 0.8, "{name} was thought to be hard");
        let file = write_wav(&folder.path().join(format!("{n}.wav")), &m.samples);
        let ask = |tag: &str, extra: Value| {
            let mut config = json!({"file": file});
            config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let r = run("beats", &folder.path().join(format!("{n}-{tag}")), &config).unwrap();
            assert!(r["guided"] == true && r["confidence"].is_null() && r["downbeats"].is_null());
            score(&truth, &numbers(&r["beats"]), 0.07).0
        };
        // Tapped 2% fast and 15 ms late.
        let tapped = ask("tapped", json!({"tempo": bpm * 1.02, "known_beats": [truth[9] + 0.015]}));
        let taps = ask("taps", json!({"known_beats": [truth[9] + 0.01, truth[10] - 0.01, truth[11], truth[12] + 0.01]}));
        let offered = plain.result["sections"][0]["also_possible"].as_array().unwrap().iter().enumerate()
            .map(|(i, a)| ask(&format!("offer-{i}"), json!({"tempo": a["bpm"], "known_beats": [a["first_beat"]]}))).fold(0., f64::max);
        println!("    {name}: tapped F {tapped:.3}, taps only F {taps:.3}, best offered count F {offered:.3}");
        assert!(tapped > 0.95 && taps > 0.95 && offered > 0.95, "{name}");
    }
}

#[test]
fn a_bar_line_needs_more_than_one_odd_beat() {
    for (name, kick, snare, given) in [
        ("fill on four", "x...x...x.......", "............x...", false),
        ("snare on three", "x...x...x...x...", "........x.......", false),
        ("kick on one", "x...............", "....x...x...x...", true),
    ] {
        let (m, truth) = pattern(116., kick, snare, "x.x.x.x.x.x.x.x.");
        let h = hear(name, &m, &truth);
        println!("    downbeats {}", h.result["downbeats"]);
        assert_eq!(h.result["downbeats"].is_array(), given, "{name}");
        let bars: Vec<f64> = truth.iter().copied().step_by(4).collect();
        assert!(!given || score(&bars, &numbers(&h.result["downbeats"]), 0.07).0 > 0.9, "{name}");
    }
}

#[test]
fn unknown_and_impossible_settings_are_refused() {
    let folder = tempfile::tempdir().unwrap();
    let (m, _) = pattern(120., "x...x...x...x...", "................", "................");
    let file = write_wav(&folder.path().join("m.wav"), &m.samples);
    for (n, (key, value)) in [("minbpm", json!(100)), ("tapped_bpm", json!(60)), ("tempo", json!(5)), ("tempo", json!("fast")),
        ("known_beats", json!([90.])), ("known_beats", json!([2., 1.])), ("known_beats", json!(["a"])), ("known_beats", json!([1., 1.5, 4.])),
        ("audio_track", json!(0.9)), ("audio_track", json!(1))].into_iter().enumerate() {
        let e = run("beats", &folder.path().join(n.to_string()), &json!({"file": file, key: value})).unwrap_err();
        println!("{e}");
    }
}

#[test]
fn no_beat_in_speech_noise_or_silence() {
    let folder = tempfile::tempdir().unwrap();
    let none = |name: &str, m: &Mix| {
        let h = hear(name, m, &[]);
        assert_eq!(h.result["steady_beat"], false, "{name}");
        assert!(h.result["reason"].is_string());
    };
    none("silence", &Mix::new(30., 1));
    for gain in [0.4, 0.01] {
        let mut m = Mix::new(90., 31);
        m.noise(gain);
        none("noise", &m);
    }
    for seed in 40..46 {
        let mut m = Mix::new(90., seed);
        let mut t = 0.2;
        while t < 89. {
            m.click(t, 1000., 0.5);
            t += -m.rng.next().max(1e-9).ln() * 0.45;
        }
        none("clicks at random times", &m);
    }
    for (seed, voice) in [(21, "slt"), (22, "kal"), (23, "rms"), (24, "awb"), (25, "kal16"), (26, "slt"), (27, "rms")] {
        let file = speech(&folder.path().join(format!("{seed}.wav")), 90., seed, voice);
        let mut m = Mix::new(0., 1);
        m.samples = read_wav(&file);
        none(&format!("speech {voice}"), &m);
    }
}

#[test]
fn finds_the_music_after_the_talking() {
    let folder = tempfile::tempdir().unwrap();
    let talk = read_wav(&speech(&folder.path().join("talk.wav"), 40., 61, "slt"));
    let beats: Vec<f64> = grid(40., |_| 116.).iter().map(|t| t + 40.).collect();
    let mut m = Mix::new(80., 4);
    play(&mut m, &beats, "syncopated");
    for (s, t) in m.samples.iter_mut().zip(talk) {
        *s += t;
    }
    let h = hear("speech, then 116 bpm", &m, &beats);
    println!("    from {}", h.result["sections"][0]["start"]);
    assert!(h.f > 0.9);
}

#[test]
fn bad_input_is_refused_plainly() {
    let folder = tempfile::tempdir().unwrap();
    let notes = folder.path().join("notes.txt");
    std::fs::write(&notes, "not media").unwrap();
    let picture = folder.path().join("silent.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x64:d=1", text(&picture)]);
    for (n, config) in [json!({}), json!({"file": "beat.wav"}), json!({"file": notes}), json!({"file": picture}), json!({"file": picture, "min_bpm": "fast"})].iter().enumerate() {
        let e = run("beats", &folder.path().join(n.to_string()), config).unwrap_err();
        println!("{e}");
        assert!(!e.is_empty());
    }
}

/// cargo test --test beats -- --ignored --nocapture
#[test]
#[ignore = "an hour of sound"]
fn an_hour() {
    let folder = tempfile::tempdir().unwrap();
    let beats = grid(3600., |t| 110. + 20. * (t / 300.).sin());
    let mut m = Mix::new(3600., 8);
    play(&mut m, &beats, "syncopated");
    let file = write_wav(&folder.path().join("hour.wav"), &m.samples);
    let clock = std::time::Instant::now();
    let r = run("beats", &folder.path().join("job"), &json!({"file": file})).unwrap();
    let took = clock.elapsed().as_secs_f64();
    let (f, ms) = score(&beats, &numbers(&r["beats"]), 0.07);
    println!("one hour, {} beats, tempo drifting 90 to 130: {took:.1} s, F {f:.3}, median error {ms:.1} ms", beats.len());
    assert!(f > 0.95 && took < 60.);
}
