//! Recordings that were only half copied, next to whole ones that merely look odd.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const LONG: f64 = 40.;

fn film(folder: &Path, name: &str, extra: &[&str]) -> PathBuf {
    let p = folder.join(name);
    let mut args = vec!["-f", "lavfi", "-i", "testsrc2=s=160x90:r=25:d=40", "-f", "lavfi", "-i", "sine=f=440:d=40"];
    if name.ends_with("wav") || name.ends_with("mp3") || name.ends_with("flac") {
        args.drain(..4);
    } else {
        args.extend(["-c:v", "libx264", "-preset", "ultrafast"]);
    }
    args.extend(extra);
    ffmpeg(&args, &p);
    p
}

/// A copy that stopped halfway, and one whose size was set aside before it stopped.
fn damage(file: &Path) -> [PathBuf; 2] {
    let bytes = std::fs::read(file).unwrap();
    let name = file.file_name().unwrap().to_str().unwrap();
    let half = &bytes[..bytes.len() / 2];
    let mut zeros = half.to_vec();
    zeros.resize(bytes.len(), 0);
    [("half", half.to_vec()), ("zeros", zeros)].map(|(k, b)| {
        let p = file.with_file_name(format!("{k}-{name}"));
        std::fs::write(&p, b).unwrap();
        p
    })
}

fn ask(folder: &Path, file: &Path, extra: Value) -> Value {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut config = json!({"file": file, "words": spoken("Where is the boat?").0, "brief": "boat", "minimum_match": 0.1});
    config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    job("selects", &folder.join(format!("job{}", COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))), &config)
}

#[test]
fn a_half_copied_recording_is_named_and_a_whole_one_is_not() {
    let d = tempfile::tempdir().unwrap();
    let sound: &[&str] = &[];
    for (name, extra) in [("a.mp4", &["-movflags", "+faststart", "-c:a", "aac"][..]), ("a.mov", &["-movflags", "+faststart", "-c:a", "pcm_s16le"]), ("a.mkv", &["-c:a", "aac"]), ("a.avi", &["-c:a", "pcm_s16le"]), ("a.wav", sound), ("a.mp3", sound), ("a.flac", sound)] {
        let whole = film(d.path(), name, extra);
        let r = ask(d.path(), &whole, json!({}));
        assert!(r["error"].is_null() && !warned(&r, "not complete"), "control {name}: {r}");
        for bad in damage(&whole) {
            let shown = bad.file_name().unwrap().to_str().unwrap();
            // Raw silence and a blank tail are the same bytes, so this one cannot be told.
            if shown == "zeros-a.wav" {
                continue;
            }
            let r = ask(d.path(), &bad, json!({}));
            assert!(warned(&r, &format!("{shown} is not complete")) && warned(&r, "should last 40"), "{shown}: {}", r["warnings"]);
            // Handles must not reach into the part that is missing.
            for c in items(&r["timeline"]["clips"]) {
                assert!(n(&c["out"]) + n(&c["handles"]["after"]) < 0.6 * LONG);
            }
            // With words from the missing part the file is to blame, not the transcript.
            let mut words = spoken("Where is the boat?").0;
            words.push(json!({"text": "Gone.", "start": 35, "end": 35.5}));
            let e = ask(d.path(), &bad, json!({"words": words}));
            assert!(e["error"].as_str().is_some_and(|e| e.contains(shown) && e.contains("copy it again")), "{e}");
        }
    }
}

/// These kinds of file have no length to compare with, so the person is told that instead.
#[test]
fn a_file_that_cannot_be_checked_says_so() {
    let d = tempfile::tempdir().unwrap();
    let whole = film(d.path(), "a.ts", &["-c:a", "aac"]);
    for file in [&whole, &damage(&whole)[0]] {
        assert!(warned(&ask(d.path(), file, json!({})), "a half copy cannot be noticed"));
    }
    assert!(!warned(&ask(d.path(), &film(d.path(), "b.mp4", &[]), json!({})), "cannot be noticed"), "control");
}

