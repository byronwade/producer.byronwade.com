//! Finds a slate near the start or end of a clip and turns it into scene, take, roll,
//! camera and date. Anything inferred rather than read is marked as a guess, with the reason.
use crate::{
    media_file, number, ocr, only,
    ocr::{Reader, Rect},
    read::{edits, Found, Row},
    round,
    text::{boxed, scan, Look, Scan, MEANING},
    video,
    video::Info,
    Result,
};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const FIELDS: [&str; 5] = ["scene", "take", "roll", "camera", "date"];

/// Labels found on slates. The ones without a field still mark where a neighbor ends.
const LABELS: &[(&str, &str)] = &[
    ("SCENE", "scene"), ("SCN", "scene"), ("SC", "scene"),
    ("TAKE", "take"), ("TK", "take"),
    ("ROLL", "roll"), ("REEL", "roll"), ("MAG", "roll"), ("CARD", "roll"),
    ("CAMERA", "camera"), ("CAM", "camera"),
    ("DATE", "date"),
    ("DIRECTOR", ""), ("PRODUCTION", ""), ("PROD", ""), ("DP", ""), ("DOP", ""), ("CAMERAMAN", ""), ("FPS", ""),
    ("SLATE", ""), ("SHOT", ""), ("SOUND", ""), ("SYNC", ""), ("MOS", ""), ("FILTER", ""), ("LENS", ""), ("TITLE", ""),
];

#[derive(Clone, Debug)]
pub struct Field {
    pub name: &'static str,
    pub value: String,
    pub text: String,
    pub rect: Rect,
    pub confidence: f64,
    pub why: Vec<&'static str>,
}

fn clean(text: &str) -> String {
    text.trim_matches(|c: char| !c.is_alphanumeric()).to_uppercase()
}

struct Label {
    field: &'static str,
    rect: Rect,
    sure: f64,
    why: Option<&'static str>,
    /// A value printed against the label, as in SC12 or TAKE:3.
    joined: Option<String>,
}

fn label(word: &Found) -> Option<Label> {
    let make = |field, why, joined| Some(Label { field, rect: word.rect, sure: word.confidence, why, joined });
    let text = clean(&word.text);
    if let Some(l) = LABELS.iter().find(|l| l.0 == text.replace('.', "")) {
        return make(l.1, None, None);
    }
    for (name, field) in LABELS.iter().filter(|l| !l.1.is_empty()) {
        if let Some(rest) = text.strip_prefix(name) {
            let value = rest.trim_start_matches([':', '.', '#', '-', '=']);
            let marked = value.len() < rest.len();
            if !value.is_empty() && (marked || value.starts_with(|c: char| c.is_ascii_digit())) {
                return make(field, None, Some(value.into()));
            }
        }
    }
    // A label cut off by the edge of the frame, or with one letter misread.
    let count = text.chars().count();
    LABELS.iter().filter(|l| l.0.len() >= 4).find_map(|(name, field)| {
        if count >= 3 && count < name.len() && name.ends_with(&text) {
            make(field, Some("Part of the label is cut off"), None)
        } else if count == name.len() && edits(name, &text) == 1 {
            make(field, Some("The label was not read exactly"), None)
        } else {
            None
        }
    })
}

fn digits(text: &str) -> (String, bool) {
    let fixed: String = text.chars().map(|c| match c {
        'O' | 'Q' | 'D' => '0',
        'I' | 'L' | '|' | '!' => '1',
        'Z' => '2',
        'S' => '5',
        'G' => '6',
        'B' => '8',
        c => c,
    }).collect();
    let changed = fixed != text;
    (fixed, changed)
}

const BESIDE: &str = "There are marks beside this value that could not be read with it";
const SWAP: &str = "A letter was read as a number";

/// Up to `lead` letters, then 1 to `most` digits, then up to `tail` letters.
fn shape(text: &str, lead: usize, most: usize, tail: usize) -> bool {
    let c: Vec<char> = text.chars().collect();
    let a = c.iter().take_while(|c| c.is_ascii_uppercase()).count();
    let n = c[a..].iter().take_while(|c| c.is_ascii_digit()).count();
    let z = c.len() - a - n;
    a <= lead && (1..=most).contains(&n) && z <= tail && c[a + n..].iter().all(|c| c.is_ascii_uppercase())
}

