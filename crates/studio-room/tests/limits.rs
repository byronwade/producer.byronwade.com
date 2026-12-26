//! REAL-22, the part this library holds: a wall becomes a limit, another idea stays possible, and the impossible one
//! never comes back. With the attacks from the review of December 23.
mod common;
use common::*;
use studio_room::{Ruling::*, *};

const WALL: &str = "I can't move it back. There's a wall behind it.";

#[test]
fn the_conversation_from_the_request() {
    let folder = tempfile::tempdir().unwrap();
    let (none, front) = (Registry::default(), front());
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    let back = go(front.id, Way::back(), 0.3048);
    assert_eq!(open.room().judge(&none, Who::Assistant, &back).says, NoLimit);

    let question = open.refuse(&none, Who::Assistant, &back, 0, not_possible(None, WALL), T0).unwrap();
    assert_eq!(question, None, "a wall behind it rules the idea out, so there is nothing to ask");

    // Studio is closed and opened.
    let mut open = reopen(folder.path()).unwrap();
    let verdict = open.room().judge(&none, Who::Assistant, &back);
    assert_eq!((verdict.says, verdict.because.contains("wall")), (No, true), "{}", verdict.because);
    let limit = open.room().limits()[0].clone();
    assert_eq!((verdict.limit, limit.by, limit.because.as_str()), (Some(limit.id), Who::Assistant, WALL));

    let level = |x: f64, y: f64| Way { frame: Frame::Own, dir: [x / x.hypot(y), y / x.hypot(y), 0.0], words: "at an angle".into() };
    let table = [
        (go(front.id, Way::back(), 0.20), No),
        (go(front.id, Way::back(), 3.0), No),
        (go(front.id, level(-1.0, -1.0), 0.30), No),
        (go(front.id, Way::up(), 0.20), NoLimit),
        (go(front.id, Way::room([0.0, 0.0, 1.0], "up"), 0.20), NoLimit),
        (go(front.id, Way::left(), 0.30), NoLimit),
        (go(front.id, Way::forward(), 0.30), NoLimit),
        // Nobody knows where the camera points, so nobody knows whether this goes into the wall.
        (go(front.id, Way::room([0.0, 1.0, 0.0], "toward the bench"), 0.30), Ask),
    ];
    for (idea, wanted) in &table {
        assert_eq!(open.room().judge(&none, Who::Assistant, idea).says, *wanted, "{idea:?}");
    }

    // Undo takes back the layout and never a wall.
    let mut moved = open.room().thing(front.id).unwrap().clone();
    moved.name = "Main camera".into();
    open.change(Who::Person, open.room().count(), Change::Put { thing: Box::new(moved) }, T0).unwrap();
    open.undo(Who::Person, T0).unwrap();
    assert_eq!(open.room().thing(front.id).unwrap().name, "Front camera");
    assert_eq!(open.room().judge(&none, Who::Assistant, &back).says, No);

    let count = open.room().count();
    open.change(Who::Person, count, Change::SwitchLimit { id: limit.id, active: false }, T0).unwrap();
    assert_eq!(open.room().judge(&none, Who::Assistant, &back).says, NoLimit);
    open.change(Who::Person, count + 1, Change::SwitchLimit { id: limit.id, active: true }, T0).unwrap();
    assert_eq!(open.room().judge(&none, Who::Assistant, &back).says, No);
}

// ---------------------------------------------------------------- what a refusal saves

#[test]
fn a_matter_of_taste_saves_nothing_and_leaves_the_rest_free() {
    let folder = tempfile::tempdir().unwrap();
    let (none, front) = (Registry::default(), front());
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    let asked = open.refuse(&none, Who::Assistant, &go(front.id, Way::back(), 0.30), 0, Said::DontWant, T0).unwrap();
    assert_eq!((asked, open.room().limits().len(), open.room().count()), (None, 0, 1));
    let says = |open: &OpenRoom, far| open.room().judge(&none, Who::Assistant, &go(front.id, Way::back(), far)).says;
    assert_eq!([0.05, 0.25, 0.30, 0.45].map(|far| says(&open, far)), [NoLimit, NoLimit, No, No]);
    assert_eq!(open.room().judge(&none, Who::Assistant, &go(front.id, Way::left(), 0.30)).says, NoLimit);
    assert_eq!(open.room().judge(&none, Who::Person, &go(front.id, Way::back(), 0.30)).says, NoLimit, "the person may change their mind");
    drop(open);
    assert_eq!(says(&reopen(folder.path()).unwrap(), 0.30), NoLimit, "dropped only until Studio closes");
}

#[test]
fn a_move_nobody_wanted_does_not_come_back_in_other_directions() {
    let folder = tempfile::tempdir().unwrap();
    let none = Registry::default();
    // It looks to the left of the room, so its back is to the right and its left is away from the bench.
    let side = Thing { turn: Measure::tape(yaw(90.0), 1.0), ..front() };
    let mut open = OpenRoom::create(folder.path(), room_with(&[&side]), T0).unwrap();
    let says = |open: &OpenRoom, toward, far| open.room().judge(&none, Who::Assistant, &go(side.id, toward, far)).says;
    let (right, away) = (|| Way::room([1.0, 0.0, 0.0], "to the right"), || Way::room([0.0, -1.0, 0.0], "away from the bench"));
    open.refuse(&none, Who::Assistant, &go(side.id, Way::back(), 0.30), 0, Said::DontWant, T0).unwrap();
    assert_eq!([says(&open, right(), 0.30), says(&open, right(), 0.10), says(&open, away(), 0.30)], [No, NoLimit, NoLimit]);
    open.refuse(&none, Who::Assistant, &go(side.id, away(), 0.20), 0, Said::No, T0).unwrap();
    assert_eq!([says(&open, Way::left(), 0.20), says(&open, Way::left(), 0.10), says(&open, Way::right(), 0.20)], [No, NoLimit, NoLimit]);
    // Turned round first, its left is toward the bench. "Back" is what the person said no to, in the same words.
    let after_a_turn = |toward, far| Idea { steps: [turn(side.id, yaw(-90.0)).steps, go(side.id, toward, far).steps].concat(), words: String::new() };
    assert_eq!(open.room().judge(&none, Who::Assistant, &after_a_turn(Way::left(), 0.20)).says, NoLimit);
    assert_eq!(open.room().judge(&none, Who::Assistant, &after_a_turn(Way::back(), 0.30)).says, No);

    // Knowing only roughly where it points does not make the refused way any shorter.
    let rough = Thing { turn: Measure::typed(yaw(0.0), Some(60.0), "more or less at the bench"), ..front() };
    let room = not_wanted(&room_with(&[&rough]), &none, &go(rough.id, Way::back(), 0.30), 0);
    assert_eq!([0.20, 0.30].map(|far| judged(&room, &go(rough.id, away(), far))), [NoLimit, No]);

    // While nobody knows where it points, nobody can say that these are one move.
    let (folder, front) = (tempfile::tempdir().unwrap(), front());
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    open.refuse(&none, Who::Assistant, &go(front.id, Way::back(), 0.30), 0, Said::DontWant, T0).unwrap();
    assert_eq!(open.room().judge(&none, Who::Assistant, &go(front.id, away(), 0.30)).says, NoLimit);
    // Up is up, wherever it points.
    open.refuse(&none, Who::Assistant, &go(front.id, Way::up(), 0.20), 0, Said::DontWant, T0).unwrap();
    assert_eq!(open.room().judge(&none, Who::Assistant, &go(front.id, Way::room([0.0, 0.0, 1.0], "up"), 0.20)).says, No);
}

