//! Works out which source clips a finished video was cut from.
//!
//! 1. Every source is reduced to small frames twelve times a second.
//! 2. Moments of the finished video are searched for in all of them, and the cheapest set
//!    of clips that explains the whole video is chosen. A cut inside one source shows up
//!    as a jump in its position, so jump cuts are found as well as changes of picture.
//! 3. Each clip is decoded again at full rate to settle the exact frame and cut.
//! 4. A clip is only called a match if what moves in the shot also moves in the source, and
//!    no other source or position fits as well.
mod check;
mod otio;
mod search;
mod small;

use crate::{local_path, media_file, number, ocr::Reader, only, read, round, text::boxed, video, video::Info, Result};
use check::*;
use search::{hits, parallel, slope, Line, Pool, Set, STEP};
use serde_json::{json, Value};
use small::*;
use std::{io::Write, path::{Path, PathBuf}, sync::Arc};

const KINDS: [&str; 16] = ["mp4", "mov", "mkv", "mxf", "avi", "webm", "m4v", "mts", "m2ts", "ts", "mpg", "mpeg", "wmv", "flv", "ogv", "3gp"];
/// Above this a picture is not the same shot.
const TOO_DIFFERENT: f64 = 0.42;
/// Movement smaller than this is lost in compression noise.
const STILL: f64 = 1.2;
/// Below this, compression noise is a large part of what moves.
const QUIET: f64 = 4.;

/// How closely movement must follow the source. The best place in a wrong take can reach
/// 0.9 by luck and the lowest true source measured was 0.92, so `doubt` checks the close calls.
/// Noise lowers a true score when little moves.
fn needed(size: f64) -> f64 {
    0.9 * size / (size * size + 2.2).sqrt()
}
/// The search holds a small copy of every finished moment in memory, so there is a limit.
const LONGEST: usize = 220_000;
/// A shot is told apart by how it moves from picture to picture. At one picture a second two shots
/// from different clips came back as one sure match. From two on nothing was wrong, so this
/// leaves room.
const SLOWEST: f64 = 4.;

fn too_long(fps: f64) -> String {
    format!("This video has more than {LONGEST} frames, which is the limit. At its {} frames a second that is {:.0} minutes. Split it first",
        round(fps), LONGEST as f64 / fps / 60.)
}

/// The clips named one by one, or the folder they are in.
pub fn footage(config: &Value) -> Result<(Vec<PathBuf>, Option<PathBuf>)> {
    match &config["sources"] {
        Value::Array(all) if !all.is_empty() => Ok((all.iter().map(media_file).collect::<Result<_>>()?, None)),
        Value::String(_) => {
            let root = local_path(&config["sources"])?;
            if root.is_dir() { Ok((Vec::new(), Some(root))) } else { Err("Select the folder that holds the source clips".into()) }
        }
        _ => Err("Select a folder of source clips, or a list of files".into()),
    }
}

/// The clips to search, and what had to be left out.
pub fn sources(config: &Value, reference: &Path) -> Result<(Vec<PathBuf>, Vec<Value>)> {
    let (mut list, folder) = footage(config)?;
    let mut skipped = Vec::new();
    if let Some(root) = folder {
        let mut folders = vec![(root, 0)];
        while let Some((folder, depth)) = folders.pop() {
            let mut skip = |path: &Path, reason: &str| skipped.push(json!({ "file": path.to_string_lossy(), "reason": reason }));
            let entries = match std::fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(e) if depth == 0 => return Err(format!("Cannot open {}: {e}", folder.display())),
                Err(_) => {
                    skip(&folder, "This folder could not be opened");
                    continue;
                }
            };
            for entry in entries.flatten() {
                // Links are not followed, so a folder can never lead back to itself.
                let Ok(kind) = entry.file_type() else { continue };
                let path = entry.path();
                if kind.is_dir() {
                    if depth < 6 { folders.push((path, depth + 1)) } else { skip(&path, "This folder is too deep inside the others") }
                } else if kind.is_file() && path.extension().is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k))) {
                    // The result is text, so a damaged name could not be given back.
                    if path.to_str().is_some() { list.push(path) } else { skip(&path, "The name of this file is damaged. Rename it first") }
                }
            }
        }
        if list.is_empty() {
            return Err("There are no video files in that folder".into());
        }
    }
    let own = std::fs::canonicalize(reference).ok();
    list.retain(|f| std::fs::canonicalize(f).ok() != own);
    list.sort();
    list.dedup();
    if list.is_empty() {
        return Err("The finished video is the only file there. Add the source clips".into());
    }
    Ok((list, skipped))
}

/// The picture inside any black bars, checked on frames across the whole video.
fn bars(info: &Info) -> Result<Crop> {
    const N: (usize, usize) = (320, 180);
    let whole = Crop::WHOLE;
    let brightest = |from: f64, length: Option<f64>, extra: &str| -> Result<Vec<u8>> {
        let mut most = vec![0u8; N.0 * N.1];
        let ask = video::Ask { from, length, filter: format!("{extra}{}", whole.filter(info, N.0, N.1)), format: "gray", bytes: N.0 * N.1 };
        video::frames(info, ask, |_, f| {
            most.iter_mut().zip(f).for_each(|(m, x)| *m = (*m).max(*x));
            Ok(length.is_none())
        })?;
        Ok(most)
    };
    // Starting FFmpeg costs more than reading a short video through once.
    let parts = if info.duration < 90. { vec![brightest(0., None, "fps=2,")] } else {
        parallel(16, |i| brightest(info.duration * (i as f64 + 0.5) / 16., Some(2. / info.fps), ""))
    };
    let mut most = vec![0u8; N.0 * N.1];
    for part in parts {
        most.iter_mut().zip(part?).for_each(|(m, x)| *m = (*m).max(x));
    }
    // A few bright specks are noise, not picture.
    let lit = |line: &mut dyn Iterator<Item = u8>| line.filter(|x| *x > 28).count() > 2;
    let rows: Vec<bool> = (0..N.1).map(|y| lit(&mut most[y * N.0..(y + 1) * N.0].iter().copied())).collect();
    let cols: Vec<bool> = (0..N.0).map(|x| lit(&mut (0..N.1).map(|y| most[y * N.0 + x]))).collect();
    let side = |v: &[bool]| -> (f64, f64) {
        let (a, b) = (v.iter().position(|x| *x).unwrap_or(0), v.iter().rposition(|x| *x).unwrap_or(v.len() - 1) + 1);
        // One line at the edge is usually blur from scaling.
        let (a, b) = (if a < 3 { 0 } else { a + 1 }, if v.len() - b < 3 { v.len() } else { b - 1 });
        (a as f64 / v.len() as f64, b.saturating_sub(a) as f64 / v.len() as f64)
    };
    let ((x, w), (y, h)) = (side(&cols), side(&rows));
    Ok(if w > 0.2 && h > 0.2 { Crop { x, y, w, h, flip: false } } else { whole })
}

/// A dark sky or stage can look just like a bar. Compare the finished video with the sources both
/// ways and keep what fits. Real bars are often even, so also try that.
fn framing(info: &Info, bars: Crop, infos: &[Info], thumbs: &[Vec<u8>]) -> Result<Crop> {
    if bars == Crop::WHOLE {
        return Ok(bars);
    }
    let (x, y) = (bars.x.min(1. - bars.x - bars.w), bars.y.min(1. - bars.y - bars.h));
    let even = Crop { x, y, w: 1. - 2. * x, h: 1. - 2. * y, flip: false };
    let mut tries = vec![bars, even, Crop::WHOLE];
    tries.dedup();
    const LOOKS: usize = 24;
    let mut best = (f32::MIN, bars);
    for crop in tries {
        let shape = info.width as f64 * crop.w / (info.height as f64 * crop.h);
        let set = Set::new(thumbs, infos.iter().map(|i| Crop::fill(i.width as f64 / i.height as f64, shape)).collect());
        let moments: Vec<Result<Bank>> = parallel(LOOKS, |i| {
            let mut bank = Bank::default();
            let ask = video::Ask {
                from: info.duration * (i as f64 + 0.5) / LOOKS as f64, length: Some(2. / info.fps),
                filter: crop.filter(info, DW, DH), format: "gray", bytes: DW * DH,
            };
            video::frames(info, ask, |_, f| {
                bank.push(&f.iter().map(|x| *x as f32).collect::<Vec<_>>());
                Ok(false)
            })?;
            Ok(bank)
        });
        let (mut sum, mut count) = (0., 0);
        for bank in moments {
            let bank = bank?;
            if bank.len() > 0 && bank.scale[0] > 0. {
                sum += set.banks.iter().flat_map(|b| (0..b.len()).map(|j| bank.like(0, b, j))).fold(0f32, f32::max);
                count += 1;
            }
        }
        let score = sum / count.max(1) as f32;
        // The bars win unless something else is clearly better.
        if score > best.0 + 0.02 {
            best = (score, crop);
        }
    }
    Ok(best.1)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Matched,
    Ambiguous,
    Unmatched,
    Black,
}

