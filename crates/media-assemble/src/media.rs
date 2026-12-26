//! What a file on disk really holds. Saved transcripts can be older than the file, or belong to another one.
use crate::Result;
use media_core::ff;
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
    process::Stdio,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Media {
    /// Seconds of picture and of sound. None when there is none, 0 when the file does not say.
    pub video: Option<f64>,
    pub audio: Option<f64>,
    /// Width divided by height as it is shown, after rotation and stretched pixels.
    pub shape: Option<f64>,
    /// The part that stops too soon, the seconds it should last and the seconds it does.
    pub short: Option<(&'static str, f64, f64)>,
    /// How long the file should be could not be checked, so nothing can be told about its end.
    pub open_ended: bool,
    /// Seconds of nothing but zeros at the end, where no packet can show whether they belong there.
    pub blank_end: Option<f64>,
}

impl Media {
    /// What to tell a person when the file promises more than it holds.
    pub fn cut_off(&self, file: &Path) -> Option<String> {
        let (what, stated, real) = self.short?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        Some(format!("{name} is not complete. Its {what} should last {stated:.1} seconds, but only the first {real:.1} seconds are there. It may be half copied, so copy it again from the original."))
    }
    /// What to tell a person about how much of the file is there.
    pub fn check(&self, file: &Path) -> Option<String> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        self.cut_off(file).map(|m| format!("{m} Only the part that is there was used."))
            .or_else(|| self.blank_end.map(|s| format!("The last {s:.1} seconds of {name} are exactly zero. That can be silence or padding that belongs there, but a half copied file can look the same. Check that its end is there.")))
            .or_else(|| self.open_ended.then(|| format!("The end of {name} could not be checked, so a half copy cannot be noticed. Check that its end is there.")))
    }
    /// Seconds for which everything in the file runs.
    pub fn length(&self) -> f64 {
        [self.video, self.audio].into_iter().flatten().filter(|d| *d > 0.).reduce(f64::min).unwrap_or(0.)
    }
}

/// Starting a program for every file takes most of the time, so a few run at once. Keeps the order.
pub fn each<T: Sync, R: Send>(items: &[T], job: impl Fn(usize, &T) -> Result<R> + Sync) -> Vec<Result<R>> {
    let part = items.len().div_ceil(6).max(1);
    let job = &job;
    std::thread::scope(|s| {
        let jobs: Vec<_> = items.chunks(part).enumerate().map(|(k, list)| s.spawn(move || list.iter().enumerate().map(|(i, x)| job(k * part + i, x)).collect::<Vec<_>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_else(|_| vec![Err("A recording could not be read".into())])).collect()
    })
}

/// When a packet ends, by the file's own clock, and where its bytes are.
struct Packet {
    start: f64,
    end: f64,
    at: u64,
    size: u64,
}

/// The packets of the chosen streams, everywhere or only around some times.
fn packets(file: &Path, streams: &[u64], around: &[f64]) -> Result<Vec<Vec<Packet>>> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_entries", "packet=stream_index,pts_time,dts_time,duration_time,size,pos", "-of", "csv=p=0"]);
    if !around.is_empty() {
        c.args(["-read_intervals", &around.iter().map(|t| format!("{t:.3}%+{:.0}", 2. * NEAR)).collect::<Vec<_>>().join(",")]);
    }
    ff::input(&mut c, file);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let mut all: Vec<Vec<Packet>> = streams.iter().map(|_| vec![]).collect();
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(|l| l.ok()) {
        let parts: Vec<&str> = line.split(',').collect();
        let part = |i: usize| parts.get(i).and_then(|p| p.parse::<f64>().ok());
        let Some(k) = part(0).and_then(|i| streams.iter().position(|s| *s == i as u64)) else { continue };
        // AVI has no display times for its pictures, only the order they are decoded in.
        if let Some(start) = part(1).or(part(2)) {
            all[k].push(Packet { start, end: start + part(3).unwrap_or(0.), size: part(4).unwrap_or(0.) as u64, at: part(5).unwrap_or(0.) as u64 });
        }
    }
    child.wait().map_err(|e| e.to_string())?;
    Ok(all)
}

/// A copy that stopped can already have its full size, with nothing but zeros in the rest.
fn blank(file: &mut File, p: &Packet) -> bool {
    let mut bytes = vec![0; p.size.min(4096) as usize];
    p.size >= 16 && p.at > 0 && file.seek(SeekFrom::Start(p.at)).and_then(|_| file.read_exact(&mut bytes)).is_ok() && bytes.iter().all(|b| *b == 0)
}

/// The size in bytes that a file promises at its start, for kinds where FFprobe takes what is left
/// for the whole. Zero when the program that wrote it left that open.
fn promised(file: &mut File) -> Option<u64> {
    let mut head = [0; 40];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    let long = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
    let four: [u8; 4] = head[4..8].try_into().unwrap();
    let there = file.metadata().ok()?.len();
    let size = match &head[..4] {
        b"RIFF" => u32::from_le_bytes(four) as u64 + 8,
        b"FORM" => u32::from_be_bytes(four) as u64 + 8,
        b"RF64" if &head[12..16] == b"ds64" => long(20).saturating_add(8),
        b"riff" => long(16),
        _ => return None,
    };
    // Programs that write as they go leave nothing or a huge size here.
    Some(if size <= 8 || size > there && size >= 0x7fff_f000 && &head[..4] == b"RIFF" || size > 1 << 50 { 0 } else { size })
}

