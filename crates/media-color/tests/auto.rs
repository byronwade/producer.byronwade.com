mod common;
use common::*;
use media_color::{color::mean_delta_e, grade, light::{self, Kind}, sample::{Frame, Sample, H as SH, W as SW}};
use serde_json::{json, Value};

const ERRORS: [(&str, Rgb, f64); 8] = [
    ("clean", [1.; 3], 0.), ("warm", [1.4, 1., 0.62], 0.), ("cool", [0.68, 1., 1.4], 0.), ("green", [0.82, 1.12, 0.86], 0.),
    ("magenta", [1.2, 0.85, 1.15], 0.), ("1.3 under", [1.; 3], -1.3), ("0.9 over", [1.; 3], 0.9), ("lamp, 1 under", [1.9, 1., 0.4], -1.),
];

/// A direct fit of the five sliders to the known patches, for comparison. It is not a ceiling: it
/// weighs color in Oklab, so another choice can score a little better in Delta E.
fn direct(seen: &[Rgb]) -> f64 {
    let list: Vec<_> = seen.iter().zip(truth()).map(|(a, b)| (*a, b, 1.)).collect();
    let g = grade::fit(&list);
    mean_delta_e(list.iter().map(|w| (g.apply(w.0), w.1)))
}

/// Every error is put in as linear light; the result is played through FFmpeg and compared with
/// the chart's published colors. Mean Delta E 2000 over 24 patches.
#[test]
fn a_marked_chart_is_corrected() {
    let d = tempfile::tempdir().unwrap();
    for (i, (name, gain, stops)) in ERRORS.into_iter().enumerate() {
        let f = room(200 + i as u64).chart(AREA).camera(gain, stops).save(&d.path().join(format!("{i}.mkv")), false);
        let out = d.path().join(format!("out{i}"));
        let r = job("auto_color", &out, json!({"file": f, "chart": AREA}));
        let s = &r["shots"][0];
        assert!(s.is_object(), "{r}");
        let [seen, moved, full] = three(&f, &out, s, AREA);
        let (before, sliders, full) = (difference(&seen, &truth()), difference(&moved, &truth()), difference(&full, &truth()));
        println!("chart {name:14} before {before:5.2}  sliders {sliders:5.2}  with file {full:5.2}  direct fit {:5.2}  {:?}", direct(&seen), codes(s));
        assert!(full < 1. + before * 0.1 && sliders <= before + 0.1, "{name}");
    }
}

/// Nobody marks anything. Color must come back; exposure is a judgment and is measured apart.
#[test]
fn color_is_corrected_from_the_picture_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut clean = 0.;
    for (i, (name, gain, stops)) in ERRORS.into_iter().enumerate() {
        let f = room(301).chart(AREA).camera(gain, stops).save(&d.path().join(format!("{i}.mkv")), false);
        let out = d.path().join(format!("out{i}"));
        let r = job("auto_color", &out, json!({"file": f}));
        let s = &r["shots"][0];
        assert!(s.is_object(), "{r}");
        let [seen, moved, full] = three(&f, &out, s, AREA);
        let ev = s["measured"]["exposure_stops"].as_f64().unwrap();
        if i == 0 { clean = ev; }
        let (tint, after) = (tint_difference(&seen, &truth()), tint_difference(&full, &truth()));
        println!("auto {name:14} Delta E {:5.2} -> sliders {:5.2} -> with file {:5.2} | color only {tint:5.2} -> {after:5.2} | exposure error {stops:+.1}, changed {ev:+.2} | {:?}",
            difference(&seen, &truth()), difference(&moved, &truth()), difference(&full, &truth()), codes(s));
        if gain != [1.; 3] { assert!(after < tint * 0.5, "{name}"); }
        // Most of a real exposure error is undone, in the right direction.
        if stops > 0. { assert!(ev < clean - 0.2 && s["measured"]["full_exposure_stops"].as_f64().unwrap() < -0.5, "{r}"); }
        if stops < 0. { assert!((ev - clean) * -stops.signum() > 0.4 * stops.abs(), "{name} {ev}"); }
    }
    assert!(clean.abs() < 0.35, "a well exposed picture was changed by {clean} stops");
}

