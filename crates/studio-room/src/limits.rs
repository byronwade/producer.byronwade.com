//! What is impossible in this room, and whether an idea runs into it.
use crate::{
    geometry::{self as g, share, Heading},
    is_text, plain,
    room::is_unit,
    Answer, Change, Connection, Control, Fix, Guess, Id, Measure, Ms, Quat, Registry, RelationKind, Room, Setting, Shape, Thing, ThingKind, Who, Word, V3,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use Ruling::*;

/// 1 cm counts as standing still: for a wall without a distance, and at each end of a height.
const NEAR: f64 = 0.01;
/// Rounding, and no distance.
const DUST: f64 = 1e-9;

/// A rule on one thing, with the person's reason in their own words.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub id: Id,
    pub on: Id,
    pub rule: Rule,
    pub because: String,
    /// What is in the way, if it is a thing in this room. The limit goes along with it: what counts is the room
    /// between the two, whichever of them moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_the_way: Option<Id>,
    pub by: Who,
    pub when: Ms,
    pub active: bool,
    /// Filled in by the room, like `by` and `when`.
    #[serde(default)]
    pub stood: Stood,
    /// The thing is not in the room any more, and the limit waits for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<Gone>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    /// "There's a wall behind it." `clear` is how far the thing could still go that way when the limit was made, at
    /// the part of it that touches first. Unknown means that there is no room.
    Blocked {
        toward: Way,
        clear: Measure<f64>,
        /// Turned like this first, as in the idea that the person refused.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        after: BTreeMap<Id, Quat>,
    },
    /// "The tripod goes from 60 to 160 cm." The height of `at` in the room.
    Height {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        least: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        most: Option<f64>,
    },
    /// "Not above 80 %", in the unit of the word.
    Range {
        what: Word,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        least: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        most: Option<f64>,
    },
    /// "It cannot be moved."
    Fixed { what: Hold },
    /// Exactly this was not possible, and nobody has said what is.
    NotThis { step: Step },
}

/// How the room was when somebody said a limit.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stood {
    /// The room's count at that moment.
    pub count: u64,
    /// The thing itself.
    #[serde(default, skip_serializing_if = "Was::is_nothing")]
    pub on: Was,
    /// What is in the way.
    #[serde(default, skip_serializing_if = "Was::is_nothing")]
    pub in_the_way: Was,
}

/// Where one thing was in the room.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Was {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Fix<V3>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<Fix<Quat>>,
    /// The saved place was in doubt at that moment. It only counts if somebody then found it to be right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_doubt: bool,
}

/// A thing that was taken out of the room. The same device may come back as another thing.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gone {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Id>,
}

/// A level direction of length 1. In the `own` frame back, left and right turn with the thing. Up is always up.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Way {
    pub frame: Frame,
    pub dir: V3,
    pub words: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    Own,
    Room,
}

/// What a lock or a `fixed` limit holds: the place, the turn, the size or one setting.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum Hold {
    At,
    Turn,
    Size,
    Setting(Word),
}

/// A suggestion as data. The words are only for showing.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Idea {
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Move { on: Id, toward: Way, far: f64 },
    Turn { on: Id, to: Quat },
    Set { on: Id, what: Word, to: Setting },
}

/// The worst answer wins, so the order matters.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ruling {
    /// Nothing that is saved speaks against it. That is not the same as "it fits".
    NoLimit,
    Ask,
    No,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Verdict {
    pub says: Ruling,
    /// The limit that decided.
    pub limit: Option<Id>,
    pub because: String,
    /// Things that could be in the way and that nobody has compared with this move.
    pub unchecked: Vec<Id>,
    /// It moves or turns something. See [`Verdict::enough_for_a_machine`].
    pub(crate) moves: bool,
}

/// What the person answered to an idea.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::large_enum_variant)] // one for each answer, so its size does not matter
pub enum Said {
    /// "That can't be done", with the rule if the person gave a reason or a number.
    NotPossible {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<Rule>,
        because: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_the_way: Option<Id>,
    },
    /// "I don't want it."
    DontWant,
    /// "Leave that alone from now on."
    Lock,
    /// Just "no".
    No,
}

/// What follows from that answer.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct Settled {
    pub changes: Vec<crate::Change>,
    /// One question, to be asked once.
    pub ask: Option<String>,
}

/// How far a thing can still go one way without a limit or a refused idea against it.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Free {
    pub way: Way,
    /// Zero: not at all.
    pub far: f64,
    pub verdict: Verdict,
}

impl Way {
    fn own(dir: V3, words: &str) -> Way {
        Way { frame: Frame::Own, dir, words: words.into() }
    }
    pub fn back() -> Way {
        Way::own([0.0, -1.0, 0.0], "back")
    }
    pub fn forward() -> Way {
        Way::own([0.0, 1.0, 0.0], "forward")
    }
    pub fn left() -> Way {
        Way::own([-1.0, 0.0, 0.0], "left")
    }
    pub fn right() -> Way {
        Way::own([1.0, 0.0, 0.0], "right")
    }
    pub fn up() -> Way {
        Way::own([0.0, 0.0, 1.0], "up")
    }
    pub fn down() -> Way {
        Way::own([0.0, 0.0, -1.0], "down")
    }
    /// A direction of the room. It is scaled to length 1.
    pub fn room(dir: V3, words: &str) -> Way {
        let n = crate::geometry::length(dir);
        Way { frame: Frame::Room, dir: dir.map(|x| x / n), words: words.into() }
    }
}

impl From<Hold> for &'static str {
    fn from(h: Hold) -> Self {
        match h {
            Hold::At => "at",
            Hold::Turn => "turn",
            Hold::Size => "size",
            Hold::Setting(w) => w.into(),
        }
    }
}

impl TryFrom<String> for Hold {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        Ok(match text.as_str() {
            "at" => Hold::At,
            "turn" => Hold::Turn,
            "size" => Hold::Size,
            _ => Hold::Setting(Word::try_from(text)?),
        })
    }
}

impl Step {
    pub fn on(&self) -> Id {
        match self {
            Step::Move { on, .. } | Step::Turn { on, .. } | Step::Set { on, .. } => *on,
        }
    }
}

impl Verdict {
    /// Whether a motor or a search may act on this alone. Never for a move or a turn: walls are not compared yet.
    pub fn enough_for_a_machine(&self) -> bool {
        self.says == Ruling::NoLimit && !self.moves
    }
}

impl Hold {
    pub(crate) fn check(self) -> Result<(), String> {
        match self {
            Hold::Setting(w) if !w.can_be_set() => plain(format!("The {} is not a setting.", w.plain())),
            _ => Ok(()),
        }
    }
}

impl Way {
    fn check(&self) -> Result<(), String> {
        if is_unit(&self.dir) && is_text(&self.words) {
            return Ok(());
        }
        plain("That is not a direction.")
    }

