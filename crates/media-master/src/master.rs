//! Make one finished master: picture in the chosen color, sound layouts, tags, checks and a manifest.
use crate::{
    color::{self, Color, Convert},
    desk::Desk,
    disk::{self, Progress, Work},
    ff,
    frames::{self, Encoder, Light},
    media_file, number,
    options::{self, only_keys, text, Look},
    own::why,
    round,
    sequence::{Kind, Picture},
    sound::{self, Layout},
    source::{self, Source},
    timecode::{Rate, Timecode},
    Result,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    path::Path,
    sync::Arc,
};

struct Format {
    name: &'static str,
    extension: &'static str,
    pixels: &'static str,
    codec: &'static [&'static str],
    /// Rough bytes for each pixel, to check free space first.
    size: f64,
}

const FORMATS: [Format; 9] = [
    Format { name: "prores-422", extension: "mov", pixels: "yuv422p10le", size: 0.35, codec: &["prores_ks", "-profile:v", "2", "-vendor", "apl0"] },
    Format { name: "prores-hq", extension: "mov", pixels: "yuv422p10le", size: 0.5, codec: &["prores_ks", "-profile:v", "3", "-vendor", "apl0"] },
    Format { name: "prores-4444", extension: "mov", pixels: "yuv444p10le", size: 0.75, codec: &["prores_ks", "-profile:v", "4", "-vendor", "apl0"] },
    Format { name: "dnxhr-hqx", extension: "mov", pixels: "yuv422p10le", size: 0.5, codec: &["dnxhd", "-profile:v", "dnxhr_hqx"] },
    Format { name: "dnxhr-444", extension: "mov", pixels: "yuv444p10le", size: 1., codec: &["dnxhd", "-profile:v", "dnxhr_444"] },
    Format { name: "hevc", extension: "mp4", pixels: "yuv420p10le", size: 0.1, codec: &["libx265", "-tag:v", "hvc1", "-preset", "medium"] },
    Format { name: "av1", extension: "mp4", pixels: "yuv420p10le", size: 0.08, codec: &["libsvtav1", "-preset", "6"] },
    Format { name: "exr", extension: "exr", pixels: "", size: 6., codec: &[] },
    Format { name: "dpx", extension: "dpx", pixels: "", size: 4., codec: &[] },
];

struct Display {
    primaries: [[f64; 2]; 3],
    white: [f64; 2],
    max: f64,
    min: f64,
    origin: &'static str,
}

impl Display {
    /// The monitor the picture was judged on. That cannot be measured from the file, so say where it came from.
    fn choose(config: &Value, source: &Source, look: &Look) -> Result<Display> {
        let asked = &config["mastering_display"];
        let was = source.mastering.as_ref().filter(|_| source.color.hdr() && look.limit.is_none());
        let pair = |v: &Value| Some([v[0].as_f64()?, v[1].as_f64()?]);
        if let (true, Some(m)) = (asked.is_null(), was) {
            if let (Some(r), Some(g), Some(b), Some(w), Some(max), Some(min)) =
                (pair(&m["red"]), pair(&m["green"]), pair(&m["blue"]), pair(&m["white"]), m["max"].as_f64(), m["min"].as_f64())
            {
                return Ok(Display { primaries: [r, g, b], white: w, max, min, origin: "from the source file" });
            }
        }
        if !asked.is_null() {
            only_keys(asked, &["primaries", "max", "min"])?;
        }
        let primaries = match text(asked, "primaries")? {
            None | Some("p3-d65") => color::P3,
            Some("bt2020") => color::P2020,
            Some("bt709") => color::P709,
            Some(_) => return Err("mastering_display primaries must be p3-d65, bt2020 or bt709".into()),
        };
        let max = number(asked, "max", look.limit.unwrap_or(1000.), 100., 10000.)?;
        let min = number(asked, "min", 0.0001, 0., 5.)?;
        Ok(Display { primaries, white: color::D65, max, min, origin: if asked.is_null() { "assumed" } else { "as asked" } })
    }

