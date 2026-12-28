//! These draw real films in the real drawing engine, then read the finished files back with FFmpeg.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{io::Write, process::{Command, Stdio}};

fn frames(folder: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(folder.join("frames.txt")).unwrap().lines().map(Into::into).collect()
}

#[test]
fn a_film_seeks_repeats_and_changes_one_shot_at_a_time() {
    let room = Room::new();
    let (first, second, fresh) = (room.folder("first"), room.folder("second"), room.folder("fresh"));
    let made = job("codefilm_render", &first, json!({ "film": small() })).unwrap();
    // The joins and bodies: a, a to b, b, c.
    assert_eq!((made["frames"].as_u64(), &made["parts"]), (Some(48), &json!({ "all": 4, "drawn": 4, "reused": 0 })));
    let hashes = frames(&first);
    assert_eq!(hashes.len(), 48);

    // Any frame, in any order, in a new browser, is the same picture. Frame 12 is inside the join.
    let stills = room.folder("stills");
    let asked = [40, 12, 3, 30, 47, 0];
    let got = job("codefilm_stills", &stills, json!({ "film": small(), "frames": asked })).unwrap();
    for (n, s) in asked.iter().zip(got["stills"].as_array().unwrap()) {
        assert_eq!(s["pixels_sha256"], hashes[*n], "frame {n}");
    }

    // The video holds every frame once, and hard cuts land where they were planned.
    let seen = decoded(&first.join("film.mp4"));
    assert_eq!(seen.len(), 48);
    let cut = made["shots"][2]["frames"][0].as_u64().unwrap() as usize;
    let jump: Vec<f64> = seen.windows(2).map(|w| apart(&w[0], &w[1])).collect();
    let most = (22..47).max_by(|a, b| jump[*a].total_cmp(&jump[*b])).unwrap();
    assert_eq!(most + 1, cut);

    // The colors survive the trip into video.
    let back = room.dir.path().join("back.rgb");
    let ok = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(first.join("film.mp4")).args(["-vf", "select=eq(n\\,40),scale=in_color_matrix=bt709:in_range=tv:out_range=pc,format=rgb24", "-frames:v", "1", "-f", "rawvideo"]).arg(&back).status().unwrap();
    let png = room.dir.path().join("png.rgb");
    let ok = ok.success() && Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(stills.join("still-000.png")).args(["-pix_fmt", "rgb24", "-f", "rawvideo"]).arg(&png).status().unwrap().success();
    assert!(ok);
    let far = apart(&std::fs::read(&back).unwrap(), &std::fs::read(&png).unwrap());
    assert!(far < 3., "colors moved by {far}");

    // Change the last shot. Everything before it stays bit for bit the same, in the video as well.
    let mut other = small();
    other["shots"][2]["settings"]["name"] = "Teapot".into();
    let made = job("codefilm_render", &second, json!({ "film": other, "reuse": first.to_string_lossy() })).unwrap();
    assert_eq!(made["parts"], json!({ "all": 4, "drawn": 1, "reused": 3 }));
    let now = frames(&second);
    assert_eq!(now[..cut], hashes[..cut]);
    assert!(now[cut..].iter().zip(&hashes[cut..]).all(|(a, b)| a != b));
    let (a, b) = (sums(&first.join("film.mp4")), sums(&second.join("film.mp4")));
    assert_eq!((a.len(), &a[..cut]), (48, &b[..cut]));
    assert_ne!(a[cut..], b[cut..]);
    // Drawing it all again without reuse gives the same film, so reuse hides nothing.
    let again = job("codefilm_render", &fresh, json!({ "film": other })).unwrap();
    assert_eq!((&again["parts"]["drawn"], frames(&fresh)), (&json!(4), now));
    assert_eq!(sums(&fresh.join("film.mp4")), b);

    // A finished film is never written over, and a damaged part is drawn again rather than used.
    assert!(job("codefilm_render", &first, json!({ "film": small() })).unwrap_err().contains("already holds"));
    for part in std::fs::read_dir(first.join("parts")).unwrap().flatten().filter(|p| p.path().extension().is_some_and(|e| e == "h264")) {
        std::fs::OpenOptions::new().append(true).open(part.path()).unwrap().write_all(b"x").unwrap();
    }
    let made = job("codefilm_render", &room.folder("third"), json!({ "film": small(), "reuse": first.to_string_lossy() })).unwrap();
    assert_eq!(made["parts"]["reused"], 0);
}

