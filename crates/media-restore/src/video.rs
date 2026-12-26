//! Reading exact frames from a file, and writing them back with the same times, colors and sound.
use crate::job::Plan;
use crate::{
    ff,
    frame::{Frame, Layout},
    own::why,
    desk::Desk,
    Result,
};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc,
    thread::JoinHandle,
};

pub const MISMATCH: &str = "The frames of this video do not line up with its index. Convert it to a new file first.";

pub struct Source {
    pub path: PathBuf,
    pub info: Value,
    pub index: u64,
    pub layout: Layout,
    /// Filter that turns decoded pictures into `layout`.
    convert: String,
    /// Ticks per second, and the shown time of every frame in ticks.
    pub rate: i64,
    pub times: Vec<i64>,
    pub tags: Tags,
    /// Shown times of the frames that can be decoded on their own.
    keys: Vec<i64>,
    /// The index was made by decoding, and reading always starts at the beginning.
    pub slow: bool,
    pub notes: Vec<String>,
}

/// How a player turns the stored picture: counterclockwise, then mirrored left to right.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Turn {
    pub degrees: f64,
    pub mirror: bool,
}

impl Turn {
    /// None if the picture is also stretched or skewed, which FFmpeg cannot write back.
    pub fn read(stream: &Value) -> Option<Turn> {
        let side = stream["side_data_list"].as_array().and_then(|l| l.iter().find(|s| s["displaymatrix"].is_string() || s["rotation"].is_number()));
        let Some(side) = side else { return Some(Turn::default()) };
        let Some(text) = side["displaymatrix"].as_str() else { return Some(Turn { degrees: side["rotation"].as_f64()?, mirror: false }) };
        let m: Vec<f64> = text.lines().filter_map(|l| l.split_once(':')).flat_map(|l| l.1.split_whitespace().filter_map(|n| n.parse::<f64>().ok())).map(|n| n / 65536.).collect();
        if m.len() != 9 {
            return None;
        }
        let mirror = m[0] * m[4] < m[1] * m[3];
        let side = if mirror { -1. } else { 1. };
        let (a, c) = (m[0] * side, m[3] * side);
        let angle = (-m[1]).atan2(a);
        let near = |x: f64, y: f64| (x - y).abs() < 0.001;
        let fits = near(a, angle.cos()) && near(c, angle.sin()) && near(m[4], angle.cos()) && near(m[1], -angle.sin());
        fits.then(|| Turn { degrees: angle.to_degrees().rem_euclid(360.), mirror })
    }
    fn same(self, other: Turn) -> bool {
        let apart = (self.degrees - other.degrees).rem_euclid(360.);
        self.mirror == other.mirror && apart.min(360. - apart) < 0.1
    }
    pub fn is_none(self) -> bool {
        self.same(Turn::default())
    }
    /// Whether width and height swap when the video is shown.
    pub fn sideways(self) -> bool {
        (self.degrees.to_radians().sin().abs() - 1.).abs() < 1e-3
    }
    /// Input options that give a stream this turn.
    fn args(self) -> Vec<String> {
        let mut list = Vec::new();
        if !self.is_none() {
            list.extend(["-display_rotation:v:0".into(), self.degrees.to_string()]);
        }
        if self.mirror {
            list.push("-display_hflip:v:0".into());
        }
        list
    }
}

/// Everything about the picture that must come out as it went in.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Tags {
    /// Filter option and value, such as ("colorspace", "bt709").
    pub color: Vec<(&'static str, String)>,
    pub pixel_shape: Option<String>,
    pub turn: Turn,
}

impl Tags {
    pub fn read(v: &Value, chroma: bool) -> Tags {
        let known = |key: &str| v[key].as_str().filter(|s| !["unknown", "unspecified", "reserved"].contains(s)).map(str::to_owned);
        let mut keys = vec![("range", "color_range"), ("colorspace", "color_space"), ("color_trc", "color_transfer"), ("color_primaries", "color_primaries")];
        if chroma {
            keys.push(("chroma_location", "chroma_location"));
        }
        Tags {
            color: keys.into_iter().filter_map(|(option, key)| Some((option, known(key)?))).collect(),
            pixel_shape: known("sample_aspect_ratio").filter(|s| s != "0:1").map(|s| s.replace(':', "/")),
            turn: Turn::read(v).unwrap_or_default(),
        }
    }
    pub fn color(&self, name: &str) -> Option<&str> {
        self.color.iter().find(|c| c.0 == name).map(|c| c.1.as_str())
    }
}

