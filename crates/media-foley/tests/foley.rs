mod common;
use common::*;
use serde_json::{json, Value};
use std::{io::Write, path::Path, process::{Command, Stdio}, time::{Duration, Instant}};

fn both(v: &Value) -> Vec<f32> {
    let x = sound(v["output"].as_str().unwrap().as_ref(), 2);
    x[0].iter().zip(&x[1]).map(|(a, b)| (a + b) / 2.).collect()
}
/// When sound first rises above a tenth of the loudest moment that follows within 0.4 s.
fn onset(x: &[f32], about: f64) -> f64 {
    let from = ((about - 0.1).max(0.) * RATE as f64) as usize;
    let part = &x[from..(from + RATE / 2).min(x.len())];
    let top = part.iter().fold(0f32, |m, v| m.max(v.abs()));
    (from + part.iter().position(|v| v.abs() > top * 0.1).unwrap()) as f64 / RATE as f64
}
fn piece(x: &[f32], at: f64, long: f64) -> &[f32] {
    &x[(at * RATE as f64) as usize..((at + long) * RATE as f64) as usize]
}
/// Average frequency weighted by power, and the share of power under 200 Hz.
fn color(x: &[f32]) -> (f64, f64) {
    let mut padded = x.to_vec();
    padded.resize(x.len().max(16384), 0.);
    let s = spectrum(&padded, 8192);
    let total: f64 = s.iter().sum();
    let bin = RATE as f64 / 8192.;
    (s.iter().enumerate().map(|(k, p)| k as f64 * bin * p).sum::<f64>() / total, s.iter().take((200. / bin) as usize).sum::<f64>() / total)
}
const SURFACES: [&str; 11] = ["wood", "concrete", "stone", "tile", "gravel", "grass", "snow", "metal", "carpet", "water", "glass"];

#[test]
fn sounds_start_exactly_on_time() {
    let d = tempfile::tempdir().unwrap();
    let mut events = Vec::new();
    for (i, s) in SURFACES.iter().enumerate() {
        events.push(json!({"time": 0.5371 + i as f64 * 1.0137, "kind": "footstep", "surface": s, "distance": 1}));
    }
    for (i, s) in ["wood", "metal", "glass", "stone", "soft", "carpet", "gravel", "grass", "snow", "water"].iter().enumerate() {
        events.push(json!({"time": 12.2113 + i as f64 * 2.5, "kind": "impact", "surface": s, "distance": 1}));
    }
    let r = good(job("foley", &d.path().join("a"), json!({"events": events, "room": "none"})));
    let x = both(&r["mix"]);
    let mut worst = 0f64;
    for e in &events {
        let t = e["time"].as_f64().unwrap();
        let miss = (onset(&x, t) - t) * 1000.;
        println!("{} on {}: onset {miss:+.2} ms", e["kind"], e["surface"]);
        assert!(miss >= -0.03, "sound before contact");
        worst = worst.max(miss);
    }
    println!("latest onset {worst:.2} ms");
    assert!(worst < 5.);

    // A whoosh is loudest at its time.
    let r = good(job("foley", &d.path().join("b"), json!({"events": [{"time": 1.5, "kind": "whoosh", "duration": 0.6}], "room": "none"})));
    let x = both(&r["mix"]);
    let win = RATE / 25;
    let loud = (0..x.len() - win).step_by(48).max_by(|a, b| rms(&x[*a..a + win]).total_cmp(&rms(&x[*b..b + win]))).unwrap();
    let miss = (loud + win / 2) as f64 / RATE as f64 - 1.5;
    println!("whoosh peak {:+.0} ms", miss * 1000.);
    assert!(miss.abs() < 0.06);
}

