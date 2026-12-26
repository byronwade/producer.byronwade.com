//! A string-out: everything a search finds, end to end. The draft is only a list to read. A person decides on every
//! range, and only then is there a timeline.
use crate::{local_path, number, query::{ask, Index, ASK}, read::*, round, search::{asked, clock, show}, store::{self, all, only, sql}, text::possible_dates, Result};
use rusqlite::params;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

const FORMAT: &str = "logiccut-stringout/1";
/// How far away, in seconds, the same person's words may be for a range to be made long enough to hold them.
const REACH: f64 = 30.;

#[derive(Clone)]
struct Line {
    no: i64,
    id: String,
    voice: i64,
    text: String,
    unsure: bool,
    /// Where it is not a whole sentence, or nobody can tell.
    mid_start: bool,
    mid_end: bool,
    no_stops: bool,
    words: Vec<Word>,
}

struct Range {
    source: i64,
    lines: Vec<Line>,
}

const LINES: &str = "SELECT no,id,voice,text,extra,words FROM items";

fn line(r: &rusqlite::Row) -> rusqlite::Result<Line> {
    let text: String = r.get(3)?;
    let words = unpack(&text, &r.get::<_, Vec<u8>>(5)?);
    let extra: Value = r.get::<_, Option<String>>(4)?.and_then(|e| serde_json::from_str(&e).ok()).unwrap_or_default();
    let is = |k: &str| extra[k] == true;
    Ok(Line { no: r.get(0)?, id: r.get(1)?, voice: r.get(2)?, unsure: is("voice_unsure"), mid_start: is("mid_start"), mid_end: is("mid_end"), no_stops: is("no_stops"), text, words })
}

fn seconds(ms: u32) -> f64 {
    f64::from(ms) / 1000.
}

fn ending(words: &[Word]) -> u32 {
    words.iter().map(|w| w.end).max().unwrap_or(0)
}

impl Line {
    fn start(&self) -> f64 {
        seconds(self.words[0].start)
    }

    fn stop(&self) -> f64 {
        seconds(ending(&self.words))
    }
}

/// The same person's lines just before and just after, past anything that others say.
fn neighbors(index: &Index, r: &Range) -> Result<[Option<Line>; 2]> {
    let unit = unit(index, r.source)?;
    let (first, last) = (&r.lines[0], &r.lines[r.lines.len() - 1]);
    let near = |compare: &str, order: &str, l: &Line| all(index.db, &format!("{LINES} WHERE unit=?1 AND start{compare}?2 AND (?3=0 OR voice=?3) ORDER BY start {order} LIMIT 1"), params![unit, l.start(), l.voice], line).map(|mut l| l.pop());
    Ok([near("<", "DESC", first)?, near(">", "ASC", last)?])
}

fn unit(index: &Index, source: i64) -> Result<String> {
    Ok(format!("speech:{}", index.sources.get(&source).ok_or("A recording of this string-out is no longer in the index")?.id))
}

/// The lines with only the words that are whole between two moments.
fn trim(lines: &[Line], from: f64, to: f64) -> Vec<Line> {
    lines.iter().filter_map(|l| {
        let is = |w: &Word| seconds(w.start) >= from - 0.001 && seconds(w.end) <= to + 0.001;
        let (a, b) = (l.words.iter().position(is)?, l.words.iter().rposition(is)? + 1);
        let words = l.words[a..b].to_vec();
        Some(Line {
            text: words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
            mid_start: if a > 0 { !l.no_stops && !ends(&l.words[a - 1].text) } else { l.mid_start },
            mid_end: if b < l.words.len() { !l.no_stops && !ends(&l.words[b - 1].text) } else { l.mid_end },
            words, ..l.clone()
        })
    }).collect()
}

