//! Plain 16-bit mono WAV at 48 kHz, with a note inside that says the sound is temporary.
use crate::Result;
use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub const RATE: u32 = 48_000;

/// The most samples one file can hold, about 12 hours.
pub const MOST: u64 = (u32::MAX as u64 - 4096) / 2;

/// The start of a WAV file: the file at its first sample, its format, and the bytes of sound really there
/// and promised.
fn find(path: &Path) -> Option<(File, Vec<u8>, u64, u64)> {
    let mut f = File::open(path).ok()?;
    let length = f.metadata().ok()?.len();
    let mut head = [0u8; 12];
    f.read_exact(&mut head).ok()?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return None;
    }
    let whole = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64 + 8;
    let mut fmt = Vec::new();
    loop {
        let mut chunk = [0u8; 8];
        f.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as u64;
        match &chunk[..4] {
            b"fmt " => {
                fmt = vec![0u8; size.min(64) as usize];
                f.read_exact(&mut fmt).ok()?;
                f.seek(SeekFrom::Current((size + (size & 1)) as i64 - fmt.len() as i64)).ok()?;
            }
            b"data" if fmt.len() >= 16 => {
                // A recorder that was stopped or wrote to a pipe leaves a wrong length, or none.
                let left = length - f.stream_position().ok()?;
                let bytes = if size == 0 && whole < length { left } else { size.min(left) };
                // A length this large only marks a recording that was never finished.
                return Some((f, fmt, bytes, if size > 0x7fff_0000 { bytes } else { size.max(bytes) }));
            }
            b"data" => return None,
            _ => {
                f.seek(SeekFrom::Current((size + (size & 1)) as i64)).ok()?;
            }
        }
    }
}

/// Where the samples start and how many there are, if this is the exact format above.
pub fn open(path: &Path) -> Option<(File, u64)> {
    let (f, fmt, bytes, _) = find(path)?;
    (fmt[..4] == [1, 0, 1, 0] && fmt[4..8] == RATE.to_le_bytes() && fmt[14] == 16).then_some((f, bytes / 2))
}

/// The real length of any uncompressed WAV file, and the length it says it has.
pub fn seconds(path: &Path) -> Option<(f64, f64)> {
    let (_, fmt, bytes, said) = find(path)?;
    let rate = u32::from_le_bytes(fmt[8..12].try_into().unwrap());
    let plain = matches!(fmt[..2], [1, 0] | [3, 0] | [0xfe, 0xff]);
    (plain && rate > 0).then(|| (bytes as f64 / rate as f64, said as f64 / rate as f64))
}

pub fn read(path: &Path) -> Result<Vec<i16>> {
    let (f, count) = open(path).ok_or("Windows returned an unreadable voice recording")?;
    let mut bytes = Vec::new();
    f.take(count * 2).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

pub struct Writer {
    file: BufWriter<File>,
    start: u64,
    samples: u64,
}

impl Writer {
    pub fn new(path: &Path, title: &str) -> Result<Self> {
        let file = File::create_new(path).map_err(|e| format!("Cannot save the sound file: {e}"))?;
        let mut info = b"INFO".to_vec();
        for (key, text) in [(b"INAM", title), (b"ICMT", crate::narration::MARK)] {
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(0);
            info.extend(key);
            info.extend((bytes.len() as u32).to_le_bytes());
            bytes.resize(bytes.len().next_multiple_of(2), 0);
            info.extend(bytes);
        }
        let mut head = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        head.extend(16u32.to_le_bytes());
        head.extend([1, 0, 1, 0]);
        head.extend(RATE.to_le_bytes());
        head.extend((RATE * 2).to_le_bytes());
        head.extend([2, 0, 16, 0]);
        head.extend(b"LIST");
        head.extend((info.len() as u32).to_le_bytes());
        head.extend(info);
        head.extend(b"data\0\0\0\0");
        let mut w = Writer { file: BufWriter::new(file), start: head.len() as u64, samples: 0 };
        w.file.write_all(&head).map_err(|e| e.to_string())?;
        Ok(w)
    }

    pub fn push(&mut self, samples: impl IntoIterator<Item = i16>) -> Result<()> {
        for s in samples {
            self.file.write_all(&s.to_le_bytes()).map_err(|e| format!("Cannot save the sound file: {e}"))?;
            self.samples += 1;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        let data = u32::try_from(self.samples * 2).ok().filter(|_| self.samples <= MOST).ok_or("This sound is too long for one WAV file")?;
        let mut patch = |at: u64, value: u32| {
            self.file.seek(SeekFrom::Start(at)).and_then(|_| self.file.write_all(&value.to_le_bytes())).map_err(|e| e.to_string())
        };
        patch(4, self.start as u32 - 8 + data)?;
        patch(self.start - 4, data)?;
        self.file.flush().map_err(|e| e.to_string())
    }
}
