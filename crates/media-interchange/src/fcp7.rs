//! Final Cut Pro 7 XML ("xmeml"), the XML that Premiere Pro and Resolve import and export.
use crate::{
    model::*,
    paths::{file_name, from_url, to_url},
    time::{Rate, Time},
    xml::{Node, Writer},
};
use media_core::Result;
use std::collections::HashMap;

/// Bookkeeping that says nothing about the cut.
const QUIET: &[&str] = &["uuid", "updatebehavior", "masterclipid", "ismasterclip", "duration", "trackcount", "layerindex", "outputs", "numOutputChannels"];

/// Values that mean a setting is not in use.
fn unset(n: &Node) -> bool {
    matches!(n.text.trim(), "" | "FALSE" | "-1" | "none" | "square") && n.kids.iter().all(unset)
}

const NO_KEYS: &str = "This speed change has no keyframes that give its source frames, so they are worked out from the speed. Check the first frame";

/// Links are written on every clip in a group, so a huge group would make a huge file.
const MAX_LINKED: usize = 64;

fn int(n: &Node, key: &str) -> Result<Option<i64>> {
    match n.get(key) {
        None => Ok(None),
        Some(t) => match t.parse::<i64>() {
            Ok(v) if v.abs() < 1 << 40 => Ok(Some(v)),
            _ => Err(format!("This XML file has a {key} that is not a frame count: {}", t.chars().take(40).collect::<String>())),
        },
    }
}

fn rate(n: &Node) -> Result<Option<Rate>> {
    let Some(r) = n.kid("rate") else { return Ok(None) };
    let base = int(r, "timebase")?.filter(|b| (1..=1000).contains(b)).ok_or("This XML file has a frame rate that cannot be read")?;
    Ok(Some(Rate::ntsc(base as u32, r.get("ntsc").is_some_and(|t| t.eq_ignore_ascii_case("true")))))
}

fn on(n: &Node) -> bool {
    !n.get("enabled").is_some_and(|t| t.eq_ignore_ascii_case("false"))
}

fn leftovers(n: &Node, known: &[&str], clip: &str, tc: &str, report: &mut Report) {
    for k in &n.kids {
        if !unset(k) && !known.contains(&k.name.as_str()) && !QUIET.contains(&k.name.as_str()) {
            report.tally("dropped", format!("FCP7 XML setting \"{}\"", k.name), clip, tc);
        }
    }
}

/// Timecode of the first frame.
fn origin(n: &Node, fallback: Rate) -> Result<Option<(Rate, i64, bool)>> {
    let Some(t) = n.kid("timecode") else { return Ok(None) };
    let rate = rate(t)?.unwrap_or(fallback);
    let drop = t.get("displayformat").map_or(t.get("string").is_some_and(|s| s.contains(';')), |d| d == "DF") && rate.can_drop();
    let frame = match (int(t, "frame")?, t.get("string")) {
        (Some(f), _) => f,
        (None, Some(s)) => rate.parse(s, drop || s.contains(';'))?,
        _ => return Ok(None),
    };
    Ok(Some((rate, frame, drop)))
}

fn sequences<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
    for k in &n.kids {
        match k.name.as_str() {
            "sequence" => out.push(k),
            "project" | "bin" | "children" => sequences(k, out),
            _ => {}
        }
    }
}

fn loose(n: &Node) -> usize {
    n.kids.iter().filter(|k| k.name != "sequence").map(|k| (k.name == "clip") as usize + loose(k)).sum()
}

/// Every described file by id. The full description appears once, anywhere in the document, and other
/// clips refer to it by id alone.
fn describe<'a>(n: &'a Node, out: &mut HashMap<&'a str, &'a Node>) {
    if let Some(id) = n.attr("id").filter(|_| n.name == "file" && !n.kids.is_empty()) {
        let known = out.entry(id).or_insert(n);
        if known.get("pathurl").is_none() && n.get("pathurl").is_some() {
            *known = n;
        }
    }
    n.kids.iter().for_each(|k| describe(k, out));
}

