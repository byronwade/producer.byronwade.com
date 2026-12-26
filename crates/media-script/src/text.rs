//! Fountain, plain text and Markdown. All three are read line by line with the same rules for
//! headings and cues, plus what is special to each.
use crate::{cues::{self, Answers, Found}, model::*};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Fountain,
    Plain,
    Markdown,
}

struct Line<'a> {
    text: &'a str,
    number: usize,
    /// Characters before the text.
    indent: usize,
    revised: bool,
    /// Empty once notes and cut passages are gone, so it neither joins nor splits paragraphs.
    hidden: bool,
}

impl Line<'_> {
    fn blank(&self) -> bool {
        self.text.is_empty()
    }
}

/// Hide `open … close` with NULs so that later text keeps its line and column.
/// A passage without an end is left as it was.
fn hide(source: &mut String, open: &str, close: &str, across_blanks: bool, mut found: impl FnMut(&str, usize)) {
    if !source.contains(open) {
        return;
    }
    let (mut out, mut done) = (String::with_capacity(source.len()), 0);
    while let Some(start) = source[done..].find(open).map(|i| i + done) {
        let body = start + open.len();
        let limit = if across_blanks { source.len() } else { blank_after(source, body) };
        out += &source[done..start];
        match source[body..limit].find(close).map(|i| i + body) {
            Some(end) => {
                found(&source[body..end], body);
                out.extend(source[start..end + close.len()].chars().map(|c| if c == '\n' { c } else { '\0' }));
                done = end + close.len();
            }
            None => {
                out += &source[start..limit];
                done = limit;
            }
        }
    }
    out += &source[done..];
    *source = out;
}

fn blank_after(s: &str, from: usize) -> usize {
    let mut at = from;
    while let Some(i) = s[at..].find('\n') {
        at += i + 1;
        if s[at..].starts_with('\n') || s[at..].starts_with("\r\n") {
            return at;
        }
    }
    s.len()
}

/// Remove paired * and _ marks and backslash escapes.
fn emphasis(text: &str) -> String {
    if !text.contains(['*', '_', '\\', '`']) {
        return text.into();
    }
    let mut c: Vec<char> = text.chars().collect();
    let mut open: [Option<usize>; 5] = [None; 5];
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\\' && c.get(i + 1).is_some_and(|n| "*_\\".contains(*n)) {
            c[i] = '\0';
            i += 2;
            continue;
        }
        if !matches!(c[i], '*' | '_' | '`') {
            i += 1;
            continue;
        }
        let mark = c[i];
        let n = c[i..].iter().take_while(|x| **x == mark).count();
        let before = i > 0 && !c[i - 1].is_whitespace();
        let after = c.get(i + n).is_some_and(|x| !x.is_whitespace());
        let word = |x: Option<&char>| x.is_some_and(|x| x.is_alphanumeric());
        // snake_case is not underlined
        let inside = mark == '_' && word(i.checked_sub(1).and_then(|p| c.get(p))) && word(c.get(i + n));
        if n <= 3 && !inside {
            let slots: &[usize] = match (mark, n) {
                ('_', _) => &[3],
                ('`', _) => &[4],
                (_, 3) if open[2].is_none() && open[0].is_some() && open[1].is_some() => &[0, 1],
                (_, n) => [&[0][..], &[1], &[2]][n - 1],
            };
            if before && slots.iter().all(|s| open[*s].is_some()) {
                for s in slots {
                    let (from, len) = (open[*s].take().unwrap(), if *s < 3 { s + 1 } else { n });
                    c[from..from + len].fill('\0');
                }
                c[i..i + n].fill('\0');
            } else if after && slots.len() == 1 {
                open[slots[0]] = Some(i);
            }
        }
        i += n;
    }
    c.into_iter().collect()
}

/// Markdown links keep their words and lose their address.
fn links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("](") {
        let (Some(a), Some(b)) = (rest[..i].rfind('['), rest[i..].find(')')) else { break };
        let image = a > 0 && rest.as_bytes()[a - 1] == b'!';
        out += &rest[..a - image as usize];
        out.extend(std::iter::repeat_n('\0', 1 + image as usize));
        out += &rest[a + 1..i];
        out.extend(rest[i..=i + b].chars().map(|_| '\0'));
        rest = &rest[i + b + 1..];
    }
    out + rest
}

