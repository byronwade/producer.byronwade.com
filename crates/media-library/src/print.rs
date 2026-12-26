//! Fingerprints: how a small picture and a few sound bands change over time.
//!
//! A still frame cannot tell two takes apart, since both show the same room. What
//! differs is the movement and the speech, so everything here compares change over
//! time with the unchanging part taken out.
use crate::{ff, Result};
use std::{f32::consts::PI, fs, io::Read, path::Path, process::{Command, Stdio}, sync::{atomic::{AtomicUsize, Ordering::Relaxed}, OnceLock}};

/// Raise this when fingerprints, or what a closer look checks, change. Stored ones are then made again.
pub const VERSION: i64 = 4;
pub const CELLS: usize = 64;
const BANDS: usize = 12;
const WINDOW: f64 = 4.; // seconds judged at a time
pub const TABLES: usize = 8;
const BITS: usize = 20;
const LANDMARKS: usize = 48;
const CLOCK: usize = 12;

/// One row of `width` values per step, each with its average over the clip removed.
#[derive(Clone, Copy)]
pub struct Track<'a> {
    pub rate: f64,
    pub width: usize,
    /// Average change below this is camera or compression noise, not evidence.
    pub floor: f64,
    /// Average likeness that makes two clips the same, and the least any one part may have.
    pub same: f64,
    pub least: f64,
    pub data: &'a [i8],
}
/// Picture values are quarter brightness levels, sound values half decibels.
pub fn picture(data: &[i8]) -> Track<'_> {
    Track { rate: 4., width: CELLS, floor: 1.6, same: 0.965, least: 0.92, data }
}
pub fn sound(data: &[i8]) -> Track<'_> {
    Track { rate: 16., width: BANDS, floor: 6., same: 0.98, least: 0.94, data }
}

/// How long the stored values play, from their number of bytes.
pub fn seconds(picture_bytes: i64, sound_bytes: i64) -> f64 {
    let long = |bytes: i64, t: Track| bytes as f64 / t.width as f64 / t.rate;
    long(picture_bytes, picture(&[])).max(long(sound_bytes, sound(&[])))
}

pub struct Print {
    pub still: Vec<u8>,
    pub picture: Vec<i8>,
    pub sound: Vec<i8>,
}

/// Hand raw data to `each` in blocks, without holding all of it in memory.
fn blocks(from: impl Read, block: usize, mut each: impl FnMut(&[u8])) {
    let mut from = std::io::BufReader::with_capacity(1 << 16, from);
    let mut buffer = vec![0; block];
    while from.read_exact(&mut buffer).is_ok() { each(&buffer) }
}

fn stream(mut c: Command, block: usize, each: impl FnMut(&[u8])) -> Result<()> {
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    blocks(child.stdout.take().unwrap(), block, each);
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    if ok { Ok(()) } else { Err("Studio could not play this file all the way through.".into()) }
}

fn decoder(file: &Path) -> Command {
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-threads", "2"]);
    ff::input(&mut c, file);
    c
}

/// Take each column's average out and keep what is left in one byte.
fn centre(rows: &[f32], width: usize, scale: f32) -> (Vec<f32>, Vec<i8>) {
    let n = (rows.len() / width).max(1) as f32;
    let mut mean = vec![0f32; width];
    for row in rows.chunks_exact(width) {
        for (m, v) in mean.iter_mut().zip(row) { *m += v / n }
    }
    let data = rows.iter().enumerate().map(|(i, v)| ((v - mean[i % width]) * scale).round().clamp(-127., 127.) as i8).collect();
    (mean, data)
}

/// Averaging four frames a step keeps frame rate changes and trims between steps from mattering much.
fn picture_options(c: &mut Command, input: usize) -> &mut Command {
    c.args(["-map", &format!("{input}:V:0"), "-vf", "fps=16:start_time=0,scale=16:16:flags=area,format=gray", "-f", "rawvideo"])
}