/// Whether an MP4 was written in pieces that follow each other. Its header knows only the first ones,
/// so a copy that stopped looks like a shorter file.
fn in_pieces(file: &mut File) -> bool {
    // The next box: its name, where its content starts and where it ends.
    let mut next = |at: u64, end: u64| -> Option<([u8; 4], u64, u64)> {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head[..8]).ok()?;
        let (size, start) = match u32::from_be_bytes(head[..4].try_into().unwrap()) as u64 {
            0 => (end - at, 8),
            1 => {
                file.read_exact(&mut head[8..]).ok()?;
                (u64::from_be_bytes(head[8..].try_into().unwrap()), 16)
            }
            n => (n, 8),
        };
        (size >= start).then(|| (head[4..8].try_into().unwrap(), at + start, at.saturating_add(size).min(end)))
    };
    let (mut at, mut end, mut inside) = (0, u64::MAX, false);
    while at < end {
        let Some((name, start, stop)) = next(at, end) else { return false };
        match &name {
            b"mvex" if inside => return true,
            b"moov" if !inside => (at, end, inside) = (start, stop, true),
            _ => at = stop,
        }
    }
    false
}

/// How many bytes at the end are zero.
fn zeros(file: &mut File) -> u64 {
    let long = file.metadata().map_or(0, |m| m.len());
    let mut left = long;
    let mut bytes = vec![0; 1 << 20];
    while left > 0 {
        let part = &mut bytes[..left.min(1 << 20) as usize];
        let at = left - part.len() as u64;
        if file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(part)).is_err() {
            break;
        }
        if let Some(k) = part.iter().rposition(|b| *b != 0) {
            return long - (at + k as u64 + 1);
        }
        left = at;
    }
    long - left
}

/// Exact silence at the end this long is worth a word, in seconds.
const BLANK: f64 = 3.;
/// How close to its stated end a stream is looked at, in seconds.
const NEAR: f64 = 5.;

/// One stream as the header describes it.
struct Stream {
    what: &'static str,
    index: u64,
    /// Where it should end by the file's own clock, and whether the stream says so itself.
    end: f64,
    own: bool,
    /// Zeros are ordinary silence or black in raw sound and pictures.
    raw: bool,
}

/// Where each stream really ends, when one of them ends before the file says. Only a few packets
/// near the end are read, unless something is missing there.
fn ends_early(file: &Path, streams: &[Stream]) -> Result<Option<Vec<f64>>> {
    let ids: Vec<u64> = streams.iter().map(|s| s.index).collect();
    let mut bytes = File::open(file).map_err(|e| e.to_string())?;
    let mut around: Vec<f64> = streams.iter().map(|s| (s.end - NEAR).max(0.)).collect();
    around.sort_by(f64::total_cmp);
    around.dedup_by(|b, a| *b - *a < NEAR);
    let near = packets(file, &ids, &around)?;
    if streams.iter().zip(&near).all(|(s, list)| list.iter().max_by(|a, b| a.end.total_cmp(&b.end)).is_some_and(|p| p.end >= s.end - 1. && (s.raw || !blank(&mut bytes, p)))) {
        return Ok(None);
    }
    let mut all = packets(file, &ids, &[])?;
    let mut ends = Vec::new();
    let mut gaps = Vec::new();
    for (s, list) in streams.iter().zip(&mut all) {
        list.sort_by(|a, b| a.start.total_cmp(&b.start));
        // Files are copied from front to back, so everything after the first blank packet is blank.
        let there = if s.raw { list.len() } else { list.partition_point(|p| !blank(&mut bytes, p)) };
        ends.push(list[..there].iter().map(|p| p.end).fold(0., f64::max));
        // A screen recording can hold one picture for long, so such a gap is no damage.
        gaps.push(list[..there].windows(2).map(|w| w[1].start - w[0].start).fold(0.5, f64::max) * 2.);
    }
    let last = ends.iter().copied().fold(0., f64::max);
    let short = |i: usize| ends[i] < streams[i].end - gaps[i] && (streams[i].own || last < streams[i].end - gaps[i]);
    Ok((0..streams.len()).any(short).then(|| (0..streams.len()).map(|i| if short(i) { ends[i] } else { streams[i].end }).collect()))
}

