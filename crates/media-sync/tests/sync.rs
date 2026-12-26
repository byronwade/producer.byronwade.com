//! NLE-11: known offsets and clock errors through different microphones, rooms and levels.
//! FFmpeg makes the drift and colouring, so nothing here shares code with the crate.
mod common;
use common::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// One scene, long enough to cut different cameras from. Made once per test run.
fn scene() -> &'static Path {
    static SCENE: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &SCENE
        .get_or_init(|| {
            let folder = tempfile::tempdir().unwrap();
            let file = speech(&folder.path().join("scene.wav"), 200., 11, "slt");
            (folder, file)
        })
        .1
}

struct Camera {
    from: f64,
    to: f64,
    /// The recorder's own idea of 48000 Hz. Higher makes a shorter file.
    clock: f64,
    /// Pink noise and voice level; equal numbers are about 0 dB.
    noise: f64,
    volume: f64,
}

impl Camera {
    fn make(&self, scene: &Path, target: &Path) {
        // A thin, echoing, noisy camera microphone.
        let filter = format!(
            "[0:a]atrim={}:{},asetpts=N/SR/TB,asetrate={},aresample=48000,highpass=f=250,lowpass=f=5000,\
             aecho=0.8:0.7:23|61|140:0.5|0.35|0.2,volume={}[a];[a][1:a]amix=inputs=2:duration=first:normalize=0",
            self.from, self.to, self.clock, self.volume);
        ffmpeg(&["-i", text(scene), "-f", "lavfi", "-i", &format!("anoisesrc=r=48000:a={}:c=pink:seed=9", self.noise),
            "-filter_complex", &filter, "-c:a", "pcm_s16le", text(target)]);
    }
}

fn cut(source: &Path, from: f64, to: f64, target: &Path) -> PathBuf {
    ffmpeg(&["-i", text(source), "-af", &format!("atrim={from}:{to},asetpts=N/SR/TB"), "-c:a", "pcm_s16le", text(target)]);
    target.to_path_buf()
}

fn sync(folder: &Path, reference: &Path, cameras: &[&Path], extra: Value) -> Value {
    let mut config = json!({"reference": reference, "cameras": cameras});
    config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let mut n = 0;
    while folder.join(format!("job-{n}")).exists() {
        n += 1;
    }
    run("sync", &folder.join(format!("job-{n}")), &config).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn refused(r: &Value, word: &str) {
    let camera = &r["cameras"][0];
    println!("refused: {}", camera["reason"]);
    assert_eq!(camera["synced"], false, "{camera}");
    assert!(camera["reason"].as_str().unwrap().contains(word), "{camera}");
}

/// Decode to 48 kHz mono and find the delay between two files near `at` by plain correlation, in ms.
fn delay_at(a: &Path, b: &Path, at: f64) -> f64 {
    let read = |file: &Path| -> Vec<f64> {
        let out = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-ss", &format!("{at}"), "-t", "3", "-i", text(file), "-af", "highpass=f=400,lowpass=f=3500", "-ac", "1", "-ar", "48000", "-f", "f32le", "-"])
            .output().unwrap();
        out.stdout.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64).collect()
    };
    let (a, b) = (read(a), read(b));
    let reach = 480;
    let n = a.len().min(b.len()) - 2 * reach;
    let best = (0..=2 * reach)
        .map(|d| (a[reach..reach + n].iter().zip(&b[d..]).map(|(x, y)| x * y).sum::<f64>(), d))
        .max_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
    (best.1 as f64 - reach as f64) / 48.
}

