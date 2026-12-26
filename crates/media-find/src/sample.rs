//! Choose which pictures of a clip are worth remembering: a few per shot, not every frame.
//! One FFmpeg pass hands over small pictures a few times a second. They are grouped into
//! shots, and each stretch of a shot keeps its middle picture unless nothing has changed.
use crate::{ff, index::is_picture, model::SIDE, store::Frame, Result};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
};

/// Small copies used only to compare pictures: 28 by 28.
const SMALL: usize = 28;
/// How sudden a change between two frames must be to start a new shot, out of 100.
const CUT: f64 = 5.;
/// A jerky pan over hard stripes jumps just as much, but keeps doing it. So a change this
/// clear is ignored after three like it within a second, and a softer one after the first.
const CLEAR_CUT: f64 = 9.;
/// Average change per color value, out of 255, between key frames.
const KEY_CUT: f32 = 12.;
/// The same between still pictures: over all of it, and in any one of 49 blocks, so that
/// something small that arrives is noticed.
const STILL: f32 = 2.;
const STILL_BLOCK: f32 = 8.;
/// Pictures held while waiting for the middle of a stretch.
const HELD: usize = 32;
/// Seconds between the pictures that dissolves are looked for in, and the longest stretch searched.
const FINE: f64 = 0.1;
const LOOK_BACK: f64 = 3.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Seconds between the pictures that are compared.
    pub check: f64,
    /// Remember at least one picture for each stretch this long, in seconds.
    pub every: f64,
    /// Decode key frames only. Much faster, and misses whatever falls between them.
    pub quick: bool,
    /// Pass on pictures twice as wide and high, so their quarters can be looked at too.
    pub parts: bool,
}

impl Plan {
    /// Width and height of the pictures passed on.
    pub fn side(&self) -> usize {
        if self.parts { SIDE * 2 } else { SIDE }
    }
}

/// What FFmpeg's log says, in the order of the video.
enum News {
    Cut(f64),
    Picture(u64, f64),
}

struct Seen {
    time: f64,
    number: u64,
    /// Empty when this one is only for finding dissolves.
    picture: Vec<u8>,
    small: Vec<f32>,
    /// Where the shot before ended and this one began.
    cut: Option<(f64, f64)>,
}

/// FFmpeg is stopped however this ends.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn small(picture: &[u8], side: usize) -> Vec<f32> {
    let tile = side / SMALL;
    let mut out = vec![0f32; SMALL * SMALL * 3];
    for (y, row) in picture.chunks_exact(side * 3).enumerate() {
        for (x, pixel) in row.chunks_exact(3).enumerate() {
            let at = (y / tile * SMALL + x / tile) * 3;
            for c in 0..3 {
                out[at + c] += pixel[c] as f32 / (tile * tile) as f32;
            }
        }
    }
    out
}

fn change(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32
}

/// The most changed of 49 blocks.
fn block_change(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0f32; 49];
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let (row, column) = (i / 3 / SMALL, i / 3 % SMALL);
        sums[row / 4 * 7 + column / 4] += (x - y).abs();
    }
    sums.into_iter().fold(0., f32::max) / 48.
}

/// How alike the shapes in two pictures are, whatever their brightness.
fn same_shapes(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (x - ma, y - mb);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab / (aa * bb).sqrt().max(n)
}

/// A dissolve that finished two pictures ago, as the places of the last picture before it and the
/// first one after. Halfway through, every point is a mix of what was there and what is
/// coming. Moving things and moving cameras do not mix that way.
fn dissolve(seen: &VecDeque<Seen>) -> Option<(usize, usize)> {
    let last = seen.len().checked_sub(1)?;
    let after = &seen[last].small;
    let from = (1..=last).rev().find(|i| seen[*i].cut.is_some()).unwrap_or(0);
    if last < from + 6 {
        return None;
    }
    (from..=last - 4).rev().find(|&first| {
        let before = &seen[first].small;
        let whole = change(before, after);
        let length: f32 = before.iter().zip(after).map(|(a, b)| (b - a).powi(2)).sum();
        // How far along from `before` to `after` a picture is, from 0 to 1.
        let along = |s: &Seen| s.small.iter().zip(before.iter().zip(after)).map(|(s, (a, b))| (s - a) * (b - a)).sum::<f32>() / length;
        // Both ends have to be at rest, or this is only part of a longer change.
        if whole < 12. || along(&seen[last - 2]) < 0.94 || first >= from + 2 && along(&seen[first - 2]).abs() > 0.06 {
            return false;
        }
        let (mut old, mut between) = (0f32, 0);
        for s in seen.range(first + 1..last) {
            let part = along(s);
            let off = s.small.iter().zip(before.iter().zip(after)).map(|(s, (a, b))| (s - a - part * (b - a)).abs()).sum::<f32>() / before.len() as f32;
            if off > whole * 0.2 || part < old - 0.05 || part > old + 0.6 {
                return false;
            }
            between += (0.1..0.9).contains(&part) as usize;
            old = part;
        }
        // A light that slowly comes on changes the same way, but the shapes stay.
        between >= 2 && same_shapes(before, after) < 0.9
    }).map(|first| (first, last - 2))
}

