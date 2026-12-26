//! What belongs together. What the files state is kept apart from what is only likely.
use crate::{number, query::Index, read::*, search::show, store::{self, all, flag, only, sql}, text::tokens, Result};
use rusqlite::{params, OptionalExtension, Params};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, path::Path};

/// Shared words that make a spoken line and a script line likely the same.
const ALIKE: f64 = 0.6;
/// A word in more items than this says little about any one of them, and is slow to look for.
const COMMON: usize = 3000;
/// The most lines of a scene that are compared with what was said.
const COMPARED: usize = 60;

struct Links<'a, 'b> {
    index: &'a Index<'b>,
    limit: usize,
    out: Vec<Value>,
}

impl Links<'_, '_> {
    fn add(&mut self, what: &str, why: &str, query: &str, with: impl Params) -> Result<()> {
        let list = all(self.index.db, query, with, |r| r.get::<_, i64>(0))?;
        self.list(what, why, list, true)
    }

    fn list(&mut self, what: &str, why: &str, list: Vec<i64>, stated: bool) -> Result<()> {
        if list.is_empty() { return Ok(()) }
        let items = list.iter().take(self.limit).map(|no| show(self.index, *no, None, true)).collect::<Result<Vec<_>>>()?;
        self.out.push(json!({"what": what, "how": if stated { "stated" } else { "suggested" }, "why": why, "total": list.len(), "items": items}));
        Ok(())
    }

    /// Lines or shots of a recording during some seconds, edges not counted.
    fn during(&mut self, what: &str, why: &str, kind: usize, source: i64, start: f64, stop: f64) -> Result<()> {
        self.add(what, why, "SELECT no FROM items WHERE source=? AND kind=? AND start<? AND stop>? ORDER BY start", params![source, kind, stop, start])
    }
}

