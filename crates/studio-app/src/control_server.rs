//! Loopback only, random port and per-process capability. Bounded HTTP + SSE pools.
use crate::{Phase6, StudioResult};
use flate2::{write::GzEncoder, Compression};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

const HTTP_WORKERS: usize = 8;
const SSE_WORKERS: usize = 2;
const MAX_HTTP_QUEUE: usize = 64;
const MAX_SSE_QUEUE: usize = 8;
const KEEP_ALIVE_IDLE: Duration = Duration::from_millis(500);

struct BoundedQueue<T> {
    inner: Mutex<(VecDeque<T>, bool)>,
    ready: Condvar,
    cap: usize,
}
impl<T> BoundedQueue<T> {
    fn new(cap: usize) -> Self {
        Self {
            inner: Mutex::new((VecDeque::with_capacity(cap), false)),
            ready: Condvar::new(),
            cap,
        }
    }
    fn push(&self, item: T) -> Result<(), T> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if g.1 || g.0.len() >= self.cap {
            return Err(item);
        }
        g.0.push_back(item);
        drop(g);
        self.ready.notify_one();
        Ok(())
    }
    fn pop(&self) -> Option<T> {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(item) = g.0.pop_front() {
                return Some(item);
            }
            if g.1 {
                return None;
            }
            g = self.ready.wait(g).unwrap_or_else(|p| p.into_inner());
        }
    }
    fn close(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.1 = true;
        drop(g);
        self.ready.notify_all();
    }
}

struct SseJob {
    stream: TcpStream,
    args: Value,
}

struct ServerRuntime {
    listen_addr: SocketAddr,
    http_queue: BoundedQueue<TcpStream>,
    sse_queue: BoundedQueue<SseJob>,
    idle_sockets: [Mutex<Option<TcpStream>>; HTTP_WORKERS],
}
impl ServerRuntime {
    fn new(listen_addr: SocketAddr) -> Self {
        Self {
            listen_addr,
            http_queue: BoundedQueue::new(MAX_HTTP_QUEUE),
            sse_queue: BoundedQueue::new(MAX_SSE_QUEUE),
            idle_sockets: std::array::from_fn(|_| Mutex::new(None)),
        }
    }
    fn wake_shutdown(&self) {
        self.http_queue.close();
        self.sse_queue.close();
        let _ = TcpStream::connect_timeout(&self.listen_addr, Duration::from_millis(50));
        for slot in &self.idle_sockets {
            if let Ok(mut g) = slot.lock() {
                if let Some(sock) = g.take() {
                    let _ = sock.shutdown(Shutdown::Both);
                }
            }
        }
    }
}

pub fn serve(state: Phase6) -> StudioResult<()> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let listen_addr = listener.local_addr().map_err(|e| e.to_string())?;
    let port = listen_addr.port();
    let token = uuid::Uuid::new_v4().to_string();
    crate::security::register_origin(format!("http://127.0.0.1:{port}"));
    let stop = Arc::new(AtomicBool::new(false));
    let receipt =
        json!({"url":format!("http://127.0.0.1:{port}/#token={token}"),"pid":std::process::id()});
    std::fs::create_dir_all(crate::artifact_dir(&state.root)).map_err(|e| e.to_string())?;
    let receipt_path = crate::artifact_dir(&state.root).join("phase6-server.json");
    let pending = receipt_path.with_extension("private");
    std::fs::write(&pending, []).map_err(|e| e.to_string())?;
    crate::security::private_path(&pending, false)?;
    std::fs::write(&pending, receipt.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(pending, receipt_path).map_err(|e| e.to_string())?;

    let runtime = Arc::new(ServerRuntime::new(listen_addr));
    let sse_workers = (0..SSE_WORKERS)
        .map(|idx| {
            let rt = runtime.clone();
            let state = state.clone();
            std::thread::Builder::new()
                .name(format!("control-sse-{idx}"))
                .spawn(move || {
                    while let Some(mut job) = rt.sse_queue.pop() {
                        let _ = run_sse_stream(&mut job.stream, &state, job.args);
                    }
                })
                .map_err(|e| e.to_string())
        })
        .collect::<StudioResult<Vec<_>>>()?;

    let workers = (0..HTTP_WORKERS)
        .map(|idx| {
            let rt = runtime.clone();
            let token = token.clone();
            let state = state.clone();
            let stop = stop.clone();
            std::thread::Builder::new()
                .name(format!("control-http-{idx}"))
                .spawn(move || {
                    while let Some(stream) = rt.http_queue.pop() {
                        let _ = connection_owned(
                            stream,
                            &state,
                            &token,
                            &stop,
                            Some((&rt, idx)),
                        );
                    }
                })
                .map_err(|e| e.to_string())
        })
        .collect::<StudioResult<Vec<_>>>()?;

    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((s, _)) => {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let _ = s.set_nodelay(true);
                if let Err(mut busy) = runtime.http_queue.push(s) {
                    if !stop.load(Ordering::Acquire) {
                        let _ = busy.set_write_timeout(Some(Duration::from_millis(100)));
                        let body = b"Server busy";
                        let mut hdr = [0u8; 512];
                        if let Ok(hdr_len) = {
                            let mut cursor = std::io::Cursor::new(&mut hdr[..]);
                            write!(
                                cursor,
                                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {}\r\nReferrer-Policy: no-referrer\r\n\r\n",
                                body.len(),
                                crate::security::CSP
                            )
                            .map(|()| cursor.position() as usize)
                        } {
                            let _ = write_vectored_all(&mut busy, &[&hdr[..hdr_len], body]);
                        }
                        let _ = busy.shutdown(Shutdown::Write);
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    runtime.wake_shutdown();
    for worker in workers {
        let _ = worker.join();
    }
    for worker in sse_workers {
        let _ = worker.join();
    }
    state.studio.shutdown()?;
    Ok(())
}

fn write_vectored_all(s: &mut TcpStream, slices: &[&[u8]]) -> std::io::Result<()> {
    let mut io = [std::io::IoSlice::new(&[]); 2];
    debug_assert!(slices.len() <= io.len());
    let mut total = 0usize;
    for (dst, src) in io.iter_mut().zip(slices.iter()) {
        *dst = std::io::IoSlice::new(src);
        total += src.len();
    }
    let n = s.write_vectored(&io[..slices.len()])?;
    if n == total {
        return Ok(());
    }
    if n == 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WriteZero,
            "write zero",
        ));
    }
    let mut skip = n;
    for part in slices {
        if skip >= part.len() {
            skip -= part.len();
        } else {
            s.write_all(&part[skip..])?;
            skip = 0;
        }
    }
    Ok(())
}

