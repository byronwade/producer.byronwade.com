//! One list of every device this PC knows. A device gets a random id and is found again by its provider and key.
use crate::{facts, fits, is_text, person_only, plain, Ability, Answer, Id, Kept, Mark, Ms, Source, What, Who, Word};
use serde::{Deserialize, Serialize, Serializer};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

/// A phone program needs up to 25 seconds to notice that a page has fallen silent. Until then a pairing that is gone
/// still seems to be here.
const SILENCE: Ms = 30_000;

// ---------------------------------------------------------------- from a provider

/// What a provider sees now.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub provider: String,
    pub when: Ms,
    pub end: End,
    pub seen: Vec<Seen>,
}

/// How the look ended. Only a complete look can call a device away.
#[derive(Clone, PartialEq, Debug)]
pub enum End {
    Failed(String),
    Partial,
    Complete,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Seen {
    pub key: Option<String>,
    pub key_is: KeyIs,
    /// The port or address, if the provider knows it.
    pub place: String,
    pub kind: DeviceKind,
    pub says: Says,
    pub live: Live,
}

/// What kind of key it is, and so when to expect a new one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyIs {
    Serial,
    Pairing,
    Port,
    Name,
    Address,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Camera,
    Microphone,
    Light,
    Controller,
    Sensor,
    Motor,
    Screen,
    Sound,
}

/// What the provider calls it.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Says {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
}

/// How it is right now. Never saved.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct Live {
    pub connection: Connection,
    pub health: Health,
    pub why: String,
    /// Battery, zoom or power, with who said so.
    pub now: BTreeMap<Word, Kept>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    Connected,
    /// Here, and a take or a test is using it.
    InUse,
    Away,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Good,
    Check,
    Problem,
    #[default]
    Unknown,
}

/// An OBS source, and the device that its settings name. Nobody has looked whether that device is there.
#[derive(Clone, PartialEq, Debug)]
pub struct Use {
    pub provider: String,
    pub source: String,
    pub device: Seen,
}

// ---------------------------------------------------------------- saved

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub key_is: KeyIs,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(default)]
    pub says: Says,
}

/// The box a device is plugged into, such as a capture card or a DMX controller, and which input.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Through {
    pub device: Id,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub input: String,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: Id,
    pub kind: DeviceKind,
    /// Typed by the person. Empty: use what the provider says.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// The person said that this is that device, seen again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<Id>,
    /// Somebody has already asked whether we know it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settled: bool,
    /// None: added by hand, so Studio cannot see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Through>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abilities: Vec<Ability>,
    /// When it came into the list.
    pub added: Ms,
    /// When it last came or went. None: nobody has seen it yet, so a scene or the person named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<Ms>,
}

/// "Is this Front phone again?"
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub new: Id,
    pub maybe: Vec<Id>,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    devices: Vec<Device>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    questions: Vec<Question>,
    /// Lights and the boxes that drive them. They are listed while Studio runs and never written, because
    /// docs/Scene-lighting.md promises that their identity and address are not saved.
    #[serde(skip)]
    visiting: Vec<Device>,
    #[serde(skip)]
    live: BTreeMap<Id, Live>,
    #[serde(skip)]
    uses: Vec<Use>,
    #[serde(skip)]
    recording: Vec<Id>,
}

// ---------------------------------------------------------------- for a screen, never saved

/// One device with every entry that was joined to it. Each entry keeps its own link, state and facts.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Row {
    pub id: Id,
    pub kind: DeviceKind,
    pub name: String,
    pub role: String,
    pub entries: Vec<Entry>,
    pub through: Option<Through>,
    /// The entry whose picture this is: its own, or that of the box it is plugged into.
    pub picture: Option<Id>,
    /// Open question: it could be one of these.
    pub maybe: Vec<Id>,
    /// One provider sees two of the joined entries at once, so they are two devices.
    pub twice: bool,
    /// Only its port or its address tells it from another one. If that goes to another device, no program can notice
    /// it, so the person should leave it there.
    pub stay_put: bool,
    /// The OBS sources that use it.
    pub sources: Vec<String>,
    /// False for lights until the person decides what may be saved.
    pub remembered: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Entry {
    pub id: Id,
    #[serde(serialize_with = "without_key")]
    pub link: Option<Link>,
    pub live: Live,
    pub abilities: Vec<Ability>,
}

/// A pairing, a serial number or an address is no business of a screen, so it never leaves this library as JSON.
fn without_key<S: Serializer>(link: &Option<Link>, to: S) -> Result<S::Ok, S::Error> {
    link.clone().map(|link| Link { key: None, place: String::new(), ..link }).serialize(to)
}

/// A control that a screen may show, and the entry to send it to.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Control {
    pub entry: Id,
    pub ability: Ability,
}

/// One line about a device, also for what nobody has looked at.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Line {
    pub what: What,
    pub part: String,
    pub mark: Mark,
    pub words: String,
    /// When it was said or measured. The screen writes the date.
    pub when: Option<Ms>,
}

impl DeviceKind {
    pub(crate) fn is_saved(self) -> bool {
        !matches!(self, DeviceKind::Light | DeviceKind::Controller)
    }

    fn gives_a_picture(self) -> bool {
        matches!(self, DeviceKind::Camera | DeviceKind::Screen)
    }