pub fn look(file: &Path) -> Result<Media> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "warning", "-show_entries", "format=format_name,duration,start_time:stream=index,codec_name,start_time,codec_type,duration,width,height,sample_aspect_ratio:stream_disposition=attached_pic:stream_tags=DURATION,rotate:stream_side_data=rotation", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let seconds = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).filter(|d| *d > 0.);
    let whole = seconds(&v["format"]["duration"]);
    // Matroska keeps stream lengths in a tag such as 00:00:05.000000000.
    let length = |s: &Value| {
        let tag = || s["tags"]["DURATION"].as_str()?.split(':').try_fold(0., |t, p| Some(t * 60. + p.parse::<f64>().ok()?)).filter(|d| *d > 0.);
        seconds(&s["duration"]).or_else(tag).or(whole).unwrap_or(0.)
    };
    let streams = v["streams"].as_array().map_or(&[][..], |s| s);
    let video = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    if !out.status.success() || video.is_none() && audio.is_none() {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("{name} is empty or damaged. No picture or sound can be read from it. It may be half copied, so copy it again from the original"));
    }
    let shape = video.and_then(|s| {
        let pixel = s["sample_aspect_ratio"].as_str().and_then(|r| r.split_once(':')).and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)).filter(|r| r.is_finite() && *r > 0.).unwrap_or(1.);
        let shape = s["width"].as_f64()? * pixel / s["height"].as_f64().filter(|h| *h > 0.)?;
        let turn = s["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).or_else(|| s["tags"]["rotate"].as_str()?.parse().ok()).unwrap_or(0.);
        Some(if (turn / 90.).round() as i64 % 2 == 0 { shape } else { 1. / shape })
    });
    let mut media = Media { video: video.map(length), audio: audio.map(length), shape, ..Default::default() };
    let zero = v["format"]["start_time"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.);
    let format = v["format"]["format_name"].as_str().unwrap_or("");
    let stated = media.video.unwrap_or(0.).max(media.audio.unwrap_or(0.));
    let raw = |s: &Value| s["codec_name"].as_str().is_some_and(|c| c.starts_with("pcm") || c == "rawvideo");
    let mut bytes = File::open(file).map_err(|e| e.to_string())?;
    let there = bytes.metadata().map_err(|e| e.to_string())?.len().max(1) as f64;
    let promise = promised(&mut bytes);
    if let Some(share) = promise.filter(|p| *p > 0).map(|p| there / p as f64).filter(|s| (1. - s) * stated / s > 0.5) {
        media.short = Some((if video.is_some() { "picture and sound" } else { "sound" }, stated / share, stated));
        return Ok(media);
    }
    // A length only counts when the file states it. These two kinds have none, so FFprobe takes it
    // from their last packet. For others it says that it is guessing from the size.
    let guessed = String::from_utf8_lossy(&out.stderr).contains("Estimating duration");
    let measured = ["mpeg", "ogg"].iter().any(|f| format.contains(f));
    media.open_ended = measured || stated <= 0. || match promise {
        Some(size) => size == 0,
        None => guessed,
    };
    // A guess can be far off, and words past it would be refused. The packets know better.
    if let (true, None, Some(index)) = (guessed && media.open_ended, video, audio.and_then(|s| s["index"].as_u64())) {
        media.audio = packets(file, &[index], &[])?[0].iter().map(|p| p.end).reduce(f64::max).or(media.audio);
    }
    let all_raw = [video, audio].into_iter().flatten().all(raw);
    let pieces = format.contains("mov") && in_pieces(&mut bytes);
    if media.open_ended || all_raw || pieces {
        let blank = zeros(&mut bytes) as f64;
        // Zeros in raw sound count as seconds of it. In other files they come after everything that can be read.
        let share = blank / if all_raw { there } else { (there - blank).max(1.) };
        media.blank_end = Some(share * media.video.unwrap_or(0.).max(media.audio.unwrap_or(0.))).filter(|s| *s >= BLANK);
    }
    if media.open_ended {
        return Ok(media);
    }
    // What the pieces themselves promise is still looked at below.
    media.open_ended = pieces;
    let of = |what: &'static str, s: Option<&Value>, long: Option<f64>| s.zip(long.filter(|l| *l > 0.)).and_then(|(s, long)| {
        let start = s["start_time"].as_str().and_then(|t| t.parse::<f64>().ok()).filter(|_| seconds(&s["duration"]).is_some()).unwrap_or(zero);
        Some(Stream { what, index: s["index"].as_u64()?, end: start + long, own: seconds(&s["duration"]).is_some() || s["tags"]["DURATION"].is_string(), raw: raw(s) })
    });
    let streams: Vec<Stream> = [of("picture", video, media.video), of("sound", audio, media.audio)].into_iter().flatten().collect();
    if let Some(ends) = ends_early(file, &streams)? {
        for (s, end) in streams.iter().zip(&ends).filter(|(s, e)| **e < s.end) {
            let part = if s.what == "picture" { &mut media.video } else { &mut media.audio };
            let long = part.unwrap_or(0.);
            // Zero would mean that the length is not known.
            let real = (long - (s.end - end)).max(0.01);
            *part = Some(real);
            media.short = Some(match media.short {
                Some((_, l, r)) => ("picture and sound", long.max(l), real.max(r)),
                None => (s.what, long, real),
            });
        }
    }
    Ok(media)
}
