mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn make(dir: &Path, name: &str, source: &Path) -> Value {
    job("proxy-make", &dir.join(name), json!({"source": source, "height": 180, "threads": 2})).unwrap()
}

/// Every frame, time and click of the proxy against its original, read back independently.
fn verify(dir: &Path, name: &str, source: &Path, count: u32) -> Value {
    let hash = media_proxy::file::hash(source).unwrap();
    let made = make(dir, name, source);
    let copy = proxy_of(&made);
    let (a, b) = (frames(source), frames(&copy));
    assert_eq!(a.iter().map(|f| f.0).collect::<Vec<_>>(), (0..count).collect::<Vec<_>>(), "{name}: fixture");
    let worst = a.iter().zip(&b).map(|(x, y)| (x.1 - y.1).abs()).fold(0., f64::max);
    println!("{name}: {} frames, worst time difference {:.1} us", b.len(), worst * 1e6);
    assert!(same(&a, &b), "{name}: frames or times differ");
    let (x, y) = (clicks(source), clicks(&copy));
    let drift = x.iter().zip(&y).map(|(p, q)| (p - q).abs()).max().unwrap();
    println!("{name}: {} clicks, worst sound difference {drift} samples at 48 kHz", x.len());
    assert!(x.len() >= 3 && x.len() == y.len() && drift <= 24, "{name}: {x:?} {y:?}");
    assert_eq!(made["video"]["frames"], count);
    assert_eq!(made["source_damaged"], false, "{name}: false alarm");
    assert_eq!(made["source"]["sha256"], json!(hash));
    assert_eq!(media_proxy::file::hash(source).unwrap(), hash, "the original was touched");
    made
}

#[test]
fn film_and_broadcast_rates_keep_frames_times_and_timecode() {
    let t = tempfile::tempdir().unwrap();
    for (name, rate, code, kind) in [
        ("film", "24000/1001", Some("10:20:30:12"), "mov"),
        ("ntsc", "30000/1001", Some("01:00:59;20"), "mov"),
        ("sixty", "60000/1001", Some("00:59:59;58"), "mp4"),
        ("pal", "25", Some("23:59:58:00"), "mxf"),
        ("plain", "30", None, "mp4"),
        ("rounded", "24000/1001", Some("02:00:00:00"), "mkv"),
    ] {
        let source = t.path().join(format!("{name}.{kind}"));
        let mut extra = vec!["-c:a", "aac"];
        if kind == "mxf" {
            extra = vec!["-c:a", "pcm_s16le", "-c:v", "mpeg2video", "-bf", "2", "-b:v", "20M"];
        }
        if let Some(c) = code {
            extra.extend(["-timecode", c]);
        }
        numbered(&source, 120, rate, 0., &extra);
        let made = verify(t.path(), name, &source, 120);
        assert_eq!(made["video"]["start_timecode"], json!(code), "{name}");
        let info = probe(&proxy_of(&made));
        assert_eq!(info["streams"][0]["tags"]["timecode"], json!(code), "{name}");
        assert_eq!(made["video"]["variable_frame_rate"], false, "{name}");
        let whole = if rate.contains('/') { rate.to_owned() } else { format!("{rate}/1") };
        assert_eq!(info["streams"][0]["r_frame_rate"], json!(whole), "{name}");
        println!("{name}: proxy average rate {}", info["streams"][0]["avg_frame_rate"]);
    }
}

const UNEVEN: [&str; 8] = [
    "-vf", "settb=1/90000,setpts='N*3003+mod(N*N\\,7)*400'", "-fps_mode", "passthrough", "-enc_time_base", "1/90000", "-c:a", "aac",
];

#[test]
fn variable_rate_is_kept_and_the_checker_catches_a_constant_rate_copy() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("vfr.mp4");
    numbered(&source, 150, "30000/1001", 0., &UNEVEN);
    let a = frames(&source);
    let gaps: Vec<f64> = a.windows(2).map(|w| w[1].1 - w[0].1).collect();
    assert!(gaps.iter().cloned().fold(0., f64::max) > 2. * gaps.iter().cloned().fold(1., f64::min), "fixture is not variable");
    let made = verify(t.path(), "vfr", &source, 150);
    assert_eq!(made["video"]["variable_frame_rate"], true);
    let constant = t.path().join("constant.mp4");
    ff(&["-i", text(&source), "-r", "30000/1001", "-c:v", "libx264", "-preset", "veryfast", text(&constant)]);
    assert!(!same(&a, &frames(&constant)), "the checker missed a constant rate copy");
}

