mod common;
use common::*;
use serde_json::{json, Value};
use std::{f64::consts::{PI, TAU}, path::Path};

/// One spoken sound: consonant, vowel and the vowel's length in seconds.
type Say = (char, char, f64);
enum Part { Word(Vec<Say>), Pause(f64), Breath(f64) }
use Part::*;

struct Spoken { x: Vec<f32>, vowels: Vec<f64>, breaths: Vec<(f64, f64)> }

/// A buzz through four throat resonances, with hisses, bursts and hums for consonants. Original and exact, if robotic.
fn speak(parts: &[Part], pitch: f64, throat: f64, pace: f64, seed: u64) -> Spoken {
    let r = RATE as f64;
    let mut s = Spoken { x: vec![], vowels: vec![], breaths: vec![] };
    let mut dice = Dice(seed);
    let mut phase = 0f64;
    let hiss = |s: &mut Spoken, dice: &mut Dice, long: f64, low: f64, high: f64, size: f32| {
        let (a, b) = ((-std::f64::consts::TAU * high / r).exp() as f32, (-std::f64::consts::TAU * low / r).exp() as f32);
        let (mut l1, mut l2, mut h) = (0f32, 0f32, 0f32);
        let n = (long * r) as usize;
        for i in 0..n {
            l1 = l1 * a + dice.next() * (1. - a); l2 = l2 * a + l1 * (1. - a); h = h * b + l2 * (1. - b);
            let edge = ((i.min(n - i) as f32) / (0.012 * r as f32)).min(1.);
            s.x.push((l2 - h) * size * edge);
        }
    };
    let mut voice = |s: &mut Spoken, long: f64, f: [f64; 4], size: f64| {
        let n = (long * r) as usize;
        let mut z = [[0f64; 2]; 4];
        for i in 0..n {
            let t = s.x.len() as f64 / r;
            phase += pitch * (1. + 0.06 * (t * 3.1).sin()) / r;
            let pulse = if phase >= 1. { phase -= 1.; 1. } else { 0. };
            let mut out = 0.;
            for (k, z) in z.iter_mut().enumerate() {
                let (hz, wide) = (f[k] * throat, 70. + 35. * k as f64);
                let q = (-std::f64::consts::PI * wide / r).exp();
                let y = pulse + 2. * q * (std::f64::consts::TAU * hz / r).cos() * z[0] - q * q * z[1];
                *z = [y, z[0]];
                out += y * [1., 0.7, 0.35, 0.2][k] * if k % 2 == 0 { 1. } else { -1. };
            }
            let edge = (i as f64 / (0.012 * r)).min((n - i) as f64 / (0.02 * r)).min(1.);
            s.x.push((out * size * edge) as f32);
        }
    };
    for p in parts {
        match p {
            Pause(t) => s.x.extend(vec![0.; (t * r) as usize]),
            Breath(t) => {
                let a = s.x.len() as f64 / r;
                hiss(&mut s, &mut dice, *t, 700., 2200., 0.12);
                s.breaths.push((a, a + t));
            }
            Word(w) => for (c, v, long) in w {
                match c {
                    's' => hiss(&mut s, &mut dice, 0.09 * pace, 4500., 9000., 0.35),
                    't' => { s.x.extend(vec![0.; (0.045 * r) as usize]); hiss(&mut s, &mut dice, 0.03, 2500., 7000., 0.5) }
                    'k' => { s.x.extend(vec![0.; (0.05 * r) as usize]); hiss(&mut s, &mut dice, 0.035, 1200., 3000., 0.6) }
                    'b' => voice(&mut s, 0.05 * pace, [200., 700., 2200., 3300.], 0.004),
                    'm' | 'n' => voice(&mut s, 0.07 * pace, [260., if *c == 'm' { 1000. } else { 1500. }, 2300., 3300.], 0.008),
                    _ => voice(&mut s, 0.06 * pace, [330., if *c == 'l' { 1100. } else { 1300. }, 1900., 3000.], 0.01),
                }
                s.vowels.push(s.x.len() as f64 / r);
                let f = match v { 'a' => [730., 1150., 2450., 3400.], 'i' => [290., 2250., 3000., 3600.], 'e' => [520., 1850., 2500., 3500.], 'o' => [480., 880., 2400., 3300.], _ => [320., 800., 2250., 3250.] };
                voice(&mut s, long * pace, f, 0.045);
            },
        }
    }
    s
}

