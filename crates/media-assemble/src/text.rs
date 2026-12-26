//! Comparing spoken and written words. English endings and small words are known; other
//! languages still work, but only exact words match.

/// Words that carry little meaning by themselves.
const SMALL: &[&str] = &[
    "a", "about", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "does", "for",
    "from", "get", "got", "had", "has", "have", "he", "her", "here", "him", "his", "how", "i", "if", "im", "in", "into", "is", "it", "its", "just",
    "me", "my", "no", "not", "of", "on", "one", "or", "our", "out", "she", "so", "some", "that", "thats", "the", "their", "them", "then", "there",
    "they", "this", "to", "up", "us", "was", "we", "were", "what", "when", "where", "which", "who", "why", "will", "with", "would", "yes", "you", "your",
    "moment", "moments", "clip", "clips", "find", "show", "every", "where", "talk", "talks", "talking", "says", "said", "say",
];
const FILLERS: &[&str] = &["um", "uh", "erm", "uhm", "er", "hmm", "mm", "mhm", "ah"];
const NUMBERS: &[&str] = &[
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
    "seventeen", "eighteen", "nineteen",
];
const TENS: &[&str] = &["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const TITLES: &[&str] = &["mr.", "mrs.", "ms.", "dr.", "st.", "vs.", "etc.", "no.", "prof.", "sr.", "jr.", "e.g.", "i.e.", "approx."];

/// Lower case without punctuation. Empty for a word that is only punctuation.
pub fn plain(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Lower-case words, without punctuation, split where a script joins two with a dash.
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '-' | '\u{2013}' | '\u{2014}' | '/')).map(plain).filter(|w| !w.is_empty()).collect()
}

pub fn small(word: &str) -> bool {
    SMALL.contains(&word)
}
pub fn filler(word: &str) -> bool {
    FILLERS.contains(&word)
}

/// The same key for "charge", "charged" and "charging", and for "five" and "5".
pub fn stem(word: &str) -> String {
    if let Some(n) = NUMBERS.iter().position(|n| *n == word) {
        return n.to_string();
    }
    if let Some(n) = TENS.iter().position(|n| *n == word) {
        return ((n + 2) * 10).to_string();
    }
    let long = |s: &str, n: usize| s.chars().count() >= n;
    let mut s = word;
    for (end, least) in [("ingly", 4), ("edly", 4), ("ing", 3), ("ies", 2), ("ied", 2), ("ed", 3), ("es", 3), ("ly", 4), ("s", 3)] {
        if let Some(rest) = s.strip_suffix(end).filter(|r| long(r, least) && !(end == "s" && r.ends_with(['s', 'u', 'i']))) {
            s = rest;
            if end == "ies" || end == "ied" {
                return format!("{s}y");
            }
            break;
        }
    }
    // "running" and "run", "charge" and "charg".
    let b = s.as_bytes();
    if s.len() < word.len() && b.len() > 3 && b[b.len() - 1] == b[b.len() - 2] && !matches!(b[b.len() - 1], b's' | b'l' | b'e') && s.is_ascii() {
        s = &s[..s.len() - 1];
    }
    s.strip_suffix('e').filter(|r| long(r, 3)).unwrap_or(s).to_string()
}

