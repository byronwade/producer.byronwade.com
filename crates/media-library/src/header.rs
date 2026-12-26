//! Reads what a scan needs straight from the header of a plain WAV or MP4 file. Starting ffprobe takes a second
//! or more on a busy computer, and this takes a millisecond. It knows only the common layouts and never guesses:
//! anything else gives `None`, and ffprobe reads the file instead. `tests/header.rs` compares the two.
use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path};

#[derive(Debug, Default, PartialEq)]
pub struct Header {
    pub seconds: f64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub fps: Option<f64>,
    pub video: Option<&'static str>,
    pub audio: Option<&'static str>,
    pub channels: Option<i64>,
    pub rate: Option<i64>,
    pub tracks: i64,
    pub created: Option<String>,
}

pub fn read(path: &Path) -> Option<Header> {
    let ending = path.extension()?.to_str()?.to_ascii_lowercase();
    match ending.as_str() {
        "wav" => wav(&mut File::open(path).ok()?),
        "mp4" | "mov" | "m4v" | "m4a" => mp4(&mut File::open(path).ok()?),
        _ => None,
    }
}

fn big(data: &[u8], at: usize, bytes: usize) -> Option<u64> {
    Some(data.get(at..at + bytes)?.iter().fold(0, |n, b| n << 8 | *b as u64))
}
fn little(data: &[u8], at: usize, bytes: usize) -> Option<u64> {
    Some(data.get(at..at + bytes)?.iter().rev().fold(0, |n, b| n << 8 | *b as u64))
}

fn wav(file: &mut File) -> Option<Header> {
    let end = file.metadata().ok()?.len();
    let mut head = [0; 12];
    file.read_exact(&mut head).ok()?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" { return None }
    let (mut at, mut form, mut data, mut counted) = (12, None, None, None);
    while at + 8 <= end {
        let mut chunk = [0; 8];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut chunk).ok()?;
        let size = little(&chunk, 4, 4)?;
        if at + 8 + size > end { return None }
        let mut body = vec![0; size.min(4096) as usize];
        file.read_exact(&mut body).ok()?;
        match &chunk[..4] {
            b"fmt " => form = Some(body),
            b"fact" => counted = little(&body, 0, 4),
            // Sound for a receiver can be packed in a WAV and is not what the header says.
            b"data" if body.windows(4).any(|w| matches!(w, [0xFE, 0x7F, 0x01, 0x80] | [0x72, 0xF8, 0x1F, 0x4E] | [0x7F, 0xFE, 0x80, 0x01])) => return None,
            b"data" if data.is_none() => data = Some(size),
            b"LIST" | b"JUNK" | b"PAD " | b"FLLR" => {}
            _ => return None,
        }
        at += 8 + size + size % 2;
    }
    let (form, data) = (form?, data?);
    let (mut code, channels, rate, block, bits) = (little(&form, 0, 2)?, little(&form, 2, 2)?, little(&form, 4, 4)?, little(&form, 12, 2)?, little(&form, 14, 2)?);
    if code == 0xFFFE {
        const PLAIN: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];
        if form.get(26..40)? != PLAIN || little(&form, 18, 2)? != bits { return None }
        code = little(&form, 24, 2)?;
    }
    let codec = match (code, bits) { (1, 8) => "pcm_u8", (1, 16) => "pcm_s16le", (1, 24) => "pcm_s24le", (1, 32) => "pcm_s32le", (3, 32) => "pcm_f32le", (3, 64) => "pcm_f64le", _ => return None };
    if data == 0 || rate == 0 || channels == 0 || block != channels * bits / 8 || counted.is_some_and(|n| n != data / block) { return None }
    Some(Header { seconds: (data / block) as f64 / rate as f64, audio: Some(codec), channels: Some(channels as i64), rate: Some(rate as i64), tracks: 1, ..Header::default() })
}

type Atom<'a> = ([u8; 4], &'a [u8]);

