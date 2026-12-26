//! Reading frames by time, forward or backward, and saving mattes.
use crate::{ff, round, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{atomic::{AtomicUsize, Ordering}, mpsc::{channel, Receiver}, Mutex},
    time::SystemTime,
};

pub struct Info {
    pub file: PathBuf,
    /// Picture size as shown, after any rotation tag.
    pub width: usize,
    pub height: usize,
    /// Frame rate of the matte as a fraction, such as 30000/1001.
    pub rate: (u64, u64),
    /// When each frame in the chosen range shows, in seconds from the start of the file.
    pub times: Vec<f64>,
    /// False when frames do not come at an even pace, as on phones and screen recordings.
    pub even: bool,
    /// Which matte frame each source frame starts on.
    slots: Vec<usize>,
    /// What the file's own clock shows at its start.
    base: f64,
    /// Middle of the gap before the first chosen frame, or none at the very start.
    lead: Option<f64>,
    /// The range runs to the end of the file.
    tail: bool,
    /// Times of the keyframes. Empty when the file's times are only known by decoding it from the start.
    keys: Vec<f64>,
    /// How careful seeking has to be in this file. See `Reader::new`.
    care: AtomicUsize,
    /// Frames that could not be read. The picture before stands in for each.
    gaps: Mutex<BTreeSet<usize>>,
    stamp: Option<(u64, SystemTime)>,
}

fn stamp(file: &Path) -> Option<(u64, SystemTime)> {
    let m = file.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// Start FFmpeg on a file. Every frame's time in microseconds arrives on the channel, in the order
/// the frames do, so a lost frame can never shift the ones after it.
fn decode(file: &Path, seek: Option<f64>, filter: &str, format: &str) -> Result<(Child, Receiver<Option<i64>>)> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostats", "-loglevel", "repeat+info", "-nostdin", "-threads", "4", "-copyts"]);
    if let Some(t) = seek {
        c.args(["-noaccurate_seek", "-ss", &format!("{t:.6}")]);
    }
    ff::input(&mut c, file);
    c.args(["-map", "0:V:0", "-fps_mode", "passthrough", "-vf", &format!("settb=1/1000000,{filter}showinfo=checksum=0"), "-f", format, "-"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let log = BufReader::new(child.stderr.take().unwrap());
    let (send, times) = channel();
    std::thread::spawn(move || {
        for line in log.split(b'\n').map_while(|l| l.ok()) {
            let line = String::from_utf8_lossy(&line);
            if !line.starts_with("[Parsed_showinfo") {
                continue;
            }
            if let Some((_, rest)) = line.split_once(" pts:") {
                let _ = send.send(rest.split_whitespace().next().and_then(|t| t.parse().ok()));
            }
        }
    });
    Ok((child, times))
}

struct Listing {
    streams: Value,
    /// Shown time of each packet, none where the file does not say.
    times: Vec<Option<f64>>,
    keys: Vec<f64>,
}

fn list(file: &Path, base: f64, from: Option<f64>, end: Option<f64>) -> Result<Listing> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries",
        "stream=width,height,avg_frame_rate,r_frame_rate:stream_side_data=rotation:packet=pts_time,flags", "-of", "json=c=1"]);
    if from.is_some() || end.is_some() {
        let time = |t: Option<f64>| t.map_or(String::new(), |t| format!("{:.6}", t + base));
        c.args(["-read_intervals", &format!("{}%{}", time(from), time(end.map(|e| e + 2.)))]);
    }
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let mut v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Cannot read this video")?;
    let time = |p: &Value| Some(p["pts_time"].as_str()?.parse::<f64>().ok()? - base);
    let has = |p: &Value, flag: char| p["flags"].as_str().unwrap_or("").contains(flag);
    let mut packets: Vec<&Value> = v["packets"].as_array().into_iter().flatten().filter(|p| !has(p, 'D')).collect();
    if from.is_none() {
        // A stream cut out of a longer one can begin with frames that nothing can decode.
        packets.drain(..packets.iter().position(|p| has(p, 'K')).unwrap_or(0));
    }
    let times = packets.iter().map(|p| time(p)).collect();
    let mut keys: Vec<f64> = packets.iter().filter(|p| has(p, 'K')).filter_map(|p| time(p)).collect();
    keys.sort_by(f64::total_cmp);
    Ok(Listing { streams: v["streams"].take(), times, keys })
}

