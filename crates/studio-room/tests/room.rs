//! REAL-03 and REAL-05: the saved room, and how well each number in it is known. Every number is invented.
mod common;
use common::*;
use std::collections::BTreeMap;
use studio_room::*;

/// A studio with one of everything that REAL-03 names.
fn studio(phone: Id) -> Room {
    let level = Measure::tape([0.0, 0.0, 0.0, 1.0], 1.0);
    let bench = Thing { turn: level.clone(), size: Measure::typed([1.8, 0.75, 0.9], Some(0.01), "71 x 29 1/2 x 35 1/2 in"), ..thing(ThingKind::Bench, "Bench", [0.0, 0.0, 0.0]) };
    let stand = Thing { turn: level.clone(), ..thing(ThingKind::Object, "Tripod", [0.0, -1.2, 0.0]) };
    let front = Thing { device: Some(phone), part: "back camera".into(), role: "Main".into(), parent: Some(stand.id), turn: level.clone(), ..thing(ThingKind::Camera, "Front camera", [0.0, 0.05, 1.45]) };
    let wall = Thing { turn: level, size: Measure::tape([4.0, 0.1, 2.5], 0.02), ..thing(ThingKind::Wall, "Back wall", [0.0, -1.7, 0.0]) };
    let shelf = Thing { at: Measure::guess([-1.5, 0.4, 0.0], Some(0.2), Guess::PictureDepth), ..Thing::new(ThingKind::Obstacle, "Shelf") };
    let light = thing(ThingKind::Light, "Key light", [1.2, -0.8, 2.0]);
    let mic = Thing { parent: Some(bench.id), ..thing(ThingKind::Microphone, "Microphone", [0.3, 0.1, 1.1]) };
    let subject = Thing { at: Measure::unknown("They walk around"), ..Thing::new(ThingKind::Subject, "Person") };
    let room = room_with(&[&bench, &stand, &front, &wall, &shelf, &light, &mic, &subject]);

    let mut full = front.clone();
    full.relations = vec![Relation { kind: RelationKind::AimsAt, to: bench.id }];
    full.calibration = vec![Calibration {
        of: "lens".into(),
        device: phone,
        part: "back camera".into(),
        true_for: BTreeMap::from([(Word::Zoom, Setting::Number(1.0))]),
        values: BTreeMap::from([("focal_length_pixels".into(), Measure::Measured { value: 2874.123456789, error: 3.0, with: Tool::Marker, by: Who::Program, when: 0 })]),
        when: 0,
    }];
    full.state = BTreeMap::from([(Word::Zoom, Kept { value: Setting::Number(1.0), known: known(Source::Browser) })]);
    full.locks = [Hold::Setting(Word::Zoom)].into();
    let room = put(&room, &full);
    let mut seen_bench = bench.clone();
    seen_bench.seen_by = vec![SeenBy { camera: front.id, by: Who::Person, when: 0 }];
    let room = put(&room, &seen_bench);
    let tape = Distance { id: Id::new_v4(), from: Spot { thing: front.id, point: Point::At }, to: Spot { thing: bench.id, point: Point::Back }, along_floor: true, length: Measure::tape(0.775, 0.01) };
    let room = person(&room, Change::PutDistance { distance: tape });
    limit(&room, &Limit { in_the_way: Some(wall.id), ..blocked(front.id, Way::back(), Measure::tape(0.35, 0.02), "There's a wall behind it") })
}

fn named<'a>(room: &'a Room, name: &str) -> &'a Thing {
    room.things().iter().find(|t| t.name == name).unwrap()
}

#[test]
fn a_whole_studio_comes_back_without_loss() {
    let folder = tempfile::tempdir().unwrap();
    let room = studio(Id::new_v4());
    drop(OpenRoom::create(folder.path(), room.clone(), T0).unwrap());
    let mut open = reopen(folder.path()).unwrap();
    assert_eq!(*open.room(), room);
    assert_eq!((room.things().len(), room.distances().len(), room.limits().len()), (8, 1, 1));

    // Move two things and take the front camera out, undo all three, redo all three. The camera has a role, a device,
    // a relation, a calibration and a lock, a tape ends at it, and the bench is seen by it.
    let mut states = vec![open.room().clone()];
    let mut shelf = named(&room, "Shelf").clone();
    shelf.at = Measure::tape([-1.6, 0.5, 0.0], 0.01);
    let mut light = named(&room, "Key light").clone();
    light.turn = Measure::typed(yaw(30.0), None, "about 30 degrees");
    let front = named(&room, "Front camera").id;
    for change in [Change::Put { thing: Box::new(shelf) }, Change::Put { thing: Box::new(light) }, Change::Remove { thing: front }] {
        open.change(Who::Person, open.room().count(), change, T0 + 1).unwrap();
        states.push(open.room().clone());
    }
    assert_eq!((states[3].distances().len(), named(&states[3], "Bench").seen_by.len()), (0, 0));
    // Everything but the doubts that undo raises, and when something was moved.
    let whole = |r: &Room| {
        let things: Vec<Thing> = r.things().iter().map(|t| Thing { doubts: vec![], moved: 0, turned: 0, ..t.clone() }).collect();
        (r.name().to_string(), things, r.distances().to_vec(), r.limits().to_vec())
    };
    for state in states.iter().rev().skip(1) {
        open = reopen(folder.path()).unwrap(); // undo also works after a restart
        assert!(open.can_undo());
        open.undo(Who::Person, T0 + 2).unwrap();
        assert_eq!(whole(open.room()), whole(state));
    }
    assert!(!open.can_undo());
    for state in &states[1..] {
        open = reopen(folder.path()).unwrap();
        open.redo(Who::Person, T0 + 3).unwrap();
        assert_eq!(whole(open.room()), whole(state));
    }
    assert!(!open.can_redo());
    // Nothing really moved, so after every step was taken again nothing is in doubt.
    assert!(open.room().things().iter().all(|t| t.doubts.is_empty()));
}

