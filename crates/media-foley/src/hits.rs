//! Single foley sounds as heard from one meter: ringing modes, short noise bursts and showers of small grains.
use crate::dsp::{Drift, Rng, Svf};
use std::f64::consts::{PI, TAU};

pub const KINDS: [&str; 4] = ["footstep", "impact", "cloth", "whoosh"];
pub const SURFACES: [&str; 11] = ["wood", "concrete", "stone", "tile", "gravel", "grass", "snow", "metal", "carpet", "water", "glass"];
pub const MATERIALS: [&str; 12] = ["wood", "metal", "glass", "stone", "concrete", "tile", "soft", "carpet", "gravel", "grass", "snow", "water"];

/// Out in the open there are no walls to answer.
pub fn outdoors(surface: &str) -> bool {
    matches!(surface, "gravel" | "grass" | "snow" | "water")
}

pub struct Hit {
    pub samples: Vec<f64>,
    /// Which sample belongs at the event's own time.
    pub mark: usize,
}

struct Sheet {
    rate: f64,
    x: Vec<f64>,
    rng: Rng,
    /// How far each number may wander from its usual value.
    vary: f64,
}

/// Frequency in Hz, seconds to fall by 60 dB, and size.
type Mode = (f64, f64, f64);

impl Sheet {
    fn about(&mut self, value: f64, spread: f64) -> f64 {
        value * (1. + spread * self.vary * self.rng.noise())
    }

    fn room(&mut self, at: f64, seconds: f64) -> &mut [f64] {
        let from = (at * self.rate) as usize;
        let to = from + (seconds * self.rate) as usize;
        if self.x.len() < to {
            self.x.resize(to, 0.);
        }
        &mut self.x[from..to]
    }

    /// Struck modes. A longer touch leaves less of the high ones.
    fn ring(&mut self, at: f64, touch: f64, size: f64, modes: &[Mode]) {
        for (hz, fall, amount) in modes {
            let hz = self.about(*hz, 0.06);
            let fall = self.about(*fall, 0.25);
            let size = size * self.about(*amount, 0.5) / (1. + (hz * touch * 1.6).powi(2));
            if hz > self.rate * 0.45 {
                continue;
            }
            let (step, decay) = (TAU * hz / self.rate, 0.001f64.powf(1. / (fall * self.rate)));
            let (mut re, mut im, turn) = (size, 0., step.sin_cos());
            for x in self.room(at, fall * 1.2) {
                *x += im;
                (re, im) = ((re * turn.1 - im * turn.0) * decay, (re * turn.0 + im * turn.1) * decay);
            }
        }
    }

    /// Noise between two frequencies that rises for `up` and then falls by 60 dB over `down`.
    fn burst(&mut self, at: f64, up: f64, down: f64, low: f64, high: f64, size: f64) {
        let (low, high, size) = (self.about(low, 0.15), self.about(high, 0.15), self.about(size, 0.3));
        let (mut a, mut b) = (Svf::new(self.rate, high, 0.6), Svf::new(self.rate, low, 0.6));
        let (mut rng, rate) = (Rng::new(self.rng.next()), self.rate);
        for (i, x) in self.room(at, up + down * 1.1).iter_mut().enumerate() {
            let t = i as f64 / rate;
            let shape = if t < up { (t / up * PI / 2.).sin() } else { 0.001f64.powf((t - up) / down) };
            *x += b.run(a.run(rng.noise()).low).high * shape * size;
        }
    }

    /// Many tiny contacts, thickest at the start, each with its own pitch.
    fn grains(&mut self, at: f64, seconds: f64, count: f64, hz: (f64, f64), fall: (f64, f64), size: f64) {
        for _ in 0..self.about(count, 0.3) as usize {
            let t = seconds * self.rng.unit() * (0.35 + 0.65 * self.rng.unit());
            let pitch = hz.0 * (hz.1 / hz.0).powf(self.rng.unit());
            let fall = self.rng.range(fall.0, fall.1);
            let size = size * (0.15 + self.rng.unit().powi(4) * 1.6) * (1. - t / seconds).powf(0.6);
            let mut rng = Rng::new(self.rng.next());
            let (mut f, rate) = (Svf::new(self.rate, pitch, 2.5), self.rate);
            for (i, x) in self.room(at + t, fall * 1.1).iter_mut().enumerate() {
                *x += f.run(rng.noise()).band * 0.001f64.powf(i as f64 / rate / fall) * size;
            }
        }
    }

