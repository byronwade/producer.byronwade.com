//! Recordings with more than one sound track: a person is asked, what is left out is said, and nobody is cut by default.
mod common;
use common::*;
use media_core::ff;
use media_flow::{catalog, recipe};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, sync::LazyLock, time::Instant};

const HOST: &str = "lt(t,5)+between(t,7,13)+gt(t,17)";
const GUEST: &str = "between(t,13.8,16.2)";
const LOW: &str = "lowpass=500,lowpass=500";
/// Below the top that AAC takes away, so levels can be compared.
const HIGH: &str = "highpass=2500,highpass=2500,lowpass=8000,lowpass=8000";

/// Noise in one band while `when` holds. The band tells later who is talking.
fn voice(band: &str, when: &str, seconds: f64) -> String {
    let loud = if band == LOW { 12 } else { 0 };
    format!("anoisesrc=r=48000:d={seconds}:a=0.15:seed=7,{band},volume={loud}dB,asetnsamples=480,volume='if({when},1,0)':eval=frame")
}

/// A small video with one sound track for each lavfi source, and tags such as "title=Guest".
fn film(to: &Path, seconds: f64, sounds: &[(&str, &[&str])]) {
    ff::ffmpeg(|c| {
        c.args(["-f", "lavfi", "-i", &format!("testsrc2=s=160x90:r=25:d={seconds}")]);
        for (s, _) in sounds {
            c.args(["-f", "lavfi", "-i", s]);
        }
        c.args(["-map", "0:v"]);
        for (i, (_, tags)) in sounds.iter().enumerate() {
            c.args(["-map", &format!("{}:a", i + 1)]);
            for t in *tags {
                c.args([&format!("-metadata:s:a:{i}"), *t]);
            }
        }
        c.args(["-c:v", "mpeg4", "-g", "25", "-c:a", "flac"]).arg(to);
    }).unwrap();
}

/// Loudness of one band of the first channel in steps of 10 ms, measured apart from everything the workflow uses.
fn band(file: &Path, track: usize, filter: &str) -> Vec<f64> {
    let raw = file.with_extension(format!("{track}-{}.f32", filter.len()));
    ff::ffmpeg(|c| {
        c.arg("-i").arg(file).args(["-map", &format!("0:a:{track}"), "-af", &format!("aresample=48000:async=1:first_pts=0,pan=mono|c0=c0,{filter}"), "-f", "f32le"]).arg(&raw);
    }).unwrap();
    let bytes = fs::read(&raw).unwrap();
    fs::remove_file(raw).unwrap();
    let samples: Vec<f64> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64).collect();
    samples.chunks(480).map(|w| (w.iter().map(|x| x * x).sum::<f64>() / w.len() as f64).sqrt()).collect()
}

/// Where a band can be heard: seconds in all, the first moment and the last.
fn heard(levels: &[f64]) -> (f64, f64, f64) {
    let on: Vec<usize> = (0..levels.len()).filter(|i| levels[*i] > 0.003).collect();
    (on.len() as f64 / 100., on.first().map_or(-1., |i| *i as f64 / 100.), on.last().map_or(-1., |i| *i as f64 / 100. + 0.01))
}

fn level(levels: &[f64]) -> f64 {
    let on: Vec<f64> = levels.iter().copied().filter(|l| *l > 0.003).collect();
    20. * (on.iter().map(|l| l * l).sum::<f64>() / on.len() as f64).sqrt().log10()
}

fn shipped(name: &str) -> Value {
    serde_json::from_str(recipe::SHIPPED.iter().find(|r| r.0 == name).unwrap().1).unwrap()
}

fn bench() -> Bench {
    Bench::new(&catalog::all().keys().map(String::as_str).filter(|e| *e != "media-flow").collect::<Vec<_>>())
}

fn calls_of(b: &Bench, preset: &str) -> Vec<Value> {
    let log = fs::read_to_string(b.engines.join("calls.jsonl")).unwrap_or_default();
    log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|c| c["preset"] == preset).map(|c| c["settings"].clone()).collect()
}

fn shown(v: &Value, label: &str) -> Value {
    v["review"]["compare"].as_array().unwrap().iter().find(|c| c["label"] == label).unwrap_or_else(|| panic!("no {label}: {v:#}"))["value"].clone()
}

fn choose(b: &Bench, v: &Value, tracks: Value) -> Value {
    b.decide(v, json!({"approve": false, "adjust": {"tracks": tracks}}))
}

fn onward(b: &Bench, mut v: Value, step: &str) -> Value {
    while v["status"] == "waiting" && v["review"]["step"] != step {
        let extra = if v["review"]["step"] == "voices" { json!({"choices": {"shows": {"1": ["A"]}}}) } else { json!({}) };
        v = b.decide(&v, extra);
    }
    v
}

fn two_voices(b: &Bench) -> PathBuf {
    let to = b.home.path().join("guest tracks.mkv");
    film(&to, 30., &[(&voice(LOW, HOST, 30.), &["title=Host", "language=eng"]), (&voice(HIGH, GUEST, 30.), &["title=Guest"])]);
    to
}

