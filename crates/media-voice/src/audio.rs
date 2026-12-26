//! Streaming sound in and out through FFmpeg.
use crate::{ff, Result};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    thread::JoinHandle,
};

#[derive(Clone)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
    /// Which speaker each channel is for. A few odd files have a layout that FFmpeg cannot name.
    pub layout: Option<String>,
    /// The length the file claims for this track, where it makes a firm claim.
    pub seconds: Option<f64>,
}

/// The native format of one audio track.
pub fn format(file: &Path, track: usize) -> Result<Format> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "warning", "-show_entries", "stream=codec_type,channels,channel_layout,sample_rate", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let log = String::from_utf8_lossy(&out.stderr);
    let Some(streams) = v["streams"].as_array().filter(|_| out.status.success()) else {
        return Err(format!("Cannot read this media: {}", log.lines().last().unwrap_or("FFmpeg does not know it").trim()));
    };
    let s = streams.iter().filter(|s| s["codec_type"] == "audio").nth(track).unwrap_or(&Value::Null);
    let rate = s["sample_rate"].as_str().and_then(|r| r.parse().ok());
    match (rate, s["channels"].as_u64()) {
        (Some(rate), Some(channels @ 1..)) => {
            let layout = s["channel_layout"].as_str().filter(|l| !l.is_empty() && *l != "unknown").map(String::from);
            let probe = ff::probe(file)?;
            // The length of a whole file may be that of its picture, and one worked out from the bitrate is a guess.
            let whole = (streams.len() == 1).then_some(probe.duration).filter(|d| *d > 0.);
            let seconds = probe.audio.get(track).copied().flatten().or(whole).filter(|_| !log.contains("Estimating duration"));
            Ok(Format { rate, channels: channels as usize, layout, seconds })
        }
        _ if track == 0 => Err("This file has no sound".into()),
        _ => Err("This file has no such audio track".into()),
    }
}

type Log = JoinHandle<Vec<u8>>;

/// Said when a file could be read, but not without errors.
pub const DAMAGED: &str = "Reading this file gave errors, so some of its sound may be missing or wrong. Listen to all of it before you use it.";

/// Pulls decoded frames. Frame 0 is the file's own time zero, and gaps in the timestamps become silence.
pub struct Reader {
    child: Child,
    out: ChildStdout,
    log: Option<Log>,
    channels: usize,
    bytes: Vec<u8>,
    rate: f64,
    frames: u64,
    seconds: Option<f64>,
    /// Set once the sound has ended, if some of it could not be read.
    pub trouble: Option<String>,
}

impl Reader {
    pub fn open(file: &Path, track: usize, format: &Format) -> Result<Reader> {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2"]);
        ff::input(&mut c, file);
        c.args(["-map", &format!("0:a:{track}")]);
        let mut filter = format!("aresample={}:async=1:first_pts=0", format.rate);
        // Holds the layout still, even if the file changes it on the way. Asking for a number of channels
        // alone would fold them into the usual layout for that number.
        if let Some(layout) = &format.layout {
            filter += &format!(",aformat=channel_layouts='{layout}'");
        }
        c.args(["-af", &filter, "-f", "f32le", "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
        let (out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let log = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = err.read_to_end(&mut text);
            text
        });
        Ok(Reader { child, out, log: Some(log), channels: format.channels, bytes: Vec::new(), rate: format.rate as f64, frames: 0, seconds: format.seconds, trouble: None })
    }

    /// Replaces `into` with up to `frames` frames. Fewer means the sound has ended.
    pub fn read(&mut self, into: &mut Vec<f32>, frames: usize) -> Result<()> {
        into.clear();
        self.bytes.resize(frames * self.channels * 4, 0);
        let mut held = 0;
        while held < self.bytes.len() && self.log.is_some() {
            match self.out.read(&mut self.bytes[held..]) {
                Ok(0) => {
                    let log = self.log.take().unwrap().join().unwrap_or_default();
                    let text = String::from_utf8_lossy(&log);
                    if !self.child.wait().map_err(|e| e.to_string())?.success() {
                        return Err(format!("Cannot decode this sound: {}", text.lines().last().unwrap_or("FFmpeg stopped early")));
                    }
                    let got = (self.frames + (held / 4 / self.channels) as u64) as f64 / self.rate;
                    self.trouble = match self.seconds {
                        Some(all) if got < all - (all * 0.01).max(0.5) => Some(format!("This file says it lasts {all:.1} seconds, but only {got:.1} seconds of sound could be read. Check that the part you need is there.")),
                        _ => (!text.trim().is_empty()).then(|| DAMAGED.into()),
                    };
                }
                Ok(n) => held += n,
                Err(e) => return Err(format!("Cannot read the decoded sound: {e}")),
            }
        }
        let floats = self.bytes[..held].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        // A damaged float file may hold values that would poison every later sample.
        into.extend(floats.map(|s| if s.is_finite() { s } else { 0. }));
        self.frames += (into.len() / self.channels) as u64;
        Ok(())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.log.is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub fn pack(samples: &[f32], bytes: &mut Vec<u8>) {
    bytes.resize(samples.len() * 4, 0);
    bytes.chunks_exact_mut(4).zip(samples).for_each(|(b, s)| b.copy_from_slice(&s.to_le_bytes()));
}

/// The name a file has until it is whole.
fn unfinished(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

/// Refuses a file that is already there, finished or not.
pub fn vacant(file: &Path) -> Result<()> {
    for path in [file, &unfinished(file)] {
        if path.exists() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!("This job folder already holds {name}. Nothing was replaced. Use a new folder."));
        }
    }
    Ok(())
}

const FAILED: &str = "Cannot write the new file. Check the free disk space.";

/// Writes 32-bit float WAV, so nothing is rounded or clipped. The file gets its name only once it is whole.
pub struct Writer {
    child: Child,
    file: PathBuf,
    pipe: Option<ChildStdin>,
    bytes: Vec<u8>,
}

impl Writer {
    pub fn create(file: &Path, format: &Format) -> Result<Writer> {
        vacant(file)?;
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-v", "error", "-n", "-f", "f32le", "-ar", &format.rate.to_string()]);
        match &format.layout {
            Some(layout) => c.args(["-channel_layout", layout]),
            None => c.args(["-ac", &format.channels.to_string()]),
        };
        c.args(["-i", "pipe:0", "-c:a", "pcm_f32le", "-f", "wav", "-rf64", "auto"]).arg(unfinished(file));
        let mut child = c.stdin(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let pipe = child.stdin.take();
        Ok(Writer { child, file: file.into(), pipe, bytes: Vec::new() })
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        pack(samples, &mut self.bytes);
        let pipe = self.pipe.as_mut().ok_or("This file is already finished")?;
        pipe.write_all(&self.bytes).map_err(|_| FAILED.into())
    }

    pub fn finish(mut self) -> Result<()> {
        drop(self.pipe.take());
        let part = unfinished(&self.file);
        if !self.child.wait().is_ok_and(|s| s.success()) {
            let _ = std::fs::remove_file(part);
            return Err(FAILED.into());
        }
        // Renaming would replace a file that appeared in the meantime.
        if self.file.exists() {
            return vacant(&self.file);
        }
        std::fs::rename(part, &self.file).map_err(|e| format!("Cannot name the new file: {e}"))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if self.pipe.take().is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_file(unfinished(&self.file));
        }
    }
}
