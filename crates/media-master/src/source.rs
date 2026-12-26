//! What a source file says about its picture and sound, and what had to be assumed.
use crate::{color::{self, Color, Samples}, ff, own::why, timecode::Rate, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, io::{BufRead, BufReader}, path::{Path, PathBuf}, process::{Command, Stdio}};

pub struct Sound {
    /// Its number among all streams of the file.
    pub stream: u64,
    pub channels: u64,
    pub layout: String,
}

pub struct Source {
    pub file: PathBuf,
    pub width: usize,
    pub height: usize,
    /// Pixel shape, as FFmpeg writes it.
    pub shape: String,
    pub rate: Rate,
    pub variable: bool,
    /// When the file begins, on its own clock. `start` counts from there.
    pub base: f64,
    pub start: f64,
    pub duration: f64,
    average: Option<Rate>,
    /// A stream that can end anywhere, because nothing in it says how long it is.
    open_ended: bool,
    /// FFmpeg would take the name of this picture for a pattern such as shot%d.png.
    exact: bool,
    pub timecode: Option<String>,
    pub pixels: String,
    pub color: Color,
    pub samples: Samples,
    pub sound: Vec<Sound>,
    /// Mastering display and light levels already in the file.
    pub mastering: Option<Value>,
    pub light: Option<Value>,
    pub tags: Value,
    pub notes: Vec<String>,
}

fn fraction(v: &Value) -> Option<f64> {
    let (a, b) = v.as_str()?.split_once('/')?;
    Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?).filter(|v| v.is_finite())
}

/// `color` and `range` are the user's own words for a file whose tags are missing or wrong.
pub fn open(file: &Path, color: Option<&str>, range: Option<&str>) -> Result<Source> {
    let probe = |exact: bool| -> Result<_> {
        let mut c = ff::command("ffprobe");
        c.args(["-v", "error", "-show_streams", "-show_format", "-of", "json"]);
        input(&mut c, file, exact);
        let out = c.output().map_err(ff::missing)?;
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        Ok((out, v))
    };
    let (mut out, mut v) = probe(false)?;
    let exact = v["format"]["format_name"] == "image2" && file.to_string_lossy().contains('%');
    if exact {
        (out, v) = probe(true)?;
    }
    let streams = v["streams"].as_array().filter(|_| out.status.success());
    let streams = streams.ok_or_else(|| format!("Cannot read this media: {}", String::from_utf8_lossy(&out.stderr).trim()))?;
    let text = |v: &Value| v.as_str().unwrap_or("unknown").to_string();
    let secs = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    let base = secs(&v["format"]["start_time"]).unwrap_or(0.);
    let p = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("This file has no picture")?;
    let mut notes = Vec::new();

    let pixels = text(&p["pix_fmt"]);
    let mut size = [&p["width"], &p["height"]].map(|v| v.as_u64().unwrap_or(0) as usize);
    let side = |kind: &str| p["side_data_list"].as_array()?.iter().find(|s| s["side_data_type"] == kind).cloned();
    let mut shape = p["sample_aspect_ratio"].as_str().filter(|s| *s != "0:1").unwrap_or("1:1").replace(':', "/");
    if side("Display Matrix").and_then(|s| s["rotation"].as_i64()).is_some_and(|r| r % 180 != 0) {
        size.swap(0, 1);
        shape = shape.split('/').rev().collect::<Vec<_>>().join("/");
    }
    let [width, height] = size;
    if width < 16 || height < 16 || width * height > 16384 * 8640 {
        return Err("This picture size is not supported".into());
    }
    if !matches!(text(&p["field_order"]).as_str(), "unknown" | "progressive") {
        return Err("This video is interlaced. Deinterlace it first, so that every frame of the master is whole.".into());
    }

    if pixels.contains("f16") || pixels.contains("f32") {
        return Err("Floating point pictures such as EXR can be written here but not read yet. Use a ProRes, DNxHR or DPX source.".into());
    }

    let real = p["r_frame_rate"].as_str().and_then(Rate::parse);
    let average = p["avg_frame_rate"].as_str().and_then(Rate::parse);
    // Very uneven files report a tick far above any frame rate.
    let rate = real.or(average.map(Rate::standard)).ok_or("This file has no usable frame rate")?;
    let variable = average.is_some_and(|a| (a.value() / rate.value() - 1.).abs() > 0.001);

    let tags = [&p["color_primaries"], &p["color_transfer"], &p["color_space"], &p["color_range"]].map(text);
    let rgb = tags[2] == "gbr" || pixels.contains("rgb") || pixels.contains("bgr") || pixels.contains("gbr") || pixels == "pal8";
    let full = match range {
        Some("full") => true,
        Some("video") => false,
        Some(_) => return Err("source_range must be full or video".into()),
        None => rgb || tags[3] == "pc" || pixels.starts_with("yuvj"),
    };
    let samples = if rgb { Samples::Rgb } else if full { Samples::Full } else { Samples::Video };
    let color = match color {
        Some(name) => {
            notes.push(format!("Read as {name}, as asked"));
            color::find(name).ok_or_else(|| format!("source_color must be one of {}", color::COLORS.map(|c| c.name).join(", ")))?
        }
        None => from_tags(&tags, height, rgb, &mut notes)?,
    };
    if !rgb && range.is_none() && tags[3] == "unknown" && !pixels.starts_with("yuvj") {
        notes.push("The file does not say its range, so video range was assumed".into());
    }
    if pixels.starts_with("yuva") || pixels.starts_with("gbra") || pixels.contains("rgba") || pixels.contains("bgra") {
        notes.push("Transparency is not kept".into());
    }

    let mastering = side("Mastering display metadata").map(|s| {
        let at = |k: &str| json!(fraction(&s[k]));
        json!({"red": [at("red_x"), at("red_y")], "green": [at("green_x"), at("green_y")], "blue": [at("blue_x"), at("blue_y")],
            "white": [at("white_point_x"), at("white_point_y")], "min": at("min_luminance"), "max": at("max_luminance")})
    });
    let light = side("Content light level metadata").map(|s| json!({"max_cll": s["max_content"], "max_fall": s["max_average"]}));
    Ok(Source {
        file: file.to_path_buf(),
        width,
        height,
        shape,
        rate,
        variable,
        average,
        open_ended: ["mpegts", "mpeg"].contains(&v["format"]["format_name"].as_str().unwrap_or_default()),
        exact,
        base,
        start: secs(&p["start_time"]).unwrap_or(base) - base,
        duration: secs(&p["duration"]).or_else(|| secs(&v["format"]["duration"])).unwrap_or(0.),
        timecode: std::iter::once(&v["format"]).chain(streams).find_map(|s| s["tags"]["timecode"].as_str()).map(str::to_string),
        pixels,
        color,
        samples,
        sound: streams
            .iter()
            .filter(|s| s["codec_type"] == "audio")
            .map(|s| Sound { stream: s["index"].as_u64().unwrap_or(0), channels: s["channels"].as_u64().unwrap_or(0), layout: text(&s["channel_layout"]) })
            .collect(),
        mastering,
        light,
        tags: json!({"primaries": tags[0], "transfer": tags[1], "matrix": tags[2], "range": tags[3]}),
        notes,
    })
}

