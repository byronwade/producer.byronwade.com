//! Private values are taken out of the settings when they are read, so nothing made from the settings
//! can hold them. Every number and address that is left goes on a list for a person to decide about.
//! Nothing here guesses whether digits are a phone number.
use serde_json::Value;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// Stands where a private detail was.
pub const LEFT_OUT: &str = "[left out]";
/// Stands where a person chose to hide something.
pub const HIDDEN: &str = "[not shown]";
/// Answers that give nothing away. Hiding them would only blank out ordinary words.
const EMPTY: [&str; 9] = ["no", "yes", "ok", "none", "na", "tbd", "tba", "unknown", "nothing"];
const EXTENSIONS: [&str; 7] = ["x", "ext", "extn", "extension", "poste", "durchwahl", "anexo"];
/// Settings that are read as a date, a time or a choice, and only shown as Studio writes them.
const READ_ONLY: [&str; 13] = ["date", "day", "clock", "call", "first_shot", "meal", "meals", "wrap", "sunrise", "sunset", "start", "on_set", "share"];
const AT: [char; 3] = ['@', '\u{ff20}', '\u{fe6b}'];
/// Letters to Unicode, but typed and read as a dash: the Japanese long mark in both widths, the Arabic
/// stretch mark and the raised line.
const STROKES: [char; 4] = ['\u{30fc}', '\u{ff70}', '\u{640}', '\u{2c9}'];
/// The fewest digits that a person is asked about.
const MANY: usize = 6;

type Range = (usize, usize);

/// One word in lower case without accents, and where it was.
struct Word {
    text: String,
    at: Range,
}

/// Chinese, Japanese, Thai and similar text has no spaces, so each letter counts as a word.
fn unspaced(c: char) -> bool {
    matches!(c, '\u{e00}'..='\u{1dff}' | '\u{2e80}'..)
}

fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')
}

fn split(text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        if invisible(c) || is_combining_mark(c) {
            continue;
        }
        for c in std::iter::once(c).nfkd().filter(|c| !is_combining_mark(*c)).map(western).flat_map(char::to_lowercase) {
            if !c.is_alphanumeric() {
                open = false;
                continue;
            }
            if !open || unspaced(c) {
                out.push(Word { text: String::new(), at: (i, end) });
            }
            let word = out.last_mut().unwrap();
            word.at.1 = end;
            if c == '\u{df}' { word.text += "ss" } else { word.text.push(c) }
            open = !unspaced(c);
        }
    }
    out
}

/// The zero of every script that Unicode 15 gives its own digits. The other nine follow it.
const ZEROS: [u32; 60] = [
    0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0,
    0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0, 0x11650, 0x116c0, 0x11730, 0x118e0,
    0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60, 0x16ac0, 0x16b50, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e950,
];

/// A digit of any script as 0 to 9. Anything else stays as it is.
fn western(c: char) -> char {
    let before = ZEROS.partition_point(|z| *z <= c as u32);
    let digit = before.checked_sub(1).and_then(|i| char::from_digit(c as u32 - ZEROS[i], 10));
    digit.unwrap_or(c)
}

/// The digits a character stands for. Full-width and raised ones count too.
fn digits_of(c: char) -> impl Iterator<Item = char> {
    std::iter::once(c).nfkd().map(western).filter(char::is_ascii_digit)
}

fn digits(text: &str) -> String {
    text.chars().flat_map(digits_of).collect()
}

/// Values to keep out of everything.
#[derive(Default)]
pub struct Secrets {
    words: Vec<Vec<String>>,
    /// The digits of each known phone number. The last seven are enough to know it by.
    numbers: Vec<String>,
}

impl Secrets {
    /// Whether the text is long enough to look for.
    pub fn add(&mut self, text: &str) -> bool {
        let words: Vec<String> = split(text).into_iter().map(|w| w.text).collect();
        let all = words.concat();
        let count = all.chars().count();
        let vague = EMPTY.contains(&all.as_str()) || count < 2 && !all.contains(unspaced) || count < 4 && all.chars().all(|c| c.is_ascii_digit());
        if !vague {
            self.words.push(words);
        }
        self.number(text) || !vague
    }