/// Only the sound stops: its packets are blank from ten seconds on, and the picture is whole.
#[test]
fn sound_that_stops_early_is_told_apart_from_the_picture() {
    let d = tempfile::tempdir().unwrap();
    let whole = film(d.path(), "talk.mp4", &["-c:a", "aac"]);
    let list = std::process::Command::new("ffprobe").args(["-v", "error", "-select_streams", "a", "-show_entries", "packet=pts_time,size,pos", "-of", "csv=p=0"]).arg(&whole).output().unwrap();
    let mut bytes = std::fs::read(&whole).unwrap();
    for l in String::from_utf8(list.stdout).unwrap().lines() {
        let p: Vec<f64> = l.split(',').filter_map(|p| p.parse().ok()).collect();
        if p[0] >= 10. {
            bytes[p[2] as usize..(p[2] + p[1]) as usize].fill(0);
        }
    }
    let bad = d.path().join("mute.mp4");
    std::fs::write(&bad, bytes).unwrap();
    let r = ask(d.path(), &bad, json!({}));
    assert!(warned(&r, "mute.mp4 is not complete. Its sound should last 40.0 seconds, but only the first 10."), "{}", r["warnings"]);
}

#[test]
fn odd_but_whole_recordings_are_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let whole = film(d.path(), "whole.mp4", &["-c:a", "aac"]);
    let whole = whole.to_str().unwrap();
    let screen = "testsrc2=s=160x90:r=25:d=60,select='lt(mod(t,20),1)'";
    let cases: [(&str, Vec<&str>); 7] = [
        ("short-sound.mp4", vec!["-i", whole, "-f", "lavfi", "-i", "sine=d=12", "-map", "0:v", "-map", "1:a", "-c:v", "copy"]),
        ("short-sound.mkv", vec!["-i", whole, "-f", "lavfi", "-i", "sine=d=12", "-map", "0:v", "-map", "1:a", "-c:v", "copy"]),
        ("screen.mp4", vec!["-f", "lavfi", "-i", screen, "-f", "lavfi", "-i", "sine=d=60", "-fps_mode", "vfr", "-c:v", "libx264"]),
        ("screen.mkv", vec!["-f", "lavfi", "-i", screen, "-f", "lavfi", "-i", "sine=d=60", "-fps_mode", "vfr", "-c:v", "libx264"]),
        ("black.mov", vec!["-f", "lavfi", "-i", "color=c=black:s=160x90:d=40", "-f", "lavfi", "-i", "anullsrc=d=40", "-c:v", "libx264", "-c:a", "pcm_s16le"]),
        ("trimmed.mp4", vec!["-ss", "7.3", "-i", whole, "-c", "copy"]),
        ("late.mp4", vec!["-itsoffset", "3", "-i", whole, "-i", whole, "-map", "0:v", "-map", "1:a", "-c", "copy"]),
    ];
    for (name, args) in cases {
        let p = d.path().join(name);
        ffmpeg(&args, &p);
        let r = ask(d.path(), &p, json!({}));
        assert!(r["error"].is_null() && !warned(&r, "not complete"), "{name}: {r}");
    }
}

#[test]
fn a_half_copied_camera_or_sound_recording_is_named_in_multicam() {
    let d = tempfile::tempdir().unwrap();
    let (one, two) = (film(d.path(), "one.mp4", &["-movflags", "+faststart"]), film(d.path(), "two.mp4", &["-movflags", "+faststart"]));
    let clean = film(d.path(), "clean.flac", &[]);
    let turns = json!([{"speaker": "A", "start": 0.5, "end": 9}, {"speaker": "B", "start": 9, "end": 18}]);
    let run = |name: &str, two: &Path, audio: &Path| ok("multicam", &d.path().join(name), &json!({"cameras": [{"file": one, "speakers": ["A"]}, {"file": two, "speakers": ["B"], "duration": LONG}], "audio": audio, "turns": turns}));
    assert!(!warned(&run("a", &two, &clean), "not complete"), "control");
    assert!(warned(&run("b", &damage(&two)[0], &clean), "Camera 2: half-two.mp4 is not complete"));
    assert!(warned(&run("c", &two, &damage(&clean)[0]), "The sound recording: half-clean.flac is not complete"));
}

