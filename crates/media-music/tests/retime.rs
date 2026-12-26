mod common;
use common::*;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, process::Command, time::Instant};

const FORM: &str = "iababcbo.";

/// What another engine would send: beats rounded to the millisecond and a little off.
fn list(s: &Song, off: f64, seed: u64) -> (Vec<f64>, Vec<f64>) {
    let mut r = Random(seed);
    let beats: Vec<f64> = s.beats.iter().map(|b| ((b + r.within(off)) * 1000.).round() / 1000.).collect();
    let downs = beats.iter().step_by(4).copied().collect();
    (beats, downs)
}

struct Measured { beats: usize, worst_ms: f64, unknown: usize, transitions: usize }

/// Judge a finished file by its sound alone.
fn judge(out: &Path, s: &Song, speed: f64, tempo: impl Fn(f64) -> f64) -> Measured {
    let x = samples(out);
    let found = beats(&x);
    let mut worst = 0f64;
    for w in found.windows(2) {
        let gap = (w[1].0 - w[0].0) * speed;
        worst = worst.max((gap - 60. / tempo(w[0].0)).abs());
    }
    assert_eq!(found.len() % 4, 1, "whole bars and the last chord");
    let heard: Vec<usize> = found.chunks(4).filter(|c| c.len() == 4).map(|c| chord(&x, c[0].0, c[3].0, speed)).collect();
    let known: HashSet<(usize, usize)> = s.chords.windows(2).map(|w| (w[0], w[1])).collect();
    let unknown = heard.windows(2).filter(|w| !known.contains(&(w[0], w[1]))).count();
    Measured { beats: found.len(), worst_ms: worst * 1000., unknown, transitions: heard.len() - 1 }
}

fn print(name: &str, r: &Value, m: &Measured, took: f64) {
    println!("{name}: {:.3} s, error {} s, speed {}%, {} joins, whole phrases {}, beats {} (list {}), worst gap error {:.2} ms (engine {}), new chord changes {}/{}, jump {} vs usual {} / largest {}, attempts {}, {took:.2} s",
        r["seconds"], r["length_error_seconds"], r["speed_change_percent"], r["joins"].as_array().unwrap().len(), r["whole_phrases"], m.beats,
        r["beats"].as_array().unwrap().len(), m.worst_ms, r["largest_beat_error_ms"], m.unknown, m.transitions, r["largest_join_jump"],
        r["ordinary_bar_jump"]["usual"], r["ordinary_bar_jump"]["largest"], r["attempts"]);
}

#[test]
fn the_independent_checks_work_on_the_source() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let s = song(FORM, |_| 120., 5);
    s.save(&f);
    let m = judge(&f, &s, 1., |_| 120.);
    assert_eq!((m.beats, m.unknown), (s.beats.len(), 0));
    assert!(m.worst_ms < 0.1, "{}", m.worst_ms);
    let x = samples(&f);
    let b = beats(&x);
    let heard: Vec<usize> = b.chunks(4).filter(|c| c.len() == 4).map(|c| chord(&x, c[0].0, c[3].0, 1.)).collect();
    assert_eq!(heard, s.chords[..heard.len()]);
}