#[test]
fn late_sound_and_transport_streams_stay_in_sync() {
    let t = tempfile::tempdir().unwrap();
    for (name, kind, codec, from) in
        [("late-ts", "ts", "aac", 0.5), ("late-mkv", "mkv", "pcm_s16le", 0.31), ("late-mov", "mov", "pcm_s24le", 0.77)]
    {
        let source = t.path().join(format!("{name}.{kind}"));
        numbered(&source, 144, "24000/1001", from, &["-c:a", codec]);
        let first = clicks(&source)[0];
        assert!((first - ((from + 1.) * 48000.) as i64).abs() < 100, "{name} fixture: {first}");
        verify(t.path(), name, &source, 144);
    }
}

#[test]
fn late_picture_keeps_its_offset() {
    let t = tempfile::tempdir().unwrap();
    let (video, source) = (t.path().join("v.mp4"), t.path().join("late.mp4"));
    numbered(&video, 120, "24000/1001", 0., &["-c:a", "aac"]);
    ff(&["-itsoffset", "0.5", "-i", text(&video), "-i", text(&video), "-map", "0:v", "-map", "1:a", "-c", "copy", text(&source)]);
    assert!(frames(&source)[0].1 > 0.49, "fixture");
    verify(t.path(), "late-picture", &source, 120);
}