    fn bubbles(&mut self, at: f64, seconds: f64, count: usize, size: f64) {
        for _ in 0..count {
            let (t, hz, fall) = (seconds * self.rng.unit(), self.rng.range(350., 1700.), self.rng.range(0.02, 0.07));
            let (size, rise, rate) = (size * self.rng.range(0.2, 1.), self.rng.range(3., 14.), self.rate);
            let mut phase = 0.;
            for (i, x) in self.room(at + t, fall).iter_mut().enumerate() {
                let s = i as f64 / rate;
                phase += hz * (1. + rise * s) / rate;
                *x += (phase * TAU).sin() * size * 0.001f64.powf(s / fall) * (s / 0.002).min(1.);
            }
        }
    }
}

/// `weight` and `vary` run from 0 to 1.
pub fn make(kind: &str, surface: &str, weight: f64, vary: f64, seconds: Option<f64>, rate: f64, rng: Rng) -> Hit {
    let mut s = Sheet { rate, x: Vec::new(), rng, vary };
    let mut mark = 0;
    match kind {
        "footstep" => footstep(&mut s, surface, weight),
        "impact" => impact(&mut s, surface, weight),
        "cloth" => cloth(&mut s, weight, seconds.unwrap_or(0.45)),
        _ => mark = whoosh(&mut s, weight, seconds.unwrap_or(0.5)),
    }
    let level = s.about(10f64.powf((weight - 0.5) * 12. / 20.), 0.2);
    s.x.iter_mut().for_each(|x| *x *= level);
    // End every sound at zero.
    let (n, tail) = (s.x.len(), (rate * 0.005) as usize);
    for (i, x) in s.x.iter_mut().rev().take(tail.min(n)).enumerate() {
        *x *= i as f64 / tail as f64;
    }
    Hit { samples: s.x, mark }
}

/// A heel, then the ball of the foot rolling down after it.
fn footstep(s: &mut Sheet, surface: &str, weight: f64) {
    let roll = s.about(0.075 + 0.045 * weight, 0.25);
    let ball = s.about(0.5, 0.4);
    strike(s, 0., surface, weight, 1.);
    strike(s, roll, surface, weight * 0.6, ball);
    match surface {
        "wood" | "concrete" | "stone" | "tile" => s.burst(roll * 0.4, 0.03, 0.09, 1800., 7000., 0.012),
        "carpet" => s.burst(roll * 0.4, 0.03, 0.12, 300., 1800., 0.012),
        _ => {}
    }
}

