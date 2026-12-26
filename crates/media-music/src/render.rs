//! Join the chosen parts at matched phase and write the result.
use crate::{audio::{encode, real_speed, Store}, listen::Heard, plan::{Bars, Join}, Result};
use std::path::Path;

/// The join in samples: `from` and `to` are the same musical moment, just before the downbeat.
#[derive(Clone, Copy, Debug)]
pub struct Splice {
    pub from: i64,
    pub to: i64,
    /// How far the beat list was off between the two places, in seconds.
    pub lag: f64,
    /// How alike the two waveforms are across the fade, -1 to 1.
    pub match_: f64,
}

fn alike(a: &[f32], b: &[f32]) -> f64 {
    let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64, *y as f64);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab / (aa * bb).sqrt().max(1e-9)
}

/// Line the two places up: first by their attacks, then by the wave itself.
pub fn splice(store: &mut Store, heard: &Heard, bars: &Bars, join: &Join, fade: i64) -> Result<Splice> {
    let (rate, channels) = (store.format.rate as f64, store.format.channels);
    let (a, b) = (bars.time(join.from), bars.time(join.to));
    let beat = (bars.time(join.from) - bars.time(join.from - 1)) / 4.;
    let coarse = heard.lag(a, b, beat.min(0.6), 0.03);
    // 3 ms is too small to hear as timing, and enough to bring most of the wave into phase.
    let reach = (rate * 0.003) as i64;
    let lead = (rate * 0.008) as i64;
    let (p, q) = ((a * rate).round() as i64 - lead, ((b + coarse) * rate).round() as i64 - lead);
    let around = fade + lead * 4;
    let one = store.read(p - fade, around as usize)?;
    let two = store.read(q - fade - reach, (around + 2 * reach) as usize)?;
    let (match_, fine) = (-reach..=reach).map(|k| {
        let score = alike(&one, &two[(k + reach) as usize * channels..]);
        (score - 0.05 * (k as f64 / reach as f64).abs(), k)
    }).max_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
    let fine = if match_ > 0.3 { fine } else { 0 };
    let to = q + fine;
    let edge = (fade as usize * channels).min(one.len());
    let match_ = alike(&one[..edge], &two[(fine + reach) as usize * channels..][..edge]);
    Ok(Splice { from: p, to, lag: coarse + fine as f64 / rate, match_ })
}

pub fn write(file: &Path, store: &mut Store, splices: &[Splice], fade: i64, speed: f64) -> Result<f64> {
    let format = store.format.clone();
    encode(file, &format, speed, |send| {
        let mut at = 0i64;
        let play = |store: &mut Store, mut at: i64, end: i64, send: &mut dyn FnMut(&[f32]) -> Result<()>| {
            while at < end {
                let n = (end - at).min(1 << 16);
                send(&store.read(at, n as usize)?)?;
                at += n;
            }
            Ok::<(), String>(())
        };
        for s in splices {
            play(store, at, s.from - fade, send)?;
            let (one, two) = (store.read(s.from - fade, fade as usize)?, store.read(s.to - fade, fade as usize)?);
            let mixed: Vec<f32> = one.iter().zip(&two).enumerate().map(|(i, (a, b))| {
                let x = ((i / format.channels) as f64 + 0.5) / fade as f64 * std::f64::consts::FRAC_PI_2;
                // Equal power for unlike sounds, equal gain for the same one, and level in between.
                let (down, up) = (x.cos().powi(2), x.sin().powi(2));
                let r = s.match_.clamp(0., 1.);
                let level = (down * down + up * up + 2. * r * down * up).sqrt();
                (*a as f64 * down / level + *b as f64 * up / level) as f32
            }).collect();
            send(&mixed)?;
            at = s.to;
        }
        let end = store.frames;
        play(store, at, end, send)
    })?;
    Ok(real_speed(format.rate, speed))
}
