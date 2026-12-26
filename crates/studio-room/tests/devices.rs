//! REAL-01: every device in one list, each with a lasting identity, name, role, connection and health.
//! All devices are invented. What a real one does when it is unplugged still has to be tried.
mod common;
use common::*;
use studio_room::{Connection::*, *};

const PHONES: &str = "camera-link";
const WEBCAMS: &str = "windows-camera";

fn at(place: &str, seen: Seen) -> Seen {
    Seen { place: place.into(), ..seen }
}

/// One of each kind, as the providers of today and of later hand them over.
fn studio() -> Vec<(&'static str, Seen)> {
    use DeviceKind::*;
    vec![
        (PHONES, seen(Camera, KeyIs::Pairing, "aaaa000000000001", "Phone")),
        (WEBCAMS, seen(Camera, KeyIs::Port, "webcam:usb-1", "Webcam")),
        (WEBCAMS, seen(Camera, KeyIs::Port, "card:usb-2", "Capture card")),
        ("windows-sound", seen(Microphone, KeyIs::Port, "{microphone-1}", "Microphone")),
        ("droidcam", at("192.0.2.20:4747", seen(Camera, KeyIs::Address, "192.0.2.20:4747", "Phone over Wi-Fi"))),
        ("screen", seen(Screen, KeyIs::Port, "monitor-1", "Left screen")),
        ("app-sound", seen(Sound, KeyIs::Name, "player.exe", "Player")),
        ("onvif", at("192.0.2.30", seen(Camera, KeyIs::Serial, "camera-77", "Network camera"))),
        ("art-net", at("192.0.2.40", seen(Controller, KeyIs::Serial, "node-5", "Light controller"))),
        ("key-light", at("192.0.2.50", seen(Light, KeyIs::Serial, "KL-9", "Key light"))),
    ]
}

/// One complete look for each provider.
fn looks(seen: &[(&str, Seen)]) -> Vec<Look> {
    let mut providers: Vec<&str> = seen.iter().map(|s| s.0).collect();
    providers.dedup();
    providers.iter().map(|p| look(p, End::Complete, seen.iter().filter(|s| s.0 == *p).map(|s| s.1.clone()).collect())).collect()
}

fn shown(devices: &mut Registry, provider: &str, end: End, rows: &[&Seen]) {
    devices.look(look(provider, end, rows.iter().map(|s| (*s).clone()).collect())).unwrap();
}

/// "New, or one of these?" for the device with this key.
fn maybe(devices: &Registry, key: &str) -> Vec<Id> {
    let has_key = |r: &Row| r.entries.iter().any(|e| e.link.as_ref().is_some_and(|l| l.key.as_deref() == Some(key)));
    devices.list().into_iter().find(has_key).unwrap().maybe
}

#[test]
fn one_list_for_every_kind() {
    let mut devices = Registry::default();
    for look in looks(&studio()) {
        devices.look(look).unwrap();
    }
    let rows = devices.list();
    assert_eq!(rows.len(), 10);
    for row in &rows {
        assert_eq!((row.name.is_empty(), row.connection(), row.entries[0].live.health), (false, Connected, Health::Good), "{row:?}");
        assert_eq!(rows.iter().filter(|r| r.id == row.id).count(), 1);
        assert_eq!(row.remembered, !matches!(row.kind, DeviceKind::Light | DeviceKind::Controller));
    }
}

#[test]
fn each_one_keeps_its_identity() {
    for (provider, first) in studio() {
        let mut devices = Registry::default();
        shown(&mut devices, provider, End::Complete, &[&first]);
        let id = devices.find(provider, first.key.as_ref().unwrap()).unwrap();
        devices.rename(Who::Person, id, "My own name", "Main").unwrap();
        shown(&mut devices, provider, End::Complete, &[]);
        assert_eq!(devices.row(id).unwrap().connection(), Away, "{provider}");

        // It comes back at another address, and its maker calls it something else.
        let mut back = at("192.0.2.99:4747", first.clone());
        back.says.name = "Version 2".into();
        if back.key_is == KeyIs::Address {
            devices.address(Who::Person, id, "192.0.2.99:4747").unwrap();
            back.key = Some("192.0.2.99:4747".into());
        }
        shown(&mut devices, provider, End::Complete, &[&back]);
        let rows = devices.list();
        assert_eq!(rows.len(), 1, "{provider} became two");
        assert_eq!((rows[0].id, rows[0].name.as_str(), rows[0].role.as_str()), (id, "My own name", "Main"));
        assert_eq!((rows[0].connection(), rows[0].maybe.is_empty()), (Connected, true));
        assert_eq!(rows[0].entries[0].link.as_ref().unwrap().place, "192.0.2.99:4747");
    }
}

#[test]
fn the_list_survives_a_restart_and_lights_are_never_written() {
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenDevices::open(folder.path()).unwrap();
    for look in looks(&studio()) {
        open.edit(T0, |d| d.look(look.clone())).unwrap();
    }
    let before: Vec<(Id, String)> = open.registry().list().iter().filter(|r| r.remembered).map(|r| (r.id, r.name.clone())).collect();
    assert_eq!(before.len(), 8);
    drop(open);

    for start in 1..=3 {
        let mut open = OpenDevices::open(folder.path()).unwrap();
        let rows = open.registry().list();
        assert_eq!(rows.iter().map(|r| (r.id, r.name.clone())).collect::<Vec<_>>(), before, "start {start}");
        assert!(rows.iter().all(|r| r.connection() == Unknown), "nobody has looked yet");
        for look in looks(&studio()) {
            open.edit(T0 + start, |d| d.look(look.clone())).unwrap();
        }
        let rows = open.registry().list();
        assert_eq!(rows.len(), 10, "no dead lights pile up");
        assert!(before.iter().all(|(id, _)| rows.iter().any(|r| r.id == *id && r.connection() == Connected)));
    }
    for file in std::fs::read_dir(folder.path()).unwrap() {
        let text = std::fs::read_to_string(file.unwrap().path()).unwrap_or_default();
        assert!(!text.contains("KL-9") && !text.contains("node-5") && !text.contains("192.0.2.50") && !text.contains("light"), "{text}");
    }
}

