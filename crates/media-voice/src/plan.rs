//! The editable mix settings: reading them, checking them, and proposing them from measurements.
use crate::{
    audio,
    filter::Biquad,
    media_file,
    meter::{db, lufs, RATE},
    round, Result,
};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Role {
    Voice,
    Music,
    Effects,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Voice => "voice",
            Role::Music => "music",
            Role::Effects => "effects",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Band {
    HighPass(f64),
    Peak { hz: f64, q: f64, db: f64 },
}

impl Band {
    pub fn filter(&self) -> Biquad {
        match *self {
            Band::HighPass(hz) => Biquad::high_pass(RATE as f64, hz),
            Band::Peak { hz, q, db } => Biquad::peak(RATE as f64, hz, q, db),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Duck {
    pub depth: f64,
    /// Seconds.
    pub lookahead: f64,
    pub attack: f64,
    pub hold: f64,
    pub release: f64,
}

/// Which channels feed the track. One-sided recordings are copied to both ears.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Both,
    Left,
    Right,
    /// Both sides together in both ears, for two people on one microphone each.
    Mixed,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub file: PathBuf,
    pub audio_track: usize,
    pub name: String,
    pub role: Role,
    pub start: f64,
    pub mute: bool,
    pub gain: f64,
    pub side: Side,
    /// Decibels moved from the left ear to the right.
    pub balance: f64,
    pub eq: Vec<Band>,
    pub duck: Option<Duck>,
}

pub struct Plan {
    pub tracks: Vec<Track>,
    pub speech: Vec<(f64, f64)>,
    pub target: f64,
    pub ceiling: f64,
    pub gain: Option<f64>,
}

/// A number that must be there, in range, under a name a person can find.
fn read(v: &Value, key: &str, of: &str, low: f64, high: f64) -> Result<f64> {
    v[key].as_f64().filter(|n| (low..=high).contains(n)).ok_or_else(|| format!("{key} for {of} must be between {low} and {high}"))
}

fn read_or(v: &Value, key: &str, of: &str, default: f64, low: f64, high: f64) -> Result<f64> {
    if v[key].is_null() { Ok(default) } else { read(v, key, of, low, high) }
}

impl Track {
    pub fn read(v: &Value, number: usize) -> Result<Track> {
        let role = match v["role"].as_str() {
            Some("voice") => Role::Voice,
            Some("music") => Role::Music,
            Some("effects") => Role::Effects,
            _ => return Err(format!("Track {number} needs a role: voice, music or effects")),
        };
        let file = media_file(&v["file"]).map_err(|e| format!("Track {number}: {e}"))?;
        let name = match &v["name"] {
            Value::Null => file.file_stem().and_then(|n| n.to_str()).unwrap_or("track").to_string(),
            Value::String(n) if !n.trim().is_empty() => n.clone(),
            _ => return Err(format!("The name of track {number} must be text")),
        };
        let audio_track = read_or(v, "audio_track", &name, 0., 0., 63.)? as usize;
        audio::format(&file, audio_track).map_err(|e| format!("{name}: {e}"))?;
        let side = match &v["channels"] {
            Value::Null => Side::Both,
            c => match c.as_str() {
                Some("both") => Side::Both,
                Some("left") => Side::Left,
                Some("right") => Side::Right,
                Some("mixed") => Side::Mixed,
                _ => return Err(format!("channels for {name} must be both, left, right or mixed")),
            },
        };
        let mute = match &v["mute"] {
            Value::Null => false,
            m => m.as_bool().ok_or_else(|| format!("mute for {name} must be true or false"))?,
        };
        let mut eq = Vec::new();
        match &v["eq"] {
            Value::Null => {}
            Value::Array(bands) if bands.len() <= 12 => {
                for b in bands {
                    let of = format!("the EQ of {name}");
                    let hz = read(b, "hz", &of, 20., 20000.)?;
                    eq.push(match b["type"].as_str() {
                        Some("high_pass") => Band::HighPass(hz),
                        Some("peak") => Band::Peak { hz, q: read(b, "q", &of, 0.1, 10.)?, db: read(b, "db", &of, -12., 12.)? },
                        _ => return Err(format!("Each EQ band of {name} must be a high_pass or a peak")),
                    });
                }
            }
            _ => return Err(format!("eq for {name} must be a list of up to 12 bands")),
        }
        let duck = match &v["duck"] {
            Value::Null => None,
            d if d.is_object() => {
                let of = format!("the ducking of {name}");
                let ms = |key: &str, default: f64, low: f64, high: f64| Ok::<f64, String>(read_or(d, key, &of, default, low, high)? / 1000.);
                Some(Duck {
                    depth: read(d, "depth_db", &of, 0., 40.)?,
                    lookahead: ms("lookahead_ms", DUCK.lookahead * 1000., 0., 1000.)?,
                    attack: ms("attack_ms", DUCK.attack * 1000., 5., 5000.)?,
                    hold: ms("hold_ms", DUCK.hold * 1000., 0., 5000.)?,
                    release: ms("release_ms", DUCK.release * 1000., 5., 10000.)?,
                })
            }
            _ => return Err(format!("duck for {name} must hold depth_db, or be null")),
        };
        Ok(Track {
            audio_track,
            role,
            start: read_or(v, "start", &name, 0., 0., 86400.)?,
            mute,
            gain: read_or(v, "gain_db", &name, 0., -60., 30.)?,
            side,
            balance: read_or(v, "balance_db", &name, 0., -24., 24.)?,
            eq,
            duck,
            name,
            file,
        })
    }

    pub fn json(&self) -> Value {
        json!({"name": self.name, "role": self.role.name(), "file": self.file, "audio_track": self.audio_track, "start": self.start,
            "mute": self.mute, "gain_db": round(self.gain), "balance_db": round(self.balance),
            "channels": match self.side { Side::Both => "both", Side::Left => "left", Side::Right => "right", Side::Mixed => "mixed" },
            "eq": self.eq.iter().map(|b| match b {
                Band::HighPass(hz) => json!({"type": "high_pass", "hz": hz}),
                Band::Peak { hz, q, db } => json!({"type": "peak", "hz": hz, "q": q, "db": round(*db)}),
            }).collect::<Vec<_>>(),
            "duck": self.duck.map(|d| json!({"depth_db": round(d.depth), "lookahead_ms": round(d.lookahead * 1000.), "attack_ms": round(d.attack * 1000.),
                "hold_ms": round(d.hold * 1000.), "release_ms": round(d.release * 1000.)}))})
    }
}

impl Plan {
    pub fn read(v: &Value) -> Result<Plan> {
        let list = v["tracks"].as_array().filter(|t| !t.is_empty() && t.len() <= 64).ok_or("The mix settings need 1 to 64 tracks")?;
        let tracks = list.iter().enumerate().map(|(i, t)| Track::read(t, i + 1)).collect::<Result<Vec<_>>>()?;
        let mut speech: Vec<(f64, f64)> = Vec::new();
        match &v["speech"] {
            Value::Null => {}
            Value::Array(list) => {
                for s in list {
                    let (from, to) = (s[0].as_f64().unwrap_or(-1.), s[1].as_f64().unwrap_or(-1.));
                    if from < speech.last().map_or(0., |l| l.1) || to <= from {
                        return Err("Each speech range needs a start and a later end, in order and without overlap".into());
                    }
                    speech.push((from, to));
                }
            }
            _ => return Err("speech must be a list of start and end times".into()),
        }
        let master = &v["master"];
        Ok(Plan {
            tracks,
            speech,
            target: read(master, "target_lufs", "the master", -31., -9.)?,
            ceiling: read(master, "true_peak", "the master", -9., -0.5)?,
            gain: if master["gain_db"].is_null() { None } else { Some(read(master, "gain_db", "the master", -60., 40.)?) },
        })
    }

    pub fn json(&self) -> Value {
        json!({"version": 1, "tracks": self.tracks.iter().map(Track::json).collect::<Vec<_>>(),
            "speech": self.speech.iter().map(|s| json!([round(s.0), round(s.1)])).collect::<Vec<_>>(),
            "master": {"target_lufs": self.target, "true_peak": self.ceiling, "gain_db": self.gain}})
    }
}

const DUCK: Duck = Duck { depth: 0., lookahead: 0.06, attack: 0.15, hold: 0.35, release: 0.6 };

/// Gain over time that dips a track under speech, as (seconds, decibels) points with straight lines between.
pub fn automation(duck: &Duck, speech: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut points: Vec<(f64, f64)> = Vec::new();
    if duck.depth <= 0. {
        return points;
    }
    let mut dips: Vec<(f64, f64)> = Vec::new();
    for (from, to) in speech {
        let (down, up) = ((from - duck.lookahead).max(0.), to + duck.hold);
        match dips.last_mut() {
            // Too short a gap to come back up and down again without pumping.
            Some(last) if down - duck.attack < last.1 + duck.release => last.1 = last.1.max(up),
            _ => dips.push((down, up)),
        }
    }
    for (down, up) in dips {
        if down <= duck.attack {
            points.push((0., -duck.depth));
        } else {
            points.push((down - duck.attack, 0.));
        }
        points.push((down, -duck.depth));
        points.push((up, -duck.depth));
        points.push((up + duck.release, 0.));
    }
    points
}

/// What one twentieth of a second is made of: ear-weighted power per channel, and plain power per range.
#[derive(Clone, Copy, Default)]
pub struct Block {
    pub ears: [f64; 2],
    pub weighted: f64,
    pub mono: f64,
    pub ranges: [f64; RANGES],
}

pub const RANGES: usize = 4;
/// Rumble, warmth, body and clarity, in Hz.
pub const EDGES: [(f64, f64); RANGES] = [(20., 50.), (160., 380.), (600., 1500.), (2000., 5000.)];
/// Blocks per second.
pub const PACE: f64 = 20.;

pub struct Heard {
    pub blocks: Vec<Block>,
}

fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = v.fold((0., 0), |s, x| (s.0 + x, s.1 + 1));
    sum / n.max(1) as f64
}

fn quantile(mut v: Vec<f64>, share: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len().max(1) - 1) as f64 * share) as usize).copied().unwrap_or(-120.)
}