fn capitals(text: &str) -> bool {
    let mut depth = 0;
    let mut any = false;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth <= 0 && c.is_lowercase() => return false,
            c if depth <= 0 => any |= c.is_alphabetic(),
            _ => {}
        }
    }
    any
}

fn transition(text: &str) -> bool {
    let t = text.trim_end_matches(['.', ':']);
    capitals(text)
        && (text.ends_with(" TO:")
            || matches!(t, "FADE IN" | "FADE OUT" | "FADE TO BLACK" | "CUT TO BLACK" | "SMASH TO BLACK" | "FADE TO WHITE" | "FADE UP" | "END CREDITS"))
}

/// Labels that look like "NAME:" but nobody says them.
const LABELS: &[&str] = &[
    "SFX", "FX", "VFX", "MUSIC", "SUPER", "TITLE", "TITLES", "TEXT", "GRAPHIC", "GRAPHICS", "GFX", "B-ROLL", "BROLL", "NOTE", "NOTES", "TODO",
    "ON SCREEN", "ON-SCREEN", "CHYRON", "LOWER THIRD", "SOUND", "INSERT", "SHOT", "CUT", "CUT TO", "VISUAL", "VIDEO", "AUDIO", "SCENE", "LOCATION",
    "PROPS", "CAST", "INTRO", "OUTRO", "HOOK", "WARNING", "TIP", "STEP", "THUMBNAIL", "DESCRIPTION", "TAGS", "CTA", "MONTAGE", "FLASHBACK",
    "THE END", "HTTP", "HTTPS", "TIME", "TIMES", "DATE", "DAY", "WEEK", "MONTH", "YEAR", "PART", "CHAPTER", "EPISODE", "SEGMENT", "SECTION", "TOPIC",
    "TAKE", "ROUND", "LEVEL", "RULE", "REASON", "QUESTION", "ANSWER", "EXAMPLE", "MATERIALS", "TOOLS", "SUPPLIES", "INGREDIENTS", "GEAR", "EQUIPMENT", "COST",
    "PRICE", "TOTAL", "BUDGET", "GOAL", "RESULT", "RESULTS", "SUMMARY", "CONCLUSION", "SPONSOR", "LINK", "LINKS", "UPDATE", "IMPORTANT", "REMEMBER",
    "REMINDER", "DISCLAIMER", "PS", "P.S", "FYI", "LENGTH", "DURATION", "WHERE", "WHEN", "WHY", "HOW", "WHAT",
];
/// "PRO TIP", "KEY POINT", "BACKGROUND MUSIC": a label by its last word.
const LABEL_ENDS: &str = " TIP TIPS NOTE NOTES POINT CARD MUSIC SFX TEXT TITLE STEP FACT SHOT ";

/// "HOST: Hello" as the length of the name and where the words begin.
fn inline_cue(text: &str, dialect: Dialect, answers: &Answers) -> Option<(std::ops::Range<usize>, usize)> {
    if dialect == Dialect::Markdown && text.starts_with("**") {
        let end = text[2..].find("**")? + 2;
        let (inside, after) = (&text[2..end], &text[end + 2..]);
        let colon = inside.ends_with(':') || after.starts_with(':');
        let name = inside.trim_end_matches(':').trim_end();
        if colon && named(name, answers) {
            let words = end + 2 + after.starts_with(':') as usize;
            return Some((2..2 + name.len(), words));
        }
        return None;
    }
    let colon = text.find(':')?;
    let name = &text[..colon];
    let rest = &text[colon + 1..];
    (capitals(name) && named(name, answers) && rest.starts_with([' ', '\t']) && !rest.trim().is_empty()).then_some((0..colon, colon + 1))
}

fn named(name: &str, answers: &Answers) -> bool {
    let (who, _) = cue(name);
    if !who.is_empty() && answers.speaks(name) {
        return true;
    }
    let upper = who.to_uppercase();
    !who.is_empty()
        && who.split(' ').count() <= 4
        && who.chars().count() <= 40
        && who.starts_with(char::is_alphabetic)
        && !LABELS.contains(&upper.trim_end_matches(|c: char| c.is_ascii_digit() || c == '#' || c == ' '))
        && !upper.split(' ').next_back().is_some_and(|w| LABEL_ENDS.contains(&format!(" {w} ")))
        && !upper.starts_with("STEP ")
        && !upper.starts_with("PART ")
        && slug(&upper).is_none()
        && !transition(&format!("{upper}:"))
}