/// The value written in a standard way, and why it may be wrong.
pub fn value(field: &str, raw: &str) -> Option<(String, Option<&'static str>)> {
    let text = clean(raw).replace(' ', "");
    match field {
        "scene" => {
            let (text, beside) = unmarked(raw);
            // Only the first character: later letters are normal in a scene name.
            let first = text.chars().next()?;
            if shape(&text, 2, 4, 3) && !"IOL".contains(first) {
                return Some((text, beside));
            }
            let (one, changed) = digits(&first.to_string());
            let swapped = one + &text[first.len_utf8()..];
            (changed && shape(&swapped, 0, 4, 3)).then_some((swapped, Some(SWAP)))
        }
        "take" => {
            let bare = text.strip_suffix("PU").unwrap_or(&text);
            let (n, changed) = digits(bare);
            let n: u32 = (n.len() <= 3).then(|| n.parse().ok())??;
            let pickup = if bare.len() < text.len() { "PU" } else { "" };
            (n > 0).then(|| (format!("{n}{pickup}"), changed.then_some(SWAP)))
        }
        "roll" => {
            let text = text.replace(['-', '_'], "");
            // AO07 is camera A, roll 007 with a zero read as a letter, not a roll called AO.
            if shape(&text, 2, 4, 0) && !text.chars().nth(1).is_some_and(|c| "OQIL".contains(c)) {
                return Some((text, None));
            }
            let first = text.chars().next().filter(|c| c.is_alphanumeric())?;
            let (rest, _) = digits(&text[first.len_utf8()..]);
            let swapped = format!("{first}{rest}");
            (rest.len() >= 2 && shape(&swapped, 1, 4, 0)).then_some((swapped, Some(SWAP)))
        }
        "camera" => {
            let text = text.trim_end_matches("CAM").trim_end_matches('-');
            let ok = text.len() == 1 && text.chars().all(|c| c.is_ascii_alphanumeric());
            ok.then(|| (text.to_string(), None))
        }
        _ => date(raw, this_year()),
    }
}

/// Slates print these beside the scene number: indoors or outdoors, and the time of day.
const MARKS: [&str; 9] = ["INT", "EXT", "DAY", "NIGHT", "DAWN", "DUSK", "MORNING", "EVENING", "AFTERNOON"];

/// A scene name without the marks printed beside it, and why the rest may be wrong.
fn unmarked(raw: &str) -> (String, Option<&'static str>) {
    let upper = raw.to_uppercase();
    let parts: Vec<&str> = upper.split(|c: char| c.is_whitespace() || "./,".contains(c)).map(|p| p.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|p| !p.is_empty() && !MARKS.contains(p)).collect();
    // A separate word after the number, such as a shot size, may not be part of the name.
    let mut why = parts.iter().skip(1).any(|p| p.len() > 1 && p.chars().all(|c| c.is_ascii_alphabetic()))
        .then_some("A separate word stands beside the scene number");
    let mut text = parts.concat().replace(['-', '_'], "");
    let digit = |t: &str| t.contains(|c: char| c.is_ascii_digit());
    if let Some(m) = MARKS.iter().find(|m| text.strip_suffix(**m).is_some_and(digit) || text.strip_prefix(**m).is_some_and(digit)) {
        text = text.replace(m, "");
        why = Some("A word such as DAY or EXT touches the scene number");
    }
    (text, why)
}

/// The newest year a clip can plausibly be from.
fn this_year() -> u32 {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    1970 + (days as f64 / 365.2425) as u32
}

fn date(raw: &str, now: u32) -> Option<(String, Option<&'static str>)> {
    const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];
    let upper = raw.to_uppercase();
    let parts: Vec<&str> = upper.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).collect();
    let month = |p: &str| MONTHS.iter().position(|m| p.len() >= 3 && p.starts_with(m)).map(|m| m as u32 + 1);
    let (mut words, mut numbers, mut swapped) = (None, Vec::new(), false);
    for p in &parts {
        if let Some(m) = month(p) {
            words = Some(m);
            continue;
        }
        let (n, changed) = digits(p.trim_end_matches("ST").trim_end_matches("ND").trim_end_matches("RD").trim_end_matches("TH"));
        numbers.push((n.parse::<u32>().ok()?, n.len()));
        swapped |= changed;
    }
    let year = |(n, len): (u32, usize)| match len {
        4 if (1950..2100).contains(&n) => Some(n),
        2 => Some(2000 + n),
        _ => None,
    };
    let mut why = swapped.then_some(SWAP);
    // Someone who writes 09 for a month writes 02 for a day, so 2026-09-2 has lost a digit.
    let padded = parts.iter().any(|p| p.len() == 2 && p.starts_with('0'));
    if padded && parts.iter().any(|p| p.len() == 1) {
        why = Some("A digit of the date may be missing");
    }
    let (y, m, d) = match (words, &numbers[..]) {
        (Some(m), [d, y]) => (year(*y)?, m, d.0),
        (None, [y, m, d]) if y.1 == 4 => (year(*y)?, m.0, d.0),
        (None, [a, b, y]) => {
            let y = year(*y)?;
            match (a.0, b.0) {
                (day, m) if day > 12 => {
                    // Both 26-03-14 and 14-03-26 are written for March 14, 2026.
                    let (first, last) = (2000 + day, numbers[2].0);
                    let year_first = numbers[2].1 == 2 && (1..=31).contains(&last) && first <= now + 1;
                    let slashes = raw.contains('/');
                    if year_first && (!slashes || first + 3 > now) {
                        why = Some("The day and year could be the other way round");
                    }
                    if year_first && !slashes && (first > y || y > now + 1) { (first, m, last) } else { (y, m, day) }
                }
                (a, b) if b > 12 => (y, a, b),
                (a, b) => {
                    if a != b {
                        why = Some("The day and month could be the other way round");
                    }
                    (y, a, b)
                }
            }
        }
        _ => return None,
    };
    let long = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31].get(m.wrapping_sub(1) as usize).is_some_and(|n| d <= *n);
    (d > 0 && long).then(|| (format!("{y:04}-{m:02}-{d:02}"), why))
}