#[test]
fn an_idea_nobody_wanted_does_not_come_back_with_a_detour() {
    let front = front();
    let ways = |steps: &[(Way, f64)]| Idea { steps: steps.iter().map(|(toward, far)| Step::Move { on: front.id, toward: toward.clone(), far: *far }).collect(), words: String::new() };
    let (back, forward, left) = (Way::back(), Way::forward(), Way::left());
    let idea = ways(&[(forward.clone(), 0.50), (back.clone(), 0.30)]);
    let room = not_wanted(&room_with(&[&front]), &Registry::default(), &idea, 1);
    for (steps, wanted) in [
        (idea, No),
        (ways(&[(back.clone(), 0.15), (left.clone(), 0.50), (back.clone(), 0.15)]), No),
        (ways(&[(back.clone(), 0.30), (forward.clone(), 0.50)]), No),
        (ways(&[(back.clone(), 0.20), (forward.clone(), 0.20), (back.clone(), 0.20)]), NoLimit),
        (ways(&[(forward, 0.50), (back, 0.20)]), NoLimit),
        (ways(&[(left, 0.50)]), NoLimit),
    ] {
        assert_eq!(judged(&room, &steps), wanted, "{steps:?}");
    }
}

#[test]
fn a_no_to_one_centimeter_is_no_no_to_everything() {
    let front = known_front();
    let tiny = go(front.id, Way::back(), 0.01);
    let not_this = rule(front.id, Rule::NotThis { step: tiny.steps[0].clone() }, "It creaks");
    for room in [not_wanted(&room_with(&[&front]), &Registry::default(), &tiny, 0), limit(&room_with(&[&front]), &not_this)] {
        for (idea, wanted) in [
            (go(front.id, Way::left(), 0.30), NoLimit),
            (go(front.id, Way::forward(), 0.30), NoLimit),
            (turn(front.id, yaw(20.0)), NoLimit),
            (tiny.clone(), No),
            (many(front.id, Way::back(), 0.005, 3), No),
        ] {
            assert_eq!(judged(&room, &idea), wanted, "{idea:?}");
        }
    }
}

#[test]
fn an_idea_nobody_wanted_does_not_come_back_under_another_name() {
    let (devices, phone) = zoom_camera();
    let stand = Thing { turn: level(), ..thing(ThingKind::Object, "Tripod", [0.0, -1.2, 0.0]) };
    let plug = thing(ThingKind::Object, "Plug", [0.5, -1.2, 0.0]);
    let on_it = |kind, name: &str, up: f64| Thing { parent: Some(stand.id), device: Some(phone), turn: level(), ..thing(kind, name, [0.0, 0.0, up]) };
    let camera = Thing { relations: vec![Relation { kind: RelationKind::PoweredBy, to: plug.id }], ..on_it(ThingKind::Camera, "Front camera", 1.45) };
    let microphone = on_it(ThingKind::Microphone, "Phone microphone", 1.44);
    let room = room_with(&[&stand, &plug, &camera, &microphone]);
    let says = |room: &Room, idea: &Idea| room.judge(&devices, Who::Assistant, idea).says;

    let room = not_wanted(&room, &devices, &go(camera.id, Way::back(), 0.30), 0);
    for on in [camera.id, stand.id, microphone.id] {
        assert_eq!([0.10, 0.30, 0.50].map(|far| says(&room, &go(on, Way::back(), far))), [NoLimit, No, No]);
    }
    assert_eq!(says(&room, &go(plug.id, Way::back(), 0.30)), NoLimit, "that is something else");
    let both = then(go(stand.id, Way::back(), 0.15), go(camera.id, Way::back(), 0.15));
    assert_eq!(says(&room, &both), No, "15 cm on the tripod and 15 cm with it");

    let off = |on| set(on, Word::Power, Setting::On(false));
    assert_eq!(says(&room, &off(plug.id)), Ask);
    let room = not_wanted(&room, &devices, &off(camera.id), 0);
    let verdict = room.judge(&devices, Who::Assistant, &off(plug.id));
    assert_eq!((verdict.says, verdict.because.as_str()), (No, "You said no to that today."), "the plug takes the camera along");
}

#[test]
fn a_copy_that_nobody_has_saved_knows_what_was_dropped_today() {
    let folder = tempfile::tempdir().unwrap();
    let (none, camera, lamp) = (Registry::default(), known_front(), thing(ThingKind::Light, "Lamp", [2.0, 0.0, 1.0]));
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera, &lamp]), T0).unwrap();
    let back = go(camera.id, Way::back(), 0.30);
    open.refuse(&none, Who::Assistant, &back, 0, Said::DontWant, T0).unwrap();
    // The person drags the lamp in an editor and has not let go yet.
    let dragged = Thing { at: Measure::typed([1.0, 0.0, 1.0], None, ""), ..lamp };
    let copy = put(open.room(), &dragged);
    let offered = copy.free(&none, Who::Assistant, camera.id, 1.0).into_iter().find(|f| f.way == Way::back()).unwrap().far;
    assert_eq!((judged(&copy, &back), offered), (No, 0.28));
    // An answer about the copy stays there until somebody saves it.
    let up = go(camera.id, Way::up(), 0.20);
    let copy = not_wanted(&copy, &none, &up, 0);
    assert_eq!([judged(&copy, &up), judged(open.room(), &up)], [No, NoLimit]);
    assert_eq!((open.room().thing(dragged.id).unwrap().at.value(), copy.thing(dragged.id).unwrap().at.value()), (Some([2.0, 0.0, 1.0]), Some([1.0, 0.0, 1.0])));
}

