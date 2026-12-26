//! The edit as a list of visible shots, titles and audible pieces.
use crate::{layer::{is_picture, touch, whole, Layers}, list, media, picture::Area, script::name_of, text, words, Result};
use serde_json::{json, Map, Value};
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Default)]
pub struct Label {
    pub scene: String,
    pub shot: String,
    pub setup: String,
    /// The shot was only read from the clip or file name.
    pub guessed: bool,
}

#[derive(Clone)]
pub struct Shot {
    /// Edit time in seconds.
    pub from: f64,
    pub to: f64,
    pub clips: Vec<String>,
    /// The footage, named once for all copies of it, with the source time at `from`.
    pub source: Option<String>,
    pub path: Option<String>,
    pub src: f64,
    pub speed: f64,
    pub still: bool,
    pub reverse: bool,
    pub changed_look: Value,
    pub label: Label,
    /// Between the fades, where the picture is whole.
    pub calm: (f64, f64),
    /// Clips on top and where they are. Nothing when one of them moves.
    /// The name is empty when the clip does not look the same all the time.
    pub covered: Option<Vec<(String, Area)>>,
}

/// A picture clip that can be seen, at any size: a whole shot, one side of a split screen, or a logo.
pub struct Seen {
    pub from: f64,
    pub to: f64,
    pub label: Label,
    pub path: Option<String>,
    /// Solid and large enough to be footage that somebody would name.
    pub main: bool,
}

impl Shot {
    pub fn middle(&self) -> f64 {
        (self.from + self.to) / 2.
    }
    /// The source range that is shown, first to last.
    pub fn range(&self) -> (f64, f64) {
        (self.src, self.src + (self.to - self.from) * self.speed)
    }
}

#[derive(Clone)]
pub struct Title {
    pub text: String,
    pub from: f64,
    pub to: f64,
    pub clip: String,
}
pub struct Sound {
    pub source: String,
    pub track: i64,
    pub from: f64,
    pub to: f64,
    pub src: f64,
    pub speed: f64,
    /// Music and sound effects need no transcript.
    pub effect: bool,
}
pub struct Edit {
    pub fps: f64,
    pub duration: f64,
    pub shots: Vec<Shot>,
    pub seen: Vec<Seen>,
    pub titles: Vec<Title>,
    /// False when nobody said which titles there are.
    pub knows_titles: bool,
    pub sound: Vec<Sound>,
}

fn label(v: &Value) -> Label {
    let get = |k: &str| name_of(&v[k]);
    Label { scene: get("scene"), shot: get("shot"), setup: get("setup"), guessed: false }
}

fn join(own: Label, other: Label) -> Label {
    let pick = |a: String, b: String| if a.is_empty() { b } else { a };
    Label { scene: pick(own.scene, other.scene), shot: pick(own.shot, other.shot), setup: pick(own.setup, other.setup), guessed: false }
}

