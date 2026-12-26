//! Looking inside pictures and clips by decoding them, never by trusting a name.
use crate::util::*;
use media_core::ff;
use serde_json::Value;
use std::{
    fs::File,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct Media {
    /// "video" or "picture".
    pub kind: &'static str,
    pub extension: &'static str,
    pub width: u64,
    pub height: u64,
    pub sound: bool,
    /// Decoded frames, counted. 1 for a picture.
    pub frames: u64,
    /// Average rate as FFprobe writes it, such as "24000/1001".
    pub rate: String,
    pub seconds: f64,
}

/// What the first bytes say, whatever the file is called.
fn sniff(path: &Path) -> Result<(&'static str, &'static str)> {
    let mut b = Vec::new();
    File::open(path).and_then(|f| f.take(4096).read_to_end(&mut b)).map_err(io("Cannot read this file"))?;
    let at = |n: usize, what: &[u8]| b.get(n..n + what.len()) == Some(what);
    Ok(if at(0, b"\x89PNG\r\n\x1a\n") {
        ("picture", "png")
    } else if at(0, b"\xff\xd8\xff") {
        ("picture", "jpg")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        ("picture", "webp")
    } else if at(4, b"ftyp") {
        ("video", if at(8, b"qt  ") { "mov" } else { "mp4" })
    } else if at(0, b"\x1a\x45\xdf\xa3") {
        ("video", if b.windows(4).any(|w| w == b"webm") { "webm" } else { "mkv" })
    } else {
        return Err(problem("wrong_type", "This file is not a video or picture that Studio can use."));
    })
}

/// Run to the end or stop at the deadline. Both pipes are drained, so neither can block it.
fn run(c: &mut Command, limit: Duration) -> Result<(bool, String, String)> {
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let (mut kept, mut block) = (Vec::new(), [0u8; 8192]);
            while let Ok(n @ 1..) = r.read(&mut block) {
                kept.extend_from_slice(&block[..n.min((1usize << 20).saturating_sub(kept.len()))]);
            }
            String::from_utf8_lossy(&kept).into_owned()
        })
    };
    let out = drain(Box::new(child.stdout.take().unwrap()));
    let err = drain(Box::new(child.stderr.take().unwrap()));
    let end = Instant::now() + limit;
    let ok = loop {
        if let Some(s) = child.try_wait().map_err(io("Cannot check this file"))? {
            break s.success();
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(problem("too_slow", "This file took too long to check."));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    Ok((ok, out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

const LONGEST: Duration = Duration::from_secs(1800);

/// Header details only. `frames` is 0 for a video until it is decoded.
pub fn probe(path: &Path) -> Result<Media> {
    let (kind, extension) = sniff(path)?;
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-show_entries",
        "format=duration:stream=codec_type,width,height,avg_frame_rate,duration:stream_disposition=attached_pic:stream_side_data=rotation", "-of", "json"]);
    ff::input(&mut c, path);
    let (ok, out, _) = run(&mut c, Duration::from_secs(60))?;
    let v: Value = serde_json::from_str(&out).unwrap_or_default();
    let picture = list(&v, "streams").iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    let Some(s) = picture.filter(|_| ok) else {
        return Err(problem("damaged_media", if kind == "picture" { "This picture cannot be opened." } else { "This clip cannot be opened." }));
    };
    let turned = list(s, "side_data_list").iter().any(|d| d["rotation"].as_i64().is_some_and(|r| r % 180 != 0));
    let (w, h) = (s["width"].as_u64().unwrap_or(0), s["height"].as_u64().unwrap_or(0));
    let secs = |v: &Value| v["duration"].as_str().and_then(|s| s.parse::<f64>().ok());
    Ok(Media {
        kind,
        extension,
        width: if turned { h } else { w },
        height: if turned { w } else { h },
        sound: list(&v, "streams").iter().any(|s| s["codec_type"] == "audio"),
        frames: (kind == "picture") as u64,
        rate: tidy(text(s, "avg_frame_rate")),
        seconds: if kind == "picture" { 0. } else { secs(s).or_else(|| secs(&v["format"])).unwrap_or(0.) },
    })
}

/// "24/1" is "24". FFprobe's rounding of NTSC rates is put back.
fn tidy(rate: &str) -> String {
    let (a, b) = rate.split_once('/').unwrap_or((rate, "1"));
    let n = a.parse::<f64>().unwrap_or(0.) / b.parse::<f64>().unwrap_or(1.);
    let near = crate::RATES.iter().find(|r| (crate::story::rate(r) - n).abs() < 0.0005 * n.max(1.));
    near.map_or_else(|| if b == "1" { a.into() } else { rate.into() }, |r| r.to_string())
}

fn frames_line(log: &str) -> u64 {
    log.lines().rev().find_map(|l| l.strip_prefix("frame=")?.trim().parse().ok()).unwrap_or(0)
}

/// Decode the whole file. Any damage is an error, and the frame count is a real count.
pub fn inspect(path: &Path) -> Result<Media> {
    let mut m = probe(path)?;
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error", "-threads", "2"]);
    ff::input(&mut c, path);
    c.args(["-map", "0:V:0", "-map", "0:a?", "-fps_mode:v", "passthrough", "-f", "null", "-progress", "pipe:1", "-"]);
    let (ok, out, err) = run(&mut c, LONGEST)?;
    let frames = frames_line(&out);
    if !ok || frames == 0 || !err.trim().is_empty() {
        let what = if m.kind == "picture" { "This picture is damaged or incomplete." } else { "This clip is damaged or incomplete." };
        return Err(problem("damaged_media", what).with(serde_json::json!({"log": err.chars().take(400).collect::<String>()})));
    }
    m.frames = frames;
    if m.kind == "video" {
        let fps = crate::story::rate(&m.rate);
        let counted = frames as f64 / fps;
        // A steady rate gives a more exact length than the header does.
        if fps > 0. && (m.seconds <= 0. || (counted - m.seconds).abs() < 1.5 / fps) {
            m.seconds = counted;
        }
    }
    Ok(m)
}

/// Save the first and last decodable frames at full size, from `range` seconds or the whole file.
/// Returns the size of the pictures.
pub fn ends(path: &Path, range: Option<(f64, f64)>, frames: Option<u64>, folder: &Path) -> Result<()> {
    let build = |filter: &str, out: &[&str]| {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error", "-n", "-threads", "2"]);
        if let Some((from, to)) = range {
            c.args(["-ss", &from.to_string(), "-t", &(to - from).to_string()]);
        }
        ff::input(&mut c, path);
        c.args(["-map", "0:V:0", "-fps_mode:v", "passthrough"]);
        if !filter.is_empty() {
            c.args(["-vf", filter]);
        }
        c.args(out);
        c
    };
    let failed = || problem("damaged_media", "The first and last frames of this clip cannot be read.");
    let count = match frames {
        Some(n) => n,
        None => frames_line(&run(build("", &["-f", "null", "-progress", "pipe:1", "-"]).stdin(Stdio::null()), LONGEST)?.1),
    };
    if count == 0 {
        return Err(failed());
    }
    let last = format!("select='eq(n,0)+eq(n,{})'", count - 1);
    let mut c = build(&last, &["-f", "image2"]);
    // A relative name, because a percent sign in the folder's path would be read as a pattern.
    let (ok, _, _) = run(c.arg("frame-%d.png").current_dir(folder), LONGEST)?;
    let (one, two) = (folder.join("frame-1.png"), folder.join("frame-2.png"));
    if !ok || !one.is_file() || (count > 1) != two.is_file() {
        return Err(failed());
    }
    let done = if count > 1 { std::fs::rename(&two, folder.join("last.png")) } else { std::fs::copy(&one, folder.join("last.png")).map(|_| ()) };
    done.and_then(|_| std::fs::rename(&one, folder.join("first.png"))).map_err(io("Cannot save the first and last frames"))
}
