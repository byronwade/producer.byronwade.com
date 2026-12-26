#![allow(dead_code)]
//! Labeled conversations made from offline voices, and a scorer that shares no code with the program.
pub mod score;

use serde_json::{json, Value};
use std::{
    f64::consts::TAU,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};

pub const RATE: usize = 16_000;

/// Three Windows voices and three from FFmpeg's Flite. Six different people were recorded to make them.
pub const VOICES: [&str; 6] = ["Microsoft David", "Microsoft Zira", "Microsoft Mark", "rms", "slt", "awb"];
pub const DAVID: usize = 0;
pub const ZIRA: usize = 1;
pub const MARK: usize = 2;

pub fn job(preset: &str, out: &Path, config: Value) -> Value {
    job_with(preset, out, config, &[])
}

pub fn job_with(preset: &str, out: &Path, config: Value, env: &[(&str, &str)]) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_media-speakers"))
        .arg(preset).arg(out).arg("--json-result").envs(env.iter().copied())
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(config.to_string().as_bytes()).unwrap();
    let done = child.wait_with_output().unwrap();
    serde_json::from_slice(&done.stdout).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&done.stdout)))
}

pub fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub fn ffmpeg(args: &[&str]) -> Vec<u8> {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y", "-threads", "2"]).args(args).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    done.stdout
}

/// Many inputs, each to its own output, twenty at a time because starting FFmpeg is the slow part.
fn convert(list: &[(Vec<String>, PathBuf)], how: &[&str]) {
    for some in list.chunks(20) {
        let mut args: Vec<String> = some.iter().flat_map(|(input, _)| input.clone()).collect();
        for (i, (_, out)) in some.iter().enumerate() {
            args.extend(["-map".into(), format!("{i}:a")]);
            args.extend(how.iter().map(|h| h.to_string()));
            args.push(text(out).into());
        }
        ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
}

static SPEAKING: Mutex<()> = Mutex::new(());

/// Every line of a script in one voice. Kept in Cargo's own temporary folder between runs.
pub fn lines(voice: usize, script: &str) -> Vec<Vec<f64>> {
    let _one = SPEAKING.lock().unwrap_or_else(|e| e.into_inner());
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("voices");
    std::fs::create_dir_all(&folder).unwrap();
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common");
    let script_file = here.join(format!("lines-{script}.txt"));
    let list: Vec<String> = std::fs::read_to_string(&script_file).unwrap().lines().map(str::to_string).collect();
    let name = VOICES[voice].replace(' ', "-");
    let file = |i: usize| folder.join(format!("{name}-{script}-{i}.wav"));
    if !file(list.len() - 1).is_file() {
        if VOICES[voice].starts_with("Microsoft") {
            let done = Command::new("powershell.exe").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(here.join("speak.ps1"))
                .arg("-Text").arg(&script_file).args(["-Voice", VOICES[voice]]).arg("-Out").arg(folder.join(format!("{name}-{script}")))
                .output().unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        } else {
            let all: Vec<_> = list.iter().enumerate().map(|(i, line)| {
                let spoken: String = line.chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect();
                (vec!["-f".into(), "lavfi".into(), "-i".into(), format!("flite=text='{spoken}':voice={}", VOICES[voice])], file(i))
            }).collect();
            convert(&all, &[]);
        }
    }
    // Every voice goes through the same rate and band, so the speech engine is not a giveaway.
    let raw = |i: usize| file(i).with_extension("pcm");
    let new: Vec<_> = (0..list.len()).filter(|i| !raw(*i).is_file()).map(|i| (vec!["-i".into(), text(&file(i)).into()], raw(i))).collect();
    convert(&new, &["-af", "aresample=16000,highpass=f=90,lowpass=f=6500,lowpass=f=6500", "-f", "s16le", "-ac", "1"]);
    (0..list.len()).map(|i| {
        std::fs::read(raw(i)).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.).collect()
    }).collect()
}

pub struct Dice(pub u64);
impl Dice {
    /// From 0 up to 1.
    pub fn roll(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 12) as f64 / (1u64 << 52) as f64
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.roll() * n as f64) as usize
    }
}

