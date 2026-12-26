mod common;
use common::*;
use serde_json::json;
use std::path::Path;

fn read(file: &Path, track: usize, channels: usize) -> Vec<Vec<f64>> {
    // `-c copy` style reading: no layout filter may touch the order, so decode to raw floats only.
    let b = output(&["-i", file.to_str().unwrap(), "-map", &format!("0:a:{track}"), "-f", "f32le", "-"]);
    let x: Vec<f64> = b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64).collect();
    (0..channels).map(|c| x.iter().skip(c).step_by(channels).copied().collect()).collect()
}
/// Strength of one frequency in a channel, by correlation.
fn tone(x: &[f64], hz: f64) -> f64 {
    let (mut s, mut c) = (0., 0.);
    let x = &x[4800..x.len() - 4800];
    for (i, v) in x.iter().enumerate() { let p = i as f64 * hz * std::f64::consts::TAU / 48000.; s += v * p.sin(); c += v * p.cos() }
    2. * (s * s + c * c).sqrt() / x.len() as f64
}
/// Integrated loudness from the BS.1770 tables, with the surround weights.
fn lufs(x: &[Vec<f64>]) -> f64 {
    let weights: &[f64] = if x.len() == 6 { &[1., 1., 1., 0., 1.41, 1.41] } else { &[1., 1.] };
    let stages = [([1.53512485958697, -2.69169618940638, 1.19839281085285], [-1.69065929318241, 0.73248077421585]), ([1., -2., 1.], [-1.99004745483398, 0.99007225036621])];
    let mut power = vec![0.; x[0].len()];
    for (ch, w) in x.iter().zip(weights) {
        let mut y = ch.clone();
        for (b, a) in stages {
            let (mut z1, mut z2) = (0., 0.);
            for v in &mut y { let i = *v; let o = b[0] * i + z1; z1 = b[1] * i - a[0] * o + z2; z2 = b[2] * i - a[1] * o; *v = o }
        }
        for (p, v) in power.iter_mut().zip(y) { *p += w * v * v }
    }
    let blocks: Vec<f64> = (0..).map(|i| i * 4800).take_while(|i| i + 19200 <= power.len()).map(|i| power[i..i + 19200].iter().sum::<f64>() / 19200.).collect();
    let db = |p: f64| 10. * p.log10() - 0.691;
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let loud: Vec<f64> = blocks.into_iter().filter(|b| db(*b) > -70.).collect();
    let gate = db(mean(&loud)) - 10.;
    db(mean(&loud.into_iter().filter(|b| db(*b) > gate).collect::<Vec<_>>()))
}
// One tone for each speaker: L R C LFE Ls Rs.
const HZ: [f64; 6] = [400., 600., 900., 60., 1300., 1700.];
const LEVEL: [f64; 6] = [0.2, 0.18, 0.15, 0.25, 0.1, 0.08];
fn mix(order: [usize; 6]) -> String {
    let parts: Vec<String> = order.iter().map(|&i| format!("{}*sin(2*PI*{}*t)", LEVEL[i], HZ[i])).collect();
    format!("aevalsrc='{}':c=5.1:s=48000:d=6", parts.join("|"))
}
const PICTURE: [&str; 4] = ["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24000/1001:d=6"];

fn check_order(file: &Path, track: usize) {
    let x = read(file, track, 6);
    for (c, ch) in x.iter().enumerate() {
        for (i, hz) in HZ.iter().enumerate() {
            let t = tone(ch, *hz);
            if i == c { assert!((t / LEVEL[i] - 1.).abs() < 0.02, "channel {c} should hold {hz} Hz at {}, has {t}", LEVEL[i]) }
            else { assert!(t < 0.002, "channel {c} also holds {hz} Hz at {t}") }
        }
    }
}

