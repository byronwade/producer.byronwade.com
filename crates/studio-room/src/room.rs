//! The room: where everything stands, how well that is known, what may change and who may change it.
use crate::{
    fits, geometry as g, is_text, person_only, plain, tell::length, Dropped, Gone, Hold, Id, Kept, Limit, Ms, Registry, Rule, Setting, Source, Step,
    Stood, Was, Who, Word,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type V3 = g::V3;
pub type Quat = g::Quat;

/// Nothing in a studio is further away than this, in meters.
const FAR: f64 = 10_000.0;

/// A value with how it is known. The likely error is a bound: the real value is almost always within it. For a
/// place it is the distance from the true point, for a turn degrees, for a size the largest of the three.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case", deny_unknown_fields)]
pub enum Measure<T> {
    Measured {
        value: T,
        error: f64,
        with: Tool,
        by: Who,
        when: Ms,
    },
    Typed {
        value: T,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<f64>,
        /// The person's own words, such as "4 ft 9 in".
        #[serde(default, skip_serializing_if = "String::is_empty")]
        as_typed: String,
        by: Who,
        when: Ms,
    },
    Estimated {
        value: T,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<f64>,
        with: Guess,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from: Vec<Id>,
        by: Who,
        when: Ms,
    },
    Unknown {
        why: String,
    },
}

/// What can measure. The depth in a picture is not on this list, so it can never pass for a tape.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Tape,
    Laser,
    Marker,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Guess {
    PictureDepth,
    PictureSize,
    WorkedOut,
    ByEye,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThingKind {
    Camera,
    Light,
    LightArray,
    Microphone,
    Subject,
    Bench,
    Object,
    Wall,
    Obstacle,
    Sensor,
    Motor,
}

/// One real thing in the room.
///
/// `at` is the middle of the front of the lens for a camera, the middle of the lit face for a light, the tip of a
/// microphone, the middle of the lower edge of a wall that faces into the room, and the middle of the base for
/// everything else. `size` is width, depth and height in the thing's own directions.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thing {
    pub id: Id,
    pub kind: ThingKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// Our own id of the device. It may be gone: the thing then keeps its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Id>,
    /// Which part of the device: a lens, the microphone, a zone.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    /// What it stands or hangs on. `at` and `turn` then count from there, and it moves along.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Id>,
    pub at: Measure<V3>,
    pub turn: Measure<Quat>,
    pub size: Measure<V3>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<Relation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen_by: Vec<SeenBy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calibration: Vec<Calibration>,
    /// What it was set to when the setup was saved. What it is now comes live from the device.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state: BTreeMap<Word, Kept>,
    pub switches: Switches,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub locks: BTreeSet<Hold>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doubts: Vec<Doubt>,
    /// The room's count when it was last put somewhere or turned, or 0. Learning where it stands is not moving it.
    #[serde(default)]
    pub moved: u64,
    #[serde(default)]
    pub turned: u64,
}

/// "It may have been bumped." A doubt can turn a yes into a question and never a no.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Doubt {
    pub why: String,
    pub by: Who,
    pub when: Ms,
    /// Raised by undo, so redo can clear it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
    /// The place or the turn, if it has been measured or typed again since. Once both have, the doubt is over. This
    /// does not go by the date, because a clock can be wrong.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub again: BTreeSet<Hold>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    pub kind: RelationKind,
    /// Another thing in this room. A cable between two devices is [`crate::Through`].
    pub to: Id,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    AimsAt,
    Lights,
    PoweredBy,
    BelongsTo,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenBy {
    pub camera: Id,
    pub by: Who,
    pub when: Ms,
}

/// A result that holds for one part of one device, and only while its settings are these.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    /// "lens"
    pub of: String,
    pub device: Id,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub true_for: BTreeMap<Word, Setting>,
    pub values: BTreeMap<String, Measure<f64>>,
    pub when: Ms,
}

/// Five switches that never touch each other.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Switches {
    /// The editor draws it.
    pub shown: bool,
    /// The next take proposes it. None: it cannot record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<bool>,
    /// The assistant may change it or suggest a change to it.
    pub ai: bool,
    /// Studio uses the device.
    pub enabled: bool,
    /// What the person wants. None: it has no power switch at all, such as a wall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<Power>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    Leave,
    On,
    Off,
}

/// What a change of switches asks of the app. A change that is not here asks for nothing.
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Wish {
    /// The next take proposes it, or no longer does. A take that is running stays as it is.
    NextTake(bool),
    Use,
    StopUsing,
    /// A take is using it. Ask the person before it stops, and do nothing else until they have answered.
    AskBeforeStopping,
    /// Send this to the device.
    Power(bool),
    /// Studio cannot switch it. Ask the person to do it by hand.
    PowerByHand(bool),
}

/// A length taped between two points.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Distance {
    pub id: Id,
    pub from: Spot,
    pub to: Spot,
    /// Along the floor instead of straight through the air.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub along_floor: bool,
    pub length: Measure<f64>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub thing: Id,
    pub point: Point,
}

/// The point that `at` means, or the middle of one side of `size`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Point {
    At,
    Front,
    Back,
    Left,
    Right,
    Top,
    Bottom,
}

/// A taped distance beside the same distance worked out from the saved places.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Compared {
    pub distance: Id,
    pub tape: Option<f64>,
    pub places: Option<f64>,
    /// Both errors together, if both are known.
    pub error: Option<f64>,
    pub says: Agreement,
    /// The things whose place is in doubt because of it.
    pub doubted: Vec<Id>,
    pub words: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Agreement {
    Agrees,
    Differs,
    CannotTell,
}