struct Reader<'a> {
    line: Timeline,
    described: HashMap<&'a str, &'a Node>,
    files: HashMap<&'a str, usize>,
    /// Clip id to the lowest id it is linked with.
    links: HashMap<&'a str, u32>,
    report: &'a mut Report,
}

pub fn read(root: &Node, wanted: Option<&str>, report: &mut Report) -> Result<Timeline> {
    let mut all = vec![];
    sequences(root, &mut all);
    let name = |s: &Node| s.get("name").unwrap_or("").to_string();
    let seq = match wanted {
        Some(w) => all.iter().find(|s| name(s) == w).ok_or_else(|| format!("This file has no sequence called {w}"))?,
        None => all.first().ok_or("This XML file has no sequence")?,
    };
    for other in all.iter().filter(|s| !std::ptr::eq(**s, *seq)) {
        report.add("dropped", format!("Another sequence in the same file, \"{}\". Choose it by name to import it", name(other)), "", "");
    }
    let loose = loose(root);
    if loose > 0 {
        report.add("dropped", format!("{loose} library clips that are not in the timeline"), "", "");
    }
    let rate = rate(seq)?.ok_or("This sequence has no frame rate")?;
    let mut line = Timeline::new(name(seq), rate);
    match origin(seq, rate)? {
        Some((r, frame, drop)) => {
            line.start = rate.frames(r.time(frame))?.0;
            line.drop = drop && rate.can_drop();
        }
        None => report.add("note", "The sequence has no start timecode, so zero was used", "", ""),
    }
    let mut described = HashMap::new();
    describe(seq, &mut described);
    describe(root, &mut described);
    let mut r = Reader { line, described, files: HashMap::new(), links: HashMap::new(), report };
    leftovers(seq, &["name", "rate", "timecode", "media", "marker"], "", "", r.report);
    r.collect(seq);
    for m in seq.kids.iter().filter(|k| k.name == "marker") {
        let marker = marker(m, 0, "", r.report)?;
        r.line.markers.push(marker);
    }
    let media = seq.kid("media").ok_or("This sequence has no media")?;
    for part in &media.kids {
        let kind = match part.name.as_str() {
            "video" => Kind::Video,
            "audio" => Kind::Audio,
            _ => {
                leftovers(media, &["video", "audio"], "", "", r.report);
                continue;
            }
        };
        if let Some(c) = part.kid("format").and_then(|f| f.kid("samplecharacteristics")).filter(|_| kind == Kind::Video) {
            r.line.size = size(c)?;
            leftovers(c, &["width", "height", "rate", "codec", "colordepth"], "", "", r.report);
        }
        leftovers(part, &["track", "format"], "", "", r.report);
        for t in part.kids.iter().filter(|k| k.name == "track") {
            let track = r.track(t, kind)?;
            r.line.tracks.push(track);
        }
    }
    Ok(r.line)
}

fn size(n: &Node) -> Result<Option<(u32, u32)>> {
    let side = |k| Ok::<_, String>(int(n, k)?.and_then(|v| u32::try_from(v).ok()));
    Ok(side("width")?.zip(side("height")?))
}

fn marker(m: &Node, origin: i64, clip: &str, report: &mut Report) -> Result<Marker> {
    if m.kid("color").is_some() {
        report.tally("dropped", "Marker colors", clip, "");
    }
    leftovers(m, &["name", "comment", "in", "out", "color"], clip, "", report);
    let at = int(m, "in")?.unwrap_or(0);
    let out = int(m, "out")?.unwrap_or(-1);
    let text = |k| m.get(k).unwrap_or("").to_string();
    Ok(Marker { name: text("name"), note: text("comment"), color: String::new(), at: at - origin, duration: (out - at).max(0) })
}

impl<'a> Reader<'a> {
    /// Gather links first: a clip can be linked by one that comes later.
    fn collect(&mut self, n: &'a Node) {
        if n.name == "clipitem" {
            let refs: Vec<_> = n.kids.iter().filter(|k| k.name == "link").filter_map(|l| l.get("linkclipref")).collect();
            if refs.len() > 1 {
                let next = self.links.len() as u32 + 1;
                let group = refs.iter().find_map(|r| self.links.get(r)).copied().unwrap_or(next);
                for r in refs {
                    self.links.entry(r).or_insert(group);
                }
            }
        }
        n.kids.iter().for_each(|k| self.collect(k));
    }