struct Shot {
    /// Finished frames, the last one not included.
    from: usize,
    to: usize,
    state: State,
    line: Option<Line>,
    track: Track,
    error: f64,
    motion: Motion,
    slack: i64,
    confidence: f64,
    others: Vec<(Line, f64)>,
    why: Option<String>,
}

impl Shot {
    fn plain(from: usize, to: usize, state: State) -> Self {
        Self {
            from, to, state, line: None, track: Track::default(), error: 1., motion: Motion { agreement: 0., size: 0., seen: 0. },
            slack: 0, confidence: 0., others: Vec::new(), why: None,
        }
    }
    fn placed(&self) -> bool {
        matches!(self.state, State::Matched | State::Ambiguous)
    }
}

struct Join {
    frame: usize,
    kind: &'static str,
    start: f64,
    end: f64,
    /// How many frames the cut could move without a clear change, or unknown.
    loose: Option<usize>,
}

struct Work {
    fin: Track,
    fps: f64,
    /// Search copies on the steady grid.
    grid: Bank,
    infos: Vec<Info>,
    /// How much each finished frame differs from the one before.
    steps: Vec<f64>,
    /// Which finished frames show nothing at all.
    blanks: Vec<bool>,
}

impl Work {
    /// When a finished frame begins. The frame after the last one begins at the end.
    fn time(&self, frame: usize) -> f64 {
        let times = &self.fin.times;
        times.get(frame).copied().unwrap_or(times[times.len() - 1] + 1. / self.fps)
    }
    /// A sudden change of picture, against steady movement on both sides.
    fn jump(&self, i: usize, least: f64) -> bool {
        self.stands_out(i, least, 2.5)
    }
    fn stands_out(&self, i: usize, least: f64, times: f64) -> bool {
        let near = (1..=3).flat_map(|k| [i.wrapping_sub(k), i + k]).filter_map(|k| self.steps.get(k)).copied().fold(0., f64::max);
        i > 0 && i < self.steps.len() && self.steps[i] > least && self.steps[i] > times * near
    }

    fn step(&self, frame: usize) -> usize {
        ((self.fin.times[frame.min(self.fin.times.len() - 1)] * GRID).ceil() as usize).min(self.grid.len() - 1)
    }
    fn frame(&self, step: usize) -> usize {
        self.fin.times.partition_point(|t| *t < step as f64 / GRID - 1e-6)
    }
    fn blank(&self, i: usize) -> bool {
        self.blanks[i]
    }

    /// Source frames at full rate around a stretch of the finished video. Long stretches
    /// only need their ends.
    fn load(&self, line: &Line, from: f64, to: f64, pad: f64) -> Result<Track> {
        let info = &self.infos[line.source];
        let ends = if to - from > 16. { vec![(from - pad, from + 6.), (to - 6., to + pad)] } else { vec![(from - pad, to + pad)] };
        let mut spans: Vec<(f64, f64)> = ends.into_iter().map(|(a, b)| {
            let (a, b) = (line.source_time(a), line.source_time(b));
            (a.min(b) - 0.45, a.max(b) + 0.45)
        }).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        if spans.len() == 2 && spans[0].1 >= spans[1].0 {
            spans = vec![(spans[0].0, spans[0].1.max(spans[1].1))];
        }
        let mut track = Track::default();
        for (a, b) in spans.into_iter().filter(|s| s.1 > 0. && s.0 < info.duration) {
            let part = Track::load(info, line.crop, a, b)?;
            track.append(part);
        }
        Ok(track)
    }

    fn usable(&self, line: &Line, track: &Track, i: usize) -> bool {
        !self.blank(i) && track.near(line.source_time(self.fin.times[i]), 0.8 / self.infos[line.source].fps).is_some()
    }
}

/// Nothing but one flat brightness.
fn empty(frame: &[u8]) -> bool {
    let m = frame.iter().map(|x| *x as f64).sum::<f64>() / FINE as f64;
    frame.iter().map(|x| (*x as f64 - m).abs()).sum::<f64>() / (FINE as f64) < 1.5
}

/// Settle the exact position of one shot and decide whether it is really the source.
fn settle(work: &Work, set: &Set, from: usize, to: usize, mut line: Line) -> Result<Shot> {
    let (fin, fps) = (&work.fin, work.infos[line.source].fps);
    let (start, end) = (fin.times[from], fin.times[to - 1]);
    let edge = (0.3 * work.fps) as usize;
    if line.crop.w.min(line.crop.h) < 0.97 && line.crop != set.crops[line.source] {
        let list: Vec<usize> = (from..to).filter(|i| !work.blank(*i)).collect();
        let some: Vec<usize> = (1..5).filter_map(|k| list.get(list.len() * k / 5).copied()).collect();
        // Position and framing depend on each other, so settle them in turn.
        for _ in 0..2 {
            line.crop = frame_up(fin, &some, &line, &work.infos[line.source])?;
            let track = work.load(&line, start, end, 0.)?;
            line = slide(fin, &sample(from, to, edge, |i| work.usable(&line, &track, i)), line, &track, fps, 0.35).line;
        }
    }
    let track = work.load(&line, start, end, 1.7)?;
    let pick = |line: &Line| sample(from, to, edge, |i| work.usable(line, &track, i));
    let frames = pick(&line);
    if frames.is_empty() {
        return Ok(Shot::plain(from, to, State::Unmatched));
    }
    let mut fit = slide(fin, &frames, line, &track, fps, 0.35);
    // Compare the two ends: a small drift means the speed is not quite what it seemed.
    if frames.len() >= 8 && end - start > if line.speed == 1. { 5. } else { 0.8 } {
        let (a, b) = frames.split_at(frames.len() / 2);
        let (first, last) = (slide(fin, a, line, &track, fps, 0.35), slide(fin, b, line, &track, fps, 0.35));
        let middle = |f: &[usize]| f.iter().map(|i| fin.times[*i]).sum::<f64>() / f.len() as f64;
        let drift = last.line.at - first.line.at;
        if first.slack + last.slack == 0 && drift.abs() > 1.2 / fps {
            let speed = line.speed + drift / (middle(b) - middle(a));
            let tilted = Line { speed, at: first.line.source_time(middle(a)) - speed * middle(a), ..line };
            let new = slide(fin, &frames, tilted, &track, fps, 0.35);
            if distinct(&new.errors, &fit.errors) {
                fit = new;
            }
        }
    }
    if fit.line.speed != 1. {
        // Prefer normal speed, then a speed people choose, when the pictures cannot tell.
        let middle = (start + end) / 2.;
        let mut tries = vec![tidy(fit.line.speed)];
        if (0.75..1.34).contains(&fit.line.speed) {
            tries.insert(0, 1.);
        }
        for speed in tries {
            let snapped = Line { speed, at: fit.line.source_time(middle) - speed * middle, ..fit.line };
            let new = slide(fin, &frames, snapped, &track, fps, 0.35);
            if !distinct(&fit.errors, &new.errors) {
                fit = new;
                break;
            }
        }
    }
    let fit = steady(fin, &frames, fit, &track, fps);
    let line = fit.line;
    let mut moved = motion(fin, &frames, &line, &track, fps, &[]);
    if line.speed != 0. && moved.seen < 0.2 * STILL && moved.size >= STILL {
        // The source moves and the finished video does not: look for one held frame.
        let middle = [frames[frames.len() / 2]];
        let held = track.times.iter().map(|&at| {
            let line = Line { speed: 0., at, ..line };
            (mean(&errors(fin, &middle, &line, &track, fps)), line)
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, held)) = held.filter(|h| h.0 <= mean(&fit.errors)) {
            return settle(work, set, from, to, held);
        }
    }
    if moved.size >= STILL && moved.agreement < needed(moved.size) {
        // A title can hide most of what moves. Judge by the rest, and more strictly.
        let hidden = hidden(&covered(work, &line, &track, &frames, true));
        let share = hidden.iter().filter(|h| **h).count() as f64 / FINE as f64;
        if share > 0. && share < 0.3 {
            let rest = motion(fin, &frames, &line, &track, fps, &hidden);
            if rest.agreement >= 0.97 && rest.size.min(rest.seen) >= 2. * STILL {
                moved = rest;
            }
        }
    }
    let error = mean(&fit.errors);
    let info = &work.infos[line.source];
    let still = moved.size < STILL;
    let mut shot = Shot { line: Some(line), error, slack: fit.slack, ..Shot::plain(from, to, State::Matched) };
    if error > TOO_DIFFERENT {
        shot.state = State::Unmatched;
        shot.why = Some(format!("Nothing in the folder looks like this. The closest was {}", video::name(&info.file)));
    } else if (still && moved.seen > 1.5 * STILL) || (!still && moved.agreement < needed(moved.size)) {
        shot.state = State::Unmatched;
        let name = video::name(&info.file);
        shot.why = Some(if moved.size.max(moved.seen) < QUIET {
            format!("The setting matches {name}, but too little moves here to tell which take this is")
        } else {
            format!("The setting matches {name} but the movement does not. This is probably another take that is not in the folder")
        });
    }
    if shot.state == State::Matched {
        rivals(work, set, &mut shot, &frames, &track)?;
    }
    let sure = (1. - error / (2. * TOO_DIFFERENT)).clamp(0., 1.);
    shot.confidence = match shot.state {
        State::Unmatched => 0.,
        State::Ambiguous => sure.min(1. / (shot.others.len() + 1) as f64),
        _ if still => sure.min(0.7),
        _ => (sure * 0.5 + 0.5).min(moved.agreement.clamp(0., 1.)),
    };
    if still && shot.placed() && shot.why.is_none() {
        shot.why = Some("Nothing moves here, so the exact source frame cannot be known".into());
    }
    (shot.motion, shot.track) = (moved, track);
    Ok(shot)
}

