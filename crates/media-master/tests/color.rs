mod common;
use common::{*, Space::*};
use serde_json::json;

/// Grays, skin, pure colors and saturated mixes, in nits.
fn patch_set(top: f64) -> Vec<V3> {
    let mut v: Vec<V3> = [0., 0.001, 0.02, 0.18, 0.5, 1.].iter().map(|g| [g * top; 3]).collect();
    v.extend([[0.6, 0.35, 0.25], [0.25, 0.13, 0.09], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [0.7, 0.05, 0.4], [0.05, 0.5, 0.45], [0.9, 0.8, 0.1]].map(|c| c.map(|v| v * top)));
    v
}

#[test]
fn published_anchor_values() {
    // The checker itself first: ST 2084 and BT.2408 print 100, 203 and 1000 nits as 51%, 58% and 75% PQ, and HLG 75% as 203 nits.
    for (nits, share) in [(100., 0.508), (203., 0.581), (1000., 0.752), (10000., 1.)] { assert!((pq(nits) - share).abs() < 0.0006, "{nits} {}", pq(nits)) }
    assert!((light(S2020Hlg, [0.75; 3])[0] - 203.).abs() < 1.);
    // BT.2087 prints this matrix for BT.709 to BT.2020.
    let red = move_light(S709, S2020Pq, [1., 0., 0.]);
    for (a, b) in red.iter().zip([0.6274, 0.0691, 0.0164]) { assert!((a - b).abs() < 1e-4) }
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("white.mkv");
    chart(&src, S709, "24", &vec![vec![[203.; 3]]; 3], &[]);
    for (color, space, want) in [("bt2020-pq", S2020Pq, 0.5807), ("bt2020-hlg", S2020Hlg, 0.75)] {
        let r = good("master", &d.path().join(color), json!({"file": src, "color": color, "format": "prores-4444"}));
        let c = patches(&path(&r["output"]), 1, 1, "yuv444p12le", 1)[0];
        let e = uncode(space, c, 12);
        println!("BT.709 white in {color}: {e:?}");
        assert!(e.iter().all(|v| (v - want).abs() < 0.001), "{e:?}");
        assert_eq!(r["picture"]["mastering_display"]["origin"], "assumed");
    }
}

#[test]
fn every_conversion_matches_a_separate_calculation() {
    let d = tempfile::tempdir().unwrap();
    let mut worst = 0f64;
    for (from, to, name, top) in [
        (S709, S2020Pq, "bt2020-pq", 203.), (S709, S2020Hlg, "bt2020-hlg", 203.), (S709, S2020Sdr, "bt2020-sdr", 203.), (S709, DisplayP3, "display-p3", 203.),
        (S709, P3Pq, "p3-d65-pq", 203.), (P3Pq, S2020Pq, "bt2020-pq", 1000.), (P3Pq, S2020Hlg, "bt2020-hlg", 1000.), (DisplayP3, S2020Pq, "bt2020-pq", 203.),
        (S2020Hlg, S2020Pq, "bt2020-pq", 1000.), (S2020Pq, S2020Hlg, "bt2020-hlg", 1000.), (S2020Pq, S2020Pq, "bt2020-pq", 4000.), (S2020Hlg, S2020Hlg, "keep", 1000.),
    ] {
        let set = patch_set(top);
        let src = d.path().join(format!("{from:?}{to:?}.mkv"));
        chart(&src, from, "24", &vec![set.clone(); 2], &[]);
        let r = good("master", &d.path().join(format!("{from:?}-{to:?}")), json!({"file": src, "color": name, "format": "prores-4444"}));
        assert_eq!(r["conversion"]["changed"], from != to);
        let got = patches(&path(&r["output"]), 1, set.len(), "yuv444p12le", 1);
        // ProRes itself loses a little, so the right answer goes through the same encoder as a yardstick.
        let (ideal, coded) = (d.path().join("ideal.mkv"), d.path().join("ideal.mov"));
        chart(&ideal, to, "24", &vec![set.iter().map(|p| shown(from, to, *p)).collect(); 2], &[]);
        ffmpeg(&["-i", ideal.to_str().unwrap(), "-vf", "zscale,format=yuv444p10le", "-c:v", "prores_ks", "-profile:v", "4"], &coded);
        let yardstick = patches(&coded, 1, set.len(), "yuv444p12le", 1);
        let (mut most, mut codec) = (0f64, 0f64);
        for ((p, g), y) in set.iter().zip(&got).zip(&yardstick) {
            // One 10-bit step is 4 of these codes.
            let want = codes(to, signal(to, shown(from, to, *p)), 12);
            let off = |a: &V3, b: &V3| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0., f64::max) / 4.;
            (most, codec) = (most.max(off(&want, g)), codec.max(off(&want, y)));
            assert!(off(g, y) <= 1.01, "{from:?} to {to:?}: {p:?} should be {y:?}, got {g:?}");
        }
        assert!(most <= codec + 1.01);
        // DPX loses nothing, so here only rounding is allowed.
        let r = good("master", &d.path().join(format!("{from:?}-{to:?}-dpx")), json!({"file": src, "color": name, "format": "dpx"}));
        let b = std::fs::read(path(&r["output"]).join("master.0000001.dpx")).unwrap();
        let mut exact = 0f64;
        for (i, p) in set.iter().enumerate() {
            let at = 2048 + (W * H / 2 + (2 * i + 1) * W / set.len() / 2) * 4;
            let word = u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
            for (g, w) in [word >> 22, word >> 12 & 1023, word >> 2 & 1023].iter().zip(signal(to, shown(from, to, *p))) {
                exact = exact.max((*g as f64 - w.clamp(0., 1.) * 1023.).abs());
            }
        }
        println!("{from:?} to {to:?}: DPX off by {exact:.2} of a 10-bit step at most, ProRes by {most:.2} (the right answer through ProRes: {codec:.2})");
        if exact > worst { worst = exact }
        assert!(exact < 1., "{exact}");
    }
    println!("worst of all in DPX {worst:.2}");
}

