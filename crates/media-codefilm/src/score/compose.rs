//! Writes the music for one film: which notes, when, and why. The film's own cuts decide where it changes.
use super::sound::{self as s, At, Dice, Stereo};
use crate::tempo::Tempo;

#[derive(Clone, Copy)]
pub struct Mood {
    pub name: &'static str,
    /// Steps of the scale, in half tones.
    scale: [i32; 7],
    /// Chord orders by scale step, counted from 0. Each leads back to its start, so none may be
    /// another one begun at a different chord: that is the same music.
    orders: &'static [&'static [i32]],
    /// Which of its layers a mood leans on, from 0 to 1.
    drums: f32,
    pluck: f32,
    keys: f32,
    open: f32,
    air: f32,
    roots: [i32; 4],
}

pub static MOODS: &[Mood] = &[
    Mood { name: "calm", scale: [0, 2, 4, 5, 7, 9, 11], orders: &[&[0, 5, 3, 4], &[0, 2, 3, 0], &[3, 0, 5, 4], &[0, 3, 1, 4], &[5, 3, 0, 4], &[0, 1, 3, 4]], drums: 0.25, pluck: 0.7, keys: 1., open: 0.25, air: 1., roots: [50, 53, 48, 55] },
    Mood { name: "bright", scale: [0, 2, 4, 5, 7, 9, 11], orders: &[&[0, 4, 5, 3], &[0, 3, 5, 4], &[5, 4, 3, 0], &[0, 2, 3, 4], &[3, 4, 5, 0], &[0, 5, 1, 4]], drums: 0.85, pluck: 1., keys: 0.8, open: 0.55, air: 0.35, roots: [48, 50, 53, 55] },
    Mood { name: "bold", scale: [0, 2, 3, 5, 7, 8, 10], orders: &[&[0, 5, 2, 6], &[0, 0, 5, 6], &[0, 6, 5, 6], &[0, 3, 6, 2], &[5, 6, 2, 0], &[0, 2, 6, 3]], drums: 1., pluck: 0.5, keys: 0.6, open: 0.7, air: 0.3, roots: [45, 48, 50, 52] },
    Mood { name: "tense", scale: [0, 2, 3, 5, 7, 8, 11], orders: &[&[0, 5, 0, 4], &[0, 3, 5, 4], &[0, 1, 0, 4], &[0, 5, 3, 4], &[3, 0, 5, 4], &[0, 0, 5, 4]], drums: 0.6, pluck: 0.45, keys: 0.5, open: 0.2, air: 0.9, roots: [45, 46, 48, 50] },
    Mood { name: "wonder", scale: [0, 2, 4, 6, 7, 9, 11], orders: &[&[0, 1, 5, 1], &[0, 4, 1, 5], &[0, 5, 1, 4], &[0, 1, 4, 5], &[4, 0, 1, 5], &[0, 5, 4, 1]], drums: 0.6, pluck: 0.9, keys: 0.9, open: 0.45, air: 0.7, roots: [50, 53, 46, 48] },
];

/// How a piece grows: each part's name, where it would like to begin as a share of the film, and its energy.
type Shape = &'static [(&'static str, f64, f32)];
const SHAPES: [Shape; 3] = [
    &[("lift", 0.22, 0.62), ("height", 0.62, 1.)],
    &[("lift", 0.42, 0.7), ("height", 0.76, 1.)],
    &[("height", 0.24, 0.85), ("rest", 0.5, 0.4), ("height", 0.7, 1.)],
];
/// Who leads: how much of the drums, plucked strings and keys is used.
const LEADS: [(&str, f32, f32, f32); 3] = [("even", 1., 1., 1.), ("keys", 0.75, 0.4, 1.25), ("plucked strings", 0.9, 1.3, 0.6)];

pub struct Chord {
    pub bar: f64,
    pub end: f64,
    pub step: i32,
}

pub struct Section {
    pub name: &'static str,
    pub bar: f64,
    pub energy: f32,
}

