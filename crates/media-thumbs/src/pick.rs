//! Finding the strongest frames in a person's own footage: crisp, well lit, a clear subject, eyes open, and unlike each other.
use crate::{
    files, footage::{self, Footage, Seen, Which},
    measure::{self, Fine, Look},
    picture::{Area, Picture}, sight::Faces, Result,
};
use media_core::{local_path, media_file, number, round};
use serde_json::{json, Value};
use std::{path::Path, rc::Rc, sync::{atomic::{AtomicUsize, Ordering}, Mutex}};

/// Pictures this alike are the same moment to a viewer.
const SAME: f64 = 5.;
/// Half the length of the close look around each moment, in seconds.
const AROUND: f64 = 0.4;
/// Another scene.
const CUT: f64 = 26.;
/// Below this the scene is the same one from much the same place, whichever shot it is in.
const ALIKE: f64 = 12.;
/// Closed lids and glasses can reach this, so nothing below it is ever called open.
const SEEN: f64 = 0.26;
/// A share of how open the same eyes get at their widest. Below it they are closed or closing.
const SHUT: f64 = 0.78;
const SOFT: f64 = 0.24;

pub const UNDER: &str = "A picture with see-through parts was laid on a plain color. To make a cutout of it, choose the same file as its cutout.";

struct Source {
    footage: Footage,
    from: f64,
    to: f64,
}

/// One moment from the quick look through a file.
struct Moment {
    source: usize,
    shot: usize,
    time: f64,
    score: f64,
    look: Look,
}

/// One frame from the close look around a moment.
struct Frame {
    source: usize,
    shot: usize,
    time: f64,
    fine: Fine,
    /// The face alone, so a new expression counts as a different picture.
    face_look: Option<Fine>,
    sharp: f64,
    light: f64,
    light_words: Option<&'static str>,
    blank: bool,
    blended: bool,
    /// Shares of the picture.
    face: Option<Area>,
    faces: usize,
    looked: bool,
    eyes: Option<f64>,
    subject: (Area, f64),
}

/// A quick look through a file: what is worth a closer look, how many frames were seen and damaged, and the longest time between two.
fn skim(s: &Source, index: usize, which: Which, shots: &mut usize) -> Result<(Vec<Moment>, Seen, f64)> {
    let size = s.footage.within(480);
    let mut out: Vec<Moment> = Vec::new();
    let mut last: Option<Look> = None;
    let (mut before, mut gap) = (s.from, 0f64);
    let seen = s.footage.frames(s.from, s.to, which, size, |t, p| {
        (gap, before) = (gap.max(t - before), t);
        let look = measure::look(&p);
        if last.as_ref().is_none_or(|l| measure::apart(l, &look) > CUT) {
            *shots += 1;
        }
        last = Some(look.clone());
        let gray = p.gray();
        let light = measure::light(&gray);
        if !light.blank {
            let score = measure::sharpness(&gray, p.w, p.whole()) + light.score * 0.4;
            out.push(Moment { source: index, shot: *shots, time: t, score, look });
        }
        true
    })?;
    Ok((out, seen, gap.max(s.to.min(s.footage.duration) - before)))
}

/// `sparse` is set when a very long file was only looked at here and there. `damaged` counts what could not be read.
fn scan(s: &Source, index: usize, shots: &mut usize, sparse: &mut bool, damaged: &mut usize) -> Result<Vec<Moment>> {
    let long = s.to - s.from;
    if s.footage.damaged {
        *damaged += 1;
        return Ok(vec![]);
    }
    if s.footage.duration == 0. {
        return Ok(skim(s, index, Which::All, shots)?.0);
    }
    let before = *shots;
    if long > 240. {
        let (out, seen, gap) = skim(s, index, Which::Keys, shots)?;
        if gap <= 4. && seen.damaged == 0 {
            return Ok(out);
        }
        // Whole frames this far apart can step over an entire scene. Read everything, unless that would take very long.
        if long > 2400. && seen.good >= 60 {
            *sparse = true;
            *damaged += seen.damaged;
            return Ok(out);
        }
    }
    *shots = before;
    let (out, seen, _) = skim(s, index, Which::Every((long / 1200.).max(0.25)), shots)?;
    *damaged += seen.damaged;
    Ok(out)
}

