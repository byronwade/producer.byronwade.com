//! What a finished recording really is, measured from the file and never from what was asked.
use crate::{
    content::{self, Stretches},
    hex,
    takes::{create, Work},
    Result, Scrap,
};
use media_core::ff;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Measured {
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub pieces: usize,
    pub container: String,
    pub codec: String,
    pub profile: String,
    /// As shown, after the rotation stored in the file. When the size changes, the one most pictures have.
    pub width: u64,
    pub height: u64,
    pub sizes: Vec<Size>,
    pub rotation: i64,
    pub pixel_format: String,
    pub color: String,
    /// From the first picture or sound to the last.
    pub length: f64,
    /// From the first picture to the last.
    pub seconds: f64,
    pub frames: usize,
    pub frames_decoded: usize,
    pub fps: f64,
    /// Share of the time in which frames came within 20% of the usual gap.
    pub steady: f64,
    pub usual_gap_ms: f64,
    pub longest_gap_ms: f64,
    pub longest_gap_at: f64,
    pub video_mbps: f64,
    pub picture: Track,
    pub audio: Option<Audio>,
    pub damage: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Size {
    pub width: u64,
    pub height: u64,
    pub pictures: usize,
}

/// Stretches added up, and the longest of them. `at` counts from the start of the recording.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Time {
    pub seconds: f64,
    pub longest: f64,
    pub at: f64,
}

impl Time {
    fn of(stretches: &[(f64, f64)]) -> Self {
        // To the millisecond, so that a break of one second is not a hair shorter than that.
        let round = |s: f64| (s * 1000.).round() / 1000.;
        let mut all = Self::default();
        for (from, to) in stretches {
            all.seconds += to - from;
            if round(to - from) > all.longest {
                (all.longest, all.at) = (round(to - from), round(*from));
            }
        }
        all.seconds = round(all.seconds);
        all
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Track {
    /// Time without a picture, or without sound that plays, anywhere in the recording.
    pub lost: Time,
    /// Time with a black or still picture, or with silence. None means that this PC could not look.
    pub empty: Option<Time>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Audio {
    pub codec: String,
    pub sample_rate: u64,
    pub channels: u64,
    /// Sound that really plays, without its breaks.
    pub seconds: f64,
    pub kbps: f64,
    pub track: Track,
}

/// The same recording as if the device had stopped part of the way through a piece.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Cut {
    pub bytes_kept: u64,
    pub seconds_held: f64,
    pub seconds_played: f64,
    pub frames_played: usize,
    pub sound_played: f64,
}

/// Stretches of the recording that none of the `parts` covers, if they are longer than `least`.
fn breaks(parts: &[(f64, f64)], length: f64, least: f64) -> Stretches {
    let (mut at, mut found) = (0., vec![]);
    for &(from, to) in parts.iter().chain(&[(length, length)]) {
        if from - at > least {
            found.push((at, from));
        }
        at = f64::max(at, to);
    }
    found
}

/// What is left of `found` between the `breaks`, which are told on their own.
fn between(found: Stretches, breaks: &[(f64, f64)]) -> Stretches {
    let mut left = vec![];
    for (mut from, to) in found {
        for &(lost, back) in breaks {
            if lost < to && back > from {
                left.push((from, lost));
                from = back;
            }
        }
        left.push((from, to));
    }
    // The last picture before a break stays up a moment longer. That is not a stretch of its own.
    left.retain(|s| s.1 - s.0 >= 0.5);
    left
}

fn disk(e: std::io::Error) -> String {
    format!("The recording could not be put together on the PC: {e}")
}

/// Join the pieces, checking each one again on the way. Returns the file name, its checksum and its size.
fn join(work: &Work) -> Result<(String, String, u64)> {
    let total: u64 = work.pieces.iter().map(|p| p.2).sum();
    let part = Scrap(work.dir.join("recording.part"));
    // Room for the whole file and for the shortened copy, which both come on top of the pieces.
    let mut out = create(&part.0, total * 2, work.free)?;
    let mut whole = ring::digest::Context::new(&ring::digest::SHA256);
    let mut start = vec![];
    let mut buffer = vec![0u8; 1 << 20];
    for (n, (path, hash, size)) in work.pieces.iter().enumerate() {
        let mut one = ring::digest::Context::new(&ring::digest::SHA256);
        let mut file = File::open(path).map_err(disk)?;
        let mut read = 0u64;
        loop {
            let k = file.read(&mut buffer).map_err(disk)?;
            if k == 0 {
                break;
            }
            if start.len() < 12 {
                start.extend_from_slice(&buffer[..k.min(12)]);
            }
            one.update(&buffer[..k]);
            whole.update(&buffer[..k]);
            out.write_all(&buffer[..k]).map_err(disk)?;
            read += k as u64;
        }
        if read != *size || hex(one.finish().as_ref()) != *hash {
            drop(file);
            // Set aside, not deleted. The device can then send this piece again.
            let _ = fs::rename(path, path.with_extension("damaged"));
            return Err(format!("Piece {} was damaged on the PC after it arrived. It has to be sent again.", n + 1));
        }
    }
    out.set_len(total).map_err(disk)?;
    out.sync_all().map_err(disk)?;
    drop(out);
    // The name comes from the content, not from what the device called it.
    let kind = match start.as_slice() {
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "mp4",
        [0x1a, 0x45, 0xdf, 0xa3, ..] => "webm",
        _ => return Err("The recording is not a video file this PC knows.".into()),
    };
    let name = format!("recording.{kind}");
    fs::rename(&part.0, work.dir.join(&name)).map_err(disk)?;
    Ok((name, hex(whole.finish().as_ref()), total))
}

/// No single look at a recording may take longer than this.
pub(crate) const LONGEST: Duration = Duration::from_secs(15 * 60);

/// Run with a time limit. Both outputs are read as they come and are limited in size.
pub(crate) fn run(mut c: std::process::Command, limit: Duration) -> Result<(bool, Vec<u8>, String)> {
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
    fn drain(mut from: impl Read + Send + 'static, keep: usize) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let (mut kept, mut buffer) = (vec![], [0u8; 65536]);
            while let Ok(k @ 1..) = from.read(&mut buffer) {
                kept.extend_from_slice(&buffer[..k.min(keep - kept.len())]);
            }
            kept
        })
    }
    let out = drain(child.stdout.take().unwrap(), 64 << 20);
    let err = drain(child.stderr.take().unwrap(), 64 << 10);
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if began.elapsed() < limit => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    match status {
        Some(s) => Ok((s.success(), out, String::from_utf8_lossy(&err).into_owned())),
        None => Err("Checking the recording took too long and was stopped.".into()),
    }
}

