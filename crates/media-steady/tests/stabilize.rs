mod common;
use common::*;
use serde_json::json;

const W: f64 = 960.;
const H: f64 = 540.;

fn num(v: &serde_json::Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn the_disc_measurer_finds_the_injected_camera() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    let cam = |t: f64| shake(t, 1.).plus(Cam { x: -60. * t, size: 1. + 0.02 * t, ..STILL });
    film(&cam).plain(&file);
    let seen = see(&file, 960, 540, 1);
    let mut worst = (0f64, 0f64, 0f64);
    for (i, s) in seen.cams.iter().enumerate() {
        let c = cam(i as f64 / 30.);
        // Which disc counts as the origin is arbitrary, so compare modulo the disc spacing.
        let (dx, dy) = (s.x - c.x, s.y - c.y);
        let (u, v) = ((c.turn.cos() * dx + c.turn.sin() * dy) / c.size / GAP, (-c.turn.sin() * dx + c.turn.cos() * dy) / c.size / GAP);
        worst.0 = worst.0.max((u - u.round()).hypot(v - v.round()) * GAP);
        worst.1 = worst.1.max((s.turn - c.turn).abs());
        worst.2 = worst.2.max((s.size - c.size).abs());
    }
    println!("measurer error: {:.3} px, {:.5} rad, {:.5} size; scene error at the edge {:.1} and inside {:.1} levels", worst.0, worst.1, worst.2, seen.edge, seen.inner);
    assert!(worst.0 < 0.3 && worst.1 < 0.001 && worst.2 < 0.002);
}

/// Enlargement of the output against the source, from the disc spacing alone.
fn crop(before: &[Cam], after: &[Cam]) -> f64 {
    let size = |c: &[Cam]| c.iter().map(|c| c.size).sum::<f64>() / c.len() as f64;
    (1. - size(before) / size(after)) * 100.
}
/// The border shows the real scene, as exactly as the middle does.
fn clean_edges(s: &Seen) {
    assert!(s.edge < s.inner * 1.25 + 0.5, "edge error {} against {} inside", s.edge, s.inner);
}
fn output(r: &serde_json::Value) -> &std::path::Path {
    r["output"].as_str().unwrap_or_else(|| panic!("{r:#}")).as_ref()
}
fn travel(c: &[Cam], f: fn(&Cam) -> f64) -> f64 {
    let (a, b) = c.iter().map(f).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
    b - a
}

#[test]
fn each_strength_calms_the_shake() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("shaky.mkv");
    film(&|t| shake(t, 1.)).plain(&file);
    let kept = std::fs::read(&file).unwrap();
    let before = see(&file, 960, 540, 1);
    let j0 = jitter(&before.cams, 30., W, H);
    for (s, most) in [("calm_handheld", 0.05), ("steady", 0.02), ("glide", 0.02), ("locked_off", 0.02)] {
        let r = job("stabilize", &d.path().join(s), json!({"file": file, "strength": s}));
        let seen = see(output(&r), 960, 540, 1);
        let j = jitter(&seen.cams, 30., W, H);
        let cut = crop(&before.cams, &seen.cams);
        println!("{s}: jitter {j0:.2} -> {j:.3} px, reported {} -> {}; crop seen {cut:.2}%, reported {}%; scene error edge {:.1} inside {:.1}; drift {:.2} x {:.2} px",
            r["jitter_before_px"], r["jitter_after_px"], r["crop_percent"], seen.edge, seen.inner, travel(&seen.cams, |c| c.x), travel(&seen.cams, |c| c.y));
        assert!(j < j0 * most, "{s}: {j}");
        assert!((cut - num(&r["crop_percent"])).abs() < 0.15, "{s}: {cut}");
        clean_edges(&seen);
        assert_eq!(seen.cams.len(), 180);
        if s == "locked_off" {
            assert_eq!(r["shots"][0]["mode"], "locked_off");
            assert!(travel(&seen.cams, |c| c.x).max(travel(&seen.cams, |c| c.y)) < 0.5);
            assert!(travel(&seen.cams, |c| c.turn) < 0.0005);
        }
    }
    assert_eq!(kept, std::fs::read(&file).unwrap());
}

/// Eased like a person turning: still, then a steady pan, then still again.
fn pan(t: f64) -> f64 {
    let ease = |v: f64| if v <= 0. { 0. } else if v < 0.8 { v * v / 1.6 } else { v - 0.4 };
    -260. * (ease(t - 1.2) - ease(t - 4.2))
}

