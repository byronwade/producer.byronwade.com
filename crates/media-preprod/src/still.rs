//! One shot of an animatic: a still or a plain labeled frame, held or gently moved.
use crate::{ff, motion, motion::View, Result};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

pub const MOVES: [&str; 7] = ["none", "push_in", "pull_out", "pan_left", "pan_right", "tilt_up", "tilt_down"];

#[derive(Clone, Copy, PartialEq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    /// Frames per second as a fraction.
    pub rate: (u32, u32),
    pub crf: u32,
}

impl Format {
    pub fn fps(&self) -> f64 {
        self.rate.0 as f64 / self.rate.1 as f64
    }

    pub fn timescale(&self) -> u32 {
        self.rate.0 * if self.rate.0 < 1000 { 1000 } else { 1 }
    }
}

pub struct Shot {
    pub frames: u64,
    /// The picture and the hash of its bytes, or nothing for a labeled frame.
    pub image: Option<(PathBuf, String)>,
    pub label: Option<String>,
    pub about: Option<String>,
    /// Captions as first frame, last frame and words.
    pub captions: Vec<(u64, u64, String)>,
    pub fill: bool,
    pub motion: &'static str,
    pub amount: f64,
    pub focus: (f64, f64),
}

pub fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn clock(seconds: f64) -> String {
    let c = (seconds * 100.).round() as u64;
    format!("{}:{:02}:{:02}.{:02}", c / 360_000, c / 6000 % 60, c / 100 % 60, c % 100)
}

/// Words a creator typed must never act as subtitle commands.
fn plain(text: &str) -> String {
    text.replace('\\', "\\\u{2060}").replace('{', "\\{").replace('}', "\\}").replace("\r\n", "\n").replace(['\n', '\r'], "\\N")
}