#[test]
fn no_to_one_value_leaves_the_others_free() {
    let folder = tempfile::tempdir().unwrap();
    let (devices, camera) = zoom_camera();
    let front = Thing { device: Some(camera), ..front() };
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    let zoom = |to: f64| set(front.id, Word::Zoom, Setting::Number(to));
    let says = |open: &OpenRoom, to: f64| open.room().judge(&devices, Who::Assistant, &zoom(to)).says;
    assert_eq!(says(&open, 3.0), NoLimit);

    open.refuse(&devices, Who::Assistant, &zoom(3.0), 0, Said::DontWant, T0).unwrap();
    assert_eq!((says(&open, 3.0), says(&open, 2.99), says(&open, 2.5), open.room().limits().len()), (No, No, NoLimit, 0));

    // The camera says that it is at 2 now. A no to 4 is also a no to 5, and 3 is another idea.
    let mut told = devices.clone();
    let now = Live { connection: Connection::Connected, now: [(Word::Zoom, Kept { value: Setting::Number(2.0), known: known(Source::Device) })].into(), ..Live::default() };
    told.look(look("invented", End::Complete, vec![Seen { live: now, ..seen(DeviceKind::Camera, KeyIs::Serial, "Z1", "Zoom camera") }])).unwrap();
    let mut again = reopen(folder.path()).unwrap();
    again.refuse(&told, Who::Assistant, &zoom(4.0), 0, Said::DontWant, T0).unwrap();
    assert_eq!([5.0, 4.0, 3.99, 3.0, 1.0].map(|to| again.room().judge(&told, Who::Assistant, &zoom(to)).says), [No, No, No, NoLimit, NoLimit]);

    // Not possible, but nobody said what is. Exactly that value is out, and Studio asks once for the number.
    let question = open.refuse(&devices, Who::Assistant, &zoom(4.0), 0, not_possible(None, "It gets blurry"), T0).unwrap();
    assert!(question.is_some());
    let open = reopen(folder.path()).unwrap();
    assert_eq!([4.0, 3.9, 3.0, 1.5].map(|to| says(&open, to)), [No, NoLimit, NoLimit, NoLimit]);
}

#[test]
fn almost_the_same_idea_is_the_same_idea() {
    // 12 inches once, and 30 cm the next time.
    let folder = tempfile::tempdir().unwrap();
    let (none, front) = (Registry::default(), front());
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    open.refuse(&none, Who::Assistant, &go(front.id, Way::back(), 0.3048), 0, Said::DontWant, T0).unwrap();
    let says = |far| open.room().judge(&none, Who::Assistant, &go(front.id, Way::back(), far)).says;
    assert_eq!([says(0.30), says(0.28)], [No, NoLimit]);

    // What a device makes of a value when it rounds to its own steps: whole mired, or 8 bits.
    let key = thing(ThingKind::Light, "Key light", [1.0, 0.0, 2.0]);
    let refused = |what, to| limit(&room_with(&[&key]), &rule(key.id, Rule::NotThis { step: set(key.id, what, Setting::Number(to)).steps[0].clone() }, "It flickers"));
    for kelvin in (2910..6990).step_by(37).map(f64::from) {
        let room = refused(Word::ColorTemperature, kelvin);
        let says = |to: f64| judged(&room, &set(key.id, Word::ColorTemperature, Setting::Number(to)));
        assert_eq!([says(kelvin), says(1e6 / (1e6 / kelvin).round()), says(kelvin - 100.0)], [No, No, Ask], "{kelvin} K");
    }
    for level in (1..=100).map(f64::from) {
        let room = refused(Word::Level, level);
        let says = |to: f64| judged(&room, &set(key.id, Word::Level, Setting::Number(to)));
        assert_eq!([says(level), says((level * 2.55).round() / 2.55), says(level - 1.0)], [No, No, Ask], "{level} %");
    }
}

#[test]
fn a_number_from_the_person_makes_one_limit_and_never_a_second() {
    for (error, ten, thirty) in [(Some(0.02), NoLimit, NoLimit), (None, Ask, Ask)] {
        let folder = tempfile::tempdir().unwrap();
        let (none, front) = (Registry::default(), front());
        let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
        let clear = Measure::typed(0.40, error, "40 cm");
        let said = not_possible(Some(Rule::Blocked { toward: Way::back(), clear, after: Default::default() }), "The wall is 40 cm behind it");
        let question = open.refuse(&none, Who::Assistant, &go(front.id, Way::back(), 0.30), 0, said, T0).unwrap();
        assert!(question.is_some(), "40 cm do not rule out 30 cm, so Studio asks once");
        let open = reopen(folder.path()).unwrap();
        assert_eq!(open.room().limits().len(), 1, "no stronger limit in silence");
        let says = |far| open.room().judge(&none, Who::Assistant, &go(front.id, Way::back(), far)).says;
        assert_eq!([says(0.10), says(0.30), says(0.60)], [ten, thirty, No]);
    }
}

#[test]
fn a_reason_that_leaves_room_drops_the_idea_for_today_as_well() {
    let folder = tempfile::tempdir().unwrap();
    let (devices, phone) = zoom_camera();
    let camera = Thing { device: Some(phone), ..front() };
    let mut open = OpenRoom::create(folder.path(), room_with(&[&camera]), T0).unwrap();
    let back = |far| go(camera.id, Way::back(), far);
    let zoom = |to| set(camera.id, Word::Zoom, Setting::Number(to));
    let clear = Measure::typed(0.40, Some(0.02), "40 cm");
    let wall = Rule::Blocked { toward: Way::back(), clear, after: Default::default() };
    let range = Rule::Range { what: Word::Zoom, least: None, most: Some(4.0) };
    for (idea, rule) in [(back(0.30), wall), (zoom(3.0), range)] {
        let question = open.refuse(&devices, Who::Assistant, &idea, 0, not_possible(Some(rule), "That is as far as it goes"), T0).unwrap();
        assert!(question.is_some_and(|q| q.contains("leaves room for this idea")));
    }
    // Nobody may offer the same idea again before the person has said why.
    let says = |open: &OpenRoom, ideas: [Idea; 4]| ideas.map(|idea| open.room().judge(&devices, Who::Assistant, &idea).says);
    assert_eq!(says(&open, [0.10, 0.30, 0.35, 0.60].map(back)), [NoLimit, No, No, No]);
    assert_eq!(says(&open, [2.0, 3.0, 3.5, 5.0].map(zoom)), [NoLimit, No, NoLimit, No]);
    // Only their own numbers are saved.
    let open = reopen(folder.path()).unwrap();
    assert_eq!(open.room().limits().len(), 2);
    assert_eq!(says(&open, [0.10, 0.30, 0.35, 0.60].map(back)), [NoLimit, NoLimit, NoLimit, No]);
    assert_eq!(says(&open, [2.0, 3.0, 3.5, 5.0].map(zoom)), [NoLimit, NoLimit, NoLimit, No]);
}

