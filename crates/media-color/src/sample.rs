//! A few small frames from a shot. Pixels are picked, not averaged, so blown-out light
//! stays recognizable and colors do not blend into each other.
use crate::{color::Rgb, ff, Result};
use serde_json::Value;
use std::{collections::HashMap, path::{Path, PathBuf}, process::Command};

pub const W: usize = 256;
pub const H: usize = 144;

/// Files already looked at, so a long list of shots from one file asks only once.
pub type Seen = std::sync::Mutex<HashMap<PathBuf, Media>>;

/// Times count from the start of the file, which a late picture does not share.
#[derive(Clone, Copy)]
pub struct Media {
    pub first: f64,
    pub end: f64,
    pub still: bool,
    /// Height of a preview that is 960 wide.
    pub tall: usize,
    /// The file's own clock at its start.
    zero: f64,
    /// A picture with a percent sign in its name, which FFmpeg would read as a number pattern.
    literal: bool,
}

fn input(c: &mut Command, file: &Path, literal: bool) {
    if literal {
        c.args(["-f", "image2", "-pattern_type", "none"]);
    }
    ff::input(c, file);
}

fn probe(file: &Path, literal: bool, more: &[&str]) -> Result<Value> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-of", "json"]).args(more);
    input(&mut c, file, literal);
    let out = c.output().map_err(ff::missing)?;
    Ok(serde_json::from_slice(&out.stdout).unwrap_or_default())
}

fn secs(v: &Value) -> Option<f64> {
    v.as_str()?.parse().ok()
}

pub fn open(file: &Path) -> Result<Media> {
    let all = ["-read_intervals", "%+#2", "-show_entries", "format=duration,format_name,start_time:stream=color_transfer,duration,width,height:stream_tags=DURATION:stream_side_data=rotation:packet=pts_time"];
    let odd = if file.to_string_lossy().contains('%') { probe(file, true, &all)? } else { Value::Null };
    let literal = odd["streams"][0]["width"].as_u64().is_some_and(|w| w > 0);
    let v = if literal { odd } else { probe(file, false, &all)? };
    let stream = &v["streams"][0];
    let (Some(mut w @ 1..), Some(mut h @ 1..)) = (stream["width"].as_u64(), stream["height"].as_u64()) else {
        return Err("There is no picture to read in this file".into());
    };
    if matches!(stream["color_transfer"].as_str(), Some("smpte2084" | "arib-std-b67")) {
        return Err("This is an HDR file. Convert it to standard range first, because these corrections are made for standard video.".into());
    }
    if stream["side_data_list"].as_array().is_some_and(|l| l.iter().any(|d| d["rotation"].as_f64().is_some_and(|r| r.abs() % 180. == 90.))) {
        std::mem::swap(&mut w, &mut h);
    }
    let zero = secs(&v["format"]["start_time"]).unwrap_or(0.);
    let packets = v["packets"].as_array().map_or(&[][..], |p| p);
    let first = packets.iter().filter_map(|p| secs(&p["pts_time"])).reduce(f64::min).map_or(0., |t| (t - zero).max(0.));
    // Matroska keeps the time a picture track ends in a tag such as 00:00:05.000000000.
    let tag = || stream["tags"]["DURATION"].as_str()?.split(':').try_fold(0., |t, p| Some(t * 60. + p.parse::<f64>().ok()?));
    let whole = secs(&v["format"]["duration"]).unwrap_or(0.);
    let end = tag().or_else(|| Some(first + secs(&stream["duration"])?).map(|t| if whole > 0. { t.min(whole) } else { t })).unwrap_or(whole);
    let kind = v["format"]["format_name"].as_str().unwrap_or("");
    let still = kind.ends_with("_pipe") || kind == "image2" || end <= first && packets.len() == 1;
    if !still && end <= first {
        return Err("This video does not say how long it is, so a shot in it cannot be found. Save it again as MP4 or MKV first.".into());
    }
    Ok(Media { first, end, still, tall: ((480 * h).div_ceil(w).max(1) * 2) as usize, zero, literal })
}

pub struct Frame {
    pub time: f64,
    pub px: Pixels,
    /// Where reading has to begin to find this frame.
    pub seek: Option<f64>,
}