/// The range with what a person needs to judge it. `cut` is where a person cut it. Without it there are handles,
/// which never reach into another word.
fn describe(index: &Index, r: &Range, handles: f64, cut: Option<(f64, f64)>) -> Result<Value> {
    let source = index.sources.get(&r.source).ok_or("A recording of this string-out is no longer in the index")?;
    let unit = unit(index, r.source)?;
    let (first, last) = (&r.lines[0], &r.lines[r.lines.len() - 1]);
    let own = |l: &Line| r.lines.iter().any(|x| x.no == l.no);
    let words: Vec<&Word> = r.lines.iter().flat_map(|l| &l.words).collect();
    let (start, end) = (words[0].start, words.iter().map(|w| w.end).max().unwrap());
    let mut earlier = all(index.db, &format!("{LINES} WHERE unit=? AND start<? ORDER BY start DESC LIMIT 8"), params![unit, seconds(start)], line)?;
    earlier.retain(|l| !own(l));
    let after = all(index.db, &format!("{LINES} WHERE unit=? AND start>? AND stop>? ORDER BY start LIMIT 4"), params![unit, last.start(), seconds(end)], line)?.into_iter().find(|l| !own(l));
    // Half of the silence at most, so the next range over can have the other half.
    let free = |gap: u32| (f64::from(gap) / 2000.).min(handles);
    let head = earlier.iter().map(|l| ending(&l.words)).max().map_or(handles, |e| free(start.saturating_sub(e)));
    let tail = after.as_ref().map_or(handles, |a| free(a.words[0].start.saturating_sub(end)));
    let (from, to) = cut.unwrap_or_else(|| ((seconds(start) - head).max(0.), (seconds(end) + tail).min(source.seconds.unwrap_or(f64::MAX)).max(seconds(end))));
    let (from, to) = (round(from), round(to));
    let before = earlier.into_iter().next();
    let [mine_before, mine_after] = neighbors(index, r)?;
    let widest = (
        mine_before.as_ref().filter(|l| seconds(start) - l.stop() <= REACH).map_or(from, |l| l.start().min(from)),
        mine_after.as_ref().filter(|l| l.start() - seconds(end) <= REACH).map_or(to, |l| l.stop().max(to)),
    );
    let text = r.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");

    // Everything else that the clip plays, in its place and between brackets.
    let mut others = all(index.db, &format!("{LINES} WHERE unit=? AND start>? AND start<? AND stop>? ORDER BY start"), params![unit, from - 600., to, from], line)?;
    others.retain(|l| !own(l));
    for l in &mut others { l.words.retain(|w| seconds(w.start) < to && seconds(w.end) > from) }
    others.retain(|l| !l.words.is_empty());
    let mut every: Vec<(u32, bool, &str)> = words.iter().map(|w| (w.start, true, w.text.as_str())).chain(others.iter().flat_map(|l| &l.words).map(|w| (w.start, false, w.text.as_str()))).collect();
    every.sort_by_key(|w| w.0);
    let heard = (!others.is_empty()).then(|| every.chunk_by(|a, b| a.1 == b.1).map(|c| {
        let said = c.iter().map(|w| w.2).collect::<Vec<_>>().join(" ");
        if c[0].1 { said } else { format!("[{said}]") }
    }).collect::<Vec<_>>().join(" "));

    let mut doubts = Vec::new();
    if first.mid_start { doubts.push("This starts in the middle of a sentence".to_string()) }
    if last.mid_end { doubts.push("This ends in the middle of a sentence".into()) }
    if first.no_stops { doubts.push("This transcript has no full stops, so Studio cannot tell where a sentence starts or ends. Check both ends".into()) }
    if let Some(h) = &heard {
        doubts.push(if others.iter().any(|l| l.voice == 0) { format!("Other words are heard in this, and nobody has said whose they are: {h}") } else { format!("Someone else is heard in this, and the words may be mixed up between them: {h}") });
    }
    if r.lines.iter().any(|l| l.unsure) { doubts.push("Check who is speaking".into()) }
    if r.lines.iter().any(|l| l.voice != first.voice) { doubts.push("Part of this may be someone else. Check who is speaking all the way through".into()) }
    if first.voice == 0 { doubts.push("Nobody has said who is speaking".into()) }
    else if index.voices.get(&first.voice).is_some_and(|v| v.1.is_none()) { doubts.push("This voice has no name yet".into()) }
    if words[0].doubt || words[words.len() - 1].doubt { doubts.push("The first or last word may be cut. Its time is uncertain".into()) }
    if index.noisy(r.source, seconds(start), seconds(end)) { doubts.push("It is noisy here. Check the words".into()) }
    if source.kind.is_none() { doubts.push(format!("Studio does not know whether {} has a picture", source.name)) }
    let date = source.date();
    if date.is_null() { doubts.push("The day is not known".into()) }
    else if date["sure"] == false { doubts.push(format!("Check the day. It comes from {}", date["from"].as_str().unwrap_or_default())) }
    let dates = possible_dates(&text);
    let near: Vec<String> = [&before, &after].into_iter().flatten().flat_map(|l| possible_dates(&l.text)).collect();
    if !dates.is_empty() { doubts.push(format!("This may mention a date: {}. It is quoted, not verified", dates.join(", "))) }
    let quote = |l: Option<Line>| l.map(|l| json!({"line": l.id, "text": l.text, "speaker": index.speaker(l.voice)}));
    Ok(json!({"in": from, "out": to, "seconds": round(to - from), "clock": clock(from), "text": text, "heard": heard, "speaker": index.speaker(first.voice),
        "recording": {"id": source.id, "name": source.name, "file": source.path}, "date": date, "possible_dates": dates, "possible_dates_nearby": near, "before": quote(before), "after": quote(after),
        "same_speaker_before": quote(mine_before), "same_speaker_after": quote(mine_after), "widest": {"in": round(widest.0), "out": round(widest.1)},
        "in_edit": index.places(LINE, r.source, seconds(start), seconds(end))?, "lines": r.lines.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), "doubts": doubts}))
}

