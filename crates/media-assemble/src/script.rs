//! Lay the script out in time using the takes where the words of each line were found.
//!
//! Each script sentence is lined up with the spoken words, then one search over the whole
//! script picks the takes, so a paragraph stays in one take unless another says it better.
//!
//! A covered line is also `unsure` when the transcript of what plays is not the same text, and either holds a
//! "not" or half of a known pair of opposites, such as "open" and "close". "5" and "five" are the same word.
//! A line is never covered where a number, or a word beside it, is not written the same as it was heard.
//!
//! Only the search is known here, so no text for people may tell what was or was not said.
use crate::{
    input::{self, flag, label, list, open, Take},
    number, round,
    text::{self, near, stem, Figure},
    timeline::{self, fine, Margins, Piece, Rate, Timeline},
    Result,
};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, path::Path};

/// Candidates kept for each line.
const KEEP: usize = 12;
/// Common words point everywhere, so they do not help to find a place.
const COMMON: usize = 1500;
/// Longer sentences are matched in parts. Work grows with the square of this, not of the script.
const LONG: usize = 40;

struct Beat {
    id: String,
    text: String,
    speaker: Option<String>,
    scene: Option<String>,
    spoken: bool,
}

struct Line {
    beat: usize,
    text: String,
    /// Word numbers in the index, with what each is worth.
    words: Vec<(u32, f64)>,
    shown: Vec<String>,
    /// The same words, one in each piece, with 2.5 kept apart from 25, and the numbers among them.
    exact: Vec<text::Piece>,
    numbers: Vec<Figure>,
}

#[derive(Clone, Debug, Default)]
struct Found {
    take: usize,
    first: usize,
    last: usize,
    /// Share of the line that was matched, by weight.
    match_: f64,
    extra: usize,
    score: f64,
    missing: Vec<usize>,
    /// Words that were heard a letter off: place in the line, and place in the take.
    slips: Vec<(usize, usize)>,
    /// Why the meaning may not be the same.
    changed: Option<String>,
}

/// A place that another line got, with that line.
type Lost = Option<(Found, usize)>;

/// Every spoken word of every take, by stem.
struct Index {
    ids: HashMap<String, u32>,
    names: Vec<String>,
    places: Vec<Vec<(u32, u32)>>,
    takes: Vec<Vec<u32>>,
    /// The numbers in each take, and where the same digits were said.
    numbers: Vec<Vec<Figure>>,
    digits: HashMap<String, Vec<(u32, u32)>>,
    /// Joined words, such as "low-fat" and "25-year-old".
    joined: Vec<Vec<(usize, text::Piece)>>,
    fillers: Vec<Vec<bool>>,
    people: HashSet<String>,
    total: usize,
}

impl Index {
    fn new(takes: &[Take]) -> Index {
        let mut x = Index { ids: HashMap::new(), names: vec![], places: vec![], takes: vec![], numbers: vec![], digits: HashMap::new(), joined: vec![], fillers: vec![], people: HashSet::new(), total: 0 };
        for (t, take) in takes.iter().enumerate() {
            let list = take.words.iter().enumerate().map(|(i, w)| {
                let id = x.id(&stem(&text::plain(&w.text)));
                x.places[id as usize].push((t as u32, i as u32));
                id
            }).collect::<Vec<_>>();
            x.people.extend(take.sentences.iter().filter_map(|s| s.speaker.as_deref()).map(text::plain));
            x.total += list.len();
            x.takes.push(list);
            let pieces: Vec<text::Piece> = take.words.iter().enumerate().map(|(i, w)| text::Piece::new(&w.text, apart(take, i) || text::pauses(&w.text))).collect();
            let numbers = text::numbered(&pieces);
            for f in numbers.iter().filter(|f| !f.digits.is_empty()) {
                x.digits.entry(f.digits.clone()).or_default().push((t as u32, f.from as u32));
            }
            x.numbers.push(numbers);
            x.joined.push(pieces.into_iter().enumerate().filter(|(_, p)| p.words.len() > 1).collect());
            x.fillers.push(take.words.iter().map(|w| text::filler(&text::plain(&w.text))).collect());
        }
        x
    }
    fn id(&mut self, stem: &str) -> u32 {
        *self.ids.entry(stem.into()).or_insert_with(|| {
            self.names.push(stem.into());
            self.places.push(vec![]);
            self.names.len() as u32 - 1
        })
    }
    fn weight(&self, id: u32) -> f64 {
        ((self.total as f64 + 1.) / (self.places[id as usize].len() as f64 + 1.)).ln().max(0.) + 0.5
    }
}

/// Whether a pause or another speaker parts a word from the next.
fn apart(take: &Take, i: usize) -> bool {
    take.words.get(i + 1).is_some_and(|n| n.speaker != take.words[i].speaker || n.start - take.words[i].end > 0.8)
}

/// These words as they were heard, with a comma where something parts them.
fn heard(take: &Take, words: impl Iterator<Item = usize>) -> String {
    words.map(|i| format!("{}{} ", take.words[i].text, if apart(take, i) && !text::pauses(&take.words[i].text) { "," } else { "" })).collect()
}

/// A number or a joined word in the line and the same in what was said, by their words.
struct Pair {
    line: (usize, usize),
    said: (usize, usize),
    sure: bool,
}

fn pairs(line: &[Figure], said: &[Figure], from: usize, to: usize) -> Vec<Pair> {
    let near = &said[said.partition_point(|f| f.from < from)..];
    near.iter().take_while(|f| f.from < to).filter(|f| f.to <= to)
        .flat_map(|f| line.iter().filter_map(move |l| Some(Pair { line: (l.from, l.to), said: (f.from - from, f.to - from), sure: text::alike(l, f)? }))).collect()
}

