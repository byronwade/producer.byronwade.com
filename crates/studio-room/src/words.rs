//! The settings and facts Studio knows by name. Each has one unit, and the provider converts to it before it
//! hands anything over, so a limit of 5600 K can never be compared with a light that counts in mired.
use crate::{is_text, plain};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Percent,
    Kelvin,
    Degrees,
    Seconds,
    Iso,
    Times,
    Meters,
    Decibels,
    Bytes,
    Count,
    OnOff,
    Picture,
    Text,
}

impl Unit {
    pub fn plain(self) -> &'static str {
        match self {
            Unit::Percent => "%",
            Unit::Kelvin => "K",
            Unit::Degrees => "degrees",
            Unit::Seconds => "seconds",
            Unit::Iso => "ISO",
            Unit::Times => "times",
            Unit::Meters => "m",
            Unit::Decibels => "dB",
            Unit::Bytes => "bytes",
            Unit::Count => "pieces",
            Unit::OnOff | Unit::Picture | Unit::Text => "",
        }
    }
}

macro_rules! words {
    ($($name:ident $key:literal $plain:literal $unit:ident $low:literal $high:literal $modes:literal $set:literal;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "&'static str")]
        pub enum Word { $($name),* }

        impl Word {
            pub const ALL: &'static [Word] = &[$(Word::$name),*];

            fn row(self) -> (&'static str, &'static str, Unit, f64, f64, bool, bool) {
                match self { $(Word::$name => ($key, $plain, Unit::$unit, $low, $high, $modes, $set)),* }
            }
        }
    };
}

// The name in files, the name for people, the unit, the lowest and highest number that can be true, whether it can
// also be one of MODES, and whether it is a setting at all. The rest are facts, which nobody can set, limit or lock.
words! {
    Level "level" "level" Percent 0.0 100.0 false true;
    ColorTemperature "color_temperature" "color temperature" Kelvin 1000.0 40000.0 false true;
    Hue "hue" "hue" Degrees 0.0 360.0 false true;
    Saturation "saturation" "saturation" Percent 0.0 100.0 false true;
    Exposure "exposure" "exposure time" Seconds 0.000001 3600.0 true true;
    Iso "iso" "ISO" Iso 1.0 10000000.0 true true;
    Focus "focus" "focus" Meters 0.0 100000.0 true true;
    WhiteBalance "white_balance" "white balance" Kelvin 1000.0 40000.0 true true;
    Zoom "zoom" "zoom" Times 0.01 1000.0 false true;
    Torch "torch" "camera light" OnOff 0.0 0.0 false true;
    Gain "gain" "gain" Decibels -200.0 200.0 false true;
    Power "power" "power" OnOff 0.0 0.0 false true;
    Picture "picture" "picture size and rate" Picture 0.0 0.0 false true;
    Format "format" "recording format" Text 0.0 0.0 false true;
    RecordedPicture "recorded_picture" "recorded picture" Picture 0.0 0.0 false false;
    RecordedFormat "recorded_format" "recorded format" Text 0.0 0.0 false false;
    RecordedSound "recorded_sound" "recorded sound" Text 0.0 0.0 false false;
    Storage "storage" "storage" Bytes 0.0 1e18 false false;
    Battery "battery" "battery" Percent 0.0 100.0 false false;
    Channels "channels" "light channels" Count 0.0 1000000.0 false false;
}

/// What a camera setting can be instead of a number.
pub const MODES: [&str; 4] = ["auto", "manual", "once", "locked"];

/// One value of a word, always in that word's unit.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Setting {
    On(bool),
    Number(f64),
    Text(String),
    Picture(Picture),
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
}

impl Word {
    pub fn unit(self) -> Unit {
        self.row().2
    }

