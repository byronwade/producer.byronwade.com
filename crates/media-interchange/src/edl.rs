//! CMX3600 edit lists: one video track, up to two audio tracks, cuts, dissolves and constant speed.
use crate::{
    model::*,
    paths::{file_name, stem},
    time::{Rate, Time},
};
use media_core::Result;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

/// One line of an event, before notes are matched to it.
struct Cut {
    line: usize,
    reel: String,
    channels: Vec<(Kind, i64)>,
    /// Transition letter and length.
    effect: Option<(String, i64)>,
    source: (i64, i64),
    record: (i64, i64),
    /// The source timecode is drop-frame.
    drop: bool,
    speed: Time,
    name: String,
    file: String,
    markers: Vec<(i64, Marker)>,
}

fn channels(text: &str) -> Option<Vec<(Kind, i64)>> {
    let mut out = vec![];
    for part in text.split('/') {
        match part {
            "V" => out.push((Kind::Video, 0)),
            "B" => out.extend([(Kind::Video, 0), (Kind::Audio, 1)]),
            "A" => out.push((Kind::Audio, 1)),
            "AA" => out.extend([(Kind::Audio, 1), (Kind::Audio, 2)]),
            "NONE" => {}
            _ => out.push((Kind::Audio, part.strip_prefix('A')?.parse().ok().filter(|n| (1..=99).contains(n))?)),
        }
    }
    Some(out)
}

