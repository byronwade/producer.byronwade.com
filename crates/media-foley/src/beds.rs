//! Background beds built from filtered noise, random drops and slow swells.
use crate::{
    dsp::{Drift, Rng, Svf},
    tone::Hum,
};
use std::{collections::VecDeque, f64::consts::TAU};

pub const SCENES: [&str; 6] = ["room", "wind", "rain", "air", "traffic", "surf"];

/// Adds endless stereo sound to blocks.
pub type Bed = Box<dyn FnMut(&mut [f32])>;

const CONTROL: usize = 32;

/// `strength` runs from 0, barely there, to 1, heavy.
pub fn bed(scene: &str, rate: f64, strength: f64, seed: u64) -> (Bed, Vec<Hum>) {
    let part = |name: &str| Rng::part(seed, &format!("{scene} {name}"));
    let hum = |hz: f64, size: f64| Hum { hz, parts: vec![(size, 0.), (size * 0.8, 0.9)] };
    match scene {
        "wind" => (wind(rate, strength, part), vec![]),
        "rain" => (rain(rate, strength, part), vec![]),
        "traffic" => (swells(rate, strength, part, car), vec![]),
        "surf" => (swells(rate, strength, part, wave), vec![]),
        "air" => (steady(rate, part, 0.02 + 0.05 * strength, 1900.), vec![hum(118.4, 0.012), hum(236.8, 0.004), hum(29.6, 0.01)]),
        _ => (steady(rate, part, 0.004 + 0.012 * strength, 900.), vec![]),
    }
}

/// Noise that is partly shared between the two sides, as in a real space.
struct Pair {
    rng: Rng,
    low: [Svf; 2],
    high: [Svf; 2],
}

impl Pair {
    fn new(rng: Rng, rate: f64, low: f64, high: f64) -> Pair {
        Pair { rng, low: [Svf::new(rate, low, 0.6); 2], high: [Svf::new(rate, high, 0.6); 2] }
    }

    fn cutoff(&mut self, rate: f64, hz: f64) {
        self.low.iter_mut().for_each(|f| f.set(rate, hz, 0.6));
    }

    fn next(&mut self) -> [f64; 2] {
        let (a, b, c) = (self.rng.noise(), self.rng.noise(), self.rng.noise());
        let mut out = [a * 0.6 + b * 0.8, a * 0.6 + c * 0.8];
        for (x, (l, h)) in out.iter_mut().zip(self.low.iter_mut().zip(&mut self.high)) {
            *x = h.run(l.run(*x).low).high;
        }
        out
    }
}

fn steady(rate: f64, part: impl Fn(&str) -> Rng, hiss: f64, bright: f64) -> Bed {
    let mut layers = [
        (Pair::new(part("rumble"), rate, 70., 20.), 1.2),
        (Pair::new(part("body"), rate, 260., 60.), 0.35),
        (Pair::new(part("duct"), rate, bright, 180.), hiss * 1.6),
        (Pair::new(part("hiss"), rate, 9000., 900.), hiss * 0.18),
    ];
    Box::new(move |block| {
        for f in block.chunks_exact_mut(2) {
            for (pair, size) in &mut layers {
                let x = pair.next();
                f[0] += (x[0] * *size) as f32;
                f[1] += (x[1] * *size) as f32;
            }
        }
    })
}

