//! What the readers make of the lists and reports that the other programs already write. Both reports come from a
//! fake camera, not from a phone.
mod common;
use common::*;
use serde_json::{json, Value};
use studio_room::{
    readers::{camera_link, obs},
    Connection::*,
    *,
};

fn report(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/files/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
}

fn row(id: &str, online: Value, stage: Value) -> Value {
    json!({"id": id, "name": "Front phone", "role": "Main", "system": "iPhone 18 Pro Max", "seen": 1_798_085_160_688_u64, "online": online, "stage": stage})
}

#[test]
fn phones_come_in_as_they_are() {
    let mut devices = Registry::default();
    let list = json!([
        row("d2d522c84f520238", json!(true), json!({"stage": "problem", "done": 0, "total": 0, "text": "The camera stopped"})),
        row("aaaaaaaaaaaaaaaa", json!(false), Value::Null),
    ]);
    let look = camera_link::look(&list, T0).unwrap();
    assert_eq!((look.end.clone(), look.seen.len()), (End::Complete, 2));
    devices.look(look).unwrap();
    let front = devices.row(devices.find(camera_link::PROVIDER, "d2d522c84f520238").unwrap()).unwrap();
    assert_eq!((front.name.as_str(), front.role.as_str(), front.connection()), ("Front phone", "Main", Connected));
    assert_eq!((front.entries[0].live.health, front.entries[0].live.why.as_str()), (Health::Problem, "The camera stopped"));
    assert_eq!(front.entries[0].link.as_ref().unwrap().says.model, "iPhone 18 Pro Max");
    let other = devices.row(devices.find(camera_link::PROVIDER, "aaaaaaaaaaaaaaaa").unwrap()).unwrap();
    assert_eq!(other.connection(), Away);

    // The program as it is today does not say publicly who is online. Then nobody is called away.
    let mut without = list.clone();
    without[1].as_object_mut().unwrap().remove("online");
    let look = camera_link::look(&without, T0).unwrap();
    assert_eq!((look.end.clone(), look.seen[1].live.connection), (End::Partial, Unknown));

    // The hash of a pairing secret stays out, even if somebody hands over a whole row of the phone program.
    let mut whole = list.clone();
    whole[0]["secret"] = "5f4dcc3b5aa765d61d8327deb882cf99".into();
    devices.look(camera_link::look(&whole, T0).unwrap()).unwrap();
    assert!(!serde_json::to_string(&devices).unwrap().contains("5f4dcc3b"));
    for wrong in [json!({}), json!([{"name": "No id"}]), json!([7]), Value::Null] {
        assert!(camera_link::look(&wrong, T0).is_err(), "{wrong}");
    }
}

#[test]
fn a_phone_that_is_working_is_in_use() {
    let live = |online: Value, stage: Value| camera_link::seen(&row("d2d522c84f520238", online, stage)).unwrap().live.connection;
    let stage = |name: &str| json!({"stage": name, "done": 1, "total": 2, "text": ""});
    for idle in ["waiting", "ready", "done", "problem"] {
        assert_eq!(live(json!(true), stage(idle)), Connected, "{idle}");
    }
    assert_eq!(live(json!(true), Value::Null), Connected);
    // The last one is invented. A stage that this reader does not know is no reason to touch the phone.
    for working in ["sizes", "formats", "recording", "sending", "checking", "a later stage"] {
        assert_eq!(live(json!(true), stage(working)), InUse, "{working}");
        assert_eq!([live(json!(false), stage(working)), live(Value::Null, stage(working))], [Away, Unknown], "{working}");
    }
}