    /// The name for people.
    pub fn plain(self) -> &'static str {
        self.row().1
    }

    pub fn can_be_set(self) -> bool {
        self.row().6
    }

    pub fn is_number(self) -> bool {
        self.row().3 < self.row().4
    }

    /// Whether two numbers are one setting after a device has rounded them to its own steps: 8 bits for a level,
    /// whole mired for a color temperature.
    pub(crate) fn same_number(self, a: f64, b: f64) -> bool {
        let apart = match self.unit() {
            Unit::Percent => 0.25,
            Unit::Degrees => 1.0,
            Unit::Decibels => 0.1,
            _ => 0.005 * a.abs().max(b.abs()),
        };
        (a - b).abs() <= apart
    }

    /// Whether two values are one setting for somebody who refused one of them: a picture is the same one upright, and
    /// 59.94 is 60. None: one of them leaves something open, such as the frame rate or "auto".
    pub(crate) fn alike(self, a: &Setting, b: &Setting) -> Option<bool> {
        match (a, b) {
            (Setting::Number(a), Setting::Number(b)) if self == Word::Hue => {
                let apart = (a - b).rem_euclid(360.0);
                Some(apart.min(360.0 - apart) <= 1.0)
            }
            (Setting::Number(a), Setting::Number(b)) => Some(self.same_number(*a, *b)),
            (Setting::Number(_), Setting::Text(_)) | (Setting::Text(_), Setting::Number(_)) => None,
            (Setting::Picture(a), Setting::Picture(b)) => {
                let sides = |p: &Picture| (p.width.max(p.height), p.width.min(p.height));
                match (a.fps, b.fps) {
                    _ if sides(a) != sides(b) => Some(false),
                    (Some(a), Some(b)) => Some((a - b).abs() <= 0.002 * a.max(b)),
                    (None, None) => Some(true),
                    _ => None,
                }
            }
            _ => Some(a == b),
        }
    }

    /// What a camera chooses along with this once it may choose for itself: exposure time and ISO go together.
    pub(crate) fn along(self, to: &Setting) -> Option<Word> {
        match (self, to) {
            (Word::Exposure, Setting::Text(mode)) if mode == "auto" || mode == "once" => Some(Word::Iso),
            (Word::Iso, Setting::Text(mode)) if mode == "auto" || mode == "once" => Some(Word::Exposure),
            _ => None,
        }
    }

    /// Whether changing this ends the file that is being recorded, or makes it change its picture in the middle.
    pub(crate) fn ends_a_take(self) -> bool {
        matches!(self, Word::Power | Word::Picture | Word::Format)
    }

    /// Whether this can be a value of this word at all. It catches a provider that forgot to convert.
    pub fn accepts(self, value: &Setting) -> Result<(), String> {
        let (_, name, unit, low, high, modes, _) = self.row();
        let fits = match value {
            Setting::On(_) => unit == Unit::OnOff,
            Setting::Number(n) => self.is_number() && (low..=high).contains(n),
            Setting::Text(t) => modes && MODES.contains(&t.as_str()) || unit == Unit::Text && is_text(t),
            Setting::Picture(p) => {
                let side = 1..=100_000;
                unit == Unit::Picture && side.contains(&p.width) && side.contains(&p.height) && p.fps.is_none_or(|f| f > 0.0 && f <= 10_000.0)
            }
        };
        if fits {
            return Ok(());
        }
        plain(match unit {
            Unit::OnOff => format!("\"{value}\" cannot be the {name}. It is on or off."),
            Unit::Picture => format!("\"{value}\" cannot be the {name}."),
            Unit::Text => format!("\"{value}\" cannot be the {name}. It is a name."),
            _ => format!("\"{value}\" cannot be the {name}. Studio counts it in {}.", unit.plain()),
        })
    }
}

impl From<Word> for &'static str {
    fn from(w: Word) -> Self {
        w.row().0
    }
}

impl TryFrom<String> for Word {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        match Word::ALL.iter().find(|w| w.row().0 == text) {
            Some(w) => Ok(*w),
            None => plain(format!("Studio has no setting called \"{}\".", text.chars().take(60).collect::<String>())),
        }
    }
}

impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Setting::On(on) => f.write_str(if *on { "on" } else { "off" }),
            Setting::Number(n) => write!(f, "{}", (n * 1000.0).round() / 1000.0),
            Setting::Text(t) => f.write_str(t),
            Setting::Picture(p) => {
                write!(f, "{} × {}", p.width, p.height)?;
                p.fps.map_or(Ok(()), |fps| write!(f, " at {}", (fps * 10.0).round() / 10.0))
            }
        }
    }
}
