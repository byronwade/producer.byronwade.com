//! Which sound a movie is heard with. A person decides that: nothing here can know whether one track already holds
//! everyone, as in many screen recordings, or whether each track holds one voice. A track that has sound and is not
//! used is left out. It is always named, with a place to listen to, and no pause in which it has sound is called safe.
use crate::{files::one_name, list, only, question::clock, Result};
use media_core::{ff, media_file, round};
use serde_json::{json, Map, Value};
use std::{ffi::OsStr, fs, path::{Path, PathBuf}};

/// In dB. A track has sound where it is this much louder than its own quiet parts, so the noise of a room does not count.
const LOUDER: f64 = 6.;
/// In dB. Below this there is nothing but rounding.
const NOTHING: f64 = -90.;
/// Keeps the times of a file as they are, counted from where the file starts.
const FROM_ZERO: [&str; 2] = ["-copyts", "-start_at_zero"];

pub struct Track {
    /// "the sound of camera.mov", or "sound track 2 (Guest, eng) of talk.mkv"
    what: String,
    /// What a person sees of it in a list.
    row: Value,
    file: PathBuf,
    /// The number of the track in the file, from 0.
    stream: usize,
    pub used: bool,
    /// Offset and speed on the clock of the recording it is listed with. None when it could not be lined up as a whole.
    place: Option<(f64, f64)>,
    /// Where it has sound, in its own time. None when it was not read to the end.
    sound: Option<Vec<[f64; 2]>>,
}

impl Track {
    /// "Has sound at 0:13.8", which is where it has sound for the longest time.
    fn says(&self) -> String {
        let Some(parts) = &self.sound else { return "Not checked for sound".into() };
        let longest = parts.iter().max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])));
        longest.map_or("No sound was found".into(), |p| format!("Has sound at {}", clock(p[0])))
    }
}

/// Puts a track on another clock. What starts late gets silence first, and what comes before the beginning goes. It needs FROM_ZERO.
fn placed((offset, speed): (f64, f64)) -> String {
    format!("asetpts=PTS/{speed:.9}+({offset:.6})/TB,aresample=48000:async={}:first_pts=0", if speed == 1. { 1 } else { 1000 })
}

/// The sound tracks of a file. One that cannot be read as media counts as one track that nobody checked. The step that needs it explains better.
pub fn of(file: &Path, name: &str) -> Result<Vec<Track>> {
    let mut c = ff::command("ffprobe");
    c.args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=channels:stream_tags=title,name,language,handler_name", "-of", "json"]);
    ff::input(&mut c, file);
    let out = c.output().map_err(ff::missing)?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let unknown = vec![Value::Null];
    let streams = v["streams"].as_array().filter(|_| out.status.success()).unwrap_or(&unknown);
    Ok(streams.iter().enumerate().map(|(i, s)| {
        let tag = |k: &str| s["tags"][k].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        // Cameras and phones write the name of their own software here.
        let handler = tag("handler_name").filter(|h| !["handler", "core media", "gpac"].iter().any(|w| h.to_lowercase().contains(w)));
        let (title, language) = (tag("title").or(tag("name")).or(handler), tag("language").filter(|l| l != "und"));
        let known: Vec<&str> = [&title, &language].into_iter().flatten().map(String::as_str).collect();
        let what = match known.as_slice() {
            _ if streams.len() == 1 => format!("the sound of {name}"),
            [] => format!("sound track {} of {name}", i + 1),
            _ => format!("sound track {} ({}) of {name}", i + 1, known.join(", ")),
        };
        let channels = s["channels"].as_u64().map(|n| match n { 1 => "Mono".into(), 2 => "Stereo".into(), n => format!("{n} channels") });
        let row = json!({"recording": name, "name": title, "language": language, "channels": channels});
        Track { what, row, file: file.into(), stream: i, used: false, place: Some((0., 1.)), sound: None }
    }).collect())
}