/// One letter apart in a word long enough for that to be a slip rather than another word. Numbers
/// are never slips: a million is not a billion.
pub fn near(a: &str, b: &str) -> bool {
    let number = |w: &str| scale(w).is_some() || w.starts_with(|c: char| c.is_ascii_digit());
    if number(a) || number(b) {
        return false;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().min(b.len()) < 5 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    head + tail + 1 >= a.len().max(b.len())
}

fn scale(word: &str) -> Option<f64> {
    Some(match word {
        "thousand" => 1e3,
        "million" => 1e6,
        "billion" => 1e9,
        "trillion" => 1e12,
        _ => return None,
    })
}

const DENIALS: &[&str] = &[
    "no", "not", "never", "none", "nobody", "nothing", "nowhere", "neither", "nor", "without", "cannot", "cant", "dont", "doesnt", "didnt", "wont", "wouldnt", "couldnt", "shouldnt",
    "isnt", "arent", "wasnt", "werent", "hasnt", "havent", "hadnt", "aint", "mustnt", "neednt",
];
pub fn denies(word: &str) -> bool {
    DENIALS.contains(&word)
}

/// The numbers in a run of plain words, in the order they stand in.
fn values(words: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    let (mut total, mut now, mut last) = (0f64, None::<f64>, "");
    // The last scale that was added. A second million belongs to another number.
    let mut scaled = 0f64;
    let mut close = |total: &mut f64, now: &mut Option<f64>| {
        let value = *total + now.unwrap_or(0.);
        if *total > 0. || now.is_some() {
            found.push(value.to_string());
        }
        (*total, *now) = (0., None);
    };
    let mut i = 0;
    while let Some(w) = words.get(i) {
        i += 1;
        let next = words.get(i);
        let unit = |w: &String| NUMBERS.iter().position(|n| n == w).filter(|n| *n < 10);
        let word = counted(w);
        if let Some(v) = word.or_else(|| w.parse().ok().filter(|_| w.starts_with(|c: char| c.is_ascii_digit()))) {
            let joined = match now {
                None => Some(v),
                // In "one hundred and two hundred" the two starts the next number.
                Some(n) if last == "tens" && v < 10. && v > 0. || last == "hundred" && v < 100. && next.is_none_or(|w| w != "hundred") => Some(n + v),
                // "Nineteen forty five" is a year.
                Some(n) if word.is_some() && last != "point" && (10. ..100.).contains(&n) && (10. ..100.).contains(&v) => Some(n * 100. + v),
                Some(n) if last == "oh" => Some(n * 100. + v),
                _ => None,
            };
            if joined.is_none() {
                close(&mut total, &mut now);
            }
            now = joined.or(Some(v));
            last = if word.is_some() && v >= 20. { "tens" } else { "unit" };
        } else if w == "hundred" {
            now = Some(now.unwrap_or(1.) * 100.);
            last = "hundred";
        } else if let Some(s) = scale(w) {
            if total > 0. && s >= scaled {
                close(&mut total, &mut None);
            }
            // 2.3 million is a whole number.
            let part = now.take().unwrap_or(1.) * s;
            total += if (part - part.round()).abs() < 1e-3 { part.round() } else { part };
            (last, scaled) = ("scale", s);
        } else if w == "oh" && next.and_then(unit).is_some_and(|n| n > 0) && now.map_or(total > 0., |n| n > 0. && n < 100. && last != "point") {
            // "Nineteen oh five" and "two thousand oh five".
            last = "oh";
        } else if let Some((n, tail, used)) = (w == "point").then(|| {
            let digits: String = words[i..].iter().map_while(unit).map(|n| n.to_string()).collect();
            let used = digits.len();
            let tens = || in_tens(&words[i..]).map(|(v, used)| (v.to_string(), used));
            let (tail, used) = if used > 0 { (digits, used) } else { tens()? };
            now.filter(|n| n.fract() == 0. && !tail.ends_with('0')).map(|n| (n, tail, used))
        }).flatten() {
            now = format!("{n}.{tail}").parse().ok();
            last = "point";
            i += used;
        } else if !(w == "and" && matches!(last, "hundred" | "scale")) {
            close(&mut total, &mut now);
            last = "";
        }
    }
    close(&mut total, &mut now);
    found
}

/// What a word from "zero" to "ninety" is worth.
fn counted(word: &str) -> Option<f64> {
    NUMBERS.iter().position(|n| *n == word).map(|n| n as f64).or_else(|| TENS.iter().position(|n| *n == word).map(|n| (n as f64 + 2.) * 10.))
}

/// "Twelve" or "twenty five" after a point, and how many words that takes.
fn in_tens(words: &[String]) -> Option<(f64, usize)> {
    let v = counted(words.first()?).filter(|v| *v >= 10.)?;
    let unit = words.get(1).and_then(|w| counted(w)).filter(|u| v >= 20. && (1. ..10.).contains(u));
    Some((v + unit.unwrap_or(0.), 1 + unit.is_some() as usize))
}

fn large(word: &str) -> bool {
    word == "hundred" || scale(word).is_some()
}

/// Whether a word is a plain number, or part of one.
fn counts(word: &str) -> bool {
    // Nobody says "007" as seven, longer numbers are not exact any more, and 1.10 may be a version.
    let digits = |w: &str| !w.is_empty() && w.len() <= 15 && w.bytes().all(|c| c.is_ascii_digit());
    let written = match word.split_once('.') {
        None => digits(word) && (word == "0" || !word.starts_with('0')),
        Some((a, b)) => digits(a) && digits(b) && (a == "0" || !a.starts_with('0')) && !b.ends_with('0'),
    };
    written || large(word) || counted(word).is_some()
}

/// "Fifth" and "5th" as five and an ending, and "nineties" and "90s" as ninety and an ending.
fn ending(word: &str) -> Option<(String, &'static str)> {
    let base = match word {
        "first" => "one",
        "third" => "three",
        "fifth" => "five",
        "eighth" => "eight",
        "ninth" => "nine",
        "twelfth" => "twelve",
        w => {
            let tens = |end: &str| w.strip_suffix(end).map(|w| format!("{w}y")).filter(|w| TENS.contains(&w.as_str()));
            if let Some(w) = tens("ieth") {
                return Some((w, "th"));
            }
            if let Some(w) = tens("ies") {
                return Some((w, "s"));
            }
            let figure = w.starts_with(|c: char| c.is_ascii_digit());
            let cut = |end: &str| w.strip_suffix(end).filter(|w| counts(w) && (figure || end == "th"));
            return ["th", "st", "nd", "rd"].iter().find_map(|e| cut(e)).map(|w| (w.to_string(), "th")).or_else(|| cut("s").map(|w| (w.to_string(), "s")));
        }
    };
    Some((base.to_string(), "th"))
}

/// The numbers that are said one after another from this word on, as digits, and where they end.
fn reading(words: &[String], i: usize) -> Option<(usize, Vec<String>)> {
    let at = |k: usize| words.get(k).map_or("", |w| w.as_str());
    // "A hundred" is how people say 100.
    let from = i + (at(i) == "a" && large(at(i + 1))) as usize;
    let mut to = from;
    let joins = |k: usize| match at(k) {
        "and" => large(at(k - 1)) && counts(at(k + 1)),
        "oh" => counts(at(k - 1)) && counted(at(k + 1)).is_some_and(|n| (1. ..10.).contains(&n)),
        "point" => counts(at(k - 1)) && counted(at(k + 1)).is_some(),
        _ => false,
    };
    while counts(at(to)) || to > from && joins(to) {
        to += 1;
    }
    let mut all = values(&words[from..to]);
    if let Some((last, end)) = ending(at(to)) {
        let whole = values(&[&words[from..to], &[last]].concat());
        // "Twenty fifth" is one number, and "five first" is two.
        if whole.len() == all.len().max(1) {
            all = whole;
            *all.last_mut()? += end;
            to += 1;
        }
    }
    (to > from).then_some((to, all))
}

/// The same words with each number as digits, so "five" is "5" and "twenty five" is "25".
fn in_digits(words: &[String]) -> Vec<String> {
    let (mut out, mut i) = (Vec::with_capacity(words.len()), 0);
    while i < words.len() {
        match reading(words, i) {
            Some((to, numbers)) => {
                out.extend(numbers);
                i = to;
            }
            None => {
                out.push(words[i].clone());
                i += 1;
            }
        }
    }
    out
}

/// The same as `words`, but a point or a colon inside a number stays, so 2.5 is not 25.
pub fn figures(text: &str) -> Vec<String> {
    let inside = |w: &[char], k: usize| k > 0 && matches!(w[k], '.' | ':') && [Some(&w[k - 1]), w.get(k + 1)].iter().all(|c| c.is_some_and(|c| c.is_ascii_digit()));
    text.split(|c: char| c.is_whitespace() || matches!(c, '-' | '\u{2013}' | '\u{2014}' | '/')).filter(|w| !plain(w).is_empty()).map(|w| {
        let w: Vec<char> = w.chars().collect();
        (0..w.len()).filter(|k| w[*k].is_alphanumeric() || inside(&w, *k)).flat_map(|k| w[k].to_lowercase()).collect()
    }).collect()
}

/// What a number counts, by its sign and by its word. `words` and `figures` drop the signs, and 25% is not 25.
const UNITS: &[(char, &[&str])] = &[('-', &["minus", "negative"]), ('/', &[]), ('%', &["percent"]), ('$', &["dollars", "dollar"]), ('\u{a3}', &["pounds", "pound"]), ('\u{20ac}', &["euros", "euro"]), ('\u{b0}', &["degrees", "degree"])];

fn unit(word: &str) -> u8 {
    UNITS.iter().position(|u| u.1.contains(&word)).map_or(0, |n| 1 << n)
}

/// The signs beside the numbers in each part that `figures` makes of a text.
fn signs(text: &str) -> Vec<u8> {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    text.split_whitespace().flat_map(|chunk| {
        let mut before = '-';
        let mut all = Vec::new();
        for part in chunk.split_inclusive(['-', '\u{2212}', '\u{2013}', '\u{2014}', '/']) {
            let body = part.trim_end_matches(['-', '\u{2212}', '\u{2013}', '\u{2014}', '/']);
            let after = part[body.len()..].chars().next();
            if !plain(body).is_empty() {
                let has = body.contains(|c: char| c.is_ascii_digit());
                let sign = |k: usize| match UNITS[k].0 {
                    '-' => all.is_empty() && before == 'm',
                    '/' => before == '/' && digit(body.chars().next()) || after == Some('/') && digit(body.chars().last()),
                    c => body.contains(c),
                };
                all.push(if has { (0..UNITS.len()).filter(|k| sign(*k)).map(|k| 1 << k).sum() } else { 0 });
            }
            before = match after {
                Some('/') => '/',
                // A dash with nothing but a bracket or a currency in front of it is a minus. A long one is not.
                Some(c) if all.is_empty() && c != '\u{2014}' => 'm',
                _ => '-',
            };
        }
        all
    }).collect()
}

/// A word as `figures` reads it, with the signs of each part.
#[derive(Clone)]
pub struct Piece {
    pub words: Vec<String>,
    signs: Vec<u8>,
    /// Whether a comma, a pause or another speaker parts it from the next.
    pub parted: bool,
}

impl Piece {
    pub fn new(word: &str, parted: bool) -> Piece {
        Piece { words: figures(word), signs: signs(word), parted }
    }
    /// One piece for each part of a joined word.
    pub fn split(self) -> Vec<Piece> {
        let n = self.words.len();
        self.words.into_iter().zip(self.signs).enumerate().map(|(i, (w, s))| Piece { words: vec![w], signs: vec![s], parted: self.parted && i + 1 == n }).collect()
    }
}

/// A number that takes one or more words.
#[derive(Clone, Debug)]
pub struct Figure {
    pub from: usize,
    pub to: usize,
    /// As digits. None when it cannot be read for certain, as in "7:30", "10k" or "two and a half".
    pub value: Option<String>,
    /// Its digits alone.
    pub digits: String,
    /// Nothing parts its words, so it is not a list such as "twenty, five".
    whole: bool,
    /// Written with digits at least in part.
    written: bool,
    /// What it counts, a bit for each of `UNITS`, and whether the word for that is one of its words.
    units: u8,
    named: bool,
}

/// Words for a number that cannot be read for certain.
const VAGUE: &[&str] = &["half", "halves", "quarter", "quarters", "thirds", "dozen", "dozens", "hundreds", "thousands", "millions", "billions", "trillions"];

/// Every number in a run of words, also the parts it can be taken for, in the order they start.
pub fn numbered(list: &[Piece]) -> Vec<Figure> {
    let words: Vec<String> = list.iter().flat_map(|p| p.words.iter().cloned()).collect();
    let signs: Vec<u8> = list.iter().flat_map(|p| p.signs.iter().copied()).collect();
    let owner: Vec<usize> = list.iter().enumerate().flat_map(|(i, p)| p.words.iter().map(move |_| i)).collect();
    let parted = |k: usize| list[owner[k]].parted && owner.get(k + 1) != Some(&owner[k]);
    let odd = |k: usize| words.get(k).is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()) || VAGUE.contains(&w.as_str()));
    let mut found: Vec<Figure> = Vec::new();
    let mut add = |a: usize, b: usize, read: bool| {
        if a >= b {
            return;
        }
        let before = a.checked_sub(1).map_or(0, |k| unit(&words[k]) & 1);
        let after = words.get(b).filter(|_| !parted(b - 1)).map_or(0, |w| unit(w) & !1);
        let units = signs[a..b].iter().fold(0, |all, s| all | s);
        let value = in_digits(&words[a..b]).join(" ");
        let digits: String = value.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
        // Once as it stands, and once with "minus" or "percent", which is a sign on the other side.
        for (named, a, b) in [(false, a, b), (true, a - (before > 0) as usize, b + (after > 0) as usize)] {
            // Only whole words of the list.
            if named && before | after == 0 || a > 0 && owner[a - 1] == owner[a] || owner.get(b) == Some(&owner[b - 1]) {
                continue;
            }
            found.push(Figure { from: owner[a], to: owner[b - 1] + 1, digits: digits.clone(), value: read.then(|| value.clone()), whole: !(a..b - 1).any(parted), written: words[a..b].iter().any(|w| w.contains(|c: char| c.is_ascii_digit())), units: if named { units | before | after } else { units }, named });
        }
    };
    let mut i = 0;
    while i < words.len() {
        let Some((to, numbers)) = reading(&words, i) else {
            if odd(i) {
                add(i, i + 1, false);
            }
            i += 1;
            continue;
        };
        add(i, to, true);
        // "In 2004, 300 people" and "between one hundred and two hundred" hold two numbers each.
        for split in [&parted as &dyn Fn(usize) -> bool, &|k| numbers.len() > 1 && words[k] == "and"] {
            let mut a = i;
            for k in (i..to).filter(|k| split(*k)) {
                add(a, k + (words[k] != "and") as usize, true);
                a = k + 1;
            }
            if a > i {
                add(a, to, true);
            }
        }
        // What follows can belong to it.
        if words[to..].starts_with(&["and".to_string(), "a".to_string()]) && odd(to + 2) {
            add(i, to + 3, false);
        } else if odd(to) || words.get(to).is_some_and(|w| w == "second") {
            add(i, to + 1, false);
        }
        i = to;
    }
    found.sort_by_key(|f| f.from);
    found
}

