mod common;
use common::*;
use serde_json::json;
use std::{fs, sync::atomic::Ordering::SeqCst, time::{Duration, Instant}};

/// A release of 40 MB that does not compress.
fn world() -> (World, u64) {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let src = w.dir.path().join("src-1.1.0");
    fs::write(src.join("big.bin"), noise(40 << 20, 5)).unwrap();
    let zip = w.dir.path().join("big.zip");
    let (files, bytes) = pack("folder", &zip, &[src.to_str().unwrap()]);
    w.publish_zip("1.1.0", "stable", &zip, files, bytes);
    let size = fs::metadata(&zip).unwrap().len();
    w.server.clear();
    (w, size)
}
/// A download that stopped early and was kept. Returns the archive so far, and its size.
fn stopped(w: &World) -> (std::path::PathBuf, u64) {
    w.fault("1.1.0", Fault { drop_after: 9 << 20, drops: 1000, ..Default::default() });
    // Each try makes real progress here, so a limit of 0 stops after the first.
    let r = w.job("update_download", json!({"retries": 0}));
    assert!(r["error"].as_str().unwrap().contains("kept"), "{r}");
    w.fault("1.1.0", Fault::default());
    w.server.clear();
    let [part] = &parts(w)[..] else { panic!("{:?}", parts(w)) };
    (part.clone(), fs::metadata(part).unwrap().len())
}

#[test]
fn dropped_connections_carry_on() {
    let (w, size) = world();
    w.fault("1.1.0", Fault { drop_after: 9 << 20, drops: 4, ..Default::default() });
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], &r["attempts"]), (&json!("ready"), &json!(5)), "{r}");
    let (log, sent) = w.server.clear();
    println!("{size} bytes, sent {sent} over {log:?}");
    assert!(sent < size + (4 << 20), "resuming must not start over");
    assert_eq!(w.open(), "1.1.0");
}

#[test]
fn giving_up_keeps_what_arrived() {
    let (w, size) = world();
    let (_, have) = stopped(&w);
    assert!(have > 8 << 20, "{have}");
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], &r["resumed_bytes"]), (&json!("ready"), &json!(have)), "{r}");
    assert!(w.server.clear().1 < size - have + (1 << 20));
}

/// Windows words this as "actively refused", which must not be taken for a refused release.
#[test]
fn a_server_that_is_down_costs_nothing() {
    let (mut w, _) = world();
    let (old, have) = stopped(&w);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let good = w.releases[0]["platforms"]["windows-x86_64"]["url"].clone();
    w.releases[0]["platforms"]["windows-x86_64"]["url"] = json!(format!("http://127.0.0.1:{closed}/a.zip"));
    w.publish();
    let r = w.job("update_download", json!({"retries": 0}));
    println!("{r}");
    assert!(r["error"].as_str().unwrap().contains("kept"), "{r}");
    // It went on in a new folder, and the old one is gone.
    assert!(!old.exists() && fs::metadata(&parts(&w)[0]).unwrap().len() == have, "{:?}", parts(&w));
    w.releases[0]["platforms"]["windows-x86_64"]["url"] = good;
    w.publish();
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], &r["resumed_bytes"]), (&json!("ready"), &json!(have)), "{r}");
}

#[test]
fn servers_that_cannot_resume_still_work() {
    for fault in [Fault { ignore_range: true, ..Default::default() }, Fault { wrong_range: true, ..Default::default() }, Fault { refuse_range: true, ..Default::default() }] {
        let (w, _) = world();
        w.fault("1.1.0", Fault { drop_after: 9 << 20, drops: 1, ..fault });
        let r = w.job("update_download", json!({}));
        assert_eq!(r["state"], "ready", "{r}");
        assert_eq!(w.open(), "1.1.0");
    }
}

