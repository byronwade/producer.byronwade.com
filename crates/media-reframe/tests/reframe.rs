mod common;
use common::*;
use media_reframe::{camera, Rect};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, process::Command};

struct Camera {
    times: Vec<f64>,
    crops: Vec<Rect>,
    cuts: Vec<usize>,
}

fn camera_of(r: &Value) -> Camera {
    assert!(r["error"].is_null(), "{r}");
    let v = read(&r["camera"]);
    let list = v["frames"].as_array().unwrap();
    let n = |f: &Value, i: usize| f[i].as_f64().unwrap();
    Camera {
        times: list.iter().map(|f| n(f, 0)).collect(),
        crops: list.iter().map(|f| Rect { x: n(f, 1), y: n(f, 2), w: n(f, 3), h: n(f, 4) }).collect(),
        cuts: v["cuts"].as_array().unwrap().iter().map(|c| c.as_u64().unwrap() as usize).collect(),
    }
}

/// Mean and worst share of the true subject inside the crop.
fn visible(c: &Camera, truth: impl Fn(f64) -> Option<Rect>) -> (f64, f64) {
    let list: Vec<f64> = c.times.iter().zip(&c.crops).filter_map(|(t, crop)| {
        let r = truth(*t)?;
        Some(r.common(crop) / (r.w * r.h))
    }).collect();
    (list.iter().sum::<f64>() / list.len() as f64, list.iter().copied().fold(1., f64::min))
}

/// Speed and change of speed in frame widths, and how often the camera turns back.
fn motion(c: &Camera) -> (f64, f64, usize) {
    let mut edges = vec![0];
    edges.extend(&c.cuts);
    edges.push(c.times.len());
    let (mut fast, mut hard, mut turns) = (0f64, 0f64, 0);
    for e in edges.windows(2) {
        let x: Vec<f64> = c.crops[e[0]..e[1]].iter().map(|r| r.cx() / r.w).collect();
        // Positions are saved to a hundred thousandth, so difference over a few frames.
        let t: Vec<f64> = c.times[e[0]..e[1]].to_vec();
        let pick = |v: &[f64]| v.iter().step_by(3).copied().collect::<Vec<_>>();
        let m = camera::measure(&pick(&t), &pick(&x));
        (fast, hard) = (fast.max(m.0), hard.max(m.1));
        let mut way = 0.;
        for w in pick(&x).windows(2) {
            let d = w[1] - w[0];
            if d.abs() > 0.0005 {
                turns += (d * way < 0.) as usize;
                way = d.signum();
            }
        }
    }
    (fast, hard, turns)
}

/// One frame of a video as RGB at a small size, cut out of the source or whole.
fn picture(file: &Path, time: f64, filter: &str) -> Vec<u8> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-ss", &format!("{:.4}", (time - 0.01).max(0.)), "-i"]).arg(file)
        .args(["-frames:v", "1", "-vf", filter, "-pix_fmt", "rgb24", "-f", "rawvideo", "-"]).output().unwrap();
    assert!(out.status.success() && !out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn likeness(a: &[u8], b: &[u8]) -> f64 {
    let e = a.iter().zip(b).map(|(a, b)| (*a as f64 - *b as f64).powi(2)).sum::<f64>() / a.len() as f64;
    assert_eq!(a.len(), b.len());
    10. * (255. * 255. / e.max(1e-9)).log10()
}

/// Two shots. A person walks behind a pole in the first, and is elsewhere in the second.
fn walk(t: f64) -> Moment {
    if t < 5. {
        Moment::new(1, vec![Thing::new(Kind::Person(1), 110. + 85. * t, 190., 150.), Thing::new(Kind::Pole, 330., 180., 600.)])
    } else {
        Moment::new(2, vec![Thing::new(Kind::Person(1), 210. + 30. * (t - 5.) + 6. * (t * 9.).sin(), 190., 190.)])
    }
}

#[test]
fn follows_across_a_cut_and_a_pole_in_every_shape() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("walk.mp4");
    film(&src, 270, "1280x720", walk);
    let first = walk(0.).things[0];
    job("track", &d.path().join("track"), json!({"file": src, "box": boxed(first.rect())}));
    println!("{}", read(&json!(d.path().join("track/receipt.json")))["stretches"]);
    let truth = |t: f64| Some(walk(t).things[0].rect());
    for (aspect, w, h) in [("9:16", 1080usize, 1920usize), ("1:1", 1080, 1080), ("4:5", 1080, 1350), ("16:9", 1920, 1080)] {
        let name = aspect.replace(':', "x");
        let r = job("reframe", &d.path().join(&name), json!({"file": src, "track": d.path().join("track/receipt.json"), "aspect": aspect, "long_side": h.max(w) / 2}));
        let c = camera_of(&r);
        let (mean, worst) = visible(&c, truth);
        let (fast, hard, turns) = motion(&c);
        println!("{aspect}: subject visible {:.1}% (worst frame {:.1}%), reported {}, max speed {fast:.2}, max acceleration {hard:.2}, turns {turns}, still {}%", mean * 100., worst * 100., r["subject_visible"]["percent"], r["motion"]["still_percent"]);
        assert_eq!((c.cuts.clone(), c.times.len()), (vec![150], 270));
        assert!(mean > 0.99 && worst > 0.9 && fast <= 1.51 && hard <= 3.1 && turns <= 1);
        if aspect != "16:9" {
            // At the cut the camera jumps straight to its new place instead of panning there.
            assert!((c.crops[150].cx() - c.crops[149].cx()).abs() > 0.1);
        }
        // What was drawn is what the camera path says.
        let out = r["output"].as_str().unwrap().to_string();
        for i in [0, 60, 149, 150, 200, 269] {
            let k = c.crops[i];
            let want = picture(&src, c.times[i], &format!("crop={:.0}:{:.0}:{:.0}:{:.0}:exact=1,scale=90:90:flags=area", k.w * 1280., k.h * 720., k.x * 1280., k.y * 720.));
            let got = picture(Path::new(&out), c.times[i], "scale=90:90:flags=area");
            let db = likeness(&want, &got);
            assert!(db > 28., "{aspect} frame {i}: {db:.1} dB");
        }
        let size = picture(Path::new(&out), 1., "null").len();
        // Video needs even sizes, so 675 becomes 676.
        assert_eq!(size, w / 2 * (h.div_ceil(4) * 2) * 3);
    }
}

