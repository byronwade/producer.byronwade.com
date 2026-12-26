//! Make a light copy for editing that has the same frames at the same times as its original.
use crate::{ff, file, media_file, number, os, round, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    process::Stdio,
    time::{Instant, SystemTime},
};

pub const FILE: &str = "proxy.mp4";
const UNFINISHED: &str = "proxy.unfinished.mp4";
/// Written into every proxy, followed by its id.
pub const MARK: &str = "LogicCut Studio proxy ";

fn new_id(output: &Path) -> String {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let seed = format!("{}|{now}|{}", output.display(), std::process::id());
    file::hex(&Sha256::digest(seed)[..16])
}

/// Fit the short side to `target`. Never enlarges, and both sides stay even.
fn fit(width: u64, height: u64, target: u64) -> (u64, u64) {
    let short = width.min(height).max(1);
    let scale = |side: u64| {
        let side = if short > target { side as f64 * target as f64 / short as f64 } else { side as f64 };
        ((side / 2.).round() as u64 * 2).max(2)
    };
    (scale(width), scale(height))
}

fn lcm(a: u64, b: u64) -> u64 {
    let (mut x, mut y) = (a, b);
    while y > 0 {
        (x, y) = (y, x % y);
    }
    a / x.max(1) * b
}

/// The source tick that sits at zero in the proxy, if every frame has moved by exactly that much.
fn same_times(source: &[i64], proxy: &[i64], step: i64) -> Option<i64> {
    let zero = source.first()? * step - proxy.first()?;
    let same = source.len() == proxy.len() && source.iter().zip(proxy).all(|(s, p)| s * step - p == zero);
    same.then_some(zero)
}

pub fn make(output: &Path, config: &Value) -> Result<Value> {
    let source = media_file(&config["source"])?;
    let target = number(config, "height", 540., 180., 2160.)? as u64;
    let threads = (number(config, "threads", 4., 1., 64.)? as u64).to_string();
    let gpu = match config.get("gpu") {
        // Off by default: a graphics card shows damaged pictures without reporting them.
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or("gpu must be true or false")?,
    };
    let (finished, unfinished) = (output.join(FILE), output.join(UNFINISHED));
    const TAKEN: &str = "This job folder already holds a proxy. Use a new one.";
    if finished.exists() {
        return Err(TAKEN.into());
    }
    // Only one job can create this file, so only its owner writes or removes it.
    fs::File::create_new(&unfinished).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => TAKEN.to_owned(),
        _ => format!("Cannot write to the job folder: {e}"),
    })?;
    let result = encode(&source, target, &threads, gpu, &unfinished, output).and_then(|value| {
        // The receipt is saved after this returns, and that would replace a file of the same name.
        if output.join("receipt.json").exists() {
            return Err("Another program put a receipt.json in the job folder. Use a new folder.".into());
        }
        os::rename_new(&unfinished, &finished).map_err(|e| {
            if finished.exists() { TAKEN.to_owned() } else { format!("Cannot name the finished proxy: {e}") }
        })?;
        Ok(value)
    });
    if result.is_err() {
        let _ = fs::remove_file(&unfinished);
    }
    result
}

/// FFmpeg's own messages start with a bracket. File names and titles, which may say anything, do not.
fn faults(log: &str) -> bool {
    const SIGNS: [&str; 5] = ["partial file", "corrupt", "error while decoding", "error submitting packet", "invalid data found"];
    log.lines().map(str::to_lowercase).any(|l| l.starts_with('[') && SIGNS.iter().any(|s| l.contains(s)))
}

/// Sound settings for one output track.
fn sound_options(n: usize, track: &Value) -> [String; 4] {
    // Late starts and gaps become silence. Sound is never stretched. Smaller errors than 10 ms are left,
    // because rounded clocks have them everywhere.
    let mut filter = "aresample=async=1:first_pts=0:min_hard_comp=0.01".to_owned();
    // AAC keeps only deep bass on the fourth of six channels, which mutes a microphone, so it is only used
    // for mono and stereo. Their labels are reset, or FFmpeg would mix or drop a channel marked as bass.
    let codec = match track["channels"].as_u64() {
        Some(1) => {
            filter += ",channelmap=0:mono";
            "aac"
        }
        Some(2) => {
            filter += ",channelmap=0|1:stereo";
            "aac"
        }
        Some(3..=8) => {
            filter += ",aformat=sample_fmts=s16";
            "flac"
        }
        _ => "pcm_s16le",
    };
    [format!("-filter:a:{n}"), filter, format!("-c:a:{n}"), codec.into()]
}