/// Lines with mostly the same words, the closest first. Said and written words are never quite the same.
/// `common` remembers which words are, for the next line of the same scene.
fn alike(index: &Index, text: &str, kind: usize, common: &mut HashMap<String, bool>) -> Result<Vec<i64>> {
    let own: HashSet<String> = tokens(text).into_iter().collect();
    // Two or three words are said too often to mean anything.
    if own.len() < 4 { return Ok(vec![]) }
    // The longest words are the rarest, near enough, and keep the search small.
    let mut long: Vec<&String> = own.iter().collect();
    long.sort_by_key(|t| (std::cmp::Reverse(t.len()), t.as_str()));
    let mut rare = Vec::new();
    for word in &long {
        if rare.len() == 8 { break }
        let is = match common.get(*word) {
            Some(is) => *is,
            None => {
                let n: usize = store::one(index.db, "SELECT count(*) FROM (SELECT 1 FROM fts WHERE fts MATCH ? LIMIT ?)", params![format!("text:\"{word}\""), COMMON + 1])?.unwrap_or(0);
                common.insert(word.to_string(), n > COMMON);
                n > COMMON
            }
        };
        if !is { rare.push(format!("text:\"{word}\"")) }
    }
    // Where every word is common, a line that is alike has the longest ones together.
    let query = if rare.is_empty() { long.iter().take(3).map(|t| format!("text:\"{t}\"")).collect::<Vec<_>>().join(" AND ") } else { rare.join(" OR ") };
    let rows = all(index.db, "SELECT f.rowid,i.text FROM (SELECT rowid FROM fts WHERE fts MATCH ? ORDER BY rank LIMIT 400) f JOIN items i ON i.no=f.rowid WHERE i.kind=? AND i.private=0", params![query, kind], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut close: Vec<(f64, i64)> = rows.into_iter().filter_map(|(no, other)| {
        let other: HashSet<String> = tokens(&other).into_iter().collect();
        let share = 2. * own.intersection(&other).count() as f64 / (own.len() + other.len()) as f64;
        (share >= ALIKE).then_some((share, no))
    }).collect();
    close.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok(close.into_iter().map(|c| c.1).collect())
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, "A look at related items", &["index", "id", "notes", "limit"])?;
    let limit = number(config, "limit", 20., 1., 500.)? as usize;
    let notes = flag(config, "notes")?;
    let id = config["id"].as_str().ok_or("Give the id of an item from a search")?;
    let (mut db, _) = store::open(output, config, false)?;
    let t = store::begin(&mut db, false)?;
    let index = Index::load(&t)?;
    let mut l = Links { index: &index, limit, out: vec![] };
    if let Some((voice, v)) = index.voices.iter().find(|v| v.1.0 == id) {
        let own = index.speaker(*voice);
        l.add("lines", "This voice says them", "SELECT no FROM items WHERE voice=? ORDER BY source,start", [voice])?;
        let name = v.1.as_ref().map(|n| n.to_lowercase());
        let mut others: Vec<Value> = index.voices.iter().filter(|o| o.0 != voice && name.is_some() && o.1.1.as_ref().map(|n| n.to_lowercase()) == name).map(|o| index.speaker(*o.0)).collect();
        others.sort_by_key(|o| o["id"].to_string());
        if !others.is_empty() { l.out.push(json!({"what": "voices", "how": "stated", "why": "They have the same name", "total": others.len(), "items": others})) }
        return Ok(json!({"preset": "index-related", "item": {"kind": "speaker", "speaker": own}, "related": l.out, "revision": store::revision(&t)?}));
    }
    let found = t.query_row("SELECT no,kind,parent,source,start,stop,private,text,unit FROM items WHERE id=?", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, usize>(1)?, r.get::<_, Option<String>>(2)?,
        r.get::<_, i64>(3)?, r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, bool>(6)?, r.get::<_, String>(7)?, r.get::<_, String>(8)?))).optional().map_err(sql)?;
    let Some((no, kind, parent, source, start, stop, private, text, unit)) = found else { return Err(format!("There is nothing called {id} in this index")) };
    if private && !notes { return Err("This is a private note. Add \"notes\": true to see it.".into()) }
    let up = parent.clone().unwrap_or_default();
    let recording = |l: &mut Links| l.add("recording", "It is part of this file", "SELECT no FROM items WHERE kind=4 AND source=?", [source]);
    let clips = |l: &mut Links, a: f64, b: f64| -> Result<()> {
        let ids: Vec<&str> = index.clips()?.get(&source).into_iter().flatten().filter(|c| c.shows(kind) && c.place(a, b).is_some()).map(|c| c.id.as_str()).collect();
        // A camera clip that is seen in parts is there once for each part.
        let mut seen = HashSet::new();
        let nos = ids.iter().filter(|i| seen.insert(**i)).filter_map(|i| store::one::<i64>(index.db, "SELECT no FROM items WHERE id=?", [i]).transpose()).collect::<Result<Vec<_>>>()?;
        l.list("clips", "They play this part of the recording", nos, true)
    };
    let why = "Most of the words are the same. Nothing states that they belong together.";
    let mut common = HashMap::new();
    match kind {
        LINE => {
            recording(&mut l)?;
            l.add("line before", "It comes just before", "SELECT no FROM items WHERE unit=? AND start<? ORDER BY start DESC LIMIT 1", params![unit, start])?;
            l.add("line after", "It comes just after", "SELECT no FROM items WHERE unit=? AND start>? ORDER BY start LIMIT 1", params![unit, start])?;
            l.during("shots", "They are on screen while it is said", SHOT, source, start, stop)?;
            clips(&mut l, start, stop)?;
            l.list("script lines", why, alike(&index, &text, SCRIPT_LINE, &mut common)?, false)?;
        }
        SHOT => {
            recording(&mut l)?;
            l.during("lines", "They are said during the shot", LINE, source, start, stop)?;
            clips(&mut l, start, stop)?;
        }
        SCRIPT_LINE => {
            l.add("scene", "The script puts it there", "SELECT no FROM items WHERE id=?", [&up])?;
            l.list("lines", why, alike(&index, &text, LINE, &mut common)?, false)?;
        }
        SCENE => {
            l.add("script lines", "The script puts them in this scene", "SELECT no FROM items WHERE parent=? AND private=0 ORDER BY start", [id])?;
            let said = all(index.db, "SELECT text FROM items WHERE parent=? AND kind=1 AND extra->>'element'='dialogue' ORDER BY start", [id], |r| r.get::<_, String>(0))?;
            // The longest lines say the most, and are compared in the order of the script.
            let mut pick: Vec<usize> = (0..said.len()).collect();
            pick.sort_by_key(|i| std::cmp::Reverse(said[*i].len()));
            pick.truncate(COMPARED);
            pick.sort_unstable();
            let mut seen = HashSet::new();
            let mut near = Vec::new();
            for i in &pick { near.extend(alike(&index, &said[*i], LINE, &mut common)?.into_iter().filter(|n| seen.insert(*n))) }
            let any = !near.is_empty();
            let more = if pick.len() < said.len() { format!("{why} Only the {} longest of the {} spoken lines in this scene were compared.", pick.len(), said.len()) } else { why.to_string() };
            l.list("lines", &more, near, false)?;
            if let Some(v) = l.out.last_mut().filter(|_| any) {
                v["compared"] = json!(pick.len());
                v["of"] = json!(said.len());
            }
        }
        SOURCE | ASSET => {
            if kind == ASSET { recording(&mut l)? }
            if kind == SOURCE { l.add("assets", "The library holds this file", "SELECT no FROM items WHERE kind=5 AND source=?", [source])? }
            l.during("shots", "They are in this recording", SHOT, source, -1., 1e9)?;
            l.during("lines", "They are said in this recording", LINE, source, -1., 1e9)?;
            l.add("clips", "They use this recording", "SELECT no FROM items WHERE kind=7 AND source=? ORDER BY parent,extra->>'at'", [source])?;
        }
        EDIT => {
            l.add("markers", "They are in this edit", "SELECT no FROM items WHERE parent=? AND kind=8 ORDER BY start", [id])?;
            l.add("clips", "They are in this edit", "SELECT no FROM items WHERE parent=? AND kind=7 ORDER BY extra->>'at'", [id])?;
            l.add("recordings", "This edit uses them", "SELECT no FROM items WHERE kind=4 AND source IN (SELECT source FROM items WHERE parent=? AND kind=7) ORDER BY text", [id])?;
        }
        CLIP => {
            l.add("edit", "It is on this timeline", "SELECT no FROM items WHERE id=?", [&up])?;
            recording(&mut l)?;
            l.add("markers", "They stand over this clip", "SELECT m.no FROM items m, items c WHERE c.no=? AND m.parent=c.parent AND m.kind=8 AND m.start>=c.extra->>'at' AND m.start<c.extra->>'end' ORDER BY m.start", [no])?;
            if source > 0 && stop > start {
                l.during("lines", "They are said in the part it plays", LINE, source, start, stop)?;
                l.during("shots", "They are seen in the part it plays", SHOT, source, start, stop)?;
            }
        }
        MARKER => {
            l.add("edit", "It is on this timeline", "SELECT no FROM items WHERE id=?", [&up])?;
            l.add("clips", "They play at the marker", "SELECT no FROM items WHERE parent=? AND kind=7 AND extra->>'at'<=? AND extra->>'end'>?", params![up, start, start])?;
            let mut heard = Vec::new();
            for (source, c) in index.clips()?.iter().flat_map(|(s, c)| c.iter().map(move |c| (*s, c))).filter(|(_, c)| c.edit == up && c.heard && c.at <= start && start < c.end) {
                let lines = all(index.db, "SELECT no,start,stop FROM items WHERE source=? AND kind=0 AND start<? AND stop>?", params![source, c.to, c.from], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?)))?;
                heard.extend(lines.into_iter().filter(|x| c.place(x.1, x.2).is_some_and(|(a, b)| a <= start && start < b)).map(|x| x.0));
            }
            heard.sort_unstable();
            heard.dedup();
            l.list("lines", "They are heard at the marker", heard, true)?;
        }
        _ => l.add("about", "The note was written on it", "SELECT no FROM items WHERE id=?", [&up])?,
    }
    if notes { l.add("notes", "They were written on it", "SELECT no FROM items WHERE parent=? AND kind=9 ORDER BY start", [id])? }
    Ok(json!({"preset": "index-related", "item": show(&index, no, None, true)?, "related": l.out, "revision": store::revision(&t)?}))
}