    fn plain(self) -> &'static str {
        match self {
            DeviceKind::Camera => "Camera",
            DeviceKind::Microphone => "Microphone",
            DeviceKind::Light => "Light",
            DeviceKind::Controller => "Controller",
            DeviceKind::Sensor => "Sensor",
            DeviceKind::Motor => "Motor",
            DeviceKind::Screen => "Screen",
            DeviceKind::Sound => "Sound",
        }
    }

    /// What everybody wants to know about this kind of device, so that a gap shows as "Not known".
    fn usual(self) -> &'static [Word] {
        use Word::*;
        match self {
            DeviceKind::Camera => &[Picture, Format, Focus, Exposure, Iso, WhiteBalance, Zoom, Torch, RecordedPicture, RecordedFormat, RecordedSound, Storage, Battery, Power],
            DeviceKind::Microphone => &[Gain, RecordedSound, Battery, Power],
            DeviceKind::Light => &[Level, ColorTemperature, Hue, Saturation, Channels, Power],
            DeviceKind::Controller => &[Channels, Power],
            DeviceKind::Sensor | DeviceKind::Motor => &[Battery, Power],
            DeviceKind::Screen => &[Picture],
            DeviceKind::Sound => &[],
        }
    }
}

impl Connection {
    fn is_here(self) -> bool {
        matches!(self, Connection::Connected | Connection::InUse)
    }

    /// The state of a device with several entries. It is away only when every one of them is.
    fn of(all: impl Iterator<Item = Connection>) -> Connection {
        let rank = |c: &Connection| match c {
            Connection::Away => 0,
            Connection::Unknown => 1,
            Connection::Connected => 2,
            Connection::InUse => 3,
        };
        all.max_by_key(rank).unwrap_or_default()
    }
}

impl Live {
    fn present(&self) -> bool {
        self.connection.is_here()
    }
}

impl Seen {
    /// Device names come from outside, so they are cut to one short line. A key is kept exactly or not at all.
    fn tidy(mut self) -> Seen {
        let line = |text: &str| text.chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().to_string();
        self.says = Says { name: line(&self.says.name), model: line(&self.says.model), role: line(&self.says.role) };
        self.place = line(&self.place);
        self.live.why = line(&self.live.why);
        self.live.now.retain(|word, kept| word.accepts(&kept.value).is_ok());
        self.key = self.key.filter(|k| !k.is_empty() && k.len() <= 1000 && !k.chars().any(char::is_control));
        self
    }
}

impl Registry {
    fn all(&self) -> impl Iterator<Item = &Device> {
        self.devices.iter().chain(&self.visiting)
    }

    fn entry(&self, id: Id) -> Option<&Device> {
        self.all().find(|d| d.id == id)
    }

    fn entry_mut(&mut self, id: Id) -> Result<&mut Device, String> {
        let found = self.devices.iter_mut().chain(&mut self.visiting).find(|d| d.id == id);
        found.ok_or_else(|| "Studio does not know this device any more.".into())
    }

    /// Follows *same*, so an old id keeps working.
    pub fn get(&self, id: Id) -> Option<&Device> {
        let mut at = self.entry(id)?;
        for _ in 0..=self.devices.len() + self.visiting.len() {
            match at.same_as {
                None => return Some(at),
                Some(next) => at = self.entry(next)?,
            }
        }
        None
    }

    fn head(&self, id: Id) -> Option<Id> {
        self.get(id).map(|d| d.id)
    }

    fn known_head(&self, id: Id) -> Result<Id, String> {
        self.head(id).ok_or_else(|| "Studio does not know this device any more.".into())
    }

    /// A device and everything joined to it, itself first.
    fn group(&self, head: Id) -> Vec<&Device> {
        let mut all: Vec<&Device> = self.all().filter(|d| self.head(d.id) == Some(head)).collect();
        all.sort_by_key(|d| d.id != head);
        all
    }

    fn present(&self, id: Id) -> bool {
        self.live.get(&id).is_some_and(Live::present)
    }

    /// How this provider knows a device. The microphone of a webcam is on another list.
    fn seen_by(&self, head: Id, provider: &str) -> Vec<(&Device, &Link)> {
        self.group(head).into_iter().filter_map(|d| Some((d, d.link.as_ref().filter(|l| l.provider == provider)?))).collect()
    }

    /// Every entry that this provider knows by this key. Two units can carry one serial number.
    fn with_key(&self, provider: &str, key: Option<&String>) -> Vec<(Id, &Link)> {
        let links = self.all().filter_map(|d| Some((d.id, d.link.as_ref()?)));
        links.filter(|(_, l)| l.provider == provider && l.key.as_ref() == key).collect()
    }

    /// The entry that this row belongs to. Without a key, or if two units carry it, only the place tells them apart.
    fn matches(&self, provider: &str, seen: &Seen, twin: bool) -> Option<Id> {
        let known = self.with_key(provider, seen.key.as_ref());
        let by_place = twin || seen.key.is_none() || known.len() > 1;
        known.iter().find(|(_, l)| !by_place || l.place == seen.place).map(|(id, _)| *id)
    }