/// Whether a joined word is the same as these written words: for certain, perhaps, or not at all.
/// "20-30" may be "twenty to thirty".
pub fn unfolds(joined: &Piece, written: &[Piece]) -> Option<bool> {
    let words: Vec<String> = written.iter().flat_map(|p| p.words.iter().cloned()).collect();
    let (a, b) = (in_digits(&joined.words), in_digits(&words));
    let signed = |mut all: Vec<u8>| {
        all.retain(|s| *s != 0);
        all
    };
    let number = |w: Option<&String>| w.is_some_and(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    let digits = |l: &[String]| l.concat().chars().filter(char::is_ascii_digit).collect::<String>();
    let ends = |l: &[String]| number(l.first()) && number(l.last());
    if a.iter().map(|w| stem(w)).eq(b.iter().map(|w| stem(w))) {
        return Some(signed(joined.signs.clone()) == signed(written.iter().flat_map(|p| p.signs.clone()).collect()));
    }
    (ends(&a) && ends(&b) && b.len() <= a.len() + 1 && digits(&a) == digits(&b)).then_some(false)
}

/// Whether two numbers are the same: for certain, perhaps, or not at all. Perhaps is for one in digits
/// and one in letters where either has more than one meaning, such as "7:30", or "three fifty" for 350.
/// Perhaps is also for the same digits with another unit, such as 25% and "twenty five".
pub fn alike(a: &Figure, b: &Figure) -> Option<bool> {
    // Two words in digits, or two in letters, are compared as they stand.
    if a.to - a.from == 1 && b.to - b.from == 1 && a.written == b.written && a.value != b.value {
        return None;
    }
    // The word for a unit only counts as part of a number where the other side has that unit too.
    if (a.named || b.named) && a.units != b.units {
        return None;
    }
    match (&a.value, &b.value) {
        (Some(x), Some(y)) if x == y => Some(a.whole && b.whole && a.units == b.units),
        (Some(_), Some(_)) => (a.digits == b.digits).then_some(false),
        _ => (a.written != b.written).then_some(false),
    }
}

/// Whether a comma or a full stop follows a written word.
pub fn pauses(word: &str) -> bool {
    word.ends_with([',', '.', ';', ':', '!', '?'])
}

/// A text without the punctuation around it. A sign or a point in front of a number stays, and so do the
/// quotation marks right after one: 6' is six feet, and 6" and 6'' are six inches.
pub fn bare(text: &str) -> &str {
    let text = text.trim_start_matches(['(', '[', '"', '\'', '\u{201c}', '\u{2018}', '*']);
    let end = text.trim_end_matches(['.', ',', '!', '?', ';', ':', ')', ']', '"', '\'', '\u{2026}', '\u{201d}', '\u{2019}', '*', '-', '\u{2013}', '\u{2014}']);
    let after = text[end.len()..].trim_start_matches(['"', '\'', '\u{201d}', '\u{2019}']);
    if end.ends_with(char::is_numeric) { &text[..text.len() - after.len()] } else { end }
}

fn sign(c: char) -> bool {
    c.is_numeric() || UNITS[2..].iter().any(|u| u.0 == c)
}

/// The words as they are written, signs and points too, each with the place of the chunk it is in.
/// "25-year-old" is three words, while "-25", "20-30" and "2.5" are one each. "1,000" is "1000".
fn written(chunks: &[&str]) -> Vec<(usize, String)> {
    let thousands = |w: &str| w.len() > 4 && w.bytes().rev().enumerate().all(|(i, c)| if i % 4 == 3 { c == b',' } else { c.is_ascii_digit() });
    chunks.iter().enumerate().flat_map(|(at, chunk)| {
        let list = if matches!(*chunk, "-" | "\u{2013}" | "\u{2212}") && chunks.get(at + 1).is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())) {
            vec!["-".to_string()]
        } else if chunk.contains(sign) {
            let c: Vec<char> = chunk.to_lowercase().chars().collect();
            // A dash in front of a letter parts two words. A long one is only kept between numbers.
            let parts = |k: usize| matches!(c[k], '-' | '\u{2013}' | '\u{2014}') && c.get(k + 1).is_some_and(|n| n.is_alphabetic()) || c[k] == '\u{2014}' && !(k > 0 && c[k - 1].is_numeric());
            let text: String = (0..c.len()).map(|k| if parts(k) { ' ' } else { c[k] }).collect();
            text.split(' ').map(bare).filter(|w| !w.is_empty()).map(|w| if thousands(w) { w.replace(',', "") } else { w.to_string() }).collect()
        } else {
            words(chunk)
        };
        list.into_iter().map(move |w| (at, w))
    }).collect()
}

