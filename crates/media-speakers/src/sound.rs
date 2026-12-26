//! Reads a recording once and keeps a few numbers per frame: the shape of the sound
//! in 32 bands and the pitch. The sound itself is never held in memory.
use crate::{
    math::{Row, DIM},
    reliability::Problem,
};
use media_core::{ff, Result};
use realfft::RealFftPlanner;
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    process::{Child, ChildStdout, Stdio},
    thread::JoinHandle,
};

pub const RATE: usize = 16_000;
const HOP: usize = 320;
/// Frames per second.
pub const FPS: f64 = (RATE / HOP) as f64;
const WINDOW: usize = 640;
const FFT: usize = 1024;
pub const BANDS: usize = 32;
const MOST_HOURS: usize = 12;

pub type Bands = [f32; BANDS];

pub struct Sound {
    /// Power in each band.
    pub power: Vec<Bands>,
    /// Pitch as octaves above 100 Hz, when the frame has a clear one.
    pub pitch: Vec<Option<f32>>,
}

/// What FFmpeg said while it read.
#[derive(Default)]
struct Log {
    errors: usize,
    /// The file does not say how long it is, so FFmpeg guessed.
    guessed: bool,
}

/// A recording's sound as 16 kHz mono, a second at a time.
struct Samples {
    child: Child,
    pipe: BufReader<ChildStdout>,
    log: Option<JoinHandle<Log>>,
    sides: usize,
    block: Vec<i16>,
    at: usize,
}