/// Split margin scene numbers from "12  INT. KITCHEN - DAY  12", or read Fountain's "#12#".
fn numbered(text: &str, dialect: Dialect) -> Option<(Option<&str>, std::ops::Range<usize>)> {
    let opens = |t: &str| slug(t).is_some() || matches!(t.trim_end_matches('.'), "OMITTED" | "OMIT");
    if let Some(body) = text.strip_suffix('#').filter(|_| dialect != Dialect::Plain) {
        if let Some(i) = body.rfind('#').filter(|i| *i > 0 && !body[i + 1..].trim().is_empty()) {
            let head = body[..i].trim_end();
            if opens(head) || dialect == Dialect::Fountain {
                return Some((Some(body[i + 1..].trim()), 0..head.len()));
            }
        }
    }
    if opens(text) && dialect != Dialect::Plain {
        return Some((None, 0..text.len()));
    }
    let is_number = |w: &str| w.len() <= 6 && w.contains(|c: char| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let (mut start, mut end, mut number) = (0, text.len(), None);
    let first = text.split_whitespace().next()?;
    if !opens(text) {
        let n = first.trim_end_matches(['.', ')']);
        let rest = text[first.len()..].trim_start();
        if !is_number(n) || !opens(margin(rest, n).unwrap_or(rest)) {
            return None;
        }
        number = Some(n);
        start = text.len() - rest.len();
    }
    // The same number again on the right, or a number there on its own after a wide gap.
    if let Some(last) = text[start..].split_whitespace().last() {
        let n = last.trim_end_matches('.');
        let body = text[start..text.len() - last.len()].trim_end();
        let gap = text.len() - last.len() - start - body.len();
        if is_number(n) && !body.is_empty() && (number == Some(n) || number.is_none() && gap >= 3) {
            number = Some(n);
            end = start + body.len();
        }
    }
    Some((number, start..end))
}

fn margin<'a>(text: &'a str, number: &str) -> Option<&'a str> {
    text.trim_end_matches('.').strip_suffix(number).map(str::trim_end)
}

/// Page furniture that writing programs print into text files.
fn furniture(text: &str) -> bool {
    if text.len() > 120 {
        return false;
    }
    let mut words = text.split_whitespace().filter(|w| !w.contains(|c: char| c.is_ascii_digit()));
    let word = words.next().unwrap_or("").trim_matches(['(', ')', ':', '.']);
    words.next().is_none() && matches!(word, "CONTINUED" | "MORE" | "CONT'D" | "CONTINUES")
}

fn page_number(text: &str) -> bool {
    let t = text.trim_end_matches('.');
    !t.is_empty() && t.len() <= 4 && t.chars().next().is_some_and(|c| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_alphanumeric())
        && t.chars().filter(|c| c.is_ascii_alphabetic()).count() <= 1
}

/// Printed page numbers, by position. A paragraph such as "1947." is story, so a number only counts
/// where a page number stands: far to the right, beside a page break, or in step with the next one.
fn page_numbers(lines: &[Line], source: &[&str], base: usize) -> HashSet<usize> {
    let blank = |i: Option<usize>| i.and_then(|i| lines.get(i)).is_none_or(|l| l.text.trim().is_empty());
    let alone: Vec<usize> = (0..lines.len()).filter(|i| page_number(lines[*i].text) && blank(i.checked_sub(1)) && blank(Some(i + 1))).collect();
    let value = |i: usize| lines[i].text.trim_matches(|c: char| !c.is_ascii_digit()).parse::<usize>().unwrap_or(0);
    // The first and the last place of each number.
    let mut places: HashMap<usize, (usize, usize)> = HashMap::new();
    alone.iter().for_each(|i| places.entry(value(*i)).or_insert((*i, *i)).1 = *i);
    let in_step = |i: usize| {
        let v = value(i);
        places.get(&(v + 1)).is_some_and(|p| p.1 >= i + 20) || v > 0 && places.get(&(v - 1)).is_some_and(|p| p.0 + 20 <= i)
    };
    let printed = |i: &usize| {
        let words = |l: &&Line| !l.text.trim().is_empty();
        let beside = lines[..*i].iter().rev().find(words).into_iter().chain(lines[i + 1..].iter().find(words)).any(|l| furniture(l.text));
        lines[*i].indent >= base + 30 || source[*i].contains('\u{c}') || beside || in_step(*i)
    };
    alone.iter().copied().filter(printed).collect()
}

