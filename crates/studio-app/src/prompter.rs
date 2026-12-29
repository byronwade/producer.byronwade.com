//! The teleprompter that other screens open in a browser.
//!
//! This is a server of its own, with its own port and its own keys. Nothing on
//! it can reach a Studio operation: it serves the Cue pages, one shared script
//! and the place where that script is being read. Three keys open it. A reader
//! sees the script, an editor also changes it, and the host key only works in
//! Studio on this PC.
//!
//! The script changes by small splices. Every screen gets them in the same
//! order, so two people can type at once and all end with the same words. No
//! clock runs here. A screen is told where reading was at which moment, and
//! works out the present place itself.
use crate::{phase6, process_job::ProcessJob, productions, programs, security, StudioResult};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{sync_channel, SyncSender},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tungstenite::{
    handshake::derive_accept_key,
    protocol::{Role as Side, WebSocketConfig},
    Message, WebSocket,
};

/// A port that is the same tomorrow keeps a bookmarked screen working longer.
const PORT: u16 = 5188;
/// UTF-16 units, which is how a browser counts.
const MAX_TEXT: usize = 200_000;
const MAX_MESSAGE: usize = 2 * 1024 * 1024;
const MAX_WORKSPACE: usize = 8 * 1024 * 1024;
const SCREENS: usize = 48;
const SOCKETS: usize = 96;
const KEPT_CHANGES: usize = 500;
/// UTF-16 units of all changes that are kept for those who come back.
const KEPT_WORDS: usize = 4 * MAX_TEXT;
/// Studio saves and closes well within this. If it does not, people write on.
const HOLD: Duration = Duration::from_secs(15);
const MAX_DELAY: f64 = 120.0;
/// Screens say something every five seconds.
const SILENT: Duration = Duration::from_secs(20);
const TUNNEL_PATIENCE: Duration = Duration::from_secs(45);
const TUNNEL_NAME: &str = ".trycloudflare.com";

macro_rules! pages {
    ($($path:literal => $mime:literal),* $(,)?) => {
        &[$(($path, $mime, include_bytes!(concat!("../cue", $path)) as &[u8])),*]
    };
}
/// Made from `cue/` with `npm run build:producer`.
static PAGES: &[(&str, &str, &[u8])] = pages! {
    "/index.html" => "text/html; charset=utf-8",
    "/assets/cue.js" => "text/javascript; charset=utf-8",
    "/assets/cue.css" => "text/css; charset=utf-8",
    "/assets/manrope-latin-400-normal.woff2" => "font/woff2",
    "/assets/manrope-latin-500-normal.woff2" => "font/woff2",
    "/assets/manrope-latin-600-normal.woff2" => "font/woff2",
    "/assets/manrope-latin-700-normal.woff2" => "font/woff2",
    "/assets/manrope-latin-800-normal.woff2" => "font/woff2",
    "/cue.svg" => "image/svg+xml",
    "/icon-192.png" => "image/png",
    "/icon-512.png" => "image/png",
    "/manifest.webmanifest" => "application/manifest+json",
    "/voice-worklet.js" => "text/javascript; charset=utf-8",
};

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}
fn new_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone, Debug, PartialEq)]
struct Splice {
    at: usize,
    del: usize,
    ins: Vec<u16>,
}
/// `mine` was made without knowing `theirs`. Say the same thing in the text that
/// already has `theirs`. `rebase` in cue/src/liveText.ts must stay the same rule.
fn rebase(mine: &Splice, theirs: &Splice) -> Splice {
    let (from, to, added) = (theirs.at, theirs.at + theirs.del, theirs.ins.len());
    let start = match mine.at {
        s if s < from => s,
        s if s < to => from + added,
        s => s - theirs.del + added,
    };
    let end = match mine.at + mine.del {
        e if e <= from => e,
        // Words that someone typed inside the end of this range stay.
        e if e < to => if mine.at < from { from } else { from + added },
        e => e - theirs.del + added,
    };
    Splice { at: start, del: end.saturating_sub(start), ins: mine.ins.clone() }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Reader,
    Editor,
    Host,
}
impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Reader => "reader",
            Self::Editor => "editor",
            Self::Host => "host",
        }
    }
}

/// `pos` is a word number. Its fraction is the part of that word's time, with its pause.
#[derive(Clone)]
struct Play {
    seq: u64,
    pos: f64,
    at: f64,
    playing: bool,
    speed: f64,
    natural: bool,
    again: bool,
}
impl Play {
    fn json(&self) -> Value {
        json!({"seq":self.seq,"pos":self.pos,"at":self.at,"playing":self.playing,"speed":self.speed,"natural":self.natural,"loop":self.again})
    }
}

