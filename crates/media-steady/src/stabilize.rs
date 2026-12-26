//! Steady a shaky clip into a new file. Each shot is measured, smoothed and cropped on its own.
use crate::{
    known, media_file, number,
    own::{self, Desk, Own},
    path::{self, Room, Wish},
    pose::Pose,
    round,
    track::{self, Frame, Skew, Tracker},
    video::{self, Info, Range, Writer},
    warp::{self, Eight, Map, Shape, Ten},
    Result,
};
use media_core::ff;
use serde_json::{json, Value};
use std::{path::Path, sync::mpsc, time::Instant};

/// Name, smoothing in seconds, and how much of the width it may cut away by default.
const STRENGTHS: [(&str, Option<f64>, f64); 4] =
    [("calm_handheld", Some(0.35), 8.), ("steady", Some(0.9), 10.), ("glide", Some(1.8), 14.), ("locked_off", None, 15.)];

pub fn on(config: &Value, key: &str) -> Result<bool> {
    match &config[key] {
        Value::Null => Ok(true),
        Value::Bool(b) => Ok(*b),
        _ => Err(format!("{key} must be true or false")),
    }
}

/// One of a few words, or the first of them.
fn choice<'a>(config: &'a Value, key: &str, default: &'a str, allowed: &[&str]) -> Result<&'a str> {
    match &config[key] {
        Value::Null => Ok(default),
        Value::String(s) if allowed.contains(&s.as_str()) => Ok(s),
        _ => Err(format!("{key} must be one of {}", allowed.join(", "))),
    }
}

/// Follow the camera through the whole range, and count the faults met while reading.
/// Positions are in the measured picture's pixels.
pub fn measure(file: &Path, info: &Info, range: Range, size: (usize, usize), threads: usize) -> Result<(Vec<Frame>, usize)> {
    let (w, h) = size;
    let mut reader = video::frames(file, info, range, &format!(",scale={w}:{h}:flags=area"), "gray", threads)?;
    let mut tracker = Tracker::new(w, h);
    let mut px = vec![0u8; w * h];
    while reader.next(&mut px)? {
        tracker.add(&px);
        if tracker.frames.len() > 900_000 {
            return Err("This range is too long for one pass. Choose a shorter part.".into());
        }
    }
    Ok((tracker.finish(), reader.broken))
}

/// What the saved measurements belong to, so they are never used for another file.
fn stamp(file: &Path, range: Range, size: (usize, usize)) -> Value {
    let about = std::fs::metadata(file).ok();
    let changed = about.as_ref().and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
    json!({"source": file, "bytes": about.map(|m| m.len()), "changed": changed.map(|d| d.as_secs()),
        "start": range.start, "length": range.length, "size": [size.0, size.1]})
}

fn motion(stamp: &Value, frames: &[Frame], broken: usize) -> String {
    let list: Vec<Value> = frames.iter().map(|f| {
        let (p, k, s) = (f.pose, f.from_key, f.skew);
        json!([f.shot, f.key, f.sure, p.a, p.b, p.x, p.y, k.a, k.b, k.x, k.y, s.x, s.y, s.middle.0, s.middle.1, s.tall])
    }).collect();
    json!({"about": stamp, "broken": broken, "frames": list}).to_string()
}

fn load_motion(file: &Path, stamp: &Value) -> Result<(Vec<Frame>, usize)> {
    let bad = || "The saved measurements cannot be read".to_string();
    let v: Value = serde_json::from_slice(&std::fs::read(file).map_err(|_| bad())?).map_err(|_| bad())?;
    if v["about"] != *stamp {
        return Err("These measurements are for a different file or range".into());
    }
    let list = v["frames"].as_array().ok_or_else(bad)?;
    let frames: Result<Vec<Frame>> = list.iter().map(|f| {
        let n = |i: usize| f[i].as_f64().filter(|v| v.is_finite()).ok_or_else(bad);
        let pose = |i: usize| -> Result<Pose> { Ok(Pose { a: n(i)?, b: n(i + 1)?, x: n(i + 2)?, y: n(i + 3)? }) };
        let key = n(1)? as usize;
        if key >= list.len() {
            return Err(bad());
        }
        let skew = Skew { x: n(11)?, y: n(12)?, middle: (n(13)?, n(14)?), tall: n(15)? };
        Ok(Frame { shot: n(0)? as usize, key, sure: f[2] == true, pose: pose(3)?, from_key: pose(7)?, skew })
    }).collect();
    Ok((frames?, v["broken"].as_u64().unwrap_or(0) as usize))
}