/// Pair each label with the value printed to its right or below it.
pub fn parse(rows: &[Row], aspect: f64) -> Vec<Field> {
    let words: Vec<&Found> = rows.iter().flat_map(|r| &r.words).collect();
    let labels: Vec<Option<Label>> = words.iter().map(|w| label(w)).collect();
    let mut fields: Vec<Field> = Vec::new();
    let mut add = |f: Field| match fields.iter_mut().find(|o| o.name == f.name) {
        Some(old) if (old.why.len(), -old.confidence) <= (f.why.len(), -f.confidence) => {}
        Some(old) => *old = f,
        None => fields.push(f),
    };
    for l in labels.iter().flatten().filter(|l| !l.field.is_empty()) {
        let mut offer = |text: String, rect: Rect, sure: f64| {
            let found = value(l.field, &text);
            if let Some((value, why)) = &found {
                add(Field {
                    name: l.field, value: value.clone(), text, rect, confidence: sure.min(l.sure),
                    why: l.why.into_iter().chain(*why).collect(),
                });
            }
            found.is_some()
        };
        if let Some(text) = &l.joined {
            offer(text.clone(), l.rect, l.sure);
            continue;
        }
        let [x, y, w, h] = l.rect;
        // Where the next label on this line begins, which ends this one's space.
        let edge = labels.iter().flatten()
            .filter(|o| o.rect[0] > x + w * 0.5 && (o.rect[1] - y).abs() < h.max(o.rect[3]))
            .map(|o| o.rect[0]).fold(1f64, f64::min);
        let line = |test: &dyn Fn(Rect) -> bool| -> Vec<&Found> {
            let mut list: Vec<&Found> = words.iter().zip(&labels)
                .filter(|(o, tag)| tag.is_none() && test(o.rect)).map(|(o, _)| *o).collect();
            list.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
            list
        };
        let middle = y + h / 2.;
        let right = line(&|r| r[0] >= x + w * 0.9 && r[0] < edge && r[1] < middle && r[1] + r[3] > middle
            && (r[0] - x - w) * aspect < h.max(r[3]) * 8.);
        // A value with a label of its own to its left, on the same line, belongs to that label.
        let owned = |r: Rect| labels.iter().flatten().any(|o| {
            let m = o.rect[1] + o.rect[3] / 2.;
            o.rect[1] > y + h && o.rect[0] < r[0] && m > r[1] && m < r[1] + r[3]
        });
        let below = line(&|r| !owned(r) && r[0] + r[2] / 2. > x - h / aspect && r[0] < edge && r[1] > middle && r[1] - y - h < h * 6.);
        // Only the nearest line below: the next box down belongs to someone else.
        let top = below.iter().map(|o| o.rect[1] + o.rect[3] / 2.).fold(f64::MAX, f64::min);
        let below: Vec<&Found> = below.into_iter().filter(|o| o.rect[1] < top && o.rect[1] + o.rect[3] > top).collect();
        for list in [right, below] {
            let Some(first) = list.first() else { continue };
            let whole = || {
                let rect = list.iter().map(|o| o.rect).reduce(crate::read::join).unwrap_or(first.rect);
                let sure = list.iter().map(|o| o.confidence).fold(1., f64::min);
                (list.iter().map(|o| o.text.as_str()).collect::<Vec<_>>().join(" "), rect, sure)
            };
            let (text, rect, sure) = whole();
            // A number with ordinary words after it is a sentence, such as "Take 2 eggs".
            let prose = list.iter().skip(1).any(|o| {
                let word = clean(&o.text);
                word.chars().filter(|c| c.is_alphabetic()).count() > 1 && !MARKS.contains(&word.as_str())
            });
            if offer(text, rect, sure) || (l.field != "date" && !prose && offer(first.text.clone(), first.rect, first.confidence)) {
                break;
            }
        }
    }
    // Camera files such as A007_C012 name the camera and roll by themselves.
    if !fields.is_empty() {
        for w in &words {
            let text = clean(&w.text);
            let Some((roll, clip)) = text.split_once('C').map(|(a, b)| (a.trim_end_matches('_'), b)) else { continue };
            if roll.len() == 4 && shape(roll, 1, 3, 0) && clip.len() >= 3 && clip.chars().take(3).all(|c| c.is_ascii_digit()) {
                for (name, value) in [("roll", roll), ("camera", &roll[..1])] {
                    if fields.iter().all(|f| f.name != name) {
                        fields.push(Field {
                            name, value: value.into(), text: w.text.clone(), rect: w.rect, confidence: w.confidence,
                            why: vec!["Taken from a camera file name, not a label"],
                        });
                    }
                }
            }
        }
    }
    fields
}