    fn file(&mut self, n: &'a Node) -> Result<usize> {
        let own = rate(n)?;
        let start = origin(n, own.unwrap_or(self.line.rate))?;
        let path = n.get("pathurl").map(from_url);
        let name = n.get("name").map(String::from).or_else(|| path.as_deref().map(|p| file_name(p).into())).unwrap_or_default();
        if start.is_none() {
            self.report.tally("note", "The file has no start timecode, so its frames are counted from zero", &name, "");
        }
        let media = n.kid("media");
        let video = media.and_then(|m| m.kid("video"));
        let length = int(n, "duration")?.filter(|d| *d > 0);
        // One element may count every channel, or each channel may have an element of its own.
        let sound = media.into_iter().flat_map(|m| &m.kids).filter(|k| k.name == "audio");
        let mut channels = 0u32;
        for a in sound {
            channels = channels.saturating_add(int(a, "channelcount")?.and_then(|n| n.try_into().ok()).unwrap_or(0));
        }
        self.line.media.push(Media {
            reel: n.kid("timecode").and_then(|t| t.kid("reel")).and_then(|r| r.get("name")).map(String::from),
            start: Some(start.map_or(Time::ZERO, |(r, f, _)| r.time(f))),
            duration: length.map(|d| own.unwrap_or(self.line.rate).time(d)),
            rate: own,
            drop: start.map_or(self.line.drop && own.is_none_or(|r| r == self.line.rate), |s| s.2),
            video: video.is_some(),
            audio: media.is_some_and(|m| m.kid("audio").is_some()),
            size: video.and_then(|v| v.kid("samplecharacteristics")).map(size).transpose()?.flatten(),
            channels: Some(channels).filter(|n| *n > 0),
            path,
            name: name.clone(),
        });
        leftovers(n, &["name", "pathurl", "rate", "timecode", "media"], &name, "", self.report);
        Ok(self.line.media.len() - 1)
    }

