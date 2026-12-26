//! Files as cameras, phones and recorders really make them, and files that cannot be used.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

fn streams(file: &Path) -> Vec<Value> {
    let out = Command::new("ffprobe").args(["-v", "error", "-show_streams", "-of", "json"]).arg(file).output().unwrap();
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["streams"].as_array().unwrap().clone()
}
fn say_err(file: &Path, args: &[&str]) -> String {
    let out = Command::new("ffmpeg").args(["-hide_banner", "-nostdin", "-threads", "2", "-i"]).arg(file).args(args)
        .args(["-f", "null", "-"]).output().unwrap();
    String::from_utf8_lossy(&out.stderr).into_owned() + &String::from_utf8_lossy(&out.stdout)
}
fn field(line: &str, key: &str) -> Option<f64> {
    line.split_once(key)?.1.split_whitespace().next()?.parse().ok()
}
/// Time and average brightness of each picture.
fn levels(file: &Path) -> Vec<(f64, f64)> {
    let log = say_err(file, &["-an", "-vf", "signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=-"]);
    let (mut list, mut time) = (vec![], 0.);
    for line in log.lines() {
        if let Some(t) = field(line, "pts_time:") {
            time = t;
        }
        if let Some(y) = field(line, "YAVG=") {
            list.push((time, y));
        }
    }
    list
}
fn flash(file: &Path) -> f64 {
    levels(file).into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0
}
fn beep(file: &Path) -> f64 {
    let log = say_err(file, &["-vn", "-af", "silencedetect=n=-30dB:d=0.2"]);
    log.lines().find_map(|l| field(l, "silence_end:")).unwrap()
}
fn made(r: &Value) -> &Path {
    r["output"].as_str().unwrap_or_else(|| panic!("{r:#}")).as_ref()
}
fn drift(file: &Path) -> f64 {
    let seen = see(file, 960, 540, 1);
    let (a, b) = seen.cams.iter().map(|c| c.x).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
    b - a
}

#[test]
fn picture_and_sound_stay_together() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let mark = |i: usize, px: &mut [u8]| if i == 60 { px.fill(255) };
    Film { frames: 120, paint: &mark, ..film(&|t| shake(t, 1.)) }.plain(&p("v.mkv"));
    let sound = "aevalsrc='if(between(t,2,2.3),0.5*sin(2*PI*900*t),0)':d=4.5:s=48000";
    // A picture that begins 0.4 s after the sound, uneven frame times, and a cut-out part.
    for (name, args, codec) in [
        ("plain.mov", vec![], "pcm_s16le"),
        ("late.mkv", vec!["-itsoffset", "0.4"], "aac"),
        ("uneven.mp4", vec!["-r", "30"], "aac"),
    ] {
        let mut a = args.clone();
        let v = p("v.mkv");
        a.extend(["-i", v.to_str().unwrap(), "-f", "lavfi", "-i", sound, "-map", "0:v", "-map", "1:a", "-c:a", codec, "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12"]);
        if name.starts_with("uneven") {
            a.extend(["-vf", "select='mod(n,7)+eq(n,60)'", "-fps_mode", "vfr"]);
        }
        ffmpeg(&a, &p(name));
        let r = job("stabilize", &p(&format!("o-{name}")), json!({"file": p(name), "strength": "locked_off", "verify": false}));
        let (f0, b0, f1, b1) = (flash(&p(name)), beep(&p(name)), flash(made(&r)), beep(made(&r)));
        println!("{name}: flash {f0:.3} -> {f1:.3}, beep {b0:.3} -> {b1:.3}, sound {}, {}", r["sound"], r["notes"]);
        assert!((f0 - f1).abs() < 0.035 && (b0 - b1).abs() < 0.03, "{name}");
    }
    let r = job("stabilize", &p("o-part"), json!({"file": p("late.mkv"), "start": 1.5, "end": 3.5, "strength": "locked_off"}));
    let (f, b) = (flash(made(&r)), beep(made(&r)));
    println!("part: flash {f:.3} (0.9 wanted), beep {b:.3} (0.5 wanted), {} frames", r["frames"]);
    assert!((f - 0.9).abs() < 0.04 && (b - 0.5).abs() < 0.04 && r["frames"] == 60);
    assert_eq!(r["shots"][0]["start"], 1.5);
    // One whole picture at the start only, in a file that can be entered anywhere.
    ffmpeg(&["-i", p("plain.mov").to_str().unwrap(), "-c:v", "copy", "-c:a", "aac"], &p("camera.ts"));
    let r = job("stabilize", &p("o-ts"), json!({"file": p("camera.ts"), "start": 1.5, "end": 3.5, "strength": "locked_off", "verify": false}));
    let (f, b) = (flash(made(&r)), beep(made(&r)));
    println!("transport stream: flash {f:.3} (0.5 wanted), beep {b:.3} (0.5 wanted), {} frames", r["frames"]);
    // The sound of this file starts a little before its picture, so the cut falls between two pictures.
    assert!((f - 0.5).abs() < 0.04 && (b - 0.5).abs() < 0.05 && (60..=61).contains(&r["frames"].as_i64().unwrap()));
}

