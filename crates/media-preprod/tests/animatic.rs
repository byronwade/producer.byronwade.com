mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

const COLORS: [(&str, [u8; 3]); 6] = [("red", [255, 0, 0]), ("lime", [0, 255, 0]), ("blue", [0, 0, 255]), ("yellow", [255, 255, 0]), ("white", [255, 255, 255]), ("magenta", [255, 0, 255])];

fn decode(file: &Path, filter: &str) -> Vec<u8> {
    let done = Command::new("ffmpeg").args(["-v", "error", "-xerror", "-nostdin", "-threads", "2", "-i"]).arg(file)
        .args(["-map", "0:v", "-vf", filter, "-pix_fmt", "rgb24", "-fps_mode", "passthrough", "-f", "rawvideo", "-"]).output().unwrap();
    assert!(done.status.success() && done.stderr.is_empty(), "{}", String::from_utf8_lossy(&done.stderr));
    done.stdout
}

/// The color of every decoded frame, as runs of frames.
fn runs(file: &Path) -> Vec<(&'static str, usize)> {
    let mut out: Vec<(&str, usize)> = Vec::new();
    for p in decode(file, "crop=iw/2:ih/4:iw/4:0,scale=1:1").chunks_exact(3) {
        let far = |c: &[u8; 3]| c.iter().zip(p).map(|(a, b)| (*a as i32 - *b as i32).pow(2)).sum::<i32>();
        let name = COLORS.iter().min_by_key(|c| far(&c.1)).unwrap().0;
        match out.last_mut() {
            Some(last) if last.0 == name => last.1 += 1,
            _ => out.push((name, 1)),
        }
    }
    out
}

fn picture_times(file: &Path) -> Vec<f64> {
    let out = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v", "-show_entries", "packet=pts_time", "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8(out.stdout).unwrap().lines().filter_map(|l| l.trim_matches(',').parse().ok()).collect()
}

fn fixture(d: &Path) -> Value {
    ffmpeg(&["-f", "lavfi", "-i", "sine=f=700:d=0.4"], &d.join("beep.wav"));
    let lengths = [1.0, 1.51, 2.0, 1.25, 1.0, 1.5];
    let shots: Vec<_> = COLORS.iter().enumerate().map(|(i, (name, _))| {
        // Names that break careless file handling.
        let image = d.join(format!("it's 100%03d {name}, [v1].png"));
        let plain = d.join("plain.png");
        ffmpeg(&["-f", "lavfi", "-i", &format!("color={name}:s=640x360,format=rgb24"), "-frames:v", "1"], &plain);
        std::fs::rename(plain, &image).unwrap();
        json!({"id": format!("{}", i + 1), "image": image, "seconds": lengths[i], "caption": format!("Shot {} caption", i + 1)})
    }).collect();
    let sounds: Vec<_> = (1..=6).map(|i| json!({"file": d.join("beep.wav"), "shot": i, "offset": 0.4, "gain_db": -6})).collect();
    json!({"shots": shots, "sounds": sounds, "size": "640x360", "fps": 23.976, "threads": 4})
}

fn check(out: &Path, r: &Value) {
    let video = out.join("animatic.mp4");
    let shots = r["shots"].as_array().unwrap();
    let want: Vec<_> = shots.iter().zip(COLORS).map(|(s, c)| (c.0, s["frames"].as_u64().unwrap() as usize)).collect();
    assert_eq!(runs(&video), want, "every cut lands on its exact frame");
    let times = picture_times(&video);
    let worst = times.iter().enumerate().map(|(i, t)| (t - i as f64 * 1001. / 24000.).abs()).fold(0., f64::max);
    assert!(worst < 0.0002, "frame times drift by {worst}");
    let heard = onsets(&video);
    let asked: Vec<f64> = shots.iter().map(|s| s["start"].as_f64().unwrap() + 0.4).collect();
    println!("sounds asked {asked:?}, heard {heard:?}");
    assert!(heard.len() == 6 && heard.iter().zip(&asked).all(|(a, b)| (a - b).abs() < 0.02));
    let srt = std::fs::read_to_string(out.join("animatic.srt")).unwrap();
    for s in shots {
        let t = s["start"].as_f64().unwrap();
        assert!(srt.contains(&format!("00:00:{:02},{:03} -->", t as u32, ((t.fract()) * 1000.).round())), "{t} in {srt}");
    }
}

