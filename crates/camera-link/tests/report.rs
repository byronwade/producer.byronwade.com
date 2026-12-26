//! What the report may claim. Every film here has one known fault, or none.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::Path;

/// Fragments of about a second, like a phone's recorder makes.
const MP4_10: &str = "-c:v libx264 -preset ultrafast -g 10 -bf 0 -pix_fmt yuv420p -c:a aac -movflags frag_keyframe+delay_moov+default_base_moof";
const WEBM_10: &str = "-c:v libvpx -deadline realtime -cpu-used 8 -g 10 -c:a libopus";

fn source(seconds: u32) -> String {
    format!("-f lavfi -i testsrc2=size=320x180:rate=10:duration={seconds} -f lavfi -i sine=duration={seconds}:sample_rate=48000")
}

/// Send a film as `pieces` pieces. The phone says that it recorded for `asked` seconds and made `made` pieces.
async fn judge(make: impl FnOnce(&Path) -> Vec<u8>, pieces: usize, asked: u32, made: usize) -> Value {
    judge_with(make, pieces, asked, made, json!([])).await
}

/// `events` are the interruptions that the phone's page noticed.
async fn judge_with(make: impl FnOnce(&Path) -> Vec<u8>, pieces: usize, asked: u32, made: usize, events: Value) -> Value {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = make(t.folder.path());
    let pieces = split(&all, pieces);
    let mut phone = phone();
    phone["recording"]["asked"]["seconds"] = asked.into();
    phone["recording"]["seconds"] = asked.into();
    phone["recording"]["pieces"] = made.into();
    phone["events"] = events;
    t.send(TAKE, &cookie, &pieces).await;
    let v = t.check(TAKE, &cookie, &pieces, false, phone).await;
    assert_eq!(v["stage"], "done", "{}", v["error"]);
    println!("{}: {}", mark(&v, "Complete"), row(&v, "Complete"));
    v
}

fn lacks(v: &Value, what: &str) {
    let said = row(v, "Complete");
    assert!(said.starts_with("No. ") && said.contains(what), "{said}");
    assert_eq!((mark(v, "Complete"), &v["report"]["complete"]), ("bad", &json!("no")));
}

/// Something may be lost, and the PC cannot tell.
fn unsure(v: &Value, what: &str) {
    let said = row(v, "Complete");
    assert!(said.starts_with("Not sure. ") && said.contains(what) && said.ends_with(" Play the file to be sure."), "{said}");
    assert_eq!((mark(v, "Complete"), &v["report"]["complete"]), ("note", &json!("unsure")));
}