struct Person {
    role: Role,
    name: String,
    client: String,
    out: SyncSender<Arc<str>>,
    socket: TcpStream,
}
struct Room {
    script: String,
    title: String,
    text: Vec<u16>,
    /// Another script is another epoch. Changes to the one before are not for this one.
    epoch: u64,
    rev: u64,
    changes: VecDeque<Change>,
    /// The words in `changes`, counted.
    kept: usize,
    /// Until then, changes of other people wait: Studio is saving to turn this off.
    held: Option<Instant>,
    play: Play,
    delay: f64,
    network: bool,
    people: HashMap<u64, Person>,
    next: u64,
    /// The last change of every browser that is in the text already.
    seen: HashMap<String, u64>,
    reader: String,
    editor: String,
    host: String,
    unsaved: bool,
}
/// A change that is in the text, and which change of which browser it was.
struct Change {
    splice: Splice,
    client: String,
    n: u64,
}
impl Room {
    /// The host key only counts from Studio on this PC.
    fn role(&self, key: &str, here: bool) -> Option<Role> {
        if security::token_equal(key, &self.reader) {
            Some(Role::Reader)
        } else if security::token_equal(key, &self.editor) {
            Some(Role::Editor)
        } else if here && security::token_equal(key, &self.host) {
            Some(Role::Host)
        } else {
            None
        }
    }
    /// Every change since a browser lost its line, so that what was typed there
    /// meanwhile finds its place. Nothing when that is too long ago.
    fn missed(&self, epoch: u64, rev: u64, client: &str) -> Value {
        let behind = self.rev.checked_sub(rev).filter(|n| epoch == self.epoch && *n <= self.changes.len() as u64);
        let Some(behind) = behind else { return Value::Null };
        let since = self.changes.range(self.changes.len() - behind as usize..);
        if since.clone().map(|c| c.splice.ins.len()).sum::<usize>() > 2 * MAX_TEXT {
            return Value::Null;
        }
        since
            .map(|c| {
                let n = (!client.is_empty() && c.client == client).then_some(c.n);
                json!({"at":c.splice.at,"del":c.splice.del,"ins":String::from_utf16_lossy(&c.splice.ins),"n":n})
            })
            .collect()
    }
    fn doc(&self) -> Value {
        json!({"epoch":self.epoch,"rev":self.rev,"script":self.script,"title":self.title,"text":String::from_utf16_lossy(&self.text)})
    }
    fn saved(&self) -> Value {
        json!({"script":self.script,"title":self.title,"text":String::from_utf16_lossy(&self.text),"pos":if self.play.playing {0.0} else {self.play.pos},
            "speed":self.play.speed,"natural":self.play.natural,"loop":self.play.again,"delay":self.delay,"network":self.network})
    }
    fn restore(saved: &Value) -> Self {
        let text: Vec<u16> = saved["text"].as_str().unwrap_or("").encode_utf16().take(MAX_TEXT).collect();
        Self {
            script: short(&saved["script"], 80),
            title: short(&saved["title"], 100),
            text,
            // A screen from before a restart must not mistake this text for its own.
            epoch: now() as u64,
            rev: 0,
            changes: VecDeque::new(),
            kept: 0,
            held: None,
            play: Play {
                seq: 1,
                pos: number(&saved["pos"], 0.0, 1e6, 0.0),
                at: now(),
                playing: false,
                speed: number(&saved["speed"], 40.0, 300.0, 140.0),
                natural: saved["natural"] != false,
                again: saved["loop"] == true,
            },
            delay: number(&saved["delay"], 0.0, MAX_DELAY, 0.0),
            network: saved["network"] == true,
            people: HashMap::new(),
            next: 1,
            seen: HashMap::new(),
            reader: new_key(),
            editor: new_key(),
            host: new_key(),
            unsaved: false,
        }
    }
    fn tell(&mut self, id: u64, message: &Value) {
        if let Some(person) = self.people.get(&id) {
            deliver(person, &Arc::from(message.to_string()));
        }
    }
    /// Sent with the room locked, so that everyone hears everything in one order.
    fn tell_all(&mut self, message: &Value) {
        let text: Arc<str> = Arc::from(message.to_string());
        for person in self.people.values() {
            deliver(person, &text);
        }
    }
    fn who(&self) -> Value {
        let mut rows: Vec<_> = self.people.iter().filter(|(_, p)| p.role != Role::Host).collect();
        rows.sort_by_key(|(id, _)| **id);
        rows.iter().map(|(id, p)| json!({"id":id,"role":p.role.name(),"name":p.name})).collect()
    }
    fn tell_people(&mut self) {
        let message = json!({"t":"people","people":self.who()});
        self.tell_all(&message);
    }
    fn change(&mut self, epoch: u64, base: u64, change: Splice, client: &str, n: u64) -> Result<Splice, &'static str> {
        if epoch != self.epoch || base > self.rev || self.rev - base > self.changes.len() as u64 {
            return Err("old");
        }
        let behind = (self.rev - base) as usize;
        let change = self.changes.range(self.changes.len() - behind..).fold(change, |mine, theirs| rebase(&mine, &theirs.splice));
        let end = change.at.saturating_add(change.del);
        // Half of a character is not text.
        let splits = |at: usize| self.text.get(at).is_some_and(|c| (0xDC00..0xE000).contains(c)) && at > 0;
        if end > self.text.len() || splits(change.at) || splits(end) {
            return Err("place");
        }
        if self.text.len() - change.del + change.ins.len() > MAX_TEXT {
            return Err("long");
        }
        self.text.splice(change.at..end, change.ins.iter().copied());
        self.rev += 1;
        self.kept += change.ins.len();
        self.changes.push_back(Change { splice: change.clone(), client: client.into(), n });
        while self.changes.len() > KEPT_CHANGES || self.kept > KEPT_WORDS {
            let Some(old) = self.changes.pop_front() else { break };
            self.kept -= old.splice.ins.len();
        }
        self.unsaved = true;
        Ok(change)
    }
    /// Whoever writes while Studio saves is heard after that. Nothing is refused, and
    /// a change that was not heard is sent again when the teleprompter is back.
    fn waits(&self, id: u64, message: &Value) -> bool {
        self.held.is_some_and(|until| Instant::now() < until)
            && matches!(message["t"].as_str(), Some("op" | "title"))
            && self.people.get(&id).is_some_and(|p| p.role == Role::Editor)
    }
    /// End the visit of everyone who fits. The writer sends the last words, then closes.
    fn leave(&mut self, why: &str, which: impl Fn(&Person) -> bool) {
        let text: Arc<str> = Arc::from(json!({"t":"bye","why":why}).to_string());
        self.people.retain(|_, person| {
            let go = which(person);
            if go {
                deliver(person, &text);
            }
            !go
        });
    }
}
fn deliver(person: &Person, text: &Arc<str>) {
    // A screen that does not keep up joins again and gets the whole script.
    if person.out.try_send(text.clone()).is_err() {
        let _ = person.socket.shutdown(Shutdown::Both);
    }
}
fn number(value: &Value, low: f64, high: f64, otherwise: f64) -> f64 {
    value.as_f64().filter(|n| n.is_finite()).map_or(otherwise, |n| n.clamp(low, high))
}
fn short(value: &Value, most: usize) -> String {
    value.as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim().to_string()
}