fn wind(rate: f64, strength: f64, part: impl Fn(&str) -> Rng) -> Bed {
    let calls = rate / CONTROL as f64;
    let mut slow = Drift::new(part("gusts"), calls, 4.2 - 1.8 * strength);
    let mut quick = [Drift::new(part("left"), calls, 0.55), Drift::new(part("right"), calls, 0.6)];
    let mut roam = Drift::new(part("roam"), calls, 2.7);
    let mut body = Pair::new(part("body"), rate, 300., 35.);
    let mut air = Pair::new(part("air"), rate, 1800., 500.);
    let mut whistle = [Svf::new(rate, 600., 4.); 2];
    let mut high = part("whistle");
    Box::new(move |block| {
        for run in block.chunks_mut(CONTROL * 2) {
            let gust = 0.25 + 0.75 * slow.next();
            let push = quick.each_mut().map(|q| (gust * (0.7 + 0.5 * q.next())).powf(1.2 + strength));
            body.cutoff(rate, 140. + 500. * gust * (0.5 + strength));
            air.cutoff(rate, 900. + 2600. * gust * strength);
            let hz = 380. + 700. * roam.next() * gust;
            whistle.iter_mut().for_each(|w| w.set(rate, hz, 4.));
            for f in run.chunks_exact_mut(2) {
                let (b, a, n) = (body.next(), air.next(), high.noise());
                for s in 0..2 {
                    let sing = whistle[s].run(n).band * 0.05 * strength * push[s];
                    f[s] += (push[s] * (b[s] + a[s] * 0.35 * (0.3 + strength)) + sing) as f32;
                }
            }
        }
    })
}

fn rain(rate: f64, strength: f64, part: impl Fn(&str) -> Rng) -> Bed {
    let mut wash = Pair::new(part("wash"), rate, 6500., 700.);
    let mut roof = Pair::new(part("roof"), rate, 500., 90.);
    let mut drift = Drift::new(part("drift"), rate / CONTROL as f64, 3.);
    let mut drops = part("drops");
    let per_second = 30. * 30f64.powf(strength);
    let mut wait = 0.;
    let mut ahead: VecDeque<[f32; 2]> = VecDeque::new();
    Box::new(move |block| {
        let frames = block.len() / 2;
        ahead.resize(ahead.len().max(frames + rate as usize / 8), [0.; 2]);
        while wait < frames as f64 {
            drop_of_rain(&mut ahead, wait as usize, rate, &mut drops);
            wait += drops.wait(per_second) * rate;
        }
        wait -= frames as f64;
        for run in block.chunks_mut(CONTROL * 2) {
            let level = (0.75 + 0.4 * drift.next()) * (0.006 + 0.34 * strength.powf(1.5));
            for f in run.chunks_exact_mut(2) {
                let (w, r, d) = (wash.next(), roof.next(), ahead.pop_front().unwrap_or_default());
                for s in 0..2 {
                    f[s] += (w[s] * level + r[s] * level * 0.5) as f32 + d[s];
                }
            }
        }
    })
}

/// A tick as the drop lands, and now and then the small bubble it leaves in a puddle.
fn drop_of_rain(ahead: &mut VecDeque<[f32; 2]>, at: usize, rate: f64, rng: &mut Rng) {
    let size = 0.04 * rng.unit().powi(3) + 0.006;
    let pan = rng.unit();
    let bubble = rng.unit() < 0.12;
    let (hz, decay, rise) = if bubble { (rng.range(700., 2600.), rng.range(0.006, 0.018), rng.range(5., 25.)) } else { (rng.range(1500., 7500.), rng.range(0.0006, 0.003), 0.) };
    let (mut phase, start) = (0f64, 24);
    for i in 0..((decay * 6. * rate) as usize).min(ahead.len() - at) {
        let t = i as f64 / rate;
        phase += hz * (1. + rise * t) / rate;
        let noise = if bubble { 0. } else { rng.noise() * 0.6 };
        let x = size * (-t / decay).exp() * ((phase * TAU).sin() + noise) * (i as f64 / start as f64).min(1.);
        ahead[at + i][0] += (x * (1. - pan).sqrt()) as f32;
        ahead[at + i][1] += (x * pan.sqrt()) as f32;
    }
}

/// One passing sound: how loud and how bright it is through its life, and where it sits.
struct Swell {
    shape: fn(f64, f64) -> [f64; 3],
    long: f64,
    age: f64,
    size: f64,
    from: f64,
    to: f64,
    low: Pair,
    top: Pair,
}

struct Kind {
    long: (f64, f64),
    gap: (f64, f64),
    moves: bool,
    shape: fn(f64, f64) -> [f64; 3],
    floor: (f64, f64),
}

