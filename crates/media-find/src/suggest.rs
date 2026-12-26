//! Suggest supporting shots for spoken lines. The words of a line are searched as they are.
//! Nothing here understands the story, so every suggestion says what it matched.
use crate::{
    index::Open,
    media_file, number, rights, round,
    score::{self, bar, label},
    search::{clips, inside, names, scan, timecode, up, Hit},
    store::{self, yes, Wanted},
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Instant,
};

/// Words that carry no picture of their own, with the usual sayings of a video.
const EMPTY: &str = " a an the this that these those some any every each all both no not my your his her its our their i you he she it we they me him us them \
and or but so if then than because as when while where why how what who which whose there here just very really quite also too even still again ever never always \
is are was were be been being am do does did done have has had having will would can could should may might must shall get gets got getting go goes went going gone \
make makes made making take takes took taking come comes came coming put say says said tell told talk talking know knew think thought want wanted like liked love loved \
need needed let lets see saw look looked looking show showed showing use used try tried feel felt keep kept give gave find found start started end ended happen happened \
of to in on at by for from with without into onto over under about after before between during through up down out off away around back along near across behind \
um uh yeah yes okay ok oh well anyway actually basically maybe kind sort lot lots bit thing things stuff something anything everything nothing someone everyone anyone \
one two three first second next last other another more most much many few less least own same such only now today yesterday tomorrow time times day days week weeks \
month months year years moment minute minutes hour hours way ways part place point part fact idea reason question answer problem \
good great nice bad best better worst big small new old long short little right wrong sure real whole different important easy hard amazing awesome crazy cool \
video videos channel subscribe comment comments below link description guys everybody folks episode viewers watching watch hello hi hey thanks thank please welcome ";

/// Small words that may join two halves of one picture, as in "boat on the sea".
const JOINING: &str = " of in on at by with under over near the a an and into through behind ";

/// A lone word is often about something else, so it has to match more clearly.
const LONE_WORD: f32 = 0.7;

fn listed(list: &str, word: &str) -> bool {
    list.contains(&format!(" {word} "))
}

/// The parts of a line that could be pictures, and the line itself.
fn phrases(line: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut add = |words: &[&str]| {
        let text = words.join(" ").to_lowercase();
        if !words.is_empty() && !found.contains(&text) {
            found.push(text);
        }
    };
    let full = |w: &str| w.chars().filter(|c| c.is_alphabetic()).count() > 2 && !listed(EMPTY, &w.to_lowercase().replace('\u{2019}', "'"))
        && !w.contains(['\'', '\u{2019}']);
    for part in line.split(['.', ',', '!', '?', ';', ':', '\n', '"', '\u{201c}', '\u{201d}', '(', ')', '\u{2014}']) {
        let words: Vec<&str> = part.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty()).collect();
        // Runs of full words, then neighboring runs that only small words keep apart.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for i in (0..words.len()).filter(|i| full(words[*i])) {
            match runs.last_mut().filter(|r| r.1 == i) {
                Some(run) => run.1 = i + 1,
                None => runs.push((i, i + 1)),
            }
        }
        for run in &runs {
            add(&words[run.0..run.1.min(run.0 + 6)]);
        }
        for pair in runs.windows(2) {
            let joined = words[pair[0].1..pair[1].0].iter().all(|w| listed(JOINING, &w.to_lowercase()));
            if joined && pair[1].1 - pair[0].0 <= 9 {
                add(&words[pair[0].0..pair[1].1]);
            }
        }
        if !runs.is_empty() && words.len() <= 20 {
            add(&words);
        }
    }
    found
}

struct Line {
    text: String,
    start: f64,
    end: f64,
}

/// Lines given directly, or the segments of a transcript with the recording they came from.
fn lines(config: &Value) -> Result<(Vec<Line>, Option<String>)> {
    let bad = "Each line needs its text, start and end";
    let (list, source) = match (&config["lines"], &config["transcript"]) {
        (Value::Null, Value::Null) => return Err("Choose a transcript or give the spoken lines".into()),
        (Value::Null, file) => {
            let unread = "This transcript cannot be read";
            let v: Value = serde_json::from_slice(&std::fs::read(media_file(file)?).map_err(|_| unread)?).map_err(|_| unread)?;
            (v["segments"].clone(), v["source"].as_str().filter(|s| !s.is_empty()).map(|s| store::key(Path::new(s))))
        }
        (list, Value::Null) => (list.clone(), None),
        _ => return Err("Give a transcript or lines, not both".into()),
    };
    let list = list.as_array().ok_or(bad)?.iter().map(|l| {
        let line = Line { text: l["text"].as_str()?.trim().into(), start: l["start"].as_f64()?, end: l["end"].as_f64()? };
        (line.start >= 0. && line.end >= line.start).then_some(line)
    }).collect::<Option<Vec<_>>>().ok_or(bad)?;
    if list.len() > 20_000 {
        return Err("This is too many lines at once. Use part of the transcript.".into());
    }
    Ok((list, source))
}

