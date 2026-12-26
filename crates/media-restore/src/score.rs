//! Compare a result with a clean reference: PSNR, SSIM and flicker.
use crate::frame::{gather, Frame, Plane};

/// Mean squared error in 8-bit steps.
pub fn error(a: &Plane, b: &Plane, unit: f64) -> f64 {
    let sum: u64 = a.px.iter().zip(&b.px).map(|(x, y)| (x.abs_diff(*y) as u64).pow(2)).sum();
    sum as f64 / a.px.len() as f64 / (unit * unit)
}

pub fn psnr(error: f64) -> f64 {
    10. * (255. * 255. / error.max(1e-10)).log10()
}

/// Mean SSIM of 8 by 8 windows every 4 pixels, on brightness.
pub fn ssim(a: &Plane, b: &Plane, unit: f64, threads: usize) -> f64 {
    let rows = (a.h - 8) / 4 + 1;
    let cols = (a.w - 8) / 4 + 1;
    let (c1, c2) = ((0.01f64 * 255.).powi(2), (0.03f64 * 255.).powi(2));
    let list = gather(threads, rows, |r| {
        let mut total = 0.;
        for c in 0..cols {
            let (mut sa, mut sb, mut aa, mut bb, mut ab) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in 0..8 {
                let at = (r * 4 + y) * a.w + c * 4;
                for (x, y) in a.px[at..at + 8].iter().zip(&b.px[at..at + 8]) {
                    let (x, y) = (*x as u64, *y as u64);
                    sa += x;
                    sb += y;
                    aa += x * x;
                    bb += y * y;
                    ab += x * y;
                }
            }
            let (ma, mb) = (sa as f64 / 64. / unit, sb as f64 / 64. / unit);
            let u = unit * unit * 64.;
            let (va, vb, co) = (aa as f64 / u - ma * ma, bb as f64 / u - mb * mb, ab as f64 / u - ma * mb);
            total += (2. * ma * mb + c1) * (2. * co + c2) / ((ma * ma + mb * mb + c1) * (va + vb + c2));
        }
        total / cols as f64
    });
    list.iter().sum::<f64>() / rows as f64
}

/// How differently two videos change from one frame to the next, in 8-bit steps.
/// Movement that both share cancels out, so what is left is shimmer.
pub fn flicker(a: (&Plane, &Plane), b: (&Plane, &Plane), unit: f64) -> f64 {
    let sum: u64 = a.0.px.iter().zip(&a.1.px).zip(b.0.px.iter().zip(&b.1.px))
        .map(|((p, q), (r, s))| ((*q as i64 - *p as i64) - (*s as i64 - *r as i64)).unsigned_abs().pow(2)).sum();
    sum as f64 / a.0.px.len() as f64 / (unit * unit)
}

/// Running totals over a clip.
#[derive(Default, Clone)]
pub struct Score {
    frames: usize,
    luma: f64,
    color: f64,
    ssim: f64,
    worst: Option<f64>,
    moves: f64,
    color_moves: f64,
    last: Option<(Frame, Frame)>,
}

impl Score {
    pub fn add(&mut self, reference: &Frame, result: &Frame, unit: f64, threads: usize) {
        let e = error(&reference.planes[0], &result.planes[0], unit);
        let color = reference.planes.iter().zip(&result.planes).skip(1);
        self.color += color.map(|(a, b)| error(a, b, unit)).sum::<f64>() / 2.;
        self.luma += e;
        self.worst = Some(self.worst.unwrap_or(f64::MAX).min(psnr(e)));
        self.ssim += ssim(&reference.planes[0], &result.planes[0], unit, threads);
        if let Some((a, b)) = &self.last {
            let move_of = |i: usize| flicker((&a.planes[i], &reference.planes[i]), (&b.planes[i], &result.planes[i]), unit);
            self.moves += move_of(0);
            self.color_moves += (1..reference.planes.len()).map(move_of).sum::<f64>() / 2.;
        }
        self.frames += 1;
        self.last = Some((reference.clone(), result.clone()));
    }
    pub fn frames(&self) -> usize {
        self.frames
    }
    pub fn psnr(&self) -> f64 {
        psnr(self.luma / self.frames.max(1) as f64)
    }
    /// The two color planes, which PSNR and SSIM of brightness say nothing about.
    pub fn psnr_color(&self) -> f64 {
        psnr(self.color / self.frames.max(1) as f64)
    }
    pub fn identical(&self) -> bool {
        self.luma + self.color == 0.
    }
    pub fn worst(&self) -> f64 {
        self.worst.unwrap_or(0.)
    }
    pub fn ssim(&self) -> f64 {
        self.ssim / self.frames.max(1) as f64
    }
    pub fn flicker(&self) -> f64 {
        (self.moves / (self.frames.max(2) - 1) as f64).sqrt()
    }
    pub fn flicker_color(&self) -> f64 {
        (self.color_moves / (self.frames.max(2) - 1) as f64).sqrt()
    }
}