    /// Update the entry that this row belongs to, or make a new one.
    fn take_in(&mut self, provider: &str, seen: Seen, twin: bool, when: Ms) -> Id {
        let present = seen.live.present();
        let id = match self.matches(provider, &seen, twin) {
            Some(id) => id,
            None => {
                let device = Device {
                    id: Id::new_v4(),
                    kind: seen.kind,
                    name: String::new(),
                    role: String::new(),
                    same_as: None,
                    settled: false,
                    link: None,
                    through: None,
                    abilities: vec![],
                    added: when,
                    last_seen: None,
                };
                let id = device.id;
                if device.kind.is_saved() { &mut self.devices } else { &mut self.visiting }.push(device);
                id
            }
        };
        let was = self.present(id);
        if let Ok(d) = self.entry_mut(id) {
            let before = d.link.take();
            let place = if seen.place.is_empty() { before.map_or_else(String::new, |l| l.place) } else { seen.place };
            d.link = Some(Link { provider: provider.into(), key: seen.key, key_is: seen.key_is, place, says: seen.says });
            // Written when it comes or goes, and not at every look.
            if was != present {
                d.last_seen = Some(when);
            }
        }
        self.live.insert(id, seen.live);
        id
    }

    /// Known devices of the same provider that this one could be: the same kind, in a state that allows it, and nothing
    /// speaks against it. Another serial number does, except for a device that is known only by its address: a phone has
    /// a number on the cable and an address through Wi-Fi, both at once.
    fn could_be(&self, id: Id, state: impl Fn(Connection) -> bool) -> Vec<Id> {
        let Some((device, mine)) = self.entry(id).and_then(|d| Some((d, d.link.as_ref()?))) else { return vec![] };
        if !device.kind.is_saved() {
            return vec![];
        }
        let another_number = |l: &Link| match mine.key_is {
            KeyIs::Address => false,
            KeyIs::Serial => l.key_is != KeyIs::Address && l.key != mine.key,
            _ => l.key_is == KeyIs::Serial,
        };
        let other_way = |l: &Link| matches!((mine.key_is, l.key_is), (KeyIs::Address, KeyIs::Serial) | (KeyIs::Serial, KeyIs::Address));
        // The model of a phone is what the person typed, and that changes with every update.
        let other_model = |l: &Link| mine.key_is != KeyIs::Pairing && !l.says.model.is_empty() && !mine.says.model.is_empty() && l.says.model != mine.says.model;
        let mut found = vec![];
        for head in self.all().filter(|d| d.same_as.is_none() && d.kind == device.kind) {
            let links = self.seen_by(head.id, &mine.provider);
            let now = Connection::of(links.iter().map(|(d, _)| self.live.get(&d.id).map_or(Connection::Unknown, |l| l.connection)));
            let another = self.head(id) == Some(head.id) || links.iter().any(|(_, l)| another_number(l) || other_model(l));
            if !links.is_empty() && (state(now) || links.iter().any(|(_, l)| other_way(l))) && !another {
                found.push(head.id);
            }
        }
        found
    }

    /// Ask whether a new device is one of those that were known `before` and are `gone`. When a phone pairs again, its
    /// old pairing can go a moment later, so its question stays open that long. One that goes later is another phone.
    fn ask_about(&mut self, new: Id, before: &[Id], gone: fn(Connection) -> bool, now: Ms) {
        let Some((added, link)) = self.entry(new).filter(|d| !d.settled).and_then(|d| Some((d.added, d.link.clone()?))) else { return };
        let (paired, end) = (link.key_is == KeyIs::Pairing, added.saturating_add(SILENCE));
        let in_time = |old: Id| self.seen_by(old, &link.provider).iter().all(|(d, _)| d.last_seen.is_none_or(|went| went <= end));
        let mut maybe = self.could_be(new, gone);
        maybe.retain(|m| before.contains(m) && (!paired || in_time(*m)));
        self.ask(new, maybe);
        if let Some(d) = self.entry_mut(new).ok().filter(|_| paired && now < end) {
            d.settled = false;
        }
    }

    /// Ask once. An empty list is no question, but it settles the matter.
    fn ask(&mut self, new: Id, maybe: Vec<Id>) {
        if let Ok(d) = self.entry_mut(new) {
            d.settled = true;
        }
        match self.questions.iter_mut().find(|q| q.new == new) {
            Some(open) => maybe.into_iter().for_each(|m| if !open.maybe.contains(&m) { open.maybe.push(m) }),
            None if maybe.is_empty() => {}
            None => self.questions.push(Question { new, maybe }),
        }
    }

    /// One program sees both of them, so they are two. A phone that has just come can be one that has just gone.
    fn are_two(&self, new: Id, old: Id, now: Ms) -> bool {
        let sure = |d: &Device, l: &Link| self.present(d.id) && (l.key_is != KeyIs::Pairing || d.last_seen.is_none_or(|came| now >= came.saturating_add(SILENCE)));
        let Some((d, mine)) = self.entry(new).and_then(|d| Some((d, d.link.as_ref()?))) else { return false };
        sure(d, mine) && self.seen_by(old, &mine.provider).into_iter().any(|(d, l)| sure(d, l))
    }