#[test]
fn only_a_complete_look_calls_a_device_away() {
    let (one, two) = (seen(DeviceKind::Camera, KeyIs::Pairing, "one", "Phone"), seen(DeviceKind::Camera, KeyIs::Pairing, "two", "Phone"));
    let nameless = Seen { key: None, ..two.clone() };
    for (end, rows, wanted) in [
        (End::Complete, vec![], Away),
        (End::Partial, vec![], Unknown),
        (End::Failed("The list did not load".into()), vec![], Unknown),
        // A row with neither key nor place cannot be told from the others, so the look is not complete.
        (End::Complete, vec![&nameless], Unknown),
    ] {
        let mut devices = Registry::default();
        shown(&mut devices, PHONES, End::Complete, &[&one]);
        let id = devices.find(PHONES, "one").unwrap();
        shown(&mut devices, PHONES, end.clone(), &rows);
        assert_eq!((devices.row(id).unwrap().connection(), devices.list().len()), (wanted, 1), "{end:?}");
        // Another provider says nothing about it.
        shown(&mut devices, PHONES, End::Complete, &[&one]);
        shown(&mut devices, WEBCAMS, End::Complete, &[]);
        assert_eq!(devices.row(id).unwrap().connection(), Connected);
        // A new device in a look that is not complete is not asked about.
        if end != End::Complete {
            shown(&mut devices, PHONES, End::Partial, &[&two]);
            assert!(devices.list().iter().all(|r| r.maybe.is_empty()));
        }
    }
}

#[test]
fn a_webcam_in_another_port_is_one_question() {
    let webcam = |port: &str| seen(DeviceKind::Camera, KeyIs::Port, port, "Webcam");
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-1")]);
    let old = devices.find(WEBCAMS, "usb-1").unwrap();
    devices.rename(Who::Person, old, "Side camera", "Side").unwrap();
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-3")]);
    let new = devices.find(WEBCAMS, "usb-3").unwrap();
    assert_eq!((devices.row(new).unwrap().maybe, devices.row(new).unwrap().connection()), (vec![old], Connected), "it works at once and asks");

    let mut yes = devices.clone();
    yes.same(Who::Person, new, old).unwrap();
    let rows = yes.list();
    assert_eq!((rows.len(), rows[0].id, rows[0].name.as_str(), rows[0].connection()), (1, old, "Side camera", Connected));
    assert_eq!((yes.get(new).unwrap().id, rows[0].twice, rows[0].maybe.len()), (old, false, 0), "both ids lead to it");
    yes.split(Who::Person, new).unwrap();
    assert_eq!((yes.list().len(), yes.row(new).unwrap().name.as_str()), (2, "Webcam"));

    let mut no = devices.clone();
    no.another(Who::Person, new).unwrap();
    shown(&mut no, WEBCAMS, End::Complete, &[&webcam("usb-3")]);
    assert_eq!((no.list().len(), no.row(new).unwrap().maybe.len()), (2, 0), "it is not asked again");

    // Both at once: they are two, and nobody has to say so.
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-1"), &webcam("usb-3")]);
    assert!(devices.list().iter().all(|r| r.maybe.is_empty()));
}

#[test]
fn the_first_list_of_a_program_is_taken_as_it_is() {
    // Three phones were paired before Studio kept a list, and only one of them is here.
    let phone = |key: &str, connection| Seen { live: Live { connection, ..Live::default() }, ..seen(DeviceKind::Camera, KeyIs::Pairing, key, key) };
    for end in [End::Complete, End::Partial] {
        let mut devices = Registry::default();
        let (front, side, guest) = (phone("front", Connected), phone("side", Away), phone("guest", Away));
        shown(&mut devices, PHONES, end, &[&front, &side, &guest]);
        shown(&mut devices, PHONES, End::Complete, &[&front, &side, &guest]);
        assert!(devices.list().iter().all(|r| r.maybe.is_empty()), "nobody asks whether the phone that is here is one of the others");
        // One of them is switched on for the first time.
        let (front, guest) = (phone("front", Away), phone("guest", Connected));
        shown(&mut devices, PHONES, End::Complete, &[&front, &side, &guest]);
        assert!(devices.list().iter().all(|r| r.maybe.is_empty()));
        // Two that nobody knew. The one that is here could be a known one, and not the other new one.
        shown(&mut devices, PHONES, End::Complete, &[&front, &side, &guest, &phone("new", Connected), &phone("other", Away)]);
        let id = |key: &str| devices.find(PHONES, key).unwrap();
        assert_eq!((devices.row(id("new")).unwrap().maybe, devices.row(id("other")).unwrap().maybe), (vec![id("front"), id("side")], vec![]));
    }
}

#[test]
fn a_question_needs_a_device_that_could_be_it() {
    let mut first = seen(DeviceKind::Camera, KeyIs::Port, "usb-1", "Webcam");
    first.says.model = "Model A".into();
    let another_model = Seen { key: Some("usb-2".into()), says: Says { model: "Model B".into(), ..first.says.clone() }, ..first.clone() };
    let microphone = seen(DeviceKind::Microphone, KeyIs::Port, "usb-2", "Webcam");
    let with_serial = seen(DeviceKind::Camera, KeyIs::Serial, "S2", "Webcam");
    for new in [another_model, microphone, with_serial] {
        let mut devices = Registry::default();
        shown(&mut devices, WEBCAMS, End::Complete, &[&first]);
        shown(&mut devices, WEBCAMS, End::Complete, &[&new]);
        assert!(devices.list().iter().all(|r| r.maybe.is_empty()), "{new:?}");
    }
    // What the person typed about a phone changes with every update, so it does not speak against it.
    let phone = |key: &str, model: &str| Seen { says: Says { model: model.into(), ..Says::default() }, ..seen(DeviceKind::Camera, KeyIs::Pairing, key, "") };
    let mut devices = Registry::default();
    shown(&mut devices, PHONES, End::Complete, &[&phone("old", "iPhone, iOS 27.1")]);
    shown(&mut devices, PHONES, End::Complete, &[&phone("new", "iPhone, iOS 27.2")]);
    assert_eq!(devices.row(devices.find(PHONES, "new").unwrap()).unwrap().maybe.len(), 1);
}

