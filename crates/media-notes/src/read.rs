//! Reading notes from pasted text, tables, captions and marker lists. A line is never dropped in silence.
use crate::{
    facts::Moment,
    rules::{classify, Class},
    text::{has, tokens, Kind},
    time::{looks_like_time, Clock},
    Result,
};

pub const MOST_NOTES: usize = 20_000;

#[derive(Clone, Debug, Default)]
pub struct Note {
    pub text: String,
    pub author: String,
    /// The time from its own column, caption or marker.
    pub when: Option<Moment>,
    pub trouble: Option<String>,
    pub reading: Option<String>,
    /// A caption's time says when the note was on screen, not what to remove.
    pub on_screen: bool,
    /// The number in front of it in a pasted list, such as "3.".
    pub printed: Option<usize>,
    pub line: usize,
}

#[derive(Debug, Default)]
pub struct Notes {
    pub format: &'static str,
    pub list: Vec<Note>,
    /// Lines that hold no note, with the reason.
    pub skipped: Vec<(usize, String)>,
}

/// Bytes 0x80 to 0x9f as older Windows programs write them.
const WINDOWS: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

pub fn decode(bytes: &[u8]) -> Result<String> {
    let wide = |b: &[u8], join: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.chunks_exact(2).map(|p| join([p[0], p[1]])).collect();
        String::from_utf16(&units).map_err(|_| "This notes file is damaged".to_string())
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] | rest => match std::str::from_utf8(rest) {
            Ok(s) => Ok(s.to_string()),
            // Older Windows programs save accented letters in one byte.
            Err(_) if !rest.contains(&0) => Ok(rest.iter().map(|b| if (0x80..=0x9f).contains(b) { WINDOWS[*b as usize - 0x80] } else { *b as char }).collect()),
            Err(_) => Err("This file does not hold text notes".into()),
        },
    }
}

pub fn read(text: &str, format: &str, clock: &Clock) -> Result<Notes> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let mut notes = match format {
        "text" => plain(&text),
        "csv" => table(&text, clock, true)?.ok_or("This table has no column with notes in it")?,
        "srt" | "vtt" | "captions" => captions(&text, clock),
        "edl" | "markers" => markers(&text, clock),
        "" | "auto" => {
            // One arrow or mark inside a note must not turn the whole list into something else.
            let mut top = text.lines().map(str::trim).filter(|l| !l.is_empty());
            let first = top.next().unwrap_or("");
            let cue = cue_times(first).is_some() || number_only(first) && top.next().is_some_and(|l| cue_times(l).is_some());
            let events = || text.lines().any(|l| event_time(l).is_some() || l.trim_start().starts_with("* LOC:"));
            if cue || first.starts_with("WEBVTT") {
                captions(&text, clock)
            } else if (first.starts_with("TITLE:") || event_time(first).is_some() || first.starts_with("* LOC:")) && events() {
                markers(&text, clock)
            } else {
                match table(&text, clock, false)? {
                    Some(t) => t,
                    None => plain(&text),
                }
            }
        }
        _ => return Err("Choose auto, text, csv, captions or markers".into()),
    };
    if notes.list.len() > MOST_NOTES {
        return Err(format!("Read at most {MOST_NOTES} notes at once"));
    }
    if notes.list.is_empty() {
        return Err("There are no notes in this text".into());
    }
    for n in &mut notes.list {
        if n.text.chars().count() > 4000 {
            return Err(format!("The note on line {} is longer than 4,000 characters. Split it first", n.line));
        }
        n.text = n.text.trim().to_string();
    }
    Ok(notes)
}

fn only_times(line: &str) -> bool {
    let t = tokens(line);
    // A thumbs up or "??" after a time is a note of its own.
    let joins = |mark: &str| mark.chars().all(|c| "-\u{2013}\u{2014}:.,;()[]<>|/@~\u{2192}".contains(c));
    t.iter().any(|t| t.kind == Kind::Number) && t.iter().all(|t| t.kind == Kind::Number && looks_like_time(&t.text) || t.kind == Kind::Mark && joins(&t.text))
}