#[test]
fn moving_a_shot_does_not_change_its_picture() {
    let room = Room::new();
    let mut f = small();
    f["shots"][1]["join"] = Value::Null;
    let one = job("codefilm_render", &room.folder("one"), json!({ "film": f, "quality": "draft" })).unwrap();
    f["shots"].as_array_mut().unwrap().swap(0, 2);
    let two = job("codefilm_render", &room.folder("two"), json!({ "film": f, "quality": "draft" })).unwrap();
    for i in 0..3 {
        assert_eq!(one["shot_pixels"][i]["pixels_sha256"], two["shot_pixels"][2 - i]["pixels_sha256"]);
    }
}

fn checks(room: &Room, name: &str, shots: Value, theme: Value) -> Vec<(String, String)> {
    let film = json!({ "title": "Check", "format": { "width": 480, "height": 270 }, "fps": 12, "tempo": 120, "score": false, "theme": theme, "shots": shots });
    let made = job("codefilm_render", &room.folder(name), json!({ "film": film, "quality": "draft" })).unwrap();
    made["checks"]["findings"].as_array().unwrap().iter().map(|f| (f["check"].as_str().unwrap().to_owned(), f["shot"].as_str().unwrap().to_owned())).collect()
}

#[test]
fn the_checks_find_faults_in_real_frames_and_leave_good_films_alone() {
    let room = Room::new();
    let photo = |id: &str, picture: String| json!({ "id": id, "recipe": "photo", "bars": 0.5, "settings": { "picture": picture } });
    let end = |id: &str, ground: &str| json!({ "id": id, "recipe": "end", "bars": 1, "ground": ground, "settings": { "name": id, "line": "Open on Sunday" } });
    let faults = json!([
        photo("white", room.picture("w.png", "color=white:s=320x180")),
        photo("fog", room.picture("f.png", "gradients=s=320x180:c0=0x808080:c1=0xa0a0a0:n=2:x0=0:y0=0:x1=320:y1=180")),
        photo("gray", room.picture("g.png", "color=gray:s=320x180")),
        end("Kettle", "paper"),
        end("Teapot", "third"),
    ]);
    // The third color sits right beside the ink, so words on it cannot be read. Paper is chosen for them if it is clearer.
    let found = checks(&room, "faults", faults, json!({ "paper": "#8a8a8a", "ink": "#707070", "accent": "#e2452a", "second": "#ebb22e", "third": "#7d7d7d" }));
    let has = |check: &str, shot: &str| found.iter().any(|f| f.0 == check && f.1 == shot);
    for (check, shot) in [("too bright", "white"), ("empty", "white"), ("dull", "fog"), ("empty", "gray"), ("faint words", "Kettle"), ("faint words", "Teapot"), ("dull", "Teapot")] {
        assert!(has(check, shot), "{check} in {shot} was missed: {found:?}");
    }
    for theme in ["harbor", "press", "orchard", "stage"] {
        let good = json!([end("Kettle", "paper"), end("Teapot", "ink"), end("Ladle", "accent"),
            { "id": "bars", "recipe": "chart", "bars": 1, "ground": "third", "settings": { "values": [{ "label": "Mon", "value": 3 }, { "label": "Tue", "value": 8 }], "unit": "kg", "source": "Made up for a test" } },
            { "id": "one", "recipe": "title", "bars": 1.5, "ground": "paper", "settings": { "title": "Back to the shop", "line": "We refill the glass", "place": "middle" } },
            { "id": "two", "recipe": "title", "bars": 1.5, "ground": "second", "settings": { "title": "Back to the harbor", "place": "high" } },
            { "id": "three", "recipe": "title", "bars": 1.5, "ground": "ink", "settings": { "title": "Back to the garden", "place": "middle" } }]);
        assert_eq!(checks(&room, theme, good, json!(theme)), vec![], "{theme}");
    }
}

#[test]
fn a_persons_picture_is_read_and_never_changed() {
    let room = Room::new();
    let path = room.picture("my photo é.png", "testsrc2=s=640x360");
    let before = std::fs::read(&path).unwrap();
    let mut f = small();
    f["shots"][1] = json!({ "id": "p", "recipe": "photo", "bars": 0.5, "settings": { "picture": path } });
    let ask = |f: &Value, name: &str| job("codefilm_stills", &room.folder(name), json!({ "film": f, "frames": [18] })).unwrap()["stills"][0]["pixels_sha256"].clone();
    let one = ask(&f, "one");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // A different picture under the same name is a different film.
    std::fs::remove_file(&path).unwrap();
    room.picture("my photo é.png", "mandelbrot=s=640x360");
    assert_ne!(ask(&f, "two"), one);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, [&before[..100], b"cut short"].concat()).unwrap();
    let e = job("codefilm_stills", &room.folder("three"), json!({ "film": f, "frames": [18] })).unwrap_err();
    assert_eq!(e, "A picture could not be opened. The file may be damaged");
    assert!(job("codefilm_stills", &room.folder("four"), json!({ "film": small(), "frames": [48] })).unwrap_err().contains("past the end"));
}

