mod common;
use common::*;
use media_color::color::lab;
use serde_json::{json, Value};
use std::path::Path;

/// Scopes worked out here, not by the crate: lightness at five levels, and average color of the
/// dark, middle and bright thirds, in CIE Lab.
fn scopes(px: &[Rgb]) -> (Vec<f64>, Vec<[f64; 2]>) {
    let mut l: Vec<Rgb> = px.iter().step_by(5).map(|c| lab(*c)).collect();
    l.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let n = l.len();
    let third = |i: usize| { let p = &l[n * i / 3..n * (i + 1) / 3]; [1, 2].map(|k| p.iter().map(|c| c[k]).sum::<f64>() / p.len() as f64) };
    ([0.05, 0.25, 0.5, 0.75, 0.95].iter().map(|p| l[(n as f64 * p) as usize][0]).collect(), (0..3).map(third).collect())
}
fn far(a: &(Vec<f64>, Vec<[f64; 2]>), b: &(Vec<f64>, Vec<[f64; 2]>)) -> (f64, f64) {
    (a.0.iter().zip(&b.0).map(|(x, y)| (x - y).abs()).sum::<f64>() / 5., a.1.iter().zip(&b.1).map(|(x, y)| (x[0] - y[0]).hypot(x[1] - y[1])).sum::<f64>() / 3.)
}
/// Teal shadows, orange highlights, more contrast, lifted black.
fn styled(p: Picture, file: &Path) {
    p.render(1.2, 0.85).each(|_, _, c| {
        let k = enc((0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).clamp(0., 1.));
        let t = [[0.7, 1.03, 1.25], [1.2, 0.98, 0.72]];
        std::array::from_fn(|i| c[i] * (t[0][i] + (t[1][i] - t[0][i]) * k) + 0.008)
    }).save(file, false);
}

#[test]
fn takes_a_look_and_leaves_each_shots_own_values() {
    let d = tempfile::tempdir().unwrap();
    let still = d.path().join("reference.png");
    let film = d.path().join("reference.mkv");
    styled(room(50), &film);
    ffmpeg(&["-i", film.to_str().unwrap(), "-frames:v", "1"], &still);
    let a = room(60).save(&d.path().join("a.mkv"), false);
    let b = room(61).camera([1.; 3], -0.6).save(&d.path().join("b.mkv"), false);
    let own = [json!({"exposure": 0, "contrast": 0, "temperature": 0, "tint": 0, "saturation": 0, "look": "neutral"}), json!({"exposure": 0.5, "contrast": 0.12, "temperature": -0.1, "tint": 0, "saturation": 0.1, "look": "neutral"})];
    let out = d.path().join("o");
    let r = job("look", &out, json!({"reference": still, "strength": 1, "shots": [{"file": a, "grade": own[0]}, {"file": b, "grade": own[1]}, {"file": b, "locked": true, "grade": own[1]}]}));
    assert!(r["look"]["grade"].is_object(), "{r}");
    println!("recipe {}\nsliders {} difference {}", r["look"]["recipe"], r["look"]["grade"], r["look"]["slider_difference"]);
    let goal = scopes(&graded(&film, 0.3, None, None));
    let cube = out.join("look.cube");
    let mut pool = [Vec::new(), Vec::new()];
    for (i, f) in [&a, &b].into_iter().enumerate() {
        let s = &r["shots"][i];
        for (k, v) in own[i].as_object().unwrap() {
            assert!(s["grade"][k] == *v || s["grade"][k].as_f64() == v.as_f64(), "{k}: {s}");
        }
        let v = play(f, 0.3, &[(Some(&own[i]), None), (Some(&own[i]), Some(cube.clone())), (Some(&s["one_grade"]), None), (Some(&r["look"]["grade"]), None)]);
        let m: Vec<(f64, f64)> = v.iter().map(|p| far(&scopes(p), &goal)).collect();
        println!("shot {i}: lightness off {:.2} -> {:.2}, color off {:.2} -> {:.2}; one set of sliders {:.2} and {:.2}", m[0].0, m[1].0, m[0].1, m[1].1, m[2].0, m[2].1);
        pool[0].extend_from_slice(&v[0]);
        pool[1].extend_from_slice(&v[1]);
        // The one file is also what "one_grade" imitates.
        let gap = difference(&v[1][..20_000], &v[2][..20_000]);
        println!("  one set of sliders differs from sliders plus file by {gap:.2}");
    }
    // One look serves both shots, so it is their scopes together that should reach the reference.
    let [before, after] = pool.map(|p| far(&scopes(&p), &goal));
    println!("both shots: lightness off {:.2} -> {:.2}, color off {:.2} -> {:.2}", before.0, after.0, before.1, after.1);
    assert!(after.0 + after.1 < 0.6 * (before.0 + before.1), "{before:?} {after:?}");
    let locked = &r["shots"][2];
    assert!(locked["lut"].is_null() && locked["one_grade"].is_null() && locked["grade"]["exposure"] == 0.5);
    let ramp: Vec<f64> = std::fs::read_to_string(&cube).unwrap().lines().skip(4).step_by(1 + 33 + 33 * 33).map(|l| l.split(' ').map(|v| v.parse::<f64>().unwrap()).zip([0.2126, 0.7152, 0.0722]).map(|(a, b)| a * b).sum()).collect();
    println!("gray scale {ramp:.3?}");
    assert_eq!(ramp.len(), 33);
    assert!(ramp.windows(2).all(|w| w[1] > w[0]) && ramp[0] < 0.12 && ramp[32] > 0.9);
}