struct Output {
    quality: f64,
    threads: usize,
    codec: &'static str,
    copy_sound: bool,
    name: &'static str,
}

fn output(config: &Value, info: &Info, whole: bool, threads: usize) -> Result<Output> {
    let quality = number(config, "quality", 17., 0., 35.)?;
    let codec = match choice(config, "codec", "auto", &["auto", "h264", "hevc", "prores"])? {
        "auto" if info.deep => "hevc",
        "hevc" => "hevc",
        "prores" => "prores",
        _ => "h264",
    };
    if codec == "h264" && info.deep {
        return Err("This is 10-bit video. Use hevc or prores to keep its color.".into());
    }
    let all = |f: fn(&str) -> bool| info.audio.iter().all(|a| f(&a.codec));
    let mp4 = all(|a| matches!(a, "aac" | "mp3" | "ac3" | "eac3" | "alac" | "flac" | "opus"));
    let mov = all(|a| matches!(a, "aac" | "mp3" | "ac3" | "eac3" | "alac" | "pcm_alaw" | "pcm_mulaw" | "pcm_u8" | "pcm_s8"
        | "pcm_s16le" | "pcm_s16be" | "pcm_s24le" | "pcm_s24be" | "pcm_s32le" | "pcm_s32be" | "pcm_f32le" | "pcm_f32be" | "pcm_f64le" | "pcm_f64be"));
    let as_mov = codec == "prores" || (mov && !mp4);
    // A cut in the middle of the file rarely falls between sound packets, so a range is encoded again.
    Ok(Output { quality, threads, codec, copy_sound: whole && if as_mov { mov } else { mp4 }, name: if as_mov { "stabilized.mov" } else { "stabilized.mp4" } })
}

struct Look<'a> {
    fixes: &'a [Pose],
    zooms: &'a [f64],
    /// How far the rows of each picture are shifted from top to bottom.
    leans: &'a [(f64, f64)],
}
impl Look<'_> {
    /// From each output pixel back to the source: undo the crop, the correction, then the row shift.
    fn map(&self, i: usize, h: f64) -> Map {
        let (p, z) = (self.fixes[i].inverse(), self.zooms[i]);
        let (vx, vy) = (self.leans[i].0 / h, self.leans[i].1 / h);
        let down = [p.b / z, p.a / z, p.y];
        Map([
            p.a / z + vx * down[0], -p.b / z + vx * down[1], p.x + vx * down[2],
            down[0] * (1. + vy), down[1] * (1. + vy), down[2] * (1. + vy),
        ])
    }
}

