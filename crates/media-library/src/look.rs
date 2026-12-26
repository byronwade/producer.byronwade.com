//! A closer look at two clips whose movement or sound already matches. Fingerprints are too
//! coarse to read a title, so this lines up real pictures from both and compares them piece by piece.
use crate::{ff, Result};
use std::{fs, io::Read, path::{Path, PathBuf}, process::{Command, Stdio}, sync::atomic::{AtomicUsize, Ordering::Relaxed}};

const RATE: f64 = 30.;
/// Pictures are compared at this width, or that of the smaller clip.
pub const WIDTH: i64 = 320;
/// Pictures taken from the second clip around each moment, since copies can sit a frame apart.
const AROUND: usize = 7;
/// And from the first, since one that was slowed to fewer frames may lack the exact moment.
const OWN: usize = 3;

pub struct Clip<'a> {
    pub path: &'a Path,
    pub width: i64,
    pub height: i64,
}

/// `count` pictures from each moment, each put through `shape` and `size` bytes long.
struct Wanted<'a> {
    path: &'a Path,
    times: Vec<f64>,
    count: usize,
    shape: String,
    size: usize,
}
impl Wanted<'_> {
    /// Some files cannot be entered exactly, so one that is needed almost from its start is read from there.
    fn start(&self) -> f64 {
        if self.times[0] < 5. { 0. } else { self.times[0] }
    }
    fn span(&self) -> f64 {
        self.times[self.times.len() - 1] - self.start()
    }
    fn bytes(&self) -> usize {
        self.times.len() * self.count * self.size
    }
    /// Add the inputs, and return the graph that makes `[v<name>]` from them.
    fn plan(&self, c: &mut Command, inputs: &mut usize, name: usize) -> String {
        let (start, times, count) = (self.start(), &self.times, self.count);
        let form = format!("{},tpad=stop=-1:stop_mode=clone", self.shape);
        if self.span() < STRAIGHT {
            // Reading straight through is quicker than jumping to moments this close together.
            c.args(["-threads", "2", "-ss", &format!("{start:.4}"), "-t", &format!("{:.4}", self.span() + 1.)]);
            ff::input(c, self.path);
            *inputs += 1;
            let pick: Vec<String> = times.iter().map(|t| ((t - start).max(0.) * RATE).round() as usize).map(|n| format!("between(n,{n},{})", n + count - 1)).collect();
            return format!("[{}:V:0]fps={RATE}:start_time=0,select='{}',{form},trim=end_frame={},setpts=N[v{name}]", *inputs - 1, pick.join("+"), times.len() * count);
        }
        let (mut graph, mut joined) = (String::new(), String::new());
        for t in times {
            c.args(["-threads", "2", "-ss", &format!("{:.4}", t.max(0.)), "-t", "1"]);
            ff::input(c, self.path);
            graph += &format!("[{inputs}:V:0]fps={RATE}:start_time=0,trim=end_frame={count},{form},trim=end_frame={count},setpts=N[p{inputs}];");
            joined += &format!("[p{inputs}]");
            *inputs += 1;
        }
        format!("{graph}{joined}concat=n={}[v{name}]", times.len())
    }
}

/// Seconds that are read straight through.
const STRAIGHT: f64 = 60.;

fn ffmpeg() -> Command {
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-nostdin"]);
    c
}
fn output(c: &mut Command, name: usize) -> &mut Command {
    c.args(["-map", &format!("[v{name}]"), "-fps_mode", "passthrough", "-f", "rawvideo"])
}

fn pictures(wanted: &Wanted) -> Result<Vec<u8>> {
    let mut c = ffmpeg();
    let graph = wanted.plan(&mut c, &mut 0, 0);
    output(c.args(["-filter_complex", &graph]), 0).arg("-");
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let mut out = vec![0; wanted.bytes()];
    let full = child.stdout.take().unwrap().read_exact(&mut out).is_ok();
    let _ = child.kill();
    let _ = child.wait();
    if full { Ok(out) } else { Err("Studio could not look at these pictures.".into()) }
}