fn line(k: impl Fn(usize) -> f64, pauses: [f64; 4], breaths: bool, extra: Option<Vec<Say>>, drop: bool) -> Vec<Part> {
    let mut n = 0;
    let mut say = |c, v, long: f64| { n += 1; (c, v, long * k(n)) };
    let mut out = vec![Pause(pauses[0]), Word(vec![say('t', 'a', 0.13), say('s', 'i', 0.12), say('m', 'o', 0.18)]), Pause(pauses[1])];
    if breaths { out.extend([Breath(0.32), Pause(0.06)]) }
    let mut middle = vec![say('k', 'a', 0.12), say('n', 'e', 0.14), say('l', 'u', 0.11), say('s', 'o', 0.2)];
    if drop { middle.remove(1); }
    out.push(Word(middle));
    if let Some(e) = extra { out.extend([Pause(0.12), Word(e)]) }
    out.extend([Pause(pauses[2]), Word(vec![say('b', 'a', 0.14), say('r', 'i', 0.12), say('t', 'e', 0.13), say('m', 'a', 0.22)]), Pause(pauses[3])]);
    out
}
fn uneven(seed: u64, by: f64) -> impl Fn(usize) -> f64 {
    move |n| 1. + by * Dice(seed * 7919 + n as u64 * 104729).next_after() as f64
}
trait After { fn next_after(self) -> f32; }
impl After for Dice { fn next_after(mut self) -> f32 { for _ in 0..5 { self.next(); } self.next() } }

fn noise(x: &mut [f32], level: f32, seed: u64) {
    let (mut dice, mut l) = (Dice(seed), 0f32);
    for v in x { l = l * 0.7 + dice.next() * 0.3; *v += l * level }
}
/// The replacement carries faint clicks on a second channel, so the test can see where each moment really went.
fn marked(file: &Path, s: &Spoken) {
    let mut marks = vec![0f32; s.x.len()];
    for v in &s.vowels { marks[(v * RATE as f64) as usize] = 0.02 }
    save(file, &[s.x.clone(), marks]);
}
/// Output times of the clicks, in order: the middle of each group, since stretching may spread one over two pieces.
fn clicks(x: &[f32]) -> Vec<f64> {
    let mut out: Vec<(f64, f64, usize)> = vec![];
    for (i, v) in x.iter().enumerate().filter(|(_, v)| **v > 0.0015) {
        match out.last_mut() {
            Some(g) if i - g.2 < RATE / 30 => *g = (g.0 + *v as f64 * i as f64, g.1 + *v as f64, i),
            _ => out.push((*v as f64 * i as f64, *v as f64, i)),
        }
    }
    out.iter().map(|g| g.0 / g.1 / RATE as f64).collect()
}
fn pitch(x: &[f32], at: f64) -> f64 {
    let a = (at * RATE as f64) as usize;
    let n = RATE / 25;
    let score = |lag: usize| {
        let (p, q) = (&x[a..a + n], &x[a + lag..a + lag + n]);
        p.iter().zip(q).map(|(a, b)| (a * b) as f64).sum::<f64>() / rms(p) / rms(q)
    };
    let best = (RATE / 320..RATE / 75).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap();
    // A strong double period can win by a hair; prefer the shorter.
    let half = (best / 2 - 4..best / 2 + 5).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap();
    RATE as f64 / if score(half) > score(best) * 0.93 { half } else { best } as f64
}
fn numbers(v: &Value, key: &str) -> Vec<f64> { v.as_array().unwrap().iter().filter_map(|e| e[key].as_f64()).collect() }

