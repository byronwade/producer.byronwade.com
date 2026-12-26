mod common;
use common::*;
use serde_json::json;
use std::{fs, time::{Duration, Instant}};

#[test]
fn a_beginner_updates_and_can_go_back() {
    let mut w = World::new();
    let precious = w.precious();
    // Clean control: nothing newer.
    w.release("1.0.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["state"], "current");
    assert_eq!(w.open(), "1.0.0");
    w.release("1.1.0", "stable", "well");
    w.release("1.2.0-preview.1", "preview", "well");
    let r = w.job("update_check", json!({}));
    assert_eq!((&r["update"], &r["state"]), (&json!("1.1.0"), &json!("current")), "{r}");
    assert_eq!(r["releases"][0]["version"], "1.2.0-preview.1");
    assert_eq!(r["releases"][2]["reason"], "This is the version you have");
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], &r["ready"], &r["current"]), (&json!("ready"), &json!("1.1.0"), &json!("1.0.0")), "{r}");
    // A second run has nothing to do and downloads nothing.
    w.server.clear();
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    assert!(w.server.clear().0.iter().all(|l| l.starts_with("/releases.json")));
    assert_eq!(w.started().len(), 1, "a download must not start or change anything");
    assert_eq!(w.open(), "1.1.0");
    let s = w.job("update_status", json!({}));
    assert_eq!((&s["state"], &s["current"], &s["previous"]), (&json!("current"), &json!("1.1.0"), &json!("1.0.0")), "{s}");
    assert_eq!(w.open(), "1.1.0");
    // Back to 1.0.0 by hand. 1.1.0 is then not pushed again, but can be chosen.
    assert_eq!(w.job("update_back", json!({}))["ready"], "1.0.0");
    assert_eq!(w.open(), "1.0.0");
    assert_eq!(w.job("update_download", json!({}))["state"], "current");
    assert_eq!(w.job("update_download", json!({"version": "1.1.0"}))["ready"], "1.1.0");
    assert_eq!(w.open(), "1.1.0");
    // The preview channel, then a stable release that is newer than the preview.
    assert_eq!(w.job("update_download", json!({"channel": "preview"}))["ready"], "1.2.0-preview.1");
    assert_eq!(w.open(), "1.2.0-preview.1");
    assert_eq!(w.job("update_download", json!({}))["state"], "current", "stable 1.1.0 is older than this preview");
    w.release("1.2.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.2.0");
    assert_eq!(w.open(), "1.2.0");
    // The next automatic check clears away what is left over.
    assert_eq!(w.job("update_download", json!({}))["state"], "current");
    assert_eq!(w.precious(), precious, "projects, settings and version 1.0.0 must not change");
    assert!(!w.root.join("versions/1.1.0/app.exe").exists() && !w.root.join("versions/1.1.0/obs-runtime").exists(), "versions nothing refers to are removed");
    assert!(w.root.join("versions/1.2.0-preview.1/app.exe").exists());
}

#[test]
fn bad_first_starts_return_to_the_version_that_worked() {
    for (behaves, why) in [("crashes", "closed while starting"), ("hangs", "within 10 seconds"), ("unhealthy", "video engine")] {
        let mut w = World::waiting(10);
        let precious = w.precious();
        w.release("1.1.0", "stable", behaves);
        assert_eq!(w.job("update_download", json!({}))["state"], "ready");
        let begin = Instant::now();
        assert_eq!(w.open(), "1.0.0", "{behaves}");
        println!("{behaves}: back on 1.0.0 after {:?}", begin.elapsed());
        assert!(w.started()[0].starts_with("1.1.0"));
        let s = w.job("update_status", json!({}));
        assert_eq!((&s["state"], &s["current"]), (&json!("current"), &json!("1.0.0")), "{s}");
        assert!(s["failed"][0]["reason"].as_str().unwrap().contains(why), "{s}");
        // Not offered again by itself, but a newer one is.
        assert_eq!(w.job("update_download", json!({}))["state"], "current");
        w.release("1.1.1", "stable", "well");
        assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.1");
        assert_eq!(w.open(), "1.1.1");
        assert_eq!(w.precious(), precious);
    }
}