fn draw(file: &Path, desk: &Desk, info: &Info, range: Range, look: &Look, out: &Output) -> Result<Own> {
    let to = desk.file(out.name)?;
    let (quality, threads) = (out.quality, out.threads);
    let (cx, cy) = if out.codec == "prores" { (info.chroma.0, 1) } else { info.chroma };
    let deep = info.deep || out.codec == "prores";
    let format = format!("yuv4{}p{}", match (cx, cy) { (1, 1) => "44", (2, 1) => "22", _ => "20" }, if deep { "10le" } else { "" });
    let bytes = if deep { 2 } else { 1 };
    let square = info.wide() / info.w as f64;
    let planes: Vec<Shape> = [(1, 1), (cx, cy), (cx, cy)].iter()
        .map(|(x, y)| Shape { w: info.w / x, h: info.h / y, sx: square * *x as f64, sy: *y as f64 }).collect();
    let size: usize = planes.iter().map(|p| p.w * p.h * bytes).sum();

    let n = threads.to_string();
    let mut c = ff::command("ffmpeg");
    c.args(["-hide_banner", "-v", "error", "-y", "-filter_threads", &n]);
    c.args(["-f", "rawvideo", "-pix_fmt", &format, "-s", &format!("{}x{}", info.w, info.h), "-r", &info.rate, "-i", "pipe:0"]);
    range.seek(&mut c);
    ff::input(&mut c, file);
    let names = [("-color_range", "range"), ("-colorspace", "colorspace"), ("-color_primaries", "color_primaries"), ("-color_trc", "color_trc")];
    let mut filter = format!("setsar={}", info.aspect.replace(':', "/"));
    for (option, value) in &info.color {
        let name = names.iter().find(|n| n.0 == *option).unwrap().1;
        filter += &format!(",setparams={name}={value}");
    }
    c.args(["-map", "0:v", "-map", "1:a?", "-map_metadata", "1", "-vf", &filter]);
    let q = quality.to_string();
    match out.codec {
        "h264" => c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", &q]),
        "hevc" => c.args(["-c:v", "libx265", "-preset", "veryfast", "-tag:v", "hvc1", "-crf", &q, "-x265-params", &format!("log-level=error:pools={n}")]),
        _ => c.args(["-c:v", "prores_ks", "-profile:v", if cx == 1 { "4" } else { "3" }]),
    };
    for (option, value) in &info.color {
        c.args([*option, value]);
    }
    c.args(["-threads", &n]);
    if out.copy_sound {
        c.args(["-c:a", "copy"]);
    } else {
        c.args(["-c:a", "aac", "-b:a", "256k"]);
    }
    c.args(["-f", Path::new(out.name).extension().unwrap().to_str().unwrap()]);
    let mut reader = video::frames(file, info, range, &info.levels, &format, threads)?;
    let mut writer = Writer::start(c, &to)?;

    // Reading, drawing and writing overlap. Two pictures wait at each step, no more.
    let weights = warp::table();
    let total = look.fixes.len();
    let drawn = std::thread::scope(|scope| {
        let (read, to_draw) = mpsc::sync_channel::<Result<Vec<u8>>>(2);
        let (give_back, spare) = mpsc::channel::<Vec<u8>>();
        let (write, to_write) = mpsc::sync_channel::<Vec<u8>>(2);
        let (written, empty) = mpsc::channel::<Vec<u8>>();
        scope.spawn(move || loop {
            let mut frame = spare.try_recv().unwrap_or_else(|_| vec![0u8; size]);
            let item = match reader.next(&mut frame) {
                Ok(true) => Ok(frame),
                Ok(false) => break,
                Err(e) => Err(e),
            };
            let stop = item.is_err();
            if read.send(item).is_err() || stop {
                break;
            }
        });
        let saving = scope.spawn({
            let writer = &mut writer;
            move || -> Result<()> {
                for frame in to_write {
                    writer.write(&frame)?;
                    let _ = written.send(frame);
                }
                Ok(())
            }
        });
        let mut i = 0;
        let mut fault = None;
        for item in to_draw {
            let from = match item {
                Ok(f) => f,
                Err(e) => {
                    fault = Some(e);
                    break;
                }
            };
            if i >= total {
                break;
            }
            let map = look.map(i, info.h as f64);
            let mut to = empty.try_recv().unwrap_or_else(|_| vec![0u8; size]);
            let mut at = 0;
            for p in &planes {
                let end = at + p.w * p.h * bytes;
                if deep {
                    warp::plane::<Ten>(&from[at..end], &mut to[at..end], *p, &map, &weights, threads);
                } else {
                    warp::plane::<Eight>(&from[at..end], &mut to[at..end], *p, &map, &weights, threads);
                }
                at = end;
            }
            let _ = give_back.send(from);
            if write.send(to).is_err() {
                break;
            }
            i += 1;
        }
        drop(write);
        let saved = saving.join().map_err(|_| "The new video could not be written".to_string())?;
        fault.map_or(Ok(()), Err)?;
        saved?;
        Ok::<usize, String>(i)
    })?;
    if drawn != total {
        return Err("The video changed while it was being read. Nothing was saved.".into());
    }
    writer.finish()?;
    Ok(to)
}