#[test]
fn every_digit_comes_back() {
    let folder = tempfile::tempdir().unwrap();
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut number = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64 * 10.0 - 5.0
    };
    let things: Vec<Thing> = (0..200).map(|n| thing(ThingKind::Object, &format!("Object {n}"), [number(), number(), number()])).collect();
    let room = things.iter().fold(Room::new("Many"), |room, t| put(&room, t));
    drop(OpenRoom::create(folder.path(), room, T0).unwrap());
    let back = reopen(folder.path()).unwrap();
    let wrong = things.iter().filter(|t| back.room().thing(t.id).unwrap().at.value() != t.at.value()).count();
    assert_eq!(wrong, 0, "of {} places", things.len());
}

#[test]
fn a_thing_moves_with_what_it_stands_on() {
    let turned = Thing { turn: Measure::tape(yaw(90.0), 2.0), ..thing(ThingKind::Object, "Cart", [1.0, 0.0, 0.0]) };
    let camera = Thing { parent: Some(turned.id), turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 1.0), ..thing(ThingKind::Camera, "Camera", [0.0, 1.0, 1.5]) };
    let room = room_with(&[&turned, &camera]);
    let (at, turn) = room.pose(camera.id);
    let at = at.unwrap();
    // One meter ahead of a cart that is turned a quarter to the left is one meter to the left.
    assert!((0..3).all(|i| (at.value[i] - [0.0, 0.0, 1.5][i]).abs() < 1e-9), "{at:?}");
    // 1 cm for the cart, 1 cm for the camera on it, and 2 degrees at 1.80 m.
    let swing = 2.0 * 1.0_f64.hypot(1.5) * 1.0_f64.to_radians().sin();
    assert!((at.error.unwrap() - (0.02 + swing)).abs() < 1e-9 && at.sure());
    assert_eq!(turn.unwrap().error, Some(3.0));
    let moved = edit(&room, Who::Person, turned.id, |t| t.at = Measure::tape([5.0, 0.0, 0.0], 0.01)).unwrap();
    assert!((moved.pose(camera.id).0.unwrap().value[0] - 4.0).abs() < 1e-9);
    // One unknown or estimated part below makes the whole place unknown or a guess.
    let lost = edit(&room, Who::Person, turned.id, |t| t.turn = Measure::unknown("Bumped")).unwrap();
    assert_eq!(lost.pose(camera.id), (None, None));
    let guessed = edit(&room, Who::Person, turned.id, |t| t.at = Measure::guess([1.0, 0.0, 0.0], Some(0.01), Guess::ByEye)).unwrap();
    assert!(!guessed.pose(camera.id).0.unwrap().sure());
}

// ---------------------------------------------------------------- who may change what

type Edit = fn(&mut Thing);

/// What a program that looks for markers hands over.
fn by_marker<T>(value: T, error: f64) -> Measure<T> {
    Measure::Measured { value, error, with: Tool::Marker, by: Who::Program, when: 0 }
}