fn small(p: &Picture, seed: u64) -> Sample {
    let mut d = Dice(seed);
    let px = (0..SW * SH).map(|i| p.0[(i / SW) * H / SH * W + (i % SW) * W / SW].map(|v| (enc(v.clamp(0., 1.)) + d.normal() * 0.006).clamp(0., 1.) as f32)).collect();
    Sample { frames: vec![Frame { time: 0., px, seek: None }], active: [0, 0, SW, SH] }
}

/// Fresh seeds, but the limits were chosen while looking at these same kinds of made scene.
#[test]
fn tells_errors_from_intended_light() {
    type Make = fn(u64) -> Picture;
    let keep = [Kind::Sunset, Kind::Colored, Kind::Mixed, Kind::Unknown];
    let mut wrong = Vec::new();
    for (name, make, gain, fix, allowed) in [
        ("room, right", room as Make, [1.; 3], true, 0), ("room, slightly warm", room, [1.2, 1., 0.82], true, 0), ("room, lamp", room, [1.8, 1., 0.42], true, 0), ("room, shade", room, [0.75, 1., 1.35], true, 0),
        ("landscape", landscape, [1.; 3], true, 0), ("forest", forest, [1.; 3], false, 0), ("night", night, [1.; 3], false, 0),
        ("sunset", sunset, [1.; 3], false, 0), ("stage", stage, [1.; 3], false, 0), ("two lights", mixed, [1.; 3], false, 0),
    ] {
        let mut kinds = std::collections::BTreeMap::new();
        let (mut missed, mut off) = (0, 0f64);
        for seed in 3000..3008 {
            let r = light::read(&small(&make(seed).camera(gain, 0.), seed));
            *kinds.entry(format!("{:?}", r.kind)).or_insert(0) += 1;
            let error = (r.light.red - (gain[0] / gain[1]).ln()).hypot(r.light.blue - (gain[2] / gain[1]).ln());
            if fix {
                off = off.max(error);
                missed += (r.kind != Kind::Even || error > 0.15) as i32;
            } else {
                missed += !keep.contains(&r.kind) as i32;
            }
        }
        println!("{name:20} wrong {missed} of 8, {kinds:?}{}", if fix { format!(", tint off by at most {off:.3}") } else { String::new() });
        if missed > allowed { wrong.push(name); }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn intended_light_is_kept_and_can_be_overruled() {
    let d = tempfile::tempdir().unwrap();
    for (name, picture, code) in [("sunset", sunset(41), "intended_color"), ("stage", stage(41), "intended_color"), ("mixed", mixed(3), "mixed_light"), ("mixed 5", mixed(5), "mixed_light")] {
        let f = picture.save(&d.path().join(format!("{name}.mkv")), false);
        let r = job("auto_color", &d.path().join(name), json!({"file": f}));
        let s = &r["shots"][0];
        println!("{name}: {} {:?} if not intended {}", s["grade"], codes(s), s["if_not_intended"]);
        assert!(codes(s).iter().any(|c| c == code), "{r}");
        assert!(s["grade"]["temperature"].as_f64().unwrap().abs() < 0.05 && s["grade"]["tint"].as_f64().unwrap().abs() < 0.05, "{r}");
        let forced = job("auto_color", &d.path().join(format!("{name}2")), json!({"file": f, "white_balance": "neutral"}));
        if name.starts_with("mixed") {
            assert_ne!(forced["shots"][0]["grade"], s["grade"]);
        }
    }
}

#[test]
fn a_persons_choices_win() {
    let d = tempfile::tempdir().unwrap();
    let f = room(7).chart(AREA).camera([1.4, 1., 0.62], -1.).save(&d.path().join("a.mkv"), false);
    let own = json!({"exposure": 0.31, "contrast": -0.1, "temperature": 0.2, "tint": 0.05, "saturation": 0.4});
    let r = job("auto_color", &d.path().join("o"), json!({"shots": [
        {"file": f}, {"file": f, "manual": {"temperature": 0.33}}, {"file": f, "locked": true, "grade": own}]}));
    let g = |i: usize| r["shots"][i]["grade"].clone();
    assert_eq!(g(1)["temperature"], 0.33);
    assert_eq!((&g(1)["exposure"], &g(1)["tint"]), (&g(0)["exposure"], &g(0)["tint"]));
    for (k, v) in own.as_object().unwrap() { assert_eq!(&g(2)[k], v); }
    // The file must not undo what the person chose: the manual shot has to look different.
    let play = |i: usize| patches(&graded(&f, 0.3, Some(&g(i)), cube_of(&d.path().join("o"), &r["shots"][i])), AREA);
    let shift = difference(&play(0), &play(1));
    println!("a manual temperature moves the finished picture by {shift:.2}");
    assert!(shift > 3.);
    for (extra, same) in [(json!({"white_balance": "keep"}), "tint"), (json!({"exposure": false, "white_balance": "keep"}), "all"), (json!({"strength": 0}), "all")] {
        let mut c = json!({"file": f});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let r = job("auto_color", &d.path().join(format!("k{}", shift.to_bits() ^ extra.to_string().len() as u64)), c);
        let g = &r["shots"][0]["grade"];
        assert!(g["temperature"].as_f64().unwrap().abs() < 0.03 && g["tint"].as_f64().unwrap().abs() < 0.03, "{r}");
        if same == "all" { assert!(["exposure", "contrast", "saturation"].iter().all(|k| g[*k] == 0.), "{r}"); }
    }
    let gray = [AREA[0] + AREA[2] * 0.36, AREA[1] + AREA[3] * 0.8, AREA[2] * 0.1, AREA[3] * 0.14];
    let r = job("auto_color", &d.path().join("gray"), json!({"file": f, "gray": gray}));
    let s = &r["shots"][0];
    let p = patches(&graded(&f, 0.3, Some(&s["grade"]), cube_of(&d.path().join("gray"), s)), AREA);
    println!("marked gray: color only {:.2} -> {:.2}", tint_difference(&patches(&graded(&f, 0.3, None, None), AREA), &truth()), tint_difference(&p, &truth()));
    assert!((p[20][0] - p[20][2]).abs() < 0.015, "{:?}", p[20]);
}

#[test]
fn bars_and_time_do_not_change_the_answer() {
    let d = tempfile::tempdir().unwrap();
    let base = room(9).camera([1.3, 1., 0.7], -0.8);
    let full = base.save(&d.path().join("full.mkv"), false);
    let get = |r: &Value| -> Vec<f64> { grade::NAMES.iter().map(|k| r["shots"][0]["grade"][*k].as_f64().unwrap_or_else(|| panic!("{r}"))).collect() };
    let far = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0., f64::max);
    let want = get(&job("auto_color", &d.path().join("o"), json!({"file": full})));
    for (name, filter) in [("wide", "crop=640:268,pad=640:360:0:46"), ("tall", "crop=480:360,pad=640:360:80:0"), ("h264", "null")] {
        let f = d.path().join(format!("{name}.mp4"));
        ffmpeg(&["-i", full.to_str().unwrap(), "-vf", filter, "-c:v", "libx264", "-crf", "20", "-pix_fmt", "yuv420p"], &f);
        let r = job("auto_color", &d.path().join(name), json!({"file": f}));
        println!("{name}: {:?} against {want:?}, bars {}", get(&r), r["shots"][0]["measured"]["bars"]);
        assert!(far(&get(&r), &want) < 0.25, "{r}");
        let bars = r["shots"][0]["measured"]["bars"].as_array().unwrap().iter().any(|b| b.as_f64().unwrap() > 0.05);
        assert_eq!(bars, name != "h264");
    }
    // Something large crosses the shot. Its two halves should still agree.
    let list: Vec<Picture> = (0..12).map(|i| base.clone().each(|x, y, c| if (x - i as f64 / 11.).abs() < 0.12 && y > 0.3 { [0.5, 0.12, 0.08] } else { c })).collect();
    let f = d.path().join("moving.mkv");
    film(&list, 2, &f, false);
    let halves = job("auto_color", &d.path().join("m"), json!({"file": f, "shots": [{"start": 0, "end": 1.2}, {"start": 1.2, "end": 2.4}]}));
    let part = |i: usize| get(&json!({"shots": [halves["shots"][i]]}));
    println!("halves of a moving shot: {:?} {:?}", part(0), part(1));
    assert!(far(&part(0), &part(1)) < 0.15);
    // Light that steps partway is reported, with the time.
    let f = d.path().join("step.mkv");
    film(&[base.clone(), base.clone().camera([1.; 3], 1.5)], 10, &f, false);
    let r = job("auto_color", &d.path().join("s"), json!({"file": f}));
    assert_eq!(r["shots"][0]["measured"]["frames"], 8);
    let w = r["shots"][0]["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "light_changes").unwrap_or_else(|| panic!("{r}")).clone();
    assert!(w["message"].as_str().unwrap().contains("near 1.0"), "{w}");
}

#[test]
fn bad_requests_get_plain_answers() {
    let d = tempfile::tempdir().unwrap();
    let f = room(3).save(&d.path().join("a.mkv"), false);
    let black = d.path().join("black.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=320x180:d=1"], &black);
    let sound = d.path().join("sound.wav");
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1"], &sound);
    let hdr = d.path().join("hdr.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:d=0.5", "-vf", "format=yuv420p10le,setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc", "-c:v", "ffv1"], &hdr);
    let text = d.path().join("note.mp4");
    std::fs::write(&text, "not a video").unwrap();
    for (i, (config, say)) in [
        (json!({"file": black}), "is black"), (json!({"file": sound}), "no picture"), (json!({"file": hdr}), "HDR"), (json!({"file": text}), "no picture"),
        (json!({"file": d.path().join("gone.mp4")}), "existing"), (json!({"file": f, "start": 9}), "after the end"), (json!({"file": f, "start": 1, "end": 0.5}), "end after"),
        (json!({"file": f, "manual": {"temperature": 3}}), "between"), (json!({"file": f, "manual": {"gamma": 1}}), "no slider"), (json!({"file": f, "tempature": 1}), "Unknown setting"),
        (json!({"file": f, "chart": [0.5, 0.5, 0.9, 0.2]}), "Mark an area"), (json!({"file": f, "chart": [0.5, 0.5, 0.4, 0.4]}), "does not look like"), (json!({"shots": []}), "list"), (json!({}), "local path"),
    ].into_iter().enumerate() {
        let r = job("auto_color", &d.path().join(format!("b{i}")), config);
        println!("{}", r["error"]);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(say)), "{r}");
    }
}