/// Remove a list mark such as "-", "3." or "[ ]", but never part of a time.
fn unlisted(line: &str) -> &str {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix(['*', '\u{2022}', '\u{25e6}', '\u{25aa}', '\u{b7}']).or_else(|| s.strip_prefix("- ")).or_else(|| s.strip_prefix("\u{2013} ")) {
        s = rest.trim_start();
    }
    let digits = s.trim_start_matches('#').trim_start_matches(|c: char| c.is_ascii_digit());
    if digits.len() < s.len() && !s.starts_with(['.', ')']) {
        if let Some(rest) = digits.strip_prefix(". ").or(digits.strip_prefix(") ")) {
            s = rest.trim_start();
        }
    }
    for mark in ["[ ]", "[x]", "[X]"] {
        s = s.strip_prefix(mark).map_or(s, str::trim_start);
    }
    s
}

fn printed(line: &str) -> Option<usize> {
    let s = line.trim().trim_start_matches('#');
    let end = s.find(|c: char| !c.is_ascii_digit())?;
    (s[end..].starts_with(". ") || s[end..].starts_with(") ")).then(|| s[..end].parse().ok())?
}

fn plain(text: &str) -> Notes {
    let mut notes = Notes { format: "text", ..Default::default() };
    // A time alone on its line belongs to the line right after it.
    let mut time: Option<(usize, String)> = None;
    let alone = |t: (usize, String)| (t.0, format!("There is no note after the time {}", t.1));
    for (i, raw) in text.lines().enumerate() {
        let line = unlisted(raw);
        if line.is_empty() || !line.chars().any(char::is_alphanumeric) {
            notes.skipped.extend(time.take().map(alone));
            if !raw.trim().is_empty() {
                notes.skipped.push((i + 1, "There are no words on this line".into()));
            }
            continue;
        }
        if only_times(line) {
            notes.skipped.extend(time.replace((i + 1, line.to_string())).map(alone));
            continue;
        }
        let times = tokens(line).iter().any(|t| t.kind == Kind::Number && looks_like_time(&t.text));
        // An indented line without its own mark or time belongs to the note above.
        let indented = raw.starts_with([' ', '\t']) && line == raw.trim() && !times;
        if let Some(last) = notes.list.last_mut().filter(|_| indented && time.is_none()) {
            last.text = format!("{} {line}", last.text);
            continue;
        }
        if line.ends_with(':') && !times && line.split_whitespace().count() <= 6 {
            notes.skipped.push((i + 1, format!("\u{201c}{line}\u{201d} looks like a heading")));
            continue;
        }
        let text = match time.take() {
            Some(t) if !times => format!("{} {line}", t.1),
            held => {
                notes.skipped.extend(held.map(alone));
                line.to_string()
            }
        };
        notes.list.push(Note { text, line: i + 1, printed: printed(raw), ..Default::default() });
    }
    notes.skipped.extend(time.map(alone));
    authors(&mut notes.list);
    notes
}

/// "Sam: ..." names a person only when the same name starts several notes and means nothing else.
fn authors(list: &mut [Note]) {
    let name = |text: &str| -> Option<(usize, usize, String)> {
        let start = text.find(|c: char| c.is_alphabetic())?;
        let before = &text[..start];
        let stop = start + text[start..].find(':')?;
        let name = &text[start..stop];
        let words = name.split_whitespace().count();
        let fits = words <= 3 && name.len() <= 40 && name.starts_with(char::is_uppercase) && text[stop + 1..].starts_with(' ') && name.chars().all(|c| c.is_alphabetic() || " .-'".contains(c));
        let t = tokens(name);
        let common = classify(&t, false) != Class::Unclear || has(&t, "shot|clip|note|notes|scene|act|part|intro|outro|tiny|thing|minor|major|general|also");
        (fits && !common && (before.trim().is_empty() || tokens(before).iter().all(|t| t.kind != Kind::Word))).then(|| (start, stop, name.to_string()))
    };
    let mut count = std::collections::HashMap::new();
    for n in list.iter() {
        if let Some(x) = name(&n.text) {
            *count.entry(x.2).or_insert(0) += 1;
        }
    }
    for n in list {
        if let Some((start, stop, who)) = name(&n.text).filter(|x| count[&x.2] > 1) {
            n.text = format!("{}{}", &n.text[..start], n.text[stop + 1..].trim_start());
            n.author = who;
        }
    }
}