#[test]
fn the_steps_before_the_one_that_nobody_wanted_are_not_dropped() {
    let (none, camera) = (Registry::default(), known_front());
    let stand = Thing { turn: level(), ..thing(ThingKind::Object, "Tripod", [0.0, -1.2, 0.0]) };
    let camera = Thing { parent: Some(stand.id), at: Measure::tape([0.0, 0.0, 1.45], 0.01), ..camera };
    let room = room_with(&[&stand, &camera]);
    let alone = many(camera.id, Way::back(), 0.15, 2);
    let carried = then(go(stand.id, Way::back(), 0.15), go(camera.id, Way::back(), 0.15));
    let turned = then(turn(camera.id, yaw(20.0)), alone.clone());
    for (idea, step) in [(alone, 1), (carried, 1), (turned, 2)] {
        let after = not_wanted(&room, &none, &idea, step);
        assert_eq!(judged(&after, &idea), No);
        assert_eq!([0.10, 0.15, 0.25, 0.30, 0.45].map(|far| judged(&after, &go(camera.id, Way::back(), far))), [NoLimit, NoLimit, NoLimit, No, No], "{idea:?}");
    }
}

#[test]
fn just_no_asks_once_and_a_lock_locks() {
    let folder = tempfile::tempdir().unwrap();
    let (none, front) = (Registry::default(), front());
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    let back = go(front.id, Way::back(), 0.30);
    assert!(open.refuse(&none, Who::Assistant, &back, 0, Said::No, T0).unwrap().is_some());
    assert_eq!((open.room().limits().len(), open.room().judge(&none, Who::Assistant, &back).says), (0, No));

    assert!(matches!(open.refuse(&none, Who::Assistant, &back, 0, Said::Lock, T0), Err(Stop::Refused(_))), "only the person locks");
    open.refuse(&none, Who::Person, &back, 0, Said::Lock, T0).unwrap();
    let open = reopen(folder.path()).unwrap();
    assert!(open.room().thing(front.id).unwrap().locks.contains(&Hold::At));
    assert_eq!(open.room().judge(&none, Who::Assistant, &go(front.id, Way::left(), 0.05)).says, No);
    assert_eq!(open.room().judge(&none, Who::Assistant, &turn(front.id, yaw(20.0))).says, NoLimit, "only the place is locked");
}

#[test]
fn an_answer_about_a_step_that_is_not_there_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let (none, front) = (Registry::default(), front());
    let mut open = OpenRoom::create(folder.path(), room_with(&[&front]), T0).unwrap();
    let nothing = Idea { steps: vec![], words: String::new() };
    for (idea, step) in [(go(front.id, Way::back(), 0.30), 1), (go(front.id, Way::back(), 0.30), usize::MAX), (nothing, 0)] {
        for said in [Said::DontWant, Said::No, Said::Lock, not_possible(None, WALL)] {
            assert!(matches!(open.refuse(&none, Who::Person, &idea, step, said, T0), Err(Stop::Refused(_))));
        }
    }
    assert_eq!(open.room().judge(&none, Who::Assistant, &go(front.id, Way::back(), 0.30)).says, NoLimit);
}

#[test]
fn a_step_that_only_makes_sense_after_others_is_refused_alone() {
    let front = front();
    let room = room_with(&[&front]);
    let mut idea = go(front.id, Way::forward(), 0.50);
    idea.steps.extend(go(front.id, Way::back(), 0.30).steps);
    // Back from where? A wall right behind it would still allow this idea, so exactly this step is out, and Studio asks.
    let settled = room.refuse(&Registry::default(), &idea, 1, &not_possible(None, WALL)).unwrap();
    assert!(settled.ask.is_some());
    let after = settled.changes.into_iter().fold(room, |room, change| by(&room, Who::Assistant, change).unwrap());
    assert_eq!((after.limits().len(), judged(&after, &idea)), (1, No));
    assert_eq!(judged(&after, &go(front.id, Way::back(), 0.05)), NoLimit, "never more than they said");
}

#[test]
fn a_reason_about_another_thing_is_not_accepted() {
    let (front, side) = (front(), thing(ThingKind::Camera, "Side camera", [1.0, -1.0, 1.4]));
    let room = room_with(&[&front, &side]);
    let idea = go(front.id, Way::back(), 0.30);
    for wrong in [Rule::Range { what: Word::Zoom, least: None, most: Some(2.0) }, Rule::NotThis { step: go(side.id, Way::back(), 0.3).steps[0].clone() }] {
        assert!(room.refuse(&Registry::default(), &idea, 0, &not_possible(Some(wrong), "No")).is_err());
    }
    assert!(room.refuse(&Registry::default(), &idea, 5, &Said::DontWant).is_err(), "there is no step 5");
}

#[test]
fn a_short_cable_is_a_direction_with_the_length_that_is_left() {
    let front = front();
    let cable = blocked(front.id, Way::left(), Measure::tape(0.80, 0.05), "The cable is 3 m long");
    let room = limit(&room_with(&[&front]), &cable);
    let says = |way, far| judged(&room, &go(front.id, way, far));
    assert_eq!([says(Way::left(), 0.5), says(Way::left(), 1.2), says(Way::right(), 0.5), says(Way::back(), 0.05)], [NoLimit, No, NoLimit, NoLimit]);
}

// ---------------------------------------------------------------- small steps

#[test]
fn many_small_steps_do_not_pass_a_wall() {
    for clear in [None, Some(0.10)] {
        let front = front();
        let clear_measure = clear.map_or(no_distance(), |c| Measure::tape(c, 0.01));
        let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), clear_measure, "Wall"));
        let room_left = clear.unwrap_or(0.01);
        for (times, far) in [(1, 0.30), (2, 0.01), (30, 0.01), (60, 0.005), (300, 0.01), (3000, 0.0001)] {
            let says = judged(&room, &many(front.id, Way::back(), far, times));
            if times as f64 * far > room_left + 1e-9 {
                assert_ne!(says, NoLimit, "{times} x {far} with {clear:?} free");
            }
            if times as f64 * far > room_left + 0.05 {
                assert_eq!(says, No, "{times} x {far} with {clear:?} free");
            }
            assert_eq!(judged(&room, &many(front.id, Way::up(), far, times)), NoLimit);
            assert_eq!(judged(&room, &many(front.id, Way::left(), far, times)), NoLimit);
        }
        assert_eq!(judged(&room, &go(front.id, Way::back(), 0.01)), NoLimit, "1 cm counts as standing still, once");
    }
}

#[test]
fn small_steps_with_a_new_measurement_after_each_do_not_pass_a_wall() {
    let turns = [Measure::unknown("Not measured"), Measure::tape([0.0, 0.0, 0.0, 1.0], 1.0)];
    for (turn, (clear, most)) in turns.iter().flat_map(|t| [(None, 0.01), (Some(0.10), 0.10)].map(|c| (t, c))) {
        let front = Thing { turn: turn.clone(), ..front() };
        let clear_measure = clear.map_or(no_distance(), |c| Measure::tape(c, 0.01));
        let mut room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), clear_measure, "Wall"));
        let (mut gone, mut last) = (0.0, NoLimit);
        for _ in 0..30 {
            last = judged(&room, &go(front.id, Way::back(), 0.01));
            if last == NoLimit {
                gone += 0.01;
                room = edit(&room, Who::Person, front.id, |t| t.at = Measure::tape([0.0, -1.2 - gone, 1.45], 0.01)).unwrap();
            }
        }
        assert!(gone <= most + 1e-9, "{gone} m of {most} m");
        assert_ne!(last, NoLimit);
    }
}