#[test]
fn rotation_is_kept_and_the_picture_looks_the_same() {
    let t = tempfile::tempdir().unwrap();
    let plain = t.path().join("plain.mp4");
    ff(&["-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30000/1001:d=2", "-c:v", "libx264", "-crf", "12", "-threads", "2", text(&plain)]);
    for angle in ["0", "90", "180", "-90"] {
        let source = t.path().join(format!("turned{angle}.mp4"));
        ff(&["-display_rotation", angle, "-i", text(&plain), "-c", "copy", text(&source)]);
        let made = job("proxy-make", &t.path().join(format!("r{angle}")), json!({"source": source, "height": 360, "threads": 2})).unwrap();
        let copy = proxy_of(&made);
        let turn = |f: &Path| probe(f)["streams"][0]["side_data_list"][0]["rotation"].as_f64().unwrap_or(0.);
        assert_eq!(turn(&copy), turn(&source));
        assert_eq!(turn(&source).abs(), angle.parse::<f64>().unwrap().abs());
        // Both are shown upright here, so a lost or doubled rotation would fail.
        let size = if angle.contains("90") { "360:640" } else { "640:360" };
        let graph = format!("[0:v]scale={size}:flags=bicubic,format=yuv420p[a];[1:v]format=yuv420p[b];[a][b]psnr");
        let out = Command::new("ffmpeg")
            .args(["-hide_banner", "-threads", "2", "-i", text(&source), "-i", text(&copy), "-lavfi", &graph, "-f", "null", "-"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stderr).into_owned();
        let least = |s: &str| s.split("min:").nth(1).and_then(|m| m.split(' ').next()?.parse::<f64>().ok());
        let psnr = log.lines().rev().find_map(least).unwrap_or_else(|| panic!("{log}"));
        println!("rotation {angle}: worst frame PSNR {psnr} dB");
        assert!(psnr > 30., "rotation {angle}: {psnr}");
    }
}

/// Cut on the proxy, then render the same cut from the original.
#[test]
fn an_edit_made_on_the_proxy_exports_the_same_frames_from_the_original() {
    let t = tempfile::tempdir().unwrap();
    for (name, extra) in [("steady", vec!["-timecode", "01:00:00;00", "-c:a", "aac"]), ("uneven", UNEVEN.to_vec())] {
        let source = t.path().join(format!("{name}.mov"));
        numbered(&source, 150, "30000/1001", 0., &extra);
        let folder = t.path().join(name);
        let made = make(t.path(), name, &source);
        let seen = frames(&proxy_of(&made));
        let checked = job("proxy-check", &t.path().join(format!("{name}-check")), json!({"receipt": folder.join("receipt.json")})).unwrap();
        let (edit, export) = (checked["edit_with"].as_str().unwrap(), checked["export_with"].as_str().unwrap());
        assert_eq!(Path::new(export), source);
        assert_ne!(edit, export);
        // In and out points come only from the proxy, half a frame early as an editor would store them.
        let (from, to) = (seen[40].1 - 0.005, seen[100].1 - 0.005);
        let cut = format!("trim=start={from:.6}:end={to:.6},setpts=PTS-STARTPTS");
        let render = |input: &str, filter: &str, to: &str| {
            let to = t.path().join(format!("{name}-{to}.nut"));
            ff(&["-i", input, "-map", "0:v:0", "-vf", filter, "-fps_mode", "passthrough", "-enc_time_base", "demux", "-c:v", "ffv1", text(&to)]);
            to
        };
        let draft = render(edit, &cut, "draft");
        let full = render(export, &cut, "full");
        let reference = render(export, "select='between(n,40,99)',setpts=PTS-STARTPTS", "reference");
        let hashes = |f: &Path| {
            let out = Command::new("ffmpeg").args(["-v", "error", "-i", text(f), "-map", "0:v", "-f", "framemd5", "-"]).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert!(same(&frames(&draft), &frames(&full)), "{name}: switching to the original moved frames");
        assert_eq!(frames(&full).iter().map(|f| f.0).collect::<Vec<_>>(), (40..100).collect::<Vec<_>>());
        assert_eq!(hashes(&full), hashes(&reference), "{name}: the export is not full quality");
        assert_ne!(hashes(&draft), hashes(&full));
        assert_eq!(probe(&full)["streams"][0]["width"], 640);
        // The whole clip, exported from each, starts at the same timecode with the same frames.
        let whole = |input: &str, to: &str| {
            let to = t.path().join(format!("{name}-{to}.mov"));
            ff(&["-i", input, "-map", "0:v:0", "-fps_mode", "passthrough", "-enc_time_base", "demux", "-c:v", "libx264", "-crf", "12", text(&to)]);
            to
        };
        let (a, b) = (whole(edit, "whole-draft"), whole(export, "whole-full"));
        assert!(same(&frames(&a), &frames(&b)) && frames(&b).len() == 150);
        let code = |f: &Path| probe(f)["streams"][0]["tags"]["timecode"].clone();
        assert_eq!(code(&a), code(&source), "{name}");
        assert_eq!(code(&b), code(&source), "{name}");
        assert_eq!(code(&source), if name == "steady" { json!("01:00:00;00") } else { Value::Null });
    }
}

#[test]
fn colour_and_many_channels_survive() {
    let t = tempfile::tempdir().unwrap();
    let pixel = |f: &Path| {
        let out = Command::new("ffmpeg")
            .args(["-v", "error", "-i", text(f), "-vf", "scale=1:1", "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
            .output()
            .unwrap();
        out.stdout
    };
    let sound = "aevalsrc='sin(400*t)/4|sin(500*t)/4|sin(600*t)/4|sin(700*t)/4|sin(800*t)/4|sin(900*t)/4':s=48000:d=1";
    for (name, format, codec) in [("rgb", "gbrp", "utvideo"), ("full", "yuvj420p", "libx264"), ("ten", "yuv422p10le", "ffv1")] {
        let source = t.path().join(format!("{name}.mkv"));
        ff(&["-f", "lavfi", "-i", &format!("color=0xC04080:s=1280x720:r=25:d=1,format={format}"), "-f", "lavfi", "-i", sound,
            "-c:v", codec, "-c:a", "pcm_s16le", text(&source)]);
        let made = make(t.path(), name, &source);
        let copy = proxy_of(&made);
        let (a, b) = (pixel(&source), pixel(&copy));
        println!("{name}: {a:?} {b:?}");
        assert!(a.iter().zip(&b).all(|(x, y)| x.abs_diff(*y) <= 6), "{name}: {a:?} {b:?}");
        assert_eq!(probe(&copy)["streams"][1]["channels"], 6);
    }
}

#[test]
fn stale_swapped_and_moved_originals_are_noticed() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("a.mp4");
    numbered(&source, 60, "25", 0., &["-c:a", "aac"]);
    make(t.path(), "p", &source);
    let receipt = t.path().join("p/receipt.json");
    let mut n = 0;
    let mut check = |more: Value| {
        n += 1;
        let mut c = json!({"receipt": receipt});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        job("proxy-check", &t.path().join(format!("c{n}")), c).unwrap()
    };
    assert_eq!(check(json!({}))["status"], "ready");
    assert_eq!(check(json!({"quick": true}))["status"], "ready");

    // Moved: missing, then reconnected by content.
    let moved = t.path().join("moved.mp4");
    fs::rename(&source, &moved).unwrap();
    let gone = check(json!({}));
    assert_eq!((gone["status"].as_str(), gone["export_with"].is_null(), gone["edit_with"].is_null()), (Some("source_missing"), true, false));
    let back = check(json!({"source": moved}));
    assert_eq!((back["status"].as_str(), back["reconnected"].as_bool()), (Some("ready"), Some(true)));
    assert_eq!(back["export_with"], json!(moved));

    // Swapped: another file of the same size in the same place.
    let mut bytes = fs::read(&moved).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(&source, &bytes).unwrap();
    for quick in [true, false] {
        let swapped = check(json!({"quick": quick}));
        assert_eq!(swapped["status"], "source_changed");
        assert!(swapped["export_with"].is_null() && swapped["edit_with"].is_null());
    }
    // Same size and date too: only the full check can tell, and it does.
    fs::File::options().write(true).open(&source).unwrap().set_modified(fs::metadata(&moved).unwrap().modified().unwrap()).unwrap();
    assert_eq!(check(json!({}))["status"], "source_changed");
    // Touched but not changed is still fine.
    fs::copy(&moved, &source).unwrap();
    fs::File::options().write(true).open(&source).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    assert_eq!(check(json!({"quick": true}))["status"], "ready");

    let copy = t.path().join("p/proxy.mp4");
    let good = fs::read(&copy).unwrap();
    fs::write(&copy, &good[..good.len() - 1]).unwrap();
    assert_eq!(check(json!({"quick": true}))["status"], "proxy_changed");
    fs::remove_file(&copy).unwrap();
    assert_eq!(check(json!({}))["status"], "proxy_missing");
}

#[test]
fn discard_deletes_only_a_proven_proxy() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("original.mp4");
    numbered(&source, 50, "25", 0., &["-c:a", "aac"]);
    let hash = media_proxy::file::hash(&source).unwrap();
    let size = fs::metadata(&source).unwrap().len();
    make(t.path(), "p", &source);
    let (receipt, copy) = (t.path().join("p").join("receipt.json"), t.path().join("p").join("proxy.mp4"));
    let good: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    let proxy = fs::read(&copy).unwrap();
    let mut n = 0;
    let mut discard = |config: Value| {
        n += 1;
        job("proxy-discard", &t.path().join(format!("d{n}")), config)
    };
    let mut refused = |name: &str, folder: &Path, config: Value| {
        let victim = folder.join("proxy.mp4");
        let error = discard(config).expect_err(name);
        println!("{name}: {error}");
        assert_eq!(media_proxy::file::hash(&source).unwrap(), hash, "{name}: the original was harmed");
        assert!(fs::symlink_metadata(&victim).is_ok(), "{name}: something was deleted");
    };
    let edited = |change: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        change(&mut v);
        fs::write(&receipt, v.to_string()).unwrap();
    };
    let p = t.path().join("p");
    let plain = json!({"receipt": receipt});

    for name in ["../original.mp4", "original.mp4", text(&source)] {
        edited(&|v| {
            v["proxy"]["file"] = json!(name);
            v["proxy"]["sha256"] = json!(hash);
            v["proxy"]["bytes"] = json!(size);
        });
        refused(&format!("receipt pointing at {}", if name == text(&source) { "an absolute path" } else { name }), &p, plain.clone());
    }
    edited(&|v| v["preset"] = json!("ingest"));
    refused("another job's receipt", &p, plain.clone());
    edited(&|_| ());

    // An original placed under the proxy's name, with a receipt rewritten to match it.
    let forged = |v: &mut Value| {
        v["proxy"]["sha256"] = json!(hash);
        v["proxy"]["bytes"] = json!(size);
        v["source"]["sha256"] = json!("0".repeat(64));
    };
    fs::copy(&source, &copy).unwrap();
    refused("original copied over the proxy", &p, plain.clone());
    edited(&forged);
    refused("original copied over the proxy, forged receipt", &p, json!({"receipt": receipt, "without_original": true}));
    fs::remove_file(&copy).unwrap();
    fs::hard_link(&source, &copy).unwrap();
    refused("hard link to the original, forged receipt", &p, json!({"receipt": receipt, "without_original": true}));
    fs::remove_file(&copy).unwrap();
    edited(&|_| ());

    // The recorded original is the very file beside the receipt.
    fs::write(&copy, &proxy).unwrap();
    edited(&|v| v["source"]["path"] = json!(copy));
    refused("original is the proxy itself", &p, json!({"receipt": receipt, "without_original": true}));
    edited(&|_| ());

    #[cfg(windows)]
    {
        fs::remove_file(&copy).unwrap();
        let precious = t.path().join("precious");
        fs::create_dir(&precious).unwrap();
        fs::write(precious.join("keep.txt"), "keep").unwrap();
        assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&copy).arg(&precious).output().unwrap().status.success());
        refused("folder link named like the proxy", &p, plain.clone());
        assert!(precious.join("keep.txt").is_file());
        fs::remove_dir(&copy).unwrap();
    }
    let mut altered = proxy.clone();
    let end = altered.len() - 100;
    altered[end] ^= 1;
    fs::write(&copy, &altered).unwrap();
    refused("altered proxy", &p, plain.clone());
    fs::write(&copy, &proxy).unwrap();

    // The only copy left is kept unless that is asked for.
    let away = t.path().join("away.mp4");
    fs::rename(&source, &away).unwrap();
    assert!(discard(plain.clone()).unwrap_err().contains("only copy"));
    assert!(copy.is_file());
    fs::rename(&away, &source).unwrap();

    // Clean control: the real proxy goes, and nothing else does.
    let before = fs::read_dir(&p).unwrap().count();
    let done = discard(plain.clone()).unwrap();
    assert_eq!(done["freed_bytes"], json!(proxy.len()));
    assert!(!copy.exists() && receipt.is_file());
    assert_eq!(fs::read_dir(&p).unwrap().count(), before - 1);
    assert_eq!(media_proxy::file::hash(&source).unwrap(), hash);
    assert!(discard(plain).unwrap_err().contains("already gone"));
}

