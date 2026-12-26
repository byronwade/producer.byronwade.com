//! Color math. Everything passes through light on the display, in nits (cd/m2).
//! Standard range follows BT.1886 (gamma 2.4), PQ follows ST 2084, HLG follows BT.2100.

type Matrix = [[f64; 3]; 3];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Curve {
    Bt1886,
    Srgb,
    Pq,
    Hlg,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color {
    pub name: &'static str,
    /// Red, green and blue, as CIE x and y. White is always D65.
    pub primaries: [[f64; 2]; 3],
    pub curve: Curve,
    /// Red and blue weights of luma.
    pub luma: [f64; 2],
    /// FFmpeg's names for the primaries, the curve and the matrix.
    pub tags: [&'static str; 3],
}

pub const P709: [[f64; 2]; 3] = [[0.64, 0.33], [0.3, 0.6], [0.15, 0.06]];
pub const P3: [[f64; 2]; 3] = [[0.68, 0.32], [0.265, 0.69], [0.15, 0.06]];
pub const P2020: [[f64; 2]; 3] = [[0.708, 0.292], [0.17, 0.797], [0.131, 0.046]];
const P525: [[f64; 2]; 3] = [[0.63, 0.34], [0.31, 0.595], [0.155, 0.07]];
const P625: [[f64; 2]; 3] = [[0.64, 0.33], [0.29, 0.6], [0.15, 0.06]];
pub const D65: [f64; 2] = [0.3127, 0.329];
const L709: [f64; 2] = [0.2126, 0.0722];
const L2020: [f64; 2] = [0.2627, 0.0593];
const L601: [f64; 2] = [0.299, 0.114];

const fn color(name: &'static str, primaries: [[f64; 2]; 3], curve: Curve, luma: [f64; 2], tags: [&'static str; 3]) -> Color {
    Color { name, primaries, curve, luma, tags }
}

/// The first six can be written. The rest are only read.
pub const COLORS: [Color; 9] = [
    color("bt709", P709, Curve::Bt1886, L709, ["bt709", "bt709", "bt709"]),
    color("display-p3", P3, Curve::Srgb, L709, ["smpte432", "iec61966-2-1", "bt709"]),
    color("bt2020-sdr", P2020, Curve::Bt1886, L2020, ["bt2020", "bt2020-10", "bt2020nc"]),
    color("bt2020-pq", P2020, Curve::Pq, L2020, ["bt2020", "smpte2084", "bt2020nc"]),
    color("bt2020-hlg", P2020, Curve::Hlg, L2020, ["bt2020", "arib-std-b67", "bt2020nc"]),
    color("p3-d65-pq", P3, Curve::Pq, L2020, ["smpte432", "smpte2084", "bt2020nc"]),
    color("srgb", P709, Curve::Srgb, L709, ["bt709", "iec61966-2-1", "bt709"]),
    color("bt601-525", P525, Curve::Bt1886, L601, ["smpte170m", "smpte170m", "smpte170m"]),
    color("bt601-625", P625, Curve::Bt1886, L601, ["bt470bg", "bt709", "bt470bg"]),
];
pub const WRITABLE: usize = 6;

pub fn find(name: &str) -> Option<Color> {
    COLORS.into_iter().find(|c| c.name == name)
}

impl Color {
    pub fn hdr(&self) -> bool {
        matches!(self.curve, Curve::Pq | Curve::Hlg)
    }
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|i| a[r][i] * b[i][c]).sum()))
}

fn invert(m: &Matrix) -> Matrix {
    let cofactor = |r: usize, c: usize| {
        let (a, b, x, y) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        m[a][x] * m[b][y] - m[a][y] * m[b][x]
    };
    let det: f64 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
    std::array::from_fn(|r| std::array::from_fn(|c| cofactor(c, r) / det))
}

/// Linear RGB to CIE XYZ, with white at Y = 1.
pub fn to_xyz(primaries: &[[f64; 2]; 3]) -> Matrix {
    let column = |[x, y]: [f64; 2]| [x / y, 1., (1. - x - y) / y];
    let p = primaries.map(column);
    let base: Matrix = std::array::from_fn(|r| std::array::from_fn(|c| p[c][r]));
    let (inverse, white) = (invert(&base), column(D65));
    let gain: [f64; 3] = std::array::from_fn(|r| (0..3).map(|i| inverse[r][i] * white[i]).sum());
    std::array::from_fn(|r| std::array::from_fn(|c| base[r][c] * gain[c]))
}

