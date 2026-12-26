//! What a scene needs, as suggestions that point at the words they came from.
//! These are word lists and simple grammar rules. They do not understand the story.
use crate::{cues, lexicon as lex, model::*};
use media_core::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const CATEGORIES: &[&str] = &["cast", "extras", "sets", "props", "vehicles", "wardrobe", "animals", "effects", "sound"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub element: String,
    pub line: usize,
    pub column: usize,
    /// The exact words of the script.
    pub quote: String,
    /// Where they start in the element's text.
    #[serde(skip)]
    pub at: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub category: String,
    pub name: String,
    /// The fuller phrase, such as "cracked leather wallet".
    pub detail: String,
    /// "suggested", "confirmed", "changed" or "added". Only the first is this program's own opinion.
    pub status: String,
    pub confidence: String,
    pub reason: String,
    pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_check: bool,
}

/// A person's decision, kept for every later version of the script.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    #[serde(rename = "do")]
    pub action: String,
    /// The suggestion it is about, or its own ID when something was added.
    pub item: String,
    /// Empty when it holds for the whole script.
    pub scene: String,
    /// What the program had suggested.
    pub category: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
}

pub struct Token {
    pub start: usize,
    pub end: usize,
    pub low: String,
    capital: bool,
    upper: bool,
    /// The strongest mark between this word and the next.
    pub stop: char,
}

pub fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut c = text.char_indices().peekable();
    while let Some((start, ch)) = c.next() {
        if !ch.is_alphanumeric() {
            if let Some(t) = out.last_mut().filter(|_| !ch.is_whitespace()) {
                if t.stop == ' ' || ".!?".contains(ch) {
                    t.stop = ch;
                }
            }
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some(&(i, n)) = c.peek() {
            let joins = matches!(n, '\'' | '\u{2019}' | '-') && text[i + n.len_utf8()..].starts_with(char::is_alphanumeric);
            if !n.is_alphanumeric() && !joins {
                break;
            }
            end = i + n.len_utf8();
            c.next();
        }
        let word = &text[start..end];
        // McCALL and MacLEOD count as capitals.
        let body = word.strip_prefix("Mac").or(word.strip_prefix("Mc")).filter(|b| b.len() > 1).unwrap_or(word);
        let upper = !body.contains(char::is_lowercase) && body.contains(char::is_alphabetic);
        out.push(Token { start, end, low: word.to_lowercase().replace('\u{2019}', "'"), capital: ch.is_uppercase(), upper, stop: ' ' });
    }
    out
}

const TITLES: &str = " mr mrs ms miss dr doctor officer detective captain commander sergeant sgt lt lieutenant capt judge king queen prince princess lord lady sir professor prof father sister brother agent \
old young little big the general colonel major inspector sheriff deputy uncle aunt president nurse guard st jr sr chief ";
const CAMERA: &str = " pov close angle wide insert cut dissolve fade int ext on we back to montage end begin intercut super title resume match smash later continuous series shots shot vo os ";

struct Person {
    name: String,
    /// Speaks, or was introduced with an age. Otherwise only capitals say this is a person.
    sure: bool,
    full: Vec<String>,
}

/// Everyone who speaks or is introduced, and the ways the action can name them.
struct People {
    list: Vec<Person>,
    /// Lowercase words of a name, and whose it is.
    ways: HashMap<String, Vec<(Vec<String>, usize)>>,
}

impl People {
    fn person(word: &str) -> bool {
        lex::singular(word).iter().any(|w| lex::words().get(w.as_str()).is_some_and(|e| e.category == "extras"))
    }

    fn index(list: Vec<Person>) -> Self {
        let mut ways: HashMap<String, Vec<(Vec<String>, usize)>> = HashMap::new();
        let mut owners: HashMap<&str, HashSet<usize>> = HashMap::new();
        for (i, p) in list.iter().enumerate() {
            p.full.iter().for_each(|w| {
                owners.entry(w).or_default().insert(i);
            });
        }
        for (i, p) in list.iter().enumerate().filter(|(_, p)| !p.full.is_empty()) {
            ways.entry(p.full[0].clone()).or_default().push((p.full.clone(), i));
            for w in p.full.iter().filter(|_| p.full.len() > 1) {
                let own = owners[w.as_str()].len() == 1 && w.chars().count() > 2;
                if own && !lex::has(TITLES, w) && !lex::has(lex::STOP, w) && !Self::person(w) && !lex::words().contains_key(w.as_str()) {
                    ways.entry(w.clone()).or_default().push((vec![w.clone()], i));
                }
            }
        }
        ways.values_mut().for_each(|v| v.sort_by_key(|w| std::cmp::Reverse(w.0.len())));
        People { list, ways }
    }