fn encode(source: &Path, target: u64, threads: &str, gpu: bool, to: &Path, output: &Path) -> Result<Value> {
    let clock = Instant::now();
    let unreadable = |e: std::io::Error| format!("Cannot read the original: {e}");
    let before = file::stamp(source).map_err(unreadable)?;
    let info = file::details(source)?;
    let streams = info["streams"].as_array().unwrap();
    let format = &info["format"];
    if file::tag(format, "comment").is_some_and(|c| c.starts_with(MARK)) {
        return Err("This file is already a proxy. Select the original instead.".into());
    }
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("This file has no video, so it does not need a proxy")?;
    // Without a decoder, ffprobe does not know how the samples are stored.
    let (audio, unreadable_audio): (Vec<&Value>, Vec<&Value>) = streams
        .iter()
        .filter(|s| s["codec_type"] == "audio")
        .partition(|s| s["sample_fmt"].as_str().is_some_and(|f| f != "unknown") && s["channels"].as_u64().is_some_and(|c| c > 0));
    let index = video["index"].as_u64().ok_or("Cannot read this video")?;
    let side = |key: &str| video[key].as_u64().filter(|n| *n > 0).ok_or("Cannot read the size of this video");
    let (width, height) = fit(side("width")?, side("height")?, target);
    let base = video["time_base"].as_str().unwrap_or_default();
    let (step, rate) = base
        .split_once('/')
        .and_then(|(n, d)| Some((n.parse::<i64>().ok()?, d.parse::<u64>().ok()?)))
        .filter(|(n, d)| *n > 0 && (1..=i32::MAX as u64).contains(d))
        .ok_or("Cannot read the timing of this video")?;
    // Starts are stored in the movie's own ticks, so pick ticks that suit both picture and sound.
    let movie = audio
        .iter()
        .filter_map(|a| a["sample_rate"].as_str()?.parse().ok())
        .filter(|r| *r > 0)
        .fold(rate, |all, r| Some(lcm(all, r)).filter(|n| *n <= i32::MAX as u64).unwrap_or(all));
    let timecode = std::iter::once(video)
        .chain([format])
        .chain(streams)
        .find_map(|part| file::tag(part, "timecode"))
        .map(str::to_owned);
    let rotation = |v: &Value| v["side_data_list"].as_array().and_then(|l| l.iter().find_map(|s| s["rotation"].as_f64()));
    let pixels = video["pix_fmt"].as_str().unwrap_or_default();
    let rgb = ["rgb", "bgr", "gbr", "argb", "abgr", "0rgb", "0bgr", "pal8"].iter().any(|p| pixels.starts_with(p));

    let mut picture = format!("scale={width}:{height}:flags=bicubic:interl=-1");
    if rgb {
        picture += ":out_color_matrix=bt709:out_range=tv";
    }
    picture += ",format=yuv420p";
    if rgb {
        picture += ",setparams=colorspace=bt709:range=tv";
    }
    let id = new_id(output);
    // Decoding a large picture is the slowest part, and most graphics cards can do it if asked.
    let large = side("width")? * side("height")? > 1920 * 1200;
    let mut gpu = gpu && large && matches!((video["codec_name"].as_str(), pixels), (Some("h264" | "hevc"), "yuv420p") | (Some("hevc"), "yuv420p10le"));
    let convert = |gpu: bool| -> Result<String> {
        let mut c = ff::command("ffmpeg");
        // The output is this job's own empty file, so it may be written over.
        c.args(["-hide_banner", "-nostdin", "-nostats", "-y", "-threads", threads]);
        if gpu {
            // FFmpeg uses the processor by itself when the card does not know the format.
            c.args(["-hwaccel", "d3d11va"]);
        }
        // The rotation flag is carried over instead of being applied.
        c.arg("-noautorotate");
        ff::input(&mut c, source);
        c.args(["-map", &format!("0:{index}"), "-map_chapters", "-1"]);
        for (n, track) in audio.iter().enumerate() {
            c.args(["-map", &format!("0:{}", track["index"])]).args(sound_options(n, track));
        }
        // Same clock as the source, one frame out for each frame in.
        c.args(["-vf", &picture, "-fps_mode", "passthrough", "-enc_time_base", "demux"]);
        c.args(["-video_track_timescale", &rate.to_string(), "-movie_timescale", &movie.to_string()]);
        // Every frame is a keyframe, so scrubbing never waits.
        c.args(["-c:v", "libx264", "-preset", "superfast", "-crf", "23", "-g", "1", "-bf", "0", "-threads", threads]);
        if let Some(t) = &timecode {
            c.args(["-timecode", t]);
        }
        c.args(["-metadata", &format!("comment={MARK}{id}"), "-movflags", "+faststart"]).arg(to);
        let out = file::start(c.stdout(Stdio::null()).stderr(Stdio::piped()))?.wait_with_output().map_err(|e| e.to_string())?;
        let log = String::from_utf8_lossy(&out.stderr).into_owned();
        if out.status.success() {
            return Ok(log);
        }
        let tail: Vec<_> = log.lines().rev().take(4).collect();
        Err(format!("FFmpeg could not convert this file: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")))
    };
    let (hash, shown, mut made) = std::thread::scope(|s| {
        let hash = s.spawn(|| file::hash(source));
        let shown = s.spawn(|| file::packets(source, index));
        let made = convert(gpu);
        (hash.join().unwrap(), shown.join().unwrap(), made)
    });
    let (mut times, ends) = shown.map(|p| (p.times, p.ends)).unwrap_or_default();
    let mut copied = made.as_ref().ok().map(|_| file::packets(to, 0));
    // Anything odd from the graphics card is done again by the processor.
    let clean = made.as_ref().is_ok_and(|log| !faults(log));
    let same = matches!(&copied, Some(Ok(p)) if same_times(&times, &p.times, step).is_some());
    if gpu && !(clean && same) {
        gpu = false;
        made = convert(false);
        copied = Some(file::packets(to, 0));
    }
    let log = made?;
    gpu &= !log.contains("Failed setup for format") && !log.contains("hwaccel initialisation returned error");
    let encoding = clock.elapsed().as_secs_f64();
    let sha256 = hash.map_err(unreadable)?;
    if file::stamp(source).map_err(unreadable)? != before {
        return Err("The original changed while its proxy was being made. Try again.".into());
    }

    // Trust the finished file, not the settings: read it back and compare.
    let copy = file::details(to)?;
    let track = &copy["streams"][0];
    let file::Packets { times: copied, ends: copied_ends } = copied.ok_or("The proxy could not be read back")??;
    let packets = times.len();
    let ticks = track["time_base"] == json!(format!("1/{rate}"));
    let mut zero = same_times(&times, &copied, step).filter(|_| ticks);
    if zero.is_none() && ticks {
        times = file::decoded_times(source, index)?;
        zero = same_times(&times, &copied, step);
    }
    let zero = zero.ok_or_else(|| {
        format!("The proxy did not match its original frame for frame ({} and {} frames), so it was removed. \
            The original may be damaged or have unclear frame times.", copied.len(), times.len())
    })?;
    if file::tag(track, "timecode") != timecode.as_deref() {
        return Err("The proxy did not keep the start timecode, so it was removed".into());
    }
    if rotation(track).unwrap_or(0.) != rotation(video).unwrap_or(0.) {
        return Err("The proxy did not keep the rotation, so it was removed".into());
    }
    let sounds = copy["streams"].as_array().unwrap().iter().filter(|s| s["codec_type"] == "audio").count();
    if sounds != audio.len() {
        return Err("The proxy did not keep every audio track, so it was removed".into());
    }

    let gaps = || times.windows(2).map(|w| w[1] - w[0]);
    // Rounded clocks wobble by one tick.
    let variable = gaps().max().unwrap_or(0) - gaps().min().unwrap_or(0) > 1;
    let duration = file::seconds(&format["duration"]).unwrap_or(0.);
    let bytes = file::stamp(to).map_err(|e| e.to_string())?.0;
    let mut notes: Vec<String> = Vec::new();
    let mut note = |text: &str| notes.push(text.into());
    // The proxy still matches every frame that can be read, but the creator should know.
    let damaged = times.len() < packets || faults(&log);
    if damaged {
        note("Part of the original is damaged or missing. The proxy holds only the frames that could be read.");
    }
    if gpu && !damaged {
        note("The graphics card read this original, and it does not report damaged pictures. Turn it off to check for damage.");
    }
    if bytes >= before.0 {
        note("This proxy is not smaller than its original, so it may not help.");
    }
    if matches!(video["color_transfer"].as_str(), Some("smpte2084" | "arib-std-b67")) {
        note("HDR color is shown with 8 bits in the proxy. Judge color on the original.");
    }
    if matches!(video["field_order"].as_str(), Some("tt" | "bb" | "tb" | "bt")) {
        note("The original is interlaced. The proxy plays as progressive.");
    }
    if rgb && pixels.contains('a') && pixels != "pal8" || pixels.starts_with("yuva") {
        note("Transparency is not kept in the proxy.");
    }
    for s in &unreadable_audio {
        note(&format!("A sound track could not be read, so the proxy does not have it: stream {} ({}). It is still in the original.",
            s["index"], s["codec_name"].as_str().unwrap_or("unknown format")));
    }
    // Sound that slipped anywhere ends at another time. Damage already explains a difference.
    let start = zero as f64 / rate as f64;
    for (n, s) in audio.iter().enumerate().filter(|_| !damaged) {
        let ends = (s["index"].as_u64().and_then(|i| ends.get(&i)), copied_ends.get(&(n as u64 + 1)));
        let hertz = s["sample_rate"].as_str().and_then(|r| r.parse::<f64>().ok()).unwrap_or(48000.).max(1.);
        if let (Some(a), Some(b)) = ends {
            let off = b + start - a;
            // The last block of AAC is padded.
            if off.abs() > 0.03 + 2048. / hertz {
                note(&format!("Sound track {} ends {:.2} s {} than in the original. Check that it is in sync.",
                    n + 1, off.abs(), if off > 0. { "later" } else { "earlier" }));
            }
        }
    }
    Ok(json!({
        "preset": "proxy-make",
        "source": {"path": source, "bytes": before.0, "modified_ms": before.1, "sha256": sha256, "duration": round(duration)},
        "proxy": {"file": FILE, "path": output.join(FILE), "id": id, "bytes": bytes,
            "sha256": file::hash(to).map_err(|e| e.to_string())?, "width": width, "height": height},
        "video": {"frames": times.len(), "frame_rate": video["r_frame_rate"], "average_frame_rate": video["avg_frame_rate"],
            "variable_frame_rate": variable, "time_base": base, "start_timecode": timecode, "rotation": rotation(video),
            // Original time = proxy time + this.
            "source_time_at_zero": start},
        "audio_tracks": audio.len(),
        // Which stream of the original each sound track of the proxy came from.
        "audio_streams": audio.iter().map(|s| &s["index"]).collect::<Vec<_>>(),
        "gpu": gpu,
        "frame_times_match": true,
        // Unknown when only the graphics card has looked.
        "source_damaged": if gpu && !damaged { Value::Null } else { json!(damaged) },
        "times_smaller": round(before.0 as f64 / bytes.max(1) as f64),
        "seconds": round(clock.elapsed().as_secs_f64()),
        "speed": round(duration / encoding.max(0.001)),
        "notes": notes,
        "original_preserved": true
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_stay_even_and_never_grow() {
        assert_eq!(fit(3840, 2160, 540), (960, 540));
        assert_eq!(fit(1080, 1920, 540), (540, 960));
        assert_eq!(fit(853, 480, 540), (854, 480));
        assert_eq!(fit(320, 180, 540), (320, 180));
        assert_eq!(fit(4096, 1716, 540), (1288, 540));
    }

    #[test]
    fn one_moved_or_missing_frame_is_noticed() {
        assert_eq!(same_times(&[100, 200, 350], &[0, 100, 250], 1), Some(100));
        assert_eq!(same_times(&[100, 200, 350], &[0, 100, 251], 1), None);
        assert_eq!(same_times(&[100, 200, 350], &[0, 100], 1), None);
        assert_eq!(same_times(&[0, 1, 2], &[0, 1001, 2002], 1001), Some(0));
        assert_eq!(same_times(&[], &[], 1), None);
    }
}
