//! Reading a video's real shape, and streaming raw pictures out of and into FFmpeg.
use crate::{own::Own, Result};
use media_core::ff;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    thread::JoinHandle,
};

pub struct Sound {
    pub codec: String,
    pub channels: usize,
}

pub struct Info {
    /// Size as shown, after any phone rotation.
    pub w: usize,
    pub h: usize,
    /// Pictures per second, as a fraction FFmpeg accepts.
    pub rate: String,
    pub fps: f64,
    pub uneven: bool,
    /// Pictures that come too close together to all fit an even rate, and how many there are.
    pub crowded: (usize, usize),
    /// When the picture ends, in seconds from the start of the file.
    pub duration: f64,
    pub deep: bool,
    pub chroma: (usize, usize),
    pub aspect: String,
    pub color: Vec<(&'static str, String)>,
    pub interlaced: bool,
    /// Trims an odd last row or column, which most video formats cannot hold.
    trim: String,
    /// A transport stream, as in .ts and .m2ts files.
    stream: bool,
    /// Turns RGB and gray pictures into standard video levels.
    pub levels: String,
    pub audio: Vec<Sound>,
    /// What the file holds that a new video will not.
    pub extras: Vec<&'static str>,
}

fn fraction(text: &str) -> Option<f64> {
    let (a, b) = text.split_once(['/', ':'])?;
    let v = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    (v.is_finite() && v > 0.).then_some(v)
}

/// The usual rates. The whole one of each pair comes first, because rounding down would drop pictures.
const USUAL: [&str; 13] = ["24/1", "24000/1001", "25/1", "30/1", "30000/1001", "48/1", "50/1", "60/1", "60000/1001", "100/1", "120/1", "120000/1001", "240/1"];

/// When each picture is shown, in order, and when the last one ends. Reads the file without decoding it.
fn times(file: &Path) -> Result<(Vec<f64>, f64)> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "packet=pts_time,duration_time", "-of", "csv=p=0"]);
    ff::input(&mut c, file);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let (mut list, mut end) = (Vec::new(), 0f64);
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(std::result::Result::ok) {
        let mut part = line.split(',').map(|v| v.parse::<f64>().ok());
        if let Some(Some(t)) = part.next() {
            list.push(t);
            end = end.max(t + part.next().flatten().unwrap_or(0.));
        }
    }
    let _ = child.wait();
    list.sort_by(f64::total_cmp);
    Ok((list, end))
}

/// Pictures that share a place with the one before at this rate, in all and in the worst run of thirty.
fn lost(times: &[f64], rate: f64) -> (usize, usize) {
    let first = times.first().copied().unwrap_or(0.);
    let place = |t: f64| ((t - first) * rate).round();
    let shared: Vec<bool> = times.windows(2).map(|t| place(t[0]) == place(t[1])).collect();
    let (mut all, mut here, mut worst) = (0, 0, 0);
    for (i, s) in shared.iter().enumerate() {
        all += *s as usize;
        here += *s as usize;
        if i >= 30 {
            here -= shared[i - 30] as usize;
        }
        worst = worst.max(here);
    }
    (all, worst)
}