/// A percent sign would make FFmpeg read a picture's name as a pattern for many files.
fn input(c: &mut Command, file: &Path) {
    if is_picture(file) && file.to_string_lossy().contains('%') {
        c.args(["-f", "image2", "-pattern_type", "none"]);
    }
    ff::input(c, file);
}

/// The time of every frame, in order, without decoding, and when the last one ends.
/// Nothing when the file does not say: older formats leave times out, and frames before
/// the first complete one are not shown.
fn frame_times(file: &Path) -> Result<Option<(Vec<f64>, f64)>> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "packet=pts_time,duration_time,flags", "-of", "compact=p=0"]);
    ff::input(&mut c, file);
    let mut child = Running(c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?);
    let (mut times, mut end) = (Vec::new(), 0f64);
    for (i, line) in BufReader::new(child.0.stdout.take().unwrap()).lines().map_while(|l| l.ok()).filter(|l| l.contains("flags=")).enumerate() {
        let value = |name: &str| line.split_once(name).and_then(|l| l.1.split('|').next()).unwrap_or("").trim();
        let flags = value("flags=");
        if i == 0 && !flags.contains('K') {
            return Ok(None);
        }
        if flags.contains('D') {
            continue;
        }
        let Ok(time) = value("pts_time=").parse::<f64>() else { return Ok(None) };
        end = end.max(time + value("duration_time=").parse().unwrap_or(0.));
        times.push(time);
    }
    times.sort_by(f64::total_cmp);
    Ok((!times.is_empty()).then_some((times, end)))
}

