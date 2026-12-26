//! Check a take for technical faults. Every finding has a time range, the number that
//! was measured, the limit it passed, and a reason in plain words.
use crate::{
    focus::{self, Picture},
    known, media_file, number,
    path::{self, Room},
    pose::{Move, Pose},
    round,
    sound::{self, Step},
    stabilize::on,
    track::{self, Frame, Tracker},
    video::{self, Info, Range},
    Result,
};
use serde_json::{json, Value};
use std::path::Path;

/// One thing measured at one moment.
struct Look {
    at: f64,
    blur: Option<f64>,
    white: f64,
    /// The white fades like burned-out footage and not like a page or an app.
    burned: bool,
    brightest: f64,
    /// How much of the picture, in percent, is featureless at each level.
    flat: [f32; 256],
}

/// Levels from here up are near white, whatever else is in the take.
const NEAR_WHITE: usize = 235;
/// A flat top below this is taken for a gray wall and not for a camera at its limit.
const LOWEST_TOP: usize = 200;

/// How much of the picture, in percent, is a large bright area without detail: near white, or stuck at `top`, the
/// brightest level of the whole take. Flat picture profiles and tinted light burn out below pure white.
fn stuck(flat: &[f32; 256], top: usize) -> f64 {
    if top < LOWEST_TOP {
        return 0.;
    }
    let level = |k: usize| flat.get(k).copied().unwrap_or(0.);
    let typical = |from: usize| {
        let mut near: [f32; 16] = std::array::from_fn(|i| level(from + i));
        near.sort_by(f32::total_cmp);
        near[10]
    };
    // Real shading, as in a bright sky or on plaster, spreads over many levels, and a burned-out area piles up on two
    // or three. So a level counts when it is far fuller than the sixth fullest of the 16 below, around and above it.
    let piled = |k: usize| level(k) > 3. * typical(k - 15).max(typical(k - 7)).max(typical(k));
    // Noise splits one tone over neighboring levels.
    (NEAR_WHITE.min(top - 5)..256).filter(|k| (k - 1..=k + 1).any(piled)).fold(0., |sum, k| sum + level(k) as f64)
}

struct Limits {
    blur: f64,
    shake: f64,
    blown: f64,
    dark: f64,
    silence_db: f64,
    silence: f64,
    silent: f64,
    clipped: f64,
    shortest: f64,
}

/// Join moments that belong together. `list` is in time order, each lasting `step`.
fn spans(list: impl Iterator<Item = (f64, f64)>, step: f64, gap: f64, shortest: f64) -> Vec<(f64, f64, Vec<f64>)> {
    let mut out: Vec<(f64, f64, Vec<f64>)> = Vec::new();
    for (t, v) in list {
        match out.last_mut() {
            Some(s) if t - s.1 <= gap => {
                s.1 = t + step;
                s.2.push(v);
            }
            _ => out.push((t, t + step, vec![v])),
        }
    }
    out.retain(|s| s.1 - s.0 >= shortest - 1e-6);
    out
}

fn middle(list: &[f64]) -> f64 {
    let mut l = list.to_vec();
    l.sort_by(f64::total_cmp);
    l.get(l.len() / 2).copied().unwrap_or(0.)
}

/// Back-and-forth travel per second as a share of the longer side, for each frame of one shot. A pan
/// that starts, stops or eases only ever leans one way at a time, so it adds nothing here.
fn wobble(poses: &[Pose], fps: f64, room: Room) -> Vec<f64> {
    let left = path::shake(poses, 0.2 * fps, room);
    let around = ((room.w.powi(2) + room.h.powi(2)) / 12.).sqrt();
    let reach = (fps * 0.5).round() as usize;
    let parts: [fn(&Move) -> f64; 3] = [|m| m.x, |m| m.y, |m| m.turn];
    let mut total = vec![0.; poses.len()];
    for (k, part) in parts.into_iter().enumerate() {
        let size = if k == 2 { around } else { 1. };
        let v: Vec<f64> = left.iter().map(|m| part(m) * size).collect();
        let mut sums = vec![0.; v.len()];
        for i in 1..v.len() {
            sums[i] = sums[i - 1] + (v[i] - v[i - 1]).abs();
        }
        for (i, t) in total.iter_mut().enumerate() {
            let (a, b) = (i.saturating_sub(reach), (i + reach).min(v.len() - 1));
            if b <= a + 2 {
                continue;
            }
            let (low, high) = v[a..=b].iter().fold((f64::MAX, f64::MIN), |r, x| (r.0.min(*x), r.1.max(*x)));
            let travel = (sums[b] - sums[a] - 2. * (high - low)).max(0.) / ((b - a) as f64 / fps);
            *t += travel * travel;
        }
    }
    total.iter().map(|t| t.sqrt() / room.w.max(room.h) * 100.).collect()
}