#[test]
fn shape_and_color_are_kept() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let cam = |t: f64| shake(t, 1.);
    let base = Film { frames: 60, ..film(&cam) };
    let x264 = ["-c:v", "libx264", "-preset", "ultrafast", "-crf", "10"];
    let with = |extra: &[&str], n: &str| {
        let mut a: Vec<&str> = x264.to_vec();
        a.extend(extra);
        base.save(&a, &p(n));
    };
    with(&["-pix_fmt", "yuv420p"], "flat.mp4");
    ffmpeg(&["-display_rotation", "90", "-i", p("flat.mp4").to_str().unwrap(), "-c", "copy"], &p("phone.mp4"));
    with(&["-vf", "scale=out_range=pc,format=yuvj420p", "-color_range", "pc"], "full.mp4");
    with(&["-vf", "scale=720:540,setsar=4/3", "-pix_fmt", "yuv420p"], "wide.mp4");
    with(&["-vf", "scale=out_color_matrix=bt2020nc,format=yuv422p10le,setparams=colorspace=bt2020nc:color_primaries=bt2020:color_trc=arib-std-b67:range=tv"], "hdr.mov");
    Film { w: 961, h: 541, ..base }.save(&["-c:v", "ffv1", "-pix_fmt", "yuv444p"], &p("odd.mkv"));
    for (name, size) in [("phone.mp4", (540, 960)), ("full.mp4", (960, 540)), ("wide.mp4", (720, 540)), ("hdr.mov", (960, 540)), ("odd.mkv", (960, 540))] {
        let r = job("stabilize", &p(&format!("o-{name}")), json!({"file": p(name), "strength": "locked_off"}));
        let (a, b) = (streams(&p(name))[0].clone(), streams(made(&r))[0].clone());
        assert_eq!((b["width"].as_i64().unwrap(), b["height"].as_i64().unwrap()), size, "{name}");
        assert!(b["side_data_list"].as_array().is_none_or(|l| l.iter().all(|s| s["rotation"].is_null())), "{name} turned twice");
        let mean = |f: &Path| { let l = levels(f); l.iter().map(|v| v.1).sum::<f64>() / l.len() as f64 };
        let (la, lb) = (mean(&p(name)), mean(made(&r)));
        // Bring odd shapes back to the plain one to measure them.
        let undo = match name {
            "phone.mp4" => "transpose=1",
            "wide.mp4" => "scale=960:540,setsar=1",
            "hdr.mov" => "setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709,format=yuv420p",
            _ => "null",
        };
        ffmpeg(&["-i", made(&r).to_str().unwrap(), "-vf", undo, "-c:v", "libx264", "-crf", "8", "-preset", "ultrafast"], &p("undone.mkv"));
        let left = drift(&p("undone.mkv"));
        println!("{name}: {} {} -> {} {}, brightness {la:.2} -> {lb:.2}, drift {left:.2} px, crop {}%", a["pix_fmt"], a["color_transfer"],
            b["pix_fmt"], b["color_transfer"], r["crop_percent"]);
        assert!(left < 0.6, "{name}: {left}");
        assert!((la - lb).abs() < if name == "hdr.mov" { 4. } else { 1. }, "{name}: {la} {lb}");
        for key in ["color_space", "color_transfer", "color_primaries", "sample_aspect_ratio"] {
            assert_eq!(a[key].as_str().unwrap_or("1:1"), b[key].as_str().unwrap_or("1:1"), "{name} {key}");
        }
        if name == "full.mp4" {
            assert_eq!(b["color_range"], "pc");
        }
        if name == "hdr.mov" {
            assert_eq!((b["pix_fmt"].as_str(), b["codec_name"].as_str()), (Some("yuv422p10le"), Some("hevc")));
        }
    }
}

