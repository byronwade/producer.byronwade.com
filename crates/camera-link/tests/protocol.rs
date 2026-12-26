//! The whole protocol over real TLS on 127.0.0.1. The client trusts only the generated authority.
mod common;
use camera_link::{hex, server::{Config, Link}, sha256};
use common::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{net::Ipv4Addr, sync::atomic::{AtomicU64, Ordering}, time::Duration};
use tokio::{io::AsyncWriteExt, net::TcpStream};
use tokio_tungstenite::tungstenite::Message;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setup_page_offers_only_the_certificate() {
    let t = Test::new().await;
    let get = |path: &'static str, host: String| {
        let port = t.http;
        async move {
            let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
            read(s).await
        }
    };
    let host = format!("127.0.0.1:{}", t.http);
    let c = get("/logiccut-cameras.crt", host.clone()).await;
    assert_eq!(c.body, t.link.root().unwrap());
    assert!(c.head.contains("application/x-x509-ca-cert"));
    assert_eq!(get("/", host.clone()).await.status, 200);
    for path in ["/camera.js", "/api/hello", "/api/pair", "/api/me", "/pc/do", "/pc.js", "/authority.key", "/../authority.key", "/api/takes/x"] {
        assert_eq!(get(path, host.clone()).await.status, 404, "{path}");
    }
    assert_eq!(get("/", "evil.example".into()).await.status, 421);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_works_without_pairing() {
    let t = Test::new().await;
    for (method, path) in [("GET", "/api/me".to_string()), ("POST", format!("/api/takes/{TAKE}")), ("GET", format!("/api/takes/{TAKE}")), ("PUT", format!("/api/takes/{TAKE}/pieces/1"))] {
        for cookie in ["", "__Host-logiccut=", "__Host-logiccut=x.y", "__Host-logiccut=0000000000000000.0000"] {
            assert_eq!(t.ask(method, &path, cookie, "", b"").await.status, 401, "{method} {path} {cookie}");
        }
    }
    let f = t.post(&format!("/api/takes/{TAKE}/finish"), "", json!({"pieces": ["x"], "phone": {}})).await;
    assert_eq!(f.status, 401);
    assert!(t.live("", &format!("https://127.0.0.1:{}", t.https)).await.unwrap_err().contains("401"));
    assert_eq!(std::fs::read_dir(t.folder.path().join("Results")).unwrap().count(), 0);
    for path in ["/pc/do", "/pc/certificate", "/pc.js", "/devices.json", "/api/start", "/api/record"] {
        assert_eq!(t.ask("GET", path, "", "", b"").await.status, 404, "{path}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_from_other_pages_are_refused() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    for origin in ["https://evil.example", "null", "http://127.0.0.1"] {
        let a = t.raw(format!("POST /api/takes/{TAKE} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {origin}\r\nCookie: {cookie}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", t.https).into_bytes()).await;
        assert_eq!(a.status, 403, "{origin}");
        assert!(t.live(&cookie, origin).await.is_err());
    }
    let a = t.raw(format!("GET /api/me HTTP/1.1\r\nHost: evil.example:{}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n", t.https).into_bytes()).await;
    assert_eq!(a.status, 421);
    let hello = |origin: String| t.raw(format!("GET /api/hello HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {origin}\r\nConnection: close\r\n\r\n", t.https).into_bytes());
    assert!(!hello("https://evil.example".into()).await.head.contains("access-control-allow-origin"));
    assert!(hello(format!("http://127.0.0.1:{}", t.http)).await.head.contains("access-control-allow-origin"));
}

static LATER: AtomicU64 = AtomicU64::new(0);
fn later() -> u64 {
    camera_link::now() + LATER.load(Ordering::Relaxed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codes_expire_work_once_and_cannot_be_guessed() {
    let t = Test::with(later).await;
    let pair = |code: String| t.post("/api/pair", "", json!({"code": code, "name": "Phone", "role": "Side"}));
    let code = t.link.new_code();
    LATER.fetch_add(5 * 60_000 + 1, Ordering::Relaxed);
    let a = pair(code).await;
    assert!(a.status == 403 && a.json()["error"].as_str().unwrap().contains("expired"));

    let code = t.link.new_code();
    // Typed by hand: small letters and a space are fine.
    assert_eq!(pair(format!("{} {}", &code[..4].to_lowercase(), &code[4..])).await.status, 200);
    let a = pair(code).await;
    assert!(a.status == 403 && a.json()["error"].as_str().unwrap().contains("already used"));

    let old = t.link.new_code();
    let new = t.link.new_code();
    assert_eq!(pair(old).await.status, 403, "a new code replaces the last one");
    for (name, role) in [("", "Main"), ("\u{202e}\n", "Main"), ("Phone", "Admin")] {
        assert_eq!(t.post("/api/pair", "", json!({"code": new, "name": name, "role": role})).await.status, 400);
    }
    for _ in 0..10 {
        assert_eq!(pair("AAAAAAAA".into()).await.status, 403);
    }
    let a = pair(new.clone()).await;
    assert!(a.json()["error"].as_str().unwrap().contains("Too many"), "even the right code waits now");
    LATER.fetch_add(61_000, Ordering::Relaxed);
    assert_eq!(pair(new).await.status, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_device_is_cut_off_at_once() {
    let t = Test::new().await;
    let (cookie, id) = t.paired().await;
    let saved = std::fs::read_to_string(t.folder.path().join("devices.json")).unwrap();
    assert!(!saved.contains(cookie.split_once('.').unwrap().1), "the secret itself is not on disk");
    let mut ws = t.live(&cookie, &format!("https://127.0.0.1:{}", t.https)).await.unwrap();
    assert_eq!(t.post(&format!("/api/takes/{TAKE}"), &cookie, json!({})).await.status, 200);

    // Halfway through a piece.
    let bytes = vec![5u8; 400_000];
    let mut s = t.tls().await;
    s.write_all(format!("PUT /api/takes/{TAKE}/pieces/1 HTTP/1.1\r\nHost: 127.0.0.1:{0}\r\nOrigin: https://127.0.0.1:{0}\r\nCookie: {cookie}\r\nX-Sha256: {1}\r\nContent-Length: 400000\r\nConnection: close\r\n\r\n", t.https, hex(&sha256(&bytes))).as_bytes()).await.unwrap();
    s.write_all(&bytes[..200_000]).await.unwrap();
    s.flush().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    t.link.revoke(&id).unwrap();
    assert_eq!(closed_with(&mut ws).await, 4001);
    let _ = s.write_all(&bytes[200_000..]).await;
    assert_eq!(read(s).await.status, 401);
    assert_eq!(t.ask("GET", "/api/me", &cookie, "", b"").await.status, 401);
    let result = std::fs::read_dir(t.folder.path().join("Results")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_dir(result.join("pieces")).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_stays_paired_after_a_restart_and_only_one_page_is_live() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let origin = format!("https://127.0.0.1:{}", t.https);
    let mut first = t.live(&cookie, &origin).await.unwrap();
    let mut second = t.live(&cookie, &origin).await.unwrap();
    assert_eq!(closed_with(&mut first).await, 4002);
    second.send(Message::text(json!({"type": "ping", "t": 5}).to_string())).await.unwrap();
    let back = loop {
        if let Message::Text(m) = second.next().await.unwrap().unwrap() {
            break m.to_string();
        }
    };
    assert_eq!(serde_json::from_str::<Value>(&back).unwrap(), json!({"type": "pong", "t": 5.0}));

    let (link, folder) = (t.link.clone(), t.folder);
    link.unshare();
    assert_eq!(closed_with(&mut second).await, 1001);
    assert!(TcpStream::connect(("127.0.0.1", t.https)).await.is_err(), "nothing listens after Stop sharing");
    let config = Config { http_port: 0, https_port: 0, loopback: true, ..Config::new(folder.path().into()) };
    let link = Link::open(config).await.unwrap();
    link.share(Ipv4Addr::LOCALHOST).await.unwrap();
    let (http, https) = link.ports().unwrap();
    let t = Test { link, folder, http, https };
    assert_eq!(t.ask("GET", "/api/me", &cookie, "", b"").await.json()["name"], "Test phone");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_and_oversized_live_messages_close_the_link() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let origin = format!("https://127.0.0.1:{}", t.https);
    for bad in ["not json".to_string(), "[]".into(), json!({"type": "record"}).to_string(), json!({"type": "start-all"}).to_string(),
        json!({"type": "stage", "stage": "hacked"}).to_string(), json!({"type": "signal", "data": {"sdp": {"type": "evil", "sdp": ""}, "call": 1}}).to_string()] {
        let mut ws = t.live(&cookie, &origin).await.unwrap();
        ws.send(Message::text(bad.clone())).await.unwrap();
        assert_eq!(closed_with(&mut ws).await, 1008, "{bad}");
    }
    let mut ws = t.live(&cookie, &origin).await.unwrap();
    let _ = ws.send(Message::text("x".repeat(200_000))).await;
    assert_ne!(closed_with(&mut ws).await, 1008);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pieces_survive_breaks_repeats_and_changes() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "a.mp4", MP4);
    let pieces = split(&all, 8);
    let path = format!("/api/takes/{TAKE}");
    let begin = || t.post(&path, &cookie, json!({}));
    assert_eq!(begin().await.status, 200);

    // The line drops in the middle of piece 1.
    let mut s = t.tls().await;
    s.write_all(format!("PUT /api/takes/{TAKE}/pieces/1 HTTP/1.1\r\nHost: 127.0.0.1:{0}\r\nOrigin: https://127.0.0.1:{0}\r\nCookie: {cookie}\r\nX-Sha256: {1}\r\nContent-Length: {2}\r\n\r\n", t.https, hex(&sha256(pieces[0])), pieces[0].len()).as_bytes()).await.unwrap();
    s.write_all(&pieces[0][..1000]).await.unwrap();
    drop(s);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let state = begin().await.json();
    assert_eq!(state["pieces"], json!([]));
    let folder = std::fs::read_dir(t.folder.path().join("Results")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_dir(folder.join("pieces")).unwrap().count(), 0, "no half piece is left");

    // Out of order, twice, damaged on the way, and changed.
    for n in [3, 1, 2, 5, 4, 6, 7] {
        assert_eq!(t.piece(&cookie, TAKE, n, pieces[n as usize - 1]).await.json(), json!({"n": n, "repeated": false}));
    }
    assert_eq!(t.piece(&cookie, TAKE, 2, pieces[1]).await.json(), json!({"n": 2, "repeated": true}));
    assert_eq!(t.piece(&cookie, TAKE, 2, b"something else").await.status, 409);
    let wrong = t.ask("PUT", &format!("/api/takes/{TAKE}/pieces/8"), &cookie, &format!("X-Sha256: {}\r\n", hex(&sha256(b"other"))), pieces[7]).await;
    assert_eq!(wrong.status, 422);

    let list: Vec<_> = pieces.iter().map(|p| hex(&sha256(p))).collect();
    let early = t.post(&format!("/api/takes/{TAKE}/finish"), &cookie, json!({"pieces": list, "phone": {}})).await;
    assert!(early.status == 409 && early.json()["error"].as_str().unwrap().contains("1 of 8"));

    // The same piece twice at the same moment.
    let (a, b) = tokio::join!(t.piece(&cookie, TAKE, 8, pieces[7]), t.piece(&cookie, TAKE, 8, pieces[7]));
    assert_eq!((a.status, b.status), (200, 200));

    // Another paired device cannot see or change it.
    let (other, _) = t.paired().await;
    assert_eq!(t.ask("GET", &format!("/api/takes/{TAKE}"), &other, "", b"").await.status, 404);
    assert_eq!(t.piece(&other, TAKE, 1, pieces[0]).await.status, 404);

    let v = t.finish(&cookie, &pieces, false).await;
    assert_eq!(v["stage"], "done", "{}", v["error"]);
    assert_eq!(std::fs::read(folder.join("recording.mp4")).unwrap(), all, "byte for byte the same");
    assert_eq!(v["report"]["measured_in_file"]["sha256"], hex(&sha256(&all)));
    assert_eq!(t.piece(&cookie, TAKE, 9, b"late").await.status, 409);

    // Measured, never the size that was asked for.
    assert_eq!(row(&v, "Picture size"), "640 × 360");
    assert_eq!(row(&v, "Asked for, not delivered"), "3840 × 2160");
    assert!(row(&v, "Frame rate").starts_with("30.00"), "{}", row(&v, "Frame rate"));
    assert!(row(&v, "Plays from start to end").starts_with("Yes, all 90"));
    assert!(row(&v, "End removed on purpose").starts_with("Plays."), "{}", row(&v, "End removed on purpose"));
    assert!(!row(&v, "Browser, as it describes itself").contains('\u{202e}'));
    let text = std::fs::read_to_string(folder.join("Report.txt")).unwrap();
    assert!(text.contains("Picture size: 640 × 360") && !text.contains("Picture size: 3840"));
    assert!(!folder.join("pieces").exists() && folder.join("report.json").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uneven_frame_times_are_noted_but_are_not_damage() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "v.mp4", UNEVEN);
    let pieces = split(&all, 4);
    t.post(&format!("/api/takes/{TAKE}"), &cookie, json!({})).await;
    for (i, p) in pieces.iter().enumerate() {
        t.piece(&cookie, TAKE, i as u32 + 1, p).await;
    }
    let v = t.finish(&cookie, &pieces, false).await;
    assert!(row(&v, "Frame timing").starts_with("Uneven"), "{}", row(&v, "Frame timing"));
    assert!(row(&v, "Plays from start to end").starts_with("Yes"), "{}", row(&v, "Plays from start to end"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_that_cannot_lose_its_end_is_reported_as_such() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "b.mp4", PLAIN_MP4);
    let pieces = split(&all, 6);
    t.post(&format!("/api/takes/{TAKE}"), &cookie, json!({})).await;
    for (i, p) in pieces.iter().enumerate() {
        t.piece(&cookie, TAKE, i as u32 + 1, p).await;
    }
    let v = t.finish(&cookie, &pieces, false).await;
    assert_eq!(v["stage"], "done", "{}", v["error"]);
    assert!(row(&v, "End removed on purpose").starts_with("Does not play"), "{}", row(&v, "End removed on purpose"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uploads_continue_after_the_pc_restarts_and_a_cut_recording_is_labeled() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    let all = movie(t.folder.path(), "c.webm", &["-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8", "-threads", "2", "-g", "15", "-c:a", "libopus"]);
    let pieces = split(&all, 6);
    t.post(&format!("/api/takes/{TAKE}"), &cookie, json!({})).await;
    for n in 1..=3 {
        t.piece(&cookie, TAKE, n, pieces[n as usize - 1]).await;
    }
    t.link.unshare();
    let folder = t.folder;
    let link = Link::open(Config { http_port: 0, https_port: 0, loopback: true, ..Config::new(folder.path().into()) }).await.unwrap();
    link.share(Ipv4Addr::LOCALHOST).await.unwrap();
    let (http, https) = link.ports().unwrap();
    let t = Test { link, folder, http, https };
    let v = t.ask("GET", &format!("/api/takes/{TAKE}"), &cookie, "", b"").await.json();
    assert_eq!(v["pieces"].as_array().unwrap().len(), 3);
    // The page closed after piece 5, so the end never existed.
    for n in 4..=5 {
        t.piece(&cookie, TAKE, n, pieces[n as usize - 1]).await;
    }
    let v = t.finish(&cookie, &pieces[..5], true).await;
    assert_eq!(v["stage"], "done", "{}", v["error"]);
    assert!(row(&v, "Complete").starts_with("No. The recording stopped before the test ended."), "{}", row(&v, "Complete"));
    assert!(row(&v, "Format").contains("VP8"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_and_malformed_input_is_refused() {
    let t = Test::new().await;
    let (cookie, _) = t.paired().await;
    for id in ["x", "../../../windows", "0123456789ABCDEF0123456789ABCDEF", "..%2f..%2fdevices.json", "0123456789abcdef0123456789abcdeg"] {
        let a = t.post(&format!("/api/takes/{id}"), &cookie, json!({})).await;
        assert!([400, 404].contains(&a.status), "{id}: {}", a.status);
    }
    t.post(&format!("/api/takes/{TAKE}"), &cookie, json!({})).await;
    let hash = hex(&sha256(b"x"));
    for (n, extra, want) in [("0", format!("X-Sha256: {hash}\r\n"), 400), ("2001", format!("X-Sha256: {hash}\r\n"), 400), ("-1", format!("X-Sha256: {hash}\r\n"), 400),
        ("1", String::new(), 400), ("1", "X-Sha256: ../../x\r\n".into(), 400)] {
        assert_eq!(t.ask("PUT", &format!("/api/takes/{TAKE}/pieces/{n}"), &cookie, &extra, b"x").await.status, want, "{n} {extra}");
    }
    // Refused by its stated size, before any of it is read.
    let huge = t.raw(format!("PUT /api/takes/{TAKE}/pieces/1 HTTP/1.1\r\nHost: 127.0.0.1:{0}\r\nOrigin: https://127.0.0.1:{0}\r\nCookie: {cookie}\r\nX-Sha256: {hash}\r\nContent-Length: 99999999999\r\nConnection: close\r\n\r\n", t.https).into_bytes()).await;
    assert_eq!(huge.status, 413);
    let unsized_ = t.raw(format!("PUT /api/takes/{TAKE}/pieces/1 HTTP/1.1\r\nHost: 127.0.0.1:{0}\r\nOrigin: https://127.0.0.1:{0}\r\nCookie: {cookie}\r\nX-Sha256: {hash}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n1\r\nx\r\n0\r\n\r\n", t.https).into_bytes()).await;
    assert_eq!(unsized_.status, 411);
    let big = t.post(&format!("/api/takes/{TAKE}/finish"), &cookie, json!({"pieces": [], "phone": "x".repeat(700_000)})).await;
    assert!(big.status == 413 || big.status == 0, "{}", big.status);
    assert_eq!(t.ask("POST", "/api/pair", "", "Content-Type: application/json\r\n", b"{\"code\":").await.status, 400);
    assert_eq!(t.ask("DELETE", &format!("/api/takes/{TAKE}"), &cookie, "", b"").await.status, 405);

    // Not a video at all: it fails in words, and the program carries on.
    let junk = vec![0x41u8; 5000];
    t.piece(&cookie, TAKE, 1, &junk).await;
    let v = t.finish(&cookie, &[&junk], false).await;
    assert!(v["stage"] == "failed" && v["error"].as_str().unwrap().contains("not a video"));
    assert_eq!(t.ask("GET", "/api/me", &cookie, "", b"").await.status, 200);
}