struct Match {
    first: usize,
    last: usize,
    share: f64,
    missing: Vec<usize>,
    slips: Vec<(usize, usize)>,
    /// The pairs that take more words on one side than on the other, or may not be the same.
    numbers: Vec<usize>,
}

/// What a word that is one letter off is worth, and a number that may be another one.
const SLIP: f64 = 0.8;

/// Best place for a line inside words[from..to], letting people add and drop words. Each word is
/// compared with one word, and the `pairs` as a whole.
fn align(line: &[(u32, f64)], said: &[u32], names: &[String], fillers: &[bool], pairs: &[Pair]) -> Option<Match> {
    let (n, m) = (line.len(), said.len());
    let average = line.iter().map(|w| w.1).sum::<f64>() / n as f64;
    let (drop, add) = (0.3 * average, 0.3 * average);
    let width = m + 1;
    let mut best = vec![0f64; (n + 1) * width];
    let mut step = vec![0usize; (n + 1) * width];
    for i in 1..=n {
        best[i * width] = -(i as f64) * drop;
        step[i * width] = 2;
        let numbers: Vec<_> = pairs.iter().enumerate().filter(|(_, p)| p.line.1 == i).collect();
        // The same digits with another unit, such as 5% and "five", are not simply the same word.
        let other = |j: usize| numbers.iter().any(|(_, p)| !p.sure && p.line.0 + 1 == i && p.said == (j - 1, j));
        for j in 1..=m {
            let (id, w) = line[i - 1];
            let hit = if other(j) { -1e9 } else if id == said[j - 1] { w } else if near(&names[id as usize], &names[said[j - 1] as usize]) { SLIP * w } else { -1e9 };
            // A filler between two words costs nothing.
            let add = if fillers[j - 1] { 0.01 * average } else { add };
            let options = [(best[(i - 1) * width + j - 1] + hit, 1), (best[(i - 1) * width + j] - drop, 2), (best[i * width + j - 1] - add, 3)];
            let top = options.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            (best[i * width + j], step[i * width + j]) = top;
            for (k, p) in numbers.iter().filter(|(_, p)| p.said.1 == j) {
                let value = best[p.line.0 * width + p.said.0] + line[p.line.0..i].iter().map(|w| w.1).sum::<f64>() * if p.sure { 1. } else { SLIP };
                if value > best[i * width + j] + 1e-9 {
                    (best[i * width + j], step[i * width + j]) = (value, 4 + k);
                }
            }
        }
    }
    let end = (1..=m).max_by(|a, b| best[n * width + a].total_cmp(&best[n * width + b]))?;
    let (mut i, mut j, mut hits, mut missing) = (n, end, vec![], vec![]);
    let (mut got, mut slips, mut numbers) = (0., vec![], vec![]);
    while i > 0 {
        match step[i * width + j] {
            1 => {
                hits.push(j - 1);
                let exact = line[i - 1].0 == said[j - 1];
                got += line[i - 1].1 * if exact { 1. } else { SLIP };
                if !exact {
                    slips.push((i - 1, j - 1));
                }
                (i, j) = (i - 1, j - 1);
            }
            2 => {
                missing.push(i - 1);
                i -= 1;
            }
            3 => j -= 1,
            k => {
                let p = &pairs[k - 4];
                got += line[p.line.0..i].iter().map(|w| w.1).sum::<f64>() * if p.sure { 1. } else { SLIP };
                hits.extend([j - 1, p.said.0]);
                numbers.push(k - 4);
                (i, j) = (p.line.0, p.said.0);
            }
        }
    }
    missing.reverse();
    let share = got / line.iter().map(|w| w.1).sum::<f64>();
    slips.reverse();
    numbers.reverse();
    Some(Match { first: *hits.last()?, last: *hits.first()?, share, missing, slips, numbers })
}

struct Rules {
    minimum: f64,
    prefer: &'static str,
}