#[test]
fn surround_order_downmix_and_loudness() {
    let d = tempfile::tempdir().unwrap();
    // The same mix in the usual order and in film order (L C R Ls Rs LFE), which the file cannot tell apart.
    for (name, order) in [("smpte", [0, 1, 2, 3, 4, 5]), ("film", [0, 2, 1, 4, 5, 3])] {
        let src = d.path().join(format!("{name}.mov"));
        let graph = mix(order);
        ffmpeg(&[&PICTURE[..], &["-f", "lavfi", "-i", &graph, "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "pcm_s24le"]].concat(), &src);
        for format in ["prores-422", "hevc", "dpx"] {
            let r = good("master", &d.path().join(format!("{name}-{format}")), json!({"file": src, "format": format, "audio": {"source_order": name}}));
            let folder = path(&r["manifest"]).parent().unwrap().to_path_buf();
            let places = if format == "dpx" { [(folder.join("master-5.1.wav"), 0), (folder.join("master-stereo.wav"), 0)] } else { [(path(&r["output"]), 0), (path(&r["output"]), 1)] };
            check_order(&places[0].0, places[0].1);
            // BS.775: Lo = L + 0.7071 C + 0.7071 Ls, without LFE.
            let s = read(&places[1].0, places[1].1, 2);
            let half = 0.5f64.sqrt();
            for (ch, own, back) in [(0, 0, 4), (1, 1, 5)] {
                for i in 0..6 {
                    let want = if i == own { LEVEL[i] } else if i == 2 || i == back { LEVEL[i] * half } else { 0. };
                    assert!((tone(&s[ch], HZ[i]) - want).abs() < 0.004, "downmix channel {ch}, {} Hz", HZ[i]);
                }
            }
            let six = read(&places[0].0, places[0].1, 6);
            // 143 or 144 frames at 23.976 must be the same length of sound, to the sample where the format allows it.
            let want = (r["picture"]["frames"].as_u64().unwrap() * 48000 * 1001).div_ceil(24000) as i64;
            let slack = if format == "hevc" { 1100 } else { 1 };
            assert!((six[0].len() as i64 - want).abs() <= slack, "{format}: {} samples, wanted {want}", six[0].len());
            for (x, got) in [(lufs(&six), &r["sound"][0]), (lufs(&s), &r["sound"][1])] {
                println!("{name} {format} {}: separate meter {x:.2} LUFS, reported {}", got["layout"], got["lufs"]);
                assert!((got["lufs"].as_f64().unwrap() - x).abs() < 0.15);
            }
        }
        if name == "film" {
            // Control: read in the wrong order, the check must notice.
            let r = good("master", &d.path().join("wrong"), json!({"file": src}));
            assert!(tone(&read(&path(&r["output"]), 0, 6)[1], HZ[1]) < 0.002);
        }
    }
}

#[test]
fn channel_files_targets_and_peaks() {
    let d = tempfile::tempdir().unwrap();
    let video = d.path().join("silent.mov");
    ffmpeg(&[&PICTURE[..], &["-c:v", "libx264", "-preset", "ultrafast"]].concat(), &video);
    let mut files = serde_json::Map::new();
    for (i, name) in ["L", "R", "C", "LFE", "Ls", "Rs"].iter().enumerate() {
        let f = d.path().join(format!("{name}.wav"));
        ffmpeg(&["-f", "lavfi", "-i", &format!("aevalsrc='{}*sin(2*PI*{}*t)':s=48000:d=6", LEVEL[i], HZ[i]), "-c:a", "pcm_s24le"], &f);
        files.insert(name.to_string(), json!(f));
    }
    let r = good("master", &d.path().join("files"), json!({"file": video, "audio": {"files": files}}));
    check_order(&path(&r["output"]), 0);
    let r = good("master", &d.path().join("target"), json!({"file": video, "audio": {"files": files, "target_lufs": -24}}));
    for (t, n) in [(0, 6), (1, 2)] {
        let x = lufs(&read(&path(&r["output"]), t, n));
        println!("target -24: {x:.2} LUFS");
        assert!((x + 24.).abs() < 0.2);
    }
    // A mix that would clip when folded down: the stereo is lowered, the 5.1 is not.
    let loud = d.path().join("loud.mov");
    ffmpeg(&[&PICTURE[..], &["-f", "lavfi", "-i", "aevalsrc='0.8*sin(2*PI*400*t)|0.8*sin(2*PI*400*t)|0.8*sin(2*PI*400*t)|0|0.8*sin(2*PI*400*t)|0.8*sin(2*PI*400*t)':c=5.1:s=48000:d=6", "-c:v", "libx264", "-c:a", "pcm_s24le"]].concat(), &loud);
    let r = good("master", &d.path().join("loud"), json!({"file": loud}));
    let top = |t, n| read(&path(&r["output"]), t, n)[0].iter().fold(0f64, |a, b| a.max(b.abs()));
    println!("5.1 peak {:.3}, stereo peak {:.3}, notes {}", top(0, 6), top(1, 2), r["notes"]);
    assert!((top(0, 6) - 0.8).abs() < 0.002 && (top(1, 2) - 0.891).abs() < 0.01);
    assert!(r["notes"].to_string().contains("downmix was lowered"));
}

#[test]
fn sound_that_starts_late_stays_in_step() {
    let d = tempfile::tempdir().unwrap();
    // A click with a flash at 2 s, in a file whose sound track begins 0.5 s after the picture.
    let src = d.path().join("late.mkv");
    ffmpeg(&["-f", "lavfi", "-i", "color=black:s=320x180:r=25:d=4,drawbox=t=fill:c=white:enable='eq(n,50)'", "-itsoffset", "0.5", "-f", "lavfi", "-i", "aevalsrc='if(between(t,1.5,1.52),0.8,0)':s=48000:d=3,aformat=channel_layouts=stereo",
        "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "pcm_s16le"], &src);
    let r = good("master", &d.path().join("m"), json!({"file": src}));
    let x = read(&path(&r["output"]), 0, 2);
    let click = x[0].iter().position(|v| v.abs() > 0.4).unwrap();
    println!("click at sample {click}, flash at {}", 2 * 48000);
    assert!((click as i64 - 96000).abs() < 48, "{click}");
    assert_eq!(x[0].len(), 4 * 48000);
}

#[test]
fn refuses_sound_it_cannot_do() {
    let d = tempfile::tempdir().unwrap();
    let stereo = d.path().join("stereo.mov");
    ffmpeg(&[&PICTURE[..], &["-f", "lavfi", "-i", "sine=d=6,aformat=channel_layouts=stereo", "-c:v", "libx264", "-c:a", "aac"]].concat(), &stereo);
    refused("master", &d.path().join("a"), json!({"file": stereo, "audio": {"layouts": ["5.1", "stereo"]}}), "never made up from stereo");
    refused("master", &d.path().join("b"), json!({"file": stereo, "audio": {"track": 4}}), "no such audio track");
    refused("master", &d.path().join("c"), json!({"file": stereo, "audio": {"source_order": "dolby"}}), "source_order");
    let wide = d.path().join("71.mov");
    ffmpeg(&[&PICTURE[..], &["-f", "lavfi", "-i", "anullsrc=cl=7.1:d=6", "-shortest", "-c:v", "libx264", "-c:a", "pcm_s16le"]].concat(), &wide);
    refused("master", &d.path().join("d"), json!({"file": wide}), "7.1 and object sound");
    // No sound at all is fine.
    let r = good("master", &d.path().join("e"), json!({"file": stereo, "audio": false}));
    assert_eq!(r["sound"], json!([]));
}

#[test]
fn a_short_channel_file_does_not_silence_the_others() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    clip(&p("a.mov"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:r=10:d=4", "-c:v", "ffv1"], &p("v.mkv"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=4:r=48000"], &p("l.wav"));
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=1:r=48000"], &p("r.wav"));
    let r = good("master", &p("m"), json!({"file": p("v.mkv"), "audio": {"files": {"L": p("l.wav"), "R": p("r.wav")}}}));
    let s = output(&["-ss", "2", "-i", text(&r["output"]), "-map", "0:a", "-af", "pan=mono|c0=c0", "-f", "s16le", "-"]);
    let top = s.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap();
    assert!(top > 3000, "the left channel is silent after the right file ends: peak {top}, notes {}", r["notes"]);
}

#[test]
fn a_short_mono_track_does_not_silence_the_others() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("two.mov");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:r=10:d=4", "-f", "lavfi", "-i", "sine=600:d=1:r=48000", "-f", "lavfi", "-i", "sine=400:d=4:r=48000", "-map", "0", "-map", "1", "-map", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le"], &src);
    let r = good("master", &d.path().join("m"), json!({"file": src, "audio": {"tracks": [0, 1]}}));
    let x = read(&path(&r["output"]), 0, 2);
    assert!(x[1][96000..].iter().any(|v| *v > 0.1) && x[0][60000..].iter().all(|v| *v == 0.));
    assert!(r["notes"].to_string().contains("track 0 (3.0 s early)"), "{}", r["notes"]);
    // With no choice made, one track is used and the other is mentioned.
    let r = good("master", &d.path().join("first"), json!({"file": src}));
    assert!(r["notes"].to_string().contains("2 sound tracks"), "{}", r["notes"]);
    let x = read(&path(&r["output"]), 0, 2);
    assert!(tone(&x[0][..48000], 600.) > 0.1 && tone(&x[0][..48000], 400.) < 0.001);
    let r = good("master", &d.path().join("chosen"), json!({"file": src, "audio": {"track": 1}}));
    assert!(!r["notes"].to_string().contains("sound tracks"), "{}", r["notes"]);
}

#[test]
fn loud_float_sound_is_not_cut_flat_in_silence() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("loud.mkv");
    // Float sound may pass full scale. These peaks reach +6 dBFS, and the user asks for -3 dBTP.
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:r=10:d=2", "-f", "lavfi", "-i", "sine=440:d=2:r=48000,aformat=sample_fmts=fltp,volume=16,pan=stereo|c0=c0|c1=c0", "-c:v", "ffv1", "-c:a", "pcm_f32le"], &src);
    let r = good("master", &d.path().join("m"), json!({"file": src, "audio": {"true_peak": -3}}));
    let s = output(&["-i", text(&r["output"]), "-map", "0:a", "-f", "s32le", "-"]);
    let (all, flat) = s.chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).fold((0, 0), |(a, f), v| (a + 1, f + (v.unsigned_abs() >= 2_147_483_000) as u32));
    assert!(flat == 0 || r["notes"].to_string().contains("peak"), "{flat} of {all} samples are cut flat. {} {}", r["sound"], r["notes"]);
}