/// The picture is an even ramp, so its mean brightness gives the crop's true position to a
/// small part of a pixel. A crop that lands only on whole pixels would show as steps.
#[test]
fn slow_pans_move_between_pixels() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("ramp.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "nullsrc=s=1280x720:r=30:d=8,format=yuv420p,geq=lum='20+X*210/1280':cb=128:cr=128", "-c:v", "ffv1"], &src);
    let r = job("reframe", &d.path().join("a"), json!({"file": src, "aspect": "9:16", "quality": 1, "long_side": 960, "keyframes": [{"time": 1, "x": 0.40}, {"time": 7, "x": 0.46}]}));
    let c = camera_of(&r);
    let centers = |file: &str, size: usize| -> Vec<f64> {
        let out = Command::new("ffmpeg").args(["-v", "error", "-i", file, "-vf", "extractplanes=y", "-pix_fmt", "gray", "-f", "rawvideo", "-"]).output().unwrap().stdout;
        out.chunks_exact(size).map(|f| f.iter().map(|v| *v as f64).sum::<f64>() / size as f64 * 1280. / 210.).collect()
    };
    // The whole source is centered on pixel 640, which fixes the scale's zero.
    let zero = centers(src.to_str().unwrap(), 1280 * 720)[0] - 640.;
    let seen: Vec<f64> = centers(r["output"].as_str().unwrap(), 540 * 960).iter().map(|v| v - zero).collect();
    assert_eq!(seen.len(), 240);
    let off: Vec<f64> = seen.iter().zip(&c.crops).map(|(s, k)| s - k.cx() * 1280.).collect();
    let mean = off.iter().sum::<f64>() / off.len() as f64;
    let worst = off.iter().map(|o| (o - mean).abs()).fold(0., f64::max);
    let step = (61..180).map(|i| (c.crops[i].cx() - c.crops[i - 1].cx()) * 1280.).fold(0., f64::max);
    println!("pan of {step:.3} source pixels a frame: bias {mean:.3}, worst error {worst:.3} pixels");
    assert!(step < 0.7 && worst < 0.2 && mean.abs() < 0.1, "{worst} {mean}");
}

#[test]
fn keeps_a_second_subject_and_captions() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("two.mp4");
    // They stand close, then the second walks off to the far side.
    let at = |t: f64| [Thing::new(Kind::Person(1), 260. + 25. * (t * 1.5).sin(), 190., 170.), Thing::new(Kind::Person(4), if t < 4. { 350. } else { (350. + 60. * (t - 4.)).min(560.) }, 180., 160.)];
    film(&src, 270, "1280x720", |t| Moment::new(3, at(t).to_vec()));
    for (name, i) in [("a", 0), ("b", 1)] {
        job("track", &d.path().join(name), json!({"file": src, "box": boxed(at(0.)[i].rect())}));
    }
    let run = |name: &str, more: Value| {
        let mut c = json!({"file": src, "track": d.path().join("a/receipt.json"), "aspect": "1:1", "render": false});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        job("reframe", &d.path().join(name), c)
    };
    let share = |r: &Value, i: usize, to: f64| visible(&camera_of(r), |t| (t < to).then(|| at(t)[i].rect()));
    let alone = run("alone", json!({"aspect": "9:16"}));
    let both = run("both", json!({"aspect": "9:16", "keep": [{"track": d.path().join("b/receipt.json"), "name": "Guest"}]}));
    println!("second subject while close, 9:16: {:.3?} alone, {:.3?} when kept. Whole clip: {:.3?}. Main: {:.3?}. {}", share(&alone, 1, 3.8), share(&both, 1, 3.8), share(&both, 1, 99.), share(&both, 0, 99.), both["advice"]);
    assert!(share(&both, 1, 3.8).1 > 0.97 && share(&both, 0, 99.).1 > 0.97 && share(&alone, 1, 3.8).0 < 0.9);
    // Later they cannot both fit. The main subject wins, and the result says so.
    assert!(both["advice"][0].as_str().unwrap().contains("Guest does not fit") && both["keep"][0]["visible"]["percent"].as_f64().unwrap() < 95.);
    // Words already in the picture, to the right of the subject, for part of the time.
    let words = Rect { x: 0.42, y: 0.8, w: 0.42, h: 0.12 };
    let mut k = boxed(words);
    k.as_object_mut().unwrap().extend(json!({"start": 3, "end": 6, "name": "Caption"}).as_object().unwrap().clone());
    let r = run("words", json!({"keep": [k]}));
    let seen = visible(&camera_of(&r), |t| (3. ..=6.).contains(&t).then_some(words));
    println!("caption area: {seen:.3?}, subject {:.3?}", share(&r, 0, 99.));
    assert!(seen.1 > 0.97 && share(&r, 0, 99.).1 > 0.97);
    // Room for captions in the finished frame needs a zoom to move up and down.
    let covered = |r: &Value| r["clear_area_covered_percent"].as_f64().unwrap();
    let (plain, close) = (run("clear", json!({"clear": {"bottom": 0.3}})), run("close", json!({"clear": {"bottom": 0.3}, "zoom": 1.35})));
    println!("clear area covered: {}% at zoom 1, {}% at zoom 1.35; {}", covered(&plain), covered(&close), plain["advice"]);
    assert!(covered(&close) < 2. && covered(&plain) > 5. && !plain["advice"].as_array().unwrap().is_empty());
}

