//! Enlarge video. The default keeps edges crisp and then checks itself: shrinking the
//! result must give the original back. That recovers what a plain resize softens, and
//! nothing that was not there.
use crate::{
    frame::{pieces, quick, Frame, Plane},
    job::{self, Common, Plan, View, Work},
    number, Result,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Method {
    Crisp,
    Lanczos,
    Bicubic,
    Pixel,
}

fn weight(m: Method, x: f64) -> f64 {
    let x = x.abs();
    match m {
        Method::Bicubic if x < 1. => 1. - 2.5 * x * x + 1.5 * x * x * x,
        Method::Bicubic if x < 2. => 2. - 4. * x + 2.5 * x * x - 0.5 * x * x * x,
        Method::Crisp | Method::Lanczos if x < 1e-9 => 1.,
        Method::Crisp | Method::Lanczos if x < 3. => {
            let p = std::f64::consts::PI * x;
            3. * p.sin() * (p / 3.).sin() / (p * p)
        }
        _ => 0.,
    }
}

/// For each output position, the first input sample and its weights.
pub struct Axis {
    from: Vec<i32>,
    weights: Vec<f32>,
    taps: usize,
    len: usize,
}

impl Axis {
    /// `shift` moves the sampling point, in input samples.
    pub fn new(input: usize, output: usize, m: Method, shift: f64) -> Axis {
        let scale = output as f64 / input as f64;
        // Shrinking widens the filter, so fine detail is averaged instead of skipped.
        let stretch = (1. / scale).max(1.);
        let reach = if m == Method::Bicubic { 2. } else { 3. } * stretch;
        let taps = (2. * reach).ceil() as usize;
        let (mut from, mut weights) = (Vec::new(), Vec::new());
        for o in 0..output {
            let at = (o as f64 + 0.5) / scale - 0.5 + shift;
            let first = (at - reach).floor() as i32 + 1;
            let row: Vec<f64> = (0..taps as i32).map(|k| weight(m, ((first + k) as f64 - at) / stretch)).collect();
            let sum: f64 = row.iter().sum();
            from.push(first);
            weights.extend(row.iter().map(|w| (w / sum) as f32));
        }
        Axis { from, weights, taps, len: input }
    }
}

/// One row with a number of weights known in advance, which is much quicker.
#[inline]
fn line_of<const T: usize>(wide: &[f32], axis: &Axis, pad: usize, out: &mut [f32]) {
    let last = (wide.len() - T) as i32;
    for (o, (from, c)) in out.iter_mut().zip(axis.from.iter().zip(axis.weights.as_chunks::<T>().0)) {
        let at = (from + pad as i32).clamp(0, last) as usize;
        let v: &[f32; T] = wide[at..at + T].try_into().unwrap();
        let mut sum = 0.;
        for k in 0..T {
            sum += v[k] * c[k];
        }
        *o = sum;
    }
}

quick! {
/// Resize rows of numbers in both directions.
pub fn resize(src: &[f32], across: &Axis, down: &Axis, threads: usize) -> Vec<f32> {
    let (w, h) = (across.len, down.len);
    let (tw, th) = (across.from.len(), down.from.len());
    let mut mid = vec![0f32; w * th];
    pieces(threads, &mut mid, w * 8, |band, rows| {
        for (i, out) in rows.chunks_mut(w).enumerate() {
            let o = band * 8 + i;
            for (k, c) in down.weights[o * down.taps..][..down.taps].iter().enumerate() {
                let y = (down.from[o] + k as i32).clamp(0, h as i32 - 1) as usize;
                for (o, v) in out.iter_mut().zip(&src[y * w..][..w]) {
                    *o += c * v;
                }
            }
        }
    });
    let mut out = vec![0f32; tw * th];
    let pad = across.taps + 1;
    pieces(threads, &mut out, tw * 8, |band, rows| {
        let mut wide = vec![0f32; w + 2 * pad];
        for (i, out) in rows.chunks_mut(tw).enumerate() {
            let line = &mid[(band * 8 + i) * w..][..w];
            wide[..pad].fill(line[0]);
            wide[pad..pad + w].copy_from_slice(line);
            wide[pad + w..].fill(line[w - 1]);
            match across.taps {
                4 => line_of::<4>(&wide, across, pad, out),
                6 => line_of::<6>(&wide, across, pad, out),
                8 => line_of::<8>(&wide, across, pad, out),
                _ => {
                    for (o, (from, c)) in out.iter_mut().zip(across.from.iter().zip(across.weights.chunks_exact(across.taps))) {
                        let at = (from + pad as i32).clamp(0, (wide.len() - across.taps) as i32) as usize;
                        *o = wide[at..at + across.taps].iter().zip(c).map(|(v, c)| v * c).sum();
                    }
                }
            }
        }
    });
    out
}
}

quick! {
/// Round to whole samples. With `limit`, stay near the range of the closest source pixels,
/// so edges do not ring.
fn settle(big: &[f32], p: &Plane, limit: bool, top: f32, out: &mut Plane, threads: usize) {
    let (w, h) = (out.w, out.h);
    let under = |o: usize, input: usize, output: usize| ((o as f32 + 0.5) * input as f32 / output as f32 - 0.5).floor() as i32;
    // One more cell than there are samples: the first sits half outside.
    let cells: Vec<usize> = (0..w).map(|x| (under(x, p.w, w) + 1) as usize).collect();
    pieces(threads, &mut out.px, w * 8, |band, rows| {
        let mut at = i32::MIN;
        let (mut low, mut high) = (vec![0f32; p.w + 1], vec![0f32; p.w + 1]);
        let (mut small, mut large) = (vec![0u16; p.w + 4], vec![0u16; p.w + 4]);
        for (i, row) in rows.chunks_mut(w).enumerate() {
            let y = band * 8 + i;
            let line = &big[y * w..][..w];
            if !limit {
                for (o, v) in row.iter_mut().zip(line) {
                    *o = (v + 0.5).clamp(0., top) as u16;
                }
                continue;
            }
            let sy = under(y, p.h, h);
            if sy != at {
                at = sy;
                let near = [-1, 0, 1, 2].map(|d| p.row((sy + d) as isize));
                for x in 0..p.w {
                    small[x + 2] = near[0][x].min(near[1][x]).min(near[2][x]).min(near[3][x]);
                    large[x + 2] = near[0][x].max(near[1][x]).max(near[2][x]).max(near[3][x]);
                }
                for list in [&mut small, &mut large] {
                    let (a, b) = (list[2], list[p.w + 1]);
                    list[..2].fill(a);
                    list[p.w + 2..].fill(b);
                }
                for x in 0..p.w + 1 {
                    let a = small[x].min(small[x + 1]).min(small[x + 2]).min(small[x + 3]) as f32;
                    let b = large[x].max(large[x + 1]).max(large[x + 2]).max(large[x + 3]) as f32;
                    let slack = (b - a) * 0.06;
                    (low[x], high[x]) = (a - slack, b + slack);
                }
            }
            for ((o, v), c) in row.iter_mut().zip(line).zip(&cells) {
                *o = (v.clamp(low[*c], high[*c]) + 0.5).clamp(0., top) as u16;
            }
        }
    });
}
}

struct Scaler {
    up: (Axis, Axis),
    back: Option<(Axis, Axis, Axis, Axis)>,
}

impl Scaler {
    fn new(from: (usize, usize), to: (usize, usize), m: Method, left: bool) -> Scaler {
        // Chroma of 4:2:0 and 4:2:2 video sits on the left luma sample, a quarter sample off center.
        let shift = |a: usize, b: usize| if left { 0.25 - 0.25 * a as f64 / b as f64 } else { 0. };
        let make = |a: (usize, usize), b: (usize, usize), m| (Axis::new(a.0, b.0, m, -shift(a.0, b.0)), Axis::new(a.1, b.1, m, 0.));
        let back = (m == Method::Crisp).then(|| {
            let (a, b) = make(to, from, Method::Bicubic);
            let (c, d) = make(from, to, Method::Bicubic);
            (a, b, c, d)
        });
        Scaler { up: make(from, to, m), back }
    }
}

pub struct Upscale {
    pub method: Method,
    /// How much of the self-check to apply, from 0 to 1.
    pub detail: f32,
    scalers: Vec<Scaler>,
    sizes: Vec<(usize, usize)>,
    top: f32,
    threads: usize,
}

impl Upscale {
    pub fn new(from: crate::frame::Layout, to: (usize, usize), method: Method, detail: f32, left: bool, threads: usize) -> Upscale {
        let target = crate::frame::Layout { w: to.0, h: to.1, ..from };
        let scalers = from.sizes().into_iter().zip(target.sizes()).enumerate()
            .map(|(i, (a, b))| Scaler::new(a, b, method, left && i > 0 && from.sx == 2)).collect();
        Upscale { method, detail, scalers, sizes: target.sizes(), top: from.top(), threads }
    }
    pub fn enlarge(&self, frame: &Frame) -> Frame {
        let planes = frame.planes.iter().enumerate().map(|(i, p)| self.plane(p, i)).collect();
        Frame { planes }
    }
    fn plane(&self, p: &Plane, index: usize) -> Plane {
        let (w, h) = self.sizes[index];
        let mut out = Plane::new(w, h);
        if self.method == Method::Pixel {
            pieces(self.threads, &mut out.px, w, |y, row| {
                let src = p.row((y * p.h / h) as isize);
                for (x, o) in row.iter_mut().enumerate() {
                    *o = src[x * p.w / w];
                }
            });
            return out;
        }
        let s = &self.scalers[index];
        let src: Vec<f32> = p.px.iter().map(|v| *v as f32).collect();
        let mut big = resize(&src, &s.up.0, &s.up.1, self.threads);
        if let Some((dx, dy, ux, uy)) = &s.back {
            for _ in 0..3 {
                let small = resize(&big, dx, dy, self.threads);
                // A miss of less than one step is only the source's own rounding, not detail.
                let miss: Vec<f32> = src.iter().zip(&small).map(|(a, b)| (a - b - (a - b).clamp(-0.75, 0.75)) * self.detail).collect();
                for (b, m) in big.iter_mut().zip(resize(&miss, ux, uy, self.threads)) {
                    *b += m;
                }
            }
        }
        let limit = self.method == Method::Crisp;
        settle(&big, p, limit, self.top, &mut out, self.threads);
        out
    }
}

impl Work for Upscale {
    fn reach(&self) -> (usize, usize) {
        (0, 0)
    }
    fn make(&mut self, view: &View, i: usize, _part: f64) -> Result<(Frame, Value)> {
        Ok((self.enlarge(view.frame(i)), Value::Null))
    }
}

pub fn run(folder: &Path, config: &Value) -> Result<Value> {
    job::with_source(folder, config, |src| {
        let common = Common::read(config, src, &["scale", "height", "method", "detail"])?;
        let method = match config["method"].as_str() {
            None if config["method"].is_null() => Method::Crisp,
            Some("crisp") => Method::Crisp,
            Some("lanczos") => Method::Lanczos,
            Some("bicubic") => Method::Bicubic,
            Some("pixel") => Method::Pixel,
            _ => return Err("method must be crisp, lanczos, bicubic or pixel".into()),
        };
        let (w, h) = (src.layout.w, src.layout.h);
        let scale = match (config["scale"].is_null(), config["height"].is_null()) {
            (false, false) => return Err("Set scale or height, not both".into()),
            (_, false) => number(config, "height", 0., 64., 8192.)? / if src.tags.turn.sideways() { w } else { h } as f64,
            _ => number(config, "scale", 2., 1., 8.)?,
        };
        if scale <= 1. {
            return Err("The new size must be larger than the original".into());
        }
        if method == Method::Pixel && scale.fract() != 0. {
            return Err("Pixel art needs a whole number, such as 2 or 3, or its pixels come out uneven".into());
        }
        let even = |v: usize| ((v as f64 * scale / 2.).round() as usize * 2).max(2);
        let (tw, th) = (even(w), even(h));
        if tw <= w || th <= h {
            return Err("The new size must be larger than the original".into());
        }
        if tw > 8192 || th > 8192 {
            return Err("The new size is too large. Neither side can pass 8192 pixels.".into());
        }
        let left = !matches!(src.tags.color("chroma_location"), Some("center" | "top" | "bottom"));
        let detail = number(config, "detail", 1., 0., 1.)? as f32;
        let mut work = Upscale::new(src.layout, (tw, th), method, detail, left, common.threads);
        let plan = Plan::same(src, job::sized(common.style(src), tw, th), "upscaled");
        let mut r = job::run(folder, config, src, &common, &plan, &mut work)?.fields;
        let mut advice = Vec::new();
        if scale > 2.05 && method != Method::Pixel {
            advice.push("Past 2 times, a classic resize stays soft because the detail is not in the file. A learned model would look sharper, but it guesses.");
        }
        if src.tags.color("colorspace").is_none() && h < 720 && th >= 720 {
            advice.push("The original does not say which color standard it uses. Some players guess from the size, so check colors in the enlarged video.");
        }
        r["preset"] = json!("upscale");
        r["method"] = json!(format!("{method:?}").to_lowercase());
        r["source_size"] = json!([w, h]);
        r["advice"] = json!(advice);
        r["generative"] = json!(false);
        r["review_required"] = json!(true);
        Ok(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_keeps_flat_areas_and_position() {
        for m in [Method::Lanczos, Method::Bicubic] {
            let flat = resize(&[100.; 80 * 40], &Axis::new(80, 160, m, 0.), &Axis::new(40, 80, m, 0.), 2);
            assert!(flat.iter().all(|v| (v - 100.).abs() < 0.01));
            // A ramp stays a ramp, in the same place.
            let ramp: Vec<f32> = (0..80 * 40).map(|i| (i % 80) as f32).collect();
            let big = resize(&ramp, &Axis::new(80, 160, m, 0.), &Axis::new(40, 80, m, 0.), 2);
            for x in 20..140 {
                let want = (x as f32 + 0.5) / 2. - 0.5;
                assert!((big[160 * 10 + x] - want).abs() < 0.03, "{m:?} {x}");
            }
        }
    }
}
