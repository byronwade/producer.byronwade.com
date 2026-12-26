//! Turn down steady noise, hum and room echo behind a voice, and show a person what went. Nothing here can tell a voice, music, a fan and a machine apart, so what it says is only what it measured.
use crate::{
    audio::{self, vacant, Format, Reader, Writer},
    compare::{self, Watch},
    denoise::{Denoise, Settings},
    echo::Echo,
    filter::Biquad,
    hum::{Hum, HumScan, Lines, Tones},
    flag, media_file, number,
    room::{self, Bands, Learn, Room},
    round,
    stft::{Analysis, Shape, Synthesis},
    taken::{Notes, Taken},
    Result,
};
use realfft::num_complex::Complex32;
use serde_json::{json, Value};
use std::path::Path;

/// Noise further below the voice than this needs no help.
const CLEAN_RATIO: f64 = 50.;
/// A dry voice alone reads as 0.14 to 0.2 seconds of echo.
const CLEAN_DECAY: f64 = 0.28;
/// A tone this far under the voice, in decibels, is only the room ringing after words.
const FAINT: f64 = 47.;
/// Hum that rises and falls by more than this many decibels may be a note.
const UNSTEADY: f64 = 6.;
/// Average change to clear sound in the louder moments, in decibels, past which it may be a loss.
const TOO_MUCH: f64 = 2.;

/// A stage strength: the overall amount unless the caller set this stage alone.
fn stage(config: &Value, key: &str) -> Result<Option<f64>> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => number(config, key, 0., 0., 1.).map(Some),
    }
}

/// Reads the whole track in blocks of interleaved frames. Returns their count, and what could not be read.
fn each(source: &Path, track: usize, format: &Format, mut sink: impl FnMut(&[f32]) -> Result<()>) -> Result<(u64, Option<String>)> {
    let mut reader = Reader::open(source, track, format)?;
    let (mut block, mut total) = (Vec::new(), 0);
    loop {
        reader.read(&mut block, 1 << 15)?;
        if block.is_empty() {
            return Ok((total, reader.trouble.take()));
        }
        total += (block.len() / format.channels) as u64;
        sink(&block)?;
    }
}

/// The same samples in a new file.
fn copy(source: &Path, track: usize, format: &Format, target: &Path) -> Result<(u64, Option<String>)> {
    let mut writer = Writer::create(target, format)?;
    let read = each(source, track, format, |b| writer.write(b))?;
    writer.finish()?;
    Ok(read)
}

fn copied(whole: bool) -> &'static str {
    if whole { "this copy holds the same sound as the original" } else { "this copy holds only the sound that could be read" }
}

/// What a person can do about a sound that was left alone. It is no part of the message, because only a caller that lets them change every setting this needs may show it.
const NEXT_STEP: &str = "If you hear something you do not want, find a part where you hear it by itself, mark that part as room tone, and turn on noise cleanup. You will then get short clips to compare.";

/// What cleanup may touch, whatever the sound turns out to be.
const WANTED: &str = "speech, music or other sound you want to keep";

/// How much went, as heard in the clips. Without a number, next to nothing did.
fn taken_out(quieter: Option<f64>) -> String {
    let said = match quieter.map(f64::round) {
        None => "too quiet to measure.".into(),
        Some(db) if db < 1. => "about as loud as the original, or louder.".into(),
        Some(db) => format!("about {db} dB quieter than the original. A higher number means quieter. The clip of what was taken out plays about as loud as the original clip, to make it easier to hear."),
    };
    format!("In the short clips, what was taken out is {said}")
}

fn stages(noise: bool, echo: bool) -> &'static str {
    match (noise, echo) {
        (true, true) => "noise and echo",
        (true, false) => "noise",
        _ => "echo",
    }
}

/// Splits a block into one buffer per channel.
fn split(block: &[f32], channels: usize, into: &mut [Vec<f32>]) {
    for (c, one) in into.iter_mut().enumerate() {
        one.clear();
        one.extend(block.iter().skip(c).step_by(channels));
    }
}