fn write_http_payload(s: &mut TcpStream, response: &mut Vec<u8>, body: &[u8]) -> std::io::Result<()> {
    if response.len() + body.len() <= 32768 {
        response.extend_from_slice(body);
        s.write_all(response)
    } else {
        write_vectored_all(s, &[response, body])
    }
}

fn drain_error_socket(s: &mut TcpStream) {
    // Send a FIN before boundedly draining rejected body bytes. On Winsock,
    // closing with unread request data can reset away the 401/413 response.
    let _ = s.shutdown(Shutdown::Write);
    let _ = s.set_read_timeout(Some(Duration::from_millis(20)));
    let deadline = Instant::now() + Duration::from_millis(100);
    let mut drained = 0;
    let mut buffer = [0u8; 4096];
    while drained < 131072 && Instant::now() < deadline {
        match s.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
}

pub(crate) fn response(
    s: &mut TcpStream,
    status: &str,
    mime: &str,
    body: &[u8],
) -> std::io::Result<()> {
    response_conn(s, status, mime, body, false, &mut Vec::with_capacity(768))
}

fn response_conn(
    s: &mut TcpStream,
    status: &str,
    mime: &str,
    body: &[u8],
    keep_alive: bool,
    resp_buf: &mut Vec<u8>,
) -> std::io::Result<()> {
    let is_error = status.starts_with(['4', '5']);
    let conn = if !is_error && keep_alive {
        "keep-alive"
    } else {
        "close"
    };
    resp_buf.clear();
    write!(
        resp_buf,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: {conn}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {}\r\nReferrer-Policy: no-referrer\r\n\r\n",
        body.len(),
        crate::security::CSP
    )?;
    write_http_payload(s, resp_buf, body)?;
    if is_error {
        drain_error_socket(s);
    }
    Ok(())
}

struct StaticAsset {
    mime: &'static str,
    raw: &'static [u8],
    compressible: bool,
    etag_raw: OnceLock<String>,
    etag_gz: OnceLock<String>,
    gzip: OnceLock<Vec<u8>>,
}
impl StaticAsset {
    fn new(mime: &'static str, raw: &'static [u8]) -> Self {
        Self {
            mime,
            raw,
            compressible: !mime.starts_with("font/") && raw.len() >= 512,
            etag_raw: OnceLock::new(),
            etag_gz: OnceLock::new(),
            gzip: OnceLock::new(),
        }
    }

    fn base_hash(&self) -> String {
        let digest = Sha256::digest(self.raw);
        let mut hex = String::with_capacity(16);
        for b in &digest[..8] {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        hex
    }
    fn etag(&self, gzipped: bool) -> &str {
        if gzipped {
            self.etag_gz
                .get_or_init(|| format!("\"{}-gz\"", self.base_hash()))
        } else {
            self.etag_raw
                .get_or_init(|| format!("\"{}\"", self.base_hash()))
        }
    }
    fn compressed(&self) -> &[u8] {
        self.gzip.get_or_init(|| {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
            if encoder.write_all(self.raw).is_ok() {
                encoder.finish().unwrap_or_default()
            } else {
                Vec::new()
            }
        })
    }
}

macro_rules! static_assets {
    ($( $( $route:literal )|+ => ($file:literal, $mime:literal) ),* $(,)?) => {
        fn lookup_asset(path: &str) -> Option<&'static StaticAsset> {
            match path {
                $(
                    $( $route )|+ => {
                        static ASSET: OnceLock<StaticAsset> = OnceLock::new();
                        Some(ASSET.get_or_init(|| StaticAsset::new(
                            $mime, include_bytes!(concat!("../../../studio-ui/", $file))
                        )))
                    }
                )*
                _ => None,
            }
        }
    };
}

// The portable gateway serves the same embedded UI as the native window.
static_assets! {
    "/" | "/prototype.html" => ("prototype.html", "text/html; charset=utf-8"),
    "/open-at.js" => ("open-at.js", "text/javascript; charset=utf-8"),
    "/model-picker.js" => ("model-picker.js", "text/javascript; charset=utf-8"),
    "/settings-page.js" => ("settings-page.js", "text/javascript; charset=utf-8"),
    "/commands.js" => ("commands.js", "text/javascript; charset=utf-8"),
    "/timeline.js" => ("timeline.js", "text/javascript; charset=utf-8"),
    "/control-room.js" => ("control-room.js", "text/javascript; charset=utf-8"),
    "/panels.js" => ("panels.js", "text/javascript; charset=utf-8"),
    "/column.js" => ("column.js", "text/javascript; charset=utf-8"),
    "/devices.js" => ("devices.js", "text/javascript; charset=utf-8"),
    "/color.js" => ("color.js", "text/javascript; charset=utf-8"),
    "/live.js" => ("live.js", "text/javascript; charset=utf-8"),
    "/plugins.js" => ("plugins.js", "text/javascript; charset=utf-8"),
    "/workspace.js" => ("workspace.js", "text/javascript; charset=utf-8"),
    "/safety.js" => ("safety.js", "text/javascript; charset=utf-8"),
    "/placement.js" => ("placement.js", "text/javascript; charset=utf-8"),
    "/placement-keys.js" => ("placement-keys.js", "text/javascript; charset=utf-8"),
    "/scanning.js" => ("scanning.js", "text/javascript; charset=utf-8"),
    "/scan-volume.js" => ("scan-volume.js", "text/javascript; charset=utf-8"),
    "/stage3d.js" => ("stage3d.js", "text/javascript; charset=utf-8"),
    "/set-editor.js" => ("set-editor.js", "text/javascript; charset=utf-8"),
    "/set-builder.js" => ("set-builder.js", "text/javascript; charset=utf-8"),
    "/three.min.js" => ("three.min.js", "text/javascript; charset=utf-8"),
    "/quick-take.js" => ("quick-take.js", "text/javascript; charset=utf-8"),
    "/lighting.js" => ("lighting.js", "text/javascript; charset=utf-8"),
    "/animation-workspace.js" => ("animation-workspace.js", "text/javascript; charset=utf-8"),
    "/rig-setup.js" => ("rig-setup.js", "text/javascript; charset=utf-8"),
    "/movie-model.js" => ("movie-model.js", "text/javascript; charset=utf-8"),
    "/movie.js" => ("movie.js", "text/javascript; charset=utf-8"),
    "/tool-jobs.js" => ("tool-jobs.js", "text/javascript; charset=utf-8"),
    "/captions.js" => ("captions.js", "text/javascript; charset=utf-8"),
    "/layer-motion.js" => ("layer-motion.js", "text/javascript; charset=utf-8"),
    "/choreography.js" => ("choreography.js", "text/javascript; charset=utf-8"),
    "/motion-sequence.js" => ("motion-sequence.js", "text/javascript; charset=utf-8"),
    "/editable-session.js" => ("editable-session.js", "text/javascript; charset=utf-8"),
    "/editable-view.js" => ("editable-view.js", "text/javascript; charset=utf-8"),
    "/editable-surface.js" => ("editable-surface.js", "text/javascript; charset=utf-8"),
    "/editable-set.js" => ("editable-set.js", "text/javascript; charset=utf-8"),
    "/shot-desk.js" => ("shot-desk.js", "text/javascript; charset=utf-8"),
    "/studio-mcp.js" => ("studio-mcp.js", "text/javascript; charset=utf-8"),
    "/isolated.js" => ("isolated.js", "text/javascript; charset=utf-8"),
    "/feature-list.js" => ("feature-list.js", "text/javascript; charset=utf-8"),
    "/board.js" => ("board.js", "text/javascript; charset=utf-8"),
    "/insert.js" => ("insert.js", "text/javascript; charset=utf-8"),
    "/outline.js" => ("outline.js", "text/javascript; charset=utf-8"),
    "/chat-overlay.js" => ("chat-overlay.js", "text/javascript; charset=utf-8"),
    "/studio-actions.js" => ("studio-actions.js", "text/javascript; charset=utf-8"),
    "/copilot.js" => ("copilot.js", "text/javascript; charset=utf-8"),
    "/assistant.js" => ("assistant.js", "text/javascript; charset=utf-8"),
    "/channels.js" => ("channels.js", "text/javascript; charset=utf-8"),
    "/stream-setup.js" => ("stream-setup.js", "text/javascript; charset=utf-8"),
    "/streamer.js" => ("streamer.js", "text/javascript; charset=utf-8"),
    "/app-audio.js" => ("app-audio.js", "text/javascript; charset=utf-8"),
    "/crew.js" => ("crew.js", "text/javascript; charset=utf-8"),
    "/director.js" => ("director.js", "text/javascript; charset=utf-8"),
    "/projects.js" => ("projects.js", "text/javascript; charset=utf-8"),
    "/overlays.js" => ("overlays.js", "text/javascript; charset=utf-8"),
    "/graphic-style.js" => ("graphic-style.js", "text/javascript; charset=utf-8"),
    "/designer.js" => ("designer.js", "text/javascript; charset=utf-8"),
    "/model-desk.js" => ("model-desk.js", "text/javascript; charset=utf-8"),
    "/sidebar.js" => ("sidebar.js", "text/javascript; charset=utf-8"),
    "/header.js" => ("header.js", "text/javascript; charset=utf-8"),
    "/tabs.js" => ("tabs.js", "text/javascript; charset=utf-8"),
    "/graphics.js" => ("graphics.js", "text/javascript; charset=utf-8"),
    "/studio.js" => ("studio.js", "text/javascript; charset=utf-8"),
    "/control-room.css" => ("control-room.css", "text/css; charset=utf-8"),
    "/safety.css" => ("safety.css", "text/css; charset=utf-8"),
    "/placement.css" => ("placement.css", "text/css; charset=utf-8"),
    "/scanning.css" => ("scanning.css", "text/css; charset=utf-8"),
    "/set-editor.css" => ("set-editor.css", "text/css; charset=utf-8"),
    "/lighting.css" => ("lighting.css", "text/css; charset=utf-8"),
    "/animation-workspace.css" => ("animation-workspace.css", "text/css; charset=utf-8"),
    "/rig-setup.css" => ("rig-setup.css", "text/css; charset=utf-8"),
    "/movie.css" => ("movie.css", "text/css; charset=utf-8"),
    "/tool-jobs.css" => ("tool-jobs.css", "text/css; charset=utf-8"),
    "/captions.css" => ("captions.css", "text/css; charset=utf-8"),
    "/layer-motion.css" => ("layer-motion.css", "text/css; charset=utf-8"),
    "/motion-sequence.css" => ("motion-sequence.css", "text/css; charset=utf-8"),
    "/shot-desk.css" => ("shot-desk.css", "text/css; charset=utf-8"),
    "/editable-set.css" => ("editable-set.css", "text/css; charset=utf-8"),
    "/studio-mcp.css" => ("studio-mcp.css", "text/css; charset=utf-8"),
    "/isolated.css" => ("isolated.css", "text/css; charset=utf-8"),
    "/feature-list.css" => ("feature-list.css", "text/css; charset=utf-8"),
    "/board.css" => ("board.css", "text/css; charset=utf-8"),
    "/insert.css" => ("insert.css", "text/css; charset=utf-8"),
    "/outline.css" => ("outline.css", "text/css; charset=utf-8"),
    "/assistant.css" => ("assistant.css", "text/css; charset=utf-8"),
    "/channels.css" => ("channels.css", "text/css; charset=utf-8"),
    "/streamer.css" => ("streamer.css", "text/css; charset=utf-8"),
    "/app-audio.css" => ("app-audio.css", "text/css; charset=utf-8"),
    "/crew.css" => ("crew.css", "text/css; charset=utf-8"),
    "/director.css" => ("director.css", "text/css; charset=utf-8"),
    "/projects.css" => ("projects.css", "text/css; charset=utf-8"),
    "/designer.css" => ("designer.css", "text/css; charset=utf-8"),
    "/sidebar.css" => ("sidebar.css", "text/css; charset=utf-8"),
    "/model-picker.css" => ("model-picker.css", "text/css; charset=utf-8"),
    "/tokens.css" => ("tokens.css", "text/css; charset=utf-8"),
    "/settings-page.css" => ("settings-page.css", "text/css; charset=utf-8"),
    "/workflow.css" => ("workflow.css", "text/css; charset=utf-8"),
    "/studio.css" => ("studio.css", "text/css; charset=utf-8"),
    "/logo-mark.svg" => ("logo-mark.svg", "image/svg+xml"),
    "/Inter.woff2" => ("Inter.woff2", "font/woff2"),
    "/GeistMono.woff2" => ("GeistMono.woff2", "font/woff2"),
}

fn header_values<'a>(headers: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    headers
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .filter(move |(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}

fn client_wants_keep_alive(headers: &str, request_line: &str) -> bool {
    let http10 = request_line.ends_with("HTTP/1.0");
    let mut saw_keep_alive = false;
    for val in header_values(headers, "connection") {
        for token in val.split(',') {
            let t = token.trim();
            if t.eq_ignore_ascii_case("close") {
                return false;
            }
            if t.eq_ignore_ascii_case("keep-alive") {
                saw_keep_alive = true;
            }
        }
    }
    if http10 {
        saw_keep_alive
    } else {
        true
    }
}

fn accepts_gzip(headers: &str) -> bool {
    for val in header_values(headers, "accept-encoding") {
        for item in val.split(',') {
            let mut parts = item.split(';');
            let encoding = parts.next().unwrap_or("").trim();
            if encoding.eq_ignore_ascii_case("gzip") {
                let disabled = parts.any(|param| {
                    param
                        .trim()
                        .strip_prefix("q=")
                        .or_else(|| param.trim().strip_prefix("Q="))
                        .and_then(|q| q.trim().parse::<f32>().ok())
                        .is_some_and(|q| q <= 0.0)
                });
                if !disabled {
                    return true;
                }
            }
        }
    }
    false
}

fn if_none_match(headers: &str, etag: &str) -> bool {
    let target = etag.strip_prefix("W/").unwrap_or(etag);
    for val in header_values(headers, "if-none-match") {
        for item in val.split(',') {
            let candidate = item.trim();
            if candidate == "*" {
                return true;
            }
            if candidate.strip_prefix("W/").unwrap_or(candidate) == target {
                return true;
            }
        }
    }
    false
}

fn serve_static(
    s: &mut TcpStream,
    asset: &'static StaticAsset,
    headers: &str,
    keep_alive: bool,
    head_only: bool,
    resp_buf: &mut Vec<u8>,
) -> std::io::Result<()> {
    let want_gzip = asset.compressible && accepts_gzip(headers);
    let gz = if want_gzip {
        let compressed = asset.compressed();
        (!compressed.is_empty() && compressed.len() < asset.raw.len()).then_some(compressed)
    } else {
        None
    };
    let etag = asset.etag(gz.is_some());
    let conn = if keep_alive { "keep-alive" } else { "close" };
    let encoding_line = if gz.is_some() {
        "Content-Encoding: gzip\r\n"
    } else {
        ""
    };
    let cache = if asset.mime.starts_with("text/html") {
        "no-cache"
    } else {
        "private, max-age=3600"
    };
    let body = gz.unwrap_or(asset.raw);
    let unchanged = if_none_match(headers, etag);
    resp_buf.clear();
    if unchanged {
        resp_buf.extend_from_slice(b"HTTP/1.1 304 Not Modified\r\n");
    } else {
        write!(resp_buf, "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\n", asset.mime, body.len())?;
    }
    write!(
        resp_buf,
        "ETag: {etag}\r\nVary: Accept-Encoding\r\n{encoding_line}Connection: {conn}\r\nCache-Control: {cache}\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {}\r\nReferrer-Policy: no-referrer\r\n\r\n",
        crate::security::CSP
    )?;
    if head_only || unchanged {
        s.write_all(resp_buf)
    } else {
        write_http_payload(s, resp_buf, body)
    }
}

fn write_sse_headers(s: &mut TcpStream) -> StudioResult<()> {
    s.set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    let mut hdr = [0u8; 640];
    let hdr_len = {
        let mut cursor = std::io::Cursor::new(&mut hdr[..]);
        write!(
            cursor,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {}\r\n\r\n",
            crate::security::CSP
        )
        .map_err(|e| e.to_string())?;
        cursor.position() as usize
    };
    s.write_all(&hdr[..hdr_len]).map_err(|e| e.to_string())
}

fn run_sse_stream(s: &mut TcpStream, state: &Phase6, args: Value) -> StudioResult<()> {
    let socket = Arc::new(Mutex::new(s.try_clone().map_err(|e| e.to_string())?));
    let cancel_state = state.clone();
    let progress: crate::ai_chat::Progress = Arc::new(move |event| {
        let terminal = matches!(event["type"].as_str(), Some("complete" | "error"));
        if let Ok(mut socket) = socket.lock() {
            let mut frame = Vec::with_capacity(256);
            let _ = write!(frame, "data: {}\n\n", obs_bridge::redact(event));
            if socket.write_all(&frame).is_err() && !terminal {
                cancel_state.cancel_ai();
            }
        }
    });
    let result = state.chat_stream(args, progress.clone());
    progress(match result {
        Ok(v) => json!({"type":"complete","result":v}),
        Err(e) => e.event(),
    });
    Ok(())
}

#[cfg(test)]
fn connection(
    s: &mut TcpStream,
    state: &Phase6,
    token: &str,
    stop: &AtomicBool,
) -> StudioResult<()> {
    connection_loop(s, None, state, token, stop, None)
}

fn connection_owned(
    mut s: TcpStream,
    state: &Phase6,
    token: &str,
    stop: &AtomicBool,
    pool_ctx: Option<(&Arc<ServerRuntime>, usize)>,
) -> StudioResult<()> {
    let mut slot = Some(s);
    // Borrow through Option so SSE handoff can move the owned TcpStream cleanly.
    let mut taken_sse: Option<SseJob> = None;
    let res = {
        let stream_ref = slot.as_mut().unwrap();
        connection_loop(
            stream_ref,
            Some(&mut taken_sse),
            state,
            token,
            stop,
            pool_ctx,
        )
    };
    if let (Some(mut job_stub), Some((rt, _))) = (taken_sse, pool_ctx) {
        s = slot.take().unwrap();
        job_stub.stream = s;
        if let Err(mut rejected) = rt.sse_queue.push(job_stub) {
            let _ = run_sse_stream(&mut rejected.stream, state, rejected.args);
        }
    }
    res
}

struct IdleGuard<'a> {
    rt: Option<&'a ServerRuntime>,
    idx: usize,
}
impl Drop for IdleGuard<'_> {
    fn drop(&mut self) {
        if let Some(rt) = self.rt {
            if let Ok(mut g) = rt.idle_sockets[self.idx].lock() {
                g.take();
            }
        }
    }
}