/// The one-second view above blurs the ends of a shaky part. Find where the picture really
/// starts and stops jumping about.
fn trim(poses: &[Pose], fps: f64, room: Room, from: usize, to: usize) -> (usize, usize) {
    let left = path::shake(poses, 0.2 * fps, room);
    let step = |i: usize| left[i].plus(&left[i.max(1) - 1].times(-1.)).distance(room.w, room.h);
    let calm = (fps * 0.08).round() as usize;
    let near = |i: usize| {
        let r = i.saturating_sub(calm).max(1)..=(i + calm).min(poses.len() - 1);
        let n = r.clone().count().max(1);
        r.map(step).sum::<f64>() / n as f64
    };
    let speeds: Vec<f64> = (from..to).map(near).collect();
    let least = middle(&speeds) * 0.45;
    let a = speeds.iter().position(|v| *v >= least).unwrap_or(0);
    let b = speeds.iter().rposition(|v| *v >= least).unwrap_or(speeds.len() - 1);
    (from + a, from + b + 1)
}

fn picture(file: &Path, info: &Info, range: Range, limits: &Limits, threads: usize) -> Result<(Vec<Value>, Vec<Value>, Value, usize)> {
    let (sw, sh) = info.small(640.);
    // Missed focus hides in a small picture, so read at twice the tracking size.
    let (w, h) = (sw * 2, sh * 2);
    let mut reader = video::frames(file, info, range, &format!(",scale={w}:{h}:flags=area"), "gray", threads)?;
    let mut tracker = Tracker::new(sw, sh);
    let every = (info.fps / 10.).round().max(1.) as usize;
    let mut looks: Vec<Look> = Vec::new();
    let mut waiting: Option<(Picture, Picture, usize)> = None;
    let mut px = vec![0u8; w * h];
    while reader.next(&mut px)? {
        let big = Picture { w, h, px: std::mem::take(&mut px) };
        let half = big.half();
        tracker.add(&half.px);
        let i = tracker.frames.len() - 1;
        // Focus is judged once the next frame has shown how fast the camera was moving.
        if let Some((big, half, at)) = waiting.take_if(|w| w.2 < i) {
            looks.last_mut().unwrap().blur = focus::blur(&big, &half, speed(&tracker.frames, at));
        }
        if i.is_multiple_of(every) {
            looks.push(exposure(&big, range.start + i as f64 / info.fps));
            waiting = Some((big, half, i));
            px = vec![0u8; w * h];
        } else {
            px = big.px;
        }
    }
    if let Some((big, half, at)) = waiting {
        looks.last_mut().unwrap().blur = focus::blur(&big, &half, speed(&tracker.frames, at));
    }
    let frames = tracker.finish();
    if frames.is_empty() {
        return Err("This video has no readable pictures".into());
    }
    let step = every as f64 / info.fps;
    let mut flags = Vec::new();
    let mut flag = |kind: &str, a: f64, b: f64, value: f64, unit: &str, limit: f64, reason: String| {
        flags.push(json!({"type": kind, "start": round(a), "end": round(b), "value": round(value), "unit": unit, "limit": limit, "reason": reason}));
    };
    let end = range.start + frames.len() as f64 / info.fps;
    let missing = range.end(info) - end;
    if missing > video::SHORT {
        flag("damaged", end, range.end(info), missing, "seconds of picture missing", video::SHORT,
            format!("The file is damaged or cut off. The last {missing:.1} seconds of the picture cannot be read."));
    } else if reader.broken > 0 {
        flag("damaged", range.start, end, reader.broken as f64, "faults while reading the picture", 0.,
            "Parts of the file are damaged and could not be read properly. Look for frozen or broken pictures.".into());
    }
    let list = |f: &dyn Fn(&Look) -> Option<f64>| looks.iter().filter_map(|l| Some((l.at, f(l)?))).collect::<Vec<_>>();
    let gap = 0.35f64.max(step * 1.5);

    // A small video cannot be sharper than its own pixels, so the limit grows
    // with them, but slower than they do: a real miss must still stand out.
    let soft = round(limits.blur * (1280. / info.wide().max(info.h as f64)).max(1.).sqrt());
    // One doubtful moment inside a soft stretch does not end it, hence the gap.
    for (a, b, v) in spans(list(&|l| l.blur.filter(|b| *b > soft)).into_iter(), step, gap, limits.shortest) {
        let v = middle(&v);
        flag("out_of_focus", a, b.min(end), v, "px of blur at 1280 px wide", soft,
            format!("Nothing in the picture is sharp. Even the sharpest edges are smeared over about {:.0} pixels, so the focus was probably missed.", v * 2.5));
    }
    let top = (looks.iter().map(|l| l.brightest).fold(0., f64::max) * 2.55).round() as usize;
    let white = list(&|l| Some(l.white.max(stuck(&l.flat, top))).filter(|v| *v > limits.blown));
    let burned = spans(list(&|l| (l.burned && l.white > limits.blown).then_some(l.white)).into_iter(), step, gap, limits.shortest);
    // Every other white moment is left to a person, however short: a page, an app and a sky behind
    // bars can look the same to this check.
    let open = white.into_iter().filter(|(t, _)| !burned.iter().any(|(a, b, _)| (*a..*b).contains(t)));
    let unsure: Vec<Value> = spans(open, step, gap, 0.).into_iter().map(|(a, b, v)| {
        let pure = looks.iter().filter(|l| (a..b).contains(&l.at)).map(|l| l.white).fold(0., f64::max);
        let is_pure = pure > limits.blown;
        let v = if is_pure { pure } else { v.into_iter().fold(0., f64::max) };
        let (unit, what) = if is_pure { ("% of the picture pure white", "pure white") } else { ("% of the picture bright without detail", "one flat bright tone below pure white") };
        json!({"type": "overexposed", "start": round(a), "end": round(b.min(end)), "value": round(v), "unit": unit, "limit": limits.blown,
            "reason": format!("From {a:.1} to {:.1} s up to {v:.0}% of the picture is {what}. It may be a page or an app, or it may be burned out. This check cannot tell, so look at it.", b.min(end))})
    }).collect();
    for (a, b, v) in burned {
        let v = v.into_iter().fold(0., f64::max);
        flag("overexposed", a, b.min(end), v, "% of the picture pure white", limits.blown,
            format!("{v:.0}% of the picture is burned out to pure white, so its detail is lost."));
    }
    for (a, b, v) in spans(list(&|l| (l.brightest < limits.dark).then_some(l.brightest)).into_iter(), step, gap, limits.shortest) {
        let v = middle(&v);
        let reason = if v < 3. { "The picture is black.".into() } else { format!("Even the brightest parts reach only {v:.0}% brightness, so the shot is badly underexposed.") };
        flag("underexposed", a, b.min(end), v, "% brightness of the brightest parts", limits.dark, reason);
    }
    let room = Room { w: sw as f64, h: sh as f64 };
    let mut wobbles = Vec::new();
    for (a, b) in path::shots(&frames) {
        let poses: Vec<Pose> = frames[a..b].iter().map(|f| f.pose).collect();
        if poses.len() < 4 {
            continue;
        }
        let w = wobble(&poses, info.fps, room);
        let over = w.iter().enumerate().filter(|(_, v)| **v > limits.shake).map(|(i, v)| (i as f64 / info.fps, *v));
        for (s, e, v) in spans(over, 1. / info.fps, 0.4, limits.shortest) {
            let at = |t: f64| (t * info.fps).round() as usize;
            let (from, to) = trim(&poses, info.fps, room, at(s - 0.5), at(e + 0.5).min(poses.len()));
            let time = |i: usize| range.start + (a + i) as f64 / info.fps;
            let v = middle(&v);
            flag("shaky", time(from), time(to), v, "% of the longer side traveled back and forth each second", limits.shake,
                format!("The camera shakes: the picture jumps back and forth by {v:.0}% of its longer side every second. Stabilizing may fix it."));
        }
        wobbles.extend(w);
    }
    let blurs: Vec<f64> = looks.iter().filter_map(|l| l.blur).collect();
    let judged = blurs.len() as f64 / looks.len() as f64;
    let measures = json!({
        "sharpest_blur_px": (!blurs.is_empty()).then(|| round(middle(&blurs))),
        "focus_judged_percent": round(judged * 100.),
        "shake_percent_per_second": round(middle(&wobbles)),
        "tracked_percent": round(frames.iter().filter(|f| f.sure).count() as f64 / frames.len() as f64 * 100.),
        "rolling_shutter": track::readout(&frames, sh).map(round),
        "white_percent": round(middle(&looks.iter().map(|l| l.white).collect::<Vec<_>>())),
        "flat_bright_percent": round(middle(&looks.iter().map(|l| stuck(&l.flat, top)).collect::<Vec<_>>())),
        "brightest_percent": round(middle(&looks.iter().map(|l| l.brightest).collect::<Vec<_>>())),
        "shots": path::shots(&frames).len(),
    });
    Ok((flags, unsure, measures, frames.len()))
}