/// Compares sound before and after, as it streams past.
struct Check {
    bands: Vec<std::ops::Range<usize>>,
    recent: std::collections::VecDeque<Vec<f32>>,
    echo: Bands,
    after: Vec<[f32; room::BANDS]>,
    /// Summed power (before, after) and count in pauses and in speech.
    pause: (f64, f64, u64),
    voice: (f64, f64, u64),
    change: (f64, u64),
}

impl Check {
    fn new(shape: Shape) -> Check {
        let edges: Vec<usize> = [100., 300., 600., 1000., 1700., 2800., 4500., 8000., 16000.].iter().map(|hz| shape.bin(*hz)).collect();
        let bands = edges.windows(2).filter(|e| e[1] > e[0]).map(|e| e[0]..e[1]).collect();
        Check { bands, recent: Default::default(), echo: Bands::new(shape), after: Vec::new(), pause: (0., 0., 0), voice: (0., 0., 0), change: (0., 0) }
    }

    fn frame(&mut self, before: &[f32], after: &[f32], noise: &[f32], marks: (f32, f32), total: f32) {
        self.after.push(self.echo.levels(after));
        let sum = |p: &[f32]| p.iter().map(|v| *v as f64).sum::<f64>();
        let slot = if total <= marks.0 { Some(&mut self.pause) } else if total >= marks.1 { Some(&mut self.voice) } else { None };
        if let Some(slot) = slot {
            *slot = (slot.0 + sum(before), slot.1 + sum(after), slot.2 + 1);
        }
        let levels: Vec<f32> = self.bands.iter().map(|b| before[b.clone()].iter().sum()).collect();
        if total >= marks.1 {
            for (i, band) in self.bands.iter().enumerate() {
                let hiss: f32 = noise[band.clone()].iter().sum();
                // Only fresh sound, well above both the noise and the echo of what came before.
                let echo = self.recent.iter().take(15).map(|r| r[i]).fold(0., f32::max);
                if levels[i] > 6. * hiss + 0.5 * echo && levels[i] > 1e-9 {
                    let kept: f32 = after[band.clone()].iter().sum();
                    self.change.0 += (10. * ((kept + 1e-12) / (levels[i] - hiss)).log10()).abs().min(40.) as f64;
                    self.change.1 += 1;
                }
            }
        }
        self.recent.push_back(levels);
        if self.recent.len() > 18 {
            self.recent.pop_front();
        }
    }

    /// Compares with the sound after hum removal, so it cannot judge the hum stage. Average change, up or down, to fresh and clear sound in the louder moments, in decibels. That may be a voice, music or both. Nothing when there was too little of it to judge.
    fn voice_change(&self) -> Option<f64> {
        (self.change.1 >= 50).then(|| self.change.0 / self.change.1 as f64)
    }

    fn json(&self, shape: Shape, echo: bool) -> Value {
        let moved = |(before, after, count): (f64, f64, u64)| {
            let level = |power: f64| shape.level(power / count.max(1) as f64);
            (count > 0).then(|| round(level(after) - level(before)))
        };
        let decay = if echo { room::decay(&self.after, &[-200.; room::BANDS], shape) } else { None };
        json!({"pause_level_change_db": moved(self.pause), "voice_level_change_db": moved(self.voice),
            "voice_change_db": self.voice_change().map(round), "voice_change_limit_db": TOO_MUCH, "echo_decay_seconds_after": decay.map(round)})
    }
}

struct Work<'a> {
    source: &'a Path,
    track: usize,
    format: &'a Format,
    frames: u64,
    room: &'a Room,
    marks: (f32, f32),
    lines: Vec<Lines>,
    settings: Settings,
    echo: f32,
}