    /// Who is named from this word on, and in how many words.
    fn at(&self, t: &[Token], i: usize) -> Option<(usize, usize)> {
        let owned = t[i].low.strip_suffix("'s").unwrap_or(&t[i].low);
        let ways = self.ways.get(owned).or_else(|| self.ways.get(&t[i].low))?;
        for (way, who) in ways {
            let fits = way.len() <= t.len() - i && way.iter().enumerate().all(|(k, w)| t[i + k].low.strip_suffix("'s").unwrap_or(&t[i + k].low) == w || t[i + k].low == *w);
            let capital = t[i].capital || i > 0 && t[i - 1].low == "the" && Self::person(&way[way.len() - 1]);
            if fits && capital {
                return Some((*who, way.len()));
            }
        }
        None
    }

    fn gather(script: &Script) -> Self {
        let names = script.characters.iter().map(|c| Person { full: tokens(&c.name).into_iter().map(|t| t.low).collect(), name: c.name.clone(), sure: true }).collect();
        let mut people = Self::index(names);
        let mut fresh: Vec<Person> = Vec::new();
        // A name that is a place does not come back as a person from the action it is now part of.
        let places = script.names.places.iter().map(|n| cues::key(n)).chain(script.unsure.iter().filter(|u| u.read_as == "place").map(|u| u.name.clone()));
        let places: HashSet<String> = places.map(|n| tokens(&n).into_iter().map(|t| t.low).collect::<Vec<_>>().join(" ")).collect();
        let mut known: HashSet<String> = HashSet::new();
        for e in script.scenes.iter().flat_map(|s| &s.elements).filter(|e| seen(e)) {
            let t = tokens(&e.text);
            let mut i = 0;
            while i < t.len() {
                let n = run(&t, i);
                let how = if n > 0 { introduces(&e.text, &t, i, n) } else { None };
                // The place may stand on its own line, with more capitals right below.
                let place = |k: usize| (k == n || e.text[t[i + k - 1].end..].starts_with('\n')) && places.contains(&t[i..i + k].iter().map(|x| x.low.as_str()).collect::<Vec<_>>().join(" "));
                if how.is_some() && !(1..=n).any(place) && (i..i + n).all(|k| people.at(&t, k).is_none()) {
                    let full: Vec<String> = t[i..i + n].iter().map(|x| x.low.clone()).collect();
                    if known.insert(full.join(" ")) {
                        fresh.push(Person { name: plain(&e.text[t[i].start..t[i + n - 1].end]), sure: how == Some(true), full });
                    }
                }
                i += n.max(1);
            }
        }
        if !fresh.is_empty() {
            people.list.append(&mut fresh);
            people = Self::index(people.list);
        }
        people
    }
}

/// How many words in capitals follow each other from here.
fn run(t: &[Token], i: usize) -> usize {
    if !t[i].upper || i > 0 && t[i - 1].upper && joined(&t[i - 1]) {
        return 0;
    }
    let mut n = 1;
    while i + n < t.len() && t[i + n].upper && joined(&t[i + n - 1]) {
        n += 1;
    }
    // "A WAITER": the article is not part of the name.
    if n == 1 && t[i].end - t[i].start < 2 { 0 } else { n }
}

fn joined(t: &Token) -> bool {
    t.stop == ' ' || t.stop == '.' && matches!(t.low.as_str(), "mr" | "mrs" | "ms" | "dr" | "st" | "lt" | "sgt" | "capt" | "prof")
}

/// Capitals that bring in a person: an age or a bracket follows, or the word itself is a job.
/// The answer is whether that is certain.
fn introduces(text: &str, t: &[Token], i: usize, n: usize) -> Option<bool> {
    if t[i..i + n].iter().any(|w| lex::has(CAMERA, &w.low) && n < 3) || lex::has(CAMERA, &t[i].low) {
        return None;
    }
    let last = &t[i + n - 1];
    let after = text[last.end..].trim_start();
    let age = after.strip_prefix(['(', ',']).map(|a| a.trim_start().to_lowercase()).is_some_and(|a| {
        a.starts_with(|c: char| c.is_ascii_digit())
            || ["early ", "mid", "late ", "teens", "twent", "thirt", "fort", "fift", "sixt", "sevent", "eight", "ninet"].iter().any(|w| a.starts_with(w))
    });
    let several = last.low.ends_with('s') && (n == 1 || People::person(&last.low)) || matches!(last.low.as_str(), "men" | "women" | "children" | "people" | "police" | "crowd" | "audience" | "jury");
    // "DELL, her nephew, works the bellows": a phrase between commas that says who this is.
    let next = t.get(i + n).filter(|_| last.stop == ',');
    let who = next.is_some_and(|x| {
        let near = (i + n..t.len().min(i + n + 8)).find(|k| t[*k].stop != ' ');
        let acts = near.filter(|k| t[*k].stop == ',').and_then(|k| t.get(k + 1)).is_some_and(|v| v.low.ends_with('s') && !v.low.ends_with("ss") && !lex::has(lex::STOP, &v.low));
        x.low == "who" || acts && (matches!(x.low.as_str(), "a" | "an" | "the" | "her" | "his" | "their" | "my" | "our") || x.low.ends_with("'s"))
    });
    if age || t[i..i + n].iter().any(|w| People::person(&w.low)) && !several {
        return Some(true);
    }
    // "A STRANGER WITH KEYS waits", "SHERIFF OAKES shines": capitals that act, and are no listed thing or noise.
    let thing = (i..i + n).any(|k| look_up(t, k).is_some_and(|l| l.0.category != "extras") || lex::verb(&t[k].low, lex::loud()).is_some());
    let article = i > 0 && t[i - 1].stop == ' ' && matches!(t[i - 1].low.as_str(), "a" | "an" | "the");
    let opens = i == 0 || t[i - 1].stop != ' ' || t[i - 1].low == "and";
    let acts = last.stop == ' ' && t.get(i + n).is_some_and(|x| x.low.ends_with('s') && !lex::has(lex::STOP, &x.low) || n > 1 && opens && x.low.chars().count() > 2);
    (!thing && !several && (article || opens) && (acts || who)).then_some(false)
}

