//! Breaking a note into words, numbers, times and quoted text.
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Word,
    /// Digits, with or without separators: 3, 1:05, 00:01:20;12, 0.5.
    Number,
    /// Text inside quotation marks, as written.
    Quote,
    Mark,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    /// Lowercase without apostrophes, except for quotes.
    pub text: String,
    /// Bytes in the note.
    pub at: (usize, usize),
}

impl Token {
    pub fn is(&self, text: &str) -> bool {
        self.kind != Kind::Quote && self.text == text
    }
}

/// Letters and digits only, for comparing names and spoken words.
pub fn squash(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Text that is safe to show on one line: no control, direction or invisible characters.
pub fn shown(text: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let clean: String = text.chars().filter(|c| !hidden(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

const PAIRS: [(char, char); 5] = [('"', '"'), ('\u{201c}', '\u{201d}'), ('\u{ab}', '\u{bb}'), ('\'', '\''), ('\u{2018}', '\u{2019}')];

/// The end of a quote that opens at `i`, as positions of its content.
fn quote(c: &[(usize, char)], i: usize) -> Option<usize> {
    let close = PAIRS.iter().find(|p| p.0 == c[i].1)?.1;
    let single = matches!(c[i].1, '\'' | '\u{2018}');
    let letter = |j: usize| c.get(j).is_some_and(|x| x.1.is_alphanumeric());
    // An apostrophe is not a quotation mark: a single quote opens before a word and closes after one.
    if single && (i > 0 && letter(i - 1) || !letter(i + 1)) {
        return None;
    }
    (i + 1..c.len()).take_while(|j| c[*j].1 != '\n').find(|j| c[*j].1 == close && (!single || !letter(j + 1))).filter(|j| *j > i + 1)
}

pub fn tokens(text: &str) -> Vec<Token> {
    let c: Vec<(usize, char)> = text.char_indices().collect();
    let byte = |i: usize| c.get(i).map_or(text.len(), |x| x.0);
    let digit = |i: usize| c.get(i).is_some_and(|x| x.1.is_ascii_digit());
    let (mut list, mut i) = (Vec::new(), 0);
    while i < c.len() {
        let ch = c[i].1;
        let start = i;
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if let Some(j) = quote(&c, i) {
            list.push(Token { kind: Kind::Quote, text: text[byte(i + 1)..byte(j)].trim().to_string(), at: (byte(i), byte(j + 1)) });
            i = j + 1;
            continue;
        }
        let kind = if ch.is_ascii_digit() || matches!(ch, ':' | '.') && digit(i + 1) {
            while digit(i) || matches!(c.get(i), Some((_, ':' | ';' | '.' | ','))) && digit(i + 1) {
                i += 1;
            }
            // 1m20s, 90s, 3dB and 2nd are one word.
            if c.get(i).is_some_and(|x| x.1.is_alphabetic()) {
                while c.get(i).is_some_and(|x| x.1.is_alphanumeric()) {
                    i += 1;
                }
                Kind::Word
            } else {
                Kind::Number
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            let inside = |i: usize| {
                let next = c.get(i + 1).is_some_and(|x| x.1.is_alphanumeric());
                c.get(i).is_some_and(|x| x.1.is_alphanumeric() || x.1 == '_' || matches!(x.1, '\'' | '\u{2019}') && next)
                    // take2.mp4 is one name, but "end.Then" is two words.
                    || matches!(c.get(i), Some((_, '.'))) && next && c[i + 1..].iter().take_while(|x| x.1.is_alphanumeric()).count() <= 4
                        && c[i + 1].1.is_lowercase()
            };
            while inside(i) {
                i += 1;
            }
            Kind::Word
        } else if ch == '-' && matches!(c.get(i + 1), Some((_, '>'))) {
            i += 2;
            Kind::Mark
        } else {
            i += 1;
            Kind::Mark
        };
        let raw = &text[byte(start)..byte(i)];
        let text = match raw {
            "\u{2013}" | "\u{2014}" | "\u{2212}" => "-".to_string(),
            "\u{2192}" | "->" => "->".to_string(),
            _ => raw.chars().filter(|c| !matches!(c, '\'' | '\u{2019}')).flat_map(char::to_lowercase).collect(),
        };
        list.push(Token { kind, text, at: (byte(start), byte(i)) });
    }
    list
}

/// Does a phrase start here? Words are split by spaces. `*` ends a word stem, and `~` skips up to four words.
fn matches_at(t: &[Token], i: usize, phrase: &[&str]) -> Option<usize> {
    let Some(first) = phrase.first() else { return Some(i) };
    if *first == "~" {
        return (i..=(i + 4).min(t.len())).find_map(|j| matches_at(t, j, &phrase[1..]));
    }
    let word = t.get(i).filter(|w| w.kind != Kind::Quote)?;
    let good = match first.strip_suffix('*') {
        Some(stem) => word.text.starts_with(stem),
        None => word.text == *first,
    };
    if good { matches_at(t, i + 1, &phrase[1..]) } else { None }
}

type Phrases = Rc<Vec<Vec<&'static str>>>;
thread_local! {
    static READY: RefCell<HashMap<(usize, usize), Phrases>> = RefCell::default();
}
/// Split a phrase list once. The lists are constants, so their address names them.
fn ready(phrases: &'static str) -> Phrases {
    let key = (phrases.as_ptr() as usize, phrases.len());
    READY.with_borrow_mut(|r| r.entry(key).or_insert_with(|| Rc::new(phrases.split('|').map(|p| p.split_whitespace().collect()).collect())).clone())
}

/// The first of several phrases, split by `|`, as token positions.
pub fn find(t: &[Token], phrases: &'static str) -> Option<(usize, usize)> {
    let all = ready(phrases);
    (0..t.len()).find_map(|i| all.iter().find_map(|p| matches_at(t, i, p)).map(|j| (i, j)))
}
pub fn has(t: &[Token], phrases: &'static str) -> bool {
    find(t, phrases).is_some()
}
pub fn starts(t: &[Token], phrases: &'static str) -> Option<usize> {
    ready(phrases).iter().find_map(|p| matches_at(t, 0, p))
}
