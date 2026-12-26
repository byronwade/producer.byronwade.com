//! REAL-04: five switches that never touch each other, and locks. That a hidden camera really goes on recording can
//! only be proved with a real take.
mod common;
use common::*;
use studio_room::*;

type Flip = (&'static str, fn(&mut Switches));
const FLIPS: [Flip; 5] = [
    ("shown", |s| s.shown = !s.shown),
    ("records", |s| s.records = s.records.map(|r| !r)),
    ("ai", |s| s.ai = !s.ai),
    ("enabled", |s| s.enabled = !s.enabled),
    ("power", |s| s.power = Some(if s.power == Some(Power::Off) { Power::On } else { Power::Off })),
];

/// The switches as five words, to see which of them differ.
fn differ(a: &Switches, b: &Switches) -> Vec<&'static str> {
    let same = [a.shown == b.shown, a.records == b.records, a.ai == b.ai, a.enabled == b.enabled, a.power == b.power];
    FLIPS.iter().zip(same).filter(|(_, same)| !same).map(|(f, _)| f.0).collect()
}

fn camera_with_power() -> (Registry, Thing) {
    let (mut devices, id) = zoom_camera();
    devices.learn(Who::Program, id, vec![settable(Word::Power, Shape::Switch {})], T0).unwrap();
    (devices, Thing { device: Some(id), ..front() })
}

#[test]
fn each_switch_alone_and_in_pairs_changes_nothing_else() {
    let (devices, camera) = camera_with_power();
    let room = room_with(&[&camera]);
    let row = devices.row(camera.device.unwrap());
    let before = room.thing(camera.id).unwrap().clone();
    for (i, first) in FLIPS.iter().enumerate() {
        for second in &FLIPS[i..] {
            let mut wanted = vec![first.0];
            let next = edit(&room, Who::Person, camera.id, |t| {
                first.1(&mut t.switches);
                if first.0 != second.0 {
                    second.1(&mut t.switches);
                }
            })
            .unwrap();
            if first.0 != second.0 {
                wanted.push(second.0);
            }
            let after = next.thing(camera.id).unwrap();
            assert_eq!(differ(&before.switches, &after.switches), wanted);
            assert_eq!(Thing { switches: before.switches.clone(), ..after.clone() }, before, "{wanted:?} changed something else");

            // Only what really concerns the device is asked for, and during a take nothing that ends it.
            for recording in [true, false] {
                let mut wishes = vec![];
                for flipped in &wanted {
                    match *flipped {
                        "records" => wishes.push(Wish::NextTake(false)),
                        "enabled" | "power" if recording => wishes.push(Wish::AskBeforeStopping),
                        "enabled" => wishes.push(Wish::StopUsing),
                        "power" => wishes.push(Wish::Power(false)),
                        _ => {}
                    }
                }
                wishes.dedup(); // one question, also for both
                assert_eq!(before.wishes(&after.switches, row.as_ref(), recording), wishes, "{wanted:?}");
            }
        }
    }
}

#[test]
fn hiding_a_camera_asks_nothing_of_it() {
    let (devices, camera) = camera_with_power();
    let row = devices.row(camera.device.unwrap());
    for recording in [true, false] {
        let hidden = Switches { shown: false, ..camera.switches.clone() };
        assert_eq!(camera.wishes(&hidden, row.as_ref(), recording), vec![]);
        let hands_off = Switches { ai: false, ..camera.switches.clone() };
        assert_eq!(camera.wishes(&hands_off, row.as_ref(), recording), vec![]);
        // Leaving it out of the next take does not end the one that is running.
        let next = Switches { records: Some(false), ..camera.switches.clone() };
        assert_eq!(camera.wishes(&next, row.as_ref(), recording), vec![Wish::NextTake(false)]);
    }
    let off = Switches { enabled: false, ..camera.switches.clone() };
    assert_eq!(camera.wishes(&off, row.as_ref(), false), vec![Wish::StopUsing]);
    let unused = Thing { switches: off, ..camera.clone() };
    assert_eq!(unused.wishes(&camera.switches, row.as_ref(), false), vec![Wish::Use]);
}