enum Tunnel {
    Off,
    Starting { since: Instant, _job: Option<ProcessJob>, child: Child },
    On { host: String, _job: Option<ProcessJob>, child: Child },
    Failed(String),
}
impl Tunnel {
    fn close(&mut self) {
        if let Self::Starting { child, .. } | Self::On { child, .. } = self {
            let _ = child.kill();
            // Its job ends it too. Closing Producer never hangs on it.
            let end = Instant::now() + Duration::from_secs(2);
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
                thread::sleep(Duration::from_millis(5));
            }
        }
        *self = Self::Off;
    }
}
/// A page gets a ticket for the revision it opened. Its unload PUT can overtake
/// a normal save, and an older page can still be sending after a reload.
#[derive(Default)]
struct LibraryOrder {
    issued: u64,
    revision: u64,
    writer: u64,
    sequence: u64,
}
impl LibraryOrder {
    fn accepts(&self, page: u64, base: u64, sequence: u64) -> bool {
        if page == 0 || page > self.issued || sequence == 0 {
            return false;
        }
        if page == self.writer {
            sequence > self.sequence
        } else {
            page > self.writer && base == self.revision
        }
    }
}
struct Shared {
    room: Mutex<Room>,
    tunnel: Mutex<Tunnel>,
    /// Counts tunnels, so that the end of an old one is not taken for the end of this one.
    tunnels: AtomicUsize,
    sockets: AtomicUsize,
    folder: PathBuf,
    saving: Mutex<LibraryOrder>,
}
impl Shared {
    /// Whether the live script is on the disk as it is now.
    fn save(&self) -> bool {
        let _one = lock(&self.saving);
        self.save_live()
    }
    /// Called with the saving lock held, also when saving the library.
    fn save_live(&self) -> bool {
        let saved = {
            let mut room = lock(&self.room);
            if !std::mem::take(&mut room.unsaved) {
                return true;
            }
            room.saved()
        };
        let done = std::fs::create_dir_all(&self.folder)
            .and_then(|_| productions::replace(&self.folder.join("session.json"), saved.to_string().as_bytes()));
        if done.is_err() {
            lock(&self.room).unsaved = true;
        }
        done.is_ok()
    }
    fn hang_up(&self) {
        self.tunnels.fetch_add(1, Ordering::AcqRel);
        lock(&self.tunnel).close();
    }
    /// An internet link that never came is as good as closed.
    fn give_up_waiting(&self, patience: Duration) {
        let mut tunnel = lock(&self.tunnel);
        if matches!(&*tunnel, Tunnel::Starting { since, .. } if since.elapsed() > patience) {
            self.tunnels.fetch_add(1, Ordering::AcqRel);
            tunnel.close();
            *tunnel = Tunnel::Failed("The internet link did not open. Check your connection and try again.".into());
        }
    }
    fn tunnel_host(&self) -> Option<String> {
        match &*lock(&self.tunnel) {
            Tunnel::On { host, .. } => Some(host.clone()),
            _ => None,
        }
    }
}
struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    /// The way in for this network. Studio and the internet link never use it, so it
    /// opens and closes while they go on.
    wide: Option<Wide>,
}
struct Wide {
    stop: Arc<AtomicBool>,
    worker: JoinHandle<()>,
    address: IpAddr,
}
/// Windows gives visitors from this PC to the listener that names this PC, and
/// all others to the one that names no address.
fn wide_address() -> Option<IpAddr> {
    // No firewall asks about this one.
    if cfg!(test) {
        Some(Ipv4Addr::new(127, 0, 0, 2).into())
    } else if cfg!(windows) {
        Some(Ipv4Addr::UNSPECIFIED.into())
    } else {
        phase6::address_of_this_pc()
    }
}
struct Desk {
    shared: Arc<Shared>,
    running: Option<Running>,
    /// Screens that wait for the next start know this one, also when another has become free.
    last_port: Option<u16>,
}
#[derive(Clone)]
pub(crate) struct Prompter {
    folder: PathBuf,
    /// Made on first use. A Studio that never opens it reads and starts nothing.
    desk: Arc<Mutex<Option<Desk>>>,
}
impl Prompter {
    pub(crate) fn new(folder: PathBuf) -> Self {
        Self { folder, desk: Arc::default() }
    }
    pub(crate) fn request(&self, args: &Value) -> StudioResult<Value> {
        let mut desk = lock(&self.desk);
        let action = args["action"].as_str().unwrap_or("");
        if desk.is_none() {
            if matches!(action, "status" | "stop" | "hold" | "release" | "keep") {
                return Ok(json!({"on":false}));
            }
            let saved = std::fs::read(self.folder.join("session.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
            *desk = Some(Desk {
                shared: Arc::new(Shared {
                    room: Mutex::new(Room::restore(&saved)),
                    tunnel: Mutex::new(Tunnel::Off),
                    tunnels: AtomicUsize::new(0),
                    sockets: AtomicUsize::new(0),
                    folder: self.folder.clone(),
                    saving: Mutex::default(),
                }),
                running: None,
                last_port: None,
            });
        }
        let desk = desk.as_mut().ok_or("The teleprompter is unavailable.")?;
        match action {
            "status" => desk.follow_network(),
            "start" => {
                desk.start()?;
                let asked = args["network"].as_bool();
                let network = asked.unwrap_or_else(|| lock(&desk.shared.room).network);
                let opened = desk.share_here(network);
                // It is on in any case. Only who asked for the network hears that it failed.
                if asked.is_some() {
                    opened?;
                }
            }
            "stop" => {
                let saved = desk.stop();
                let mut status = desk.status();
                status["unsaved"] = json!(!saved);
                return Ok(status);
            }
            // Turning off begins here: hold what others write, save, and then stop.
            "hold" if desk.running.is_some() => {
                let mark = {
                    let mut room = lock(&desk.shared.room);
                    room.held = Some(Instant::now() + HOLD);
                    json!({"epoch":room.epoch,"rev":room.rev})
                };
                let mut status = desk.status();
                status["mark"] = mark;
                return Ok(status);
            }
            "hold" => {}
            "release" => lock(&desk.shared.room).held = None,
            "keep" => {
                if !desk.shared.save() {
                    return Err("The live script could not be saved on this PC.".into());
                }
            }
            "internet" => {
                if args["on"] == true {
                    let port = desk.running.as_ref().ok_or("Turn on the teleprompter first.")?.port;
                    open_tunnel(&desk.shared, port)?;
                } else {
                    desk.shared.hang_up();
                }
            }
            "new_links" => {
                let mut room = lock(&desk.shared.room);
                (room.reader, room.editor) = (new_key(), new_key());
                room.leave("links", |p| p.role != Role::Host);
                room.tell_people();
            }
            "delay" => {
                let seconds = args["seconds"].as_f64().filter(|s| (0.0..=MAX_DELAY).contains(s)).ok_or("Choose a delay up to two minutes.")?;
                let mut room = lock(&desk.shared.room);
                room.delay = seconds;
                room.unsaved = true;
                room.tell_all(&json!({"t":"delay","delay":seconds}));
            }
            "qr" => return desk.square(args),
            "open" => {
                let status = desk.status();
                let link = status["reader"]["here"].as_str().ok_or("Turn on the teleprompter first.")?;
                crate::resources::own_page(link)?;
            }
            _ => return Err("Unknown teleprompter action.".into()),
        }
        Ok(desk.status())
    }
    /// Before the window goes: the last words are on the disk, or Producer stays open.
    /// It goes on when that fails, also when it was turned off with unsaved words before.
    pub(crate) fn finish(&self) -> StudioResult<()> {
        const NOT: &str = "The last changes to your teleprompter script could not be saved on this PC.";
        let mut desk = lock(&self.desk);
        let Some(desk) = desk.as_mut() else { return Ok(()) };
        if desk.running.is_some() {
            lock(&desk.shared.room).held = Some(Instant::now() + HOLD);
        }
        if !desk.shared.save() {
            lock(&desk.shared.room).held = None;
            return Err(NOT.into());
        }
        if desk.stop() { Ok(()) } else { Err(NOT.into()) }
    }
    pub(crate) fn shutdown(&self) {
        if let Some(desk) = lock(&self.desk).as_mut() {
            desk.stop();
        }
    }
}
/// Windows lets two programs listen at one port when they name different addresses.
/// Somebody else's page would then be hidden behind the script.
fn answered(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(120)).is_ok()
}
/// Wait for a thread, but not for ever: whoever asks holds up all of Studio.
/// One that is left behind ends by itself at its next turn.
fn finish(worker: JoinHandle<()>, patience: Duration, wake: impl Fn()) -> bool {
    let end = Instant::now() + patience;
    while !worker.is_finished() {
        if Instant::now() >= end {
            return false;
        }
        worker.thread().unpark();
        wake();
        thread::sleep(Duration::from_millis(5));
    }
    worker.join().is_ok()
}
impl Desk {
    fn start(&mut self) -> StudioResult<()> {
        if self.running.is_some() {
            return Ok(());
        }
        let listener = self
            .last_port
            .into_iter()
            .chain(PORT..PORT + 10)
            .filter(|port| !answered(*port))
            .chain([0])
            .find_map(|port| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok())
            .ok_or("The teleprompter could not open a port on this PC.")?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, ended) = (self.shared.clone(), stop.clone());
        let door = thread::Builder::new()
            .name("prompter".into())
            .spawn(move || accept(&listener, &shared, &ended))
            .map_err(|e| e.to_string())?;
        let (shared, ended) = (self.shared.clone(), stop.clone());
        let keeper = thread::Builder::new()
            .name("prompter-save".into())
            .spawn(move || {
                while !ended.load(Ordering::Acquire) {
                    thread::park_timeout(Duration::from_secs(2));
                    shared.save();
                    shared.give_up_waiting(TUNNEL_PATIENCE);
                }
            })
            .map_err(|e| e.to_string());
        self.running = Some(Running { port, stop, workers: vec![door], wide: None });
        self.last_port = Some(port);
        match keeper {
            Ok(keeper) => {
                if let Some(running) = &mut self.running {
                    running.workers.push(keeper);
                }
                Ok(())
            }
            Err(error) => {
                self.stop();
                Err(error)
            }
        }
    }
    fn share_here(&mut self, network: bool) -> StudioResult<()> {
        let opened = if network {
            self.open_wide()
        } else {
            self.close_wide();
            Ok(())
        };
        let network = network && opened.is_ok();
        let mut room = lock(&self.shared.room);
        room.unsaved |= room.network != network;
        room.network = network;
        opened
    }
    fn open_wide(&mut self) -> StudioResult<()> {
        const NOT: &str = "Producer could not share the teleprompter on this network.";
        let address = wide_address().ok_or(NOT)?;
        if self.running.as_ref().and_then(|r| r.wide.as_ref()).is_some_and(|w| w.address == address) {
            return Ok(());
        }
        // This PC may have another address than before.
        self.close_wide();
        let running = self.running.as_mut().ok_or(NOT)?;
        let listener = TcpListener::bind((address, running.port)).map_err(|_| NOT)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, ended) = (self.shared.clone(), stop.clone());
        let worker = thread::Builder::new()
            .name("prompter-network".into())
            .spawn(move || accept(&listener, &shared, &ended))
            .map_err(|e| e.to_string())?;
        running.wide = Some(Wide { stop, worker, address });
        Ok(())
    }
    /// This PC may have joined another network, or none. An old link must not stay on show.
    fn follow_network(&mut self) {
        if self.running.is_none() || !lock(&self.shared.room).network {
            return;
        }
        if wide_address().is_none() {
            self.close_wide();
        } else {
            // Without it there is no link to show, and the next look tries again.
            let _ = self.open_wide();
        }
    }
    /// Everyone who came over the network leaves. The others notice nothing.
    fn close_wide(&mut self) {
        let Some((port, wide)) = self.running.as_mut().and_then(|r| Some((r.port, r.wide.take()?))) else { return };
        wide.stop.store(true, Ordering::Release);
        {
            let mut room = lock(&self.shared.room);
            room.leave("moved", |p| p.socket.local_addr().map_or(true, |a| a.ip() != Ipv4Addr::LOCALHOST));
            room.tell_people();
        }
        // The other listener answers at 127.0.0.1. Every other 127 address leads to this one.
        let address = if wide.address.is_unspecified() { Ipv4Addr::new(127, 0, 0, 2).into() } else { wide.address };
        finish(wide.worker, Duration::from_secs(2), || {
            drop(TcpStream::connect_timeout(&SocketAddr::from((address, port)), Duration::from_millis(200)))
        });
    }
    fn stop_serving(&mut self, why: &str) {
        self.close_wide();
        let Some(running) = self.running.take() else { return };
        running.stop.store(true, Ordering::Release);
        {
            let mut room = lock(&self.shared.room);
            room.leave(why, |_| true);
            room.held = None;
        }
        // The listener waits for a visitor. This is the last one.
        let visit = || drop(TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, running.port)), Duration::from_millis(200)));
        for worker in running.workers {
            finish(worker, Duration::from_secs(2), visit);
        }
    }
    /// Whether the script as it was at the end is saved. If not, it is still here for the next start.
    fn stop(&mut self) -> bool {
        self.shared.hang_up();
        self.stop_serving("off");
        {
            // Nobody sees it, so it does not go on. It waits where the script begins.
            let mut room = lock(&self.shared.room);
            if room.play.playing {
                room.play = Play { seq: room.play.seq + 1, pos: 0.0, at: now(), playing: false, ..room.play.clone() };
                room.unsaved = true;
            }
        }
        self.shared.save()
    }
    /// Where a screen can open it: this PC, this network, the internet.
    fn bases(&self) -> [Option<String>; 3] {
        let Some(running) = &self.running else { return [None, None, None] };
        let port = running.port;
        let line = running.wide.as_ref().and_then(|w| if w.address.is_unspecified() { phase6::address_of_this_pc() } else { Some(w.address) });
        [
            Some(format!("http://127.0.0.1:{port}")),
            line.map(|ip| format!("http://{ip}:{port}")),
            self.shared.tunnel_host().map(|host| format!("https://{host}")),
        ]
    }
    fn link(&self, who: &str, place: &str) -> Option<String> {
        let [here, network, internet] = self.bases();
        let base = match place {
            "network" => network,
            "internet" => internet,
            _ => here,
        }?;
        let room = lock(&self.shared.room);
        let key = if who == "editor" { &room.editor } else { &room.reader };
        // A browser does not send what follows # when it opens the page. The page then
        // sends it to ask for the script.
        Some(format!("{base}/#{key}"))
    }
    fn square(&self, args: &Value) -> StudioResult<Value> {
        let link = self
            .link(args["who"].as_str().unwrap_or(""), args["place"].as_str().unwrap_or(""))
            .ok_or("That link is not open.")?;
        let code = qrcode::QrCode::with_error_correction_level(link.as_bytes(), qrcode::EcLevel::M).map_err(|_| "This link does not fit in a code.")?;
        let rows: String = code.to_colors().iter().map(|c| c.select('1', '0')).collect();
        Ok(json!({"link":link,"width":code.width(),"cells":rows}))
    }
    fn status(&self) -> Value {
        self.shared.give_up_waiting(TUNNEL_PATIENCE);
        let (internet, problem) = match &*lock(&self.shared.tunnel) {
            Tunnel::Off => ("off", None),
            Tunnel::Starting { .. } => ("starting", None),
            Tunnel::On { .. } => ("on", None),
            Tunnel::Failed(why) => ("failed", Some(why.clone())),
        };
        let bases = self.bases();
        let room = lock(&self.shared.room);
        let links = |key: &str| {
            let [here, network, internet] = bases.each_ref().map(|base| base.as_ref().map(|b| format!("{b}/#{key}")));
            json!({"here":here,"network":network,"internet":internet})
        };
        json!({
            "on":self.running.is_some(), "network":room.network, "delay":room.delay,
            "title":room.title, "playing":room.play.playing, "people":room.who(),
            "internet":{"state":internet,"problem":problem,"installed":programs::find("cloudflared").is_absolute()},
            "studio":links(&room.host)["here"], "reader":links(&room.reader), "editor":links(&room.editor),
        })
    }
}