#[test]
fn a_new_reading_takes_the_timing_of_the_old_one() {
    let d = tempfile::tempdir().unwrap();
    let mut all = Vec::new();
    let mut before = Vec::new();
    for (n, (dirt, voice)) in [(0.002, (185., 1.14)), (0.002, (95., 0.94)), (0.05, (150., 1.05)), (0.002, (210., 1.18))].into_iter().enumerate() {
        let mut old = speak(&line(uneven(n as u64 + 1, 0.2), [0.4, 0.5, 0.3, 0.4], true, None, false), 112., 1., 1., 3);
        let mut new = speak(&line(uneven(n as u64 + 40, 0.2), [0.7, 0.35, 0.55, 0.6], true, None, false), voice.0, voice.1, 1.05, 4);
        noise(&mut old.x, dirt, 11);
        noise(&mut new.x, 0.002, 12);
        let (a, b) = (d.path().join(format!("old{n}.wav")), d.path().join(format!("new{n}.wav")));
        save(&a, &[old.x.clone()]);
        marked(&b, &new);
        let r = good(job("adr", &d.path().join(n.to_string()), json!({"original": a, "replacement": b})));
        let out = sound(r["output"].as_str().unwrap().as_ref(), 2);
        let at = clicks(&out[1]);
        assert_eq!(at.len(), old.vowels.len(), "{at:?}");
        let miss: Vec<f64> = at.iter().zip(&old.vowels).map(|(a, b)| (a - b).abs() * 1000.).collect();
        // Lining up only the first syllable is the starting point to beat.
        let slide = old.vowels[0] - new.vowels[0];
        before.extend(new.vowels.iter().zip(&old.vowels).map(|(a, b)| (a + slide - b).abs() * 1000.));
        let cents: Vec<f64> = at.iter().zip(&new.vowels).map(|(a, b)| 1200. * (pitch(&out[0], a + 0.03) / pitch(&new.x, b + 0.03)).log2()).collect();
        println!("take {n}, original noise {dirt}: {} of 11 syllables matched, off by {:.0} ms on average, {:.0} ms at worst; pitch moved {:.0} cents at worst; stretch {} to {}; unmatched {}",
            r["matched"], miss.iter().sum::<f64>() / 11., miss.iter().fold(0f64, |a, b| a.max(*b)), cents.iter().fold(0f64, |a, b| a.max(b.abs())), r["stretch"]["shortest"], r["stretch"]["longest"], r["unmatched"]);
        assert!(cents.iter().all(|c| c.abs() < 40.), "{cents:?}");
        assert!(r["stretch"]["longest"].as_f64().unwrap() < 1.33 && r["stretch"]["shortest"].as_f64().unwrap() > 0.75);
        // The breath is a plain copy: same length, same waveform.
        let (ba, bb) = new.breaths[0];
        assert_eq!(r["breaths"].as_array().unwrap().len(), 1, "{}", r["breaths"]);
        let key = &new.x[((ba + 0.05) * RATE as f64) as usize..((bb - 0.05) * RATE as f64) as usize];
        let around = ((r["breaths"][0]["placed"].as_f64().unwrap() + 0.0) * RATE as f64) as usize;
        let same = (around..around + RATE / 10).map(|i| { let p = &out[0][i..i + key.len()]; p.iter().zip(key).map(|(a, b)| (a * b) as f64).sum::<f64>() / key.len() as f64 / rms(p) / rms(key) }).fold(0., f64::max);
        println!("  breath likeness {same:.4}");
        assert!(same > 0.99);
        all.extend(miss);
    }
    all.sort_by(f64::total_cmp);
    before.sort_by(f64::total_cmp);
    println!("all takes: median {:.0} ms, 90th percentile {:.0} ms, worst {:.0} ms. Before: median {:.0} ms, worst {:.0} ms", all[all.len() / 2], all[all.len() * 9 / 10], all[all.len() - 1], before[before.len() / 2], before[before.len() - 1]);
    assert!(all[all.len() / 2] < 20. && all[all.len() * 9 / 10] < 45.);
}

#[test]
fn an_identical_line_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let mut s = speak(&line(|_| 1., [0.4, 0.5, 0.3, 0.4], true, None, false), 120., 1., 1., 3);
    noise(&mut s.x, 0.002, 5);
    let a = d.path().join("a.wav");
    save(&a, &[s.x.clone()]);
    let r = good(job("adr", &d.path().join("o"), json!({"original": a, "replacement": a})));
    let out = &sound(r["output"].as_str().unwrap().as_ref(), 1)[0];
    let (i, j) = ((0.35 * RATE as f64) as usize, s.x.len() - RATE * 3 / 10);
    let worst = s.x[i..j].iter().zip(&out[i..j]).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
    println!("same line: {} unmatched, worst timing {} ms, worst sample difference {worst:.1e}", r["unmatched"], r["worst_error_ms"]);
    assert!(r["unmatched"].as_array().unwrap().is_empty() && worst < 1e-3);
}

