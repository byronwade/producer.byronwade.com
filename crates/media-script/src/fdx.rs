//! Final Draft's XML. Lines are those of the .fdx file itself.
use crate::{cues::{self, Answers, Found}, model::*};
use media_core::Result;
use quick_xml::{
    events::{BytesStart, Event},
    Reader,
};
use std::collections::HashMap;

fn attribute(tag: &BytesStart, key: &str) -> Option<String> {
    let a = tag.attributes().flatten().find(|a| a.key.as_ref() == key)?;
    let raw = a.value.as_ref();
    Some(quick_xml::escape::unescape(raw).map_or_else(|_| raw.to_string(), |s| s.into_owned()))
}

struct Paragraph {
    kind: Kind,
    rich: Rich,
    number: Option<String>,
    revision: Option<String>,
    dual: Option<u8>,
    depth: usize,
}

pub fn read(source: &str, answers: &Answers) -> Result<Script> {
    let broken = |line: usize, e: &dyn std::fmt::Display| format!("This Final Draft file is damaged near line {line}: {e}");
    // Byte offset of the start of each line.
    let starts: Vec<usize> = std::iter::once(0).chain(source.match_indices('\n').map(|m| m.0 + 1)).collect();
    // Texts arrive in file order, so counting continues from the last one instead of from the start
    // of the line. Some exports put the whole script on one line.
    let mut last = (0, 0, 1);
    let mut place = |at: usize| {
        let row = starts.partition_point(|s| *s <= at) - 1;
        let (from, column) = if last.0 == row && last.1 <= at { (last.1, last.2) } else { (starts[row], 1) };
        let column = column + source[from..at].chars().count();
        last = (row, at, column);
        (row + 1, column)
    };
    let mut reader = Reader::from_str(source);
    let mut stack: Vec<String> = Vec::new();
    let mut open: Vec<Paragraph> = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut speaker: Option<String> = None;
    let (mut root, mut text_run, mut side) = (false, false, None);
    loop {
        let from = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| broken(starts.partition_point(|s| *s <= from), &e))?;
        let to = reader.buffer_position() as usize;
        let content = stack.len() >= 2 && stack[0] == "FinalDraft" && stack[1] == "Content";
        match event {
            Event::Start(ref t) | Event::Empty(ref t) => {
                let empty = matches!(event, Event::Empty(_));
                let name = t.name().as_ref().to_string();
                let parent = stack.last().map(String::as_str).unwrap_or_default();
                root |= stack.is_empty() && name == "FinalDraft";
                match name.as_str() {
                    "Paragraph" if content && (stack.len() == 2 || parent == "DualDialogue") => {
                        let kind = attribute(t, "Type").unwrap_or_default();
                        let kind = match kind.as_str() {
                            "Scene Heading" => Kind::Heading,
                            "Character" => Kind::Character,
                            "Parenthetical" => Kind::Parenthetical,
                            "Dialogue" => Kind::Dialogue,
                            "Transition" => Kind::Transition,
                            "Shot" => Kind::Shot,
                            "Singing" | "Lyrics" => Kind::Lyric,
                            "New Act" | "End of Act" | "Act Break" | "Outline 1" | "Outline 2" | "Outline 3" | "Outline 4" => Kind::Section,
                            "Outline Body" => Kind::Synopsis,
                            "Action" | "General" | "Cast List" | "" => Kind::Action,
                            other => {
                                if !unknown.iter().any(|u| u == other) {
                                    unknown.push(other.into());
                                }
                                Kind::Action
                            }
                        };
                        if !empty {
                            let number = attribute(t, "Number").filter(|n| !n.is_empty());
                            open.push(Paragraph { kind, rich: Rich::default(), number, revision: None, dual: side, depth: stack.len() });
                        }
                    }
                    "DualDialogue" if content => side = Some(0),
                    // Only the paragraph's own words: notes and stored omitted scenes nest deeper.
                    "Text" if !empty && open.last().is_some_and(|p| p.depth + 1 == stack.len()) => {
                        text_run = true;
                        if let Some(id) = attribute(t, "RevisionID").filter(|r| r != "0" && !r.is_empty()) {
                            open.last_mut().unwrap().revision = Some(id);
                        }
                    }
                    "Revision" => {
                        if let (Some(id), Some(name)) = (attribute(t, "ID"), attribute(t, "Name")) {
                            names.insert(id, name);
                        }
                    }
                    _ => {}
                }
                if !empty {
                    stack.push(name);
                }
            }
            Event::Text(_) | Event::CData(_) if text_run => {
                let cdata = matches!(event, Event::CData(_));
                let (from, to) = if cdata { (from + 9, to - 3) } else { (from, to) };
                let (line, column) = place(from);
                open.last_mut().unwrap().rich.push(&source[from..to], line, column);
            }
            Event::GeneralRef(ref r) if text_run => {
                let (line, column) = place(from);
                let c = match r.resolve_char_ref() {
                    Ok(Some(c)) => c,
                    _ => match r.as_ref() {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        _ => '\u{fffd}',
                    },
                };
                open.last_mut().unwrap().rich.push(c.encode_utf8(&mut [0; 4]), line, column);
            }
            Event::End(ref t) => {
                stack.pop();
                match t.name().as_ref() {
                    "Text" => text_run = false,
                    "DualDialogue" => side = None,
                    "Paragraph" if open.last().is_some_and(|p| p.depth == stack.len()) => {
                        let p = open.pop().unwrap();
                        let rich = p.rich.trim();
                        if p.kind == Kind::Character {
                            side = side.map(|n| n + 1);
                        } else if !matches!(p.kind, Kind::Dialogue | Kind::Parenthetical | Kind::Lyric) {
                            speaker = None;
                        }
                        // An empty heading still opens a scene, for example an omitted one.
                        if rich.text.is_empty() && !(p.kind == Kind::Heading && p.number.is_some()) {
                            continue;
                        }
                        let bare = rich.spans.is_empty();
                        let mut e = Element::new(p.kind, rich);
                        if bare {
                            e.text = "OMITTED".into();
                            (e.line, _) = place(to);
                            e.end_line = e.line;
                        }
                        if p.kind == Kind::Character {
                            let (who, extension) = cue(&e.text);
                            (speaker, e.extension) = (Some(who), extension);
                        }
                        e.speaker = speaker.clone();
                        e.dual = p.dual.map(|_| side.unwrap_or(1).clamp(1, 2));
                        (e.number, e.revision) = (p.number, p.revision);
                        elements.push(e);
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !root {
        return Err("This XML file is not a Final Draft script".into());
    }
    if !stack.is_empty() {
        return Err("This Final Draft file ends too early. It may not have finished saving.".into());
    }
    for e in &mut elements {
        if let Some(id) = &e.revision {
            e.revision = Some(names.get(id).cloned().unwrap_or_else(|| format!("Revision {id}")));
        }
    }
    let mut warnings: Vec<String> = unknown.iter().map(|u| format!("\"{u}\" paragraphs were read as action.")).collect();
    // The writer marked every name, so nothing is in doubt. A person's answer still counts.
    if !answers.is_empty() {
        let found: Vec<Found> = elements.iter().enumerate().filter(|(_, e)| e.kind == Kind::Character).map(|(at, _)| Found { at, inline: false, sure: true }).collect();
        let (settled, _, more) = cues::settle(elements, &found, answers);
        elements = settled;
        warnings.extend(more);
    }
    Ok(assemble("fdx", vec![], elements, warnings))
}