    /// Each part between commas gives an address away: the house, the street and the postcode. Only one
    /// plain word, such as the town, may stand alone.
    pub fn add_address(&mut self, text: &str) {
        self.add(text);
        for part in text.split([',', '\n', ';', '\u{ff0c}', '\u{3001}', '\u{60c}']) {
            if split(part).len() > 1 || part.contains(char::is_numeric) && part.contains(char::is_alphabetic) {
                self.add(part);
            }
        }
    }

    pub fn add_phone(&mut self, text: &str) {
        self.add(text);
        // A short one, or one written with slashes between its parts.
        let all = digits(text);
        if !self.number(text) && all.len() >= 5 {
            self.numbers.push(all);
        }
    }

    /// Something from the list, exactly as it was found or in another spelling.
    pub fn add_hidden(&mut self, text: &str) -> bool {
        let all = digits(text);
        if all.len() >= MANY {
            self.numbers.push(all);
        }
        self.add(text)
    }

    /// Each whole number in a field, without its extension. Never only the start of one: that would
    /// hide everybody else with the same area code.
    fn number(&mut self, text: &str) -> bool {
        let before = self.numbers.len();
        for part in text.split(|c: char| c.is_alphabetic() && !STROKES.contains(&c) || ",;/\n#+\u{ff0b}".contains(c)) {
            let all = digits(part);
            // Two numbers in a row with only a space between them.
            let mut so_far = 0;
            let ends = part.split(|c| digits_of(c).next().is_none()).map(|g| { so_far += digits(g).len(); so_far });
            let half = ends.into_iter().find(|n| *n >= 7 && all.len() - n >= 7 && n.abs_diff(all.len() - n) <= 3);
            let (a, b) = all.split_at(half.unwrap_or(0));
            self.numbers.extend([a, b].iter().filter(|d| d.len() >= 7).map(|d| d.to_string()));
        }
        self.numbers.len() > before
    }

    fn find(&self, text: &str) -> Vec<Range> {
        let words = split(text);
        let mut out = Vec::new();
        for s in &self.words {
            out.extend(words.windows(s.len()).filter(|w| w.iter().map(|w| &w.text).eq(s)).map(|w| {
                // The sign goes with a handle.
                (text[..w[0].at.0].trim_end_matches(AT).len(), w[w.len() - 1].at.1)
            }));
        }
        // Only the digits count, whatever stands between them.
        let (mut stream, mut at) = (String::new(), Vec::new());
        for (i, c) in text.char_indices() {
            for d in digits_of(c) {
                stream.push(d);
                at.push((i, i + c.len_utf8()));
            }
        }
        for n in &self.numbers {
            let tail = n.len().saturating_sub(7);
            for (first, _) in stream.match_indices(&n[tail..]) {
                // The area code goes too, as far as it is known.
                let more = stream[..first].bytes().rev().zip(n[..tail].bytes().rev()).take_while(|(a, b)| a == b).count();
                let (mut a, mut b) = (first - more, first + n.len() - tail - 1);
                // Never half of the digits that stand together.
                while a > 0 && at[a - 1].1 >= at[a].0 {
                    a -= 1;
                }
                while b + 1 < at.len() && at[b].1 >= at[b + 1].0 {
                    b += 1;
                }
                out.push((at[a].0 - opening(&text[..at[a].0]), extended(text, at[b].1)));
            }
        }
        out
    }

    pub fn cut(&self, text: &str, mark: &str) -> String {
        let (mut out, mut done) = (String::new(), 0);
        for (from, to) in joined(self.find(text)) {
            out += &text[done..from];
            out += mark;
            done = to;
        }
        out + &text[done..]
    }

    /// Take these values out of everything that could be shown.
    pub fn mask(&self, value: &mut Value, mark: &str) {
        match value {
            Value::String(s) => *s = self.cut(s, mark),
            Value::Array(list) => list.iter_mut().for_each(|v| self.mask(v, mark)),
            Value::Object(map) => {
                for (key, v) in map.iter_mut().filter(|(k, _)| !READ_ONLY.contains(&k.as_str())) {
                    // A scene number may be a plain number.
                    if v.is_number() && (key == "number" || key == "scene") {
                        let plain = v.to_string();
                        let cut = self.cut(&plain, mark);
                        if cut != plain {
                            *v = cut.into();
                        }
                    }
                    self.mask(v, mark);
                }
            }
            _ => {}
        }
    }
}