#[test]
fn different_microphones_offsets_and_drift() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 0., 150., &d.join("ref.wav"));
    println!("{:>8} {:>9} {:>22} {:>16} {:>18} {:>6}", "offset", "drift ppm", "offset error ms", "ppm error", "left at ends ms", "conf");
    for (n, (from, to, clock, noise, volume)) in [
        (12.345, 132.345, 48000., 0.002, 0.2),
        (3.21, 143.21, 48005., 0.02, 0.2),
        (40.007, 100.007, 47995., 0.05, 0.2),
        (0.5, 149.5, 48012., 0.0005, 0.01), // very quiet camera
        (90., 190., 47990., 0.2, 0.3),      // noisy, and runs on past the reference
        (75.5, 95.5, 48003., 0.02, 0.3),    // short clip
        (20., 140., 48030., 0.02, 0.2),     // extreme clock
    ].into_iter().enumerate() {
        let file = d.join(format!("cam-{n}.wav"));
        Camera { from, to, clock, noise, volume }.make(scene(), &file);
        let r = sync(d, &reference, &[&file], json!({}));
        let c = &r["cameras"][0];
        // A clock at 48005 packs 48005 real samples into each stated 48000, so the file runs short.
        let ppm = (48000. / clock - 1.) * 1e6;
        let (offset, drift) = (f(&c["offset_seconds"]), f(&c["drift_ppm"]));
        let (start, end) = (f(&c["residual"]["start"]["ms"]), f(&c["residual"]["end"]["ms"]));
        println!("{from:>8} {ppm:>9.1} {:>22.3} {:>16.2} {start:>9.3} {end:>8.3} {:>6} {}", (offset - from) * 1000., drift - ppm, c["confidence"], c["reason"]);
        assert_eq!(c["synced"], true, "{c}");
        assert!((offset - from).abs() < 0.001 && (drift - ppm).abs() < 3.);
        assert!(start.abs() < 1. && end.abs() < 1.);
    }
}

#[test]
fn recordings_that_only_share_a_few_seconds() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 0., 100., &d.join("ref.wav"));
    for shared in [7., 10., 16.] {
        let file = d.join(format!("cam-{shared}.wav"));
        Camera { from: 100. - shared, to: 200. - shared, clock: 48002., noise: 0.01, volume: 0.3 }.make(scene(), &file);
        let c = sync(d, &reference, &[&file], json!({}))["cameras"][0].clone();
        println!("{shared} s shared: offset error {:.3} ms, drift {} (true -41.7), confidence {}", (f(&c["offset_seconds"]) - 100. + shared) * 1000., c["drift_ppm"], c["confidence"]);
        assert!((f(&c["offset_seconds"]) - 100. + shared).abs() < 0.001, "{c}");
    }
}

fn level(samples: &[f32]) -> f64 {
    10. * (samples.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / samples.len() as f64).log10()
}

/// More and more camera noise. It may give up, but it must never place the camera wrongly.
#[test]
fn noise_ends_in_a_refusal_not_a_wrong_answer() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 0., 150., &d.join("ref.wav"));
    let make = |volume: f64, noise: f64, name: &str| {
        let file = d.join(name);
        Camera { from: 10.5, to: 130.5, clock: 48004., noise, volume }.make(scene(), &file);
        file
    };
    for volume in [0.2, 0.1, 0.05, 0.03, 0.02, 0.014, 0.01, 0.005] {
        let signal = level(&read_wav(&make(volume * 10., 0., "voice.wav"))) - 20.;
        let hiss = level(&read_wav(&make(0., 0.02, "hiss.wav")));
        let c = sync(d, &reference, &[&make(volume, 0.02, "cam.wav")], json!({}))["cameras"][0].clone();
        println!("voice {:>5.1} dB against noise: synced {}, offset error {:.3} ms, confidence {}", signal - hiss, c["synced"],
            (f(&c["offset_seconds"]) - 10.5) * 1000., c["confidence"]);
        assert!(c["synced"] == false || (f(&c["offset_seconds"]) - 10.5).abs() < 0.001, "{c}");
        assert!(c["synced"] == true || signal - hiss < 0., "gave up while the voice was louder than the noise");
    }
}

#[test]
fn camera_that_started_first() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 60., 120., &d.join("ref.wav"));
    let file = d.join("cam.wav");
    Camera { from: 5., to: 195., clock: 48000., noise: 0.01, volume: 0.3 }.make(scene(), &file);
    let r = sync(d, &reference, &[&file], json!({}));
    assert!((f(&r["cameras"][0]["offset_seconds"]) + 55.).abs() < 0.001, "{r}");
}

#[test]
fn aligned_copy_checked_from_outside() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 0., 180., &d.join("ref.wav"));
    let file = d.join("cam.wav");
    Camera { from: 7.7, to: 172.7, clock: 48010., noise: 0.005, volume: 0.4 }.make(scene(), &file);
    let before = (std::fs::read(&reference).unwrap(), std::fs::read(&file).unwrap());
    let r = sync(d, &reference, &[&file], json!({"render": true}));
    let copy = PathBuf::from(r["cameras"][0]["aligned"]["file"].as_str().unwrap());
    // Without the clock correction the end would be 34 ms out.
    let (start, end) = (delay_at(&reference, &copy, 9.), delay_at(&reference, &copy, 168.));
    println!("outside check of the copy: {start:.3} ms at the start, {end:.3} ms at the end; job says {}", r["cameras"][0]["aligned"]);
    assert!(start.abs() < 1. && end.abs() < 1.);
    assert!((f(&r["cameras"][0]["aligned"]["seconds"]) - 180.).abs() < 0.01);
    assert!(before == (std::fs::read(&reference).unwrap(), std::fs::read(&file).unwrap()), "originals changed");
}

