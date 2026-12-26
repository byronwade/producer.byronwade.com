//! What is left of the room for a move when more than one thing moves, when one phone is two things, after a turn,
//! and when something is taken out and put back. With the attacks from the review of December 24.
mod common;
use common::*;
use studio_room::{Ruling::*, *};

const WALL: &str = "There's a wall behind it";

fn none() -> Registry {
    Registry::default()
}

fn bench() -> Thing {
    Thing { turn: level(), size: Measure::tape([1.8, 0.7, 0.9], 0.01), ..thing(ThingKind::Bench, "Tool bench", [0.0, -2.0, 0.0]) }
}

fn behind(camera: &Thing, other: &Thing, clear: Measure<f64>) -> Limit {
    Limit { in_the_way: Some(other.id), ..blocked(camera.id, Way::back(), clear, "The tool bench is 45 cm behind it") }
}

/// 45 cm between the camera and the bench behind it.
fn with_bench() -> (Room, Thing, Thing) {
    let (camera, bench) = (known_front(), bench());
    let room = limit(&room_with(&[&camera, &bench]), &behind(&camera, &bench, Measure::tape(0.45, 0.01)));
    (room, camera, bench)
}

fn back(room: &Room, camera: &Thing, far: f64) -> Ruling {
    judged(room, &go(camera.id, Way::back(), far))
}

/// How far the assistant may offer to go back.
fn offered(room: &Room, camera: &Thing) -> f64 {
    room.free(&none(), Who::Assistant, camera.id, 1.0).into_iter().find(|f| f.way == Way::back()).unwrap().far
}

fn line(room: &Room, with: &str) -> String {
    let words = tell(room, &none());
    words.lines().find(|l| l.contains(with)).unwrap_or_else(|| panic!("no line with \"{with}\" in\n{words}")).trim().into()
}

// ---------------------------------------------------------------- what is in the way moves

#[test]
fn a_bench_that_moves_is_compared_again() {
    let (room, camera, bench) = with_bench();
    assert_eq!([back(&room, &camera, 0.30), back(&room, &camera, 0.60)], [NoLimit, No]);
    // Both in one idea. 45 cm are not enough for 30 and 30, and they are for 30 and 10.
    for (closer, wanted) in [(0.30, No), (0.10, NoLimit), (0.15, Ask)] {
        let steps = [go(bench.id, Way::forward(), closer), go(camera.id, Way::back(), 0.30)];
        for idea in [then(steps[0].clone(), steps[1].clone()), then(steps[1].clone(), steps[0].clone())] {
            assert_eq!(judged(&room, &idea), wanted, "{closer}");
        }
    }
    assert_eq!([0.30, 0.60].map(|far| judged(&room, &go(bench.id, Way::forward(), far))), [NoLimit, No], "the bench alone");
    assert_eq!(judged(&room, &many(bench.id, Way::forward(), 0.01, 60)), No);

    // Moved 30 cm closer and measured: 15 cm are left, within 3 cm.
    let closer = edit(&room, Who::Person, bench.id, |t| t.at = Measure::tape([0.0, -1.7, 0.0], 0.01)).unwrap();
    assert_eq!([0.10, 0.15, 0.30].map(|far| back(&closer, &camera, far)), [NoLimit, Ask, No]);
    assert!((offered(&closer, &camera) - 0.12).abs() < 0.011, "{}", offered(&closer, &camera));
    // And 30 cm away from the camera.
    let away = edit(&room, Who::Person, bench.id, |t| t.at = Measure::tape([0.0, -2.3, 0.0], 0.01)).unwrap();
    assert_eq!([0.60, 0.90].map(|far| back(&away, &camera, far)), [NoLimit, No]);
}

#[test]
fn a_bench_that_went_somewhere_is_a_question() {
    let (room, camera, bench) = with_bench();
    let moved = person(&room, Change::Moved { thing: bench.id });
    let turned = edit(&room, Who::Person, bench.id, |t| t.turn = Measure::tape(yaw(40.0), 0.5)).unwrap();
    for changed in [&moved, &turned] {
        assert_eq!([0.05, 0.60].map(|far| back(changed, &camera, far)), [Ask, Ask]);
        assert_eq!(offered(changed, &camera), 0.0);
        assert_eq!(judged(changed, &go(camera.id, Way::forward(), 0.30)), NoLimit, "away from it");
        let why = changed.judge(&none(), Who::Assistant, &go(camera.id, Way::back(), 0.05)).because;
        assert!(why.contains("Tool bench") && why.contains("You said"), "{why}");
    }
    // Turned in the same idea.
    assert_eq!(judged(&room, &then(turn(bench.id, yaw(40.0)), go(camera.id, Way::back(), 0.05))), Ask);
    // Perhaps bumped: a doubt never turns a no into a question.
    let bumped = by(&room, Who::Assistant, Change::Doubt { thing: bench.id, why: "It looks different in the picture".into() }).unwrap();
    assert_eq!([0.30, 0.60].map(|far| back(&bumped, &camera, far)), [Ask, No]);
    // The person looks again and says that the limit holds.
    let again = limit(&moved, &moved.limits()[0].clone());
    assert_eq!([0.30, 0.60].map(|far| back(&again, &camera, far)), [NoLimit, No]);
}

