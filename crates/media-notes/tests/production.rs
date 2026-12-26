//! A small production with real media, rendered before and after the approved notes.
//! Brightness and the voice tone both tell the second of the source, so the output itself shows what was cut.
mod common;
use common::*;
use media_core::ff;
use serde_json::{json, Value};
use std::path::Path;

fn ffmpeg(args: &[&str]) {
    ff::ffmpeg(|c| { c.args(["-threads", "2"]).args(args); }).unwrap();
}

fn production(dir: &Path) -> Value {
    let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let picture = |tint: i64| format!("color=s=64x36:r=25:d=12,format=yuv420p,geq=lum='30+15*floor(T)':cb={tint}:cr=128");
    let sources = [picture(90), picture(128), picture(166), "aevalsrc='0.3*sin(2*PI*(300+25*floor(t))*t)':s=48000:d=24".into(), "aevalsrc='0.1*sin(2*PI*2000*t)':s=48000:d=24".into()];
    let mut args: Vec<String> = sources.into_iter().flat_map(|s| ["-f".into(), "lavfi".into(), "-i".into(), s]).collect();
    for (i, name) in ["one.mkv", "two.mkv", "three.mkv", "voice.wav", "music.wav"].iter().enumerate() {
        args.extend(["-map".into(), i.to_string(), "-c".into(), if i < 3 { "ffv1" } else { "pcm_s16le" }.into(), path(name)]);
    }
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>());
    let asset = |n: &str, file: &str, kind: &str, d: i64| json!({"id": n, "kind": kind, "name": file, "path": path(file), "duration": d, "width": 64, "height": 36, "audio": if kind == "audio" { json!([{"channels": 1}]) } else { json!([]) }});
    let track = |id: &str, role: &str| json!({"id": id, "name": id, "role": role, "mute": false, "hidden": false, "locked": false, "solo": false, "gain": 0, "pan": 0});
    let clip = |id: &str, kind: &str, track: &str, at: i64, n: i64, src: i64| json!({"id": id, "kind": kind, "track": track, "asset": id, "name": id, "at": at * 25, "n": n * 25, "src": src, "speed": 1, "gain": 0});
    json!({"format": "producer.movie/1", "title": "Proof", "width": 64, "height": 36, "rate": "25", "background": "#000000",
        "assets": [asset("one", "one.mkv", "video", 12), asset("two", "two.mkv", "video", 12), asset("three", "three.mkv", "video", 12), asset("voice", "voice.wav", "audio", 24), asset("music", "music.wav", "audio", 24)],
        "tracks": [track("v1", "picture"), track("a1", "dialogue"), track("a2", "music")],
        "clips": [clip("one", "video", "v1", 0, 8, 2), clip("two", "video", "v1", 8, 8, 1), clip("three", "video", "v1", 16, 8, 3), clip("voice", "audio", "a1", 0, 24, 0), clip("music", "audio", "a2", 0, 24, 0)],
        "markers": [], "nests": []})
}

/// A second reading of the movie format, only for this test: trims, joins and gain points.
fn render(movie: &Value, to: &Path) {
    let num = |v: &Value| v.as_f64().unwrap_or(0.);
    let (mut inputs, mut graph, mut mixed) = (Vec::new(), String::new(), String::new());
    for (track, name) in [("v1", "v"), ("a1", "voice"), ("a2", "music")] {
        let mut clips: Vec<&Value> = movie["clips"].as_array().unwrap().iter().filter(|c| c["track"] == track).collect();
        clips.sort_by_key(|c| c["at"].as_i64());
        let mut parts = String::new();
        for c in &clips {
            let asset = movie["assets"].as_array().unwrap().iter().find(|a| a["id"] == c["asset"]).unwrap();
            let k = inputs.len();
            inputs.push(asset["path"].as_str().unwrap().to_string());
            let (from, long) = (num(&c["src"]), num(&c["n"]) / 25.);
            if track == "v1" {
                let frame = (from * 25.).round();
                graph += &format!("[{k}:v]trim=start_frame={frame}:end_frame={},setpts=PTS-STARTPTS[{name}{k}];", frame + num(&c["n"]));
            } else {
                let mut level = num(&c["gain"]).to_string();
                for w in c["keys"]["gain"].as_array().into_iter().flatten().collect::<Vec<_>>().windows(2).rev() {
                    let (a, b) = (num(&w[0]["frame"]) / 25., num(&w[1]["frame"]) / 25.);
                    level = format!("if(between(t,{a},{b}),{}+({})*(t-{a})/{},{level})", num(&w[0]["value"]), num(&w[1]["value"]) - num(&w[0]["value"]), b - a);
                }
                graph += &format!("[{k}:a]atrim={from}:{},asetpts=PTS-STARTPTS,volume='pow(10,({level})/20)':eval=frame[{name}{k}];", from + long);
            }
            parts += &format!("[{name}{k}]");
        }
        let kind = if track == "v1" { "v=1:a=0" } else { "v=0:a=1" };
        graph += &format!("{parts}concat=n={}:{kind}[{name}];", clips.len());
        if track != "v1" {
            mixed += &format!("[{name}]");
        }
    }
    graph += &format!("{mixed}amix=inputs=2:normalize=0[a]");
    let mut args: Vec<String> = inputs.into_iter().flat_map(|i| ["-i".to_string(), i]).collect();
    args.extend(["-filter_complex", &graph, "-map", "[v]", "-map", "[a]", "-c:v", "ffv1", "-c:a", "pcm_s16le"].map(String::from));
    args.push(to.to_string_lossy().into_owned());
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>());
}

