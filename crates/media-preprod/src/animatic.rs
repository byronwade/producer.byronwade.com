//! Shots, stills and scratch sound become one timed video. Only shots that changed are drawn again.
use crate::{
    ff, flag, id, linked, list, local_path, media_file, mix, number, only_keys, own_folder, round, save,
    still::{hex, Format, Shot, MOVES},
    text, wav, Result,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicUsize, Ordering}, Mutex},
};

const SETTINGS: &str = "settings.json";
const KEYS: [&str; 19] = ["shots", "sounds", "narration", "size", "fps", "captions", "labels", "fit", "moves", "move_amount",
    "default_seconds", "lead", "gap", "tail", "quality", "threads", "previous", "seconds", "title"];

/// A shot with its place on the timeline worked out.
struct Placed {
    id: String,
    shot: Shot,
    key: String,
    start: u64,
    picture: &'static str,
    /// The same captions go to the subtitle file, even when they are not on the picture.
    captions: Vec<(u64, u64, String)>,
}

/// A sound that belongs to a shot moves with it. One without a shot stays at its own time.
struct Sound {
    file: PathBuf,
    shot: Option<usize>,
    at: f64,
    seconds: f64,
    skip: f64,
    gain: f64,
    fade: (f64, f64),
    words: Option<String>,
    temporary: bool,
    /// Seconds the file says it has beyond what is really there.
    lost: f64,
}

fn rate(config: &Value) -> Result<(u32, u32)> {
    let n = number(config, "fps", 24., 1., 120.)?;
    for whole in [24u32, 30, 48, 60, 120] {
        if (n - whole as f64 / 1.001).abs() < 0.005 {
            return Ok((whole * 1000, 1001));
        }
    }
    if n.fract() == 0. { Ok((n as u32, 1)) } else { Ok(((n * 1000.).round() as u32, 1000)) }
}

fn size(config: &Value) -> Result<(u32, u32)> {
    let Some(s) = text(config, "size")? else { return Ok((1920, 1080)) };
    s.split_once('x')
        .and_then(|(w, h)| Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?)))
        .filter(|(w, h)| (64..=7680).contains(w) && (64..=7680).contains(h) && w % 2 == 0 && h % 2 == 0)
        .ok_or("Give the size as even numbers, such as 1920x1080".into())
}

/// With only an earlier animatic given, start from its settings and change what was asked.
fn settings(config: &Value) -> Result<(Value, Option<PathBuf>)> {
    only_keys(config, &KEYS)?;
    let previous = if config["previous"].is_null() { None } else { Some(local_path(&config["previous"])?) };
    if previous.as_ref().is_some_and(|p| !p.is_dir()) {
        return Err("The earlier animatic folder is missing".into());
    }
    let mut all = Map::new();
    if config["shots"].is_null() {
        let from = previous.as_ref().ok_or("Give a list of shots, or an earlier animatic to change")?.join(SETTINGS);
        let text = std::fs::read_to_string(from).map_err(|_| "The earlier folder does not hold a finished animatic")?;
        all = serde_json::from_str(&text).map_err(|e| format!("The earlier settings are damaged: {e}"))?;
    }
    let config = config.as_object().unwrap();
    all.extend(config.iter().filter(|(k, v)| !v.is_null() && !["previous", "seconds"].contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())));
    if let Some(changes) = config.get("seconds").filter(|v| !v.is_null()) {
        let changes = changes.as_object().ok_or("seconds must match shot IDs to lengths")?;
        let mut left: Vec<&String> = changes.keys().collect();
        for (i, shot) in all.get_mut("shots").and_then(Value::as_array_mut).ok_or("shots must be a list")?.iter_mut().enumerate() {
            let name = shot_id(shot, i);
            if let (Some(new), Some(shot)) = (changes.get(&name), shot.as_object_mut()) {
                shot.insert("seconds".into(), new.clone());
                left.retain(|k| **k != name);
            }
        }
        if let Some(name) = left.first() {
            return Err(format!("There is no shot called {name}"));
        }
    }
    Ok((Value::Object(all), previous))
}

