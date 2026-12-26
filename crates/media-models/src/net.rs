//! One request on one connection. Written here, not taken from a library, for two reasons: the address that
//! was checked must be the address that is used, and a paid request must know whether anything was sent.
use crate::keys::Secret;
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

pub const MAX_REPLY: u64 = 4 << 20;
const CONNECT: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_secs(90);

#[derive(Debug)]
pub enum Fail {
    /// Nothing of the request left this computer.
    NotSent(String),
    /// It may have arrived. A paid request must not be repeated.
    Unclear(String),
}

impl Fail {
    pub fn text(&self) -> &str {
        match self {
            Fail::NotSent(t) | Fail::Unclear(t) => t,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Url {
    pub https: bool,
    pub host: String,
    pub port: u16,
    /// Path and query, ready to send.
    pub path: String,
}

impl Url {
    pub fn parse(text: &str) -> Option<Url> {
        let (https, rest) = match text.split_once("://")? {
            (s, r) if s.eq_ignore_ascii_case("https") => (true, r),
            (s, r) if s.eq_ignore_ascii_case("http") => (false, r),
            _ => return None,
        };
        let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (place, path) = rest.split_at(cut);
        let path = path.split('#').next().unwrap_or("");
        if place.contains(['@', '\\', '[']) || path.contains('\\') || path.bytes().any(|b| b.is_ascii_control()) {
            return None;
        }
        let (host, port) = match place.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (place, if https { 443 } else { 80 }),
        };
        let mut clean = String::from(if path.starts_with('/') { "" } else { "/" });
        for b in path.bytes() {
            if b.is_ascii_graphic() { clean.push(b as char) } else { clean += &format!("%{b:02X}") }
        }
        (!host.is_empty()).then(|| Url { https, host: host.to_ascii_lowercase(), port, path: clean })
    }

    /// The name shown to people and compared with a plugin's lists. A stand-in's port is part of its name.
    pub fn name(&self) -> String {
        if self.port == if self.https { 443 } else { 80 } { self.host.clone() } else { format!("{}:{}", self.host, self.port) }
    }

    /// Where a redirect from here leads.
    pub fn join(&self, to: &str) -> Option<Url> {
        let scheme = if self.https { "https" } else { "http" };
        if to.starts_with("//") {
            Url::parse(&format!("{scheme}:{to}"))
        } else if to.starts_with('/') {
            Url::parse(&format!("{scheme}://{}{to}", self.name()))
        } else {
            Url::parse(to)
        }
    }

    pub fn loopback(&self) -> bool {
        !self.https && self.host == "127.0.0.1"
    }
}

pub fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Only addresses on the public internet. Everything else could be this computer or something beside it.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_broadcast() || v.is_documentation() || v.is_multicast()
                || a == 0 || a >= 240 || a == 100 && (64..128).contains(&b) || a == 198 && (18..20).contains(&b) || a == 192 && b == 0 && c == 0)
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            if let Some(four) = v.to_ipv4_mapped() {
                return public(four.into());
            }
            // Global unicast is 2000::/3. Tunnels inside it can hide a private address.
            s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        }
    }
}

pub struct Ask<'a> {
    pub method: &'a str,
    pub url: &'a Url,
    pub headers: Vec<(String, String)>,
    /// The one place a key travels: a header name, text before it, and the key.
    pub key: Option<(String, &'static str, Secret)>,
    pub body: &'a [u8],
}

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub struct Reply {
    pub status: u16,
    headers: Vec<(String, String)>,
    body: Body,
    _open: Open,
}

struct Body {
    stream: Box<dyn Stream>,
    /// Read from the network but not used yet.
    ahead: Vec<u8>,
    left: Left,
}

enum Left {
    Length(u64),
    /// Bytes left in this part, and whether a line end comes first.
    Parts { now: u64, first: bool },
    UntilClosed,
    Done,
}

/// Open sockets, so that closing Studio can end a waiting request at once.
#[derive(Default)]
pub struct Net {
    open: std::sync::Arc<Mutex<HashMap<u64, TcpStream>>>,
    next: AtomicU64,
    stopped: AtomicBool,
}