fn strike(s: &mut Sheet, at: f64, surface: &str, weight: f64, size: f64) {
    // Heavier feet sit lower and press for longer.
    let deep = 2f64.powf((0.5 - weight) * 0.7);
    let touch = 0.0006 + 0.0012 * weight;
    let body = size * (0.05 + 0.1 * weight);
    match surface {
        "wood" => {
            s.ring(at, touch, size, &[(82. * deep, 0.14, 0.1), (171. * deep, 0.12, 0.14), (296. * deep, 0.09, 0.16), (512. * deep, 0.065, 0.15), (874., 0.045, 0.11), (1420., 0.03, 0.08)]);
            s.burst(at, 0.0005, 0.02, 900., 5200., size * 0.26);
        }
        "concrete" => {
            s.ring(at, touch, body, &[(88. * deep, 0.07, 0.8), (190. * deep, 0.04, 0.5)]);
            s.burst(at, 0.0004, 0.034, 600., 4800., size * 0.4);
            s.grains(at + 0.004, 0.07, 14., (2500., 8000.), (0.002, 0.008), size * 0.07);
        }
        "stone" => {
            s.ring(at, touch, body, &[(97. * deep, 0.06, 0.7), (1130., 0.03, 0.8), (2350., 0.02, 0.8)]);
            s.burst(at, 0.0003, 0.022, 900., 6500., size * 0.42);
        }
        "tile" => {
            s.ring(at, touch * 0.7, size, &[(120. * deep, 0.05, 0.05), (1480., 0.07, 0.2), (2310., 0.06, 0.24), (3720., 0.04, 0.2)]);
            s.burst(at, 0.0003, 0.014, 1700., 10000., size * 0.4);
        }
        "gravel" => {
            s.ring(at, touch * 2., body, &[(74. * deep, 0.08, 0.6)]);
            s.burst(at, 0.001, 0.05, 500., 3000., size * 0.08);
            s.grains(at, 0.17 + 0.08 * weight, 170. + 90. * weight, (900., 7500.), (0.003, 0.016), size * 0.17);
        }
        "grass" => {
            s.ring(at, touch * 2.5, body, &[(66. * deep, 0.09, 0.55)]);
            s.burst(at, 0.012, 0.16, 1400., 7000., size * 0.09);
            s.grains(at, 0.2, 70., (2000., 8500.), (0.004, 0.02), size * 0.08);
        }
        "snow" => {
            s.ring(at, touch * 3., body, &[(70. * deep, 0.07, 0.4)]);
            s.burst(at, 0.02, 0.2, 250., 1100., size * 0.09);
            s.grains(at, 0.24 + 0.08 * weight, 420., (500., 3600.), (0.004, 0.014), size * 0.075);
        }
        "metal" => {
            s.ring(at, touch * 0.7, size, &[(93. * deep, 0.2, 0.09), (214., 0.5, 0.09), (467., 0.42, 0.09), (811., 0.36, 0.08), (1237., 0.3, 0.07), (1993., 0.22, 0.06), (2874., 0.16, 0.05), (4120., 0.1, 0.05)]);
            s.burst(at, 0.0003, 0.012, 1500., 8000., size * 0.16);
        }
        "water" => {
            s.ring(at, touch * 2., body, &[(80. * deep, 0.07, 0.5)]);
            s.burst(at, 0.006, 0.2, 600., 5500., size * 0.17);
            s.grains(at, 0.3, 60., (1500., 7000.), (0.003, 0.012), size * 0.07);
            s.bubbles(at + 0.03, 0.25, 9, size * 0.06);
        }
        "glass" => {
            s.ring(at, touch * 0.5, size, &[(105. * deep, 0.05, 0.04), (1870., 0.14, 0.12), (3140., 0.12, 0.14), (4890., 0.08, 0.12)]);
            s.burst(at, 0.0003, 0.012, 2000., 10000., size * 0.18);
        }
        // Carpet: a dull, short press.
        _ => {
            s.ring(at, touch * 2.5, body * 1.5, &[(72. * deep, 0.09, 0.8), (128. * deep, 0.05, 0.5)]);
            s.burst(at, 0.002, 0.05, 150., 1100., size * 0.4);
        }
    }
}

