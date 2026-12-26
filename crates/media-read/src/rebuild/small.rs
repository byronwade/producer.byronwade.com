//! Small copies of frames that still match after scaling, compression, a grade or titles.
use crate::{video, video::Info, Result};
use std::{
    borrow::Cow,
    fs::File,
    path::Path,
    sync::{atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, Arc},
};

/// The size used to compare frames closely.
pub const W: usize = 64;
pub const H: usize = 36;
pub const FINE: usize = W * H;
/// The size kept for every source, a steady twelve times a second.
pub const TW: usize = 48;
pub const TH: usize = 27;
pub const THUMB: usize = TW * TH;
pub const GRID: f64 = 12.;
/// The size searched.
pub const DW: usize = 32;
pub const DH: usize = 18;
pub const DESC: usize = DW * DH;

/// The part of a source frame that fills the finished frame, as shares of the source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub flip: bool,
}

impl Crop {
    pub const WHOLE: Self = Self { x: 0., y: 0., w: 1., h: 1., flip: false };
    /// The centered part of a source with the shape of the finished picture.
    pub fn fill(source: f64, finished: f64) -> Self {
        let ratio = finished / source;
        let (w, h) = if (ratio - 1.).abs() < 0.03 { (1., 1.) } else if ratio < 1. { (ratio, 1.) } else { (1., 1. / ratio) };
        Self { x: (1. - w) / 2., y: (1. - h) / 2., w, h, flip: false }
    }
    pub fn zoom(self, by: f64, dx: f64, dy: f64) -> Self {
        let (w, h) = (self.w / by, self.h / by);
        let x = (self.x + (self.w - w) / 2. + dx).clamp(0., 1. - w);
        let y = (self.y + (self.h - h) / 2. + dy).clamp(0., 1. - h);
        Self { x, y, w, h, ..self }
    }
    pub fn filter(self, info: &Info, w: usize, h: usize) -> String {
        let (iw, ih) = (info.width as f64, info.height as f64);
        let crop = format!("crop={:.0}:{:.0}:{:.0}:{:.0}:exact=1,", (self.w * iw).max(8.), (self.h * ih).max(8.), self.x * iw, self.y * ih);
        let crop = if self.w > 0.999 && self.h > 0.999 { "" } else { &crop };
        format!("{crop}scale={w}:{h}:flags=area{}", if self.flip { ",hflip" } else { "" })
    }
}

/// Resample part of a small frame.
pub struct Resample {
    across: Vec<Vec<(usize, f32)>>,
    down: Vec<Vec<(usize, f32)>>,
    w: usize,
}

impl Resample {
    pub fn new(w: usize, h: usize, crop: Crop, nw: usize, nh: usize) -> Self {
        let side = |n: usize, from: f64, size: f64, m: usize, flip: bool| -> Vec<Vec<(usize, f32)>> {
            let step = size * n as f64 / m as f64;
            let reach = step.max(1.);
            let mut all: Vec<Vec<(usize, f32)>> = (0..m).map(|i| {
                let center = from * n as f64 + (i as f64 + 0.5) * step - 0.5;
                let low = (center - reach).ceil().max(0.) as usize;
                let high = ((center + reach).floor() as usize).min(n - 1);
                let list: Vec<(usize, f64)> = (low..=high).map(|k| (k, 1. - (k as f64 - center).abs() / reach)).filter(|x| x.1 > 0.).collect();
                let sum: f64 = list.iter().map(|x| x.1).sum();
                list.into_iter().map(|(k, f)| (k, (f / sum) as f32)).collect()
            }).collect();
            if flip {
                all.reverse();
            }
            all
        };
        Self { across: side(w, crop.x, crop.w, nw, crop.flip), down: side(h, crop.y, crop.h, nh, false), w }
    }
    pub fn run(&self, from: &[u8]) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.across.len() * self.down.len());
        for down in &self.down {
            for across in &self.across {
                let mut sum = 0.;
                for (y, a) in down {
                    let line = &from[y * self.w..(y + 1) * self.w];
                    sum += a * across.iter().map(|(x, b)| b * line[*x] as f32).sum::<f32>();
                }
                out.push(sum);
            }
        }
        out
    }
}

