//! Noise reduction. The same patch is followed through up to five pictures, the stack is
//! turned into frequencies, and whatever is no stronger than the measured noise is removed.
//! A patch that was followed badly just keeps its noise. It cannot smear or leave a ghost.
use crate::{
    frame::{fetch, pieces, quick, Frame, Plane},
    motion::{Field, STEP},
};

const N: usize = 8;
const BINS: usize = 8;
type Block = [[f32; N]; N];

/// How strong the noise is, in 8-bit steps: by brightness for luma, then one for each chroma plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Noise {
    pub luma: [f32; BINS],
    pub chroma: [f32; 2],
    /// Small things move everywhere, so any noise cannot be told apart from them. The levels are then zero.
    pub busy: bool,
}

impl Noise {
    pub fn flat(level: f32) -> Noise {
        Noise { luma: [level; BINS], chroma: [level; 2], busy: false }
    }
    pub fn mean(&self) -> f32 {
        self.luma.iter().sum::<f32>() / BINS as f32
    }
    fn at(&self, plane: usize, value: f32) -> f32 {
        if plane > 0 {
            return self.chroma[plane - 1];
        }
        let x = (value / 256. * BINS as f32 - 0.5).clamp(0., BINS as f32 - 1.001);
        let i = x as usize;
        self.luma[i] + (self.luma[i + 1] - self.luma[i]) * (x - i as f32)
    }
}

/// Whether what is left in the calmest blocks looks like moving detail instead of noise.
/// Noise is spread evenly over a block. Snow, rain and glitter leave a few strong pixels, and leaves
/// or water leave soft shapes. The limits come from about 100 clips of both kinds. Choppy water passes this check, so `echo` looks at time as well.
fn is_busy(a: &Plane, b: &Plane, field: &Field, calm: &[usize], level: f32, unit: f32) -> bool {
    if level < 2.5 {
        return false;
    }
    let (mut peaks, mut links) = (Vec::new(), Vec::new());
    for i in calm.iter().step_by(calm.len() / 400 + 1) {
        let (x, y, v) = (((i % field.w) * STEP) as i32 * 16 - 64, ((i / field.w) * STEP) as i32 * 16 - 64, field.v[*i]);
        let (mut one, mut two) = ([[0f32; 16]; 16], [[0f32; 16]; 16]);
        fetch(a, x, y, &mut one);
        fetch(b, x + v[0], y + v[1], &mut two);
        let mut d = one;
        d.as_flattened_mut().iter_mut().zip(two.as_flattened()).for_each(|(p, q)| *p = (*p - q) / unit);
        let mean = d.as_flattened().iter().sum::<f32>() / 256.;
        d.as_flattened_mut().iter_mut().for_each(|p| *p -= mean);
        let power = |n: i32| d.as_flattened().iter().map(|p| p.powi(n)).sum::<f32>() / 256.;
        let square = power(2);
        if square < 0.01 {
            // Nothing at all changed here, and real noise leaves no block alone.
            peaks.push(f32::MAX);
            continue;
        }
        peaks.push(power(4) / (square * square));
        let mut link = 0.;
        for r in 0..15 {
            for c in 0..15 {
                link += d[r][c] * (d[r][c + 1] + d[r + 1][c]);
            }
        }
        links.push(link / (2. * 225. * square));
    }
    let middle = |v: &mut Vec<f32>| if v.is_empty() { 0. } else { let k = v.len() / 2; *v.select_nth_unstable_by(k, f32::total_cmp).1 };
    // Even noise has a peak of 3. Compression raises it, but keeps neighbors apart or the level low.
    let (peak, link) = (middle(&mut peaks), middle(&mut links));
    peak > 7. || link > 0.75 || peak > 3.35 && (level > 7. || level > 5. && link > 0.4)
}

/// The value a fifth of the way up. Moving edges and texture sit above it.
fn low(list: &mut [f32]) -> f32 {
    let k = list.len() / 5;
    *list.select_nth_unstable_by(k, f32::total_cmp).1
}

