//! Careful deblurring. The blur is measured, undone in small steps, and every pixel is
//! kept within the range of its neighbors, so edges get steeper but never grow halos.
use crate::frame::{pieces, quick, Plane};

fn kernel(sigma: f32) -> Vec<f32> {
    let reach = (sigma * 3.).ceil().max(1.) as i32;
    let list: Vec<f32> = (-reach..=reach).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let sum: f32 = list.iter().sum();
    list.into_iter().map(|v| v / sum).collect()
}

quick! {
/// Gaussian blur of a plane of numbers, with the edge repeated.
pub fn blur(src: &[f32], w: usize, sigma: f32, threads: usize) -> Vec<f32> {
    let k = kernel(sigma);
    let (reach, h) = (k.len() / 2, src.len() / w);
    let mut mid = vec![0f32; src.len()];
    pieces(threads, &mut mid, w * 16, |band, rows| {
        for (i, out) in rows.chunks_mut(w).enumerate() {
            let y = band * 16 + i;
            for (j, k) in k.iter().enumerate() {
                let from = (y + j).saturating_sub(reach).min(h - 1);
                for (o, v) in out.iter_mut().zip(&src[from * w..][..w]) {
                    *o += k * v;
                }
            }
        }
    });
    let mut out = vec![0f32; src.len()];
    pieces(threads, &mut out, w * 16, |band, rows| {
        let mut wide = vec![0f32; w + 2 * reach];
        for (i, out) in rows.chunks_mut(w).enumerate() {
            let line = &mid[(band * 16 + i) * w..][..w];
            wide[..reach].fill(line[0]);
            wide[reach..reach + w].copy_from_slice(line);
            wide[reach + w..].fill(line[w - 1]);
            for (j, k) in k.iter().enumerate() {
                for (o, v) in out.iter_mut().zip(&wide[j..]) {
                    *o += k * v;
                }
            }
        }
    });
    out
}
}

quick! {
/// Blur beyond that of a well focused picture, in pixels (the sigma of a Gaussian), judged by the
/// sharpest edges. It leans low: undoing too little is harmless, undoing too much is not.
/// Blurring once more by a known amount flattens a sharp edge much more than a soft one.
pub fn measure(p: &Plane, unit: f32, noise: f32, threads: usize) -> Option<f32> {
    let src: Vec<f32> = p.px.iter().map(|v| *v as f32 / unit).collect();
    let more = 1.;
    let soft = blur(&src, p.w, more, threads);
    let slope = |v: &[f32], i: usize| {
        let (x, y) = (v[i + 1] - v[i - 1], v[i + p.w] - v[i - p.w]);
        x.hypot(y) / 2.
    };
    let floor = 6. + 4. * noise;
    let mut widths = Vec::new();
    for y in 3..p.h.saturating_sub(3) {
        for x in 3..p.w - 3 {
            let i = y * p.w + x;
            let s = slope(&src, i);
            if s < floor {
                continue;
            }
            // Only the middle of an edge says how wide it is.
            let (gx, gy) = ((src[i + 1] - src[i - 1]).abs(), (src[i + p.w] - src[i - p.w]).abs());
            let (a, b) = if gx > gy { (i - 1, i + 1) } else { (i - p.w, i + p.w) };
            if slope(&src, a) > s || slope(&src, b) > s {
                continue;
            }
            let ratio = s / slope(&soft, i).max(0.01);
            if ratio > 1.02 {
                // A step keeps rising or falling on both sides. A thin line turns back, and
                // loses the square of what a step does when blurred.
                let next = i.abs_diff(b);
                let up = (src[b] - src[a]).signum();
                let step = (0..6).all(|k| (src[i + (k + 1) * next - 3 * next] - src[i + k * next - 3 * next]) * up > -(0.8 + noise));
                widths.push(more / if step { ratio * ratio - 1. } else { ratio - 1. }.sqrt());
            }
        }
    }
    if widths.len() < 40 {
        return None;
    }
    let k = widths.len() / 4;
    let found = *widths.select_nth_unstable_by(k, f32::total_cmp).1;
    // Set by blurring photographs by known amounts.
    Some(((found - 0.5) * 2.).max(0.))
}
}

quick! {
/// Undo a blur of `width` pixels. `noise` is what the picture still holds, in 8-bit steps.
pub fn deblur(p: &Plane, width: f32, amount: f32, noise: f32, unit: f32, top: f32, threads: usize) -> Plane {
    let extra = width.min(2.5);
    if amount <= 0. || extra < 0.25 {
        return p.clone();
    }
    let src: Vec<f32> = p.px.iter().map(|v| *v as f32).collect();
    let mut now = src.clone();
    // A wide blur needs more passes. The last one counts in part, so a small change in width
    // from frame to frame never shows as a jump.
    let passes = (4. * extra * extra).clamp(4., 8.);
    for pass in 0..passes.ceil() as usize {
        let part = (passes - pass as f32).min(1.);
        let again = blur(&now, p.w, extra, threads);
        let (src, again) = (&src, &again);
        pieces(threads, &mut now, p.w * 16, |band, rows| {
            let from = band * 16 * p.w;
            for (i, v) in rows.iter_mut().enumerate() {
                *v += part * (src[from + i] - again[from + i]);
            }
        });
    }
    let gate = (1.5 * noise + 0.6) * unit;
    let mut out = Plane::new(p.w, p.h);
    pieces(threads, &mut out.px, p.w * 16, |band, rows| {
        // Two spare columns on each side repeat the edge.
        let (mut small, mut large) = (vec![0u16; p.w + 4], vec![0u16; p.w + 4]);
        for (i, row) in rows.chunks_mut(p.w).enumerate() {
            let y = band * 16 + i;
            let around = [-2, -1, 0, 1, 2].map(|d| p.row(y as isize + d));
            let near = [around[1], around[2], around[3]];
            for x in 0..p.w {
                small[x + 2] = around.iter().map(|r| r[x]).min().unwrap();
                large[x + 2] = around.iter().map(|r| r[x]).max().unwrap();
            }
            for list in [&mut small, &mut large] {
                let (a, b) = (list[2], list[p.w + 1]);
                list[..2].fill(a);
                list[p.w + 2..].fill(b);
            }
            for (x, o) in row.iter_mut().enumerate() {
                let (low, high) = (*small[x..x + 5].iter().min().unwrap(), *large[x..x + 5].iter().max().unwrap());
                let v = src[y * p.w + x];
                // A blurred line or dot lost height, so it may rise above its neighbors again.
                // Next to a plain edge nothing may, or a halo would show.
                let (left, right) = (x.saturating_sub(1), (x + 1).min(p.w - 1));
                let (mut peak, mut dip) = (0f32, 0f32);
                for (a, b) in [(near[1][left], near[1][right]), (near[0][x], near[2][x]), (near[0][left], near[2][right]), (near[0][right], near[2][left])] {
                    let (a, b) = (a as f32, b as f32);
                    peak = peak.max(v - a.max(b));
                    dip = dip.max(a.min(b) - v);
                }
                let more = |v: f32| 3. * (v - gate).max(0.);
                let (low, high) = (low as f32 - more(dip), high as f32 + more(peak));
                // Differences the size of the noise are not detail.
                let room = high - low;
                let change = (now[y * p.w + x] - v) * amount * (room * room / (room * room + 16. * gate * gate));
                *o = ((v + change).clamp(low, high) + 0.5).clamp(0., top) as u16;
            }
        }
    });
    out
}
}