/// Where to look for a value that was missed or read badly: right of its label, or below it.
fn unread(rows: &[Row], aspect: f64, sure: &[(Field, i64, f64, f64)]) -> Vec<(&'static str, Rect)> {
    let labels: Vec<Label> = rows.iter().flat_map(|r| &r.words).filter_map(label).collect();
    labels.iter().filter(|l| !l.field.is_empty() && l.joined.is_none() && l.why.is_none())
        .filter(|l| sure.iter().all(|f| f.0.name != l.field || f.0.confidence < 0.7 || f.0.why.contains(&BESIDE)))
        .flat_map(|l| {
            let [x, y, w, h] = l.rect;
            let level = |o: &&Label| o.rect[0] > x + w * 0.5 && (o.rect[1] - y).abs() < h.max(o.rect[3]);
            let edge = labels.iter().filter(level).map(|o| o.rect[0]).fold(1f64, f64::min);
            // Stay clear of the next row of labels.
            let low = labels.iter().filter(|o| o.rect[1] > y + h * 2.).map(|o| o.rect[1] - h * 0.3).fold(1f64, f64::min);
            let (left, top) = ((x - h * 0.3 / aspect).max(0.), y + h * 1.1);
            let below = [left, top, (edge - left).min(h * 16. / aspect), (low - top).clamp(0.01, h * 7.)];
            // The value may also stand to the right of the label.
            let (side, up) = (x + w + h * 0.3 / aspect, (y - h).max(0.));
            let right = [side, up, (edge - side).clamp(0., h * 12. / aspect), h * 3.];
            [(l.field, right), (l.field, below)]
        }).collect()
}

/// A mark on the slate: its box in pixels inside a region, and whether it runs into the sides
/// or the top and bottom of that region, as the lines of a slate do.
struct Mark {
    rect: [usize; 4],
    sides: bool,
    ends: bool,
    /// Share of the box that is ink. The lines of a slate are nearly empty boxes.
    full: f64,
}

/// One grayscale frame.
struct Page<'a> {
    gray: &'a [u8],
    width: usize,
    height: usize,
}

impl Page<'_> {
    fn pixels(&self, region: Rect) -> [usize; 4] {
        let (x, y) = (((region[0] * self.width as f64) as usize).min(self.width), ((region[1] * self.height as f64) as usize).min(self.height));
        let (w, h) = ((region[2] * self.width as f64) as usize, (region[3] * self.height as f64) as usize);
        [x, y, w.min(self.width - x), h.min(self.height - y)]
    }

    /// Everything inside a region that stands out from the paper around it.
    fn marks(&self, [x0, y0, w, h]: [usize; 4]) -> (u8, Vec<Mark>) {
        let at = |i: usize| self.gray[(y0 + i / w) * self.width + x0 + i % w];
        let mut all: Vec<u8> = (0..w * h).map(at).collect();
        all.sort_unstable();
        let Some(&paper) = all.get(all.len() / 2) else { return (0, Vec::new()) };
        let mut ink: Vec<bool> = (0..w * h).map(|i| at(i).abs_diff(paper) > 70).collect();
        let mut marks = Vec::new();
        for start in 0..w * h {
            if !std::mem::take(&mut ink[start]) {
                continue;
            }
            let (mut stack, mut b, mut count) = (vec![start], [w, h, 0, 0], 0);
            while let Some(p) = stack.pop() {
                let (x, y) = (p % w, p / w);
                count += 1;
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                for n in [(x > 0).then(|| p - 1), (x + 1 < w).then(|| p + 1), (y > 0).then(|| p - w), (y + 1 < h).then(|| p + w)].into_iter().flatten() {
                    if std::mem::take(&mut ink[n]) {
                        stack.push(n);
                    }
                }
            }
            let full = count as f64 / ((b[2] - b[0] + 1) * (b[3] - b[1] + 1)) as f64;
            marks.push(Mark { rect: b, sides: b[0] == 0 || b[2] == w - 1, ends: b[1] == 0 || b[3] == h - 1, full });
        }
        (paper, marks)
    }

    /// Whether a character stands right beside a value without belonging to any word read.
    fn unread_beside(&self, value: Rect, rows: &[Row]) -> bool {
        let h = value[3];
        let wide = h * self.height as f64 / self.width as f64;
        [value[0] + value[2] + wide * 0.04, value[0] - wide * 0.94].into_iter().any(|x| {
            let left = x.max(0.);
            let region = self.pixels([left, (value[1] - h * 0.3).max(0.), x + wide * 0.9 - left, h * 1.6]);
            if region[2] < 4 || region[3] < 8 {
                return false;
            }
            self.marks(region).1.iter().any(|m| {
                let tall = (m.rect[3] - m.rect[1]) as f64 > h * self.height as f64 * 0.4;
                let middle = [(region[0] + (m.rect[0] + m.rect[2]) / 2) as f64 / self.width as f64, (region[1] + (m.rect[1] + m.rect[3]) / 2) as f64 / self.height as f64];
                let known = rows.iter().flat_map(|r| &r.words)
                    .any(|w| (0..2).all(|k| middle[k] >= w.rect[k] && middle[k] <= w.rect[k] + w.rect[k + 2]));
                tall && !m.ends && !known
            })
        })
    }
}

