//! Frames with their times, and timecode.
use crate::{ff, Result};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
};

#[derive(Clone, Debug)]
pub struct Info {
    pub file: PathBuf,
    pub width: usize,
    pub height: usize,
    /// The steady rate. Where the rate varies, the usual one.
    pub fps: f64,
    /// Zero when the file does not say and it has not been measured.
    pub duration: f64,
    /// When the first picture appears after the start of the file. Times inside this crate
    /// count from that picture, and `clock` turns them into what a player shows.
    pub first: f64,
    pub timecode: Option<String>,
    pub audio: usize,
    pub still: bool,
    /// When each frame is shown, kept only where the frames are not evenly spaced.
    pub times: Option<Vec<f64>>,
    /// The file holds wide or narrow pixels. Width and height are what a player shows.
    stretched: bool,
    /// The length in the header may cover more than the picture does.
    vague: bool,
}

pub fn info(file: &Path) -> Result<Info> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_entries",
        "format=duration,start_time,format_name:format_tags=timecode:stream=codec_type,width,height,sample_aspect_ratio,avg_frame_rate,r_frame_rate,duration,start_time:stream_tags=timecode,DURATION:stream_disposition=attached_pic:stream_side_data=rotation",
        "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let none = Vec::new();
    let streams = v["streams"].as_array().unwrap_or(&none);
    let name = name(file);
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .filter(|_| out.status.success())
        .ok_or_else(|| format!("{name} has no picture that can be read"))?;
    let secs = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    let rate = |v: &Value| {
        let (a, b) = v.as_str()?.split_once('/')?;
        let r = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
        (r.is_finite() && r > 0. && r <= 1000.).then_some(r)
    };
    let turned = video["side_data_list"].as_array().into_iter().flatten()
        .any(|d| d["rotation"].as_f64().is_some_and(|r| (r.abs() / 90.).round() % 2. == 1.));
    let (mut width, mut height) = (video["width"].as_u64().unwrap_or(0) as usize, video["height"].as_u64().unwrap_or(0) as usize);
    let pixel = video["sample_aspect_ratio"].as_str().and_then(|s| {
        let (a, b) = s.split_once(':')?;
        Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)
    });
    let pixel = pixel.filter(|p| (0.2..5.).contains(p) && (p - 1.).abs() > 0.01);
    width = pixel.map_or(width, |p| (width as f64 * p).round() as usize);
    if turned {
        std::mem::swap(&mut width, &mut height);
    }
    if width == 0 || height == 0 {
        return Err(format!("{name} has no picture that can be read"));
    }
    let format = v["format"]["format_name"].as_str().unwrap_or("");
    let tag = |v: &Value| v["tags"]["timecode"].as_str().map(str::to_string);
    // Matroska keeps the length of each stream in a tag such as 00:00:05.000000000.
    let clock = |v: &Value| v.as_str()?.split(':').try_fold(0., |t, p| Some(t * 60. + p.parse::<f64>().ok()?));
    let begin = secs(&v["format"]["start_time"]).unwrap_or(0.);
    Ok(Info {
        file: file.into(),
        width,
        height,
        fps: rate(&video["avg_frame_rate"]).or_else(|| rate(&video["r_frame_rate"])).unwrap_or(25.),
        duration: secs(&video["duration"]).or_else(|| clock(&video["tags"]["DURATION"])).or_else(|| secs(&v["format"]["duration"])).unwrap_or(0.),
        first: secs(&video["start_time"]).map_or(0., |s| (s - begin).max(0.)),
        timecode: tag(video).or_else(|| tag(&v["format"])).or_else(|| streams.iter().find_map(tag)),
        audio: streams.iter().filter(|s| s["codec_type"] == "audio").count(),
        still: format.ends_with("_pipe") || format == "image2",
        times: None,
        stretched: pixel.is_some(),
        vague: format.contains("matroska") || secs(&video["duration"]).is_none(),
    })
}