/// A place or turn in the room, through everything the thing stands on, with all errors added up.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fix<T> {
    pub value: T,
    /// None: at least one part of it has no known error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<f64>,
    /// At least one part of it is only an estimate.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub guess: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Room {
    id: Id,
    name: String,
    /// Goes up with every change, also with undo.
    count: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) things: Vec<Thing>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    distances: Vec<Distance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) limits: Vec<Limit>,
    #[serde(skip)]
    pub(crate) dropped: Dropped,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)] // one for each click, so its size does not matter
pub enum Change {
    Name { name: String },
    /// Adds a thing or replaces it. Old and new are compared field by field, and every difference needs its own right.
    Put { thing: Box<Thing> },
    /// Refused while something stands on it. Its limits stay and wait.
    Remove { thing: Id },
    /// It stands somewhere else now, and nobody has measured where.
    Moved { thing: Id },
    Doubt { thing: Id, why: String },
    /// The person looked: it stands as saved.
    Sure { thing: Id },
    PutDistance { distance: Distance },
    RemoveDistance { id: Id },
    /// Adds a limit, or confirms and replaces one. It then counts from where the thing stands now.
    PutLimit { limit: Limit },
    SwitchLimit { id: Id, active: bool },
    /// "That is a door." Switches every limit that names this thing.
    InTheWay { thing: Id, active: bool },
    RemoveLimit { id: Id },
    /// The person does not want this step today. `now` is the value that its setting has, if the device says it. Never
    /// saved: it ends when Studio closes.
    NotToday { step: Step, now: Option<f64> },
    /// One after another, and all of them or none. Together they are one save and one step of undo.
    Several { changes: Vec<Change> },
}

impl<T: Copy> Measure<T> {
    /// Measured with a tape. Who and when are filled in by [`Room::change`].
    pub fn tape(value: T, error: f64) -> Self {
        Measure::Measured { value, error, with: Tool::Tape, by: Who::Person, when: 0 }
    }

    pub fn typed(value: T, error: Option<f64>, as_typed: &str) -> Self {
        Measure::Typed { value, error, as_typed: as_typed.into(), by: Who::Person, when: 0 }
    }

    pub fn guess(value: T, error: Option<f64>, with: Guess) -> Self {
        Measure::Estimated { value, error, with, from: vec![], by: Who::Person, when: 0 }
    }

    pub fn unknown(why: &str) -> Self {
        Measure::Unknown { why: why.into() }
    }

    pub fn value(&self) -> Option<T> {
        match self {
            Measure::Measured { value, .. } | Measure::Typed { value, .. } | Measure::Estimated { value, .. } => Some(*value),
            Measure::Unknown { .. } => None,
        }
    }

    /// Measured or typed.
    pub fn is_known(&self) -> bool {
        self.weakness() < 2
    }

    pub(crate) fn fix(&self) -> Option<Fix<T>> {
        let error = match self {
            Measure::Measured { error, .. } => Some(*error),
            Measure::Typed { error, .. } | Measure::Estimated { error, .. } => *error,
            Measure::Unknown { .. } => None,
        };
        self.value().map(|value| Fix { value, error, guess: self.weakness() == 2 })
    }

    /// Measured counts more than typed, and typed more than estimated.
    fn weakness(&self) -> u8 {
        match self {
            Measure::Measured { .. } => 0,
            Measure::Typed { .. } => 1,
            Measure::Estimated { .. } => 2,
            Measure::Unknown { .. } => 3,
        }
    }

    fn sign(&mut self, who: Who, now: Ms) {
        match self {
            Measure::Measured { by, when, .. } | Measure::Typed { by, when, .. } | Measure::Estimated { by, when, .. } => (*by, *when) = (who, now),
            Measure::Unknown { .. } => {}
        }
    }

    fn signed(&self) -> Option<(Who, Ms)> {
        match self {
            Measure::Measured { by, when, .. } | Measure::Typed { by, when, .. } | Measure::Estimated { by, when, .. } => Some((*by, *when)),
            Measure::Unknown { .. } => None,
        }
    }

    /// Never exact, and never without a sign of how far off it can be.
    pub(crate) fn check(&self, good: impl Fn(&T) -> bool, most: f64) -> Result<(), String> {
        let error = self.fix().and_then(|f| f.error);
        if self.value().is_some_and(|v| !good(&v)) {
            return plain("That is not a place, a turn or a size that a studio can have.");
        }
        if error.is_some_and(|e| !(e > 0.0 && e <= most)) {
            return plain("Nothing is measured without an error. How far off can it be?");
        }
        match self {
            Measure::Measured { with: Tool::Tape, by, .. } if *by != Who::Person => plain("Only you can hold a tape. A program says what it measured with."),
            Measure::Unknown { why } if !is_text(why) => plain("Say why nobody knows it."),
            Measure::Typed { as_typed, .. } if !fits(as_typed) => plain("What you typed is too long."),
            _ => Ok(()),
        }
    }
}

impl<T: Copy + PartialEq> Measure<T> {
    /// The same number, known in the same way. Who said it and when does not matter here.
    fn same(&self, other: &Self) -> bool {
        let mut other = other.clone();
        if let Some((who, when)) = self.signed() {
            other.sign(who, when);
        }
        *self == other
    }

    /// Take over what this caller says, if they may.
    fn take(&mut self, mut new: Self, who: Who, when: Ms, locked: bool, name: &str) -> Result<bool, String> {
        if self.same(&new) {
            return Ok(false);
        }
        if who != Who::Person {
            if locked {
                return plain(format!("{name} is locked. Only you can change this."));
            }
            let own_guess = |m: &Self| matches!(m, Measure::Unknown { .. }) || matches!(m, Measure::Estimated { by: Who::Assistant, .. });
            // How far off a number of the person can be, if they said so.
            let yours = self.fix().filter(|_| self.is_known() && self.signed().is_some_and(|(by, _)| by == Who::Person)).and_then(|f| f.error);
            match (&new, who) {
                (Measure::Estimated { .. }, Who::Assistant) if own_guess(self) => {}
                (Measure::Estimated { .. }, Who::Program) if !self.is_known() => {}
                (Measure::Measured { error, .. }, Who::Program) if yours.is_some_and(|e| *error > e) => {
                    return plain(format!("What you said about {name} is known more exactly. If it was moved, that has to be said first."));
                }
                (Measure::Measured { .. }, Who::Program) => {}
                _ => return plain(format!("Only you can change this on {name}. A guess never takes the place of what is known.")),
            }
        }
        new.sign(who, when);
        *self = new;
        Ok(true)
    }

