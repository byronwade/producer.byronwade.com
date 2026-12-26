//! Find things. Every hit says which file it comes from, when, and which of its words matched.
use crate::{number, query::{ask, following, Index, Spot, Words, ASK}, read::*, round, store::{self, all, flag, one, only, sql}, text::{marked, real, EDGE, OFF, ON}, Result};
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::{collections::HashSet, path::Path, time::Instant};

/// Minutes and seconds, for people.
pub fn clock(seconds: f64) -> String {
    let t = (seconds.max(0.) * 10.).round() as u64;
    format!("{}:{:02}:{:02}.{}", t / 36000, t / 600 % 60, t / 10 % 60, t % 10)
}

/// Everything about one item that can be shown. File paths and private notes are only added for the person.
pub fn show(index: &Index, no: i64, words: Option<&Words>, person: bool) -> Result<Value> {
    let db = index.db;
    let (id, unit, kind, parent, source, start, stop, voice, text, extra, times) = db.prepare_cached("SELECT id,unit,kind,parent,source,start,stop,voice,text,extra,words FROM items WHERE no=?")
        .and_then(|mut s| s.query_row([no], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, usize>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, i64>(4)?, r.get::<_, f64>(5)?,
            r.get::<_, f64>(6)?, r.get::<_, i64>(7)?, r.get::<_, String>(8)?, r.get::<_, Option<String>>(9)?, r.get::<_, Option<Vec<u8>>>(10)?)))).map_err(sql)?;
    let extra: Value = extra.and_then(|e| serde_json::from_str(&e).ok()).unwrap_or_default();
    let mut doubts = Vec::new();
    let mut v = Map::new();
    v.insert("id".into(), json!(id));
    v.insert("kind".into(), json!(KINDS[kind]));
    v.insert("text".into(), json!(text));
    if let Some(s) = index.sources.get(&source) {
        let mut r = json!({"id": s.id, "name": s.name});
        if person { r["file"] = json!(s.path) }
        v.insert("recording".into(), r);
        if !s.date().is_null() { v.insert("date".into(), s.date()); }
        if matches!(kind, LINE | SHOT) {
            v.insert("start".into(), json!(round(start)));
            v.insert("end".into(), json!(round(stop)));
            v.insert("clock".into(), json!(clock(start)));
            let places = index.places(kind, source, start, stop)?;
            if !places.is_empty() { v.insert("in_edit".into(), json!(places)); }
        }
    }
    if voice > 0 { v.insert("speaker".into(), index.speaker(voice)); }
    let written = kind == SCRIPT_LINE || kind == SCENE || kind == NOTE && one::<String>(db, "SELECT kind FROM docs WHERE id=?", [&unit])?.is_some_and(|k| k == "script");
    match kind {
        _ if written => {
            v.insert("script".into(), json!({"id": unit, "line": start, "end_line": stop}));
            if person { v.get_mut("script").unwrap()["file"] = json!(document(index, &unit)?) }
            if let Some(scene) = parent.as_ref().filter(|_| kind != SCENE) { v.insert("scene".into(), scene_name(index, scene)?); }
            if kind == SCENE { v.insert("scene".into(), json!({"id": id, "number": extra["number"], "place": extra["place"], "time": extra["time"], "omitted": extra["omitted"]})); }
            if kind == SCRIPT_LINE { v.insert("element".into(), extra["element"].clone()); }
        }
        CLIP | MARKER | EDIT => {
            let edit = if kind == EDIT { id.clone() } else { parent.clone().unwrap_or_default() };
            let (at, end) = if kind == CLIP { (extra["at"].as_f64().unwrap_or(0.), extra["end"].as_f64().unwrap_or(0.)) } else { (start, stop) };
            v.insert("edit".into(), json!({"id": edit, "at": round(at), "end": round(end), "clock": clock(at)}));
            if person { v.get_mut("edit").unwrap()["file"] = json!(document(index, &unit)?) }
            if kind == CLIP {
                v.insert("plays".into(), json!({"start": round(start), "end": round(stop), "speed": extra["speed"], "reverse": extra["reverse"], "track": extra["track"], "kind": extra["is"]}));
            }
        }
        ASSET => { v.insert("asset".into(), extra.clone()); }
        NOTE => { v.insert("about".into(), json!(parent)); }
        SOURCE => if let Some(s) = index.sources.get(&source) {
            v.insert("about".into(), json!({"kind": s.kind, "sound": s.sound, "seconds": s.seconds, "fps": s.fps}));
        }
        _ => {}
    }
    if extra["voice_unsure"] == true { doubts.push("Check who is speaking".to_string()) }
    if extra["edges_unsure"] == true { doubts.push("Check where this shot starts and ends".into()) }
    if kind == LINE {
        if extra["mid_start"] == true { doubts.push("This starts in the middle of a sentence".into()) }
        if extra["mid_end"] == true { doubts.push("This ends in the middle of a sentence".into()) }
        if extra["no_stops"] == true { doubts.push("This transcript has no full stops, so this may not be a whole sentence".into()) }
        if index.noisy(source, start, stop) { doubts.push("It is noisy here. Check the words".into()) }
        if !extra["over"].is_null() {
            v.insert("also_heard".into(), extra["over"].clone());
            doubts.push("Someone else is heard in this. The words may be mixed up between them".into());
        }
    }
    if let Some(w) = words {
        let own = times.map(|t| unpack(&text, &t)).unwrap_or_default();
        let found = matches(index, no, &unit, voice, start, &text, &own, w)?;
        if found.iter().any(|m| m["time_unsure"] == true) { doubts.push("The time of a matched word may be wrong".into()) }
        v.insert("matched".into(), json!(found));
    }
    if !doubts.is_empty() { v.insert("doubts".into(), json!(doubts)); }
    Ok(Value::Object(v))
}

