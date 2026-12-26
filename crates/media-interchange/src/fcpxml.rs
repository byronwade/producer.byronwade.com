//! Final Cut Pro's FCPXML, written as version 1.10.
use crate::{
    model::*,
    paths::{file_name, from_url, to_url},
    time::{Rate, Time},
    xml::{Node, Writer},
};
use media_core::Result;
use std::collections::HashMap;

/// "1001/30000s", "5s" or "1.5s" as exact seconds.
fn time(text: &str) -> Result<Time> {
    let bad = || format!("\"{}\" is not a time", text.chars().take(40).collect::<String>());
    let body = text.trim().strip_suffix('s').ok_or_else(bad)?;
    let t = match body.split_once('/') {
        Some((a, b)) => Time::new(a.parse::<i64>().map_err(|_| bad())? as i128, b.parse::<i64>().map_err(|_| bad())? as i128),
        None => Time::decimal(body).ok_or_else(bad)?,
    };
    t.ok()
}

fn at(n: &Node, key: &str) -> Result<Option<Time>> {
    n.attr(key).map(time).transpose()
}

fn seconds(t: Time) -> String {
    if t.den == 1 { format!("{}s", t.num) } else { format!("{}/{}s", t.num, t.den) }
}

const STORY: &[&str] = &["clip", "asset-clip", "video", "audio", "ref-clip", "sync-clip", "mc-clip", "title", "caption", "audition", "gap", "spine"];

/// Frame rate and frame size.
type Shape = (Option<Rate>, Option<(u32, u32)>);

struct Reader<'a> {
    line: Timeline,
    rate: Rate,
    formats: HashMap<&'a str, Shape>,
    assets: HashMap<&'a str, usize>,
    effects: HashMap<&'a str, &'a str>,
    runs: Vec<Run>,
    links: u32,
    report: &'a mut Report,
}

fn projects<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
    for k in &n.kids {
        match k.name.as_str() {
            "project" => out.push(k),
            "library" | "event" => projects(k, out),
            _ => {}
        }
    }
}

pub fn read(root: &Node, wanted: Option<&str>, report: &mut Report) -> Result<Timeline> {
    let mut all = vec![];
    projects(root, &mut all);
    let loose = root.kids.iter().chain(root.kids.iter().filter(|k| k.name == "library").flat_map(|l| &l.kids)).filter(|k| k.name == "event");
    let loose = loose.flat_map(|e| &e.kids).filter(|k| STORY.contains(&k.name.as_str())).count();
    if loose > 0 {
        report.add("dropped", format!("{loose} library clips that are not in the timeline"), "", "");
    }
    let name = |p: &Node| p.attr("name").unwrap_or("").to_string();
    let project = match wanted {
        Some(w) => all.iter().find(|p| name(p) == w).ok_or_else(|| format!("This file has no project called {w}"))?,
        None => all.first().ok_or("This FCPXML file has no project with a timeline")?,
    };
    for other in all.iter().filter(|p| !std::ptr::eq(**p, *project)) {
        report.add("dropped", format!("Another project in the same file, \"{}\". Choose it by name to import it", name(other)), "", "");
    }
    let seq = project.kid("sequence").ok_or("This project has no timeline")?;
    let mut formats = HashMap::new();
    let resources: Vec<&Node> = root.kid("resources").map(|r| r.kids.iter().collect()).unwrap_or_default();
    for f in resources.iter().filter(|r| r.name == "format") {
        let rate = match at(f, "frameDuration")? {
            Some(t) => {
                let fps = (Time::ONE / t).ok()?;
                let ok = fps.num > 0 && fps.num <= 400_000;
                Some(ok.then(|| Rate::new(fps.num as u32, fps.den as u32)).ok_or("This FCPXML file has a frame rate that cannot be read")?)
            }
            None => None,
        };
        let side = |k| f.attr(k).and_then(|v| v.parse().ok());
        formats.insert(f.attr("id").unwrap_or(""), (rate, side("width").zip(side("height"))));
    }
    let (rate, size) = seq.attr("format").and_then(|f| formats.get(f)).copied().unwrap_or_default();
    let rate = rate.ok_or("This FCPXML file does not describe its timeline's frame rate")?;
    let mut line = Timeline::new(name(project), rate);
    line.size = size;
    line.drop = seq.attr("tcFormat") == Some("DF") && rate.can_drop();
    line.start = rate.frames(at(seq, "tcStart")?.unwrap_or(Time::ZERO))?.0;
    let mut r = Reader { line, rate, formats, assets: HashMap::new(), effects: HashMap::new(), runs: vec![], links: 0, report };
    for n in resources {
        match n.name.as_str() {
            "asset" => r.asset(n)?,
            "effect" => {
                r.effects.insert(n.attr("id").unwrap_or(""), n.attr("name").unwrap_or("unnamed"));
            }
            _ => {}
        }
    }
    let spine = seq.kid("spine").ok_or("This project has no timeline")?;
    for k in seq.kids.iter().filter(|k| k.name != "spine") {
        r.report.tally("dropped", format!("FCPXML timeline {}", k.name), "", "");
    }
    r.spine(spine, 0, 0)?;
    let runs = std::mem::take(&mut r.runs);
    lay(runs, &mut r.line, r.report)?;
    Ok(r.line)
}

