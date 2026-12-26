//! Titles on screen against the titles and names in the script.
use crate::{edit::{Edit, Title}, evidence::{moment, Flag, Outcome, Sure}, script::{self, Script}, words::{letters, one_form, steps}};
use serde_json::json;

/// Lower case words with their marks kept off. Numbers stay as written.
fn parts(s: &str) -> Vec<String> {
    one_form(s).split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}'))).flat_map(|w| {
        let w = w.to_lowercase().replace('\u{2019}', "'");
        letters(w.trim_matches('\''))
    }).filter(|w| !w.is_empty()).collect()
}
fn number(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_digit())
}
/// One slip of the finger, or two in a long word. "Day 2" is not a slip of "Day 1".
fn slip(a: &str, b: &str) -> bool {
    let (n, m) = (a.chars().count(), b.chars().count());
    let long = n.max(m);
    if a == b || number(a) || number(b) || long < 4 { return false }
    let ending = |x: &str, y: &str| x.strip_prefix(y).is_some_and(|r| matches!(r, "s" | "'s" | "es" | "ed" | "d" | "ing" | "ly"));
    !ending(a, b) && !ending(b, a) && steps(a, b) <= if long >= 8 { 2 } else { 1 }
}

enum Step { Same, Slip(usize, usize), Other(Option<usize>, Option<usize>) }

/// Word by word, the cheapest way from one title to the other.
fn align(a: &[String], b: &[String]) -> Vec<Step> {
    let w = b.len() + 1;
    let cost = |i: usize, j: usize| if a[i] == b[j] { 0. } else if slip(&a[i], &b[j]) { 0.3 } else { 1.2 };
    let mut t = vec![0f64; (a.len() + 1) * w];
    for (j, v) in t.iter_mut().enumerate().take(w) { *v = j as f64 }
    for i in 1..=a.len() {
        t[i * w] = i as f64;
        for j in 1..w { t[i * w + j] = (t[(i - 1) * w + j] + 1.).min(t[i * w + j - 1] + 1.).min(t[(i - 1) * w + j - 1] + cost(i - 1, j - 1)) }
    }
    let (mut i, mut j, mut out) = (a.len(), b.len(), Vec::new());
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && (t[i * w + j] - t[(i - 1) * w + j - 1] - cost(i - 1, j - 1)).abs() < 1e-9 {
            (i, j) = (i - 1, j - 1);
            out.push(if a[i] == b[j] { Step::Same } else if slip(&a[i], &b[j]) { Step::Slip(i, j) } else { Step::Other(Some(i), Some(j)) });
        } else if i > 0 && (t[i * w + j] - t[(i - 1) * w + j] - 1.).abs() < 1e-9 {
            i -= 1;
            out.push(Step::Other(Some(i), None));
        } else {
            j -= 1;
            out.push(Step::Other(None, Some(j)));
        }
    }
    out.reverse();
    out
}

/// Which pieces, each used once and whole, say exactly these words one after another.
fn made_of(words: &[String], pieces: &[(usize, &[String])], used: &mut Vec<usize>) -> bool {
    if words.is_empty() { return !used.is_empty() }
    for (i, p) in pieces {
        if p.is_empty() || used.contains(i) || !words.starts_with(p) { continue }
        used.push(*i);
        if made_of(&words[p.len()..], pieces, used) { return true }
        used.pop();
    }
    false
}

/// How one title on screen, or several that belong together, compares with one card.
struct Pair {
    card: usize,
    titles: Vec<usize>,
    words: Vec<String>,
    share: f64,
    steps: Vec<Step>,
}

fn pair(card: usize, titles: Vec<usize>, words: Vec<String>, wanted: &[String]) -> Pair {
    let steps = align(&words, wanted);
    let same = steps.iter().map(|s| match s { Step::Same => 1., Step::Slip(..) => 0.9, _ => 0. }).sum::<f64>();
    let share = if swapped(&words, wanted) { 0.95 } else { same / words.len().max(wanted.len()).max(1) as f64 };
    Pair { card, titles, words, share, steps }
}

/// Every title of a group says something of the card. Otherwise it is a neighbor, not a part of it.
fn all_take_part(steps: &[Step], sizes: &[usize]) -> bool {
    let hits: Vec<bool> = steps.iter().filter_map(|s| match s { Step::Same | Step::Slip(..) => Some(true), Step::Other(Some(_), _) => Some(false), Step::Other(None, _) => None }).collect();
    let mut at = 0;
    sizes.iter().all(|n| { at += n; hits[at - n..at].iter().filter(|h| **h).count() * 2 > *n })
}

/// The same words in another order.
fn swapped(a: &[String], b: &[String]) -> bool {
    let sorted = |v: &[String]| { let mut v = v.to_vec(); v.sort(); v };
    a != b && sorted(a) == sorted(b)
}

