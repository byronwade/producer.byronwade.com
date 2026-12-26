//! Turn a video into another shape with a virtual camera that follows a tracked subject,
//! or the movement and detail when no subject was chosen.
use crate::{
    camera::{self, Limits, Pin},
    choice, earlier, fine, interest, keep_corrections, list, mark, media_file, micros, number, own, render, round, time_of, times,
    track::{self, State, Track},
    unused, video, Rect, Result,
};
use serde_json::{json, Value};
use std::path::Path;

/// A part of the source that should stay in the frame.
struct Keep {
    name: String,
    from: f64,
    to: f64,
    fixed: Option<Rect>,
    track: Option<Track>,
}

impl Keep {
    /// Where it is, or for a lead time around its span, where it will be.
    fn at(&self, time: f64, lead: f64) -> Option<Rect> {
        if time < self.from - lead || time >= self.to + lead {
            return None;
        }
        self.fixed.or_else(|| {
            let t = self.track.as_ref()?;
            let i = nearest(&t.times, time);
            ((t.times[i] - time).abs() < 0.1).then(|| t.rows[i].at).flatten()
        })
    }

    /// Whether any of these frames is in its span. Another shot's areas are not in this one.
    fn within(&self, times: &[f64]) -> bool {
        let i = times.partition_point(|t| *t < self.from);
        times.get(i).is_some_and(|t| *t < self.to)
    }
}

fn nearest(times: &[f64], t: f64) -> usize {
    let i = times.partition_point(|x| *x < t);
    if i == times.len() || (i > 0 && t - times[i - 1] < times[i] - t) { i - 1 } else { i }
}

/// A place in the picture a person fixed for the camera.
struct Key {
    time: f64,
    until: f64,
    x: Option<f64>,
    y: Option<f64>,
    zoom: Option<f64>,
}

fn key(v: &Value) -> Result<Key> {
    let time = time_of(&v["time"])?;
    let share = |k: &str| match &v[k] {
        Value::Null => Ok(None),
        n => n.as_f64().filter(|n| (0. ..=1.).contains(n)).map(Some).ok_or_else(|| format!("A keyframe's {k} must be a share of the picture from 0 to 1")),
    };
    let k = Key {
        time, x: share("x")?, y: share("y")?,
        until: if v["until"].is_null() { time } else { time_of(&v["until"])? },
        zoom: if v["zoom"].is_null() { None } else { Some(number(v, "zoom", 1., 1., 8.)?) },
    };
    if k.until < time {
        return Err("A keyframe cannot end before it starts".into());
    }
    if k.x.is_none() && k.y.is_none() && k.zoom.is_none() {
        return Err("A keyframe needs x, y or zoom".into());
    }
    Ok(k)
}

/// The zoom at each frame. Each change eases in over the second before its keyframe, but
/// starts no earlier than the cut or the keyframe before it.
fn zooms(t: &[f64], starts: &[usize], keys: &[Key], base: f64) -> Vec<f64> {
    let mut out = vec![base; t.len()];
    let (mut placed, mut held) = (0, 0); // first and last frame of the keyframe before
    for k in keys {
        let Some(z) = k.zoom else { continue };
        let i = nearest(t, k.time);
        let shot = starts[starts.partition_point(|s| *s <= i) - 1];
        let from = shot.max(if held < i { held } else { placed });
        (placed, held) = (i, i.max(t.partition_point(|x| *x <= k.until).max(1) - 1));
        let ease = 1f64.min(t[i] - t[from]);
        let old = out[i];
        for j in from..t.len() {
            let p = if j >= i { 1. } else { ((t[j] - t[i]) / ease + 1.).clamp(0., 1.) };
            out[j] = old + (z - old) * p * p * (3. - 2. * p);
        }
    }
    out
}

type Span = (f64, f64);

fn meet(a: Span, b: Span) -> Option<Span> {
    let c = (a.0.max(b.0), a.1.min(b.1));
    (c.0 <= c.1).then_some(c)
}

/// The part of `a` that is in `b`, or else the point of `a` closest to it.
fn toward(a: Span, b: Span) -> Span {
    meet(a, b).unwrap_or(if b.0 > a.1 { (a.1, a.1) } else { (a.0, a.0) })
}