impl Shot {
    /// Every word on the picture, laid out and wrapped by the subtitle renderer.
    fn words(&self, f: &Format) -> Option<String> {
        if self.label.is_none() && self.about.is_none() && self.captions.is_empty() {
            return None;
        }
        let unit = f.width.min(f.height) as f64;
        let side = (f.width as f64 * 0.08).round();
        let style = |name: &str, size: f64, color: &str, bold: i32, edge: f64, align: i32, margin: f64| {
            format!("Style: {name},Segoe UI,{:.0},&H00{color},&H00{color},&H00101010,&H80000000,{bold},0,0,0,100,100,0,0,1,{:.1},0,{align},{side},{side},{:.0},1\n",
                unit * size, unit * edge, unit * margin)
        };
        let mut s = format!("[Script Info]\nScriptType: v4.00+\nPlayResX: {}\nPlayResY: {}\nWrapStyle: 0\nScaledBorderAndShadow: yes\nYCbCr Matrix: TV.709\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            f.width, f.height);
        s += &style("Caption", 0.058, "FFFFFF", 0, 0.004, 2, 0.06);
        s += &style("Corner", 0.042, "FFFFFF", 0, 0.003, 7, 0.035);
        s += &style("Card", 0.095, "F2F2F2", -1, 0., 5, 0.);
        s += "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        let all = clock(self.frames as f64 / f.fps() + 1.);
        let label = self.label.as_deref().map(plain).unwrap_or_default();
        if self.image.is_some() {
            if !label.is_empty() {
                let _ = writeln!(s, "Dialogue: 0,0:00:00.00,{all},Corner,,0,0,0,,{label}");
            }
        } else {
            let about = self.about.as_deref().map(|a| format!("\\N{{\\fs{:.0}\\b0\\c&HACACAC&}}{}", unit * 0.05, plain(a))).unwrap_or_default();
            let _ = writeln!(s, "Dialogue: 0,0:00:00.00,{all},Card,,0,0,0,,{label}{about}");
        }
        for (from, to, words) in &self.captions {
            // Half a frame early, so rounding to hundredths cannot lose a frame.
            let at = |n: u64| clock(((n as f64 - 0.5) / f.fps()).max(0.));
            let end = if *to >= self.frames { all.clone() } else { at(*to) };
            let _ = writeln!(s, "Dialogue: 1,{},{end},Caption,,0,0,0,,{}", at(*from), plain(words));
        }
        Some(s)
    }

    /// Two shots with the same key look exactly the same, so one can stand in for the other.
    pub fn key(&self, f: &Format) -> String {
        let picture = self.image.as_ref().map_or("", |i| i.1.as_str());
        let text = format!("animatic 2|{}x{}|{:?}|{}|{}|{picture}|{}|{}|{:.4}|{:?}|{}", f.width, f.height, f.rate, f.crf, self.frames,
            self.fill, self.motion, self.amount, self.focus, self.words(f).unwrap_or_default());
        hex(text.as_bytes())[..24].to_string()
    }

    fn view(&self, frame: u64) -> View {
        let p = frame as f64 / (self.frames - 1).max(1) as f64;
        let near = 1. / (1. + self.amount);
        let at = |size: f64, x: f64, y: f64| View { x: (1. - size) * x, y: (1. - size) * y, size };
        match self.motion {
            "push_in" => at(1. / (1. + self.amount * p), self.focus.0, self.focus.1),
            "pull_out" => at(1. / (1. + self.amount * (1. - p)), self.focus.0, self.focus.1),
            "pan_left" => at(near, 1. - p, 0.5),
            "pan_right" => at(near, p, 0.5),
            "tilt_up" => at(near, 0.5, 1. - p),
            "tilt_down" => at(near, 0.5, p),
            _ => at(1., 0., 0.),
        }
    }

    /// Render into `folder`, which is also where FFmpeg runs. Short relative names avoid every quoting trap.
    pub fn render(&self, f: &Format, folder: &Path, key: &str) -> Result<()> {
        let bytes = match &self.image {
            None => Vec::new(),
            Some((path, hash)) => std::fs::read(path).ok().filter(|b| hex(b) == *hash).ok_or("The picture changed or went missing during the work. Try again.")?,
        };
        let still = format!("{key}.{}", kind(&bytes));
        let words = format!("{key}.ass");
        let (w, h, rate) = (f.width, f.height, format!("{}/{}", f.rate.0, f.rate.1));
        let save = |name: &str, data: &[u8]| std::fs::write(folder.join(name), data).map_err(|e| format!("Cannot write to the job folder: {e}"));
        let mut graph = format!("color=c=0x1a1a1a:s={w}x{h}:r={rate}:d=1,format=gbrp,trim=end_frame=1");
        if self.image.is_some() {
            save(&still, &bytes)?;
            // A picture thousands of times wider than it is tall would shrink to nothing, or fill the frame at an impossible size.
            let fit = if self.fill {
                format!("crop=w='if(gt(iw*{h},8*ih*{w}),ceil(ih*{w}/{h}),iw)':h='if(gt(ih*{w},8*iw*{h}),ceil(iw*{h}/{w}),ih)':exact=1,scale={w}:{h}:force_original_aspect_ratio=increase")
            } else {
                format!("scale=w='max(1,min({w},round({h}*iw/ih)))':h='max(1,min({h},round({w}*ih/iw)))'")
            };
            graph = format!("[0:v]trim=end_frame=1,{fit}:flags=lanczos,format=rgba,setpts=0[i];{graph}[b];[b][i]overlay=(W-w)/2:(H-h)/2:format=gbrp:eof_action=repeat,trim=end_frame=1");
        }
        graph += ",scale=out_color_matrix=bt709:out_range=tv,format=yuv420p";
        let tags = "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv";
        let mut text = String::new();
        if let Some(t) = self.words(f) {
            save(&words, t.as_bytes())?;
            text = format!(",ass={words}");
        }
        let start = || {
            let mut c = ff::command("ffmpeg");
            c.current_dir(folder).args(["-v", "error", "-n", "-threads", "2", "-filter_complex_threads", "2"]);
            c
        };
        let encode = |c: &mut Command| {
            c.args(["-an", "-frames:v", &self.frames.to_string(), "-c:v", "libx264", "-preset", "veryfast", "-crf", &f.crf.to_string()]);
            // Every piece shares one set of stream headers, so pieces can be joined without encoding again.
            c.args(["-bf", "0", "-threads", "2", "-x264-params", "stitchable=1", "-g", &(f.fps() * 2.).round().to_string()]);
            c.args(["-video_track_timescale", &f.timescale().to_string()]).arg(format!("{key}.mp4"));
        };
        let input = |c: &mut Command| {
            if self.image.is_some() {
                ff::input(c, still.as_ref());
            }
        };
        let result = if self.motion == "none" {
            let mut c = start();
            input(&mut c);
            c.args(["-filter_complex", &format!("{graph},{tags},loop=-1:1:0,setpts=N/({rate})/TB,fps={rate}{text}")]);
            encode(&mut c);
            finish(c.stderr(Stdio::piped()).spawn().map_err(ff::missing)?).map(|_| ())
        } else {
            let mut c = start();
            input(&mut c);
            c.args(["-filter_complex", &graph, "-frames:v", "1", "-f", "rawvideo", "-"]).stdout(Stdio::piped());
            finish(c.stderr(Stdio::piped()).spawn().map_err(ff::missing)?).and_then(|picture| {
                if picture.len() != (w * h * 3 / 2) as usize {
                    return Err("The picture could not be read".into());
                }
                let mut c = start();
                c.args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-video_size", &format!("{w}x{h}"), "-framerate", &rate, "-i", "pipe:0"]);
                c.args(["-filter_complex", &format!("[0:v]{tags}{text}")]);
                encode(&mut c);
                let mut child = c.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(ff::missing)?;
                let mut pipe = child.stdin.take().unwrap();
                let mut out = Vec::with_capacity(picture.len());
                for n in 0..self.frames {
                    motion::frame(&picture, w as usize, h as usize, self.view(n), &mut out);
                    if pipe.write_all(&out).is_err() {
                        break; // FFmpeg stopped, and its own message says why.
                    }
                }
                drop(pipe);
                finish(child).map(|_| ())
            })
        };
        for extra in [still, words] {
            let _ = std::fs::remove_file(folder.join(extra));
        }
        result
    }
}

fn finish(child: Child) -> Result<Vec<u8>> {
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let log = String::from_utf8_lossy(&out.stderr);
    Err(format!("FFmpeg failed: {}", log.lines().rev().take(3).collect::<Vec<_>>().join(" ")))
}

/// Trust what the file is, not what it is called.
fn kind(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, ..] => "jpg",
        [b'G', b'I', b'F', ..] => "gif",
        [b'B', b'M', ..] => "bmp",
        [b'I', b'I', ..] | [b'M', b'M', ..] => "tif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "webp",
        _ => "bin",
    }
}