#[test]
fn standard_picture_survives_a_trip_through_hdr() {
    let d = tempfile::tempdir().unwrap();
    let (src, set) = (d.path().join("a.mkv"), patch_set(203.));
    chart(&src, S709, "24", &vec![set.clone(); 2], &[]);
    let start = patches(&src, 0, set.len(), "yuv444p16le", 1);
    for middle in ["bt2020-pq", "bt2020-hlg"] {
        let a = good("master", &d.path().join(format!("{middle}1")), json!({"file": src, "color": middle, "format": "prores-4444"}));
        let b = good("master", &d.path().join(format!("{middle}2")), json!({"file": a["output"], "color": "bt709", "format": "prores-4444"}));
        let end = patches(&path(&b["output"]), 0, set.len(), "yuv444p12le", 1);
        // Grays and skin are judged in code steps. Pure colors hold channels near zero, where one
        // tiny step of light is many steps of signal, so all patches are judged by eye distance.
        let off = start.iter().zip(&end).take(8).flat_map(|(a, b)| (0..3).map(move |i| (a[i] / 64. - b[i] / 4.).abs())).fold(0., f64::max);
        let eye = set.iter().zip(&end).map(|(p, g)| distance(lab(S709, *p, 203.), lab(S709, light(S709, uncode(S709, *g, 12)), 203.))).fold(0., f64::max);
        println!("BT.709 through {middle} and back: grays and skin off by {off:.2} 10-bit steps, all patches by Lab distance {eye:.2}, highlights {}", b["conversion"]["highlights"]);
        assert!(off < 3. && eye < 1.5, "{off} {eye}");
    }
}

#[test]
fn tone_mapping_keeps_skin_and_highlight_steps() {
    let d = tempfile::tempdir().unwrap();
    // Six skin tones as BT.709 light under a 203-nit white, moved into BT.2020, then a gray ramp and colored lights.
    let skin: Vec<V3> = [[0.60, 0.36, 0.27], [0.45, 0.25, 0.17], [0.31, 0.16, 0.10], [0.20, 0.10, 0.06], [0.10, 0.05, 0.03], [0.045, 0.024, 0.017]].map(|c| c.map(|v| v * 203. * 0.8)).to_vec();
    let mut set: Vec<V3> = skin.iter().map(|s| move_light(S709, S2020Pq, *s)).collect();
    let ramp = [100., 203., 300., 500., 800., 1200., 2000., 3000., 4000.];
    set.extend(ramp.map(|n| [n; 3]));
    let (sunset, neon) = ([1500., 500., 120.], [30., 900., 60.]);
    set.extend([sunset, neon]);
    let src = d.path().join("hdr.mkv");
    chart(&src, S2020Pq, "24", &vec![set.clone(); 2], &[]);
    let r = good("master", &d.path().join("sdr"), json!({"file": src, "color": "bt709", "format": "prores-4444"}));
    let got: Vec<V3> = patches(&path(&r["output"]), 1, set.len(), "yuv444p12le", 1).iter().map(|c| uncode(S709, *c, 12)).collect();
    for (want, g) in skin.iter().zip(&got) {
        let de = distance(lab(S709, *want, 203.), lab(S709, light(S709, *g), 203.));
        println!("skin {want:.0?}: Lab distance {de:.2}");
        assert!(de < 1., "{de}");
    }
    let steps: Vec<f64> = got[6..15].iter().map(|g| g[1]).collect();
    println!("gray ramp {ramp:?} nits becomes {:.1?}%", steps.iter().map(|v| v * 100.).collect::<Vec<_>>());
    assert!(steps.windows(2).all(|w| w[1] - w[0] > 4. / 876.), "highlight steps merged");
    assert!((steps[8] - 1.).abs() < 0.004 && steps[1] > 0.8, "{steps:?}");
    // The hue of a color BT.709 can hold must not turn.
    let hue = |s, n: V3| { let l = lab(s, n, 203.); l[2].atan2(l[1]).to_degrees() };
    let turn = (hue(S2020Pq, sunset.map(|v| v / 20.)) - hue(S709, light(S709, got[15]).map(|v| v / 20.))).abs();
    println!("sunset hue turned {turn:.1} degrees, neon green became {:.2?}", got[16]);
    assert!(turn < 8.);
    assert!(got.iter().flatten().all(|v| (-0.005..1.005).contains(v)), "out of range");
    // The same file with clipping loses the steps, so this test can see the difference.
    let c = good("master", &d.path().join("clip"), json!({"file": src, "color": "bt709", "format": "prores-4444", "highlights": "clip"}));
    let c = patches(&path(&c["output"]), 1, set.len(), "yuv444p12le", 1);
    assert!((c[8][0] - c[14][0]).abs() < 2.);
    // A quiet HDR picture needs no roll-off and must come through untouched.
    let calm = d.path().join("calm.mkv");
    chart(&calm, S2020Pq, "24", &vec![vec![[203.; 3], [100.; 3], [20.; 3]]; 2], &[]);
    let r = good("master", &d.path().join("calm"), json!({"file": calm, "color": "bt709", "format": "prores-4444"}));
    let g = patches(&path(&r["output"]), 0, 3, "yuv444p12le", 1);
    for (g, n) in g.iter().zip([203., 100., 20.]) { assert!((uncode(S709, *g, 12)[0] - signal(S709, [n; 3])[0]).abs() < 0.0015, "{n}") }
}

