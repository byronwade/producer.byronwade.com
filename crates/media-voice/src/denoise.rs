//! Turning down steady noise and late echo, one frequency at a time.
use crate::stft::Shape;

/// Ephraim and Malah's log-spectral gain, from the expected and the observed signal-to-noise ratio.
fn gain(expected: f32, observed: f32) -> f32 {
    let wiener = expected / (1. + expected);
    let v = (wiener * observed).max(1e-3);
    // Exponential integral E1, by the usual series and rational fits (Abramowitz and Stegun 5.1.53 and 5.1.56).
    let e1 = if v < 1. {
        -v.ln() - 0.577_215_7 + v * (0.999_991_9 + v * (-0.249_910_6 + v * (0.055_199_7 + v * (-0.009_760_04 + v * 0.001_078_57))))
    } else {
        let top = 0.267_773_7 + v * (8.634_761 + v * (18.059_017 + v * (8.573_329 + v)));
        let bottom = 3.958_497 + v * (21.099_653 + v * (25.632_956 + v * (9.573_322 + v)));
        (-v).exp() / v * top / bottom
    };
    (wiener * (0.5 * e1).exp()).min(1.)
}

pub struct Settings {
    /// Lowest gain for noise and for late echo.
    pub noise_floor: f32,
    pub echo_floor: f32,
    /// Seconds for the room to fall 60 dB. Zero leaves late echo alone.
    pub decay: f64,
}

pub struct Denoise {
    settings: Settings,
    /// The last frame's cleaned power, and past frames of the room's own sound.
    clean: Vec<f32>,
    room: Vec<Vec<f32>>,
    next: usize,
    keep: f32,
    fade: f32,
    hold: Vec<f32>,
    ratio: Vec<f32>,
    sums: Vec<f32>,
    pub gains: Vec<f32>,
}

/// Late echo starts this many frames after the sound that caused it.
const LATE: usize = 6;
/// What the linear stage usually leaves behind.
const LEFT: f32 = 0.35;

impl Denoise {
    pub fn new(shape: Shape, settings: Settings) -> Denoise {
        let step = shape.hop as f64 / shape.rate as f64;
        let per_frame = if settings.decay > 0. { 10f64.powf(-6. * step / settings.decay) } else { 0. };
        Denoise {
            keep: per_frame as f32,
            fade: per_frame.powi(LATE as i32) as f32 * LEFT,
            settings,
            clean: vec![0.; shape.bins],
            room: vec![vec![0.; shape.bins]; LATE],
            next: 0,
            hold: vec![1.; shape.bins],
            ratio: vec![0.; shape.bins],
            sums: vec![0.; shape.bins + 1],
            gains: vec![1.; shape.bins],
        }
    }

    /// `raw` is the power before echo removal, `power` after it. Sets `gains`.
    pub fn frame(&mut self, raw: &[f32], power: &[f32], noise: &[f32]) {
        let bins = power.len();
        let slot = self.next % LATE;
        let before = (self.next + LATE - 1) % LATE;
        self.next += 1;
        let (nf, ef) = (self.settings.noise_floor.powi(2), self.settings.echo_floor.powi(2));
        for b in 0..bins {
            // Counting the noise a little low costs some hiss and keeps more of the soft consonants.
            let n = if nf < 1. { noise[b] * 0.85 } else { 0. };
            let late = self.room[slot][b] * self.fade;
            let unwanted = n + late + 1e-16;
            let floor = ((n * nf + late * ef + 1e-16) / unwanted).sqrt();
            let observed = (power[b] / unwanted).min(1e4);
            let least = floor * floor;
            let guess = (0.94 * self.clean[b] / unwanted + 0.06 * (observed - 1.).max(0.)).max(least);
            // A second look, with this frame's own answer, keeps the start of each consonant.
            let first = gain(guess, observed);
            let again = (first * first * observed).max(least);
            self.gains[b] = gain(again, observed);
            self.hold[b] = floor;
            self.ratio[b] = again.min(100.);
            self.room[slot][b] = self.room[before][b] * self.keep + (1. - self.keep) * raw[b];
        }
        // A lone frequency far from any speech is noise that flickered, so pull it to the floor.
        for b in 0..bins {
            self.sums[b + 1] = self.sums[b] + self.ratio[b];
        }
        for (b, power) in power.iter().enumerate() {
            let (a, z) = (b.saturating_sub(6), (b + 7).min(bins));
            let near = (self.sums[z] - self.sums[a]) / (z - a) as f32;
            let speech = near / (near + 0.18);
            let g = self.gains[b].max(self.hold[b]);
            self.gains[b] = (speech * g.ln() + (1. - speech) * self.hold[b].ln()).exp();
            self.clean[b] = g * g * power;
        }
    }
}