#[test]
fn a_program_that_cannot_run_returns_too() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let src = w.dir.path().join("src-1.1.0");
    fs::write(src.join("app.exe"), b"this is not a program").unwrap();
    let zip = w.dir.path().join("b.zip");
    let (files, bytes) = pack("folder", &zip, &[src.to_str().unwrap()]);
    w.publish_zip("1.1.0", "stable", &zip, files, bytes);
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    assert_eq!(w.open(), "1.0.0");
}

#[test]
fn closing_early_is_not_a_failure_until_it_happens_twice() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "closes");
    w.job("update_download", json!({}));
    assert_eq!(w.open(), "1.1.0");
    assert_eq!(w.job("update_status", json!({}))["state"], "trying");
    assert!(w.job("update_download", json!({}))["error"].as_str().unwrap().contains("first start"));
    assert_eq!(w.open(), "1.1.0");
    assert_eq!(w.open(), "1.0.0");
}

#[test]
fn never_applied_while_something_is_going_on() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    let root = media_update::store::Root(w.root.clone());
    use media_update::store::Work::*;
    for (work, name) in [(Recording, "recording"), (Streaming, "streaming"), (Rendering, "rendering"), (Unsaved, "unsaved")] {
        // Told by the caller.
        let mut busy = json!({"recording": false, "streaming": false, "rendering": false, "unsaved": false});
        busy[name] = json!(true);
        let r = w.job("update_restart", json!({"busy": busy}));
        assert_eq!((&r["restart"], &r["waiting_for"]), (&json!(false), &json!([name])), "{r}");
        let r = w.job("update_start", json!({"busy": busy}));
        assert_eq!((&r["started"], &r["updated"], &r["waiting_for"]), (&json!("1.0.0"), &json!(false), &json!([name])), "{r}");
        w.wait_closed();
        // Seen from another process, without being told.
        let hold = root.hold(work).unwrap();
        assert_eq!(w.job("update_restart", json!({}))["restart"], false);
        assert!(w.launcher().status().unwrap().success());
        assert_eq!(w.job("update_status", json!({}))["current"], "1.0.0", "{name}");
        drop(hold);
        w.wait_closed();
    }
    // A forgotten answer is an error, never "not busy".
    let r = w.job("update_restart", json!({"busy": {"recording": false, "streaming": false, "rendering": false}}));
    assert!(r["error"].as_str().unwrap().contains("unsaved"), "{r}");
    // A copy that is simply open also keeps the update waiting.
    let open = root.hold(Open).unwrap();
    assert!(w.launcher().status().unwrap().success());
    assert_eq!(w.job("update_status", json!({}))["state"], "ready");
    assert_eq!(w.job("update_restart", json!({}))["restart"], true, "being open does not stop a restart");
    // The app restarting itself: the launcher waits for it to close.
    let mut launcher = w.launcher().arg("--start-after-close").arg("my film.logiccut").spawn().unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert!(launcher.try_wait().unwrap().is_none());
    drop(open);
    assert!(launcher.wait().unwrap().success());
    assert_eq!(w.started().last().unwrap(), "1.1.0 well my film.logiccut");
}

/// Work that begins while the waiting version is being checked.
#[test]
fn busy_is_asked_again_right_before_switching() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    let root = media_update::store::Root(w.root.clone());
    let asked = std::cell::Cell::new(0);
    let report = media_update::start::start(&root, &[], &|| {
        asked.set(asked.get() + 1);
        if asked.get() == 1 { vec![] } else { vec![media_update::store::Work::Recording] }
    }).unwrap();
    assert_eq!((report.started.as_str(), report.updated, asked.get()), ("1.0.0", false, 2), "{report:?}");
    assert_eq!(report.waiting_for, [media_update::store::Work::Recording]);
    let s = w.job("update_status", json!({}));
    assert_eq!((&s["current"], &s["ready"]), (&json!("1.0.0"), &json!("1.1.0")), "{s}");
    w.wait_closed();
    assert_eq!(w.open(), "1.1.0");
}

