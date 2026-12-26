//! FILM-09: damage that FFmpeg reports without stopping, and captions that differ by one digit in a large picture.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, process::{Command, Output}};

/// FFmpeg alone, as strict as the export, on one track of a file.
fn direct(file: &Path, map: &str, from: f64) -> Output {
    let mut c = Command::new("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-xerror", "-threads", "2", "-ss", &from.to_string(), "-t", "3", "-i"]).arg(file).args(["-map", map, "-f", "null", "-"]);
    low(&mut c).output().unwrap()
}

/// Zero one disk sector where FFmpeg reports errors and still ends normally, which is the case that was missed.
fn hurt(file: &Path, map: &str) {
    let whole = std::fs::read(file).unwrap();
    for i in 0..60 {
        let at = (whole.len() * (300 + i * 5) / 1000) & !511;
        let mut b = whole.clone();
        b[at..at + 512].fill(0);
        std::fs::write(file, b).unwrap();
        let out = direct(file, map, 0.);
        if out.status.success() && !out.stderr.is_empty() {
            println!("{} at byte {at}: {}", file.display(), String::from_utf8_lossy(&out.stderr).lines().next().unwrap());
            return;
        }
    }
    panic!("no quiet damage was made in {}", file.display());
}

#[test]
fn damage_that_ffmpeg_only_reports_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 320, 180, "24");
    let kinds: [(&str, &str, &str, &[&str]); 3] = [
        ("picture", "mov", "0:V:0", &["-c:v", "mjpeg", "-q:v", "3", "-pix_fmt", "yuvj420p"]),
        // Damaged MP3 and AAC stop FFmpeg, which was always seen. These two do not.
        ("vorbis", "ogg", "0:a:0", &["-vn", "-c:a", "libvorbis"]),
        ("opus", "opus", "0:a:0", &["-vn", "-c:a", "libopus"]),
    ];
    for (i, (name, ending, map, args)) in kinds.iter().enumerate() {
        for state in ["good", "hurt"] {
            let file = dir.path().join(format!("{name}-{state}.{ending}"));
            ffmpeg(&[&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=3", "-f", "lavfi", "-i", "anoisesrc=d=3:a=0.3:seed=5"][..], args, &[file.to_str().unwrap()]].concat());
            // Hurt before it is added, so its size and date are as the edit knows them.
            if state == "hurt" { hurt(&file, map) }
            let id = format!("{name}-{state}");
            film.asset(&id, &file);
            let at = (i * 2 + usize::from(state == "hurt")) * 70;
            film.clip(json!({"id": id, "kind": if *name == "picture" { "video" } else { "audio" }, "asset": id, "track": if *name == "picture" { "v" } else { "a" }, "at": at, "n": 70, "src": 0}));
        }
    }
    let mut config = film.settings();
    (config["playhead"], config["read_seconds"]) = (json!(3), json!(3000));
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    println!("{} {:#}", r["summary"], r["media"]);
    assert_eq!(r["media_read"], 1.0);
    for m in r["media"].as_array().unwrap() {
        let hurt = m["id"].as_str().unwrap().ends_with("hurt");
        assert_eq!(m["status"], if hurt { "unreadable" } else { "ok" }, "{m:#}");
        assert!(!hurt || m["why"].to_string().contains("reported"), "{m:#}");
    }
    assert_eq!(r["ready_to_export"], false);
}

/// Entering a healthy file between two key frames can make FFmpeg report frames that it never saw.
#[test]
fn errors_from_starting_in_the_middle_are_not_damage() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 320, 180, "24");
    let file = dir.path().join("good.ts");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=44,noise=alls=12:allf=t", "-pix_fmt", "yuv420p", "-c:v", "libx265", "-preset", "ultrafast", "-b:v", "900k", "-x265-params", "log-level=none:keyint=48:pools=2:bframes=3", file.to_str().unwrap()]);
    let quiet = |o: &Output| o.status.success() && !o.stderr.is_empty();
    let all = |file: &Path| {
        let mut c = Command::new("ffmpeg");
        c.args(["-nostdin", "-hide_banner", "-v", "error", "-xerror", "-threads", "2", "-i"]).arg(file).args(["-f", "null", "-"]);
        low(&mut c).output().unwrap()
    };
    assert!(all(&file).stderr.is_empty(), "the good file has to be good");
    let from = (0..60).map(|i| 30. + i as f64 * 0.11).find(|t| quiet(&direct(&file, "0:V:0", *t))).expect("no start makes FFmpeg complain");
    println!("FFmpeg complains from {from}");
    let whole = std::fs::read(&file).unwrap();
    // Packets of 188 bytes. These are the ones where a new frame of the picture starts.
    let frames: Vec<usize> = (0..whole.len()).step_by(188).filter(|n| whole[n + 1] == 0x41 && whole[n + 2] == 0).collect();
    assert_eq!(frames.len(), 44 * 24);
    // One copy lost a frame long before the part that is used, and one inside it. FFmpeg says the same about both as about the good file.
    let before = dir.path().join("before.ts");
    let inside = dir.path().join("inside.ts");
    for (copy, at) in [(&before, from - 9.), (&inside, from + 1.)] {
        let done = (0..12).any(|i| {
            let n = frames[(at * 24.) as usize + i];
            let mut b = whole.clone();
            b[n + 36..n + 188].fill(0);
            std::fs::write(copy, b).unwrap();
            let out = all(copy);
            quiet(&out) && String::from_utf8_lossy(&out.stderr).contains("Could not find ref")
        });
        assert!(done, "no quiet damage was made");
    }
    for (i, (id, file)) in [("good", &file), ("before", &before), ("inside", &inside)].into_iter().enumerate() {
        film.asset(id, file);
        film.clip(json!({"id": id, "kind": "video", "asset": id, "track": "v", "at": i * 72, "n": 72, "src": from}));
    }
    let mut config = film.settings();
    (config["playhead"], config["read_seconds"]) = (json!(3), json!(3000));
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    println!("{:#}", r["media"]);
    let status = |id: &str| r["media"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()["status"].clone();
    assert_eq!((status("good"), status("before"), status("inside")), (json!("ok"), json!("ok"), json!("unreadable")));
    // Some damage is silent, so a good answer says what it rests on.
    film.movie["clips"].as_array_mut().unwrap().truncate(1);
    config["movie"] = film.movie.clone();
    let r = check("frame-check", &dir.path().join("clean"), &config).unwrap();
    let said = r["summary"].as_str().unwrap();
    assert!(r["ready_to_export"] == true && said.contains("No damage was reported") && said.contains("cannot be seen this way") && !said.contains("can be read"), "{said}");
}