    fn text(&self) -> String {
        let point = |[x, y]: [f64; 2]| format!("({},{})", (x * 50000.).round(), (y * 50000.).round());
        let [r, g, b] = self.primaries.map(point);
        format!("G{g}B{b}R{r}WP{}L({},{})", point(self.white), (self.max * 10000.).round(), (self.min * 10000.).round())
    }

    fn json(&self) -> Value {
        json!({"red": self.primaries[0], "green": self.primaries[1], "blue": self.primaries[2], "white": self.white,
            "max": self.max, "min": self.min, "origin": self.origin})
    }
}

/// MaxCLL and MaxFALL as whole numbers, the way files store them.
pub fn whole(light: &Light) -> (u64, u64) {
    (light.cll.round().min(65535.) as u64, light.fall.round().min(65535.) as u64)
}

pub fn light_json(light: &Light, start: Timecode) -> Value {
    let (cll, fall) = whole(light);
    json!({"max_cll": cll, "max_fall": fall, "max_cll_exact": round(light.cll), "max_fall_exact": round(light.fall),
        "brightest_frame": light.cll_frame, "brightest_timecode": start.add(light.cll_frame).to_string(),
        "highest_average_frame": light.fall_frame})
}

/// How many frames the decoder will give. Counting packets is quick, but a changed rate needs a real decode.
pub fn count(source: &Source, time: &Timing, threads: usize) -> Result<u64> {
    let Some(rate) = time.conform else { return Ok(time.packets) };
    let mut c = frames::quiet(threads);
    source.input(&mut c);
    let filter = format!("fps={}:start_time=0", rate.text());
    c.args(["-map", "0:V:0", "-an", "-vf", &filter, "-fps_mode", "passthrough", "-progress", "pipe:1", "-f", "null", "-"]);
    let out = c.output().map_err(ff::missing)?;
    let log = String::from_utf8_lossy(&out.stdout).into_owned();
    log.lines().rev().find_map(|l| l.strip_prefix("frame=")?.trim().parse().ok()).ok_or("The frames could not be counted".into())
}

pub fn light_pass(source: &Source, conform: Option<Rate>, convert: &Convert, threads: usize, mut each: impl FnMut(u64)) -> Result<Light> {
    let (mut light, pixels) = (Light::default(), source.width * source.height);
    frames::read(frames::decoder(source, conform, threads), pixels * 3, |i, frame| {
        light.add(frames::convert(convert, frame, None, true, threads), pixels);
        each(i + 1);
        Ok(())
    })?;
    Ok(light)
}

pub struct Timing {
    pub rate: Rate,
    pub conform: Option<Rate>,
    pub timecode: Timecode,
    /// Time of the first frame, for lining up the sound.
    pub start: f64,
    /// Pictures the file lists, before any change of rate.
    packets: u64,
}

impl Timing {
    /// How many frames should be read, when none are repeated or dropped on purpose.
    pub fn listed(&self) -> Option<u64> {
        self.conform.is_none().then_some(self.packets)
    }
}

pub fn timing(config: &Value, source: &mut Source) -> Result<Timing> {
    let asked = match &config["frame_rate"] {
        Value::Null => None,
        v => {
            let text = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
            Some(Rate::parse(&text).ok_or("frame_rate must be a number such as 23.976, or a fraction such as 24000/1001")?)
        }
    };
    let packets = source.count()?;
    let rate = asked.unwrap_or(source.rate);
    let conform = (source.variable || rate != source.rate).then_some(rate);
    if source.variable {
        source.notes.push(format!("The source has an uneven frame rate or missing pictures. It was made a steady {}.", rate.text()));
    } else if conform.is_some() {
        source.notes.push(format!("The frame rate was changed from {} to {} by repeating or dropping frames", source.rate.text(), rate.text()));
    }
    let timecode = match text(config, "start_timecode")? {
        Some(t) => Timecode::parse(t, rate)?,
        None => match source.timecode.clone() {
            None => Timecode::parse("01:00:00:00", rate)?,
            Some(t) => match Timecode::parse(&t, source.rate).and_then(|own| own.at_rate(rate)).or_else(|_| Timecode::parse(&t, rate)) {
                Ok(made) => {
                    if rate != source.rate && made.to_string() != t {
                        source.notes.push(format!("The source timecode {t} became {made}, the same time on the clock at {} frames a second", rate.text()));
                    }
                    made
                }
                Err(_) => {
                    source.notes.push(format!("The source timecode {t} does not fit {} frames a second, so this starts at 01:00:00:00. Set start_timecode to choose another.", source.rate.text()));
                    Timecode::parse("01:00:00:00", rate)?
                }
            },
        },
    };
    Ok(Timing { rate, conform, timecode, start: if conform.is_some() { 0. } else { source.start }, packets })
}