#[test]
fn a_phone_that_pairs_again_is_asked_about_at_once() {
    let phone = |key: &str| seen(DeviceKind::Camera, KeyIs::Pairing, key, "Phone");
    let mut devices = Registry::default();
    // Without `online` the phone program can only give partial looks, and they never ask.
    shown(&mut devices, PHONES, End::Partial, &[&phone("old")]);
    let old = devices.find(PHONES, "old").unwrap();
    devices.rename(Who::Person, old, "Front phone", "Main").unwrap();
    shown(&mut devices, PHONES, End::Failed("Restarted".into()), &[]);

    let (new, maybe) = devices.arrived(PHONES, phone("new"), T0).unwrap();
    assert_eq!((maybe, devices.row(new).unwrap().maybe), (vec![old], vec![old]), "asked now, and still open if nobody answers");
    devices.same(Who::Person, new, old).unwrap();
    assert_eq!((devices.list().len(), devices.row(new).unwrap().name.as_str()), (1, "Front phone"));

    // The same pairing again is no news.
    assert_eq!(devices.arrived(PHONES, phone("new"), T0).unwrap(), (new, vec![]));
    // A phone that is connected right now cannot be the one that has just paired.
    let (_, maybe) = devices.arrived(PHONES, phone("third"), T0).unwrap();
    assert!(maybe.is_empty(), "both known pairings are one phone, and it is here");
}

#[test]
fn a_typed_address_is_asked_about_and_can_change_later() {
    let phone = |address: &str| at(address, seen(DeviceKind::Camera, KeyIs::Address, address, "DroidCam phone"));
    let mut devices = Registry::default();
    let (side, maybe) = devices.arrived("droidcam", phone("192.0.2.20:4747"), T0).unwrap();
    assert!(maybe.is_empty());
    shown(&mut devices, "droidcam", End::Partial, &[]);
    let (new, maybe) = devices.arrived("droidcam", phone("192.0.2.21:4747"), T0).unwrap();
    assert_eq!(maybe, vec![side]);

    // Instead of joining, the person can say that the known phone has a new address.
    devices.forget(Who::Person, new).unwrap();
    devices.address(Who::Person, side, "192.0.2.21:4747").unwrap();
    assert_eq!((devices.find("droidcam", "192.0.2.21:4747"), devices.find("droidcam", "192.0.2.20:4747")), (Some(side), None));

    let (other, _) = devices.arrived("droidcam", phone("192.0.2.30:4747"), T0).unwrap();
    assert!(devices.address(Who::Person, other, "192.0.2.21:4747").is_err(), "it belongs to the other phone");
    for wrong in ["", "  ", "user:pass@192.0.2.9", "192.0.2.9/live?key=1", "a b"] {
        assert!(devices.address(Who::Person, other, wrong).is_err(), "{wrong:?}");
    }
    // A light that cannot answer has no key at all, only the address that the person typed.
    let fixture = Seen { key: None, ..at("1.001", seen(DeviceKind::Light, KeyIs::Address, "", "Dimmer")) };
    let (light, _) = devices.arrived("dmx", fixture, T0).unwrap();
    devices.address(Who::Person, light, "1.017").unwrap();
    assert_eq!(devices.row(light).unwrap().entries[0].link.as_ref().unwrap().place, "1.017");
}

#[test]
fn two_of_one_model_stay_two() {
    let (one, two) = (seen(DeviceKind::Camera, KeyIs::Port, "usb-1", "Webcam"), seen(DeviceKind::Camera, KeyIs::Port, "usb-2", "Webcam"));
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&one, &two]);
    let rows = devices.list();
    assert_eq!(rows.len(), 2);
    // Only their ports tell them apart. Swapping the cables cannot be noticed, so the person is asked not to.
    assert!(rows.iter().all(|r| r.stay_put && r.maybe.is_empty()));
    let alone = seen(DeviceKind::Camera, KeyIs::Port, "usb-9", "Another make");
    shown(&mut devices, WEBCAMS, End::Complete, &[&one, &two, &alone]);
    let id = devices.find(WEBCAMS, "usb-9").unwrap();
    assert!(!devices.row(id).unwrap().stay_put);

    // Two phones of one model never mix, because each has its own pairing.
    let phones = [seen(DeviceKind::Camera, KeyIs::Pairing, "p1", "iPhone"), seen(DeviceKind::Camera, KeyIs::Pairing, "p2", "iPhone")];
    shown(&mut devices, PHONES, End::Complete, &[&phones[0], &phones[1]]);
    let first = devices.find(PHONES, "p1").unwrap();
    shown(&mut devices, PHONES, End::Complete, &[&phones[1], &phones[0]]);
    assert_eq!((devices.find(PHONES, "p1"), devices.row(first).unwrap().stay_put), (Some(first), false));
}

#[test]
fn two_units_with_one_serial_number_are_told_apart_by_their_place() {
    let unit = |place: &str| at(place, seen(DeviceKind::Camera, KeyIs::Serial, "0000", "Cheap camera"));
    let mut devices = Registry::default();
    shown(&mut devices, "onvif", End::Complete, &[&unit("192.0.2.1"), &unit("192.0.2.2")]);
    let rows = devices.list();
    assert_eq!((rows.len(), rows.iter().all(|r| r.stay_put)), (2, true));
    let id = |devices: &Registry, place: &str| devices.list().iter().find(|r| r.entries[0].link.as_ref().unwrap().place == place).unwrap().id;
    let (one, two) = (id(&devices, "192.0.2.1"), id(&devices, "192.0.2.2"));
    shown(&mut devices, "onvif", End::Complete, &[&unit("192.0.2.2")]);
    assert_eq!((devices.row(one).unwrap().connection(), devices.row(two).unwrap().connection()), (Away, Connected));
    shown(&mut devices, "onvif", End::Complete, &[&unit("192.0.2.2"), &unit("192.0.2.1")]);
    assert_eq!((devices.list().len(), id(&devices, "192.0.2.1"), id(&devices, "192.0.2.2")), (2, one, two));
    // The very same row twice is one device.
    shown(&mut devices, "onvif", End::Complete, &[&unit("192.0.2.1"), &unit("192.0.2.1"), &unit("192.0.2.2")]);
    assert_eq!(devices.list().len(), 2);
}