/// Windows often skips a letter that stands alone. Cut the ink out of its box and read only that.
fn focus(reader: &Reader, page: &Page, region: Rect) -> Result<Option<(String, f64, Rect, bool)>> {
    let (width, height) = (page.width, page.height);
    let [x0, y0, w, h] = page.pixels(region);
    if w < 12 || h < 12 {
        return Ok(None);
    }
    let at = |x: usize, y: usize| page.gray[(y0 + y) * width + x0 + x];
    let (paper, marks) = page.marks([x0, y0, w, h]);
    // A character cut by the edge of the region means the reading may be short.
    let cut = marks.iter().any(|m| (m.sides || m.ends) && m.full > 0.18 && m.rect[2] - m.rect[0] > h / 8 && m.rect[3] - m.rect[1] > h / 6);
    let mut kept: Vec<[usize; 4]> = marks.iter().filter(|m| !m.sides && !m.ends && m.rect[3] - m.rect[1] > h / 6).map(|m| m.rect).collect();
    kept.sort();
    let join = |a: [usize; 4], b: [usize; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
    let Some(all) = kept.iter().copied().reduce(join) else { return Ok(None) };
    let show = |[l, t, r, b]: [usize; 4]| {
        let cut: Vec<u8> = (t..=b).flat_map(|y| (l..=r).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect();
        repeat(reader, &cut, r - l + 1, b - t + 1, paper)
    };
    let mut found = show(all)?;
    if found.is_none() && (2..=5).contains(&kept.len()) {
        // Some pairs, such as 7C, are never read together but are read one by one.
        let one: Vec<Option<(String, f64)>> = kept.iter().map(|k| show(*k)).collect::<Result<_>>()?;
        found = one.into_iter().collect::<Option<Vec<_>>>()
            .map(|v| v.into_iter().fold((String::new(), 1f64), |all, c| (all.0 + &c.0, all.1.min(c.1))));
    }
    let [l, t, r, b] = all;
    let rect = [
        (x0 + l) as f64 / width as f64, (y0 + t) as f64 / height as f64,
        (r - l + 1) as f64 / width as f64, (b - t + 1) as f64 / height as f64,
    ];
    Ok(found.map(|(text, sure)| (text, sure, rect, cut)))
}

/// Read a small picture by showing it several times in a row, at several sizes.
fn repeat(reader: &Reader, cut: &[u8], iw: usize, ih: usize, paper: u8) -> Result<Option<(String, f64)>> {
    let mut votes: Vec<(String, usize)> = Vec::new();
    let sizes = [24usize, 36, 52, 72, 100];
    for size in sizes {
        let (gw, gh) = ((iw * size / ih).max(4), size);
        let glyph = crate::read::resize(cut, iw, ih, gw, gh);
        // Gaps much wider than a letter keep the copies from being read as one word.
        let step = gw + size * 9 / 5;
        let (cw, ch) = (step * COPIES + size, size * 3);
        let mut canvas = vec![paper; cw * ch];
        for copy in 0..COPIES {
            for (y, line) in glyph.chunks_exact(gw).enumerate() {
                let from = (size + y) * cw + size + copy * step;
                canvas[from..from + gw].copy_from_slice(line);
            }
        }
        let text: String = reader.read(&canvas, cw, ch)?.into_iter().flatten().map(|w| w.text).collect();
        if let Some(text) = once(&text) {
            match votes.iter_mut().find(|v| v.0 == text) {
                Some(v) => v.1 += 1,
                None => votes.push((text, 1)),
            }
        }
    }
    let best = votes.into_iter().max_by_key(|v| v.1);
    Ok(best.map(|(text, n)| (text, (n as f64 / sizes.len() as f64).min(0.99))))
}

const COPIES: usize = 5;

/// What one copy says, when the copies agree.
fn once(text: &str) -> Option<String> {
    // The reader is fond of the German letter when it sees a row of Bs.
    let c: Vec<char> = text.replace('ß', "B").to_uppercase().chars().filter(|c| c.is_alphanumeric()).collect();
    // One or two copies may be dropped, but never added.
    let fits = |size: &usize| c.len().is_multiple_of(*size) && (3..=COPIES).contains(&(c.len() / size)) && c.chunks(*size).all(|p| *p == c[..*size]);
    (1..=6).find(fits).map(|size| c[..size].iter().collect())
}

/// Read the boxes that gave nothing again, on the frames where their labels are clear.
fn second_look(reader: &Reader, info: &Info, looks: &[Look], upside_down: bool, slate: &mut Slate) -> Result<()> {
    let aspect = info.width as f64 / info.height as f64;
    let scale = 1920. / info.width.max(info.height) as f64;
    let (w, h) = ((info.width as f64 * scale) as usize, (info.height as f64 * scale) as usize);
    let show = |look: &Look, each: &mut dyn FnMut(&Page) -> Result<()>| {
        let filter = format!("scale={w}:{h}:flags=bicubic{}", if upside_down { ",hflip,vflip" } else { "" });
        let ask = video::Ask { from: look.time, length: Some(2. / info.fps), filter, format: "gray", bytes: w * h };
        video::frames(info, ask, |_, gray| each(&Page { gray, width: w, height: h }).map(|_| false))
    };
    // Did every value get read to its end?
    let used: Vec<i64> = slate.fields.iter().map(|f| f.1).collect();
    for look in looks.iter().filter(|l| used.contains(&l.frame)) {
        show(look, &mut |page| {
            for f in slate.fields.iter_mut().filter(|f| f.1 == look.frame) {
                if page.unread_beside(f.0.rect, &look.rows) {
                    f.0.why.push(BESIDE);
                }
            }
            Ok(())
        })?;
    }
    let mut frames: Vec<(&Look, Vec<(&'static str, Rect)>)> = looks.iter()
        .map(|l| (l, unread(&l.rows, aspect, &slate.fields))).filter(|f| !f.1.is_empty()).collect();
    frames.sort_by_key(|f| std::cmp::Reverse(f.1.len()));
    frames.truncate(3);
    let mut found: Vec<(Field, i64, f64)> = Vec::new();
    for (look, boxes) in frames {
        show(look, &mut |page| {
            for (name, region) in &boxes {
                if let Some((text, sure, rect, cut)) = focus(reader, page, *region)? {
                    if let Some((value, why)) = value(name, &text) {
                        let why = why.into_iter().chain(cut.then_some(BESIDE)).collect();
                        found.push((Field { name, value, text, rect, confidence: sure, why }, look.frame, look.time));
                    }
                }
            }
            Ok(())
        })?;
    }
    for name in FIELDS {
        let mine: Vec<_> = found.iter().filter(|f| f.0.name == name).collect();
        let Some(best) = mine.iter().max_by(|a, b| a.0.confidence.total_cmp(&b.0.confidence)) else { continue };
        let share = mine.iter().filter(|f| f.0.value == best.0.value).count() as f64 / mine.len() as f64;
        let mut field = best.0.clone();
        if field.confidence < 0.6 || share < 1. {
            field.why.push("The readings of this frame did not agree");
        }
        match slate.fields.iter_mut().find(|f| f.0.name == name) {
            // Both looks agree, so the doubt about the first one is settled.
            Some(old) if old.0.value == field.value && field.why.is_empty() => *old = (field, best.1, best.2, old.3),
            // The longer reading takes in the marks the first one missed. Still a guess.
            Some(old) if old.0.why.contains(&BESIDE) && field.value.len() > old.0.value.len() && field.value.contains(&old.0.value) => {
                field.why.push(BESIDE);
                *old = (field, best.1, best.2, old.3);
            }
            Some(_) => {}
            None => slate.fields.push((field, best.1, best.2, share)),
        }
    }
    Ok(())
}

struct Slate {
    fields: Vec<(Field, i64, f64, f64)>,
    time: f64,
}

/// Combine frames: each value is weighed by how often and how surely it was read.
fn vote(looks: &[Look], aspect: f64) -> Option<Slate> {
    let read: Vec<(&Look, Vec<Field>)> = looks.iter().map(|l| (l, parse(&l.rows, aspect))).filter(|r| !r.1.is_empty()).collect();
    let score = |f: &[Field]| f.iter().map(|f| f.confidence).sum::<f64>();
    let best = read.iter().max_by(|a, b| score(&a.1).total_cmp(&score(&b.1)))?;
    let mut fields = Vec::new();
    for name in FIELDS {
        let mut values: Vec<(&str, f64, &Look, &Field)> = Vec::new();
        for (look, field) in read.iter().flat_map(|(l, list)| list.iter().map(move |f| (*l, f))).filter(|x| x.1.name == name) {
            let weight = field.confidence / (1 + field.why.len()) as f64;
            match values.iter_mut().find(|v| v.0 == field.value) {
                Some(v) => {
                    v.1 += weight;
                    if (v.3.why.len(), -v.3.confidence) > (field.why.len(), -field.confidence) {
                        (v.2, v.3) = (look, field);
                    }
                }
                None => values.push((&field.value, weight, look, field)),
            }
        }
        let total: f64 = values.iter().map(|v| v.1).sum();
        if let Some((_, weight, look, field)) = values.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
            let mut field = field.clone();
            let share = weight / total.max(1e-9);
            if share < 0.75 {
                field.why.push("Other frames read it differently");
            }
            if field.confidence < 0.7 {
                field.why.push("The readings of this frame did not agree");
            }
            fields.push((field, look.frame, look.time, share));
        }
    }
    Some(Slate { fields, time: best.0.time })
}

fn named(slate: &Slate, name: &str) -> bool {
    slate.fields.iter().any(|f| f.0.name == name)
}

/// Why this may not be a slate at all. One field alone may be a caption that says "Scene 5",
/// and "Take 2" above "Roll 10" is as likely to be a recipe.
fn doubt(slate: &Slate) -> Option<&'static str> {
    let lettered = slate.fields.iter().any(|f| f.0.name == "roll" && f.0.value.starts_with(|c: char| c.is_alphabetic()));
    if slate.fields.len() < 2 || !named(slate, "scene") && !named(slate, "take") {
        Some("Too few slate details were found, so this may be a caption and not a slate")
    } else if !lettered && !["scene", "camera", "date"].iter().any(|n| named(slate, n)) {
        Some("Only a take and a roll number were found. Other cards, such as recipes, use the same words, so this may not be a slate")
    } else {
        None
    }
}

fn whole(slate: &Slate) -> bool {
    doubt(slate).is_none()
}

struct Settings {
    head: f64,
    tail: f64,
    every: f64,
}

fn clip(reader: &Reader, info: &Info, set: &Settings) -> Result<Value> {
    let aspect = info.width as f64 / info.height as f64;
    let mut found: Option<(Slate, &str, bool)> = None;
    let mut frames = 0;
    let mut warnings: Vec<String> = Vec::new();
    let tail = (info.duration - set.tail).max(set.head);
    let parts = [("head", 0., set.head), ("tail", tail, set.tail)];
    for (place, from, length) in parts {
        if length <= 0. || place == "tail" && from >= info.duration || found.as_ref().is_some_and(|f| whole(&f.0)) {
            continue;
        }
        // End slates are held upside down, so try that too when the end shows nothing.
        for upside_down in [false, true] {
            if upside_down && place == "head" || found.as_ref().is_some_and(|f| whole(&f.0)) {
                continue;
            }
            let ask = Scan { from, length: Some(length), every: set.every, region: [0., 0., 1., 1.], upside_down };
            let (looks, _, end) = scan(reader, info, ask)?;
            frames += looks.len();
            if warnings.is_empty() && !info.still {
                if looks.is_empty() && from < info.duration {
                    warnings.push(format!("The {} of this clip cannot be read. The file may be incomplete", if place == "head" { "start" } else { "end" }));
                } else if let Some(read) = info.short(&end, Some(from + length), 0.5 + set.every) {
                    warnings.push(video::incomplete(read, info.duration));
                }
            }
            if let Some(mut slate) = vote(&looks, aspect) {
                second_look(reader, info, &looks, upside_down, &mut slate)?;
                if found.as_ref().is_none_or(|f| slate.fields.len() > f.0.fields.len()) {
                    found = Some((slate, place, upside_down));
                }
            }
        }
    }
    let mut result = json!({
        "file": info.file, "frames_checked": frames, "found": "none", "warnings": warnings,
        "timecode_from": if info.timecode.is_some() { "clip" } else { "start of file" },
    });
    let Some((slate, place, upside_down)) = found else {
        result["reason"] = "No slate labels with values were found".into();
        return Ok(result);
    };
    // Only now is it worth reading the exact time of every frame up to the slate.
    let info = &info.clone().measure((place == "head").then_some(set.head))?;
    let mut fields = Map::new();
    for name in FIELDS {
        let field = slate.fields.iter().find(|f| f.0.name == name).map_or(Value::Null, |(f, _, time, share)| {
            // Boxes on an upside-down slate go back to where they are in the real frame.
            let [x, y, w, h] = f.rect;
            let rect = if upside_down { [1. - x - w, 1. - y - h, w, h] } else { f.rect };
            json!({
                "value": f.value, "text": f.text, "confidence": round(f.confidence), "agreement_between_frames": round(*share),
                "guess": !f.why.is_empty(), "why": f.why, "box": boxed(rect),
                "frame": info.frame(*time), "time": round(info.clock(*time)), "timecode": info.timecode_at(*time),
            })
        });
        fields.insert(name.into(), field);
    }
    let missing: Vec<&str> = FIELDS.into_iter().filter(|n| !named(&slate, n)).collect();
    result["found"] = if whole(&slate) { "slate" } else { "partial" }.into();
    if let Some(reason) = doubt(&slate) {
        result["reason"] = reason.into();
    }
    result["place"] = place.into();
    result["upside_down"] = upside_down.into();
    result["frame"] = info.frame(slate.time).into();
    result["frame_rate_varies"] = info.varies().into();
    result["time"] = round(info.clock(slate.time)).into();
    result["timecode"] = info.timecode_at(slate.time).into();
    result["fields"] = fields.into();
    result["missing"] = json!(missing);
    Ok(result)
}

pub fn files(config: &Value) -> Result<Vec<PathBuf>> {
    config["files"].as_array().filter(|l| !l.is_empty()).ok_or("Select at least one clip")?.iter().map(media_file).collect()
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let set = Settings {
        head: number(config, "head", 15., 0., 600.)?,
        tail: number(config, "tail", 6., 0., 600.)?,
        every: number(config, "every", 0.5, 0.01, 60.)?,
    };
    only(config, &["files", "head", "tail", "every", "language"])?;
    let files = files(config)?;
    let reader = Reader::new(ocr::language(config)?)?;
    // One damaged clip should not stop the rest of the card from being read.
    let clips: Vec<Value> = files.iter()
        .map(|f| video::info(f).and_then(|i| if i.duration > 0. { Ok(i) } else { i.measure(None) }).and_then(|i| clip(&reader, &i, &set)).unwrap_or_else(|e| json!({ "file": f, "found": "error", "reason": e })))
        .collect();
    let count = |kind: &str| clips.iter().filter(|c| c["found"] == kind).count();
    Ok(json!({
        "language": reader.language, "confidence_means": MEANING,
        "slates": count("slate"), "partial": count("partial"), "none": count("none"), "errors": count("error"),
        "clips": clips,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: f64, y: f64, h: f64) -> Row {
        let rect = [x, y, text.len() as f64 * h * 0.35, h];
        Row { words: vec![Found { text: text.into(), rect, confidence: 0.95 }] }
    }
    fn got(rows: &[Row]) -> Vec<(&'static str, String, bool)> {
        parse(rows, 16. / 9.).into_iter().map(|f| (f.name, f.value, f.why.is_empty())).collect()
    }

    #[test]
    fn values() {
        let ok = |f, t, v: &str| assert_eq!(value(f, t), Some((v.to_string(), None)), "{f} {t}");
        let guess = |f, t, v: &str| assert!(matches!(value(f, t), Some((x, Some(_))) if x == v), "{f} {t}");
        ok("scene", "24B", "24B");
        ok("scene", "101-A", "101A");
        guess("scene", "I2A", "12A");
        ok("take", "03", "3");
        ok("take", "4PU", "4PU");
        guess("take", "S", "5");
        guess("take", "l", "1");
        ok("roll", "A007", "A007");
        guess("roll", "AO07", "A007");
        ok("camera", "B-CAM", "B");
        ok("date", "2026-03-14", "2026-03-14");
        ok("date", "14/03/26", "2026-03-14");
        ok("date", "14 Mar 2026", "2026-03-14");
        guess("date", "03/04/2026", "2026-03-04");
        guess("date", "26-03-14", "2026-03-14");
        guess("date", "14-03-26", "2026-03-14");
        assert_eq!(date("26/03/25", 2026).map(|d| (d.0, d.1.is_some())), Some(("2025-03-26".into(), true)));
        ok("date", "31/12/2025", "2025-12-31");
        for t in ["8 DAY", "INT. 8", "8 INT/EXT NIGHT", "EXT 8 - DUSK"] {
            ok("scene", t, "8");
        }
        guess("scene", "8DAY", "8");
        guess("scene", "8 CU", "8CU");
        ok("scene", "24 B", "24B");
        for (f, t) in [("scene", "TAKES"), ("take", "PLACE"), ("take", "0"), ("camera", "OPERATOR"), ("date", "31/02/2026"), ("date", "tomorrow")] {
            assert_eq!(value(f, t), None, "{f} {t}");
        }
    }

    #[test]
    fn a_missing_value_does_not_borrow_its_neighbor() {
        // TAKE has nothing under it, and the 7 belongs to ROLL on the row below.
        let rows = [word("SCENE", 0.2, 0.1, 0.03), word("TAKE", 0.5, 0.1, 0.03), word("12", 0.22, 0.16, 0.1),
            word("ROLL", 0.2, 0.5, 0.03), word("7", 0.24, 0.56, 0.1)];
        assert_eq!(got(&rows), [("scene", "12".into(), true), ("roll", "7".into(), true)]);
    }

    #[test]
    fn a_cut_off_label_is_a_guess() {
        let rows = [word("CENE", 0., 0.1, 0.03), word("12", 0.02, 0.16, 0.1), word("TAKE", 0.5, 0.1, 0.03), word("3", 0.52, 0.16, 0.1)];
        assert_eq!(got(&rows), [("scene", "12".into(), false), ("take", "3".into(), true)]);
    }

    #[test]
    fn copies_become_one() {
        let one = |t| once(t).unwrap_or_default();
        assert_eq!([one("B B B B B"), one("ßßßßß"), one("7C 7C 7C 7C 7C"), one("333"), one("1111111111"), one("7C7C7C7C")], ["B", "B", "7C", "3", "11", "7C"]);
        assert_eq!((once("13 13 B"), once("")), (None, None));
    }

    #[test]
    fn a_list_does_not_borrow_from_the_next_line() {
        // The scene was not read. The 2 belongs to the take.
        let rows = [word("SCENE", 0.3, 0.1, 0.03), Row { words: [("TAKE", 0.3), ("2", 0.45)].iter().flat_map(|w| word(w.0, w.1, 0.2, 0.03).words).collect() }];
        assert_eq!(got(&rows), [("take", "2".into(), true)]);
        assert!(date("2026-09-2", 2026).unwrap().1.is_some());
        assert!(date("2026-09-27", 2026).unwrap().1.is_none() && date("4 AUG 2026", 2026).unwrap().1.is_none());
    }

    #[test]
    fn prose_is_not_a_slate() {
        let line = |t: &str| Row { words: t.split(' ').enumerate().map(|(i, w)| Found {
            text: w.into(), rect: [0.05 + i as f64 * 0.09, 0.5, 0.08, 0.04], confidence: 0.95 }).collect() };
        for t in ["Take 2 eggs", "Roll 10 mm thick", "Take 5 minutes", "Roll 12 balls", "Every scene takes time to roll out", "Take the camera to the scene today", "Save the date for this production"] {
            assert_eq!(got(&[line(t)]), [], "{t}");
        }
    }
}
