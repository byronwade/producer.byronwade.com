mod common;
use common::*;
use serde_json::json;
use std::{fs, path::Path, time::{Duration, Instant}};

fn sound(file: &Path) -> Vec<String> {
    sums(file, &["-map", "0:a", "-c", "copy"])
}
/// How far the sound starts before the picture.
fn offset(file: &Path) -> f64 {
    let first = |s: &str| {
        let o = std::process::Command::new("ffprobe").args(["-v", "error", "-select_streams", s, "-show_entries", "frame=best_effort_timestamp_time", "-read_intervals", "%+#8", "-of", "csv=p=0"]).arg(file).output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().next().unwrap().trim_end_matches(',').trim().parse::<f64>().unwrap()
    };
    first("v:0") - first("a:0")
}

#[test]
fn keeps_times_colors_shape_and_sound() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let tone = "sine=f=440:d=2:r=48000";
    let make = |name: &str, picture: &str, args: &[&str]| {
        let mut a = vec!["-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", tone];
        a.extend(args);
        ffmpeg(&a, &p(name));
    };
    let hd = "-colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv";
    let split = |s: &'static str| s.split(' ').collect::<Vec<_>>();
    make("plain.mp4", "testsrc2=s=320x180:r=30000/1001:d=1.5,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv", &[&split("-c:v libx264 -preset ultrafast -c:a aac")[..], &split(hd)].concat());
    make("full.mp4", "testsrc2=s=320x180:r=25:d=1,scale=out_range=full,setparams=range=pc:colorspace=smpte170m:color_primaries=smpte170m:color_trc=smpte170m,setsar=4/3", &split("-c:v libx264 -preset ultrafast -c:a aac"));
    make("hdr.mp4", "testsrc2=s=320x180:r=50:d=0.6,format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv", &split("-c:v libx265 -preset ultrafast -x265-params log-level=error -c:a aac"));
    make("phone.mov", "testsrc2=s=320x180:r=30:d=1,select='not(eq(mod(n,7),3))+0'", &split("-fps_mode passthrough -c:v libx264 -preset ultrafast -c:a pcm_s16le"));
    // Sound begins first, as in a recording trimmed without encoding.
    make("late.mp4", "testsrc2=s=320x180:r=30:d=1,setpts=PTS+0.237/TB", &split("-fps_mode passthrough -c:v libx264 -preset ultrafast -bf 2 -c:a aac"));
    make("screen.mkv", "testsrc2=s=320x180:r=30:d=1,format=yuv444p", &split("-c:v libx264 -preset ultrafast -c:a libopus"));
    ffmpeg(&["-display_rotation:v:0", "90", "-i", p("plain.mp4").to_str().unwrap(), "-c", "copy"], &p("turned.mp4"));
    let tags = "stream=pix_fmt,sample_aspect_ratio,color_space,color_transfer,color_primaries:stream_side_data=rotation";
    for name in ["plain.mp4", "full.mp4", "hdr.mp4", "phone.mov", "late.mp4", "screen.mkv", "turned.mp4"] {
        let src = p(name);
        let before = (fs::read(&src).unwrap(), fs::metadata(&src).unwrap().modified().unwrap());
        for (preset, extra) in [("restore", json!({"noise": 3})), ("upscale", json!({"scale": 1.5})), ("interpolate", json!({}))] {
            let mut c = extra.clone();
            c["file"] = json!(src);
            let (out, r) = made(preset, &p(&format!("{name}-{preset}")), c);
            let (a, b) = (shown(&src), shown(&out));
            if preset == "interpolate" {
                assert!((b.len() as i64 - 2 * a.len() as i64).abs() <= if name == "phone.mov" { 99 } else { 0 }, "{name}: {} to {}", a.len(), b.len());
                let last = |t: &[f64], gap: f64| t[t.len() - 1] - t[0] + gap;
                let rate: Vec<f64> = r["fps"].as_str().unwrap().split('/').map(|v| v.parse().unwrap()).collect();
                assert!((last(&b, rate[1] / rate[0]) - r["duration"].as_f64().unwrap()).abs() < rate[1] / rate[0] + 1e-3, "{name}");
            } else {
                assert_eq!(a.len(), b.len(), "{name} {preset}");
                let far = a.iter().zip(&b).map(|(x, y)| ((x - a[0]) - (y - b[0])).abs()).fold(0., f64::max);
                assert!(far < 1e-5, "{name} {preset}: times moved by {far}");
            }
            let read = |f: &Path| probe(f, tags).lines().next().unwrap().to_owned();
            assert_eq!(read(&src), read(&out), "{name} {preset}");
            let range = |f: &Path| probe(f, "stream=color_range").contains("pc");
            assert_eq!(range(&src), range(&out), "{name} {preset}");
            assert_eq!(sound(&src), sound(&out), "{name} {preset}: sound packets must be the same");
            let (x, y) = (offset(&src), offset(&out));
            assert!((x - y).abs() < 0.0015, "{name} {preset}: sound moved from {x} to {y}");
        }
        assert_eq!(before, (fs::read(&src).unwrap(), fs::metadata(&src).unwrap().modified().unwrap()), "{name} was changed");
    }
}