#[test]
fn a_person_is_asked_before_anything_runs() {
    let probe = Bench::new(&[]);
    let film = two_voices(&probe);
    for name in ["rough-cut", "podcast", "social-versions"] {
        let b = bench();
        let one = b.home.path().join("one.mkv");
        self::film(&one, 2., &[(&voice(LOW, "1", 2.), &[])]);
        let to = b.home.path().join("finished");
        let inputs = match name {
            "rough-cut" => json!({"recordings": [one, film], "topics": ["home"]}),
            "podcast" => json!({"sound": film, "cameras": [one], "destination": to}),
            _ => json!({"recording": film, "lengths": [15], "destination": to}),
        };
        let v = b.go(&shipped(name), &inputs);
        assert_eq!((&v["status"], &v["review"]["step"]), (&json!("waiting"), &json!("tracks")), "{v:#}");
        assert!(b.calls().is_empty(), "nothing may run before the answer");
        let said = v["message"].as_str().unwrap();
        assert!(said.starts_with("More than one sound track: guest tracks.mkv.") && said.contains("voices play twice") && !said.contains(['{', '[']), "{said}");
        let rows = shown(&v, "Sound tracks of each recording");
        assert_eq!(rows.as_array().unwrap().len(), 1, "a recording with one track is not a question");
        assert_eq!((&rows[0]["recording"], &rows[0]["number"]), (&json!("guest tracks.mkv"), &json!(if name == "rough-cut" { 2 } else { 1 })));
        let (host, guest) = (&rows[0]["tracks"][0], &rows[0]["tracks"][1]);
        assert_eq!((&host["track"], &host["name"], &host["language"], &guest["track"], &guest["name"], &guest["language"]), (&json!(1), &json!("Host"), &json!("eng"), &json!(2), &json!("Guest"), &Value::Null));
        assert!(host["sound"].as_str().unwrap().starts_with("Has sound") && guest["sound"].as_str().unwrap().starts_with("Has sound"), "{rows}");
        assert_eq!((&v["review"]["labels"]["tracks"], v["review"]["example"]["tracks"].is_object()), (&json!("Sound tracks to use"), true));

        // Saying yes is no answer.
        let no = b.decide(&v, json!({}));
        assert!(no["message"].as_str().or(no["error"].as_str()).unwrap().contains("Choose the sound tracks first"), "{no:#}");
        // Neither is a track that is not there, none at all, one twice, or the wrong recording.
        let n = if name == "rough-cut" { "2" } else { "1" };
        for (bad, words) in [(json!({n: [3]}), "sound tracks 1 to 2"), (json!({n: []}), "at least one"), (json!({n: [2, 2]}), "twice"), (json!({"9": [1]}), "nothing to choose")] {
            let v = choose(&b, &b.again(), bad);
            assert_eq!(v["review"]["step"], "tracks");
            assert!(v.to_string().contains(words), "{words}: {v:#}");
        }
        assert!(b.calls().is_empty());
        let v = choose(&b, &b.again(), json!({n: [2]}));
        assert_ne!(v["review"]["step"], "tracks", "{v:#}");
        let asked = &calls_of(&b, "transcribe");
        if name != "podcast" {
            assert_eq!((&asked.last().unwrap()["source"], &asked.last().unwrap()["track"]), (&json!(film), &json!(1)));
        }
        if name == "rough-cut" {
            assert_eq!((&asked[0]["source"], &asked[0]["track"]), (&json!(one), &json!(0)));
        }
        if name == "social-versions" {
            // Shortening pauses would rely on words of the chosen track alone.
            assert_eq!(calls_of(&b, "social")[0]["tighten"], false);
            assert!(v["message"].as_str().unwrap().contains("left out"), "{}", v["message"]);
            assert!(shown(&v, "Sound tracks left out")[0].as_str().unwrap().starts_with("Left out: sound track 1 (Host, eng) of guest tracks.mkv. Has sound at "), "{v:#}");
        }
    }
}

#[test]
fn one_track_is_never_a_question() {
    let (b, to) = (bench(), PathBuf::from("finished"));
    let one = b.home.path().join("one.mkv");
    film(&one, 3., &[(&voice(LOW, "1", 3.), &["title=Mic"])]);
    for name in ["rough-cut", "podcast", "social-versions"] {
        let b = Bench { run: b.home.path().join(name), engines: b.engines.clone(), home: tempfile::tempdir().unwrap() };
        b.calls();
        let to = b.home.path().join(&to);
        let inputs = match name {
            "rough-cut" => json!({"recordings": [one], "topics": ["home"]}),
            "podcast" => json!({"sound": one, "cameras": [one], "destination": to}),
            _ => json!({"recording": one, "lengths": [15], "destination": to}),
        };
        let v = b.go(&shipped(name), &inputs);
        assert!(!["tracks", "camera-tracks", "hear"].contains(&v["review"]["step"].as_str().unwrap()), "{v:#}");
        let v = onward(&b, v, "nothing");
        assert_eq!(v["status"], "finished", "{:#}", v["message"]);
        let heard = &calls_of(&b, "transcribe")[0];
        assert_eq!((&heard["source"], &heard["track"]), (&json!(one), &json!(0)));
        if name == "social-versions" {
            assert_eq!(calls_of(&b, "social")[0]["tighten"], true);
        } else {
            assert_eq!(calls_of(&b, "edit")[0]["ops"][0]["times"], json!([[1.7, 1.9]]), "the pause is offered as before");
        }
        assert!(v["results"].as_array().unwrap().iter().all(|r| r["label"] != "Sound tracks left out"), "{v:#}");
    }
}

/// The camera with the main sound is often one of the cameras too. Its chosen tracks are in the movie.
#[test]
fn the_main_sound_may_also_be_a_camera() {
    let b = bench();
    let film = two_voices(&b);
    let v = b.go(&shipped("podcast"), &json!({"sound": film, "cameras": [film], "destination": b.home.path().join("finished")}));
    let v = choose(&b, &v, json!({"1": [1, 2]}));
    assert_eq!(v["review"]["step"], "camera-tracks", "{v:#}");
    let two = choose(&b, &v, json!({"1": [1, 2]}));
    assert!(two.to_string().contains("Choose one sound track"), "{two:#}");
    let v = choose(&b, &b.again(), json!({"1": 2}));
    let v = onward(&b, v, "tidy");
    let sync = &calls_of(&b, "sync")[0];
    assert_eq!(sync["cameras"][0], json!({"file": film, "audio_track": 1}));
    assert!(sync["reference"]["file"].as_str().unwrap().ends_with("tracks-1-2.flac"));
    assert_eq!(v["review"]["choices"]["pauses"]["default"], json!([[1.7, 1.9]]), "every track is heard, so the pause is safe");
    assert!(!shown(&v, "About the pauses").to_string().contains("Left out"), "{v:#}");
}

/// A camera that only lines up the picture may be where a guest was recorded.
#[test]
fn a_camera_whose_sound_is_not_used_holds_the_pauses() {
    let b = bench();
    let film = two_voices(&b);
    let main = b.home.path().join("main.wav");
    ff::ffmpeg(|c| { c.args(["-f", "lavfi", "-i", &voice(LOW, HOST, 30.)]).arg(&main); }).unwrap();
    let v = b.go(&shipped("podcast"), &json!({"sound": main, "cameras": [film], "destination": b.home.path().join("finished")}));
    assert_eq!(v["review"]["step"], "camera-tracks", "{v:#}");
    let v = onward(&b, choose(&b, &v, json!({"1": 1})), "tidy");
    assert_eq!(v["review"]["choices"]["pauses"]["default"], json!([]));
    let notes = shown(&v, "About the pauses").to_string();
    assert!(notes.contains("Left out: sound track 1 (Host, eng) of guest tracks.mkv.") && notes.contains("Left out: sound track 2 (Guest) of guest tracks.mkv."), "{notes}");
}