/// A file name that is safe on every system.
fn file_name(config: &Value) -> Result<String> {
    let name = text(config, "name")?.unwrap_or("master").trim();
    let ok = !name.is_empty() && name.len() <= 100 && !name.starts_with('.') && !name.ends_with('.')
        && name.chars().all(|c| c.is_alphanumeric() || " -_.".contains(c));
    let stem = name.split('.').next().unwrap_or_default().trim().to_lowercase();
    let port = |s: &str| s.strip_prefix("com").or(s.strip_prefix("lpt")).is_some_and(|n| n.chars().count() == 1 && n.chars().all(char::is_numeric));
    if ["con", "prn", "aux", "nul"].contains(&stem.as_str()) || port(&stem) {
        return Err(format!("Windows keeps the name {name} for itself. Choose another name."));
    }
    if ok { Ok(name.into()) } else { Err("Use letters, numbers, spaces, dots, dashes and underscores in the name".into()) }
}

const KEYS: [&str; 10] =
    ["file", "format", "color", "name", "frame_rate", "start_timecode", "audio", "mastering_display", "quality", "first_number"];

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &[&KEYS[..], &options::KEYS[..]].concat())?;
    let file = media_file(&config["file"])?;
    let wanted = text(config, "format")?.unwrap_or("prores-hq");
    if ["imf", "dcp", "mxf"].contains(&wanted) {
        return Err(format!("{} is not supported, because nothing here can check that such a package is valid. Make a prores-4444, exr or dpx master and have it packaged by a mastering tool.", wanted.to_uppercase()));
    }
    let format = FORMATS.iter().find(|f| f.name == wanted)
        .ok_or_else(|| format!("format must be one of {}", FORMATS.each_ref().map(|f| f.name).join(", ")))?;
    let name = file_name(config)?;
    let threads = options::threads(config)?;
    let mut source = source::open(&file, text(config, "source_color")?, text(config, "source_range")?)?;
    let writable = || color::COLORS[..color::WRITABLE].iter();
    let target = match text(config, "color")?.unwrap_or("keep") {
        "keep" => *writable()
            .find(|c| c.primaries == source.color.primaries && c.curve == source.color.curve)
            .unwrap_or(&color::COLORS[0]),
        other => *writable().find(|c| c.name == other)
            .ok_or_else(|| format!("color must be keep or one of {}", writable().map(|c| c.name).collect::<Vec<_>>().join(", ")))?,
    };
    let look = Look::new(config, &source, target)?;
    let time = timing(config, &mut source)?;
    let sound = sound::plan(config, &source, time.start)?;
    let display = if target.hdr() { Some(Display::choose(config, &source, &look)?) } else { None };
    if !target.hdr() && !config["mastering_display"].is_null() {
        return Err("mastering_display only applies to HDR masters".into());
    }
    let kind = match format.name {
        "exr" => Some(Kind::Exr),
        "dpx" => Some(Kind::Dpx),
        _ => None,
    };
    if kind.is_none() && (source.width % 2 == 1 || source.height % 2 == 1) {
        return Err("This picture has an odd width or height, which movie formats cannot hold. Use exr or dpx, or resize it first.".into());
    }
    let first = number(config, "first_number", 1., 0., 9_000_000.)? as u64;
    let quality = number(config, "quality", if format.name == "av1" { 18. } else { 14. }, 0., 51.)?;
    if !config["quality"].is_null() && !matches!(format.name, "hevc" | "av1") {
        return Err("quality only applies to hevc and av1. The other formats have a fixed quality.".into());
    }

    // The manifest comes last, so a folder that has one is complete.
    let mut names = match kind {
        None => vec![format!("{name}.{}", format.extension)],
        Some(_) => sound.iter().flat_map(|s| s.layouts()).map(|l| format!("{name}-{l}.wav")).chain(["frames".into()]).collect(),
    };
    names.extend(["frames.csv".into(), "manifest.json".into()]);
    let sources: Vec<&Path> = sound.iter().flat_map(|s| s.files()).chain([file.as_path()]).collect();
    let work = Work::new(output, names, &sources)?;
    let (desk, folder) = (&work.desk, &work.desk.folder);
    let mut progress = Progress::new(output)?;
    let mut expected = count(&source, &time, threads)?;
    let pixels = source.width * source.height;
    disk::need_space(output, (expected as f64 * pixels as f64 * format.size) as u64)?;
    let make = |tone| Convert::new(source.color, source.samples, target, look.viewing, tone, look.soft);

    // The curve and, for HEVC and AV1, the light levels must be known before the first frame is written.
    let mut peak = look.known_peak;
    let mut before = None;
    let compressed = matches!(format.name, "hevc" | "av1");
    if look.limit.is_some() && peak.is_none() {
        let light = light_pass(&source, time.conform, &make(None), threads, |n| progress.say(0.25 * n as f64 / expected as f64, "Measuring light"))?;
        (expected, peak) = (light.frames, Some(light.cll));
        before = Some(light);
    }
    let tone = peak.and_then(|p| look.tone(p));
    let convert = make(tone);
    let mut declared = None;
    if target.hdr() && compressed {
        if tone.is_some() || before.is_none() {
            let light = light_pass(&source, time.conform, &convert, threads, |n| progress.say(0.25 + 0.15 * n as f64 / expected as f64, "Measuring light"))?;
            expected = light.frames;
            declared = Some(whole(&light));
        } else {
            declared = before.as_ref().map(whole);
        }
    }

    // Nothing to convert, so the picture samples go through as they are.
    let keep = source.color == target && source.samples == color::Samples::Video && tone.is_none();
    let mut attempt = 0;
    let (light, layouts, files, rows, log) = loop {
        attempt += 1;
        let layouts = match &sound {
            Some(plan) => plan.render(desk, time.rate.samples(expected, sound::HZ), threads)?,
            None => Vec::new(),
        };
        let job = Job { desk, name: &name, format, source: &source, time: &time, target, look: &look, display: &display, declared,
            quality, threads, first, expected, keep };
        let (light, files, rows, log) = match kind {
            Some(kind) => job.sequence(kind, &convert, &layouts, &mut progress)?,
            None => job.movie(&convert, &layouts, &mut progress)?,
        };
        for l in &layouts {
            desk.drop_file(&l.file())?;
        }
        if light.frames == expected {
            break (light, layouts, files, rows, log);
        }
        if attempt == 2 {
            return Err("The source gives a different number of frames each time it is read".into());
        }
        // The file held fewer or more frames than it says. The sound must match what was really there.
        expected = light.frames;
        for f in files {
            desk.drop_file(f["file"].as_str().unwrap_or_default())?;
        }
    };

    progress.say(0.95, "Checking the result");
    let mut notes: Vec<String> = source::damage(&log, light.frames, time.listed()).into_iter().chain(source.notes.clone()).collect();
    let mut checks = json!({"frames": light.frames, "source_error": source::first_error(&log)});
    let master = if kind.is_none() {
        let path = folder.join(format!("{name}.{}", format.extension));
        check_movie(&path, &desk.file("frames.tmp")?, &light, target, &look, threads, &time, declared.unwrap_or(whole(&light)), &mut checks)?;
        path
    } else {
        folder.join("frames")
    };
    let measured = if kind.is_some() {
        files.iter().filter(|f| f["layout"].is_string()).map(|f| (f["layout"].clone(), folder.join(f["file"].as_str().unwrap()), 0)).collect::<Vec<_>>()
    } else {
        layouts.iter().enumerate().map(|(i, l)| (json!(l.name()), master.clone(), i)).collect()
    };
    let mut tracks = Vec::new();
    for ((layout, path, track), l) in measured.into_iter().zip(&layouts) {
        let mut level = sound::measure(&path, track)?.json();
        level["layout"] = layout;
        level["gain_db"] = json!(round(l.gain));
        level["order"] = if l.channels == 6 { json!(["L", "R", "C", "LFE", "Ls", "Rs"]) } else { json!(["L", "R"]) };
        tracks.push(level);
        notes.extend(l.notes.iter().cloned());
    }
    notes.extend(sound.iter().flat_map(|s| s.notes.iter().cloned().chain(s.trimmed(light.frames as f64 / time.rate.value()))));
    if display.as_ref().is_some_and(|d| d.origin == "assumed") {
        notes.push("The mastering display was assumed. Set mastering_display to the monitor this was graded on.".into());
    }
    if format.name == "dpx" && target.name != "bt709" {
        notes.push(format!("DPX has no tag for {}. Send the manifest along, or use exr.", target.name));
    }

    let mut table = String::from(if kind.is_some() { "frame,timecode,file,sha256\n" } else { "frame,timecode,sha256\n" });
    let hashes = rows.or_else(|| std::fs::read_to_string(folder.join("frames.tmp")).ok().map(|t| {
        t.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.rsplit(',').next()).map(|h| h.trim().to_string()).collect()
    })).unwrap_or_default();
    if hashes.len() as u64 != light.frames {
        return Err("The finished file does not hold every frame".into());
    }
    for (i, hash) in hashes.iter().enumerate() {
        let _ = writeln!(table, "{i},{},{hash}", time.timecode.add(i as u64));
    }
    desk.write("frames.csv", table.as_bytes())?;

    let mut list = files;
    list.push(entry(folder, "frames.csv")?);
    let last = time.timecode.add(light.frames - 1);
    let light_level = target.hdr().then(|| {
        let mut v = light_json(&light, time.timecode);
        v["written"] = json!(kind.is_none());
        v
    });
    let picture = json!({"format": format.name, "width": source.width, "height": source.height, "pixel_shape": source.shape,
        "frame_rate": time.rate.text(), "frames": light.frames, "duration": round(light.frames as f64 / time.rate.value()),
        "start_timecode": time.timecode.to_string(), "last_timecode": last.to_string(), "end_timecode": last.add(1).to_string(),
        "color": target.name, "primaries": target.tags[0], "transfer": target.tags[1], "matrix": if kind.is_some() { "rgb" } else { target.tags[2] },
        "range": if kind.is_some() { "full" } else { "video" }, "light": light_level, "mastering_display": display.as_ref().map(Display::json)});
    let source_json = json!({"file": file.file_name().map(|n| n.to_string_lossy()), "sha256": disk::hash_file(&file).map_err(|e| format!("Cannot read the source. {}", why(&e)))?,
        "color": source.color.name, "tags": source.tags, "pixels": source.pixels, "light": source.light, "mastering_display": source.mastering});
    let conversion = json!({"changed": !keep, "from": source.color.name, "to": target.name, "sdr_white": look.viewing.sdr_white, "hlg_peak": look.viewing.hlg_peak,
        "highlights": tone.map(|t| json!({"source_peak": round(t.source_peak), "peak": t.peak, "untouched_below": round(t.peak * t.knee)})),
        "out_of_range_color": if look.soft { "soft" } else { "clip" }});
    let manifest = json!({"manifest": 1, "name": name, "picture": picture, "sound": tracks, "sample_rate": sound::HZ,
        "samples": sound.as_ref().map(|_| time.rate.samples(light.frames, sound::HZ)), "source": source_json, "conversion": conversion,
        "downmix": sound.as_ref().and_then(|s| s.downmix.clone()), "joined_to_mono": sound.as_ref().map(|s| &s.joined), "frame_hashes": if kind.is_some() { "SHA-256 of each file" } else { "SHA-256 of each decoded frame, as FFmpeg's framehash writes them" },
        "files": list});
    desk.write("manifest.json", serde_json::to_string_pretty(&manifest).unwrap().as_bytes())?;
    let master = output.join(master.file_name().unwrap());
    notes.extend(work.publish()?);
    let count = list.len();
    Ok(json!({"preset": "master", "output": master, "manifest": output.join("manifest.json"), "frames_list": output.join("frames.csv"), "file_count": count, "picture": picture, "sound": tracks,
        "source_order": sound.as_ref().map(|s| &s.order), "conversion": conversion, "source": source_json, "checks": checks, "notes": notes,
        "original_preserved": true, "review_required": true}))
}

