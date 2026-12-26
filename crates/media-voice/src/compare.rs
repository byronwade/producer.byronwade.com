//! A few seconds for a person to judge by: the sound before cleanup, after it, and what went, where most of what noise is not went.
use crate::{audio::{self, Format, Reader, Writer}, filter::Biquad, meter, round, Result};
use realfft::{num_complex::Complex32, RealFftPlanner, RealToComplex};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, sync::Arc};

/// Length of one place, and the silence between two, in seconds.
const PLACE: f64 = 3.;
const GAP: f64 = 0.3;
/// Sound no longer than this is played whole.
const SHORT: f64 = 10.;
/// Seconds between the places that are tried.
const STEP: f64 = 0.25;
const NAMES: [&str; 3] = ["original", "cleaned", "taken_out"];

fn files(folder: &Path) -> [PathBuf; 3] {
    ["original", "cleaned", "taken-out"].map(|n| folder.join(format!("comparison-{n}.wav")))
}

pub fn vacant(folder: &Path) -> Result<()> {
    files(folder).iter().try_for_each(|f| audio::vacant(f))
}

/// Power spectra of one length, summed over channels so that opposite sides do not cancel.
struct Look {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    work: Vec<f32>,
    out: Vec<Complex32>,
    power: Vec<f32>,
}

impl Look {
    fn new(size: usize) -> Look {
        let fft = RealFftPlanner::new().plan_fft_forward(size);
        let window = (0..size).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / size as f32).sin().powi(2) * 2. / size as f32).collect();
        Look { window, work: vec![0.; size], out: fft.make_output_vec(), power: vec![0.; size / 2 + 1], fft }
    }

    fn see(&mut self, channels: &[Vec<f32>], at: usize) {
        self.power.fill(0.);
        for sound in channels {
            self.work.iter_mut().zip(&sound[at..]).zip(&self.window).for_each(|((w, s), h)| *w = s * h);
            self.fft.process(&mut self.work, &mut self.out).expect("matching sizes");
            self.power.iter_mut().zip(&self.out).for_each(|(p, c)| *p += c.norm_sqr());
        }
    }
}

const EDGES: [f64; 10] = [30., 70., 150., 300., 600., 1200., 2500., 5000., 10000., 20000.];
const BANDS: usize = EDGES.len() - 1;
/// Short steps in one long look, which lasts a third of a second.
const LONG: usize = 20;
/// Power too small to hear.
const SILENT: f32 = 1e-9;

/// Follows what cleanup takes out as it streams past. It ranks moments and never judges them.
pub struct Watch {
    rate: u32,
    hop: usize,
    held: Vec<Vec<f32>>,
    short: Look,
    long: Look,
    count: usize,
    bands: Vec<std::ops::Range<usize>>,
    levels: Vec<[f32; BANDS]>,
    /// The lines in each half long look that stand out and last.
    lines: Vec<Vec<Line>>,
    /// The latest long looks, and the sum of them all.
    last: Vec<Vec<f32>>,
    total: Vec<f32>,
}

/// A held pitch in what was taken out, and the power around it.
struct Line {
    bin: usize,
    power: f32,
    near: f32,
}
/// How far above its surroundings, and above its own average, a held pitch has to be.
const STANDS_OUT: f32 = 6.;
/// Half long looks a pitch has to last, close to two thirds of a second.
const LASTS: usize = 4;

/// Averages over a number of steps around each one.
fn smooth(x: &[f32], width: usize) -> Vec<f32> {
    let mut sums = vec![0f64];
    x.iter().for_each(|v| sums.push(sums[sums.len() - 1] + *v as f64));
    (0..x.len()).map(|i| {
        let (a, b) = (i.saturating_sub(width / 2), (i + width / 2 + 1).min(x.len()));
        ((sums[b] - sums[a]) / (b - a) as f64) as f32
    }).collect()
}

impl Watch {
    pub fn new(format: &Format) -> Watch {
        // Steps of about 16 milliseconds.
        let hop = (format.rate as f64 * 0.016 / 16.).round() as usize * 16;
        let (short, long) = (Look::new(hop * 2), Look::new(hop * LONG));
        let bin = |hz: f64| ((hz * (hop * 2) as f64 / format.rate as f64).ceil() as usize).min(hop + 1);
        let bands = EDGES.windows(2).map(|e| bin(e[0])..bin(e[1])).collect();
        Watch { rate: format.rate, hop, held: vec![Vec::new(); format.channels], short, long, count: 0, bands, levels: Vec::new(), lines: Vec::new(), last: Vec::new(), total: Vec::new() }
    }