/// Where the crop's center may be along one axis so that something stays in view.
fn holding(s: Span, size: f64, edge: f64) -> Option<Span> {
    let edge = (edge * size).min((size - (s.1 - s.0)) / 2.);
    (edge >= 0.).then(|| (s.1 + edge - size / 2., s.0 - edge + size / 2.))
}

struct Aim {
    subject: Option<Span>,
    keeps: Vec<Span>,
    /// Center found from movement and detail, when there is no subject.
    hint: Option<f64>,
    size: f64,
    /// Middle of the clear part of the finished picture, from its own middle.
    shift: f64,
    /// Shares at the start and end of the frame to leave clear.
    clear: Span,
    top: bool,
}

/// The camera may rest anywhere in this span.
fn corridor(a: &Aim, room: f64) -> Span {
    let bounds = (a.size / 2., 1. - a.size / 2.);
    let around = |c: f64, r: f64| (c - r * a.size, c + r * a.size);
    let (mut must, mut best) = (bounds, bounds);
    if let Some(s) = a.subject {
        let mid = (s.0 + s.1) / 2.;
        must = holding(s, a.size, 0.04).unwrap_or(if a.top { (s.0 + a.size * 0.47, s.0 + a.size * 0.47) } else { (mid, mid) });
        best = around(mid - a.shift * a.size, room);
        // Stay out of the clear areas wherever the picture's own edges allow it.
        let free = (s.1 - a.size * (0.5 - a.clear.1), s.0 + a.size * (0.5 - a.clear.0));
        if a.clear != (0., 0.) && free.0 <= free.1 {
            must = toward(must, free);
        }
    } else if let Some(h) = a.hint {
        best = around(h, room * 1.5);
    }
    for k in &a.keeps {
        // Something wider than the frame cannot be kept, so it should not pull the camera either.
        if let Some(need) = holding(*k, a.size, 0.01) {
            must = toward(must, need);
        }
    }
    let c = toward(toward(must, best), bounds);
    (c.0.clamp(bounds.0, bounds.1), c.1.clamp(bounds.0, bounds.1))
}

/// Shares of an area seen over many frames.
#[derive(Default)]
struct Seen {
    sum: f64,
    whole: usize,
    frames: usize,
    worst: Option<(f64, f64)>,
}

impl Seen {
    fn add(&mut self, share: f64, time: f64) {
        self.sum += share;
        self.frames += 1;
        self.whole += (share >= 0.95) as usize;
        if self.worst.is_none_or(|w| share < w.0) {
            self.worst = Some((share, time));
        }
    }
    fn mean(&self) -> f64 {
        self.sum / self.frames.max(1) as f64
    }
    fn json(&self) -> Value {
        let Some((share, time)) = self.worst else { return Value::Null };
        json!({"percent": round(self.mean() * 100.), "frames_fully_visible_percent": round(self.whole as f64 / self.frames as f64 * 100.), "worst_percent": round(share * 100.), "worst_time": round(time), "frames": self.frames})
    }
}

fn visible(what: &Rect, crop: &Rect) -> f64 {
    what.common(crop) / what.common(&Rect { x: 0., y: 0., w: 1., h: 1. }).max(1e-9)
}

