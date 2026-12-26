//! Small made-up footage: a scene, a subject following a script, and speech-like sound.
//! Takes of one scene share the set, the script and the voice, and differ as real takes do.
#![allow(dead_code)]
use serde_json::{json, Value};
use std::{f32::consts::TAU, fs, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}};

pub struct Random(pub u64);
impl Random {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style { Walk, Talk, Empty, Slide }

pub const W: usize = 480;
pub const H: usize = 270;

#[derive(Clone, Copy)]
pub struct Take {
    pub scene: u64,
    pub take: u64,
    pub style: Style,
    pub seconds: f32,
    /// Performed to the same recorded song, so the sound is identical in each take.
    pub song: bool,
    /// How far each cue drifts between takes, in seconds.
    pub drift: f32,
}

/// Values at cues, eased between them.
fn follow(cues: &[(f32, f32)], t: f32) -> f32 {
    let i = cues.partition_point(|c| c.0 <= t);
    if i == 0 { return cues[0].1 }
    if i == cues.len() { return cues[i - 1].1 }
    let (a, b) = (cues[i - 1], cues[i]);
    let x = ((t - a.0) / (b.0 - a.0)).clamp(0., 1.);
    a.1 + (b.1 - a.1) * x * x * (3. - 2. * x)
}

pub fn samples(take: &Take) -> Vec<i16> {
    let mut script = Random(take.scene * 977 + 5);
    let mut own = Random(if take.song { take.scene } else { take.scene * 7919 + take.take * 104_729 + 1 });
    let n = (take.seconds * 24_000.) as usize;
    let mut out = vec![0f32; n];
    if take.style != Style::Empty {
        let (mut t, pitch) = (0.2, script.between(100., 200.));
        while t < take.seconds {
            let (long, first, second, gap) = (script.between(0.09, 0.26), script.between(300., 850.), script.between(900., 2600.), script.next());
            let begin = t + own.between(-1., 1.) * take.drift * 0.3;
            let (from, to) = ((begin.max(0.) * 24_000.) as usize, (((begin + long).max(0.)) * 24_000.) as usize);
            for (i, o) in out.iter_mut().enumerate().take(to).skip(from) {
                let s = i as f32 / 24_000.;
                let shape = ((s - begin) / long * std::f32::consts::PI).sin().max(0.);
                *o += shape * (0.10 * (TAU * pitch * s).sin() + 0.12 * (TAU * first * s).sin() + 0.06 * (TAU * second * s).sin());
            }
            t += long + if gap < 0.15 { script.between(0.3, 0.7) } else { 0.03 } + own.between(-0.2, 0.2) * take.drift * 0.3;
        }
    }
    out.iter().map(|v| ((v + own.between(-0.002, 0.002)) * 32767.) as i16).collect()
}

fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-y", "-threads", "2"]);
    c
}

pub fn wav(path: &Path, samples: &[i16]) {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut f = fs::File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + bytes.len() as u32).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0").unwrap();
    f.write_all(&24_000u32.to_le_bytes()).unwrap();
    f.write_all(&48_000u32.to_le_bytes()).unwrap();
    f.write_all(b"\x02\0\x10\0data").unwrap();
    f.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
    f.write_all(&bytes).unwrap();
}