/// Rows and cells, with quoted cells that may hold separators, quotes and line breaks. Also gives each row's line.
fn cells(text: &str, mark: char) -> Vec<(usize, Vec<String>)> {
    let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut line, mut first) = (false, 1, 1);
    let mut c = text.chars().peekable();
    while let Some(x) = c.next() {
        line += (x == '\n') as usize;
        match x {
            '"' if quoted && c.peek() == Some(&'"') => cell.extend(c.next()),
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            x if quoted => cell.push(x),
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push((first, std::mem::take(&mut row)));
                first = line;
            }
            x if x == mark => row.push(std::mem::take(&mut cell)),
            x => cell.push(x),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push((first, row));
    }
    rows.retain(|r| r.1.iter().any(|c| !c.trim().is_empty()));
    rows
}

const NOTE: &[&str] = &["note", "notes", "comment", "comments", "comment text", "text", "feedback", "message", "description", "body", "change", "request"];
const START: &[&str] = &["timecode", "time", "tc", "in", "start", "timecode in", "tc in", "start time", "start timecode", "record in", "position", "timestamp", "from", "at", "source tc", "cue"];
const STOP: &[&str] = &["out", "end", "timecode out", "tc out", "end time", "end timecode", "record out", "to"];
const WHO: &[&str] = &["author", "name", "commenter", "reviewer", "user", "by", "from name", "who", "owner", "user name"];

fn table(text: &str, clock: &Clock, asked: bool) -> Result<Option<Notes>> {
    let top = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mark = [('\t', top.matches('\t').count()), (';', top.matches(';').count()), (',', top.matches(',').count())].into_iter().max_by_key(|m| m.1).unwrap();
    if mark.1 == 0 {
        return Ok(None);
    }
    let rows = cells(text, mark.0);
    let head: Vec<String> = rows[0].1.iter().map(|c| c.trim().to_lowercase().replace(['_', '-'], " ")).collect();
    let column = |names: &[&str]| names.iter().find_map(|n| head.iter().position(|h| h == n));
    let (mut note, mut start, mut stop, who, frame) = (column(NOTE), column(START), column(STOP), column(WHO), column(&["frame", "frames"]));
    // "Feedback, round 2" is a heading in a sentence. A table also names a time or a person.
    let headed = note.is_some() && head.len() > 1 && (asked || [start, stop, who, frame].iter().any(Option::is_some));
    if !headed {
        // Without names, one column must hold times all the way down, in a table with a real shape.
        let width = rows[0].1.len();
        let times = |k: usize| rows.iter().filter(|r| r.1.get(k).is_some_and(|c| only_times(c))).count();
        start = (0..width).find(|k| times(*k) * 10 >= rows.len() * 9);
        let same = rows.iter().filter(|r| r.1.len() == width).count() * 10 >= rows.len() * 9;
        if start.is_none() || rows.len() < 2 || !same {
            return Ok(None);
        }
        let size = |k: usize| rows.iter().filter_map(|r| r.1.get(k)).map(|c| c.trim().len()).sum::<usize>();
        stop = start.map(|k| k + 1).filter(|k| *k < width && size(*k) > 0 && rows.iter().all(|r| r.1.get(*k).is_none_or(|c| c.trim().is_empty() || only_times(c))));
        note = (0..width).filter(|k| Some(*k) != start && times(*k) == 0).max_by_key(|k| size(*k));
        // Words in any other column, or beyond the last one, mean that these are sentences with commas.
        let other = |r: &(usize, Vec<String>)| r.1.iter().enumerate().any(|(k, c)| ![start, stop, note].contains(&Some(k)) && !c.trim().is_empty());
        if rows.iter().any(other) {
            return if asked { Err("This table needs a first row that names its columns, such as Time and Note".into()) } else { Ok(None) };
        }
    }
    let Some(note) = note else { return Ok(None) };
    let mut notes = Notes { format: "csv", ..Default::default() };
    let width = rows[0].1.len();
    if headed {
        let known = [Some(note), start, stop, who, frame];
        let other: Vec<String> = (0..width).filter(|k| !known.contains(&Some(*k)) && rows[1..].iter().any(|r| r.1.get(*k).is_some_and(|c| !c.trim().is_empty())))
            .map(|k| format!("\u{201c}{}\u{201d}", crate::text::shown(&rows[0].1[k]))).collect();
        if !other.is_empty() {
            notes.skipped.push((rows[0].0, format!("Not read, because only times, notes and names are used: {}", other.join(", "))));
        }
    }
    for (line, row) in rows.iter().skip(headed as usize) {
        // A comma inside a note without quotation marks makes more cells than there are columns. They belong to the note.
        let more = row.iter().rposition(|c| !c.trim().is_empty()).map_or(0, |last| (last + 1).saturating_sub(width));
        let whole: Vec<String>;
        let row = if more > 0 {
            whole = [&row[..note], &[row[note..=note + more].join(&mark.0.to_string())], &row[note + more + 1..]].concat();
            &whole
        } else {
            row
        };
        let cell = |k: Option<usize>| k.and_then(|k| row.get(k)).map_or("", |c| c.trim());
        let mut text = cell(Some(note)).to_string();
        if text.is_empty() {
            // Some marker lists put a short note in the name column.
            let name = if who.is_some_and(|w| matches!(head[w].as_str(), "name")) { cell(who) } else { "" };
            if name.is_empty() {
                let words = row.iter().enumerate().find(|(k, c)| Some(*k) != who && c.chars().any(char::is_alphabetic) && !only_times(c));
                notes.skipped.push((*line, words.map_or("This row has no note".into(), |w| format!("This row has no note, only \u{201c}{}\u{201d}", crate::text::shown(w.1)))));
                continue;
            }
            text = name.to_string();
        }
        let mut n = Note { text, author: cell(who).into(), line: *line, ..Default::default() };
        let (a, b) = (cell(start), cell(stop));
        if let Some(f) = Some(cell(frame)).filter(|_| a.is_empty()).and_then(|f| f.parse::<i64>().ok()) {
            n.when = Some(Moment { from: f, to: f, said: format!("frame {f}"), rough: false });
        } else {
            timed(&mut n, a, b, clock);
        }
        notes.list.push(n);
    }
    Ok(Some(notes))
}