struct Open(std::sync::Arc<Mutex<HashMap<u64, TcpStream>>>, u64);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(&self.1);
    }
}

impl Net {
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.open.lock().unwrap().values().for_each(|s| drop(s.shutdown(std::net::Shutdown::Both)));
    }

    fn address(url: &Url, local: bool) -> Result<Vec<SocketAddr>, Fail> {
        if url.loopback() {
            return if local { Ok(vec![SocketAddr::from(([127, 0, 0, 1], url.port))]) } else { Err(Fail::NotSent("Studio does not send this to a local address".into())) };
        }
        if !url.https || url.port != 443 || !crate::plugin::host_ok(&url.host) {
            return Err(Fail::NotSent(format!("{} is not an address Studio can use", url.name())));
        }
        let found = (url.host.as_str(), 443).to_socket_addrs().map_err(|_| Fail::NotSent(format!("{} could not be found. Check the internet connection", url.host)))?;
        let ok: Vec<_> = found.filter(|a| public(a.ip())).take(3).collect();
        if ok.is_empty() { Err(Fail::NotSent(format!("{} leads to a private address, so nothing was sent", url.host))) } else { Ok(ok) }
    }

    /// `local` allows http on 127.0.0.1, for ComfyUI and stand-ins. Environment proxies are never read.
    pub fn send(&self, ask: Ask, local: bool) -> Result<Reply, Fail> {
        let at = Self::address(ask.url, local)?;
        self.send_to(ask, &at, native_tls::TlsConnector::new().map_err(|e| Fail::NotSent(e.to_string()))?)
    }

    fn send_to(&self, ask: Ask, at: &[SocketAddr], tls: native_tls::TlsConnector) -> Result<Reply, Fail> {
        let url = ask.url;
        let tcp = at.iter().find_map(|a| TcpStream::connect_timeout(a, if a.ip().is_loopback() { CONNECT / 10 } else { CONNECT }).ok()).ok_or_else(|| Fail::NotSent(format!("{} did not answer", url.name())))?;
        let setup = || {
            tcp.set_read_timeout(Some(QUIET))?;
            tcp.set_write_timeout(Some(QUIET))?;
            tcp.set_nodelay(true)?;
            tcp.try_clone()
        };
        let copy = setup().map_err(|e: std::io::Error| Fail::NotSent(e.to_string()))?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.open.lock().unwrap().insert(id, copy);
        let open = Open(self.open.clone(), id);
        if self.stopped.load(Ordering::SeqCst) {
            return Err(Fail::NotSent("Studio is closing".into()));
        }
        let mut stream: Box<dyn Stream> = if url.https {
            // The certificate must be valid for this exact name before a byte of the request leaves.
            Box::new(tls.connect(&url.host, tcp).map_err(|_| Fail::NotSent(format!("{} could not prove who it is, so nothing was sent", url.host)))?)
        } else {
            Box::new(tcp)
        };

        let mut head = format!("{} {} HTTP/1.1\r\n", ask.method, url.path);
        head_lines(ask.method, &url.name(), &ask.headers, ask.key.as_ref().map(|k| k.0.as_str()), ask.body.len()).iter().for_each(|(k, v)| head += &format!("{k}: {v}\r\n"));
        let mut head = Secret::new(head);
        if let Some((name, before, key)) = &ask.key {
            head.push(&format!("{name}: {before}"));
            head.push(key.open());
            head.push("\r\n");
        }
        head.push("\r\n");
        let unclear = |e: std::io::Error| Fail::Unclear(format!("The connection to {} broke: {}", url.name(), e.kind()));
        stream.write_all(head.open().as_bytes()).and_then(|_| stream.write_all(ask.body)).and_then(|_| stream.flush()).map_err(unclear)?;
        read_head(stream, ask.method, open).map_err(unclear)
    }
}

fn wrong(what: &str) -> std::io::Error {
    std::io::Error::new(ErrorKind::InvalidData, what)
}