fn open_tunnel(shared: &Arc<Shared>, port: u16) -> StudioResult<()> {
    if matches!(&*lock(&shared.tunnel), Tunnel::Starting { .. } | Tunnel::On { .. }) {
        return Ok(());
    }
    let program = programs::find("cloudflared");
    if !program.is_absolute() {
        return Err("Internet links need the free cloudflared program from Cloudflare. Install it, then turn this on again.".into());
    }
    // A settings file of the person's own tunnels would send this one elsewhere.
    std::fs::create_dir_all(&shared.folder).map_err(|e| e.to_string())?;
    let settings = shared.folder.join("tunnel.yml");
    std::fs::write(&settings, "no-autoupdate: true\n").map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command
        .args(["tunnel", "--no-autoupdate", "--config"])
        .arg(&settings)
        .args(["--url", &format!("http://127.0.0.1:{port}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().to_ascii_uppercase().starts_with("TUNNEL_") {
            command.env_remove(name);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let (mut child, job) = ProcessJob::spawn(&mut command, "The internet link could not start.")?;
    let words = child.stderr.take().ok_or("The internet link could not start.")?;
    let turn = shared.tunnels.fetch_add(1, Ordering::AcqRel) + 1;
    *lock(&shared.tunnel) = Tunnel::Starting { since: Instant::now(), _job: Some(job), child };
    let owner = shared;
    let shared = shared.clone();
    let listening = thread::Builder::new()
        .name("prompter-link".into())
        .spawn(move || {
            let mut host = None;
            for line in BufReader::new(words).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                host = host.or_else(|| tunnel_name(&line));
                if !line.contains("Registered tunnel connection") {
                    continue;
                }
                let mut tunnel = lock(&shared.tunnel);
                if shared.tunnels.load(Ordering::Acquire) != turn {
                    return;
                }
                if let (Some(host), Tunnel::Starting { .. }) = (&host, &*tunnel) {
                    if let Tunnel::Starting { _job, child, .. } = std::mem::replace(&mut *tunnel, Tunnel::Off) {
                        *tunnel = Tunnel::On { host: host.clone(), _job, child };
                    }
                }
            }
            let mut tunnel = lock(&shared.tunnel);
            if shared.tunnels.load(Ordering::Acquire) == turn {
                tunnel.close();
                *tunnel = Tunnel::Failed("The internet link closed. Turn it on again for a new link.".into());
            }
        });
    // Nobody would hear what the program says, or notice its end.
    if let Err(error) = listening {
        owner.hang_up();
        return Err(error.to_string());
    }
    Ok(())
}
fn tunnel_name(line: &str) -> Option<String> {
    let name = line.split("https://").nth(1)?.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.')).next()?;
    (name.ends_with(TUNNEL_NAME) && name != "api.trycloudflare.com").then(|| name.to_string())
}

struct Seat(Arc<Shared>);
impl Drop for Seat {
    fn drop(&mut self) {
        self.0.sockets.fetch_sub(1, Ordering::AcqRel);
    }
}
fn accept(listener: &TcpListener, shared: &Arc<Shared>, stop: &Arc<AtomicBool>) {
    for stream in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(stream) = stream else {
            thread::sleep(Duration::from_millis(20));
            continue;
        };
        if shared.sockets.fetch_add(1, Ordering::AcqRel) >= SOCKETS {
            shared.sockets.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let (seat, stop) = (Seat(shared.clone()), stop.clone());
        let _ = thread::Builder::new().name("prompter-page".into()).spawn(move || {
            let _ = serve(stream, &seat.0, &stop);
        });
    }
}

struct Asked<'a> {
    head: &'a str,
    host: &'a str,
    /// From a program on this PC, by the address of this PC. The internet link also
    /// comes from here, but with its own name.
    here: bool,
}
fn answer(mut stream: &TcpStream, asked: Option<&Asked>, status: &str, mime: &str, more: &str, body: &[u8]) -> std::io::Result<()> {
    let host = asked.map_or("", |a| a.host);
    let frames = if asked.is_some_and(|a| a.here) {
        "tauri://localhost http://tauri.localhost https://tauri.localhost http://127.0.0.1:*"
    } else {
        "'none'"
    };
    let live = if host.is_empty() { String::new() } else { format!(" ws://{host} wss://{host}") };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n{more}X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Robots-Tag: noindex\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; manifest-src 'self'; connect-src 'self'{live}; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors {frames}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !asked.is_some_and(|a| a.head.starts_with("HEAD ")) {
        stream.write_all(body)?;
    }
    stream.flush()
}
fn say(stream: &TcpStream, asked: &Asked, status: &str, body: &Value) -> std::io::Result<()> {
    answer(stream, Some(asked), status, "application/json", "Cache-Control: no-store\r\n", body.to_string().as_bytes())
}
fn serve(stream: TcpStream, shared: &Arc<Shared>, stop: &AtomicBool) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(8)))?;
    let (mut bytes, mut part, start) = (Vec::with_capacity(2048), [0u8; 4096], Instant::now());
    let body = loop {
        if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if bytes.len() > 16_384 || start.elapsed() > Duration::from_secs(6) {
            return answer(&stream, None, "431 Request Header Fields Too Large", "text/plain", "", b"");
        }
        match (&stream).read(&mut part)? {
            0 => return Ok(()),
            n => bytes.extend_from_slice(&part[..n]),
        }
    };
    let rest = bytes.split_off(body);
    let head = String::from_utf8_lossy(&bytes);
    let field = |name: &str| security::header(&head, name).ok().flatten().unwrap_or("");
    let host = field("host");
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let own = matches!(name, "127.0.0.1" | "localhost");
    let this = stream.local_addr()?;
    // A page of another site can give its own name this address. It then asks for that name.
    if !(own || name == this.ip().to_string() || shared.tunnel_host().is_some_and(|t| t == host)) {
        return answer(&stream, None, "403 Forbidden", "text/plain", "", b"Open the link from Producer.");
    }
    let asked = Asked { head: &head, host, here: own && stream.peer_addr()?.ip().is_loopback() };
    let origin = field("origin");
    if !origin.is_empty() && origin.split_once("://").map(|(_, from)| from) != Some(host) {
        return answer(&stream, Some(&asked), "403 Forbidden", "text/plain", "", b"");
    }
    let mut first = head.split_whitespace();
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let value = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).unwrap_or("");
    let role = |key: &str| lock(&shared.room).role(key, asked.here);
    if path == "/api/workspace" {
        if role(field("x-cue-key")) != Some(Role::Host) {
            return say(&stream, &asked, "401 Unauthorized", &json!({}));
        }
        return workspace(&stream, &asked, method, field("content-length"), rest, shared);
    }
    if !matches!(method, "GET" | "HEAD") {
        return answer(&stream, Some(&asked), "405 Method Not Allowed", "text/plain", "", b"");
    }
    match path {
        "/api/network" => say(&stream, &asked, "200 OK", &json!({"name":"Producer","urls":[],"localSpeech":{"available":false}})),
        "/api/session" => match role(value("k")) {
            Some(role) => say(&stream, &asked, "200 OK", &json!({"role":role.name()})),
            None => say(&stream, &asked, "404 Not Found", &json!({"role":null})),
        },
        "/live" => {
            if role(value("k")).is_none() {
                return say(&stream, &asked, "401 Unauthorized", &json!({}));
            }
            let key = field("sec-websocket-key");
            // A browser always names the page that opens a socket. A page without a name gets none.
            if key.is_empty() || origin.is_empty() || !field("upgrade").eq_ignore_ascii_case("websocket") || field("sec-websocket-version") != "13" {
                return answer(&stream, Some(&asked), "400 Bad Request", "text/plain", "", b"");
            }
            let accept = derive_accept_key(key.as_bytes());
            (&stream).write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes())?;
            let client: String = value("c").chars().filter(char::is_ascii_alphanumeric).take(40).collect();
            let known = value("e").parse().ok().zip(value("r").parse().ok());
            let visit = Visit { key: value("k").into(), here: asked.here, client, known };
            converse(stream, rest, visit, shared, stop)
        }
        _ => {
            let path = if path == "/" { "/index.html" } else { path };
            let Some(at) = PAGES.iter().position(|(p, ..)| *p == path) else {
                return answer(&stream, Some(&asked), "404 Not Found", "text/plain", "", b"Not found");
            };
            let (_, mime, body) = PAGES[at];
            static TAGS: [OnceLock<String>; 32] = [const { OnceLock::new() }; 32];
            let tag = TAGS[at].get_or_init(|| Sha256::digest(body)[..12].iter().map(|b| format!("{b:02x}")).collect());
            let more = format!("ETag: \"{tag}\"\r\nCache-Control: no-cache\r\n");
            if field("if-none-match").contains(tag.as_str()) {
                return answer(&stream, Some(&asked), "304 Not Modified", mime, &more, b"");
            }
            answer(&stream, Some(&asked), "200 OK", mime, &more, body)
        }
    }
}
fn write_stamp(head: &str) -> Option<(u64, u64, u64)> {
    let stamp = security::header(head, "x-cue-write").ok()??;
    let (page, rest) = stamp.split_once(':')?;
    let (base, sequence) = rest.split_once(':')?;
    Some((page.parse().ok()?, base.parse().ok()?, sequence.parse().ok()?))
}
/// The script library of the Studio page. A browser would lose it with another port.
fn workspace(stream: &TcpStream, asked: &Asked, method: &str, length: &str, mut body: Vec<u8>, shared: &Shared) -> std::io::Result<()> {
    let file = shared.folder.join("scripts.json");
    match method {
        "GET" => {
            let mut order = lock(&shared.saving);
            let saved = match std::fs::read(&file) {
                Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|_| ()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
                Err(_) => Err(()),
            };
            order.issued += 1;
            let ticket = format!("{}:{}", order.issued, order.revision);
            drop(order);
            match saved {
                Ok(saved) => say(stream, asked, "200 OK", &json!({"workspace":saved,"ticket":ticket})),
                Err(()) => say(stream, asked, "500 Internal Server Error", &json!({"error":"Your scripts could not be read. They are still on this PC."})),
            }
        }
        "PUT" => {
            let Some(length) = length.parse::<usize>().ok().filter(|n| *n <= MAX_WORKSPACE) else {
                return say(stream, asked, "413 Payload Too Large", &json!({"error":"The script library is full."}));
            };
            let start = Instant::now();
            let mut part = vec![0; 65_536];
            while body.len() < length && start.elapsed() < Duration::from_secs(10) {
                match { stream }.read(&mut part)? {
                    0 => break,
                    n => body.extend_from_slice(&part[..n]),
                }
            }
            let good = body.len() == length && serde_json::from_slice::<Value>(&body).is_ok_and(|v| v["scripts"].is_array());
            if !good {
                return say(stream, asked, "400 Bad Request", &json!({"error":"The scripts did not arrive whole."}));
            }
            let Some((page, base, sequence)) = write_stamp(asked.head) else {
                return say(stream, asked, "400 Bad Request", &json!({"error":"Reopen the teleprompter to save scripts."}));
            };
            let mut order = lock(&shared.saving);
            if !order.accepts(page, base, sequence) {
                drop(order);
                return say(stream, asked, "409 Conflict", &json!({"error":"The library has a newer save. Copy your edits before reopening the teleprompter."}));
            }
            // The live script first. After a restart it is written over the one in the
            // library, so it must never be the older of the two.
            let saved = shared.save_live() && std::fs::create_dir_all(&shared.folder).and_then(|_| productions::replace(&file, &body)).is_ok();
            if saved {
                order.writer = page;
                order.sequence = sequence;
                order.revision += 1;
            }
            drop(order);
            if saved {
                say(stream, asked, "200 OK", &json!({"saved":true}))
            } else {
                say(stream, asked, "500 Internal Server Error", &json!({"error":"Your scripts could not be saved."}))
            }
        }
        _ => answer(stream, Some(asked), "405 Method Not Allowed", "text/plain", "", b""),
    }
}