#[test]
fn a_wanted_pan_stays_a_pan() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("pan.mkv");
    film(&|t| shake(t, 0.6).plus(Cam { x: pan(t), ..STILL })).plain(&file);
    let before = see(&file, 960, 540, 1);
    for s in ["steady", "glide", "locked_off"] {
        let r = job("stabilize", &d.path().join(s), json!({"file": file, "strength": s}));
        let seen = see(output(&r), 960, 540, 1);
        let zoom = num(&r["shots"][0]["zoom"]);
        let total = |c: &[Cam]| c[175].x - c[3].x;
        let (want, got) = (pan(175. / 30.) - pan(0.1), total(&seen.cams) / zoom);
        // Speed over the steady middle of the pan, and the roughest single step in it.
        let steps: Vec<f64> = seen.cams[75..110].windows(2).map(|p| (p[1].x - p[0].x) / zoom).collect();
        let speed = steps.iter().sum::<f64>() / steps.len() as f64 * 30.;
        let rough = steps.iter().map(|v| (v * 30. - speed).abs()).fold(0., f64::max);
        let (j0, j) = (jitter(&before.cams[70..115], 30., W, H), jitter(&seen.cams[70..115], 30., W, H));
        println!("{s}: pan {want:.0} -> {got:.1} px, middle speed -260 -> {speed:.1} px/s (worst step off by {rough:.1}), jitter in the pan {j0:.2} -> {j:.3}, crop {}%, {}",
            r["crop_percent"], r["notes"]);
        assert!((got - want).abs() < 0.03 * want.abs());
        assert!((speed + 260.).abs() < 13. && j < 0.15 * j0);
        assert!(num(&r["crop_percent"]) <= 15.01);
        clean_edges(&seen);
        assert_eq!(r["shots"][0]["mode"], "smoothed");
        if s == "locked_off" {
            assert!(r["notes"][0].as_str().unwrap().contains("too far"));
        }
    }
}

#[test]
fn shots_are_steadied_apart_and_a_flash_is_not_a_cut() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let flash = |i: usize, px: &mut [u8]| if i == 40 { px.fill(250) };
    Film { frames: 90, paint: &flash, ..film(&|t| shake(t, 1.)) }.plain(&p("a.mkv"));
    Film { frames: 90, seed: 77, ..film(&|t| shake(t + 9., 1.)) }.plain(&p("b.mkv"));
    ffmpeg(&["-i", p("a.mkv").to_str().unwrap(), "-i", p("b.mkv").to_str().unwrap(), "-filter_complex", "concat=n=2",
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12"], &p("both.mkv"));
    let r = job("stabilize", &p("out"), json!({"file": p("both.mkv"), "strength": "locked_off"}));
    println!("{r:#}");
    let shots = r["shots"].as_array().unwrap();
    assert_eq!(shots.len(), 2);
    assert_eq!(shots[1]["start"], 3.);
    assert_eq!(shots[0]["untracked_frames"], 1);
    ffmpeg(&["-i", output(&r).to_str().unwrap(), "-vf", "select='between(n,41,89)'", "-fps_mode", "passthrough", "-crf", "12"], &p("one.mkv"));
    ffmpeg(&["-i", output(&r).to_str().unwrap(), "-vf", "select='gte(n,90)'", "-fps_mode", "passthrough", "-crf", "12"], &p("two.mkv"));
    for (n, seed) in [("one.mkv", 1), ("two.mkv", 77)] {
        let seen = see(&p(n), 960, 540, seed);
        let (x, y) = (travel(&seen.cams, |c| c.x), travel(&seen.cams, |c| c.y));
        println!("{n}: {} pictures, drift {x:.2} x {y:.2} px", seen.cams.len());
        assert!(x < 0.5 && y < 0.5, "the correction leaked across the cut");
    }
}

#[test]
fn a_rolling_shutter_lean_is_taken_out_and_never_added() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("jello.mkv");
    Film { readout: 0.7, frames: 120, ..film(&|t| shake(t, 1.2)) }.plain(&file);
    let lean = |s: &Seen| (s.skew.iter().map(|k| k * k).sum::<f64>() / s.skew.len() as f64).sqrt() * H;
    let before = see(&file, 960, 540, 1);
    let mut left = Vec::new();
    for (name, mode) in [("auto", json!("auto")), ("off", json!("off"))] {
        let r = job("stabilize", &d.path().join(name), json!({"file": file, "strength": "steady", "rolling_shutter": mode}));
        let seen = see(output(&r), 960, 540, 1);
        println!("{name}: lean top to bottom {:.2} -> {:.2} px, jitter {:.2} -> {:.3}, {}, crop {}%", lean(&before), lean(&seen),
            jitter(&before.cams, 30., W, H), jitter(&seen.cams, 30., W, H), r["rolling_shutter"], r["crop_percent"]);
        left.push(lean(&seen));
        if name == "auto" {
            assert!((num(&r["rolling_shutter"]["found"]) - 0.7).abs() < 0.12);
        }
        // A leaning source never fits the upright scene exactly, least of all at the edge.
        assert!(seen.edge < before.edge * 1.15 + 0.5, "edge error {} was {}", seen.edge, before.edge);
    }
    assert!(left[0] < 0.35 * lean(&before) && left[1] < 1.1 * lean(&before));
    // A normal camera must not be "corrected".
    let clean = d.path().join("clean.mkv");
    Film { frames: 120, ..film(&|t| shake(t, 1.2)) }.plain(&clean);
    let r = job("stabilize", &d.path().join("c"), json!({"file": clean, "render": false}));
    assert_eq!(r["rolling_shutter"]["corrected"], 0.);
    assert!(r["output"].is_null());
}