/// Several lengths of one song, with the beat list up to `off` seconds wrong.
fn fits_several_lengths(name: &str, bpm: f64, off: f64) {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join(format!("{bpm}.wav"));
    let s = song(FORM, |_| bpm, 5);
    s.save(&f);
    let before = std::fs::read(&f).unwrap();
    let (beats, downs) = list(&s, off, 9);
    println!("{name}: source {:.2} s", s.seconds());
    let mut made = 0;
    for target in [30., 45., 60., 75., 90., 120., 200.] {
        let begun = Instant::now();
        let r = job("retime", &d.path().join(format!("{bpm}-{target}")), json!({"file": f, "beats": beats, "downbeats": downs, "seconds": target}));
        if r["error"].is_string() {
            println!("{name} to {target}: refused: {}", r["error"]);
            assert!(r["error"].as_str().unwrap().contains("that work"), "{r}");
            continue;
        }
        let took = begun.elapsed().as_secs_f64();
        made += 1;
        let speed = 1. + r["speed_change_percent"].as_f64().unwrap() / 100.;
        let m = judge(r["output"].as_str().unwrap().as_ref(), &s, speed, |_| bpm);
        print(&format!("{name} to {target}"), &r, &m, took);
        let real = samples(r["output"].as_str().unwrap().as_ref())[0].len() as f64 / RATE;
        assert!((real - target).abs() <= 0.53, "{real}");
        assert!((speed - 1.).abs() <= 0.00501);
        assert_eq!(m.beats, r["beats"].as_array().unwrap().len(), "a beat was dropped or doubled");
        assert!(m.worst_ms < 5., "{}", m.worst_ms);
        assert_eq!(m.unknown, 0, "a chord change the song never makes");
        assert!(r["largest_join_jump"].as_f64() <= r["ordinary_bar_jump"]["largest"].as_f64().map(|v| v * 1.1));
    }
    assert!(made >= 5, "{made}");
    assert_eq!(before, std::fs::read(&f).unwrap());
}
#[test]
fn fits_120_bpm() { fits_several_lengths("120", 120., 0.) }
#[test]
fn fits_97_bpm_with_beats_8_ms_off() { fits_several_lengths("97.3, beats 8 ms off", 97.3, 0.008) }
#[test]
fn fits_128_bpm_with_beats_15_ms_off() { fits_several_lengths("128, beats 15 ms off", 128., 0.015) }
#[test]
fn fits_174_bpm_with_beats_8_ms_off() { fits_several_lengths("174, beats 8 ms off", 174., 0.008) }

#[test]
fn follows_a_drifting_tempo() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("drift.wav");
    let tempo = |t: f64| 116. + 5. * (t / 15.).sin();
    let s = song(FORM, tempo, 12);
    s.save(&f);
    let (beats_, downs) = list(&s, 0.004, 3);
    let mut made = 0;
    for target in [40., 60., 75., 90., 110., 150.] {
        let r = job("retime", &d.path().join(format!("{target}")), json!({"file": f, "beats": beats_, "downbeats": downs, "seconds": target}));
        if r["error"].is_string() { println!("drift {target}: {}", r["error"]); continue }
        made += 1;
        let x = samples(r["output"].as_str().unwrap().as_ref());
        let found = beats(&x);
        assert_eq!(found.len(), r["beats"].as_array().unwrap().len());
        // No gap may leave the range of gaps the player really made, and none may jump from its neighbour.
        let gaps: Vec<f64> = found.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let worst = gaps.windows(2).map(|w| (w[1] / w[0] - 1.).abs()).fold(0., f64::max);
        println!("drift {target}: {} s, joins {}, largest change of tempo from beat to beat {:.2}%, engine beat error {} ms", r["seconds"], r["joins"].as_array().unwrap().len(), worst * 100., r["largest_beat_error_ms"]);
        assert!(worst < 0.03);
        assert!(gaps.iter().all(|g| (60. / 121.7..=60. / 110.3).contains(g)));
    }
    assert!(made >= 4, "{made}");
}