    fn track(&mut self, t: &'a Node, kind: Kind) -> Result<Track> {
        let mut track = Track::new(kind);
        track.enabled = on(t);
        track.name = t.get("name").unwrap_or("").into();
        leftovers(t, &["name", "clipitem", "transitionitem", "generatoritem", "enabled", "outputchannelindex"], "", "", self.report);
        let seq = self.line.rate;
        let items: Vec<&Node> = t.kids.iter().filter(|k| k.name.ends_with("item")).collect();
        // Transition spans and the cut each one covers.
        let mut spans: Vec<Option<(i64, i64, i64)>> = vec![];
        for n in &items {
            spans.push(if n.name == "transitionitem" {
                let (Some(s), Some(e)) = (int(n, "start")?, int(n, "end")?) else {
                    return Err("This XML file has a transition without a position".into());
                };
                let cut = match n.get("alignment").unwrap_or("center") {
                    "start" | "start-black" => s,
                    "end" | "end-black" => e,
                    _ => s + (e - s) / 2,
                };
                Some((s, e.max(s), cut))
            } else {
                None
            });
        }
        let mut at = 0;
        for (i, n) in items.iter().enumerate() {
            let name = n.get("name").unwrap_or("").to_string();
            let near = |j: Option<usize>| j.and_then(|j| *spans.get(j)?);
            if let Some((s, e, cut)) = spans[i] {
                let tc = self.line.timecode(cut);
                track.push_gap(cut - at);
                at = at.max(cut);
                let effect = n.kid("effect");
                let name = effect.and_then(|e| e.get("name")).unwrap_or("Cross Dissolve").to_string();
                let lower = name.to_lowercase();
                let dissolve = lower.contains("dissolve") || lower.contains("cross fade") || lower.contains("constant");
                if effect.is_some_and(|e| e.kid("parameter").is_some()) {
                    self.report.tally("dropped", "Transition settings, such as softness or direction", "", tc);
                }
                track.items.push(Item::Transition(Transition { name, dissolve, before: at - s, after: e - at }));
                continue;
            }
            let own = rate(n)?.unwrap_or(seq);
            let (first, last) = (int(n, "in")?, int(n, "out")?);
            let (raw_start, raw_end) = (int(n, "start")?.unwrap_or(-1), int(n, "end")?.unwrap_or(-1));
            let (front, back) = (near(i.checked_sub(1)), near(Some(i + 1)));
            let source_length = first.zip(last).map(|(a, b)| b - a).filter(|n| *n > 0);
            // -1 means the edge lies under a transition: this clip runs to that transition's far side.
            let mut start = if raw_start >= 0 { raw_start } else { front.map_or(at, |f| f.0) };
            let mut end = match (raw_end, back) {
                (0.., _) => raw_end,
                (_, Some(b)) => b.1,
                _ => start + source_length.ok_or("This XML file has a clip without a length")?,
            };
            if raw_start < 0 && front.is_none() || raw_end < 0 && back.is_none() {
                self.report.add("note", "This clip has no exact position in the file, so it was placed after the clip before it", &name, self.line.timecode(start));
            }
            let cuts = (front.filter(|_| raw_start < 0).map_or(start, |f| f.2), back.filter(|_| raw_end < 0).map_or(end, |b| b.2));
            if source_length.is_some_and(|n| n != end - start && n == cuts.1 - cuts.0) {
                // Some apps leave the transition out of in and out.
                (start, end) = cuts;
            }
            if end < start {
                return Err("This XML file has a clip that ends before it starts".into());
            }
            // Trim both sides back to the cuts.
            let from = front.map_or(start, |f| f.2.max(start)).max(at);
            let to = back.map_or(end, |b| b.2.min(end));
            let tc = self.line.timecode(from);
            if to <= from {
                self.report.add("dropped", "A clip fully covered by the clips or transitions beside it", &name, tc);
                continue;
            }
            if start < at && front.is_none() {
                self.report.add("simplified", format!("This clip overlaps the one before it, so its first {} frames were trimmed", at - start), &name, &tc);
            }
            track.push_gap(from - at);
            at = to;
            let clip = self.clip(n, kind, name, own, start, end, from, to, first.unwrap_or(0), source_length)?;
            track.items.push(Item::Clip(clip));
        }
        Ok(track)
    }

