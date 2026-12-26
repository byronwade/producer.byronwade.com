//! Reading frames from videos and stills as they are meant to look: upright, square pixels, normal color.
use crate::{color::{self, Rgb}, picture::Picture, Result};
use media_core::ff;
use serde_json::Value;
use std::{io::{BufRead, BufReader, Read}, path::{Path, PathBuf}, process::Stdio, sync::mpsc::channel, time::SystemTime};

pub struct Footage {
    pub file: PathBuf,
    /// Size as shown.
    pub w: usize,
    pub h: usize,
    /// Zero for a still.
    pub duration: f64,
    pub rate: f64,
    pub hdr: bool,
    /// A still that could only be read in part.
    pub damaged: bool,
    /// The plain color laid under a picture with see-through parts.
    pub under: Option<Rgb>,
    /// Who else writes to FFmpeg's log: whatever opens the file rather than its pictures.
    openers: Vec<String>,
    /// Turns the stored picture into the shown one.
    look: String,
    stamp: Option<(u64, SystemTime)>,
}

fn stamp(file: &Path) -> Option<(u64, SystemTime)> {
    let m = file.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// A line of FFmpeg's log that says part of a picture could not be read. `openers` are parts that
/// only read the file's wrapping, and complain about things that do not touch the picture.
fn hurt(line: &str, openers: &[String]) -> bool {
    let from = line.trim_start_matches('[').split([' ', '#', ']']).next().unwrap_or("");
    (line.contains("] [error] ") || line.contains("] [fatal] ")) && from != "in" && !openers.iter().any(|o| o == from || from.split(',').any(|f| f == o))
}

/// The first picture as FFmpeg hands it over: turned, mirrored and so on. Phones, cameras and
/// editors each note this in their own way, so the answer is taken from the result.
struct Shown {
    w: f64,
    h: f64,
    /// Width of one pixel over its height.
    pixel: f64,
    kind: String,
    damaged: bool,
}

fn shown(file: &Path, openers: &[String]) -> Result<Shown> {
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-nostats", "-loglevel", "repeat+level+info", "-nostdin", "-threads", "2"]);
    ff::input(&mut c, file);
    c.args(["-map", "0:V:0", "-an", "-vf", "showinfo=checksum=0", "-frames:v", "1", "-f", "null", "-"]);
    let out = c.output().map_err(ff::missing)?;
    let log = String::from_utf8_lossy(&out.stderr);
    let part = |k: &str| log.lines().find(|l| l.starts_with("[Parsed_showinfo") && l.contains(" pts:"))?.split_once(k)?.1.split_whitespace().next().map(str::to_string);
    let pair = |k: &str, by: char| { let t = part(k)?; let (a, b) = t.split_once(by)?; Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?)) };
    let (w, h) = pair(" s:", 'x').ok_or("The pictures in this file cannot be read. It may be damaged.")?;
    let pixel = pair(" sar:", '/').map(|(a, b)| a / b).filter(|r| (0.2..5.).contains(r)).unwrap_or(1.);
    Ok(Shown { w, h, pixel, kind: part(" fmt:").unwrap_or_default(), damaged: log.lines().any(|l| hurt(l, openers)) })
}

pub fn open(file: &Path) -> Result<Footage> {
    let stamp = stamp(file);
    let probe = ff::probe(file)?;
    if probe.video.is_none() {
        return Err("This file has no picture".into());
    }
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries",
        "stream=avg_frame_rate,color_space,color_transfer,field_order:format=format_name", "-of", "json"]);
    ff::input(&mut c, file);
    let v: Value = serde_json::from_slice(&c.output().map_err(ff::missing)?.stdout).map_err(|_| "Cannot read this file")?;
    let s = &v["streams"][0];
    let ratio = |k: &str, by: char| s[k].as_str().and_then(|t| { let (a, b) = t.split_once(by)?; Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?) }).filter(|r| r.is_finite() && *r > 0.);
    let wrap = v["format"]["format_name"].as_str().unwrap_or("");
    let still = wrap.contains("image2") || wrap.ends_with("_pipe") || wrap == "ico";
    let openers: Vec<String> = wrap.split(',').map(Into::into).collect();
    let first = shown(file, &openers)?;
    let (mut w, mut h, pixel) = (first.w, first.h, first.pixel);
    if w.min(h) < 16. || w.max(h) > 16384. {
        return Err("Pictures must be between 16 and 16384 pixels on each side".into());
    }
    // Anything over 4K gains nothing in a thumbnail. Sides are even for the filters' sake.
    let k = (3840. / (w * pixel).max(h)).min(1.);
    if pixel != 1. || k < 1. {
        w = (w * pixel * k / 2.).round() * 2.;
        h = (h * k / 2.).round() * 2.;
    }
    let hdr = matches!(s["color_transfer"].as_str(), Some("smpte2084" | "arib-std-b67"));
    let rgb = matches!(s["color_space"].as_str(), Some("gbr" | "rgb"));
    // Without a tag, sites and players take HD as BT.709 and smaller pictures as BT.601.
    let matrix = match s["color_space"].as_str() {
        Some("bt709") => "bt709",
        Some("bt2020nc" | "bt2020c") => "bt2020",
        Some("smpte170m" | "bt470bg") => "bt601",
        _ if still || h.min(w) < 720. => "bt601",
        _ => "bt709",
    };
    let mut look = String::new();
    if matches!(s["field_order"].as_str(), Some("tt" | "bb" | "tb" | "bt")) {
        look += "yadif,";
    }
    if hdr {
        look += "zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=mobius:peak=4.93:desat=0,zscale=t=bt709:m=bt709:r=pc,format=gbrp,";
    }
    look += &if hdr || rgb { "scale=W:H:flags=area,format=rgb24".to_string() } else { format!("scale=W:H:in_color_matrix={matrix}:flags=area+accurate_rnd+full_chroma_int,format=rgb24") };
    let mut f = Footage {
        file: file.into(), w: w as usize, h: h as usize, duration: if still { 0. } else { probe.duration.max(probe.video.unwrap_or(0.)) },
        rate: ratio("avg_frame_rate", '/').filter(|r| *r < 1000.).unwrap_or(30.), hdr, damaged: still && first.damaged, under: None, openers, look, stamp,
    };
    if ["rgba", "bgra", "argb", "abgr", "yuva", "gbrap", "ya8", "ya16", "pal8"].iter().any(|k| first.kind.contains(k)) {
        f.under = under(&f)?;
    }
    Ok(f)
}

