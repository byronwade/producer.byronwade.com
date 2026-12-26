//! A starting correction for exposure and white balance.
use crate::{
    change::{Change, Parts},
    chart,
    color::{decode, Rgb},
    light::{self, Kind, Light},
    number, round,
    sample::{Sample, Seen},
    shot::{each, finish, flag, report, steady, warn, Lut, Setup, Shot},
    Result,
};
use serde_json::{json, Value};
use std::path::Path;

/// Average level that suits an ordinary picture, in linear light.
const LEVEL: f64 = 0.13;

#[derive(Clone, Copy, PartialEq)]
enum Balance {
    Auto,
    Keep,
    Neutral,
}

/// Gains that make a tint gray while a gray surface keeps its brightness.
pub fn balance(l: &Light) -> Rgb {
    let y = (0.2126 * l.red.exp() + 0.7152 + 0.0722 * l.blue.exp()).ln();
    [y - l.red, y, y - l.blue]
}

#[derive(Clone, Copy)]
struct Ask {
    mode: Balance,
    expose: bool,
    strength: f64,
    frames: usize,
}

struct Level {
    stops: f64,
    /// What would bring the picture to an ordinary level.
    full: f64,
    key: f64,
    /// The brightest light after the change, apart from the top 1.5%.
    top: f64,
    high_clip: f64,
    low_clip: f64,
}

/// How far to raise or lower exposure, without pushing highlights past white. `how` is the share of
/// that to use, from none to all.
fn level(colors: &[Rgb], gain: Rgb, how: f64, warnings: &mut Vec<Value>) -> Level {
    let n = colors.len() as f64;
    let high_clip = colors.iter().filter(|c| c.iter().any(|v| *v > 0.985)).count() as f64 / n;
    let low_clip = colors.iter().filter(|c| c.iter().all(|v| *v < 0.012)).count() as f64 / n;
    let lin: Vec<Rgb> = colors.iter().map(|c| std::array::from_fn(|i| decode(c[i]) * gain[i].exp())).collect();
    let y = |c: &Rgb| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let key = (lin.iter().map(|c| (y(c) + 0.003).ln()).sum::<f64>() / n).exp();
    let mut high: Vec<f64> = lin.iter().map(|c| c[0].max(c[1]).max(c[2])).collect();
    high.sort_by(f64::total_cmp);
    let top = high[(n * 0.985) as usize];
    let mut light: Vec<f64> = lin.iter().map(y).collect();
    light.sort_by(f64::total_cmp);
    let want = (LEVEL / key).log2();
    // A dark picture that still holds bright light was most likely meant to be dark.
    let night = want > 2. && top > 0.35;
    // A small gap is a matter of taste and content. A large one is an error.
    let mut stops = if night { want * 0.3 } else { want * want * want / (want * want + 0.3) };
    if stops < 0. {
        // Snow, sky and white rooms are meant to be bright, and darkening lost highlights only turns them gray.
        stops = if high_clip < 0.03 { (stops * 0.3).max(-0.3) } else { stops.max(-0.5) };
    }
    if stops > 0. {
        stops = stops.min((1.05 / top).log2().max(0.));
    }
    let stops = stops.clamp(-2.5, 2.5) * how;
    let did = |word: &str| if stops.abs() < 0.05 { "left as it is".to_string() } else { format!("only {word} a little") };
    if night {
        warn(warnings, "dark_scene", format!("This looks like a night or low-key shot, so it is {}. Raise exposure yourself if it should be bright.", did("lifted")));
    }
    if want < stops - 0.3 {
        warn(warnings, "bright_scene", format!("This picture is bright. That suits snow, sky or a white room, so it is {}. If it is overexposed, lower it by about {:.1} stops in all.", did("darkened"), -want));
    }
    if high_clip > 0.02 {
        warn(warnings, "blown_highlights", format!("{:.0}% of the picture is already pure white in at least one color. Detail there cannot come back.", high_clip * 100.));
    }
    if low_clip > 0.2 {
        warn(warnings, "crushed_shadows", format!("{:.0}% of the picture is already black. Raising exposure shows no detail there.", low_clip * 100.));
    }
    let top = light[(n * 0.985) as usize] * stops.exp2();
    // White paint reflects about 0.9. In made rooms this limit found 98% of those left a stop
    // under, and also named 18% of the well exposed ones.
    if how > 0. && !night && top < 0.5 {
        warn(warnings, "may_be_dark", format!("Nothing in this picture is bright. It may be a soft scene, or underexposed by up to about {:.1} stops, and the picture alone cannot tell which. Check exposure by eye or mark a chart.", (0.9 / top).log2()));
    }
    Level { stops, full: want, key, top, high_clip, low_clip }
}

fn percent(v: f64) -> f64 {
    (v * 1000.).round() / 10.
}

