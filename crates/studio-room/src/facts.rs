//! What a device can really do, and who says so.
use crate::{fits, is_text, plain, Ms, Setting, Unit, Word};
use serde::{Deserialize, Serialize};

/// Who said it. The file saves this and never the mark, so a claim cannot turn into a measurement.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Studio looked into a recorded file.
    File,
    /// Studio counted frames as they arrived.
    Frames,
    Meter,
    Maker,
    Standard,
    /// The device itself, when asked.
    Device,
    Driver,
    Browser,
    Person,
    Nobody,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Measured,
    Documented,
    Unknown,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Known {
    pub by: Source,
    /// "Camera test", or the page of the manual. A document always has a name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// 0: nobody knows any more.
    pub when: Ms,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub report: String,
}

/// A word Studio knows, or one that only the device knows. The second kind can be shown and nothing else.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum What {
    Word(Word),
    Other(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    No,
    Unknown,
}

/// What can answer after Studio has set something.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// Nothing answers, as with plain DMX.
    Never,
    /// The same program repeats the value.
    Echo,
    /// The device is asked again.
    Device,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Range {
        min: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
    },
    /// Listed by somebody, not tried.
    Choices { list: Vec<Setting> },
    Tried { list: Vec<Tried> },
    Switch {},
    Fact { value: Setting },
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tried {
    pub asked: Setting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub got: Option<Setting>,
    /// None: it was not tried, or nobody could count it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub works: Option<bool>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub when: Ms,
}

/// One fact about one part of a device. No row means that nobody looked.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ability {
    pub what: What,
    /// "back camera" or "zone 3". Empty means the whole device.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub part: String,
    pub answer: Answer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Shape>,
    /// None: Studio cannot set it today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<Reply>,
    pub known: Known,
}

/// A value and who said it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    pub value: Setting,
    pub known: Known,
}

/// What happened after a provider set something. The sending stays in the provider.
#[derive(Clone, PartialEq, Debug)]
pub enum Outcome {
    Sent,
    /// The value that came back.
    Reads(Setting),
    /// The value found in a file, in frames or on a meter.
    Seen(Setting),
    Refused(String),
    Silent,
}

/// What the control shows after that.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Shown {
    pub value: Option<Setting>,
    pub mark: Mark,
    pub words: String,
}

impl Source {
    pub fn mark(self) -> Mark {
        match self {
            Source::File | Source::Frames | Source::Meter => Mark::Measured,
            Source::Nobody => Mark::Unknown,
            _ => Mark::Documented,
        }
    }

    fn plain(self) -> &'static str {
        match self {
            Source::File => "Measured in a recorded file",
            Source::Frames => "Measured by counting frames",
            Source::Meter => "Measured with a meter",
            Source::Maker => "The maker says so. Not checked yet",
            Source::Standard => "The standard says so. Not checked yet",
            Source::Device => "The device says so. Not checked yet",
            Source::Driver => "The driver says so. Not checked yet",
            Source::Browser => "The browser says so. Not checked yet",
            Source::Person => "You said so",
            Source::Nobody => "Nobody has looked",
        }
    }
}

impl Ability {
    pub fn mark(&self) -> Mark {
        if self.answer == Answer::Unknown {
            return Mark::Unknown;
        }
        self.known.by.mark()
    }

    /// The known word, if it is one.
    pub fn word(&self) -> Option<Word> {
        match self.what {
            What::Word(w) => Some(w),
            What::Other(_) => None,
        }
    }

    /// Whether this row can carry a control. The link must be there now too, which only a [`crate::Row`] can say.
    pub fn can_be_set(&self) -> bool {
        self.answer == Answer::Yes && self.set.is_some() && self.word().is_some_and(Word::can_be_set)
    }