pub fn between(from: &[[f64; 2]; 3], to: &[[f64; 2]; 3]) -> Matrix {
    if from == to {
        return [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    }
    multiply(&invert(&to_xyz(to)), &to_xyz(from))
}

const M1: f64 = 2610. / 16384.;
const M2: f64 = 2523. / 4096. * 128.;
const C1: f64 = 3424. / 4096.;
const C2: f64 = 2413. / 4096. * 32.;
const C3: f64 = 2392. / 4096. * 32.;
const HLG_A: f64 = 0.17883277;
const HLG_B: f64 = 0.28466892;
const HLG_C: f64 = 0.55991073;

/// Signal to light. PQ gives light over 10,000 nits, HLG gives scene light, the others light over white.
pub fn decode(curve: Curve, s: f64) -> f64 {
    let s = s.max(0.);
    match curve {
        Curve::Bt1886 => s.powf(2.4),
        Curve::Srgb if s <= 0.04045 => s / 12.92,
        Curve::Srgb => ((s + 0.055) / 1.055).powf(2.4),
        Curve::Pq => {
            let p = s.min(1.).powf(1. / M2);
            ((p - C1).max(0.) / (C2 - C3 * p)).powf(1. / M1)
        }
        Curve::Hlg if s <= 0.5 => s * s / 3.,
        Curve::Hlg => (((s - HLG_C) / HLG_A).exp() + HLG_B) / 12.,
    }
}

pub fn encode(curve: Curve, x: f64) -> f64 {
    let x = x.max(0.);
    match curve {
        Curve::Bt1886 => x.powf(1. / 2.4),
        Curve::Srgb if x <= 0.0031308 => x * 12.92,
        Curve::Srgb => 1.055 * x.powf(1. / 2.4) - 0.055,
        Curve::Pq => {
            let p = x.min(1.).powf(M1);
            ((C1 + C2 * p) / (1. + C3 * p)).powf(M2)
        }
        Curve::Hlg if x <= 1. / 12. => (3. * x).sqrt(),
        Curve::Hlg => HLG_A * (12. * x - HLG_B).ln() + HLG_C,
    }
}

/// Values at even steps of the signal, from 0 to 1.125 so whites above 100% survive.
struct Steps(Vec<f32>);
const STEPS: f32 = 16384.;

impl Steps {
    fn new(f: impl Fn(f64) -> f64) -> Steps {
        Steps((0..=18433).map(|i| f(i as f64 / STEPS as f64) as f32).collect())
    }
    #[inline(always)]
    fn at(&self, s: f32) -> f32 {
        let p = (s * STEPS).clamp(0., 18431.99);
        let i = p as usize;
        self.0[i] + (self.0[i + 1] - self.0[i]) * (p - i as f32)
    }
}

/// Values at 256 steps in every doubling from 2^-40 to 8, read straight from the bits of the number.
/// That keeps the same relative accuracy in deep shadow as in highlights.
struct Doublings {
    values: Vec<f32>,
    zero: f32,
}
const FIRST: u32 = (127 - 40) << 23;
const LAST: u32 = (127 + 3) << 23;

impl Doublings {
    fn new(f: impl Fn(f64) -> f64) -> Doublings {
        let values = (0..=(LAST - FIRST) >> 15).map(|i| f(f32::from_bits(FIRST + (i << 15)) as f64) as f32).collect();
        Doublings { values, zero: f(0.) as f32 }
    }
    #[inline(always)]
    fn at(&self, x: f32) -> f32 {
        if x < f32::from_bits(FIRST) {
            return self.zero;
        }
        let bits = x.to_bits().min(LAST - 1) - FIRST;
        let (i, rest) = ((bits >> 15) as usize, (bits & 0x7fff) as f32 / 32768.);
        self.values[i] + (self.values[i + 1] - self.values[i]) * rest
    }
}

/// How three 16-bit samples of a frame hold a pixel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Samples {
    /// Luma and two color differences, in video range.
    Video,
    /// The same in full range.
    Full,
    /// Green, blue, red in full range.
    Rgb,
}