fn shot_id(shot: &Value, index: usize) -> String {
    id(&shot["id"]).or_else(|| id(&shot["number"])).unwrap_or_else(|| (index + 1).to_string())
}

/// The length of a sound, and how much is missing if that is already plain.
fn length(file: &Path) -> Result<(f64, f64)> {
    if let Some((seconds, said)) = wav::seconds(file) {
        return Ok((seconds, said - seconds));
    }
    let info = ff::probe(file)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let own = info.audio.first().ok_or(format!("{name} has no sound"))?;
    Ok((own.unwrap_or(info.duration), 0.))
}

fn sounds(config: &Value, ids: &HashMap<String, usize>) -> Result<Vec<Sound>> {
    let find = |v: &Value| match id(v) {
        None => Ok(None),
        Some(name) => ids.get(&name).copied().map(Some).ok_or(format!("A sound belongs to shot {name}, which is not in the list")),
    };
    let mut all = Vec::new();
    for (i, s) in list(config, "sounds")?.iter().enumerate() {
        only_keys(s, &["file", "shot", "start", "offset", "seconds", "skip", "gain_db", "fade_in", "fade_out"])?;
        let file = media_file(&s["file"]).map_err(|_| format!("Sound {} is missing. Choose the file again.", i + 1))?;
        let shot = find(&s["shot"])?;
        if shot.is_some() && !s["start"].is_null() {
            return Err(format!("Sound {} belongs to a shot, so give an offset instead of a start", i + 1));
        }
        let skip = number(s, "skip", 0., 0., 86_400.)?;
        let (have, lost) = length(&file)?;
        let have = have - skip;
        if have <= 0. {
            return Err(format!("Sound {} is shorter than the part to skip", i + 1));
        }
        let asked = number(s, "seconds", have + lost, 0.01, 86_400.)?.min(have + lost);
        let at = number(s, if shot.is_some() { "offset" } else { "start" }, 0., 0., 86_400.)?;
        all.push(Sound { file, shot, at, skip, seconds: asked.min(have), gain: number(s, "gain_db", 0., -60., 12.)?,
            fade: (number(s, "fade_in", 0., 0., 60.)?, number(s, "fade_out", 0., 0., 60.)?), words: None, temporary: false, lost: asked - asked.min(have) });
    }
    if !config["narration"].is_null() {
        let narration = linked(&config["narration"])?;
        let (lead, gap) = (number(config, "lead", 0.25, 0., 10.)?, number(config, "gap", 0.35, 0., 10.)?);
        let mut ends: HashMap<usize, f64> = HashMap::new();
        for l in list(&narration, "lines")? {
            let file = media_file(&l["file"]).map_err(|_| "A narration file is missing. Make the narration again.")?;
            let (shot, (seconds, lost)) = (find(&l["shot"])?, length(&file)?);
            let at = match shot {
                None => number(l, "start", 0., 0., 86_400.)?,
                Some(n) => {
                    let at = number(l, "offset", ends.get(&n).map_or(lead, |e| e + gap), 0., 86_400.)?;
                    ends.insert(n, at + seconds);
                    at
                }
            };
            all.push(Sound { file, shot, at, seconds, skip: 0., gain: 0., fade: (0., 0.), words: text(l, "text")?.map(str::to_string), temporary: true, lost });
        }
    }
    Ok(all)
}