/// Programs still running that were started with this folder in their command line.
fn left(folder: &str) -> usize {
    let ask = format!("@(Get-CimInstance Win32_Process -Filter \"Name='msedge.exe' or Name='ffmpeg.exe'\" | Where-Object {{ $_.CommandLine -like '*{folder}*' }}).Count");
    String::from_utf8_lossy(&Command::new("powershell").args(["-NoProfile", "-Command", &ask]).output().unwrap().stdout).trim().parse().unwrap()
}

#[test]
fn nothing_is_left_running_or_lying_about() {
    let room = Room::new();
    let temp = room.folder("own-temp");
    let mark = temp.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
    let start = |preset: &str, out: &str, config: &Value| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_media-codefilm")).args([preset, &room.dir.path().join(out).to_string_lossy()]).env("TEMP", &temp).env("TMP", &temp).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
        c
    };
    let done = start("codefilm_stills", "good", &json!({ "film": small(), "frames": [5] })).wait_with_output().unwrap();
    let said: Value = serde_json::from_slice(&done.stdout).unwrap();
    assert!(done.status.success() && said["stills"][0]["frame"] == 5 && room.dir.path().join("good/receipt.json").is_file());
    assert_eq!((std::fs::read_dir(&temp).unwrap().count(), left(&mark)), (0, 0));

    let done = start("codefilm_stills", "bad", &json!({ "film": small(), "frames": [5000] })).wait_with_output().unwrap();
    assert!(!done.status.success() && serde_json::from_slice::<Value>(&done.stdout).unwrap()["error"].is_string());

    // Ended by force half way: the browser and the encoder go with it.
    let mut long = small();
    long["fps"] = 60.into();
    long["shots"][2]["bars"] = 30.into();
    let mut c = start("codefilm_render", "ended", &json!({ "film": long }));
    let wait = std::time::Instant::now();
    while left(&mark) == 0 && wait.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    assert!(left(&mark) > 0, "it never started");
    c.kill().unwrap();
    c.wait().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert_eq!(left(&mark), 0);
}

#[test]
fn shader_recipe_and_finish_render_on_processor_and_card() {
    let room = Room::new();
    let film = json!({
        "title": "Shader film",
        "format": { "width": 480, "height": 270 },
        "fps": 12,
        "tempo": 120,
        "seed": 7,
        "finish": "filmic",
        "score": false,
        "shots": [
            {
                "id": "s1",
                "recipe": "shader",
                "bars": 1.0,
                "ground": "ink",
                "settings": { "style": "aurora", "energy": 1.1, "scale": 1.2, "caption": "Harbor light" }
            },
            {
                "id": "s2",
                "recipe": "end",
                "bars": 0.75,
                "ground": "accent",
                "settings": { "name": "Kettle" }
            }
        ]
    });

    // Processor mode must stay bit-exact across seek orders.
    let cpu_out = room.folder("cpu");
    let cpu_render = job("codefilm_render", &cpu_out, json!({ "film": film, "quality": "draft" })).unwrap();
    let cpu_hashes = frames(&cpu_out);
    assert_eq!(cpu_hashes.len(), 42);
    assert_eq!(cpu_render["checks"]["findings"], json!([]));

    let cpu_stills = room.folder("cpu-stills");
    let asked = [32, 8, 0, 5, 14];
    let got = job("codefilm_stills", &cpu_stills, json!({ "film": film, "frames": asked })).unwrap();
    for (n, s) in asked.iter().zip(got["stills"].as_array().unwrap()) {
        assert_eq!(s["pixels_sha256"], cpu_hashes[*n], "processor frame {n}");
    }

    // Card mode uses vgpu WebGPU in headless Edge and produces valid, evolving frames.
    let gpu_stills = room.folder("gpu-stills");
    let gpu = job(
        "codefilm_stills",
        &gpu_stills,
        json!({ "film": film, "frames": [0, 6], "graphics": "card" }),
    )
    .unwrap();
    let drawn_by = gpu["drawn_by"].as_str().unwrap_or("");
    assert!(drawn_by.contains("WebGPU (vgpu)"), "expected WebGPU (vgpu), got {drawn_by:?}");
    let s0 = &gpu["stills"][0]["pixels_sha256"];
    let s1 = &gpu["stills"][1]["pixels_sha256"];
    assert_ne!(s0, s1, "shader frame did not evolve between frame 0 and frame 6");
    assert_eq!(decoded_count(&gpu_stills.join("still-000.png")), 1);
}

fn decoded_count(path: &std::path::Path) -> usize {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    usize::from(out.status.success())
}