/// Positions of a stretch of pictures in source pixels, split wherever the tracker lost the view.
fn stretches(frames: &[Frame], scale: f64) -> Vec<Vec<Pose>> {
    path::shots(frames).into_iter().map(|(a, b)| frames[a..b].iter().map(|f| f.pose.resized(scale)).collect()).collect()
}

fn jitter(frames: &[Frame], scale: f64, fps: f64, room: Room) -> f64 {
    let (mut sum, mut n) = (0., 0.);
    for part in stretches(frames, scale) {
        sum += path::jitter(&part, fps, room).powi(2) * part.len() as f64;
        n += part.len() as f64;
    }
    if n > 0. { f64::sqrt(sum / n) } else { 0. }
}

pub fn run(folder: &Path, config: &Value) -> Result<Value> {
    known(config, &["file", "start", "end", "strength", "smoothing_seconds", "max_crop_percent", "steady_rotation", "rolling_shutter",
        "cuts", "motion", "render", "verify", "codec", "quality", "threads"])?;
    let file = media_file(&config["file"])?;
    let strength = choice(config, "strength", "steady", &STRENGTHS.map(|s| s.0))?;
    let (_, seconds, crop) = STRENGTHS.into_iter().find(|s| s.0 == strength).unwrap();
    let seconds = match (seconds, config["smoothing_seconds"].is_null()) {
        (Some(s), _) => Some(number(config, "smoothing_seconds", s, 0.05, 6.)?),
        (None, true) => None,
        (None, false) => return Err("A locked-off shot has no smoothing time. Remove smoothing_seconds or choose another strength.".into()),
    };
    let crop = number(config, "max_crop_percent", crop, 1., 40.)?;
    let threads = number(config, "threads", 4., 1., 32.)? as usize;
    let (turn, draw, verify) = (on(config, "steady_rotation")?, on(config, "render")?, on(config, "verify")?);
    let shutter = match &config["rolling_shutter"] {
        Value::Null => None,
        Value::String(s) if s == "auto" => None,
        Value::String(s) if s == "off" => Some(0.),
        Value::Number(n) if n.as_f64().is_some_and(|n| (0. ..=1.).contains(&n)) => n.as_f64(),
        _ => return Err("rolling_shutter must be auto, off, or a share of the frame time from 0 to 1".into()),
    };
    let mut info = video::info(&file)?;
    if info.interlaced {
        return Err("This video is interlaced. Deinterlace it first, or the correction would tear it.".into());
    }
    let range = Range::read(config, &info)?;
    let out = output(config, &info, range.start == 0. && range.length.is_none(), threads)?;
    // ProRes has nowhere to say that levels are full range, so players would show them too strong.
    if let (true, Some(r)) = (out.codec == "prores", info.color.iter_mut().find(|c| c.1 == "pc")) {
        r.1 = "tv".into();
        info.levels = ",scale=out_range=tv".into();
    }
    let (saved, done) = (folder.join("motion.json"), folder.join(out.name));
    for path in std::iter::once(&saved).chain(draw.then_some(&done)) {
        if path.symlink_metadata().is_ok() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return Err(format!("The output folder already holds {name}, which will not be replaced. Choose an empty output folder."));
        }
    }
    let others = own::others(folder);

    let size = info.small(640.);
    let scale = info.h as f64 / size.1 as f64;
    let about = stamp(&file, range, size);
    let clock = Instant::now();
    let (mut frames, broken) = if config["motion"].is_null() {
        measure(&file, &info, range, size, threads)?
    } else {
        load_motion(&media_file(&config["motion"])?, &about)?
    };
    let measured = clock.elapsed().as_secs_f64();
    if frames.len() < 6 {
        return Err("This video is too short to stabilize".into());
    }
    let notebook = motion(&about, &frames, broken);
    if let Some(cuts) = config["cuts"].as_array() {
        let at = |t: &Value| t.as_f64().map(|t| ((t - range.start) * info.fps).round() as usize).ok_or("cuts must be times in seconds");
        let cuts = cuts.iter().map(at).collect::<std::result::Result<Vec<_>, _>>()?;
        for (i, f) in frames.iter_mut().enumerate() {
            f.shot = f.shot * (cuts.len() + 1) + cuts.iter().filter(|c| **c <= i).count();
        }
    } else if !config["cuts"].is_null() {
        return Err("cuts must be a list of times in seconds".into());
    }

    let found = track::readout(&frames, size.1);
    let readout = shutter.or(found).unwrap_or(0.);
    let room = Room { w: info.wide(), h: info.h as f64 };
    let before_all = jitter(&frames, scale, info.fps, room);
    let shots = path::shots(&frames);
    let before: Vec<f64> = shots.iter().map(|s| jitter(&frames[s.0..s.1], scale, info.fps, room)).collect();
    if readout > 0. {
        track::unroll(&mut frames, readout, size.1);
    }
    let speeds: Vec<(f64, f64)> = track::speeds(&frames).iter().map(|v| (v.0 * scale, v.1 * scale)).collect();
    let wish = Wish { sigma: seconds.map(|s| s * info.fps), most_zoom: 1. / (1. - crop / 100.), turn };
    // Straightening a leaning picture needs room at the edges too. In very fast moments the crop limit wins.
    let most = path::most_lean(room, wish.most_zoom);
    let leans: Vec<(f64, f64)> = speeds.iter()
        .map(|v| ((v.0 * readout).clamp(-2. * most.0, 2. * most.0), (v.1 * readout).clamp(-2. * most.1, 2. * most.1))).collect();
    let held = speeds.iter().zip(&leans).filter(|(v, l)| (v.0 * readout - l.0).abs().max((v.1 * readout - l.1).abs()) > 0.5).count();
    let slack: Vec<(f64, f64)> = leans.iter().map(|v| (v.0 / 2., v.1 / 2.)).collect();
    let (mut fixes, mut zooms, mut plans) = (Vec::new(), Vec::new(), Vec::new());
    for (a, b) in &shots {
        let poses: Vec<Pose> = frames[*a..*b].iter().map(|f| f.pose.resized(scale)).collect();
        let plan = path::plan(&poses, &slack[*a..*b], room, &wish, info.fps);
        fixes.extend(&plan.fixes);
        zooms.extend(std::iter::repeat_n(plan.zoom, b - a));
        plans.push((plan.zoom, plan.locked, plan.eased));
    }
    let planned = clock.elapsed().as_secs_f64();

    let mut result = json!({"preset": "stabilize", "source": file, "strength": strength, "frames": frames.len(),
        "fps": round(info.fps), "motion": saved, "original_preserved": true, "review_required": true});
    let look = Look { fixes: &fixes, zooms: &zooms, leans: &leans };
    let ((after, drawn), left) = own::attempt(folder, |desk| {
        let (mut files, mut after, mut drawn) = (Vec::new(), None, planned);
        if draw {
            let part = self::draw(&file, desk, &info, range, &look, &out)?;
            drawn = clock.elapsed().as_secs_f64();
            if verify {
                let bad = |why: String| format!("The new video did not pass its own check. {why}");
                let new = video::info(&part.path).map_err(bad)?;
                after = Some(measure(&part.path, &new, Range::default(), size, threads).map_err(bad)?.0);
            }
            files.push(part);
        }
        files.push(desk.with("motion.json", notebook.as_bytes())?);
        desk.publish(files)?;
        Ok((after, drawn))
    })?;
    if draw {
        result["output"] = json!(done);
        result["codec"] = json!(out.codec);
        result["sound"] = json!(match (info.audio.len(), out.copy_sound) { (0, _) => "none", (_, true) => "copied", _ => "encoded as AAC" });
        result["render_seconds"] = json!(round(drawn - planned));
    }
    result["measure_seconds"] = json!(round(measured));
    let time = |i: usize| round(range.start + i as f64 / info.fps);
    let mut notes: Vec<String> = Vec::new();
    let list: Vec<Value> = shots.iter().zip(&plans).enumerate().map(|(i, ((a, b), (zoom, locked, eased)))| {
        let lost = frames[*a..*b].iter().filter(|f| !f.sure).count();
        if strength == "locked_off" && !locked {
            notes.push(format!("The camera travels too far from {} to {} s to look locked off within a {crop}% crop, so that shot was smoothed instead.", time(*a), time(*b)));
        }
        if *eased == b - a && *zoom == 1. {
            notes.push(format!("From {} to {} s a {crop}% crop leaves no room to steady a picture this small, so that shot was left as it is.", time(*a), time(*b)));
        } else if *eased > 0 {
            notes.push(format!("From {} to {} s the crop limit allowed less smoothing in {} s of the shot.", time(*a), time(*b), round(*eased as f64 / info.fps)));
        }
        if lost * 5 > b - a {
            notes.push(format!("From {} to {} s there was often nothing clear to follow, so check that shot.", time(*a), time(*b)));
        }
        let mut shot = json!({"start": time(*a), "end": time(*b), "mode": if *locked { "locked_off" } else { "smoothed" },
            "zoom": round(*zoom), "crop_percent": round((1. - 1. / zoom) * 100.), "jitter_before_px": round(before[i]),
            "eased_seconds": round(*eased as f64 / info.fps), "untracked_frames": lost});
        if let Some(after) = after.as_ref().and_then(|f| f.get(*a..(*b).min(f.len()))) {
            shot["jitter_after_px"] = json!(round(jitter(after, scale, info.fps, room)));
        }
        shot
    }).collect();
    let zoom = plans.iter().map(|p| p.0).fold(1., f64::max);
    result["shots"] = json!(list);
    result["crop_percent"] = json!(round((1. - 1. / zoom) * 100.));
    result["kept_pixels"] = json!([(info.w as f64 / zoom).round(), (info.h as f64 / zoom).round()]);
    result["size"] = json!([info.w, info.h]);
    result["jitter_before_px"] = json!(round(before_all));
    if let Some(after) = &after {
        if after.len().abs_diff(frames.len()) > 1 {
            notes.push("The finished file has a different number of frames than planned. Check it before use.".into());
        }
        result["jitter_after_px"] = json!(round(jitter(after, scale, info.fps, room)));
    }
    result["rolling_shutter"] = json!({"found": found.map(round), "corrected": round(readout)});
    if info.uneven {
        notes.push(format!("The frame rate varied, so the new file runs at an even {} frames a second.", round(info.fps)));
    }
    if info.crowded.0 > 0 {
        notes.push(format!("{} of the {} pictures in the file came too close together for that rate and were left out.", info.crowded.0, info.crowded.1));
    }
    if held > 0 {
        notes.push(format!("The crop limit left part of the rolling shutter lean in {} s of the video.", round(held as f64 / info.fps)));
    }
    let missing = range.end(&info) - range.start - frames.len() as f64 / info.fps;
    if missing > video::SHORT {
        notes.push(format!("The file is damaged or cut off: the last {missing:.1} seconds of the picture cannot be read and are not in the new video."));
    } else if broken > 0 {
        notes.push("Parts of the file are damaged and could not be read properly. Look for frozen or broken pictures.".into());
    }
    if draw && !info.extras.is_empty() {
        notes.push(format!("Not kept in the new video: {}. The original still has everything.", info.extras.join(", ")));
    }
    notes.extend(others.into_iter().chain(left));
    result["notes"] = json!(notes);
    Ok(result)
}
