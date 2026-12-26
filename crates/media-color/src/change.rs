//! The correction itself, worked out in linear light, and the .cube file that carries it.
use crate::{
    color::{clamp, decode, encode, luma, Rgb},
    Result,
};
use std::{fmt::Write as _, path::Path};

const MIDDLE: f64 = 0.46; // 18% gray, encoded
pub const SIZE: usize = 33;

/// Natural-log gains in linear light, then contrast around middle gray, black level and saturation.
#[derive(Clone, Copy, Debug, Default)]
pub struct Change {
    pub gain: Rgb,
    pub contrast: f64,
    pub black: f64,
    pub saturation: f64,
    /// How much of each other channel is added to red, green and blue. Grays do not change.
    /// Only a marked chart gives enough proof to use this.
    pub mix: [f64; 6],
}

#[derive(Clone, Copy)]
pub struct Parts {
    pub exposure: bool,
    pub white_balance: bool,
    pub contrast: bool,
    pub saturation: bool,
}

impl Change {
    pub fn from(p: &[f64]) -> Self {
        Change { gain: [p[0], p[1], p[2]], contrast: p[3], black: p[4], saturation: p[5], mix: std::array::from_fn(|i| p.get(6 + i).copied().unwrap_or(0.)) }
    }

    pub fn scaled(&self, k: f64) -> Self {
        Change { gain: self.gain.map(|g| g * k), contrast: self.contrast * k, black: self.black * k, saturation: self.saturation * k, mix: self.mix.map(|m| m * k) }
    }

    /// Overall brightness as a natural log, apart from any shift in color.
    fn level(&self) -> f64 {
        let [r, g, b] = self.gain.map(f64::exp);
        (0.2126 * r + 0.7152 * g + 0.0722 * b).ln()
    }

    pub fn stops(&self) -> f64 {
        self.level() / 2f64.ln()
    }

    /// Every part is solved together, since each hides the others. Then only what was asked for is kept.
    pub fn only(&self, use_: Parts) -> Self {
        let level = self.level();
        let on = |part: bool, v: f64| if part { v } else { 0. };
        Change {
            gain: self.gain.map(|g| on(use_.white_balance, g - level) + on(use_.exposure, level)),
            contrast: on(use_.contrast, self.contrast),
            black: on(use_.contrast, self.black),
            saturation: on(use_.saturation, self.saturation),
            mix: self.mix.map(|m| on(use_.white_balance && use_.saturation, m)),
        }
    }

    /// Without the highlight handling, so that a solver sees a smooth change.
    pub fn open(&self, x: Rgb) -> Rgb {
        let slope = self.contrast.exp();
        let v: Rgb = std::array::from_fn(|i| {
            let v = encode(decode(x[i]) * self.gain[i].exp()).max(0.);
            let v = if self.contrast == 0. { v } else { MIDDLE * (v / MIDDLE).powf(slope) };
            v + self.black * (1. - v)
        });
        let (y, s) = (luma(v), self.saturation.exp());
        let v = v.map(|c| y + s * (c - y));
        let m = &self.mix;
        std::array::from_fn(|i| {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            v[i] + m[i * 2] * (v[j] - v[i]) + m[i * 2 + 1] * (v[k] - v[i])
        })
    }

    pub fn apply(&self, x: Rgb) -> Rgb {
        let (mut v, top) = (self.open(x), self.open([1.; 3]));
        for i in 0..3 {
            // Bend the last tenth so that raised highlights reach white without a hard edge.
            let (t, m) = ((v[i] - 0.9) / 0.1, (top[i] - 0.9) / 0.1);
            if m > 1. && t > 0. {
                v[i] = 0.9 + 0.1 * t / (1. + t * (1. - 1. / m));
            }
        }
        // Light that was blown out has no color left to correct. Keep it white.
        let lowest = x[0].min(x[1]).min(x[2]);
        let spread = self.gain.iter().fold(f64::MIN, |a, b| a.max(*b)) - self.gain.iter().fold(f64::MAX, |a, b| a.min(*b));
        let blown = ((lowest - 0.95) / 0.04).clamp(0., 1.) * (spread * 5.).min(1.);
        let high = v[0].max(v[1]).max(v[2]);
        clamp(v.map(|c| c + blown * (high - c)))
    }
}

/// A table of colors, as in a .cube file, with red changing fastest.
pub struct Cube {
    size: usize,
    list: Vec<Rgb>,
}

impl Cube {
    pub fn new(f: impl Fn(Rgb) -> Rgb) -> Self {
        let at = |i: usize| i as f64 / (SIZE - 1) as f64;
        Cube { size: SIZE, list: (0..SIZE * SIZE * SIZE).map(|i| clamp(f([at(i % SIZE), at(i / SIZE % SIZE), at(i / SIZE / SIZE)]))).collect() }
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bad = || "This shot's color file cannot be read. Use a 3D .cube file with 2 to 129 points and the usual 0 to 1 range.".to_string();
        if std::fs::metadata(path).map_err(|_| "This shot's color file cannot be found".to_string())?.len() > 200 << 20 {
            return Err(bad());
        }
        let text = std::fs::read_to_string(path).map_err(|_| bad())?;
        let (mut size, mut list) = (0, Vec::new());
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("TITLE")) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let same = |want: f64| words[1..].iter().all(|w| w.parse() == Ok(want));
            match words[0] {
                "LUT_3D_SIZE" => size = words.get(1).and_then(|w| w.parse().ok()).filter(|n| (2..=129).contains(n)).ok_or_else(bad)?,
                "DOMAIN_MIN" if same(0.) => {}
                "DOMAIN_MAX" if same(1.) => {}
                _ => {
                    let v: Vec<f64> = words.iter().filter_map(|w| w.parse().ok()).filter(|v: &f64| v.is_finite()).collect();
                    list.push(<Rgb>::try_from(v).ok().filter(|_| words.len() == 3).ok_or_else(bad)?);
                }
            }
        }
        if size == 0 || list.len() != size * size * size { Err(bad()) } else { Ok(Cube { size, list }) }
    }

    /// Straight lines between the points, as the app plays the file.
    pub fn at(&self, c: Rgb) -> Rgb {
        let n = self.size;
        let p = clamp(c).map(|v| v * (n - 1) as f64);
        let low = p.map(|v| (v as usize).min(n - 2));
        let mut out = [0.; 3];
        for corner in 0..8 {
            let up = [corner & 1, corner >> 1 & 1, corner >> 2];
            let w: f64 = (0..3).map(|i| { let t = p[i] - low[i] as f64; if up[i] == 1 { t } else { 1. - t } }).product();
            let v = self.list[((low[2] + up[2]) * n + low[1] + up[1]) * n + low[0] + up[0]];
            (0..3).for_each(|i| out[i] += w * v[i]);
        }
        out
    }

    pub fn save(&self, path: &Path, title: &str) -> Result<()> {
        let mut text = format!("TITLE \"{title}\"\nLUT_3D_SIZE {}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n", self.size);
        for [r, g, b] in &self.list {
            writeln!(text, "{r:.6} {g:.6} {b:.6}").unwrap();
        }
        use std::io::Write as _;
        std::fs::File::create_new(path).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("Cannot save the color file: {e}"))
    }
}