    pub fn push(&mut self, channel: usize, before: &[f32], after: &[f32]) {
        self.held[channel].extend(before.iter().zip(after).map(|(b, a)| b - a));
        if channel + 1 < self.held.len() {
            return;
        }
        let mut at = 0;
        while at + self.hop * LONG <= self.held[0].len() {
            self.short.see(&self.held, at);
            let level = |b: &std::ops::Range<usize>| self.short.power[b.clone()].iter().sum::<f32>();
            self.levels.push(std::array::from_fn(|i| level(&self.bands[i])));
            if self.count.is_multiple_of(LONG / 2) {
                self.long.see(&self.held, at);
                self.find_lines();
            }
            self.count += 1;
            at += self.hop;
        }
        self.held.iter_mut().for_each(|h| drop(h.drain(..at)));
    }

    fn find_lines(&mut self) {
        const NEAR: usize = 30;
        const STRIDE: usize = 10;
        let top = ((5000. * (self.hop * LONG) as f64 / self.rate as f64) as usize).min(self.long.power.len());
        let power = &self.long.power[..top];
        self.total.resize(top, 0.);
        self.total.iter_mut().zip(power).for_each(|(t, p)| *t += p);
        self.last.push(power.to_vec());
        let (mut lines, mut near) = (Vec::new(), Vec::new());
        if self.last.len() == LASTS {
            for from in (0..top).step_by(STRIDE) {
                near.clear();
                near.extend_from_slice(&power[(from + STRIDE / 2).saturating_sub(NEAR)..(from + STRIDE / 2 + NEAR).min(top)]);
                let half = near.len() / 2;
                let usual = *near.select_nth_unstable_by(half, f32::total_cmp).1 + SILENT * 1e-4;
                for bin in from..(from + STRIDE).min(top) {
                    let held = self.last.iter().map(|l| l[bin]).fold(f32::MAX, f32::min);
                    if held > STANDS_OUT * usual {
                        lines.push(Line { bin, power: held, near: usual });
                    }
                }
            }
            self.last.remove(0);
        }
        self.lines.push(lines);
    }

    /// How much each look holds of pitches that are not there all the time, as a hum or a whine is. Where all of them are, how much of those.
    fn tones(&self) -> Vec<f32> {
        let looks = self.lines.len() as f32;
        let rank = |usual: &dyn Fn(&Line) -> f32| -> Vec<f32> {
            self.lines.iter().map(|lines| lines.iter().map(|l| ((l.power - STANDS_OUT * l.near.max(usual(l))).max(0.) / l.near).ln_1p()).sum()).collect()
        };
        let passing = rank(&|l| self.total[l.bin] / looks);
        if passing.iter().any(|t| *t > 0.) { passing } else { rank(&|_| 0.) }
    }

    /// Up to three places: where they start in seconds, and what each is an example of. Short sound is one place.
    fn places(&self, seconds: f64) -> Vec<(f64, Kind)> {
        if seconds <= SHORT {
            return vec![(0., Kind::Whole)];
        }
        let step = self.hop as f64 / self.rate as f64;
        let starts: Vec<f64> = (0..=((seconds - PLACE) / STEP) as usize).map(|i| i as f64 * STEP).collect();
        // The average over each place that could be picked.
        let over = |x: &[f32], step: f64| -> Vec<f64> {
            starts.iter().map(|s| {
                let to = (((s + PLACE) / step) as usize).clamp(1, x.len().max(1));
                let part = x.get(((s / step) as usize).min(to - 1)..to).unwrap_or(&[]);
                part.iter().map(|v| *v as f64).sum::<f64>() / part.len().max(1) as f64
            }).collect()
        };
        let (mut pulses, mut changes) = (vec![0f64; starts.len()], vec![0f64; starts.len()]);
        let bands: Vec<Vec<f32>> = (0..BANDS).map(|b| self.levels.iter().map(|l| l[b]).collect()).collect();
        // Steady noise stays near its usual level. That is what the rest is held against.
        let usual: Vec<f32> = bands.iter().map(|b| {
            let mut sorted = b.clone();
            sorted.sort_unstable_by(f32::total_cmp);
            sorted.get(sorted.len() / 2).copied().unwrap_or(0.) + SILENT
        }).collect();
        let all: f32 = usual.iter().sum();
        let steps = |seconds: f64| (seconds / step) as usize;
        for (band, usual) in bands.iter().zip(&usual) {
            let slow = smooth(band, steps(0.5));
            let pulse: Vec<f32> = band.iter().zip(&slow).map(|(v, s)| (v - 2. * s).max(0.) / (usual + all * 0.05)).collect();
            pulses.iter_mut().zip(over(&pulse, step)).for_each(|(p, v)| *p = p.max(v));
            let change: Vec<f32> = smooth(band, steps(0.4)).iter().map(|v| (v / usual + 0.1).ln().max(0.)).collect();
            changes.iter_mut().zip(over(&change, step)).for_each(|(c, v)| *c += v);
        }
        let tones = over(&self.tones(), step * (LONG / 2) as f64);
        let mut places: Vec<(f64, Kind)> = Vec::new();
        // Where no tone or pulse went at all, another example of the rest takes its place.
        let examples = [(&tones, Kind::Tone), (&pulses, Kind::Pulse), (&changes, Kind::Change), (&pulses, Kind::Pulse), (&changes, Kind::Change)];
        for (scores, kind) in examples {
            let free = starts.iter().zip(scores).filter(|(s, score)| (**score > 0. || matches!(kind, Kind::Change)) && places.iter().all(|p| (p.0 - **s).abs() >= PLACE + GAP));
            if let Some((start, _)) = free.max_by(|a, b| a.1.total_cmp(b.1).then(b.0.total_cmp(a.0))).filter(|_| places.len() < 3) {
                places.push((*start, kind));
            }
        }
        places.sort_by(|a, b| a.0.total_cmp(&b.0));
        places
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Tone,
    Pulse,
    Change,
    Whole,
}

impl Kind {
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Kind::Tone => ("tone", "One of the parts where what was taken out comes closest to a held tone. Listen for anything you want to keep."),
            Kind::Pulse => ("pulse", "One of the parts where what was taken out comes closest to short beats. Listen for anything you want to keep."),
            Kind::Change => ("change", "One of the parts where what was taken out differs most from the rest, even if only a little. Listen for anything you want to keep."),
            Kind::Whole => ("whole", "This sound is short, so all of it is here. Listen for anything you want to keep."),
        }
    }
}