#[test]
fn peaks_are_lowered_only_when_they_must_be() {
    let d = tempfile::tempdir().unwrap();
    let make = |name: &str, volume: f64, codec: &str| {
        let f = d.path().join(name);
        // The plain tone has peaks of 1/8.
        ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=64x64:r=10:d=2", "-f", "lavfi", "-i", &format!("sine=440:d=2:r=48000,aformat=sample_fmts=fltp,volume={volume},pan=stereo|c0=c0|c1=c0"), "-c:v", "ffv1", "-c:a", codec], &f);
        f
    };
    let top = |r: &serde_json::Value| read(&path(&r["output"]), 0, 2)[0].iter().fold(0f64, |a, b| a.max(b.abs()));
    // Hot but whole: left exactly alone.
    let hot = make("hot.mkv", 7.9, "pcm_s24le");
    let r = good("master", &d.path().join("a"), json!({"file": hot}));
    println!("hot {} {}", top(&r), r["sound"]);
    assert!((top(&r) - 7.9 / 8.).abs() < 0.001 && r["sound"][0]["gain_db"] == 0., "{} {}", top(&r), r["sound"]);
    // The same sound with a ceiling asked for.
    let r = good("master", &d.path().join("b"), json!({"file": hot, "audio": {"true_peak": -3}}));
    assert!((top(&r) - 0.708).abs() < 0.01, "{}", top(&r));
    assert!(r["notes"].to_string().contains("The stereo sound was lowered 2.9 dB"), "{}", r["notes"]);
    // Float sound past full scale comes down to the usual ceiling even when nothing was asked.
    let r = good("master", &d.path().join("c"), json!({"file": make("loud.mkv", 16., "pcm_f32le")}));
    println!("loud {} {}", top(&r), r["notes"]);
    assert!((top(&r) - 0.891).abs() < 0.01, "{}", top(&r));
    assert!(r["notes"].to_string().contains("The stereo sound was lowered 7.0 dB"), "{}", r["notes"]);
}