fn pieces(r: &Value) -> Vec<Vec<u8>> {
    r["shots"].as_array().unwrap().iter().map(|s| std::fs::read(s["file"].as_str().unwrap()).unwrap()).collect()
}

#[test]
fn one_new_length_moves_everything_after_and_draws_one_shot() {
    let d = tempfile::tempdir().unwrap();
    let config = fixture(d.path());
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    let first = job("animatic", &a, config);
    check(&a, &first);
    assert_eq!((&first["drawn"], &first["problems"]), (&json!(6), &json!([])));

    let second = job("animatic", &b, json!({"previous": a, "seconds": {"2": 2.75}}));
    check(&b, &second);
    assert_eq!((&second["drawn"], &second["reused"]), (&json!(1), &json!(5)));
    let (x, y) = (pieces(&first), pieces(&second));
    for i in 0..6 {
        assert_eq!(x[i] == y[i], i != 1, "piece {i}");
        let start = |r: &Value| r["shots"][i]["start_frame"].as_i64().unwrap();
        let grown = second["shots"][1]["frames"].as_i64().unwrap() - first["shots"][1]["frames"].as_i64().unwrap();
        assert_eq!(start(&second) - start(&first), if i > 1 { grown } else { 0 });
    }

    // A damaged piece is noticed and drawn again.
    let hurt = first["shots"][3]["file"].as_str().unwrap();
    let bytes = std::fs::read(hurt).unwrap();
    std::fs::write(hurt, &bytes[..bytes.len() / 2]).unwrap();
    let third = job("animatic", &d.path().join("c"), json!({"previous": a}));
    assert_eq!(third["drawn"], 1);
    check(&d.path().join("c"), &third);
}

/// A dot in the picture is followed frame by frame. A gentle move must be even, without jitter.
#[test]
fn moves_are_smooth_and_go_the_right_way() {
    let d = tempfile::tempdir().unwrap();
    let still = d.path().join("dot.png");
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=640x360,drawbox=x=440:y=170:w=20:h=20:c=white:t=fill", "-frames:v", "1"], &still);
    let shots: Vec<_> = ["none", "push_in", "pull_out", "pan_left", "pan_right", "tilt_up", "tilt_down"].iter()
        .map(|m| json!({"id": m, "image": still, "seconds": 2, "move": m})).collect();
    let out = d.path().join("a");
    job("animatic", &out, json!({"shots": shots, "size": "640x360", "quality": 5, "threads": 4}));
    let pixels = decode(&out.join("animatic.mp4"), "null");
    let place: Vec<(f64, f64)> = pixels.chunks_exact(640 * 360 * 3).map(|f| {
        let (mut x, mut y, mut n) = (0., 0., 0.);
        for (i, p) in f.chunks_exact(3).enumerate() {
            let v = (p[1] as f64 - 20.).max(0.);
            (x, y, n) = (x + v * (i % 640) as f64, y + v * (i / 640) as f64, n + v);
        }
        (x / n, y / n)
    }).collect();
    assert_eq!(place.len(), 48 * 7);
    for (m, (dx, dy)) in [(0., 0.), (10.4, 0.), (-10.4, 0.), (51.2, 0.), (-51.2, 0.), (0., 28.8), (0., -28.8)].into_iter().enumerate() {
        let shot = &place[m * 48..][..48];
        let moved = (shot[47].0 - shot[0].0, shot[47].1 - shot[0].1);
        // The largest difference between the real path and a straight, even one.
        let uneven = (0..48).map(|i| (shot[i].0 - shot[0].0 - moved.0 * i as f64 / 47.).abs().max((shot[i].1 - shot[0].1 - moved.1 * i as f64 / 47.).abs())).fold(0., f64::max);
        println!("move {m}: {moved:.1?}, at most {uneven:.3} pixels from even");
        assert!((moved.0 - dx).abs() < 1.5 && (moved.1 - dy).abs() < 1.5);
        assert!(uneven < 0.35);
    }
}