#[test]
fn what_stands_on_one_cart_goes_together() {
    let cart = Thing { turn: level(), ..thing(ThingKind::Object, "Cart", [0.0, -1.5, 0.0]) };
    let camera = Thing { parent: Some(cart.id), at: Measure::tape([0.0, 0.3, 1.4], 0.01), ..known_front() };
    let bench = Thing { parent: Some(cart.id), at: Measure::tape([0.0, -0.3, 0.0], 0.01), ..bench() };
    let room = limit(&room_with(&[&cart, &camera, &bench]), &behind(&camera, &bench, Measure::tape(0.45, 0.01)));
    assert_eq!(judged(&room, &go(cart.id, Way::back(), 2.0)), NoLimit, "the bench goes along");
    // The bench alone on a cart of its own.
    let own = Thing { turn: level(), ..thing(ThingKind::Object, "Dolly", [0.0, -2.0, 0.0]) };
    let (camera, bench) = (known_front(), Thing { parent: Some(own.id), at: Measure::tape([0.0; 3], 0.01), ..self::bench() });
    let room = limit(&room_with(&[&own, &camera, &bench]), &behind(&camera, &bench, Measure::tape(0.45, 0.01)));
    assert_eq!(judged(&room, &go(own.id, Way::forward(), 0.60)), No);
    let closer = edit(&room, Who::Person, own.id, |t| t.at = Measure::tape([0.0, -1.7, 0.0], 0.01)).unwrap();
    assert_eq!([0.10, 0.30].map(|far| back(&closer, &camera, far)), [NoLimit, No]);
    // Something on the bench may have to come along with it, or not.
    let vise = Thing { parent: Some(bench.id), turn: level(), ..thing(ThingKind::Object, "Vise", [0.0, 0.0, 0.9]) };
    assert_eq!(judged(&put(&room, &vise), &go(vise.id, Way::forward(), 0.60)), Ask);
}

#[test]
fn what_carries_a_thing_can_be_in_its_way() {
    let (camera, bench) = (known_front(), bench());
    let microphone = Thing { parent: Some(bench.id), at: Measure::tape([0.3, 0.0, 1.0], 0.01), turn: level(), ..Thing::new(ThingKind::Microphone, "Table microphone") };
    let room = room_with(&[&camera, &bench, &microphone]);
    let down = |far| go(microphone.id, Way::down(), far);
    for clear in [no_distance(), Measure::tape(0.05, 0.01)] {
        let room = limit(&room, &Limit { in_the_way: Some(bench.id), ..blocked(microphone.id, Way::down(), clear, "The bench is below it") });
        assert_eq!([down(0.10), many(microphone.id, Way::down(), 0.01, 10)].map(|idea| judged(&room, &idea)), [No; 2]);
        assert_eq!([go(microphone.id, Way::up(), 0.10), go(bench.id, Way::down(), 0.10)].map(|idea| judged(&room, &idea)), [NoLimit; 2], "away from it, or together");
    }
    // The person refuses the move and names the bench, so there is nothing left to ask.
    let said = Said::NotPossible { rule: None, because: "The bench is below it".into(), in_the_way: Some(bench.id) };
    let (after, ask) = refused(&room, &down(0.10), 0, &said);
    assert_eq!((ask, judged(&after, &down(0.05))), (None, No));
    // What stands on the microphone may take it along, or not.
    let shield = Thing { parent: Some(microphone.id), turn: level(), ..thing(ThingKind::Object, "Wind shield", [0.0, 0.0, 0.1]) };
    assert_eq!(judged(&put(&after, &shield), &go(shield.id, Way::down(), 0.10)), Ask);
}

#[test]
fn what_goes_along_with_a_thing_is_never_in_its_way() {
    let cart = Thing { turn: level(), ..thing(ThingKind::Object, "Cart", [0.0, -1.5, 0.0]) };
    let camera = Thing { parent: Some(cart.id), at: Measure::tape([0.0, 0.3, 1.4], 0.01), ..known_front() };
    let room = room_with(&[&cart, &camera]);
    let back = |far| go(cart.id, Way::back(), far);
    for named in [cart.id, camera.id] {
        // The words are the person's, and the name says nothing. So the limit counts for the cart alone.
        let said = Said::NotPossible { rule: None, because: "The cable is too short".into(), in_the_way: Some(named) };
        let (after, ask) = refused(&room, &back(0.30), 0, &said);
        assert_eq!((ask, judged(&after, &back(0.30)), judged(&after, &back(0.10))), (None, No, No));
        let taped = limit(&room, &Limit { in_the_way: Some(named), ..blocked(cart.id, Way::back(), Measure::tape(0.40, 0.01), "The cable is too short") });
        assert_eq!([0.30, 0.60].map(|far| judged(&taped, &back(far))), [NoLimit, No]);
        let moved = edit(&taped, Who::Person, cart.id, |t| t.at = Measure::tape([0.0, -1.7, 0.0], 0.01)).unwrap();
        assert_eq!([0.10, 0.30].map(|far| judged(&moved, &back(far))), [NoLimit, No]);
        assert!(line(&moved, "can go back").contains("at most 20 cm"), "{}", line(&moved, "can go back"));
    }
}

#[test]
fn a_guess_about_the_bench_softens_nothing() {
    let (camera, mut bench) = (known_front(), bench());
    bench.at = Measure::unknown("Not measured");
    for clear in [no_distance(), Measure::tape(0.45, 0.01)] {
        let room = limit(&room_with(&[&camera, &bench]), &behind(&camera, &bench, clear));
        assert_eq!(back(&room, &camera, 0.60), No);
        let mut told = room.clone();
        for y in [-2.0, -9.0, 4.0] {
            told = edit(&told, Who::Assistant, bench.id, |t| t.at = Measure::guess([0.0, y, 0.0], Some(0.001), Guess::PictureDepth)).unwrap();
            assert_eq!(back(&told, &camera, 0.60), No, "{y}");
            assert_ne!(back(&told, &camera, 0.60), NoLimit);
        }
    }
    // Measured for the first time after the person spoke: it may have been moved before that.
    let room = limit(&room_with(&[&camera, &bench]), &behind(&camera, &bench, Measure::tape(0.45, 0.01)));
    let found = edit(&room, Who::Person, bench.id, |t| t.at = Measure::tape([0.0, -1.7, 0.0], 0.01)).unwrap();
    assert_eq!([0.30, 0.60].map(|far| back(&found, &camera, far)), [Ask, No]);
}

