//! Reading a picture, removing what it says about its owner, and checking it against a model's limits.
//! The picture itself is not re-encoded: only the notes beside it are left out.
use crate::{
    plugin::Pictures,
    util::{problem, sha, Result},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::process::Stdio;

pub struct Picture {
    pub kind: &'static str,
    pub bytes: Vec<u8>,
    /// Width and height as shown.
    pub size: [usize; 2],
}

/// A cleaned file and its size.
type Cleaned = (Vec<u8>, [usize; 2]);

fn u16be(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?).into())
}

fn u32be(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn u32le(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Keep only the parts that change how a PNG looks.
fn png(b: &[u8]) -> Option<Cleaned> {
    const LOOKS: [&[u8]; 10] = [b"IHDR", b"PLTE", b"tRNS", b"gAMA", b"cICP", b"cHRM", b"sRGB", b"iCCP", b"IDAT", b"IEND"];
    let mut out = b.get(..8)?.to_vec();
    let size = [u32be(b, 16)?, u32be(b, 20)?];
    let mut at = 8usize;
    loop {
        let end = at.checked_add(12)?.checked_add(u32be(b, at)?)?;
        let part = b.get(at..end)?;
        if LOOKS.contains(&&part[4..8]) {
            out.extend(part);
        }
        if &part[4..8] == b"IEND" {
            return Some((out, size));
        }
        at = end;
    }
}

fn orientation(exif: &[u8]) -> Option<u8> {
    let t = exif.strip_prefix(b"Exif\0\0")?;
    let little = t.starts_with(b"II");
    let two = |at: usize| t.get(at..at + 2).map(|x| if little { u16::from_le_bytes([x[0], x[1]]) } else { u16::from_be_bytes([x[0], x[1]]) });
    let start = if little { u32le(t, 4)? } else { u32be(t, 4)? };
    (0..two(start)? as usize).map(|n| start + 2 + n * 12).find(|at| two(*at) == Some(0x112)).and_then(|at| two(at + 8)).map(|v| v as u8)
}

fn jpg(b: &[u8]) -> Option<Cleaned> {
    let mut out = vec![0xff, 0xd8];
    let (mut at, mut size, mut turn) = (2, None, None);
    let mut notes = 2; // where the kept orientation goes
    loop {
        while b.get(at) == Some(&0xff) && b.get(at + 1) == Some(&0xff) {
            at += 1;
        }
        if *b.get(at)? != 0xff {
            return None;
        }
        let mark = *b.get(at + 1)?;
        if mark == 0xd9 {
            out.extend([0xff, 0xd9]);
            break;
        }
        let end = at + 2 + u16be(b, at + 2)?;
        let part = b.get(at..end)?;
        let keep = match mark {
            // Only the fields that say how to show the picture, without the small copy or anything after them.
            0xe0 if part.len() >= 16 && part[4..].starts_with(b"JFIF\0") => {
                out.extend([0xff, 0xe0, 0, 16]);
                out.extend(&part[4..16]);
                out.extend([0, 0]);
                false
            }
            0xee if part.len() >= 16 && part[4..].starts_with(b"Adobe") => {
                out.extend([0xff, 0xee, 0, 14]);
                out.extend(&part[4..16]);
                false
            }
            0xe1 => {
                turn = turn.or_else(|| orientation(&part[4..]));
                false
            }
            0xe2 => part[4..].starts_with(b"ICC_PROFILE\0"),
            // Tables, the frame and the picture itself.
            0xc0..=0xc7 | 0xc9..=0xcf | 0xda..=0xdf => true,
            _ => false,
        };
        if (0xc0..=0xcf).contains(&mark) && ![0xc4, 0xc8, 0xcc].contains(&mark) {
            size = Some([u16be(part, 7)?, u16be(part, 5)?]);
        }
        if keep {
            out.extend(part);
        }
        if mark == 0xe0 {
            notes = out.len();
        }
        at = end;
        if mark == 0xda {
            let from = at;
            // Picture data runs until a marker that is neither a restart nor an escaped 0xff.
            while *b.get(at)? != 0xff || matches!(*b.get(at + 1)?, 0 | 0xff | 0xd0..=0xd7) {
                at += 1;
            }
            out.extend(&b[from..at]);
        }
    }
    if let Some(turn @ 2..=8) = turn {
        let mut exif = b"\xff\xe1\x00\x22Exif\0\0MM\x00\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        exif.extend([turn, 0, 0, 0, 0, 0, 0]);
        out.splice(notes..notes, exif);
    }
    let [w, h] = size?;
    Some((out, if turn.is_some_and(|t| (5..=8).contains(&t)) { [h, w] } else { [w, h] }))
}

fn webp(b: &[u8]) -> Option<Cleaned> {
    let end = 8 + u32le(b, 4)?;
    let (mut out, mut at, mut size) = (b.get(..12)?.to_vec(), 12, None);
    while at + 8 <= end.min(b.len()) {
        let long = u32le(b, at + 4)?;
        let next = at + 8 + long + long % 2;
        let mut part = b.get(at..next.min(b.len()))?.to_vec();
        let d = part.get(8..)?.to_vec();
        let small = |a: usize| Some(*d.get(a)? as usize | (*d.get(a + 1)? as usize) << 8);
        let found = match &part[..4] {
            b"VP8X" => {
                part[8] &= !0x0c; // no longer has Exif or XMP
                Some([1 + small(4)? + ((*d.get(6)? as usize) << 16), 1 + small(7)? + ((*d.get(9)? as usize) << 16)])
            }
            b"VP8 " => Some([small(6)? & 0x3fff, small(8)? & 0x3fff]),
            b"VP8L" => { let n = u32le(&d, 1)?; Some([1 + (n & 0x3fff), 1 + (n >> 14 & 0x3fff)]) }
            b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP" => None,
            _ => { at = next; continue }
        };
        size = size.or(found);
        out.extend(part);
        at = next;
    }
    let long = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&long.to_le_bytes());
    Some((out, size?))
}

/// The same picture without location, camera, author, editing history or anything hidden after its end.
pub fn clean(bytes: &[u8]) -> Option<Picture> {
    let (kind, (bytes, size)) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("png", png(bytes)?)
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        ("jpg", jpg(bytes)?)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        ("webp", webp(bytes)?)
    } else {
        return None;
    };
    Some(Picture { kind, bytes, size })
}

fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut c = media_core::ff::command("ffmpeg");
    c.args(["-v", "error", "-threads", "2", "-protocol_whitelist", "pipe", "-i", "pipe:0", "-frames:v", "1", "-map_metadata", "-1", "-c:v", "png", "-f", "image2pipe", "pipe:1"]);
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut input = child.stdin.take()?;
    let copy = bytes.to_vec();
    let feed = std::thread::spawn(move || drop(input.write_all(&copy)));
    let out = child.wait_with_output().ok()?;
    let _ = feed.join();
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

/// Read a picture the request names, and make sure it is still the one that was reviewed.
pub fn load(path: &str, want: &str, name: &str, limits: &Pictures) -> Result<Picture> {
    let no = |why: String| problem("unsupported", why);
    // Checked before the disk is touched: only asking about a network path already contacts that computer.
    media_core::local_path(&path.into()).map_err(|_| no(format!("The picture for {name} is not on this computer. Copy it here first.")))?;
    if std::fs::metadata(path).map_or(true, |m| !m.is_file() || m.len() > 200 << 20) {
        return Err(no(format!("The picture for {name} is missing or too large.")));
    }
    let raw = std::fs::read(path).map_err(|_| no(format!("The picture for {name} cannot be read.")))?;
    if sha(&raw) != want {
        return Err(problem("changed", format!("The picture for {name} changed since this shot was prepared.")));
    }
    let unread = || no(format!("The picture for {name} is damaged, or is not a PNG, JPEG or WebP."));
    let mut p = clean(&raw).ok_or_else(unread)?;
    if !limits.types.iter().any(|t| t == p.kind) {
        if !limits.types.iter().any(|t| t == "png") {
            return Err(no(format!("This model does not take {} pictures. Save {name} as {}.", p.kind, limits.types.join(" or "))));
        }
        p = to_png(&p.bytes).and_then(|b| clean(&b)).ok_or_else(unread)?;
    }
    let ([w, h], mb) = (p.size, p.bytes.len() as f64 / 1e6);
    let shape = w as f64 / h.max(1) as f64;
    if mb > limits.max_mb {
        return Err(no(format!("The picture for {name} is {mb:.1} MB. This model takes up to {} MB.", limits.max_mb)));
    }
    if w.min(h) < limits.min_side as usize {
        return Err(no(format!("The picture for {name} is {w} by {h}. This model needs at least {} on each side.", limits.min_side)));
    }
    if let Some(most) = limits.max_side.filter(|most| w.max(h) > *most as usize) {
        return Err(no(format!("The picture for {name} is {w} by {h}. This model takes up to {most} on each side. Make the picture smaller first.")));
    }
    if shape < limits.aspect_min - 1e-6 || shape > limits.aspect_max + 1e-6 {
        return Err(no(format!("The picture for {name} is too wide or too tall for this model.")));
    }
    Ok(p)
}

impl Picture {
    pub fn mime(&self) -> String {
        format!("image/{}", if self.kind == "jpg" { "jpeg" } else { self.kind })
    }

    pub fn base64(&self, with_type: bool) -> String {
        let text = STANDARD.encode(&self.bytes);
        if with_type { format!("data:{};base64,{text}", self.mime()) } else { text }
    }
}
