//! What a person should know before trusting the turns. Worked out again after every edit, so a
//! warning goes away once it no longer applies.
use crate::document::{Document, Turn};
use serde::{Deserialize, Serialize};

/// Turns at least this uncertain should be checked first.
pub const UNSURE: f64 = 0.3;
/// One voice against itself gives about 0. On the tuning lines the two most alike test voices give
/// 2.6 to 2.7 in noise, and no other two give less than 3.2.
pub const CLOSE: f32 = 3.;

/// All that is kept of how different two voices sound: 1 when nearly the same, 2 when alike, or 3.
pub fn step(difference: f32) -> f32 {
    if difference < CLOSE * 0.4 { 1. } else if difference < CLOSE { 2. } else { 3. }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reliability {
    /// "clear", "mixed" or "poor": how the recording looks to the program, not how right the turns are.
    pub level: String,
    pub reasons: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub text: String,
    /// The result cannot be trusted as a whole.
    pub serious: bool,
}

/// What only the recording can tell, kept so that edits need not listen again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    /// Two speakers and how different they sound, as `step` says.
    pub apart: Vec<(String, String, f32)>,
    /// Speech level over background level, in decibels.
    pub over_noise: Option<f32>,
    pub people_given: bool,
    /// Anything wrong with the file itself.
    pub problems: Vec<Problem>,
}

impl Facts {
    /// Speaker `from` is now part of `into`, which is as close to the others as the closer of the two was.
    pub fn join(&mut self, from: &str, into: &str) {
        for (a, b, _) in &mut self.apart {
            [a, b].into_iter().filter(|s| *s == from).for_each(|s| *s = into.into());
        }
        self.apart.retain(|p| p.0 != p.1);
        self.apart.sort_by(|x, y| x.2.total_cmp(&y.2));
        let mut seen: Vec<[String; 2]> = Vec::new();
        self.apart.retain(|(a, b, _)| {
            let mut pair = [a.clone(), b.clone()];
            pair.sort();
            let new = !seen.contains(&pair);
            seen.push(pair);
            new
        });
    }
}

fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

pub fn judge(doc: &Document) -> Reliability {
    let facts = &doc.facts;
    let mut reasons: Vec<String> = facts.problems.iter().map(|p| p.text.clone()).collect();
    let mut poor = facts.problems.iter().any(|p| p.serious);
    if doc.turns.is_empty() {
        poor = true;
        reasons.push("No speech was found.".into());
    } else {
        let here = |id: &str| doc.speakers.iter().any(|s| s.id == id);
        for (a, b, apart) in facts.apart.iter().filter(|p| p.2 < CLOSE && here(&p.0) && here(&p.1)) {
            poor |= *apart < CLOSE * 0.4;
            reasons.push(format!("Speakers {a} and {b} sound alike, so check for turns given to the wrong one."));
        }
        if doc.speakers.len() >= 4 && !facts.people_given {
            reasons.push("With four or more people, two of them may share a letter. Give the number of people if you know it.".into());
        }
        if facts.over_noise.is_some_and(|n| n < 12.) {
            poor |= facts.over_noise.is_some_and(|n| n < 6.);
            reasons.push("There is a lot of background sound.".into());
        }
        let brief: Vec<&str> = doc.speakers.iter().filter(|s| s.seconds < 6.).map(|s| s.id.as_str()).collect();
        if !brief.is_empty() {
            reasons.push(format!("There are only a few seconds of speaker {}.", list(&brief)));
        }
        let time: f64 = doc.turns.iter().map(|t| t.end - t.start).sum::<f64>().max(1e-3);
        let share = |part: &dyn Fn(&Turn) -> f64| doc.turns.iter().map(|t| part(t) * (t.end - t.start)).sum::<f64>() / time;
        if share(&|t| f64::from(t.uncertainty.is_some_and(|u| u >= UNSURE))) > 0.15 {
            poor = true;
            reasons.push("Many turns are close to a guess.".into());
        }
        if share(&|t| t.overlap) > 0.15 {
            reasons.push("People often talk over each other, which is the least certain part.".into());
        }
    }
    let level = if poor { "poor" } else if reasons.is_empty() { "clear" } else { "mixed" };
    let note = if doc.trained_model {
        "These turns came from another speaker engine. Check them before you publish."
    } else {
        "Found without a trained voice model, by how each voice sounds in this recording. In 42 made-up \
         conversations between computer voices, mistakes added up to 11.2% of the talking time, or 8.8% when the number of \
         people was given. Without it, the number of people was right in 32 of 42. Of the turns that are not marked for \
         checking, 7.3% of the time was wrong. It was set up on the same six voices, and real people have not been measured. They \
         will be harder: similar voices, laughter, shouting, music and echo all cause mistakes. Listen through the turns \
         before you publish."
    };
    Reliability { level: level.into(), reasons, note: note.into() }
}