/// Record a take: a high-quality H.264 file with sound.
pub fn record(path: &Path, take: &Take) {
    let sound = path.with_extension("fixture.wav");
    wav(&sound, &samples(take));
    let mut c = ffmpeg();
    c.args(["-f", "rawvideo", "-pix_fmt", "gray", "-s", &format!("{W}x{H}"), "-r", "30", "-i", "-", "-i"]).arg(&sound);
    c.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "14", "-pix_fmt", "yuv420p", "-threads", "2", "-c:a", "aac", "-b:a", "160k", "-shortest"]).arg(path);
    let mut child = c.stdin(Stdio::piped()).spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let mut set = Random(take.scene * 31 + 7);
    let blobs: Vec<[f32; 5]> = (0..9).map(|_| [set.between(0., W as f32), set.between(0., H as f32), set.between(20., 120.), set.between(20., 90.), set.between(-60., 60.)]).collect();
    let mut still = vec![0f32; W * H];
    for (i, p) in still.iter_mut().enumerate() {
        let (x, y) = ((i % W) as f32, (i / W) as f32);
        *p = 110. + 30. * y / H as f32;
        for b in &blobs { if (x - b[0]).abs() < b[2] && (y - b[1]).abs() < b[3] { *p += b[4] } }
    }
    let mut own = Random(take.scene * 6_700_417 + take.take * 65_537 + 3);
    let mut cues = |low: f32, high: f32, size: f32| {
        let mut t = 0.;
        let mut list = Vec::new();
        while t < take.seconds + 1. {
            let value = set.between(low, high);
            list.push((t + own.between(-1., 1.) * take.drift, value + own.between(-size, size)));
            t += set.between(0.8, 2.);
        }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        list
    };
    let (w, h) = (W as f32, H as f32);
    let walk = take.style == Style::Walk;
    let (bx, by) = if walk { (cues(w * 0.15, w * 0.85, 12.), cues(h * 0.5, h * 0.6, 4.)) } else { (cues(w * 0.49, w * 0.51, 2.), cues(h * 0.55, h * 0.56, 1.)) };
    let (ax, ay) = if walk { (cues(-70., 70., 8.), cues(-60., 40., 8.)) } else { (cues(40., 75., 6.), cues(0., 70., 8.)) };
    let mut grain = Random(take.scene * 13 + take.take * 1_000_003 + 11);
    let noise: Vec<f32> = (0..W * H + 9973).map(|_| grain.between(-4., 4.)).collect();
    let mut frame = vec![0u8; W * H];
    for f in 0..(take.seconds * 30.) as usize {
        let t = f as f32 / 30.;
        let (x0, y0) = (follow(&bx, t), follow(&by, t));
        let (hx, hy) = (x0 + follow(&ax, t), y0 + follow(&ay, t) - 20.);
        let shift = (grain.next() * 9973.) as usize;
        for (i, p) in frame.iter_mut().enumerate() {
            let (x, y) = ((i % W) as f32, (i / W) as f32);
            let mut v = still[i];
            if matches!(take.style, Style::Walk | Style::Talk) {
                let inside = |cx: f32, cy: f32, rx: f32, ry: f32| ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) < 1.;
                if inside(x0, y0 + 50., 45., 75.) { v = 60. }
                if inside(x0, y0 - 45., 24., 30.) { v = 190. }
                if inside(hx, hy, 16., 16.) { v = 200. }
            }
            if take.style != Style::Slide { v += noise[i + shift] }
            *p = v.clamp(0., 255.) as u8;
        }
        pipe.write_all(&frame).unwrap();
    }
    drop(pipe);
    assert!(child.wait().unwrap().success());
    fs::remove_file(sound).unwrap();
}

/// Make another version of a file with ordinary FFmpeg options.
pub fn convert(from: &Path, to: &Path, options: &str) {
    let mut c = ffmpeg();
    c.arg("-i").arg(from).args(options.split_whitespace()).args(["-threads", "2"]).arg(to);
    assert!(c.status().unwrap().success(), "{options}");
}

/// The everyday ways a clip ends up in a library twice.
pub const COPIES: &[(&str, &str)] = &[
    ("upload.mp4", "-c:v libx264 -preset veryfast -crf 28 -c:a aac -b:a 96k"),
    ("tiny.mp4", "-c:v libx264 -preset veryfast -crf 38 -c:a aac -b:a 48k"),
    ("proxy.mp4", "-vf scale=160:90 -c:v libx264 -preset veryfast -crf 26 -c:a aac -b:a 64k"),
    ("hevc.mp4", "-vf scale=320:180 -c:v libx265 -x265-params log-level=error:pools=2 -preset ultrafast -crf 30 -c:a libmp3lame -b:a 96k"),
    ("old.avi", "-c:v mpeg4 -q:v 8 -c:a libmp3lame -b:a 96k"),
    ("trim.mp4", "-ss 0.63 -t 10.2 -c:v libx264 -preset veryfast -crf 26 -c:a aac -b:a 96k"),
    ("cinema.mov", "-r 24 -c:v libx264 -preset veryfast -crf 24 -c:a pcm_s16le"),
    ("bright.mp4", "-vf eq=brightness=0.06:contrast=1.15 -c:v libx264 -preset veryfast -crf 26 -c:a aac -af volume=0.5"),
    ("silent.mp4", "-an -c:v libx264 -preset veryfast -crf 26"),
];