/// Each start writes cache.log beside the program, and here someone also saved a film there.
#[test]
fn a_version_that_wrote_in_its_own_folder_still_counts() {
    let mut w = World::new();
    for v in ["1.1.0", "1.2.0"] {
        w.release(v, "stable", "well");
        assert_eq!(w.job("update_download", json!({}))["ready"], *v);
        assert_eq!(w.open(), v);
        fs::write(w.root.join(format!("versions/{v}/film.logiccut")), v).unwrap();
    }
    assert!(w.root.join("versions/1.1.0/cache.log").exists());
    w.job("update_back", json!({}));
    assert_eq!(w.open(), "1.1.0");
    w.server.clear();
    assert_eq!(w.job("update_download", json!({"version": "1.2.0"}))["ready"], "1.2.0");
    assert!(w.server.clear().0.iter().all(|l| l.starts_with("/releases.json")), "nothing to download again");
    assert_eq!(w.open(), "1.2.0");
    for name in ["state.json", "state.copy.json"] {
        fs::remove_file(w.root.join("updates").join(name)).unwrap();
    }
    assert_eq!(w.open(), "1.2.0");
    // Damaged and chosen again: a clean copy comes beside it, and the film stays where it is.
    w.job("update_back", json!({}));
    assert_eq!(w.open(), "1.1.0");
    fs::write(w.root.join("versions/1.2.0/obs-runtime/part 1.txt"), b"damaged").unwrap();
    assert_eq!(w.job("update_download", json!({"version": "1.2.0"}))["ready"], "1.2.0");
    assert_eq!(w.open(), "1.2.0");
    assert_eq!(folder(&w, "1.2.0"), w.root.join("versions/1.2.0 (2)"));
    assert_eq!(fs::read(w.root.join("versions/1.2.0/film.logiccut")).unwrap(), b"1.2.0");
    // The copy with another name is found again too when the record is lost.
    for name in ["state.json", "state.copy.json"] {
        fs::remove_file(w.root.join("updates").join(name)).unwrap();
    }
    assert_eq!((w.open(), folder(&w, "1.2.0")), ("1.2.0".into(), w.root.join("versions/1.2.0 (2)")));
}

#[test]
fn a_late_version_that_is_recording_is_not_closed() {
    let mut w = World::waiting(10);
    w.release("1.1.0", "stable", "records");
    w.job("update_download", json!({}));
    assert_eq!(w.open(), "1.1.0");
    let s = w.job("update_status", json!({}));
    assert_eq!((&s["state"], &s["current"]), (&json!("current"), &json!("1.1.0")), "14 seconds is past the limit of 10: {s}");
    assert_eq!(w.started().len(), 1);
}

#[test]
fn opening_twice_during_the_first_start_does_not_undo_it() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "slow");
    w.root.join("updates").exists().then_some(()).unwrap();
    w.job("update_download", json!({}));
    let mut launchers: Vec<_> = (0..4).map(|_| { std::thread::sleep(Duration::from_millis(100)); w.launcher().spawn().unwrap() }).collect();
    launchers.iter_mut().for_each(|l| assert!(l.wait().unwrap().success()));
    w.wait_closed();
    assert!(w.started().iter().all(|l| l.starts_with("1.1.0")), "{:?}", w.started());
    assert_eq!(w.job("update_status", json!({}))["current"], "1.1.0");
}

#[test]
fn a_damaged_or_withdrawn_waiting_update_is_dropped() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    for damage in 0..3 {
        assert_eq!(w.job("update_download", json!({}))["state"], "ready");
        let dll = folder(&w, "1.1.0").join("obs-runtime/bin/obs.dll");
        match damage {
            0 => fs::write(&dll, noise(3_000_000, 99)).unwrap(),
            1 => fs::remove_file(&dll).unwrap(),
            _ => fs::write(dll.with_file_name("extra.dll"), b"planted").unwrap(),
        }
        assert_eq!(w.open(), "1.0.0");
        assert_eq!(w.job("update_status", json!({}))["ready"], json!(null));
        if damage == 2 {
            fs::remove_file(dll.with_file_name("extra.dll")).unwrap();
        }
    }
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
    w.releases.clear();
    w.publish();
    assert_eq!(w.job("update_check", json!({}))["ready"], json!(null));
    assert_eq!(w.open(), "1.0.0");
}