/// FFprobe only guesses how long these are, so neither a whole one nor a half one is called damaged.
#[test]
fn a_guessed_length_is_no_proof_that_a_file_is_cut_off() {
    let d = tempfile::tempdir().unwrap();
    // Loud noise for a third and near silence after it, so a guess from the size is far off.
    let noise = "anoisesrc=d=60:a=0.5:r=44100,volume='if(lt(t,20),1,0.0001)':eval=frame";
    let film = |name: &str, extra: &[&str]| {
        let p = d.path().join(name);
        ffmpeg(&[&["-f", "lavfi", "-i", noise][..], extra].concat(), &p);
        p
    };
    for whole in [film("a.aac", &[]), film("vbr.mp3", &["-q:a", "4", "-write_xing", "0"]), film("cbr.mp3", &["-b:a", "96k", "-write_xing", "0"])] {
        for file in [&whole, &damage(&whole)[0]] {
            let r = ask(d.path(), file, json!({}));
            assert!(r["error"].is_null() && warned(&r, "a half copy cannot be noticed") && !warned(&r, "not complete"), "{}: {r}", file.display());
        }
        // The guess is not used to refuse words either.
        let mut words = spoken("Where is the boat?").0;
        words.push(json!({"text": "Gone.", "start": 58, "end": 58.5}));
        let r = ask(d.path(), &whole, json!({"words": words}));
        assert!(r["error"].is_null(), "{}: {r}", whole.display());
    }
    let normal = ask(d.path(), &film("normal.mp3", &["-q:a", "4"]), json!({}));
    assert!(!warned(&normal, "cannot be noticed") && !warned(&normal, "not complete"), "control: {}", normal["warnings"]);
}

#[test]
fn a_cut_w64_is_named_and_a_long_blank_tail_is_mentioned() {
    let d = tempfile::tempdir().unwrap();
    let make = |name: &str, extra: &[&str]| {
        let p = d.path().join(name);
        ffmpeg(&[&["-f", "lavfi", "-i", "sine=f=440:d=40"][..], extra].concat(), &p);
        p
    };
    for whole in [make("a.w64", &[]), make("a.wav", &[]), make("big.wav", &["-rf64", "always"]), make("a.aiff", &[])] {
        let r = ask(d.path(), &whole, json!({}));
        assert!(!["not complete", "exactly zero", "cannot be noticed"].iter().any(|w| warned(&r, w)), "control {}: {}", whole.display(), r["warnings"]);
        let [half, zeros] = damage(&whole);
        let shown = half.file_name().unwrap().to_str().unwrap();
        assert!(warned(&ask(d.path(), &half, json!({})), &format!("{shown} is not complete")), "{shown}");
        let r = ask(d.path(), &zeros, json!({}));
        assert!(r["error"].is_null() && warned(&r, "are exactly zero") && warned(&r, "half copied") && warned(&r, "The last 20.0 seconds"), "{}: {}", zeros.display(), r["warnings"]);
    }
    // A short rest at the end is nothing to worry about.
    let rest = ask(d.path(), &make("rest.wav", &["-af", "apad=pad_dur=1.5"]), json!({}));
    assert!(!warned(&rest, "exactly zero"), "{}", rest["warnings"]);
}