#[test]
fn who_may_change_what() {
    let mut front = front();
    front.turn = Measure::unknown("Nobody has measured it");
    front.size = Measure::guess([0.08, 0.01, 0.16], None, Guess::ByEye);
    let bench = thing(ThingKind::Bench, "Bench", [0.0, 0.0, 0.0]);
    let room = room_with(&[&front, &bench]);
    let table: &[(&str, Edit, [bool; 3])] = &[
        // Person, assistant, measuring program.
        ("tape the place", |t| t.at = Measure::tape([0.0, -1.3, 1.45], 0.01), [true, false, false]),
        ("find the place by a marker", |t| t.at = by_marker([0.0, -1.3, 1.45], 0.01), [true, false, true]),
        ("type the place", |t| t.at = Measure::typed([0.0, -1.3, 1.45], None, "4 ft 3 in"), [true, false, false]),
        ("estimate a measured place", |t| t.at = Measure::guess([0.0, -1.3, 1.45], Some(0.1), Guess::PictureDepth), [true, false, false]),
        ("forget the place", |t| t.at = Measure::unknown("No idea"), [true, false, false]),
        ("estimate an unknown turn", |t| t.turn = Measure::guess([0.0, 0.0, 0.0, 1.0], Some(5.0), Guess::PictureSize), [true, true, true]),
        ("find an unknown turn by a marker", |t| t.turn = by_marker([0.0, 0.0, 0.0, 1.0], 1.0), [true, false, true]),
        ("estimate a size the person estimated", |t| t.size = Measure::guess([0.09, 0.01, 0.16], None, Guess::PictureSize), [true, false, true]),
        ("calibration", |t| t.calibration = vec![Calibration { of: "lens".into(), device: Id::nil(), part: String::new(), true_for: BTreeMap::new(), values: BTreeMap::new(), when: 0 }], [true, false, true]),
        ("state", |t| t.state = BTreeMap::from([(Word::Zoom, Kept { value: Setting::Number(1.0), known: known(Source::Device) })]), [true, false, true]),
        ("a new name", |t| t.name = "Mine".into(), [true, false, false]),
        ("a role", |t| t.role = "Main".into(), [true, false, false]),
        ("another device", |t| t.device = Some(Id::nil()), [true, false, false]),
        ("a part", |t| t.part = "front camera".into(), [true, false, false]),
        ("hide it", |t| t.switches.shown = false, [true, false, false]),
        ("let the assistant in", |t| t.switches.ai = false, [true, false, false]),
        ("a lock", |t| t.locks = [Hold::At].into(), [true, false, false]),
    ];
    for (what, change, allowed) in table {
        for (who, allowed) in [Who::Person, Who::Assistant, Who::Program].into_iter().zip(allowed) {
            let result = edit(&room, who, front.id, change);
            assert_eq!(result.is_ok(), *allowed, "{who:?}, {what}: {result:?}");
        }
    }
    let seen = |t: &mut Thing| t.seen_by = vec![SeenBy { camera: Id::nil(), by: Who::Person, when: 0 }];
    assert!(edit(&room, Who::Person, bench.id, seen).is_err(), "seen by a camera that is not in the room");
    for (who, allowed) in [(Who::Person, true), (Who::Assistant, false), (Who::Program, true)] {
        let result = edit(&room, who, bench.id, |t| t.seen_by = vec![SeenBy { camera: front.id, by: Who::Person, when: 0 }]);
        assert_eq!(result.is_ok(), allowed);
        assert!(result.map_or(true, |r| r.thing(bench.id).unwrap().seen_by[0].by == who));
        assert_eq!(by(&room, who, Change::Put { thing: Box::new(Thing::new(ThingKind::Object, "New")) }).is_ok(), who == Who::Person);
        assert_eq!(by(&room, who, Change::Remove { thing: bench.id }).is_ok(), who == Who::Person);
        assert_eq!(by(&room, who, Change::Moved { thing: bench.id }).is_ok(), who != Who::Assistant);
        assert_eq!(by(&room, who, Change::Name { name: "Garage".into() }).is_ok(), who == Who::Person);
        assert!(by(&room, who, Change::Doubt { thing: bench.id, why: "Bumped".into() }).is_ok());
        assert_eq!(by(&room, who, Change::Sure { thing: bench.id }).is_ok(), who == Who::Person);
        let long = |length| Distance { id: Id::new_v4(), from: Spot { thing: front.id, point: Point::At }, to: Spot { thing: bench.id, point: Point::At }, along_floor: false, length };
        assert_eq!(by(&room, who, Change::PutDistance { distance: long(Measure::tape(1.9, 0.01)) }).is_ok(), who == Who::Person);
        assert_eq!(by(&room, who, Change::PutDistance { distance: long(by_marker(1.9, 0.01)) }).is_ok(), who != Who::Assistant);
    }
}

#[test]
fn nobody_can_sign_for_somebody_else() {
    let front = front();
    let room = room_with(&[&front]);
    let forged = |t: &mut Thing| {
        t.at = Measure::Measured { value: [0.0, -1.3, 1.45], error: 0.01, with: Tool::Marker, by: Who::Person, when: 1 };
        t.moved = 0;
        t.turned = 0;
        t.doubts = vec![Doubt { why: "Forged".into(), by: Who::Person, when: 1, undone: false, again: Default::default() }];
    };
    let changed = room.change(Who::Program, room.count(), Change::Put { thing: Box::new({ let mut t = front.clone(); forged(&mut t); t }) }, 77).unwrap();
    let thing = changed.thing(front.id).unwrap();
    assert!(matches!(thing.at, Measure::Measured { by: Who::Program, when: 77, .. }), "{:?}", thing.at);
    assert_eq!((thing.moved, thing.doubts.len(), changed.count()), (changed.count(), 0, room.count() + 1));
    // Saving a thing as it is changes neither who measured it nor when.
    let same = room.change(Who::Person, room.count(), Change::Put { thing: Box::new(front.clone()) }, 99).unwrap();
    assert_eq!(same.thing(front.id).unwrap().at, room.thing(front.id).unwrap().at);
    // Somebody who looked at an older room is asked to look again.
    assert!(changed.change(Who::Person, room.count(), Change::Name { name: "Late".into() }, 99).is_err());
}

