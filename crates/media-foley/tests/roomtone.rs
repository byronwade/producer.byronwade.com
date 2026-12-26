mod common;
use common::*;
use serde_json::json;
use std::{f64::consts::TAU, io::Write, path::Path, process::{Command, Stdio}};

const ROOM: &str = "anoisesrc=d=12:c=pink:a=0.02:seed=5:r=48000,lowpass=f=900,equalizer=f=310:t=q:w=2:g=6[a];anoisesrc=d=12:c=brown:a=0.03:seed=9:r=48000,highpass=f=30[b];anoisesrc=d=12:c=pink:a=0.02:seed=6:r=48000,lowpass=f=1400[c];sine=f=60:d=12:r=48000,volume=0.08[h];sine=f=180:d=12:r=48000,volume=0.02[i];[b][h][i]amix=inputs=3:normalize=0,asplit[x][y];[a][x]amix=inputs=2:normalize=0[l];[c][y]amix=inputs=2:normalize=0[r];[l][r]join=inputs=2:channel_layout=stereo";

/// A room with talking before and after a quiet stretch from 5 to 8 seconds.
fn scene(file: &Path) {
    let graph = format!("{ROOM}[room];sine=f=170:d=12:r=48000,tremolo=f=4:d=0.8,volume='if(between(t,5,8),0,0.6)':eval=frame,aformat=channel_layouts=stereo[talk];[room][talk]amix=inputs=2:normalize=0");
    ffmpeg(&["-filter_complex", &graph], file);
}
fn room(file: &Path) { ffmpeg(&["-filter_complex", ROOM], file) }

#[test]
fn matches_the_room_without_loops_seams_or_ringing() {
    let d = tempfile::tempdir().unwrap();
    let (src, clean) = (d.path().join("scene.wav"), d.path().join("clean.wav"));
    scene(&src);
    room(&clean);
    let before = std::fs::read(&src).unwrap();
    let r = good(job("roomtone", &d.path().join("a"), json!({"file": src, "length": 60})));
    println!("{r}");
    let (a, b) = (r["sample"]["start"].as_f64().unwrap(), r["sample"]["end"].as_f64().unwrap());
    assert!(a >= 4.95 && b <= 8.05 && b - a > 1.5, "found the wrong stretch");
    assert_eq!(before, std::fs::read(&src).unwrap());
    let hums: Vec<f64> = r["hums_hz"].as_array().unwrap().iter().map(|h| h.as_f64().unwrap()).collect();
    assert!(hums.len() == 2 && (hums[0] - 60.).abs() < 0.2 && (hums[1] - 180.).abs() < 0.2, "{hums:?}");
    let (new, truth) = (sound(r["output"].as_str().unwrap().as_ref(), 2), sound(&clean, 2));
    assert_eq!(new[0].len(), 60 * RATE);
    for c in 0..2 {
        let gaps: Vec<(f64, f64)> = thirds(&new[c]).iter().zip(thirds(&truth[c])).map(|(a, b)| (a.0, a.1 - b.1)).collect();
        let worst = gaps.iter().copied().fold((0., 0.), |w, g| if g.1.abs() > f64::abs(w.1) { g } else { w });
        let mean = gaps.iter().map(|g| g.1.abs()).sum::<f64>() / gaps.len() as f64;
        let level = decibels(rms(&new[c])) - decibels(rms(&truth[c]));
        println!("channel {c}: level {level:+.2} dB, bands average {mean:.2} dB, worst {:+.2} dB at {:.0} Hz", worst.1, worst.0);
        assert!(level.abs() < 1. && mean < 1. && worst.1.abs() < 3.);
    }
    // Side to side: how alike the channels are.
    let alike = |x: &[Vec<f32>]| x[0].iter().zip(&x[1]).map(|(a, b)| (a * b) as f64).sum::<f64>() / x[0].len() as f64 / rms(&x[0]) / rms(&x[1]);
    println!("channel likeness: room {:.3}, new {:.3}", alike(&truth), alike(&new));
    assert!((alike(&truth) - alike(&new)).abs() < 0.08);

    // Repeats, with a plainly looped sample as the control.
    let sample = &truth[0][5 * RATE..5 * RATE + 142_990];
    let naive: Vec<f32> = sample.iter().cycle().take(60 * RATE).copied().collect();
    let (ours, theirs, real) = (repeats(&new[0], 10 * RATE), repeats(&naive, 10 * RATE), repeats(&truth[0], 5 * RATE));
    println!("strongest repeat: new {ours:.3}, real room {real:.3}, looped sample {theirs:.3}");
    assert!(theirs > 0.99 && ours < real + 0.05);

    // The loop point, against a hard loop of the same sample.
    let (ours, theirs) = (seam(&twice(&new[0]), new[0].len()), seam(&naive, sample.len()));
    println!("loop point: new {ours:.1} deviations, looped sample {theirs:.1}");
    assert!(ours < 4.5 && theirs > 6.);

    // Ringing: narrow peaks that stay for the whole file. Smooth noise is the yardstick, a comb the control.
    let peaks = |x: &[f32]| {
        let s = spectrum(x, 32768);
        (300..12000).filter(|k| ((k * 48000 / 32768) as f64 % 60.) > 6.).map(|k| {
            let near: f64 = s[k - 20..=k + 20].iter().sum::<f64>() / 41.;
            10. * (s[k] / near).log10()
        }).fold(0., f64::max)
    };
    let mut dice = Dice(77);
    let white: Vec<f32> = (0..60 * RATE).map(|_| dice.next()).collect();
    let mut comb = new[0].clone();
    for i in 480..comb.len() { comb[i] += comb[i - 480] * 0.8 }
    println!("highest narrow peak: new {:.2} dB, plain noise {:.2} dB, ringing control {:.2} dB", peaks(&new[0]), peaks(&white), peaks(&comb));
    assert!(peaks(&new[0]) < peaks(&white) + 1. && peaks(&comb) > peaks(&white) + 1.5);
}

