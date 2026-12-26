//! Bring other shots to the color of one reference shot.
use crate::{
    change::{Change, Parts},
    chart,
    color::{clamp, oklab, Rgb},
    light::{self, Kind, Light, Reading},
    number, round,
    sample::{Sample, Seen},
    shot::{each, finish, flag, known_keys, report, steady, warn, Lut, Setup, Shot, SHOT_KEYS},
    solve::solve,
    Result,
};
use serde_json::{json, Value};
use std::path::Path;

const STEPS: usize = 24;
const SAME_PLACE: f64 = 0.77;
/// Directions through Oklab along which two pictures are compared. Color counts more than
/// lightness, because another angle changes light and shade more than it changes paint.
const LINES: [[f64; 3]; 9] = [
    [1., 0., 0.], [0., 2., 0.], [0., 0., 2.], [0., 1.4, 1.4], [0., 1.4, -1.4],
    [0.6, 1.5, 0.], [0.6, -1.5, 0.], [0.6, 0., 1.5], [0.6, 0., -1.5],
];

/// Spread of a set of colors along each line.
fn profile(colors: impl Iterator<Item = Rgb>) -> Vec<f64> {
    let list: Vec<Rgb> = colors.map(oklab).collect();
    let mut out = Vec::with_capacity(LINES.len() * STEPS);
    let mut along = Vec::with_capacity(list.len());
    for d in LINES {
        along.clear();
        along.extend(list.iter().map(|c| c[0] * d[0] + c[1] * d[1] + c[2] * d[2]));
        along.sort_by(f64::total_cmp);
        for i in 0..STEPS {
            let at = (i as f64 + 0.5) / STEPS as f64 * (along.len() - 1) as f64;
            let (a, b) = (along[at as usize], along[(at as usize + 1).min(along.len() - 1)]);
            out.push(a + (b - a) * at.fract());
        }
    }
    out
}

pub fn distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f64>() / a.len() as f64 * 100.
}

fn parts(v: &Value) -> Result<Parts> {
    let Some(list) = v.as_array() else {
        return if v.is_null() { Ok(Parts { exposure: true, white_balance: true, contrast: true, saturation: true }) } else { Err("match must be a list of parts".into()) };
    };
    let mut p = Parts { exposure: false, white_balance: false, contrast: false, saturation: false };
    for k in list {
        match k.as_str() {
            Some("exposure") => p.exposure = true,
            Some("white_balance") => p.white_balance = true,
            Some("contrast") => p.contrast = true,
            Some("saturation") => p.saturation = true,
            _ => return Err("match can hold exposure, white_balance, contrast and saturation".into()),
        }
    }
    Ok(p)
}

/// Unknowns: exposure, red and blue against green, contrast, black level, saturation.
fn change_of(p: &[f64]) -> Change {
    Change { gain: [p[0] + p[1], p[0], p[0] + p[2]], contrast: p[3], black: p[4], saturation: p[5], mix: [0.; 6] }
}

fn place(from: &[Rgb], p: &[f64]) -> Vec<Rgb> {
    let c = change_of(p);
    from.iter().map(|x| oklab(clamp(c.open(*x)))).collect()
}

/// For each color, the closest one in the other list and its squared distance.
fn nearest(a: &[Rgb], b: &[Rgb]) -> Vec<(usize, f64)> {
    a.iter().map(|x| {
        let far = |y: &Rgb| (x[0] - y[0]).powi(2) + 4. * ((x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2));
        b.iter().enumerate().map(|(i, y)| (i, far(y))).min_by(|p, q| p.1.total_cmp(&q.1)).unwrap()
    }).collect()
}

/// How badly two sets of colors overlap, where anything past a small distance counts the same.
fn overlap(a: &[Rgb], b: &[Rgb]) -> f64 {
    let one = |a: &[Rgb], b: &[Rgb]| nearest(a, b).iter().map(|n| 1. - (-n.1 / 0.0018).exp()).sum::<f64>() / a.len() as f64;
    one(a, b) + one(b, a)
}