#[test]
fn an_estimate_never_takes_the_place_of_a_measurement() {
    let mut camera = front();
    camera.size = Measure::typed([0.08, 0.01, 0.16], None, "");
    camera.turn = Measure::unknown("Not measured");
    let room = room_with(&[&camera]);
    let guess = |v: f64| Measure::guess([0.0, 0.0, 0.0, 1.0], Some(v), Guess::PictureDepth);
    for who in [Who::Assistant, Who::Program] {
        assert!(edit(&room, who, camera.id, |t| t.at = Measure::guess([0.0; 3], Some(0.0001), Guess::PictureDepth)).is_err());
        assert!(edit(&room, who, camera.id, |t| t.size = Measure::guess([0.1; 3], Some(0.0001), Guess::PictureDepth)).is_err());
        // Its own guess can get better.
        let once = edit(&room, who, camera.id, |t| t.turn = guess(9.0)).unwrap();
        assert!(edit(&once, who, camera.id, |t| t.turn = guess(5.0)).is_ok());
    }
    // The depth in a picture has no way to call itself a measurement.
    let depth = serde_json::json!({"how": "measured", "value": [0, 0, 0], "error": 0.01, "with": "picture_depth", "by": "program", "when": 1});
    assert!(serde_json::from_value::<Measure<V3>>(depth).is_err());
    let no_error = serde_json::json!({"how": "measured", "value": [0, 0, 0], "with": "tape", "by": "person", "when": 1});
    assert!(serde_json::from_value::<Measure<V3>>(no_error).is_err(), "a measurement always has a likely error");
}

#[test]
fn a_doubt_goes_away_by_measuring_everything_again() {
    let front = Thing { turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 1.0), ..front() };
    let room = room_with(&[&front]);
    let doubted = by(&room, Who::Program, Change::Doubt { thing: front.id, why: "It may have been bumped".into() }).unwrap();
    assert_eq!((doubted.doubts(front.id), doubted.thing(front.id).unwrap().moved), (vec!["It may have been bumped".to_string()], room.thing(front.id).unwrap().moved));
    // Every other change sends the old numbers along, so they say nothing new.
    let renamed = edit(&doubted, Who::Person, front.id, |t| t.name = "Phone in front".into()).unwrap();
    assert_eq!(renamed.doubts(front.id).len(), 1);
    let place = |t: &mut Thing| t.at = by_marker([0.0, -1.21, 1.45], 0.01);
    let half = edit(&doubted, Who::Program, front.id, place).unwrap();
    assert_eq!(half.doubts(front.id).len(), 1, "it may still point somewhere else");
    let whole = edit(&doubted, Who::Program, front.id, |t| {
        place(t);
        t.turn = by_marker(yaw(1.0), 1.0);
    });
    assert!(whole.unwrap().doubts(front.id).is_empty());
}

#[test]
fn a_program_has_no_tape_and_makes_no_number_of_a_person_worse() {
    let camera = Thing { turn: Measure::typed(yaw(0.0), None, "straight ahead"), size: Measure::typed([0.08, 0.01, 0.16], Some(0.002), ""), ..front() };
    let bench = thing(ThingKind::Bench, "Bench", [0.0, 1.0, 0.0]);
    let room = room_with(&[&camera, &bench]);
    let found = |room: &Room, error: f64| edit(room, Who::Program, camera.id, |t| t.at = by_marker([0.0, -1.5, 1.45], error));
    let taped = edit(&room, Who::Program, camera.id, |t| t.at = Measure::tape([0.0, -1.5, 1.45], 0.001));
    assert!(taped.unwrap_err().contains("tape"));
    // The person's tape is good to 1 cm.
    assert!(found(&room, 0.005).is_ok() && found(&room, 0.01).is_ok());
    let why = found(&room, 0.011).unwrap_err();
    assert!(why.contains("more exactly") && why.contains("moved"), "{why}");
    assert!(edit(&room, Who::Program, camera.id, |t| t.size = by_marker([0.09, 0.01, 0.16], 0.01)).is_err());
    // Nobody said how exact the typed turn is, and its own numbers belong to the program.
    let turned = edit(&room, Who::Program, camera.id, |t| t.turn = by_marker(yaw(4.0), 3.0)).unwrap();
    assert!(edit(&turned, Who::Program, camera.id, |t| t.turn = by_marker(yaw(5.0), 9.0)).is_ok());
    // If it was moved, the program has to say so, and then the old tape counts no more.
    let moved = by(&room, Who::Program, Change::Moved { thing: camera.id }).unwrap();
    assert!(found(&moved, 0.02).is_ok());

    // The same for a taped distance.
    let tape = Distance { id: Id::new_v4(), from: Spot { thing: camera.id, point: Point::At }, to: Spot { thing: bench.id, point: Point::At }, along_floor: false, length: Measure::tape(2.6, 0.01) };
    let room = person(&room, Change::PutDistance { distance: tape.clone() });
    let again = |change: fn(&mut Distance)| {
        let mut distance = tape.clone();
        change(&mut distance);
        by(&room, Who::Program, Change::PutDistance { distance })
    };
    assert!(again(|d| d.length = by_marker(2.7, 0.01)).is_ok());
    assert!(again(|d| d.length = by_marker(2.7, 0.05)).is_err());
    assert!(again(|d| (d.length, d.to.point) = (by_marker(2.7, 0.01), Point::Front)).is_err(), "it is not the program's distance");
    // And for a number in a calibration.
    let lens = |value| Calibration { of: "lens".into(), device: Id::nil(), part: String::new(), true_for: BTreeMap::new(), values: BTreeMap::from([("focal_length_pixels".to_string(), value)]), when: 0 };
    assert!(edit(&room, Who::Program, camera.id, |t| t.calibration = vec![lens(by_marker(2874.0, 3.0))]).is_ok());
    assert!(edit(&room, Who::Program, camera.id, |t| t.calibration = vec![lens(Measure::tape(2874.0, 3.0))]).is_err());
    let mine = edit(&room, Who::Person, camera.id, |t| t.calibration = vec![lens(Measure::tape(2874.0, 3.0))]).unwrap();
    assert!(found(&mine, 0.01).is_ok(), "the person's own tape in it stays");
}