#[test]
fn saved_measurements_give_the_same_plan_without_reading_again() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    for n in ["a.mkv", "b.mkv"] {
        Film { frames: 60, ..film(&|t| shake(t, 1.)) }.plain(&p(n));
    }
    let first = job("stabilize", &p("1"), json!({"file": p("a.mkv"), "render": false}));
    let again = job("stabilize", &p("2"), json!({"file": p("a.mkv"), "render": false, "motion": first["motion"]}));
    println!("measure {} s, reuse {} s", first["measure_seconds"], again["measure_seconds"]);
    assert_eq!(first["shots"], again["shots"]);
    let other = job("stabilize", &p("3"), json!({"file": p("b.mkv"), "render": false, "motion": first["motion"]}));
    assert!(other["error"].as_str().unwrap().contains("different file"));
}

#[test]
fn unusable_files_and_settings_get_a_plain_answer() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    Film { frames: 30, ..film(&|t| shake(t, 1.)) }.plain(&p("ok.mkv"));
    ffmpeg(&["-i", p("ok.mkv").to_str().unwrap(), "-frames:v", "3", "-c", "copy"], &p("short.mkv"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1"], &p("sound.wav"));
    ffmpeg(&["-f", "lavfi", "-i", "color=c=gray:s=640x360:d=2"], &p("blank.mkv"));
    std::fs::write(p("text.mp4"), "not a video").unwrap();
    let f = |n: &str| json!({"file": p(n)});
    let mut cases = vec![
        ("stabilize", f("gone.mp4"), "existing"), ("stabilize", f("text.mp4"), "cannot be read"), ("stabilize", f("sound.wav"), "no video"),
        ("stabilize", f("short.mkv"), "short"), ("take_check", f("gone.mp4"), "existing"), ("take_check", f("text.mp4"), "cannot be read"),
    ];
    for (key, value, says) in [("strength", json!("max"), "strength"), ("max_crop_percent", json!(90), "between"), ("max_crop_percent", json!("10"), "between"),
        ("rolling_shutter", json!(3), "rolling_shutter"), ("codec", json!("gif"), "codec"), ("cuts", json!(4), "cuts"), ("render", json!("no"), "render"),
        ("start", json!(50), "tenth of a second"), ("motion", json!("relative.json"), "absolute")] {
        let mut c = f("ok.mkv");
        c[key] = value;
        cases.push(("stabilize", c, says));
    }
    for (i, (preset, config, says)) in cases.into_iter().enumerate() {
        let out = p(&format!("e{i}"));
        let r = job(preset, &out, config.clone());
        let e = r["error"].as_str().unwrap_or_else(|| panic!("{config} was accepted: {r}"));
        println!("{e}");
        assert!(e.contains(says), "{config}: {e}");
        assert!(std::fs::read_dir(&out).unwrap().next().is_none(), "{config} left something behind");
    }
    // Nothing to follow is not an error. The picture is left where it is.
    let r = job("stabilize", &p("b"), f("blank.mkv"));
    println!("blank: {}", r["notes"]);
    assert_eq!(r["crop_percent"].as_f64().unwrap().round(), 0.);
    assert!(r["notes"][0].as_str().unwrap().contains("nothing clear to follow"));
}

#[test]
fn a_source_called_stabilized_is_not_replaced() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("stabilized.mp4");
    shaky_card(&file);
    let before = std::fs::read(&file).unwrap();
    let r = job("stabilize", d.path(), json!({"file": file}));
    assert!(std::fs::read(&file).unwrap() == before, "the source was replaced; original_preserved: {}", r["original_preserved"]);
}

#[test]
fn a_file_called_unfinished_is_not_deleted() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("unfinished.mp4");
    shaky_card(&file);
    let r = job("stabilize", d.path(), json!({"file": file}));
    assert!(file.exists(), "the source was deleted: {r}");
}

