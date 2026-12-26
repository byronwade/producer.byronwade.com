//! Words as they are searched, text that must not leave the computer, and dates people say.

use std::collections::HashSet;

/// Stands between the end of one line and the start of the next, so a phrase can be found across them.
pub const JOIN: &str = "xjoinx";
/// Between two words of an indexed text. Not a letter, so the search engine splits there.
pub const GAP: char = '\u{1f}';
/// Words kept from each side of a join. A phrase of one more word than this can still be found.
pub const EDGE: usize = 7;

/// Written without spaces, so each character is a word of its own.
fn alone(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff)
}

/// One word the way it is indexed. The index and every question go through this. Capitals, accents
/// and word endings are left to the search engine.
pub fn flat(word: &str) -> String {
    clean(word, false)
}

fn clean(word: &str, apostrophes: bool) -> String {
    let mut out = String::with_capacity(word.len());
    for (i, c) in word.char_indices() {
        match c {
            '\'' | '\u{2018}' | '\u{2019}' if apostrophes => out.push('\''),
            '\'' | '\u{2018}' | '\u{2019}' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{feff}' => {}
            ',' if out.ends_with(|c: char| c.is_ascii_digit()) && word[i + 1..].bytes().take_while(u8::is_ascii_digit).count() == 3 => {}
            c if alone(c) => out.extend([' ', c, ' ']),
            c if c.is_control() || c == '"' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

pub fn flat_words<'a>(words: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for (i, w) in words.enumerate() {
        if i > 0 { out.push(GAP) }
        out += &flat(w);
    }
    out
}

/// The tokens in a word or a text.
pub fn tokens(text: &str) -> Vec<String> {
    text.split_whitespace().flat_map(|w| flat(w).split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(str::to_lowercase).collect::<Vec<_>>()).collect()
}

/// The words as they are spelled, apart from capitals. The search engine takes "we'll" for "well" and "news" for
/// "new". This does not.
pub fn real(text: &str) -> Vec<String> {
    text.split_whitespace().flat_map(|w| clean(w, true).split(|c: char| !c.is_alphanumeric() && c != '\'').map(|t| t.trim_matches('\'').to_lowercase()).filter(|t| !t.is_empty()).collect::<Vec<_>>()).collect()
}

/// Words as they are spelled, in a form that the search engine cannot take an ending or an accent off: letters beyond
/// plain ones move to a private range, and a private letter ends each word.
pub fn sealed(words: &[String]) -> String {
    const SEAL: char = '\u{e000}';
    words.iter().map(|w| w.chars().map(|c| match c {
        '\'' => SEAL,
        c if c.is_ascii() => c,
        c => char::from_u32(0xf0000 + c as u32).unwrap_or(c),
    }).chain([SEAL]).collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// "1 line" or "2 lines".
pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else if what.ends_with("ch") { "es" } else { "s" })
}

pub const ON: char = '\u{2}';
pub const OFF: char = '\u{3}';

/// Which words of a marked text the search engine matched.
pub fn marked(text: &str) -> Vec<usize> {
    let (mut found, mut word, mut on) = (Vec::new(), 0, false);
    for c in text.chars() {
        match c {
            ON => on = true,
            OFF => on = false,
            GAP => word += 1,
            c if on && c.is_alphanumeric() && found.last() != Some(&word) => found.push(word),
            _ => {}
        }
    }
    found
}

/// Two words with a stroke between them that are not the place of a file.
const PAIRS: [&str; 22] = ["and/or", "either/or", "he/she", "she/he", "his/her", "her/his", "him/her", "s/he", "yes/no", "on/off", "am/pm", "n/a", "w/o", "c/o", "b/w", "a/c", "a/v", "i/e", "int/ext", "ext/int", "int./ext", "ext./int"];

/// Whether a text may hold the place of a file. `folders` are the names, in small letters, of every folder the index
/// knows. It errs on the side of yes: any stroke counts but those in numbers and in a few pairs such as "and/or".
pub fn has_path(text: &str, folders: &HashSet<String>) -> bool {
    let text: String = text.chars().filter(|c| !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')).map(|c| match c {
        '\u{ff0f}' | '\u{2044}' | '\u{2215}' | '\u{29f8}' => '/',
        '\u{ff3c}' | '\u{2216}' | '\u{29f5}' | '\u{fe68}' | '\u{a5}' | '\u{20a9}' => '\\',
        '\u{ff1a}' | '\u{a789}' => ':',
        c => c,
    }).collect::<String>().to_lowercase();
    if text.contains('\\') || text.contains("file:") { return true }
    let near = |c: char| !c.is_alphanumeric() && !matches!(c, '/' | '~' | '%' | '$');
    let odd = text.split_whitespace().map(|w| w.trim_matches(near)).any(|w| {
        let digits = w.split('/').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        // "D:rushes" is a place too.
        let drive = w.len() > 2 && w.as_bytes()[0].is_ascii_alphabetic() && w.as_bytes()[1] == b':';
        drive || w.contains('/') && w != "/" && w != "w/" && !digits && !PAIRS.contains(&w)
    });
    // A stroke with spaces around it is plain writing, unless a folder stands beside it.
    odd || text.contains('/') && text.split('/').any(|piece| {
        let piece = format!(" {} ", piece.split_whitespace().collect::<Vec<_>>().join(" "));
        folders.iter().any(|f| piece.contains(&format!(" {f} ")))
    })
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// What may be a date, word for word: "March 3", "in 1987", "the 1980s", "June 2004". Only a quote, and only
/// possible: "June" is also a name. A number such as 1800 counts after a word like "in", or beside a month.
/// Dates spelled in words ("nineteen eighty seven") are not seen.
pub fn possible_dates(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let bare = |i: usize| words.get(i).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).unwrap_or_default();
    let year = |i: usize| {
        let w = bare(i).trim_end_matches('s').trim_end_matches(['\'', '\u{2019}']);
        w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()) && matches!(&w[..2], "17" | "18" | "19" | "20")
    };
    let day = |i: usize| {
        let w = bare(i).to_lowercase();
        let n = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        n.parse::<u8>().is_ok_and(|n| (1..=31).contains(&n)) && matches!(&w[n.len()..], "" | "st" | "nd" | "rd" | "th")
    };
    let month = |i: usize| MONTHS.contains(&bare(i).to_lowercase().as_str()) && bare(i).starts_with(char::is_uppercase);
    // A mark after a word ends the date, except the comma in "March 3, 1987".
    let open = |i: usize| words.get(i).is_some_and(|w| w.ends_with(|c: char| c.is_alphanumeric()));
    let comma = |i: usize| words.get(i).is_some_and(|w| w.ends_with(','));
    let leads = |i: usize| ["in", "since", "by", "until", "till", "from", "before", "after", "around", "during", "between", "circa", "year", "early", "late"].contains(&bare(i).to_lowercase().as_str());
    let seasons = |i: usize| ["spring", "summer", "fall", "autumn", "winter", "year", "end", "beginning", "start"].contains(&bare(i).to_lowercase().as_str());
    let (mut out, mut i, mut prior) = (Vec::new(), 0, None);
    while i < words.len() {
        let mut to = i;
        if month(i) {
            if open(i) && (day(i + 1) || year(i + 1)) { to = i + 2 }
            if to == i + 2 && !year(i + 1) && (open(i + 1) || comma(i + 1)) && year(i + 2) { to += 1 }
            // "May" and "March" alone are often other words.
            if to == i && !matches!(bare(i), "May" | "March") { to = i + 1 }
        } else if day(i) && open(i) && (month(i + 1) || bare(i + 1) == "of" && month(i + 2)) {
            to = i + if month(i + 1) { 2 } else { 3 };
            if open(to - 1) && year(to) { to += 1 }
        } else if year(i) {
            let decade = bare(i).ends_with('s');
            let led = i > 0 && (leads(i - 1) || bare(i - 1) == "of" && i > 1 && seasons(i - 2));
            // "1987 or 1988": the second is as likely as the first.
            let paired = i > 1 && prior == Some(i - 2) && ["and", "or", "to"].contains(&bare(i - 1));
            if decade || led || paired {
                to = i + 1;
                prior = Some(i);
            }
        }
        if to > i {
            out.push(words[i..to].join(" ").trim_matches(|c: char| !c.is_alphanumeric()).to_string());
        }
        i = to.max(i + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_seen_however_they_are_written() {
        let folders = ["smith wedding".to_string()].into();
        for bad in ["rosa/day1", "Clients/Smith", "swap with x/day1.mp4", "D:rushes", "Smith  Wedding / card 2", r"C:\Users\Ann\a.mov", "see c:/clips/a.mov", r"\\nas\show", "/home/ann", "~/Movies", "(/Volumes/Card)", "file:a", "footage/day1/a.mp4", "D:／clips／a", "%HOME%/a",
            "https://a.example/b", "./a", "on C:\u{200b}\\x"] {
            assert!(has_path(bad, &folders), "{bad}");
        }
        for good in ["and/or", "24/7", "on 12/05/2026", "a.mp4", "He said: go", "either / or", "1/2 cup", "C0012.MP4", "INT./EXT. CAR - DAY", "w/ Rosa", "Note: 3:20", "the Smith wedding", "scr-1:ROSA"] {
            assert!(!has_path(good, &folders), "{good}");
        }
    }

    #[test]
    fn dates_are_quoted_and_not_guessed() {
        for (text, want) in [
            ("We lost the farm in 1987.", vec!["1987"]), ("On March 3, 1987, it rained", vec!["March 3, 1987"]), ("in the 1980s and June 2004", vec!["1980s", "June 2004"]),
            ("the 3rd of April", vec!["3rd of April"]), ("I may go. We march on. They may 3 times", vec![]), ("May 5th was cold. August was hot", vec!["May 5th", "August"]),
            ("route 1200 and 2500 people", vec![]), ("In December. 2004 was better", vec!["December"]), ("We sold 2000 apples for 1800 dollars", vec![]), ("between 1987 and 1990", vec!["1987", "1990"]), ("the summer of 1969", vec!["1969"]), ("a flock of 1800", vec![]),
        ] {
            assert_eq!(possible_dates(text), want, "{text}");
        }
    }

    #[test]
    fn words_are_indexed_and_asked_for_in_the_same_way() {
        assert_eq!(tokens("Don\u{2019}t pay 10,000, well-known"), ["dont", "pay", "10000", "well", "known"]);
        assert_eq!(real("\u{2018}Don\u{2019}t\u{2019} pay 10,000, well-known"), ["don't", "pay", "10000", "well", "known"]);
        assert_eq!(tokens("東京 is"), ["東", "京", "is"]);
        assert_eq!(marked("a\u{1f}\u{2}b\u{1f}c\u{3}\u{1f}d\u{1f}\u{2}e\u{3}"), [1, 2, 4]);
    }
}