    /// Which way it is in the room, for a thing that faces this way.
    fn heading(&self, turn: Option<Fix<Quat>>) -> Heading {
        match (self.frame, turn) {
            (Frame::Room, _) => Heading::ROOM,
            (Frame::Own, Some(Fix { value, error: Some(error), guess: false })) => Heading::of(value, error),
            _ => Heading::NOBODY_KNOWS,
        }
    }
}

impl Step {
    fn check(&self) -> Result<(), String> {
        match self {
            Step::Move { toward, far, .. } if *far > 0.0 && *far <= 10_000.0 => toward.check(),
            Step::Move { .. } => plain("A move needs a length."),
            Step::Turn { to, .. } if is_unit(to) => Ok(()),
            Step::Turn { .. } => plain("That is not a turn."),
            Step::Set { what, .. } if !what.can_be_set() => plain(format!("The {} is not a setting.", what.plain())),
            Step::Set { what, to, .. } => what.accepts(to),
        }
    }

    /// Practically the same: nobody moves a thing by hand to within 1 cm or 1 degree, and a device rounds a value to
    /// its own steps.
    fn is(&self, other: &Step) -> bool {
        self.on() == other.on()
            && match (self, other) {
                (Step::Move { toward: a, far: x, .. }, Step::Move { toward: b, far: y, .. }) => a.frame == b.frame && g::length(g::sub(a.dir, b.dir)) <= 0.02 && (x - y).abs() <= NEAR,
                (Step::Turn { to: a, .. }, Step::Turn { to: b, .. }) => same_turn(*a, *b),
                (Step::Set { what: a, to: x, .. }, Step::Set { what: b, to: y, .. }) => a == b && a.alike(x, y) == Some(true),
                _ => false,
            }
    }
}

/// From here on a way is practically a refused one: 1 cm less, and never less than half of it.
fn nearly(far: f64) -> f64 {
    (far - NEAR).max(far / 2.0)
}

fn same_turn(a: Quat, b: Quat) -> bool {
    g::between(a, b) <= 1.0 + DUST
}

impl Was {
    fn is_nothing(&self) -> bool {
        *self == Was::default()
    }
}

impl Limit {
    /// What the caller says. Who, when and how the room stood are filled in by [`Room::change`].
    pub fn new(on: Id, rule: Rule, because: &str) -> Limit {
        Limit { id: Id::new_v4(), on, rule, because: because.into(), in_the_way: None, by: Who::Person, when: 0, active: true, stood: Stood::default(), gone: None }
    }

    /// The reason, and whose words these are.
    pub(crate) fn quote(&self) -> String {
        format!("{}: {}", if self.by == Who::Person { "You said" } else { "The assistant noted" }, self.because)
    }

    /// The same limit on another thing. Nobody has said how much room that one has.
    fn on_another(&self, id: Id) -> Limit {
        let mut limit = Limit { on: id, gone: None, ..self.clone() };
        match &mut limit.rule {
            Rule::Blocked { clear, after, .. } => (*clear, *after) = (Measure::guess(0.0, None, Guess::WorkedOut), BTreeMap::new()),
            Rule::NotThis { step: Step::Move { on, .. } | Step::Turn { on, .. } | Step::Set { on, .. } } => *on = id,
            _ => {}
        }
        limit
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        if !is_text(&self.because) {
            return plain("Say in your own words why it is not possible.");
        }
        let ends = |least: Option<f64>, most: Option<f64>| match (least, most) {
            (None, None) => plain("A limit needs a number."),
            (Some(a), Some(b)) if a > b => plain("The least is more than the most."),
            _ => Ok(()),
        };
        match &self.rule {
            Rule::Blocked { after, .. } if !after.values().all(|q| is_unit(q)) => plain("That is not a turn."),
            Rule::Blocked { toward, clear, .. } => {
                toward.check()?;
                clear.check(|c| (0.0..=10_000.0).contains(c), 10_000.0)
            }
            Rule::Height { least, most } => {
                if least.iter().chain(most).any(|h| h.is_nan() || h.abs() > 10_000.0) {
                    return plain("That is not a height.");
                }
                // A lamp above it that comes down makes no room below.
                if least.and(*most).and(self.in_the_way).is_some() {
                    return plain("Something is in the way above it or below it. Say the lowest and the highest place one by one.");
                }
                ends(*least, *most)
            }
            Rule::Range { what, least, most } => {
                Hold::Setting(*what).check()?;
                least.iter().chain(most).try_for_each(|n| what.accepts(&Setting::Number(*n)))?;
                ends(*least, *most)
            }
            Rule::Fixed { what } => what.check(),
            Rule::NotThis { step } if step.on() != self.on => plain("That limit is about two different things."),
            Rule::NotThis { step } => step.check(),
        }
    }
}

/// How a step on one thing touches another one.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tie {
    Same,
    /// The step moves what carries it.
    Carried,
    /// It carries the thing that the step moves, so it may have to come along.
    Below,
    /// It is the same device under another name, so it may move along.
    Twin,
    None,
}

impl Tie {
    fn surely(self) -> bool {
        matches!(self, Tie::Same | Tie::Carried)
    }
}

/// What hangs together in this room and what is in doubt, worked out once for each answer.
#[derive(Default)]
pub(crate) struct Links {
    /// Two things that are one device, and nobody said that they stand on different things.
    twins: Vec<(Id, Id)>,
    /// A limit whose thing was taken out, and a thing that is the same device.
    pub(crate) back: Vec<(Id, Id)>,
    doubted: BTreeSet<Id>,
}

impl Room {
    pub(crate) fn links(&self, devices: &Registry) -> Links {
        let head = |device: Id| devices.get(device).map_or(device, |known| known.id);
        let one = |a: Option<Id>, b: Option<Id>| a.is_some() && a.map(head) == b.map(head);
        // A microphone on the person and the phone on its tripod go their own ways.
        let root = |t: &Thing| t.parent.and(self.chain(t.id).last().map(|r| r.id));
        let apart = |a: &Thing, b: &Thing| root(a).zip(root(b)).is_some_and(|(a, b)| a != b);
        let mut links = Links { doubted: self.doubted(), ..Links::default() };
        for a in &self.things {
            let twins = self.things.iter().filter(|b| one(a.device, b.device) && self.stands(a.id, b.id) == Tie::None && !apart(a, b));
            links.twins.extend(twins.map(|b| (a.id, b.id)));
        }
        for limit in &self.limits {
            if let Some(gone) = &limit.gone {
                links.back.extend(self.things.iter().filter(|t| one(gone.device, t.device)).map(|t| (limit.id, t.id)));
            }
        }
        links
    }

    /// How a step on one thing touches another one because of what stands on what.
    fn stands(&self, step: Id, to: Id) -> Tie {
        if step == to {
            Tie::Same
        } else if self.chain(to).iter().any(|t| t.id == step) {
            Tie::Carried
        } else if self.chain(step).iter().any(|t| t.id == to) {
            Tie::Below
        } else {
            Tie::None
        }
    }