#[test]
fn unrelated_and_non_overlapping_sound_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 0., 80., &d.join("ref.wav"));
    // Same voice, same room, another moment.
    refused(&sync(d, &reference, &[&cut(scene(), 90., 170., &d.join("later.wav"))], json!({})), "No matching sound");
    // Different words from the same and another voice.
    for (seed, voice) in [(91, "slt"), (92, "kal"), (93, "rms")] {
        let other = speech(&d.join(format!("{seed}.wav")), 80., seed, voice);
        refused(&sync(d, &reference, &[&other], json!({})), "No matching sound");
    }
    let hiss = |seed: u64| {
        let mut m = Mix::new(60., seed);
        m.noise(0.2);
        write_wav(&d.join(format!("hiss-{seed}.wav")), &m.samples)
    };
    refused(&sync(d, &hiss(1), &[&hiss(2)], json!({})), "No matching sound");
    // Barely two seconds in common.
    refused(&sync(d, &reference, &[&cut(scene(), 78., 150., &d.join("edge.wav"))], json!({})), "No matching sound");
}

fn song(seconds: f64, bpm: f64, roots: &[f64], seed: u64) -> Mix {
    let mut m = Mix::new(seconds, 1); // same seed: identical drum samples every time
    let beat = 60. / bpm;
    // One bar rendered once and repeated exactly, as a loop in music software is.
    let bar = (beat * 4. * RATE as f64).round() as usize;
    m.kick(0., 0.6);
    m.snare(beat, 0.4);
    m.kick(beat * 2., 0.6);
    m.snare(beat * 3., 0.4);
    roots.iter().enumerate().for_each(|(i, r)| m.chord(beat * i as f64, beat * 0.9, *r, 0.3));
    for i in bar..m.samples.len() {
        m.samples[i] = m.samples[i - bar];
    }
    m.rng = Rng(seed);
    m
}

#[test]
fn repeating_music_is_refused_unless_something_tells_it_apart() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let chords = [220., 174.6, 261.6, 196.];
    let mut a = song(90., 120., &chords, 5);
    a.noise(0.01);
    let whole = write_wav(&d.join("loop.wav"), &a.samples);
    let mut b = song(90., 120., &chords, 6);
    b.noise(0.01);
    let start = 21 * RATE;
    let camera = write_wav(&d.join("loop-cam.wav"), &b.samples[start..start + 40 * RATE]);
    refused(&sync(d, &whole, &[&camera], json!({})), "repeats");
    // Another song with the very same drum hits and tempo.
    let mut other = song(60., 120., &[146.8, 130.8, 110., 164.8], 7);
    other.noise(0.01);
    let other = write_wav(&d.join("other.wav"), &other.samples);
    let r = sync(d, &whole, &[&other], json!({}));
    println!("same drums, other chords: {}", r["cameras"][0]["reason"]);
    assert_eq!(r["cameras"][0]["synced"], false);
    // Someone talking over the loop makes one position stand out.
    let talk = read_wav(scene());
    let mut mixed = a.samples.clone();
    mixed.iter_mut().zip(&talk).for_each(|(s, t)| *s = *s * 0.5 + t);
    let reference = write_wav(&d.join("talk.wav"), &mixed);
    let camera = d.join("talk-cam.wav");
    Camera { from: 21., to: 61., clock: 48003., noise: 0.01, volume: 0.4 }.make(&reference, &camera);
    let r = sync(d, &reference, &[&camera], json!({}));
    println!("talking over a loop: {}", r["cameras"][0]);
    assert!((f(&r["cameras"][0]["offset_seconds"]) - 21.).abs() < 0.001);
}