/// The middle color of a marked gray area.
fn marked_gray(s: &Sample) -> Result<Light> {
    let mut list: [Vec<f64>; 3] = Default::default();
    s.colors(5000).iter().for_each(|c| (0..3).for_each(|i| list[i].push(c[i])));
    let [r, g, b] = list.map(|mut l| { l.sort_by(f64::total_cmp); l[l.len() / 2] });
    if [r, g, b].iter().any(|v| !(0.03..0.985).contains(v)) {
        return Err("The marked gray area is too dark or too bright. Mark a gray or white surface that still shows detail.".into());
    }
    let [r, g, b] = [r, g, b].map(decode);
    Ok(Light { red: (r / g).ln(), blue: (b / g).ln(), share: 1., levels: 9 })
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let shots = Shot::list(config, &["white_balance", "exposure", "strength", "frames", "lut", "preview"])?;
    let mode = match config["white_balance"].as_str() {
        None if config["white_balance"].is_null() => Balance::Auto,
        Some("auto") => Balance::Auto,
        Some("keep") => Balance::Keep,
        Some("neutral") => Balance::Neutral,
        _ => return Err("white_balance must be auto, keep or neutral".into()),
    };
    let expose = flag(config, "exposure", true)?;
    let strength = number(config, "strength", 1., 0., 1.)?;
    let frames = number(config, "frames", 8., 1., 60.)? as usize;
    let ask = Ask { mode, expose, strength, frames };
    let set = Setup { output, lut: Lut::parse(config)?, preview: flag(config, "preview", false)? };
    let seen = Seen::default();
    let results = each(&shots, |i, shot| {
        if shot.locked { Ok(shot.kept()) } else { correct(&set, &format!("shot-{:03}", i + 1), shot, &seen, ask) }
    })?;
    Ok(json!({"preset": "auto_color", "shots": report(&shots, results), "original_preserved": true, "review_required": true}))
}

fn correct(set: &Setup, name: &str, shot: &Shot, seen: &Seen, ask: Ask) -> Result<Value> {
    let Ask { mode, expose, strength, frames } = ask;
    let media = shot.open(seen)?;
    let s = shot.take(&media, frames, None)?;
    let mut warnings = Vec::new();
    shot.replaced(&mut warnings);
    steady(&s, &mut warnings);
    let colors = s.colors(40_000);
    let mut measured = json!({"frames": s.frames.len(), "bars": s.bars().map(round)});
    let (mut change, mut withheld) = (Change::default(), None);
    if let Some(area) = shot.chart {
        let (c, left) = chart::fit(&chart::read(&shot.take(&media, frames.min(5), Some(area))?), &chart::known())?;
        // A chart also shows contrast and color strength, but those follow only when nothing was turned off.
        let whole = expose && mode != Balance::Keep;
        change = c.only(Parts { exposure: expose, white_balance: mode != Balance::Keep, contrast: whole, saturation: whole });
        change = change.scaled(strength);
        measured["by"] = json!("chart");
        measured["chart_difference"] = json!(round(left));
    } else {
        let light;
        if let Some(area) = shot.gray {
            light = marked_gray(&shot.take(&media, frames.min(5), Some(area))?)?;
            measured["by"] = json!("marked gray");
            if mode != Balance::Keep {
                change.gain = balance(&light);
            }
        } else {
            let reading = light::read(&s);
            light = reading.light;
            measured["by"] = json!("picture");
            measured["light"] = json!(match reading.kind {
                Kind::Even => "even", Kind::Unknown => "unknown", Kind::Sunset => "sunset", Kind::Colored => "colored", Kind::Mixed => "mixed",
            });
            let gain = balance(&light);
            let slight = light.size() < 0.08;
            let trust = reading.kind == Kind::Even || mode == Balance::Neutral;
            if mode != Balance::Keep && trust {
                change.gain = gain;
            } else if mode == Balance::Auto && !slight {
                withheld = Some(gain);
            }
            let kept = "Its color was left as it is.";
            match reading.kind {
                Kind::Mixed => warn(&mut warnings, "mixed_light", format!("Two kinds of light meet in this shot, one warmer than the other. One balance cannot suit both. {}", if mode == Balance::Auto { kept } else { "" }).trim_end()),
                Kind::Sunset if mode == Balance::Auto => warn(&mut warnings, "intended_color", format!("Warm highlights over cooler shadows look like a low sun. {kept}")),
                Kind::Colored if mode == Balance::Auto => warn(&mut warnings, "intended_color", format!("Strong colored light fills this shot, as on a stage. {kept}")),
                Kind::Unknown if withheld.is_some() => warn(&mut warnings, "no_neutral", format!("Nothing gray or white was found to judge the color by. {kept} Mark a gray area to correct it.")),
                Kind::Even if mode == Balance::Auto && light.size() > 0.2 && strength > 0. => warn(&mut warnings, "strong_correction", format!("An even tint was {} over the whole picture. If the light, or a large wall or floor, really has that color, set white balance to keep.", if strength < 1. { "reduced" } else { "removed" })),
                _ => {}
            }
        }
        measured["tint"] = json!({"red_to_green_stops": round(light.red / 2f64.ln()), "blue_to_green_stops": round(light.blue / 2f64.ln()), "share_of_picture": round(light.share)});
        let l = level(&colors, change.gain, if expose { strength } else { 0. }, &mut warnings);
        measured["average_level"] = json!(round(l.key));
        measured["brightest"] = json!(round(l.top));
        measured["blown_percent"] = json!(percent(l.high_clip));
        measured["black_percent"] = json!(percent(l.low_clip));
        measured["full_exposure_stops"] = json!(round(l.full));
        change = change.scaled(strength);
        change.gain = change.gain.map(|g| g + l.stops * 2f64.ln());
    }
    measured["exposure_stops"] = json!(round(change.stops() + 0.));
    let mut v = finish(set, name, shot, &media, &s, &change, &mut warnings)?;
    if let Some(gain) = withheld {
        let full = Change { gain: std::array::from_fn(|i| change.gain[i] + gain[i] * strength), ..change };
        let g = crate::grade::fit(&crate::shot::wants(&s.colors(500), |c| full.apply(c)));
        v["if_not_intended"] = g.with(&shot.manual).json();
    }
    v["measured"] = measured;
    v["warnings"] = json!(warnings);
    Ok(v)
}