    #[allow(clippy::too_many_arguments)]
    fn clip(&mut self, n: &'a Node, kind: Kind, name: String, own: Rate, start: i64, end: i64, from: i64, to: i64, first: i64, length: Option<i64>) -> Result<Clip> {
        let seq = self.line.rate;
        let tc = self.line.timecode(from);
        let file = n.kid("file");
        let mut media = None;
        if let Some(f) = file {
            media = match f.attr("id") {
                Some(id) if self.files.contains_key(id) => self.files.get(id).copied(),
                Some(id) => {
                    let found = self.described.get(id).copied().map(|d| self.file(d)).transpose()?;
                    self.files.extend(found.map(|i| (id, i)));
                    found
                }
                None => Some(self.file(f)?),
            };
            if media.is_none() {
                self.report.add("note", "This clip points to a file that is not described anywhere, so it is offline", &name, &tc);
            }
        }
        if n.name == "generatoritem" {
            let kind = n.kid("effect").and_then(|e| e.get("name")).unwrap_or("generator");
            self.report.add("dropped", format!("The title or generator \"{kind}\". An offline clip of the same length holds its place"), &name, &tc);
        } else if n.kid("sequence").is_some() || n.kid("multiclip").is_some() {
            self.report.add("dropped", "The contents of a nested sequence or multicam clip. An offline clip of the same length holds its place", &name, &tc);
        }
        let (mut speed, mut keys) = (Time::ONE, None);
        for f in n.kids.iter().filter(|k| k.name == "filter") {
            let Some(e) = f.kid("effect") else { continue };
            let label = e.get("name").unwrap_or("unnamed");
            if e.get("effectid") != Some("timeremap") {
                self.report.add("dropped", format!("Effect \"{label}\""), &name, &tc);
                continue;
            }
            if !on(f) {
                self.report.add("dropped", "A speed change that was turned off", &name, &tc);
                continue;
            }
            let parameter = |id: &str| e.kids.iter().filter(|p| p.name == "parameter").find(|p| p.get("parameterid") == Some(id));
            let value = |id: &str| parameter(id).and_then(|p| p.get("value"));
            if value("variablespeed").is_some_and(|v| v != "0" && !v.eq_ignore_ascii_case("false")) {
                self.report.add("simplified", "A speed ramp became one constant speed", &name, &tc);
            }
            match value("speed").and_then(Time::percent) {
                Some(s) => speed = s,
                None => self.report.add("dropped", "A speed change that could not be read", &name, &tc),
            }
            if value("reverse").is_some_and(|v| v.eq_ignore_ascii_case("true")) && speed.num > 0 {
                speed = Time::ZERO - speed;
            }
            // Two keyframes give the media frames at the clip's in and out points.
            let key = |flag: &str| {
                let k = parameter("graphdict")?.kids.iter().find(|k| k.name == "keyframe" && k.get(flag).is_some_and(|v| v.eq_ignore_ascii_case("true")))?;
                Time::decimal(k.get("when")?).zip(Time::decimal(k.get("value")?))
            };
            keys = key("speedkfin").zip(key("speedkfout"));
        }
        // in and out count at the clip's own rate, or at the sequence's when they match its length there.
        let span = end - start;
        let same = own == seq || length == Some(span);
        let unit = if same { seq } else { own };
        let consumed = length.map(|n| unit.time(n));
        let shown = seq.time(span);
        // With a speed change, in is in played frames when out - in matches the length shown.
        let retimed = speed != Time::ONE && length == Some(span);
        let scale = if retimed { speed.abs() } else { Time::ONE };
        let expected = if retimed { shown } else { shown * speed.abs() };
        if let Some(c) = consumed {
            let off = seq.frames((c - expected).abs())?.0;
            if off > 1 && speed.num != 0 {
                self.report.add("note", format!("Source and timeline lengths differ by {off} frames. The timeline length was used"), &name, &tc);
            }
        }
        let edge = |n: Option<i64>| n.map(|n| Time::new(n as i128, 1));
        match keys {
            None if retimed || speed.num < 0 => self.report.tally("note", NO_KEYS, &name, &tc),
            // Sure only when they sit on the in and out points and count the file's own frames.
            Some((a, b)) if edge(int(n, "in")?) != Some(a.0) || edge(length.map(|l| first + l)) != Some(b.0) || media.and_then(|m| self.line.media[m].rate).is_some_and(|r| r != unit) => {
                self.report.tally("note", "The speed keyframes of this clip do not match its in and out points or its file's frame rate. Check its first frame", &name, &tc);
            }
            _ => {}
        }
        let begin = media.and_then(|m| self.line.media[m].start).unwrap_or(Time::ZERO);
        let trimmed = if speed.num < 0 { end - to } else { from - start };
        let low = match keys {
            Some((a, b)) => (if b.1 < a.1 { b.1 } else { a.1 }) / unit.fps(),
            None => unit.time(first) * scale,
        };
        let mut clip = Clip::new(name, media, begin + low + seq.time(trimmed) * speed.abs(), to - from);
        clip.speed = speed;
        clip.enabled = on(n);
        clip.link = n.attr("id").and_then(|id| self.links.get(id)).copied();
        if let Some(s) = n.kid("sourcetrack") {
            clip.channel = int(s, "trackindex")?.and_then(|n| u32::try_from(n).ok()).filter(|_| kind == Kind::Audio);
        }
        for m in n.kids.iter().filter(|k| k.name == "marker") {
            let mut marker = marker(m, first, &clip.name, self.report)?;
            marker.at = seq.frames(unit.time(marker.at))?.0 - (from - start);
            marker.duration = seq.frames(unit.time(marker.duration))?.0;
            clip.markers.push(marker);
        }
        let known = ["name", "rate", "in", "out", "enabled", "start", "end", "file", "filter", "link", "marker", "sourcetrack", "sequence", "multiclip", "effect"];
        leftovers(n, &known, &clip.name, &tc, self.report);
        Ok(clip)
    }
}

