//! Find moments that look like a description.
use crate::{
    index::{modified, Open},
    number, rights, round,
    score::{self, bar, label, only_people, Somebody, POSSIBLE, POSSIBLE_PEOPLE},
    store::{self, sql, Frame, Wanted, RECORD},
    Result,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, time::Instant};

const MOST_POSSIBLE: usize = 3;
/// Of 32 things that were not in 28 real pictures, 4 still had a confident match.
const LOOKS: &str = "A match only means that the picture looks like your words. Some are wrong, strong ones too, so look at each one before you use it.";

#[derive(Clone, Debug)]
pub struct Clip {
    pub id: i64,
    pub path: String,
    pub key: String,
    pub size: i64,
    pub modified: i64,
    pub hash: String,
    pub count: usize,
    /// Key frames only, so shots may begin or end a little elsewhere.
    pub rough: bool,
}

impl Clip {
    /// The file is still where it was, and is still the one that was looked at.
    pub fn current(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|m| (m.len() as i64, modified(&m)) == (self.size, self.modified))
    }
}

/// The best picture of one shot for one description.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub clip: usize,
    pub frame: Frame,
    pub strength: f32,
    pub likeness: f32,
}

/// Every clip, and what it was made with.
pub fn all(db: &Connection) -> Result<Vec<(Clip, String)>> {
    let mut s = db.prepare("SELECT id,path,key,size,modified,hash,count,made FROM clips ORDER BY id").map_err(sql)?;
    let rows = s.query_map([], |r| {
        let made: String = r.get(7)?;
        let clip = Clip { id: r.get(0)?, path: r.get(1)?, key: r.get(2)?, size: r.get(3)?, modified: r.get(4)?, hash: r.get(5)?,
            count: r.get::<_, i64>(6)? as usize, rough: made.contains("/quick/") };
        Ok((clip, made))
    }).map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}

/// Clips made with this model, and how many others were left out.
pub fn clips(db: &Connection, model: &str) -> Result<(Vec<Clip>, usize)> {
    let (mut list, mut other) = (Vec::new(), 0);
    for (clip, made) in all(db)? {
        if made.split('|').next() == Some(model) { list.push(clip) } else { other += 1 }
    }
    Ok((list, other))
}

struct Best {
    list: Vec<Hit>,
    /// Anything weaker than this can no longer matter.
    floor: f32,
    /// The best so far of the shot being read.
    shot: Option<Hit>,
}

impl Best {
    fn add(&mut self, hit: Hit, most: usize) {
        match &mut self.shot {
            Some(old) if old.clip == hit.clip && old.frame.start == hit.frame.start => {
                if hit.strength > old.strength { *old = hit }
            }
            _ => {
                self.finish(most);
                self.shot = Some(hit);
            }
        }
    }
    fn finish(&mut self, most: usize) {
        if let Some(hit) = self.shot.take().filter(|h| h.strength > self.floor) {
            self.list.push(hit);
            if self.list.len() > most * 4 + 64 {
                self.floor = trim(&mut self.list, most);
            }
        }
    }
}

/// Compare every stored picture with every description. Returns the best `most` shots for each, strongest first.
pub fn scan(index: &Path, clips: &[Clip], wanted: &[Wanted], most: usize, threads: usize) -> Result<Vec<Vec<Hit>>> {
    scan_only(index, clips, wanted, None, most, threads)
}

