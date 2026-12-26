//! One small timeline that every format is read into and written from.
use crate::time::{Rate, Time};
use media_core::Result;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

/// Positions and lengths are whole frames at `rate`, counted from the start of the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub name: String,
    pub rate: Rate,
    pub drop: bool,
    /// The timecode of the first frame, as a frame count.
    pub start: i64,
    pub size: Option<(u32, u32)>,
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub media: Vec<Media>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub kind: Kind,
    pub name: String,
    pub enabled: bool,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Clip(Clip),
    Gap(i64),
    /// Sits on the cut between its neighbours and takes no time of its own.
    Transition(Transition),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub media: Option<usize>,
    /// Earliest source moment used, in the media's own timecode, as seconds.
    pub source: Time,
    pub duration: i64,
    /// Source time used for each second shown. Negative is reverse, zero is a freeze.
    pub speed: Time,
    pub enabled: bool,
    pub markers: Vec<Marker>,
    /// Clips that share a number move together.
    pub link: Option<u32>,
    pub channel: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub name: String,
    pub dissolve: bool,
    /// Frames before and after the cut.
    pub before: i64,
    pub after: i64,
}

impl Transition {
    /// For formats that can only name a plain dissolve: say so when this one was something else.
    pub fn flatten(&self, tc: &str, report: &mut Report) {
        let name = self.name.to_lowercase();
        if !self.dissolve || !["", "fade", "smpte_dissolve"].contains(&name.as_str()) && !name.starts_with("cross ") {
            report.add("simplified", format!("The transition \"{}\" was written as a plain dissolve", self.name), "", tc);
        }
    }
}

/// `at` counts from the start of the timeline or clip that holds the marker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marker {
    pub name: String,
    pub note: String,
    pub color: String,
    pub at: i64,
    pub duration: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub name: String,
    /// A plain path, or the original address when it is not a file.
    pub path: Option<String>,
    pub reel: Option<String>,
    /// Timecode of the first frame, as seconds. None when the source format does not say.
    pub start: Option<Time>,
    pub duration: Option<Time>,
    pub rate: Option<Rate>,
    pub drop: bool,
    pub video: bool,
    pub audio: bool,
    pub size: Option<(u32, u32)>,
    /// Sound channels in the file, when the source says.
    pub channels: Option<u32>,
}

impl Item {
    pub fn length(&self) -> i64 {
        match self {
            Item::Clip(c) => c.duration,
            Item::Gap(n) => *n,
            Item::Transition(_) => 0,
        }
    }
    pub fn transition(&self) -> Option<&Transition> {
        if let Item::Transition(t) = self { Some(t) } else { None }
    }
    pub fn clip(&self) -> Option<&Clip> {
        if let Item::Clip(c) = self { Some(c) } else { None }
    }
}

impl Clip {
    pub fn new(name: impl Into<String>, media: Option<usize>, source: Time, duration: i64) -> Clip {
        Clip {
            name: name.into(),
            media,
            source,
            duration,
            speed: Time::ONE,
            enabled: true,
            markers: vec![],
            link: None,
            channel: None,
        }
    }

    /// Seconds of source used.
    pub fn used(&self, rate: Rate) -> Time {
        rate.time(self.duration) * self.speed.abs()
    }

    /// Lowest source moment once the clip is shown `before` frames earlier and `after` later.
    pub fn low(&self, rate: Rate, before: i64, after: i64) -> Time {
        self.source - rate.time(if self.speed.num < 0 { after } else { before }) * self.speed.abs()
    }
}

impl Track {
    pub fn new(kind: Kind) -> Track {
        Track { kind, name: String::new(), enabled: true, items: vec![] }
    }

    pub fn length(&self) -> i64 {
        self.items.iter().map(Item::length).sum()
    }

    /// Each item with its position.
    pub fn placed(&self) -> impl Iterator<Item = (usize, i64, &Item)> {
        let mut at = 0;
        self.items.iter().enumerate().map(move |(i, item)| {
            let here = at;
            at += item.length();
            (i, here, item)
        })
    }

    /// The transitions on the front and back cut of an item.
    pub fn around(&self, i: usize) -> (Option<&Transition>, Option<&Transition>) {
        let front = i.checked_sub(1).and_then(|i| self.items[i].transition());
        (front, self.items.get(i + 1).and_then(Item::transition))
    }

    pub fn push_gap(&mut self, frames: i64) {
        match self.items.last_mut() {
            _ if frames <= 0 => {}
            Some(Item::Gap(n)) => *n += frames,
            _ => self.items.push(Item::Gap(frames)),
        }
    }
}

impl Timeline {
    pub fn new(name: impl Into<String>, rate: Rate) -> Timeline {
        Timeline {
            name: name.into(),
            rate,
            drop: false,
            start: 0,
            size: None,
            tracks: vec![],
            markers: vec![],
            media: vec![],
        }
    }

    pub fn timecode(&self, at: i64) -> String {
        self.rate.timecode(self.start + at, self.drop)
    }

