//! Timing on a realistic size. Run it alone, with the release build:
//! MEDIA_READ_SPEED=C:/some/empty/folder cargo test --release --test speed -- --ignored --nocapture
//! The folder keeps the footage, so a stopped run carries on where it left off.
mod common;
use common::{film::Film, *};
use serde_json::json;
use std::{path::PathBuf, time::Instant};

#[test]
#[ignore = "takes minutes and wants a quiet computer"]
fn half_an_hour_of_sources() {
    let folder = PathBuf::from(std::env::var("MEDIA_READ_SPEED").expect("set MEDIA_READ_SPEED to a folder"));
    let clips = folder.join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    // One new minute per clip, then five passes of it. The repeats make five equal places for
    // every shot, so this measures time only and the shots are expected to be ambiguous.
    for n in 0..6u64 {
        let (minute, long) = (folder.join(format!("minute{n}.mp4")), clips.join(format!("clip{n}.mp4")));
        let part = folder.join("part.mp4");
        if !minute.exists() {
            let small = folder.join("small.mp4");
            Film { camera: 40. * (n % 2) as f32, ..Film::new(900 + n, 1, 60) }.save(&small);
            ffmpeg(&["-i", small.to_str().unwrap(), "-vf", "scale=1920:1080", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "23", "-g", "60"], &part);
            std::fs::rename(&part, &minute).unwrap();
        }
        if !long.exists() {
            ffmpeg(&["-stream_loop", "4", "-i", minute.to_str().unwrap(), "-c", "copy"], &part);
            std::fs::rename(&part, &long).unwrap();
        }
    }
    let film = folder.join("film.mp4");
    if !film.exists() {
        // Seventy-eight shots of four seconds: a little over five minutes.
        let mut graph = String::new();
        for n in 0..6 {
            graph += &format!("[{n}:v]split=13{};", (0..13).map(|k| format!("[i{n}x{k}]")).collect::<String>());
        }
        for i in 0..78 {
            let (n, k) = (i % 6, i / 6);
            graph += &format!("[i{n}x{k}]trim={}:{},setpts=PTS-STARTPTS[s{i}];", k as f64 * 4.3 + 0.5, k as f64 * 4.3 + 4.5);
        }
        graph += &format!("{}concat=n=78[v]", (0..78).map(|i| format!("[s{i}]")).collect::<String>());
        let files: Vec<String> = (0..6).map(|n| folder.join(format!("minute{n}.mp4")).to_str().unwrap().into()).collect();
        let mut args: Vec<&str> = files.iter().flat_map(|f| ["-i", f.as_str()]).collect();
        args.extend(["-filter_complex", &graph, "-map", "[v]", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "26"]);
        ffmpeg(&args, &folder.join("part.mp4"));
        std::fs::rename(folder.join("part.mp4"), &film).unwrap();
    }
    let d = tempfile::tempdir().unwrap();
    let r = job("rebuild", &d.path().join("rebuild"), json!({ "reference": film, "sources": clips }));
    println!("rebuild: finished {} s, sources {} minutes, {} shots, seconds {}", r["duration"], r["source_minutes"], r["shots"].as_array().unwrap().len(), r["seconds"]);
    let r = job("rebuild", &d.path().join("minute"), json!({ "reference": film, "sources": (0..6).map(|n| folder.join(format!("minute{n}.mp4"))).collect::<Vec<_>>() }));
    println!("without repeats: sources {} minutes, matched {} of {}, seconds {}", r["source_minutes"], r["matched"], r["shots"].as_array().unwrap().len(), r["seconds"]);
    let list = r["shots"].as_array().unwrap();
    let right = (0..78).filter(|i| {
        let (n, start, first) = (i % 6, i * 120, i / 6 * 129 + 15);
        list.iter().any(|s| {
            s["start_frame"].as_i64().is_some_and(|v| (v - start).abs() <= 1) && s["source_first_frame"].as_i64().is_some_and(|v| (v - first).abs() <= 1)
                && s["source"].as_str().is_some_and(|f| f.ends_with(&format!("minute{n}.mp4")))
        })
    }).count();
    println!("right source, cut and position within a frame: {right} of 78");
    if cfg!(windows) {
        let t = Instant::now();
        let r = job("text", &d.path().join("text"), json!({ "file": film, "every": 1 }));
        println!("text: {} s of 1080p, {} frames read in {:.1} s", 312, r["frames_read"], t.elapsed().as_secs_f64());
    }
}

/// Finished frames and the source frames of settled shots wait in a file. Kept in memory they took
/// a third of a megabyte for each second of a fast-cut film, two gigabytes for two hours.
#[test]
#[cfg(windows)]
fn memory_does_not_grow_with_the_film() {
    use std::{io::Write, process::{Command, Stdio}, time::Duration};
    let d = folder();
    let clips = d.path().join("clips");
    std::fs::create_dir(&clips).unwrap();
    let (a, b, pair) = (clips.join("a.mov"), clips.join("b.mov"), d.path().join("pair.mp4"));
    Film::new(9301, 1, 8).save(&a);
    Film::new(9302, 1, 8).save(&b);
    let graph = "[0:v]trim=1:3.5,setpts=PTS-STARTPTS[a];[1:v]trim=2:4.5,setpts=PTS-STARTPTS[b];[a][b]concat=n=2[v]";
    ffmpeg(&["-i", a.to_str().unwrap(), "-i", b.to_str().unwrap(), "-filter_complex", graph, "-map", "[v]", "-pix_fmt", "yuv420p"], &pair);
    let peak = |repeats: u32| {
        let film = d.path().join(format!("film{repeats}.mp4"));
        ffmpeg(&["-stream_loop", &(repeats - 1).to_string(), "-i", pair.to_str().unwrap(), "-c", "copy"], &film);
        let mut child = Command::new(env!("CARGO_BIN_EXE_media-read")).arg("rebuild").arg(d.path().join(format!("out{repeats}")))
            .stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let ask = json!({ "reference": film, "sources": clips, "read_titles": false });
        child.stdin.take().unwrap().write_all(ask.to_string().as_bytes()).unwrap();
        let mut most = 0.;
        while child.try_wait().unwrap().is_none() {
            let ask = format!("(Get-Process -Id {}).PeakWorkingSet64", child.id());
            let said = Command::new("powershell").args(["-NoProfile", "-Command", &ask]).output().unwrap();
            most = String::from_utf8_lossy(&said.stdout).trim().parse::<f64>().unwrap_or(0.).max(most);
            std::thread::sleep(Duration::from_millis(500));
        }
        most / 1e6
    };
    let (short, long) = (peak(8), peak(24));
    println!("40 s of film: {short:.0} MB, 120 s of film: {long:.0} MB");
    assert!((long - short) / 80. < 0.05, "{:.2} MB for each second of film", (long - short) / 80.);
}