/// Brightness and tint of every frame, and all samples.
fn look(file: &Path) -> (Vec<(u8, u8)>, Vec<f64>) {
    let name = |e: &str| file.with_extension(e).to_string_lossy().into_owned();
    ffmpeg(&["-i", &file.to_string_lossy(), "-map", "0:v", "-pix_fmt", "yuv420p", "-f", "rawvideo", &name("yuv"), "-map", "0:a", "-ac", "1", "-ar", "48000", "-f", "s16le", &name("pcm")]);
    let raw = std::fs::read(name("yuv")).unwrap();
    let size = 64 * 36;
    let picture = raw.chunks_exact(size * 3 / 2).map(|f| (f[size / 2], f[size + 100])).collect();
    let sound = std::fs::read(name("pcm")).unwrap();
    (picture, sound.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.).collect())
}

/// How strong one tone is.
fn tone(samples: &[f64], hz: f64) -> f64 {
    let (mut re, mut im) = (0., 0.);
    for (i, s) in samples.iter().enumerate() {
        let a = std::f64::consts::TAU * hz * i as f64 / 48000.;
        (re, im) = (re + s * a.cos(), im + s * a.sin());
    }
    2. * (re * re + im * im).sqrt() / samples.len() as f64
}

#[test]
fn approved_notes_change_the_rendered_movie_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let movie = production(dir.path());
    let saved = dir.path().join("saved.json");
    std::fs::write(&saved, serde_json::to_string_pretty(&movie).unwrap()).unwrap();
    let words: Vec<Value> = ["we", "start", "um", "again", "here"].iter().enumerate().map(|(i, w)| json!({"text": w, "start": 17. + i as f64 * 0.5, "end": 17.4 + i as f64 * 0.5})).collect();
    let review = run("review-notes", &json!({"movie": saved, "transcript": {"source": dir.path().join("voice.wav"), "words": words},
        "notes": "0:04-0:06 cut this\nLower the music by 12 dB from 0:10 to 0:14\ncut the um at 0:18\nTrim 1 second off the start of shot 2\n0:20 what is this?"})).unwrap();
    assert_eq!(review["counts"]["ready"], 4, "{review}");
    let done = run_in("apply-notes", &dir.path().join("out"), &json!({"movie": saved, "review": review, "approve": each(&review)})).unwrap();

    let (before, after) = (dir.path().join("before.mkv"), dir.path().join("after.mkv"));
    render(&movie, &before);
    render(&read(&done["movie"]), &after);
    let ((old, _), (new, sound)) = (look(&before), look(&after));
    assert_eq!(old.len(), 600);
    // The um is 18.0 to 18.4 s, so ten frames.
    let kept = |f: &usize| !(100..150).contains(f) && !(200..225).contains(f) && !(450..460).contains(f);
    let map: Vec<usize> = (0..600).filter(kept).collect();
    let want: Vec<(u8, u8)> = map.iter().map(|f| old[*f]).collect();
    assert!(new == want, "every frame of the new movie is the right old frame");
    // The voice says the same second as before under every frame, away from the cuts.
    let (mut voices, mut levels) = (0, (Vec::new(), Vec::new()));
    for start in (0..map.len() - 5).step_by(5) {
        let five = &map[start..start + 5];
        if five[4] != five[0] + 4 || five[0] / 25 != five[4] / 25 {
            continue;
        }
        let part = &sound[start * 1920..(start + 5) * 1920];
        let best = (0..24).max_by(|a, b| tone(part, 300. + 25. * *a as f64).total_cmp(&tone(part, 300. + 25. * *b as f64))).unwrap();
        assert_eq!(best, five[0] / 25, "voice at new frame {start}");
        voices += 1;
        // Music is not cut. It is quieter under the pictures of the old 10 to 14 seconds.
        let level = 20. * tone(part, 2000.).log10();
        if (255..345).contains(&five[0]) { levels.0.push(level) } else if five[0] < 240 || five[0] > 360 { levels.1.push(level) }
    }
    let far = |l: &[f64], to: f64| l.iter().map(|x| (x - to).abs()).fold(0., f64::max);
    assert!(levels.0.len() > 10 && levels.1.len() > 40);
    println!("{} frames right, voice right in {voices} windows, music off by at most {:.2} dB inside and {:.2} dB outside", new.len(), far(&levels.0, -32.), far(&levels.1, -20.));
    assert!(voices > 90 && far(&levels.0, -32.) < 0.3 && far(&levels.1, -20.) < 0.3);
    let undone = run_in("apply-notes", &dir.path().join("undo"), &json!({"change": done["change"], "movie": done["movie"], "undo": "all"})).unwrap();
    assert_eq!(std::fs::read(undone["movie"].as_str().unwrap()).unwrap(), std::fs::read(&saved).unwrap());
}