    /// Take in what a provider sees.
    pub fn look(&mut self, look: Look) -> Result<(), String> {
        let Look { provider, when, end, seen } = look;
        if !is_text(&provider) {
            return plain("A list of devices has to say who made it.");
        }
        let failed = match &end {
            End::Failed(why) => Some(why.clone()),
            _ => None,
        };
        let mut complete = end == End::Complete;
        let mut rows: Vec<Seen> = vec![];
        for row in seen.into_iter().filter(|_| failed.is_none()).map(Seen::tidy) {
            if row.key.is_none() && row.place.is_empty() {
                complete = false; // it cannot be told from the others
            } else if !rows.iter().any(|r| r.key == row.key && r.place == row.place) {
                rows.push(row);
            }
        }
        let before: Vec<Id> = self.all().filter(|d| d.link.as_ref().is_some_and(|l| l.provider == provider)).map(|d| d.id).collect();
        let twins: Vec<bool> = rows.iter().map(|r| r.key.is_some() && rows.iter().filter(|o| o.key == r.key).count() > 1).collect();
        let here: Vec<Id> = rows.into_iter().zip(twins).map(|(row, twin)| self.take_in(&provider, row, twin, when)).collect();

        let gone: Vec<Id> = self.all().filter(|d| d.link.as_ref().is_some_and(|l| l.provider == provider) && !here.contains(&d.id)).map(|d| d.id).collect();
        for id in gone {
            if complete && self.present(id) {
                self.entry_mut(id)?.last_seen = Some(when);
            }
            let connection = if complete { Connection::Away } else { Connection::Unknown };
            self.live.insert(id, Live { connection, why: failed.clone().unwrap_or_default(), ..Live::default() });
        }
        if before.is_empty() {
            // The first list of a program is taken as it is. Nothing in it can be an old device seen again.
            for id in &here {
                self.entry_mut(*id)?.settled = true;
            }
        } else if complete {
            self.questions_after(&before, &here, when);
        } else {
            here.into_iter().for_each(|id| self.ask_across(id));
        }
        Ok(())
    }

    /// After a complete look: ask about new devices, and drop questions that answered themselves.
    fn questions_after(&mut self, before: &[Id], listed: &[Id], now: Ms) {
        for id in listed {
            if self.present(*id) {
                self.ask_about(*id, before, |c| c == Connection::Away, now);
            }
        }
        // One that only a scene has named is not in the list. It could be one that is here, in another port.
        let named = |id: &&Id| self.entry(**id).is_some_and(|d| !d.settled && d.last_seen.is_none()) && !listed.contains(id);
        let named: Vec<Id> = before.iter().filter(named).copied().collect();
        for id in named {
            let maybe = self.could_be(id, Connection::is_here);
            if !maybe.is_empty() && !self.questions.iter().any(|q| q.new == id || q.maybe.contains(&id)) {
                self.ask(id, maybe);
            }
        }
        let mut questions = std::mem::take(&mut self.questions);
        questions.iter_mut().for_each(|q| q.maybe.retain(|old| !self.are_two(q.new, *old, now)));
        self.questions = questions;
        self.questions.retain(|q| !q.maybe.is_empty());
    }

    /// No list shows the phones that are reached by address, so the moment to ask about one is when it turns up there
    /// or on the cable. Two that one project uses side by side are two.
    fn ask_across(&mut self, id: Id) {
        let link = self.entry(id).filter(|d| !d.settled).and_then(|d| d.link.as_ref());
        if !link.is_some_and(|l| matches!(l.key_is, KeyIs::Address | KeyIs::Serial)) {
            return;
        }
        let mut maybe = self.could_be(id, |c| !c.is_here());
        let used: Vec<Id> = self.uses.iter().filter_map(|u| self.head(self.find(&u.provider, u.device.key.as_ref()?)?)).collect();
        if used.contains(&id) {
            maybe.retain(|m| !used.contains(m));
        }
        self.ask(id, maybe);
    }

    /// The person has just paired this phone or typed this address. Returns its id and which known devices it
    /// could be, to ask at once: "New, or one of these?"
    pub fn arrived(&mut self, provider: &str, seen: Seen, when: Ms) -> Result<(Id, Vec<Id>), String> {
        let seen = seen.tidy();
        if !is_text(provider) || seen.key.is_none() && seen.place.is_empty() {
            return plain("Without a pairing or an address Studio cannot find this device again.");
        }
        let before: Vec<Id> = self.all().map(|d| d.id).collect();
        let id = self.take_in(provider, seen, false, when);
        self.ask_about(id, &before, |c| !c.is_here(), when);
        let open = self.questions.iter().find(|q| q.new == id).map_or_else(Vec::new, |q| q.maybe.clone());
        Ok((id, open))
    }

    /// Which OBS sources use which device. A source is never a device of its own, but the device it names is in the
    /// list, also if nobody has seen it yet.
    pub fn uses(&mut self, uses: Vec<Use>, when: Ms) {
        self.uses = uses.into_iter().map(|u| Use { device: u.device.tidy(), ..u }).filter(|u| is_text(&u.provider) && u.device.key.is_some()).collect();
        let mut named = vec![];
        for Use { provider, device, .. } in self.uses.clone() {
            let known = device.key.as_ref().and_then(|k| self.find(&provider, k));
            named.push(known.unwrap_or_else(|| self.take_in(&provider, Seen { live: Live::default(), ..device }, false, when)));
        }
        named.into_iter().for_each(|id| self.ask_across(id));
    }

    /// The devices that Studio itself is recording. No list of OBS says that, so the app does: once when a take starts,
    /// and with nothing when it has ended. No look changes it, and it is never saved.
    pub fn recording(&mut self, devices: Vec<Id>) {
        self.recording = devices;
    }