pub fn name(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Rates in common use. A measured rate this close to one of them is that rate.
const RATES: [f64; 9] = [24000. / 1001., 24., 25., 30000. / 1001., 30., 50., 60000. / 1001., 60., 120.];

impl Info {
    /// Read when each frame is shown, without decoding. Headers can leave out the length, and
    /// give only an average for a rate that varies. `until` stops early when only the start matters.
    pub fn measure(mut self, until: Option<f64>) -> Result<Self> {
        if self.still {
            return Ok(self);
        }
        let mut c = ff::command("ffprobe");
        c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "packet=pts_time,dts_time,duration_time,flags", "-of", "csv=p=0"]);
        if let Some(until) = until {
            c.args(["-read_intervals", &format!("%+{:.3}", until + self.first + 1.)]);
        }
        ff::input(&mut c, &self.file);
        let out = c.output().map_err(ff::missing)?;
        let mut list: Vec<(f64, f64)> = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut part = line.trim().split(',');
            let mut next = || part.next().unwrap_or("");
            // AVI stores only the order of its frames, which comes back as the second time.
            let (at, order, long, flags) = (next().parse::<f64>(), next().parse::<f64>(), next().parse::<f64>(), next());
            // Frames the file marks as not shown have no number.
            if flags.contains('D') {
                continue;
            }
            // Without times there is nothing better than the header.
            let Ok(at) = at.or(order) else { return Ok(self) };
            list.push((at, long.unwrap_or(0.)));
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Some codecs store helper frames that are never shown, a moment beside the real one.
        list.dedup_by(|b, a| b.0 - a.0 < 0.0015);
        let Some(&(zero, _)) = list.first() else { return Ok(self) };
        let times: Vec<f64> = list.iter().map(|t| t.0 - zero).collect();
        let last = times[times.len() - 1];
        let even = |fps: f64| times.iter().enumerate().all(|(i, t)| (t * fps - i as f64).abs() < 0.3);
        if times.len() > 2 && !even(self.fps) {
            let mut gaps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
            gaps.sort_by(f64::total_cmp);
            let usual = gaps[gaps.len() / 2];
            let near: Vec<f64> = gaps.into_iter().filter(|g| (g / usual - 1.).abs() < 0.2).collect();
            let rate = near.len() as f64 / near.iter().sum::<f64>();
            let known = RATES.into_iter().min_by(|a, b| (a - rate).abs().total_cmp(&(b - rate).abs()));
            self.fps = known.filter(|k| (k / rate - 1.).abs() < 0.004).unwrap_or(rate);
        }
        let end = last + list[list.len() - 1].1.max(1. / self.fps);
        if until.is_none() && end > self.duration {
            self.duration = end;
        }
        self.times = (!even(self.fps)).then_some(times);
        Ok(self)
    }

    /// The number of the frame shown nearest a time.
    pub fn frame(&self, time: f64) -> i64 {
        let Some(times) = &self.times else { return (time * self.fps).round() as i64 };
        let last = times.len() - 1;
        if time > times[last] {
            return last as i64 + ((time - times[last]) * self.fps).round() as i64;
        }
        let i = times.partition_point(|t| *t < time);
        (if i > 0 && time - times[i - 1] < times[i] - time { i - 1 } else { i }) as i64
    }
    pub fn time(&self, frame: i64) -> f64 {
        let i = usize::try_from(frame).unwrap_or(0);
        self.times.as_ref().and_then(|t| t.get(i).copied()).unwrap_or(i as f64 / self.fps)
    }
    pub fn varies(&self) -> bool {
        self.times.is_some()
    }
    /// What a player shows at a time counted from the first picture.
    pub fn clock(&self, time: f64) -> f64 {
        time + self.first
    }
    /// Steps of the steady rate from the start of the file, as editing programs count.
    pub fn steps(&self, time: f64) -> i64 {
        self.counted(time, self.fps)
    }
    fn counted(&self, time: f64, rate: f64) -> i64 {
        // Sound and picture often start a few milliseconds apart, which is not a late start.
        let late = if self.first < 0.1 { 0. } else { (self.first * rate).round() };
        ((time * rate).round() + late) as i64
    }
    /// The timecode at a time, counted from the clip's own start timecode when it has one.
    pub fn timecode_at(&self, time: f64) -> String {
        let rate = if self.varies() { self.fps.round().max(1.) } else { self.fps };
        Timecode::new(self.timecode.as_deref(), self.fps).at(self.counted(time, rate))
    }
    /// Where reading stopped, when that is clearly before the end of what was asked for.
    pub fn short(&self, end: &End, until: Option<f64>, slack: f64) -> Option<f64> {
        let want = until.unwrap_or(f64::MAX).min(self.duration);
        (end.time + slack < want && (end.cut || !self.vague)).then_some(end.time)
    }
}

/// How far a stretch of video could be read.
#[derive(Default)]
pub struct End {
    pub time: f64,
    /// FFmpeg found that the file stops too soon.
    cut: bool,
}

pub fn incomplete(read: f64, whole: f64) -> String {
    format!("This file is incomplete. Only the first {:.1} of its {:.1} seconds could be read", read, whole)
}

pub struct Timecode {
    base: i64,
    drop: i64,
    pub start: i64,
}