impl Samples {
    /// Gaps and late starts become silence, so times match media-transcript's word times. `zero` is
    /// the file's own start time. With `-copyts` FFmpeg leaves the clock alone, so it is taken off once.
    fn open(file: &Path, track: usize, zero: f64) -> Result<Self> {
        let mut c = ff::command("ffprobe");
        c.args(["-v", "error", "-select_streams", &format!("a:{track}"), "-show_entries", "stream=channels", "-of", "csv=p=0"]);
        ff::input(&mut c, file);
        let stereo = String::from_utf8_lossy(&c.output().map_err(ff::missing)?.stdout).split_whitespace().next() == Some("2");
        let sides = if stereo { 2 } else { 1 };
        let mut c = ff::command("ffmpeg");
        c.args(["-hide_banner", "-nostdin", "-nostats", "-v", "level+warning", "-threads", "2", "-copyts"]);
        ff::input(&mut c, file);
        c.args(["-map", &format!("0:a:{track}"), "-ac", &sides.to_string(), "-af"]);
        c.arg(format!("asetpts=PTS-{zero:.6}/TB,aresample={RATE}:async=1:first_pts=0"));
        c.args(["-f", "s16le", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(ff::missing)?;
        let pipe = BufReader::with_capacity(1 << 16, child.stdout.take().unwrap());
        let said = BufReader::new(child.stderr.take().unwrap());
        // Read as it comes, or a damaged file could fill the pipe and stop FFmpeg.
        let log = std::thread::spawn(move || {
            let mut log = Log::default();
            for line in said.split(b'\n').map_while(std::io::Result::ok) {
                let line = String::from_utf8_lossy(&line);
                // A recording that starts between two key frames makes the picture decoder complain. The sound is fine.
                let picture = ["[h264", "[hevc", "[av1", "[libdav1d", "[vp8", "[vp9", "[mpeg2video", "[mpeg4", "[mjpeg"].iter().any(|p| line.starts_with(p));
                log.errors += usize::from(!picture && (line.contains("[error]") || line.contains("[fatal]")));
                log.guessed |= line.contains("Estimating duration");
            }
            log
        });
        Ok(Samples { child, pipe, log: Some(log), sides, block: Vec::new(), at: 0 })
    }

    /// The number of samples put in `out`, fewer only at the end. The rest is silence.
    fn fill(&mut self, out: &mut [f32], copy: &mut Option<WavCopy>) -> Result<usize> {
        let mut got = 0;
        while got < out.len() {
            if self.at == self.block.len() {
                let mut bytes = Vec::with_capacity(RATE * self.sides * 2);
                self.pipe.by_ref().take((RATE * self.sides * 2) as u64).read_to_end(&mut bytes).map_err(|e| format!("Cannot read the sound: {e}"))?;
                let all: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                self.block = if self.sides == 2 { mono(&all) } else { all };
                self.at = 0;
                if self.block.is_empty() {
                    break;
                }
                if let Some(copy) = copy {
                    copy.add(&self.block)?;
                }
            }
            let n = (out.len() - got).min(self.block.len() - self.at);
            for (o, s) in out[got..got + n].iter_mut().zip(&self.block[self.at..]) {
                *o = *s as f32 / 32768.;
            }
            (got, self.at) = (got + n, self.at + n);
        }
        out[got..].fill(0.);
        Ok(got)
    }

    fn end(mut self) -> Result<Log> {
        let fine = self.child.wait().map_err(|e| e.to_string())?.success();
        let log = self.log.take().and_then(|l| l.join().ok()).unwrap_or_default();
        if fine { Ok(log) } else { Err(UNREADABLE.into()) }
    }
}

impl Drop for Samples {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const UNREADABLE: &str = "The sound in this recording cannot be read";

/// One second of left and right as one. When the two cancel out, as they do when one side of a
/// microphone cable is wired backwards, the louder side is used alone.
fn mono(pairs: &[i16]) -> Vec<i16> {
    let (mut left, mut right, mut both) = (0i64, 0i64, 0i64);
    for p in pairs.chunks_exact(2) {
        let (l, r) = (p[0] as i64, p[1] as i64);
        (left, right, both) = (left + l * l, right + r * r, both + (l + r) * (l + r) / 4);
    }
    // One silent side alone makes the mix a quarter as strong.
    let cancelled = both * 10 < left.max(right);
    let side = usize::from(right > left);
    pairs.chunks_exact(2).map(|p| if cancelled { p[side] } else { ((p[0] as i32 + p[1] as i32) / 2) as i16 }).collect()
}

/// A WAV file of the same sound, for a program that wants to hear it.
struct WavCopy(BufWriter<File>, u32);

impl WavCopy {
    fn new(file: File) -> Result<Self> {
        let mut out = BufWriter::new(file);
        // The two sizes are filled in at the end.
        let mut head = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        head.extend((RATE as u32).to_le_bytes());
        head.extend((RATE as u32 * 2).to_le_bytes());
        head.extend(b"\x02\0\x10\0data\0\0\0\0");
        out.write_all(&head).map_err(|e| e.to_string())?;
        Ok(WavCopy(out, 0))
    }
    fn add(&mut self, sound: &[i16]) -> Result<()> {
        self.1 += sound.len() as u32 * 2;
        let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
        self.0.write_all(&bytes).map_err(|e| format!("Cannot save the sound for the speaker engine: {e}"))
    }
    fn end(mut self) -> std::io::Result<()> {
        for (at, size) in [(4, 36 + self.1), (40, self.1)] {
            self.0.seek(SeekFrom::Start(at))?;
            self.0.write_all(&size.to_le_bytes())?;
        }
        self.0.flush()
    }
}

/// FFmpeg takes a WAV file that was cut off for a shorter one, but its first lines still give the full size.
fn cut_wav(file: &Path) -> bool {
    let mut head = [0u8; 12];
    let Ok(mut f) = File::open(file) else { return false };
    let Ok(size) = f.metadata().map(|m| m.len()) else { return false };
    if f.read_exact(&mut head).is_err() || &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return false;
    }
    let said = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
    // Programs that write to a pipe put a huge number here because they cannot know.
    said < 0x7FFF_0000 && said + 8 > size + 1
}

/// Anything that shows the file is damaged or incomplete. `length` is how long it says this track is.
fn problems(file: &Path, read: f64, length: Option<f64>, zero: f64, log: &Log) -> Vec<Problem> {
    let mut out = Vec::new();
    // Some formats give the time the track ends, not how long it is, so the start comes off.
    let length = length.filter(|_| !log.guessed).map(|l| l - zero.max(0.));
    if let Some(length) = length.filter(|l| read + 1. + l * 0.005 < *l) {
        out.push(Problem { text: format!("The sound stops after {read:.1} s, but the file says there are {length:.1} s. It may be cut off or damaged."), serious: true });
    } else if cut_wav(file) {
        out.push(Problem { text: "This WAV file is smaller than it says it is, so its end may be missing.".into(), serious: true });
    }
    if log.errors > 0 {
        out.push(Problem { text: "Parts of the sound could not be read, so turns there may be missing or wrong.".into(), serious: false });
    }
    out
}

fn mel(hz: f32) -> f32 {
    (1. + hz / 700.).ln()
}

/// `length` is how long the file says this track is. `copy` gets the same sound as a WAV file.
pub fn read(file: &Path, track: usize, zero: f64, length: Option<f64>, copy: Option<File>) -> Result<(Sound, Vec<Problem>)> {
    let mut samples = Samples::open(file, track, zero)?;
    let mut copy = copy.map(WavCopy::new).transpose()?;

    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let back = RealFftPlanner::<f32>::new().plan_fft_inverse(FFT);
    let (mut time, mut freq) = (fft.make_input_vec(), fft.make_output_vec());
    let mut lag = back.make_output_vec();
    let (mut work, mut work_back) = (fft.make_scratch_vec(), back.make_scratch_vec());
    let window: Vec<f32> =
        (0..WINDOW).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / WINDOW as f32).cos()).collect();
    // How fast the window alone makes later lags shrink.
    let fade: Vec<f32> = (0..RATE / 60).map(|k| window.iter().zip(&window[k..]).map(|(a, b)| a * b).sum::<f32>()).collect();
    let (low, high) = (mel(80.), mel(7600.));
    let edges: Vec<f32> = (0..BANDS + 2)
        .map(|i| 700. * ((low + (high - low) * i as f32 / (BANDS + 1) as f32).exp() - 1.) * FFT as f32 / RATE as f32)
        .collect();

