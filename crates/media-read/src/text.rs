//! Reads on-screen text: what it says, where it sits and when it is there.
use crate::{
    media_file, number, ocr, only,
    ocr::{Reader, Rect},
    read::{self, alike, overlap, Row},
    round, video,
    video::{End, Info},
    Result,
};
use serde_json::{json, Value};
use std::path::Path;

pub const MEANING: &str = "Share of letters that agree when the frame is read three ways. Windows does not report a confidence of its own.";

pub struct Look {
    pub time: f64,
    pub frame: i64,
    pub rows: Vec<Row>,
}

pub struct Scan {
    pub from: f64,
    pub length: Option<f64>,
    pub every: f64,
    /// Part of the picture to read, as shares: left, top, width, height.
    pub region: Rect,
    pub upside_down: bool,
}

/// Frames that look the same as the last one read are not read again.
pub fn scan(reader: &Reader, info: &Info, ask: Scan) -> Result<(Vec<Look>, usize, End)> {
    let [x, y, w, h] = ask.region;
    let (cw, ch) = ((info.width as f64 * w).max(16.), (info.height as f64 * h).max(16.));
    let scale = (cw.max(ch).clamp(1280., 1920.) / cw.max(ch)).min(6.);
    let (width, height) = ((cw * scale).round() as usize, (ch * scale).round() as usize);
    let filter = format!(
        "select='isnan(prev_selected_t)+gte(t-prev_selected_t\\,{:.6})',crop={cw:.0}:{ch:.0}:{:.0}:{:.0}:exact=1,scale={width}:{height}:flags=area+accurate_rnd",
        ask.every - 0.25 / info.fps, x * info.width as f64, y * info.height as f64
    );
    let filter = if ask.upside_down { filter + ",hflip,vflip" } else { filter };
    let (mut looks, mut last, mut read): (Vec<Look>, Vec<u8>, usize) = (Vec::new(), Vec::new(), 0);
    let ask = video::Ask { from: ask.from, length: ask.length, filter, format: "rgb24", bytes: width * height * 3 };
    let end = video::frames(info, ask, |time, rgb| {
        let rows = match looks.last() {
            Some(l) if same(&last, rgb, width) => l.rows.clone(),
            _ => {
                read += 1;
                last = rgb.to_vec();
                let mut rows = read::picture(reader, rgb, width, height)?;
                for word in rows.iter_mut().flat_map(|r| &mut r.words) {
                    let r = &mut word.rect;
                    *r = [x + r[0] * w, y + r[1] * h, r[2] * w, r[3] * h];
                }
                rows
            }
        };
        looks.push(Look { time, frame: info.frame(time), rows });
        Ok(true)
    })?;
    Ok((looks, read, end))
}

/// No small tile of the picture has changed by more than video noise.
fn same(a: &[u8], b: &[u8], width: usize) -> bool {
    const TILE: usize = 16;
    let line = width * 3;
    a.chunks(line * TILE).zip(b.chunks(line * TILE)).all(|(a, b)| {
        let mut sums = vec![0u32; width.div_ceil(TILE)];
        for (a, b) in a.chunks_exact(line).zip(b.chunks_exact(line)) {
            for ((sum, a), b) in sums.iter_mut().zip(a.chunks(TILE * 3)).zip(b.chunks(TILE * 3)) {
                *sum += a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as u32).sum::<u32>();
            }
        }
        sums.iter().all(|s| *s < 5 * (TILE * TILE * 3) as u32)
    })
}

struct Span {
    start: f64,
    end: f64,
    best: Row,
    time: f64,
    frame: i64,
    seen: usize,
    votes: Vec<(String, f64)>,
    last: Row,
    look: usize,
}

fn spans(looks: &[Look], least: f64) -> Vec<Span> {
    let mut all: Vec<Span> = Vec::new();
    for (n, look) in looks.iter().enumerate() {
        for row in look.rows.iter().filter(|r| worth(r, least)) {
            let text = row.text();
            let score = |s: &Span| {
                let (like, over) = (alike(&s.last.text(), &text), overlap(s.last.rect(), row.rect()));
                // The same words may move, as in rolling credits. A changing clock may not.
                if s.look + 1 == n && (like == 1. || like >= 0.6 && over > 0.5) { like + over } else { 0. }
            };
            let near = all.iter().enumerate().map(|(i, s)| (i, score(s))).filter(|s| s.1 > 0.).max_by(|a, b| a.1.total_cmp(&b.1));
            let sure = row.confidence();
            match near {
                Some((i, _)) => {
                    let s = &mut all[i];
                    (s.end, s.last, s.look, s.seen) = (look.time, row.clone(), n, s.seen + 1);
                    match s.votes.iter_mut().find(|v| v.0 == text) {
                        Some(v) => v.1 += sure,
                        None => s.votes.push((text, sure)),
                    }
                    let votes = |t: &str| s.votes.iter().find(|v| v.0 == t).map_or(0., |v| v.1);
                    let (new, old) = (votes(&row.text()), votes(&s.best.text()));
                    if new > old || row.text() == s.best.text() && sure > s.best.confidence() {
                        (s.best, s.time, s.frame) = (row.clone(), look.time, look.frame);
                    }
                }
                // Part of a line that was already counted, split differently this time.
                None if all.iter().any(|s| s.look == n && overlap(s.best.rect(), row.rect()) > 0.7) => {}
                None => all.push(Span {
                    start: look.time, end: look.time, best: row.clone(), time: look.time, frame: look.frame,
                    seen: 1, votes: vec![(text, sure)], last: row.clone(), look: n,
                }),
            }
        }
    }
    all
}