#[test]
fn a_doubt_does_not_go_by_the_clock() {
    const YEAR: Ms = 365 * 86_400_000;
    let place: Edit = |t| t.at = Measure::tape([0.0, -1.21, 1.45], 0.01);
    let turn: Edit = |t| t.turn = Measure::tape(yaw(1.0), 1.0);
    let bumped = |id| Change::Doubt { thing: id, why: "It may have been bumped".into() };
    // The PC was a year ahead when it was measured, or when the doubt came.
    for (measured, doubted) in [(T0, T0), (T0 + YEAR, T0), (T0, T0 + YEAR)] {
        let start = Room::new("Studio");
        let front = Thing { turn: Measure::tape(yaw(0.0), 1.0), ..front() };
        let room = start.change(Who::Person, 0, Change::Put { thing: Box::new(front.clone()) }, measured).unwrap();
        let room = room.change(Who::Program, room.count(), bumped(front.id), doubted).unwrap();
        let again = |room: &Room, change: Edit| {
            let mut t = room.thing(front.id).unwrap().clone();
            change(&mut t);
            room.change(Who::Person, room.count(), Change::Put { thing: Box::new(t) }, T0 + 1000).unwrap()
        };
        for (first, second) in [(place, turn), (turn, place)] {
            let half = again(&room, first);
            assert_eq!(half.doubts(front.id).len(), 1, "{measured} {doubted}: only one of the two was measured again");
            assert!(again(&half, second).doubts(front.id).is_empty(), "{measured} {doubted}");
            // It was bumped once more in between.
            let twice = half.change(Who::Program, half.count(), bumped(front.id), doubted + 2000).unwrap();
            assert_eq!(again(&twice, second).doubts(front.id).len(), 1, "{measured} {doubted}: what was measured before that counts no more");
        }
    }
}

// ---------------------------------------------------------------- how well it is known

#[test]
fn every_place_and_size_says_how_it_is_known() {
    let text = tell(&studio(Id::new_v4()), &Registry::default());
    for wanted in [
        "Shelf", "estimated from the depth in a picture, within 20 cm (8 in)",
        "measured with a tape, within 1 cm",
        "typed as \"71 x 29 1/2 x 35 1/2 in\", within 1 cm",
        "not known: They walk around",
        "There's a wall behind it",
    ] {
        assert!(text.contains(wanted), "{wanted:?} is missing in\n{text}");
    }
}

