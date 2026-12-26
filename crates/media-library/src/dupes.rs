//! Find files that are identical, and files that look or sound alike. This only reports: no file or library entry
//! is removed, and it never says which file to keep.
use crate::{files::{self, Stamp}, look, number, print::{self, Fit, Print, Verdict}, round, scan, store::{self, sql}, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::File,
    path::Path,
    sync::{atomic::{AtomicUsize, Ordering::Relaxed}, mpsc},
    time::{Duration, Instant},
};

/// Two clips in a group must share this much of the longer one.
const COVER: f64 = 0.7;
/// Well-rehearsed takes reach 0.967 in tests and poor copies stay above 0.98, so between them the creator decides.
const SURE: f64 = 0.975;
/// Seconds one clip may hold beside what it shares with a longer one. Copies differ by a frame or a little padding.
const SLACK: f64 = 0.75;

const COMPARED: &str = "Studio compared only some things: how the picture and the first sound track change over time, up to 16 pictures, further sound tracks both files have, and the facts listed. \
    It did not compare color depth, transparency, the words in captions, chapters or notes in the files. Look and listen before you remove anything.";
const WHOLE: &str = "Studio read every byte of these files just now, and they are the same.";
const UNCHOSEN: &str = "Studio compares only some things, so it does not say which of these files to keep.";
const NO_FIRST: &str = "Every byte is the same, so nothing in the files says which one came first.";
const SAME_FILE: &str = "These are names for one file on the disk. Removing one name frees no space, and changing the file changes it under every name.";
const REPLACED: &str = "This file was replaced after the last scan. Scan its folder again.";

struct Clip {
    id: i64,
    path: String,
    kind: String,
    size: i64,
    modified: i64,
    seconds: f64,
    width: i64,
    height: i64,
    tracks: i64,
    fps: Option<f64>,
    video: Option<String>,
    audio: Option<String>,
    sample: String,
    hash: Option<String>,
    format: String,
    /// What a scan with ffprobe stored about each track.
    facts: Option<Value>,
    date: Option<String>,
    /// The sound was read and holds nothing to hear.
    silent: bool,
}

impl Clip {
    fn view(&self) -> look::Clip<'_> {
        look::Clip { path: self.place(), width: self.width, height: self.height }
    }
    fn place(&self) -> &Path {
        Path::new(&self.path)
    }
    fn name(&self) -> Value {
        json!({"id": self.id, "path": self.path})
    }
    fn note(&self, reason: impl std::fmt::Display) -> Value {
        json!({"id": self.id, "path": self.path, "reason": reason.to_string()})
    }
    /// The library can be older than the disk, and only what is there now may be reported.
    fn current(&self) -> Result<()> {
        files::current(self.place(), self.size, self.modified)
    }
    /// The hash of the whole file as it was last read. Some samples cover every byte, so they hold it.
    fn known(&self) -> Option<&str> {
        self.hash.as_deref().or_else(|| self.sample.split_once('-').map(|s| s.1))
    }

    /// Plain facts for a person to compare. Null means the file does not say, or has none.
    fn facts(&self) -> Value {
        let told = self.facts.as_ref();
        let get = |key: &str| told.map_or(Value::Null, |f| f[key].clone());
        let pixel = told.and_then(|f| Some((f["pixel_shape"][0].as_f64()?, f["pixel_shape"][1].as_f64()?)));
        let shape = (self.width > 0 && self.height > 0).then(|| self.width as f64 / self.height as f64 * pixel.map_or(1., |p| p.0 / p.1));
        let some = |n: i64| (n > 0).then_some(n);
        json!({
            "seconds": round(self.seconds), "size": self.size, "width": some(self.width), "height": some(self.height),
            "picture_shape": shape.map(round), "pixel_shape": pixel.map(|p| round(p.0 / p.1)), "frame_rate": self.fps.map(round),
            "picture_codec": self.video, "picture_data_rate": get("picture_data_rate"), "picture_tracks": get("picture_tracks"),
            "data_rate": (self.seconds > 0.).then(|| (self.size as f64 * 8. / self.seconds).round() as i64),
            "sound_tracks": get("sound_tracks"), "first_sound_is_silent": self.audio.as_ref().map(|_| self.silent),
            "captions": get("captions"), "captions_in_picture": (get("captions_in_picture") == true).then_some(true),
            "recorded": get("recorded"), "file_date": self.date, "tracks_read": told.is_some(),
        })
    }
}