#[test]
fn plain_labeled_frames_and_narration_set_their_own_length() {
    let d = tempfile::tempdir().unwrap();
    let voice = job("narrate", &d.path().join("n"), json!({"lines": [
        {"text": "Here is the first thing you need to know about this project before we begin the work.", "shot": "A"},
        {"text": "And a second.", "shot": "A"}, {"text": "Go.", "shot": "C"}]}));
    let out = d.path().join("a");
    let r = job("animatic", &out, json!({"narration": d.path().join("n/receipt.json"), "size": "360x640", "shots": [
        {"id": "A", "label": "Opening {\\b0} C:\\new"}, {"id": "B", "image": d.path().join("lost.png")}, {"id": "C", "seconds": 1}]}));
    let shots = r["shots"].as_array().unwrap();
    let spoken = voice["lines"][0]["seconds"].as_f64().unwrap() + voice["lines"][1]["seconds"].as_f64().unwrap();
    assert!((shots[0]["seconds"].as_f64().unwrap() - (0.25 + spoken + 0.35 + 0.5)).abs() < 0.05);
    assert_eq!((r["shots"][1]["picture"].as_str(), r["problems"][0]["kind"].as_str()), (Some("missing"), Some("picture_missing")));
    assert_eq!(r["temporary_sound"], true);
    let heard = onsets(&out.join("animatic.mp4"));
    let go = shots[2]["start"].as_f64().unwrap() + 0.25;
    assert!(heard.iter().any(|h| (h - go).abs() < 0.05), "{go} in {heard:?}");
    // The label is really on the picture, light on charcoal.
    let first = &decode(&out.join("animatic.mp4"), "null")[..360 * 640 * 3];
    assert!(first.iter().filter(|v| **v > 200).count() > 1500);
    assert!(std::fs::read_to_string(out.join("animatic.srt")).unwrap().contains("And a second."));
}

#[test]
fn says_what_is_wrong_in_plain_words() {
    let d = tempfile::tempdir().unwrap();
    let bad = d.path().join("bad.png");
    std::fs::write(&bad, "not a picture").unwrap();
    for (i, (config, part)) in [
        (json!({}), "Give a list of shots"),
        (json!({"shots": []}), "between 1 and"),
        (json!({"shots": [{"id": 1}, {"id": "1"}]}), "share the ID 1"),
        (json!({"shots": [{"seconds": 0}]}), "Shot 1 needs a length"),
        (json!({"shots": [{"image": bad}], "size": "320x180"}), "Shot 1 could not be drawn"),
        (json!({"shots": [{}], "size": "321x180"}), "even numbers"),
        (json!({"shots": [{}], "sounds": [{"file": bad, "shot": "9"}]}), "shot 9"),
        (json!({"previous": d.path()}), "does not hold a finished animatic"),
    ].into_iter().enumerate() {
        let e = fails("animatic", &d.path().join(format!("o{i}")), config);
        assert!(e.contains(part), "{e}");
    }
}

/// 60 shots over five minutes at full size: once in full, then again with one new length.
#[test]
#[ignore = "speed measurement, about a minute"]
fn measures_a_five_minute_animatic() {
    let d = tempfile::tempdir().unwrap();
    let art = d.path().join("art.png");
    ffmpeg(&["-f", "lavfi", "-i", "mandelbrot=s=1920x1080", "-frames:v", "1"], &art);
    let shots: Vec<_> = (0..60).map(|i| json!({"image": art, "seconds": 5, "caption": format!("Line {i}"), "move": if i % 3 == 0 { "push_in" } else { "none" }})).collect();
    let a = d.path().join("a");
    let begin = std::time::Instant::now();
    let r = job("animatic", &a, json!({ "shots": shots }));
    let full = begin.elapsed();
    let begin = std::time::Instant::now();
    let again = job("animatic", &d.path().join("b"), json!({"previous": a, "seconds": {"7": 6}}));
    println!("{} frames: all {full:.1?}, one change {:.1?}", r["frames"], begin.elapsed());
    assert_eq!((&r["drawn"], &again["drawn"]), (&json!(60), &json!(1)));
}

/// Recorders that write to a pipe cannot go back and fill in the length, so the header holds FFFFFFFF.
#[test]
fn a_wav_with_an_unfinished_header_has_its_real_length() {
    let d = tempfile::tempdir().unwrap();
    let sound = d.path().join("piped.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=r=48000:d=2", "-ac", "1"], &sound);
    let mut bytes = std::fs::read(&sound).unwrap();
    let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 4;
    bytes[data..data + 4].fill(0xff);
    std::fs::write(&sound, bytes).unwrap();
    let r = job("animatic", &d.path().join("a"), json!({"size": "320x180", "shots": [{"id": 1, "seconds": 3}], "sounds": [{"file": sound, "shot": 1}]}));
    assert_eq!((&r["sounds"][0]["end"], &r["problems"]), (&json!(2.0), &json!([])));
}