#[test]
fn a_stopped_job_carries_on_and_ends_the_same() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=160x96:r=30:d=30,noise=all_seed=2:alls=12:allf=t", "-f", "lavfi", "-i", "sine=d=30", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-c:a", "aac"], &p("src.mp4"));
    for (preset, total) in [("restore", 900), ("interpolate", 1800)] {
        let config = json!({"file": p("src.mp4"), "threads": 2});
        let (whole, _) = made(preset, &p(&format!("{preset}-whole")), config.clone());
        let folder = p(&format!("{preset}-stopped"));
        // Stop it twice, the second time with a half-written line in its notes.
        for round in 1..3 {
            let mut child = start(preset, &folder, &config);
            let begin = Instant::now();
            while lines(&folder) < round + 1 {
                assert!(begin.elapsed() < Duration::from_secs(240) && child.try_wait().unwrap().is_none(), "{preset} ended early");
                std::thread::sleep(Duration::from_millis(2));
            }
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(!folder.join("receipt.json").exists());
        }
        use std::io::Write;
        fs::OpenOptions::new().append(true).open(found(&folder, "made.jsonl").unwrap()).unwrap().write_all(b"{\"piece\":\"0000").unwrap();
        // Other settings must not be mixed in.
        let wrong = job(preset, &folder, json!({"file": p("src.mp4"), "quality": 30}));
        assert!(wrong["error"].as_str().unwrap().contains("different settings"), "{wrong}");
        let (again, r) = made(preset, &folder, config);
        println!("{preset}: kept {} of {total} frames", r["resumed_frames"]);
        assert!(r["resumed_frames"].as_u64().unwrap() >= 480 && r["frames"] == total);
        assert_eq!(pictures(&whole), pictures(&again), "{preset}");
        assert_eq!(sound(&p("src.mp4")), sound(&again));
        assert_eq!(names(&folder), ["receipt.json", if preset == "restore" { "restored.mp4" } else { "smooth.mp4" }]);
        assert!(job(preset, &folder, json!({"file": p("src.mp4")}))["error"].as_str().unwrap().contains("already"));
    }
}

#[test]
fn a_preview_shows_what_the_full_job_will_make() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=6,noise=all_seed=2:alls=14:allf=t", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "8", "-g", "60"], &p("src.mp4"));
    for (preset, per) in [("restore", 30), ("upscale", 30), ("interpolate", 60)] {
        let (full, whole) = made(preset, &p(&format!("{preset}-full")), json!({"file": p("src.mp4"), "codec": "lossless"}));
        let r = job(preset, &p(&format!("{preset}-look")), json!({"file": p("src.mp4"), "codec": "lossless", "preview": {"at": 4, "seconds": 0.5}}));
        assert!(r["error"].is_null(), "{r}");
        let view = &r["preview"];
        let clip = pictures(view["clip"].as_str().unwrap().as_ref());
        assert_eq!((view["at"].as_f64(), clip.len()), (Some(4.), per / 2));
        assert_eq!(clip, pictures(&full)[4 * per..4 * per + per / 2], "{preset}");
        for side in ["before", "after"] {
            assert!(probe(view[side].as_str().unwrap().as_ref(), "stream=codec_name,width").starts_with("png"), "{preset} {side}");
        }
        assert!(r["output"].is_null());
        // Other work on the computer comes and goes between the two runs, so this only catches a guess of the wrong size.
        let (guess, truth) = (r["full_job_seconds"].as_f64().unwrap(), whole["seconds"].as_f64().unwrap());
        println!("{preset} preview of {} frames took {} s, guessed {guess} s for the full job, which took {truth} s", clip.len(), r["seconds"]);
        assert!(guess > truth / 5. && guess < truth * 5. + 2., "{preset}: guessed {guess} s, took {truth} s");
        assert!(r["notes"].to_string().contains("the whole video would take about"), "{r}");
    }
}