/// What the camera can see. Speech only mentions things.
fn seen(e: &Element) -> bool {
    matches!(e.kind, Kind::Action | Kind::Shot)
}

struct Finder<'a> {
    scene: &'a Scene,
    /// The last place asked for: element line, span, byte and column. Most questions move forward,
    /// so a long line is not counted again from its start each time.
    last: (usize, usize, usize, usize),
    items: Vec<Item>,
    index: HashMap<(String, String), usize>,
}

impl Finder<'_> {
    fn place(&mut self, e: &Element, at: usize) -> (usize, usize) {
        let Some(n) = e.spans.partition_point(|s| s.at <= at).checked_sub(1) else { return (e.line, 1) };
        let span = &e.spans[n];
        let (line, last, from, column) = self.last;
        let (from, column) = if (line, last) == (e.line, n) && (span.at..=at).contains(&from) { (from, column) } else { (span.at, span.column) };
        let column = column + e.text[from..at].chars().count();
        self.last = (e.line, n, at, column);
        (span.line, column)
    }

    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, category: &str, key: &str, name: &str, detail: &str, confidence: &str, reason: &str, e: &Element, range: std::ops::Range<usize>) {
        let (line, column) = self.place(e, range.start);
        let evidence = Evidence { element: e.id.clone(), line, column, at: range.start, quote: e.text[range].to_string() };
        // "The cake" after "a birthday cake" is the same cake.
        let tail = format!(" {key}");
        let longer = || self.items.iter().position(|i| i.category == category && !matches!(category, "cast" | "sets") && !key.contains(' ') && i.name.ends_with(&tail));
        if let Some(i) = self.index.get(&(category.to_string(), key.to_string())).copied().or_else(longer) {
            let item = &mut self.items[i];
            if detail.len() > item.detail.len() {
                item.detail = detail.into();
            }
            if rank(confidence) > rank(&item.confidence) {
                (item.confidence, item.reason) = (confidence.into(), reason.into());
            }
            // The same words can only have been found moments ago.
            if !item.evidence.iter().rev().take(4).any(|v| *v == evidence) {
                item.evidence.push(evidence);
            }
            return;
        }
        self.index.insert((category.into(), key.into()), self.items.len());
        self.items.push(Item {
            id: short_id("i", &[&self.scene.id, category, key]),
            category: category.into(),
            name: name.into(),
            detail: detail.into(),
            status: "suggested".into(),
            confidence: confidence.into(),
            reason: reason.into(),
            evidence: vec![evidence],
            needs_check: false,
        });
    }
}

pub fn rank(confidence: &str) -> u8 {
    match confidence {
        "high" => 3,
        "medium" => 2,
        _ => 1,
    }
}

fn look_up(t: &[Token], i: usize) -> Option<(lex::Entry, String, usize)> {
    let longest = if lex::begins(&t[i].low) { 3 } else { 1 };
    for n in (1..=longest).rev() {
        if i + n > t.len() || t[i..i + n - 1].iter().any(|w| w.stop != ' ') {
            continue;
        }
        let front: String = t[i..i + n - 1].iter().map(|w| format!("{} ", w.low)).collect();
        for last in lex::singular(&t[i + n - 1].low) {
            let phrase = format!("{front}{last}");
            if let Some(e) = lex::words().get(phrase.as_str()) {
                return Some((*e, phrase, n));
            }
        }
    }
    None
}