fn write_rate(w: &mut Writer, rate: Rate) {
    w.start("rate", &[]);
    w.text("timebase", rate.nominal());
    w.text("ntsc", if rate.is_ntsc() { "TRUE" } else { "FALSE" });
    w.end();
}

fn write_timecode(w: &mut Writer, rate: Rate, frame: i64, drop: bool, reel: Option<&str>) {
    w.start("timecode", &[]);
    write_rate(w, rate);
    w.text("string", rate.timecode(frame, drop));
    w.text("frame", frame);
    w.text("displayformat", if drop { "DF" } else { "NDF" });
    if let Some(reel) = reel {
        w.start("reel", &[]);
        w.text("name", reel);
        w.end();
    }
    w.end();
}

fn write_marker(w: &mut Writer, m: &Marker, origin: i64) {
    w.start("marker", &[]);
    w.text("name", &m.name);
    w.text("comment", &m.note);
    w.text("in", origin + m.at);
    w.text("out", if m.duration > 0 { origin + m.at + m.duration } else { -1 });
    w.end();
}

fn write_size(w: &mut Writer, rate: Rate, size: Option<(u32, u32)>) {
    w.start("samplecharacteristics", &[]);
    write_rate(w, rate);
    if let Some((x, y)) = size {
        w.text("width", x);
        w.text("height", y);
    }
    w.end();
}

pub fn write(line: &Timeline, report: &mut Report) -> Result<String> {
    let rate = line.rate;
    if let Some(r) = [rate].into_iter().chain(line.media.iter().filter_map(|m| m.rate)).filter(|r| r.is_frames()).find(|r| r.den != 1 && !r.is_ntsc()) {
        return Err(format!("FCP7 XML cannot describe the frame rate {}", r.label()));
    }
    let extents = line.extents(report);
    // Links name the track and clip number of each partner.
    let mut links: HashMap<u32, Vec<(usize, Kind, usize, usize)>> = HashMap::new();
    let (mut id, mut seen) = (0, [0, 0]);
    for t in &line.tracks {
        seen[t.kind as usize] += 1;
        for (n, c) in t.items.iter().filter_map(Item::clip).enumerate() {
            id += 1;
            if let Some(l) = c.link {
                links.entry(l).or_default().push((id, t.kind, seen[t.kind as usize], n + 1));
            }
        }
    }
    links.retain(|_, l| l.len() > 1);
    let mut w = Writer::new("xmeml");
    w.start("xmeml", &[("version", "4".into())]);
    w.start("sequence", &[("id", "sequence-1".into())]);
    w.text("name", &line.name);
    w.text("duration", line.length());
    write_rate(&mut w, rate);
    write_timecode(&mut w, rate, line.start, line.drop, None);
    w.start("media", &[]);
    let mut written = vec![false; line.media.len()];
    // Ids count through all tracks in order, as the links above do.
    let mut firsts = vec![0];
    for t in &line.tracks {
        firsts.push(firsts[firsts.len() - 1] + t.items.iter().filter(|i| i.clip().is_some()).count());
    }
    for kind in [Kind::Video, Kind::Audio] {
        w.start(if kind == Kind::Video { "video" } else { "audio" }, &[]);
        if kind == Kind::Video {
            w.start("format", &[]);
            write_size(&mut w, rate, line.size);
            w.end();
        }
        for (t, track) in line.tracks.iter().enumerate().filter(|t| t.1.kind == kind) {
            let mut id = firsts[t];
            w.start("track", &[]);
            for (i, at, item) in track.placed() {
                match item {
                    Item::Gap(_) => {}
                    Item::Transition(t) => write_transition(&mut w, line, track, i, at, t, report),
                    Item::Clip(c) => {
                        id += 1;
                        write_clip(&mut w, line, track, (i, at, c), id, &extents, &mut written, &links, report)?;
                    }
                }
            }
            w.text("enabled", if track.enabled { "TRUE" } else { "FALSE" });
            w.text("locked", "FALSE");
            w.end();
            if !track.name.is_empty() {
                report.tally("dropped", "Track names", "", line.timecode(0));
            }
        }
        w.end();
    }
    w.end();
    for m in &line.markers {
        write_marker(&mut w, m, 0);
        if !m.color.is_empty() {
            report.tally("dropped", "Marker colors", "", line.timecode(m.at));
        }
    }
    if line.size.is_none() {
        report.add("note", "The frame size is unknown, so the other app will choose one", "", "");
    }
    kept(line, line.clips().count(), line.transitions(), line.marks(), report);
    Ok(w.finish())
}

