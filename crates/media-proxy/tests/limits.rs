//! Edges around the repaired problems, with clean controls. Ignored tests document what still goes wrong.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn small(to: &Path, seconds: u32, extra: &[&str]) {
    let (look, sound) = (format!("testsrc2=s=320x180:r=25:d={seconds}"), format!("sine=d={seconds}"));
    let mut args = vec!["-f", "lavfi", "-i", &look, "-f", "lavfi", "-i", &sound];
    args.extend(extra);
    args.push(text(to));
    ff(&args);
}

fn samples(file: &Path) -> Vec<f32> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i", text(file), "-map", "0:a:0", "-f", "f32le", "-"]).output().unwrap();
    out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// (tone in hertz, loudness) of one channel after its first tenth of a second.
fn tone(all: &[f32], channel: usize, channels: usize) -> (f64, f64) {
    let own: Vec<f64> = all.iter().skip(channel).step_by(channels).skip(4800).take(38400).map(|s| *s as f64).collect();
    let turns = own.windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count();
    (turns as f64 / 0.8, (own.iter().map(|s| s * s).sum::<f64>() / own.len() as f64).sqrt())
}

/// Each channel has its own tone, so a swap, a mix or a lost channel shows.
#[test]
fn every_channel_keeps_its_place_and_level_whatever_its_label() {
    let t = tempfile::tempdir().unwrap();
    for (n, layout) in ["1c", "2c", "3c", "5c", "7c", "12c", "16c", "5.1(side)", "2.1", "7.1", "LFE", "FC+LFE", "downmix"].into_iter().enumerate() {
        let channels = match layout {
            "5.1(side)" => 6,
            "2.1" => 3,
            "7.1" => 8,
            "LFE" => 1,
            "FC+LFE" | "downmix" => 2,
            _ => layout.trim_end_matches('c').parse().unwrap(),
        };
        let source = t.path().join(format!("{n}.mkv"));
        let tones: Vec<_> = (0..channels).map(|c| format!("sin(2*PI*{}*t)/4", 400 + 50 * c)).collect();
        let sound = format!("aevalsrc={}:s=48000:d=1:c={channels}c", tones.join("|"));
        let places: Vec<_> = (0..channels).map(|c| c.to_string()).collect();
        let label = if layout.ends_with('c') { "anull".into() } else { format!("channelmap={}:{layout}", places.join("|")) };
        ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=1", "-f", "lavfi", "-i", &sound, "-af", &label, "-c:a", "pcm_s24le", text(&source)]);
        let made = job("proxy-make", &t.path().join(format!("p{n}")), json!({"source": source})).unwrap();
        let all = samples(&proxy_of(&made));
        for c in 0..channels {
            let (hertz, level) = tone(&all, c, channels);
            assert!((hertz - (400 + 50 * c) as f64).abs() < 5. && (level - 0.177).abs() < 0.01, "{layout} channel {}: {hertz} Hz at {level}", c + 1);
        }
        println!("{layout}: {channels} channels in place, {}", probe(&proxy_of(&made))["streams"][1]["codec_name"]);
    }
}

/// Click times on the picture's clock, from decoded blocks of sound. No gap filling, so gaps show.
fn click_times(file: &Path) -> Vec<f64> {
    let info = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "frame=pts_time,nb_samples", "-of", "csv=p=0", text(file)])
        .output()
        .unwrap();
    let sound = samples(file);
    let (mut at, mut found) = (0, Vec::<f64>::new());
    for line in String::from_utf8(info.stdout).unwrap().lines() {
        let mut parts = line.trim().split(',');
        let (start, count): (f64, usize) = (parts.next().unwrap().parse().unwrap(), parts.next().unwrap().parse().unwrap());
        for (i, s) in sound.iter().skip(at).take(count).enumerate() {
            let time = start + i as f64 / 48000.;
            if s.abs() > 0.25 && found.last().is_none_or(|l| time - l > 0.4) {
                found.push(time);
            }
        }
        at += count;
    }
    found
}