    /// Add what somebody found out about one entry. A row replaces only a row with the same part, word and source.
    /// `now` is the clock of the app.
    pub fn learn(&mut self, who: Who, id: Id, mut rows: Vec<Ability>, now: Ms) -> Result<(), String> {
        for row in &mut rows {
            row.date(now, now);
            row.check()?;
            if row.known.when == 0 {
                return plain("When was that found out?");
            }
            match (who, row.known.by) {
                (Who::Person, Source::Person | Source::Maker | Source::Standard) => {}
                (Who::Person, _) => return plain("What you type is your word or what a document says, and not a measurement."),
                (Who::Program, Source::Person) => return plain("A program cannot speak for you."),
                (Who::Program, _) => {}
                (Who::Assistant, _) => return plain("The assistant cannot say what a device can do."),
            }
        }
        let head = self.known_head(id)?;
        let group: Vec<Id> = self.group(head).iter().map(|d| d.id).collect();
        for row in &rows {
            // What was said before has no later date than now, whatever it says.
            let about = |a: &&mut Ability| a.part == row.part && a.what == row.what;
            for device in self.devices.iter_mut().chain(&mut self.visiting).filter(|d| group.contains(&d.id)) {
                device.abilities.iter_mut().filter(about).for_each(|a| a.date(now, 0));
            }
        }
        let device = self.entry_mut(id)?;
        for row in rows {
            facts::add(&mut device.abilities, row);
        }
        Ok(())
    }

    /// Add a device that no provider can see, such as a camera behind a capture card.
    pub fn add(&mut self, who: Who, kind: DeviceKind, name: &str, role: &str, when: Ms) -> Result<Id, String> {
        person_only(who, "add a device by hand")?;
        let (name, role) = (name.trim(), role.trim());
        if !is_text(name) || !fits(role) {
            return plain("The device needs a name.");
        }
        let id = Id::new_v4();
        let device = Device {
            id,
            kind,
            name: name.into(),
            role: role.into(),
            same_as: None,
            settled: true,
            link: None,
            through: None,
            abilities: vec![],
            added: when,
            last_seen: None,
        };
        if kind.is_saved() { &mut self.devices } else { &mut self.visiting }.push(device);
        Ok(id)
    }

    pub fn rename(&mut self, who: Who, id: Id, name: &str, role: &str) -> Result<(), String> {
        person_only(who, "rename a device")?;
        let (name, role) = (name.trim(), role.trim());
        if !fits(name) || !fits(role) {
            return plain("That name is too long.");
        }
        let head = self.known_head(id)?;
        let device = self.entry_mut(head)?;
        (device.name, device.role) = (name.into(), role.into());
        Ok(())
    }

    /// `new` is `old`, seen again. Nothing is merged, so [`Registry::split`] can always take it back. Of a camera and
    /// a microphone the camera leads, whichever was named first.
    pub fn same(&mut self, who: Who, new: Id, old: Id) -> Result<(), String> {
        person_only(who, "join two devices")?;
        let old = self.known_head(old)?;
        let entry = self.entry(new).ok_or("Studio does not know this device any more.")?;
        if entry.same_as.is_some() || old == new {
            return plain("These are one device already.");
        }
        let kind = self.entry(old).map_or(entry.kind, |d| d.kind);
        if entry.kind.is_saved() != kind.is_saved() {
            return plain("A light cannot be the same device as a camera or a microphone.");
        }
        if self.behind(new).contains(&old) || self.behind(old).contains(&new) {
            return plain("One of these is plugged into the other, so they are two devices.");
        }
        let (joined, lead) = if entry.kind.gives_a_picture() && !kind.gives_a_picture() { (old, new) } else { (new, old) };
        self.entry_mut(new)?.settled = true;
        self.entry_mut(joined)?.same_as = Some(lead);
        self.questions.retain(|q| q.new != new);
        self.tidy_questions();
        Ok(())
    }

    /// It is another device. The question is not asked again.
    pub fn another(&mut self, who: Who, new: Id) -> Result<(), String> {
        person_only(who, "answer this question")?;
        self.entry_mut(new)?.settled = true;
        self.questions.retain(|q| q.new != new);
        Ok(())
    }

    /// Take back a *same*: this entry is a device of its own again. The entry that leads the row stays where it is.
    pub fn split(&mut self, who: Who, id: Id) -> Result<(), String> {
        person_only(who, "take two devices apart")?;
        let device = self.entry_mut(id)?;
        if device.same_as.take().is_none() {
            return plain("This device was not joined to another one.");
        }
        device.settled = true;
        Ok(())
    }

    /// Questions lead to whole devices, never to one that is asked about itself.
    fn tidy_questions(&mut self) {
        let mut questions = std::mem::take(&mut self.questions);
        for q in &mut questions {
            let mine = self.head(q.new);
            let mut heads: Vec<Id> = vec![];
            for head in q.maybe.iter().filter_map(|m| self.head(*m)) {
                if Some(head) != mine && !heads.contains(&head) {
                    heads.push(head);
                }
            }
            q.maybe = heads;
        }
        questions.retain(|q| !q.maybe.is_empty());
        self.questions = questions;
    }