/// The first word of the noun phrase that ends here, and the word that leads into it.
fn lead(t: &[Token], at: usize) -> (usize, Option<usize>) {
    let mut from = at;
    while from > 0 && at - from < 5 && t[from - 1].stop == ' ' {
        let w = &t[from - 1].low;
        if lex::has(lex::LEAD, w) || w.ends_with("'s") || w.ends_with("s'") {
            return (from, Some(from - 1));
        }
        if lex::has(lex::STOP, w) || w.ends_with("ly") {
            break;
        }
        from -= 1;
    }
    (from, None)
}

/// "like a knife", "no coat", "doesn't have a gun".
fn unreal(t: &[Token], from: usize, article: Option<usize>) -> bool {
    let first = article.unwrap_or(from);
    let before: Vec<&str> = (first.saturating_sub(4)..first).rev().take_while(|k| !".!?;:".contains(t[*k].stop)).map(|k| t[k].low.as_str()).collect();
    let near = |i: usize| before.get(i).copied().unwrap_or("");
    article.is_some_and(|a| t[a].low == "no")
        || matches!(near(0), "without" | "no" | "like" | "not")
        || matches!(near(0), "were" | "was" | "of") && before[1..].iter().any(|w| matches!(*w, "if" | "though" | "instead"))
        || matches!(near(0), "have" | "own" | "carry" | "wear" | "see" | "wearing" | "carrying" | "need") && (near(1).ends_with("n't") || matches!(near(1), "not" | "never"))
}

fn scene_items(scene: &Scene, people: &People, chapters: bool) -> Vec<Item> {
    let mut f = Finder { scene, last: Default::default(), items: vec![], index: HashMap::new() };
    if let (Some(place), Some(h)) = (&scene.place, scene.elements.first().filter(|e| e.kind == Kind::Heading)) {
        // Quoted from the raw heading, whose dashes and spacing may differ from the tidy place name.
        let first = place.split([' ', '-']).next().unwrap_or("");
        let from = slug(&h.text).map_or(0, |s| s.1);
        let from = h.text[from..].find(first).map_or(from, |i| i + from);
        let count = place.split_whitespace().count();
        let mut end = from;
        let mut left = count;
        for w in h.text[from..].split_whitespace() {
            if left == 0 {
                break;
            }
            let n = heading_words(w).split(' ').count();
            // "KITCHEN--DAY" is place and time in one.
            let own = if n > left { w.find(['-', '\u{2014}']).unwrap_or(w.len()) } else { w.len() };
            end = w.as_ptr() as usize - h.text.as_ptr() as usize + own;
            left = left.saturating_sub(n);
        }
        // "Tools and materials" in a video script is a chapter, not a place.
        if scene.setting.is_some() || !chapters {
            let sure = if scene.setting.is_some() { "high" } else { "medium" };
            f.add("sets", &place.to_lowercase(), place, place, sure, "Scene heading", h, from..end);
        }
        let t = tokens(place);
        for i in 0..t.len() {
            if let Some((entry, phrase, n)) = look_up(&t, i).filter(|l| l.0.category == "vehicles") {
                let stops = i + n < t.len() && t[i + n - 1].stop == ' ';
                if !stops && !entry.unsure && place.is_ascii() && h.text.is_char_boundary(from + t[i].start) && h.text.get(from + t[i].start..from + t[i + n - 1].end).is_some_and(|q| q.eq_ignore_ascii_case(&place[t[i].start..t[i + n - 1].end])) {
                    f.add("vehicles", &phrase, &phrase, &phrase, "medium", "Scene heading", h, from + t[i].start..from + t[i + n - 1].end);
                }
            }
        }
    }
    for e in &scene.elements {
        if e.kind == Kind::Character {
            let name = e.speaker.as_deref().unwrap_or(&e.text);
            let end = e.text.find('(').unwrap_or(e.text.len());
            let end = e.text[..end].trim_end().len().max(1).min(e.text.len());
            f.add("cast", &name.to_lowercase(), name, name, "high", "Speaks in this scene", e, 0..end);
        }
        if seen(e) {
            read_action(&mut f, e, people);
        }
    }
    f.items
}