/// The frame where a shot stops following its source, when one part follows it and another does
/// not. A hidden cut in a quiet scene does this while the average over the shot still looks good.
fn uneven(work: &Work, shot: &Shot) -> Option<usize> {
    let line = shot.line?;
    let fps = work.infos[line.source].fps;
    let long = ((work.fps * 0.7) as usize).max(16);
    if shot.state != State::Matched || shot.motion.size < STILL || shot.to - shot.from < long * 3 / 2 {
        return None;
    }
    let all: Vec<usize> = (shot.from..shot.to).filter(|i| work.usable(&line, &shot.track, *i)).collect();
    let strays = all.windows(long).step_by(long / 3).any(|part| {
        let m = motion(&work.fin, part, &line, &shot.track, fps, &[]);
        // In a quiet shot even small movement that does not follow the source tells takes apart.
        m.size.max(m.seen) >= if quiet(shot) { 0.8 * STILL } else { 2. * STILL } && m.agreement < 0.6
    });
    if !strays || all.len() < 20 {
        return None;
    }
    // The split that leaves the steadiest picture difference on each side.
    let e = errors(&work.fin, &all, &line, &shot.track, fps);
    let total: f64 = e.iter().sum();
    let (mut sum, mut best) = (0., (0., 0));
    for k in 1..e.len() {
        sum += e[k - 1];
        let (a, b) = (k as f64, (e.len() - k) as f64);
        let gain = sum * sum / a + (total - sum) * (total - sum) / b;
        if k >= 8 && e.len() - k >= 8 && gain > best.0 {
            best = (gain, k);
        }
    }
    Some(all[best.1])
}

/// Too little moves for the average over the shot to prove that all of it is one take.
fn quiet(shot: &Shot) -> bool {
    shot.motion.size < 2. * QUIET
}

/// Split an uneven shot when only one of its parts holds up alone. Each part of a quiet shot looks
/// for its own place, and what still does not follow its source is not claimed.
fn part(work: &Work, set: &Set, shot: Shot, depth: usize) -> Result<Vec<Shot>> {
    let (Some(k), Some(line)) = (uneven(work, &shot), shot.line) else { return Ok(vec![shot]) };
    let quiet = quiet(&shot);
    let refuse = |mut shot: Shot| {
        shot.state = State::Unmatched;
        shot.confidence = 0.;
        shot.others.clear();
        shot.why = Some(format!("The setting matches {}, but part of the movement does not, and too little moves to tell which take this is", video::name(&work.infos[line.source].file)));
        Ok(vec![shot])
    };
    if depth == 0 {
        return if quiet { refuse(shot) } else { Ok(vec![shot]) };
    }
    let place = |from: usize, to: usize| settle(work, set, from, to, if quiet && line.speed == 1. { nearest(work, set, from, to, line) } else { line });
    let (a, b) = (place(shot.from, k)?, place(k, shot.to)?);
    if a.placed() && b.placed() {
        if !quiet {
            return Ok(vec![shot]);
        }
        // The same place again explains nothing.
        if a.line.zip(b.line).is_some_and(|(x, y)| x.source == y.source && (x.source_time(0.) - y.source_time(0.)).abs() < 1.5 / work.fps) {
            return refuse(shot);
        }
    }
    let mut parts = part(work, set, a, depth - 1)?;
    parts.extend(part(work, set, b, depth - 1)?);
    Ok(parts)
}

/// A wrong take can follow the movement fairly well by luck, but then its picture is much further
/// off than the sure shots of the same film, which share its compression and most of its grade.
/// The less moves, the more luck can do, so a quiet shot must also look nearly as good as those.
fn doubt(work: &Work, shots: &mut [Shot]) {
    let mut sure: Vec<f64> = shots.iter().filter(|s| s.state == State::Matched && s.motion.agreement >= 0.97 && s.motion.size >= QUIET).map(|s| s.error).collect();
    if sure.len() < 2 {
        return;
    }
    sure.sort_by(f64::total_cmp);
    let usual = sure[sure.len() / 2];
    for shot in shots.iter_mut().filter(|s| s.placed() && s.motion.size >= STILL && s.motion.agreement < 0.93 && s.error > if quiet(s) { 1.3 } else { 2. } * usual) {
        let name = shot.line.map_or(String::new(), |l| video::name(&work.infos[l.source].file));
        shot.state = State::Unmatched;
        shot.confidence = 0.;
        shot.others.clear();
        shot.why = Some(format!("{name} is close, but fits much worse than the other shots in this video. This is probably another take that is not in the folder"));
    }
}

/// Look for any other source, or another place in the same one, that fits as well.
fn rivals(work: &Work, set: &Set, shot: &mut Shot, frames: &[usize], track: &Track) -> Result<()> {
    let Some(line) = shot.line else { return Ok(()) };
    let mut steps: Vec<usize> = spread(frames, 6).into_iter().map(|i| work.step(i)).collect();
    steps.dedup();
    let cost = |l: &Line| {
        let all: Vec<f32> = steps.iter().filter_map(|s| set.cost(&work.grid, l, *s)).collect();
        if all.len() < steps.len() { 1. } else { all.iter().sum::<f32>() / all.len() as f32 }
    };
    // Judge by the framing this set holds, not by a crop found later.
    let own = cost(&Line { crop: set.crops[line.source], ..line });
    let first = steps[0] as f64 / GRID;
    let mut close: Vec<(f32, Line)> = parallel(set.banks.len(), |source| {
        let mut best = (f32::MAX, line);
        for frame in 0..set.banks[source].len() {
            let at = frame as f64 / GRID - line.speed * first;
            if source == line.source && (at - line.at).abs() < 0.5 {
                continue;
            }
            let other = Line { source, crop: set.crops[source], at, ..line };
            let c = cost(&other);
            if c < best.0 {
                best = (c, other);
            }
        }
        best
    });
    close.retain(|c| c.0 < own + 0.06);
    close.sort_by(|a, b| a.0.total_cmp(&b.0));
    close.truncate(3);
    // Compare where the shot moves most, because that is where takes differ.
    let busy = (work.step(shot.from)..work.step(shot.to - 1)).map(|s| {
        (s.saturating_sub(12).max(work.step(shot.from))..(s + 12).min(work.step(shot.to - 1))).map(|k| 1. - work.grid.like(k, &work.grid, k + 1)).sum::<f32>()
    });
    let busy = busy.enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |b| b.0) + work.step(shot.from);
    let (low, high) = (busy as f64 / GRID - 1.5, busy as f64 / GRID + 1.5);
    let near: Vec<usize> = (shot.from..shot.to).filter(|i| (low..=high).contains(&work.fin.times[*i]) && work.usable(&line, track, *i)).collect();
    let near = if near.len() < 4 { frames.to_vec() } else { spread(&near, 40) };
    let mine = errors(&work.fin, &near, &line, track, work.infos[line.source].fps);
    for (_, mut other) in close {
        other.crop = if other.source == line.source { line.crop } else { other.crop };
        let fps = work.infos[other.source].fps;
        let (a, b) = (work.fin.times[near[0]], work.fin.times[near[near.len() - 1]]);
        let theirs = work.load(&other, a, b, 0.)?;
        let fit = slide(&work.fin, &near, other, &theirs, fps, 0.35);
        if !distinct(&mine, &fit.errors) {
            shot.others.push((fit.line, mean(&fit.errors)));
        }
    }
    if !shot.others.is_empty() {
        shot.state = State::Ambiguous;
        let same = shot.others.iter().all(|o| o.0.source == line.source);
        shot.why = Some(if same { "This picture appears more than once in the same source" } else { "More than one source fits equally well" }.into());
    }
    Ok(())
}

/// Grid steps from, to, and the line that explains them, if any.
type Run = (usize, usize, Option<Line>);