/// Whether a text file uses Fountain's own marks. One with more "NAME: words" lines than names on
/// their own line is a video script, whatever else it holds.
pub fn is_fountain(source: &str) -> bool {
    let lines: Vec<&str> = source.lines().collect();
    let next = |i: usize| lines.get(i + 1).is_some_and(|l| !l.trim().is_empty());
    let open = |i: usize| i == 0 || lines[i - 1].trim().is_empty();
    let title = lines.iter().find(|l| !l.trim().is_empty()).is_some_and(|l| l.trim().to_lowercase().starts_with("title:"));
    let (mut marks, mut talk, mut cues) = (false, 0, 0);
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        marks |= l.starts_with('>') && t.len() > 1 || l.starts_with('@') && t.len() > 1 && open(i) && next(i) || t.ends_with('#') && t.matches('#').count() == 2 && slug(t).is_some();
        if let Some((name, _)) = inline_cue(t, Dialect::Plain, &Answers::default()) {
            talk += !TITLE_KEYS.contains(&t[name].to_lowercase().as_str()) as usize;
        } else {
            cues += (open(i) && next(i) && capitals(t) && named(t, &Answers::default())) as usize;
        }
    }
    (title || marks) && talk <= cues
}

fn scan(source: &str, dialect: Dialect) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    for (i, raw) in source.split('\n').enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let bare = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        let hidden = bare.is_empty() && raw.contains('\0');
        // Two spaces keep a blank line inside dialogue.
        let mut text = if bare.is_empty() && raw.len() >= 2 && !hidden && dialect == Dialect::Fountain { "  " } else { raw.trim() };
        if text != "  " && bare.is_empty() {
            text = "";
        }
        // A star in the right margin marks a revised line.
        let mut revised = false;
        let stars = text.trim_end_matches('*');
        if stars.len() < text.len() && (stars.is_empty() && dialect == Dialect::Plain || stars.ends_with("  ") || stars.ends_with('\t')) {
            (revised, text) = (true, stars.trim_end());
        }
        let indent = if text.is_empty() || text == "  " {
            0
        } else {
            raw[..raw.len() - raw.trim_start().len()].chars().map(|c| if c == '\t' { 8 } else { 1 }).sum()
        };
        lines.push(Line { text, number: i + 1, indent, revised, hidden });
    }
    lines
}

const TITLE_KEYS: &[&str] = &[
    "title", "credit", "author", "authors", "source", "draft date", "date", "contact", "copyright", "notes", "revision", "format", "episode", "written by",
];

/// In plain text only the usual keys count, because "HOST: Hello" may follow right below the title.
fn title_page(lines: &[Line], dialect: Dialect, answers: &Answers) -> (Vec<Field>, usize) {
    let mut fields: Vec<Field> = Vec::new();
    let Some(first) = lines.iter().position(|l| !l.blank() && !l.hidden) else { return (fields, 0) };
    for (i, l) in lines.iter().enumerate().skip(first) {
        if l.text.trim().is_empty() {
            return (fields, i);
        }
        let key = l.text.split_once(':').filter(|_| l.indent == 0);
        let usual = key.is_some_and(|(k, _)| TITLE_KEYS.contains(&k.trim().to_lowercase().as_str()));
        if dialect == Dialect::Plain && !usual && l.indent == 0 && (fields.last().is_some_and(|f| !f.value.is_empty()) || inline_cue(l.text, dialect, answers).is_some()) {
            return (fields, i);
        }
        match key {
            Some((k, v)) if usual || !fields.is_empty() => {
                fields.push(Field { key: k.trim().into(), value: emphasis(v.trim()).replace('\0', ""), line: l.number })
            }
            _ => match fields.last_mut() {
                Some(f) => {
                    if !f.value.is_empty() {
                        f.value.push('\n');
                    }
                    f.value += &emphasis(l.text).replace('\0', "");
                }
                None => return (fields, 0),
            },
        }
    }
    (fields, lines.len())
}

struct Reader<'a> {
    source: Vec<&'a str>,
    dialect: Dialect,
    out: Vec<Element>,
}

