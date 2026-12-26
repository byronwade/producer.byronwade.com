//! Reading facts about one file: its hash, its streams and its frame times.
use crate::{ff, os, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
    time::UNIX_EPOCH,
};

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash(path: &Path) -> std::io::Result<String> {
    Ok(hash_and_find(&File::open(path)?, b"")?.0)
}

/// The hash of an open file, and whether it contains `mark`.
pub fn hash_and_find(mut file: &File, mark: &[u8]) -> std::io::Result<(String, bool)> {
    let (mut hash, mut buffer) = (Sha256::new(), vec![0; 1 << 20]);
    // The end of the last block stays in front of the next one, so a mark across the border is seen.
    let (mut kept, mut found) = (0, mark.is_empty());
    loop {
        let n = file.read(&mut buffer[kept..])?;
        if n == 0 {
            return Ok((hex(&hash.finalize()), found));
        }
        hash.update(&buffer[kept..kept + n]);
        if !found {
            let end = kept + n;
            found = buffer[..end].windows(mark.len()).any(|w| w == mark);
            kept = end.min(mark.len() - 1);
            buffer.copy_within(end - kept..end, 0);
        }
    }
}

/// Size, and change time in milliseconds.
pub fn stamp(path: &Path) -> std::io::Result<(u64, u64)> {
    let meta = path.metadata()?;
    let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    Ok((meta.len(), time.map_or(0, |d| d.as_millis() as u64)))
}

/// Everything ffprobe knows about the container and its streams.
pub fn details(path: &Path) -> Result<Value> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_format", "-show_streams", "-of", "json"]);
    ff::input(&mut c, path);
    let out = c.output().map_err(ff::missing)?;
    match serde_json::from_slice::<Value>(&out.stdout) {
        Ok(v) if out.status.success() && v["streams"].is_array() => Ok(v),
        _ => Err(format!("Cannot read this media: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}

/// A tag by name. Matroska writes its names in capitals.
pub fn tag<'a>(part: &'a Value, name: &str) -> Option<&'a str> {
    part["tags"].as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))?.1.as_str()
}

pub fn seconds(value: &Value) -> Option<f64> {
    value.as_str()?.parse().ok()
}

/// Start a program that ends when this one does.
pub fn start(c: &mut Command) -> Result<Child> {
    let mut child = c.spawn().map_err(ff::missing)?;
    if let Err(e) = os::tie(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Cannot start FFmpeg safely: {e}"));
    }
    Ok(child)
}

/// Lines from ffprobe about each packet or frame, with their values split at the commas.
fn each(path: &Path, args: &[&str], mut line: impl FnMut(Vec<&str>)) -> Result<()> {
    let mut c = ff::command("ffprobe");
    // With more threads, ffprobe loses the last frames of a damaged file.
    c.args(["-v", "error", "-threads", "1", "-of", "csv=p=0"]).args(args);
    ff::input(&mut c, path);
    let mut child = start(c.stdout(Stdio::piped()).stderr(Stdio::null()))?;
    for text in BufReader::new(child.stdout.take().unwrap()).lines() {
        line(text.map_err(|e| e.to_string())?.trim().split(',').collect());
    }
    if child.wait().map_err(|e| e.to_string())?.success() { Ok(()) } else { Err("Cannot read all of this media".into()) }
}

const NO_TIMES: &str = "Cannot read the frame times of this video";

/// What the packets say, without decoding anything.
pub struct Packets {
    /// Shown frame times in stream ticks, in order.
    pub times: Vec<i64>,
    /// When each other stream ends, in seconds.
    pub ends: HashMap<u64, f64>,
}

pub fn packets(path: &Path, video: u64) -> Result<Packets> {
    let (mut times, mut ends, mut known) = (Vec::new(), HashMap::new(), true);
    each(path, &["-show_entries", "packet=stream_index,pts,pts_time,duration_time,flags"], |v| {
        let (Some(stream), true) = (v[0].parse::<u64>().ok(), v.len() >= 5) else { return };
        // D marks packets that an edit list hides.
        if v[4].contains('D') {
            return;
        }
        if stream != video {
            if let (Ok(at), Ok(length)) = (v[2].parse::<f64>(), v[3].parse::<f64>()) {
                let end = ends.entry(stream).or_insert(at);
                *end = end.max(at + length);
            }
        } else if let Ok(t) = v[1].parse() {
            times.push(t);
        } else {
            known = false;
        }
    })
    .map_err(|_| NO_TIMES)?;
    if !known || times.is_empty() {
        return Err(NO_TIMES.into());
    }
    times.sort_unstable();
    Ok(Packets { times, ends })
}

/// Frame times found by decoding. Slow, but settles files whose packets and frames do not line up one to one.
pub fn decoded_times(path: &Path, video: u64) -> Result<Vec<i64>> {
    let (mut times, mut known) = (Vec::new(), true);
    each(path, &["-select_streams", &video.to_string(), "-show_entries", "frame=best_effort_timestamp"], |v| match v[0] {
        "" => {}
        t => match t.parse() {
            Ok(t) => times.push(t),
            Err(_) => known = false,
        },
    })
    .map_err(|_| NO_TIMES)?;
    if !known || times.is_empty() {
        return Err(NO_TIMES.into());
    }
    times.sort_unstable();
    Ok(times)
}

pub struct Piece {
    pub at: f64,
    pub place: u64,
    pub size: u64,
    pub video: bool,
}

/// Picture and sound packets in the first seconds, at a few places between, and at the end.
/// None if any packet does not say where it is in the file.
pub fn pieces(path: &Path, start: f64, duration: f64) -> Option<Vec<Piece>> {
    let mut spots = format!("{start}%+{FIRST}");
    for part in [0.25, 0.5, 0.75] {
        spots += &format!(",{}%+#8", start + duration * part);
    }
    spots += &format!(",{}%", start + (duration - 1.).max(0.));
    let (mut found, mut known) = (Vec::new(), true);
    each(path, &["-read_intervals", &spots, "-show_entries", "packet=codec_type,pts_time,dts_time,size,pos"], |v| {
        if v.len() < 5 || !matches!(v[0], "video" | "audio") {
            return;
        }
        let at = v[2].parse::<f64>().or_else(|_| v[1].parse()).ok();
        match (at, v[4].parse(), v[3].parse()) {
            (Some(at), Ok(place), Ok(size)) => found.push(Piece { at: at - start, place, size, video: v[0] == "video" }),
            _ => known = false,
        }
    })
    .ok()?;
    found.sort_by_key(|p| p.place);
    found.dedup_by_key(|p| p.place);
    known.then_some(found)
}

/// Seconds read from the start of a file to see how its size varies.
pub const FIRST: f64 = 4.;