    /// Say which box and input it is plugged into. One input holds one camera, so this also unplugs the last one.
    pub fn plug(&mut self, who: Who, id: Id, through: Option<Through>) -> Result<(), String> {
        person_only(who, "say what is plugged in where")?;
        let head = self.known_head(id)?;
        let kind = self.entry_mut(head)?.kind;
        if let Some(t) = &through {
            let boxed = self.known_head(t.device)?;
            if !fits(&t.input) {
                return plain("The name of that input is too long.");
            }
            if kind.is_saved() != self.entry(boxed).is_some_and(|d| d.kind.is_saved()) {
                return plain("A light goes through a light controller, and a camera goes through a capture card.");
            }
            if self.behind(boxed).contains(&head) {
                return plain("A device cannot be plugged into itself.");
            }
            if kind != DeviceKind::Light {
                let same = |d: &Device| d.kind != DeviceKind::Light && d.through.as_ref().is_some_and(|o| self.head(o.device) == Some(boxed) && o.input == t.input);
                let last: Vec<Id> = self.all().filter(|d| same(d)).map(|d| d.id).collect();
                for id in last {
                    self.entry_mut(id)?.through = None;
                }
            }
        }
        let group: Vec<Id> = self.group(head).iter().map(|d| d.id).collect();
        for id in group {
            self.entry_mut(id)?.through = None;
        }
        self.entry_mut(head)?.through = through;
        Ok(())
    }

    /// The boxes that this device is plugged into. Joined entries can each have a cable, and all of them count.
    fn boxes(&self, head: Id) -> Vec<Id> {
        self.group(head).iter().filter_map(|d| self.head(d.through.as_ref()?.device)).collect()
    }

    /// A box, and every box that it is plugged into itself.
    fn behind(&self, id: Id) -> Vec<Id> {
        let mut way = vec![id];
        let mut at = 0;
        while let Some(here) = way.get(at).copied() {
            for next in self.boxes(here) {
                if !way.contains(&next) {
                    way.push(next);
                }
            }
            at += 1;
        }
        way
    }

    /// Whether a take or a test is using it now, or the box that it is plugged into.
    pub fn in_use(&self, id: Id) -> bool {
        let busy = |d: &&Device| self.recording.contains(&d.id) || self.live.get(&d.id).is_some_and(|l| l.connection == Connection::InUse);
        self.head(id).is_some_and(|head| self.behind(head).into_iter().any(|id| self.group(id).iter().any(busy)))
    }

    fn cable(&self, head: Id) -> Option<Through> {
        self.group(head).iter().find_map(|d| d.through.clone())
    }

    /// This device has a new address. It stays the same entry.
    pub fn address(&mut self, who: Who, id: Id, address: &str) -> Result<(), String> {
        person_only(who, "change an address")?;
        let address = address.trim();
        // No user name, no password and no key, which can all be a part of an address.
        if !is_text(address) || address.chars().any(|c| c.is_whitespace() || "@?#".contains(c)) {
            return plain("That is not an address. Type it without a name, a password or a key.");
        }
        let link = self.entry_mut(id)?.link.clone().ok_or("Studio does not look for this device, so it has no address.")?;
        let taken = |d: &&Device| d.id != id && d.link.as_ref().is_some_and(|l| l.provider == link.provider && (l.place == address || l.key.as_deref() == Some(address)));
        if let Some(other) = self.all().find(taken) {
            let name = self.row(other.id).map_or_else(String::new, |r| r.name);
            return plain(format!("That address belongs to {name}."));
        }
        let device = self.entry_mut(id)?;
        if let Some(l) = &mut device.link {
            l.place = address.into();
            if l.key_is == KeyIs::Address && l.key.is_some() {
                l.key = Some(address.into());
            }
        }
        self.live.remove(&id);
        Ok(())
    }

    /// Forget a device with everything joined to it. Returns its links: a phone that is still paired comes back at
    /// the next look, unless the app also ends its pairing.
    pub fn forget(&mut self, who: Who, id: Id) -> Result<Vec<Link>, String> {
        person_only(who, "forget a device")?;
        let head = self.known_head(id)?;
        let group: Vec<Id> = self.group(head).iter().map(|d| d.id).collect();
        let links = self.group(head).iter().filter_map(|d| d.link.clone()).collect();
        for list in [&mut self.devices, &mut self.visiting] {
            list.retain(|d| !group.contains(&d.id));
            for d in list {
                d.through.take_if(|t| group.contains(&t.device));
            }
        }
        self.questions.retain(|q| !group.contains(&q.new));
        self.tidy_questions();
        self.live.retain(|id, _| !group.contains(id));
        Ok(links)
    }

    /// The entry itself, also when it was joined to another one.
    pub fn find(&self, provider: &str, key: &str) -> Option<Id> {
        self.all().find(|d| d.link.as_ref().is_some_and(|l| l.provider == provider && l.key.as_deref() == Some(key))).map(|d| d.id)
    }