    /// How much this row counts beside others about the same thing. What was seen and what the person says come
    /// first, then who can see the device, then paper.
    pub(crate) fn rank(&self) -> u8 {
        match self.known.by {
            _ if self.answer == Answer::Unknown => 3,
            Source::File | Source::Frames | Source::Meter | Source::Person => 0,
            Source::Device | Source::Driver | Source::Browser => 1,
            _ => 2,
        }
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        let name = match &self.what {
            What::Word(w) => w.plain(),
            // In a file, both would look the same.
            What::Other(t) if Word::try_from(t.clone()).is_ok() => return plain(format!("\"{t}\" is a word of Studio, with a unit of its own.")),
            What::Other(t) if is_text(t) => t,
            What::Other(_) => return plain("A setting needs a name."),
        };
        if !fits(&self.part) || !fits(&self.known.name) || !fits(&self.known.report) {
            return plain(format!("What was said about the {name} is too long."));
        }
        if self.known.by == Source::Nobody && self.answer != Answer::Unknown {
            return plain(format!("Somebody has to say so before the {name} is a yes or a no."));
        }
        if matches!(self.known.by, Source::Maker | Source::Standard) && !is_text(&self.known.name) {
            return plain(format!("Which document says that about the {name}, and on which page?"));
        }
        if self.set.is_some() && !self.can_be_set() {
            return plain(format!("The {name} cannot be set."));
        }
        let good = |value: &Setting| match (self.word(), value) {
            (Some(w), _) => w.accepts(value),
            (None, Setting::Number(n)) if !n.is_finite() => plain(format!("The {name} is not a number.")),
            (None, Setting::Text(t)) if !fits(t) => plain(format!("The {name} is too long.")),
            _ => Ok(()),
        };
        match &self.value {
            None => Ok(()),
            Some(Shape::Range { min, max, step }) => {
                good(&Setting::Number(*min))?;
                good(&Setting::Number(*max))?;
                if min > max || step.is_some_and(|s| s.is_nan() || s <= 0.0 || s.is_infinite()) {
                    return plain(format!("The {name} has no range from {min} to {max}."));
                }
                Ok(())
            }
            Some(Shape::Switch {}) => match self.word() {
                Some(w) if w.unit() != Unit::OnOff => plain(format!("The {name} is not on or off.")),
                _ => Ok(()),
            },
            Some(Shape::Fact { .. }) if self.word() == Some(Word::Battery) => plain("How full a battery is changes all the time, so it is never saved."),
            Some(Shape::Fact { value }) => good(value),
            Some(Shape::Choices { list }) => list.iter().try_for_each(good),
            Some(Shape::Tried { list }) => list.iter().try_for_each(|t| {
                if !fits(&t.why) {
                    return plain(format!("The reason for the {name} is too long."));
                }
                good(&t.asked)?;
                t.got.as_ref().map_or(Ok(()), good)
            }),
        }
    }

    /// Nothing was said later than now. A later date comes from a clock that was wrong, so it is replaced.
    pub(crate) fn date(&mut self, now: Ms, instead: Ms) {
        let tries = match &mut self.value {
            Some(Shape::Tried { list }) => list.as_mut_slice(),
            _ => &mut [],
        };
        for when in tries.iter_mut().map(|t| &mut t.when).chain([&mut self.known.when]).filter(|when| **when > now) {
            *when = instead;
        }
    }

    /// One line for people.
    pub(crate) fn plain(&self) -> String {
        let said = if self.known.name.is_empty() { String::new() } else { format!(" ({})", self.known.name) };
        let list = |values: Vec<&Setting>| values.iter().map(|v| self.show(v)).collect::<Vec<_>>().join(", ");
        let value = match (self.answer, &self.value) {
            (Answer::Unknown, _) if self.known.name.is_empty() => return "Not known".into(),
            (Answer::Unknown, _) => return format!("Not known. {}", self.known.name),
            (Answer::No, _) => "No".into(),
            (_, None) => "Yes".into(),
            (_, Some(Shape::Range { min, max, .. })) => format!("{} to {}", Setting::Number(*min), self.show(&Setting::Number(*max))),
            (_, Some(Shape::Switch {})) => "On or off".into(),
            (_, Some(Shape::Fact { value })) => self.show(value),
            (_, Some(Shape::Choices { list: all })) => format!("Listed: {}", list(all.iter().collect())),
            (_, Some(Shape::Tried { list: all })) => {
                let of = |works| list(all.iter().filter(|t| t.works == works).map(|t| &t.asked).collect());
                let parts = [("Works", of(Some(true))), ("Tried and does not", of(Some(false))), ("No result", of(None))];
                parts.iter().filter(|p| !p.1.is_empty()).map(|(what, which)| format!("{what}: {which}")).collect::<Vec<_>>().join(". ")
            }
        };
        format!("{}. {}{said}", value.trim_end_matches('.'), self.known.by.plain())
    }