#[test]
fn hand_keyframes_are_exact_and_kept_in_every_shape() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("walk.mp4");
    film(&src, 270, "640x360", walk);
    job("track", &d.path().join("track"), json!({"file": src, "box": boxed(walk(0.).things[0].rect())}));
    let run = |name: &str, more: Value| {
        let mut c = json!({"file": src, "track": d.path().join("track/receipt.json"), "render": false});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        job("reframe", &d.path().join(name), c)
    };
    let a = run("a", json!({"keyframes": [{"time": 2.5, "until": 3.2, "x": 0.35}, {"time": 7, "x": 0.4, "zoom": 1.5}]}));
    let mut before = "a".to_string();
    for (n, aspect) in ["9:16", "1:1", "4:5"].iter().enumerate() {
        let name = format!("p{n}");
        let r = run(&name, json!({"aspect": aspect, "previous": d.path().join(before).join("receipt.json")}));
        before = name;
        assert_eq!(r["keyframes"], a["keyframes"]);
        let c = camera_of(&r);
        let at = |t: f64| c.crops[c.times.iter().position(|x| (x - t).abs() < 0.02).unwrap()];
        let held = [2.5, 2.8, 3.2].map(|t| (at(t).cx() - 0.35).abs()).into_iter().fold(0., f64::max);
        let point = (at(7.).cx() - 0.4).abs();
        let (fast, hard, _) = motion(&Camera { cuts: vec![], times: c.times[..150].to_vec(), crops: c.crops[..150].to_vec() });
        println!("{aspect}: hold off by {held:.5}, point off by {point:.5}, speed {fast:.2}, acceleration {hard:.2}, zoomed width {:.3} of {:.3}", at(7.).w, at(4.).w);
        assert!(held < 0.0005 && point < 0.0005 && fast < 1.51 && hard < 3.1);
        assert!((at(4.9).w / at(7.).w - 1.5).abs() < 0.001 && r["shots"][0]["limits_exceeded_for_keyframes"].is_null());
    }
    // The sparse path gives the full one back, so it can be loaded into an editor.
    let (keys, c) = (a["path"].as_array().unwrap(), camera_of(&a));
    println!("{} path keyframes for {} frames", keys.len(), c.times.len());
    for (t, crop) in c.times.iter().zip(&c.crops) {
        let i = keys.iter().rposition(|k| k["time"].as_f64().unwrap() <= t + 0.001).unwrap();
        let get = |i: usize| (keys[i]["time"].as_f64().unwrap(), keys[i]["x"].as_f64().unwrap());
        let ((t0, x0), (t1, x1)) = (get(i), get((i + 1).min(keys.len() - 1)));
        let x = if t1 > t0 { x0 + (x1 - x0) * (t - t0) / (t1 - t0) } else { x0 };
        assert!((x - crop.cx()).abs() < 0.003, "{t}: {x} {}", crop.cx());
    }
    let undone = run("u", json!({"previous": d.path().join("a/receipt.json"), "remove": [2.5, 7]}));
    assert_eq!(read(&undone["camera"])["frames"], read(&run("plain", json!({}))["camera"])["frames"]);
    // Two places too far apart for the limits: the person wins, and the result says so.
    let hard = run("hard", json!({"keyframes": [{"time": 1, "x": 0.2}, {"time": 1.3, "x": 0.8}]}));
    let c = camera_of(&hard);
    println!("{:?} {:?} {}", c.crops[30], c.crops[39], hard["shots"]);
    assert!((c.crops[30].cx() - 0.2).abs() < 0.001 && (c.crops[39].cx() - 0.8).abs() < 0.001 && hard["shots"][0]["limits_exceeded_for_keyframes"] == true);
}