pub fn read(text: &str, rate: Rate, start: Option<&str>, report: &mut Report) -> Result<Timeline> {
    let mut line = Timeline::new("", rate);
    let (mut drop, mut first_drop) = (false, None);
    let mut cuts: Vec<Cut> = vec![];
    let (mut event, mut group) = (String::new(), 0);
    for (n, raw) in text.lines().enumerate() {
        let n = n + 1;
        let raw = raw.trim().trim_matches('\u{1a}');
        let upper = raw.to_uppercase();
        let words: Vec<&str> = raw.split_whitespace().collect();
        let Some(&word) = words.first() else { continue };
        let after = |key: &str| upper.starts_with(key).then(|| raw.get(key.len()..).unwrap_or("").trim().to_string());
        if let Some(title) = after("TITLE:") {
            line.name = title;
        } else if let Some(mode) = after("FCM:") {
            drop = !mode.to_uppercase().starts_with("NON");
            if first_drop.is_some_and(|d| d != drop) {
                report.tally("note", "The list switches between drop-frame and non-drop timecode partway. Each part was read in its own mode", "", "");
            }
            if drop && !rate.can_drop() {
                return Err(format!("This EDL is drop-frame, which does not exist at {}. Choose 29.97 or 59.94", rate.label()));
            }
        } else if word.bytes().all(|b| b.is_ascii_digit()) {
            let parsed = (|| {
                let tcs = words.len().checked_sub(4).filter(|n| *n >= 4)?;
                let mut t = [0; 4];
                // Record times with a semicolon beside source times without one: the file is non-drop.
                let other = words[tcs + 2..].iter().all(|w| w.contains(';')) && !words[tcs..tcs + 2].iter().any(|w| w.contains(';'));
                let source_drop = !other && drop || words[tcs].contains(';');
                for (i, (slot, w)) in t.iter_mut().zip(&words[tcs..]).enumerate() {
                    *slot = match rate.parse(w, if i < 2 { source_drop } else { drop || w.contains(';') }) {
                        Ok(f) => f,
                        Err(e) => return Some(Err(format!("Line {n} of this EDL: {e}. Check the frame rate you chose"))),
                    };
                }
                Some(Ok((channels(&words[2].to_uppercase())?, words[3].to_uppercase(), words[4..tcs].to_vec(), t, source_drop)))
            })();
            let Some(parsed) = parsed else {
                report.add("dropped", format!("Line {n} could not be read as an edit: {raw}"), "", "");
                continue;
            };
            let (channels, letter, rest, t, source_drop) = parsed?;
            first_drop.get_or_insert(drop || words.last().is_some_and(|w| w.contains(';')));
            if event != word {
                event = word.into();
                group = cuts.len();
            }
            let wrap = |a: i64, b: i64, drop| if b < a { b + rate.day(drop) } else { b };
            let record = (t[2], wrap(t[2], t[3], drop));
            let effect = match letter.as_str() {
                "C" => None,
                "D" => rest.first().and_then(|d| d.parse().ok()).map(|d| (letter.clone(), d)),
                w if w.starts_with('W') => rest.first().and_then(|d| d.parse().ok()).map(|d| (letter.clone(), d)),
                _ => {
                    report.add("dropped", format!("A key effect ({}) on line {n}. The clip itself was kept", words[3..words.len() - 4].join(" ")), "", rate.timecode(record.0, drop));
                    None
                }
            };
            cuts.push(Cut {
                line: n,
                reel: words[1].into(),
                channels,
                effect,
                source: (t[0], wrap(t[0], t[1], source_drop)),
                record,
                drop: source_drop && rate.can_drop(),
                speed: Time::ONE,
                name: String::new(),
                file: String::new(),
                markers: vec![],
            });
        } else if !cuts.is_empty() {
            let single = cuts.len() - group == 1;
            let last = cuts.last_mut().unwrap();
            let tc = rate.timecode(last.record.0, drop);
            if word.eq_ignore_ascii_case("M2") {
                let fps = words.get(2).and_then(|w| Time::decimal(w));
                let reel = words.get(1).copied().unwrap_or("");
                let Some(fps) = fps else {
                    report.add("dropped", format!("A speed change that could not be read on line {n}: {raw}"), "", tc);
                    continue;
                };
                let whole = Time::new(rate.nominal() as i128, 1);
                // 29.9, 29.97 and 30 all mean normal speed at 29.97.
                let gap = fps.abs() - whole;
                let normal = rate.is_ntsc() && gap.num <= 0 && gap.abs() <= Time::new(1, 10);
                let speed = match (normal, fps.num < 0) {
                    (true, true) => Time::new(-1, 1),
                    (true, false) => Time::ONE,
                    _ => fps / whole,
                };
                let mut hits = cuts[group..].iter_mut().rev().filter(|c| c.reel.eq_ignore_ascii_case(reel)).peekable();
                let known = hits.peek().is_some();
                match hits.find(|c| c.record.1 > c.record.0) {
                    Some(c) => c.speed = speed,
                    // It belongs to the outgoing side of a dissolve, which its own event already covers.
                    None if known => {}
                    None => report.add("dropped", format!("A speed change for reel {reel}, which is not in its event (line {n})"), "", tc),
                }
            } else if word.eq_ignore_ascii_case("AUD") {
                for w in &words[1..] {
                    match w.parse() {
                        Ok(a @ 3..=4) => last.channels.push((Kind::Audio, a)),
                        _ => report.add("dropped", format!("Unknown audio channel on line {n}: {raw}"), "", tc.clone()),
                    }
                }
            } else {
                let body = raw.trim_start_matches(['*', '>', ' ']);
                let upper = body.to_uppercase();
                let after = |key: &str| upper.starts_with(key).then(|| body.get(key.len()..).unwrap_or("").trim().to_string());
                if let Some(name) = after("FROM CLIP NAME:") {
                    // In a two-line event this names the outgoing clip, which has its own event.
                    if single && last.name.is_empty() {
                        last.name = name;
                    }
                } else if let Some(name) = after("TO CLIP NAME:") {
                    last.name = name;
                } else if let Some(file) = after("SOURCE FILE:") {
                    last.file = file;
                } else if let Some(loc) = after("LOC:") {
                    let mut p = loc.splitn(3, char::is_whitespace);
                    let at = p.next().map(|t| rate.parse(t, drop || t.contains(';')));
                    let color = p.next().unwrap_or("").to_uppercase();
                    match at {
                        Some(Ok(at)) => last.markers.push((at - last.record.0, Marker { name: p.next().unwrap_or("").trim().into(), color, ..Default::default() })),
                        _ => report.add("dropped", format!("A marker that could not be read on line {n}"), "", tc),
                    }
                } else {
                    let key = body.split([':', '(']).next().unwrap_or(body).trim();
                    report.tally("dropped", format!("EDL note \"{}\"", key.chars().take(40).collect::<String>()), &last.name, tc);
                }
            }
        } else {
            report.tally("dropped", format!("Text before the first edit (line {n})"), "", "");
        }
    }
    line.drop = first_drop.ok_or("This EDL has no edits that can be read")?;
    // Timecode starts again at midnight. A step back of more than half a day is that, and not a list
    // that is out of order.
    let day = rate.day(line.drop);
    let (mut shift, mut before) = (0, None);
    for c in &mut cuts {
        let now = c.record.0;
        match before.map(|b| now - b) {
            Some(step) if step < -day / 2 => shift += day,
            Some(step) if step > day / 2 && shift > 0 => shift -= day,
            _ => {}
        }
        before = Some(now);
        c.record = (now + shift, c.record.1 + shift);
        for (at, _) in &mut c.markers {
            *at += if *at < -day / 2 { day } else { 0 };
        }
    }
    let first = cuts.iter().map(|c| c.record.0).min().unwrap_or(0);
    line.start = match start {
        Some(text) => {
            let start = rate.parse(text, line.drop)?;
            if start > first && start - first <= day / 2 {
                return Err(format!("The start timecode {} is after the first edit, at {}. Choose that time or an earlier one", rate.timecode(start, line.drop), rate.timecode(first, line.drop)));
            }
            // Later than every edit by most of a day: the list starts just before midnight.
            if start > first { start - day } else { start }
        }
        None => {
            // Programs usually start on the hour. Black before the first edit is kept if it is short.
            let hour = rate.day(line.drop) / 24;
            let start = if first % hour <= 60 * rate.nominal() { first - first % hour } else { first };
            report.add("note", format!("An EDL does not store the timeline start, so {} was used", rate.timecode(start, line.drop)), "", "");
            start
        }
    };
    let mut files: HashMap<(String, String), usize> = HashMap::new();
    let mut runs = vec![];
    for (i, cut) in cuts.iter().enumerate() {
        let mut at = cut.record.0 - line.start;
        if line.start < 0 && at >= day {
            // Listed out of order: this edit is before midnight too.
            at -= day;
        }
        let tc = rate.timecode(cut.record.0, line.drop);
        let mut length = cut.record.1 - cut.record.0;
        if length == 0 {
            // A zero-length cut is how a dissolve names the clip it leaves.
            if cuts.get(i + 1).is_none_or(|next| next.effect.is_none()) {
                report.add("dropped", format!("An edit with no length on line {}", cut.line), &cut.name, tc);
            }
            continue;
        }
        let source = cut.source.1 - cut.source.0;
        let expected = rate.frames(rate.time(length) * cut.speed.abs())?.0;
        if (source - expected).abs() > 1 && !cut.reel.eq_ignore_ascii_case("BL") && cut.speed != Time::ZERO {
            report.add("note", format!("Source and record lengths differ by {} frames on line {}. The record length was used", (source - expected).abs(), cut.line), &cut.name, &tc);
        }
        let mut items = vec![];
        if let Some((letter, frames)) = &cut.effect {
            if *frames > length {
                length = *frames;
                report.add("note", "A transition was longer than its clip, so the clip was made as long", &cut.name, &tc);
            }
            let dissolve = letter == "D";
            let name = if dissolve { "Cross Dissolve".into() } else { format!("Wipe {letter}") };
            items.push(Item::Transition(Transition { name, dissolve, before: 0, after: *frames }));
        }
        if cut.reel.eq_ignore_ascii_case("BL") {
            items.push(Item::Gap(length));
        } else {
            let identity = if cut.file.is_empty() && cut.reel.eq_ignore_ascii_case("AX") { &cut.name } else { &cut.file };
            let media = *files.entry((cut.reel.clone(), identity.clone())).or_insert_with(|| {
                let name = [file_name(&cut.file), &cut.name, &cut.reel].into_iter().find(|s| !s.is_empty()).unwrap_or("").into();
                let whole_path = cut.file.contains(['/', '\\']);
                line.media.push(Media {
                    name,
                    path: whole_path.then(|| cut.file.clone()),
                    reel: Some(cut.reel.clone()),
                    rate: Some(rate),
                    drop: cut.drop,
                    ..Default::default()
                });
                line.media.len() - 1
            });
            for c in &cut.channels {
                let m = &mut line.media[media];
                (m.video, m.audio) = (m.video || c.0 == Kind::Video, m.audio || c.0 == Kind::Audio);
            }
            let name = if cut.name.is_empty() { &line.media[media].name } else { &cut.name };
            let mut clip = Clip::new(name.clone(), Some(media), rate.time(cut.source.0), length);
            clip.speed = cut.speed;
            clip.link = (cut.channels.len() > 1).then_some(i as u32 + 1);
            if clip.speed.num < 0 {
                report.tally("note", "Lists differ on which end a reversed clip starts from. Check the picture", &clip.name, &tc);
            }
            items.push(Item::Clip(clip));
        }
        for (c, &(kind, lane)) in cut.channels.iter().enumerate() {
            let mut items = items.clone();
            if let (0, Some(Item::Clip(clip))) = (c, items.last_mut()) {
                clip.markers = cut.markers.iter().map(|(at, m)| Marker { at: *at, ..m.clone() }).collect();
            }
            runs.push(Run { kind, lane, at, items });
        }
    }
    lay(runs, &mut line, report)?;
    line.start = line.start.rem_euclid(day);
    if line.length() > day / 2 {
        report.add("note", "This timeline is longer than 12 hours. If the list runs past midnight, choose the timecode it starts at", "", "");
    }
    Ok(line)
}

