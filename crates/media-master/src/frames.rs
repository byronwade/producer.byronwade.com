//! Whole frames through pipes: FFmpeg decodes and encodes, and the color work happens here in between.
use crate::{color::{Convert, Samples}, ff, own::why, source::Source, timecode::Rate, Result};
use std::{
    io::{Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{sync_channel, Receiver, SyncSender},
    thread::JoinHandle,
};

fn bytes(v: &[u16]) -> &[u8] {
    // Any u16 slice is also a valid, aligned slice of twice as many bytes.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), v.len() * 2) }
}
fn bytes_mut(v: &mut [u16]) -> &mut [u8] {
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), v.len() * 2) }
}

/// It may write over its output, so that must be null, a pipe, or a file this job just made.
pub fn quiet(threads: usize) -> Command {
    let mut c = ff::command("ffmpeg");
    let n = threads.to_string();
    c.args(["-v", "error", "-nostdin", "-y", "-filter_threads", &n, "-filter_complex_threads", &n, "-threads", &n]);
    c
}

/// Run to the end, and return what it complained about on the way.
pub fn fill(threads: usize, build: impl FnOnce(&mut Command)) -> Result<String> {
    let mut c = quiet(threads);
    build(&mut c);
    Tool::start(c)?.finish()
}

/// A child whose errors are kept, and which never outlives this job.
struct Tool {
    child: Child,
    errors: Option<JoinHandle<String>>,
}

