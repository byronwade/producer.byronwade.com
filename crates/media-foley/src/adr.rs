//! Fit a re-recorded line to the timing of the original, stretching speech only as far as sounds natural.
use crate::{
    align::{pairs, solve, Knot},
    audio::{mono, Source},
    dsp::Rng,
    media_file, number, round, seed,
    speech::{listen, Line, Region, Sort},
    stretch::stretch,
    tone::{learn, Noise},
    wav::Writer,
    Result,
};
use serde_json::{json, Value};
use std::{ops::Range, path::Path};

const LONGEST: f64 = 60.;
/// A syllable further off than this is reported, since viewers begin to notice.
const NOTICE: f64 = 0.045;

struct Take<'a> {
    source: Source<'a>,
    start: f64,
    samples: Vec<f32>,
    mono: Vec<f32>,
    line: Line,
}

impl Take<'_> {
    fn seconds(&self) -> f64 {
        self.mono.len() as f64 / self.source.format.rate as f64
    }
}

fn load<'a>(file: &'a Path, config: &Value, name: &str) -> Result<Take<'a>> {
    let source = Source::open(file, config, &format!("{name}_track"))?;
    let start = number(config, &format!("{name}_start"), 0., 0., 1e6)?;
    let end = match &config[format!("{name}_end")] {
        Value::Null => None,
        _ => Some(number(config, &format!("{name}_end"), 0., 0., 1e6)?),
    };
    if end.is_some_and(|e| e <= start) {
        return Err(format!("The {name} line must end after it starts"));
    }
    let long = || format!("The {name} line is longer than a minute. Choose one line with {name}_start and {name}_end.");
    if end.is_some_and(|e| e - start > LONGEST) {
        return Err(long());
    }
    let samples = source.read(start, Some(end.unwrap_or(start + LONGEST + 1.)))?;
    let mono = mono(&samples, source.format.channels);
    if mono.len() as f64 > (LONGEST + 0.5) * source.format.rate as f64 {
        return Err(long());
    }
    let line = listen(&mono, source.format.rate).ok_or_else(|| format!("No speech was found in the {name} line"))?;
    Ok(Take { source, start, samples, mono, line })
}

/// A moment fixed by hand. A pin in a pause holds the speech beside it, so it is moved to where that speech starts or stops.
struct Pin {
    asked: (f64, f64),
    at: (f64, f64),
}

/// How a replacement syllable was placed.
struct Match {
    from: f64,
    target: Option<f64>,
    /// The original syllable it belongs to, when one starts there.
    partner: Option<usize>,
    /// A pin stands between this syllable and its place in the original.
    blocked: bool,
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let (first, second) = (media_file(&config["original"])?, media_file(&config["replacement"])?);
    let limit = number(config, "max_stretch", 1.3, 1., 2.)?;
    let seed = seed(config)?;
    let old = load(&first, config, "original")?;
    let new = load(&second, config, "replacement")?;
    let fixed = pins(config, &old, &new)?;
    let pins: Vec<(f64, f64)> = fixed.iter().map(|p| p.at).collect();

    let pairs = pairs(&old.line, &new.line);
    let matches = matches(&old.line, &new.line, &pairs, &pins);
    if matches.iter().all(|m| m.target.is_none()) {
        return Err("These two lines do not seem to say the same words. Check the files, or pin a few moments by hand.".into());
    }
    let (knots, owners) = knots(&new.line, &old.line, &matches, &pairs, &pins, limit);
    let times = solve(&knots).ok_or("These two lines are too different in length to fit. Choose tighter start and end times, or allow more stretch.")?;

    let length = old.seconds().max(times[times.len() - 1] + 0.03);
    let map: Vec<(f64, f64)> = knots.iter().map(|k| k.from).zip(times.iter().copied()).collect();
    let (samples, filled) = render(&new, &knots, &map, length, seed);
    let mut notes = Vec::new();
    if !filled {
        notes.push("The pauses in the new take are too short to learn its room sound from, so the pauses made longer go silent in the middle. Lay room tone under this line.");
    }
    let held: Vec<Value> = fixed.iter().map(|p| {
        let k = map.iter().rposition(|m| m.0 <= p.at.0).unwrap_or(0).min(map.len().saturating_sub(2));
        let (a, b) = (map[k], map[(k + 1).min(map.len() - 1)]);
        let placed = a.1 + (p.at.0 - a.0) * (b.1 - a.1) / (b.0 - a.0).max(1e-9);
        json!({"replacement": round(new.start + p.asked.0), "original": round(old.start + p.asked.1), "holds": round(new.start + p.at.0), "placed": round(old.start + placed), "error_ms": ((placed - p.at.1) * 1000.).round()})
    }).collect();
    if held.iter().any(|p| p["error_ms"].as_f64().is_some_and(|e| e.abs() > NOTICE * 1000.)) {
        notes.push("A pin could not be reached with the stretch allowed. See error_ms in pins.");
    }
    let mut out = Writer::create(output.join("aligned.wav"), new.source.format)?;
    out.write(&samples)?;
    let mut result = out.finish()?;