fn video(sound: Option<&Path>, code: &str, target: &Path) -> PathBuf {
    let mut args = vec!["-f", "lavfi", "-i", "color=s=64x64:r=25:d=60"];
    if let Some(s) = sound {
        args.extend(["-i", text(s), "-c:a", "aac", "-shortest"]);
    }
    args.extend(["-c:v", "mpeg4", "-timecode", code, text(target)]);
    ffmpeg(&args);
    target.to_path_buf()
}

#[test]
fn timecode_when_it_agrees_and_sound_when_it_does_not() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    // A recorder stamped 10:00:00 with a sample-count Broadcast WAV start.
    let reference = d.join("recorder.wav");
    let stamp = format!("time_reference={}", 36000 * 48000u64);
    ffmpeg(&["-i", text(scene()), "-t", "100", "-c:a", "pcm_s16le", "-write_bext", "1", "-metadata", &stamp, text(&reference)]);
    let sound = d.join("cam.wav");
    Camera { from: 20., to: 80., clock: 48000., noise: 0.01, volume: 0.4 }.make(scene(), &sound);

    let right = video(Some(&sound), "10:00:20:00", &d.join("right.mov"));
    let r = sync(d, &reference, &[&right], json!({}));
    let c = &r["cameras"][0];
    println!("agreeing: {c}");
    assert_eq!(c["method"], "timecode and waveform");
    assert!((f(&c["offset_seconds"]) - 20.).abs() < 0.001);

    let wrong = video(Some(&sound), "10:00:31:00", &d.join("wrong.mov"));
    let c = sync(d, &reference, &[&wrong], json!({}))["cameras"][0].clone();
    println!("disagreeing: {}", c["warnings"]);
    assert_eq!((c["method"].as_str(), c["timecode"]["agrees"].as_bool()), (Some("waveform"), Some(false)));
    assert!((f(&c["offset_seconds"]) - 20.).abs() < 0.001);

    let mute = video(None, "10:00:20:00", &d.join("mute.mov"));
    let c = sync(d, &reference, &[&mute], json!({}))["cameras"][0].clone();
    assert_eq!((c["method"].as_str(), &c["confidence"]), (Some("timecode"), &Value::Null));
    assert!((f(&c["offset_seconds"]) - 20.).abs() < 0.04 && c["warnings"][0].is_string());

    let late = video(Some(&cut(scene(), 120., 180., &d.join("late.wav"))), "11:00:00:00", &d.join("late.mov"));
    refused(&sync(d, &reference, &[&late], json!({})), "do not overlap");
    refused(&sync(d, &reference, &[&late], json!({"method": "timecode"})), "do not overlap");
    refused(&sync(d, scene(), &[&right], json!({"method": "timecode"})), "timecode");
}

#[test]
fn timecode_settles_a_repeating_loop() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let chords = [220., 174.6, 261.6, 196.];
    let mut a = song(90., 120., &chords, 5);
    a.noise(0.01);
    let plain = write_wav(&d.join("loop.wav"), &a.samples);
    let reference = d.join("recorder.wav");
    ffmpeg(&["-i", text(&plain), "-c:a", "pcm_s16le", "-write_bext", "1", "-metadata", &format!("time_reference={}", 36000 * 48000u64), text(&reference)]);
    let mut b = song(90., 120., &chords, 6);
    b.noise(0.01);
    let sound = write_wav(&d.join("cam.wav"), &b.samples[21 * RATE..61 * RATE]);
    let camera = video(Some(&sound), "10:00:21:00", &d.join("cam.mov"));
    let c = sync(d, &reference, &[&camera], json!({}))["cameras"][0].clone();
    println!("{c}");
    assert!((f(&c["offset_seconds"]) - 21.).abs() < 0.002);
}

#[test]
fn sound_that_starts_late_in_the_file_keeps_its_place() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let sound = cut(scene(), 30., 80., &d.join("part.wav"));
    let file = d.join("late-audio.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "color=s=64x64:r=25:d=52", "-itsoffset", "1.5", "-i", text(&sound), "-map", "0:v", "-map", "1:a", "-c:v", "mpeg4", "-c:a", "aac", text(&file)]);
    let c = sync(d, scene(), &[&file], json!({}))["cameras"][0].clone();
    println!("offset {} expected 28.5", c["offset_seconds"]);
    assert!((f(&c["offset_seconds"]) - 28.5).abs() < 0.002, "{c}");
}