fn document(index: &Index, unit: &str) -> Result<Option<String>> {
    // A script result names the script it came from. That is the file a person knows.
    one(index.db, "SELECT ifnull(data,file) FROM docs WHERE id=?", [unit])
}

pub fn scene_name(index: &Index, id: &str) -> Result<Value> {
    Ok(all(index.db, "SELECT text,extra->>'number' FROM items WHERE id=?", [id], |r| Ok(json!({"id": id, "heading": r.get::<_, String>(0)?, "number": r.get::<_, Option<String>>(1)?})))?.pop().unwrap_or_default())
}

/// The words that matched, with their own times, and how close they are to what was typed.
#[allow(clippy::too_many_arguments)]
fn matches(index: &Index, no: i64, unit: &str, voice: i64, start: f64, text: &str, own: &[Word], w: &Words) -> Result<Vec<Value>> {
    let look = |query: &str| -> Result<(Vec<usize>, Vec<usize>)> {
        if query.is_empty() { return Ok(Default::default()) }
        let got = all(index.db, &format!("SELECT highlight(fts,0,'{ON}','{OFF}'),highlight(fts,1,'{ON}','{OFF}') FROM fts WHERE fts MATCH ? AND rowid=?"), params![query, no], |r| Ok((marked(&r.get::<_, String>(0)?), marked(&r.get::<_, String>(1)?))))?;
        Ok(got.into_iter().next().unwrap_or_default())
    };
    let words: Vec<&str> = text.split(' ').collect();
    let tail = words.len().min(EDGE);
    let mut next = None;
    // By line and place, so a word that matched in several ways is listed once.
    let mut out: std::collections::BTreeMap<(usize, usize), Value> = Default::default();
    for (query, way) in [(&w.loose, 0), (&w.quoted, 1), (&w.others, 2)] {
        let (here, across) = look(query)?;
        let over = across.into_iter().filter_map(|i| match i.cmp(&tail) { std::cmp::Ordering::Less => Some((0, words.len() - tail + i)), std::cmp::Ordering::Equal => None, _ => Some((1, i - tail - 1)) });
        for at in here.into_iter().map(|i| (0, i)).chain(over.collect::<Vec<_>>()) {
            if at.0 == 1 && next.is_none() { next = Some(following(index.db, unit, voice, start)?) }
            let after = next.as_ref().and_then(|n| n.as_ref());
            let (word, time) = if at.0 == 0 { (words.get(at.1).copied(), own.get(at.1)) } else { let t = after.and_then(|a| a.1.get(at.1)); (t.map(|t| t.text.as_str()), t) };
            let Some(word) = word else { continue };
            let same = real(word).iter().any(|t| w.typed.contains(t));
            // Between quotes only the word itself counts, whatever the search engine took for it.
            if way == 1 && !same || out.contains_key(&at) { continue }
            let mut v = json!({"word": word, "how": if way == 2 { "alternative" } else if same { "same word" } else { "similar spelling" }});
            if let Some(t) = time {
                v["start"] = json!(f64::from(t.start) / 1000.);
                v["end"] = json!(f64::from(t.end) / 1000.);
                if t.doubt { v["time_unsure"] = json!(true) }
            }
            if let Some(a) = after.filter(|_| at.0 == 1) { v["next_line"] = json!(a.0) }
            out.insert(at, v);
        }
    }
    Ok(out.into_values().collect())
}

/// What was asked, to show beside the answer.
pub fn asked(config: &Value) -> Value {
    Value::Object(ASK.iter().filter(|k| !config[**k].is_null()).map(|k| (k.to_string(), config[*k].clone())).collect())
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let begin = Instant::now();
    only(config, "A search", &[&ASK[..], &["index", "notes", "limit", "offset"]].concat())?;
    let limit = number(config, "limit", 50., 1., 1000.)? as usize;
    let offset = number(config, "offset", 0., 0., 1e9)? as usize;
    let notes = flag(config, "notes")?;
    let (mut db, _) = store::open(output, config, false)?;
    let t = store::begin(&mut db, false)?;
    let index = Index::load(&t)?;
    let answer = ask(&index, config, None, notes)?;
    let page: Vec<Spot> = answer.found.iter().skip(offset).take(limit).copied().collect();
    let hits = page.iter().map(|s| show(&index, s.no, answer.words.as_ref(), true)).collect::<Result<Vec<_>>>()?;
    let recordings: HashSet<i64> = answer.found.iter().map(|s| s.source).filter(|s| *s > 0).collect();
    let listen = answer.listen(&index);
    let mut warnings = answer.warnings;
    if answer.undated > 0 { warnings.push(format!("{} more matches have no date, so they are not shown. Give their recordings a day with dates in index-update.", answer.undated)) }
    Ok(json!({"preset": "index-search", "asked": asked(config), "revision": store::revision(&t)?, "total": answer.found.len(), "offset": offset, "recordings": recordings.len(),
        "order": answer.order, "undated_matches": answer.undated, "private_matches": answer.private, "no_speaker_matches": answer.nobody, "similar_matches": answer.similar, "speech_with_no_words": listen, "hits": hits, "warnings": warnings, "milliseconds": round(begin.elapsed().as_secs_f64() * 1000.)}))
}