/// Every place where enough of the line was found, best first, and the closest places, enough or not.
fn find(line: &Line, index: &Index, takes: &[Take], beat: &Beat, rules: &Rules) -> (Vec<Found>, Vec<Found>) {
    let n = line.words.len();
    let mut rare: Vec<usize> = (0..n).filter(|i| (1..=COMMON).contains(&index.places[line.words[*i].0 as usize].len())).collect();
    if rare.is_empty() {
        rare = (0..n).filter(|i| !index.places[line.words[*i].0 as usize].is_empty()).collect();
    }
    let mut votes: HashMap<(u32, i64), f64> = HashMap::new();
    for i in rare {
        let (id, w) = line.words[i];
        for (t, at) in &index.places[id as usize] {
            *votes.entry((*t, (*at as i64 - i as i64).div_euclid(8))).or_default() += w;
        }
    }
    for f in &line.numbers {
        let w = line.words[f.from..f.to].iter().map(|w| w.1).sum::<f64>();
        for (t, at) in index.digits.get(&f.digits).filter(|p| p.len() <= COMMON).into_iter().flatten() {
            *votes.entry((*t, (*at as i64 - f.from as i64).div_euclid(8))).or_default() += w;
        }
    }
    let mut places: Vec<_> = votes.iter().map(|(k, v)| (*k, v + votes.get(&(k.0, k.1 + 1)).unwrap_or(&0.))).collect();
    places.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let (mut found, mut closest) = (Vec::<Found>::new(), Vec::<Found>::new());
    for ((t, bucket), _) in places.into_iter().take(40) {
        let (t, said) = (t as usize, &index.takes[t as usize]);
        let from = (bucket * 8 - n as i64 / 2 - 4).max(0) as usize;
        let to = ((bucket * 8 + 16) as usize).saturating_add_signed(n as isize * 2).min(said.len());
        if from >= to {
            continue;
        }
        let mut pairs = pairs(&line.numbers, &index.numbers[t], from, to);
        let joined = &index.joined[t];
        for (at, parts) in joined[joined.partition_point(|j| j.0 < from)..].iter().take_while(|j| j.0 < to) {
            // "Twenty five year old" is one word longer, and "one hundred and five" is three.
            for (a, b) in (0..n).flat_map(|a| (a + 1..=n.min(a + parts.words.len() + 6)).map(move |b| (a, b))) {
                pairs.extend(text::unfolds(parts, &line.exact[a..b]).map(|sure| Pair { line: (a, b), said: (at - from, at - from + 1), sure }));
            }
        }
        let Some(Match { first, last, share, missing, slips, numbers }) = align(&line.words, &said[from..to], &index.names, &index.fillers[t][from..to], &pairs) else { continue };
        let (first, last) = (from + first, from + last);
        let fillers = index.fillers[t][first..=last].iter().filter(|f| **f).count();
        let numbers: Vec<&Pair> = numbers.into_iter().map(|k| &pairs[k]).collect();
        // "Twenty five" for 25 is no extra word.
        let (longer, shorter) = numbers.iter().fold((0, 0), |s, p| (s.0 + p.said.1 - p.said.0, s.1 + p.line.1 - p.line.0));
        let extra = (last - first + 1 + shorter).saturating_sub(n - missing.len() + fillers + longer);
        closest.push(Found { take: t, first, last, match_: share, extra, ..Found::default() });
        if share < rules.minimum || found.iter().any(|f| f.take == t && f.first <= last && first <= f.last && f.match_ >= share) {
            continue;
        }
        found.retain(|f| !(f.take == t && f.first <= last && first <= f.last));
        let words = &takes[t].words[first..=last];
        let clear = words.iter().map(|w| w.confidence).sum::<f64>() / words.len() as f64;
        let mut score = share - 0.2 * (extra as f64 / n as f64).min(1.) - 0.02 * fillers.min(5) as f64 - 0.05 * (1. - clear);
        score += takes[t].rating.map_or(0., |r| (r - 2.5) * 0.04);
        // Performers usually stop when they have it, so the last take is the usual favorite.
        let order = if takes.len() > 1 { t as f64 / (takes.len() - 1) as f64 } else { 0. };
        score += match rules.prefer {
            "last" => 0.3 * order,
            "first" => -0.3 * order,
            _ => 0.01 * order,
        };
        let same = |a: &str, b: &str| text::plain(a) == text::plain(b);
        if let (Some(want), Some(is)) = (&beat.speaker, &words[0].speaker) {
            // Labels such as SPEAKER_01 say nothing about a name in the script.
            if !same(want, is) && index.people.contains(&text::plain(want)) {
                score -= 0.3;
            }
        }
        if let (Some(a), Some(b)) = (&beat.scene, &takes[t].scene) {
            score += if same(a, b) { 0.05 } else { -0.05 };
        }
        let heard = heard(&takes[t], first..=last);
        let said = text::words(&heard);
        let changed = text::differs(&line.shown, &said);
        // A take without that doubt is the better one.
        score -= if changed.is_some() || text::check_number(&line.text, &heard).is_some() { 0.25 } else if text::opposites(&line.shown, &said) { 0.1 } else { 0. };
        // Where the same words are said twice in a row, the later one is the retake.
        score += 1e-7 * first as f64;
        found.push(Found { take: t, first, last, match_: share, extra, score, missing, changed, slips: slips.into_iter().map(|(a, b)| (a, from + b)).collect() });
    }
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    closest.sort_by(|a, b| b.match_.total_cmp(&a.match_));
    (found, closest)
}

/// A stretch of speech belongs to the script line it matches best. Lines that share words with it
/// must not claim it, or a line nobody said would look covered.
fn settle(found: &mut [Vec<Found>], takes: &[Take]) {
    let mut best: Vec<Vec<f32>> = takes.iter().map(|t| vec![0.; t.words.len()]).collect();
    for f in found.iter().flatten() {
        best[f.take][f.first..=f.last].iter_mut().for_each(|b| *b = b.max(f.match_ as f32));
    }
    for list in found {
        list.retain(|f| {
            let words = &best[f.take][f.first..=f.last];
            words.iter().filter(|b| **b > f.match_ as f32 + 0.02).count() * 2 <= words.len()
        });
    }
}

fn meet(a: &Found, b: &Found) -> bool {
    a.take == b.take && a.first <= b.last && b.first <= a.last
}

