//! Stereo and 5.1 sound: channel order, downmix and loudness for each layout.
use crate::{desk::Desk, ff, frames, media_file, number, options::{maybe, only_keys, text}, round, source::{heard, Source}, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const HZ: u64 = 48000;
const NAMES: [&str; 6] = ["L", "R", "C", "LFE", "Ls", "Rs"];

pub struct Layout {
    pub channels: usize,
    /// 32-bit float, before the final gain.
    pub work: PathBuf,
    pub gain: f64,
    pub notes: Vec<String>,
}

impl Layout {
    pub fn name(&self) -> &'static str {
        if self.channels == 6 { "5.1" } else { "stereo" }
    }
    pub fn file(&self) -> String {
        format!("work-{}.wav", self.channels)
    }
}

pub struct Plan {
    inputs: Vec<PathBuf>,
    /// Filters that bring each input to timed 48 kHz sound, then join and mix them.
    graph: String,
    outputs: Vec<usize>,
    pub downmix: Option<Value>,
    pub order: Vec<&'static str>,
    target: Option<f64>,
    ceiling: f64,
    /// The ceiling was asked for, so it holds for every layout.
    strict: bool,
    /// Named files that held two channels and were made one.
    pub joined: Vec<String>,
    /// When the first sound starts and the last one ends, counted from the first frame.
    span: (f64, f64),
    pub notes: Vec<String>,
}

/// Where each of L R C LFE Ls Rs sits in a source order.
fn places(order: &str) -> Result<[usize; 6]> {
    match order {
        "smpte" => Ok([0, 1, 2, 3, 4, 5]),
        "film" => Ok([0, 2, 1, 5, 3, 4]),
        _ => Err("source_order must be smpte (L R C LFE Ls Rs) or film (L C R Ls Rs LFE)".into()),
    }
}

fn level(config: &Value, key: &str, default: f64) -> Result<f64> {
    number(config, key, default, -60., 6.)
}

/// How many channels the only sound track of a file has.
fn channels(file: &Path) -> Result<u64> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=channels", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    v["streams"][0]["channels"].as_u64().filter(|n| *n > 0).ok_or("The channels of a sound file could not be counted".into())
}

/// Whether the two sides of a file mostly cancel each other out when they are added.
fn cancels(file: &Path) -> Result<bool> {
    let log = frames::fill(2, |c| {
        c.args(["-v", "info", "-nostats"]);
        ff::input(c, file);
        c.args(["-map", "0:a:0", "-af", "pan=3.0|c0=c0|c1=c1|c2=0.5*c0+0.5*c1,astats=measure_overall=none:measure_perchannel=RMS_level", "-f", "null", "-"]);
    })?;
    let levels: Vec<f64> = log.lines().filter_map(|l| l.split_once("RMS level dB:"))
        .map(|l| l.1.trim().parse().ok().filter(|v: &f64| v.is_finite()).unwrap_or(-200.)).collect();
    let [left, right, both] = levels[..] else { return Err("The sides of a sound file could not be compared".into()) };
    // Sound on one side only, or two unrelated sides, end 3 to 6 dB lower. Anything far below that was lost.
    Ok(left.max(right) > -90. && both < left.max(right) - 10.)
}