/// Choose the clips for the whole video, before any exact work. Also returns every place found
/// with a changed framing, as step, line and score, in case the first choice fails.
fn choose(work: &Work, set: &Set, thumbs: &[Vec<u8>], shape: f64) -> (Vec<Run>, Vec<(usize, Line, f32)>) {
    let steps: Vec<usize> = (0..work.grid.len()).step_by(STEP).collect();
    let found = hits(&work.grid, set, &steps);
    let mut pool = Pool::default();
    for h in &found {
        let line = Line { source: h.source, crop: set.crops[h.source], speed: 1., at: (h.frame as f64 - h.step as f64) / GRID };
        pool.add(&work.grid, set, line, h.step);
    }
    let mut runs = pool.path(work.grid.len());
    // Between two changes of picture, one line at normal speed should explain everything well.
    // Where it does not, the speed may have been changed.
    let mut parts: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    for step in 1..=work.grid.len() {
        if step < work.grid.len() && work.grid.like(step - 1, &work.grid, step) >= 0.35 {
            continue;
        }
        let inside: Vec<_> = runs.iter().filter(|r| r.0 < step && r.1 > from).collect();
        let good = |r: &Run| r.2.is_some_and(|l| {
            let (a, b) = (r.0.max(from), r.1.min(step));
            (a..b).map(|s| set.cost(&work.grid, &l, s).unwrap_or(1.)).sum::<f32>() < 0.04 * (b - a) as f32
        });
        if step - from >= 12 && !(inside.len() == 1 && good(inside[0])) {
            parts.push((from, step));
            // One part may hold several speeds, so look at pieces of it too.
            if step - from > 36 {
                parts.extend((from..step - 12).step_by(12).map(|s| (s, (s + 24).min(step))));
            }
        }
        from = step;
    }
    for line in parallel(parts.len(), |i| slope(&found, &set.crops, parts[i].0, parts[i].1).map(|l| (l, (parts[i].0 + parts[i].1) / 2))).into_iter().flatten() {
        pool.add(&work.grid, set, line.0, line.1);
    }
    runs = pool.path(work.grid.len());
    // What is unexplained, or explained poorly, may be punched in, reframed or mirrored.
    let poor = |r: &&Run| r.2.is_none_or(|l| {
        (r.0..r.1).map(|s| set.cost(&work.grid, &l, s).unwrap_or(1.)).sum::<f32>() > 0.12 * (r.1 - r.0) as f32
    });
    let lost: Vec<(usize, usize)> = runs.iter().filter(poor).filter(|r| r.1 - r.0 >= 6).map(|r| (r.0, r.1)).collect();
    let mut framed = Vec::new();
    let steps: Vec<usize> = lost.iter().flat_map(|r| (r.0..r.1).step_by(STEP)).filter(|s| work.grid.scale[*s] > 0.).collect();
    if !steps.is_empty() {
        let mut ways: Vec<(f64, f64, f64, bool)> = [1.12, 1.25, 1.4, 1.6, 1.85].iter().map(|z| (*z, 0., 0., false)).collect();
        ways.push((1., 0., 0., true));
        ways.extend([(1.3, 0., -0.1, false), (1.5, 0., -0.14, false)]);
        if work.infos.iter().any(|i| Crop::fill(i.width as f64 / i.height as f64, shape).w < 0.9) {
            ways.extend([-0.3, -0.2, -0.1, 0.1, 0.2, 0.3].map(|x| (1., x, 0., false)));
        }
        for (z, x, y, flip) in ways {
            let crops = set.crops.iter().map(|c| Crop { flip, ..c.zoom(z, x, y) }).collect();
            let other = Set::new(thumbs, crops);
            for h in hits(&work.grid, &other, &steps).into_iter().filter(|h| h.score > 0.45) {
                let line = Line { source: h.source, crop: other.crops[h.source], speed: 1., at: (h.frame as f64 - h.step as f64) / GRID };
                if !h.single {
                    framed.push((h.step, line, h.score));
                }
                if h.score < 0.6 {
                    continue;
                }
                pool.add(&work.grid, &other, line, h.step);
            }
        }
        runs = pool.path(work.grid.len());
    }
    // Two neighbors that one line explains just as well were never two shots.
    let mut kept: Vec<Run> = Vec::new();
    for run in runs {
        if let (Some(last), Some(new)) = (kept.last_mut(), run.2) {
            if let Some(old) = last.2.filter(|o| o.source == new.source && o.crop == new.crop && o.crop == set.crops[o.source]) {
                let over = |line: &Line, a: usize, b: usize| {
                    let all: Option<Vec<f32>> = (a..b).map(|s| set.cost(&work.grid, line, s)).collect();
                    all.map_or(1., |v| v.iter().sum::<f32>() / v.len() as f32)
                };
                if over(&old, run.0, run.1) < over(&new, run.0, run.1) + 0.006 {
                    last.1 = run.1;
                    continue;
                }
                if over(&new, last.0, last.1) < over(&old, last.0, last.1) + 0.006 {
                    (last.1, last.2) = (run.1, Some(new));
                    continue;
                }
            }
        }
        kept.push(run);
    }
    (kept, framed)
}

/// A rough framing can fit the wrong moment a little better than the right one. Give the best
/// few other places a full check and keep the one that proves itself.
fn reframe(work: &Work, set: &Set, thumbs: &[Vec<u8>], framed: &[(usize, Line, f32)], from: usize, to: usize) -> Result<Option<Shot>> {
    let (a, b) = (work.step(from), work.step(to - 1));
    let mut places: Vec<(Line, f32)> = Vec::new();
    for (_, line, score) in framed.iter().filter(|f| (a..=b).contains(&f.0)) {
        match places.iter_mut().find(|p| p.0.source == line.source && p.0.crop == line.crop && (p.0.at - line.at).abs() < 1.5 / GRID) {
            Some(p) => p.1 += score,
            None => places.push((*line, *score)),
        }
    }
    places.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut tries: Vec<Line> = Vec::new();
    for (line, _) in places {
        if tries.len() < 12 && tries.iter().all(|t| t.source != line.source || t.crop.flip != line.crop.flip || (t.at - line.at).abs() > 0.3) {
            tries.push(line);
        }
    }
    // Rank them with the small copies in memory, which costs almost nothing.
    let list: Vec<usize> = (from..to).filter(|i| !work.blank(*i)).collect();
    let mut ranked: Vec<(f64, Line)> = parallel(tries.len(), |i| {
        let line = tries[i];
        let stills: Vec<(usize, &[u8])> = spread(&list, 5).into_iter().filter_map(|k| {
            let at = (line.source_time(work.fin.times[k]) * GRID).round();
            Some((k, thumbs[line.source].chunks_exact(THUMB).nth((at >= 0.).then_some(at as usize)?)?))
        }).collect();
        if stills.len() < 3 {
            return (1., line);
        }
        let (crop, error) = fit_crop(&work.fin, &stills, (TW, TH), line.crop);
        (error, Line { crop, ..line })
    });
    ranked.retain(|r| r.0 < TOO_DIFFERENT);
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, line) in ranked.into_iter().take(2) {
        let shot = settle(work, set, from, to, line)?;
        if shot.placed() {
            return Ok(Some(shot));
        }
    }
    Ok(None)
}

/// Cuts between takes of one quiet setup barely change the picture, so the search can run
/// straight across them. Split at every small jump, choose each piece again on its own, and
/// join the pieces that turn out to carry on. A jump may also be a key frame, which is harmless.
fn recut(work: &Work, set: &Set, runs: Vec<(usize, usize, Line)>) -> Vec<(usize, usize, Line)> {
    let plain = |r: &(usize, usize, Line)| r.2.crop == set.crops[r.2.source] && r.2.speed != 0.;
    let mut points: Vec<usize> = Vec::new();
    let mut pieces: Vec<(usize, usize, Line)> = Vec::new();
    let mut i = 0;
    while i < runs.len() {
        // A stretch of runs that touch.
        let mut j = i + 1;
        while j < runs.len() && runs[j].0 <= runs[j - 1].1 && plain(&runs[j]) && plain(&runs[i]) {
            j += 1;
        }
        let (from, to) = (runs[i].0, runs[j - 1].1);
        points.clear();
        if plain(&runs[i]) {
            points.extend((from + 4..to.saturating_sub(4)).filter(|k| work.stands_out(*k, 0.006, 1.8)));
        }
        for r in &runs[i + 1..j] {
            // A boundary the picture does not show, close to a jump that it does, was a poor guess.
            let step = work.step(r.0).max(1);
            let hidden = work.grid.like(step - 1, &work.grid, step) > 0.9;
            if !points.iter().any(|p| p.abs_diff(r.0) <= if hidden { (work.fps * 0.5) as usize } else { 2 }) {
                points.push(r.0);
            }
        }
        points.sort_unstable();
        points.dedup_by(|b, a| *b - *a < 4);
        points.insert(0, from);
        points.push(to);
        for w in points.windows(2) {
            let over = |r: &&(usize, usize, Line)| r.1.min(w[1]).saturating_sub(r.0.max(w[0]));
            let Some(run) = runs[i..j].iter().max_by_key(over) else { continue };
            let whole = run.0.abs_diff(w[0]) <= 3 && run.1.abs_diff(w[1]) <= 3;
            let line = if whole { run.2 } else { nearest(work, set, w[0], w[1], run.2) };
            match pieces.last_mut() {
                Some(last) if last.1 == w[0] && last.2.source == line.source && last.2.crop == line.crop
                    && last.2.speed == line.speed && (last.2.at - line.at).abs() < 1.5 / GRID => last.1 = w[1],
                _ => pieces.push((w[0], w[1], line)),
            }
        }
        i = j;
    }
    pieces
}