    let mut missed = Vec::new();
    let mut syllables = Vec::new();
    let mut errors = Vec::new();
    for (n, m) in matches.iter().enumerate() {
        let k = owners[n];
        let ratio = if k + 1 < map.len() { (map[k + 1].1 - map[k].1) / (map[k + 1].0 - map[k].0).max(1e-9) } else { 1. };
        let mut s = json!({"replacement": round(new.start + m.from), "placed": round(old.start + times[k]), "stretch": round(ratio)});
        match m.target {
            Some(t) => {
                let miss = times[k] - t;
                errors.push(miss.abs());
                s["original"] = json!(round(old.start + t));
                s["error_ms"] = json!((miss * 1000.).round());
                s["state"] = if miss.abs() > NOTICE { "off" } else { "matched" }.into();
                if miss.abs() > NOTICE {
                    missed.push(json!({"in": "replacement", "time": s["replacement"], "error_ms": s["error_ms"], "reason": "Reaching the original timing would need more stretch than allowed"}));
                }
            }
            None => {
                s["state"] = "unmatched".into();
                missed.push(json!({"in": "replacement", "time": s["replacement"], "reason": if m.blocked { "A pin leaves no room for the original timing here" } else { "Nothing like this was found in the original line" }}));
            }
        }
        syllables.push(s);
    }
    for (i, s) in old.line.syllables.iter().enumerate() {
        let near = |p: &(f64, f64)| (p.0 - s.center).abs() < 0.04;
        if !matches.iter().any(|m| m.partner == Some(i)) && pairs.iter().filter(|p| near(p)).count() < 3 {
            missed.push(json!({"in": "original", "time": round(old.start + s.onset), "reason": "Nothing like this was found in the replacement line"}));
        }
    }
    let ratios: Vec<f64> = knots.iter().zip(map.windows(2)).filter(|(k, _)| k.longest.is_finite() && k.stiff < STIFF).map(|(_, w)| (w[1].1 - w[0].1) / (w[1].0 - w[0].0)).collect();
    let breaths: Vec<Value> = new.line.regions.iter().filter(|r| r.sort == Sort::Breath).map(|r| {
        let at = |t: f64| map.iter().find(|m| m.0 == t).map_or(t, |m| m.1);
        json!({"replacement": round(new.start + r.start), "placed": round(old.start + at(r.start)), "duration": round(r.end - r.start), "placed_duration": round(at(r.end) - at(r.start))})
    }).collect();
    let average = errors.iter().sum::<f64>() / errors.len() as f64;
    let extra = json!({
        "preset": "adr", "original": first, "replacement": second, "place_at": round(old.start), "syllables": syllables, "unmatched": missed, "breaths": breaths,
        "matched": matches.iter().filter(|m| m.target.is_some()).count(), "original_syllables": old.line.syllables.len(), "replacement_syllables": matches.len(),
        "average_error_ms": round(average * 1000.), "worst_error_ms": round(errors.iter().fold(0f64, |a, b| a.max(*b)) * 1000.),
        "stretch": {"limit": limit, "shortest": round(ratios.iter().copied().fold(f64::MAX, f64::min)), "longest": round(ratios.iter().copied().fold(0., f64::max))},
        "timing": map.iter().map(|m| json!({"replacement": round(new.start + m.0), "original": round(old.start + m.1)})).collect::<Vec<_>>(),
        "pins": held, "notes": notes, "runs_over": round((length - old.seconds()).max(0.)), "original_preserved": true, "review_required": true,
    });
    result.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    Ok(result)
}