#[test]
fn a_plain_reference_changes_little_and_strength_scales() {
    let d = tempfile::tempdir().unwrap();
    let a = room(60).save(&d.path().join("a.mkv"), false);
    let same = job("look", &d.path().join("same"), json!({"reference": a, "file": a, "preview": true}));
    let miss = |r: &serde_json::Value| difference(&graded(&a, 0.3, None, None)[..20_000], &graded(&a, 0.3, None, r["look"]["lut"]["file"].as_str().map(|_| std::path::PathBuf::from(r["at"].as_str().unwrap()).join("look.cube")))[..20_000]);
    let at = |name: &str, mut r: serde_json::Value| { r["at"] = json!(d.path().join(name)); r };
    let same = at("same", same);
    println!("look of the shot itself moves it by {:.2}", miss(&same));
    assert!(miss(&same) < 0.6, "{same}");
    assert!(d.path().join("same").join(same["shots"][0]["preview"].as_str().unwrap()).is_file());
    assert!(!d.path().join("same/shot-001-preview.cube").exists());
    let film = d.path().join("reference.mkv");
    styled(room(50), &film);
    let sizes: Vec<f64> = [0., 0.5, 1.].into_iter().map(|s| { let n = format!("s{s}"); let r = job("look", &d.path().join(&n), json!({"reference": {"file": film}, "file": a, "strength": s})); miss(&at(&n, r)) }).collect();
    println!("strength 0, 0.5 and 1 move the picture by {sizes:.2?}");
    assert!(sizes[0] < 0.2 && sizes[1] > 0.3 * sizes[2] && sizes[1] < 0.75 * sizes[2]);
    // No shot yet: a look can still be made and saved.
    let r = job("look", &d.path().join("alone"), json!({"reference": film}));
    assert!(r["look"]["lut"]["file"] == "look.cube" && r["shots"].as_array().unwrap().is_empty(), "{r}");
    for (c, say) in [(json!({"file": a}), "reference"), (json!({"reference": a, "prompt": "warm"}), "Unknown setting"), (json!({"reference": a, "lut": "alone"}), "after each shot")] {
        let r = job("look", &d.path().join(say), c);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(say)), "{r}");
    }
}

#[test]
fn a_look_uses_or_refuses_manual_sliders() {
    let d = tempfile::tempdir().unwrap();
    let a = room(60).save(&d.path().join("a.mkv"), false);
    let r = job("look", &d.path().join("o"), json!({"reference": a, "shots": [{"file": a, "manual": {"temperature": 0.9}}]}));
    println!("{}", r["shots"][0]);
    assert!(r["error"].is_string() || r["shots"][0]["grade"]["temperature"] == 0.9);
}

/// A shot hands over its sliders and the file its own correction came with. The look goes over both.
#[test]
fn a_look_does_not_undo_an_automatic_correction() {
    let d = tempfile::tempdir().unwrap();
    let good = room(70).chart(AREA).save(&d.path().join("good.mkv"), false);
    let lamp = room(70).chart(AREA).camera([1.9, 1., 0.4], -1.).save(&d.path().join("lamp.mkv"), false);
    let auto = d.path().join("auto");
    let s = job("auto_color", &auto, json!({"file": lamp, "chart": AREA}))["shots"][0].clone();
    // The reference is what the shots already look like, so the look has nothing to add.
    let out = d.path().join("look");
    let list = [json!({"file": good}), json!({"file": good}), json!({"file": good}), json!({"file": lamp, "grade": s["grade"], "lut": {"file": cube_of(&auto, &s), "use": s["lut"]["use"]}})];
    let r = job("look", &out, json!({"reference": good, "strength": 1, "shots": list}));
    let t = &r["shots"][3];
    let v = play(&lamp, 0.3, &[(Some(&s["grade"]), cube_of(&auto, &s)), (Some(&t["grade"]), cube_of(&out, t))]);
    let [before, after] = [0, 1].map(|i| difference(&patches(&v[i], AREA), &truth()));
    println!("lamp shot: corrected {before:.2}, after a neutral look {after:.2}, {} {}", t["warnings"], r["warnings"]);
    assert!(after < before + 1.);
}

