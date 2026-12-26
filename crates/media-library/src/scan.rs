//! Reading folders into the library, and checking that clips are still there.
use crate::{ff, files::{self, differs, is_gone, modified, online_only}, header, local_path, number, round, store::{self, sql}, Result};
use rusqlite::{params, types::Value as Sql, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{atomic::{AtomicUsize, Ordering::Relaxed}, mpsc, Mutex},
    time::{Duration, Instant},
};

const VIDEO: &[&str] = &["mp4", "mov", "mkv", "avi", "m4v", "webm", "mts", "m2ts", "ts", "mxf", "mpg", "mpeg", "wmv", "flv", "3gp"];
const AUDIO: &[&str] = &["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus", "aif", "aiff", "wma"];
const IMAGE: &[&str] = &["jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff", "heic", "avif"];

fn kind(path: &Path) -> Option<&'static str> {
    let e = path.extension()?.to_str()?.to_ascii_lowercase();
    [(VIDEO, "video"), (AUDIO, "audio"), (IMAGE, "image")].iter().find(|k| k.0.contains(&e.as_str())).map(|k| k.1)
}

struct Found {
    path: PathBuf,
    kind: &'static str,
    size: u64,
    modified: i64,
}

#[derive(Default)]
struct Walk {
    files: HashMap<String, Found>,
    skipped: Vec<Value>,
    skips: usize,
}
impl Walk {
    fn skip(&mut self, path: &Path, reason: &str) {
        self.skips += 1;
        if self.skipped.len() < 50 {
            self.skipped.push(json!({"path": path, "reason": reason}));
        }
    }