fn read_head(mut stream: Box<dyn Stream>, method: &str, open: Open) -> std::io::Result<Reply> {
    let end = Instant::now() + Duration::from_secs(300);
    let mut buf = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let mut slots = [httparse::EMPTY_HEADER; 100];
        let mut parsed = httparse::Response::new(&mut slots);
        if let httparse::Status::Complete(n) = parsed.parse(&buf).map_err(|_| wrong("not a web answer"))? {
            let status = parsed.code.unwrap_or(0);
            let headers: Vec<(String, String)> = parsed.headers.iter().map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).trim().to_owned())).collect();
            buf.drain(..n);
            if (100..200).contains(&status) {
                continue;
            }
            let get = |k: &str| headers.iter().find(|h| h.0 == k).map(|h| h.1.as_str());
            if get("content-encoding").is_some_and(|e| !e.eq_ignore_ascii_case("identity")) {
                return Err(wrong("packed answer"));
            }
            let left = if status == 204 || status == 304 || method == "HEAD" {
                Left::Done
            } else if let Some(t) = get("transfer-encoding") {
                if !t.eq_ignore_ascii_case("chunked") {
                    return Err(wrong("unknown encoding"));
                }
                Left::Parts { now: 0, first: true }
            } else if let Some(n) = get("content-length") {
                Left::Length(n.parse().map_err(|_| wrong("wrong length"))?)
            } else {
                Left::UntilClosed
            };
            return Ok(Reply { status, headers, body: Body { stream, ahead: buf, left }, _open: open });
        }
        if buf.len() > 64 << 10 || Instant::now() > end {
            return Err(wrong("answer never began"));
        }
        match stream.read(&mut chunk)? {
            0 => return Err(ErrorKind::UnexpectedEof.into()),
            n => buf.extend(&chunk[..n]),
        }
    }
}

impl Body {
    fn raw(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.ahead.is_empty() {
            return self.stream.read(out);
        }
        let n = out.len().min(self.ahead.len());
        out[..n].copy_from_slice(&self.ahead[..n]);
        self.ahead.drain(..n);
        Ok(n)
    }

    fn line(&mut self) -> std::io::Result<String> {
        let mut line = Vec::new();
        let mut b = [0];
        while !line.ends_with(b"\r\n") {
            if self.raw(&mut b)? == 0 || line.len() > 4096 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            line.push(b[0]);
        }
        line.truncate(line.len() - 2);
        String::from_utf8(line).map_err(|_| wrong("bad part"))
    }
}

/// A reply that stops early is an error here, never a short success.
impl Read for Body {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if let Left::Parts { now: 0, first } = self.left {
            if !first {
                self.line()?;
            }
            let size = self.line()?;
            let size = u64::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).map_err(|_| wrong("bad part"))?;
            self.left = if size == 0 { while !self.line()?.is_empty() {} Left::Done } else { Left::Parts { now: size, first: false } };
        }
        let most = match self.left {
            Left::Done | Left::Length(0) => return Ok(0),
            Left::Length(n) | Left::Parts { now: n, .. } => n.min(out.len() as u64) as usize,
            Left::UntilClosed => out.len(),
        };
        let n = self.raw(&mut out[..most])?;
        match &mut self.left {
            Left::UntilClosed => {}
            _ if n == 0 => return Err(ErrorKind::UnexpectedEof.into()),
            Left::Length(left) | Left::Parts { now: left, .. } => *left -= n as u64,
            Left::Done => {}
        }
        Ok(n)
    }
}