/// A job tells the time left from its first pictures on, and not only when a piece of 240 is saved.
#[test]
fn a_running_job_keeps_telling_the_time_left() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src.mp4");
    film("testsrc2=s=960x540:r=30:d=4,noise=all_seed=2:alls=12:allf=t", &[], &src);
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_media-restore")).arg("restore").arg(d.path().join("out")).arg("--json-result")
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), json!({"file": src, "threads": 2}).to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(r["error"].is_null(), "{r}");
    let said: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stderr).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let early: Vec<_> = said.iter().filter(|s| s["done"] == 0 && s["made"].as_u64() < Some(120) && s["seconds_left"].is_number()).collect();
    println!("{} of {} lines came before the first piece was saved, for a job of {} s: {said:?}", early.len(), said.len(), r["seconds"]);
    assert!(!early.is_empty() && early.iter().all(|s| s["made"].as_u64() > Some(4) && s["of"] == 120), "{said:?}");
    assert!(said.windows(2).all(|w| w[0]["made"].as_u64() <= w[1]["made"].as_u64()), "{said:?}");
}

#[test]
fn problems_are_plain_sentences() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw("testsrc2=s=320x180:r=30:d=0.5,format=yuv420p", &p("ok.mkv"));
    draw("testsrc2=s=320x180:r=30:d=0.5,format=yuva420p", &p("clear.mkv"));
    draw("testsrc2=s=48x48:r=30:d=0.2,format=yuv420p", &p("tiny.mkv"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=50:d=0.5,interlace,format=yuv420p", "-c:v", "libx264", "-flags", "+ildct+ilme"], &p("fields.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1"], &p("tone.wav"));
    fs::write(p("text.mp4"), "not a video").unwrap();
    // Cut the file short, so its index promises frames that are gone.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=4", "-c:v", "libx264", "-preset", "ultrafast", "-movflags", "+faststart"], &p("whole.mp4"));
    let bytes = fs::read(p("whole.mp4")).unwrap();
    fs::write(p("broken.mp4"), &bytes[..bytes.len() / 2]).unwrap();
    let list = [
        (json!({"file": p("gone.mp4")}), "existing"), (json!({"file": "relative.mp4"}), "absolute"), (json!({"file": p("tone.wav")}), "no video"),
        (json!({"file": p("text.mp4")}), "Cannot read"), (json!({"file": p("clear.mkv")}), "transparency"), (json!({"file": p("tiny.mkv")}), "too small"),
        (json!({"file": p("fields.mp4")}), "interlaced"), (json!({"file": p("broken.mp4")}), "damaged"),
        (json!({"file": p("ok.mkv"), "denoise": 3}), "between"), (json!({"file": p("ok.mkv"), "denoise": "lots"}), "between"), (json!({"file": p("ok.mkv"), "denoize": 1}), "Unknown setting"),
        (json!({"file": p("ok.mkv"), "codec": "divx"}), "codec"), (json!({"file": p("ok.mkv"), "preview": {"at": 99}}), "past the end"), (json!({"file": p("ok.mkv"), "preview": {}}), "moment"),
    ];
    for (i, (config, word)) in list.iter().enumerate() {
        let r = job("restore", &p(&format!("j{i}")), config.clone());
        println!("{}", r["error"]);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(word)), "{config}: {r}");
        assert!(!p(&format!("j{i}")).join("restored.mp4").exists());
    }
    for bad in [json!({"fps": 1000}), json!({"fps": "fast"}), json!({"slow": 2}), json!({"method": "ai"}), json!({"held": 1})] {
        let mut c = bad.clone();
        c["file"] = json!(p("ok.mkv"));
        assert!(job("interpolate", &p(&format!("i{}", bad.to_string().len())), c)["error"].is_string(), "{bad}");
    }
}