/// How bright highlights are brought under a lower peak.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tone {
    /// The brightest light the target can show, in nits.
    pub peak: f64,
    /// The brightest light in the source.
    pub source_peak: f64,
    /// Everything below this share of the peak is left exactly alone.
    pub knee: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Viewing {
    /// What 100% white in standard range means beside HDR. BT.2408 says 203 nits.
    pub sdr_white: f64,
    /// The peak of the HLG display.
    pub hlg_peak: f64,
}

impl Viewing {
    fn hlg_gamma(&self) -> f64 {
        1.2 + 0.42 * (self.hlg_peak / 1000.).log10()
    }
    /// Nits at a linear value of 1.
    fn unit(&self, curve: Curve) -> f64 {
        match curve {
            Curve::Pq => 10000.,
            Curve::Hlg => self.hlg_peak,
            _ => self.sdr_white,
        }
    }
}

/// One conversion with its tables ready. Shared between threads.
pub struct Convert {
    samples: Samples,
    from_luma: [f32; 4],
    decode: Steps,
    /// HLG only: the display gain for a scene luminance.
    system: Option<Doublings>,
    matrix: Option<[[f32; 3]; 3]>,
    soft: bool,
    /// Standard range targets have a fixed top.
    white: Option<f32>,
    tone: Option<[f32; 4]>,
    encode: Doublings,
    unsystem: Option<Doublings>,
    unit: f32,
    to_luma: [f32; 2],
    weights: [f32; 3],
    from_weights: [f32; 3],
}

/// Above the knee, light follows ln(1 + bend t) / bend. It leaves the knee with no kink, reaches the top
/// exactly at the source peak `t = top`, and gives each doubling of light a similar step.
fn shoulder(top: f64) -> f64 {
    let mut bend = 30f64;
    for _ in 0..200 {
        bend = (1. + bend * top).ln();
    }
    bend.max(1e-3)
}

fn weights(primaries: &[[f64; 2]; 3]) -> [f32; 3] {
    to_xyz(primaries)[1].map(|v| v as f32)
}

impl Convert {
    pub fn new(from: Color, samples: Samples, to: Color, viewing: Viewing, tone: Option<Tone>, soft: bool) -> Convert {
        let (unit_in, unit_out) = (viewing.unit(from.curve), viewing.unit(to.curve));
        let gamma = viewing.hlg_gamma();
        let hlg = |c: Color| c.curve == Curve::Hlg;
        let [kr, kb] = from.luma;
        let kg = 1. - kr - kb;
        let scale = if hlg(from) { 1. } else { unit_in };
        Convert {
            samples,
            from_luma: [2. * (1. - kr), 2. * kb * (1. - kb) / kg, 2. * kr * (1. - kr) / kg, 2. * (1. - kb)].map(|v| v as f32),
            decode: Steps::new(|s| decode(from.curve, s) * scale),
            system: hlg(from).then(|| Doublings::new(|y| unit_in * y.powf(gamma - 1.))),
            matrix: (from.primaries != to.primaries)
                .then(|| between(&from.primaries, &to.primaries).map(|r| r.map(|v| v as f32))),
            soft,
            white: (!to.hdr()).then_some(unit_out as f32),
            tone: tone.filter(|t| t.source_peak > t.peak).map(|t| {
                // A knee at the very top is a plain clip.
                let over = if t.knee < 1. { 1. / (1. - t.knee) } else { 0. };
                [t.peak, t.knee, over, shoulder((t.source_peak / t.peak - t.knee) * over)].map(|v| v as f32)
            }),
            encode: Doublings::new(|x| encode(to.curve, x)),
            // Black has no luminance to divide by, and its result is zero either way.
            unsystem: hlg(to).then(|| Doublings::new(|y| if y > 0. { y.powf((1. - gamma) / gamma) } else { 0. })),
            unit: 1. / unit_out as f32,
            to_luma: to.luma.map(|v| v as f32),
            weights: weights(&to.primaries),
            from_weights: weights(&from.primaries),
        }
    }

