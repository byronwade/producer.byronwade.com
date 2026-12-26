//! One look taken from a reference picture, laid over every shot's own correction.
//!
//! The look is a tone curve, a tint for shadows, middle and highlights, and a saturation
//! change. It is the same for all shots, so differences set by hand stay in place.
use crate::{
    change::Cube,
    color::{clamp, from_oklab, mean_delta_e, oklab, Rgb},
    grade::fit,
    matching::distance,
    number, round,
    sample::Seen,
    shot::{each, flag, known_keys, preview, wants, warn, Lut, Shot, SHOT_KEYS},
    Result,
};
use serde_json::{json, Value};
use std::path::Path;

const POINTS: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];
const ZONES: [&str; 3] = ["shadows", "middle", "highlights"];

/// How a set of colors is spread: lightness at `POINTS`, and mean color and colorfulness by zone.
#[derive(Clone, Copy)]
struct Scope {
    light: [f64; 5],
    zone: [[f64; 2]; 3],
    chroma: f64,
}

/// An ordinary, uncorrected picture, for a look made without any shot to judge by.
const PLAIN: Scope = Scope { light: [0.2, 0.42, 0.57, 0.72, 0.92], zone: [[0.; 2]; 3], chroma: 0.045 };

fn scope(colors: &[Rgb]) -> Scope {
    let mut list: Vec<Rgb> = colors.iter().map(|c| oklab(*c)).collect();
    list.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let n = list.len();
    let middle = |part: &[Rgb], k: usize| {
        let mut v: Vec<f64> = part.iter().map(|c| c[k]).collect();
        v.sort_by(f64::total_cmp);
        // The middle half on average: steadier than a median, and strong objects do not pull it.
        let v = &v[v.len() / 4..(v.len() * 3 / 4).max(v.len() / 4 + 1)];
        v.iter().sum::<f64>() / v.len() as f64
    };
    let part = |i: usize| &list[n * i / 3..n * (i + 1) / 3];
    let zone = std::array::from_fn(|i| [middle(part(i), 1), middle(part(i), 2)]);
    let chroma = (0..3).flat_map(|i| part(i).iter().map(move |c| (c[1] - zone[i][0]).hypot(c[2] - zone[i][1]))).sum::<f64>() / n as f64;
    Scope { light: POINTS.map(|p| list[((n - 1) as f64 * p) as usize][0]), zone, chroma }
}

impl Scope {
    fn json(&self) -> Value {
        let zones: serde_json::Map<String, Value> = ZONES.iter().zip(self.zone).map(|(k, z)| ((*k).into(), json!(z.map(round)))).collect();
        json!({"lightness": self.light.map(round), "color": zones, "colorfulness": round(self.chroma)})
    }

    fn far(&self, o: &Scope) -> f64 {
        let list = |s: &Scope| -> Vec<f64> { s.light.iter().copied().chain(s.zone.iter().flatten().map(|v| v * 3.)).chain([s.chroma * 3.]).collect() };
        distance(&list(self), &list(o))
    }
}

#[derive(Clone, Copy, Debug)]
struct Look {
    at: [f64; 5],
    lift: [f64; 5],
    tint: [[f64; 2]; 3],
    saturation: f64,
}

/// Straight lines between points, level beyond the first and last.
fn between(x: f64, at: &[f64], v: impl Fn(usize) -> f64) -> f64 {
    match at.iter().position(|a| *a > x) {
        Some(0) => v(0),
        None => v(at.len() - 1),
        Some(i) => v(i - 1) + (v(i) - v(i - 1)) * (x - at[i - 1]) / (at[i] - at[i - 1]).max(1e-6),
    }
}

