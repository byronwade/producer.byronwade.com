//! Reading pictures in the file's own numbers, so that a part nobody touches stays exactly as it was,
//! and writing new files beside them.
use crate::{own::Own, Result};
use media_core::ff;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{channel, Receiver},
    thread::JoinHandle,
    time::SystemTime,
};

/// How a picture is laid out in memory: up to three planes of 16-bit numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub w: usize,
    pub h: usize,
    /// How much smaller the color planes are, across and down.
    pub sub: (usize, usize),
    pub planes: usize,
    pub bits: u32,
    /// FFmpeg's name for it.
    pub name: String,
}

impl Layout {
    pub fn size(&self, plane: usize) -> (usize, usize) {
        if plane == 0 { (self.w, self.h) } else { (self.w.div_ceil(self.sub.0), self.h.div_ceil(self.sub.1)) }
    }
    pub fn start(&self, plane: usize) -> usize {
        (0..plane).map(|p| self.size(p).0 * self.size(p).1).sum()
    }
    pub fn len(&self) -> usize {
        self.start(self.planes)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn top(&self) -> f32 {
        ((1u32 << self.bits) - 1) as f32
    }
    /// One step of an 8-bit picture in this one's numbers.
    pub fn step(&self) -> f32 {
        (1u32 << (self.bits - 8)) as f32
    }
    pub fn rgb(&self) -> bool {
        self.name.starts_with("gbr")
    }
    fn bytes(&self) -> usize {
        self.len() * if self.bits > 8 { 2 } else { 1 }
    }
    pub fn wide(&self) -> Layout {
        Layout { w: self.w * 2, ..self.clone() }
    }
}

pub struct Info {
    pub file: PathBuf,
    pub layout: Layout,
    /// Rate of the new clip as a fraction.
    pub rate: (u64, u64),
    /// When each chosen picture shows, in seconds from the start of the file.
    pub times: Vec<f64>,
    pub even: bool,
    /// Which picture of an even clip each one starts on.
    pub slots: Vec<usize>,
    base: f64,
    /// When the first picture of the whole file shows.
    first: f64,
    color: Vec<(&'static str, String)>,
    aspect: Option<String>,
    pub audio: bool,
    /// The source's own timecode at the first chosen picture.
    pub timecode: Option<String>,
    /// The language of each sound track, where the source tells it.
    languages: Vec<Option<String>>,
    pub notes: Vec<String>,
    stamp: Option<(u64, SystemTime)>,
}

fn stamp(file: &Path) -> Option<(u64, SystemTime)> {
    let m = file.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

fn value(r: (u64, u64)) -> f64 {
    r.0 as f64 / r.1 as f64
}

const COMMON: [(u64, u64); 16] = [(10, 1), (12, 1), (25, 2), (15000, 1001), (15, 1), (20, 1), (24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1),
    (50, 1), (60000, 1001), (60, 1), (120000, 1001), (120, 1)];

/// The rate of an even clip, and which of its pictures each source picture starts on. This is the same rule
/// as in the mask tool, so that a mask made there lines up here, also for uneven sources.
fn pace(times: &[f64], measured: &[(u64, u64)]) -> ((u64, u64), Vec<usize>) {
    let grid = |r: (u64, u64)| -> Option<Vec<usize>> {
        let step = 1. / value(r);
        let slots: Vec<usize> = times.iter().map(|t| ((t - times[0]) / step).round() as usize).collect();
        let fits = times.iter().zip(&slots).all(|(t, s)| (t - times[0] - *s as f64 * step).abs() < (step * 0.25).min(0.0017));
        (fits && slots.windows(2).all(|s| s[0] < s[1])).then_some(slots)
    };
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
        let miss = |r: &(u64, u64)| times.iter().map(|t| { let s = (t - times[0]) * value(*r); (s - s.round()).abs() }).fold(0., f64::max);
        let best = slow.iter().filter(|r| (value(**r) / value(*first) - 1.).abs() < 0.002 && grid(**r).is_some()).min_by(|a, b| miss(a).total_cmp(&miss(b))).unwrap_or(first);
        return (*best, grid(*best).unwrap_or_default());
    }
    let gap = times.windows(2).map(|w| w[1] - w[0]).fold(f64::MAX, f64::min);
    let rate = COMMON.into_iter().filter(|r| value(*r) * gap >= 1.).min_by(|a, b| value(*a).total_cmp(&value(*b))).unwrap_or((120, 1));
    (rate, times.iter().map(|t| ((t - times[0]) * value(rate) + 1e-6) as usize).collect())
}

/// The layout the pictures are worked on in, and what is lost by it.
fn layout(format: &str, w: usize, h: usize) -> (Layout, Option<&'static str>) {
    let make = |name: &str| {
        let sub = if name.contains("420") { (2, 2) } else if name.contains("422") { (2, 1) } else { (1, 1) };
        let bits = if name.ends_with("10le") { 10 } else if name.ends_with("12le") { 12 } else { 8 };
        Layout { w, h, sub, planes: if name.starts_with("gray") { 1 } else { 3 }, bits, name: name.into() }
    };
    let known = ["yuv420p", "yuv422p", "yuv444p", "yuvj420p", "yuvj422p", "yuvj444p", "yuv420p10le", "yuv422p10le", "yuv444p10le", "yuv420p12le", "yuv422p12le", "yuv444p12le",
        "gbrp", "gbrp10le", "gbrp12le", "gray", "gray10le", "gray12le"];
    if known.contains(&format) {
        return (make(format), None);
    }
    let clear = "Transparency in the source is not kept.";
    match format {
        "nv12" | "nv21" => (make("yuv420p"), None),
        "p010le" => (make("yuv420p10le"), None),
        "nv16" | "yuyv422" | "uyvy422" => (make("yuv422p"), None),
        "p210le" => (make("yuv422p10le"), None),
        "rgb24" | "bgr24" | "rgb0" | "bgr0" | "0rgb" | "0bgr" => (make("gbrp"), None),
        "rgba" | "bgra" | "argb" | "abgr" | "gbrap" | "pal8" => (make("gbrp"), Some(clear)),
        "gbrap10le" => (make("gbrp10le"), Some(clear)),
        "gbrap12le" | "rgba64le" | "rgba64be" => (make("gbrp12le"), Some(clear)),
        "rgb48le" | "rgb48be" => (make("gbrp12le"), Some("The source holds 16 bits a color. The new clip holds 12.")),
        "yuva420p" => (make("yuv420p"), Some(clear)),
        "yuva422p" => (make("yuv422p"), Some(clear)),
        "yuva444p" => (make("yuv444p"), Some(clear)),
        "yuva444p10le" => (make("yuv444p10le"), Some(clear)),
        "yuva444p12le" => (make("yuv444p12le"), Some(clear)),
        _ => (make("yuv444p12le"), Some("The source keeps its pictures in an unusual form, so the parts outside the mask can change by a rounding step.")),
    }
}

/// The video's pictures from `start` up to `end`, and how to read them.
pub fn open(file: &Path, start: f64, end: Option<f64>) -> Result<Info> {
    let stamp = stamp(file);
    let probe = ff::probe(file)?;
    if probe.video.is_none() {
        return Err("This file has no video".into());
    }
    let base = probe.start;
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries",
        "stream=width,height,pix_fmt,avg_frame_rate,r_frame_rate,field_order,color_range,color_space,color_primaries,color_transfer,sample_aspect_ratio:stream_side_data=rotation:stream_tags:format_tags:packet=pts_time,flags",
        "-of", "json=c=1"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Cannot read this video")?;
    let s = &v["streams"][0];
    let text = |k: &str| s[k].as_str().unwrap_or("").to_owned();
    if ["tt", "bb", "tb", "bt"].contains(&text("field_order").as_str()) {
        return Err("This video is interlaced. Deinterlace it first, then remove the object.".into());
    }
    let has = |p: &Value, flag: char| p["flags"].as_str().unwrap_or("").contains(flag);
    let packets: Vec<&Value> = v["packets"].as_array().into_iter().flatten().filter(|p| !has(p, 'D')).collect();
    let first = packets.iter().position(|p| has(p, 'K')).unwrap_or(0);
    let mut all: Vec<f64> = Vec::with_capacity(packets.len());
    for p in &packets[first..] {
        let t = p["pts_time"].as_str().and_then(|t| t.parse::<f64>().ok());
        all.push(t.ok_or("This file does not say when each picture shows. Copy it into an MP4 or MKV file first.")? - base);
    }
    all.sort_by(f64::total_cmp);
    all.dedup();
    let shown_first = packets.iter().filter_map(|p| p["pts_time"].as_str()?.parse::<f64>().ok()).fold(f64::MAX, f64::min) - base;
    let from = all.partition_point(|t| *t < start - 0.0006);
    let to = end.map_or(all.len(), |e| all.partition_point(|t| *t < e - 0.0005));
    if from >= to {
        return Err("There are no pictures in this part of the video".into());
    }
    let size = |k: &str| s[k].as_u64().filter(|n| (32..=8192).contains(n)).map(|n| n as usize).ok_or("This picture size cannot be used. It must be 32 to 8192 pixels each way.");
    let (mut w, mut h) = (size("width")?, size("height")?);
    let turned = s["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).unwrap_or(0.);
    let mut aspect = Some(text("sample_aspect_ratio")).filter(|a| a.contains(':') && a != "0:1" && a != "1:1");
    if (turned.abs() / 90.).round() as i64 % 2 == 1 {
        std::mem::swap(&mut w, &mut h);
        aspect = aspect.and_then(|a| a.split_once(':').map(|(a, b)| format!("{b}:{a}")));
    }
    let (layout, lost) = layout(&text("pix_fmt"), w, h);
    let rate = |k: &str| -> Option<(u64, u64)> {
        let (a, b) = s[k].as_str()?.split_once('/')?;
        Some((a.parse().ok()?, b.parse().ok()?)).filter(|(a, b)| *a > 0 && *b > 0 && a / b <= 1000)
    };
    let mut measured: Vec<_> = ["avg_frame_rate", "r_frame_rate"].into_iter().filter_map(rate).collect();
    if measured.is_empty() {
        measured.push((30, 1));
    }
    let times = all[from..to].to_vec();
    let (rate, slots) = pace(&times, &measured);
    let even = slots[slots.len() - 1] + 1 == slots.len();
    let mut color = Vec::new();
    for (key, option) in [("color_range", "-color_range"), ("color_space", "-colorspace"), ("color_primaries", "-color_primaries"), ("color_transfer", "-color_trc")] {
        let value = text(key);
        if !matches!(value.as_str(), "" | "unknown" | "reserved" | "gbr") {
            color.push((option, value));
        }
    }
    let mut notes: Vec<String> = lost.map(String::from).into_iter().collect();
    let code = [&s["tags"], &v["format"]["tags"]].into_iter().filter_map(|t| t.as_object()).flatten().find(|t| t.0.eq_ignore_ascii_case("timecode")).and_then(|t| t.1.as_str());
    let steady = even && (value(rate) / value(measured[0]) - 1.).abs() < 0.002;
    let timecode = code.filter(|_| steady).and_then(|c| later(c, rate, ((times[0] - shown_first) * value(rate)).round() as u64));
    if code.is_some() && timecode.is_none() {
        notes.push("The source has a timecode, but it could not be carried over for sure at this frame rate, so the new clip has none.".into());
    }
    if !even {
        notes.push("The pictures in this video do not come at an even pace. The new clip has an even rate and repeats some pictures, so that each one still shows at its own time.".into());
    }
    Ok(Info { file: file.into(), layout, rate, times, even, slots, base, first: all[0], color, aspect, audio: !probe.audio.is_empty(), timecode, languages: vec![], notes, stamp })
}

/// A timecode some pictures later. None when it cannot be told for sure: over 30 pictures a second, some
/// cameras count pairs of pictures and others count each one.
fn later(code: &str, rate: (u64, u64), pictures: u64) -> Option<String> {
    let fps = value(rate).round() as u64;
    let drop = code.contains([';', '.']);
    let n: Vec<u64> = code.split([':', ';', '.']).map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let [h, m, s, f] = n[..] else { return None };
    if !(1..=30).contains(&fps) || f >= fps || s > 59 || m > 59 || h > 23 || drop && rate != (30000, 1001) {
        return None;
    }
    // Drop-frame leaves out two numbers a minute, but not in every tenth one.
    let minutes = h * 60 + m;
    let mut all = (minutes * 60 + s) * fps + f + pictures - if drop { 2 * (minutes - minutes / 10) } else { 0 };
    if drop {
        all %= 24 * 6 * 17982;
        let (tens, rest) = (all / 17982, all % 17982);
        all += 18 * tens + if rest > 1 { 2 * ((rest - 2) / 1798) } else { 0 };
    }
    let sec = all / fps;
    Some(format!("{:02}:{:02}:{:02}{}{:02}", sec / 3600 % 24, sec / 60 % 60, sec % 60, if drop { ';' } else { ':' }, all % fps))
}

impl Info {
    pub fn fps(&self) -> f64 {
        let span = self.times[self.times.len() - 1] - self.times[0];
        if span > 0. { (self.times.len() - 1) as f64 / span } else { value(self.rate) }
    }
    pub fn untouched(&self) -> bool {
        self.stamp.is_some() && stamp(&self.file) == self.stamp
    }
    /// How often each picture is written, so an uneven source still lines up in time.
    pub fn repeat(&self, i: usize) -> usize {
        self.slots.get(i + 1).map_or(1, |n| n - self.slots[i])
    }
    pub fn written(&self) -> usize {
        self.slots[self.slots.len() - 1] + 1
    }
    /// The picture showing at this time.
    pub fn at(&self, time: f64) -> Result<usize> {
        let t = &self.times;
        let step = 1. / self.fps();
        if time < t[0] - step || time > t[t.len() - 1] + step * 1.5 {
            return Err(format!("{time} seconds is outside the chosen part of the video"));
        }
        let i = t.partition_point(|x| *x <= time);
        let near = |i: usize| (t[i] - time).abs();
        Ok(if i == 0 { 0 } else if i == t.len() || near(i - 1) <= near(i) { i - 1 } else { i })
    }
    /// Every picture needs a moment of its own in the new clip.
    pub fn spaced(&self) -> Result<()> {
        match self.slots.windows(2).position(|s| s[0] >= s[1]) {
            Some(i) => Err(format!("The pictures in this video come at uneven times, and some are less than 1/120 of a second apart, the first at {:.3} seconds. Convert it to an even frame rate first, or choose a part without them.", self.times[i])),
            None => Ok(()),
        }
    }
    /// Look up what belongs to the sound, and say what of the source's own texts is left behind.
    pub fn texts(&mut self) -> Result<()> {
        let mut c = ff::command("ffprobe");
        c.args(["-v", "error", "-show_entries", "stream=codec_type:stream_tags:chapter=id", "-of", "json=c=1"]);
        ff::input(&mut c, &self.file);
        let v: Value = serde_json::from_slice(&c.output().map_err(ff::missing)?.stdout).unwrap_or_default();
        let tracks: Vec<&Value> = v["streams"].as_array().into_iter().flatten().filter(|s| s["codec_type"] == "audio").collect();
        self.languages = tracks.iter().map(|s| s["tags"]["language"].as_str().filter(|l| *l != "und").map(String::from)).collect();
        let named = |s: &&Value| ["title", "name"].iter().any(|k| s["tags"][k].is_string()) || s["tags"]["handler_name"].as_str().is_some_and(|h| !["SoundHandler", "Core Media Audio"].contains(&h.trim_matches(|c: char| c.is_control())));
        let left: Vec<&str> = [(v["chapters"].as_array().is_some_and(|c| !c.is_empty()), "chapters"), (tracks.iter().any(named), "names of sound tracks")].into_iter().filter(|x| x.0).map(|x| x.1).collect();
        if !left.is_empty() {
            self.notes.push(format!("The source has {}. They are not copied into the new clip, because they can hold private text.", left.join(" and ")));
        }
        // The new clip begins with the first picture.
        if self.audio && self.times[0] > 0.02 && self.times[0] == self.first {
            self.notes.push(format!("The first picture of the source comes {:.3} seconds after its start. The new clip begins there, and picture and sound stay together.", self.times[0]));
        }
        Ok(())
    }
    /// MOV cannot say that a video uses the full range of brightness, or hold only some of the color labels.
    pub fn master(&self) -> &'static str {
        let labels = self.color.iter().filter(|c| c.0 != "-color_range").count();
        if !self.layout.rgb() && self.full_range() || labels % 3 != 0 { "mkv" } else { "mov" }
    }
    /// Color labels of this video that another one does not have.
    pub fn labels_not_in(&self, new: &Info) -> Vec<String> {
        let same = |a: &str, b: &str| a == b || a == "tv" && b.is_empty();
        self.color.iter().filter(|(k, v)| {
            let theirs = new.color.iter().find(|n| n.0 == *k).map_or("", |n| &n.1);
            !(same(v, theirs) || self.layout.rgb() && ["-color_range", "-colorspace"].contains(k))
        }).map(|(k, v)| format!("{} {v}", k.trim_start_matches("-color").trim_start_matches('_'))).collect()
    }
    pub fn full_range(&self) -> bool {
        self.layout.name.starts_with("yuvj") || self.color.iter().any(|c| c.0 == "-color_range" && (c.1 == "pc" || c.1 == "jpeg"))
    }
    /// The last moment that belongs to this part.
    fn length(&self) -> f64 {
        self.written() as f64 / value(self.rate)
    }
}

/// Keeps the last lines FFmpeg says, and passes on each picture's time.
fn listen(child: &mut Child) -> (Receiver<Option<i64>>, JoinHandle<String>) {
    let err = BufReader::new(child.stderr.take().unwrap());
    let (send, times) = channel();
    let log = std::thread::spawn(move || {
        let mut kept = VecDeque::new();
        for line in err.split(b'\n').map_while(|l| l.ok()) {
            let line = String::from_utf8_lossy(&line).trim().to_owned();
            if line.starts_with("[Parsed_showinfo") {
                if let Some((_, rest)) = line.split_once(" pts:") {
                    let _ = send.send(rest.split_whitespace().next().and_then(|t| t.parse().ok()));
                }
            } else {
                kept.push_back(line);
                if kept.len() > 6 {
                    kept.pop_front();
                }
            }
        }
        kept.make_contiguous().join(" ")
    });
    (times, log)
}

/// Pictures `from..to` in order. Each one's own time is checked, so none can stand in for another.
pub struct Reader<'a> {
    info: &'a Info,
    child: Child,
    pipe: ChildStdout,
    clock: Receiver<Option<i64>>,
    next: usize,
    to: usize,
    held: Option<(f64, Vec<u16>)>,
}

impl Reader<'_> {
    pub fn new(info: &Info, from: usize, to: usize) -> Result<Reader<'_>> {
        let early = if from > 0 { (info.times[from - 1] + info.times[from]) / 2. } else { info.times[0] - 0.4 / info.fps() };
        for seek in [early > 0.001, false] {
            let mut c = ff::command("ffmpeg");
            c.args(["-hide_banner", "-nostats", "-loglevel", "repeat+info", "-nostdin", "-threads", "2", "-copyts"]);
            if seek {
                c.args(["-ss", &format!("{:.6}", early + info.base), "-seek_timestamp", "1"]);
            }
            ff::input(&mut c, &info.file);
            let pick = if seek || early > 0.001 { format!("trim=start_pts={},", ((early + info.base) * 1e6).round() as i64) } else { String::new() };
            c.args(["-map", "0:V:0", "-fps_mode", "passthrough", "-vf", &format!("settb=1/1000000,{pick}format={},showinfo=checksum=0", info.layout.name),
                "-frames:v", &(to - from).to_string(), "-f", "rawvideo", "-"]);
            let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
            let pipe = child.stdout.take().unwrap();
            let (clock, _) = listen(&mut child);
            let mut r = Reader { info, child, pipe, clock, next: from, to, held: None };
            r.held = r.pull();
            if r.held.as_ref().is_some_and(|f| r.fits(f.0)) {
                return Ok(r);
            }
        }
        Err(format!("The picture at {:.3} seconds could not be read. The file may be damaged there, or need copying into an MP4 or MKV file first.", info.times[from]))
    }
    fn fits(&self, time: f64) -> bool {
        let t = &self.info.times;
        let i = self.next;
        let gap = |a: usize, b: usize| t.get(b).map_or(1. / self.info.fps(), |b| b - t[a]);
        (time - t[i]).abs() < (gap(i, i + 1).min(if i > 0 { gap(i - 1, i) } else { 1. }) * 0.5).max(1e-5)
    }
    fn pull(&mut self) -> Option<(f64, Vec<u16>)> {
        let l = &self.info.layout;
        let mut raw = vec![0; l.bytes()];
        self.pipe.read_exact(&mut raw).ok()?;
        let time = self.clock.recv().ok()?.map_or(self.info.times[self.next], |t| t as f64 / 1e6 - self.info.base);
        let frame = if l.bits > 8 { raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect() } else { raw.iter().map(|b| *b as u16).collect() };
        Some((time, frame))
    }
    /// The next picture, or none after the last one.
    pub fn picture(&mut self) -> Result<Option<Vec<u16>>> {
        if self.next == self.to {
            return Ok(None);
        }
        let got = self.held.take().or_else(|| self.pull());
        match got {
            Some((t, f)) if self.fits(t) => {
                self.next += 1;
                Ok(Some(f))
            }
            _ => Err(format!("The picture at {:.3} seconds could not be read. The file may be damaged there. Choose a part without it, or repair the file first.", self.info.times[self.next])),
        }
    }
}
impl Drop for Reader<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Gray pictures in order, 0 to 65535, from a video or a numbered list of PNG files.
pub struct Grays {
    child: Child,
    pipe: ChildStdout,
    raw: Vec<u8>,
}
impl Grays {
    pub fn new(path: &Path, w: usize, h: usize) -> Result<Grays> {
        let mut c = ff::command("ffmpeg");
        c.args(["-v", "error", "-nostdin", "-threads", "2"]);
        if path.is_dir() {
            c.args(["-f", "image2", "-start_number", "1", "-i", "matte-%06d.png"]).current_dir(path);
        } else {
            ff::input(&mut c, path);
        }
        c.args(["-map", "0:V:0", "-fps_mode", "passthrough", "-pix_fmt", "gray16le", "-f", "rawvideo", "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let pipe = child.stdout.take().unwrap();
        Ok(Grays { child, pipe, raw: vec![0; w * h * 2] })
    }
    pub fn picture(&mut self) -> Option<Vec<u16>> {
        self.pipe.read_exact(&mut self.raw).ok()?;
        Some(self.raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect())
    }
}
impl Drop for Grays {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Size and picture count of a gray video or folder of PNG files.
pub fn measure(path: &Path) -> Result<(usize, usize, usize)> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-count_packets", "-show_entries", "stream=width,height,nb_read_packets", "-of", "json=c=1"]);
    if path.is_dir() {
        c.args(["-f", "image2", "-start_number", "1", "-i", "matte-%06d.png"]).current_dir(path);
    } else {
        ff::input(&mut c, path);
    }
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let s = &v["streams"][0];
    let n = |k: &str| s[k].as_u64().or_else(|| s[k].as_str()?.parse().ok()).map(|n| n as usize);
    match (n("width"), n("height"), n("nb_read_packets")) {
        (Some(w), Some(h), Some(c)) if c > 0 => Ok((w, h, c)),
        _ => Err("The mask cannot be read".into()),
    }
}

/// An encoder that takes raw pictures. It writes through the file we hold, so nobody else can.
pub struct Writer {
    child: Child,
    pipe: Option<ChildStdin>,
    log: Option<JoinHandle<String>>,
    deep: bool,
    pub pictures: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Every number kept.
    Master,
    /// Small and playable anywhere.
    Share,
    /// Share quality at half the size, for two pictures side by side.
    Pair,
    /// One gray plane, every number kept.
    Matte,
}

impl Writer {
    pub fn new(info: &Info, layout: &Layout, kind: Kind, to: &Own) -> Result<Writer> {
        let mut c: Command = ff::command("ffmpeg");
        let (size, rate) = (format!("{}x{}", layout.w, layout.h), format!("{}/{}", info.rate.0, info.rate.1));
        c.args(["-v", "error", "-nostdin", "-f", "rawvideo", "-pix_fmt", &layout.name, "-s", &size, "-r", &rate]);
        let matte = kind == Kind::Matte;
        if matte {
            c.args(["-color_range", "pc"]);
        } else {
            info.color.iter().for_each(|(k, v)| { c.args([k, v.as_str()]); });
        }
        c.args(["-i", "-"]);
        let sound = info.audio && matches!(kind, Kind::Master | Kind::Share);
        if sound {
            // Jumping goes to a picture that starts a group, which can lie past the sound that is needed. So it
            // jumps a little too early, and the filter cuts at the first picture.
            let jump = (info.times[0] - 5.).max(0.);
            if jump > 0. {
                c.args(["-ss", &format!("{jump:.6}")]);
            }
            ff::input(&mut c, &info.file);
            let from = info.times[0] - jump;
            c.args(["-map", "0:v", "-map", "1:a", "-af", &format!("atrim=start={from:.6}:end={:.6},asetpts=PTS-{from:.6}/TB", from + info.length())]);
        }
        // Nothing is copied by itself: names and places in the source can be private.
        c.args(["-map_metadata", "-1", "-map_metadata:s", "-1", "-map_chapters", "-1"]);
        if sound {
            for (i, l) in info.languages.iter().enumerate() {
                l.iter().for_each(|l| { c.args([format!("-metadata:s:a:{i}"), format!("language={l}")]); });
            }
        }
        if let Some(t) = info.timecode.as_ref().filter(|_| matches!(kind, Kind::Master | Kind::Share)) {
            c.args(["-metadata:s:v:0", &format!("timecode={t}")]);
        }
        c.args(["-threads", "4"]);
        match kind {
            Kind::Master | Kind::Matte => {
                c.args(["-c:v", "ffv1", "-level", "3", "-slices", "4", "-g", "1"]);
                // FFV1 keeps 8-bit red, green and blue only in this order.
                if layout.name == "gbrp" {
                    c.args(["-pix_fmt", "bgr0"]);
                }
                if sound {
                    c.args(["-c:a", "pcm_s24le"]);
                }
            }
            _ => {
                let small = if kind == Kind::Pair { "scale=trunc(iw/4)*2:trunc(ih/4)*2," } else { "crop=trunc(iw/2)*2:trunc(ih/2)*2," };
                let form = if layout.bits > 8 && kind == Kind::Share { "yuv420p10le" } else { "yuv420p" };
                let matrix = if layout.rgb() { "scale=out_color_matrix=bt709:out_range=tv," } else { "" };
                c.args(["-vf", &format!("{small}{matrix}format={form}"), "-c:v", "libx264", "-preset", "fast", "-crf", if kind == Kind::Pair { "18" } else { "14" }]);
                if sound {
                    c.args(["-c:a", "aac", "-b:a", "256k"]);
                }
            }
        }
        if matte {
            c.args(["-color_range", "pc"]);
        } else if layout.rgb() && matches!(kind, Kind::Share | Kind::Pair) {
            c.args(["-colorspace", "bt709", "-color_range", "tv"]);
        } else {
            info.color.iter().for_each(|(k, v)| { c.args([k, v.as_str()]); });
        }
        if let Some(a) = info.aspect.as_ref().filter(|_| !matte) {
            c.args(["-aspect", &shown(layout, a)]);
        }
        let form = match kind {
            Kind::Share | Kind::Pair => "mp4",
            Kind::Master if info.master() == "mkv" => "matroska",
            _ => "mov",
        };
        c.args(["-f", form, "-y", "fd:"]);
        c.stdin(Stdio::piped()).stdout(to.out()?).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(ff::missing)?;
        let pipe = child.stdin.take();
        let (_, log) = listen(&mut child);
        Ok(Writer { child, pipe, log: Some(log), deep: layout.bits > 8, pictures: 0 })
    }
    fn fault(&mut self) -> String {
        self.pipe = None;
        let _ = self.child.wait();
        let said = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default();
        format!("The new video could not be written: {}", if said.trim().is_empty() { "FFmpeg stopped before it was done. Check that the drive has space." } else { said.trim() })
    }
    pub fn add(&mut self, frame: &[u16], times: usize) -> Result<()> {
        let raw: Vec<u8> = if self.deep { frame.iter().flat_map(|v| v.to_le_bytes()).collect() } else { frame.iter().map(|v| *v as u8).collect() };
        for _ in 0..times {
            if self.pipe.as_mut().unwrap().write_all(&raw).is_err() {
                return Err(self.fault());
            }
            self.pictures += 1;
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<()> {
        self.pipe = None;
        if self.child.wait().map_err(|e| e.to_string())?.success() { Ok(()) } else { Err(self.fault()) }
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.pipe = None;
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The shape of the whole picture as shown, from the shape of one pixel.
fn shown(l: &Layout, pixel: &str) -> String {
    let (a, b) = pixel.split_once(':').unwrap_or(("1", "1"));
    let n = |v: &str| v.parse::<u64>().unwrap_or(1).max(1);
    format!("{}:{}", l.w as u64 * n(a), l.h as u64 * n(b))
}
/// The layout of a mask file.
pub fn gray(w: usize, h: usize, bits: u32) -> Layout {
    Layout { w, h, sub: (1, 1), planes: 1, bits, name: if bits > 8 { "gray16le" } else { "gray" }.into() }
}

#[cfg(test)]
mod tests {
    use super::later;

    #[test]
    fn a_timecode_moves_on_by_pictures() {
        let at = |c: &str, r, n| later(c, r, n);
        assert_eq!(at("01:02:03:04", (24, 1), 0).as_deref(), Some("01:02:03:04"));
        assert_eq!(at("01:02:03:04", (24000, 1001), 20).as_deref(), Some("01:02:04:00"));
        assert_eq!(at("23:59:59:24", (25, 1), 1).as_deref(), Some("00:00:00:00"));
        // Two numbers are left out at each new minute, but not at the tenth.
        assert_eq!(at("00:00:59;29", (30000, 1001), 1).as_deref(), Some("00:01:00;02"));
        assert_eq!(at("00:09:59;29", (30000, 1001), 1).as_deref(), Some("00:10:00;00"));
        assert_eq!(at("00:00:00;00", (30000, 1001), 107892).as_deref(), Some("01:00:00;00"));
        assert_eq!(at("01:00:00;00", (30000, 1001), 17982 + 1800).as_deref(), Some("01:11:00;02"));
        // It cannot be told how these count.
        assert!(at("01:02:03:04", (50, 1), 0).is_none() && at("01:02:03;04", (25, 1), 0).is_none() && at("nonsense", (25, 1), 0).is_none());
    }
}