    pub fn length(&self) -> i64 {
        self.tracks.iter().map(Track::length).max().unwrap_or(0)
    }

    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|t| t.items.iter().filter_map(Item::clip))
    }
    pub fn transitions(&self) -> usize {
        self.tracks.iter().flat_map(|t| &t.items).filter(|i| i.transition().is_some()).count()
    }
    pub fn marks(&self) -> usize {
        self.markers.len() + self.clips().map(|c| c.markers.len()).sum::<usize>()
    }

    /// First frame and length of each file. Formats that need them get a stated assumption when the
    /// source left them out.
    pub fn extents(&self, report: &mut Report) -> Vec<(Time, Time)> {
        let mut used: Vec<Option<(Time, Time)>> = vec![None; self.media.len()];
        for track in &self.tracks {
            for (i, _, item) in track.placed() {
                let Item::Clip(c) = item else { continue };
                let Some(m) = c.media else { continue };
                let (front, back) = track.around(i);
                let (before, after) = (front.map_or(0, |t| t.before), back.map_or(0, |t| t.after));
                let low = c.low(self.rate, before, after);
                let high = low + self.rate.time(before + c.duration + after) * c.speed.abs();
                let slot = used[m].get_or_insert((low, high));
                slot.0 = if low < slot.0 { low } else { slot.0 };
                slot.1 = if high > slot.1 { high } else { slot.1 };
            }
        }
        let pairs = self.media.iter().zip(used);
        pairs
            .map(|(m, used)| {
                let (low, high) = used.unwrap_or((Time::ZERO, Time::ZERO));
                let start = m.start.unwrap_or_else(|| {
                    let rate = m.rate.unwrap_or(self.rate);
                    let hour = rate.time(rate.day(m.drop) / 24);
                    let hours = low / hour;
                    let start = hour * Time::new(hours.num.div_euclid(hours.den.max(1)), 1);
                    let tc = rate.frames(start).map(|f| rate.timecode(f.0, m.drop)).unwrap_or_default();
                    report.add("note", format!("The source does not say where this file's timecode starts, so {tc} was assumed. If the picture is offset after import, set the file's real start"), &m.name, "");
                    start
                });
                let length = m.duration.unwrap_or_else(|| {
                    report.tally("note", "The source does not give this file's full length, so only the part in use is described", &m.name, "");
                    if high > start { high - start } else { Time::ZERO }
                });
                (start, length)
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// kept, simplified, dropped or note.
    pub action: &'static str,
    pub what: String,
    pub clip: String,
    pub timecode: String,
    /// More than 1 when the same thing happened again.
    pub count: usize,
    /// Clip and timecode of each time after the first.
    pub also: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub entries: Vec<Entry>,
    seen: HashMap<(&'static str, String), usize>,
}

impl Report {
    pub fn add(&mut self, action: &'static str, what: impl Into<String>, clip: &str, timecode: impl Into<String>) {
        let entry = Entry { action, what: what.into(), clip: clip.into(), timecode: timecode.into(), count: 1, also: vec![] };
        self.entries.push(entry);
    }

    /// For small things that repeat on many clips: one line that lists them all.
    pub fn tally(&mut self, action: &'static str, what: impl Into<String>, clip: &str, timecode: impl Into<String>) {
        let what = what.into();
        if let Some(&i) = self.seen.get(&(action, what.clone())) {
            self.entries[i].count += 1;
            self.entries[i].also.push((clip.into(), timecode.into()));
            return;
        }
        self.seen.insert((action, what.clone()), self.entries.len());
        self.add(action, what, clip, timecode);
    }

    pub fn append(&mut self, other: Report) {
        self.entries.extend(other.entries);
        self.seen.clear();
    }

    pub fn has(&self, action: &str, words: &str) -> bool {
        self.entries.iter().any(|e| e.action == action && e.what.contains(words))
    }

    pub fn json(&self) -> Value {
        self.entries
            .iter()
            .map(|e| json!({"action": e.action, "what": e.what, "clip": e.clip, "timecode": e.timecode, "count": e.count, "also": e.also}))
            .collect()
    }

    pub fn counts(&self) -> Value {
        let n = |a| self.entries.iter().filter(|e| e.action == a).map(|e| e.count).sum::<usize>();
        json!({"kept": n("kept"), "simplified": n("simplified"), "dropped": n("dropped"), "note": n("note")})
    }
}

/// A run of items that belongs at one position, for formats that store positions and not gaps.
pub struct Run {
    pub kind: Kind,
    pub lane: i64,
    pub at: i64,
    pub items: Vec<Item>,
}

/// Turn positioned runs into tracks. Runs that overlap in one lane go to another track, so none is lost.
pub fn lay(mut runs: Vec<Run>, line: &mut Timeline, report: &mut Report) -> Result<()> {
    let order = |r: &Run| match r.kind {
        Kind::Video => (0, r.lane, false),
        Kind::Audio => (1, r.lane.abs(), r.lane > 0),
    };
    runs.sort_by_key(|r| (order(r), r.at));
    let mut lane = None;
    let mut open: Vec<(usize, i64)> = vec![];
    for run in runs {
        if run.at < 0 {
            return Err("This file places a clip before the start of its timeline".into());
        }
        if lane != Some(order(&run)) {
            lane = Some(order(&run));
            open.clear();
        }
        let slot = open.iter().position(|o| o.1 <= run.at).unwrap_or_else(|| {
            if !open.is_empty() {
                let name = run.items.iter().find_map(Item::clip).map_or("", |c| &c.name);
                report.add("note", "Overlaps another clip in the same place, so it was put on a track of its own", name, line.timecode(run.at));
            }
            line.tracks.push(Track::new(run.kind));
            open.push((line.tracks.len() - 1, 0));
            open.len() - 1
        });
        if line.tracks.len() > 1000 {
            return Err("This timeline needs more than 1,000 tracks".into());
        }
        let (index, end) = open[slot];
        let track = &mut line.tracks[index];
        track.push_gap(run.at - end);
        open[slot].1 = run.at + run.items.iter().map(Item::length).sum::<i64>();
        track.items.extend(run.items);
    }
    Ok(())
}

/// Checks every reader shares: times in range, transitions that fit, media rates and handles.
pub fn finish(line: &mut Timeline, report: &mut Report) -> Result<()> {
    let (rate, start, drop) = (line.rate, line.start, line.drop);
    let tc = |at: i64| rate.timecode(start + at, drop);
    if line.tracks.iter().any(|t| t.items.iter().any(|i| i.length() < 0) || t.length() > 1 << 42) {
        return Err("This file holds a time that is out of range".into());
    }
    for track in &mut line.tracks {
        track.items.retain(|i| !matches!(i, Item::Gap(0)));
        let mut at = 0;
        for i in 0..track.items.len() {
            let limit = |j: Option<usize>| j.and_then(|j| track.items.get(j)).map_or(0, Item::length);
            let (front, back) = (limit(i.checked_sub(1)), limit(Some(i + 1)));
            // A fade at either end of a track has nothing on its other side.
            if let Item::Transition(t) = &mut track.items[i] {
                let (before, after) = (t.before.clamp(0, front), t.after.clamp(0, back));
                if (before, after) != (t.before, t.after) {
                    let what = format!("The transition \"{}\" was longer than the clips beside it and was shortened from {} to {} frames", t.name, t.before.saturating_add(t.after), before + after);
                    report.add("simplified", what, "", tc(at));
                    (t.before, t.after) = (before, after);
                }
            }
            at += track.items[i].length();
        }
        track.items.retain(|i| i.transition().is_none_or(|t| t.before + t.after > 0));
    }
    let mut said = vec![false; line.media.len()];
    for track in &mut line.tracks {
        let mut at = 0;
        for item in &mut track.items {
            if let Item::Clip(c) = item {
                let (speed, exact) = c.speed.fit_speed()?;
                c.speed = speed;
                if !exact {
                    report.tally("simplified", "A speed was rounded to a ten-thousandth of a percent", &c.name, tc(at));
                }
                let (source, exact) = c.source.fit(rate)?;
                c.source = source;
                if !exact {
                    report.tally("simplified", "A source position was rounded to a hundredth of a frame", &c.name, tc(at));
                }
            }
            at += item.length();
        }
    }
    for track in &line.tracks {
        for (i, at, item) in track.placed() {
            let Item::Clip(c) = item else { continue };
            let Some(m) = c.media.and_then(|m| line.media.get(m)) else { continue };
            if let Some(r) = m.rate.filter(|r| *r != rate && track.kind == Kind::Video) {
                if !std::mem::replace(&mut said[c.media.unwrap()], true) {
                    report.add("note", format!("Runs at {} in a {} timeline. Each app converts the rate its own way, so check motion", r.label(), rate.label()), &c.name, tc(at));
                }
            }
            let (Some(first), Some(length)) = (m.start, m.duration) else { continue };
            let past = |before, after| {
                let low = c.low(rate, before, after);
                low < first || low + rate.time(before + c.duration + after) * c.speed.abs() > first + length
            };
            let (front, back) = track.around(i);
            if past(0, 0) {
                report.add("note", "Uses frames outside the length given for its file", &c.name, tc(at));
            } else if past(front.map_or(0, |t| t.before), back.map_or(0, |t| t.after)) {
                report.add("note", "The file has too few spare frames for the transition beside this clip", &c.name, tc(at));
            }
        }
    }
    Ok(())
}

/// The lines every report opens with once a file is written.
pub fn kept(line: &Timeline, clips: usize, transitions: usize, markers: usize, report: &mut Report) {
    let drop = if line.drop { "drop-frame" } else { "non-drop" };
    report.add("kept", format!("{clips} of {} clips, with their timeline positions and source ranges", line.clips().count()), "", "");
    for (what, found, all) in [("transitions", transitions, line.transitions()), ("markers", markers, line.marks())] {
        if all > 0 {
            report.add("kept", format!("{found} of {all} {what}"), "", "");
        }
    }
    report.add("kept", format!("Timeline rate {} and start {} ({drop})", line.rate.label(), line.timecode(0)), "", "");
}
