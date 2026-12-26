//! Writing a camera's sound on the reference's timeline, with its clock error removed.
use crate::{
    audio::{self, Info},
    ff,
    sync::Line,
    Result,
};
use std::{io::Write, path::Path, process::Stdio};

const PHASES: usize = 1024;

/// Windowed-sinc interpolation between samples.
pub struct Kernel {
    taps: usize,
    table: Vec<f32>,
}

impl Kernel {
    pub fn new(taps: usize) -> Kernel {
        let half = taps as f64 / 2.;
        let mut table = Vec::with_capacity(taps * (PHASES + 1));
        for phase in 0..=PHASES {
            let row = (0..taps).map(|i| {
                let x = i as f64 - (half - 1.) - phase as f64 / PHASES as f64;
                let sinc = if x.abs() < 1e-9 { 1. } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let edge = (std::f64::consts::PI * x / (2. * half)).cos().max(0.);
                sinc * edge * edge
            });
            let row: Vec<f64> = row.collect();
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / sum) as f32));
        }
        Kernel { taps, table }
    }

    /// First sample used, and the weights from there on.
    pub fn at(&self, position: f64, weights: &mut [f32]) -> i64 {
        let whole = position.floor();
        let phase = (position - whole) * PHASES as f64;
        let row = (phase as usize).min(PHASES - 1);
        let mix = (phase - row as f64) as f32;
        let (a, b) = self.table[row * self.taps..(row + 2) * self.taps].split_at(self.taps);
        for ((w, a), b) in weights.iter_mut().zip(a).zip(b) {
            *w = a + (b - a) * mix;
        }
        whole as i64 - (self.taps as i64 / 2 - 1)
    }
}

const RATE: u32 = 48000;
const TAPS: usize = 32;

/// Writes `seconds` of sound starting at the reference's time zero.
pub fn aligned(source: &Info, track: usize, channels: usize, line: Line, seconds: f64, target: &Path) -> Result<()> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-n", "-f", "f32le", "-ar", &RATE.to_string()]);
    c.args(["-ac", &channels.to_string(), "-i", "pipe:0", "-c:a", "pcm_s24le", "-rf64", "auto"]).arg(target);
    let mut child = c.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let mut pipe = std::io::BufWriter::with_capacity(1 << 18, child.stdin.take().unwrap());

    let kernel = Kernel::new(TAPS);
    let mut weights = [0f32; TAPS];
    let total = (seconds * RATE as f64).round() as u64;
    // `held` starts at source frame `first`; frames before the file are silence.
    let (mut held, mut first, mut next) = (vec![0f32; TAPS * channels], -(TAPS as i64), 0u64);
    let mut frame = vec![0f32; channels];
    let mut feed = |samples: &[f32]| -> Result<()> {
        held.extend_from_slice(samples);
        let end = first + (held.len() / channels) as i64;
        while next < total {
            let position = line.camera(next as f64 / RATE as f64) * RATE as f64;
            if position >= (end - TAPS as i64) as f64 {
                break;
            }
            frame.fill(0.);
            if position > -(TAPS as f64) / 2. {
                let from = kernel.at(position, &mut weights);
                let at = (from - first) as usize * channels;
                for (w, samples) in weights.iter().zip(held[at..].chunks_exact(channels)) {
                    for (out, s) in frame.iter_mut().zip(samples) {
                        *out += w * s;
                    }
                }
            }
            for v in &frame {
                pipe.write_all(&v.to_le_bytes()).map_err(|e| e.to_string())?;
            }
            next += 1;
        }
        let needed = (line.camera(next as f64 / RATE as f64) * RATE as f64) as i64 - TAPS as i64;
        let spare = (needed - first).clamp(0, (held.len() / channels) as i64);
        held.drain(..spare as usize * channels);
        first += spare;
        Ok(())
    };
    let mut result = audio::decode(source, track, RATE, channels, &mut feed);
    let silence = vec![0f32; RATE as usize * channels];
    let mut left = seconds + line.camera(seconds).abs() + 2.;
    while result.is_ok() && left > 0. {
        result = feed(&silence);
        left -= 1.;
    }
    let flushed = pipe.flush();
    drop(pipe);
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let log = String::from_utf8_lossy(&out.stderr);
    // FFmpeg's own words say more than the broken pipe they cause.
    match (log.lines().last(), result) {
        (Some(said), _) if !out.status.success() => Err(said.to_string()),
        (_, Err(e)) => Err(e),
        _ if flushed.is_err() || !out.status.success() => Err("Check the free disk space.".into()),
        _ => Ok(()),
    }
}