#[test]
fn a_lamp_above_it_may_come_down() {
    let camera = known_front();
    let lamp = Thing { turn: level(), ..thing(ThingKind::Light, "Lamp", [0.0, -1.2, 2.0]) };
    let below = Limit { in_the_way: Some(lamp.id), ..rule(camera.id, Rule::Height { least: None, most: Some(1.80) }, "The lamp hangs there") };
    let room = limit(&room_with(&[&camera, &lamp]), &below);
    let up = |room: &Room, far| judged(room, &go(camera.id, Way::up(), far));
    assert_eq!([0.30, 0.50].map(|far| up(&room, far)), [NoLimit, No]);
    assert_eq!(judged(&room, &then(go(lamp.id, Way::down(), 0.20), go(camera.id, Way::up(), 0.30))), No);
    assert_eq!(judged(&room, &go(camera.id, Way::down(), 1.0)), NoLimit);
    assert_ne!(up(&person(&room, Change::Moved { thing: lamp.id }), 0.30), NoLimit);
}

#[test]
fn two_things_that_move_in_one_idea_are_not_compared() {
    let left = known_front();
    let right = Thing { turn: level(), ..thing(ThingKind::Camera, "Side camera", [0.8, -1.2, 1.45]) };
    let room = room_with(&[&left, &right]);
    let unchecked = |idea: &Idea| -> Vec<Id> {
        let verdict = room.judge(&none(), Who::Program, idea);
        assert_eq!(verdict.says, NoLimit);
        verdict.unchecked
    };
    assert_eq!(unchecked(&go(left.id, Way::right(), 0.8)), [right.id]);
    let both = unchecked(&then(go(left.id, Way::right(), 0.4), go(right.id, Way::left(), 0.4)));
    assert!(both.contains(&left.id) && both.contains(&right.id), "{both:?}");
}

#[test]
fn only_a_wall_that_was_compared_leaves_the_list() {
    let camera = known_front();
    let wall = Thing::new(ThingKind::Wall, "Back wall");
    let room = room_with(&[&camera, &wall]);
    let move_back = go(camera.id, Way::back(), 0.10);
    let unchecked = |room: &Room, idea: &Idea| -> Vec<Id> {
        let verdict = room.judge(&none(), Who::Assistant, idea);
        assert_eq!(verdict.says, NoLimit, "{}", verdict.because);
        verdict.unchecked
    };
    assert_eq!(unchecked(&room, &move_back), [wall.id]);
    // A limit about something else, whoever wrote it.
    let names = |l: Limit| Limit { in_the_way: Some(wall.id), ..l };
    let others = [
        Rule::Range { what: Word::Zoom, least: None, most: Some(900.0) },
        Rule::Fixed { what: Hold::Size },
        Rule::NotThis { step: go(camera.id, Way::up(), 2.0).steps[0].clone() },
        Rule::Height { least: None, most: Some(2.0) },
    ];
    for other in others {
        let put = Change::PutLimit { limit: names(rule(camera.id, other, "The wall shows")) };
        for who in [Who::Assistant, Who::Person] {
            assert_eq!(unchecked(&by(&room, who, put.clone()).unwrap(), &move_back), [wall.id], "{who:?} {put:?}");
        }
    }
    // A number that only the assistant has written down is a reason to stop and none to go.
    let noted = by(&room, Who::Assistant, Change::PutLimit { limit: names(blocked(camera.id, Way::back(), Measure::typed(0.40, Some(0.01), "40 cm"), WALL)) }).unwrap();
    assert_eq!((unchecked(&noted, &move_back), judged(&noted, &go(camera.id, Way::back(), 0.5))), (vec![wall.id], No));
    let confirmed = person(&noted, Change::PutLimit { limit: noted.limits()[0].clone() });
    assert_eq!(unchecked(&confirmed, &move_back), Vec::<Id>::new());
    let walled = limit(&room, &names(blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), WALL)));
    assert_eq!(unchecked(&walled, &move_back), Vec::<Id>::new());
    assert_eq!(unchecked(&walled, &turn(camera.id, yaw(90.0))), [wall.id], "nobody compared the turn with it");
    let off = person(&walled, Change::InTheWay { thing: wall.id, active: false });
    assert_eq!(unchecked(&off, &move_back), [wall.id]);
    // Somebody moved it, so it can stand anywhere now.
    let moved = person(&walled, Change::Moved { thing: wall.id });
    assert_eq!(unchecked(&moved, &go(camera.id, Way::left(), 0.10)), [wall.id]);
}

#[test]
fn a_doubt_about_one_thing_is_no_question_about_another() {
    let (camera, lamp) = (known_front(), Thing { turn: level(), ..thing(ThingKind::Light, "Lamp", [2.0, 0.0, 1.5]) });
    let walls = [blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), WALL), rule(camera.id, Rule::Height { least: Some(0.5), most: None }, "The bench")];
    let room = walls.iter().fold(room_with(&[&camera, &lamp]), |room, l| limit(&room, l));
    let bumped = person(&room, Change::Doubt { thing: camera.id, why: "It may have been bumped".into() });
    for idea in [turn(lamp.id, yaw(90.0)), go(lamp.id, Way::back(), 0.30), then(turn(lamp.id, yaw(90.0)), go(lamp.id, Way::down(), 0.30))] {
        assert_eq!(judged(&bumped, &idea), NoLimit, "{idea:?}");
    }
    for idea in [go(camera.id, Way::back(), 0.30), go(camera.id, Way::down(), 0.30), then(turn(lamp.id, yaw(90.0)), go(camera.id, Way::back(), 0.30))] {
        assert_eq!(judged(&bumped, &idea), Ask, "{idea:?}");
    }
}

// ---------------------------------------------------------------- one phone that is two things