fn read_action(f: &mut Finder, e: &Element, people: &People) {
    let text = &e.text;
    let t = tokens(text);
    let loud = lex::loud();
    // What each word turned out to be, so that later rules leave it alone.
    let mut used = vec![false; t.len()];
    let mut i = 0;
    while i < t.len() {
        let n = run(&t, i);
        let whole = (i..i + n.max(1)).find_map(|k| people.at(&t, k).map(|p| (k, p)));
        if let Some((k, (who, len))) = whole.filter(|w| n > 0 || w.0 == i) {
            let (from, to) = if n > 0 { (i, (i + n).max(k + len)) } else { (i, i + len) };
            let p = &people.list[who];
            let range = t[from].start..t[to - 1].end;
            let detail = plain(&text[range.clone()]);
            let (sure, why) = if p.sure { ("high", "Named in the action") } else { ("medium", "Capitals that act like a person") };
            f.add("cast", &p.name.to_lowercase(), &p.name, detail.trim_end_matches("'s"), sure, why, e, range);
            used[from..to].fill(true);
            i = to;
            continue;
        }
        i += n.max(1);
    }
    for i in 0..t.len() {
        if used[i] {
            continue;
        }
        let w = &t[i];
        if let Some((entry, phrase, n)) = look_up(&t, i) {
            let end = i + n - 1;
            let (from, article) = lead(&t, i);
            let last = &t[end];
            let follows = t.get(end + 1).filter(|_| last.stop == ' ' && !used[end + 1]);
            // "paper cup" needs a cup, and "gun shop" needs neither.
            let modifies = follows.is_some_and(|x| {
                entry.category == "extras" && look_up(&t, end + 1).is_some_and(|l| l.0.category != "extras" && !x.low.ends_with('s'))
                    || lex::has(lex::PLACE, &x.low) && !last.low.ends_with('s') || look_up(&t, end + 1).is_some_and(|l| (!l.0.unsure || article.is_some() && !x.low.ends_with('s')) && !last.low.ends_with('s'))
            });
            let after_pronoun = i > 0 && t[i - 1].stop == ' ' && matches!(t[i - 1].low.as_str(), "he" | "she" | "it" | "they" | "we" | "you" | "i" | "who" | "to" | "and" | "then");
            let noun = article.is_some()
                || i == 0 && (last.stop != ' ' || entry.category == "effects")
                || i > 0 && ".!?".contains(t[i - 1].stop) && (last.stop != ' ' || matches!(entry.category, "effects"))
                || i > 0 && (matches!(t[i - 1].low.as_str(), "of" | "with" | "in" | "through" | "into" | "heavy" | "thick") && t[i - 1].stop == ' ')
                || w.upper && !after_pronoun
                || from < i && !after_pronoun && from > 0 && matches!(t[from - 1].low.as_str(), "of" | "with" | "in" | "and" | "through" | "into");
            // "the host waves at", "reporters crowd the benches": a verb, whatever the list says.
            let acts = follows.is_some_and(|x| lex::has(lex::LEAD, &x.low))
                || last.low.ends_with('s') && !last.low.ends_with("ss") && article.is_some_and(|a| {
                    matches!(t[a].low.as_str(), "a" | "an" | "another" | "each" | "every" | "one") || a + 1 < i && (used[i - 1] || look_up(&t, i - 1).is_some_and(|l| l.2 == 1))
                });
            let listed = from < i && (from == 0 || t[from - 1].stop == ',') && last.stop == ',';
            let fits = !entry.unsure || (noun || listed) && !after_pronoun && !acts;
            // "waves at the camera" is the one filming.
            let fits = fits && !(phrase == "camera" && article.is_none_or(|a| t[a].low == "the"));
            if fits && !modifies && !unreal(&t, from, article) && !used[i..=end].iter().any(|u| *u) {
                let own = t[from..=i].iter().position(|x| x.low.ends_with("ing") || x.low.ends_with("s") && !x.low.ends_with("ss")).map_or(from, |k| if from + k < i { from + k + 1 } else { from });
                let from = if article.is_some() { from } else { own.max(i.saturating_sub(2)) };
                let from = (from..=i).find(|k| !used[*k]).unwrap_or(i);
                let detail = plain(&text[t[from].start..last.end]).to_lowercase();
                let name = plain(&text[w.start..last.end]).to_lowercase();
                let confidence = if entry.unsure || entry.category == "extras" { "medium" } else { "high" };
                f.add(entry.category, &phrase, &name, &detail, confidence, "In the word list", e, t[from].start..last.end);
                used[i..=end].fill(true);
                // "A siren howls" is one sound.
                if entry.category == "sound" {
                    if let Some(k) = (end + 1..(end + 3).min(t.len())).take_while(|k| t[*k - 1].stop == ' ').find(|k| lex::verb(&t[*k].low, loud).is_some()) {
                        used[k] = true;
                    }
                }
            } else {
                // Checked and rejected, so the handling rule must not bring it back.
                used[i..=end].fill(modifies || unreal(&t, from, article));
            }
        }
    }
    for i in 0..t.len() {
        let w = &t[i];
        if !used[i] {
            if let Some(base) = lex::verb(&w.low, loud) {
                // "a cracked bell" describes, "the bell cracks" sounds.
                let describes = w.low.ends_with("ed") && lead(&t, i).1.is_some();
                let person = i > 0 && t[i - 1].low == "a" && base == "ring" && !w.upper;
                if !describes && !person {
                    let from = if i > 0 && t[i - 1].stop == ' ' && !lex::has(lex::STOP, &t[i - 1].low) { i - 1 } else { i };
                    let detail = plain(&text[t[from].start..w.end]).to_lowercase();
                    f.add("sound", base, &w.low, &detail, if w.upper { "high" } else { "medium" }, "A word for a noise", e, t[from].start..w.end);
                    used[i] = true;
                }
                continue;
            }
        }
        // "grabs the doohickey", "wearing a frobnitz"
        let wears = lex::verb(&w.low, lex::WEAR).is_some();
        if !wears && (w.upper || lex::verb(&w.low, lex::HANDLE).is_none() || w.stop != ' ') {
            continue;
        }
        if i > 0 && lex::has(lex::LEAD, &t[i - 1].low) && t[i - 1].stop == ' ' {
            continue;
        }
        let mut a = i + 1;
        while a < t.len() && a < i + 4 && t[a - 1].stop == ' ' && !lex::has(lex::LEAD, &t[a].low) {
            a += 1;
        }
        let article = a < t.len() && a < i + 4 && t[a - 1].stop == ' ' && lex::has(lex::LEAD, &t[a].low) && t[a].stop == ' ' && t[a].low != "no";
        let clean = (i + 1..a).all(|k| matches!(t[k].low.as_str(), "up" | "out" | "down" | "off" | "on" | "him" | "her" | "them" | "over" | "back" | "open"));
        if !article || !clean || a + 1 >= t.len() {
            continue;
        }
        let first = if lex::has(lex::LEAD, &t[a + 1].low) { a + 2 } else { a + 1 };
        let mut end = first;
        while end < t.len() && end < first + 4 && !lex::has(lex::STOP, &t[end].low) && !t[end].low.ends_with("ly") {
            end += 1;
            if t[end - 1].stop != ' ' {
                break;
            }
        }
        // "a set of keys" is about the keys, which have their own rule.
        let measure = t.get(end).is_some_and(|x| x.low == "of");
        let closed = !measure && end > first && end <= t.len() && (t[end - 1].stop != ' ' || end == t.len() || lex::has(lex::STOP, &t[end].low) || t[end].low.ends_with("ly"));
        if !closed || end == first || used[first..end].iter().any(|u| *u) {
            continue;
        }
        let head = &t[end - 1].low;
        let abstracts = ["ness", "tion", "ment", "ity", "ing", "ance", "ence"].iter().any(|s| head.ends_with(s));
        let bare = lex::singular(head).iter().any(|h| lex::has(lex::NOT_PROPS, h) || People::person(h) || lex::words().contains_key(h.as_str()));
        if abstracts || bare || head.chars().count() < 3 || head.ends_with("'s") || head.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let detail = plain(&text[t[first].start..t[end - 1].end]).to_lowercase();
        let key = lex::singular(head).last().unwrap().clone();
        f.add(if wears { "wardrobe" } else { "props" }, &key, head, &detail, "low", &format!("Follows \"{}\"", w.low), e, t[first].start..t[end - 1].end);
        used[first..end].fill(true);
    }
    unlisted(f, e, &t, &mut used);
}