quick! {
/// Measure noise from what stays different after movement has been followed.
/// Detail that moves along cancels out, so texture is not mistaken for noise.
pub fn measure(frame: &Frame, next: &Frame, field: &Field, depth: u32) -> Noise {
    let unit = (1u32 << (depth - 8)) as f32;
    let y = &frame.planes[0];
    let mut bins: Vec<Vec<f32>> = vec![Vec::new(); BINS];
    let mut all = Vec::new();
    let mut cells = Vec::new();
    for gy in 1..field.h.saturating_sub(1) {
        for gx in 1..field.w.saturating_sub(1) {
            let mut sum = 0u32;
            for r in 0..STEP {
                let row = y.row((gy * STEP + r) as isize);
                sum += row[(gx * STEP).min(y.w - 1)..((gx + 1) * STEP).min(y.w)].iter().map(|v| *v as u32).sum::<u32>();
            }
            let mean = sum as f32 / (STEP * STEP) as f32 / unit;
            // Noise is cut off at full black and white, so those parts say nothing.
            if !(20. ..=232.).contains(&mean) {
                continue;
            }
            // Two pictures each bring noise, and moving by part of a pixel softens one of them.
            let level = field.spread[gy * field.w + gx] / 1.32;
            bins[(mean / 256. * BINS as f32) as usize].push(level);
            all.push(level);
            cells.push((level, gy * field.w + gx));
        }
    }
    if all.len() < 30 {
        return Noise::default();
    }
    let whole = low(&mut all) * 1.12;
    let third = cells.len() * 35 / 100;
    cells.select_nth_unstable_by(third, |a, b| a.0.total_cmp(&b.0));
    let mut calm: Vec<usize> = cells[..third].iter().map(|c| c.1).collect();
    calm.sort_unstable();
    if is_busy(y, &next.planes[0], field, &calm, whole / 1.12, unit) {
        return Noise { busy: true, ..Noise::default() };
    }
    let mut luma = [whole; BINS];
    for (l, bin) in luma.iter_mut().zip(&mut bins) {
        if bin.len() >= 150 {
            *l = (low(bin) * 1.08).clamp(whole * 0.5, whole * 2.);
        }
    }
    let mut chroma = [0.; 2];
    for (c, out) in chroma.iter_mut().enumerate().take(frame.planes.len() - 1) {
        let (a, b) = (&frame.planes[c + 1], &next.planes[c + 1]);
        let (sx, sy) = (y.w.div_ceil(a.w), y.h.div_ceil(a.h));
        let mut list = Vec::new();
        let (mut one, mut two) = ([[0f32; N]; N], [[0f32; N]; N]);
        for by in 1..(a.h / N).saturating_sub(1) {
            for bx in 1..(a.w / N).saturating_sub(1) {
                let v = field.at((bx * sx) as isize, (by * sy) as isize);
                let (x, y) = ((bx * N * 16) as i32, (by * N * 16) as i32);
                fetch(a, x, y, &mut one);
                fetch(b, x + v[0] / sx as i32, y + v[1] / sy as i32, &mut two);
                let (mut sum, mut square) = (0f32, 0f32);
                for (p, q) in one.as_flattened().iter().zip(two.as_flattened()) {
                    sum += p - q;
                    square += (p - q) * (p - q);
                }
                let n = (N * N) as f32;
                list.push((square / n - (sum / n) * (sum / n)).max(0.).sqrt());
            }
        }
        if list.len() >= 30 {
            *out = low(&mut list) / 1.32 * 1.15 / unit;
        }
    }
    Noise { luma, chroma, busy: false }
}
}

/// From here on, `echo` means plain noise. Clean water gave up to 0.47 on test clips, and noise 0.5 or more.
/// Film grain and compressed noise lie anywhere below.
pub const SURE: f32 = 0.5;