pub fn draft(output: &Path, config: &Value) -> Result<Value> {
    only(config, "A string-out", &[&ASK[..], &["index", "limit", "handles", "join"]].concat())?;
    let limit = number(config, "limit", 200., 1., 2000.)? as usize;
    let handles = number(config, "handles", 0.2, 0., 5.)?;
    let join = number(config, "join", 1., 0., 10.)?;
    let (mut db, _) = store::open(output, config, false)?;
    let t = store::begin(&mut db, false)?;
    let index = Index::load(&t)?;
    let answer = ask(&index, config, Some(&[LINE]), false)?;
    let listen = answer.listen(&index);
    let mut warnings = answer.warnings;
    let mut ranges: Vec<Range> = Vec::new();
    // What matched, by line. It is worked out for each line before lines are joined.
    let mut matched: HashMap<i64, Value> = HashMap::new();
    // The range that each line went into.
    let mut held: HashMap<i64, usize> = HashMap::new();
    for s in answer.found.iter().take(limit) {
        let mut lines = vec![all(&t, &format!("{LINES} WHERE no=?"), [s.no], line)?.pop().ok_or("The index is damaged. Build it again.")?];
        if answer.words.is_some() {
            let hit = show(&index, s.no, answer.words.as_ref(), true)?;
            // The phrase runs into the next line, so that line belongs to the range.
            if let Some(next) = hit["matched"].as_array().into_iter().flatten().find_map(|m| m["next_line"].as_str()) {
                lines.extend(all(&t, &format!("{LINES} WHERE id=?"), [next], line)?);
            }
            matched.insert(s.no, hit["matched"].clone());
        }
        let last = ranges.last().filter(|r| answer.order == "date" && r.source == s.source).and_then(|r| r.lines.last())
            .filter(|l| l.voice == lines[0].voice && (0. ..=join).contains(&(lines[0].start() - l.stop())));
        // Nothing may lie between them, or the joined range would hold words that nobody asked for.
        let touches = match last {
            Some(l) => all(&t, "SELECT 1 FROM items WHERE unit=? AND start>? AND start<? AND stop>? LIMIT 1", params![unit(&index, s.source)?, l.start(), lines[0].start(), l.stop()], |_| Ok(()))?.is_empty(),
            None => false,
        };
        let to = match lines.iter().find_map(|l| held.get(&l.no)) {
            Some(i) => *i,
            None if touches => ranges.len() - 1,
            None => { ranges.push(Range { source: s.source, lines: vec![] }); ranges.len() - 1 }
        };
        for l in lines {
            if held.contains_key(&l.no) { continue }
            held.insert(l.no, to);
            ranges[to].lines.push(l);
        }
        ranges[to].lines.sort_by_key(|l| l.words[0].start);
    }
    let mut list = Vec::new();
    for (i, r) in ranges.iter().enumerate() {
        let mut v = describe(&index, r, handles, None)?;
        v["id"] = json!(format!("r{}", i + 1));
        let found = r.lines.iter().filter_map(|l| matched.get(&l.no)).filter_map(Value::as_array);
        // Lines that hold none of the words as they were typed.
        let loose: Vec<&str> = found.clone().filter(|m| m.iter().all(|m| m["how"] == "similar spelling")).flatten().filter_map(|m| m["word"].as_str()).collect();
        if !loose.is_empty() { v["doubts"].as_array_mut().unwrap().push(json!(format!("Found by similar spelling, which can be a different word: {}", loose.join(", ")))) }
        v["matched"] = json!(found.flatten().collect::<Vec<_>>());
        list.push(v);
    }
    let left = answer.found.len().saturating_sub(limit);
    if left > 0 { warnings.push(format!("{left} more lines match and are not in this list. Raise limit or ask for less.")) }
    if answer.undated > 0 { warnings.push(format!("{} more lines match in recordings with no day. They are not in this list.", answer.undated)) }
    let seconds: f64 = list.iter().filter_map(|r| r["seconds"].as_f64()).sum();
    Ok(json!({"preset": "stringout", "format": FORMAT, "asked": asked(config), "revision": store::revision(&t)?, "order": answer.order, "handles": handles, "review_required": true,
        "lines_matched": answer.found.len(), "lines_left_out": left, "undated_matches": answer.undated, "no_speaker_matches": answer.nobody, "similar_matches": answer.similar, "speech_with_no_words": listen, "duration": round(seconds), "ranges": list, "warnings": warnings}))
}