/// The place in any source that fits one piece best, keeping the current one when it is as good.
fn nearest(work: &Work, set: &Set, from: usize, to: usize, line: Line) -> Line {
    let mut steps: Vec<usize> = spread(&(from + 1..to - 1).collect::<Vec<_>>(), 16).into_iter().map(|i| work.step(i)).collect();
    steps.dedup();
    let cost = |l: &Line| steps.iter().map(|s| set.cost(&work.grid, l, *s).unwrap_or(1.)).sum::<f32>() / steps.len() as f32;
    let best = parallel(set.banks.len(), |source| {
        (0..set.banks[source].len()).map(|frame| {
            let l = Line { source, crop: set.crops[source], at: (frame as f64 - line.speed * steps[0] as f64) / GRID, ..line };
            (cost(&l), l)
        }).min_by(|a, b| a.0.total_cmp(&b.0))
    });
    let best = best.into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0));
    best.filter(|b| b.0 < cost(&line) - 0.0005).map_or(line, |b| b.1)
}

/// Put exact cuts between shots, and tell cuts, dissolves and fades apart.
fn edges(work: &Work, shots: Vec<Shot>) -> (Vec<Shot>, Vec<Join>) {
    let total = work.fin.times.len();
    let near = (0.6 * work.fps).ceil() as usize;
    let fps = |s: &Shot| s.line.map_or(work.fps, |l| work.infos[l.source].fps);
    let fit = |s: &Shot, a: usize, b: usize| -> Vec<f64> {
        s.line.map_or(Vec::new(), |l| errors(&work.fin, &(a..b).collect::<Vec<_>>(), &l, &s.track, fps(s)))
    };
    let mut placed: Vec<Shot> = shots.into_iter().filter(Shot::placed).collect();
    let mut joins = Vec::new();
    // Each shot alone first: where does it stop fitting?
    for shot in &mut placed {
        let half = (shot.from + shot.to) / 2;
        for start in [true, false] {
            let edge = if start { shot.from } else { shot.to };
            if start && edge == 0 || !start && edge == total {
                continue;
            }
            let (a, b) = if start { (edge.saturating_sub(near), (edge + near).min(half)) } else { (edge.saturating_sub(near).max(half), (edge + near).min(total)) };
            let e = fit(shot, a, b);
            let worst = e.iter().copied().fold(0., f64::max);
            // Frames well inside the shot show how much the fit varies. A neighbor from another
            // take of the same quiet setup is only a little worse than that.
            let mut inside = if start { e[e.len() / 2..].to_vec() } else { e[..e.len() / 2].to_vec() };
            inside.sort_by(f64::total_cmp);
            let limit = match inside[..] {
                [.., most] if inside.len() >= 6 => {
                    let usual = inside[inside.len() / 2];
                    (usual + (3. * (most - usual)).max(0.1 * usual + 0.003)).min((shot.error + worst) / 2.)
                }
                _ if worst < shot.error * 1.5 + 0.05 => continue,
                _ => (shot.error + worst) / 2.,
            };
            if worst <= limit {
                continue;
            }
            let none = vec![limit; e.len()];
            let mut k = if start { cut(&none, &e) } else { cut(&e, &none) };
            // Another take can fit fairly well for a few frames. If the picture jumps close
            // by, and the frames up to the jump fit worse than usual, the jump is the cut.
            let poor = |x: &[f64]| x.iter().all(|e| *e > shot.error * 1.25 + 0.005);
            let inner = (0..e.len()).filter(|j| work.jump(a + j, 0.03))
                .filter(|j| if start { *j > k && poor(&e[k..*j]) } else { *j < k && poor(&e[*j..k]) });
            if let Some(j) = inner.min_by_key(|j| j.abs_diff(k)) {
                k = j;
            }
            if start { shot.from = a + k } else { shot.to = a + k }
        }
    }
    placed.retain(|s| s.to > s.from + 1);
    // A short stretch nobody claimed belongs to the shot beside it when every frame fits.
    for i in 0..placed.len() {
        let fits = |a: usize, b: usize| b > a && b - a <= near && (a..b).all(|k| !work.blank(k)) && {
            let e = fit(&placed[i], a, b);
            e.len() == b - a && e.iter().all(|e| *e < placed[i].error * 1.5 + 0.02)
        };
        let (from, to) = (placed[i].from, placed[i].to);
        let low = if i == 0 { 0 } else { placed[i - 1].to };
        let high = placed.get(i + 1).map_or(total, |s| s.from);
        let before = fits(low, from) && !(low + 1..=from).any(|k| work.jump(k, 0.05));
        let after = fits(to, high) && !(to..high).any(|k| work.jump(k, 0.05));
        if before {
            placed[i].from = low;
        }
        if after {
            placed[i].to = high;
        }
    }
    let mut i = 0;
    while i + 1 < placed.len() {
        let (left, right) = placed.split_at_mut(i + 1);
        let (a, b) = (&mut left[i], &mut right[0]);
        i += 1;
        let gap = b.from as i64 - a.to as i64;
        if gap as f64 > 3. * work.fps {
            continue;
        }
        let (low, high) = (a.to.min(b.from).saturating_sub(near).max((a.from + a.to) / 2), (a.to.max(b.from) + near).min((b.from + b.to) / 2));
        if low >= high {
            continue;
        }
        if let Some((start, end)) = dissolve(work, a, b, low, high) {
            let middle = work.fin.times.partition_point(|t| *t < (start + end) / 2.).clamp(low, high);
            (a.to, b.from) = (middle, middle);
            joins.push(Join { frame: middle, kind: "dissolve", start, end, loose: None });
        } else if gap as f64 <= 0.35 * work.fps {
            let (before, after) = (fit(a, low, high), fit(b, low, high));
            let k = cut(&before, &after);
            (a.to, b.from) = (low + k, low + k);
            let time = work.fin.times[(low + k).min(total - 1)];
            joins.push(Join { frame: low + k, kind: "cut", start: time, end: time, loose: Some(loose(&before, &after, k)) });
        }
    }
    // Fades: the shot's own contrast climbs from nothing or sinks to it.
    for shot in &mut placed {
        let Some(line) = shot.line else { continue };
        let rate = fps(shot);
        let gains = |a: usize, b: usize| -> Vec<(usize, f64)> {
            (a..b).filter_map(|i| {
                let j = shot.track.near(line.source_time(work.fin.times[i]), 0.8 / rate)?;
                Some((i, gain(&work.fin.raw(i), &shot.track.raw(j)).0))
            }).collect()
        };
        let mut usual: Vec<f64> = sample(shot.from, shot.to, near, |_| true).into_iter().flat_map(|i| gains(i, i + 1)).map(|g| g.1).collect();
        usual.sort_by(f64::total_cmp);
        let Some(full) = usual.get(usual.len() * 3 / 4).copied().filter(|g| *g > 0.05) else { continue };
        let reach = (2. * work.fps) as usize;
        let half = (shot.from + shot.to) / 2;
        for start in [true, false] {
            let (a, b) = if start { (shot.from.saturating_sub(reach), (shot.from + reach).min(half)) } else { (shot.to.saturating_sub(reach).max(half), (shot.to + reach).min(total)) };
            let part: Vec<(usize, f64)> = gains(a, b).into_iter().map(|(i, g)| (i, g / full)).collect();
            let ramp: Vec<(f64, f64)> = part.iter().filter(|p| p.1 > 0.1 && p.1 < 0.9).map(|p| (work.fin.times[p.0], p.1)).collect();
            let dark = part.iter().filter(|p| p.1 <= 0.1 && work.blank(p.0)).count();
            if ramp.len() < 4 || dark == 0 {
                continue;
            }
            let Some((zero, one)) = trend(&ramp) else { continue };
            if start != (zero < one) || (one - zero).abs() > 4. {
                continue;
            }
            let at = |t: f64| work.fin.times.partition_point(|x| *x < t - 1e-6);
            if start {
                shot.from = at(zero).min(half);
                joins.push(Join { frame: shot.from, kind: "fade in", start: zero.max(0.), end: one, loose: None });
            } else {
                shot.to = at(zero).clamp(half + 1, total);
                joins.push(Join { frame: shot.to, kind: "fade out", start: one, end: zero, loose: None });
            }
        }
    }
    (placed, joins)
}

/// Fit a straight line and return when it crosses 0 and 1.
fn trend(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let n = points.len() as f64;
    let (mt, mv) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let slope = points.iter().map(|p| (p.0 - mt) * (p.1 - mv)).sum::<f64>() / points.iter().map(|p| (p.0 - mt).powi(2)).sum::<f64>().max(1e-12);
    (slope.abs() > 0.2).then(|| (mt - mv / slope, mt + (1. - mv) / slope))
}