#[test]
fn power_is_only_sent_to_a_device_that_has_it() {
    let (devices, camera) = camera_with_power();
    let (without, _) = zoom_camera();
    let mut unplugged = devices.clone();
    unplugged.look(look("invented", End::Complete, vec![])).unwrap();
    let id = camera.device.unwrap();
    let on = Switches { power: Some(Power::On), ..camera.switches.clone() };
    assert_eq!(camera.wishes(&on, devices.row(id).as_ref(), false), vec![Wish::Power(true)]);
    let other = without.list()[0].clone();
    for row in [Some(other), unplugged.row(id), None] {
        assert_eq!(camera.wishes(&on, row.as_ref(), false), vec![Wish::PowerByHand(true)], "nothing pretends to switch it");
    }
    let leave = Switches { power: Some(Power::Leave), ..on.clone() };
    assert_eq!(Thing { switches: on, ..camera.clone() }.wishes(&leave, devices.row(id).as_ref(), false), vec![]);
    let wall = Thing::new(ThingKind::Wall, "Wall");
    assert_eq!((wall.switches.power, wall.switches.records), (None, None));
}

#[test]
fn a_locked_property_is_safe_from_the_assistant_and_from_programs() {
    let mut camera = front();
    camera.at = Measure::unknown("Not measured");
    let room = room_with(&[&camera]);
    let level = [0.0, 0.0, 0.0, 1.0];
    type Edit = fn(&mut Thing);
    let changes: [(Hold, Edit); 3] = [
        (Hold::At, |t| t.at = Measure::guess([0.0; 3], None, Guess::PictureDepth)),
        (Hold::Turn, |t| t.turn = Measure::guess([0.0, 0.0, 0.0, 1.0], None, Guess::PictureDepth)),
        (Hold::Size, |t| t.size = Measure::guess([0.1; 3], None, Guess::PictureDepth)),
    ];
    for (lock, change) in changes {
        let locked = edit(&room, Who::Person, camera.id, |t| t.locks = [lock].into()).unwrap();
        for who in [Who::Assistant, Who::Program] {
            assert!(edit(&room, who, camera.id, change).is_ok());
            assert!(edit(&locked, who, camera.id, change).is_err(), "{who:?} got past {lock:?}");
            assert!(edit(&locked, who, camera.id, |t| t.locks.clear()).is_err(), "nor can it take the lock off");
        }
        assert!(edit(&locked, Who::Person, camera.id, change).is_ok());
        for (other, change) in changes.iter().filter(|c| c.0 != lock) {
            assert!(edit(&locked, Who::Assistant, camera.id, change).is_ok(), "{lock:?} does not hold {other:?}");
        }
    }
    // A locked setting, and the switch that keeps the assistant away from the whole thing.
    let (devices, id) = zoom_camera();
    let camera = Thing { device: Some(id), ..front() };
    let room = room_with(&[&camera]);
    let zoom = set(camera.id, Word::Zoom, Setting::Number(2.0));
    let says = |room: &Room, who, idea: &Idea| room.judge(&devices, who, idea).says;
    let locked = edit(&room, Who::Person, camera.id, |t| t.locks = [Hold::Setting(Word::Zoom)].into()).unwrap();
    assert_eq!([Who::Person, Who::Assistant, Who::Program].map(|who| says(&locked, who, &zoom)), [Ruling::NoLimit, Ruling::No, Ruling::No]);
    let hands_off = edit(&room, Who::Person, camera.id, |t| t.switches.ai = false).unwrap();
    for idea in [&zoom, &go(camera.id, Way::left(), 0.2), &turn(camera.id, level)] {
        assert_eq!([Who::Person, Who::Assistant].map(|who| says(&hands_off, who, idea)), [Ruling::NoLimit, Ruling::No]);
    }
    assert!(edit(&hands_off, Who::Assistant, camera.id, |t| t.turn = Measure::guess(yaw(3.0), None, Guess::ByEye)).is_err());
}