/// `start` is the time of the first frame, which the sound must share.
pub fn plan(config: &Value, source: &Source, start: f64) -> Result<Option<Plan>> {
    let none = json!({});
    let config = match &config["audio"] {
        Value::Bool(false) => return Ok(None),
        Value::Null | Value::Bool(true) => &none,
        v => v,
    };
    only_keys(config, &["track", "tracks", "files", "source_order", "layouts", "center_db", "surround_db", "lfe_db", "target_lufs", "true_peak"])?;
    let order = text(config, "source_order")?;
    let place = places(order.unwrap_or("smpte"))?;
    let mut notes = Vec::new();
    let (mut joined, mut span) = (Vec::new(), (0., 0.));
    // Each input is (file, stream, channel count, time to remove from its front).
    let mut inputs = vec![source.file.clone()];
    let mut parts: Vec<(usize, usize, u64, f64)> = Vec::new();
    let ways = ["track", "tracks", "files"].iter().filter(|k| !config[**k].is_null()).count();
    if ways > 1 {
        return Err("Use only one of track, tracks and files".into());
    }
    let track = |n: u64| {
        let s = source.sound.get(n as usize).ok_or("This file has no such audio track")?;
        Ok::<_, String>((0, n as usize, s.channels, start))
    };
    if let Some(files) = config["files"].as_object() {
        let names: &[&str] = if files.len() == 2 { &NAMES[..2] } else { &NAMES };
        if files.len() != names.len() || !names.iter().all(|n| files.contains_key(*n)) {
            return Err("Name sound files L and R, or L, R, C, LFE, Ls and Rs".into());
        }
        inputs.clear();
        let mut lengths = Vec::new();
        for name in names {
            let file = media_file(&files[*name])?;
            let info = ff::probe(&file)?;
            if info.audio.len() != 1 {
                return Err(format!("The {name} file must hold exactly one sound track"));
            }
            let end = heard(&file)?.into_values().map(|s| s.1).fold(info.start, f64::max);
            lengths.push((name.to_string(), end - info.start));
            inputs.push(file);
            let count = channels(&inputs[inputs.len() - 1])?;
            match count {
                1 => {}
                2 if cancels(&inputs[inputs.len() - 1])? => {
                    return Err(format!("The {name} file is stereo, and its two sides cancel each other out when they are made one. Export the side you want as a mono file."));
                }
                2 => joined.push(name.to_string()),
                n => return Err(format!("The {name} file has {n} channels, but it stands for one. Export it as a mono file.")),
            }
            parts.push((inputs.len() - 1, 0, count, 0.));
        }
        span = (0., lengths.iter().map(|l| l.1).fold(0., f64::max));
        if !joined.is_empty() {
            notes.push(format!("These channel files were stereo, so each was made one channel from half of its left and half of its right: {}. Sound on one side only is 6 dB quieter for it.", joined.join(", ")));
        }
        notes.extend(uneven(&lengths));
    } else if let Some(list) = config["tracks"].as_array() {
        if !matches!(list.len(), 2 | 6) {
            return Err("tracks must list 2 or 6 mono tracks".into());
        }
        for n in list {
            parts.push(track(n.as_u64().ok_or("tracks must be a list of track numbers")?)?);
        }
        if parts.iter().any(|p| p.2 != 1) {
            return Err("Every entry in tracks must be a mono track. Use track for one that already holds all channels.".into());
        }
    } else if !config["files"].is_null() || !config["tracks"].is_null() {
        return Err("files must name each channel, and tracks must be a list".into());
    } else {
        if source.sound.is_empty() && config["track"].is_null() {
            return Ok(None);
        }
        if source.sound.len() > 1 && config["track"].is_null() {
            notes.push(format!("The file has {} sound tracks. Only the first, track 0, was used. Choose another with track, or join mono tracks with tracks.", source.sound.len()));
        }
        parts.push(track(number(config, "track", 0., 0., 63.)? as u64)?);
    }

    let channels = if parts.len() > 1 { parts.len() } else { parts[0].2 as usize };
    if !matches!(channels, 1 | 2 | 6) {
        return Err(format!("This sound has {channels} channels. Mono, stereo and 5.1 are supported. 7.1 and object sound such as Atmos are not."));
    }
    if parts.len() == 1 && channels == 6 && order.is_none() {
        let layout = &source.sound[parts[0].1].layout;
        if !layout.starts_with("5.1") {
            notes.push(format!("The file calls its layout {layout}. The order L R C LFE Ls Rs was assumed."));
        }
    }

    if config["files"].is_null() {
        let heard = heard(&source.file)?;
        let used: Vec<_> = parts.iter().filter_map(|p| Some((p.1, *heard.get(&source.sound[p.1].stream)?))).collect();
        let first = source.base + start;
        span.0 = used.iter().map(|u| u.1.0 - first).fold(f64::INFINITY, f64::min);
        span.1 = used.iter().map(|u| u.1.1 - first).fold(0., f64::max);
        notes.extend(uneven(&used.iter().map(|u| (format!("track {}", u.0), u.1.1 - u.1.0)).collect::<Vec<_>>()));
    }

    let mut graph = String::new();
    for (i, (input, stream, _, start)) in parts.iter().enumerate() {
        graph += &format!("[{input}:a:{stream}]asetpts=PTS-{start:.6}/TB,aresample={HZ}:async=1:first_pts=0,");
        // Channels are counted by position from here on, whatever the file calls its layout.
        graph += &match (parts.len(), i) {
            (1, _) => "anull[in];".into(),
            // Without padding, joining stops at the end of the shortest one.
            _ if parts[i].2 == 2 => format!("pan=mono|c0=0.5*c0+0.5*c1,apad[p{i}];"),
            _ => format!("pan=mono|c0=c0,apad[p{i}];"),
        };
    }
    if parts.len() > 1 {
        let all: String = (0..parts.len()).map(|i| format!("[p{i}]")).collect();
        graph += &format!("{all}amerge=inputs={}[in];", parts.len());
    }
    let named = |at: usize| format!("c{}", if channels == 6 && config["files"].is_null() { place[at] } else { at });

    let mut outputs = match &config["layouts"] {
        Value::Null if channels == 6 => vec![6, 2],
        Value::Null => vec![2],
        Value::Array(list) if !list.is_empty() => list
            .iter()
            .map(|v| match v.as_str() {
                Some("5.1") => Ok(6),
                Some("stereo") => Ok(2),
                _ => Err("layouts can hold 5.1 and stereo"),
            })
            .collect::<std::result::Result<Vec<_>, _>>()?,
        _ => return Err("layouts can hold 5.1 and stereo".into()),
    };
    outputs.dedup();
    if outputs.len() > 2 || (outputs.len() == 2 && outputs[0] == outputs[1]) {
        return Err("List each layout once".into());
    }
    if outputs.contains(&6) && channels != 6 {
        return Err("A 5.1 master needs a 5.1 mix or six channel files. Surround sound is never made up from stereo.".into());
    }

    let (center, surround) = (level(config, "center_db", -3.0103)?, level(config, "surround_db", -3.0103)?);
    let lfe = maybe(config, "lfe_db", -60., 6.)?;
    let ratio = |db: f64| 10f64.powf(db / 20.);
    if outputs.len() == 2 {
        graph += "[in]asplit[s0][s1];";
    }
    for (i, out) in outputs.iter().enumerate() {
        let from = if outputs.len() == 2 { format!("s{i}") } else { "in".into() };
        let mix = match (out, channels) {
            (6, _) => format!("5.1(side)|{}", (0..6).map(|i| format!("c{i}={}", named(i))).collect::<Vec<_>>().join("|")),
            (_, 6) => {
                let side = |own: usize, back: usize| {
                    let mut sum = format!("{}+{:.6}*{}+{:.6}*{}", named(own), ratio(center), named(2), ratio(surround), named(back));
                    if let Some(db) = lfe {
                        sum += &format!("+{:.6}*{}", ratio(db), named(3));
                    }
                    sum
                };
                format!("stereo|c0={}|c1={}", side(0, 4), side(1, 5))
            }
            (_, 1) => "stereo|c0=c0|c1=c0".into(),
            _ => "stereo|c0=c0|c1=c1".into(),
        };
        graph += &format!("[{from}]pan={mix},apad,atrim=end_sample=SAMPLES[o{i}];");
    }
    graph.pop();
    if channels == 1 {
        notes.push("The mono sound was placed equally on both sides".into());
    }
    Ok(Some(Plan {
        inputs,
        graph,
        downmix: (channels == 6 && outputs.contains(&2))
            .then(|| json!({"center_db": round(center), "surround_db": round(surround), "lfe_db": lfe, "rule": "L + C + Ls and R + C + Rs"})),
        order: if channels == 6 { place_names(&place, config["files"].is_null()) } else { NAMES[..channels].to_vec() },
        outputs,
        target: maybe(config, "target_lufs", -31., -9.)?,
        ceiling: number(config, "true_peak", -1., -9., 0.)?,
        strict: !config["true_peak"].is_null(),
        joined,
        span,
        notes,
    }))
}