impl Work<'_> {
    /// Streams the sound through every stage into new files, comparing as it goes.
    fn run(self, target: &Path, removed: Option<&Path>) -> Result<(Check, Vec<Taken>, Watch)> {
        let Work { source, track, format, frames, room, marks, mut lines, settings, echo } = self;
        let shape = Shape::new(format.rate);
        let scale = 1. / format.channels as f32;
        let mut writer = Writer::create(target, format)?;
        let mut difference = match removed {
            Some(file) => Some((Writer::create(file, format)?, Reader::open(source, track, format)?)),
            None => None,
        };
        let mut check = Check::new(shape);
        let mut taken: Vec<_> = (0..format.channels).map(|_| Taken::new(format.rate, settings.decay > 0.)).collect();
        let mut watch = Watch::new(format);
        let mut originals: Vec<Vec<f32>> = vec![Vec::new(); format.channels];
        let mut parts: Vec<Vec<f32>> = vec![Vec::new(); format.channels];

        let bins = shape.bins;
        let mut denoise = Denoise::new(shape, settings);
        let mut echoes: Vec<_> = (0..format.channels).map(|_| Echo::new(shape.bin(8000.).min(bins))).collect();
        let mut analyses: Vec<_> = (0..format.channels).map(|_| Analysis::new(shape)).collect();
        let mut syntheses: Vec<_> = (0..format.channels).map(|_| Synthesis::new(shape)).collect();
        let mut spectra: Vec<Vec<Complex32>> = vec![Vec::new(); format.channels];
        let mut sounds: Vec<Vec<f32>> = vec![Vec::new(); format.channels];
        let (mut raw, mut power, mut noise) = (Vec::new(), vec![0f32; bins], vec![0f32; bins]);
        let (mut frame, mut written, mut woven, mut spare) = (0usize, 0u64, Vec::new(), Vec::new());
        let average = room.marked.clone().unwrap_or_else(|| room.average());
        let mut finish = |spectra: &mut Vec<Vec<Complex32>>, originals: &mut [Vec<f32>], writer: &mut Writer| -> Result<()> {
            raw.clear();
            raw.resize(spectra[0].len(), 0f32);
            for s in spectra.iter() {
                raw.iter_mut().zip(s).for_each(|(r, v)| *r += v.norm_sqr() * scale);
            }
            if echo > 0. {
                for (e, s) in echoes.iter_mut().zip(spectra.iter_mut()) {
                    e.run(s, bins, &average, echo);
                }
            }
            for (n, raw) in raw.chunks_exact(bins).enumerate() {
                power.fill(0.);
                for s in spectra.iter() {
                    power.iter_mut().zip(&s[n * bins..]).for_each(|(p, v)| *p += v.norm_sqr() * scale);
                }
                room.unwanted(frame, &mut noise);
                denoise.frame(raw, &power, &noise);
                for ((s, synthesis), sound) in spectra.iter_mut().zip(&mut syntheses).zip(&mut sounds) {
                    let part = &mut s[n * bins..(n + 1) * bins];
                    part.iter_mut().zip(&denoise.gains).for_each(|(v, g)| *v *= *g);
                    synthesis.push(part, sound);
                }
                power.iter_mut().zip(&denoise.gains).for_each(|(p, g)| *p *= g * g);
                room.noise(frame, &mut noise);
                check.frame(raw, &power, &noise, marks, room.totals.get(frame).copied().unwrap_or(-200.));
                frame += 1;
            }
            spectra.iter_mut().for_each(Vec::clear);
            let ready = (sounds[0].len() as u64).min(frames - written) as usize;
            for (c, ((t, original), sound)) in taken.iter_mut().zip(originals).zip(&sounds).enumerate() {
                t.push(&original[..ready], &sound[..ready]);
                watch.push(c, &original[..ready], &sound[..ready]);
                original.drain(..ready);
            }
            woven.clear();
            woven.extend((0..ready).flat_map(|i| sounds.iter().map(move |s| s[i])));
            sounds.iter_mut().for_each(Vec::clear);
            written += ready as u64;
            if let Some((file, original)) = &mut difference {
                original.read(&mut spare, ready)?;
                spare.iter_mut().zip(&woven).for_each(|(a, b)| *a -= b);
                file.write(&spare)?;
            }
            writer.write(&woven)
        };
        // Twelve seconds at a time is enough to learn an echo from, and follows slow changes.
        let enough = shape.frames(12.) as usize * bins;
        each(source, track, format, |b| {
            split(b, format.channels, &mut parts);
            originals.iter_mut().zip(&parts).for_each(|(o, p)| o.extend_from_slice(p));
            lines.iter_mut().zip(&mut parts).for_each(|(l, p)| l.remove(p));
            for ((analysis, s), part) in analyses.iter_mut().zip(&mut spectra).zip(&parts) {
                analysis.push(part.iter().copied(), |f| s.extend_from_slice(f));
            }
            if spectra[0].len() >= enough { finish(&mut spectra, &mut originals, &mut writer) } else { Ok(()) }
        })?;
        for (analysis, s) in analyses.iter_mut().zip(&mut spectra) {
            analysis.push(std::iter::repeat_n(0., shape.size), |f| s.extend_from_slice(f));
        }
        finish(&mut spectra, &mut originals, &mut writer)?;
        writer.finish()?;
        if let Some((file, _)) = difference {
            file.finish()?;
        }
        Ok((check, taken, watch))
    }
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let source = media_file(&config["file"])?;
    let track = number(config, "audio_track", 0., 0., 63.)? as usize;
    let amount = number(config, "amount", 0.6, 0., 1.)?;
    let chosen = (stage(config, "noise")?, stage(config, "hum")?, stage(config, "echo")?);
    let set_decay = stage_seconds(config)?;
    let range = range(config)?;
    let keep_removed = flag(config, "removed", false)?;
    let format = &audio::format(&source, track)?;
    if !(8000..=192000).contains(&format.rate) || format.channels > 8 {
        return Err("Cleanup works on 8 to 192 kHz sound with up to 8 channels".into());
    }
    let (target, removed) = (output.join("cleaned.wav"), output.join("removed.wav"));
    vacant(&target)?;
    compare::vacant(output)?;
    if keep_removed {
        vacant(&removed)?;
    }
    let off = |s: Option<f64>| s.unwrap_or(amount) == 0.;
    if flag(config, "bypass", false)? || (off(chosen.0) && off(chosen.1) && off(chosen.2)) {
        let (frames, trouble) = copy(&source, track, format, &target)?;
        return Ok(json!({"preset": "cleanup", "output": target, "bypassed": true, "verdict": "bypassed", "recommend": "original", "in_use": "original", "comparison": null, "next_step": null,
            "message": format!("Cleanup is off, so {}.", copied(trouble.is_none())), "warnings": trouble.into_iter().collect::<Vec<_>>(),
            "sample_rate": format.rate, "channels": format.channels, "duration": round(frames as f64 / format.rate as f64),
            "original_preserved": true, "review_required": true}));
    }

    // Listen for hum first, so that noise and echo are learned with it already gone.
    let mut scans: Vec<_> = (0..format.channels).map(|_| HumScan::new(format.rate)).collect();
    let mut parts: Vec<Vec<f32>> = vec![Vec::new(); format.channels];
    let mut steps = Steps::new(format);
    let (frames, trouble) = each(&source, track, format, |b| {
        split(b, format.channels, &mut parts);
        steps.push(&parts);
        scans.iter_mut().zip(&parts).for_each(|(s, p)| s.push(p.iter().copied()));
        Ok(())
    })?;
    let seconds = frames as f64 / format.rate as f64;
    if seconds < 0.5 {
        return Err("This sound is too short to clean. Use at least half a second.".into());
    }
    if range.is_some_and(|r| r.1 > seconds + 0.01) {
        return Err("The room tone range runs past the end of this sound".into());
    }
    let tones: Vec<Tones> = scans.into_iter().map(HumScan::finish).collect();
    let clearest = |h: &Hum| h.harmonics.iter().fold(0., |m: f64, l| m.max(l.1));
    let hum = tones.iter().filter_map(|t| t.hum.clone()).max_by(|a, b| clearest(a).total_cmp(&clearest(b))).filter(|_| !off(chosen.1));
    let loudest = |pick: fn(&Tones) -> Option<(f64, f64)>| tones.iter().filter_map(pick).max_by(|a, b| a.1.total_cmp(&b.1));
    let (note, tune) = (loudest(|t| t.note), loudest(|t| t.music));
    let mut hum_amount = if hum.is_some() { (chosen.1.unwrap_or(amount) * 1.6).min(1.) } else { 0. };

    let shape = Shape::new(format.rate);
    // Hum may run in one channel alone, so each has only its own lines.
    let mut lines: Vec<Lines> = match &hum {
        Some(h) if hum_amount > 0. => tones.iter().map(|t| {
            let own = t.hum.clone().or_else(|| t.share(h)).unwrap_or(Hum { base: h.base, harmonics: Vec::new() });
            Lines::new(&own, format.rate, hum_amount)
        }).collect(),
        _ => Vec::new(),
    };
    let mut moves = 0.;
    if !lines.is_empty() {
        each(&source, track, format, |b| {
            split(b, format.channels, &mut parts);
            lines.iter_mut().zip(&parts).for_each(|(l, p)| l.learn(p));
            Ok(())
        })?;
        moves = lines.iter().map(Lines::moves).fold(0., f64::max);
        lines.iter_mut().for_each(Lines::settle);
    }
    let mut dry = lines.clone();
    let mut learn = Learn::new(shape, range);
    let mut analyses: Vec<_> = (0..format.channels).map(|_| Analysis::new(shape)).collect();
    let mut queues: Vec<Vec<f32>> = vec![Vec::new(); format.channels];
    let scale = 1. / format.channels as f32;
    let power = |parts: &[Vec<f32>]| parts.iter().flatten().map(|s| (*s as f64).powi(2)).sum::<f64>();
    let mut taken = 0.;
    each(&source, track, format, |b| {
        split(b, format.channels, &mut parts);
        if !dry.is_empty() {
            taken += power(&parts);
            dry.iter_mut().zip(&mut parts).for_each(|(l, p)| l.remove(p));
            taken -= power(&parts);
        }
        for ((analysis, queue), part) in analyses.iter_mut().zip(&mut queues).zip(&parts) {
            queue.clear();
            analysis.push(part.iter().copied(), |f| queue.extend(f.iter().map(|v| v.norm_sqr() * scale)));
        }
        let (first, rest) = queues.split_at_mut(1);
        for other in rest {
            first[0].iter_mut().zip(other).for_each(|(a, b)| *a += *b);
        }
        first[0].chunks_exact(shape.bins).for_each(|f| learn.push(f));
        Ok(())
    })?;
    let room = learn.finish();
    let found = Found::new(&room, shape);
    // Any hum that would be removed is already out of this level.
    if found.voice < -70. {
        return Err("Apart from any hum, this sound is silent or too quiet to clean. Nothing was changed.".into());
    }
    let decay = set_decay.or(found.decay);
    // Hum this strong beside the voice is more likely what the recording is of.
    let hum_level = 10. * (taken.max(1e-20) / (frames as f64 * format.channels as f64)).log10();
    let hum_leads = !dry.is_empty() && hum_level > found.voice - 3.;
    // Mains hum neither stops nor swells. Something that does may be a note at the same pitch.
    let played = hum.as_ref().filter(|_| hum_leads || moves > UNSTEADY).map(|h| h.base * h.harmonics[0].0 as f64);
    // A tone well under the noise around it is only the whine of a fan or a fridge.
    let alone = note.filter(|n| n.1 > found.noise - 6.);
    let music = tune.or(alone).filter(|m| m.1 > found.voice - FAINT).map(|m| m.0).or(played);
    // Noise cleanup learns the marked part with this hum gone. If the hum is what was marked, only the hum filter can take it out.
    // Chords can look like hum, but they change and bring other tones.
    let marked = chosen.0.is_some_and(|n| n > 0.) && (note.is_none() || moves <= UNSTEADY)
        && range.is_some_and(|(from, to)| lines.iter().any(|l| l.holds(from / seconds, to / seconds)));
    // Music is not cleaned away unless the caller asks for a stage by name.
    if music.is_some() && chosen.1.is_none() && !marked {
        lines.clear();
        hum_amount = 0.;
    }

    let needs = (found.steady && found.ratio < CLEAN_RATIO && found.noise > -85., hum.is_some(), decay.is_some_and(|d| d >= found.least_decay()));
    // A stage nobody asked for by name runs only when there is something for it to do.
    let auto = |own: Option<f64>, need: bool| own.unwrap_or(if need && music.is_none() { amount } else { 0. });
    let noise_amount = auto(chosen.0, needs.0);
    let echo_amount = auto(chosen.2, needs.2);
    let settings = Settings {
        noise_floor: 10f32.powf(-1.5 * noise_amount as f32),
        echo_floor: 10f32.powf(-0.9 * echo_amount as f32),
        decay: if echo_amount > 0. { decay.unwrap_or(CLEAN_DECAY) } else { 0. },
    };
    let did = (noise_amount > 0., hum_amount > 0., echo_amount > 0.);
    let mut lost: Option<Notes> = None;
    let (check, comparison, quieter) = if did == (false, false, false) {
        copy(&source, track, format, &target)?;
        (None, None, None)
    } else {
        let work = Work {
            source: &source, track, format, frames, room: &room, marks: found.marks(), lines,
            settings, echo: (echo_amount * 1.5).min(1.) as f32,
        };
        let (check, taken, watch) = work.run(&target, keep_removed.then_some(&removed))?;
        let hum = hum.as_ref().map(|h| h.base);
        lost = taken.into_iter().map(|t| t.finish(hum)).max_by(|a, b| a.score.total_cmp(&b.score));
        let (comparison, quieter) = compare::make(output, &source, track, &target, format, &watch, seconds)?;
        (Some(check), Some(comparison), quieter)
    };
    let whole = trouble.is_none();
    let mut warnings: Vec<String> = trouble.into_iter().collect();
    // A background that moves, close enough to the voice to hear.
    let floors = Floors::new(&room.totals, shape);
    let partly = floors.partly(found.voice).filter(|_| !found.steady);
    let restless = partly.is_some() || !found.steady && found.noise > -70. && found.ratio < 35. && !needs.2 && floors.heard();
    if let Some((from, to)) = partly {
        warnings.push(format!("From about {from:.0} to {:.0} seconds, the quietest moments are louder than in some other parts of this sound. Listen there.", to.min(seconds)));
    }
    if range.is_some_and(|r| steps.much_louder(r)) {
        warnings.push("The part you marked as room tone is much louder than the quietest parts of this sound. Listen to it to check that it holds only sound you do not want.".into());
    }
    // An echo time set by hand is a choice, not something the checks found.
    let unasked = (did.0 && !needs.0, did.2 && found.decay.is_none_or(|d| d < found.least_decay()));
    if unasked.0 || unasked.1 {
        warnings.push(format!("Your settings turned on {} cleanup. The checks alone would have left it off. Listen to the comparison to hear what it took out.", stages(unasked.0, unasked.1)));
    }
    let gone = lost.filter(|n| n.score > 1.);
    let changed = check.as_ref().and_then(Check::voice_change).is_some_and(|c| c > TOO_MUCH);
    // The cleaned sound is never recommended. Nothing here can hear what went, but a person can.
    let (verdict, recommend, message) = if check.is_none() {
        // A stage that was turned off may well have had something to do.
        let all = music.is_none() && !restless && ![chosen.0, chosen.1, chosen.2].into_iter().any(off);
        (if all { "nothing found" } else { "not cleaned" }, "original", format!("Nothing was cleaned with these settings, and {}.", copied(whole)))
    } else if changed || gone.is_some() {
        ("possible loss", "original", format!("This cleanup may have taken out {WANTED}. {} Listen to it, and keep the original unless the cleaned sound is right for you.", taken_out(quieter)))
    } else {
        ("cleaned", "listen", format!("{} Listen to it for {WANTED}. Then listen to the whole cleaned file before you choose.", taken_out(quieter)))
    };
    // Hum cleanup needs mains hum, and noise cleanup alone may find nothing. With a marked part it always has something to go by.
    let next_step = check.is_none().then(|| json!({"needs": ["room_tone", "noise"], "message": NEXT_STEP}));
    Ok(json!({"preset": "cleanup", "output": target, "removed": (keep_removed && check.is_some()).then_some(removed), "bypassed": false,
        "verdict": verdict, "recommend": recommend, "in_use": "original", "message": message, "next_step": next_step, "warnings": warnings, "comparison": comparison,
        "found": {"voice_db": round(found.voice), "noise_db": round(found.noise), "voice_to_noise_db": round(found.ratio),
            "steady_noise": found.steady, "noise_spread_db": round(room.spread), "digital_silence": round(room.silent),
            "hum": hum.as_ref().map(|h| json!({"hz": round(h.base), "harmonics": h.harmonics.iter().map(|l| l.0).collect::<Vec<_>>(),
                "strongest_db_above_noise": round(h.harmonics.iter().fold(0., |m, l| m.max(l.1)))})),
            "steady_tone_hz": music.or(gone.map(|n| n.hz)).or(note.map(|n| n.0)).map(round), "may_be_music": music.is_some() || gone.is_some(), "echo_decay_seconds": found.decay.map(round)},
        "applied": {"noise": round(noise_amount), "hum": round(if did.1 { chosen.1.unwrap_or(amount) } else { 0. }), "echo": round(echo_amount),
            "echo_decay_seconds": decay.filter(|_| did.2).map(round)},
        "measured": check.map(|c| {
            let mut measured = c.json(shape, did.2);
            // Above 1, what was taken holds more pitch than steady noise and a voice do.
            measured["notes_taken"] = json!(lost.map(|n| round(n.score)));
            measured
        }),
        "sample_rate": format.rate, "channels": format.channels, "duration": round(seconds),
        "original_preserved": true, "review_required": true}))
}