/// A long file is read at a few keyframes. One keyframe for the whole file must not fool that.
#[test]
fn long_files_are_read_all_the_way() {
    let d = tempfile::tempdir().unwrap();
    for (name, group) in [("usual", "50"), ("one keyframe", "100000")] {
        let f = d.path().join(format!("{name}.mp4"));
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=5:d=120", "-vf", "lutrgb=r='val*0.45':g='val*0.45':b='val*0.45':enable='lt(t,60)'", "-c:v", "libx264", "-preset", "ultrafast", "-sc_threshold", "0", "-g", group, "-pix_fmt", "yuv420p"], &f);
        let start = std::time::Instant::now();
        let r = job("auto_color", &d.path().join(name), json!({"file": f}));
        let w = r["shots"][0]["warnings"].as_array().unwrap_or_else(|| panic!("{r}")).iter().find(|w| w["code"] == "light_changes").unwrap_or_else(|| panic!("{r}")).clone();
        println!("{name}: {} in {:.1} s, {}", r["shots"][0]["measured"]["frames"], start.elapsed().as_secs_f64(), w["message"]);
        assert!(w["message"].as_str().unwrap().contains("near 60.0"), "{w}");
    }
}

/// How often light that was meant to be there would be corrected away, over many made scenes.
#[test]
fn intended_light_is_seldom_corrected_away() {
    type Make = fn(u64) -> Picture;
    let count = |make: Make, seeds: std::ops::Range<u64>| {
        let list: Vec<u64> = seeds.filter(|s| light::read(&small(&make(*s), *s)).kind == Kind::Even).collect();
        (list.len(), list)
    };
    for (name, make, most) in [("two lights", mixed as Make, 3), ("sunset", sunset, 1), ("stage", stage, 1), ("forest", forest, 1), ("night", night, 1)] {
        let (n, list) = count(make, 8000..8100);
        println!("{name}: {n} of 100 read as one plain light {list:?}");
        assert!(n <= most, "{name}");
    }
}