struct Eye {
    rows: Vec<f32>,
    row: [f32; CELLS],
    count: usize,
}
impl Eye {
    fn new() -> Self {
        Eye { rows: Vec::new(), row: [0.; CELLS], count: 0 }
    }
    fn see(&mut self, frame: &[u8]) {
        for (i, v) in frame.iter().enumerate() { self.row[i / 32 * 8 + i % 16 / 2] += *v as f32 / 16. }
        self.count += 1;
        if self.count == 4 {
            self.rows.extend(self.row);
            (self.row, self.count) = ([0.; CELLS], 0);
        }
    }
    fn done(self) -> Result<(Vec<u8>, Vec<i8>)> {
        let (mut rows, count) = (self.rows, self.count);
        if count >= 2 || rows.is_empty() && count > 0 {
            rows.extend(self.row.map(|v| v * 4. / count as f32));
        }
        if rows.is_empty() { return Err("This video has no pictures Studio can read.".into()) }
        let (mean, data) = centre(&rows, CELLS, 4.);
        Ok((mean.iter().map(|v| v.round() as u8).collect(), data))
    }
}

fn read_picture(file: &Path) -> Result<(Vec<u8>, Vec<i8>)> {
    let (mut c, mut eye) = (decoder(file), Eye::new());
    picture_options(&mut c, 0).arg("-");
    stream(c, FRAME, |frame| eye.see(frame))?;
    eye.done()
}

const FRAME: usize = 256;
const N: usize = 2048;
/// Decibels. A band below this has too little in it to compare.
const SILENT: f32 = -75.;
/// A sample above this can be heard, or could be if it were turned up: -80 decibels. Noise added to hide rounding in 16-bit sound stays below.
const QUIET: f32 = 1e-4;

/// Power spectrum by a plain radix-2 transform.
fn spectrum(samples: &[f32], out: &mut [f32]) {
    static TURNS: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    let turns = TURNS.get_or_init(|| (0..N / 2).map(|i| (-2. * PI * i as f32 / N as f32).sin_cos()).map(|(s, c)| (c, s)).collect());
    let mut a: Vec<(f32, f32)> = (0..N).map(|i| {
        let j = i.reverse_bits() >> (usize::BITS - N.trailing_zeros());
        (samples[j] * (0.5 - 0.5 * (2. * PI * j as f32 / N as f32).cos()), 0.)
    }).collect();
    let mut size = 2;
    while size <= N {
        for block in a.chunks_exact_mut(size) {
            let (low, high) = block.split_at_mut(size / 2);
            for (k, (x, y)) in low.iter_mut().zip(high).enumerate() {
                let (c, s) = turns[k * (N / size)];
                let t = (y.0 * c - y.1 * s, y.0 * s + y.1 * c);
                *y = (x.0 - t.0, x.1 - t.1);
                *x = (x.0 + t.0, x.1 + t.1);
            }
        }
        size *= 2;
    }
    for (o, v) in out.iter_mut().zip(&a) { *o = v.0 * v.0 + v.1 * v.1 }
}

fn sound_options(c: &mut Command, input: usize, track: i64) -> &mut Command {
    c.args(["-map", &format!("{input}:a:{track}"), "-af", "aresample=8000:async=1:first_pts=0", "-ac", "1", "-f", "f32le"])
}

/// Whether any channel holds anything to hear. The fingerprint mixes channels, where left and right can cancel out,
/// and leaves out high tones, so it cannot tell. This reads every sample as it is, and stops at the first loud one.
fn audible(file: &Path, track: i64) -> Result<bool> {
    let mut c = decoder(file);
    c.args(["-map", &format!("0:a:{track}"), "-f", "f32le", "-"]);
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(ff::missing)?;
    let mut from = std::io::BufReader::with_capacity(1 << 16, child.stdout.take().unwrap());
    let (mut sample, mut loud) = ([0; 4], false);
    while !loud && from.read_exact(&mut sample).is_ok() { loud = f32::from_le_bytes(sample).abs() > QUIET }
    if loud { let _ = child.kill(); }
    let ended = child.wait().map_err(|e| e.to_string())?.success();
    if loud || ended { Ok(loud) } else { Err("Studio could not play this file all the way through.".into()) }
}

/// The average level of each band in decibels, and the change over time in one sound track.
/// The second is empty when the track is silent, and full of `UNCLEAR` when it has sound that cannot be compared.
type Heard = (Vec<f32>, Vec<i8>);

