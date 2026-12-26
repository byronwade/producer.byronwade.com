//! What a screen gets from the library and what it may send back, as JSON. No screen uses it yet.
mod common;
use common::*;
use serde_json::{json, to_value, Value};
use studio_room::{
    readers::{camera_link, obs},
    *,
};

fn text(value: impl serde::Serialize) -> String {
    serde_json::to_string(&value).unwrap()
}

#[test]
fn a_screen_gets_devices_without_keys_ports_and_addresses() {
    let mut devices = Registry::default();
    let phones = json!([{"id": "a1b2c3d4e5f60718", "name": "Front phone", "role": "Main", "system": "iPhone", "online": true, "stage": null}]);
    devices.look(camera_link::look(&phones, T0).unwrap()).unwrap();
    let webcam = Seen { place: "Port_#0003.Hub_#0001".into(), ..seen(DeviceKind::Camera, KeyIs::Serial, "SERIAL-9F3A", "Desk camera") };
    devices.look(look("windows", End::Complete, vec![webcam])).unwrap();
    for word in [Word::Zoom, Word::Torch] {
        let value = if word == Word::Zoom { Shape::Range { min: 1.0, max: 5.0, step: None } } else { Shape::Switch {} };
        let id = devices.find("windows", "SERIAL-9F3A").unwrap();
        devices.learn(Who::Program, id, vec![settable(word, value)], T0).unwrap();
    }
    let rows = devices.list();
    let all = text(&rows);
    for secret in ["a1b2c3d4e5f60718", "SERIAL-9F3A", "Port_#0003"] {
        assert!(!all.contains(secret), "{secret} in {all}");
    }
    let camera = rows.iter().find(|r| r.name == "Desk camera").unwrap();
    let shown = to_value(camera).unwrap();
    assert_eq!((&shown["kind"], &shown["name"], &shown["stay_put"]), (&json!("camera"), &json!("Desk camera"), &json!(false)));
    let entry = &shown["entries"][0];
    assert_eq!((&entry["live"]["connection"], &entry["live"]["health"], &entry["link"]), (&json!("connected"), &json!("good"), &json!({"provider": "windows", "key_is": "serial", "says": {"name": "Desk camera"}})));

    let controls = to_value(camera.controls()).unwrap();
    assert_eq!((controls.as_array().unwrap().len(), &controls[0]["entry"], &controls[0]["ability"]["what"]), (2, &json!(camera.entries[0].id), &json!("zoom")));
    let sheet = to_value(camera.sheet()).unwrap();
    let line = |what: &str| sheet.as_array().unwrap().iter().find(|l| l["what"] == what).unwrap().clone();
    assert_eq!([&line("zoom")["mark"], &line("focus")["mark"]], ["documented", "unknown"]);
    assert_eq!([&line("zoom")["when"], &line("focus")["when"]], [&json!(T0), &Value::Null]);

    // A phone that only an OBS scene names, by its address.
    let scene = json!([{"name": "Overhead", "kind": "droidcam_obs", "settings": {"cur_dev_type": 1, "wifi_ip": "192.0.2.7", "app_port": 4747}}]);
    devices.uses(obs::sources(&scene), T0);
    let rows = devices.list();
    assert!(rows.iter().any(|r| r.sources == ["Overhead"]) && !text(&rows).contains("192.0.2.7"));
}