#[test]
fn a_phone_that_pairs_again_goes_the_whole_way() {
    let mut devices = Registry::default();
    let list = |id: &str| json!([row(id, json!(true), Value::Null)]);
    devices.look(camera_link::look(&list("d2d522c84f520238"), T0).unwrap()).unwrap();
    let old = devices.find(camera_link::PROVIDER, "d2d522c84f520238").unwrap();
    let (key, rows) = camera_link::abilities(&report("camera-test.json")).unwrap();
    assert_eq!(devices.find(camera_link::PROVIDER, &key), Some(old), "a report belongs to its pairing");
    devices.learn(Who::Program, old, rows, T0).unwrap();
    // Its storage was cleared. The PC says `paired` with a new id, and Studio asks at that moment.
    devices.look(camera_link::look(&json!([row("d2d522c84f520238", json!(false), Value::Null)]), T0).unwrap()).unwrap();
    let (new, maybe) = devices.arrived(camera_link::PROVIDER, camera_link::seen(&row("bbbbbbbbbbbbbbbb", json!(true), Value::Null)).unwrap(), T0).unwrap();
    assert_eq!(maybe, vec![old]);
    devices.same(Who::Person, new, old).unwrap();
    let row = devices.row(new).unwrap();
    assert_eq!((row.id, row.entries.len()), (old, 2));
    assert_eq!(row.fact("fake_device_0", Word::RecordedPicture).unwrap().1.mark(), Mark::Measured);
}

#[test]
fn a_camera_test_becomes_facts_and_no_control() {
    let (key, rows) = camera_link::abilities(&report("camera-test.json")).unwrap();
    assert_eq!(key, "d2d522c84f520238");
    let mut devices = Registry::default();
    let seen_ = Seen { key: Some(key), ..seen(DeviceKind::Camera, KeyIs::Pairing, "", "Front phone") };
    devices.look(look(camera_link::PROVIDER, End::Complete, vec![seen_])).unwrap();
    let id = devices.list()[0].id;
    devices.learn(Who::Program, id, rows, T0).unwrap();
    let row = devices.row(id).unwrap();
    let part = "fake_device_0";

    // What the file held counts, not what the page counted.
    let (_, file) = row.fact(part, Word::RecordedPicture).unwrap();
    let Some(Shape::Fact { value: Setting::Picture(p) }) = &file.value else { panic!("{file:?}") };
    assert_eq!((file.mark(), p.width, p.height), (Mark::Measured, 1920, 1080));
    assert!((p.fps.unwrap() - 16.502).abs() < 0.001);
    let said = |word: Word| match &row.fact(part, word).unwrap().1 {
        Ability { value: Some(Shape::Fact { value }), known, .. } => (value.to_string(), known.by.mark()),
        other => panic!("{other:?}"),
    };
    assert_eq!(said(Word::RecordedSound), ("AAC, 44.1 kHz, 2 channels".into(), Mark::Measured));
    assert_eq!(said(Word::RecordedFormat), ("H.264 High in MP4".into(), Mark::Measured));

    let (_, picture) = row.fact(part, Word::Picture).unwrap();
    let Some(Shape::Tried { list }) = &picture.value else { panic!("{picture:?}") };
    assert_eq!((picture.known.by, picture.known.when, list.len()), (Source::Frames, 1_798_085_210_701, 5));
    // 4K at 60 was asked for and 19.8 frames came. No size in this report reached 90 %.
    assert!(list.iter().all(|t| t.works == Some(false) && t.got.is_some()), "{list:?}");

    let (_, format) = row.fact(part, Word::Format).unwrap();
    let Some(Shape::Tried { list }) = &format.value else { panic!("{format:?}") };
    assert_eq!((format.mark(), list.len(), list.iter().filter(|t| t.works == Some(true)).count()), (Mark::Documented, 6, 5));
    assert_eq!(list[0].works, None, "the browser does not offer it, so it was never tried");

    let (_, focus) = row.fact(part, Word::Focus).unwrap();
    assert_eq!((focus.answer, focus.known.by), (Answer::Yes, Source::Browser));
    for word in [Word::Zoom, Word::Torch, Word::WhiteBalance] {
        let (_, fact) = row.fact(part, word).unwrap();
        assert_eq!((fact.answer, fact.mark()), (Answer::Unknown, Mark::Unknown), "not offered by this browser is not a no");
    }
    let (_, storage) = row.fact("", Word::Storage).unwrap();
    assert!(storage.known.name.contains("not free space"), "{}", storage.known.name);
    assert_eq!(row.controls(), vec![], "no phone can be sent a setting today");
    assert!(row.sheet().len() >= 12);

    // The app hands over every report again at each start, newest first or not. That changes nothing.
    let all = ["camera-test-whole.json", "camera-test.json", "camera-test-unsure.json", "camera-test-interrupted.json", "camera-test-not-whole.json"];
    let learn = |devices: &mut Registry, name: &&str| devices.learn(Who::Program, id, camera_link::abilities(&report(name)).unwrap().1, 1_900_000_000_000).unwrap();
    let as_saved = |devices: &Registry| serde_json::to_value(devices).unwrap();
    all.iter().for_each(|name| learn(&mut devices, name));
    let once = as_saved(&devices);
    assert_eq!(devices.row(id).unwrap().controls(), vec![]);
    for name in all.iter().rev().chain(&all) {
        learn(&mut devices, name);
        assert_eq!(as_saved(&devices), once, "{name}");
    }
}