/// "a plinth", "two canapes": scripts bring in a new thing with "a" or a number. Without a word
/// list to back it up this is a guess, and says so.
fn unlisted(f: &mut Finder, e: &Element, t: &[Token], used: &mut [bool]) {
    const NUMBERS: &str = " a an another two three four five six seven eight nine ten several ";
    let ends = |w: &str| lex::has(lex::STOP, w) || w.ends_with("ly");
    let acts = |w: &str| [lex::ACT, lex::HANDLE, lex::loud()].iter().any(|l| lex::verb(w, l).is_some());
    for a in 0..t.len() {
        if !lex::has(NUMBERS, &t[a].low) || t[a].stop != ' ' || unreal(t, a + 1, Some(a)) {
            continue;
        }
        let one = matches!(t[a].low.as_str(), "a" | "an" | "another");
        let mut end = a + 1;
        while end < t.len() && end < a + 6 {
            let w = &t[end].low;
            let past = end > a + 1 && (one && w.ends_with('s') && !["ss", "us", "is"].iter().any(|x| w.ends_with(x)) || w.ends_with("ed") || w.ends_with("ing") || acts(w));
            if ends(w) || past || used[end] || t[end].upper {
                break;
            }
            end += 1;
            if t[end - 1].stop != ' ' {
                break;
            }
        }
        let Some(head) = (end > a + 1).then(|| &t[end - 1]) else { continue };
        let next = t.get(end).filter(|_| head.stop == ' ');
        let w = &head.low;
        let vague = ["ness", "tion", "sion", "ment", "ity", "ing", "ance", "ence", "ism", "ship", "ed", "ful", "ous", "ish", "ive", "less", "ic", "al"].iter().any(|x| w.ends_with(x));
        let known = lex::singular(w).iter().any(|h| lex::has(lex::NOT_PROPS, h) || People::person(h) || lex::words().contains_key(h.as_str()));
        if vague || known || w.chars().count() < 3 || w.ends_with("'s") || !w.starts_with(char::is_alphabetic) || next.is_some_and(|n| n.low == "of" || used[end]) {
            continue;
        }
        let range = t[a + 1].start..head.end;
        let key = lex::singular(w).last().unwrap().clone();
        f.add("props", &key, w, &plain(&e.text[range.clone()]).to_lowercase(), "low", "A new thing, introduced with \"a\" or a number", e, range);
        used[a + 1..end].fill(true);
    }
}