impl<'a> Reader<'a> {
    fn asset(&mut self, n: &'a Node) -> Result<()> {
        let mut reps = n.kids.iter().filter(|k| k.name == "media-rep");
        let main = reps.clone().find(|r| r.attr("kind") != Some("proxy-media")).or_else(|| reps.next());
        let path = main.and_then(|r| r.attr("src")).or(n.attr("src")).map(from_url);
        let (rate, size) = n.attr("format").and_then(|f| self.formats.get(f)).copied().unwrap_or_default();
        let name = n.attr("name").map(String::from).or_else(|| path.as_deref().map(|p| file_name(p).into())).unwrap_or_default();
        if n.kids.iter().any(|k| k.attr("kind") == Some("proxy-media")) {
            self.report.tally("dropped", "Proxy media. The original file is used", &name, "");
        }
        self.assets.insert(n.attr("id").unwrap_or(""), self.line.media.len());
        self.line.media.push(Media {
            name,
            path,
            reel: None,
            start: Some(at(n, "start")?.unwrap_or(Time::ZERO)),
            // Zero means a still, which has no length of its own.
            duration: at(n, "duration")?.filter(|d| d.num > 0),
            rate,
            // Clips say which it is. Until one does, follow the timeline.
            drop: self.line.drop && rate.is_none_or(|r| r == self.rate),
            video: n.attr("hasVideo") == Some("1") || n.attr("hasVideo").is_none() && n.attr("hasAudio").is_none(),
            audio: n.attr("hasAudio") == Some("1"),
            size,
            channels: n.attr("audioChannels").and_then(|c| c.parse().ok()).filter(|c| *c > 0),
        });
        Ok(())
    }

    fn frame(&mut self, t: Time, clip: &str) -> Result<i64> {
        let (f, exact) = self.rate.frames(t)?;
        if !exact {
            let tc = self.line.timecode(f);
            self.report.tally("simplified", "An edit between timeline frames was moved to the nearest frame", clip, tc);
        }
        Ok(f)
    }

