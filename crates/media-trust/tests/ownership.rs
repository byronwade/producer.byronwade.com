//! A job may delete, move or replace only what it made itself.
mod common;
use common::*;
use serde_json::{json, Value};
use std::{fs, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, time::{Duration, Instant}};

fn grant(d: &Path, subject: &str) -> Value {
    json!({"record": d.join("record"), "subject": subject, "name": "Ana", "projects": "Any", "purposes": "Any", "uses": "dub", "territories": "worldwide",
        "verify": {"method": "signed_release", "confirmed_by": "P", "evidence": d.join("release.pdf")}})
}
fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    all.sort();
    all
}

#[test]
fn a_file_with_a_working_name_is_not_replaced() {
    let t = tempfile::tempdir().unwrap();
    let (d, record) = (t.path(), t.path().join("record"));
    fs::write(d.join("release.pdf"), "signed by Ana").unwrap();
    let sha = media_trust_hash(b"signed by Ana");
    let mine = [record.join("permissions.head.part"), record.join("evidence").join(format!("{sha}.part"))];
    fs::create_dir_all(record.join("evidence")).unwrap();
    for p in &mine { fs::write(p, "mine").unwrap(); }
    let r = job("permission-grant", &d.join("1"), grant(d, "ana"));
    assert_eq!(r["verified"], true, "{r}");
    let lost: Vec<_> = mine.iter().filter(|p| fs::read(p).ok().as_deref() != Some(b"mine")).collect();
    assert!(lost.is_empty(), "replaced: {lost:?}");
    assert_eq!(names(&record), ["evidence", "permissions.head", "permissions.head.part", "permissions.log"]);
    assert_eq!(names(&record.join("evidence")).len(), 2);
}
fn media_trust_hash(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// Somebody saves a file into the job folder while the export runs, and the export then fails.
#[test]
fn a_failed_export_removes_only_its_own_files() {
    use sha2::Digest;
    let t = tempfile::tempdir().unwrap();
    let (record, out) = (t.path().join("record"), t.path().join("out"));
    fs::create_dir(&record).unwrap();
    let (mut prev, mut text) = ("0".repeat(64), String::new());
    for n in 1..=40_000 {
        let rest = format!("{n} 2026-12-01T00:00:00.000Z check {}", json!({"allowed": false, "subjects": ["p"], "grants": []}));
        prev = sha2::Sha256::digest(format!("{prev} {rest}")).iter().map(|b| format!("{b:02x}")).collect();
        text += &format!("{prev} {rest}\n");
    }
    fs::write(record.join("permissions.log"), text).unwrap();
    fs::write(record.join("permissions.head"), format!("40000 {prev}\n")).unwrap();
    let note = out.join("audit.txt");
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            let begin = Instant::now();
            while !out.join("audit.part").exists() { assert!(begin.elapsed() < Duration::from_secs(60)); }
            fs::write(&note, "mine").unwrap();
        });
        job("permission-audit", &out, json!({"record": record}))
    });
    assert!(r["error"].is_string(), "the file came too late to show anything: {r}");
    assert_eq!(fs::read(&note).ok().as_deref(), Some(&b"mine"[..]), "the export deleted a file it did not make");
    assert_eq!(names(&out), ["audit.txt"]);
}

fn signing(out: &Path, sound: &Path) -> std::process::Child {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-trust")).arg("credentials-sign").arg(out).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(with(studio(), json!({"file": sound, "origin": "drawn"})).to_string().as_bytes()).unwrap();
    child
}

#[test]
fn a_killed_signing_job_leaves_nothing_behind() {
    let t = tempfile::tempdir().unwrap();
    let sound = t.path().join("in/sound.wav");
    fs::create_dir(t.path().join("in")).unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "sine=440:r=48000", "-t", "600", "-ac", "2"], &sound);
    let part = |out: &PathBuf| fs::read_dir(out).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part"));
    let mut hit = 0;
    for n in 0..5 {
        let out = t.path().join(format!("out {n}"));
        let mut child = signing(&out, &sound);
        let begin = Instant::now();
        while !part(&out) && child.try_wait().unwrap().is_none() { assert!(begin.elapsed() < Duration::from_secs(60)); }
        std::thread::sleep(Duration::from_millis(20 * n));
        let inside = part(&out) && child.try_wait().unwrap().is_none();
        child.kill().unwrap();
        child.wait().unwrap();
        hit += inside as u32;
        if inside && !out.join("receipt.json").exists() {
            assert!(!part(&out), "left behind after a kill: {:?}", names(&out));
        }
    }
    println!("{hit} of 5 kills landed while the copy was being written");
    assert!(hit > 0, "no kill landed while the copy was being written");
}

/// What an earlier version left cannot be told from somebody's own file, so it is only reported.
#[test]
fn an_old_leftover_is_kept_and_mentioned() {
    let t = tempfile::tempdir().unwrap();
    let (picture, out) = (t.path().join("a.png"), t.path().join("out"));
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=s=200x100", "-frames:v", "1"], &picture);
    fs::create_dir(&out).unwrap();
    fs::write(out.join("signing 4242.part"), "mine").unwrap();
    let r = job("credentials-sign", &out, with(studio(), json!({"file": picture, "origin": "drawn"})));
    assert_eq!(r["integrity"], "intact", "{r}");
    assert_eq!(fs::read(out.join("signing 4242.part")).unwrap(), b"mine");
    assert!(r["warnings"].to_string().contains("signing 4242.part"), "{r}");
}