#[test]
fn work_saved_inside_an_old_version_is_kept() {
    let mut w = World::new();
    for v in ["1.1.0", "1.2.0", "1.3.0"] {
        w.release(v, "stable", "well");
        assert_eq!(w.job("update_download", json!({}))["ready"], *v);
        assert_eq!(w.open(), v);
        if v == "1.1.0" {
            fs::write(w.root.join("versions/1.1.0/my film.logiccut"), b"precious").unwrap();
            fs::write(w.root.join("versions/1.1.0/obs-runtime/part 3.txt"), b"edited by hand").unwrap();
        }
    }
    assert_eq!(w.job("update_download", json!({}))["state"], "current");
    assert_eq!(fs::read(w.root.join("versions/1.1.0/my film.logiccut")).unwrap(), b"precious");
    assert_eq!(fs::read(w.root.join("versions/1.1.0/obs-runtime/part 3.txt")).unwrap(), b"edited by hand");
    assert!(!w.root.join("versions/1.1.0/app.exe").exists());
}

#[test]
fn a_lost_or_damaged_record_still_starts_something_that_works() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    w.job("update_download", json!({}));
    assert_eq!(w.open(), "1.1.0");
    let (a, b) = (w.root.join("updates/state.json"), w.root.join("updates/state.copy.json"));
    fs::write(&a, b"{\"schema\":1,\"curr").unwrap();
    assert_eq!(w.open(), "1.1.0");
    fs::write(&a, [0; 900]).unwrap();
    fs::remove_file(&b).unwrap();
    assert_eq!(w.open(), "1.1.0");
    let s = w.job("update_status", json!({}));
    assert_eq!((&s["previous"], &s["list_number"]), (&json!("1.0.0"), &json!(1)), "{s}");
    // The new program vanishes, as when a virus scanner removes it.
    fs::remove_file(w.root.join("versions/1.1.0/app.exe")).unwrap();
    assert_eq!(w.open(), "1.0.0");
}

#[test]
fn setup_mistakes_are_explained() {
    let w = World::new();
    assert!(w.job("update_setup", json!({"version": "1.0.0", "start": "app.exe"}))["error"].as_str().unwrap().contains("already"));
    let empty = w.dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    for (extra, why) in [
        (json!({"root": empty, "version": "1.0.0", "start": "../app.exe"}), "inside"),
        (json!({"root": empty, "version": "1.0.0", "start": "none.exe"}), "Cannot open"),
        (json!({"root": empty, "version": "../1", "start": "a.exe"}), "not a version"),
    ] {
        let r = w.job("update_setup", extra);
        assert!(r["error"].as_str().unwrap().contains(why), "{r}");
    }
    assert!(w.job("update_status", json!({"root": empty}))["error"].as_str().unwrap().contains("not set up"));
    assert!(w.job("update_back", json!({}))["error"].as_str().unwrap().contains("no earlier"));
}

/// 160 characters plus the longest name inside, 57, is below the limit of 250, whatever the alphabet.
#[test]
fn a_japanese_folder_name_is_not_too_long() {
    for letter in ["a", "動"] {
        let mut w = World::new();
        let used = w.root.to_str().unwrap().encode_utf16().count();
        let root = w.dir.path().join(letter.repeat(160usize.saturating_sub(used - 17)));
        fs::rename(&w.root, &root).unwrap();
        w.root = root;
        w.release("1.1.0", "stable", "well");
        let r = w.job("update_download", json!({}));
        let long = w.root.to_str().unwrap().encode_utf16().count();
        assert_eq!(r["ready"], "1.1.0", "{letter}: the install folder is {long} characters: {r}");
    }
}

/// A person copied a version folder by hand as a backup.
#[test]
fn a_copy_made_by_hand_is_not_emptied() {
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    let copy = w.root.join("versions/1.1.0 - Copy");
    fs::create_dir_all(copy.join("obs-runtime/bin")).unwrap();
    for f in ["app.exe", "version.txt", ".logiccut-version.json", "obs-runtime/bin/obs.dll"] {
        fs::copy(w.root.join("versions/1.1.0").join(f), copy.join(f)).unwrap();
    }
    assert_eq!(w.job("update_download", json!({}))["state"], "current");
    assert!(copy.join("app.exe").exists(), "the backup was emptied: exists={}", copy.exists());
}