#[test]
fn a_camera_that_dropped_sound_is_flagged() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    for (n, (gap, at)) in [(3., 100.), (0.02, 80.)].into_iter().enumerate() {
        let file = d.join(format!("gap-{n}.wav"));
        ffmpeg(&["-i", text(scene()), "-af", &format!("asetnsamples=n=48,aselect='not(between(t,{at},{}))',asetpts=N/SR/TB", at + gap), text(&file)]);
        let c = sync(d, scene(), &[&file], json!({}))["cameras"][0].clone();
        println!("{gap} s lost: confidence {} worst {} {}", c["confidence"], c["residual"]["worst_ms"], c["warnings"]);
        assert_eq!(c["synced"], true, "{c}");
        assert!(!c["warnings"].as_array().unwrap().is_empty());
    }
}

#[test]
fn many_cameras_and_bad_input() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let good = cut(scene(), 10., 60., &d.join("good.wav"));
    let quiet = write_wav(&d.join("quiet.wav"), &vec![0.; RATE * 20]);
    let notes = d.join("notes.txt");
    std::fs::write(&notes, "not media").unwrap();
    let r = sync(d, scene(), &[&good, &quiet, &notes], json!({}));
    println!("{}", r["cameras"]);
    assert_eq!((&r["synced"], &r["refused"]), (&json!(1), &json!(2)));
    let bad = [json!({}), json!({"reference": scene(), "cameras": []}), json!({"reference": scene(), "cameras": ["cam.wav"]}),
        json!({"reference": scene(), "cameras": [good], "method": "magic"}), json!({"reference": scene(), "cameras": [good], "render": "yes"})];
    for (n, config) in bad.iter().enumerate() {
        println!("{}", run("sync", &d.join(format!("bad-{n}")), config).unwrap_err());
    }
}

/// Two takes with different words over one backing track. Its drums and chords loop, a quiet
/// melody does not. The first take ends, and the second begins, with `bare` seconds of music alone.
fn takes_over_a_loop(folder: &Path, bare: f64) -> Value {
    let step = 15. / 104.;
    let mut m = Mix::new(80., 1);
    for i in 0..32 {
        let (at, hit) = (i as f64 * step, |p: &str| p.as_bytes()[i % 16] == b'x');
        if hit("x.....x.x.......") { m.kick(at, 0.6) }
        if hit("....x.......x...") { m.snare(at, 0.4) }
        if hit("x.x.x.x.x.x.x.x.") { m.hat(at, 0.12) }
        if i % 4 == 0 { m.chord(at, step * 3.8, [220., 174.6, 261.6, 196., 146.8, 164.8, 130.8, 196.][i / 4], 0.12) }
    }
    let round = (step * 32. * RATE as f64).round() as usize;
    for i in round..m.samples.len() {
        m.samples[i] = m.samples[i - round];
    }
    m.rng = Rng(3);
    for _ in 0..260 {
        let (at, pitch) = (m.rng.between(0., 79.), m.rng.between(300., 2000.));
        m.chord(at, 0.4, pitch, 0.06);
    }
    let take = |seed: u64, talks: &dyn Fn(f64) -> bool| {
        let talk = read_wav(&speech(&folder.join(format!("talk-{seed}.wav")), 80., seed, "slt"));
        let voice = |i: usize| if talks(i as f64 / RATE as f64) { talk[i] } else { 0. };
        let mixed: Vec<f32> = m.samples.iter().enumerate().map(|(i, b)| 0.8 * (0.4 * b + voice(i))).collect();
        write_wav(&folder.join(format!("take-{seed}.wav")), &mixed)
    };
    let (first, second) = (take(71, &|t| t < 80. - bare), take(72, &|t| t > bare));
    let c = sync(folder, &first, &[&second], json!({}))["cameras"][0].clone();
    println!("{bare} s of music alone: {c}");
    c
}

/// Six seconds of bare loop must not beat the position that explains the whole take.
#[test]
fn a_repeating_part_does_not_beat_the_whole_take() {
    let folder = tempfile::tempdir().unwrap();
    let c = takes_over_a_loop(folder.path(), 4.);
    assert!(c["synced"] == true && f(&c["offset_seconds"]).abs() < 0.001);
    let c = takes_over_a_loop(folder.path(), 7.);
    assert!(c["synced"] == false || f(&c["offset_seconds"]).abs() < 0.001);
}

