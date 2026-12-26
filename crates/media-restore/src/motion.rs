//! Where each part of one picture went in another. Blocks are matched from a small
//! copy of the picture up to full size, then settled to a fraction of a pixel.
use crate::frame::{pieces, quick, Frame, Plane};

/// Vectors are kept for every STEP pixels and measured over a WIN block around them.
pub const STEP: usize = 8;
pub const WIN: usize = 16;
const PAD: usize = 40;

/// An 8-bit copy of the brightness with a border, so blocks may hang over the edge.
pub struct Gray {
    pub w: usize,
    pub h: usize,
    stride: usize,
    px: Vec<u8>,
}

impl Gray {
    fn make(w: usize, h: usize, get: impl Fn(usize, usize) -> u8) -> Gray {
        let stride = w + 2 * PAD;
        let mut px = vec![0; stride * (h + 2 * PAD)];
        for y in 0..h {
            let row = &mut px[(y + PAD) * stride..][..stride];
            for x in 0..w {
                row[x + PAD] = get(x, y);
            }
            let (a, b) = (row[PAD], row[PAD + w - 1]);
            row[..PAD].fill(a);
            row[PAD + w..].fill(b);
        }
        for y in 0..PAD {
            px.copy_within(PAD * stride..(PAD + 1) * stride, y * stride);
            px.copy_within((PAD + h - 1) * stride..(PAD + h) * stride, (PAD + h + y) * stride);
        }
        Gray { w, h, stride, px }
    }
    fn half(&self) -> Gray {
        let at = |x: usize, y: usize| self.px[(y.min(self.h - 1) + PAD) * self.stride + x.min(self.w - 1) + PAD] as u32;
        Gray::make(self.w.div_ceil(2), self.h.div_ceil(2), |x, y| {
            ((at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1) + 2) / 4) as u8
        })
    }
    /// Start of a block whose corner is (x, y), kept inside the border.
    fn at(&self, x: i32, y: i32, size: usize) -> usize {
        let x = x.clamp(-(PAD as i32), (self.w + PAD - size) as i32) + PAD as i32;
        let y = y.clamp(-(PAD as i32), (self.h + PAD - size) as i32) + PAD as i32;
        y as usize * self.stride + x as usize
    }
}

/// Total difference between two blocks. Blocks may hang over the edge.
#[inline]
pub fn sad<const N: usize>(a: &Gray, ax: i32, ay: i32, b: &Gray, bx: i32, by: i32) -> u32 {
    let (i, j) = (a.at(ax, ay, N), b.at(bx, by, N));
    let mut sum = 0u32;
    for r in 0..N {
        let p: &[u8; N] = a.px[i + r * a.stride..][..N].try_into().unwrap();
        let q: &[u8; N] = b.px[j + r * b.stride..][..N].try_into().unwrap();
        sum += p.iter().zip(q).map(|(x, y)| x.abs_diff(*y) as u32).sum::<u32>();
    }
    sum
}

pub struct Pyramid(pub Vec<Gray>);

impl Pyramid {
    /// `soft` blurs first, so noise does not steer the search.
    pub fn new(frame: &Frame, depth: u32, soft: bool) -> Pyramid {
        let (p, down) = (&frame.planes[0], depth - 8);
        let base = if soft {
            let sum = |r: &[u16], x: usize| {
                r[x.saturating_sub(1)] as u32 + 2 * r[x] as u32 + r[(x + 1).min(r.len() - 1)] as u32
            };
            Gray::make(p.w, p.h, |x, y| {
                let y = y as isize;
                (((sum(p.row(y - 1), x) + 2 * sum(p.row(y), x) + sum(p.row(y + 1), x) + 8) / 16) >> down) as u8
            })
        } else {
            Gray::make(p.w, p.h, |x, y| (p.px[y * p.w + x] >> down) as u8)
        };
        let mut list = vec![base];
        while list.last().unwrap().w.min(list.last().unwrap().h) > 48 && list.len() < 7 {
            list.push(list.last().unwrap().half());
        }
        Pyramid(list)
    }
}