/// Too bright and meant to be bright look alike. Neither may be changed much without a word.
#[test]
fn bright_pictures_are_named_not_guessed_at() {
    let d = tempfile::tempdir().unwrap();
    let flat = room(12).each(|_, _, c| c.map(|v| 0.13 * (v / 0.13).sqrt()));
    let snow = room(12).each(|_, _, c| c.map(|v| 0.5 + 0.35 * v));
    for (name, picture, warned) in [("soft light, right", flat.clone(), false), ("soft light, 1.2 over", flat.camera([1.; 3], 1.2), true), ("snow, right", snow, true)] {
        let f = picture.save(&d.path().join(format!("{name}.mkv")), false);
        let r = job("auto_color", &d.path().join(name), json!({"file": f}));
        let s = &r["shots"][0];
        let (did, full) = (s["measured"]["exposure_stops"].as_f64().unwrap(), s["measured"]["full_exposure_stops"].as_f64().unwrap());
        println!("{name}: changed {did:+.2} stops, an ordinary level needs {full:+.2}, {}% blown {:?}", s["measured"]["blown_percent"], codes(s));
        assert!(did.abs() < 0.35, "{r}");
        assert_eq!(codes(s).iter().any(|c| c == "bright_scene"), warned, "{r}");
        if name.contains("over") { assert!((full + 1.2).abs() < 0.4, "{r}"); }
    }
}