/// The best moments that also look different, so a scene that returns all film long cannot crowd out the rest.
fn shortlist(all: Vec<Moment>, most: usize) -> Vec<Moment> {
    let mut spans = std::collections::HashMap::<usize, (f64, f64)>::new();
    for m in &all {
        let s = spans.entry(m.shot).or_insert((m.time, m.time));
        *s = (s.0.min(m.time), s.1.max(m.time));
    }
    // Each with how near its look is to one already taken.
    let mut left: Vec<(Moment, f64)> = all.into_iter().map(|m| (m, f64::MAX)).collect();
    let mut kept: Vec<Moment> = Vec::new();
    while kept.len() < most {
        let worth = |m: &(Moment, f64)| m.0.score - (-m.1 / 12.).exp();
        let Some(i) = (0..left.len()).max_by(|a, b| worth(&left[*a]).total_cmp(&worth(&left[*b]))) else { break };
        let (m, _) = left.swap_remove(i);
        let (first, last) = spans[&m.shot];
        let gap = ((last - first) / 12.).max(0.7);
        left.retain(|o| o.0.shot != m.shot || (o.0.time - m.time).abs() >= gap);
        left.iter_mut().for_each(|o| o.1 = o.1.min(measure::apart(&o.0.look, &m.look)));
        kept.push(m);
    }
    kept
}

/// Read once through moments that lie close together, since starting a decoder costs more than reading on.
fn study(s: &Source, near: &[Moment], faces: &Faces) -> Result<Vec<Vec<Frame>>> {
    let size = s.footage.within(960);
    // A fast camera gives far more frames than are worth comparing.
    let which = if s.footage.rate > 40. { Which::Every(1. / 31.) } else { Which::All };
    let mut open: Vec<Vec<(f64, Rc<Picture>)>> = near.iter().map(|_| Vec::new()).collect();
    let mut out = Vec::new();
    let from = (near[0].time - AROUND).max(s.from);
    let to = (near[near.len() - 1].time + AROUND).min(s.to);
    let mut next = 0;
    s.footage.frames(from, to, which, size, |t, p| {
        while next < near.len() && t > near[next].time + AROUND {
            out.push(compare(&std::mem::take(&mut open[next]), &near[next], faces));
            next += 1;
        }
        let p = Rc::new(p);
        for (m, seen) in near.iter().zip(&mut open).skip(next).filter(|(m, _)| (t - m.time).abs() <= AROUND) {
            debug_assert!(m.time >= near[0].time);
            seen.push((t, p.clone()));
        }
        true
    })?;
    out.extend((next..near.len()).map(|i| compare(&open[i], &near[i], faces)));
    Ok(out)
}

