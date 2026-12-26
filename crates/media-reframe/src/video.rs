//! What a video is, and a stream of its frames at a small size with their real times and cuts.
use crate::{ff, ts, Result};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Stdio},
    sync::mpsc::{channel, Receiver},
    thread::JoinHandle,
};

#[derive(Debug)]
pub struct Info {
    /// Upright size in square pixels.
    pub width: f64,
    pub height: f64,
    pub square: bool,
    /// Frame rate as FFmpeg writes it, and as a number.
    pub rate: (String, f64),
    pub hdr: bool,
    pub full_range: bool,
    pub color: Vec<(&'static str, String)>,
    /// Codec and channel count of each sound track.
    pub audio: Vec<(String, u64)>,
    /// Stored as red, green and blue, so writing video has to pick a color matrix.
    pub rgb: bool,
    /// Average frames a second, and seconds of video, when the file states a length.
    pace: f64,
    length: Option<f64>,
}

impl Info {
    /// About how many frames a range holds, when the file states its length.
    pub fn frames(&self, (from, to): (f64, Option<f64>)) -> Option<f64> {
        let length = self.length?;
        Some((to.map_or(length, |t| t.min(length)) - from).max(0.) * self.pace)
    }
}

pub fn probe(file: &Path) -> Result<Info> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_streams", "-show_format", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let Some(list) = v["streams"].as_array().filter(|_| out.status.success()) else {
        return Err(format!("Cannot read this media: {}", String::from_utf8_lossy(&out.stderr).trim()));
    };
    let s = list.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1).ok_or("This file has no video")?;
    let part = |key: &str, by: char| {
        let (n, d) = s[key].as_str()?.split_once(by)?;
        Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?).filter(|r| r.is_finite() && *r > 0.)
    };
    let (mut width, mut height) = (s["width"].as_f64().unwrap_or(0.), s["height"].as_f64().unwrap_or(0.));
    let shape = part("sample_aspect_ratio", ':').unwrap_or(1.);
    width *= shape;
    let turn = s["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).unwrap_or(0.);
    if (turn.abs() % 180. - 90.).abs() < 1. {
        std::mem::swap(&mut width, &mut height);
    }
    let rgb = s["pix_fmt"].as_str().is_some_and(|p| p == "pal8" || ["rgb", "bgr", "gbr"].iter().any(|c| p.contains(c)));
    if width < 16. || height < 16. {
        return Err("Cannot read the size of this video".into());
    }
    let average = part("avg_frame_rate", '/').unwrap_or(30.);
    // Some files state a clock rate instead of a frame rate.
    let rate = match part("r_frame_rate", '/') {
        Some(r) if r <= 120.5 && r <= average * 2. => (s["r_frame_rate"].as_str().unwrap().to_string(), r),
        _ => (format!("{:.3}", average.min(120.)), average.min(120.)),
    };
    let named = |key: &str| s[key].as_str().filter(|t| !t.is_empty() && *t != "unknown" && *t != "reserved" && *t != "gbr");
    let color = [("colorspace", "color_space"), ("color_primaries", "color_primaries"), ("color_trc", "color_transfer")];
    let mut color: Vec<_> = color.iter().filter_map(|(to, from)| Some((*to, named(from)?.to_string()))).collect();
    if rgb {
        color.retain(|c| c.0 != "colorspace");
        color.push(("colorspace", "bt709".into()));
    } else if named("color_space").is_none() && s["width"].as_f64() < Some(1280.) && s["height"].as_f64() <= Some(576.) {
        // Players guess the matrix from the size, and the finished video may be larger.
        color.push(("colorspace", "smpte170m".into()));
    }
    Ok(Info {
        width, height, rgb, color,
        pace: average.min(rate.1),
        length: v["format"]["duration"].as_str().and_then(|d| d.parse().ok()).filter(|d| *d > 0.),
        rate,
        square: (shape - 1.).abs() < 1e-6,
        hdr: matches!(named("color_transfer"), Some("smpte2084" | "arib-std-b67")),
        full_range: s["color_range"] == "pc" || s["pix_fmt"].as_str().is_some_and(|p| p.starts_with("yuvj")),
        audio: list.iter().filter(|s| s["codec_type"] == "audio").map(|s| (s["codec_name"].as_str().unwrap_or("").into(), s["channels"].as_u64().unwrap_or(2))).collect(),
    })
}

/// What to tell a person when part of a file could not be read.
pub fn damage(frames: usize) -> String {
    format!("Part of this video is damaged or missing. Only {frames} frames could be read, so check the result, or use an undamaged copy.")
}

/// One small frame: brightness, then the two color planes, all the same size.
pub struct Frame {
    pub time: f64,
    pub cut: bool,
    pub data: Vec<u8>,
}

/// What FFmpeg said while reading.
#[derive(Default)]
struct Log {
    damaged: bool,
    complaint: bool,
    hevc: bool,
}

