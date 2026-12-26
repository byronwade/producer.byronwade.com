//! Streaming decode and the small signal tools both jobs share.
use crate::{ff, Result};
use realfft::{num_complex::Complex32, RealFftPlanner, RealToComplex};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

pub struct Info {
    file: PathBuf,
    pub streams: Vec<Value>,
    pub format: Value,
}

impl Info {
    pub fn read(file: &Path) -> Result<Info> {
        let mut c = ff::command("ffprobe");
        c.args(["-v", "error", "-show_entries",
            "stream=codec_type,channels,sample_rate,r_frame_rate,start_time:stream_tags=timecode:format=duration,start_time:format_tags=timecode,time_reference",
            "-of", "json"]);
        ff::input(&mut c, file);
        let out = c.output().map_err(ff::missing)?;
        let mut v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        match v["streams"].take() {
            Value::Array(streams) if out.status.success() => Ok(Info { file: file.to_path_buf(), streams, format: v["format"].take() }),
            _ => Err(format!("Cannot read this media: {}", String::from_utf8_lossy(&out.stderr).trim())),
        }
    }

    pub fn audio(&self, track: usize) -> Option<&Value> {
        self.streams.iter().filter(|s| s["codec_type"] == "audio").nth(track)
    }

    fn starts_late(&self, track: usize) -> bool {
        let start = |v: &Value| v["start_time"].as_str().and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.);
        self.audio(track).is_some_and(|s| start(s) > start(&self.format) + 1e-4)
    }

    /// The audio track with this number, counted from 0, or a plain reason why not.
    pub fn need_audio(&self, track: usize, who: &str) -> Result<&Value> {
        let count = self.streams.iter().filter(|s| s["codec_type"] == "audio").count();
        self.audio(track).ok_or_else(|| match count {
            0 => format!("{who} has no sound."),
            n => format!("{who} has no audio track {track}. It has {n}, and the first one is number 0."),
        })
    }
}

/// Decode one track in small blocks. Sample 0 is the file's own time zero, and gaps
/// in the timestamps become silence, so sample positions are timeline positions.
pub fn decode(info: &Info, track: usize, rate: u32, channels: usize, mut sink: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2"]);
    ff::input(&mut c, &info.file);
    c.args(["-map", &format!("0:a:{track}"), "-ac", &channels.to_string()]);
    c.args(["-af", &format!("aresample={rate}:async=1:first_pts=0"), "-f", "f32le", "-"]);
    if info.starts_late(track) {
        // In formats such as .ts and .mts, FFmpeg counts time from the first track it is asked for.
        // Asking for all of them keeps the start of the file as time zero.
        c.args(["-map", "0:v?", "-map", "0:a", "-c", "copy", "-f", "null", "-"]);
    }
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let log = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = err.read_to_end(&mut text);
        text
    });
    let frame = 4 * channels;
    let (mut bytes, mut held, mut floats) = (vec![0u8; 1 << 16], 0, Vec::with_capacity(1 << 14));
    let result = loop {
        match out.read(&mut bytes[held..]) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                let whole = (held + n) / frame * frame;
                floats.clear();
                floats.extend(bytes[..whole].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
                bytes.copy_within(whole..held + n, 0);
                held = held + n - whole;
                if let Err(e) = sink(&floats) {
                    break Err(e);
                }
            }
            Err(e) => break Err(format!("Cannot read the decoded sound: {e}")),
        }
    };
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let log = log.join().unwrap_or_default();
    result?;
    if status.success() {
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&log);
        Err(format!("Cannot decode this sound: {}", text.lines().last().unwrap_or("FFmpeg stopped early")))
    }
}

/// Slides a window along streamed samples and hands over each spectrum.
pub struct Frames {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    hop: usize,
    held: Vec<f32>,
    work: Vec<f32>,
    pub spectrum: Vec<Complex32>,
}

impl Frames {
    /// Frame n is centred on sample n * hop.
    pub fn new(size: usize, hop: usize) -> Frames {
        let fft = RealFftPlanner::new().plan_fft_forward(size);
        let spectrum = fft.make_output_vec();
        Frames { fft, window: hann(size), hop, held: vec![0.; size / 2], work: vec![0.; size], spectrum }
    }

    pub fn push(&mut self, samples: &[f32], mut each: impl FnMut(&[Complex32])) {
        self.held.extend_from_slice(samples);
        let mut at = 0;
        while at + self.window.len() <= self.held.len() {
            for ((w, s), h) in self.work.iter_mut().zip(&self.held[at..]).zip(&self.window) {
                *w = s * h;
            }
            self.fft.process(&mut self.work, &mut self.spectrum).expect("matching sizes");
            each(&self.spectrum);
            at += self.hop;
        }
        self.held.drain(..at);
    }
}

pub fn hann(size: usize) -> Vec<f32> {
    (0..size).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / size as f32).sin().powi(2)).collect()
}

/// Bin ranges for `count` bands spaced evenly in pitch.
pub fn bands(count: usize, low: f32, high: f32, bin_hz: f32) -> Vec<std::ops::Range<usize>> {
    let edge = |i: usize| (low * (high / low).powf(i as f32 / count as f32) / bin_hz).round() as usize;
    let mut from = edge(0).max(1);
    (1..=count)
        .map(|i| {
            let to = edge(i).max(from + 1);
            let range = from..to;
            from = to;
            range
        })
        .collect()
}

/// Mean over a sliding window of `half` either side, shortened at the ends.
pub fn moving_mean(x: &[f32], half: usize) -> Vec<f32> {
    let mut sums = Vec::with_capacity(x.len() + 1);
    sums.push(0f64);
    for v in x {
        sums.push(sums[sums.len() - 1] + *v as f64);
    }
    (0..x.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(x.len()));
            ((sums[b] - sums[a]) / (b - a) as f64) as f32
        })
        .collect()
}
