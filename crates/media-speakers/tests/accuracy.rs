//! Diarization error rate on labeled conversations. The voices are computer voices, which
//! hold their pitch, distance and mood far better than people do. Real recordings score worse.
mod common;
use common::{score::*, *};
use serde_json::{json, Value};

pub struct Outcome {
    pub full: Score,
    pub collar: Score,
    pub people: usize,
    pub overlap: f64,
    pub result: Value,
    pub talk: Talk,
}

fn found(r: &Value) -> Vec<(usize, f64, f64)> {
    r["turns"].as_array().unwrap_or_else(|| panic!("{r}")).iter()
        .map(|t| ((t["speaker"].as_str().unwrap().as_bytes()[0] - b'A') as usize, t["start"].as_f64().unwrap(), t["end"].as_f64().unwrap()))
        .collect()
}

fn measure(plan: &Plan, extra: Value) -> Outcome {
    let d = tempfile::tempdir().unwrap();
    let talk = talk(plan);
    let file = d.path().join("talk.wav");
    save(&file, &talk.sound);
    let mut config = json!({"file": file, "project": "test"});
    config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let result = job("diarize", &d.path().join("out"), config);
    let turns = found(&result);
    let full = score(&talk.truth, &turns, plan.seconds, 0.);
    let collar = score(&talk.truth, &turns, plan.seconds, 0.25);
    Outcome { full, collar, people: result["speakers"].as_array().unwrap().len(), overlap: talk.overlap, result, talk }
}

const CASTS: [(&str, &[usize]); 7] = [
    ("David, Zira", &[0, 1]),
    ("David, Mark", &[0, 2]),
    ("David, Zira, Mark", &[0, 1, 2]),
    ("rms, slt, awb", &[3, 4, 5]),
    ("four mixed", &[0, 1, 3, 4]),
    ("five mixed", &[0, 1, 2, 4, 5]),
    ("all six", &[0, 1, 2, 3, 4, 5]),
];

/// Everything one round of cases adds up to.
#[derive(Default)]
struct Sum {
    full: Score,
    collar: Score,
    windows: Score,
    right_count: usize,
    cases: usize,
    /// Seconds with two people at once: real, reported, and both.
    double: [f64; 3],
    /// Seconds of turns that look sure or unsure, and how much of each is wrong.
    sure: [f64; 2],
    unsure: [f64; 2],
}

impl Sum {
    fn add(&mut self, voices: &[usize], o: &Outcome) {
        self.cases += 1;
        self.right_count += (o.people == voices.len()) as usize;
        self.full.add(&o.full);
        self.collar.add(&o.collar);
        if voices.iter().all(|v| *v < 3) {
            self.windows.add(&o.full);
        }
        let turns = found(&o.result);
        let steps = o.talk.sound.len() * 100 / RATE;
        let busy = |list: &Turns| {
            let mut n = vec![0u8; steps];
            for (_, a, b) in list {
                n[((a * 100.) as usize).min(steps)..((b * 100.) as usize).min(steps)].iter_mut().for_each(|v| *v += 1);
            }
            n
        };
        for (real, said) in busy(&o.talk.truth).into_iter().zip(busy(&turns)) {
            let (real, said) = (real > 1, said > 1);
            for (d, yes) in self.double.iter_mut().zip([real, said, real && said]) {
                *d += yes as u8 as f64 / 100.;
            }
        }
        for ((who, a, b), t) in turns.iter().zip(o.result["turns"].as_array().unwrap()) {
            let right: f64 = o.talk.truth.iter().filter(|t| Some(t.0) == o.full.names[*who]).map(|t| (t.2.min(*b) - t.1.max(*a)).max(0.)).sum();
            let into = if t["check"] == true { &mut self.unsure } else { &mut self.sure };
            into[0] += b - a;
            into[1] += (b - a - right).max(0.);
        }
    }
    fn show(&self, name: &str) {
        let of = |a: f64, b: f64| 100. * a / b.max(1e-9);
        println!("{name}\n  everything      {}\n  0.25 s collar   {}\n  Windows voices  {}", self.full.show(), self.collar.show(), self.windows.show());
        println!("  right number of people {}/{}", self.right_count, self.cases);
        println!("  two at once: {:.0} s real, {:.0} s reported, {:.0}% found, {:.0}% of reports right", self.double[0], self.double[1], of(self.double[2], self.double[0]), of(self.double[2], self.double[1]));
        println!("  sure turns {:.0} s, {:.1}% wrong. Turns to check {:.0} s, {:.1}% wrong", self.sure[0], of(self.sure[1], self.sure[0]), self.unsure[0], of(self.unsure[1], self.unsure[0]));
    }
}