/// Where a track is louder than its own quiet parts, from its level in every tenth of a second. One moment in fifty is taken to
/// be quiet, because some people hardly ever stop talking. A track that is almost even says nothing, so all of it counts.
fn loud(levels: &[f64]) -> Vec<[f64; 2]> {
    let mut own: Vec<f64> = levels.iter().copied().filter(|l| *l > NOTHING).collect();
    own.sort_by(f64::total_cmp);
    let Some(top) = own.last() else { return vec![] };
    let quiet = own[own.len() / 50];
    let least = if top - quiet < 2. * LOUDER { NOTHING } else { quiet + LOUDER };
    let on: Vec<usize> = (0..levels.len()).filter(|i| levels[*i] > least).collect();
    on.chunk_by(|a, b| a + 1 == *b).map(|c| [c[0] as f64 / 10., (c[c.len() - 1] + 1) as f64 / 10.]).collect()
}

/// Find where the tracks that are not used have sound, all of one file in one reading.
fn listen(tracks: &mut [Track], output: &Path) {
    let mut rest: Vec<&mut Track> = tracks.iter_mut().filter(|t| !t.used).collect();
    for one in rest.chunk_by_mut(|a, b| a.file == b.file) {
        let levels = |t: &Track| format!("levels-{}.txt", t.stream);
        // Any error ends it, because nothing is certain about a recording that was not read to the end.
        let whole = ff::ffmpeg(|c| {
            // The levels get plain names in the folder of this job, because a filter does not take every path.
            c.current_dir(output).args(FROM_ZERO).arg("-xerror");
            ff::input(c, &one[0].file);
            for t in one.iter() {
                let measure = format!("astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level:file={}", levels(t));
                c.args(["-map", &format!("0:a:{}", t.stream), "-af", &format!("{},highpass=f=150,asetnsamples=4800:p=0,{measure}", placed((0., 1.))), "-f", "null", "-"]);
            }
        }).is_ok();
        for t in one {
            let file = output.join(levels(t));
            let found: Vec<f64> = fs::read_to_string(&file).unwrap_or_default().lines().filter_map(|l| l.split_once('=')?.1.parse().ok()).collect();
            let _ = fs::remove_file(file);
            t.sound = whole.then(|| loud(&found));
        }
    }
}

/// The used tracks as one file on the clock of a recording, each as loud as it is alone. Returns how many dB it had to be turned down.
fn mix(used: &[&Track], recording: &Path, to: &Path) -> Result<f64> {
    let mut files: Vec<&Path> = used.iter().map(|t| t.file.as_path()).collect();
    files.dedup();
    let mut graph = String::new();
    for (i, t) in used.iter().enumerate() {
        let place = t.place.ok_or_else(|| format!("{} could not be lined up as a whole, so it cannot be used", t.what))?;
        let stereo = if t.row["channels"] == "Mono" { "pan=stereo|c0=c0|c1=c0" } else { "aformat=channel_layouts=stereo" };
        let input = files.iter().position(|f| *f == t.file).unwrap_or(0);
        graph += &format!("[{input}:a:{}]{},{stereo},aformat=sample_fmts=fltp[t{i}];", t.stream, placed(place));
    }
    graph += &(0..used.len()).map(|i| format!("[t{i}]")).collect::<String>();
    graph += &format!("amix=inputs={}:duration=longest:normalize=0,apad=whole_dur={:.6}", used.len(), ff::probe(recording)?.duration);
    let run = |end: &str, out: &[&OsStr]| {
        let log = ff::ffmpeg(|c| {
            c.args(FROM_ZERO);
            files.iter().for_each(|f| ff::input(c, f));
            c.args(["-filter_complex", &format!("{graph}{end}[out]"), "-map", "[out]", "-map_metadata", "-1"]).args(out);
        })?;
        files.iter().enumerate().try_for_each(|(i, f)| ff::read_to_the_end(f, &log.lines().filter(|l| l.contains(&format!("in#{i}/"))).collect::<String>())).map(|_| log)
    };
    let log = run(",astats=measure_perchannel=none:measure_overall=Peak_level", &["-f".as_ref(), "null".as_ref(), "-".as_ref()])?;
    let peak: f64 = log.rsplit_once("Peak level dB: ").and_then(|(_, r)| r.split_whitespace().next()).and_then(|p| p.parse().ok()).ok_or("The loudness of the chosen tracks could not be read")?;
    let down = if peak > 0.01 { peak + 0.5 } else { 0. };
    run(&format!(",volume={:.3}dB", -down), &["-c:a".as_ref(), "flac".as_ref(), "-sample_fmt".as_ref(), "s32".as_ref(), to.as_os_str()])?;
    Ok(down)
}

