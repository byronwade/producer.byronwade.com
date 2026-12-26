//! Interchange: move a cut to and from other editors, and say plainly what each file could not carry.
pub mod edl;
pub mod fcp7;
pub mod fcpxml;
pub mod model;
pub mod otio;
pub mod paths;
pub mod time;
pub mod xml;

use media_core::{local_path, Result};
use model::{finish, Report, Timeline};
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, time::Instant};
use time::Rate;

pub const JOBS: &[(&str, media_core::Job)] = &[("interchange", run)];

const MAX_BYTES: u64 = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Otio,
    Edl,
    Fcp7,
    Fcpxml,
}

impl Format {
    pub fn parse(text: &str) -> Result<Format> {
        Ok(match text {
            "otio" => Format::Otio,
            "edl" => Format::Edl,
            "fcp7" => Format::Fcp7,
            "fcpxml" => Format::Fcpxml,
            "aaf" => return Err(NO_AAF.into()),
            _ => return Err("Choose otio, edl, fcp7 or fcpxml".into()),
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Format::Otio => "otio",
            Format::Edl => "edl",
            Format::Fcp7 => "fcp7",
            Format::Fcpxml => "fcpxml",
        }
    }
    fn extension(self) -> &'static str {
        if self == Format::Fcp7 { "xml" } else { self.name() }
    }
}

const NO_AAF: &str = "AAF is not supported. Nothing was read or written. In the other app, export Final Cut Pro XML, FCPXML, OTIO or EDL instead";

/// What a file needs that its format does not store, or which of several timelines to read.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub rate: Option<Rate>,
    pub start: Option<String>,
    pub sequence: Option<String>,
}

fn decode(bytes: &[u8], report: &mut Report) -> Result<String> {
    let wide = |b: &[u8], join: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = b.chunks_exact(2).map(|p| join([p[0], p[1]])).collect();
        String::from_utf16(&units).map_err(|_| "This file's text is damaged".to_string())
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            if let Ok(t) = std::str::from_utf8(bytes) {
                return Ok(t.into());
            }
            if bytes.contains(&0) || matches!(bytes.trim_ascii_start().first(), Some(b'<' | b'{')) {
                return Err("This is not a timeline file this app can read".into());
            }
            report.add("note", "The text was not UTF-8, so it was read as Western European. Check names with accents", "", "");
            Ok(bytes.iter().map(|b| *b as char).collect())
        }
    }
}

/// Read any supported format. The type comes from the contents, never from the file name.
pub fn read(bytes: &[u8], options: &Options) -> Result<(Format, Timeline, Report)> {
    if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return Err(format!("This is an AAF or another Microsoft compound file. {NO_AAF}"));
    }
    if bytes.starts_with(b"\x1f\x8b") || bytes.starts_with(b"PK") {
        return Err("This is a compressed project file, which this converter does not read. Export Final Cut Pro XML, FCPXML, OTIO or EDL from the app that made it".into());
    }
    let mut report = Report::default();
    let text = decode(bytes, &mut report)?;
    let sequence = options.sequence.as_deref();
    let (format, mut line) = match text.trim_start().chars().next() {
        None => return Err("This file is empty".into()),
        Some('{') => (Format::Otio, otio::read(&text, sequence, &mut report)?),
        Some('<') => {
            let root = xml::parse(&text)?;
            match root.name.as_str() {
                "xmeml" => (Format::Fcp7, fcp7::read(&root, sequence, &mut report)?),
                "fcpxml" => (Format::Fcpxml, fcpxml::read(&root, sequence, &mut report)?),
                other => return Err(format!("This XML file is not a timeline. It starts with <{}>", other.chars().take(40).collect::<String>())),
            }
        }
        Some(_) => {
            let edit = |l: &str| l.split_whitespace().next().is_some_and(|w| w.len() <= 6 && w.bytes().all(|b| b.is_ascii_digit()));
            if !text.lines().any(|l| l.trim_start().to_uppercase().starts_with("TITLE:") || edit(l)) {
                return Err("This is not a timeline file this app can read".into());
            }
            let rate = options.rate.ok_or("An EDL does not store its frame rate. Choose the rate it was made at")?;
            let line = edl::read(&text, rate, options.start.as_deref(), &mut report)?;
            if let Some(w) = sequence.filter(|w| *w != line.name) {
                return Err(format!("This EDL holds one timeline, \"{}\", and none called {w}", line.name));
            }
            (Format::Edl, line)
        }
    };
    if format != Format::Edl && options.rate.is_some_and(|r| r != line.rate) {
        report.add("note", format!("The file says {}, so the frame rate you chose was not used", line.rate.label()), "", "");
    }
    if let Some(start) = options.start.as_deref().filter(|s| format != Format::Edl && line.rate.parse(s, line.drop) != Ok(line.start)) {
        report.add("note", format!("The start timecode you chose, {start}, was not used. Only an EDL needs one. This timeline starts at {}", line.timecode(0)), "", "");
    }
    finish(&mut line, &mut report)?;
    if line.clips().next().is_none() {
        report.add("note", "This timeline has no clips", "", "");
    }
    Ok((format, line, report))
}