/// The cut is between keyframes, so the nearest keyframe before the first sample shows the shot before.
#[test]
fn a_long_shot_does_not_read_the_one_before() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("cut.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=5:d=120", "-vf", "lutrgb=r='val*0.3':g='val*0.3':b='val*0.3':enable='lt(t,26)'", "-c:v", "libx264", "-preset", "ultrafast", "-sc_threshold", "0", "-g", "100", "-pix_fmt", "yuv420p"], &f);
    let r = job("auto_color", &d.path().join("o"), json!({"file": f, "start": 26, "frames": 5}));
    println!("{:?}", codes(&r["shots"][0]));
    assert!(!codes(&r["shots"][0]).iter().any(|c| c == "light_changes"), "{r}");
}

/// The same correction, delivered as sliders plus a file, as one file, or as sliders only.
#[test]
fn a_file_can_stand_alone_or_be_left_out() {
    let d = tempfile::tempdir().unwrap();
    let good = room(21).chart(AREA).save(&d.path().join("good.mkv"), false);
    let f = room(21).chart(AREA).camera([1.4, 1., 0.62], -0.5).save(&d.path().join("a.mkv"), false);
    for (preset, extra) in [("auto_color", json!({"manual": {"saturation": 0.2}})), ("match_color", json!({"reference": {"file": good}}))] {
        let run = |lut: &str| {
            let mut c = json!({"file": f, "lut": lut});
            c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let out = d.path().join(format!("{preset} {lut}"));
            let r = job(preset, &out, c);
            assert!(r["shots"][0].is_object(), "{r}");
            (r["shots"][0].clone(), out)
        };
        let ((both, a), (alone, b), (none, _)) = (run("after_sliders"), run("alone"), run("none"));
        assert_eq!((&alone["lut"]["use"], &none["lut"]), (&json!("alone"), &Value::Null));
        assert_eq!((&both["grade"], &both["grade"]), (&alone["grade"], &none["grade"]));
        let v = play(&f, 0.3, &[(Some(&both["grade"]), cube_of(&a, &both)), (None, cube_of(&b, &alone)), (None, None)]);
        let (gap, moved) = (difference(&patches(&v[0], AREA), &patches(&v[1], AREA)), difference(&patches(&v[0], AREA), &patches(&v[2], AREA)));
        println!("{preset}: one file against sliders and file {gap:.2}, of a change of {moved:.2}");
        assert!(gap < 0.5 && moved > 3.);
    }
}

#[test]
fn exposure_and_white_balance_settings_are_respected_with_a_chart() {
    let d = tempfile::tempdir().unwrap();
    let f = room(70).chart(AREA).camera([1.35, 1., 0.65], -0.7).save(&d.path().join("b.mkv"), false);
    let r = job("auto_color", &d.path().join("o"), json!({"file": f, "chart": AREA, "white_balance": "keep", "exposure": false}));
    println!("{}", r["shots"][0]["grade"]);
    assert!(SLIDERS.iter().all(|k| slider(&r["shots"][0], k).abs() < 0.03), "both corrections were turned off");
}