#[test]
fn a_large_moving_subject_does_not_drag_the_camera() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("subject.mkv");
    let tile = texture(5);
    // A figure over a third of the picture wide walks through the frame.
    let subject = move |i: usize, px: &mut [u8]| {
        let left = i as isize * 6 - 200;
        for y in 100..540usize {
            for x in left.max(0)..(left + 330).min(960) {
                let v = (tile[(y % 1024) * 1024 + (x - left) as usize] + 20.).clamp(0., 255.) as u8;
                px[(y * 960 + x as usize) * 3..][..3].fill(v);
            }
        }
    };
    Film { frames: 150, paint: &subject, ..film(&|t| shake(t, 1.)) }.plain(&file);
    let before = see(&file, 960, 540, 1);
    let r = job("stabilize", &d.path().join("o"), json!({"file": file, "strength": "locked_off"}));
    let seen = see(output(&r), 960, 540, 1);
    println!("subject: jitter {:.2} -> {:.3}, drift {:.2} px, {}", jitter(&before.cams, 30., W, H), jitter(&seen.cams, 30., W, H),
        travel(&seen.cams, |c| c.x), r["shots"]);
    assert_eq!(r["shots"].as_array().unwrap().len(), 1);
    assert!(jitter(&seen.cams, 30., W, H) < 0.2 && travel(&seen.cams, |c| c.x) < 1.);
}

#[test]
fn the_crop_limit_wins_over_the_strength() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("wild.mkv");
    Film { frames: 150, ..film(&|t| shake(t, 5.)) }.plain(&file);
    let before = see(&file, 960, 540, 1);
    let r = job("stabilize", &d.path().join("o"), json!({"file": file, "strength": "glide", "max_crop_percent": 6}));
    let seen = see(output(&r), 960, 540, 1);
    let cut = crop(&before.cams, &seen.cams);
    println!("wild: jitter {:.1} -> {:.1}, crop {cut:.2}% reported {}, {}", jitter(&before.cams, 30., W, H),
        jitter(&seen.cams, 30., W, H), r["crop_percent"], r["notes"]);
    assert!(num(&r["crop_percent"]) <= 6.01 && (cut - num(&r["crop_percent"])).abs() < 0.2);
    assert!(num(&r["shots"][0]["eased_seconds"]) > 0.5);
    clean_edges(&seen);
}