/// A phone whose picture and sound came from two programs, and which the person has joined.
fn phone() -> (Registry, Thing, Thing) {
    let mut devices = Registry::default();
    devices.look(look("camera-link", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Pairing, "p1", "Front phone")])).unwrap();
    devices.look(look("sound", End::Complete, vec![seen(DeviceKind::Microphone, KeyIs::Port, "m1", "Phone sound")])).unwrap();
    let (camera, sound) = (devices.find("camera-link", "p1").unwrap(), devices.find("sound", "m1").unwrap());
    devices.same(Who::Person, camera, sound).unwrap();
    let camera = Thing { device: Some(camera), part: "back camera".into(), ..known_front() };
    let microphone = Thing { device: Some(sound), part: "microphone".into(), turn: level(), ..thing(ThingKind::Microphone, "Phone microphone", [0.0, -1.2, 1.44]) };
    (devices, camera, microphone)
}

#[test]
fn one_phone_that_is_two_things_moves_as_one() {
    let (devices, camera, microphone) = phone();
    let wide = Thing { device: camera.device, part: "wide camera".into(), turn: level(), ..thing(ThingKind::Camera, "Front camera, wide", [0.0, -1.2, 1.45]) };
    let room = room_with(&[&camera, &microphone, &wide]);
    let says = |room: &Room, idea: &Idea| room.judge(&devices, Who::Assistant, idea).says;
    let other_names = [&microphone, &wide];
    let toward = Way::room([0.0, -1.0, 0.0], "toward the back wall");
    for (what, room) in [
        ("a wall", limit(&room, &blocked(camera.id, Way::back(), no_distance(), WALL))),
        ("a height", limit(&room, &rule(camera.id, Rule::Height { least: Some(1.44), most: Some(1.46) }, "Tripod"))),
        ("bolted down", limit(&room, &rule(camera.id, Rule::Fixed { what: Hold::At }, "Bolted down"))),
        ("a locked place", edit(&room, Who::Person, camera.id, |t| t.locks = [Hold::At].into()).unwrap()),
        ("hands off", edit(&room, Who::Person, camera.id, |t| t.switches.ai = false).unwrap()),
    ] {
        let far = if what == "a height" { Way::up() } else { toward.clone() };
        assert_eq!(says(&room, &go(camera.id, far.clone(), 0.3)), No, "{what}");
        for other in other_names {
            assert_eq!(says(&room, &go(other.id, far.clone(), 0.3)), Ask, "{what}, moved as {}", other.name);
            assert_eq!(room.judge(&devices, Who::Assistant, &go(other.id, far.clone(), 0.3)).unchecked, Vec::<Id>::new());
        }
    }
    for (what, room) in [
        ("a locked turn", edit(&room, Who::Person, camera.id, |t| t.locks = [Hold::Turn].into()).unwrap()),
        ("a fixed turn", limit(&room, &rule(camera.id, Rule::Fixed { what: Hold::Turn }, "It is screwed on"))),
        ("a wall", limit(&room, &blocked(camera.id, Way::back(), no_distance(), WALL))),
    ] {
        for other in other_names {
            assert_eq!(says(&room, &turn(other.id, yaw(90.0))), Ask, "{what}, turned as {}", other.name);
        }
    }
    let walled = limit(&room, &blocked(camera.id, Way::back(), no_distance(), WALL));
    let offers = walled.free(&devices, Who::Assistant, microphone.id, 1.0);
    assert_eq!(offers.iter().find(|f| f.way == Way::back()).unwrap().far, 0.0);
    let why = walled.judge(&devices, Who::Assistant, &go(microphone.id, toward, 0.3)).because;
    assert!(why.contains("one device") && why.contains(WALL), "{why}");
    assert_eq!(says(&walled, &go(microphone.id, Way::forward(), 0.3)), NoLimit, "away from the wall");
}

#[test]
fn a_stand_of_its_own_settles_it() {
    let (devices, camera, microphone) = phone();
    let stand = |name: &str, x| Thing { turn: level(), ..thing(ThingKind::Object, name, [x, -1.2, 0.0]) };
    let (tripod, person_) = (stand("Tripod", 0.0), stand("Presenter", 1.0));
    let on = |t: &Thing, parent: Option<&Thing>| Thing { parent: parent.map(|p| p.id), at: Measure::tape([0.0, 0.0, 1.4], 0.01), ..t.clone() };
    let says = |camera_on: Option<&Thing>, microphone_on: Option<&Thing>| {
        let (camera, microphone) = (on(&camera, camera_on), on(&microphone, microphone_on));
        let room = limit(&room_with(&[&tripod, &person_, &camera, &microphone]), &blocked(camera.id, Way::back(), no_distance(), WALL));
        room.judge(&devices, Who::Assistant, &go(microphone.id, Way::back(), 0.3)).says
    };
    assert_eq!(says(Some(&tripod), Some(&person_)), NoLimit, "a clip-on microphone moves alone");
    assert_eq!([says(None, None), says(Some(&tripod), None), says(None, Some(&person_)), says(Some(&tripod), Some(&tripod))], [Ask; 4]);
    // Hanging on the camera, it may move alone or take the camera along.
    let hanging = Thing { parent: Some(camera.id), at: Measure::tape([0.0, 0.0, -0.05], 0.01), ..microphone.clone() };
    let room = limit(&room_with(&[&camera, &hanging]), &blocked(camera.id, Way::back(), no_distance(), WALL));
    assert_eq!(room.judge(&devices, Who::Assistant, &go(hanging.id, Way::back(), 0.3)).says, Ask);
}

// ---------------------------------------------------------------- after a turn