fn entry(folder: &Path, name: &str) -> Result<Value> {
    let path = folder.join(name);
    let fail = |e: std::io::Error| format!("Cannot read {name} back. {}", why(&e));
    let bytes = std::fs::metadata(&path).map_err(fail)?.len();
    Ok(json!({"file": name, "bytes": bytes, "sha256": disk::hash_file(&path).map_err(fail)?}))
}

struct Job<'a> {
    desk: &'a Arc<Desk>,
    name: &'a str,
    format: &'a Format,
    source: &'a Source,
    time: &'a Timing,
    target: Color,
    look: &'a Look,
    display: &'a Option<Display>,
    declared: Option<(u64, u64)>,
    quality: f64,
    threads: usize,
    first: u64,
    expected: u64,
    keep: bool,
}

/// Light, files, a row for each file of a sequence, and what the decoder complained about.
type Made = (Light, Vec<Value>, Option<Vec<String>>, String);

/// Raw frames on standard input, tagged with their color.
pub fn raw_input(c: &mut std::process::Command, source: &Source, rate: Rate, target: Color) {
    c.args(["-f", "rawvideo", "-pix_fmt", "yuv444p16le", "-s", &format!("{}x{}", source.width, source.height), "-r", &rate.text()]);
    tags(c, target);
}

