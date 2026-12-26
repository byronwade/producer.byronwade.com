//! Build the index, or bring it up to date in place. Only what changed is written again.
use crate::{local_path, media_file, read::{self, Row, *}, round, store::{self, all, flag, key, name, one, only, short, sql}, text, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeSet, HashMap, HashSet, VecDeque}, path::{Path, PathBuf}, time::{Instant, UNIX_EPOCH}};

const INPUTS: [&str; 6] = ["transcript", "speakers", "shots", "script", "library", "edit"];

#[derive(Default)]
struct Tally {
    added: usize,
    changed: usize,
    removed: usize,
    same: usize,
}

/// What is kept of a speakers file, so that its job folder can be thrown away.
#[derive(Serialize, Deserialize)]
struct Voices {
    turns: Vec<Turn>,
    analysis: String,
    revision: u64,
}

struct Update<'a> {
    db: &'a Connection,
    tally: Tally,
    warnings: Vec<String>,
    /// Recordings whose lines have to be cut again, once every file is in.
    speech: BTreeSet<i64>,
    /// Recordings that lost their transcript in this update.
    lost: BTreeSet<i64>,
    touched: bool,
}

struct Input {
    kind: String,
    file: PathBuf,
    id: Option<String>,
    recording: Option<String>,
}

fn row_hash(r: &Row) -> String {
    let mut h = Sha256::new();
    let numbers = [r.start, r.stop].map(f64::to_le_bytes).concat();
    let extra = if r.extra.is_null() { String::new() } else { r.extra.to_string() };
    for part in [&[r.kind as u8, u8::from(r.private)][..], &r.source.to_le_bytes(), &r.voice.to_le_bytes(), &numbers, r.parent.as_deref().unwrap_or_default().as_bytes(),
        r.text.as_bytes(), r.run.as_bytes(), extra.as_bytes(), &r.words] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part);
    }
    h.finalize()[..12].iter().map(|b| format!("{b:02x}")).collect()
}

struct Old {
    no: i64,
    id: String,
    text: String,
    start: f64,
    stop: f64,
    hash: String,
}

/// Lines and shots keep the ID they had: by the same words nearest in time, then by most of the same moment.
fn inherit(rows: &mut [Row], old: &[Old], stem: &str) {
    let mut by_text: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, o) in old.iter().enumerate() { by_text.entry(&o.text).or_default().push(i) }
    let mut free = vec![true; old.len()];
    // The closest pairs first, so a new line with the same words does not take the ID of the old one.
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (n, r) in rows.iter().enumerate().filter(|(_, r)| r.id.is_none() && !r.text.is_empty()) {
        let Some(list) = by_text.get(r.text.as_str()) else { continue };
        let at = list.partition_point(|i| old[*i].start < r.start);
        // "Yes." can be said hundreds of times. A few on each side are enough.
        pairs.extend(list[at.saturating_sub(8)..list.len().min(at + 8)].iter().map(|i| ((old[*i].start - r.start).abs(), n, *i)));
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    for (_, n, i) in pairs {
        if rows[n].id.is_none() && free[i] {
            free[i] = false;
            rows[n].id = Some(old[i].id.clone());
        }
    }
    let mut from = 0;
    for r in rows.iter_mut().filter(|r| r.id.is_none()) {
        while from < old.len() && (!free[from] || old[from].stop <= r.start) { from += 1 }
        let shared = |o: &Old| (o.stop.min(r.stop) - o.start.max(r.start)) / (o.stop - o.start).max(r.stop - r.start).max(1e-3);
        let best = (from..old.len()).take_while(|i| old[*i].start < r.stop).filter(|i| free[*i]).max_by(|a, b| shared(&old[*a]).total_cmp(&shared(&old[*b])));
        if let Some(i) = best.filter(|i| shared(&old[*i]) > 0.5) {
            free[i] = false;
            r.id = Some(old[i].id.clone());
        }
    }
    let mut used: HashSet<String> = old.iter().map(|o| o.id.clone()).chain(rows.iter().filter_map(|r| r.id.clone())).collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for r in rows.iter_mut().filter(|r| r.id.is_none()) {
        let (letter, what) = if r.kind == SHOT { ("s", format!("{:.3}", r.start)) } else { ("l", r.text.clone()) };
        let id = loop {
            let n = count.entry(what.clone()).or_default();
            *n += 1;
            let id = format!("{stem}.{letter}{}", short(&[&what, &n.to_string()]));
            if used.insert(id.clone()) { break id }
        };
        r.id = Some(id);
    }
}