pub struct Sample {
    pub frames: Vec<Frame>,
    /// Left, top, right and bottom of the picture inside any black bars, in samples.
    pub active: [usize; 4],
}

type Pixels = Vec<[f32; 3]>;

/// Evenly spaced times that are read in one go.
#[derive(Clone, Copy)]
struct Run {
    seek: Option<f64>,
    first: f64,
    gap: f64,
    count: usize,
    /// The time the first frame stands for. A nearby keyframe may be shown for it.
    time: f64,
}

impl Run {
    fn input(&self, c: &mut Command, file: &Path, media: &Media) {
        // Every frame from the keyframe on is wanted, because the last one before a time is on screen at that time.
        if let Some(t) = self.seek {
            c.args(["-noaccurate_seek", "-ss", &format!("{t:.4}")]);
        }
        input(c, file, media.literal);
    }

    /// The frames on screen at each time. The generated magenta input sets the times and shows
    /// through only where the file has no picture yet.
    fn graph(&self, i: usize, filter: &str, size: (usize, usize), flags: &str) -> String {
        let (w, h) = size;
        format!("color=0xFF00FF:s={w}x{h}:r=25,format=gbrp16le,settb=1/1000000,trim=end_frame={n},setpts=({from:.6}+N*{gap:.6})*1000000[t{i}];\
            [{i}:V:0]{filter}scale={w}:{h}:flags={flags},setsar=1,format=rgb48le,format=gbrp16le[v{i}];[t{i}][v{i}]blend=all_opacity=0,trim=end_frame={n},setpts=PTS-STARTPTS",
            n = self.count, from = self.first - self.seek.unwrap_or(0.), gap = self.gap)
    }
}

/// One small frame for every time in every run, from a single FFmpeg process. One input without
/// any picture stops them all, so everything missing has to be asked for again.
fn grab(file: &Path, media: &Media, runs: &[Run], filter: &str) -> Result<Vec<Option<Pixels>>> {
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-nostdin"]);
    let mut graph = String::new();
    for (i, run) in runs.iter().enumerate() {
        c.args(["-threads", if runs.len() == 1 { "2" } else { "1" }]);
        run.input(&mut c, file, media);
        graph += &format!("{}[f{i}];", run.graph(i, filter, (W, H), "neighbor"));
    }
    graph += &(0..runs.len()).map(|i| format!("[f{i}]")).collect::<String>();
    graph += &format!("concat=n={},format=rgb48le[out]", runs.len());
    c.args(["-filter_complex_threads", "1", "-filter_complex", &graph, "-map", "[out]", "-fps_mode", "passthrough", "-f", "rawvideo", "-"]);
    let out = c.output().map_err(ff::missing)?;
    let v = |b: &[u8], i: usize| u16::from_le_bytes([b[i * 2], b[i * 2 + 1]]);
    let mut list: Vec<Option<Pixels>> = out.stdout.chunks_exact(W * H * 6).map(|f| {
        let seen = f.chunks_exact(6).any(|b| [v(b, 0), v(b, 1), v(b, 2)] != [65535, 0, 65535]);
        seen.then(|| f.chunks_exact(6).map(|b| [0, 1, 2].map(|i| v(b, i) as f32 / 65535.)).collect())
    }).collect();
    list.resize(runs.iter().map(|r| r.count).sum(), None);
    Ok(list)
}

