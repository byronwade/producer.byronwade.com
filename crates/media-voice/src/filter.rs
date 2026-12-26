//! Second-order filters. Coefficients from the well-known audio EQ cookbook.
use std::f64::consts::PI;

#[derive(Clone, Default)]
pub struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    pub fn new(b: [f64; 3], a: [f64; 3]) -> Biquad {
        Biquad { b: b.map(|v| v / a[0]), a: [a[1] / a[0], a[2] / a[0]], z: [0.; 2] }
    }

    pub fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    fn angle(rate: f64, hz: f64, q: f64) -> (f64, f64) {
        let w = 2. * PI * hz / rate;
        (w.cos(), w.sin() / (2. * q))
    }

    pub fn high_pass(rate: f64, hz: f64) -> Biquad {
        let (c, s) = Self::angle(rate, hz, std::f64::consts::FRAC_1_SQRT_2);
        Self::new([(1. + c) / 2., -1. - c, (1. + c) / 2.], [1. + s, -2. * c, 1. - s])
    }

    pub fn low_pass(rate: f64, hz: f64) -> Biquad {
        let (c, s) = Self::angle(rate, hz, std::f64::consts::FRAC_1_SQRT_2);
        Self::new([(1. - c) / 2., 1. - c, (1. - c) / 2.], [1. + s, -2. * c, 1. - s])
    }


    pub fn peak(rate: f64, hz: f64, q: f64, db: f64) -> Biquad {
        let (c, s) = Self::angle(rate, hz, q);
        let g = 10f64.powf(db / 40.);
        Self::new([1. + s * g, -2. * c, 1. - s * g], [1. + s / g, -2. * c, 1. - s / g])
    }

    /// The two weighting stages of BS.1770 at any sample rate.
    pub fn loudness(rate: f64) -> [Biquad; 2] {
        let k = (PI * 1681.974450955533 / rate).tan();
        let (q, vh) = (0.7071752369554196, 10f64.powf(3.999843853973347 / 20.));
        let vb = vh.powf(0.4996667741545416);
        let shelf = Self::new([vh + vb * k / q + k * k, 2. * (k * k - vh), vh - vb * k / q + k * k],
            [1. + k / q + k * k, 2. * (k * k - 1.), 1. - k / q + k * k]);
        let (k, q) = ((PI * 38.13547087602444 / rate).tan(), 0.5003270373238773);
        let a = 1. + k / q + k * k;
        [shelf, Self::new([a, -2. * a, a], [a, 2. * (k * k - 1.), 1. - k / q + k * k])]
    }
}