/// From a Studio movie. `slots` comes from the renderer, so hidden and muted clips are gone.
pub fn from_movie(movie: &Value, plan: &Value, links: &Map<String, Value>, labels: &Value) -> Result<Edit> {
    let fps = media::fps(&plan["fps"]);
    let clips: HashMap<&str, &Value> = list(&movie["clips"], "clips")?.iter().filter_map(|c| Some((c["id"].as_str()?, c))).collect();
    let tracks: HashMap<&str, &str> = list(&movie["tracks"], "tracks")?.iter().filter_map(|t| Some((t["id"].as_str()?, t["role"].as_str()?))).collect();
    let stack = Layers::new(movie, links);
    let n = |c: &Value, k: &str, d: f64| c[k].as_f64().unwrap_or(d);
    let slots: Vec<(&Value, bool, bool)> = list(&plan["slots"], "slots")?.iter().filter_map(|s| Some((*clips.get(s[0].as_str()?)?, s[3] == true, s[4] == true))).collect();
    let (mut titles, mut sound) = (Vec::new(), Vec::new());
    let mut layers: Vec<(i64, i64, &Value)> = Vec::new();
    for (c, picture, heard) in slots {
        let (at, len) = (c["at"].as_i64().unwrap_or(0), c["n"].as_i64().unwrap_or(1));
        let (from, to) = (at as f64 / fps, (at + len) as f64 / fps);
        if picture {
            layers.push((at, at + len, c));
            if c["kind"] == "title" { titles.push(Title { text: text(c, "text").into(), from, to, clip: text(c, "id").into() }) }
        }
        if heard && c["reverse"] != true {
            sound.push(Sound { source: text(c, "asset").into(), track: c["audioTrack"].as_i64().unwrap_or(0), from, to, src: n(c, "src", 0.), speed: n(c, "speed", 1.),
                effect: matches!(tracks.get(text(c, "track")), Some(&"music" | &"sound")) });
        }
    }
    titles.sort_by(|a: &Title, b| a.from.total_cmp(&b.from));
    let (w, h) = (n(movie, "width", 1.), n(movie, "height", 1.));
    let footage: Vec<(String, PathBuf)> = links.iter().filter(|(id, _)| layers.iter().any(|l| l.2["kind"] == "video" && l.2["asset"] == id.as_str())).filter_map(|(id, p)| Some((id.clone(), p.as_str()?.into()))).collect();
    let same = media::identities(&footage);
    let facts: Vec<(bool, Option<Area>)> = layers.iter().map(|l| (stack.solid(l.2), stack.area(l.2))).collect();
    let shows = |i: usize| n(layers[i].2, "opacity", 1.) > 0.01 && facts[i].1.is_none_or(|a| touch(&a, &[0., 0., 1., 1.]));
    let large = |i: usize| is_picture(layers[i].2) && n(layers[i].2, "w", w) * n(layers[i].2, "h", h) >= 0.6 * w * h;
    let named_by = |c: &Value| {
        let asset = stack.asset(c);
        named(join(join(label(&labels[text(c, "id")]), label(c)), join(label(&labels[text(c, "asset")]), label(asset))), c, asset)
    };
    let link = |c: &Value| links.get(text(c, "asset")).and_then(Value::as_str).map(str::to_string);
    let mut visible = vec![false; layers.len()];
    // Later layers are drawn on top. Walk through every moment where the stack changes.
    let mut edges: Vec<i64> = layers.iter().flat_map(|l| [l.0, l.1]).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut starts: Vec<usize> = (0..layers.len()).collect();
    starts.sort_by_key(|i| layers[*i].0);
    let (mut next, mut open, mut shots): (usize, Vec<usize>, Vec<Shot>) = (0, Vec::new(), Vec::new());
    for pair in edges.windows(2) {
        open.retain(|i| layers[*i].1 > pair[0]);
        while next < starts.len() && layers[starts[next]].0 <= pair[0] {
            open.push(starts[next]);
            next += 1;
        }
        open.sort_unstable();
        // What lies under a solid layer of full size cannot be seen.
        let floor = open.iter().rposition(|i| facts[*i].0 && facts[*i].1.as_ref().is_some_and(whole)).unwrap_or(0);
        open[floor..].iter().filter(|i| shows(**i)).for_each(|i| visible[*i] = true);
        // The shot is the top large layer that nothing shows through. A logo or a texture above it is not a shot.
        let base = open.iter().rposition(|i| facts[*i].0 && large(*i)).or_else(|| {
            if open.iter().any(|i| facts[*i].0) { None } else { open.iter().rposition(|i| large(*i) && shows(*i)) }
        });
        let Some(base) = base else { continue };
        let (at, end, c) = layers[open[base]];
        let covered: Option<Vec<(String, Area)>> = open[base + 1..].iter().filter(|i| shows(**i)).map(|i| {
            let c = layers[*i].2;
            let steady = c["kind"] != "video" && n(c, "fadeIn", 0.) + n(c, "fadeOut", 0.) == 0.;
            Some((if steady { text(c, "id") } else { "" }.to_string(), facts[*i].1?))
        }).collect();
        let whole = facts[open[base]].0 && facts[open[base]].1.is_some();
        let speed = n(c, "speed", 1.);
        let into = (pair[0] - at) as f64 / fps * speed;
        let left = (end - pair[1]) as f64 / fps * speed;
        let src = n(c, "src", 0.) + if c["reverse"] == true { left } else { into };
        let (from, to) = (pair[0] as f64 / fps, pair[1] as f64 / fps);
        let calm = if whole { (from.max((at as f64 + n(c, "fadeIn", 0.)) / fps), to.min((end as f64 - n(c, "fadeOut", 0.)) / fps)) } else { (from, from) };
        let id = text(c, "id").to_string();
        // A copy with fewer keys than the clip, so two clips with one treatment compare as equal.
        let look = json!({"grade": c["grade"], "blur": c["blur"], "mirror": c["mirror"], "flip": c["flip"], "crop": c["crop"]});
        let shot = Shot {
            from, to, clips: vec![id.clone()], source: c["asset"].as_str().map(|a| same.get(a).cloned().unwrap_or_else(|| a.into())), path: link(c),
            src, speed, still: c["kind"] == "image" || speed == 0., reverse: c["reverse"] == true, changed_look: look, label: named_by(c), calm, covered,
        };
        if let Some(last) = shots.last_mut() {
            let straight = (last.src + (last.to - last.from) * last.speed - shot.src).abs() < 1.2 / fps && last.speed == shot.speed && !shot.reverse && !last.reverse;
            let same = last.clips.last() == Some(&id) || (last.source == shot.source && last.source.is_some() && (straight || shot.still && last.still) && last.changed_look == shot.changed_look);
            if (last.to - shot.from).abs() < 0.5 / fps && same {
                if shot.reverse { last.src = shot.src }
                last.to = shot.to;
                if last.calm.1 <= last.calm.0 { last.calm = shot.calm } else if shot.calm.1 > shot.calm.0 { last.calm.1 = shot.calm.1 }
                last.covered = last.covered.take().zip(shot.covered).map(|(mut a, b)| { a.extend(b); a });
                last.label = join(last.label.clone(), shot.label);
                if last.clips.last() != Some(&id) { last.clips.push(id) }
                continue;
            }
        }
        shots.push(shot);
    }
    let seen = (0..layers.len()).filter(|i| visible[*i] && is_picture(layers[*i].2)).map(|i| {
        let (at, end, c) = layers[i];
        Seen { from: at as f64 / fps, to: end as f64 / fps, label: named_by(c), path: link(c), main: facts[i].0 && n(c, "w", w) * n(c, "h", h) >= 0.1 * w * h }
    }).collect();
    Ok(Edit { fps, duration: plan["frames"].as_f64().unwrap_or(0.) / fps, shots, seen, titles, knows_titles: true, sound })
}