/// A built-in look set by hand is kept. An unlocked shot's old grade is replaced, and the result says so.
#[test]
fn a_shots_look_is_kept_or_reported() {
    let d = tempfile::tempdir().unwrap();
    let a = room(60).save(&d.path().join("a.mkv"), false);
    for (i, (key, value)) in [("grade", "warm"), ("manual", "warm"), ("manual", "no such look")].into_iter().enumerate() {
        let r = job("auto_color", &d.path().join(format!("o{i}")), json!({"file": a, key: {"look": value}}));
        println!("{key} look {value}: {} {} {}", r["shots"][0]["grade"]["look"], r["shots"][0]["warnings"], r["error"]);
        assert!(r["error"].is_string() || r["shots"][0]["grade"]["look"] == value || !codes(&r["shots"][0]).is_empty());
    }
}

#[test]
fn nothing_is_reported_as_done_at_strength_zero() {
    let d = tempfile::tempdir().unwrap();
    let f = room(301).camera([1.4, 1., 0.62], -1.3).save(&d.path().join("a.mkv"), false);
    let r = job("auto_color", &d.path().join("o"), json!({"file": f, "strength": 0}));
    let s = &r["shots"][0];
    println!("{} applied {} {}", s["grade"], s["measured"]["exposure_stops"], s["warnings"]);
    assert!(SLIDERS.iter().all(|k| slider(s, k) == 0.));
    assert_eq!(s["measured"]["exposure_stops"], 0.);
    assert!(!codes(s).contains(&"strong_correction".into()), "it says a tint was removed");
}

/// A correctly balanced beige wall in light that falls off to one side, above a dark
/// skirting board. It looks just
/// like a gray wall in warm light, so the result has to say that its color was taken away.
#[test]
fn a_beige_wall_is_not_turned_gray_without_a_word() {
    let d = tempfile::tempdir().unwrap();
    let wall = [222., 205., 180.].map(|v| lin(v / 255.));
    let mut silent = Vec::new();
    for (name, dim) in [("two stops of falloff", 0.25), ("three stops", 0.125), ("four stops", 0.0625)] {
        let f = room(1).each(|x, y, _| {
            let shade = f64::powf(dim, x);
            if y > 0.9 { [0.05 * shade; 3] } else { wall.map(|v| v * shade) }
        }).save(&d.path().join(format!("{name}.mkv")), false);
        let out = d.path().join(name);
        let r = job("auto_color", &out, json!({"file": f}));
        let s = &r["shots"][0];
        let spot = |px: Vec<Rgb>| px[W * H / 2 + W / 4].map(|v| (v * 255.).round());
        let (before, after) = (spot(graded(&f, 0.3, None, None)), spot(graded(&f, 0.3, Some(&s["grade"]), cube_of(&out, s))));
        println!("{name}: wall {before:?} -> {after:?}, light {}, {:?}", s["measured"]["light"], codes(s));
        let gray = after[0] - after[2] < 0.3 * (before[0] - before[2]);
        if gray && !codes(s).iter().any(|c| ["strong_correction", "no_neutral", "intended_color"].contains(&c.as_str())) { silent.push(name); }
    }
    assert!(silent.is_empty(), "{silent:?}");
}

/// Sliders plus file, and one file, are the same correction. In a dark, warm shot with a wide range
/// of light the closest sliders drain nearly all color, which no file could fully restore.
#[test]
fn both_ways_of_delivering_agree_on_a_dark_shot() {
    let d = tempfile::tempdir().unwrap();
    let paint = |x: f64, y: f64| [0., 2.1, 4.2].map(|k| (0.12 * ((x * 9. + k).sin() + (y * 11. + k * 1.7).cos())).exp());
    for (name, stops) in [("as shot", 0.), ("two under", -2.), ("three under", -3.)] {
        let f = room(1).each(|x, y, _| paint(x, y).map(|c| (c * (6. * x - 6.2).exp()).min(0.95))).camera([1.4, 1., 0.62], stops).save(&d.path().join(format!("{name}.mkv")), false);
        let run = |lut: &str| { let out = d.path().join(format!("{name} {lut}")); (job("auto_color", &out, json!({"file": f, "lut": lut}))["shots"][0].clone(), out) };
        let ((both, a), (alone, b)) = (run("after_sliders"), run("alone"));
        let v = play(&f, 0.3, &[(Some(&both["grade"]), cube_of(&a, &both)), (None, cube_of(&b, &alone))]);
        let few = |p: &[Rgb]| p.iter().step_by(11).copied().collect::<Vec<_>>();
        let gap = difference(&few(&v[0]), &few(&v[1]));
        println!("{name}: {} apart by {gap:.2}", both["grade"]);
        assert!(gap < 0.7, "{name}: {gap}");
    }
}