/// The person's answer to one range.
struct Pick {
    range: Value,
    from: f64,
    to: f64,
}

pub fn approve(output: &Path, config: &Value) -> Result<Value> {
    only(config, "Approving a string-out", &["index", "draft", "decisions", "reviewed", "fps"])?;
    if config["reviewed"] != true { return Err("A person has to read the string-out first. Send \"reviewed\": true once someone has.".into()) }
    let file = local_path(&config["draft"])?;
    let draft: Value = std::fs::read(&file).map_err(|e| media_core::plain(&file, &e)).and_then(|d| serde_json::from_slice(&d).map_err(|_| "This is not a string-out".into()))?;
    if draft["format"] != FORMAT { return Err("This is not a string-out".into()) }
    let ranges = draft["ranges"].as_array().ok_or("This is not a string-out")?;
    let handles = draft["handles"].as_f64().ok_or("This is not a string-out")?;
    let (mut db, _) = store::open(output, config, false)?;
    let t = store::begin(&mut db, false)?;
    let index = Index::load(&t)?;
    let mut open: Vec<&str> = ranges.iter().filter_map(|r| r["id"].as_str()).collect();
    let (mut picks, mut dropped, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
    for d in config["decisions"].as_array().ok_or("decisions must be a list with one entry for each range")? {
        only(d, "A decision", &["range", "keep", "in", "out"])?;
        let id = d["range"].as_str().ok_or("Each decision needs the id of a range")?;
        let at = open.iter().position(|o| *o == id).ok_or_else(|| format!("{id} is not in this string-out, or is decided twice"))?;
        open.remove(at);
        let range = ranges.iter().find(|r| r["id"] == id).unwrap();
        if !d["keep"].as_bool().ok_or_else(|| format!("Say whether to keep {id}, true or false"))? { dropped.push(id); continue }
        // Read again from the index, so what was reviewed is what is cut.
        let lines = range["lines"].as_array().into_iter().flatten().filter_map(Value::as_str)
            .map(|l| all(&t, &format!("{LINES} WHERE id=? AND kind=0"), [l], line)?.pop().ok_or_else(|| format!("{id} has changed since it was reviewed. Make the string-out again."))).collect::<Result<Vec<_>>>()?;
        if lines.is_empty() { return Err("This is not a string-out".into()) }
        let source = t.query_row("SELECT source FROM items WHERE no=?", [lines[0].no], |r| r.get(0)).map_err(sql)?;
        let r = Range { source, lines };
        let now = describe(&index, &r, handles, None)?;
        if ["in", "out", "text", "heard", "speaker", "date", "before", "after", "same_speaker_before", "same_speaker_after", "widest"].iter().any(|k| now[*k] != range[*k]) || now["recording"]["id"] != range["recording"]["id"] {
            return Err(format!("{id} has changed since it was reviewed. Make the string-out again."));
        }
        let edge = |of: &Value, k: &str| of[k].as_f64().unwrap();
        let (low, high) = (edge(&now["widest"], "in"), edge(&now["widest"], "out"));
        let ask = |k: &str| number(d, k, edge(&now, k), low, high).map_err(|_| format!("{id} can start at {low} seconds at the earliest and end at {high} at the latest"));
        let (from, to) = (ask("in")?, ask("out")?);
        if to <= from { return Err(format!("{id} ends before it starts")) }
        // It may have been made long enough to take in what the same person says around it.
        let [before, after] = neighbors(&index, &r)?;
        let wide: Vec<Line> = before.into_iter().chain(r.lines.iter().cloned()).chain(after).collect();
        for w in wide.iter().flat_map(|l| &l.words) {
            let (a, b) = (seconds(w.start), seconds(w.end));
            if [from, to].iter().any(|t| a + 0.001 < *t && *t < b - 0.001) { return Err(format!("{id} would be cut inside the word \"{}\", from {a} to {b} seconds", w.text)) }
        }
        let kept = trim(&wide, from, to);
        if !kept.iter().any(|l| r.lines.iter().any(|x| x.no == l.no)) { return Err(format!("{id} would hold no whole word of what was found, only silence or other lines")) }
        // The quote is what the clip plays now, not what it played when it was found.
        let mut range = describe(&index, &Range { source, lines: kept.clone() }, handles, Some((from, to)))?;
        let count = |lines: &[Line]| lines.iter().map(|l| l.words.len()).sum::<usize>();
        let still = trim(&r.lines, from, to);
        let (less, more) = (count(&still) < count(&r.lines), count(&kept) > count(&still));
        if less || more {
            range["was"] = now["text"].clone();
            let how = match (less, more) { (true, false) => "shortened", (false, _) => "made longer", _ => "changed" };
            let says = if range["heard"].is_null() { &range["text"] } else { &range["heard"] };
            warnings.push(format!("{id} was {how}. It now says: {}", says.as_str().unwrap_or_default()));
        }
        range["id"] = json!(id);
        let is = |m: &Value| kept.iter().flat_map(|l| &l.words).any(|w| m["word"] == w.text.as_str() && m["start"].as_f64() == Some(seconds(w.start)));
        range["matched"] = draft["ranges"].as_array().into_iter().flatten().filter(|r| r["id"] == id).flat_map(|r| r["matched"].as_array().into_iter().flatten()).filter(|m| is(m)).cloned().collect();
        picks.push((source, Pick { range, from, to }));
    }
    if !open.is_empty() { return Err(format!("{} ranges are not decided yet: {}", open.len(), open.iter().take(10).copied().collect::<Vec<_>>().join(", "))) }
    if picks.is_empty() { return Err("No range was kept, so there is nothing for the timeline".into()) }

    let own: Vec<[u32; 2]> = picks.iter().filter_map(|p| index.sources.get(&p.0)?.fps.as_ref()).filter_map(|f| rate(&json!(f))).collect();
    let common = own.iter().max_by_key(|f| (own.iter().filter(|o| o == f).count(), **f)).copied();
    let fps = if config["fps"].is_null() { common.ok_or("The recordings have no frame rate. Send fps.")? } else { rate(&config["fps"]).ok_or("fps must be a frame rate, such as 25 or \"30000/1001\"")? };
    let per = f64::from(fps[0]) / f64::from(fps[1]);
    let (mut clips, mut at) = (Vec::new(), 0u64);
    if own.iter().any(|f| *f != fps) { warnings.push("Not every recording has the frame rate of this timeline".to_string()) }
    for (source, _) in &picks {
        // Taken for sound alone, a film would come out with no picture.
        let s = &index.sources[source];
        if s.kind.is_none() { return Err(format!("Studio does not know whether {} has a picture. Add its transcript or its library entry to the index first.", s.name)) }
    }
    let film = |p: &(i64, Pick)| index.sources[&p.0].kind.as_deref() == Some("video");
    let blind = picks.iter().filter(|p| !film(p)).count();
    if blind > 0 && blind < picks.len() { warnings.push(format!("{blind} of the {} ranges {} no picture, so the timeline is empty there above the sound", picks.len(), if blind == 1 { "has" } else { "have" })) }
    for (i, (source, p)) in picks.iter().enumerate() {
        let s = &index.sources[source];
        let path = s.path.as_ref().ok_or_else(|| format!("{} has no file, so it cannot go on a timeline", s.name))?;
        let frames = (((p.to - p.from) * per).round() as u64).max(1);
        let all = s.seconds.unwrap_or(p.to);
        for (track, on) in [("V1", s.kind.as_deref() == Some("video")), ("A1", s.sound != Some(false))] {
            if on {
                clips.push(json!({"id": format!("{track}-{}", i + 1), "link": i + 1, "track": track, "take": s.id, "source": path, "in": p.from, "out": p.to, "at": at as f64 / per, "duration": round(p.to - p.from),
                    "at_frame": at, "frames": frames, "handles": {"before": round(p.from.min(1.)), "after": round((all - p.to).clamp(0., 1.))}, "reason": format!("{} of a string-out that a person approved", p.range["lines"][0].as_str().unwrap_or_default()), "about": if p.range["heard"].is_null() { &p.range["text"] } else { &p.range["heard"] }}));
            }
        }
        at += frames;
    }
    let timeline = json!({"fps": fps, "frames": at, "duration": round(at as f64 / per), "clips": clips, "gaps": []});
    let to = output.join("timeline.json");
    std::fs::File::create_new(&to).and_then(|mut f| std::io::Write::write_all(&mut f, timeline.to_string().as_bytes())).map_err(|e| format!("Cannot save the timeline: {e}"))?;
    let ranges: Vec<Value> = picks.into_iter().map(|(_, p)| p.range).collect();
    Ok(json!({"preset": "stringout-approve", "timeline": to, "fps": fps, "frames": at, "duration": round(at as f64 / per), "kept": ranges, "dropped": dropped, "warnings": warnings}))
}