fn complete(v: &Value) {
    assert_eq!((row(v, "Complete"), mark(v, "Complete")), ("Yes", "good"));
    assert_eq!((&v["report"]["complete"], &v["report"]["why"]), (&json!("yes"), &json!("")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_size_that_changes_is_never_called_good() {
    for (part, encode, name, join) in [("webm", WEBM_10, "both.webm", ""), ("ts", "-c:v libx264 -preset ultrafast -g 10 -bf 0 -pix_fmt yuv420p -c:a aac", "both.mp4", " -bsf:a aac_adtstoasc -movflags frag_keyframe+delay_moov+default_base_moof")] {
        let make = |folder: &Path| {
            for (n, size) in ["1280x720", "320x180"].iter().enumerate() {
                film(folder, &format!("{n}.{part}"), &format!("-f lavfi -i testsrc2=size={size}:rate=10:duration=2 -f lavfi -i sine=duration=2:sample_rate=48000 {encode}"));
            }
            std::fs::write(folder.join("list.txt"), format!("file 0.{part}\nfile 1.{part}\n")).unwrap();
            film(folder, name, &format!("-f concat -i list.txt -c copy{join}"))
        };
        let v = judge(make, 4, 4, 4).await;
        let said = row(&v, "Picture size");
        assert!(said.contains("1280 × 720 for 20") && said.contains("320 × 180 for 20"), "{name}: {said}");
        assert_eq!(mark(&v, "Picture size"), "bad");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn time_that_is_missing_is_never_called_even() {
    // On time: 19.8 of the 29.9 s from the first picture to the last, and 8.8 of 9.9 s.
    for (length, from, to, share) in [(30, 10, 20, 66), (10, 4, 5, 88)] {
        let hole = format!("{} -vf select='lt(t,{from})+gte(t,{to})' -af aselect='lt(t,{from})+gte(t,{to})' -fps_mode passthrough -enc_time_base 1:90000 {MP4_10}", source(length));
        let v = judge(|f| film(f, "hole.mp4", &hole), 6, length, 6).await;
        assert!(row(&v, "Frame timing").starts_with("Uneven"), "{}", row(&v, "Frame timing"));
        assert_eq!(mark(&v, "Frame timing"), "bad");
        lacks(&v, &format!("There is no picture for {}.0 s, starting at {from}.0 s.", to - from));
        lacks(&v, &format!("There is no sound for {}.0 s, starting at {from}.0 s.", to - from));
        assert!(row(&v, "Frame timing").contains(&format!("on time for {share}% of the recording")), "{}", row(&v, "Frame timing"));
        assert!(row(&v, "Frame timing").contains(&format!(" at {from}.0 s")), "{}", row(&v, "Frame timing"));
    }
    // Half a second is a fault to see, not lost footage.
    let v = judge(|f| film(f, "jump.mp4", &format!("{} -vf select='lt(t,4)+gte(t,4.5)' -fps_mode passthrough -enc_time_base 1:90000 {MP4_10}", source(10))), 6, 10, 6).await;
    assert!(row(&v, "Frame timing").starts_with("Uneven"), "{}", row(&v, "Frame timing"));
    assert_eq!(mark(&v, "Frame timing"), "note");
    complete(&v);
}

/// Each break is shorter than a second. Together they are almost half of the recording.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn many_short_breaks_add_up() {
    // From 0.95 to 1.85 s, from 2.95 to 3.85 s, and so on: 6 breaks of 0.9 s in 12 s.
    let hole = "'lt(mod(t,2),0.95)+gte(mod(t,2),1.85)'";
    let (picture, sound) = (format!("-vf select={hole}"), format!("-af aselect={hole}"));
    let no_picture = "There is no picture for 5.4 s in all. The longest stretch is 0.9 s, starting at 1.0 s.";
    let no_sound = "There is no sound for 5.4 s in all. The longest stretch is 0.9 s, starting at ";
    for (cut, says, not) in [(picture.clone(), vec![no_picture], "no sound"), (sound.clone(), vec![no_sound], "no picture"), (format!("{picture} {sound}"), vec![no_picture, no_sound], "Yes")] {
        let v = judge(|f| film(f, "breaks.mp4", &format!("{} {cut} -fps_mode passthrough -enc_time_base 1:90000 {MP4_10}", source(12))), 6, 12, 6).await;
        for what in says {
            lacks(&v, what);
        }
        assert!(!row(&v, "Complete").contains(not), "{}", row(&v, "Complete"));
    }
    // Every other bit of sound is gone. No break is long enough to be named.
    let v = judge(|f| film(f, "bits.mp4", &format!("{} {MP4_10} -bsf:a noise=drop=mod(n\\,2)", source(12))), 6, 12, 6).await;
    lacks(&v, "There is no sound for 6.0 s in all, in very short breaks.");
}

/// The time after "for" in the sentence that starts with `what`, and the one after "starting at".
fn stretch(said: &str, what: &str) -> (f64, f64) {
    let rest = &said[said.find(what).unwrap_or_else(|| panic!("{what}: {said}")) + what.len()..];
    let after = |word: &str| rest.split_once(word).unwrap().1.split_once(" s").unwrap().0.parse().unwrap();
    (after(" for "), after("starting at "))
}

/// A paused camera or microphone can go on writing. The time is there, but nothing is in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn black_still_or_silent_stretches_are_never_called_complete() {
    let black = |when: &str| format!("-vf drawbox=color=black:t=fill:enable='{when}'");
    let silent = |when: &str| format!("-af volume=enable='{when}':volume=0");
    let still = "The picture is black or does not change";
    let quiet = "The sound is silent";
    for (how, says) in [
        (black("between(t,4,7.95)"), vec![(still, 4., 4.)]),
        ("-vf select='lt(t,4)+gte(t,8)',fps=10".into(), vec![(still, 4., 4.)]),
        (silent("between(t,4,8)"), vec![(quiet, 4., 4.)]),
        // Until the end, as when a phone is locked and never comes back.
        (format!("{} {}", black("gte(t,4)"), silent("gte(t,4)")), vec![(still, 8., 4.), (quiet, 8., 4.)]),
        (format!("{} {}", black("1"), silent("1")), vec![(still, 12., 0.), (quiet, 12., 0.)]),
        // Short ones add up too: 6 of 0.9 s.
        (format!("{} {}", black("gte(mod(t,2),1.05)"), silent("gte(mod(t,2),1.1)")), vec![(still, 5.4, 1.1), (quiet, 5.4, 1.1)]),
    ] {
        for (name, encode) in [("a.mp4", MP4_10), ("a.webm", WEBM_10)] {
            let v = judge(|f| film(f, name, &format!("{} {how} {encode}", source(12))), 6, 12, 6).await;
            let said = row(&v, "Complete");
            for &(what, seconds, at) in &says {
                unsure(&v, what);
                let (found, from) = stretch(said, what);
                // Opus lets a tone fade for up to 0.2 s each time.
                let pauses = if seconds == 5.4 { 6. } else { 1. };
                assert!(found <= seconds + 0.05 && found >= seconds - 0.2 * pauses && (pauses > 1. || (from - at).abs() <= 0.2), "{name}: {said}");
            }
            assert_eq!(said.matches(" for ").count(), says.len(), "{name}: {said}");
        }
    }
}

/// The phone's page sees that it was hidden or that the camera was paused. The file may look whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interruption_is_never_called_complete() {
    let whole = |f: &Path| film(f, "a.mp4", &format!("{} {MP4_10}", source(6)));
    let hidden = "The page was hidden or the screen locked";
    let v = judge_with(whole, 4, 6, 4, json!([{"at": 2.2, "what": hidden}, {"at": 2.3, "what": "The camera was paused by the system."}, {"at": 4.8, "what": hidden}])).await;
    unsure(&v, &format!("{hidden} at 2 s. The camera was paused by the system at 2 s. Play"));
    assert_eq!(row(&v, "Interruptions"), format!("{hidden} at 2 s. The camera was paused by the system at 2 s. {hidden} at 5 s."));
    // Before the recording and after its end nothing can be lost. One that comes late in a long list still counts.
    let mut early: Vec<Value> = (0..60).map(|_| json!({"at": null, "what": hidden})).collect();
    early.push(json!({"at": 6.4, "what": hidden}));
    complete(&judge_with(whole, 4, 6, 4, json!(early)).await);
    early.push(json!({"at": 5.9, "what": "The microphone was paused by the system"}));
    unsure(&judge_with(whole, 4, 6, 4, json!(early)).await, "The microphone was paused by the system at 6 s.");
    // What is certain comes first, and the reason stays with it.
    let v = judge_with(whole, 4, 10, 4, json!([{"at": 5.8, "what": hidden}])).await;
    lacks(&v, &format!("It is 6.0 s long, and 10 s were asked for. {hidden} at 6 s."));
}

/// When the PC could not look, it must say so.
#[test]
fn a_look_that_failed_is_never_called_complete() {
    let film = |still: Value, silent: Value| serde_json::from_value(json!({"length": 6., "frames": 60, "frames_decoded": 60, "picture": {"empty": still}, "audio": {"seconds": 6., "track": {"empty": silent}}})).unwrap();
    let about = serde_json::from_value(json!({"id": "", "device": "", "name": "", "role": "", "system": "", "started": 0, "date": ""})).unwrap();
    let none = json!({"seconds": 0.});
    for (still, silent, says) in [(none.clone(), none.clone(), "yes"), (none.clone(), Value::Null, "unsure"), (Value::Null, none.clone(), "unsure"), (Value::Null, Value::Null, "unsure")] {
        let report = camera_link::report::build(&about, &film(still, silent), &Default::default(), &json!({}), &json!({}));
        assert_eq!(report["complete"], says, "{}", report["rows"][0]["value"]);
        assert_eq!(report["rows"][0]["value"].as_str().unwrap().contains("This PC could not look for black, still or silent stretches."), says != "yes");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recording_shorter_than_the_test_is_never_called_complete() {
    let v = judge(|f| film(f, "short.mp4", &format!("{} {MP4_10}", source(4))), 4, 10, 10).await;
    lacks(&v, "It is 4.0 s long, and 10 s were asked for.");
    lacks(&v, "The device made 10 pieces, and 4 reached the PC.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sound_that_stops_or_never_was_is_told() {
    let v = judge(|f| film(f, "early.mp4", &format!("-f lavfi -i testsrc2=size=320x180:rate=10:duration=10 -f lavfi -i sine=duration=1:sample_rate=48000 {MP4_10}")), 5, 10, 5).await;
    lacks(&v, "There is no sound for 9.0 s, starting at 1.0 s.");
    assert_eq!(mark(&v, "Sound"), "bad");
    let v = judge(|f| film(f, "silent.mp4", &format!("-f lavfi -i testsrc2=size=320x180:rate=10:duration=6 -an {MP4_10}")), 5, 6, 5).await;
    lacks(&v, "It has no sound.");
    assert!(!row(&v, "End removed on purpose").contains("sound"), "{}", row(&v, "End removed on purpose"));
    // The sound is there, but its content is noise: all of it, or only the first 4.2 s.
    for (amount, says) in [("1", "Its sound cannot be played."), ("lt(n\\,200)", "There is no sound for 4.2 s, starting at 0.0 s.")] {
        let v = judge(|f| {
            film(f, "good.mp4", &format!("{} {MP4_10}", source(6)));
            film(f, "noise.mp4", &format!("-i good.mp4 -c copy -bsf:a noise=amount={amount} -movflags frag_keyframe+delay_moov+default_base_moof"))
        }, 5, 6, 5).await;
        let said = row(&v, "Sound");
        let kbps: f64 = said.split(", ").find_map(|part| part.strip_suffix(" kbps")).unwrap().parse().unwrap();
        assert!(mark(&v, "Sound") == "bad" && kbps < 400., "{said}");
        lacks(&v, says);
        assert!(!row(&v, "Complete").contains("late"), "{}", row(&v, "Complete"));
        assert_eq!(mark(&v, "Plays from start to end"), "bad", "the damage is told: {}", row(&v, "Plays from start to end"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_start_is_told_with_its_place() {
    for (picture, sound, says) in [("2", "0", "There is no picture for 2.0 s, starting at 0.0 s."), ("0", "2", "There is no sound for 2.0 s, starting at 0.0 s.")] {
        let how = format!("-itsoffset {picture} -f lavfi -i testsrc2=size=320x180:rate=10:duration=6 -itsoffset {sound} -f lavfi -i sine=duration=6:sample_rate=48000 {MP4_10}");
        lacks(&judge(|f| film(f, "late.mp4", &how), 4, 6, 4).await, says);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whole_recordings_are_called_complete() {
    let uneven = UNEVEN.join(" ");
    for (name, how) in [("a.mp4", format!("{} {MP4_10}", source(4))), ("a.webm", format!("{} {WEBM_10}", source(4))),
        ("uneven.mp4", format!("-f lavfi -i testsrc2=size=320x180:rate=30:duration=4 -f lavfi -i sine=duration=4:sample_rate=48000 {uneven}"))] {
        let v = judge(|f| film(f, name, &how), 4, 4, 4).await;
        complete(&v);
        assert_eq!(row(&v, "Picture size"), "320 × 180", "{name}");
    }
    // This file rounds its times, which leaves a tiny hole after almost every bit of sound.
    let rounded = format!("{} -c:v libvpx -deadline realtime -cpu-used 8 -g 10 -c:a aac -f matroska", source(100));
    complete(&judge(|f| film(f, "rounded.webm", &rounded), 4, 100, 4).await);
    // A busy phone stamps some of its sound late. Nothing is missing, because the next bit makes up for it.
    let late = format!("{} {MP4_10} -bsf:a setts=ts=TS+600*eq(mod(N\\,4)\\,1)", source(20));
    complete(&judge(|f| film(f, "late.mp4", &late), 4, 20, 4).await);
    // Held upright: the file stores the picture on its side with a note to turn it.
    let upright = |f: &Path| {
        film(f, "side.mp4", &format!("{} {MP4_10}", source(4)));
        film(f, "upright.mp4", "-display_rotation:v:0 90 -i side.mp4 -c copy -movflags frag_keyframe+delay_moov+default_base_moof")
    };
    let v = judge(upright, 4, 4, 4).await;
    assert_eq!((row(&v, "Complete"), row(&v, "Picture size")), ("Yes", "180 × 320"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_recording_says_nothing_about_a_missing_end() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = film(t.folder.path(), "short.mp4", &format!("{} {MP4_10}", source(2)));
    // A browser can hand over the header alone first. Half of that is all that is left without the end.
    let header = all.windows(4).position(|w| w == b"moof").unwrap() - 4;
    let pieces = [&all[..header], &all[header..]];
    t.send(TAKE, &cookie, &pieces).await;
    let mut phone = phone();
    phone["events"] = serde_json::json!([{"at": null, "what": "The page was hidden"}, {"at": 1.2, "what": "This device ran out of room."}]);
    let v = t.check(TAKE, &cookie, &pieces, true, phone).await;
    assert_eq!((row(&v, "End removed on purpose"), mark(&v, "End removed on purpose")), ("Not tried. The recording is too short for that.", "note"));
    assert_eq!(row(&v, "Interruptions"), "The page was hidden before the recording. This device ran out of room at 1 s.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_never_shows_a_folder_of_this_pc() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let mut junk = b"\0\0\0\x18ftypisom\0\0\0\0isomiso2".to_vec();
    junk.extend((0..5000u32).map(|n| (n * 31 % 251) as u8));
    t.send(TAKE, &cookie, &[&junk]).await;
    let v = t.finish(&cookie, &[&junk], false).await;
    let said = v["error"].as_str().unwrap();
    println!("{said}");
    assert_eq!(v["stage"], "failed");
    for part in ["\\", "/", "Users", "Results", &t.folder.path().file_name().unwrap().to_string_lossy()] {
        assert!(!said.contains(part), "{said}");
    }
}