/// Pass each chosen picture to `keep` and return where they came from, in the same order.
/// Also says so when part of the video is missing.
pub fn clip(file: &Path, plan: &Plan, shots: Option<&[(f64, f64)]>, keep: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<(Vec<Frame>, Option<String>)> {
    let (length, zero) = if is_picture(file) { (0., 0.) } else {
        let probe = ff::probe(file)?;
        (probe.video.ok_or("This file has no picture")?, probe.start)
    };
    let side = plan.side();
    let times = if plan.quick && !is_picture(file) { frame_times(file)? } else { None };
    let quick = times.is_some();
    // Even the shortest known shot must be looked at.
    let shortest = shots.into_iter().flatten().map(|s| s.1 - s.0).fold(f64::MAX, f64::min);
    let check = plan.check.min((shortest / 2.).max(0.04));
    let dissolves = !quick && shots.is_none();
    let step = if dissolves { check.min(FINE) } else { check };

    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-nostats", "-threads", "2"]);
    if quick {
        c.args(["-skip_frame", "nokey"]);
    }
    input(&mut c, file);
    let scale = format!("scale={side}:{side}:flags=bicubic,format=rgb24");
    // Cuts are looked for in color, because FFmpeg compares only brightness in ordinary video.
    let (before, after) = if dissolves { (format!("{scale},scdet=threshold={CUT},"), String::new()) } else { (String::new(), format!(",{scale}")) };
    // The first list numbers every frame. The second says which of them were passed on.
    let filter = format!("showinfo=checksum=0,{before}select='isnan(prev_selected_t)+gte(t-prev_selected_t,{})',showinfo=checksum=0{after}", step - 0.001);
    c.args(["-map", "0:V:0", "-vf", &filter, "-fps_mode", "passthrough", "-f", "rawvideo", "-"]);
    let mut child = Running(c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?);
    let log = BufReader::new(child.0.stderr.take().unwrap());
    let (send, news) = mpsc::channel();
    // Returns when the first decoded frame begins and the last one ends.
    let reader = std::thread::spawn(move || {
        let mut all = VecDeque::new();
        let mut jumps = VecDeque::<(f64, f64)>::new();
        let (mut first, mut last, mut end) = (None, 0f64, 0f64);
        for line in log.split(b'\n').map_while(|l| l.ok()) {
            let line = String::from_utf8_lossy(&line);
            let value = |name: &str| line.split_once(name)?.1.split_whitespace().next();
            let own = |name| value(name).and_then(|v| v.trim_end_matches(',').parse::<f64>().ok());
            if let (Some(score), Some(time)) = (own("lavfi.scd.score:"), own("lavfi.scd.time:")) {
                jumps.retain(|j| time - j.0 <= 1.);
                let alike = jumps.iter().filter(|j| j.1 > score / 2.).count();
                if alike < if score >= CLEAR_CUT { 3 } else { 1 } {
                    let _ = send.send(News::Cut(time));
                }
                jumps.push_back((time, score));
            }
            let (Some(n), Some(pts)) = (value(" n:"), value(" pts:")) else { continue };
            let time = own("pts_time:");
            if line.starts_with("[Parsed_showinfo_0 ") {
                all.push_back((n.parse::<u64>().unwrap_or(0), pts.to_owned()));
                if let Some(time) = time {
                    // Some formats give frames no length, or far too short a one.
                    let gap = first.map_or(0., |_| time - last);
                    first.get_or_insert(time);
                    end = end.max(time + own("duration_time:").filter(|d| *d > 0.003).unwrap_or(gap));
                    last = time;
                }
            } else if let Some(time) = time {
                while let Some((number, own)) = all.pop_front() {
                    if own == pts {
                        let _ = send.send(News::Picture(number, time));
                        break;
                    }
                }
            }
        }
        (first.unwrap_or(0.), end)
    });

    let size = side * side * 3;
    let mut pipe = BufReader::with_capacity(size, child.0.stdout.take().unwrap());
    let mut found = Finder { every: plan.every, frames: vec![], first: 0, window: vec![], apart: 1, passed: 0, cut: None, kept: None, began: 0., keep };
    let mut picture = vec![0u8; size];
    let mut waiting = VecDeque::<Seen>::new();
    let mut checked = f64::MIN;
    let mut shot = 0;
    while pipe.read_exact(&mut picture).is_ok() {
        let mut cut = None;
        let (mut number, time) = loop {
            match news.recv().map_err(|_| "Cannot read this video's frame times")? {
                News::Cut(at) => cut = Some((cut.map_or(at, |c: (f64, f64)| c.0), at)),
                News::Picture(number, time) => break (number, time),
            }
        };
        if let Some((times, _)) = &times {
            let i = times.partition_point(|t| *t - zero < time - 0.0005);
            number = i.min(times.len() - 1) as u64;
        }
        let small = small(&picture, side);
        if let Some(shots) = shots {
            while shot + 1 < shots.len() && time >= shots[shot].1 - 0.001 {
                shot += 1;
                cut = Some((time, time));
            }
        } else if quick && waiting.back().is_some_and(|l| change(&l.small, &small) > KEY_CUT) {
            // Most encoders start a new shot with a key frame.
            cut = Some((time, time));
        }
        let wanted = !dissolves || time - checked >= check - 0.001;
        if wanted {
            checked = time;
        }
        waiting.push_back(Seen { time, number, small, picture: if wanted { picture.clone() } else { vec![] }, cut });
        if dissolves {
            if let Some((before, after)) = dissolve(&waiting) {
                let range = (waiting[before].time, waiting[after].time);
                waiting.range_mut(before + 1..after).for_each(|s| s.picture = vec![]);
                waiting[after].cut = Some(range);
            }
        }
        while waiting.len() > 1 && time - waiting[0].time > if dissolves { LOOK_BACK } else { 0. } {
            found.add(waiting.pop_front().unwrap())?;
        }
    }
    waiting.into_iter().try_for_each(|s| found.add(s))?;
    if !child.0.wait().map_err(|e| e.to_string())?.success() || checked == f64::MIN {
        return Err("This video cannot be read".into());
    }
    let (first, mut end) = reader.join().map_err(|_| "Cannot read this video's frame times")?;
    if let Some((_, last)) = &times {
        end = last - zero;
    }
    found.finish(end)?;
    let mut frames = found.frames;
    if let Some(shots) = shots {
        for f in &mut frames {
            if let Some(s) = shots.iter().find(|s| f.time >= s.0 - 0.001 && f.time < s.1) {
                // A list made from the whole video may go on after a cut-off copy ends.
                (f.start, f.end) = (s.0, if s.1 > end + 0.1 { end } else { s.1 });
            }
        }
    }
    let read = end - first;
    let missing = (length - read > (length * 0.02).max(1.)).then(|| format!("Only {read:.0} of {length:.0} seconds could be read. This file may be damaged or incomplete."));
    Ok((frames, missing))
}

struct Finder<'a> {
    every: f64,
    frames: Vec<Frame>,
    /// Where the current shot begins in `frames`.
    first: usize,
    window: Vec<Seen>,
    /// Long stretches keep only one in `apart` pictures, so memory does not grow.
    apart: usize,
    passed: usize,
    /// A cut that no picture has been seen after.
    cut: Option<(f64, f64)>,
    /// The last picture kept from this shot.
    kept: Option<Vec<f32>>,
    began: f64,
    keep: &'a mut dyn FnMut(&[u8]) -> Result<()>,
}