fn level(sound: &[f64]) -> f64 {
    let loud: Vec<f64> = sound.iter().filter(|s| s.abs() > 0.005).map(|s| s * s).collect();
    (loud.iter().sum::<f64>() / loud.len().max(1) as f64).sqrt()
}

pub struct Talk {
    pub sound: Vec<f64>,
    /// Who really speaks when: speaker, start and end in seconds.
    pub truth: Vec<(usize, f64, f64)>,
    /// The part of the talking time with two or more people.
    pub overlap: f64,
}

pub struct Plan<'a> {
    pub voices: &'a [usize],
    pub script: &'a str,
    pub seed: u64,
    pub seconds: f64,
    /// Chance that a turn starts before the last one ends.
    pub overlap: f64,
    /// Speech level over noise level, in decibels.
    pub noise: f64,
}

/// A conversation in one small room with steady noise. Truth comes from each voice's own
/// sound before mixing.
pub fn talk(plan: &Plan) -> Talk {
    let mut dice = Dice(plan.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    (0..8).for_each(|_| { dice.roll(); });
    let spoken: Vec<Vec<Vec<f64>>> = plan.voices.iter().map(|v| lines(*v, plan.script)).collect();
    let gains: Vec<f64> = spoken.iter().map(|l| {
        0.08 / level(&l.concat()) * 10f64.powf((dice.roll() * 6. - 3.) / 20.)
    }).collect();
    let length = (plan.seconds * RATE as f64) as usize;
    let mut tracks = vec![vec![0f64; length]; plan.voices.len()];
    let mut at = RATE / 2;
    let mut last = usize::MAX;
    let mut before = 0;
    loop {
        // Everyone speaks once before the order becomes random.
        let mut who = dice.below(plan.voices.len());
        if plan.voices.len() > 1 {
            while who == last {
                who = dice.below(plan.voices.len());
            }
        }
        if before < plan.voices.len() {
            who = before;
        }
        let mut turn: Vec<f64> = Vec::new();
        for _ in 0..1 + dice.below(2) {
            turn.extend(&spoken[who][dice.below(spoken[who].len())]);
        }
        let start = if before > 0 && dice.roll() < plan.overlap {
            at.saturating_sub((RATE as f64 * (0.5 + dice.roll() * 2.)) as usize)
        } else {
            at + (RATE as f64 * dice.roll() * 0.7) as usize
        };
        if start + turn.len() >= length {
            break;
        }
        for (t, s) in tracks[who][start..].iter_mut().zip(&turn) {
            *t += s * gains[who];
        }
        at = at.max(start + turn.len());
        (last, before) = (who, before + 1);
    }
    let step = RATE / 100;
    let mut truth = Vec::new();
    let mut busy = vec![0u8; length / step];
    for (who, track) in tracks.iter().enumerate() {
        let loud: Vec<f64> = track.chunks_exact(step).map(|c| (c.iter().map(|s| s * s).sum::<f64>() / step as f64).sqrt()).collect();
        let top = loud.iter().copied().fold(0., f64::max);
        let on: Vec<usize> = (0..loud.len()).filter(|i| loud[*i] > top * 0.01).collect();
        let mut turns: Vec<(usize, usize)> = Vec::new();
        for i in on {
            match turns.last_mut().filter(|t| i - t.1 <= 25) {
                Some(t) => t.1 = i + 1,
                None => turns.push((i, i + 1)),
            }
        }
        for (a, b) in turns {
            busy[a..b].iter_mut().for_each(|v| *v += 1);
            truth.push((who, a as f64 / 100., b as f64 / 100.));
        }
    }
    let count = |n: u8| busy.iter().filter(|b| **b >= n).count() as f64;
    let overlap = count(2) / count(1).max(1.);
    let mut sound = vec![0f64; length];
    // A few early reflections, a little different for each seat.
    for (who, track) in tracks.iter().enumerate() {
        for (delay, gain) in [(0, 1.), (170 + 37 * who, 0.25), (410 + 23 * who, 0.15), (930 + 11 * who, 0.08)] {
            for i in delay..length {
                sound[i] += track[i - delay] * gain;
            }
        }
    }
    let speech = level(&sound);
    let hiss = noise(length, &mut dice);
    let gain = speech / level(&hiss) * 10f64.powf(-plan.noise / 20.);
    sound.iter_mut().zip(&hiss).for_each(|(s, h)| *s = (*s + h * gain).clamp(-1., 1.));
    Talk { sound, truth, overlap }
}

/// Fan noise with a faint hum.
pub fn noise(length: usize, dice: &mut Dice) -> Vec<f64> {
    let mut low = 0.;
    (0..length).map(|i| {
        let white = dice.roll() - 0.5;
        low = 0.85 * low + white;
        0.05 * low + 0.02 * white + 0.01 * (TAU * 120. * i as f64 / RATE as f64).sin()
    }).collect()
}

pub fn save(file: &Path, sound: &[f64]) {
    let raw = file.with_extension("raw");
    std::fs::write(&raw, sound.iter().flat_map(|s| ((s * 32767.) as i16).to_le_bytes()).collect::<Vec<_>>()).unwrap();
    ffmpeg(&["-f", "s16le", "-ar", "16000", "-ac", "1", "-i", text(&raw), text(file)]);
}

pub fn by_program(id: usize, who: &str, start: f64, end: f64, unsure: f64) -> Value {
    json!({"id": format!("t{id:04}"), "speaker": who, "start": start, "end": end, "uncertainty": unsure, "overlap": 0, "by": "program", "place": []})
}

/// A small speakers.json written by hand, for two speakers in a minute of sound.
pub fn document(folder: &Path, turns: Value) -> PathBuf {
    let person = |id: &str| json!({"id": id, "name": null, "seconds": 1, "turns": 1});
    let doc = json!({"format": "producer-speakers-1", "project": "p", "analysis": "aa", "revision": 1, "source": "C:/talk.wav", "size": 1,
        "track": 0, "duration": 60, "engine": "built in", "trained_model": false,
        "reliability": {"level": "mixed", "reasons": ["Speakers A and B sound alike, so check for turns given to the wrong one."], "note": ""},
        "speakers": [person("A"), person("B")], "next_turn": turns.as_array().unwrap().len() + 1, "turns": turns, "words": [],
        "letters": 2, "history": []});
    fs::create_dir_all(folder).unwrap();
    let file = folder.join("speakers.json");
    fs::write(&file, doc.to_string()).unwrap();
    file
}

pub fn with(file: &Path, change: impl FnOnce(&mut Value)) {
    let mut doc: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    change(&mut doc);
    fs::write(file, doc.to_string()).unwrap();
}

pub fn edit(file: &Path, out: &Path, changes: Value) -> Value {
    let doc: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    job("edit-speakers", out, json!({"project": "p", "speakers_file": file, "analysis": doc["analysis"], "revision": doc["revision"], "changes": changes}))
}

pub fn saved(r: &Value) -> PathBuf {
    r["speakers_file"].as_str().unwrap_or_else(|| panic!("{r}")).into()
}

pub fn find(file: &Path, out: &Path, extra: Value) -> Value {
    let mut config = json!({"file": file, "project": "p"});
    config.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let r = job("diarize", out, config);
    assert!(r["error"].is_null(), "{r}");
    r
}

pub fn turns_of(r: &Value) -> Vec<Value> {
    r["turns"].as_array().unwrap().clone()
}

pub fn at(t: &Value, key: &str) -> f64 {
    t[key].as_f64().unwrap()
}

/// Two people for a minute, saved as a WAV.
pub fn chat(folder: &Path) -> (PathBuf, Talk) {
    let t = talk(&Plan { voices: &[DAVID, ZIRA], script: "held", seed: 9001, seconds: 60., overlap: 0., noise: 25. });
    let file = folder.join("chat.wav");
    save(&file, &t.sound);
    (file, t)
}