/// Moments fixed by hand, as (replacement, original) times inside the chosen parts.
fn pins(config: &Value, old: &Take, new: &Take) -> Result<Vec<Pin>> {
    let mut out = Vec::new();
    match &config["pins"] {
        Value::Null => {}
        Value::Array(list) => {
            for p in list {
                let (Some(r), Some(o)) = (p["replacement"].as_f64(), p["original"].as_f64()) else {
                    return Err("Each pin needs a replacement time and an original time".into());
                };
                let (r, o) = (r - new.start, o - old.start);
                if !(0.0..=new.seconds()).contains(&r) || !(0.0..=old.seconds()).contains(&o) {
                    return Err("A pin is outside the chosen lines".into());
                }
                let at = hold(&new.line, r);
                out.push(Pin { asked: (r, o), at: (at, o + at - r) });
            }
        }
        _ => return Err("pins must be a list".into()),
    }
    out.sort_by(|a, b| a.asked.0.total_cmp(&b.asked.0));
    let clash = |a: (f64, f64), b: (f64, f64)| b.0 - a.0 < 0.02 || b.1 <= a.1;
    if out.windows(2).any(|w| clash(w[0].asked, w[1].asked)) {
        return Err("Pins must be in the same order in both lines, and not on top of each other".into());
    }
    if out.windows(2).any(|w| clash(w[0].at, w[1].at)) {
        return Err("Two pins hold the same words. Keep one of them.".into());
    }
    if out.iter().any(|p| p.at.1 < 0.) {
        return Err("A pin would move the words to before the start of the original line".into());
    }
    Ok(out)
}

/// The speech a pin takes hold of: the moment itself inside speech, or the nearest start or stop from inside a pause.
fn hold(line: &Line, t: f64) -> f64 {
    let after = line.regions.iter().find(|r| r.end >= t);
    let before = line.regions.iter().rev().find(|r| r.end < t);
    match (before, after) {
        (Some(b), Some(a)) if a.start - t > t - b.end => b.end,
        (Some(b), None) => b.end,
        // Words are matched by where their first syllable begins, a little after the sound does.
        (_, Some(a)) if a.sort == Sort::Speech => {
            line.syllables.iter().map(|s| s.onset).find(|s| (a.start..a.end).contains(s)).filter(|s| *s < a.start + 0.25).map_or(t.max(a.start), |s| t.max(s))
        }
        (_, Some(a)) => t.max(a.start),
        (None, None) => t,
    }
}

/// The original time for a replacement time, read off nearby matching sounds.
fn mapped(pairs: &[(f64, f64)], t: f64, reach: f64) -> Option<f64> {
    let near: Vec<f64> = pairs.iter().filter(|p| (p.1 - t).abs() <= reach).map(|p| p.0 - p.1 + t).collect();
    (near.len() >= 3).then(|| crate::dsp::median(near))
}

fn matches(old: &Line, new: &Line, pairs: &[(f64, f64)], pins: &[(f64, f64)]) -> Vec<Match> {
    let mut taken = 0;
    let mut last = f64::MIN;
    new.syllables
        .iter()
        .map(|s| {
            let mut m = Match { from: s.onset, target: None, partner: None, blocked: false };
            if let Some(p) = pins.iter().find(|p| (p.0 - s.onset).abs() < 0.06) {
                m.target = Some(p.1 + s.onset - p.0);
                last = m.target.unwrap();
                return m;
            }
            // Pins cut the line into parts, and nothing may cross one.
            let low = pins.iter().rev().find(|p| p.0 < s.onset).map_or(f64::MIN, |p| p.1);
            let high = pins.iter().find(|p| p.0 > s.onset).map_or(f64::MAX, |p| p.1);
            let Some(center) = mapped(pairs, s.center, 0.045) else { return m };
            let guess = mapped(pairs, s.onset, 0.04).unwrap_or(center + s.onset - s.center);
            let score = |o: &crate::speech::Syllable| (o.onset - guess).abs() + 0.5 * (o.center - center).abs();
            let best = (taken..old.syllables.len()).filter(|i| score(&old.syllables[*i]) < 0.13).min_by(|a, b| score(&old.syllables[*a]).total_cmp(&score(&old.syllables[*b])));
            if let Some(i) = best {
                taken = i + 1;
                m.partner = best;
            }
            let t = best.map_or(guess, |i| old.syllables[i].onset);
            m.blocked = t <= low || t >= high;
            if t > last + 0.03 && !m.blocked {
                last = t;
                m.target = Some(t);
            }
            m
        })
        .collect()
}

