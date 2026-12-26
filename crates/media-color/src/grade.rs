//! The app's own grade, exactly as its preview and export compute it, and the values
//! that bring it closest to a wanted change.
use crate::{
    color::{clamp, luma, oklab, Rgb},
    solve::solve,
    Result,
};
use serde_json::{json, Map, Value};

pub const NAMES: [&str; 5] = ["exposure", "contrast", "temperature", "tint", "saturation"];
pub const LOW: [f64; 5] = [-2., -1., -1., -1., -1.];
pub const HIGH: [f64; 5] = [2., 1., 1., 1., 2.];
const LOOKS: [(&str, Rgb); 3] = [("neutral", [1., 1., 1.]), ("warm", [1., 0.97, 0.88]), ("cool", [0.9, 0.98, 1.])];

/// Five sliders, in the order of `NAMES`, and the app's built-in look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Grade {
    pub v: [f64; 5],
    look: usize,
}

impl Grade {
    pub fn new(v: [f64; 5]) -> Self {
        Grade { v, look: 0 }
    }

    fn parts(&self) -> (Rgb, f64, f64, f64) {
        let [exposure, contrast, temperature, tint, saturation] = self.v;
        let c = 1. + contrast;
        let look = LOOKS[self.look].1;
        let gain = [
            (1. + temperature.min(0.) * 0.3 - tint.max(0.) * 0.1) * look[0],
            (1. - tint.abs() * 0.25) * look[1],
            (1. - temperature.max(0.) * 0.3 + tint.min(0.) * 0.1) * look[2],
        ];
        (gain, c, 0.15 * exposure + 0.5 * (1. - c), 1. + saturation)
    }

    /// Before the picture's own limits cut it off.
    pub fn open(&self, x: Rgb) -> Rgb {
        let (gain, c, lift, s) = self.parts();
        let y = luma(x);
        std::array::from_fn(|i| gain[i] * (c * (y + s * (x[i] - y)) + lift))
    }

    pub fn apply(&self, x: Rgb) -> Rgb {
        clamp(self.open(x))
    }

    /// The color that this grade turns into `y`.
    pub fn undo(&self, y: Rgb) -> Rgb {
        let (gain, c, lift, s) = self.parts();
        let flat: Rgb = std::array::from_fn(|i| (y[i] / gain[i] - lift) / c.max(0.01));
        let l = luma(flat);
        flat.map(|v| l + (v - l) / s.max(0.01))
    }

    pub fn json(&self) -> Value {
        let mut m: Map<String, Value> = NAMES.iter().zip(self.v).map(|(k, v)| ((*k).into(), json!(v + 0.))).collect();
        m.insert("look".into(), json!(LOOKS[self.look].0));
        m.into()
    }

    pub fn parse(value: &Value) -> Result<Self> {
        Ok(Grade::default().with(&Manual::parse(value)?))
    }

    /// Values a person set win over the computed ones.
    pub fn with(mut self, manual: &Manual) -> Self {
        for (v, m) in self.v.iter_mut().zip(manual.v) {
            *v = m.unwrap_or(*v);
        }
        self.look = manual.look.unwrap_or(self.look);
        self
    }
}

/// The parts of a grade that a person set by hand.
#[derive(Clone, Copy, Default)]
pub struct Manual {
    v: [Option<f64>; 5],
    look: Option<usize>,
}

impl Manual {
    /// Values that are present, each checked against its range.
    pub fn parse(value: &Value) -> Result<Self> {
        let map = match value {
            Value::Null => return Ok(Manual::default()),
            Value::Object(m) => m,
            _ => return Err("Slider values must be a group of names and numbers".into()),
        };
        if let Some(k) = map.keys().find(|k| !NAMES.contains(&k.as_str()) && *k != "look") {
            return Err(format!("There is no slider called {k}"));
        }
        let mut out = Manual::default();
        for (i, name) in NAMES.iter().enumerate() {
            if map.get(*name).is_some_and(|v| !v.is_null()) {
                out.v[i] = Some(crate::number(value, name, 0., LOW[i], HIGH[i])?);
            }
        }
        if let Some(look) = map.get("look").filter(|l| !l.is_null()) {
            out.look = Some(LOOKS.iter().position(|l| look == l.0).ok_or("look must be neutral, warm or cool")?);
        }
        Ok(out)
    }

    pub fn names(&self) -> Vec<&'static str> {
        NAMES.into_iter().zip(self.v).filter(|m| m.1.is_some()).map(|m| m.0).chain(self.look.map(|_| "look")).collect()
    }
}

/// One color, what it should become, and how much it counts.
pub type Want = (Rgb, Rgb, f64);

/// Slider values, to the slider's own step, that come closest to every wanted color.
pub fn fit(wants: &[Want]) -> Grade {
    fit_above(wants, -0.9)
}