    pub fn row(&self, id: Id) -> Option<Row> {
        let head = self.get(id)?;
        let group = self.group(head.id);
        let entries: Vec<Entry> = group
            .iter()
            .map(|d| Entry { id: d.id, link: d.link.clone(), live: self.live.get(&d.id).cloned().unwrap_or_default(), abilities: d.abilities.clone() })
            .collect();
        // What the person typed wins for good. Until then the entry that is here now speaks.
        let called = |typed: fn(&Device) -> &String, says: fn(&Says) -> &String| {
            let heard = |present: bool| entries.iter().filter(move |e| e.live.present() == present).filter_map(|e| e.link.as_ref().map(|l| says(&l.says)));
            group.iter().map(|d| typed(d)).chain(heard(true)).chain(heard(false)).find(|t| !t.is_empty()).cloned()
        };
        let through = self.cable(head.id);
        let boxed = through.as_ref().and_then(|t| self.head(t.device));
        let first = |group: &[&Device]| {
            let seen = group.iter().filter(|d| d.link.is_some() && d.kind.gives_a_picture());
            seen.max_by_key(|d| (self.present(d.id), d.id == head.id)).map(|d| d.id)
        };
        let of = |ids: &[&Device]| -> Vec<(String, String)> { ids.iter().filter_map(|d| d.link.as_ref()).filter_map(|l| Some((l.provider.clone(), l.key.clone()?))).collect() };
        let mut keys = of(&group);
        keys.extend(boxed.map_or_else(Vec::new, |b| of(&self.group(b))));
        let mut sources: Vec<String> = vec![];
        for u in self.uses.iter().filter(|u| keys.iter().any(|(p, k)| *p == u.provider && Some(k) == u.device.key.as_ref())) {
            if !sources.contains(&u.source) {
                sources.push(u.source.clone());
            }
        }
        // A phone can be on the cable and on Wi-Fi at once.
        let here: Vec<(&str, bool)> = entries.iter().filter(|e| e.live.present()).filter_map(|e| e.link.as_ref().map(|l| (l.provider.as_str(), l.key_is == KeyIs::Address))).collect();
        let look_alike = |l: &Link| {
            self.all().any(|d| {
                !group.iter().any(|g| g.id == d.id)
                    && d.kind == head.kind
                    && d.link.as_ref().is_some_and(|o| o.provider == l.provider && o.key_is == KeyIs::Port && o.says.name == l.says.name && o.says.model == l.says.model)
            })
        };
        Some(Row {
            id: head.id,
            kind: head.kind,
            name: called(|d| &d.name, |s| &s.name).unwrap_or_else(|| head.kind.plain().into()),
            role: called(|d| &d.role, |s| &s.role).unwrap_or_default(),
            picture: if !head.kind.gives_a_picture() { None } else { boxed.map_or_else(|| first(&group), |b| first(&self.group(b)).or(Some(b))) },
            maybe: self.questions.iter().filter(|q| self.head(q.new) == Some(head.id)).flat_map(|q| q.maybe.clone()).collect(),
            twice: here.iter().enumerate().any(|(n, p)| here[..n].contains(p)),
            stay_put: group.iter().filter_map(|d| d.link.as_ref()).any(|l| {
                let shared = l.key.is_some() && self.with_key(&l.provider, l.key.as_ref()).len() > 1;
                shared || l.key_is == KeyIs::Address || l.key_is == KeyIs::Port && look_alike(l)
            }),
            remembered: head.kind.is_saved(),
            sources,
            through,
            entries,
        })
    }

    pub fn list(&self) -> Vec<Row> {
        self.all().filter(|d| d.same_as.is_none()).filter_map(|d| self.row(d.id)).collect()
    }

    /// Only what goes into the file.
    pub(crate) fn same_file(&self, other: &Registry) -> bool {
        self.devices == other.devices && self.questions == other.questions
    }

    /// What another window has saved, with what only this window knows.
    pub(crate) fn with_memory_of(self, other: &Registry) -> Registry {
        Registry { visiting: other.visiting.clone(), live: other.live.clone(), uses: other.uses.clone(), recording: other.recording.clone(), ..self }
    }

    pub(crate) fn check_all(&self) -> Result<(), String> {
        let ids: BTreeSet<Id> = self.devices.iter().map(|d| d.id).collect();
        if ids.len() != self.devices.len() {
            return plain("Two devices have the same id.");
        }
        let mut links = BTreeSet::new();
        for d in &self.devices {
            if !d.kind.is_saved() {
                return plain("A light is not saved in the list of devices.");
            }
            let words = [&d.name, &d.role].into_iter().chain(d.link.iter().flat_map(|l| [&l.place, &l.says.name, &l.says.model, &l.says.role]));
            if !words.chain(d.through.iter().map(|t| &t.input)).all(|t| fits(t)) {
                return plain("A device has a name that is too long.");
            }
            if let Some(l) = &d.link {
                if !is_text(&l.provider) || l.key.is_none() && l.place.is_empty() {
                    return plain("A device has a link that leads nowhere.");
                }
                if !links.insert((&l.provider, &l.key, &l.place)) {
                    return plain("One device is in the list twice.");
                }
            }
            if d.same_as.is_some_and(|s| !ids.contains(&s)) || self.get(d.id).is_none() {
                return plain("A device was joined to one that is not there, or to itself.");
            }
            if d.through.as_ref().is_some_and(|t| !ids.contains(&t.device)) {
                return plain("A device is plugged into one that is not there.");
            }
            for (n, a) in d.abilities.iter().enumerate() {
                a.check()?;
                if d.abilities[..n].iter().any(|o| o.part == a.part && o.what == a.what && o.known.by == a.known.by) {
                    return plain("One source says two things about the same part of a device.");
                }
            }
        }
        for d in self.devices.iter().filter(|d| d.same_as.is_none()) {
            if self.behind(d.id).iter().any(|b| self.boxes(*b).contains(&d.id)) {
                return plain("A device is plugged into itself.");
            }
        }
        for q in &self.questions {
            if !ids.contains(&q.new) || q.maybe.is_empty() || q.maybe.iter().any(|m| !ids.contains(m) || *m == q.new) {
                return plain("A question is about a device that is not there.");
            }
        }
        Ok(())
    }
}

impl Row {
    pub fn connection(&self) -> Connection {
        Connection::of(self.entries.iter().map(|e| e.live.connection))
    }