/// Drop specks and texture that happen to look like a letter or two.
fn worth(row: &Row, least: f64) -> bool {
    let text = row.text();
    let solid = text.chars().filter(|c| c.is_alphanumeric()).count();
    let sure = row.confidence();
    solid > 0 && sure >= least.max(if solid < 3 { 0.9 } else { 0. })
}

pub fn region(config: &Value) -> Result<Rect> {
    if config["region"].is_null() {
        return Ok([0., 0., 1., 1.]);
    }
    let list: Vec<f64> = config["region"].as_array().and_then(|l| l.iter().map(Value::as_f64).collect()).unwrap_or_default();
    match list[..] {
        [x, y, w, h] if x >= 0. && y >= 0. && w >= 0.01 && h >= 0.01 && x + w <= 1.0001 && y + h <= 1.0001 => Ok([x, y, w, h]),
        _ => Err("region must be left, top, width and height as shares of the picture, such as [0, 0.7, 1, 0.3]".into()),
    }
}

/// The part of the clip to read, as a start and an optional length. Settings count from the
/// start of the file, as a player does, and the answer counts from the first picture.
pub fn range(config: &Value, info: &Info) -> Result<(f64, Option<f64>)> {
    let from = number(config, "from", 0., 0., 1e6)?;
    let to = match &config["to"] {
        Value::Null => None,
        _ => Some(number(config, "to", 0., 0., 1e6)?),
    };
    if info.duration > 0. && from >= info.clock(info.duration) && !info.still {
        return Err("The start is after the end of this clip".into());
    }
    match to {
        Some(to) if to <= from => Err("The end must be after the start".into()),
        Some(to) if to <= info.first && !info.still => Err(format!("The picture in this clip only starts at {:.2} seconds", info.first)),
        to => {
            let from = (from - info.first).max(0.);
            Ok((from, to.map(|t| t - info.first - from)))
        }
    }
}

pub fn boxed(r: Rect) -> Value {
    json!(r.map(|v| (v * 10000.).round() / 10000.))
}

pub fn run(_output: &Path, config: &Value) -> Result<Value> {
    let file = media_file(&config["file"])?;
    only(config, &["file", "every", "minimum_confidence", "from", "to", "region", "language"])?;
    let to = number(config, "to", f64::MAX, 0., 1e6)?;
    let info = video::info(&file)?;
    let info = info.measure((to < 1e6).then_some(to))?;
    let every = number(config, "every", 1., 0.001, 3600.)?;
    let least = number(config, "minimum_confidence", 0.6, 0., 1.)?;
    let (from, length) = range(config, &info)?;
    let region = region(config)?;
    let reader = Reader::new(ocr::language(config)?)?;
    let (looks, read, end) = scan(&reader, &info, Scan { from, length, every, region, upside_down: false })?;
    let short = info.short(&end, length.map(|l| from + l), 0.5 + every);
    if looks.is_empty() {
        if from < info.duration {
            return Err("That part of the clip cannot be read. The file may be incomplete".into());
        }
        return Err("There are no frames in that part of the clip".into());
    }
    let text: Vec<Value> = spans(&looks, least).iter().map(|s| {
        json!({
            "text": s.best.text(), "confidence": round(s.best.confidence()), "box": boxed(s.best.rect()),
            "start": round(info.clock(s.start)), "end": round(info.clock(s.end)), "frames_seen": s.seen,
            "frame": s.frame, "time": round(info.clock(s.time)), "timecode": info.timecode_at(s.time),
            "words": s.best.words.iter().map(|w| json!({
                "text": w.text, "confidence": round(w.confidence), "box": boxed(w.rect)
            })).collect::<Vec<_>>(),
        })
    }).collect();
    Ok(json!({
        "file": file, "language": reader.language, "frame_rate": round(info.fps), "frame_rate_varies": info.varies(),
        "duration": round(info.duration), "picture_starts": round(info.first),
        "width": info.width, "height": info.height,
        "timecode_from": if info.timecode.is_some() { "clip" } else { "start of file" },
        "every": every, "frames_checked": looks.len(), "frames_read": read,
        "confidence_means": MEANING, "text": text,
        "warnings": short.map(|s| video::incomplete(s, info.duration)).into_iter().collect::<Vec<_>>(),
    }))
}