/// The index of an ordinary mp4 comes last, so nothing of a half copied one can be read.
#[test]
fn a_file_that_cannot_be_read_is_named() {
    let d = tempfile::tempdir().unwrap();
    let e = ask(d.path(), &damage(&film(d.path(), "plain.mp4", &["-c:a", "aac"]))[0], json!({}));
    assert!(e["error"].as_str().is_some_and(|e| e.contains("half-plain.mp4") && e.contains("half copied")), "{e}");
}

/// The header of an MP4 written in pieces knows only its first ones, so half of it looks whole.
#[test]
fn an_mp4_written_in_pieces_says_that_its_end_cannot_be_checked() {
    let d = tempfile::tempdir().unwrap();
    for (name, flags) in [("a.mp4", "frag_keyframe+empty_moov"), ("b.mp4", "frag_keyframe"), ("c.mov", "frag_keyframe+empty_moov+default_base_moof")] {
        let whole = film(d.path(), name, &["-g", "25", "-c:a", "aac", "-movflags", flags]);
        let [half, zeros] = damage(&whole);
        for file in [&whole, &half] {
            let r = ask(d.path(), file, json!({}));
            let shown = file.file_name().unwrap().to_str().unwrap();
            assert!(r["error"].is_null() && warned(&r, &format!("The end of {shown} could not be checked")) && !warned(&r, "not complete"), "{shown}: {r}");
        }
        let r = ask(d.path(), &zeros, json!({}));
        assert!(warned(&r, "could not be checked") || warned(&r, "exactly zero") || warned(&r, "not complete"), "{name} with a blank end: {r}");
    }
    for (name, flags) in [("plain.mp4", "faststart"), ("last.mov", "use_metadata_tags")] {
        let r = ask(d.path(), &film(d.path(), name, &["-c:a", "aac", "-movflags", flags]), json!({}));
        assert!(!warned(&r, "could not be checked") && !warned(&r, "not complete"), "control {name}: {}", r["warnings"]);
    }
}

/// These files do state their length. It is only not used here, so nothing is claimed about the file.
#[test]
fn a_length_that_was_not_checked_is_not_called_missing() {
    let d = tempfile::tempdir().unwrap();
    let wav = film(d.path(), "a.wav", &[]);
    let mut bytes = std::fs::read(&wav).unwrap();
    bytes[4..8].copy_from_slice(&3_000_000_000u32.to_le_bytes());
    let big = d.path().join("big.wav");
    std::fs::write(&big, bytes).unwrap();
    let wma = d.path().join("a.wma");
    ffmpeg(&["-f", "lavfi", "-i", "sine=f=440:d=40"], &wma);
    for file in [&big, &damage(&wma)[0]] {
        let r = ask(d.path(), file, json!({}));
        assert!(warned(&r, "could not be checked") && !warned(&r, "does not say"), "{}: {}", file.display(), r["warnings"]);
    }
}
/// A file written as a live stream has no length in it, so the given one is used and that is said.
#[test]
fn a_given_length_that_could_not_be_checked_is_told() {
    let d = tempfile::tempdir().unwrap();
    let live = film(d.path(), "live.mkv", &["-live", "1"]);
    let r = ask(d.path(), &live, json!({"duration": 30}));
    assert!(warned(&r, "its length could not be checked, so the given 30.0 seconds were used") && !warned(&r, "does not say"), "{r}");
    let r = ok("multicam", &d.path().join("cams"), &json!({"turns": [{"speaker": "A", "start": 0, "end": 10}, {"speaker": "B", "start": 10, "end": 20}],
        "cameras": [{"id": "A", "file": live, "speakers": ["A"], "duration": 30}, {"id": "B", "file": live, "speakers": ["B"], "duration": 30}], "audio": live}));
    assert!(warned(&r, "A: its length could not be checked, so the given 30.0 seconds were used") && warned(&r, "The length of the sound recording could not be checked"), "{}", r["warnings"]);
    assert!(!warned(&r, "does not say"), "{}", r["warnings"]);
}