/// Without a subject the camera follows movement, says so, and rests on an even picture.
#[test]
fn follows_movement_when_nothing_was_chosen() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("ball.mp4");
    let at = |t: f64| Thing::new(Kind::Ball, 320. + 230. * (t * 0.8).sin(), 200. + 20. * (t * 2.).cos(), 70.);
    film(&src, 300, "1280x720", |t| Moment::new(4, vec![at(t)]));
    let r = job("reframe", &d.path().join("a"), json!({"file": src, "render": false}));
    let c = camera_of(&r);
    let (mean, worst) = visible(&c, |t| Some(at(t).rect()));
    let (fast, hard, turns) = motion(&c);
    println!("no subject: ball visible {:.1}% (worst {:.1}%), speed {fast:.2}, acceleration {hard:.2}, turns {turns}, {} | {}", mean * 100., worst * 100., r["shots"], r["note"]);
    assert!(mean > 0.9 && fast < 1.51 && hard < 3.1);
    assert!(r["followed"] == "movement and detail" && r["note"].as_str().unwrap().contains("does not recognize people") && r["subject_visible"].is_null());
    let plain = d.path().join("plain.mp4");
    film(&plain, 90, "1280x720", |_| Moment::new(4, vec![]));
    let still = job("reframe", &d.path().join("b"), json!({"file": plain, "render": false}));
    assert_eq!(still["motion"]["max_speed"], 0.0, "{still}");
    assert!(still["shots"][0]["certainty"].as_f64().unwrap() < 0.2);
}

/// Frames of uneven length, sound, and a range: the picture must stay with the sound.
#[test]
fn keeps_time_with_uneven_frames_sound_and_a_range() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("uneven.mkv");
    // White from 4 seconds, with a tone from the same moment. Every third frame is missing at first.
    ffmpeg(&["-f", "lavfi", "-i", "color=c=0x303030:s=1280x720:r=30:d=8,drawbox=c=white:t=fill:enable='gte(t,4)',select='gt(t,3)+mod(n,3)'",
        "-f", "lavfi", "-i", "sine=f=440:d=8,volume='gte(t,4)':eval=frame", "-fps_mode", "passthrough", "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"], &src);
    for (name, more, flash, length) in [("whole", json!({}), 4., 8.), ("part", json!({"start": 2.5, "end": 6.5}), 1.5, 4.), ("fit", json!({"start": 2.5, "end": 6.5, "mode": "fit"}), 1.5, 4.)] {
        let mut c = json!({"file": src, "aspect": "4:5", "long_side": 480});
        c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let r = job("reframe", &d.path().join(name), c);
        let out = r["output"].as_str().unwrap_or_else(|| panic!("{r}"));
        let log = |args: &[&str]| { let o = Command::new("ffmpeg").args(["-hide_banner", "-i", out]).args(args).args(["-f", "null", "-"]).output().unwrap(); String::from_utf8_lossy(&o.stderr).into_owned() };
        let after = |text: &str, key: &str| text.split(key).nth(1).and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok());
        let picture = after(&log(&["-vf", "crop=100:100,blackdetect=d=0.1:pix_th=0.5"]), "black_end:").unwrap();
        let sound = after(&log(&["-af", "silencedetect=n=-40dB:d=0.3"]), "silence_end: ").unwrap();
        let end = after(&String::from_utf8(Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", out]).output().unwrap().stdout).unwrap(), "duration=").unwrap();
        println!("{name}: picture changes at {picture}, sound at {sound}, wanted {flash}; length {end}");
        assert!((picture - flash).abs() < 0.035 && (sound - flash).abs() < 0.05 && (end - length).abs() < 0.08);
    }
}