    /// The two names of one device through which a step on one thing may touch another one.
    fn twins(&self, links: &Links, step: Id, to: Id) -> Option<(Id, Id)> {
        let through = |(a, b): &&(Id, Id)| self.stands(step, *a) != Tie::None && self.stands(*b, to) != Tie::None;
        links.twins.iter().find(through).copied()
    }

    fn tie(&self, links: &Links, step: Id, to: Id) -> Tie {
        match self.stands(step, to) {
            Tie::None if self.twins(links, step, to).is_some() => Tie::Twin,
            tie => tie,
        }
    }

    /// Setting a whole light array also sets each of its zones, and a zone is a part of its array.
    fn sets(&self, step: Id, other: Id) -> bool {
        let light = |id| self.thing(id).is_some_and(|t| t.kind.is_light());
        let array = |id| self.thing(id).is_some_and(|t| t.kind == ThingKind::LightArray);
        match self.stands(step, other) {
            Tie::Same => true,
            Tie::Carried => array(step) && light(other),
            Tie::Below => array(other) && light(step),
            Tie::Twin | Tie::None => false,
        }
    }

    fn name_of(&self, id: Id) -> &str {
        self.thing(id).map_or("That thing", |t| &t.name)
    }

    fn check_idea(&self, idea: &Idea) -> Result<(), String> {
        if idea.steps.is_empty() {
            return plain("There is nothing to do in this idea.");
        }
        idea.steps.iter().try_for_each(|step| self.check_step(step))
    }

    fn check_step(&self, step: &Step) -> Result<(), String> {
        if self.thing(step.on()).is_none() {
            return plain("That thing is not in this room.");
        }
        step.check()
    }

    /// Whether a saved limit, a lock, the device itself or an idea refused today speaks against an idea. `who` comes
    /// from the way in.
    /// The steps are tested one after another, each in the room that the earlier ones would leave.
    pub fn judge(&self, devices: &Registry, who: Who, idea: &Idea) -> Verdict {
        let moves = idea.steps.iter().any(|s| !matches!(s, Step::Set { .. }));
        let mut verdict = Verdict { says: NoLimit, limit: None, because: String::new(), unchecked: vec![], moves };
        if let Err(why) = self.check_idea(idea) {
            (verdict.says, verdict.because) = (No, why);
            return verdict;
        }
        let mut hear = |says: Ruling, limit: Option<Id>, because: String| {
            if says > verdict.says {
                (verdict.says, verdict.limit, verdict.because) = (says, limit, because);
            }
        };
        let news = |steps: &[Step], n: usize| n == 0 || steps[n - 1] != steps[n]; // a search sends thousands of equal steps
        let mut steps = vec![];
        for (n, step) in idea.steps.iter().enumerate() {
            steps.push(step.clone());
            if let Step::Set { on, what, to } = step {
                if news(&idea.steps, n) {
                    self.can_be_set(devices, *on, *what, to, &mut hear);
                    if let Some(busy) = self.busy(devices, *on, *what).filter(|_| who != Who::Person || what.ends_a_take()) {
                        hear(Ask, None, format!("{} is in use right now. Change the {} all the same?", busy.name, what.plain()));
                    }
                    // Whatever else this sets has to agree too.
                    for what in [Some(*what), what.along(to)].into_iter().flatten() {
                        steps.extend(self.reached(devices, *on, what).into_iter().map(|on| Step::Set { on, what, to: to.clone() }).filter(|s| s != step));
                    }
                }
            }
        }
        let links = self.links(devices);
        for n in (0..steps.len()).filter(|n| who != Who::Person && news(&steps, *n)) {
            self.hands_off(&links, &steps[n], &mut hear);
        }
        for limit in self.limits.iter().filter(|l| l.active) {
            match self.against(&links, limit, &steps) {
                NoLimit => {}
                No => hear(No, Some(limit.id), limit.quote()),
                Ask => hear(Ask, Some(limit.id), format!("{} {}", self.question(&links, limit, &steps), limit.quote())),
            }
        }
        if who != Who::Person && self.not_today(&links, &steps) {
            hear(No, None, "You said no to that today.".into());
        }
        if verdict.says == NoLimit {
            verdict.because = "No limit against it.".into();
            if moves {
                verdict.unchecked = self.unchecked(&links, idea);
                let names: Vec<&str> = verdict.unchecked.iter().map(|id| self.name_of(*id)).collect();
                match names.len() {
                    0 => {}
                    1..=4 => verdict.because += &format!(" Not checked: {}.", names.join(", ")),
                    n => verdict.because += &format!(" Not checked: {} and {} more.", names[..3].join(", "), n - 3),
                }
            }
        }
        verdict
    }

    /// What the person has to say before this can be more than a question.
    fn question(&self, links: &Links, limit: &Limit, steps: &[Step]) -> String {
        if let Some(gone) = &limit.gone {
            return format!("This is the device that was {} before it was taken out. Does that still count?", gone.name);
        }
        let other = self.in_its_way(limit);
        let chain = |id: Id| self.chain(id).into_iter().filter(|t| links.doubted.contains(&t.id));
        let doubt = chain(limit.on).chain(other.into_iter().flat_map(chain)).find_map(|t| Some((&t.name, self.doubts(t.id).into_iter().next()?)));
        if let Some((name, why)) = doubt {
            return format!("Does {name} still stand where it was? {why}");
        }
        if let Some((a, b)) = steps.iter().find_map(|s| self.twins(links, s.on(), limit.on).filter(|_| !self.stands(s.on(), limit.on).surely())) {
            return format!("{} and {} are one device. Do they move together?", self.name_of(a), self.name_of(b));
        }
        let since = |id: &Id| self.chain(*id).iter().any(|t| t.moved.max(t.turned) > limit.stood.count);
        match other.filter(since) {
            Some(other) => format!("{} was moved since then.", self.name_of(other)),
            None => "Nobody knows whether there is room for that.".into(),
        }
    }

