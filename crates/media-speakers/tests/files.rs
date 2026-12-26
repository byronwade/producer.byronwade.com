//! Odd clocks, damaged files, wrong input and programs that misbehave.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};

#[test]
fn times_are_right_when_the_file_clock_does_not_start_at_zero() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let make = |name: &str, offset: &str| {
        let file = d.path().join(name);
        ffmpeg(&["-f", "lavfi", "-i", "color=s=64x36:r=10:d=60", "-i", text(&wav), "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-output_ts_offset", offset, text(&file)]);
        file
    };
    let first = |r: &Value| turns_of(r)[0]["end"].as_f64().unwrap();
    let right = first(&find(&make("a.mp4", "0"), &d.path().join("o1"), json!({})));
    // A plain transport stream starts at about 1.4 s.
    let ts = first(&find(&make("a.ts", "0"), &d.path().join("o2"), json!({})));
    let r = job("diarize", &d.path().join("o3"), json!({"file": make("late.ts", "100"), "project": "p"}));
    assert!((right - ts).abs() < 0.15 && r["error"].is_null(), "first turn ends at {right} s in MP4 and {ts} s in TS. Starting at 100 s: {}", r["error"]);
}

#[test]
fn half_a_recording_is_not_called_clear() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let (whole, half) = (d.path().join("whole.mp4"), d.path().join("half.mp4"));
    ffmpeg(&["-i", text(&wav), "-c:a", "aac", "-movflags", "+faststart", text(&whole)]);
    let bytes = fs::read(&whole).unwrap();
    fs::write(&half, &bytes[..bytes.len() / 2]).unwrap();
    let r = job("diarize", &d.path().join("o"), json!({"file": half, "project": "p"}));
    assert!(r["error"].is_string() || r["reliability"]["level"] != "clear", "{} of 60 s read, called {}", r["duration"], r["reliability"]["level"]);
}

