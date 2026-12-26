//! The one clock of a film. Bars become seconds here and nowhere else, so picture and sound cannot disagree.
use crate::Result;
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    /// The bar this tempo starts at, counted from 0.
    pub bar: f64,
    pub bpm: f64,
    pub beats: f64,
    pub second: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tempo(pub Vec<Span>);

impl Tempo {
    /// A number of beats per minute, or a list of changes such as {"bar": 9, "bpm": 120, "beats": 4}.
    pub fn read(value: &Value) -> Result<Tempo> {
        let list = match value {
            Value::Null => vec![json!({ "bpm": 100 })],
            Value::Array(list) if !list.is_empty() && list.len() <= 32 => list.clone(),
            Value::Number(n) => vec![json!({ "bpm": n })],
            _ => return Err("The tempo must be a number of beats per minute, or a list of tempo changes".into()),
        };
        let mut spans: Vec<Span> = Vec::new();
        for item in &list {
            crate::plan::only(item, "A tempo change", &["bar", "bpm", "beats"])?;
            let bar = media_core::number(item, "bar", 1., 1., 2000.)? - 1.;
            let bpm = media_core::number(item, "bpm", 0., 40., 220.).map_err(|_| "Each tempo needs a bpm between 40 and 220".to_string())?;
            if bpm == 0. {
                return Err("Each tempo needs a bpm between 40 and 220".into());
            }
            let beats = media_core::number(item, "beats", 4., 2., 7.)?;
            if bar.fract() != 0. || beats.fract() != 0. {
                return Err("Tempo changes start on a whole bar and have a whole number of beats".into());
            }
            let second = match spans.last() {
                None if bar != 0. => return Err("The first tempo must start at bar 1".into()),
                None => 0.,
                Some(p) if bar <= p.bar => return Err("Put tempo changes in order".into()),
                Some(p) => p.second + (bar - p.bar) * p.beats * 60. / p.bpm,
            };
            spans.push(Span { bar, bpm, beats, second });
        }
        Ok(Tempo(spans))
    }

    fn at(&self, bar: f64) -> &Span {
        self.0.iter().rev().find(|s| bar >= s.bar - 1e-9).unwrap_or(&self.0[0])
    }

    pub fn seconds(&self, bar: f64) -> f64 {
        let s = self.at(bar);
        s.second + (bar - s.bar) * s.beats * 60. / s.bpm
    }

    pub fn beats_in(&self, bar: f64) -> f64 {
        self.at(bar).beats
    }

    /// Every beat from the start up to `bar`, in seconds, and whether it opens a bar.
    pub fn beats(&self, end: f64) -> Vec<(f64, bool)> {
        let mut out = Vec::new();
        let mut bar = 0.;
        while bar < end - 1e-9 {
            let n = self.beats_in(bar);
            for b in 0..n as usize {
                let at = bar + b as f64 / n;
                if at < end - 1e-9 {
                    out.push((self.seconds(at), b == 0));
                }
            }
            bar += 1.;
        }
        out
    }

    pub fn json(&self) -> Value {
        self.0.iter().map(|s| json!({ "bar": s.bar + 1., "bpm": s.bpm, "beats": s.beats })).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_become_seconds_across_a_tempo_change() {
        let t = Tempo::read(&json!([{ "bpm": 120 }, { "bar": 5, "bpm": 60, "beats": 3 }])).unwrap();
        assert_eq!(t.seconds(4.), 8.);
        assert_eq!(t.seconds(5.), 11.);
        assert_eq!(t.seconds(5.5), 12.5);
        let beats = t.beats(6.);
        assert_eq!(beats.len(), 16 + 6);
        assert_eq!(beats[16], (8., true));
        assert!((beats[17].0 - 9.).abs() < 1e-9 && !beats[17].1);
    }

    #[test]
    fn odd_tempos_are_refused() {
        for bad in [json!(20), json!("fast"), json!([]), json!([{ "bar": 2, "bpm": 100 }]), json!([{ "bpm": 100, "swing": 1 }]), json!([{ "bpm": 100 }, { "bar": 1, "bpm": 90 }])] {
            assert!(Tempo::read(&bad).is_err(), "{bad}");
        }
    }
}
