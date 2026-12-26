//! Reading the tracks together, and playing the settings back on them.
use crate::{
    audio::{self, Format, Reader},
    filter::Biquad,
    master::Scratch,
    meter::{db, lufs, Weigh, RATE},
    plan::{automation, Block, Heard, Plan, Role, Side, Track, EDGES, PACE},
    Result,
};
use std::path::Path;

/// One track as 48 kHz stereo, starting at its place on the timeline.
struct Feed {
    reader: Reader,
    wait: usize,
    mono: bool,
    held: Vec<f32>,
}

impl Feed {
    fn open(track: &Track) -> Result<Feed> {
        let native = audio::format(&track.file, track.audio_track)?;
        let mono = native.channels == 1;
        let layout = Some(if mono { "mono" } else { "stereo" }.into());
        let format = Format { rate: RATE as u32, channels: native.channels.min(2), layout, seconds: native.seconds };
        let reader = Reader::open(&track.file, track.audio_track, &format)?;
        Ok(Feed { reader, wait: (track.start * RATE as f64).round() as usize, mono, held: Vec::new() })
    }

    /// Up to `frames` stereo frames. Fewer means the track has ended.
    fn read(&mut self, into: &mut Vec<f32>, frames: usize) -> Result<()> {
        into.clear();
        let wait = self.wait.min(frames);
        self.wait -= wait;
        into.resize(wait * 2, 0.);
        if wait < frames {
            self.reader.read(&mut self.held, frames - wait)?;
            if self.mono { into.extend(self.held.iter().flat_map(|s| [*s, *s])) } else { into.extend_from_slice(&self.held) }
        }
        Ok(())
    }
}

pub fn listen(track: &Track) -> Result<Heard> {
    let mut feed = Feed::open(track)?;
    let size = (RATE as f64 / PACE) as usize;
    let mut weigh = [Weigh::new(), Weigh::new()];
    // Splitting with filters is cheaper than spectra, and close enough for gentle EQ.
    let mut split: Vec<[Biquad; 4]> = EDGES.iter().map(|(low, high)| {
        let (a, b) = (Biquad::high_pass(RATE as f64, *low), Biquad::low_pass(RATE as f64, *high));
        [a.clone(), a, b.clone(), b]
    }).collect();
    let (mut samples, mut blocks) = (Vec::new(), Vec::new());
    loop {
        feed.read(&mut samples, size)?;
        if samples.is_empty() {
            return Ok(Heard { blocks });
        }
        let mut b = Block::default();
        for f in samples.chunks_exact(2) {
            let ears = [weigh[0].power(&[f[0]]), weigh[1].power(&[f[1]])];
            b.ears[0] += ears[0];
            b.ears[1] += ears[1];
            let mono = (f[0] as f64 + f[1] as f64) / 2.;
            b.mono += mono * mono;
            for (sum, s) in b.ranges.iter_mut().zip(&mut split) {
                *sum += s.iter_mut().fold(mono, |x, f| f.run(x)).powi(2);
            }
        }
        let n = (samples.len() / 2) as f64;
        b.weighted = (b.ears[0] + b.ears[1]) / n;
        b.ears = b.ears.map(|v| v / n);
        b.mono /= n;
        b.ranges = b.ranges.map(|v| v / n);
        blocks.push(b);
    }
}

struct Strip<'a> {
    name: &'a str,
    feed: Feed,
    role: Role,
    side: Side,
    gains: [f64; 2],
    filters: [Vec<Biquad>; 2],
    points: Vec<(f64, f64)>,
    place: usize,
    samples: Vec<f32>,
    ended: bool,
}

impl Strip<'_> {
    /// Ducking gain in decibels at a time that only moves forward.
    fn dip(&mut self, time: f64) -> f64 {
        while self.points.get(self.place).is_some_and(|p| p.0 <= time) {
            self.place += 1;
        }
        match (self.place.checked_sub(1).map(|i| self.points[i]), self.points.get(self.place)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (time - a.0) / (b.0 - a.0),
            _ => 0.,
        }
    }
}

/// How the voice stands against everything else, measured on the mixed tracks.
#[derive(Default)]
pub struct Stand {
    lead: Vec<f64>,
    voice: (f64, usize),
    beds: (f64, usize),
    between: (f64, usize),
    ears: [f64; 2],
}

impl Stand {
    pub fn json(&self) -> serde_json::Value {
        use crate::round;
        let some = |v: (f64, usize)| (v.1 > 0 && v.0 > 0.).then(|| round(lufs(v.0 / v.1 as f64)));
        let mut lead = self.lead.clone();
        lead.sort_by(f64::total_cmp);
        let heard = self.beds.0 > 0. && self.voice.0 > 0.;
        let at = |s: f64| lead.get(((lead.len().max(1) - 1) as f64 * s) as usize).filter(|_| heard).map(|v| round(v.min(99.)));
        let masked = lead.iter().filter(|l| **l < 6.).count() as f64 / lead.len().max(1) as f64;
        serde_json::json!({
            "voice_over_rest_db": heard.then(|| round(db(self.voice.0) - db(self.beds.0))),
            "voice_over_rest_worst_tenth_db": at(0.1),
            "speech_at_risk": if heard { serde_json::json!(round(masked)) } else { serde_json::Value::Null },
            "voice_lufs": some(self.voice), "rest_in_speech_lufs": some(self.beds), "rest_between_lufs": some(self.between),
            "right_minus_left_db": round(db(self.ears[1]) - db(self.ears[0])),
        })
    }
}

