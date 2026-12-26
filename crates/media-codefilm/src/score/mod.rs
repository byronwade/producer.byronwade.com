//! An original score for a film, made on this computer from the film's own clock and cuts.
pub mod compose;
pub mod sound;

use crate::{plan::{self, Film}, Result};
use compose::{compose, Song, MOODS};
use media_core::{number, round};
use serde_json::{json, Value};
use sound::{self as s, At, Stereo, RATE};
use std::{fs, path::Path};

pub const STEMS: [&str; 6] = ["chords", "bass", "melody", "rhythm", "texture", "effects"];
/// Changes when the same seed would give different music.
const VERSION: &str = "2";

pub fn settings(given: &Value, film_seed: u64) -> Result<Value> {
    let given = match given {
        Value::Bool(false) => return Ok(Value::Null),
        Value::Null | Value::Bool(true) => json!({}),
        Value::String(_) => json!({ "mood": given }),
        g => g.clone(),
    };
    plan::only(&given, "The score", &["mood", "seed", "loudness", "effects"])?;
    let names: Vec<_> = MOODS.iter().map(|m| m.name).collect();
    let mood = match &given["mood"] {
        Value::Null => "bright",
        m => m.as_str().filter(|m| names.contains(m)).ok_or_else(|| format!("The score's mood must be one of: {}", names.join(", ")))?,
    };
    let seed = number(&given, "seed", film_seed as f64, 0., u32::MAX as f64)?;
    if seed.fract() != 0. {
        return Err("The score's seed must be a whole number".into());
    }
    Ok(json!({
        "mood": mood, "seed": seed as u64,
        "loudness": number(&given, "loudness", -14., -30., -10.)?,
        "effects": number(&given, "effects", 1., 0., 2.).map_err(|_| "The score's effects must be a level from 0 to 2")?,
    }))
}

fn effects(film: &Film, song: &Song, to: &mut Stereo, level: f32) {
    if level == 0. {
        return;
    }
    let mut count = 0u64;
    for shot in film.shots() {
        let start = shot["start"].as_f64().unwrap() / film.fps;
        if let (Some(from), Some(end)) = (shot["join"]["from"].as_f64(), shot["join"]["to"].as_f64()) {
            // A join is heard as air moving past, loudest when the picture is half way.
            let long = ((end - from) / film.fps).max(0.4) * 1.5;
            let side = match shot["join"]["direction"].as_str() { Some("left") => 0.5, Some("right") => -0.5, _ => 0. };
            s::sweep(to, At { time: start - long / 2., level: 0.42 * level, side }, long, 0.5, 350., 3600., 70 + count);
        }
        for (order, hit) in (0..).zip(shot["hits"].as_array().into_iter().flatten()) {
            let time = start + hit["t"].as_f64().unwrap();
            let at = At { time, level: hit["level"].as_f64().unwrap() as f32 * level, side: ((count % 5) as f32 - 2.) * 0.15 };
            let quiet = |k: f32| At { level: at.level * k, ..at };
            match hit["sound"].as_str().unwrap() {
                "tick" => s::tick(to, quiet(0.2)),
                "thud" => s::thud(to, quiet(0.42)),
                "click" => s::click(to, quiet(0.4)),
                "pin" => {
                    s::pluck(to, quiet(0.42), song.tuned(time, 3 + order) + 12.);
                    s::tick(to, quiet(0.12));
                }
                // Bars climb the chord as they climb the chart.
                "bar" => s::pluck(to, quiet(0.42), song.tuned(time, 3 + order)),
                "ping" => s::bell(to, quiet(0.3), song.tuned(time, 6)),
                "paper" => s::rustle(to, quiet(0.34), 200 + count * 13),
                "swell" => s::sweep(to, quiet(0.22), shot["seconds"].as_f64().unwrap().min(1.8), 0.4, 300., 2600., 90 + count),
                "air" => s::air(to, quiet(0.16), shot["seconds"].as_f64().unwrap(), 1400., 5200., 95 + count),
                _ => {}
            }
            count += 1;
        }
    }
}