fn dissolve(work: &Work, a: &Shot, b: &Shot, low: usize, high: usize) -> Option<(f64, f64)> {
    let (la, lb) = (a.line?, b.line?);
    let (fa, fb) = (work.infos[la.source].fps, work.infos[lb.source].fps);
    let usual = |s: &Shot, l: Line, f: f64| {
        let mut g: Vec<f64> = sample(s.from, s.to, (0.6 * work.fps) as usize, |_| true).into_iter()
            .filter_map(|i| Some(gain(&work.fin.raw(i), &s.track.raw(s.track.near(l.source_time(work.fin.times[i]), 0.8 / f)?)).0)).collect();
        g.sort_by(f64::total_cmp);
        g.get(g.len() / 2).copied().filter(|g| *g > 0.05)
    };
    let (ga, gb) = (usual(a, la, fa)?, usual(b, lb, fb)?);
    let mut mixed = Vec::new();
    for i in low..high {
        let t = work.fin.times[i];
        let (Some(x), Some(y)) = (a.track.near(la.source_time(t), 0.8 / fa), b.track.near(lb.source_time(t), 0.8 / fb)) else { continue };
        let (p, q, left) = blend(&work.fin.raw(i), &a.track.raw(x), &b.track.raw(y));
        let (p, q) = (p / ga, q / gb);
        if p > 0.06 && q > 0.06 && left < 0.6 && (0.5..1.6).contains(&(p + q)) {
            mixed.push((t, q / (p + q)));
        }
    }
    let (zero, one) = trend(&mixed).filter(|_| mixed.len() >= 4)?;
    // The mix must rise steadily and fill most of the time it claims.
    let held = mixed.iter().filter(|m| m.0 >= zero && m.0 <= one).count() as f64;
    let off = mixed.iter().map(|m| (m.1 - (m.0 - zero) / (one - zero)).abs()).sum::<f64>() / mixed.len() as f64;
    (one > zero && one - zero < 4. && held > (one - zero) * work.fps * 0.6 && off < 0.12).then_some((zero, one))
}

/// Fill what no source explains, split where the picture jumps.
fn fill(work: &Work, placed: Vec<Shot>, refused: Vec<Shot>) -> Vec<Shot> {
    let total = work.fin.times.len();
    let mut all: Vec<Shot> = Vec::new();
    let gap = |a: usize, b: usize, all: &mut Vec<Shot>| {
        let mut from = a;
        for i in a + 1..=b {
            let turn = i < b && work.blank(i) != work.blank(i - 1);
            let jump = i < b && work.jump(i, 0.05) && !work.blank(i) && !work.blank(i - 1);
            if i == b || turn || jump {
                let black = (from..i).all(|k| work.blank(k));
                let mut shot = Shot::plain(from, i, if black { State::Black } else { State::Unmatched });
                let over = |s: &&Shot| s.to.min(i).saturating_sub(s.from.max(from));
                let near = refused.iter().map(|s| over(&s)).sum::<usize>() * 2 > i - from;
                if let Some(old) = refused.iter().max_by_key(over).filter(|_| near && !black) {
                    (shot.why, shot.line) = (old.why.clone(), old.line);
                }
                if shot.why.is_none() {
                    shot.why = Some(if black { "The picture is blank here" } else { "Nothing in the folder looks like this" }.into());
                }
                all.push(shot);
                from = i;
            }
        }
    };
    let mut at = 0;
    for shot in placed {
        if shot.from > at {
            gap(at, shot.from, &mut all);
        }
        at = shot.to;
        all.push(shot);
    }
    if at < total {
        gap(at, total, &mut all);
    }
    all
}

/// Marked pixels and a small margin, because scaling and compression soften the edge of a title.
fn hidden(on: &[bool]) -> Vec<bool> {
    (0..FINE).map(|p| {
        let (x, y) = (p % W, p / W);
        (y.saturating_sub(2)..=(y + 2).min(H - 1)).any(|y| on[y * W + x.saturating_sub(2)..=y * W + (x + 2).min(W - 1)].contains(&true))
    }).collect()
}

/// Pixels that differ from the source through most of the shot, and if asked, only those that
/// also change much less than the source does, as under a title or its see-through box.
fn covered(work: &Work, line: &Line, track: &Track, frames: &[usize], fixed: bool) -> Vec<bool> {
    let fps = work.infos[line.source].fps;
    let mut hot = vec![0usize; FINE];
    let mut range = vec![[(255u8, 0u8); 2]; FINE];
    for &i in frames {
        let Some(j) = track.near(line.source_time(work.fin.times[i]), 0.8 / fps) else { continue };
        let (fin, source) = (work.fin.raw(i), track.raw(j));
        let want = curve(&fin, &source);
        for (k, (f, s)) in fin.iter().zip(source.iter()).enumerate() {
            hot[k] += ((*f as f64 - want[*s as usize]).abs() > 22.) as usize;
            for (r, v) in range[k].iter_mut().zip([*f, *s]) {
                *r = (r.0.min(v), r.1.max(v));
            }
        }
    }
    let calm = |r: &[(u8, u8); 2]| (r[0].1 - r[0].0) as f64 <= 12. + 0.5 * (r[1].1 - r[1].0) as f64;
    hot.iter().zip(&range).map(|(h, r)| *h * 10 >= frames.len() * 6 && *h > 0 && (!fixed || calm(r))).collect()
}

/// Parts of the picture that differ from the source all through the shot: titles and logos.
fn overlays(work: &Work, shot: &Shot) -> Vec<[f64; 4]> {
    let Some(line) = shot.line else { return Vec::new() };
    let frames = sample(shot.from, shot.to, 2, |i| work.usable(&line, &shot.track, i));
    let mut on = covered(work, &line, &shot.track, &frames, false);
    let mut found = Vec::new();
    for start in 0..FINE {
        if !on[start] {
            continue;
        }
        let (mut stack, mut count, mut b) = (vec![start], 0, [W, H, 0, 0]);
        on[start] = false;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % W, p / W);
            count += 1;
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            // Letters leave gaps, so reach a little way across them.
            for ny in y.saturating_sub(1)..=(y + 1).min(H - 1) {
                for nx in x.saturating_sub(3)..=(x + 3).min(W - 1) {
                    let n = ny * W + nx;
                    if std::mem::take(&mut on[n]) {
                        stack.push(n);
                    }
                }
            }
        }
        if count >= 5 && (b[2] - b[0]) * (b[3] - b[1]) < FINE * 6 / 10 {
            let (x, y) = (b[0] as f64 / W as f64, b[1] as f64 / H as f64);
            found.push([x, y, (b[2] + 1) as f64 / W as f64 - x, (b[3] + 1) as f64 / H as f64 - y]);
        }
    }
    found
}