pub struct Stems<'a> {
    pub folder: &'a Path,
    pub files: Vec<std::path::PathBuf>,
}

pub struct Mixed {
    pub stand: Stand,
    pub seconds: f64,
    /// Tracks whose sound could not all be read, and why.
    pub troubles: Vec<String>,
}

/// Mixes the tracks into a scratch file. Plain means every track as it is, for a fair "before".
pub fn mix(plan: &Plan, plain: bool, out: &mut Scratch, stems: Option<&mut Stems>) -> Result<Mixed> {
    let mut strips = Vec::new();
    for t in plan.tracks.iter().filter(|t| plain || !t.mute) {
        let by = |db: f64| 10f64.powf(db / 20.);
        strips.push(Strip {
            name: &t.name,
            feed: Feed::open(t)?,
            role: t.role,
            side: if plain { Side::Both } else { t.side },
            gains: if plain { [1.; 2] } else { [by(t.gain - t.balance / 2.), by(t.gain + t.balance / 2.)] },
            filters: std::array::from_fn(|_| if plain { Vec::new() } else { t.eq.iter().map(|b| b.filter()).collect() }),
            points: t.duck.as_ref().filter(|_| !plain).map(|d| automation(d, &plan.speech)).unwrap_or_default(),
            place: 0,
            samples: Vec::new(),
            ended: false,
        });
    }
    let mut writers = Vec::new();
    if let Some(stems) = stems {
        for role in [Role::Voice, Role::Music, Role::Effects] {
            if plan.tracks.iter().any(|t| t.role == role && !t.mute) {
                let file = stems.folder.join(format!("stem-{}.wav", role.name()));
                writers.push((role, audio::Writer::create(&file, &crate::master::STEREO)?));
                stems.files.push(file);
            }
        }
    }
    const SIZE: usize = RATE / 10;
    /// Frames between new ducking values: a millisecond.
    const STEP: usize = RATE / 1000;
    let (mut frame, mut stand, mut range) = (0usize, Stand::default(), 0);
    let mut weigh = [Weigh::new(), Weigh::new()];
    let mut ears = [Weigh::new(), Weigh::new()];
    loop {
        let mut frames = 0;
        for s in strips.iter_mut().filter(|s| !s.ended) {
            s.feed.read(&mut s.samples, SIZE)?;
            s.ended = s.samples.len() < SIZE * 2;
            frames = frames.max(s.samples.len() / 2);
        }
        if frames == 0 {
            break;
        }
        let mut buses = [vec![0f32; frames * 2], vec![0f32; frames * 2], vec![0f32; frames * 2]];
        for s in &mut strips {
            let mut samples = std::mem::take(&mut s.samples);
            let bus = &mut buses[s.role as usize];
            for (n, part) in samples.chunks_mut(STEP * 2).enumerate() {
                let time = |step: usize| (frame + step * STEP) as f64 / RATE as f64;
                let (from, to) = if s.points.is_empty() { (1., 1.) } else { (10f64.powf(s.dip(time(n)) / 20.), 10f64.powf(s.dip(time(n + 1)) / 20.)) };
                for (i, f) in part.chunks_exact(2).enumerate() {
                    let dip = from + (to - from) * i as f64 / STEP as f64;
                    let ears = match s.side {
                        Side::Both => [f[0], f[1]],
                        Side::Left => [f[0]; 2],
                        Side::Right => [f[1]; 2],
                        Side::Mixed => [f[0] + f[1]; 2],
                    };
                    for e in 0..2 {
                        let y = s.filters[e].iter_mut().fold(ears[e] as f64, |x, f| f.run(x));
                        bus[(n * STEP + i) * 2 + e] += (y * s.gains[e] * dip) as f32;
                    }
                }
            }
            samples.clear();
            s.samples = samples;
        }
        for (role, w) in &mut writers {
            w.write(&buses[*role as usize])?;
        }
        let [voice, music, effects] = &mut buses;
        music.iter_mut().zip(effects).for_each(|(m, e)| *m += *e);
        let power = |w: &mut Weigh, b: &[f32]| b.chunks_exact(2).map(|f| w.power(f)).sum::<f64>() / frames as f64;
        let (loud, rest) = (power(&mut weigh[0], voice), power(&mut weigh[1], music));
        voice.iter_mut().zip(music).for_each(|(v, m)| *v += *m);
        for e in 0..2 {
            stand.ears[e] += voice.chunks_exact(2).map(|f| ears[e].power(&f[e..e + 1])).sum::<f64>();
        }
        // Sort this tenth of a second into speech or pause, leaving out the ones with both.
        let (a, b) = (frame as f64 / RATE as f64, (frame + frames) as f64 / RATE as f64);
        while plan.speech.get(range).is_some_and(|r| r.1 <= a) {
            range += 1;
        }
        match plan.speech.get(range) {
            Some(r) if r.0 <= a && r.1 >= b => {
                stand.lead.push(db(loud) - db(rest));
                stand.voice = (stand.voice.0 + loud, stand.voice.1 + 1);
                stand.beds = (stand.beds.0 + rest, stand.beds.1 + 1);
            }
            Some(r) if r.0 < b => {}
            _ => stand.between = (stand.between.0 + rest, stand.between.1 + 1),
        }
        out.write(voice)?;
        frame += frames;
    }
    writers.into_iter().try_for_each(|(_, w)| w.finish())?;
    let troubles = strips.iter().filter_map(|s| Some(format!("{}: {}", s.name, s.feed.reader.trouble.as_ref()?))).collect();
    Ok(Mixed { stand, seconds: frame as f64 / RATE as f64, troubles })
}