#[test]
fn a_damaged_partial_download_is_noticed_and_replaced() {
    // Changed in the middle, and longer than it can be. Neither is what was recorded, so both stay.
    for longer in [false, true] {
        let (w, size) = world();
        let (old, _) = stopped(&w);
        let mut half = fs::read(&old).unwrap();
        if longer { half.extend(noise(50 << 20, 1)) } else { half[1000] ^= 1 }
        fs::write(&old, &half).unwrap();
        let r = w.job("update_download", json!({}));
        assert_eq!((&r["state"], &r["resumed_bytes"]), (&json!("ready"), &json!(0)), "{r}");
        assert!(w.server.clear().1 >= size, "the whole again");
        assert_eq!(parts(&w), std::slice::from_ref(&old));
        assert!(fs::read(&old).unwrap() == half);
        assert_eq!(r["left_alone"], json!([format!("updates/work/{}", old.parent().unwrap().file_name().unwrap().to_str().unwrap())]));
    }
}

/// A kill leaves a download nobody could write down. Once the whole archive is checked, the
/// beginning of it is known to be ours.
#[cfg(debug_assertions)]
#[test]
fn what_a_kill_left_is_continued_and_then_cleared() {
    let (w, _) = world();
    killed_at(&w, "update_download", "download-half");
    let have = fs::metadata(&parts(&w)[0]).unwrap().len();
    let r = w.job("update_cancel", json!({}));
    assert_eq!((r["left_alone"].as_array().unwrap().len(), parts(&w).len()), (1, 1), "{r}");
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], &r["resumed_bytes"], &r["left_alone"]), (&json!("ready"), &json!(have), &json!([])), "{r}");
    assert_eq!(fs::read_dir(w.root.join("updates/work")).unwrap().count(), 0);
}

#[test]
fn slow_is_fine_but_silent_is_not() {
    let (w, _) = world();
    // Takes about 5 seconds in all, with a limit of 1 second of silence.
    w.fault("1.1.0", Fault { bytes_per_second: 8 << 20, ..Default::default() });
    let begin = Instant::now();
    let r = w.job("update_download", json!({"stall_seconds": 1, "retries": 0}));
    assert_eq!(r["state"], "ready", "{r}");
    assert!(begin.elapsed() > Duration::from_secs(4));
    let (w, _) = world();
    w.fault("1.1.0", Fault { silent: true, ..Default::default() });
    let begin = Instant::now();
    let r = w.job("update_download", json!({"stall_seconds": 1, "retries": 1}));
    assert!(r["error"].as_str().unwrap().contains("could not be reached"), "{r}");
    assert!(begin.elapsed() < Duration::from_secs(12), "{:?}", begin.elapsed());
    w.fault("1.1.0", Fault { busy_answers: 2, ..Default::default() });
    assert_eq!(w.job("update_download", json!({}))["state"], "ready");
}

#[test]
fn going_live_pauses_the_download() {
    let (w, _) = world();
    w.fault("1.1.0", Fault { bytes_per_second: 10 << 20, ..Default::default() });
    let root = media_update::store::Root(w.root.clone());
    let child = w.command("update_download", json!({}));
    wait_for("2 MB", 30, || parts(&w).first().is_some_and(|p| fs::metadata(p).is_ok_and(|m| m.len() > 2 << 20)));
    let live = root.hold(media_update::store::Work::Streaming).unwrap();
    let begin = Instant::now();
    let r: serde_json::Value = serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
    println!("paused {:?} after going live", begin.elapsed());
    assert_eq!(r["state"], "paused", "{r}");
    let have = r["downloaded"].as_u64().unwrap();
    assert!(have > 1 << 20 && begin.elapsed() < Duration::from_secs(2), "{r}");
    assert_eq!(w.job("update_download", json!({}))["state"], "paused");
    drop(live);
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], r["resumed_bytes"].as_u64()), (&json!("ready"), Some(have)), "{r}");
}

#[test]
fn two_downloads_do_not_collide() {
    let (w, _) = world();
    slow(&w, "1.1.0");
    let first = downloading(&w, json!({}));
    let r = w.job("update_download", json!({}));
    assert!(r["error"].as_str().unwrap().contains("already being downloaded"), "{r}");
    // Starting the app is not held up by a download.
    let start = Instant::now();
    assert_eq!(w.open(), "1.0.0");
    println!("started in {:?} during a download", start.elapsed());
    w.fault("1.1.0", Fault::default());
    assert_eq!(answer(first)["state"], "ready");
}

