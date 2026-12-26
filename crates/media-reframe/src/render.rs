//! Writing the reframed video. Crops land between pixels, so slow pans do not step.
use crate::{
    ff,
    own::Own,
    video::Info,
    Rect, Result,
};
use std::{
    io::{BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::sync_channel,
};

pub struct Job<'a> {
    pub source: &'a Path,
    pub info: &'a Info,
    pub range: (f64, Option<f64>),
    pub size: (usize, usize),
    pub quality: f64,
    pub threads: usize,
    /// The new file. We hold it, and FFmpeg writes through the same open file, so nobody else can.
    pub to: &'a Own,
}

/// Four-tap weights for one output line of samples. Shrinking widens the taps to avoid shimmer.
struct Taps {
    start: Vec<usize>,
    weight: Vec<f32>,
    count: usize,
}

fn taps(from: f64, step: f64, n: usize, size: usize) -> Taps {
    let wide = step.max(1.);
    let count = ((4. * wide).ceil() as usize).min(size);
    let cubic = |x: f64| {
        let x = x.abs();
        if x < 1. { 1.5 * x * x * x - 2.5 * x * x + 1. } else if x < 2. { -0.5 * x * x * x + 2.5 * x * x - 4. * x + 2. } else { 0. }
    };
    let (mut start, mut weight) = (Vec::with_capacity(n), vec![0f32; n * count]);
    for i in 0..n {
        let p = from + i as f64 * step;
        let low = (p - 2. * wide).floor() as i64 + 1; // the outermost weight is zero
        let first = low.clamp(0, (size - count) as i64);
        let row = &mut weight[i * count..(i + 1) * count];
        let mut sum = 0.;
        for j in low..low + (4. * wide).ceil() as i64 {
            let w = cubic((j as f64 - p) / wide);
            sum += w;
            // Past the edge, the edge repeats.
            row[(j.clamp(0, size as i64 - 1) - first).clamp(0, count as i64 - 1) as usize] += w as f32;
        }
        row.iter_mut().for_each(|w| *w /= sum as f32);
        start.push(first as usize);
    }
    Taps { start, weight, count }
}

fn resize(src: &[u8], (sw, sh): (usize, usize), dst: &mut [u8], (dw, dh): (usize, usize), x: Taps, y: Taps, line: &mut Vec<f32>) {
    let (top, bottom) = (y.start[0].min(y.start[dh - 1]), (y.start[dh - 1] + y.count).min(sh));
    line.clear();
    line.resize((bottom - top) * dw, 0.);
    for (row, out) in line.chunks_exact_mut(dw).enumerate() {
        let from = &src[(row + top) * sw..(row + top + 1) * sw];
        if x.count == 4 {
            // Enlarging, the usual case. A fixed length lets the compiler use wide registers.
            for ((o, s), w) in out.iter_mut().zip(&x.start).zip(x.weight.chunks_exact(4)) {
                let p: &[u8; 4] = from[*s..s + 4].try_into().unwrap();
                *o = p[0] as f32 * w[0] + p[1] as f32 * w[1] + p[2] as f32 * w[2] + p[3] as f32 * w[3];
            }
            continue;
        }
        for (i, o) in out.iter_mut().enumerate() {
            let w = &x.weight[i * x.count..(i + 1) * x.count];
            *o = from[x.start[i]..x.start[i] + x.count].iter().zip(w).map(|(p, w)| *p as f32 * w).sum();
        }
    }
    let mut sum = vec![0f32; dw];
    for (i, out) in dst.chunks_exact_mut(dw).enumerate() {
        sum.fill(0.5);
        for j in 0..y.count {
            let (w, at) = (y.weight[i * y.count + j], (y.start[i] - top + j) * dw);
            if w != 0. {
                sum.iter_mut().zip(&line[at..at + dw]).for_each(|(s, v)| *s += v * w);
            }
        }
        out.iter_mut().zip(&sum).for_each(|(o, s)| *o = *s as u8);
    }
}

