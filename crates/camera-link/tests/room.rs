//! A drive that is almost full. How much is free is made up here, so no real drive has to be filled.
mod common;
use camera_link::{hex, server::{Config, Link}, sha256};
use common::*;
use serde_json::json;
use std::{net::Ipv4Addr, path::Path, sync::atomic::{AtomicU64, Ordering::Relaxed}, time::Duration};
use tokio::io::AsyncWriteExt;

const KEPT_FREE: u64 = 3 << 30;
/// What fits on the drive before only the part is left that must stay free.
static FITS: AtomicU64 = AtomicU64::new(0);

fn used(folder: &Path) -> u64 {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { used(&e.path()) } else { e.metadata().map_or(0, |m| m.len()) }).sum()
}

fn free(folder: &Path) -> Option<u64> {
    let results = folder.ancestors().find(|f| f.ends_with("Results"))?;
    Some((KEPT_FREE + FITS.load(Relaxed)).saturating_sub(used(results)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_last_space_on_the_drive_is_never_used() {
    const FULL: &str = "The PC is almost out of space. Free some, then send again.";
    let folder = tempfile::tempdir().unwrap();
    let link = Link::open(Config { http_port: 0, https_port: 0, seconds: 3, loopback: true, free, ..Config::new(folder.path().into()) }).await.unwrap();
    link.share(Ipv4Addr::LOCALHOST).await.unwrap();
    let (http, https) = link.ports().unwrap();
    let t = Test { link, folder, http, https };
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "phone.mp4", MP4);
    let (pieces, total) = (split(&all, 12), all.len() as u64);
    let one = pieces[0].len() as u64;
    let notes = 20_000; // take.json and the reports
    let done = |n: &u32| t.results()[0].join("pieces").read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(&format!("{n:06}-")) && e.path().extension().is_some_and(|x| x == "piece"));
    assert_eq!(t.post(&format!("/api/takes/{TAKE}"), &cookie, json!({})).await.status, 200);

    // Room for five of the twelve pieces, which all arrive at the same time.
    FITS.store(one * 5 + notes, Relaxed);
    let mut lines = vec![];
    for (n, p) in (1u32..).zip(&pieces) {
        let mut s = t.tls().await;
        let head = format!("PUT /api/takes/{TAKE}/pieces/{n} HTTP/1.1\r\nHost: 127.0.0.1:{https}\r\nOrigin: https://127.0.0.1:{https}\r\nCookie: {cookie}\r\nX-Sha256: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", hex(&sha256(p)), p.len());
        s.write_all(head.as_bytes()).await.unwrap();
        s.write_all(&p[..p.len() / 2]).await.unwrap();
        s.flush().await.unwrap();
        lines.push((s, p));
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let arriving = t.results()[0].join("pieces").read_dir().unwrap().count();
    assert!((1..=5).contains(&arriving), "{arriving} pieces are arriving");
    let mut arrived = 0;
    for (mut s, p) in lines {
        s.write_all(&p[p.len() / 2..]).await.unwrap();
        s.flush().await.unwrap();
        let a = read(s).await;
        assert!(a.status == 200 || a.status == 507 && a.json()["error"] == FULL, "{} {}", a.status, a.json());
        arrived += usize::from(a.status == 200);
    }
    assert_eq!(arrived, arriving);
    assert_eq!((1..=12).filter(|n| done(n)).count(), arrived, "nothing half written stays behind");

    // More room, and the rest arrives. But it is not enough for putting the film together.
    FITS.store(total * 2 + notes, Relaxed);
    t.send(TAKE, &cookie, &pieces).await;
    let v = t.finish(&cookie, &pieces, false).await;
    assert_eq!((&v["stage"], &v["error"]), (&json!("failed"), &json!(FULL)));
    assert_eq!((1..=12).filter(|n| done(n)).count(), 12, "every piece is still on the PC");
    assert!(!t.results()[0].join("recording.part").exists());

    FITS.store(total * 3 + notes, Relaxed);
    let v = t.finish(&cookie, &pieces, false).await;
    assert_eq!((&v["stage"], row(&v, "Complete")), (&json!("done"), "Yes"));
    assert!(std::fs::read(t.results()[0].join("recording.mp4")).unwrap() == all, "the film holds exactly what was sent");
}
