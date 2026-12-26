//! Whether a transport stream was cut off. Such files have no table of contents, and players read
//! one that stops halfway as a shorter, whole one. Only its last packets show the difference.
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Ending {
    /// Nothing is missing that could be told, or this is another kind of file.
    Whole,
    Cut,
    /// The last frame fills its last packet to the end, as a cut one does.
    Unsure,
}

/// Enough for the last frame of any usual recording.
const TAIL: u64 = 16 << 20;

pub fn ending(file: &Path) -> Ending {
    read(file).unwrap_or(Ending::Whole)
}

fn read(file: &Path) -> Option<Ending> {
    let mut f = File::open(file).ok()?;
    let size = f.metadata().ok()?.len();
    let mut head = Vec::new();
    f.by_ref().take(192 * 5).read_to_end(&mut head).ok()?;
    // Cameras put four more bytes before every packet.
    let (step, skip) = [(188, 0), (192, 4)].into_iter().find(|(step, skip)| (0..5).all(|i| head.get(i * step + skip) == Some(&0x47)))?;
    if size % step as u64 != 0 {
        return Some(Ending::Cut);
    }
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL).next_multiple_of(step as u64))).ok()?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail).ok()?;
    Some(judge(tail.chunks_exact(step).map(|p| &p[skip..])))
}

/// The last thing sent on one track.
struct Unit {
    /// Its size, when it states one. Video mostly does not.
    size: Option<usize>,
    got: usize,
    /// Its latest packet has no filling, so more should follow.
    full: bool,
}

fn judge<'a>(packets: impl Iterator<Item = &'a [u8]>) -> Ending {
    let mut last: HashMap<u16, Unit> = HashMap::new();
    for p in packets {
        let (track, extra, data) = (u16::from_be_bytes([p[1] & 31, p[2]]), p[3] & 32 != 0, p[3] & 16 != 0);
        let start = if extra { 5 + p[4] as usize } else { 4 };
        if p[0] != 0x47 || !data || start >= p.len() {
            continue;
        }
        let full = !extra || p[4] > 0 && p[4] == 1 + 6 * (p[5] >> 4 & 1) + 6 * (p[5] >> 3 & 1) + (p[5] >> 2 & 1);
        let body = &p[start..];
        if p[1] & 64 != 0 {
            last.remove(&track);
            if body.len() >= 6 && body[..3] == [0, 0, 1] {
                let size = u16::from_be_bytes([body[4], body[5]]) as usize;
                last.insert(track, Unit { size: (size > 0).then_some(size + 6), got: body.len(), full });
            }
        } else if let Some(u) = last.get_mut(&track) {
            u.got += body.len();
            u.full = full;
        }
    }
    if last.values().any(|u| u.size.is_some_and(|s| u.got < s)) {
        Ending::Cut
    } else if last.values().any(|u| u.size.is_none() && u.full) {
        Ending::Unsure
    } else {
        Ending::Whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ff;

    #[test]
    fn cut_files_are_told_from_whole_ones() {
        let d = tempfile::tempdir().unwrap();
        for (name, codec, sound) in [("a.ts", "libx264", "aac"), ("b.ts", "libx265", "mp2"), ("c.m2ts", "libx264", "ac3"), ("d.ts", "mpeg2video", "mp2")] {
            let file = d.path().join(name);
            let mut all = Vec::new();
            for seconds in ["0.7", "1.3", "2"] {
                let mut c = ff::command("ffmpeg");
                c.args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc2=s=320x180:r=30:d={seconds},noise=alls=9:allf=t"), "-f", "lavfi", "-i", &format!("sine=d={seconds}")]);
                assert!(c.args(["-c:v", codec, "-c:a", sound, "-pix_fmt", "yuv420p", "-threads", "2"]).arg(&file).status().unwrap().success());
                assert_eq!(ending(&file), Ending::Whole, "{name} {seconds}");
                all = std::fs::read(&file).unwrap();
            }
            let step = if name.ends_with("m2ts") { 192 } else { 188 };
            let mut missed = 0;
            for i in 0..40 {
                let packets = all.len() / step * (20 + i) / 61;
                std::fs::write(&file, &all[..packets * step]).unwrap();
                missed += (ending(&file) == Ending::Whole) as usize;
                std::fs::write(&file, &all[..packets * step + 77]).unwrap();
                assert_eq!(ending(&file), Ending::Cut);
            }
            println!("{name}: {missed} of 40 cuts between two packets look whole");
            // Only a cut that falls between two whole frames leaves no trace.
            assert!(missed <= 8, "{name}: {missed}");
        }
        std::fs::write(d.path().join("x.ts"), b"not a video").unwrap();
        assert_eq!(ending(&d.path().join("x.ts")), Ending::Whole);
    }
}
