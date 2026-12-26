//! A working version starts, whatever happened to the files, the folder or the record.
mod common;
use common::*;
use serde_json::json;
use std::{fs, process::{Command, Stdio}, time::Duration};

/// Backup or antivirus software holds the program for three seconds.
#[cfg(windows)]
#[test]
fn a_brief_lock_does_not_condemn_a_proven_version() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    assert_eq!(w.open(), "1.1.0");
    let held = fs::File::options().read(true).share_mode(0).open(w.root.join("versions/1.1.0/app.exe")).unwrap();
    let free = std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(3)); drop(held); });
    let _ = w.launcher().status().unwrap();
    free.join().unwrap();
    w.wait_closed();
    let s = status(&w);
    let offered = w.job("update_download", json!({}));
    assert_eq!(s["current"], "1.1.0", "{s}; next automatic download: {}", offered["state"]);
}

/// The version crashes, but a helper it started lives on beside the returned version.
#[cfg(windows)]
#[test]
fn helpers_of_a_crashed_version_are_closed() {
    let pings = || -> Vec<String> {
        let o = output(Command::new("powershell").args(["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object { $_.CommandLine -match '-n 87 ' } | ForEach-Object { $_.ProcessId }"]));
        String::from_utf8_lossy(&o).split_whitespace().map(str::to_owned).collect()
    };
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let src = w.dir.path().join("src-1.1.0");
    fs::copy("C:/Windows/System32/cmd.exe", src.join("app.exe")).unwrap();
    let zip = w.dir.path().join("cmd.zip");
    let (files, bytes) = pack("folder", &zip, &[src.to_str().unwrap()]);
    w.publish_zip("1.1.0", "stable", &zip, files, bytes);
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    // Only waited for, because the helper also keeps this job's output open.
    let mut child = w.command("update_start", json!({"args": ["/c", "start /b ping -n 87 127.0.0.1 >nul & ping -n 3 127.0.0.1 >nul & exit 3"]}));
    assert!(child.wait().unwrap().success());
    let left = pings();
    for id in &left {
        let _ = Command::new("taskkill").args(["/F", "/PID", id]).output();
    }
    let s = status(&w);
    assert_eq!((&s["current"], &s["failed"][0]["version"]), (&json!("1.0.0"), &json!("1.1.0")), "{s}");
    assert!(left.is_empty(), "returned to 1.0.0, but helpers of 1.1.0 are still running: {left:?}");
}

/// What a crash leaves in holds/ is not locked. Several programs asking at once must not see work.
#[test]
fn a_leftover_hold_is_never_work() {
    let w = World::new();
    let root = media_update::store::Root(w.root.clone());
    fs::create_dir_all(w.root.join("updates/holds")).unwrap();
    fs::write(w.root.join("updates/holds/recording-1-0000000000000000"), b"").unwrap();
    assert!((0..2000).all(|_| root.busy().is_empty()), "control: one at a time");
    let wrong: usize = std::thread::scope(|s| {
        let all: Vec<_> = (0..2).map(|_| s.spawn(|| (0..2000).filter(|_| !root.busy().is_empty()).count())).collect();
        all.into_iter().map(|t| t.join().unwrap()).sum()
    });
    assert_eq!(wrong, 0, "of 4000 answers said a recording was running");
}

#[test]
fn start_arguments_of_the_wrong_type_are_an_error() {
    let w = World::new();
    for args in [json!("film.logiccut"), json!(["film.logiccut", 5])] {
        let r = w.job("update_start", json!({"args": args}));
        w.wait_closed();
        assert!(r["error"].is_string(), "{args} gave {r}; the app got {:?}", w.started());
    }
}

/// 1.2.0 failed, then 1.1.0's program is lost. 1.0.0 is still complete.
#[test]
fn the_last_complete_version_still_starts() {
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    w.release("1.2.0", "stable", "crashes");
    w.job("update_download", json!({}));
    assert_eq!(w.open(), "1.1.0");
    fs::remove_file(w.root.join("versions/1.1.0/app.exe")).unwrap();
    let first = w.launcher().status().unwrap();
    let second = w.launcher().output().unwrap();
    assert!(first.success() && second.status.success(), "nothing starts, though 1.0.0 is complete in {:?}", w.root.join("app.exe").exists());
}

/// Going back to a version that no longer comes up must not lock the person out of the one that worked.
#[test]
fn going_back_to_a_broken_version_returns() {
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    fs::write(w.root.join("behaves.txt"), "crashes").unwrap();
    w.job("update_back", json!({}));
    for _ in 0..4 {
        let _ = w.launcher().status().unwrap();
        w.wait_closed();
    }
    assert_eq!(status(&w)["current"], "1.1.0", "every start: {:?}", w.started());
}

/// A healthy install whose updates folder cannot be written, as on a full or read-only drive.
#[cfg(windows)]
#[test]
fn an_unwritable_updates_folder_does_not_stop_the_app() {
    let w = World::new();
    assert_eq!(w.open(), "1.0.0");
    let updates = w.root.join("updates");
    output(Command::new("icacls").arg(&updates).args(["/deny", "*S-1-1-0:(OI)(CI)(WD,AD)"]));
    let r = w.launcher().stderr(Stdio::piped()).output().unwrap();
    output(Command::new("icacls").arg(&updates).args(["/remove:d", "*S-1-1-0"]));
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    wait_for("1.0.0 runs again", 30, || w.started().len() == 2);
}

