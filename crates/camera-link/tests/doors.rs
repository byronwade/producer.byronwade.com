//! Strangers on the same network, codes, and what happens while devices are at work.
mod common;
use camera_link::{authority::{Authority, Scope}, pairing::Codes, server::{Config, Link}, windows};
use common::*;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{net::{IpAddr, Ipv4Addr}, sync::atomic::{AtomicU64, Ordering}, time::{Duration, Instant}};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, time::{sleep, timeout}};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strangers_cannot_take_every_place() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    // Four devices that each begin 30 requests and never finish them.
    let mut held = vec![];
    for n in 0..120u8 {
        let mut s = t.tls_from(Ipv4Addr::new(127, 0, 0, 2 + n % 4)).await;
        s.write_all(format!("POST /api/pair HTTP/1.1\r\nHost: 127.0.0.1:{0}\r\nOrigin: https://127.0.0.1:{0}\r\nContent-Type: application/json\r\nContent-Length: 5000\r\n\r\n{{", t.https).as_bytes()).await.unwrap();
        s.flush().await.unwrap();
        held.push(s);
    }
    let began = Instant::now();
    for _ in 0..5 {
        assert_eq!(t.ask("GET", "/api/me", &cookie, "", b"").await.status, 200);
    }
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    // Nobody unknown stays for long.
    let mut last = held.pop().unwrap();
    let mut rest = vec![];
    let _ = timeout(Duration::from_secs(60), last.read_to_end(&mut rest)).await.expect("the PC ends a request that never ends");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stranger_changes_nothing_on_the_pc_page() {
    let t = Test::new().await;
    let mut pc = t.desk_live().await;
    state(&mut pc).await;
    for _ in 0..3 {
        assert_eq!(t.ask("GET", "/api/hello", "", "", b"").await.status, 200);
    }
    while let Ok(Some(Ok(m))) = timeout(Duration::from_secs(1), pc.next()).await {
        assert!(!m.is_text(), "the PC page heard about a stranger: {m}");
    }
}

#[test]
fn one_guesser_does_not_stop_the_others() {
    let mut codes = Codes::default();
    let (code, _) = codes.make(0);
    for n in 0..2000u32 {
        assert!(codes.spend("AAAAAAAA", IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n)), 1).is_err());
    }
    assert_eq!(codes.spend(&code, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 2), Ok(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_device_list_does_not_stop_the_program() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("devices.json"), b"[{\"id\": \"12").unwrap();
    let link = Link::open(Config { loopback: true, ..Config::new(folder.path().into()) }).await.unwrap();
    let t = Test { link, folder, http: 0, https: 0 };
    let seen = state(&mut t.desk_live().await).await;
    assert!(seen["notice"].as_str().unwrap().contains("Pair each device again"), "{seen}");
    assert_eq!(seen["devices"], json!([]));
    assert_eq!(std::fs::read(t.folder.path().join("devices.damaged")).unwrap(), b"[{\"id\": \"12", "set aside, not deleted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn starting_over_after_a_rename_uses_the_new_name() {
    let folder = tempfile::tempdir().unwrap();
    // As if this PC had another name when the certificate was made.
    Authority::open(folder.path(), Scope::loopback("former-name.local".into())).unwrap();
    let link = Link::open(Config { loopback: true, ..Config::new(folder.path().into()) }).await.unwrap();
    let t = Test { link, folder, http: 0, https: 0 };
    assert_eq!(t.link.host(), "former-name.local");
    assert_eq!(t.desk(json!({"do": "forget"})).await.status, 200);
    assert_eq!(t.link.host(), windows::local_name());
}

static LATER: AtomicU64 = AtomicU64::new(0);
fn later() -> u64 {
    camera_link::now() + LATER.load(Ordering::Relaxed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_program_stays_while_a_device_is_at_work() {
    let t = Test::with(later).await;
    let grace = Duration::from_secs(60);
    let wait = |ms: u64| LATER.fetch_add(ms, Ordering::Relaxed);
    let (cookie, _) = t.paired().await;
    assert!(!t.link.finished(grace));
    // The PC page is closed all the time. A device sends a piece now and then.
    for n in 1..=3 {
        wait(40_000);
        t.post(&format!("/api/takes/{TAKE}"), &cookie, Value::Null).await;
        assert_eq!(t.piece(&cookie, TAKE, n, &[n as u8; 2000]).await.status, 200);
        assert!(!t.link.finished(grace), "piece {n}");
    }
    wait(61_000);
    assert!(t.link.finished(grace), "and it ends when nothing happens any more");
    sleep(Duration::from_millis(10)).await;
}