#[test]
fn many_small_gaps_do_not_add_up() {
    let t = tempfile::tempdir().unwrap();
    let clicks = r"aevalsrc=0.8*sin(2*PI*1000*t)*lt(mod(t\,1)\,0.02)*gte(t\,0.1):s=48000:d=8";
    let gap = |from: f64, ms: u32| format!(r"between(t\,{from}\,{:.3})", from + ms as f64 / 1000. - 0.001);
    let cuts = |list: &[(f64, u32)]| list.iter().map(|(a, b)| gap(*a, *b)).collect::<Vec<_>>().join("+");
    for (name, gone, limit) in [
        ("none", "0".to_owned(), 0.001),
        ("four of 40 ms", cuts(&[(1.3, 40), (2.3, 40), (3.3, 40), (4.3, 40)]), 0.012),
        ("six of 5 ms", cuts(&[(1.3, 5), (2.3, 5), (3.3, 5), (4.3, 5), (5.3, 5), (6.3, 5)]), 0.016),
        ("one of 300 ms", cuts(&[(3.3, 300)]), 0.012),
    ] {
        let source = t.path().join(format!("{name}.mkv"));
        let filter = format!("asetnsamples=240,aselect=not({gone})");
        ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=8", "-f", "lavfi", "-i", clicks, "-af", &filter, "-c:a", "pcm_s16le", text(&source)]);
        let made = job("proxy-make", &t.path().join(name), json!({"source": source})).unwrap();
        let (a, b) = (click_times(&source), click_times(&proxy_of(&made)));
        let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0., f64::max);
        println!("{name}: worst sound shift {:.2} ms", worst * 1000.);
        assert!(a.len() == 7 && b.len() == 7 && worst < limit, "{name}: {a:.3?} {b:.3?}");
        assert!(!made["notes"].to_string().contains("in sync"), "{name}: false alarm");
    }
}