/// Where each number, sign, currency, percent and unit stands among written words. "One" alone is seldom a
/// number, so it only counts on request.
fn runs(list: &[(usize, String)], one: bool) -> Vec<(usize, usize)> {
    let words: Vec<String> = list.iter().map(|w| w.1.clone()).collect();
    let (mut all, mut i) = (Vec::<(usize, usize)>::new(), 0);
    while i < words.len() {
        let w = words[i].as_str();
        let alone = w.contains(|c| sign(c) || c == '-') || unit(w) > 0 || w == "double" || VAGUE.contains(&w);
        let to = reading(&words, i).map_or(i + alone as usize, |r| r.0);
        if to > i && (one || words[i..to] != ["one"]) {
            match all.last_mut() {
                Some(run) if run.1 == i => run.1 = to,
                _ => all.push((i, to)),
            }
        }
        i = to.max(i + 1);
    }
    all
}

/// Quotes both sides where a number, a sign, a currency, a percent or a unit is not written the same, or the
/// word right before or after it is not. Only a plain whole number may be in digits here and in words there.
/// Whether the two sides mean the same is not known, and not said.
pub fn check_number(script: &str, heard: &str) -> Option<String> {
    let chunks: [Vec<&str>; 2] = [script, heard].map(|s| s.split_whitespace().collect());
    let list = [written(&chunks[0]), written(&chunks[1])];
    let one = list.iter().flatten().any(|w| w.1 == "1");
    let [x, y] = [runs(&list[0], one), runs(&list[1], one)];
    let number = |w: &str| w.contains(char::is_numeric);
    let plain = list.iter().flatten().all(|(_, w)| unit(w) == 0 && w != "point" && if number(w) { w.bytes().all(|c| c.is_ascii_digit()) } else { w.chars().all(char::is_alphabetic) });
    let words = |k: usize, r: &(usize, usize)| list[k][r.0..r.1].iter().map(|w| w.1.clone()).collect::<Vec<_>>();
    let value = |k: usize, r: &(usize, usize)| list[k][r.0..r.1].chunk_by(|p, q| p.0 == q.0 || !pauses(chunks[k][p.0])).flat_map(|l| in_digits(&l.iter().map(|w| w.1.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
    let beside = |k: usize, r: &(usize, usize)| [r.0.checked_sub(1), Some(r.1)].map(|i| i.and_then(|i| list[k].get(i)).map(|w| w.1.as_str()));
    let same = |(p, q): &(&(usize, usize), &(usize, usize))| {
        let (m, n) = (words(0, p), words(1, q));
        let digits = |l: &[String]| l.iter().any(|w| number(w));
        beside(0, p) == beside(1, q) && value(0, p) == value(1, q) && (m == n || plain && digits(&m) != digits(&n))
    };
    let head = x.iter().zip(&y).take_while(same).count();
    let tail = x[head..].iter().rev().zip(y[head..].iter().rev()).take_while(same).count();
    let (x, y) = (&x[head..x.len() - tail], &y[head..y.len() - tail]);
    if x.is_empty() && y.is_empty() {
        return None;
    }
    // From the first of them to the last. The words beside them are shown where they are not the same, and
    // all words are where one side has no number.
    let before = x.first().zip(y.first()).is_none_or(|(p, q)| beside(0, p)[0] != beside(1, q)[0]) as usize;
    let after = x.last().zip(y.last()).is_none_or(|(p, q)| beside(0, p)[1] != beside(1, q)[1]) as usize;
    let text = |k: usize, runs: &[(usize, usize)]| {
        let (from, to) = runs.first().zip(runs.last()).map_or((0, list[k].len()), |(p, q)| (p.0.saturating_sub(before), (q.1 + after).min(list[k].len())));
        let part = &list[k][from..to];
        quote(bare(&chunks[k][part.first().map_or(0, |w| w.0)..part.last().map_or(0, |w| w.0 + 1)].join(" ")))
    };
    Some(format!("Check this part: the script has {}, and {} was heard.", text(0, x), text(1, y)))
}

/// Words that turn a line around when one stands in for the other. Forms are listed where the
/// stem does not join them.
const OPPOSITES: &[(&str, &str)] = &[
    ("up upward", "down downward"), ("on", "off"), ("in inside indoors", "out outside outdoors"), ("left", "right"), ("open", "close shut"), ("more", "less fewer"), ("before", "after"), ("above over", "below under beneath"),
    ("start began begin begun", "stop end finish"), ("first", "last"), ("always", "never"), ("everybody everyone all", "nobody none"), ("everything", "nothing"), ("hot warm", "cold cool"), ("hotter warmer", "colder cooler"),
    ("fast quick", "slow"), ("faster quicker", "slower"), ("high", "low"), ("higher", "lower"), ("big large", "small little"), ("bigger larger", "smaller"), ("long", "short"), ("longer", "shorter"), ("light", "dark heavy"), ("lighter", "darker heavier"),
    ("good great", "bad terrible"), ("better", "worse"), ("best", "worst"), ("love", "hate"), ("buy bought", "sell sold"), ("win won", "lose lost"), ("push", "pull"), ("add", "remove"), ("increase", "decrease reduce"), ("raise", "lower"), ("rise rose", "fall fell"),
    ("early", "late"), ("earlier", "later"), ("easy", "hard difficult"), ("easier", "harder"), ("full", "empty"), ("true", "false"), ("safe", "dangerous unsafe"), ("loud", "quiet"), ("louder", "quieter"), ("same", "different"), ("forward", "backward back"),
    ("accept", "reject refuse"), ("allow", "forbid ban"), ("pass", "fail"), ("remember", "forget forgot"), ("alive", "dead"), ("strong", "weak"), ("stronger", "weaker"), ("wet", "dry"), ("clean", "dirty"), ("rich", "poor"), ("old", "new young"), ("older", "newer younger"),
    ("north", "south"), ("east", "west"), ("day", "night"), ("with", "without"), ("to toward towards", "from"), ("arrive", "leave"), ("tighten", "loosen"), ("lock", "unlock"), ("maximum most", "minimum least"), ("plus", "minus"), ("enable", "disable"), ("like", "dislike"),
];

/// Where each side of a pair of opposites stands. A word said twice in a row is still said once.
fn sides(line: &[String], (a, b): &(&str, &str)) -> Vec<(bool, String)> {
    let side = |list: &str, w: &str| list.split(' ').any(|x| x == w || w.len() > 3 && stem(x) == stem(w));
    let mut all: Vec<(bool, String)> = line.iter().filter_map(|w| if side(a, w) { Some((true, w.clone())) } else { side(b, w).then(|| (false, w.clone())) }).collect();
    all.dedup_by_key(|x| x.0);
    all
}

/// An opposite that was heard in place of the written word, or the two sides in another order.
fn turned(written: &[String], said: &[String]) -> Option<(String, String)> {
    OPPOSITES.iter().find_map(|pair| {
        let (x, y) = (sides(written, pair), sides(said, pair));
        // Extra words around the line can hold either side, as in "you have to keep it from the fire".
        let lost = x.iter().find(|p| y.iter().all(|q| q.0 != p.0)).zip(y.first());
        let swapped = || x.iter().zip(&y).find(|(p, q)| x.len() == y.len() && p.0 != q.0);
        lost.or_else(swapped).map(|(p, q)| (p.1.clone(), q.1.clone()))
    })
}

/// Whether two opposites both occur, and not in the same way in both lines. Words alone cannot tell
/// which of them belongs to the line.
pub fn opposites(written: &[String], said: &[String]) -> bool {
    OPPOSITES.iter().any(|pair| {
        let [x, y] = [written, said].map(|l| sides(l, pair).into_iter().map(|p| p.0).collect::<Vec<_>>());
        // A pair that only stands in the extra words says nothing about the line.
        !x.is_empty() && x != y && [true, false].iter().all(|side| x.contains(side) || y.contains(side))
    })
}

/// Whether the two are not the same text and hold a "not" or half of a pair of opposites. Which part such
/// a word belongs to cannot be told from the words. A number is the same word in digits and in letters.
pub fn risky(written: &str, heard: &str) -> bool {
    let said = |line: &str| words(line).into_iter().filter(|w| !filler(w)).collect::<Vec<_>>();
    let (a, b) = (said(written), said(heard));
    in_digits(&a) != in_digits(&b) && a.iter().chain(&b).any(|w| denies(w) || OPPOSITES.iter().any(|pair| !sides(std::slice::from_ref(w), pair).is_empty()))
}

/// How the spoken words could mean something else than the written ones, as far as denials and
/// common opposites show it.
pub fn differs(written: &[String], said: &[String]) -> Option<String> {
    let count = |w: &[String]| w.iter().filter(|w| denies(w)).count();
    let (a, b) = (count(written), count(said));
    if a != b {
        return Some(format!("The meaning may be different: Studio counts {a} word(s) such as \u{201c}not\u{201d} or \u{201c}no\u{201d} in the script line and {b} in the words heard for it."));
    }
    turned(written, said).map(|(a, b)| format!("The meaning may be different: the script line has \u{201c}{a}\u{201d}, and \u{201c}{b}\u{201d} was heard."))
}

/// Whether a written word closes a sentence.
pub fn ends_sentence(word: &str) -> bool {
    let w = word.trim_end_matches(['"', '\'', '\u{201d}', '\u{2019}', ')', ']', '*']);
    // "So was I." ends a sentence. Other single letters are more often part of a name.
    let initials = w != "I." && w.len() <= 4 && w.ends_with('.') && w.chars().filter(|c| *c == '.').count() * 2 == w.chars().count();
    w.ends_with(['.', '!', '?', '\u{2026}', '\u{3002}', '\u{ff01}', '\u{ff1f}']) && !initials && !TITLES.contains(&w.to_lowercase().as_str())
}

/// A sound written down instead of a word: [laughter], (applause), *laughs*.
pub fn sound(word: &str) -> Option<String> {
    let w = word.trim_end_matches(['.', ',', '!']);
    let wrapped = [('[', ']'), ('(', ')'), ('*', '*')].iter().any(|(a, b)| w.len() > 2 && w.starts_with(*a) && w.ends_with(*b));
    wrapped.then(|| plain(w))
}

pub fn quote(text: &str) -> String {
    let short: Vec<&str> = text.split_whitespace().collect();
    if short.len() <= 14 { format!("\u{201c}{}\u{201d}", short.join(" ")) } else { format!("\u{201c}{}\u{2026}\u{201d}", short[..12].join(" ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_join_forms_and_keep_words_apart() {
        for (a, b) in [("charge", "charging"), ("run", "running"), ("battery", "batteries"), ("five", "5"), ("camera", "cameras"), ("tell", "telling")] {
            assert_eq!(stem(a), stem(b), "{a} {b}");
        }
        for (a, b) in [("bus", "bu"), ("glass", "glas"), ("sing", "s"), ("red", "r"), ("university", "universe")] {
            assert_ne!(stem(a), stem(b), "{a} {b}");
        }
    }

    #[test]
    fn sentence_ends() {
        for w in ["done.", "what?", "I.", "\u{201c}go!\u{201d}", "well\u{2026}"] {
            assert!(ends_sentence(w), "{w}");
        }
        for w in ["Dr.", "U.S.", "J.", "p.m.", "3.5", "and", "word,"] {
            assert!(!ends_sentence(w), "{w}");
        }
    }

    #[test]
    fn only_a_plain_whole_number_may_be_written_another_way() {
        for (a, b) in [
            ("Twenty five dogs.", "25 dogs"), ("in nineteen forty five", "in 1945"), ("two hundred and five", "205"), ("(5) doors, 1,000 doors", "five doors, one thousand doors"), ("between four and five", "between 4 and 5"), ("The 20-second door", "the twenty second door"),
            ("the last one", "the last"), ("one dog", "a dog"), ("a dog \u{2014} and a cat", "a dog and a cat"), ("$9.99 -5% 1/2 7:30", "$9.99, -5%, 1/2, 7:30."), ("5th half", "5th half"),
        ] {
            assert_eq!((check_number(a, b), check_number(b, a)), (None, None), "{a} | {b}");
        }
        for (a, b) in [
            ("four billion", "four million"), ("thirty people", "thirteen people"), ("one dog", "two dogs"), ("1 dog", "a dog"), ("millions of people", "billions of people"), ("in 1945", "in 1946"), ("a hundred ways", "one hundred ways"), ("5 seconds", "for five, five seconds"),
            ("four billion dollars", "4,000,000,000 dollars"), ("5% more", "five percent more"), ("$5 bags", "five dollars bags"), ("1.5 doors", "fifteen doors"), ("3.5 doors", "35 doors"), ("1,5 doors", "15 doors"), ("-5 doors", "five doors"), ("- 5 doors", "5 doors"), ("1/2 doors", "one two doors"),
            ("007", "seven"), ("5\u{b0}", "five"), ("\u{a5}5", "five"), ("5th door", "five door"), ("20-30 doors", "twenty thirty doors"), ("twenty, five doors", "25 doors"), ("5 big doors", "five doors"), ("half a dozen", "a dozen"), ("5 doors", "doors"), ("4 5", "five four"),
            ("6' long", "6\" long"), ("6' long", "6'' long"), ("\"cut it to 6'.\"", "\"cut it to 6\".\""), ("6\u{2019}", "6"),
        ] {
            assert!(check_number(a, b).is_some() && check_number(b, a).is_some(), "{a} | {b}");
        }
        let long = "The balance is negative nine dollars and ninety nine cents.";
        assert_eq!(check_number("The balance is $9.99.", long).unwrap(), "Check this part: the script has \u{201c}$9.99\u{201d}, and \u{201c}negative nine dollars and ninety nine cents\u{201d} was heard.");
    }

    #[test]
    fn denials_are_counted() {
        for (a, b) in [("do not go", "don't go"), ("I can not", "I cannot")] {
            assert_eq!(differs(&words(a), &words(b)), None, "{a} | {b}");
        }
        for (a, b) in [("it was not safe", "it was safe"), ("it was safe", "it was never safe")] {
            assert!(differs(&words(a), &words(b)).is_some(), "{a} | {b}");
        }
    }

    #[test]
    fn opposites_are_noticed_and_other_wording_is_not() {
        for (a, b) in [
            ("turn it up", "turn it down"), ("turn it up a little", "turn it a little down"), ("the light is on", "the light is off"), ("go left and then right", "go right and then left"), ("open the valve", "close the valve"),
            ("it opened early", "it closed early"), ("it gets warmer at night", "it gets colder at night"), ("check it before you drive", "check it after you drive"), ("we sold the house", "we bought the house"), ("use more salt", "use less salt"),
            ("she loved the soup", "she hated the soup"), ("the team won", "the team lost"), ("it was the best day", "it was the worst day"), ("tightening the bolt", "loosening the bolt"), ("prices are increasing", "prices are decreasing"),
        ] {
            assert!(differs(&words(a), &words(b)).is_some(), "{a} | {b}");
        }
        for (a, b) in [
            ("turn on the light", "turn the light on"), ("turn it up", "turn it up, up, up"), ("go left and then right", "so go left and then right"), ("pick up the box", "pick the box up"), ("we sold the house", "we were selling the house"),
            ("it is right here", "it is here"), ("put the lid on", "put on the lid"), ("she came in from the cold", "she came in out of the cold"), ("open it", "you open it"), ("the last one", "the last"),
        ] {
            assert_eq!(differs(&words(a), &words(b)), None, "{a} | {b}");
        }
    }

    #[test]
    fn opposites_in_both_lines_are_doubtful() {
        for (a, b) in [("open the window at night", "I am open to it, close the window at night"), ("turn the heat up", "come down here and turn the heat up"), ("he came before lunch", "after that he came before lunch")] {
            assert!(opposites(&words(a), &words(b)), "{a} | {b}");
        }
        for (a, b) in [("go left and then right", "so go left and then right"), ("open it", "you open it"), ("we sold the house", "left or right, we sold the house")] {
            assert!(!opposites(&words(a), &words(b)), "{a} | {b}");
        }
    }

    #[test]
    fn a_number_is_one_word_in_digits_and_in_letters() {
        // "Open" makes every difference count.
        let differ = |a: &str, b: &str| risky(&format!("Open {a} now."), &format!("open {b} now")) || risky(&format!("Open {b} now."), &format!("open {a} now"));
        for (a, b) in [
            ("5 doors", "five doors"), ("1 door", "one door"), ("0 doors", "zero doors"), ("25 doors", "twenty five doors"), ("25 doors", "twenty-five doors"), ("205 doors", "two hundred and five doors"), ("100 doors", "a hundred doors"),
            ("1,000 doors", "one thousand doors"), ("5 million", "five million"), ("5,000,000", "five million"), ("in 1945", "in nineteen forty five"), ("5, 5 doors", "five, five doors"), ("the 20-second door", "the twenty second door"),
            ("4 or 5", "four or five"), ("(5) doors", "five doors"), ("5. Doors", "five doors"), ("100 and left", "one hundred and left"),
        ] {
            assert!(!differ(a, b), "{a} | {b}");
        }
        for (a, b) in [
            ("5 doors", "six doors"), ("5 doors", "five big doors"), ("5 doors", "five five doors"), ("4 5", "five four"), ("4 5", "forty five"), ("007", "seven"), ("5th door", "five door"), ("100 left", "one hundred and left"), ("opened 5", "open five"), ("a door", "one door"),
        ] {
            assert!(differ(a, b), "{a} | {b}");
        }
    }

    #[test]
    fn numbers_of_several_words_are_read_as_a_whole() {
        let read = |s: &str| {
            let pieces: Vec<Piece> = s.split(' ').map(|w| Piece::new(w, w.ends_with(','))).collect();
            let all = numbered(&pieces);
            all.into_iter().find(|f| (f.from, f.to) == (0, pieces.len())).unwrap_or_else(|| panic!("{s}"))
        };
        for (a, b) in [
            ("twenty five", "25"), ("twenty-five", "25"), ("three hundred", "300"), ("a hundred and twenty", "120"), ("two thousand", "2,000"), ("nineteen ninety", "1990"), ("nineteen oh five", "1905"), ("two thousand and five", "2005"),
            ("twenty twenty five", "2025"), ("fifteen hundred", "1500"), ("two point five", "2.5"), ("two point three million", "2,300,000"), ("one point five million", "1.5 million"), ("twenty fifth", "25th"), ("nineteen nineties", "1990s"), ("one oh one", "101"),
            ("twenty five percent", "25%"), ("25 percent", "25%"), ("minus twenty five", "-25"), ("twenty five dollars", "$25"), ("one point five million dollars", "$1.5 million"), ("twenty five degrees", "25\u{b0}"), ("3/4", "3/4"), ("minus five percent", "-5%"),
        ] {
            assert_eq!((alike(&read(a), &read(b)), alike(&read(b), &read(a))), (Some(true), Some(true)), "{a} | {b}");
        }
        for (a, b) in [("three fifty", "350"), ("seven thirty", "7:30"), ("three", "3:00"), ("ten thousand", "10k"), ("two and a half", "2.5"), ("half", "1/2"), ("twenty second", "22nd"), ("five five five one", "5551"), ("twenty, five", "25"),
            ("twenty five", "25%"), ("twenty five", "$25"), ("25", "25%"), ("twenty five", "-25"), ("five", "\u{2212}5"), ("one twenty five", "1/25")] {
            assert_eq!((alike(&read(a), &read(b)), alike(&read(b), &read(a))), (Some(false), Some(false)), "{a} | {b}");
        }
        for (a, b) in [
            ("twenty five", "2.5"), ("fifty", "15"), ("fifteen", "50"), ("three thousand", "300"), ("two million", "2 billion"), ("one million two million", "3 million"), ("twenty fifth", "26th"), ("one hundred and five", "100"), ("nineteen ninety", "1919"),
            ("one point ten", "1.1"), ("2.5", "25"),
        ] {
            assert_eq!((alike(&read(a), &read(b)), alike(&read(b), &read(a))), (None, None), "{a} | {b}");
        }
    }

    #[test]
    fn slips() {
        assert!(near("aperture", "apertur") && near("camera", "camara"));
        assert!(!near("million", "billion") && !near("10000", "10001"));
        assert!(!near("cat", "car") && !near("camera", "cameral2"));
    }
}
