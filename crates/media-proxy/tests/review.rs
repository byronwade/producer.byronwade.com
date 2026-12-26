//! Problems found by independent review. Each test fails until its problem is repaired.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn small(to: &Path, seconds: u32) {
    let look = format!("testsrc2=s=320x180:r=25:d={seconds}");
    let sound = format!("sine=d={seconds}");
    ff(&["-f", "lavfi", "-i", &look, "-f", "lavfi", "-i", &sound, text(to)]);
}

/// A file moved to the proxy's name while the proxy is being hashed must not be deleted.
#[test]
fn discard_deletes_only_the_file_it_checked() {
    let t = tempfile::tempdir().unwrap();
    let (source, precious) = (t.path().join("a.mp4"), t.path().join("precious.mov"));
    small(&source, 2);
    fs::write(&precious, "the only copy").unwrap();
    let made = job("proxy-make", &t.path().join("p"), json!({"source": source})).unwrap();
    let (receipt, copy) = (t.path().join("p").join("receipt.json"), proxy_of(&made));
    // As large as the proxy of a long recording, so reading it takes a while.
    fs::File::options().write(true).open(&copy).unwrap().set_len(3 << 30).unwrap();
    let mut v = made.clone();
    v["proxy"]["bytes"] = json!(3u64 << 30);
    v["proxy"]["sha256"] = json!(media_proxy::file::hash(&copy).unwrap());
    fs::write(&receipt, v.to_string()).unwrap();
    let out = t.path().join("d");
    let discard = thread::spawn(move || job("proxy-discard", &out, json!({"receipt": receipt})));
    thread::sleep(Duration::from_millis(1200));
    assert!(!discard.is_finished(), "the swap came too late to test anything");
    // A repair may instead lock the proxy, which makes this swap fail. That is fine too.
    let swapped = fs::rename(&copy, t.path().join("aside.mp4")).is_ok() && fs::rename(&precious, &copy).is_ok();
    let result = discard.join().unwrap();
    let kept = if swapped { &copy } else { &precious };
    assert_eq!(fs::read(kept).ok().as_deref(), Some(&b"the only copy"[..]), "another file was deleted: {result:?}");
}

#[test]
fn discard_reads_the_original_before_deleting_the_only_good_picture() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("a.mp4");
    small(&source, 1);
    let made = job("proxy-make", &t.path().join("p"), json!({"source": source})).unwrap();
    let meta = fs::metadata(&source).unwrap();
    fs::write(&source, vec![0; meta.len() as usize]).unwrap();
    fs::File::options().write(true).open(&source).unwrap().set_modified(meta.modified().unwrap()).unwrap();
    let result = job("proxy-discard", &t.path().join("d"), json!({"receipt": t.path().join("p").join("receipt.json")}));
    assert!(result.is_err() && proxy_of(&made).exists(), "{result:?}");
}

#[test]
fn a_file_that_appears_during_the_encode_is_not_replaced() {
    let t = tempfile::tempdir().unwrap();
    let (source, out) = (t.path().join("a.mp4"), t.path().join("p"));
    small(&source, 120);
    let (from, to) = (source.clone(), out.clone());
    let make = thread::spawn(move || job("proxy-make", &to, json!({"source": from, "threads": 1})));
    let clock = Instant::now();
    while !out.join("proxy.unfinished.mp4").exists() {
        assert!(clock.elapsed().as_secs() < 30 && !make.is_finished());
        thread::sleep(Duration::from_millis(5));
    }
    fs::write(out.join("proxy.mp4"), "mine").unwrap();
    let result = make.join().unwrap();
    assert_eq!(fs::read(out.join("proxy.mp4")).unwrap(), b"mine", "{:?}", result.map(|v| v["preset"].clone()));
}

/// Loudness of each channel, decoded without any conversion.
fn levels(file: &Path, channels: usize) -> Vec<f64> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i", text(file), "-map", "0:a:0", "-f", "f32le", "-"]).output().unwrap();
    let all: Vec<f64> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64).collect();
    (0..channels)
        .map(|c| {
            let own: Vec<f64> = all.iter().skip(c).step_by(channels).skip(4800).take(38400).copied().collect();
            (own.iter().map(|s| s * s).sum::<f64>() / own.len() as f64).sqrt()
        })
        .collect()
}

