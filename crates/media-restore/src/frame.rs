//! Pictures in memory, and small helpers for working on them in parallel.
use std::sync::Mutex;

#[derive(Clone, PartialEq)]
pub struct Plane {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u16>,
}

impl Plane {
    pub fn new(w: usize, h: usize) -> Plane {
        Plane { w, h, px: vec![0; w * h] }
    }
    pub fn row(&self, y: isize) -> &[u16] {
        &self.px[y.clamp(0, self.h as isize - 1) as usize * self.w..][..self.w]
    }
}

/// Planes in Y, U, V order. Samples keep the depth of the file.
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub planes: Vec<Plane>,
}

/// How a picture is stored between FFmpeg and this program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub w: usize,
    pub h: usize,
    /// Chroma is this many times smaller, or 0 when there is none.
    pub sx: usize,
    pub sy: usize,
    pub depth: u32,
}

impl Layout {
    pub fn sizes(&self) -> Vec<(usize, usize)> {
        let mut list = vec![(self.w, self.h)];
        if self.sx > 0 {
            let c = (self.w.div_ceil(self.sx), self.h.div_ceil(self.sy));
            list.extend([c, c]);
        }
        list
    }
    pub fn name(&self) -> String {
        let base = match (self.sx, self.sy) {
            (0, _) => "gray",
            (1, _) => "yuv444p",
            (2, 1) => "yuv422p",
            _ => "yuv420p",
        };
        if self.depth == 8 { base.into() } else { format!("{base}{}le", self.depth) }
    }
    pub fn bytes(&self) -> usize {
        let each = if self.depth == 8 { 1 } else { 2 };
        self.sizes().iter().map(|s| s.0 * s.1).sum::<usize>() * each
    }
    pub fn unpack(&self, raw: &[u8]) -> Frame {
        let mut at = 0;
        let planes = self.sizes().into_iter().map(|(w, h)| {
            let n = w * h;
            let px = if self.depth == 8 {
                raw[at..at + n].iter().map(|b| *b as u16).collect()
            } else {
                raw[2 * at..2 * (at + n)].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
            };
            at += n;
            Plane { w, h, px }
        }).collect();
        Frame { planes }
    }
    pub fn pack(&self, frame: &Frame, raw: &mut Vec<u8>) {
        raw.clear();
        for p in &frame.planes {
            if self.depth == 8 {
                raw.extend(p.px.iter().map(|v| *v as u8));
            } else {
                raw.extend(p.px.iter().flat_map(|v| v.to_le_bytes()));
            }
        }
    }
    pub fn top(&self) -> f32 {
        ((1u32 << self.depth) - 1) as f32
    }
    /// How many steps of this depth make one 8-bit step.
    pub fn unit(&self) -> f32 {
        (1u32 << (self.depth - 8)) as f32
    }
}

/// Build a function twice: plain, and for processors with AVX2, which most have.
/// Both do the same sums in the same order, so results match on every machine.
macro_rules! quick {
    ($(#[$m:meta])* $v:vis fn $name:ident $(<const $g:ident: usize>)? ($($a:ident: $t:ty),* $(,)?) $(-> $r:ty)? $body:block) => {
        $(#[$m])*
        #[allow(clippy::too_many_arguments)]
        $v fn $name $(<const $g: usize>)? ($($a: $t),*) $(-> $r)? {
            #[allow(clippy::too_many_arguments)]
            fn plain $(<const $g: usize>)? ($($a: $t),*) $(-> $r)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[allow(clippy::too_many_arguments)]
                #[target_feature(enable = "avx2")]
                fn wide $(<const $g: usize>)? ($($a: $t),*) $(-> $r)? $body
                if is_x86_feature_detected!("avx2") {
                    // SAFETY: the processor was just asked whether it has AVX2.
                    return unsafe { wide $(::<$g>)? ($($a),*) };
                }
            }
            plain $(::<$g>)? ($($a),*)
        }
    };
}
pub(crate) use quick;

/// Hand out pieces of `data` of `size` items to a few threads. Work is split the
/// same way for any number of threads, so the result never depends on it.
pub fn pieces<T: Send>(threads: usize, data: &mut [T], size: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    let queue = Mutex::new(data.chunks_mut(size.max(1)).enumerate());
    let next = || queue.lock().unwrap().next();
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(|| while let Some((i, piece)) = next() { work(i, piece) });
        }
        while let Some((i, piece)) = next() {
            work(i, piece)
        }
    });
}

/// Run `make` for each number below `count` and keep the answers in order.
pub fn gather<T: Send>(threads: usize, count: usize, make: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut list: Vec<Option<T>> = (0..count).map(|_| None).collect();
    pieces(threads, &mut list, 1, |i, slot| slot[0] = Some(make(i)));
    list.into_iter().map(Option::unwrap).collect()
}

/// Catmull-Rom weights for each sixteenth of a pixel.
pub fn cubic(phase: usize) -> [f32; 4] {
    let t = phase as f32 / 16.;
    let (t2, t3) = (t * t, t * t * t);
    [(-t + 2. * t2 - t3) / 2., (2. - 5. * t2 + 3. * t3) / 2., (t + 4. * t2 - 3. * t3) / 2., (t3 - t2) / 2.]
}

/// Copy a square block whose corner is at (x, y) in sixteenths of a pixel.
#[inline]
pub fn fetch<const N: usize>(p: &Plane, x: i32, y: i32, out: &mut [[f32; N]; N]) {
    let (ix, iy, fx, fy) = ((x >> 4) as isize, (y >> 4) as isize, (x & 15) as usize, (y & 15) as usize);
    let inside = ix >= 1 && ix as usize + N + 2 <= p.w;
    let line = |row: isize| -> [f32; N] {
        let row = p.row(row);
        let mut wide = [0u16; 24];
        let src: &[u16] = if inside {
            &row[ix as usize - 1..ix as usize + N + 2]
        } else {
            for (k, v) in wide[..N + 3].iter_mut().enumerate() {
                *v = row[(ix - 1 + k as isize).clamp(0, p.w as isize - 1) as usize];
            }
            &wide[..N + 3]
        };
        let mut o = [0f32; N];
        if fx == 0 {
            for (o, v) in o.iter_mut().zip(&src[1..]) {
                *o = *v as f32;
            }
        } else {
            let c = cubic(fx);
            for (k, o) in o.iter_mut().enumerate() {
                *o = c[0] * src[k] as f32 + c[1] * src[k + 1] as f32 + c[2] * src[k + 2] as f32 + c[3] * src[k + 3] as f32;
            }
        }
        o
    };
    if fy == 0 {
        for (k, o) in out.iter_mut().enumerate() {
            *o = line(iy + k as isize);
        }
        return;
    }
    let c = cubic(fy);
    let mut rows = [line(iy - 1), line(iy), line(iy + 1), line(iy + 2)];
    for (k, o) in out.iter_mut().enumerate() {
        for (i, o) in o.iter_mut().enumerate() {
            *o = c[0] * rows[0][i] + c[1] * rows[1][i] + c[2] * rows[2][i] + c[3] * rows[3][i];
        }
        if k + 1 < N {
            rows.rotate_left(1);
            rows[3] = line(iy + k as isize + 3);
        }
    }
}