pub fn info(file: &Path) -> Result<Info> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_streams", "-show_format", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let Some(streams) = v["streams"].as_array().filter(|_| out.status.success()) else {
        return Err("This file cannot be read as video. It may be damaged or unfinished.".into());
    };
    let audio = streams
        .iter()
        .filter(|s| s["codec_type"] == "audio")
        .map(|s| Sound { codec: s["codec_name"].as_str().unwrap_or("").to_owned(), channels: s["channels"].as_u64().unwrap_or(1).max(1) as usize })
        .collect();
    let s = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("This file has no video")?;
    let text = |k: &str| s[k].as_str().unwrap_or("").to_owned();
    let secs = |v: &Value| v.as_str().and_then(|t| t.parse::<f64>().ok());
    let turned = s["side_data_list"]
        .as_array()
        .and_then(|l| l.iter().find_map(|d| d["rotation"].as_f64()))
        .is_some_and(|r| (r.abs() - 90.).abs() < 1. || (r.abs() - 270.).abs() < 1.);
    let (mut w, mut h) = (s["width"].as_u64().unwrap_or(0) as usize, s["height"].as_u64().unwrap_or(0) as usize);
    if w < 64 || h < 64 {
        return Err("This video is too small to measure".into());
    }
    let mut aspect = text("sample_aspect_ratio");
    if turned {
        (w, h) = (h, w);
        aspect = aspect.split_once(':').map(|(a, b)| format!("{b}:{a}")).unwrap_or_default();
    }
    let trim = if w % 2 + h % 2 > 0 { format!(",crop={}:{}:0:0", w & !1, h & !1) } else { String::new() };
    (w, h) = (w & !1, h & !1);
    if fraction(&aspect).is_none() {
        aspect = "1:1".into();
    }
    let (stated, average) = (text("r_frame_rate"), text("avg_frame_rate"));
    let (r, a) = (fraction(&stated), fraction(&average));
    let mut uneven = matches!((r, a), (Some(r), Some(a)) if (r / a - 1.).abs() > 0.004);
    let usual = |r: f64| USUAL.iter().any(|u| (fraction(u).unwrap() / r - 1.).abs() < 0.0005);
    // Phones and screen recorders vary their frame rate. Prefer the rate the file aims for, and
    // otherwise the nearest usual rate to the average.
    let mut rate = match (r, a) {
        (Some(_), Some(_)) if !uneven => stated.clone(),
        (Some(r), Some(a)) if r > a && r < a * 2. && usual(r) => stated.clone(),
        (_, Some(a)) => USUAL
            .iter()
            .map(|u| (*u, (fraction(u).unwrap() / a - 1.).abs()))
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .filter(|u| u.1 < 0.03)
            .map_or(average, |u| u.0.to_owned()),
        (Some(_), None) => stated.clone(),
        _ => return Err("The frame rate of this video cannot be read".into()),
    };
    let begin = secs(&v["format"]["start_time"]).unwrap_or(0.);
    // Matroska keeps the time a stream ends in a tag such as 00:00:05.000000000.
    let tag = s["tags"].as_object().and_then(|t| t.iter().find(|(k, _)| k.starts_with("DURATION"))).and_then(|(_, d)| {
        d.as_str()?.split(':').try_fold(0., |t, p| Some(t * 60. + p.parse::<f64>().ok()?))
    });
    let whole = secs(&v["format"]["duration"]).unwrap_or(f64::MAX);
    let late = (secs(&s["start_time"]).unwrap_or(begin) - begin).max(0.);
    let mut duration = secs(&s["duration"]).map(|d| d + late).or(tag.map(|t| (t - begin).min(whole)));
    // The stated rates only describe the start of some files, and the average hides fast parts.
    let odd = uneven || duration.is_none() || !usual(fraction(&rate).unwrap());
    let (mut list, end) = times(file)?;
    list.iter_mut().for_each(|t| *t -= begin);
    duration = duration.or((end > begin).then_some(end - begin));
    // Some thousandths of a second are lost to rounding in most files. More is a real change of pace.
    let (low, high) = list.windows(2).map(|t| t[1] - t[0]).fold((f64::MAX, 0f64), |r, s| (r.0.min(s), r.1.max(s)));
    uneven |= odd && high - low > 0.0025;
    // A few pictures may bunch up anywhere. A run of them is a fast part worth keeping whole.
    if lost(&list, fraction(&rate).unwrap()).1 > 3 {
        uneven = true;
        let mut better: Vec<&str> = USUAL.into_iter().filter(|u| fraction(u) > fraction(&rate)).collect();
        if fraction(&stated).is_some_and(usual) {
            better.insert(0, &stated);
        }
        let whole = better.iter().find(|u| lost(&list, fraction(u).unwrap()).1 <= 3).copied();
        // Pictures that share one time are lost at any rate, so going faster has to save some.
        better.insert(0, &rate);
        better.sort_by(|a, b| fraction(a).unwrap().total_cmp(&fraction(b).unwrap()));
        let least = || better.iter().min_by_key(|u| lost(&list, fraction(u).unwrap()).0).copied();
        rate = whole.or_else(least).unwrap().to_owned();
    }
    let crowded = (lost(&list, fraction(&rate).unwrap()).0, list.len());
    let fps = fraction(&rate).unwrap();
    let format = text("pix_fmt");
    let deep = ["p10", "p12", "p14", "p16", "p010", "p210", "p410", "p012", "x2rgb10", "x2bgr10", "gray10", "gray12", "gray14", "gray16", "ya16", "rgb48", "bgr48", "rgba64", "bgra64"].iter().any(|d| format.contains(d));
    let chroma = match format.as_str() {
        f if f.contains("444") || f.starts_with("gbr") || f.contains("rgb") || f.contains("bgr") => (1, 1),
        f if f.contains("422") || f.contains("p210") => (2, 1),
        _ => (2, 2),
    };
    // These hold full range and no color matrix, so they are converted here and labeled as what they become.
    let rgb = ["rgb", "bgr", "gbr", "pal8"].iter().any(|k| format.contains(k)) || format.starts_with("gray") || format.starts_with("ya");
    let mut color = Vec::new();
    for (key, option) in [("color_range", "-color_range"), ("color_space", "-colorspace"), ("color_primaries", "-color_primaries"), ("color_transfer", "-color_trc")] {
        let value = text(key);
        let made = rgb && matches!(key, "color_range" | "color_space");
        if !made && !matches!(value.as_str(), "" | "unknown" | "reserved" | "gbr") {
            color.push((option, value));
        }
    }
    let mut levels = String::new();
    if rgb {
        let matrix = if text("color_primaries") == "bt2020" { "bt2020nc" } else { "bt709" };
        levels = format!(",scale=out_range=tv:out_color_matrix={matrix}");
        color.extend([("-color_range", "tv".to_owned()), ("-colorspace", matrix.to_owned())]);
    }
    let kind = |k: &str| streams.iter().filter(|s| s["codec_type"] == k).count();
    let cover = streams.iter().filter(|s| s["disposition"]["attached_pic"] == 1).count();
    let clear = ["yuva", "gbrap", "ya8", "ya16"].iter().any(|k| format.starts_with(k)) || ["rgba", "bgra", "argb", "abgr", "pal8"].iter().any(|k| format.contains(k))
        || s["tags"].as_object().is_some_and(|t| t.iter().any(|(k, v)| k.eq_ignore_ascii_case("alpha_mode") && v == "1"));
    let data = streams.iter().any(|s| s["codec_type"] == "data" && s["codec_tag_string"] != "tmcd");
    let extras = [(clear, "transparency"), (kind("subtitle") > 0, "subtitles"), (kind("video") > cover + 1, "extra video tracks"),
        (cover > 0, "the cover picture"), (data, "camera data")].into_iter().filter(|e| e.0).map(|e| e.1).collect();
    Ok(Info {
        w,
        h,
        rate,
        fps,
        uneven,
        crowded,
        // A bare stream has no times at all.
        duration: duration.or(secs(&v["format"]["duration"])).ok_or("The length of this video cannot be read. Copy it into an MP4 or MKV file first.")?,
        deep,
        chroma,
        aspect,
        color,
        interlaced: matches!(text("field_order").as_str(), "tt" | "bb" | "tb" | "bt"),
        trim,
        stream: v["format"]["format_name"] == "mpegts",
        levels,
        audio,
        extras,
    })
}