    /// Items one after another. Pictures and sound become separate tracks.
    fn spine(&mut self, spine: &'a Node, lane: i64, base: i64) -> Result<()> {
        // offset counts in the parent's time, which starts at tcStart for the main storyline. Some files
        // count from zero instead, which shows in the first offset given.
        let zero = if lane == 0 { self.rate.time(self.line.start) } else { Time::ZERO };
        let origin = spine.kids.iter().filter(|k| k.name != "transition").find_map(|k| k.attr("offset")).map(time).transpose()?;
        let zero = if origin.is_some_and(|o| o < zero) { Time::ZERO } else { zero };
        let mut picture = vec![];
        let mut sound = vec![];
        // Whole frames so far, and the exact end of the last item, so rounding is not taken for an overlap.
        let (mut pos, mut ended) = (0, Time::ZERO);
        for k in &spine.kids {
            let name = k.attr("name").unwrap_or("").to_string();
            let length = at(k, "duration")?;
            if k.name == "transition" {
                let length = length.ok_or("This FCPXML file has a transition without a length")?;
                let start = at(k, "offset")?.map(|t| self.rate.frames(t - zero)).transpose()?.map(|f| f.0);
                let frames = self.frame(length, &name)?;
                let before = start.map_or(frames / 2, |s| pos - s);
                let lower = name.to_lowercase();
                let effect = k.kid("filter-video").and_then(|f| f.attr("ref")).and_then(|r| self.effects.get(r)).unwrap_or(&"");
                let dissolve = name.is_empty() || lower.contains("dissolve") || lower.contains("cross fade") || effect.to_lowercase().contains("dissolve");
                if k.kids.iter().any(|f| f.kids.iter().any(|p| p.name == "param" || p.name == "data")) {
                    self.report.tally("dropped", "Transition settings, such as softness or direction", "", self.line.timecode(base + pos));
                }
                let t = Transition { name: if name.is_empty() { "Cross Dissolve".into() } else { name }, dissolve, before, after: frames - before };
                sound.push(Item::Transition(Transition { name: "Cross Fade".into(), dissolve: true, ..t.clone() }));
                picture.push(Item::Transition(t));
                continue;
            }
            let duration = length.or_else(|| self.media(k).and_then(|m| self.line.media[m].duration));
            let Some(duration) = duration else {
                self.report.add("dropped", format!("A {} without a length", k.name), &name, self.line.timecode(base + pos));
                continue;
            };
            let offset = at(k, "offset")?.map(|o| o - zero);
            if let Some(offset) = offset {
                let start = self.frame(offset, &name)?;
                if start > pos {
                    picture.push(Item::Gap(start - pos));
                    sound.push(Item::Gap(start - pos));
                    pos = start;
                } else if start < pos && offset < ended {
                    let what = format!("This clip overlaps the one before it, so it was moved {} frames later", pos - start);
                    self.report.add("simplified", what, &name, self.line.timecode(base + pos));
                }
            }
            ended = offset.filter(|o| *o >= ended).unwrap_or(ended) + duration;
            let end = self.frame(self.rate.time(pos) + duration, &name)?;
            let (p, s) = self.item(k, base + pos, end - pos)?;
            pos = end;
            picture.push(p);
            sound.push(s);
        }
        // Sound only fades where there is sound, whatever the picture does.
        for i in 0..sound.len() {
            let solid = |j: Option<usize>| j.and_then(|j| sound.get(j)).is_some_and(|i| i.clip().is_some());
            let (front, back) = (solid(i.checked_sub(1)), solid(Some(i + 1)));
            if let Item::Transition(t) = &mut sound[i] {
                t.before *= front as i64;
                t.after *= back as i64;
            }
        }
        for (kind, mut items) in [(Kind::Video, picture), (Kind::Audio, sound)] {
            while matches!(items.last(), Some(Item::Gap(_))) {
                items.pop();
            }
            if items.iter().any(|i| i.clip().is_some()) {
                self.runs.push(Run { kind, lane, at: base, items });
            }
        }
        Ok(())
    }

    fn media(&self, n: &Node) -> Option<usize> {
        n.attr("ref").and_then(|r| self.assets.get(r)).copied()
    }

