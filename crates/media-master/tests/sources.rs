//! Damaged, uneven and oddly named sources, and how their timing carries over.
mod common;
use common::*;
use serde_json::{json, Value};

#[test]
fn a_gap_in_a_long_recording_keeps_sound_in_step() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("gap.mov");
    // One second is missing at 100 s of 1200 s. Flash and click share the 1100 s mark.
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=32x32:r=5:d=1200,drawbox=t=fill:c=white:enable='between(n,5500,5504)',select='not(between(n,500,504))'",
        "-f", "lavfi", "-i", "aevalsrc='if(between(t,1100,1100.1),0.8,0)':s=8000:d=1200", "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le"], &src);
    let (a, b) = flash_and_click(&src);
    assert!((a - b).abs() < 0.01, "fixture {a} {b}");
    let r = good("master", &d.path().join("m"), json!({"file": src}));
    let (a, b) = flash_and_click(&path(&r["output"]));
    assert!((a - b).abs() < 0.21, "flash at {a}, click at {b}, notes {}", r["notes"]);
}

#[test]
fn a_very_uneven_recording_is_noticed() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("vfr.mov");
    // About 40 pictures a second for 20 s, then about 20, on a fine clock as screen recorders write.
    // FFmpeg reports such a file as 2000 frames a second, which the program throws away.
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=64x64:r=1000:d=40,select='eq(n,0)+gte(n-prev_selected_n,if(lt(n,20000),15,45)+mod(prev_selected_n*7,17))',drawbox=t=fill:c=white:enable='gte(t,30)'",
        "-f", "lavfi", "-i", "aevalsrc='if(between(t,30,30.1),0.8,0)':s=8000:d=40", "-fps_mode", "vfr", "-video_track_timescale", "90000", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le"], &src);
    let (a, b) = flash_and_click(&src);
    assert!((a - b).abs() < 0.06, "fixture {a} {b}");
    let m = job("master", &d.path().join("m"), json!({"file": src}));
    // The review copy skips the frame rate check that stops the master, so it shows the sync.
    let r = good("review", &d.path().join("r"), json!({"file": src, "timecode": false}));
    let (a, b) = flash_and_click(&path(&r["output"]));
    assert!((a - b).abs() < 0.1, "flash at {a}, click at {b}, notes {}, master says {}", r["notes"], m["error"]);
    assert!(m["error"].is_null(), "{m}");
}