/// In an order that comes from the files, so it never matters which was scanned first.
fn clips(db: &Connection) -> Result<Vec<Clip>> {
    let mut s = db.prepare("SELECT id,path,kind,size,modified,ifnull(seconds,0),ifnull(width,0),ifnull(height,0),ifnull(tracks,0),fps,video,audio,sample,hash,
        concat_ws(' ',width||'x'||height,video,audio),facts,strftime('%Y-%m-%dT%H:%M:%SZ',modified/1000,'unixepoch') FROM clips WHERE missing=0 AND problem IS NULL AND size>0
        ORDER BY width*height DESC,fps DESC,channels DESC,size DESC,sample,key").map_err(sql)?;
    let rows = s.query_map([], |r| Ok(Clip { id: r.get(0)?, path: r.get(1)?, kind: r.get(2)?, size: r.get(3)?, modified: r.get(4)?, seconds: r.get(5)?, width: r.get(6)?, height: r.get(7)?,
        tracks: r.get(8)?, fps: r.get(9)?, video: r.get(10)?, audio: r.get(11)?, sample: r.get(12)?, hash: r.get(13)?, format: r.get(14)?,
        facts: r.get::<_, Option<String>>(15)?.and_then(|f| serde_json::from_str(&f).ok()), date: r.get(16)?, silent: false }))
        .and_then(|r| r.collect()).map_err(sql)?;
    Ok(rows)
}

/// Clips with matching size and samples, in lists of two or more.
fn same_sample(clips: &[Clip]) -> Vec<Vec<usize>> {
    let mut alike: BTreeMap<(i64, &str), Vec<usize>> = BTreeMap::new();
    for (i, c) in clips.iter().enumerate() { alike.entry((c.size, &c.sample)).or_default().push(i) }
    alike.into_values().filter(|v| v.len() > 1).collect()
}

/// Two names for one file on the disk are not two copies, so only the first name goes on.
/// Also returns what each of those names led to, to look at again in the end.
fn drop_other_names(clips: &mut Vec<Clip>, skipped: &mut Vec<Value>) -> (Vec<Value>, Vec<(i64, String, Stamp)>) {
    let (mut extra, mut told, mut named, mut stamps) = (HashSet::new(), Vec::new(), Vec::new(), HashMap::new());
    for list in same_sample(clips) {
        let mut met: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut unknown = Vec::new();
        for i in list {
            match File::open(&clips[i].path).and_then(|f| files::stamp(&f)) {
                Ok(stamp) => {
                    match &stamp.file { Some(file) => met.entry(file.clone()).or_default().push(i), None => unknown.push(i) }
                    stamps.insert(i, stamp);
                }
                Err(e) => {
                    skipped.push(clips[i].note(media_core::plain(clips[i].place(), &e)));
                    extra.insert(clips[i].id);
                }
            }
        }
        for names in met.values() {
            for i in &names[1..] {
                skipped.push(clips[*i].note(format!("This is another name for the same file as {}, not a copy.", clips[names[0]].path)));
                extra.insert(clips[*i].id);
            }
            if names.len() > 1 {
                told.push(json!({"clips": names.iter().map(|i| clips[*i].name()).collect::<Vec<_>>(), "reason": SAME_FILE}));
                named.extend(names.iter().map(|i| (clips[*i].id, clips[*i].path.clone(), stamps[i].clone())));
            }
        }
        for i in unknown.into_iter().skip(met.is_empty() as usize) {
            skipped.push(clips[i].note("Its disk does not say whether this is a file of its own or another name for one that is listed."));
            extra.insert(clips[i].id);
        }
    }
    clips.retain(|c| !extra.contains(&c.id));
    (told, named)
}

/// Sets of files that were the same byte for byte when each was last read. Only those with matching size and
/// samples are read in full. `prove_copies` reads them again before anything is said. A file that cannot be read,
/// or that another program can write to, is left out of the search and not guessed about.
fn exact(db: &mut Connection, clips: &mut [Clip], threads: usize) -> Result<(Vec<Vec<usize>>, Gone)> {
    let mut gone = Vec::new();
    let alike: Vec<usize> = same_sample(clips).into_iter().flatten().collect();
    let unread: Vec<usize> = alike.iter().copied().filter(|i| clips[*i].known().is_none()).collect();
    let made = spread(&unread, threads, |i| files::prove(clips[*i].place(), clips[*i].size, clips[*i].modified));
    for (i, made) in unread.into_iter().zip(made) {
        match made {
            Ok((h, _)) => {
                db.execute("UPDATE clips SET hash=? WHERE id=? AND sample=? AND modified=?", params![h, clips[i].id, clips[i].sample, clips[i].modified]).map_err(sql)?;
                clips[i].hash = Some(h);
            }
            Err(e) => gone.push((i, e)),
        }
    }
    let mut sets: BTreeMap<(i64, &str), Vec<usize>> = BTreeMap::new();
    for i in alike { if let Some(h) = clips[i].known() { sets.entry((clips[i].size, h)).or_default().push(i) } }
    Ok((sets.into_values().filter(|v| v.len() > 1).collect(), gone))
}

/// Do slow work on a list with several threads, keeping its order.
fn spread<T: Sync, R: Send>(work: &[T], threads: usize, each: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..threads.min(work.len())).map(|_| scope.spawn(|| {
            let mut mine = Vec::new();
            loop {
                let n = next.fetch_add(1, Relaxed);
                let Some(w) = work.get(n) else { return mine };
                mine.push((n, each(w)));
            }
        })).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

/// What is stored about a replaced file says nothing now, so drop it, and the next scan reads the file again.
fn forget(db: &mut Connection, c: &Clip) -> Result<()> {
    let t = store::begin(db)?;
    if t.execute("UPDATE clips SET hash=NULL,facts=NULL,modified=-1,sample='' WHERE id=? AND sample=? AND modified=?", params![c.id, c.sample, c.modified]).map_err(sql)? > 0 {
        t.execute("DELETE FROM prints WHERE clip=?", [c.id]).map_err(sql)?;
    }
    store::save(t)
}

/// Clips that are left out from here on, and why.
type Gone = Vec<(usize, String)>;

/// What each file named in the answer was when it was last read.
type Seen = Vec<(usize, Stamp)>;

/// A file can be replaced and keep its size and date, so look at the samples again too.
fn still_there(db: &mut Connection, all: &[Clip], list: &[usize], threads: usize) -> Result<(Seen, Gone)> {
    let (mut seen, mut gone) = (Vec::new(), Vec::new());
    let read = |i: &usize| {
        let (c, place) = (&all[*i], all[*i].place());
        let bad = |e| media_core::plain(place, &e);
        let stamp = File::open(place).and_then(|f| files::stamp(&f)).map_err(bad)?;
        c.current()?;
        Ok((files::sample(place, c.size as u64).map_err(bad)?, stamp))
    };
    for (i, fresh) in list.iter().zip(spread(list, threads, read)) {
        match fresh {
            Ok((s, stamp)) if s == all[*i].sample => seen.push((*i, stamp)),
            Ok(_) => { forget(db, &all[*i])?; gone.push((*i, REPLACED.into())) }
            Err(e) => gone.push((*i, e)),
        }
    }
    Ok((seen, gone))
}

/// Read every byte of files that are about to be called identical. This comes last, so nothing slow follows it.
/// Nobody can write to them until the files it returns are closed: Windows does not always give a new date to a
/// file that is written through a mapping, so the dates alone would not tell.
fn prove_copies(db: &mut Connection, all: &[Clip], sets: &[Vec<usize>], threads: usize) -> Result<(Seen, Vec<File>, Gone)> {
    let list: Vec<usize> = sets.iter().flatten().copied().collect();
    let read = spread(&list, threads, |i| files::prove_and_hold(all[*i].place(), all[*i].size, all[*i].modified));
    let (mut gone, mut stamps, mut held) = (Vec::new(), HashMap::new(), Vec::new());
    for (i, read) in list.iter().zip(read) {
        match read {
            Ok((hash, stamp, file)) if Some(hash.as_str()) == all[*i].known() => { stamps.insert(*i, stamp); held.push(file); }
            Ok(_) => { forget(db, &all[*i])?; gone.push((*i, REPLACED.into())) }
            Err(e) => gone.push((*i, e)),
        }
    }
    for set in sets {
        let mut met = HashMap::new();
        for i in set {
            let Some(stamp) = stamps.get(i) else { continue };
            // One may have been swapped for a link to another.
            if let Some(first) = stamp.file.as_ref().and_then(|f| met.insert(f, *i)) { gone.push((*i, format!("This is now another name for the same file as {}, not a copy.", all[first].path))) }
        }
    }
    Ok((stamps.into_iter().collect(), held, gone))
}

/// The very last step: every name in the answer must still lead to the file that was read, untouched since.
fn last_look(all: &[Clip], seen: &Seen, named: &[(i64, String, Stamp)], threads: usize) -> Vec<(i64, String)> {
    let shown = spread(seen, threads, |(i, stamp)| (!files::unmoved(all[*i].place(), stamp)).then_some(all[*i].id));
    let names = spread(named, threads, |(id, path, stamp)| (!files::same_file(Path::new(path), stamp)).then_some(*id));
    shown.into_iter().chain(names).flatten().map(|id| (id, files::TOUCHED.to_owned())).collect()
}

fn signed(bytes: Vec<u8>) -> Vec<i8> {
    bytes.into_iter().map(|b| b as i8).collect()
}
fn unsigned(values: &[i8]) -> Vec<u8> {
    values.iter().map(|b| *b as u8).collect()
}

fn load(db: &Connection, id: i64) -> Result<Print> {
    db.prepare_cached("SELECT still,picture,sound FROM prints WHERE clip=?").map_err(sql)?
        .query_row([id], |r| Ok(Print { still: r.get(0)?, picture: signed(r.get(1)?), sound: signed(r.get(2)?) })).map_err(sql)
}

struct Ready {
    problem: Option<String>,
    /// How long the clip really plays, which a file cut short does not say or gets wrong.
    seconds: f64,
    /// False when only the sound has been read, by a quick search.
    full: bool,
    heard: bool,
    /// There is sound, but it cannot be compared.
    unclear: bool,
}

/// Clips with a current fingerprint. A scan keeps the fingerprint of a file that only got a new date, going by its
/// size and samples. An uncompressed file that was exported again can pass that, so it only counts if they cover every byte.
fn printed(db: &Connection) -> Result<HashMap<i64, Ready>> {
    let mut s = db.prepare("SELECT clip,p.problem,length(picture),length(sound),version>0,ifnull(substr(sound,1,1)=x'80',0) FROM prints p JOIN clips c ON c.id=clip WHERE abs(version)=? AND (p.modified=c.modified OR instr(c.sample,'-'))").map_err(sql)?;
    let rows = s.query_map([print::VERSION], |r| Ok((r.get(0)?, Ready { problem: r.get(1)?, seconds: print::seconds(r.get(2)?, r.get(3)?), full: r.get(4)?, heard: r.get::<_, i64>(3)? > 0, unclear: r.get(5)? }))).and_then(|r| r.collect());
    rows.map_err(sql)
}

/// Fingerprint clips that have none yet, saving as it goes so a stopped job can carry on.
fn fingerprint(db: &mut Connection, work: &[&Clip], pictures: bool, threads: usize, folder: &Path) -> Result<()> {
    // A quick search has already read the sound of some of these.
    let known: HashSet<i64> = printed(db)?.into_iter().filter(|(_, r)| pictures && !r.full && r.problem.is_none()).map(|(id, _)| id).collect();
    // Short files go together, up to ten minutes of footage at a time.
    let mut lots: Vec<Vec<&Clip>> = Vec::new();
    let mut long = 0.;
    for c in work {
        long += c.seconds;
        match lots.last_mut() { Some(lot) if lot.len() < 16 && long <= 600. => lot.push(c), _ => { long = c.seconds; lots.push(vec![c]) } }
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(threads * 2);
        for _ in 0..threads.min(lots.len()) {
            let (send, next, known, lots) = (send.clone(), &next, &known, &lots);
            scope.spawn(move || while let Some(lot) = lots.get(next.fetch_add(1, Relaxed)) {
                let (lot, gone): (Vec<&Clip>, Vec<&Clip>) = lot.iter().partition(|c| c.current().is_ok());
                let parts: Vec<_> = lot.iter().map(|c| print::Part { path: c.place(), picture: c.video.is_some() && pictures, sound: c.audio.is_some() && !known.contains(&c.id) }).collect();
                let made = print::make(&parts, folder);
                for (c, made) in lot.into_iter().zip(made).chain(gone.into_iter().map(|c| (c, Err(REPLACED.into())))) {
                    if send.send((c, made.and_then(|p| c.current().map(|_| p)), known.contains(&c.id))).is_err() { return }
                }
            });
        }
        drop(send);
        while let Ok(first) = receive.recv() {
            let (mut batch, end) = (vec![first], Instant::now() + Duration::from_secs(3));
            while batch.len() < 200 {
                match receive.recv_timeout(end.saturating_duration_since(Instant::now())) { Ok(m) => batch.push(m), Err(_) => break }
            }
            let t = store::begin(db)?;
            for (c, made, kept) in batch {
                let (p, problem) = match made {
                    Ok(p) => (p, None),
                    Err(e) if no_ffmpeg(&e) => return Err(e),
                    // A file that changed or left meanwhile is not a bad file.
                    Err(_) if c.current().is_err() => continue,
                    Err(e) => (Print { still: vec![], picture: vec![], sound: vec![] }, Some(e)),
                };
                // Skipped if a scan saw the file change or removed the clip meanwhile.
                t.execute("INSERT OR REPLACE INTO prints(clip,version,still,picture,sound,problem,modified) SELECT id,?1,?2,?3,CASE WHEN ?9 THEN ifnull((SELECT sound FROM prints WHERE clip=?6),?4) ELSE ?4 END,?5,modified FROM clips WHERE id=?6 AND sample=?7 AND modified=?8",
                    params![if pictures { print::VERSION } else { -print::VERSION }, p.still, unsigned(&p.picture), unsigned(&p.sound), problem, c.id, c.sample, c.modified, kept]).map_err(sql)?;
            }
            store::save(t)?;
        }
        Ok(())
    })
}