/// A track that is not used and has sound is always named, however quiet it is. A silent one holds nobody.
#[test]
fn what_is_left_out_is_said() {
    let b = Bench::new(&[]);
    let film = b.home.path().join("three.mkv");
    self::film(&film, 6., &[(&voice(LOW, "1", 6.), &["title=Mix"]), ("anullsrc=r=48000:d=6", &["title=Spare"]), (&format!("{},volume=-55dB", voice(HIGH, "1", 6.)), &[])]);
    let r = b.job("sound-tracks", json!({"recordings": [film], "tracks": {"1": 1}}));
    assert_eq!(r["left_out"], json!(["Left out: sound track 3 of three.mkv. Has sound at 0:00.0. Studio cannot tell whether the movie already holds it."]));
    assert_eq!((&r["all_heard"], &r["recordings"][0]["left_out"][0]["what"]), (&json!(false), &json!("sound track 3 of three.mkv")));
    let r = b.job("sound-tracks", json!({"recordings": [film]}));
    assert_eq!(r["needed"][0]["tracks"][1]["sound"], "No sound was found");
    let r = b.job("sound-tracks", json!({"recordings": [film], "tracks": {"1": [1, 3]}}));
    assert_eq!((&r["all_heard"], &r["left_out"]), (&json!(true), &Value::Null), "{r:#}");
    // Straight to the project without a choice is refused too.
    let clip = |t: Value| json!({"timeline": {"fps": [25, 1], "clips": [{"track": "A1", "source": film, "in": 0, "out": 2, "at": 0, "audio_track": t}]}});
    assert!(b.job("make-project", clip(Value::Null))["error"].as_str().unwrap().contains("has 3 sound tracks, and none was chosen"));
    let own = b.job("make-project", clip(json!(2)));
    assert!(own["left_out"].to_string().contains("track 1 (Mix)"), "{own:#}");
}

/// Tracks used together keep their times, also when one begins late or the file does not begin at zero, and are never clipped.
#[test]
fn tracks_used_together_stay_in_time_and_are_not_clipped() {
    let b = Bench::new(&[]);
    for (name, begins) in [("late.mkv", 0.), ("late.mp4", 0.), ("shifted.ts", 5.)] {
        let film = b.home.path().join(name);
        ff::ffmpeg(|c| {
            c.args(["-f", "lavfi", "-i", "testsrc2=s=160x90:r=25:d=10", "-f", "lavfi", "-i", &voice(LOW, "between(t,1,2)", 10.), "-itsoffset", "3", "-f", "lavfi", "-i", &voice(HIGH, "between(t,1,2)", 7.)]);
            c.args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "mpeg4", "-c:a", "aac", "-b:a", "256k", "-output_ts_offset", &begins.to_string()]).arg(&film);
        }).unwrap();
        let r = b.job("sound-tracks", json!({"recordings": [film], "tracks": {"1": [1, 2]}}));
        let mix = PathBuf::from(r["recordings"][0]["sound"].as_str().unwrap_or_else(|| panic!("{r:#}")));
        let (low, high) = (heard(&band(&mix, 0, LOW)), heard(&band(&mix, 0, HIGH)));
        println!("{name}: first voice {low:?}, second {high:?}, length {:.3}", ff::probe(&mix).unwrap().duration);
        assert!((low.1 - 1.).abs() < 0.04 && (high.1 - 4.).abs() < 0.04 && (high.0 - 1.).abs() < 0.06, "{name}: {low:?} {high:?}");
        assert!((ff::probe(&mix).unwrap().duration - ff::probe(&film).unwrap().duration).abs() < 0.1);
    }
    let film = b.home.path().join("loud.mkv");
    let tone = "sine=f=1000:r=48000:d=3,volume=17dB";
    self::film(&film, 3., &[(tone, &[]), (tone, &[])]);
    let r = b.job("sound-tracks", json!({"recordings": [film], "tracks": {"1": [1, 2]}}));
    assert!(r["warnings"][0].as_str().unwrap().contains("too loud together"), "{r:#}");
    let mix = PathBuf::from(r["recordings"][0]["sound"].as_str().unwrap());
    let log = ff::ffmpeg(|c| { c.arg("-i").arg(&mix).args(["-af", "volumedetect", "-f", "null", "-"]); }).unwrap();
    let peak: f64 = log.split_once("max_volume: ").unwrap().1.split(' ').next().unwrap().parse().unwrap();
    println!("two loud tracks: {}, peak {peak} dB", r["warnings"][0]);
    assert!((-0.7..=-0.3).contains(&peak), "{peak}");
}

#[test]
fn setting_names_are_shown_in_words() {
    for name in ["rough-cut", "podcast"] {
        let b = bench();
        b.behave(json!({"silence": {"give": {"silences": [], "op": {"times": []}, "levels": b.file("levels", "x"), "background_sound": [], "needs_confirmation": {"reason": "large_cut", "listen": []},
            "warnings": [{"code": "most_would_go", "message": "Confirm it with confirm_large_cut. See my_cut_music.wav and cut_music.wav, or set cut_music."}]}}}));
        let film = b.file("a.mov", "x");
        let inputs = if name == "podcast" { json!({"cameras": [film], "sound": film, "destination": b.home.path().join("finished")}) } else { json!({"recordings": [film], "topics": ["home"]}) };
        let v = onward(&b, b.go(&shipped(name), &inputs), "pauses");
        assert!(!v["message"].as_str().unwrap().contains("confirm_large_cut") && v["message"].as_str().unwrap().contains("\"Allow a large cut\""), "{}", v["message"]);
        assert_eq!(shown(&v, "Please check")[0]["message"], "Confirm it with \u{201c}Allow a large cut\u{201d}. See my_cut_music.wav and cut_music.wav, or set \u{201c}Treat music as silence\u{201d}.");
        // The same words are shown again at the next review.
        let v = b.decide(&v, json!({}));
        assert_eq!(v["review"]["step"], "tidy", "{v:#}");
        assert!(shown(&v, "Please check")[0]["message"].as_str().unwrap().starts_with("Confirm it with \u{201c}Allow a large cut\u{201d}."), "{v:#}");
    }
}