pub struct Breakdown {
    /// One list for each scene, in script order.
    pub scenes: Vec<Vec<Item>>,
    pub unplaced: Vec<Value>,
}

/// Suggestions, then every correction in the order it was made.
pub fn build(script: &Script, corrections: &[Correction]) -> Breakdown {
    let people = People::gather(script);
    let mut scenes: Vec<Vec<Item>> = script.scenes.iter().map(|s| if s.omitted { vec![] } else { scene_items(s, &people, script.format == "markdown") }).collect();
    scenes.iter_mut().for_each(tidy);
    let mut unplaced = Vec::new();
    let index: HashMap<&str, usize> = script.scenes.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    for c in corrections {
        if let Err(reason) = apply(script, &mut scenes, &index, c) {
            unplaced.push(serde_json::json!({"correction": c, "reason": reason}));
        }
    }
    Breakdown { scenes, unplaced }
}

/// Two suggestions that a person gave the same name are one thing.
fn tidy(items: &mut Vec<Item>) {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut merged: Vec<Item> = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        match seen.get(&(item.category.clone(), item.name.to_lowercase())) {
            Some(&i) => {
                let kept: &mut Item = &mut merged[i];
                item.evidence.into_iter().for_each(|e| if !kept.evidence.contains(&e) { kept.evidence.push(e) });
                if kept.status == "suggested" {
                    kept.status = item.status;
                }
            }
            None => {
                seen.insert((item.category.clone(), item.name.to_lowercase()), merged.len());
                merged.push(item);
            }
        }
    }
    merged.sort_by_key(|i| CATEGORIES.iter().position(|c| *c == i.category));
    *items = merged;
}

fn find_quote(script: &Script, scene: usize, quote: &str, element: Option<&str>) -> Option<Evidence> {
    let wanted = quote.trim();
    let elements = &script.scenes[scene].elements;
    let near = elements.iter().filter(|e| Some(e.id.as_str()) == element);
    near.chain(elements.iter().filter(|e| Some(e.id.as_str()) != element)).find_map(|e| {
        let at = e.text.find(wanted)?;
        let (line, column) = e.place(at);
        Some(Evidence { element: e.id.clone(), line, column, at, quote: wanted.into() })
    })
}

fn apply(script: &Script, scenes: &mut [Vec<Item>], index: &HashMap<&str, usize>, c: &Correction) -> std::result::Result<(), String> {
    if c.action == "add" {
        let quote = c.quote.as_deref().unwrap_or_default();
        let home = index.get(c.scene.as_str()).copied();
        let mut found = home.and_then(|i| find_quote(script, i, quote, c.element.as_deref()).map(|e| (i, e, false)));
        if found.is_none() {
            // The line itself is still there but reads differently now.
            found = home.and_then(|i| {
                let e = script.scenes[i].elements.iter().find(|e| Some(&e.id) == c.element.as_ref())?;
                Some((i, Evidence { element: e.id.clone(), line: e.line, column: e.place(0).1, at: 0, quote: e.text.clone() }, true))
            });
        }
        if found.is_none() {
            let mut places = (0..scenes.len()).filter_map(|i| find_quote(script, i, quote, None).map(|e| (i, e, true)));
            found = places.next().filter(|_| places.next().is_none());
        }
        let (i, evidence, needs_check) = found.ok_or("The words it pointed at are no longer in the script.")?;
        scenes[i].push(Item {
            id: c.item.clone(),
            category: c.category.clone(),
            name: c.name.clone(),
            detail: c.name.clone(),
            status: "added".into(),
            confidence: "high".into(),
            reason: "Added by you".into(),
            evidence: vec![evidence],
            needs_check,
        });
        tidy(&mut scenes[i]);
        return Ok(());
    }
    let everywhere = c.scene.is_empty();
    let range = if everywhere {
        0..scenes.len()
    } else {
        let i = *index.get(c.scene.as_str()).ok_or("Its scene is no longer in the script.")?;
        i..i + 1
    };
    let mut hits = 0;
    for items in &mut scenes[range] {
        let hit = |i: &Item| if everywhere { i.category == c.category && i.name.eq_ignore_ascii_case(&c.name) } else { i.id == c.item };
        let found = items.iter().filter(|i| hit(i)).count();
        if found == 0 {
            continue;
        }
        hits += found;
        match c.action.as_str() {
            "remove" => items.retain(|i| !hit(i)),
            "confirm" => items.iter_mut().filter(|i| hit(i)).for_each(|i| i.status = "confirmed".into()),
            _ => items.iter_mut().filter(|i| hit(i)).for_each(|i| {
                i.category = c.to_category.clone().unwrap_or(i.category.clone());
                if let Some(name) = &c.to_name {
                    (i.name, i.detail) = (name.clone(), name.clone());
                }
                i.status = "changed".into();
            }),
        }
        tidy(items);
    }
    if hits == 0 { Err("The script no longer leads to this suggestion.".into()) } else { Ok(()) }
}