/// Movement in sixteenths of a pixel, one entry for each STEP square.
#[derive(Clone)]
pub struct Field {
    pub w: usize,
    pub h: usize,
    pub v: Vec<[i32; 2]>,
    /// Mean difference left in each block, in 8-bit steps.
    pub left: Vec<f32>,
    /// The same as a spread, with any change of brightness set aside.
    pub spread: Vec<f32>,
}

impl Field {
    pub fn at(&self, x: isize, y: isize) -> [i32; 2] {
        self.v[y.clamp(0, self.h as isize - 1) as usize * self.w + x.clamp(0, self.w as isize - 1) as usize]
    }
}

fn median(list: &mut [i32]) -> i32 {
    let mid = list.len() / 2;
    *list.select_nth_unstable(mid).1
}

quick! {
fn level(a: &Gray, b: &Gray, parent: Option<&(usize, usize, Vec<[i32; 2]>)>, main: [i32; 2], threads: usize) -> (usize, usize, Vec<[i32; 2]>) {
    let (gw, gh) = (a.w.div_ceil(STEP), a.h.div_ceil(STEP));
    let mut grid = vec![[0i32; 2]; gw * gh];
    let off = (WIN - STEP) as i32 / 2;
    // Bands of a fixed height: neighbors above are only used inside a band.
    pieces(threads, &mut grid, gw * 6, |band, out| {
        for i in 0..out.len() {
            let (gx, gy) = (i % gw, band * 6 + i / gw);
            let (x, y) = ((gx * STEP) as i32 - off, (gy * STEP) as i32 - off);
            let up = |dx: isize, dy: isize| -> [i32; 2] {
                let Some((pw, ph, v)) = parent else { return [0, 0] };
                let px = ((gx / 2) as isize + dx).clamp(0, *pw as isize - 1) as usize;
                let py = ((gy / 2) as isize + dy).clamp(0, *ph as isize - 1) as usize;
                v[py * pw + px].map(|c| c * 2)
            };
            let guess = up(0, 0);
            let side = if gx % 2 == 0 { -1 } else { 1 };
            let tall = if gy % 2 == 0 { -1 } else { 1 };
            let left = if gx > 0 { out[i - 1] } else { guess };
            let above = if i >= gw { out[i - gw] } else { guess };
            let mid = [0, 1].map(|c| median(&mut [guess[c], left[c], above[c]]));
            let cost = |v: [i32; 2]| {
                let far = (v[0] - mid[0]).unsigned_abs() + (v[1] - mid[1]).unsigned_abs();
                sad::<WIN>(a, x, y, b, x + v[0], y + v[1]) + far.min(24) * 6
            };
            let mut best = (cost(guess), guess);
            let consider = |v: [i32; 2], best: &mut (u32, [i32; 2])| {
                let c = cost(v);
                if c < best.0 {
                    *best = (c, v);
                }
            };
            if parent.is_none() {
                for dy in -12..=12 {
                    for dx in -12..=12 {
                        consider([dx, dy], &mut best);
                    }
                }
            } else {
                for v in [up(side, 0), up(0, tall), up(side, tall), up(-side, 0), up(0, -tall), left, above, main, [0, 0]] {
                    if v != best.1 {
                        consider(v, &mut best);
                    }
                }
                for _ in 0..8 {
                    let c = best.1;
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        consider([c[0] + dx, c[1] + dy], &mut best);
                    }
                    if best.1 == c {
                        break;
                    }
                }
            }
            out[i] = best.1;
        }
    });
    (gw, gh, grid)
}
}

#[derive(Clone, Copy, Default)]
struct Found {
    v: [i32; 2],
    left: f32,
    spread: f32,
}