/// Put real engines in place of some stand-ins.
fn real(b: &Bench, engines: &[&str]) {
    for e in engines {
        let exe = format!("{e}{}", std::env::consts::EXE_SUFFIX);
        let from = std::env::var_os("MEDIA_ENGINES_DIR").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../{e}/target/debug")), Into::into);
        fs::copy(from.join(&exe), b.engines.join(&exe)).unwrap();
    }
}

/// The pause from 5 to 7 is offered, and nothing in which the guest talks.
fn only_real_pauses(offered: &Value) {
    let cuts: Vec<(f64, f64)> = offered.as_array().unwrap().iter().map(|c| (c[0].as_f64().unwrap(), c[1].as_f64().unwrap())).collect();
    assert!(cuts.iter().any(|c| c.0 > 4.9 && c.1 < 7.1), "the real pause is still offered: {offered}");
    assert!(cuts.iter().all(|c| c.1 <= 13.85 || c.0 >= 16.15), "the guest would be cut: {offered}");
}

fn left_out(done: &Value) -> String {
    done["results"].as_array().unwrap().iter().find(|r| r["label"] == "Sound tracks left out").map_or(String::new(), |r| r["value"].to_string())
}

/// The whole rough cut and podcast with the real renderer, pause finder and editor. The podcast also uses the
/// real lining up and camera switching. The words, speakers, choice of moments, cleanup, loudness and export are stand-ins. Run by hand, because those crates are built apart: MEDIA_ENGINES_DIR names the folder with
/// media-deliver, media-textedit, media-sync and media-assemble. Without it their own target folders are used.
#[test]
#[ignore]
fn nobody_is_cut_by_the_real_engines() {
    let cases: [(&str, Value); 4] = [("both", json!([1, 2])), ("host only", json!([1])), ("full mix", json!([1])), ("one track", Value::Null)];
    for name in ["rough-cut", "podcast"] {
        for (case, tracks) in &cases {
            let b = bench();
            real(&b, if name == "podcast" { &["media-deliver", "media-textedit", "media-sync", "media-assemble"] } else { &["media-deliver", "media-textedit"] });
            let film = b.home.path().join("talk.mkv");
            let (host, guest) = (voice(LOW, HOST, 30.), voice(HIGH, GUEST, 30.));
            let mix = format!("{host}[h];{guest}[g];[h][g]amix=normalize=0");
            match *case {
                "full mix" => self::film(&film, 30., &[(&mix, &["title=Mix"]), (&host, &["title=Host"]), (&guest, &["title=Guest"])]),
                "one track" => self::film(&film, 30., &[(&mix, &[])]),
                _ => self::film(&film, 30., &[(&host, &["title=Host"]), (&guest, &["title=Guest"])]),
            }
            let whole = fs::read(&film).unwrap();
            let clip = |t: &str| json!({"track": t, "source": film, "in": 0, "out": 30, "at": 0, "at_frame": 0, "frames": 750});
            b.behave(json!({"diarize": {"give": {"speakers": [{"id": "A"}], "turns": [{"speaker": "A", "start": 0, "end": 30}], "duration": 30}}, "selects": {"give": {"timeline": {"fps": [25, 1], "frames": 750, "duration": 30, "clips": [clip("V1"), clip("A1")]}, "rejected": [], "warnings": []}}}));
            let inputs = if name == "podcast" { json!({"sound": film, "cameras": [film], "destination": b.home.path().join("finished"), "exports": ["youtube-1080p"]}) } else { json!({"recordings": [film], "topics": ["home"]}) };
            let mut v = b.go(&shipped(name), &inputs);
            if !tracks.is_null() {
                assert_eq!(v["review"]["step"], "tracks", "{v:#}");
                v = choose(&b, &v, json!({"1": tracks}));
                if name == "podcast" {
                    v = choose(&b, &v, json!({"1": 1}));
                }
            }
            let v = onward(&b, v, "tidy");
            assert_eq!(v["review"]["step"], "tidy", "{name}, {case}: {v:#}");
            let offered = v["review"]["choices"]["pauses"]["default"].clone();
            let (listen, notes) = (shown(&v, "Pauses to listen to first. They stay unless you add them"), shown(&v, "About the pauses").to_string());
            let v = b.decide(&v, json!({}));
            let done = onward(&b, v, "nothing");
            assert_eq!(done["status"], "finished", "{name}, {case}: {:#}", done["message"]);
            let cut = PathBuf::from(calls_of(&b, if name == "podcast" { "loudness" } else { "captions-attach" })[0][if name == "podcast" { "file" } else { "video" }].as_str().unwrap());
            let (high, low) = (band(&cut, 0, HIGH), band(&cut, 0, LOW));
            let ((guest_for, from, to), (host_for, ..)) = (heard(&high), heard(&low));
            let length = ff::probe(&cut).unwrap().duration;
            println!("{name}, {case}: cut {length:.2} s, host {host_for:.2} s, guest {guest_for:.2} s from {from:.2} to {to:.2}, default cuts {offered}, to listen to {}", listen.as_array().unwrap().len());
            assert!((host_for - 24.).abs() < 0.3, "{name}, {case}: the host lost sound");
            let left = left_out(&done);
            only_real_pauses(&offered);
            if *case == "host only" {
                assert_eq!(guest_for, 0., "the person chose the host alone");
                assert!(left.contains("Left out: sound track 2 (Guest) of talk.mkv. Has sound at 0:13.8.") && notes.contains("sound track 2 (Guest)"), "{left}");
                assert!(listen.to_string().contains("sound track 2 (Guest) of talk.mkv at 0:13.8."), "{listen}");
            } else {
                assert!((guest_for - 2.4).abs() < 0.06, "{name}, {case}: the guest was cut");
                // Not doubled and not turned down.
                let own = if *case == "both" { band(&film, 1, HIGH) } else { band(&film, 0, HIGH) };
                assert!((level(&high) - level(&own)).abs() < 0.3, "{name}, {case}: {} and {} dB", level(&high), level(&own));
                assert_eq!((left.contains("sound track 2 (Host)"), left.contains("sound track 3 (Guest)"), left.is_empty()), (*case == "full mix", *case == "full mix", *case != "full mix"), "{left}");
            }
            assert_eq!(fs::read(&film).unwrap(), whole);
        }
    }
}