    /// From one known value to another one. Finding out where something stands is not that.
    fn has_moved(&self, new: &Self) -> bool {
        self.is_known() && (!new.is_known() || self.value() != new.value())
    }
}

/// The new rows, each signed, and those that were there before with the sign they had.
fn sign_rows<T: Clone + PartialEq>(old: &[T], new: Vec<T>, sign: impl Fn(&mut T, &T)) -> Vec<T> {
    new.into_iter()
        .map(|row| {
            let before = old.iter().find(|o| {
                let mut same = row.clone();
                sign(&mut same, o);
                same == **o
            });
            before.cloned().unwrap_or(row)
        })
        .collect()
}

impl<T> Fix<T> {
    /// Good enough for a yes. An estimate or a number without its error can speak for a no and never for a yes.
    pub fn sure(&self) -> bool {
        self.error.is_some() && !self.guess
    }
}

impl ThingKind {
    pub(crate) fn is_equipment(self) -> bool {
        use ThingKind::*;
        matches!(self, Camera | Light | LightArray | Microphone | Sensor | Motor)
    }

    fn records(self) -> bool {
        matches!(self, ThingKind::Camera | ThingKind::Microphone)
    }

    pub(crate) fn plain(self) -> &'static str {
        match self {
            ThingKind::Camera => "camera",
            ThingKind::Light => "light",
            ThingKind::LightArray => "light with zones",
            ThingKind::Microphone => "microphone",
            ThingKind::Subject => "person or subject",
            ThingKind::Bench => "bench",
            ThingKind::Object => "object",
            ThingKind::Wall => "wall",
            ThingKind::Obstacle => "obstacle",
            ThingKind::Sensor => "sensor",
            ThingKind::Motor => "motor",
        }
    }

    pub(crate) fn is_light(self) -> bool {
        matches!(self, ThingKind::Light | ThingKind::LightArray)
    }

    /// Where `at` is on the thing, in halves of its size: on the front, on the lower front edge, or under it.
    fn middle(self) -> V3 {
        match self {
            ThingKind::Camera | ThingKind::Light | ThingKind::LightArray | ThingKind::Microphone => [0.0, -0.5, 0.0],
            ThingKind::Wall => [0.0, -0.5, 0.5],
            _ => [0.0, 0.0, 0.5],
        }
    }
}

impl Point {
    /// From `at` to this point, in parts of the size.
    fn of(self, kind: ThingKind) -> V3 {
        let side = match self {
            Point::At => return [0.0; 3],
            Point::Front => [0.0, 0.5, 0.0],
            Point::Back => [0.0, -0.5, 0.0],
            Point::Left => [-0.5, 0.0, 0.0],
            Point::Right => [0.5, 0.0, 0.0],
            Point::Top => [0.0, 0.0, 0.5],
            Point::Bottom => [0.0, 0.0, -0.5],
        };
        g::add(kind.middle(), side)
    }

    fn plain(self) -> &'static str {
        match self {
            Point::At => "",
            Point::Front => "the front of ",
            Point::Back => "the back of ",
            Point::Left => "the left side of ",
            Point::Right => "the right side of ",
            Point::Top => "the top of ",
            Point::Bottom => "the bottom of ",
        }
    }
}

impl Thing {
    pub fn new(kind: ThingKind, name: &str) -> Thing {
        Thing {
            id: Id::new_v4(),
            kind,
            name: name.into(),
            role: String::new(),
            device: None,
            part: String::new(),
            parent: None,
            at: Measure::unknown("Not measured yet"),
            turn: Measure::unknown("Not measured yet"),
            size: Measure::unknown("Not measured yet"),
            relations: vec![],
            seen_by: vec![],
            calibration: vec![],
            state: BTreeMap::new(),
            switches: Switches {
                shown: true,
                records: kind.records().then_some(true),
                ai: true,
                enabled: true,
                power: kind.is_equipment().then_some(Power::Leave),
            },
            locks: BTreeSet::new(),
            doubts: vec![],
            moved: 0,
            turned: 0,
        }
    }

    /// What changing these switches asks of the app, with what its device can do now and whether a take is using it
    /// ([`Room::in_use`]). After the person has said yes to stopping, call it again without the take.
    pub fn wishes(&self, next: &Switches, device: Option<&crate::Row>, recording: bool) -> Vec<Wish> {
        let old = &self.switches;
        let mut wishes = vec![];
        if let Some(records) = next.records.filter(|_| old.records != next.records) {
            wishes.push(Wish::NextTake(records));
        }
        let cut = next.power == Some(Power::Off) && old.power != next.power;
        if recording && (old.enabled && !next.enabled || cut) {
            wishes.push(Wish::AskBeforeStopping);
            return wishes;
        }
        if old.enabled != next.enabled {
            wishes.push(if next.enabled { Wish::Use } else { Wish::StopUsing });
        }
        if let Some(on) = next.power.filter(|p| old.power != next.power && *p != Power::Leave).map(|p| p == Power::On) {
            let can = device.is_some_and(|d| d.controls().iter().any(|c| c.ability.word() == Some(Word::Power) && (c.ability.part.is_empty() || c.ability.part == self.part)));
            wishes.push(if can { Wish::Power(on) } else { Wish::PowerByHand(on) });
        }
        wishes
    }