#[test]
fn a_tripod_that_ends_at_160_never_reaches_175() {
    let front = front();
    let tripod = rule(front.id, Rule::Height { least: Some(0.60), most: Some(1.60) }, "The tripod goes from 60 to 160 cm");
    let room = limit(&room_with(&[&front]), &tripod);
    let up = |far, times| judged(&room, &many(front.id, Way::up(), far, times));
    assert_eq!([up(0.10, 1), up(0.15, 1), up(0.16, 1), up(0.30, 1)], [NoLimit, NoLimit, Ask, No]);
    assert_eq!([up(0.01, 15), up(0.01, 30), up(0.005, 60)], [NoLimit, No, No]);
    assert_eq!(judged(&room, &go(front.id, Way::down(), 1.0)), No);
    assert_eq!(judged(&room, &many(front.id, Way::left(), 0.01, 300)), NoLimit);

    let mut room = room;
    let mut height = 1.45;
    for _ in 0..40 {
        if judged(&room, &go(front.id, Way::up(), 0.01)) == NoLimit {
            height += 0.01;
            room = edit(&room, Who::Person, front.id, |t| t.at = Measure::tape([0.0, -1.2, height], 0.01)).unwrap();
        }
    }
    assert!(height <= 1.61 + 1e-9, "{height}");
}

#[test]
fn two_moves_add_up() {
    let front = front();
    let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), Measure::tape(0.30, 0.01), "Wall"));
    assert_eq!(judged(&room, &go(front.id, Way::back(), 0.20)), NoLimit);
    assert_eq!(judged(&room, &many(front.id, Way::back(), 0.20, 2)), No);
    let mut forth = go(front.id, Way::forward(), 0.20);
    forth.steps.extend(many(front.id, Way::back(), 0.20, 2).steps);
    assert_eq!(judged(&room, &forth), NoLimit, "forward first, then there is room for both");
}

// ---------------------------------------------------------------- how well it is known

#[test]
fn a_doubt_turns_a_yes_into_a_question_and_never_a_no() {
    let front = front();
    let room = room_with(&[&front]);
    let wall = limit(&room, &blocked(front.id, Way::back(), Measure::tape(0.40, 0.02), "Wall"));
    let back = |room: &Room, far| judged(room, &go(front.id, Way::back(), far));
    assert_eq!([back(&wall, 0.10), back(&wall, 0.60)], [NoLimit, No]);
    for who in [Who::Assistant, Who::Program, Who::Person] {
        let doubted = by(&wall, who, Change::Doubt { thing: front.id, why: "It may have been bumped".into() }).unwrap();
        assert_eq!([back(&doubted, 0.10), back(&doubted, 0.60)], [Ask, No], "{who:?}");
        assert!(by(&doubted, Who::Assistant, Change::Sure { thing: front.id }).is_err());
        let sure = person(&doubted, Change::Sure { thing: front.id });
        assert_eq!([back(&sure, 0.10), back(&sure, 0.60)], [NoLimit, No]);
    }
}

#[test]
fn a_limit_made_in_doubt_does_not_trust_the_old_place() {
    // Saved at 1.20 m, really bumped 10 cm forward. Then the person says how far the wall is from where it really is.
    let front = Thing { turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 2.0), ..front() };
    let room = by(&room_with(&[&front]), Who::Assistant, Change::Doubt { thing: front.id, why: "It may have been bumped".into() }).unwrap();
    let wall = blocked(front.id, Way::back(), Measure::tape(0.40, 0.01), "The wall is 40 cm behind it");
    let room = limit(&room, &wall);
    let back = |room: &Room, far| judged(room, &go(front.id, Way::back(), far));
    // The person looked, and it stands as saved after all.
    let sure = person(&room, Change::Sure { thing: front.id });
    assert_eq!([back(&sure, 0.30), back(&sure, 0.45)], [NoLimit, No]);
    // Or it is measured, 10 cm further forward. There are still only 40 cm, and not 50.
    let again = edit(&room, Who::Person, front.id, |t| {
        t.at = Measure::tape([0.0, -1.1, 1.45], 0.01);
        t.turn = Measure::tape(yaw(1.0), 2.0);
    })
    .unwrap();
    assert!(again.doubts(front.id).is_empty());
    assert_ne!(back(&again, 0.45), NoLimit);
    let confirmed = limit(&again, &again.limits()[0].clone());
    assert_eq!([back(&confirmed, 0.30), back(&confirmed, 0.45)], [NoLimit, No]);
}

#[test]
fn learning_where_it_stands_is_not_moving_it() {
    let mut front = front();
    front.at = Measure::unknown("Not measured");
    for (clear, yes_before) in [(no_distance(), false), (Measure::tape(0.40, 0.02), true)] {
        let wall = blocked(front.id, Way::back(), clear, "Wall");
        let room = limit(&room_with(&[&front]), &wall);
        let back = |room: &Room, far| judged(room, &go(front.id, Way::back(), far));
        assert_eq!(back(&room, 0.60), No);
        assert_eq!(back(&room, 0.10) == NoLimit, yes_before);
        // The turn, then the place, is measured for the first time.
        let room = edit(&room, Who::Person, front.id, |t| t.turn = Measure::tape(yaw(10.0), 2.0)).unwrap();
        assert_eq!(back(&room, 0.60), No);
        let room = edit(&room, Who::Person, front.id, |t| t.at = Measure::tape([0.0, -1.2, 1.45], 0.01)).unwrap();
        assert_eq!(back(&room, 0.60), No, "a no stays a no");
        assert_ne!(back(&room, 0.10), NoLimit, "it may have been moved before somebody measured it");
        // The person looks at the limit once and confirms it.
        assert_eq!(back(&limit(&room, &wall), 0.10) == NoLimit, yes_before);
    }
}

#[test]
fn an_estimate_never_carries_a_yes() {
    let front = front();
    let guess = |v: f64| Measure::guess(v, Some(0.001), Guess::PictureDepth);
    let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), guess(0.40), "Wall"));
    let back = |far| judged(&room, &go(front.id, Way::back(), far));
    assert_eq!([back(0.05), back(0.30), back(0.60)], [Ask, Ask, No]);

    let by_eye = Thing { at: Measure::guess([0.0, -1.2, 1.45], Some(0.001), Guess::ByEye), ..front.clone() };
    let tripod = rule(front.id, Rule::Height { least: None, most: Some(1.60) }, "Tripod");
    let room = limit(&room_with(&[&by_eye]), &tripod);
    assert_eq!([0.05, 0.60].map(|far| judged(&room, &go(front.id, Way::up(), far))), [Ask, No]);
}