/// How loud every hundredth of a second is to the ear, before anything is taken out.
struct Steps {
    weigh: Vec<[Biquad; 2]>,
    rate: f64,
    size: usize,
    count: usize,
    powers: Vec<f64>,
}

impl Steps {
    fn new(format: &Format) -> Steps {
        let rate = format.rate as f64;
        Steps { weigh: (0..format.channels).map(|_| Biquad::loudness(rate)).collect(), rate, size: format.rate as usize / 100, count: 0, powers: Vec::new() }
    }

    fn push(&mut self, parts: &[Vec<f32>]) {
        for i in 0..parts[0].len() {
            let power: f64 = self.weigh.iter_mut().zip(parts).map(|(w, part)| {
                let first = w[0].run(part[i] as f64);
                w[1].run(first).powi(2)
            }).sum();
            if self.count.is_multiple_of(self.size) {
                self.powers.push(0.);
            }
            self.count += 1;
            *self.powers.last_mut().expect("just added") += power / self.size as f64;
        }
    }

    /// Whether a part is more than 10 dB, about twice as loud, over the quietest fifth of a second. Digital silence is an edit, not a quiet part.
    fn much_louder(&self, (from, to): (f64, f64)) -> bool {
        let mean = |powers: &[f64]| powers.iter().sum::<f64>() / powers.len() as f64;
        let at = |seconds: f64| ((seconds * self.rate / self.size as f64) as usize).min(self.powers.len());
        let quietest = self.powers.windows(20).filter(|w| w.iter().all(|p| *p > 1e-10)).map(mean).fold(f64::MAX, f64::min);
        mean(&self.powers[at(from)..at(to)]) > 10. * quietest
    }
}