/// The same, but `only` with pictures that somebody is in.
fn scan_only(index: &Path, clips: &[Clip], wanted: &[Wanted], only: Option<&Somebody>, most: usize, threads: usize) -> Result<Vec<Vec<Hit>>> {
    let total: usize = clips.iter().map(|c| c.count).sum();
    let mut parts = vec![Vec::new()];
    let mut size = 0;
    for (i, clip) in clips.iter().enumerate() {
        if size >= total.div_ceil(threads) {
            parts.push(Vec::new());
            size = 0;
        }
        parts.last_mut().unwrap().push((i, clip));
        size += clip.count;
    }
    let one = |part: &[(usize, &Clip)]| -> Result<Vec<Vec<Hit>>> {
        let db = Connection::open_with_flags(index, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql)?;
        db.execute_batch("PRAGMA mmap_size=4294967296;").map_err(sql)?;
        let mut s = db.prepare("SELECT frames FROM clips WHERE id=?").map_err(sql)?;
        let mut best: Vec<Best> = wanted.iter().map(|_| Best { list: vec![], floor: f32::MIN, shot: None }).collect();
        for (i, clip) in part {
            let mut rows = s.query([clip.id]).map_err(sql)?;
            let Some(row) = rows.next().map_err(sql)? else { continue };
            let blob = row.get_ref(0).map_err(sql)?.as_blob().map_err(|e| e.to_string())?;
            if blob.len() != clip.count * RECORD {
                return Err("This index file is damaged. Make a new one.".into());
            }
            for record in blob.chunks_exact(RECORD) {
                if only.is_some_and(|o| !o.is_in(record)) { continue }
                let frame = store::head(record);
                for (w, best) in wanted.iter().zip(&mut best) {
                    let likeness = w.likeness(record);
                    best.add(Hit { clip: *i, frame, strength: (likeness - frame.usual) / frame.spread, likeness }, most);
                }
            }
        }
        best.iter_mut().for_each(|b| b.finish(most));
        Ok(best.into_iter().map(|b| b.list).collect())
    };
    let mut all = std::thread::scope(|scope| {
        let threads: Vec<_> = parts.iter().map(|p| scope.spawn(|| one(p))).collect();
        threads.into_iter().map(|t| t.join().map_err(|_| "The search stopped unexpectedly".to_string())?).collect::<Result<Vec<_>>>()
    })?;
    let mut best = all.pop().unwrap_or_default();
    for part in all {
        best.iter_mut().zip(part).for_each(|(b, p)| b.extend(p));
    }
    best.iter_mut().for_each(|b| { trim(b, most); });
    Ok(best)
}

/// Keep the strongest. Returns the strength the next one must beat.
fn trim(list: &mut Vec<Hit>, most: usize) -> f32 {
    list.sort_by(|a, b| b.strength.total_cmp(&a.strength).then(a.clip.cmp(&b.clip)).then(a.frame.time.total_cmp(&b.frame.time)));
    list.truncate(most);
    if list.len() == most { list.last().map_or(f32::MIN, |h| h.strength) } else { f32::MIN }
}

/// A range in whole milliseconds that never reaches outside the exact one, so its first
/// moment still shows the first frame of the shot.
pub fn inside(from: f64, to: f64) -> (f64, f64) {
    let from = up(from);
    (from, ((to * 1000. + 0.001).floor() / 1000.).max(from))
}
/// The first whole millisecond at which this frame is on screen.
pub fn up(time: f64) -> f64 {
    (time * 1000. - 0.001).ceil().max(0.) / 1000.
}