#[test]
fn an_estimate_of_the_assistant_never_turns_a_no_into_a_yes() {
    let mut front = front();
    front.at = Measure::unknown("Not measured");
    for clear in [no_distance(), Measure::tape(0.20, 0.01)] {
        let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), clear, "Wall"));
        let back = go(front.id, Way::back(), 0.30);
        assert_eq!(judged(&room, &back), No);
        // First one place, then another far away from the wall.
        let guess = |y: f64| Measure::guess([0.0, y, 1.45], Some(0.001), Guess::PictureDepth);
        let room = edit(&room, Who::Assistant, front.id, |t| t.at = guess(-1.2)).unwrap();
        assert_eq!(judged(&room, &back), No);
        let room = edit(&room, Who::Assistant, front.id, |t| t.at = guess(3.0)).unwrap();
        assert_eq!(judged(&room, &back), No);
    }
}

#[test]
fn after_a_real_move_the_wall_is_as_much_closer() {
    let front = Thing { turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 2.0), ..front() };
    let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), Measure::tape(0.40, 0.01), "Wall"));
    let room = edit(&room, Who::Person, front.id, |t| t.at = Measure::tape([0.0, -1.5, 1.45], 0.01)).unwrap();
    let back = |room: &Room, far| judged(room, &go(front.id, Way::back(), far));
    assert_eq!([back(&room, 0.05), back(&room, 0.09), back(&room, 0.20)], [NoLimit, Ask, No]);
    // Confirmed as 40 cm from where it stands now.
    let again = limit(&room, &room.limits()[0].clone());
    assert_eq!(back(&again, 0.30), NoLimit);
    // Moved, and nobody measured where to.
    let lost = person(&room, Change::Moved { thing: front.id });
    assert_eq!([back(&lost, 0.05), back(&lost, 0.60)], [Ask, Ask]);
    // Switching a limit off and on does not make it count from here.
    let id = room.limits()[0].id;
    let toggled = person(&person(&room, Change::SwitchLimit { id, active: false }), Change::SwitchLimit { id, active: true });
    assert_eq!(back(&toggled, 0.20), No);
}

#[test]
fn a_camera_that_looks_down_can_be_raised_along_the_wall() {
    let half = (-40.0_f64).to_radians() / 2.0;
    let down = [half.sin(), 0.0, 0.0, half.cos()];
    let front = Thing { turn: Measure::tape(down, 2.0), ..front() };
    let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), no_distance(), "Wall"));
    assert_eq!(judged(&room, &go(front.id, Way::room([0.0, 0.0, 1.0], "up"), 0.2)), NoLimit);
    assert_eq!(judged(&room, &go(front.id, Way::room([0.0, -1.0, 0.0], "toward the wall"), 0.2)), No);
}

// ---------------------------------------------------------------- things on things

fn camera_on_stand() -> (Room, Thing, Thing) {
    let level = Measure::tape([0.0, 0.0, 0.0, 1.0], 1.0);
    let stand = Thing { turn: level.clone(), ..thing(ThingKind::Object, "Tripod", [0.0, 0.0, 0.0]) };
    let camera = Thing { parent: Some(stand.id), turn: level, ..thing(ThingKind::Camera, "Camera", [0.0, 0.0, 1.4]) };
    (room_with(&[&stand, &camera]), stand, camera)
}

#[test]
fn a_limit_also_counts_for_what_carries_the_thing() {
    let (room, stand, camera) = camera_on_stand();
    let fixed = |on, what| rule(on, Rule::Fixed { what }, "Bolted down");
    let wall = blocked(camera.id, Way::back(), no_distance(), "Wall");
    let table = [
        (fixed(camera.id, Hold::At), go(camera.id, Way::up(), 0.2), No),
        (fixed(camera.id, Hold::At), turn(camera.id, yaw(5.0)), NoLimit),
        (fixed(camera.id, Hold::Turn), turn(camera.id, yaw(5.0)), No),
        (fixed(camera.id, Hold::At), go(stand.id, Way::room([0.0, -1.0, 0.0], "back"), 0.2), No),
        (fixed(camera.id, Hold::Turn), turn(stand.id, yaw(5.0)), No),
        // The camera may move without its stand, so a limit on the stand can only ask.
        (fixed(stand.id, Hold::At), go(camera.id, Way::back(), 0.2), Ask),
        (wall.clone(), go(stand.id, Way::back(), 0.2), No),
        (wall.clone(), turn(stand.id, yaw(30.0)), Ask),
        (wall.clone(), turn(camera.id, yaw(30.0)), NoLimit),
        (wall.clone(), many(stand.id, Way::back(), 0.005, 60), No),
    ];
    for (limits, idea, wanted) in &table {
        assert_eq!(judged(&limit(&room, limits), idea), *wanted, "{limits:?} against {idea:?}");
    }
    // Turned by hand, nobody knows exactly where its back is.
    let mut turned = turn(camera.id, yaw(90.0));
    turned.steps.extend(go(camera.id, Way::back(), 0.2).steps);
    assert_eq!(judged(&limit(&room, &wall), &turned), Ask);
}

#[test]
fn locks_and_the_ai_switch_cover_what_a_thing_carries() {
    let (room, stand, camera) = camera_on_stand();
    let none = Registry::default();
    let ideas = [go(stand.id, Way::left(), 0.2), turn(stand.id, yaw(20.0)), go(camera.id, Way::left(), 0.2)];
    for idea in &ideas {
        assert_eq!(judged(&room, idea), NoLimit);
    }
    let locked = edit(&room, Who::Person, camera.id, |t| t.locks = [Hold::At].into()).unwrap();
    let hands_off = edit(&room, Who::Person, camera.id, |t| t.switches.ai = false).unwrap();
    for idea in &ideas {
        assert_eq!([judged(&locked, idea), judged(&hands_off, idea)], [No, No], "{idea:?}");
        assert_eq!(locked.judge(&none, Who::Person, idea).says, NoLimit, "a lock never stops the person");
        assert_eq!(hands_off.judge(&none, Who::Person, idea).says, NoLimit);
    }
    // A locked stand: the camera could still move on it.
    let locked = edit(&room, Who::Person, stand.id, |t| t.locks = [Hold::At].into()).unwrap();
    assert_eq!(judged(&locked, &go(camera.id, Way::left(), 0.2)), Ask);
}