impl Heard {
    /// Which blocks hold sound that matters: for a voice, speech rather than its background.
    pub fn active(&self) -> Vec<bool> {
        let levels: Vec<f64> = self.blocks.iter().map(|b| lufs(b.weighted)).collect();
        let (low, high) = (quantile(levels.clone(), 0.1), quantile(levels.clone(), 0.95));
        if high < -60. {
            return vec![false; levels.len()];
        }
        // Noise under a voice sits at `low`. Without pauses, low is speech too and the second limit rules.
        let limit = (low + 9.).min(high - 8.).max(high - 28.);
        levels.iter().map(|l| *l > limit).collect()
    }

    fn at(&self, i: usize) -> Block {
        self.blocks.get(i).copied().unwrap_or_default()
    }

    fn level(&self, on: &[bool]) -> f64 {
        lufs(mean(self.blocks.iter().zip(on).filter(|b| *b.1).map(|b| b.0.weighted)))
    }
}

/// Speech ranges from every voice together, with clicks dropped and breaths bridged.
pub fn speech(voices: &[Vec<bool>]) -> Vec<(f64, f64)> {
    let count = voices.iter().map(Vec::len).max().unwrap_or(0);
    let mut ranges: Vec<(f64, f64)> = Vec::new();
    let on = |i: usize| voices.iter().any(|v| v.get(i).copied().unwrap_or(false));
    let mut from = None;
    for i in 0..=count {
        match (on(i), from) {
            (true, None) => from = Some(i),
            (false, Some(f)) => {
                let (a, b) = (f as f64 / PACE, i as f64 / PACE);
                match ranges.last_mut() {
                    Some(last) if a - last.1 < 0.35 => last.1 = b,
                    _ => ranges.push((a, b)),
                }
                from = None;
            }
            _ => {}
        }
    }
    ranges.retain(|r| r.1 - r.0 >= 0.15);
    ranges
}