/// Ranges in order. Those that touch or overlap become one, so no end of a longer one is left.
fn joined(mut ranges: Vec<Range>) -> Vec<Range> {
    ranges.sort_unstable();
    let mut out: Vec<Range> = Vec::new();
    for (from, to) in ranges {
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

/// The length of a plus sign or bracket right before a number.
fn opening(lead: &str) -> usize {
    lead.len() - lead.trim_end_matches(['+', '(', '\u{ff0b}']).len()
}

/// Where a phone number ends once its extension is counted: "x12", ", ext. 12", " #12".
fn extended(text: &str, to: usize) -> usize {
    let rest = text[to..].trim_start_matches(|c: char| !c.is_alphanumeric() && c != '#');
    let word = rest.trim_start_matches(|c: char| c.is_alphabetic());
    let name = rest[..rest.len() - word.len()].to_lowercase();
    let number = word.trim_start_matches(|c: char| !c.is_alphanumeric());
    let count = number.chars().take_while(|c| c.is_numeric()).map(char::len_utf8).sum::<usize>();
    let marked = EXTENSIONS.contains(&name.as_str()) || name.is_empty() && rest.starts_with('#');
    if marked && count > 0 { text.len() - number.len() + count } else { to }
}

pub fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}')
}

/// Whether what stands between two digits leaves them one number. Two characters of any kind do, and so
/// do marks and spaces of any length, letters that pass for digits, and one letter however often it is
/// repeated. A normal word does not.
fn joins(gap: &str) -> bool {
    let mut letters = gap.chars().filter(|c| c.is_alphabetic());
    let first = letters.clone().next();
    gap.chars().count() <= 2 || letters.clone().all(|c| "oOlIxX".contains(c)) || letters.all(|c| Some(c) == first)
}