    fn folder(&mut self, root: &Path) {
        let mut stack = vec![root.to_path_buf()];
        while let Some(folder) = stack.pop() {
            let entries = match fs::read_dir(&folder) {
                Ok(e) => e,
                Err(e) => { self.skip(&folder, &format!("Cannot open this folder: {e}")); continue }
            };
            for entry in entries {
                let Ok(entry) = entry else { self.skip(&folder, "Part of this folder could not be listed"); continue };
                let (path, name) = (entry.path(), entry.file_name());
                let (name, kind) = (name.to_string_lossy(), kind(&path));
                // A link could loop, or show one file as two.
                if entry.file_type().is_ok_and(|t| t.is_symlink()) {
                    if kind.is_some() || path.is_dir() { self.skip(&path, "This is a link. Scan the folder it leads to instead.") }
                    continue;
                }
                let Ok(m) = entry.metadata() else { self.skip(&path, "Cannot read this file"); continue };
                if m.is_dir() {
                    if name.starts_with('.') || name.eq_ignore_ascii_case("$RECYCLE.BIN") {
                        self.skip(&path, "Hidden folders and the Recycle Bin are left out");
                    } else {
                        stack.push(path);
                    }
                    continue;
                }
                let Some(kind) = kind else { continue };
                let key = store::key(&path);
                if path.to_str().is_none() {
                    self.skip(&path, "The file name has characters Studio cannot store");
                } else if name.starts_with("._") {
                    self.skip(&path, "This is a Mac helper file, not a clip");
                } else if online_only(&m) {
                    self.skip(&path, files::ONLINE);
                } else if self.files.get(&key).is_some_and(|f| f.path != path) {
                    self.skip(&path, "Another file here has the same name in other letters. Rename one of them.");
                } else {
                    self.files.insert(key, Found { path, kind, size: m.len(), modified: modified(&m) });
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Info {
    kind: &'static str,
    size: u64,
    modified: i64,
    sample: String,
    file: Option<String>,
    /// False when the file was only recognised, so nothing below is filled in yet.
    probed: bool,
    seconds: Option<f64>,
    width: Option<i64>,
    height: Option<i64>,
    fps: Option<f64>,
    video: Option<String>,
    audio: Option<String>,
    channels: Option<i64>,
    rate: Option<i64>,
    tracks: i64,
    created: Option<String>,
    /// More about each track, for showing files side by side. None when only the header was read.
    facts: Option<String>,
    problem: Option<String>,
}

impl Info {
    pub fn sample(&self) -> &str {
        &self.sample
    }
    pub fn size(&self) -> i64 {
        self.size as i64
    }
}

fn probe(path: &Path, info: &mut Info) -> Result<()> {
    if std::mem::replace(&mut info.probed, true) { return Ok(()) }
    let Some(h) = header::read(path).filter(|_| info.kind != "image") else { return ask_ffprobe(path, info, false) };
    info.kind = if h.video.is_some() { "video" } else { "audio" };
    (info.seconds, info.width, info.height, info.fps, info.video) = (Some(h.seconds), h.width, h.height, h.fps, h.video.map(str::to_owned));
    (info.audio, info.channels, info.rate, info.tracks, info.created) = (h.audio.map(str::to_owned), h.channels, h.rate, h.tracks, h.created);
    Ok(())
}

/// Raise this when `facts` says more, or something else. Facts of another kind are read again.
const FACTS: i64 = 2;
/// Whether stored facts were made by `facts`. Those from a scan lack the length of each sound track.
pub fn complete(facts: &Value) -> bool {
    facts["made"] == FACTS
}

/// What a duplicate search shows about a file. This goes through the whole file. None when it cannot be read.
pub fn facts(path: &Path) -> Result<Option<String>> {
    let mut info = Info { kind: kind(path).unwrap_or("video"), ..Info::default() };
    ask_ffprobe(path, &mut info, true).map(|_| info.facts)
}

/// First and last moment of each sound track, by its number in the file.
type Spans = HashMap<i64, (f64, f64)>;

/// Run ffprobe, and with `whole` go through every packet too. What a file says about its length can be missing or
/// wrong, and packets show where the sound really stops. They come one to a line, and are not kept.
fn answer(mut c: Command, whole: bool) -> Result<(Value, Spans)> {
    let mut spans = Spans::new();
    if !whole {
        let out = c.output().map_err(ff::missing)?;
        return Ok((if out.status.success() { serde_json::from_slice(&out.stdout).unwrap_or_default() } else { Value::Null }, spans));
    }
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let (mut rest, mut packets) = (String::from("{"), true);
    for line in BufReader::new(child.stdout.take().unwrap()).split(b'\n').map_while(|l| l.ok()) {
        let line = String::from_utf8_lossy(&line);
        // The next list starts here. Lines about packets are further in.
        packets &= !line.starts_with("    \"") || line.starts_with("    \"packets\"");
        if !packets { rest += &line; continue }
        let get = |name: &str| line.split_once(&format!("\"{name}\": ")).map(|(_, v)| v.trim_start_matches('"').split(['"', ',', ' ']).next().unwrap_or_default());
        // A packet marked D is only there to start the decoder and is not played.
        if get("codec_type") != Some("audio") || get("flags").is_some_and(|f| f.contains('D')) { continue }
        let number = |name| get(name).and_then(|v| v.parse::<f64>().ok());
        let Some(track) = number("stream_index") else { continue };
        // One packet without a time makes the length of its track unknown.
        let from = number("pts_time").unwrap_or(f64::NAN);
        let to = from + number("duration_time").unwrap_or(0.);
        let span = spans.entry(track as i64).or_insert((from, to));
        *span = if from.is_nan() || span.0.is_nan() { (f64::NAN, f64::NAN) } else { (span.0.min(from), span.1.max(to)) };
    }
    spans.retain(|_, s| !s.0.is_nan());
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    Ok((if ok { serde_json::from_str(&rest).unwrap_or_default() } else { Value::Null }, spans))
}

fn ask_ffprobe(path: &Path, info: &mut Info, whole: bool) -> Result<()> {
    let mut c = ff::command("ffprobe");
    let packets = if whole { ":packet=codec_type,stream_index,pts_time,duration_time,flags" } else { "" };
    c.args(["-v", "error", "-show_entries"]).arg("format=duration,start_time:format_tags=creation_time:stream=index,codec_type,codec_name,width,height,sample_aspect_ratio,avg_frame_rate,channels,sample_rate,bit_rate,closed_captions:stream_tags=language,BPS:stream_disposition=attached_pic:stream_side_data=rotation".to_owned() + packets).args(["-of", "json=compact=1"]);
    ff::input(&mut c, path);
    let (v, spans) = answer(c, whole)?;
    let streams = v["streams"].as_array().filter(|s| !s.is_empty());
    let Some(streams) = streams else {
        info.problem = Some("Studio cannot read this file. It may be damaged or unfinished.".into());
        return Ok(());
    };
    let parse = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    let name = |s: &Value| s["codec_name"].as_str().map(str::to_owned);
    let picture = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    if let Some(s) = picture {
        let turned = s["side_data_list"].as_array().into_iter().flatten().filter_map(|d| d["rotation"].as_f64()).any(|r| (r.abs() - 90.).abs() < 1. || (r.abs() - 270.).abs() < 1.);
        let (w, h) = (s["width"].as_i64(), s["height"].as_i64());
        (info.width, info.height) = if turned { (h, w) } else { (w, h) };
        info.video = name(s);
        let rate = s["avg_frame_rate"].as_str().and_then(|r| r.split_once('/')).and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?));
        info.fps = rate.filter(|r| r.is_finite() && *r > 0. && info.kind != "image");
    }
    info.tracks = streams.iter().filter(|s| s["codec_type"] == "audio").count() as i64;
    if let Some(s) = streams.iter().find(|s| s["codec_type"] == "audio") {
        (info.audio, info.channels, info.rate) = (name(s), s["channels"].as_i64(), parse(&s["sample_rate"]).map(|r| r as i64));
    }
    if info.kind != "image" {
        info.kind = if picture.is_some() { "video" } else { "audio" };
        info.seconds = parse(&v["format"]["duration"]);
    }
    info.created = v["format"]["tags"]["creation_time"].as_str().map(str::to_owned);
    // Matroska keeps the data rate in a tag. Null means the file does not say.
    let data = |s: &Value| parse(&s["bit_rate"]).or_else(|| parse(&s["tags"]["BPS"])).map(|r| r as i64);
    let of = |kind: &str| streams.iter().filter(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1).cloned().collect::<Vec<_>>();
    let shape = picture.and_then(|s| s["sample_aspect_ratio"].as_str()?.split_once(':')).and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?))).filter(|s| s.0 > 0 && s.1 > 0);
    let shape = shape.map(|(a, b)| if info.width != picture.and_then(|s| s["width"].as_i64()) { (b, a) } else { (a, b) });
    // Players take the first moment of a file as its start, whatever number it has.
    let zero = parse(&v["format"]["start_time"]).unwrap_or(0.);
    let span = |s: &Value| s["index"].as_i64().and_then(|i| spans.get(&i)).map(|(from, to)| ((from - zero).max(0.), to - zero));
    info.facts = Some(json!({
        "made": whole.then_some(FACTS),
        "pixel_shape": shape.map(|s| [s.0, s.1]), "picture_tracks": of("video").len(), "picture_data_rate": picture.and_then(data),
        "sound_tracks": of("audio").iter().map(|s| json!({"codec": s["codec_name"], "channels": s["channels"], "sample_rate": parse(&s["sample_rate"]), "data_rate": data(s), "language": s["tags"]["language"],
            "starts": span(s).map(|s| round(s.0)), "seconds": span(s).map(|s| round(s.1 - s.0))})).collect::<Vec<_>>(),
        "captions": of("subtitle").iter().map(|s| json!({"codec": s["codec_name"], "language": s["tags"]["language"]})).collect::<Vec<_>>(),
        // Newer versions of ffprobe leave this out, and older ones say no when the first pictures have none.
        "captions_in_picture": picture.is_some_and(|s| s["closed_captions"] == 1).then_some(true), "recorded": info.created,
    }).to_string());
    Ok(())
}