#[test]
fn covers_an_edit_without_a_step() {
    // Cut the words out of a scene and lay the new tone in the hole, as an editor would.
    let d = tempfile::tempdir().unwrap();
    let clean = d.path().join("clean.wav");
    room(&clean);
    let r = good(job("roomtone", &d.path().join("a"), json!({"file": clean, "start": 0.5, "end": 4, "length": 10})));
    let (new, truth) = (sound(r["output"].as_str().unwrap().as_ref(), 2), sound(&clean, 2));
    let (a, b, fade) = (6 * RATE, 9 * RATE, RATE / 50);
    let patched = |tone: &[f32]| {
        let mut x = truth[0].clone();
        for i in a..b {
            let t = (((i - a) as f32 / fade as f32).min((b - i) as f32 / fade as f32)).min(1.);
            x[i] = x[i] * (1. - t).sqrt() + tone[i - a] * t.sqrt();
        }
        x
    };
    let ours = seam(&patched(&new[0]), a + fade / 2).max(seam(&patched(&new[0]), b - fade / 2));
    let hole = vec![0.; b - a];
    let control = seam(&patched(&hole), a + fade / 2);
    println!("edit joins: new tone {ours:.1} deviations, a silent hole {control:.1}");
    assert!(ours < 4.5 && control > 6.);
}

#[test]
fn repeats_by_seed_and_keeps_every_format() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("mono.wav");
    ffmpeg(&["-f", "lavfi", "-i", "anoisesrc=d=3:c=pink:a=0.05:r=44100:seed=2"], &src);
    let get = |name: &str, seed: u32| {
        let r = good(job("roomtone", &d.path().join(name), json!({"file": src, "length": 5, "seed": seed, "gain_db": -6})));
        assert_eq!((r["sample_rate"].as_u64(), r["channels"].as_u64()), (Some(44100), Some(1)));
        std::fs::read(r["output"].as_str().unwrap()).unwrap()
    };
    let (a, b, c) = (get("a", 4), get("b", 4), get("c", 5));
    assert!(a == b && a != c);
}