impl Tool {
    fn start(mut c: Command) -> Result<Tool> {
        let mut child = c.stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
        let mut pipe = child.stderr.take().unwrap();
        let errors = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = pipe.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        Ok(Tool { child, errors: Some(errors) })
    }
    /// What it complained about on the way, even if it reached the end.
    fn finish(mut self) -> Result<String> {
        let status = self.child.wait().map_err(|e| format!("FFmpeg stopped. {}", why(&e)))?;
        let log = self.errors.take().unwrap().join().unwrap_or_default();
        if status.success() {
            return Ok(log);
        }
        let lines: Vec<_> = log.lines().collect();
        Err(format!("FFmpeg failed: {}", lines[lines.len().saturating_sub(4)..].join(" ")))
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Decode a source to three 16-bit planes. Only the depth and color difference size change here, never the color.
/// Color differences are resized with a bilinear filter, because sharper ones ring into false light at hard edges.
pub fn decoder(source: &Source, rate: Option<Rate>, threads: usize) -> Command {
    let mut c = quiet(threads);
    source.input(&mut c);
    let mut filter = rate.map_or(String::new(), |r| format!("fps={}:start_time=0,", r.text()));
    filter += match source.samples {
        Samples::Rgb => "format=gbrp|gbrp10le|gbrp12le|gbrp16le,zscale,format=gbrp16le",
        // The old full-range formats and tags are made one here.
        Samples::Full => "setparams=range=full,zscale=filter=bilinear:rangein=full:range=full,format=yuv444p16le",
        Samples::Video => "setparams=range=limited,zscale=filter=bilinear:rangein=limited:range=limited,format=yuv444p16le",
    };
    c.args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf", &filter, "-fps_mode", "passthrough", "-f", "rawvideo", "-"]);
    c
}

/// Give every decoded frame to `each`, in order, and return what the decoder complained about.
/// Two frames are read ahead while one is worked on.
pub fn read(mut decode: Command, samples: usize, mut each: impl FnMut(u64, &[u16]) -> Result<()>) -> Result<String> {
    let mut tool = Tool::start({
        decode.stdout(Stdio::piped());
        decode
    })?;
    let mut pipe = tool.child.stdout.take().unwrap();
    let (full, frames) = sync_channel::<Vec<u16>>(2);
    let (back, empty) = sync_channel::<Vec<u16>>(4);
    for _ in 0..4 {
        let _ = back.send(vec![0; samples]);
    }
    let reader = std::thread::spawn(move || -> std::result::Result<(), String> {
        while let Ok(mut frame) = empty.recv() {
            let mut at = 0;
            let room = bytes_mut(&mut frame);
            while at < room.len() {
                match pipe.read(&mut room[at..]).map_err(|e| format!("The source could not be read. {}", why(&e)))? {
                    0 if at == 0 => return Ok(()),
                    0 => return Err("The last frame arrived incomplete".into()),
                    n => at += n,
                }
            }
            if full.send(frame).is_err() {
                return Ok(());
            }
        }
        Ok(())
    });
    let mut count = 0;
    for frame in frames {
        each(count, &frame)?;
        count += 1;
        let _ = back.send(frame);
    }
    let read = reader.join().map_err(|_| "The frame reader stopped")?;
    let log = tool.finish()?;
    read?;
    if count == 0 {
        return Err("No frames could be read from this file".into());
    }
    Ok(log)
}

/// An encoder fed from its own thread, so a slow write never holds up the color work.
pub struct Encoder {
    // Dropped first, so the feeding thread ends before the tool is closed.
    full: Option<SyncSender<Vec<u16>>>,
    empty: Receiver<Vec<u16>>,
    feeder: Option<JoinHandle<()>>,
    tool: Option<Tool>,
    samples: usize,
    made: usize,
}

impl Encoder {
    pub fn start(mut encode: Command, samples: usize) -> Result<Encoder> {
        let mut tool = Tool::start({
            encode.stdin(Stdio::piped()).stdout(Stdio::null());
            encode
        })?;
        let mut pipe: ChildStdin = tool.child.stdin.take().unwrap();
        let (full, frames) = sync_channel::<Vec<u16>>(2);
        let (back, empty) = sync_channel::<Vec<u16>>(4);
        let feeder = std::thread::spawn(move || {
            for frame in frames {
                if pipe.write_all(bytes(&frame)).is_err() {
                    return;
                }
                let _ = back.send(frame);
            }
        });
        Ok(Encoder { full: Some(full), empty, feeder: Some(feeder), tool: Some(tool), samples, made: 0 })
    }

    /// An empty frame to fill.
    pub fn frame(&mut self) -> Result<Vec<u16>> {
        if self.made < 4 {
            self.made += 1;
            return Ok(vec![0; self.samples]);
        }
        self.empty.recv().map_err(|_| self.failure())
    }
    pub fn send(&mut self, frame: Vec<u16>) -> Result<()> {
        let sent = self.full.as_ref().is_some_and(|f| f.send(frame).is_ok());
        if sent { Ok(()) } else { Err(self.failure()) }
    }
    fn failure(&mut self) -> String {
        match self.tool.take().map(Tool::finish) {
            Some(Err(e)) => e,
            _ => "The encoder stopped early".into(),
        }
    }
    pub fn finish(mut self) -> Result<()> {
        drop(self.full.take());
        let _ = self.feeder.take().unwrap().join();
        self.tool.take().map_or(Ok(()), |t| t.finish().map(drop))
    }
}

/// Light in one frame, or part of one.
#[derive(Clone, Copy, Default)]
pub struct Sum {
    /// Brightest channel of the brightest pixel, in nits.
    pub top: f32,
    /// Sum over pixels of each pixel's brightest channel.
    pub total: f64,
    /// Sum of 16-bit luma, a cheap fingerprint of the frame.
    pub luma: u64,
}

/// MaxCLL and MaxFALL as CTA-861.3 defines them.
#[derive(Default)]
pub struct Light {
    pub cll: f64,
    pub cll_frame: u64,
    pub fall: f64,
    pub fall_frame: u64,
    pub frames: u64,
    /// Mean 16-bit luma of each frame.
    pub luma: Vec<f32>,
}

impl Light {
    pub fn add(&mut self, sum: Sum, pixels: usize) {
        let (top, average) = (sum.top as f64, sum.total / pixels as f64);
        if top > self.cll {
            (self.cll, self.cll_frame) = (top, self.frames);
        }
        if average > self.fall {
            (self.fall, self.fall_frame) = (average, self.frames);
        }
        self.luma.push((sum.luma as f64 / pixels as f64) as f32);
        self.frames += 1;
    }
}

pub fn planes(frame: &[u16]) -> [&[u16]; 3] {
    let n = frame.len() / 3;
    [&frame[..n], &frame[n..2 * n], &frame[2 * n..]]
}

/// Convert a frame on several threads, or only measure it when there is nowhere to put the result.
pub fn convert(convert: &Convert, frame: &[u16], out: Option<&mut [u16]>, keep: bool, threads: usize) -> Sum {
    let n = frame.len() / 3;
    let step = n.div_ceil(threads).max(1);
    let input = planes(frame);
    let mut empty = [];
    let measure = out.is_none();
    let out = out.unwrap_or(&mut empty);
    let (first, rest) = out.split_at_mut(out.len() / 3);
    let (second, third) = rest.split_at_mut(rest.len() / 2);
    let mut parts = [first, second, third].map(|p| p.chunks_mut(step));
    std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..n)
            .step_by(step)
            .map(|at| {
                let part = input.map(|p| &p[at..(at + step).min(n)]);
                let [a, b, c] = parts.each_mut().map(|p| p.next().unwrap_or_default());
                scope.spawn(move || {
                    let mut sum = Sum::default();
                    if keep && !measure {
                        a.copy_from_slice(part[0]);
                        b.copy_from_slice(part[1]);
                        c.copy_from_slice(part[2]);
                    }
                    for i in 0..part[0].len() {
                        let light = convert.light([part[0][i], part[1][i], part[2][i]]);
                        let top = light[0].max(light[1]).max(light[2]);
                        sum.top = sum.top.max(top);
                        sum.total += top as f64;
                        if measure || keep {
                            sum.luma += part[0][i] as u64;
                        } else {
                            let [y, u, v] = convert.video(convert.signal(light));
                            (a[i], b[i], c[i]) = (y, u, v);
                            sum.luma += y as u64;
                        }
                    }
                    sum
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).fold(Sum::default(), |a, b| Sum {
            top: a.top.max(b.top),
            total: a.total + b.total,
            luma: a.luma + b.luma,
        })
    })
}