fn round(script: &str, seeds: std::ops::Range<u64>, seconds: f64, given: bool) -> Sum {
    let mut sum = Sum::default();
    for (name, voices) in CASTS {
        for seed in seeds.clone() {
            for noise in [20., 10.] {
                let extra = if given { json!({"people": voices.len()}) } else { json!({}) };
                let o = measure(&Plan { voices, script, seed, seconds, overlap: 0.3, noise }, extra);
                println!("{name:17} {noise} dB: {} people {}/{}, {:.0}% overlap, {}", o.full.show(), o.people, voices.len(), 100. * o.overlap, o.result["reliability"]["level"]);
                sum.add(voices, &o);
            }
        }
    }
    sum
}

/// These lines and seeds did not set any threshold. The six voices did, though, so this says
/// nothing about how well an unknown voice does.
#[test]
fn turns_match_labeled_conversations() {
    let sum = round("held", 501..502, 150., false);
    sum.show("Number of people not given");
    assert!(sum.full.der() < 0.15 && sum.collar.der() < 0.10 && sum.windows.der() < 0.15);
    assert!(sum.right_count * 10 >= sum.cases * 7);
    // The uncertainty has to mean something.
    assert!(sum.unsure[1] / sum.unsure[0].max(1.) > 3. * sum.sure[1] / sum.sure[0]);
}

#[test]
fn turns_match_when_the_number_of_people_is_given() {
    let sum = round("held", 501..502, 150., true);
    sum.show("Number of people given");
    assert!(sum.full.der() < 0.15 && sum.right_count * 10 >= sum.cases * 8);
}

#[test]
fn listening_for_two_at_once_loses_less_speech() {
    let (mut with, mut without) = (Sum::default(), Sum::default());
    for (voices, seed) in [(&[DAVID, ZIRA][..], 511), (&[DAVID, ZIRA, MARK], 512), (&[3, 4, 5], 513)] {
        let plan = Plan { voices, script: "held", seed, seconds: 150., overlap: 0.7, noise: 20. };
        with.add(voices, &measure(&plan, json!({})));
        without.add(voices, &measure(&plan, json!({"overlap": false})));
    }
    with.show("Overlap on, people interrupt each other often");
    without.show("Overlap off");
    assert_eq!(without.double[1], 0.);
    assert!(with.full.missed < 0.6 * without.full.missed && with.full.der() < without.full.der());
    assert!(with.double[2] / with.double[0] > 0.5 && with.double[2] / with.double[1] > 0.5);
}

/// Three rounds of new conversations, for a steadier number. These are the figures people are shown.
#[test]
#[ignore = "slow: 84 conversations"]
fn more_conversations() {
    let (alone, given) = (round("held", 601..604, 150., false), round("held", 601..604, 150., true));
    alone.show("Number of people not given");
    given.show("Number of people given");
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("talk.wav");
    save(&file, &talk(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 601, seconds: 30., overlap: 0., noise: 20. }).sound);
    let r = job("diarize", &d.path().join("out"), json!({"file": file, "project": "test"}));
    let note = r["reliability"]["note"].as_str().unwrap();
    for figure in [
        format!("In {} made-up conversations", alone.cases),
        format!("added up to {:.1}% of the talking time, or {:.1}% when", 100. * alone.full.der(), 100. * given.full.der()),
        format!("was right in {} of {}.", alone.right_count, alone.cases),
        format!("checking, {:.1}% of the time was wrong", 100. * alone.sure[1] / alone.sure[0]),
    ] {
        assert!(note.contains(&figure), "{figure} is not in: {note}");
    }
}

/// Computer voices never change mood. Here one person puts on a second voice, 18% higher in
/// pitch and tone, as an actor or an excited streamer might.
#[test]
#[ignore = "known limit"]
fn one_person_with_two_voices_stays_one_person() {
    let d = tempfile::tempdir().unwrap();
    let mut wrong = Vec::new();
    for voice in [DAVID, ZIRA, MARK] {
        let usual = talk(&Plan { voices: &[voice], script: "held", seed: 521, seconds: 60., overlap: 0., noise: 20. }).sound;
        let high: Vec<f64> = (0..(usual.len() as f64 / 1.18) as usize - 1).map(|i| {
            let at = i as f64 * 1.18;
            let (k, part) = (at as usize, at.fract());
            usual[k] * (1. - part) + usual[(k + 1).min(usual.len() - 1)] * part
        }).collect();
        let file = d.path().join(format!("{voice}.wav"));
        save(&file, &[usual, high].concat());
        let r = job("diarize", &d.path().join(format!("o{voice}")), json!({"file": file, "project": "test"}));
        let n = r["speakers"].as_array().unwrap().len();
        println!("{}: {n} people", VOICES[voice]);
        if n != 1 {
            wrong.push(VOICES[voice]);
        }
    }
    assert!(wrong.is_empty(), "taken for two people: {wrong:?}");
}

/// Prints the numbers used to choose settings, on the tuning script only.
#[test]
#[ignore = "for choosing settings"]
fn tune() {
    for given in [false, true] {
        round("tune", 1..3, 150., given).show(if given { "given" } else { "not given" });
    }
}
