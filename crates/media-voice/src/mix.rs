//! Mix assistant: proposes gains, gentle EQ, balance and ducking that keep the voice clear, and plays any edited version back.
use crate::{
    audio::vacant,
    flag, master,
    master::Scratch,
    number,
    meter::UNSEEN,
    plan::{automation, propose, speech, Plan, Role, Track, Wishes},
    render::{self, Stems},
    round, Result,
};
use serde_json::{json, Value};
use std::{fs::File, io::Write, path::Path};

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let preview = flag(config, "preview", true)?;
    let keep_stems = flag(config, "stems", false)?;
    let edited = !config["settings"].is_null();
    let made = [("settings.json", true), ("before.part", true), ("preview.part", true), ("before.wav", preview), ("preview.wav", preview),
        ("stem-voice.wav", keep_stems), ("stem-music.wav", keep_stems), ("stem-effects.wav", keep_stems)];
    made.iter().filter(|m| m.1).try_for_each(|m| vacant(&output.join(m.0)))?;
    let (mut notes, mut warnings) = (Vec::new(), Vec::new());
    let plan = if edited {
        if !config["tracks"].is_null() {
            return Err("Send tracks for a new proposal, or settings to play one back, not both".into());
        }
        Plan::read(&config["settings"])?
    } else {
        let wishes = Wishes {
            lead: number(config, "voice_lead_db", 15., 3., 30.)?,
            rest: number(config, "music_rest_db", 8., 0., 30.)?,
            ducking: flag(config, "ducking", true)?,
            eq: flag(config, "eq", true)?,
        };
        let list = config["tracks"].as_array().filter(|t| !t.is_empty() && t.len() <= 64).ok_or("Add 1 to 64 tracks, each with a file and a role")?;
        let mut tracks = list.iter().enumerate().map(|(i, t)| {
            // A proposal starts from the untouched track. Keep only what says where it is.
            let known: Value = ["file", "role", "name", "audio_track", "start"].iter().map(|k| (k.to_string(), t[*k].clone())).collect::<serde_json::Map<_, _>>().into();
            Track::read(&known, i + 1)
        }).collect::<Result<Vec<_>>>()?;
        // Two files called music.wav need names a person can tell apart.
        for i in 1..tracks.len() {
            let name = tracks[i].name.clone();
            let mut n = 2;
            while tracks[..i].iter().any(|t| t.name == tracks[i].name) {
                tracks[i].name = format!("{name} {n}");
                n += 1;
            }
        }
        let mut plan = Plan {
            tracks,
            speech: Vec::new(),
            target: number(config, "target_lufs", -16., -31., -9.)?,
            ceiling: number(config, "true_peak", -1.5, -9., -0.5)?,
            gain: None,
        };
        let heard = plan.tracks.iter().map(|t| render::listen(t).map_err(|e| format!("{}: {e}", t.name))).collect::<Result<Vec<_>>>()?;
        let active: Vec<_> = heard.iter().map(|h| h.active()).collect();
        let voices: Vec<_> = plan.tracks.iter().zip(&active).filter(|t| t.0.role == Role::Voice).map(|t| t.1.clone()).collect();
        plan.speech = speech(&voices);
        (notes, warnings) = propose(&mut plan, &heard, &active, &wishes);
        plan
    };
    if plan.tracks.iter().all(|t| t.mute) {
        return Err("Every track is muted, so there is nothing to mix".into());
    }

    let mut plain = Scratch::create(output.join("before.part"))?;
    let stood = render::mix(&plan, true, &mut plain, None)?;
    warnings.extend(stood.troubles);
    let (was, was_peak) = master::measure(&plain)?;
    if was < -70. {
        return Err("These tracks are silent or too quiet to mix. Nothing was changed.".into());
    }
    let mut mixed = Scratch::create(output.join("preview.part"))?;
    let mut stems = Stems { folder: output, files: Vec::new() };
    let stands = render::mix(&plan, false, &mut mixed, keep_stems.then_some(&mut stems))?;
    let (raw, _) = master::measure(&mixed)?;
    if raw < -70. {
        return Err("These settings make the mix silent or too quiet to measure. Raise a gain or unmute a track.".into());
    }
    let (before, after) = (output.join("before.wav"), output.join("preview.wav"));
    let level = master::finish(&mixed, raw, plan.target, plan.ceiling, plan.gain, preview.then_some(&after))?;
    // The untouched mix at the same loudness, so the louder one does not simply sound better.
    let matched = if preview { Some(master::finish(&plain, was, level.lufs.clamp(-31., -9.), plan.ceiling, None, Some(&before))?) } else { None };

    let on_target = (level.lufs - plan.target).abs() <= 0.5 && level.peak <= plan.ceiling - UNSEEN;
    if !on_target {
        warnings.push(format!("The mix came out at a loudness of {:.1} LUFS with peaks at {:.1} dB. The target was a loudness of {:.1} LUFS with peaks no higher than {:.1} dB. Listen to the mix before you use it.", level.lufs, level.peak, plan.target, plan.ceiling));
    }
    if level.deepest > 6. {
        // The target changes nothing when the overall gain was set by hand.
        let advice = if plan.gain.is_none() { " If sharp sounds seem dull, try a quieter target." } else { "" };
        warnings.push(format!("The loudest peaks were turned down by up to {:.1} dB to stay under the limit.{advice}", level.deepest));
    }
    if notes.is_empty() && !edited && !plan.speech.is_empty() {
        notes.push("No changes to the tracks are suggested.".into());
    }
    let settings = plan.json();
    let file = output.join("settings.json");
    let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    // Somebody's own settings.json must survive, even one that appeared while this ran.
    File::create_new(&file).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("Cannot save the settings: {e}"))?;
    let points: Vec<Value> = plan.tracks.iter().enumerate().map(|(i, t)| {
        let line = t.duck.as_ref().map(|d| automation(d, &plan.speech)).unwrap_or_default();
        json!({"index": i, "track": t.name, "points": line.iter().map(|p| json!([round(p.0), round(p.1)])).collect::<Vec<_>>()})
    }).collect();
    let mut old = stood.stand.json();
    old["lufs"] = json!(round(was));
    old["true_peak"] = json!(round(was_peak));
    let mut new = stands.stand.json();
    new["lufs"] = json!(round(level.lufs));
    new["true_peak"] = json!(round(level.peak));
    Ok(json!({"preset": "mix", "settings": settings, "settings_file": file, "automation": points, "notes": notes, "warnings": warnings,
        "before": old, "after": new,
        "master": {"gain_db": round(level.gain), "on_target": on_target, "limiter_deepest_db": round(level.deepest), "limiter_busy_share": round(level.busy)},
        "preview": if preview { json!(after) } else { Value::Null },
        "before_preview": matched.as_ref().map(|m| json!({"file": before, "lufs": round(m.lufs), "gain_db": round(m.gain)})),
        "stems": stems.files, "duration": round(stands.seconds), "original_preserved": true, "review_required": true}))
}