#[test]
fn keeps_the_opening_and_the_real_ending_and_adds_no_click() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let s = song(FORM, |_| 120., 21);
    s.save(&f);
    let (b, downs) = list(&s, 0.006, 4);
    let r = job("retime", &d.path().join("out"), json!({"file": f, "beats": b, "downbeats": downs, "seconds": 61, "max_speed_change_percent": 0, "tolerance_seconds": 1.5}));
    assert!(r["error"].is_null(), "{r}");
    let (x, y) = (samples(&f), samples(r["output"].as_str().unwrap().as_ref()));
    let n = (8. * RATE) as usize;
    for c in 0..2 {
        assert_eq!(x[c][..n], y[c][..n], "opening");
        assert_eq!(x[c][x[c].len() - n..], y[c][y[c].len() - n..], "ending");
    }
    // Around each join, no corner sharper than the same moment of other bars has.
    let joins: Vec<f64> = r["joins"].as_array().unwrap().iter().map(|j| j["at"].as_f64().unwrap()).collect();
    let downs: Vec<f64> = r["downbeats"].as_array().unwrap().iter().map(|t| t.as_f64().unwrap()).collect();
    let usual = downs.iter().skip(1).filter(|t| !joins.contains(t)).map(|t| corner(&y, t - 0.09, t - 0.012)).fold(0., f64::max);
    let ours = joins.iter().map(|t| corner(&y, t - 0.09, t - 0.012)).fold(0., f64::max);
    // The same joins cut hard, 30 ms early, to show that the measure hears a click.
    let mut hard = 0f64;
    for j in r["joins"].as_array().unwrap() {
        let at = |k: &str| ((j[k].as_f64().unwrap() - 0.03) * RATE) as usize;
        let (p, q) = (at("source_from"), at("source_to"));
        let cut = [0, 1].map(|c| [&x[c][p - 4000..p], &x[c][q..q + 800]].concat());
        hard = hard.max(corner(&cut, 3980. / RATE, 4020. / RATE));
    }
    println!("sharpest corner before a downbeat: ordinary bars {usual:.5}, our joins {ours:.5}, hard cuts {hard:.5}");
    assert!(!joins.is_empty() && ours <= usual * 1.05 && hard > 3. * usual);
    assert!(!d.path().join("out/decoded.tmp").exists());
}

#[test]
fn refuses_music_that_never_repeats_and_names_lengths_that_work() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("w.wav");
    let s = wandering(24, 8);
    s.save(&f);
    let (b, downs) = list(&s, 0., 4);
    let ask = |n: &str, extra: Value| {
        let mut c = json!({"file": f, "beats": b, "downbeats": downs, "seconds": 30});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        job("retime", &d.path().join(n), c)
    };
    let r = ask("a", json!({}));
    println!("wandering {:.1} s to 30 s: {r}", s.seconds());
    assert!(r["error"].as_str().unwrap().contains("that works"), "{r}");
    // A person may still force the join, and is told how it measured.
    let forced = ask("b", json!({"seconds": null, "joins": [{"from": 20, "to": 40}]}));
    println!("forced: {} {} notes {}", forced["joins"], forced["ordinary_bar_jump"], forced["notes"]);
    assert!(forced["joins"][0]["difference"].as_f64().unwrap() > 0.3);
    assert_eq!(forced["clean"], false);
}

#[test]
fn a_length_named_in_a_refusal_really_works() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let s = song("iabo.", |_| 90., 5);
    s.save(&f);
    let (b, downs) = list(&s, 0.005, 4);
    let set = |t: f64| json!({"file": f, "beats": b, "downbeats": downs, "seconds": t, "tolerance_seconds": 0.05, "whole_phrases_only": true});
    let r = job("retime", &d.path().join("x"), set(s.seconds() + 5.));
    let text = r["error"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    println!("{text}");
    let named: Vec<f64> = text.split(" s").filter_map(|p| p.rsplit(' ').next()?.parse().ok()).skip(1).collect();
    assert!(!named.is_empty());
    for (i, t) in named.iter().enumerate() {
        let r = job("retime", &d.path().join(format!("{i}")), set(*t));
        assert!(r["error"].is_null(), "{t}: {r}");
    }
    let r = job("lengths", &d.path().join("l"), json!({"file": f, "beats": b, "downbeats": downs}));
    println!("lengths of a {:.1} s track: {:?}", s.seconds(), r["lengths"].as_array().unwrap().iter().map(|l| l["seconds"].as_f64().unwrap()).collect::<Vec<_>>());
    assert!(r["lengths"].as_array().unwrap().iter().any(|l| (l["seconds"].as_f64().unwrap() - s.seconds()).abs() < 0.01 && l["joins"] == 0));
}