pub struct Wishes {
    /// Decibels the voice should lead the music by, during speech and between it.
    pub lead: f64,
    pub rest: f64,
    pub ducking: bool,
    pub eq: bool,
}

/// Proposes settings, and says in plain words what they do.
pub fn propose(plan: &mut Plan, heard: &[Heard], active: &[Vec<bool>], wishes: &Wishes) -> (Vec<String>, Vec<String>) {
    let (mut notes, mut warnings) = (Vec::new(), Vec::new());
    let voices: Vec<usize> = (0..heard.len()).filter(|i| plan.tracks[*i].role == Role::Voice && active[*i].iter().any(|a| *a)).collect();
    for (i, t) in plan.tracks.iter_mut().enumerate() {
        if active[i].iter().all(|a| !a) {
            warnings.push(format!("{} is silent or very quiet nearly all the way through, so no change is suggested for it.", t.name));
        } else if t.role == Role::Voice {
            center(t, &heard[i], &active[i], &mut notes, &mut warnings);
        }
    }
    // The voice that speaks most stays where it is, and everything else is set against it.
    let Some(lead) = voices.iter().copied().max_by_key(|i| active[*i].iter().filter(|a| **a).count()) else {
        warnings.push("No voice track has enough sound to measure, so no changes to the tracks are suggested.".into());
        return (notes, warnings);
    };
    let voice = heard[lead].level(&active[lead]) + side_gain(&plan.tracks[lead]);
    let main = plan.tracks[lead].name.clone();
    for i in &voices {
        let t = &mut plan.tracks[*i];
        let off = voice - heard[*i].level(&active[*i]) - side_gain(t);
        if *i != lead && off.abs() >= 1. {
            t.gain = off.clamp(-24., 24.);
            notes.push(format!("{}: {:+.1} dB, to bring it closer to the level of {main}.", t.name, t.gain));
        }
        if wishes.eq {
            tone(t, &heard[*i], &active[*i], &mut notes);
        }
        let quiet = quantile(heard[*i].blocks.iter().map(|b| lufs(b.weighted)).collect(), 0.1);
        let gap = heard[*i].level(&active[*i]) - quiet;
        if gap < 25. && quiet > -60. {
            warnings.push(format!("The quieter moments of {} are only {gap:.0} dB below the rest. Listen to them.", t.name));
        }
    }
    let blocks = heard.iter().map(|h| h.blocks.len()).max().unwrap_or(0);
    let mut talking = vec![false; blocks];
    for (a, b) in &plan.speech {
        let end = ((b * PACE) as usize).min(blocks);
        talking[((a * PACE) as usize).min(end)..end].fill(true);
    }
    let speaking = mean((0..blocks).filter(|i| talking[*i]).map(|i| voices.iter().map(|v| heard[*v].at(i).ranges[3]).sum()));
    let beds: Vec<usize> = (0..heard.len()).filter(|i| plan.tracks[*i].role != Role::Voice && active[*i].iter().any(|a| *a)).collect();
    // Several beds share the room under the voice.
    let music = beds.iter().filter(|i| plan.tracks[**i].role == Role::Music).count().max(1) as f64;
    for i in beds {
        let (t, h) = (&mut plan.tracks[i], &heard[i]);
        // Judge a loud chorus, not the average: louder than four fifths of the seconds that hold sound.
        let loud = |talk: bool| {
            let part: Vec<f64> = (0..h.blocks.len()).filter(|b| talking[*b] == talk && active[i][*b]).map(|b| h.blocks[b].weighted).collect();
            let seconds: Vec<f64> = part.chunks(PACE as usize).map(|c| lufs(mean(c.iter().copied()))).collect();
            (!seconds.is_empty()).then(|| quantile(seconds, 0.8))
        };
        let (under, between) = (loud(true), loud(false));
        let share = if t.role == Role::Music { 10. * music.log10() } else { 0. };
        let (lead_by, rest_by, most) = match t.role {
            Role::Music => (wishes.lead + share, wishes.rest + share, 12.),
            // Effects are part of the story, so they may come closer and are barely ducked.
            _ => (wishes.lead * 0.5, 0., 4.),
        };
        let cut = |level: Option<f64>, by: f64| level.map_or(0., |l| (l + by - voice).max(0.));
        let steady = cut(between, rest_by);
        let needed = cut(under, lead_by);
        let depth = if wishes.ducking { (needed - steady).clamp(0., most) } else { 0. };
        let gain = -steady.max(needed - depth);
        if gain <= -1. {
            t.gain = gain.max(-40.);
            notes.push(format!("{}: {:+.1} dB, to sit further behind the voice.", t.name, t.gain));
        }
        if depth >= 1. {
            t.duck = Some(Duck { depth, ..DUCK });
            notes.push(format!("{}: a further {depth:.1} dB quieter while a voice track has sound.", t.name));
        }
        // Room for consonants, only where the music truly competes with them.
        let clash = mean((0..h.blocks.len()).filter(|b| talking[*b]).map(|b| h.blocks[b].ranges[3]));
        let over = db(clash) + t.gain - t.duck.map_or(0., |d| d.depth) - (db(speaking) - 18.);
        if wishes.eq && t.role == Role::Music && under.is_some() && over > 0. {
            let cut = -(1. + over / 3.).min(3.);
            t.eq.push(Band::Peak { hz: 2800., q: 0.7, db: cut });
            notes.push(format!("{}: {cut:.1} dB around 2.8 kHz, to leave room for the voice.", t.name));
        }
    }
    (notes, warnings)
}

