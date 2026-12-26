//! Reading sound through FFmpeg.
use crate::{ff, whole, Result};
use serde_json::Value;
use std::{io::Read, path::Path, process::Stdio};

#[derive(Clone, Copy)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
    /// Which speakers the channels belong to, as WAV files number them. Zero when there is nothing to say.
    pub speakers: u32,
}

impl Format {
    pub fn stereo(rate: u32) -> Format {
        Format { rate, channels: 2, speakers: 0 }
    }
}

/// Without this a new file of three or more channels is taken for some other layout and mixed wrongly.
fn speakers(layout: &str) -> u32 {
    match layout {
        "2.1" => 0xB,
        "3.0" => 0x7,
        "3.0(back)" => 0x103,
        "3.1" => 0xF,
        "4.0" => 0x107,
        "quad" => 0x33,
        "quad(side)" => 0x603,
        "4.1" => 0x10F,
        "5.0" => 0x37,
        "5.0(side)" => 0x607,
        "5.1" => 0x3F,
        "5.1(side)" => 0x60F,
        "6.0" => 0x707,
        "6.1" => 0x70F,
        "7.0" => 0x637,
        "7.1" => 0x63F,
        "7.1(wide)" => 0xFF,
        _ => 0,
    }
}

pub struct Source<'a> {
    pub file: &'a Path,
    pub track: usize,
    pub format: Format,
    layout: Option<String>,
}

impl Source<'_> {
    pub fn open<'a>(file: &'a Path, config: &Value, key: &str) -> Result<Source<'a>> {
        let track = whole(config, key, 0, 63.)?;
        let mut c = ff::command("ffprobe");
        c.args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=channels,channel_layout,sample_rate", "-of", "json"]);
        ff::input(&mut c, file);
        let out = c.output().map_err(ff::missing)?;
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        if !out.status.success() || !v["streams"].is_array() {
            return Err("Cannot read this media file".into());
        }
        let s = &v["streams"][track];
        let layout = s["channel_layout"].as_str().filter(|l| *l != "unknown" && l.chars().all(|c| c.is_ascii_alphanumeric() || ".()".contains(c))).map(str::to_owned);
        match (s["sample_rate"].as_str().and_then(|r| r.parse().ok()), s["channels"].as_u64()) {
            (Some(rate), Some(channels @ 1..=8)) => Ok(Source { file, track, format: Format { rate, channels: channels as usize, speakers: layout.as_deref().map_or(0, speakers) }, layout }),
            (Some(_), Some(_)) => Err("This audio track has more than 8 channels".into()),
            _ if track == 0 => Err("This file has no sound".into()),
            _ => Err("This file has no such audio track".into()),
        }
    }

    /// Decode from `start`, handing over blocks of interleaved samples. Time zero is the start of the file.
    pub fn blocks(&self, start: f64, end: Option<f64>, frames: usize, mut each: impl FnMut(&[f32])) -> Result<()> {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2"]);
        if start > 0. {
            c.args(["-ss", &start.to_string()]);
        }
        if let Some(end) = end {
            c.args(["-t", &(end - start).to_string()]);
        }
        ff::input(&mut c, self.file);
        // Name the file's own layout. Asking only for a number of channels would remix quad and 3.0 sound.
        let layout = self.layout.as_ref().map(|l| format!(",aformat=channel_layouts={l}")).unwrap_or_default();
        c.args(["-map", &format!("0:a:{}", self.track)]);
        c.args(["-af", &format!("aresample={}:async=1:first_pts=0{layout}", self.format.rate), "-f", "f32le", "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let mut out = child.stdout.take().unwrap();
        let size = frames * self.format.channels * 4;
        let (mut bytes, mut samples) = (Vec::with_capacity(size), Vec::new());
        loop {
            bytes.clear();
            (&mut out).take(size as u64).read_to_end(&mut bytes).map_err(|e| format!("Cannot read the decoded sound: {e}"))?;
            samples.clear();
            // A damaged float file may hold values that would poison every later sample.
            samples.extend(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).map(|s| if s.is_finite() { s } else { 0. }));
            each(&samples);
            if bytes.len() < size {
                break;
            }
        }
        match child.wait() {
            Ok(s) if s.success() => Ok(()),
            _ => Err("This sound could not be decoded to the end".into()),
        }
    }

    pub fn read(&self, start: f64, end: Option<f64>) -> Result<Vec<f32>> {
        let mut all = Vec::new();
        self.blocks(start, end, 1 << 16, |b| all.extend_from_slice(b))?;
        Ok(all)
    }
}

/// One channel for listening to the words. A channel wired the wrong way round is turned over, or it would cancel the others.
pub fn mono(samples: &[f32], channels: usize) -> Vec<f32> {
    let mut alike = [[0f64; 8]; 8];
    for f in samples.chunks_exact(channels) {
        for (row, a) in alike.iter_mut().zip(f) {
            row.iter_mut().zip(f).for_each(|(s, b)| *s += (a * b) as f64);
        }
    }
    let mut signs = [1f32; 8];
    for c in 1..channels {
        let sum = |f: &dyn Fn(usize) -> f64| (0..c).map(|i| signs[i] as f64 * f(i)).sum::<f64>();
        let (shared, power) = (sum(&|i| alike[i][c]), sum(&|i| sum(&|j| alike[i][j])));
        if shared < -0.5 * (power.max(0.) * alike[c][c]).sqrt() {
            signs[c] = -1.;
        }
    }
    samples.chunks_exact(channels).map(|f| f.iter().zip(signs).map(|(x, s)| x * s).sum::<f32>() / channels as f32).collect()
}