/// Reel names are 8 plain characters, and two files must not share one.
fn reels(line: &Timeline, report: &mut Report) -> Vec<String> {
    let mut used: HashSet<String> = ["AX", "BL"].map(String::from).into();
    let mut next: HashMap<String, usize> = HashMap::new();
    line.media
        .iter()
        .map(|m| {
            let want = m.reel.as_deref().filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case("BL")).unwrap_or(stem(m.path.as_deref().unwrap_or(&m.name)));
            if want.eq_ignore_ascii_case("AX") {
                return "AX".into();
            }
            let plain: String = want.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(8).collect::<String>().to_uppercase();
            let mut reel = if plain.is_empty() { "REEL".to_string() } else { plain };
            let base = reel.clone();
            let n = next.entry(base.clone()).or_insert(1);
            while !used.insert(reel.clone()) {
                *n += 1;
                let tail = n.to_string();
                reel = format!("{}{tail}", &base[..base.len().min(8 - tail.len().min(7))]);
            }
            if !reel.eq_ignore_ascii_case(want) {
                report.tally("simplified", "Reel names were shortened to 8 plain letters and numbers. The full file path is in a note beside each edit", &m.name, "");
            }
            reel
        })
        .collect()
}

pub fn write(line: &Timeline, report: &mut Report) -> Result<String> {
    let (rate, drop) = (line.rate, line.drop && line.rate.can_drop());
    if !matches!(rate.nominal(), 24 | 25 | 30 | 50 | 60) {
        return Err(format!("An EDL cannot describe a {} timeline", rate.label()));
    }
    let reels = reels(line, report);
    let first = line.media.iter().map(|m| label_shift(m, rate, drop)).collect::<Result<Vec<_>>>()?;
    // A file at the timeline's rate keeps its own timecode, drop-frame or not.
    let modes: Vec<bool> = line.media.iter().map(|m| if m.rate == Some(rate) { m.drop && rate.can_drop() } else { drop }).collect();
    let mode = |c: &Clip| c.media.map_or(drop, |m| modes[m]);
    let mut events: Vec<(i64, usize, String)> = vec![];
    let (mut video, mut audio, mut clips, mut transitions, mut markers) = (0, 0, 0, 0, 0);
    for (n, track) in line.tracks.iter().enumerate() {
        let count = if track.kind == Kind::Video { &mut video } else { &mut audio };
        *count += 1;
        let channel = match (track.kind, *count) {
            _ if !track.enabled => None,
            (Kind::Video, 1) => Some("V"),
            (Kind::Audio, 1) => Some("A"),
            (Kind::Audio, 2) => Some("A2"),
            _ => None,
        };
        let Some(channel) = channel else {
            let why = match (track.enabled, track.kind) {
                (false, _) => "it was on a track that is turned off".to_string(),
                (_, Kind::Video) => format!("it was on video track {count} and an EDL has one"),
                (_, Kind::Audio) => format!("it was on audio track {count} and this EDL has two"),
            };
            if !track.enabled {
                *count -= 1;
            }
            for (_, at, item) in track.placed() {
                if let Item::Clip(c) = item {
                    report.add("dropped", format!("This clip, because {why}"), &c.name, line.timecode(at));
                }
            }
            continue;
        };
        if !track.name.is_empty() {
            report.tally("dropped", "Track names", "", line.timecode(0));
        }
        // A fade at the end of a track needs a black edit to fade into.
        let mut track = std::borrow::Cow::Borrowed(track);
        if track.items.last().is_some_and(|i| i.transition().is_some()) {
            track.to_mut().items.push(Item::Gap(0));
        }
        for (i, at, item) in track.placed() {
            let (front, back) = track.around(i);
            // Keep the picture the same: an EDL transition starts where the next clip comes in.
            let (before, cut_short) = (front.map_or(0, |t| t.before), back.map_or(0, |t| t.before));
            let (from, to) = (at - before, at + item.length() - cut_short);
            let tc = line.timecode(at);
            let clip = match item {
                Item::Clip(c) if !c.enabled => {
                    report.add("dropped", "This clip, because it was turned off. Black holds its place", &c.name, &tc);
                    None
                }
                Item::Clip(c) => Some(c),
                Item::Gap(_) if front.is_some() => None,
                _ => continue,
            };
            let mut out = String::new();
            let mut trans = "C        ".to_string();
            if let Some(t) = front {
                trans = format!("D    {:03} ", t.before + t.after);
                let left = track.items[..i - 1].last().and_then(Item::clip).filter(|c| c.enabled);
                let (reel, s) = match left {
                    Some(l) => {
                        let shown = rate.time(l.duration - t.before) * l.speed;
                        let edge = if l.speed.num < 0 { l.source } else { l.source + shown };
                        (l.media.map_or("AX", |m| &reels[m]), rate.timecode(source_frame(l, edge, &first, rate)?.0, mode(l)))
                    }
                    None => ("BL", rate.timecode(0, drop)),
                };
                let r = line.timecode(from);
                writeln!(out, "{{}}  {reel:<8} {channel:<4} C         {s} {s} {r} {r}").unwrap();
                if t.before > 0 {
                    report.add("simplified", format!("An EDL transition starts at its cut, so the cut moved {} frames earlier. The picture is the same", t.before), "", &tc);
                }
                t.flatten(&tc, report);
                transitions += 1;
            }
            if to <= from {
                report.add("dropped", "A clip fully covered by the transitions beside it", clip.map_or("", |c| &c.name), &tc);
                continue;
            }
            let record = format!("{} {}", line.timecode(from), line.timecode(to));
            let Some(c) = clip else {
                if front.is_some() {
                    writeln!(out, "{{}}  {:<8} {channel:<4} {trans} {} {} {record}", "BL", rate.timecode(0, drop), rate.timecode(to - from, drop)).unwrap();
                    events.push((from, n, out));
                }
                continue;
            };
            clips += 1;
            let stamp = |f: i64| rate.timecode(f, mode(c));
            if mode(c) != drop {
                let name = |d| if d { "drop-frame" } else { "non-drop" };
                report.tally("note", format!("This file has {} timecode in a {} timeline. Its source times keep the file's own", name(mode(c)), name(drop)), &c.name, &tc);
            }
            let reel = c.media.map_or("AX", |m| &reels[m]);
            let low = c.low(rate, before, -cut_short);
            let (a, exact) = source_frame(c, low, &first, rate)?;
            if a < 0 {
                report.add("note", "The file has too few spare frames for the transition, so its source timecode wraps", &c.name, &tc);
            }
            if !exact {
                report.tally("simplified", "A source position between frames was rounded to the nearest frame", &c.name, &tc);
            }
            let used = rate.frames(rate.time(to - from) * c.speed.abs())?.0.max(1);
            writeln!(out, "{{}}  {reel:<8} {channel:<4} {trans} {} {} {record}", stamp(a), stamp(a + used)).unwrap();
            if c.speed != Time::ONE {
                let fps = c.speed * Time::new(rate.nominal() as i128, 1);
                writeln!(out, "M2   {reel:<8} {}{:05.1}                {}", if fps.num < 0 { "-" } else { " " }, fps.abs().f64(), stamp(a)).unwrap();
                if (fps * Time::new(10, 1)).den != 1 {
                    report.add("simplified", "The speed was rounded to a tenth of a frame per second", &c.name, &tc);
                }
                if c.speed.num < 0 {
                    report.tally("note", "Lists differ on which end a reversed clip starts from. Check the picture", &c.name, &tc);
                }
            }
            let clean = |s: &str| s.split(char::is_control).collect::<Vec<_>>().join(" ");
            let name = clean(&c.name);
            if front.is_some() {
                let left = track.items[..i - 1].last().and_then(Item::clip).filter(|c| c.enabled);
                writeln!(out, "* FROM CLIP NAME: {}", left.map_or("BL".into(), |c| clean(&c.name))).unwrap();
                writeln!(out, "* TO CLIP NAME: {name}").unwrap();
            } else {
                writeln!(out, "* FROM CLIP NAME: {name}").unwrap();
            }
            if let Some(path) = c.media.and_then(|m| line.media[m].path.as_deref()) {
                writeln!(out, "* SOURCE FILE: {}", clean(path)).unwrap();
            }
            if !out.is_ascii() {
                report.tally("note", "Names with accents or other scripts are saved as UTF-8, which some older EDL tools cannot show", &c.name, &tc);
            }
            for m in &c.markers {
                let shown = -before..c.duration + back.map_or(0, |t| t.after);
                if !shown.contains(&m.at) {
                    report.add("dropped", format!("The marker \"{}\", because it is outside the part of the clip in use", m.name), &c.name, &tc);
                    continue;
                }
                markers += 1;
                let color = if m.color.is_empty() || m.color.contains(char::is_whitespace) { "GREEN" } else { &m.color };
                writeln!(out, "* LOC: {} {color} {}", line.timecode(at + m.at), clean(&m.name)).unwrap();
                if m.duration > 1 || !m.note.is_empty() {
                    report.add("simplified", format!("The marker \"{}\" kept its name but not its length or note", m.name), &c.name, line.timecode(at + m.at));
                }
            }
            if c.media.is_none() {
                report.add("note", "This clip has no media, so it uses reel AX", &c.name, &tc);
            }
            if c.link.is_some() || c.channel.is_some() {
                report.tally("dropped", "Links between picture and sound, and audio channel choices", &c.name, &tc);
            }
            events.push((from, n, out));
        }
    }
    for m in &line.markers {
        report.add("dropped", format!("The timeline marker \"{}\"", m.name), "", line.timecode(m.at));
    }
    if clips == 0 {
        return Err("This timeline has no clips an EDL can hold".into());
    }
    if line.length() > rate.day(drop) {
        return Err("An EDL cannot hold a timeline longer than 24 hours".into());
    }
    if events.len() > 999 {
        report.add("note", format!("This list has {} edits. CMX3600 numbers stop at 999, and some apps refuse longer lists", events.len()), "", "");
    }
    events.sort_by_key(|e| (e.0, e.1));
    let title: String = line.name.chars().map(|c| if c.is_control() { ' ' } else { c }).take(70).collect();
    let mut out = format!("TITLE: {title}\nFCM: {}\n\n", if drop { "DROP FRAME" } else { "NON-DROP FRAME" });
    for (i, (_, _, text)) in events.iter().enumerate() {
        // The number goes at the front of event lines only; names may hold braces of their own.
        for l in text.lines() {
            match l.strip_prefix("{}") {
                Some(rest) => writeln!(out, "{:03}{rest}", i + 1).unwrap(),
                None => writeln!(out, "{l}").unwrap(),
            }
        }
    }
    kept(line, clips, transitions, markers, report);
    if let Some((x, y)) = line.size {
        report.add("dropped", format!("The frame size, {x} x {y}"), "", "");
    }
    report.add("note", format!("An EDL does not store its frame rate. Choose {} when you import it", rate.label()), "", "");
    // CMX lists use Windows line ends.
    Ok(out.replace('\n', "\r\n"))
}

/// A file's first timecode at the EDL's rate. Hours, minutes and seconds stay the same, frames are scaled.
fn label_shift(m: &Media, rate: Rate, drop: bool) -> Result<Option<(Time, i64)>> {
    let (Some(start), Some(own)) = (m.start, m.rate.filter(|r| *r != rate)) else { return Ok(None) };
    let label = own.timecode(own.frames(start)?.0, m.drop);
    let (clock, frame) = label.rsplit_once([':', ';']).ok_or("Unreadable timecode")?;
    let frame = frame.parse::<i64>().map_err(|e| e.to_string())? * rate.nominal() / own.nominal();
    let mut at = rate.parse(&format!("{clock}:{frame:02}"), drop);
    if at.is_err() {
        at = rate.parse(&format!("{clock}:{:02}", frame + rate.nominal() / 15), drop);
    }
    Ok(Some((start, at?)))
}

fn source_frame(c: &Clip, t: Time, first: &[Option<(Time, i64)>], rate: Rate) -> Result<(i64, bool)> {
    match c.media.and_then(|m| first[m]) {
        Some((start, frame)) => rate.frames(t - start).map(|(f, e)| (f + frame, e)),
        None => rate.frames(t),
    }
}
