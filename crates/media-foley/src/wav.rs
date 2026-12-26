//! 32-bit float WAV files, so nothing is rounded or clipped.
use crate::{audio::Format, db, round, Result};
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const HEADER: u64 = 92;
/// What naming the speakers adds to the header.
const NAMED: u64 = 24;
const CHUNK: usize = 1 << 18;

pub struct Writer {
    file: File,
    pub path: PathBuf,
    format: Format,
    samples: u64,
    held: Vec<u8>,
    pub peak: f32,
    power: f64,
}

fn failed(_: std::io::Error) -> String {
    "Cannot write the new sound file. Check the free disk space.".into()
}

impl Format {
    fn header(&self) -> u64 {
        HEADER + if self.speakers == 0 { 0 } else { NAMED }
    }
}

impl Writer {
    pub fn create(path: PathBuf, format: Format) -> Result<Writer> {
        let mut file = OpenOptions::new().read(true).write(true).create_new(true).open(&path).map_err(|e| format!("Cannot create the new sound file: {e}"))?;
        file.write_all(&vec![0; format.header() as usize]).map_err(failed)?;
        Ok(Writer { file, path, format, samples: 0, held: Vec::with_capacity(CHUNK * 2), peak: 0., power: 0. })
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        for s in samples {
            self.peak = self.peak.max(s.abs());
            self.power += (*s as f64).powi(2);
            self.held.extend_from_slice(&s.to_le_bytes());
        }
        self.samples += samples.len() as u64;
        if self.held.len() >= CHUNK {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.file.write_all(&self.held).map_err(failed)?;
        self.held.clear();
        Ok(())
    }

    pub fn rms_db(&self) -> f64 {
        db(self.power / self.samples.max(1) as f64)
    }

    /// Change the level of everything written so far.
    pub fn scale(&mut self, gain: f64) -> Result<()> {
        self.flush()?;
        self.file.seek(SeekFrom::Start(self.format.header())).map_err(failed)?;
        let mut bytes = vec![0; CHUNK];
        let mut left = self.samples * 4;
        while left > 0 {
            let part = &mut bytes[..left.min(CHUNK as u64) as usize];
            self.file.read_exact(part).map_err(failed)?;
            for b in part.chunks_exact_mut(4) {
                let s = f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * gain as f32;
                b.copy_from_slice(&s.to_le_bytes());
            }
            self.file.seek(SeekFrom::Current(-(part.len() as i64))).map_err(failed)?;
            self.file.write_all(part).map_err(failed)?;
            left -= part.len() as u64;
        }
        self.peak *= gain as f32;
        self.power *= gain * gain;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Value> {
        self.flush()?;
        let (rate, channels, data) = (self.format.rate, self.format.channels as u32, self.samples * 4);
        let frames = self.samples / channels as u64;
        let header = self.format.header();
        let long = data + header > u32::MAX as u64;
        let small = |n: u64| if long { u32::MAX } else { n as u32 }.to_le_bytes();
        let mut h = Vec::with_capacity(header as usize);
        h.extend_from_slice(if long { b"RF64" } else { b"RIFF" });
        h.extend_from_slice(&small(data + header - 8));
        h.extend_from_slice(if long { b"WAVEds64" } else { b"WAVEJUNK" });
        h.extend_from_slice(&28u32.to_le_bytes());
        for n in [data + header - 8, data, frames] {
            h.extend_from_slice(&if long { n } else { 0 }.to_le_bytes());
        }
        h.extend_from_slice(&[0; 4]);
        let named = self.format.speakers != 0;
        h.extend_from_slice(if named { b"fmt \x28\0\0\0\xFE\xFF" } else { b"fmt \x10\0\0\0\x03\0" });
        h.extend_from_slice(&(channels as u16).to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * channels * 4).to_le_bytes());
        h.extend_from_slice(&(channels as u16 * 4).to_le_bytes());
        h.extend_from_slice(&32u16.to_le_bytes());
        if named {
            h.extend_from_slice(&[22, 0, 32, 0]);
            h.extend_from_slice(&self.format.speakers.to_le_bytes());
            h.extend_from_slice(b"\x03\0\0\0\0\0\x10\0\x80\0\0\xAA\0\x38\x9B\x71");
        }
        h.extend_from_slice(b"fact\x04\0\0\0");
        h.extend_from_slice(&small(frames));
        h.extend_from_slice(b"data");
        h.extend_from_slice(&small(data));
        self.file.seek(SeekFrom::Start(0)).map_err(failed)?;
        self.file.write_all(&h).map_err(failed)?;
        Ok(json!({
            "output": self.path, "duration": frames as f64 / rate as f64, "sample_rate": rate, "channels": channels,
            "rms_db": round(self.rms_db()), "peak_db": round(db((self.peak as f64).powi(2))),
        }))
    }

    fn rewind(&mut self) -> Result<()> {
        self.flush()?;
        self.file.seek(SeekFrom::Start(self.format.header())).map(|_| ()).map_err(failed)
    }
}

/// Add stems of one length together into a new file.
pub fn mix(stems: &mut [Writer], path: &Path) -> Result<Writer> {
    let mut out = Writer::create(path.into(), stems[0].format)?;
    for s in stems.iter_mut() {
        s.rewind()?;
    }
    let (mut left, mut bytes, mut sum) = (stems[0].samples as usize, Vec::new(), Vec::new());
    while left > 0 {
        let n = left.min(CHUNK / 4);
        sum.clear();
        sum.resize(n, 0f32);
        bytes.resize(n * 4, 0);
        for s in stems.iter_mut() {
            s.file.read_exact(&mut bytes).map_err(failed)?;
            for (a, b) in sum.iter_mut().zip(bytes.chunks_exact(4)) {
                *a += f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
        }
        out.write(&sum)?;
        left -= n;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files past 4 GB are not written in tests, so this checks the sizes such a file would state.
    #[test]
    fn long_files_with_named_speakers_state_their_true_size() {
        let path = std::env::temp_dir().join(format!("media-foley-{}.wav", std::process::id()));
        let mut w = Writer::create(path.clone(), Format { rate: 48000, channels: 4, speakers: 0x33 }).unwrap();
        w.samples = 2_000_000_000;
        w.finish().unwrap();
        let b = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let long = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        assert_eq!((&b[..4], &b[12..16], b.len(), &b[108..112]), (&b"RF64"[..], &b"ds64"[..], 116, &b"data"[..]));
        assert_eq!((long(20), long(28), long(36)), (8_000_000_108, 8_000_000_000, 500_000_000));
    }
}