pub fn details(path: &Path) -> Result<Value> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_format", "-show_streams", "-of", "json"]);
    ff::input(&mut c, path);
    let out = c.output().map_err(ff::missing)?;
    match serde_json::from_slice::<Value>(&out.stdout) {
        Ok(v) if out.status.success() && v["streams"].is_array() => Ok(v),
        _ => Err("Cannot read this file. It is not a video, or it is damaged.".into()),
    }
}

/// Times of all frames in order, and of those that can be decoded on their own.
type Index = (Vec<i64>, Vec<i64>);

/// Read the index from the packets, without decoding. None if some have no time, as in older AVI files.
fn quick_index(path: &Path, index: u64) -> Result<Option<Index>> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", &index.to_string(), "-show_entries", "packet=pts,flags", "-of", "csv=p=0"]);
    ff::input(&mut c, path);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let (mut list, mut keys, mut known) = (Vec::new(), Vec::new(), true);
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.map_err(|e| format!("Cannot read the original. {}", why(&e)))?;
        let (time, flags) = line.trim().split_once(',').unwrap_or((line.trim(), ""));
        // D marks packets that an edit list hides.
        if time.is_empty() || flags.contains('D') {
            continue;
        }
        match time.parse() {
            Ok(t) => {
                list.push(t);
                if flags.contains('K') {
                    keys.push(t);
                }
            }
            Err(_) => known = false,
        }
    }
    let _ = child.wait();
    Ok(known.then_some((list, keys)))
}

fn shown_time(line: &str) -> Option<i64> {
    line.split_once(" pts:").filter(|_| line.contains("showinfo"))?.1.split_whitespace().next()?.parse().ok()
}

/// Decode the whole file the way `Source::read` does, so both always agree.
fn slow_index(path: &Path, index: u64) -> Result<Vec<i64>> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-nostats", "-threads", "4", "-noautorotate", "-copyts"]);
    ff::input(&mut c, path);
    c.args(["-map", &format!("0:{index}"), "-vf", "showinfo=checksum=0", "-fps_mode", "passthrough", "-f", "null", "-"]);
    let mut child = c.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let log = BufReader::new(child.stderr.take().unwrap());
    let list = log.split(b'\n').map_while(|l| l.ok()).filter_map(|l| shown_time(&String::from_utf8_lossy(&l))).collect();
    let _ = child.wait();
    Ok(list)
}

/// Shown frame times in order.
pub fn times(path: &Path, index: u64) -> Result<Vec<i64>> {
    Ok(tidy(quick_index(path, index)?.unwrap_or_default().0))
}

fn tidy(mut list: Vec<i64>) -> Vec<i64> {
    list.sort_unstable();
    list.dedup();
    list
}

pub fn ratio(v: &Value) -> Option<(i64, i64)> {
    let (n, d) = v.as_str()?.split_once('/')?;
    Some((n.parse().ok()?, d.parse().ok()?)).filter(|(n, d)| *n > 0 && *d > 0)
}

