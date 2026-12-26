//! Which files an export needs, and whether they are still the files the edit was made with.
use crate::{ff, list, local_path, picture, plural, renderer::Renderer, round, text, Result};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    hash::{DefaultHasher, Hasher},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, UNIX_EPOCH},
};

/// The paths that the person has linked, by media ID.
pub fn links(entries: &Value) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for e in list(entries, "entries")? {
        let id = e["id"].as_str().ok_or("Each entry needs the id of a media item")?;
        local_path(&e["path"])?;
        out.insert(id.into(), e["path"].clone());
    }
    Ok(out)
}

/// One name for each file, whatever it was added as: the same path, or a copy with the same contents.
pub fn identities(files: &[(String, PathBuf)]) -> HashMap<String, String> {
    let real: Vec<(&String, PathBuf, u64)> = files.iter().filter_map(|(id, p)| { let p = std::fs::canonicalize(p).ok()?; let size = std::fs::metadata(&p).ok()?.len(); Some((id, p, size)) }).collect();
    let mut one: Vec<(&Path, u64)> = real.iter().map(|r| (r.1.as_path(), r.2)).collect();
    one.sort();
    one.dedup();
    let mut contents = Contents::default();
    let mut first: HashMap<&Path, &Path> = HashMap::new();
    for (i, (path, size)) in one.iter().enumerate() {
        let copy = one[..i].iter().find(|o| o.1 == *size && *first[o.0] == *o.0 && contents.same(o.0, path) == Some(true));
        first.insert(path, copy.map_or(*path, |o| o.0));
    }
    real.iter().map(|(id, p, _)| ((*id).clone(), first[p.as_path()].to_string_lossy().into_owned())).collect()
}

/// Whether files hold the same bytes. Remembers each file's size, a hash of its first, middle and last part, and each full comparison.
#[derive(Default)]
pub struct Contents {
    sizes: HashMap<PathBuf, Option<u64>>,
    samples: HashMap<PathBuf, Option<u64>>,
    whole: HashMap<(PathBuf, PathBuf), Option<bool>>,
}

const PART: u64 = 1 << 20;

impl Contents {
    /// Nothing when one of them cannot be read. A yes always comes from every byte of both.
    pub fn same(&mut self, a: &Path, b: &Path) -> Option<bool> {
        let mut size = |p: &Path| *self.sizes.entry(p.into()).or_insert_with(|| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len()));
        let size = (size(a)?, size(b)?);
        if size.0 != size.1 { return Some(false) }
        // Cameras cut long takes into files of one size, so small samples come before a full comparison.
        let mut sample = |p: &Path| *self.samples.entry(p.into()).or_insert_with(|| sample(p, size.0).ok());
        if sample(a)? != sample(b)? { return Some(false) }
        *self.whole.entry((a.into(), b.into())).or_insert_with(|| alike(a, b, size.0).ok())
    }
}

fn part(file: &mut File, at: u64, into: &mut Vec<u8>) -> std::io::Result<()> {
    into.clear();
    file.seek(SeekFrom::Start(at))?;
    file.take(PART).read_to_end(into).map(|_| ())
}

fn sample(path: &Path, size: u64) -> std::io::Result<u64> {
    let (mut file, mut bytes, mut hash) = (File::open(path)?, Vec::new(), DefaultHasher::new());
    for at in [0, size / 2, size.saturating_sub(PART)] {
        part(&mut file, at, &mut bytes)?;
        hash.write(&bytes);
    }
    Ok(hash.finish())
}

fn alike(a: &Path, b: &Path, size: u64) -> std::io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut p, mut q) = (Vec::new(), Vec::new());
    for at in (0..size).step_by(PART as usize) {
        part(&mut a, at, &mut p)?;
        part(&mut b, at, &mut q)?;
        if p != q { return Ok(false) }
    }
    Ok(true)
}

/// One media item that the export uses.
struct Need<'a> {
    asset: &'a Value,
    /// First moment on the timeline, in frames.
    at: i64,
    clips: usize,
    /// The parts of the source that the edit shows, and plays from each sound track, in seconds.
    used: Vec<(Part, f64, f64)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Part { Picture, Sound(i64) }

pub struct Media {
    /// Every item with a problem, and every item that is fine.
    pub rows: Vec<Value>,
    pub problems: usize,
    pub unsure: usize,
    /// Share of the used footage that was decoded, from 0 to 1.
    pub read: f64,
}