/// Plain text narration has no shots, yet its words are part of the animatic.
#[test]
fn narration_without_shots_still_gets_captions() {
    let d = tempfile::tempdir().unwrap();
    let voice = job("narrate", &d.path().join("n"), json!({"text": "First line here.\nSecond line here."}));
    let r = job("animatic", &d.path().join("a"), json!({"size": "320x180", "shots": [{"seconds": 4}, {"seconds": 4}], "narration": voice}));
    assert!(r["captions"].is_string() || r["problems"] != json!([]), "no captions, and nothing says so");
}

/// The same sound with a cut file, a zero length and other formats. Every length is the real one or is reported.
#[test]
fn damaged_sounds_never_pass_for_longer_ones() {
    let d = tempfile::tempdir().unwrap();
    let mut made = Vec::new();
    for (name, args) in [("mono.wav", &["-ac", "1"][..]), ("stereo.wav", &["-ac", "2", "-c:a", "pcm_s24le"]), ("float.wav", &["-ac", "2", "-c:a", "pcm_f32le"]), ("sound.mp3", &["-b:a", "128k"]), ("sound.flac", &[])] {
        let whole = d.path().join(name);
        ffmpeg(&[&["-f", "lavfi", "-i", "sine=r=48000:d=20"], args].concat(), &whole);
        let bytes = std::fs::read(&whole).unwrap();
        let cut = d.path().join(format!("cut-{name}"));
        std::fs::write(&cut, &bytes[..bytes.len() / 10]).unwrap();
        made.push((whole, true));
        made.push((cut, false));
    }
    let zero = d.path().join("zero.wav");
    let mut bytes = std::fs::read(&made[1].0).unwrap();
    let data = bytes.windows(4).position(|w| w == b"data").unwrap() + 4;
    bytes[data..data + 4].fill(0);
    bytes[4..8].fill(0);
    std::fs::write(&zero, bytes).unwrap();
    made.push((zero, false));
    let sounds: Vec<_> = made.iter().map(|m| json!({"file": m.0, "gain_db": -30})).collect();
    let r = job("animatic", &d.path().join("a"), json!({"size": "64x64", "fps": 10, "shots": [{"seconds": 21}], "sounds": sounds}));
    for (i, (file, whole)) in made.iter().enumerate() {
        // What a full decode by FFmpeg really gives.
        let mut c = Command::new("ffmpeg");
        c.args(["-v", "quiet", "-nostdin"]);
        if file.extension().unwrap() == "wav" {
            c.args(["-ignore_length", "1"]);
        }
        let sound = c.arg("-i").arg(file).args(["-ac", "1", "-ar", "8000", "-f", "s16le", "-"]).output().unwrap().stdout;
        let real = sound.len() as f64 / 16_000.;
        let end = r["sounds"][i]["end"].as_f64().unwrap();
        let said: Vec<_> = r["problems"].as_array().unwrap().iter().filter(|p| p["file"] == *file.to_str().unwrap()).collect();
        println!("{}: {end} seconds, really {real}, {said:?}", file.file_name().unwrap().to_string_lossy());
        assert!((end - real).abs() < 0.1, "{end}");
        // Only the file with no length at all has nothing to compare with.
        assert_eq!(said.is_empty(), *whole || file.ends_with("zero.wav"));
    }
}

