//! A phone, a PC page and test films for the tests in this folder. Everything stays on 127.0.0.1.
#![allow(dead_code)]
use camera_link::{hex, server::{Config, Link}, sha256};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpSocket, TcpStream}, time::timeout};
use tokio_rustls::{client::TlsStream, rustls, TlsConnector};
use tokio_tungstenite::{tungstenite::{client::IntoClientRequest, Message}, WebSocketStream};

pub struct Test {
    pub link: Arc<Link>,
    pub folder: tempfile::TempDir,
    pub http: u16,
    pub https: u16,
}

pub struct Answer {
    pub status: u16,
    pub head: String,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
    pub fn cookie(&self) -> String {
        let line = self.head.lines().find(|l| l.to_lowercase().starts_with("set-cookie:")).expect("a cookie");
        assert!(line.contains("HttpOnly") && line.contains("Secure") && line.contains("SameSite=Strict"));
        line.split_once(": ").unwrap().1.split(';').next().unwrap().into()
    }
}

pub async fn read<S: AsyncReadExt + Unpin>(mut s: S) -> Answer {
    let mut all = vec![];
    let began = std::time::Instant::now();
    let end = timeout(Duration::from_secs(40), s.read_to_end(&mut all)).await;
    if all.is_empty() {
        eprintln!("no answer after {:?}: {end:?}", began.elapsed());
    }
    let at = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(all.len());
    let head = String::from_utf8_lossy(&all[..at]).into_owned();
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    Answer { status, head, body: all.get(at + 4..).unwrap_or(&[]).to_vec() }
}

impl Test {
    pub async fn new() -> Self {
        Self::with(camera_link::now).await
    }

    pub async fn with(clock: fn() -> u64) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let config = Config { http_port: 0, https_port: 0, seconds: 3, loopback: true, clock, ..Config::new(folder.path().into()) };
        let link = Link::open(config).await.unwrap();
        assert!(link.ports().is_none(), "nothing listens until the person starts it");
        link.share(Ipv4Addr::LOCALHOST).await.unwrap();
        let (http, https) = link.ports().unwrap();
        Self { link, folder, http, https }
    }

    pub async fn tls(&self) -> TlsStream<TcpStream> {
        self.tls_from(Ipv4Addr::LOCALHOST).await
    }

    /// A caller with another address of this PC. It connects from there and does not listen.
    pub async fn tls_from(&self, from: Ipv4Addr) -> TlsStream<TcpStream> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.link.root().unwrap().into()).unwrap();
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider)).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::from((from, 0))).unwrap();
        let tcp = socket.connect(SocketAddr::from((Ipv4Addr::LOCALHOST, self.https))).await.unwrap();
        TlsConnector::from(Arc::new(config)).connect("127.0.0.1".try_into().unwrap(), tcp).await.unwrap()
    }

    pub async fn raw(&self, request: Vec<u8>) -> Answer {
        let mut s = self.tls().await;
        let _ = s.write_all(&request).await;
        let _ = s.flush().await;
        read(s).await
    }

    pub async fn ask(&self, method: &str, path: &str, cookie: &str, extra: &str, body: &[u8]) -> Answer {
        let origin = if method == "GET" { String::new() } else { format!("Origin: https://127.0.0.1:{}\r\n", self.https) };
        let mut r = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{origin}Cookie: {cookie}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", self.https, body.len()).into_bytes();
        r.extend_from_slice(body);
        self.raw(r).await
    }

    pub async fn post(&self, path: &str, cookie: &str, body: Value) -> Answer {
        self.ask("POST", path, cookie, "Content-Type: application/json\r\n", body.to_string().as_bytes()).await
    }

    pub async fn piece(&self, cookie: &str, take: &str, n: u32, bytes: &[u8]) -> Answer {
        self.ask("PUT", &format!("/api/takes/{take}/pieces/{n}"), cookie, &format!("X-Sha256: {}\r\n", hex(&sha256(bytes))), bytes).await
    }

    pub async fn paired(&self) -> (String, String) {
        let a = self.post("/api/pair", "", json!({"code": self.link.new_code(), "name": "Test phone", "role": "Main"})).await;
        assert_eq!(a.status, 200, "{}", a.json());
        (a.cookie(), a.json()["id"].as_str().unwrap().into())
    }

    pub async fn live(&self, cookie: &str, origin: &str) -> Result<WebSocketStream<TlsStream<TcpStream>>, String> {
        let mut r = format!("wss://127.0.0.1:{}/api/live", self.https).into_client_request().unwrap();
        r.headers_mut().insert("origin", origin.parse().unwrap());
        r.headers_mut().insert("cookie", cookie.parse().unwrap());
        tokio_tungstenite::client_async(r, self.tls().await).await.map(|x| x.0).map_err(|e| e.to_string())
    }
}

pub async fn closed_with(ws: &mut WebSocketStream<TlsStream<TcpStream>>) -> u16 {
    timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(Some(c)))) => return c.code.into(),
                Some(Ok(_)) => {}
                _ => return 0,
            }
        }
    }).await.expect("the link was closed")
}

pub const TAKE: &str = "0123456789abcdef0123456789abcdef";