#[test]
fn a_report_that_was_cut_short_or_is_odd() {
    let (_, rows) = camera_link::abilities(&report("camera-test-interrupted.json")).unwrap();
    assert!(rows.iter().filter(|r| r.known.by != Source::Nobody).all(|r| r.known.name.contains("interrupted")), "{rows:#?}");
    let base = report("camera-test.json");
    let changed = |edit: &dyn Fn(&mut Value)| {
        let mut r = base.clone();
        edit(&mut r);
        camera_link::abilities(&r)
    };
    assert!(changed(&|r| r["version"] = json!(2)).is_err(), "nobody knows version 2 yet");
    assert!(changed(&|r| r["about"]["device"] = json!("")).is_err());
    assert!([json!("yesterday"), json!(0)].into_iter().all(|when| changed(&|r| r["about"]["started"] = when.clone()).is_err()), "nobody knows when it was");
    // A report without a file says nothing about recording.
    let (_, rows) = changed(&|r| r["measured_in_file"] = Value::Null).unwrap();
    assert!(rows.iter().all(|r| r.word() != Some(Word::RecordedPicture)));
    // 0 means that nobody could count, and nothing means that it was refused.
    let (_, rows) = changed(&|r| {
        r["reported_by_browser"]["modes"][0]["delivered"] = json!({"width": 3840, "height": 2160, "fps": 0});
        r["reported_by_browser"]["modes"][1]["delivered"] = Value::Null;
        r["reported_by_browser"]["modes"][1]["reason"] = json!("It did not start");
        r["reported_by_browser"]["modes"][2]["delivered"] = json!({"width": 1080, "height": 1920, "fps": 29.9});
    })
    .unwrap();
    let tried = rows.iter().find_map(|r| match (&r.value, r.word()) { (Some(Shape::Tried { list }), Some(Word::Picture)) => Some(list), _ => None }).unwrap();
    assert_eq!([tried[0].works, tried[1].works, tried[2].works], [None, Some(false), Some(true)], "upright is the same size");
    assert_eq!(tried[1].why, "It did not start");
    // Zoom and light, in the words of the page.
    let (_, rows) = changed(&|r| {
        r["reported_by_browser"]["controls"]["zoom"] = json!({"offered": true, "worked": ["1 to 2"], "refused": []});
        r["reported_by_browser"]["controls"]["torch"] = json!({"offered": true, "worked": ["on"], "refused": ["off"]});
    })
    .unwrap();
    let of = |w: Word| rows.iter().find(|r| r.word() == Some(w)).unwrap();
    assert!(matches!(&of(Word::Zoom).value, Some(Shape::Tried { list }) if list[0].asked == Setting::Number(2.0) && list[0].works == Some(true)));
    assert!(matches!(&of(Word::Torch).value, Some(Shape::Tried { list }) if list.len() == 2 && list[0].asked == Setting::On(true)));
    assert!(rows.iter().all(|r| r.set.is_none()));
}