/// The same podcast with a guest who is only on the microphone of their own camera, which began 2.5 seconds after the main sound.
#[test]
#[ignore]
fn a_guest_on_a_camera_is_kept_by_the_real_engines() {
    for answer in [Value::Null, json!([1, 3])] {
        let b = bench();
        real(&b, &["media-deliver", "media-textedit", "media-sync", "media-assemble"]);
        let (main, one, whole) = guest_on_a_camera(&b);
        let two = b.home.path().join("late.mkv");
        ff::ffmpeg(|c| { c.args(["-ss", "2.5", "-i"]).arg(&whole).args(["-c:v", "mpeg4", "-g", "25", "-c:a", "flac"]).arg(&two); }).unwrap();
        b.behave(json!({"diarize": {"give": {"speakers": [{"id": "A"}], "turns": [{"speaker": "A", "start": 0, "end": 30}], "duration": 30}}}));
        let mut v = b.go(&shipped("podcast"), &json!({"sound": main, "cameras": [one, two], "destination": b.home.path().join("finished"), "exports": ["youtube-1080p"]}));
        assert_eq!(v["review"]["step"], "hear", "{v:#}");
        if !answer.is_null() {
            v = choose(&b, &v, json!({"1": answer}));
        }
        let v = onward(&b, v, "tidy");
        let (offered, listen) = (v["review"]["choices"]["pauses"]["default"].clone(), shown(&v, LISTEN).to_string());
        let done = onward(&b, b.decide(&v, json!({})), "nothing");
        assert_eq!(done["status"], "finished", "{:#}", done["message"]);
        let cut = PathBuf::from(calls_of(&b, "loudness")[0]["file"].as_str().unwrap());
        let ((guest_for, from, to), (host_for, ..)) = (heard(&band(&cut, 0, HIGH)), heard(&band(&cut, 0, LOW)));
        println!("answer {answer}: cut {:.2} s, host {host_for:.2} s, guest {guest_for:.2} s from {from:.2} to {to:.2}, default cuts {offered}, to listen to {listen}", ff::probe(&cut).unwrap().duration);
        let left = left_out(&done);
        assert!((host_for - 24.).abs() < 0.3 && left.contains("one.mkv") && left.contains("late.mkv") == answer.is_null(), "{left}");
        if answer.is_null() {
            only_real_pauses(&offered);
            assert!(guest_for == 0. && listen.contains("the sound of late.mkv at 0:11.3."), "{listen}");
        } else {
            assert!((guest_for - 2.4).abs() < 0.06 && !listen.contains("late.mkv"), "{listen}");
            // The room of that camera is in the movie now, and the pause finder calls nothing safe that is louder than -63 dB.
            assert!(offered == json!([]) && listen.contains(r#""cut":[5.29,"#) && listen.contains("It may hold more than an empty room."), "{offered} {listen}");
        }
    }
}

/// The question and the answer on a two-hour recording whose guest talks once. Run by hand for the times.
#[test]
#[ignore]
fn a_long_recording_is_looked_at_whole() {
    let b = Bench::new(&[]);
    let film = b.home.path().join("long.mkv");
    ff::ffmpeg(|c| {
        c.args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=7200", "-f", "lavfi", "-i", &voice(LOW, "1", 7200.), "-f", "lavfi", "-i", &format!("{},volume=0.001[g];{}[n];[g][n]amix=normalize=0", voice(HIGH, "1", 7200.), voice(HIGH, "between(t,3000,3002.4)", 7200.))]);
        c.args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "mpeg4", "-g", "50", "-b:v", "3M", "-c:a", "aac"]).arg(&film);
    }).unwrap();
    println!("{} MB", fs::metadata(&film).unwrap().len() / 1_000_000);
    let timed = |tracks: Value| {
        let clock = Instant::now();
        let r = b.job("sound-tracks", json!({"recordings": [film], "tracks": tracks}));
        println!("{tracks}: {:.1} s", clock.elapsed().as_secs_f64());
        r
    };
    // It is there from 50:00.0 to 50:02.4. A lossy encoder lets a little of it begin before that, so a tenth of a second more is true too.
    let r = timed(Value::Null);
    assert!(["Has sound at 49:59.9", "Has sound at 50:00.0"].iter().any(|s| r["needed"][0]["tracks"][1]["sound"] == **s), "{r:#}");
    let r = timed(json!({"1": 1}));
    let places = r["recordings"][0]["left_out"][0]["sound"].as_array().unwrap();
    assert!(places.len() == 1 && (places[0][0].as_f64().unwrap() - 3000.).abs() < 0.11 && (places[0][1].as_f64().unwrap() - 3002.4).abs() < 0.11, "{places:?}");
    timed(json!({"1": [1, 2]}));
}

/// Stand-ins for a movie of 30 seconds with two pauses that the pause finder calls safe: an empty one from 5 to 7, and one from
/// 13 to 17, in which the guest of GUEST talks.
fn two_pauses(b: &Bench, picture: &Path, sound: &Path) {
    let clip = |t: &str, f: &Path| json!({"track": t, "source": f, "in": 0, "out": 30, "at": 0, "at_frame": 0, "frames": 750});
    let timeline = json!({"fps": [25, 1], "frames": 750, "duration": 30, "starts_at": 0, "clips": [clip("V1", picture), clip("A1", sound)]});
    let row = |a: u32, z: u32, cut: &Value| json!({"start": a, "end": z, "cut": cut, "safe": true, "listen": false, "sound_on_tracks": []});
    b.behave(json!({"multicam": {"give": {"timeline": timeline, "screen_time": [], "warnings": []}}, "selects": {"give": {"timeline": timeline, "rejected": [], "warnings": []}},
        "silence": {"give": {"op": {"op": "trim", "times": [EMPTY.clone(), TALK.clone()]}, "silences": [row(5, 7, &EMPTY), row(13, 17, &TALK)],
            "levels": b.file("levels", "x"), "needs_confirmation": null, "warnings": [], "background_sound": []}}}));
}

static EMPTY: LazyLock<Value> = LazyLock::new(|| json!([5.3, 6.6]));
static TALK: LazyLock<Value> = LazyLock::new(|| json!([13.3, 16.6]));

