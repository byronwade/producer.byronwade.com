//! Files as cameras, phones, capture cards and old software really write them.
mod common;
use common::*;
use serde_json::json;
use std::{fs, path::Path, time::Instant};

/// OBS and capture cards write .ts files, usually with a key frame every two seconds.
#[test]
fn a_transport_stream_can_be_previewed_anywhere() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("obs.ts");
    film("testsrc2=s=160x96:r=30:d=12", &["-g", "60"], &src);
    for (i, at) in [1., 3.9, 5.9, 9.3].iter().enumerate() {
        let r = job("restore", &d.path().join(i.to_string()), json!({"file": src, "preview": {"at": at, "seconds": 0}}));
        assert!(r["error"].is_null(), "preview at {at}: {r}");
        assert!(r["full_job_seconds"].is_null() && r["notes"].to_string().contains("too short to say"), "{r}");
    }
}

/// Old camera and DivX files are the usual reason to restore or enlarge.
#[test]
fn an_avi_with_b_frames_can_be_read() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("old.avi");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=160x96:r=30:d=1", "-c:v", "mpeg4", "-bf", "2"], &src);
    let r = job("restore", &d.path().join("a"), json!({"file": src}));
    assert!(r["error"].is_null(), "{r}");
}

#[test]
fn mirrored_phone_video_stays_mirrored() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    small(&p("src.mp4"));
    ffmpeg(&["-display_rotation:v:0", "0", "-display_hflip:v:0", "-i", p("src.mp4").to_str().unwrap(), "-c", "copy"], &p("selfie.mp4"));
    let r = job("restore", &p("a"), json!({"file": p("selfie.mp4")}));
    if let Some(out) = r["output"].as_str() {
        let far = apart(&seen(&p("selfie.mp4")), &seen(out.as_ref()));
        assert!(far < 3., "the shown picture differs by {far:.1} of 255");
    }
}

#[test]
fn a_preview_of_a_turned_video_is_upright() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    small(&p("src.mp4"));
    ffmpeg(&["-display_rotation:v:0", "90", "-i", p("src.mp4").to_str().unwrap(), "-c", "copy"], &p("phone.mp4"));
    let r = job("restore", &p("a"), look(&p("phone.mp4")));
    for side in ["before", "after"] {
        assert_eq!(probe(r["preview"][side].as_str().unwrap().as_ref(), "stream=width,height"), "96,160", "{side}");
    }
    let turn = probe(r["preview"]["clip"].as_str().unwrap().as_ref(), "stream_side_data=rotation");
    assert!(turn.contains("90"), "clip rotation: {turn:?}");
}

/// VP9 overlays keep their transparency in a second layer that the pixel format does not show.
#[test]
fn transparent_webm_is_refused_like_other_transparent_video() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("overlay.webm");
    ffmpeg(&["-f", "lavfi", "-i", "color=red@0.3:s=160x96:r=30:d=0.3,format=yuva420p", "-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p"], &src);
    let r = job("restore", &d.path().join("a"), json!({"file": src}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("transparency")), "{r}");
}

#[test]
fn dropped_subtitles_are_mentioned() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    small(&p("src.mp4"));
    fs::write(p("s.srt"), "1\n00:00:00,000 --> 00:00:01,000\nHello\n").unwrap();
    ffmpeg(&["-i", p("src.mp4").to_str().unwrap(), "-i", p("s.srt").to_str().unwrap(), "-c:v", "copy", "-c:s", "mov_text"], &p("sub.mp4"));
    let (out, r) = made("restore", &p("a"), json!({"file": p("sub.mp4")}));
    let kept = probe(&out, "stream=codec_type").contains("subtitle");
    assert!(kept || r["notes"].to_string().to_lowercase().contains("subtitle"), "subtitles are gone and notes are {}", r["notes"]);
}