/// Real changes stop at -127.
const UNCLEAR: i8 = i8::MIN;
/// Whether a stored sound says only that there is one.
pub fn unclear(sound: &[i8]) -> bool {
    sound.first() == Some(&UNCLEAR)
}

fn read_sound(file: &Path, track: i64) -> Result<Heard> {
    let mut c = decoder(file);
    sound_options(&mut c, 0, track).arg("-");
    let mut ear = Ear::new();
    stream(c, HOP * 4, |b| ear.hear(b))?;
    ear.done(file, track)
}

const HOP: usize = 500; // a sixteenth of a second at 8 kHz

struct Ear {
    edges: Vec<usize>,
    held: Vec<f32>,
    power: Vec<f32>,
    rows: Vec<f32>,
}
impl Ear {
    fn new() -> Self {
        let edges = (0..=BANDS).map(|i| (150. * (3400f32 / 150.).powf(i as f32 / BANDS as f32) * N as f32 / 8000.).round() as usize).collect();
        Ear { edges, held: vec![0.; N], power: vec![0.; N / 2], rows: Vec::new() }
    }
    fn hear(&mut self, bytes: &[u8]) {
        self.held.copy_within(HOP.., 0);
        for (h, b) in self.held[N - HOP..].iter_mut().zip(bytes.chunks_exact(4)) { *h = f32::from_le_bytes(b.try_into().unwrap()) }
        spectrum(&self.held, &mut self.power);
        let power = &self.power;
        self.rows.extend(self.edges.windows(2).map(|e| 10. * (power[e[0]..e[1]].iter().sum::<f32>() / (N * N / 16) as f32 + 1e-12).log10()));
    }
    fn done(self, file: &Path, track: i64) -> Result<Heard> {
        let mut rows = self.rows;
        // A track too short to fill one step can still hold a click.
        if rows.is_empty() { rows = vec![-120.; BANDS] }
        let mut sorted = rows.clone();
        let place = sorted.len() * 95 / 100;
        let mut loud = *sorted.select_nth_unstable_by(place, f32::total_cmp).1;
        // One short word in a long silence is still sound.
        if loud < SILENT { loud = rows.iter().copied().fold(f32::MIN, f32::max) }
        if loud < SILENT {
            return Ok((vec![], if audible(file, track)? { vec![UNCLEAR; rows.len()] } else { vec![] }));
        }
        // Codecs throw away what is far below the loud parts, so it cannot be compared.
        for v in &mut rows { *v = v.max(loud - 40.) }
        Ok(centre(&rows, BANDS, 2.))
    }
}

/// Whether one sound track holds the same sound in both files, or `None` when there is sound that cannot be
/// compared. Where nothing changes, such as in a steady tone or hum, the tone itself is compared.
pub fn same_sound(a: &Path, b: &Path, track: i64, offset: f64) -> Result<Option<bool>> {
    let (a, b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| read_sound(a, track));
        let b = read_sound(b, track);
        (a.join().unwrap(), b)
    });
    let ((ma, a), (mb, b)) = (a?, b?);
    if a.is_empty() || b.is_empty() { return Ok(Some(a.is_empty() && b.is_empty())) }
    if unclear(&a) || unclear(&b) { return Ok(None) }
    Ok(Some(match beside(sound(&a), sound(&b), offset).verdict() {
        Verdict::Same => true,
        Verdict::Still => {
            let louder = ma.iter().zip(&mb).map(|(a, b)| a - b).sum::<f32>() / BANDS as f32;
            ma.iter().zip(&mb).all(|(a, b)| (a - b - louder).abs() < 12.)
        }
        _ => false,
    }))
}

/// A file to fingerprint, and which parts of it.
#[derive(Clone, Copy)]
pub struct Part<'a> {
    pub path: &'a Path,
    pub picture: bool,
    pub sound: bool,
}