    /// Everything said about one word of one part, best first. What was measured and what the person said count
    /// more than any document, and between those two the newer one counts.
    fn said(&self, part: &str, what: &What) -> Vec<(&Entry, &Ability)> {
        let mut all: Vec<(&Entry, &Ability)> = self.entries.iter().flat_map(|e| e.abilities.iter().map(move |a| (e, a))).filter(|(_, a)| a.part == part && a.what == *what).collect();
        all.sort_by_key(|(e, a)| (a.rank(), a.rank() > 0 && !e.live.present(), Reverse(a.known.when)));
        all
    }

    /// Each part and word that anybody has said something about, in the order they came.
    fn subjects(&self) -> Vec<(&str, &What)> {
        let mut all: Vec<(&str, &What)> = vec![];
        for a in self.entries.iter().flat_map(|e| &e.abilities) {
            if !all.contains(&(a.part.as_str(), &a.what)) {
                all.push((&a.part, &a.what));
            }
        }
        all
    }

    /// The controls a screen may show: a yes that Studio can set, on an entry that is connected now.
    pub fn controls(&self) -> Vec<Control> {
        let mut controls = vec![];
        for (part, what) in self.subjects() {
            let said = self.said(part, what);
            if said[0].1.answer != Answer::Yes {
                continue;
            }
            if let Some((entry, ability)) = said.iter().find(|(e, a)| e.live.present() && a.can_be_set()) {
                controls.push(Control { entry: entry.id, ability: (*ability).clone() });
            }
        }
        controls
    }

    /// The fact that counts for this part and word, or for the whole device if nobody speaks of the part.
    pub fn fact(&self, part: &str, what: Word) -> Option<(&Entry, &Ability)> {
        let of = |part| self.said(part, &What::Word(what)).first().copied();
        of(part).or_else(|| of(""))
    }

    /// Every fact about this device with its mark, and "Not known" for the usual ones that nobody has looked at.
    pub fn sheet(&self) -> Vec<Line> {
        let mut lines: Vec<Line> = vec![];
        for (part, what) in self.subjects() {
            let fact = self.said(part, what)[0].1;
            let when = Some(fact.known.when).filter(|when| *when > 0);
            lines.push(Line { what: what.clone(), part: part.into(), mark: fact.mark(), words: fact.plain(), when });
        }
        for (word, kept) in self.entries.iter().filter(|e| e.live.present()).flat_map(|e| &e.live.now) {
            let fact = Ability {
                what: What::Word(*word),
                part: String::new(),
                answer: Answer::Yes,
                value: Some(crate::Shape::Fact { value: kept.value.clone() }),
                set: None,
                known: kept.known.clone(),
            };
            lines.push(Line { what: fact.what.clone(), part: String::new(), mark: fact.mark(), words: format!("Now {}", fact.plain()), when: Some(kept.known.when) });
        }
        for word in self.kind.usual() {
            if !lines.iter().any(|l| l.what == What::Word(*word)) {
                lines.push(Line { what: What::Word(*word), part: String::new(), mark: Mark::Unknown, words: "Not known".into(), when: None });
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Few devices and many steps, so that rare states come up often.
    #[test]
    fn what_a_call_allows_can_always_be_saved() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut dice = |sides: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as usize % sides
        };
        let mut done = [0; 8];
        for _ in 0..4000 {
            let (mut list, mut now) = (Registry::default(), 1);
            for _ in 0..25 {
                now += dice(40_000) as Ms;
                let mut seen = |sides: usize| {
                    let (key_is, key, place) = match dice(sides) {
                        n @ 0..=2 => (KeyIs::Serial, "0000".to_string(), format!("usb {n}")),
                        n @ 3..=4 => (KeyIs::Address, format!("192.0.2.{n}"), format!("192.0.2.{n}")),
                        n => (KeyIs::Pairing, format!("pair {n}"), String::new()),
                    };
                    let connection = [Connection::Connected, Connection::Unknown][dice(2)];
                    Seen { key: Some(key), key_is, place, kind: DeviceKind::Camera, says: Says::default(), live: Live { connection, ..Live::default() } }
                };
                let some = [seen(7), seen(3), seen(7)];
                let ids: Vec<Id> = list.all().map(|d| d.id).chain([Id::nil()]).collect();
                let (a, b) = (ids[dice(ids.len())], ids[dice(ids.len())]);
                let (what, mut next) = (dice(done.len()), list.clone());
                let answer = match what {
                    0 | 1 => next.look(Look { provider: "one".into(), when: now, end: if what == 0 { End::Partial } else { End::Complete }, seen: some[dice(3)..].to_vec() }),
                    2 => next.arrived("one", some[0].clone(), now).map(|_| ()),
                    3 => next.same(Who::Person, a, b),
                    4 => next.plug(Who::Person, a, Some(Through { device: b, input: String::new() })),
                    5 => next.forget(Who::Person, a).map(|_| ()),
                    6 => next.split(Who::Person, a),
                    _ => next.address(Who::Person, a, &format!("192.0.2.{}", dice(6))),
                };
                if answer.is_ok() {
                    assert_eq!(next.check_all(), Ok(()), "{list:#?}\nand then {what} with {a}, {b} and {some:?}");
                    done[what] += 1;
                    list = next;
                }
            }
        }
        assert!(done.iter().all(|n| *n > 500), "{done:?}");
    }
}