/// A stereo file that stands for one channel gives both of its sides, and the result says so.
#[test]
fn stereo_channel_files_are_joined_or_refused() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=128x128:r=30:d=2", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &p("v.mp4"));
    let file = |name: &str, graph: &str| ffmpeg(&["-f", "lavfi", "-i", graph, "-c:a", "pcm_s24le"], &p(name));
    file("right.wav", "aevalsrc=0|0.5*sin(2*PI*440*t):d=2:s=48000");
    file("same.wav", "aevalsrc=0.5*sin(2*PI*440*t)|0.5*sin(2*PI*440*t):d=2:s=48000");
    file("against.wav", "aevalsrc=0.5*sin(2*PI*440*t)|-0.5*sin(2*PI*440*t):d=2:s=48000");
    file("mono.wav", "aevalsrc=0.5*sin(2*PI*880*t):d=2:s=48000");
    file("quiet.wav", "aevalsrc=0|0:d=2:s=48000");
    file("six.wav", "aevalsrc=0|0|0|0|0|0.5*sin(2*PI*440*t):d=2:s=48000:c=5.1");
    for (name, want) in [("right.wav", 0.25), ("same.wav", 0.5), ("quiet.wav", 0.)] {
        for preset in ["master", "review"] {
            let r = good(preset, &p(&format!("{preset}-{name}")), json!({"file": p("v.mp4"), "audio": {"files": {"L": p(name), "R": p("mono.wav")}}}));
            let x = read(text(&r["output"]).as_ref(), 0, 2);
            let (left, right) = (tone(&x[0][24000..72000], 440.), tone(&x[1][24000..72000], 880.));
            println!("{preset} {name}: left {left:.4}, right {right:.4}, {}", r["notes"]);
            assert!((left - want).abs() < 0.01 && (right - 0.5).abs() < 0.01, "{preset} {name}: {left} {right}");
            assert!(r["notes"].to_string().contains("half of its left and half of its right: L."), "{}", r["notes"]);
            if preset == "master" {
                let m: serde_json::Value = serde_json::from_slice(&std::fs::read(text(&r["manifest"])).unwrap()).unwrap();
                assert_eq!(m["joined_to_mono"], json!(["L"]));
            }
        }
    }
    let two = |l: &str| json!({"file": p("v.mp4"), "audio": {"files": {"L": p(l), "R": p("mono.wav")}}});
    refused("master", &p("a"), two("against.wav"), "cancel each other out");
    refused("master", &p("b"), two("six.wav"), "has 6 channels");
    let r = good("master", &p("c"), two("mono.wav"));
    assert!(!r["notes"].to_string().contains("half of its"), "{}", r["notes"]);
}