#[test]
fn a_refused_move_after_a_turn_never_comes_back() {
    let camera = known_front();
    let on_stand = Thing { at: Measure::tape([0.0, 0.0, 1.4], 0.01), ..front() };
    let tripod = thing(ThingKind::Object, "Tripod", [0.0, -1.2, 0.0]); // nobody measured which way it faces
    let hanging = Thing { parent: Some(tripod.id), ..on_stand };
    for (room, id) in [(room_with(&[&camera]), camera.id), (room_with(&[&tripod, &hanging]), hanging.id)] {
        let turned = |far, times| then(turn(id, yaw(20.0)), many(id, Way::back(), far, times));
        assert_eq!(judged(&room, &turned(0.30, 1)), NoLimit);
        let (after, ask) = refused(&room, &turned(0.30, 1), 1, &not_possible(None, WALL));
        assert_eq!(ask, None, "the wall rules the idea out, so there is nothing to ask");
        let after: Room = serde_json::from_str(&serde_json::to_string(&after).unwrap()).unwrap();
        for (far, times) in [(0.30, 1), (0.28, 1), (0.25, 1), (0.05, 1), (0.50, 1), (0.15, 2), (0.01, 30)] {
            assert_eq!(judged(&after, &turned(far, times)), No, "{times} x {far}");
        }
        assert_eq!(judged(&after, &then(turn(id, yaw(20.0)), go(id, Way::up(), 0.30))), NoLimit);
        assert_eq!(judged(&after, &go(id, Way::forward(), 0.30)), if id == camera.id { NoLimit } else { Ask }, "from an unknown turn it can be any way");
    }
    // A quarter turn: straight back was never refused.
    let quarter = |far| then(turn(camera.id, yaw(90.0)), go(camera.id, Way::back(), far));
    let (after, _) = refused(&room_with(&[&camera]), &quarter(0.30), 1, &not_possible(None, WALL));
    assert_eq!([judged(&after, &quarter(0.30)), judged(&after, &go(camera.id, Way::back(), 0.30))], [No, NoLimit]);
}

#[test]
fn a_number_after_a_turn_counts_from_the_turned_camera() {
    let camera = known_front();
    let room = room_with(&[&camera]);
    for degrees in [20.0, 90.0] {
        let turned = |far| then(turn(camera.id, yaw(degrees)), go(camera.id, Way::back(), far));
        let clear = Measure::typed(0.10, Some(0.02), "10 cm");
        let said = not_possible(Some(Rule::Blocked { toward: Way::back(), clear, after: Default::default() }), "The wall is 10 cm behind it then");
        let (after, ask) = refused(&room, &turned(0.30), 1, &said);
        assert_eq!(ask, None);
        assert_eq!([0.05, 0.08, 0.11, 0.20, 0.30].map(|far| judged(&after, &turned(far))), [NoLimit, NoLimit, Ask, No, No], "{degrees}");
        assert_eq!(judged(&after, &go(camera.id, Way::back(), 0.30)) == NoLimit, degrees == 90.0);
    }
}

#[test]
fn a_move_after_a_turn_is_judged_as_asked_and_as_done_by_hand() {
    let camera = known_front();
    let room = limit(&room_with(&[&camera]), &blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), WALL));
    let after = |degrees, far| judged(&room, &then(turn(camera.id, yaw(degrees)), go(camera.id, Way::back(), far)));
    assert_eq!([after(5.0, 0.60), after(5.0, 0.30), after(90.0, 0.60), after(180.0, 0.60)], [No, NoLimit, Ask, Ask]);
}

#[test]
fn a_refused_turn_leaves_a_question() {
    let camera = known_front();
    let room = room_with(&[&camera]);
    let to = |degrees| turn(camera.id, yaw(degrees));
    let (after, ask) = refused(&room, &to(30.0), 0, &not_possible(None, "The cable is too short"));
    assert!(ask.unwrap().contains("turned at all"));
    assert_eq!([30.0, 29.5, 29.0, 31.0, 35.0, 90.0, -30.0].map(|d| judged(&after, &to(d))), [No, No, No, No, Ask, Ask, Ask]);
    assert_eq!(judged(&after, &go(camera.id, Way::back(), 0.30)), NoLimit, "nothing was said about moving it");
    // The answer: it cannot be turned.
    let fixed = Limit { id: after.limits()[0].id, ..rule(camera.id, Rule::Fixed { what: Hold::Turn }, "The cable is too short") };
    let after = limit(&after, &fixed);
    assert_eq!((after.limits().len(), [30.0, 35.0, -30.0].map(|d| judged(&after, &to(d)))), (1, [No; 3]));
}

#[test]
fn a_refused_centimeter_is_a_wall() {
    let camera = known_front();
    for tiny in [0.002, 0.005, 0.01, 0.02] {
        let (after, ask) = refused(&room_with(&[&camera]), &go(camera.id, Way::back(), tiny), 0, &not_possible(None, WALL));
        assert_eq!((ask, [tiny, 0.03, 0.30].map(|far| back(&after, &camera, far))), (None, [No; 3]), "{tiny}");
        assert_eq!(judged(&after, &go(camera.id, Way::left(), 0.30)), NoLimit);
    }
}

#[test]
fn the_steps_before_the_refused_one_were_not_refused() {
    let camera = known_front();
    let idea = many(camera.id, Way::back(), 0.20, 2);
    let (after, _) = refused(&room_with(&[&camera]), &idea, 1, &not_possible(None, WALL));
    assert_eq!(judged(&after, &idea), No);
    // And a step is refused for itself, not because of what comes after it.
    let tiny = then(go(camera.id, Way::back(), 0.005), go(camera.id, Way::back(), 0.30));
    assert_eq!(back(&refused(&room_with(&[&camera]), &tiny, 0, &not_possible(None, WALL)).0, &camera, 0.008), No);
    assert_eq!([0.10, 0.19].map(|far| back(&after, &camera, far)), [Ask, Ask], "nobody said that the first 20 cm are not there");
    assert_eq!([0.30, 0.45].map(|far| back(&after, &camera, far)), [No, No]);
}

// ---------------------------------------------------------------- taken out and put back