/// Times far apart are read from the keyframe before each. Those that share a keyframe are read
/// together, because some recorders write only one for a whole file.
fn plan(file: &Path, media: &Media, start: f64, gap: f64, count: usize) -> Result<Vec<Run>> {
    let at = |i: usize| start + gap * (i as f64 + 0.5);
    let run = |i: usize, count: usize| Run { seek: Some(at(i)), first: at(i), gap, count, time: at(i) };
    if media.still {
        return Ok(vec![Run { seek: None, first: 0., gap: 1., count: 1, time: 0. }]);
    }
    if gap < 2. || count == 1 {
        return Ok(vec![run(0, count)]);
    }
    let list: Vec<String> = (0..count).map(|i| format!("{:.4}%+#1", at(i) + media.zero)).collect();
    let v = probe(file, media.literal, &["-read_intervals", &list.join(","), "-show_entries", "packet=pts_time,dts_time,flags"])?;
    let none = vec![];
    let found = v["packets"].as_array().unwrap_or(&none);
    // Formats without an index can land between keyframes. Then nothing is known.
    let key = |i: usize| {
        let p = found.get(i).filter(|_| found.len() == count)?;
        let t = secs(&p["pts_time"]).or(secs(&p["dts_time"]))? - media.zero;
        (p["flags"].as_str()?.starts_with('K') && t <= at(i) + 0.001).then_some(t)
    };
    let mut runs = Vec::new();
    let mut i = 0;
    while i < count {
        let k = key(i);
        let n = (i..count).take_while(|j| *j == i || k.is_some() && key(*j) == k).count();
        let mut r = run(i, n);
        // In a long shot the keyframe itself will do, which saves nearly all decoding.
        if let Some(k) = k.filter(|k| gap > 12. && n == 1 && *k >= start) {
            (r.seek, r.first) = (Some(k + 0.001), k + 0.001);
        }
        runs.push(r);
        i += n;
    }
    Ok(runs)
}

/// `count` frames spread over a shot. A region is left, top, width and height from 0 to 1.
pub fn take(file: &Path, media: &Media, start: f64, end: f64, count: usize, region: Option<[f64; 4]>) -> Result<Sample> {
    let filter = region.map_or(String::new(), |[x, y, w, h]| {
        let side = |full: &str, part: f64| format!("min({full}\\,max(4\\,{full}*{part:.5}))");
        format!("crop=w={}:h={}:x=min(iw*{x:.5}\\,iw-ow):y=min(ih*{y:.5}\\,ih-oh),", side("iw", w), side("ih", h))
    });
    let mut runs = plan(file, media, start, (end - start) / count as f64, count)?;
    let mut frames: Vec<Frame> = Vec::new();
    // Some formats seek past the wanted time. Then begin earlier, and at last from the very start.
    for back in [0., 15., f64::MAX] {
        for run in runs.iter_mut() {
            run.seek = run.seek.map(|t| t - back).filter(|t| back == 0. || *t > 0.);
        }
        let mut missed = Vec::new();
        // Two processes side by side, a few files each, so that 4K does not fill the memory.
        for part in runs.chunks(8) {
            let filter = &filter;
            let got = std::thread::scope(|s| {
                let list: Vec<_> = part.chunks(part.len().div_ceil(2)).map(|r| s.spawn(move || grab(file, media, r, filter))).collect();
                list.into_iter().map(|w| w.join().unwrap()).collect::<Result<Vec<_>>>()
            })?;
            let mut got = got.into_iter().flatten();
            for run in part {
                let list: Vec<_> = got.by_ref().take(run.count).collect();
                if run.seek.is_some() && back < 99. && list.iter().any(Option::is_none) {
                    missed.push(*run);
                    continue;
                }
                frames.extend(list.into_iter().enumerate().filter_map(|(i, px)| Some(Frame { time: run.time + run.gap * i as f64, px: px?, seek: run.seek })));
            }
        }
        runs = missed;
    }
    frames.sort_by(|a, b| a.time.total_cmp(&b.time));
    if frames.is_empty() {
        return Err("No picture could be read from this part of the file".into());
    }
    // Fades and black gaps say nothing about the shot.
    let lit = |f: &Frame| f.px.iter().filter(|p| p.iter().any(|v| *v > 0.08)).count() > W * H / 200;
    if frames.iter().any(lit) {
        frames.retain(lit);
    } else {
        return Err("This part of the video is black, so there is nothing to measure".into());
    }
    let active = if region.is_some() { [0, 0, W, H] } else { inside(&frames) };
    Ok(Sample { frames, active })
}

/// One frame of a sample, for a picture of it later without keeping its pixels.
#[derive(Clone, Copy)]
pub struct Moment(Run);