/// Known limit: the length of a cut-off compressed file is only found while mixing, after the shot was drawn.
#[test]
#[ignore = "known limit: a cut-off MP3 still makes its shot as long as its header says, with a reported problem"]
fn a_cut_off_mp3_does_not_stretch_its_shot() {
    let d = tempfile::tempdir().unwrap();
    let (whole, cut) = (d.path().join("whole.mp3"), d.path().join("cut.mp3"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=r=48000:d=20", "-b:a", "128k"], &whole);
    let bytes = std::fs::read(&whole).unwrap();
    std::fs::write(&cut, &bytes[..bytes.len() / 10]).unwrap();
    let r = job("animatic", &d.path().join("a"), json!({"size": "64x64", "shots": [{"id": 1}], "sounds": [{"file": cut, "shot": 1}]}));
    assert_eq!(r["problems"][0]["kind"], "sound_damaged");
    assert!(r["duration"].as_f64().unwrap() < 4., "{}", r["duration"]);
}

/// A line shows on each shot it is heard over, at the time it is heard, and not after.
#[test]
fn captions_follow_narration_across_shots() {
    let d = tempfile::tempdir().unwrap();
    let voice = job("narrate", &d.path().join("n"), json!({"lines": [{"text": "First line here, which is long enough to reach the second shot.", "start": 0.5}, {"text": "Second line here.", "start": 6}]}));
    let out = d.path().join("a");
    let r = job("animatic", &out, json!({"size": "640x360", "shots": [{"seconds": 2}, {"seconds": 3}, {"seconds": 3}], "narration": voice}));
    let srt = std::fs::read_to_string(r["captions"].as_str().unwrap()).unwrap();
    println!("{srt}");
    assert!(srt.contains("00:00:00,500 --> 00:00:02,000\nFirst") && srt.contains("00:00:02,000 --> ") && srt.contains("00:00:06,000 --> "));
    assert_eq!((srt.matches("First line").count(), srt.matches("Second line").count()), (2, 1));
    // The words are on the picture too: the bottom of the frame is brighter while a line is heard.
    let rows = decode(&out.join("animatic.mp4"), "crop=640:88:0:272");
    let lit = |s: f64| rows[(s * 24.) as usize * 640 * 88 * 3..][..640 * 88 * 3].iter().filter(|v| **v > 200).count();
    println!("bright values at 0.2, 1, 2.5, 5.5 and 6.5 s: {:?}", [0.2, 1., 2.5, 5.5, 6.5].map(lit));
    assert!([1., 2.5, 6.5].iter().all(|s| lit(*s) > 300) && lit(0.2) + lit(5.5) == 0);
}

/// Captions typed for the shots stay, and words that are heard but never shown are named.
#[test]
fn says_when_narration_is_not_captioned() {
    let d = tempfile::tempdir().unwrap();
    let voice = job("narrate", &d.path().join("n"), json!({"text": "First line here.\nSecond line here."}));
    let r = job("animatic", &d.path().join("a"), json!({"size": "64x64", "fps": 10, "shots": [{"seconds": 6, "caption": "The harbor at dawn"}], "narration": voice}));
    assert_eq!((&r["problems"][0]["kind"], &r["problems"][0]["lines"]), (&json!("words_not_shown"), &json!(["First line here.", "Second line here."])));
    println!("{}", r["problems"][0]["message"]);
    let srt = std::fs::read_to_string(r["captions"].as_str().unwrap()).unwrap();
    assert!(srt.contains("The harbor at dawn") && !srt.contains("First line"));
}

#[test]
fn an_interrupted_folder_is_refused_in_plain_words() {
    let d = tempfile::tempdir().unwrap();
    let config = json!({"size": "64x64", "shots": [{"seconds": 0.5}]});
    std::fs::create_dir(d.path().join("segments")).unwrap();
    std::fs::write(d.path().join("segments/mine.mp4"), "mine").unwrap();
    let e = fails("animatic", d.path(), config.clone());
    assert!(e.contains("already holds segments") && e.contains("Choose a new folder") && !e.contains("FFmpeg"), "{e}");
    assert_eq!(std::fs::read_to_string(d.path().join("segments/mine.mp4")).unwrap(), "mine");
    job("animatic", &d.path().join("new"), config);
}

/// Lines a few pixels thin are still drawn, as a line across the middle when fitted and over the frame when filled.
#[test]
fn very_thin_pictures_are_drawn() {
    let d = tempfile::tempdir().unwrap();
    let mut shots = Vec::new();
    for (name, size) in [("wide.png", "4000x4"), ("tall.png", "4x4000"), ("wide.jpg", "4000x4"), ("tall.jpg", "4x4000"), ("dot.png", "1x1")] {
        let file = d.path().join(name);
        ffmpeg(&["-f", "lavfi", "-i", &format!("color=white:s={size}"), "-frames:v", "1"], &file);
        for fit in ["fit", "fill"] {
            shots.push(json!({"image": file, "seconds": 0.5, "fit": fit}));
        }
    }
    let out = d.path().join("a");
    job("animatic", &out, json!({"size": "320x180", "fps": 10, "shots": shots}));
    let pixels = decode(&out.join("animatic.mp4"), "null");
    let lit: Vec<usize> = (0..10).map(|i| pixels[i * 5 * 320 * 180 * 3..][..320 * 180 * 3].chunks_exact(3).filter(|p| p[1] > 100).count()).collect();
    println!("bright pixels: {lit:?}");
    assert!((0..5).all(|i| lit[i * 2] > 0 && lit[i * 2 + 1] > 57_000));
}