#[test]
fn a_speed_limit_is_kept() {
    let (w, size) = world();
    let begin = Instant::now();
    let r = w.job("update_download", json!({"limit_mbit": 10}));
    assert_eq!(r["state"], "ready", "{r}");
    let rate = size as f64 * 8e-6 / r["download_seconds"].as_f64().unwrap();
    println!("limit 10 Mbit/s, measured {rate:.1}, {:?} in all", begin.elapsed());
    assert!((6. ..=10.4).contains(&rate));
}

/// A server that drops connections and cannot resume must end in an error after `retries`, not run for ever.
#[test]
fn retries_run_out_when_the_server_cannot_resume() {
    for refuse in [false, true] {
        let mut w = World::new();
        w.release("1.1.0", "stable", "well");
        w.server.clear();
        w.fault("1.1.0", Fault { drop_after: 2_500_000, drops: usize::MAX, refuse_range: refuse, ignore_range: !refuse, ..Default::default() });
        let mut child = w.command("update_download", json!({"retries": 2}));
        let begin = Instant::now();
        while child.try_wait().unwrap().is_none() && begin.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let ended = child.try_wait().unwrap().is_some();
        let _ = child.kill();
        let requests = w.server.state.log.lock().unwrap().iter().filter(|l| l.contains(".zip")).count();
        println!("refuse_range={refuse}: ended={ended} after {:?}, {requests} requests, {} MB sent", begin.elapsed(), w.server.state.sent.load(SeqCst) >> 20);
        assert!(ended, "retries 2, but still downloading after 60 s: {requests} requests, {} MB sent for a 3 MB file", w.server.state.sent.load(SeqCst) >> 20);
    }
}

#[test]
fn a_tiny_speed_limit_is_answered() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let r = answer(w.command("update_download", json!({"limit_mbit": 0.000001})));
    assert!(r["error"].is_string() || r["state"].is_string(), "{r}");
}

/// A maintenance page with status 200 while a download is half done.
#[test]
fn a_web_page_does_not_delete_the_partial_download() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    let name = "LogicCut-Studio-v1.1.0-win64.zip";
    w.fault("1.1.0", Fault { drop_after: 2_500_000, drops: usize::MAX, ..Default::default() });
    let _ = w.job("update_download", json!({"retries": 0}));
    let size = || parts(&w).iter().map(|p| fs::metadata(p).unwrap().len()).sum::<u64>();
    let before = size();
    assert!(before > 2_000_000, "control: {before}");
    w.server.put(name, b"<h1>Back soon</h1>".to_vec(), Fault { ignore_range: true, ..Default::default() });
    let r = w.job("update_download", json!({"retries": 0}));
    assert_eq!(size(), before, "{r}");
}

/// Only files this updater made may be deleted from its folders.
#[test]
fn a_personal_file_in_the_download_folder_is_kept() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    // The second is what an earlier updater called this very download.
    let old = format!("updates/download/{}.part", w.releases[0]["platforms"]["windows-x86_64"]["sha256"].as_str().unwrap());
    let films = ["updates/work/film.mp4".into(), old].map(|name| w.root.join(name));
    for film in &films {
        fs::create_dir_all(film.parent().unwrap()).unwrap();
        fs::write(film, b"precious").unwrap();
    }
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    assert!(films.iter().all(|f| fs::read(f).is_ok_and(|b| b == b"precious")));
}

/// Many error pages are sent without a length.
#[test]
fn a_web_page_without_a_length_does_not_delete_it_either() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    w.fault("1.1.0", Fault { drop_after: 2_500_000, drops: usize::MAX, ..Default::default() });
    let _ = w.job("update_download", json!({"retries": 0}));
    w.fault("1.1.0", Fault { page: true, ..Default::default() });
    let r = w.job("update_download", json!({"retries": 0}));
    assert!(r["error"].as_str().unwrap().contains("web page"), "{r}");
    w.fault("1.1.0", Fault::default());
    let r = w.job("update_download", json!({}));
    assert_eq!((&r["state"], r["resumed_bytes"].as_u64() > Some(2_000_000)), (&json!("ready"), true), "{r}");
}