#[test]
fn a_tape_that_disagrees_with_the_saved_places_is_noticed() {
    // The tape says 2.40 m from the lens to the bench. The places say 2.05 m.
    let camera = thing(ThingKind::Camera, "Front camera", [0.0, -2.05, 0.0]);
    let bench = thing(ThingKind::Bench, "Bench", [0.0, 0.0, 0.0]);
    let from_picture = |t: &Thing| Thing { at: Measure::guess(t.at.value().unwrap(), Some(0.05), Guess::PictureDepth), ..t.clone() };
    let typed = |t: &Thing| Thing { at: Measure::typed(t.at.value().unwrap(), Some(0.05), ""), ..t.clone() };
    let tape = |length: f64| Distance { id: Id::new_v4(), from: Spot { thing: camera.id, point: Point::At }, to: Spot { thing: bench.id, point: Point::At }, along_floor: false, length: Measure::tape(length, 0.01) };
    let compared = |things: [&Thing; 2], length: f64| person(&room_with(&things), Change::PutDistance { distance: tape(length) });

    for (things, doubted) in [
        ([from_picture(&camera), bench.clone()], vec![camera.id]),
        ([camera.clone(), typed(&bench)], vec![bench.id]),
        ([typed(&camera), from_picture(&bench)], vec![bench.id]),
        ([camera.clone(), bench.clone()], vec![camera.id, bench.id]), // both measured: the person has to say
    ] {
        let room = compared([&things[0], &things[1]], 2.40);
        let found = &room.compare()[0];
        assert_eq!((found.says, &found.doubted), (Agreement::Differs, &doubted), "{}", found.words);
        assert!(found.words.contains("2.40 m") && found.words.contains("2.05 m"), "{}", found.words);
        for t in [camera.id, bench.id] {
            assert_eq!(room.doubts(t).len(), usize::from(doubted.contains(&t)));
        }
        // It turns a yes into a question, and nothing is averaged.
        let idea = go(doubted[0], Way::left(), 0.5);
        let free = limit(&room, &blocked(doubted[0], Way::left(), Measure::tape(1.0, 0.01), "Shelf"));
        assert_eq!(judged(&free, &idea), Ruling::Ask);
        assert_eq!(room.thing(camera.id).unwrap().at.value(), camera.at.value());
        // Fixed tape: the doubt is gone by itself.
        let id = room.distances()[0].id;
        let fixed = person(&free, Change::PutDistance { distance: Distance { id, ..tape(2.05) } });
        assert_eq!((fixed.compare()[0].says, judged(&fixed, &idea)), (Agreement::Agrees, Ruling::NoLimit));
    }
    // Inside both errors they agree. Without an error or a place nobody can tell.
    assert_eq!(compared([&from_picture(&camera), &bench], 2.11).compare()[0].says, Agreement::Agrees);
    let no_error = Thing { at: Measure::typed([0.0, -2.05, 0.0], None, ""), ..camera.clone() };
    let nowhere = Thing { at: Measure::unknown("Not measured"), ..camera.clone() };
    for one in [no_error, nowhere] {
        let room = compared([&one, &bench], 2.40);
        assert_eq!((room.compare()[0].says, room.doubts(one.id).len()), (Agreement::CannotTell, 0));
    }
}

#[test]
fn only_the_person_or_a_measurement_ends_a_doubt() {
    let guess = |x: f64, error: Option<f64>| Measure::guess([x, 0.0, 1.5], error, Guess::ByEye);
    let lamp = thing(ThingKind::Light, "Lamp", [0.0, 0.0, 1.5]);
    let at = |x: f64| Thing { at: guess(x, Some(0.03)), turn: level(), ..Thing::new(ThingKind::Camera, "Front camera") };
    let camera = Thing { at: Measure::unknown("Not measured yet"), ..at(0.0) };
    let side = Thing { id: Id::new_v4(), name: "Side camera".into(), ..camera.clone() };
    let tape = |from: &Thing, to: &Thing| Change::PutDistance {
        distance: Distance { id: Id::new_v4(), from: Spot { thing: from.id, point: Point::At }, to: Spot { thing: to.id, point: Point::At }, along_floor: true, length: Measure::tape(2.65, 0.01) },
    };
    let place = |room: &Room, who, id, at: Measure<V3>| edit(room, who, id, |t| t.at = at.clone()).unwrap();
    let back = go(camera.id, Way::back(), 0.30);
    // The assistant guesses where the camera stands. The tape says something else, so it may have been moved.
    for other in [&lamp, &side] {
        let mut room = place(&room_with(&[&lamp, &camera, &side]), Who::Assistant, camera.id, guess(2.0, Some(0.03)));
        room = place(&room, Who::Assistant, side.id, guess(0.0, Some(0.03)));
        room = limit(&person(&room, tape(other, &camera)), &blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), "There's a wall behind it"));
        assert_eq!((room.doubts(camera.id).len(), judged(&room, &back)), (1, Ruling::Ask));
        // It says the same without an error, or something that fits. Nobody has looked at the camera.
        let mut guesses = vec![(Who::Assistant, camera.id, guess(2.0, None)), (Who::Assistant, camera.id, guess(2.65, Some(0.03))), (Who::Program, camera.id, Measure::guess([2.65, 0.0, 1.5], Some(0.03), Guess::PictureDepth))];
        if other.id == side.id {
            guesses.push((Who::Assistant, side.id, guess(-0.65, Some(0.03))));
        }
        for (who, id, new) in guesses {
            let after = place(&room, who, id, new.clone());
            assert_eq!((after.doubts(camera.id).len(), judged(&after, &back)), (1, Ruling::Ask), "{who:?} {new:?}: {:?}", after.doubts(camera.id));
            assert!(person(&after, Change::Sure { thing: camera.id }).doubts(camera.id).is_empty());
        }
        // A marker program finds it where the tape says.
        let found = Measure::Measured { value: [2.65, 0.0, 1.5], error: 0.02, with: Tool::Marker, by: Who::Program, when: 0 };
        assert!(place(&room, Who::Program, camera.id, found).doubts(camera.id).is_empty());
    }
}