#[test]
fn one_of_two_units_with_one_serial_number_is_never_taken_for_the_other() {
    let folder = tempfile::tempdir().unwrap();
    let mut open = OpenDevices::open(folder.path()).unwrap();
    let mut shown = |places: &[&str]| {
        let unit = |place: &&str| at(place, seen(DeviceKind::Camera, KeyIs::Serial, "0000", "Cheap camera"));
        open.edit(T0, |devices| devices.look(look("onvif", End::Complete, places.iter().map(unit).collect()))).unwrap();
        open.registry().clone()
    };
    let id = |devices: &Registry, place: &str| devices.list().iter().find(|r| r.entries[0].link.as_ref().unwrap().place == place).unwrap().id;
    // One was known alone. Now there are two at new addresses, and only the person can say which of them it was.
    let first = id(&shown(&["192.0.2.1"]), "192.0.2.1");
    let both = shown(&["192.0.2.5", "192.0.2.6"]);
    let (five, six) = (id(&both, "192.0.2.5"), id(&both, "192.0.2.6"));
    assert_eq!([five, six].map(|n| both.row(n).unwrap().maybe), [vec![first], vec![first]]);
    assert!([first, five, six].iter().all(|n| both.row(*n).unwrap().stay_put));
    let one = shown(&["192.0.2.6"]);
    assert_eq!([first, five, six].map(|n| one.row(n).unwrap().connection()), [Away, Away, Connected]);
    let mut both = shown(&["192.0.2.5", "192.0.2.6"]);
    assert_eq!((both.list().len(), id(&both, "192.0.2.5"), id(&both, "192.0.2.6")), (3, five, six));
    // Without the others the number is enough again, wherever it turns up.
    both.forget(Who::Person, first).unwrap();
    both.forget(Who::Person, five).unwrap();
    both.look(look("onvif", End::Complete, vec![at("192.0.2.9", seen(DeviceKind::Camera, KeyIs::Serial, "0000", "Cheap camera"))])).unwrap();
    assert_eq!((both.list().len(), id(&both, "192.0.2.9"), both.row(six).unwrap().stay_put), (1, six, false));
}

#[test]
fn joined_entries_warn_only_when_one_provider_sees_both() {
    let mut devices = Registry::default();
    shown(&mut devices, PHONES, End::Complete, &[&seen(DeviceKind::Camera, KeyIs::Pairing, "p1", "iPhone")]);
    shown(&mut devices, "droidcam", End::Partial, &[&seen(DeviceKind::Camera, KeyIs::Port, "usb:1", "iPhone")]);
    let (phone, droid) = (devices.find(PHONES, "p1").unwrap(), devices.find("droidcam", "usb:1").unwrap());
    devices.same(Who::Person, droid, phone).unwrap();
    let row = devices.row(droid).unwrap();
    assert_eq!((row.id, row.entries.len(), row.twice), (phone, 2, false), "one phone in two programs is fine");

    let two = [seen(DeviceKind::Camera, KeyIs::Pairing, "p1", "iPhone"), seen(DeviceKind::Camera, KeyIs::Pairing, "p2", "iPhone")];
    shown(&mut devices, PHONES, End::Complete, &[&two[1]]);
    let wrong = devices.find(PHONES, "p2").unwrap();
    devices.same(Who::Person, wrong, phone).unwrap();
    assert!(!devices.row(phone).unwrap().twice);
    shown(&mut devices, PHONES, End::Complete, &[&two[0], &two[1]]);
    assert!(devices.row(phone).unwrap().twice, "one program sees both, so they are two phones");
}

#[test]
fn a_camera_behind_a_capture_card_keeps_its_role_when_the_cable_moves() {
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&seen(DeviceKind::Camera, KeyIs::Port, "card", "Capture card")]);
    shown(&mut devices, "camera-usb", End::Complete, &[&seen(DeviceKind::Camera, KeyIs::Serial, "C1", "Cinema camera")]);
    let (card, cinema) = (devices.find(WEBCAMS, "card").unwrap(), devices.find("camera-usb", "C1").unwrap());
    devices.rename(Who::Person, cinema, "A camera", "Main").unwrap();
    devices.learn(Who::Program, cinema, vec![settable(Word::Focus, Shape::Range { min: 0.3, max: 100.0, step: None })], T0).unwrap();
    let old = devices.add(Who::Person, DeviceKind::Camera, "Old camcorder", "Side", T0).unwrap();
    let hdmi = |input: &str| Some(Through { device: card, input: input.into() });
    devices.plug(Who::Person, cinema, hdmi("HDMI 1")).unwrap();
    let row = devices.row(cinema).unwrap();
    assert_eq!((row.picture, row.twice, row.controls().len(), devices.row(old).unwrap().picture), (Some(card), false, 1, None));

    // The cable goes to the other camera. That is one step.
    devices.plug(Who::Person, old, hdmi("HDMI 1")).unwrap();
    let (a, b) = (devices.row(cinema).unwrap(), devices.row(old).unwrap());
    assert_eq!((a.through.is_none(), a.role.as_str(), a.controls().len()), (true, "Main", 1), "role and focus stay with the camera");
    assert_eq!((b.picture, b.role.as_str(), b.controls().len()), (Some(card), "Side", 0));
    // Another input is another cable.
    devices.plug(Who::Person, cinema, hdmi("HDMI 2")).unwrap();
    assert_eq!([cinema, old].map(|id| devices.row(id).unwrap().picture), [Some(card); 2]);
    // Lights share one cable from their controller.
    shown(&mut devices, "art-net", End::Complete, &[&seen(DeviceKind::Controller, KeyIs::Serial, "N", "Controller")]);
    let node = devices.find("art-net", "N").unwrap();
    let lights = ["Key", "Fill"].map(|name| devices.add(Who::Person, DeviceKind::Light, name, name, T0).unwrap());
    for light in lights {
        devices.plug(Who::Person, light, Some(Through { device: node, input: "A".into() })).unwrap();
    }
    assert!(lights.iter().all(|l| devices.row(*l).unwrap().through.is_some()));
}