fn no_ffmpeg(error: &str) -> bool {
    error.starts_with("FFmpeg") || error.starts_with("Cannot start")
}

/// An average picture with its brightness and contrast set aside.
struct Room {
    mean: f32,
    spread: f32,
    shape: [f32; print::CELLS],
}
impl Room {
    fn new(cells: &[u8]) -> Self {
        let n = print::CELLS as f32;
        let mean = cells.iter().map(|x| *x as f32).sum::<f32>() / n;
        let mut shape = [0.; print::CELLS];
        for (s, x) in shape.iter_mut().zip(cells) { *s = *x as f32 - mean }
        let size = shape.iter().map(|x| x * x).sum::<f32>().sqrt();
        for s in &mut shape { *s /= size.max(1.) }
        Room { mean, spread: size / n.sqrt(), shape }
    }

    /// Whether both show the same thing.
    fn alike(&self, other: &Room, strict: bool) -> bool {
        let (floor, share) = if strict { (3f32, 0.15) } else { (10., 0.6) };
        let spread = self.spread.max(other.spread);
        let limit = floor.max(spread * share);
        if (self.mean - other.mean).abs() > 50. || (self.spread - other.spread).abs() > limit.max(spread * 0.4) { return false }
        let likeness: f32 = self.shape.iter().zip(&other.shape).map(|(a, b)| a * b).sum();
        spread * (1. - likeness * likeness.max(0.)).max(0.).sqrt() < limit
    }
}

/// A moment in seconds of the first clip, and how much the two differ there: 1 is where they stop matching.
type Moment = Option<(f64, f64)>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Near,
    Unsure,
    /// The same pictures with other sound.
    Version,
}

/// What two clips have in common. Always worked out from the lower to the higher place in the list, since
/// comparing back to front can land just across a limit.
#[derive(Clone, Debug)]
struct Link {
    kind: Kind,
    score: f64,
    reason: String,
    /// Where the first clip's start falls in the second.
    offset: f64,
    overlap: f64,
    /// The sound never changes, so it has yet to be compared.
    hum: bool,
    /// Where they differ most, with how exact the time is.
    picture: Moment,
    picture_within: f64,
    sound: Moment,
    /// Seconds in which both files have sound, for each track both have.
    sounds: Vec<Option<f64>>,
    /// Sound stops early in one file or in both.
    short: bool,
}

const OTHER_SOUND: &str = "The pictures match, but the sound is different. These are two versions, such as a dub or another mix.";
const UNHEARD: &str = "The movement matches, but Studio could not compare all of the sound.";
const OTHER_TRACK: &str = "The pictures match, but an extra sound track is different. These are two versions.";
const TINY: i64 = look::WIDTH;

fn clock(s: f64) -> String {
    format!("{}:{:02}", s as u64 / 60, s as u64 % 60)
}