impl Reader<'_> {
    /// Part of a line, by byte range of its trimmed text.
    fn rich(&self, l: &Line, range: std::ops::Range<usize>) -> Rich {
        let raw = self.source[l.number - 1];
        let start = raw.len() - raw.trim_start().len() + range.start;
        let column = raw[..start].chars().count() + 1;
        let mut text = emphasis(&l.text[range]);
        if self.dialect == Dialect::Markdown {
            text = links(&text);
        }
        Rich::new(&text, l.number, column).trim()
    }

    fn add(&mut self, kind: Kind, l: &Line, range: std::ops::Range<usize>) -> &mut Element {
        let mut e = Element::new(kind, self.rich(l, range));
        e.revision = l.revised.then(|| "Marked in the margin".into());
        self.out.push(e);
        self.out.last_mut().unwrap()
    }

    fn join(&mut self, l: &Line, range: std::ops::Range<usize>) {
        let rich = self.rich(l, range);
        let e = self.out.last_mut().unwrap();
        let mut all = Rich { text: std::mem::take(&mut e.text), spans: std::mem::take(&mut e.spans) };
        all.append(rich);
        (e.text, e.spans, e.end_line) = (all.text, all.spans, l.number);
        if l.revised {
            e.revision = Some("Marked in the margin".into());
        }
    }
}