quick! {
/// How alike the changes from the picture before and from the picture after are, from -1 to 1.
/// Noise is new in every picture, so both changes hold all of this picture's own noise: about 0.5.
/// Strong compression lowers that for weak noise, because it copies parts of the picture before.
/// Waves roll on at a steady pace, so what came between two pictures is close to what went: near 0 or below.
/// Unlike pictures, such as from another shot, also give 0.5, but then one change is larger. Noise changes everything
/// by the same amount each time. The second value tells whether both changes were that even.
pub fn echo(frame: &Frame, before: (&Frame, &Field), after: (&Frame, &Field)) -> Option<(f32, bool)> {
    let plane = &frame.planes[0];
    let (w, h) = (after.1.w, after.1.h);
    let mut cells: Vec<(f32, usize)> = (1..h.saturating_sub(1)).flat_map(|y| (1..w.saturating_sub(1)).map(move |x| y * w + x))
        .map(|i| (before.1.spread[i], after.1.spread[i], i))
        // Where one side changed far less, the picture or its grain was repeated, or an encoder skipped the block. That says nothing.
        .filter(|(p, q, _)| p.min(*q) > 0.3 && p.min(*q) > 0.5 * p.max(*q))
        .map(|(p, q, i)| (p.max(q), i)).collect();
    if cells.len() < 30 {
        return None;
    }
    let mut sides: Vec<f32> = cells.iter().map(|c| before.1.spread[c.1] / after.1.spread[c.1]).collect();
    let k = sides.len() / 2;
    let even = (0.9..1.1).contains(sides.select_nth_unstable_by(k, f32::total_cmp).1);
    let third = cells.len() * 35 / 100;
    cells.select_nth_unstable_by(third, |a, b| a.0.total_cmp(&b.0));
    let mut calm: Vec<usize> = cells[..=third].iter().map(|c| c.1).collect();
    calm.sort_unstable();
    let mut list = Vec::new();
    for i in calm.iter().step_by(calm.len() / 400 + 1) {
        let (x, y) = (((i % w) * STEP) as i32 * 16 - 64, ((i / w) * STEP) as i32 * 16 - 64);
        let mut own = [[0f32; 16]; 16];
        fetch(plane, x, y, &mut own);
        let change = |near: (&Frame, &Field)| {
            let (v, mut d) = (near.1.v[*i], [[0f32; 16]; 16]);
            fetch(&near.0.planes[0], x + v[0], y + v[1], &mut d);
            d.as_flattened_mut().iter_mut().zip(own.as_flattened()).for_each(|(p, q)| *p = q - *p);
            let mean = d.as_flattened().iter().sum::<f32>() / 256.;
            d.as_flattened_mut().iter_mut().for_each(|p| *p -= mean);
            d
        };
        let (a, b) = (change(before), change(after));
        let sum = |p: &[[f32; 16]; 16], q: &[[f32; 16]; 16]| p.as_flattened().iter().zip(q.as_flattened()).map(|(p, q)| p * q).sum::<f32>();
        list.push(sum(&a, &b) / (sum(&a, &a) * sum(&b, &b)).sqrt().max(1e-6));
    }
    let k = list.len() / 2;
    Some((*list.select_nth_unstable_by(k, f32::total_cmp).1, even))
}
}

/// Orthonormal cosine transform of any small size, as rows of weights.
fn cosine<const S: usize>(n: usize) -> [[f32; S]; S] {
    let mut m = [[0f32; S]; S];
    for (k, row) in m.iter_mut().enumerate().take(n) {
        let scale = if k == 0 { (1. / n as f64).sqrt() } else { (2. / n as f64).sqrt() };
        for (i, v) in row.iter_mut().enumerate().take(n) {
            *v = (scale * (std::f64::consts::PI * (2 * i + 1) as f64 * k as f64 / (2 * n) as f64).cos()) as f32;
        }
    }
    m
}

/// The half of the transform that is different for sums and for differences of mirrored rows.
type Half = [[f32; 4]; N];

#[inline]
fn turned(a: &Block) -> Block {
    std::array::from_fn(|r| std::array::from_fn(|c| a[c][r]))
}

/// Transform every column at once.
#[inline]
fn columns(t: &Half, a: &Block) -> Block {
    let mut o = [[0f32; N]; N];
    for i in 0..4 {
        let (p, q) = (&a[i], &a[N - 1 - i]);
        let sum: [f32; N] = std::array::from_fn(|c| p[c] + q[c]);
        let gap: [f32; N] = std::array::from_fn(|c| p[c] - q[c]);
        for k in 0..4 {
            for c in 0..N {
                o[2 * k][c] += t[2 * k][i] * sum[c];
                o[2 * k + 1][c] += t[2 * k + 1][i] * gap[c];
            }
        }
    }
    o
}

#[inline]
fn columns_back(t: &Half, a: &Block) -> Block {
    let mut o = [[0f32; N]; N];
    for i in 0..4 {
        let (mut even, mut odd) = ([0f32; N], [0f32; N]);
        for k in 0..4 {
            for c in 0..N {
                even[c] += t[2 * k][i] * a[2 * k][c];
                odd[c] += t[2 * k + 1][i] * a[2 * k + 1][c];
            }
        }
        for c in 0..N {
            o[i][c] = even[c] + odd[c];
            o[N - 1 - i][c] = even[c] - odd[c];
        }
    }
    o
}