/// The parts of one box, or `None` when their sizes do not add up.
fn atoms(mut data: &[u8]) -> Option<Vec<Atom<'_>>> {
    let mut out = Vec::new();
    while data.len() >= 8 {
        let size = big(data, 0, 4)? as usize;
        // Older cameras end a list with four zero bytes.
        if size == 0 { break }
        if size < 8 { return None }
        out.push((data[4..8].try_into().ok()?, data.get(8..size)?));
        data = &data[size..];
    }
    Some(out)
}
fn find<'a>(list: &[Atom<'a>], kind: &[u8; 4]) -> Option<&'a [u8]> {
    list.iter().find(|a| &a.0 == kind).map(|a| a.1)
}

fn mp4(file: &mut File) -> Option<Header> {
    let end = file.metadata().ok()?.len();
    let (mut at, mut moov) = (0, None);
    while at < end {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head[..8]).ok()?;
        let (kind, mut size, mut skip) = (&head[4..8].to_vec(), big(&head, 0, 4)?, 8);
        if size == 1 {
            file.read_exact(&mut head[8..]).ok()?;
            (size, skip) = (big(&head, 8, 8)?, 16);
        }
        if size < skip || at.checked_add(size)? > end || at == 0 && kind != b"ftyp" { return None }
        match kind.as_slice() {
            b"moov" if moov.is_none() && size < 64 << 20 => {
                let mut body = vec![0; (size - skip) as usize];
                file.read_exact(&mut body).ok()?;
                moov = Some(body);
            }
            b"ftyp" | b"mdat" | b"free" | b"skip" | b"wide" | b"uuid" | b"udta" | b"meta" => {}
            _ => return None,
        }
        at += size;
    }
    movie(&moov?)
}

/// Turned a quarter, upright (or upside down), or neither.
fn quarter(matrix: &[u8]) -> Option<bool> {
    let n = |i: usize| big(matrix, i * 4, 4);
    match (n(0)?, n(1)?, n(3)?, n(4)?) {
        (a, 0, 0, d) if a != 0 && d != 0 => Some(false),
        (0, b, c, 0) if b != 0 && c != 0 => Some(true),
        _ => None,
    }
}

fn movie(moov: &[u8]) -> Option<Header> {
    let parts = atoms(moov)?;
    if parts.iter().any(|p| matches!(&p.0, b"mvex" | b"cmov")) { return None }
    let head = find(&parts, b"mvhd")?;
    let wide = head.first()? == &1;
    let (created, scale, long, matrix) = if wide { (big(head, 4, 8)?, big(head, 20, 4)?, big(head, 24, 8)?, 52) } else { (big(head, 4, 4)?, big(head, 12, 4)?, big(head, 16, 4)?, 36) };
    if scale == 0 || long == 0 || long >= u32::MAX as u64 || big(head, matrix, 4)? != 0x10000 || quarter(head.get(matrix..)?)? { return None }
    let mut h = Header { seconds: long as f64 / scale as f64, created: (created > 0).then(|| date(created.checked_sub(EPOCH).unwrap_or(created))), ..Header::default() };
    for (_, trak) in parts.iter().filter(|p| &p.0 == b"trak") {
        let trak = atoms(trak)?;
        // Chapter pictures are a picture track too, but not one to show.
        if find(&trak, b"tref").is_some_and(|t| atoms(t).is_none_or(|t| find(&t, b"chap").is_some())) { return None }
        // An empty stretch before the track, or a cut inside it, changes how long the file plays.
        if let Some(edits) = find(&trak, b"edts") {
            let list = find(&atoms(edits)?, b"elst")?;
            let from = if list.first()? == &1 { big(list, 16, 8)? >> 63 } else { big(list, 12, 4)? >> 31 };
            if big(list, 4, 4)? != 1 || from != 0 { return None }
        }
        let media = atoms(find(&trak, b"mdia")?)?;
        let kind = find(&media, b"hdlr")?.get(8..12)?;
        if kind != b"vide" && kind != b"soun" { continue }
        let table = atoms(find(&atoms(find(&media, b"minf")?)?, b"stbl")?)?;
        let list = find(&table, b"stsd")?;
        let entry = &list.get(8..)?;
        if big(list, 4, 4)? != 1 { return None }
        let (code, entry) = *atoms(entry)?.first()?;
        if kind == b"soun" {
            h.tracks += 1;
            if h.tracks == 1 { (h.audio, h.channels, h.rate) = aac(code, entry)? }
        } else if h.video.is_none() {
            h.video = Some(match &code {
                b"avc1" | b"avc3" => "h264",
                b"hvc1" | b"hev1" => "hevc",
                b"av01" => "av1",
                b"vp09" => "vp9",
                b"apco" | b"apcs" | b"apcn" | b"apch" | b"ap4h" | b"ap4x" => "prores",
                _ => return None,
            });
            if find(&atoms(entry.get(78..)?)?, b"clap").is_some() { return None }
            let place = find(&trak, b"tkhd")?;
            let turned = quarter(place.get(if place.first()? == &1 { 52 } else { 40 }..)?)?;
            let (w, t) = (Some(big(entry, 24, 2)? as i64), Some(big(entry, 26, 2)? as i64));
            (h.width, h.height) = if turned { (t, w) } else { (w, t) };
            let head = find(&media, b"mdhd")?;
            let scale = big(head, if head.first()? == &1 { 20 } else { 12 }, 4)?;
            let times = find(&table, b"stts")?;
            let (mut frames, mut long) = (0, 0);
            for i in 0..big(times, 4, 4)? as usize {
                let count = big(times, 8 + i * 8, 4)?;
                frames += count;
                long += count * big(times, 12 + i * 8, 4)?;
            }
            if frames == 0 || long == 0 || h.width == Some(0) || h.height == Some(0) { return None }
            h.fps = Some(frames as f64 * scale as f64 / long as f64);
        }
    }
    (h.video.is_some() || h.audio.is_some()).then_some(h)
}