#[test]
fn surfaces_weight_and_distance_can_be_heard() {
    let d = tempfile::tempdir().unwrap();
    let shape = |name: &str, extra: Value, room: &str| {
        let events: Vec<Value> = (0..8).map(|i| {
            let mut e = json!({"time": 0.5 + i as f64, "distance": 1});
            e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            e
        }).collect();
        both(&good(job("foley", &d.path().join(name), json!({"events": events, "room": room})))["mix"])
    };
    let mut seen: Vec<(&str, f64, f64)> = Vec::new();
    for s in SURFACES {
        let x = shape(s, json!({"surface": s}), "none");
        let e: Vec<f32> = (0..8).flat_map(|i| piece(&x, 0.5 + i as f64, 0.5).to_vec()).collect();
        // Time by which 90 percent of the energy has arrived.
        let long = (0..8).map(|i| {
            let p = piece(&x, 0.5 + i as f64, 0.9);
            let all = rms(p).powi(2) * p.len() as f64;
            let mut sum = 0.;
            p.iter().position(|v| { sum += (*v as f64).powi(2); sum > all * 0.9 }).unwrap() as f64 / RATE as f64
        }).sum::<f64>() / 8.;
        let (hz, low) = color(&e);
        println!("{s:9} center {hz:5.0} Hz, {:3.0}% under 200 Hz, 90% of energy in {:3.0} ms", low * 100., long * 1000.);
        seen.push((s, hz, long));
    }
    for (i, a) in seen.iter().enumerate() {
        for b in &seen[..i] {
            let apart = (a.1 / b.1).log2().abs() + (a.2 / b.2).log2().abs();
            assert!(apart > 0.12, "{} and {} are alike: {apart:.2}", a.0, b.0);
        }
    }
    let (light, heavy) = (shape("light", json!({"weight": 0}), "none"), shape("heavy", json!({"weight": 1}), "none"));
    println!("weight 0 to 1: {:+.1} dB, center {:.0} to {:.0} Hz", decibels(rms(&heavy)) - decibels(rms(&light)), color(&light).0, color(&heavy).0);
    assert!(rms(&heavy) > rms(&light) * 2. && color(&heavy).0 < color(&light).0 * 0.8);

    let at = |m: f64, room: &str| shape(&format!("{m}{room}"), json!({"distance": m, "surface": "tile"}), room);
    let (near, far) = (at(1., "none"), at(16., "none"));
    let drop = decibels(rms(&near)) - decibels(rms(&far));
    println!("1 m to 16 m: {drop:.1} dB quieter, center {:.0} to {:.0} Hz", color(&near).0, color(&far).0);
    assert!(drop > 22. && drop < 32. && color(&far).0 < color(&near).0 * 0.9);
    // The room is a larger share of a far sound.
    let share = |x: &[f32]| (0..8).map(|i| rms(piece(x, 0.75 + i as f64, 0.2)) / rms(piece(x, 0.5 + i as f64, 0.05))).sum::<f64>() / 8.;
    let (near, far) = (share(&at(1., "medium")), share(&at(16., "medium")));
    println!("room after the step against the step: near {:.1} dB, far {:.1} dB", decibels(near), decibels(far));
    assert!(far > near * 2.);
}