/// Fastest movement just before or after a frame, in the pixels of the picture focus is read from.
fn speed(frames: &[Frame], at: usize) -> (f64, f64) {
    let step = |p: usize, q: usize| match (frames.get(p), frames.get(q)) {
        (Some(p), Some(q)) if p.shot == q.shot => {
            let m = q.pose.after(&p.pose.inverse());
            (m.x.abs() * 2., m.y.abs() * 2.)
        }
        _ => (0., 0.),
    };
    let (a, b) = (step(at.wrapping_sub(1), at), step(at, at + 1));
    (a.0.max(b.0), a.1.max(b.1))
}

fn exposure(p: &Picture, at: f64) -> Look {
    let mut count = [0u32; 256];
    let (mut soft, mut hard, mut pale, mut flat) = (0u32, 0u32, 0u32, 0u32);
    for row in p.px.chunks_exact(p.w).step_by(2) {
        for x in (0..p.w - 9).step_by(2) {
            let v = row[x];
            let step = |i: usize| row[x + i].abs_diff(row[x + i + 3]);
            count[v as usize] += 1;
            // Three gentle steps in a row, so the edge of a flat pale panel does not count.
            soft += ((205..=250).contains(&v) && [0, 3, 6].iter().all(|i| (2..16).contains(&step(*i)))) as u32;
            hard += (v.max(row[x + 3]) >= 250 && step(0) >= 60) as u32;
            if (205..=250).contains(&v) {
                pale += 1;
                flat += row[x + 1..x + 10].iter().all(|n| *n == v) as u32;
            }
        }
    }
    let all = count.iter().sum::<u32>() as f64;
    let white = count[254..].iter().sum::<u32>() as f64 / all;
    // Burned-out footage fades into its white. The white of a page or title ends at hard dark edges, but so do bars before a sky.
    let page = hard > 0 && soft as f64 <= 0.12 * hard as f64;
    // An app has soft shadows that fade too. But next to its white it has areas of exactly one level,
    // which a camera's noise hardly ever leaves. That is a reason to doubt, not proof of an app.
    let app = hard > 0 && flat as f64 >= 0.25 * pale.max(1) as f64;
    // The level that all but the brightest 0.3% stay under, so one lamp lights a night scene.
    let mut left = all * 0.003;
    let mut top = 255;
    while top > 0 && left > count[top] as f64 {
        left -= count[top] as f64;
        top -= 1;
    }
    Look { at, blur: None, white: white * 100., burned: !page && !app, brightest: top as f64 / 2.55, flat: flat_levels(p) }
}