/// Detail that may be lost at one moment, and in the average, before two clips differ. The `closer_look`
/// test prints real copies next to clips with other words: the worst copies lose 0.34 and 0.20.
const MOMENT: f32 = 0.5;
const FIXED: f32 = 0.35;

/// How far two pictures are apart where they differ most.
#[derive(Clone, Copy, Debug)]
pub struct Gap {
    /// Least likeness of any part with detail in it, 0 to 1.
    pub detail: f32,
    /// Most difference in brightness and in color of any part.
    pub light: f32,
    pub color: f32,
}
impl Gap {
    fn size(&self, detail: f32) -> f32 {
        ((1. - self.detail) / detail).max(self.light / 30.).max(self.color / 20.)
    }
}

fn gap<T: Copy + Into<f32>>(a: &[T], b: &[T], (w, h): (usize, usize), block: usize) -> Gap {
    let n = w * h;
    let mean = |v: &[T]| v.iter().map(|x| (*x).into()).sum::<f32>() / n as f32;
    let (ma, mb) = (mean(&a[..n]), mean(&b[..n]));
    let (mut ab, mut bb) = (0f32, 0f32);
    for (x, y) in a[..n].iter().zip(&b[..n]) {
        let (x, y) = ((*x).into() - ma, (*y).into() - mb);
        ab += x * y;
        bb += y * y;
    }
    // Copies are often a little brighter or have more contrast, all over.
    let gain = if bb > 0. { (ab / bb).clamp(0.7, 1.4) } else { 1. };
    let mut gap = Gap { detail: 1., light: (ma - mb).abs() / 2., color: 0. };
    // Half-overlapping blocks, so nothing hides on an edge.
    for top in (0..=h - block).step_by(block / 2) {
        for left in (0..=w - block).step_by(block / 2) {
            let (mut s, mut p) = ([0f32; 6], [0f32; 3]);
            for y in top..top + block {
                for i in y * w + left..y * w + left + block {
                    let (u, v) = (a[i].into() - ma, (b[i].into() - mb) * gain);
                    s[0] += u;
                    s[1] += v;
                    p[0] += u * v;
                    p[1] += u * u;
                    p[2] += v * v;
                    for k in 1..3 { s[k + 1] += a[k * n + i].into() - b[k * n + i].into() }
                }
            }
            let m = (block * block) as f32;
            let (cov, va, vb) = (p[0] / m - s[0] * s[1] / m / m, p[1] / m - s[0] * s[0] / m / m, p[2] / m - s[1] * s[1] / m / m);
            // Weak texture is grain, which copies lose. The constant fades it out instead of cutting at a line.
            gap.detail = gap.detail.min((cov + 40.) / ((va.max(0.) * vb.max(0.)).sqrt().max((va + vb) / 4.) + 40.));
            gap.light = gap.light.max((s[0] - s[1]).abs() / m);
            gap.color = gap.color.max((s[2].abs().max(s[3].abs())) / m);
        }
    }
    gap
}

pub struct Seen {
    /// The gap at each moment, in seconds of the first clip.
    pub moments: Vec<(f64, Gap)>,
    /// The gap once all moments are averaged. Coding noise fades there, so small fixed things such as one digit stand out.
    pub fixed: Gap,
}