/// Cost of a tenth of a second changing length by 15 percent, next to a 20 ms miss costing 1.
const EASE: f64 = 0.12;
const STIFF: f64 = 1e4;

/// Every moment that can move, with the index of each syllable's own moment.
fn knots(new: &Line, old: &Line, matches: &[Match], pairs: &[(f64, f64)], pins: &[(f64, f64)], limit: f64) -> (Vec<Knot>, Vec<usize>) {
    let speech = |k: &mut Knot, long: f64| {
        (k.shortest, k.longest) = (long / limit, long * limit);
        k.stiff = EASE * long / 0.1 / 1.15f64.ln().powi(2);
    };
    let mut out: Vec<Knot> = Vec::new();
    for (n, r) in new.regions.iter().enumerate() {
        let mut times: Vec<(f64, Option<(f64, f64)>)> = vec![(r.start, None)];
        if r.sort == Sort::Speech {
            times.extend(matches.iter().filter(|m| (r.start..r.end).contains(&m.from)).map(|m| (m.from, m.target.map(|t| (t, if m.partner.is_some() { 1. } else { 0.4 })))));
            // Where the phrase stops matters too, though less than where syllables begin.
            let stop = mapped(pairs, r.end, 0.08).and_then(|t| old.regions.iter().map(|o| o.end).filter(|e| (e - t).abs() < 0.12).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())));
            times.push((r.end, stop.map(|t| (t, 0.3))));
        } else {
            times.push((r.end, None));
        }
        for p in pins.iter().filter(|p| (r.start..=r.end).contains(&p.0)) {
            times.retain(|t| (t.0 - p.0).abs() > 0.01 || t.0 == r.start || t.0 == r.end || matches.iter().any(|m| m.from == t.0));
            match times.iter_mut().find(|t| (t.0 - p.0).abs() <= 0.01) {
                Some(t) => t.1 = Some((p.1 + t.0 - p.0, 50.)),
                None => times.push((p.0, Some((p.1, 50.)))),
            }
        }
        times.sort_by(|a, b| a.0.total_cmp(&b.0));
        times.dedup_by(|b, a| b.0 - a.0 < 1e-6 && (b.1.is_none() || { a.1 = b.1; true }));
        for (i, (from, target)) in times.iter().enumerate() {
            let mut k = Knot { from: *from, target: *target, shortest: 0., longest: 0., stiff: 0. };
            if let Some(next) = times.get(i + 1) {
                speech(&mut k, next.0 - from);
                if r.sort == Sort::Breath {
                    // A breath keeps its own length.
                    let long = next.0 - from;
                    (k.shortest, k.longest, k.stiff) = (long - 0.001, long + 0.001, STIFF);
                }
            } else if let Some(after) = new.regions.get(n + 1) {
                let gap = after.start - r.end;
                k.shortest = gap.min(0.025);
                k.longest = f64::INFINITY;
                if r.sort == Sort::Breath && gap < 0.3 {
                    // The breath belongs to the words that follow it.
                    (k.shortest, k.longest, k.stiff) = (gap * 0.4, gap * 2.2, EASE);
                }
            }
            out.push(k);
        }
    }
    let owners = matches.iter().map(|m| (0..out.len()).min_by(|a, b| (out[*a].from - m.from).abs().total_cmp(&(out[*b].from - m.from).abs())).unwrap()).collect();
    (out, owners)
}

/// Lay sound over what is there, fading at each end so that two pieces of noise join at one level. Times are in frames.
fn lay(out: &mut [f32], x: &[f32], channels: usize, at: f64, up: f64, down: f64) {
    let (at, n, total) = (at.round() as isize, x.len() / channels, out.len() / channels);
    for (i, frame) in x.chunks_exact(channels).enumerate() {
        let Some(to) = usize::try_from(at + i as isize).ok().filter(|t| *t < total) else { continue };
        let level = (((i as f64 + 0.5) / up).min(1.) * (((n - i) as f64 - 0.5) / down).min(1.)).max(0.).sqrt();
        for (o, s) in out[to * channels..].iter_mut().zip(frame) {
            *o += s * level as f32;
        }
    }
}

/// Mostly exact zeros: a gap in the recording, not a room.
fn blank(x: &[f32]) -> bool {
    x.iter().filter(|s| **s == 0.).count() * 4 >= x.len()
}