#[test]
fn a_thing_that_comes_back_without_a_place_asks() {
    let camera = Thing { at: Measure::unknown("Not measured"), ..known_front() };
    let room = limit(&room_with(&[&camera]), &blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), WALL));
    assert_eq!(back(&room, &camera, 0.30), NoLimit);
    let again = put(&person(&room, Change::Remove { thing: camera.id }), &camera);
    assert_eq!([0.30, 0.60].map(|far| back(&again, &camera, far)), [Ask, No]);
    let sure = person(&again, Change::Sure { thing: camera.id });
    assert_eq!([0.30, 0.60].map(|far| back(&sure, &camera, far)), [NoLimit, No], "the person has looked");
    // The same for what is in the way.
    let (camera, bench) = (known_front(), Thing { at: Measure::unknown("Not measured"), ..bench() });
    let room = limit(&room_with(&[&camera, &bench]), &behind(&camera, &bench, Measure::tape(0.45, 0.01)));
    let again = put(&person(&room, Change::Remove { thing: bench.id }), &bench);
    assert_eq!([0.30, 0.60].map(|far| back(&again, &camera, far)), [Ask, No]);
}

#[test]
fn undo_brings_a_thing_back_with_a_question() {
    let folder = tempfile::tempdir().unwrap();
    let camera = Thing { at: Measure::unknown("Not measured"), ..front() };
    let room = limit(&room_with(&[&camera]), &blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), WALL));
    let mut open = OpenRoom::create(folder.path(), room, T0).unwrap();
    assert_eq!(back(open.room(), &camera, 0.30), NoLimit);
    open.change(Who::Person, open.room().count(), Change::Remove { thing: camera.id }, T0 + 1).unwrap();
    open.undo(Who::Person, T0 + 2).unwrap();
    assert_eq!([0.30, 0.60].map(|far| back(open.room(), &camera, far)), [Ask, No]);
}

#[test]
fn the_same_device_put_in_again_meets_its_old_limits() {
    let (devices, camera, _) = phone();
    let says = |room: &Room, idea: &Idea| room.judge(&devices, Who::Assistant, idea);
    for (rule_, idea) in [
        (Rule::Blocked { toward: Way::back(), clear: no_distance(), after: Default::default() }, go(camera.id, Way::back(), 0.3)),
        (Rule::Height { least: None, most: Some(1.6) }, go(camera.id, Way::up(), 0.3)),
        (Rule::Fixed { what: Hold::Turn }, turn(camera.id, yaw(30.0))),
        (Rule::NotThis { step: turn(camera.id, yaw(30.0)).steps[0].clone() }, turn(camera.id, yaw(30.0))),
    ] {
        let room = limit(&room_with(&[&camera]), &rule(camera.id, rule_, WALL));
        assert_eq!(says(&room, &idea).says, No);
        let new = Thing { id: Id::new_v4(), name: "Main camera".into(), ..camera.clone() };
        let room = put(&person(&room, Change::Remove { thing: camera.id }), &new);
        let mut again = idea.clone();
        match &mut again.steps[0] {
            Step::Move { on, .. } | Step::Turn { on, .. } | Step::Set { on, .. } => *on = new.id,
        }
        let verdict = says(&room, &again);
        assert_eq!(verdict.says, Ask, "{again:?}");
        assert!(verdict.because.contains("Front camera") && verdict.because.contains(WALL), "{}", verdict.because);
        assert_eq!(says(&room, &go(new.id, Way::room([0.0, 0.0, -1.0], "down"), 0.1)).says, NoLimit);
        assert!(line(&room, "Front camera").contains("taken out"), "{}", tell(&room, &devices));
        // The person says that it still holds. The new thing gets it, and there is one limit.
        let mut holds = Limit { on: new.id, ..room.limits()[0].clone() };
        if let Rule::NotThis { step: Step::Turn { on, .. } } = &mut holds.rule {
            *on = new.id;
        }
        let room = limit(&room, &holds);
        assert_eq!((room.limits().len(), says(&room, &again).says), (1, No));
    }
}

// ---------------------------------------------------------------- the same value in other words

#[test]
fn practically_the_same_value_is_the_same_value() {
    let camera = Thing { device: None, ..known_front() };
    let light = Thing::new(ThingKind::Light, "Key light");
    let room = room_with(&[&camera, &light]);
    let mode = |width, height, fps| Setting::Picture(Picture { width, height, fps });
    let not = |on, what, to: Setting| limit(&room, &rule(on, Rule::NotThis { step: set(on, what, to).steps[0].clone() }, "It gets too hot"));
    // A room without a device asks about everything, so a limit is looked for by its own words.
    let by_limit = |room: &Room, on, what, to: Setting| {
        let verdict = room.judge(&none(), Who::Assistant, &set(on, what, to));
        (verdict.limit.is_some() && verdict.says == No, verdict.says)
    };
    let hot = not(camera.id, Word::Picture, mode(3840, 2160, Some(60.0)));
    for (to, same) in [
        (mode(3840, 2160, Some(60.0)), true),
        (mode(3840, 2160, Some(59.94)), true),
        (mode(2160, 3840, Some(60.0)), true),
        (mode(3840, 2160, Some(50.0)), false),
        (mode(1920, 1080, Some(60.0)), false),
    ] {
        assert_eq!(by_limit(&hot, camera.id, Word::Picture, to.clone()).0, same, "{to}");
    }
    let hue = not(light.id, Word::Hue, Setting::Number(0.0));
    for (to, same) in [(360.0, true), (359.5, true), (0.5, true), (2.0, false), (180.0, false)] {
        assert_eq!(by_limit(&hue, light.id, Word::Hue, Setting::Number(to)).0, same, "{to}");
    }
    // A mode without its rate can be the refused one. A device that takes both shows the difference.
    let mut devices = Registry::default();
    devices.look(look("invented", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Serial, "Z1", "Camera")])).unwrap();
    let id = devices.find("invented", "Z1").unwrap();
    let list = vec![mode(3840, 2160, Some(60.0)), mode(3840, 2160, None), mode(1920, 1080, Some(30.0))];
    let kelvin = settable(Word::WhiteBalance, Shape::Choices { list: vec![Setting::Text("auto".into()), Setting::Text("locked".into())] });
    devices.learn(Who::Program, id, vec![settable(Word::Picture, Shape::Choices { list }), kelvin], T0).unwrap();
    let known = Thing { device: Some(id), ..camera.clone() };
    let hot = limit(&room_with(&[&known]), &rule(known.id, Rule::NotThis { step: set(known.id, Word::Picture, mode(3840, 2160, Some(60.0))).steps[0].clone() }, "It gets too hot"));
    let says = |room: &Room, what, to| room.judge(&devices, Who::Assistant, &set(known.id, what, to)).says;
    assert_eq!([mode(3840, 2160, None), mode(1920, 1080, Some(30.0))].map(|to| says(&hot, Word::Picture, to)), [Ask, NoLimit]);
    let auto = limit(&room_with(&[&known]), &rule(known.id, Rule::NotThis { step: set(known.id, Word::WhiteBalance, Setting::Text("auto".into())).steps[0].clone() }, "It pumps"));
    assert_eq!(["auto", "locked"].map(|to| says(&auto, Word::WhiteBalance, Setting::Text(to.into()))), [No, NoLimit]);
    // What a control shows after something was set stays strict: 59.94 is not 60.
    let shown = Outcome::Reads(mode(3840, 2160, Some(59.94))).shown(&mode(3840, 2160, Some(60.0)), Reply::Device, None);
    assert!(shown.words.contains("not at"), "{}", shown.words);
}