/// Cut the picture into cells of 8 by 8 pixels and count the featureless ones by their average level.
fn flat_levels(p: &Picture) -> [f32; 256] {
    const SIDE: usize = 8;
    const N: u32 = (SIDE * SIDE) as u32;
    let mut count = [0f32; 256];
    let share = 100. / ((p.w / SIDE) * (p.h / SIDE)).max(1) as f32;
    let mut cells = vec![(0u32, 0u32); p.w / SIDE];
    for rows in p.px.chunks_exact(p.w * SIDE) {
        cells.fill((0, 0));
        for row in rows.chunks_exact(p.w) {
            for (c, px) in cells.iter_mut().zip(row.chunks_exact(SIDE)) {
                for v in px {
                    c.0 += *v as u32;
                    c.1 += *v as u32 * *v as u32;
                }
            }
        }
        for (sum, squares) in &cells {
            // A spread of up to 3 levels: noise and compression around a burned-out tone stay below it.
            if squares * N - sum * sum <= 9 * N * N {
                count[((sum + N / 2) / N) as usize] += share;
            }
        }
    }
    count
}

/// `heard` is how many of the steps hold sound from the file. Any after them are silence up to the end of the picture.
fn sound_flags(steps: &[Step], heard: usize, track: usize, from: f64, limits: &Limits) -> (Vec<Value>, Value) {
    let time = |i: usize| from + i as f64 * sound::STEP;
    let end = time(steps.len());
    let quiet = |s: &Step| s.level < limits.silence_db;
    let share = steps.iter().filter(|s| quiet(s)).count() as f64 / steps.len() as f64 * 100.;
    let mut flags = Vec::new();
    let mut flag = |kind: &str, a: f64, b: f64, value: f64, unit: &str, limit: f64, reason: String| {
        flags.push(json!({"type": kind, "audio_track": track, "start": round(a), "end": round(b), "value": round(value),
            "unit": unit, "limit": limit, "reason": reason}));
    };
    let list = |f: &dyn Fn(&Step) -> Option<f64>| steps.iter().enumerate().filter_map(|(i, s)| Some((time(i), f(s)?))).collect::<Vec<_>>();
    if share > limits.silent {
        let reason = if heard == 0 { "This track holds no sound at all in this part of the take.".into() }
            else if share > 99. { "There is no usable sound on this track. The microphone may have been off or muted.".into() }
            else { format!("{share:.0}% of this track is silent. Check that the right microphone was recorded.") };
        flag("mostly_silent", from, end, share, "% of the time silent", limits.silent, reason);
    }
    if share <= 99. {
        for (a, b, v) in spans(list(&|s| quiet(s).then_some(s.level)).into_iter(), sound::STEP, sound::STEP * 1.6, limits.silence) {
            let v = middle(&v);
            flag("silent", a, b, v, "dB average level", limits.silence_db, if b > time(heard) + sound::STEP {
                format!("The sound stops at {a:.1} s, {:.1} seconds before the picture does.", b - a)
            } else {
                format!("The sound drops out for {:.1} seconds.", b - a)
            });
        }
    }
    let loud = |s: &Step| (s.stuck * 100. > limits.clipped).then_some(s.stuck * 100.);
    for (a, b, v) in spans(list(&loud).into_iter(), sound::STEP, 0.3, sound::STEP) {
        // A few touching samples are inaudible. Half a millisecond of them is not.
        if v.iter().sum::<f64>() / 100. * sound::STEP < 0.0005 {
            continue;
        }
        // The share over the whole range, quiet moments included.
        let v = v.iter().sum::<f64>() * sound::STEP / (b - a);
        flag("clipped_sound", a, b, v, "% of samples stuck at full scale", limits.clipped,
            format!("The recording level was too high: {v:.1}% of the sound is cut off at full scale and will crackle."));
    }
    let levels: Vec<f64> = steps.iter().map(|s| s.level).collect();
    (flags, json!({"audio_track": track, "silent_percent": round(share), "typical_level_db": round(middle(&levels))}))
}

