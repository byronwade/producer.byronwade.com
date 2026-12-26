//! Scratch narration: one file per line plus a timed track, all clearly temporary.
use crate::{flag, id, linked, list, number, only_keys, own_folder, round, text, voice::Speaker, wav, Result};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, path::{Path, PathBuf}};

pub const MARK: &str = "Temporary scratch narration by a computer voice. Replace before release.";
const TRACK: &str = "temporary-narration.wav";
const TOO_LATE: &str = "comes too late. One narration can be up to 12 hours long.";
const SECOND: f64 = wav::RATE as f64;

struct Line {
    id: String,
    text: String,
    speaker: Option<String>,
    start: Option<f64>,
    end: Option<f64>,
    voice: usize,
    speed: f64,
    keep: Map<String, Value>,
}

pub fn voices(_: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &[])?;
    on_own_thread(|| {
        let all: Vec<_> = Speaker::new()?.voices.iter().map(|v| json!({"name": v.name, "language": v.language})).collect();
        Ok(json!({"preset": "voices", "voices": all, "offline": true}))
    })
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    only_keys(config, &["lines", "text", "scenes", "script", "voice", "voices", "speed", "gap", "max_speedup", "read_action"])?;
    on_own_thread(|| narrate(output, config))
}

fn on_own_thread(work: impl FnOnce() -> Result<Value> + Send) -> Result<Value> {
    std::thread::scope(|s| s.spawn(work).join().map_err(|_| "Windows speech stopped unexpectedly".to_string())?)
}