pub fn timecode(seconds: f64) -> String {
    let ms = (seconds.max(0.) * 1000.).round() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Capitalized words that do not start a sentence. The picture model cannot check names.
pub fn names(text: &str) -> Vec<String> {
    let (mut found, mut first) = (Vec::<String>::new(), true);
    for raw in text.split_whitespace() {
        let word = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let own = word.split(['\'', '\u{2019}']).next().unwrap_or("");
        if !first && own != "I" && own.starts_with(char::is_uppercase) && !found.iter().any(|f| f == own) {
            found.push(own.into());
        }
        first = raw.ends_with(['.', '!', '?', ':']);
    }
    found
}

pub fn job(output: &Path, config: &Value) -> Result<Value> {
    run(output, config, &|c| Ok(Box::new(crate::model::Clip::new(c)?)))
}

pub fn run(output: &Path, config: &Value, open: &Open) -> Result<Value> {
    let begun = Instant::now();
    store::only(config, &["index", "query", "limit", "strictness", "within", "threads", "model_folder"])?;
    let query = config["query"].as_str().map(str::trim).filter(|q| !q.is_empty() && q.chars().count() <= 300)
        .ok_or("Describe what you are looking for in up to 300 characters")?;
    let limit = number(config, "limit", 12., 1., 500.)? as usize;
    let threads = number(config, "threads", 4., 1., 64.)? as usize;
    let bar = bar(config)?;
    let within: Vec<String> = store::paths(config, "within")?.iter().map(|p| store::key(p)).collect();
    let db = store::open(output, config, false, &[])?;
    let model = open(config)?;
    let (mut clips, other) = clips(&db, &score::name(model.as_ref()))?;
    if !within.is_empty() {
        clips.retain(|c| within.iter().any(|w| store::holds(w, &c.key)));
    }
    let (known, before) = (!clips.is_empty(), clips.len());
    // Before ranking, or files that are gone could fill the list and hide those that are here.
    clips.retain(|c| c.current());
    let stale = before - clips.len();
    let rules = rights::Rules::load(&db)?;
    let mut reader = model.reader()?;
    let wanted = [Wanted::new(reader.read(query)?)];
    let somebody = if only_people(query) { Some(Somebody::new(reader.as_mut())?) } else { None };
    let ready = begun.elapsed();
    let pictures: usize = clips.iter().map(|c| c.count).sum();
    let index = PathBuf::from(db.path().unwrap_or_default());
    let hits = scan(&index, &clips, &wanted, limit + MOST_POSSIBLE, threads)?.pop().unwrap_or_default();
    let (mut maybe, least) = match &somebody {
        Some(s) => (scan_only(&index, &clips, &wanted, Some(s), limit + MOST_POSSIBLE, threads)?.pop().unwrap_or_default(), POSSIBLE_PEOPLE),
        None => (hits.clone(), POSSIBLE),
    };
    // A shot that was found is not possible as well.
    maybe.retain(|m| (least..bar).contains(&m.strength) && !hits.iter().any(|h| h.strength >= bar && (h.clip, h.frame.start) == (m.clip, m.frame.start)));
    let searched = begun.elapsed() - ready;

    let show = |hit: &Hit, label: &str| {
        let (clip, time) = (&clips[hit.clip], up(hit.frame.time));
        let ((start, end), permission) = (inside(hit.frame.start, hit.frame.end), rules.of(clip));
        json!({"file": clip.path, "time": time, "timecode": timecode(time), "frame": hit.frame.number,
            "shot": {"start": start, "end": end, "exact": !clip.rough}, "match": label,
            "strength": (hit.strength * 100.).round() as f64 / 100., "likeness": round(hit.likeness as f64),
            "permission": permission.name(), "permission_note": permission.note})
    };
    let moments: Vec<Value> = hits.iter().take_while(|h| h.strength >= bar).take(limit).map(|h| show(h, label(h.strength))).collect();
    // Never mixed with the moments, because about as many of these are wrong as right.
    let possible: Vec<Value> = maybe.iter().take(MOST_POSSIBLE).map(|h| show(h, "possible")).collect();
    let mut notes = Vec::new();
    let named = names(query);
    if !named.is_empty() {
        notes.push(format!("Visual search does not know people or places by name, so {} may be ignored.", named.join(" and ")));
    }
    if stale > 0 {
        notes.push(format!("{stale} clips have changed or moved. Index the footage again to include them."));
    }
    if other > 0 {
        notes.push(format!("{other} clips were indexed with a different picture model and were not searched. Index them again."));
    }
    if !moments.is_empty() {
        notes.push(LOOKS.into());
    }
    if !possible.is_empty() {
        notes.push("The possible matches fit only weakly, and many of them are wrong. Look at each one before you use it.".into());
    }
    let message = match moments.len() {
        _ if known && clips.is_empty() => "The indexed footage has changed or moved.".into(),
        _ if clips.is_empty() => "There is no indexed footage to search here.".into(),
        0 => "Nothing in this footage clearly looks like that.".into(),
        1 => "Found 1 moment.".into(),
        n => format!("Found {n} moments."),
    };
    Ok(json!({"preset": "find-search", "query": query, "message": message, "moments": moments, "possible": possible, "notes": notes,
        "least_strength": round(bar as f64), "searched_clips": clips.len(), "searched_pictures": pictures,
        "prepare_seconds": round(ready.as_secs_f64()), "search_seconds": round(searched.as_secs_f64()), "review_required": true}))
}