// ---------------------------------------------------------------- the words say what the answers say

#[test]
fn a_limit_says_what_is_left_now() {
    let camera = known_front();
    let room = limit(&room_with(&[&camera]), &blocked(camera.id, Way::back(), Measure::tape(0.40, 0.01), "The wall is 40 cm behind it"));
    assert!(line(&room, "can go back").contains("at most 40 cm (16 in), measured with a tape"));
    let at = |y| edit(&room, Who::Person, camera.id, |t| t.at = Measure::tape([0.0, y, 1.45], 0.01)).unwrap();
    // 20 cm further back, 38 cm further back, and 1 m away from the wall.
    for (y, left) in [(-1.4, "at most 20 cm (8 in) from where it stands now"), (-1.58, "at most 5 cm (2 in) from where it stands now, and perhaps not at all"), (-0.2, "at most 1.40 m (4 ft 7 in) from where it stands now")] {
        let words = line(&at(y), "can go back");
        assert!(words.contains(left) && !words.contains("40 cm"), "{words}");
    }
    assert!(line(&at(-1.7), "Front camera cannot go back").contains("any more"));
    assert!(tell(&at(-1.4), &none()).contains("You said: The wall is 40 cm behind it"), "the person's own words stay");
    // Turned round, the wall is in front of it.
    let turned = edit(&room, Who::Person, camera.id, |t| t.turn = Measure::tape(yaw(180.0), 0.5)).unwrap();
    assert_eq!([Way::back(), Way::forward()].map(|way| judged(&turned, &go(camera.id, way, 0.6))), [NoLimit, No]);
    assert!(line(&turned, "can go back").contains("the way it faced when you said so"), "{}", line(&turned, "can go back"));
    let lost = person(&room, Change::Moved { thing: camera.id });
    assert!(line(&lost, "can go back").contains("nobody knows how far"), "{}", line(&lost, "can go back"));
    // What is in the way came closer, or went somewhere.
    let (room, _, bench) = with_bench();
    let closer = edit(&room, Who::Person, bench.id, |t| t.at = Measure::tape([0.0, -1.7, 0.0], 0.01)).unwrap();
    assert!(line(&closer, "can go back").contains("at most 15 cm (6 in) from where it stands now"));
    assert!(line(&person(&room, Change::Moved { thing: bench.id }), "can go back").contains("nobody knows how far"));
    // Without any room, and after a turn.
    let none_left = limit(&room_with(&[&camera]), &blocked(camera.id, Way::back(), no_distance(), WALL));
    assert!(line(&none_left, "Front camera cannot go back").contains("at all"));
    let (after, _) = refused(&room_with(&[&camera]), &then(turn(camera.id, yaw(20.0)), go(camera.id, Way::back(), 0.30)), 1, &not_possible(None, WALL));
    assert!(line(&after, "cannot go back").contains("20 degrees to the left"), "{}", line(&after, "cannot go back"));
}

#[test]
fn what_is_left_is_told_no_more_exactly_than_it_is_known() {
    let camera = Thing { at: Measure::tape([0.0, -1.2, 1.45], 0.001), ..known_front() };
    let with = |clear| limit(&room_with(&[&camera]), &blocked(camera.id, Way::back(), clear, WALL));
    let (taped, typed) = (with(Measure::tape(0.40, 0.001)), with(Measure::typed(0.40, None, "40 cm")));
    // How far it was moved back, how exact that is, and the answers for 5 mm, 10 cm and 30 cm more.
    for (room, moved, error, says, words) in [
        (&taped, 0.20, 0.01, [NoLimit, NoLimit, No], "can go back at most 20 cm (8 in) from where it stands now, within 1 cm."),
        (&taped, 0.40, 0.20, [Ask, Ask, No], "can go back at most 20 cm (8 in) from where it stands now, and perhaps not at all."),
        (&taped, 0.39, 0.01, [Ask, No, No], "can go back at most 2 cm (1 in) from where it stands now, and perhaps not at all."),
        (&taped, 0.391, 0.001, [NoLimit, No, No], "can go back at most 9 mm from where it stands now, within 3 mm."),
        (&taped, 0.44, 0.001, [No, No, No], "cannot go back any more."),
        (&typed, 0.20, 0.001, [Ask, Ask, No], "can go back at most 20 cm (8 in) from where it stands now, and nobody knows how exact that is."),
        (&typed, 0.42, 0.03, [Ask, No, No], "can go back at most 1 cm from where it stands now, and nobody knows how exact that is."),
    ] {
        let room = edit(room, Who::Person, camera.id, |t| t.at = Measure::tape([0.0, -1.2 - moved, 1.45], error)).unwrap();
        assert_eq!([0.005, 0.10, 0.30].map(|far| back(&room, &camera, far)), says, "{moved} within {error}");
        assert!(line(&room, "Front camera can").contains(words), "{moved} within {error}: {}", line(&room, "Front camera can"));
    }
}