    fn show(&self, value: &Setting) -> String {
        match (self.word().map(Word::unit), value) {
            (Some(Unit::Bytes), Setting::Number(n)) => format!("{:.1} GB", n / 1e9),
            (Some(unit), Setting::Number(_)) if !matches!(unit, Unit::Count | Unit::Iso) => format!("{value} {}", unit.plain()),
            _ => value.to_string(),
        }
    }
}

impl Tried {
    /// What a list of tries says as a whole.
    pub(crate) fn answer(list: &[Tried]) -> Answer {
        if list.iter().any(|t| t.works == Some(true) || t.got.is_some()) {
            Answer::Yes
        } else if !list.is_empty() && list.iter().all(|t| t.works == Some(false)) {
            Answer::No
        } else {
            Answer::Unknown
        }
    }
}

/// Add one row to what is known about a device. It replaces only a row with the same part, word and source, and
/// never with something older. Tries are kept one by one, so a test that stopped early takes nothing away.
pub(crate) fn add(rows: &mut Vec<Ability>, mut new: Ability) {
    let same = |r: &Ability| r.part == new.part && r.what == new.what && r.known.by == new.known.by;
    let Some(old) = rows.iter_mut().find(|r| same(r)) else {
        rows.push(new);
        return;
    };
    let newer = new.known.when >= old.known.when;
    if let (Some(Shape::Tried { list: before }), Some(Shape::Tried { list: now })) = (&old.value, &mut new.value) {
        let mut all = before.clone();
        for t in now.drain(..) {
            match all.iter_mut().find(|o| o.asked == t.asked) {
                None => all.push(t),
                // Any result counts more than none, and between two results the newer one counts.
                Some(o) if (t.works.is_some(), t.when) >= (o.works.is_some(), o.when) => *o = t,
                Some(_) => {}
            }
        }
        *now = all;
        let answer = Tried::answer(now);
        if newer {
            old.known = new.known;
            old.set = new.set;
        }
        old.answer = if answer == Answer::Unknown && newer { new.answer } else { answer };
        old.value = new.value;
    } else if newer {
        *old = new;
    }
}

impl Outcome {
    pub fn shown(&self, asked: &Setting, reply: Reply, last: Option<&Kept>) -> Shown {
        let show = |value: Option<&Setting>, mark, words: String| Shown { value: value.cloned(), mark, words };
        match self {
            Outcome::Sent if reply == Reply::Never => show(Some(asked), Mark::Unknown, "Sent. This device cannot answer.".into()),
            Outcome::Sent => show(Some(asked), Mark::Unknown, "Sent. No answer yet.".into()),
            Outcome::Reads(v) if v != asked => show(Some(v), Mark::Documented, format!("It is at {v}, not at {asked}.")),
            Outcome::Reads(v) if reply == Reply::Echo => show(Some(v), Mark::Documented, format!("The program repeats {v}. Not checked.")),
            Outcome::Reads(v) => show(Some(v), Mark::Documented, format!("The device says {v}.")),
            Outcome::Seen(v) => show(Some(v), Mark::Measured, format!("Measured: {v}.")),
            Outcome::Refused(why) => {
                let mark = last.map_or(Mark::Unknown, |k| k.known.by.mark());
                show(last.map(|k| &k.value), mark, format!("Not changed. {why}"))
            }
            Outcome::Silent => show(None, Mark::Unknown, "Not known. Check the device.".into()),
        }
    }
}