/// Whatever a shot already has comes back with it: locked, with no look file, and as one file.
#[test]
fn a_shots_own_file_is_never_lost() {
    let d = tempfile::tempdir().unwrap();
    let a = room(60).save(&d.path().join("a.mkv"), false);
    let own = d.path().join("own.cube");
    // Swaps red and blue, so that a lost file is easy to see.
    let swap: String = (0..8).map(|i| format!("{} {} {}\n", i >> 2, i >> 1 & 1, i & 1)).collect();
    std::fs::write(&own, format!("# swapped\nTITLE \"x\"\nLUT_3D_SIZE 2\n\n{swap}")).unwrap();
    let lut = |how: &str| json!({"file": own, "use": how});
    let grade = json!({"exposure": 0.4, "look": "warm"});
    let mine = json!([{"file": a, "grade": grade, "lut": lut("after_sliders")}, {"file": a, "grade": grade, "lut": lut("alone")}, {"file": a, "grade": grade, "lut": lut("alone"), "locked": true}]);
    let out = d.path().join("o");
    let r = job("look", &out, json!({"reference": a, "strength": 0, "shots": mine, "preview": true}));
    println!("{r}");
    assert_eq!((&r["shots"][0]["lut"]["use"], &r["shots"][1]["lut"]["use"]), (&json!("after_sliders"), &json!("alone")));
    assert_eq!(r["shots"][2]["lut"], lut("alone"));
    assert!((0..3).all(|i| r["shots"][i]["grade"]["look"] == "warm" && r["shots"][i]["grade"]["exposure"] == 0.4));
    // At strength 0 the joined file has to do exactly what the shot's own file did.
    for i in 0..2 {
        let v = play(&a, 0.3, &[(None, Some(own.clone())), (None, cube_of(&out, &r["shots"][i]))]);
        let gap = difference(&v[0][..20_000], &v[1][..20_000]);
        println!("joined file {i} differs from the shot's own by {gap:.3}");
        assert!(gap < 0.05);
    }
    let r = job("look", &d.path().join("none"), json!({"reference": a, "shots": mine, "lut": "none"}));
    assert_eq!(r["shots"][0]["lut"], lut("after_sliders"));
    // A reference counts as it looks, file and all.
    let to = |name: &str, own: Value| job("match_color", &d.path().join(name), json!({"reference": {"file": a, "lut": own}, "shots": [{"file": a}, mine[2]]}));
    let (plain, r) = (to("p", Value::Null), to("m", lut("alone")));
    let far = |r: &Value| r["shots"][0]["measured"]["distance_before"].as_f64().unwrap_or_else(|| panic!("{r}"));
    println!("distance to itself {}, to itself with red and blue swapped {}", far(&plain), far(&r));
    assert!(far(&plain) < 0.05 && far(&r) > 0.5);
    assert_eq!(r["shots"][1]["lut"], lut("alone"));
    std::fs::write(d.path().join("bad.cube"), "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
    for (i, (bad, say)) in [(json!("own.cube"), "needs its file"), (json!({"file": "own.cube", "use": "alone"}), "full path"), (json!({"file": d.path().join("bad.cube"), "use": "alone"}), "cannot be read"), (json!({"file": d.path().join("gone.cube"), "use": "alone"}), "cannot be found")].into_iter().enumerate() {
        let r = job("look", &d.path().join(format!("b{i}")), json!({"reference": a, "shots": [{"file": a, "lut": bad}]}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains(say)), "{r}");
    }
}

/// The sliders of an automatic correction without its color file are only half of it.
#[test]
fn sliders_without_their_color_file_are_pointed_out() {
    let d = tempfile::tempdir().unwrap();
    let good = room(70).save(&d.path().join("good.mkv"), false);
    let lamp = room(70).chart(AREA).camera([1.9, 1., 0.4], -1.).save(&d.path().join("lamp.mkv"), false);
    let auto = d.path().join("auto");
    let s = job("auto_color", &auto, json!({"file": lamp, "chart": AREA}))["shots"][0].clone();
    let file = json!({"file": cube_of(&auto, &s).unwrap(), "use": s["lut"]["use"]});
    let says = |list: &Value| list.as_array().unwrap().iter().any(|w| w["code"] == "color_file_not_given");
    for lut in ["after_sliders", "none"] {
        let r = job("look", &d.path().join(lut), json!({"reference": good, "lut": lut, "shots": [
            {"file": lamp, "grade": s["grade"]}, {"file": lamp, "grade": s["grade"], "locked": true},
            {"file": lamp, "grade": s["grade"], "lut": file}, {"file": lamp, "grade": s["grade"], "lut": null},
            {"file": lamp}, {"file": lamp, "grade": neutral()}, {"file": lamp, "manual": {"exposure": 0.2}}]}));
        let said: Vec<bool> = r["shots"].as_array().unwrap_or_else(|| panic!("{r}")).iter().map(|s| says(&s["warnings"])).collect();
        assert_eq!(said, [true, true, false, false, false, false, false], "{r}");
        assert!(!says(&r["warnings"]));
    }
    // A reference loses its look in the same way.
    for preset in ["look", "match_color"] {
        for (name, lut) in [("without", None), ("with", Some(&file))] {
            let mut reference = json!({"file": lamp, "grade": s["grade"]});
            if let Some(lut) = lut { reference["lut"] = lut.clone(); }
            let r = job(preset, &d.path().join(format!("{preset} {name}")), json!({"reference": reference, "shots": [{"file": good}]}));
            assert_eq!(says(&r["warnings"]), lut.is_none(), "{r}");
        }
    }
}
