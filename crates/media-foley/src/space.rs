//! Distance, side to side placing and a small room.
use crate::dsp::{Rng, Svf};

/// Make a sound heard at one meter sit `distance` meters away. Returns how much of it should reach the room.
pub fn place(x: &mut [f64], rate: f64, distance: f64) -> f64 {
    // Halving with each doubling of distance, and air and ground take the top off.
    let gain = 1. / distance.max(0.3);
    let mut air = Svf::new(rate, (20000. / (1. + distance / 7.)).min(rate * 0.45), 0.6);
    for s in x.iter_mut() {
        *s = air.run(*s).low * gain;
    }
    // The room fades far more slowly than the direct sound, which is what makes a sound seem far.
    distance.max(0.3).sqrt()
}

pub fn sides(pan: f64) -> [f64; 2] {
    let (s, c) = ((pan + 1.) * std::f64::consts::FRAC_PI_4).sin_cos();
    [c * std::f64::consts::SQRT_2, s * std::f64::consts::SQRT_2]
}

pub const ROOMS: [&str; 5] = ["auto", "none", "small", "medium", "large"];

/// Eight delay lines that feed each other, with the highs dying first.
pub struct Room {
    lines: Vec<(Vec<f64>, usize, f64, f64)>,
    soft: f64,
    level: f64,
}

impl Room {
    pub fn new(name: &str, rate: f64) -> Option<Room> {
        let (size, seconds, level) = match name {
            "none" => return None,
            "medium" => (0.021, 0.7, 0.23),
            "large" => (0.043, 1.7, 0.28),
            _ => (0.0083, 0.32, 0.18),
        };
        let mut rng = Rng::new(7);
        let lines = (0..8)
            .map(|i| {
                let delay = size * (1. + i as f64 * 0.23 + 0.12 * rng.unit());
                let n = (delay * rate) as usize | 1;
                (vec![0.; n], 0, 0.001f64.powf(delay / seconds), 0.)
            })
            .collect();
        Some(Room { lines, soft: (-std::f64::consts::TAU * 4500. / rate).exp(), level })
    }

    pub fn run(&mut self, x: f64) -> [f64; 2] {
        let mut out = [0.; 8];
        for (o, (line, at, keep, held)) in out.iter_mut().zip(&mut self.lines) {
            *held = line[*at] * (1. - self.soft) + *held * self.soft;
            *o = *held * *keep;
        }
        let shared = out.iter().sum::<f64>() / 4.;
        let mut heard = [0.; 2];
        for (i, (o, (line, at, ..))) in out.iter().zip(&mut self.lines).enumerate() {
            line[*at] = x + o - shared;
            *at = (*at + 1) % line.len();
            heard[i % 2] += if i % 4 < 2 { *o } else { -*o };
        }
        heard.map(|h| h * self.level)
    }
}
