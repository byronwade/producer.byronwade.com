//! Pictures as plain bytes: size changes, colors and shapes of light.

/// A rectangle in pixels, or in shares of a picture where the caller says so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Area {
        Area { x, y, w, h }
    }
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }
    pub fn middle(&self) -> (f64, f64) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }
    pub fn size(&self) -> f64 {
        self.w * self.h
    }
    /// The part both share, with no size when they do not touch.
    pub fn shared(&self, o: &Area) -> Area {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Area { x, y, w: (self.right().min(o.right()) - x).max(0.), h: (self.bottom().min(o.bottom()) - y).max(0.) }
    }
    /// The smallest that holds both.
    pub fn around(&self, o: &Area) -> Area {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Area { x, y, w: self.right().max(o.right()) - x, h: self.bottom().max(o.bottom()) - y }
    }
    pub fn grown(&self, by: f64) -> Area {
        Area { x: self.x - by, y: self.y - by, w: self.w + by * 2., h: self.h + by * 2. }
    }
    pub fn times(&self, x: f64, y: f64) -> Area {
        Area { x: self.x * x, y: self.y * y, w: self.w * x, h: self.h * y }
    }
}

/// Red, green and blue bytes, row by row.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

/// Which source pixels each output pixel covers, and how much of each. Shrinking averages all of
/// them, and growing blends between neighbors.
fn reach(from: f64, len: f64, out: usize, limit: usize) -> Vec<(usize, Vec<f32>)> {
    let step = len / out as f64;
    let wide = step.max(1.);
    (0..out).map(|i| {
        let mid = from + (i as f64 + 0.5) * step;
        let (a, b) = ((mid - wide).floor().max(0.) as usize, ((mid + wide).ceil().max(1.) as usize).min(limit));
        let a = a.min(limit - 1);
        let mut k: Vec<f32> = (a..b.max(a + 1)).map(|s| (1. - (s as f64 + 0.5 - mid).abs() / wide).max(0.) as f32).collect();
        let sum: f32 = k.iter().sum();
        if sum > 0. { k.iter_mut().for_each(|v| *v /= sum) } else { k[0] = 1. }
        (a, k)
    }).collect()
}

/// Resize part of a picture with `N` channels.
pub fn resize<const N: usize>(from: &[u8], w: usize, h: usize, part: Area, tw: usize, th: usize) -> Vec<u8> {
    let (across, down) = (reach(part.x, part.w, tw, w), reach(part.y, part.h, th, h));
    let (top, bottom) = (down.iter().map(|d| d.0).min().unwrap_or(0), down.iter().map(|d| d.0 + d.1.len()).max().unwrap_or(0));
    let mut rows = vec![0f32; tw * N * (bottom - top)];
    for (y, row) in (top..bottom).zip(rows.chunks_exact_mut(tw * N)) {
        for ((a, k), o) in across.iter().zip(row.chunks_exact_mut(N)) {
            for (p, k) in from[(y * w + a) * N..].chunks_exact(N).zip(k) {
                (0..N).for_each(|c| o[c] += p[c] as f32 * k);
            }
        }
    }
    let mut out = vec![0u8; tw * th * N];
    let mut line = vec![0f32; tw * N];
    for ((a, k), o) in down.iter().zip(out.chunks_exact_mut(tw * N)) {
        line.fill(0.);
        for (row, k) in rows[(a - top) * tw * N..].chunks_exact(tw * N).zip(k) {
            line.iter_mut().zip(row).for_each(|(l, r)| *l += r * k);
        }
        o.iter_mut().zip(&line).for_each(|(o, l)| *o = (l + 0.5) as u8);
    }
    out
}

impl Picture {
    pub fn new(w: usize, h: usize, rgb: Vec<u8>) -> Picture {
        debug_assert_eq!(rgb.len(), w * h * 3);
        Picture { w, h, rgb }
    }
    pub fn whole(&self) -> Area {
        Area::new(0., 0., self.w as f64, self.h as f64)
    }
    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.w + x) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }
    /// A piece, untouched. It has to lie inside.
    pub fn part(&self, x: usize, y: usize, w: usize, h: usize) -> Picture {
        Picture::new(w, h, (y..y + h).flat_map(|r| &self.rgb[(r * self.w + x) * 3..(r * self.w + x + w) * 3]).copied().collect())
    }
    pub fn sized(&self, part: Area, w: usize, h: usize) -> Picture {
        if part == self.whole() && (w, h) == (self.w, self.h) {
            return self.clone();
        }
        Picture::new(w, h, resize::<3>(&self.rgb, self.w, self.h, part, w, h))
    }
    /// No longer than `most` on its longer side.
    pub fn within(&self, most: usize) -> Picture {
        let k = most as f64 / self.w.max(self.h) as f64;
        let size = |v: usize| ((v as f64 * k).round() as usize).max(1);
        if k >= 1. { self.clone() } else { self.sized(self.whole(), size(self.w), size(self.h)) }
    }
    pub fn gray(&self) -> Vec<u8> {
        self.rgb.chunks_exact(3).map(|c| ((c[0] as u32 * 77 + c[1] as u32 * 150 + c[2] as u32 * 29) >> 8) as u8).collect()
    }
}
