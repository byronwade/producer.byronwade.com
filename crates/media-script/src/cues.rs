//! "BASECAMP" on a line of its own looks just like the name of someone who speaks, and no rule can
//! tell them apart. So a name with words under it stays a speaker, and unless the writer marked it
//! as a name, the reader is asked. One answer settles a name for the whole script.
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// A line in capitals that was read as a name.
pub struct Found {
    /// Its place in the list of elements.
    pub at: usize,
    /// "NAME: words" on one line.
    pub inline: bool,
    /// Marked as a name by its position or by the writer.
    pub sure: bool,
}

/// What a person said about names in capitals. This beats every rule.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Answers {
    pub speakers: Vec<String>,
    pub places: Vec<String>,
}

pub fn key(name: &str) -> String {
    plain(cue(name).0.as_str()).to_uppercase()
}

impl Answers {
    pub fn is_empty(&self) -> bool {
        self.speakers.is_empty() && self.places.is_empty()
    }

    pub fn speaks(&self, name: &str) -> bool {
        self.speakers.iter().any(|n| key(n) == key(name))
    }

    /// Names that the two sets of answers do not agree on.
    pub fn differ(&self, other: &Answers) -> Vec<String> {
        let one = |a: &Answers| a.speakers.iter().map(|n| (key(n), true)).chain(a.places.iter().map(|n| (key(n), false))).collect::<HashSet<_>>();
        one(self).symmetric_difference(&one(other)).map(|x| x.0.clone()).collect()
    }

    /// Newer answers replace older ones about the same name.
    pub fn add(&mut self, newer: Answers) {
        let said: HashSet<String> = newer.speakers.iter().chain(&newer.places).map(|n| key(n)).collect();
        for (list, more) in [(&mut self.speakers, newer.speakers), (&mut self.places, newer.places)] {
            list.retain(|n| !said.contains(&key(n)));
            list.extend(more);
        }
    }
}

/// A name that the script alone does not settle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Unsure {
    pub name: String,
    pub lines: Vec<usize>,
    /// "speaker" or "place", which also covers times and labels.
    pub read_as: String,
    pub question: String,
}

/// How writers mark a voice: "MARA (V.O.)", "MARA (CONT'D)". "BASECAMP (NIGHT)" is no such mark.
fn voice(extension: &str) -> bool {
    let bare: String = extension.chars().filter(|c| c.is_alphabetic() || *c == ',').collect();
    const VOICES: [&str; 14] = ["VO", "OS", "OC", "OOV", "CONT", "CONTD", "CONTINUED", "CONTINUING", "VOICE", "VOICEOVER", "OFF", "OFFSCREEN", "OFFCAMERA", "OFFSTAGE"];
    bare.split(',').any(|x| VOICES.contains(&x))
}

/// Turn names that are places back into action, and say which names are in doubt.
pub fn settle(elements: Vec<Element>, found: &[Found], answers: &Answers) -> (Vec<Element>, Vec<Unsure>, Vec<String>) {
    let mut groups: Vec<(String, Vec<&Found>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for f in found {
        let name = elements[f.at].speaker.as_deref().map(key).unwrap_or_default();
        let i = *index.entry(name.clone()).or_insert(groups.len());
        if i == groups.len() {
            groups.push((name, vec![]));
        }
        groups[i].1.push(f);
    }
    let of = |names: &[String]| names.iter().map(|n| key(n)).collect::<HashSet<_>>();
    let (speakers, placed) = (of(&answers.speakers), of(&answers.places));
    let mut places: HashMap<usize, bool> = HashMap::new();
    let (mut unsure, mut asked, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
    for (name, all) in &groups {
        let marked = |f: &&Found| f.sure || elements[f.at].dual.is_some() || elements[f.at].extension.as_deref().is_some_and(voice);
        let settled = placed.contains(name);
        if !settled && (speakers.contains(name) || all.iter().any(marked)) {
            continue;
        }
        // "MOMENTS LATER". One word alone, such as DAWN or MIDNIGHT, can be somebody's name.
        let time = is_time(name) && (name.contains(' ') || name == "LATER");
        // After a label used once, the words often go on in small letters.
        let label = matches!(all[..], [f] if f.inline && elements.get(f.at + 1).is_some_and(|e| e.text.starts_with(char::is_lowercase)));
        let place = settled || time || label;
        if place {
            places.extend(all.iter().map(|f| (f.at, f.inline)));
        }
        if settled {
            continue;
        }
        let lines: Vec<usize> = all.iter().map(|f| elements[f.at].line).collect();
        let times = if lines.len() > 1 { format!(" It is used {} times.", lines.len()) } else { String::new() };
        let (read, ask) = if place { ("a place, a time or a label", "Is that right?".into()) } else { ("someone who speaks", format!("Does \"{name}\" speak?")) };
        let question = format!("Line {}: \"{name}\" was read as {read}.{times} {ask}", lines[0]);
        if !place {
            asked.push(name.as_str());
        } else if label {
            warnings.push(question.clone());
        }
        unsure.push(Unsure { name: name.clone(), lines, read_as: if place { "place" } else { "speaker" }.into(), question });
    }
    if !asked.is_empty() {
        let more = if asked.len() > 12 { format!(" and {} more", asked.len() - 12) } else { String::new() };
        let shown = asked[..asked.len().min(12)].join(", ");
        warnings.push(format!("Read as people who speak: {shown}{more}. Places and labels in capitals look the same, so check this list."));
    }
    for n in answers.speakers.iter().chain(&answers.places).filter(|n| !index.contains_key(&key(n))) {
        warnings.push(format!("You answered for \"{n}\", but nothing in this script was read as that name."));
    }
    if places.is_empty() {
        return (elements, unsure, warnings);
    }
    let mut out: Vec<Element> = Vec::with_capacity(elements.len());
    let mut open: Option<&str> = None;
    for (i, mut e) in elements.into_iter().enumerate() {
        if let Some(inline) = places.get(&i) {
            (e.kind, e.speaker, e.extension, e.dual) = (Kind::Action, None, None, None);
            open = Some(if *inline { ": " } else { "\n" });
            out.push(e);
        } else if let Some(between) = open.filter(|_| e.speaker.is_some() && e.kind != Kind::Character) {
            let to = out.last_mut().unwrap();
            to.text += between;
            let shift = to.text.len();
            to.text += &e.text;
            to.spans.extend(e.spans.iter().map(|s| Span { at: s.at + shift, ..*s }));
            to.end_line = e.end_line;
            to.revision = to.revision.take().or(e.revision);
            open = Some("\n");
        } else {
            open = None;
            out.push(e);
        }
    }
    (out, unsure, warnings)
}