#[test]
fn leaves_out_a_part_you_do_not_want() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let s = song(FORM, |_| 120., 5);
    s.save(&f);
    let (b, downs) = list(&s, 0., 4);
    // The bridge is the only place with chord 2.
    let bridge = s.chords.iter().position(|c| *c == 2).unwrap();
    let r = job("retime", &d.path().join("x"), json!({"file": f, "beats": b, "downbeats": downs, "seconds": 70, "tolerance_seconds": 1.5,
        "avoid": [{"start": s.downs[bridge], "end": s.downs[bridge + 8]}]}));
    assert!(r["error"].is_null(), "{r}");
    let speed = 1. + r["speed_change_percent"].as_f64().unwrap() / 100.;
    let x = samples(r["output"].as_str().unwrap().as_ref());
    let found = beats(&x);
    let heard: Vec<usize> = found.chunks(4).filter(|c| c.len() == 4).map(|c| chord(&x, c[0].0, c[3].0, speed)).collect();
    assert!(!heard.contains(&2), "{heard:?}");
    let r = job("retime", &d.path().join("y"), json!({"file": f, "beats": b, "downbeats": downs, "seconds": 70, "avoid": [{"start": 0, "end": 3}]}));
    assert!(r["error"].as_str().unwrap().contains("start or the ending"));
}

#[test]
fn reads_a_compressed_video_and_a_mono_track() {
    let d = tempfile::tempdir().unwrap();
    let (f, v, m) = (d.path().join("a.wav"), d.path().join("a ü.mp4"), d.path().join("m.mp3"));
    let s = song(FORM, |_| 120., 5);
    s.save(&f);
    let p = f.to_str().unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x36:r=5", "-i", p, "-shortest", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-b:a", "160k", "-ar", "48000"], &v);
    ffmpeg(&["-i", p, "-ac", "1", "-b:a", "128k"], &m);
    let (b, downs) = list(&s, 0.004, 4);
    for (n, file) in [&v, &m].iter().enumerate() {
        assert_eq!(beats(&samples(file)).len(), s.beats.len(), "the detector must read the compressed source");
        let r = job("retime", &d.path().join(format!("{n}")), json!({"file": file, "beats": b, "downbeats": downs, "seconds": 60}));
        assert!(r["error"].is_null(), "{r}");
        let speed = 1. + r["speed_change_percent"].as_f64().unwrap() / 100.;
        let k = judge(r["output"].as_str().unwrap().as_ref(), &s, speed, |_| 120.);
        print(if n == 0 { "aac in mp4" } else { "mono mp3" }, &r, &k, 0.);
        assert!(k.worst_ms < 5. && k.unknown == 0, "{}", k.worst_ms);
    }
}

/// Writes a song for a check with another beat engine: MUSIC_FIXTURE=path cargo test -- --ignored song_file
#[test]
#[ignore]
fn song_file() {
    if let Ok(f) = std::env::var("MUSIC_FIXTURE") { song(FORM, |_| 120., 5).save(f.as_ref()) }
}

