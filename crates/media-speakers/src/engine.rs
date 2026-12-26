//! Who does the listening. The built-in way needs nothing installed. A program that uses a
//! trained voice model can take its place by answering one JSON line:
//!   in:  {"audio": "sound.wav", "least": 1, "most": 6, "overlap": true}
//!   out: {"name": "my model 1.0", "turns": [{"speaker": "x", "start": 0.5, "end": 2.1, "uncertainty": 0.1}]}
//! `uncertainty` may be left out. `audio` is 16 kHz mono, timed from the start of the recording.
use crate::{
    os::Group,
    sound::{runs, FPS},
    voices::{find, Features, Limits},
};
use media_core::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::channel,
    time::Duration,
};

#[derive(Clone, Debug)]
pub struct Turn {
    pub speaker: usize,
    pub start: f64,
    pub end: f64,
    /// Chance from 0 to 1 that this is not the right person, as far as the engine can tell.
    pub uncertainty: Option<f64>,
}

/// The recording to listen to.
pub struct Recording<'a> {
    pub duration: f64,
    pub features: &'a Features,
    /// The sound as a WAV file, for an engine that asked for it.
    pub audio: Option<&'a Path>,
}

pub trait Engine {
    fn hear(&mut self, recording: &Recording, limits: &Limits) -> Result<Vec<Turn>>;
    fn name(&self) -> String;
    fn trained(&self) -> bool;
    fn wants_sound(&self) -> bool {
        false
    }
}

pub struct BuiltIn {
    /// Pauses shorter than this stay inside a turn, in seconds.
    pub pause: f64,
}

impl Engine for BuiltIn {
    fn name(&self) -> String {
        "built in".into()
    }
    fn trained(&self) -> bool {
        false
    }
    fn hear(&mut self, recording: &Recording, limits: &Limits) -> Result<Vec<Turn>> {
        let heard = find(recording.features, limits);
        let mut turns = Vec::new();
        for (speaker, sure) in heard.active.iter().enumerate() {
            let mine = |p: &Option<(u8, Option<u8>)>| {
                p.is_some_and(|(a, b)| a as usize == speaker || b.is_some_and(|b| b as usize == speaker))
            };
            let mut list: Vec<(usize, usize)> = Vec::new();
            for r in runs(&heard.path, mine) {
                // A pause someone else speaks in is the end of a turn.
                let quiet = |l: &(usize, usize)| (r.0 - l.1) as f64 <= self.pause * FPS && heard.path[l.1..r.0].iter().all(Option::is_none);
                match list.last_mut().filter(|l| quiet(l)) {
                    Some(l) => l.1 = r.1,
                    None => list.push(r),
                }
            }
            for (from, to) in list.into_iter().filter(|r| r.1 - r.0 >= 8) {
                let known: Vec<f32> = (from..to).filter(|i| mine(&heard.path[*i])).map(|i| sure[i]).collect();
                turns.push(Turn {
                    speaker,
                    start: from as f64 / FPS,
                    end: to as f64 / FPS,
                    uncertainty: Some(1. - (known.iter().sum::<f32>() / known.len() as f32) as f64),
                });
            }
        }
        Ok(turns)
    }
}

pub struct Program {
    file: PathBuf,
    name: String,
}

impl Program {
    /// Programs come only from the environment, so a job's settings can never start one.
    pub fn from_environment() -> Result<Self> {
        let file = std::env::var_os("LOGICCUT_SPEAKER_ENGINE").map(PathBuf::from)
            .ok_or("No other speaker engine is set up. Use the built-in one, or set LOGICCUT_SPEAKER_ENGINE to a program.")?;
        if !file.is_file() {
            return Err("The speaker engine set in LOGICCUT_SPEAKER_ENGINE was not found".into());
        }
        Ok(Program { file, name: String::new() })
    }
}

/// No turn is shorter than this, in seconds.
pub const SHORTEST: f64 = 0.05;

const STOPPED: &str = "The speaker engine stopped before it finished. The built-in engine can still do this.";
const ODD: &str = "The speaker engine gave an answer that makes no sense. The built-in engine can still do this.";

impl Engine for Program {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn trained(&self) -> bool {
        true
    }
    fn wants_sound(&self) -> bool {
        true
    }
    fn hear(&mut self, recording: &Recording, limits: &Limits) -> Result<Vec<Turn>> {
        let request = json!({ "audio": recording.audio, "least": limits.least, "most": limits.most, "overlap": limits.overlap });
        let answer = self.ask(&request, Duration::from_secs_f64(300. + recording.duration * 2.))?;
        if let Some(error) = answer["error"].as_str() {
            return Err(format!("The speaker engine could not do this: {error}"));
        }
        self.name = answer["name"].as_str().unwrap_or("other engine").chars().take(100).collect();
        #[derive(Deserialize)]
        struct Said {
            speaker: Value,
            start: f64,
            end: f64,
            uncertainty: Option<f64>,
        }
        let list: Vec<Said> = serde_json::from_value(answer["turns"].clone()).map_err(|_| ODD)?;
        let mut speakers = HashMap::new();
        let mut turns = Vec::new();
        for t in list {
            let fits = t.start >= 0. && t.end > t.start && t.start < recording.duration + 0.1
                && t.uncertainty.is_none_or(|u| (0. ..=1.).contains(&u));
            if !fits {
                return Err(ODD.into());
            }
            // The last turn may run a little past the end. What is left of it can be nothing.
            let end = t.end.min(recording.duration);
            if end - t.start < SHORTEST {
                continue;
            }
            let next = speakers.len();
            let speaker = *speakers.entry(t.speaker.to_string()).or_insert(next);
            turns.push(Turn { speaker, start: t.start, end, uncertainty: t.uncertainty });
        }
        if speakers.len() > limits.most {
            return Err(format!("The speaker engine found {} people, but at most {} were allowed", speakers.len(), limits.most));
        }
        Ok(turns)
    }
}

impl Program {
    fn ask(&self, request: &Value, limit: Duration) -> Result<Value> {
        let mut c = Command::new(&self.file);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_4000); // no window, below normal priority
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().map_err(|e| format!("Cannot start the speaker engine: {e}"))?;
        let group = Group::of(&child);
        // A program that ends early closes this pipe. Its missing answer reports that.
        let _ = writeln!(child.stdin.take().unwrap(), "{request}");
        let out = BufReader::new(child.stdout.take().unwrap());
        let (send, answer) = channel();
        std::thread::spawn(move || send.send(out.lines().next().and_then(|l| l.ok())));
        let line = answer.recv_timeout(limit).ok().flatten();
        // The answer is all we need. This also stops what a launcher or script started.
        drop(group);
        let _ = child.kill();
        let _ = child.wait();
        serde_json::from_str(&line.ok_or(STOPPED)?).map_err(|_| ODD.into())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_slow_engine_is_stopped_with_everything_it_started() {
        let folder = tempfile::tempdir().unwrap();
        let (file, beat) = (folder.path().join("slow.cmd"), folder.path().join("beat.txt"));
        // A launcher whose own child writes a line about once a second.
        std::fs::write(&file, format!("@cmd /c \"for /l %%i in (1,1,60) do @(echo x>>\"{}\" & ping -n 2 127.0.0.1 >nul)\"\r\n", beat.display())).unwrap();
        let program = Program { file, name: String::new() };
        assert_eq!(program.ask(&json!({}), Duration::from_secs(4)), Err(STOPPED.into()));
        let size = || std::fs::metadata(&beat).map_or(0, |m| m.len());
        let before = size();
        assert!(before > 0, "the stand-in ran");
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(size(), before, "its child still runs");
    }
}