#[test]
fn the_lists_of_obs_become_devices_without_the_made_up_ones() {
    let list = json!({
        "obs_live": true, "dshow_loaded": true, "droidcam_loaded": true, "droidcam_source_created": true,
        "connected_cameras": [
            {"device_id": "droidcam_obs", "name": "iPhone Main (DroidCam)", "kind": "droidcam_obs"},
            {"device_id": "Webcam:usb-1", "name": "Webcam", "kind": "dshow_input"},
            {"device_id": "Capture card:usb-2", "name": "Capture card", "kind": "dshow_input"},
            {"device_id": "monitor_capture", "name": "Display Capture", "kind": "monitor_capture"},
        ],
        "droidcam_devices": [{"device_id": "dev_id_wifi", "name": "[Use WiFi]"}, {"device_id": "00008150-1", "name": "iPhone (USB)"}],
        "display_monitors": [{"device_id": "monitor-1", "name": "Left screen: 2560x1440"}],
        "module_failures": [],
    });
    let mut devices = Registry::default();
    for look in obs::cameras(&list, T0) {
        assert_eq!(look.end, if look.provider == obs::DROIDCAM { End::Partial } else { End::Complete }, "{}", look.provider);
        devices.look(look).unwrap();
    }
    let names: Vec<String> = devices.list().iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["Webcam", "Capture card", "Left screen: 2560x1440", "iPhone (USB)"]);
    // Studio renews that list only when the person looks for phones, so an old list does not call one connected.
    let cable = devices.find(obs::DROIDCAM, "usb:00008150-1").unwrap();
    assert_eq!(devices.row(cable).unwrap().connection(), Unknown);
    devices.look(obs::phones(&list, T0)).unwrap();
    assert_eq!((devices.row(cable).unwrap().connection(), devices.list().len()), (Connected, 4));
    // Windows says that a webcam is there. Whether its picture is good is another matter.
    let webcam = devices.row(devices.find(obs::CAMERAS, "Webcam:usb-1").unwrap()).unwrap();
    assert_eq!((webcam.connection(), webcam.entries[0].live.health), (Connected, Health::Unknown));

    // A list whose part of OBS did not load says nothing about any device.
    let mut broken = list.clone();
    broken["dshow_loaded"] = json!(false);
    broken["connected_cameras"] = json!([]);
    for look in obs::cameras(&broken, T0 + 1) {
        devices.look(look).unwrap();
    }
    let webcam = devices.row(devices.find(obs::CAMERAS, "Webcam:usb-1").unwrap()).unwrap();
    assert_eq!((webcam.connection(), webcam.entries[0].live.why.is_empty()), (Unknown, false));
    // Without OBS the app answers with empty lists. Nobody is called away because of that.
    for silent in [Value::Null, json!({"connected_cameras": [], "microphones": [], "display_monitors": []}), json!({"obs_live": true})] {
        assert!(obs::cameras(&silent, T0).iter().all(|l| l.provider == obs::DROIDCAM || matches!(l.end, End::Failed(_))), "{silent}");
        assert!(matches!(obs::microphones(&silent, T0).end, End::Failed(_)), "{silent}");
    }
    let sound = obs::microphones(&json!({"obs_live": true, "microphones": [{"device_id": "default", "name": "Default"}, {"device_id": "{0.0.1.00000000}.{m1}", "name": "Microphone (USB)"}]}), T0);
    assert_eq!((sound.end.clone(), sound.seen.len(), sound.seen[0].kind), (End::Complete, 1, DeviceKind::Microphone), "\"default\" is a choice and no device");
}