/// A picture that is refreshed bit by bit has one independent frame, at its start. Far from there,
/// errors from entering it look like damage, so the answer may not call it damaged.
#[test]
fn a_file_that_cannot_be_told_from_a_damaged_one_is_not_called_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 320, 180, "24");
    let file = dir.path().join("refresh.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=156,noise=alls=10:allf=t", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-x264-params", "intra-refresh=1:keyint=48", file.to_str().unwrap()]);
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-v", "error", "-xerror", "-threads", "2", "-i"]).arg(&file).args(["-f", "null", "-"]);
    assert!(low(&mut c).output().unwrap().stderr.is_empty(), "the file has to be good");
    let entered = direct(&file, "0:V:0", 150.4);
    assert!(entered.status.success() && !entered.stderr.is_empty(), "entering it has to give errors");
    film.asset("a", &file);
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": 72, "src": 150.4}));
    let mut config = film.settings();
    // Outside the edit, so only the media is checked.
    (config["playhead"], config["read_seconds"]) = (json!(900), json!(3000));
    let r = check("frame-check", &dir.path().join("out"), &config).unwrap();
    println!("{:#}", r["media"]);
    let why = r["media"][0]["why"].to_string();
    // FFmpeg shows this part 28 frames late, and so does the export. It stays on hold, for the right reason.
    assert_eq!(r["ready_to_export"], false);
    assert!(why.contains("cannot tell") && !why.contains("may be damaged there"), "{why}");
}

const SIZES: [i64; 3] = [24, 32, 44];

/// The same 4K edit with one telephone number, at three sizes of type.
fn caption(film: &mut Film, number: &str) {
    film.movie["clips"].as_array_mut().unwrap().retain(|c| c["kind"] != "title");
    for (i, size) in SIZES.iter().enumerate() {
        film.clip(json!({"id": format!("t{size}"), "kind": "title", "track": "x", "at": i * 4, "n": 4, "text": format!("Call {number} to book"), "x": 1200, "y": 1800, "w": 1440, "h": 120, "size": size}));
    }
}