const COMMON: [(u64, u64); 16] = [(10, 1), (12, 1), (25, 2), (15000, 1001), (15, 1), (20, 1), (24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1),
    (50, 1), (60000, 1001), (60, 1), (120000, 1001), (120, 1)];

fn value(r: (u64, u64)) -> f64 {
    r.0 as f64 / r.1 as f64
}

/// The matte's frame rate, and the matte frame that each source frame starts on.
fn pace(times: &[f64], measured: &[(u64, u64)]) -> ((u64, u64), Vec<usize>) {
    // Files round their times, some to a 600th of a second. More than that is real unevenness.
    let grid = |r: (u64, u64)| -> Option<Vec<usize>> {
        let step = 1. / value(r);
        let slots: Vec<usize> = times.iter().map(|t| ((t - times[0]) / step).round() as usize).collect();
        let fits = times.iter().zip(&slots).all(|(t, s)| (t - times[0] - *s as f64 * step).abs() < (step * 0.25).min(0.0017));
        (fits && slots.windows(2).all(|s| s[0] < s[1])).then_some(slots)
    };
    // The average is measured, so it can be a hair off the real rate. Use the real one when times agree.
    let off = |c: &(u64, u64)| (value(*c) / value(measured[0]) - 1.).abs();
    let mut near: Vec<_> = COMMON.into_iter().filter(|c| off(c) < 0.002).collect();
    near.sort_by(|a, b| off(a).total_cmp(&off(b)));
    near.extend(measured);
    let even = near.iter().find_map(|r| grid(*r).filter(|s| s[s.len() - 1] + 1 == s.len()).map(|s| (*r, s)));
    let mut slow: Vec<_> = COMMON.into_iter().chain(measured.iter().copied()).filter(|r| value(*r) <= 120.).collect();
    slow.sort_by(|a, b| value(*a).total_cmp(&value(*b)));
    if let Some(even) = even {
        return even;
    }
    if let Some(first) = slow.iter().find(|r| grid(**r).is_some()) {
        // A short clip fits 29.97 and 30 alike. Take the closer one.
        let miss = |r: &(u64, u64)| times.iter().map(|t| { let s = (t - times[0]) * value(*r); (s - s.round()).abs() }).fold(0., f64::max);
        let best = slow.iter().filter(|r| (value(**r) / value(*first) - 1.).abs() < 0.002 && grid(**r).is_some()).min_by(|a, b| miss(a).total_cmp(&miss(b))).unwrap_or(first);
        return (*best, grid(*best).unwrap_or_default());
    }
    // No shared grid. Each matte frame starts just before its picture, never after it.
    let gap = times.windows(2).map(|w| w[1] - w[0]).fold(f64::MAX, f64::min);
    let rate = COMMON.into_iter().filter(|r| value(*r) * gap >= 1.).min_by(|a, b| value(*a).total_cmp(&value(*b))).unwrap_or((120, 1));
    (rate, times.iter().map(|t| ((t - times[0]) * value(rate) + 1e-6) as usize).collect())
}