#[test]
fn a_damaged_source_is_not_called_a_finished_master() {
    let d = tempfile::tempdir().unwrap();
    let (whole, half) = (d.path().join("whole.mp4"), d.path().join("half.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=10", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart"], &whole);
    let b = std::fs::read(&whole).unwrap();
    std::fs::write(&half, &b[..b.len() / 2]).unwrap();
    let r = job("master", &d.path().join("m"), json!({"file": half}));
    let said = r["error"].is_string() || ["damaged", "incomplete", "truncated", "cut short", "missing"].iter().any(|w| r["notes"].to_string().contains(w));
    assert!(said, "{} of 300 frames, with only these notes: {}", r["picture"]["frames"], r["notes"]);
}

#[test]
fn whole_files_are_never_called_damaged_or_uneven() {
    let d = tempfile::tempdir().unwrap();
    let whole = d.path().join("whole.mp4");
    // B-frames, sound and a rate that Matroska can only store rounded to the millisecond.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24000/1001:d=10", "-f", "lavfi", "-i", "sine=d=10", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], &whole);
    for kind in ["mp4", "mkv", "ts", "avi", "mov"] {
        let src = d.path().join(format!("copy.{kind}"));
        ffmpeg(&["-i", whole.to_str().unwrap(), "-c", "copy"], &src);
        let r = good("master", &d.path().join(kind), json!({"file": src}));
        let said = r["notes"].to_string();
        println!("{kind}: {} frames, {said}", r["picture"]["frames"]);
        assert!(r["checks"]["source_error"].is_null() && !said.contains("damaged") && !said.contains("uneven"), "{kind}: {said}");
        assert_eq!((r["picture"]["frames"].as_u64(), text(&r["picture"]["frame_rate"])), (Some(240), "24000/1001"), "{kind}");
    }
}

#[test]
fn damage_in_the_middle_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("a.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=10", "-f", "lavfi", "-i", "sine=d=10", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart"], &src);
    let mut b = std::fs::read(&src).unwrap();
    let n = b.len();
    for (i, v) in b[n * 2 / 5..n * 2 / 5 + n / 6].iter_mut().enumerate() { *v = (i * i / 7 % 251) as u8 }
    std::fs::write(&src, b).unwrap();
    for preset in ["master", "review", "inspect"] {
        let r = good(preset, &d.path().join(preset), json!({"file": src}));
        println!("{preset}: {}", r["notes"]);
        assert!(r["notes"].to_string().contains("The source looks damaged"), "{preset}: {}", r["notes"]);
        if preset == "master" { assert!(r["notes"].to_string().contains("sound of the source looks damaged")) }
    }
}

/// A transport stream has no table of contents, so one that ends with a whole picture is simply a shorter file.
#[test]
#[ignore = "fails: nothing in such a file says that more should follow"]
fn a_transport_stream_cut_between_pictures_is_noticed() {
    let d = tempfile::tempdir().unwrap();
    let (whole, half) = (d.path().join("whole.ts"), d.path().join("half.ts"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=10", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &whole);
    let b = std::fs::read(&whole).unwrap();
    // Cut where the next picture starts. FFmpeg puts the first stream on id 0x100.
    let starts = |p: &[u8]| p[1] & 0x40 != 0 && (p[1] & 0x1f, p[2]) == (1, 0);
    let cut = b.chunks(188).enumerate().position(|(i, p)| i * 188 > b.len() / 2 && starts(p)).unwrap();
    std::fs::write(&half, &b[..cut * 188]).unwrap();
    let r = good("master", &d.path().join("m"), json!({"file": half}));
    assert!(r["notes"].to_string().contains("damaged"), "{} of 300 frames, {}", r["picture"]["frames"], r["notes"]);
}

/// Most cuts leave a hole in the times, because pictures are stored out of order. The rest cannot be told from a
/// shorter file, so every transport stream says that its length is not known.
#[test]
fn a_transport_stream_never_passes_for_whole_without_a_word() {
    let d = tempfile::tempdir().unwrap();
    let (whole, cut) = (d.path().join("whole.ts"), d.path().join("cut.ts"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=10", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &whole);
    let b = std::fs::read(&whole).unwrap();
    let starts = |p: &[u8]| p[1] & 0x40 != 0 && (p[1] & 0x1f, p[2]) == (1, 0);
    let cuts: Vec<usize> = b.chunks(188).enumerate().filter(|(i, p)| i * 188 > b.len() / 2 && starts(p)).map(|c| c.0 * 188).take(4).collect();
    let (short, unknown) = ("looks cut short", "does not say how long");
    let mut seen = Vec::new();
    for (i, at) in cuts.iter().enumerate() {
        std::fs::write(&cut, &b[..*at]).unwrap();
        for preset in ["master", "review", "inspect"] {
            let r = good(preset, &d.path().join(format!("{preset}{i}")), json!({"file": cut}));
            let said = r["notes"].to_string();
            assert!(said.contains(short) || said.contains(unknown), "{preset} {i}: {said}");
            if preset == "inspect" { println!("{} frames: {said}", r["frames"]); seen.push(said.contains(short)) }
        }
    }
    assert_eq!(seen.iter().filter(|s| **s).count(), 3, "{seen:?}");
    let r = good("inspect", &d.path().join("whole"), json!({"file": whole}));
    let said = r["notes"].to_string();
    assert!(said.contains(unknown) && !said.contains(short), "{said}");
}

/// An MPEG file with sound gives no time to some of its pictures. They are not missing.
#[test]
fn a_whole_mpg_with_sound_is_not_called_cut_short() {
    let d = tempfile::tempdir().unwrap();
    let (short, unknown) = ("looks cut short", "does not say how long");
    let said = |file: &std::path::Path, name: &str| good("inspect", &d.path().join(name), json!({"file": file}))["notes"].to_string();
    let mut noticed = 0;
    for (i, (rate, more)) in [("25", ["-bf", "2"]), ("30000/1001", ["-bf", "2"]), ("25", ["-bf", "0"]), ("30", ["-b:v", "6M"])].iter().enumerate() {
        let whole = d.path().join(format!("{i}.mpg"));
        let mut args = vec!["-f", "lavfi", "-i"];
        let picture = format!("testsrc2=s=320x180:r={rate}:d=6");
        args.extend([&picture, "-f", "lavfi", "-i", "sine=d=6", "-c:v", "mpeg2video", "-c:a", "mp2", "-pix_fmt", "yuv420p"]);
        args.extend(more);
        ffmpeg(&args, &whole);
        let notes = said(&whole, &format!("whole {i}"));
        assert!(notes.contains(unknown) && !notes.contains(short), "{rate} {more:?}: {notes}");
        // One that really was cut never passes without a word.
        let b = std::fs::read(&whole).unwrap();
        for k in 0..6 {
            let cut = d.path().join("cut.mpg");
            std::fs::write(&cut, &b[..(b.len() / 2 / 2048 + 3 * k) * 2048]).unwrap();
            let notes = said(&cut, &format!("cut {i} {k}"));
            assert!([short, unknown, "damaged"].iter().any(|w| notes.contains(w)), "{notes}");
            noticed += [short, "damaged"].iter().any(|w| notes.contains(w)) as u32;
        }
    }
    println!("{noticed} of 24 cut files were called cut short or damaged");
}

#[test]
fn one_missing_picture_is_noticed() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("drop.mov");
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=64x64:r=30:d=100,drawbox=t=fill:c=white:enable='gte(n,2700)',select='not(eq(n,1000))'", "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"], &src);
    let r = good("master", &d.path().join("m"), json!({"file": src}));
    assert_eq!((r["picture"]["frames"].as_u64(), text(&r["picture"]["frame_rate"])), (Some(3000), "30/1"));
    assert!(r["notes"].to_string().contains("uneven frame rate"), "{}", r["notes"]);
    let y = output(&["-i", text(&r["output"]), "-map", "0:v", "-vf", "scale=1:1,format=gray", "-f", "rawvideo", "-"]);
    assert_eq!(y.iter().position(|v| *v > 128), Some(2700));
}

#[test]
fn equal_fractions_are_the_same_frame_rate() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    let bad: Vec<(Value, Value)> = [json!(12.5), json!("50/2"), json!(47.952)].into_iter().enumerate()
        .map(|(i, rate)| (rate.clone(), job("master", &d.path().join(i.to_string()), json!({"file": src, "frame_rate": rate}))["error"].clone()))
        .filter(|(_, e)| !e.is_null()).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn unusual_rates_survive_in_every_container() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("clip.mov");
    clip(&src);
    for (i, (rate, want)) in [(json!("30000/1000"), "30/1"), (json!(59.94), "60000/1001"), (json!(14.985), "2997/200"), (json!(33.333), "33333/1000"), (json!(7.5), "15/2"), (json!(240), "240/1")].into_iter().enumerate() {
        for format in ["prores-422", "hevc", "av1"] {
            let r = good("master", &d.path().join(format!("{i}{format}")), json!({"file": src, "frame_rate": rate, "format": format, "audio": false}));
            assert_eq!(text(&r["picture"]["frame_rate"]), want, "{format}");
        }
    }
}

#[test]
fn a_percent_sign_in_a_name_reads_that_file() {
    let d = tempfile::tempdir().unwrap();
    for (name, color) in [("shot1.png", "red"), ("shot2.png", "blue"), ("tmp.png", "green")] {
        ffmpeg(&["-f", "lavfi", "-i", &format!("color={color}:s=64x64"), "-frames:v", "1"], &d.path().join(name));
    }
    let src = d.path().join("shot%d.png");
    std::fs::rename(d.path().join("tmp.png"), &src).unwrap();
    let r = job("master", &d.path().join("m"), json!({"file": src, "format": "dpx"}));
    if !r["error"].is_null() { return } // refusing is safe
    let p = output(&["-i", path(&r["output"]).join("master.0000001.dpx").to_str().unwrap(), "-vf", "scale=1:1,format=rgb24", "-f", "rawvideo", "-"]);
    assert!(p[1] > p[0] && p[1] > p[2], "the green file was chosen, but {} frames came out and the first is {p:?}", r["picture"]["frames"]);
}

#[test]
fn a_new_frame_rate_keeps_the_clock_time() {
    let d = tempfile::tempdir().unwrap();
    let make = |name: &str, code: &str| {
        let f = d.path().join(name);
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:r=30:d=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-timecode", code], &f);
        f
    };
    let src = make("a.mov", "10:00:00:28");
    // Frame 28 of 30 is 0.933 s. Frame 23 of 25 is 0.92 s, the last one that is not later.
    for (rate, want, told) in [(json!(null), "10:00:00:28", false), (json!(25), "10:00:00:23", true), (json!(60), "10:00:00:56", true)] {
        let r = good("master", &d.path().join(want.replace(':', "")), json!({"file": src, "frame_rate": rate}));
        assert_eq!(text(&r["picture"]["start_timecode"]), want);
        assert_eq!(r["notes"].to_string().contains("source timecode"), told, "{}", r["notes"]);
    }
    let r = good("master", &d.path().join("asked"), json!({"file": src, "frame_rate": 25, "start_timecode": "02:00:00:00"}));
    assert_eq!((text(&r["picture"]["start_timecode"]), r["notes"].to_string().contains("source timecode")), ("02:00:00:00", false));
}