/// Write one version of the score into a new folder: the mix, its stems and a record of what it is.
pub fn make(film: &Film, folder: &Path, seed: u64) -> Result<Value> {
    fs::create_dir(folder).map_err(|_| "This folder already holds a score. Use a new one")?;
    let mood = MOODS.iter().find(|m| film.score["mood"] == m.name).unwrap();
    let song = compose(mood, &film.tempo, film.bars, &film.cuts, seed);
    let frames = (film.frames as f64 / film.fps * RATE).round() as usize;
    let kicks: Vec<f64> = song.kicks().iter().map(|k| k.0).collect();
    let amount = film.score["effects"].as_f64().unwrap() as f32;
    let play = |name: &str| -> Stereo {
        let mut to = vec![0f32; frames * 2];
        let (wet, long, dip, share) = match name {
            "chords" => { song.chords(&mut to); (0.34, 2.4, 0.32, 0.72) }
            "bass" => { song.bass(&mut to); (0., 0., 0.4, 2.) }
            "melody" => { song.melody(&mut to); (0.42, 2.6, 0., 1.) }
            "rhythm" => { song.rhythm(&mut to); (0.08, 0.9, 0., 1.6) }
            "texture" => { song.texture(&mut to); (0.3, 2.8, 0., 1.3) }
            _ => { effects(film, &song, &mut to, amount); (0.14, 1.3, 0., 1.6) }
        };
        if dip > 0. {
            s::duck(&mut to, &kicks, dip);
        }
        if wet > 0. {
            s::room(&mut to, wet, long);
        }
        to.iter_mut().for_each(|v| *v *= share);
        to
    };
    // Two passes keep only two of the seven sounds in memory at a time.
    let mut mix = vec![0f32; frames * 2];
    for name in STEMS {
        mix.iter_mut().zip(play(name)).for_each(|(m, v)| *m += v);
    }
    let target = film.score["loudness"].as_f64().unwrap();
    let mut gain = s::level(&mix, target, -1.6);
    let out = ((0.4 * RATE) as usize).min(frames);
    for i in 0..out {
        let p = i as f32 / out as f32;
        gain[frames - 1 - i] *= p * p * (3. - 2. * p);
    }
    // A drum can land on the very first sample. Two thousandths of a second of rise keeps it from clicking.
    let rise = ((0.002 * RATE) as usize).min(frames);
    for (i, g) in gain.iter_mut().take(rise).enumerate() {
        let p = i as f32 / rise as f32;
        *g *= p * p * (3. - 2. * p);
    }
    let mut files = serde_json::Map::new();
    let mut keep = |name: &str, sound: &Stereo| -> Result<()> {
        let path = folder.join(format!("{name}.wav"));
        s::save(&path, sound.iter().enumerate().map(|(i, v)| v * gain[i / 2]), frames * 2)?;
        files.insert(format!("{name}.wav"), plan::hash(&fs::read(&path).map_err(|e| e.to_string())?).into());
        Ok(())
    };
    keep("mix", &mix)?;
    for name in STEMS {
        keep(name, &play(name))?;
    }
    let done: Vec<f32> = mix.iter().enumerate().map(|(i, v)| v * gain[i / 2]).collect();
    let record = json!({
        "mood": mood.name, "seed": seed, "key": song.key(), "led_by": song.lead, "tempo": film.tempo.json(), "bars": film.bars, "seconds": round(frames as f64 / RATE),
        "loudness_lufs": s::loudness(&done).map(|v| (v * 10.).round() / 10.), "loudness_note": if s::loudness(&done).is_none() { "Too short to measure" } else { "" }, "highest_sample_db": (20. * done.iter().fold(1e-9f32, |m, v| m.max(v.abs())).log10() * 10.).round() / 10.,
        "sections": song.sections.iter().map(|p| json!({ "name": p.name, "bar": p.bar + 1., "seconds": round(film.tempo.seconds(p.bar)) })).collect::<Vec<_>>(),
        "chords": song.chords.iter().map(|c| json!({ "bar": c.bar + 1., "chord": song.chord_name(c.step) })).collect::<Vec<_>>(),
        "cuts": film.cuts.iter().map(|c| round(film.tempo.seconds(*c))).collect::<Vec<_>>(),
        "files": files,
        "usage": {
            "film": film.page["title"], "made_by": format!("LogicCut Studio film score {VERSION}"), "how": "Composed and played by this program from the mood, seed, tempo and cuts listed here",
            "terms": "Not set. The owner of LogicCut Studio has not yet stated what you may do with this score",
            "recordings_used": 0, "music_models_used": 0, "paid_services_used": 0,
            "note": "No recording, loop or existing tune was used as a source. Common chord orders and short phrases can still resemble other music, and this record is not legal advice.",
        },
    });
    let text = serde_json::to_string_pretty(&record).unwrap();
    fs::write(folder.join("score.json"), text).map_err(|e| format!("Cannot save the score's record: {e}"))?;
    Ok(record)
}

/// Seeds for versions that share as little as they can. A chord order comes back only when every other has been used,
/// and after that the shape and the leading instrument are kept apart. The first version is always the film's own.
fn apart(mood: &'static compose::Mood, film: &Film, first: u64, count: usize) -> Vec<u64> {
    let traits = |seed: u64| {
        let s = compose(mood, &film.tempo, film.bars, &film.cuts, seed);
        (s.order, s.sections.iter().map(|p| (p.name, p.bar.to_bits())).collect::<Vec<_>>(), s.lead)
    };
    let mut kept = vec![(first, traits(first))];
    let others: Vec<_> = (1..200).map(|i| (first + i * 101) & u32::MAX as u64).map(|s| (s, traits(s))).collect();
    while kept.len() < count {
        let cost = |t: &(&[i32], Vec<(&str, u64)>, &str)| kept.iter().map(|(_, k)| (k == t) as usize * 10_000 + (k.0 == t.0) as usize * 100 + (k.1 == t.1) as usize * 10 + (k.2 == t.2) as usize).sum::<usize>();
        let next = others.iter().filter(|o| kept.iter().all(|k| k.0 != o.0)).min_by_key(|o| cost(&o.1)).unwrap().clone();
        kept.push(next);
    }
    kept.into_iter().map(|k| k.0).collect()
}

/// `codefilm_score`: one or more versions of the music for the same cuts, without drawing anything.
pub fn job(output: &Path, config: &Value) -> Result<Value> {
    plan::only(config, "The request", &["film", "versions", "sources"])?;
    let film = plan::compile(&config["film"])?;
    if film.score.is_null() {
        return Err("This film is set to have no score".into());
    }
    let count = number(config, "versions", 3., 1., 8.)?;
    if count.fract() != 0. {
        return Err("versions must be a whole number from 1 to 8".into());
    }
    let mood = MOODS.iter().find(|m| film.score["mood"] == m.name).unwrap();
    let mut versions = Vec::new();
    for (i, seed) in apart(mood, &film, film.score["seed"].as_u64().unwrap(), count as usize).into_iter().enumerate() {
        let name = format!("version-{}", i + 1);
        // Set "seed" in the film's score to the one listed to use that version.
        let mut made = make(&film, &output.join(&name), seed)?;
        made["folder"] = name.into();
        versions.push(made);
    }
    Ok(json!({ "title": film.page["title"], "seconds": round(film.seconds), "versions": versions }))
}
