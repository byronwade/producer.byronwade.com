//! Repeatable random numbers and small filters.
use std::f64::consts::{PI, TAU};

/// SplitMix64. The same seed gives the same sound every time.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed ^ 0x5851_F42D_4C95_7F2D);
        r.next();
        r
    }

    /// A separate stream for one named part, so adding a part leaves the others alone.
    pub fn part(seed: u64, name: &str) -> Rng {
        Rng::new(name.bytes().fold(seed ^ 0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)))
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }

    /// White noise from -1 to 1.
    pub fn noise(&mut self) -> f64 {
        (self.next() as i64) as f64 / i64::MAX as f64
    }

    /// Two independent normal numbers.
    pub fn normals(&mut self) -> (f64, f64) {
        let r = (-2. * (1. - self.unit()).ln()).sqrt();
        let (s, c) = (TAU * self.unit()).sin_cos();
        (r * c, r * s)
    }

    /// Time until the next event of a steady random stream.
    pub fn wait(&mut self, per_second: f64) -> f64 {
        -(1. - self.unit()).ln() / per_second
    }
}

/// A filter that stays stable while its frequency moves.
#[derive(Clone, Copy, Default)]
pub struct Svf {
    k: f64,
    a: [f64; 3],
    s: [f64; 2],
}

pub struct Split {
    pub low: f64,
    pub band: f64,
    pub high: f64,
}

impl Svf {
    pub fn new(rate: f64, hz: f64, q: f64) -> Svf {
        let mut f = Svf::default();
        f.set(rate, hz, q);
        f
    }

    pub fn set(&mut self, rate: f64, hz: f64, q: f64) {
        let g = (PI * (hz / rate).clamp(1e-5, 0.49)).tan();
        self.k = 1. / q;
        let a = 1. / (1. + g * (g + self.k));
        self.a = [a, g * a, g * g * a];
    }

    /// The band output peaks at the input's own level.
    pub fn run(&mut self, x: f64) -> Split {
        let v3 = x - self.s[1];
        let v1 = self.a[0] * self.s[0] + self.a[1] * v3;
        let v2 = self.s[1] + self.a[1] * self.s[0] + self.a[2] * v3;
        self.s = [2. * v1 - self.s[0], 2. * v2 - self.s[1]];
        Split { low: v2, band: self.k * v1, high: x - self.k * v1 - v2 }
    }
}

/// A slow random wander between 0 and 1.
pub struct Drift {
    rng: Rng,
    step: f64,
    at: f64,
    from: f64,
    to: f64,
}

impl Drift {
    /// `calls` is how many times a second it will be read.
    pub fn new(mut rng: Rng, calls: f64, seconds: f64) -> Drift {
        let (from, to, at) = (rng.unit(), rng.unit(), rng.unit());
        Drift { rng, step: 1. / (calls * seconds), at, from, to }
    }

    pub fn next(&mut self) -> f64 {
        self.at += self.step;
        if self.at >= 1. {
            self.at -= 1.;
            self.from = self.to;
            self.to = self.rng.unit();
        }
        self.from + (self.to - self.from) * (0.5 - 0.5 * (PI * self.at).cos())
    }
}

pub fn median(mut v: Vec<f64>) -> f64 {
    quantile(&mut v, 0.5)
}

pub fn quantile(v: &mut [f64], share: f64) -> f64 {
    if v.is_empty() {
        return 0.;
    }
    let i = ((v.len() - 1) as f64 * share).round() as usize;
    *v.select_nth_unstable_by(i, f64::total_cmp).1
}