#[test]
fn a_camera_that_is_joined_to_a_microphone_stays_a_camera() {
    let camera = seen(DeviceKind::Camera, KeyIs::Port, "cam", "Webcam");
    let mut devices = Registry::default();
    shown(&mut devices, "windows-camera", End::Complete, &[&camera]);
    shown(&mut devices, "windows-sound", End::Complete, &[&seen(DeviceKind::Microphone, KeyIs::Port, "mic", "Microphone (Webcam)")]);
    let (cam, mic) = (devices.find("windows-camera", "cam").unwrap(), devices.find("windows-sound", "mic").unwrap());
    for (new, old) in [(cam, mic), (mic, cam)] {
        let mut joined = devices.clone();
        joined.same(Who::Person, new, old).unwrap();
        let rows = joined.list();
        assert_eq!((rows.len(), rows[0].kind, rows[0].name.as_str(), rows[0].picture), (1, DeviceKind::Camera, "Webcam", Some(cam)));
        assert_eq!([cam, mic].map(|id| joined.get(id).unwrap().id), [cam; 2], "both ids lead to it");
        assert!(rows[0].sheet().iter().any(|l| l.what == What::Word(Word::Zoom)), "it is asked what a camera is asked");
        // The picture never comes from the microphone, also when that is the only part that is here.
        shown(&mut joined, "windows-camera", End::Complete, &[]);
        assert_eq!(joined.list()[0].picture, Some(cam));
        // In another port it is still found, whichever of the two was named first.
        shown(&mut joined, "windows-camera", End::Complete, &[&Seen { key: Some("cam-2".into()), ..camera.clone() }]);
        assert_eq!(maybe(&joined, "cam-2"), vec![cam]);
        joined.split(Who::Person, mic).unwrap();
        assert_eq!([cam, mic].map(|id| joined.row(id).unwrap().kind), [DeviceKind::Camera, DeviceKind::Microphone]);
    }
}

#[test]
fn an_address_is_no_lasting_identity() {
    let mut devices = Registry::default();
    let phone = |key_is, key: &str| seen(DeviceKind::Camera, key_is, key, "Phone");
    let (typed, _) = devices.arrived("droidcam", at("192.0.2.50:4747", phone(KeyIs::Address, "192.0.2.50:4747")), T0).unwrap();
    // The router can give this address to another phone tomorrow, and nothing in the list would show it.
    assert!(devices.row(typed).unwrap().stay_put);
    let (cable, _) = devices.arrived("droidcam", phone(KeyIs::Serial, "usb:1"), T0).unwrap();
    let (paired, _) = devices.arrived(PHONES, phone(KeyIs::Pairing, "p1"), T0).unwrap();
    assert_eq!([cable, paired].map(|id| devices.row(id).unwrap().stay_put), [false; 2]);
    devices.same(Who::Person, typed, cable).unwrap();
    assert!(devices.row(cable).unwrap().stay_put, "one of its two ways is still an address");
}

#[test]
fn an_old_pairing_that_only_seems_to_be_here_is_asked_about() {
    const SECOND: Ms = 1000;
    let phone = |key: &str| seen(DeviceKind::Camera, KeyIs::Pairing, key, "iPhone");
    let list = |devices: &mut Registry, after: Ms, keys: &[&str]| devices.look(Look { when: T0 + after * SECOND, ..look(PHONES, End::Complete, keys.iter().map(|k| phone(k)).collect()) }).unwrap();
    let ids = |devices: &Registry, keys: &[&str]| keys.iter().map(|k| devices.find(PHONES, k).unwrap()).collect::<Vec<_>>();
    let mut start = Registry::default();
    list(&mut start, 0, &["safari", "side"]);

    // It pairs in another browser. The old page has fallen silent, and the phone program notices that 25 s later.
    let mut again = start.clone();
    let (_, asked) = again.arrived(PHONES, phone("chrome"), T0 + SECOND).unwrap();
    assert!(asked.is_empty(), "both others seem to be here, so there is nothing to ask yet");
    list(&mut again, 2, &["safari", "side", "chrome"]);
    assert!(maybe(&again, "chrome").is_empty());
    list(&mut again, 26, &["side", "chrome"]);
    assert_eq!(maybe(&again, "chrome"), ids(&again, &["safari"]));
    // The person looks at the old page once more, and for a while both seem to be here.
    list(&mut again, 60, &["safari", "side", "chrome"]);
    list(&mut again, 85, &["safari", "side"]);
    assert_eq!(maybe(&again, "chrome"), ids(&again, &["safari"]));
    // Both stay, so they are two.
    list(&mut again, 90, &["safari", "side", "chrome"]);
    list(&mut again, 125, &["safari", "side", "chrome"]);
    assert!(maybe(&again, "chrome").is_empty());

    // The same without the message that something has paired.
    let mut quiet = start.clone();
    list(&mut quiet, 1, &["safari", "side", "chrome"]);
    list(&mut quiet, 26, &["side", "chrome"]);
    assert_eq!(maybe(&quiet, "chrome"), ids(&quiet, &["safari"]));

    // Three phones that stay are three phones, also when one of them goes later.
    for looks in [&[2, 40][..], &[2], &[]] {
        let mut three = start.clone();
        three.arrived(PHONES, phone("third"), T0 + SECOND).unwrap();
        looks.iter().for_each(|after| list(&mut three, *after, &["safari", "side", "third"]));
        list(&mut three, 3600, &["side", "third"]);
        assert!(maybe(&three, "third").is_empty(), "{looks:?}");
    }

    // Another one is away already, so it is asked at once, and the silent one joins the same question.
    let mut some = start.clone();
    list(&mut some, 1, &["safari"]);
    let (chrome, asked) = some.arrived(PHONES, phone("chrome"), T0 + 2 * SECOND).unwrap();
    assert_eq!(asked, ids(&some, &["side"]));
    let mut answered = some.clone();
    list(&mut some, 26, &["chrome"]);
    assert_eq!(maybe(&some, "chrome"), ids(&some, &["side", "safari"]));
    answered.another(Who::Person, chrome).unwrap();
    list(&mut answered, 26, &["chrome"]);
    assert!(maybe(&answered, "chrome").is_empty(), "an answer is final");

    // Studio was closed before the silence, and finds only the new page the next day.
    let mut closed = start.clone();
    closed.arrived(PHONES, phone("chrome"), T0 + SECOND).unwrap();
    let mut next_day: Registry = serde_json::from_str(&serde_json::to_string(&closed).unwrap()).unwrap();
    list(&mut next_day, 86_400, &["side", "chrome"]);
    assert_eq!(maybe(&next_day, "chrome"), ids(&next_day, &["safari"]));
}

