//! Three listeners with fixed routes.
//!   pc     http://127.0.0.1   the person's own page, needs the key from the program
//!   setup  http://<this PC>   the certificate and how to install it, nothing else
//!   camera https://<this PC>  the camera page, everything past pairing needs a paired device
use crate::{
    authority::{Authority, Scope},
    hex, inspect,
    pairing::{self, Codes, Device, Devices},
    random, same,
    takes::{self, Checked, Free, No, Takes, PIECE_BYTES},
    tidy,
    windows::{self, Network},
    Result, Scrap,
};
use axum::{
    body::Body,
    extract::{
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Extension, Path, Request, State,
    },
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use http_body_util::BodyExt;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{broadcast, mpsc, watch, Semaphore},
    task::AbortHandle,
    time::{sleep, timeout},
};
use tokio_rustls::TlsAcceptor;

const JSON_BYTES: usize = 512 << 10;
const MESSAGE_BYTES: usize = 64 << 10;
const COOKIE: &str = "__Host-producer";

pub struct Config {
    /// Holds the certificate, the paired devices and the results.
    pub data: PathBuf,
    pub http_port: u16,
    pub https_port: u16,
    /// Length of the test recording.
    pub seconds: u32,
    /// Automated tests: listen on 127.0.0.1 and vouch only for that.
    pub loopback: bool,
    /// Automated tests: a made-up list in place of this PC's networks.
    pub networks: Option<fn() -> Vec<Network>>,
    pub clock: fn() -> u64,
    pub free: Free,
}

impl Config {
    pub fn new(data: PathBuf) -> Self {
        Self { data, http_port: 4480, https_port: 4443, seconds: 30, loopback: false, networks: None, clock: crate::now, free: windows::free_space }
    }
}

enum Out {
    Text(String),
    Close(u16, &'static str),
}

struct Phone {
    turn: u64,
    out: mpsc::Sender<Out>,
    stage: Value,
}

struct Lan {
    http: u16,
    https: u16,
    made: u64,
    stop: watch::Sender<bool>,
}

pub struct Link {
    config: Config,
    key: String,
    pc_address: SocketAddr,
    authority: Mutex<Result<Authority>>,
    codes: Mutex<Codes>,
    devices: Mutex<Devices>,
    takes: Mutex<Takes>,
    phones: Mutex<HashMap<String, Phone>>,
    /// What the PC page saw of each device during its last recording.
    previews: Mutex<HashMap<String, Value>>,
    /// The network the person chose. It stays chosen while that network is away.
    chosen: Mutex<Option<Network>>,
    /// The listeners, while they are open.
    lan: Mutex<Option<Lan>>,
    /// Held while listeners open, so that two starts cannot get in each other's way.
    opening: tokio::sync::Mutex<()>,
    /// Shown on the PC page until the next change.
    notice: Mutex<String>,
    pc: broadcast::Sender<String>,
    pc_pages: AtomicUsize,
    /// When the PC page, or a device at work, last showed a sign of life.
    used: AtomicU64,
    turn: AtomicU64,
    checking: Semaphore,
    quit: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Fail(StatusCode, String);

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<No> for Fail {
    fn from(no: No) -> Self {
        match no {
            No::Missing => Fail(StatusCode::NOT_FOUND, "This recording is not on the PC.".into()),
            No::Changed(e) => Fail(StatusCode::CONFLICT, e),
            No::Full(e) => Fail(StatusCode::PAYLOAD_TOO_LARGE, e),
            No::Bad(e) => Fail(StatusCode::BAD_REQUEST, e),
            No::Disk(e) => Fail(StatusCode::INSUFFICIENT_STORAGE, e),
        }
    }
}

fn bad(e: impl Into<String>) -> Fail {
    Fail(StatusCode::BAD_REQUEST, e.into())
}

type Reply = std::result::Result<Json<Value>, Fail>;

// ---------------------------------------------------------------- starting and stopping

impl Link {
    /// Opens only the page for this PC. The network stays closed until `share`.
    pub async fn open(config: Config) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&config.data).map_err(|e| format!("The camera folder could not be made: {e}"))?;
        let host = windows::local_name();
        let scope = if config.loopback { Scope::loopback(host.clone()) } else { Scope::private(host) };
        let authority = Authority::open(&config.data, scope);
        let devices = Devices::open(config.data.join("devices.json"))?;
        let notice = if devices.damaged { "The list of paired devices was damaged and was set aside. Pair each device again. Recordings on the devices are safe." } else { "" };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(|e| format!("The page for this PC could not start: {e}"))?;
        let link = Arc::new(Self {
            key: hex(&random::<24>()),
            pc_address: listener.local_addr().map_err(|e| e.to_string())?,
            authority: Mutex::new(authority),
            codes: Mutex::default(),
            devices: Mutex::new(devices),
            takes: Mutex::new(Takes::open(config.data.join("Results"), config.free)?),
            phones: Mutex::default(),
            previews: Mutex::default(),
            chosen: Mutex::default(),
            lan: Mutex::new(None),
            opening: Default::default(),
            notice: Mutex::new(notice.into()),
            pc: broadcast::channel(256).0,
            pc_pages: AtomicUsize::new(0),
            used: AtomicU64::new((config.clock)()),
            turn: AtomicU64::new(0),
            checking: Semaphore::new(1),
            quit: AtomicBool::new(false),
            config,
        });
        let app = pc_routes(link.clone());
        tokio::spawn(serve(listener, None, app, watch::channel(false).0));
        tokio::spawn(follow(link.clone()));
        Ok(link)
    }