pub fn open(file: &Path, start: f64, end: Option<f64>) -> Result<Info> {
    let stamp = stamp(file);
    let probe = ff::probe(file)?;
    if probe.video.is_none() {
        return Err("This file has no video".into());
    }
    let base = probe.start;
    // Start early: the frame before the range is needed too.
    let mut found = list(file, base, (start > 5.).then_some(start - 5.), end)?;
    if start > 5. && found.keys.first().is_none_or(|k| *k > start) {
        // Decoding can only begin at a keyframe, and the last one may lie farther back.
        found = list(file, base, None, end)?;
    }
    let mut all: Vec<f64> = if found.times.iter().any(|t| t.is_none()) {
        found.keys.clear();
        let (mut child, times) = decode(file, None, "", "null")?;
        let all = times.iter().flatten().map(|t| t as f64 / 1e6 - base).take_while(|t| end.is_none_or(|e| *t < e + 2.)).collect();
        let _ = child.kill();
        let _ = child.wait();
        all
    } else {
        found.times.into_iter().flatten().collect()
    };
    let s = &found.streams[0];
    let size = |k: &str| s[k].as_u64().filter(|n| (16..=16384).contains(n)).ok_or("Cannot read the picture size");
    let (mut width, mut height) = (size("width")? as usize, size("height")? as usize);
    let turned = s["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).unwrap_or(0.);
    if (turned.abs() / 90.).round() as i64 % 2 == 1 {
        std::mem::swap(&mut width, &mut height);
    }
    all.sort_by(f64::total_cmp);
    all.dedup();
    let from = all.partition_point(|t| *t < start - 0.0005);
    let to = end.map_or(all.len(), |e| all.partition_point(|t| *t < e - 0.0005));
    if from >= to {
        return Err("There are no frames in this part of the video".into());
    }
    let lead = (from > 0).then(|| (all[from - 1] + all[from]) / 2.);
    let tail = to == all.len();
    let times = all[from..to].to_vec();
    if times.len() > 400_000 {
        return Err("This part of the video is too long for one pass. Choose a shorter part.".into());
    }
    let rate = |k: &str| -> Option<(u64, u64)> {
        let (a, b) = s[k].as_str()?.split_once('/')?;
        Some((a.parse().ok()?, b.parse().ok()?)).filter(|(a, b)| *a > 0 && *b > 0 && a / b <= 1000)
    };
    let mut measured: Vec<_> = ["avg_frame_rate", "r_frame_rate"].into_iter().filter_map(rate).collect();
    if measured.is_empty() {
        measured.push((30, 1));
    }
    let (rate, slots) = pace(&times, &measured);
    let even = slots[slots.len() - 1] + 1 == slots.len();
    Ok(Info { file: file.into(), width, height, rate, times, even, slots, base, lead, tail, keys: found.keys, care: AtomicUsize::new(0), gaps: Mutex::default(), stamp })
}

impl Info {
    fn step(&self) -> f64 {
        1. / value(self.rate)
    }
    /// The frame showing at this time.
    pub fn frame_at(&self, time: f64) -> Result<usize> {
        let t = &self.times;
        let first = if self.lead.is_none() { 0. } else { t[0] - self.step() };
        if time < first || time > t[t.len() - 1] + self.step() * 1.5 {
            return Err(format!("{time} seconds is outside the chosen part of the video"));
        }
        let i = t.partition_point(|x| *x <= time);
        let near = |i: usize| (t[i] - time).abs();
        Ok(if i == 0 { 0 } else if i == t.len() || near(i - 1) <= near(i) { i - 1 } else { i })
    }
    pub fn seconds(&self, wait: f64) -> usize {
        // An uneven clip's matte rate can be far above the pace of its frames.
        let span = self.times[self.times.len() - 1] - self.times[0];
        let pace = if span > 0. { (self.times.len() - 1) as f64 / span } else { value(self.rate) };
        (wait * pace).round() as usize
    }
    /// Times nearer to frame `i` than to its neighbors.
    fn around(&self, i: usize) -> (f64, f64) {
        let t = &self.times;
        let before = if i > 0 { Some((t[i - 1] + t[i]) / 2.) } else { self.lead };
        let after = t.get(i + 1).map(|n| (n + t[i]) / 2.);
        let half = before.map(|b| t[i] - b).or(after.map(|a| a - t[i])).unwrap_or(self.step() / 2.);
        (before.unwrap_or(f64::MIN), after.unwrap_or(t[i] + half))
    }
    /// Whether the source is the same file, as far as size and date tell, as when the job began.
    pub fn untouched(&self) -> bool {
        self.stamp.is_some() && stamp(&self.file) == self.stamp
    }
    /// What a person should know about the file itself. An error when most of it cannot be read.
    pub fn notes(&self, kind: &str) -> Result<Vec<String>> {
        let mut notes = Vec::new();
        let gaps = self.gaps.lock().unwrap();
        let n = self.times.len();
        if gaps.len() * 2 > n && n > 4 {
            return Err("Most of this part of the video is damaged and cannot be read".into());
        }
        // Many sound files list a frame or two at the very end that never show.
        let gaps: Vec<usize> = gaps.iter().copied().filter(|i| !self.tail || i + 2 < n).collect();
        if let Some(first) = gaps.first() {
            let at = round(self.times[*first]);
            notes.push(if gaps.len() == 1 {
                format!("The frame at {at} seconds is damaged and could not be read. The picture before it was used.")
            } else {
                format!("{} frames are damaged and could not be read, the first at {at} seconds. The picture before each was used.", gaps.len())
            });
        }
        let close = self.slots.windows(2).filter(|s| s[0] == s[1]).count();
        if close > 0 && kind.starts_with("video") {
            notes.push(format!("{close} frames follow the one before within a 120th of a second and have no matte frame of their own. Choose a PNG matte to get every one."));
        }
        Ok(notes)
    }
    /// The longest run of frames that must be decoded to reach one of them.
    fn stride(&self, from: usize, to: usize) -> usize {
        let at: Vec<usize> = self.keys.iter().map(|k| self.times.partition_point(|t| *t < k - 0.0005).clamp(from, to)).chain([from, to]).collect::<BTreeSet<_>>().into_iter().collect();
        if self.keys.is_empty() { usize::MAX } else { at.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0) }
    }
}