pub fn tags(c: &mut std::process::Command, color: Color) {
    let [p, t, m] = color.tags;
    c.args(["-color_primaries", p, "-color_trc", t, "-colorspace", m, "-color_range", "tv"]);
}

impl Job<'_> {
    fn movie(&self, convert: &Convert, layouts: &[Layout], progress: &mut Progress) -> Result<Made> {
        let name = format!("{}.{}", self.name, self.format.extension);
        let path = self.desk.file(&name)?;
        let mut c = frames::quiet(self.threads);
        raw_input(&mut c, self.source, self.time.rate, self.target);
        if let Some(d) = self.display {
            // Formats that keep light levels only in the header get them filled in at the end.
            let (cll, fall) = self.declared.unwrap_or((1, 1));
            c.args(["-mastering_display", &d.text(), "-content_light", &format!("{cll},{fall}")]);
        }
        c.args(["-i", "pipe:0"]);
        for l in layouts {
            ff::input(&mut c, &l.work);
        }
        let shape = &self.source.shape;
        c.args(["-map", "0:v", "-vf", &format!("zscale=chromal=left:filter=bilinear,format={},setsar={shape}", self.format.pixels), "-c:v"]).args(self.format.codec);
        tags(&mut c, self.target);
        c.args(["-chroma_sample_location", "left"]);
        match self.format.name {
            "hevc" => {
                let hdr = if self.target.curve == color::Curve::Pq { ":hdr10=1:hdr10-opt=1" } else { "" };
                c.args(["-crf", &self.quality.to_string(), "-x265-params", &format!("log-level=error:repeat-headers=1:pools={}{hdr}", self.threads)]);
            }
            "av1" => {
                c.env("SVT_LOG", "1").args(["-crf", &self.quality.to_string(), "-svtav1-params", &format!("lp={}", self.threads.min(6))]);
            }
            _ => {}
        }
        for (i, l) in layouts.iter().enumerate() {
            c.args(["-map", &format!("{}:a", i + 1), &format!("-filter:a:{i}")]);
            // The AAC standard names its side channels as back channels.
            let (codec, rate, layout) = match (self.format.extension, l.channels) {
                ("mp4", 6) => ("aac", "448k", "5.1"),
                ("mp4", _) => ("aac", "256k", "stereo"),
                (_, 6) => ("pcm_s24le", "0", "5.1(side)"),
                _ => ("pcm_s24le", "0", "stereo"),
            };
            let relabel = if layout == "5.1" { ",channelmap=0|1|2|3|4|5:5.1" } else { "" };
            c.arg(format!("volume={:.4}dB:precision=double{relabel}", l.gain)).args([&format!("-c:a:{i}"), codec]);
            if codec == "aac" {
                c.args([&format!("-b:a:{i}"), rate]);
            }
            c.args([&format!("-metadata:s:a:{i}"), &format!("title={}", l.name())]);
        }
        c.args(["-timecode", &self.time.timecode.to_string()]);
        if self.format.extension == "mp4" {
            c.args(["-movflags", "+faststart"]);
        }
        c.arg(&path);

        let pixels = self.source.width * self.source.height;
        let mut encoder = Encoder::start(c, pixels * 3)?;
        let mut light = Light::default();
        let log = frames::read(frames::decoder(self.source, self.time.conform, self.threads), pixels * 3, |i, frame| {
            let mut out = encoder.frame()?;
            light.add(frames::convert(convert, frame, Some(&mut out), self.keep, self.threads), pixels);
            encoder.send(out)?;
            progress.say(0.4 + 0.4 * (i + 1) as f64 / self.expected as f64, "Writing the master");
            Ok(())
        })?;
        encoder.finish()?;
        if self.display.is_some() && self.declared.is_none() {
            fill_light(&path, whole(&light))?;
        }
        Ok((light, vec![entry(&self.desk.folder, &name)?], None, log))
    }

    fn sequence(&self, kind: Kind, convert: &Convert, layouts: &[Layout], progress: &mut Progress) -> Result<Made> {
        self.desk.sub_folder("frames")?;
        let shape = self.source.shape.split_once('/').and_then(|(a, b)| Some(a.parse::<f32>().ok()? / b.parse::<f32>().ok()?)).unwrap_or(1.);
        let (width, height) = (self.source.width, self.source.height);
        let picture = Picture { kind, width, height, shape, color: self.target, viewing: self.look.viewing };
        let (mut light, mut files, mut rows) = (Light::default(), Vec::new(), Vec::new());
        // Writing and hashing run beside the color work.
        let (send, receive) = std::sync::mpsc::sync_channel::<(String, Vec<u8>)>(3);
        let desk = self.desk.clone();
        let writer = std::thread::spawn(move || -> Result<Vec<String>> {
            let mut hashes = Vec::new();
            for (name, data) in receive {
                let mut hash = Sha256::new();
                hash.update(&data);
                desk.write(&name, &data)?;
                hashes.push(disk::hex(hash));
            }
            Ok(hashes)
        });
        let read = frames::read(frames::decoder(self.source, self.time.conform, self.threads), width * height * 3, |i, frame| {
            let number = self.first + i;
            let (data, sum) = picture.write(convert, frame, self.time.timecode.add(i), number, self.threads);
            light.add(sum, width * height);
            let name = format!("frames/{}.{number:07}.{}", self.name, self.format.extension);
            files.push((name.clone(), data.len()));
            progress.say(0.4 + 0.5 * (i + 1) as f64 / self.expected as f64, "Writing frames");
            send.send((name, data)).map_err(|_| "A frame could not be saved".to_string())
        });
        drop(send);
        let hashes = writer.join().map_err(|_| "The frame writer stopped")??;
        let log = read?;
        let mut list = Vec::new();
        for ((name, bytes), hash) in files.into_iter().zip(hashes) {
            // Read back what is really on the disk.
            if disk::hash_file(&self.desk.folder.join(&name)).map_err(|e| format!("Cannot read {name} back. {}", why(&e)))? != hash {
                return Err(format!("{name} changed while it was being saved. Check this drive."));
            }
            rows.push(format!("{name},{hash}"));
            list.push(json!({"file": name, "bytes": bytes, "sha256": hash}));
        }
        for l in layouts {
            let name = format!("{}-{}.wav", self.name, l.name());
            let to = self.desk.file(&name)?;
            frames::fill(self.threads, |c| {
                ff::input(c, &l.work);
                c.args(["-af", &format!("volume={:.4}dB:precision=double", l.gain), "-c:a", "pcm_s24le", "-rf64", "auto"]);
                c.args(["-timecode", &self.time.timecode.to_string()]).arg(&to);
            })?;
            let mut e = entry(&self.desk.folder, &name)?;
            e["layout"] = json!(l.name());
            list.push(e);
        }
        Ok((light, list, Some(rows), log))
    }
}