#[test]
fn plain_errors() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let s = song("iao.", |_| 120., 5);
    s.save(&f);
    let (b, downs) = list(&s, 0., 4);
    let fails = [
        (json!({"file": f, "beats": b, "downbeats": downs}), "length you need"),
        (json!({"file": f, "beats": b, "downbeats": downs, "seconds": "long"}), "seconds must be"),
        (json!({"file": f, "beats": [], "seconds": 30}), "No steady beat"),
        (json!({"file": f, "beats": [3, 2, 1], "seconds": 30}), "in order"),
        (json!({"file": f, "beats": b, "downbeats": [1.1], "seconds": 30}), "not one of the beats"),
        (json!({"file": f, "beats": b[..9], "seconds": 30}), "fewer than six bars"),
        (json!({"file": f, "seconds": 30}), "not a plain click track"),
        (json!({"file": f, "beats": b.iter().map(|x| x + 90.).collect::<Vec<_>>(), "seconds": 30}), "past the end"),
        (json!({"file": f, "beats": b, "seconds": 30, "crossfade_ms": 4000}), "crossfade_ms must be"),
        (json!({"file": f, "beats": b, "seconds": 30, "audio_track": 2}), "no such audio track"),
        (json!({"file": f, "beats": b, "seconds": 30, "audio_track": 0.9}), "audio_track must be a whole number"),
        (json!({"file": f, "beats": b, "seconds": 30, "max_joins": 0.9}), "max_joins must be a whole number"),
        (json!({"file": d.path().join("none.wav"), "beats": b, "seconds": 30}), "existing local media"),
    ];
    for (i, (c, want)) in fails.into_iter().enumerate() {
        let r = job("retime", &d.path().join(format!("{i}")), c);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(want)), "{want}: {r}");
        assert!(!d.path().join(format!("{i}/decoded.tmp")).exists());
    }
    // Beats almost no time apart ask for more steps than any whole number holds.
    let r = job("lengths", &d.path().join("tiny"), json!({"file": f, "beats": (1..199).map(|i| i as f64 * 1e-18).collect::<Vec<_>>()}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("too long for one pass")), "{r}");
}

fn repeating(d: &std::path::Path) -> (std::path::PathBuf, Song) {
    let f = d.join("song.wav");
    let s = song("iababo.", |_| 120., 5);
    s.save(&f);
    (f, s)
}

#[test]
fn music_with_opposite_channels_is_still_heard() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let mut s = wandering(24, 8);
    s.save(&f);
    let plain = job("retime", &d.path().join("plain"), json!({"file": f, "beats": s.beats, "downbeats": s.downs, "seconds": 31.7}));
    assert!(plain["error"].is_string(), "no bar comes back, so this is refused: {plain}");
    s.right = s.left.iter().map(|v| -v).collect();
    s.save(&f);
    let r = job("retime", &d.path().join("opposite"), json!({"file": f, "beats": s.beats, "downbeats": s.downs, "seconds": 31.7}));
    assert!(r["error"].is_string() || r["clean"] == false, "clean {} with joins {}", r["clean"], r["joins"]);
    assert_eq!(r["error"], plain["error"], "the same answer as for normal stereo");
    // Music that does repeat gets the same joins, matched in phase just as well.
    let mut s = song("iababo.", |_| 120., 5);
    s.right = s.left.clone();
    s.save(&f);
    let ask = |name: &str, s: &Song| job("retime", &d.path().join(name), json!({"file": f, "beats": s.beats, "downbeats": s.downs, "seconds": 60}));
    let same = ask("same", &s);
    s.right = s.left.iter().map(|v| -v).collect();
    s.save(&f);
    let other = ask("other", &s);
    assert!(!same["joins"].as_array().unwrap().is_empty(), "{same}");
    assert_eq!(same["joins"], other["joins"]);
}

#[test]
fn an_avoided_opening_before_the_first_beat_is_not_played_silently() {
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    // The first beat found is the fifth bar: everything before it is an opening without beats.
    let (beats, downs) = (&s.beats[16..], &s.downs[4..]);
    let r = job("retime", &d.path().join("a"), json!({"file": f, "beats": beats, "downbeats": downs, "seconds": s.seconds(),
        "avoid": [{"start": 0, "end": 6}]}));
    assert!(r["error"].is_string(), "asked to avoid 0-6 s, but it plays {} with notes {}", r["sections"][0], r["notes"]);
}