fn input(c: &mut Command, file: &Path, exact: bool) {
    if exact {
        c.args(["-f", "image2", "-pattern_type", "none"]);
    }
    ff::input(c, file);
}

impl Source {
    pub fn input(&self, c: &mut Command) {
        input(c, &self.file, self.exact);
    }

    /// How many pictures the file holds. On the way, find out whether they really come at a steady rate:
    /// an average hides a gap in a long recording.
    pub fn count(&mut self) -> Result<u64> {
        let mut c = ff::command("ffprobe");
        c.args(["-v", "quiet", "-select_streams", "V:0", "-show_entries", "packet=pts_time,dts_time,flags", "-of", "csv=p=0"]);
        self.input(&mut c);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
        let (mut times, mut untimed, mut frames) = (Vec::new(), Vec::new(), 0);
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line.map_err(|e| format!("The source could not be read. {}", why(&e)))?;
            let mut parts = line.split(',');
            let [time, stored, flags] = [(); 3].map(|_| parts.next().unwrap_or_default());
            // Packets that an edit list hides are read but never shown.
            if !time.is_empty() && !flags.contains('D') {
                frames += 1;
                match time.parse::<f64>() {
                    Ok(t) => times.push(t),
                    Err(_) => untimed.extend(stored.parse::<f64>()),
                }
            }
        }
        let _ = child.wait();
        if frames == 0 {
            return Err("The frames could not be counted".into());
        }
        // AVI and raw streams give no times. The average is all there is.
        if times.len() as u64 == frames {
            times.sort_by(f64::total_cmp);
            // Less than one frame off is rounding in the file. One whole frame is a missing picture.
            let steady = |r: Rate| times.iter().enumerate().all(|(i, t)| ((t - times[0]) * r.value() - i as f64).abs() < 0.75);
            self.variable = !steady(self.rate);
            if let Some(other) = self.average.map(Rate::standard).filter(|r| self.variable && steady(*r)) {
                (self.rate, self.variable) = (other, false);
            }
        }
        if self.open_ended {
            // Pictures are stored out of order, so a cut usually leaves a hole just before the last one that is shown.
            times.sort_by(f64::total_cmp);
            self.notes.push(if hole_near_the_end(&times, untimed, self.rate.value()) {
                "The source looks cut short: pictures are missing just before its end. Watch the end of the result before you use it.".into()
            } else {
                "This kind of file does not say how long it should be, so a recording that was cut off can look whole. Check that the end is there.".into()
            });
        }
        Ok(frames)
    }
}