#[test]
fn extra_and_missing_words_are_reported() {
    let d = tempfile::tempdir().unwrap();
    let mut old = speak(&line(uneven(3, 0.12), [0.4, 0.5, 0.5, 0.4], false, None, false), 112., 1., 1., 3);
    let mut long = speak(&line(uneven(9, 0.12), [0.5, 0.5, 0.5, 0.4], false, Some(vec![('b', 'i', 0.14), ('n', 'i', 0.16)]), false), 180., 1.1, 1., 4);
    let mut short = speak(&line(uneven(5, 0.12), [0.5, 0.5, 0.5, 0.4], false, None, true), 180., 1.1, 1., 4);
    for s in [&mut old, &mut long, &mut short] { noise(&mut s.x, 0.002, 8) }
    let (a, b, c) = (d.path().join("a.wav"), d.path().join("b.wav"), d.path().join("c.wav"));
    save(&a, &[old.x.clone()]);
    marked(&b, &long);
    marked(&c, &short);
    let r = good(job("adr", &d.path().join("x"), json!({"original": a, "replacement": b})));
    println!("extra word at {:.2} and {:.2}: {}", long.vowels[7], long.vowels[8], r["unmatched"]);
    for v in &long.vowels[7..9] {
        assert!(r["unmatched"].as_array().unwrap().iter().any(|u| u["in"] == "replacement" && (u["time"].as_f64().unwrap() - v).abs() < 0.08));
    }
    // The words on either side still land.
    let at = clicks(&sound(r["output"].as_str().unwrap().as_ref(), 2)[1]);
    let rest: Vec<f64> = (0..13).filter(|i| !(7..9).contains(i)).zip(&old.vowels).map(|(i, o)| (at[i] - o).abs() * 1000.).collect();
    println!("  other syllables off by {:.0} ms on average, {:.0} ms at worst", rest.iter().sum::<f64>() / 11., rest.iter().fold(0f64, |a, b| a.max(*b)));
    let r = good(job("adr", &d.path().join("y"), json!({"original": a, "replacement": c})));
    println!("missing syllable at {:.2}: {}", old.vowels[4], r["unmatched"]);
    assert!(r["unmatched"].as_array().unwrap().iter().any(|u| u["in"] == "original" && (u["time"].as_f64().unwrap() - old.vowels[4]).abs() < 0.12));
}

#[test]
fn stretch_stops_at_the_limit_and_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut old = speak(&line(|_| 1., [0.4, 0.3, 0.3, 0.5], false, None, false), 112., 1., 1., 3);
    let mut slow = speak(&line(|_| 1., [0.4, 0.3, 0.3, 0.5], false, None, false), 180., 1.1, 1.9, 4);
    noise(&mut old.x, 0.002, 8);
    noise(&mut slow.x, 0.002, 9);
    let (a, b) = (d.path().join("a.wav"), d.path().join("b.wav"));
    save(&a, &[old.x.clone()]);
    marked(&b, &slow);
    let run = |n: &str, limit: f64| good(job("adr", &d.path().join(n), json!({"original": a, "replacement": b, "max_stretch": limit})));
    let (tight, loose) = (run("t", 1.15), run("l", 2.));
    for (r, limit) in [(&tight, 1.15), (&loose, 2.)] {
        let off = r["unmatched"].as_array().unwrap().iter().filter(|u| u["reason"].as_str().unwrap().contains("more stretch")).count();
        println!("limit {limit}: stretch {} to {}, average error {} ms, {off} syllables reported as out of reach", r["stretch"]["shortest"], r["stretch"]["longest"], r["average_error_ms"]);
        assert!(r["stretch"]["shortest"].as_f64().unwrap() >= 1. / limit - 0.03);
    }
    assert!(tight["unmatched"].as_array().unwrap().len() > 3);
    assert!(loose["average_error_ms"].as_f64().unwrap() < tight["average_error_ms"].as_f64().unwrap() / 2.);
}