/// Pick a place for every line, using each stretch of speech once. When two lines want the same
/// one, the better fit keeps it and the other looks again. Also returns, for each line that lost
/// a place, that place and the line that has it.
fn assign(lines: &[Line], options: &mut [Vec<Found>]) -> (Vec<Option<usize>>, Vec<Lost>) {
    let mut lost = vec![None; lines.len()];
    loop {
        let picks = choose(lines, options);
        let own = |i: usize| picks[i].map(|p| &options[i][p]);
        // Exact words first, then a line that sits in its own run of lines, then the earlier line.
        let claim = |i: usize| {
            let f = own(i).unwrap();
            let near = |k: usize| own(k).is_some_and(|o| o.take == f.take && o.last.abs_diff(f.first).min(o.first.abs_diff(f.last)) <= 12);
            let beside = (i > 0 && near(i - 1)) as i64 + (i + 1 < lines.len() && near(i + 1)) as i64;
            ((f.match_ * 100.).round() as i64, beside, -(i as i64))
        };
        let mut order: Vec<usize> = (0..lines.len()).filter(|i| picks[*i].is_some()).collect();
        order.sort_by_key(|i| own(*i).map(|f| (f.take, f.first)));
        let (mut losers, mut held) = (vec![], None::<usize>);
        for i in order {
            held = Some(match held.filter(|h| meet(own(*h).unwrap(), own(i).unwrap())) {
                Some(h) => {
                    let (win, lose) = if claim(h) >= claim(i) { (h, i) } else { (i, h) };
                    losers.push((lose, own(win).unwrap().clone()));
                    lost[lose] = Some((own(lose).unwrap().clone(), win));
                    win
                }
                None => i,
            });
        }
        if losers.is_empty() {
            return (picks, lost);
        }
        for (i, taken) in losers {
            options[i].retain(|o| !meet(o, &taken));
        }
    }
}

fn step_cost(a: &Found, b: &Found, same_beat: bool) -> f64 {
    let weight = if same_beat { 1. } else { 0.4 };
    if a.take != b.take {
        0.12 * weight
    } else if b.first > a.last {
        if b.first - a.last <= 12 { 0. } else { 0.06 * weight }
    } else if b.last < a.first {
        0.12 * weight
    } else {
        2. // one stretch of speech cannot be two lines
    }
}

/// A line this short proves little by itself: "Yes." is said everywhere.
fn thin(line: &Line) -> bool {
    line.words.len() < 3 || line.words.iter().map(|w| w.1).sum::<f64>() < 6.
}

fn choose(lines: &[Line], options: &[Vec<Found>]) -> Vec<Option<usize>> {
    // The last state of every line is "not found".
    let mut costs: Vec<Vec<f64>> = Vec::with_capacity(lines.len());
    let mut back: Vec<Vec<usize>> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let (mut cost, mut from) = (vec![], vec![]);
        for s in 0..=options[i].len() {
            let own = options[i].get(s).map_or(1.2, |f| 1. - f.score + if thin(line) { 0.8 } else { 0. });
            let (best, at) = if i == 0 {
                (0., 0)
            } else {
                costs[i - 1].iter().enumerate().map(|(p, c)| {
                    let mut step = match (options[i - 1].get(p), options[i].get(s)) {
                        (Some(a), Some(b)) => step_cost(a, b, lines[i - 1].beat == line.beat),
                        _ => 0.,
                    };
                    // A thin line right beside its neighbor in the same take is surely the one.
                    if let (Some(a), Some(b)) = (options[i - 1].get(p), options[i].get(s)) {
                        if a.take == b.take && b.first > a.last && b.first - a.last <= 12 {
                            step -= 0.8 * (thin(line) as u8 + (thin(&lines[i - 1]) && p < options[i - 1].len()) as u8) as f64;
                        }
                    }
                    (c + step, p)
                }).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap()
            };
            cost.push(own + best);
            from.push(at);
        }
        costs.push(cost);
        back.push(from);
    }
    let mut picks = vec![None; lines.len()];
    let Some(last) = costs.last() else { return picks };
    let mut s = (0..last.len()).min_by(|a, b| last[*a].total_cmp(&last[*b])).unwrap();
    for i in (0..lines.len()).rev() {
        picks[i] = (s < options[i].len()).then_some(s);
        s = back[i][s];
    }
    picks
}

/// Beats from a parsed script, or a plain list written by hand.
fn beats(config: &Value) -> Result<Vec<Beat>> {
    let mut all = Vec::new();
    let script = open(&config["script"], "script")?;
    if !script.is_null() {
        for (n, scene) in script["scenes"].as_array().ok_or("This is not a Producer script")?.iter().enumerate() {
            let name = label(&scene["number"], "A scene's number")?.unwrap_or_else(|| (n + 1).to_string());
            for e in scene["elements"].as_array().into_iter().flatten() {
                let spoken = match e["kind"].as_str().unwrap_or("") {
                    "dialogue" | "lyric" => true,
                    "action" | "shot" => false,
                    _ => continue,
                };
                all.push(Beat {
                    id: label(&e["id"], "A beat's id")?.unwrap_or_else(|| format!("beat-{}", all.len() + 1)),
                    text: e["text"].as_str().unwrap_or("").into(),
                    speaker: e["speaker"].as_str().map(str::to_string), scene: Some(name.clone()), spoken,
                });
            }
        }
    }
    for b in list(config, "beats")? {
        let text = b["text"].as_str().or(b.as_str()).ok_or("Each beat needs text")?;
        let spoken = match b["kind"].as_str() {
            None | Some("spoken" | "dialogue") => true,
            Some("picture" | "action" | "shot") => false,
            _ => return Err("A beat's kind must be spoken or picture".into()),
        };
        all.push(Beat {
            id: label(&b["id"], "A beat's id")?.unwrap_or_else(|| format!("beat-{}", all.len() + 1)),
            text: text.into(), speaker: b["speaker"].as_str().map(str::to_string),
            scene: label(&b["scene"], "A beat's scene")?, spoken,
        });
    }
    if all.iter().all(|b| b.text.trim().is_empty()) {
        return Err("The script has no lines to match".into());
    }
    Ok(all)
}