/// Write measured light levels into the space the header already has for them.
fn fill_light(path: &Path, (cll, fall): (u64, u64)) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let fail = |e: std::io::Error| format!("Cannot write the light levels. {}", why(&e));
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(path).map_err(fail)?;
    let end = file.metadata().map_err(fail)?.len();
    let mut at = 0;
    while at + 16 <= end {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).map_err(fail)?;
        file.read_exact(&mut head).map_err(fail)?;
        let size = match u32::from_be_bytes(head[..4].try_into().unwrap()) {
            1 => u64::from_be_bytes(head[8..].try_into().unwrap()),
            0 => end - at,
            n => n as u64,
        };
        if &head[4..8] == b"moov" {
            let mut moov = vec![0; size.min(end - at) as usize];
            file.seek(SeekFrom::Start(at)).map_err(fail)?;
            file.read_exact(&mut moov).map_err(fail)?;
            let spot = moov.windows(8).position(|w| w == b"\0\0\0\x0cclli").ok_or("The master has no place for light levels")?;
            file.seek(SeekFrom::Start(at + spot as u64 + 8)).map_err(fail)?;
            file.write_all(&[(cll as u16).to_be_bytes(), (fall as u16).to_be_bytes()].concat()).map_err(fail)?;
            return file.sync_all().map_err(fail);
        }
        at += size.max(8);
    }
    Err("The master has no header".into())
}