/// The quietest moment of every few seconds. Speech always leaves gaps, so this is what lies behind it.
struct Floors(Vec<f64>);

const WINDOW: f64 = 4.;
/// Sound quieter than this between words is not worth a warning.
const HEARD: f64 = -70.;

impl Floors {
    fn new(totals: &[f32], shape: Shape) -> Floors {
        let power: Vec<f64> = totals.iter().map(|t| 10f64.powf(*t as f64 / 10.)).collect();
        // Forty milliseconds, shorter than the gaps around p, t and k.
        let smooth: Vec<f64> = power.windows(5).map(|w| w.iter().sum::<f64>() / 5.).collect();
        let size = shape.frames(WINDOW) as usize;
        Floors(smooth.chunks(size).filter(|w| w.len() * 2 >= size || smooth.len() < size).map(|w| 10. * w.iter().copied().fold(1., f64::min).max(1e-12).log10()).collect())
    }

    /// Whether anything lies behind the voice often enough to matter.
    fn heard(&self) -> bool {
        self.0.iter().filter(|f| **f > HEARD).count() * 4 >= self.0.len()
    }

    /// Where a steady background comes and goes: the longest stretch that has it, in seconds.
    fn partly(&self, voice: f64) -> Option<(f64, f64)> {
        let mut best: Option<std::ops::Range<usize>> = None;
        let mut from = 0;
        for to in 1..=self.0.len() {
            let on = |i: usize| self.0[i] > HEARD.max(voice - CLEAN_RATIO) && self.0[i] < voice - 6.;
            if to == self.0.len() || !on(to) || (self.0[to] - self.0[to - 1]).abs() > 4. {
                if on(from) && to - from >= 2 && best.as_ref().is_none_or(|b| to - from > b.len()) {
                    best = Some(from..to);
                }
                from = to;
            }
        }
        let best = best?;
        let without = self.0.iter().filter(|f| **f < self.0[best.start] - 20.).count();
        (without >= 2).then_some((best.start as f64 * WINDOW, best.end as f64 * WINDOW))
    }
}