#[test]
fn a_setting_of_a_whole_device_counts_for_everything_that_it_is() {
    // One phone is a camera and a microphone in this room, and its power is one.
    let (mut devices, id) = zoom_camera();
    let gain = Ability { part: "microphone".into(), ..settable(Word::Gain, Shape::Range { min: -20.0, max: 20.0, step: None }) };
    devices.learn(Who::Program, id, vec![settable(Word::Power, Shape::Switch {}), gain], T0).unwrap();
    let camera = Thing { device: Some(id), part: "back camera".into(), ..front() };
    let microphone = Thing { device: Some(id), part: "microphone".into(), ..thing(ThingKind::Microphone, "Microphone", [0.0, 0.0, 1.0]) };
    let room = room_with(&[&camera, &microphone]);
    let power = Step::Set { on: microphone.id, what: Word::Power, to: Setting::On(false) };
    let off = Idea { steps: vec![power.clone()], words: String::new() };
    let louder = set(microphone.id, Word::Gain, Setting::Number(3.0));
    let says = |room: &Room| [&off, &louder].map(|idea| room.judge(&devices, Who::Assistant, idea).says);
    assert_eq!(says(&room), [Ruling::NoLimit; 2]);

    let locked = edit(&room, Who::Person, camera.id, |t| t.locks = [Hold::Setting(Word::Power), Hold::Setting(Word::Gain)].into()).unwrap();
    let hands_off = edit(&room, Who::Person, camera.id, |t| t.switches.ai = false).unwrap();
    let fixed = limit(&room, &rule(camera.id, Rule::Fixed { what: Hold::Setting(Word::Power) }, "It restarts slowly"));
    let same = Step::Set { on: camera.id, what: Word::Power, to: Setting::On(false) };
    let not_this = limit(&room, &rule(camera.id, Rule::NotThis { step: same }, "It restarts slowly"));
    for room in [locked, hands_off, fixed, not_this] {
        assert_eq!(says(&room), [Ruling::No, Ruling::NoLimit], "the gain belongs to the microphone alone");
    }
    // Another phone has nothing to do with it.
    let other = Thing { device: Some(Id::new_v4()), locks: [Hold::Setting(Word::Power)].into(), ..thing(ThingKind::Camera, "Side camera", [1.0, 0.0, 1.0]) };
    assert_eq!(says(&put(&room, &other)), [Ruling::NoLimit; 2]);

    // The maker lists the zoom of one lens, but Studio can only set it for the whole phone.
    let listed = ability(Word::Zoom, "back camera", Answer::Yes, Some(Shape::Range { min: 1.0, max: 5.0, step: None }), Source::Maker);
    devices.learn(Who::Program, id, vec![listed], T0).unwrap();
    let zoom = set(camera.id, Word::Zoom, Setting::Number(2.0));
    let locked = edit(&room, Who::Person, microphone.id, |t| t.locks = [Hold::Setting(Word::Zoom)].into()).unwrap();
    assert_eq!([&room, &locked].map(|r| r.judge(&devices, Who::Assistant, &zoom).says), [Ruling::NoLimit, Ruling::No]);
}

#[test]
fn a_disabled_device_is_not_set() {
    let (devices, id) = zoom_camera();
    let camera = Thing { device: Some(id), ..front() };
    let off = edit(&room_with(&[&camera]), Who::Person, camera.id, |t| t.switches.enabled = false).unwrap();
    assert_eq!(off.judge(&devices, Who::Person, &set(camera.id, Word::Zoom, Setting::Number(2.0))).says, Ruling::No);
}