/// One Lucas-Kanade step at a time, kept only when it lowers the error.
#[inline]
fn settle(a: &Plane, b: &Plane, x: i32, y: i32, v: [i32; 2], unit: f32) -> Found {
    const M: usize = WIN;
    let mut one = [[0f32; M]; M];
    crate::frame::fetch(a, x * 16, y * 16, &mut one);
    let error = |two: &[[f32; M]; M]| -> f32 {
        let mut sums = [0f32; M];
        for (p, q) in one.iter().zip(two) {
            for c in 0..M {
                sums[c] += (p[c] - q[c]) * (p[c] - q[c]);
            }
        }
        sums.iter().sum()
    };
    let mut two = [[0f32; M]; M];
    let mut now = [v[0] * 16, v[1] * 16];
    crate::frame::fetch(b, x * 16 + now[0], y * 16 + now[1], &mut two);
    let mut least = error(&two);
    for _ in 0..3 {
        // Sums are kept per column, which the processor can do many at a time.
        let mut sums = [[0f32; M - 2]; 5];
        for r in 1..M - 1 {
            for c in 0..M - 2 {
                let gx = (two[r][c + 2] - two[r][c]) / 2.;
                let gy = (two[r + 1][c + 1] - two[r - 1][c + 1]) / 2.;
                let d = one[r][c + 1] - two[r][c + 1];
                sums[0][c] += gx * gx;
                sums[1][c] += gx * gy;
                sums[2][c] += gy * gy;
                sums[3][c] += gx * d;
                sums[4][c] += gy * d;
            }
        }
        let [xx, xy, yy, ex, ey] = sums.map(|s| s.iter().sum::<f32>());
        let calm = (xx + yy) * 0.01 + 40. * unit * unit;
        let (xx, yy) = (xx + calm, yy + calm);
        let det = xx * yy - xy * xy;
        let step = [(yy * ex - xy * ey) / det, (xx * ey - xy * ex) / det].map(|s| (s.clamp(-1., 1.) * 16.).round() as i32);
        if step == [0, 0] {
            break;
        }
        let try_at = [now[0] + step[0], now[1] + step[1]];
        // Stay close to the whole-pixel match.
        if (try_at[0] - v[0] * 16).abs() > 20 || (try_at[1] - v[1] * 16).abs() > 20 {
            break;
        }
        let mut next = [[0f32; M]; M];
        crate::frame::fetch(b, x * 16 + try_at[0], y * 16 + try_at[1], &mut next);
        let e = error(&next);
        if e >= least {
            break;
        }
        (now, least, two) = (try_at, e, next);
    }
    let (mut left, mut sum) = ([0f32; M], [0f32; M]);
    for (p, q) in one.iter().zip(&two) {
        for c in 0..M {
            left[c] += (p[c] - q[c]).abs();
            sum[c] += p[c] - q[c];
        }
    }
    let [left, sum] = [left, sum].map(|s| s.iter().sum::<f32>());
    let n = (M * M) as f32;
    let spread = (least / n - (sum / n) * (sum / n)).max(0.).sqrt();
    Found { v: now, left: left / n / unit, spread: spread / unit }
}

quick! {
/// Movement from picture `a` to picture `b`.
pub fn search(a: (&Pyramid, &Plane), b: (&Pyramid, &Plane), unit: f32, threads: usize) -> Field {
    let mut found: Option<(usize, usize, Vec<[i32; 2]>)> = None;
    for (p, q) in a.0 .0.iter().zip(&b.0 .0).rev() {
        let main = found.as_ref().map_or([0, 0], |f| {
            [0, 1].map(|c| 2 * median(&mut f.2.iter().map(|v| v[c]).collect::<Vec<_>>()))
        });
        found = Some(level(p, q, found.as_ref(), main, threads));
    }
    let (w, h, grid) = found.unwrap();
    let off = (WIN - STEP) as i32 / 2;
    let mut fine = vec![Found::default(); w * h];
    pieces(threads, &mut fine, w, |gy, row| {
        for (gx, out) in row.iter_mut().enumerate() {
            let (x, y) = ((gx * STEP) as i32 - off, (gy * STEP) as i32 - off);
            *out = settle(a.1, b.1, x, y, grid[gy * w + gx], unit);
        }
    });
    Field {
        w,
        h,
        v: fine.iter().map(|f| f.v).collect(),
        left: fine.iter().map(|f| f.left).collect(),
        spread: fine.iter().map(|f| f.spread).collect(),
    }
}
}