/// A recording, a stream or a file written to a pipe has no length in its header, or only one for picture and sound together.
#[test]
fn a_file_that_does_not_give_its_length_is_read_for_it() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    for (kind, codecs) in [("flv", ["libx264", "aac"]), ("matroska", ["libx264", "aac"]), ("webm", ["libvpx-vp9", "libopus"]), ("mpeg", ["mpeg2video", "mp2"])] {
        for (name, sound) in [("long", 7), ("even", 4)] {
            let src = p(&format!("{name}.{kind}"));
            let out = std::process::Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=128x128:r=30:d=4", "-f", "lavfi", "-i", &format!("sine=d={sound}"), "-c:v", codecs[0], "-c:a", codecs[1], "-ar", "48000", "-pix_fmt", "yuv420p", "-threads", "2", "-f", kind, "-"]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            std::fs::write(&src, out.stdout).unwrap();
            let r = good("master", &p(&format!("{name}-{kind}")), json!({"file": src}));
            let said = r["notes"].to_string();
            println!("{name} {kind}: {said}");
            assert_eq!(said.contains("sound runs 3.0 s past"), name == "long", "{kind}: {said}");
            assert_eq!(said.contains("left out"), name == "long", "{kind}: {said}");
        }
    }
    // The same for a file named for one channel.
    let r = good("master", &p("files"), json!({"file": p("even.flv"), "audio": {"files": {"L": p("long.matroska"), "R": p("long.matroska")}}}));
    assert!(r["notes"].to_string().contains("sound runs 3.0 s past"), "{}", r["notes"]);
}

#[test]
fn sound_that_is_cut_off_with_the_picture_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    let film = |name: &str, picture: &str, sound: &str| ffmpeg(&["-f", "lavfi", "-i", &format!("testsrc2=s=128x128:r=30:d={picture}"), "-f", "lavfi", "-i", &format!("sine=d={sound}"), "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], &p(name));
    for kind in ["mov", "mkv", "ts"] {
        film(&format!("long.{kind}"), "2", "5");
        film(&format!("even.{kind}"), "2", "2");
        for preset in ["master", "review"] {
            let r = good(preset, &p(&format!("{preset}-long-{kind}")), json!({"file": p(&format!("long.{kind}"))}));
            println!("{preset} {kind}: {}", r["notes"]);
            // A transport stream does not say how long its last piece of sound is.
            let near = if kind == "ts" { ["sound runs 2.9 s past", "sound runs 3.0 s past"] } else { ["sound runs 3.0 s past"; 2] };
            assert!(near.iter().any(|n| r["notes"].to_string().contains(n)), "{preset} {kind}: {}", r["notes"]);
            let r = good(preset, &p(&format!("{preset}-even-{kind}")), json!({"file": p(&format!("even.{kind}"))}));
            assert!(!r["notes"].to_string().contains("left out"), "{preset} {kind}: {}", r["notes"]);
        }
    }
    // Named files, and a picture that begins after its sound.
    ffmpeg(&["-f", "lavfi", "-i", "sine=d=4", "-c:a", "pcm_s16le"], &p("four.wav"));
    let r = good("master", &p("files"), json!({"file": p("even.mov"), "audio": {"files": {"L": p("four.wav"), "R": p("four.wav")}}}));
    assert!(r["notes"].to_string().contains("sound runs 2.0 s past"), "{}", r["notes"]);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=128x128:r=30:d=2", "-f", "lavfi", "-i", "sine=d=2.5", "-vf", "setpts=PTS+0.5/TB", "-fps_mode", "passthrough", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], &p("late.mov"));
    let r = good("master", &p("late"), json!({"file": p("late.mov")}));
    assert!(r["notes"].to_string().contains("starts 0.5 s before") && !r["notes"].to_string().contains("past the end"), "{}", r["notes"]);
}