/// Only one of the two is turned off: the other still comes from the chart, and nothing else does.
#[test]
fn a_chart_can_correct_one_thing_alone() {
    let d = tempfile::tempdir().unwrap();
    let f = room(70).chart(AREA).camera([1.35, 1., 0.65], -1.).save(&d.path().join("b.mkv"), false);
    let run = |name: &str, extra: Value| {
        let mut c = json!({"file": f, "chart": AREA});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let out = d.path().join(name);
        let s = job("auto_color", &out, c)["shots"][0].clone();
        (patches(&graded(&f, 0.3, Some(&s["grade"]), cube_of(&out, &s)), AREA), s["measured"]["exposure_stops"].as_f64().unwrap())
    };
    // Patch 21 is middle gray, seen here one stop under with a warm tint.
    let spread = |p: &[Rgb]| p[20][0] - p[20][2];
    let (color, stops) = run("color", json!({"exposure": false}));
    println!("color only: gray {:.3?}, {stops} stops", color[20]);
    assert!(spread(&color).abs() < 0.02 && stops == 0. && color[20][1] < 0.5);
    let (light, stops) = run("light", json!({"white_balance": "keep"}));
    println!("exposure only: gray {:.3?}, {stops} stops", light[20]);
    assert!(spread(&light) > 0.1 && (stops - 1.).abs() < 0.15 && light[20][1] > 0.55);
}

/// Rooms filled by one large wall, one stop under with a cool tint. The ordinary level was not chosen
/// on these; the limit for may_be_dark was chosen on rooms made the same way. They are judged on a
/// chart from the same camera that the job never sees.
fn furnished_rooms(under: impl Fn(u64, f64, f64, &[String])) {
    let d = tempfile::tempdir().unwrap();
    let camera = |p: Picture, name: String| p.camera([0.75, 1., 1.3], -1.).save(&d.path().join(name), false);
    let swatch = camera(room(1).chart(AREA), "chart.mkv".into());
    for seed in 11..17 {
        let out = d.path().join(format!("o{seed}"));
        let r = job("auto_color", &out, json!({"file": camera(furnished(seed), format!("{seed}.mkv"))}));
        let s = &r["shots"][0];
        let stops = s["measured"]["exposure_stops"].as_f64().unwrap_or_else(|| panic!("{r}"));
        let [seen, _, full] = three(&swatch, &out, s, AREA);
        // Tint apart from brightness: how far the gray patch is from gray.
        let gray = (full[20][0] - full[20][2]).abs() / full[20][1];
        println!("furnished {seed}: 1 stop under, changed {stops:+.2}, Delta E {:.2} -> {:.2}, gray off by {gray:.3}, {} {:?}", difference(&seen, &truth()), difference(&full, &truth()), s["measured"]["light"], codes(s));
        under(seed, stops, gray, &codes(s));
    }
}

#[test]
fn exposure_that_cannot_be_judged_is_reported() {
    furnished_rooms(|seed, stops, _, codes| assert!(stops > 0.7 || codes.iter().any(|c| c == "may_be_dark"), "{seed}"));
}

/// A wall that fills the picture sets its average level, so one stop under looks ordinary.
#[test]
#[ignore = "a known limit: without a chart, exposure is only right for pictures of ordinary average level"]
fn exposure_is_right_in_any_room() {
    furnished_rooms(|seed, stops, _, _| assert!((stops - 1.).abs() < 0.35, "{seed}: {stops}"));
}
