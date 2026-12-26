//! Places many sounds on one timeline a second at a time, so length costs disk and not memory.
use crate::{ff, wav, Result};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Stdio},
};

const BLOCK: usize = wav::RATE as usize;

pub struct Clip {
    pub file: PathBuf,
    pub start: u64,
    /// Skip this many seconds of the source.
    pub skip: f64,
    pub samples: u64,
    pub gain: f32,
    pub fade_in: u64,
    pub fade_out: u64,
}

enum Source {
    Wav(BufReader<File>),
    Other(Child, BufReader<ChildStdout>),
}

impl Source {
    fn open(clip: &Clip) -> Result<Self> {
        if clip.skip == 0. {
            if let Some((f, _)) = wav::open(&clip.file) {
                return Ok(Source::Wav(BufReader::with_capacity(1 << 16, f)));
            }
        }
        let mut c = ff::command("ffmpeg");
        c.args(["-v", "error", "-nostdin", "-threads", "1", "-ss", &clip.skip.to_string()]);
        ff::input(&mut c, &clip.file);
        c.args(["-map", "0:a:0", "-ac", "2", "-ar", "48000", "-f", "f32le", "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let out = child.stdout.take().unwrap();
        Ok(Source::Other(child, BufReader::with_capacity(1 << 16, out)))
    }

    fn next(&mut self) -> Option<[f32; 2]> {
        match self {
            Source::Wav(f) => {
                let mut b = [0u8; 2];
                f.read_exact(&mut b).ok()?;
                Some([i16::from_le_bytes(b) as f32 / 32768.; 2])
            }
            Source::Other(_, f) => {
                let mut b = [0u8; 8];
                f.read_exact(&mut b).ok()?;
                Some([f32::from_le_bytes(b[..4].try_into().unwrap()), f32::from_le_bytes(b[4..].try_into().unwrap())])
            }
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Source::Other(child, _) = self {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Write 32-bit stereo samples. Returns the highest peak, and how many samples each clip that ended early really had.
pub fn write(clips: &[Clip], total: u64, out: &Path) -> Result<(f32, HashMap<usize, u64>)> {
    let mut file = BufWriter::new(File::create_new(out).map_err(|e| format!("Cannot save the sound mix: {e}"))?);
    let mut order: Vec<(usize, &Clip)> = clips.iter().enumerate().collect();
    order.sort_by_key(|c| c.1.start);
    let mut waiting = order.into_iter().peekable();
    let mut playing: Vec<(usize, &Clip, Source, u64)> = Vec::new();
    let mut short = HashMap::new();
    let (mut peak, mut at) = (0f32, 0u64);
    let mut block = vec![[0f32; 2]; BLOCK];
    while at < total {
        let count = (total - at).min(BLOCK as u64);
        block.fill([0.; 2]);
        while let Some((n, c)) = waiting.next_if(|c| c.1.start < at + count) {
            playing.push((n, c, Source::open(c)?, 0));
        }
        let mut failed = None;
        playing.retain_mut(|(n, c, source, done)| {
            let from = (c.start + *done - at) as usize;
            for slot in &mut block[from..count as usize] {
                let next = (*done < c.samples).then(|| source.next()).flatten();
                let Some(s) = next else {
                    if *done == 0 {
                        failed = Some(c.file.clone());
                    } else if *done < c.samples {
                        short.insert(*n, *done);
                    }
                    return false;
                };
                let left = c.samples - *done;
                let mut g = c.gain;
                if *done < c.fade_in {
                    g *= *done as f32 / c.fade_in as f32;
                }
                if left < c.fade_out {
                    g *= left as f32 / c.fade_out as f32;
                }
                slot[0] += s[0] * g;
                slot[1] += s[1] * g;
                *done += 1;
            }
            true
        });
        if let Some(f) = failed {
            return Err(format!("Cannot read the sound in {}", f.file_name().unwrap_or_default().to_string_lossy()));
        }
        for s in &block[..count as usize] {
            peak = peak.max(s[0].abs()).max(s[1].abs());
            file.write_all(&s[0].to_le_bytes()).and_then(|_| file.write_all(&s[1].to_le_bytes())).map_err(|e| format!("Cannot save the sound mix: {e}"))?;
        }
        at += count;
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok((peak, short))
}