/// FFmpeg's own stabilizer on the same footage, for comparison only.
#[test]
#[ignore = "comparison, needs an FFmpeg with vidstab"]
fn against_vidstab() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let turn = |t: f64| shake(t, 0.6).plus(Cam { x: pan(t), ..STILL });
    film(&|t| shake(t, 1.)).plain(&p("shaky.mkv"));
    film(&turn).plain(&p("pan.mkv"));
    for (name, smooth, ours) in [("shaky", 27, "steady"), ("shaky", 0, "locked_off"), ("pan", 27, "steady")] {
        let file = p(&format!("{name}.mkv"));
        let run = |filter: &str, out: &str| {
            // The filter splits its options at colons, so it is run from inside the folder.
            let done = std::process::Command::new("ffmpeg").current_dir(d.path())
                .args(["-v", "error", "-y", "-threads", "2", "-i", &format!("{name}.mkv"), "-vf", filter, "-threads", "2"])
                .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "17", out]).status().unwrap();
            assert!(done.success());
        };
        let clock = std::time::Instant::now();
        let (first, second) = if smooth == 0 { (":tripod=1", "tripod=1".to_string()) } else { ("", format!("smoothing={smooth}")) };
        run(&format!("vidstabdetect=shakiness=8:result=m.trf{first}"), "x.mkv");
        run(&format!("vidstabtransform=input=m.trf:{second}:interpol=bicubic"), "vidstab.mkv");
        let theirs = clock.elapsed().as_secs_f64();
        let clock = std::time::Instant::now();
        let r = job("stabilize", &p(&format!("o-{name}-{smooth}")), json!({"file": file, "strength": ours}));
        let mine = clock.elapsed().as_secs_f64();
        let before = see(&file, 960, 540, 1);
        for (who, out, time) in [("vidstab", p("vidstab.mkv"), theirs), ("ours", output(&r).to_path_buf(), mine)] {
            let seen = see(&out, 960, 540, 1);
            let part = if name == "pan" { 70..115 } else { 0..seen.cams.len() };
            let steps = &seen.cams[75..110];
            println!("{name} {ours} {who}: jitter {:.2} -> {:.3}, crop {:.1}%, edge error {:.1} against {:.1} inside, middle speed {:.0} px/s, {time:.1} s",
                jitter(&before.cams[part.clone()], 30., W, H), jitter(&seen.cams[part], 30., W, H), crop(&before.cams, &seen.cams), seen.edge, seen.inner,
                (steps[34].x - steps[0].x) / 34. * 30. / steps[0].size);
        }
    }
}

/// Writes a minute of 1080p shaky footage with sound to the path in SPEED_CLIP.
#[test]
#[ignore = "makes the speed fixture"]
fn speed_clip() {
    let out = std::env::var("SPEED_CLIP").unwrap();
    let d = tempfile::tempdir().unwrap();
    let part = d.path().join("part.mkv");
    Film { w: 1920, h: 1080, frames: 300, ..film(&|t| shake(t, 2.)) }.plain(&part);
    ffmpeg(&["-stream_loop", "5", "-i", part.to_str().unwrap(), "-f", "lavfi", "-i", "anoisesrc=d=60:a=0.3:c=pink:r=48000",
        "-c:v", "copy", "-c:a", "aac", "-shortest"], out.as_ref());
}

#[test]
fn the_crop_limit_holds_with_a_rolling_shutter() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mkv");
    shaky_card(&file);
    let r = job("stabilize", &d.path().join("o"), json!({"file": file, "max_crop_percent": 1, "rolling_shutter": 0.7, "render": false}));
    assert!(r["crop_percent"].as_f64().unwrap() < 1.05, "asked for 1%, got {}%; notes {}", r["crop_percent"], r["notes"]);
}

#[test]
fn the_crop_limit_holds_in_tiny_pictures_and_real_leans() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    shaky_card(&p("a.mkv"));
    ffmpeg(&["-i", p("a.mkv").to_str().unwrap(), "-vf", "scale=160:90", "-c:v", "libx264", "-preset", "ultrafast"], &p("tiny.mkv"));
    let r = job("stabilize", &p("1"), json!({"file": p("tiny.mkv"), "max_crop_percent": 1, "verify": false}));
    println!("tiny: {}%, {}", r["crop_percent"], r["notes"]);
    assert_eq!(r["crop_percent"], 0.);
    assert!(r["notes"][0].as_str().unwrap().contains("left as it is"));
    Film { readout: 0.7, frames: 90, ..film(&|t| shake(t, 1.2)) }.plain(&p("jello.mkv"));
    for limit in [1., 2., 3.] {
        let r = job("stabilize", &p(&format!("j{limit}")), json!({"file": p("jello.mkv"), "max_crop_percent": limit, "rolling_shutter": 0.7}));
        let seen = see(output(&r), 960, 540, 1);
        println!("limit {limit}: crop {}%, jitter {} -> {}, {}", r["crop_percent"], r["jitter_before_px"], r["jitter_after_px"], r["notes"]);
        assert!(num(&r["crop_percent"]) <= limit + 0.01 && num(&r["jitter_after_px"]) < num(&r["jitter_before_px"]));
        assert!(limit > 1. || r["notes"].to_string().contains("rolling shutter lean"));
        // A leaning source never fits the upright scene exactly, but no black or stretched border shows.
        assert!(seen.edge < seen.inner * 1.6 + 1., "edge {} inside {}", seen.edge, seen.inner);
    }
}