impl Update<'_> {
    /// Make a unit hold these rows and no others. `rest` keeps the others, when the list is known to be partial.
    fn sync(&mut self, unit: &str, mut rows: Vec<Row>, rest: bool) -> Result<()> {
        let old = all(self.db, "SELECT no,id,text,start,stop,hash FROM items WHERE unit=? ORDER BY start,no", [unit], |r| {
            Ok(Old { no: r.get(0)?, id: r.get(1)?, text: r.get(2)?, start: r.get(3)?, stop: r.get(4)?, hash: r.get(5)? })
        })?;
        inherit(&mut rows, &old, unit.split_once(':').map_or(unit, |u| u.1));
        let mut before: HashMap<&str, &Old> = old.iter().map(|o| (o.id.as_str(), o)).collect();
        let mut used = HashSet::new();
        for mut r in rows {
            let mut id = r.id.take().unwrap();
            // A damaged file can use one ID twice.
            for n in 2.. {
                if used.insert(id.clone()) { break }
                id = format!("{}-{n}", id.trim_end_matches(&format!("-{}", n - 1)));
            }
            let hash = row_hash(&r);
            let was = before.remove(id.as_str());
            if was.is_some_and(|o| o.hash == hash) {
                self.tally.same += 1;
                continue;
            }
            self.touched = true;
            let extra = (!r.extra.is_null()).then(|| r.extra.to_string());
            let flat = text::flat_words(r.text.split(' '));
            let run = |q: &str, p: &[&dyn rusqlite::ToSql]| self.db.prepare_cached(q).and_then(|mut s| s.execute(p)).map_err(sql);
            let values = params![id, unit, r.kind, r.parent, r.source, r.start, r.stop, r.voice, r.private, r.text, extra, (!r.words.is_empty()).then_some(&r.words), hash];
            if let Some(o) = was {
                self.tally.changed += 1;
                let mut values = values.to_vec();
                values.push(&o.no);
                run("UPDATE items SET id=?,unit=?,kind=?,parent=?,source=?,start=?,stop=?,voice=?,private=?,text=?,extra=?,words=?,hash=? WHERE no=?", &values)?;
                run("UPDATE fts SET text=?,run=?,exact=? WHERE rowid=?", params![flat, r.run, text::sealed(&text::real(&r.text)), o.no])?;
            } else {
                self.tally.added += 1;
                run("INSERT INTO items(id,unit,kind,parent,source,start,stop,voice,private,text,extra,words,hash) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)", values)?;
                run("INSERT INTO fts(rowid,text,run,exact) VALUES(?,?,?,?)", params![self.db.last_insert_rowid(), flat, r.run, text::sealed(&text::real(&r.text))])?;
            }
        }
        for o in before.into_values().filter(|_| !rest) {
            self.drop_item(o.no)?;
        }
        Ok(())
    }

    fn drop_item(&mut self, no: i64) -> Result<()> {
        self.touched = true;
        self.tally.removed += 1;
        for q in ["DELETE FROM items WHERE no=?", "DELETE FROM fts WHERE rowid=?"] {
            self.db.prepare_cached(q).and_then(|mut s| s.execute([no])).map_err(sql)?;
        }
        Ok(())
    }

    /// The number of the recording at this path, known from any file that names it.
    fn source(&mut self, path: &str) -> Result<i64> {
        let key = key(path);
        if let Some(no) = one(self.db, "SELECT source FROM aliases WHERE key=?", [&key])? { return Ok(no) }
        self.new_source(&key, &name(path), Some(path))
    }

    fn new_source(&mut self, key: &str, name: &str, path: Option<&str>) -> Result<i64> {
        self.touched = true;
        let mut id = format!("src-{}", short(&[key]));
        for n in 2.. {
            if one::<i64>(self.db, "SELECT no FROM sources WHERE id=?", [&id])?.is_none() { break }
            id = format!("src-{}", short(&[key, &n.to_string()]));
        }
        // A day that a person gave comes back with its recording.
        let day: Option<String> = one(self.db, "SELECT day FROM given WHERE place=?", [place(key)])?;
        let from = day.as_ref().map(|_| "person");
        self.db.execute("INSERT INTO sources(id,name,path,day,day_from) VALUES(?,?,?,?,?)", params![id, name, path, day, from]).map_err(sql)?;
        let no = self.db.last_insert_rowid();
        self.alias(key, no)?;
        Ok(no)
    }

    fn alias(&self, key: &str, source: i64) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO aliases VALUES(?,?)", params![key, source]).map(|_| ()).map_err(sql)
    }

    /// Fill in what this file knows about a recording. What is not known stays as it was.
    fn about(&mut self, no: i64, kind: Option<&str>, sound: Option<bool>, seconds: Option<f64>, fps: Option<[u32; 2]>) -> Result<()> {
        let fps = fps.map(|f| format!("{}/{}", f[0], f[1]));
        let n = self.db.execute("UPDATE sources SET kind=ifnull(?1,kind), sound=ifnull(?2,sound), seconds=ifnull(?3,seconds), fps=ifnull(?4,fps) WHERE no=?5
            AND (kind IS NOT ifnull(?1,kind) OR sound IS NOT ifnull(?2,sound) OR seconds IS NOT ifnull(?3,seconds) OR fps IS NOT ifnull(?4,fps))",
            params![kind, sound, seconds, fps, no]).map_err(sql)?;
        self.touched |= n > 0;
        Ok(())
    }

    fn source_name(&self, no: i64) -> Result<String> {
        Ok(one(self.db, "SELECT name FROM sources WHERE no=?", [no])?.unwrap_or_default())
    }

    fn source_id(&self, no: i64) -> Result<String> {
        one(self.db, "SELECT id FROM sources WHERE no=?", [no])?.ok_or_else(|| "This index is damaged. Delete it and build it again.".into())
    }

    fn voice(&mut self, owner: &str, source: i64, letter: &str, id: &str, name: Option<&str>) -> Result<i64> {
        if let Some(no) = one(self.db, "SELECT no FROM voices WHERE id=?", [id])? {
            let n = self.db.prepare_cached("UPDATE voices SET name=?1 WHERE no=?2 AND name IS NOT ?1").and_then(|mut s| s.execute(params![name, no])).map_err(sql)?;
            self.touched |= n > 0;
            return Ok(no);
        }
        self.touched = true;
        self.db.execute("INSERT INTO voices(id,owner,source,letter,name) VALUES(?,?,?,?,?)", params![id, owner, source, letter, name]).map_err(sql)?;
        Ok(self.db.last_insert_rowid())
    }

    fn voices(&self, source: i64) -> Result<Option<Voices>> {
        let data: Option<String> = one(self.db, "SELECT data FROM docs WHERE kind='speakers' AND source=?", [source])?;
        data.map(|d| serde_json::from_str(&d).map_err(|_| "This index is damaged. Delete it and build it again.".into())).transpose()
    }

    /// The words of a recording from the files that are in the index now: its transcript, else its speakers file.
    fn kept_words(&self, source: i64, unit: &str) -> Result<Vec<Word>> {
        if one::<i64>(self.db, "SELECT 1 FROM docs WHERE kind='transcript' AND source=?", [source])?.is_none() {
            return Ok(all(self.db, "SELECT text,times FROM spoken WHERE source=?", [source], |r| Ok(unpack(&r.get::<_, String>(0)?, &r.get::<_, Vec<u8>>(1)?)))?.pop().unwrap_or_default());
        }
        let lines = all(self.db, "SELECT text,words FROM items WHERE unit=? ORDER BY start,no", [unit], |r| Ok(unpack(&r.get::<_, String>(0)?, &r.get::<_, Vec<u8>>(1)?)))?;
        let mut words: Vec<Word> = lines.into_iter().flatten().collect();
        words.sort_by_key(|w| w.start);
        Ok(words)
    }

    fn build_speech(&mut self, source: i64, words: Option<Vec<Word>>) -> Result<()> {
        let id = self.source_id(source)?;
        let unit = format!("speech:{id}");
        let words = match words { Some(w) => w, None => self.kept_words(source, &unit)? };
        let mut turns = self.voices(source)?.map(|v| v.turns).unwrap_or_default();
        let numbers: HashMap<String, i64> = all(self.db, "SELECT letter,no FROM voices WHERE source=?", [source], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect();
        let rows = lines(source, &words, &mut turns, |l| numbers.get(l).copied().unwrap_or(0));
        self.sync(&unit, rows, false)
    }

    /// Take in one file. Returns the ID of its document and what to remember about it. `known` is the ID, and what was
    /// remembered, of the file of this kind that was at the same place.
    fn take(&mut self, input: &Input, data: &[u8], known: Option<(&str, Option<&str>)>) -> Result<(String, Option<i64>, Option<String>)> {
        let json = || serde_json::from_slice::<Value>(data).map_err(|_| "This file is damaged, or is not a result of Studio".to_string());
        let file_key = key(&input.file.to_string_lossy());
        let recording = |own: &str| match &input.recording {
            Some(r) => Ok(r.clone()),
            None if own.is_empty() => Err("This file does not say which recording it belongs to. Add \"recording\" with its path.".to_string()),
            None => Ok(own.to_string()),
        };
        let named = |kind: &str, from: &str| input.id.clone().unwrap_or_else(|| default_id(kind, &key(from)));
        match input.kind.as_str() {
            "transcript" => {
                let t = read::transcript(data)?;
                let no = self.source(&recording(&t.source)?)?;
                self.about(no, Some(if t.video.is_some() { "video" } else { "audio" }), Some(true), Some(t.seconds).filter(|s| *s > 0.), t.video)?;
                self.speech.remove(&no);
                self.build_speech(no, Some(t.words))?;
                let missed: f64 = t.sound.missed.iter().map(|m| m[1] - m[0]).sum();
                if missed > 0. {
                    self.warnings.push(format!("{} has {} of speech with no words in its transcript. A search cannot find what is said there.", self.source_name(no)?, text::count(missed.round().max(1.) as usize, "second")));
                }
                let sound = (!t.sound.missed.is_empty() || !t.sound.noisy.is_empty()).then(|| serde_json::to_string(&t.sound)).transpose().map_err(|e| e.to_string())?;
                Ok((format!("transcript:{}", self.source_id(no)?), Some(no), sound))
            }
            "speakers" => {
                let s = read::speakers(data)?;
                let project: Option<String> = one(self.db, "SELECT project FROM info WHERE project IS NOT NULL", [])?;
                match project {
                    Some(p) if p != s.project => return Err("These speakers belong to another project. Names and voices are never shared between projects.".into()),
                    Some(_) => {}
                    None => { self.db.execute("UPDATE info SET project=?", [&s.project]).map_err(sql)?; }
                }
                let no = self.source(&recording(&s.source)?)?;
                if self.voices(no)?.is_some_and(|v| v.analysis == s.analysis && v.revision > s.revision) {
                    return Err("The index already holds a newer version of these speakers, so this one was left out".into());
                }
                self.about(no, None, Some(true), None, None)?;
                let id = self.source_id(no)?;
                let owner = format!("speakers:{id}");
                for (letter, name) in &s.names {
                    self.voice(&owner, no, letter, &format!("{id}:{letter}"), name.as_deref())?;
                }
                for (gone, letter) in all(self.db, "SELECT no,letter FROM voices WHERE owner=?", [&owner], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                    if !s.names.iter().any(|n| n.0 == letter) {
                        self.db.execute("DELETE FROM voices WHERE no=?", [gone]).map_err(sql)?;
                    }
                }
                self.speech.insert(no);
                let said = s.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                self.db.execute("INSERT OR REPLACE INTO spoken VALUES(?,?,?)", params![no, said, pack(&s.words)]).map_err(sql)?;
                let data = serde_json::to_string(&Voices { turns: s.turns, analysis: s.analysis, revision: s.revision }).map_err(|e| e.to_string())?;
                Ok((owner, Some(no), Some(data)))
            }
            "shots" => {
                let v = json()?;
                if v["preset"] != "shots" { return Err("This is not a list of shots".into()) }
                let no = self.source(&recording(v["source"].as_str().unwrap_or_default())?)?;
                self.about(no, Some("video"), None, v["duration"].as_f64(), None)?;
                let id = format!("shots:{}", self.source_id(no)?);
                self.sync(&id, read::shots(&v, no)?, false)?;
                Ok((id, Some(no), None))
            }
            "script" => {
                let mut v = json()?;
                let from = v["file"].as_str().map(str::to_string);
                if v["scenes"][0]["elements"].is_null() && v["preset"].as_str().is_some_and(|p| p.starts_with("script-")) {
                    let beside = std::fs::read(input.file.with_file_name("script.json")).map_err(|_| "This script result is incomplete. Its script.json is missing.")?;
                    v = serde_json::from_slice(&beside).map_err(|_| "The script.json of this result is damaged")?;
                }
                if from.is_none() && input.id.is_none() { return Err("Give this script an \"id\", or choose the receipt.json beside it. A script.json does not say which script it came from.".into()) }
                // The same script read again keeps the ID it was given.
                let same = known.filter(|k| input.id.is_none() && k.1 == from.as_deref()).map(|k| k.0.to_string());
                let id = same.unwrap_or_else(|| named("scr", from.as_deref().unwrap_or(&file_key)));
                self.claim(&id, "script")?;
                let mut said = HashSet::new();
                let rows = read::script(&v, &id, |who| {
                    let voice = format!("{id}:{}", who.to_uppercase());
                    said.insert(voice.clone());
                    self.voice(&id, 0, who, &voice, Some(who))
                })?;
                self.sync(&id, rows, false)?;
                for (no, voice) in all(self.db, "SELECT no,id FROM voices WHERE owner=?", [&id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
                    if !said.contains(&voice) { self.db.execute("DELETE FROM voices WHERE no=?", [no]).map_err(sql)?; }
                }
                Ok((id, None, from))
            }
            "library" => {
                let v = json()?;
                let (Some(clips), Some(library)) = (v["clips"].as_array(), v["library"].as_str()) else { return Err("Choose the result of a library search".into()) };
                let base = default_id("lib", &key(library));
                let mut rows = Vec::new();
                for c in clips { rows.extend(read::asset(&base, c, self.clip(&base, c)?)?) }
                let (offset, total) = (v["offset"].as_u64().unwrap_or(0), v["total"].as_u64().unwrap_or(0));
                let searched = v["query"].as_object().is_some_and(|q| !q.is_empty());
                let partial = searched || (clips.len() as u64) < total;
                if partial {
                    self.warnings.push(format!("{} holds {} of the library's clips, so clips that are gone from the library could not be told from clips that are not listed. Nothing was taken out.", name(&file_key), clips.len()));
                }
                self.sync(&base, rows, partial)?;
                Ok((if partial { format!("{base}.{}", short(&[&v["query"].to_string(), &offset.to_string()])) } else { base }, None, None))
            }
            _ => {
                let v = json()?;
                let id = known.filter(|_| input.id.is_none()).map_or_else(|| named("edit", &file_key), |k| k.0.to_string());
                self.claim(&id, "edit")?;
                let mut rows = Vec::new();
                for e in edits(&v, &id)? {
                    rows.extend(read::edit(&e, |a| self.edit_source(&id, a))?);
                }
                self.sync(&id, rows, false)?;
                Ok((id, None, None))
            }
        }
    }

    /// An ID a person chose may only stand for one kind of file.
    fn claim(&self, id: &str, kind: &str) -> Result<()> {
        match one::<String>(self.db, "SELECT kind FROM docs WHERE id=?", [id])? {
            Some(k) if k != kind => Err(format!("\"{id}\" is already the ID of a {k}. Choose another one.")),
            _ => Ok(()),
        }
    }

    /// The media of an edit. A file that was never linked is known by its place in that edit only.
    fn edit_source(&mut self, doc: &str, a: &Value) -> Result<i64> {
        let no = match a["path"].as_str() {
            Some(p) => self.source(p)?,
            None => {
                let key = format!("{doc}:{}", a["id"].as_str().unwrap_or_default());
                match one(self.db, "SELECT source FROM aliases WHERE key=?", [&key])? {
                    Some(no) => no,
                    None => self.new_source(&key, &name(a["name"].as_str().unwrap_or("Unknown media")), None)?,
                }
            }
        };
        let kind = a["kind"].as_str().filter(|k| ["video", "audio", "image"].contains(k));
        let fps = read::rate(&a["nativeRate"]).or_else(|| read::rate(&a["fps"]));
        self.about(no, kind, a["audio"].as_array().map(|x| !x.is_empty()), a["duration"].as_f64().filter(|_| kind != Some("image")), fps)?;
        Ok(no)
    }

    /// The recording of a library clip. The library knows a clip that moved, so its ID holds.
    fn clip(&mut self, library: &str, c: &Value) -> Result<i64> {
        let bad = "This library list cannot be read";
        let path = c["path"].as_str().ok_or(bad)?;
        let (own, place) = (format!("{library}:{}", c["id"].as_i64().ok_or(bad)?), key(path));
        let known: Option<i64> = one(self.db, "SELECT source FROM aliases WHERE key=?", [&own])?;
        let there: Option<i64> = one(self.db, "SELECT source FROM aliases WHERE key=?", [&place])?;
        let taken = |no: i64| one::<i64>(self.db, "SELECT 1 FROM aliases WHERE source=? AND key<>? AND key GLOB ?", params![no, own, format!("{library}:*")]);
        let no = match (known, there) {
            (Some(a), Some(b)) if a == b => a,
            (Some(a), None) => {
                self.touched = true;
                self.db.execute("UPDATE sources SET path=?,name=? WHERE no=?", params![path, name(path), a]).map_err(sql)?;
                a
            }
            (Some(a), Some(b)) => {
                // Another file's results were read from this place before the library said that this clip moved there.
                self.warnings.push(format!("{} and {} may be the same recording. Both were kept.", self.source_id(a)?, self.source_id(b)?));
                a
            }
            // Another clip used to be at this place.
            (None, Some(b)) if taken(b)?.is_some() => self.new_source(&place, &name(path), Some(path))?,
            (None, Some(b)) => b,
            (None, None) => self.new_source(&place, &name(path), Some(path))?,
        };
        if known.is_none() || there.is_none() {
            self.alias(&own, no)?;
            self.alias(&place, no)?;
        }
        let sound = if c["kind"] == "image" { Some(false) } else { c["channels"].as_u64().map(|n| n > 0).or(c["problem"].is_null().then_some(false)) };
        self.about(no, c["kind"].as_str(), sound, c["seconds"].as_f64(), read::rate(&c["fps"]))?;
        if let Some(at) = c["recorded_at"].as_str() {
            // The library falls back to the date of the file and does not say when it did. A date that differs from the
            // file's date now proves nothing, since the file may have been copied since.
            let day: Option<String> = self.db.query_row("SELECT date(?,'localtime')", [at], |r| r.get(0)).map_err(sql)?;
            let file: Option<i64> = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
            let taken: Option<i64> = self.db.query_row("SELECT unixepoch(?)", [at], |r| r.get(0)).map_err(sql)?;
            let from = match (file, taken) { (Some(f), Some(t)) if (f - t).abs() > 2 => "library", (Some(_), _) => "file", _ => "library" };
            let n = self.db.execute("UPDATE sources SET day=?1,day_from=?2 WHERE no=?3 AND day_from IS NOT 'person' AND (day IS NOT ?1 OR day_from IS NOT ?2)", params![day, from, no]).map_err(sql)?;
            // Kept beside the day even where a person gave the day, since it may be the same one.
            let time = self.db.execute("UPDATE sources SET taken=strftime('%Y-%m-%dT%H:%M:%SZ',?1) WHERE no=?2 AND taken IS NOT strftime('%Y-%m-%dT%H:%M:%SZ',?1)", params![at, no]).map_err(sql)?;
            self.touched |= n + time > 0;
        }
        Ok(no)
    }

    /// Forget one file and everything that only it said.
    fn forget(&mut self, id: &str) -> Result<bool> {
        let Some((kind, source)) = all(self.db, "SELECT kind,source FROM docs WHERE id=?", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)))?.pop() else { return Ok(false) };
        self.db.execute("DELETE FROM docs WHERE id=?", [id]).map_err(sql)?;
        self.clear(id, &kind, source)?;
        Ok(true)
    }

    /// Take out what only a document that is no longer listed said. What the other documents say stays.
    fn clear(&mut self, id: &str, kind: &str, source: Option<i64>) -> Result<()> {
        self.touched = true;
        match (kind, source) {
            ("transcript", Some(no)) => { self.speech.insert(no); self.lost.insert(no); }
            ("speakers", Some(no)) => {
                self.db.execute("DELETE FROM voices WHERE owner=?", [id]).map_err(sql)?;
                self.db.execute("DELETE FROM spoken WHERE source=?", [no]).map_err(sql)?;
                self.speech.insert(no);
            }
            ("library", _) => {
                let unit = id.split('.').next().unwrap();
                if one::<i64>(self.db, "SELECT 1 FROM docs WHERE kind='library' AND (id=?1 OR id GLOB ?1||'.*')", [unit])?.is_none() { self.sync(unit, vec![], false)? }
            }
            _ => {
                self.db.execute("DELETE FROM voices WHERE owner=?", [id]).map_err(sql)?;
                self.sync(id, vec![], false)?;
            }
        }
        Ok(())
    }

    /// Recordings that nothing speaks of any more go. The others can be found by name.
    fn sources(&mut self) -> Result<()> {
        for (key, day) in all(self.db, "SELECT a.key,s.day FROM sources s JOIN aliases a ON a.source=s.no WHERE s.day_from='person'", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            self.db.execute("INSERT OR REPLACE INTO given VALUES(?,?)", params![place(&key), day]).map_err(sql)?;
        }
        self.db.execute_batch("DELETE FROM sources WHERE no NOT IN (SELECT source FROM items WHERE kind<>4) AND no NOT IN (SELECT source FROM docs WHERE source IS NOT NULL);
            DELETE FROM aliases WHERE source NOT IN (SELECT no FROM sources)").map_err(sql)?;
        let rows = all(self.db, "SELECT no,id,name,seconds FROM sources", [], |r| Ok(Row {
            id: Some(r.get(1)?), kind: SOURCE, source: r.get(0)?, stop: r.get::<_, Option<f64>>(3)?.unwrap_or(0.), text: r.get(2)?, ..Row::default()
        }))?;
        let tally = std::mem::take(&mut self.tally);
        self.sync("sources", rows, false)?;
        self.tally = Tally { same: tally.same, added: tally.added + self.tally.added, changed: tally.changed + self.tally.changed, removed: tally.removed + self.tally.removed };
        Ok(())
    }
}