impl Seen {
    /// The first moment that differs, or `None` inside when only the average does.
    pub fn difference(&self) -> Option<Option<f64>> {
        let moment = self.moments.iter().find(|m| m.1.size(MOMENT) > 1.).map(|m| Some(m.0));
        moment.or((self.fixed.size(FIXED) > 1.).then_some(None))
    }
    /// The moment that differs most, and how much: 1 is where two clips stop matching.
    pub fn worst(&self) -> Option<(f64, f64)> {
        self.moments.iter().map(|m| (m.0, m.1.size(MOMENT) as f64)).max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

/// Two clips to compare. `offset` is where the first clip's start falls in the second, and `seconds` is what they share.
pub struct Pair<'a> {
    pub a: Clip<'a>,
    pub b: Clip<'a>,
    pub offset: f64,
    pub seconds: f64,
}

impl Pair<'_> {
    /// Up to sixteen moments spread over the shared time.
    fn times(&self) -> Vec<f64> {
        let (from, count) = ((-self.offset).max(0.), (self.seconds / 1.5).clamp(3., 16.) as usize);
        (0..count).map(|i| from + 0.2 + (self.seconds - 0.6).max(0.1) * i as f64 / (count - 1) as f64).collect()
    }
    fn size(&self) -> (usize, usize) {
        let w = WIDTH.min(self.a.width).min(self.b.width).max(32) as usize / 2 * 2;
        (w, ((w as i64 * self.a.height / self.a.width.max(1)) as usize).clamp(32, 640) / 2 * 2)
    }
    fn wanted(&self) -> [Wanted<'_>; 2] {
        let (w, h) = self.size();
        [(self.a.path, 0., OWN), (self.b.path, self.offset, AROUND)].map(|(path, offset, count)| Wanted {
            path, count, size: w * h * 3,
            times: self.times().iter().map(|t| t + offset - (count / 2) as f64 / RATE).collect(),
            // Separate brightness and color planes.
            shape: format!("scale={w}:{h}:flags=area,format=yuv444p"),
        })
    }
    fn judge(&self, first: &[u8], second: &[u8]) -> Seen {
        let ((w, h), times) = (self.size(), self.times());
        let one = w * h * 3;
        let (mut sums, mut moments) = ([vec![0f32; one], vec![0f32; one]], Vec::new());
        for (t, (x, y)) in times.iter().zip(first.chunks(one * OWN).zip(second.chunks(one * AROUND))) {
            let pairs = x.chunks(one).flat_map(|p| y.chunks(one).map(move |q| (gap(p, q, (w, h), 16), p, q)));
            let (gap, p, q) = pairs.min_by(|p, q| p.0.size(MOMENT).total_cmp(&q.0.size(MOMENT))).unwrap();
            for (sum, picture) in sums.iter_mut().zip([p, q]) {
                for (s, v) in sum.iter_mut().zip(picture) { *s += *v as f32 / times.len() as f32 }
            }
            moments.push((*t, gap));
        }
        Seen { moments, fixed: gap(&sums[0], &sums[1], (w, h), 8) }
    }
}

pub fn compare(pair: &Pair) -> Result<Seen> {
    let [a, b] = pair.wanted();
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| pictures(&a));
        let second = pictures(&b);
        (first.join().unwrap(), second)
    });
    Ok(pair.judge(&first?, &second?))
}

/// Compare several pairs with one run of FFmpeg, since starting it can take longer than reading short clips.
/// A pair that this run cannot read, or that is long, is compared alone. `folder` holds the pictures for a moment.
pub fn compare_all(pairs: &[Pair], folder: &Path) -> Vec<Result<Seen>> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let (mut c, mut graphs, mut inputs, mut files) = (ffmpeg(), Vec::new(), 0, Vec::new());
    for pair in pairs {
        let wanted = pair.wanted();
        files.push(wanted.iter().all(|w| w.span() < STRAIGHT).then(|| wanted.map(|w| {
            graphs.push(w.plan(&mut c, &mut inputs, graphs.len()));
            (folder.join(format!("look-{}.raw", COUNT.fetch_add(1, Relaxed))), w.bytes())
        })));
    }
    if !graphs.is_empty() {
        c.args(["-filter_complex", &graphs.join(";")]);
        for (i, (file, _)) in files.iter().flatten().flatten().enumerate() { output(&mut c, i).arg(file); }
        // What went wrong shows in the files, and those pairs are read again.
        let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let read = |(file, bytes): &(PathBuf, usize)| {
        let data = fs::read(file).ok().filter(|d| d.len() == *bytes);
        let _ = fs::remove_file(file);
        data
    };
    pairs.iter().zip(&files).map(|(pair, files)| match files.as_ref().map(|[a, b]| (read(a), read(b))) {
        Some((Some(a), Some(b))) => Ok(pair.judge(&a, &b)),
        _ => compare(pair),
    }).collect()
}