#[test]
fn nothing_can_run_in_a_circle() {
    let mut devices = Registry::default();
    let [a, b, c] = ["A", "B", "C"].map(|name| devices.add(Who::Person, DeviceKind::Camera, name, "", T0).unwrap());
    let to = |device| Some(Through { device, input: String::new() });
    devices.plug(Who::Person, a, to(b)).unwrap();
    devices.plug(Who::Person, b, to(c)).unwrap();
    assert!(devices.plug(Who::Person, c, to(a)).is_err());
    assert!(devices.plug(Who::Person, a, to(a)).is_err());
    assert!(devices.plug(Who::Person, a, to(Id::new_v4())).is_err());
    let mut devices = Registry::default();
    let [a, b, c] = ["A", "B", "C"].map(|name| devices.add(Who::Person, DeviceKind::Camera, name, "", T0).unwrap());
    devices.same(Who::Person, b, a).unwrap();
    devices.same(Who::Person, c, b).unwrap();
    assert_eq!(devices.get(c).unwrap().id, a);
    for (new, old) in [(a, c), (a, a), (a, b), (a, Id::new_v4())] {
        assert!(devices.same(Who::Person, new, old).is_err());
    }
    assert!(devices.split(Who::Person, a).is_err(), "it was never joined to another one");
    // What is plugged into each other is not one device, also through a box in between.
    let [box_1, box_2, camera] = ["Box", "Card", "Camera"].map(|name| devices.add(Who::Person, DeviceKind::Camera, name, "", T0).unwrap());
    devices.plug(Who::Person, camera, to(box_1)).unwrap();
    devices.plug(Who::Person, box_1, to(box_2)).unwrap();
    for (new, old) in [(camera, box_1), (box_1, camera), (camera, box_2), (box_2, camera), (box_2, box_1)] {
        assert!(devices.same(Who::Person, new, old).unwrap_err().contains("plugged"));
    }
    let light = devices.add(Who::Person, DeviceKind::Light, "Light", "", T0).unwrap();
    assert!(devices.same(Who::Person, light, a).is_err(), "a light is not written, so nothing that is written may name it");
    assert!(devices.plug(Who::Person, a, to(light)).is_err());
}

#[test]
fn every_cable_of_a_joined_device_counts() {
    let mut devices = Registry::default();
    let card = seen(DeviceKind::Camera, KeyIs::Port, "card", "Second card");
    shown(&mut devices, WEBCAMS, End::Complete, &[&card]);
    let second = devices.find(WEBCAMS, "card").unwrap();
    let [first, camera, again] = ["First card", "Camera", "The camera again"].map(|name| devices.add(Who::Person, DeviceKind::Camera, name, "", T0).unwrap());
    let to = |device| Some(Through { device, input: String::new() });
    devices.plug(Who::Person, camera, to(first)).unwrap();
    devices.plug(Who::Person, again, to(second)).unwrap();
    devices.same(Who::Person, again, camera).unwrap();
    // The second card is behind it as well.
    assert!(devices.plug(Who::Person, second, to(camera)).is_err());
    assert!(devices.same(Who::Person, second, camera).unwrap_err().contains("plugged"));
    let busy = Seen { live: Live { connection: InUse, ..Live::default() }, ..card };
    shown(&mut devices, WEBCAMS, End::Complete, &[&busy]);
    assert!(devices.in_use(camera));
    // Apart again, each keeps its own cable.
    devices.split(Who::Person, again).unwrap();
    assert_eq!([camera, again].map(|n| devices.row(n).unwrap().through.unwrap().device), [first, second]);
}

#[test]
fn a_forgotten_device_leaves_nothing_behind() {
    let guest = seen(DeviceKind::Camera, KeyIs::Pairing, "guest", "Phone of a guest");
    let mut devices = Registry::default();
    shown(&mut devices, PHONES, End::Complete, &[&guest]);
    let id = devices.find(PHONES, "guest").unwrap();
    let (again, _) = devices.arrived(PHONES, seen(DeviceKind::Camera, KeyIs::Pairing, "guest-2", "Phone of a guest"), T0).unwrap();
    devices.same(Who::Person, again, id).unwrap();
    let behind = devices.add(Who::Person, DeviceKind::Camera, "Old camera", "", T0).unwrap();
    devices.plug(Who::Person, behind, Some(Through { device: id, input: String::new() })).unwrap();
    shown(&mut devices, PHONES, End::Complete, &[]);
    let (new, maybe) = devices.arrived(PHONES, seen(DeviceKind::Camera, KeyIs::Pairing, "mine", "Phone"), T0).unwrap();
    assert_eq!(maybe, vec![id]);

    let links = devices.forget(Who::Person, again).unwrap();
    assert_eq!(links.iter().map(|l| l.key.clone().unwrap()).collect::<Vec<_>>(), ["guest", "guest-2"], "the app can end both pairings");
    assert_eq!((devices.list().len(), devices.row(id).is_none(), devices.get(again).is_none()), (2, true, true));
    assert!(devices.row(new).unwrap().maybe.is_empty() && devices.row(behind).unwrap().through.is_none());
    assert!(!serde_json::to_string(&devices).unwrap().contains("guest"));
    // A phone that is still paired comes back as a new one.
    shown(&mut devices, PHONES, End::Complete, &[&guest]);
    assert_ne!(devices.find(PHONES, "guest"), Some(id));
}