    let mut sound = Sound { power: Vec::new(), pitch: Vec::new() };
    let mut held = vec![0f32; WINDOW];
    // Half a hop ahead, so the window sits on the middle of the time its frame stands for.
    let had_sound = samples.fill(&mut held[WINDOW - HOP / 2..], &mut copy)? > 0;
    let mut next = [0f32; HOP];
    while had_sound && samples.fill(&mut next, &mut copy)? > 0 {
        held.copy_within(HOP.., 0);
        held[WINDOW - HOP..].copy_from_slice(&next);
        time.fill(0.);
        for i in 0..WINDOW {
            time[i] = held[i] * window[i];
        }
        fft.process_with_scratch(&mut time, &mut freq, &mut work).map_err(|e| e.to_string())?;
        let mut bands = [0f32; BANDS];
        for (b, value) in bands.iter_mut().enumerate() {
            let (from, mid, to) = (edges[b], edges[b + 1], edges[b + 2]);
            for (k, f) in freq.iter().enumerate().take(to as usize + 1).skip(from.ceil() as usize) {
                let k = k as f32;
                let share = if k < mid { (k - from) / (mid - from) } else { (to - k) / (to - mid) };
                *value += share.max(0.) * f.norm_sqr();
            }
        }
        // Pitch: the delay at which the lower part of the sound best repeats.
        for (k, f) in freq.iter_mut().enumerate() {
            let hz = k * RATE / FFT;
            *f = if (60..1500).contains(&hz) { realfft::num_complex::Complex::new(f.norm_sqr(), 0.) } else { Default::default() };
        }
        back.process_with_scratch(&mut freq, &mut lag, &mut work_back).map_err(|e| e.to_string())?;
        let level = |k: usize| lag[k] / fade[k] * fade[0] / lag[0].max(1e-9);
        let (first, last) = (RATE / 420, RATE / 65);
        let top = (first..last).map(level).fold(0., f32::max);
        // The shortest delay that is nearly as good, so an octave below is not picked by chance.
        let best = (first..last).find(|k| level(*k) > top * 0.9 && level(*k) >= level(k - 1) && level(*k) >= level(k + 1));
        sound.power.push(bands);
        sound.pitch.push(best.filter(|_| top > 0.6 && lag[0] > 1e-4).map(|k| (RATE as f32 / k as f32 / 100.).log2()));
        if sound.power.len() > MOST_HOURS * 3600 * FPS as usize {
            return Err(format!("This recording is longer than {MOST_HOURS} hours. Split it first."));
        }
    }
    let log = samples.end()?;
    if sound.power.is_empty() {
        return Err(UNREADABLE.into());
    }
    if let Some(copy) = copy {
        copy.end().map_err(|e| format!("Cannot save the sound for the speaker engine: {e}"))?;
    }
    let problems = problems(file, sound.power.len() as f64 / FPS, length, zero, &log);
    Ok((sound, problems))
}

/// The frame that starts at this time.
pub fn frames(seconds: f64) -> usize {
    (seconds * FPS).round().max(0.) as usize
}

/// The steady background in each band, for every stretch of two seconds.
pub struct Background(Vec<Bands>);

const STRETCH: usize = 100;