    /// Only what undo takes back.
    fn layout(&self) -> Thing {
        let none = Thing::new(self.kind, "");
        Thing { switches: none.switches, locks: none.locks, state: none.state, doubts: vec![], moved: 0, turned: 0, ..self.clone() }
    }

    /// These have just been measured or typed. A doubt ends when that has happened to the place, and to the turn if it
    /// is known at all, since somebody raised it.
    fn settle(&mut self, again: &[Hold]) {
        let points = self.turn.value().is_some();
        let known = self.at.is_known() && (self.turn.is_known() || !points);
        self.doubts.retain_mut(|d| {
            d.again.extend(again.iter().copied());
            !(known && d.again.contains(&Hold::At) && (d.again.contains(&Hold::Turn) || !points))
        });
    }

    fn check(&self) -> Result<(), String> {
        if !is_text(&self.name) {
            return plain("Every thing needs a name.");
        }
        let name = &self.name;
        if !fits(&self.role) || !fits(&self.part) {
            return plain(format!("The role or the part of {name} is too long."));
        }
        let place = |v: &V3| v.iter().all(|x| x.abs() <= FAR);
        self.at.check(place, FAR)?;
        self.turn.check(|q| is_unit(q), 180.0)?;
        self.size.check(|v| place(v) && v.iter().all(|x| *x >= 0.0), FAR)?;
        if self.device.is_some() && self.kind.is_light() {
            return plain("A light is not saved in the list of devices yet, so the room cannot name one.");
        }
        if self.switches.records.is_some() && !self.kind.records() || self.switches.power.is_some() && !self.kind.is_equipment() {
            return plain(format!("{name} cannot do that."));
        }
        for lock in &self.locks {
            lock.check()?;
        }
        for (word, kept) in &self.state {
            word.accepts(&kept.value)?;
            if !word.can_be_set() {
                return plain(format!("The {} is not a setting.", word.plain()));
            }
        }
        for c in &self.calibration {
            if !is_text(&c.of) || !fits(&c.part) || !c.values.keys().all(|k| is_text(k)) {
                return plain(format!("A calibration of {name} does not say what it is."));
            }
            c.true_for.iter().try_for_each(|(word, value)| word.accepts(value))?;
            c.values.values().try_for_each(|m| m.check(|v| v.is_finite(), f64::MAX))?;
        }
        if !self.doubts.iter().all(|d| is_text(&d.why)) {
            return plain("A doubt needs a reason.");
        }
        Ok(())
    }
}

pub(crate) fn is_unit(numbers: &[f64]) -> bool {
    (numbers.iter().map(|x| x * x).sum::<f64>().sqrt() - 1.0).abs() < 1e-6
}

impl Room {
    pub fn new(name: &str) -> Room {
        Room { id: Id::new_v4(), name: name.into(), count: 0, things: vec![], distances: vec![], limits: vec![], dropped: Dropped::default() }
    }

