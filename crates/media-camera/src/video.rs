//! A video's real shape, and its pictures as small gray planes.
use crate::Result;
use media_core::ff;
use serde_json::Value;
use std::{
    io::{BufReader, Read},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    thread::JoinHandle,
};

#[derive(Clone, Debug)]
pub struct Info {
    /// Size as shown, after any phone rotation.
    pub w: usize,
    pub h: usize,
    /// Pictures per second, as the fraction FFmpeg accepts.
    pub rate: (u32, u32),
    pub uneven: bool,
    pub turned: bool,
    pub duration: f64,
    /// Width of one pixel over its height.
    pub pixel: f64,
}
impl Info {
    pub fn fps(&self) -> f64 {
        self.rate.0 as f64 / self.rate.1 as f64
    }
    /// Width when shown with square pixels.
    pub fn wide(&self) -> f64 {
        self.w as f64 * self.pixel
    }
    /// The same shape with this many pixels on the long side, never larger than the original.
    pub fn small(&self, long: f64) -> (usize, usize) {
        let k = (long / self.wide().max(self.h as f64)).min(1.);
        let even = |v: f64| ((v * k / 4.).round() as usize * 4).max(48);
        (even(self.wide()), even(self.h as f64))
    }
}

fn fraction(text: &str) -> Option<(u32, u32)> {
    let (a, b) = text.split_once(['/', ':'])?;
    let v = (a.parse().ok()?, b.parse().ok()?);
    (v.0 > 0 && v.1 > 0).then_some(v)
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
    let s = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("This file has no video")?;
    let text = |k: &str| s[k].as_str().unwrap_or("");
    let secs = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    // Matroska keeps a stream's own length in a tag such as 00:00:05.000000000.
    let tag = |v: &Value| v.as_str()?.split(':').try_fold(0., |t, p| Some(t * 60. + p.parse::<f64>().ok()?));
    let duration = secs(&s["duration"]).or(tag(&s["tags"]["DURATION"])).or(secs(&v["format"]["duration"])).unwrap_or(0.);
    let turned = s["side_data_list"]
        .as_array()
        .and_then(|l| l.iter().find_map(|d| d["rotation"].as_f64()))
        .is_some_and(|r| (r.abs() - 90.).abs() < 1. || (r.abs() - 270.).abs() < 1.);
    let (mut w, mut h) = (s["width"].as_u64().unwrap_or(0) as usize, s["height"].as_u64().unwrap_or(0) as usize);
    if w < 160 || h < 160 {
        return Err("This video is too small to track. It needs at least 160 pixels each way.".into());
    }
    let mut pixel = fraction(text("sample_aspect_ratio")).map_or(1., |p| p.0 as f64 / p.1 as f64);
    if turned {
        (w, h) = (h, w);
        pixel = 1. / pixel;
    }
    let value = |r: (u32, u32)| r.0 as f64 / r.1 as f64;
    let (stated, average) = (fraction(text("r_frame_rate")), fraction(text("avg_frame_rate")));
    // An average above the stated rate cannot be true. Some AVI files claim 600.
    let uneven = matches!((stated, average), (Some(r), Some(a)) if value(r) / value(a) > 1.004);
    // Phones vary their frame rate a little. Use the nearest usual rate to the average.
    let usual = [(24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1), (48, 1), (50, 1), (60000, 1001), (60, 1), (120, 1), (240, 1)];
    let near = |a: (u32, u32)| {
        let off = |u: &(u32, u32)| (value(*u) / value(a) - 1.).abs();
        usual.into_iter().min_by(|x, y| off(x).total_cmp(&off(y))).filter(|u| off(u) < 0.03).unwrap_or(a)
    };
    let rate = match (stated, average) {
        (Some(r), _) if !uneven => r,
        (_, Some(a)) => near(a),
        _ => return Err("The frame rate of this video cannot be read".into()),
    };
    if !(1. ..=1000.).contains(&value(rate)) {
        return Err("The frame rate of this video cannot be used".into());
    }
    Ok(Info { w, h, rate, uneven, turned, pixel, duration })
}

/// Files with an index of their pictures. In others, such as transport streams, a jump
/// can land on a later picture without saying so.
fn indexed(file: &Path) -> bool {
    let mut head = [0; 8];
    let read = std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)).is_ok();
    read && (head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) || [b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip"].iter().any(|k| head[4..] == **k))
}

/// Longer than the usual distance between two pictures that decoding can begin at.
const LEAD: f64 = 30.;