type Sound = (Option<&'static str>, Option<i64>, Option<i64>);

/// Plain AAC, whose own setup says more than the entry around it.
fn aac(code: [u8; 4], entry: &[u8]) -> Option<Sound> {
    if &code != b"mp4a" { return None }
    // QuickTime has longer entries, with the setup one box further in.
    let from = *[28, 44, 64].get(big(entry, 8, 2)? as usize)?;
    let list = atoms(entry.get(from..)?)?;
    let list = find(&list, b"wave").map_or(Some(list), atoms)?;
    let all = find(&list, b"esds")?;
    let mut rest = all.get(4..)?;
    let mut open = |tag: u8, skip: usize| -> Option<&[u8]> {
        if rest.first()? != &tag { return None }
        let bytes = rest[1..].iter().take(4).position(|b| b & 0x80 == 0)? + 1;
        let long = rest[1..=bytes].iter().fold(0usize, |n, b| n << 7 | (*b & 0x7F) as usize);
        let body = rest.get(1 + bytes..1 + bytes + long)?;
        rest = body.get(skip..)?;
        Some(body)
    };
    if open(3, 3)?.get(2)? & 0xE0 != 0 || open(4, 13)?.first()? != &0x40 { return None }
    let setup = open(5, 0)?;
    let bits = |at: usize, n: usize| (at..at + n).try_fold(0u32, |v, i| Some(v << 1 | (setup.get(i / 8)? >> (7 - i % 8) & 1) as u32));
    let rate = *[96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8000].get(bits(5, 4)? as usize)?;
    let channels = match bits(9, 4)? { n @ 1..=6 => n as i64, 7 => 8, _ => return None };
    // Low rates can hide a doubled rate and a second channel, unless the setup says there is none.
    let extended = if bits(16, 11) == Some(0x2B7) { bits(27, 5)? != 5 || bits(32, 1)? != 0 } else { rate <= 24_000 };
    (bits(0, 5)? == 2 && bits(13, 3)? == 0 && !extended).then_some((Some("aac"), Some(channels), Some(rate)))
}

/// Seconds from 1904, where MP4 dates start, to 1970.
const EPOCH: u64 = 2_082_844_800;

fn date(seconds: u64) -> String {
    // Days counted from March 1 of year 0, so a leap day comes last.
    let (days, left) = ((seconds / 86_400 + 719_468) as i64, seconds % 86_400);
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (d, m) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    format!("{:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", era * 400 + year + (m <= 2) as i64, left / 3600, left / 60 % 60, left % 60)
}