/// Fingerprint several files in one run of FFmpeg, since starting it can take longer than reading a short file.
/// One file that cannot be read spoils the run, and then each is read alone. `folder` holds the raw data for a moment.
pub fn make(files: &[Part], folder: &Path) -> Vec<Result<Print>> {
    let alone = |f: &Part| {
        let (still, picture) = if f.picture { read_picture(f.path)? } else { Default::default() };
        let sound = if f.sound { read_sound(f.path, 0)?.1 } else { vec![] };
        Ok(Print { still, picture, sound })
    };
    if let [f] = files { if !(f.picture && f.sound) { return vec![alone(f)] } }
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let run = COUNT.fetch_add(1, Relaxed);
    let raw = |i: usize, what: &str| folder.join(format!("{what}-{run}-{i}.raw"));
    let mut c = ff::command("ffmpeg");
    c.args(["-v", "error", "-nostdin"]);
    for f in files {
        c.args(["-threads", if files.len() > 1 { "1" } else { "2" }]);
        ff::input(&mut c, f.path);
    }
    for (i, f) in files.iter().enumerate() {
        if f.picture { picture_options(&mut c, i).arg(raw(i, "picture")); }
        if f.sound {
            // The sound of one long file can take gigabytes, so that is not written down.
            let to = if files.len() == 1 { "-".into() } else { raw(i, "sound") };
            sound_options(&mut c, i, 0).arg(to);
        }
    }
    let mut ear = Ear::new();
    let good = stream(c, HOP * 4, |b| ear.hear(b)).is_ok();
    let mut piped = Some(ear);
    let read = |i: usize, f: &Part, piped: Option<Ear>| -> Result<Print> {
        let open = |what| fs::File::open(raw(i, what)).map_err(|e| e.to_string());
        let (mut eye, mut ear) = (Eye::new(), Ear::new());
        if f.picture { blocks(open("picture")?, FRAME, |b| eye.see(b)) }
        if let Some(heard) = piped { ear = heard } else if f.sound { blocks(open("sound")?, HOP * 4, |b| ear.hear(b)) }
        let (still, picture) = if f.picture { eye.done()? } else { Default::default() };
        let sound = if f.sound { ear.done(f.path, 0)?.1 } else { vec![] };
        Ok(Print { still, picture, sound })
    };
    let made = files.iter().enumerate().map(|(i, f)| {
        let made = if good { read(i, f, piped.take().filter(|_| files.len() == 1)) } else { Err(String::new()) };
        for what in ["picture", "sound"] { let _ = fs::remove_file(raw(i, what)); }
        made.or_else(|_| alone(f))
    }).collect();
    made
}

pub struct Token {
    pub table: u8,
    pub bits: u32,
    /// Seconds from the start of the clip.
    pub time: f32,
}