fn read_shots(config: &Value, format: &Format, sounds: &[Sound], problems: &mut Vec<Value>) -> Result<Vec<Placed>> {
    let usual = number(config, "default_seconds", 3., 0.1, 600.)?;
    let tail = number(config, "tail", 0.5, 0., 10.)?;
    let labels = flag(config, "labels", false)?;
    let mode = text(config, "captions")?.unwrap_or("burned");
    if !["burned", "file", "none"].contains(&mode) {
        return Err("captions must be burned, file or none".into());
    }
    let fit = text(config, "fit")?.unwrap_or("fit");
    let moves = text(config, "moves")?.unwrap_or("none");
    let amount = number(config, "move_amount", 0.08, 0.01, 0.5)?;
    let mut pictures: HashMap<PathBuf, String> = HashMap::new();
    let (mut out, mut start) = (Vec::new(), 0);
    let mut shown = HashSet::new();
    for (i, s) in list(config, "shots")?.iter().enumerate() {
        only_keys(s, &["id", "number", "scene", "label", "title", "description", "image", "seconds", "caption", "move", "move_amount", "focus", "fit", "size", "angle", "lens", "movement", "notes"])?;
        let name = shot_id(s, i);
        let own = || sounds.iter().filter(move |x| x.shot == Some(i));
        let caption = text(s, "caption")?.map(str::to_string);
        // Long enough for its own narration, or to read its caption, before falling back to the usual length.
        let spoken = own().map(|x| x.at + x.seconds + tail).fold(0., f64::max);
        let reading = caption.as_deref().map_or(0., |c| c.split_whitespace().count() as f64 / 2.5 + 0.8);
        let seconds = match s["seconds"].is_null() {
            false => number(s, "seconds", usual, 0.02, 3600.).map_err(|_| format!("Shot {name} needs a length between 0.02 seconds and an hour"))?,
            true => usual.max(reading).max(spoken),
        };
        // Rounded on its own, so a change here never alters the length of another shot.
        let frames = ((seconds * format.fps()).round() as u64).max(1);
        let mut captions = Vec::new();
        if mode != "none" {
            match caption {
                Some(c) => captions.push((0, frames, c)),
                None => {
                    for x in own() {
                        let at = |t: f64| ((t * format.fps()).round() as u64).min(frames);
                        if let Some(w) = x.words.clone().filter(|_| at(x.at) < frames) {
                            captions.push((at(x.at), at(x.at + x.seconds + 0.2).max(at(x.at) + 1), w));
                        }
                    }
                    // Narration without a shot keeps its own time, so its words appear on whatever shot is showing.
                    let at = |t: f64| (t * format.fps()).round() as u64;
                    let end = start + frames;
                    for (n, x) in sounds.iter().enumerate().filter(|(_, x)| x.shot.is_none()) {
                        let (from, to) = (at(x.at), at(x.at + x.seconds));
                        // The last few frames of a line are not worth a flash of words on the next shot.
                        let tail = from < start && to < start + at(0.3);
                        if let Some(w) = x.words.clone().filter(|_| from < end && to > start && !tail) {
                            shown.insert(n);
                            captions.push((from.max(start) - start, at(x.at + x.seconds + 0.2).min(end) - start, w));
                        }
                    }
                    captions.sort_by_key(|c| c.0);
                    // One caption at a time, but two that start together share the screen.
                    captions.dedup_by(|b, a| {
                        let same = a.0 == b.0;
                        if same {
                            a.2 = format!("{}\n{}", a.2, b.2);
                            a.1 = a.1.max(b.1);
                        }
                        same
                    });
                    for n in 1..captions.len() {
                        captions[n - 1].1 = captions[n - 1].1.min(captions[n].0);
                    }
                }
            }
        }
        let (mut image, mut picture) = (None, "label");
        if !s["image"].is_null() && s["image"] != "" {
            let path = local_path(&s["image"]).map_err(|e| format!("Shot {name}: {e}"))?;
            if path.is_file() {
                if std::fs::metadata(&path).is_ok_and(|m| m.len() > 300_000_000) {
                    return Err(format!("The picture for shot {name} is over 300 MB. Use a smaller copy."));
                }
                if !pictures.contains_key(&path) {
                    let bytes = std::fs::read(&path).map_err(|e| format!("Cannot read the picture for shot {name}: {e}"))?;
                    pictures.insert(path.clone(), hex(&bytes));
                }
                (image, picture) = (Some((path.clone(), pictures[&path].clone())), "image");
            } else {
                picture = "missing";
                problems.push(json!({"shot": name, "kind": "picture_missing",
                    "message": format!("The picture for shot {name} is missing, so a labeled frame stands in for it.")}));
            }
        }
        let motion = match text(s, "move")?.unwrap_or(if moves == "auto" { ["push_in", "pan_right", "pull_out", "pan_left"][i % 4] } else { moves }) {
            _ if image.is_none() => "none",
            m => MOVES.iter().find(|k| **k == m).ok_or(format!("Shot {name} has an unknown move. Use {}", MOVES.join(", ")))?,
        };
        let focus = match list(s, "focus")? {
            [] => (0.5, 0.5),
            [x, y] => x.as_f64().zip(y.as_f64()).filter(|(x, y)| (0. ..=1.).contains(x) && (0. ..=1.).contains(y)).ok_or("focus needs two numbers from 0 to 1")?,
            _ => return Err("focus needs two numbers from 0 to 1".into()),
        };
        let fill = match text(s, "fit")?.unwrap_or(fit) {
            "fit" => false,
            "fill" => true,
            _ => return Err("fit must be fit or fill".into()),
        };
        let title = text(s, "label")?.or(text(s, "title")?).map(str::to_string).unwrap_or_else(|| format!("Shot {name}"));
        let about = if picture == "missing" { Some("Picture missing".into()) } else { text(s, "description")?.map(str::to_string) };
        let words = if mode == "burned" { captions.clone() } else { Vec::new() };
        let labeled = image.is_none() || labels;
        let shot = Shot { frames, label: labeled.then_some(title), about: about.filter(|_| image.is_none()), image, captions: words, fill, motion,
            amount: number(s, "move_amount", amount, 0.01, 0.5)?, focus };
        out.push(Placed { id: name, key: shot.key(format), start, picture, captions, shot });
        start += frames;
    }
    let total = start as f64 / format.fps();
    let unseen: Vec<&String> = sounds.iter().enumerate().filter(|(n, x)| x.shot.is_none() && x.at < total && !shown.contains(n)).filter_map(|(_, x)| x.words.as_ref()).collect();
    if mode != "none" && !unseen.is_empty() {
        let count = if unseen.len() == 1 { "1 narration line is".into() } else { format!("{} narration lines are", unseen.len()) };
        problems.push(json!({"kind": "words_not_shown", "lines": unseen,
            "message": format!("{count} heard but not captioned, because the shots have captions of their own.")}));
    }
    Ok(out)
}