    /// One story element as a picture item and a sound item, with gaps where it has neither.
    fn item(&mut self, n: &'a Node, here: i64, duration: i64) -> Result<(Item, Item)> {
        let tc = self.line.timecode(here);
        let mut name = n.attr("name").unwrap_or("").to_string();
        let mut media = self.media(n);
        let begin = media.and_then(|m| self.line.media[m].start).unwrap_or(Time::ZERO);
        // The clip's own clock, which markers and attached clips count in.
        let clock = match at(n, "start")? {
            Some(s) => s,
            None if n.name == "asset-clip" => begin,
            None => Time::ZERO,
        };
        let mut offset = Time::ZERO;
        let (mut video, mut audio) = match media {
            Some(m) => (self.line.media[m].video, self.line.media[m].audio),
            None => (n.name != "gap", false),
        };
        let mut quiet: Vec<&str> = vec!["conform-rate", "timeMap", "marker", "chapter-marker", "note"];
        let (mut inner, mut own_sound) = (None, None);
        match n.name.as_str() {
            "asset-clip" | "video" | "audio" | "gap" => {
                if media.is_none() && n.name != "gap" {
                    let what = n.attr("ref").and_then(|r| self.effects.get(r)).copied().unwrap_or("media that is not described");
                    self.report.add("dropped", format!("Generated content \"{what}\". An offline clip of the same length holds its place"), &name, &tc);
                }
                (video, audio) = match (n.name.as_str(), n.attr("srcEnable")) {
                    ("video", _) => (true, false),
                    ("audio", _) => (false, true),
                    (_, Some("video")) => (true, false),
                    (_, Some("audio")) => (false, true),
                    _ => (video, audio),
                };
            }
            // A clip wraps the picture and sound it plays.
            "clip" => {
                fn find<'a>(n: &'a Node, kind: &str) -> Option<&'a Node> {
                    n.kids.iter().filter(|k| k.attr("lane").is_none_or(|l| l == "0") || k.name == "audio").find_map(|k| if k.name == kind { Some(k) } else { find(k, kind) })
                }
                let (v, a) = (find(n, "video"), find(n, "audio"));
                (video, audio) = (v.is_some(), a.is_some());
                (inner, own_sound) = (v.or(a), a);
                if let Some(i) = inner {
                    media = self.media(i);
                    offset = at(i, "start")?.unwrap_or(Time::ZERO) - at(i, "offset")?.unwrap_or(Time::ZERO);
                    quiet.extend(["video", "audio"]);
                } else {
                    video = true;
                    self.report.add("dropped", "The contents of a combined clip. An offline clip of the same length holds its place", &name, &tc);
                }
            }
            _ => {
                video = n.name != "caption";
                let what = match n.name.as_str() {
                    "title" | "caption" => format!("The {} text", n.name),
                    "ref-clip" => "The contents of a compound clip".into(),
                    "mc-clip" => "The contents of a multicam clip".into(),
                    "audition" => "An audition and its alternatives".into(),
                    _ => format!("The contents of a {}", n.name),
                };
                let text: Vec<_> = n.kids.iter().filter(|k| k.name == "text").flat_map(|t| &t.kids).map(|s| s.text.trim()).collect();
                let quote = if text.is_empty() { String::new() } else { format!(" \"{}\"", text.join(" ").chars().take(80).collect::<String>()) };
                let place = if video { "An offline clip of the same length holds its place" } else { "No clip was made for it" };
                self.report.add("dropped", format!("{what}{quote}. {place}"), &name, &tc);
                quiet.extend(["text", "text-style-def", "param", "mc-source", "sync-source", "spine"]);
            }
        }
        if name.is_empty() {
            name = media.map_or(String::new(), |m| self.line.media[m].name.clone());
        }
        if let (Some(mode), Some(m)) = (n.attr("tcFormat"), media) {
            self.line.media[m].drop = mode == "DF" && self.line.media[m].rate.unwrap_or(self.rate).can_drop();
        }
        let shown = self.rate.time(duration);
        let (mut source, mut speed) = (clock + offset, Time::ONE);
        if let Some(map) = n.kid("timeMap") {
            let points = map.kids.iter().map(|p| Ok((time(p.attr("time").unwrap_or(""))?, time(p.attr("value").unwrap_or(""))?))).collect::<Result<Vec<_>>>()?;
            if let (Some(first), Some(last)) = (points.first(), points.last().filter(|l| l.0 > points[0].0)) {
                speed = (last.1 - first.1) / (last.0 - first.0);
                let at = |t: Time| first.1 + (t - first.0) * speed + offset;
                let (a, b) = (at(clock), at(clock + shown));
                source = if b < a { b } else { a };
                if points.len() > 2 {
                    self.report.add("simplified", "A speed ramp became one constant speed", &name, &tc);
                }
            } else {
                self.report.add("dropped", "A speed change that could not be read", &name, &tc);
            }
        }
        let mut clip = Clip::new(name.clone(), media, source, duration);
        clip.speed = speed;
        clip.enabled = n.attr("enabled") != Some("0");
        if n.attr("audioStart").is_some() || n.attr("audioDuration").is_some() {
            self.report.add("simplified", "A split edit. Sound now starts and ends with the picture", &name, &tc);
        }
        for role in ["audioRole", "videoRole"].iter().filter_map(|r| n.attr(r)) {
            self.report.tally("dropped", format!("The role \"{role}\""), &name, &tc);
        }
        if n.kid("conform-rate").is_some() {
            self.report.tally("simplified", "Frame rate matching. The other app will use its own", &name, &tc);
        }
        if let Some(note) = n.kid("note") {
            self.report.add("dropped", format!("The clip note \"{}\"", note.text.trim().chars().take(200).collect::<String>()), &name, &tc);
        }
        let clocks = inner.into_iter().flat_map(|i| i.kids.iter().map(|k| (k, clock + offset))).chain(n.kids.iter().map(|k| (k, clock)));
        for (k, clock) in clocks {
            let lane = k.attr("lane").and_then(|l| l.parse::<i64>().ok()).filter(|l| *l != 0);
            if STORY.contains(&k.name.as_str()) {
                let Some(lane) = lane.filter(|_| !own_sound.is_some_and(|a| std::ptr::eq(a, k))) else { continue };
                self.attached(k, here, clock, lane.clamp(-10_000, 10_000))?;
            } else if matches!(k.name.as_str(), "marker" | "chapter-marker") {
                let start = at(k, "start")?.unwrap_or(clock);
                if k.attr("completed").is_some() {
                    self.report.tally("simplified", "A to-do marker became a plain marker", &name, &tc);
                }
                let marker = Marker {
                    name: k.attr("value").unwrap_or("").into(),
                    note: k.attr("note").unwrap_or("").into(),
                    color: String::new(),
                    at: self.frame(start - clock, &name)?,
                    duration: self.rate.frames(at(k, "duration")?.unwrap_or(Time::ZERO))?.0,
                };
                if n.name == "gap" {
                    self.line.markers.push(Marker { at: here + marker.at, ..marker });
                } else {
                    clip.markers.push(marker);
                }
            } else if matches!(k.name.as_str(), "filter-video" | "filter-audio" | "filter-video-mask") {
                let label = k.attr("name").or_else(|| k.attr("ref").and_then(|r| self.effects.get(r)).copied()).unwrap_or(&k.name);
                self.report.add("dropped", format!("Effect \"{label}\""), &name, &tc);
            } else if k.name.starts_with("adjust-") {
                self.report.add("dropped", format!("Adjustment \"{}\"", k.name.trim_start_matches("adjust-")), &name, &tc);
            } else if !quiet.contains(&k.name.as_str()) {
                self.report.tally("dropped", format!("FCPXML setting \"{}\"", k.name), &name, &tc);
            }
        }
        if n.name == "gap" {
            return Ok((Item::Gap(duration), Item::Gap(duration)));
        }
        if video && audio {
            self.links += 1;
            clip.link = Some(self.links);
        }
        let sound = Clip { markers: if video { vec![] } else { clip.markers.clone() }, ..clip.clone() };
        let pick = |yes, c| if yes { Item::Clip(c) } else { Item::Gap(duration) };
        Ok((pick(video, clip), pick(audio, sound)))
    }

    /// A connected clip or storyline, placed on the parent's clock.
    fn attached(&mut self, n: &'a Node, here: i64, clock: Time, lane: i64) -> Result<()> {
        let name = n.attr("name").unwrap_or("").to_string();
        let offset = at(n, "offset")?.unwrap_or(clock) - clock;
        let start = self.frame(self.rate.time(here) + offset, &name)?;
        if n.name == "spine" {
            return self.spine(n, lane, start);
        }
        let duration = at(n, "duration")?.or_else(|| self.media(n).and_then(|m| self.line.media[m].duration));
        let Some(duration) = duration else {
            self.report.add("dropped", format!("A {} without a length", n.name), &name, self.line.timecode(start));
            return Ok(());
        };
        let end = self.frame(self.rate.time(start) + duration, &name)?;
        let (picture, sound) = self.item(n, start, end - start)?;
        for (kind, item) in [(Kind::Video, picture), (Kind::Audio, sound)] {
            if item.clip().is_some() {
                self.runs.push(Run { kind, lane, at: start, items: vec![item] });
            }
        }
        Ok(())
    }
}