impl Source {
    /// `slow` decodes the whole file for its index. That is always right.
    pub fn open(path: &Path, slow: bool) -> Result<Source> {
        let info = details(path)?;
        let v = info["streams"].as_array().unwrap().iter()
            .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
            .ok_or("This file has no video")?
            .clone();
        let side = |key: &str| v[key].as_u64().filter(|n| *n > 0).ok_or("Cannot read the size of this video");
        let (w, h) = (side("width")? as usize, side("height")? as usize);
        if w < 64 || h < 64 {
            return Err("This video is too small. It needs at least 64 pixels on each side.".into());
        }
        if matches!(v["field_order"].as_str(), Some("tt" | "bb" | "tb" | "bt")) {
            return Err("This video is interlaced. Deinterlace it first, then try again.".into());
        }
        let pixels = v["pix_fmt"].as_str().unwrap_or_default();
        let deep = pixels.contains("10") || pixels.contains("12") || pixels.contains("14") || pixels.contains("16") || pixels.contains("48") || pixels.contains("64");
        // VP8 and VP9 keep transparency in a second layer that the pixel format does not show.
        let hidden = v["tags"].as_object().is_some_and(|t| t.iter().any(|(k, v)| k.eq_ignore_ascii_case("alpha_mode") && *v == "1"));
        if hidden || pixels.starts_with("yuva") || pixels.starts_with("ya") || pixels.starts_with("gbrap")
            || ["argb", "rgba", "abgr", "bgra"].iter().any(|p| pixels.starts_with(p)) {
            return Err("This video has transparency, which would be lost. Flatten it first.".into());
        }
        if Turn::read(&v).is_none() {
            return Err("This video is stretched or skewed by its display settings. Convert it to a new file first.".into());
        }
        let mut notes = left_out(&info, &v);
        let rgb = ["rgb", "bgr", "gbr", "0rgb", "0bgr", "pal8", "x2"].iter().any(|p| pixels.starts_with(p));
        let (sx, sy) = if rgb || pixels.contains("444") || pixels.starts_with("nv24") || pixels.starts_with("p41") {
            (1, 1)
        } else if pixels.contains("422") || pixels.starts_with("nv16") || pixels.starts_with("p21") || pixels.starts_with("nv20") {
            (2, 1)
        } else if pixels.contains("420") || pixels.starts_with("nv12") || pixels.starts_with("nv21") || pixels.starts_with("p01") || pixels.starts_with("gray") {
            (2, 2)
        } else {
            return Err(format!("This kind of picture ({pixels}) is not supported. Convert the file first."));
        };
        if sx == 2 && w % 2 == 1 || sy == 2 && h % 2 == 1 {
            return Err("This video has an odd width or height. Crop one pixel first.".into());
        }
        let deeper = ["12", "14", "16", "48", "64"].iter().any(|d| pixels.trim_end_matches("le").trim_end_matches("be").ends_with(d)) && !pixels.starts_with("nv");
        if deeper {
            notes.push("The original has more than 10 bits per color. The result has 10.".into());
        }
        let layout = Layout { w, h, sx, sy, depth: if deep && !pixels.starts_with("nv") { 10 } else { 8 } };
        let mut tags = Tags::read(&v, sx == 2);
        let mut convert = format!("format={}", layout.name());
        if rgb {
            convert = format!("scale=out_color_matrix=bt709:out_range=tv,{convert}");
            tags.color.retain(|c| c.0 != "range" && c.0 != "colorspace");
            tags.color.extend([("range", "tv".into()), ("colorspace", "bt709".into())]);
            notes.push("The original stores red, green and blue. The result uses standard video colors at full detail.".into());
        } else if pixels.starts_with("yuvj") {
            convert = format!("scale=in_range=full:out_range=full,{convert}");
        }
        let side_data = |kind: &str| v["side_data_list"].as_array().is_some_and(|l| l.iter().any(|s| s["side_data_type"].as_str().is_some_and(|t| t.contains(kind))));
        if matches!(tags.color("color_trc"), Some("smpte2084" | "arib-std-b67")) {
            notes.push("This is HDR video. Its color tags are kept, but mastering display and Dolby Vision details are not.".into());
        } else if side_data("DOVI") {
            notes.push("Dolby Vision details are not kept.".into());
        }
        let index = v["index"].as_u64().ok_or("Cannot read this video")?;
        let (num, rate) = ratio(&v["time_base"]).ok_or("Cannot read the timing of this video")?;
        let quick = if slow { None } else { quick_index(path, index)? };
        let slow = quick.is_none();
        let (list, keys) = match quick {
            Some(q) => q,
            None => (slow_index(path, index)?, vec![]),
        };
        let [times, keys] = [list, keys].map(|l| tidy(l).into_iter().map(|t| t * num).collect::<Vec<i64>>());
        if times.is_empty() {
            return Err("Cannot read the frame times of this video".into());
        }
        Ok(Source { path: path.into(), info, index, layout, convert, rate, times, keys, slow, tags, notes })
    }
    pub fn stream(&self) -> &Value {
        self.info["streams"].as_array().unwrap().iter().find(|s| s["index"] == self.index).unwrap()
    }
    pub fn len(&self) -> usize {
        self.times.len()
    }
    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }
    pub fn seconds(&self, frame: usize) -> f64 {
        (self.times[frame] - self.times[0]) as f64 / self.rate as f64
    }
    /// Frames per second as a fraction, when every frame sits on an even grid.
    pub fn even(&self) -> Option<(i64, i64)> {
        let fits = |(n, d): (i64, i64)| {
            self.times.iter().enumerate().all(|(i, t)| {
                let exact = i as f64 * d as f64 / n as f64 * self.rate as f64;
                ((t - self.times[0]) as f64 - exact).abs() <= 1.01
            })
        };
        let v = self.stream();
        [ratio(&v["r_frame_rate"]), ratio(&v["avg_frame_rate"])].into_iter().flatten().find(|r| fits(*r))
    }
    /// How long the last frame stays up, in ticks.
    pub fn last_gap(&self) -> i64 {
        let n = self.len();
        if let Some((n, d)) = self.even() {
            return ((self.rate as f64 * d as f64 / n as f64).round() as i64).max(1);
        }
        if n > 1 { self.times[n - 1] - self.times[n - 2] } else { (self.rate / 25).max(1) }
    }
    pub fn duration(&self) -> f64 {
        self.seconds(self.len() - 1) + self.last_gap() as f64 / self.rate as f64
    }
    /// The time in seconds that the file itself gives to its beginning. Broadcast files rarely start at zero.
    pub fn start(&self) -> f64 {
        self.info["format"]["start_time"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0.)
    }
    /// Seconds from the start of the file to the first frame. Sound may start before it.
    pub fn lead(&self) -> f64 {
        (self.times[0] as f64 / self.rate as f64 - self.start()).max(0.)
    }
    /// Where to start reading so that frame `first` comes out whole, in seconds from the start of the file.
    fn seek(&self, first: usize) -> f64 {
        if self.slow {
            return 0.;
        }
        let mut time = self.times[first];
        // These files have no index of their own, so FFmpeg lands anywhere, not on a key frame.
        if self.info["format"]["format_name"].as_str().is_some_and(|f| f.contains("mpeg")) {
            time = self.keys[..self.keys.partition_point(|k| *k <= time)].last().map_or(self.times[0], |k| *k);
        }
        time as f64 / self.rate as f64 - self.start() - 1.
    }

    /// Decode from frame `first` on. Each picture is checked against the index.
    pub fn read(&self, first: usize, threads: usize) -> Result<Reader> {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-nostats", "-threads", &threads.to_string(), "-noautorotate", "-copyts"]);
        let at = self.seek(first);
        if at > 0. {
            c.args(["-noaccurate_seek", "-ss", &format!("{at:.6}")]);
        }
        ff::input(&mut c, &self.path);
        let num = ratio(&self.stream()["time_base"]).map_or(1, |r| r.0);
        c.args(["-map", &format!("0:{}", self.index), "-filter_threads", &threads.to_string(), "-vf"]);
        c.arg(format!("select='gte(pts,{})',showinfo=checksum=0,{}", self.times[first] / num, self.convert));
        c.args(["-fps_mode", "passthrough", "-f", "rawvideo", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(ff::missing)?;
        let log = BufReader::new(child.stderr.take().unwrap());
        let (send, seen) = mpsc::channel();
        std::thread::spawn(move || {
            for line in log.split(b'\n').map_while(|l| l.ok()) {
                if let Some(t) = shown_time(&String::from_utf8_lossy(&line)) {
                    // Keep emptying the log even when nobody listens, or FFmpeg would stop.
                    let _ = send.send(t * num);
                }
            }
        });
        let pipe = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
        Ok(Reader { child, pipe, seen, raw: vec![0; self.layout.bytes()], layout: self.layout, next: first, landing: (at > 0.).then_some(first) })
    }
}

pub struct Reader {
    child: Child,
    pipe: BufReader<std::process::ChildStdout>,
    seen: mpsc::Receiver<i64>,
    raw: Vec<u8>,
    layout: Layout,
    next: usize,
    /// The first frame after a jump into the file.
    landing: Option<usize>,
}

impl Reader {
    pub fn next(&mut self, times: &[i64]) -> Result<Frame> {
        self.pipe.read_exact(&mut self.raw).map_err(|_| {
            // Nothing at all after a jump means the jump went wrong, not the file.
            if self.landing == Some(self.next) {
                return MISMATCH.to_owned();
            }
            format!("This video stops being readable at frame {}. It may be damaged.", self.next + 1)
        })?;
        let time = self.seen.recv().map_err(|_| "Cannot read frame times")?;
        if time != times[self.next] {
            return Err(MISMATCH.into());
        }
        self.next += 1;
        Ok(self.layout.unpack(&self.raw))
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How the result is stored.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Codec {
    H264,
    Hevc,
    ProRes,
    Lossless,
}

impl Codec {
    pub fn pick(value: &Value, depth: u32) -> Result<Codec> {
        match value.as_str() {
            None if value.is_null() => Ok(if depth > 8 { Codec::Hevc } else { Codec::H264 }),
            Some("auto") => Ok(if depth > 8 { Codec::Hevc } else { Codec::H264 }),
            Some("h264") => Ok(Codec::H264),
            Some("hevc") => Ok(Codec::Hevc),
            Some("prores") => Ok(Codec::ProRes),
            Some("lossless") => Ok(Codec::Lossless),
            _ => Err("codec must be auto, h264, hevc, prores or lossless".into()),
        }
    }
    pub fn ending(self) -> &'static str {
        if self == Codec::ProRes { "mov" } else { "mp4" }
    }
    fn args(self, quality: f64, threads: usize) -> Vec<String> {
        let line = match self {
            Codec::H264 => format!("-c:v libx264 -preset fast -crf {quality} -threads {threads}"),
            Codec::Hevc => format!("-c:v libx265 -preset fast -crf {quality} -tag:v hvc1 -x265-params log-level=error:pools={threads}:frame-threads=1"),
            Codec::ProRes => format!("-c:v prores_ks -profile:v 3 -vendor apl0 -threads {threads}"),
            Codec::Lossless => format!("-c:v libx264 -preset veryfast -qp 0 -threads {threads}"),
        };
        line.split(' ').map(str::to_owned).collect()
    }
}

/// Settings shared by every piece of one result.
pub struct Style {
    pub layout: Layout,
    pub tags: Tags,
    pub codec: Codec,
    pub quality: f64,
    pub threads: usize,
    pub rate: i64,
}

/// An expression that gives frame N its time. Even spacing is a product. Anything else is a search tree.
fn timing(times: &[i64]) -> String {
    fn tree(list: &[i64], from: usize) -> String {
        if list.len() == 1 {
            return list[0].to_string();
        }
        let mid = list.len() / 2;
        format!("if(lt(N,{}),{},{})", from + mid, tree(&list[..mid], from), tree(&list[mid..], from + mid))
    }
    let step = if times.len() > 1 { times[1] - times[0] } else { 0 };
    let list: Vec<i64> = times.iter().map(|t| t - times[0]).collect();
    if list.iter().enumerate().all(|(i, t)| *t == i as i64 * step) {
        format!("N*{step}")
    } else {
        tree(&list, 0)
    }
}

pub struct Writer {
    child: Child,
    pipe: Option<ChildStdin>,
    log: Option<JoinHandle<String>>,
    raw: Vec<u8>,
}

impl Writer {
    /// `to` is a working file that is already ours. `times` are in ticks, and `gap` is how long the last frame lasts.
    pub fn start(style: &Style, to: &Path, times: &[i64], gap: i64) -> Result<Writer> {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostats", "-loglevel", "error", "-y", "-f", "rawvideo"]);
        c.args(["-pix_fmt", &style.layout.name(), "-video_size", &format!("{}x{}", style.layout.w, style.layout.h)]);
        c.args(["-framerate", &format!("{}/{gap}", style.rate), "-protocol_whitelist", "file,pipe", "-i", "pipe:0"]);
        let mut filters = format!("settb=1/{},setpts='{}'", style.rate, timing(times));
        if let Some(shape) = &style.tags.pixel_shape {
            filters += &format!(",setsar={shape}");
        }
        if !style.tags.color.is_empty() {
            let list: Vec<_> = style.tags.color.iter().map(|(k, v)| format!("{k}={v}")).collect();
            filters += &format!(",setparams={}", list.join(":"));
        }
        if style.codec == Codec::ProRes {
            filters += if style.layout.sx == 1 { ",format=yuv444p10le" } else { ",format=yuv422p10le" };
        }
        c.args(["-vf", &filters, "-fps_mode", "passthrough", "-enc_time_base", &format!("1/{}", style.rate)]);
        c.args(style.codec.args(style.quality, style.threads));
        c.args(["-video_track_timescale", &style.rate.to_string()]).arg(to);
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
        let mut err = child.stderr.take().unwrap();
        let log = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = err.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        Ok(Writer { pipe: child.stdin.take(), child, log: Some(log), raw: Vec::new() })
    }
    pub fn push(&mut self, layout: &Layout, frame: &Frame) -> Result<()> {
        layout.pack(frame, &mut self.raw);
        if self.pipe.as_mut().unwrap().write_all(&self.raw).is_err() {
            return Err(self.finish().err().unwrap_or("FFmpeg stopped early".into()));
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Result<()> {
        drop(self.pipe.take());
        let ok = self.child.wait().map_err(|e| format!("FFmpeg stopped. {}", why(&e)))?.success();
        let log = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default();
        if ok {
            return Ok(());
        }
        if log.contains("No space left") {
            return Err("The disk is full".into());
        }
        Err(format!("Cannot save the video: {}", log.lines().last().unwrap_or("FFmpeg stopped")))
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        if self.pipe.is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

const MP4: [&str; 8] = ["aac", "mp3", "ac3", "eac3", "alac", "opus", "flac", "mp2"];
const MOV: [&str; 13] = ["aac", "mp3", "ac3", "eac3", "alac", "mp2", "pcm_s16le", "pcm_s16be", "pcm_s24le", "pcm_s24be", "pcm_s32le", "pcm_f32le", "pcm_s32be"];

fn lcm(a: i64, b: i64) -> i64 {
    let (mut x, mut y) = (a, b);
    while y > 0 {
        (x, y) = (y, x % y);
    }
    a / x.max(1) * b
}

pub struct Joined {
    pub notes: Vec<String>,
    pub sounds: usize,
}

/// Run FFmpeg to the end. Its output is a working file that is already ours, so it may write over it.
fn fill(build: impl FnOnce(&mut std::process::Command)) -> Result<()> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-nostats", "-loglevel", "error", "-y", "-threads", "4"]);
    build(&mut c);
    let out = c.output().map_err(ff::missing)?;
    if out.status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    if log.contains("No space left") {
        return Err("The disk is full".into());
    }
    Err(format!("FFmpeg failed: {}", log.lines().last().unwrap_or("it stopped")))
}

fn sounds<'a>(src: &'a Source, plan: &Plan) -> Vec<&'a Value> {
    src.info["streams"].as_array().unwrap().iter().filter(|s| plan.sound && s["codec_type"] == "audio").collect()
}

/// MP4 where the sound allows it, or else MOV.
pub fn result_name(src: &Source, plan: &Plan) -> String {
    let fits = sounds(src, plan).iter().all(|a| MP4.contains(&a["codec_name"].as_str().unwrap_or_default()));
    format!("{}.{}", plan.name, if fits { plan.style.codec.ending() } else { "mov" })
}

/// What the result will lack, in plain words.
fn left_out(info: &Value, video: &Value) -> Vec<String> {
    let count = |kind: &str| info["streams"].as_array().unwrap().iter().filter(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1).count();
    let mut notes = Vec::new();
    if count("subtitle") > 0 || video["closed_captions"] == 1 {
        notes.push("Subtitles are not copied. They are still in the original.".into());
    }
    if count("video") > 1 {
        notes.push("This file has more than one video track. Only the first is used.".into());
    }
    if count("data") > 0 {
        notes.push("Extra data, such as timecode or camera details, is not copied.".into());
    }
    notes
}

/// Save one empty frame, to learn before the long work whether this codec can keep every color tag.
pub fn trial(style: &Style, desk: &Desk) -> Result<()> {
    let name = format!("trial.{}", style.codec.ending());
    let file = desk.file(&name)?;
    let planes = style.layout.sizes().into_iter().map(|(w, h)| crate::frame::Plane::new(w, h)).collect();
    let mut writer = Writer::start(style, &file, &[0], (style.rate / 25).max(1))?;
    writer.push(&style.layout, &Frame { planes })?;
    writer.finish()?;
    let info = details(&file)?;
    let lost = lost_tag(style, &info["streams"][0]);
    let _ = desk.drop_file(&name);
    lost.map_or(Ok(()), |name| Err(format!("This codec cannot keep the {name} of this video. Choose another codec.")))
}

/// The name of the same clip with the turn of the original, or of the clip itself if there is none.
pub fn turned(style: &Style, clip: &str, desk: &Desk) -> Result<String> {
    if style.tags.turn.is_none() {
        return Ok(clip.into());
    }
    let name = format!("preview.{}", style.codec.ending());
    let to = desk.file(&name)?;
    fill(|c| {
        c.args(style.tags.turn.args());
        ff::input(c, &desk.folder.join(clip));
        c.args(["-c", "copy", "-video_track_timescale", &style.rate.to_string()]).arg(&to);
    })?;
    Ok(name)
}

/// Join the pieces, add the original sound untouched, then read the file back and check it.
pub fn join(src: &Source, plan: &Plan, pieces: &[(&str, usize)], desk: &Desk, name: &str) -> Result<Joined> {
    let Plan { style, times, gap, sound, .. } = plan;
    let (gap, sound) = (*gap, *sound);
    let audio = sounds(src, plan);
    let codecs: Vec<&str> = audio.iter().map(|a| a["codec_name"].as_str().unwrap_or_default()).collect();
    let mov = name.ends_with(".mov");
    let mut notes = Vec::new();
    let draft = desk.file(name)?;
    let tick = |t: i64| ((t - times[0]) as f64 / style.rate as f64 * 1e6).round() as i64;
    let mut list = String::from("ffconcat version 1.0\n");
    let mut at = 0;
    for (p, n) in pieces {
        let to = if at + n < times.len() { times[at + n] } else { times[times.len() - 1] + gap };
        let long = tick(to) - tick(times[at]);
        list += &format!("file '{p}'\nduration {}.{:06}\n", long / 1_000_000, long % 1_000_000);
        at += n;
    }
    desk.write("list.ffconcat", list.as_bytes())?;
    let script = desk.folder.join("list.ffconcat");
    let movie = audio.iter().filter_map(|a| a["sample_rate"].as_str()?.parse::<i64>().ok()).filter(|r| *r > 0)
        .fold(style.rate, |all, r| Some(lcm(all, r)).filter(|n| *n <= i32::MAX as i64).unwrap_or(all));
    let made = fill(|c| {
        c.args(style.tags.turn.args());
        if sound && src.lead() > 0. {
            c.args(["-itsoffset", &format!("{:.6}", src.lead())]);
        }
        c.args(["-f", "concat"]);
        ff::input(c, &script);
        ff::input(c, &src.path);
        c.args(["-map", "0:v:0"]);
        for a in &audio {
            c.args(["-map", &format!("1:{}", a["index"])]);
        }
        c.args(["-c", "copy", "-map_metadata", "1"]);
        c.args(["-map_chapters", if sound { "1" } else { "-1" }]);
        for (i, codec) in codecs.iter().enumerate().filter(|_| mov) {
            if !MOV.contains(codec) {
                c.args([format!("-c:a:{i}"), "pcm_s24le".into(), format!("-filter:a:{i}"), "aresample=async=1:first_pts=0".into()]);
                notes.push(format!("Sound track {} was stored without loss, because this kind of file cannot hold {codec}.", i + 1));
            }
        }
        if style.codec == Codec::Hevc {
            c.args(["-tag:v", "hvc1"]);
        }
        c.args(["-video_track_timescale", &style.rate.to_string(), "-movie_timescale", &movie.to_string(), "-movflags", "+faststart"]).arg(&draft);
    });
    made.and_then(|_| check(src, style, times, &audio, &draft))?;
    Ok(Joined { notes, sounds: audio.len() })
}

/// The first color or shape tag that a saved video does not carry. ProRes and H.264 cannot store every one.
fn lost_tag(style: &Style, saved: &Value) -> Option<&'static str> {
    let tags = Tags::read(saved, false);
    // No tag means square pixels.
    let square = |t: &Tags| t.pixel_shape.clone().unwrap_or("1/1".into());
    let same = |k: &str| tags.color(k) == style.tags.color(k);
    // No range tag means the normal video range, and H.264 leaves it out when nothing else is tagged.
    let range = tags.color("range").unwrap_or("tv") == style.tags.color("range").unwrap_or("tv");
    [(range, "color range"), (same("colorspace"), "color matrix"), (same("color_trc"), "brightness curve"),
        (same("color_primaries"), "color primaries"), (square(&tags) == square(&style.tags), "pixel shape")]
        .into_iter().find(|t| !t.0).map(|t| t.1)
}

/// Trust the finished file, not the settings.
fn check(src: &Source, style: &Style, wanted: &[i64], audio: &[&Value], file: &Path) -> Result<()> {
    let info = details(file)?;
    let list = info["streams"].as_array().unwrap();
    let v = list.iter().find(|s| s["codec_type"] == "video").ok_or("The result has no video, so it was removed")?;
    let found = times(file, v["index"].as_u64().unwrap_or(0))?;
    if v["time_base"] != format!("1/{}", style.rate) || found.len() != wanted.len()
        || found.iter().zip(wanted).any(|(a, b)| a - found[0] != b - wanted[0]) {
        return Err(format!("The result did not keep every frame time ({} of {} frames), so it was removed", found.len(), wanted.len()));
    }
    let turn = Turn::read(v).is_some_and(|t| t.same(style.tags.turn));
    if let Some(name) = lost_tag(style, v).or((!turn).then_some("rotation")) {
        return Err(format!("The result did not keep the {name}, so it was removed. Choose another codec."));
    }
    let sounds: Vec<&Value> = list.iter().filter(|s| s["codec_type"] == "audio").collect();
    if sounds.len() != audio.len() {
        return Err("The result did not keep every sound track, so it was removed".into());
    }
    let start = |v: &Value| v["start_time"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.);
    for (a, b) in audio.iter().zip(&sounds) {
        let before = start(a) - src.times[0] as f64 / src.rate as f64;
        let after = start(b) - found[0] as f64 / style.rate as f64;
        // Converted sound is padded to start with the file.
        if (before - after).abs() > 0.002 && a["codec_name"] == b["codec_name"] {
            return Err(format!("The sound moved by {:.0} ms against the picture, so the result was removed", (after - before) * 1000.));
        }
    }
    Ok(())
}

/// Save one picture as PNG, upright as a player shows it, for a before and after view.
pub fn still(style: &Style, frame: &Frame, desk: &Desk, name: &str) -> Result<()> {
    let mut raw = Vec::new();
    style.layout.pack(frame, &mut raw);
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostats", "-loglevel", "error"]).args(style.tags.turn.args());
    c.args(["-f", "rawvideo", "-pix_fmt", &style.layout.name()]);
    c.args(["-video_size", &format!("{}x{}", style.layout.w, style.layout.h), "-i", "pipe:0"]);
    let wide = style.layout.h >= 720;
    let matrix = style.tags.color("colorspace").filter(|m| ["bt709", "smpte170m", "bt470bg", "bt2020nc"].contains(m))
        .map_or(if wide { "bt709" } else { "smpte170m" }.to_owned(), |m| if m == "bt2020nc" { "bt2020".into() } else { m.into() });
    let range = style.tags.color("range").unwrap_or("tv");
    c.args(["-vf", &format!("scale=in_color_matrix={matrix}:in_range={range},format=rgb24"), "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "-"]);
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let sent = child.stdin.take().unwrap().write_all(&raw);
    let out = child.wait_with_output().map_err(|e| format!("Cannot make the preview picture. {}", why(&e)))?;
    if sent.is_err() || !out.status.success() || out.stdout.is_empty() {
        return Err("Cannot make the preview picture".into());
    }
    // Written here, because FFmpeg reads a % in a folder name as a number to fill in.
    desk.write(name, &out.stdout)
}

#[cfg(test)]
mod tests {
    use super::timing;

    #[test]
    fn times_become_short_or_exact_expressions() {
        assert_eq!(timing(&[90, 180, 270]), "N*90");
        assert_eq!(timing(&[5]), "N*0");
        assert_eq!(timing(&[0, 33, 67]), "if(lt(N,1),0,if(lt(N,2),33,67))");
    }
}