#[test]
fn a_transcript_that_is_a_list_gets_a_plain_answer() {
    let d = tempfile::tempdir().unwrap();
    let (wav, list) = (d.path().join("a.wav"), d.path().join("t.json"));
    save(&wav, &vec![0.; RATE]);
    fs::write(&list, r#"[{"text": "hello", "start": 0, "end": 1}]"#).unwrap();
    // `job` stops here when the program prints no JSON.
    let r = job("diarize", &d.path().join("o"), json!({"file": wav, "project": "p", "transcript": list}));
    assert!(r.is_object());
}

#[test]
fn a_change_to_the_recording_during_the_job_is_not_called_preserved() {
    let d = tempfile::tempdir().unwrap();
    let (wav, engine) = (d.path().join("a.wav"), d.path().join("engine.cmd"));
    save(&wav, &vec![0.; RATE]);
    fs::write(&engine, format!("@echo changed>>\"{}\"\r\n@echo {{\"name\": \"x\", \"turns\": []}}\r\n", text(&wav))).unwrap();
    let before = fs::read(&wav).unwrap();
    let r = job_with("diarize", &d.path().join("o"), json!({"file": wav, "project": "p", "engine": "program"}), &[("LOGICCUT_SPEAKER_ENGINE", text(&engine))]);
    assert_ne!(before, fs::read(&wav).unwrap(), "the stand-in did not run: {r}");
    assert_ne!(r["original_preserved"], true);
}

#[test]
fn another_engine_cannot_make_a_turn_that_ends_before_it_starts() {
    let d = tempfile::tempdir().unwrap();
    let (wav, engine) = (d.path().join("a.wav"), d.path().join("engine.cmd"));
    save(&wav, &vec![0.; RATE * 3]);
    fs::write(&engine, "@echo {\"name\": \"x\", \"turns\": [{\"speaker\": 1, \"start\": 3.05, \"end\": 3.3}]}\r\n").unwrap();
    let r = job_with("diarize", &d.path().join("o"), json!({"file": wav, "project": "p", "engine": "program"}), &[("LOGICCUT_SPEAKER_ENGINE", text(&engine))]);
    assert!(r["error"].is_string() || turns_of(&r).iter().all(|t| at(t, "end") > at(t, "start")), "{}", r["turns"]);
}

fn warned(r: &Value) -> bool {
    let reasons = r["reliability"]["reasons"].to_string();
    ["stops after", "smaller than it says", "could not be read"].iter().any(|w| reasons.contains(w))
}

#[test]
fn damage_is_reported_and_sound_files_are_not_accused() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let picture = |seconds: &str| ["-f", "lavfi", "-i", &format!("color=s=64x36:r=10:d={seconds}")].map(String::from).to_vec();
    let sound = vec!["-i".to_string(), text(&wav).into()];
    let video = |codec: &str| ["-c:v", "libx264", "-preset", "ultrafast", "-c:a", codec].map(String::from).to_vec();
    let only = |how: &[&str]| how.iter().map(|h| h.to_string()).collect::<Vec<_>>();
    let ts = [picture("60"), sound.clone(), video("aac")].concat();
    let fine: Vec<(&str, Vec<String>)> = vec![
        ("plain.ts", ts.clone()),
        ("late-clock.ts", [ts, only(&["-output_ts_offset", "100"])].concat()),
        ("short-sound.mkv", [picture("80"), sound.clone(), video("aac")].concat()),
        ("late-sound.mp4", [picture("80"), only(&["-itsoffset", "2.5"]), sound.clone(), video("aac")].concat()),
        ("opus.mka", [sound.clone(), only(&["-c:a", "libopus"])].concat()),
        ("plain.mka", [sound.clone(), only(&["-c:a", "aac"])].concat()),
        ("plain.mp4", [sound.clone(), only(&["-c:a", "aac", "-movflags", "+faststart"])].concat()),
        ("plain.mp3", [sound.clone(), only(&["-c:a", "libmp3lame"])].concat()),
        // These two do not say how long they are.
        ("no-length.mp3", [sound.clone(), only(&["-c:a", "libmp3lame", "-q:a", "5", "-write_xing", "0"])].concat()),
        ("no-length.aac", [sound.clone(), only(&["-c:a", "aac"])].concat()),
        ("plain.flac", sound.clone()),
    ];
    let mut files = vec![wav.clone()];
    for (name, args) in &fine {
        files.push(d.path().join(name));
        ffmpeg(&args.iter().map(String::as_str).chain([text(files.last().unwrap())]).collect::<Vec<_>>());
    }
    // The clock of the first file is kept, so this one starts at about 100 s and its end is at 160 s.
    files.push(d.path().join("late-clock.mkv"));
    ffmpeg(&["-copyts", "-i", text(&d.path().join("late-clock.ts")), "-c", "copy", text(files.last().unwrap())]);
    // Starts between two key frames, as a capture does.
    files.push(d.path().join("mid-picture.ts"));
    let whole = fs::read(d.path().join("plain.ts")).unwrap();
    fs::write(files.last().unwrap(), &whole[188 * (whole.len() / 188 / 10)..]).unwrap();
    // A program that writes to a pipe cannot fill in the size.
    files.push(d.path().join("piped.wav"));
    fs::write(files.last().unwrap(), ffmpeg(&["-i", text(&wav), "-f", "wav", "-"])).unwrap();
    let mut wrong = Vec::new();
    for file in &files {
        let r = find(file, &d.path().join(format!("{}.out", file.file_name().unwrap().display())), json!({}));
        println!("fine {}: {} s, {}", file.file_name().unwrap().display(), r["duration"], r["reliability"]["reasons"]);
        if warned(&r) {
            wrong.push(format!("accused {}", file.display()));
        }
    }
    for name in ["chat.wav", "plain.mka", "opus.mka", "plain.mp3", "plain.mp4", "plain.flac"] {
        let whole = fs::read(d.path().join(name)).unwrap();
        let mut dice = Dice(5);
        let mut holed = whole.clone();
        holed[whole.len() * 4 / 10..whole.len() / 2].iter_mut().for_each(|b| *b = dice.below(256) as u8);
        // Nothing in plain WAV samples can show that they are the wrong ones.
        for (how, bytes) in [("cut", whole[..whole.len() / 2].to_vec()), ("holed", holed)].into_iter().take(if name == "chat.wav" { 1 } else { 2 }) {
            let file = d.path().join(format!("{how}-{name}"));
            fs::write(&file, bytes).unwrap();
            let r = job("diarize", &d.path().join(format!("{how}-{name}.out")), json!({"file": file, "project": "p"}));
            println!("{how} {name}: {} s, {} {}{}", r["duration"], r["reliability"]["level"], r["reliability"]["reasons"], r["error"]);
            if r["error"].is_null() && (!warned(&r) || r["reliability"]["level"] == "clear") {
                wrong.push(format!("missed {how} {name}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// One side of the cable is wired backwards, so a plain mix is silent.
#[test]
fn speech_is_found_when_left_and_right_cancel() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let odd = d.path().join("odd.wav");
    ffmpeg(&["-i", text(&wav), "-af", "pan=stereo|c0=c0|c1=-1*c0", text(&odd)]);
    let (a, b) = (find(&wav, &d.path().join("o1"), json!({})), find(&odd, &d.path().join("o2"), json!({})));
    assert_eq!(b["speakers"].as_array().unwrap().len(), 2, "{}", b["reliability"]);
    assert!((at(&turns_of(&a)[0], "end") - at(&turns_of(&b)[0], "end")).abs() < 0.05);
}

#[test]
fn small_input_faults_get_plain_answers() {
    let d = tempfile::tempdir().unwrap();
    let (wav, list, out) = (d.path().join("a.wav"), d.path().join("t.json"), d.path().join("kept"));
    save(&wav, &vec![0.; RATE]);
    let mut n = 0;
    let mut with = |transcript: &str| {
        n += 1;
        fs::write(&list, transcript).unwrap();
        job("diarize", &d.path().join(format!("o{n}")), json!({"file": wav, "project": "p", "transcript": list}))
    };
    assert_eq!(with("\u{feff}{\"words\": [{\"text\": \"hi\", \"start\": 0, \"end\": 1}]}")["words"], 1);
    assert_eq!(with(r#"[{"text": "hi", "start": 0, "end": 1}]"#)["words"], 1);
    for bad in ["[1,2]", "\"x\"", "5", "null", "{}"] {
        assert_eq!(with(bad)["error"], "The words must each have text, start and end", "{bad}");
    }
    let r = job("diarize", &d.path().join("part"), json!({"file": wav, "project": "p", "track": 0.7}));
    assert_eq!(r["error"], "track must be a whole number");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("speakers.json"), "my own notes").unwrap();
    let r = job("diarize", &out, json!({"file": wav, "project": "p"}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("already holds speakers.json")), "{r}");
    assert_eq!(fs::read_to_string(out.join("speakers.json")).unwrap(), "my own notes");
}

#[test]
fn one_person_from_another_engine_does_not_talk_over_themselves() {
    let d = tempfile::tempdir().unwrap();
    let (wav, engine) = (d.path().join("a.wav"), d.path().join("engine.cmd"));
    save(&wav, &vec![0.; RATE * 3]);
    fs::write(&engine, "@echo {\"name\": \"x\", \"turns\": [{\"speaker\": 1, \"start\": 0.5, \"end\": 2}, {\"speaker\": 1, \"start\": 1, \"end\": 2.5}]}\r\n").unwrap();
    let r = job_with("diarize", &d.path().join("o"), json!({"file": wav, "project": "p", "engine": "program"}), &[("LOGICCUT_SPEAKER_ENGINE", text(&engine))]);
    assert_eq!((turns_of(&r).len(), &r["speakers"][0]["seconds"]), (1, &json!(2.0)), "{r}");
}

/// Start a job whose engine is a script with a child of its own, and stop the job once that child
/// runs. The child adds to a file about once a second.
fn stopped(folder: &Path) -> bool {
    let (wav, engine, beat) = (folder.join("a.wav"), folder.join("engine.cmd"), folder.join("beat.txt"));
    save(&wav, &vec![0.; RATE]);
    fs::write(&engine, format!("@cmd /c \"for /l %%i in (1,1,60) do @(echo x>>\"{}\" & ping -n 2 127.0.0.1 >nul)\"\r\n", text(&beat))).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-speakers")).arg("diarize").arg(folder.join("o"))
        .env("LOGICCUT_SPEAKER_ENGINE", &engine).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), json!({"file": wav, "project": "p", "engine": "program"}).to_string().as_bytes()).unwrap();
    let size = || fs::metadata(&beat).map_or(0, |m| m.len());
    let begun = (0..300).any(|_| { sleep(Duration::from_millis(100)); size() > 0 });
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(begun, "the stand-in never ran");
    sleep(Duration::from_millis(300));
    let then = size();
    sleep(Duration::from_secs(3));
    size() == then
}

#[test]
fn stopping_the_job_stops_the_engine_and_its_children() {
    let d = tempfile::tempdir().unwrap();
    assert!(stopped(d.path()), "the engine's child still runs");
}

/// The WAV another engine gets must be a real one, timed like the recording even when its clock is not.
#[test]
fn another_engine_gets_the_same_sound() {
    let d = tempfile::tempdir().unwrap();
    let (wav, _) = chat(d.path());
    let (late, engine, kept, out) = (d.path().join("late.ts"), d.path().join("engine.cmd"), d.path().join("kept.wav"), d.path().join("o1"));
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x36:r=10:d=60", "-i", text(&wav), "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-output_ts_offset", "100", text(&late)]);
    // Copied before it answers, because it is stopped as soon as it does.
    let temp = d.path().join("temp");
    fs::create_dir(&temp).unwrap();
    fs::write(&engine, format!("@for /d %%d in (\"{}\\*\") do @copy /y \"%%d\\sound.wav\" \"{}\" >nul\r\n@echo {{\"name\": \"x\", \"turns\": []}}\r\n", text(&temp), text(&kept))).unwrap();
    let r = job_with("diarize", &out, json!({"file": late, "project": "p", "engine": "program"}), &[("LOGICCUT_SPEAKER_ENGINE", text(&engine)), ("TMP", text(&temp)), ("TEMP", text(&temp))]);
    assert_eq!(r["engine"]["name"], "x", "{r}");
    assert!(fs::read_dir(&temp).unwrap().next().is_none());
    // FFmpeg reads it without a complaint and finds the length its first lines promise.
    let bytes = ffmpeg(&["-xerror", "-i", text(&kept), "-f", "s16le", "-"]).len();
    let size = fs::metadata(&kept).unwrap().len() as usize;
    assert_eq!(bytes + 44, size);
    let (a, b) = (find(&wav, &d.path().join("o2"), json!({})), find(&kept, &d.path().join("o3"), json!({})));
    println!("first turn ends at {} s, and at {} s in the copy, which is {} s long", turns_of(&a)[0]["end"], turns_of(&b)[0]["end"], b["duration"]);
    assert!((at(&b, "duration") - 60.).abs() < 0.2 && (at(&turns_of(&a)[0], "end") - at(&turns_of(&b)[0], "end")).abs() < 0.15);
    assert_eq!(b["reliability"]["level"], "clear", "{}", b["reliability"]["reasons"]);
}