pub fn movie(folder: &Path, name: &str, format: &[&str]) -> Vec<u8> {
    let path = folder.join(name);
    let ok = Command::new("ffmpeg").args(["-v", "error", "-y", "-threads", "2", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=3", "-f", "lavfi", "-i", "sine=duration=3:sample_rate=48000"])
        .args(format).arg(&path).status().unwrap().success();
    assert!(ok);
    std::fs::read(path).unwrap()
}

/// Uneven frame times, as phones make when light is low.
pub const UNEVEN: &[&str] = &["-vf", "select='mod(n,7)-3',setpts='(N*33+mod(N*N,5)*6)/1000/TB'", "-fps_mode", "passthrough", "-enc_time_base", "1:90000", "-c:v", "libx264", "-preset", "ultrafast", "-threads", "2", "-g", "15", "-bf", "0", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "frag_keyframe+delay_moov+default_base_moof"];
/// Fragments of half a second, like a phone's recorder makes.
pub const MP4: &[&str] = &["-c:v", "libx264", "-preset", "ultrafast", "-threads", "2", "-g", "15", "-bf", "0", "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "frag_keyframe+delay_moov+default_base_moof"];
/// The kind that keeps its index at the very end.
pub const PLAIN_MP4: &[&str] = &["-c:v", "libx264", "-preset", "ultrafast", "-threads", "2", "-pix_fmt", "yuv420p", "-c:a", "aac"];

pub fn split(all: &[u8], n: usize) -> Vec<&[u8]> {
    all.chunks(all.len().div_ceil(n)).collect()
}

pub fn phone() -> Value {
    json!({"browser": "Test\u{202e} browser <b>x</b>", "recording": {"asked": {"width": 3840, "height": 2160, "fps": 30, "bitsPerSecond": 50_000_000, "type": "video/mp4"}},
        "modes": [{"asked": {"width": 3840, "height": 2160, "fps": 30}, "delivered": {"width": 640, "height": 360, "fps": 30}}], "storage": {"works": true, "quota": 1e9}})
}

impl Test {
    pub async fn finish(&self, cookie: &str, pieces: &[&[u8]], interrupted: bool) -> Value {
        self.check(TAKE, cookie, pieces, interrupted, phone()).await
    }

    /// Say that every piece was sent, and wait until the PC has looked at the file.
    pub async fn check(&self, take: &str, cookie: &str, pieces: &[&[u8]], interrupted: bool, phone: Value) -> Value {
        let a = self.post(&format!("/api/takes/{take}/finish"), cookie, json!({"pieces": hashes(pieces), "interrupted": interrupted, "phone": phone})).await;
        assert_eq!(a.status, 200, "{}", a.json());
        for _ in 0..600 {
            let v = self.ask("GET", &format!("/api/takes/{take}"), cookie, "", b"").await.json();
            if v["stage"] != "checking" {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("the check never ended");
    }

    /// Begin a recording and send all of its pieces.
    pub async fn send(&self, take: &str, cookie: &str, pieces: &[&[u8]]) {
        assert_eq!(self.post(&format!("/api/takes/{take}"), cookie, json!({})).await.status, 200);
        for (i, p) in pieces.iter().enumerate() {
            assert_eq!(self.piece(cookie, take, i as u32 + 1, p).await.status, 200);
        }
    }

    /// Something the person does on the PC page.
    pub async fn desk(&self, body: Value) -> Answer {
        let url = self.link.pc_url();
        let (address, key) = url.strip_prefix("http://").unwrap().split_once("/#").unwrap();
        let mut s = TcpStream::connect(address).await.unwrap();
        let body = body.to_string();
        s.write_all(format!("POST /pc/do HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nX-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        read(s).await
    }

    /// The PC page's own live link.
    pub async fn desk_live(&self) -> WebSocketStream<TcpStream> {
        let url = self.link.pc_url();
        let (address, key) = url.strip_prefix("http://").unwrap().split_once("/#").unwrap();
        let mut r = format!("ws://{address}/pc/live").into_client_request().unwrap();
        r.headers_mut().insert("origin", format!("http://{address}").parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::client_async(r, TcpStream::connect(address).await.unwrap()).await.unwrap();
        ws.send(Message::text(json!({"key": key}).to_string())).await.unwrap();
        ws
    }

    pub fn results(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.folder.path().join("Results")).unwrap().map(|e| e.unwrap().path()).collect()
    }
}

/// The next picture of everything that the PC page gets.
pub async fn state(ws: &mut WebSocketStream<TcpStream>) -> Value {
    timeout(Duration::from_secs(20), async {
        loop {
            if let Message::Text(t) = ws.next().await.unwrap().unwrap() {
                let v: Value = serde_json::from_str(&t).unwrap();
                if v["type"] == "state" {
                    return v;
                }
            }
        }
    }).await.expect("news for the PC page")
}

pub fn hashes(pieces: &[&[u8]]) -> Vec<String> {
    pieces.iter().map(|p| hex(&sha256(p))).collect()
}

/// A film made by FFmpeg on this PC. `how` holds its options, split at spaces. There is no shell.
pub fn film(folder: &Path, name: &str, how: &str) -> Vec<u8> {
    let path = folder.join(name);
    let made = Command::new("ffmpeg").current_dir(folder).args(["-v", "error", "-y", "-threads", "2"]).args(how.split(' ')).args(["-threads", "2"]).arg(&path).status().unwrap();
    assert!(made.success(), "{how}");
    std::fs::read(path).unwrap()
}

pub fn row<'a>(v: &'a Value, label: &str) -> &'a str {
    v["report"]["rows"].as_array().unwrap().iter().find(|r| r["label"] == label).unwrap_or_else(|| panic!("no row {label}: {}", v["error"]))["value"].as_str().unwrap()
}

pub fn mark<'a>(v: &'a Value, label: &str) -> &'a str {
    v["report"]["rows"].as_array().unwrap().iter().find(|r| r["label"] == label).unwrap()["mark"].as_str().unwrap()
}