#[test]
fn steps_differ_stems_are_separate_and_seeds_repeat() {
    let d = tempfile::tempdir().unwrap();
    let base = json!({"events": [{"time": 4.2, "description": "heavy metal impact"}, {"time": 5.5, "kind": "cloth"}, {"time": 6.4, "kind": "whoosh"}],
        "walks": [{"start": 0.5, "end": 4, "surface": "wood", "steps_per_minute": 120, "distance": 2, "distance_end": 8, "pan": -0.6, "pan_end": 0.6}], "length": 9});
    let r = good(job("foley", &d.path().join("a"), base.clone()));
    let stems = r["stems"].as_array().unwrap();
    assert_eq!(stems.iter().map(|s| (s["kind"].as_str().unwrap(), s["sounds"].as_u64().unwrap())).collect::<Vec<_>>(), [("footstep", 8), ("impact", 1), ("cloth", 1), ("whoosh", 1)]);
    let (mix, parts): (Vec<_>, Vec<_>) = (sound(r["output"].as_str().unwrap().as_ref(), 2), stems.iter().map(|s| sound(s["output"].as_str().unwrap().as_ref(), 2)).collect());
    for c in 0..2 {
        let worst = (0..mix[c].len()).map(|i| (mix[c][i] - parts.iter().map(|p| p[c][i]).sum::<f32>()).abs()).fold(0., f32::max);
        assert!(worst < 1e-6 && parts.iter().all(|p| p[c].len() == 9 * RATE));
    }
    // Nothing of the other sounds in the footstep stem, nothing of the footsteps in the impact stem.
    assert!(rms(piece(&parts[0][0], 5.5, 3.)) < 1e-6 && rms(piece(&parts[1][0], 0., 4.19)) == 0.);

    let times: Vec<f64> = r["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "footstep").map(|e| e["time"].as_f64().unwrap()).collect();
    let mut alike = 0f64;
    for (i, a) in times.iter().enumerate() {
        for b in &times[..i] {
            let (p, q) = (piece(&parts[0][0], *a, 0.15), piece(&parts[0][0], *b, 0.15));
            alike = alike.max(p.iter().zip(q).map(|(a, b)| (a * b) as f64).sum::<f64>() / p.len() as f64 / rms(p) / rms(q));
        }
    }
    println!("most alike pair of steps: {alike:.3}");
    assert!(alike < 0.97);
    let side = |t: f64| rms(piece(&parts[0][1], t, 0.2)) / rms(piece(&parts[0][0], t, 0.2));
    assert!(side(times[0]) < 0.7 && side(times[7]) > 1.4, "the walk should cross from left to right");

    let bytes = |r: &Value| std::fs::read(r["output"].as_str().unwrap()).unwrap();
    assert!(bytes(&r) == bytes(&good(job("foley", &d.path().join("b"), base.clone()))));
    let mut other = base.clone();
    other["seed"] = 9.into();
    assert!(bytes(&r) != bytes(&good(job("foley", &d.path().join("c"), other))));

    // Hand back the result with one sound moved: the rest stay the same, and the moved one keeps its take.
    let mut edited = r["events"].clone();
    let i = edited.as_array().unwrap().iter().position(|e| e["kind"] == "impact").unwrap();
    edited[i]["time"] = 7.2.into();
    let again = good(job("foley", &d.path().join("e"), json!({"events": edited, "length": 9})));
    let new: Vec<_> = again["stems"].as_array().unwrap().iter().map(|s| sound(s["output"].as_str().unwrap().as_ref(), 2)).collect();
    let same = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
    println!("after moving one hit: steps differ by {:.1e}, the hit by {:.1e}", same(&new[0][0], &parts[0][0]), same(piece(&new[1][0], 7.2, 1.), piece(&parts[1][0], 4.2, 1.)));
    assert!(same(&new[0][0], &parts[0][0]) < 0.003 && same(piece(&new[1][0], 7.2, 1.), piece(&parts[1][0], 4.2, 1.)) < 1e-4);
}

/// A ball dropped again and again: height falls as gravity says, and each landing time is known.
fn ball(fps: f64, noise: f32) -> (Vec<Value>, Vec<f64>) {
    let (g, floor) = (2600., 900.);
    let (mut lands, mut speeds) = (vec![(2f64 * 700. / g).sqrt()], vec![(2f64 * 700. * g).sqrt() * 0.75]);
    while speeds.last().unwrap() > &300. {
        lands.push(lands.last().unwrap() + 2. * speeds.last().unwrap() / g);
        speeds.push(speeds.last().unwrap() * 0.75);
    }
    let mut dice = Dice(5);
    let points = (0..((lands.last().unwrap() + 0.2) * fps) as usize).map(|i| {
        let t = i as f64 / fps;
        let n = lands.iter().filter(|l| **l <= t).count();
        let y = if n == 0 { floor - 700. + g * t * t / 2. } else { let s = t - lands[n - 1]; floor - speeds[n - 1] * s + g * s * s / 2. };
        json!({"time": t, "x": 200. + 300. * t, "y": y + (dice.next() * noise) as f64})
    }).collect();
    (points, lands)
}
/// A walking ankle: planted for most of each stride, then lifted and set down.
fn foot(fps: f64, noise: f32) -> (Vec<Value>, Vec<f64>) {
    let (stride, planted, mut dice) = (1.1, 0.68, Dice(8));
    let mut points = Vec::new();
    let lands: Vec<f64> = (1..=9).map(|n| n as f64 * stride).collect();
    for i in 0..(9.2 * stride * fps) as usize {
        let t = i as f64 / fps;
        let into = t % stride;
        let s = ((into - planted) / (stride - planted)).max(0.);
        // Fastest partway down and still moving when it lands.
        let lift = 70. * (std::f64::consts::PI * s.powf(0.8)).sin();
        points.push(json!({"time": t, "x": 100. + (t / stride).floor() * 160. + 160. * s, "y": 600. - lift + (dice.next() * noise) as f64}));
    }
    (points, lands)
}

fn landings(dir: &Path, name: &str, track: Value) -> Value {
    job("foley", &dir.join(name), json!({"motion": {"track": track, "sound": {"surface": "concrete"}, "frame_width": 1920}, "room": "none"}))
}

#[test]
fn landings_are_found_and_the_sound_meets_them() {
    let d = tempfile::tempdir().unwrap();
    let mut n = 0;
    for (what, make) in [("ball", ball as fn(f64, f32) -> _), ("foot", foot)] {
        for (fps, noise) in [(24., 0.), (30., 0.), (60., 0.), (30., 1.5), (60., 1.5)] {
            let (points, truth): (Vec<Value>, Vec<f64>) = make(fps, noise);
            n += 1;
            let r = good(landings(d.path(), &n.to_string(), json!({"points": points})));
            let found: Vec<f64> = r["events"].as_array().unwrap().iter().map(|e| e["time"].as_f64().unwrap()).collect();
            let hit: Vec<f64> = truth.iter().filter_map(|t| found.iter().map(|f| f - t).min_by(|a, b| a.abs().total_cmp(&b.abs())).filter(|m| m.abs() < 0.05)).collect();
            let extra = found.iter().filter(|f| truth.iter().all(|t| (*f - t).abs() >= 0.05)).count();
            let x = both(&r["mix"]);
            let heard = found.iter().map(|t| (onset(&x, *t) - t).abs()).fold(0., f64::max);
            let (mean, worst) = (hit.iter().map(|m| m.abs()).sum::<f64>() / hit.len() as f64 * 1000., hit.iter().fold(0f64, |w, m| w.max(m.abs())) * 1000.);
            println!("{what} at {fps} fps, jitter {noise} px: {} of {} found, {extra} false, off by {mean:.1} ms on average, {worst:.1} ms at worst; heard within {:.2} ms of the found time", hit.len(), truth.len(), heard * 1000.);
            assert!(hit.len() == truth.len() && extra == 0 && worst < 17.);
        }
    }
}

#[test]
fn smooth_motion_makes_no_landings() {
    let d = tempfile::tempdir().unwrap();
    let mut dice = Dice(3);
    let mut run = |name: &str, f: &dyn Fn(f64) -> f64, noise: f32| {
        let points: Vec<Value> = (0..300).map(|i| { let t = i as f64 / 30.; json!({"time": t, "x": 100, "y": f(t) + (dice.next() * noise) as f64}) }).collect();
        let r = landings(d.path(), name, json!({"points": points}));
        let n = r["landings"].as_u64().unwrap_or(0);
        println!("{name}: {n} false landings");
        n
    };
    for hz in [0.5, 1., 1.7, 2.5] {
        assert_eq!(run(&format!("wave at {hz} Hz"), &|t| 400. + 100. * (t * hz * std::f64::consts::TAU).sin(), 0.), 0);
        assert_eq!(run(&format!("jittery wave at {hz} Hz"), &|t| 400. + 100. * (t * hz * std::f64::consts::TAU).sin(), 1.), 0);
    }
    assert_eq!(run("still with jitter", &|_| 400., 2.), 0);
    assert_eq!(run("steady slide", &|t| 100. + 40. * t, 1.), 0);
    assert_eq!(run("eased settle", &|t| 100. + 400. * (1. - (-t).exp()), 0.5), 0);
}

#[test]
fn reads_saved_tracks_and_respects_gaps() {
    let d = tempfile::tempdir().unwrap();
    let (points, truth) = ball(30., 0.);
    // The saved shape of the subject tracker: a box, with rows lost around the second landing.
    let rows: Vec<Value> = points.iter().map(|p| {
        let t = p["time"].as_f64().unwrap();
        if (t - truth[1]).abs() < 0.2 { json!([t, null, null, null, null, 0, "lost"]) } else { json!([t, p["x"].as_f64().unwrap() - 20., p["y"].as_f64().unwrap() - 40., 40, 40, 0.9, "found"]) }
    }).collect();
    let file = d.path().join("track.json");
    std::fs::write(&file, json!({"source": "x", "fields": ["time", "x", "y", "width", "height", "confidence", "state"], "frames": rows}).to_string()).unwrap();
    let r = good(landings(d.path(), "a", json!(file)));
    assert_eq!(r["landings"].as_u64().unwrap() as usize, truth.len() - 1);
    assert!(r["events"].as_array().unwrap().iter().all(|e| (e["time"].as_f64().unwrap() - truth[1]).abs() > 0.2));
    // The other way up.
    let up: Vec<Value> = points.iter().map(|p| json!({"time": p["time"], "x": p["x"], "y": -p["y"].as_f64().unwrap()})).collect();
    assert_eq!(good(landings(d.path(), "b", json!({"points": up, "y_up": true})))["landings"].as_u64().unwrap() as usize, truth.len());
}

#[test]
fn loud_scenes_do_not_clip_and_bad_settings_are_explained() {
    let d = tempfile::tempdir().unwrap();
    let events: Vec<Value> = (0..12).map(|i| json!({"time": 1. + i as f64 * 0.001, "kind": "impact", "surface": "metal", "weight": 1, "distance": 0.3, "level_db": 12})).collect();
    let r = good(job("foley", &d.path().join("a"), json!({"events": events})));
    assert!(r["mix"]["peak_db"].as_f64().unwrap() <= -0.99 && r["turned_down_db"].as_f64().unwrap() > 0.);
    let run = |n: &str, c| job("foley", &d.path().join(n), c);
    refused(&run("b", json!({})), "Add at least one sound");
    refused(&run("c", json!({"events": [{"time": -1}]})), "time");
    refused(&run("d", json!({"events": [{"time": 1, "kind": "footstep", "surface": "lava"}]})), "surface must be one of");
    refused(&run("e", json!({"events": [{"time": 1, "description": "purple"}]})), "does not name a sound");
    refused(&run("f", json!({"walks": [{"start": 4, "end": 2}]})), "end after it starts");
    refused(&run("g", json!({"events": [{"time": 5}], "length": 2})), "after the end");
    refused(&run("h", json!({"motion": {"track": {"points": [{"time": 1, "x": 0, "y": 0}, {"time": 0, "x": 0, "y": 0}]}}})), "time order");
}

#[test]
fn a_track_with_timecode_times_does_not_fill_the_disk() {
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("a");
    // Ten o'clock timecode. Events and lengths past 14400 s are refused, so landings should be too.
    let late: Vec<Value> = ball(30., 0.).0.into_iter().map(|mut p| { p["time"] = json!(p["time"].as_f64().unwrap() + 36000.); p }).collect();
    let config = json!({"motion": {"track": {"points": late}}});
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-foley")).arg("foley").arg(&out).arg("--json-result").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let written = || std::fs::metadata(out.join("footstep.wav")).map_or(0, |m| m.len());
    let began = Instant::now();
    while child.try_wait().unwrap().is_none() && written() < 60_000_000 && began.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let size = written();
    let _ = child.kill();
    child.wait().unwrap();
    // Four hours of silence would need 5.5 GB; this one is on its way to two files of 13.8 GB.
    assert!(size < 60_000_000, "still writing after {size} bytes for seven footsteps");

    // It says how to put the track right, and that works.
    let (_, truth) = ball(30., 0.);
    let track = config["motion"]["track"].clone();
    refused(&job("foley", &d.path().join("b"), config), "set offset to -36000");
    let r = good(job("foley", &d.path().join("c"), json!({"motion": {"track": track, "offset": -36000}})));
    let times: Vec<f64> = r["events"].as_array().unwrap().iter().map(|e| e["time"].as_f64().unwrap()).collect();
    assert!(times.len() == truth.len() && times.iter().zip(&truth).all(|(a, b)| (a - b).abs() < 0.017) && r["duration"].as_f64().unwrap() < 10.);
    refused(&job("foley", &d.path().join("d"), json!({"motion": {"track": track, "offset": -40000}})), "before the start");
    // A one hour timecode start fits in four hours, so it is made, with a warning.
    let hour: Vec<Value> = ball(30., 0.).0.into_iter().map(|mut p| { p["time"] = json!(p["time"].as_f64().unwrap() + 3600.); p }).collect();
    let r = good(job("foley", &d.path().join("f"), json!({"motion": {"track": {"points": hour}}, "sample_rate": 8000})));
    assert!(r["notes"][0].as_str().unwrap().contains("set offset to -3600"), "{}", r["notes"]);
    // A sound just inside the limit does not push the length past it.
    let r = good(job("foley", &d.path().join("e"), json!({"events": [{"time": 1, "kind": "cloth"}, {"time": 14399}], "length": 3, "sample_rate": 8000})));
    assert_eq!(r["after_the_end"], 1);
}

#[test]
fn reading_a_long_track_takes_time_in_proportion() {
    let d = tempfile::tempdir().unwrap();
    let time = |name: &str, points: &[Value]| {
        // The unused copy costs the same to parse, so only the reading of the track differs.
        let config = json!({"events": [{"time": 0}], "length": 1, "sample_rate": 8000, name: {"track": {"points": points}}});
        let began = Instant::now();
        good(job("foley", &d.path().join(name), config));
        began.elapsed().as_secs_f64()
    };
    // One hour at 60 fps.
    let points: Vec<Value> = (0..216_000).map(|i| json!({"time": i as f64 / 60., "x": 1, "y": 1})).collect();
    let (unused, read) = (time("unused", &points), time("motion", &points));
    println!("an hour of tracking: {unused:.2} s ignored, {read:.2} s read");
    assert!(read < unused * 3. + 1., "{read:.1} s to read a track that takes {unused:.1} s to load");
}

#[test]
fn everyday_descriptions_work_and_unknown_sounds_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let run = |n: usize, text: Value| job("foley", &d.path().join(n.to_string()), json!({"events": [{"time": 0.5, "description": text}], "length": 1}));
    let mut wrong = Vec::new();
    for (n, text) in ["soft footsteps on wood", "soft footsteps on carpet", "drop on carpet", "impact on gravel", "something drops in water", "punch on wood"].into_iter().enumerate() {
        let r = run(n, json!(text));
        if !r["error"].is_null() { wrong.push(format!("{text}: {}", r["error"])) }
    }
    for (n, text) in [json!("distant thunder"), json!("big explosion"), json!("heavy rock falling"), json!("gravel"), json!(42), json!(["footsteps"])].into_iter().enumerate() {
        let r = run(n + 10, text.clone());
        if r["error"].is_null() { wrong.push(format!("{text} became a {} on {}", r["events"][0]["kind"], r["events"][0]["surface"])) }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // The words mean what they say, a kind set by hand still wins, and a walk needs no sound word.
    let one = |n: usize, e: Value| good(job("foley", &d.path().join(n.to_string()), json!({"events": [e], "length": 1})))["events"][0].clone();
    let pick = |v: &Value| (v["kind"].as_str().unwrap().to_owned(), v["surface"].as_str().unwrap().to_owned());
    let is = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let soft = one(30, json!({"time": 0.5, "description": "soft footsteps on carpet"}));
    assert!(pick(&soft) == is("footstep", "carpet") && soft["weight"].as_f64().unwrap() < 0.4);
    assert_eq!(pick(&one(31, json!({"time": 0.5, "description": "something drops in water"}))), is("impact", "water"));
    assert_eq!(pick(&one(32, json!({"time": 0.5, "description": "a punch"}))), is("impact", "soft"));
    assert_eq!(pick(&one(33, json!({"time": 0.5, "description": "heavy, on stone", "kind": "impact"}))), is("impact", "stone"));
    let walk = good(job("foley", &d.path().join("34"), json!({"walks": [{"start": 0, "end": 1, "description": "heavy on gravel"}]})));
    assert_eq!(pick(&walk["events"][0]), is("footstep", "gravel"));
    // A surface that cannot be used is named, not dropped.
    let r = good(job("foley", &d.path().join("35"), json!({"events": [{"time": 0.5, "description": "footsteps on a body"}], "length": 1})));
    assert_eq!(r["ignored_words"], json!(["body"]));
}

#[test]
fn a_long_last_sound_is_not_cut_off() {
    let d = tempfile::tempdir().unwrap();
    let r = good(job("foley", &d.path().join("a"), json!({"events": [{"time": 1, "kind": "cloth", "duration": 10}], "room": "none", "seed": 3})));
    assert!(r["duration"].as_f64().unwrap() >= 11., "a 10 second sound at 1 s was given a file of {} s", r["duration"]);
    assert_eq!(r["cut_at_the_end"], 0);
    let x = both(&r["mix"]);
    assert!(rms(piece(&x, 11.2, 0.5)) < 1e-6 && rms(piece(&x, 9., 1.)) > 1e-5);
    // The longest sound decides, not the last one to start. A length that cuts it is reported.
    let events = json!([{"time": 1, "kind": "cloth", "duration": 10}, {"time": 2}]);
    assert!(good(job("foley", &d.path().join("b"), json!({"events": events})))["duration"].as_f64().unwrap() >= 11.);
    let r = good(job("foley", &d.path().join("c"), json!({"events": events, "length": 5})));
    assert!(r["cut_at_the_end"] == 1 && r["notes"][0].as_str().unwrap().contains("still going"));
}

/// Footage at one rate shown at another: the newest picture at each moment, seen more than once when there is no new one.
fn shown(pictures: &[Value], from: f64, to: f64) -> Vec<Value> {
    (0..(pictures.len() as f64 * to / from) as usize).map(|i| {
        let mut p = pictures[(i as f64 * from / to + 1e-9) as usize].clone();
        p["time"] = json!(i as f64 / to);
        p
    }).collect()
}
/// Landings found within 50 ms of the truth, false ones, and the worst miss in ms.
fn score(r: &Value, truth: &[f64]) -> (usize, usize, f64) {
    let found: Vec<f64> = r["events"].as_array().into_iter().flatten().map(|e| e["time"].as_f64().unwrap()).collect();
    let near: Vec<f64> = truth.iter().filter_map(|t| found.iter().map(|f| (f - t).abs()).min_by(f64::total_cmp)).filter(|m| *m < 0.05).collect();
    (near.len(), found.iter().filter(|f| truth.iter().all(|t| (*f - t).abs() >= 0.05)).count(), near.iter().fold(0f64, |a, b| a.max(*b)) * 1000.)
}

#[test]
fn landings_survive_repeated_frames() {
    let d = tempfile::tempdir().unwrap();
    // Clean 30 fps with every fifth picture replaced by the one before it.
    let (mut points, truth) = ball(30., 0.);
    for i in (5..points.len()).step_by(5) {
        (points[i]["x"], points[i]["y"]) = (points[i - 1]["x"].clone(), points[i - 1]["y"].clone());
    }
    let r = landings(d.path(), "fifth", json!({"points": points}));
    println!("ball, every fifth picture repeated: {:?} of {}", score(&r, &truth), truth.len());
    assert!(score(&r, &truth).0 == truth.len() && score(&r, &truth).1 == 0);
    for (what, make) in [("ball", ball as fn(f64, f32) -> _), ("foot", foot)] {
        for (from, to) in [(24., 30.), (24., 60.), (25., 30.), (25., 60.), (30., 60.), (15., 30.)] {
            let (pictures, truth): (Vec<Value>, Vec<f64>) = make(from, 0.);
            let r = landings(d.path(), &format!("{what} {from} {to}"), json!({"points": shown(&pictures, from, to)}));
            let (hit, extra, worst) = score(&r, &truth);
            println!("{what}, {from} fps shown at {to}: {hit} of {} found, {extra} false, {worst:.0} ms at worst", truth.len());
            assert!(hit + 2 >= truth.len() && extra == 0);
            assert!(r["repeated_frames"] == true && r["notes"][0].as_str().unwrap().contains("repeats pictures"));
        }
        // Clean footage is not accused of repeating.
        for (fps, noise) in [(24., 0.), (30., 1.5), (60., 1.5)] {
            let r = good(landings(d.path(), &format!("{what} clean {fps}"), json!({"points": make(fps, noise).0})));
            assert_eq!(r["repeated_frames"], false, "{what} at {fps} fps");
        }
    }
}

/// Footage with uneven frame times, taken as every first, second or third picture of steady 60 fps.
fn uneven(pictures: &[Value], seed: u64) -> Vec<Value> {
    let (mut dice, mut i, mut out) = (Dice(seed), 0, Vec::new());
    while i < pictures.len() {
        out.push(pictures[i].clone());
        i += 1 + ((dice.next() + 1.) * 1.5).clamp(0., 2.) as usize;
    }
    out
}
fn at_uneven_times(dir: &Path) -> (usize, usize) {
    let (mut hits, mut all) = (0, 0);
    for (what, make) in [("ball", ball as fn(f64, f32) -> _), ("foot", foot)] {
        for seed in 1..=5 {
            let (pictures, truth): (Vec<Value>, Vec<f64>) = make(60., 0.);
            let r = landings(dir, &format!("{what} uneven {seed}"), json!({"points": uneven(&pictures, seed)}));
            let (hit, extra, worst) = score(&r, &truth);
            println!("{what}, uneven frame times {seed}: {hit} of {} found, {extra} false, {worst:.0} ms at worst", truth.len());
            assert!(extra == 0 && r["repeated_frames"] == false);
            (hits, all) = (hits + hit, all + truth.len());
        }
    }
    (hits, all)
}

#[test]
fn most_landings_are_found_at_uneven_frame_times() {
    let (hits, all) = at_uneven_times(tempfile::tempdir().unwrap().path());
    assert!(hits * 10 >= all * 9, "{hits} of {all}");
}

/// Repeats that the tracker sees a little differently each time, as after compression.
fn unsteady(dir: &Path) -> (usize, usize) {
    let (mut hits, mut all) = (0, 0);
    for (what, make) in [("ball", ball as fn(f64, f32) -> _), ("foot", foot)] {
        for (from, to) in [(24., 30.), (24., 60.), (30., 60.)] {
            let (pictures, truth): (Vec<Value>, Vec<f64>) = make(from, 0.);
            let mut points = shown(&pictures, from, to);
            let mut dice = Dice(31);
            for p in &mut points { p["y"] = json!(p["y"].as_f64().unwrap() + 1.5 * dice.next() as f64) }
            let (hit, extra, worst) = score(&landings(dir, &format!("{what} {from} {to}"), json!({"points": points})), &truth);
            println!("{what}, {from} fps shown at {to}, 1.5 px jitter on every frame: {hit} of {} found, {extra} false, {worst:.0} ms at worst", truth.len());
            (hits, all) = (hits + hit, all + truth.len());
        }
    }
    (hits, all)
}

#[test]
fn most_landings_survive_repeats_that_jitter() {
    let (hits, all) = unsteady(tempfile::tempdir().unwrap().path());
    assert!(hits * 4 > all * 3, "{hits} of {all}");
}

#[test]
#[ignore = "known limit: a few landings are missed when frames repeat or come at uneven times"]
fn every_landing_is_found_in_uneven_footage() {
    let d = tempfile::tempdir().unwrap();
    let (mut hits, mut all) = (0, 0);
    // Exact repeats: a foot at 24 fps shown at 60, and a ball at 15 fps shown at 30.
    for (n, (pictures, truth), from, to) in [("foot", foot(24., 0.), 24., 60.), ("ball", ball(15., 0.), 15., 30.)] {
        let (hit, ..) = score(&landings(d.path(), &format!("exact {n}"), json!({"points": shown(&pictures, from, to)})), &truth);
        println!("{n}, {from} fps shown at {to}: {hit} of {} found", truth.len());
        (hits, all) = (hits + hit, all + truth.len());
    }
    for (hit, of) in [unsteady(d.path()), at_uneven_times(d.path())] { (hits, all) = (hits + hit, all + of) }
    assert_eq!(hits, all);
}