#[test]
fn a_phone_that_is_only_in_a_scene_is_found_there() {
    let sources = json!([
        {"kind": "dshow_input", "name": "Bench close", "settings": {"video_device_id": "HD Cam#3A 2:usb-1"}},
        {"kind": "droidcam_obs", "name": "Phone side", "settings": {"wifi_ip": "192.0.2.20", "app_port": 4747, "cur_dev_type": 1}},
        {"kind": "droidcam_obs", "name": "Phone cable", "settings": {"cur_dev_type": 2, "cur_dev_id": "00008150-1"}},
        {"kind": "droidcam_obs", "name": "Phone without address", "settings": {"cur_dev_id": "dev_id_wifi", "cur_dev_type": 1}},
        {"kind": "droidcam_obs", "name": "Cable without phone", "settings": {"cur_dev_id": "dev_id_wifi", "cur_dev_type": 2}},
        {"kind": "monitor_capture", "name": "Left screen", "settings": {"monitor_id": "monitor-1"}},
        {"kind": "monitor_capture", "name": "No screen chosen", "settings": {"monitor_id": "DUMMY"}},
        {"kind": "wasapi_input_capture", "name": "Voice", "settings": {"device_id": "{m1}"}},
        {"kind": "wasapi_input_capture", "name": "Any voice", "settings": {"device_id": "default"}},
        {"kind": "wasapi_process_output_capture", "name": "Music", "settings": {"window": "Song:Window:Player.exe"}},
        {"kind": "text_gdiplus_v3", "name": "Title", "settings": {"text": "Hello"}},
        {"kind": "browser_source", "name": "Web page", "settings": {"url": "https://example.com"}},
        {"name": "Nothing"},
    ]);
    let uses = obs::sources(&sources);
    let found: Vec<(&str, &str, DeviceKind, &str)> = uses.iter().map(|u| (u.provider.as_str(), u.device.key.as_deref().unwrap(), u.device.kind, u.source.as_str())).collect();
    assert_eq!(found, [
        (obs::CAMERAS, "HD Cam#3A 2:usb-1", DeviceKind::Camera, "Bench close"),
        (obs::DROIDCAM, "192.0.2.20:4747", DeviceKind::Camera, "Phone side"),
        (obs::DROIDCAM, "usb:00008150-1", DeviceKind::Camera, "Phone cable"),
        (obs::SCREENS, "monitor-1", DeviceKind::Screen, "Left screen"),
        (obs::SOUND, "{m1}", DeviceKind::Microphone, "Voice"),
        (obs::APP_SOUND, "player.exe", DeviceKind::Sound, "Music"),
    ]);
    let mut devices = Registry::default();
    devices.uses(uses, T0);
    let side = devices.row(devices.find(obs::DROIDCAM, "192.0.2.20:4747").unwrap()).unwrap();
    assert_eq!((side.sources.clone(), side.connection()), (vec!["Phone side".to_string()], Unknown), "being in a scene is not being connected");
    let names: Vec<String> = devices.list().iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["HD Cam: 2", "Phone through DroidCam", "Phone through DroidCam", "Screen", "Microphone", "Player.exe"]);
    assert!(obs::sources(&Value::Null).is_empty());
}

/// What the person reads about the recordings of one phone after these camera tests.
fn about_the_recording(tests: &[&Value]) -> (Mark, String) {
    let mut devices = Registry::default();
    devices.look(camera_link::look(&json!([{"id": "a1", "name": "Phone", "role": "Main", "system": "", "online": true, "stage": null}]), T0).unwrap()).unwrap();
    let id = devices.find(camera_link::PROVIDER, "a1").unwrap();
    for test in tests {
        devices.learn(Who::Program, id, camera_link::abilities(test).unwrap().1, 1_900_000_000_000).unwrap();
    }
    let sheet = devices.row(id).unwrap().sheet();
    let line = sheet.into_iter().find(|l| l.what == What::Other(camera_link::PROBLEMS.into())).unwrap();
    (line.mark, line.words)
}