pub struct Song {
    pub mood: Mood,
    /// The instrument that carries this version.
    pub lead: &'static str,
    /// The chord order it was built on, before any was moved to fit the ending.
    pub order: &'static [i32],
    pub root: i32,
    pub chords: Vec<Chord>,
    pub sections: Vec<Section>,
    /// Loudest first bar line or cut where the music lands hard.
    pub cuts: Vec<f64>,
    pub bars: f64,
    pub tempo: Tempo,
    motif: Vec<(usize, i32, f32)>,
    arp: Vec<usize>,
    seed: u64,
}

const NAMES: [&str; 12] = ["C", "C sharp", "D", "E flat", "E", "F", "F sharp", "G", "A flat", "A", "B flat", "B"];

pub fn compose(mood: &Mood, tempo: &Tempo, bars: f64, cuts: &[f64], seed: u64) -> Song {
    let mut dice = Dice::new(seed, mood.name);
    let root = mood.roots[dice.pick(4)] + dice.pick(3) as i32 - 1;
    let order = mood.orders[dice.pick(mood.orders.len())];

    let mut build = Dice::new(seed, "shape");
    let (shape, lead) = (SHAPES[build.pick(3)], LEADS[build.pick(3)]);
    let mood = Mood { drums: mood.drums * lead.1, pluck: mood.pluck * lead.2, keys: mood.keys * lead.3, ..*mood };

    // Sections begin on cuts, so the picture and the music turn a page together.
    let near = |share: f64, after: f64| cuts.iter().copied().filter(|c| *c > after && *c < bars).min_by(|a, b| (a - share * bars).abs().total_cmp(&(b - share * bars).abs()));
    let mut sections = vec![Section { name: "opening", bar: 0., energy: 0.28 }];
    let last = cuts.last().copied().filter(|c| bars - c <= bars * 0.4).unwrap_or_else(|| (bars * 0.8).ceil().min(bars - 1.).max(0.));
    for (name, share, energy) in shape {
        let Some(bar) = near(*share, sections.last().unwrap().bar).filter(|c| *c < last) else { break };
        sections.push(Section { name, bar, energy: *energy });
    }
    if last > 0. {
        sections.push(Section { name: "ending", bar: last, energy: 0.5 });
    }

    // One chord a bar, or one for two bars when bars go by quickly. The ending is always the home chord.
    let mut chords: Vec<Chord> = Vec::new();
    let long = if tempo.seconds(1.) < 1.7 { 2. } else { 1. };
    let mut bar = 0.;
    while bar < last - 1e-9 {
        let end = (bar + long).min(last);
        chords.push(Chord { bar, end, step: order[chords.len() % order.len()] });
        bar = end;
    }
    // Lean on the fifth just before coming home.
    if chords.len() > 2 {
        let before = chords[chords.len() - 2].step;
        let lean = if mood.scale[3] == 6 { 1 } else { 4 };
        chords.last_mut().unwrap().step = if before == lean { 5 - lean } else { lean };
    }
    chords.push(Chord { bar: last, end: bars, step: 0 });

    // A short tune: where its notes fall in two bars of sixteenths, and how far each moves along the scale.
    let mut motif = Vec::new();
    let mut place = dice.pick(2) * 2;
    let mut step = [0, 2, 4][dice.pick(3)];
    while place < 32 {
        motif.push((place, step, 0.6 + 0.4 * dice.roll() as f32));
        place += [2, 3, 3, 4, 6, 6][dice.pick(6)];
        step = (step + [-2, -1, 1, 1, 2, 3, -3][dice.pick(7)]).clamp(-2, 8);
    }
    let arp = [vec![0, 3, 6, 8, 11, 14], vec![0, 2, 6, 8, 10, 14], vec![0, 4, 6, 10, 12], vec![0, 3, 6, 9, 12]][dice.pick(4)].clone();
    Song { mood, lead: lead.0, order, root, chords, sections, cuts: cuts.to_vec(), bars, tempo: tempo.clone(), motif, arp, seed }
}

