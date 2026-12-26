//! Drawing the corrected picture. Four by four samples per pixel keep it sharp.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// Where each output pixel comes from, in pixels from the middle: x' = m0 x + m1 y + m2, y' = m3 x + m4 y + m5.
#[derive(Clone, Copy, Debug)]
pub struct Map(pub [f64; 6]);

/// Size of one plane, and how much coarser it is than the brightness plane in square pixels.
#[derive(Clone, Copy)]
pub struct Shape {
    pub w: usize,
    pub h: usize,
    pub sx: f64,
    pub sy: f64,
}

const STEPS: usize = 256;

/// Catmull-Rom weights for each fraction of a pixel.
pub fn table() -> Vec<[f32; 4]> {
    (0..=STEPS).map(|i| {
        let t = i as f32 / STEPS as f32;
        [
            ((-0.5 * t + 1.) * t - 0.5) * t,
            (1.5 * t - 2.5) * t * t + 1.,
            ((-1.5 * t + 2.) * t + 0.5) * t,
            (0.5 * t - 0.5) * t * t,
        ]
    }).collect()
}

pub trait Sample: Copy + Send + Sync {
    const SIZE: usize;
    const TOP: f32;
    fn read(b: &[u8]) -> f32;
    fn write(v: i32, b: &mut [u8]);
    /// Four neighbours as four small whole numbers.
    #[cfg(target_arch = "x86_64")]
    fn four(b: &[u8]) -> __m128i;
}
#[derive(Clone, Copy)]
pub struct Eight;
#[derive(Clone, Copy)]
pub struct Ten;
impl Sample for Eight {
    const SIZE: usize = 1;
    const TOP: f32 = 255.;
    #[inline(always)]
    fn read(b: &[u8]) -> f32 {
        b[0] as f32
    }
    #[inline(always)]
    fn write(v: i32, b: &mut [u8]) {
        b[0] = v as u8;
    }
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn four(b: &[u8]) -> __m128i {
        let v = i32::from_le_bytes(b[..4].try_into().unwrap());
        // SAFETY: every x86-64 processor has SSE2, and only values are passed, no pointers.
        unsafe { _mm_unpacklo_epi8(_mm_cvtsi32_si128(v), _mm_setzero_si128()) }
    }
}
impl Sample for Ten {
    const SIZE: usize = 2;
    const TOP: f32 = 1023.;
    #[inline(always)]
    fn read(b: &[u8]) -> f32 {
        u16::from_le_bytes([b[0], b[1]]) as f32
    }
    #[inline(always)]
    fn write(v: i32, b: &mut [u8]) {
        b[..2].copy_from_slice(&(v as u16).to_le_bytes());
    }
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn four(b: &[u8]) -> __m128i {
        let v = i64::from_le_bytes(b[..8].try_into().unwrap());
        // SAFETY: every x86-64 processor has SSE2, and only values are passed, no pointers.
        unsafe { _mm_cvtsi64_si128(v) }
    }
}

/// The weighted sum of a four by four block whose first sample is at `start`.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn block<S: Sample>(from: &[u8], start: usize, line: usize, wx: &[f32; 4], wy: &[f32; 4]) -> f32 {
    let whole = |w: f32| (w * 8192.) as i32;
    let pair = |i: usize| (whole(wy[i]) & 0xffff) | (whole(wy[i + 1]) << 16);
    let row = |j: usize| S::four(&from[start + j * line..]);
    let (a, b, c, d) = (row(0), row(1), row(2), row(3));
    // SAFETY: every x86-64 processor has SSE2, and only values are passed, no pointers.
    unsafe {
        let top = _mm_madd_epi16(_mm_unpacklo_epi16(a, b), _mm_set1_epi32(pair(0)));
        let low = _mm_madd_epi16(_mm_unpacklo_epi16(c, d), _mm_set1_epi32(pair(2)));
        let v = _mm_mul_ps(_mm_cvtepi32_ps(_mm_add_epi32(top, low)), _mm_setr_ps(wx[0], wx[1], wx[2], wx[3]));
        let v = _mm_add_ps(v, _mm_movehl_ps(v, v));
        _mm_cvtss_f32(_mm_add_ss(v, _mm_shuffle_ps::<1>(v, v))) / 8192.
    }
}
#[cfg(not(target_arch = "x86_64"))]
fn block<S: Sample>(from: &[u8], start: usize, line: usize, wx: &[f32; 4], wy: &[f32; 4]) -> f32 {
    (0..4).map(|j| (0..4).map(|i| S::read(&from[start + j * line + i * S::SIZE..]) * wx[i]).sum::<f32>() * wy[j]).sum()
}