impl Background {
    pub fn of(power: &[Bands]) -> Self {
        // The quietest tenth of each stretch and its neighbors, about 22 s in all.
        // A stretch with no sound at all, as before a late track starts, says nothing about it.
        let quiet: Vec<Option<Bands>> = power.chunks(STRETCH).map(|c| {
            c.iter().any(|p| p.iter().sum::<f32>() > 1e-4).then(|| std::array::from_fn(|b| {
                let mut v: Vec<f32> = c.iter().map(|p| p[b]).collect();
                let place = v.len() / 10;
                *v.select_nth_unstable_by(place, f32::total_cmp).1
            }))
        }).collect();
        Background((0..quiet.len()).map(|i| {
            let near = &quiet[i.saturating_sub(5)..(i + 6).min(quiet.len())];
            std::array::from_fn(|b| {
                let mut v: Vec<f32> = near.iter().flatten().map(|q| q[b]).collect();
                v.sort_by(f32::total_cmp);
                v.get(v.len() / 5).copied().unwrap_or(0.).max(1e-7)
            })
        }).collect())
    }
    pub fn at(&self, frame: usize) -> &Bands {
        &self.0[(frame / STRETCH).min(self.0.len() - 1)]
    }
}

/// Sound left in each band once the background is taken away.
pub fn clean(power: &Bands, background: &Bands) -> Bands {
    std::array::from_fn(|b| (power[b] - 1.5 * background[b]).max(0.3 * background[b]).max(1e-6))
}

/// The shape of a sound without its loudness: a cosine transform of the log bands.
pub struct Shape([[f32; BANDS]; DIM]);

impl Default for Shape {
    fn default() -> Self {
        Shape(std::array::from_fn(|d| std::array::from_fn(|b| {
            let turn = std::f32::consts::PI * (d + 1) as f32 * (b as f32 + 0.5) / BANDS as f32;
            // Later coefficients are smaller. The lift brings them to a similar size.
            turn.cos() * (2. / BANDS as f32).sqrt() * (1. + 0.12 * d as f32)
        })))
    }
}

impl Shape {
    pub fn of(&self, bands: &Bands) -> Row {
        let log = bands.map(f32::ln);
        std::array::from_fn(|d| self.0[d].iter().zip(&log).map(|(a, b)| a * b).sum())
    }
}

/// Speech or not for each frame. Speech rises above the background and has a voice in it.
pub fn speech(sound: &Sound, background: &Background) -> Vec<bool> {
    let n = sound.power.len();
    let rise: Vec<f32> = (0..n).map(|i| {
        let (p, q) = (&sound.power[i], background.at(i));
        // Bands from about 200 to 5000 Hz.
        (3..27).map(|b| (p[b] / q[b]).max(1.).log10().min(3.)).sum::<f32>() / 24.
    }).collect();
    let loud: f32 = {
        let mut v: Vec<f32> = rise.iter().step_by(1 + n / 200_000).copied().collect();
        v.sort_by(f32::total_cmp);
        v[v.len() * 9 / 10]
    };
    let limit = (loud * 0.3).clamp(0.3, 0.6);
    let smooth = |i: usize| {
        let near = &rise[i.saturating_sub(1)..(i + 2).min(n)];
        near.iter().sum::<f32>() / near.len() as f32
    };
    let mut on: Vec<bool> = (0..n).map(|i| smooth(i) > limit).collect();
    let fill = |on: &mut Vec<bool>, value: bool, shortest: usize| {
        let mut i = 0;
        while i < n {
            let end = (i..n).find(|j| on[*j] != on[i]).unwrap_or(n);
            if on[i] == value && end - i < shortest && (value || (i > 0 && end < n)) {
                on[i..end].fill(!value);
            }
            i = end;
        }
    };
    fill(&mut on, true, 3);
    fill(&mut on, false, 13);
    fill(&mut on, true, 8);
    // Clicks, hiss and rustle have no steady pitch.
    for (from, to) in runs(&on, |v| *v) {
        let voiced = sound.pitch[from..to].iter().flatten().count();
        if voiced < 4 || voiced * 8 < to - from {
            on[from..to].fill(false);
        }
    }
    on
}

/// Stretches [from, to) where the test holds.
pub fn runs<T>(list: &[T], test: impl Fn(&T) -> bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, v) in list.iter().enumerate() {
        if test(v) {
            match out.last_mut().filter(|r| r.1 == i) {
                Some(r) => r.1 = i + 1,
                None => out.push((i, i + 1)),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_is_mixed_unless_its_sides_cancel() {
        let wave: Vec<i16> = (0..8000).map(|i| (i * 37 % 8000 - 4000) as i16).collect();
        let pairs = |right: fn(i16) -> i16| mono(&wave.iter().flat_map(|l| [*l, right(*l)]).collect::<Vec<_>>());
        assert_eq!(pairs(|l| l), wave);
        assert_eq!(pairs(|l| -l), wave);
        assert_eq!(pairs(|_| 0), wave.iter().map(|v| v / 2).collect::<Vec<_>>());
    }
}