/// Where to cut: around the matching picture, as long as the line, inside one shot.
fn cut(hit: &Hit, line: &Line) -> (f64, f64) {
    let (from, to) = (hit.frame.start, hit.frame.end);
    let length = (line.end - line.start).clamp(2., 12.).min(to - from);
    // Not clamp: rounding can put the last possible start a hair before the first.
    let start = (hit.frame.time - length / 2.).min(to - length).max(from);
    inside(start, (start + length).min(to))
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    run(output, config, &|c| Ok(Box::new(crate::model::Clip::new(c)?)))
}

pub fn run(output: &Path, config: &Value, open: &Open) -> Result<Value> {
    let begun = Instant::now();
    store::only(config, &["index", "transcript", "lines", "per_line", "strictness", "exclude", "only_allowed", "avoid_repeats", "shortest", "threads", "model_folder"])?;
    let (lines, source) = lines(config)?;
    let per_line = number(config, "per_line", 3., 1., 20.)? as usize;
    let shortest = number(config, "shortest", 1., 0., 60.)?;
    let threads = number(config, "threads", 4., 1., 64.)? as usize;
    let (only_allowed, avoid_repeats) = (yes(config, "only_allowed", false)?, yes(config, "avoid_repeats", true)?);
    let bar = bar(config)?;
    let mut exclude: Vec<String> = store::paths(config, "exclude")?.iter().map(|p| store::key(p)).collect();
    exclude.extend(source);
    let db = store::open(output, config, false, &[])?;
    let model = open(config)?;
    let (mut clips, other) = clips(&db, &score::name(model.as_ref()))?;

    // Footage that may not be used is gone before anything is ranked.
    let rules = rights::Rules::load(&db)?;
    let own: HashSet<String> = clips.iter().filter(|c| exclude.iter().any(|e| store::holds(e, &c.key))).map(|c| c.hash.clone()).collect();
    clips.retain(|c| !own.contains(&c.hash));
    let before = clips.len();
    clips.retain(|c| match rules.of(c).allowed {
        Some(allowed) => allowed,
        None => !only_allowed,
    });
    let refused = before - clips.len();
    let before = clips.len();
    clips.retain(|c| c.current());
    let stale = before - clips.len();
    // Identical copies count as one clip. An allowed one is the better choice.
    clips.sort_by_key(|c| (rules.of(c).allowed != Some(true), c.rough, c.id));
    let mut contents = HashSet::new();
    clips.retain(|c| contents.insert(c.hash.clone()));

    let mut reader = model.reader()?;
    let (mut known, mut wanted) = (HashMap::<String, usize>::new(), Vec::new());
    let mut asked = Vec::new();
    for line in &lines {
        let list = if clips.is_empty() { vec![] } else { phrases(&line.text) };
        for p in &list {
            if !known.contains_key(p) {
                known.insert(p.clone(), wanted.len());
                wanted.push(Wanted::new(reader.read(p)?));
            }
        }
        asked.push(list);
    }
    let index = PathBuf::from(db.path().unwrap_or_default());
    let mut most = vec![per_line * 8 + 40; wanted.len()];
    let mut hits = scan(&index, &clips, &wanted, per_line * 8 + 40, threads)?;

    let least = |phrase: &str| if phrase.contains(' ') { bar } else { bar + LONE_WORD };
    let shot = |h: &Hit| (h.clip, h.frame.start.to_bits());
    let mut used = HashSet::new();
    let mut total = 0;
    let mut results = Vec::new();
    for (line, asked) in lines.iter().zip(&asked) {
        let best = loop {
            let mut best = HashMap::<_, (Hit, &str)>::new();
            for phrase in asked {
                for hit in hits[known[phrase]].iter().take_while(|h| h.strength >= least(phrase)) {
                    let still = crate::index::is_picture(Path::new(&clips[hit.clip].path));
                    if !still && hit.frame.end - hit.frame.start < shortest || avoid_repeats && used.contains(&shot(hit)) {
                        continue;
                    }
                    let old = best.entry(shot(hit)).or_insert((*hit, phrase));
                    if hit.strength > old.0.strength {
                        *old = (*hit, phrase);
                    }
                }
            }
            let mut best: Vec<_> = best.into_values().collect();
            best.sort_by(|a, b| b.0.strength.total_cmp(&a.0.strength).then(shot(&a.0).cmp(&shot(&b.0))));
            best.truncate(per_line);
            // Earlier lines may have used up the shots kept for a phrase. Then keep more of them,
            // if one that was left out could still be better than what this line has.
            let enough = if best.len() == per_line { best[per_line - 1].0.strength } else { f32::MIN };
            let short = asked.iter().map(|p| (known[p], least(p)))
                .find(|(i, least)| hits[*i].len() == most[*i] && hits[*i].last().is_some_and(|h| h.strength >= *least && h.strength > enough));
            let Some((i, _)) = short else { break best };
            most[i] = (most[i] * 2).max((used.len() + per_line) * 2);
            hits[i] = scan(&index, &clips, &wanted[i..=i], most[i], threads)?.pop().unwrap_or_default();
        };
        total += best.len();
        let list: Vec<Value> = best.iter().map(|(hit, phrase)| {
            used.insert(shot(hit));
            let clip = &clips[hit.clip];
            let permission = rules.of(clip);
            let still = crate::index::is_picture(Path::new(&clip.path));
            let (from, to) = cut(hit, line);
            let cut = if still { json!(null) } else { json!({"in": from, "out": to, "in_timecode": timecode(from), "out_timecode": timecode(to), "exact": !clip.rough}) };
            json!({"file": clip.path, "still": still, "use": cut, "covers_line": still || to - from >= line.end - line.start - 0.003,
                "time": up(hit.frame.time), "timecode": timecode(up(hit.frame.time)), "frame": hit.frame.number, "match": label(hit.strength),
                "strength": (hit.strength * 100.).round() as f64 / 100., "matched_words": phrase,
                "reason": format!("Looks like \u{201c}{phrase}\u{201d} from this line."),
                "permission": permission.name(), "permission_note": permission.note})
        }).collect();
        let mut facts = names(&line.text);
        facts.extend(line.text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| w.contains(|c: char| c.is_ascii_digit())).map(str::to_owned));
        let check = (!list.is_empty() && !facts.is_empty()).then(|| format!("This line mentions {}. The shots only look similar. Check that they show the right one.", facts.join(", ")));
        results.push(json!({"start": line.start, "end": line.end, "text": line.text, "suggestions": list, "check": check}));
    }
    let mut notes = vec!["Suggestions match how a shot looks, not what it proves. Check each one before you use it.".to_string()];
    if refused > 0 {
        notes.push(format!("{refused} clips were left out because they are not allowed{}.", if only_allowed { " or not confirmed" } else { "" }));
    }
    if stale > 0 {
        notes.push(format!("{stale} clips have changed or moved. Index the footage again to include them."));
    }
    if other > 0 {
        notes.push(format!("{other} clips were indexed with a different picture model. Index them again."));
    }
    let message = if total == 0 { "No footage clearly fits these lines.".into() } else {
        format!("Suggested {total} shots for {} of {} lines.", results.iter().filter(|r| r["suggestions"][0].is_object()).count(), lines.len())
    };
    Ok(json!({"preset": "find-suggest", "message": message, "lines": results, "notes": notes, "searched_clips": clips.len(), "refused_clips": refused,
        "searched_phrases": wanted.len(), "seconds": round(begun.elapsed().as_secs_f64()), "review_required": true}))
}

#[cfg(test)]
mod tests {
    use super::phrases;

    #[test]
    fn keeps_the_words_that_could_be_pictures() {
        assert_eq!(phrases("So yeah, let me know in the comments below!"), Vec::<String>::new());
        assert_eq!(phrases("We took the sailboat out on the sea."), ["sailboat", "sea", "we took the sailboat out on the sea"]);
        assert_eq!(phrases("I love a hot pizza with cheese"), ["hot pizza", "cheese", "hot pizza with cheese", "i love a hot pizza with cheese"]);
    }
}
