//! Bringing a finished mix to its loudness under a true-peak ceiling.
use crate::{
    audio::{pack, Format, Writer},
    meter::{Highest, Loudness, Quick, PEAK_DELAY, RATE, UNSEEN},
    Result,
};
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};

pub const STEREO: Format = Format { rate: RATE as u32, channels: 2, layout: None, seconds: None };

/// A stereo float scratch file that removes itself, on Windows even if this program is stopped.
pub struct Scratch {
    path: PathBuf,
    file: Option<File>,
    bytes: Vec<u8>,
}

impl Scratch {
    pub fn create(path: PathBuf) -> Result<Scratch> {
        let mut options = File::options();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0400_0000); // delete on close
        let file = options.open(&path).map_err(|e| format!("Cannot write in the job folder: {e}"))?;
        Ok(Scratch { path, file: Some(file), bytes: Vec::new() })
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        let file = self.file.as_mut().ok_or("This scratch file is closed")?;
        pack(samples, &mut self.bytes);
        file.write_all(&self.bytes).map_err(|_| "Cannot write the mix. Check the free disk space.".into())
    }

    fn each(&self, mut sink: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
        let mut file = self.file.as_ref().ok_or("This scratch file is closed")?;
        file.rewind().map_err(|e| e.to_string())?;
        let (mut bytes, mut floats) = (vec![0; 1 << 18], Vec::new());
        loop {
            let mut held = 0;
            while held < bytes.len() {
                match file.read(&mut bytes[held..]).map_err(|e| e.to_string())? {
                    0 => break,
                    n => held += n,
                }
            }
            if held == 0 {
                return Ok(());
            }
            floats.clear();
            floats.extend(bytes[..held].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            sink(&floats)?;
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
    }
}

const LOOK: usize = RATE / 200;

/// Turns down only the moments that would pass the ceiling, starting 5 ms early.
struct Limiter {
    ceiling: f32,
    peak: Quick,
    delay: VecDeque<[f32; 2]>,
    lows: VecDeque<(usize, f32)>,
    ramp: VecDeque<f32>,
    sum: f64,
    held: f32,
    back: f32,
    count: usize,
    deepest: f32,
    busy: usize,
}

impl Limiter {
    fn new(ceiling: f32) -> Limiter {
        Limiter {
            ceiling,
            peak: Quick::new(),
            delay: VecDeque::from(vec![[0.; 2]; LOOK + PEAK_DELAY]),
            lows: VecDeque::new(),
            ramp: VecDeque::from(vec![1.; LOOK]),
            sum: LOOK as f64,
            held: 1.,
            back: 1. - (-1. / (0.12 * RATE as f32)).exp(),
            count: 0,
            deepest: 1.,
            busy: 0,
        }
    }

    fn push(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let need = (self.ceiling / self.peak.push(&frame, self.ceiling).max(1e-9)).min(1.);
        while self.lows.back().is_some_and(|l| l.1 >= need) {
            self.lows.pop_back();
        }
        self.lows.push_back((self.count, need));
        if self.lows[0].0 + LOOK < self.count {
            self.lows.pop_front();
        }
        self.held = self.lows[0].1.min(self.held + (1. - self.held) * self.back);
        self.sum += self.held as f64 - self.ramp.pop_front().unwrap_or(1.) as f64;
        self.ramp.push_back(self.held);
        self.delay.push_back(frame);
        let gain = ((self.sum / LOOK as f64) as f32).min(1.);
        self.count += 1;
        self.deepest = self.deepest.min(gain);
        self.busy += (gain < 0.708) as usize;
        self.delay.pop_front().unwrap_or_default().map(|s| s * gain)
    }
}

pub struct Level {
    pub gain: f64,
    pub lufs: f64,
    pub peak: f64,
    /// Deepest limiting in decibels, and the share of time spent more than 3 dB down.
    pub deepest: f64,
    pub busy: f64,
}

fn pass(mix: &Scratch, gain: f64, ceiling: f64, mut out: Option<&mut Writer>) -> Result<Level> {
    let mut limiter = Limiter::new(10f32.powf(ceiling as f32 / 20.));
    let (mut loudness, mut peak) = (Loudness::new(), Highest::new());
    let (by, mut skip, mut done) = (10f32.powf(gain as f32 / 20.), LOOK + PEAK_DELAY, Vec::new());
    let mut run = |samples: &[f32]| -> Result<()> {
        done.clear();
        for f in samples.chunks_exact(2) {
            let y = limiter.push([f[0] * by, f[1] * by]);
            if skip > 0 {
                skip -= 1;
            } else {
                peak.push(&y);
                done.extend(y);
            }
        }
        loudness.push(&done);
        out.as_mut().map_or(Ok(()), |w| w.write(&done))
    };
    mix.each(&mut run)?;
    run(&vec![0.; 2 * (LOOK + PEAK_DELAY)])?;
    Ok(Level {
        gain,
        lufs: loudness.integrated(),
        peak: 20. * (peak.finish() as f64 + 1e-9).log10(),
        deepest: -20. * (limiter.deepest as f64).log10(),
        busy: limiter.busy as f64 / limiter.count.max(1) as f64,
    })
}

/// Loudness and true peak with nothing done to the sound.
pub fn measure(mix: &Scratch) -> Result<(f64, f64)> {
    let (mut loudness, mut peak) = (Loudness::new(), Highest::new());
    mix.each(|samples| {
        loudness.push(samples);
        samples.chunks_exact(2).for_each(|f| peak.push(f));
        Ok(())
    })?;
    Ok((loudness.integrated(), 20. * (peak.finish() as f64 + 1e-9).log10()))
}

/// Finds the gain that meets the target, or keeps a set one, then writes the result if a file is given.
pub fn finish(mix: &Scratch, start: f64, target: f64, ceiling: f64, fixed: Option<f64>, file: Option<&Path>) -> Result<Level> {
    // Leave a little room for players that look between samples more finely.
    let mut limit = ceiling - 0.2;
    let mut gain = fixed.unwrap_or(target - start);
    let mut level = pass(mix, gain, limit, None)?;
    for n in 0..10 {
        // Loudness and ceiling can chase each other. The ceiling matters more, so the last passes see to that alone.
        let free = fixed.is_none() && n < 6;
        let (off, over) = (target - level.lufs, level.peak - (ceiling - UNSEEN));
        if (!free || off.abs() <= 0.1) && over <= 0. {
            break;
        }
        if free {
            // A limiter gives back less than it is asked for.
            gain += off * if level.deepest > 1. { 1.4 } else { 1. };
        }
        if over > 0. {
            // A little extra, or it creeps toward the ceiling and never gets there.
            limit -= over + 0.02;
            // Near 24 kHz a lower limit can move a peak instead of lowering it. Turning both down lowers it for certain.
            if !free && fixed.is_none() {
                gain -= over + 0.02;
            }
        }
        level = pass(mix, gain, limit, None)?;
    }
    if let Some(file) = file {
        let mut writer = Writer::create(file, &STEREO)?;
        level = pass(mix, gain, limit, Some(&mut writer))?;
        writer.finish()?;
    }
    Ok(level)
}