/// A place that is remembered without saying where it is.
fn place(key: &str) -> String {
    Sha256::digest(key).iter().map(|b| format!("{b:02x}")).collect()
}

fn inputs(config: &Value) -> Result<Vec<Input>> {
    let list = config["inputs"].as_array().ok_or("inputs must be a list of files")?;
    list.iter().map(|v| {
        only(v, "An input", &["kind", "file", "id", "recording"])?;
        let kind = v["kind"].as_str().filter(|k| INPUTS.contains(k)).ok_or_else(|| format!("Say what each input is: {}", INPUTS.join(", ")))?;
        let file = local_path(&v["file"])?;
        let id = match &v["id"] {
            Value::Null => None,
            i => Some(i.as_str().filter(|i| i.len() <= 64 && plain_id(i) && ["script", "edit"].contains(&kind))
                .ok_or("Only scripts and edits take an id, of up to 64 letters, digits, - and _")?.to_string()),
        };
        let recording = if v["recording"].is_null() { None } else { Some(local_path(&v["recording"])?.to_string_lossy().into_owned()) };
        Ok(Input { kind: kind.into(), file, id, recording })
    }).collect()
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only(config, "An index update", &["index", "title", "inputs", "remove", "dates", "thorough"])?;
    let begin = Instant::now();
    let thorough = flag(config, "thorough")?;
    let given = if config["inputs"].is_null() { None } else { Some(inputs(config)?) };
    let remove = store::texts(&config["remove"], "remove")?;
    let (mut db, new) = store::open(output, config, true)?;
    let t = store::begin(&mut db, true)?;
    let mut u = Update { db: &t, tally: Tally::default(), warnings: vec![], speech: BTreeSet::new(), lost: BTreeSet::new(), touched: false };
    if let Some(title) = config["title"].as_str() {
        u.touched |= t.execute("UPDATE info SET title=?1 WHERE title<>?1", [title.trim()]).map_err(sql)? > 0;
    }
    let mut removed = Vec::new();
    for id in &remove {
        if !u.forget(id)? { return Err(format!("There is no document called \"{id}\" in this index. Nothing was changed.")) }
        removed.push(id);
    }
    // With no list, look again at every file the index was made from.
    let mut list = match given {
        Some(l) => l,
        // A recording that a person gave still holds. Any other is read from the file again, since it may have changed.
        None => all(&t, "SELECT kind,file,id,given FROM docs", [], |r| {
            let kind: String = r.get(0)?;
            let id = Some(r.get::<_, String>(2)?).filter(|_| kind == "script" || kind == "edit");
            Ok(Input { kind, file: r.get::<_, String>(1)?.into(), id, recording: r.get(3)? })
        })?,
    };
    // The library first, since it knows what moved. Speakers before the words they say.
    let order = ["library", "speakers", "transcript", "shots", "script", "edit"];
    list.sort_by_key(|i| order.iter().position(|o| *o == i.kind));
    let (mut done, mut unchanged, mut problems, mut missing) = (vec![], 0, vec![], vec![]);
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<Input> = list.into();
    while let Some(input) = queue.pop_front() {
        let file = input.file.to_string_lossy().into_owned();
        let place = key(&file);
        let known = all(&t, "SELECT id,size,modified,hash,kind,source,CASE kind WHEN 'script' THEN data END FROM docs WHERE key=?", [&place], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<i64>>(5)?, r.get::<_, Option<String>>(6)?))
        })?.pop();
        let same_id = known.as_ref().is_some_and(|k| k.4 == input.kind && input.id.as_ref().is_none_or(|i| *i == k.0));
        if media_file(&json!(file)).is_err() {
            // Job folders are often thrown away. What was read from them stays.
            if known.is_some() { missing.push(json!({"id": known.unwrap().0, "file": file})) } else { problems.push(json!({"file": file, "problem": "This file is not there"})) }
            continue;
        }
        let stat = || std::fs::metadata(&input.file).map(|m| (m.len() as i64, m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64)));
        let read = stat().and_then(|s| Ok((s, if !thorough && same_id && known.as_ref().is_some_and(|k| (k.1, k.2) == s) { None } else { Some(std::fs::read(&input.file)?) })));
        let ((size, modified), data) = match read {
            Ok(r) => r,
            Err(e) => { problems.push(json!({"file": file, "problem": media_core::plain(&input.file, &e)})); continue }
        };
        let Some(data) = data else { unchanged += 1; continue };
        let hash: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if same_id && known.as_ref().is_some_and(|k| k.3 == hash) {
            t.execute("UPDATE docs SET size=?,modified=? WHERE key=?", params![size, modified, place]).map_err(sql)?;
            unchanged += 1;
            continue;
        }
        // One bad file must not spoil the others, or leave half of itself behind.
        t.execute_batch("SAVEPOINT file").map_err(sql)?;
        let (speech, warned) = (u.speech.clone(), u.warnings.len());
        let before = known.as_ref().filter(|k| k.4 == input.kind).map(|k| (k.0.as_str(), k.6.as_deref()));
        match u.take(&input, &data, before) {
            Ok((id, _, _)) if seen.contains(&id) => return Err(format!("Two of the files given are both {} ({}). Choose one. Nothing was changed.", describe(&input.kind), name(&file))),
            Ok((id, source, data)) => {
                // The new document is listed before the old one is cleared, since both may hold the same things.
                t.execute("INSERT OR REPLACE INTO docs VALUES(?,?,?,?,?,?,?,?,?,?)", params![id, input.kind, place, file, size, modified, hash, source, data, input.recording]).map_err(sql)?;
                if let Some(k) = known.filter(|k| k.0 != id) {
                    if k.4 == input.kind && matches!(k.4.as_str(), "edit" | "script") {
                        u.warnings.push(format!("{} had the ID {}. It is now {id}, so what was saved with the old ID no longer leads anywhere.", name(&file), k.0));
                    }
                    u.clear(&k.0, &k.4, k.5)?;
                }
                t.execute_batch("RELEASE file").map_err(sql)?;
                u.touched = true;
                done.push(json!({"id": id, "kind": input.kind}));
                seen.insert(id);
            }
            Err(e) => {
                t.execute_batch("ROLLBACK TO file; RELEASE file").map_err(sql)?;
                u.speech = speech;
                u.warnings.truncate(warned);
                problems.push(json!({"file": file, "problem": e}));
            }
        }
    }
    for source in std::mem::take(&mut u.speech) { u.build_speech(source, None)? }
    for source in std::mem::take(&mut u.lost) {
        if one::<i64>(&t, "SELECT 1 FROM spoken WHERE source=?1 AND NOT EXISTS (SELECT 1 FROM docs WHERE kind='transcript' AND source=?1)", [source])?.is_some() {
            u.warnings.push(format!("The words of {} now come from its speakers file. Take that out too to remove them.", u.source_name(source)?));
        }
    }
    dates(&mut u, &config["dates"])?;
    if u.touched {
        u.sources()?;
        crate::query::save_map(&t)?;
        // Merging the word lists makes later searches faster. It is only worth it after a large change.
        let total: usize = one::<i64>(&t, "SELECT count(*) FROM items", [])?.unwrap_or(0) as usize;
        if (u.tally.added + u.tally.changed) * 4 > total { t.execute("INSERT INTO fts(fts) VALUES('optimize')", []).map_err(sql)?; }
        t.execute("UPDATE info SET revision=revision+1", []).map_err(sql)?;
    }
    let counts: serde_json::Map<String, Value> = all(&t, "SELECT kind,count(*) FROM items GROUP BY kind", [], |r| Ok((KINDS[r.get::<_, usize>(0)?].to_string(), json!(r.get::<_, i64>(1)?))))?.into_iter().collect();
    let documents = all(&t, "SELECT id,kind,file FROM docs ORDER BY kind,id", [], |r| Ok(json!({"id": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "file": r.get::<_, String>(2)?})))?;
    let (Tally { added, changed, removed: gone, same }, warnings, touched) = (std::mem::take(&mut u.tally), std::mem::take(&mut u.warnings), u.touched);
    let revision = store::revision(&t)?;
    t.commit().map_err(sql)?;
    Ok(json!({"preset": "index-update", "index": config["index"], "new_index": new, "revision": revision, "updated": touched,
        "read": done, "unchanged_files": unchanged, "missing_files": missing, "removed_documents": removed, "problems": problems, "warnings": warnings,
        "items": {"added": added, "changed": changed, "removed": gone, "looked_at_and_same": same}, "counts": counts, "documents": documents,
        "seconds": round(begin.elapsed().as_secs_f64())}))
}