#[test]
fn scores_agree_with_other_meters_and_only_real_wins_are_recommended() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw(&glide(320, 180, "30", 0.4, "300+n*9", "200"), &p("clean.mkv"));
    filter(&p("clean.mkv"), "noise=all_seed=4:alls=16:allf=t", &p("noisy.mkv"));
    filter(&p("noisy.mkv"), "hqdn3d=6", &p("simple.mkv"));
    filter(&p("clean.mkv"), "noise=all_seed=4:alls=5:allf=t", &p("good.mkv"));
    let versions = json!([{"name": "as is", "file": p("noisy.mkv"), "baseline": true}, {"name": "simple", "file": p("simple.mkv"), "baseline": true}, {"name": "good", "file": p("good.mkv")}, {"name": "same", "file": p("clean.mkv")}]);
    let r = job("compare", &p("a"), json!({"reference": p("clean.mkv"), "versions": versions}));
    for (i, name) in ["noisy.mkv", "simple.mkv", "good.mkv"].iter().enumerate() {
        let v = &r["versions"][i];
        let ((psnr, ssim), shake) = (meter(&p("clean.mkv"), &p(name), ""), shimmer(&p("clean.mkv"), &p(name)));
        println!("{name}: {v} against {psnr:.3} {ssim:.5} {shake:.3}");
        assert!((v["psnr"].as_f64().unwrap() - psnr).abs() < 0.02 && (v["ssim"].as_f64().unwrap() - ssim).abs() < 0.004 && (v["flicker"].as_f64().unwrap() - shake).abs() < 0.01);
    }
    assert!(r["versions"][3]["identical"] == true && r["versions"][3]["psnr"].is_null() && r["recommended"] == "same", "{r}");
    let r = job("compare", &p("b"), json!({"reference": p("clean.mkv"), "versions": [{"name": "good", "file": p("good.mkv"), "baseline": true}, {"name": "noisy", "file": p("noisy.mkv")}]}));
    assert!(r["recommended"].is_null() && r["reason"].as_str().unwrap().contains("none"), "{r}");
}

#[test]
fn compare_sees_lost_color() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    draw("testsrc2=s=160x96:r=30:d=0.3,format=yuv420p", &p("clean.mkv"));
    filter(&p("clean.mkv"), "hue=s=0", &p("gray.mkv"));
    filter(&p("clean.mkv"), "noise=alls=3:allf=t", &p("simple.mkv"));
    let r = job("compare", &p("a"), json!({"reference": p("clean.mkv"), "versions": [{"name": "gray", "file": p("gray.mkv")}, {"name": "simple", "file": p("simple.mkv"), "baseline": true}]}));
    assert!(r["versions"][0]["identical"] == false && r["recommended"].is_null(), "{r}");
}

#[test]
fn misspelled_settings_are_errors_everywhere() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("a.mkv");
    draw("testsrc2=s=160x96:r=30:d=0.2,format=yuv420p", &src);
    let version = |v: serde_json::Value| json!({"reference": src, "versions": [v]});
    let list = [
        ("restore", json!({"file": src, "preview": {"at": 0, "secnds": 0.1}}), "secnds"), ("restore", json!({"file": src, "preview": 3}), "preview"),
        ("compare", json!({"reference": src, "versions": [{"file": src}], "typo": 1}), "typo"), ("compare", version(json!({"file": src, "basline": true})), "basline"),
        ("compare", version(json!({"file": src, "baseline": "yes"})), "baseline"), ("compare", version(json!({"file": src, "name": 4})), "name"),
        ("compare", version(json!("a.mkv")), "object"),
    ];
    for (i, (preset, config, word)) in list.into_iter().enumerate() {
        let r = job(preset, &d.path().join(i.to_string()), config.clone());
        assert!(r["error"].as_str().is_some_and(|e| e.contains(word)), "{config}: {r}");
    }
    assert!(job("compare", &d.path().join("ok"), version(json!({"file": src, "baseline": true})))["error"].is_null());
}