    /// Everything in the room that nobody has compared with this move. A limit has compared two things if both stay on
    /// their own side of it: then none of them can run into the other, whichever way they go. What the assistant wrote
    /// down can stop a move, but it takes nothing off this list.
    fn unchecked(&self, links: &Links, idea: &Idea) -> Vec<Id> {
        let movers: BTreeSet<Id> = idea.steps.iter().filter(|s| !matches!(s, Step::Set { .. })).map(Step::on).collect();
        let turned = |id: Id| idea.steps.iter().any(|s| matches!(s, Step::Turn { on, .. } if self.stands(*on, id).surely()));
        let compared: Vec<(Id, Id)> = self
            .limits
            .iter()
            .filter(|l| l.active && l.by != Who::Assistant && matches!(l.rule, Rule::Blocked { .. }) && self.thing(l.on).is_some())
            .filter_map(|l| Some((l, self.in_its_way(l)?)))
            .filter(|(l, other)| !turned(l.on) && !turned(*other) && self.walls(links, l).iter().all(|w| !w.doubt && w.left.is_some_and(|left| left.sure && left.least >= -DUST)))
            .flat_map(|(l, other)| [(l.on, other), (other, l.on)])
            .collect();
        let zone = |t: &Thing| t.parent.and_then(|p| self.thing(p)).is_some_and(|p| p.kind == ThingKind::LightArray);
        let open = |x: Id, t: Id| self.tie(links, x, t) == Tie::None && !compared.iter().any(|(a, b)| *b == t && self.stands(x, *a).surely());
        self.things.iter().filter(|t| !zone(t) && movers.iter().any(|x| open(*x, t.id))).map(|t| t.id).collect()
    }

    /// Locks and the `ai` switch, for everybody but the person.
    fn hands_off(&self, links: &Links, step: &Step, hear: &mut impl FnMut(Ruling, Option<Id>, String)) {
        let setting = matches!(step, Step::Set { .. });
        for t in &self.things {
            let tie = self.tie(links, step.on(), t.id);
            let (touched, holds) = match step {
                Step::Set { what, .. } => (self.sets(step.on(), t.id), vec![Hold::Setting(*what)]),
                Step::Move { .. } => (tie != Tie::None, vec![Hold::At]),
                // Turning a stand also swings what it carries to another place.
                Step::Turn { .. } if matches!(tie, Tie::Carried | Tie::Twin) => (true, vec![Hold::Turn, Hold::At]),
                Step::Turn { .. } => (tie != Tie::None, vec![Hold::Turn]),
            };
            if touched && setting && !t.switches.enabled {
                hear(No, None, format!("{} is switched off in Studio.", t.name));
            }
            if touched && (!t.switches.ai || holds.iter().any(|h| t.locks.contains(h))) {
                let says = if setting || tie.surely() { No } else { Ask };
                let twins = if tie == Tie::Twin { format!("{} and {} are one device. ", self.name_of(step.on()), t.name) } else { String::new() };
                hear(says, None, format!("{twins}{} is locked. Only you can change it.", t.name));
            }
        }
    }

    /// Everything in the room that a setting reaches: what else its device is here, and for the power also whatever
    /// gets it from there.
    fn reached(&self, devices: &Registry, on: Id, what: Word) -> Vec<Id> {
        let mut all = vec![on];
        let mut n = 0;
        while let Some(id) = all.get(n).copied() {
            n += 1;
            let hangs_on_it = |t: &&Thing| what == Word::Power && t.relations.iter().any(|r| r.kind == RelationKind::PoweredBy && r.to == id);
            for more in self.one_device(devices, id, what).into_iter().chain(self.things.iter().filter(hangs_on_it).map(|t| t.id)) {
                if !all.contains(&more) {
                    all.push(more);
                }
            }
        }
        all
    }

    /// Something that a take or a test is using now, and that this setting reaches.
    fn busy(&self, devices: &Registry, on: Id, what: Word) -> Option<&Thing> {
        self.reached(devices, on, what).into_iter().filter_map(|id| self.thing(id)).find(|t| t.device.is_some_and(|d| devices.in_use(d)))
    }

    /// Whether a take or a test is using this thing, or anything that gets its power from it. Then
    /// [`Thing::wishes`] has to ask first.
    pub fn in_use(&self, devices: &Registry, thing: Id) -> bool {
        self.busy(devices, thing, Word::Power).is_some()
    }

    /// What else in the room is the same device: a phone can be a camera and a microphone here, and its power is one.
    /// A setting of one part reaches only what stands for that part.
    fn one_device(&self, devices: &Registry, on: Id, what: Word) -> Vec<Id> {
        let head = |t: &Thing| t.device.map(|d| devices.get(d).map_or(d, |known| known.id));
        let Some((thing, device)) = self.thing(on).and_then(|t| Some((t, head(t)?))) else { return vec![] };
        let control = self.own_controls(devices, on).into_iter().find(|c| c.ability.word() == Some(what)).map(|c| c.ability.part);
        let part = control.or_else(|| devices.row(device)?.fact(&thing.part, what).map(|(_, f)| f.part.clone())).unwrap_or_default();
        let reached = |t: &&Thing| t.id != on && head(t) == Some(device) && (part.is_empty() || t.part.is_empty() || t.part == part);
        self.things.iter().filter(reached).map(|t| t.id).collect()
    }

    /// Something that Studio must not use, and that this setting would set too.
    fn switched_off(&self, devices: &Registry, on: Id, what: Word) -> Option<&Thing> {
        let also = self.one_device(devices, on, what);
        self.things.iter().find(|t| !t.switches.enabled && (self.sets(on, t.id) || also.contains(&t.id)))
    }

    /// The controls that a screen may show for this thing: those of its own part first, then those of the whole
    /// device. None that would set something that Studio must not use.
    pub fn controls(&self, devices: &Registry, thing: Id) -> Vec<Control> {
        let free = |c: &Control| c.ability.word().is_some_and(|what| self.switched_off(devices, thing, what).is_none());
        self.own_controls(devices, thing).into_iter().filter(free).collect()
    }

    fn own_controls(&self, devices: &Registry, thing: Id) -> Vec<Control> {
        let Some(t) = self.thing(thing) else { return vec![] };
        let all = t.device.and_then(|d| devices.row(d)).map_or_else(Vec::new, |row| row.controls());
        let (own, rest): (Vec<Control>, Vec<Control>) = all.into_iter().partition(|c| c.ability.part == t.part);
        own.into_iter().chain(rest.into_iter().filter(|c| c.ability.part.is_empty())).collect()
    }