    /// The address of the PC page, with its key after the # so that it is never sent or logged.
    pub fn pc_url(&self) -> String {
        format!("http://{}/#{}", self.pc_address, self.key)
    }

    /// The person chose Close, or closed the page and no device is at work.
    pub fn finished(&self, grace: Duration) -> bool {
        let idle = self.pc_pages.load(Ordering::Relaxed) == 0 && self.checking.available_permits() > 0;
        self.quit.load(Ordering::Relaxed) || (idle && self.now() > self.used.load(Ordering::Relaxed) + grace.as_millis() as u64)
    }

    fn in_use(&self) {
        self.used.store(self.now(), Ordering::Relaxed);
    }

    fn now(&self) -> u64 {
        (self.config.clock)()
    }

    fn networks(&self) -> Vec<Network> {
        match self.config.networks {
            Some(made_up) => made_up(),
            None if self.config.loopback => vec![Network { adapter: "test".into(), name: "This PC only (test)".into(), ip: Ipv4Addr::LOCALHOST, likely: true }],
            None => windows::networks(),
        }
    }

    /// Start listening on one address of this PC. This is when Windows may ask about the firewall.
    pub async fn share(self: &Arc<Self>, ip: Ipv4Addr) -> Result<()> {
        let network = self.networks().into_iter().find(|n| n.ip == ip).ok_or("This PC no longer has that address. Choose another network.")?;
        let _turn = self.opening.lock().await;
        self.unshare();
        *lock(&self.chosen) = Some(network.clone());
        let opened = self.listen(&network).await;
        if opened.is_err() {
            self.unshare();
        }
        opened
    }

    async fn listen(self: &Arc<Self>, network: &Network) -> Result<()> {
        let ip = network.ip;
        let (tls, host) = match &*lock(&self.authority) {
            Ok(a) => (a.tls(ip)?, a.scope.host.clone()),
            Err(e) => return Err(e.clone()),
        };
        let bind = |port: u16| async move {
            // Our own last listener can need a moment to close.
            for _ in 0..20 {
                match TcpListener::bind((ip, port)).await {
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied) => sleep(Duration::from_millis(100)).await,
                    done => return done.map_err(|e| format!("This PC could not listen on {ip}: {e}")),
                }
            }
            Err(format!("Another program is using port {port} on this PC. Close it, then try again."))
        };
        let (setup, camera) = (bind(self.config.http_port).await?, bind(self.config.https_port).await?);
        let port = |l: &TcpListener| l.local_addr().map(|a| a.port()).map_err(|e| e.to_string());
        let (http, https) = (port(&setup)?, port(&camera)?);
        let (stop, _) = watch::channel(false);
        let site = Arc::new(Site { link: self.clone(), ip, host, http, https, stop: stop.subscribe() });
        let chosen = lock(&self.chosen);
        // Stop sharing may have been pressed in the meantime.
        if chosen.as_ref() == Some(network) {
            tokio::spawn(serve(setup, None, setup_routes(site.clone()), stop.clone()));
            tokio::spawn(serve(camera, Some(TlsAcceptor::from(tls)), camera_routes(site), stop.clone()));
            *lock(&self.lan) = Some(Lan { http, https, made: self.now(), stop });
        }
        drop(chosen);
        self.changed();
        Ok(())
    }

    fn close(&self) {
        if let Some(lan) = lock(&self.lan).take() {
            let _ = lan.stop.send(true);
        }
        lock(&self.codes).cancel();
        lock(&self.phones).clear();
    }

    pub fn unshare(&self) {
        *lock(&self.chosen) = None;
        self.close();
        self.changed();
    }

    pub fn ports(&self) -> Option<(u16, u16)> {
        lock(&self.lan).as_ref().map(|l| (l.http, l.https))
    }

    pub fn root(&self) -> Option<Vec<u8>> {
        lock(&self.authority).as_ref().ok().map(|a| a.root.clone())
    }

    /// The name in the certificate. It stays the same when the PC is renamed, until the person starts over.
    pub fn host(&self) -> String {
        lock(&self.authority).as_ref().map_or_else(|_| windows::local_name(), |a| a.scope.host.clone())
    }

    pub fn new_code(&self) -> String {
        lock(&self.codes).make(self.now()).0
    }

    pub fn revoke(&self, id: &str) -> Result<()> {
        // Untrusted first, so that nothing slips in between, then cut the live link.
        let saved = lock(&self.devices).revoke(id);
        if let Some(p) = lock(&self.phones).remove(id) {
            let _ = p.out.try_send(Out::Close(4001, "revoked"));
        }
        self.changed();
        saved
    }

    // ------------------------------------------------------------ what the PC page sees

    fn state(&self) -> Value {
        let certificate = match &*lock(&self.authority) {
            Ok(a) => json!({"label": a.label, "fingerprint": a.fingerprint(), "expires": a.expires}),
            Err(e) => json!({"error": e}),
        };
        let (ports, host) = (self.ports(), self.host());
        let sharing = lock(&self.chosen).as_ref().map(|n| {
            json!({"ip": n.ip, "name": n.name, "host": host, "open": ports.is_some(),
                "setup": ports.map(|p| format!("http://{}:{}", n.ip, p.0)), "camera": ports.map(|p| format!("https://{}:{}", n.ip, p.1))})
        });
        let phones = lock(&self.phones);
        let devices: Vec<_> = lock(&self.devices).all().iter().map(|d| {
            let p = phones.get(&d.id);
            json!({"id": d.id, "name": d.name, "role": d.role, "system": d.system, "seen": d.seen, "online": p.is_some(), "stage": p.map(|p| &p.stage)})
        }).collect();
        drop(phones);
        let mut takes = lock(&self.takes).all();
        takes.truncate(30);
        for t in &mut takes {
            // The page needs only the sentences. The full numbers stay in the file.
            t["rows"] = t["report"]["rows"].take();
            t.as_object_mut().unwrap().remove("report");
        }
        json!({"type": "state", "sharing": sharing, "networks": self.networks(), "certificate": certificate, "devices": devices, "takes": takes,
            "roles": pairing::ROLES, "seconds": self.config.seconds, "notice": *lock(&self.notice)})
    }

    fn changed(&self) {
        if self.pc.receiver_count() > 0 {
            let _ = self.pc.send(self.state().to_string());
        }
    }

    fn to_phone(&self, device: &str, message: Value) {
        if let Some(p) = lock(&self.phones).get(device) {
            let _ = p.out.try_send(Out::Text(message.to_string()));
        }
    }
}