#[test]
fn a_screen_gets_answers_about_the_room() {
    let camera = known_front();
    let bench = thing(ThingKind::Bench, "Workbench", [0.0, 0.0, 0.0]);
    let room = room_with(&[&camera, &bench]);
    let none = Registry::default();
    let verdict = |room: &Room| to_value(room.judge(&none, Who::Assistant, &go(camera.id, Way::back(), 0.30))).unwrap();
    assert_eq!(verdict(&room), json!({"says": "no_limit", "limit": null, "because": "No limit against it. Not checked: Workbench.", "unchecked": [bench.id], "moves": true}));
    let wall = blocked(camera.id, Way::back(), Measure::tape(0.10, 0.01), "Wall");
    let walled = limit(&room, &wall);
    assert_eq!(verdict(&walled), json!({"says": "no", "limit": wall.id, "because": "You said: Wall", "unchecked": [], "moves": true}));
    let free = to_value(walled.free(&none, Who::Assistant, camera.id, 0.30)).unwrap();
    assert_eq!((free.as_array().unwrap().len(), &free[0]["way"]["words"], &free[1]["far"], &free[1]["verdict"]["says"]), (6, &json!("back"), &json!(0.30), &json!("no_limit")));

    let off = Switches { records: Some(false), enabled: false, power: Some(Power::Off), ..camera.switches.clone() };
    assert_eq!(to_value(camera.wishes(&off, None, false)).unwrap(), json!([{"next_take": false}, "stop_using", {"power_by_hand": false}]));
    assert_eq!(to_value(camera.wishes(&off, None, true)).unwrap(), json!([{"next_take": false}, "ask_before_stopping"]));
    assert_eq!(to_value(Outcome::Sent.shown(&Setting::Number(50.0), Reply::Never, None)).unwrap()["mark"], "unknown");

    let taped = Distance { id: Id::new_v4(), from: Spot { thing: camera.id, point: Point::At }, to: Spot { thing: bench.id, point: Point::At }, along_floor: true, length: Measure::tape(1.2, 0.01) };
    let compared = to_value(person(&room, Change::PutDistance { distance: taped }).compare()).unwrap();
    assert_eq!((&compared[0]["says"], &compared[0]["tape"]), (&json!("agrees"), &json!(1.2)));
}

#[test]
fn an_answer_and_a_change_come_from_a_page() {
    let id = Id::new_v4();
    for (sent, said) in [
        (json!("dont_want"), Said::DontWant),
        (json!("lock"), Said::Lock),
        (json!("no"), Said::No),
        (json!({"not_possible": {"because": "There's a wall behind it."}}), not_possible(None, "There's a wall behind it.")),
        (
            json!({"not_possible": {"because": "10 cm", "in_the_way": id, "rule": {"kind": "blocked", "toward": to_value(Way::back()).unwrap(), "clear": {"how": "typed", "value": 0.1, "as_typed": "10 cm", "by": "person", "when": 0}}}}),
            Said::NotPossible { rule: Some(Rule::Blocked { toward: Way::back(), clear: Measure::typed(0.1, None, "10 cm"), after: Default::default() }), because: "10 cm".into(), in_the_way: Some(id) },
        ),
    ] {
        assert_eq!(serde_json::from_value::<Said>(sent.clone()).unwrap(), said, "{sent}");
        assert_eq!(serde_json::from_value::<Said>(to_value(&said).unwrap()).unwrap(), said);
    }
    // Nothing that a page sends is dropped without a word, and it does not say who is asking.
    for wrong in [json!("yes"), json!({"no": {"because": "The wall"}}), json!({"not_possible": {"because": "The wall", "who": "person"}})] {
        assert!(serde_json::from_value::<Said>(wrong.clone()).is_err(), "{wrong}");
    }
    let several = Change::Several { changes: vec![Change::Name { name: "Garage".into() }, Change::Remove { thing: id }] };
    assert_eq!(serde_json::from_value::<Change>(json!({"do": "several", "changes": [{"do": "name", "name": "Garage"}, {"do": "remove", "thing": id}]})).unwrap(), several);
}

#[test]
fn every_error_has_a_kind_and_words() {
    let all = [Stop::Busy, Stop::Changed, Stop::Newer(2), Stop::Damaged, Stop::Foreign, Stop::Nothing, Stop::Denied, Stop::TooBig, Stop::Refused("Only you can do that.".into()), Stop::Other("The drive is full.".into())];
    let kinds = ["busy", "changed", "newer", "damaged", "foreign", "nothing", "denied", "too_big", "refused", "other"];
    for (stop, kind) in all.iter().zip(kinds) {
        assert_eq!(to_value(stop).unwrap(), json!({"kind": kind, "words": stop.to_string()}));
    }
}