fn judge((ca, pa): (&Clip, &Print), (cb, pb): (&Clip, &Print), offsets: &[f64]) -> Option<Link> {
    use Verdict::*;
    let fits = |x, y| offsets.iter().map(|o| print::compare(x, y, *o)).max_by(|p: &Fit, q| (p.score * p.overlap).total_cmp(&(q.score * q.overlap))).unwrap_or_default();
    let longest = ca.seconds.max(cb.seconds);
    let picture = fits(print::picture(&pa.picture), print::picture(&pb.picture));
    let seen = ca.video.is_some().then(|| picture.verdict());
    let audible = !pa.sound.is_empty() && !pb.sound.is_empty();
    let both = audible && !print::unclear(&pa.sound) && !print::unclear(&pb.sound);
    let sound = if !both { Fit::default() }
        else if seen.is_some_and(|v| v != Still) { print::beside(print::sound(&pa.sound), print::sound(&pb.sound), picture.offset) }
        else { fits(print::sound(&pa.sound), print::sound(&pb.sound)) };
    let heard = both.then(|| sound.verdict());
    let still = || Room::new(&pa.still).alike(&Room::new(&pb.still), true);
    let proof = if seen.is_some_and(|v| v != Still) { &picture } else { &sound };
    let link = |kind, score, reason: String| Some(Link { kind, score, reason, offset: proof.offset, overlap: proof.overlap, hum: heard == Some(Still), picture: picture.worst, picture_within: 2., sound: sound.worst, sounds: vec![], short: false });
    let near = |what: &str| {
        if proof.overlap < longest * COVER { link(Kind::Unsure, proof.score, format!("One clip holds {:.0} seconds that are also in the other.", proof.overlap)) }
        else if proof.overlap < 2. { link(Kind::Unsure, proof.score, "They match, but are too short to be sure.".into()) }
        else if proof.score < SURE { link(Kind::Unsure, proof.score, "They are very alike, but could be two takes performed the same way.".into()) }
        else { link(Kind::Near, proof.score, format!("{what} in the {:.0} seconds they share.", proof.overlap)) }
    };
    let part = |f: &Fit| {
        let at: Vec<_> = f.wrong.iter().take(3).map(|s| clock(*s)).collect();
        link(Kind::Unsure, f.score, format!("Much is the same, but parts differ, first near {}. These may be two versions.", at.join(", ")))
    };
    match (seen, heard) {
        // A shared moving title over a still picture proves nothing about the rest.
        (Some(Same), Some(Differs | Part)) if picture.active < 0.5 => link(Kind::Unsure, picture.score, "The moving parts match, but the sound differs.".into()),
        // The pictures can go on after the sound has stopped, so that has a time of its own.
        (Some(Same), Some(Same)) if sound.overlap < picture.overlap - LOOSE => near("The movement matches").map(|l| Link {
            reason: format!("{} The sound matches too, but only for the {} seconds in which both have sound.", l.reason, long(sound.overlap)), short: true, ..l }),
        (Some(Same), Some(Same)) => near("The movement and sound match"),
        (Some(Same), Some(Differs | Part)) => link(Kind::Version, picture.score, OTHER_SOUND.into()),
        (Some(Same), None) if audible => link(Kind::Unsure, picture.score, UNHEARD.into()),
        (Some(Same), _) => near("The movement matches"),
        (Some(Part), _) => part(&picture),
        (Some(Still), Some(Same)) if still() => near("The still picture and sound match"),
        (Some(Still), None | Some(Still)) if still() && ca.seconds.min(cb.seconds) >= longest * COVER =>
            link(Kind::Unsure, 0.5, if both || pa.sound.is_empty() && pb.sound.is_empty() { "They look the same, but nothing moves or sounds, so they could be separate takes." }
                else { "They look the same, but nothing moves and the sound was not compared, so they could be separate takes." }.into()),
        (None, Some(Same)) => near("The sound matches"),
        (None, Some(Part)) => part(&sound),
        _ => None,
    }
}

const UNSEEN: &str = "They move or sound alike, but Studio could not compare them closely.";

/// What a closer look found against a match, if anything, and where the pictures differ most.
type Look = (Option<(Kind, String)>, Moment);

/// Compare real pictures and any extra sound tracks. Pairs share a run of FFmpeg.
fn look_closer(all: &[Clip], pairs: &[(usize, usize, &Link)], folder: &Path) -> Vec<Result<Look>> {
    let no = |reason: &str, at| Some(Ok((Some((Kind::Unsure, reason.to_owned())), at)));
    let failed = |e: String| if no_ffmpeg(&e) { Some(Err(e)) } else { no(UNSEEN, None) };
    let sounds = |a: &Clip, b: &Clip, link: &Link| -> Option<Result<Look>> {
        for track in !link.hum as i64..a.tracks.min(b.tracks) {
            match print::same_sound(a.place(), b.place(), track, link.offset) {
                Ok(Some(true)) => {}
                Ok(None) => return no(UNHEARD, None),
                Ok(Some(false)) => return Some(Ok((Some((Kind::Version, if track == 0 { OTHER_SOUND } else { OTHER_TRACK }.into())), None))),
                Err(e) => return failed(e),
            }
        }
        a.video.is_none().then_some(Ok((None, None)))
    };
    let mut done: Vec<Option<Result<Look>>> = pairs.iter().map(|(a, b, link)| sounds(&all[*a], &all[*b], link)).collect();
    let left: Vec<usize> = (0..pairs.len()).filter(|n| done[*n].is_none()).collect();
    let views: Vec<_> = left.iter().map(|n| { let (a, b, link) = pairs[*n]; look::Pair { a: all[a].view(), b: all[b].view(), offset: link.offset, seconds: link.overlap } }).collect();
    for (n, seen) in left.into_iter().zip(look::compare_all(&views, folder)) {
        done[n] = match seen {
            Err(e) => failed(e),
            Ok(seen) => match seen.difference() {
                None => Some(Ok((None, seen.worst()))),
                Some(Some(t)) => no(&format!("They move alike, but the pictures differ, first near {}. These may be two versions.", clock(t)), seen.worst()),
                Some(None) => no("They move alike, but a part of the picture that stays still differs, such as a title. These may be two versions.", seen.worst()),
            },
        };
    }
    done.into_iter().flatten().collect()
}

/// Pairs looked at in one run of FFmpeg.
const TOGETHER: usize = 4;