/// Frames `from..to` as raw bytes at a chosen size.
pub struct Reader<'a> {
    info: &'a Info,
    child: Child,
    pipe: ChildStdout,
    clock: Receiver<Option<i64>>,
    bytes: usize,
    next: usize,
    to: usize,
    /// A frame that belongs further on.
    held: Option<(f64, Vec<u8>)>,
    last: Vec<u8>,
}

impl Reader<'_> {
    pub fn new(info: &Info, from: usize, to: usize, w: usize, h: usize, color: bool) -> Result<Reader<'_>> {
        let (low, high) = info.around(from);
        let mut filter = String::new();
        if low > f64::MIN {
            filter += &format!("trim=start_pts={},", ((low + info.base) * 1e6).round() as i64);
        }
        if (w, h) != (info.width, info.height) {
            filter += &format!("scale={w}:{h}:flags=area,");
        }
        filter += if color { "format=rgb24," } else { "format=gray," };
        // Transport streams can only be entered at the first keyframe after the asked time. So check what
        // arrives, and when it is late start over: just before the keyframe, then well before it, then from the top.
        let key = info.keys.iter().rev().find(|k| **k <= info.times[from] + 0.0005).copied();
        let starts = [(low > f64::MIN && !info.keys.is_empty()).then_some(low), key.map(|k| k - info.step()), key.map(|k| k - 3.), None];
        let mut care = info.care.load(Ordering::Relaxed);
        loop {
            let seek = starts[care].filter(|t| *t > 0.);
            let (mut child, clock) = decode(&info.file, seek, &filter, "rawvideo")?;
            let pipe = child.stdout.take().unwrap();
            let mut r = Reader { info, child, pipe, clock, bytes: w * h * if color { 3 } else { 1 }, next: from, to, held: None, last: vec![] };
            r.held = r.pull();
            let good = r.held.as_ref().is_some_and(|f| f.0 <= high);
            if good && low > f64::MIN {
                info.care.fetch_max(care, Ordering::Relaxed);
            }
            if good || seek.is_none() || info.gaps.lock().unwrap().contains(&from) {
                return Ok(r);
            }
            care += 1;
        }
    }
    fn pull(&mut self) -> Option<(f64, Vec<u8>)> {
        let mut frame = vec![0; self.bytes];
        self.pipe.read_exact(&mut frame).ok()?;
        // A frame without a time is taken to be the next one.
        let time = self.clock.recv().ok()?.map_or(self.info.times[self.next], |t| t as f64 / 1e6 - self.info.base);
        Some((time, frame))
    }
    /// The next frame, or none after the last one.
    pub fn read(&mut self) -> Result<Option<Vec<u8>>> {
        if self.next == self.to {
            return Ok(None);
        }
        let (low, high) = self.info.around(self.next);
        let mut got = self.held.take().or_else(|| self.pull());
        while got.as_ref().is_some_and(|f| f.0 < low) {
            got = self.pull();
        }
        match got {
            Some((t, frame)) if t <= high => self.last = frame,
            late => {
                self.info.gaps.lock().unwrap().insert(self.next);
                self.held = late;
                if self.last.is_empty() {
                    self.last = self.held.as_ref().ok_or("This part of the video cannot be read")?.1.clone();
                }
            }
        }
        self.next += 1;
        Ok(Some(self.last.clone()))
    }
}
impl Drop for Reader<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A small copy of some frames in which every frame can be reached at once. Deleted when done with.
struct Working(PathBuf);
impl Drop for Working {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Working {
    fn new(info: &Info, folder: &Path, from: usize, to: usize, (w, h): (usize, usize), color: bool) -> Result<Working> {
        const FULL: &str = "Cannot save working files. Check that the disk has space.";
        let path = folder.join(format!("working-{}-{from}.mov", std::process::id()));
        std::fs::File::create_new(&path).map_err(|_| FULL)?;
        let copy = Working(path);
        let mut c = ff::command("ffmpeg");
        c.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", if color { "rgb24" } else { "gray" }, "-s", &format!("{w}x{h}"), "-r", "30", "-i", "-"]);
        c.args(["-threads", "4", "-c:v", "ffv1", "-level", "3", "-g", "1"]).arg(&copy.0);
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let mut pipe = child.stdin.take().unwrap();
        let mut fill = || -> Result<()> {
            let mut reader = Reader::new(info, from, to, w, h, color)?;
            while let Some(f) = reader.read()? {
                pipe.write_all(&f).map_err(|_| FULL)?;
            }
            Ok(())
        };
        let done = fill();
        drop(pipe);
        let ended = child.wait();
        done?;
        if ended.is_ok_and(|s| s.success()) { Ok(copy) } else { Err(FULL.into()) }
    }
}

/// Run `see` on frames from `from - 1` down to `to`, reading a short run at a time.
/// Stops when `see` returns false. `folder` takes a working copy when the file is slow to read backward.
pub fn backward(info: &Info, folder: &Path, from: usize, to: usize, size: (usize, usize), color: bool, mut see: impl FnMut(usize, Vec<u8>) -> bool) -> Result<()> {
    let run = (64_000_000 / (size.0 * size.1 * if color { 3 } else { 1 })).clamp(8, 96);
    // The first run is read straight away: often nothing more is needed.
    let first = from.saturating_sub(run).max(to);
    if !runs(info, first, from, 0, run, size, color, &mut see)? {
        return Ok(());
    }
    let far = info.stride(to, first) > run * 2 || info.care.load(Ordering::Relaxed) > 2;
    let mut end = first;
    while end > to {
        // Small enough to keep the working copy to a gigabyte or two.
        let start = if far { end.saturating_sub(6000).max(to) } else { to };
        let going = if far {
            let copy = Working::new(info, folder, start, end, size, color)?;
            runs(&open(&copy.0, 0., None)?, 0, end - start, start, run, size, color, &mut see)?
        } else {
            runs(info, start, end, 0, run, size, color, &mut see)?
        };
        if !going {
            break;
        }
        end = start;
    }
    Ok(())
}

/// `shift` is added to each frame's number. Returns whether to go on.
#[allow(clippy::too_many_arguments)]
fn runs(info: &Info, to: usize, from: usize, shift: usize, run: usize, (w, h): (usize, usize), color: bool, see: &mut impl FnMut(usize, Vec<u8>) -> bool) -> Result<bool> {
    let mut end = from;
    while end > to {
        let start = end.saturating_sub(run).max(to);
        let mut reader = Reader::new(info, start, end, w, h, color)?;
        let mut frames = Vec::with_capacity(end - start);
        while let Some(f) = reader.read()? {
            frames.push(f);
        }
        for (k, f) in frames.into_iter().enumerate().rev() {
            if !see(shift + start + k, f) {
                return Ok(false);
            }
        }
        end = start;
    }
    Ok(true)
}

pub const MATTES: [&str; 4] = ["video16", "video8", "png16", "png8"];

/// Refuse a folder that already holds something this job would write, before any work is done.
pub fn claim(output: &Path, kind: &str) -> Result<()> {
    for name in ["keyframes.json", if kind.starts_with("video") { "matte.mov" } else { "matte" }] {
        if output.join(name).symlink_metadata().is_ok() {
            return Err(format!("This job folder already holds {name}. Use a new folder."));
        }
    }
    Ok(())
}

/// Save a new file, never replacing one.
pub fn save(file: &Path, text: &str) -> Result<()> {
    std::fs::File::create_new(file).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("Cannot save the keyframes: {e}"))
}

