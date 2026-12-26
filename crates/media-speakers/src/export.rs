//! Turns and words as files other programs can read. Never includes the private voice map.
use crate::{
    document::{room_for, write_new, Document},
    reliability::UNSURE,
};
use media_core::{media_file, originals::Originals, Result};
use serde_json::{json, Value};
use std::{fmt::Write, path::Path};

const FORMATS: [&str; 5] = ["words", "text", "table", "rttm", "captions"];

fn name_of(format: &str) -> &'static str {
    match format {
        "words" => "speaker-words.json",
        "text" => "speakers.txt",
        "table" => "speakers.csv",
        "rttm" => "speakers.rttm",
        _ => "speakers.vtt",
    }
}

fn clock(seconds: f64) -> String {
    let ms = (seconds * 1000.).round() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Words in a row by one speaker.
struct Line {
    speaker: Option<String>,
    start: f64,
    end: f64,
    text: String,
    check: bool,
}

/// `short` keeps lines small enough for captions.
fn lines(doc: &Document, short: bool) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for w in &doc.words {
        // A line break inside a word would end a caption early.
        let word = w.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let check = w.speaker.is_none() || w.uncertainty.is_none_or(|u| u >= UNSURE);
        let same = |l: &&mut Line| {
            l.speaker == w.speaker && w.start - l.end < if short { 1. } else { 4. }
                && !(short && (l.text.chars().count() + word.chars().count() > 80 || w.end - l.start > 6.))
        };
        match out.last_mut().filter(same) {
            Some(l) => {
                l.text += " ";
                l.text += &word;
                l.end = l.end.max(w.end);
                l.check |= check;
            }
            None => out.push(Line { speaker: w.speaker.clone(), start: w.start, end: w.end, text: word, check }),
        }
    }
    out
}

fn cell(text: &str) -> String {
    // A spreadsheet would run a name that starts like a formula.
    let guard = if text.starts_with(['=', '+', '-', '@']) { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    let doc = Document::open(config)?;
    let originals = Originals::of(media_file(&config["speakers_file"]));
    let mut formats: Vec<&str> = match &config["formats"] {
        Value::Null => FORMATS.iter().copied().filter(|f| !doc.words.is_empty() || !matches!(*f, "words" | "captions")).collect(),
        Value::Array(a) if !a.is_empty() => a.iter()
            .map(|f| FORMATS.into_iter().find(|k| f == k).ok_or(format!("formats can hold {}", FORMATS.join(", "))))
            .collect::<std::result::Result<_, _>>()?,
        _ => return Err(format!("formats can hold {}", FORMATS.join(", "))),
    };
    let mut seen = Vec::new();
    formats.retain(|f| !seen.contains(f) && { seen.push(*f); true });
    if doc.words.is_empty() && formats.iter().any(|f| matches!(*f, "words" | "captions")) {
        return Err("Word and caption files need a transcript. Run diarize again with one.".into());
    }
    room_for(output, &formats.iter().map(|f| name_of(f)).collect::<Vec<_>>())?;
    let who = |id: &Option<String>| id.as_ref().map_or("Unknown speaker".into(), |s| doc.label(s));
    let mut files = Vec::new();
    for format in formats {
        let mut text = String::new();
        match format {
            "words" => {
                // The shape media-captions reads, with the speaker's name on every word.
                let words: Vec<Value> = doc.words.iter().map(|w| {
                    let label = w.speaker.as_ref().map(|s| doc.label(s));
                    json!({"text": w.text, "start": w.start, "end": w.end, "confidence": w.confidence, "speaker": label,
                        "speaker_id": w.speaker, "speaker_uncertainty": w.uncertainty})
                }).collect();
                text = json!({"source": doc.source, "words": words}).to_string();
            }
            "text" if doc.words.is_empty() => {
                for t in &doc.turns {
                    let check = if t.uncertainty.is_none_or(|u| u >= UNSURE) { " (check speaker)" } else { "" };
                    let _ = writeln!(text, "[{} to {}] {}{check}", clock(t.start), clock(t.end), doc.label(&t.speaker));
                }
            }
            "text" => {
                for l in lines(&doc, false) {
                    let check = if l.check { " (check speaker)" } else { "" };
                    let _ = writeln!(text, "[{}] {}{check}: {}\n", clock(l.start), who(&l.speaker), l.text);
                }
            }
            "table" => {
                text = "\u{feff}turn,speaker,name,start,end,uncertainty,overlap,decided by\r\n".into();
                for t in &doc.turns {
                    let name = doc.speakers.iter().find(|s| s.id == t.speaker).and_then(|s| s.name.as_deref()).unwrap_or("");
                    let unsure = t.uncertainty.map_or(String::new(), |u| u.to_string());
                    let _ = write!(text, "{},{},{},{},{},{unsure},{},{}\r\n", t.id, t.speaker, cell(name), t.start, t.end, t.overlap, t.by);
                }
            }
            "rttm" => {
                for t in &doc.turns {
                    let label = doc.label(&t.speaker).split_whitespace().collect::<Vec<_>>().join("_");
                    let _ = writeln!(text, "SPEAKER recording {} {:.3} {:.3} <NA> <NA> {label} <NA> <NA>", doc.track + 1, t.start, t.end - t.start);
                }
            }
            _ => {
                let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                text = "WEBVTT\n\n".into();
                for l in lines(&doc, true) {
                    let end = l.end.max(l.start + 0.1);
                    let _ = writeln!(text, "{} --> {}\n<v {}>{}</v>\n", clock(l.start), clock(end), safe(&who(&l.speaker)), safe(&l.text));
                }
            }
        }
        let file = output.join(name_of(format));
        write_new(&file, &text)?;
        files.push(json!({"format": format, "file": file}));
    }
    let open = doc.speakers.iter().filter(|s| s.name.is_none()).map(|s| s.id.clone()).collect::<Vec<_>>();
    let check = doc.turns.iter().filter(|t| t.by == "program" && t.uncertainty.is_none_or(|u| u >= UNSURE)).count();
    let mut result = json!({"preset": "export-speakers", "project": doc.project, "revision": doc.revision, "files": files, "speakers_without_name": open,
        "turns_to_check": check});
    originals.record(&mut result);
    Ok(result)
}