/// The phone program checks the whole file and answers yes, no or unsure. Nobody here answers that a second time.
#[test]
fn a_recording_that_lacks_something_says_so() {
    let (whole, not_whole, unsure) = (report("camera-test-whole.json"), report("camera-test-not-whole.json"), report("camera-test-unsure.json"));
    let (mark, words) = about_the_recording(&[&whole]);
    assert!(mark == Mark::Measured && words.starts_with("none found. "), "{words}");
    let (mark, words) = about_the_recording(&[&not_whole]);
    assert!(mark == Mark::Measured && words.starts_with("The device made 11 pieces, and 4 reached the PC. There is no picture for 26.0 s in all."), "{words}");
    let (mark, words) = about_the_recording(&[&unsure]);
    assert!(mark == Mark::Unknown && words.starts_with("Not known. ") && words.contains("The picture is black or does not change for 5.0 s"), "{words}");
    // Reports from before that check cannot say it, and one that was cut short is no better.
    for old in ["camera-test.json", "camera-test-interrupted.json"] {
        let (mark, words) = about_the_recording(&[&report(old)]);
        assert!(mark == Mark::Unknown && words.contains("does not say whether the recording is whole"), "{words}");
    }
    // A later test counts, also when it is less sure.
    let later = |of: &Value| {
        let mut r = of.clone();
        r["about"]["started"] = json!(1_799_000_000_000_u64);
        r
    };
    assert_eq!(about_the_recording(&[&whole, &later(&unsure)]).0, Mark::Unknown);
    assert!(about_the_recording(&[&not_whole, &later(&whole)]).1.starts_with("none found. "));

    let rows = |of: &Value, edit: &dyn Fn(&mut Value)| {
        let mut r = of.clone();
        edit(&mut r);
        camera_link::abilities(&r).unwrap().1
    };
    let problems = |of: &Value, edit: &dyn Fn(&mut Value)| {
        let mut r = of.clone();
        edit(&mut r);
        about_the_recording(&[&r])
    };
    assert!(problems(&not_whole, &|r| r["why"] = json!("")).1.starts_with("The recording is not whole. "));
    for of in [&whole, &unsure] {
        let (mark, words) = problems(of, &|r| r["measured_in_file"]["damage"] = json!(["A frame is broken."]));
        assert!(mark == Mark::Measured && words.starts_with("A frame is broken. "), "{words}");
    }
    // When the size changed, there is no one picture size to state.
    let two_sizes = |r: &mut Value| r["measured_in_file"]["sizes"] = json!([{"width": 1920, "height": 1080, "pictures": 400}, {"width": 1280, "height": 720, "pictures": 85}]);
    assert!(rows(&whole, &two_sizes).iter().all(|r| r.word() != Some(Word::RecordedPicture)));
    assert!(problems(&whole, &two_sizes).1.starts_with("The picture size changed: 1920 × 1080, 1280 × 720. "));
    // Lost pictures make the rate of the file small. That is no rate of the phone.
    let rate = |of: &Value| rows(of, &|_| {}).iter().find_map(|r| match (&r.value, r.word()) { (Some(Shape::Fact { value: Setting::Picture(p) }), Some(Word::RecordedPicture)) => Some((p.width, p.fps)), _ => None }).unwrap();
    assert_eq!((rate(&not_whole), rate(&whole).1.map(f64::round)), ((3840, None), Some(28.0)));
    // No sound in a whole recording is a no. In one that was cut short it says nothing.
    let sound = |cut: bool| rows(&not_whole, &|r| {
        r["measured_in_file"]["audio"] = Value::Null;
        r["about"]["interrupted"] = json!(cut);
    }).into_iter().find(|r| r.word() == Some(Word::RecordedSound)).map(|r| r.answer);
    assert_eq!((sound(false), sound(true)), (Some(Answer::No), None));
}