    /// Whether the device has this setting, can take this value, and is there now.
    fn can_be_set(&self, devices: &Registry, on: Id, what: Word, to: &Setting, hear: &mut impl FnMut(Ruling, Option<Id>, String)) {
        let Some(thing) = self.thing(on) else { return };
        let (name, word) = (&thing.name, what.plain());
        if let Some(off) = self.switched_off(devices, on, what) {
            return hear(No, None, format!("{} is switched off in Studio.", off.name));
        }
        let Some(row) = thing.device.and_then(|d| devices.row(d)) else {
            return hear(Ask, None, format!("Studio does not know which device {name} is."));
        };
        let Some((_, fact)) = row.fact(&thing.part, what).filter(|(_, f)| f.answer != Answer::Unknown) else {
            let facts = || row.entries.iter().flat_map(|e| &e.abilities);
            let named = !thing.part.is_empty() && facts().any(|a| a.part == thing.part);
            if !named && facts().any(|a| a.word() == Some(what) && a.answer == Answer::Yes) {
                return hear(Ask, None, format!("Only a part of this device has a setting for the {word}, and nobody said which part {name} is."));
            }
            return hear(Ask, None, format!("Nobody knows whether {name} has a setting for the {word}."));
        };
        if fact.answer == Answer::No {
            return hear(No, None, format!("{name} has no setting for the {word}."));
        }
        let takes = |shape: &Option<Shape>| match (shape, to) {
            (Some(Shape::Range { min, max, .. }), Setting::Number(n)) => if (min..=max).contains(&n) { NoLimit } else { No },
            (Some(Shape::Choices { list }), _) => if list.contains(to) { NoLimit } else { No },
            (Some(Shape::Tried { list }), _) => match list.iter().find(|t| t.asked == *to).and_then(|t| t.works) {
                Some(true) => NoLimit,
                Some(false) => No,
                None => Ask,
            },
            (Some(Shape::Switch {}), _) => NoLimit,
            _ => Ask,
        };
        let control = self.own_controls(devices, on).into_iter().find(|c| c.ability.word() == Some(what));
        let says = takes(&fact.value).max(control.as_ref().map_or(NoLimit, |c| takes(&c.ability.value)));
        match (says, control) {
            (No, _) => hear(No, None, format!("{name} cannot take {to} for the {word}.")),
            (Ask, _) => hear(Ask, None, format!("Nobody has tried {to} for the {word} of {name}.")),
            (NoLimit, None) if matches!(row.connection(), Connection::Connected | Connection::InUse) => hear(Ask, None, format!("Studio has no way to set the {word} of {name}.")),
            (NoLimit, None) => hear(Ask, None, format!("{name} is not connected now.")),
            (NoLimit, Some(_)) => {}
        }
    }

    /// One limit against all steps.
    fn against(&self, links: &Links, limit: &Limit, steps: &[Step]) -> Ruling {
        if limit.gone.is_some() {
            // Its device may be here again under another name. Nobody said whether the limit still counts, so it asks.
            let again = links.back.iter().filter(|(waits, _)| *waits == limit.id);
            return again.map(|(_, id)| self.against(links, &limit.on_another(*id), steps).min(Ask)).max().unwrap_or(NoLimit);
        }
        let worst = |says: &mut dyn Iterator<Item = Ruling>| says.max().unwrap_or(NoLimit);
        match &limit.rule {
            // A doubt can turn a yes into a question, and never a no: the walk is done once as if everything stood as
            // saved and were turned exactly as asked, and once without that trust. The worse answer counts.
            Rule::Blocked { .. } | Rule::Height { .. } => worst(&mut self.walls(links, limit).iter().flat_map(|wall| [true, false].map(|trust| self.walk(links, limit, wall, steps, trust).0))),
            Rule::NotThis { step } => self.refused(links, step, steps),
            Rule::Range { what, least, most } => worst(&mut steps.iter().map(|s| match s {
                Step::Set { on, what: w, to } if w == what && self.sets(*on, limit.on) => match to {
                    Setting::Number(n) if least.is_some_and(|l| *n < l) || most.is_some_and(|m| *n > m) => No,
                    Setting::Number(_) => NoLimit,
                    _ => Ask, // "auto" may go anywhere
                },
                _ => NoLimit,
            })),
            Rule::Fixed { what } => worst(&mut steps.iter().map(|s| self.fixed(links, limit.on, *what, s))),
        }
    }

    /// Exactly this was refused, and nobody has said what is possible instead.
    fn refused(&self, links: &Links, no: &Step, steps: &[Step]) -> Ruling {
        if let Step::Move { on, toward, far } = no {
            let [least, most] = self.furthest(links, steps, *on, toward, Tie::surely);
            return if least >= nearly(*far) { No } else if most >= nearly(*far) { Ask } else { NoLimit };
        }
        let one = |step: &Step| match (no, step) {
            _ if step.is(no) => No,
            (Step::Turn { on, .. }, Step::Turn { .. }) => self.fixed(links, *on, Hold::Turn, step).min(Ask),
            (Step::Set { on, what, to }, Step::Set { on: x, what: w, to: new }) if what == w && self.sets(*x, *on) => match what.alike(to, new) {
                Some(true) => No,
                Some(false) => NoLimit,
                None => Ask,
            },
            _ => NoLimit,
        };
        steps.iter().map(one).max().unwrap_or(NoLimit)
    }

    /// The longest way in one direction that these steps take a thing without going back in between, at least and at
    /// most. `along` says which ties take it along for sure.
    fn furthest(&self, links: &Links, steps: &[Step], on: Id, toward: &Way, along: impl Fn(Tie) -> bool) -> [f64; 2] {
        let (mut run, mut best) = ([0.0_f64; 2], [0.0_f64; 2]);
        let mut turns = BTreeMap::new();
        for step in steps {
            let (x, way, far) = match step {
                Step::Move { on, toward, far } => (*on, toward, *far),
                Step::Turn { on, to } => {
                    turns.insert(*on, *to);
                    continue;
                }
                Step::Set { .. } => continue,
            };
            let tie = self.tie(links, x, on);
            let (least, most) = match tie {
                Tie::None => continue,
                Tie::Same if way.frame == toward.frame => share(far, way.dir, Heading::ROOM, toward.dir, Heading::ROOM),
                _ => share(far, way.dir, way.heading(self.pose_after(x, &turns).1), toward.dir, toward.heading(self.pose_after(on, &turns).1)),
            };
            let least = if along(tie) { least } else { least.min(0.0) };
            run = [(run[0] + least).max(0.0), (run[1] + most).max(0.0)];
            best = [best[0].max(run[0]), best[1].max(run[1])];
        }
        best
    }

    fn fixed(&self, links: &Links, on: Id, what: Hold, step: &Step) -> Ruling {
        let tie = self.tie(links, step.on(), on);
        match (step, what) {
            (Step::Set { on: x, what: w, .. }, Hold::Setting(h)) if *w == h && self.sets(*x, on) => No,
            (Step::Move { .. }, Hold::At) | (Step::Turn { .. }, Hold::Turn) if tie.surely() => No,
            // It may move alone on something that is fixed.
            (Step::Move { .. }, Hold::At) | (Step::Turn { .. }, Hold::Turn) if tie != Tie::None => Ask,
            // It swings with what carries it.
            (Step::Turn { .. }, Hold::At) if matches!(tie, Tie::Carried | Tie::Twin) => Ask,
            _ => NoLimit,
        }
    }