/// One crop of a 4:2:0 frame at the output size.
pub fn crop(src: &[u8], (sw, sh): (usize, usize), at: &Rect, (dw, dh): (usize, usize), line: &mut Vec<f32>) -> Vec<u8> {
    let mut out = vec![0; dw * dh * 3 / 2];
    let (x, y) = (at.x * sw as f64, at.y * sh as f64);
    let (kx, ky) = (at.w * sw as f64 / dw as f64, at.h * sh as f64 / dh as f64);
    let (luma, color) = out.split_at_mut(dw * dh);
    resize(src, (sw, sh), luma, (dw, dh), taps(x + 0.5 * kx - 0.5, kx, dw, sw), taps(y + 0.5 * ky - 0.5, ky, dh, sh), line);
    // Color samples sit on every second column, and between rows.
    let (cw, ch, ow, oh) = (sw / 2, sh / 2, dw / 2, dh / 2);
    for (p, plane) in color.chunks_exact_mut(ow * oh).enumerate() {
        let tx = taps((x + 0.5 * kx - 0.5) / 2., kx, ow, cw);
        let ty = taps((y + ky - 1.) / 2., ky, oh, ch);
        resize(&src[sw * sh + p * cw * ch..], (cw, ch), plane, (ow, oh), tx, ty, line);
    }
    out
}

fn encoder(c: &mut Command, job: &Job) {
    let threads = job.threads.to_string();
    c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", &job.quality.to_string(), "-pix_fmt", "yuv420p", "-threads", &threads]);
    let whole = job.range == (0., None);
    let copy = whole && job.info.audio.iter().all(|a| matches!(a.0.as_str(), "aac" | "mp3" | "ac3" | "eac3" | "alac" | "opus" | "flac"));
    c.args(["-c:a", if copy { "copy" } else { "aac" }]);
    if !copy {
        // By channel, because FFmpeg 9.1 can hang on one channel at 192k.
        for (i, a) in job.info.audio.iter().enumerate() {
            c.args([format!("-b:a:{i}"), format!("{}k", 96 * a.1.clamp(1, 6))]);
        }
    }
    c.args(["-f", "mp4", "fd:"]);
}

fn part(c: &mut Command, job: &Job) {
    if job.range.0 > 0. {
        c.args(["-ss", &format!("{:.6}", job.range.0)]);
    }
    if let Some(end) = job.range.1 {
        c.args(["-t", &format!("{:.6}", end - job.range.0)]);
    }
    ff::input(c, job.source);
}

fn tail(log: &str) -> String {
    let lines: Vec<_> = log.lines().rev().take(3).collect();
    let said = lines.into_iter().rev().collect::<Vec<_>>().join(" ");
    let why = if said.trim().is_empty() { "FFmpeg stopped before it was done." } else { said.trim() };
    format!("Cannot write the video: {why}")
}

/// A steady color tag for every frame, so players show the same colors as before.
fn colors(info: &Info) -> String {
    let tags: String = info.color.iter().map(|(k, v)| format!(":{k}={v}")).collect();
    format!("setparams=range=tv{tags}")
}

/// Settings for the scaler: video range, and for RGB the matrix that the tag will name.
fn levels(info: &Info) -> String {
    let range = if info.full_range { ":out_range=tv" } else { "" };
    format!("{range}{}", if info.rgb { ":out_color_matrix=bt709" } else { "" })
}