/// What to call one of some recordings: its file name, with as many of its folders as it takes to tell it from the others.
pub fn name(file: &Path, all: &[PathBuf]) -> String {
    let (parts, own) = (file.iter().collect::<Vec<_>>(), one_name(file));
    let others: Vec<PathBuf> = all.iter().map(|o| one_name(o)).filter(|o| *o != own).collect();
    let short = |from: usize| parts[from..].iter().collect::<PathBuf>();
    let from = (0..parts.len()).rev().find(|n| !others.iter().any(|o| o.ends_with(one_name(&short(*n)))));
    short(from.unwrap_or(0)).to_string_lossy().replace('\\', "/")
}

/// The answer for one recording: a track, or a list of them, counted from 1.
fn answer(v: &Value, name: &str, count: usize, one: bool) -> Result<Vec<usize>> {
    let given = if v.is_array() { list(v, "tracks")? } else { std::slice::from_ref(v) };
    let number = |t: &Value| t.as_f64().filter(|n| n.fract() == 0. && (1. ..=count as f64).contains(n)).map(|n| n as usize).ok_or_else(|| format!("For {name}, sound tracks 1 to {count} can be used, not {t}"));
    let mut used = given.iter().map(number).collect::<Result<Vec<_>>>()?;
    used.sort_unstable();
    if let Some(twice) = used.windows(2).find(|w| w[0] == w[1]) {
        return Err(format!("For {name}, sound track {} is named twice", twice[0]));
    }
    match used.len() {
        0 => Err(format!("For {name}, choose at least one sound track")),
        2.. if one => Err(format!("Choose one sound track of {name}. It is only used to line up the picture")),
        _ => Ok(used),
    }
}

/// The tracks that are not used and have sound, or may have. `sound` holds each part of it on the clock of the recording, from and
/// to, and where that begins in the file itself. It is null when nobody knows where the sound is.
pub fn left_out(tracks: &[Track]) -> Vec<Value> {
    tracks.iter().filter(|t| !t.used && t.sound != Some(vec![])).map(|t| {
        let sound = t.place.zip(t.sound.as_ref()).map(|((offset, speed), parts)| parts.iter().map(|p| [round(p[0] / speed + offset), round(p[1] / speed + offset), p[0]]).collect::<Vec<_>>());
        json!({"what": t.what, "say": format!("Left out: {}. {}. Studio cannot tell whether the movie already holds it.", t.what, t.says()), "sound": sound})
    }).collect()
}