/// Read a title on the finished frame, in the area where it differs from the source.
fn title(reader: &Reader, info: &Info, content: Crop, shot: &Shot, rect: [f64; 4]) -> Result<Option<(String, f64)>> {
    let whole = Crop::WHOLE;
    let scale = (1920. / info.width.max(info.height) as f64).min(1.).max(1280. / info.width.max(info.height) as f64);
    let (w, h) = ((info.width as f64 * scale) as usize, (info.height as f64 * scale) as usize);
    let from = info.time(((shot.from + shot.to) / 2) as i64);
    let ask = video::Ask { from, length: Some(2. / info.fps), filter: whole.filter(info, w, h), format: "rgb24", bytes: w * h * 3 };
    let mut rows = Vec::new();
    video::frames(info, ask, |_, f| {
        rows = read::picture(reader, f, w, h)?;
        Ok(false)
    })?;
    let area = [content.x + rect[0] * content.w, content.y + rect[1] * content.h, rect[2] * content.w, rect[3] * content.h];
    let mine: Vec<&read::Row> = rows.iter().filter(|r| r.confidence() >= 0.6 && read::overlap(r.rect(), area) > 0.4).collect();
    let sure = mine.iter().map(|r| r.confidence()).fold(1., f64::min);
    Ok((!mine.is_empty()).then(|| (mine.iter().map(|r| r.text()).collect::<Vec<_>>().join(" "), sure)))
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let clock = std::time::Instant::now();
    let reference = media_file(&config["reference"])?;
    only(config, &["reference", "sources", "shortest_shot", "read_titles"])?;
    let timeline = output.join("rebuilt.otio");
    if timeline.exists() {
        return Err("This job folder already holds a rebuilt.otio. Use a new one".into());
    }
    let (files, mut skipped) = sources(config, &reference)?;
    let shortest = number(config, "shortest_shot", 0.2, 0.05, 10.)?;
    let titles = match &config["read_titles"] {
        Value::Null => true,
        v => v.as_bool().ok_or("read_titles must be true or false")?,
    };
    // Measured first, because a damaged header can state a rate of 600.
    let mut info = video::info(&reference)?.measure(None)?;
    let frames = info.times.as_ref().map_or((info.duration * info.fps).round() as usize, Vec::len);
    if frames > LONGEST {
        return Err(too_long(info.fps));
    }
    if info.fps < SLOWEST {
        return Err(format!(
            "The rate of this finished video is {} pictures a second, too low to tell which clip a shot came from. Use a version with at least {SLOWEST}",
            round(info.fps)
        ));
    }

    // Two at a time: FFmpeg already uses several threads for each.
    let loaded = parallel(files.len(), |i| {
        let mut info = video::info(&files[i])?.measure(None)?;
        let (thumbs, end) = thumbs(&info)?;
        if thumbs.is_empty() {
            return Err(format!("{} has no frames", video::name(&files[i])));
        }
        let short = info.short(&end, None, 0.5).map(|read| {
            let note = video::incomplete(read, info.duration);
            info.duration = read;
            note
        });
        Ok((info, thumbs, short))
    });
    let (mut infos, mut thumbs, mut incomplete) = (Vec::new(), Vec::new(), Vec::new());
    for (file, item) in files.iter().zip(loaded) {
        match item {
            Ok((i, t, short)) => {
                infos.push(i);
                thumbs.push(t);
                incomplete.extend(short.map(|s| json!({ "file": file, "reason": s })));
            }
            Err(e) => skipped.push(json!({ "file": file, "reason": e })),
        }
    }
    if infos.is_empty() {
        return Err("None of the source clips could be read".into());
    }
    let index_seconds = clock.elapsed().as_secs_f64();

    let content = framing(&info, bars(&info)?, &infos, &thumbs)?;
    let shape = info.width as f64 * content.w / (info.height as f64 * content.h);
    let scratch = Arc::new(Scratch::new(output)?);
    let mut fin = Track::default();
    let (mut steps, mut blanks, mut last) = (Vec::new(), Vec::new(), Vec::new());
    let ask = video::Ask { from: 0., length: None, filter: content.filter(&info, W, H), format: "gray", bytes: FINE };
    let end = video::frames(&info, ask, |t, f| {
        if fin.times.len() >= LONGEST {
            return Err(too_long(info.fps));
        }
        let new = sharpen(f);
        steps.push(if last.is_empty() { 0. } else { apart(&last, &new) });
        blanks.push(empty(f));
        last = new;
        fin.store(&scratch, t, f)?;
        Ok(true)
    })?;
    if fin.times.len() < 3 {
        return Err("The finished video needs more than a couple of frames".into());
    }
    let mut warnings = Vec::new();
    if let Some(read) = info.short(&end, None, 0.5) {
        warnings.push(video::incomplete(read, info.duration));
        info.duration = read;
    }
    let cut = warnings.first().cloned();
    if !incomplete.is_empty() {
        warnings.push(format!("{} of the source clips are incomplete, so shots from their missing parts cannot be found", incomplete.len()));
    }
    let mut grid = Bank::default();
    let small = Resample::new(W, H, Crop::WHOLE, DW, DH);
    for step in 0..=(fin.times[fin.times.len() - 1] * GRID + 1e-6) as usize {
        let i = fin.times.partition_point(|t| *t <= step as f64 / GRID + 1e-6).max(1) - 1;
        grid.push(&small.run(&fin.raw(i)));
    }
    let read_seconds = clock.elapsed().as_secs_f64() - index_seconds;

    let crops = infos.iter().map(|i| Crop::fill(i.width as f64 / i.height as f64, shape)).collect();
    let set = Set::new(&thumbs, crops);
    let fps = info.fps;
    let work = Work { fin, fps, grid, infos, steps, blanks };
    let (runs, framed) = choose(&work, &set, &thumbs, shape);
    let search_seconds = clock.elapsed().as_secs_f64() - read_seconds - index_seconds;

    let total = work.fin.times.len();
    let wanted: Vec<(usize, usize, Line)> = runs.iter().filter_map(|(a, b, line)| {
        let (from, to) = (work.frame(*a), if *b == work.grid.len() { total } else { work.frame(*b) });
        (to > from + 1).then_some((from, to, (*line)?))
    }).collect();
    let wanted = recut(&work, &set, wanted);
    let settled = parallel(wanted.len(), |i| {
        let mut shots = part(&work, &set, settle(&work, &set, wanted[i].0, wanted[i].1, wanted[i].2)?, 3)?;
        shots.iter_mut().try_for_each(|s| s.track.put_away(&scratch))?;
        Ok(shots)
    });
    let mut settled: Vec<Shot> = settled.into_iter().collect::<Result<Vec<_>>>()?.into_iter().flatten().collect();
    for i in 0..settled.len() {
        if !settled[i].placed() {
            let low = settled[..i].iter().rev().find(|s| s.placed()).map_or(0, |s| s.to);
            let high = settled[i + 1..].iter().find(|s| s.placed()).map_or(total, |s| s.from);
            if low <= settled[i].from && high >= settled[i].to {
                // The search may have caught only part of the shot, so go out to the cuts around it.
                let shot = &settled[i];
                let open = |i: usize| !work.jump(i, 0.05) && !work.blank(i);
                let from = (low + 1..=shot.from).rev().take_while(|i| open(*i)).last().map_or(shot.from, |i| i - 1);
                let to = (shot.to..high).take_while(|i| open(*i)).last().map_or(shot.to, |i| i + 1);
                if let Some(mut better) = reframe(&work, &set, &thumbs, &framed, from, to)? {
                    better.track.put_away(&scratch)?;
                    settled[i] = better;
                }
            }
        }
    }
    // Refused pieces that a neighbor has now grown over are no longer needed.
    let taken: Vec<(usize, usize)> = settled.iter().filter(|s| s.placed()).map(|s| (s.from, s.to)).collect();
    settled.retain(|s| s.placed() || !taken.iter().any(|t| t.0 <= s.from && t.1 >= s.to));
    // Neighbors that turn out to be one clip with one framing become one shot again.
    let mut i = 1;
    while i < settled.len() {
        let (a, b) = (&settled[i - 1], &settled[i]);
        let same = a.placed() && b.placed() && b.from - a.to <= 2 && a.line.zip(b.line).is_some_and(|(x, y)| {
            let near = |p: f64, q: f64| (p - q).abs() < 0.03;
            let gap = (x.source_time(work.fin.times[b.from]) - y.source_time(work.fin.times[b.from])).abs();
            x.source == y.source && x.crop.flip == y.crop.flip && near(x.speed, y.speed) && gap < 1.5 / work.infos[x.source].fps
                && near(x.crop.x, y.crop.x) && near(x.crop.y, y.crop.y) && near(x.crop.w, y.crop.w) && near(x.crop.h, y.crop.h)
        });
        if let Some(line) = if b.to - b.from > a.to - a.from { b.line } else { a.line }.filter(|_| same) {
            settled[i - 1] = settle(&work, &set, a.from, b.to, line)?;
            settled[i - 1].track.put_away(&scratch)?;
            settled.remove(i);
        } else {
            i += 1;
        }
    }
    doubt(&work, &mut settled);
    let (good, refused): (Vec<Shot>, Vec<Shot>) = settled.into_iter().partition(Shot::placed);
    let (mut placed, mut joins) = edges(&work, good);
    placed.retain(|s| work.time(s.to) - work.time(s.from) >= shortest - 0.002);
    let mut shots = fill(&work, placed, refused);
    if !incomplete.is_empty() {
        for why in shots.iter_mut().filter(|s| s.state == State::Unmatched).filter_map(|s| s.why.as_mut()) {
            *why += ". It may also be in the missing part of a source clip that is incomplete";
        }
    }
    // A frame or two that nothing explains is the seam between two shots, not a shot.
    for i in (0..shots.len()).rev() {
        if shots[i].state == State::Unmatched && shots[i].to - shots[i].from <= 2 && shots.len() > 1 {
            let old = shots.remove(i);
            if i > 0 { shots[i - 1].to = old.to } else { shots[0].from = old.from }
        }
    }
    joins.retain(|j| j.kind != "cut" || shots.iter().skip(1).any(|s| s.from == j.frame));
    for f in shots.iter().skip(1).map(|s| s.from) {
        if joins.iter().all(|j| j.frame.abs_diff(f) > 1) {
            joins.push(Join { frame: f, kind: "cut", start: work.fin.times[f], end: work.fin.times[f], loose: None });
        }
    }
    joins.sort_by_key(|j| j.frame);

    let reader = if titles { Reader::new(None).ok() } else { None };
    let marks = parallel(shots.len(), |i| if shots[i].placed() { overlays(&work, &shots[i]) } else { Vec::new() });
    let list = shots.iter().zip(&marks).enumerate()
        .map(|(i, (shot, marks))| describe(&work, &info, content, reader.as_ref(), i, shot, marks))
        .collect::<Result<Vec<_>>>()?;
    let joins: Vec<Value> = joins.iter().map(|j| json!({
        "kind": j.kind, "frame": j.frame, "frame_tolerance": j.loose, "time": round(info.clock(work.time(j.frame))),
        "timecode": info.timecode_at(work.time(j.frame)), "start": round(info.clock(j.start)), "end": round(info.clock(j.end)),
    })).collect();
    scratch.check()?;
    let text = serde_json::to_string_pretty(&otio::write(&info, &work.infos, &list, &joins)).map_err(|e| e.to_string())?;
    std::fs::File::create_new(&timeline).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("Cannot save the timeline: {e}"))?;

    let count = |s: State| shots.iter().filter(|x| x.state == s).count();
    let covered: usize = shots.iter().filter(|s| s.state == State::Matched).map(|s| s.to - s.from).sum();
    let minutes = |i: &[Info]| round(i.iter().map(|i| i.duration).sum::<f64>() / 60.);
    Ok(json!({
        "reference": reference, "frames": total, "frame_rate": round(work.fps), "frame_rate_varies": info.varies(),
        "picture_starts": round(info.first), "duration": round(info.duration),
        "timecode_from": if info.timecode.is_some() { "clip" } else { "start of file" },
        "picture_area": boxed([content.x, content.y, content.w, content.h]),
        "sources_read": work.infos.len(), "source_minutes": minutes(&work.infos), "skipped": skipped, "incomplete_sources": incomplete, "warnings": warnings,
        "matched": count(State::Matched), "ambiguous": count(State::Ambiguous), "unmatched": count(State::Unmatched),
        "matched_share": round(covered as f64 / total as f64),
        "shots": list, "joins": joins, "lost": lost(&work, &info, content, &shots, &list, &joins, cut.as_ref()),
        "timeline": timeline,
        "seconds": { "read_finished": round(read_seconds), "read_sources": round(index_seconds), "search": round(search_seconds), "total": round(clock.elapsed().as_secs_f64()) },
    }))
}