#[test]
fn light_levels_match_hand_worked_frames() {
    let d = tempfile::tempdir().unwrap();
    // Four equal patches, so each frame's average is easy: (1000 + 100 + 100 + 0) / 4 = 300, then a dim frame, then a flat 400.
    // The red patch counts by its brightest channel, not its luminance.
    let frames = vec![
        vec![[1000., 1000., 1000.], [100., 0., 0.], [100., 100., 100.], [0., 0., 0.]],
        vec![[50., 50., 50.]; 4],
        vec![[400., 400., 400.]; 4],
        vec![[1.; 3]; 4],
    ];
    let src = d.path().join("levels.mkv");
    chart(&src, S2020Pq, "24000/1001", &frames, &[]);
    let i = good("inspect", &d.path().join("i"), json!({"file": src}));
    println!("inspect {}", i["light"]);
    let near = |v: &serde_json::Value, want: f64| assert!((v.as_f64().unwrap() - want).abs() <= want * 0.002, "{v} wanted {want}");
    near(&i["light"]["max_cll_exact"], 1000.);
    near(&i["light"]["max_fall_exact"], 400.);
    assert_eq!((i["light"]["brightest_frame"].as_u64(), i["light"]["highest_average_frame"].as_u64()), (Some(0), Some(2)));
    for format in ["prores-hq", "prores-4444", "dnxhr-hqx", "hevc", "av1"] {
        let r = good("master", &d.path().join(format), json!({"file": src, "format": format, "mastering_display": {"primaries": "p3-d65", "max": 1000, "min": 0.005}}));
        let file = path(&r["output"]);
        // Read the boxes themselves: MaxCLL and MaxFALL, then primaries in G B R order, white, and light in 0.0001 nits.
        let b = atom(&file, b"clli").unwrap();
        assert_eq!((u16::from_be_bytes([b[0], b[1]]), u16::from_be_bytes([b[2], b[3]])), (1000, 400), "{format}");
        let m = atom(&file, b"mdcv").unwrap();
        let s: Vec<u16> = m[..16].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        assert_eq!(s, [13250, 34500, 7500, 3000, 34000, 16000, 15635, 16450]);
        assert_eq!((&m[16..20], &m[20..24]), (&10_000_000u32.to_be_bytes()[..], &50u32.to_be_bytes()[..]));
        let c = atom(&file, b"colr").unwrap();
        assert_eq!(&c[4..10], [0, 9, 0, 16, 0, 9], "{format}");
        println!("{format}: boxes right, decoded {} / {}, brightness error {}", r["checks"]["decoded_max_cll"], r["checks"]["decoded_max_fall"], r["checks"]["largest_frame_brightness_error"]);
    }
    // Control: a standard master must carry no HDR boxes.
    let r = good("master", &d.path().join("sdr"), json!({"file": src, "color": "bt709"}));
    assert!(atom(&path(&r["output"]), b"clli").is_none() && atom(&path(&r["output"]), b"mdcv").is_none());
    assert!(r["picture"]["light"].is_null());
    // The new peak must be the one that is written when highlights are lowered.
    let r = good("master", &d.path().join("600"), json!({"file": src, "format": "hevc", "max_nits": 600}));
    assert_eq!(r["picture"]["light"]["max_cll"], 600);
    assert_eq!(u16::from_be_bytes(atom(&path(&r["output"]), b"clli").unwrap()[..2].try_into().unwrap()), 600);
}