#[test]
fn pins_ranges_and_failures() {
    let d = tempfile::tempdir().unwrap();
    let mut old = speak(&line(uneven(2, 0.1), [0.4, 0.5, 0.5, 0.4], false, None, false), 112., 1., 1., 3);
    let mut new = speak(&line(uneven(6, 0.1), [0.4, 0.5, 0.5, 0.4], false, None, false), 170., 1.1, 1., 4);
    noise(&mut old.x, 0.002, 8);
    noise(&mut new.x, 0.002, 9);
    let (a, b) = (d.path().join("a.wav"), d.path().join("b.wav"));
    // The original line sits two seconds into a longer scene.
    save(&a, &[[vec![0.; 2 * RATE], old.x.clone()].concat()]);
    marked(&b, &new);
    let part = |pins: Value| json!({"original": a, "replacement": b, "original_start": 2, "pins": pins});
    let r = good(job("adr", &d.path().join("p"), part(json!([{"replacement": new.vowels[7], "original": 2. + old.vowels[7] + 0.15}]))));
    let at = clicks(&sound(r["output"].as_str().unwrap().as_ref(), 2)[1]);
    println!("pinned 150 ms late: landed {:+.0} ms from the pin", (at[7] - old.vowels[7] - 0.15) * 1000.);
    assert!((at[7] - old.vowels[7] - 0.15).abs() < 0.012);
    assert_eq!(r["place_at"], 2.);
    assert!(numbers(&r["syllables"], "placed").windows(2).all(|w| w[0] < w[1]) && r["syllables"][0]["placed"].as_f64().unwrap() > 2.3);

    let run = |n: &str, c| job("adr", &d.path().join(n), c);
    refused(&run("1", part(json!([{"replacement": 99, "original": 3}]))), "outside");
    refused(&run("2", part(json!([{"replacement": 1, "original": 4}, {"replacement": 2, "original": 3}]))), "same order");
    refused(&run("3", json!({"original": a, "replacement": b, "original_end": 1.5})), "No speech was found in the original");
    refused(&run("4", json!({"original": a, "replacement": b, "max_stretch": 9})), "max_stretch");
    let long = d.path().join("long.wav");
    ffmpeg(&["-f", "lavfi", "-i", "anoisesrc=d=70:a=0.1"], &long);
    refused(&run("5", json!({"original": long, "replacement": b})), "longer than a minute");
}

/// Spoken-like phrases: a click of breath noise and a voiced vowel for each letter. Returns the sound and the vowel starts.
fn talk(phrases: &[&str], pauses: &[f64], pitch: f64, throat: f64) -> (Vec<f32>, Vec<f64>) {
    let r = RATE as f64;
    let (mut x, mut on, mut dice) = (vec![0f32; (pauses[0] * r) as usize], vec![], Dice(21));
    let mut n = 0;
    for (p, gap) in phrases.iter().zip(&pauses[1..]) {
        for v in p.chars() {
            n += 1;
            let long = 0.16 + 0.012 * ((n * 5) % 7) as f64 / 2.;
            let burst = (0.03 * r) as usize;
            x.extend((0..burst).map(|i| dice.next() * 0.14 * (PI * i as f64 / burst as f64).sin().powi(2) as f32));
            on.push(x.len() as f64 / r);
            let f = match v { 'a' => [730., 1100., 2450.], 'i' => [280., 2250., 2950.], 'o' => [480., 850., 2400.], 'e' => [530., 1850., 2500.], _ => [310., 800., 2250.] };
            let parts: Vec<(f64, f64, f64)> = (1..(5000. / pitch) as usize).map(|h| {
                let hz = pitch * h as f64;
                (hz, f.iter().zip([1., 0.6, 0.3]).map(|(f, a)| a / (1. + ((hz - f * throat) / 90.).powi(2))).sum::<f64>() + 0.002, (h * h) as f64 * 0.7)
            }).collect();
            x.extend((0..(long * r) as usize).map(|i| {
                let t = i as f64 / r;
                let edge = (t / 0.015).min((long - t) / 0.03).clamp(0., 1.);
                (parts.iter().map(|(hz, a, p)| a * (TAU * hz * t + p).sin()).sum::<f64>() * edge * 0.15) as f32
            }));
        }
        x.extend(vec![0f32; (gap * r) as usize]);
    }
    (x, on)
}
/// Soft room noise, and a hum when `hum` is above zero.
fn dirty(x: &mut [f32], noise: f32, hum: f32) {
    let (mut dice, mut l) = (Dice(33), 0f32);
    for (i, v) in x.iter_mut().enumerate() {
        l = l * 0.94 + dice.next() * 0.06;
        *v += l * noise * 10. + hum * (TAU * 60. * i as f64 / RATE as f64).sin() as f32;
    }
}
fn fit(dir: &Path, old: &[f32], new: &[f32], extra: Value) -> (Value, Vec<f32>) {
    let (a, b) = (dir.join("old.wav"), dir.join("new.wav"));
    save(&a, &[old.to_vec()]);
    save(&b, &[new.to_vec()]);
    let mut c = json!({"original": a, "replacement": b});
    c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let r = good(job("adr", &(0..).map(|n| dir.join(format!("o{n}"))).find(|p| !p.exists()).unwrap(), c));
    let x = sound(r["output"].as_str().unwrap().as_ref(), 1).remove(0);
    (r, x)
}
fn cut(x: &[f32], a: f64, b: f64) -> &[f32] { &x[(a * RATE as f64) as usize..(b * RATE as f64) as usize] }