/// Say which channels end before the longest one.
fn uneven(lengths: &[(String, f64)]) -> Option<String> {
    let longest = lengths.iter().map(|l| l.1).fold(0., f64::max);
    let short: Vec<_> = lengths.iter().filter(|l| longest - l.1 > 0.1).map(|(n, t)| format!("{n} ({:.1} s early)", longest - t)).collect();
    (!short.is_empty()).then(|| format!("Some channels end before the others and are silent from there: {}", short.join(", ")))
}

/// The source order as people write it.
fn place_names(place: &[usize; 6], reorder: bool) -> Vec<&'static str> {
    let mut names = NAMES.to_vec();
    if reorder {
        for (i, at) in place.iter().enumerate() {
            names[*at] = NAMES[i];
        }
    }
    names
}

#[derive(Clone, Copy)]
pub struct Level {
    pub integrated: f64,
    pub range: f64,
    pub peak: f64,
    /// Highest stored sample, which is what gets cut flat above 0.
    sample: f64,
}

impl Level {
    pub fn json(&self) -> Value {
        let floor = |v: f64| if v <= -70. { Value::Null } else { json!(v) };
        json!({"lufs": floor(self.integrated), "range": self.range, "true_peak": floor(self.peak)})
    }
}

pub fn measure(file: &Path, track: usize) -> Result<Level> {
    let log = ff::ffmpeg(|c| {
        ff::input(c, file);
        c.args(["-map", &format!("0:a:{track}"), "-vn", "-af", "ebur128=peak=true+sample:framelog=quiet", "-f", "null", "-"]);
    })?;
    let summary = log.rsplit_once("Summary:").ok_or("No loudness measurement")?.1;
    let read = |part: &str, key: &str| {
        let word = summary.split_once(part)?.1.lines().find_map(|l| l.trim().strip_prefix(key))?.split_whitespace().next()?;
        if word.contains("inf") || word == "nan" { Some(-120.) } else { word.parse().ok() }
    };
    Ok(Level {
        integrated: read("Integrated loudness:", "I:").ok_or("No loudness measurement")?,
        range: read("Loudness range:", "LRA:").unwrap_or(0.),
        peak: read("True peak:", "Peak:").ok_or("No peak measurement")?,
        sample: read("Sample peak:", "Peak:").ok_or("No peak measurement")?,
    })
}