#[test]
fn a_paused_camera_comes_back_as_parts() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let all = read_wav(scene());
    let cut = |a: f64, b: f64| all[(a * RATE as f64) as usize..(b * RATE as f64) as usize].to_vec();
    let camera = write_wav(&d.join("cam.wav"), &[cut(20., 80.), cut(82., 135.), cut(138., 195.)].concat());
    let c = sync(d, scene(), &[&camera], json!({"render": true}))["cameras"][0].clone();
    println!("{c}");
    let parts = c["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 3);
    for (p, (start, offset)) in parts.iter().zip([(0., 20.), (60., 22.), (113., 25.)]) {
        assert!((f(&p["camera_start"]) - start).abs() < 1.5 && (f(&p["offset_seconds"]) - offset).abs() < 0.002, "{p}");
    }
    // One copy cannot be right for all three, and the ends must say how far out they would be.
    assert!(c["aligned"].is_null() && std::fs::read_dir(d.join("job-0")).unwrap().count() == 1);
    let main = f(&c["offset_seconds"]);
    assert!((f(&c["residual"]["start"]["ms"]) - (20. - main) * 1000.).abs() < 2.);
    assert!((f(&c["residual"]["end"]["ms"]) - (25. - main) * 1000.).abs() < 2.);
}

#[test]
fn each_file_can_use_its_own_audio_track() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let reference = cut(scene(), 0., 100., &d.join("ref.wav"));
    let sound = cut(scene(), 10., 60., &d.join("part.wav"));
    let camera = d.join("two.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "anoisesrc=d=50:a=.01", "-i", text(&sound), "-map", "0:a", "-map", "1:a", "-c:a", "pcm_s16le", text(&camera)]);
    let own = json!({"file": camera, "audio_track": 1});
    let gone = d.join("gone.wav");
    let r = run("sync", &d.join("job"), &json!({"reference": reference, "cameras": [own, gone, camera]})).unwrap();
    let c = &r["cameras"];
    println!("{c}");
    assert!((f(&c[0]["offset_seconds"]) - 10.).abs() < 0.001);
    assert!(c[1]["synced"] == false && c[1]["reason"].as_str().unwrap().contains("gone.wav"));
    assert_eq!(c[2]["synced"], false);
    for (n, (key, value, word)) in [("audio_track", json!(1), "no audio track 1"), ("audio_track", json!(0.9), "whole"), ("trak", json!(1), "Unknown")].into_iter().enumerate() {
        let e = run("sync", &d.join(format!("bad-{n}")), &json!({"reference": reference, "cameras": [camera], key: value})).unwrap_err();
        println!("{e}");
        assert!(e.contains(word));
    }
}

/// cargo test --test sync -- --ignored --nocapture
#[test]
#[ignore = "two hours of sound"]
fn an_hour() {
    let folder = tempfile::tempdir().unwrap();
    let d = folder.path();
    let mut m = Mix::new(3600., 3);
    let mut t = 0.;
    while t < 3599. {
        let (kind, gain, pitch) = (m.rng.next(), m.rng.between(0.05, 0.4), m.rng.between(90., 700.));
        let length = m.rng.between(0.1, 0.8);
        match kind {
            k if k < 0.6 => m.chord(t, length, pitch, gain),
            k if k < 0.8 => m.snare(t, gain),
            _ => m.kick(t, gain),
        }
        t += m.rng.between(0.05, 0.7);
    }
    let scene = write_wav(&d.join("scene.wav"), &m.samples);
    let camera = d.join("cam.wav");
    Camera { from: 15.25, to: 3590., clock: 48003., noise: 0.02, volume: 0.3 }.make(&scene, &camera);
    for render in [false, true] {
        let clock = std::time::Instant::now();
        let r = sync(d, &scene, &[&camera], json!({"render": render}));
        let c = &r["cameras"][0];
        println!("one hour, render {render}: {:.1} s, offset error {:.3} ms, drift {} ppm (true -62.496), ends {}", clock.elapsed().as_secs_f64(),
            (f(&c["offset_seconds"]) - 15.25) * 1000., c["drift_ppm"], c["residual"]);
        assert!((f(&c["offset_seconds"]) - 15.25).abs() < 0.001 && f(&c["residual"]["end"]["ms"]).abs() < 1.);
        if render {
            let copy = PathBuf::from(c["aligned"]["file"].as_str().unwrap());
            println!("outside check: {:.3} ms at the start, {:.3} ms at the end", delay_at(&scene, &copy, 20.), delay_at(&scene, &copy, 3580.));
        }
    }
}