    /// One thing now, beside how it was when a limit was said.
    fn since(&self, links: &Links, limit: &Limit, id: Id, was: &Was) -> Since {
        let none = BTreeMap::new();
        let after = if let Rule::Blocked { after, .. } = &limit.rule { after } else { &none };
        let chain = self.chain(id);
        let (at, turn) = self.pose_after(id, after);
        let since = |count: u64| count > limit.stood.count;
        let turned = |t: &&&Thing| since(t.turned) && !after.contains_key(&t.id);
        // It was known then, and nobody knows it now: it was taken out and put back.
        let (moved, turned) = (
            chain.iter().any(|t| since(t.moved)) || chain.iter().skip(1).any(|t| turned(&t)) || was.at.is_some() && at.is_none(),
            chain.iter().any(|t| turned(&t)) || was.turn.is_some() && turn.is_none(),
        );
        // The same device under another name was moved last, so what is saved here may be out of date.
        let last = |id: Id| self.chain(id).iter().map(|t| t.moved.max(t.turned)).fold(limit.stood.count, u64::max);
        let doubted = |id: Id| self.chain(id).iter().any(|t| links.doubted.contains(&t.id));
        let twin = links.twins.iter().any(|(a, b)| chain.iter().any(|t| t.id == *a) && (doubted(*b) || last(*b) > last(id)));
        Since {
            // Found out later: nobody can say whether it stood there when the person spoke.
            learned: !moved && at.map(|f| f.value) != was.at.map(|f| f.value) || !turned && turn.map(|f| f.value) != was.turn.map(|f| f.value),
            doubt: twin || doubted(id),
            was_at: was.at.filter(|_| !(was.in_doubt && moved)),
            was_turn: was.turn.filter(|_| !(was.in_doubt && (turned || doubted(id)))),
            at,
            turn,
            moved,
            turned,
        }
    }

    /// What is in the way by this limit. Something that goes along with the thing never is, so then the limit counts
    /// for the thing alone.
    pub(crate) fn in_its_way(&self, limit: &Limit) -> Option<Id> {
        limit.in_the_way.filter(|id| self.thing(*id).is_some() && !self.stands(limit.on, *id).surely())
    }

    /// What stops a thing by this limit, as it is now: one wall for a direction, and one above and one below for a
    /// height.
    pub(crate) fn walls(&self, links: &Links, limit: &Limit) -> Vec<Wall> {
        let own = self.since(links, limit, limit.on, &limit.stood.on);
        let other = self.in_its_way(limit).map(|id| self.since(links, limit, id, &limit.stood.in_the_way));
        // How much farther away what is in the way is now. If it was turned, its front is somewhere else.
        let as_before = |o: &Since| o.was_turn.zip(o.turn).is_some_and(|(then, now)| same_turn(then.value, now.value));
        let away = |dir: V3, to: Heading| match &other {
            Some(o) if o.turned && !as_before(o) => None,
            Some(o) if o.moved => Some(gone(o.was_at?, o.at?, dir, to)),
            _ => Some(Span::exactly(0.0)),
        };
        let doubt = own.doubt || other.as_ref().is_some_and(|o| o.doubt || o.learned || o.turned);
        let moved = other.as_ref().is_some_and(|o| o.moved || o.turned);
        match &limit.rule {
            Rule::Blocked { toward, clear, .. } => {
                let to = toward.heading(own.was_turn);
                let clear = clear.fix().map_or(Span::exactly(NEAR), Span::of);
                let here = if own.moved { own.was_at.zip(own.at).map(|(then, now)| gone(then, now, toward.dir, to)) } else { Some(Span::exactly(0.0)) };
                let left = here.zip(away(toward.dir, to)).map(|(here, away)| clear.and(here.back()).and(away));
                vec![Wall { toward: toward.clone(), to, left, front: !own.turned, unsure: own.doubt, doubt: doubt || own.learned, changed: own.moved || own.turned || moved }]
            }
            Rule::Height { least, most } => {
                let end = |toward: Way, end: Option<f64>| {
                    let (up, end) = (toward.dir[2], end?);
                    let room = own.at.map(|at| Span::of(Fix { value: up * (end - at.value[2]), error: at.error, guess: at.guess }));
                    let left = room.zip(away(toward.dir, Heading::ROOM)).map(|(room, away)| room.and(away).and(Span::exactly(NEAR)));
                    Some(Wall { toward, to: Heading::ROOM, left, front: false, unsure: own.doubt, doubt, changed: moved })
                };
                end(Way::up(), *most).into_iter().chain(end(Way::down(), *least)).collect()
            }
            _ => vec![],
        }
    }

    /// The thing that a step moves or turns, for a limit. In a walk without trust nobody knows how exactly somebody
    /// turned something by hand, or what turned along with it.
    fn mover(&self, links: &Links, limit: &Limit, on: Id, turns: &BTreeMap<Id, Quat>, trust: bool) -> Mover {
        let sure = |id: Id| !self.chain(id).iter().any(|t| links.doubted.contains(&t.id)) && !turns.keys().any(|x| self.tie(links, *x, id) != Tie::None);
        let tie = self.tie(links, on, limit.on);
        let names = self.in_its_way(limit).map_or(Tie::None, |other| self.tie(links, on, other));
        Mover {
            on,
            tie,
            // What carries the thing stays where it is when the thing moves on it.
            names: if tie.surely() && names == Tie::Below { Tie::None } else { names },
            turn: if trust || sure(on) { self.pose_after(on, turns).1 } else { None },
        }
    }

