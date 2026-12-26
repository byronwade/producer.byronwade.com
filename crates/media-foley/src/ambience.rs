//! Ambience beds from a scene name or a short description.
use crate::{
    audio::Format,
    beds::{bed, SCENES},
    choice, db,
    dsp::Rng,
    number, round, seed,
    tone::{looped, Tones},
    wav::{mix, Writer},
    words, Result,
};
use serde_json::{json, Value};
use std::path::Path;

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let length = number(config, "length", 60., 4., 14400.)?;
    let level = number(config, "level_db", -38., -80., -10.)?;
    let rate = number(config, "sample_rate", 48000., 8000., 192000.)?.round() as u32;
    let seed = seed(config)?;
    let mut ignored = Vec::new();
    let layers: Vec<Value> = match (&config["layers"], &config["description"], &config["scene"]) {
        (Value::Array(l), Value::Null, Value::Null) => l.clone(),
        (Value::Null, Value::String(text), Value::Null) => {
            let (layers, lost) = words::scene(text);
            ignored = lost;
            layers
        }
        (Value::Null, Value::Null, Value::String(_)) => vec![json!({"scene": config["scene"], "strength": config["strength"]})],
        _ => return Err("Choose one of scene, description or layers".into()),
    };
    if layers.is_empty() {
        return Err(format!("No known scene was found. Try one of: {}", SCENES.join(", ")));
    }
    if layers.len() > SCENES.len() {
        return Err("Use at most six layers".into());
    }
    // Check every layer before writing anything.
    let plan = layers
        .iter()
        .map(|l| {
            if !l.is_object() {
                return Err("Each layer needs a scene".to_string());
            }
            let scene = choice(l, "scene", "", &SCENES)?;
            if scene.is_empty() {
                return Err("Each layer needs a scene".into());
            }
            Ok((scene, number(l, "strength", 0.5, 0., 1.)?, number(l, "level_db", level, -80., -10.)?))
        })
        .collect::<Result<Vec<_>>>()?;
    if (1..plan.len()).any(|i| plan[..i].iter().any(|p| p.0 == plan[i].0)) {
        return Err("Use each scene once".into());
    }

    let format = Format::stereo(rate);
    let total = (length * rate as f64).round() as usize;
    let mut stems = Vec::new();
    for (scene, strength, level) in &plan {
        let mut out = Writer::create(output.join(format!("{scene}.wav")), format)?;
        let (mut make, hums) = bed(scene, rate as f64, *strength, seed);
        let tones = Tones::new(&hums, rate, total, &mut Rng::part(seed, "hum"));
        looped(
            total,
            rate as usize * 2,
            2,
            |held| {
                let at = held.len();
                held.resize(at + 8192, 0.);
                make(&mut held[at..]);
            },
            |at, block| {
                tones.add(at, block, 2);
                out.write(block)
            },
        )?;
        out.scale(10f64.powf((level - out.rms_db()) / 20.))?;
        stems.push(out);
    }
    let mut whole = if stems.len() > 1 { Some(mix(&mut stems, &output.join("mix.wav"))?) } else { None };
    // Turn everything down together if the loudest moment would clip.
    let peak = whole.iter().chain(&stems).map(|w| w.peak).fold(0., f32::max);
    let limit = 10f32.powf(-1. / 20.);
    let turned = if peak > limit { limit / peak } else { 1. };
    if turned < 1. {
        whole.iter_mut().chain(&mut stems).try_for_each(|w| w.scale(turned as f64))?;
    }
    let files = stems
        .into_iter()
        .zip(&plan)
        .map(|(w, (scene, strength, _))| {
            let mut v = w.finish()?;
            v["scene"] = json!(scene);
            v["strength"] = json!(strength);
            Ok(v)
        })
        .collect::<Result<Vec<_>>>()?;
    let mixed = whole.map(Writer::finish).transpose()?;
    Ok(json!({
        "preset": "ambience", "output": mixed.as_ref().unwrap_or(&files[0])["output"], "mix": mixed, "layers": files,
        "duration": total as f64 / rate as f64, "sample_rate": rate, "seed": seed, "loops": true,
        "turned_down_db": round(-db((turned as f64).powi(2))), "ignored_words": ignored, "synthetic": true,
    }))
}