/// Loudness gained or lost by feeding both ears the same sound.
fn side_gain(t: &Track) -> f64 {
    if t.side == Side::Both { 0. } else { 10. * 2f64.log10() }
}

fn center(t: &mut Track, h: &Heard, on: &[bool], notes: &mut Vec<String>, warnings: &mut Vec<String>) {
    let ear = |e: usize| db(mean(h.blocks.iter().zip(on).filter(|b| *b.1).map(|b| b.0.ears[e])));
    let (left, right) = (ear(0), ear(1));
    let apart = right - left;
    // A fifth of a second is a short word. Whether one ear holds that much beyond its own background,
    // while leading the other by some decibels.
    let word = (PACE / 5.) as usize;
    let floors = [0, 1].map(|e| quantile(h.blocks.iter().map(|b| db(b.ears[e])).collect(), 0.1));
    let speaks = |e: usize, lead: f64| h.blocks.windows(word).any(|w| w.iter().all(|b| {
        let level = db(b.ears[e]);
        level > (floors[e] + 10.).max(left.max(right) - 40.) && level > db(b.ears[1 - e]) + lead
    }));
    let mono = db(mean(h.blocks.iter().zip(on).filter(|b| *b.1).map(|b| b.0.mono)));
    let both = db(mean(h.blocks.iter().zip(on).filter(|b| *b.1).map(|b| (b.0.ears[0] + b.0.ears[1]) / 2.)));
    let far = apart.abs() > 20.;
    let (loud, soft) = if apart > 0. { ("right", "left") } else { ("left", "right") };
    if speaks(0, 10.) && speaks(1, 10.) && mono > both - 10. {
        t.side = Side::Mixed;
        notes.push(format!("{}: its left and right sides are each louder at different times, so both now play in the middle.", t.name));
    } else if far && speaks((apart < 0.) as usize, f64::NEG_INFINITY) {
        // It may be a copy or it may be somebody speaking under the other side, so keep it.
        t.side = Side::Mixed;
        notes.push(format!("{}: its {loud} side is over 20 dB louder, but the {soft} side holds sound too, so both now play in the middle.", t.name));
    } else if far {
        t.side = if apart > 0. { Side::Right } else { Side::Left };
        notes.push(format!("{}: its {loud} side is over 20 dB louder, so that side now plays in both ears and the {soft} side is left out.", t.name));
    } else if apart.abs() >= 1. {
        t.balance = -apart;
        notes.push(format!("{}: its {loud} side is {:.1} dB louder, so the two sides were evened out.", t.name, apart.abs()));
    }
    if t.side == Side::Both && mono < both - 6. {
        warnings.push(format!("{} gets at least 6 dB quieter when its two sides play as one, as on some phones. Listen to it that way, or use one side only.", t.name));
    }
}