pub fn run(_folder: &Path, config: &Value) -> Result<Value> {
    known(config, &["file", "start", "end", "picture", "sound", "threads", "blur_px", "shake_percent", "blown_percent", "dark_percent",
        "silence_db", "silence_seconds", "silent_percent", "clipped_percent", "shortest_seconds"])?;
    let file = media_file(&config["file"])?;
    let limits = Limits {
        blur: number(config, "blur_px", 2.4, 1., 20.)?,
        shake: number(config, "shake_percent", 6., 0.5, 100.)?,
        blown: number(config, "blown_percent", 12., 1., 100.)?,
        dark: number(config, "dark_percent", 18., 1., 60.)?,
        silence_db: number(config, "silence_db", -55., -90., -20.)?,
        silence: number(config, "silence_seconds", 3., 0.1, 600.)?,
        silent: number(config, "silent_percent", 75., 10., 100.)?,
        clipped: number(config, "clipped_percent", 0.4, 0.01, 50.)?,
        shortest: number(config, "shortest_seconds", 0.4, 0.1, 60.)?,
    };
    let threads = number(config, "threads", 4., 1., 32.)? as usize;
    let (see, hear) = (on(config, "picture")?, on(config, "sound")?);
    let info = video::info(&file)?;
    let range = Range::read(config, &info)?;
    let (seen, heard) = std::thread::scope(|s| {
        let tracks: Vec<_> = info.audio.iter().enumerate().filter(|_| hear).map(|(i, a)| {
            let file = &file;
            s.spawn(move || sound::read(file, i, a.channels, range))
        }).collect();
        let seen = see.then(|| picture(&file, &info, range, &limits, threads)).transpose();
        let heard: Vec<_> = tracks.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("The sound could not be read".into()))).collect();
        (seen, heard)
    });
    let (mut flags, unsure, measures, frames) = seen?.unwrap_or((vec![], vec![], Value::Null, 0));
    let mut tracks = Vec::new();
    let end = range.end(&info);
    for (i, steps) in heard.into_iter().enumerate() {
        let mut steps = steps?;
        // Sound that stops before the picture does is silence from there on.
        let heard = steps.len();
        steps.resize(heard.max(((end - range.start) / sound::STEP) as usize).max(1), Step { level: -120., stuck: 0. });
        let (more, about) = sound_flags(&steps, heard, i, range.start, &limits);
        flags.extend(more);
        tracks.push(about);
    }
    if hear && info.audio.is_empty() {
        flags.push(json!({"type": "no_sound", "start": range.start, "end": round(end),
            "value": 0, "unit": "sound tracks", "limit": 1, "reason": "This take was recorded without any sound track."}));
    }
    flags.sort_by(|a, b| a["start"].as_f64().unwrap_or(0.).total_cmp(&b["start"].as_f64().unwrap_or(0.)));
    let note = (!unsure.is_empty()).then(|| unsure.iter().filter_map(|u| u["reason"].as_str()).collect::<Vec<_>>().join(" "));
    // A take with something left to decide has not passed and has not failed.
    let passed = if !flags.is_empty() { json!(false) } else if unsure.is_empty() { json!(true) } else { Value::Null };
    let review = passed != true;
    // Passing means no fault was found, not that the take is good. What the check cannot see goes with every answer about the picture.
    let limits = if measures.is_null() { vec![] } else {
        vec!["A burned-out window, sky or wall can be missed when a lamp, caption or other small thing in the take is brighter, and in dim or warm-colored light. Look at bright areas yourself."]
    };
    Ok(json!({"preset": "take_check", "source": file, "duration": round(info.duration), "frames": frames, "passed": passed,
        "flags": flags, "unsure": unsure, "note": note, "limits": limits, "picture": measures, "sound": tracks, "original_preserved": true, "review_required": review}))
}