#[test]
fn a_limit_on_a_light_array_holds_for_every_zone() {
    let array = thing(ThingKind::LightArray, "Key array", [1.0, -1.0, 2.0]);
    let zone = |n| Thing { parent: Some(array.id), part: format!("zone {n}"), ..thing(ThingKind::Light, &format!("Zone {n}"), [0.1 * n as f64, 0.0, 0.0]) };
    let (one, two) = (zone(1), zone(2));
    let room = room_with(&[&array, &one, &two]);
    let most = |on, n| rule(on, Rule::Range { what: Word::Level, least: None, most: Some(n) }, "It gets too hot");
    let level = |on, n| set(on, Word::Level, Setting::Number(n));
    let whole = limit(&room, &most(array.id, 80.0));
    assert_eq!([judged(&whole, &level(array.id, 90.0)), judged(&whole, &level(one.id, 90.0))], [No, No]);
    let single = limit(&room, &most(one.id, 50.0));
    assert_eq!(judged(&single, &level(array.id, 60.0)), No, "the whole array would also set zone 1");
    assert_ne!(judged(&single, &level(two.id, 60.0)), No);
    let locked = edit(&room, Who::Person, array.id, |t| t.locks = [Hold::Setting(Word::Level)].into()).unwrap();
    assert_eq!(judged(&locked, &level(two.id, 60.0)), No);
}

// ---------------------------------------------------------------- what the answer covers

#[test]
fn the_answer_covers_what_the_device_can_do() {
    let (mut devices, camera) = zoom_camera();
    let front = Thing { device: Some(camera), ..front() };
    let loose = thing(ThingKind::Camera, "Drawn camera", [1.0, 1.0, 1.0]);
    let room = room_with(&[&front, &loose]);
    devices.learn(Who::Program, camera, vec![ability(Word::Torch, "", Answer::No, None, Source::Device)], T0).unwrap();
    let says = |devices: &Registry, idea: &Idea| room.judge(devices, Who::Assistant, idea).says;
    let number = Setting::Number;
    assert_eq!(says(&devices, &set(front.id, Word::Zoom, number(2.0))), NoLimit);
    assert_eq!(says(&devices, &set(front.id, Word::Zoom, number(9.0))), No, "outside its range");
    assert_eq!(says(&devices, &set(front.id, Word::Zoom, Setting::On(true))), No, "not a zoom at all");
    assert_eq!(says(&devices, &set(front.id, Word::Torch, Setting::On(true))), No, "it has no light");
    assert_eq!(says(&devices, &set(front.id, Word::Focus, number(1.2))), Ask, "nobody knows whether it has a focus");
    assert_eq!(says(&devices, &set(front.id, Word::Battery, number(100.0))), No, "a battery is not a setting");
    assert_eq!(says(&devices, &set(loose.id, Word::Zoom, number(2.0))), Ask, "nobody knows which device this is");
    // Unplugged: what it could do an hour ago is no yes.
    devices.look(look("invented", End::Complete, vec![])).unwrap();
    assert_eq!(says(&devices, &set(front.id, Word::Zoom, number(2.0))), Ask);
    devices.forget(Who::Person, camera).unwrap();
    assert_eq!(says(&devices, &set(front.id, Word::Zoom, number(2.0))), Ask);
}

#[test]
fn another_word_or_unit_cannot_slip_past_a_limit() {
    let light = thing(ThingKind::Light, "Key light", [1.0, -1.0, 2.0]);
    let room = room_with(&[&light]);
    let idea = |what: &str, to: f64| {
        serde_json::from_value::<Idea>(serde_json::json!({"steps": [{"do": "set", "on": light.id, "what": what, "to": to}]}))
    };
    for wrong in ["brightness", "zoom_ratio", "Level", "level ", ""] {
        let error = idea(wrong, 100.0).unwrap_err().to_string();
        assert!(error.contains("no setting called"), "{error}");
        assert!(serde_json::from_value::<Rule>(serde_json::json!({"kind": "fixed", "what": wrong})).is_err());
        assert!(serde_json::from_value::<Rule>(serde_json::json!({"kind": "range", "what": wrong, "most": 80})).is_err());
    }
    let bright = limit(&room, &rule(light.id, Rule::Range { what: Word::Level, least: None, most: Some(80.0) }, "Too bright"));
    assert_eq!(judged(&bright, &idea("level", 100.0).unwrap()), No);
    // 143 mired are 6993 K. A number in mired is no color temperature, in an idea as well as in a limit.
    let warm = limit(&room, &rule(light.id, Rule::Range { what: Word::ColorTemperature, least: None, most: Some(5600.0) }, "Too blue"));
    assert_eq!(judged(&warm, &idea("color_temperature", 143.0).unwrap()), No);
    assert_eq!(judged(&warm, &idea("color_temperature", 6993.0).unwrap()), No);
    let mired = rule(light.id, Rule::Range { what: Word::ColorTemperature, least: None, most: Some(143.0) }, "Too blue");
    assert!(by(&room, Who::Person, Change::PutLimit { limit: mired }).is_err());
}

#[test]
fn an_idea_that_makes_no_sense_is_a_no() {
    let front = front();
    let room = room_with(&[&front]);
    let long = Way { frame: Frame::Own, dir: [0.0, -2.0, 0.0], words: "back".into() };
    let odd = Way { frame: Frame::Own, dir: [0.0, f64::NAN, 0.0], words: "back".into() };
    let ideas = [
        go(Id::new_v4(), Way::left(), 0.3),
        go(front.id, Way::left(), 0.0),
        go(front.id, Way::left(), -0.3),
        go(front.id, Way::left(), f64::NAN),
        go(front.id, Way::left(), f64::INFINITY),
        go(front.id, long, 0.1),
        go(front.id, odd, 0.1),
        turn(front.id, [0.0, 0.0, 0.0, 2.0]),
        turn(front.id, [0.0, 0.0, 0.0, f64::NAN]),
        Idea { steps: vec![], words: "Move it".into() },
    ];
    for idea in &ideas {
        assert_eq!(room.judge(&Registry::default(), Who::Person, idea).says, No, "{idea:?}");
        assert!(room.refuse(&Registry::default(), idea, 0, &Said::DontWant).is_err(), "{idea:?}");
    }
}

#[test]
fn the_answer_says_what_nobody_has_compared() {
    let front = front();
    let wall = thing(ThingKind::Wall, "Back wall", [0.0, -1.4, 0.0]);
    let bench = thing(ThingKind::Bench, "Bench", [0.0, 0.6, 0.0]);
    let room = room_with(&[&front, &wall, &bench]);
    // A measured wall 20 cm behind and no limit. The library does not compare walls yet, and says so.
    let verdict = room.judge(&Registry::default(), Who::Assistant, &go(front.id, Way::back(), 0.30));
    assert_eq!(verdict.says, NoLimit);
    assert!(verdict.unchecked.contains(&wall.id) && verdict.unchecked.contains(&bench.id));
    assert!(verdict.because.starts_with("No limit against it. Not checked: Back wall, Bench"), "{}", verdict.because);
    assert!(!verdict.enough_for_a_machine(), "no motor and no search acts on this");
    // A limit that names the wall has compared it.
    let named = Limit { in_the_way: Some(wall.id), ..blocked(front.id, Way::back(), Measure::tape(0.18, 0.01), "The wall is there") };
    let verdict = limit(&room, &named).judge(&Registry::default(), Who::Assistant, &go(front.id, Way::back(), 0.10));
    assert_eq!((verdict.says, verdict.unchecked), (NoLimit, vec![bench.id]));
}