/// A shot number at the start of a clip or file name, such as "12A take 3". Only used to find a shot, never to miss one.
fn named(mut own: Label, clip: &Value, asset: &Value) -> Label {
    if own.shot.is_empty() {
        for name in [text(clip, "name"), text(asset, "name")] {
            let first = name.split([' ', '_', '-', '.']).next().unwrap_or("");
            let digits = first.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &first[digits..];
            if (1..=3).contains(&digits) && (1..=2).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_alphabetic()) && !rest.eq_ignore_ascii_case("k") && !rest.eq_ignore_ascii_case("p") {
                (own.shot, own.guessed) = (first.to_uppercase(), true);
                break;
            }
        }
    }
    own
}

/// From a finished video with a list of its cuts.
pub fn from_cuts(cuts: &Value, titles: &Value, labels: &Value, fps: f64, duration: f64) -> Result<Edit> {
    let rows = list(if cuts["shots"].is_array() { &cuts["shots"] } else { cuts }, "cuts")?;
    if rows.is_empty() {
        return Err("Give the cuts of this video, for example from Studio's shot detection".into());
    }
    let mut shots = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let time = |k: &str| row[k].as_f64().filter(|t| (0. ..=duration + 0.5).contains(t));
        let (Some(from), Some(to)) = (time("start"), time("end")) else { return Err("Each cut needs a start and an end inside the video".into()) };
        if to <= from { return Err("A cut ends before it starts".into()) }
        let id = Some(text(row, "id")).filter(|s| !s.is_empty()).map_or_else(|| (i + 1).to_string(), Into::into);
        let source = row["source"].as_str().map(str::to_string);
        shots.push(Shot { from, to: to.min(duration), src: row["source_start"].as_f64().unwrap_or(0.), path: source.clone(),
            source: source.filter(|_| row["source_start"].is_number()), speed: 1., still: false, reverse: false, changed_look: Value::Null,
            label: named(join(label(&labels[&id]), label(row)), row, &Value::Null), clips: vec![id], calm: (from, to), covered: Some(vec![]) });
    }
    shots.sort_by(|a, b| a.from.total_cmp(&b.from));
    let mut out = Vec::new();
    for (i, t) in list(titles, "titles")?.iter().enumerate() {
        let (Some(from), Some(to)) = (t["start"].as_f64(), t["end"].as_f64()) else { return Err("Each title needs text, start and end".into()) };
        out.push(Title { text: text(t, "text").into(), from, to, clip: text(t, "id").into() });
        let area = t["box"].as_array().filter(|b| b.len() == 4).map(|b| [0, 1, 2, 3].map(|i| b[i].as_f64().unwrap_or(0.)));
        for s in shots.iter_mut().filter(|s| s.from < to && from < s.to) {
            s.covered = s.covered.take().zip(area).map(|(mut a, b)| { a.push((format!("title {i}"), b)); a });
        }
    }
    let files: Vec<(String, PathBuf)> = shots.iter().filter_map(|s| s.source.clone()).filter_map(|s| Some((s.clone(), crate::local_path(&json!(s)).ok()?))).collect();
    let same = media::identities(&files);
    shots.iter_mut().for_each(|s| if let Some(name) = s.source.as_mut() { if let Some(one) = same.get(name) { *name = one.clone() } });
    let seen = shots.iter().map(|s| Seen { from: s.from, to: s.to, label: s.label.clone(), path: s.path.clone(), main: true }).collect();
    Ok(Edit { fps, duration, shots, seen, titles: out, knows_titles: !titles.is_null(), sound: vec![] })
}