/// A vehicle far off: a slow rise and fall, brightest as it passes.
fn car(strength: f64) -> Kind {
    let busy = 9. - 7. * strength;
    let shape = |t: f64, _: f64| {
        let near = (-((t - 0.5) * 5.).powi(2)).exp();
        [near, 220. + 700. * near, near * near * 0.5]
    };
    Kind { long: (5., 11.), gap: (busy * 0.4, busy * 1.6), moves: true, shape, floor: (190., 0.5 + 0.5 * strength) }
}

/// A wave: a low build, a break, then a long hiss running back down the sand.
fn wave(strength: f64) -> Kind {
    let shape = |t: f64, long: f64| {
        let s = t * long;
        let (build, wash) = (long * 0.35, s - long * 0.35);
        if wash < 0. {
            let k = s / build;
            [k * k * 0.5 + 0.15 * k.powi(8), 180. + 500. * k * k, 0.12 * k.powi(4)]
        } else {
            let fall = 1. - wash / (long - build);
            let crash = (-wash / 0.9).exp();
            [0.4 * crash + 0.25 * fall * fall, 680. + 600. * crash, fall.powf(1.6) * (0.12 + 0.55 * (1. - (-wash / 0.25).exp()) * (0.35 + 0.65 * (-wash / 1.8).exp()))]
        }
    };
    let every = 7.5 - 2. * strength;
    Kind { long: (8., 13.), gap: (every * 0.6, every * 1.3), moves: false, shape, floor: (420., 0.12 + 0.2 * strength) }
}

fn swells(rate: f64, strength: f64, part: impl Fn(&str) -> Rng, kind: fn(f64) -> Kind) -> Bed {
    let kind = kind(strength);
    let mut far = Pair::new(part("far"), rate, kind.floor.0, 30.);
    let mut plan = part("plan");
    // Start mid-scene, not with everything arriving at once.
    let mut live: Vec<Swell> = (0..3).map(|i| swell(&kind, rate, &mut plan, 0.1 + 0.3 * i as f64)).collect();
    let mut wait = plan.range(kind.gap.0, kind.gap.1);
    Box::new(move |block| {
        for run in block.chunks_mut(CONTROL * 2) {
            let step = run.len() as f64 / 2. / rate;
            wait -= step;
            if wait <= 0. {
                wait += plan.range(kind.gap.0, kind.gap.1);
                live.push(swell(&kind, rate, &mut plan, 0.));
            }
            for f in run.chunks_exact_mut(2) {
                let x = far.next();
                f[0] += (x[0] * kind.floor.1) as f32;
                f[1] += (x[1] * kind.floor.1) as f32;
            }
            for s in &mut live {
                let [level, bright, top] = (s.shape)(s.age / s.long, s.long);
                s.low.cutoff(rate, bright);
                let pan = s.from + (s.to - s.from) * s.age / s.long;
                let sides = [(1. - pan).sqrt() * s.size, pan.sqrt() * s.size];
                // Ease in and out so a swell never starts with a step.
                let ease = (s.age / 0.4).min((s.long - s.age) / 0.4).clamp(0., 1.);
                for f in run.chunks_exact_mut(2) {
                    let (l, t) = (s.low.next(), s.top.next());
                    for c in 0..2 {
                        f[c] += ((l[c] * level + t[c] * top * 0.4) * sides[c] * ease) as f32;
                    }
                }
                s.age += step;
            }
            live.retain(|s| s.age < s.long);
        }
    })
}

fn swell(kind: &Kind, rate: f64, plan: &mut Rng, done: f64) -> Swell {
    let long = plan.range(kind.long.0, kind.long.1);
    let (a, b) = (plan.range(0.15, 0.85), plan.range(0., 0.25));
    let (from, to) = match (kind.moves, plan.unit() < 0.5) {
        (true, true) => (b, 1. - b),
        (true, false) => (1. - b, b),
        _ => (a, a),
    };
    Swell {
        shape: kind.shape,
        long,
        age: done * long,
        size: plan.range(0.5, 1.2),
        from,
        to,
        low: Pair::new(Rng::new(plan.next()), rate, 300., 40.),
        top: Pair::new(Rng::new(plan.next()), rate, 7000., 1100.),
    }
}
