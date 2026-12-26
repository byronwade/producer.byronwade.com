//! Streaming decode, and random access to the decoded sound through a temporary file.
use crate::{ff, Result};
use serde_json::Value;
use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
    /// Which speakers the channels are for, when the file says so.
    pub layout: Option<String>,
}

impl Format {
    /// Name the speakers, or FFmpeg assumes its usual ones for this many channels and remixes.
    fn channels(&self, c: &mut Command) {
        match &self.layout {
            Some(layout) => c.args(["-channel_layout", layout]),
            None => c.args(["-ac", &self.channels.to_string()]),
        };
    }
}

pub fn format(file: &Path, track: usize) -> Result<Format> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", &format!("a:{track}"), "-show_entries", "stream=channels,channel_layout,sample_rate", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    if !out.status.success() {
        return Err(format!("Cannot read this media: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let s = &v["streams"][0];
    let rate = s["sample_rate"].as_str().and_then(|r| r.parse().ok()).filter(|r| (8000..=192_000).contains(r));
    let channels = s["channels"].as_u64().filter(|c| (1..=8).contains(c));
    let layout = s["channel_layout"].as_str().filter(|l| *l != "unknown").map(String::from);
    match (rate, channels) {
        (Some(rate), Some(channels)) => Ok(Format { rate, channels: channels as usize, layout }),
        _ => Err("This file has no such audio track".into()),
    }
}

/// Decode one track in small blocks of interleaved samples. Sample 0 is the file's own time
/// zero and timestamp gaps become silence, so positions match the beat list.
pub fn decode(file: &Path, track: usize, f: &Format, mut sink: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-threads", "2"]);
    ff::input(&mut c, file);
    c.args(["-map", &format!("0:a:{track}")]);
    f.channels(&mut c);
    c.args(["-af", &format!("aresample={}:async=1:first_pts=0", f.rate), "-f", "f32le", "-"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let log = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = err.read_to_end(&mut text);
        text
    });
    let frame = 4 * f.channels;
    let (mut bytes, mut held, mut floats) = (vec![0u8; 1 << 16], 0, Vec::with_capacity(1 << 14));
    let result = loop {
        match out.read(&mut bytes[held..]) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                let whole = (held + n) / frame * frame;
                floats.clear();
                floats.extend(to_floats(&bytes[..whole]));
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

fn to_floats(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn to_bytes(samples: &[f32], bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
}

/// Decoded sound on disk, so a long track never has to fit in memory. Deleted when dropped.
pub struct Store {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    pub format: Format,
    pub frames: i64,
    bytes: Vec<u8>,
}

impl Store {
    pub fn new(folder: &Path, format: Format) -> Result<Store> {
        let path = folder.join("decoded.tmp");
        let mut options = File::options();
        options.read(true).write(true).create_new(true);
        // Windows deletes the file even when the job is killed.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0400_0000);
        let file = options.open(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => "This job folder holds decoded.tmp from a job that stopped early. Use a new folder.".into(),
            _ => disk(e),
        })?;
        Ok(Store { path, file: Some(BufWriter::with_capacity(1 << 20, file)), format, frames: 0, bytes: vec![] })
    }

    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        to_bytes(samples, &mut self.bytes);
        self.frames += (samples.len() / self.format.channels) as i64;
        self.file.as_mut().unwrap().write_all(&self.bytes).map_err(disk)
    }

    /// Interleaved samples from any position. Outside the track is silence.
    pub fn read(&mut self, start: i64, count: usize) -> Result<Vec<f32>> {
        let channels = self.format.channels;
        let mut out = vec![0f32; count * channels];
        let (a, b) = (start.clamp(0, self.frames), (start + count as i64).clamp(0, self.frames));
        if b > a {
            let mut bytes = vec![0u8; (b - a) as usize * channels * 4];
            let file = self.file.as_mut().unwrap();
            file.seek(SeekFrom::Start(a as u64 * channels as u64 * 4)).map_err(disk)?;
            file.get_mut().read_exact(&mut bytes).map_err(disk)?;
            let at = (a - start) as usize * channels;
            for (o, v) in out[at..].iter_mut().zip(to_floats(&bytes)) {
                *o = v;
            }
        }
        Ok(out)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

fn disk(e: std::io::Error) -> String {
    format!("Cannot use the job folder for the decoded sound: {e}")
}

/// Write a WAV, played `speed` times as fast. It holds 32-bit floats, so nothing above full scale is cut flat.
pub fn encode(file: &Path, f: &Format, speed: f64, feed: impl FnOnce(&mut dyn FnMut(&[f32]) -> Result<()>) -> Result<()>) -> Result<()> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-n", "-threads", "2", "-f", "f32le"]);
    c.args(["-ar", &f.rate.to_string()]);
    f.channels(&mut c);
    c.args(["-i", "pipe:0"]);
    let played = (f.rate as f64 * speed).round() as u32;
    if played != f.rate {
        c.args(["-af", &format!("asetrate={played},aresample={}:filter_size=64", f.rate)]);
    }
    c.args(["-c:a", "pcm_f32le", "-rf64", "auto"]).arg(file);
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let mut pipe = child.stdin.take().unwrap();
    let mut bytes = Vec::new();
    let fed = feed(&mut |samples| {
        to_bytes(samples, &mut bytes);
        pipe.write_all(&bytes).map_err(|e| format!("Cannot write the finished music: {e}"))
    });
    drop(pipe);
    let done = child.wait_with_output().map_err(|e| e.to_string())?;
    if !done.status.success() {
        return Err(format!("Cannot write the finished music: {}", String::from_utf8_lossy(&done.stderr).trim()));
    }
    fed
}

/// The speed that `encode` really plays at, since it works in whole samples a second.
pub fn real_speed(rate: u32, speed: f64) -> f64 {
    (rate as f64 * speed).round() / rate as f64
}