fn background(config: &Value) -> Result<String> {
    match &config["background"] {
        Value::Null => Ok("blur".into()),
        v => v.as_str().filter(|s| *s == "blur" || (s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())))
            .map(str::to_string).ok_or_else(|| "background must be blur or a color such as #000000".into()),
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let source = media_file(&config["file"])?;
    let aspect = choice(config, "aspect", &["9:16", "1:1", "4:5", "16:9"])?;
    let mode = choice(config, "mode", &["fill", "fit"])?;
    let video_name = format!("reframed-{}.mp4", aspect.replace(':', "x"));
    unused(output, &["camera.json", &video_name])?;
    let others = own::others(output);
    let (aw, ah, w, h) = match aspect {
        "9:16" => (9., 16., 1080, 1920),
        "1:1" => (1., 1., 1080, 1080),
        "4:5" => (4., 5., 1080, 1350),
        _ => (16., 9., 1920, 1080),
    };
    let long = number(config, "long_side", w.max(h) as f64, 160., 7680.)? / w.max(h) as f64;
    let even = |v: usize| (v as f64 * long / 2.).round() as usize * 2;
    let size = (even(w), even(h));
    let id = mark(&source)?;
    let old = earlier(config, "reframe", &source, &id)?.unwrap_or_default();
    let fixed = keep_corrections(list(config, "keyframes")?, &old["keyframes"], &times(config, "remove")?)?;
    let keys: Vec<Key> = fixed.iter().map(key).collect::<Result<_>>()?;
    let room = number(config, "room", 0.1, 0., 0.45)?;
    let zoom = number(config, "zoom", 1., 1., 8.)?;
    let (speed, acceleration) = (number(config, "max_speed", 1.5, 0.05, 20.)?, number(config, "max_acceleration", 3., 0.05, 200.)?);
    if !config["clear"].is_null() && !config["clear"].is_object() {
        return Err("clear needs top or bottom, each a share of the picture from 0 to 0.8".into());
    }
    let clear = (number(&config["clear"], "top", 0., 0., 0.8)?, number(&config["clear"], "bottom", 0., 0., 0.8)?);
    if clear.0 + clear.1 > 0.85 {
        return Err("The clear areas leave no room for a picture".into());
    }
    let quality = number(config, "quality", 18., 0., 40.)?;
    let threads = number(config, "threads", 4., 1., 32.)? as usize;
    let behind = background(config)?;
    let draw = match &config["render"] {
        Value::Null => true,
        v => v.as_bool().ok_or("render must be true or false")?,
    };
    let range = (number(config, "start", 0., 0., 1e7)?, if config["end"].is_null() { None } else { Some(time_of(&config["end"])?) });
    if range.1.is_some_and(|e| e <= range.0) {
        return Err("The end must be after the start".into());
    }
    let info = video::probe(&source)?;
    if draw && info.hdr {
        return Err("This recording is HDR, which would come out with the wrong colors. Make a standard color copy first, or set render to false to get only the camera path.".into());
    }
    let subject = if config["track"].is_null() { None } else { Some(track::load(&config["track"], &source, &id)?) };
    let mut keeps = Vec::new();
    for (i, k) in list(config, "keep")?.iter().enumerate() {
        let track = if k["track"].is_null() { None } else { Some(track::load(&k["track"], &source, &id)?.0) };
        keeps.push(Keep {
            name: match &k["name"] {
                Value::Null => format!("Area {}", i + 1),
                v => v.as_str().ok_or("The name of an area to keep must be text")?.to_string(),
            },
            from: number(k, "start", 0., 0., 1e7)?, to: number(k, "end", f64::MAX, 0., f64::MAX)?,
            fixed: if track.is_none() { Some(Rect::read(k)?) } else { None }, track,
        });
    }

    // A track already holds the frame times and cuts. Otherwise look at the video.
    let given = if config["cuts"].is_null() { None } else { Some(times(config, "cuts")?) };
    let covers = |t: &(Track, bool)| t.1 || (range.0 >= t.0.times[0] - 0.001 && range.1.is_some_and(|e| e <= t.0.times[t.0.times.len() - 1] + 0.1));
    let ready = subject.as_ref().filter(|t| covers(t) && given.is_none());
    let sighted = subject.as_ref().is_some_and(|t| t.0.rows.iter().any(|r| r.at.is_some()));
    let survey = if ready.is_some() { None } else { Some(interest::survey(&source, &info, range, given)?) };
    let (t, cuts) = match (&survey, ready) {
        (Some(s), _) => (s.times.clone(), s.cuts.clone()),
        (None, Some((k, _))) => {
            let a = k.times.partition_point(|x| *x < range.0 - 0.0005);
            let b = range.1.map_or(k.times.len(), |e| k.times.partition_point(|x| *x < e - 0.0005));
            if a >= b {
                return Err("There are no frames in this part of the video".into());
            }
            (k.times[a..b].to_vec(), k.cuts.iter().filter(|c| **c > a && **c < b).map(|c| c - a).collect())
        }
        _ => unreachable!(),
    };
    let n = t.len();
    if keys.iter().any(|k| k.time < t[0] - 0.05 || k.time > t[n - 1] + 0.05) {
        return Err("A keyframe is outside this part of the video".into());
    }
    let rows: Vec<Option<(Rect, State)>> = t.iter().map(|time| {
        let k = &subject.as_ref()?.0;
        let i = nearest(&k.times, *time);
        let r = k.rows[i];
        r.at.filter(|_| (k.times[i] - time).abs() < 0.1).map(|b| (b, r.state))
    }).collect();
    let mut starts = vec![0];
    starts.extend(&cuts);
    let zoomed = zooms(&t, &starts, &keys, zoom);
    let shape = info.width / info.height;
    let full = ((aw / ah / shape).min(1.), (shape * ah / aw).min(1.));

    let (mut cx, mut cy) = (vec![0.5; n], vec![0.5; n]);
    let mut shots = Vec::new();
    let (mut fast, mut hard, mut still) = (0f64, 0f64, 0usize);
    let limits = |size: f64| Limits { speed: speed * size, acceleration: acceleration * size };
    // Time enough to have arrived before a protected area appears.
    let lead = 2. * speed / acceleration * 1.25;
    if mode == "fill" {
        for (s, a) in starts.iter().enumerate() {
            let b = starts.get(s + 1).copied().unwrap_or(n);
            let time = &t[*a..b];
            let keeps: Vec<&Keep> = keeps.iter().filter(|k| k.within(time)).collect();
            let has = rows[*a..b].iter().filter(|r| r.is_some()).count();
            let least = zoomed[*a..b].iter().fold(1f64, |m, z| m.max(*z));
            let sizes = (full.0 / least, full.1 / least);
            let hints = survey.as_ref().filter(|_| !sighted).map(|v| (v.centers(s, time, 0, sizes.0), v.centers(s, time, 1, sizes.1)));
            let certain = hints.as_ref().map(|h| if full.0 < full.1 { h.0 .1 } else { h.1 .1 });
            // When nothing stands out, rest, or go straight from one keyframe to the next.
            let hints = hints.filter(|_| certain > Some(0.15));
            let mut raised = false;
            for axis in 0..2 {
                let whole = if axis == 0 { full.0 } else { full.1 };
                let span = |r: &Rect| if axis == 0 { (r.x, r.x + r.w) } else { (r.y, r.y + r.h) };
                let (lo, hi): (Vec<f64>, Vec<f64>) = (*a..b).map(|i| corridor(&Aim {
                    subject: rows[i].as_ref().map(|r| span(&r.0)),
                    keeps: keeps.iter().filter_map(|k| k.at(t[i], lead)).map(|r| span(&r)).collect(),
                    hint: hints.as_ref().map(|h| if axis == 0 { h.0 .0[i - a] } else { h.1 .0[i - a] }),
                    size: whole / zoomed[i],
                    shift: if axis == 1 { (clear.0 - clear.1) / 2. } else { 0. },
                    clear: if axis == 1 { clear } else { (0., 0.) },
                    top: axis == 1,
                }, room)).unzip();
                let pins: Vec<Pin> = keys.iter().filter_map(|k| {
                    let at = if axis == 0 { k.x? } else { k.y? };
                    // A hold goes on in the next shots, unless it ends at the cut.
                    let first = nearest(&t, k.time);
                    let i = first.max(*a);
                    let half = whole / zoomed[i.min(b - 1)] / 2.;
                    (i < b && (first >= *a || k.until > t[*a] + 0.001)).then(|| Pin { from: t[i], to: k.until.max(t[i]).min(t[b - 1]), at: at.clamp(half, 1. - half) })
                }).collect();
                let size = whole / least;
                let (p, r) = camera::path(time, &lo, &hi, &pins, &limits(size));
                raised |= r;
                let m = camera::measure(time, &p);
                (fast, hard) = (fast.max(m.0 / size), hard.max(m.1 / size));
                (if axis == 0 { &mut cx } else { &mut cy })[*a..b].copy_from_slice(&p);
            }
            still += (a + 1..b).filter(|i| (cx[*i] - cx[i - 1]).abs() + (cy[*i] - cy[i - 1]).abs() < 1e-5).count() + 1;
            let mut shot = json!({"start": round(time[0]), "end": round(time[time.len() - 1]), "followed": if has > 0 { "subject" } else if hints.is_some() { "movement and detail" } else { "nothing" }});
            if let Some(c) = certain {
                shot["certainty"] = round(c).into();
            }
            if raised {
                shot["limits_exceeded_for_keyframes"] = true.into();
            }
            shots.push(shot);
        }
    }

    let crops: Vec<Rect> = (0..n).map(|i| {
        if mode == "fit" {
            return Rect { x: 0., y: 0., w: 1., h: 1. };
        }
        let (w, h) = (full.0 / zoomed[i], full.1 / zoomed[i]);
        Rect { x: (cx[i] - w / 2.).clamp(0., 1. - w), y: (cy[i] - h / 2.).clamp(0., 1. - h), w, h }
    }).collect();
    let (mut subject_seen, mut keep_seen, mut covered) = (Seen::default(), Vec::new(), 0.);
    // How much of the frame's height the picture fills in fit.
    let bar = if mode == "fit" { (1. - (aw / ah / shape).min(1.)) / 2. } else { 0. };
    for i in 0..n {
        let Some((r, state)) = &rows[i] else { continue };
        if *state != State::Guess {
            subject_seen.add(visible(r, &crops[i]), t[i]);
            let place = |y: f64| bar + ((y - crops[i].y) / crops[i].h).clamp(0., 1.) * (1. - 2. * bar);
            let (top, low) = (place(r.y), place(r.y + r.h));
            covered += ((clear.0 - top).max(0.) + (low - (1. - clear.1)).max(0.)).min(low - top) / (low - top).max(1e-6);
        }
    }
    let mut advice: Vec<String> = Vec::new();
    for k in &keeps {
        let mut seen = Seen::default();
        (0..n).for_each(|i| if let Some(r) = k.at(t[i], 0.) { seen.add(visible(&r, &crops[i]), t[i]) });
        if seen.frames > 0 && seen.mean() < 0.95 {
            advice.push(format!("{} does not fit in this shape all the time. Use fit, or a wider shape, to keep it whole.", k.name));
        }
        let mut row = json!({"name": k.name, "visible": seen.json()});
        if seen.frames == 0 {
            row["note"] = "This area has no frames in this part of the video".into();
        }
        keep_seen.push(row);
    }
    let covered = covered / subject_seen.frames.max(1) as f64;
    if subject_seen.frames > 0 && subject_seen.mean() < 0.95 {
        advice.push("Part of the subject is cut off. Try fit, a wider shape, or a higher speed limit.".into());
    }
    if covered > 0.05 {
        advice.push("The subject still reaches into the clear area. A zoom above 1 gives the camera room to move up and down.".into());
    }
    let damaged = survey.as_ref().map_or_else(|| subject.as_ref().is_some_and(|s| s.0.damaged), |s| s.damaged);
    if damaged {
        advice.insert(0, video::damage(n));
    }
    if mode == "fit" && !fixed.is_empty() {
        advice.push("Fit shows the whole picture, so camera keyframes are kept but not used.".into());
    }
    if subject.is_some() {
        let blind = rows.iter().filter(|r| r.is_none()).count();
        if blind > 0 {
            advice.push(format!("The track has no subject in {blind} of {n} frames. The camera rests there."));
        }
    }

    // What a track is not sure of, this video is not sure of either.
    let mut unsure = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for (name, k) in subject.iter().map(|s| (None, &s.0)).chain(keeps.iter().filter_map(|k| Some((Some(k), k.track.as_ref()?)))) {
        let who = name.map_or("The subject".into(), |k: &Keep| k.name.clone());
        let Some(list) = &k.unsure else {
            warnings.push(format!("{who}: this track is from an earlier version, which did not say where it may have followed someone else. Check it, or track again."));
            continue;
        };
        let (from, to) = name.map_or((t[0], t[n - 1]), |k| (t[0].max(k.from), t[n - 1].min(k.to)));
        let mut here: Vec<Value> = list.iter().filter(|u| u["start"].as_f64() <= Some(to + 0.001) && u["end"].as_f64() >= Some(from - 0.001)).cloned().collect();
        if let Some(first) = here.iter().find(|u| u["followed"] == true) {
            warnings.push(format!("{who} may be someone else from {} to {} seconds. {} Check who it is there, and draw a box in the track to confirm or correct it.", first["start"], first["end"], first["reason"].as_str().unwrap_or_default()));
        } else if let Some(first) = here.first() {
            warnings.push(format!("{who} may be in the picture at {} seconds, but the track was not sure and did not follow. Check it there.", first["start"]));
        }
        for u in &mut here {
            u["of"] = name.map_or("subject".into(), |k| k.name.clone().into());
        }
        unsure.extend(here);
    }
    // Right after the word about damage, if there is one.
    let first = damaged as usize;
    advice.splice(first..first, warnings.iter().cloned());

    let mut path = Vec::new();
    for (s, a) in starts.iter().enumerate().filter(|_| mode == "fill") {
        let b = starts.get(s + 1).copied().unwrap_or(n);
        let points: Vec<Vec<f64>> = (*a..b).map(|i| vec![crops[i].cx(), crops[i].cy(), full.0 / crops[i].w]).collect();
        for i in camera::simplify(&t[*a..b], &points, |_| full.0.min(full.1) * 0.004) {
            path.push(json!({"time": micros(t[a + i]), "x": fine(points[i][0]), "y": fine(points[i][1]), "zoom": round(points[i][2])}));
        }
    }
    let frames: Vec<Value> = t.iter().zip(&crops).map(|(t, c)| json!([micros(*t), fine(c.x), fine(c.y), fine(c.w), fine(c.h)])).collect();
    let data = json!({"source": source, "aspect": aspect, "fields": ["time", "x", "y", "width", "height"], "cuts": cuts, "frames": frames});

    let (file, made) = (output.join("camera.json"), output.join(&video_name));
    let ((), left) = own::attempt(output, |desk| {
        let mut files = Vec::new();
        if draw {
            let to = desk.file(&video_name)?;
            let job = render::Job { source: &source, info: &info, range, size, quality, threads, to: &to };
            if mode == "fit" {
                render::fit(&job, &behind)?;
            } else {
                let half = 0.5 / info.rate.1;
                render::fill(&job, |time| {
                    // The frame on screen, then its place in the move, never across a cut.
                    let i = t.partition_point(|x| *x <= time + half).max(1) - 1;
                    let j = if time > t[i] { i + 1 } else { i.max(1) - 1 };
                    let shot = |k: usize| cuts.partition_point(|c| *c <= k);
                    if j >= n || shot(i) != shot(j) || i == j {
                        return crops[i];
                    }
                    crops[i].mix(&crops[j], ((time - t[i]) / (t[j] - t[i])).clamp(0., 1.))
                })?;
            }
            files.push(to);
        }
        files.push(desk.with("camera.json", data.to_string().as_bytes())?);
        desk.publish(files)
    })?;
    let followed = if mode == "fit" { "nothing" } else if sighted { "subject" } else { "movement and detail" };
    let mut result = json!({
        "preset": "reframe", "source": source, "source_mark": id, "damaged": damaged, "aspect": aspect, "mode": mode, "output": draw.then_some(&made),
        "width": size.0, "height": size.1, "fps": round(info.rate.1), "frames": n, "camera": file, "followed": followed,
        "subject_visible": subject_seen.json(), "keep": keep_seen, "clear_area_covered_percent": round(covered * 100.),
        "shots": shots, "path": path, "keyframes": fixed, "advice": advice, "unsure": unsure, "original_preserved": true, "review_required": true,
    });
    if mode == "fill" {
        result["motion"] = json!({"max_speed": round(fast), "max_acceleration": round(hard), "speed_limit": speed, "acceleration_limit": acceleration, "unit": "frame widths or heights a second", "still_percent": round(still as f64 / n as f64 * 100.)});
    }
    if followed == "movement and detail" {
        warnings.insert(0, "No subject was chosen, so the camera followed movement and detail. It does not recognize people or objects.".into());
    }
    warnings.insert(0, track::WATCH.into());
    warnings.extend(others.into_iter().chain(left));
    result["note"] = warnings.join(" ").into();
    Ok(result)
}