/// Small corrections toward the long-term balance of ordinary speech (after Byrne and others, 1994).
fn tone(t: &mut Track, h: &Heard, on: &[bool], notes: &mut Vec<String>) {
    let range = |r: usize| db(mean(h.blocks.iter().zip(on).filter(|b| *b.1).map(|b| b.0.ranges[r])));
    let body = range(2);
    if range(0) > body - 12. {
        t.eq.push(Band::HighPass(75.));
        notes.push(format!("{}: turned down below 75 Hz.", t.name));
    }
    let warmth = range(1) - body - 4.;
    if warmth > 3.5 {
        let cut = -((warmth - 1.) / 2.).min(3.);
        t.eq.push(Band::Peak { hz: 250., q: 0.8, db: cut });
        notes.push(format!("{}: {cut:.1} dB around 250 Hz.", t.name));
    }
    let clarity = range(3) - body + 9.;
    if clarity < -3.5 {
        let lift = ((-clarity - 1.) / 2.).min(3.);
        t.eq.push(Band::Peak { hz: 3200., q: 0.8, db: lift });
        notes.push(format!("{}: {lift:+.1} dB around 3.2 kHz.", t.name));
    } else if clarity > 6. {
        let cut = -((clarity - 4.) / 2.).min(3.);
        t.eq.push(Band::Peak { hz: 3200., q: 0.8, db: cut });
        notes.push(format!("{}: {cut:.1} dB around 3.2 kHz.", t.name));
    }
}
