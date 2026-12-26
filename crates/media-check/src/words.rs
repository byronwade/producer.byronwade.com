//! Words made comparable: small spelling, spacing and number differences between a page and a voice.
use unicode_normalization::UnicodeNormalization;

/// One form for letters that can be stored in two ways, such as \u{e9} and e with a separate accent.
pub fn one_form(s: &str) -> String {
    s.nfc().collect()
}

/// Letters of scripts that put no spaces between words: Thai, Lao, Burmese, Khmer, kana and Chinese characters.
fn unspaced(c: char) -> bool {
    matches!(c as u32, 0xE00..=0xEFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3041..=0x30FF | 0x31F0..=0x31FF | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF66..=0xFF9F | 0x20000..=0x3FFFF)
}

/// Cut a run of letters where one of those scripts begins, and between its letters. Nothing else is cut.
pub fn letters(word: &str) -> Vec<String> {
    let (mut out, mut open) = (Vec::<String>::new(), false);
    for c in word.chars() {
        let alone = unspaced(c);
        match out.last_mut() { Some(last) if open && !alone => last.push(c), _ => out.push(c.into()) }
        open = !alone;
    }
    out
}

/// How many words this is worth. Two letters of an unspaced script are about one word.
pub fn length(words: &[String]) -> f64 {
    words.iter().map(|w| if w.starts_with(unspaced) { 0.5 } else { 1. }).sum()
}

/// Changes needed to turn one word into the other. Two swapped letters count as one.
pub fn steps(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let w = b.len() + 1;
    let mut t = vec![0; (a.len() + 1) * w];
    (0..w).for_each(|j| t[j] = j);
    for i in 1..=a.len() {
        t[i * w] = i;
        for j in 1..w {
            let mut best = (t[(i - 1) * w + j] + 1).min(t[i * w + j - 1] + 1).min(t[(i - 1) * w + j - 1] + (a[i - 1] != b[j - 1]) as usize);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(t[(i - 2) * w + j - 2] + 1);
            }
            t[i * w + j] = best;
        }
    }
    t[a.len() * w + b.len()]
}

const SMALL: &[&str] = &["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen",
    "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
const TENS: &[&str] = &["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// Lower case letters and digits. "1943", "nineteen forty-three" and "19 43" come out the same.
pub fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let text = one_form(text);
    let words = text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}')))
        .flat_map(|raw| letters(&raw.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>()));
    for word in words {
        if let Some(n) = SMALL.iter().position(|s| *s == word) {
            out.push(n.to_string());
        } else if let Some(n) = TENS.iter().position(|s| *s == word) {
            out.push(((n + 2) * 10).to_string());
        } else if word.len() <= 4 && word.bytes().all(|b| b.is_ascii_digit()) {
            let two = |s: &str, out: &mut Vec<String>| {
                let n: usize = s.parse().unwrap_or(0);
                if n < 20 || n.is_multiple_of(10) { out.push(n.to_string()) } else { out.extend([(n / 10 * 10).to_string(), (n % 10).to_string()]) }
            };
            match word.len() {
                4 => { two(&word[..2], &mut out); two(&word[2..], &mut out) }
                3 => out.push(word),
                _ => two(&word, &mut out),
            }
        } else {
            out.push(word);
        }
    }
    out
}

/// The same word, allowing for what a listener mishears by a letter or two.
pub fn alike(a: &str, b: &str) -> bool {
    if a == b { return true }
    let (n, m) = (a.chars().count(), b.chars().count());
    let long = n.max(m);
    long >= 4 && n.abs_diff(m) <= 2 && !a.starts_with(|c: char| c.is_ascii_digit()) && steps(a, b) <= (long / 4).max(1)
}

const LIGHT: &[&str] = &["a", "an", "the", "and", "or", "but", "of", "to", "in", "on", "at", "it", "its", "is", "are", "was", "be", "i", "you", "he",
    "she", "we", "they", "me", "him", "her", "us", "my", "your", "that", "this", "so", "for", "with", "do", "not", "im", "oh", "well", "uh", "um", "no", "yes", "yeah", "just"];

/// What a word is worth as proof that a line was said.
pub fn weight(word: &str) -> f64 {
    if LIGHT.contains(&word) { 0.35 } else if word.starts_with(unspaced) { 0.5 } else { 1. }
}