#[test]
fn a_height_says_what_is_left_under_a_lamp_that_was_moved() {
    let camera = known_front();
    let lamp = Thing { turn: level(), ..thing(ThingKind::Light, "Lamp", [0.0, -1.2, 2.0]) };
    let below = Limit { in_the_way: Some(lamp.id), ..rule(camera.id, Rule::Height { least: None, most: Some(1.80) }, "The lamp hangs there") };
    let lower = |room: &Room| edit(room, Who::Person, lamp.id, |t| t.at = Measure::tape([0.0, -1.2, 1.8], 0.01)).unwrap();
    let says = |room: &Room, way: fn() -> Way, all: [f64; 3]| all.map(|far| judged(room, &go(camera.id, way(), far)));
    let room = limit(&room_with(&[&camera, &lamp]), &below);
    assert!(line(&room, "Front camera can").contains("only be at most 1.80 m (5 ft 11 in) high"));
    let words = tell(&lower(&room), &none());
    assert!(words.contains("Front camera can go up at most 16 cm (6 in) from where it stands now, within 3 cm") && !words.contains("most 1.80 m"), "{words}");
    assert_eq!(says(&lower(&room), Way::up, [0.10, 0.16, 0.25]), [NoLimit, Ask, No]);
    // A lamp that comes down makes no room below, so the lowest place is a limit of its own.
    let both = Limit { rule: Rule::Height { least: Some(1.0), most: Some(1.80) }, ..below.clone() };
    let why = by(&room, Who::Person, Change::PutLimit { limit: both }).unwrap_err();
    assert!(why.contains("one by one"), "{why}");
    let both = lower(&limit(&room, &rule(camera.id, Rule::Height { least: Some(1.0), most: None }, "The tripod ends there")));
    assert_eq!(says(&both, Way::up, [0.10, 0.16, 0.25]), [NoLimit, Ask, No]);
    assert_eq!(says(&both, Way::down, [0.40, 0.46, 0.55]), [NoLimit, Ask, No]);
    let gone = person(&room, Change::Moved { thing: lamp.id });
    assert!(line(&gone, "can go up").contains("nobody knows how far. Lamp was moved since then"), "{}", line(&gone, "can go up"));
    // Perhaps bumped: the number still stands, and the words say on what condition.
    let bumped = by(&room, Who::Assistant, Change::Doubt { thing: lamp.id, why: "It looks different in the picture".into() }).unwrap();
    assert!(line(&bumped, "1.80 m").contains("if everything still stands as saved"), "{}", line(&bumped, "1.80 m"));
}

#[test]
fn the_words_about_a_direction_stay_true_when_things_move() {
    // Up is up, whichever way the camera faces.
    let camera = known_front();
    let room = limit(&room_with(&[&camera]), &blocked(camera.id, Way::up(), Measure::tape(0.40, 0.01), "The shelf is above it"));
    let turned = edit(&room, Who::Person, camera.id, |t| t.turn = Measure::tape(yaw(180.0), 0.5)).unwrap();
    assert_eq!([0.30, 0.60].map(|far| judged(&turned, &go(camera.id, Way::up(), far))), [NoLimit, No]);
    assert!(!line(&turned, "can go up").contains("faced"), "{}", line(&turned, "can go up"));
    // A limit for the turned camera says so, also after somebody has moved it.
    let idea = then(turn(camera.id, yaw(20.0)), go(camera.id, Way::back(), 0.30));
    let clear = Measure::typed(0.10, Some(0.02), "10 cm");
    let said = not_possible(Some(Rule::Blocked { toward: Way::back(), clear, after: Default::default() }), "The wall is 10 cm behind it then");
    let (after, _) = refused(&room_with(&[&camera]), &idea, 1, &said);
    let at = |y| edit(&after, Who::Person, camera.id, |t| t.at = Measure::tape([0.0, y, 1.45], 0.01)).unwrap();
    for (room, words) in [(after.clone(), "at most 10 cm"), (at(-1.0), "at most 29 cm"), (at(-1.4), "cannot go back any more"), (person(&after, Change::Moved { thing: camera.id }), "nobody knows how far")] {
        let told = line(&room, "go back");
        assert!(told.contains("once Front camera is turned 20 degrees to the left") && told.contains(words), "{words}: {told}");
    }
}

#[test]
fn who_said_it_reaches_the_person() {
    let camera = known_front();
    let room = room_with(&[&camera]);
    let noted = by(&room, Who::Assistant, Change::PutLimit { limit: blocked(camera.id, Way::back(), no_distance(), "A shelf is behind it") }).unwrap();
    let said = limit(&room, &blocked(camera.id, Way::back(), no_distance(), "A shelf is behind it"));
    for (room, words) in [(noted, "The assistant noted: A shelf is behind it"), (said, "You said: A shelf is behind it")] {
        let verdict = room.judge(&none(), Who::Person, &go(camera.id, Way::back(), 0.3));
        assert_eq!((verdict.says, verdict.because.as_str()), (No, words));
        assert!(tell(&room, &none()).contains(words));
        let doubted = person(&room, Change::Moved { thing: camera.id });
        assert!(doubted.judge(&none(), Who::Person, &go(camera.id, Way::back(), 0.3)).because.ends_with(words));
    }
}
