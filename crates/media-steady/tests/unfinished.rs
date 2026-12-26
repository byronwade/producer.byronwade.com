//! What a stopped job leaves behind, and other programs that write in the output folder while a job runs.
#![cfg(windows)]
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, process::{Child, Command, Stdio}, time::{Duration, Instant}};

fn clip(file: &Path) {
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=30", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"], file);
}

fn start(out: &Path, config: Value) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-steady")).arg("stabilize").arg(out).arg("--json-result")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), config.to_string().as_bytes()).unwrap();
    child
}

/// The work folders and files that begin with "unfinished-", each with what is in it.
fn left(out: &Path) -> Vec<PathBuf> {
    let list = |p: &Path| fs::read_dir(p).into_iter().flatten().map(|f| f.unwrap().path()).collect::<Vec<_>>();
    let mut all: Vec<PathBuf> = list(out).into_iter().filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with("unfinished-"))
        .flat_map(|p| if p.is_dir() { list(&p) } else { vec![p] }).collect();
    all.sort();
    all
}

/// Wait until FFmpeg writes a video that was not there before.
fn writing(out: &Path, before: &[PathBuf], child: &mut Child) -> PathBuf {
    let begun = Instant::now();
    loop {
        if let Some(p) = left(out).into_iter().find(|p| !before.contains(p) && p.ends_with("stabilized.mp4") && p.metadata().is_ok_and(|m| m.len() > 0)) {
            return p;
        }
        assert!(begun.elapsed().as_secs() < 300 && child.try_wait().unwrap().is_none(), "the job never began to write");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn result(child: Child) -> Value {
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

/// End the FFmpeg that writes the video, as running out of memory would.
fn kill_encoder(child: &Child) {
    let ask = format!("Get-CimInstance Win32_Process -Filter \"ParentProcessId={}\" | Where-Object {{ $_.CommandLine -like '*fd:*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}", child.id());
    assert!(Command::new("powershell").args(["-NoProfile", "-Command", &ask]).status().unwrap().success());
}

/// Pictures that can be decoded from a file, with no complaint from the decoder.
fn pictures(file: &Path) -> usize {
    let o = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-threads", "2", "-i"]).arg(file).args(["-vf", "scale=16:16", "-pix_fmt", "gray", "-f", "rawvideo", "-"]).output().unwrap();
    assert!(o.status.success() && o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout.len() / 256
}

/// Nothing says who a leftover belongs to, so another job only names it.
#[test]
fn files_of_stopped_jobs_are_kept_and_named() {
    let d = tempfile::tempdir().unwrap();
    let (file, out) = (d.path().join("a.mp4"), d.path().join("o"));
    clip(&file);
    let mut child = start(&out, json!({"file": file, "threads": 2, "verify": false}));
    let old = writing(&out, &[], &mut child);
    child.kill().unwrap();
    child.wait().unwrap();
    // FFmpeg notices a moment later and lets go of the file.
    let begun = Instant::now();
    while fs::File::options().append(true).open(&old).is_err() && begun.elapsed().as_secs() < 100 {
        std::thread::sleep(Duration::from_millis(50));
    }
    let held = fs::read(&old).unwrap();
    fs::write(old.with_file_name("notes.txt"), "mine").unwrap();
    fs::write(out.join("unfinished-song.mp4"), "mine").unwrap();
    let before = left(&out);
    assert_eq!(before.len(), 3);
    // Two jobs at once in the same folder. Whoever is first gets the name, and the other keeps its video.
    let two = [(); 2].map(|_| start(&out, json!({"file": file, "end": 0.5, "threads": 2, "verify": false})));
    let [a, b] = two.map(result);
    let (won, lost) = if a["error"].is_null() { (a, b) } else { (b, a) };
    println!("{}\n{}", won["notes"], lost["error"]);
    assert!(won["error"].is_null() && !lost["error"].is_null(), "{won} {lost}");
    assert_eq!(pictures(&out.join("stabilized.mp4")), 15);
    assert!(before.iter().all(|p| p.exists()) && fs::read(&old).unwrap() == held);
    let note = won["notes"].as_array().unwrap().iter().filter_map(|n| n.as_str()).find(|n| n.contains("nothing was deleted")).unwrap_or_else(|| panic!("{won}"));
    let folder = old.parent().unwrap().file_name().unwrap().to_str().unwrap();
    assert!(note.contains(folder) && note.contains("unfinished-song.mp4"), "{note}");
}

type Way = (&'static str, bool, fn(&Path));
/// Someone saves over the video while it is made: their file must stay, and no mix may pass as finished.
#[test]
fn nobody_can_change_a_video_while_it_is_made() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mp4");
    clip(&file);
    let refused: fn(&Path) = |p| {
        assert_eq!(fs::write(p, "mine").unwrap_err().raw_os_error(), Some(32));
        assert_eq!(fs::File::options().append(true).open(p).unwrap_err().raw_os_error(), Some(32));
    };
    let replaced: fn(&Path) = |p| { fs::remove_file(p).unwrap(); fs::write(p, "mine").unwrap() };
    let ways: [Way; 4] = [("refused", false, refused), ("refused-killed", true, refused), ("replaced", false, replaced), ("replaced-killed", true, replaced)];
    for (name, kill, save) in ways {
        let out = d.path().join(name);
        let mut child = start(&out, json!({"file": file, "threads": 2, "verify": false}));
        let live = writing(&out, &[], &mut child);
        save(&live);
        if kill {
            kill_encoder(&child);
        }
        let r = result(child);
        println!("{name}: {}", r["error"]);
        if name.starts_with("replaced") {
            // Their file is theirs, and the job says where it is.
            assert_eq!(fs::read_to_string(&live).unwrap(), "mine");
            let folder = live.parent().unwrap().file_name().unwrap().to_str().unwrap();
            assert!(r["error"].as_str().unwrap().contains(&format!("{folder}\\stabilized.mp4")), "{r}");
            assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
        } else if kill {
            assert!(r["error"].as_str().unwrap().contains("FFmpeg stopped before it was done") && fs::read_dir(&out).unwrap().count() == 0, "{r}");
        } else {
            assert_eq!(pictures(r["output"].as_str().unwrap().as_ref()), 900);
        }
    }
    // The job's own check rejects what was put there, and still leaves it.
    let out = d.path().join("checked");
    let mut child = start(&out, json!({"file": file, "end": 6, "threads": 2}));
    let live = writing(&out, &[], &mut child);
    replaced(&live);
    let r = result(child);
    println!("checked: {}", r["error"]);
    assert!(r["error"].as_str().unwrap().contains("did not pass its own check") && fs::read_to_string(&live).unwrap() == "mine");
}

#[test]
fn a_name_taken_during_the_job_is_told_in_plain_words() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mp4");
    clip(&file);
    for name in ["motion.json", "stabilized.mp4", "receipt.json"] {
        let out = d.path().join(name);
        let mut child = start(&out, json!({"file": file, "end": 4, "threads": 2, "verify": false}));
        writing(&out, &[], &mut child);
        fs::write(out.join(name), "mine").unwrap();
        let r = result(child);
        let said = r["error"].as_str().unwrap();
        println!("{said}");
        assert!(said.contains(name) && said.contains("was left alone") && !said.contains("os error") && !said.contains(":\\"), "{said}");
        assert_eq!(fs::read_to_string(out.join(name)).unwrap(), "mine");
        // The finished video is kept, and the message says where.
        let kept = if name == "stabilized.mp4" { left(&out).into_iter().find(|p| p.ends_with("stabilized.mp4")).unwrap() } else { out.join("stabilized.mp4") };
        assert_eq!(pictures(&kept), 120);
        let place = kept.strip_prefix(&out).unwrap().to_str().unwrap();
        assert!(said.contains(&format!(": {place}")), "{said}");
    }
}