/// The main sound with the host alone, and two cameras with one ordinary sound track each. Both hear their room all the time,
/// and the second one hears the host from across the table and the guest, who is on no other recording.
fn guest_on_a_camera(b: &Bench) -> (PathBuf, PathBuf, PathBuf) {
    let (main, one, two) = (b.home.path().join("main.wav"), b.home.path().join("one.mkv"), b.home.path().join("two.mkv"));
    ff::ffmpeg(|c| { c.args(["-f", "lavfi", "-i", &voice(LOW, HOST, 30.)]).arg(&main); }).unwrap();
    let room = |rest: &str| format!("anoisesrc=r=48000:d=30:a=0.002:c=pink:seed=11[r];{rest}");
    film(&one, 30., &[(&room(&format!("{}[h];[r][h]amix=normalize=0", voice(LOW, HOST, 30.))), &[])]);
    film(&two, 30., &[(&room(&format!("{},volume=-12dB[h];{}[g];[r][h][g]amix=inputs=3:normalize=0", voice(LOW, HOST, 30.), voice(HIGH, GUEST, 30.))), &[])]);
    two_pauses(b, &one, &main);
    (main, one, two)
}

const LISTEN: &str = "Pauses to listen to first. They stay unless you add them";

/// Every time such as 0:13.8 in a text, in seconds.
fn times_in(text: &str) -> Vec<f64> {
    let parts = text.split(|c: char| !c.is_ascii_digit() && !":.".contains(c)).filter_map(|w| w.trim_matches('.').split_once(':'));
    parts.filter_map(|(m, s)| Some(m.parse::<f64>().ok()? * 60. + s.parse::<f64>().ok()?)).collect()
}

/// A guest who is only on the microphone of their own camera. Going on as offered may not cut them off, and the pause that is
/// really empty is still suggested.
#[test]
fn a_guest_who_is_only_on_a_camera_is_not_cut_by_default() {
    let b = bench();
    let (main, one, two) = guest_on_a_camera(&b);
    let v = onward(&b, b.go(&shipped("podcast"), &json!({"sound": main, "cameras": [one, two], "destination": b.home.path().join("finished")})), "tidy");
    assert_eq!(v["review"]["choices"]["pauses"]["default"], json!([*EMPTY]), "only the empty pause may be cut by default");
    let listen = shown(&v, LISTEN);
    let why = listen[0]["reason"].as_str().unwrap();
    assert!(listen[0]["cut"] == *TALK && why.contains("two.mkv") && !why.contains("one.mkv"), "{listen}");
    let done = onward(&b, b.decide(&v, json!({})), "nothing");
    let left = left_out(&done);
    assert!(left.contains("one.mkv") && left.contains("two.mkv"), "the result does not say what is left out: {left}");
}

#[test]
fn the_podcast_says_whose_sound_is_heard_and_whose_is_not() {
    let b = bench();
    let (main, one, two) = guest_on_a_camera(&b);
    let mut v = b.go(&shipped("podcast"), &json!({"sound": main, "cameras": [one, two], "destination": b.home.path().join("finished")}));
    let mut said = Vec::new();
    while v["status"] == "waiting" && v["review"]["step"] != "voice" {
        said.push(v["message"].as_str().unwrap().to_string());
        v = b.decide(&v, json!({}));
    }
    assert!(said.iter().any(|s| ["main.wav", "one.mkv", "two.mkv"].iter().all(|n| s.contains(n))), "nobody was told before the sound is used: {said:?}");
    assert_eq!(said, ["You will hear the sound of main.wav. You will not hear the sound of one.mkv and the sound of two.mkv. Can anyone be heard only there? \
        Then use that sound as well, or that person is missing from the episode. A voice that is on two of the sounds you use may sound doubled. Approve if nobody is missing."]);
}

/// The answer to that question. Every later step gets the sound with the guest in it, and it no longer counts as left out.
#[test]
fn the_sound_of_a_camera_can_be_used_as_well() {
    let b = bench();
    let (main, one, two) = guest_on_a_camera(&b);
    let v = b.go(&shipped("podcast"), &json!({"sound": main, "cameras": [one, two], "destination": b.home.path().join("finished")}));
    assert_eq!(v["review"]["step"], "hear", "{v:#}");
    let rows = shown(&v, "Every sound track");
    let told: Vec<_> = rows[0]["tracks"].as_array().unwrap().iter().map(|t| (t["track"].as_u64().unwrap(), t["recording"].as_str().unwrap(), t["used"].as_bool().unwrap(), t["sound"].as_str().is_some_and(|s| s.starts_with("Has sound at ")))).collect();
    assert_eq!(told, [(1, "main.wav", true, false), (2, "one.mkv", false, true), (3, "two.mkv", false, true)]);
    let bad = choose(&b, &v, json!({"1": [1, 4]}));
    assert!(bad["message"].as_str().unwrap().contains("For main.wav, sound tracks 1 to 3 can be used, not 4"), "{}", bad["message"]);
    let v = choose(&b, &b.again(), json!({"1": [1, 3]}));
    assert!(v["message"].as_str().unwrap().starts_with("You will hear the sound of main.wav and the sound of two.mkv. You will not hear the sound of one.mkv. "), "{}", v["message"]);
    let v = onward(&b, v, "tidy");
    let sound = calls_of(&b, "transcribe")[0]["source"].clone();
    let camera = &calls_of(&b, "multicam")[0];
    assert!(sound.as_str().unwrap().ends_with("1-main-tracks-1-3.flac") && camera["audio"] == sound && camera["sync"]["reference"] == sound, "{camera:#}");
    assert!((heard(&band(Path::new(sound.as_str().unwrap()), 0, HIGH)).0 - 2.4).abs() < 0.06, "the guest is heard");
    assert_eq!(v["review"]["choices"]["pauses"]["default"], json!([*EMPTY, *TALK]), "the pause finder hears the guest now, and nothing else speaks there");
    let notes = shown(&v, "About the pauses").to_string();
    assert!(notes.contains("one.mkv") && !notes.contains("two.mkv"), "{notes}");
}