    /// Follow the steps and add up how much closer the thing gets to a wall. Also how much that is at least.
    fn walk(&self, links: &Links, limit: &Limit, wall: &Wall, steps: &[Step], trust: bool) -> (Ruling, f64) {
        let chain: Vec<Id> = self.chain(limit.on).iter().map(|t| t.id).collect();
        let none = BTreeMap::new();
        let after = if let Rule::Blocked { after, .. } = &limit.rule { after } else { &none };
        // What surely changes the room between the two, and what each thing changes that perhaps takes one of them
        // along. It may take only one of them, so the two are never set off against each other.
        let (mut surely, mut perhaps) = ([0.0_f64; 2], BTreeMap::<(Id, bool), [f64; 2]>::new());
        let mut turns: BTreeMap<Id, Quat> = BTreeMap::new();
        let mut lost = !trust && wall.doubt;
        let (mut worst, mut last) = (NoLimit, None::<Mover>);
        for step in steps.iter().filter(|s| !matches!(s, Step::Set { .. })) {
            let on = step.on();
            let m = last.filter(|m| m.on == on).unwrap_or_else(|| self.mover(links, limit, on, &turns, trust));
            last = Some(m);
            let (way, far) = match step {
                Step::Move { toward, far, .. } => (toward, *far),
                Step::Turn { to, .. } => {
                    // It swings to a place that nobody knows, or the front of what is in the way does.
                    let swings = |tie: Tie| matches!(tie, Tie::Carried | Tie::Twin);
                    lost |= m.tie == Tie::Twin || m.names == Tie::Same || swings(m.names);
                    if swings(m.tie) || lost && (m.tie, m.names) != (Tie::None, Tie::None) {
                        worst = worst.max(Ask);
                    }
                    if turns.insert(on, *to) != Some(*to) {
                        last = None;
                    }
                    continue;
                }
                Step::Set { .. } => continue,
            };
            if m.tie.surely() && m.names.surely() {
                continue; // both go together
            }
            // The same steps have turned it as before the refused one.
            let alike = |ids: &[Id]| {
                ids.iter().all(|id| match (turns.get(id), after.get(id)) {
                    (None, None) => true,
                    (Some(a), Some(b)) => trust && same_turn(*a, *b),
                    _ => false,
                })
            };
            // Its own back is its own back, wherever that is.
            let same = m.tie == Tie::Same && way.frame == wall.toward.frame && wall.front && (trust || !wall.unsure) && alike(&chain);
            let (from, to) = if same { (Heading::ROOM, Heading::ROOM) } else { (way.heading(m.turn), wall.to) };
            let (least, most) = share(far, way.dir, from, wall.toward.dir, to);
            let mut closer = 0.0_f64;
            for (tie, itself, [least, most]) in [(m.tie, true, [least, most]), (m.names, false, [-most, -least])] {
                let gone = match tie {
                    Tie::None => continue,
                    tie if tie.surely() => &mut surely,
                    _ => perhaps.entry((on, itself)).or_default(),
                };
                *gone = [gone[0] + least, gone[1] + most];
                closer = closer.max(most);
            }
            if closer <= DUST {
                continue; // away from it, or along it
            }
            let (less, more) = perhaps.values().fold((0.0, 0.0), |(less, more), p| (less + p[0].min(0.0), more + p[1].max(0.0)));
            let says = match wall.left.filter(|_| !lost && alike(&chain[1..])) {
                Some(left) if surely[0] + less > left.most + DUST => No,
                Some(left) if left.sure && surely[1] + more <= left.least + DUST => NoLimit,
                _ => Ask,
            };
            // Neither of the two has to come along with this step.
            let only_perhaps = !m.tie.surely() && !m.names.surely();
            worst = worst.max(if only_perhaps { says.min(Ask) } else { says });
        }
        (worst, surely[0])
    }

    /// What follows when the person refuses one step of an idea. Never more than they said.
    pub fn refuse(&self, devices: &Registry, idea: &Idea, step: usize, said: &Said) -> Result<Settled, String> {
        self.check_idea(idea)?;
        let up_to_here = idea.steps.get(..step.saturating_add(1)).ok_or("That step is not in the idea.")?;
        let (step, before) = up_to_here.split_last().ok_or("That step is not in the idea.")?;
        let on = self.thing(step.on()).ok_or("That thing is not in this room.")?;
        let hold = match step {
            Step::Move { .. } => Hold::At,
            Step::Turn { .. } => Hold::Turn,
            Step::Set { what, .. } => Hold::Setting(*what),
        };
        // The turns that this step came after are known exactly, so a direction counts from there.
        let turned: BTreeMap<Id, Quat> = before.iter().filter_map(|s| if let Step::Turn { on, to } = s { Some((*on, *to)) } else { None }).collect();
        // As it was said, and as a direction of the room, because the thing may be turned later. With the way that the
        // steps before it go: nobody said no to those alone.
        let not_today = || -> Vec<Change> {
            let now = self.value_now(devices, step);
            let whole = |step: Step| match step {
                Step::Move { on, toward, far } => Step::Move { on, far: self.furthest(&Links::default(), up_to_here, on, &toward, Tie::surely)[0].max(far), toward },
                other => other,
            };
            [Some(step.clone()), self.in_room(step, &turned)].into_iter().flatten().map(|step| Change::NotToday { step: whole(step), now }).collect()
        };
        let (rule, because, in_the_way) = match said {
            Said::DontWant => return Ok(Settled { changes: not_today(), ask: None }),
            Said::No => return Ok(Settled { changes: not_today(), ask: Some("Is it not possible, or do you not want it?".into()) }),
            Said::Lock => {
                let mut thing = on.clone();
                thing.locks.insert(hold);
                return Ok(Settled { changes: vec![Change::Put { thing: Box::new(thing) }], ask: None });
            }
            Said::NotPossible { rule, because, in_the_way } => (rule, because, in_the_way),
        };
        let limit = |mut rule: Rule| {
            if let Rule::Blocked { after, .. } = &mut rule {
                after.clone_from(&turned);
            }
            Limit { in_the_way: *in_the_way, ..Limit::new(on.id, rule, because) }
        };
        // The limit as it would be saved, so with where the thing stands now.
        let links = Links::default();
        let saved = |limit: &Limit| -> Result<(Room, Limit), String> {
            let after = self.change(Who::Person, self.count(), Change::PutLimit { limit: limit.clone() }, 0)?;
            let saved = after.limits.iter().find(|l| l.id == limit.id).ok_or("That limit was not saved.")?.clone();
            Ok((after, saved))
        };
        let rules_it_out = |limit: &Limit| saved(limit).map(|(room, limit)| room.against(&links, &limit, up_to_here) == No);
        if let Some(rule) = rule {
            let fits = match (rule, step) {
                (Rule::Blocked { .. } | Rule::Height { .. }, Step::Move { .. }) => true,
                (Rule::Fixed { what }, _) => *what == hold,
                (Rule::Range { what, .. }, Step::Set { .. }) => Hold::Setting(*what) == hold,
                (Rule::NotThis { step: same }, _) => same.is(step),
                _ => false,
            };
            if !fits {
                return plain("That reason is about something else than this step.");
            }
            let limit = limit(rule.clone());
            let enough = rules_it_out(&limit)?;
            let mut changes = vec![Change::PutLimit { limit }];
            if enough {
                return Ok(Settled { changes, ask: None });
            }
            // They refused it all the same, so nobody offers it again before they have said why.
            changes.extend(not_today());
            return Ok(Settled { changes, ask: Some(format!("That leaves room for this idea. Why is it still not possible for {}?", on.name)) });
        }
        if let Step::Move { toward, .. } = step {
            let wall = |clear: Measure<f64>| limit(Rule::Blocked { toward: toward.clone(), clear, after: BTreeMap::new() });
            let guess = |far: f64| Measure::guess(far, None, Guess::WorkedOut);
            let no_room = Measure::unknown("Nobody said how far it is");
            // Nobody refused the steps before this one, so what they need of the room may be there.
            let (room, first) = saved(&wall(no_room.clone()))?;
            let used = room.walls(&links, &first).first().map_or(0.0, |w| room.walk(&links, &first, w, before, true).1);
            for clear in if used > NEAR { vec![guess(used)] } else { vec![no_room, guess(0.0)] } {
                let limit = wall(clear);
                if rules_it_out(&limit)? {
                    return Ok(Settled { changes: vec![Change::PutLimit { limit }], ask: None });
                }
            }
        }
        let limit = limit(Rule::NotThis { step: step.clone() });
        rules_it_out(&limit)?;
        let ask = match step {
            Step::Move { .. } => format!("How far can {} go that way?", on.name),
            Step::Turn { .. } => format!("Can {} be turned at all?", on.name),
            Step::Set { what, .. } if what.is_number() => format!("Which values of the {} work for {}?", what.plain(), on.name),
            Step::Set { what, .. } => format!("Does {} have no other {} at all?", on.name, what.plain()),
        };
        Ok(Settled { changes: vec![Change::PutLimit { limit }], ask: Some(ask) })
    }