/// Pull matching colors together, trusting only ever closer pairs.
fn align(from: &[Rgb], to: &[Rgb], start: &[f64], low: &[f64], high: &[f64]) -> (Vec<f64>, f64) {
    let mut p = start.to_vec();
    for size in [0.09f64, 0.07, 0.055, 0.04, 0.03, 0.03, 0.02, 0.02] {
        let now = place(from, &p);
        let trust = |d: f64| (-d / (2. * size * size)).exp().sqrt();
        // Both ways, or everything would shrink onto one shared color.
        let mut pairs: Vec<(usize, Rgb, f64)> = nearest(&now, to).iter().enumerate().map(|(i, n)| (i, to[n.0], trust(n.1))).collect();
        pairs.extend(nearest(to, &now).iter().zip(to).map(|(n, t)| (n.0, *t, trust(n.1))));
        pairs.retain(|q| q.2 > 0.02);
        p = solve(&p, low, high, |p, out| {
            out.clear();
            let now = place(from, p);
            for (i, t, w) in &pairs {
                out.extend((0..3).map(|k| w * (now[*i][k] - t[k]) * if k == 0 { 1. } else { 2. }));
            }
            out.extend([p[0] * 0.02, p[1] * 0.02, p[2] * 0.02, p[3] * 0.1, p[4] * 0.3, p[5] * 0.06]);
        }).0;
    }
    let left = overlap(&place(from, &p), to);
    (p, left)
}

/// The six unknowns, and how much of the two shots ends up on the same colors, from 0 to 1.
fn search(from: &[Rgb], to: &[Rgb], want: &[f64], tint: Option<(Light, Light)>) -> (Vec<f64>, f64) {
    let high = [2.8, 1.6, 1.6, 0.5, 0.12, 0.7];
    let low = high.map(|v| -v);
    let score = |p: &[f64], out: &mut Vec<f64>| {
        let c = change_of(p);
        let got = profile(from.iter().map(|x| clamp(c.open(*x))));
        out.clear();
        // One area with new content must not drag everything else along.
        out.extend(got.iter().zip(want).map(|(a, b)| {
            let d = (a - b) * 100.;
            d / (1. + (d / 6.).powi(2)).powf(0.25)
        }));
        // Grays seen in both shots say most about the light.
        if let Some((a, b)) = &tint {
            out.push((a.red + p[1] - b.red) * 60.);
            out.push((a.blue + p[2] - b.blue) * 60.);
        }
        out.extend([p[0] * 0.5, p[1], p[2], p[3] * 8., p[4] * 20., p[5] * 5.]);
    };
    let middle = |c: &[Rgb]| c.iter().map(|c| crate::color::luma(*c)).sum::<f64>() / c.len() as f64;
    let half: f64 = want[..STEPS].iter().sum::<f64>() / STEPS as f64;
    let first = 3. * (half / oklab([middle(from); 3])[0].max(0.02)).ln();
    let guess = tint.map_or((0., 0.), |(a, b)| (b.red - a.red, b.blue - a.blue));
    let starts = [[first, guess.0, guess.1, 0., 0., 0.], [first, 0., 0., 0., 0., 0.]];
    let best = starts.iter().map(|s| solve(s, &low, &high, score)).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    // The spread of colors gives a start. What both shots really share then settles it: the same
    // wall or shirt should land on the same color, while things seen in one shot only are ignored.
    let few = |l: &[Rgb]| -> Vec<Rgb> { l.iter().step_by((l.len() / 600).max(1)).copied().collect() };
    let (from, to) = (few(from), few(to).into_iter().map(oklab).collect::<Vec<_>>());
    let start = [0., guess.0, guess.1, 0., 0., 0.];
    let (mut p, left) = [&best.0[..], &start].into_iter().map(|s| align(&from, &to, s, &low, &high))
        .min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    // A change that hardly brings the shots closer is not worth making. Shared grays are better
    // proof than that, so their part stays.
    let was = overlap(&place(&from, &start), &to);
    let sure = ((1. - left / was.max(1e-6)) / 0.15).clamp(0., 1.);
    for (v, s) in p.iter_mut().zip(start) {
        *v = s + (*v - s) * sure;
    }
    let shared = 1. - overlap(&place(&from, &p), &to) / 2.;
    (p, shared)
}

struct Side {
    reading: Reading,
    colors: Vec<Rgb>,
}