/// Brightness compared with its surroundings. A grade changes the brightness of an area
/// far more than it changes this.
pub fn local(p: &[f32], w: usize, h: usize, r: usize) -> Vec<i8> {
    // Running totals of values and squares, so the cost does not grow with the radius.
    let mut sums = vec![[0f64; 2]; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut line = [0f64; 2];
        for x in 0..w {
            let v = p[y * w + x] as f64;
            line = [line[0] + v, line[1] + v * v];
            let up = sums[y * (w + 1) + x + 1];
            sums[(y + 1) * (w + 1) + x + 1] = [up[0] + line[0], up[1] + line[1]];
        }
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (top, end) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (left, right) = (x.saturating_sub(r), (x + r + 1).min(w));
            let n = ((end - top) * (right - left)) as f64;
            let at = |y: usize, x: usize| sums[y * (w + 1) + x];
            let (a, b, c, d) = (at(end, right), at(top, right), at(end, left), at(top, left));
            let mean = (a[0] - b[0] - c[0] + d[0]) / n;
            let spread = ((a[1] - b[1] - c[1] + d[1]) / n - mean * mean).max(0.).sqrt();
            out.push(((p[y * w + x] as f64 - mean) / (spread + 3.) * 40.).clamp(-127., 127.) as i8);
        }
    }
    out
}

/// The local copy of one frame at the size used for close comparison.
pub fn sharpen(frame: &[u8]) -> Vec<i8> {
    local(&frame.iter().map(|x| *x as f32).collect::<Vec<_>>(), W, H, 5)
}

pub fn dot(a: &[i8], b: &[i8]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (*x as i16 * *y as i16) as i32).sum::<i32>() as f32
}

/// Search copies of many frames in one block of memory.
#[derive(Default)]
pub struct Bank {
    pub data: Vec<i8>,
    /// One over the length of each, or zero for a plain frame.
    pub scale: Vec<f32>,
}

impl Bank {
    pub fn push(&mut self, small: &[f32]) {
        let mean = small.iter().sum::<f32>() / small.len() as f32;
        let spread = (small.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / small.len() as f32).sqrt();
        let d = local(small, DW, DH, 3);
        self.scale.push(if spread < 2.5 { 0. } else { 1. / dot(&d, &d).sqrt().max(1.) });
        self.data.extend(d);
    }
    pub fn len(&self) -> usize {
        self.scale.len()
    }
    pub fn get(&self, i: usize) -> &[i8] {
        &self.data[i * DESC..(i + 1) * DESC]
    }
    pub fn like(&self, i: usize, other: &Bank, j: usize) -> f32 {
        dot(self.get(i), other.get(j)) * self.scale[i] * other.scale[j]
    }
}

/// Every source frame on the steady grid, whole and small.
pub fn thumbs(info: &Info) -> Result<(Vec<u8>, video::End)> {
    let mut all = Vec::new();
    let filter = format!("setpts=PTS-STARTPTS,fps={GRID}:round=up,scale={TW}:{TH}:flags=area");
    // Times are rebuilt from the grid, so the log's times are not used here.
    let mut end = video::frames(info, video::Ask { from: 0., length: None, filter, format: "gray", bytes: THUMB }, |_, f| {
        all.extend_from_slice(f);
        Ok(true)
    })?;
    end.time = (all.len() / THUMB) as f64 / GRID;
    Ok((all, end))
}

/// Frames that are looked at only now and then wait here instead of in memory, so a long film
/// needs no more memory than a short one. The file is made new in the job folder, and the
/// system removes it when it is closed, even if the job is stopped.
pub struct Scratch {
    file: File,
    end: AtomicU64,
    failed: AtomicBool,
}