    pub fn id(&self) -> Id {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn things(&self) -> &[Thing] {
        &self.things
    }

    pub fn thing(&self, id: Id) -> Option<&Thing> {
        self.things.iter().find(|t| t.id == id)
    }

    pub fn distances(&self) -> &[Distance] {
        &self.distances
    }

    pub fn limits(&self) -> &[Limit] {
        &self.limits
    }

    /// The limits that name this thing as what is in the way.
    pub fn in_the_way(&self, thing: Id) -> Vec<&Limit> {
        self.limits.iter().filter(|l| l.in_the_way == Some(thing)).collect()
    }

    /// The room after a change, or why not. `seen` is the count that the caller was looking at. Who, when and the
    /// counts are filled in here, whatever the caller sent.
    pub fn change(&self, who: Who, seen: u64, change: Change, when: Ms) -> Result<Room, String> {
        if seen != self.count {
            return plain("The room has changed in the meantime. Look at it again.");
        }
        let mut next = self.clone();
        let count = self.count + 1;
        match change {
            Change::Several { changes } => return changes.into_iter().try_fold(next, |room, change| room.change(who, room.count, change, when)),
            Change::NotToday { step, now } => next.drop_step(step, now)?,
            Change::Name { name } => {
                person_only(who, "rename the room")?;
                next.name = name.trim().into();
            }
            Change::Put { thing } => {
                let id = thing.id;
                next.put(who, *thing, count, when)?;
                next.keep_doubts(self, id, who, when);
            }
            Change::Remove { thing } => {
                person_only(who, "take something out of the room")?;
                let name = &self.known(thing)?.name;
                if let Some(on) = self.things.iter().find(|t| t.parent == Some(thing)) {
                    return plain(format!("{} still stands on {name}.", on.name));
                }
                let gone = Gone { name: name.clone(), device: self.known(thing)?.device };
                next.limits.iter_mut().filter(|l| l.on == thing).for_each(|l| l.gone = Some(gone.clone()));
                next.things.retain(|t| t.id != thing);
                next.distances.retain(|d| d.from.thing != thing && d.to.thing != thing);
                for t in &mut next.things {
                    t.relations.retain(|r| r.to != thing);
                    t.seen_by.retain(|s| s.camera != thing);
                }
            }
            Change::Moved { thing } => {
                let t = next.known_mut(thing)?;
                if who == Who::Assistant || who == Who::Program && (t.locks.contains(&Hold::At) || t.locks.contains(&Hold::Turn)) {
                    return plain(format!("Only you can say that {} was moved.", t.name));
                }
                t.at = Measure::unknown("Moved, and not measured again yet");
                t.turn = Measure::unknown("Moved, and not measured again yet");
                (t.moved, t.turned) = (count, count);
                t.doubts.clear();
            }
            Change::Doubt { thing, why } => {
                let t = next.known_mut(thing)?;
                let why = why.trim().to_string();
                match t.doubts.iter_mut().find(|d| d.why == why) {
                    Some(old) => old.again.clear(),
                    None => t.doubts.push(Doubt { why, by: who, when, undone: false, again: BTreeSet::new() }),
                }
            }
            Change::Sure { thing } => {
                person_only(who, "say that it stands as saved")?;
                next.known_mut(thing)?.doubts.clear();
            }
            Change::PutDistance { mut distance } => {
                if who == Who::Assistant {
                    return plain("The assistant cannot measure a distance.");
                }
                if who == Who::Program && !matches!(distance.length, Measure::Measured { .. }) {
                    return plain("A program can only hand over a distance that it measured.");
                }
                distance.length.sign(who, when);
                match next.distances.iter_mut().find(|d| d.id == distance.id) {
                    Some(old) => {
                        let length = std::mem::replace(&mut distance.length, old.length.clone());
                        if who == Who::Program && distance != *old {
                            return plain("Only you can change from where to where a distance goes.");
                        }
                        distance.length.take(length, who, when, false, "this distance")?;
                        *old = distance;
                    }
                    None => next.distances.push(distance),
                }
            }
            Change::RemoveDistance { id } => {
                person_only(who, "delete a distance")?;
                next.distances.retain(|d| d.id != id);
            }
            Change::PutLimit { limit } => next.put_limit(who, limit, count, when)?,
            Change::SwitchLimit { id, active } => {
                person_only(who, "switch a limit")?;
                let limit = next.limits.iter_mut().find(|l| l.id == id);
                limit.ok_or("That limit is not there any more.")?.active = active;
            }
            Change::InTheWay { thing, active } => {
                person_only(who, "say whether something is in the way")?;
                next.limits.iter_mut().filter(|l| l.in_the_way == Some(thing)).for_each(|l| l.active = active);
            }
            Change::RemoveLimit { id } => {
                person_only(who, "delete a limit")?;
                next.limits.retain(|l| l.id != id);
            }
        }
        if next == *self {
            return Ok(next);
        }
        next.count = count;
        next.check_all()?;
        Ok(next)
    }

    /// This room with the ideas that were dropped today in another window of it.
    pub(crate) fn with_memory_of(&self, other: &Room) -> Room {
        Room { dropped: other.dropped.clone(), ..self.clone() }
    }

    /// The same room under another id, for a copy that goes its own way.
    pub(crate) fn as_another(&self) -> Room {
        Room { id: Id::new_v4(), ..self.clone() }
    }

    fn known(&self, id: Id) -> Result<&Thing, String> {
        self.thing(id).ok_or_else(|| "That thing is not in this room.".into())
    }

    fn known_mut(&mut self, id: Id) -> Result<&mut Thing, String> {
        self.things.iter_mut().find(|t| t.id == id).ok_or_else(|| "That thing is not in this room.".into())
    }

    /// Every field that differs needs its own right.
    fn put(&mut self, who: Who, mut new: Thing, count: u64, when: Ms) -> Result<(), String> {
        let sign_seen = |row: &mut SeenBy, like: &SeenBy| (row.by, row.when) = (like.by, like.when);
        let sign_calibration = |row: &mut Calibration, like: &Calibration| {
            row.when = like.when;
            for (value, like) in row.values.values_mut().zip(like.values.values()) {
                if let Some((by, when)) = like.signed() {
                    value.sign(by, when);
                }
            }
        };
        for row in &mut new.seen_by {
            (row.by, row.when) = (who, when);
        }
        for row in &mut new.calibration {
            row.when = when;
            row.values.values_mut().for_each(|v| v.sign(who, when));
        }
        if self.thing(new.id).is_none() {
            person_only(who, "add something to the room")?;
            new.at.sign(who, when);
            new.turn.sign(who, when);
            new.size.sign(who, when);
            // An old limit may wait for it, and it need not stand where it stood then.
            let put_in = |there: bool| if there { count } else { 0 };
            let (place, turn) = (new.at.value().is_some(), new.turn.value().is_some());
            (new.doubts, new.moved, new.turned) = (vec![], put_in(place), put_in(turn));
            if self.waits_for(new.id) && !(place && turn) {
                new.doubts.push(Doubt { why: "It was taken out and put back.".into(), by: who, when, undone: false, again: BTreeSet::new() });
            }
            self.limits.iter_mut().filter(|l| l.on == new.id).for_each(|l| l.gone = None);
            self.things.push(new);
            return Ok(());
        }
        let old = self.known_mut(new.id)?;
        let name = old.name.clone();
        new.seen_by = sign_rows(&old.seen_by, new.seen_by, sign_seen);
        new.calibration = sign_rows(&old.calibration, new.calibration, sign_calibration);

        let hands_off = who == Who::Assistant && !old.switches.ai;
        let locked = |hold| hands_off || old.locks.contains(&hold);
        let (at, turn) = (old.at.clone(), old.turn.clone());
        let mut kept = Thing { doubts: old.doubts.clone(), moved: old.moved, turned: old.turned, at: at.clone(), turn: turn.clone(), size: old.size.clone(), ..new.clone() };
        let mut again = vec![];
        if kept.at.take(new.at, who, when, locked(Hold::At), &name)? && kept.at.is_known() {
            again.push(Hold::At);
        }
        if kept.turn.take(new.turn, who, when, locked(Hold::Turn), &name)? && kept.turn.is_known() {
            again.push(Hold::Turn);
        }
        kept.size.take(new.size, who, when, locked(Hold::Size), &name)?;

        if who != Who::Person {
            let person = Thing { at: kept.at.clone(), turn: kept.turn.clone(), size: kept.size.clone(), seen_by: kept.seen_by.clone(), calibration: kept.calibration.clone(), state: kept.state.clone(), ..old.clone() };
            if person != kept {
                return plain(format!("Only you can change this on {name}."));
            }
            let learned = kept.seen_by != old.seen_by || kept.calibration != old.calibration || kept.state != old.state;
            if who == Who::Assistant && learned {
                return plain("The assistant cannot measure.");
            }
            let words: BTreeSet<Word> = old.state.keys().chain(kept.state.keys()).copied().filter(|w| old.state.get(w) != kept.state.get(w)).collect();
            if words.iter().any(|w| old.locks.contains(&Hold::Setting(*w)) || kept.state.get(w).is_some_and(|k| k.known.by == Source::Person)) {
                return plain(format!("Only you can change this on {name}."));
            }
        }
        let another_place = old.parent != kept.parent;
        if another_place || at.has_moved(&kept.at) {
            kept.moved = count;
        }
        if another_place || turn.has_moved(&kept.turn) {
            kept.turned = count;
        }
        if !again.is_empty() {
            kept.settle(&again);
        }
        *old = kept;
        Ok(())
    }

    /// Only the person or a measurement ends a doubt. If a guess now hides that a tape disagrees, the doubt is written
    /// down.
    fn keep_doubts(&mut self, before: &Room, guessed: Id, who: Who, when: Ms) {
        fn guess<T: Copy + PartialEq>(old: &Measure<T>, new: &Measure<T>) -> bool {
            old != new && !new.is_known()
        }
        let new_guess = |old: &Thing, new: &Thing| guess(&old.at, &new.at) || guess(&old.turn, &new.turn) || guess(&old.size, &new.size);
        if who == Who::Person || !before.thing(guessed).zip(self.thing(guessed)).is_some_and(|(old, new)| new_guess(old, new)) {
            return;
        }
        let now = self.doubted();
        for id in before.doubted().difference(&now) {
            for t in self.things.iter_mut().filter(|t| t.id == *id) {
                let why = "A tape did not agree with the saved place, and only a guess was changed since.".into();
                t.doubts.push(Doubt { why, by: who, when, undone: false, again: BTreeSet::new() });
            }
        }
    }

    /// Whether a limit about a place says something about this thing.
    fn waits_for(&self, thing: Id) -> bool {
        self.limits.iter().any(|l| l.on == thing || l.in_the_way == Some(thing))
    }

    fn put_limit(&mut self, who: Who, mut limit: Limit, count: u64, when: Ms) -> Result<(), String> {
        let old = self.limits.iter().position(|l| l.id == limit.id);
        if who == Who::Program || who == Who::Assistant && old.is_some() {
            return plain("Only you can change what is possible here.");
        }
        self.known(limit.on)?;
        if let Some(thing) = limit.in_the_way.filter(|t| old.is_none_or(|o| self.limits[o].in_the_way != Some(*t))) {
            self.known(thing)?;
        }
        (limit.by, limit.when, limit.gone) = (who, when, None);
        limit.because = limit.because.trim().into();
        limit.stood = Stood { count, ..Stood::default() };
        let doubted = self.doubted();
        let was = |id: Id, after: &BTreeMap<Id, Quat>| {
            let (at, turn) = self.pose_after(id, after);
            Was { at, turn, in_doubt: self.chain(id).iter().any(|t| doubted.contains(&t.id)) }
        };
        let mut turned = BTreeMap::new();
        if let Rule::Blocked { clear, after, .. } = &mut limit.rule {
            if who == Who::Assistant && matches!(clear, Measure::Measured { .. }) {
                return plain("The assistant can quote a number and never measure one.");
            }
            clear.sign(who, when);
            after.retain(|id, _| self.chain(limit.on).iter().any(|t| t.id == *id));
            limit.stood.on = was(limit.on, after);
            turned.clone_from(after);
        }
        if let (Rule::Blocked { .. } | Rule::Height { .. }, Some(other)) = (&limit.rule, limit.in_the_way) {
            limit.stood.in_the_way = was(other, &turned);
        }
        match old {
            Some(n) => self.limits[n] = limit,
            None => self.limits.push(limit),
        }
        Ok(())
    }

    /// Only what undo takes back: names, things, places, relations, distances and calibrations.
    pub(crate) fn same_layout(&self, other: &Room) -> bool {
        let layout = |r: &Room| (r.name.clone(), r.distances.clone(), r.things.iter().map(Thing::layout).collect::<Vec<_>>());
        layout(self) == layout(other)
    }

    /// An earlier or later layout with today's switches, locks, limits, state and doubts. The file goes back, and the
    /// real things do not. So an old place is a claim that somebody has to look at.
    pub(crate) fn with_layout(&self, of: &Room, redo: bool, when: Ms) -> Room {
        let count = self.count + 1;
        let doubt = || Doubt { why: "Is it really back there?".into(), by: Who::Person, when, undone: true, again: BTreeSet::new() };
        let things = of.things.iter().map(|then| {
            let mut t = then.clone();
            let Some(now) = self.thing(t.id) else {
                let claim = t.at.value().is_some() || t.turn.value().is_some() || self.waits_for(t.id);
                if !redo && claim && !t.doubts.iter().any(|d| d.undone) {
                    t.doubts.push(doubt());
                }
                return t;
            };
            (t.switches, t.locks, t.state) = (now.switches.clone(), now.locks.clone(), now.state.clone());
            // Another kind of thing has other switches. What it had before comes back, and what it cannot have goes.
            if t.kind != now.kind {
                t.switches.records = now.switches.records.or(then.switches.records).filter(|_| t.kind.records());
                t.switches.power = now.switches.power.or(then.switches.power).filter(|_| t.kind.is_equipment());
            }
            (t.doubts, t.moved, t.turned) = (now.doubts.clone(), now.moved, now.turned);
            let (another, at, turn) = (now.parent != then.parent, now.at.value() != then.at.value(), now.turn.value() != then.turn.value());
            if !(another || at || turn) {
                return t;
            }
            let open = now.doubts.iter().any(|d| d.undone);
            t.doubts.retain(|d| !d.undone);
            let (place, way) = if redo { (&now.at, &now.turn) } else { (&then.at, &then.turn) };
            let claim = (at || another) && place.value().is_some() || (turn || another) && way.value().is_some();
            if redo && (open || !claim) {
                // Nobody has said that it moved in the meantime, so it still stands where the later file has it.
                t.doubts.extend(then.doubts.iter().filter(|d| d.undone).cloned());
                (t.moved, t.turned) = (then.moved, then.turned);
                return t;
            }
            if claim {
                t.doubts.push(doubt());
            } else if open {
                t.doubts.extend(now.doubts.iter().filter(|d| d.undone).cloned());
            }
            if at || another {
                t.moved = count;
            }
            if turn || another {
                t.turned = count;
            }
            t
        });
        let things: Vec<Thing> = things.collect();
        let limits = self.limits.iter().map(|l| {
            let gone = || l.gone.clone().or_else(|| self.thing(l.on).map(|t| Gone { name: t.name.clone(), device: t.device }));
            Limit { gone: if things.iter().any(|t| t.id == l.on) { None } else { gone() }, ..l.clone() }
        });
        Room { count, name: of.name.clone(), limits: limits.collect(), things, distances: of.distances.clone(), ..self.clone() }
    }

    /// The thing itself and everything it stands on, nearest first.
    pub(crate) fn chain(&self, id: Id) -> Vec<&Thing> {
        let mut chain: Vec<&Thing> = vec![];
        let mut next = self.thing(id);
        while let Some(t) = next.filter(|_| chain.len() < self.things.len()) {
            chain.push(t);
            next = t.parent.and_then(|p| self.thing(p));
        }
        chain
    }

    /// Where a thing is in the room, and where it points.
    pub fn pose(&self, id: Id) -> (Option<Fix<V3>>, Option<Fix<Quat>>) {
        self.pose_after(id, &BTreeMap::new())
    }

    /// The same if some things were turned exactly like this first.
    pub(crate) fn pose_after(&self, id: Id, turns: &BTreeMap<Id, Quat>) -> (Option<Fix<V3>>, Option<Fix<Quat>>) {
        let own = |t: &Thing| turns.get(&t.id).map_or_else(|| t.turn.fix(), |to| Some(Fix { value: *to, error: Some(0.0), guess: false }));
        let chain = self.chain(id);
        let Some((root, rest)) = chain.split_last() else { return (None, None) };
        let start = (root.at.fix(), own(root));
        rest.iter().rev().fold(start, |(place, turn), t| {
            let at = t.at.fix().zip(turn).zip(place).map(|((at, turn), place)| {
                let swing = turn.error.map(|e| g::swing(g::length(at.value), e));
                Fix { value: g::add(place.value, g::rotate(turn.value, at.value)), error: sum([place.error, at.error, swing]), guess: place.guess || at.guess || turn.guess }
            });
            let turn = turn.zip(own(t)).map(|(below, own)| Fix { value: g::both(below.value, own.value), error: sum([below.error, own.error]), guess: below.guess || own.guess });
            (at, turn)
        })
    }

    /// Where a point of a thing is in the room.
    pub fn point(&self, spot: &Spot) -> Option<Fix<V3>> {
        let thing = self.thing(spot.thing)?;
        let (at, turn) = self.pose(spot.thing);
        let parts = spot.point.of(thing.kind);
        if parts == [0.0; 3] {
            return at;
        }
        let (at, turn, size) = (at?, turn?, thing.size.fix()?);
        let way = [0, 1, 2].map(|i| parts[i] * size.value[i]);
        Some(Fix {
            value: g::add(at.value, g::rotate(turn.value, way)),
            error: sum([at.error, turn.error.map(|e| g::swing(g::length(way), e)), size.error.map(|e| e * g::length(parts))]),
            guess: at.guess || turn.guess || size.guess,
        })
    }

    /// The same distance as a tape, worked out from the saved places.
    fn worked_out(&self, d: &Distance) -> Option<Fix<f64>> {
        if d.from.thing == d.to.thing && !d.along_floor {
            // Both ends are on one thing, so only its size matters.
            let thing = self.thing(d.from.thing)?;
            let size = thing.size.fix()?;
            let parts = g::sub(d.from.point.of(thing.kind), d.to.point.of(thing.kind));
            return Some(Fix { value: g::length([0, 1, 2].map(|i| parts[i] * size.value[i])), error: size.error.map(|e| e * g::length(parts)), guess: size.guess });
        }
        let (a, b) = (self.point(&d.from)?, self.point(&d.to)?);
        let mut way = g::sub(a.value, b.value);
        if d.along_floor {
            way[2] = 0.0;
        }
        Some(Fix { value: g::length(way), error: sum([a.error, b.error]), guess: a.guess || b.guess })
    }

    /// The least well known part of where a point is: how weak it is, and which thing it belongs to.
    fn weakest(&self, spot: &Spot) -> (u8, Id) {
        let mut worst = (0, spot.thing);
        for (n, t) in self.chain(spot.thing).into_iter().enumerate() {
            let on_the_side = n == 0 && spot.point.of(t.kind) != [0.0; 3];
            let turn = if n > 0 || on_the_side { t.turn.weakness() } else { 0 };
            let size = if on_the_side { t.size.weakness() } else { 0 };
            let weak = t.at.weakness().max(turn).max(size);
            if weak > worst.0 {
                worst = (weak, t.id);
            }
        }
        worst
    }

    /// Every taped distance beside the saved places. Nothing is averaged: if they differ, one of them is wrong.
    pub fn compare(&self) -> Vec<Compared> {
        let name = |s: &Spot| format!("{}{}", s.point.plain(), self.thing(s.thing).map_or("", |t| &t.name));
        self.distances
            .iter()
            .map(|d| {
                let (tape, places) = (d.length.fix(), self.worked_out(d));
                let between = format!("from {} to {}", name(&d.from), name(&d.to));
                let mut found = Compared {
                    distance: d.id,
                    tape: tape.map(|t| t.value),
                    places: places.map(|p| p.value),
                    error: tape.zip(places).and_then(|(t, p)| sum([t.error, p.error])),
                    says: Agreement::CannotTell,
                    doubted: vec![],
                    words: String::new(),
                };
                let (Some(tape), Some(saved)) = (found.tape, found.places) else {
                    let tape = tape.map_or("nothing".into(), |t| length(t.value));
                    found.words = format!("The tape says {tape} {between}. Studio cannot compare it, because a place or a size is not known.");
                    return found;
                };
                let said = format!("The tape says {} {between}, and the saved places say {}", length(tape), length(saved));
                let Some(error) = found.error else {
                    found.words = format!("{said}. Nobody knows how exact that is.");
                    return found;
                };
                if (tape - saved).abs() <= error + 1e-9 {
                    found.says = Agreement::Agrees;
                    found.words = format!("{said}. They agree within {}.", length(error));
                    return found;
                }
                found.says = Agreement::Differs;
                found.words = format!("{said}. Which one is right?");
                if d.from.thing != d.to.thing {
                    let (a, b) = (self.weakest(&d.from), self.weakest(&d.to));
                    found.doubted = [(a, b), (b, a)].into_iter().filter(|(one, other)| one.0 >= other.0).map(|(one, _)| one.1).collect();
                }
                found
            })
            .collect()
    }

    /// Why the place of a thing is in doubt: what somebody said, and every tape that disagrees with it.
    pub fn doubts(&self, thing: Id) -> Vec<String> {
        let said = self.thing(thing).into_iter().flat_map(|t| t.doubts.iter().map(|d| d.why.clone()));
        said.chain(self.compare().into_iter().filter(|c| c.doubted.contains(&thing)).map(|c| c.words)).collect()
    }

    pub(crate) fn doubted(&self) -> BTreeSet<Id> {
        let said = self.things.iter().filter(|t| !t.doubts.is_empty()).map(|t| t.id);
        said.chain(self.compare().into_iter().flat_map(|c| c.doubted)).collect()
    }

    /// The calibration that holds for this thing now: made with the same part of the same device, at these settings.
    pub fn calibration(&self, devices: &Registry, thing: Id, of: &str, now: &BTreeMap<Word, Setting>) -> Option<&Calibration> {
        let thing = self.thing(thing)?;
        let device = devices.get(thing.device?)?.id;
        let holds = |c: &&Calibration| {
            c.of == of && c.part == thing.part && devices.get(c.device).is_some_and(|d| d.id == device) && c.true_for.iter().all(|(word, value)| now.get(word) == Some(value))
        };
        thing.calibration.iter().filter(holds).max_by_key(|c| c.when)
    }

    /// Everything that a room must not hold.
    pub(crate) fn check_all(&self) -> Result<(), String> {
        if !is_text(&self.name) {
            return plain("The room needs a name.");
        }
        if self.count == u64::MAX {
            return plain("Nobody has changed a room this often.");
        }
        let kinds: BTreeMap<Id, ThingKind> = self.things.iter().map(|t| (t.id, t.kind)).collect();
        let distances: BTreeSet<Id> = self.distances.iter().map(|d| d.id).collect();
        let limits: BTreeSet<Id> = self.limits.iter().map(|l| l.id).collect();
        if (kinds.len(), distances.len(), limits.len()) != (self.things.len(), self.distances.len(), self.limits.len()) {
            return plain("Two things in this room have the same id.");
        }
        for t in &self.things {
            t.check()?;
            let name = &t.name;
            if t.moved > self.count || t.turned > self.count {
                return plain(format!("{name} was moved later than the room was changed."));
            }
            if t.parent.is_some_and(|p| !kinds.contains_key(&p)) {
                return plain(format!("{name} stands on something that is not in this room."));
            }
            // A chain that does not end at something without a parent runs in a circle.
            if self.chain(t.id).last().is_some_and(|root| root.parent.is_some()) {
                return plain(format!("{name} would stand on itself."));
            }
            if t.relations.iter().any(|r| r.to == t.id || !kinds.contains_key(&r.to)) {
                return plain(format!("{name} belongs to something that is not in this room."));
            }
            let cameras: BTreeSet<Id> = t.seen_by.iter().map(|s| s.camera).collect();
            if cameras.len() != t.seen_by.len() || cameras.iter().any(|c| kinds.get(c) != Some(&ThingKind::Camera)) {
                return plain(format!("{name} is seen by something that is no camera in this room."));
            }
        }
        for d in &self.distances {
            if d.from == d.to || !kinds.contains_key(&d.from.thing) || !kinds.contains_key(&d.to.thing) {
                return plain("A distance needs two different ends in this room.");
            }
            if !d.length.is_known() {
                return plain("A distance is measured or typed. An estimate is no tape.");
            }
            d.length.check(|v| (0.0..=FAR).contains(v), FAR)?;
        }
        for l in &self.limits {
            l.check()?;
            if l.gone.is_some() == kinds.contains_key(&l.on) {
                return plain("A limit belongs to a thing in this room, or waits for one that was taken out.");
            }
            if l.stood.count > self.count {
                return plain("A limit is newer than the room.");
            }
        }
        Ok(())
    }
}

/// Errors are bounds, so they add up. One that nobody knows makes the sum unknown.
fn sum<const N: usize>(errors: [Option<f64>; N]) -> Option<f64> {
    errors.into_iter().sum()
}