pub fn fps(pair: &Value) -> f64 {
    pair[0].as_f64().unwrap_or(30.) / pair[1].as_f64().unwrap_or(1.)
}

fn rate(v: &Value) -> Option<f64> {
    let (a, b) = v.as_str()?.split_once('/').unwrap_or((v.as_str()?, "1"));
    Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?).filter(|r| r.is_finite() && *r > 0.)
}

/// `slots` comes from the renderer, so hidden, muted and unrouted clips are already gone.
pub fn check(renderer: &Renderer, folder: &Path, movie: &Value, links: &Map<String, Value>, plan: &Value, seconds: f64) -> Result<Media> {
    let fps = fps(&plan["fps"]);
    let clips: HashMap<&str, &Value> = list(&movie["clips"], "clips")?.iter().filter_map(|c| Some((c["id"].as_str()?, c))).collect();
    let assets: HashMap<&str, &Value> = list(&movie["assets"], "assets")?.iter().filter_map(|a| Some((a["id"].as_str()?, a))).collect();
    let mut needs: BTreeMap<&str, Need> = BTreeMap::new();
    for slot in list(&plan["slots"], "slots")? {
        let (Some(id), Some(c)) = (slot[2].as_str(), slot[0].as_str().and_then(|i| clips.get(i))) else { continue };
        let at = c["at"].as_i64().unwrap_or(0);
        let need = needs.entry(id).or_insert(Need { asset: assets[id], at, clips: 0, used: vec![] });
        need.at = need.at.min(at);
        need.clips += 1;
        let (from, speed) = (c["src"].as_f64().unwrap_or(0.), c["speed"].as_f64().unwrap_or(1.));
        let to = from + (c["n"].as_f64().unwrap_or(1.) - 1.) * speed / fps;
        if slot[3] == true { need.used.push((Part::Picture, from, to)) }
        if slot[4] == true { need.used.push((Part::Sound(c["audioTrack"].as_i64().unwrap_or(0)), from, to)) }
    }
    let mut rows: BTreeMap<&str, Value> = BTreeMap::new();
    let mut there: Vec<(String, String)> = Vec::new();
    for (id, need) in &needs {
        let called = match text(need.asset, "name") {
            "" => links.get(*id).and_then(Value::as_str).map(|p| picture::name(Path::new(p))).unwrap_or_default(),
            name => name.to_string(),
        };
        let mut row = json!({"id": id, "name": called, "status": "ok", "clips": need.clips, "first_at": round(need.at as f64 / fps), "first_frame": need.at,
            "path": links.get(*id), "why": []});
        let known = need.asset["size"].is_u64() && !text(need.asset, "modified").is_empty();
        match links.get(*id).map(|p| (p, local_path(p))) {
            None => problem(&mut row, "missing", "It is not linked to a file. Relink it."),
            Some((_, Err(e))) => problem(&mut row, "missing", &e),
            Some((path, Ok(file))) => match std::fs::metadata(&file) {
                Err(_) if !file.ancestors().last().is_some_and(Path::exists) => problem(&mut row, "missing", "Its drive is not connected."),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => problem(&mut row, "missing", "The file is not there any more. It was moved, renamed or deleted."),
                Err(e) => problem(&mut row, "missing", &media_core::plain(&file, &e)),
                Ok(m) if !m.is_file() => problem(&mut row, "missing", "This is not a file."),
                Ok(now) => {
                    if let Some(was) = need.asset["size"].as_u64().filter(|s| *s != now.len()) {
                        problem(&mut row, "changed", &format!("Its size was {was} bytes when it was added and is {} now.", now.len()));
                    }
                    let stamp = now.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos().to_string());
                    if known && stamp.as_deref() != need.asset["modified"].as_str() {
                        // Every reason so far is about its size, so nothing yet says what became of its contents.
                        let same = row["status"] == "ok";
                        problem(&mut row, "changed", if same { "Its date is different from when it was added, but its size is the same. It may have been replaced, or only copied or restored. Look at it before you export." } else { "Its date is different too." });
                    }
                    there.push((id.to_string(), path.as_str().unwrap().to_string()));
                }
            },
        }
        if !known {
            row["cannot_tell"] = json!("The edit kept no size and date for this file, so a replaced file can go unseen.");
        }
        rows.insert(id, row);
    }
    // What the renderer's own reader sees now, against what it saw when the file was added.
    for seen in renderer.inspect(folder, &there)? {
        let Some((id, need)) = seen["id"].as_str().and_then(|i| needs.get_key_value(i)) else { continue };
        let row = rows.get_mut(id).unwrap();
        if let Some(e) = seen["error"].as_str() {
            problem(row, "unreadable", e);
            continue;
        }
        for (key, what) in [("width", "width"), ("height", "height"), ("fps", "frame rate"), ("codec", "codec"), ("kind", "type")] {
            let (was, now) = (&need.asset[key], &seen[key]);
            if !was.is_null() && was != now {
                problem(row, "changed", &format!("Its {what} was {} and is {} now.", plain(was), plain(now)));
            }
        }
        if let (Some(was), Some(now)) = (need.asset["duration"].as_f64(), seen["duration"].as_f64()) {
            if (was - now).abs() > 0.05 {
                problem(row, "changed", &format!("It was {was:.2} seconds long and is {now:.2} now."));
            }
        }
        if let (Some(was), Some(now)) = (need.asset["audio"].as_array(), seen["audio"].as_array()) {
            if was.len() != now.len() {
                problem(row, "changed", &format!("It had {} and has {} now.", plural(was.len(), "sound track"), now.len()));
            }
        }
    }
    let read = read_used(&needs, &there, &mut rows, seconds);
    let mut rows: Vec<Value> = rows.into_values().collect();
    rows.sort_by_key(|r| (r["status"] == "ok", r["first_frame"].as_i64()));
    Ok(Media { problems: rows.iter().filter(|r| r["status"] != "ok").count(), unsure: rows.iter().filter(|r| !r["cannot_tell"].is_null()).count(), read, rows })
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), |s| if s.is_empty() { "unknown".into() } else { s.into() })
}