#[test]
fn hand_made_joins_do_not_ignore_avoid() {
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    let r = job("retime", &d.path().join("a"), json!({"file": f, "beats": s.beats, "downbeats": s.downs,
        "joins": [{"from": s.downs[8], "to": s.downs[24]}], "avoid": [{"start": s.downs[26], "end": s.downs[28]}]}));
    let said = r["notes"].as_array().is_some_and(|n| n.iter().any(|t| t.as_str().unwrap().contains("avoid")));
    assert!(r["error"].is_string() || said, "the avoided bars play and nothing says so: {} {}", r["sections"], r["notes"]);
    assert_eq!(r["clean"], false);
    let r = job("retime", &d.path().join("b"), json!({"file": f, "beats": s.beats, "downbeats": s.downs,
        "joins": [{"from": s.downs[8], "to": s.downs[24]}], "avoid": [{"start": s.downs[10], "end": s.downs[20]}]}));
    assert_eq!((&r["clean"], &r["notes"]), (&json!(true), &json!([])), "a part the joins leave out needs no note");
}

#[test]
fn a_refusal_does_not_say_that_nothing_works() {
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    let ask = |n: &str, t: f64| job("retime", &d.path().join(n), json!({"file": f, "beats": s.beats, "downbeats": s.downs, "seconds": t, "max_joins": 0}));
    assert!(ask("whole", s.seconds())["error"].is_null(), "the track's own length always works");
    let r = ask("short", 10.);
    assert!(!r["error"].as_str().unwrap().contains("No other length works"), "{r}");
}

#[test]
fn a_refusal_does_not_name_the_length_it_refuses() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.wav");
    let s = song("iababo.", |_| 104., 5);
    s.save(&f);
    let ask = |n: String, t: f64| job("retime", &d.path().join(n), json!({"file": f, "beats": s.beats, "downbeats": s.downs, "seconds": t,
        "max_speed_change_percent": 0, "tolerance_seconds": 0.01}));
    let text = |v: &Value| v["error"].as_str().unwrap_or("").to_string();
    let named = |t: &str| -> Vec<f64> { t.split(" s").filter_map(|p| p.rsplit(' ').next()?.parse().ok()).skip(1).collect() };
    let first = text(&ask("first".into(), 50.));
    for t in named(&first) {
        let again = text(&ask(format!("{t}"), t));
        assert!(again.is_empty(), "{first} Then: {again}");
    }
}

#[test]
fn surround_music_keeps_its_channels() {
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    // Front left and right, and quieter copies of each in the other speakers.
    for (n, layout, pan) in [(4, "quad", "BL=0.5*c0|BR=0.25*c1"), (3, "3.0", "FC=0.5*c0"), (4, "4.0", "FC=0.5*c0|BC=0.25*c1"),
        (6, "5.1(side)", "FC=0.5*c0|LFE=0.1*c0|SL=0.4*c0|SR=0.25*c1")] {
        let wide = d.path().join(format!("{layout}.wav"));
        ffmpeg(&["-i", f.to_str().unwrap(), "-af", &format!("pan={layout}|FL=c0|FR=c1|{pan}")], &wide);
        let r = job("retime", &d.path().join(layout), json!({"file": wide, "beats": s.beats, "downbeats": s.downs, "joins": []}));
        let peak = |file: &str, channel: usize| {
            let o = Command::new("ffmpeg").args(["-v", "error", "-i", file, "-f", "f32le", "-"]).output().unwrap().stdout;
            o.chunks_exact(4 * n).map(|c| f32::from_le_bytes(c[channel * 4..][..4].try_into().unwrap()).abs()).fold(0f32, f32::max)
        };
        let output = r["output"].as_str().unwrap_or_else(|| panic!("{r}"));
        let (before, after): (Vec<f32>, Vec<f32>) = (0..n).map(|c| (peak(wide.to_str().unwrap(), c), peak(output, c))).unzip();
        assert!(before.iter().zip(&after).all(|(a, b)| (a - b).abs() < 0.001), "{layout}: channel peaks went from {before:?} to {after:?}");
        let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=channel_layout", "-of", "csv=p=0", output]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim().trim_matches('"'), layout);
    }
}