#[derive(Clone)]
pub struct Heard {
    pub word: String,
    pub shown: String,
    pub from: f64,
    pub to: f64,
    pub sure: f64,
    /// Which transcript it comes from. Two people who talk at once have one each.
    pub voice: usize,
}
#[derive(Default)]
pub struct Speech {
    pub words: Vec<Heard>,
    /// Edit times where words may be lost.
    pub doubtful: Vec<(f64, f64)>,
    /// Audible pieces that nobody transcribed. Music and effects are not counted.
    pub unread: usize,
}

/// Spoken words on the edit's clock: from the finished sound, or from each source.
pub fn speech(edit: &Edit, whole: &Value, each: &Value) -> Result<Speech> {
    let mut s = Speech::default();
    let word = |w: &Value| -> Result<(String, f64, f64, f64)> {
        match (w["text"].as_str(), w["start"].as_f64(), w["end"].as_f64()) {
            (Some(t), Some(a), Some(b)) => Ok((t.trim().into(), a, b, w["confidence"].as_f64().unwrap_or(1.))),
            _ => Err("Each transcript word needs text, start and end".into()),
        }
    };
    let spans = |v: &Value| -> Vec<(f64, f64)> {
        ["missed", "noisy"].iter().flat_map(|k| v[*k].as_array().into_iter().flatten()).filter_map(|r| Some((r[0].as_f64()?, r[1].as_f64()?))).collect()
    };
    if !whole.is_null() {
        for w in list(&whole["words"], "words")? {
            let (shown, a, b, sure) = word(w)?;
            s.words.extend(words::split(&shown).into_iter().map(|word| Heard { word, shown: shown.clone(), from: a, to: b, sure, voice: 0 }));
        }
        s.doubtful = spans(whole);
    } else {
        let mut voices: Vec<&str> = Vec::new();
        for p in &edit.sound {
            let v = &each[&p.source];
            if v.is_null() || v["track"].as_i64().is_some_and(|t| t != p.track) {
                if !p.effect {
                    s.unread += 1;
                    s.doubtful.push((p.from, p.to));
                }
                continue;
            }
            let voice = voices.iter().position(|v| *v == p.source).unwrap_or_else(|| { voices.push(&p.source); voices.len() - 1 });
            let (end, speed) = (p.src + (p.to - p.from) * p.speed, p.speed.max(0.01));
            let on = |t: f64| p.from + (t - p.src) / speed;
            for w in list(&v["words"], "words")? {
                let (shown, a, b, sure) = word(w)?;
                // More than half of the word has to be inside the cut.
                let kept = b.min(end) - a.max(p.src);
                if kept > 0. && kept >= (b - a) * 0.6 {
                    s.words.extend(words::split(&shown).into_iter().map(|word| Heard { word, shown: shown.clone(), from: on(a.max(p.src)), to: on(b.min(end)), sure, voice }));
                }
            }
            s.doubtful.extend(spans(v).into_iter().filter(|(a, b)| *a < end && *b > p.src).map(|(a, b)| (on(a.max(p.src)), on(b.min(end)))));
        }
        s.words.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    Ok(s)
}