pub fn check(script: &Script, edit: &Edit, flags: &mut Vec<Flag>) -> Outcome {
    if !edit.knows_titles {
        return Outcome::Not("Nobody said which titles this video has. Titles are read from the edit, not from the picture.".into());
    }
    if script.titles.is_empty() && script.names.is_empty() {
        return Outcome::Not("The script has no titles and no names.".into());
    }
    let wanted: Vec<Vec<String>> = script.titles.iter().map(|t| parts(&t.text)).collect();
    let shown: Vec<Vec<String>> = edit.titles.iter().map(|t| parts(&t.text)).collect();
    let mut found = vec![false; wanted.len()];
    let mut settled = vec![false; shown.len()];
    let quote = |i: usize| json!({"line": script.titles[i].line, "scene": script.titles[i].scene.map(|s| script.scenes[s].number.clone()), "text": script.titles[i].text});
    for (k, words) in shown.iter().enumerate() {
        for i in (0..wanted.len()).filter(|i| wanted[*i] == *words && !words.is_empty()) {
            found[i] = true;
            settled[k] = true;
        }
    }
    let near = |a: usize, b: usize| edit.titles[a].from < edit.titles[b].to + 1.5 && edit.titles[a].to > edit.titles[b].from - 1.5;
    // One card of the script can be several titles on screen, and one title can hold several cards.
    for i in 0..wanted.len() {
        for k in 0..shown.len() {
            if found[i] { break }
            let pieces: Vec<(usize, &[String])> = (0..shown.len()).filter(|n| near(*n, k)).map(|n| (n, shown[n].as_slice())).collect();
            let mut used = Vec::new();
            if made_of(&wanted[i], &pieces, &mut used) {
                found[i] = true;
                used.into_iter().for_each(|n| settled[n] = true);
            }
        }
    }
    let every: Vec<(usize, &[String])> = wanted.iter().enumerate().map(|(i, w)| (i, w.as_slice())).collect();
    for k in 0..shown.len() {
        let mut used = Vec::new();
        if !settled[k] && made_of(&shown[k], &every, &mut used) {
            settled[k] = true;
            used.into_iter().for_each(|i| found[i] = true);
        }
    }
    let mut unasked = Vec::new();
    for k in 0..shown.len() {
        let title = &edit.titles[k];
        if settled[k] {
            misplaced(script, edit, title, &wanted, &shown[k], flags);
            continue;
        }
        // Alone, or together with the titles right after it.
        let mut best: Option<Pair> = None;
        let (mut group, mut all) = (vec![], vec![]);
        for n in (k..shown.len()).filter(|n| !settled[*n]).take(3).take_while(|n| near(*n, k)) {
            group.push(n);
            all.extend(shown[n].iter().cloned());
            for i in (0..wanted.len()).filter(|i| !found[*i] && !wanted[*i].is_empty()) {
                let p = pair(i, group.clone(), all.clone(), &wanted[i]);
                let sizes: Vec<usize> = group.iter().map(|n| shown[*n].len()).collect();
                if group.len() > 1 && !all_take_part(&p.steps, &sizes) { continue }
                if best.as_ref().is_none_or(|b| p.share > b.share + 1e-9) { best = Some(p) }
            }
        }
        let at = (title.from + title.to) / 2.;
        if let Some(Pair { card: i, titles, words, share, steps }) = best.filter(|b| b.share >= 0.5) {
            found[i] = true;
            titles.iter().for_each(|n| settled[*n] = true);
            let shown_text = titles.iter().map(|n| edit.titles[*n].text.as_str()).collect::<Vec<_>>().join(" ");
            if swapped(&words, &wanted[i]) {
                flags.push(Flag { check: "titles", sure: Sure::Medium, message: format!("The title \u{201c}{shown_text}\u{201d} has the words of the script in another order: \u{201c}{}\u{201d}.", script.titles[i].text),
                    because: "Every word is there, but not in the same place. It may have been reworded on purpose.".into(), moments: vec![moment(at, "The title")], script: quote(i), measured: json!(null) });
                continue;
            }
            let slips: Vec<_> = steps.iter().filter_map(|s| if let Step::Slip(a, b) = s { Some((words[*a].clone(), wanted[i][*b].clone())) } else { None }).collect();
            let others: Vec<_> = steps.iter().filter_map(|s| if let Step::Other(a, b) = s { Some((a.map(|a| words[a].clone()), b.map(|b| wanted[i][b].clone()))) } else { None }).collect();
            let word = |w: &Option<String>| w.as_ref().map_or("nothing".into(), |w| format!("\u{201c}{w}\u{201d}"));
            if others.is_empty() {
                let known = slips.iter().any(|s| script.vocabulary.contains(&s.0));
                flags.push(Flag { check: "titles", sure: if known { Sure::Medium } else { Sure::High }, message: format!("The title \u{201c}{}\u{201d} is spelled differently in the script: \u{201c}{}\u{201d}.", shown_text, script.titles[i].text),
                    because: format!("{} Every other word is the same.{}", slips.iter().map(|s| format!("The title has \u{201c}{}\u{201d} and the script has \u{201c}{}\u{201d}.", s.0, s.1)).collect::<Vec<_>>().join(" "), if known { " The script also uses the title's spelling somewhere, so check which one is right." } else { " The script could be the one that is wrong." }),
                    moments: vec![moment(at, "The title")], script: quote(i), measured: json!({"differs": slips}) });
            } else {
                // Words around a whole card are often added on purpose. The same word twice in a row is not.
                let twice = |v: &[String]| v.windows(2).filter(|w| w[0] == w[1]).count();
                let added = words.windows(wanted[i].len()).any(|w| w == wanted[i]);
                let sure = if twice(&words) > twice(&wanted[i]) || (share >= 0.6 && others.len() == 1 && !added) { Sure::Medium } else { Sure::Low };
                flags.push(Flag { check: "titles", sure, message: format!("The title \u{201c}{}\u{201d} does not agree with the script: \u{201c}{}\u{201d}.", shown_text, script.titles[i].text),
                    because: format!("{} They share most of their words, so they are probably the same card. It may have been reworded on purpose.", others.iter().map(|o| format!("The title has {} where the script has {}.", word(&o.0), word(&o.1))).collect::<Vec<_>>().join(" ")),
                    moments: vec![moment(at, "The title")], script: quote(i), measured: json!({"differs": others}) });
            }
            continue;
        }
        // Not a card of the script. Its names can still be checked.
        if !shown[k].is_empty() { unasked.push(title.text.as_str()) }
        for w in title.text.split_whitespace() {
            let clean = parts(w).join("");
            let bare = clean.strip_suffix("'s").unwrap_or(&clean);
            if !w.trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(char::is_uppercase) || bare.chars().count() < 5 || script.vocabulary.contains(&bare.replace('\'', "")) { continue }
            let near = script.names.iter().flat_map(|n| parts(n)).find(|n| n.chars().count() >= 5 && slip(bare, n));
            if let Some(name) = near {
                flags.push(Flag { check: "titles", sure: Sure::Medium, message: format!("\u{201c}{}\u{201d} in the title \u{201c}{}\u{201d} may be a misspelled name. The script has \u{201c}{name}\u{201d}.", w.trim_matches(|c: char| !c.is_alphanumeric()), title.text),
                    because: "The script never uses the title's spelling, and one name in it is nearly the same. It could be another person.".into(),
                    moments: vec![moment(at, "The title")], script: json!({"text": name}), measured: json!(null) });
                break;
            }
        }
    }
    // A script can ask for one title in several places. That is one title, and a flag about its spelling covers it.
    let covered = |i: usize| (0..wanted.len()).any(|j| j != i && wanted[j] == wanted[i] && (found[j] || j < i));
    for i in (0..wanted.len()).filter(|i| !found[*i] && !wanted[*i].is_empty() && !covered(*i)) {
        // Where the scene plays, when that is known.
        let home = script.titles[i].scene.and_then(|s| edit.shots.iter().find(|x| script::find(&script.scenes, &x.label.scene) == Some(s)));
        flags.push(Flag { check: "titles", sure: if edit.titles.is_empty() { Sure::Medium } else { Sure::High }, message: format!("The script asks for the title \u{201c}{}\u{201d}, and no title in the edit says it.", script.titles[i].text),
            because: "Every title clip in the edit was read. Text that is part of the footage itself was not.".into(),
            moments: home.map(|s| moment(s.from + 0.1, "The start of the scene it belongs to")).into_iter().collect(), script: quote(i), measured: json!(null) });
    }
    let note = (!unasked.is_empty() && !script.titles.is_empty()).then(|| format!("{} not in the script: {}{}.", crate::plural(unasked.len(), "title") + if unasked.len() == 1 { " is" } else { " are" },
        unasked.iter().take(6).map(|t| format!("\u{201c}{t}\u{201d}")).collect::<Vec<_>>().join(", "), if unasked.len() > 6 { " and more" } else { "" }));
    Outcome::Checked { count: edit.titles.len().max(script.titles.len()), note }
}