/// Eight separate microphones in an MXF file. AAC treats the fourth as a bass channel and mutes it.
#[test]
fn every_microphone_of_a_multichannel_file_can_be_heard() {
    let t = tempfile::tempdir().unwrap();
    for channels in [2, 4, 6, 8] {
        let source = t.path().join(format!("mics{channels}.mxf"));
        let tone = format!("aevalsrc={}:s=48000:d=1:c={channels}c", vec!["sin(2*PI*440*t)/4"; channels].join("|"));
        ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=1", "-f", "lavfi", "-i", &tone, "-c:v", "mpeg2video", "-c:a", "pcm_s24le", text(&source)]);
        let made = job("proxy-make", &t.path().join(format!("p{channels}")), json!({"source": source})).unwrap();
        let (a, b) = (levels(&source, channels), levels(&proxy_of(&made), channels));
        println!("{channels}: {a:.3?} {b:.3?}");
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.02), "{channels} channels: {a:.3?} became {b:.3?}");
    }
}

/// Click times taken from decoded sound frames. No resampler, so small gaps show.
fn click_times(file: &Path) -> Vec<f64> {
    let info = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "frame=pts_time,nb_samples", "-of", "csv=p=0", text(file)])
        .output()
        .unwrap();
    let out = Command::new("ffmpeg").args(["-v", "error", "-i", text(file), "-map", "0:a:0", "-af", "aresample=async=0", "-ac", "1", "-f", "s16le", "-"]).output().unwrap();
    let sound: Vec<i16> = out.stdout.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let (mut at, mut found) = (0, Vec::<f64>::new());
    for line in String::from_utf8(info.stdout).unwrap().lines() {
        let mut parts = line.trim().split(',');
        let start: f64 = parts.next().unwrap().parse().unwrap();
        let count: usize = parts.next().unwrap().parse().unwrap();
        for (i, s) in sound.iter().skip(at).take(count).enumerate() {
            let time = start + i as f64 / 48000.;
            if s.unsigned_abs() > 8000 && found.last().is_none_or(|l| time - l > 0.4) {
                found.push(time);
            }
        }
        at += count;
    }
    found
}

#[test]
fn a_short_gap_in_the_sound_does_not_move_the_rest() {
    let t = tempfile::tempdir().unwrap();
    let clicks = r"aevalsrc=0.8*sin(2*PI*1000*t)*lt(mod(t\,1)\,0.02)*gte(t\,0.1):s=48000:d=8";
    for (name, drop) in [("clean", "asetnsamples=480"), ("gap", r"asetnsamples=480,aselect=not(between(t\,3.3\,3.379))")] {
        let source = t.path().join(format!("{name}.mkv"));
        ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=8", "-f", "lavfi", "-i", clicks, "-af", drop, "-c:a", "pcm_s16le", text(&source)]);
        let made = job("proxy-make", &t.path().join(name), json!({"source": source})).unwrap();
        let (a, b) = (click_times(&source), click_times(&proxy_of(&made)));
        let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0., f64::max);
        println!("{name}: worst sound shift {:.1} ms", worst * 1000.);
        assert!(a.len() == 7 && b.len() == 7 && worst < 0.012, "{name}: {a:.3?} {b:.3?}");
    }
}

/// Phones add a second sound track that FFmpeg cannot decode. The picture and the normal track still can be used.
#[test]
fn one_unreadable_sound_track_does_not_stop_the_proxy() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("phone.mov");
    ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=2", "-f", "lavfi", "-i", "sine=d=2", "-map", "0", "-map", "1", "-map", "1",
        "-c:a:0", "aac", "-c:a:1", "pcm_s16le", text(&source)]);
    let mut bytes = fs::read(&source).unwrap();
    let at = bytes.windows(4).rposition(|w| w == b"sowt").unwrap();
    bytes[at..at + 4].copy_from_slice(b"apac");
    fs::write(&source, bytes).unwrap();
    let made = job("proxy-make", &t.path().join("p"), json!({"source": source})).unwrap();
    assert_eq!(made["video"]["frames"], 50);
    assert!(!made["notes"].as_array().unwrap().is_empty(), "the lost track must be mentioned");
}

fn relink(t: &Path, name: &str, missing: Value, folder: &Path) -> Value {
    job("relink", &t.join(name), json!({"missing": missing, "folders": [folder]})).unwrap()
}