/// Widen a match to the whole sentence that was said, unless the rest is a false start.
fn whole(take: &Take, first: usize, last: usize, of_word: &[usize], limit: usize) -> (usize, usize) {
    let (a, b) = (&take.sentences[of_word[first]].words, &take.sentences[of_word[last]].words);
    let (mut from, mut to) = (first, last);
    let key = |i: &usize| stem(&text::plain(&take.words[*i].text));
    let head: Vec<usize> = a.iter().copied().filter(|w| *w < first).collect();
    let start: Vec<String> = (first..(first + 3).min(last + 1)).map(|i| key(&i)).collect();
    let again = head.iter().any(|w| !text::small(&text::plain(&take.words[*w].text)) && start.contains(&key(w))) || head.first().is_some_and(|w| key(w) == start[0]);
    let pause = |x: usize, y: usize| take.words[y].start - take.words[x].end > 0.8;
    if !head.is_empty() && head.len() <= limit && !again && !pause(*head.last().unwrap(), first) {
        from = head[0];
    }
    let tail: Vec<usize> = b.iter().copied().filter(|w| *w > last).collect();
    if !tail.is_empty() && tail.len() <= limit && !pause(last, tail[0]) {
        to = *tail.last().unwrap();
    }
    (from, to)
}

struct Clip {
    take: usize,
    first: usize,
    last: usize,
    lines: Vec<usize>,
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let takes = input::takes(config, false)?;
    let beats = beats(config)?;
    let m = Margins::read(config)?;
    let rate = Rate::choose(config, &takes)?;
    let rules = Rules {
        minimum: number(config, "minimum_match", 0.6, 0.3, 1.)?,
        prefer: match input::choice(config, "prefer", &["best", "last", "first"])? { "last" => "last", "first" => "first", _ => "best" },
    };
    let complete = number(config, "complete_match", 0.85, 0.3, 1.)?;
    let context = if flag(config, "whole_sentences", true)? { 8 } else { 0 };
    let leave_gaps = flag(config, "gaps", true)?;
    let max_pause = number(config, "max_pause", 1.5, 0.2, 30.)?;

    let mut index = Index::new(&takes);
    let mut lines: Vec<Line> = Vec::new();
    for (b, beat) in beats.iter().enumerate().filter(|(_, b)| b.spoken) {
        let mut open: Vec<&str> = Vec::new();
        let all: Vec<&str> = beat.text.split_whitespace().collect();
        for (i, w) in all.iter().enumerate() {
            open.push(w);
            if text::ends_sentence(w) || i + 1 == all.len() {
                // Equal parts, so that no part is a lone word that proves nothing.
                let part = open.len().div_ceil(open.len().div_ceil(LONG));
                for said in open.chunks(part) {
                    let said = said.join(" ");
                    let shown = text::words(&said);
                    if !shown.is_empty() {
                        let words = shown.iter().map(|w| (index.id(&stem(w)), 0.)).collect();
                        let exact: Vec<_> = said.split_whitespace().flat_map(|w| text::Piece::new(w, text::pauses(w)).split()).collect();
                        let numbers = text::numbered(&exact);
                        lines.push(Line { beat: b, text: said, words, shown, exact, numbers });
                    }
                }
                open.clear();
            }
        }
    }
    for l in &mut lines {
        // "The" and "and" are no proof that a line was said.
        l.words.iter_mut().zip(&l.shown).for_each(|(w, s)| w.1 = index.weight(w.0) * if text::small(s) { 0.5 } else { 1. });
    }