fn describe(work: &Work, info: &Info, content: Crop, reader: Option<&Reader>, index: usize, shot: &Shot, marks: &[[f64; 4]]) -> Result<Value> {
    let time = |i: usize| round(info.clock(work.time(i)));
    let state = match shot.state {
        State::Matched => "matched",
        State::Ambiguous => "ambiguous",
        State::Unmatched => "unmatched",
        State::Black => "blank",
    };
    let mut out = json!({
        "index": index, "status": state, "start_frame": shot.from, "end_frame": shot.to,
        "start": time(shot.from), "end": time(shot.to),
        "timecode": info.timecode_at(work.time(shot.from)), "why": shot.why,
    });
    let place = |line: &Line| {
        let source = &work.infos[line.source];
        let whole = source.times.as_ref().map_or((source.duration * source.fps).round().max(1.) as i64, |t| t.len() as i64) - 1;
        // Read the frame number from the frame itself where it was decoded.
        let at = |i: usize| {
            let t = line.source_time(work.fin.times[i]);
            let own = shot.line.is_some_and(|l| l.source == line.source && l.at == line.at);
            let t = shot.track.near(t, 0.8 / source.fps).filter(|_| own).map_or(t, |j| shot.track.times[j]);
            source.frame(t).clamp(0, whole)
        };
        let (first, last) = (at(shot.from), at(shot.to - 1));
        json!({
            "source": source.file, "source_first_frame": first, "source_last_frame": last,
            "source_start": round(source.clock(source.time(first))),
            "source_frame_rate": round(source.fps), "source_frame_rate_varies": source.varies(),
            "source_timecode_first": source.timecode_at(source.time(first)), "source_timecode_last": source.timecode_at(source.time(last)),
            "timecode_from": if source.timecode.is_some() { "clip" } else { "start of file" },
            "speed": round(line.speed), "mirrored": line.crop.flip,
            "crop": boxed([line.crop.x, line.crop.y, line.crop.w, line.crop.h]),
        })
    };
    let Some(line) = &shot.line else { return Ok(out) };
    if shot.state == State::Unmatched {
        out["nearest"] = work.infos[line.source].file.to_string_lossy().into();
        return Ok(out);
    }
    out["confidence"] = round(shot.confidence).into();
    out["picture_difference"] = round(shot.error).into();
    out["movement_agreement"] = round(shot.motion.agreement).into();
    out["movement"] = round(shot.motion.size).into();
    if shot.state == State::Ambiguous {
        // No single answer is given: the choice belongs to a person.
        let all = std::iter::once((line, shot.error)).chain(shot.others.iter().map(|o| (&o.0, o.1)));
        out["candidates"] = all.map(|(l, e)| {
            let mut v = place(l);
            v["picture_difference"] = round(e).into();
            v
        }).collect();
        return Ok(out);
    }
    if let (Value::Object(out), Value::Object(more)) = (&mut out, place(line)) {
        out.extend(more);
    }
    let source = &work.infos[line.source];
    // The place is known to about half a source frame. An end that falls near the middle between
    // two source frames, as happens when the rates differ, could be either of them.
    let between = |i: usize| {
        let (t, near) = (line.source_time(work.fin.times[i]), 0.2 / source.fps);
        source.frame(t - near) != source.frame(t + near)
    };
    out["frame_tolerance"] = shot.slack.max((between(shot.from) || between(shot.to - 1)) as i64).into();
    let mut looks: Vec<(f64, f64)> = sample(shot.from, shot.to, 6, |i| work.usable(line, &shot.track, i)).into_iter()
        .filter_map(|i| Some(look(&work.fin.raw(i), &shot.track.raw(shot.track.near(line.source_time(work.fin.times[i]), 0.8 / source.fps)?)))).collect();
    looks.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((g, c)) = looks.get(looks.len() / 2) {
        out["look"] = json!({ "contrast": round(*g), "brightness": round(c / 255.), "changed": (g - 1.).abs() > 0.06 || c.abs() > 8. });
    }
    let mut titles = Vec::new();
    for rect in marks {
        let text = match reader {
            Some(r) => title(r, info, content, shot, *rect)?,
            None => None,
        };
        titles.push(json!({ "box": boxed(*rect), "text": text.as_ref().map(|t| &t.0), "confidence": text.as_ref().map(|t| round(t.1)) }));
    }
    out["overlays"] = titles.into();
    Ok(out)
}

/// What the finished file cannot give back. `seen` says whether this video shows it.
fn lost(work: &Work, info: &Info, content: Crop, shots: &[Shot], list: &[Value], joins: &[Value], short: Option<&String>) -> Vec<Value> {
    let pick = |test: &dyn Fn(&Value) -> bool| list.iter().filter(|s| test(s)).map(|s| s["index"].clone()).collect::<Vec<_>>();
    let mut out = Vec::new();
    let mut add = |what: &str, shots: Vec<Value>, detail: String| out.push(json!({ "what": what, "seen": true, "shots": shots, "detail": detail }));
    if let Some(end) = short {
        add("The end of the video", Vec::new(), end.clone());
    }
    let none = pick(&|s| s["status"] == "unmatched");
    if !none.is_empty() {
        add("Missing sources", none, "No file in the folder is the source of these shots".into());
    }
    let two = pick(&|s| s["status"] == "ambiguous");
    if !two.is_empty() {
        add("Which source was used", two, "Several clips fit equally well. Choose one for each shot".into());
    }
    let still = pick(&|s| s["status"] == "matched" && s["movement"].as_f64().is_some_and(|m| m < STILL));
    if !still.is_empty() {
        add("Exact frame of still shots", still, "Nothing moves in these shots, so the source position is approximate".into());
    }
    let over = pick(&|s| s["overlays"].as_array().is_some_and(|o| !o.is_empty()));
    if !over.is_empty() {
        add("Titles and graphics", over, "They are part of the picture now. Any words that could be read are listed, but fonts, animation and layers are gone".into());
    }
    let look = pick(&|s| s["look"]["changed"] == true);
    if !look.is_empty() {
        add("Color work", look, "Brightness or contrast differs from the source. The size of the change is measured, but the color settings are gone".into());
    }
    let framed = pick(&|s| s["mirrored"] == true || s["crop"].as_array().is_some_and(|c| c[2].as_f64() < Some(0.985) || c[3].as_f64() < Some(0.985)));
    if !framed.is_empty() {
        add("Framing", framed, "The picture was cropped, moved or mirrored. The crop given is a measurement, and any movement of the crop is not recovered".into());
    }
    let speed = pick(&|s| s["speed"].as_f64().is_some_and(|s| s != 1.));
    if !speed.is_empty() {
        add("Speed settings", speed, "One steady speed is given. Ramps and frame blending are not recovered".into());
    }
    let soft = joins.iter().filter(|j| j["kind"] != "cut").count();
    if soft > 0 {
        add("Transition settings", Vec::new(), format!("{soft} gradual changes were found. Their curve and style are not known"));
    }
    if content.w < 0.99 || content.h < 0.99 {
        add("Black bars", Vec::new(), "The bars are part of the picture. The area inside them was used for matching".into());
    }
    let used = shots.iter().filter(|s| s.placed()).filter_map(|s| s.line).map(|l| work.infos[l.source].height).max().unwrap_or(0);
    if used > info.height {
        add("Detail", Vec::new(), format!("Sources are up to {used} lines tall and the finished video is {}", info.height));
    }
    if info.audio > 0 {
        add("Separate sound", Vec::new(), "Music, voice and effects are mixed together. Sound was not used for matching, and separate sound edits are not recovered".into());
    }
    for (what, detail) in [
        ("Tracks and layers", "Everything is on one track. Clips hidden under others leave no trace"),
        ("Names, notes and markers", "The finished file does not hold them"),
        ("Effects", "Filters, stabilizing and plug-ins are not identified"),
    ] {
        out.push(json!({ "what": what, "seen": false, "shots": [], "detail": detail }));
    }
    out
}