#[test]
fn longer_pauses_keep_the_room_when_every_pause_is_short() {
    // Nine phrases, 0.32 s apart in the new take and 0.8 s apart in the old one.
    let d = tempfile::tempdir().unwrap();
    let words = ["ai", "oe", "ua", "io", "ea", "ui", "oa", "ie", "au"];
    let gaps = |g: f64| [0.3, g, g, g, g, g, g, g, g, 0.3];
    let ((mut old, on), (mut new, _)) = (talk(&words, &gaps(0.8), 110., 1.), talk(&words, &gaps(0.32), 170., 1.1));
    dirty(&mut old, 0.0005, 0.);
    dirty(&mut new, 0.004, 0.);
    let (_, x) = fit(d.path(), &old, &new, json!({}));
    let room = decibels(rms(cut(&new, 0.02, 0.24)));
    let holes: Vec<f64> = (0..8).map(|i| decibels(rms(cut(&x, on[2 * i + 2] - 0.5, on[2 * i + 2] - 0.4)))).collect();
    assert!(holes.iter().all(|h| (h - room).abs() < 6.), "the take's room is at {room:.0} dB, the middle of its longer pauses at {holes:.0?} dB");
}

#[test]
fn longer_pauses_keep_the_hum() {
    let d = tempfile::tempdir().unwrap();
    let words = ["aio", "euai", "oiea"];
    let ((mut old, on), (mut new, _)) = (talk(&words, &[0.4, 1.6, 1.6, 0.5], 110., 1.), talk(&words, &[0.8, 0.7, 0.7, 0.8], 170., 1.1));
    dirty(&mut old, 0.0005, 0.);
    dirty(&mut new, 0.002, 0.01);
    let (_, x) = fit(d.path(), &old, &new, json!({}));
    let room = decibels(rms(cut(&new, 0.1, 0.7)));
    let pause = decibels(rms(cut(&x, on[3] - 1., on[3] - 0.6)));
    assert!((pause - room).abs() < 4., "the take's room is at {room:.1} dB and drops to {pause:.1} dB inside a longer pause");
    // No dip or bump anywhere across it, joins included.
    let steps: Vec<f64> = (0..20).map(|i| on[3] - 1.35 + i as f64 * 0.05).map(|t| decibels(rms(cut(&x, t, t + 0.05)))).collect();
    println!("room at {room:.1} dB; across the longer pause in 50 ms steps: {steps:.1?}");
    assert!(steps.iter().all(|s| (s - room).abs() < 3.), "{steps:.1?} against {room:.1}");
    // The hum itself carries straight through: its phase turns evenly from one end of the pause to the other.
    let turn = |t: f64| {
        let (a, n) = ((t * RATE as f64) as usize, RATE / 20);
        let (mut re, mut im) = (0f64, 0f64);
        for (i, v) in x.iter().enumerate().skip(a).take(n) { let p = TAU * 60. * i as f64 / RATE as f64; re += *v as f64 * p.cos(); im += *v as f64 * p.sin(); }
        im.atan2(re)
    };
    let turns: Vec<f64> = (0..20).map(|i| turn(on[3] - 1.35 + i as f64 * 0.05)).collect();
    let jump = turns.windows(2).map(|w| ((w[1] - w[0] + PI).rem_euclid(TAU) - PI).abs()).fold(0., f64::max);
    println!("largest step in the hum's phase between neighbors: {:.0} degrees", jump.to_degrees());
    assert!(jump < 1.);
}