fn compare(seen: &[(f64, Rc<Picture>)], m: &Moment, faces: &Faces) -> Vec<Frame> {
    let Some(mid) = (0..seen.len()).min_by(|a, b| (seen[*a].0 - m.time).abs().total_cmp(&(seen[*b].0 - m.time).abs())) else { return vec![] };
    let looks: Vec<Look> = seen.iter().map(|f| measure::look(&f.1)).collect();
    // Stay inside the shot.
    let near = |i: usize, j: usize| measure::apart(&looks[i], &looks[j]) <= CUT;
    let mut first = mid;
    while first > 0 && near(first - 1, first) { first -= 1 }
    let mut end = mid + 1;
    while end < seen.len() && near(end - 1, end) { end += 1 }
    let every = (end - first).div_ceil(9);
    let mut found: Vec<(usize, Option<Vec<Area>>)> = Vec::new();
    for i in (first..end).filter(|i| (i - first) % every == every / 2) {
        found.push((i, faces.find(&seen[i].1)));
    }
    (first..end).map(|i| {
        let (t, p) = &seen[i];
        let gray = p.gray();
        let light = measure::light(&gray);
        // The nearest look for faces that found one, so a blink that hides a face for a frame does not lose it.
        let close = found.iter().filter(|f| f.1.as_ref().is_some_and(|a| !a.is_empty())).min_by_key(|f| f.0.abs_diff(i)).filter(|f| f.0.abs_diff(i) <= every * 2);
        let all = close.and_then(|f| f.1.clone()).unwrap_or_default();
        let face = all.first().copied();
        let part = face.map_or_else(|| measure::subject(p), |f| (f, 1.));
        let mut sharp = measure::sharpness(&gray, p.w, part.0);
        if face.is_none() && part.1 < 0.3 {
            sharp = measure::sharpness(&gray, p.w, p.whole());
        }
        let share = |a: Area| a.times(1. / p.w as f64, 1. / p.h as f64);
        Frame {
            source: m.source, shot: m.shot, time: *t, sharp, light: light.score, light_words: light.words, blank: light.blank,
            blended: first + 1 < end && measure::blended(&looks[first], &looks[i], &looks[end - 1]),
            eyes: face.and_then(|f| measure::eyes(&gray, p.w, f)), face: face.map(share), faces: all.len(),
            looked: found.iter().all(|f| f.1.is_some()), subject: (share(part.0), part.1), fine: measure::fine(p, p.whole()),
            face_look: face.map(|f| measure::fine(p, f)),
        }
    }).collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Eyes {
    Open,
    Closing,
    Unsure,
    None,
}

impl Eyes {
    /// `widest` is how open this person's eyes get in this scene, and `blinked` whether they were also seen closed.
    /// Without both to go by, nobody can say from a number that eyes are open.
    fn judge(f: &Frame, widest: f64, blinked: bool) -> Eyes {
        match (f.face, f.eyes) {
            (None, _) => Eyes::None,
            (_, Some(e)) if blinked && e < widest * SHUT => Eyes::Closing,
            (_, Some(e)) if blinked && e >= widest * 0.88 => Eyes::Open,
            _ => Eyes::Unsure,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Eyes::Open => "open",
            Eyes::Closing => "closing",
            Eyes::Unsure => "unsure",
            Eyes::None => "no face found",
        }
    }
}

/// A face, or a subject, that is easy to see and to build a design around.
fn clear(f: &Frame) -> f64 {
    let Some(a) = f.face else { return f.subject.1 * 0.7 };
    let size = (a.h / 0.22).min(1.) * (1.6 - a.h).clamp(0.4, 1.);
    let inside = if a.x < 0.01 || a.y < 0.005 || a.right() > 0.99 || a.bottom() > 0.99 { 0.6 } else { 1. };
    size * inside * if f.faces > 3 { 0.8 } else { 1. }
}

impl Frame {
    fn unlike(&self, o: &Frame) -> f64 {
        let whole = measure::moved(&self.fine, &o.fine);
        match (&self.face_look, &o.face_look) {
            // The whole picture barely moves when only the face changes.
            (Some(a), Some(b)) => whole.max(measure::moved(a, b) * 0.6),
            _ => whole,
        }
    }
}

/// Which scene each window belongs to. A film that cuts back to the same person at the same desk is back in one scene.
fn scenes(windows: &[Vec<Frame>]) -> Vec<usize> {
    let mut of: Vec<usize> = (0..windows.len()).collect();
    let middle = |i: usize| &windows[i][windows[i].len() / 2];
    for i in 1..windows.len() {
        for j in 0..i {
            if of[i] != of[j] && (middle(i).shot == middle(j).shot || measure::moved(&middle(i).fine, &middle(j).fine) < ALIKE) {
                let (from, to) = (of[i], of[j]);
                of.iter_mut().filter(|s| **s == from).for_each(|s| *s = to);
            }
        }
    }
    of
}

/// A time as a player shows it.
fn clock(t: f64) -> String {
    format!("{}:{:02}", t as u64 / 60, t as u64 % 60)
}

fn high(mut v: Vec<f64>, share: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() { 0. } else { v[((v.len() - 1) as f64 * share).round() as usize] }
}

struct Best {
    frame: Frame,
    scene: usize,
    score: f64,
    eyes: Eyes,
    soft: bool,
}

pub fn read_sources(config: &Value) -> Result<Vec<Value>> {
    let list = match &config["sources"] {
        Value::Array(a) => a.clone(),
        Value::Null => return Err("Choose a video or some pictures".into()),
        one => vec![one.clone()],
    };
    if list.is_empty() || list.len() > 200 {
        return Err("Choose between 1 and 200 videos or pictures".into());
    }
    Ok(list)
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let count = number(config, "count", 6., 1., 24.)? as usize;
    let sources: Vec<Source> = read_sources(config)?.iter().map(|v| {
        let file = media_file(v.get("file").unwrap_or(v))?;
        local_path(&json!(file))?;
        let footage = footage::open(&file)?;
        let end = if footage.duration > 0. { footage.duration + 1. } else { 0. };
        let from = number(v, "start", 0., 0., 1e7)?;
        let to = number(v, "end", end, 0., 1e7)?.min(end);
        if footage.duration > 0. && from >= to {
            return Err("The end must be after the start, and both inside the video".into());
        }
        Ok(Source { footage, from, to })
    }).collect::<Result<_>>()?;
    files::claim(output, &["pictures", "sheet.jpg"])?;

    let (mut moments, mut shots, mut sparse) = (Vec::new(), 0, false);
    let mut damaged = 0;
    for (i, s) in sources.iter().enumerate() {
        moments.extend(scan(s, i, &mut shots, &mut sparse, &mut damaged)?);
    }
    let looked_at = moments.len();
    if looked_at == 0 && damaged > 0 {
        return Err("Everything here is damaged and cannot be read properly. Use another copy of the file.".into());
    }
    if looked_at == 0 {
        return Err("Every frame here is black, white or a single flat color. Choose another part of the video.".into());
    }
    // Where each shot runs, to name the ones that end up without a picture.
    let mut spans = std::collections::BTreeMap::<usize, (usize, f64, f64)>::new();
    for m in &moments {
        spans.entry(m.shot).or_insert((m.source, m.time, m.time)).2 = m.time;
    }
    let mut list = shortlist(moments, (count * 4).clamp(14, 48));
    list.sort_by(|a, b| a.source.cmp(&b.source).then(a.time.total_cmp(&b.time)));
    let list: Vec<&[Moment]> = list.chunk_by(|a, b| a.source == b.source && b.time - a.time < 6.).collect();

    // Two at a time: enough to keep moving, and light on a PC that is also streaming.
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let faces = Faces::new();
                while let Some(near) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let got = study(&sources[near[0].source], near, &faces);
                    done.lock().unwrap().push(got);
                }
            });
        }
    });
    let mut windows: Vec<Vec<Frame>> = done.into_inner().unwrap().into_iter().collect::<Result<Vec<_>>>()?.into_iter().flatten().filter(|w| !w.is_empty()).collect();
    windows.sort_by(|a, b| a[0].source.cmp(&b[0].source).then(a[0].time.total_cmp(&b[0].time)));
    let compared: usize = windows.iter().map(Vec::len).sum();
    let looked = windows.iter().flatten().all(|f| f.looked);

    let scene = scenes(&windows);
    let held: std::collections::HashMap<usize, usize> = windows.iter().zip(&scene).map(|(w, s)| (w[0].shot, *s)).collect();
    let gaze: Vec<(f64, bool)> = (0..windows.len()).map(|s| {
        let all: Vec<f64> = windows.iter().zip(&scene).filter(|w| *w.1 == s).flat_map(|w| w.0).filter_map(|f| f.eyes).collect();
        let widest = high(all.clone(), 0.9);
        (widest, widest >= SEEN && all.iter().any(|e| *e < widest * SHUT))
    }).collect();
    let crisp: std::collections::HashMap<usize, f64> = windows.iter().flatten().fold(std::collections::HashMap::new(), |mut m, f| {
        let v = m.entry(f.shot).or_insert(0f64);
        *v = v.max(f.sharp);
        m
    });
    let (mut blinks, mut blends, mut flat) = (0, 0, 0);
    let mut best: Vec<Best> = windows.into_iter().zip(&scene).filter_map(|(w, scene)| {
        w.into_iter().filter_map(|frame| {
            let (widest, blinked) = gaze[*scene];
            let eyes = Eyes::judge(&frame, widest, blinked);
            blinks += (eyes == Eyes::Closing) as usize;
            blends += frame.blended as usize;
            flat += frame.blank as usize;
            if eyes == Eyes::Closing || frame.blended || frame.blank {
                return None;
            }
            let sharp = (frame.sharp / 0.5).min(1.) * 0.5 + frame.sharp / crisp[&frame.shot].max(0.01) * 0.5;
            let soft = frame.sharp < SOFT || frame.sharp < crisp[&frame.shot] * 0.72;
            // Eyes that are wider open than in the next picture win, whatever they are called.
            let gaze = frame.eyes.map_or(0.4, |e| ((e / widest.max(0.01) - 0.6) / 0.4).clamp(0., 1.));
            let score = (sharp * 0.4 + frame.light * 0.2 + clear(&frame) * 0.25 + gaze * 0.15) * if soft { 0.6 } else { 1. };
            Some(Best { frame, scene: *scene, score, eyes, soft })
        }).max_by(|a, b| a.score.total_cmp(&b.score))
    }).collect();
    if best.is_empty() {
        return Err("No frame here would make a good picture. Eyes were closing, or the picture was fading, in every one. Choose another part of the video.".into());
    }

    // One picture from every scene comes first. Then the best of what still looks different.
    let mut chosen: Vec<(Best, f64)> = Vec::new();
    while chosen.len() < count {
        let far = |b: &Best| chosen.iter().map(|c| c.0.frame.unlike(&b.frame)).fold(f64::MAX, f64::min);
        let worth = |b: &Best| b.score - 0.4 * (-far(b) / 14.).exp();
        let fresh = |b: &Best| !b.soft && chosen.iter().all(|c| c.0.scene != b.scene);
        let any = best.iter().any(fresh);
        let Some(i) = (0..best.len()).filter(|i| !any || fresh(&best[*i])).max_by(|a, b| worth(&best[*a]).total_cmp(&worth(&best[*b]))) else { break };
        let gap = far(&best[i]);
        let b = best.swap_remove(i);
        if gap >= SAME && (chosen.is_empty() || !b.soft) {
            chosen.push((b, gap));
        }
    }
    let missed: Vec<&(usize, f64, f64)> = spans.iter().filter(|(shot, s)| (s.2 - s.1 > 1. || sources[s.0].footage.duration == 0.) && !held.get(shot).is_some_and(|h| chosen.iter().any(|c| c.0.scene == *h))).map(|s| s.1).collect();

    let folder = output.join("pictures");
    files::folder(&folder)?;
    let faces = Faces::new();
    let mut frames = Vec::new();
    let mut small = Vec::new();
    for (i, (b, gap)) in chosen.iter().enumerate() {
        let (f, s) = (&b.frame, &sources[b.frame.source]);
        let p = s.footage.still(f.time)?;
        let file = folder.join(format!("frame-{}.png", i + 1));
        files::save(&file, &files::png(&p)?)?;
        let people = faces.find(&p);
        let mut why = vec![if b.soft { "A little soft, but the sharpest here" } else { "Sharp" }];
        match b.eyes {
            Eyes::Open => why.push("eyes look open"),
            Eyes::Unsure => why.push("check that the eyes are open"),
            _ => {}
        }
        if f.face.is_none() {
            why.push(if f.subject.1 >= measure::SURE { "a clear subject" } else { "no clear subject was found" });
        }
        why.extend(f.light_words);
        let area = |a: Area| json!({"x": round(a.x), "y": round(a.y), "width": round(a.w), "height": round(a.h)});
        frames.push(json!({
            "file": file, "id": files::id(&p), "source": s.footage.file, "time": (f.time * 1e6).round() / 1e6, "width": p.w, "height": p.h,
            "score": round(b.score), "sharpness": round(f.sharp), "light": round(f.light), "eyes": b.eyes.name(), "eye_measure": f.eyes.map(round),
            "faces": people.as_ref().map(|v| v.iter().map(|a| area(a.times(1. / p.w as f64, 1. / p.h as f64))).collect::<Vec<_>>()),
            "subject": area(f.subject.0), "subject_by": if f.face.is_some() { "face" } else { "color and detail" }, "subject_sure": round(f.subject.1),
            "different_from_others": if *gap == f64::MAX { None } else { Some(round(*gap)) }, "why": why.join(", "),
        }));
        small.push(p.within(480));
    }
    files::save(&output.join("sheet.jpg"), &files::jpeg(&crate::sheet::grid(&small, 480, 3), 4_000_000)?.0)?;

    let mut notes = Vec::new();
    if sparse {
        notes.push("This video is very long, so only some of it was looked at. A short scene can have been missed. Choose a part of the video to look closer.".to_string());
    }
    if damaged > 0 {
        notes.push("Part of what you chose is damaged and could not be read properly, so it was left out.".into());
    }
    if !missed.is_empty() {
        let name = |s: &(usize, f64, f64)| {
            let f = &sources[s.0].footage;
            let file = f.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if f.duration == 0. { file } else { format!("{file} from {} to {}", clock(s.1), clock(s.2)) }
        };
        let more = if missed.len() > 3 { format!(" and {} more", missed.len() - 3) } else { String::new() };
        let why = if chosen.len() == count { "Ask for more pictures to see more scenes." } else { "Those parts were soft, dark, fading, or had closed eyes." };
        notes.push(format!("Nothing was picked from {}{more}. {why}", missed.iter().take(3).map(|s| name(s)).collect::<Vec<_>>().join(", ")));
    }
    if sources.iter().any(|s| s.footage.under.is_some()) {
        notes.push(UNDER.into());
    }
    if chosen.len() < count {
        notes.push(match chosen.len() {
            1 => format!("Only 1 picture was good and different enough. You asked for {count}."),
            n => format!("Only {n} pictures were good and different enough. You asked for {count}."),
        });
    }
    if !looked {
        notes.push("Studio could not look for faces on this computer, so check for people and closed eyes yourself.".into());
    }
    if sources.iter().any(|s| s.footage.hdr) {
        notes.push("HDR footage was brought down to normal color. Check that bright parts look right.".into());
    }
    Ok(json!({
        "preset": "pick", "frames": frames, "sheet": output.join("sheet.jpg"),
        "looked_at": looked_at, "compared_closely": compared, "shots": shots, "left_out": {"eyes_closing": blinks, "fading": blends, "blank": flat, "damaged": damaged},
        "faces_checked": looked, "notes": notes, "review_required": true,
        "people": "Before a picture with a person in it is used, that person's approval is needed. Faces from the side or partly hidden are not always found.",
        "original_preserved": sources.iter().all(|s| s.footage.untouched()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_that_keeps_returning_does_not_crowd_out_the_rest() {
        let look = |v: u8| measure::look(&Picture::new(64, 36, vec![v; 64 * 36 * 3]));
        let moment = |i: usize, score: f64, v: u8| Moment { source: 0, shot: i, time: i as f64 * 5., score, look: look(v) };
        let mut all: Vec<Moment> = (0..2000).map(|i| moment(i, 1.3 + (i % 7) as f64 * 0.01, 90)).collect();
        all.push(moment(2000, 0.9, 200));
        all.push(moment(2001, 0.8, 20));
        let kept = shortlist(all, 24);
        assert_eq!(kept.len(), 24);
        assert!([2000, 2001].iter().all(|s| kept.iter().any(|k| k.shot == *s)));
    }
}