fn write_transition(w: &mut Writer, line: &Timeline, track: &Track, i: usize, at: i64, t: &Transition, report: &mut Report) {
    let solid = |j: Option<usize>| j.and_then(|j| track.items.get(j)).is_some_and(|i| i.clip().is_some());
    let alignment = match (solid(i.checked_sub(1)), solid(Some(i + 1))) {
        (false, true) if t.before == 0 => "start-black",
        (true, false) if t.after == 0 => "end-black",
        _ if t.before == 0 => "start",
        _ if t.after == 0 => "end",
        _ => "center",
    };
    let tc = line.timecode(at);
    if alignment == "center" && t.before != (t.before + t.after) / 2 {
        report.add("simplified", "FCP7 XML has no uneven transitions. The cut under this one is centered and the picture is the same", "", &tc);
    }
    t.flatten(&tc, report);
    let (name, id, kind) = match track.kind {
        Kind::Video => ("Cross Dissolve", "Cross Dissolve", "video"),
        Kind::Audio => ("Cross Fade (+3dB)", "KGAudioTransCrossFade3dB", "audio"),
    };
    w.start("transitionitem", &[]);
    write_rate(w, line.rate);
    w.text("start", at - t.before);
    w.text("end", at + t.after);
    w.text("alignment", alignment);
    w.start("effect", &[]);
    w.text("name", name);
    w.text("effectid", id);
    w.text("effecttype", "transition");
    w.text("mediatype", kind);
    w.end();
    w.end();
}