/// None when the file is still being written. A file the library seems to know already
/// is not opened by ffprobe, which is by far the slowest step.
fn read(path: &Path, kind: &'static str, seen: impl Fn(&str) -> bool) -> Result<Option<Info>> {
    let bad = |e: std::io::Error| format!("Cannot read this file: {e}");
    let stat = || {
        let m = fs::metadata(path).map_err(bad)?;
        if online_only(&m) { Err(files::ONLINE.to_owned()) } else { Ok((m.len(), modified(&m))) }
    };
    let (size, time) = stat()?;
    let sample = files::sample(path, size).map_err(bad)?;
    let file = File::open(path).ok().and_then(|f| files::identity(&f));
    let known = seen(&sample);
    let mut info = Info { kind, size, modified: time, sample, file, ..Info::default() };
    if !known { probe(path, &mut info)? }
    Ok((stat()? == (size, time)).then_some(info))
}

pub fn read_file(path: &Path) -> Result<Info> {
    let kind = kind(path).ok_or("Studio does not use this kind of file")?;
    read(path, kind, |_| false)?.ok_or_else(|| "This file is still being written. Try again when it is finished.".into())
}

/// Add a clip, or bring an existing one up to date. Tags, bins and notes stay with the id.
pub fn store_clip(db: &Connection, id: Option<i64>, path: &Path, i: &Info, changed: bool) -> Result<i64> {
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let values: Vec<Sql> = vec![
        id.into(), path.to_string_lossy().into_owned().into(), store::key(path).into(), part(path.file_name()).into(),
        part(path.parent().map(Path::as_os_str)).into(), i.kind.to_owned().into(), (i.size as i64).into(), i.modified.into(),
        i.created.clone().into(), i.seconds.into(), i.width.into(), i.height.into(), i.fps.into(), i.video.clone().into(),
        i.audio.clone().into(), i.channels.into(), i.rate.into(), i.problem.clone().into(), i.sample.clone().into(), changed.into(),
        i.tracks.into(), i.file.clone().into(), i.facts.clone().into(),
    ];
    // Cameras without a clock write 1904 or 1970, so an impossible date falls back to the file's own.
    let id = db.prepare_cached("INSERT INTO clips(id,path,key,name,folder,kind,size,modified,recorded,seconds,width,height,fps,video,audio,channels,sample_rate,problem,sample,changed,tracks,file,facts)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,CASE WHEN unixepoch(?9)>315532800 THEN unixepoch(?9) ELSE ?8/1000 END,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)
        ON CONFLICT(id) DO UPDATE SET path=excluded.path,key=excluded.key,name=excluded.name,folder=excluded.folder,kind=excluded.kind,size=excluded.size,
        modified=excluded.modified,recorded=excluded.recorded,seconds=excluded.seconds,width=excluded.width,height=excluded.height,fps=excluded.fps,
        video=excluded.video,audio=excluded.audio,channels=excluded.channels,sample_rate=excluded.sample_rate,problem=excluded.problem,sample=excluded.sample,
        tracks=excluded.tracks,file=excluded.file,facts=excluded.facts,
        changed=max(changed,excluded.changed),missing=0,hash=NULL RETURNING id")
        .and_then(|mut s| s.query_row(rusqlite::params_from_iter(values), |r| r.get::<_, i64>(0))).map_err(sql)?;
    if changed {
        db.execute("DELETE FROM prints WHERE clip=?", [id]).map_err(sql)?;
    }
    db.execute("INSERT OR IGNORE INTO chosen VALUES(?)", [id]).map_err(sql)?;
    Ok(id)
}

/// The same footage under another name. Everything Studio worked out about it still holds,
/// except the full hash, which is made again when it is next needed. A file with a new date goes through
/// `store_clip` instead, since its language or other details may have been edited in a place no sample covers.
fn keep_clip(db: &Connection, id: i64, path: &Path, i: &Info) -> Result<()> {
    let part = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    db.prepare_cached("UPDATE clips SET path=?2,key=?3,name=?4,folder=?5,modified=?6,file=?7,missing=0,
        recorded=CASE WHEN recorded=modified/1000 THEN ?6/1000 ELSE recorded END,
        hash=CASE WHEN modified=?6 AND file=?7 THEN hash END, facts=CASE WHEN modified=?6 THEN facts END WHERE id=?1")
        .and_then(|mut s| s.execute(params![id, path.to_string_lossy(), store::key(path), part(path.file_name()), part(path.parent().map(Path::as_os_str)), i.modified, i.file])).map_err(sql)?;
    db.execute("INSERT OR IGNORE INTO chosen VALUES(?)", [id]).map_err(sql)?;
    Ok(())
}

/// Give one clip the tags, bins, fields, rating and note of another as well as its own.
pub fn share_details(db: &Connection, from: i64, to: i64) -> Result<()> {
    for q in ["INSERT OR IGNORE INTO clip_tags SELECT ?2,tag FROM clip_tags WHERE clip=?1",
        "INSERT OR IGNORE INTO clip_bins SELECT bin,?2 FROM clip_bins WHERE clip=?1",
        "INSERT OR IGNORE INTO fields SELECT ?2,name,value FROM fields WHERE clip=?1",
        "UPDATE clips SET rating=max(clips.rating,o.rating), note=CASE WHEN o.note IN ('',clips.note) THEN clips.note WHEN clips.note='' THEN o.note
            ELSE clips.note||char(10)||o.note END FROM (SELECT rating,note FROM clips WHERE id=?1) o WHERE id=?2"] {
        db.prepare_cached(q).and_then(|mut s| s.execute([from, to])).map_err(sql)?;
    }
    Ok(())
}

struct Known {
    id: i64,
    path: String,
    size: i64,
    modified: i64,
    missing: bool,
    sample: String,
}

fn known(db: &Connection) -> Result<HashMap<String, Known>> {
    let mut s = db.prepare("SELECT key,id,path,size,modified,missing,sample FROM clips").map_err(sql)?;
    let rows = s.query_map([], |r| Ok((r.get(0)?, Known { id: r.get(1)?, path: r.get(2)?, size: r.get(3)?, modified: r.get(4)?, missing: r.get(5)?, sample: r.get(6)? }))).map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}

/// A clip in the library whose own file no longer holds its footage.
struct Lost {
    id: i64,
    path: PathBuf,
    modified: i64,
    file: Option<String>,
    hash: Option<String>,
    gone: bool,
}

fn lost(db: &Connection, sample: &str, size: u64) -> Result<Vec<Lost>> {
    let mut s = db.prepare_cached("SELECT id,path,modified,file,hash FROM clips WHERE sample=? AND size=?").map_err(sql)?;
    let rows = s.query_map(params![sample, size as i64], |r| Ok(Lost { id: r.get(0)?, path: r.get::<_, String>(1)?.into(), modified: r.get(2)?, file: r.get(3)?, hash: r.get(4)?, gone: false })).map_err(sql)?;
    let mut all: Vec<Lost> = rows.collect::<rusqlite::Result<_>>().map_err(sql)?;
    all.retain_mut(|l| {
        l.gone = is_gone(&l.path);
        l.gone || fs::metadata(&l.path).is_ok_and(|m| differs(&l.path, &m, size as i64, l.modified, sample))
    });
    Ok(all)
}

/// How many parts of two paths agree, counted from the file name back.
fn alike(a: &Path, b: &Path) -> usize {
    let (a, b) = (store::key(a), store::key(b));
    a.rsplit(['\\', '/']).zip(b.rsplit(['\\', '/'])).take_while(|(x, y)| x == y).count()
}

struct Arrival {
    key: String,
    path: PathBuf,
    info: Info,
}

#[derive(Clone, Copy)]
enum Claim {
    /// The clip's file is now here.
    Moved(i64),
    /// The clip's folder or drive is away, so this may be a backup copy. Both keep the details.
    Copied(i64),
}

/// Match new files with clips that lost theirs. Returns a claim for each arrival, and
/// the likely matches that could not be proved.
fn settle(db: &Connection, later: &[Arrival]) -> Result<(Vec<Option<Claim>>, Vec<Value>)> {
    let mut groups: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
    for (i, a) in later.iter().enumerate() { groups.entry((&a.info.sample, a.info.size)).or_default().push(i) }
    let (mut claims, mut doubts) = (vec![None; later.len()], Vec::new());
    for ((sample, size), mut new) in groups {
        let mut old = lost(db, sample, size)?;
        if old.is_empty() { continue }
        // The same file on the same disk: only its name changed.
        let mut here: HashMap<&str, usize> = new.iter().filter_map(|i| Some((later[*i].info.file.as_deref()?, *i))).collect();
        old.retain(|l| match l.file.as_deref().and_then(|f| here.remove(f)) {
            Some(i) => { claims[i] = Some(Claim::Moved(l.id)); false }
            None => true,
        });
        new.retain(|i| claims[*i].is_none());
        if size == 0 { continue }
        let mut pairs: Vec<(usize, usize, usize)> = new.iter().flat_map(|i| old.iter().enumerate().map(move |(j, l)| (alike(&later[*i].path, &l.path), *i, j))).collect();
        pairs.sort_by(|a, b| b.0.cmp(&a.0).then((&later[a.1].key, a.2).cmp(&(&later[b.1].key, b.2))));
        let (mut used, mut hashes, mut at) = (HashSet::new(), HashMap::new(), 0);
        while at < pairs.len() {
            let (score, i, j) = pairs[at];
            at += 1;
            if claims[i].is_some() || used.contains(&j) { continue }
            let (a, l) = (&later[i], &old[j]);
            // Matching pieces are not proof, so ask for the same date too, or the same full hash.
            // Files that were read whole need neither.
            let proved = files::whole(sample) || (a.info.modified - l.modified).abs() <= 2000 || l.hash.as_ref().is_some_and(|h|
                hashes.entry(i).or_insert_with(|| File::open(&a.path).and_then(|mut f| files::hash(&mut f)).ok()).as_ref() == Some(h));
            let tie = pairs[at..].iter().take_while(|p| p.0 == score && p.1 == i).any(|p| !used.contains(&p.2));
            if !proved || tie {
                if doubts.len() < 50 { doubts.push(json!({"clip": l.id, "was": l.path, "file": a.path})) }
                if tie { while pairs.get(at).is_some_and(|p| p.0 == score && p.1 == i) { at += 1 } }
                continue;
            }
            used.insert(j);
            let away = l.gone && l.path.parent().is_none_or(|p| !p.is_dir());
            claims[i] = Some(if away { Claim::Copied(l.id) } else { Claim::Moved(l.id) });
        }
    }
    // A name can only change hands if the clip that had it went somewhere too.
    // Otherwise that file was simply replaced, and its clip keeps the name.
    let mut owner = db.prepare("SELECT id FROM clips WHERE key=?").map_err(sql)?;
    let owners: Vec<Option<i64>> = later.iter().map(|a| owner.query_row([&a.key], |r| r.get(0)).optional().map_err(sql)).collect::<Result<_>>()?;
    loop {
        let moved: HashSet<i64> = claims.iter().filter_map(|c| match c { Some(Claim::Moved(id)) => Some(*id), _ => None }).collect();
        let blocked: Vec<usize> = (0..later.len()).filter(|i| claims[*i].is_some() && owners[*i].is_some_and(|o| !moved.contains(&o))).collect();
        if blocked.is_empty() { return Ok((claims, doubts)) }
        for i in blocked {
            let Some(Claim::Moved(id) | Claim::Copied(id)) = claims[i].take() else { continue };
            if doubts.len() < 50 { doubts.push(json!({"clip": id, "was": null, "file": later[i].path})) }
        }
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let start = Instant::now();
    store::only(config, "A scan", &["library", "folders", "threads"])?;
    // Nearly all the time goes on starting ffprobe, once for each file whose header Studio cannot read itself.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let threads = number(config, "threads", (cores / 2).clamp(4, 16) as f64, 1., 32.)? as usize;
    let folders = config["folders"].as_array().filter(|f| !f.is_empty()).ok_or("Choose at least one folder to scan")?;
    let folders = folders.iter().map(|f| local_path(f).map(|p| files::real(&p))).collect::<Result<Vec<_>>>()?;
    let inside = |root: &Path| { let mut k = store::key(root); let sep = if cfg!(windows) { '\\' } else { '/' }; if !k.ends_with(sep) { k.push(sep) } k };
    let roots: Vec<String> = folders.iter().map(|f| inside(f)).collect();
    // A typo must not leave an empty library behind.
    let library = local_path(&config["library"]).map_err(|_| "Choose where the library file is kept")?;
    let new_library = !library.exists();
    if new_library && !folders.iter().any(|f| f.is_dir()) {
        return Err(format!("This folder does not exist: {}", folders[0].display()));
    }
    let mut db = store::open(output, config, true)?;
    store::sound(&mut db)?;
    let known = known(&db)?;
    let mut walk = Walk::default();
    for (folder, root) in folders.iter().zip(&roots) {
        if folder.is_dir() {
            walk.folder(folder);
        } else if !known.keys().any(|k| k.starts_with(root)) {
            return Err(format!("This folder does not exist: {}", folder.display()));
        } else {
            walk.skip(folder, "This folder is not available. Its clips are marked missing.");
        }
    }
    let walked = start.elapsed();
    let mut work: Vec<(&String, &Found)> = walk.files.iter()
        .filter(|(k, f)| known.get(*k).is_none_or(|o| o.size != f.size as i64 || o.modified != f.modified)).collect();
    work.sort_by_key(|w| w.0);

    let (mut added, mut changed, mut moved, mut unreadable, mut busy) = (0, 0, 0, 0, Vec::new());
    let mut kept: HashSet<i64> = HashSet::new();
    let mut later: Vec<Arrival> = Vec::new();
    let mut by_sample: HashMap<&str, Vec<&Known>> = HashMap::new();
    for k in known.values() { by_sample.entry(&k.sample).or_default().push(k) }
    // Whether a clip with this footage has lost its file, asked once for each kind of footage.
    let asked: Mutex<HashMap<String, bool>> = Mutex::default();
    let looking = |sample: &str| -> bool {
        let Some(list) = by_sample.get(sample) else { return false };
        *asked.lock().unwrap().entry(sample.to_owned()).or_insert_with(|| list.iter().any(|k| fs::metadata(&k.path)
            .map_or_else(|_| is_gone(Path::new(&k.path)), |m| m.len() as i64 != k.size || modified(&m) != k.modified)))
    };
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| -> Result<()> {
        let (send, receive) = mpsc::sync_channel(threads * 2);
        for _ in 0..threads.min(work.len()) {
            let (send, next, work, looking, known) = (send.clone(), &next, &work, &looking, &known);
            scope.spawn(move || while let Some((key, found)) = work.get(next.fetch_add(1, Relaxed)) {
                // A file under its own name is here because its date changed, so its details are read again.
                let own = |sample: &str| known.get(*key).is_some_and(|k| k.sample == sample);
                if send.send((*key, *found, read(&found.path, found.kind, |sample| !own(sample) && looking(sample)))).is_err() { break }
            });
        }
        drop(send);
        let mut waiting = Vec::new();
        loop {
            let more = receive.recv().map(|m| waiting.push(m)).is_ok();
            let deadline = Instant::now() + Duration::from_secs(2);
            while more && waiting.len() < 200 {
                match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) { Ok(m) => waiting.push(m), Err(_) => break }
            }
            if waiting.is_empty() { return Ok(()) }
            let t = store::begin(&mut db)?;
            for (key, found, info) in waiting.drain(..) {
                let info = match info {
                    Ok(Some(i)) => i,
                    Ok(None) => { busy.push((found.path.clone(), "Still being written. Scan again when it is finished.".to_owned())); continue }
                    Err(e) if e.starts_with("FFmpeg") || e.starts_with("Cannot start") => return Err(e),
                    Err(e) => { busy.push((found.path.clone(), e)); continue }
                };
                // Look again inside the transaction: another scan may have added it.
                let old: Option<(i64, bool)> = t.query_row("SELECT id,sample=?2 AND size=?3 FROM clips WHERE key=?1", params![key, info.sample, info.size as i64], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(sql)?;
                match old {
                    Some((id, true)) if info.probed => { unreadable += info.problem.is_some() as usize; store_clip(&t, Some(id), &found.path, &info, false)?; }
                    Some((id, true)) => keep_clip(&t, id, &found.path, &info)?,
                    // New footage under a known name, or a clip that may have moved, waits until every file has been seen.
                    None if info.probed => { added += 1; unreadable += info.problem.is_some() as usize; kept.insert(store_clip(&t, None, &found.path, &info, false)?); }
                    _ => later.push(Arrival { key: key.clone(), path: found.path.clone(), info }),
                }
            }
            store::index_chosen(&t)?;
            t.execute("DELETE FROM chosen", []).map_err(sql)?;
            store::save(t)?;
        }
    })?;
    drop(asked);

    let (claims, possible) = settle(&db, &later)?;
    let probe_all = |list: &mut [&mut Arrival]| std::thread::scope(|scope| {
        let share = list.len().div_ceil(threads).max(1);
        let jobs: Vec<_> = list.chunks_mut(share).map(|part| scope.spawn(|| part.iter_mut().try_for_each(|a| probe(&a.path, &mut a.info)))).collect();
        jobs.into_iter().try_for_each(|j| j.join().unwrap())
    });
    // Moved and also given a new date.
    let dates: HashMap<i64, i64> = known.values().map(|k| (k.id, k.modified)).collect();
    let dated = |a: &Arrival, id: i64| dates.get(&id) != Some(&a.info.modified);
    probe_all(&mut later.iter_mut().zip(&claims).filter(|(a, c)| matches!(c, Some(Claim::Moved(id)) if dated(a, *id))).map(|(a, _)| a).collect::<Vec<_>>())?;
    if claims.iter().any(|c| matches!(c, Some(Claim::Moved(_)))) {
        let t = store::begin(&mut db)?;
        // Two clips can trade names, so clear every name first.
        for claim in claims.iter().flatten() {
            if let Claim::Moved(id) = claim { t.execute("UPDATE clips SET key='?'||id WHERE id=?", [id]).map_err(sql)?; }
        }
        for (a, claim) in later.iter().zip(&claims) {
            let Some(Claim::Moved(id)) = claim else { continue };
            if t.query_row("SELECT 1 FROM clips WHERE key=?", [&a.key], |_| Ok(())).optional().map_err(sql)?.is_some() {
                return Err("Another scan is changing these clips. Scan again when it is done.".into());
            }
            moved += 1;
            if dated(a, *id) { store_clip(&t, Some(*id), &a.path, &a.info, false)?; } else { keep_clip(&t, *id, &a.path, &a.info)? }
            kept.insert(*id);
        }
        store::index_chosen(&t)?;
        t.execute("DELETE FROM chosen", []).map_err(sql)?;
        store::save(t)?;
    }
    let mut copied = 0;
    let mut rest: Vec<(Arrival, Option<Claim>)> = later.into_iter().zip(claims).filter(|(_, c)| !matches!(c, Some(Claim::Moved(_)))).collect();
    for batch in rest.chunks_mut(200) {
        probe_all(&mut batch.iter_mut().map(|(a, _)| a).collect::<Vec<_>>())?;
        let t = store::begin(&mut db)?;
        for (a, claim) in batch {
            unreadable += a.info.problem.is_some() as usize;
            let old: Option<i64> = t.query_row("SELECT id FROM clips WHERE key=?", [&a.key], |r| r.get(0)).optional().map_err(sql)?;
            let id = store_clip(&t, old, &a.path, &a.info, old.is_some())?;
            kept.insert(id);
            match old { Some(_) => changed += 1, None => added += 1 }
            if let (Some(Claim::Copied(from)), None) = (claim, old) {
                copied += 1;
                share_details(&t, *from, id)?;
            }
        }
        store::index_chosen(&t)?;
        t.execute("DELETE FROM chosen", []).map_err(sql)?;
        store::save(t)?;
    }

    let (mut missing, mut returned) = (Vec::new(), Vec::new());
    for (k, o) in known.iter().filter(|(k, o)| !kept.contains(&o.id) && roots.iter().any(|r| k.starts_with(r))) {
        if walk.files.contains_key(k) {
            if o.missing { returned.push(o.id) }
        } else if !o.missing && is_gone(Path::new(&o.path)) {
            missing.push(o.id);
        }
    }
    if !missing.is_empty() || !returned.is_empty() {
        let t = store::begin(&mut db)?;
        for (list, value) in [(&missing, 1), (&returned, 0)] {
            let mut s = t.prepare("UPDATE clips SET missing=? WHERE id=?").map_err(sql)?;
            for id in list { s.execute(params![value, id]).map_err(sql)?; }
        }
        store::save(t)?;
    }
    let read = work.len();
    for (path, reason) in busy { walk.skip(&path, &reason) }
    let (total, gone): (i64, i64) = db.query_row("SELECT count(*),ifnull(sum(missing),0) FROM clips", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?;
    Ok(json!({"library": config["library"], "revision": store::revision(&db)?, "found": walk.files.len(), "read": read,
        "added": added, "changed": changed, "moved": moved, "details_copied": copied, "possible_moves": possible, "new_library": new_library, "newly_missing": missing.len(), "returned": returned.len(), "unreadable": unreadable,
        "skipped": walk.skips, "skipped_files": walk.skipped, "clips": total, "missing": gone,
        "walk_seconds": round(walked.as_secs_f64()), "seconds": round(start.elapsed().as_secs_f64())}))
}

/// Compare every clip with its file. Only a file with a new date is opened, to see whether its contents changed too.
pub fn check(output: &Path, config: &Value) -> Result<Value> {
    let start = Instant::now();
    store::only(config, "A check", &["library", "backup"])?;
    let mut db = store::open(output, config, false)?;
    let sound: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(sql)?;
    if sound != "ok" {
        return Err("This library file is damaged. Use a backup copy.".into());
    }
    let mut s = db.prepare("SELECT id,path,size,modified,missing,changed,sample FROM clips ORDER BY id").map_err(sql)?;
    type Row = (i64, String, i64, i64, bool, bool, String);
    let rows: Vec<Row> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).map_err(sql)?
        .collect::<rusqlite::Result<_>>().map_err(sql)?;
    drop(s);
    let (mut missing, mut changed, mut updates) = (Vec::new(), Vec::new(), Vec::new());
    for (id, path, size, time, was_missing, was_changed, sample) in &rows {
        let (gone, differs) = match fs::metadata(path) {
            Ok(m) => (false, *was_changed || differs(Path::new(path), &m, *size, *time, sample)),
            Err(_) => (is_gone(Path::new(path)) || *was_missing, *was_changed),
        };
        if gone { missing.push(json!({"id": id, "path": path})) }
        if differs { changed.push(json!({"id": id, "path": path})) }
        if (gone, differs) != (*was_missing, *was_changed) { updates.push((gone, differs, *id)) }
    }
    if !updates.is_empty() {
        let t = store::begin(&mut db)?;
        for u in &updates { t.execute("UPDATE clips SET missing=?,changed=? WHERE id=?", *u).map_err(sql)?; }
        store::save(t)?;
    }
    let mut backup = Value::Null;
    if config["backup"] == true {
        let copy = output.join("library-backup.lclib");
        db.execute("VACUUM INTO ?", [copy.to_string_lossy()]).map_err(sql)?;
        backup = json!(copy);
    }
    let first = |v: &Vec<Value>| v.iter().take(500).cloned().collect::<Vec<_>>();
    Ok(json!({"library": config["library"], "revision": store::revision(&db)?, "clips": rows.len(), "missing": missing.len(), "changed": changed.len(),
        "missing_clips": first(&missing), "changed_clips": first(&changed), "backup": backup, "seconds": round(start.elapsed().as_secs_f64())}))
}