impl Finder<'_> {
    fn add(&mut self, seen: Seen) -> Result<()> {
        if let Some((end, begin)) = seen.cut {
            self.cut = Some((self.cut.map_or(end, |c| c.0), begin));
        }
        if seen.picture.is_empty() {
            return Ok(());
        }
        // A shot too short to be looked at belongs to neither neighbor.
        if let Some((end, begin)) = self.cut.take() {
            self.close(end)?;
            self.began = begin;
        }
        if self.window.first().is_some_and(|f| seen.time - f.time >= self.every) {
            self.choose()?;
        }
        if self.passed.is_multiple_of(self.apart) {
            self.window.push(seen);
        }
        self.passed += 1;
        if self.window.len() > HELD {
            let mut place = 0;
            self.window.retain(|_| { place += 1; place % 2 == 1 });
            self.apart *= 2;
        }
        Ok(())
    }

    fn choose(&mut self) -> Result<()> {
        (self.apart, self.passed) = (1, 0);
        if self.window.is_empty() {
            return Ok(());
        }
        let middle = self.window.len() / 2;
        let pick = self.window.drain(..).nth(middle).unwrap();
        if self.kept.as_ref().is_some_and(|k| change(k, &pick.small) < STILL && block_change(k, &pick.small) < STILL_BLOCK) {
            return Ok(());
        }
        (self.keep)(&pick.picture)?;
        self.frames.push(Frame { time: pick.time, number: pick.number, start: self.began, end: 0., usual: 0., spread: 0. });
        self.kept = Some(pick.small);
        Ok(())
    }

    fn close(&mut self, end: f64) -> Result<()> {
        self.choose()?;
        for f in &mut self.frames[self.first..] {
            f.end = end;
        }
        self.first = self.frames.len();
        self.kept = None;
        Ok(())
    }

    /// The last shot ends with the video, or with a cut that nothing was seen after.
    fn finish(&mut self, end: f64) -> Result<()> {
        let end = self.cut.map_or(end, |c| c.0);
        self.close(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_stretch_keeps_few_pictures_and_still_finds_its_middle() {
        let mut kept = 0;
        let mut keep = |_: &[u8]| { kept += 1; Ok(()) };
        let mut found = Finder { every: 600., frames: vec![], first: 0, window: vec![], apart: 1, passed: 0, cut: None, kept: None, began: 0., keep: &mut keep };
        for number in 0..15_000 {
            found.add(Seen { time: number as f64 * 0.04, number, picture: vec![0], small: vec![0.; 48], cut: None }).unwrap();
            assert!(found.window.len() <= HELD);
        }
        found.finish(600.).unwrap();
        assert!(found.frames.len() == 1 && (found.frames[0].time - 300.).abs() < 25., "{:?}", found.frames);
        assert_eq!(kept, 1);
    }
}