pub fn write(line: &Timeline, format: Format) -> Result<(String, Report)> {
    let mut report = Report::default();
    let text = match format {
        Format::Otio => otio::write(line, &mut report),
        Format::Edl => edl::write(line, &mut report),
        Format::Fcp7 => fcp7::write(line, &mut report),
        Format::Fcpxml => fcpxml::write(line, &mut report),
    }?;
    Ok((text, report))
}

fn text<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| format!("{key} must be text")),
    }
}

/// A new file name that Windows accepts.
fn safe_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).take(100).collect();
    let clean = clean.trim_matches([' ', '.']);
    let base = clean.split('.').next().unwrap_or("").to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT"));
    if clean.is_empty() { "timeline".into() } else if device { format!("_{clean}") } else { clean.into() }
}

fn run(output: &Path, config: &Value) -> Result<Value> {
    let clock = Instant::now();
    let mut path = local_path(&config["source"])?;
    // Newer Final Cut Pro exports are a folder with the XML inside.
    if path.is_dir() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fcpxmld")) {
        path = path.join("Info.fcpxml");
    }
    let size = fs::metadata(&path).ok().filter(|m| m.is_file()).ok_or("Select an existing timeline file")?.len();
    let target = text(config, "format")?.map(Format::parse).transpose()?;
    let rate = match config.get("rate") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).ok_or("rate must be a number such as 23.976, 25 or 29.97")?;
            Some(Rate::from_f64(n)?)
        }
    };
    let options = Options { rate, start: text(config, "start_timecode")?.map(String::from), sequence: text(config, "sequence")?.map(String::from) };
    if size > MAX_BYTES {
        return Err("This timeline file is larger than 256 MB, which is too large to open safely".into());
    }
    let bytes = fs::read(&path).map_err(|e| format!("Cannot read this file: {e}"))?;
    let (source, mut line, mut report) = read(&bytes, &options)?;
    let media = paths::relink(&mut line, config, &mut report)?;
    let stages = report.entries.len();
    let mut saved = Value::Null;
    if let Some(format) = target {
        let (text, made) = write(&line, format)?;
        report.append(made);
        let name = safe_name(paths::stem(&path.to_string_lossy()));
        let file = output.join(format!("{name}.{}", format.extension()));
        fs::File::create_new(&file).and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("Cannot save the timeline: {e}"))?;
        saved = json!(file);
    }
    let count = |k| line.tracks.iter().filter(|t| t.kind == k).count();
    let mut entries = report.json();
    for (i, e) in entries.as_array_mut().into_iter().flatten().enumerate() {
        e["step"] = json!(if i < stages { "read" } else { "write" });
    }
    Ok(json!({
        "source": path, "source_format": source.name(), "format": target.map(Format::name), "output": saved,
        "timeline": {
            "name": line.name, "rate": line.rate.label(), "rate_exact": format!("{}/{}", line.rate.num, line.rate.den),
            "drop_frame": line.drop, "start": line.timecode(0), "frames": line.length(), "end": line.timecode(line.length()),
            "video_tracks": count(model::Kind::Video), "audio_tracks": count(model::Kind::Audio), "clips": line.clips().count(),
        },
        "counts": report.counts(), "report": entries, "media": media, "ms": clock.elapsed().as_millis() as u64,
    }))
}