fn describe(kind: &str) -> &'static str {
    match kind {
        "transcript" => "the transcript of one recording",
        "speakers" => "the speakers of one recording",
        "shots" => "the shots of one recording",
        "script" => "the same script",
        "library" => "the same library list",
        _ => "the same edit",
    }
}

/// Days a person gives. They beat what a file says.
fn dates(u: &mut Update, list: &Value) -> Result<()> {
    if list.is_null() { return Ok(()) }
    for d in list.as_array().ok_or("dates must be a list")? {
        only(d, "A date", &["recording", "day"])?;
        let which = d["recording"].as_str().ok_or("Each date needs a recording, as its path or its ID")?;
        let no: i64 = one(u.db, "SELECT no FROM sources WHERE id=?1 UNION ALL SELECT source FROM aliases WHERE key=?2 LIMIT 1", [which, &key(which)])?
            .ok_or_else(|| format!("{} is not in this index. Nothing was changed.", name(which)))?;
        let day = crate::query::day(u.db, &d["day"])?;
        let n = u.db.execute("UPDATE sources SET day=?1,day_from='person' WHERE no=?2 AND (day IS NOT ?1 OR day_from IS NOT 'person')", params![day, no]).map_err(sql)?;
        u.touched |= n > 0;
    }
    Ok(())
}