#[test]
fn refuses_what_it_cannot_use() {
    let d = tempfile::tempdir().unwrap();
    let (silent, busy, video) = (d.path().join("silent.wav"), d.path().join("busy.wav"), d.path().join("v.mp4"));
    ffmpeg(&["-f", "lavfi", "-i", "anullsrc=d=5"], &silent);
    ffmpeg(&["-f", "lavfi", "-i", "aevalsrc='sin(2*PI*300*t)*pow(sin(2*PI*3*t),2)*random(0)':d=6:s=48000"], &busy);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=160x90:d=1", "-c:v", "libx264"], &video);
    let run = |n: &str, c| job("roomtone", &d.path().join(n), c);
    refused(&run("a", json!({"file": silent})), "silent");
    refused(&run("b", json!({"file": silent, "start": 1, "end": 3})), "silent");
    refused(&run("c", json!({"file": busy})), "No steady quiet stretch");
    refused(&run("d", json!({"file": video})), "no sound");
    refused(&run("e", json!({"file": silent, "length": "long"})), "length");
    refused(&run("f", json!({"file": silent, "start": 1, "end": 1.1})), "0.3 seconds");
    refused(&run("g", json!({"file": silent, "audio_track": 4})), "no such audio track");
}

#[test]
fn every_channel_keeps_its_own_sound() {
    // Four channels as a location recorder saves them, each at its own level.
    let d = tempfile::tempdir().unwrap();
    let (raw, src) = (d.path().join("raw.wav"), d.path().join("quad.wav"));
    let mut dice = Dice(4);
    let x: Vec<Vec<f32>> = [0.01, 0.02, 0.04, 0.08].iter().map(|level| (0..5 * RATE).map(|_| dice.next() * level).collect()).collect();
    save(&raw, &x);
    ffmpeg(&["-channel_layout", "quad", "-i", raw.to_str().unwrap(), "-c:a", "pcm_f32le"], &src);
    let r = good(job("roomtone", &d.path().join("a"), json!({"file": src, "start": 0.5, "end": 4.5, "length": 5})));
    // Samples straight from the file, since asking FFmpeg for four channels could remix them.
    let bytes = std::fs::read(r["output"].as_str().unwrap()).unwrap();
    let from = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
    let all: Vec<f32> = bytes[from..].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    let level = |c: usize| decibels(rms(&all.iter().skip(c).step_by(4).copied().collect::<Vec<_>>()));
    let gaps: Vec<f64> = (0..4).map(|c| level(c) - decibels(rms(&x[c]))).collect();
    assert!(gaps.iter().all(|g| g.abs() < 1.5), "each channel against the original, in dB: {gaps:.1?}");
}

/// The names of the speakers, as FFmpeg reads them.
fn layout(file: &Path) -> String {
    let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=channel_layout", "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().into()
}

#[test]
fn new_files_name_the_same_speakers() {
    let d = tempfile::tempdir().unwrap();
    for (n, (name, channels)) in [("3.0", 3), ("quad", 4), ("5.1(side)", 6), ("7.1", 8)].into_iter().enumerate() {
        let (raw, src) = (d.path().join(format!("r{n}.wav")), d.path().join(format!("s{n}.wav")));
        let mut dice = Dice(4 + n as u64);
        save(&raw, &(0..channels).map(|_| (0..RATE).map(|_| dice.next() * 0.02).collect()).collect::<Vec<_>>());
        ffmpeg(&["-channel_layout", name, "-i", raw.to_str().unwrap(), "-c:a", "pcm_f32le"], &src);
        assert_eq!(layout(&src), name);
        let r = good(job("roomtone", &d.path().join(n.to_string()), json!({"file": src, "start": 0, "end": 1, "length": 1})));
        assert_eq!(layout(r["output"].as_str().unwrap().as_ref()), name);
    }
}

/// Talking, then a clean stretch of the room from 20 to 28 seconds.
fn talking(rate: f64, seconds: f64, quiet: impl Fn(f64) -> bool) -> Vec<f32> {
    let mut dice = Dice(9);
    (0..(seconds * rate) as usize).map(|i| {
        let t = i as f64 / rate;
        dice.next() * if quiet(t) { 0.005 } else { (0.2 * (1. + 0.9 * (t * 3. * TAU).sin())) as f32 }
    }).collect()
}

#[test]
fn dithered_silence_is_not_taken_for_the_room() {
    let d = tempfile::tempdir().unwrap();
    let (raw, src) = (d.path().join("raw.wav"), d.path().join("scene.wav"));
    let mut x = talking(48000., 60., |t| (20.0..28.).contains(&t));
    x[..4 * RATE].fill(0.);
    save(&raw, &[x.clone()]);
    ffmpeg(&["-i", raw.to_str().unwrap(), "-c:a", "pcm_s16le", "-dither_method", "triangular"], &src);
    let r = good(job("roomtone", &d.path().join("a"), json!({"file": src, "length": 5})));
    let room = decibels(rms(&x[21 * RATE..27 * RATE]));
    assert!((r["rms_db"].as_f64().unwrap() - room).abs() < 3., "the room is at {room:.0} dB; took {} and made {} dB, notes {}", r["sample"], r["rms_db"], r["notes"]);
}