#[test]
fn fit_shows_everything_and_errors_are_plain() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("bars.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "smptehdbars=s=1280x720:r=30:d=1", "-pix_fmt", "yuv420p"], &src);
    let r = job("reframe", &d.path().join("a"), json!({"file": src, "mode": "fit", "background": "#000000", "long_side": 1280, "keyframes": [{"time": 0.5, "x": 0.4}]}));
    let out = Path::new(r["output"].as_str().unwrap_or_else(|| panic!("{r}")));
    // 720 wide leaves a picture 404 or 406 high in the middle of 1280.
    let whole = likeness(&picture(out, 0.5, "crop=720:400:0:440,scale=180:100:flags=area"), &picture(&src, 0.5, "scale=720:405,crop=720:400,scale=180:100:flags=area"));
    let top = picture(out, 0.5, "crop=720:400:0:20,scale=20:20");
    println!("fit: {whole:.1} dB against the whole source; {}", r["advice"]);
    assert!(whole > 25. && top.iter().all(|v| *v < 6) && r["advice"][0].as_str().unwrap().contains("not used"));
    let blur = job("reframe", &d.path().join("b"), json!({"file": src, "mode": "fit", "long_side": 640}));
    let top = picture(Path::new(blur["output"].as_str().unwrap()), 0.5, "crop=360:200:0:10,scale=20:20");
    assert!(top.iter().any(|v| *v > 40));
    // Tall phone video to a wide frame, stored sideways with a rotation mark.
    let tall = d.path().join("tall.mp4");
    let flat = d.path().join("flat.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=1", "-pix_fmt", "yuv420p"], &flat);
    ffmpeg(&["-display_rotation", "90", "-i", flat.to_str().unwrap(), "-c", "copy"], &tall);
    let r = job("reframe", &d.path().join("c"), json!({"file": tall, "aspect": "16:9", "long_side": 640}));
    let k = camera_of(&r).crops[10];
    assert!((k.w - 1.).abs() < 1e-6 && (k.h - 0.31641).abs() < 0.0001, "{k:?}");
    let hdr = d.path().join("hdr.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=0.5", "-vf", "setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc", "-c:v", "libx264", "-pix_fmt", "yuv420p10le"], &hdr);
    for (n, (config, words)) in [
        (json!({"file": src, "aspect": "2:1"}), "aspect must be one of"),
        (json!({"file": hdr}), "HDR"),
        (json!({"file": src, "keyframes": [{"time": 9, "x": 0.5}]}), "outside this part"),
        (json!({"file": src, "keyframes": [{"time": 0.5}]}), "needs x, y or zoom"),
        (json!({"file": src, "max_speed": "fast"}), "max_speed must be"),
        (json!({"file": src, "background": "red;movie"}), "background must be"),
        (json!({"file": src, "track": src}), "cannot be read"),
        (json!({"file": src, "previous": d.path().join("c/receipt.json")}), "different file"),
        (json!({"file": src, "render": "yes"}), "render must be"),
        (json!({"file": src, "clear": 0.3}), "clear needs"),
        (json!({"file": src, "clear": "x"}), "clear needs"),
        (json!({"file": src, "clear": {"top": "x"}}), "top must be"),
        (json!({"file": src, "keep": [{"name": 5, "x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}]}), "must be text"),
    ].into_iter().enumerate() {
        let r = job("reframe", &d.path().join(format!("e{n}")), config);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(words)), "{words}: {r}");
    }
}

/// Two shots with a cut at 2 seconds.
fn two_shots(dir: &Path) -> PathBuf {
    let f = dir.join("cut.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=c=0x305070:s=640x360:r=30:d=2", "-f", "lavfi", "-i", "color=c=0xc0a040:s=640x360:r=30:d=2", "-filter_complex", "[0][1]concat,format=yuv420p"], &f);
    f
}

/// Center and width of the crop nearest a time.
fn crop(r: &Value, time: f64) -> (f64, f64) {
    let c = camera_of(r);
    let k = c.crops[c.times.iter().position(|t| (t - time).abs() < 0.018).unwrap()];
    (k.cx(), k.w)
}

/// Nothing already in the job folder may be deleted or replaced, least of all the source.
#[test]
fn files_already_in_the_job_folder_are_kept() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    for (n, name) in ["reframed-9x16.mp4", "camera.json"].iter().enumerate() {
        for mode in ["fill", "fit"] {
            for locked in [false, true] {
                let out = d.path().join(format!("{n}-{mode}-{locked}"));
                let file = out.join(name);
                std::fs::create_dir_all(&out).unwrap();
                std::fs::write(&file, "mine").unwrap();
                let lock = |on: bool| { let mut p = std::fs::metadata(&file).unwrap().permissions(); p.set_readonly(on); std::fs::set_permissions(&file, p).unwrap() };
                lock(locked);
                let r = job("reframe", &out, json!({"file": src, "mode": mode, "long_side": 320}));
                assert!(r["error"].as_str().is_some_and(|e| e.contains(&format!("already holds {name}"))), "{r}");
                assert_eq!(std::fs::read(&file).unwrap(), b"mine", "{name} {mode} {locked}");
                assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
                lock(false);
            }
        }
    }
    // The source itself, under the name this job would use.
    let own = d.path().join("reframed-9x16.mp4");
    std::fs::rename(&src, &own).unwrap();
    let before = std::fs::read(&own).unwrap();
    let r = job("reframe", d.path(), json!({"file": own, "long_side": 320}));
    assert!(!r["error"].is_null() && std::fs::read(&own).unwrap() == before, "{r}");
    // In a new folder it works, and leaves only its own three files.
    let r = job("reframe", &d.path().join("new"), json!({"file": own, "long_side": 320}));
    assert!(r["error"].is_null(), "{r}");
    let mut names: Vec<_> = std::fs::read_dir(d.path().join("new")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["camera.json", "receipt.json", "reframed-9x16.mp4"]);
}