fn number(v: &Value) -> f64 {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0.)
}

fn word(v: &Value) -> String {
    crate::tidy(v.as_str().unwrap_or(""), 60)
}

#[derive(Default)]
struct Packet {
    at: f64,
    from: u64,
    bytes: u64,
}

/// Everything one pass over a file shows: what it stores, and what really plays.
#[derive(Default)]
struct Seen {
    video: Value,
    audio: Value,
    pictures: Vec<Packet>,
    sound: Vec<Packet>,
    /// The size of each picture that was decoded.
    played: Vec<(u64, u64)>,
    /// Start and length of each stretch of sound that was decoded.
    heard: Vec<(f64, f64)>,
    complaints: Vec<String>,
}

/// Try both programs that every check needs. A person has to hear that one is missing before recording, not after it.
pub fn tools() -> Result<()> {
    for name in ["ffmpeg", "ffprobe"] {
        let mut c = ff::command(name);
        c.arg("-version");
        if !run(c, Duration::from_secs(60)).is_ok_and(|(works, ..)| works) {
            return Err(format!("This PC cannot check recordings yet, because {name} does not start. Install FFmpeg, then open the camera test again."));
        }
    }
    Ok(())
}

/// The file came from the network: read it with one fixed reader, whatever it claims to be.
pub(crate) fn reader(name: &str) -> &'static str {
    if name.ends_with(".mp4") { "mov" } else { "matroska" }
}