impl Scratch {
    pub fn new(folder: &Path) -> Result<Self> {
        let path = folder.join("frames.scratch");
        let mut open = File::options();
        open.read(true).write(true).create_new(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut open, 0x0400_0100); // temporary, deleted on close
        let file = open.open(&path).map_err(|e| format!("Cannot make a temporary file in the job folder: {e}"))?;
        // This name was made just now by create_new. The open file lives on without it.
        #[cfg(unix)]
        let _ = std::fs::remove_file(&path);
        Ok(Self { file, end: AtomicU64::new(0), failed: AtomicBool::new(false) })
    }
    fn add(&self, data: &[u8]) -> Result<u64> {
        let at = self.end.fetch_add(data.len() as u64, Relaxed);
        #[cfg(windows)]
        let write = |b: &[u8], at| std::os::windows::fs::FileExt::seek_write(&self.file, b, at);
        #[cfg(unix)]
        let write = |b: &[u8], at| std::os::unix::fs::FileExt::write_at(&self.file, b, at);
        let mut done = 0;
        while done < data.len() {
            match write(&data[done..], at + done as u64) {
                Ok(n @ 1..) => done += n,
                Ok(0) => return Err("Cannot write to the job folder".into()),
                Err(e) => return Err(format!("Cannot write to the job folder. Is the drive full? {e}")),
            }
        }
        Ok(at)
    }
    fn get(&self, at: u64) -> Vec<u8> {
        let mut out = vec![0; FINE];
        #[cfg(windows)]
        let read = |b: &mut [u8], at| std::os::windows::fs::FileExt::seek_read(&self.file, b, at);
        #[cfg(unix)]
        let read = |b: &mut [u8], at| std::os::unix::fs::FileExt::read_at(&self.file, b, at);
        let mut done = 0;
        while done < FINE {
            match read(&mut out[done..], at + done as u64) {
                Ok(n @ 1..) => done += n,
                _ => {
                    self.failed.store(true, Relaxed);
                    break;
                }
            }
        }
        out
    }
    /// Frames are read deep inside the comparisons, so a drive that fails is reported once, at the end.
    pub fn check(&self) -> Result<()> {
        if self.failed.load(Relaxed) { Err("The temporary file in the job folder could not be read back".into()) } else { Ok(()) }
    }
}

/// Full-rate frames of one stretch, at the size used for close comparison.
#[derive(Default)]
pub struct Track {
    pub times: Vec<f64>,
    raw: Vec<u8>,
    local: Vec<i8>,
    /// Where the frames are once they have left memory.
    away: Option<(Arc<Scratch>, u64)>,
}