/// A camera runs on its own clock. It may begin before the main sound or after it, and run a little faster or slower. Its sound is
/// put where it belongs, and a place that is named in it is where it can be heard there, also when the movie begins later.
#[test]
fn a_camera_stays_in_time_with_the_main_sound() {
    let b = Bench::new(&[]);
    let main = b.home.path().join("main.wav");
    ff::ffmpeg(|c| { c.args(["-f", "lavfi", "-i", &voice(LOW, "lt(t,6)+between(t,12,20)", 30.)]).arg(&main); }).unwrap();
    for (offset, speed) in [(-4., 1.), (3.25, 1.), (-2.5, 1.01), (1.5, 0.99)] {
        // The guest talks from 8 to 10 and from 24 to 25 on the clock of the main sound, and half a second before it begins.
        let own = |t: f64| (t - offset) * speed;
        let film = b.home.path().join(format!("camera {offset} {speed}.mkv"));
        let when = [(-1.5, -1.), (8., 10.), (24., 25.)].map(|(a, z)| format!("between(t,{:.3},{:.3})", own(a), own(z))).join("+");
        self::film(&film, 36., &[(&format!("{}[g];anoisesrc=r=48000:d=36:a=0.0005:seed=3[r];[g][r]amix=normalize=0", voice(HIGH, &when, 36.)), &[])]);
        let ask = |tracks: Value| b.job("sound-tracks", json!({"recordings": [main], "tracks": {"1": tracks}, "cameras": [{"file": film, "synced": true, "offset_seconds": offset, "speed": speed}]}));

        let r = ask(json!([1, 2]));
        let mix = PathBuf::from(r["recordings"][0]["sound"].as_str().unwrap_or_else(|| panic!("{r:#}")));
        let (host, guest) = (heard(&band(&mix, 0, LOW)), band(&mix, 0, HIGH));
        let (long, first, last) = heard(&guest);
        println!("offset {offset}, speed {speed}: host {host:?}, guest {long} s from {first} to {last}, mix {:.2} s", ff::probe(&mix).unwrap().duration);
        assert!((long - 3.).abs() < 0.08 && (first - 8.).abs() < 0.04 && (last - 25.).abs() < 0.04 && guest[1020..2380].iter().all(|l| *l < 0.003), "offset {offset}, speed {speed}: guest {long} s from {first} to {last}");
        assert!((host.0 - 14.).abs() < 0.06 && (host.2 - 20.).abs() < 0.04, "{host:?}");

        // The same camera left out, in a movie that begins 4 seconds into the main sound. Its pauses are at 2 and 5 seconds.
        let r = ask(json!(1));
        let clip = |t: &str, f: &Path| json!({"track": t, "source": f, "in": 4, "out": 28, "at": 0, "frames": 600});
        let words = b.file("words.json", r#"{"words": []}"#);
        let p = b.job("make-project", json!({"timeline": {"fps": [25, 1], "starts_at": 4, "clips": [clip("V1", &main), clip("A1", &main)]}, "reference_words": words, "sound_tracks": r["recordings"]}));
        let row = |a: f64| json!({"start": a, "end": a + 1.6, "cut": [a + 0.3, a + 1.3], "safe": true});
        let f = b.job("make-filler-list", json!({"suggestions": [], "silences": [row(2.), row(4.5), row(17.)], "words": words, "unheard": p["unheard"], "left_out": p["left_out"]}));
        assert_eq!((&f["pauses"]["times"], f["pauses"]["listen"].as_array().unwrap().len()), (&json!([[2.3, 3.3], [17.3, 18.3]]), 1), "{:#}", f["pauses"]);
        let (sound, why) = (band(&film, 0, HIGH), f["pauses"]["listen"][0]["reason"].as_str().unwrap());
        let places = times_in(why);
        assert!((places[0] - own(8.8)).abs() < 0.12, "offset {offset}, speed {speed}: {why}");
        assert!(places.iter().chain(&times_in(&f["pauses"]["notes"].to_string())).all(|t| sound[(t * 100.) as usize + 5] > 0.003), "{:#}", f["pauses"]);
    }
}

/// Where nobody can know when a camera has sound, a person listens to every pause.
#[test]
fn a_camera_that_cannot_be_checked_holds_every_pause() {
    let b = Bench::new(&[]);
    let (main, guest, damaged, noise) = (b.home.path().join("main.wav"), b.home.path().join("guest.mkv"), b.home.path().join("damaged.mkv"), b.home.path().join("noise.mkv"));
    ff::ffmpeg(|c| { c.args(["-f", "lavfi", "-i", &voice(LOW, HOST, 30.)]).arg(&main); }).unwrap();
    film(&guest, 30., &[(&voice(HIGH, GUEST, 30.), &[])]);
    film(&noise, 30., &[("anoisesrc=r=48000:d=30:a=0.01:seed=3", &[])]);
    let mut bytes = fs::read(&guest).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..middle + 20_000].fill(0);
    fs::write(&damaged, bytes).unwrap();
    let words = b.file("words.json", r#"{"words": []}"#);
    let ways = [
        ("not lined up", json!({"file": guest, "synced": false}), "Has sound at 0:13.8"), ("in two parts", json!({"file": guest, "synced": true, "offset_seconds": 0, "parts": [{}, {}]}), "Has sound at 0:13.8"),
        ("damaged", json!({"file": damaged, "synced": true, "offset_seconds": 0}), "Not checked for sound"), ("only noise", json!({"file": noise, "synced": true, "offset_seconds": 0}), "Has sound at 0:00.0"),
        ("lined up", json!({"file": guest, "synced": true, "offset_seconds": 0}), "Has sound at 0:13.8"),
    ];
    for (case, camera, says) in ways {
        let ask = |tracks: Value| b.job("sound-tracks", json!({"recordings": [main], "tracks": {"1": tracks}, "cameras": [camera]}));
        let r = ask(json!(1));
        assert_eq!(r["needed"][0]["tracks"][1]["sound"], says, "{case}");
        let clip = json!({"track": "A1", "source": main, "in": 0, "out": 30, "at": 0});
        let p = b.job("make-project", json!({"timeline": {"fps": [25, 1], "starts_at": 0, "clips": [clip]}, "reference_words": words, "sound_tracks": r["recordings"]}));
        let row = |a: u32, z: u32, cut: &Value| json!({"start": a, "end": z, "cut": cut, "safe": true});
        let f = b.job("make-filler-list", json!({"suggestions": [], "silences": [row(5, 7, &EMPTY), row(13, 17, &TALK)], "words": words, "unheard": p["unheard"], "left_out": p["left_out"]}));
        assert_eq!(f["pauses"]["times"], if case == "lined up" { json!([*EMPTY]) } else { json!([]) }, "{case}: {:#}", f["pauses"]);
        let placed = ask(json!([1, 2]));
        assert_eq!(placed["error"].as_str().is_some_and(|e| e.contains("could not be lined up as a whole")), ["not lined up", "in two parts"].contains(&case), "{case}: {placed:#}");
    }
}

/// A clip may begin later in its recording and play faster. The place that is named is the one in the recording.
#[test]
fn a_place_in_a_clip_is_found_again_in_its_recording() {
    let b = Bench::new(&[]);
    let film = two_voices(&b);
    let r = b.job("sound-tracks", json!({"recordings": [film], "tracks": {"1": 1}}));
    let clip = json!({"track": "A1", "source": film, "in": 10, "out": 20, "at": 5, "speed": 2});
    let p = b.job("make-project", json!({"timeline": {"fps": [25, 1], "clips": [clip]}, "sound_tracks": r["recordings"]}));
    // The guest talks from 13.8 to 16.2, which is 6.9 to 8.1 in the movie.
    let row = |a: f64, z: f64| json!({"start": a - 0.2, "end": z + 0.2, "cut": [a, z], "safe": true});
    let f = b.job("make-filler-list", json!({"suggestions": [], "silences": [row(5.5, 6.8), row(7.5, 8.), row(8.3, 9.)], "words": [], "unheard": p["unheard"], "left_out": p["left_out"]}));
    assert_eq!(f["pauses"]["times"], json!([[5.5, 6.8], [8.3, 9.]]), "{:#}", f["pauses"]);
    assert_eq!(f["pauses"]["listen"][0]["reason"], "This pause may hold sound that is left out: sound track 2 (Guest) of guest tracks.mkv at 0:15.0. Listen to it first.");
}

/// Memory cards give the same names to different recordings.
#[test]
fn recordings_with_the_same_name_are_told_apart() {
    let b = bench();
    let film = two_voices(&b);
    let both: Vec<PathBuf> = ["card A/DCIM/talk.mkv", "card B/DCIM/talk.mkv"].iter().map(|n| b.file(n, "")).collect();
    both.iter().for_each(|f| { fs::copy(&film, f).unwrap(); });
    two_pauses(&b, &both[0], &both[0]);
    let v = b.go(&shipped("rough-cut"), &json!({"recordings": both, "topics": ["home"]}));
    let apart = |text: &str| text.contains("card A") && text.contains("card B");
    assert!(apart(v["message"].as_str().unwrap()) && apart(&shown(&v, "Sound tracks of each recording").as_array().unwrap().iter().map(|r| r["recording"].to_string()).collect::<String>()), "{}", v["message"]);
    let part = choose(&b, &v, json!({"1": 1}));
    assert!(part["message"].as_str().unwrap().contains("Still missing: card B/DCIM/talk.mkv"), "{}", part["message"]);
    let v = choose(&b, &b.again(), json!({"1": 1, "2": 1}));
    let step = v["steps"].as_array().unwrap().iter().find(|s| s["step"] == "listen").unwrap();
    assert!(apart(&step["items"].as_array().unwrap().iter().map(|i| i["item"].to_string()).collect::<String>()), "{step:#}");
    // No more folders than it takes, and the same file is only one recording however it is written.
    let deep = b.file("card A/card B/DCIM/talk.mkv", "");
    fs::copy(&film, &deep).unwrap();
    let again = both[0].to_string_lossy().replace('\\', "/").to_uppercase();
    let r = b.job("sound-tracks", json!({"recordings": [film, both[0], both[1], deep], "beside": [again]}));
    let root = b.home.path().file_name().unwrap().to_string_lossy();
    assert_eq!(r["names"], json!(["guest tracks.mkv", "card A/DCIM/talk.mkv", format!("{root}/card B/DCIM/talk.mkv"), "card A/card B/DCIM/talk.mkv"]));
    // The main sound of a podcast and one of its cameras.
    let b = bench();
    two_pauses(&b, &both[1], &both[0]);
    let v = b.go(&shipped("podcast"), &json!({"sound": both[0], "cameras": [both[1]], "destination": b.home.path().join("finished")}));
    assert!(v["message"].as_str().unwrap().contains("card A"), "{}", v["message"]);
    let v = choose(&b, &v, json!({"1": 1}));
    let v = onward(&b, choose(&b, &v, json!({"1": 1})), "tidy");
    assert!(apart(&shown(&v, "About the pauses").to_string()), "{v:#}");
}

/// Nothing here can know whether a mix already holds the other tracks, so nothing says that they are missing.
#[test]
fn nobody_is_called_missing_from_a_full_mix() {
    let b = bench();
    let film = b.home.path().join("talk.mkv");
    let (host, guest) = (voice(LOW, HOST, 30.), voice(HIGH, GUEST, 30.));
    self::film(&film, 30., &[(&format!("{host}[h];{guest}[g];[h][g]amix=normalize=0"), &["title=Mix"]), (&host, &["title=Host"]), (&guest, &["title=Guest"])]);
    two_pauses(&b, &film, &film);
    let v = choose(&b, &b.go(&shipped("rough-cut"), &json!({"recordings": [film], "topics": ["home"]})), json!({"1": 1}));
    let v = onward(&b, v, "tidy");
    let all = format!("{} {}", shown(&v, LISTEN), shown(&v, "About the pauses"));
    assert!(!all.contains("not in this movie") && !all.contains("not in the movie"), "{all}");
    assert!(all.contains("Studio cannot tell whether the movie already holds it"), "{all}");
    assert_eq!(v["review"]["choices"]["pauses"]["default"], json!([*EMPTY]), "no track has sound there, so nothing speaks against the cut");
}

/// Whoever goes to a place that is named hears the track that is left out.
#[test]
fn the_places_that_are_named_have_sound() {
    let b = bench();
    let film = two_voices(&b);
    two_pauses(&b, &film, &film);
    let v = choose(&b, &b.go(&shipped("rough-cut"), &json!({"recordings": [film], "topics": ["home"]})), json!({"1": 1}));
    let v = onward(&b, v, "tidy");
    let guest = band(&film, 1, HIGH);
    for label in [LISTEN, "About the pauses"] {
        let text = shown(&v, label).to_string();
        let times = times_in(&text);
        assert!(!times.is_empty(), "no place is named: {text}");
        for t in times {
            assert!(guest[(t * 100.) as usize + 5] > 0.003, "nothing can be heard at {t}: {text}");
        }
    }
}