#[test]
fn rgb_recordings_keep_black_and_white() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("rgb.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=0.5,drawbox=x=100:y=80:w=200:h=200:c=black:t=fill,drawbox=x=340:y=80:w=200:h=200:c=white:t=fill",
        "-c:v", "ffv1", "-pix_fmt", "bgr0"], &file);
    let r = job("stabilize", &d.path().join("o"), json!({"file": file, "verify": false}));
    let level = |f: &Path, x: u32| say("ffmpeg", &["-v", "error", "-nostdin", "-i"], f,
        &["-frames:v", "1", "-vf", &format!("scale=out_range=pc,format=rgb24,crop=8:8:{x}:180"), "-f", "rawvideo", "-"])[0];
    let made: &Path = r["output"].as_str().unwrap().as_ref();
    let (a, b) = ((level(&file, 200), level(&file, 440)), (level(made, 200), level(made, 440)));
    assert!(a.0.abs_diff(b.0) < 6 && a.1.abs_diff(b.1) < 6, "black and white were {a:?}, now {b:?}");
}

#[test]
fn a_recording_without_a_stored_length_works() {
    let d = tempfile::tempdir().unwrap();
    let (ok, file) = (d.path().join("ok.mp4"), d.path().join("live.mkv"));
    shaky_card(&ok);
    // Written to a pipe, as after a crash, so the length is never filled in.
    std::fs::write(&file, say("ffmpeg", &["-v", "error", "-nostdin", "-i"], &ok, &["-c", "copy", "-f", "matroska", "-"])).unwrap();
    for preset in ["stabilize", "take_check"] {
        let r = job(preset, &d.path().join(preset), json!({"file": file}));
        assert!(r["error"].is_null(), "{preset}: {}", r["error"]);
    }
}

#[test]
fn fast_parts_of_an_uneven_recording_keep_their_pictures() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mp4");
    let mut a = vec!["-f", "lavfi", "-i", "testsrc2=s=640x360:r=60:d=8", "-vf", "select='lt(t,2)+not(mod(n,12))'", "-fps_mode", "vfr"];
    a.extend(FAST);
    ffmpeg(&a, &file);
    let r = job("stabilize", &d.path().join("o"), json!({"file": file, "render": false}));
    let fps = r["fps"].as_f64().unwrap();
    assert!(fps > 59., "120 pictures in the first 2 s become {:.0}; notes {}", fps * 2., r["notes"]);
}

#[test]
fn camcorder_pcm_sound_survives() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.m2ts");
    card_with_sound("1", &format!("aevalsrc='{TONE}|{TONE}':d=1:s=48000"), &["-c:a", "pcm_bluray"], &file);
    let r = job("stabilize", &d.path().join("o"), json!({"file": file, "verify": false}));
    let bytes = say("ffmpeg", &["-v", "error", "-nostdin", "-i"], r["output"].as_str().unwrap().as_ref(), &["-map", "0:a", "-f", "s16le", "-"]);
    assert!(bytes.len() > 100_000, "sound says {} but {} bytes can be decoded", r["sound"], bytes.len());
}

#[test]
fn a_setting_of_the_wrong_type_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    shaky_card(&file);
    for (i, (key, value)) in [("strength", json!(3)), ("codec", json!(["prores"]))].into_iter().enumerate() {
        let mut c = json!({"file": file, "render": false});
        c[key] = value;
        let r = job("stabilize", &d.path().join(format!("o{i}")), c);
        assert!(!r["error"].is_null(), "{key} of the wrong type ran as {}", r["strength"]);
    }
}