#[test]
fn one_wrong_digit_in_a_4k_caption_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 3840, 2160, "24");
    let file = dir.path().join("a.mp4");
    // Fine grain, so a comparison at full size has something to be wrong about.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=3840x2160:r=24:d=1,noise=alls=8:allf=t:all_seed=7", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", file.to_str().unwrap()]);
    film.asset("a", &file);
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": 12, "src": 0}));
    caption(&mut film, "555-0143");
    let wrong = film.export("wrong", "lossless", json!({"silent": true}));
    caption(&mut film, "555-0148");
    let right = film.export("right", "lossless", json!({"silent": true}));
    let still = |from: &Path, n: usize, name: String, more: &str, extra: &[&str]| -> PathBuf {
        let out = dir.path().join(name);
        ffmpeg(&[&["-i", from.to_str().unwrap(), "-vf", &format!("select=eq(n\\,{n}){more}"), "-frames:v", "1"][..], extra, &[out.to_str().unwrap()]].concat());
        out
    };
    let ask = |name: String, frame: usize, profile: &str, preview: &Path| {
        let mut config = film.settings();
        (config["playhead"], config["preview"], config["read_seconds"], config["profile"], config["search_frames"]) = (json!(frame), json!(preview), json!(0), json!(profile), json!(1));
        let r = check("frame-check", &dir.path().join(&name), &config).unwrap();
        println!("{name}: {} {} {} frame {}s", r["preview"]["result"], r["preview"]["message"], r["preview"]["compared_size"], r["seconds"]["frame"]);
        r["preview"].clone()
    };
    let mut missed = Vec::new();
    for (i, size) in SIZES.iter().enumerate() {
        let n = i * 4 + 1;
        let r: Value = ask(format!("wrong-{size}"), n, "web", &still(&wrong, n, format!("wrong-{size}.png"), "", &[]));
        // The digit is in the caption, and the export format is not to blame for it.
        let there = r["regions"].as_array().unwrap().iter().any(|a| { let b = |k: usize| a["box"][k].as_f64().unwrap(); b(0) > 0.31 && b(0) + b(2) < 0.69 && b(1) > 0.8 && b(1) + b(3) < 0.9 });
        if r["result"] != "different" || !there || !r["cause"].is_null() { missed.push((*size, r)) }
    }
    assert!(missed.is_empty(), "{missed:#?}");
    // The right caption, however it was saved and in the lossy format that people export most.
    for (name, more, extra) in [("exact.png", "", &[][..]), ("photo.jpg", ",scale=out_color_matrix=bt601:out_range=pc,format=yuvj420p", &["-q:v", "4"])] {
        let r = ask(format!("right-{name}"), 1, "web", &still(&right, 1, name.into(), more, extra));
        assert_eq!((r["result"].as_str(), &r["compared_size"]), (Some("same"), &json!([3840, 2160])), "{r:#}");
        assert!(r["message"].as_str().unwrap().contains("3840 by 2160"), "{r:#}");
    }
    // No match is certain for the smallest type, so every good answer says that too.
    let r = ask("said".into(), 1, "web", &still(&right, 1, "said.png".into(), "", &[]));
    assert!(r["limits"].as_str().unwrap().contains("can go unseen") && r["message"].as_str().unwrap().contains("can go unseen") && !r["message"].as_str().unwrap().contains("match"), "{r:#}");
    // Nor when only the export format differs from the preview.
    let r = ask("format".into(), 1, "gif", &still(&right, 1, "format.png".into(), "", &[]));
    assert!(r["cause"] == "export format" && r["limits"].as_str().unwrap().contains("can go unseen") && r["message"].as_str().unwrap().contains("can go unseen") && !r["message"].as_str().unwrap().contains("match"), "{r:#}");
    // A small preview cannot show such a digit, and the answer says so.
    let r = ask("small".into(), 1, "web", &still(&wrong, 1, "small.png".into(), ",scale=960:540", &[]));
    assert!(r["message"].as_str().unwrap().contains("960 by 540") && r["limits"].is_string(), "{r:#}");
}