/// Frequencies of a block, on their side, which does not matter for removing noise.
#[inline]
fn forward(t: &Half, a: &Block) -> Block {
    columns(t, &turned(&columns(t, a)))
}
#[inline]
fn backward(t: &Half, a: &Block) -> Block {
    columns_back(t, &turned(&columns_back(t, a)))
}

pub struct Tables {
    space: Half,
    time: Vec<[[f32; 5]; 5]>,
    window: Block,
}

impl Default for Tables {
    fn default() -> Tables {
        let space = cosine::<N>(N);
        let bell = |i: usize| 0.12 + (std::f32::consts::PI * (i as f32 + 0.5) / N as f32).sin();
        let mut window = [[0f32; N]; N];
        for (r, row) in window.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = bell(r) * bell(c);
            }
        }
        Tables { space: space.map(|r| [r[0], r[1], r[2], r[3]]), time: (0..=5).map(cosine::<5>).collect(), window }
    }
}

/// One neighbor in time and how the picture moved to get there.
pub struct Near<'a> {
    pub frame: &'a Frame,
    pub field: &'a Field,
    /// Negative for earlier pictures.
    pub order: i32,
}

/// Clean one picture. `noise` is what to remove, in 8-bit steps.
pub fn clean(t: &Tables, frame: &Frame, near: &[Near], noise: &Noise, depth: u32, threads: usize) -> Frame {
    let unit = (1u32 << (depth - 8)) as f32;
    let top = ((1u32 << depth) - 1) as f32;
    let luma = (frame.planes[0].w, frame.planes[0].h);
    let planes = frame.planes.iter().enumerate().map(|(index, plane)| {
        let (sx, sy) = (luma.0.div_ceil(plane.w) as i32, luma.1.div_ceil(plane.h) as i32);
        if index > 0 && noise.chroma[index - 1] < 0.05 || index == 0 && noise.mean() < 0.05 {
            return plane.clone();
        }
        plane_clean(t, plane, near, index, (sx, sy), noise, unit, top, threads)
    }).collect();
    Frame { planes }
}

#[inline]
fn apart(a: &Block, b: &Block) -> f32 {
    let mut sums = [0f32; N];
    for (p, q) in a.iter().zip(b) {
        for c in 0..N {
            sums[c] += (p[c] - q[c]).abs();
        }
    }
    sums.iter().sum()
}