/// Copy the finished pieces that are still right. A damaged piece is simply drawn again.
fn reuse(previous: &Path, wanted: &[&Placed], folder: &Path, index: &mut Map<String, Value>) {
    let old: Value = std::fs::read(previous.join("segments/index.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    for p in wanted {
        let Some(hash) = old[&p.key].as_str() else { continue };
        let name = format!("{}.mp4", p.key);
        let Ok(bytes) = std::fs::read(previous.join("segments").join(&name)) else { continue };
        if hex(&bytes) == hash && std::fs::write(folder.join(&name), &bytes).is_ok() {
            index.insert(p.key.clone(), hash.into());
        }
    }
}

fn draw(todo: &[&Placed], format: &Format, folder: &Path, workers: usize) -> Result<()> {
    let (next, error) = (AtomicUsize::new(0), Mutex::new(None));
    std::thread::scope(|s| {
        for _ in 0..workers.min(todo.len()) {
            s.spawn(|| {
                while let Some(p) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(e) = p.shot.render(format, folder, &p.key) {
                        next.store(todo.len(), Ordering::Relaxed);
                        error.lock().unwrap().get_or_insert(format!("Shot {} could not be drawn. {e}", p.id));
                    }
                }
            });
        }
    });
    error.into_inner().unwrap().map_or(Ok(()), Err)
}