/// Look closely at each pair once. The answer is kept until either fingerprint is made again.
fn confirm(db: &mut Connection, all: &[Clip], pairs: &[(usize, usize, &Link)], threads: usize, folder: &Path) -> Result<Vec<Look>> {
    let mut done: Vec<Option<Look>> = Vec::new();
    // Times are kept in seconds of the clip with the lower id.
    let turned = |a: usize, b: usize| all[a].id > all[b].id;
    let ids = |a: usize, b: usize| (all[a].id.min(all[b].id), all[a].id.max(all[b].id));
    for (a, b, link) in pairs {
        let known: Option<(Option<String>, Moment)> = db.prepare_cached("SELECT problem,at,gap FROM looks WHERE a=? AND b=?")
            .and_then(|mut s| s.query_row(ids(*a, *b), |r| Ok((r.get(0)?, r.get::<_, Option<f64>>(1)?.zip(r.get(2)?)))).optional()).map_err(sql)?;
        done.push(known.map(|(problem, at)| (
            problem.map(|p| (if [OTHER_SOUND, OTHER_TRACK].contains(&p.as_str()) { Kind::Version } else { Kind::Unsure }, p)),
            at.map(|(t, gap)| (if turned(*a, *b) { t - link.offset } else { t }, gap)))));
    }
    let work: Vec<usize> = (0..pairs.len()).filter(|n| done[*n].is_none()).collect();
    for batch in work.chunks(threads * TOGETHER) {
        let lots: Vec<Vec<_>> = batch.chunks(TOGETHER).map(|lot| lot.iter().map(|n| pairs[*n]).collect()).collect();
        let found = spread(&lots, threads, |lot| look_closer(all, lot, folder)).into_iter().flatten();
        let t = store::begin(db)?;
        for (n, look) in batch.iter().zip(found) {
            let ((a, b, link), look) = (pairs[*n], look?);
            // A failed look may work next time, so it is not kept.
            if look.0.as_ref().is_none_or(|p| p.1 != UNSEEN) && all[a].current().is_ok() && all[b].current().is_ok() {
                let at = look.1.map(|(t, _)| if turned(a, b) { t + link.offset } else { t });
                t.execute("INSERT OR REPLACE INTO looks(a,b,problem,at,gap) SELECT x.clip,y.clip,?3,?4,?5 FROM prints x,prints y WHERE x.clip=?1 AND y.clip=?2",
                    params![ids(a, b).0, ids(a, b).1, look.0.as_ref().map(|p| &p.1), at, look.1.map(|m| m.1)]).map_err(sql)?;
            }
            done[*n] = Some(look);
        }
        store::save(t)?;
    }
    Ok(done.into_iter().flatten().collect())
}

/// How many other clips one clip is compared with, strongest matches first.
const PARTNERS: u8 = 12;

type Pairs = BTreeMap<(u32, u32), Vec<f64>>;

/// Clips that share codes, with how far apart in time the shared moments are.
fn candidates(db: &Connection, clips: &[Clip], use_clip: &[bool], split: &HashSet<(i64, i64)>) -> Result<Pairs> {
    let (mut stills, mut moments) = (HashMap::new(), vec![0; clips.len()]);
    let mut index: [Vec<(u32, u32, f32)>; print::TABLES] = Default::default();
    for (i, c) in clips.iter().enumerate().filter(|(i, _)| use_clip[*i]) {
        let p = load(db, c.id)?;
        let mut list = if c.video.is_some() { print::tokens(print::picture(&p.picture), 1) } else { vec![] };
        list.extend(print::tokens(print::sound(&p.sound), 2));
        if list.is_empty() && !p.still.is_empty() { list = print::still_tokens(&p.still) }
        moments[i] = list.len() / print::TABLES;
        for t in list { index[t.table as usize].push((t.bits, i as u32, t.time)) }
        if c.video.is_some() { stills.insert(i as u32, Room::new(&p.still)); }
    }
    let mut hits: Vec<(u32, u32, i32)> = Vec::new();
    for mut table in index {
        table.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)));
        for bucket in table.chunk_by_mut(|a, b| a.0 == b.0) {
            // A very common code, such as a fade, would pair everything with everything.
            // Copies have nearly the same length, so there each clip meets only its neighbours by length and moment.
            let reach = if bucket.len() > 40 {
                bucket.sort_by(|a, b| clips[a.1 as usize].seconds.round().total_cmp(&clips[b.1 as usize].seconds.round()).then(a.2.total_cmp(&b.2)));
                8
            } else { bucket.len() };
            for i in 0..bucket.len() {
                for j in i + 1..(i + 1 + reach).min(bucket.len()) {
                    let (x, y) = if bucket[i].1 < bucket[j].1 { (bucket[i], bucket[j]) } else { (bucket[j], bucket[i]) };
                    let (a, b) = (&clips[x.1 as usize], &clips[y.1 as usize]);
                    if x.1 == y.1 || a.video.is_some() != b.video.is_some() || a.seconds.min(b.seconds) < a.seconds.max(b.seconds) * 0.4 { continue }
                    if a.video.is_some() && !stills[&x.1].alike(&stills[&y.1], false) { continue }
                    hits.push((x.1, y.1, ((y.2 - x.2) * 5.).round() as i32));
                }
            }
        }
    }
    // The strongest few offsets for each pair, then the strongest few partners for each clip.
    hits.sort_unstable();
    let mut pairs = Vec::new();
    for pair in hits.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        // One shared code is usually chance, unless a clip has hardly any moments to share.
        if pair.len() < 2 && moments[pair[0].0 as usize].min(moments[pair[0].1 as usize]) > 2 { continue }
        let mut offsets: Vec<(usize, f64)> = pair.chunk_by(|a, b| a.2 == b.2).map(|c| (c.len(), c[0].2 as f64 / 5.)).collect();
        offsets.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
        offsets.truncate(5);
        let (a, b) = (clips[pair[0].0 as usize].id, clips[pair[0].1 as usize].id);
        if !split.contains(&(a.min(b), a.max(b))) {
            pairs.push((offsets[0].0, pair[0].0, pair[0].1, offsets.into_iter().map(|o| o.1).collect::<Vec<_>>()));
        }
    }
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let mut partners = vec![0u8; clips.len()];
    pairs.retain(|p| {
        let room = partners[p.1 as usize].min(partners[p.2 as usize]) < PARTNERS;
        if room {
            for i in [p.1, p.2] { partners[i as usize] = partners[i as usize].saturating_add(1) }
        }
        room
    });
    Ok(pairs.into_iter().map(|p| ((p.1, p.2), p.3)).collect())
}

type Links = BTreeMap<(usize, usize), Link>;