#[test]
fn ten_taped_distances_are_compared_at_once() {
    // In the real studio a person types these ten numbers. Here they are worked out, and one is wrong on purpose.
    let level = Measure::tape([0.0, 0.0, 0.0, 1.0], 0.5);
    let bench = Thing { turn: level.clone(), size: Measure::tape([1.8, 0.75, 0.9], 0.005), ..thing(ThingKind::Bench, "Bench", [0.0, 0.0, 0.0]) };
    let wall = Thing { turn: level.clone(), size: Measure::tape([4.0, 0.1, 2.5], 0.02), ..thing(ThingKind::Wall, "Wall", [0.0, -1.7, 0.0]) };
    let camera = Thing { turn: level, size: Measure::tape([0.08, 0.01, 0.16], 0.002), ..thing(ThingKind::Camera, "Camera", [0.0, -1.2, 1.45]) };
    let light = thing(ThingKind::Light, "Light", [1.0, -1.0, 2.0]);
    let mut room = room_with(&[&bench, &wall, &camera, &light]);
    let spot = |t: &Thing, point| Spot { thing: t.id, point };
    use Point::*;
    let tapes = [
        (spot(&camera, At), spot(&wall, Front), true, 0.50),
        (spot(&camera, Back), spot(&wall, Front), true, 0.49),
        (spot(&camera, At), spot(&bench, Back), true, 0.825),
        (spot(&camera, At), spot(&bench, Front), true, 1.575),
        (spot(&bench, Left), spot(&bench, Right), false, 1.80),
        (spot(&bench, Bottom), spot(&bench, Top), false, 0.90),
        (spot(&wall, Bottom), spot(&wall, Top), false, 2.50),
        (spot(&camera, Bottom), spot(&bench, Top), false, 1.2934),
        (spot(&light, At), spot(&camera, At), false, 1.1587),
        (spot(&light, At), spot(&wall, Front), true, 1.60), // 1.22 along the floor
    ];
    for (from, to, along_floor, length) in tapes {
        room = person(&room, Change::PutDistance { distance: Distance { id: Id::new_v4(), from, to, along_floor, length: Measure::tape(length, 0.01) } });
    }
    let says: Vec<Agreement> = room.compare().iter().map(|c| c.says).collect();
    assert_eq!((says.len(), &says[..9], says[9]), (10, &[Agreement::Agrees; 9][..], Agreement::Differs), "{:#?}", room.compare());
}

#[test]
fn a_calibration_belongs_to_one_device_and_its_settings() {
    let mut devices = Registry::default();
    let phones = ["one", "two"].map(|key| seen(DeviceKind::Camera, KeyIs::Pairing, key, "iPhone"));
    devices.look(look("camera-link", End::Complete, phones.to_vec())).unwrap();
    let [one, two] = ["one", "two"].map(|key| devices.find("camera-link", key).unwrap());
    let room = studio(one);
    let camera = named(&room, "Front camera").id;
    let zoom = |z: f64| BTreeMap::from([(Word::Zoom, Setting::Number(z))]);
    let holds = |room: &Room, devices: &Registry, now| room.calibration(devices, camera, "lens", &now).is_some();
    assert!(holds(&room, &devices, zoom(1.0)));
    assert!(!holds(&room, &devices, zoom(2.0)), "another zoom");
    assert!(!holds(&room, &devices, BTreeMap::new()), "nobody knows the zoom");
    assert!(room.calibration(&devices, camera, "color", &zoom(1.0)).is_none());
    // Another phone of the same model takes this position, and later the first one comes back.
    let other = edit(&room, Who::Person, camera, |t| t.device = Some(two)).unwrap();
    assert!(!holds(&other, &devices, zoom(1.0)));
    let front_lens = edit(&room, Who::Person, camera, |t| t.part = "front camera".into()).unwrap();
    assert!(!holds(&front_lens, &devices, zoom(1.0)));
    // The same phone, paired again and joined, keeps it.
    devices.same(Who::Person, two, one).unwrap();
    assert!(holds(&other, &devices, zoom(1.0)));
}

// ---------------------------------------------------------------- what is refused