pub fn read(original: &str, dialect: Dialect, answers: &Answers) -> Script {
    let mut source = original.to_string();
    let mut notes: Vec<Element> = Vec::new();
    let breaks: Vec<usize> = original.match_indices('\n').map(|m| m.0).collect();
    let mut note = |body: &str, at: usize| {
        let row = breaks.partition_point(|b| *b < at);
        let start = if row == 0 { 0 } else { breaks[row - 1] + 1 };
        // Notes are hidden first, so these positions are still those of the original.
        notes.push(Element::new(Kind::Note, Rich::new(body, row + 1, original.get(start..at).map_or(1, |s| s.chars().count() + 1)).trim()));
    };
    match dialect {
        Dialect::Fountain => {
            hide(&mut source, "[[", "]]", false, &mut note);
            hide(&mut source, "/*", "*/", true, |_, _| {});
        }
        Dialect::Markdown => hide(&mut source, "<!--", "-->", true, &mut note),
        Dialect::Plain => {}
    }
    let lines = scan(&source, dialect);
    let (mut fields, mut i) = (Vec::new(), 0);
    if dialect != Dialect::Markdown {
        (fields, i) = title_page(&lines, dialect, answers);
    } else if lines.first().is_some_and(|l| l.text == "---") {
        if let Some(end) = lines.iter().skip(1).position(|l| l.text == "---") {
            fields = title_page(&lines[1..=end], dialect, answers).0;
            i = end + 2;
        }
    }
    let mut r = Reader { source: source.split('\n').collect(), dialect, out: Vec::new() };
    let slugs = lines.iter().any(|l| slug(l.text).is_some());
    let level = |t: &str| Some(t.bytes().take_while(|b| *b == b'#').count()).filter(|n| (1..=6).contains(n) && t[*n..].starts_with(' '));
    let tops: Vec<usize> = lines.iter().filter_map(|l| level(l.text)).collect();
    let titled = dialect == Dialect::Markdown && !slugs && tops.first() == Some(&1) && tops.len() > 1 && tops.iter().filter(|t| **t == 1).count() == 1;
    // Where action starts, in text that was laid out with spaces.
    let base = lines.iter().find(|l| numbered(l.text, dialect).is_some()).map_or(0, |l| l.indent);
    let laid_out = dialect == Dialect::Plain && lines.iter().any(|l| l.indent >= base + 10 && capitals(l.text));
    // A title above "FADE IN:", or centered above the first scene, is not part of the story.
    if dialect == Dialect::Plain && fields.is_empty() {
        let fade = |t: &str| matches!(t.trim_end_matches([':', '.']), "FADE IN" | "FADE UP");
        let first = lines.iter().position(|l| fade(l.text) || numbered(l.text, dialect).is_some()).unwrap_or(0);
        let above: Vec<&Line> = lines[..first].iter().filter(|l| !l.blank()).collect();
        let label = |l: &&Line| l.text.len() <= 60 && !l.text.ends_with(['.', '!', '?']) && (fade(lines[first].text) || l.indent >= base + 8);
        if above.len() <= 10 && above.first().is_some_and(|l| capitals(l.text)) && above.iter().all(label) {
            fields = above.iter().map(|l| Field { key: "Title page".into(), value: l.text.into(), line: l.number }).collect();
            i = first;
        }
    }
    let printed = if dialect == Dialect::Plain { page_numbers(&lines, &r.source, base) } else { HashSet::new() };
    let mut last_cue: Option<usize> = None;
    let mut found: Vec<Found> = Vec::new();
    let mut before_blank = true;
    while i < lines.len() {
        let l = &lines[i];
        i += 1;
        if l.hidden {
            continue;
        }
        let text = l.text.trim_end_matches('\u{c}').trim_start_matches('\u{c}');
        if text.trim().is_empty() {
            before_blank = true;
            continue;
        }
        let all = 0..l.text.len();
        let next_blank = lines[i..].iter().find(|n| !n.hidden).is_none_or(|n| n.text.trim().is_empty());
        let open = std::mem::replace(&mut before_blank, false);
        if dialect == Dialect::Plain && (furniture(text) || printed.contains(&(i - 1))) {
            before_blank = true;
            continue;
        }
        let first = text.chars().next().unwrap();
        if dialect == Dialect::Fountain {
            let tail = l.text.len();
            match first {
                '=' if text.len() >= 3 && text.bytes().all(|b| b == b'=') => {
                    r.add(Kind::PageBreak, l, all);
                    before_blank = true;
                    continue;
                }
                '=' => {
                    r.add(Kind::Synopsis, l, 1..tail);
                    before_blank = true;
                    continue;
                }
                '#' => {
                    r.add(Kind::Section, l, text.len() - text.trim_start_matches('#').len()..tail);
                    before_blank = true;
                    continue;
                }
                '>' if text.ends_with('<') && text.len() > 1 => {
                    r.add(Kind::Centered, l, 1..tail - 1);
                    before_blank = true;
                    continue;
                }
                '>' => {
                    r.add(Kind::Transition, l, 1..tail);
                    before_blank = true;
                    continue;
                }
                '~' => {
                    r.add(Kind::Lyric, l, 1..tail);
                    continue;
                }
                _ => {}
            }
        }
        // Headings
        let forced = dialect == Dialect::Fountain && first == '.' && text[1..].starts_with(char::is_alphanumeric);
        let marks = level(text).filter(|_| dialect == Dialect::Markdown);
        if let Some(n) = marks {
            let words = l.text[n..].trim_end_matches('#').trim_end().len() + n;
            if titled && n == 1 {
                let rich = r.rich(l, n..words);
                fields.push(Field { key: "Title".into(), value: rich.text, line: l.number });
            } else {
                let body = slug(l.text[n..words].trim()).is_some();
                r.add(if slugs && !body { Kind::Section } else { Kind::Heading }, l, n..words);
            }
            before_blank = true;
            continue;
        }
        let skip = forced as usize;
        if forced || open || capitals(text) {
            let found = numbered(&l.text[skip..], dialect).or(forced.then_some((None, 0..l.text.len() - 1)));
            if let Some((number, range)) = found.filter(|f| forced || dialect == Dialect::Plain || slug(&l.text[f.1.clone()]).is_some() || l.text.starts_with("OMIT")) {
                let number = number.map(str::to_string);
                r.add(Kind::Heading, l, range.start + skip..range.end + skip).number = number;
                before_blank = true;
                continue;
            }
        }
        if dialect == Dialect::Markdown && (text.len() >= 3 && text.bytes().all(|b| matches!(b, b'-' | b'*' | b'_')) || text.starts_with("```")) {
            before_blank = true;
            continue;
        }
        if open && next_blank && transition(text) {
            r.add(Kind::Transition, l, all);
            continue;
        }
        // Dialogue
        let short = if dialect == Dialect::Fountain { None } else { inline_cue(l.text, dialect, answers) };
        let at = dialect == Dialect::Fountain && first == '@' && text.len() > 1;
        let deep = !laid_out || l.indent >= base + 8;
        let tall = capitals(text) && (open || laid_out) && !next_blank && deep && first != '!' && !text.ends_with(['.', '!', '?']) | text.ends_with("JR.") | text.ends_with("SR.")
            && cue(text).0.chars().filter(|c| c.is_alphabetic()).count() >= 1
            && cue(text).0.chars().count() <= 60
            && !text.starts_with('[');
        if short.is_some() || at && !next_blank || tall {
            let name = short.as_ref().map_or(at as usize..l.text.trim_end_matches('^').trim_end().len(), |s| s.0.clone());
            let (who, extension) = cue(&r.rich(l, name.clone()).text);
            let together = dialect == Dialect::Fountain && text.ends_with('^');
            let from = r.out.len();
            // Laid out text has a column for names, and @ and bold marks are the writer's word for it.
            found.push(Found { at: from, inline: short.is_some(), sure: at || laid_out && short.is_none() || text.starts_with("**") });
            let c = r.add(Kind::Character, l, name);
            (c.speaker, c.extension) = (Some(who.clone()), extension);
            let mut speaking = false;
            if let Some((_, words)) = short {
                r.add(Kind::Dialogue, l, words..l.text.len());
                speaking = true;
            }
            while let Some(d) = lines.get(i) {
                if d.hidden {
                    i += 1;
                    continue;
                }
                let raw = d.text;
                if d.blank() || laid_out && d.indent <= base + 2 || raw == "  " && !speaking {
                    break;
                }
                if dialect != Dialect::Fountain && inline_cue(raw, dialect, answers).is_some() {
                    break;
                }
                i += 1;
                if furniture(raw) && dialect == Dialect::Plain {
                    continue;
                }
                let lyric = dialect == Dialect::Fountain && raw.starts_with('~');
                let inside = r.out.last().is_some_and(|e| e.kind == Kind::Parenthetical && !e.text.ends_with(')'));
                if inside {
                    r.join(d, 0..raw.len());
                } else if raw.starts_with('(') && (raw.ends_with(')') || dialect == Dialect::Plain) {
                    r.add(Kind::Parenthetical, d, 0..raw.len());
                    speaking = false;
                } else if lyric {
                    r.add(Kind::Lyric, d, 1..raw.len());
                    speaking = false;
                } else if speaking {
                    r.join(d, 0..raw.len());
                } else {
                    r.add(Kind::Dialogue, d, 0..raw.len());
                    speaking = true;
                }
            }
            for e in &mut r.out[from..] {
                e.speaker = Some(who.clone());
                e.dual = together.then_some(2);
            }
            if together {
                if let Some(p) = last_cue {
                    r.out[p..from].iter_mut().filter(|e| e.speaker.is_some()).for_each(|e| e.dual = Some(1));
                }
            }
            last_cue = Some(from);
            continue;
        }
        // Everything else is action, one element for each paragraph.
        let mut start = (dialect == Dialect::Fountain && first == '!') as usize;
        let bullet = |t: &str| {
            let n = t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || t.starts_with("> ") {
                2
            } else if n < t.len() && t.len() - n <= 3 && t[t.len() - n..].starts_with(". ") {
                t.len() - n + 2
            } else {
                0
            }
        };
        if dialect == Dialect::Markdown {
            start = bullet(l.text);
        }
        r.add(Kind::Action, l, start..l.text.len());
        while let Some(n) = lines.get(i) {
            if n.hidden {
                i += 1;
                continue;
            }
            let t = n.text;
            let own = match dialect {
                Dialect::Fountain => t.starts_with(['>', '=', '#', '~']),
                Dialect::Plain => laid_out && n.indent >= base + 10 && capitals(t) || furniture(t),
                Dialect::Markdown => level(t).is_some() || bullet(t) > 0 || t.starts_with("```") || t.starts_with('['),
            };
            let speech = dialect != Dialect::Fountain && inline_cue(t, dialect, answers).is_some();
            if t.trim().is_empty() || own || speech || capitals(t) && numbered(t, dialect).is_some_and(|f| slug(&t[f.1]).is_some()) {
                break;
            }
            r.join(n, 0..t.len());
            i += 1;
        }
    }
    let (mut out, unsure, doubts) = cues::settle(r.out, &found, answers);
    out.extend(notes);
    out.sort_by_key(|e| (e.line, e.spans.first().map_or(0, |s| s.column)));
    out.retain(|e| !e.text.is_empty());
    let name = match dialect {
        Dialect::Fountain => "fountain",
        Dialect::Plain => "text",
        Dialect::Markdown => "markdown",
    };
    let left_out = printed.iter().min().map(|i| {
        let n = printed.len();
        format!("Left out {n} page number{}, the first on line {}.", if n == 1 { "" } else { "s" }, lines[*i].number)
    });
    Script { unsure, ..assemble(name, fields, out, left_out.into_iter().chain(doubts).collect()) }
}