#[test]
fn bad_input_leaves_nothing_behind() {
    let t = tempfile::tempdir().unwrap();
    let (junk, sound, source) = (t.path().join("junk.mp4"), t.path().join("sound.wav"), t.path().join("a.mp4"));
    fs::write(&junk, b"not a video").unwrap();
    ff(&["-f", "lavfi", "-i", "sine=d=1", text(&sound)]);
    numbered(&source, 25, "25", 0., &["-c:a", "aac"]);
    let made = make(t.path(), "p", &source);
    for (n, (file, says)) in [
        (junk.clone(), "Cannot read this media"),
        (sound, "no video"),
        (proxy_of(&made), "already a proxy"),
        (t.path().join("absent.mp4"), "existing"),
    ].into_iter().enumerate() {
        let out = t.path().join(format!("bad{n}"));
        let error = job("proxy-make", &out, json!({"source": file, "threads": 2})).unwrap_err();
        assert!(error.contains(says), "{error}");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }
    // A file cut off part way still lists frames that are not there. An unlucky name is not damage.
    let (whole, cut) = (t.path().join("corrupt partial file.mp4"), t.path().join("cut.mp4"));
    ff(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=25:d=4", "-f", "lavfi", "-i", "sine=d=4", "-c:v", "libx264", "-threads", "2",
        "-movflags", "+faststart", text(&whole)]);
    let bytes = fs::read(&whole).unwrap();
    fs::write(&cut, &bytes[..bytes.len() * 2 / 3]).unwrap();
    assert_eq!(make(t.path(), "whole", &whole)["source_damaged"], false);
    let made = make(t.path(), "cut", &cut);
    println!("cut off file: {} of 100 frames, {}", made["video"]["frames"], made["notes"]);
    assert_eq!(made["source_damaged"], true);
    assert!(made["notes"].to_string().contains("damaged or missing"));
    assert!(made["video"]["frames"].as_u64().unwrap() < 100);
    // This file claims the same time for several frames. A wrong proxy is refused, not kept.
    let muddled = t.path().join("muddled.mxf");
    numbered(&muddled, 50, "25", 0., &["-c:a", "pcm_s16le", "-bf", "3"]);
    let out = t.path().join("muddled");
    let error = job("proxy-make", &out, json!({"source": muddled, "threads": 2})).unwrap_err();
    assert!(error.contains("frame for frame"), "{error}");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    // An existing file in the job folder is never replaced or removed.
    let busy = t.path().join("busy");
    fs::create_dir(&busy).unwrap();
    fs::write(busy.join("proxy.mp4"), "mine").unwrap();
    assert!(job("proxy-make", &busy, json!({"source": source})).is_err());
    assert_eq!(fs::read(busy.join("proxy.mp4")).unwrap(), b"mine");
}