/// Which side of many mixed directions the vector lies on, twenty to a code. Flipping
/// scattered signs and then taking a fast Hadamard transform gives 512 directions at once.
fn hash_bits(vector: &[f32], salt: u32) -> [u32; TABLES] {
    const LONG: usize = 8 * CELLS;
    let mix = |i: usize| (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 63;
    let mut v = [0f32; LONG];
    for (i, (o, x)) in v.iter_mut().zip(vector).enumerate() { *o = if mix(i) == 0 { *x } else { -x } }
    let mut half = 1;
    while half < LONG {
        for block in v.chunks_exact_mut(half * 2) {
            let (low, high) = block.split_at_mut(half);
            for (x, y) in low.iter_mut().zip(high) { (*x, *y) = (*x + *y, *x - *y) }
        }
        half *= 2;
    }
    // An odd stride visits scattered directions without repeating one.
    std::array::from_fn(|t| (0..BITS).fold(salt, |bits, b| bits << 1 | (v[(t * BITS + b) * 199 % LONG] > 0.) as u32))
}

/// Short codes for the moments with the most change. The same moment in another
/// encode gets mostly the same codes, so an index can find it without comparing clips.
pub fn tokens(track: Track, salt: u32) -> Vec<Token> {
    let (w, n, half) = (track.width, track.data.len() / track.width, track.rate as usize);
    if n < half * 2 + 3 { return vec![] }
    // Smoothed over three steps, so a trim that lands between steps changes little.
    let at = |t: i64, i: usize| track.data[t.clamp(0, n as i64 - 1) as usize * w + i] as f32;
    let smooth: Vec<f32> = (0..n * w).map(|k| { let (t, i) = ((k / w) as i64, k % w); (at(t - 1, i) + 2. * at(t, i) + at(t + 1, i)) / 4. }).collect();
    let change: Vec<f32> = (0..n).map(|t| if t == 0 || t + 1 == n { 0. } else {
        smooth[(t - 1) * w..t * w].iter().zip(&smooth[(t + 1) * w..(t + 2) * w]).map(|(a, b)| (a - b).powi(2)).sum()
    }).collect();
    let near = half / 2;
    let mut peaks: Vec<usize> = (half + 1..n.saturating_sub(half + 1)).filter(|t| change[*t] > 0.
        && (t - near..*t).all(|k| change[k] < change[*t]) && (*t..(t + near + 1).min(n)).all(|k| change[k] <= change[*t])).collect();
    peaks.sort_by(|a, b| change[*b].total_cmp(&change[*a]));
    let mut out = Vec::new();
    // Steady movement has no clear peak, so untrimmed copies are also caught by the clock.
    let clock = (1..=CLOCK).map(|i| i * 2 * half).take_while(|t| t + half + 1 < n).map(|t| (t, false));
    for (t, sharp) in peaks.into_iter().take(LANDMARKS).map(|t| (t, true)).chain(clock) {
        // The true peak lies between steps. Reading around it lines both copies up.
        let (l, m, r) = (change[t - 1], change[t], change[t + 1]);
        let peak = t as f32 + if sharp { ((l - r) / (2. * (l - 2. * m + r)).min(-1e-6)).clamp(-0.5, 0.5) } else { 0. };
        let from = peak - half as f32;
        let (first, share) = (from.floor() as usize, from.fract());
        let part: Vec<f32> = (first * w..(first + 2 * half) * w).map(|k| smooth[k] * (1. - share) + smooth[k + w] * share).collect();
        let mut mean = vec![0f32; w];
        for (i, v) in part.iter().enumerate() { mean[i % w] += v / (2 * half) as f32 }
        let vector: Vec<f32> = part.iter().enumerate().map(|(i, v)| v - mean[i % w]).collect();
        let energy = vector.iter().map(|v| v * v).sum::<f32>() / vector.len() as f32;
        if (energy as f64) < track.floor * track.floor { continue }
        let time = peak / track.rate as f32;
        out.extend(hash_bits(&vector, salt).iter().enumerate().map(|(table, bits)| Token { table: table as u8, bits: *bits, time }));
    }
    out
}

/// Codes for the average picture, for clips where nothing moves or sounds.
pub fn still_tokens(still: &[u8]) -> Vec<Token> {
    let mean = still.iter().map(|v| *v as f32).sum::<f32>() / still.len().max(1) as f32;
    let vector: Vec<f32> = still.iter().map(|v| *v as f32 - mean).collect();
    hash_bits(&vector, 3).iter().enumerate().map(|(t, bits)| Token { table: t as u8, bits: *bits, time: 0. }).collect()
}

#[derive(Clone, Debug, Default)]
pub struct Fit {
    /// Where the first clip's start falls in the second, in seconds.
    pub offset: f64,
    /// Seconds both clips cover.
    pub overlap: f64,
    /// Average likeness of the parts with change in them, 0 to 1.
    pub score: f64,
    /// Share of the overlap that has change in it.
    pub active: f64,
    /// Parts that match closely, with some room above the limit.
    pub matched: usize,
    /// Whether the average likeness is high enough.
    pub same: bool,
    pub lowest: f64,
    /// The middle of the part that differs most, in seconds of the first clip, and how much: 1 is where two clips stop matching.
    pub worst: Option<(f64, f64)>,
    /// Start of each part that clearly differs, in seconds of the first clip.
    pub wrong: Vec<f64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    Same,
    Part,
    Differs,
    /// Nothing changes, so nothing can be proved.
    Still,
}
impl Fit {
    pub fn verdict(&self) -> Verdict {
        if self.active == 0. { Verdict::Still }
        else if self.wrong.is_empty() && self.same { Verdict::Same }
        // Another version is spot on except where it was changed. Another take is a little off everywhere.
        else if !self.wrong.is_empty() && self.matched > self.wrong.len() { Verdict::Part }
        else { Verdict::Differs }
    }
}

/// Compare with b read `offset` steps later, part by part, so a short different section cannot hide in the average.
fn at(a: Track, b: Track, offset: f64) -> Fit {
    let (w, na, nb) = (a.width, (a.data.len() / a.width) as i64, (b.data.len() / b.width) as i64);
    let (whole, share) = (offset.floor() as i64, (offset - offset.floor()) as f32);
    let (from, to) = (0.max(-whole), na.min(nb - whole - (share > 0.) as i64));
    if to - from < 2 { return Fit::default() }
    let window = (WINDOW * a.rate) as i64;
    let parts = ((to - from + window / 2) / window).max(1);
    let mut fit = Fit { offset: offset / a.rate, overlap: (to - from) as f64 / a.rate, lowest: 1., ..Fit::default() };
    let (mut sum, mut active) = (0., 0);
    for p in 0..parts {
        let (s, e) = (from + (to - from) * p / parts, from + (to - from) * (p + 1) / parts);
        let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
        let (mut sa, mut sb, mut col) = ([0f32; CELLS], [0f32; CELLS], [[0f32; CELLS]; 3]);
        for t in s..e {
            let x = &a.data[t as usize * w..][..w];
            let k = (t + whole) as usize * w;
            let (y, z) = (&b.data[k..][..w], if share > 0. { &b.data[k + w..][..w] } else { &b.data[k..][..w] });
            for i in 0..w {
                let (u, v) = (x[i] as f32, y[i] as f32 * (1. - share) + z[i] as f32 * share);
                sa[i] += u;
                sb[i] += v;
                col[0][i] += u * v;
                col[1][i] += u * u;
                col[2][i] += v * v;
            }
        }
        let n = (e - s) as f32;
        for i in 0..w {
            ab += (col[0][i] - sa[i] * sb[i] / n) as f64;
            aa += (col[1][i] - sa[i] * sa[i] / n) as f64;
            bb += (col[2][i] - sb[i] * sb[i] / n) as f64;
        }
        let level = |v: f64| (v / (n as f64 * w as f64)).max(0.).sqrt();
        // Compression alone can make one copy flicker a little.
        let (x, y) = (level(aa), level(bb));
        if x.min(y) < a.floor && x.max(y) < a.floor * 2. { continue }
        let likeness = (ab / (aa * bb).sqrt().max(1e-6)).clamp(0., 1.);
        active += 1;
        sum += likeness;
        fit.matched += (likeness >= a.same + 0.01) as usize;
        fit.lowest = fit.lowest.min(likeness);
        let gap = (1. - likeness) / (1. - a.least);
        if fit.worst.is_none_or(|w| gap > w.1) { fit.worst = Some(((s + e) as f64 / 2. / a.rate, gap)) }
        // Where little moves, leftover noise lowers the likeness of true copies too.
        let least = if x.min(y) < a.floor * 3. { a.least - 0.07 } else { a.least };
        if likeness < least { fit.wrong.push(s as f64 / a.rate) }
    }
    if active > 0 { fit.score = sum / active as f64 }
    fit.same = fit.score >= a.same;
    fit.active = active as f64 / parts as f64;
    fit
}

/// Best fit of two sound tracks near the offset of their pictures. With few frames a second that can be an eighth of a second out.
pub fn beside(a: Track, b: Track, offset: f64) -> Fit {
    let first = compare(a, b, offset);
    if first.same { return first }
    [offset - 0.125, offset + 0.125].iter().map(|o| compare(a, b, *o)).fold(first, |x, y| if y.score > x.score { y } else { x })
}

/// Best fit near an offset given in seconds.
pub fn compare(a: Track, b: Track, offset: f64) -> Fit {
    let centre = offset * a.rate;
    let rank = |f: &Fit| (f.score, -(f.offset - offset).abs());
    let best = |steps: &[f64]| steps.iter().map(|i| at(a, b, centre + i)).max_by(|x, y| rank(x).partial_cmp(&rank(y)).unwrap()).unwrap();
    let rough = best(&[0., -1., 1.]);
    // Copies are already close within a step, so most chance matches stop here.
    if rough.score < 0.5 { return rough }
    let fine = best(&[-0.75, -0.5, -0.25, 0.25, 0.5, 0.75]);
    if fine.score > rough.score { fine } else { rough }
}