#[test]
fn pauses_too_short_to_learn_from_are_reported() {
    let d = tempfile::tempdir().unwrap();
    let words = ["aio", "euai", "oiea"];
    let ((mut old, _), (mut new, _)) = (talk(&words, &[0.02, 0.6, 0.6, 0.02], 110., 1.), talk(&words, &[0.02, 0.09, 0.09, 0.02], 170., 1.1));
    dirty(&mut old, 0.0005, 0.);
    dirty(&mut new, 0.002, 0.);
    let (r, _) = fit(d.path(), &old, &new, json!({}));
    println!("notes: {}", r["notes"]);
    assert!(r["notes"].to_string().contains("too short to learn"));
}

#[test]
fn a_pin_in_a_pause_moves_the_words_after_it() {
    let d = tempfile::tempdir().unwrap();
    let words = ["aio", "euai", "oiea"];
    let ((mut old, a), (mut new, b)) = (talk(&words, &[0.4, 0.6, 0.6, 0.5], 110., 1.), talk(&words, &[0.6, 0.6, 0.6, 0.6], 170., 1.1));
    dirty(&mut old, 0.001, 0.);
    dirty(&mut new, 0.001, 0.);
    // Where the second phrase starts in the new sound, by loudness alone.
    let starts = |x: &[f32]| {
        let from = a[3] - 0.4;
        from + (0..700).find(|i| rms(cut(x, from + *i as f64 / 1000., from + *i as f64 / 1000. + 0.01)) > 0.02).unwrap() as f64 / 1000.
    };
    let (_, x) = fit(d.path(), &old, &new, json!({}));
    let free = starts(&x);
    for early in [0., 0.03, 0.05, 0.08, 0.15, 0.25] {
        // Asked to come 200 ms later than in the original.
        let (r, x) = fit(d.path(), &old, &new, json!({"pins": [{"replacement": b[3] - early, "original": a[3] - early + 0.2}]}));
        let moved = (starts(&x) - free) * 1000.;
        println!("pin {early} s before the word: moved {moved:.0} ms, {}", r["pins"][0]);
        assert!((moved - 200.).abs() < 30., "pin {early} s early moved the word {moved:.0} ms");
        assert!(r["pins"][0]["error_ms"].as_f64().unwrap().abs() < 20. && r["notes"].as_array().unwrap().is_empty());
    }
    // Just after the first phrase, a pin holds the end of that phrase.
    let (r, _) = fit(d.path(), &old, &new, json!({"pins": [{"replacement": b[3] - 0.55, "original": a[3] - 0.5}]}));
    assert!(r["pins"][0]["holds"].as_f64().unwrap() < b[3] - 0.55 && r["pins"][0]["error_ms"].as_f64().unwrap().abs() < 20., "{}", r["pins"]);
    let (p, q) = (d.path().join("old.wav"), d.path().join("new.wav"));
    let both = json!([{"replacement": b[3] - 0.2, "original": a[3] - 0.2}, {"replacement": b[3] - 0.1, "original": a[3]}]);
    refused(&job("adr", &d.path().join("two"), json!({"original": p, "replacement": q, "pins": both})), "same words");
}

#[test]
fn a_side_wired_backwards_is_still_understood() {
    let d = tempfile::tempdir().unwrap();
    let words = ["aio", "euai", "oiea"];
    let ((mut old, _), (mut new, _)) = (talk(&words, &[0.4, 0.6, 0.6, 0.5], 110., 1.), talk(&words, &[0.6, 0.4, 0.7, 0.6], 170., 1.1));
    dirty(&mut old, 0.001, 0.);
    dirty(&mut new, 0.001, 0.);
    let (a, b, c) = (d.path().join("a.wav"), d.path().join("b.wav"), d.path().join("c.wav"));
    save(&a, &[old]);
    save(&b, &[new.clone()]);
    save(&c, &[new.clone(), new.iter().map(|v| -v).collect()]);
    let run = |n: &str, file: &Path| good(job("adr", &d.path().join(n), json!({"original": a, "replacement": file})));
    let (one, two) = (run("one", &b), run("two", &c));
    assert_eq!((&one["timing"], &one["matched"]), (&two["timing"], &two["matched"]));
    let x = sound(two["output"].as_str().unwrap().as_ref(), 2);
    assert!(x[0].iter().zip(&x[1]).all(|(p, q)| (p + q).abs() < 1e-4) && rms(&x[0]) > 0.01);
}