/// Whether a picture is missing among the last ones. MPEG files with sound give no time to some of their pictures,
/// only the moment they are stored, and a picture is never shown before that. Such a picture fills a gap.
fn hole_near_the_end(times: &[f64], untimed: Vec<f64>, rate: f64) -> bool {
    let near = times.len().saturating_sub(17);
    let mut untimed = untimed.into_iter().peekable();
    let mut hole = false;
    for (i, t) in times.windows(2).enumerate() {
        for k in 1..((t[1] - t[0]) * rate).round() as u64 {
            let slot = t[0] + k as f64 / rate;
            let filled = untimed.next_if(|stored| *stored < slot + 0.5 / rate).is_some();
            hole |= !filled && i >= near;
        }
    }
    hole
}

/// When each sound stream of a file starts and ends, by its number. This reads the sound itself, because the
/// header of a recording or a stream often has no length, or a wrong one.
pub fn heard(file: &Path) -> Result<HashMap<u64, (f64, f64)>> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "quiet", "-select_streams", "a", "-show_entries", "packet=stream_index,pts_time,duration_time,flags", "-of", "csv=p=0"]);
    ff::input(&mut c, file);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let mut spans = HashMap::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.map_err(|e| format!("The sound could not be read. {}", why(&e)))?;
        let mut parts = line.split(',');
        let [stream, time, length, flags] = [(); 4].map(|_| parts.next().unwrap_or_default());
        let Ok(stream) = stream.parse::<u64>() else { continue };
        if flags.contains('D') {
            continue;
        }
        let known = spans.get(&stream).copied();
        // A piece without a time follows the one before it.
        let Some(start) = time.parse().ok().or(known.map(|s: (f64, f64)| s.1)) else { continue };
        let end = start + length.parse().unwrap_or(0.);
        spans.insert(stream, known.map_or((start, end), |s| (s.0.min(start), s.1.max(end))));
    }
    let _ = child.wait();
    Ok(spans)
}

/// What to say when a decoder complained, or gave fewer frames than the file lists.
pub fn damage(log: &str, got: u64, listed: Option<u64>) -> Option<String> {
    let short = listed.filter(|n| got < *n);
    if log.trim().is_empty() && short.is_none() {
        return None;
    }
    let read = short.map_or(got.to_string(), |n| format!("{got} of {n}"));
    Some(format!("The source looks damaged or cut short. Frames read: {read}. Watch the whole result before you use it."))
}

/// The first complaint, without FFmpeg's own labels.
pub fn first_error(log: &str) -> Option<&str> {
    log.lines().map(|l| if l.starts_with('[') { l.split_once("] ").map_or(l, |p| p.1) } else { l }.trim()).find(|l| !l.is_empty())
}

fn from_tags(tags: &[String; 4], height: usize, rgb: bool, notes: &mut Vec<String>) -> Result<Color> {
    let [primaries, transfer, matrix, _] = tags.each_ref().map(String::as_str);
    let ask = |what: &str| format!("This file uses {what}, which cannot be read safely. Choose what it really is with source_color.");
    let mut c = match primaries {
        "bt2020" => color::find("bt2020-sdr"),
        "smpte432" => color::find("display-p3"),
        "bt709" => color::find("bt709"),
        "smpte170m" | "smpte240m" => color::find("bt601-525"),
        "bt470bg" => color::find("bt601-625"),
        "unknown" | "unspecified" | "reserved" => {
            // Old rule shared by most players: small pictures follow BT.601, the rest BT.709.
            let name = match (transfer, height) {
                ("smpte2084" | "arib-std-b67", _) => "bt2020-pq",
                (_, 576) if !rgb => "bt601-625",
                (_, 1..=575) if !rgb && matrix != "bt709" => "bt601-525",
                _ => "bt709",
            };
            notes.push(format!("The file does not name its color primaries, so {} was assumed", if name == "bt2020-pq" { "bt2020" } else { name }));
            color::find(name)
        }
        other => return Err(ask(&format!("{other} primaries"))),
    }
    .unwrap();
    c.curve = match transfer {
        "smpte2084" => color::Curve::Pq,
        "arib-std-b67" => color::Curve::Hlg,
        "iec61966-2-1" => color::Curve::Srgb,
        "bt709" | "smpte170m" | "bt2020-10" | "bt2020-12" | "bt470m" => color::Curve::Bt1886,
        "unknown" | "unspecified" | "reserved" => {
            if rgb {
                color::Curve::Srgb
            } else if primaries == "bt2020" {
                return Err("This file is tagged wide color but does not say if it is standard range, PQ or HLG. Choose source_color.".into());
            } else {
                color::Curve::Bt1886
            }
        }
        other => return Err(ask(&format!("the {other} curve"))),
    };
    c.luma = match matrix {
        "bt709" => [0.2126, 0.0722],
        "bt2020nc" => [0.2627, 0.0593],
        "smpte170m" | "bt470bg" => [0.299, 0.114],
        "smpte240m" => [0.212, 0.087],
        "gbr" | "unknown" | "unspecified" | "reserved" => c.luma,
        other => return Err(ask(&format!("the {other} matrix"))),
    };
    // A plain name for the result, when the three parts match a known color.
    let known = color::COLORS.into_iter().find(|k| k.primaries == c.primaries && k.curve == c.curve && k.luma == c.luma);
    c.name = "mixed tags";
    Ok(known.unwrap_or(c))
}