/// Saves one gray frame per source frame, losslessly.
pub struct Writer {
    child: Child,
    pipe: Option<ChildStdin>,
    deep: bool,
    pub path: PathBuf,
    kind: String,
    /// How many times each source frame is written, so an uneven source still lines up in time.
    repeat: Vec<usize>,
    count: usize,
    frames: usize,
}

impl Writer {
    pub fn new(info: &Info, output: &Path, kind: &str) -> Result<Writer> {
        claim(output, kind)?;
        let (deep, video) = (kind.ends_with("16"), kind.starts_with("video"));
        let mut c = ff::command("ffmpeg");
        let size = format!("{}x{}", info.width, info.height);
        let rate = format!("{}/{}", info.rate.0, info.rate.1);
        c.args(["-v", "error", "-n", "-f", "rawvideo", "-pix_fmt", if deep { "gray16le" } else { "gray" }, "-color_range", "pc", "-s", &size, "-r", &rate, "-i", "-"]);
        c.args(["-threads", "4"]);
        let path = if video {
            // MOV keeps exact frame times. MKV rounds them to whole milliseconds, and an editor then
            // pairs some frames with the matte of the frame before.
            let path = output.join("matte.mov");
            c.args(["-c:v", "ffv1", "-level", "3", "-slices", "4", "-g", "1", "-color_range", "pc"]).arg(&path);
            path
        } else {
            let folder = output.join("matte");
            // Fails when the folder exists, so nothing in it can be replaced.
            std::fs::create_dir(&folder).map_err(|e| format!("Cannot create the matte folder: {e}"))?;
            c.args(["-c:v", "png", "-pred", "up", "-compression_level", "3", "-pix_fmt", if deep { "gray16be" } else { "gray" }]);
            // From inside the folder: a percent sign in its path would be read as part of the numbering.
            c.arg("matte-%06d.png").current_dir(&folder);
            folder
        };
        c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(ff::missing)?;
        let repeat = if video { info.slots.windows(2).map(|s| s[1] - s[0]).collect() } else { vec![] };
        Ok(Writer { pipe: child.stdin.take(), child, deep, path, kind: kind.into(), repeat, count: 0, frames: 0 })
    }
    pub fn add(&mut self, alpha: &[f32]) -> Result<()> {
        let bytes: Vec<u8> = if self.deep {
            alpha.iter().flat_map(|a| ((a.clamp(0., 1.) * 65535. + 0.5) as u16).to_le_bytes()).collect()
        } else {
            alpha.iter().map(|a| (a.clamp(0., 1.) * 255. + 0.5) as u8).collect()
        };
        for _ in 0..*self.repeat.get(self.count).unwrap_or(&1) {
            if self.pipe.as_mut().unwrap().write_all(&bytes).is_err() {
                return Err("Cannot save the matte. Check that the disk has space.".into());
            }
            self.frames += 1;
        }
        self.count += 1;
        Ok(())
    }
    pub fn finish(mut self, info: &Info) -> Result<Value> {
        self.pipe.take();
        let out = self.child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("Cannot save the matte: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(json!({"path": self.path, "kind": self.kind, "bits": if self.deep { 16 } else { 8 }, "width": info.width, "height": info.height,
            "frames": self.frames, "frame_rate": format!("{}/{}", info.rate.0, info.rate.1), "even_frame_times": info.even}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The newest matte frame at or before each picture must be that picture's own.
    fn late(times: &[f64], (rate, slots): &((u64, u64), Vec<usize>)) -> usize {
        times.iter().enumerate().filter(|(i, t)| {
            let now = ((**t - times[0]) * value(*rate) + 0.01) as usize;
            slots.partition_point(|s| *s <= now) != i + 1
        }).count()
    }

    #[test]
    fn every_pace_gives_each_picture_its_own_matte() {
        let mut seed = 7u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as f64 / 65536.
        };
        // Up to 10 ms late, as on phones.
        let shaky: Vec<f64> = (0..300).map(|i| i as f64 / 30. + random() * 0.01).collect();
        let p = pace(&shaky, &[(30, 1)]);
        assert_eq!((late(&shaky, &p), p.0), (0, (50, 1)));
        // 15 a second with holes sits on a slow grid.
        let holes: Vec<f64> = (0..100).filter(|i| ![20, 22, 71].contains(i)).map(|i| i as f64 / 15.).collect();
        let p = pace(&holes, &[(291, 20)]);
        assert_eq!((late(&holes, &p), p.0), (0, (15, 1)));
        // Whole milliseconds are rounding, not unevenness, even over an hour.
        for r in [(24000, 1001), (30000, 1001), (60, 1), (240, 1)] {
            let t: Vec<f64> = (0..100_000).map(|i| (i as f64 / value(r) * 1000.).round() / 1000.).collect();
            let p = pace(&t, &[r]);
            assert_eq!((p.0, p.1[99_999]), (r, 99_999));
        }
    }
}