impl Moment {
    /// Set FFmpeg up to read this frame 960 wide, and name the filters that show it.
    pub fn show(&self, c: &mut Command, file: &Path, media: &Media) -> String {
        self.0.input(c, file, media);
        self.0.graph(0, "", (960, media.tall), "bicubic")
    }
}

/// A bar is flat, black and there in every frame, which even a dark night picture is not.
fn inside(frames: &[Frame]) -> [usize; 4] {
    let flat = |line: &dyn Fn(usize) -> usize, n: usize| {
        frames.iter().all(|f| {
            let v = (0..n).map(|i| { let p = f.px[line(i)]; p[0].max(p[1]).max(p[2]) });
            let (mut low, mut high, mut over) = (1f32, 0f32, 0);
            for x in v {
                (low, high) = (low.min(x), high.max(x));
                over += (x > 0.075) as usize;
            }
            over == 0 && high - low < 0.02
        })
    };
    let row = |y: usize| flat(&move |x| y * W + x, W);
    let (mut top, mut bottom) = ((0..H).take_while(|y| row(*y)).count(), H - (0..H).rev().take_while(|y| row(*y)).count());
    if bottom < top + H / 5 {
        (top, bottom) = (0, H);
    }
    let column = |x: usize| flat(&move |i| (top + i) * W + x, bottom - top);
    let (mut left, mut right) = ((0..W).take_while(|x| column(*x)).count(), W - (0..W).rev().take_while(|x| column(*x)).count());
    if right < left + W / 5 {
        (left, right) = (0, W);
    }
    // The line where a bar meets the picture can hold a little of both.
    let inset = |v: usize, edge: usize, by: isize| if v == edge { v } else { v.saturating_add_signed(by) };
    [inset(left, 0, 1), inset(top, 0, 1), inset(right, W, -1), inset(bottom, H, -1)]
}

pub fn wide(p: [f32; 3]) -> Rgb {
    p.map(|v| v as f64)
}

impl Sample {
    pub fn middle(&self) -> Moment {
        let f = &self.frames[self.frames.len() / 2];
        Moment(Run { seek: f.seek, first: f.time, gap: 1., count: 1, time: f.time })
    }

    /// Every picked color inside the bars, with its place.
    pub fn of(&self, frame: usize) -> impl Iterator<Item = (usize, usize, Rgb)> + '_ {
        let [l, t, r, b] = self.active;
        (t..b).flat_map(move |y| (l..r).map(move |x| (x - l, y - t, wide(self.frames[frame].px[y * W + x]))))
    }

    /// At most about `most` colors, spread evenly over all frames.
    pub fn colors(&self, most: usize) -> Vec<Rgb> {
        let all = self.frames.len() * (self.active[2] - self.active[0]) * (self.active[3] - self.active[1]);
        let step = (all / most.max(1)).max(1) | 1;
        (0..self.frames.len()).flat_map(|f| self.of(f)).step_by(step).map(|p| p.2).collect()
    }

    pub fn has_bars(&self) -> bool {
        self.active != [0, 0, W, H]
    }

    /// Bars as shares of the picture: left, top, right, bottom.
    pub fn bars(&self) -> [f64; 4] {
        let [l, t, r, b] = self.active;
        [l as f64 / W as f64, t as f64 / H as f64, 1. - r as f64 / W as f64, 1. - b as f64 / H as f64]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decoding from one keyframe again for every sample would take longer and longer.
    #[test]
    fn samples_that_share_a_keyframe_are_read_together() {
        let d = tempfile::tempdir().unwrap();
        for (group, near, most) in [("100000", 60, 1), ("50", 60, 60), ("50", 5, 5)] {
            let f = d.path().join(format!("{group}-{near}.mp4"));
            let made = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x64:r=5:d=150", "-c:v", "libx264", "-preset", "ultrafast", "-sc_threshold", "0", "-g", group]).arg(&f).status().unwrap();
            assert!(made.success());
            let m = open(&f).unwrap();
            let runs = plan(&f, &m, 0., m.end / near as f64, near).unwrap();
            assert_eq!(runs.iter().map(|r| r.count).sum::<usize>(), near);
            assert!(runs.len() <= most && (most == 1 || runs.len() > 4), "{group}: {}", runs.len());
        }
    }
}