fn side(s: &Sample) -> Side {
    Side { reading: light::read(s), colors: s.colors(1500) }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let shots = Shot::list(config, &["reference", "match", "cast", "strength", "frames", "lut", "preview"])?;
    if !config["reference"].is_object() {
        return Err("Choose a reference shot to match".into());
    }
    known_keys(&config["reference"], &SHOT_KEYS)?;
    let reference = Shot::parse(&config["reference"], config).map_err(|e| format!("Reference: {e}"))?;
    let use_ = parts(&config["match"])?;
    let force = match config["cast"].as_str() {
        None if config["cast"].is_null() => false,
        Some("respect") => false,
        Some("match") => true,
        _ => return Err("cast must be respect or match".into()),
    };
    let strength = number(config, "strength", 1., 0., 1.)?;
    let frames = number(config, "frames", 8., 1., 60.)? as usize;
    let set = Setup { output, lut: Lut::parse(config)?, preview: flag(config, "preview", false)? };
    let seen = Seen::default();
    let prepare = || -> Result<_> {
        let media = reference.open(&seen)?;
        let mut a = side(&reference.take(&media, frames, None)?);
        // The reference as it looks with its own grade is what the others should reach.
        let now = reference.now()?;
        a.colors.iter_mut().for_each(|c| *c = now(*c));
        if reference.is_graded() {
            a.reading.light = light::estimate(a.colors.iter().copied());
        }
        let patches = reference.chart.map(|r| reference.take(&media, frames.min(5), Some(r)).map(|s| chart::read(&s))).transpose()?;
        Ok((a, patches.map(|p| p.into_iter().map(&now).collect::<Vec<_>>())))
    };
    let (a, patches) = prepare().map_err(|e| format!("Reference: {e}"))?;
    let mut warnings = Vec::new();
    reference.check_file(&mut warnings);
    let want = profile(a.colors.iter().copied());
    let results = each(&shots, |i, shot| {
        if shot.locked {
            return Ok(shot.kept());
        }
        let media = shot.open(&seen)?;
        let s = shot.take(&media, frames, None)?;
        let mut warnings = Vec::new();
        shot.replaced(&mut warnings);
        steady(&s, &mut warnings);
        let b = side(&s);
        let before = distance(&profile(b.colors.iter().copied()), &want);
        let mut measured = json!({"frames": s.frames.len(), "bars": s.bars().map(round), "distance_before": round(before)});
        let change = if let (Some(patches), Some(area)) = (&patches, shot.chart) {
            let seen = chart::read(&shot.take(&media, frames.min(5), Some(area))?);
            let (c, left) = chart::fit(&seen, patches)?;
            measured["by"] = json!("chart");
            measured["chart_difference"] = json!(round(left));
            c.only(use_)
        } else {
            if shot.chart.is_some() || patches.is_some() {
                warn(&mut warnings, "one_chart", "Mark the chart in both shots to match by it. The whole picture was used instead.");
            }
            measured["by"] = json!("picture");
            let tint = (a.reading.light.trusted() && b.reading.light.trusted()).then_some((b.reading.light, a.reading.light));
            let (p, shared) = search(&b.colors, &a.colors, &want, tint);
            measured["shared_colors"] = json!(round(shared));
            let meant = |k: Kind| matches!(k, Kind::Sunset | Kind::Colored | Kind::Mixed);
            let mut use_ = use_;
            // Shots that line up this well show the same place, whatever their light is called.
            if !force && shared < SAME_PLACE && a.reading.kind != b.reading.kind && (meant(a.reading.kind) || meant(b.reading.kind)) {
                (use_.white_balance, use_.saturation, use_.contrast) = (false, false, false);
                warn(&mut warnings, "different_light", "One of these shots has colored, mixed or low-sun light and the other does not. Only brightness was matched. Choose to match the cast if you want its color too.");
            }
            change_of(&p).only(use_)
        };
        let change = change.scaled(strength);
        let after = distance(&profile(b.colors.iter().map(|c| change.apply(*c))), &want);
        measured["distance_after"] = json!(round(after));
        measured["exposure_stops"] = json!(round(change.stops()));
        if after > 5. && strength == 1. {
            warn(&mut warnings, "different_content", "These shots show quite different things, so the match is a rough guess. Compare them by eye.");
        }
        let mut v = finish(&set, &format!("shot-{:03}", i + 1), shot, &media, &s, &change, &mut warnings)?;
        v["measured"] = measured;
        v["warnings"] = json!(warnings);
        Ok(v)
    })?;
    Ok(json!({"preset": "match_color", "reference": reference.head(), "shots": report(&shots, results), "warnings": warnings, "original_preserved": true, "review_required": true}))
}