/// The frame rate of a file whose frames all last equally long. The same rate can be written as 24 or 24/1.
pub fn steady(asset: &Value) -> Option<f64> {
    rate(&asset["fps"]).filter(|r| rate(&asset["nativeRate"]).is_some_and(|n| (n - r).abs() < 1e-6))
}

/// The first problem names the status. Later ones only add their reason.
fn problem(row: &mut Value, status: &str, why: &str) {
    if row["status"] == "ok" {
        row["status"] = json!(status);
    }
    row["why"].as_array_mut().unwrap().push(json!(why));
}

/// One stretch of a source, short enough to stop between two of them.
struct Piece<'a> { id: &'a str, file: &'a Path, part: Part, from: f64, to: f64, last: bool, still: bool, rate: Option<f64> }

/// Decode what the edit uses, with the same strictness as the export. Damage in the middle of a file shows nowhere else.
/// Returns how much of it was read before the time ran out.
fn read_used(needs: &BTreeMap<&str, Need>, there: &[(String, String)], rows: &mut BTreeMap<&str, Value>, seconds: f64) -> f64 {
    const LONG: f64 = 60.;
    let mut pieces = Vec::new();
    for (id, path) in there {
        let need = &needs[id.as_str()];
        // A file that cannot be opened has its reason already.
        if rows[id.as_str()]["status"] == "unreadable" { continue }
        let still = need.asset["kind"] == "image";
        let rate = steady(need.asset);
        let mut used = need.used.clone();
        used.sort_by(|a, b| track(a.0).cmp(&track(b.0)).then(a.1.total_cmp(&b.1)));
        let mut spans: Vec<(Part, f64, f64)> = Vec::new();
        for (part, from, to) in used {
            match spans.last_mut() {
                Some(s) if s.0 == part && from <= s.2 + 1. => s.2 = s.2.max(to),
                _ => spans.push((part, from, to)),
            }
        }
        for (part, from, to) in spans {
            let mut at = from;
            loop {
                let end = if to - at < LONG * 1.5 { to } else { at + LONG };
                pieces.push(Piece { id, file: Path::new(path), part, from: at, to: end, last: end == to, still, rate });
                if end == to || still { break }
                at = end;
            }
        }
    }
    // Pictures and the end of each stretch first: they are quick, and a copy that stopped halfway shows there.
    pieces.sort_by_key(|p| !(p.still || p.last));
    let size = |p: &Piece| if p.still { 1. } else { p.to - p.from + 1. };
    let all: f64 = pieces.iter().map(size).sum();
    let until = Instant::now() + Duration::from_secs_f64(seconds);
    let work = Mutex::new(pieces.iter());
    let found = Mutex::new((0., Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| loop {
                if seconds == 0. || Instant::now() >= until { break }
                let Some(p) = work.lock().unwrap().next() else { break };
                let why = decode(p);
                let mut found = found.lock().unwrap();
                found.0 += size(p);
                if let Some(why) = why { found.1.push((p.id, why)) }
            });
        }
    });
    let (read, mut why) = found.into_inner().unwrap();
    why.sort();
    for (id, why) in why {
        let row = rows.get_mut(id).unwrap();
        // One damaged place is enough to know. A list of them helps nobody.
        if row["status"] != "unreadable" { problem(row, "unreadable", &why) }
    }
    if all > 0. { (read / all).min(1.) } else { 1. }
}