/// Give a note the time from its own fields.
fn timed(n: &mut Note, a: &str, b: &str, clock: &Clock) {
    if a.is_empty() {
        return;
    }
    // One cell may hold a stretch, such as 0:10 - 0:15.
    let (a, b) = match a.split_once(['-', '\u{2013}']).filter(|_| b.is_empty()) {
        Some((x, y)) if looks_like_time(x.trim()) && looks_like_time(y.trim()) => (x.trim(), y.trim()),
        _ => (a, b),
    };
    let read = |s: &str| match clock.read(s) {
        // A plain number in a time column counts seconds.
        Ok(None) => s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.).map(|v| Ok((clock.rate.frame(v), None))),
        Ok(Some(r)) => Some(Ok((r.frame, r.note))),
        Err(why) => Some(Err(why)),
    };
    match read(a) {
        None => n.trouble = Some(format!("\u{201c}{}\u{201d} is not a time", crate::text::shown(a))),
        Some(Err(why)) => n.trouble = Some(why),
        Some(Ok((from, reading))) => {
            n.reading = reading;
            let to = match read(b) {
                Some(Ok((to, _))) if to >= from => to,
                Some(Ok(_)) => {
                    n.trouble = Some("The end comes before the start".into());
                    return;
                }
                _ => from,
            };
            // Marker lists often give a point one frame of length.
            let to = if to - from <= 1 { from } else { to };
            n.when = Some(Moment { from, to, said: if to > from { format!("{a} - {b}") } else { a.to_string() }, rough: false });
        }
    }
}

