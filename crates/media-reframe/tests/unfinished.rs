//! Other programs that write in the output folder while a video is made.
#![cfg(windows)]
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}, process::{Child, Command, Stdio}, time::{Duration, Instant}};

fn clip(file: &Path) {
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=40", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"], file);
}

fn start(out: &Path, config: Value) -> Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-reframe")).arg("reframe").arg(out).arg("--json-result")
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
        if let Some(p) = left(out).into_iter().find(|p| !before.contains(p) && p.ends_with("reframed-9x16.mp4") && p.metadata().is_ok_and(|m| m.len() > 0)) {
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

fn job_for(file: &Path, mode: &str) -> Value {
    json!({"file": file, "mode": mode, "long_side": 960, "threads": 1, "cuts": []})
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
    for mode in ["fill", "fit"] {
        for (name, kill, save) in ways {
            let out = d.path().join(format!("{mode}-{name}"));
            let mut child = start(&out, job_for(&file, mode));
            let live = writing(&out, &[], &mut child);
            save(&live);
            if kill {
                kill_encoder(&child);
            }
            let r = result(child);
            println!("{mode} {name}: {}", r["error"]);
            if name.starts_with("replaced") {
                assert_eq!(fs::read_to_string(&live).unwrap(), "mine");
                let folder = live.parent().unwrap().file_name().unwrap().to_str().unwrap();
                assert!(r["error"].as_str().unwrap().contains(&format!("{folder}\\reframed-9x16.mp4")), "{r}");
                assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
            } else if kill {
                assert!(r["error"].as_str().unwrap().contains("FFmpeg stopped before it was done") && fs::read_dir(&out).unwrap().count() == 0, "{r}");
            } else {
                assert_eq!(pictures(r["output"].as_str().unwrap().as_ref()), 1200);
            }
        }
    }
}

#[test]
fn a_name_taken_during_the_job_is_told_with_the_place_of_the_video() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("a.mp4");
    clip(&file);
    for name in ["camera.json", "reframed-9x16.mp4", "receipt.json"] {
        let out = d.path().join(name);
        let mut child = start(&out, job_for(&file, "fill"));
        writing(&out, &[], &mut child);
        fs::write(out.join(name), "mine").unwrap();
        let r = result(child);
        let said = r["error"].as_str().unwrap();
        println!("{said}");
        assert!(said.contains(name) && said.contains("was left alone") && !said.contains("os error") && !said.contains(":\\"), "{said}");
        assert_eq!(fs::read_to_string(out.join(name)).unwrap(), "mine");
        let kept = if name == "reframed-9x16.mp4" { left(&out).into_iter().find(|p| p.ends_with(name)).unwrap() } else { out.join("reframed-9x16.mp4") };
        assert_eq!(pictures(&kept), 1200);
        assert!(said.contains(&format!(": {}", kept.strip_prefix(&out).unwrap().to_str().unwrap())), "{said}");
    }
}
