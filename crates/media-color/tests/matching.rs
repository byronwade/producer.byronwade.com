mod common;
use common::*;
use serde_json::{json, Value};

const CAMERAS: [(&str, Rgb, f64, f64, f64); 5] = [
    ("same camera", [1.; 3], 0., 1., 1.), ("warmer", [1.35, 1., 0.65], 0., 1., 1.), ("cooler, 1 under", [0.75, 1., 1.3], -1., 1., 1.),
    ("greener, flat", [0.88, 1.08, 0.9], 0.3, 0.8, 0.8), ("contrasty, strong", [1.1, 1., 0.9], -0.3, 1.2, 1.25),
];

/// Two cameras film one chart from different places. Both charts are marked.
#[test]
fn matches_by_a_marked_chart() {
    let d = tempfile::tempdir().unwrap();
    let other = [0.5, 0.45, 0.36, 0.45];
    let a = room(70).chart(AREA).save(&d.path().join("a.mkv"), false);
    let shots: Vec<_> = CAMERAS.iter().enumerate().map(|(i, c)| {
        room(70).view(0.2, 0.1, 0.7, true).chart(other).camera(c.1, c.2).render(c.3, c.4).save(&d.path().join(format!("{i}.mkv")), false)
    }).collect();
    let list: Vec<_> = shots.iter().map(|f| json!({"file": f, "chart": other})).collect();
    let r = job("match_color", &d.path().join("o"), json!({"reference": {"file": a, "chart": AREA}, "shots": list}));
    let goal = patches(&graded(&a, 0.3, None, None), AREA);
    for (i, f) in shots.iter().enumerate() {
        let s = &r["shots"][i];
        assert!(s.is_object(), "{r}");
        let p = three(f, &d.path().join("o"), s, other);
        let v = [0, 1, 2].map(|k| difference(&p[k], &goal));
        // The last camera pushes some patches to an empty channel, which nothing can bring back.
        let whole: Vec<usize> = (0..24).filter(|k| p[0][*k].iter().all(|c| (0.012..0.985).contains(c))).collect();
        let kept = |k: usize| difference(&whole.iter().map(|i| p[k][*i]).collect::<Vec<_>>(), &whole.iter().map(|i| goal[*i]).collect::<Vec<_>>());
        println!("chart match {:18} {:5.2} -> sliders {:5.2} -> with file {:5.2} | {} patches that kept their color {:5.2} -> {:5.2} {:?}", CAMERAS[i].0, v[0], v[1], v[2], whole.len(), kept(0), kept(2), codes(s));
        assert!(kept(2) < 0.7 + kept(0) * 0.12 && v[2] < 0.35 * v[0].max(1.), "{}", CAMERAS[i].0);
    }
}

/// No chart is in the shots that are matched. The result is then judged on a separate chart
/// clip from the same camera, which the job never sees.
#[test]
fn matches_other_angles_without_a_chart() {
    let d = tempfile::tempdir().unwrap();
    let (mut sum, mut from) = (0., 0.);
    for seed in [92, 93] {
        let a = room(seed).view(0., 0., 0.8, false).save(&d.path().join(format!("a{seed}.mkv")), false);
        let make = |c: &(&str, Rgb, f64, f64, f64), p: Picture, name: String| p.camera(c.1, c.2).render(c.3, c.4).save(&d.path().join(name), false);
        let shots: Vec<_> = CAMERAS.iter().enumerate().map(|(i, c)| make(c, room(seed).view(0.2, 0.15, 0.8, true), format!("s{seed}{i}.mkv"))).collect();
        let charts: Vec<_> = CAMERAS.iter().enumerate().map(|(i, c)| make(c, room(1).chart(AREA), format!("c{seed}{i}.mkv"))).collect();
        let out = d.path().join(format!("o{seed}"));
        let list: Vec<_> = shots.iter().map(|f| json!({"file": f})).collect();
        let r = job("match_color", &out, json!({"reference": {"file": a}, "shots": list}));
        for (i, f) in charts.iter().enumerate() {
            let s = &r["shots"][i];
            assert!(s.is_object(), "{r}");
            let v = three(f, &out, s, AREA).map(|p| difference(&p, &truth()));
            println!("angle {seed} {:18} {:5.2} -> sliders {:5.2} -> with file {:5.2} | distance {} shared {} {:?}", CAMERAS[i].0, v[0], v[1], v[2], s["measured"]["distance_before"], s["measured"]["shared_colors"], codes(s));
            if i == 0 { assert!(v[2] < 2.5, "a shot that already matched was moved by {}", v[2]); } else { sum += v[2]; from += v[0]; }
        }
    }
    println!("angles on average {:.2} -> {:.2}", from / 8., sum / 8.);
    assert!(sum < from * 0.45);
}