pub struct Reader {
    child: Child,
    pipe: BufReader<ChildStdout>,
    times: Receiver<f64>,
    size: usize,
    from: f64,
    log: Option<JoinHandle<Log>>,
    file: PathBuf,
    /// The end asked for, the last frame's time, and the time since the one before.
    to: Option<f64>,
    last: (f64, f64),
    /// Set once every frame was read, if part of the file could not be.
    pub damaged: bool,
    done: bool,
}

impl Reader {
    /// Frames from a time to an end time, neither of which needs to be a frame time.
    pub fn open(file: &Path, (w, h): (usize, usize), from: f64, to: Option<f64>) -> Result<Reader> {
        let from = from.max(0.);
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-nostats", "-loglevel", "level+info", "-threads", "4"]);
        if from > 0. {
            c.args(["-ss", &format!("{from:.6}")]);
        }
        if let Some(to) = to {
            c.args(["-t", &format!("{:.6}", (to - from).max(0.001))]);
        }
        ff::input(&mut c, file);
        // Whole microseconds, because showinfo prints long times with too few digits.
        c.args(["-map", "0:V:0", "-vf", &format!("scale={w}:{h}:flags=area,format=yuv444p,settb=1/1000000,showinfo=checksum=0")]);
        c.args(["-fps_mode", "passthrough", "-f", "rawvideo", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(ff::missing)?;
        let log = BufReader::new(child.stderr.take().unwrap());
        let (send, times) = channel();
        let log = std::thread::spawn(move || {
            let mut found = Log::default();
            for line in log.split(b'\n').map_while(|l| l.ok()) {
                let line = String::from_utf8_lossy(&line);
                // Titles and other text from the file are in this log too, but never at the start of a line.
                if !line.starts_with("[Parsed_showinfo") {
                    found.damaged |= broken(&line);
                    found.complaint |= line.contains("[error]");
                    found.hevc |= line.contains(": Video: hevc");
                    continue;
                }
                let pts = line.split_once(" pts:").and_then(|p| p.1.split_whitespace().next()?.parse::<f64>().ok());
                if pts.is_some_and(|t| send.send(t / 1e6).is_err()) {
                    break;
                }
            }
            found
        });
        let pipe = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
        Ok(Reader { child, pipe, times, size: w * h * 3, from, log: Some(log), file: file.into(), to, last: (from, 0.), damaged: false, done: false })
    }

    pub fn frame(&mut self) -> Result<Option<Frame>> {
        if self.done {
            return Ok(None);
        }
        let mut data = vec![0; self.size];
        if self.pipe.read_exact(&mut data).is_err() {
            self.done = true;
            let log = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default();
            // The way the file ends matters only when it was read that far.
            let to_end = self.to.is_none_or(|to| self.last.0 + self.last.1 * 1.5 < to);
            self.damaged = log.damaged || to_end && match ts::ending(&self.file) {
                ts::Ending::Whole => false,
                ts::Ending::Cut => true,
                // One frame in 184 fits its packets exactly. A cut one also upsets the decoder, but not always an HEVC one.
                ts::Ending::Unsure => log.complaint || log.hevc,
            };
            let ok = self.child.wait().map_err(|e| e.to_string())?.success();
            return if ok { Ok(None) } else { Err("Cannot read every frame of this video".into()) };
        }
        let time = self.times.recv().map_err(|_| "Cannot read the frame times of this video")? + self.from;
        self.last = (time, time - self.last.0);
        Ok(Some(Frame { time, cut: false, data }))
    }
}

/// Whether a line of FFmpeg's log says that part of the file could not be read. A decoder's own
/// complaints are left out, because healthy files cause some when reading starts midway.
fn broken(line: &str) -> bool {
    let file = ["[in#", "[vist#"].iter().any(|w| line.starts_with(w));
    file && (line.contains("[error]") || line.contains("[warning]") && line.contains("corrupt"))
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const THUMB: (usize, usize) = (48, 27);
const AHEAD: usize = 6;
/// Smaller changes than this, in levels, are not a new shot.
const CHANGE: f64 = 8.;

/// A 48 by 27 color picture of a small frame.
fn thumb(data: &[u8], (w, h): (usize, usize)) -> Vec<u8> {
    let plane = w * h;
    let mut out = Vec::with_capacity(THUMB.0 * THUMB.1 * 3);
    for ty in 0..THUMB.1 {
        let (y0, y1) = (ty * h / THUMB.1, ((ty + 1) * h).div_ceil(THUMB.1));
        for tx in 0..THUMB.0 {
            let (x0, x1) = (tx * w / THUMB.0, ((tx + 1) * w).div_ceil(THUMB.0));
            let mean = |p: usize| {
                let sum: u32 = (y0..y1).map(|y| data[p * plane + y * w + x0..p * plane + y * w + x1].iter().map(|v| *v as u32).sum::<u32>()).sum();
                sum as f32 / ((y1 - y0) * (x1 - x0)) as f32
            };
            let (y, u, v) = ((mean(0) - 16.) * 1.164, mean(1) - 128., mean(2) - 128.);
            out.extend([y + 1.6 * v, y - 0.39 * u - 0.81 * v, y + 2.02 * u].map(|c| c.clamp(0., 255.) as u8));
        }
    }
    out
}

fn difference(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u64).sum::<u64>() as f64 / a.len() as f64
}

/// How much of one picture is not in the other, even a little to the side: the middle one of
/// 18 blocks. Something moving in jumps leaves most blocks as they were. A new shot does not.
fn replaced(a: &[u8], b: &[u8]) -> f64 {
    const BLOCK: (usize, usize) = (8, 9);
    // Pans jump further to the side than up or down.
    const REACH: (i64, i64) = (12, 4);
    let mut left: Vec<u64> = Vec::new();
    for by in (0..THUMB.1).step_by(BLOCK.1) {
        for bx in (0..THUMB.0).step_by(BLOCK.0) {
            let off = |dx: i64, dy: i64| {
                let (x, y) = (bx as i64 + dx, by as i64 + dy);
                if x < 0 || y < 0 || x as usize + BLOCK.0 > THUMB.0 || y as usize + BLOCK.1 > THUMB.1 {
                    return u64::MAX;
                }
                (0..BLOCK.1).map(|r| {
                    let (i, j) = (((by + r) * THUMB.0 + bx) * 3, ((y as usize + r) * THUMB.0 + x as usize) * 3);
                    b[i..i + BLOCK.0 * 3].iter().zip(&a[j..j + BLOCK.0 * 3]).map(|(p, q)| p.abs_diff(*q) as u64).sum::<u64>()
                }).sum()
            };
            left.push((-REACH.1..=REACH.1).flat_map(|dy| (-REACH.0..=REACH.0).map(move |dx| (dx, dy))).map(|(dx, dy)| off(dx, dy)).min().unwrap());
        }
    }
    left.sort();
    left[left.len() / 2] as f64 / (BLOCK.0 * BLOCK.1 * 3) as f64
}

/// Frames with hard cuts marked, looking a few frames ahead.
pub struct Shots {
    reader: Reader,
    size: (usize, usize),
    /// Frames waiting, then the pictures and changes around the next one.
    ahead: VecDeque<Frame>,
    thumbs: VecDeque<Vec<u8>>,
    steps: VecDeque<f64>,
    at: usize,
    given: Option<Vec<f64>>,
    last: Option<f64>,
}

impl Shots {
    /// Given cut times replace the detector.
    pub fn new(reader: Reader, size: (usize, usize), given: Option<Vec<f64>>) -> Shots {
        Shots { reader, size, ahead: VecDeque::new(), thumbs: VecDeque::new(), steps: VecDeque::new(), at: 0, given, last: None }
    }

    pub fn frame(&mut self) -> Result<Option<Frame>> {
        while self.ahead.len() <= AHEAD {
            let Some(f) = self.reader.frame()? else { break };
            let t = thumb(&f.data, self.size);
            self.steps.push_back(self.thumbs.back().map_or(0., |p| difference(p, &t)));
            self.thumbs.push_back(t);
            self.ahead.push_back(f);
        }
        let Some(mut frame) = self.ahead.pop_front() else { return Ok(None) };
        frame.cut = match &self.given {
            Some(list) => {
                let next = self.ahead.front().map_or(frame.time + 0.04, |n| n.time);
                let before = self.last.map(|l| (l + frame.time) / 2.);
                before.is_some_and(|b| list.iter().any(|c| *c > b && *c <= (frame.time + next) / 2.))
            }
            None => self.is_cut(self.at),
        };
        self.last = Some(frame.time);
        if self.at == AHEAD + 1 {
            self.thumbs.pop_front();
            self.steps.pop_front();
        } else {
            self.at += 1;
        }
        Ok(Some(frame))
    }

    fn is_cut(&self, i: usize) -> bool {
        let (n, step, t) = (self.thumbs.len(), &self.steps, &self.thumbs);
        if i == 0 || step[i] <= CHANGE {
            return false;
        }
        let most = |skip: &dyn Fn(usize) -> bool| (i.saturating_sub(AHEAD)..(i + AHEAD + 1).min(n)).filter(|j| *j != i && !skip(*j)).map(|j| step[j]).fold(0., f64::max);
        // A flash comes back to the same picture, so it is not a new shot.
        let flash = (1..=4).any(|k| i + k < n && difference(&t[i - 1], &t[i + k]) < step[i] * 0.35)
            || (2..=5).any(|k| i >= k && difference(&t[i - k], &t[i]) < step[i] * 0.35);
        // In a run of quick cuts, the other new shots nearby do not count as movement.
        !flash && (step[i] > 2.5 * most(&|_| false) || self.new_picture(i) && step[i] > 2.5 * most(&|j| self.new_picture(j)))
    }

    /// One sudden change to a different picture, with calmer frames on both sides.
    fn new_picture(&self, i: usize) -> bool {
        let step = |j: usize| self.steps.get(j).copied().unwrap_or(0.);
        i > 0 && step(i) > CHANGE.max(2.5 * step(i - 1).max(step(i + 1))) && replaced(&self.thumbs[i - 1], &self.thumbs[i]) > 0.48 * step(i)
    }

    /// After the last frame: whether part of the file could not be read.
    pub fn damaged(&self) -> bool {
        self.reader.damaged
    }
}