#[test]
fn a_camera_without_its_lens_asks_which_one_it_is() {
    // A camera test files what it finds under the lens that it tried. This phone is in the room without one.
    let mut devices = Registry::default();
    devices.look(look("invented", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Serial, "P1", "Phone")])).unwrap();
    let id = devices.find("invented", "P1").unwrap();
    let zoom = Ability { part: "back camera".into(), ..settable(Word::Zoom, Shape::Range { min: 1.0, max: 8.0, step: None }) };
    devices.learn(Who::Program, id, vec![zoom], T0).unwrap();
    let phone = Thing { device: Some(id), ..front() };
    let room = room_with(&[&phone]);
    let answer = |room: &Room, what, to| {
        let verdict = room.judge(&devices, Who::Person, &set(phone.id, what, Setting::Number(to)));
        (verdict.says, verdict.because)
    };
    let which = "Only a part of this device has a setting for the zoom, and nobody said which part Front camera is.";
    assert_eq!(answer(&room, Word::Zoom, 2.0), (Ruling::Ask, which.to_string()));
    assert_eq!(room.controls(&devices, phone.id), vec![]);

    let named = |part: &str| edit(&room, Who::Person, phone.id, |t| t.part = part.into()).unwrap();
    assert_eq!(answer(&named("a lens it does not have"), Word::Zoom, 2.0), (Ruling::Ask, which.to_string()));
    let back = named("back camera");
    assert_eq!((answer(&back, Word::Zoom, 2.0).0, back.controls(&devices, phone.id).len()), (Ruling::NoLimit, 1));
    // No part has a focus that anybody knows of, so the question is another one.
    for room in [&room, &back] {
        assert_eq!(answer(room, Word::Focus, 1.0), (Ruling::Ask, "Nobody knows whether Front camera has a setting for the focus.".to_string()));
    }
}

#[test]
fn a_thing_shows_the_controls_of_its_part_and_none_while_it_is_switched_off() {
    let (mut devices, id) = zoom_camera();
    let range = |max| Shape::Range { min: 1.0, max, step: None };
    let of = |what, part: &str, max| Ability { part: part.into(), ..settable(what, range(max)) };
    devices.learn(Who::Program, id, vec![of(Word::Zoom, "back camera", 8.0), of(Word::Zoom, "front camera", 2.0), of(Word::Focus, "front camera", 3.0)], T0).unwrap();
    let camera = Thing { device: Some(id), part: "back camera".into(), ..front() };
    let room = room_with(&[&camera]);
    let shown = |room: &Room, devices: &Registry| room.controls(devices, camera.id).iter().map(|c| (c.ability.word().unwrap(), c.ability.part.clone())).collect::<Vec<_>>();
    assert_eq!(shown(&room, &devices), [(Word::Zoom, "back camera".to_string()), (Word::Zoom, String::new())], "its own lens first, then the whole camera");
    // What the screen shows and what an idea is tested with are the same thing.
    let says = |to: f64| room.judge(&devices, Who::Person, &set(camera.id, Word::Zoom, Setting::Number(to))).says;
    assert_eq!([says(8.0), says(8.1)], [Ruling::NoLimit, Ruling::No]);

    let off = edit(&room, Who::Person, camera.id, |t| t.switches.enabled = false).unwrap();
    assert_eq!(shown(&off, &devices), []);
    let mut unplugged = devices.clone();
    unplugged.look(look("invented", End::Complete, vec![])).unwrap();
    assert_eq!(shown(&room, &unplugged), []);
    assert_eq!(room_with(&[&front()]).controls(&devices, Id::new_v4()), vec![]);
}

#[test]
fn undo_leaves_switches_and_locks_alone() {
    let folder = tempfile::tempdir().unwrap();
    let camera = front();
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    let mut change = |edit: fn(&mut Thing)| {
        let mut t = open.room().thing(camera.id).unwrap().clone();
        edit(&mut t);
        open.change(Who::Person, open.room().count(), Change::Put { thing: Box::new(t) }, T0).unwrap();
    };
    change(|t| t.name = "Main camera".into());
    change(|t| t.switches.shown = false);
    change(|t| t.locks = [Hold::At].into());
    open.undo(Who::Person, T0).unwrap();
    let t = open.room().thing(camera.id).unwrap();
    assert_eq!((t.name.as_str(), t.switches.shown, t.locks.contains(&Hold::At)), ("Front camera", false, true));
}