impl Timecode {
    pub fn new(text: Option<&str>, fps: f64) -> Self {
        let base = (fps.round() as i64).max(1);
        let ntsc = base % 30 == 0 && (fps - base as f64).abs() > 0.01;
        let drop = if ntsc && text.is_some_and(|t| t.contains([';', '.'])) { base / 15 } else { 0 };
        let p: Vec<i64> = text.unwrap_or("").split([':', ';', '.']).filter_map(|x| x.parse().ok()).collect();
        let start = if let [h, m, s, f] = p[..] {
            let minutes = h * 60 + m;
            (minutes * 60 + s) * base + f - drop * (minutes - minutes / 10)
        } else {
            0
        };
        Self { base, drop, start }
    }
    pub fn at(&self, frame: i64) -> String {
        let (base, drop) = (self.base, self.drop);
        let day = 24 * 60 * 60 * base - drop * (24 * 60 - 24 * 6);
        let mut n = (self.start + frame).rem_euclid(day);
        if drop > 0 {
            let ten = 600 * base - 9 * drop;
            let (tens, rest) = (n / ten, n % ten);
            n += 9 * drop * tens;
            if rest >= 60 * base {
                n += drop * ((rest - 60 * base) / (60 * base - drop) + 1);
            }
        }
        let (f, s) = (n % base, n / base);
        let mark = if drop > 0 { ';' } else { ':' };
        format!("{:02}:{:02}:{:02}{mark}{f:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

pub struct Ask<'a> {
    /// Seconds after the first picture.
    pub from: f64,
    pub length: Option<f64>,
    pub filter: String,
    pub format: &'a str,
    pub bytes: usize,
}

/// Decode a stretch of video and hand over each frame with its time, counted from the
/// first picture. Return false from `each` to stop early.
pub fn frames(info: &Info, ask: Ask, mut each: impl FnMut(f64, &[u8]) -> Result<bool>) -> Result<End> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-nostats", "-threads", "4"]);
    // A little early, so rounding never loses the first frame asked for.
    let seek = if ask.from > 0. { (ask.from + info.first - 0.25 / info.fps).max(0.) } else { 0. };
    if seek > 0. {
        c.args(["-ss", &format!("{seek:.6}")]);
    }
    if let Some(length) = ask.length {
        c.args(["-t", &format!("{:.6}", length + if seek > 0. { 0. } else { info.first })]);
    }
    ff::input(&mut c, &info.file);
    let square = if info.stretched { format!("scale={}:{},setsar=1,", info.width, info.height) } else { String::new() };
    c.args(["-map", "0:V:0", "-vf", &format!("{square}{},format={},showinfo=checksum=0", ask.filter, ask.format)]);
    c.args(["-fps_mode", "passthrough", "-f", "rawvideo", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(ff::missing)?;
    let log = BufReader::new(child.stderr.take().ok_or("Cannot read from FFmpeg")?);
    let (send, times) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut cut = false;
        for line in log.split(b'\n').map_while(|l| l.ok()) {
            let line = String::from_utf8_lossy(&line);
            let after = |key: &str| line.split_once(key).and_then(|p| p.1.split_whitespace().next()?.parse::<f64>().ok());
            if let Some(time) = after("pts_time:") {
                if send.send((time, after("duration_time:").unwrap_or(0.))).is_err() {
                    break;
                }
            }
            cut |= line.contains(": partial file") || line.contains("File ended prematurely");
        }
        cut
    });
    let mut pipe = BufReader::with_capacity(1 << 20, child.stdout.take().ok_or("Cannot read from FFmpeg")?);
    let mut frame = vec![0u8; ask.bytes];
    let mut done = Ok(true);
    let mut end = End::default();
    while pipe.read_exact(&mut frame).is_ok() {
        done = match times.recv() {
            Ok((t, long)) => {
                let t = t + seek - info.first;
                end.time = t + long.max(1. / info.fps);
                each(t, &frame)
            }
            Err(_) => Err(format!("Cannot read frame times in {}", name(&info.file))),
        };
        if !matches!(done, Ok(true)) {
            let _ = child.kill();
            break;
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    drop((pipe, times));
    end.cut = reader.join().unwrap_or(false);
    if done? && !status.success() {
        return Err(format!("{} stopped being readable part way through", name(&info.file)));
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecode_counts_like_a_deck() {
        let t = Timecode::new(Some("01:00:00:00"), 25.);
        assert_eq!((t.at(0), t.at(26)), ("01:00:00:00".into(), "01:00:01:01".into()));
        let t = Timecode::new(Some("00:00:59;28"), 30000. / 1001.);
        assert_eq!((t.at(1), t.at(2)), ("00:00:59;29".into(), "00:01:00;02".into()));
        let t = Timecode::new(Some("00:09:59;29"), 30000. / 1001.);
        assert_eq!(t.at(1), "00:10:00;00");
        // An hour of drop-frame lands exactly on the hour.
        assert_eq!(Timecode::new(Some("00:00:00;00"), 30000. / 1001.).at(107_892), "01:00:00;00");
        assert_eq!(Timecode::new(Some("23:59:59:23"), 24000. / 1001.).at(1), "00:00:00:00");
        // Every number survives the round trip.
        for n in (0..200_000).step_by(997) {
            let text = Timecode::new(Some("00:00:00;00"), 60000. / 1001.).at(n);
            assert_eq!(Timecode::new(Some(&text), 60000. / 1001.).start, n);
        }
    }
}