fn rows<S: Sample>(from: &[u8], out: &mut [u8], first: usize, s: Shape, m: &[f64; 6], weights: &[[f32; 4]]) {
    let (cx, cy) = ((s.w - 1) as f64 / 2., (s.h - 1) as f64 / 2.);
    let line = s.w * S::SIZE;
    for (k, row) in out.chunks_exact_mut(line).enumerate() {
        let y = ((first + k) as f64 - cy) * s.sy;
        // Fixed point keeps a long row exact and fast.
        let unit = (1u64 << 32) as f64;
        let x0 = -cx * s.sx;
        let mut fx = (((m[0] * x0 + m[1] * y + m[2]) / s.sx + cx) * unit) as i64;
        let mut fy = (((m[3] * x0 + m[4] * y + m[5]) / s.sy + cy) * unit) as i64;
        let (dx, dy) = ((m[0] * unit) as i64, (m[3] * s.sx / s.sy * unit) as i64);
        for pixel in row.chunks_exact_mut(S::SIZE) {
            let (ix, iy) = ((fx >> 32) as isize, (fy >> 32) as isize);
            let wx = &weights[((fx & 0xffff_ffff) >> 24) as usize];
            let wy = &weights[((fy & 0xffff_ffff) >> 24) as usize];
            let mut sum = 0f32;
            if ix >= 1 && iy >= 1 && ix + 2 < s.w as isize && iy + 2 < s.h as isize {
                let start = ((iy as usize - 1) * s.w + ix as usize - 1) * S::SIZE;
                sum = block::<S>(from, start, line, wx, wy);
            } else {
                for (j, w) in wy.iter().enumerate() {
                    let y = (iy - 1 + j as isize).clamp(0, s.h as isize - 1) as usize;
                    for (i, v) in wx.iter().enumerate() {
                        let x = (ix - 1 + i as isize).clamp(0, s.w as isize - 1) as usize;
                        sum += S::read(&from[(y * s.w + x) * S::SIZE..]) * w * v;
                    }
                }
            }
            S::write((sum + 0.5).clamp(0., S::TOP) as i32, pixel);
            fx += dx;
            fy += dy;
        }
    }
}

/// Draw one plane with a few threads.
pub fn plane<S: Sample>(from: &[u8], out: &mut [u8], s: Shape, map: &Map, weights: &[[f32; 4]], threads: usize) {
    let count = s.h.div_ceil(threads.max(1));
    std::thread::scope(|scope| {
        for (i, part) in out.chunks_mut(count * s.w * S::SIZE).enumerate() {
            scope.spawn(move || rows::<S>(from, part, i * count, s, &map.0, weights));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standing_still_changes_nothing() {
        let s = Shape { w: 32, h: 20, sx: 1., sy: 1. };
        let from: Vec<u8> = (0..640u32).map(|i| (i * 37 % 251) as u8).collect();
        let mut out = vec![0; 640];
        plane::<Eight>(&from, &mut out, s, &Map([1., 0., 0., 0., 1., 0.]), &table(), 3);
        assert_eq!(from, out);
        plane::<Eight>(&from, &mut out, s, &Map([1., 0., 3., 0., 1., 2.]), &table(), 3);
        assert_eq!(out[5 * 32 + 6], from[7 * 32 + 9]);
    }

    #[test]
    #[ignore = "speed only"]
    fn speed() {
        let s = Shape { w: 1920, h: 1080, sx: 1., sy: 1. };
        let from: Vec<u8> = (0..1920 * 1080u32).map(|i| (i * 37 % 251) as u8).collect();
        let (mut out, table) = (vec![0; from.len()], table());
        for threads in [1, 4] {
            let clock = std::time::Instant::now();
            for _ in 0..10 {
                plane::<Eight>(&from, &mut out, s, &Map([0.95, 0.01, 3.3, -0.01, 0.95, 2.1]), &table, threads);
            }
            println!("1080p brightness with {threads} threads {:.2} ms", clock.elapsed().as_secs_f64() * 100.);
        }
    }
}