quick! {
fn plane_clean(t: &Tables, plane: &Plane, near: &[Near], index: usize, shrink: (i32, i32), noise: &Noise, unit: f32, top: f32, threads: usize) -> Plane {
    const HOP: usize = N / 2;
    const BAND: usize = 32;
    let (w, h) = (plane.w, plane.h);
    let mut out = Plane::new(w, h);
    // Each band of rows adds up every block that touches it, so bands never wait for each other.
    pieces(threads, &mut out.px, w * BAND, |band, rows| {
        let (first, count) = (band * BAND, rows.len() / w);
        let mut sum = vec![[0f32; 2]; rows.len()];
        let mut stack = [[[0f32; N]; N]; 5];
        let mut order: Vec<usize> = (0..near.len()).collect();
        order.sort_by_key(|i| near[*i].order);
        let from = first as isize - (N - HOP) as isize;
        for y in (from..(first + count) as isize).step_by(HOP) {
            for x in (-(HOP as isize)..w as isize).step_by(HOP) {
                fetch(plane, x as i32 * 16, y as i32 * 16, &mut stack[0]);
                let own = stack[0];
                let mean = own.as_flattened().iter().sum::<f32>() / (N * N) as f32;
                let level = noise.at(index, mean / unit);
                let sigma = level * unit;
                // Vectors sit on a grid of luma squares. Take the one under the middle of this block.
                let gx = (x + HOP as isize) * shrink.0 as isize / STEP as isize;
                let gy = (y + HOP as isize) * shrink.1 as isize / STEP as isize;
                let (mut n, mut center) = (0, 0);
                let mut placed = false;
                let put = |n: &mut usize, b: Block, stack: &mut [Block; 5]| {
                    stack[*n] = forward(&t.space, &b);
                    *n += 1;
                };
                for i in &order {
                    let r = &near[*i];
                    if r.order > 0 && !placed {
                        center = n;
                        put(&mut n, own, &mut stack);
                        placed = true;
                    }
                    let at = gy.clamp(0, r.field.h as isize - 1) as usize * r.field.w + gx.clamp(0, r.field.w as isize - 1) as usize;
                    // Lost sight of it: leave this picture out.
                    if r.field.spread[at] > 2.2 * noise.at(0, 128.).max(level) + 5. {
                        continue;
                    }
                    let v = r.field.v[at];
                    let mut b = [[0f32; N]; N];
                    fetch(&r.frame.planes[index], x as i32 * 16 + v[0] / shrink.0, y as i32 * 16 + v[1] / shrink.1, &mut b);
                    // In flat areas the search ends up matching the noise itself, which then would not
                    // average out. Follow a movement only when it fits clearly better than none.
                    if v != [0, 0] {
                        let mut still = [[0f32; N]; N];
                        fetch(&r.frame.planes[index], x as i32 * 16, y as i32 * 16, &mut still);
                        if apart(&own, &still) < 1.3 * apart(&own, &b) {
                            b = still;
                        }
                    }
                    put(&mut n, b, &mut stack);
                }
                if !placed {
                    center = n;
                    put(&mut n, own, &mut stack);
                }
                let time = &t.time[n];
                let mut waves = [[[0f32; N]; N]; 5];
                let mut kept = 0u32;
                for (wave, c) in time.iter().zip(&mut waves).take(n) {
                    for (weight, b) in wave.iter().zip(&stack[..n]) {
                        for (p, q) in c.as_flattened_mut().iter_mut().zip(b.as_flattened()) {
                            *p += weight * q;
                        }
                    }
                    kept += c.as_flattened().iter().map(|v| (v.abs() > 2.7 * sigma) as u32).sum::<u32>();
                }
                // Where almost nothing stands out, the few that do are most likely noise too.
                let limit = if kept < (n * N * N / 32) as u32 { 4.5 } else { 2.7 } * sigma;
                let mut result = [[0f32; N]; N];
                kept = 0;
                for (k, (wave, c)) in time.iter().zip(&mut waves).take(n).enumerate() {
                    let dc = c[0][0];
                    for v in c.as_flattened_mut() {
                        let keep = v.abs() > limit;
                        *v = if keep { *v } else { 0. };
                        kept += keep as u32;
                    }
                    if k == 0 {
                        c[0][0] = dc;
                    }
                    for (p, q) in result.as_flattened_mut().iter_mut().zip(c.as_flattened()) {
                        *p += wave[center] * q;
                    }
                }
                let block = backward(&t.space, &result);
                let trust = 1. / kept.max(1) as f32;
                for (r, line) in block.iter().enumerate() {
                    let row = y + r as isize - first as isize;
                    if row < 0 || row as usize >= count {
                        continue;
                    }
                    if x >= 0 && x as usize + N <= w {
                        let s = &mut sum[row as usize * w + x as usize..][..N];
                        for ((s, v), k) in s.iter_mut().zip(line).zip(&t.window[r]) {
                            s[0] += trust * k * v;
                            s[1] += trust * k;
                        }
                        continue;
                    }
                    for (c, v) in line.iter().enumerate() {
                        let col = x + c as isize;
                        if col < 0 || col as usize >= w {
                            continue;
                        }
                        let s = &mut sum[row as usize * w + col as usize];
                        let k = trust * t.window[r][c];
                        s[0] += k * v;
                        s[1] += k;
                    }
                }
            }
        }
        for (o, s) in rows.iter_mut().zip(&sum) {
            *o = (s[0] / s[1] + 0.5).clamp(0., top) as u16;
        }
    });
    out
}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_transform_undoes_itself_and_keeps_energy() {
        let t = Tables::default();
        let a: Block = std::array::from_fn(|r| std::array::from_fn(|c| ((r * 37 + c * 101) % 256) as f32));
        let f = forward(&t.space, &a);
        let energy = |b: &Block| b.iter().flatten().map(|v| v * v).sum::<f32>();
        assert!((energy(&a) / energy(&f) - 1.).abs() < 1e-4);
        for (p, q) in backward(&t.space, &f).iter().flatten().zip(a.iter().flatten()) {
            assert!((p - q).abs() < 0.01, "{p} {q}");
        }
    }
}