fn track(p: Part) -> i64 {
    match p { Part::Picture => -1, Part::Sound(n) => n }
}

/// FFmpeg says why it cannot read a file. When it stops without a word, something stopped FFmpeg, so ask once more.
fn listen(mut c: std::process::Command) -> Option<std::process::Output> {
    let first = c.output().ok()?;
    if first.status.success() || !first.stderr.is_empty() { Some(first) } else { c.output().ok() }
}

/// Give decoded frames to an output that has no complaints of its own, so the log holds only what reading
/// reported. Joined recordings can have two frames on one moment, or a moment that goes back, and FFmpeg's
/// "null" output calls that an error. `look` is a filter that sees the frames as they are in the file.
fn discard(c: &mut std::process::Command, picture: bool, look: &str) {
    let rise = "setpts='if(isnan(PREV_OUTPTS),PTS,max(PTS,PREV_OUTPTS+1))'";
    if picture { c.args(["-vf", &format!("{look}{rise}"), "-fps_mode", "passthrough"]); } else { c.args(["-af", &format!("{look}a{rise}")]); }
    c.args(["-y", "-f", "framecrc", if cfg!(windows) { "NUL" } else { "/dev/null" }]);
}

/// What is wrong with one stretch, or nothing.
fn decode(p: &Piece) -> Option<String> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-xerror", "-nostats", "-progress", "pipe:1", "-threads", "2"]);
    if p.still {
        // The export fills a damaged picture with a flat color and goes on, so here any reported error counts.
        ff::input(&mut c, p.file);
        c.args(["-map", "0:V:0", "-frames:v", "1"]);
        discard(&mut c, true, "");
        return (!listen(c).is_some_and(|o| o.status.success() && o.stderr.is_empty() && end(&o.stdout).0 > 0)).then(|| "The picture is damaged or cut short. Part of it would be missing in the export.".into());
    }
    let sound = track(p.part);
    // A file with an uneven frame rate can hold one picture for many seconds.
    let from = if p.rate.is_none() && sound < 0 { (p.from - 20.).max(0.) } else { p.from };
    let frame = p.rate.map_or(0.05, |r| 1. / r);
    let length = p.to - from + frame / 2.;
    if from > 0. { c.args(["-ss", &format!("{from:.6}")]); }
    c.args(["-t", &format!("{length:.6}")]);
    ff::input(&mut c, p.file);
    c.args(["-map", &if sound < 0 { "0:V:0".into() } else { format!("0:a:{sound}") }]);
    discard(&mut c, sound < 0, "");
    let out = listen(c)?;
    let (frames, reached) = end(&out.stdout);
    let what = if sound < 0 { "picture" } else { "sound" };
    if !out.status.success() {
        return Some(format!("The {what} is damaged between {} and {}, which the edit uses. The export would stop there.", crate::clock(from), crate::clock(p.to)));
    }
    // FFmpeg reports much damage and goes on. The export does the same, with wrong frames or noise.
    if !out.stderr.is_empty() {
        let place = format!("in the {what} between {} and {}, which the edit uses", crate::clock(from), crate::clock(p.to));
        match if from == 0. { Some(true) } else { reported(p, from, length) } {
            Some(true) => return Some(format!("Errors were reported {place}. The export may be damaged there.")),
            // Some healthy files have hardly any independent frames. Entering them can still give wrong frames.
            None => return Some(format!("Errors were reported {place}. The file may be damaged, or it may only be hard to start in the middle. This check cannot tell which. Look at that part of an export first.")),
            Some(false) => {}
        }
    }
    let short = if sound < 0 { frames == 0 || (p.rate.is_some() && reached < length - frame * 2.) } else { reached < length - 0.3 };
    short.then(|| format!("The {what} cannot be read at {}, which the edit uses. The file may be cut short or damaged.", crate::clock(p.to)))
}