/// Open a file so that the first picture out is number `first`, at an even rate.
/// Returns the start of the filter list.
fn open(c: &mut Command, file: &Path, info: &Info, first: usize) -> String {
    let rate = format!("fps={}/{}", info.rate.0, info.rate.1);
    if first == 0 {
        ff::input(c, file);
        return rate;
    }
    let time = first as f64 / info.fps();
    if indexed(file) {
        // A quarter picture early, so rounding never picks a neighbor.
        c.args(["-ss", &format!("{:.6}", time - 0.25 / info.fps())]);
        ff::input(c, file);
        return rate;
    }
    // Jump to well before the picture, then count by the file's own clock.
    if time > LEAD {
        c.args(["-noaccurate_seek", "-ss", &format!("{:.6}", time - LEAD)]);
    }
    c.args(["-copyts", "-start_at_zero"]);
    ff::input(c, file);
    format!("{rate}:start_time={time:.6},setpts=PTS-STARTPTS")
}

pub struct Reader {
    child: Child,
    pipe: BufReader<ChildStdout>,
    log: Option<JoinHandle<String>>,
}

/// Pictures at an even rate, from picture number `first`.
pub fn frames(file: &Path, info: &Info, first: usize, size: (usize, usize), format: &str) -> Result<Reader> {
    let n = crate::threads().min(4).to_string();
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-filter_threads", &n, "-threads", &n]);
    let from = open(&mut c, file, info, first);
    let filter = format!("{from},scale={}:{}:flags=area", size.0, size.1);
    c.args(["-map", "0:V:0", "-an", "-sn", "-vf", &filter, "-pix_fmt", format, "-f", "rawvideo", "-"]);
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(ff::missing)?;
    // Keep reading what FFmpeg says, so its pipe never fills.
    let mut err = child.stderr.take().unwrap();
    let log = std::thread::spawn(move || {
        let (mut kept, mut buffer) = (Vec::new(), [0u8; 4096]);
        while let Ok(n @ 1..) = err.read(&mut buffer) {
            kept.extend_from_slice(&buffer[..n]);
            if kept.len() > 8192 {
                kept.drain(..kept.len() - 4096);
            }
        }
        String::from_utf8_lossy(&kept).trim().to_owned()
    });
    let pipe = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
    Ok(Reader { child, pipe, log: Some(log) })
}

impl Reader {
    /// Fill `frame`. False at the end of the video.
    pub fn next(&mut self, frame: &mut [u8]) -> Result<bool> {
        if self.pipe.read_exact(frame).is_ok() {
            return Ok(true);
        }
        let ok = self.child.wait().is_ok_and(|s| s.success());
        let said = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default();
        if ok {
            Ok(false)
        } else {
            Err(format!("This video cannot be read to the end. {}", said.lines().last().unwrap_or("")).trim_end().into())
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Save this part of the video as a lens that keeps lines straight would have seen it.
pub fn flatten(file: &Path, info: &Info, first: usize, frames: usize, bend: f64, to: &Path) -> Result<()> {
    // FFmpeg wants the way back, from the flat picture to the bent one, with the half
    // diagonal as one. Fit its two numbers to the exact answer.
    let (wide, tall) = (info.wide(), info.h as f64);
    let edge = (wide.hypot(tall) / wide.max(tall)).powi(2);
    let (mut a, mut b, mut c, mut d, mut e) = (0., 0., 0., 0., 0.);
    for i in 1..=200 {
        let flat = i as f64 / 200.;
        let mut bent = flat;
        for _ in 0..50 {
            bent = flat / (1. + bend * edge * bent * bent);
        }
        let (x, y, want) = (flat.powi(3), flat.powi(5), bent - flat);
        (a, b, c, d, e) = (a + x * x, b + x * y, c + y * y, d + x * want, e + y * want);
    }
    let det = a * c - b * b;
    let (k1, k2) = ((d * c - b * e) / det, (a * e - b * d) / det);
    // Pixels are squared first, because the bend is round.
    let (w, h) = ((wide / 2.).round() as usize * 2, info.h / 2 * 2);
    ff::ffmpeg(|c| {
        let from = open(c, file, info, first);
        let filter = format!("{from},scale={w}:{h}:flags=bicubic,setsar=1,lenscorrection=k1={k1:.8}:k2={k2:.8}:i=bilinear,format=yuv420p");
        c.args(["-map", "0:V:0", "-an", "-sn", "-vf", &filter, "-frames:v", &frames.to_string()]);
        c.args(["-c:v", "libx264", "-preset", "fast", "-crf", "14", "-movflags", "+faststart"]).arg(to);
    })
    .map(|_| ())
}