fn impact(s: &mut Sheet, surface: &str, weight: f64) {
    let deep = 2f64.powf((0.5 - weight) * 1.6);
    let long = 0.6 + 0.8 * weight;
    let touch = 0.0002 + 0.0011 * weight;
    let modes = |list: &[Mode]| list.iter().map(|m| (m.0 * deep, m.1 * long, m.2)).collect::<Vec<_>>();
    match surface {
        "wood" => {
            s.ring(0., touch, 1., &modes(&[(138., 0.2, 0.32), (262., 0.17, 0.26), (431., 0.12, 0.2), (689., 0.09, 0.15), (1060., 0.06, 0.1), (1730., 0.04, 0.07)]));
            s.burst(0., 0.0004, 0.02, 800., 5000., 0.2);
        }
        "metal" => {
            s.ring(0., touch * 0.6, 1., &modes(&[(187., 1.6, 0.12), (412., 1.5, 0.14), (733., 1.3, 0.13), (1091., 1.1, 0.11), (1688., 0.9, 0.1), (2417., 0.7, 0.08), (3370., 0.5, 0.07), (4710., 0.35, 0.05)]));
            s.burst(0., 0.0002, 0.01, 1500., 9000., 0.25);
        }
        "glass" => {
            s.ring(0., touch * 0.35, 1., &modes(&[(1240., 0.6, 0.12), (2130., 0.5, 0.14), (3390., 0.4, 0.12), (4980., 0.28, 0.1), (6920., 0.18, 0.08)]));
            s.burst(0., 0.0002, 0.008, 2500., 11000., 0.22);
        }
        "soft" => {
            s.ring(0., touch * 2.5, 0.9, &modes(&[(68., 0.13, 0.5), (117., 0.08, 0.3)]));
            s.burst(0., 0.0015, 0.05, 150., 1100., 0.3);
        }
        // Ground that gives way answers a dropped thing much as it answers a heel.
        "carpet" | "gravel" | "grass" | "snow" | "water" => strike(s, 0., surface, weight, 1.4),
        // Stone, concrete and tile: hard, with little ring.
        _ => {
            s.ring(0., touch, 0.9, &modes(&[(104., 0.09, 0.4), (610., 0.04, 0.16), (1490., 0.035, 0.12), (2870., 0.025, 0.1)]));
            s.burst(0., 0.0003, 0.035, 600., 6500., 0.32);
            s.grains(0.01, 0.12, 18., (1800., 7000.), (0.002, 0.009), 0.07);
        }
    }
}

/// A few overlapping brushes of soft noise with a rough edge.
fn cloth(s: &mut Sheet, weight: f64, seconds: f64) {
    let rubs = 2 + (s.rng.unit() * 2.) as usize;
    for i in 0..rubs {
        let at = if i == 0 { 0. } else { seconds * 0.6 * s.rng.unit() };
        let long = (seconds - at) * s.rng.range(0.6, 1.);
        let mut rng = Rng::new(s.rng.next());
        let mut rough = Drift::new(Rng::new(s.rng.next()), s.rate, 0.011);
        let (high, low) = (s.about(5200. - 2800. * weight, 0.3), s.about(900. - 500. * weight, 0.3));
        let (mut a, mut b) = (Svf::new(s.rate, high, 0.6), Svf::new(s.rate, low, 0.6));
        let (size, lean) = (if i == 0 { 0.1 } else { 0.1 * s.rng.unit() }, s.rng.range(0.15, 0.4));
        let n = long * s.rate;
        for (i, x) in s.room(at, long).iter_mut().enumerate() {
            let t = i as f64 / n;
            let shape = if t < lean { (t / lean * PI / 2.).sin() } else { (1. - (t - lean) / (1. - lean)).powf(1.5) };
            *x += b.run(a.run(rng.noise()).low).high * shape * (0.25 + rough.next().powi(2)) * size;
        }
    }
}

/// Air moving past: a band of noise that swells and climbs, then drops away. The mark is the moment it passes.
fn whoosh(s: &mut Sheet, weight: f64, seconds: f64) -> usize {
    let peak = seconds * s.about(0.55, 0.12);
    let top = s.about(1500. * 2f64.powf(-2. * weight) * (0.5 / seconds).powf(0.4), 0.25);
    let (mut rng, rate) = (Rng::new(s.rng.next()), s.rate);
    let (mut a, mut b, mut c) = (Svf::default(), Svf::default(), Svf::new(rate, 60., 0.6));
    let mut flutter = Drift::new(Rng::new(s.rng.next()), rate / 16., 0.03);
    let mut level = 0.;
    for (i, x) in s.room(0., seconds).iter_mut().enumerate() {
        let t = i as f64 / rate;
        if i % 16 == 0 {
            let near = if t < peak { (t / peak).powf(2.2) } else { (1. - (t - peak) / (seconds - peak)).powf(1.8) };
            let hz = top * (0.3 + 0.9 * near);
            a.set(rate, hz, 1.1);
            b.set(rate, hz * 2.6, 0.7);
            level = near * (0.85 + 0.3 * flutter.next()) * 0.9;
        }
        let n = rng.noise();
        *x += c.run(a.run(n).band + b.run(n).band * 0.3).high * level;
    }
    (peak * rate) as usize
}
