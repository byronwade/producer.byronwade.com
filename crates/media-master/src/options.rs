//! Settings that masters, review copies and measurements share.
use crate::{color::{self, Color, Tone, Viewing}, number, source::Source, Result};
use serde_json::Value;

pub fn only_keys(config: &Value, allowed: &[&str]) -> Result<()> {
    let map = config.as_object().ok_or("Settings must be a JSON object")?;
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("Unknown setting: {k}. Use {}", allowed.join(", "))),
        None => Ok(()),
    }
}

pub fn text<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match &config[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => Err(format!("{key} must be text")),
    }
}

pub fn yes(config: &Value, key: &str, default: bool) -> Result<bool> {
    match &config[key] {
        Value::Null => Ok(default),
        Value::Bool(b) => Ok(*b),
        _ => Err(format!("{key} must be true or false")),
    }
}

/// A number with no default. A wrong type is an error here too.
pub fn maybe(config: &Value, key: &str, low: f64, high: f64) -> Result<Option<f64>> {
    (!config[key].is_null()).then(|| number(config, key, low, low, high)).transpose()
}

/// Half the machine unless asked, so Studio stays responsive.
pub fn threads(config: &Value) -> Result<usize> {
    let half = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(2));
    Ok(number(config, "threads", half.min(16) as f64, 1., 64.)? as usize)
}

/// How light is carried from the source to the target.
pub struct Look {
    pub viewing: Viewing,
    /// Where highlights must end, when the target or the user sets a limit.
    pub limit: Option<f64>,
    pub knee: f64,
    pub soft: bool,
    pub known_peak: Option<f64>,
}

pub const KEYS: [&str; 10] =
    ["source_color", "source_range", "sdr_white", "hlg_peak", "max_nits", "knee", "highlights", "out_of_range_color", "source_peak", "threads"];

impl Look {
    pub fn new(config: &Value, source: &Source, target: Color) -> Result<Look> {
        let viewing = Viewing {
            sdr_white: number(config, "sdr_white", 203., 80., 480.)?,
            hlg_peak: number(config, "hlg_peak", 1000., 400., 2000.)?,
        };
        let asked = maybe(config, "max_nits", 100., 10000.)?;
        let known_peak = maybe(config, "source_peak", 100., 10000.)?;
        let mut knee = number(config, "knee", 0.5, 0.1, 0.95)?;
        match text(config, "highlights")? {
            None | Some("roll-off") => {}
            Some("clip") => knee = 1.,
            Some(_) => return Err("highlights must be roll-off or clip".into()),
        }
        let soft = match text(config, "out_of_range_color")? {
            None | Some("soft") => true,
            Some("clip") => false,
            Some(_) => return Err("out_of_range_color must be soft or clip".into()),
        };
        if asked.is_some() && !target.hdr() {
            return Err("max_nits only applies to HDR masters. Use sdr_white to place white in a standard master.".into());
        }
        // An untouched HLG picture keeps its own top. Everything else must fit the display it is made for.
        let same = source.color.curve == target.curve;
        let limit = match target.curve {
            _ if !source.color.hdr() => asked,
            color::Curve::Pq => asked,
            color::Curve::Hlg if same => asked,
            color::Curve::Hlg => Some(asked.unwrap_or(viewing.hlg_peak).min(viewing.hlg_peak)),
            _ => Some(viewing.sdr_white),
        };
        Ok(Look { viewing, limit, knee, soft, known_peak })
    }

    pub fn tone(&self, source_peak: f64) -> Option<Tone> {
        self.limit.map(|peak| Tone { peak, source_peak, knee: self.knee }).filter(|t| t.source_peak > t.peak)
    }
}