#[test]
fn two_jobs_in_one_folder_do_not_harm_each_other() {
    let t = tempfile::tempdir().unwrap();
    let (source, out) = (t.path().join("a.mp4"), t.path().join("p"));
    small(&source, 20, &[]);
    let results: Vec<_> = thread::scope(|s| {
        let jobs: Vec<_> = (0..3).map(|_| s.spawn(|| job("proxy-make", &out, json!({"source": source, "threads": 1})))).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
    let refused = results.iter().filter_map(|r| r.as_ref().err());
    assert!(refused.clone().all(|e| e.contains("already holds")), "{:?}", refused.collect::<Vec<_>>());
    let check = job("proxy-check", &t.path().join("c"), json!({"receipt": out.join("receipt.json")})).unwrap();
    assert_eq!(check["status"], "ready");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
}

#[test]
fn a_receipt_that_appears_during_the_encode_is_not_replaced() {
    let t = tempfile::tempdir().unwrap();
    let (source, out) = (t.path().join("a.mp4"), t.path().join("p"));
    small(&source, 60, &[]);
    let error = thread::scope(|s| {
        let make = s.spawn(|| job("proxy-make", &out, json!({"source": source, "threads": 1})));
        while !out.join("proxy.unfinished.mp4").exists() {
            assert!(!make.is_finished());
            thread::sleep(Duration::from_millis(5));
        }
        fs::write(out.join("receipt.json"), "mine").unwrap();
        make.join().unwrap().unwrap_err()
    });
    assert!(error.contains("receipt.json"), "{error}");
    assert_eq!(fs::read(out.join("receipt.json")).unwrap(), b"mine");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn ending_the_job_ends_its_encoder() {
    let t = tempfile::tempdir().unwrap();
    let (source, out) = (t.path().join("a.mp4"), t.path().join("p"));
    small(&source, 300, &["-preset", "ultrafast"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-proxy"))
        .args(["proxy-make", text(&out)])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(json!({"source": source, "threads": 1}).to_string().as_bytes()).unwrap();
    let file = out.join("proxy.unfinished.mp4");
    let clock = Instant::now();
    while fs::metadata(&file).map_or(0, |m| m.len()) == 0 {
        assert!(clock.elapsed().as_secs() < 60 && child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(20));
    }
    // While FFmpeg has the file open, Windows refuses to delete it.
    assert!(fs::remove_file(&file).is_err(), "FFmpeg is not running, so this proves nothing");
    child.kill().unwrap();
    child.wait().unwrap();
    thread::sleep(Duration::from_secs(2));
    fs::remove_file(&file).expect("FFmpeg is still running");
}

#[cfg(windows)]
#[test]
fn a_proxy_or_original_that_is_being_written_is_not_discarded() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("a.mp4");
    small(&source, 1, &[]);
    let made = job("proxy-make", &t.path().join("p"), json!({"source": source})).unwrap();
    let config = json!({"receipt": t.path().join("p").join("receipt.json")});
    for (n, file) in [proxy_of(&made), source.clone()].into_iter().enumerate() {
        let open = fs::File::options().append(true).open(&file).unwrap();
        let error = job("proxy-discard", &t.path().join(format!("d{n}")), config.clone()).unwrap_err();
        println!("{error}");
        assert!(error.contains("Another program is using") && error.contains("Nothing was deleted") && proxy_of(&made).exists());
        drop(open);
    }
    job("proxy-discard", &t.path().join("last"), config).unwrap();
    assert!(!proxy_of(&made).exists() && source.exists());
}

/// The graphics card must give the same frames, times and picture as the processor.
#[test]
fn large_pictures_are_the_same_with_and_without_the_graphics_card() {
    let t = tempfile::tempdir().unwrap();
    for (name, kind) in [("plain", &["-pix_fmt", "yuv420p"][..]), ("not on any card", &["-pix_fmt", "yuv422p10le"])] {
        let source = t.path().join(format!("{name}.mp4"));
        let mut args = vec!["-f", "lavfi", "-i", "testsrc2=s=3840x2160:r=30000/1001:d=1", "-c:v", "libx264", "-preset", "veryfast", "-bf", "2"];
        args.extend(kind);
        args.push(text(&source));
        ff(&args);
        let made: Vec<Value> = [true, false]
            .iter()
            .map(|gpu| job("proxy-make", &t.path().join(format!("{name} {gpu}")), json!({"source": source, "gpu": gpu, "threads": 2})).unwrap())
            .collect();
        println!("{name}: graphics card used {}, {} and {} times real time", made[0]["gpu"], made[0]["speed"], made[1]["speed"]);
        assert_eq!(made[1]["gpu"], false);
        let picture = |v: &Value| {
            let out = Command::new("ffmpeg").args(["-v", "error", "-i", text(&proxy_of(v)), "-map", "0:v", "-f", "framemd5", "-"]).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(picture(&made[0]).lines().filter(|l| !l.starts_with('#')).count(), 30);
        assert_eq!(picture(&made[0]), picture(&made[1]), "{name}");
    }
}

/// A large clip with noise written over part of three pictures. The file's structure is untouched.
fn damaged_uhd(t: &Path) -> std::path::PathBuf {
    let source = t.join("damaged.mp4");
    ff(&["-f", "lavfi", "-i", "testsrc2=s=3840x2160:r=30:d=1,noise=alls=14:allf=t", "-c:v", "libx264", "-preset", "ultrafast",
        "-b:v", "60M", "-pix_fmt", "yuv420p", text(&source)]);
    let out = Command::new("ffprobe").args(["-v", "error", "-show_entries", "packet=size,pos", "-of", "csv=p=0", text(&source)]).output().unwrap();
    let places: Vec<(usize, usize)> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            let mut parts = l.split(',').map(|n| n.trim().parse().unwrap());
            (parts.next().unwrap(), parts.next().unwrap())
        })
        .collect();
    let mut bytes = fs::read(&source).unwrap();
    for n in [8, 15, 22] {
        let (size, place) = places[n];
        for (i, b) in bytes[place + size / 3..][..4000].iter_mut().enumerate() {
            *b = ((i * 7919) >> 3) as u8 | 1;
        }
    }
    fs::write(&source, bytes).unwrap();
    source
}

#[test]
fn damaged_pictures_are_never_called_sound() {
    let t = tempfile::tempdir().unwrap();
    let source = damaged_uhd(t.path());
    let usual = job("proxy-make", &t.path().join("usual"), json!({"source": source, "threads": 2})).unwrap();
    assert_eq!((usual["gpu"].clone(), usual["source_damaged"].clone()), (json!(false), json!(true)));
    let card = job("proxy-make", &t.path().join("card"), json!({"source": source, "gpu": true, "threads": 2})).unwrap();
    println!("graphics card used {}: damage {}, {}", card["gpu"], card["source_damaged"], card["notes"]);
    assert!(card["source_damaged"] != json!(false) && !card["notes"].as_array().unwrap().is_empty());
}

/// Known limit, and the reason the graphics card is off unless asked for.
#[test]
#[ignore = "known limit: a graphics card does not report damaged pictures"]
fn the_graphics_card_reports_damage() {
    let t = tempfile::tempdir().unwrap();
    let made = job("proxy-make", &t.path().join("p"), json!({"source": damaged_uhd(t.path()), "gpu": true, "threads": 2})).unwrap();
    assert_eq!(made["source_damaged"], true);
}

fn relink(t: &Path, name: &str, missing: Value, folder: &Path) -> Value {
    job("relink", &t.join(name), json!({"missing": missing, "folders": [folder]})).unwrap()
}

/// Ordinary recordings are still found by their details, so the new doubts are not false alarms.
#[test]
fn ordinary_files_still_match_without_a_hash() {
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("lib");
    fs::create_dir(&lib).unwrap();
    for (name, seconds, kind) in [
        ("web.mp4", 3, &["-movflags", "+faststart"][..]),
        ("phone.mov", 12, &["-c:v", "libx264", "-bf", "2"]),
        ("long.mp4", 60, &["-c:v", "libx264", "-g", "250"]),
        ("stream.mkv", 20, &["-c:v", "libx264", "-c:a", "aac"]),
    ] {
        let file = lib.join(name);
        small(&file, seconds, kind);
        let size = fs::metadata(&file).unwrap().len();
        let length: f64 = probe(&file)["format"]["duration"].as_str().unwrap().parse().unwrap();
        let item = json!([{"path": format!("E:/{name}"), "size": size, "duration": length}]);
        let r = relink(t.path(), name, item.clone(), &lib);
        assert_eq!(r["items"][0]["proof"], "details", "{name}: {}", r["items"][0]);
        // The same file with its last fifth missing but its full size, where it can still be opened.
        let bytes = fs::read(&file).unwrap();
        let mut cut = bytes.clone();
        cut[bytes.len() * 4 / 5..].fill(0);
        fs::write(&file, cut).unwrap();
        let r = relink(t.path(), &format!("{name}-cut"), item, &lib);
        assert_ne!(r["items"][0]["status"], "matched", "{name}");
        println!("{name}: {}", r["items"][0]["candidates"][0]["reasons"]);
        fs::write(&file, bytes).unwrap();
    }
}

/// A link to a place that is searched anyway hides nothing.
#[cfg(windows)]
#[test]
fn a_link_inside_the_searched_folder_is_not_reported() {
    let t = tempfile::tempdir().unwrap();
    let (lib, real) = (t.path().join("lib"), t.path().join("lib").join("real"));
    fs::create_dir_all(&real).unwrap();
    small(&real.join("clip.mp4"), 3, &[]);
    let size = fs::metadata(real.join("clip.mp4")).unwrap().len();
    let length: f64 = probe(&real.join("clip.mp4"))["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(lib.join("link")).arg(&real).output().unwrap().status.success());
    let r = relink(t.path(), "r", json!([{"path": "E:/clip.mp4", "size": size, "duration": length}]), &lib);
    fs::remove_dir(lib.join("link")).unwrap();
    assert_eq!((r["items"][0]["status"].as_str(), r["skipped_folders"].as_array().unwrap().len()), (Some("matched"), 0), "{r}");
}

/// Sequences where nothing matches, and where no hash is known, also stay quick and small.
#[test]
fn long_sequences_stay_quick_when_nothing_is_certain() {
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("lib");
    fs::create_dir(&lib).unwrap();
    for n in 0..4000u32 {
        fs::write(lib.join(format!("shot.{n:06}.dpx")), n.to_be_bytes().repeat(64)).unwrap();
    }
    let run = |name: &str, more: Value| {
        let items: Vec<Value> = (0..4000)
            .map(|n| {
                let mut v = json!({"path": format!("E:/shot.{n:06}.dpx"), "size": 256});
                v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                v
            })
            .collect();
        let r = relink(t.path(), name, json!(items), &lib);
        println!("{name}: {} s", r["seconds"]);
        for (n, item) in r["items"].as_array().unwrap().iter().enumerate() {
            assert_eq!((item["candidate_count"].as_u64(), item["candidates"].as_array().unwrap().len()), (Some(4000), 20));
            assert!(item["candidates"][0]["path"].as_str().unwrap().ends_with(&format!("{n:06}.dpx")), "the best lead is not first");
        }
        r
    };
    run("warm", json!({"sha256": "0".repeat(64)}));
    let other = run("other content", json!({"sha256": "0".repeat(64)}));
    assert_eq!(other["not_found"], 4000);
    let unknown = run("no hash", json!({}));
    assert_eq!(unknown["choose"], 4000);
    assert!(unknown["seconds"].as_f64().unwrap() < 20., "{}", unknown["seconds"]);
}

/// Known limit: a copy with a hole between the places that are looked at. Only a stored hash can tell.
#[test]
#[ignore = "known limit: small holes in the middle are not seen without a hash"]
fn a_hole_in_the_middle_is_noticed() {
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("lib");
    fs::create_dir(&lib).unwrap();
    let file = lib.join("clip.mp4");
    small(&file, 60, &["-movflags", "+faststart"]);
    let length: f64 = probe(&file)["format"]["duration"].as_str().unwrap().parse().unwrap();
    let mut bytes = fs::read(&file).unwrap();
    let (from, to) = (bytes.len() * 35 / 100, bytes.len() * 40 / 100);
    bytes[from..to].fill(0);
    fs::write(&file, &bytes).unwrap();
    let r = relink(t.path(), "r", json!([{"path": "E:/clip.mp4", "size": bytes.len(), "duration": length}]), &lib);
    assert_ne!(r["items"][0]["status"], "matched");
}