/// Stretch the speech, and rebuild pauses from their own edges with fresh room tone between.
/// Also says whether every longer pause could be filled.
fn render(new: &Take, knots: &[Knot], map: &[(f64, f64)], length: f64, seed: u64) -> (Vec<f32>, bool) {
    let (rate, channels) = (new.source.format.rate, new.source.format.channels);
    let r = rate as f64;
    let total = (length * r).round() as usize;
    // Runs of moments with no free pause between them.
    let mut runs: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    for i in 0..knots.len() {
        let free = i + 1 == knots.len() || knots[i].longest.is_infinite() && ((map[i + 1].1 - map[i].1) - (map[i + 1].0 - map[i].0)).abs() > 0.001;
        if free {
            runs.push(from..i + 1);
            from = i + 1;
        }
    }
    let quiet = quiet(new);
    let model = learn(&new.samples, channels, rate, &quiet);
    let fade = 0.01;
    let mut out = vec![0f32; total * channels];
    let mut fills = Vec::new();
    let mut filled = true;
    // Room left around the line on each side: some of the recording's own, faded into silence.
    let mut before = map[0].0.min(0.25).min(map[0].1);
    for (n, run) in runs.iter().enumerate() {
        let (a, b) = (map[run.start], map[run.end - 1]);
        let (after, up, down);
        up = if n == 0 { before.min(0.05) } else { fade };
        if let Some(next) = runs.get(n + 1) {
            let next = map[next.start];
            let (gap, had) = (next.1 - b.1, next.0 - b.0);
            if gap <= had {
                after = gap / 2. + fade.min(gap) / 2.;
                down = fade.min(gap);
            } else {
                after = had / 2.;
                down = fade.min(had / 2.);
                // Clean sound on each side of the gap, clear of the words.
                let clean = (after - down - 0.05).clamp(0., 0.25);
                fills.push((b.1 + after - down, next.1 - after + down, down, clean));
                let own = &new.mono[(b.0 * r) as usize..((next.0 * r) as usize).min(new.mono.len())];
                filled &= model.is_some() || blank(own);
            }
        } else {
            after = (new.seconds() - b.0).min(0.25).min(length - b.1).max(0.);
            down = after.min(0.05);
        }
        let mut frames: Vec<(f64, f64)> = map[run.clone()].iter().map(|m| (m.0 * r, m.1 * r)).collect();
        frames.insert(0, ((a.0 - before) * r, (a.1 - before) * r));
        frames.push(((b.0 + after) * r, (b.1 + after) * r));
        frames.dedup_by(|b, a| b.1 - a.1 < 1e-6);
        if frames.len() > 1 {
            lay(&mut out, &stretch(&new.samples, &new.mono, channels, rate, &frames), channels, (a.1 - before) * r, (up * r).max(1e-9), (down * r).max(1e-9));
        }
        before = after;
    }
    let Some(model) = model else { return (out, filled) };
    let mut noise = Noise::new(&model, Rng::part(seed, "pauses"));
    // Once the speech is down, both sides of each gap are there to match.
    for (start, end, down, clean) in fills {
        let at = |t: f64| ((t * r).round() as usize).min(total);
        let (gap, fade, clean) = (at(start)..at(end), down * r, at(clean));
        if gap.is_empty() {
            continue;
        }
        let mut x = Vec::new();
        while x.len() < gap.len() * channels {
            noise.next(&mut x);
        }
        x.truncate(gap.len() * channels);
        for hum in &model.hums {
            let (before, after) = (gap.start.saturating_sub(clean)..gap.start, gap.end..(gap.end + clean).min(total));
            hum.bridge(&mut out, rate, gap.clone(), fade as usize, before, after);
        }
        lay(&mut out, &x, channels, gap.start as f64, fade.max(1e-9), fade.max(1e-9));
    }
    (out, filled)
}

/// Parts of the recording where nobody speaks or breathes.
fn quiet(t: &Take) -> Vec<Range<usize>> {
    let rate = t.source.format.rate as f64;
    let edges: Vec<Region> = t.line.regions.clone();
    let mut out = Vec::new();
    let mut from = 0.;
    for (start, end) in edges.iter().map(|r| (r.start, r.end)).chain([(t.seconds(), 0.)]) {
        let (a, b) = (from + 0.05, start - 0.04);
        // A gap in the recording itself is not room tone.
        if b - a > 0.05 {
            let part = ((a * rate) as usize)..((b * rate) as usize).min(t.mono.len());
            if !blank(&t.mono[part.clone()]) {
                out.push(part);
            }
        }
        from = end;
    }
    out
}