/// Sort matching clips into groups. Every clip in a group was compared with one and the same clip, the longest,
/// so likeness cannot creep from one clip to the next. That clip is not a suggestion of any kind.
/// Links that do not hold up under a closer look are changed to say so.
fn arrange(db: &mut Connection, all: &[Clip], links: &mut Links, apart: &impl Fn(usize, usize) -> bool, threads: usize, folder: &Path) -> Result<Vec<Vec<usize>>> {
    let mut next_to: BTreeMap<usize, Vec<(usize, f64)>> = BTreeMap::new();
    for ((a, b), link) in links.iter().filter(|l| l.1.kind == Kind::Near) {
        next_to.entry(*a).or_default().push((*b, link.offset));
        next_to.entry(*b).or_default().push((*a, -link.offset));
    }
    let (mut placed, mut sets) = (HashSet::new(), Vec::new());
    for start in next_to.keys() {
        if !placed.insert(*start) { continue }
        let mut left = vec![*start];
        let mut at = 0;
        while at < left.len() {
            for (j, _) in &next_to[&left[at]] { if placed.insert(*j) { left.push(*j) } }
            at += 1;
        }
        sets.push(left.into_iter().collect::<BTreeSet<usize>>());
    }
    let hub_of = |left: &BTreeSet<usize>| {
        let longest = left.iter().map(|i| all[*i].seconds).fold(0., f64::max);
        *left.iter().find(|i| all[**i].seconds >= longest - SLACK).unwrap()
    };
    // Most groups are one pair, so looking at the first pairs of all of them together keeps every thread busy.
    // The answers are stored, and the loop below finds them there.
    let mut first: Vec<(usize, usize, &Link)> = Vec::new();
    for hub in sets.iter().map(&hub_of) {
        for pair in next_to[&hub].iter().filter(|j| !apart(hub, j.0)).map(|j| (hub.min(j.0), hub.max(j.0))) {
            let link = &links[&pair];
            if all[pair.0].seconds.min(all[pair.1].seconds) - link.overlap <= SLACK { first.push((pair.0, pair.1, link)) }
        }
    }
    confirm(db, all, &first, threads, folder)?;
    let mut groups = Vec::new();
    for mut left in sets {
        while !left.is_empty() {
            let hub = hub_of(&left);
            let print = load(db, all[hub].id)?;
            let (mut group, mut edge, mut met) = (vec![hub], vec![(hub, 0.)], HashSet::from([hub]));
            while !edge.is_empty() {
                let mut tried: Vec<(usize, (usize, usize), Link)> = Vec::new();
                for (i, far) in edge.drain(..) {
                    for (j, step) in &next_to[&i] {
                        if !left.contains(j) || apart(hub, *j) || !met.insert(*j) { continue }
                        let other = load(db, all[*j].id)?;
                        let (x, y, offset) = if hub < *j { ((&all[hub], &print), (&all[*j], &other), far + step) } else { ((&all[*j], &other), (&all[hub], &print), -(far + step)) };
                        let Some(mut link) = judge(x, y, &[offset]) else { continue };
                        let more = all[*j].seconds - link.overlap;
                        if link.kind == Kind::Near && more > SLACK {
                            (link.kind, link.reason) = (Kind::Unsure, format!("They share {:.0} seconds, and each has some the other lacks.", link.overlap));
                        }
                        let pair = (hub.min(*j), hub.max(*j));
                        if link.kind == Kind::Near { tried.push((*j, pair, link)) } else { links.insert(pair, link); }
                    }
                }
                let pairs: Vec<_> = tried.iter().map(|(_, pair, link)| (pair.0, pair.1, link)).collect();
                let seen = confirm(db, all, &pairs, threads, folder)?;
                for ((j, pair, mut link), (problem, at)) in tried.into_iter().zip(seen) {
                    // The pictures were seen at some moments and the fingerprint covers every part, so take the larger.
                    if at.is_some_and(|a| link.picture.is_none_or(|p| a.1 >= p.1)) { (link.picture, link.picture_within) = (at, 0.1) }
                    if let Some((kind, reason)) = problem {
                        (link.kind, link.reason) = (kind, reason);
                    } else if !group.iter().any(|g| apart(*g, j)) {
                        if all[j].video.is_some() && all[j].width.min(all[hub].width) < TINY { link.reason += " One picture is too small to tell small text apart." }
                        group.push(j);
                        edge.push((j, if hub < j { link.offset } else { -link.offset }));
                    }
                    links.insert(pair, link);
                }
            }
            for i in &group { left.remove(i); }
            if group.len() > 1 { groups.push(group) }
        }
    }
    Ok(groups)
}

/// What the person sees about one pair. Nothing stands out below a fiftieth of what would stop a match.
fn pair(all: &[Clip], a: usize, b: usize, link: &Link) -> Value {
    // Adding zero turns -0 into 0.
    let round = |n: f64| round(n) + 0.;
    let when = |m: Moment, within: f64| m.filter(|m| m.1 >= 0.02).map(|(t, _)| (t, t + link.offset, within));
    let (picture, sound) = (when(link.picture, link.picture_within), when(link.sound, 2.));
    let ((a, b), offset, turn) = if all[a].path <= all[b].path { ((a, b), link.offset, false) } else { ((b, a), -link.offset, true) };
    let show = |m: Option<(f64, f64, f64)>| m.map(|(x, y, within)| { let (x, y) = if turn { (y, x) } else { (x, y) }; json!({"seconds": [round(x), round(y)], "within_seconds": within}) });
    json!({"clips": [all[a].name(), all[b].name()], "score": round(link.score.min(0.999)), "reason": link.reason, "offset_seconds": round(offset),
        "shared_seconds": round(link.overlap), "sound_shared_seconds": link.sounds.iter().map(|s| s.map(round)).collect::<Vec<_>>(), "picture_differs_most": show(picture), "sound_differs_most": show(sound)})
}

/// Parts of a second by which sound can end apart in two files without any being lost.
const LOOSE: f64 = 0.25;

/// Seconds as a person would say them.
fn long(seconds: f64) -> String {
    let tenths = (seconds * 10.).round() / 10.;
    if seconds < 2. || (tenths - tenths.round()).abs() > 0.15 { format!("{tenths}") } else { format!("{:.0}", tenths) }
}

/// Where each sound track starts and ends, in seconds of the file. None where that could not be read.
fn spans(c: &Clip) -> Vec<Option<(f64, f64)>> {
    let list = c.facts.as_ref().and_then(|f| f["sound_tracks"].as_array());
    list.into_iter().flatten().map(|t| Some((t["starts"].as_f64()?, t["starts"].as_f64()? + t["seconds"].as_f64()?))).collect()
}

/// Say in how much of the shared time each sound track plays, when that is not the same in both files.
fn compare_lengths(a: &Clip, b: &Clip, link: &mut Link) {
    let from = (-link.offset).max(0.);
    for (n, both) in spans(a).into_iter().zip(spans(b)).enumerate() {
        let (Some(x), Some(y)) = both else { link.sounds.push(None); continue };
        let y = (y.0 - link.offset, y.1 - link.offset);
        link.sounds.push(Some((x.1.min(y.1) - x.0.max(y.0)).max(0.)));
        // Only the time both files cover counts here, since one may simply be longer.
        let inside = |s: (f64, f64)| (s.0.clamp(from, from + link.overlap), s.1.clamp(from, from + link.overlap));
        let (x, y) = (inside(x), inside(y));
        let alike = (x.0 - y.0).abs() <= LOOSE && (x.1 - y.1).abs() <= LOOSE;
        // `judge` has already told when the first track is short in both.
        if alike && (link.overlap - (x.1.min(y.1) - x.0.max(y.0)) <= LOOSE || n == 0 && link.short) { continue }
        // The match may then not be said of this track for all of the shared time.
        for (all, some) in if n == 0 { [("movement and sound match ", "movement matches "); 2] } else { [("and sound match ", "and first sound track match "), ("The sound matches in", "The first sound track matches in")] } {
            link.reason = link.reason.replace(all, some);
        }
        let (less, more) = if x.1 - x.0 <= y.1 - y.0 { (x, y) } else { (y, x) };
        link.short = true;
        if alike {
            link.reason += &format!(" In the {} seconds they share, sound track {} plays for only {} in both files.", long(link.overlap), n + 1, long(less.1 - less.0));
        } else if (more.1 - more.0) - (less.1 - less.0) <= LOOSE {
            link.reason += &format!(" Sound track {} plays at another time in one file than in the other.", n + 1);
        } else {
            link.reason += &format!(" In the {} seconds they share, sound track {} plays for {} in one file and {} in the other.", long(link.overlap), n + 1, long(less.1 - less.0), long(more.1 - more.0));
        }
    }
}