#[test]
fn a_room_that_makes_no_sense_is_refused() {
    let room = studio(Id::nil());
    let id = |name: &str| named(&room, name).id;
    let (camera, stand, bench, light, wall) = (id("Front camera"), id("Tripod"), id("Bench"), id("Key light"), id("Back wall"));
    let refused = |thing: Id, change: &dyn Fn(&mut Thing)| {
        let mut t = room.thing(thing).unwrap().clone();
        change(&mut t);
        let answer = by(&room, Who::Person, Change::Put { thing: Box::new(t.clone()) });
        assert!(answer.is_err(), "{t:?}");
    };
    refused(stand, &|t| t.parent = Some(camera)); // the stand hangs on the camera that it carries
    refused(stand, &|t| t.parent = Some(stand));
    refused(stand, &|t| t.parent = Some(Id::new_v4()));
    refused(stand, &|t| t.name = "  ".into());
    refused(stand, &|t| t.at = Measure::tape([0.0, f64::NAN, 0.0], 0.01));
    refused(stand, &|t| t.at = Measure::tape([0.0, 1e9, 0.0], 0.01));
    refused(stand, &|t| t.at = Measure::tape([0.0; 3], -0.01));
    refused(stand, &|t| t.at = Measure::tape([0.0; 3], f64::INFINITY));
    refused(stand, &|t| t.size = Measure::tape([-1.0, 1.0, 1.0], 0.01));
    refused(stand, &|t| t.turn = Measure::tape([0.0, 0.0, 0.0, 0.5], 1.0));
    refused(stand, &|t| t.relations = vec![Relation { kind: RelationKind::AimsAt, to: Id::new_v4() }]);
    refused(bench, &|t| t.seen_by = vec![SeenBy { camera: stand, by: Who::Person, when: 0 }]);
    refused(wall, &|t| t.switches.power = Some(Power::On));
    refused(wall, &|t| t.switches.records = Some(true));
    refused(camera, &|t| t.state = BTreeMap::from([(Word::Zoom, Kept { value: Setting::On(true), known: known(Source::Device) })]));
    // A light is not written into the device list yet, so a room must not name one.
    refused(light, &|t| t.device = Some(Id::new_v4()));
    refused(camera, &|t| t.locks = [Hold::Setting(Word::Battery)].into());

    assert!(by(&room, Who::Person, Change::Remove { thing: stand }).is_err(), "the camera stands on it");
    let spot = |thing| Spot { thing, point: Point::At };
    let tape = |from, to, length| Change::PutDistance { distance: Distance { id: Id::new_v4(), from, to, along_floor: false, length } };
    assert!(by(&room, Who::Person, tape(spot(camera), spot(camera), Measure::tape(1.0, 0.01))).is_err());
    assert!(by(&room, Who::Person, tape(spot(camera), spot(Id::new_v4()), Measure::tape(1.0, 0.01))).is_err());
    assert!(by(&room, Who::Person, tape(spot(camera), spot(bench), Measure::tape(-1.0, 0.01))).is_err());
    assert!(by(&room, Who::Person, tape(spot(camera), spot(bench), Measure::tape(1.0, 0.0))).is_err(), "nothing is measured without an error");
    for guess in [Guess::PictureDepth, Guess::ByEye] {
        assert!(by(&room, Who::Person, tape(spot(camera), spot(bench), Measure::guess(1.0, Some(0.01), guess))).is_err(), "an estimate is no tape");
    }
    let bad = [
        Rule::Blocked { toward: Way { frame: Frame::Own, dir: [0.0, -3.0, 0.0], words: "back".into() }, clear: no_distance(), after: Default::default() },
        Rule::Blocked { toward: Way::back(), clear: Measure::tape(-0.1, 0.01), after: Default::default() },
        Rule::Height { least: None, most: None },
        Rule::Height { least: Some(2.0), most: Some(1.0) },
        Rule::Range { what: Word::Picture, least: None, most: Some(1.0) },
        Rule::Range { what: Word::Battery, least: Some(20.0), most: None },
        Rule::Fixed { what: Hold::Setting(Word::Storage) },
    ];
    for rule_ in bad {
        assert!(by(&room, Who::Person, Change::PutLimit { limit: rule(camera, rule_.clone(), "No") }).is_err(), "{rule_:?}");
    }
    // Taking a thing out also takes out what points to it. Its limits wait.
    assert!(by(&room, Who::Person, Change::Remove { thing: bench }).is_err(), "the microphone stands on it");
    let without = person(&person(&room, Change::Remove { thing: id("Microphone") }), Change::Remove { thing: bench });
    assert!(without.distances().is_empty() && without.thing(camera).unwrap().relations.is_empty());
}

#[test]
fn a_room_never_holds_a_key_or_an_address() {
    let mut devices = Registry::default();
    let phone = Seen { place: "192.0.2.20:4747".into(), ..seen(DeviceKind::Camera, KeyIs::Pairing, "d2d522c84f520238", "iPhone") };
    devices.look(look("camera-link", End::Complete, vec![phone])).unwrap();
    let id = devices.find("camera-link", "d2d522c84f520238").unwrap();
    let room = studio(id);
    for text in [serde_json::to_string(&room).unwrap(), tell(&room, &devices)] {
        assert!(!text.contains("d2d522c84f520238") && !text.contains("192.0.2.20"), "{text}");
    }
    assert!(tell(&room, &devices).contains("iPhone"));
    // The device is forgotten. The camera keeps its place and says that the device is gone.
    devices.forget(Who::Person, id).unwrap();
    assert!(tell(&room, &devices).contains("its device is gone"));
    assert!(room.pose(named(&room, "Front camera").id).0.is_some());
}