/// sound-tracks: which sound of each recording to use. A recording with one track is passed on as it is. With more, it asks,
/// and `recordings` stays empty until every one has an answer in `tracks`, such as {"1": [1, 2]}. With `line_up` the answer is
/// the one track that a camera is lined up with. `cameras` were lined up with the first recording. Their sound follows its own
/// tracks in the list, and `needed` shows the list while any of it is left out. `beside` are recordings of other steps, so that
/// no two are called the same.
pub fn choose(output: &Path, config: &Value) -> Result<Value> {
    only(config, "sound-tracks", &["recordings", "tracks", "line_up", "cameras", "beside"])?;
    let read = |key: &str| list(&config[key], key)?.iter().map(|v| media_file(if v.is_object() { &v["file"] } else { v })).collect::<Result<Vec<PathBuf>>>();
    let (files, cameras, line_up) = (read("recordings")?, read("cameras")?, config["line_up"] == true);
    let all = [files.clone(), cameras.clone(), read("beside")?].concat();
    let empty = Map::new();
    let answers = if config["tracks"].is_null() { &empty } else {
        config["tracks"].as_object().ok_or("Give the tracks by the number of the recording, such as {\"1\": [1, 2]}")?
    };
    if let Some(k) = answers.keys().find(|k| !(1..=files.len()).any(|n| n.to_string() == **k)) {
        return Err(format!("There is nothing to choose for recording \"{k}\". The recordings are number 1 to {}", files.len()));
    }
    let (mut found, mut names) = (Vec::new(), Vec::new());
    for (i, file) in files.iter().enumerate() {
        let name = name(file, &all);
        let mut tracks = of(file, &name)?;
        // The main recording may be one of the cameras.
        for (n, camera) in cameras.iter().enumerate().filter(|(_, c)| i == 0 && one_name(c) != one_name(file)) {
            let c = &config["cameras"][n];
            // More than one part means that it stopped or slipped, so one place does not fit all of it.
            let fits = c["synced"] == true && c["parts"].as_array().is_none_or(|p| p.len() < 2);
            let place = fits.then(|| (c["offset_seconds"].as_f64().unwrap_or(0.), c["speed"].as_f64().unwrap_or(1.)));
            tracks.extend(of(camera, &self::name(camera, &all))?.into_iter().map(|t| Track { place, ..t }));
        }
        let numbers = match answers.get(&(i + 1).to_string()) {
            Some(a) => answer(a, &name, tracks.len(), line_up)?,
            // With one track there is nothing to choose.
            None if tracks.len() < 2 => (1..=tracks.len()).collect(),
            None => {
                names.push(name.clone());
                vec![]
            }
        };
        numbers.iter().for_each(|n| tracks[n - 1].used = true);
        found.push((file, name, tracks, numbers));
    }
    let asks = !names.is_empty();
    if asks && !answers.is_empty() {
        return Err(format!("Choose the sound tracks of every recording. Still missing: {}", names.join(", ")));
    }

    let (mut ready, mut needed, mut lines, mut warnings) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (i, (file, name, mut tracks, numbers)) in found.into_iter().enumerate() {
        if asks || !line_up {
            listen(&mut tracks, output);
        }
        let rest = if asks || line_up { vec![] } else { left_out(&tracks) };
        if names.contains(&name) || !(cameras.is_empty() || rest.is_empty()) {
            let rows = tracks.iter().enumerate().map(|(n, t)| {
                let mut row = t.row.clone();
                (row["track"], row["used"], row["sound"]) = (json!(n + 1), json!(t.used), json!((!t.used).then(|| t.says())));
                row
            });
            needed.push(json!({"number": i + 1, "recording": name, "file": file, "tracks": rows.collect::<Vec<_>>()}));
        }
        let used: Vec<&Track> = tracks.iter().filter(|t| t.used).collect();
        let heard: Vec<&str> = used.iter().map(|t| t.what.as_str()).collect();
        let (mut sound, mut track) = (file.clone(), used.first().map_or(0, |t| t.stream));
        if used.len() > 1 || used.iter().any(|t| t.file != *file) {
            let stem: String = file.file_stem().unwrap_or_default().to_string_lossy().chars().take(40).collect();
            (sound, track) = (output.join(format!("{}-{stem}-tracks-{}.flac", i + 1, numbers.iter().map(usize::to_string).collect::<Vec<_>>().join("-"))), 0);
            let down = mix(&used, file, &sound)?;
            if down > 0. {
                warnings.push(json!(format!("These were too loud together, so their mix is {down:.1} dB quieter: {}.", heard.join(", "))));
            }
        }
        lines.extend(rest.iter().map(|t| t["say"].clone()));
        ready.push(json!({"name": name, "file": file, "sound": sound, "track": track, "used": numbers, "heard": heard, "left_out": rest}));
    }
    let some = |v: Vec<Value>| if v.is_empty() { Value::Null } else { json!(v) };
    Ok(json!({"all_heard": !asks && lines.is_empty(), "recordings": if asks { vec![] } else { ready }, "needed": some(needed), "names": names, "left_out": some(lines), "warnings": some(warnings)}))
}

/// Where sound that is left out falls in a part of a movie. `from` is where that part begins in the recording, which plays at `speed`.
pub fn unheard(entry: &Value, start: f64, end: f64, from: f64, speed: f64) -> Vec<Value> {
    // When nobody knows where the sound is, it may be anywhere.
    let anywhere = vec![json!([from, from + (end - start) * speed, null])];
    let parts = entry["left_out"].as_array().into_iter().flatten().flat_map(|t| t["sound"].as_array().unwrap_or(&anywhere).iter().map(move |p| (&t["what"], p)));
    parts.filter_map(|(what, p)| {
        let (a, b) = (p[0].as_f64()?, p[1].as_f64()?);
        let (first, last) = ((start + (a - from) / speed).max(start), (start + (b - from) / speed).min(end));
        (first < last).then(|| json!({"start": round(first), "end": round(last), "what": what, "from": p[2].as_f64().map(|own| round(own + (from - a).max(0.))), "speed": speed}))
    }).collect()
}
