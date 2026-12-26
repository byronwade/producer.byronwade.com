//! Loudness and flat tops of one sound track, in short steps.
use crate::{video::Range, Result};
use media_core::ff;
use std::{io::Read, path::Path, process::Stdio};

const RATE: usize = 48000;
/// Steps of a fiftieth of a second.
pub const STEP: f64 = 0.02;
const COUNT: usize = (RATE as f64 * STEP) as usize;

#[derive(Clone, Copy, Default)]
pub struct Step {
    /// Average level of the loudest channel, in dB below full scale.
    pub level: f64,
    /// Samples stuck at full scale or past it, out of all in the step.
    pub stuck: f64,
}

/// Every step of a track up to where its sound ends, which can be nowhere at all.
pub fn read(file: &Path, track: usize, channels: usize, range: Range) -> Result<Vec<Step>> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "1"]);
    range.seek(&mut c);
    ff::input(&mut c, file);
    c.args(["-map", &format!("0:a:{track}"), "-af", "aresample=48000:async=1:first_pts=0"]);
    c.args(["-f", "f32le", "-"]).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(ff::missing)?;
    let mut pipe = child.stdout.take().unwrap();
    let mut bytes = vec![0u8; COUNT * channels * 4];
    let mut steps = Vec::new();
    let (mut last, mut run) = (vec![0f32; channels], vec![0u32; channels]);
    while pipe.read_exact(&mut bytes).is_ok() {
        let (mut power, mut stuck) = (vec![0f64; channels], vec![0u32; channels]);
        for moment in bytes.chunks_exact(channels * 4) {
            for (side, x) in moment.chunks_exact(4).enumerate() {
                let x = f32::from_le_bytes(x.try_into().unwrap());
                power[side] += (x as f64).powi(2);
                // Loud peaks touch the top once. Clipped ones stay flat there, or decode to more than it.
                run[side] = if x.abs() >= 0.999 && (x - last[side]).abs() < 4e-5 { run[side] + 1 } else { 0 };
                last[side] = x;
                stuck[side] += (run[side] >= 2 || x.abs() > 1.0001) as u32;
            }
        }
        steps.push(Step {
            level: (10. * (power.iter().copied().fold(0., f64::max) / COUNT as f64 + 1e-12).log10()).max(-120.),
            stuck: stuck.iter().copied().max().unwrap_or(0) as f64 / COUNT as f64,
        });
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err("The sound could not be read to the end".into());
    }
    Ok(steps)
}