/// The part of the file to work on, in seconds.
#[derive(Clone, Copy, Default)]
pub struct Range {
    pub start: f64,
    pub length: Option<f64>,
}
impl Info {
    /// Width when shown with square pixels.
    pub fn wide(&self) -> f64 {
        self.w as f64 * fraction(&self.aspect).unwrap_or(1.)
    }
    /// The same shape with this many pixels on the long side.
    pub fn small(&self, long: f64) -> (usize, usize) {
        let k = long / self.wide().max(self.h as f64);
        let even = |v: f64| ((v * k / 4.).round() as usize * 4).max(48);
        (even(self.wide()), even(self.h as f64))
    }
}

impl Range {
    pub fn read(config: &Value, info: &Info) -> Result<Range> {
        let start = crate::number(config, "start", 0., 0., 1e6)?;
        let end = crate::number(config, "end", info.duration, 0., 1e6)?.min(info.duration);
        if end - start < 0.1 {
            return Err("Choose at least a tenth of a second of this video".into());
        }
        Ok(Range { start, length: (!config["end"].is_null()).then_some(end - start) })
    }

    pub fn end(&self, info: &Info) -> f64 {
        self.length.map_or(info.duration, |l| self.start + l)
    }

    pub fn seek(&self, c: &mut Command) {
        if self.start > 0. {
            c.args(["-ss", &self.start.to_string()]);
        }
        if let Some(t) = self.length {
            c.args(["-t", &t.to_string()]);
        }
    }
}