/// Zoom in and back out again. Before the first zoom the picture should be at zoom 1.
#[test]
fn a_later_zoom_keyframe_leaves_earlier_ones_alone() {
    let d = tempfile::tempdir().unwrap();
    let src = plain(d.path());
    let run = |name: &str, keys: Value| job("reframe", &d.path().join(name), json!({"file": src, "aspect": "1:1", "render": false, "keyframes": keys}));
    let zoom = |r: &Value, t: f64| 0.5625 / crop(r, t).1;
    let check = |name: &str, keys: Value, times: &[f64], want: &[f64]| {
        let r = run(name, keys);
        let seen: Vec<f64> = times.iter().map(|t| zoom(&r, *t)).collect();
        assert!(seen.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{name}: zoom at {times:?}: {seen:.2?}, wanted {want:?}");
    };
    check("one", json!([{"time": 2, "zoom": 2}]), &[0., 1., 2., 3.9], &[1., 1., 2., 2.]);
    check("two", json!([{"time": 0.5, "zoom": 1}, {"time": 2, "zoom": 2}, {"time": 3.5, "zoom": 1}]), &[0., 0.5, 2., 2.5, 3.5], &[1., 1., 2., 2., 1.]);
    // Closer together than a second, each is still exact.
    check("near", json!([{"time": 1, "zoom": 1.5}, {"time": 1.2, "zoom": 3}, {"time": 1.4, "zoom": 1}]), &[0., 1., 1.2, 1.4], &[1., 1.5, 3., 1.]);
    // A hold lasts to its end, even when the next change follows soon after.
    check("held", json!([{"time": 1, "until": 3, "zoom": 2}, {"time": 3.4, "zoom": 1}]), &[1., 2., 2.9, 3., 3.4], &[2., 2., 2., 2., 1.]);
}

#[test]
fn a_held_keyframe_holds_across_a_cut() {
    let d = tempfile::tempdir().unwrap();
    let src = two_shots(d.path());
    let run = |name: &str, until: f64| job("reframe", &d.path().join(name), json!({"file": src, "render": false, "keyframes": [{"time": 1, "until": until, "x": 0.3}]}));
    let r = run("a", 3.);
    assert_eq!(r["shots"].as_array().unwrap().len(), 2);
    for t in [1., 1.5, 1.95, 2., 2.5, 3.] {
        assert!((crop(&r, t).0 - 0.3).abs() < 0.001, "held at 0.3 until 3 s, but at {t} s the camera is at {}", crop(&r, t).0);
    }
    // A hold that ends at the cut has no say in the next shot.
    let r = run("b", 2.);
    assert!((crop(&r, 1.95).0 - 0.3).abs() < 0.001 && (crop(&r, 2.).0 - 0.5).abs() < 0.001, "{:?}", crop(&r, 2.));
}

/// An area exists in one shot, so the other shot should look the same with or without it.
#[test]
fn a_protected_area_does_not_move_the_shot_beside_it() {
    let d = tempfile::tempdir().unwrap();
    let src = two_shots(d.path());
    let run = |name: &str, keep: Value| job("reframe", &d.path().join(name), json!({"file": src, "render": false, "keep": keep}));
    let without = run("a", json!([]));
    let area = |more: Value| { let mut k = json!({"x": 0.8, "y": 0.2, "width": 0.15, "height": 0.2}); k.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); json!([k]) };
    for (name, more, other, own) in [("b", json!({"start": 2}), [0.5, 1., 1.95], 2.), ("c", json!({"end": 2}), [2., 2.5, 3.5], 1.95)] {
        let with = run(name, area(more));
        assert_eq!(with["shots"].as_array().unwrap().len(), 2);
        for t in other {
            assert!((crop(&without, t).0 - crop(&with, t).0).abs() < 1e-4, "{name} at {t}: {:?} without, {:?} with", crop(&without, t), crop(&with, t));
        }
        // Where it does exist, it is in the frame from its first moment to its last.
        assert!(crop(&with, own).0 > 0.78 && with["keep"][0]["visible"]["worst_percent"] == 100.0, "{}", with["keep"]);
    }
}

/// Damage is said, whatever the kind of file and the damage. Whole files are not called damaged,
/// also when reading starts midway.
#[test]
fn a_damaged_file_is_not_reported_as_clean() {
    let d = tempfile::tempdir().unwrap();
    for (n, src) in kinds(d.path()).into_iter().enumerate() {
        let run = |name: &str, file: &Path, more: Value| {
            let mut c = json!({"file": file, "render": false});
            c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            job("reframe", &d.path().join(format!("{n}-{name}")), c)
        };
        for (name, more) in [("whole", json!({})), ("part", json!({"start": 1.4, "end": 3.2}))] {
            let r = run(name, &src, more);
            assert!(r["damaged"] == false && !r["advice"].to_string().contains("damaged"), "{src:?}: {r}");
        }
        let data = std::fs::read(&src).unwrap();
        let kind = src.extension().unwrap().to_str().unwrap();
        let mut blank = data.clone();
        blank[data.len() / 3..data.len() / 2].fill(0);
        for (name, bytes) in [("blank", &blank[..]), ("short", &data[..data.len() / 2])] {
            let bad = d.path().join(format!("{name}.{kind}"));
            std::fs::write(&bad, bytes).unwrap();
            let r = run(name, &bad, json!({}));
            println!("{kind} {name}: {} frames, damaged {}, error {}", r["frames"], r["damaged"], r["error"]);
            let said = r["damaged"] == true && r["advice"][0].as_str().unwrap().contains("damaged or missing");
            assert!(said || !r["error"].is_null(), "{kind} {name}: {r}");
        }
    }
    // The track says it too, and hands it on to the camera and the finished video.
    let src = d.path().join("blank.mkv");
    let t = job("track", &d.path().join("t"), json!({"file": src, "box": {"x": 0.3, "y": 0.3, "width": 0.2, "height": 0.3}}));
    assert!(t["damaged"] == true && t["note"].as_str().unwrap().contains("damaged"), "{t}");
    let r = job("reframe", &d.path().join("r"), json!({"file": src, "track": t["track"], "long_side": 320}));
    assert!(r["damaged"] == true && r["advice"][0].as_str().unwrap().contains("damaged") && !r["output"].is_null(), "{r}");
}