/// What to lay under see-through parts: light under a dark picture and dark under a light one. None when nothing is see-through.
fn under(f: &Footage) -> Result<Option<Rgb>> {
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-threads", "2"]);
    ff::input(&mut c, &f.file);
    let out = c.args(["-map", "0:V:0", "-an", "-vf", "format=gbrap,premultiply=inplace=1,scale=64:64:flags=area,format=rgba", "-frames:v", "1", "-f", "rawvideo", "-"]).output().map_err(ff::missing)?.stdout;
    // A film can begin solid and clear later on.
    if f.duration == 0. && out.chunks_exact(4).all(|c| c[3] > 252) {
        return Ok(None);
    }
    let (light, solid) = out.chunks_exact(4).fold((0., 0.), |s, c| (s.0 + c[0] as f64 * 0.3 + c[1] as f64 * 0.59 + c[2] as f64 * 0.11, s.1 + c[3] as f64 / 255.));
    Ok(Some(if light > solid * 150. { [28, 30, 36] } else { color::WHITE }))
}

/// How many frames a job was handed, and how many were held back because the file is damaged there.
#[derive(Default)]
pub struct Seen {
    pub good: usize,
    pub damaged: usize,
}

pub enum Which {
    All,
    /// Only frames that stand alone in the file. Fast on long videos.
    Keys,
    /// Frames at least this far apart.
    Every(f64),
    /// The one frame at this time.
    At(f64),
}

impl Footage {
    pub fn untouched(&self) -> bool {
        self.stamp.is_some() && stamp(&self.file) == self.stamp
    }

    /// Size for a picture no longer than `most` on its longer side.
    pub fn within(&self, most: usize) -> (usize, usize) {
        let k = (most as f64 / self.w.max(self.h) as f64).min(1.);
        let size = |v: usize| ((v as f64 * k).round() as usize).max(2);
        (size(self.w), size(self.h))
    }