/// Exact frames, not just any frames, wherever a preview starts.
#[test]
fn files_without_an_index_give_the_right_frames() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let graph = "testsrc2=s=160x96:r=30:d=14,format=yuv420p";
    film(graph, &["-g", "300", "-bf", "3"], &p("a.ts"));
    ffmpeg(&["-f", "lavfi", "-i", graph, "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=250:open-gop=1"], &p("b.ts"));
    ffmpeg(&["-f", "lavfi", "-i", graph, "-c:v", "mpeg2video", "-q:v", "3", "-g", "100", "-bf", "2"], &p("c.mpg"));
    ffmpeg(&["-f", "lavfi", "-i", graph, "-c:v", "mpeg4", "-bf", "2", "-g", "250"], &p("d.avi"));
    for name in ["a.ts", "b.ts", "c.mpg", "d.avi"] {
        let all = gray(&p(name));
        assert!(all.len() >= 419, "{name}: {}", all.len());
        for at in [0.5, 7.9, 12.5] {
            let r = job("restore", &p(&format!("{name}{at}")), json!({"file": p(name), "denoise": 0, "codec": "lossless", "preview": {"at": at, "seconds": 0.1}}));
            assert!(r["error"].is_null(), "{name} at {at}: {r}");
            let clip = gray(r["preview"]["clip"].as_str().unwrap().as_ref());
            let first = (at * 30f64).round() as usize;
            assert!(clip[..] == all[first..first + 3], "{name} at {at} shows other frames");
        }
    }
}

/// All eight ways to hold and mirror a camera, checked on the pictures a player shows.
#[test]
fn every_turn_and_mirror_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    small(&p("src.mp4"));
    let png = |f: &str| sums(Path::new(f), &["-frames:v", "1", "-pix_fmt", "gray"]).len();
    for turn in [0, 90, 180, 270] {
        for mirror in [false, true] {
            let name = format!("{turn}{mirror}");
            let (src, angle) = (p(&format!("{name}.mp4")), turn.to_string());
            let mut args = vec!["-display_rotation:v:0", &angle];
            if mirror {
                args.push("-display_hflip:v:0");
            }
            ffmpeg(&[&args[..], &["-i", p("src.mp4").to_str().unwrap(), "-c", "copy"]].concat(), &src);
            let (shown, size) = (seen(&src), if turn % 180 == 90 { "96,160" } else { "160,96" });
            let (out, _) = made("restore", &p(&name), json!({"file": src, "denoise": 0}));
            assert!(apart(&shown, &seen(&out)) < 3., "{name}: full job");
            let r = job("restore", &p(&format!("{name}-look")), json!({"file": src, "denoise": 0, "preview": {"at": 0, "seconds": 0.1}}));
            for part in ["clip", "before", "after"] {
                let file = r["preview"][part].as_str().unwrap_or_else(|| panic!("{r}"));
                assert!(apart(&shown, &seen(file.as_ref())) < 4., "{name}: {part} differs by {}", apart(&shown, &seen(file.as_ref())));
                assert!(part == "clip" || probe(file.as_ref(), "stream=width,height") == size && png(file) == 1, "{name}: {part}");
            }
        }
    }
}

/// Some tags cannot be stored by some codecs. That must come out before hours of work, not after.
#[test]
fn a_codec_that_cannot_keep_the_colors_is_refused_at_once() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    film("testsrc2=s=160x96:r=30:d=40,scale=out_range=full,setparams=range=pc,format=yuv420p", &[], &p("full.mp4"));
    let clock = Instant::now();
    let r = job("restore", &p("a"), json!({"file": p("full.mp4"), "codec": "prores"}));
    let quick = clock.elapsed();
    assert!(r["error"].as_str().is_some_and(|e| e.contains("color range")), "{r}");
    assert!(names(&p("a")).is_empty(), "{:?}", names(&p("a")));
    let r = job("restore", &p("b"), json!({"file": p("full.mp4"), "codec": "prores", "preview": {"at": 1}}));
    assert!(r["error"].as_str().is_some_and(|e| e.contains("color range")), "{r}");
    println!("refused after {quick:?}");
    small(&p("normal.mp4"));
    let (out, _) = made("restore", &p("c"), json!({"file": p("normal.mp4"), "codec": "prores"}));
    assert!(out.ends_with("restored.mov"));
}

#[test]
fn a_plain_file_has_no_notes() {
    let d = tempfile::tempdir().unwrap();
    small(&d.path().join("src.mp4"));
    let (_, r) = made("restore", &d.path().join("a"), json!({"file": d.path().join("src.mp4")}));
    assert_eq!(r["notes"], json!([]));
}