#[test]
fn a_new_kind_of_device_is_only_a_new_provider() {
    let mut devices = Registry::default();
    let arm = Seen { key_is: KeyIs::Serial, ..seen(DeviceKind::Motor, KeyIs::Serial, "arm-1", "Camera arm") };
    shown(&mut devices, "robot-arm-nobody-knows", End::Complete, &[&arm]);
    let id = devices.find("robot-arm-nobody-knows", "arm-1").unwrap();
    let load = Ability { what: What::Other("payload".into()), value: Some(Shape::Fact { value: Setting::Text("2 kg".into()) }), ..ability(Word::Power, "", Answer::Yes, None, Source::Maker) };
    devices.learn(Who::Program, id, vec![load], T0).unwrap();
    let row = devices.row(id).unwrap();
    assert_eq!((row.name.as_str(), row.connection(), row.controls().len()), ("Camera arm", Connected, 0));
    assert!(row.sheet().iter().any(|l| l.what == What::Other("payload".into()) && l.words.contains("2 kg") && l.mark == Mark::Documented));
}

fn used(source: &str, key: &str) -> Use {
    Use { provider: WEBCAMS.into(), source: source.into(), device: Seen { live: Live::default(), ..seen(DeviceKind::Camera, KeyIs::Port, key, "Webcam") } }
}

#[test]
fn an_obs_source_is_a_use_and_never_a_device() {
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&seen(DeviceKind::Camera, KeyIs::Port, "usb-1", "Webcam")]);
    let id = devices.find(WEBCAMS, "usb-1").unwrap();
    devices.uses(vec![used("Bench close", "usb-1"), used("Bench wide", "usb-1")], T0);
    let row = devices.row(id).unwrap();
    assert_eq!((devices.list().len(), row.sources.clone(), row.connection()), (1, vec!["Bench close".to_string(), "Bench wide".to_string()], Connected));
    devices.uses(vec![], T0);
    assert!(devices.row(id).unwrap().sources.is_empty());
}

#[test]
fn a_camera_that_only_a_scene_knows_is_listed_and_never_called_connected() {
    // It is unplugged when Studio makes its first list.
    let mut devices = Registry::default();
    devices.uses(vec![used("Bench close", "usb-7")], T0);
    let id = devices.find(WEBCAMS, "usb-7").unwrap();
    let row = devices.row(id).unwrap();
    assert_eq!((row.sources.clone(), row.connection(), devices.get(id).unwrap().last_seen), (vec!["Bench close".to_string()], Unknown, None));
    shown(&mut devices, WEBCAMS, End::Complete, &[]);
    assert_eq!((devices.row(id).unwrap().connection(), devices.get(id).unwrap().last_seen), (Away, None));

    // It was moved to another port long ago, and the scene still names the old one. Studio does not list it twice in
    // silence: "A scene uses a webcam that is not here. Is it this one?"
    let webcam = |port: &str| seen(DeviceKind::Camera, KeyIs::Port, port, "Webcam");
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-2")]);
    let here = devices.find(WEBCAMS, "usb-2").unwrap();
    devices.rename(Who::Person, here, "Side camera", "Side").unwrap();
    devices.uses(vec![used("Bench close", "usb-7")], T0);
    let named = devices.find(WEBCAMS, "usb-7").unwrap();
    assert!(devices.list().iter().all(|r| r.maybe.is_empty()), "nobody has looked yet whether it is here");
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-2")]);
    assert_eq!((devices.row(named).unwrap().maybe, devices.row(here).unwrap().maybe), (vec![here], vec![]));
    devices.same(Who::Person, named, here).unwrap();
    let rows = devices.list();
    assert_eq!((rows.len(), rows[0].id, rows[0].name.as_str(), rows[0].connection(), rows[0].sources.len()), (1, here, "Side camera", Connected, 1));

    // At the very first start the scene is read before the first list. That is one question too, and not two.
    let mut devices = Registry::default();
    devices.uses(vec![used("Bench close", "usb-7")], T0);
    for _ in 0..2 {
        shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-2")]);
        assert_eq!(devices.list().iter().map(|r| r.maybe.len()).sum::<usize>(), 1);
    }
}

#[test]
fn a_new_scene_does_not_ask_an_answered_question_again() {
    let webcam = |port: &str| seen(DeviceKind::Camera, KeyIs::Port, port, "Webcam");
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-1")]);
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-3")]);
    let here = devices.find(WEBCAMS, "usb-3").unwrap();
    devices.another(Who::Person, here).unwrap();
    devices.uses(vec![used("Bench close", "usb-7")], T0);
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-3")]);
    let named = devices.find(WEBCAMS, "usb-7").unwrap();
    assert_eq!((devices.row(here).unwrap().maybe, devices.row(named).unwrap().maybe), (vec![], vec![here]));
    devices.another(Who::Person, named).unwrap();
    devices.uses(vec![used("Bench close", "usb-7"), used("Bench wide", "usb-7")], T0);
    shown(&mut devices, WEBCAMS, End::Complete, &[&webcam("usb-3")]);
    assert!(devices.list().iter().all(|r| r.maybe.is_empty()));
}