/// Read and decode the whole file once.
fn look(folder: &Path, name: &str) -> Result<Seen> {
    let mut c = ff::command("ffprobe");
    // It is named without its folder, so that no message can carry a path of this PC to a phone.
    c.current_dir(folder).args(["-v", "error", "-threads", "2", "-protocol_whitelist", "file", "-f", reader(name), "-of", "json=compact=1", "-show_entries",
        "stream=index,codec_type,codec_name,profile,width,height,pix_fmt,color_range,color_space,color_transfer,color_primaries,sample_rate,channels\
         :stream_side_data=rotation:packet=stream_index,pts_time,size,pos:frame=stream_index,pts_time,width,height,nb_samples", "-i", name]);
    let (_, out, err) = run(c, LONGEST)?;
    let mut v: Value = serde_json::from_slice(&out).unwrap_or_default();
    let mut of = |kind: &str| v["streams"].as_array_mut().into_iter().flatten().find(|s| s["codec_type"] == kind).map(Value::take).unwrap_or_default();
    let mut seen = Seen { video: of("video"), audio: of("audio"), ..Default::default() };
    let (picture, sound, rate) = (seen.video["index"].as_u64(), seen.audio["index"].as_u64(), number(&seen.audio["sample_rate"]));
    for e in v["packets_and_frames"].as_array().into_iter().flatten() {
        let (track, at) = (e["stream_index"].as_u64(), e["pts_time"].as_str().and_then(|t| t.parse().ok()));
        let is_picture = track.is_some() && track == picture;
        if !is_picture && (track.is_none() || track != sound) {
            continue;
        }
        match (e["type"] == "packet", at) {
            (true, Some(at)) => (if is_picture { &mut seen.pictures } else { &mut seen.sound }).push(Packet { at, from: number(&e["pos"]) as u64, bytes: number(&e["size"]) as u64 }),
            (false, _) if is_picture => seen.played.push((number(&e["width"]) as u64, number(&e["height"]) as u64)),
            (false, Some(at)) if rate > 0. => seen.heard.push((at, number(&e["nb_samples"]) / rate)),
            _ => {}
        }
    }
    seen.pictures.sort_by(|a, b| a.at.total_cmp(&b.at));
    // Without the reader's own label, such as [h264 @ 000001d3], which means nothing to a person.
    seen.complaints = err.lines().map(|l| crate::tidy(l.split_once(" @ ").and_then(|(_, l)| l.split_once("] ")).map_or(l, |(_, l)| l), 200)).filter(|l| !l.is_empty()).take(5).collect();
    Ok(seen)
}

/// The usual time from one to the next.
fn usual_gap(of: &[Packet]) -> f64 {
    let mut gaps: Vec<f64> = of.windows(2).map(|w| w[1].at - w[0].at).collect();
    gaps.sort_by(f64::total_cmp);
    gaps.get(gaps.len() / 2).copied().unwrap_or(0.)
}

fn heard(seen: &Seen) -> f64 {
    seen.heard.iter().fold(0., |sum, h| sum + h.1)
}