/// A waiting update and a record that cannot be replaced: the installed version should still open.
#[test]
fn a_record_that_cannot_be_saved_does_not_stop_the_app() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    w.job("update_download", json!({}));
    let record = w.root.join("updates/state.json");
    let mut p = fs::metadata(&record).unwrap().permissions();
    p.set_readonly(true);
    fs::set_permissions(&record, p.clone()).unwrap();
    let r = w.launcher().stderr(Stdio::piped()).output().unwrap();
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    fs::set_permissions(&record, p).unwrap();
    assert!(r.status.success(), "{}; started {:?}", String::from_utf8_lossy(&r.stderr), w.started());
    wait_for("1.0.0 runs", 30, || w.started().len() == 1);
    assert!(w.started()[0].starts_with("1.0.0"), "{:?}", w.started());
    w.wait_closed();
    assert_eq!(w.open(), "1.1.0", "the update is applied once the record can be saved");
}

/// A new copy unpacked from a release: the launcher is what people start, and nothing has run setup.
#[test]
fn a_fresh_copy_starts() {
    let mut w = World::new();
    fs::remove_dir_all(w.root.join("updates")).unwrap();
    fs::remove_file(w.root.join(".logiccut-version.json")).unwrap();
    // Some other program beside the launcher is never started.
    let r = w.launcher().stderr(Stdio::piped()).output().unwrap();
    assert!(!r.status.success() && String::from_utf8_lossy(&r.stderr).contains("not found"), "{r:?}");
    assert!(w.started().is_empty());
    // The name the app's program has in the real package.
    fs::rename(w.root.join("app.exe"), w.root.join("logiccut-studio.exe")).unwrap();
    let r = w.launcher().stderr(Stdio::piped()).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    wait_for("1.0.0 runs", 30, || w.started().len() == 1);
    // The app then sets updates up itself, and they work.
    assert_eq!(w.job("update_setup", json!({"version": "1.0.0"}))["current"], "1.0.0");
    installed(&mut w, "1.1.0");
}

/// A script reads the result while the app it started stays open.
#[test]
fn a_start_result_arrives_while_the_app_is_open() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "stays");
    w.job("update_download", json!({}));
    let mut child = w.command("update_start", json!({}));
    let mut out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || { let mut text = String::new(); std::io::Read::read_to_string(&mut out, &mut text).unwrap(); text });
    assert!(child.wait().unwrap().success());
    std::thread::sleep(Duration::from_secs(8));
    let arrived = reader.is_finished();
    let app = w.root.join("versions/1.1.0/app.exe");
    output(Command::new("powershell").args(["-NoProfile", "-Command", &format!("Get-Process app | Where-Object {{ $_.Path -eq '{}' }} | Stop-Process -Force", app.display().to_string().replace('/', "\\"))]));
    println!("{}", reader.join().unwrap());
    assert!(arrived, "update_start ended 8 s ago, but its output stays open until the app closes");
}

/// Held for longer than the launcher waits: another version opens this once, and nothing is given up.
#[cfg(windows)]
#[test]
fn a_long_lock_opens_the_previous_version_for_now() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    let held = fs::File::options().read(true).share_mode(0).open(w.root.join("versions/1.1.0/app.exe")).unwrap();
    let r = w.job("update_start", json!({}));
    assert_eq!((&r["started"], &r["returned_from"]), (&json!("1.0.0"), &json!(null)), "{r}");
    assert!(r["reason"].as_str().unwrap().contains("could not start"), "{r}");
    w.wait_closed();
    drop(held);
    let s = status(&w);
    assert_eq!((&s["current"], &s["previous"], &s["failed"]), (&json!("1.1.0"), &json!("1.0.0"), &json!([])), "{s}");
    assert_eq!(w.open(), "1.1.0");
}

/// The lock begins after the waiting version was checked, just before its first start.
#[cfg(windows)]
#[test]
fn a_lock_on_the_first_start_does_not_condemn_the_new_version() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    let root = media_update::store::Root(w.root.clone());
    let (asked, held) = (std::cell::Cell::new(0), std::cell::RefCell::new(None));
    let report = media_update::start::start(&root, &[], &|| {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            *held.borrow_mut() = Some(fs::File::options().read(true).share_mode(0).open(w.root.join("versions/1.1.0/app.exe")).unwrap());
        }
        vec![]
    }).unwrap();
    assert_eq!((report.started.as_str(), report.updated), ("1.0.0", false), "{report:?}");
    drop(held);
    w.wait_closed();
    let s = status(&w);
    assert_eq!((&s["current"], &s["failed"]), (&json!("1.0.0"), &json!([])), "{s}");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    assert_eq!(w.open(), "1.1.0");
}

/// As when a virus scanner removes the program of a version that worked.
#[test]
fn a_lost_program_is_repaired_by_the_next_download() {
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    fs::remove_file(w.root.join("versions/1.1.0/app.exe")).unwrap();
    assert_eq!(w.open(), "1.0.0");
    assert_eq!(status(&w)["failed"], json!([]));
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    assert_eq!(w.open(), "1.1.0");
}

/// Windows never allows the new program to run, although it can be read and checked.
#[cfg(windows)]
#[test]
fn a_new_version_that_is_always_blocked_is_given_up() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    let program = w.root.join("versions/1.1.0/app.exe");
    output(Command::new("icacls").arg(&program).args(["/deny", "*S-1-1-0:(X)"]));
    let opened = w.open();
    let s = status(&w);
    let next = w.job("update_download", json!({}));
    // That download already cleared the given up version away, so there is usually nothing left to unblock.
    let _ = Command::new("icacls").arg(&program).args(["/remove:d", "*S-1-1-0"]).output();
    assert_eq!((opened.as_str(), &s["failed"][0]["version"]), ("1.0.0", &json!("1.1.0")), "{s}");
    assert!(s["failed"][0]["reason"].as_str().unwrap().contains("os error 5"), "{s}");
    assert_eq!(next["state"], "current", "{next}");
}