#[test]
fn nothing_in_the_output_folder_is_replaced_and_failures_leave_nothing() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    shaky_card(&p("a.mkv"));
    for name in ["motion.json", "stabilized.mp4", "unfinished.mp4"] {
        let out = p(&format!("o-{name}"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join(name), "mine").unwrap();
        let r = job("stabilize", &out, json!({"file": p("a.mkv"), "verify": false}));
        println!("{name}: {}", r["error"]);
        assert_eq!(std::fs::read_to_string(out.join(name)).unwrap(), "mine");
        let count = std::fs::read_dir(&out).unwrap().count();
        if name == "unfinished.mp4" {
            // Not in the way, so the job runs beside it.
            assert!(r["error"].is_null() && count == 4, "{r}");
        } else {
            assert!(r["error"].as_str().unwrap().contains("will not be replaced") && count == 1);
        }
    }
    // A stop in the middle leaves one unfinished file, and the same folder works again.
    let out = p("stopped");
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-steady")).arg("stabilize").arg(&out)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), json!({"file": p("a.mkv"), "threads": 1}).to_string().as_bytes()).unwrap();
    let begun = std::time::Instant::now();
    while std::fs::read_dir(&out).map_or(0, |l| l.count()) == 0 && begun.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!out.join("receipt.json").exists() && !out.join("motion.json").exists());
    let r = job("stabilize", &out, json!({"file": p("a.mkv"), "verify": false}));
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn every_sound_format_that_is_copied_can_be_heard() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let copied = ["pcm_s16le", "pcm_s16be", "pcm_s24le", "pcm_s24be", "pcm_s32le", "pcm_s32be", "pcm_f32le", "pcm_f32be", "pcm_f64le", "pcm_f64be",
        "pcm_u8", "pcm_s8", "pcm_alaw", "pcm_mulaw", "aac", "ac3", "eac3", "mp3", "alac", "flac", "opus"];
    for codec in copied.into_iter().chain(["vorbis", "wmav2", "truehd", "pcm_s16le_planar"]) {
        let (file, name) = (p(&format!("{codec}.{}", if codec.starts_with("pcm") { "nut" } else { "mkv" })), if codec == "opus" { "libopus" } else { codec });
        card_with_sound("1", &format!("aevalsrc='{TONE}|{TONE}':d=1:s=48000"), &["-c:a", name, "-strict", "-2"], &file);
        let r = job("stabilize", &p(codec), json!({"file": file, "verify": false}));
        let bytes = say("ffmpeg", &["-v", "error", "-nostdin", "-i"], made(&r), &["-map", "0:a", "-f", "s16le", "-"]);
        // The loudest sample still stands at the level that went in.
        let peak = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0) as f64 / 32768.;
        println!("{codec}: {} into {}, peak {peak:.2}", r["sound"], made(&r).display());
        assert!(bytes.len() > 100_000 && (0.35..0.5).contains(&peak), "{codec}: {} bytes, peak {peak}", bytes.len());
        assert_eq!(r["sound"] == "copied", copied.contains(&codec), "{codec}");
    }
}

#[test]
fn rgb_and_gray_colors_survive() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let bars = "testsrc2=s=1280x720:r=30:d=0.3,drawbox=x=100:y=80:w=260:h=500:c=0xDF1F1E:t=fill,drawbox=x=400:y=80:w=260:h=500:c=0x1FBE3E:t=fill,drawbox=x=700:y=80:w=260:h=500:c=0x2030D0:t=fill,drawbox=x=1000:y=80:w=200:h=500:c=0x808080:t=fill";
    let shades = |f: &Path| [220, 520, 820, 1100].map(|x| say("ffmpeg", &["-v", "error", "-nostdin", "-i"], f,
        &["-frames:v", "1", "-vf", &format!("scale,format=rgb24,crop=8:8:{x}:300"), "-f", "rawvideo", "-"])[..3].to_vec());
    ffmpeg(&["-f", "lavfi", "-i", bars, "-c:v", "libx264", "-qp", "0", "-vf", "scale=out_color_matrix=bt709:out_range=pc,format=yuvj420p", "-colorspace", "bt709", "-color_range", "pc"], &p("full.mp4"));
    for (format, codec) in [("bgr0", "ffv1"), ("gbrp", "ffv1"), ("bgra", "ffv1"), ("gbrp10le", "ffv1"), ("gray", "ffv1"), ("full", "prores"), ("bgr0", "prores")] {
        let file = if format == "full" { p("full.mp4") } else { p(&format!("{format}.mkv")) };
        if format != "full" {
            ffmpeg(&["-f", "lavfi", "-i", bars, "-c:v", "ffv1", "-pix_fmt", format], &file);
        }
        let r = job("stabilize", &p(&format!("o-{format}-{codec}")), json!({"file": file, "verify": false, "codec": if codec == "prores" { "prores" } else { "auto" }}));
        let (a, b) = (shades(&file), shades(made(&r)));
        let v = &streams(made(&r))[0];
        println!("{format}: {a:?} -> {b:?}, {} {} {}", v["pix_fmt"], v["color_range"], v["color_space"]);
        assert!(a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| a.abs_diff(*b) < 7), "{format}");
    }
}