fn stamp(seconds: f64) -> String {
    let ms = (seconds * 1000.).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let (config, previous) = settings(config)?;
    let config = &config;
    let (width, height) = size(config)?;
    let format = Format { width, height, rate: rate(config)?, crf: number(config, "quality", 20., 0., 40.)? as u32 };
    let half = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).max(2);
    let workers = (number(config, "threads", half as f64, 1., 64.)? as usize).div_ceil(2);
    let shots = list(config, "shots")?;
    if shots.is_empty() || shots.len() > 5000 {
        return Err("An animatic needs between 1 and 5,000 shots".into());
    }
    let mut ids = HashMap::new();
    for (i, s) in shots.iter().enumerate() {
        if ids.insert(shot_id(s, i), i).is_some() {
            return Err(format!("Two shots share the ID {}", shot_id(s, i)));
        }
    }
    let mut problems = Vec::new();
    let sounds = sounds(config, &ids)?;
    let placed = read_shots(config, &format, &sounds, &mut problems)?;
    let total: u64 = placed.iter().map(|p| p.shot.frames).sum();
    let seconds = |frames: u64| frames as f64 / format.fps();

    let folder = own_folder(output, "segments", &["animatic.mp4", "animatic.srt", "mix.tmp", "joins.tmp", SETTINGS])?;
    let mut wanted: Vec<&Placed> = placed.iter().collect();
    wanted.sort_by(|a, b| a.key.cmp(&b.key));
    wanted.dedup_by(|a, b| a.key == b.key);
    let mut index = Map::new();
    if let Some(p) = &previous {
        reuse(p, &wanted, &folder, &mut index);
    }
    let mut todo: Vec<&Placed> = wanted.iter().copied().filter(|p| !index.contains_key(&p.key)).collect();
    // Longest first keeps every worker busy to the end.
    todo.sort_by_key(|p| std::cmp::Reverse(p.shot.frames));
    draw(&todo, &format, &folder, workers)?;
    for p in &todo {
        let bytes = std::fs::read(folder.join(format!("{}.mp4", p.key))).map_err(|e| e.to_string())?;
        index.insert(p.key.clone(), hex(&bytes).into());
    }
    save(&folder.join("index.json"), Value::Object(index).to_string())?;

    // Sound times come from the finished shot starts, so everything after a change moves with it.
    let samples = (seconds(total) * wav::RATE as f64).round() as u64;
    let (mut clips, mut heard) = (Vec::new(), Vec::new());
    for s in &sounds {
        let at = s.shot.map_or(0., |n| seconds(placed[n].start)) + s.at;
        let end = at + s.seconds;
        let name = s.file.file_name().unwrap_or_default().to_string_lossy();
        if let Some(n) = s.shot {
            let over = end - seconds(placed[n].start + placed[n].shot.frames);
            if over > 0.02 {
                problems.push(json!({"shot": placed[n].id, "kind": "sound_runs_on", "over_by": round(over),
                    "message": format!("The sound for shot {} runs {over:.1} seconds past the end of the shot.", placed[n].id)}));
            }
        }
        if end > seconds(total) + 0.02 {
            problems.push(json!({"kind": "sound_cut", "file": s.file, "over_by": round(end - seconds(total)),
                "message": format!("The last {:.1} seconds of {name} come after the final shot and are left out.", (end - seconds(total)).min(s.seconds))}));
        }
        let unit = |t: f64| (t * wav::RATE as f64).round() as u64;
        heard.push(json!({"file": s.file, "shot": s.shot.map(|n| &placed[n].id), "start": round(at), "end": round(end.min(seconds(total)).max(at)), "temporary": s.temporary}));
        clips.push(mix::Clip { file: s.file.clone(), start: unit(at), skip: s.skip, samples: unit(s.seconds).max(1), gain: 10f64.powf(s.gain / 20.) as f32, fade_in: unit(s.fade.0), fade_out: unit(s.fade.1) });
    }
    let raw = output.join("mix.tmp");
    let mixed = if clips.is_empty() { Ok(Default::default()) } else { mix::write(&clips, samples, &raw) };
    let (peak, short) = mixed.inspect_err(|_| drop(std::fs::remove_file(&raw)))?;
    for (n, s) in sounds.iter().enumerate() {
        let had = short.get(&n).map_or(s.seconds, |had| *had as f64 / wav::RATE as f64);
        let want = s.seconds + s.lost;
        // Compressed sound is often a few hundredths shorter than it says.
        if want - had > 0.1 {
            let name = s.file.file_name().unwrap_or_default().to_string_lossy();
            heard[n]["end"] = round(heard[n]["start"].as_f64().unwrap() + had).into();
            problems.push(json!({"shot": heard[n]["shot"], "kind": "sound_damaged", "file": s.file, "over_by": round(want - had),
                "message": format!("{name} should have {want:.1} seconds of sound here but stops after {had:.1}. The file may be cut off.")}));
        }
    }
    let peak = peak as f64;
    let turn_down = if peak > 0.89 { 0.89 / peak } else { 1. };

    let joined: String = placed.iter().map(|p| format!("file 'segments/{}.mp4'\n", p.key)).collect();
    let joins = output.join("joins.tmp");
    save(&joins, joined)?;
    let file = output.join("animatic.mp4");
    let temporary = sounds.iter().any(|s| s.temporary);
    let done = ff::ffmpeg(|c| {
        c.current_dir(output).args(["-f", "concat", "-i", "joins.tmp"]);
        if !clips.is_empty() {
            c.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "mix.tmp", "-map", "0:v", "-map", "1:a", "-c:a", "aac", "-b:a", "192k"]);
            c.args(["-af", &format!("volume={turn_down:.6}")]);
        }
        let note = if temporary { "Animatic with temporary narration. Replace before release." } else { "Animatic" };
        c.args(["-c:v", "copy", "-video_track_timescale", &format.timescale().to_string()]);
        c.args(["-metadata", &format!("comment={note}"), "-movflags", "+faststart"]).arg("animatic.mp4");
    });
    let _ = std::fs::remove_file(&joins);
    let _ = std::fs::remove_file(&raw);
    done?;
    let made = ff::probe(&file)?.video.unwrap_or(0.);
    if (made - seconds(total)).abs() > 0.5 / format.fps() {
        return Err(format!("The finished animatic is {made:.2} seconds long, but the shots add up to {:.2}", seconds(total)));
    }

    let mut subtitles = String::new();
    let lines = placed.iter().flat_map(|p| p.captions.iter().map(move |c| (p.start + c.0, p.start + c.1, &c.2)));
    for (n, (from, to, words)) in lines.enumerate() {
        subtitles += &format!("{}\n{} --> {}\n{}\n\n", n + 1, stamp(seconds(from)), stamp(seconds(to)), words.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n"));
    }
    let captions = output.join("animatic.srt");
    if !subtitles.is_empty() {
        save(&captions, &subtitles)?;
    }
    save(&output.join(SETTINGS), serde_json::to_string_pretty(config).map_err(|e| e.to_string())?)?;
    let table: Vec<_> = placed.iter().map(|p| {
        let end = p.start + p.shot.frames;
        json!({"id": p.id, "start": round(seconds(p.start)), "end": round(seconds(end)), "start_frame": p.start, "frames": p.shot.frames,
            "seconds": round(seconds(p.shot.frames)), "picture": p.picture, "move": p.shot.motion, "drawn": todo.iter().any(|t| t.key == p.key),
            "file": folder.join(format!("{}.mp4", p.key))})
    }).collect();
    let drawn = table.iter().filter(|t| t["drawn"] == true).count();
    Ok(json!({"preset": "animatic", "output": file, "captions": (!subtitles.is_empty()).then_some(captions), "duration": round(seconds(total)), "frames": total,
        "fps": round(format.fps()), "width": width, "height": height, "drawn": drawn, "reused": table.len() - drawn, "shots": table, "sounds": heard,
        "temporary_sound": temporary, "sound_change_db": round(20. * turn_down.log10()), "problems": problems,
        "original_preserved": true, "review_required": true}))
}