impl Look {
    /// Step toward the reference a few times, measuring what each step really did.
    fn find(want: &Scope, base: &Scope, colors: &[Rgb], strength: f64) -> Look {
        let mut look = Look { at: base.light, lift: [0.; 5], tint: [[0.; 2]; 3], saturation: 0. };
        for round in 0..4 {
            let now = if round == 0 { *base } else { scope(&colors.iter().map(|c| look.apply(*c)).collect::<Vec<_>>()) };
            // Part of the difference is what the picture shows, not how it was graded, so the whole step is limited.
            for i in 0..5 {
                look.lift[i] = (look.lift[i] + want.light[i] - now.light[i]).clamp(-0.14, 0.14);
            }
            // Lightness must keep rising, or edges turn inside out.
            for i in 1..5 {
                let gap = base.light[i] - base.light[i - 1];
                look.lift[i] = look.lift[i].max(look.lift[i - 1] - gap * 0.6).min(look.lift[i - 1] + gap * 1.2 + 0.01);
            }
            for i in 0..3 {
                let t: [f64; 2] = std::array::from_fn(|k| look.tint[i][k] + want.zone[i][k] - now.zone[i][k]);
                look.tint[i] = t.map(|v| v * (0.07 / t[0].hypot(t[1]).max(0.07)));
            }
            look.saturation = (look.saturation + (want.chroma / now.chroma.max(0.004)).ln()).clamp(-0.7, 0.5);
        }
        Look { at: look.at, lift: look.lift.map(|v| v * strength), tint: look.tint.map(|t| t.map(|v| v * strength)), saturation: look.saturation * strength }
    }

    fn apply(&self, x: Rgb) -> Rgb {
        let [l, a, b] = oklab(x);
        // Black and white stay where they are unless the look lifts them on purpose.
        let ends = |l: f64| (l / self.at[0].max(0.05)).min((1. - l) / (1. - self.at[4]).max(0.05)).clamp(0., 1.);
        let lift = between(l, &self.at, |i| self.lift[i]);
        let lift = if l < self.at[0] { lift.max(0.) * 0.6 + (lift - lift.max(0.) * 0.6) * ends(l) } else { lift * ends(l) };
        let middles = [self.at[1] * 0.75, self.at[2], self.at[3] * 0.5 + self.at[4] * 0.5];
        let tint = [0, 1].map(|k| between(l, &middles, |i| self.tint[i][k]) * ends(l));
        let s = self.saturation.exp();
        let to = |k: f64| from_oklab([l + lift, (a * s + tint[0]) * k, (b * s + tint[1]) * k]);
        // Too strong a color loses strength, not its hue.
        let fits = |c: Rgb| c.iter().all(|v| (-0.001..=1.001).contains(v));
        let full = to(1.);
        if fits(full) || !fits(to(0.)) {
            return clamp(full);
        }
        let (mut low, mut high) = (0., 1.);
        for _ in 0..12 {
            let mid = (low + high) / 2.;
            if fits(to(mid)) { low = mid } else { high = mid }
        }
        clamp(to(low))
    }