impl Track {
    pub fn load(info: &Info, crop: Crop, from: f64, to: f64) -> Result<Self> {
        let mut track = Self::default();
        let from = from.max(0.);
        let ask = video::Ask { from, length: Some((to - from).max(0.1)), filter: crop.filter(info, W, H), format: "gray", bytes: FINE };
        video::frames(info, ask, |t, f| {
            track.times.push(t);
            track.raw.extend_from_slice(f);
            track.local.extend(sharpen(f));
            Ok(true)
        })?;
        Ok(track)
    }
    /// Add one frame of the finished video, which goes straight to the scratch file.
    pub fn store(&mut self, scratch: &Arc<Scratch>, time: f64, frame: &[u8]) -> Result<()> {
        let at = scratch.add(frame)?;
        self.away.get_or_insert_with(|| (scratch.clone(), at));
        self.times.push(time);
        Ok(())
    }
    pub fn raw(&self, i: usize) -> Cow<'_, [u8]> {
        match &self.away {
            Some((scratch, at)) => scratch.get(at + (i * FINE) as u64).into(),
            None => self.raw[i * FINE..(i + 1) * FINE].into(),
        }
    }
    pub fn local(&self, i: usize) -> Cow<'_, [i8]> {
        match self.local.get(i * FINE..(i + 1) * FINE) {
            Some(l) => l.into(),
            None => sharpen(&self.raw(i)).into(),
        }
    }
    pub fn append(&mut self, next: Track) {
        self.times.extend(next.times);
        self.raw.extend(next.raw);
        self.local.extend(next.local);
    }
    /// Once a shot is settled few of its frames are compared again.
    pub fn put_away(&mut self, scratch: &Arc<Scratch>) -> Result<()> {
        if self.away.is_none() && !self.raw.is_empty() {
            self.away = Some((scratch.clone(), scratch.add(&self.raw)?));
            (self.raw, self.local) = (Vec::new(), Vec::new());
        }
        Ok(())
    }
    /// The frame nearest a time, if one is within `reach` seconds.
    pub fn near(&self, time: f64, reach: f64) -> Option<usize> {
        let i = self.times.partition_point(|t| *t < time);
        [i.wrapping_sub(1), i].into_iter().filter(|i| *i < self.times.len())
            .min_by(|a, b| (self.times[*a] - time).abs().total_cmp(&(self.times[*b] - time).abs()))
            .filter(|i| {
                // Where frames are sparse, the nearest one is further away.
                let gap = self.times[i.saturating_sub(1)..(i + 2).min(self.times.len())].windows(2).map(|w| w[1] - w[0]).filter(|g| *g < 0.4).fold(0., f64::max);
                (self.times[*i] - time).abs() <= reach.max(gap * 0.8)
            })
    }
}

/// How different two frames look, from 0 to 1. Titles and masks add the same amount to every
/// candidate, because one point can only be so wrong.
pub fn apart(a: &[i8], b: &[i8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (*x as i16).abs_diff(*y as i16).min(50) as u32).sum::<u32>() as f64 / (50 * a.len()) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut x = seed;
        (0..n).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 24) as f32 }).collect()
    }

    #[test]
    fn a_grade_changes_little() {
        let p = noise(FINE, 5);
        let graded: Vec<f32> = p.iter().map(|x| x * 0.6 + 40.).collect();
        let (a, b, c) = (local(&p, W, H, 5), local(&graded, W, H, 5), local(&noise(FINE, 9), W, H, 5));
        assert!(apart(&a, &b) < 0.03 && apart(&a, &c) > 0.5, "{} {}", apart(&a, &b), apart(&a, &c));
    }

    #[test]
    fn frames_put_away_come_back_and_leave_nothing_behind() {
        let d = tempfile::tempdir().unwrap();
        let scratch = Arc::new(Scratch::new(d.path()).unwrap());
        assert!(Scratch::new(d.path()).is_err(), "a file that is already there is never taken over");
        let frame = |n: u32| noise(FINE, n).iter().map(|x| *x as u8).collect::<Vec<_>>();
        let (mut film, mut shot) = (Track::default(), Track::default());
        (0..3).for_each(|i| film.store(&scratch, i as f64, &frame(i)).unwrap());
        for i in 0..2 {
            shot.times.push(i as f64);
            shot.raw.extend(frame(7 + i));
            shot.local.extend(sharpen(&frame(7 + i)));
        }
        let before = shot.local(1).into_owned();
        shot.put_away(&scratch).unwrap();
        assert!(shot.raw.is_empty() && shot.local(1) == before && shot.raw(0) == frame(7) && film.raw(2) == frame(2));
        assert!(scratch.check().is_ok());
        scratch.get(1 << 40);
        assert!(scratch.check().is_err());
        drop((film, shot, scratch));
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn fill_keeps_the_shape() {
        let c = Crop::fill(16. / 9., 9. / 16.);
        assert!((c.w * 16. / 9. / c.h - 9. / 16.).abs() < 1e-9 && c.x > 0.3);
        assert_eq!(Crop::fill(1.778, 1.7777).w, 1.);
    }
}