pub const MORE_COPIES: &[(&str, &str)] = &[
    ("web.webm", "-c:v libvpx -deadline realtime -cpu-used 8 -b:v 300k -c:a libopus -b:a 48k"),
    ("smooth.mp4", "-r 60 -c:v libx264 -preset veryfast -crf 26 -c:a aac"),
    ("tail.mp4", "-ss 1.21 -t 9.4 -vf scale=640:360 -c:v libx264 -preset veryfast -crf 30 -c:a aac"),
    ("wide.mp4", "-color_range pc -vf scale=out_range=full -c:v libx264 -preset veryfast -crf 24 -an"),
];

/// Pairs that move the same way and differ only in what a viewer would read or see.
pub const ALIKE: &[(&str, &str, &str)] = &[
    ("score", "color=0x103020:s=1280x720:r=30:d=8,BAR,TEXT=text='Home 2  Away 1':fontsize=48:x=60:y=40", "color=0x103020:s=1280x720:r=30:d=8,BAR,TEXT=text='Home 3  Away 1':fontsize=48:x=60:y=40"),
    ("name", "color=0x203050:s=1280x720:r=30:d=8,BAR,TEXT=text='Priya Shah':fontsize=56:x=(w-tw)/2:y=600", "color=0x203050:s=1280x720:r=30:d=8,BAR,TEXT=text='Jonas Berg':fontsize=56:x=(w-tw)/2:y=600"),
    ("card", "color=0x402040:s=1280x720:r=30:d=8,BAR,TEXT=text='Part one':fontsize=80:x=(w-tw)/2:y=560", "color=0x402040:s=1280x720:r=30:d=8,BAR,TEXT=text='Part two':fontsize=80:x=(w-tw)/2:y=560"),
    ("menu", "color=0x606060:s=1280x720:r=30:d=8,BAR,TEXT=text='Rent  940':fontsize=28:x=300+200*sin(t):y=560", "color=0x606060:s=1280x720:r=30:d=8,BAR,TEXT=text='Food  215':fontsize=28:x=300+200*sin(t):y=560"),
    ("tint", "color=0xb03030:s=1280x720:r=30:d=8,BAR", "color=0x3058c0:s=1280x720:r=30:d=8,BAR"),
];

/// Draw one of those: a bright bar sweeping over a flat background, with text.
pub fn graphic(path: &Path, source: &str) {
    let source = source.replace("BAR", "geq=lum='if(lt(abs(X-W/2-W*0.45*sin(T*1.3)),90)*lt(Y,500),210,lum(X,Y))':cb='cb(X,Y)':cr='cr(X,Y)'")
        .replace("TEXT=", "drawtext=fontfile='C\\:/Windows/Fonts/arial.ttf':fontcolor=white:");
    let mut c = ffmpeg();
    c.args(["-f", "lavfi", "-i", &source, "-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-pix_fmt", "yuv420p", "-threads", "2"]).arg(path);
    assert!(c.status().unwrap().success(), "{source}");
}

/// Width and height, asked of ffprobe.
pub fn size(path: &Path) -> (i64, i64) {
    let out = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0"]).arg(path).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let (w, h) = text.trim().trim_end_matches(',').split_once(',').unwrap();
    (w.parse().unwrap(), h.trim_end_matches(',').parse().unwrap())
}

pub fn settings(library: &Path, more: Value) -> Value {
    let mut v = json!({"library": library});
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    v
}

/// Run a job as the app does, in a fresh folder each time.
pub struct Bench {
    pub root: PathBuf,
    count: usize,
    _keep: tempfile::TempDir,
}
impl Bench {
    pub fn new() -> Self {
        let keep = tempfile::tempdir().unwrap();
        let root = keep.path().canonicalize().unwrap();
        let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        fs::create_dir(root.join("media")).unwrap();
        Bench { root, count: 0, _keep: keep }
    }
    pub fn media(&self) -> PathBuf { self.root.join("media") }
    pub fn library(&self) -> PathBuf { self.root.join("shared").join("clips.lclib") }
    pub fn job(&mut self, preset: &str, more: Value) -> Result<Value, String> {
        self.count += 1;
        let out = self.root.join("jobs").join(self.count.to_string());
        media_core::run(media_library::JOBS, preset, &out, &settings(&self.library(), more))
    }
    pub fn scan(&mut self) -> Value {
        let folder = self.media();
        self.job("library-scan", json!({"folders": [folder], "threads": 2})).unwrap()
    }
    pub fn find(&mut self, query: Value) -> Vec<String> {
        let r = self.job("library-query", json!({"query": query})).unwrap();
        assert_eq!(r["total"], r["clips"].as_array().unwrap().len());
        r["clips"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_owned()).collect()
    }
}