fn has_words(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// Lines come from a list, from plain text, or from a parsed script.
/// A silent beat such as "..." in text or a script is skipped, and returned second.
fn source(config: &Value) -> Result<(Vec<Value>, Vec<Value>)> {
    let given = ["lines", "text", "scenes", "script"].iter().filter(|k| !config[**k].is_null()).count();
    if given != 1 {
        return Err("Give the words once: as lines, as text, or as a script".into());
    }
    if let Some(all) = text(config, "text")? {
        let lines = all.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| json!({ "text": l }));
        return Ok(lines.partition(|l| has_words(l["text"].as_str().unwrap())));
    }
    let script = if config["script"].is_null() { config.clone() } else { linked(&config["script"])? };
    if script["scenes"].is_null() {
        return Ok((list(&script, "lines")?.to_vec(), Vec::new()));
    }
    let action = flag(config, "read_action", false)?;
    let (mut lines, mut silent) = (Vec::new(), Vec::new());
    for scene in list(&script, "scenes")? {
        for e in list(scene, "elements")? {
            let kind = e["kind"].as_str().unwrap_or("");
            if matches!(kind, "dialogue" | "lyric") || action && kind == "action" {
                let one = e["text"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
                if !one.is_empty() {
                    let to = if has_words(&one) { &mut lines } else { &mut silent };
                    to.push(json!({"id": e["id"], "text": one, "speaker": e["speaker"], "scene": scene["id"]}));
                }
            }
        }
    }
    Ok((lines, silent))
}

fn pick(speaker: &Speaker, name: &str) -> Result<usize> {
    let want = name.to_lowercase();
    let find = |test: &dyn Fn(&str) -> bool| speaker.voices.iter().position(|v| test(&v.name.to_lowercase()));
    find(&|n| n == want).or_else(|| find(&|n| n.contains(&want))).ok_or_else(|| {
        let all: Vec<_> = speaker.voices.iter().map(|v| v.name.as_str()).collect();
        format!("There is no voice called {name} on this PC. Choose from: {}", all.join(", "))
    })
}

fn read_lines(speaker: &Speaker, config: &Value) -> Result<(Vec<Line>, Vec<Value>)> {
    let default = text(config, "voice")?.map_or(Ok(0), |v| pick(speaker, v))?;
    let speed = number(config, "speed", 1., 0.5, 2.)?;
    let mut cast = Vec::new();
    match &config["voices"] {
        Value::Null => {}
        Value::Object(map) => {
            for (who, voice) in map {
                cast.push((who.trim().to_lowercase(), pick(speaker, voice.as_str().ok_or("Each entry in voices needs a voice name")?)?));
            }
        }
        _ => return Err("voices must match speaker names to voice names".into()),
    }
    let (raw, silent) = source(config)?;
    if raw.is_empty() {
        return Err("There are no words to read".into());
    }
    if raw.len() > 5000 {
        return Err("Read at most 5,000 lines at a time".into());
    }
    let (mut lines, mut seen) = (Vec::new(), HashSet::new());
    for (i, l) in raw.iter().enumerate() {
        let n = i + 1;
        only_keys(l, &["id", "text", "speaker", "start", "end", "seconds", "voice", "speed", "shot", "offset", "scene"])?;
        let words = text(l, "text")?.ok_or(format!("Line {n} has no words"))?.replace('\0', "");
        if words.chars().count() > 5000 {
            return Err(format!("Line {n} is too long. Split it into shorter lines."));
        }
        if !has_words(&words) {
            return Err(format!("Line {n} has nothing to say"));
        }
        let name = id(&l["id"]).unwrap_or_else(|| format!("line-{n}"));
        if !seen.insert(name.clone()) {
            return Err(format!("Two lines share the ID {name}"));
        }
        let time = |key: &str| if l[key].is_null() { Ok(None) } else { number(l, key, 0., 0., 86_400.).map(Some) };
        let (start, seconds) = (time("start")?, time("seconds")?);
        if start.is_some_and(|s| s * SECOND >= wav::MOST as f64) {
            return Err(format!("Line {n} {TOO_LATE}"));
        }
        // A length without a start still works: it holds from wherever the line lands.
        let end = match (time("end")?, start, seconds) {
            (Some(_), _, Some(_)) => return Err(format!("Line {n} has both an end and a length. Give one.")),
            (Some(_), None, _) => return Err(format!("Line {n} has an end but no start")),
            (Some(e), Some(s), _) if e <= s => return Err(format!("Line {n} ends before it starts")),
            (Some(e), Some(s), _) => Some(e - s),
            (None, _, len) => len,
        };
        let who = text(l, "speaker")?.map(str::to_string);
        let voice = match text(l, "voice")? {
            Some(v) => pick(speaker, v)?,
            None => who.as_ref().and_then(|w| cast.iter().find(|c| c.0 == w.to_lowercase())).map_or(default, |c| c.1),
        };
        let keep = ["shot", "offset", "scene"].iter().filter(|k| !l[**k].is_null()).map(|k| (k.to_string(), l[*k].clone())).collect();
        lines.push(Line { id: name, text: words, speaker: who, start, end, voice, speed: number(l, "speed", speed, 0.5, 2.)?, keep });
    }
    Ok((lines, silent))
}

/// The voice without the silence Windows adds around it, so a line starts when it should.
fn trim(samples: &[i16]) -> &[i16] {
    let loud = |s: &i16| s.unsigned_abs() > 100;
    let Some(first) = samples.iter().position(loud) else { return &[] };
    let last = samples.iter().rposition(loud).unwrap();
    &samples[first.saturating_sub(240)..(last + 2400).min(samples.len())]
}

/// The file each attempt is spoken into. It goes away however the job ends.
struct Draft(PathBuf);

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Lines may overlap when the script pins them too close. Only the part still open is in memory.
struct Track {
    wav: wav::Writer,
    from: usize,
    open: Vec<i32>,
}

impl Track {
    fn flush(&mut self, to: usize) -> Result<()> {
        let count = (to - self.from).min(self.open.len());
        self.wav.push(self.open.drain(..count).map(|s| s.clamp(-32768, 32767) as i16))?;
        self.wav.push(std::iter::repeat_n(0, to - self.from - count))?;
        self.from = to;
        Ok(())
    }

    fn add(&mut self, at: usize, voice: &[i16]) {
        let skip = at - self.from;
        self.open.resize(self.open.len().max(skip + voice.len()), 0);
        self.open[skip..].iter_mut().zip(voice).for_each(|(a, b)| *a += *b as i32);
    }
}

fn narrate(output: &Path, config: &Value) -> Result<Value> {
    let gap = number(config, "gap", 0.35, 0., 10.)?;
    let most = number(config, "max_speedup", 1.4, 1., 2.)?;
    let speaker = Speaker::new()?;
    if speaker.voices.is_empty() {
        return Err("Windows has no voices installed. Add one under Settings, Time and language, Speech.".into());
    }
    let (lines, silent) = read_lines(&speaker, config)?;
    let folder = own_folder(output, "lines", &[TRACK])?;
    let draft = Draft(folder.join("draft.wav"));
    let step = |ratio: f64| 10. * ratio.log(3.);

    let (mut done, mut problems, mut files) = (Vec::new(), Vec::new(), Vec::new());
    let mut cursor = 0f64;
    for (i, line) in lines.iter().enumerate() {
        let start = line.start.unwrap_or(if i == 0 { 0. } else { cursor + gap });
        // Without its own length, a line has until the next pinned line.
        let next = lines.get(i + 1).and_then(|n| n.start).map(|n| n - start).filter(|s| *s > 0.);
        let slot = line.end.or(next);
        let base = step(line.speed).round().clamp(-10., 10.) as i32;
        let mut top = (base + step(most).floor() as i32).min(10);
        let (mut rate, mut natural) = (base, None);
        let samples = loop {
            speaker.speak(line.voice, rate, &line.text, &draft.0)?;
            let all = wav::read(&draft.0)?;
            let voice = trim(&all).to_vec();
            if voice.is_empty() {
                return Err(format!("{} made no sound for line {}. Try another voice.", speaker.voices[line.voice].name, i + 1));
            }
            let seconds = voice.len() as f64 / SECOND;
            let first = *natural.get_or_insert(seconds);
            if rate > base && first / seconds > most {
                (rate, top) = (rate - 1, rate - 1);
                continue;
            }
            match slot {
                Some(s) if seconds > s && rate < top => rate = (rate + (step(seconds / s).ceil() as i32).max(1)).min(top),
                _ => break voice,
            }
        };
        let seconds = samples.len() as f64 / SECOND;
        if (start + seconds) * SECOND >= wav::MOST as f64 {
            return Err(format!("Line {} {TOO_LATE}", i + 1));
        }
        let file = folder.join(format!("{:04}-temporary{}.wav", i + 1, slug(line.speaker.as_deref().unwrap_or(""))));
        let mut w = wav::Writer::new(&file, &format!("Temporary: {}", line.id))?;
        w.push(samples.iter().copied())?;
        w.finish()?;
        let over = slot.map_or(0., |s| (seconds - s).max(0.));
        if over > 0.0005 {
            problems.push(json!({"line": line.id, "kind": "too_long", "over_by": round(over),
                "message": format!("Line {} runs {over:.1} seconds past its time. Shorten the words or give it longer.", i + 1)}));
        }
        let mut entry = json!({"id": line.id, "text": line.text, "speaker": line.speaker, "voice": speaker.voices[line.voice].name,
            "file": file, "start": round(start), "end": round(start + seconds), "seconds": round(seconds), "slot": slot.map(round),
            "speed_change": round(natural.unwrap_or(seconds) / seconds), "over_by": round(over), "temporary": true});
        entry.as_object_mut().unwrap().extend(line.keep.clone());
        done.push(entry);
        files.push(((start * SECOND).round() as usize, file));
        cursor = start + seconds;
    }
    drop(draft);

    files.sort_by_key(|f| f.0);
    let path = output.join(TRACK);
    let mut track = Track { wav: wav::Writer::new(&path, "Temporary narration")?, from: 0, open: Vec::new() };
    for (at, file) in &files {
        track.flush(*at)?;
        track.add(*at, &wav::read(file)?);
    }
    let end = track.from + track.open.len();
    track.flush(end)?;
    track.wav.finish()?;

    // Overlaps are possible even when each line fits its own length.
    let mut order: Vec<&Value> = done.iter().collect();
    order.sort_by(|a, b| a["start"].as_f64().unwrap().total_cmp(&b["start"].as_f64().unwrap()));
    // Each line is compared with whichever earlier line ends last, not just the one before it.
    let end_of = |l: &Value| l["end"].as_f64().unwrap();
    let mut longest = order[0];
    for line in &order[1..] {
        let over = end_of(longest) - line["start"].as_f64().unwrap();
        if over > 0.0015 {
            problems.push(json!({"line": line["id"], "kind": "overlap", "over_by": round(over),
                "message": format!("{} starts {over:.1} seconds before {} has finished. Both are in the track.",
                    line["id"].as_str().unwrap(), longest["id"].as_str().unwrap())}));
        }
        if end_of(line) > end_of(longest) {
            longest = line;
        }
    }
    let seconds = end as f64 / SECOND;
    Ok(json!({"preset": "narrate", "temporary": true, "note": MARK, "output": path, "duration": round(seconds),
        "lines": done, "skipped": silent, "problems": problems, "offline": true, "original_preserved": true, "review_required": true}))
}

/// A speaker name as a short, safe part of a file name.
pub(crate) fn slug(name: &str) -> String {
    let plain: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let short: String = plain.split_whitespace().collect::<Vec<_>>().join("-").chars().take(40).collect();
    if short.is_empty() { short } else { format!("-{short}") }
}