#[test]
fn intended_light_survives_a_match() {
    let d = tempfile::tempdir().unwrap();
    let plain = room(90).save(&d.path().join("plain.mkv"), false);
    let low_sun = sunset(91).save(&d.path().join("sun.mkv"), false);
    let r = job("match_color", &d.path().join("a"), json!({"reference": {"file": plain}, "file": low_sun}));
    let s = &r["shots"][0];
    println!("sunset to plain: {} {:?} shared {}", s["grade"], codes(s), s["measured"]["shared_colors"]);
    assert!(codes(s).contains(&"different_light".into()), "{r}");
    assert!(["temperature", "tint"].iter().all(|k| s["grade"][*k].as_f64().unwrap().abs() < 0.06), "{r}");
    let r = job("match_color", &d.path().join("b"), json!({"reference": {"file": plain}, "file": low_sun, "cast": "match"}));
    assert!(!codes(&r["shots"][0]).contains(&"different_light".into()));
    // A warm reference stays warm: the other shot goes to it, not to neutral.
    let warm = room(90).camera([1.35, 1., 0.65], 0.).save(&d.path().join("warm.mkv"), false);
    let r = job("match_color", &d.path().join("c"), json!({"reference": {"file": warm}, "file": plain}));
    let s = &r["shots"][0];
    let mean = |v: Vec<Rgb>| v.iter().fold([0.; 3], |s, c| std::array::from_fn(|i| s[i] + c[i] / v.len() as f64));
    let (goal, got) = (mean(graded(&warm, 0.3, None, None)), mean(graded(&plain, 0.3, Some(&s["grade"]), cube_of(&d.path().join("c"), s))));
    println!("plain to warm: average {goal:.3?}, got {got:.3?}, {}", s["grade"]);
    assert!(goal.iter().zip(got).all(|(a, b)| (a - b).abs() < 0.02));
}

#[test]
fn respects_locks_parts_and_the_references_own_grade() {
    let d = tempfile::tempdir().unwrap();
    let a = room(95).save(&d.path().join("a.mkv"), false);
    let b = room(95).camera([1.35, 1., 0.65], -0.7).save(&d.path().join("b.mkv"), false);
    let own = json!({"temperature": 0.4, "saturation": -0.2});
    let r = job("match_color", &d.path().join("o"), json!({"reference": {"file": a}, "shots": [{"file": b, "locked": true, "grade": own}, {"file": a}, {"file": b, "manual": {"saturation": 0.25}}]}));
    assert_eq!((&r["shots"][0]["grade"]["temperature"], &r["shots"][0]["grade"]["saturation"]), (&json!(0.4), &json!(-0.2)));
    let still = ["exposure", "contrast", "temperature", "tint", "saturation"].map(|k| r["shots"][1]["grade"][k].as_f64().unwrap());
    println!("a shot matched to itself: {still:?}");
    assert!(still.iter().all(|v| v.abs() <= 0.05), "{still:?}");
    assert_eq!(r["shots"][2]["grade"]["saturation"], 0.25);
    let r = job("match_color", &d.path().join("p"), json!({"reference": {"file": a}, "file": b, "match": ["exposure"]}));
    let g = &r["shots"][0]["grade"];
    println!("exposure only: {g}");
    assert!(g["temperature"].as_f64().unwrap().abs() < 0.04 && g["exposure"].as_f64().unwrap() > 0.3, "{r}");
    // The reference's own grade is part of how it looks.
    let r = job("match_color", &d.path().join("q"), json!({"reference": {"file": a, "grade": {"temperature": 0.5}}, "file": a}));
    println!("to a graded reference: {}", r["shots"][0]["grade"]);
    assert!((r["shots"][0]["grade"]["temperature"].as_f64().unwrap() - 0.5).abs() < 0.12, "{r}");
    for (c, say) in [(json!({"file": a}), "reference"), (json!({"file": a, "reference": {"file": a}, "match": ["mood"]}), "match can hold"), (json!({"file": a, "reference": {"file": d.path().join("x.mkv")}}), "Reference:")] {
        let r = job("match_color", &d.path().join(say.replace(":", "")), c);
        assert!(r["error"].as_str().is_some_and(|e| e.contains(say)), "{r}");
    }
}

/// Marking the charts must not switch off the choice of what to match.
#[test]
fn match_parts_are_respected_with_charts() {
    let d = tempfile::tempdir().unwrap();
    let a = room(70).chart(AREA).save(&d.path().join("a.mkv"), false);
    let b = room(70).chart(AREA).camera([1.35, 1., 0.65], -0.7).save(&d.path().join("b.mkv"), false);
    let run = |name: &str, parts: Value, chart: Value| job("match_color", &d.path().join(name), json!({"reference": {"file": a, "chart": chart}, "file": b, "chart": chart, "match": parts}))["shots"][0].clone();
    let control = run("control", json!(["exposure"]), Value::Null);
    let marked = run("marked", json!(["exposure"]), json!(AREA));
    let nothing = run("nothing", json!([]), json!(AREA));
    println!("control {}\nmarked {}\nnothing asked {}", control["grade"], marked["grade"], nothing["grade"]);
    assert!(slider(&control, "temperature").abs() < 0.04);
    assert!(slider(&marked, "temperature").abs() < 0.04, "only exposure was asked for");
    assert!(SLIDERS.iter().all(|k| slider(&nothing, k) == 0.), "nothing was asked for");
}

/// Four stops are beyond the sliders. Sliders plus file still have to agree with one file.
#[test]
fn both_ways_of_delivering_agree_on_a_very_large_change() {
    let d = tempfile::tempdir().unwrap();
    let good = room(95).save(&d.path().join("good.mkv"), false);
    let dark = room(95).camera([1., 1., 1.], -4.).save(&d.path().join("dark.mkv"), false);
    let run = |how: &str| {
        let out = d.path().join(how);
        let r = job("match_color", &out, json!({"reference": {"file": good}, "shots": [{"file": dark}], "match": ["exposure"], "lut": how}));
        let s = r["shots"][0].clone();
        println!("{how}: {} {:?}", s["grade"], codes(&s));
        let grade = if how == "alone" { None } else { Some(&s["grade"]) };
        graded(&dark, 0.3, grade, cube_of(&out, &s))
    };
    let gap = difference(&run("after_sliders"), &run("alone"));
    println!("apart by {gap:.2}");
    assert!(gap < 0.7);
}