/// Every header of a request except the one with the key. The page shows the same ones.
/// Every header but the one with the key, whose name is `key`. A header that is set there or in `own` replaces Studio's.
pub fn head_lines(method: &str, host: &str, own: &[(String, String)], key: Option<&str>, body: usize) -> Vec<(String, String)> {
    let fixed = [("Host", host), ("User-Agent", "LogicCut-Studio"), ("Accept", "*/*"), ("Accept-Encoding", "identity"), ("Connection", "close")];
    let mut all: Vec<(String, String)> = fixed.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    all.retain(|(k, _)| !own.iter().map(|(o, _)| o.as_str()).chain(key).any(|o| o.eq_ignore_ascii_case(k)));
    all.extend_from_slice(own);
    if body > 0 || method == "POST" || method == "PUT" {
        all.push(("Content-Length".into(), body.to_string()));
    }
    all
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }

    /// The whole body, up to 4 MB.
    pub fn bytes(self) -> Result<Vec<u8>, Fail> {
        self.up_to(MAX_REPLY)
    }

    pub fn up_to(mut self, most: u64) -> Result<Vec<u8>, Fail> {
        let end = Instant::now() + Duration::from_secs(300);
        let mut all = Vec::new();
        let mut chunk = vec![0; 64 << 10];
        loop {
            match self.body.read(&mut chunk) {
                Ok(0) => return Ok(all),
                Ok(n) => all.extend(&chunk[..n]),
                Err(e) => return Err(Fail::Unclear(format!("The answer broke off: {}", e.kind()))),
            }
            if all.len() as u64 > most || Instant::now() > end {
                return Err(Fail::Unclear("The answer was too large or too slow".into()));
            }
        }
    }

    /// Copy the body to a file. `on` is told how much has arrived, and stops the copy by returning false.
    pub fn save(mut self, to: &mut std::fs::File, most: u64, mut on: impl FnMut(u64, Option<u64>) -> bool) -> std::io::Result<u64> {
        let whole = self.header("content-length").and_then(|n| n.parse().ok());
        if whole.is_some_and(|n: u64| n > most) {
            return Err(wrong("the file is too large"));
        }
        let mut done = 0;
        let mut chunk = vec![0; 256 << 10];
        loop {
            let n = self.body.read(&mut chunk)?;
            if n == 0 {
                to.sync_all()?;
                return Ok(done);
            }
            done += n as u64;
            if done > most {
                return Err(wrong("the file is too large"));
            }
            to.write_all(&chunk[..n])?;
            if !on(done, whole) {
                return Err(ErrorKind::Interrupted.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, sync::Arc};

    const KEY: &str = "test-key-not-real-0001";

    #[test]
    fn addresses() {
        for no in ["10.1.2.3", "192.168.0.1", "172.16.0.1", "127.0.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "255.255.255.255", "224.0.0.1", "198.18.0.1",
            "::1", "::", "fe80::1", "fc00::1", "::ffff:10.0.0.1", "::ffff:127.0.0.1", "2002:0a00:0001::", "2001::1", "2001:db8::1", "64:ff9b::a00:1", "ff02::1"] {
            assert!(!public(no.parse().unwrap()), "{no}");
        }
        for yes in ["8.8.8.8", "1.1.1.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(public(yes.parse().unwrap()), "{yes}");
        }
    }

    #[test]
    fn urls() {
        let u = Url::parse("https://Files.Example.com/a b?x=1#top").unwrap();
        assert_eq!((u.name().as_str(), u.path.as_str()), ("files.example.com", "/a%20b?x=1"));
        assert_eq!(Url::parse("https://example.com?x=1").unwrap().path, "/?x=1");
        for no in ["ftp://a.com/", "https://me@a.com/", "https:///x", "a.com", "https://a.com\\@b.com/", "https://[::1]/", "https://a.com:x/", "file:///c:/x", "https://a.com/\r\nX: 1"] {
            assert!(Url::parse(no).is_none(), "{no}");
        }
        assert_eq!(u.join("/n").unwrap().name(), "files.example.com");
        assert_eq!(u.join("//b.com/n").unwrap().host, "b.com");
        assert!(!u.join("http://b.com/n").unwrap().https);
        assert!(u.join("next").is_none());
    }

    #[test]
    fn private_and_plain_addresses_are_never_contacted() {
        let net = Net::default();
        for no in ["http://example.com/", "https://127.0.0.1/", "https://10.0.0.1/", "https://example.com:8443/", "http://10.0.0.1:80/", "https://localhost/", "http://127.0.0.1:9/"] {
            let url = Url::parse(no).unwrap();
            let r = net.send(Ask { method: "GET", url: &url, headers: vec![], key: None, body: &[] }, false);
            assert!(matches!(r, Err(Fail::NotSent(_))), "{no}");
        }
    }

    /// A real TLS server on this computer. The name is pinned to it, as DNS would do for a real host.
    fn tls(name: &'static str, certified: &'static str, trust: bool) -> (Result<u16, bool>, Vec<u8>) {
        let made = rcgen::generate_simple_self_signed(vec![certified.to_owned()]).unwrap();
        let cert = made.cert.pem();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listener.local_addr().unwrap();
        let chain = vec![made.cert.der().clone()];
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(made.signing_key.serialize_der().into());
        #[allow(deprecated)] // only a stand-in server for this test
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()));
        let config = config.with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(chain, key).unwrap();
        let server = std::thread::spawn(move || {
            let mut s = rustls::StreamOwned::new(rustls::ServerConnection::new(Arc::new(config)).unwrap(), listener.accept().unwrap().0);
            let mut got = Vec::new();
            let mut b = [0; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut b) { Ok(n) if n > 0 => got.extend(&b[..n]), _ => return got }
            }
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n");
            s.conn.send_close_notify();
            let _ = s.flush();
            got
        });
        let mut b = native_tls::TlsConnector::builder();
        if trust {
            b.add_root_certificate(native_tls::Certificate::from_pem(cert.as_bytes()).unwrap());
        }
        let url = Url::parse(&format!("https://{name}/v1")).unwrap();
        let ask = Ask { method: "GET", url: &url, headers: vec![], key: Some(("Authorization".into(), "Bearer ", Secret::new(KEY.into()))), body: &[] };
        let r = Net::default().send_to(ask, &[at], b.build().unwrap());
        let r = r.map(|r| { let s = r.status; assert_eq!(r.bytes().unwrap(), b"{}"); s }).map_err(|e| matches!(e, Fail::NotSent(_)));
        (r, server.join().unwrap())
    }

    #[test]
    fn https_needs_a_certificate_for_that_exact_name() {
        let (r, got) = tls("api.example.com", "api.example.com", true);
        assert_eq!(r, Ok(200), "the control: a trusted certificate works");
        assert!(String::from_utf8_lossy(&got).contains(KEY));
        for (name, certified, trust) in [("api.example.com", "api.example.com", false), ("api.example.com", "other.example.com", true)] {
            let (r, got) = tls(name, certified, trust);
            assert_eq!(r, Err(true), "refused before anything was sent");
            assert!(got.is_empty());
        }
    }

    fn serve(answer: &'static [u8]) -> Result<Vec<u8>, Fail> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", l.local_addr().unwrap())).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            // Closing with unread bytes would reset the connection, so take the whole request first.
            let mut got = Vec::new();
            while !got.ends_with(b"{}") {
                let mut b = [0; 4096];
                let n = s.read(&mut b).unwrap();
                got.extend(&b[..n]);
            }
            let _ = s.write_all(answer);
        });
        let r = Net::default().send(Ask { method: "POST", url: &url, headers: vec![], key: None, body: b"{}" }, true).and_then(Reply::bytes);
        t.join().unwrap();
        r
    }

    #[test]
    fn a_broken_answer_is_unclear_not_short() {
        assert_eq!(serve(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap(), b"ok");
        assert_eq!(serve(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\no\r\n1;x=y\r\nk\r\n0\r\nT: 1\r\n\r\n").unwrap(), b"ok");
        assert_eq!(serve(b"HTTP/1.1 200 OK\r\n\r\nok").unwrap(), b"ok");
        for cut in [&b""[..], b"HTTP/1.1 200", b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nok", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nok",
            b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 2\r\n\r\nok", b"garbage\r\n\r\n"] {
            assert!(matches!(serve(cut), Err(Fail::Unclear(_))), "{}", String::from_utf8_lossy(cut));
        }
    }
}