fn connection_loop(
    s: &mut TcpStream,
    mut sse_handoff: Option<&mut Option<SseJob>>,
    state: &Phase6,
    token: &str,
    stop: &AtomicBool,
    pool_ctx: Option<(&Arc<ServerRuntime>, usize)>,
) -> StudioResult<()> {
    // Winsock accepts inherit the listener's nonblocking flag. Deadlines
    // require blocking clients, including when headers and bodies arrive apart.
    s.set_nonblocking(false).map_err(|e| e.to_string())?;
    let _ = s.set_nodelay(true);
    s.set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|e| e.to_string())?;
    let port = s.local_addr().map_err(|e| e.to_string())?.port();

    let mut bytes = Vec::with_capacity(4096);
    let mut b = [0u8; 2048];
    let mut resp_buf = Vec::with_capacity(8192);
    let mut json_buf = Vec::new();
    let mut requests_handled = 0usize;

    loop {
        if requests_handled > 0 && bytes.is_empty() {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let _ = s.set_read_timeout(Some(KEEP_ALIVE_IDLE));
            let _idle = if let Some((rt, idx)) = pool_ctx {
                if let (Ok(cloned), Ok(mut g)) = (s.try_clone(), rt.idle_sockets[idx].lock()) {
                    *g = Some(cloned);
                }
                if stop.load(Ordering::Acquire) {
                    if let Ok(mut g) = rt.idle_sockets[idx].lock() {
                        g.take();
                    }
                    return Ok(());
                }
                IdleGuard {
                    rt: Some(rt.as_ref()),
                    idx,
                }
            } else {
                IdleGuard { rt: None, idx: 0 }
            };
            match s.read(&mut b) {
                Ok(0) => return Ok(()),
                Ok(n) => bytes.extend_from_slice(&b[..n]),
                Err(_) => return Ok(()),
            }
        }

        s.set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        let header_end = loop {
            if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            if start.elapsed() > Duration::from_secs(3) || bytes.len() > 8192 {
                return response(
                    s,
                    "431 Request Header Fields Too Large",
                    "text/plain",
                    b"Invalid headers",
                )
                .map_err(|e| e.to_string());
            }
            match s.read(&mut b) {
                Ok(0) if bytes.is_empty() => return Ok(()),
                Ok(0) => return Err("Incomplete headers".into()),
                Ok(n) => bytes.extend_from_slice(&b[..n]),
                Err(e) if bytes.is_empty() && requests_handled > 0 => {
                    let _ = e;
                    return Ok(());
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        if header_end > 8192 {
            return response(
                s,
                "431 Request Header Fields Too Large",
                "text/plain",
                b"Headers too large",
            )
            .map_err(|e| e.to_string());
        }

        let lossy;
        let header = match std::str::from_utf8(&bytes[..header_end]) {
            Ok(valid) => valid,
            Err(_) => {
                lossy = String::from_utf8_lossy(&bytes[..header_end]);
                &lossy
            }
        };
        let first = header.lines().next().unwrap_or("");
        let path = first
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .split('?')
            .next()
            .unwrap_or("/");

        if let Err(status) = crate::security::validate_headers(header, port, false) {
            return response(
                s,
                if status == 400 {
                    "400 Bad Request"
                } else if status == 413 {
                    "413 Payload Too Large"
                } else {
                    "403 Forbidden"
                },
                "text/plain",
                b"Invalid request origin or host",
            )
            .map_err(|e| e.to_string());
        }

        let mut keep_alive =
            client_wants_keep_alive(header, first) && !stop.load(Ordering::Acquire);

        let stream_chat = path == "/api/chat/stream";
        if path == "/api" || stream_chat {
            let authorized = crate::security::header(header, "x-studio-token")
                .ok()
                .flatten()
                .is_some_and(|v| crate::security::token_equal(v, token));
            if !authorized {
                return response(
                    s,
                    "401 Unauthorized",
                    "application/json",
                    br#"{"error":"Capability required"}"#,
                )
                .map_err(|e| e.to_string());
            }
            if !first.starts_with("POST ") {
                return response(s, "405 Method Not Allowed", "text/plain", b"POST required")
                    .map_err(|e| e.to_string());
            }
            let length = match crate::security::header(header, "content-length")
                .ok()
                .flatten()
                .and_then(|v| v.parse::<usize>().ok())
            {
                Some(n) => n,
                None => {
                    return response(
                        s,
                        "400 Bad Request",
                        "text/plain",
                        b"Content-Length required",
                    )
                    .map_err(|e| e.to_string())
                }
            };
            if length > 65536 {
                return response(s, "413 Payload Too Large", "text/plain", b"Body too large")
                    .map_err(|e| e.to_string());
            }
            let frame_end = header_end + length;
            while bytes.len() < frame_end {
                if start.elapsed() > Duration::from_secs(4) {
                    return Err("Slow request body".into());
                }
                let n = s.read(&mut b).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("Incomplete body".into());
                }
                bytes.extend_from_slice(&b[..n]);
            }
            let mut req: Value = match serde_json::from_slice(&bytes[header_end..frame_end]) {
                Ok(v) => v,
                Err(_) => {
                    return response(s, "400 Bad Request", "text/plain", b"Invalid JSON")
                        .map_err(|e| e.to_string())
                }
            };
            bytes.drain(..frame_end);
            let op = req
                .get("op")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let args = req
                .as_object_mut()
                .and_then(|m| m.remove("args"))
                .unwrap_or_else(|| json!({}));
            if crate::security::validate_paths(&args, &state.root).is_err() {
                return response(
                    s,
                    "400 Bad Request",
                    "application/json",
                    br#"{"error":"Invalid local media path"}"#,
                )
                .map_err(|e| e.to_string());
            }
            if stream_chat {
                write_sse_headers(s)?;
                if let Some(slot) = sse_handoff.as_mut() {
                    if let Ok(placeholder) = s.try_clone() {
                        **slot = Some(SseJob {
                            stream: placeholder,
                            args,
                        });
                        return Ok(());
                    }
                }
                return run_sse_stream(s, state, args);
            }
            let result = if op == "shutdown" {
                keep_alive = false;
                state.shutdown_ai();
                stop.store(true, Ordering::SeqCst);
                if let Some((rt, _)) = pool_ctx {
                    rt.wake_shutdown();
                }
                Ok(json!({"shutdown":true}))
            } else {
                state.request_validated(&op, args)
            };
            let (status, body) = match result {
                Ok(v) => {
                    let mut body = json!({"ok":true});
                    body["result"] = obs_bridge::redact(v);
                    ("200 OK", body)
                }
                Err(e) => {
                    let bad_path = e.starts_with("Invalid path");
                    if bad_path {
                        keep_alive = false;
                    }
                    (
                        if bad_path {
                            "400 Bad Request"
                        } else {
                            "200 OK"
                        },
                        json!({"ok":false,"error":e}),
                    )
                }
            };
            json_buf.clear();
            serde_json::to_writer(&mut json_buf, &body).map_err(|e| e.to_string())?;
            response_conn(s, status, "application/json", &json_buf, keep_alive, &mut resp_buf)
                .map_err(|e| e.to_string())?;
        } else {
            let method = first.split_whitespace().next().unwrap_or("");
            if method != "GET" && method != "HEAD" {
                return response(
                    s,
                    "405 Method Not Allowed",
                    "text/plain",
                    b"GET or HEAD required",
                )
                .map_err(|e| e.to_string());
            }
            let body_len = crate::security::header(header, "content-length")
                .ok()
                .flatten()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            if body_len > 0 {
                keep_alive = false;
            }
            let Some(asset) = lookup_asset(path) else {
                return response(s, "404 Not Found", "text/plain", b"Not found")
                    .map_err(|e| e.to_string());
            };
            serve_static(s, asset, header, keep_alive, method == "HEAD", &mut resp_buf)
                .map_err(|e| e.to_string())?;
            bytes.drain(..header_end);
        }

        requests_handled += 1;
        if !keep_alive || stop.load(Ordering::Acquire) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract_local_html_assets(html: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (tag, attr) in [("<script", "src=\""), ("<link", "href=\""), ("<img", "src=\"")] {
            let mut rest = html;
            while let Some(pos) = rest.find(tag) {
                rest = &rest[pos + tag.len()..];
                let Some(end) = rest.find('>') else { break };
                let elem = &rest[..end];
                if let Some(a) = elem.find(attr) {
                    let after = &elem[a + attr.len()..];
                    if let Some(q) = after.find('"') {
                        let url = &after[..q];
                        if !url.is_empty()
                            && !url.starts_with("http://")
                            && !url.starts_with("https://")
                            && !url.starts_with("data:")
                            && !url.starts_with("blob:")
                            && !url.starts_with('#')
                        {
                            let route = if url.starts_with('/') {
                                url.to_owned()
                            } else {
                                format!("/{url}")
                            };
                            if !out.contains(&route) {
                                out.push(route);
                            }
                        }
                    }
                }
                rest = &rest[end + 1..];
            }
        }
        out
    }

    fn read_one_http_response(reader: &mut TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            let n = reader.read(&mut chunk).unwrap();
            assert!(n > 0, "unexpected EOF reading response headers");
            buf.extend_from_slice(&chunk[..n]);
        };
        let header = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let len = crate::security::header(&header, "content-length")
            .unwrap()
            .unwrap_or("0")
            .parse::<usize>()
            .unwrap();
        while buf.len() < header_end + len {
            let n = reader.read(&mut chunk).unwrap();
            assert!(n > 0, "unexpected EOF reading response body");
            buf.extend_from_slice(&chunk[..n]);
        }
        assert_eq!(buf.len(), header_end + len);
        (header, buf[header_end..].to_vec())
    }

    #[test]
    fn security_statuses_and_csp_are_enforced_over_real_sockets() {
        let root = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let state = Phase6::new(studio.clone(), root.path().into());
        for (extra, length, status) in [
            ("", 2, "401 Unauthorized"),
            ("X-Studio-Token: wrong\r\n", 2, "401 Unauthorized"),
            (
                "X-Studio-Token: fixture\r\nOrigin: https://evil.test\r\n",
                2,
                "403 Forbidden",
            ),
            (
                "X-Studio-Token: fixture\r\n",
                65537,
                "413 Payload Too Large",
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let state = state.clone();
            let server = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                connection(&mut s, &state, "fixture", &AtomicBool::new(false)).unwrap();
            });
            let mut client = TcpStream::connect(addr).unwrap();
            write!(client,"POST /api HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{extra}Content-Length: {length}\r\n\r\n",addr.port()).unwrap();
            let mut output = String::new();
            client.read_to_string(&mut output).unwrap();
            server.join().unwrap();
            assert!(
                output.starts_with(&format!("HTTP/1.1 {status}")),
                "{output}"
            );
            assert!(output.contains("Content-Security-Policy: default-src 'none'"));
            assert!(output.contains("Connection: close"));
            assert!(output.contains("Cache-Control: no-store"));
        }
        studio.shutdown().unwrap();
    }

    #[test]
    fn a_chat_problem_reaches_the_page_with_its_code() {
        let root = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let state = Phase6::new(studio.clone(), root.path().into());
        let last = |body: serde_json::Value| -> serde_json::Value {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let state = state.clone();
            let server = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                connection(&mut s, &state, "fixture", &AtomicBool::new(false)).unwrap();
            });
            let mut client = TcpStream::connect(addr).unwrap();
            let body = body.to_string();
            write!(client,"POST /api/chat/stream HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Studio-Token: fixture\r\nContent-Length: {}\r\n\r\n{body}",addr.port(),body.len()).unwrap();
            let mut output = String::new();
            client.read_to_string(&mut output).unwrap();
            server.join().unwrap();
            assert!(output.contains("Cache-Control: no-store"));
            let line = output.lines().rfind(|l| l.starts_with("data: ")).unwrap();
            serde_json::from_str(&line[6..]).unwrap()
        };
        let ask = |rows: usize| {
            json!({"op":"chat","args":{"prompt":"please help","acknowledged":true,
                "context":{"protocol":"studio-actions/v1","previous_exchanges":vec![0; rows]}}})
        };
        assert_eq!(
            last(ask(0)),
            json!({"type":"error","code":"signed_out","error":"Sign in to ChatGPT first"})
        );
        assert_eq!(last(ask(13))["code"], "too_long");
        let empty = last(json!({"op":"chat","args":{"prompt":" "}}));
        assert_eq!(empty["error"], "Enter a prompt under 16000 characters");
        studio.shutdown().unwrap();
    }

    // Isolate server cost from browser startup, script execution and rendering.
    #[test]
    #[ignore]
    fn bench_warm_static_revalidation() {
        let mut routes = extract_local_html_assets(include_str!("../../../studio-ui/prototype.html"));
        routes.insert(0, "/".into());
        let root = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let state = Phase6::new(studio.clone(), root.path().into());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            connection(&mut stream, &state, "fixture", &AtomicBool::new(false)).unwrap();
        });
        let mut client = TcpStream::connect(address).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut requests = Vec::new();
        for route in &routes {
            let request = format!("GET {route} HTTP/1.1\r\nHost: {address}\r\nAccept-Encoding: gzip\r\n");
            write!(client, "{request}\r\n").unwrap();
            let (headers, _) = read_one_http_response(&mut client);
            let tag = crate::security::header(&headers, "etag").unwrap().unwrap();
            requests.push(format!("{request}If-None-Match: {tag}\r\n\r\n"));
        }
        let start = Instant::now();
        for request in requests {
            client.write_all(request.as_bytes()).unwrap();
            let (headers, body) = read_one_http_response(&mut client);
            assert!(headers.starts_with("HTTP/1.1 304 ") && body.is_empty());
        }
        println!("Warm loopback revalidation of {} assets: {:.2} ms", routes.len(), start.elapsed().as_secs_f64() * 1000.);
        drop(client);
        server.join().unwrap();
        studio.shutdown().unwrap();
    }

    #[test]
    fn every_local_script_and_link_in_prototype_html_is_served_200_ok() {
        let html = include_str!("../../../studio-ui/prototype.html");
        let routes = extract_local_html_assets(html);
        for required in [
            "/column.js",
            "/model-desk.js",
            "/model-picker.css",
            "/model-picker.js",
            "/open-at.js",
            "/settings-page.css",
            "/settings-page.js",
            "/tabs.js",
        ] {
            assert!(
                routes.iter().any(|r| r == required),
                "Expected {required} to be referenced in prototype.html"
            );
        }
        assert!(
            routes.len() >= 95,
            "Unexpectedly few extracted assets: {}",
            routes.len()
        );

        let root = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let state = Phase6::new(studio.clone(), root.path().into());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server_state = state.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            connection(&mut stream, &server_state, "fixture", &AtomicBool::new(false)).unwrap();
        });

        // Exercise HTTP/1.1 Keep-Alive across every single local HTML asset, plus ETag/304 and gzip.
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for route in ["/", "/prototype.html", "/Inter.woff2", "/GeistMono.woff2"] {
            write!(client, "GET {route} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: gzip\r\n\r\n", address.port()).unwrap();
            let (hdr, body) = read_one_http_response(&mut client);
            assert!(hdr.contains("Vary: Accept-Encoding\r\n"));
            if route.ends_with(".woff2") {
                let asset = lookup_asset(route).unwrap();
                assert!(asset.gzip.get().is_none());
                assert!(!hdr.contains("Content-Encoding:"));
                assert!(hdr.contains("Cache-Control: private, max-age=3600\r\n"));
                assert_eq!(body, asset.raw);
            } else {
                assert!(hdr.contains("Cache-Control: no-cache\r\n"));
            }
        }
        for route in &routes {
            write!(
                client,
                "GET {route} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
                address.port()
            )
            .unwrap();
            let (hdr, body) = read_one_http_response(&mut client);
            assert!(
                hdr.starts_with("HTTP/1.1 200 OK\r\n"),
                "Asset {route} failed: {hdr}"
            );
            assert!(!body.is_empty(), "Asset {route} returned empty body");
            assert!(hdr.contains("Content-Security-Policy: default-src 'none'"));
            assert!(hdr.contains("Connection: keep-alive"));
            let expected = lookup_asset(route).expect(route).raw;
            assert_eq!(body, expected, "{route}");
        }

        // Verify ETag -> 304 Not Modified and lazy gzip encoding on the same keep-alive stream.
        write!(
            client,
            "GET /studio.js HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: gzip\r\n\r\n",
            address.port()
        )
        .unwrap();
        let (gz_hdr, gz_body) = read_one_http_response(&mut client);
        assert!(gz_hdr.starts_with("HTTP/1.1 200 OK\r\n"), "{gz_hdr}");
        assert!(gz_hdr.contains("Content-Encoding: gzip\r\n"), "{gz_hdr}");
        let etag = crate::security::header(&gz_hdr, "etag")
            .unwrap()
            .unwrap()
            .to_owned();
        let mut decoder = flate2::read::GzDecoder::new(gz_body.as_slice());
        let mut unpacked = Vec::new();
        decoder.read_to_end(&mut unpacked).unwrap();
        assert_eq!(unpacked, include_bytes!("../../../studio-ui/studio.js"));

        write!(
            client,
            "HEAD /studio.js HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            address.port()
        )
        .unwrap();
        // Read HEAD headers only — server must omit the body so the next keep-alive request stays framed.
        let mut head_buf = Vec::new();
        let mut byte = [0u8; 1];
        while !head_buf.ends_with(b"\r\n\r\n") {
            let n = client.read(&mut byte).unwrap();
            assert!(n > 0, "unexpected EOF reading HEAD response");
            head_buf.push(byte[0]);
        }
        let head_hdr = String::from_utf8(head_buf).unwrap();
        assert!(head_hdr.starts_with("HTTP/1.1 200 OK\r\n"), "{head_hdr}");
        let expected_len = include_bytes!("../../../studio-ui/studio.js").len();
        assert!(
            head_hdr.contains(&format!("Content-Length: {expected_len}\r\n")),
            "{head_hdr}"
        );

        write!(
            client,
            "GET /studio.js HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: gzip\r\nIf-None-Match: {etag}\r\nConnection: close\r\n\r\n",
            address.port()
        )
        .unwrap();
        let (not_mod_hdr, not_mod_body) = read_one_http_response(&mut client);
        assert!(
            not_mod_hdr.starts_with("HTTP/1.1 304 Not Modified\r\n"),
            "{not_mod_hdr}"
        );
        assert!(
            !not_mod_hdr.to_ascii_lowercase().contains("content-length:"),
            "{not_mod_hdr}"
        );
        assert!(not_mod_hdr.contains("Cache-Control: private, max-age=3600\r\n"));
        assert!(not_mod_hdr.contains("Vary: Accept-Encoding\r\n"));
        assert!(not_mod_body.is_empty());
        drop(client);
        server.join().unwrap();
        studio.shutdown().unwrap();
    }

    #[test]
    fn portable_gateway_serves_embedded_ui_without_source_directory() {
        let root = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let state = Phase6::new(studio.clone(), root.path().into());
        assert!(!root.path().join("studio-ui").exists());
        let assets: &[(&str, &[u8])] = &[
            ("/", include_bytes!("../../../studio-ui/prototype.html")),
            ("/open-at.js", include_bytes!("../../../studio-ui/open-at.js")),
            ("/model-picker.js", include_bytes!("../../../studio-ui/model-picker.js")),
            ("/settings-page.js", include_bytes!("../../../studio-ui/settings-page.js")),
            ("/column.js", include_bytes!("../../../studio-ui/column.js")),
            ("/model-desk.js", include_bytes!("../../../studio-ui/model-desk.js")),
            ("/tabs.js", include_bytes!("../../../studio-ui/tabs.js")),
            ("/model-picker.css", include_bytes!("../../../studio-ui/model-picker.css")),
            ("/settings-page.css", include_bytes!("../../../studio-ui/settings-page.css")),
            ("/studio.js", include_bytes!("../../../studio-ui/studio.js")),
            ("/studio.css", include_bytes!("../../../studio-ui/studio.css")),
            ("/logo-mark.svg", include_bytes!("../../../studio-ui/logo-mark.svg")),
            ("/Inter.woff2", include_bytes!("../../../studio-ui/Inter.woff2")),
            ("/GeistMono.woff2", include_bytes!("../../../studio-ui/GeistMono.woff2")),
        ];
        for (path, expected) in assets {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let state = state.clone();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                connection(&mut stream, &state, "fixture", &AtomicBool::new(false)).unwrap();
            });
            let mut client = TcpStream::connect(address).unwrap();
            write!(
                client,
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                address.port()
            )
            .unwrap();
            let mut response = Vec::new();
            client.read_to_end(&mut response).unwrap();
            assert!(response.starts_with(b"HTTP/1.1 200 OK"));
            let header_end = response
                .windows(4)
                .position(|bytes| bytes == b"\r\n\r\n")
                .unwrap()
                + 4;
            assert_eq!(&response[header_end..], *expected, "{path}");
            server.join().unwrap();
        }
        studio.shutdown().unwrap();
    }

    #[test]
    fn nonblocking_accept_handles_delayed_headers_and_split_body() {
        let root = tempfile::tempdir().unwrap();
        let studio = crate::StudioState::mock().unwrap();
        let state = Phase6::new(studio.clone(), root.path().into());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut stream = loop {
                if let Ok((s, _)) = listener.accept() {
                    break s;
                }
                std::thread::sleep(Duration::from_millis(1));
            };
            stream.set_nonblocking(true).unwrap();
            connection(&mut stream, &state, "fixture", &AtomicBool::new(false)).unwrap();
        });
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let body = br#"{"op":"settings","args":{}}"#;
        write!(client,"POST /api HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Studio-Token: fixture\r\nContent-Length: {}\r\n\r\n",address.port(),body.len()).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        client.write_all(&body[..8]).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        client.write_all(&body[8..]).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        let value: Value =
            serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(value["ok"], true);
        assert!(response.contains("Cache-Control: no-store\r\n"));
        server.join().unwrap();
        studio.shutdown().unwrap();
    }
}