#[test]
fn a_fast_part_anywhere_sets_the_frame_rate() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    for (n, pick) in [("early", "lt(t,2)+not(mod(n,12))"), ("late", "gt(t,18)+not(mod(n,12))")] {
        let mp4 = p(&format!("{n}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=60:d=20", "-vf", &format!("select='{pick}'"), "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "ultrafast"], &mp4);
        ffmpeg(&["-i", mp4.to_str().unwrap(), "-c", "copy"], &p(&format!("{n}.mkv")));
        for kind in ["mp4", "mkv"] {
            let r = job("stabilize", &p(&format!("{n}-{kind}")), json!({"file": p(&format!("{n}.{kind}")), "render": false}));
            println!("{n}.{kind}: {} fps, {}", r["fps"], r["notes"]);
            assert!(r["fps"] == 60. && !r["notes"].to_string().contains("left out"), "{n}.{kind}");
        }
    }
    // Drawn in full, the fast part still holds all 120 of its pictures.
    let r = job("stabilize", &p("drawn"), json!({"file": p("early.mkv"), "end": 3, "verify": false}));
    let log = say_err(made(&r), &["-t", "2", "-vf", "mpdecimate,showinfo"]);
    let kept = log.lines().filter(|l| l.contains("pts_time:")).count();
    println!("{kept} different pictures of 120");
    assert!(kept >= 119, "{kept}");
    // Pictures stored in pairs a thousandth of a second apart cannot be told apart by going faster.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=4", "-vf", "setpts='(floor(N/2)/15+mod(N,2)*0.001)/TB'", "-fps_mode", "passthrough", "-enc_time_base", "1:1000", "-c:v", "ffv1"], &p("pairs.mkv"));
    let r = job("stabilize", &p("pairs"), json!({"file": p("pairs.mkv"), "render": false}));
    println!("pairs: {} fps, {}", r["fps"], r["notes"]);
    assert!(r["fps"].as_f64().unwrap() <= 30. && r["notes"].to_string().contains("left out"));
    // An ordinary phone wobbles about its rate and keeps it.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=8", "-vf", "settb=1/90000,setpts='(N/30+0.004*sin(N*2.3))/TB'", "-fps_mode", "passthrough", "-enc_time_base", "1:90000", "-video_track_timescale", "90000",
        "-c:v", "libx264", "-preset", "ultrafast"], &p("phone.mp4"));
    let r = job("stabilize", &p("phone"), json!({"file": p("phone.mp4"), "render": false}));
    println!("phone: {} fps, {}", r["fps"], r["notes"]);
    assert!((r["fps"].as_f64().unwrap() - 30.).abs() < 0.05 && !r["notes"].to_string().contains("left out"));
}

#[test]
fn what_is_not_kept_is_named() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    std::fs::write(p("a.srt"), "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    shaky_card(&p("a.mp4"));
    let (clip, words) = (p("a.mp4"), p("a.srt"));
    ffmpeg(&["-i", clip.to_str().unwrap(), "-i", words.to_str().unwrap(), "-c:v", "copy", "-c:s", "mov_text"], &p("words.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=0.5,format=yuva444p12le", "-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le"], &p("clear.mov"));
    for (n, says) in [("words.mp4", "subtitles"), ("clear.mov", "transparency"), ("a.mp4", "")] {
        let r = job("stabilize", &p(&format!("o-{n}")), json!({"file": p(n), "verify": false}));
        println!("{n}: {}", r["notes"]);
        let notes = r["notes"].to_string();
        assert_eq!(notes.contains("Not kept"), !says.is_empty(), "{n}: {notes}");
        assert!(notes.contains(says), "{n}: {notes}");
    }
}

#[test]
fn a_misspelled_setting_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    shaky_card(&file);
    for (preset, key) in [("stabilize", "strenght"), ("take_check", "blur")] {
        let mut c = json!({"file": file});
        c[key] = json!("glide");
        let r = job(preset, &d.path().join(preset), c);
        assert!(r["error"].as_str().unwrap().contains(&format!("no setting called \"{key}\"")), "{r}");
    }
}
