//! Room tone of any length from a short quiet stretch of the scene.
use crate::{
    audio::Source,
    db,
    dsp::{quantile, Rng, Svf},
    media_file, number, round, seed,
    tone::{learn, looped, Model, Noise, Tones},
    wav::Writer,
    Result,
};
use realfft::RealFftPlanner;
use serde_json::{json, Value};
use std::path::Path;

const BLOCK: f64 = 0.05;
const LONGEST: f64 = 20.;

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let file = media_file(&config["file"])?;
    let source = Source::open(&file, config, "audio_track")?;
    let length = number(config, "length", 60., 1., 14400.)?;
    let gain = number(config, "gain_db", 0., -40., 40.)?;
    let seed = seed(config)?;
    let (rate, channels) = (source.format.rate, source.format.channels);
    let chosen = !config["start"].is_null() || !config["end"].is_null();
    let (start, end, faint) = if chosen {
        let start = number(config, "start", 0., 0., 1e6)?;
        let end = number(config, "end", start + LONGEST, 0., 1e6)?;
        if end - start < 0.3 {
            return Err("Choose at least 0.3 seconds of clean room sound".into());
        }
        (start, end.min(start + LONGEST), false)
    } else {
        quiet(&source)?
    };
    let sample = source.read(start, Some(end))?;
    let frames = sample.len() / channels;
    if frames < (rate as f64 * 0.3) as usize {
        return Err("This part of the file is too short to learn the room from".into());
    }
    let model = learn(&sample, channels, rate, std::slice::from_ref(&(0..frames))).ok_or("This part is silent, so there is no room sound to copy")?;

    let mut out = Writer::create(output.join("roomtone.wav"), source.format)?;
    let total = (length * rate as f64).round() as usize;
    make(&model, rate, total, seed, |block| {
        block.iter_mut().for_each(|x| *x *= 10f32.powf(gain as f32 / 20.));
        out.write(block)
    })?;
    // Compare the first part of the new sound with the sample, band by band.
    let mut check = Vec::new();
    make(&model, rate, (rate as f64 * 12.) as usize, seed, |block| {
        check.extend_from_slice(block);
        Ok(())
    })?;
    let gaps: Vec<f64> = (0..channels)
        .flat_map(|c| {
            let one = |x: &[f32]| bands(&x.iter().skip(c).step_by(channels).copied().collect::<Vec<_>>(), rate);
            one(&sample).into_iter().zip(one(&check)).filter(|(a, _)| *a > -120.).map(|(a, b)| b - a).collect::<Vec<_>>()
        })
        .collect();
    let worst = gaps.iter().fold(0f64, |w, g| if g.abs() > w.abs() { *g } else { w });
    let share = model.left_out as f64 / model.frames as f64;
    let mut notes = Vec::new();
    if faint {
        notes.push("The quietest stretch is barely louder than digital silence, so it may be a gap in the recording. Listen, or choose the room with a start and an end.");
    }
    if gaps.is_empty() {
        notes.push("This is too quiet to compare with the sample, so the match was not checked.");
    }
    if end - start < 1.5 {
        notes.push("The sample is short. Two seconds or more gives a closer match in the low end.");
    }
    if share > 0.2 {
        notes.push("Parts of the sample had other sounds in them and were left out. A cleaner stretch will match better.");
    }
    if worst.abs() > 3. {
        notes.push("Some of the sample changes over time, so the new tone is an average of it. Listen before you use it.");
    }
    let hums: Vec<f64> = model.hums.iter().map(|h| round(h.hz)).collect();
    let peak_db = db((out.peak as f64).powi(2));
    if peak_db > 0. {
        notes.push("This is loud enough to clip. Lower gain_db.");
    }
    let mut result = out.finish()?;
    result["preset"] = "roomtone".into();
    result["source"] = json!(file);
    result["sample"] = json!({"start": round(start), "end": round(start + frames as f64 / rate as f64), "found_by": if chosen { "you" } else { "studio" }, "left_out": round(share)});
    result["hums_hz"] = json!(hums);
    if !gaps.is_empty() {
        result["match"] = json!({"average_db": round(gaps.iter().map(|g| g.abs()).sum::<f64>() / gaps.len() as f64), "worst_db": round(worst), "bands": gaps.len()});
    }
    result["seed"] = seed.into();
    result["loops"] = true.into();
    result["notes"] = json!(notes);
    result["original_preserved"] = true.into();
    Ok(result)
}

fn make(model: &Model, rate: u32, total: usize, seed: u64, mut sink: impl FnMut(&mut [f32]) -> Result<()>) -> Result<()> {
    let mut noise = Noise::new(model, Rng::part(seed, "room"));
    let tones = Tones::new(&model.hums, rate, total, &mut Rng::part(seed, "hum"));
    looped(total, rate as usize / 2, model.channels(), |held| noise.next(held), |at, block| {
        tones.add(at, block, model.channels());
        sink(block)
    })
}