/// The right words over the wrong scene.
fn misplaced(script: &Script, edit: &Edit, title: &Title, wanted: &[Vec<String>], words: &[String], flags: &mut Vec<Flag>) {
    let homes: Vec<usize> = (0..wanted.len()).filter(|i| wanted[*i] == words).collect();
    let [i] = homes[..] else { return };
    let Some(home) = script.titles[i].scene else { return };
    // A title often starts over the end of the shot before, or stays into the next one.
    let around: Vec<Option<usize>> = edit.shots.iter().filter(|s| s.from < title.to + 3. && s.to > title.from - 3.).map(|s| script::find(&script.scenes, &s.label.scene)).collect();
    if around.is_empty() || around.iter().any(|s| s.is_none() || *s == Some(home)) || !edit.shots.iter().any(|s| script::find(&script.scenes, &s.label.scene) == Some(home)) { return }
    let at = (title.from + title.to) / 2.;
    flags.push(Flag { check: "titles", sure: Sure::Medium, message: format!("The title \u{201c}{}\u{201d} belongs to {} in the script but plays over {}.", title.text, script.scenes[home].name(), script.scenes[around[0].unwrap()].name()),
        because: "This rests on the scene names given to the clips.".into(), moments: vec![moment(at, "The title where it plays")],
        script: json!({"line": script.titles[i].line, "scene": script.scenes[home].number, "text": script.titles[i].text}), measured: json!(null) });
}