/// Decode the finished movie from the start: count and hash every frame, compare its brightness with
/// what was sent, and measure its light again.
#[allow(clippy::too_many_arguments)]
fn check_movie(path: &Path, hashes: &Path, sent: &Light, target: Color, look: &Look, threads: usize, time: &Timing, written: (u64, u64), checks: &mut Value) -> Result<()> {
    let back = source::open(path, None, None)?;
    if back.color != target || back.rate != time.rate {
        return Err("The finished file lost its color tags or frame rate".into());
    }
    let mut c = frames::quiet(threads);
    ff::input(&mut c, path);
    c.args(["-filter_complex", "[0:V:0]split[a][b];[b]zscale=filter=bilinear,format=yuv444p16le[c]", "-map", "[c]", "-fps_mode", "passthrough", "-f", "rawvideo", "-"]);
    c.args(["-map", "[a]", "-fps_mode", "passthrough", "-f", "framehash", "-hash", "sha256"]).arg(hashes);
    let reader = Convert::reader(target, look.viewing);
    let (mut got, pixels) = (Light::default(), back.width * back.height);
    let log = frames::read(c, pixels * 3, |_, frame| {
        got.add(frames::convert(&reader, frame, None, true, threads), pixels);
        Ok(())
    })?;
    if let Some(e) = source::first_error(&log) {
        return Err(format!("The finished file does not read back cleanly: {e}"));
    }
    if got.frames != sent.frames {
        return Err(format!("The finished file has {} frames, but {} were sent", got.frames, sent.frames));
    }
    let off = got.luma.iter().zip(&sent.luma).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max) as f64 / 64.;
    checks["largest_frame_brightness_error"] = json!(round(off));
    checks["brightness_unit"] = json!("10-bit steps, average over one frame");
    checks["tags"] = back.tags;
    checks["timecode"] = json!(back.timecode);
    // Compression smooths or overshoots fine detail, so these differ a little from the levels before it.
    if target.hdr() {
        checks["decoded_max_cll"] = json!(round(got.cll));
        checks["decoded_max_fall"] = json!(round(got.fall));
        let tagged = back.light.ok_or("The finished file lost its light levels")?;
        if (tagged["max_cll"].as_u64(), tagged["max_fall"].as_u64()) != (Some(written.0), Some(written.1)) || back.mastering.is_none() {
            return Err("The finished file carries the wrong light levels".into());
        }
        checks["written_light"] = tagged;
        checks["written_mastering_display"] = json!(back.mastering);
    }
    if off > 16. {
        return Err("A frame of the finished file does not match its source".into());
    }
    Ok(())
}