fn stage_seconds(config: &Value) -> Result<Option<f64>> {
    match config.get("echo_decay") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => number(config, "echo_decay", 0., 0.1, 5.).map(Some),
    }
}

fn range(config: &Value) -> Result<Option<(f64, f64)>> {
    let tone = match config.get("room_tone") {
        None | Some(Value::Null) => return Ok(None),
        Some(tone) => tone,
    };
    let (from, to) = (tone["start"].as_f64(), tone["end"].as_f64());
    match (from, to) {
        // 14.0 less 13.8 is a hair under 0.2.
        (Some(from), Some(to)) if from >= 0. && to - from >= 0.2 - 1e-6 => Ok(Some((from, to))),
        _ => Err("room_tone needs a start and an end in seconds, at least 0.2 seconds apart".into()),
    }
}

struct Found {
    voice: f64,
    noise: f64,
    ratio: f64,
    steady: bool,
    decay: Option<f64>,
}

impl Found {
    fn new(room: &Room, shape: Shape) -> Found {
        let noise = shape.level(room.average().iter().map(|p| *p as f64).sum()).max(-120.);
        let mut sorted = room.totals.clone();
        sorted.sort_by(f32::total_cmp);
        let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share) as usize] as f64;
        // Speech is what lies within 25 dB of the loud moments.
        let floor = (at(0.95) - 25.) as f32;
        let loud: Vec<f64> = sorted.iter().filter(|t| **t >= floor).map(|t| 10f64.powf(*t as f64 / 10.)).collect();
        let voice = 10. * (loud.iter().sum::<f64>() / loud.len() as f64).log10();
        let steady = room.marked.is_some() || room.spread < 5.;
        Found { voice, noise, ratio: voice - noise, steady, decay: room::decay(&room.levels, &Bands::new(shape).levels(&room.average()), shape) }
    }

    /// Noise hides the ends of words and makes a dry room read longer, so ask for more proof.
    fn least_decay(&self) -> f64 {
        CLEAN_DECAY + (25. - self.ratio).max(0.) * 0.01
    }

    /// Levels under which a frame is a pause, and over which it is speech.
    fn marks(&self) -> (f32, f32) {
        ((self.noise + 2.5) as f32, (self.noise + 8.).max(self.voice - 22.) as f32)
    }
}