/// One socket for two threads. Every message goes out whole: the library's own
/// replies to a ping or a goodbye never land inside a message of ours.
struct Wire {
    stream: TcpStream,
    turn: Arc<Mutex<()>>,
}
impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stream.read(buf)
    }
}
impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _turn = lock(&self.turn);
        self.stream.write_all(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}
struct Visit {
    key: String,
    here: bool,
    client: String,
    /// The script and the change that the browser had when it lost its line.
    known: Option<(u64, u64)>,
}
/// The key counts at this moment: links can end while someone is at the door.
fn admit(room: &mut Room, visit: &Visit, out: SyncSender<Arc<str>>, socket: TcpStream) -> Option<u64> {
    let role = room.role(&visit.key, visit.here)?;
    let client = &visit.client;
    // The same browser that lost its line. Its old visit must not speak after this.
    if !client.is_empty() {
        room.leave("again", |p| p.client == *client);
    }
    if room.people.len() >= SCREENS {
        return None;
    }
    let id = room.next;
    room.next += 1;
    let missed = visit.known.map_or(Value::Null, |(epoch, rev)| room.missed(epoch, rev, client));
    room.people.insert(id, Person { role, name: String::new(), client: client.clone(), out, socket });
    let hello = json!({"t":"hello","id":id,"role":role.name(),"now":now(),"missed":missed,"doc":room.doc(),"play":room.play.json(),"delay":room.delay,"people":room.who()});
    room.tell(id, &hello);
    room.tell_people();
    Some(id)
}
fn converse(stream: TcpStream, rest: Vec<u8>, visit: Visit, shared: &Arc<Shared>, stop: &AtomicBool) -> std::io::Result<()> {
    stream.set_read_timeout(Some(SILENT))?;
    let turn = Arc::new(Mutex::new(()));
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let writing = Wire { stream: stream.try_clone()?, turn: turn.clone() };
    let end = stream.try_clone()?;
    let (out, news) = sync_channel::<Arc<str>>(512);
    let writer = thread::Builder::new().name("prompter-screen".into()).spawn(move || {
        let mut socket = WebSocket::from_raw_socket(writing, Side::Server, Some(config));
        for text in news {
            if socket.send(Message::text(&*text)).is_err() {
                break;
            }
        }
        let _ = end.shutdown(Shutdown::Both);
    })?;
    // Whoever does not get in lets go of `out` here, and that ends the writer.
    let socket = stream.try_clone()?;
    let joined = {
        let mut room = lock(&shared.room);
        if stop.load(Ordering::Acquire) {
            drop(out);
            None
        } else {
            admit(&mut room, &visit, out, socket)
        }
    };
    if let Some(id) = joined {
        let mut socket = WebSocket::from_partially_read(Wire { stream: stream.try_clone()?, turn }, rest, Side::Server, Some(config));
        let (mut second, mut count) = (Instant::now(), 0);
        while let Ok(message) = socket.read() {
            if second.elapsed() > Duration::from_secs(1) {
                (second, count) = (Instant::now(), 0);
            }
            count += 1;
            if count > 240 {
                break;
            }
            let Message::Text(text) = message else { continue };
            let Ok(message) = serde_json::from_str::<Value>(&text) else { break };
            let goes_on = loop {
                let mut room = lock(&shared.room);
                if !room.waits(id, &message) {
                    break hear(&mut room, id, &message);
                }
                drop(room);
                thread::sleep(Duration::from_millis(40));
            };
            if !goes_on {
                break;
            }
        }
        let mut room = lock(&shared.room);
        if room.people.remove(&id).is_some() {
            room.tell_people();
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
    // Whoever was asked to leave still hears why. The writer closes after that.
    let _ = writer.join();
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
}
/// False ends the visit.
fn hear(room: &mut Room, id: u64, message: &Value) -> bool {
    let Some((role, client)) = room.people.get(&id).map(|p| (p.role, p.client.clone())) else { return false };
    let kind = message["t"].as_str().unwrap_or("");
    let time = now();
    match kind {
        "ping" => {
            room.tell(id, &json!({"t":"pong","c":message["c"],"now":time}));
            return true;
        }
        "name" => {
            let name = short(&message["name"], 40);
            if let Some(person) = room.people.get_mut(&id) {
                person.name = name;
            }
            room.tell_people();
            return true;
        }
        _ => {}
    }
    if role == Role::Reader {
        return true;
    }
    match kind {
        "op" => {
            let whole = |name: &str| message[name].as_u64();
            let (Some(n), Some(epoch), Some(base), Some(at), Some(del), Some(ins)) =
                (whole("n"), whole("epoch"), whole("base"), whole("at"), whole("del"), message["ins"].as_str())
            else {
                return false;
            };
            // Every change gets an answer. A browser sends nothing more until it has one.
            let done = if room.seen.get(&client).is_some_and(|seen| *seen >= n) {
                Err("twice")
            } else if at.max(del) > 2 * MAX_TEXT as u64 {
                Err("place")
            } else {
                room.change(epoch, base, Splice { at: at as usize, del: del as usize, ins: ins.encode_utf16().collect() }, &client, n)
            };
            match done {
                Ok(done) => {
                    if room.seen.len() > 1000 {
                        room.seen.clear();
                    }
                    room.seen.insert(client, n);
                    let message = json!({"t":"op","rev":room.rev,"who":id,"n":n,"at":done.at,"del":done.del,"ins":String::from_utf16_lossy(&done.ins),"now":time});
                    room.tell_all(&message);
                }
                Err(why) => {
                    let message = json!({"t":"doc","refused":why,"n":n,"doc":room.doc(),"play":room.play.json(),"now":time});
                    room.tell(id, &message);
                }
            }
        }
        "play" => {
            room.play = Play {
                seq: room.play.seq + 1,
                pos: number(&message["pos"], 0.0, 1e6, room.play.pos),
                // A countdown begins in the future. A clock that is far off counts as now.
                at: message["at"].as_f64().filter(|at| (time - 5_000.0..time + 15_000.0).contains(at)).unwrap_or(time),
                playing: message["playing"] == true,
                speed: number(&message["speed"], 40.0, 300.0, room.play.speed),
                natural: message["natural"] != false,
                again: message["loop"] == true,
            };
            room.unsaved = true;
            let message = json!({"t":"play","play":room.play.json(),"who":id,"n":message["n"],"now":time});
            room.tell_all(&message);
        }
        // Whoever changed the script says where reading was in the new text. Every screen
        // worked that out already. This is for the ones that come later.
        "anchor" => {
            if message["rev"].as_u64() == Some(room.rev) && message["epoch"].as_u64() == Some(room.epoch) && message["seq"].as_u64() == Some(room.play.seq) {
                room.play.pos = number(&message["pos"], 0.0, 1e6, room.play.pos);
                room.play.at = message["at"].as_f64().filter(|at| (time - 15_000.0..time + 15_000.0).contains(at)).unwrap_or(room.play.at);
                // It came to the end of the script. Every screen sees that by itself.
                room.play.playing &= message["playing"] != false;
            }
        }
        // A name for the script before this one is not for this one.
        "title" if message["epoch"].as_u64() == Some(room.epoch) => {
            room.title = short(&message["title"], 100);
            room.unsaved = true;
            let message = json!({"t":"title","title":room.title,"who":id,"n":message["n"],"now":time});
            room.tell_all(&message);
        }
        "load" if role == Role::Host => {
            let text: Vec<u16> = message["text"].as_str().unwrap_or("").encode_utf16().collect();
            if text.len() > MAX_TEXT {
                return true;
            }
            (room.script, room.title, room.text) = (short(&message["script"], 80), short(&message["title"], 100), text);
            room.epoch += 1;
            room.rev = 0;
            room.changes.clear();
            room.kept = 0;
            room.play = Play { seq: room.play.seq + 1, pos: number(&message["pos"], 0.0, 1e6, 0.0), at: time, playing: false, ..room.play.clone() };
            room.unsaved = true;
            let message = json!({"t":"doc","doc":room.doc(),"play":room.play.json(),"now":time});
            room.tell_all(&message);
        }
        _ => {}
    }
    true
}

#[cfg(test)]
#[path = "prompter_tests.rs"]
mod tests;