/// Seconds of picture that may be missing at the end before a file counts as cut off.
pub const SHORT: f64 = 0.5;

/// Said about data that is broken or cut off. Grumbles about a start in the middle of a scene do not count.
const BROKEN: [&str; 6] = ["Decoding error", "partial file", "ended prematurely", "Invalid data found", "Invalid NAL unit size", "error while decoding"];

/// Keeps the last lines FFmpeg says, so its pipe never fills and errors can be shown, and
/// counts those about broken data.
fn listen(child: &mut Child) -> JoinHandle<(String, usize)> {
    let mut err = BufReader::new(child.stderr.take().unwrap());
    std::thread::spawn(move || {
        let (mut kept, mut broken, mut line) = (VecDeque::new(), 0, Vec::new());
        while matches!(err.read_until(b'\n', &mut line), Ok(1..)) {
            let text = String::from_utf8_lossy(&line).trim().to_owned();
            broken += BROKEN.iter().any(|b| text.contains(b)) as usize;
            kept.push_back(text);
            if kept.len() > 12 {
                kept.pop_front();
            }
            line.clear();
        }
        (kept.make_contiguous().join("\n"), broken)
    })
}

pub struct Reader {
    child: Child,
    pipe: BufReader<ChildStdout>,
    log: Option<JoinHandle<(String, usize)>>,
    /// Faults met while reading, known once the end is reached.
    pub broken: usize,
}

/// Decoded pictures at an even rate, always the same ones for the same file and range. The first
/// belongs to the start of the range: a picture that starts late is shown from there.
pub fn frames(file: &Path, info: &Info, range: Range, filter: &str, format: &str, threads: usize) -> Result<Reader> {
    let n = threads.to_string();
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-filter_threads", &n, "-threads", &n]);
    // FFmpeg jumps to any place in a transport stream, and then shows nothing until the next whole
    // picture. Reading such a file from its start is slower but exact.
    let skip = if info.stream && range.start > 0. {
        format!("trim=start={}:end={},setpts=PTS-{}/TB,", range.start, range.end(info), range.start)
    } else {
        range.seek(&mut c);
        String::new()
    };
    ff::input(&mut c, file);
    c.args(["-map", "0:V:0", "-an", "-sn", "-vf", &format!("{skip}fps={}{}{filter}", info.rate, info.trim), "-fps_mode", "cfr"]);
    c.args(["-pix_fmt", format, "-f", "rawvideo", "-"]);
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(ff::missing)?;
    let log = Some(listen(&mut child));
    let pipe = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
    Ok(Reader { child, pipe, log, broken: 0 })
}

impl Reader {
    /// Fill one picture. False at the clean end of the video.
    pub fn next(&mut self, frame: &mut [u8]) -> Result<bool> {
        if self.pipe.read_exact(frame).is_ok() {
            return Ok(true);
        }
        let ok = self.child.wait().map_err(|e| e.to_string())?.success();
        let (log, broken) = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default();
        self.broken = broken;
        if ok { Ok(false) } else { Err(format!("This video could not be read to the end. {log}").trim_end().to_owned()) }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// An encoder that takes raw pictures. It writes through the file we hold, so nobody else can.
pub struct Writer {
    child: Child,
    pipe: Option<ChildStdin>,
    log: Option<JoinHandle<(String, usize)>>,
}
impl Writer {
    pub fn start(mut c: Command, to: &Own) -> Result<Writer> {
        c.arg("fd:").stdin(Stdio::piped()).stdout(to.out()?).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(ff::missing)?;
        let log = Some(listen(&mut child));
        let pipe = child.stdin.take();
        Ok(Writer { child, pipe, log })
    }
    fn fault(&mut self) -> String {
        let said = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default().0;
        let why = if said.trim().is_empty() { "FFmpeg stopped before it was done." } else { said.trim() };
        format!("The new video could not be written: {why}")
    }
    pub fn write(&mut self, frame: &[u8]) -> Result<()> {
        if self.pipe.as_mut().unwrap().write_all(frame).is_ok() {
            return Ok(());
        }
        self.pipe = None;
        let _ = self.child.wait();
        Err(self.fault())
    }
    pub fn finish(mut self) -> Result<()> {
        self.pipe = None;
        if !self.child.wait().map_err(|e| e.to_string())?.success() {
            return Err(self.fault());
        }
        Ok(())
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