    /// The light a pixel makes, in its own primaries and in nits.
    #[inline(always)]
    fn read(&self, p: [u16; 3]) -> [f32; 3] {
        let [a, b, c] = p.map(|v| v as f32);
        let signal = if self.samples == Samples::Rgb {
            [c / 65535., a / 65535., b / 65535.]
        } else {
            let (y, u, v) = if self.samples == Samples::Video {
                ((a - 4096.) / 56064., (b - 32768.) / 57344., (c - 32768.) / 57344.)
            } else {
                (a / 65535., (b - 32768.) / 65535., (c - 32768.) / 65535.)
            };
            let k = &self.from_luma;
            [y + k[0] * v, y - k[1] * u - k[2] * v, y + k[3] * u]
        };
        let light = signal.map(|s| self.decode.at(s));
        match &self.system {
            Some(gain) => {
                let g = gain.at(dot(self.from_weights, light));
                light.map(|v| v * g)
            }
            None => light,
        }
    }

    /// The light the target will make, in its own primaries and in nits.
    #[inline(always)]
    pub fn light(&self, p: [u16; 3]) -> [f32; 3] {
        let mut c = self.read(p);
        if let Some(m) = &self.matrix {
            let before = c[0].max(c[1]).max(c[2]);
            c = [dot(m[0], c), dot(m[1], c), dot(m[2], c)];
            if self.soft {
                let gray = dot(self.weights, c);
                // A color the target cannot make is moved toward gray of the same brightness, only as far as needed.
                let low = c[0].min(c[1]).min(c[2]);
                if low < 0. {
                    let t = if gray > low { (gray / (gray - low)).max(0.) } else { 0. };
                    c = c.map(|v| gray + (v - gray) * t);
                }
                if let (Some(white), None) = (self.white, self.tone.as_ref()) {
                    let (top, high) = (white.max(before), c[0].max(c[1]).max(c[2]));
                    if high > top && gray < top {
                        let t = (top - gray) / (high - gray);
                        c = c.map(|v| gray + (v - gray) * t);
                    }
                }
            }
            c = c.map(|v| v.max(0.));
        }
        if let Some([peak, knee, over, bend]) = self.tone {
            // One factor for all three channels keeps the hue.
            let m = c[0].max(c[1]).max(c[2]) / peak;
            if m > knee {
                let f = (knee + (1. - knee) * (1. + bend * (m - knee) * over).ln() / bend).min(1.);
                c = c.map(|v| v * f / m);
            }
        }
        c
    }

    /// Light to the target's red, green and blue signal.
    #[inline(always)]
    pub fn signal(&self, light: [f32; 3]) -> [f32; 3] {
        let mut x = light.map(|v| v * self.unit);
        if let Some(gain) = &self.unsystem {
            let g = gain.at(dot(self.weights, x));
            x = x.map(|v| v * g);
        }
        x.map(|v| self.encode.at(v))
    }

    /// Signal to 16-bit video range luma and color differences.
    #[inline(always)]
    pub fn video(&self, [r, g, b]: [f32; 3]) -> [u16; 3] {
        let [kr, kb] = self.to_luma;
        let y = kr * r + (1. - kr - kb) * g + kb * b;
        let code = |v: f32| (v + 0.5).clamp(256., 65216.) as u16;
        [
            code(4096. + 56064. * y),
            code(32768. + 57344. * (b - y) / (2. * (1. - kb))),
            code(32768. + 57344. * (r - y) / (2. * (1. - kr))),
        ]
    }

    /// The same as `light`, from a target signal in 16-bit video range that was read back.
    pub fn reader(to: Color, viewing: Viewing) -> Convert {
        Convert::new(to, Samples::Video, to, viewing, None, false)
    }
}

#[inline(always)]
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_follow_the_formulas() {
        for curve in [Curve::Bt1886, Curve::Srgb, Curve::Pq, Curve::Hlg] {
            let (steps, doublings) = (Steps::new(|s| decode(curve, s)), Doublings::new(|x| encode(curve, x)));
            for i in 1..=100_000 {
                let s = i as f64 / 100_000.;
                let x = decode(curve, s);
                // The two published halves of the sRGB curve miss each other by 3e-8.
                assert!((encode(curve, x) - s).abs() < 1e-7, "{curve:?} {s}");
                // A tenth of a 12-bit step.
                assert!((doublings.at(x as f32) as f64 - s).abs() < 2.4e-5, "{curve:?} {s} {}", doublings.at(x as f32));
                assert!((encode(curve, steps.at(s as f32) as f64) - s).abs() < 2.4e-5, "{curve:?} {s}");
            }
        }
    }
}