#[allow(clippy::too_many_arguments)]
fn write_clip(
    w: &mut Writer,
    line: &Timeline,
    track: &Track,
    (i, at, c): (usize, i64, &Clip),
    id: usize,
    extents: &[(Time, Time)],
    written: &mut [bool],
    links: &HashMap<u32, Vec<(usize, Kind, usize, usize)>>,
    report: &mut Report,
) -> Result<()> {
    let (rate, tc) = (line.rate, line.timecode(at));
    let (front, back) = track.around(i);
    let (mut before, after) = (front.map_or(0, |t| t.before), back.map_or(0, |t| t.after));
    let begin = c.media.map_or(Time::ZERO, |m| extents[m].0);
    let mut speed = c.speed;
    if speed.num == 0 {
        report.add("dropped", "A freeze frame. The clip plays at normal speed instead", &c.name, &tc);
        speed = Time::ONE;
    }
    // Source positions count played frames, so they scale with the speed.
    let place = |before| rate.frames((Clip { speed, ..c.clone() }.low(rate, before, after) - begin) / speed.abs());
    let (mut first, mut exact) = place(before)?;
    if first < 0 && before > 0 {
        report.add("note", "The file has too few spare frames before the cut for this transition", &c.name, &tc);
        before = 0;
        (first, exact) = place(0)?;
    }
    if !exact {
        report.tally("simplified", "A source position between frames was rounded to the nearest frame", &c.name, &tc);
    }
    if speed != Time::ONE {
        report.tally("note", NO_KEYS, &c.name, &tc);
    }
    let shown = before + c.duration + after;
    w.start("clipitem", &[("id", format!("clipitem-{id}"))]);
    w.text("name", &c.name);
    w.text("enabled", if c.enabled { "TRUE" } else { "FALSE" });
    let whole = c.media.map_or(Time::ZERO, |m| extents[m].1);
    w.text("duration", rate.frames(whole / speed.abs())?.0.max(first + shown));
    write_rate(w, rate);
    // -1 says the edge is under the transition beside it.
    w.text("start", if front.is_some() && before == front.map_or(0, |t| t.before) { -1 } else { at });
    w.text("end", if back.is_some() { -1 } else { at + c.duration });
    w.text("in", first);
    w.text("out", first + shown);
    if let Some(i) = c.media {
        let (m, key) = (&line.media[i], format!("file-{}", i + 1));
        if std::mem::replace(&mut written[i], true) {
            w.empty("file", &[("id", key)]);
        } else {
            let own = m.rate.unwrap_or(rate);
            w.start("file", &[("id", key)]);
            w.text("name", &m.name);
            if let Some(path) = &m.path {
                w.text("pathurl", to_url(path, "localhost"));
            }
            write_rate(w, own);
            w.text("duration", own.frames(extents[i].1)?.0);
            write_timecode(w, own, own.frames(begin)?.0, m.drop && own.can_drop(), m.reel.as_deref());
            w.start("media", &[]);
            if m.video || !m.audio {
                w.start("video", &[]);
                write_size(w, own, m.size);
                w.end();
            }
            if m.audio {
                w.start("audio", &[]);
                if m.channels.is_none() {
                    report.tally("note", "The number of sound channels is unknown, so 2 was written", &m.name, "");
                }
                w.text("channelcount", m.channels.unwrap_or(2));
                w.end();
            }
            w.end();
            w.end();
        }
    } else {
        report.add("note", "This clip has no media, so it will be offline", &c.name, &tc);
    }
    if track.kind == Kind::Audio {
        w.start("sourcetrack", &[]);
        w.text("mediatype", "audio");
        w.text("trackindex", c.channel.unwrap_or(1));
        w.end();
    }
    if speed != Time::ONE {
        let percent = speed.abs() * Time::new(100, 1);
        let text = format!("{:.4}", percent.f64());
        if Time::decimal(&text) != Some(percent) {
            report.add("simplified", format!("The speed was rounded to {text}%"), &c.name, &tc);
        }
        w.start("filter", &[]);
        w.start("effect", &[]);
        w.text("name", "Time Remap");
        w.text("effectid", "timeremap");
        w.text("effectcategory", "motion");
        w.text("effecttype", "motion");
        w.text("mediatype", if track.kind == Kind::Video { "video" } else { "audio" });
        let text = text.trim_end_matches('0').trim_end_matches('.');
        let reverse = if speed.num < 0 { "TRUE" } else { "FALSE" };
        for (id, value) in [("variablespeed", "0"), ("speed", text), ("reverse", reverse), ("frameblending", "FALSE")] {
            w.start("parameter", &[]);
            w.text("parameterid", id);
            w.text("name", id);
            w.text("value", value);
            w.end();
        }
        w.end();
        w.end();
    }
    for m in &c.markers {
        write_marker(w, m, first + before);
        if !m.color.is_empty() {
            report.tally("dropped", "Marker colors", &c.name, &tc);
        }
    }
    let group = c.link.and_then(|l| links.get(&l)).map_or(&[][..], Vec::as_slice);
    if group.len() > MAX_LINKED {
        report.tally("dropped", format!("A link between more than {MAX_LINKED} clips. Clips keep their positions"), &c.name, &tc);
    }
    for (id, kind, track, clip) in group.iter().filter(|_| group.len() <= MAX_LINKED) {
        w.start("link", &[]);
        w.text("linkclipref", format!("clipitem-{id}"));
        w.text("mediatype", if *kind == Kind::Video { "video" } else { "audio" });
        w.text("trackindex", track);
        w.text("clipindex", clip);
        w.end();
    }
    w.end();
    Ok(())
}