/// Watch the chosen network, and renew the server certificate long before it ends.
async fn follow(link: Arc<Link>) {
    loop {
        sleep(Duration::from_secs(5)).await;
        let _turn = link.opening.lock().await;
        let Some(chosen) = lock(&link.chosen).clone() else { continue };
        let made = lock(&link.lan).as_ref().map(|l| l.made);
        let notice = match next_address(&chosen, &link.networks()) {
            Address::Same if made.is_some_and(|made| link.now() < made + 20 * 24 * 3_600_000) => String::new(),
            Address::Same => {
                link.close();
                link.listen(&chosen).await.err().map_or_else(String::new, |e| format!("{e} Trying again every few seconds."))
            }
            Address::Gone => {
                link.close();
                "This PC lost its network connection. Sharing continues by itself when it has the same address again. If you are taking it to another network, choose Stop sharing.".into()
            }
            // It may be another network, such as a cafe's. Only the person can tell.
            Address::Moved(ip) => {
                link.unshare();
                format!("Sharing stopped because this PC's address changed from {} to {ip}. If you trust the network it is on now, choose Start sharing. Phones that know this PC by name then go on by themselves. A phone that only knows the old address has to be paired again. If its page still shows a recording, choose Save a copy there before you close it.", chosen.ip)
            }
        };
        if *lock(&link.notice) != notice {
            *lock(&link.notice) = notice;
            link.changed();
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Address {
    Same,
    Moved(Ipv4Addr),
    Gone,
}

/// Where the chosen adapter is now. Another address can mean another network.
pub fn next_address(old: &Network, now: &[Network]) -> Address {
    let same: Vec<_> = now.iter().filter(|n| n.adapter == old.adapter).collect();
    if same.iter().any(|n| n.ip == old.ip) {
        Address::Same
    } else {
        same.first().map_or(Address::Gone, |n| Address::Moved(n.ip))
    }
}

// ---------------------------------------------------------------- connections

/// Connections at once. When every place is taken, the oldest caller that is not a paired device gives way.
const PLACES: usize = 96;
/// How long a caller that is not a paired device may stay.
const VISIT: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct Caller {
    ip: IpAddr,
    /// Its last request came from a paired device.
    known: Arc<AtomicBool>,
}

async fn ended(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

async fn serve(listener: TcpListener, tls: Option<TlsAcceptor>, app: Router, stop: watch::Sender<bool>) {
    let mut open: Vec<(Arc<AtomicBool>, AbortHandle)> = vec![];
    let mut stopped = stop.subscribe();
    loop {
        let (stream, from) = tokio::select! {
            _ = ended(&mut stopped) => return,
            next = listener.accept() => match next {
                Ok(n) => n,
                Err(_) => { sleep(Duration::from_millis(100)).await; continue }
            },
        };
        open.retain(|(_, task)| !task.is_finished());
        if open.len() >= PLACES {
            let Some(oldest) = open.iter().position(|(known, _)| !known.load(Ordering::Relaxed)) else { continue };
            open.remove(oldest).1.abort();
        }
        let known = Arc::new(AtomicBool::new(false));
        let app = app.clone().layer(Extension(Caller { ip: from.ip(), known: known.clone() }));
        let (tls, paired, mut stopped) = (tls.clone(), known.clone(), stop.subscribe());
        let task = tokio::spawn(async move {
            tokio::select! {
                _ = ended(&mut stopped) => {}
                _ = connection(stream, tls, app, &paired) => {}
            }
        });
        open.push((known, task.abort_handle()));
    }
}

async fn connection(stream: TcpStream, tls: Option<TlsAcceptor>, app: Router, known: &AtomicBool) {
    let _ = stream.set_nodelay(true);
    match tls {
        None => answer(stream, app, known).await,
        Some(tls) => {
            if let Ok(Ok(stream)) = timeout(Duration::from_secs(10), tls.accept(stream)).await {
                answer(stream, app, known).await;
            }
        }
    }
}

async fn answer(stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, app: Router, known: &AtomicBool) {
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(20)).max_buf_size(64 << 10);
    let serving = http.serve_connection(TokioIo::new(stream), TowerToHyperService::new(app)).with_upgrades();
    tokio::pin!(serving);
    let visit = async {
        loop {
            sleep(VISIT).await;
            if !known.load(Ordering::Relaxed) {
                break;
            }
        }
    };
    tokio::select! {
        _ = serving.as_mut() => return,
        _ = visit => {}
    }
    // An answer that is on its way may still leave.
    serving.as_mut().graceful_shutdown();
    let _ = timeout(Duration::from_secs(5), serving).await;
}

/// One network address the phones use, for as long as it is open.
struct Site {
    link: Arc<Link>,
    ip: Ipv4Addr,
    host: String,
    http: u16,
    https: u16,
    stop: watch::Receiver<bool>,
}

impl Site {
    fn hosts(&self, port: u16) -> [String; 2] {
        [format!("{}:{port}", self.ip), format!("{}:{port}", self.host)]
    }

    fn is_camera_origin(&self, origin: &str) -> bool {
        origin.strip_prefix("https://").is_some_and(|o| self.hosts(self.https).iter().any(|h| h == o))
    }
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn sealed(mut response: Response) -> Response {
    let h = response.headers_mut();
    for (name, value) in [("cache-control", "no-store"), ("x-content-type-options", "nosniff"), ("referrer-policy", "no-referrer"), ("x-frame-options", "DENY"), ("cross-origin-opener-policy", "same-origin")] {
        h.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn page(kind: &'static str, policy: &str, body: impl Into<Body>) -> Response {
    let mut r = ([(header::CONTENT_TYPE, kind)], body.into()).into_response();
    r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_str(policy).unwrap());
    r
}

const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

macro_rules! file {
    ($kind:expr, $path:literal) => {
        get(|| async { page($kind, POLICY, &include_bytes!($path)[..]) })
    };
}

// ---------------------------------------------------------------- setup page (plain HTTP)

fn setup_routes(site: Arc<Site>) -> Router {
    Router::new()
        .route("/", get(|State(s): State<Arc<Site>>| async move {
            // Its one outside call asks the camera page whether this phone trusts it yet.
            page(HTML, &format!("{POLICY}; connect-src https://{}:{}", s.ip, s.https), include_str!("../web/setup.html").replace("{{PORT}}", &s.https.to_string()))
        }))
        .route("/setup.js", file!(JS, "../web/setup.js"))
        .route("/page.css", file!(CSS, "../web/page.css"))
        .route("/producer-cameras.crt", get(|State(s): State<Arc<Site>>| async move {
            let root = s.link.root().unwrap_or_default();
            ([(header::CONTENT_TYPE, "application/x-x509-ca-cert"), (header::CONTENT_DISPOSITION, "attachment; filename=\"producer-cameras.crt\"")], root)
        }))
        .layer(middleware::from_fn_with_state(site.clone(), |State(s): State<Arc<Site>>, r: Request, next: Next| async move {
            if !s.hosts(s.http).iter().any(|h| h == header_text(r.headers(), "host")) {
                return StatusCode::MISDIRECTED_REQUEST.into_response();
            }
            sealed(next.run(r).await)
        }))
        .with_state(site)
}

// ---------------------------------------------------------------- camera page (HTTPS)

fn camera_routes(site: Arc<Site>) -> Router {
    Router::new()
        .route("/", get(|State(s): State<Arc<Site>>| async move {
            let policy = format!("{POLICY}; connect-src 'self' https://{0}:{1} wss://{0}:{1} wss://{2}:{1}; media-src blob: mediastream:; worker-src 'self'", s.host, s.https, s.ip);
            page(HTML, &policy, include_str!("../web/camera.html"))
        }))
        .route("/camera.js", file!(JS, "../web/camera.js"))
        .route("/probe.js", file!(JS, "../web/probe.js"))
        .route("/store.js", file!(JS, "../web/store.js"))
        .route("/page.css", file!(CSS, "../web/page.css"))
        .route("/api/hello", get(hello))
        .route("/api/pair", post(pair))
        .route("/api/me", get(me))
        .route("/api/live", get(live))
        .route("/api/takes/{id}", get(take_status).post(take_begin))
        .route("/api/takes/{id}/pieces/{n}", put(piece))
        .route("/api/takes/{id}/finish", post(finish))
        .layer(DefaultBodyLimit::max(JSON_BYTES))
        .layer(middleware::from_fn_with_state(site.clone(), camera_guard))
        .with_state(site)
}

async fn camera_guard(State(s): State<Arc<Site>>, r: Request, next: Next) -> Response {
    // A page from anywhere else cannot reach this one, even through the person's own phone.
    if !s.hosts(s.https).iter().any(|h| h == header_text(r.headers(), "host")) {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    let changes = r.method() != Method::GET || r.uri().path() == "/api/live";
    let origin = header_text(r.headers(), "origin").to_string();
    if changes && !s.is_camera_origin(&origin) {
        return Fail(StatusCode::FORBIDDEN, "This request did not come from the camera page.".into()).into_response();
    }
    if let Some(caller) = r.extensions().get::<Caller>() {
        caller.known.store(s.link.who(r.headers()).is_ok(), Ordering::Relaxed);
    }
    let hello = r.uri().path() == "/api/hello";
    let mut response = sealed(next.run(r).await);
    // Only our own two pages may ask whether the certificate works.
    if hello && (s.is_camera_origin(&origin) || origin == format!("http://{}:{}", s.ip, s.http)) {
        response.headers_mut().insert("access-control-allow-origin", HeaderValue::from_str(&origin).unwrap());
        response.headers_mut().insert("vary", HeaderValue::from_static("origin"));
    }
    response
}

/// An answer means that the phone accepted the certificate. Anyone can ask, so nothing on the PC reacts to it.
async fn hello(State(s): State<Arc<Site>>) -> Json<Value> {
    let label = lock(&s.link.authority).as_ref().map(|a| a.label.clone()).unwrap_or_default();
    Json(json!({"label": label, "camera": format!("https://{}:{}", s.host, s.https), "seconds": s.link.config.seconds, "roles": pairing::ROLES}))
}

fn cookie(value: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("{COOKIE}={value}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=34560000")).unwrap()
}

fn cookie_of(headers: &HeaderMap) -> &str {
    header_text(headers, "cookie").split(';').find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('=')).unwrap_or("")
}

impl Link {
    fn who(&self, headers: &HeaderMap) -> std::result::Result<Device, Fail> {
        lock(&self.devices).know(cookie_of(headers), self.now()).ok_or(Fail(StatusCode::UNAUTHORIZED, "This device is not paired with the PC.".into()))
    }
}

#[derive(Deserialize)]
struct Pair {
    code: String,
    name: String,
    role: String,
}

async fn pair(State(s): State<Arc<Site>>, Extension(from): Extension<Caller>, Json(p): Json<Pair>) -> std::result::Result<Response, Fail> {
    let (name, role) = (pairing::name(&p.name).map_err(bad)?, pairing::role(&p.role).map_err(bad)?);
    let now = s.link.now();
    lock(&s.link.codes).spend(&p.code, from.ip, now).map_err(|e| Fail(StatusCode::FORBIDDEN, e.into()))?;
    let (device, secret) = lock(&s.link.devices).add(name, role, now).map_err(|e| Fail(StatusCode::INSUFFICIENT_STORAGE, e))?;
    let _ = s.link.pc.send(json!({"type": "paired", "device": device.id}).to_string());
    s.link.changed();
    Ok(([(header::SET_COOKIE, cookie(&secret))], Json(json!({"id": device.id, "name": device.name, "role": device.role}))).into_response())
}

async fn me(State(s): State<Arc<Site>>, headers: HeaderMap) -> std::result::Result<Response, Fail> {
    let d = s.link.who(&headers)?;
    Ok(([(header::SET_COOKIE, cookie(cookie_of(&headers)))], Json(json!({"id": d.id, "name": d.name, "role": d.role}))).into_response())
}

async fn take_begin(State(s): State<Arc<Site>>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    let d = s.link.who(&headers)?;
    s.link.in_use();
    let mut takes = lock(&s.link.takes);
    takes.begin(&d, &id, s.link.now())?;
    Ok(Json(takes.status(&id, &d.id)?))
}

async fn take_status(State(s): State<Arc<Site>>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    let d = s.link.who(&headers)?;
    let status = lock(&s.link.takes).status(&id, &d.id)?;
    Ok(Json(status))
}

async fn piece(State(s): State<Arc<Site>>, headers: HeaderMap, Path((id, n)): Path<(String, u32)>, mut body: Body) -> Reply {
    let reply = receive(&s, &headers, &id, n, &mut body).await;
    // Answering while the phone still sends can lose the answer on the way. Read the rest first, within limits.
    if header_text(&headers, "content-length").parse().is_ok_and(|size: u64| size <= PIECE_BYTES) {
        let _ = timeout(Duration::from_secs(20), async { while let Some(Ok(_)) = body.frame().await {} }).await;
    }
    reply
}

async fn receive(s: &Site, headers: &HeaderMap, id: &str, n: u32, body: &mut Body) -> Reply {
    let d = s.link.who(headers)?;
    let hash = header_text(headers, "x-sha256").to_string();
    let size: u64 = header_text(headers, "content-length").parse().map_err(|_| Fail(StatusCode::LENGTH_REQUIRED, "The size of this piece is missing.".into()))?;
    let Some(path) = lock(&s.link.takes).expect(id, &d.id, n, &hash, size)? else {
        return Ok(Json(json!({"n": n, "repeated": true})));
    };
    let disk = |e: std::io::Error| Fail(StatusCode::INSUFFICIENT_STORAGE, format!("The piece could not be saved: {e}"));
    let _half = Scrap(path.clone());
    let mut file = tokio::fs::File::from_std(takes::create(&path, size, s.link.config.free).map_err(|e| Fail(StatusCode::INSUFFICIENT_STORAGE, e))?);
    let (mut digest, mut got) = (ring::digest::Context::new(&ring::digest::SHA256), 0u64);
    loop {
        let frame = match timeout(Duration::from_secs(20), body.frame()).await {
            Err(_) => return Err(Fail(StatusCode::REQUEST_TIMEOUT, "The piece stopped arriving.".into())),
            Ok(None) => break,
            Ok(Some(Err(_))) => return Err(bad("The piece was interrupted.")),
            Ok(Some(Ok(f))) => f,
        };
        let Ok(bytes) = frame.into_data() else { continue };
        got += bytes.len() as u64;
        if got > size {
            return Err(bad("The piece is larger than it said."));
        }
        // Revoked while sending: stop here.
        if lock(&s.link.devices).get(&d.id).is_none() {
            return Err(Fail(StatusCode::UNAUTHORIZED, "This device is not paired with the PC.".into()));
        }
        s.link.in_use();
        digest.update(&bytes);
        file.write_all(&bytes).await.map_err(disk)?;
    }
    file.flush().await.map_err(disk)?;
    file.sync_all().await.map_err(disk)?;
    drop(file.into_std().await);
    if got != size || !same(hex(digest.finish().as_ref()).as_bytes(), hash.as_bytes()) {
        return Err(Fail(StatusCode::UNPROCESSABLE_ENTITY, "The piece was damaged on the way. Send it again.".into()));
    }
    let new = lock(&s.link.takes).keep(id, &d.id, n, &hash, size, &path)?;
    Ok(Json(json!({"n": n, "repeated": !new})))
}

#[derive(Deserialize)]
struct Finish {
    pieces: Vec<String>,
    #[serde(default)]
    interrupted: bool,
    phone: Value,
}

async fn finish(State(s): State<Arc<Site>>, headers: HeaderMap, Path(id): Path<String>, Json(f): Json<Finish>) -> Reply {
    let d = s.link.who(&headers)?;
    let work = lock(&s.link.takes).finish(&id, &d.id, &f.pieces, f.interrupted)?;
    if let Some(work) = work {
        let (link, device) = (s.link.clone(), d.id.clone());
        let preview = lock(&link.previews).get(&d.id).cloned().unwrap_or_default();
        tokio::spawn(async move {
            let _turn = link.checking.acquire().await;
            let id = work.about.id.clone();
            let result = tokio::task::spawn_blocking(move || inspect::check(&work)).await.unwrap_or_else(|_| Err("Checking the recording failed.".into()));
            lock(&link.takes).finished(&id, result.map(|(file, cut)| Checked { file, cut, phone: f.phone, preview }));
            link.in_use();
            link.to_phone(&device, json!({"type": "result", "take": id}));
            link.changed();
        });
        s.link.changed();
    }
    Ok(Json(lock(&s.link.takes).status(&id, &d.id)?))
}

async fn live(State(s): State<Arc<Site>>, headers: HeaderMap, ws: WebSocketUpgrade) -> std::result::Result<Response, Fail> {
    let d = s.link.who(&headers)?;
    Ok(ws.max_message_size(MESSAGE_BYTES).max_frame_size(MESSAGE_BYTES).on_upgrade(move |ws| phone_live(s, d, ws)))
}

/// Read one message, answer pings, and give up on a side that went quiet.
enum Heard {
    Text(String),
    Quiet,
    Gone,
}

async fn hear(ws: &mut WebSocket) -> Heard {
    match ws.recv().await {
        Some(Ok(Message::Text(t))) => Heard::Text(t.to_string()),
        Some(Ok(Message::Ping(_) | Message::Pong(_))) => Heard::Quiet,
        _ => Heard::Gone,
    }
}

async fn say(ws: &mut WebSocket, m: Message) -> bool {
    matches!(timeout(Duration::from_secs(10), ws.send(m)).await, Ok(Ok(())))
}

async fn close(mut ws: WebSocket, code: u16, reason: &'static str) {
    if say(&mut ws, Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await {
        // Give the other side a moment to read why.
        let _ = timeout(Duration::from_secs(2), async { while !matches!(hear(&mut ws).await, Heard::Gone) {} }).await;
    }
}

async fn phone_live(s: Arc<Site>, d: Device, mut ws: WebSocket) {
    let link = s.link.clone();
    let (out, mut waiting) = mpsc::channel(256);
    let turn = link.turn.fetch_add(1, Ordering::Relaxed);
    {
        // Checked again under the lock: it could have been revoked during the handshake.
        let mut phones = lock(&link.phones);
        if lock(&link.devices).get(&d.id).is_none() || *s.stop.borrow() {
            return;
        }
        if let Some(old) = phones.insert(d.id.clone(), Phone { turn, out, stage: json!({"stage": "waiting"}) }) {
            let _ = old.out.try_send(Out::Close(4002, "opened somewhere else"));
        }
    }
    lock(&link.devices).saw(&d.id, link.now());
    link.changed();
    let mut stop = s.stop.clone();
    let mut beat = tokio::time::interval(Duration::from_secs(5));
    let mut quiet = 0;
    let end = loop {
        tokio::select! {
            _ = ended(&mut stop) => break Some((1001, "the PC stopped sharing")),
            _ = beat.tick() => {
                quiet += 1;
                if quiet > 4 || !say(&mut ws, Message::Ping(Default::default())).await { break None }
            }
            next = waiting.recv() => match next {
                Some(Out::Text(t)) => if !say(&mut ws, Message::Text(t.into())).await { break None },
                Some(Out::Close(code, why)) => break Some((code, why)),
                None => break Some(if *stop.borrow() { (1001, "the PC stopped sharing") } else { (4001, "revoked") }),
            },
            heard = hear(&mut ws) => {
                quiet = 0;
                match heard {
                    Heard::Quiet => {}
                    Heard::Gone => break None,
                    Heard::Text(t) => match phone_says(&link, &d.id, &t) {
                        Some(Some(answer)) => if !say(&mut ws, Message::Text(answer.into())).await { break None },
                        Some(None) => {}
                        None => break Some((1008, "unknown message")),
                    },
                }
            }
        }
    };
    {
        let mut phones = lock(&link.phones);
        if phones.get(&d.id).is_some_and(|p| p.turn == turn) {
            phones.remove(&d.id);
        }
    }
    link.changed();
    if let Some((code, why)) = end {
        close(ws, code, why).await;
    }
}

const STAGES: [&str; 9] = ["waiting", "ready", "sizes", "formats", "recording", "sending", "checking", "done", "problem"];

/// Only these messages exist. None means it was something else, and the link is closed.
fn phone_says(link: &Link, device: &str, text: &str) -> Option<Option<String>> {
    let m: Value = serde_json::from_str(text).ok()?;
    match m["type"].as_str()? {
        "ping" => Some(Some(json!({"type": "pong", "t": m["t"].as_f64()?}).to_string())),
        "signal" => {
            let _ = link.pc.send(json!({"type": "signal", "device": device, "data": signal(&m["data"])?}).to_string());
            Some(None)
        }
        "stage" => {
            let stage = m["stage"].as_str().filter(|s| STAGES.contains(s))?;
            if !["waiting", "ready", "done", "problem"].contains(&stage) {
                link.in_use();
            }
            let count = |k: &str| m[k].as_f64().filter(|n| (0. ..=1e6).contains(n)).unwrap_or(0.);
            let clean = json!({"stage": stage, "done": count("done"), "total": count("total"), "text": tidy(m["text"].as_str().unwrap_or(""), 160)});
            if let Some(p) = lock(&link.phones).get_mut(device) {
                if stage == "recording" && p.stage["stage"] != "recording" {
                    lock(&link.previews).remove(device);
                }
                p.stage = clean.clone();
            }
            let _ = link.pc.send(json!({"type": "stage", "device": device, "stage": clean}).to_string());
            Some(None)
        }
        _ => None,
    }
}

/// The browsers' own connection messages, rebuilt from the few fields they need.
fn signal(data: &Value) -> Option<Value> {
    let short = |v: &Value, most: usize| v.as_str().filter(|s| s.len() <= most).map(str::to_string);
    if data["want"] == true {
        return Some(json!({"want": true}));
    }
    if let Some(kind) = data["sdp"]["type"].as_str() {
        if !["offer", "answer"].contains(&kind) {
            return None;
        }
        return Some(json!({"sdp": {"type": kind, "sdp": short(&data["sdp"]["sdp"], 48 << 10)?}, "call": data["call"].as_u64()?}));
    }
    let c = data["ice"].as_object()?;
    let field = |k: &str| c.get(k).unwrap_or(&Value::Null).clone();
    Some(json!({"ice": {"candidate": short(&field("candidate"), 1024)?, "sdpMid": short(&field("sdpMid"), 64), "sdpMLineIndex": field("sdpMLineIndex").as_u64(),
        "usernameFragment": short(&field("usernameFragment"), 256)}, "call": data["call"].as_u64()?}))
}

// ---------------------------------------------------------------- the page for this PC

fn pc_routes(link: Arc<Link>) -> Router {
    Router::new()
        .route("/", get(|State(l): State<Arc<Link>>| async move {
            page(HTML, &format!("{POLICY}; connect-src 'self' ws://{}; font-src 'self'; media-src blob: mediastream:", l.pc_address), include_str!("../web/pc.html"))
        }))
        .route("/pc.js", file!(JS, "../web/pc.js"))
        .route("/page.css", file!(CSS, "../web/page.css"))
        .route("/pc.css", file!(CSS, "../web/pc.css"))
        .route("/Inter.woff2", file!("font/woff2", "../../../studio-ui/Inter.woff2"))
        .route("/pc/live", get(pc_live))
        .route("/pc/do", post(pc_do))
        .route("/pc/certificate", get(pc_certificate))
        .layer(DefaultBodyLimit::max(16 << 10))
        .layer(middleware::from_fn_with_state(link.clone(), |State(l): State<Arc<Link>>, r: Request, next: Next| async move {
            let (host, origin) = (header_text(r.headers(), "host"), header_text(r.headers(), "origin"));
            let here = l.pc_address.to_string();
            let needs_origin = r.method() != Method::GET || r.uri().path() == "/pc/live";
            if host != here || (needs_origin && origin != format!("http://{here}")) {
                return StatusCode::MISDIRECTED_REQUEST.into_response();
            }
            sealed(next.run(r).await)
        }))
        .with_state(link)
}

impl Link {
    fn has_key(&self, headers: &HeaderMap) -> std::result::Result<(), Fail> {
        if same(header_text(headers, "x-key").as_bytes(), self.key.as_bytes()) {
            Ok(())
        } else {
            Err(Fail(StatusCode::UNAUTHORIZED, "Open the camera test from its own window.".into()))
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Do {
    Share { ip: Ipv4Addr },
    Unshare,
    Code,
    Setup,
    Edit { id: String, name: String, role: String, #[serde(default)] system: String },
    Revoke { id: String },
    Forget,
    Results,
    Quit,
}

/// The squares of a QR code, row by row, as 0 and 1.
fn qr(text: &str) -> Result<Value> {
    let code = qrcode::QrCode::new(text).map_err(|e| format!("The code could not be drawn: {e}"))?;
    let bits: String = code.to_colors().iter().map(|c| if *c == qrcode::Color::Dark { '1' } else { '0' }).collect();
    Ok(json!({"width": code.width(), "bits": bits, "text": text}))
}

async fn pc_do(State(l): State<Arc<Link>>, headers: HeaderMap, Json(what): Json<Do>) -> Reply {
    l.has_key(&headers)?;
    let address = || {
        let ip = lock(&l.chosen).as_ref().map(|n| n.ip);
        ip.zip(l.ports()).map(|(ip, (http, https))| (ip, http, https)).ok_or_else(|| bad("Start sharing first."))
    };
    let done = match what {
        Do::Share { ip } => {
            tokio::task::spawn_blocking(inspect::tools).await.unwrap_or_else(|_| Err("FFmpeg could not be tried.".into())).map_err(bad)?;
            lock(&l.notice).clear();
            l.share(ip).await.map_err(bad)?;
            json!({})
        }
        Do::Unshare => {
            l.unshare();
            json!({})
        }
        Do::Setup => {
            let (ip, http, _) = address()?;
            json!({"qr": qr(&format!("http://{ip}:{http}/")).map_err(bad)?})
        }
        Do::Code => {
            let (ip, _, https) = address()?;
            let (code, expires) = lock(&l.codes).make(l.now());
            json!({"code": code, "expires": expires, "now": l.now(), "qr": qr(&format!("https://{ip}:{https}/#{code}")).map_err(bad)?})
        }
        Do::Edit { id, name, role, system } => {
            let d = lock(&l.devices).edit(&id, &name, &role, &system).map_err(bad)?;
            l.to_phone(&id, json!({"type": "you", "name": d.name, "role": d.role}));
            let added = if d.system.is_empty() { Ok(()) } else { lock(&l.takes).describe(&id, &d.system) };
            l.changed();
            added.map_err(bad)?;
            json!({})
        }
        Do::Revoke { id } => {
            l.revoke(&id).map_err(bad)?;
            json!({})
        }
        Do::Forget => {
            l.unshare();
            Authority::forget(&l.config.data).map_err(bad)?;
            // The PC may have been renamed since the last one was made.
            let host = windows::local_name();
            let made = Authority::open(&l.config.data, if l.config.loopback { Scope::loopback(host) } else { Scope::private(host) });
            *lock(&l.authority) = made;
            l.changed();
            json!({})
        }
        Do::Results => {
            let folder = lock(&l.takes).root().to_string_lossy().into_owned();
            windows::open(&folder).map_err(bad)?;
            json!({})
        }
        Do::Quit => {
            l.unshare();
            l.quit.store(true, Ordering::Relaxed);
            json!({})
        }
    };
    Ok(Json(done))
}

/// For sending the certificate another way, such as a cable.
async fn pc_certificate(State(l): State<Arc<Link>>, headers: HeaderMap) -> std::result::Result<Vec<u8>, Fail> {
    l.has_key(&headers)?;
    l.root().ok_or_else(|| bad("There is no certificate yet."))
}

async fn pc_live(State(l): State<Arc<Link>>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(MESSAGE_BYTES).max_frame_size(MESSAGE_BYTES).on_upgrade(move |ws| pc_link(l, ws))
}

async fn pc_link(l: Arc<Link>, mut ws: WebSocket) {
    // The key comes first, or nothing does.
    let first = timeout(Duration::from_secs(5), hear(&mut ws)).await;
    let known = matches!(&first, Ok(Heard::Text(t)) if serde_json::from_str::<Value>(t).ok().and_then(|v| v["key"].as_str().map(|k| same(k.as_bytes(), l.key.as_bytes()))) == Some(true));
    if !known {
        return close(ws, 4001, "wrong key").await;
    }
    l.pc_pages.fetch_add(1, Ordering::Relaxed);
    let mut news = l.pc.subscribe();
    let mut beat = tokio::time::interval(Duration::from_secs(5));
    let mut quiet = 0;
    let mut fine = say(&mut ws, Message::Text(l.state().to_string().into())).await;
    while fine {
        tokio::select! {
            _ = beat.tick() => {
                quiet += 1;
                fine = quiet <= 4 && say(&mut ws, Message::Ping(Default::default())).await;
            }
            next = news.recv() => fine = match next {
                Ok(t) => say(&mut ws, Message::Text(t.into())).await,
                // It fell behind. A fresh picture of everything replaces what it missed.
                Err(broadcast::error::RecvError::Lagged(_)) => say(&mut ws, Message::Text(l.state().to_string().into())).await,
                Err(_) => false,
            },
            heard = hear(&mut ws) => {
                quiet = 0;
                fine = match heard {
                    Heard::Quiet => true,
                    Heard::Gone => false,
                    Heard::Text(t) => { pc_says(&l, &t); true }
                };
            }
        }
    }
    l.in_use();
    l.pc_pages.fetch_sub(1, Ordering::Relaxed);
}

fn pc_says(l: &Link, text: &str) {
    let Ok(m) = serde_json::from_str::<Value>(text) else { return };
    let device = m["device"].as_str().unwrap_or("");
    match m["type"].as_str() {
        Some("signal") => {
            if let Some(data) = signal(&m["data"]) {
                l.to_phone(device, json!({"type": "signal", "data": data}));
            }
        }
        Some("preview") => {
            if lock(&l.phones).contains_key(device) {
                let seen = json!({"width": m["width"].as_f64(), "height": m["height"].as_f64(), "fps": m["fps"].as_f64(), "frames": m["frames"].as_f64(), "lost": m["lost"].as_f64()});
                lock(&l.previews).insert(device.into(), seen);
            }
        }
        _ => {}
    }
}