struct Out<'a> {
    line: &'a Timeline,
    extents: Vec<(Time, Time)>,
    w: Writer,
}

pub fn write(line: &Timeline, report: &mut Report) -> Result<String> {
    let extents = line.extents(report);
    let mut o = Out { line, extents, w: Writer::new("fcpxml") };
    let w = &mut o.w;
    w.start("fcpxml", &[("version", "1.10".into())]);
    w.start("resources", &[]);
    // One format for the timeline, then one for each other rate and size among the files.
    let mut formats = vec![(line.rate, line.size)];
    let index: Vec<usize> = line
        .media
        .iter()
        .map(|m| {
            let f = (m.rate.unwrap_or(line.rate), m.size.or(line.size));
            formats.iter().position(|x| *x == f).unwrap_or_else(|| {
                formats.push(f);
                formats.len() - 1
            })
        })
        .collect();
    for (i, (rate, size)) in formats.iter().enumerate() {
        let side = |s: Option<u32>| s.map_or(String::new(), |v| v.to_string());
        w.empty("format", &[
            ("id", format!("f{i}")),
            ("frameDuration", seconds(rate.time(1))),
            ("width", side(size.map(|s| s.0))),
            ("height", side(size.map(|s| s.1))),
        ]);
    }
    for (i, m) in line.media.iter().enumerate() {
        let Some(path) = &m.path else { continue };
        let (start, length) = o.extents[i];
        let flag = |on: bool| if on { "1".to_string() } else { String::new() };
        w.start("asset", &[
            ("id", format!("a{i}")),
            ("name", m.name.clone()),
            ("start", seconds(start.ok()?)),
            ("duration", seconds(length.ok()?)),
            ("hasVideo", flag(m.video || !m.audio)),
            ("format", if m.video || !m.audio { format!("f{}", index[i]) } else { String::new() }),
            ("hasAudio", flag(m.audio)),
            ("audioChannels", m.channels.filter(|_| m.audio).map_or(String::new(), |c| c.to_string())),
        ]);
        w.empty("media-rep", &[("kind", "original-media".into()), ("src", to_url(path, ""))]);
        w.end();
        if m.reel.is_some() {
            report.tally("dropped", "Reel names", &m.name, "");
        }
    }
    w.end();
    w.start("library", &[]);
    w.start("event", &[("name", line.name.clone())]);
    w.start("project", &[("name", line.name.clone())]);
    w.start("sequence", &[
        ("format", "f0".into()),
        ("duration", seconds(line.rate.time(line.length()))),
        ("tcStart", seconds(line.rate.time(line.start))),
        ("tcFormat", if line.drop { "DF" } else { "NDF" }.into()),
    ]);
    let mut main = None;
    let (mut above, mut below) = (0, 0);
    let mut others = vec![];
    for t in &line.tracks {
        match t.kind {
            Kind::Video if main.is_none() => main = Some(t),
            Kind::Video => {
                above += 1;
                others.push((above, t));
            }
            Kind::Audio => {
                below -= 1;
                others.push((below, t));
            }
        }
        if !t.name.is_empty() {
            report.tally("dropped", "Track names", "", line.timecode(0));
        }
        if !t.enabled {
            report.add("simplified", "Final Cut Pro has no tracks to turn off, so each clip on this one was turned off", &t.name, line.timecode(0));
        }
    }
    // Something must hold the other tracks, even under an empty picture track.
    let filler = Track { items: vec![Item::Gap(line.length())], ..Track::new(Kind::Video) };
    let main = main.filter(|t| t.length() > 0).unwrap_or(&filler);
    let clips = o.spine(main, 0, &others, report)?;
    if line.size.is_none() {
        report.add("note", "The frame size is unknown, so Final Cut Pro may ask for one", "", "");
    }
    kept(line, clips, line.transitions(), line.marks(), report);
    Ok(o.w.finish())
}

