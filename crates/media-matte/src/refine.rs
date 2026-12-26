//! From a small yes-or-no mask to a full-size matte with soft edges. Each pixel near the
//! edge gets the mix of nearby object color and nearby background color that explains it.
use crate::select::{depth, Area, Mask};

const REACH: usize = 6;

pub struct Sizes {
    pub w: usize,
    pub h: usize,
    pub small_w: usize,
    pub small_h: usize,
}

/// Averages over squares, from running sums.
fn spread<const N: usize>(v: &mut Vec<[f32; N]>, w: usize, h: usize, r: usize) {
    for tall in [false, true] {
        let (lines, long) = if tall { (w, h) } else { (h, w) };
        let at = |line: usize, k: usize| if tall { k * w + line } else { line * w + k };
        let mut out = vec![[0f32; N]; w * h];
        for line in 0..lines {
            let mut sum = [0f64; N];
            let add = |k: usize, sign: f64, sum: &mut [f64; N]| {
                for (s, x) in sum.iter_mut().zip(&v[at(line, k)]) {
                    *s += *x as f64 * sign;
                }
            };
            (0..r.min(long)).for_each(|k| add(k, 1., &mut sum));
            for k in 0..long {
                if k + r < long { add(k + r, 1., &mut sum) }
                if k > r { add(k - r - 1, -1., &mut sum) }
                out[at(line, k)] = sum.map(|s| s as f32);
            }
        }
        *v = out;
    }
}

/// Fill `out` with the matte, 0 to 1. `band` is how far from the edge, in pixels of the
/// full picture, softness may reach.
pub fn matte(rgb: &[u8], mask: &Mask, s: &Sizes, band: f32, out: &mut [f32]) {
    out.fill(0.);
    let (kx, ky) = (s.w as f32 / s.small_w as f32, s.h as f32 / s.small_h as f32);
    let k = (kx + ky) / 2.;
    let extra = (band / k).ceil() as usize + REACH + 2;
    let Some(a) = Area::around(mask, s.small_w, extra) else { return };
    let (w, h) = (a.x1 - a.x0, a.y1 - a.y0);

    // The picture at the mask's size.
    let mut small = vec![[0f32; 4]; w * h];
    let column: Vec<usize> = (0..s.w).map(|x| x * s.small_w / s.w).collect();
    let (left, right) = (column.partition_point(|c| *c < a.x0), column.partition_point(|c| *c < a.x1));
    let rows = |y: usize| y * s.small_h / s.h;
    let (top, bottom) = ((0..s.h).find(|y| rows(*y) >= a.y0).unwrap_or(0), (0..s.h).rfind(|y| rows(*y) < a.y1).map_or(0, |y| y + 1));
    for y in top..bottom {
        let line = (rows(y) - a.y0) * w;
        for x in left..right {
            let c = &mut small[line + column[x] - a.x0];
            let p = &rgb[(y * s.w + x) * 3..][..3];
            (0..3).for_each(|i| c[i] += p[i] as f32);
            c[3] += 1.;
        }
    }

    // A smoother edge than the mask's own steps, as a distance.
    let deep = depth(mask, s.small_w, a);
    let mut line: Vec<[f32; 1]> = (0..w * h).map(|i| [deep[(i / w + a.y0) * s.small_w + i % w + a.x0].clamp(-8., 8.)]).collect();
    let mut full = vec![[1f32; 1]; w * h];
    spread(&mut line, w, h, 2);
    spread(&mut full, w, h, 2);
    let smooth: Vec<f32> = line.iter().zip(&full).map(|(a, b)| a[0] / b[0]).collect();

    // Average color and unevenness of what is surely object and surely background nearby.
    let sure = (band / k * 0.75).clamp(1.2, 4.);
    let side = |object: bool| {
        let mut v: Vec<[f32; 5]> = (0..w * h).map(|i| {
            let d = deep[(i / w + a.y0) * s.small_w + i % w + a.x0] * if object { 1. } else { -1. };
            if d < sure || small[i][3] == 0. {
                return [0.; 5];
            }
            let c = [0, 1, 2].map(|j| small[i][j] / small[i][3]);
            [c[0], c[1], c[2], c[0] * c[0] + c[1] * c[1] + c[2] * c[2], 1.]
        }).collect();
        spread(&mut v, w, h, REACH);
        for c in &mut v {
            if c[4] > 0. {
                (0..4).for_each(|j| c[j] /= c[4]);
                c[3] = (c[3] - c[0] * c[0] - c[1] * c[1] - c[2] * c[2]).max(0.);
            }
        }
        v
    };
    let (object, ground) = (side(true), side(false));

    for y in top..bottom {
        let fy = ((y as f32 + 0.5) / ky - 0.5 - a.y0 as f32).clamp(0., h as f32 - 1.001);
        for x in left..right {
            let near = (rows(y) - a.y0) * w + column[x] - a.x0;
            // Far from the edge there is nothing to work out.
            if smooth[near].abs() * k > band + 2. * k {
                out[y * s.w + x] = (smooth[near] > 0.) as u8 as f32;
                continue;
            }
            let fx = ((x as f32 + 0.5) / kx - 0.5 - a.x0 as f32).clamp(0., w as f32 - 1.001);
            let (i, j) = (fx as usize, fy as usize);
            let (u, v) = (fx - i as f32, fy - j as f32);
            let n = j * w + i;
            let d = ((smooth[n] * (1. - u) + smooth[n + 1] * u) * (1. - v) + (smooth[n + w] * (1. - u) + smooth[n + w + 1] * u) * v) * k;
            let plain = (d / (0.7 * k).max(1.) + 0.5).clamp(0., 1.);
            let (o, g) = (&object[near], &ground[near]);
            let mut alpha = plain;
            if o[4] > 0. && g[4] > 0. && d.abs() < band {
                let p = &rgb[(y * s.w + x) * 3..][..3];
                let (mut dot, mut size) = (0., 0.);
                for c in 0..3 {
                    dot += (p[c] as f32 - g[c]) * (o[c] - g[c]);
                    size += (o[c] - g[c]).powi(2);
                }
                let clear = size / (size + 1.5 * (o[3] + g[3]) + 150.);
                let t = ((clear - 0.45) / 0.35).clamp(0., 1.);
                // Trust fades toward the rim of the band, so the matte never jumps there.
                let rim = ((band - d.abs()) / (band * 0.4)).clamp(0., 1.);
                let trust = t * t * (3. - 2. * t) * rim;
                let mix = ((dot / size.max(1.) - 0.06) / 0.88).clamp(0., 1.);
                alpha += (mix - alpha) * trust;
            }
            out[y * s.w + x] = alpha;
        }
    }
}