fn measure(seen: &Seen, still: Option<Stretches>, silent: Option<Stretches>) -> Result<Measured> {
    let video = &seen.video;
    if video.is_null() || seen.pictures.is_empty() {
        return Err(format!("The recording has no picture that can be read. {}", seen.complaints.first().map_or("", String::as_str)));
    }
    let shown = &seen.pictures;
    let usual = usual_gap(shown);
    let across = shown[shown.len() - 1].at - shown[0].at;
    // The last picture stays up for one more gap.
    let seconds = across + usual;
    let rate = |of: &[Packet], seconds: f64| if seconds > 0. { of.iter().map(|p| p.bytes).sum::<u64>() as f64 * 8. / seconds } else { 0. };
    let rotation = video["side_data_list"].as_array().into_iter().flatten().find_map(|s| s["rotation"].as_i64()).unwrap_or(0);
    let turn = |(w, h): (u64, u64)| if rotation.rem_euclid(180) == 90 { (h, w) } else { (w, h) };
    let mut sizes: Vec<Size> = vec![];
    for (width, height) in seen.played.iter().map(|s| turn(*s)) {
        match sizes.iter_mut().find(|s| (s.width, s.height) == (width, height)) {
            Some(s) => s.pictures += 1,
            None => sizes.push(Size { width, height, pictures: 1 }),
        }
    }
    let stated = turn((number(&video["width"]) as u64, number(&video["height"]) as u64));
    let (width, height) = sizes.iter().rev().max_by_key(|s| s.pictures).map_or(stated, |s| (s.width, s.height));
    let color = ["color_range", "color_primaries", "color_transfer", "color_space"].map(|k| word(&video[k]));
    let zero = seen.heard.first().map_or(shown[0].at, |h| h.0.min(shown[0].at));
    let gaps = || shown.windows(2).map(|w| (w[0].at + usual - zero, w[1].at - w[0].at));
    let longest = gaps().fold((0., 0.), |most, gap| if gap.1 > most.1 { gap } else { most });
    let on_time: f64 = gaps().map(|g| g.1).filter(|g| (g - usual).abs() <= usual * 0.2).sum();
    let pictures: Stretches = shown.iter().map(|p| (p.at - zero, p.at - zero + usual)).collect();
    let sounds: Stretches = seen.heard.iter().map(|h| (h.0 - zero, h.0 - zero + h.1)).collect();
    let end = |parts: &Stretches| parts.last().map_or(0., |p| p.1);
    let length = end(&pictures).max(end(&sounds));
    let within = |found: Stretches, end: f64| -> Stretches { found.into_iter().map(|s| (s.0 - zero, (s.1 - zero).min(end))).collect() };
    // Up to three pictures lost in a row show as a jump, not as lost time.
    let holes = breaks(&pictures, length, usual * 3.);
    // Files and phones place the bits of sound a little early or late. That is no break, and adding it up would make one.
    // What really plays says how much is gone in all.
    let hum = usual_gap(&seen.sound);
    let mut gone = Time::of(&breaks(&sounds, length, hum * 3.));
    gone.seconds = gone.seconds.max(length - heard(seen));
    Ok(Measured {
        codec: word(&video["codec_name"]),
        profile: word(&video["profile"]),
        width,
        height,
        sizes,
        rotation,
        pixel_format: word(&video["pix_fmt"]),
        color: if color[1..].iter().all(String::is_empty) { String::new() } else { color.map(|c| if c.is_empty() { "unknown".into() } else { c }).join(" / ") },
        length,
        seconds,
        frames: shown.len(),
        frames_decoded: seen.played.len(),
        fps: if across > 0. { (shown.len() - 1) as f64 / across } else { 0. },
        steady: if across > 0. { on_time / across } else { 0. },
        usual_gap_ms: usual * 1000.,
        longest_gap_ms: longest.1 * 1000.,
        longest_gap_at: longest.0,
        video_mbps: rate(shown, seconds) / 1e6,
        picture: Track { lost: Time::of(&holes), empty: still.map(|s| Time::of(&between(within(s, end(&pictures)), &holes))) },
        audio: (!seen.audio.is_null()).then(|| Audio {
            codec: word(&seen.audio["codec_name"]),
            sample_rate: number(&seen.audio["sample_rate"]) as u64,
            channels: number(&seen.audio["channels"]) as u64,
            seconds: heard(seen),
            // While it lasts, whether or not it can be played.
            kbps: rate(&seen.sound, hum * seen.sound.len() as f64) / 1000.,
            track: Track { lost: gone, empty: silent.map(|s| Time::of(&within(s, end(&sounds)))) },
        }),
        damage: seen.complaints.clone(),
        ..Default::default()
    })
}

fn cut_test(work: &Work, name: &str, total: u64, shown: &[Packet]) -> Result<Cut> {
    // Lose the last quarter of the pieces and half of the one before.
    let keep = (work.pieces.len() * 3 / 4).max(1);
    let before: u64 = work.pieces[..keep - 1].iter().map(|p| p.2).sum();
    let bytes = (before + work.pieces[keep - 1].2 / 2).min(total);
    let short = name.replace("recording", "cut");
    let copy = Scrap(work.dir.join(&short));
    let mut out = create(&copy.0, bytes, work.free)?;
    std::io::copy(&mut File::open(work.dir.join(name)).map_err(disk)?.take(bytes), &mut out).map_err(disk)?;
    drop(out);
    let seen = look(&work.dir, &short)?;
    let frames = seen.played.len();
    let first = shown.first().map_or(0., |p| p.at);
    let gap = shown.get(1).map_or(0., |p| p.at - first);
    let held = shown.iter().filter(|p| p.from + p.bytes <= bytes).map(|p| p.at - first + gap).fold(0., f64::max);
    // Time of the last picture that played, from the untouched file.
    let played = if frames == 0 { 0. } else { shown.get(frames - 1).map_or(held, |p| p.at - first + gap) };
    Ok(Cut { bytes_kept: bytes, seconds_held: held, seconds_played: played, frames_played: frames, sound_played: heard(&seen) })
}

/// Slow: joins, measures and plays the whole recording. Run it away from the network code.
pub fn check(work: &Work) -> Result<(Measured, Cut)> {
    let (file, sha256, bytes) = join(work)?;
    let seen = look(&work.dir, &file)?;
    let measured = measure(&seen, content::still(&work.dir, &file), content::silent(&work.dir, &file))?;
    let cut = cut_test(work, &file, bytes, &seen.pictures)?;
    let container = if file.ends_with(".mp4") { "MP4" } else { "WebM" }.into();
    Ok((Measured { file, sha256, bytes, pieces: work.pieces.len(), container, ..measured }, cut))
}
