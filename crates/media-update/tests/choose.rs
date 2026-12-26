//! What the creator asked for last is what happens, also when it is asked during a download.
mod common;
use common::*;
use serde_json::json;
use std::time::Instant;

#[test]
fn a_chosen_version_is_not_replaced_by_the_automatic_download() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    w.release("1.2.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({"version": "1.1.0"}))["ready"], "1.1.0");
    let r = w.job("update_download", json!({}));
    assert_eq!(r["ready"], "1.1.0", "the choice was replaced");
}

#[test]
fn going_back_wins_over_a_download_that_is_still_running() {
    let mut w = World::new();
    installed(&mut w, "1.1.0");
    w.release("1.2.0", "stable", "well");
    slow(&w, "1.2.0");
    let child = downloading(&w, json!({}));
    assert_eq!(w.job("update_back", json!({}))["ready"], "1.0.0");
    w.fault("1.2.0", Fault::default());
    let r = answer(child);
    assert_eq!(w.open(), "1.0.0", "went back, but the download answered ready={}", r["ready"]);
}

#[test]
fn cancel_stops_a_download_that_is_still_running() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    slow(&w, "1.1.0");
    let child = downloading(&w, json!({}));
    let c = w.job("update_cancel", json!({}));
    assert!(c["error"].is_null() && c["ready"].is_null(), "{c}");
    w.fault("1.1.0", Fault::default());
    assert_eq!(answer(child)["ready"], json!(null), "cancel answered {}, yet the download went on and is ready", c["state"]);
    assert_eq!(w.open(), "1.0.0", "cancel answered {}, yet the update was installed", c["state"]);
}

/// 1.2.0 waits, someone also picks 1.1.0, and restarts into 1.2.0 before that download ends.
#[test]
fn never_moves_to_an_older_version_by_itself() {
    let mut w = World::new();
    w.release("1.2.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.2.0");
    w.release("1.1.0", "stable", "well");
    slow(&w, "1.1.0");
    let mut child = downloading(&w, json!({"version": "1.1.0"}));
    assert_eq!(w.open(), "1.2.0");
    assert!(child.try_wait().unwrap().is_none(), "the restart must fall inside the download");
    w.fault("1.1.0", Fault::default());
    let _ = answer(child);
    assert_eq!(w.open(), "1.2.0", "an older version replaced it");
}

/// 1.1.0 already waits because of an automatic download. Asking for it makes it the choice.
#[test]
fn choosing_the_version_that_already_waits_counts() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    assert_eq!(w.job("update_download", json!({"version": "1.1.0"}))["ready"], "1.1.0");
    w.release("1.2.0", "stable", "well");
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
    // Control: after canceling, the newest one is offered again.
    assert_eq!(w.job("update_cancel", json!({}))["ready"], json!(null));
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.2.0");
}

/// The server has stopped sending, so the download cannot notice at once.
#[test]
fn cancel_also_wins_when_the_server_is_silent() {
    let mut w = World::new();
    w.release("1.1.0", "stable", "well");
    w.server.clear();
    w.fault("1.1.0", Fault { silent: true, ..Default::default() });
    let child = w.command("update_download", json!({"stall_seconds": 12}));
    wait_for("the download asks", 30, || w.server.state.log.lock().unwrap().iter().any(|l| l.contains(".zip")));
    let begin = Instant::now();
    assert!(w.job("update_cancel", json!({}))["error"].is_null());
    println!("cancel answered after {:?}", begin.elapsed());
    w.fault("1.1.0", Fault::default());
    let r = answer(child);
    assert_eq!((&r["state"], &r["ready"]), (&json!("canceled"), &json!(null)), "{r}");
    assert_eq!(w.open(), "1.0.0");
    // Control: the next one works.
    assert_eq!(w.job("update_download", json!({}))["ready"], "1.1.0");
}