impl Plan {
    /// The named channel files, or nothing if the sound comes from the source itself.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.inputs.iter().map(PathBuf::as_path)
    }

    /// What was left out, because the sound must begin and end with the picture. A tenth of a second is only padding.
    pub fn trimmed(&self, picture: f64) -> Vec<String> {
        let (before, after) = (-self.span.0, self.span.1 - picture);
        let mut notes = Vec::new();
        if before > 0.1 {
            notes.push(format!("The sound starts {before:.1} s before the picture. That part was left out."));
        }
        if after > 0.1 {
            notes.push(format!("The sound runs {after:.1} s past the end of the picture. That part was left out."));
        }
        notes
    }

    pub fn layouts(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.outputs.iter().map(|n| if *n == 6 { "5.1" } else { "stereo" })
    }

    /// Mix each layout to a work file of exactly `samples`, and decide its gain.
    pub fn render(&self, desk: &Desk, samples: u64, threads: usize) -> Result<Vec<Layout>> {
        let mut layouts: Vec<Layout> = self
            .outputs
            .iter()
            .map(|&channels| Layout { channels, work: desk.folder.join(format!("work-{channels}.wav")), gain: 0., notes: Vec::new() })
            .collect();
        for l in &layouts {
            desk.file(&l.file())?;
        }
        // Only real faults are logged, so anything in the log is worth telling.
        let log = frames::fill(threads, |c| {
            for file in &self.inputs {
                ff::input(c, file);
            }
            c.args(["-filter_complex", &self.graph.replace("SAMPLES", &samples.to_string())]);
            for (i, l) in layouts.iter().enumerate() {
                c.args(["-map", &format!("[o{i}]"), "-c:a", "pcm_f32le", "-rf64", "auto"]).arg(&l.work);
            }
        })?;
        if let (false, Some(l)) = (log.trim().is_empty(), layouts.first_mut()) {
            l.notes.push("The sound of the source looks damaged or cut short. Listen to the whole result before you use it.".into());
        }
        for l in &mut layouts {
            let level = measure(&l.work, 0)?;
            let room = self.ceiling - level.peak;
            if let Some(target) = self.target {
                if level.integrated <= -69.9 {
                    l.notes.push(format!("The {} sound is silent, so its level was left alone", l.name()));
                    continue;
                }
                l.gain = target - level.integrated;
                if l.gain > room {
                    l.notes.push(format!("The {} mix stops {:.1} LU short of {target} LUFS, because its peaks reach {} dBTP. Lower the peaks in the mix to go further.",
                        l.name(), l.gain - room, self.ceiling));
                    l.gain = room;
                }
                continue;
            }
            let folded = l.channels == 2 && self.downmix.is_some();
            // A finished mix keeps its level, unless its float samples pass full scale and would be cut flat.
            if room < 0. && (folded || self.strict || level.sample > 0.) {
                l.gain = room;
                let what = if folded { "stereo downmix".into() } else { format!("{} sound", l.name()) };
                l.notes.push(format!("The {what} was lowered {:.1} dB to keep its peaks under {} dBTP", -room, self.ceiling));
            }
        }
        Ok(layouts)
    }
}