#[test]
fn a_loud_float_master_is_not_clipped_without_a_word() {
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    let hot = d.path().join("hot.wav");
    ffmpeg(&["-i", f.to_str().unwrap(), "-af", "volume=4:precision=float", "-c:a", "pcm_f32le"], &hot);
    let over = |file: &std::path::Path, least: f64| samples(file).iter().flatten().filter(|v| v.abs() >= least).count();
    let r = job("retime", &d.path().join("a"), json!({"file": hot, "beats": s.beats, "downbeats": s.downs, "joins": []}));
    let output = r["output"].as_str().unwrap_or_else(|| panic!("{r}"));
    let (above, flat) = (over(&hot, 1.0001), over(output.as_ref(), 0.99999));
    assert!(above > 0 && (flat == 0 || r["notes"] != json!([])), "{above} samples above full scale were cut flat ({flat} in the result), notes {}", r["notes"]);
    let (x, y) = (samples(&hot), samples(output.as_ref()));
    assert_eq!(x[0].len(), y[0].len());
    let worst = x.iter().flatten().zip(y.iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0., f64::max);
    println!("loud master: peak {}, largest change of a sample {worst:e}, notes {}", r["peak"], r["notes"]);
    assert!(worst < 1e-6 && r["notes"][0].as_str().unwrap().contains("above full scale"));
    let r = job("retime", &d.path().join("b"), json!({"file": f, "beats": s.beats, "downbeats": s.downs, "joins": []}));
    assert_eq!(r["notes"], json!([]), "music of an ordinary level gets no note");
}

#[cfg(windows)]
#[test]
fn a_killed_job_leaves_nothing_in_the_way() {
    use std::{io::Write, process::Stdio, thread::sleep, time::Duration};
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    let config = json!({"file": f, "beats": s.beats, "downbeats": s.downs, "seconds": 60});
    let (out, temp) = (d.path().join("a"), d.path().join("a/decoded.tmp"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-music")).arg("retime").arg(&out).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let begun = Instant::now();
    while !temp.exists() {
        assert!(child.try_wait().unwrap().is_none() && begun.elapsed().as_secs() < 60, "the job never got as far as its temporary file");
        sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let begun = Instant::now();
    while temp.exists() && begun.elapsed().as_secs() < 10 { sleep(Duration::from_millis(20)) }
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    let r = job("retime", &out, config);
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn files_already_in_the_job_folder_are_kept_and_named() {
    let d = tempfile::tempdir().unwrap();
    let (f, s) = repeating(d.path());
    for name in ["music.wav", "decoded.tmp"] {
        let out = d.path().join(name.replace('.', "-"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join(name), "mine").unwrap();
        let r = job("retime", &out, json!({"file": f, "beats": s.beats, "downbeats": s.downs, "joins": []}));
        let text = r["error"].as_str().unwrap();
        assert!(text.contains(name) && text.ends_with("Use a new folder.") && !text.contains("os error"), "{text}");
        assert_eq!(std::fs::read_to_string(out.join(name)).unwrap(), "mine");
    }
}

/// Run alone in release: cargo test --release --test retime -- --ignored --nocapture
#[test]
#[ignore]
fn speed_on_long_music() {
    let d = tempfile::tempdir().unwrap();
    for (name, form, targets) in [("4 min", "iabab cb abab cb o.", vec![60., 600.]), ("30 min", &*format!("i{}o.", "ababcb".repeat(19)), vec![60., 900., 3600.])] {
        let f = d.path().join(format!("{name}.wav"));
        let s = song(&form.replace(' ', ""), |t| 120. + 2. * (t / 40.).sin(), 5);
        s.save(&f);
        let (b, downs) = list(&s, 0.003, 4);
        for t in targets {
            let begun = Instant::now();
            let r = job("retime", &d.path().join(format!("{name}{t}")), json!({"file": f, "beats": b, "downbeats": downs, "seconds": t}));
            println!("{name} ({:.0} s) to {t}: {:.2} s, {} {} joins {}", s.seconds(), begun.elapsed().as_secs_f64(), r["seconds"], r["error"], r["joins"].as_array().map_or(0, |j| j.len()));
            assert!(r["error"].is_null());
        }
    }
}
