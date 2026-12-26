//! Invented rooms and devices. Nothing here is a real camera, light or microphone.
#![allow(dead_code)]
use studio_room::*;

/// Open the room of this folder. The app knows its id, because the folder has that name. Here the first file tells it.
pub fn reopen(folder: &std::path::Path) -> Result<OpenRoom, Stop> {
    let mut all: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    all.sort();
    let id = |path: &std::path::PathBuf| serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).ok()?).ok()?["body"]["id"].as_str()?.parse().ok();
    OpenRoom::open(folder, all.iter().find_map(id).unwrap_or_else(Id::nil))
}

pub const T0: Ms = 1_798_087_200_000;

pub fn yaw(degrees: f64) -> Quat {
    let half = degrees.to_radians() / 2.0;
    [0.0, 0.0, half.sin(), half.cos()]
}

pub fn thing(kind: ThingKind, name: &str, at: V3) -> Thing {
    Thing { at: Measure::tape(at, 0.01), ..Thing::new(kind, name) }
}

/// A camera that faces the bench, with a measured place and an unknown turn.
pub fn front() -> Thing {
    thing(ThingKind::Camera, "Front camera", [0.0, -1.2, 1.45])
}

/// Turned as it faces without a turn, measured to half a degree.
pub fn level() -> Measure<Quat> {
    Measure::tape(yaw(0.0), 0.5)
}

/// The same camera, and somebody has measured where it looks.
pub fn known_front() -> Thing {
    Thing { turn: level(), ..front() }
}

pub fn by(room: &Room, who: Who, change: Change) -> Result<Room, String> {
    room.change(who, room.count(), change, T0 + room.count())
}

pub fn person(room: &Room, change: Change) -> Room {
    by(room, Who::Person, change).unwrap()
}

pub fn put(room: &Room, thing: &Thing) -> Room {
    person(room, Change::Put { thing: Box::new(thing.clone()) })
}

/// Take a thing out of the room, change it, and put it back as this caller.
pub fn edit(room: &Room, who: Who, id: Id, change: impl Fn(&mut Thing)) -> Result<Room, String> {
    let mut thing = room.thing(id).unwrap().clone();
    change(&mut thing);
    by(room, who, Change::Put { thing: Box::new(thing) })
}

pub fn room_with(things: &[&Thing]) -> Room {
    things.iter().fold(Room::new("Workshop"), |room, t| put(&room, t))
}

pub fn blocked(on: Id, toward: Way, clear: Measure<f64>, because: &str) -> Limit {
    rule(on, Rule::Blocked { toward, clear, after: Default::default() }, because)
}

pub fn rule(on: Id, rule: Rule, because: &str) -> Limit {
    Limit::new(on, rule, because)
}

pub fn limit(room: &Room, limit: &Limit) -> Room {
    person(room, Change::PutLimit { limit: limit.clone() })
}

pub fn no_distance() -> Measure<f64> {
    Measure::unknown("Nobody said how far it is")
}

pub fn go(on: Id, toward: Way, far: f64) -> Idea {
    many(on, toward, far, 1)
}

pub fn many(on: Id, toward: Way, far: f64, times: usize) -> Idea {
    Idea { steps: vec![Step::Move { on, toward, far }; times], words: String::new() }
}

pub fn set(on: Id, what: Word, to: Setting) -> Idea {
    Idea { steps: vec![Step::Set { on, what, to }], words: String::new() }
}

pub fn turn(on: Id, to: Quat) -> Idea {
    Idea { steps: vec![Step::Turn { on, to }], words: String::new() }
}

/// First one idea, and then the other.
pub fn then(first: Idea, second: Idea) -> Idea {
    Idea { steps: [first.steps, second.steps].concat(), words: String::new() }
}

pub fn not_possible(rule: Option<Rule>, because: &str) -> Said {
    Said::NotPossible { rule, because: because.into(), in_the_way: None }
}

/// The room after the person has answered one step of an idea.
pub fn refused(room: &Room, idea: &Idea, step: usize, said: &Said) -> (Room, Option<String>) {
    let settled = room.refuse(&Registry::default(), idea, step, said).unwrap();
    (settled.changes.into_iter().fold(room.clone(), |room, change| person(&room, change)), settled.ask)
}

/// The room after the person did not want one step of an idea.
pub fn not_wanted(room: &Room, devices: &Registry, idea: &Idea, step: usize) -> Room {
    let settled = room.refuse(devices, idea, step, &Said::DontWant).unwrap();
    assert_eq!(settled.ask, None);
    settled.changes.into_iter().fold(room.clone(), |room, change| by(&room, Who::Assistant, change).unwrap())
}

/// What the assistant is told, in a room without devices.
pub fn judged(room: &Room, idea: &Idea) -> Ruling {
    room.judge(&Registry::default(), Who::Assistant, idea).says
}

pub fn known(by: Source) -> Known {
    Known { by, name: "Test".into(), when: T0, report: String::new() }
}

pub fn ability(what: Word, part: &str, answer: Answer, value: Option<Shape>, by: Source) -> Ability {
    Ability { what: What::Word(what), part: part.into(), answer, value, set: None, known: known(by) }
}

/// A row that Studio could set, from a provider that reads the device back.
pub fn settable(what: Word, value: Shape) -> Ability {
    Ability { set: Some(Reply::Device), ..ability(what, "", Answer::Yes, Some(value), Source::Device) }
}

pub fn seen(kind: DeviceKind, key_is: KeyIs, key: &str, name: &str) -> Seen {
    Seen {
        key: Some(key.into()),
        key_is,
        place: String::new(),
        kind,
        says: Says { name: name.into(), ..Says::default() },
        live: Live { connection: Connection::Connected, health: Health::Good, ..Live::default() },
    }
}

pub fn look(provider: &str, end: End, seen: Vec<Seen>) -> Look {
    Look { provider: provider.into(), when: T0, end, seen }
}

/// One connected camera whose zoom Studio could set from 1 to 5. No such provider exists yet.
pub fn zoom_camera() -> (Registry, Id) {
    let mut devices = Registry::default();
    devices.look(look("invented", End::Complete, vec![seen(DeviceKind::Camera, KeyIs::Serial, "Z1", "Zoom camera")])).unwrap();
    let id = devices.find("invented", "Z1").unwrap();
    devices.learn(Who::Program, id, vec![settable(Word::Zoom, Shape::Range { min: 1.0, max: 5.0, step: None })], T0).unwrap();
    (devices, id)
}