/// A transport stream states no length, and one that stops halfway plays like a shorter, whole one.
#[test]
fn a_short_transport_stream_is_called_damaged() {
    let d = tempfile::tempdir().unwrap();
    let src = kinds(d.path()).into_iter().find(|f| f.extension().unwrap() == "ts").unwrap();
    let data = std::fs::read(&src).unwrap();
    let packets = data.len() / 188;
    for (n, size) in [data.len() / 2, packets / 2 * 188, packets * 2 / 5 * 188, packets * 7 / 9 * 188, (packets - 1) * 188].into_iter().enumerate() {
        let bad = d.path().join(format!("{n}.ts"));
        std::fs::write(&bad, &data[..size]).unwrap();
        let run = |name: &str, more: Value| {
            let mut c = json!({"file": bad, "render": false});
            c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            job("reframe", &d.path().join(format!("{n}-{name}")), c)
        };
        let r = run("all", json!({}));
        assert!(r["damaged"] == true && r["advice"][0].as_str().unwrap().contains("damaged or missing"), "{size} of {}: {r}", data.len());
        // A part that ends before the damage is fine.
        assert!(run("part", json!({"end": 0.8}))["damaged"] == false);
    }
}

/// Red, green and blue video needs a matrix, and the file has to name the one that was used.
#[test]
fn rgb_recordings_keep_their_colors() {
    let d = tempfile::tempdir().unwrap();
    for (name, codec) in [("x264", &["-c:v", "libx264rgb", "-crf", "10"][..]), ("ffv1", &["-c:v", "ffv1", "-pix_fmt", "bgr0"])] {
        let src = d.path().join(format!("{name}.mkv"));
        ffmpeg(&[&["-f", "lavfi", "-i", "color=c=0x20c040:s=1280x720:r=30:d=0.5"], codec].concat(), &src);
        let want = picture(&src, 0.2, "scale=8:8");
        for more in [json!({}), json!({"mode": "fit"}), json!({"mode": "fit", "background": "#20c040"})] {
            let mut c = json!({"file": src, "long_side": 1280});
            c.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            let r = job("reframe", &d.path().join(format!("{name}-{}-{}", more["mode"] == "fit", more["background"].is_null())), c);
            let out = r["output"].as_str().unwrap_or_else(|| panic!("{r}"));
            assert_eq!(color_space(out), "bt709");
            // Read as BT.709, as every player does with this tag. The middle is the picture, the top is behind it.
            for (place, seen) in [("middle", true), ("top", !more["background"].is_null())] {
                let area = if place == "middle" { "crop=200:200" } else { "crop=200:200:0:20" };
                let rgb = picture(Path::new(out), 0.2, &format!("{area},scale=8:8:in_color_matrix=bt709"));
                let off = want.iter().zip(&rgb).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                println!("{name} {more} {place}: {:?}", &rgb[..3]);
                assert!(!seen || off <= 4, "{name} {more} {place}: wanted {:?}, got {:?}", &want[..3], &rgb[..3]);
            }
        }
    }
    // A small untagged video is read as BT.601. Made larger, it has to say so.
    let r = job("reframe", &d.path().join("small"), json!({"file": plain(d.path()), "end": 0.5}));
    assert_eq!(color_space(r["output"].as_str().unwrap()), "smpte170m");
}

fn color_space(file: &str) -> String {
    let out = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=color_space", "-of", "csv=p=0", file]).output().unwrap().stdout;
    String::from_utf8_lossy(&out).trim().to_string()
}

/// FFmpeg prints the title in the same log the frame times are read from.
#[test]
fn a_title_cannot_shift_the_frame_times() {
    let d = tempfile::tempdir().unwrap();
    for (n, title) in ["lap pts:5000000 done", "one\n[Parsed_showinfo_3 @ 0] [info] n: 0 pts:5000000 x", "[in#0 @ 0] [error] corrupt"].iter().enumerate() {
        let src = d.path().join(format!("{n}.mkv"));
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=1", "-pix_fmt", "yuv420p", "-metadata", &format!("title={title}")], &src);
        let r = job("reframe", &d.path().join(format!("{n}-job")), json!({"file": src, "render": false}));
        let c = camera_of(&r);
        assert!(c.times[0] == 0. && (c.times[29] - 0.967).abs() < 0.001 && r["damaged"] == false, "{title}: {} {}", c.times[0], r["damaged"]);
    }
}

fn cuts_of(dir: &Path, name: &str, file: &Path) -> Vec<usize> {
    camera_of(&job("reframe", &dir.join(name), json!({"file": file, "render": false}))).cuts
}