    let (mut everything, closest): (Vec<Vec<Found>>, Vec<Vec<Found>>) = lines.iter().map(|l| find(l, &index, &takes, &beats[l.beat], &rules)).unzip();
    settle(&mut everything, &takes);
    // Keep the best few, plus those that follow on from a good place for the line before or after.
    let mut options: Vec<Vec<Found>> = (0..lines.len()).map(|i| {
        let beside = |f: &Found| [i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter_map(|k| everything.get(k)).flat_map(|o| o.iter().take(4))
            .any(|o| o.take == f.take && o.last.abs_diff(f.first).min(o.first.abs_diff(f.last)) <= 12);
        everything[i].iter().enumerate().filter(|(k, f)| *k < KEEP || beside(f)).take(2 * KEEP).map(|(_, f)| f.clone()).collect()
    }).collect();
    let (mut picks, lost) = assign(&lines, &mut options);
    let joined = |a: &Found, b: &Found| a.take == b.take && b.first > a.last && b.first - a.last <= 12;
    // A thin line that stands alone is a guess, and a guess is not coverage.
    for i in (0..lines.len()).filter(|i| thin(&lines[*i])) {
        if let Some(f) = picks[i].map(|p| &options[i][p]) {
            let side = |k: usize| picks[k].map(|p| &options[k][p]);
            let held = i > 0 && side(i - 1).is_some_and(|a| joined(a, f)) || i + 1 < lines.len() && side(i + 1).is_some_and(|b| joined(f, b));
            if !held {
                picks[i] = None;
            }
        }
    }

    let of_word: Vec<Vec<usize>> = takes.iter().map(|t| {
        let mut of = vec![0; t.words.len()];
        t.sentences.iter().enumerate().for_each(|(s, x)| x.words.iter().for_each(|w| of[*w] = s));
        of
    }).collect();

    // Lines said one after another in the same take become one clip.
    let mut clips: Vec<Clip> = Vec::new();
    let mut clip_of = vec![None; lines.len()];
    for i in 0..lines.len() {
        let Some(f) = picks[i].map(|p| &options[i][p]) else { continue };
        let follows = i > 0 && clip_of[i - 1].is_some() && clips.last().is_some_and(|c| {
            let words = &takes[f.take].words;
            c.take == f.take && f.first > c.last && f.first - c.last <= 4 && words[f.first].start - words[c.last].end <= max_pause
                && beats[lines[i - 1].beat + 1..lines[i].beat.max(lines[i - 1].beat + 1)].iter().all(|b| b.spoken)
        });
        if follows {
            let c = clips.last_mut().unwrap();
            c.last = f.last;
            c.lines.push(i);
        } else {
            clips.push(Clip { take: f.take, first: f.first, last: f.last, lines: vec![i] });
        }
        clip_of[i] = Some(clips.len() - 1);
    }

    let mut line = Timeline::new(rate, m.handle);
    let (mut links, mut missing) = (Vec::<usize>::new(), Vec::<Value>::new());
    let mut used: Vec<Vec<(usize, usize)>> = vec![vec![]; takes.len()];
    let mut out_lines: Vec<Value> = Vec::new();
    let mut spans: Vec<(usize, usize)> = clips.iter().map(|c| (c.first, c.last)).collect();
    for k in 0..clips.len() {
        let c = &clips[k];
        let (a, b) = whole(&takes[c.take], c.first, c.last, &of_word[c.take], context);
        // Never widen into words that another clip already plays.
        // Compared by time, because words of two people can overlap.
        let (t, wide) = (&takes[c.take], timeline::span(&takes[c.take], a, b));
        let clash = clips.iter().enumerate().filter(|(j, o)| *j != k && o.take == c.take).any(|(j, _)| {
            let other = timeline::span(t, spans[j].0, spans[j].1);
            other.0 < wide.1 && wide.0 < other.1
        });
        if !clash {
            spans[k] = (a, b);
        }
    }
    let mut cuts: Vec<Piece> = clips.iter().zip(&spans).map(|(c, (first, last))| {
        let (from, to) = timeline::around(&takes[c.take], *first, *last, &m, rate);
        Piece { take: c.take, from, to, reason: String::new(), about: Value::Null }
    }).collect();
    timeline::untangle(&mut cuts, &takes, rate);
    let mut warnings: Vec<String> = takes.iter().flat_map(|t| t.warnings.clone()).collect();
    let twice = timeline::twice(&cuts);
    if twice > 0 {
        warnings.push(format!("Clips of different lines overlap, so {:.2} seconds play twice. Listen to them before you record a line again, or keep both in one clip.", rate.time(twice)));
    }
    let (mut slipped, mut doubtful) = (0, Vec::new());
    // Everything that plays from the end of the line before to the start of the line after, so words
    // that were kept around a line count too, and this many more words around the clip.
    let plays = |i: usize, c: usize, more: usize| {
        let own = |k: usize| clips[c].lines.contains(&k).then(|| picks[k].map(|p| &options[k][p])).flatten();
        let words = &takes[clips[c].take].words;
        let from = i.checked_sub(1).and_then(own).map_or(spans[c].0.saturating_sub(more), |f| f.last + 1);
        let to = own(i + 1).map_or((spans[c].1 + 1 + more).min(words.len()), |f| f.first);
        (from..to).filter(|w| text::sound(&words[*w].text).is_none())
    };
    let mut next = 0;
    for (b, beat) in beats.iter().enumerate() {
        let mine: Vec<usize> = if beat.spoken { (next..lines.len()).take_while(|i| lines[*i].beat == b).collect() } else { vec![] };
        next += mine.len();
        if !beat.spoken {
            if !beat.text.trim().is_empty() {
                missing.push(picture(beat, &takes, line.at, rate));
            }
            continue;
        }
        for i in mine {
            let l = &lines[i];
            let pick = picks[i].map(|p| &options[i][p]);
            let place = |f: &Found| {
                let (from, to) = timeline::around(&takes[f.take], f.first, f.last, &m, rate);
                json!({"take": takes[f.take].id, "source": takes[f.take].file, "in": fine(rate.time(from)), "out": fine(rate.time(to)),
                    "match": round(f.match_), "extra_words": f.extra, "said": takes[f.take].text(&(f.first..=f.last).collect::<Vec<_>>())})
            };
            let others: Vec<Value> = options[i].iter().filter(|o| pick.is_none_or(|f| (o.take, o.first) != (f.take, f.first))).take(6).map(place).collect();
            if let (Some(c), Some(_)) = (clip_of[i], pick) {
                if clips[c].lines[0] == i {
                    let (first, last) = spans[c];
                    let piece = Piece { take: clips[c].take, from: cuts[c].from, to: cuts[c].to, reason: reason(&clips[c], spans[c], &lines, &options, &picks, &takes), about: json!({
                        "beats": beat_ids(&clips[c], &lines, &beats), "scene": beat.scene,
                        "heard_before": around_text(&takes[clips[c].take], first, false), "heard_after": around_text(&takes[clips[c].take], last, true),
                    }) };
                    links.push(line.push(&takes, &piece));
                    used[clips[c].take].push((first, last));
                }
            }
            let unheard: Vec<&str> = pick.map(|f| f.missing.iter().map(|k| l.exact[*k].words[0].as_str()).collect()).unwrap_or_default();
            let heard_as: Vec<Value> = pick.into_iter().flat_map(|f| f.slips.iter().map(|(a, b)| json!({"script": l.shown[*a], "said": text::plain(&takes[f.take].words[*b].text)}))).collect();
            let number = pick.zip(clip_of[i]).and_then(|(f, c)| {
                let of = &of_word[f.take];
                let mine = |w: &usize| (f.first..=f.last).contains(w) || [of[f.first], of[f.last]].contains(&of[*w]);
                // Where only a written sound was matched, such as (applause), that is what was heard.
                let said = |more| Some(heard(&takes[f.take], plays(i, c, more).filter(mine))).filter(|s| !s.is_empty()).unwrap_or_else(|| heard(&takes[f.take], f.first..=f.last));
                // A number can go on where the clip ends, so there one more word of the sentence is looked at.
                (0..=text::check_number(&l.text, "").is_some() as usize).rev().find_map(|more| text::check_number(&l.text, &said(more)))
            });
            let status = match pick {
                None => "missing",
                Some(f) if f.match_ + 1e-9 < complete || f.changed.is_some() || number.is_some() => "partial",
                _ => "covered",
            };
            let unsure = clip_of[i].filter(|c| status == "covered" && text::risky(&l.text, &heard(&takes[clips[*c].take], plays(i, *c, 0))))
                .map(|_| "The transcript of what plays here is not the same text as this line. Listen to it.");
            if unsure.is_some() {
                doubtful.push(text::quote(&l.text));
            }
            slipped += (status == "covered" && !(unheard.is_empty() && heard_as.is_empty())) as usize;
            if status != "covered" {
                let earlier = lost[i].as_ref().filter(|_| pick.is_none());
                let mut places: Vec<Found> = if pick.is_none() { earlier.map(|e| &e.0).into_iter().chain(options[i].iter().take(6)).cloned().collect() } else { vec![] };
                if pick.is_none() && places.is_empty() {
                    for f in &closest[i] {
                        // The rest of the sentence can hold what the words of the line do not match, such as a price in words.
                        let (t, of) = (&takes[f.take], &of_word[f.take]);
                        let (first, last) = (whole(t, f.first, f.last, of, 8).0, *t.sentences[of[f.last]].words.iter().rfind(|w| **w <= f.last + 12).unwrap());
                        let wide = Found { first, last, extra: f.extra + f.first - first + last - f.last, ..f.clone() };
                        if places.len() < 6 && !places.iter().any(|o| meet(o, &wide)) {
                            places.push(wide);
                        }
                    }
                }
                let reason = match pick {
                    Some(f) => {
                        let mut marks: Vec<String> = number.into_iter().chain(f.changed.clone()).collect();
                        if marks.is_empty() {
                            let words = unheard.iter().map(|w| text::quote(w)).collect::<Vec<_>>().join(", ");
                            marks.push(if words.is_empty() { "The word match here is below the value set for a covered line.".into() } else { format!("Words are compared in order, and no match was found here for: {words}.") });
                        }
                        format!("{} Listen to it before you record the line again.", marks.join(" "))
                    }
                    None => match earlier.filter(|(at, by)| picks[*by].is_some_and(|p| meet(&options[*by][p], at))) {
                        Some((_, by)) => format!("A place was found for this line, but beat {} already uses it, or a part of it. Listen for another one before you record the line again, or repeat that clip on purpose.", beats[lines[*by].beat].id),
                        None => {
                            let enough = closest[i].first().is_some_and(|f| f.match_ >= rules.minimum);
                            let found = if enough { "Words of this line were found, but the search cannot tell which place is meant, or whether one is." } else { "Not found. Studio compares words, so a line said or written another way can be missed." };
                            let nearest = places.first().map(|f| {
                                let (t, at) = (&takes[f.take], takes[f.take].words[f.first].start as usize);
                                format!("One of the closest places: {}, {}:{:02}: {}. ", t.id, at / 60, at % 60, text::quote(text::bare(&t.text(&(f.first..=f.last).collect::<Vec<_>>()))))
                            }).unwrap_or_default();
                            format!("{found} {nearest}Listen to the takes before you record the line again.")
                        }
                    },
                };
                let seconds = l.words.len() as f64 / 2.5;
                missing.push(json!({"beat": beat.id, "scene": beat.scene, "speaker": beat.speaker, "text": l.text, "kind": if pick.is_some() { "partial" } else { "spoken" },
                    "at": fine(rate.time(line.at)), "estimated_seconds": round(seconds), "reason": reason, "suggestions": places.iter().map(place).collect::<Vec<_>>()}));
                if pick.is_none() && leave_gaps {
                    line.gap(seconds, &format!("No clip here: {}", text::quote(&l.text)));
                }
            }
            out_lines.push(json!({"beat": beat.id, "scene": beat.scene, "speaker": beat.speaker, "text": l.text, "status": status, "unsure": unsure,
                "match": pick.map(|f| round(f.match_)), "missing_words": unheard, "heard_as": heard_as, "clip": clip_of[i].map(|c| links[c]), "alternatives": others}));
        }
    }
    let unused: Vec<Value> = takes.iter().zip(&used).flat_map(|(t, used)| leftovers(t, used)).collect();
    let count = |s: &str| out_lines.iter().filter(|l| l["status"] == s).count();
    if !doubtful.is_empty() {
        warnings.push(format!("Unsure about {} covered line(s). The transcript of what plays there is not the same text as the line. Listen to: {}.", doubtful.len(), doubtful.join(", ")));
    }
    if slipped > 0 {
        warnings.push(format!("{slipped} covered line(s) have a word without a match, or a match that is spelled another way. Each line lists them."));
    }
    for t in takes.iter().filter(|t| t.words.is_empty()) {
        warnings.push(format!("{} has no words to compare, so no line could be matched to it.", t.id));
    }
    if line.short > 0 {
        warnings.push(format!("{} clip(s) sit so close to the start or the end of their recording that the handles are shorter than asked.", line.short));
    }
    Ok(json!({
        "preset": "script-assembly", "timeline": line.json(), "lines": out_lines, "missing": missing, "unused": unused,
        "counts": {"lines": lines.len(), "covered": count("covered"), "partial": count("partial"), "missing": count("missing"), "unsure": doubtful.len(),
            "picture_notes": beats.iter().filter(|b| !b.spoken).count(), "clips": links.len()},
        "warnings": warnings, "limits": "Lines were compared with the words of the transcripts, and pictures with the notes on the takes. \u{201c}Not found\u{201d} does not mean that a line was never said. Only digits and common English number words are known as numbers. The word match can leave out signs and points, so 2.25 can match 225. A covered line marked unsure may say the opposite, and other changes of meaning can pass without a mark. Performance, focus and framing were not judged.",
        "original_preserved": true, "review_required": true,
    }))
}

fn beat_ids(c: &Clip, lines: &[Line], beats: &[Beat]) -> Vec<String> {
    let mut ids: Vec<String> = c.lines.iter().map(|i| beats[lines[*i].beat].id.clone()).collect();
    ids.dedup();
    ids
}

fn around_text(t: &Take, word: usize, after: bool) -> String {
    let range = if after { word + 1..(word + 11).min(t.words.len()) } else { word.saturating_sub(10)..word };
    t.text(&range.collect::<Vec<_>>())
}

fn reason(c: &Clip, span: (usize, usize), lines: &[Line], options: &[Vec<Found>], picks: &[Option<usize>], takes: &[Take]) -> String {
    let own = |i: usize| &options[i][picks[i].unwrap()];
    let total: f64 = c.lines.iter().map(|i| lines[*i].words.len() as f64).sum();
    let share = c.lines.iter().map(|i| own(*i).match_ * lines[*i].words.len() as f64).sum::<f64>() / total;
    // 99.6% is not all of it.
    let found = |take: usize, share: f64, of: &str, extra: usize| format!("{}: word match {}%{of}{}", takes[take].id, (share * 100. + 1e-6).floor(), if extra > 0 { format!(", with {extra} extra word(s)") } else { String::new() });
    let mut parts = vec![found(c.take, share, "", c.lines.iter().map(|i| own(*i).extra).sum())];
    // The best rival on the first line.
    let i = c.lines[0];
    if let Some(o) = options[i].iter().filter(|o| o.take != c.take).max_by(|a, b| a.score.total_cmp(&b.score)) {
        parts.push(found(o.take, o.match_, if c.lines.len() == 1 { " for this line" } else { " for the first line" }, o.extra));
        if o.match_ + 0.005 >= own(i).match_ && o.extra <= own(i).extra {
            let rated = takes[o.take].rating.is_some() && takes[o.take].rating < takes[c.take].rating;
            parts.push(if rated { format!("{} is rated higher", takes[c.take].id) } else { "Listen to both".into() });
        }
    }
    // What plays before, between and after the lines.
    let (starts, ends) = (c.lines.iter().map(|i| own(*i).first), c.lines.iter().map(|i| own(*i).last + 1));
    let rest: Vec<String> = [span.0].into_iter().chain(ends).zip(starts.chain([span.1 + 1])).filter(|(a, b)| a < b).map(|(a, b)| format!("\u{201c}{}\u{201d}", takes[c.take].text(&(a..b).collect::<Vec<_>>()))).collect();
    if !rest.is_empty() {
        parts.push(format!("Also in this clip: {}", rest.join(", ")));
    }
    parts.join(". ") + "."
}

/// A line of action cannot be matched to words. The notes on the takes are the only clue.
fn picture(beat: &Beat, takes: &[Take], at: i64, rate: Rate) -> Value {
    let keys = |s: &str| -> Vec<String> { text::words(s).iter().filter(|w| !text::small(w)).map(|w| stem(w)).collect() };
    let want = keys(&beat.text);
    let mut fits: Vec<(usize, f64)> = takes.iter().enumerate().filter_map(|(i, t)| {
        let have = keys(&t.note);
        let shared = have.iter().filter(|w| want.contains(w)).count();
        (shared >= 2 || shared == 1 && have.len() <= 2).then(|| (i, shared as f64 / have.len() as f64))
    }).collect();
    fits.sort_by(|a, b| b.1.total_cmp(&a.1));
    let reason = if fits.is_empty() { "This is a picture, not a line. No matching note was found on a take." } else { "This is a picture, not a line. These takes have notes with some of its words. Check them by eye." };
    json!({"beat": beat.id, "scene": beat.scene, "speaker": null, "text": beat.text, "kind": "picture", "at": fine(rate.time(at)), "estimated_seconds": null, "reason": reason,
        "suggestions": fits.iter().take(6).map(|(i, s)| json!({"take": takes[*i].id, "source": takes[*i].file, "in": 0., "out": takes[*i].duration, "match": round(*s), "note": takes[*i].note})).collect::<Vec<_>>()})
}

/// Speech that is not in the assembly, so nothing disappears without being listed.
fn leftovers(t: &Take, used: &[(usize, usize)]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    let mut close = |run: &mut Option<(usize, usize)>| {
        if let Some((a, b)) = run.take() {
            let all: Vec<usize> = (a..=b).collect();
            out.push(json!({"take": t.id, "source": t.file, "in": fine(t.words[a].start), "out": fine(t.words[b].end), "text": t.text(&all)}));
        }
    };
    let mut taken = vec![false; t.words.len()];
    used.iter().for_each(|(a, b)| taken[*a..=*b].fill(true));
    for (i, taken) in taken.into_iter().enumerate() {
        if taken || run.is_some_and(|r| t.words[i].start - t.words[r.1].end > 2.) {
            close(&mut run);
        }
        if !taken {
            run = Some((run.map_or(i, |r| r.0), i));
        }
    }
    close(&mut run);
    out
}