/// Every run of six or more digits, whatever it looks like, and every word with an @ in it.
pub fn to_confirm(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut run, mut gap) = (None::<(usize, usize, usize)>, String::new());
    let mut close = |run: Option<(usize, usize, usize)>| {
        if let Some((from, to, _)) = run.filter(|r| r.2 >= MANY) {
            found.push((from - opening(&text[..from]), extended(text, to)));
        }
    };
    for (i, c) in text.char_indices() {
        if c.is_numeric() {
            if !joins(&gap) {
                close(run.take());
            }
            gap.clear();
            let (from, _, n) = run.unwrap_or((i, 0, 0));
            run = Some((from, i + c.len_utf8(), n + digits_of(c).count().max(1)));
        } else if !invisible(c) && !is_combining_mark(c) {
            gap.push(c);
        }
    }
    close(run);
    for (i, sign) in text.char_indices().filter(|(_, c)| AT.contains(c)) {
        let (before, after) = (&text[..i], &text[i + sign.len_utf8()..]);
        let apart = |s: &str, end: bool| s.is_empty() || if end { s.ends_with(char::is_whitespace) } else { s.starts_with(char::is_whitespace) };
        // "sam @ example.com" is one address, and "Follow @harbor" is a name with a word before it.
        let left = if apart(before, true) && !apart(after, false) { before } else { before.trim_end() };
        let from = left.char_indices().rev().take_while(|(_, c)| !c.is_whitespace()).last().map_or(left.len(), |x| x.0);
        let right = after.trim_start();
        let to = text.len() - right.len() + right.find(char::is_whitespace).unwrap_or(right.len());
        let whole = text[from..to].trim_end_matches(|c: char| !c.is_alphanumeric());
        let lead = whole.len() - whole.trim_start_matches(|c: char| !c.is_alphanumeric() && c != sign).len();
        if whole.contains(char::is_alphanumeric) {
            found.push((from + lead, from + whole.len()));
        }
    }
    joined(found).into_iter().map(|(a, b)| &text[a..b]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_long_run_of_digits_and_every_address_is_listed() {
        for (text, want) in [
            ("Ring 06.12.34 56 78 now", vec!["06.12.34 56 78"]),
            ("Files 20270518, budget $1,250,000", vec!["20270518", "1,250,000"]),
            ("At 20:24:35:55", vec!["20:24:35:55"]),
            ("Scenes 12 13 14 15 on 2027-03-03 at 07:30", vec!["12 13 14 15", "2027-03-03"]),
            ("(202) 555-0142, ext. 12 or +44 7700 900123", vec!["(202) 555-0142, ext. 12", "+44 7700 900123"]),
            ("2O2 555 O1O1", vec!["2O2 555 O1O1"]),
            ("06x12x34", vec!["06x12x34"]),
            ("5OO OO12 345", vec!["5OO OO12 345"]),
            ("12ab34-c56", vec!["12ab34-c56"]),
            ("Dana 03\u{30fc}1234\u{30fc}5678", vec!["03\u{30fc}1234\u{30fc}5678"]),
            ("Dana 03 \u{30fc}\u{30fc} 1234 \u{640} 5678", vec!["03 \u{30fc}\u{30fc} 1234 \u{640} 5678"]),
            // Normal words of two letters or more.
            ("Hold 07:30 to 19:30 at 12 by 20 or 30", vec![]),
            ("\u{ae8}\u{ae6}\u{ae8} \u{aeb}\u{aeb}\u{aeb}", vec!["\u{ae8}\u{ae6}\u{ae8} \u{aeb}\u{aeb}\u{aeb}"]),
            ("Write to <sam@example.com>, or sam @ example.org.", vec!["sam@example.com", "sam @ example.org"]),
            ("Follow @harbor_films today", vec!["@harbor_films"]),
            ("Bring 200 chairs, 3.5 m cable. Doors 07:30, 24/7", vec!["07:30, 24/7"]),
            ("Doors 07:30, stage 4, total 12345", vec![]),
        ] {
            assert_eq!(to_confirm(text), want, "{text}");
        }
    }

    #[test]
    fn digits_of_every_script_are_read() {
        assert!(ZEROS.is_sorted());
        for zero in ZEROS.into_iter().chain([0x30, 0xff10, 0x1d7ce, 0x1d7f6, 0x1fbf0]) {
            let text: String = (zero..zero + 10).filter_map(char::from_u32).collect();
            assert_eq!(digits(&text), "0123456789", "{zero:x}");
        }
    }

    #[test]
    fn known_values_are_found_however_they_are_written() {
        let hide = |secret: &str, text: &str| {
            let mut s = Secrets::default();
            s.add_address(secret);
            s.cut(text, LEFT_OUT)
        };
        for (secret, text, want) in [
            ("HIV", "Sam has hiv, so rest", "Sam has [left out], so rest"),
            ("12 M\u{fc}llerweg", "To 12 M\u{dc}LLERWEG now", "To [left out] now"),
            ("12 M\u{fc}llerweg", "To 12 Mu\u{308}llerweg now", "To [left out] now"),
            ("12 M\u{fc}llerweg", "To 12 Mullerweg now", "To [left out] now"),
            ("4 Hauptstra\u{df}e", "At 4 HAUPTSTRASSE", "At [left out]"),
            ("12 Hidden Lane", "To 12 \n Hidden\u{a0}\u{a0}Lane.", "To [left out]."),
            ("12 Hidden Lane, Dover", "To 12 Hidden Lane and 12 hidden lane dover", "To [left out] and [left out]"),
            ("Rose Cottage, Mill Lane, Dover", "Rose Cottage or mill lane in Dover", "[left out] or [left out] in Dover"),
            ("4B, Mill Lane", "At 4b, Scene 4", "At [left out], Scene 4"),
            ("\u{5c71}\u{7530}\u{592a}\u{90ce}", "\u{5c71}\u{7530}\u{592a}\u{90ce}\u{3055}\u{3093}", "[left out]\u{3055}\u{3093}"),
            // Nothing to hide here.
            ("HIV", "The HIVE set", "The HIVE set"),
            ("None", "None of the vans", "None of the vans"),
            ("12", "Scene 12", "Scene 12"),
            ("12 Hidden Lane", "Scene 12, the hidden door", "Scene 12, the hidden door"),
        ] {
            assert_eq!(hide(secret, text), want);
        }
        // A short secret at the start of a longer one must not leave the rest behind.
        let mut s = Secrets::default();
        assert!(["12 Hidden", "12 Hidden Lane"].iter().all(|x| s.add(x)));
        assert_eq!(s.cut("At 12 Hidden Lane", LEFT_OUT), "At [left out]");
    }
}