#[test]
fn fixed_size_video_and_half_copied_files_are_not_matched_without_a_hash() {
    let t = tempfile::tempdir().unwrap();
    let mut wrong = Vec::new();
    for (kind, args) in [
        ("mxf", &["-s", "1920x1080", "-pix_fmt", "yuv422p10le", "-c:v", "libx264", "-avcintra-class", "100"][..]),
        ("mov", &["-pix_fmt", "yuv422p", "-c:v", "mpeg2video", "-g", "1", "-b:v", "30M", "-minrate", "30M", "-maxrate", "30M", "-bufsize", "1200000"]),
    ] {
        let (a, b) = (t.path().join(format!("{kind}-a")), t.path().join(format!("{kind}-b")));
        for (dir, look) in [(&a, "testsrc2=s=720x576:r=25"), (&b, "mandelbrot=s=720x576:r=25")] {
            fs::create_dir(dir).unwrap();
            let mut all = vec!["-f", "lavfi", "-i", look, "-t", "2"];
            all.extend(args);
            let to = dir.join(format!("C0001.{kind}"));
            all.push(text(&to));
            ff(&all);
        }
        let mine = a.join(format!("C0001.{kind}"));
        let size = fs::metadata(&mine).unwrap().len();
        assert_eq!(size, fs::metadata(b.join(format!("C0001.{kind}"))).unwrap().len(), "{kind}: fixture");
        let r = relink(t.path(), &format!("{kind}-r"), json!([{"path": mine, "size": size, "duration": 2.0}]), &b);
        if r["items"][0]["status"] == "matched" {
            wrong.push(kind);
        }
    }
    // The header arrived, and the rest of the reserved space is still empty.
    let folder = t.path().join("cut");
    fs::create_dir(&folder).unwrap();
    let cut = folder.join("C0001.mp4");
    ff(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=25:d=2", "-movflags", "+faststart", text(&cut)]);
    let size = fs::metadata(&cut).unwrap().len();
    let file = fs::File::options().write(true).open(&cut).unwrap();
    file.set_len(size / 4).unwrap();
    file.set_len(size).unwrap();
    drop(file);
    let r = relink(t.path(), "cut-r", json!([{"path": "E:/C0001.mp4", "size": size, "duration": 2.0}]), &folder);
    if r["items"][0]["status"] == "matched" {
        wrong.push("half-copied");
    }
    assert!(wrong.is_empty(), "wrong files called a match: {wrong:?}");
}

#[cfg(windows)]
#[test]
fn a_file_name_that_is_not_valid_text_does_not_stop_relinking() {
    use std::os::windows::ffi::OsStringExt;
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("lib");
    fs::create_dir(&lib).unwrap();
    let odd = std::ffi::OsString::from_wide(&[0x61, 0xD83D, 0x62]);
    fs::write(lib.join(odd), [1; 777]).unwrap();
    fs::write(lib.join("clip.mp4"), [2; 777]).unwrap();
    let r = relink(t.path(), "r", json!([{"path": "E:/clip.mp4", "size": 777}]), &lib);
    assert_eq!(r["items"][0]["candidate_count"], 2);
}

#[cfg(windows)]
#[test]
fn folder_links_that_were_not_searched_are_reported() {
    let t = tempfile::tempdir().unwrap();
    let (lib, real) = (t.path().join("lib"), t.path().join("real"));
    fs::create_dir(&lib).unwrap();
    fs::create_dir(&real).unwrap();
    fs::write(real.join("clip.mp4"), [2; 777]).unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(lib.join("Media")).arg(&real).output().unwrap().status.success());
    let r = relink(t.path(), "r", json!([{"path": "E:/clip.mp4", "size": 777}]), &lib);
    fs::remove_dir(lib.join("Media")).unwrap();
    assert!(!r["skipped_folders"].as_array().unwrap().is_empty(), "{r}");
}

/// Frames of an uncompressed sequence all have one size.
#[test]
fn a_moved_image_sequence_does_not_take_quadratic_time() {
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("lib");
    fs::create_dir(&lib).unwrap();
    let mut items = Vec::new();
    for n in 0..2000u32 {
        let file = lib.join(format!("shot.{n:06}.dpx"));
        fs::write(&file, n.to_be_bytes().repeat(64)).unwrap();
        items.push(json!({"path": format!("E:/shot.{n:06}.dpx"), "size": 256, "sha256": media_proxy::file::hash(&file).unwrap()}));
    }
    // The first run also warms the disk cache.
    let time = |name: &str, count: usize| {
        let clock = Instant::now();
        assert_eq!(relink(t.path(), name, json!(items[..count]), &lib)["matched"], count);
        clock.elapsed().as_secs_f64()
    };
    time("warm", 1);
    let (few, many) = (time("few", 1), time("many", 2000));
    println!("1 item {few:.2} s, 2000 items {many:.2} s");
    assert!(many < few * 3. + 2., "1 item took {few:.2} s and 2000 took {many:.2} s");
}