/// The same with a lower limit for saturation, since a file after the sliders cannot restore color they drain.
pub fn fit_above(wants: &[Want], dullest: f64) -> Grade {
    let total: f64 = wants.iter().map(|w| w.2).sum::<f64>().max(1e-9);
    let targets: Vec<(Rgb, Rgb, f64)> = wants.iter().map(|w| (w.0, oklab(clamp(w.1)), (w.2 / total).sqrt() * 100.)).collect();
    let miss = |p: &[f64], out: &mut Vec<f64>| {
        out.clear();
        let g = Grade::new(std::array::from_fn(|i| p[i]));
        for (x, want, w) in &targets {
            // A little of the open value keeps a slope where the picture is cut off.
            let y = g.open(*x);
            let cut = clamp(y);
            let got = oklab(cut);
            out.extend((0..3).map(|i| w * (got[i] - want[i])));
            out.push(w * 0.05 * (0..3).map(|i| (y[i] - cut[i]).abs()).sum::<f64>());
        }
        out.extend(p.iter().map(|v| v * 0.02));
    };
    let mut best: Option<(Vec<f64>, f64)> = None;
    // Temperature and tint each bend at zero, so every side is searched on its own.
    for side in 0..4 {
        let (mut low, mut high) = (LOW, HIGH);
        // Flat contrast and gray pictures cannot be undone, so an automatic fit stays off both.
        (low[1], low[4]) = (-0.8, dullest);
        for (bit, k) in [(1, 2), (2, 3)] {
            if side & bit == 0 { high[k] = 0. } else { low[k] = 0. }
        }
        let mid: Vec<f64> = (0..5).map(|k| if k == 2 || k == 3 { (low[k] + high[k]) * 0.1 } else { 0. }).collect();
        let found = solve(&mid, &low, &high, miss);
        if best.as_ref().is_none_or(|b| found.1 < b.1) {
            best = Some(found);
        }
    }
    let mut p = best.unwrap().0;
    let step = |v: f64| (v * 100.).round() / 100.;
    p.iter_mut().for_each(|v| *v = step(*v));
    let mut r = Vec::new();
    let mut score = |p: &[f64]| {
        miss(p, &mut r);
        r.iter().map(|x| x * x).sum::<f64>()
    };
    let mut now = score(&p);
    for _ in 0..4 {
        let before = now;
        for i in 0..5 {
            for d in [-0.01, 0.01] {
                let old = p[i];
                p[i] = step(old + d).clamp(if i == 4 { dullest } else { LOW[i] }, HIGH[i]);
                let new = score(&p);
                if new < now { now = new } else { p[i] = old }
            }
        }
        if now == before {
            break;
        }
    }
    Grade::new(std::array::from_fn(|i| p[i]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{decode, encode, mean_delta_e};

    fn colors() -> Vec<Rgb> {
        (0..64).map(|i| [i % 4, i / 4 % 4, i / 16].map(|k| [0.08, 0.3, 0.55, 0.8][k])).collect()
    }

    #[test]
    fn finds_its_own_values_again_and_undoes_them() {
        for v in [[0.4, 0.2, 0.3, -0.2, 0.3], [-0.5, -0.2, -0.6, 0.4, -0.3], [0.; 5]] {
            let g = Grade::new(v);
            let wants: Vec<Want> = colors().iter().map(|c| (*c, g.open(*c), 1.)).filter(|w| w.1 == clamp(w.1)).collect();
            let found = fit(&wants);
            let off = mean_delta_e(wants.iter().map(|w| (found.apply(w.0), w.1)));
            println!("{v:?} -> {:?} ({off:.3})", found.v);
            assert!(off < 0.4);
            assert!(colors().iter().all(|c| g.undo(g.open(*c)).iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-9)));
        }
    }

    /// What the five sliders can and cannot reach, whatever chooses them.
    #[test]
    fn reach_of_the_sliders() {
        for (name, gain) in [("warm", [0.7, 1., 1.6]), ("cool", [1.5, 1., 0.65]), ("green", [1.25, 0.8, 1.25]), ("magenta", [0.8, 1.25, 0.8]), ("one stop", [2.; 3]), ("two stops", [4.; 3])] {
            // Colors the camera recorded, and what they were before its error.
            let wants: Vec<Want> = colors().iter().map(|c| (std::array::from_fn(|i| encode(decode(c[i]) / gain[i])), *c, 1.)).filter(|w: &Want| w.0 == clamp(w.0)).collect();
            let g = fit(&wants);
            println!("{name}: {:?} from {:.2} to {:.2}", g.v, mean_delta_e(wants.iter().map(|w| (w.0, w.1))), mean_delta_e(wants.iter().map(|w| (g.apply(w.0), w.1))));
        }
    }
}