    fn json(&self) -> Value {
        let points: Vec<Value> = self.at.iter().zip(self.lift).map(|(a, l)| json!([round(*a), round(a + l)])).collect();
        let tint: serde_json::Map<String, Value> = ZONES.iter().zip(self.tint).map(|(k, t)| ((*k).into(), json!(t.map(round)))).collect();
        json!({"lightness_curve": points, "tint": tint, "saturation": round(self.saturation.exp() - 1.)})
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    known_keys(config, &["file", "shots", "reference", "strength", "frames", "lut", "preview"])?;
    let shots = if config["shots"].is_null() && config["file"].is_null() { vec![] } else {
        let part: serde_json::Map<String, Value> = config.as_object().unwrap().iter().filter(|k| ["file", "shots"].contains(&k.0.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        Shot::list(&part.into(), &[])?
    };
    let reference = if config["reference"].is_string() { json!({"file": config["reference"]}) } else { config["reference"].clone() };
    if !reference.is_object() {
        return Err("Choose a reference picture or shot for the look".into());
    }
    known_keys(&reference, &SHOT_KEYS)?;
    let strength = number(config, "strength", 0.8, 0., 1.)?;
    let frames = number(config, "frames", 4., 1., 60.)? as usize;
    let lut = Lut::parse(config)?;
    if lut == Lut::Alone {
        return Err("A look goes after each shot's own sliders. Set lut to after_sliders or none.".into());
    }
    let show = flag(config, "preview", false)?;
    let seen = Seen::default();
    let r = Shot::parse(&reference, &json!({})).map_err(|e| format!("Reference: {e}"))?;
    let read = || -> Result<Vec<Rgb>> {
        let now = r.now()?;
        Ok(r.take(&r.open(&seen)?, frames, None)?.colors(6000).iter().map(|c| now(*c)).collect())
    };
    let want = scope(&read().map_err(|e| format!("Reference: {e}"))?);
    let mut warnings = Vec::new();
    r.check_file(&mut warnings);
    // Every shot counts alike, seen through the correction it already has.
    let taken = each(&shots, |_, shot| {
        if shot.locked {
            return Ok(None);
        }
        let now = shot.now()?;
        let media = shot.open(&seen)?;
        let s = shot.take(&media, frames, None)?;
        // Keep the colors, not the frames, so a long list stays small in memory.
        let raw = s.colors(1000);
        let colors: Vec<Rgb> = raw.iter().map(|c| now(*c)).collect();
        Ok(Some((raw, colors, media, s.middle())))
    })?;
    let pool: Vec<Rgb> = taken.iter().flatten().flatten().flat_map(|t| &t.1).copied().collect();
    let base = if pool.is_empty() { PLAIN } else { scope(&pool) };
    let judge: Vec<Rgb> = if pool.is_empty() { (0..125).map(|i| [i % 5, i / 5 % 5, i / 25].map(|v| v as f64 / 4.)).collect() } else { pool.iter().step_by((pool.len() / 600).max(1)).copied().collect() };
    let look = Look::find(&want, &base, if pool.is_empty() { &judge } else { &pool }, strength);
    let f = |c: Rgb| look.apply(c);
    if want.far(&base) > 9. {
        warn(&mut warnings, "far_apart", "The reference is very different from these shots, so the look only goes part of the way.");
    }
    let file = (lut != Lut::None).then_some("look.cube");
    if let Some(name) = file {
        Cube::new(f).save(&output.join(name), "Studio look")?;
    }
    let sliders = fit(&wants(&judge, f));
    let miss = mean_delta_e(judge.iter().map(|c| (sliders.apply(*c), f(*c))));
    let mut results = Vec::new();
    for (i, (shot, taken)) in shots.iter().zip(&taken).enumerate() {
        let mut v = shot.kept();
        match taken {
            Err(e) => v = shot.failed(e),
            Ok(None) => {}
            Ok(Some((raw, colors, media, moment))) => {
                let now = shot.now()?;
                let name = format!("shot-{:03}", i + 1);
                let both = |c: Rgb| f(now(c));
                // One set of sliders that holds the shot's own correction and the look.
                let raw: Vec<Rgb> = raw.iter().step_by(2).copied().collect();
                let one = fit(&wants(&raw, both));
                let after: Vec<Rgb> = colors.iter().map(|c| f(*c)).collect();
                v["one_grade"] = one.json();
                v["one_grade_difference"] = json!(round(mean_delta_e(raw.iter().map(|c| (one.apply(*c), both(*c))))));
                if let Some(look) = file {
                    v["lut"]["file"] = json!(look);
                    if let Some((own, _)) = &shot.lut {
                        // The app plays one file per shot, so the shot's own file and the look become one.
                        let own = Cube::read(own)?;
                        let joined = format!("{name}-look.cube");
                        Cube::new(|c| f(own.at(c))).save(&output.join(&joined), "Studio correction and look")?;
                        v["lut"]["file"] = json!(joined);
                    } else {
                        v["lut"]["use"] = json!("after_sliders");
                    }
                }
                v["scopes"] = json!({"before": scope(colors).json(), "after": scope(&after).json()});
                if show {
                    v["preview"] = json!(preview(output, &name, shot, media, *moment, both)?);
                }
            }
        }
        // A shot that could not be read already says why it was left alone.
        if taken.is_ok() {
            let mut own = Vec::new();
            shot.check_file(&mut own);
            v["warnings"] = json!(own);
        }
        results.push(v);
    }
    let after: Vec<Rgb> = judge.iter().map(|c| f(*c)).collect();
    Ok(json!({"preset": "look",
        "look": {"grade": sliders.json(), "slider_difference": round(miss), "lut": file.map(|n| json!({"file": n, "use": "after_sliders"})), "recipe": look.json(), "strength": strength},
        "scopes": {"reference": want.json(), "before": base.json(), "after": scope(&after).json(),
            "distance_before": round(want.far(&base)), "distance_after": round(want.far(&scope(&after)))},
        "shots": results, "warnings": warnings, "original_preserved": true, "review_required": true}))
}