/// The quietest steady stretch of the file, and whether it is too faint to be sure it is a room.
fn quiet(source: &Source) -> Result<(f64, f64, bool)> {
    let (rate, channels) = (source.format.rate as f64, source.format.channels);
    let size = (rate * BLOCK) as usize;
    let mut splits = vec![[300., 1200., 4000.].map(|hz| Svf::new(rate, hz, 0.7)); channels];
    let mut levels: Vec<[f64; 4]> = Vec::new();
    source.blocks(0., None, size, |b| {
        if b.len() < size * channels {
            return;
        }
        let mut sums = [0.; 4];
        for f in b.chunks_exact(channels) {
            for (splits, x) in splits.iter_mut().zip(f) {
                let mut x = *x as f64;
                for (split, sum) in splits.iter_mut().zip(&mut sums) {
                    let s = split.run(x);
                    *sum += s.low * s.low;
                    x = s.high;
                }
                sums[3] += x * x;
            }
        }
        levels.push(sums.map(|s| db(s / (size * channels) as f64)));
    })?;
    // The noise 16-bit files carry in place of silence stays under this below 4 kHz, where a room has most of its sound.
    let faint = |l: &[f64; 4]| l[..3].iter().map(|b| 10f64.powf(b / 10.)).sum::<f64>() < 1e-9;
    let silent = |l: &[f64; 4]| l.iter().all(|b| *b < -110.);
    if levels.iter().all(faint) {
        return Err("This file is silent, so there is no room sound to copy".into());
    }
    // Rounded to whole samples, a block is not quite the length asked for, and in a long file that adds up.
    let block = size as f64 / rate;
    let (sure, unsure) = (steady(&levels, faint).map(|s| (s, false)), || steady(&levels, silent).map(|s| (s, true)));
    let ((from, to), faint) = sure.or_else(unsure).ok_or("No steady quiet stretch was found. Choose one with a start and an end.")?;
    // Keep clear of the sound on either side.
    let edge = if to - from > 20 { 2. } else { 1. };
    Ok(((from as f64 + edge) * block, (to as f64 - edge) * block, faint))
}

/// The quietest steady run of blocks, the longest that qualifies up to ten seconds, leaving out blocks that are no room at all.
fn steady(levels: &[[f64; 4]], skip: impl Fn(&[f64; 4]) -> bool) -> Option<(usize, usize)> {
    // Each band's own floor.
    let floor: Vec<f64> = (0..4).map(|b| quantile(&mut levels.iter().filter(|l| !skip(l)).map(|l| l[b]).collect::<Vec<_>>(), 0.05)).collect();
    // How far each block rises above the floor in its worst band. Low rumble wanders more, so it gets more room.
    let rise: Vec<f64> = levels.iter().map(|l| if skip(l) { f64::MAX } else { (0..4).map(|b| l[b] - floor[b] - if b == 0 { 4. } else { 0. }).fold(f64::MIN, f64::max) }).collect();
    for limit in [5., 8.] {
        for seconds in [10., 6., 4., 2.5, 1.5, 0.8] {
            let n = (seconds / BLOCK) as usize;
            if n > rise.len() {
                continue;
            }
            let (mut bad, mut best) = (0, None);
            let mut sum = 0.;
            for i in 0..rise.len() {
                let over = |r: f64| r > limit;
                let level = |r: f64| r.min(limit);
                bad += over(rise[i]) as usize;
                sum += level(rise[i]);
                if i >= n {
                    bad -= over(rise[i - n]) as usize;
                    sum -= level(rise[i - n]);
                }
                if i + 1 >= n && bad == 0 && best.is_none_or(|(s, _)| sum < s) {
                    best = Some((sum, i + 1 - n));
                }
            }
            if let Some((_, i)) = best {
                return Some((i, i + n));
            }
        }
    }
    None
}

/// Average level in third-octave bands from 40 Hz up.
fn bands(x: &[f32], rate: u32) -> Vec<f64> {
    let size = ((rate as f64 * 0.17) as usize).next_power_of_two().min((x.len().max(2) / 2 + 1).next_power_of_two());
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
    let (mut work, mut out, mut power) = (fft.make_input_vec(), fft.make_output_vec(), vec![0f64; size / 2 + 1]);
    let mut count = 0;
    for part in x.windows(size).step_by(size / 2) {
        for (i, (w, x)) in work.iter_mut().zip(part).enumerate() {
            *w = x * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos());
        }
        fft.process(&mut work, &mut out).expect("matching sizes");
        power.iter_mut().zip(&out).for_each(|(p, x)| *p += x.norm_sqr() as f64);
        count += 1;
    }
    let bin = rate as f64 / size as f64;
    let edge = |n: usize| 40. * 2f64.powf(n as f64 / 3.);
    (0..)
        .take_while(|n| edge(n + 1) < rate as f64 * 0.45)
        .filter_map(|n| {
            let part = power.get((edge(n) / bin).ceil() as usize..=(edge(n + 1) / bin) as usize)?;
            (part.len() > 2).then(|| db(part.iter().sum::<f64>() / (count.max(1) as f64 * (size * size) as f64) * 5.33))
        })
        .collect()
}