/// Whether errors remain when FFmpeg starts well before a stretch. A healthy file that is entered between
/// two independent frames can give errors about frames that FFmpeg never saw. Nothing when it cannot be told.
fn reported(p: &Piece, from: f64, length: f64) -> Option<bool> {
    let sound = track(p.part);
    for lead in [20., 120.] {
        let start = (from - lead).max(0.);
        let lead = from - start;
        let mut c = ff::command("ffmpeg");
        // One thread keeps errors and frames in order.
        c.args(["-hide_banner", "-nostdin", "-v", "level+info", "-nostats", "-threads", "1"]);
        if start > 0. { c.args(["-ss", &format!("{start:.6}")]); }
        c.args(["-t", &format!("{:.6}", lead + length)]);
        ff::input(&mut c, p.file);
        c.args(["-map", &if sound < 0 { "0:V:0".into() } else { format!("0:a:{sound}") }]);
        discard(&mut c, sound < 0, if sound < 0 { "showinfo=checksum=0," } else { "ashowinfo," });
        let Some(out) = listen(c).filter(|o| o.status.success()) else { return Some(true) };
        if let Some(found) = errors_after(&String::from_utf8_lossy(&out.stderr), lead, start == 0., sound < 0) { return Some(found) }
    }
    None
}

/// Whether a log of frames has errors from the last independent frame before `lead` seconds on.
/// Nothing when that is also where the reading began, unless that is the start of the file.
fn errors_after(log: &str, lead: f64, whole: bool, picture: bool) -> Option<bool> {
    let (mut now, mut first, mut key, mut errors) = (0., None, None, Vec::new());
    for l in log.lines() {
        if l.contains("[error]") || l.contains("[fatal]") {
            errors.push(now);
        } else if let Some(t) = l.split_once("pts_time:").and_then(|(_, r)| r.split_whitespace().next()?.parse::<f64>().ok()) {
            now = t;
            first.get_or_insert(t);
            if t <= lead + 0.001 && (!picture || l.contains("iskey:1")) { key = Some(t) }
        }
    }
    // Reading runs ahead of the frames that come out, so an error is written a little early.
    let from = key.unwrap_or(0.) - 3.;
    (whole || first.zip(key).is_some_and(|(f, _)| from > f)).then(|| errors.iter().any(|t| *t >= from))
}

/// Frames and seconds that FFmpeg says it reached.
fn end(log: &[u8]) -> (u64, f64) {
    let text = String::from_utf8_lossy(log);
    let last = |key: &str| text.lines().rev().find_map(|l| l.strip_prefix(key)?.trim().parse::<f64>().ok()).unwrap_or(0.);
    (last("frame=") as u64, last("out_time_us=") / 1e6)
}

#[cfg(test)]
mod tests {
    use super::errors_after;

    #[test]
    fn errors_count_from_the_last_independent_frame_on() {
        let frame = |t: f64, key: u8| format!("[Parsed_showinfo_0 @ 0] [info] n: 0 pts: 0 pts_time:{t} i:P iskey:{key}\n");
        let error = "[h264 @ 0] [error] mmco: unref short failure\n";
        let film = |at: i32| (0..30).map(|i| format!("{}{}", if i == at { error } else { "" }, frame(i as f64, (i % 8 == 0) as u8))).collect::<String>();
        // The stretch starts at 20 and its independent frame is at 16.
        for (at, found) in [(0, false), (9, false), (18, true), (25, true), (-1, false)] {
            assert_eq!(errors_after(&film(at), 20., false, true), Some(found), "error before frame {at}");
        }
        // Only one independent frame: an error at the entry cannot be told from damage, unless the file starts there.
        let long = format!("{error}{}", (0..30).map(|i| frame(i as f64, (i == 0) as u8)).collect::<String>());
        assert_eq!((errors_after(&long, 20., false, true), errors_after(&long, 20., true, true)), (None, Some(true)));
    }
}