    /// Hand each frame with its time to `each`, until it says stop. Frames of a video that build on
    /// damaged ones are held back.
    pub fn frames(&self, from: f64, to: f64, which: Which, (w, h): (usize, usize), mut each: impl FnMut(f64, Picture) -> bool) -> Result<Seen> {
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostats", "-loglevel", "repeat+level+info", "-nostdin", "-threads", "2"]);
        if matches!(which, Which::Keys) {
            c.args(["-skip_frame", "nokey"]);
        }
        // Begin a little early, then drop by time, so a frame has the same time however it is reached.
        let seek = (from - 0.5).max(0.);
        if seek > 0. && self.duration > 0. {
            c.args(["-ss", &format!("{seek:.6}")]);
        }
        ff::input(&mut c, &self.file);
        // Told of every frame read, so it is known when damage ends, and again of those chosen.
        let mut filter = String::from("settb=1/1000000,showinfo@read=checksum=0,");
        if self.duration > 0. {
            let (a, b) = (from - seek, to - seek);
            filter += &match which {
                Which::At(t) => format!("select='between(t,{:.6},{:.6})',", t - seek - 0.0006, t - seek + 0.0006),
                Which::Every(gap) => format!("select='between(t,{:.6},{b:.6})*(isnan(prev_selected_t)+gte(t-prev_selected_t,{gap:.6}))',", a - 0.0006),
                _ => format!("select='between(t,{:.6},{b:.6})',", a - 0.0006),
            };
        }
        let look = self.look.replace("W:H", &format!("{w}:{h}"));
        // Color hidden in see-through parts must not leak into the rest when the size changes.
        filter += &if self.under.is_some() { format!("format=gbrap,premultiply=inplace=1,scale={w}:{h}:flags=area,format=rgba") } else { look };
        filter += ",showinfo@kept=checksum=0";
        let deep = if self.under.is_some() { 4 } else { 3 };
        c.args(["-map", "0:V:0", "-an", "-fps_mode", "passthrough", "-vf", &filter]);
        if self.duration > 0. {
            c.args(["-t", &format!("{:.6}", to - seek + 0.001)]);
        }
        if self.duration == 0. || matches!(which, Which::At(_)) {
            c.args(["-frames:v", "1"]);
        }
        c.args(["-f", "rawvideo", "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
        let log = BufReader::new(child.stderr.take().unwrap());
        let (send, times) = channel();
        let (openers, still) = (self.openers.clone(), self.duration == 0.);
        // A frame leaves the decoder a little after it is read, so the end of damage is not believed at once.
        let sure = if matches!(which, Which::Keys) { 4 } else { 24 };
        let words = std::thread::spawn(move || {
            let mut last = Vec::new();
            let mut since = None;
            for line in log.split(b'\n').map_while(|l| l.ok()) {
                let line = String::from_utf8_lossy(&line).into_owned();
                let about = line.starts_with("[showinfo@").then(|| line.split_once(" pts:")).flatten();
                if let Some((who, rest)) = about {
                    if who.starts_with("[showinfo@kept") {
                        let _ = send.send((rest.split_whitespace().next().and_then(|t| t.parse::<i64>().ok()), since.is_some() && !still));
                    } else if let Some(n) = &mut since {
                        *n += 1;
                        // A frame that stands alone starts afresh.
                        if *n > sure && rest.contains(" iskey:1") { since = None }
                    }
                } else if line.contains("] [error] ") || line.contains("] [fatal] ") {
                    if hurt(&line, &openers) { since = Some(0) }
                    if last.len() < 200 { last.push(line) }
                }
            }
            last
        });
        let mut pipe = child.stdout.take().unwrap();
        let (mut seen, mut stopped) = (Seen::default(), false);
        loop {
            let mut rgb = vec![0; w * h * deep];
            if pipe.read_exact(&mut rgb).is_err() {
                break;
            }
            let (t, damaged) = times.recv().unwrap_or_default();
            if damaged {
                seen.damaged += 1;
                continue;
            }
            let t = t.map_or(from, |t| t as f64 / 1e6 + seek);
            if let Some(u) = self.under {
                rgb = rgb.chunks_exact(4).flat_map(|c| [0, 1, 2].map(|i| (c[i] as u32 + u[i] as u32 * (255 - c[3] as u32) / 255).min(255) as u8)).collect();
            }
            seen.good += 1;
            if !each(if self.duration > 0. { t } else { 0. }, Picture::new(w, h, rgb)) {
                stopped = true;
                break;
            }
        }
        if stopped {
            let _ = child.kill();
        }
        drop(pipe);
        let end = child.wait().map_err(|e| e.to_string())?;
        let log = words.join().unwrap_or_default();
        if seen.good + seen.damaged == 0 && !end.success() {
            media_core::can_read(&self.file)?;
            return Err(format!("Cannot read the pictures in this file: {}", log.iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join(" ")));
        }
        Ok(seen)
    }

    /// The full-size frame shown at `t`, exactly as `frames` gave its time.
    pub fn still(&self, t: f64) -> Result<Picture> {
        let mut got = None;
        let seen = self.frames(t, t + 0.001, Which::At(t), (self.w, self.h), |_, p| { got = Some(p); false })?;
        let hurt = || "The video is damaged at this moment. Choose another one.".to_string();
        if seen.damaged > 0 {
            return Err(hurt());
        }
        if got.is_none() {
            // A time a person chose: the frame on screen then began a little earlier.
            let (low, high) = ((t - 1.).max(0.), t + 0.0006);
            let mut at = None;
            let seen = self.frames(low, high, Which::All, (16, 16), |x, _| { at = Some(x); true })?;
            if seen.damaged > 0 {
                return Err(hurt());
            }
            if at.is_none() {
                self.frames(low, t + 1., Which::All, (16, 16), |x, _| { at = Some(x); false })?;
            }
            let x = at.ok_or_else(|| format!("There is no picture at {t} seconds"))?;
            self.frames(x, x + 0.001, Which::At(x), (self.w, self.h), |_, p| { got = Some(p); false })?;
        }
        got.ok_or_else(|| format!("There is no picture at {t} seconds"))
    }
}