#[test]
fn a_project_with_another_phone_address_asks_at_once() {
    // DroidCam never says which phones are here, so waiting for a complete look would mean never asking.
    let used = |address: &str| Use { provider: "droidcam".into(), source: address.into(), device: Seen { live: Live::default(), ..seen(DeviceKind::Camera, KeyIs::Address, address, "Phone") } };
    let find = |devices: &Registry, address: &str| devices.find("droidcam", address).unwrap();
    let mut devices = Registry::default();
    devices.uses(vec![used("192.0.2.20:4747"), used("192.0.2.21:4747")], T0);
    assert!(devices.list().iter().all(|r| r.maybe.is_empty()), "two phones in one project are two");
    let (front, side) = (find(&devices, "192.0.2.20:4747"), find(&devices, "192.0.2.21:4747"));
    devices.uses(vec![used("192.0.2.20:4747"), used("192.0.2.77:4747")], T0);
    let new = find(&devices, "192.0.2.77:4747");
    assert_eq!((devices.row(new).unwrap().maybe, devices.row(front).unwrap().maybe), (vec![side], vec![]));
    devices.another(Who::Person, new).unwrap();
    devices.uses(vec![used("192.0.2.77:4747")], T0);
    assert!(devices.list().iter().all(|r| r.maybe.is_empty()));
}

#[test]
fn a_phone_on_the_cable_and_on_wifi_is_one_question() {
    // DroidCam knows a phone by its serial number on the cable, and only by its address through Wi-Fi.
    const DROIDCAM: &str = "droidcam";
    let cable = |key: &str| seen(DeviceKind::Camera, KeyIs::Serial, key, "Phone");
    let wifi = |address: &str| at(address, seen(DeviceKind::Camera, KeyIs::Address, address, "Phone"));
    let used = |seen: Seen| Use { provider: DROIDCAM.into(), source: "Side".into(), device: Seen { live: Live::default(), ..seen } };
    let maybe = |devices: &Registry, key: &str| devices.row(devices.find(DROIDCAM, key).unwrap()).unwrap().maybe;

    let mut devices = Registry::default();
    shown(&mut devices, DROIDCAM, End::Partial, &[&cable("usb:1")]);
    let phone = devices.find(DROIDCAM, "usb:1").unwrap();
    let (typed, asked) = devices.arrived(DROIDCAM, wifi("192.0.2.20:4747"), T0).unwrap();
    assert_eq!(asked, vec![phone], "it can still be on the cable while the person types its address");
    devices.same(Who::Person, typed, phone).unwrap();
    let rows = devices.list();
    assert_eq!((rows.len(), rows[0].id, rows[0].twice), (1, phone, false), "one phone in two ways is no contradiction");
    let (new, asked) = devices.arrived(DROIDCAM, wifi("192.0.2.66:4747"), T0).unwrap();
    assert_eq!(asked, vec![phone], "it has a new address");
    devices.another(Who::Person, new).unwrap();
    shown(&mut devices, DROIDCAM, End::Partial, &[&cable("usb:1"), &cable("usb:2")]);
    assert_eq!(maybe(&devices, "usb:2"), vec![new], "another serial number is another phone, but it could be the one with the other address");

    // The other way round: known by its address, then on the cable for the first time.
    let mut listed = Registry::default();
    listed.uses(vec![used(wifi("192.0.2.20:4747"))], T0);
    let known = listed.find(DROIDCAM, "192.0.2.20:4747").unwrap();
    let mut switched = listed.clone();
    shown(&mut listed, DROIDCAM, End::Partial, &[&cable("usb:1")]);
    assert_eq!(maybe(&listed, "usb:1"), vec![known]);
    switched.uses(vec![used(cable("usb:1"))], T0);
    assert_eq!(maybe(&switched, "usb:1"), vec![known], "the project now names it by its serial number");

    // An answer counts in both directions, also for a phone that was listed before anybody typed an address.
    let mut answered = Registry::default();
    shown(&mut answered, DROIDCAM, End::Partial, &[&cable("usb:1")]);
    shown(&mut answered, DROIDCAM, End::Partial, &[&cable("usb:1"), &cable("usb:2")]);
    let (new, asked) = answered.arrived(DROIDCAM, wifi("192.0.2.20:4747"), T0).unwrap();
    assert_eq!(asked.len(), 2);
    answered.another(Who::Person, new).unwrap();
    shown(&mut answered, DROIDCAM, End::Partial, &[&cable("usb:1"), &cable("usb:2")]);
    assert!(answered.list().iter().all(|r| r.maybe.is_empty()), "it is not asked again the other way round");

    // Two that one project uses side by side are two.
    let mut both = Registry::default();
    both.uses(vec![used(cable("usb:1")), used(wifi("192.0.2.20:4747"))], T0);
    shown(&mut both, DROIDCAM, End::Partial, &[&cable("usb:1")]);
    assert!(both.list().iter().all(|r| r.maybe.is_empty()));
}

#[test]
fn only_the_person_names_joins_and_forgets() {
    let mut devices = Registry::default();
    shown(&mut devices, WEBCAMS, End::Complete, &[&seen(DeviceKind::Camera, KeyIs::Port, "a", "A"), &seen(DeviceKind::Camera, KeyIs::Port, "b", "B")]);
    let (a, b) = (devices.find(WEBCAMS, "a").unwrap(), devices.find(WEBCAMS, "b").unwrap());
    let before = devices.clone();
    for who in [Who::Assistant, Who::Program] {
        assert!(devices.rename(who, a, "X", "").is_err());
        assert!(devices.same(who, a, b).is_err());
        assert!(devices.another(who, a).is_err());
        assert!(devices.split(who, a).is_err());
        assert!(devices.forget(who, a).is_err());
        assert!(devices.address(who, a, "192.0.2.1").is_err());
        assert!(devices.plug(who, a, Some(Through { device: b, input: String::new() })).is_err());
        assert!(devices.add(who, DeviceKind::Camera, "X", "", T0).is_err());
    }
    assert_eq!(devices, before);
}