/// Small white type on middle gray, where one wrong digit is only a few points. The background is plain, because FFmpeg's
/// "gradients" source is another picture in every run, whatever its seed.
#[test]
fn one_wrong_digit_in_small_type_is_found_and_real_exports_stay_quiet() {
    use media_check::picture::{compare_full, read};
    let dir = tempfile::tempdir().unwrap();
    let mut film = Film::new(dir.path(), 1920, 1080, "24");
    let file = dir.path().join("a.mp4");
    ffmpeg(&["-f", "lavfi", "-t", "2", "-i", "color=0xa8a8a8:s=1920x1080:r=24,format=yuv420p,noise=alls=6:allf=t:all_seed=5", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "14", file.to_str().unwrap()]);
    film.asset("a", &file);
    let pairs = [("5", "6"), ("3", "8"), ("8", "0"), ("1", "7"), ("6", "8"), ("0", "9"), ("4", "9"), ("2", "3")];
    film.clip(json!({"id": "1", "kind": "video", "asset": "a", "track": "v", "at": 0, "n": pairs.len(), "src": 0}));
    let mut film_with = |wrong: bool, name: &str, profile: &str| {
        film.movie["clips"].as_array_mut().unwrap().truncate(1);
        for (i, p) in pairs.iter().enumerate() {
            let text = format!("Call 555-01{}4 today", if wrong { p.1 } else { p.0 });
            film.clip(json!({"id": format!("t{i}"), "kind": "title", "track": "x", "at": i, "n": 1, "text": text, "x": 632 + i * 7, "y": 888 + i * 3, "w": 768, "h": 130, "size": 24, "color": "#ffffff"}));
        }
        film.export(name, profile, json!({"silent": true}))
    };
    let (wrong, web, right) = (film_with(true, "wrong", "lossless"), film_with(false, "web", "web"), film_with(false, "right", "lossless"));
    let still = |from: &Path, n: usize, name: &str, more: &str, extra: &[&str]| {
        let out = dir.path().join(format!("{n}-{name}"));
        ffmpeg(&[&["-i", from.to_str().unwrap(), "-vf", &format!("select=eq(n\\,{n}){more}"), "-frames:v", "1"][..], extra, &[out.to_str().unwrap()]].concat());
        let p = read(&out, None, "null", [0; 3]).unwrap();
        p.sized(1920, 1080)
    };
    let mut bad = Vec::new();
    for (n, pair) in pairs.iter().enumerate() {
        let export = still(&web, n, "web.png", "", &[]);
        if compare_full(&export, &still(&wrong, n, "wrong.png", "", &[]), 1280).same() { bad.push(format!("missed {pair:?}")) }
        // The right caption, also in the hardest forms that a preview is likely to come in.
        let photo = ",scale=out_color_matrix=bt601:out_range=pc,format=yuvj420p";
        if n % 3 > 0 { continue }
        for (name, more, extra) in [("exact.png", "", &[][..]), ("photo.jpg", photo, &["-q:v", "20"]), ("large.png", ",scale=2560:1440:flags=bilinear", &[])] {
            if !compare_full(&export, &still(&right, n, name, more, extra), 1280).same() { bad.push(format!("{name} of {pair:?} is right")) }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Recordings that are joined without encoding again have frames on one moment. That is not damage, and damage in them still is.
#[test]
fn a_healthy_joined_recording_is_not_called_damaged() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let one = at("one.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=20,noise=alls=12:allf=t", "-f", "lavfi", "-i", "sine=440:r=48000:d=20", "-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "veryfast", "-g", "96", "-bf", "2", "-c:a", "aac", one.to_str().unwrap()]);
    std::fs::write(at("list.txt"), "file 'one.mkv'\nfile 'one.mkv'\n").unwrap();
    // A trim without encoding again: its first sounds go back in time.
    let (sound, trim) = (at("sound.ogg"), at("trim.ogg"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=440:r=48000:d=20", "-c:a", "libvorbis", sound.to_str().unwrap()]);
    ffmpeg(&["-ss", "7.13", "-i", sound.to_str().unwrap(), "-c", "copy", trim.to_str().unwrap()]);
    let mut film = Film::new(dir.path(), 320, 180, "24");
    let (mut place, mut noisy) = (0, 0);
    let mut add = |id: String, file: &Path, src: f64, kind: &str| {
        film.asset(&id, file);
        film.clip(json!({"id": id, "kind": kind, "asset": id, "track": if kind == "video" { "v" } else { "a" }, "at": place, "n": 72, "src": src}));
        place += 72;
    };
    for ending in ["mkv", "mp4"] {
        let joined = at(&format!("joined.{ending}"));
        ffmpeg(&["-f", "concat", "-safe", "0", "-i", at("list.txt").to_str().unwrap(), "-c", "copy", joined.to_str().unwrap()]);
        for src in [0., 3.37, 24., 31.3] {
            noisy += usize::from(!direct(&joined, "0:V:0", src).stderr.is_empty());
            add(format!("good-{ending}-{src}").replace('.', "_"), &joined, src, "video");
        }
        let hurt = at(&format!("hurt.{ending}"));
        let whole = std::fs::read(&joined).unwrap();
        // The reader or the decoder has to report it, not only FFmpeg's output.
        let spoiled = (0..80).any(|i| {
            let mut b = whole.clone();
            let n = (whole.len() * (640 + i) / 1000) & !511;
            b[n..n + 512].fill(0);
            std::fs::write(&hurt, b).unwrap();
            let out = direct(&hurt, "0:V:0", 24.);
            let log = String::from_utf8_lossy(&out.stderr).into_owned();
            out.status.success() && log.lines().any(|l| l.starts_with('[') && !l.starts_with("[null"))
        });
        assert!(spoiled, "no quiet damage was made in {ending}");
        add(format!("hurt-{ending}"), &hurt, 24., "video");
    }
    add("good-trim".into(), &trim, 0., "audio");
    assert!(noisy > 0, "FFmpeg's own output has to complain about at least one of the good files");
    let mut config = film.settings();
    (config["playhead"], config["read_seconds"]) = (json!(100_000), json!(3000));
    let r = check("frame-check", &at("out"), &config).unwrap();
    for m in r["media"].as_array().unwrap() {
        let good = m["id"].as_str().unwrap().starts_with("good");
        assert_eq!(m["status"], if good { "ok" } else { "unreadable" }, "{m:#}");
    }
}

/// A large picture is compared in strips. They may not lose or invent anything where they meet.
#[test]
fn strips_find_what_one_pass_finds() {
    use media_check::picture::{compare, compare_full, Picture};
    let (w, h) = (1600, 900);
    let a = Picture { w, h, rgb: (0..w * h * 3).map(|i| ((i / 3 % w) / 9 + (i / 3 / w) / 7) as u8).collect() };
    assert!(compare_full(&a, &a, 1280).same());
    let mut b = a.clone();
    // A small mark across each seam, and one inside a strip.
    for (x, y) in [(100, 250), (700, 505), (1580, 760), (400, 600)] {
        for j in y..y + 14 { for i in x..x + 9 { b.rgb[(j * w + i) * 3..][..3].fill(255) } }
    }
    let areas = |d: &media_check::picture::Difference| d.regions.iter().map(|r| r.area).collect::<Vec<_>>();
    let (one, strips) = (compare(&a, &b), compare_full(&a, &b, 1280));
    assert_eq!(areas(&one).len(), 4);
    assert_eq!(areas(&one), areas(&strips));
    // The same with a brighter copy, where the whole change is reported once.
    let c = Picture { rgb: b.rgb.iter().map(|v| v.saturating_add(12)).collect(), ..b };
    let d = compare_full(&a, &c, 1280);
    assert!(d.shift.is_some() && d.regions.len() == 4, "{} places", d.regions.len());
}

#[test]
#[ignore = "only prints how long a comparison takes"]
fn speed_of_a_4k_comparison() {
    use media_check::picture::{compare, compare_full, Picture};
    let (w, h) = (3840, 2160);
    let of = |k: usize| Picture { w, h, rgb: (0..w * h * 3).map(|i| ((i / 3 % w) / 20 + (i / 3 / w) / 20 + i * k % 7) as u8).collect() };
    let (a, b) = (of(3), of(5));
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let small = compare(&a.sized(1280, 720), &b.sized(1280, 720)).same();
        let s = t.elapsed();
        println!("small {s:?} {small}, full {:?}", { let t = std::time::Instant::now(); compare_full(&a, &b, 1280); t.elapsed() });
    }
}