/// Check what a person asked for against the script as it is now, and add it to the list.
pub fn correct(script: &Script, corrections: &mut Vec<Correction>, asked: &Value) -> Result<()> {
    let asked = match asked {
        Value::Null => return Ok(()),
        Value::Array(a) => a,
        _ => return Err("corrections must be a list".into()),
    };
    let text = |v: &Value, k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let category = |name: Option<String>| match name {
        Some(n) if !CATEGORIES.contains(&n.as_str()) => Err(format!("Unknown category {n}. Use one of: {}", CATEGORIES.join(", "))),
        n => Ok(n),
    };
    // The breakdown as corrected so far, so each correction is checked against the ones before it.
    let mut now = build(script, corrections);
    let index: HashMap<&str, usize> = script.scenes.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect();
    for a in asked {
        crate::known_keys(a, &["do", "item", "scene", "category", "name", "to_category", "to_name", "quote", "element", "everywhere"], "A correction")?;
        for (k, v) in a.as_object().into_iter().flatten() {
            if !(v.is_null() || if k == "everywhere" { v.is_boolean() } else { v.is_string() }) {
                return Err(format!("{k} must be {}", if k == "everywhere" { "true or false" } else { "text" }));
            }
        }
        let action = text(a, "do").ok_or("Each correction needs \"do\": add, remove, change or confirm")?;
        let mut c = Correction { action: action.clone(), ..Default::default() };
        if action == "add" {
            c.scene = text(a, "scene").ok_or("Choose the scene for the new item")?;
            c.category = category(text(a, "category"))?.ok_or("Choose a category for the new item")?;
            c.name = text(a, "name").ok_or("Name the new item")?;
            let quote = text(a, "quote").ok_or("Select the words in the script that call for this item")?;
            let scene = script.scenes.iter().position(|s| s.id == c.scene).ok_or("That scene is not in this script")?;
            let found = find_quote(script, scene, &quote, text(a, "element").as_deref()).ok_or(format!("\"{quote}\" is not in that scene"))?;
            c.item = short_id("a", &[&c.scene, &c.category, &c.name, &quote]);
            (c.quote, c.element) = (Some(quote), Some(found.element));
            if corrections.iter().any(|o| o.item == c.item) {
                continue;
            }
        } else if matches!(action.as_str(), "remove" | "change" | "confirm") {
            let (id, name) = (text(a, "item"), text(a, "name"));
            if let Some(id) = id {
                let (i, item) = now.scenes.iter().enumerate().find_map(|(i, s)| s.iter().find(|x| x.id == id).map(|x| (i, x))).ok_or("That item is not in this breakdown")?;
                (c.item, c.category, c.name) = (id, item.category.clone(), item.name.clone());
                c.scene = script.scenes[i].id.clone();
                if a["everywhere"] == true {
                    (c.item, c.scene) = Default::default();
                }
            } else {
                c.name = name.ok_or("Choose the item to correct")?;
                c.category = category(text(a, "category"))?.ok_or("Choose the item's category")?;
                if !now.scenes.iter().flatten().any(|x| x.category == c.category && x.name.eq_ignore_ascii_case(&c.name)) {
                    return Err(format!("There is no \"{}\" under {} in this breakdown", c.name, c.category));
                }
            }
            if action == "change" {
                (c.to_category, c.to_name) = (category(text(a, "to_category"))?, text(a, "to_name"));
                if c.to_category.is_none() && c.to_name.is_none() {
                    return Err("A change needs a new name or a new category".into());
                }
            }
        } else {
            return Err(format!("Unknown correction \"{action}\". Use add, remove, change or confirm"));
        }
        apply(script, &mut now.scenes, &index, &c)?;
        corrections.push(c);
    }
    Ok(())
}