#[derive(Default)]
struct Counts {
    fingerprinted: usize,
    sound_read: usize,
    print_time: Duration,
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let start = Instant::now();
    store::only(config, "A duplicate search", &["library", "threads", "max_new", "quick"])?;
    // Most of the time goes on starting FFmpeg, so a few at once help even on a busy computer.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let threads = number(config, "threads", (cores / 4).clamp(2, 6) as f64, 1., 8.)? as usize;
    number(config, "max_new", 1e9, 0., 1e9)?;
    let mut db = store::open(output, config, false)?;
    store::sound(&mut db)?;
    let (mut out, mut counts) = (HashMap::new(), Counts::default());
    // Each round leaves out at least one more file, so this ends.
    let mut found = loop {
        if let Some(found) = search(&mut db, output, config, threads, &mut out, &mut counts)? { break found }
    };
    found["library"] = config["library"].clone();
    found["revision"] = json!(store::revision(&db)?);
    found["fingerprinted"] = json!(counts.fingerprinted);
    found["sound_read"] = json!(counts.sound_read);
    found["fingerprint_seconds"] = json!(round(counts.print_time.as_secs_f64()));
    found["seconds"] = json!(round(start.elapsed().as_secs_f64()));
    Ok(found)
}

/// One whole search. `None` when a file turned out to have changed: it is now in `out`, and what was worked out with it is not used.
fn search(db: &mut Connection, output: &Path, config: &Value, threads: usize, out: &mut HashMap<i64, String>, counts: &mut Counts) -> Result<Option<Value>> {
    let start = Instant::now();
    let (mut failed, mut skipped) = (Vec::new(), Vec::new());
    let mut all = clips(db)?;
    all.retain(|c| out.get(&c.id).cloned().map_or_else(|| c.current(), Err).map_err(|e| skipped.push(c.note(e))).is_ok());
    let (same_file, named) = drop_other_names(&mut all, &mut skipped);
    let (sets, gone) = exact(db, &mut all, threads)?;
    if !gone.is_empty() {
        out.extend(gone.into_iter().map(|(i, reason)| (all[i].id, reason)));
        return Ok(None);
    }
    let split: HashSet<(i64, i64)> = {
        let mut s = db.prepare("SELECT a,b FROM distinct_pairs").map_err(sql)?;
        let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).and_then(|r| r.collect()).map_err(sql)?;
        rows
    };

    // Identical files need only one fingerprint, so the first of each set stands for the rest.
    let copies: HashMap<usize, &[usize]> = sets.iter().map(|s| (s[0], &s[1..])).collect();
    let repeats: HashSet<usize> = sets.iter().flat_map(|s| &s[1..]).copied().collect();
    let media = |i: usize| !repeats.contains(&i) && all[i].kind != "image";
    let most = number(config, "max_new", 1e9, 0., 1e9)? as usize;
    let mut left = most.saturating_sub(counts.fingerprinted + counts.sound_read);
    let mut sound_only = 0;
    let mut have = printed(db)?;
    let mut work: Vec<usize> = (0..all.len()).filter(|i| media(*i) && !have.get(&all[*i].id).is_some_and(|r| r.full)).collect();
    if config["quick"] == true {
        // Sound is quicker to read than pictures and most copies keep it. So read pictures only
        // for clips that share sound with another, and for those with no sound to go by.
        let fresh: Vec<&Clip> = work.iter().map(|i| &all[*i]).filter(|c| c.video.is_some() && c.audio.is_some() && !have.contains_key(&c.id)).collect();
        let now = fresh.len().min(left);
        left -= now;
        counts.sound_read += now;
        fingerprint(db, &fresh[..now], false, threads, output)?;
        have = printed(db)?;
        let any: Vec<bool> = (0..all.len()).map(|i| media(i) && have.get(&all[i].id).is_some_and(|r| r.problem.is_none())).collect();
        let shared: HashSet<usize> = candidates(db, &all, &any, &split)?.into_keys().flat_map(|(a, b)| [a as usize, b as usize]).collect();
        let before = work.len();
        work.retain(|i| shared.contains(i) || have.get(&all[*i].id).is_none_or(|r| r.seconds == 0. || r.unclear || r.problem.is_some()));
        sound_only = before - work.len();
    }
    let (now, waiting) = (work.len().min(left), work.len().saturating_sub(left));
    counts.fingerprinted += now;
    fingerprint(db, &work[..now].iter().map(|i| &all[*i]).collect::<Vec<_>>(), true, threads, output)?;
    counts.print_time += start.elapsed();
    let ready = printed(db)?;
    let used: Vec<bool> = (0..all.len()).map(|i| media(i) && ready.get(&all[i].id).is_some_and(|r| r.full && r.problem.is_none())).collect();
    for set in std::iter::once(None).chain(sets.iter().map(Some)) {
        // Identical files share what was learned from the first.
        let list: Vec<(usize, usize)> = set.map_or_else(|| (0..all.len()).map(|i| (i, i)).collect(), |s| s[1..].iter().map(|i| (*i, s[0])).collect());
        for (i, from) in list {
            let Some(r) = ready.get(&all[from].id) else { continue };
            if let (Some(reason), true) = (&r.problem, i == from) { failed.push(all[i].note(reason)) }
            if r.seconds > 0. { all[i].seconds = r.seconds }
            all[i].silent = r.full && r.problem.is_none() && !r.heard && all[i].audio.is_some();
        }
    }
    let apart = |a: usize, b: usize| split.contains(&(all[a].id.min(all[b].id), all[a].id.max(all[b].id)));

    let pairs = candidates(db, &all, &used, &split)?;
    let mut links = Links::new();
    let mut held: Option<(u32, Print)> = None;
    for ((a, b), offsets) in &pairs {
        if held.as_ref().is_none_or(|h| h.0 != *a) { held = Some((*a, load(db, all[*a as usize].id)?)) }
        let (x, y) = (&all[*a as usize], &all[*b as usize]);
        if let Some(link) = judge((x, &held.as_ref().unwrap().1), (y, &load(db, y.id)?), offsets) { links.insert((*a as usize, *b as usize), link); }
    }
    // The facts to show are read meanwhile.
    // The first of identical files stands for the rest here too.
    let first_of: HashMap<usize, usize> = sets.iter().flat_map(|s| s[1..].iter().map(|i| (*i, s[0]))).collect();
    let bare = |list: &BTreeSet<usize>| -> Vec<usize> { list.iter().copied().filter(|i| !all[*i].facts.as_ref().is_some_and(scan::complete) && all[*i].kind != "image").collect() };
    let mut told: BTreeSet<usize> = links.keys().flat_map(|(a, b)| [*a, *b]).collect();
    let (mut facts, near) = std::thread::scope(|scope| {
        let facts = scope.spawn(|| spread(&bare(&told), threads, |i| (*i, scan::facts(all[*i].place()))));
        let near = arrange(db, &all, &mut links, &apart, threads, output);
        (facts.join().unwrap(), near)
    });
    let near = near?;

    // One line for each pair of groups, not one for every pair of their members.
    let hub: HashMap<usize, usize> = near.iter().flat_map(|g| g.iter().map(|i| (*i, g[0]))).collect();
    let mut doubts: BTreeMap<(usize, usize), (usize, usize)> = BTreeMap::new();
    for ((a, b), link) in &links {
        let (x, y) = (*hub.get(a).unwrap_or(a), *hub.get(b).unwrap_or(b));
        if x == y { continue }
        // What a closer look or the review said about two groups goes before a likeness that nobody looked into.
        let rank = |l: &Link| (l.kind != Kind::Near, l.score);
        let best = doubts.entry((x.min(y), x.max(y))).or_insert((*a, *b));
        if rank(link).partial_cmp(&rank(&links[best])) == Some(std::cmp::Ordering::Greater) { *best = (*a, *b) }
    }

    // Each entry is a set of identical files, or one file on its own.
    let names = |i: usize| -> Vec<usize> { std::iter::once(i).chain(copies.get(&i).copied().unwrap_or_default().iter().copied().filter(|t| split.is_empty() || !apart(i, *t))).collect() };
    let groups: Vec<Vec<Vec<usize>>> = near.iter().map(|g| {
        let mut list: Vec<Vec<usize>> = Vec::new();
        for i in g {
            let kept: Vec<usize> = names(*i).into_iter().filter(|t| split.is_empty() || list.iter().flatten().all(|k| !apart(*k, *t))).collect();
            list.push(kept);
        }
        list
    }).chain(sets.iter().map(|s| s[0]).filter(|i| !hub.contains_key(i)).map(|i| vec![names(i)]).filter(|g| g[0].len() > 1)).collect();

    // Everything named below is looked at again. What takes long comes first, and the proof of identical files last.
    let shown: BTreeSet<usize> = groups.iter().flatten().flatten().copied().chain(doubts.values().flat_map(|(a, b)| [*a, *b])).collect();
    told = shown.iter().map(|i| *first_of.get(i).unwrap_or(i)).filter(|i| !told.contains(i)).collect();
    facts.extend(spread(&bare(&told), threads, |i| (*i, scan::facts(all[*i].place()))));
    let t = store::begin(db)?;
    for (i, facts) in facts {
        let Some(facts) = facts? else { continue };
        t.execute("UPDATE clips SET facts=? WHERE id=? AND sample=? AND modified=?", params![facts, all[i].id, all[i].sample, all[i].modified]).map_err(sql)?;
        all[i].facts = serde_json::from_str(&facts).ok();
    }
    store::save(t)?;
    // The same bytes hold the same facts.
    for (i, first) in &first_of { all[*i].facts = all[*first].facts.clone() }
    for ((a, b), link) in &mut links { compare_lengths(&all[*a], &all[*b], link) }
    let alike: Vec<Vec<usize>> = groups.iter().flatten().filter(|n| n.len() > 1).cloned().collect();
    let proved: HashSet<usize> = alike.iter().flatten().copied().collect();
    let (mut seen, mut gone) = still_there(db, &all, &shown.iter().copied().filter(|i| !proved.contains(i)).collect::<Vec<_>>(), threads)?;
    // Kept open to the end, so that nobody can write to these files before the answer is given.
    let mut held = Vec::new();
    if gone.is_empty() {
        let more;
        (more, held, gone) = prove_copies(db, &all, &alike, threads)?;
        seen.extend(more);
    }
    if !gone.is_empty() {
        out.extend(gone.into_iter().map(|(i, reason)| (all[i].id, reason)));
        return Ok(None);
    }

    let mut told: Vec<Value> = groups.iter().map(|sets| {
        let kind = if sets.len() > 1 { "near" } else { "exact" };
        // Counted from 1, so that members can say which others they equal without naming each one.
        let numbers: HashMap<usize, usize> = sets.iter().filter(|s| s.len() > 1).zip(1..).map(|(s, n)| (s[0], n)).collect();
        let mut matches: Vec<(usize, &Link)> = sets[1..].iter().map(|s| (s[0], &links[&(sets[0][0].min(s[0]), sets[0][0].max(s[0]))])).collect();
        matches.sort_by(|a, b| all[a.0].path.cmp(&all[b.0].path));
        let lowest = matches.iter().map(|m| m.1).min_by(|a, b| a.score.total_cmp(&b.score));
        // Sound that stops early may not hide behind a match that says nothing of it.
        let telling = matches.iter().map(|m| m.1).filter(|l| l.short).min_by(|a, b| a.score.total_cmp(&b.score)).or(lowest);
        let (score, reason) = (lowest.map_or(1., |l| l.score.min(0.999)), telling.map_or(WHOLE, |l| &l.reason));
        let links: HashMap<usize, &Link> = matches.iter().copied().collect();
        let mut others: Vec<(&str, Value)> = sets.iter().flat_map(|set| set.iter().map(move |i| (set, *i))).map(|(set, i)| {
            let own = links.get(&set[0]);
            (all[i].path.as_str(), json!({"id": all[i].id, "path": all[i].path, "relation": kind, "score": round(own.map_or(score, |l| l.score.min(0.999))),
                "reason": own.map_or(reason, |l| &l.reason), "seconds": round(all[i].seconds), "format": all[i].format, "size": all[i].size, "identical_set": numbers.get(&set[0]), "facts": all[i].facts()}))
        }).collect();
        others.sort_by(|a, b| a.0.cmp(b.0));
        json!({"kind": kind, "score": round(score), "reason": reason, "suggested_original": null, "no_original": if kind == "near" { UNCHOSEN } else { NO_FIRST },
            "compared": if kind == "near" { COMPARED } else { WHOLE }, "others": others.into_iter().map(|o| o.1).collect::<Vec<_>>(),
            "matches": matches.iter().map(|(i, l)| { let h = sets[0][0]; pair(&all, h.min(*i), h.max(*i), l) }).collect::<Vec<_>>()})
    }).collect();
    let first = |v: &Value, list: &str| v[list][0]["path"].as_str().unwrap_or_default().to_owned();
    told.sort_by_cached_key(|g| first(g, "others"));
    let mut unsure: Vec<Value> = doubts.values().map(|(a, b)| {
        let link = &links[&(*a, *b)];
        let mut v = pair(&all, *a, *b, link);
        v["kind"] = json!(if link.kind == Kind::Version { "version" } else { "unsure" });
        if link.kind == Kind::Near { v["reason"] = json!(format!("{} Studio did not look at these two closely.", link.reason)) }
        v["compared"] = json!(COMPARED);
        for file in [a, b] { let at = (v["clips"][0]["id"] != all[*file].id) as usize; v["clips"][at]["facts"] = all[*file].facts() }
        v
    }).collect();
    unsure.sort_by_cached_key(|u| (first(u, "clips"), u["clips"][1]["path"].as_str().map(str::to_owned)));
    let n = used.iter().filter(|u| **u).count() as u64;
    let answer = json!({"groups": told, "unsure": unsure, "same_file": same_file, "unreadable": failed, "skipped": skipped, "clips": all.len(), "sound_only": sound_only, "waiting": waiting,
        "compared_pairs": pairs.len(), "possible_pairs": n * n.saturating_sub(1) / 2});
    let late = last_look(&all, &seen, &named, threads);
    drop(held);
    if late.is_empty() { return Ok(Some(answer)) }
    out.extend(late);
    Ok(None)
}