/// Reads on to a frame, then takes as many as are asked for.
fn take(reader: &mut Reader, at: &mut u64, from: u64, frames: usize) -> Result<Vec<f32>> {
    let mut block = Vec::new();
    while *at < from {
        let skip = (from - *at).min(1 << 15);
        reader.read(&mut block, skip as usize)?;
        *at += skip;
    }
    reader.read(&mut block, frames)?;
    *at += frames as u64;
    Ok(block)
}

/// Loudness, or minus infinity for silence.
fn loudness(sound: &[f32], format: &Format) -> f64 {
    let mut weigh: Vec<[Biquad; 2]> = (0..format.channels).map(|_| Biquad::loudness(format.rate as f64)).collect();
    let tenth = format.rate as usize / 10;
    let tenths: Vec<f64> = sound.chunks(tenth * format.channels).map(|part| {
        part.chunks_exact(format.channels).flat_map(|frame| frame.iter().zip(&mut weigh).map(|(s, w)| {
            let first = w[0].run(*s as f64);
            w[1].run(first).powi(2)
        }).collect::<Vec<_>>()).sum::<f64>() / tenth as f64
    }).collect();
    let most = tenths.iter().copied().fold(0., f64::max);
    if most == 0. {
        return f64::NEG_INFINITY;
    }
    // The meter leaves out anything under -70 LUFS, which may be all of a quiet recording. So it reads the sound turned up.
    let up = 0.01 / most;
    meter::gated(&tenths.iter().map(|t| t * up).collect::<Vec<_>>()) - meter::db(up)
}