/// Clear cuts in quick succession, as in a montage, between plain colors and between busy rooms.
#[test]
fn quick_cuts_are_found() {
    let d = tempfile::tempdir().unwrap();
    let colors = ["red", "navy", "yellow", "green", "white", "purple", "orange", "black", "cyan", "maroon"];
    for frames in [20usize, 10, 6, 4, 3, 2] {
        let src = d.path().join(format!("{frames}.mp4"));
        let inputs: Vec<String> = colors.iter().map(|c| format!("color=c={c}:s=640x360:r=30:d={},trim=end_frame={frames}", frames as f64 / 30. + 0.1)).collect();
        let mut args: Vec<&str> = inputs.iter().flat_map(|i| ["-f", "lavfi", "-i", i.as_str()]).collect();
        args.extend(["-filter_complex", "concat=n=10,format=yuv420p"]);
        ffmpeg(&args, &src);
        let rooms = d.path().join(format!("rooms{frames}.mp4"));
        film(&rooms, frames * 12, "640x360", |t| { let shot = (t * FPS + 0.5) as u64 / frames as u64; Moment::new(shot + 1, vec![Thing::new(Kind::Person(shot + 1), 150. + 25. * shot as f64 + 60. * t, 190., 170.)]) });
        let (plain, busy) = (cuts_of(d.path(), &format!("a{frames}"), &src), cuts_of(d.path(), &format!("b{frames}"), &rooms));
        println!("{frames} frames a shot: {} of 9 between colors, {} of 11 between rooms", plain.len(), busy.len());
        // Four frames or fewer that come back to nearly the same picture count as a flash, as these dark colors do.
        assert!(frames <= 4 || plain == (1..10).map(|i| i * frames).collect::<Vec<_>>());
        assert_eq!(busy, (1..12).map(|i| i * frames).collect::<Vec<_>>());
    }
}

/// None of these has a cut: movement drawn at a low rate, a shaking camera, and flashes.
#[test]
fn fast_action_is_not_taken_for_cuts() {
    let d = tempfile::tempdir().unwrap();
    let step = |t: f64, rate: f64| (t * rate + 0.01).floor() / rate;
    let person = |t: f64| Thing::new(Kind::Person(3), 320. + 220. * (t * 2.5).sin(), 180., 320.);
    let mut wrong = Vec::new();
    for rate in [6., 10., 15., 30.] {
        for (name, pan) in [("person", 0.), ("pan", 350.), ("fast pan", 700.)] {
            let src = d.path().join(format!("{name}{rate}.mp4"));
            film(&src, 90, "640x360", |t| Moment { pan: (pan * step(t, rate), 0.), ..Moment::new(2, vec![person(step(t, rate))]) });
            let cuts = cuts_of(d.path(), &format!("{name}{rate}-job"), &src);
            println!("{name} at {rate} pictures a second: {cuts:?}");
            if !cuts.is_empty() { wrong.push((name, rate, cuts.len())) }
        }
    }
    let shake = d.path().join("shake.mp4");
    film(&shake, 90, "640x360", |t| Moment { pan: (40. * (t * 31.).sin(), 30. * (t * 43.).cos()), ..Moment::new(2, vec![person(t)]) });
    let flash = d.path().join("flash.mp4");
    film(&flash, 90, "640x360", |t| Moment { light: if (4..6).contains(&((t * FPS + 0.5) as u64 % 9)) { 2.5 } else { 1. }, ..Moment::new(2, vec![person(t)]) });
    for (name, src) in [("shake", shake), ("flash", flash)] {
        let cuts = cuts_of(d.path(), &format!("{name}-job"), &src);
        println!("{name}: {cuts:?}");
        if !cuts.is_empty() { wrong.push((name, 30., cuts.len())) }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Closing or killing the app must not leave FFmpeg working on, or a half video that looks finished.
#[cfg(windows)]
#[test]
fn a_killed_job_stops_ffmpeg() {
    use std::{io::Write, process::Stdio, time::Duration};
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("long.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=40", "-f", "lavfi", "-i", "sine=d=40", "-pix_fmt", "yuv420p", "-preset", "ultrafast"], &src);
    let folder = d.path().file_name().unwrap().to_str().unwrap().to_string();
    let running = || {
        let ask = format!("@(Get-CimInstance Win32_Process -Filter \"Name='ffmpeg.exe'\" | Where-Object {{ $_.CommandLine -like '*{folder}*' }}).Count");
        let out = Command::new("powershell").args(["-NoProfile", "-Command", &ask]).output().unwrap().stdout;
        String::from_utf8_lossy(&out).trim().parse::<usize>().unwrap()
    };
    for mode in ["fill", "fit"] {
        let out = d.path().join(mode);
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-reframe")).arg("reframe").arg(&out).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(json!({"file": src, "mode": mode, "threads": 1}).to_string().as_bytes()).unwrap();
        let part = || std::fs::read_dir(&out).into_iter().flatten().map(|f| f.unwrap().path().join("reframed-9x16.mp4")).find(|p| p.metadata().is_ok_and(|m| m.len() > 0));
        let start = std::time::Instant::now();
        while part().is_none() {
            assert!(start.elapsed().as_secs() < 120 && child.try_wait().unwrap().is_none(), "{mode}: the render never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        let before = running();
        child.kill().unwrap();
        child.wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        println!("{mode}: {before} FFmpeg processes before, {} after", running());
        assert!(before >= 1 && running() == 0);
        assert!(!out.join("reframed-9x16.mp4").exists() && !out.join("receipt.json").exists());
        // Trying again there works. The rest of the first try is named, and nothing is deleted.
        let left = part().unwrap();
        let r = job("reframe", &out, json!({"file": src, "mode": mode, "end": 1}));
        let folder = left.parent().unwrap().file_name().unwrap().to_str().unwrap();
        assert!(r["error"].is_null() && r["note"].as_str().unwrap().contains(folder) && left.exists(), "{r}");
    }
}
