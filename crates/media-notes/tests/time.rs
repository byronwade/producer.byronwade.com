//! Timecode against a counter that ticks like a camera, one frame at a time.
mod common;
use common::*;
use media_notes::time::{Clock, Rate};
use serde_json::json;

fn clock(rate: &str, drop: Option<bool>) -> Clock {
    Clock { rate: Rate::parse(rate).unwrap(), length: i64::MAX, start: (0, 0), drop }
}

#[test]
fn every_label_of_a_counting_clock_reads_back_as_its_frame() {
    let mut labels = 0;
    for (rate, base, skip) in [("24000/1001", 24, 0), ("24", 24, 0), ("25", 25, 0), ("30000/1001", 30, 0), ("30000/1001", 30, 2), ("30", 30, 0), ("48", 48, 0), ("50", 50, 0), ("60000/1001", 60, 0), ("60000/1001", 60, 4), ("60", 60, 0), ("120", 120, 0)] {
        let c = clock(rate, None);
        let (mut h, mut m, mut s, mut f) = (0, 0, 0, 0);
        // Just over an hour, so that every tenth minute and the hour itself are passed.
        for frame in 0..base * 3700 {
            let label = format!("{h:02}:{m:02}:{s:02}{}{f:02}", if skip > 0 { ';' } else { ':' });
            assert_eq!(c.read(&label).unwrap().unwrap().frame, frame, "{rate} {label}");
            labels += 1;
            f += 1;
            if f == base {
                (f, s) = (0, s + 1);
            }
            if s == 60 {
                (s, m) = (0, m + 1);
                if m % 10 != 0 {
                    f = skip;
                }
            }
            if m == 60 {
                (m, h) = (0, h + 1);
            }
        }
    }
    println!("{labels} timecodes at 12 clocks, all exact");
}

#[test]
fn known_drop_frame_numbers_and_impossible_labels() {
    let frame = |rate: &str, t: &str| clock(rate, None).read(t).map(|r| r.unwrap().frame);
    assert_eq!(frame("30000/1001", "01:00:00;00"), Ok(107892));
    assert_eq!(frame("60000/1001", "01:00:00;00"), Ok(215784));
    assert_eq!(frame("30000/1001", "00:01:00;02"), Ok(1800));
    for (rate, t) in [("30000/1001", "00:01:00;00"), ("60000/1001", "00:01:00;03"), ("25", "00:00:10:25"), ("25", "00:00:75:00"), ("30", "00:61:00:00")] {
        assert!(frame(rate, t).is_err(), "{rate} {t}");
    }
    // A semicolon at a rate without drop frame is read plainly, and the reviewer is told.
    let odd = clock("24000/1001", None).read("00:00:10;00").unwrap().unwrap();
    assert_eq!(odd.frame, 240);
    assert!(odd.note.unwrap().contains("no drop-frame"));
}

#[test]
fn clock_times_decimals_and_captions() {
    let c = clock("30000/1001", None);
    // Minutes and seconds are real time, so 10:00 is frame 17982 and not 18000.
    for (t, frame) in [("10:00", 17982), ("0:10", 300), ("1:02:03", 111578), ("00:00:01,500", 45), ("00:00:01.500", 45)] {
        let got = c.read(t).unwrap().unwrap().frame;
        assert!((got - frame).abs() <= 1, "{t} {got} {frame}");
    }
}

#[test]
fn an_hour_start_and_the_drop_choice_are_exact() {
    let r = run("review-notes", &json!({"movie": movie(), "notes": "01:00:10:00 - 01:00:12:00 cut this", "start_timecode": "01:00:00:00"})).unwrap();
    assert_eq!(r["proposals"][0]["edit"], json!({"op": "remove", "from": 250, "to": 300}));
    assert_eq!(r["proposals"][0]["moment"]["timecode"], "01:00:10:00");
    let mut m = movie();
    m["rate"] = json!("30000/1001");
    // The same label is a different frame with and without drop frame, so the setting must decide.
    for (drop, from) in [(true, 1800), (false, 1802)] {
        let r = run("review-notes", &json!({"movie": m, "notes": "00:01:00:02 - 00:01:02:02 cut this", "drop_frame": drop})).unwrap();
        assert_eq!(r["proposals"][0]["edit"]["from"], from);
    }
    // The hour of the start is counted the same way as the times in the notes.
    let r = run("review-notes", &json!({"movie": m, "notes": "01:00:10;00 - 01:00:12;00 cut this", "start_timecode": "01:00:00:00"})).unwrap();
    assert_eq!(r["proposals"][0]["edit"], json!({"op": "remove", "from": 300, "to": 360}));
    // Without the hour, a hint says what to set.
    let r = run("review-notes", &json!({"movie": movie(), "notes": "01:00:10:00 cut\n01:00:20:00 trim"})).unwrap();
    assert!(r["hints"].to_string().contains("start_timecode"));
    assert_eq!(r["counts"]["outside"], 2);
    assert!(run("review-notes", &json!({"movie": movie(), "notes": "cut 0:10-0:12", "drop_frame": true})).is_err());
}