/// The two times of a caption, and any words after them on the same line.
fn cue_times(line: &str) -> Option<(&str, &str, &str)> {
    let (a, rest) = line.split_once("-->")?;
    let rest = rest.trim();
    let (b, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    (looks_like_time(a.trim()) && looks_like_time(b)).then_some((a.trim(), b, more.trim()))
}
fn number_only(line: &str) -> bool {
    !line.trim().is_empty() && line.trim().bytes().all(|b| b.is_ascii_digit())
}

/// SRT and WebVTT: a time line with an arrow, then text until an empty line.
fn captions(text: &str, clock: &Clock) -> Notes {
    let mut notes = Notes { format: "captions", ..Default::default() };
    let lines: Vec<&str> = text.lines().collect();
    let cue = |i: usize| lines.get(i).and_then(|l| cue_times(l));
    let mut i = 0;
    while i < lines.len() {
        let Some((a, b, more)) = cue(i) else {
            let l = lines[i].trim();
            if !(l.is_empty() || number_only(l) || l == "WEBVTT") {
                notes.skipped.push((i + 1, format!("\u{201c}{}\u{201d} has no time", crate::text::shown(l))));
            }
            i += 1;
            continue;
        };
        let at = i + 1;
        let mut said = Vec::new();
        // WebVTT puts settings such as align:start after the times.
        if more.split_whitespace().any(|w| !w.contains(':')) {
            said.push(untagged(more));
        }
        i += 1;
        while i < lines.len() && !lines[i].trim().is_empty() && cue(i).is_none() {
            said.push(untagged(lines[i].trim()));
            i += 1;
        }
        // Without an empty line, the next caption's number ends up here.
        if cue(i).is_some() && said.last().is_some_and(|l| number_only(l)) {
            said.pop();
        }
        let said = said.join(" ");
        if said.trim().is_empty() {
            notes.skipped.push((at, "This caption is empty".into()));
            continue;
        }
        let mut n = Note { text: said, line: at, on_screen: true, ..Default::default() };
        timed(&mut n, a, b, clock);
        notes.list.push(n);
    }
    notes
}

fn untagged(line: &str) -> String {
    let (mut out, mut inside) = (String::new(), false);
    for (i, c) in line.char_indices() {
        match c {
            '<' if line[i..].contains('>') && line[i + 1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic()) => inside = true,
            '>' if inside => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// The record-in time of an edit list's event line, such as "001 AX V C in out in out".
fn event_time(line: &str) -> Option<&str> {
    let words: Vec<&str> = line.split_whitespace().collect();
    (words.len() >= 6 && words[words.len() - 4..].iter().all(|w| looks_like_time(w))).then(|| words[words.len() - 2])
}
const MARKER_COLORS: [&str; 16] = ["RED", "GREEN", "BLUE", "CYAN", "MAGENTA", "YELLOW", "BLACK", "WHITE", "PINK", "ORANGE", "PURPLE", "BROWN", "FOREST", "DENIM", "VIOLET", "GREY"];

/// Markers inside an edit decision list: "|M:text" after an event, and "* LOC: time color text".
fn markers(text: &str, clock: &Clock) -> Notes {
    let mut notes = Notes { format: "markers", ..Default::default() };
    let mut event: Option<&str> = None;
    for (i, line) in text.lines().enumerate() {
        let (mut said, mut time) = (None, None);
        if let Some(rest) = line.trim_start().strip_prefix("* LOC:") {
            let mut parts = rest.trim().splitn(3, char::is_whitespace);
            time = parts.next();
            let color = parts.next().unwrap_or("");
            said = Some(format!("{}{}", if MARKER_COLORS.contains(&color) { "" } else { color }, parts.next().map_or(String::new(), |r| format!(" {r}"))));
        } else if let Some(m) = line.find("|M:") {
            said = Some(line[m + 3..].split("|D:").next().unwrap_or("").to_string());
            time = event;
        } else if let Some(t) = event_time(line) {
            event = Some(t);
            continue;
        }
        let Some(said) = said else {
            // The usual lines of an edit list hold no notes. Anything else is named.
            let l = line.trim();
            if !(l.is_empty() || ["TITLE:", "FCM:", "*", "M2 ", "|"].iter().any(|s| l.starts_with(s))) {
                notes.skipped.push((i + 1, format!("\u{201c}{}\u{201d} is not a marker", crate::text::shown(l))));
            }
            continue;
        };
        if said.trim().is_empty() {
            notes.skipped.push((i + 1, "This marker has no note".into()));
            continue;
        }
        let mut n = Note { text: said, line: i + 1, ..Default::default() };
        timed(&mut n, time.unwrap_or(""), "", clock);
        notes.list.push(n);
    }
    notes
}