/// Fill the frame by moving a crop. The crop is asked for at each output frame time.
pub fn fill(job: &Job, crop_at: impl Fn(f64) -> Rect + Sync) -> Result<u64> {
    let even = |v: f64| (v / 2.).round() as usize * 2;
    let from = (even(job.info.width), even(job.info.height));
    let (w, h) = job.size;
    let to = job.to.out()?;
    let mut decode = ff::command("ffmpeg");
    decode.args(["-v", "error", "-nostdin", "-threads", &job.threads.to_string()]);
    part(&mut decode, job);
    // An even rate, padded from time zero, keeps sound and picture together.
    let filter = format!("fps=fps={}:start_time=0,scale={}:{}:flags=bicubic{},setsar=1,format=yuv420p", job.info.rate.0, from.0, from.1, levels(job.info));
    decode.args(["-map", "0:V:0", "-vf", &filter, "-f", "rawvideo", "-"]).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut decode = decode.spawn().map_err(ff::missing)?;

    let mut encode = ff::command("ffmpeg");
    encode.args(["-v", "error", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", &format!("{w}x{h}"), "-r", &job.info.rate.0, "-i", "-"]);
    part(&mut encode, job);
    encode.args(["-map", "0:v", "-map", "1:a?", "-vf", &colors(job.info)]);
    encoder(&mut encode, job);
    let encode = encode.stdin(Stdio::piped()).stdout(to).stderr(Stdio::piped()).spawn();
    let mut encode = match encode {
        Ok(e) => e,
        Err(e) => {
            let _ = decode.kill();
            let _ = decode.wait();
            return Err(ff::missing(e));
        }
    };

    let mut input = BufReader::with_capacity(1 << 20, decode.stdout.take().unwrap());
    let mut output = encode.stdin.take().unwrap();
    let (send, frames) = sync_channel::<Vec<u8>>(job.threads * 2);
    let size = from.0 * from.1 * 3 / 2;
    let (count, all) = std::thread::scope(|s| {
        s.spawn(move || loop {
            let mut frame = vec![0; size];
            if input.read_exact(&mut frame).is_err() || send.send(frame).is_err() {
                break;
            }
        });
        let mut n = 0u64;
        let frames = frames; // dropped on the way out, which also stops the reader
        loop {
            let batch: Vec<_> = frames.iter().take(job.threads).collect();
            if batch.is_empty() {
                return (n, true);
            }
            let (crop_at, rate) = (&crop_at, job.info.rate.1);
            let done: Vec<Vec<u8>> = std::thread::scope(|s| {
                let work: Vec<_> = batch.iter().enumerate().map(|(i, f)| {
                    let at = crop_at((n + i as u64) as f64 / rate + job.range.0);
                    s.spawn(move || crop(f, from, &at, (w, h), &mut Vec::new()))
                }).collect();
                work.into_iter().map(|w| w.join().unwrap()).collect()
            });
            for f in &done {
                if output.write_all(f).is_err() {
                    return (n, false); // the encoder's own message says why
                }
            }
            n += done.len() as u64;
        }
    });
    drop(output);
    if !all {
        let _ = decode.kill();
    }
    let read = decode.wait().map_err(|e| e.to_string())?.success();
    let out = encode.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(tail(&String::from_utf8_lossy(&out.stderr)));
    }
    if !read || count == 0 {
        return Err("Cannot read every frame of this video".into());
    }
    Ok(count)
}

/// Fit the whole picture, over a blurred copy of itself or a plain color.
pub fn fit(job: &Job, behind: &str) -> Result<()> {
    let (w, h) = job.size;
    // Later steps need YUV. Convert RGB here, where the matrix is chosen.
    let yuv = if job.info.rgb { ",format=yuv444p" } else { "" };
    let square = format!("scale=w=trunc(iw*sar/2)*2:h=ih:flags=bicubic{},setsar=1{yuv}", levels(job.info));
    let inside = format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=bicubic");
    let graph = if behind == "blur" {
        let (sw, sh) = (w / 16 * 2, h / 16 * 2);
        format!("{square},split[a][b];[a]scale={sw}:{sh}:force_original_aspect_ratio=increase,crop={sw}:{sh},gblur=sigma=6,eq=brightness=-0.08,scale={w}:{h}:flags=bicubic,setsar=1[back];[b]{inside}[front];[back][front]overlay=(W-w)/2:(H-h)/2,{}", colors(job.info))
    } else {
        format!("{square},{inside},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color={},setsar=1,{}", behind.replace('#', "0x"), colors(job.info))
    };
    let threads = job.threads.to_string();
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-threads", &threads, "-filter_threads", &threads]);
    part(&mut c, job);
    c.args(["-filter_complex", &format!("[0:V:0]{graph}[v]"), "-map", "[v]", "-map", "0:a?"]);
    encoder(&mut c, job);
    let out = c.stdout(job.to.out()?).output().map_err(ff::missing)?;
    if !out.status.success() {
        return Err(tail(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(())
}
