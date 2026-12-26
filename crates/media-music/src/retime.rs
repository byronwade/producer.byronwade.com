//! Fit music to a length by leaving out or repeating whole bars where the music is alike,
//! keeping its opening and its real ending.
use crate::{
    audio::{self, Store},
    flag,
    grid::{self, median, nearest, Grid},
    listen::{listen, Heard},
    media_file, number,
    plan::{self, bar_length, Bars, Join, Route, Rules},
    ranges,
    render::{self, Splice},
    round, whole, Result,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

struct Track {
    file: PathBuf,
    grid: Grid,
    heard: Heard,
    store: Store,
}

fn open(output: &Path, config: &Value) -> Result<Track> {
    let file = media_file(&config["file"])?;
    let index = whole(config, "audio_track", 0, 0, 63)?;
    let format = audio::format(&file, index)?;
    let grid = grid::from(config)?;
    let mut store = Store::new(output, format.clone())?;
    let heard = listen(&file, index, &format, &grid.beats, Some(&mut store))?;
    if *grid.beats.last().unwrap() > heard.seconds + 0.1 {
        return Err("The beats run past the end of this file. Were they made from another track?".into());
    }
    Ok(Track { file, grid, heard, store })
}

fn rules(config: &Value, bars: usize) -> Result<Rules> {
    if bars < 6 {
        return Err("This track has fewer than six bars, which is too short to rearrange cleanly.".into());
    }
    let usual = (bars / 6).clamp(1, 4);
    let rules = Rules {
        limit: number(config, "max_difference", 0.3, 0.02, 2.)?,
        phrase: whole(config, "phrase_bars", 4, 1, 32)?,
        strict: flag(config, "whole_phrases_only", false)?,
        section: whole(config, "shortest_section_bars", usual, 1, 64)?,
        intro: whole(config, "keep_opening_bars", usual, 1, 256)?,
        ending: whole(config, "keep_ending_bars", usual, 1, 256)?,
        most_joins: whole(config, "max_joins", 64, 0, 1000)?,
    };
    if rules.intro + rules.ending >= bars {
        return Err(format!("This track has {bars} bars, so there is nothing left between the opening and the ending you want to keep"));
    }
    Ok(rules)
}

/// The bars a person does not want. Whatever comes before the first bar line plays with bar one.
fn avoided(config: &Value, bars: &Bars) -> Result<Vec<bool>> {
    let list = ranges(config, "avoid")?;
    Ok((0..bars.count()).map(|b| {
        let end = if b + 1 < bars.count() { bars.time(b + 1) } else { bars.seconds };
        let start = if b == 0 { 0. } else { bars.time(b) };
        list.iter().any(|r| r.1.min(end) - r.0.max(start) > 0.05)
    }).collect())
}

/// Seconds in as few decimals as `good` accepts.
fn say(seconds: f64, good: impl Fn(f64) -> bool) -> String {
    let text = |decimals: usize| format!("{seconds:.decimals$}");
    let short = (1..3).map(text).find(|t| t.parse().is_ok_and(&good));
    format!("{} s", short.unwrap_or_else(|| text(3)))
}

/// The speed that brings a length to the target, within the limit.
fn speed(length: f64, target: Option<f64>, most: f64) -> f64 {
    target.map_or(1., |t| (length / t).clamp(1. - most, 1. + most))
}

fn hits(length: f64, target: f64, most: f64, tolerance: f64) -> bool {
    (length / speed(length, Some(target), most) - target).abs() <= tolerance
}

/// Say no, and name the nearest lengths that do work. `routes` are all those up to `searched` seconds.
fn refuse(target: f64, routes: &[Route], searched: f64, most: f64, tolerance: f64) -> String {
    // A length is named closely enough that asking for it works.
    let name = |s: f64| say(s, |shown| hits(s, shown, most, tolerance));
    let below = routes.iter().rev().map(|r| r.seconds).find(|s| *s < target && !hits(*s, target, most, tolerance));
    let above = routes.iter().map(|r| r.seconds).find(|s| *s > target && !hits(*s, target, most, tolerance));
    let near = match (below, above) {
        (Some(a), Some(b)) => format!("The nearest lengths that work are {} and {}.", name(a), name(b)),
        (Some(a), None) => format!("The nearest shorter length that works is {}.", name(a)),
        (None, Some(b)) => format!("The shortest length that works is {}.", name(b)),
        (None, None) => format!("No other length up to {searched:.0} s works either."),
    };
    format!("This track cannot be fitted to {} cleanly. {near}", say(target, |shown| shown == target))
}

fn describe(bars: &Bars, joins: &[Join], phrase: usize) -> Vec<Value> {
    let mut at = 0;
    let mut start = 0.;
    let mut out = Vec::new();
    for end in joins.iter().map(|j| Some(*j)).chain([None]) {
        let (stop, time) = end.map_or((bars.count(), bars.seconds), |j| (j.from, bars.time(j.from)));
        out.push(json!({"source_start": round(start), "source_end": round(time), "first_bar": at + 1, "bars": stop - at}));
        if let Some(j) = end {
            out.last_mut().unwrap()["then"] = json!(if j.to > j.from { "leaves out" } else { "repeats" });
            out.last_mut().unwrap()["then_bars"] = json!(j.to.abs_diff(j.from));
            out.last_mut().unwrap()["whole_phrases"] = json!(j.to.abs_diff(j.from).is_multiple_of(phrase));
            at = j.to;
            start = bars.time(j.to);
        }
    }
    out
}

/// Joins chosen by a person, at the bar lines nearest the times given.
fn chosen(config: &Value, bars: &Bars) -> Result<Option<Vec<Join>>> {
    let list = match &config["joins"] {
        Value::Null => return Ok(None),
        v => v.as_array().ok_or("joins must be a list of from and to times")?,
    };
    let lines: Vec<f64> = (0..bars.count()).map(|b| bars.time(b)).collect();
    let (mut out, mut at) = (Vec::new(), 0);
    for (i, v) in list.iter().enumerate() {
        let (from, to) = v["from"].as_f64().zip(v["to"].as_f64()).ok_or("Every join needs a from and a to time in seconds")?;
        let (from, to) = (nearest(&lines, from), nearest(&lines, to));
        if from <= at || to == 0 || from == to {
            return Err(format!("Join {} leaves no whole bar to play before it, or goes nowhere", i + 1));
        }
        out.push(Join { from, to, cost: bars.context(from, to) });
        at = to;
    }
    Ok(Some(out))
}

/// The first and last time in the source that is played although it was to be avoided.
fn still_played(bars: &Bars, joins: &[Join], avoid: &[bool]) -> Option<(f64, f64)> {
    let starts = [0].into_iter().chain(joins.iter().map(|j| j.to));
    let ends = joins.iter().map(|j| j.from).chain([bars.count()]);
    let played = || starts.clone().zip(ends.clone()).flat_map(|(a, b)| a..b).filter(|b| avoid[*b]);
    let (first, last) = (played().min()?, played().max()?);
    Some((if first == 0 { 0. } else { bars.time(first) }, if last + 1 < bars.count() { bars.time(last + 1) } else { bars.seconds }))
}

/// Every length this track can take without a rough join.
pub fn lengths(output: &Path, config: &Value) -> Result<Value> {
    let t = open(output, config)?;
    let bars = Bars { grid: &t.grid, sound: &t.heard.beats, seconds: t.heard.seconds };
    let rules = rules(config, bars.count())?;
    let from = number(config, "from_seconds", 0., 0., 7200.)?;
    let to = number(config, "to_seconds", (bars.seconds * 2.).min(7200.), 1., 7200.)?;
    let joins = plan::joins(&bars, &rules, &HashSet::new());
    let mut routes = plan::routes(&bars, &joins, &rules, &avoided(config, &bars)?, to)?;
    routes.retain(|r| r.seconds >= from && r.seconds <= to);
    // Lengths a quarter second apart are one choice. Keep the smoothest of each.
    let mut best: Vec<Route> = Vec::new();
    for r in routes {
        match best.last_mut().filter(|b| r.seconds - b.seconds < 0.25) {
            Some(b) if r.cost < b.cost => *b = r,
            Some(_) => {}
            None => best.push(r),
        }
    }
    let list: Vec<Value> = best.iter().map(|r| json!({"seconds": round(r.seconds), "joins": r.joins.len(), "roughness": round(r.cost),
        "whole_phrases": r.joins.iter().all(|j| j.to.abs_diff(j.from).is_multiple_of(rules.phrase))})).collect();
    Ok(json!({"preset": "lengths", "file": t.file, "seconds": round(bars.seconds), "bars": bars.count(), "bar_seconds": round(bar_length(&bars)),
        "lengths": list, "downbeats_guessed": t.grid.guessed, "original_preserved": true, "review_required": true}))
}

struct Check {
    joins: Vec<Value>,
    seconds: f64,
    beats: Vec<f64>,
    downs: Vec<usize>,
    peak: f64,
    usual: f64,
    most: f64,
    worst_beat: f64,
    worst_jump: f64,
    /// Joins that measured badly.
    bad: Vec<usize>,
}

/// Measure the finished file: the gap between beats across each join against the same gap in
/// the source, and the change of sound across each join against ordinary bar lines.
fn check(file: &Path, t: &Track, joins: &[Join], splices: &[Splice], speed: f64) -> Result<Check> {
    let rate = t.store.format.rate as f64;
    let g = &t.grid;
    let (mut beats, mut downs, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    let (mut first, mut shift) = (0, 0.);
    for k in 0..=joins.len() {
        let last = joins.get(k).map_or(g.beats.len(), |j| g.downs[j.from]);
        for b in first..last {
            if g.downs.binary_search(&b).is_ok() {
                downs.push(beats.len());
            }
            beats.push((g.beats[b] + shift) / speed);
        }
        if let (Some(j), Some(s)) = (joins.get(k), splices.get(k)) {
            shift += (s.from - s.to) as f64 / rate;
            first = g.downs[j.to];
            lines.push(beats.len());
        }
    }
    let heard = listen(file, 0, &audio::format(file, 0)?, &beats, None)?;
    let bars = Bars { grid: &Grid { beats, downs, guessed: g.guessed }, sound: &heard.beats, seconds: heard.seconds };
    let (mut ordinary, mut across) = (Vec::new(), vec![0.; joins.len()]);
    for b in 1..bars.count() {
        match lines.iter().position(|l| *l == bars.grid.downs[b]) {
            Some(k) => across[k] = bars.step(b),
            None => ordinary.push(bars.step(b)),
        }
    }
    ordinary.sort_by(f64::total_cmp);
    let (usual, most) = (median(ordinary.clone()), ordinary.last().copied().unwrap_or(0.));
    let source = Bars { grid: g, sound: &t.heard.beats, seconds: t.heard.seconds };
    let allowed = (1..source.count()).map(|b| source.step(b)).fold(most, f64::max);
    let (mut out, mut bad) = (Vec::new(), Vec::new());
    let (mut worst_beat, mut worst_jump) = (0f64, 0f64);
    for (k, (j, s)) in joins.iter().zip(splices).enumerate() {
        let gap = |h: &Heard, a: f64, b: f64| Some(h.attack(b, 0.04)? - h.attack(a, 0.04)?);
        let line = lines[k];
        let b = &bars.grid.beats;
        let (x, y) = (g.downs[j.from], g.downs[j.to]);
        // The track's own gap before each of the two downbeats is what the join should sound like.
        let own: Vec<f64> = [x, y].iter().filter_map(|d| gap(&t.heard, g.beats[d - 1], g.beats[*d])).collect();
        let measured = gap(&heard, b[line - 1], b[line]).filter(|_| !own.is_empty()).map(|v| v * speed);
        let error = match measured {
            Some(v) => v - own.iter().sum::<f64>() / own.len() as f64,
            // No clear attack here, so go by the beat list.
            None => (b[line] - b[line - 1]) * speed - (g.beats[y] - g.beats[y - 1] + g.beats[x] - g.beats[x - 1]) / 2.,
        } * 1000.;
        let below = ordinary.partition_point(|o| *o <= across[k]);
        worst_beat = worst_beat.max(error.abs());
        worst_jump = worst_jump.max(across[k]);
        if error.abs() > 20. || across[k] > allowed * 1.05 {
            bad.push(k);
        }
        out.push(json!({"at": round(b[line]), "source_from": round(g.beats[x]), "source_to": round(g.beats[y]),
            "beat_error_ms": round(error), "beat_measured_from": if measured.is_some() { "sound" } else { "beat list" },
            "spectral_jump": round(across[k]), "ordinary_bars_below": round(below as f64 / ordinary.len().max(1) as f64),
            "phase_shift_ms": round(s.lag * 1000.), "wave_match": round(s.match_), "difference": round(source.context(j.from, j.to))}));
    }
    Ok(Check { joins: out, seconds: heard.seconds, beats: bars.grid.beats.clone(), downs: bars.grid.downs.clone(), peak: heard.peak as f64, usual, most, worst_beat, worst_jump, bad })
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let by_hand = !config["joins"].is_null();
    let target = if config["seconds"].is_null() && by_hand { None } else {
        if config["seconds"].is_null() {
            return Err("Enter the length you need in seconds".into());
        }
        Some(number(config, "seconds", 0., 5., 7200.)?)
    };
    let most = number(config, "max_speed_change_percent", 0.5, 0., 3.)? / 100.;
    let tolerance = number(config, "tolerance_seconds", 0.5, 0.01, 30.)?;
    let file = output.join("music.wav");
    if file.exists() {
        return Err("This job folder already holds a music.wav. Use a new folder.".into());
    }
    let mut t = open(output, config)?;
    let fade = (number(config, "crossfade_ms", 60., 5., 400.)? / 1000. * t.store.format.rate as f64) as i64;
    let (rules, choice, avoid, step) = {
        let bars = Bars { grid: &t.grid, sound: &t.heard.beats, seconds: t.heard.seconds };
        (rules(config, bars.count())?, chosen(config, &bars)?, avoided(config, &bars)?, bar_length(&bars))
    };
    if fade as f64 / t.store.format.rate as f64 > step / 3. {
        return Err("The crossfade is too long for the tempo of this track".into());
    }
    let mut banned = HashSet::new();
    for attempt in 1..=5 {
        let (joins, splices, played) = {
            let bars = Bars { grid: &t.grid, sound: &t.heard.beats, seconds: t.heard.seconds };
            let joins = match (&choice, target) {
                (Some(j), _) => j.clone(),
                (None, Some(target)) => {
                    let list = plan::joins(&bars, &rules, &banned);
                    let longest = target * (1. + most) + (16. * step).max(30.);
                    let routes = plan::routes(&bars, &list, &rules, &avoid, longest)?;
                    let score = |r: &Route| {
                        let s = speed(r.seconds, Some(target), most);
                        r.cost + 0.03 * (s - 1.).abs() / most.max(1e-9) + 0.15 * (r.seconds / s - target).abs() / tolerance
                    };
                    let best = routes.iter().filter(|r| hits(r.seconds, target, most, tolerance)).min_by(|a, b| score(a).total_cmp(&score(b)));
                    let Some(best) = best else {
                        // Look as far as the track's own length before saying what works.
                        let further = bars.seconds + step;
                        let all = if further > longest { plan::routes(&bars, &list, &rules, &avoid, further).ok() } else { None };
                        let (routes, searched) = all.map_or((routes, longest), |r| (r, further));
                        return Err(refuse(target, &routes, searched, most, tolerance));
                    };
                    best.joins.clone()
                }
                (None, None) => unreachable!("checked above"),
            };
            let splices: Vec<Splice> = joins.iter().map(|j| render::splice(&mut t.store, &t.heard, &bars, j, fade)).collect::<Result<_>>()?;
            let rate = t.store.format.rate as f64;
            let length = bars.seconds + splices.iter().map(|s| (s.from - s.to) as f64 / rate).sum::<f64>();
            let played = render::write(&file, &mut t.store, &splices, fade, speed(length, target, most))?;
            (joins, splices, played)
        };
        let c = check(&file, &t, &joins, &splices, played)?;
        let off = target.map(|x| c.seconds - x);
        if !by_hand && (!c.bad.is_empty() || off.is_some_and(|o| o.abs() > tolerance + 0.03)) {
            // It measured worse than planned. Try again without those joins.
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
            if c.bad.is_empty() || attempt == 5 {
                break;
            }
            banned.extend(c.bad.iter().map(|k| (joins[*k].from, joins[*k].to)));
            continue;
        }
        let bars = Bars { grid: &t.grid, sound: &t.heard.beats, seconds: t.heard.seconds };
        let mut notes = Vec::new();
        if t.grid.guessed {
            notes.push("Bar starts were counted from the first beat. Check that the first beat starts a bar.".to_string());
        }
        let rough: Vec<usize> = (0..joins.len()).filter(|k| c.bad.contains(k) || bars.context(joins[*k].from, joins[*k].to) > rules.limit).collect();
        for k in &rough {
            notes.push(format!("Join {} is likely to be heard, because the music on its two sides is too different", k + 1));
        }
        if let Some(o) = off.filter(|o| o.abs() > tolerance) {
            notes.push(format!("The result is {} away from the length you asked for", say(o.abs(), |shown| shown > tolerance)));
        }
        let unwanted = still_played(&bars, &joins, &avoid);
        if let Some((a, b)) = unwanted {
            notes.push(format!("Your joins still play part of what you asked to avoid, between {a:.1} s and {b:.1} s of the track"));
        }
        if c.peak > 1. {
            notes.push(format!("The music goes {:.1} dB above full scale. The file keeps all of it, but turn it down or it will distort", 20. * c.peak.log10()));
        }
        return Ok(json!({"preset": "retime", "file": t.file, "output": file, "source_seconds": round(bars.seconds), "target_seconds": target,
            "seconds": round(c.seconds), "length_error_seconds": off.map(round), "speed_change_percent": round((played - 1.) * 100.),
            "sections": describe(&bars, &joins, rules.phrase), "joins": c.joins,
            "largest_beat_error_ms": round(c.worst_beat), "largest_join_jump": round(c.worst_jump),
            "ordinary_bar_jump": {"usual": round(c.usual), "largest": round(c.most)},
            "whole_phrases": joins.iter().all(|j| j.to.abs_diff(j.from).is_multiple_of(rules.phrase)),
            "beats": c.beats.iter().map(|b| round(*b)).collect::<Vec<_>>(), "downbeats": c.downs.iter().map(|d| round(c.beats[*d])).collect::<Vec<_>>(),
            "downbeats_guessed": t.grid.guessed, "ending_kept": true, "attempts": attempt, "clean": rough.is_empty() && unwanted.is_none(), "peak": round(c.peak), "notes": notes,
            "original_preserved": true, "review_required": true}));
    }
    Err("No version of this length measured clean at its joins. Try a length a few seconds away.".into())
}