#[test]
fn a_wall_that_is_a_door_is_one_answer() {
    let (front, light) = (front(), thing(ThingKind::Light, "Key light", [1.0, -1.2, 2.0]));
    let mic = thing(ThingKind::Microphone, "Microphone", [0.5, -1.2, 1.2]);
    let door = thing(ThingKind::Wall, "Back wall", [0.0, -1.5, 0.0]);
    let mut room = room_with(&[&front, &light, &mic, &door]);
    let behind = |t: &Thing| Limit { in_the_way: Some(door.id), ..blocked(t.id, Way::back(), no_distance(), "Wall") };
    for t in [&front, &light, &mic] {
        room = limit(&room, &behind(t));
    }
    room = limit(&room, &blocked(front.id, Way::left(), no_distance(), "The shelf"));
    let back = |room: &Room| [&front, &light, &mic].map(|t| judged(room, &go(t.id, Way::back(), 0.3)));
    assert_eq!((back(&room), room.in_the_way(door.id).len()), ([No; 3], 3));
    assert!(by(&room, Who::Assistant, Change::InTheWay { thing: door.id, active: false }).is_err());
    let open = person(&room, Change::InTheWay { thing: door.id, active: false });
    assert_eq!((back(&open), open.limits().len()), ([NoLimit; 3], 4), "off, and still in the list");
    assert_eq!(judged(&open, &go(front.id, Way::left(), 0.3)), No, "the shelf has nothing to do with the door");
    assert_eq!(back(&person(&open, Change::InTheWay { thing: door.id, active: true })), [No; 3]);
}

#[test]
fn a_limit_waits_for_a_thing_that_was_taken_out() {
    let (front, wall) = (front(), thing(ThingKind::Wall, "Back wall", [0.0, -1.5, 0.0]));
    let named = Limit { in_the_way: Some(wall.id), ..blocked(front.id, Way::back(), no_distance(), "Wall") };
    let room = limit(&room_with(&[&front, &wall]), &named);
    let without = person(&person(&room, Change::Remove { thing: wall.id }), Change::Remove { thing: front.id });
    assert_eq!(without.limits().len(), 1);
    assert_eq!(judged(&put(&without, &front), &go(front.id, Way::back(), 0.3)), No);
}

#[test]
fn a_thing_that_is_put_back_somewhere_else_has_the_space_that_is_there() {
    let front = Thing { turn: Measure::tape([0.0, 0.0, 0.0, 1.0], 2.0), ..front() };
    let room = limit(&room_with(&[&front]), &blocked(front.id, Way::back(), Measure::tape(0.40, 0.01), "The wall is 40 cm behind it"));
    let out = person(&room, Change::Remove { thing: front.id });
    let back = |thing: &Thing, far| judged(&put(&out, thing), &go(front.id, Way::back(), far));
    // The same place, one meter further from the wall, and a place that nobody knows.
    assert_eq!([back(&front, 0.30), back(&front, 0.60)], [NoLimit, No]);
    let further = Thing { at: Measure::tape([0.0, -0.2, 1.45], 0.01), ..front.clone() };
    assert_eq!([back(&further, 0.60), back(&further, 1.20), back(&further, 1.60)], [NoLimit, NoLimit, No]);
    let lost = Thing { at: Measure::unknown("Not measured again yet"), ..front.clone() };
    assert_eq!([back(&lost, 0.05), back(&lost, 0.60)], [Ask, Ask]);
}

#[test]
fn what_is_still_free_is_offered() {
    let front = front();
    let mut room = room_with(&[&front]);
    room = limit(&room, &blocked(front.id, Way::back(), Measure::tape(0.12, 0.01), "Wall"));
    room = limit(&room, &blocked(front.id, Way::left(), no_distance(), "Shelf"));
    room = limit(&room, &rule(front.id, Rule::Height { least: Some(0.6), most: Some(1.6) }, "Tripod"));
    let free = room.free(&Registry::default(), Who::Assistant, front.id, 0.3048);
    let far = |words: &str| free.iter().find(|f| f.way.words == words).unwrap().far;
    assert_eq!(free.len(), 6);
    assert_eq!([far("forward"), far("right"), far("down")], [0.3048; 3]);
    assert!((far("back") - 0.11).abs() < 0.011, "{}", far("back"));
    assert!((far("up") - 0.15).abs() < 0.011, "{}", far("up"));
    assert!(far("left") <= 0.01);
    for f in free.iter().filter(|f| f.far > 0.0) {
        assert_eq!(judged(&room, &go(front.id, f.way.clone(), f.far)), NoLimit, "every offer is one that the rules allow");
    }
}

#[test]
fn who_may_add_and_change_a_limit() {
    let front = front();
    let room = room_with(&[&front]);
    let wall = blocked(front.id, Way::back(), no_distance(), "There's a wall");
    let forged = Limit { by: Who::Person, ..wall.clone() };
    let added = by(&room, Who::Assistant, Change::PutLimit { limit: forged }).unwrap();
    assert_eq!(added.limits()[0].by, Who::Assistant, "it cannot sign with another name");
    let weaker = Limit { rule: Rule::Blocked { toward: Way::back(), clear: Measure::tape(5.0, 0.01), after: Default::default() }, ..wall.clone() };
    for who in [Who::Assistant, Who::Program] {
        for change in [
            Change::PutLimit { limit: weaker.clone() },
            Change::SwitchLimit { id: wall.id, active: false },
            Change::RemoveLimit { id: wall.id },
        ] {
            assert!(by(&added, who, change).is_err());
        }
    }
    assert!(by(&room, Who::Program, Change::PutLimit { limit: wall.clone() }).is_err());
    assert!(by(&room, Who::Assistant, Change::PutLimit { limit: Limit { because: " ".into(), ..wall.clone() } }).is_err(), "it has to quote the person");
    assert!(by(&room, Who::Assistant, Change::PutLimit { limit: Limit { on: Id::new_v4(), ..wall.clone() } }).is_err());
    let claimed = blocked(front.id, Way::back(), Measure::tape(0.40, 0.01), "The wall is 40 cm behind it");
    assert!(by(&room, Who::Assistant, Change::PutLimit { limit: claimed }).is_err(), "it can quote a number and never measure one");
    assert!(person(&added, Change::RemoveLimit { id: wall.id }).limits().is_empty());
}
