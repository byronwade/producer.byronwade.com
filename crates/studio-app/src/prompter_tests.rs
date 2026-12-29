use super::*;

fn splice(v: &Value) -> Splice {
    let whole = |name: &str| v[name].as_u64().unwrap() as usize;
    Splice { at: whole("at"), del: whole("del"), ins: v["ins"].as_str().unwrap().encode_utf16().collect() }
}
#[test]
fn changes_move_by_the_rule_that_the_pages_use() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("../../../cue/tests/live-cases.json")).unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        assert_eq!(rebase(&splice(&case["mine"]), &splice(&case["theirs"])), splice(&case["want"]), "{case}");
    }
}
#[test]
fn only_a_public_tunnel_name_becomes_a_link() {
    assert_eq!(tunnel_name("INF |  https://calm-river-1.trycloudflare.com  |").as_deref(), Some("calm-river-1.trycloudflare.com"));
    assert_eq!(tunnel_name("POST https://api.trycloudflare.com/tunnel"), None);
    assert_eq!(tunnel_name("see https://developers.cloudflare.com/x"), None);
}

struct Stage {
    prompter: Prompter,
    port: u16,
    _folder: tempfile::TempDir,
}
fn stage() -> Stage {
    let folder = tempfile::tempdir().unwrap();
    let prompter = Prompter::new(folder.path().into());
    // Only this PC, so that no firewall asks anything.
    let on = prompter.request(&json!({"action":"start","network":false})).unwrap();
    let port = on["studio"].as_str().unwrap().split(':').nth(2).unwrap().split('/').next().unwrap().parse().unwrap();
    Stage { prompter, port, _folder: folder }
}
impl Drop for Stage {
    fn drop(&mut self) {
        self.prompter.shutdown();
    }
}
type Screen = WebSocket<TcpStream>;
impl Stage {
    fn key(&self, who: &str) -> String {
        let status = self.prompter.request(&json!({"action":"status"})).unwrap();
        let link = if who == "studio" { &status["studio"] } else { &status[who]["here"] };
        link.as_str().unwrap().split_once('#').unwrap().1.to_string()
    }
    fn ask(&self, head: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(stream, "{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).into_owned()
    }
    fn get(&self, path: &str) -> String {
        self.ask(&format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}", self.port), "")
    }
    fn library(&self) -> Value {
        let head = format!("GET /api/workspace HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Cue-Key: {}", self.port, self.key("studio"));
        let reply = self.ask(&head, "");
        assert!(reply.starts_with("HTTP/1.1 200"));
        serde_json::from_str(reply.split_once("\r\n\r\n").unwrap().1).unwrap()
    }
    fn library_put(&self, page: &Value, sequence: u64) -> String {
        let ticket = page["ticket"].as_str().unwrap();
        format!("PUT /api/workspace HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Cue-Key: {}\r\nX-Cue-Write: {ticket}:{sequence}", self.port, self.key("studio"))
    }
    fn join(&self, who: &str, client: &str) -> Screen {
        self.join_after(who, client, "")
    }
    fn join_after(&self, who: &str, client: &str, known: &str) -> Screen {
        self.join_at("127.0.0.1", who, client, known).unwrap()
    }
    fn join_at(&self, address: &str, who: &str, client: &str, known: &str) -> std::io::Result<Screen> {
        let host = format!("{address}:{}", self.port);
        let stream = TcpStream::connect_timeout(&host.parse().unwrap(), Duration::from_secs(2))?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let request = tungstenite::http::Request::builder()
            .uri(format!("ws://{host}/live?k={}&c={client}{known}", self.key(who)))
            .header("Host", &host)
            .header("Origin", format!("http://{host}"))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", tungstenite::handshake::client::generate_key())
            .body(())
            .unwrap();
        Ok(tungstenite::client(request, stream).unwrap().0)
    }
}
fn hear_next(screen: &mut Screen, kind: &str) -> Value {
    for _ in 0..200 {
        if let Message::Text(text) = screen.read().unwrap() {
            let message: Value = serde_json::from_str(&text).unwrap();
            if message["t"] == kind {
                return message;
            }
        }
    }
    panic!("no {kind}");
}
fn tell(screen: &mut Screen, message: Value) {
    screen.send(Message::text(message.to_string())).unwrap();
}

#[test]
fn the_pages_open_and_other_names_do_not() {
    let stage = stage();
    let page = stage.get("/");
    assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
    assert!(page.contains("frame-ancestors tauri://localhost") && page.contains("/assets/cue.js"));
    for (path, ..) in PAGES {
        assert!(stage.get(path).starts_with("HTTP/1.1 200 OK"), "{path}");
    }
    assert!(stage.get("/../session.json").starts_with("HTTP/1.1 404"));
    assert!(stage.ask("GET / HTTP/1.1\r\nHost: evil.example", "").starts_with("HTTP/1.1 403"));
    let other = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: https://evil.example", stage.port);
    assert!(stage.ask(&other, "").starts_with("HTTP/1.1 403"));
}
#[test]
fn a_key_opens_only_its_own_part() {
    let stage = stage();
    assert!(stage.get("/api/session?k=nothing").starts_with("HTTP/1.1 404"));
    assert!(stage.get("/api/session").starts_with("HTTP/1.1 404"));
    for (who, role) in [("reader", "reader"), ("editor", "editor"), ("studio", "host")] {
        assert!(stage.get(&format!("/api/session?k={}", stage.key(who))).contains(&format!("\"{role}\"")));
        let library = stage.ask(&format!("GET /api/workspace HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Cue-Key: {}", stage.port, stage.key(who)), "");
        assert_eq!(library.starts_with("HTTP/1.1 200"), who == "studio", "{who}");
    }
    let put = stage.library_put(&stage.library(), 1);
    assert!(stage.ask(&put, "{\"scripts\":3}").starts_with("HTTP/1.1 400"));
    assert!(stage.ask(&put, "{\"scripts\":[{\"id\":\"é\"}]}").starts_with("HTTP/1.1 200"));
    assert!(stage.ask(&put.replacen("PUT", "GET", 1), "").contains("\"id\":\"é\""));
}
#[test]
fn people_write_together_and_a_reader_only_reads() {
    let stage = stage();
    let mut host = stage.join("studio", "h");
    hear_next(&mut host, "hello");
    tell(&mut host, json!({"t":"load","script":"s","title":"Show","text":"Good evening","pos":0}));
    let epoch = hear_next(&mut host, "doc")["doc"]["epoch"].clone();
    let (mut one, mut two, mut reader) = (stage.join("editor", "a"), stage.join("editor", "b"), stage.join("reader", "r"));
    for screen in [&mut one, &mut two, &mut reader] {
        assert_eq!(hear_next(screen, "hello")["doc"]["text"], "Good evening");
    }
    // Both began from the same text.
    tell(&mut one, json!({"t":"op","n":1,"epoch":epoch,"base":0,"at":5,"del":7,"ins":"morning 😀"}));
    let first = hear_next(&mut two, "op");
    tell(&mut reader, json!({"t":"op","n":1,"epoch":epoch,"base":0,"at":0,"del":4,"ins":"Bad"}));
    tell(&mut reader, json!({"t":"play","pos":3,"playing":true}));
    tell(&mut two, json!({"t":"op","n":1,"epoch":epoch,"base":0,"at":12,"del":0,"ins":", all"}));
    let second = hear_next(&mut two, "op");
    let mut text: Vec<u16> = "Good evening".encode_utf16().collect();
    for op in [&first, &second] {
        let op = splice(op);
        text.splice(op.at..op.at + op.del, op.ins);
    }
    assert_eq!(String::from_utf16(&text).unwrap(), "Good morning 😀, all");
    // The answer got lost, so the page sends it again. It must not count twice.
    tell(&mut one, json!({"t":"op","n":1,"epoch":epoch,"base":0,"at":5,"del":7,"ins":"morning 😀"}));
    // It is told so: without an answer it would wait for ever.
    assert_eq!(hear_next(&mut one, "doc")["refused"], "twice");
    // The middle of the face is no place.
    tell(&mut one, json!({"t":"op","n":2,"epoch":epoch,"base":2,"at":14,"del":0,"ins":"x"}));
    assert_eq!(hear_next(&mut one, "doc")["refused"], "place");
    tell(&mut two, json!({"t":"play","pos":1.5,"playing":true,"speed":120}));
    let play = hear_next(&mut reader, "play");
    assert_eq!((&play["play"]["pos"], &play["play"]["playing"]), (&json!(1.5), &json!(true)));
    let mut late = stage.join("reader", "");
    let hello = hear_next(&mut late, "hello");
    assert_eq!(hello["doc"]["text"], "Good morning 😀, all");
    assert_eq!(hello["play"]["speed"], 120.0);
    // A page that comes back hears every change that it missed, and which one was its own.
    let mut again = stage.join_after("editor", "a", &format!("&e={epoch}&r=0"));
    let missed = hear_next(&mut again, "hello")["missed"].clone();
    assert_eq!(missed[0], json!({"at":5,"del":7,"ins":"morning 😀","n":1}));
    assert_eq!(missed[1], json!({"at":second["at"],"del":0,"ins":", all","n":null}));
    // Of another script, or of a change that never was, there is nothing to tell.
    for known in ["&e=1&r=0".to_string(), format!("&e={epoch}&r=9")] {
        let mut lost = stage.join_after("editor", "z", &known);
        assert_eq!(hear_next(&mut lost, "hello")["missed"], Value::Null);
    }
}
#[test]
fn a_full_room_turns_people_away_without_keeping_anything() {
    let stage = stage();
    let shared = lock(&stage.prompter.desk).as_ref().unwrap().shared.clone();
    let mut inside: Vec<Screen> = (0..SCREENS).map(|_| stage.join("reader", "")).collect();
    for screen in &mut inside {
        hear_next(screen, "hello");
    }
    for _ in 0..3 {
        assert!(stage.join("reader", "").read().is_err());
    }
    let end = Instant::now() + Duration::from_secs(5);
    while shared.sockets.load(Ordering::Acquire) > SCREENS {
        assert!(Instant::now() < end, "Someone who did not get in still holds a place.");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(lock(&shared.room).people.len(), SCREENS);
}
#[test]
fn a_link_that_ends_at_the_door_does_not_open_it() {
    let mut room = Room::restore(&Value::Null);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let socket = || TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let mut visit = Visit { key: room.editor.clone(), here: true, client: String::new(), known: None };
    let (out, _news) = sync_channel(8);
    assert!(admit(&mut room, &visit, out.clone(), socket()).is_some());
    room.editor = new_key();
    assert!(admit(&mut room, &visit, out.clone(), socket()).is_none());
    // The host key does not work from another machine.
    (visit.key, visit.here) = (room.host.clone(), false);
    assert!(admit(&mut room, &visit, out, socket()).is_none());
    assert_eq!(room.people.len(), 1);
}
#[test]
fn stopping_does_not_wait_for_ever() {
    let (hold, held) = sync_channel::<()>(0);
    let stuck = thread::spawn(move || { let _ = held.recv(); });
    let start = Instant::now();
    assert!(!finish(stuck, Duration::from_millis(100), || {}));
    assert!(start.elapsed() < Duration::from_secs(2));
    drop(hold);
    assert!(finish(thread::spawn(thread::park), Duration::from_secs(5), || {}));
}
#[test]
fn sharing_on_the_network_disturbs_nobody_else() {
    let stage = stage();
    let first = stage.prompter.request(&json!({"action":"status"})).unwrap();
    assert_eq!((&first["network"], &first["reader"]["network"]), (&json!(false), &Value::Null));
    let mut here = stage.join("reader", "here");
    hear_next(&mut here, "hello");
    // In tests this address stands for the network, so that no firewall asks anything.
    assert!(stage.join_at("127.0.0.2", "reader", "far", "").is_err());
    for _ in 0..2 {
        let open = stage.prompter.request(&json!({"action":"start","network":true})).unwrap();
        assert_eq!((&open["network"], &open["studio"]), (&json!(true), &first["studio"]));
        let mut far = stage.join_at("127.0.0.2", "reader", "far", "").unwrap();
        hear_next(&mut far, "hello");
        let back = stage.prompter.request(&json!({"action":"start","network":false})).unwrap();
        assert_eq!((&back["on"], &back["network"], &back["studio"]), (&json!(true), &json!(false), &first["studio"]));
        assert_eq!(hear_next(&mut far, "bye")["why"], "moved");
        // Whoever stays sees both, and then only one.
        while hear_next(&mut here, "people")["people"].as_array().unwrap().len() != 2 {}
        while hear_next(&mut here, "people")["people"].as_array().unwrap().len() != 1 {}
        assert!(stage.join_at("127.0.0.2", "reader", "far", "").is_err());
    }
    tell(&mut here, json!({"t":"ping","c":7}));
    assert_eq!(hear_next(&mut here, "pong")["c"], 7);
}
#[test]
fn what_others_write_while_studio_saves_waits() {
    let stage = stage();
    let ask = |action: &str| stage.prompter.request(&json!({"action":action}));
    let (mut host, mut one) = (stage.join("studio", "h"), stage.join("editor", "a"));
    let epoch = hear_next(&mut one, "hello")["doc"]["epoch"].clone();
    let op = |n: u64, base: u64, ins: &str| json!({"t":"op","n":n,"epoch":epoch,"base":base,"at":0,"del":0,"ins":ins});
    tell(&mut one, op(1, 0, "A"));
    hear_next(&mut one, "op");
    assert_eq!(ask("hold").unwrap()["mark"], json!({"epoch":epoch,"rev":1}));
    tell(&mut one, op(2, 1, "B"));
    thread::sleep(Duration::from_millis(150));
    // Studio itself still finishes what it was doing.
    tell(&mut host, op(1, 1, "H"));
    assert_eq!(hear_next(&mut one, "op")["ins"], "H");
    ask("keep").unwrap();
    let saved = std::fs::read_to_string(stage._folder.path().join("session.json")).unwrap();
    assert!(saved.contains("\"HA\""), "{saved}");
    ask("release").unwrap();
    assert_eq!(hear_next(&mut one, "op")["ins"], "B");
    // It turns off after all. The change was not heard, and nobody says that it was.
    ask("hold").unwrap();
    tell(&mut one, op(3, 3, "C"));
    ask("stop").unwrap();
    assert_eq!(hear_next(&mut one, "bye")["why"], "off");
    assert_eq!(ask("hold").unwrap()["on"], false);
    let desk = lock(&stage.prompter.desk);
    let room = lock(&desk.as_ref().unwrap().shared.room);
    assert_eq!((String::from_utf16_lossy(&room.text).as_str(), room.rev, room.held), ("HBA", 3, None));
}
#[test]
fn a_late_library_save_cannot_replace_the_unload_snapshot() {
    let stage = stage();
    let first = stage.library();
    let old = stage.library_put(&first, 1);
    let unload = stage.library_put(&first, 2);
    let newest = r#"{"scripts":[{"id":"newest"}]}"#;
    assert!(stage.ask(old.split_once("\r\nX-Cue-Write").unwrap().0, newest).starts_with("HTTP/1.1 400"));
    assert!(stage.ask(&stage.library_put(&first, 0), newest).starts_with("HTTP/1.1 409"));
    // The keepalive PUT reaches the disk before the earlier, slower request.
    assert!(stage.ask(&unload, newest).starts_with("HTTP/1.1 200"));
    assert!(stage.ask(&unload, r#"{"scripts":[]}"#).starts_with("HTTP/1.1 409"));
    assert!(stage.ask(&old, r#"{"scripts":[]}"#).starts_with("HTTP/1.1 409"));
    let reload = stage.library();
    assert_eq!(reload["workspace"]["scripts"][0]["id"], "newest");
    let other = stage.library();
    assert!(stage.ask(&stage.library_put(&reload, 1), r#"{"scripts":[{"id":"after"}]}"#).starts_with("HTTP/1.1 200"));
    // A stale page cannot win by retrying with a higher local sequence.
    for page in [&first, &other] {
        assert!(stage.ask(&stage.library_put(page, 99), newest).starts_with("HTTP/1.1 409"));
    }
    assert_eq!(stage.library()["workspace"]["scripts"][0]["id"], "after");
}
#[test]
fn the_library_is_never_newer_than_the_live_script() {
    let stage = stage();
    // A folder in its place: this file cannot be written.
    std::fs::create_dir_all(stage._folder.path().join("session.json/x")).unwrap();
    let mut one = stage.join("editor", "a");
    let epoch = hear_next(&mut one, "hello")["doc"]["epoch"].clone();
    tell(&mut one, json!({"t":"op","n":1,"epoch":epoch,"base":0,"at":0,"del":0,"ins":"New"}));
    hear_next(&mut one, "op");
    let put = stage.library_put(&stage.library(), 1);
    assert!(stage.ask(&put, "{\"scripts\":[]}").starts_with("HTTP/1.1 500"));
    assert!(!stage._folder.path().join("scripts.json").exists());
    assert!(stage.prompter.request(&json!({"action":"keep"})).is_err());
    std::fs::remove_dir_all(stage._folder.path().join("session.json")).unwrap();
    assert!(stage.ask(&put, "{\"scripts\":[]}").starts_with("HTTP/1.1 200"));
    assert!(std::fs::read_to_string(stage._folder.path().join("session.json")).unwrap().contains("New"));
    // The last words are not on the disk when it turns off, and it says so.
    std::fs::remove_file(stage._folder.path().join("session.json")).unwrap();
    std::fs::create_dir_all(stage._folder.path().join("session.json/x")).unwrap();
    tell(&mut one, json!({"t":"op","n":2,"epoch":epoch,"base":1,"at":0,"del":0,"ins":"Very "}));
    hear_next(&mut one, "op");
    // Closing Producer does not go past it, whether it is on or off.
    assert!(stage.prompter.finish().is_err());
    let status = stage.prompter.request(&json!({"action":"status"})).unwrap();
    assert_eq!(status["on"], true);
    tell(&mut one, json!({"t":"op","n":3,"epoch":epoch,"base":2,"at":0,"del":0,"ins":"Oh. "}));
    assert_eq!(hear_next(&mut one, "op")["ins"], "Oh. ");
    assert_eq!(stage.prompter.request(&json!({"action":"stop"})).unwrap()["unsaved"], true);
    assert!(stage.prompter.finish().is_err());
    std::fs::remove_dir_all(stage._folder.path().join("session.json")).unwrap();
    stage.prompter.finish().unwrap();
    assert!(std::fs::read_to_string(stage._folder.path().join("session.json")).unwrap().contains("Oh. Very New"));
}
#[test]
fn off_and_on_again_keeps_the_address_of_waiting_screens() {
    let stage = stage();
    let port = || lock(&stage.prompter.desk).as_ref().unwrap().running.as_ref().unwrap().port;
    let again = || {
        stage.prompter.request(&json!({"action":"stop"})).unwrap();
        stage.prompter.request(&json!({"action":"start","network":false})).unwrap();
    };
    // As if the usual ports were taken at the first start, and are free now.
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    lock(&stage.prompter.desk).as_mut().unwrap().last_port = Some(free);
    for _ in 0..2 {
        again();
        assert_eq!(port(), free);
    }
    // Somebody else has it meanwhile. It still opens.
    stage.prompter.request(&json!({"action":"stop"})).unwrap();
    let _other = TcpListener::bind(("127.0.0.1", free)).unwrap();
    again();
    assert_ne!(port(), free);
}
#[test]
fn closing_turns_it_off_and_a_lost_network_link_comes_back() {
    assert!(Prompter::new("nowhere".into()).finish().is_ok());
    let stage = stage();
    stage.prompter.request(&json!({"action":"start","network":true})).unwrap();
    lock(&stage.prompter.desk).as_mut().unwrap().close_wide();
    let status = stage.prompter.request(&json!({"action":"status"})).unwrap();
    assert!(status["reader"]["network"].is_string(), "{status}");
    hear_next(&mut stage.join_at("127.0.0.2", "reader", "far", "").unwrap(), "hello");
    stage.prompter.finish().unwrap();
    assert_eq!(stage.prompter.request(&json!({"action":"status"})).unwrap()["on"], false);
}
#[test]
fn large_changes_do_not_pile_up_and_a_name_stays_with_its_script() {
    let mut room = Room::restore(&Value::Null);
    let whole: Vec<u16> = vec![120; MAX_TEXT];
    for n in 1..=12 {
        let (epoch, rev, del) = (room.epoch, room.rev, room.text.len());
        room.change(epoch, rev, Splice { at: 0, del, ins: whole.clone() }, "a", n).unwrap();
        assert_eq!(room.kept, room.changes.iter().map(|c| c.splice.ins.len()).sum::<usize>());
        assert!(room.kept <= KEPT_WORDS);
    }
    assert_eq!(room.missed(room.epoch, room.rev - 9, "a"), Value::Null);
    let stage = stage();
    let (mut host, mut one) = (stage.join("studio", "h"), stage.join("editor", "a"));
    let before = hear_next(&mut one, "hello")["doc"]["epoch"].clone();
    tell(&mut host, json!({"t":"load","script":"b","title":"Second","text":"","pos":0}));
    let epoch = hear_next(&mut one, "doc")["doc"]["epoch"].clone();
    tell(&mut one, json!({"t":"title","n":1,"epoch":before,"title":"First"}));
    tell(&mut one, json!({"t":"title","n":2,"epoch":epoch,"title":"Third"}));
    let named = hear_next(&mut one, "title");
    assert_eq!((&named["title"], &named["n"]), (&json!("Third"), &json!(2)));
}
#[cfg(windows)]
#[test]
fn an_internet_link_that_never_comes_is_closed_without_anyone_asking() {
    let stage = stage();
    let shared = lock(&stage.prompter.desk).as_ref().unwrap().shared.clone();
    let child = Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    *lock(&shared.tunnel) = Tunnel::Starting { since: Instant::now(), _job: None, child };
    shared.give_up_waiting(TUNNEL_PATIENCE);
    assert!(matches!(&*lock(&shared.tunnel), Tunnel::Starting { .. }));
    if let Tunnel::Starting { since, .. } = &mut *lock(&shared.tunnel) {
        *since = Instant::now() - TUNNEL_PATIENCE;
    }
    // Only the keeper looks at it now.
    let end = Instant::now() + Duration::from_secs(8);
    while !matches!(&*lock(&shared.tunnel), Tunnel::Failed(_)) {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(50));
    }
}
#[test]
fn links_end_when_asked_and_come_back_with_the_same_session() {
    let stage = stage();
    let (old, mut reader) = (stage.key("reader"), stage.join("reader", "r"));
    hear_next(&mut reader, "hello");
    stage.prompter.request(&json!({"action":"delay","seconds":4})).unwrap();
    assert_eq!(hear_next(&mut reader, "delay")["delay"], 4.0);
    assert!(stage.prompter.request(&json!({"action":"delay","seconds":900})).is_err());
    // Off and on again: whoever has the link needs no other one.
    stage.prompter.request(&json!({"action":"stop"})).unwrap();
    assert_eq!(hear_next(&mut reader, "bye")["why"], "off");
    stage.prompter.request(&json!({"action":"start"})).unwrap();
    assert_eq!(stage.key("reader"), old);
    let qr = stage.prompter.request(&json!({"action":"qr","who":"reader","place":"here"})).unwrap();
    let width = qr["width"].as_u64().unwrap();
    assert!(qr["link"].as_str().unwrap().ends_with(&old) && qr["cells"].as_str().unwrap().len() as u64 == width * width);
    assert!(stage.prompter.request(&json!({"action":"qr","who":"reader","place":"internet"})).is_err());
    stage.prompter.request(&json!({"action":"new_links"})).unwrap();
    assert_ne!(stage.key("reader"), old);
}
#[test]
fn asking_does_not_start_anything_and_a_script_survives_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let first = Prompter::new(folder.path().join("prompter"));
    assert_eq!(first.request(&json!({"action":"status"})).unwrap(), json!({"on":false}));
    assert!(!folder.path().join("prompter").exists());
    first.request(&json!({"action":"start","network":false})).unwrap();
    {
        let desk = lock(&first.desk);
        let mut room = lock(&desk.as_ref().unwrap().shared.room);
        (room.title, room.text, room.unsaved) = ("Late show".into(), "Hello".encode_utf16().collect(), true);
    }
    first.shutdown();
    let second = Prompter::new(folder.path().join("prompter"));
    let status = second.request(&json!({"action":"start"})).unwrap();
    assert_eq!((&status["title"], &status["network"]), (&json!("Late show"), &json!(false)));
    second.shutdown();
}

#[test]
fn a_port_in_use_is_left_alone() {
    let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = other.local_addr().unwrap().port();
    assert!(answered(port));
    drop(other);
    assert!(!answered(port));
}