/// Writes the three files and says what is in them. Also gives how many decibels quieter than the original the part taken out is, or nothing if it is only what rounding leaves.
pub fn make(folder: &Path, source: &Path, track: usize, cleaned: &Path, format: &Format, watch: &Watch, seconds: f64) -> Result<(Value, Option<f64>)> {
    let rate = format.rate as f64;
    let (mut before, mut after) = ((Reader::open(source, track, format)?, 0), (Reader::open(cleaned, 0, format)?, 0));
    let mut sounds: [Vec<f32>; 3] = Default::default();
    let mut places = Vec::new();
    for (start, kind) in watch.places(seconds) {
        let (from, frames) = ((start * rate) as u64, (seconds.min(if let Kind::Whole = kind { seconds } else { PLACE }) * rate) as usize);
        let a = take(&mut before.0, &mut before.1, from, frames)?;
        let b = take(&mut after.0, &mut after.1, from, frames)?;
        let gone = a.iter().zip(&b).map(|(a, b)| a - b).collect();
        let (name, reason) = kind.words();
        if !places.is_empty() {
            sounds.iter_mut().for_each(|s| s.resize(s.len() + (GAP * rate) as usize * format.channels, 0.));
        }
        let at = (sounds[0].len() / format.channels) as f64 / rate;
        let length = (a.len() / format.channels) as f64 / rate;
        places.push(json!({"start": round(start), "end": round(start + length), "at": round(at), "kind": name, "reason": reason}));
        // A short fade keeps the cuts from clicking.
        let fade = (rate * 0.005) as usize;
        for (sound, mut part) in sounds.iter_mut().zip([a, b, gone]) {
            let count = part.len() / format.channels;
            for (i, frame) in part.chunks_exact_mut(format.channels).enumerate() {
                let edge = i.min(count - 1 - i);
                if edge < fade {
                    frame.iter_mut().for_each(|s| *s *= (edge as f32 + 0.5) / fade as f32);
                }
            }
            sound.append(&mut part);
        }
    }
    // The louder of two sounds always seems the finer one, so all three play as loud as the original.
    let levels = sounds.each_ref().map(|s| loudness(s, format));
    // Rounding is some 140 dB under the sound it comes from, however quiet that is.
    let quieter = levels.map(|l| (levels[0].is_finite() && l > levels[0] - 100.).then(|| levels[0] - l));
    let mut gains = quieter.map(|q| q.unwrap_or(0.));
    let peak = sounds.iter().zip(gains).map(|(s, g)| s.iter().fold(0f32, |m, v| m.max(v.abs())) as f64 * 10f64.powf(g / 20.)).fold(0., f64::max);
    let over = 20. * (peak / 0.89).max(1.).log10();
    gains.iter_mut().for_each(|g| *g -= over);
    let files = files(folder);
    for ((sound, gain), file) in sounds.iter_mut().zip(gains).zip(&files) {
        let gain = 10f64.powf(gain / 20.) as f32;
        sound.iter_mut().for_each(|s| *s *= gain);
        let mut writer = Writer::create(file, format)?;
        writer.write(sound)?;
        writer.finish()?;
    }
    let named = |values: [Value; 3]| Value::Object(NAMES.iter().map(|n| n.to_string()).zip(values).collect());
    Ok((json!({"files": named(files.map(|f| json!(f))), "gain_db": named(gains.map(|g| json!(round(g)))),
        "seconds": round((sounds[0].len() / format.channels) as f64 / rate), "places": places}), quieter[2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steady noise went, and with it a note, a drum and a swell. Each has to be the pick of its own kind, also when two sides cancel.
    #[test]
    fn each_kind_finds_its_moment() {
        let (rate, seconds) = (48000, 60);
        for channels in [1, 2] {
            let mut watch = Watch::new(&Format { rate, channels, layout: None, seconds: None });
            let mut state = 7u32;
            let mut random = || { state = state.wrapping_mul(1664525).wrapping_add(1013904223); state as f32 / u32::MAX as f32 - 0.5 };
            let gone: Vec<f32> = (0..rate as usize * seconds).map(|i| {
                let t = i as f32 / rate as f32;
                let wave = |hz: f64| (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32;
                let mut s = 0.01 * random() + 0.004 * wave(120.);
                if (31. ..35.).contains(&t) { s += 0.002 * wave(293.7) }
                if (9. ..13.).contains(&t) { s += 0.004 * wave(90.) * (-(t % 0.5) * 25.).exp() }
                if (42. ..47.).contains(&t) { s += 0.02 * random() * ((t - 42.) / 5. * std::f32::consts::PI).sin() }
                s
            }).collect();
            for block in gone.chunks(4099) {
                for c in 0..channels {
                    let side: Vec<f32> = block.iter().map(|s| if c == 0 { *s } else { -s }).collect();
                    watch.push(c, &side, &vec![0.; side.len()]);
                }
            }
            let places = watch.places(seconds as f64);
            assert_eq!(places.len(), 3);
            for (start, kind) in places {
                let (from, to) = match kind { Kind::Tone => (31., 35.), Kind::Pulse => (9., 13.), Kind::Change => (42., 47.), Kind::Whole => panic!() };
                let shared = (start + PLACE).min(to) - start.max(from);
                assert!(shared > 2., "{} was picked at {start}", kind.words().0);
            }
        }
    }

    /// A chord that never stops is no passing sound, but it is still the held tone that went.
    #[test]
    fn a_chord_all_the_way_through_is_a_tone() {
        let mut watch = Watch::new(&Format { rate: 48000, channels: 1, layout: None, seconds: None });
        let mut state = 7u32;
        let gone: Vec<f32> = (0..48000 * 30).map(|i| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let wave = |hz: f64| (std::f64::consts::TAU * hz * i as f64 / 48000.).sin() as f32;
            0.01 * (state as f32 / u32::MAX as f32 - 0.5) + 0.002 * (wave(220.) + wave(277.2) + wave(329.6))
        }).collect();
        watch.push(0, &gone, &vec![0.; gone.len()]);
        assert!(watch.places(30.).iter().any(|p| matches!(p.1, Kind::Tone)));
    }
}