impl Out<'_> {
    fn spine(&mut self, track: &Track, lane: i64, others: &[(i64, &Track)], report: &mut Report) -> Result<usize> {
        let (rate, mut clips) = (self.line.rate, 0);
        // The storyline's own clock begins at the timeline start, and a connected one at zero.
        let zero = if lane == 0 { self.line.start } else { 0 };
        if lane == 0 {
            self.w.start("spine", &[]);
        }
        let mut markers: Vec<&Marker> = if lane == 0 { self.line.markers.iter().collect() } else { vec![] };
        markers.sort_by_key(|m| m.at);
        let mut markers = markers.into_iter().peekable();
        let last = track.items.iter().rposition(|i| i.length() > 0).unwrap_or(0);
        let mut others = Some(others).filter(|o| !o.is_empty());
        for (i, at, item) in track.placed() {
            let offset = ("offset", seconds(rate.time(zero + at)));
            let tc = self.line.timecode(at);
            if let Item::Transition(t) = item {
                t.flatten(&tc, report);
                self.w.empty("transition", &[
                    ("name", "Cross Dissolve".into()),
                    ("offset", seconds(rate.time(zero + at - t.before))),
                    ("duration", seconds(rate.time(t.before + t.after))),
                ]);
                continue;
            }
            let duration = ("duration", seconds(rate.time(item.length())));
            let mut own = vec![];
            let clip = item.clip().filter(|c| c.media.is_some_and(|m| self.line.media[m].path.is_some()));
            let mut clock = Time::ZERO;
            if let Some(c) = clip {
                clips += 1;
                let m = c.media.unwrap();
                let retime = self.retime(c);
                // Fractions finer than the format's 32-bit limit are rounded.
                let mut fits = true;
                let mut fit = |t: Time| {
                    let (t, same) = t.fit(rate)?;
                    fits &= same;
                    Ok::<_, String>(t)
                };
                clock = fit(retime.map_or(c.source, |r| r.0))?;
                let retime = match retime {
                    Some((_, a, b)) => Some([(fit(a.0)?, fit(a.1)?), (fit(b.0)?, fit(b.1)?)]),
                    None => None,
                };
                if !fits {
                    report.tally("simplified", "A source position was rounded to a hundredth of a frame", &c.name, &tc);
                }
                self.w.start("asset-clip", &[
                    ("ref", format!("a{m}")),
                    offset,
                    ("name", c.name.clone()),
                    ("start", seconds(clock)),
                    duration,
                    ("enabled", if c.enabled && track.enabled { "1" } else { "0" }.into()),
                    ("srcEnable", if track.kind == Kind::Video { "video" } else { "audio" }.into()),
                    ("tcFormat", if self.line.media[m].drop { "DF" } else { "NDF" }.into()),
                ]);
                if let Some(points) = retime {
                    self.w.start("timeMap", &[]);
                    for (t, v) in points {
                        self.w.empty("timept", &[("time", seconds(t)), ("value", seconds(v)), ("interp", "linear".into())]);
                    }
                    self.w.end();
                }
                if c.link.is_some() || c.channel.is_some() {
                    report.tally("dropped", "Links between picture and sound, and audio channel choices. Clips keep their positions", &c.name, &tc);
                }
            } else {
                let name = item.clip().map_or("", |c| &c.name);
                if item.clip().is_some() {
                    report.add("dropped", "This clip, because it has no file and FCPXML needs one. A named gap holds its place", name, &tc);
                }
                self.w.start("gap", &[("name", if name.is_empty() { "Gap".into() } else { name.into() }), offset, ("start", "0s".into()), duration]);
            }
            for (lane, other) in others.take().into_iter().flatten().filter(|o| o.1.items.iter().any(|i| i.clip().is_some())) {
                self.w.start("spine", &[("lane", lane.to_string()), ("offset", seconds(clock))]);
                clips += self.spine(other, *lane, &[], report)?;
                self.w.end();
            }
            own.extend(item.clip().into_iter().flat_map(|c| c.markers.iter().cloned()));
            while let Some(m) = markers.next_if(|m| m.at < at + item.length() || i == last) {
                report.tally("simplified", "Final Cut Pro keeps markers on clips, so timeline markers were moved onto the clip below them", "", self.line.timecode(m.at));
                own.push(Marker { at: m.at - at, ..m.clone() });
            }
            for m in own {
                if !m.color.is_empty() {
                    report.tally("dropped", "Marker colors", "", self.line.timecode(at + m.at));
                }
                self.w.empty("marker", &[
                    ("start", seconds((clock + rate.time(m.at)).fit(rate)?.0)),
                    ("duration", seconds(rate.time(m.duration.max(1)))),
                    ("value", if m.name.is_empty() { "Marker".into() } else { m.name.clone() }),
                    ("note", m.note.clone()),
                ]);
            }
            self.w.end();
        }
        Ok(clips)
    }

    /// The start on the retimed clock, and the two points that map that clock to the source.
    #[allow(clippy::type_complexity)]
    fn retime(&self, c: &Clip) -> Option<(Time, (Time, Time), (Time, Time))> {
        if c.speed == Time::ONE {
            return None;
        }
        let shown = self.line.rate.time(c.duration);
        let (begin, length) = self.extents[c.media?];
        let end = begin + length;
        let pace = c.speed.abs();
        let high = c.source + shown * pace;
        Some(match c.speed.num {
            0 => (begin, (begin, c.source), (begin + shown, c.source)),
            n if n < 0 => (begin + (end - high) / pace, (begin, end), (begin + length / pace, begin)),
            _ => (begin + (c.source - begin) / pace, (begin, begin), (begin + length / pace, end)),
        })
    }
}