impl Song {
    pub fn key(&self) -> String {
        format!("{} {}", NAMES[self.root.rem_euclid(12) as usize], if self.mood.scale[2] == 3 { "minor" } else if self.mood.scale[3] == 6 { "lydian" } else { "major" })
    }
    /// A note of the scale, `step` places above the home note.
    fn note(&self, step: i32) -> f64 {
        (self.root + self.mood.scale[step.rem_euclid(7) as usize] + 12 * step.div_euclid(7)) as f64
    }
    pub fn chord_name(&self, step: i32) -> String {
        let third = self.note(step + 2) - self.note(step);
        format!("{}{}", NAMES[(self.note(step) as i32).rem_euclid(12) as usize], if third < 3.5 { " minor" } else { "" })
    }
    fn energy(&self, bar: f64) -> f32 {
        self.sections.iter().rev().find(|s| bar >= s.bar - 1e-9).map_or(0.3, |s| s.energy)
    }
    fn section(&self, bar: f64) -> &'static str {
        self.sections.iter().rev().find(|s| bar >= s.bar - 1e-9).map_or("opening", |s| s.name)
    }
    fn time(&self, bar: f64) -> f64 {
        self.tempo.seconds(bar)
    }
    fn chord_at(&self, bar: f64) -> &Chord {
        self.chords.iter().rev().find(|c| bar >= c.bar - 1e-9).unwrap_or(&self.chords[0])
    }
    fn bar_at(&self, second: f64) -> f64 {
        let (mut low, mut high) = (0., self.bars);
        for _ in 0..40 {
            let mid = (low + high) / 2.;
            if self.time(mid) <= second { low = mid } else { high = mid }
        }
        low
    }
    /// A note of the chord under this moment, for sound effects that stay in tune.
    pub fn tuned(&self, second: f64, place: i32) -> f64 {
        let step = self.chord_at(self.bar_at(second + 0.01)).step;
        self.note(step + [0, 2, 4][place.rem_euclid(3) as usize] + 7 * place.div_euclid(3))
    }

    /// The three notes of a chord, moved by octaves to stay near the middle so chords glide.
    fn voicing(&self, step: i32) -> Vec<f64> {
        let middle = self.root as f64 + 14.;
        let mut v: Vec<f64> = [0, 2, 4].iter().map(|k| { let n = self.note(step + k); n + 12. * ((middle - n) / 12.).round() }).collect();
        // One bright color note above, taken from the scale.
        v.push(self.note(step + if self.mood.scale[2] == 3 { 6 } else { 1 }) + 12.);
        v.sort_by(f64::total_cmp);
        v
    }

    /// Every sixteenth of the film: (bar number, step in the bar, steps in the bar, exact bar position).
    fn grid(&self) -> Vec<(usize, usize, usize, f64)> {
        let mut out = Vec::new();
        let mut bar = 0;
        while (bar as f64) < self.bars {
            let n = self.tempo.beats_in(bar as f64) as usize * 4;
            out.extend((0..n).map(|k| (bar, k, n, bar as f64 + k as f64 / n as f64)).filter(|g| g.3 < self.bars - 1e-9));
            bar += 1;
        }
        out
    }

    /// Kicks also push the other instruments down, so their times are worked out first.
    pub fn kicks(&self) -> Vec<(f64, f32)> {
        let m = &self.mood;
        self.grid().into_iter().filter_map(|(_, k, n, at)| {
            let e = self.energy(at) * m.drums;
            let ending = self.section(at) == "ending";
            let hit = if ending || e < 0.2 { false } else if e < 0.5 { k == 0 || (k == 10 && n == 16) } else if m.name == "bold" || e > 0.8 { k % 4 == 0 } else { k == 0 || k == n / 2 || (k == 11 && n == 16) };
            hit.then(|| (self.time(at), if k == 0 { 1. } else { 0.8 }))
        }).chain([(self.time(self.sections.last().map_or(0., |s| s.bar)), 1.)]).collect()
    }

    pub fn chords(&self, to: &mut Stereo) {
        let mut dice = Dice::new(self.seed, "chords");
        for c in &self.chords {
            let (from, end, e, voices) = (self.time(c.bar), self.time(c.end), self.energy(c.bar), self.voicing(c.step));
            for (i, n) in voices.iter().enumerate() {
                let side = i as f32 / 1.5 - 1.;
                s::pad(to, At { time: from, level: 0.12 + 0.05 * e, side: side * 0.5 }, *n, end - from, self.mood.open * (0.45 + 0.75 * e), &mut dice);
                // The hand rolls the chord a little, from the bottom up.
                let roll = i as f64 * 0.011;
                s::keys(to, At { time: from + roll, level: 0.34 * self.mood.keys * (0.65 + 0.4 * e), side: side * 0.4 }, *n, (end - from).min(4.));
            }
            // A second, lighter touch inside the bar once things are moving.
            let half = c.bar + (c.end - c.bar) * 0.625;
            if e > 0.55 && c.end - c.bar >= 0.99 && self.section(c.bar) != "ending" {
                for (i, n) in voices.iter().enumerate().skip(1) {
                    s::keys(to, At { time: self.time(half), level: 0.18 * self.mood.keys, side: i as f32 * 0.3 - 0.5 }, *n, 0.9);
                }
            }
        }
    }

    pub fn bass(&self, to: &mut Stereo) {
        for c in &self.chords {
            let e = self.energy(c.bar);
            let mut n = self.note(c.step);
            while n > 45. { n -= 12. }
            while n < 31. { n += 12. }
            if self.section(c.bar) == "ending" || e < 0.45 {
                s::bass(to, At { time: self.time(c.bar), level: if e < 0.45 { 0.2 } else { 0.34 }, side: 0. }, n, (self.time(c.end) - self.time(c.bar)).min(3.6));
                continue;
            }
            for (_, k, _, at) in self.grid().into_iter().filter(|g| g.3 >= c.bar - 1e-9 && g.3 < c.end - 1e-9) {
                let play = match self.mood.name { "bold" => k % 2 == 0, "calm" | "tense" => k == 0 || k == 10, _ => [0, 3, 6, 10, 14].contains(&k) };
                if play {
                    let up = if k == 14 && e > 0.8 { 12. } else { 0. };
                    s::bass(to, At { time: self.time(at), level: if k == 0 { 0.36 } else { 0.27 }, side: 0. }, n + up, if self.mood.name == "bold" { 0.13 } else { 0.24 });
                }
            }
        }
    }

    pub fn melody(&self, to: &mut Stereo) {
        let mut dice = Dice::new(self.seed, "melody");
        let ending = self.sections.last().unwrap().bar;
        for (bar, k, n, at) in self.grid() {
            let (e, chord, time) = (self.energy(at), self.chord_at(at).step, self.time(at));
            if at >= ending - 1e-9 {
                continue;
            }
            // The broken chord underneath.
            if e > 0.5 && self.arp.contains(&(k % 16)) {
                let i = self.arp.iter().position(|a| *a == k % 16).unwrap() as i32;
                let place = [0, 1, 2, 3, 2, 1][i as usize % 6];
                let note = self.note(chord + [0, 2, 4, 7][place as usize]) + 12.;
                s::pluck(to, At { time: time + dice.roll() * 0.004, level: self.mood.pluck * (0.15 + 0.08 * e) * (0.8 + 0.3 * dice.roll() as f32), side: if i % 2 == 0 { -0.45 } else { 0.45 } }, note);
            }
            // The tune, heard bare at first, then above everything at the height.
            if n == 16 || k < 16 {
                let spot = (bar % 2) * 16 + k;
                if let Some((_, step, level)) = self.motif.iter().find(|m| m.0 == spot) {
                    // On strong beats it settles on a note of the chord.
                    let own = if k % 8 == 0 { [0, 2, 4, 7][(*step).rem_euclid(4) as usize] } else { *step };
                    let note = self.note(chord + own) + 24.;
                    let loud = if self.section(at) == "lift" { 0.17 } else { 0.24 };
                    if self.section(at) != "opening" || bar % 2 == 0 || k < 8 {
                        s::keys(to, At { time, level: loud * level, side: 0.12 }, note, 1.2);
                        if e > 0.9 {
                            s::bell(to, At { time, level: 0.05 * level, side: -0.2 }, note + 12.);
                        }
                    }
                }
            }
        }
        // The last phrase climbs the home chord and stops, leaving it to ring.
        let beat = 1. / self.tempo.beats_in(ending);
        for (i, step) in [0, 4, 7, 9, 11].into_iter().enumerate() {
            let at = ending + i as f64 * beat / 2.;
            if at < self.bars - beat {
                s::keys(to, At { time: self.time(at), level: 0.3 - 0.03 * i as f32, side: i as f32 * 0.2 - 0.4 }, self.note(step) + 12., 3.);
            }
        }
        s::bell(to, At { time: self.time(ending), level: 0.12, side: 0.2 }, self.note(7) + 24.);
    }

    pub fn rhythm(&self, to: &mut Stereo) {
        let m = &self.mood;
        for (t, v) in self.kicks() {
            s::kick(to, At { time: t, level: 0.62 * v, side: 0. }, 1.);
        }
        let mut dice = Dice::new(self.seed, "rhythm");
        for (bar, k, n, at) in self.grid() {
            let e = self.energy(at) * m.drums;
            if self.section(at) == "ending" || e < 0.12 {
                continue;
            }
            // Late sixteenths lean back a touch.
            let late = if k % 2 == 1 { 0.012 } else { 0. };
            let at_time = At { time: self.time(at) + late, level: 0., side: 0. };
            let seed = self.seed ^ (bar * 64 + k) as u64;
            let push = [0.4, 0.22, 0.85, 0.3][k % 4] * (0.85 + 0.3 * dice.roll() as f32);
            if e > 0.3 {
                s::shaker(to, At { level: 0.16 * push * (0.5 + e), side: 0.35, ..at_time }, seed);
            }
            if e > 0.55 && k % 4 == 2 {
                s::hat(to, At { level: 0.11, side: -0.3, ..at_time }, if k == n - 2 { 0.07 } else { 0.028 }, seed);
            }
            if e > 0.45 && (k == n / 4 || k == n / 4 * 3) {
                if m.name == "bold" { s::snare(to, At { level: 0.4, ..at_time }, seed) } else { s::clap(to, At { level: 0.2 + 0.08 * e, side: 0.05, ..at_time }, seed) }
            }
        }
        // A short run into each new section.
        for next in self.sections.iter().skip(1) {
            let beat = 1. / self.tempo.beats_in(next.bar - 0.01);
            for i in 0..4 {
                let at = next.bar - beat + i as f64 * beat / 4.;
                if at > 0. && m.drums > 0.3 {
                    s::snare(to, At { time: self.time(at), level: 0.09 + 0.05 * i as f32, side: i as f32 * 0.2 - 0.3 }, self.seed + i);
                }
            }
        }
    }

    pub fn texture(&self, to: &mut Stereo) {
        let end = self.time(self.bars);
        s::air(to, At { time: 0., level: 0.02 + 0.045 * self.mood.air, side: 0. }, end, 300., 1500., self.seed);
        for (i, next) in self.sections.iter().enumerate().skip(1) {
            let at = self.time(next.bar);
            let long = (self.time(next.bar) - self.time((next.bar - 1.).max(0.))).min(at);
            s::sweep(to, At { time: at - long, level: 0.1 + 0.03 * i as f32, side: 0. }, long * 1.12, 0.89, 500., 5200., self.seed + i as u64);
            s::hat(to, At { time: at, level: 0.13, side: 0.2 }, 0.45, self.seed + 40 + i as u64);
        }
        // Cuts inside a section get a small light, so every change of picture is felt.
        for cut in self.cuts.iter().filter(|c| !self.sections.iter().any(|s| (s.bar - *c).abs() < 1e-6)) {
            s::bell(to, At { time: self.time(*cut), level: 0.085, side: 0.3 }, self.note(self.chord_at(*cut).step + 4) + 24.);
            s::kick(to, At { time: self.time(*cut), level: 0.3, side: 0. }, 0.9);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_two_chord_orders_are_the_same_loop() {
        for mood in super::MOODS {
            for (i, a) in mood.orders.iter().enumerate() {
                for b in &mood.orders[..i] {
                    assert!(!(0..4).any(|k| (0..4).all(|n| a[n] == b[(n + k) % 4])), "{}: {a:?} and {b:?}", mood.name);
                }
            }
        }
    }
}