    /// The same move as a direction of the room, if somebody knows which way the thing points after these turns.
    fn in_room(&self, step: &Step, turns: &BTreeMap<Id, Quat>) -> Option<Step> {
        let Step::Move { on, toward: Way { frame: Frame::Own, dir, words }, far } = step else { return None };
        let dir = Way::own(*dir, words).heading(self.pose_after(*on, turns).1).in_room(*dir)?;
        Some(Step::Move { on: *on, toward: Way { frame: Frame::Room, dir, words: words.clone() }, far: *far })
    }

    /// The value that the setting in this step has now, as the device itself says it.
    fn value_now(&self, devices: &Registry, step: &Step) -> Option<f64> {
        let Step::Set { on, what, .. } = step else { return None };
        let row = devices.row(self.thing(*on)?.device?)?;
        row.entries.iter().find_map(|e| match e.live.now.get(what)?.value {
            Setting::Number(n) => Some(n),
            _ => None,
        })
    }

    pub(crate) fn drop_step(&mut self, step: Step, now: Option<f64>) -> Result<(), String> {
        self.check_step(&step)?;
        if !self.dropped.0.contains(&(step.clone(), now)) {
            self.dropped.0.push((step, now));
        }
        Ok(())
    }

    /// Whether these steps do again what the person did not want today, or more of it.
    fn not_today(&self, links: &Links, steps: &[Step]) -> bool {
        self.dropped.0.iter().any(|(no, then)| match no {
            // A device under its other name is the same thing here.
            Step::Move { on, toward, far } => self.furthest(links, steps, *on, toward, |tie| tie.surely() || tie == Tie::Twin)[0] >= nearly(*far),
            // It was at 2 and nobody wanted 4, so nobody wants 5.
            Step::Set { on, what, to: Setting::Number(no) } if then.is_some_and(|then| then != *no) => steps.iter().any(|s| match (s, then) {
                (Step::Set { on: x, what: w, to: Setting::Number(n) }, Some(then)) if w == what && self.sets(*x, *on) => (n - then) / (no - then) >= 1.0 || w.same_number(*n, *no),
                _ => false,
            }),
            _ => self.refused(links, no, steps) == No,
        })
    }

    /// How far a thing can go in each of the six plain directions, up to `far`, in whole centimeters. Less than 2 cm
    /// is no offer.
    pub fn free(&self, devices: &Registry, who: Who, on: Id, far: f64) -> Vec<Free> {
        let ways = [Way::back(), Way::forward(), Way::left(), Way::right(), Way::up(), Way::down()];
        ways.into_iter()
            .map(|way| {
                let ask = |far: f64| self.judge(devices, who, &Idea { steps: vec![Step::Move { on, toward: way.clone(), far }], words: String::new() });
                let whole = ask(far);
                if whole.says == NoLimit {
                    return Free { way, far, verdict: whole };
                }
                // From 1 cm, which is no offer, up to what was asked for.
                let (mut yes, mut no) = (1, (far * 100.0).min(1e6).ceil() as u32);
                while no > yes + 1 {
                    let middle = (yes + no) / 2;
                    if ask(f64::from(middle) / 100.0).says == NoLimit { yes = middle } else { no = middle }
                }
                let best = f64::from(yes) / 100.0;
                match ask(best) {
                    verdict if yes > 1 && verdict.says == NoLimit => Free { way, far: best, verdict },
                    _ => Free { way, far: 0.0, verdict: whole },
                }
            })
            .collect()
    }
}

/// The thing that a step moves or turns. The same for every step on it, so it is looked up once.
#[derive(Clone, Copy)]
struct Mover {
    on: Id,
    /// How the step touches the thing of the limit.
    tie: Tie,
    /// How it touches what is in the way.
    names: Tie,
    turn: Option<Fix<Quat>>,
}

/// One thing now, beside how it was when a limit was said.
struct Since {
    at: Option<Fix<V3>>,
    turn: Option<Fix<Quat>>,
    was_at: Option<Fix<V3>>,
    was_turn: Option<Fix<Quat>>,
    moved: bool,
    turned: bool,
    learned: bool,
    doubt: bool,
}

/// Where a thing must not go on.
pub(crate) struct Wall {
    pub(crate) toward: Way,
    to: Heading,
    /// How far it can still go. None: nobody knows.
    pub(crate) left: Option<Span>,
    /// Its own back is still the one that was meant.
    pub(crate) front: bool,
    /// Somebody doubts where the thing itself stands or points.
    unsure: bool,
    /// The same, or about what is in the way.
    pub(crate) doubt: bool,
    /// One of the two was moved since the limit was said.
    pub(crate) changed: bool,
}

/// A length, at least and at most.
#[derive(Clone, Copy)]
pub(crate) struct Span {
    pub(crate) least: f64,
    pub(crate) most: f64,
    /// All of it was measured or typed with an error, so it can carry a yes.
    pub(crate) sure: bool,
}

impl Span {
    fn exactly(far: f64) -> Span {
        Span { least: far, most: far, sure: true }
    }
    fn of(f: Fix<f64>) -> Span {
        let e = f.error.unwrap_or(0.0);
        Span { least: f.value - e, most: f.value + e, sure: f.sure() }
    }
    fn and(self, more: Span) -> Span {
        Span { least: self.least + more.least, most: self.most + more.most, sure: self.sure && more.sure }
    }
    fn back(self) -> Span {
        Span { least: -self.most, most: -self.least, ..self }
    }
}

/// How far something has gone in one direction.
fn gone(then: Fix<V3>, now: Fix<V3>, dir: V3, to: Heading) -> Span {
    let way = g::sub(now.value, then.value);
    let far = g::length(way);
    let slack = now.error.unwrap_or(0.0) + then.error.unwrap_or(0.0);
    let (least, most) = if far > DUST { share(far, g::times(way, 1.0 / far), Heading::ROOM, dir, to) } else { (0.0, 0.0) };
    Span { least: least - slack, most: most + slack, sure: now.sure() && then.sure() }
}

/// Steps that the person did not want today, each with the value that its setting had then. They are never saved, so
/// they do not make two rooms different.
#[derive(Clone, Debug, Default)]
pub(crate) struct Dropped(Vec<(Step, Option<f64>)>);

impl PartialEq for Dropped {
    fn eq(&self, _: &Dropped) -> bool {
        true
    }
}