#[test]
fn a_very_quiet_room_is_still_found_and_a_doubtful_one_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let run = |name: &str, level: f32, clean: bool| {
        let (raw, src) = (d.path().join(format!("{name}.wav")), d.path().join(format!("{name}24.wav")));
        let mut dice = Dice(6);
        let mut slow = 0f32;
        let x: Vec<f32> = (0..20 * RATE).map(|i| {
            let quiet = (8 * RATE..14 * RATE).contains(&i);
            slow = slow * 0.9 + dice.next() * 0.1;
            if quiet || !clean { slow * level } else { slow * (0.3 + 0.28 * (i as f32 / 2500.).sin()) }
        }).collect();
        save(&raw, std::slice::from_ref(&x));
        ffmpeg(&["-i", raw.to_str().unwrap(), "-c:a", "pcm_s24le"], &src);
        (job("roomtone", &d.path().join(format!("o{name}")), json!({"file": src, "length": 5})), decibels(rms(&x[9 * RATE..13 * RATE])))
    };
    // About -84 dB, as a treated studio on a good recorder.
    let (r, room) = run("studio", 0.0005, true);
    let r = good(r);
    println!("room at {room:.1} dB: took {}, made {} dB, notes {}", r["sample"], r["rms_db"], r["notes"]);
    assert!((r["rms_db"].as_f64().unwrap() - room).abs() < 2. && r["notes"].as_array().unwrap().is_empty());
    // Fainter than 16-bit files can hold: used, with a warning.
    let (r, room) = run("faint", 0.0001, true);
    let r = good(r);
    println!("room at {room:.1} dB: took {}, made {} dB, notes {}", r["sample"], r["rms_db"], r["notes"]);
    assert!((r["rms_db"].as_f64().unwrap() - room).abs() < 2. && r["notes"][0].as_str().unwrap().contains("barely louder than digital silence"));
    refused(&run("nothing", 0.0001, false).0, "silent");
}

#[test]
fn the_found_stretch_does_not_drift_at_22050_hz() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("long.wav");
    // Short gaps all through, and one long enough to use at 3472 to 3475 s.
    let x = talking(22050., 3480., |t| (3472.0..3475.).contains(&t) || t % 8. < 0.6 && t < 3460.);
    let mut child = Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "f32le", "-ar", "22050", "-ac", "1", "-i", "pipe:0", "-c:a", "pcm_f32le"]).arg(&src).stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for part in x.chunks(1 << 16) { pipe.write_all(&part.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).unwrap() }
    drop(pipe);
    assert!(child.wait().unwrap().success());
    let r = good(job("roomtone", &d.path().join("a"), json!({"file": src, "length": 5})));
    let (a, b) = (r["sample"]["start"].as_f64().unwrap(), r["sample"]["end"].as_f64().unwrap());
    assert!(a >= 3471.95 && b <= 3475.05, "the quiet stretch is 3472 to 3475 s, but {a} to {b} was used");
}

#[test]
fn channels_that_cancel_are_still_heard_and_compared() {
    // One side of the cable wired the wrong way round.
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("anti.wav");
    let mut dice = Dice(12);
    let x: Vec<f32> = (0..6 * RATE).map(|_| dice.next() * 0.03).collect();
    save(&src, &[x.clone(), x.iter().map(|v| -v).collect()]);
    let r = good(job("roomtone", &d.path().join("a"), json!({"file": src, "length": 5})));
    let new = sound(r["output"].as_str().unwrap().as_ref(), 2);
    println!("inverted stereo: {} against {:.1} dB, match {}", r["rms_db"], decibels(rms(&x)), r["match"]);
    assert!((decibels(rms(&new[0])) - decibels(rms(&x))).abs() < 1. && r["match"]["bands"].as_u64().unwrap() > 40);
    assert!(new[0].iter().zip(&new[1]).all(|(a, b)| (a + b).abs() < 1e-4), "the sides should stay opposite");
}
