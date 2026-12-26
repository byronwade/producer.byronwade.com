//! One pass over the finished picture. It keeps a small summary of each shot, never the whole film.
use crate::{edit::Edit, picture::{self, Picture}, Result};
use std::path::{Path, PathBuf};

/// Wide enough for a prop, small enough for a feature film.
pub const WIDE: usize = 320;
const SAMPLES: usize = 7;
const SIGN: (usize, usize) = (16, 9);
const FINE: (usize, usize) = (32, 18);
/// Blocks for movement, on a picture of half the size.
const BLOCK: usize = 8;
const COLORS: usize = 64;

/// What one shot looks like while nothing in it moves, and how things move in it.
#[derive(Default)]
pub struct Look {
    /// The middle value of each point over the shot.
    pub picture: Option<Picture>,
    /// How far each point strays from that and its neighbors, 0 to 255.
    pub restless: Vec<u8>,
    pub samples: usize,
    pub steps: Vec<Step>,
    /// Colors of what moves.
    pub colors: Vec<f32>,
}
/// Movement between two frames, with the camera's own movement taken away.
#[derive(Clone, Copy)]
pub struct Step {
    pub at: f64,
    /// Share of the picture that moves on its own.
    pub share: f32,
    /// Sideways movement of that part, in picture widths each second.
    pub across: f32,
}

#[derive(Default)]
pub struct Watched {
    pub w: usize,
    pub h: usize,
    pub frames: usize,
    pub looks: Vec<Look>,
    signs: Vec<[u8; SIGN.0 * SIGN.1]>,
    /// For each reference picture: the best likeness and its time, by listed shot.
    pub likeness: Vec<Vec<Option<f32>>>,
    closest: Vec<Option<(f32, f64)>>,
}

fn gray(p: &Picture) -> Vec<u8> {
    p.rgb.chunks_exact(3).map(|c| ((c[0] as u32 * 54 + c[1] as u32 * 183 + c[2] as u32 * 19) >> 8) as u8).collect()
}

/// Average a gray picture down.
fn small(v: &[u8], w: usize, h: usize, to: (usize, usize)) -> Vec<f32> {
    let mut out = Vec::with_capacity(to.0 * to.1);
    for y in 0..to.1 {
        let (a, b) = (y * h / to.1, ((y + 1) * h / to.1).max(y * h / to.1 + 1));
        for x in 0..to.0 {
            let (l, r) = (x * w / to.0, ((x + 1) * w / to.0).max(x * w / to.0 + 1));
            let sum: u32 = (a..b).map(|j| v[j * w + l..j * w + r].iter().map(|p| *p as u32).sum::<u32>()).sum();
            out.push(sum as f32 / ((b - a) * (r - l)) as f32);
        }
    }
    out
}

/// Zero average and length one. Nothing for a picture without detail.
fn even(mut v: Vec<f32>) -> Option<Vec<f32>> {
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    v.iter_mut().for_each(|x| *x -= mean);
    let size = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if size < 8. * (v.len() as f32).sqrt() { return None }
    v.iter_mut().for_each(|x| *x /= size);
    Some(v)
}

/// Whether two pictures show the same thing, whatever their size, compression or titles.
pub fn alike(a: &Picture, b: &Picture) -> bool {
    let (p, q) = (small(&gray(a), a.w, a.h, FINE), small(&gray(b), b.w, b.h, FINE));
    let apart = p.iter().zip(&q).map(|(x, y)| (x - y).abs()).sum::<f32>() / p.len() as f32;
    apart < 12. || even(p).zip(even(q)).is_some_and(|(p, q)| p.iter().zip(&q).map(|(x, y)| x * y).sum::<f32>() > 0.85)
}

fn references(files: &[PathBuf]) -> Result<Vec<Option<Vec<f32>>>> {
    files.iter().map(|f| {
        let p = picture::read(f, None, "null", [0; 3])?;
        Ok(even(small(&gray(&p), p.w, p.h, FINE)))
    }).collect()
}

/// `pictures` are the reference pictures of each listed shot.
pub fn watch(video: &Path, edit: &Edit, pictures: &[Vec<PathBuf>]) -> Result<Watched> {
    let wanted = pictures.iter().map(|p| references(p)).collect::<Result<Vec<_>>>()?;
    let mut out = Watched { likeness: wanted.iter().map(|w| w.iter().map(|r| r.as_ref().map(|_| -1.)).collect()).collect(), closest: vec![None; wanted.len()], ..Default::default() };
    out.looks.resize_with(edit.shots.len(), Look::default);
    // Frames to keep from each shot, away from its fades and its first and last frames.
    let plan: Vec<Vec<i64>> = edit.shots.iter().map(|s| {
        let (a, b) = ((s.calm.0 * edit.fps).round() as i64 + 1, (s.calm.1 * edit.fps).round() as i64 - 2);
        if b - a < 4 { return vec![] }
        let n = SAMPLES.min((b - a) as usize / 2 + 1);
        (0..n as i64).map(|i| a + (b - a) * i / (n as i64 - 1).max(1)).collect()
    }).collect();
    let stride = (edit.fps / 8.).round().max(1.) as i64;
    let often = (edit.fps / 4.).round().max(1.) as usize;
    let (mut shot, mut kept) = (0usize, Vec::<Picture>::new());
    let mut last: Option<(i64, Vec<u8>)> = None;
    let filter = format!("fps={},scale={WIDE}:-2:flags=area", edit.fps);
    let mut index = 0usize;
    picture::frames(video, &[], &filter, 3, |w, h, rgb| {
        (out.w, out.h) = (w, h);
        let n = index as i64;
        index += 1;
        let t = (n as f64 + 0.5) / edit.fps;
        let p = Picture { w, h, rgb };
        let g = gray(&p);
        let mut sign = [0; SIGN.0 * SIGN.1];
        small(&g, w, h, SIGN).iter().zip(&mut sign).for_each(|(v, s)| *s = (v + 0.5) as u8);
        out.signs.push(sign);
        if index % often == 1 % often && !wanted.is_empty() {
            if let Some(me) = even(small(&g, w, h, FINE)) {
                for ((refs, best), closest) in wanted.iter().zip(&mut out.likeness).zip(&mut out.closest) {
                    for (r, b) in refs.iter().zip(best).filter_map(|(r, b)| Some((r.as_ref()?, b.as_mut()?))) {
                        let like: f32 = r.iter().zip(&me).map(|(x, y)| x * y).sum();
                        *b = b.max(like);
                        if closest.is_none_or(|c| like > c.0) { *closest = Some((like, t)) }
                    }
                }
            }
        }
        while shot < edit.shots.len() && edit.shots[shot].to <= t {
            settle(&mut out.looks[shot], &mut kept);
            last = None;
            shot += 1;
        }
        let Some(s) = edit.shots.get(shot).filter(|s| s.from <= t) else { return Ok(true) };
        if t > s.calm.0 && t < s.calm.1 && n % stride == 0 {
            let half: Vec<u8> = small(&g, w, h, (w / 2, h / 2)).iter().map(|v| *v as u8).collect();
            if let Some((_, before)) = last.as_ref().filter(|l| n - l.0 == stride) {
                let look = &mut out.looks[shot];
                if look.colors.is_empty() { look.colors = vec![0.; COLORS] }
                let (share, across) = movement(before, &half, w / 2, h / 2, &p, &mut look.colors);
                look.steps.push(Step { at: t, share, across: across / (w / 2) as f32 * (edit.fps / stride as f64) as f32 });
            }
            last = Some((n, half));
        }
        if plan[shot].contains(&n) { kept.push(p) }
        Ok(true)
    })?;
    if shot < edit.shots.len() { settle(&mut out.looks[shot], &mut kept) }
    out.frames = index;
    Ok(out)
}

/// The middle value of each point, and how far any sample is from it.
fn settle(look: &mut Look, kept: &mut Vec<Picture>) {
    let all = std::mem::take(kept);
    look.samples = all.len();
    if all.len() < 3 { return }
    let (w, h, n) = (all[0].w, all[0].h, all.len());
    let mut rgb = vec![0u8; w * h * 3];
    let mut v = [0u8; SAMPLES];
    for (i, middle) in rgb.iter_mut().enumerate() {
        for (v, p) in v.iter_mut().zip(&all) { *v = p.rgb[i] }
        let v = &mut v[..n];
        v.sort_unstable();
        *middle = v[n / 2];
    }
    let mut stray = vec![0u8; w * h];
    for k in 0..3 {
        let plane = |rgb: &[u8]| rgb.iter().skip(k).step_by(3).map(|v| *v as f32).collect::<Vec<f32>>();
        // An unsteady camera moves edges by part of a point. That stays between the neighbors' values.
        let (low, high) = picture::range(&plane(&rgb), w, h, 1);
        let mut most = vec![[0f32; 2]; w * h];
        for p in &all {
            for (i, x) in plane(&p.rgb).into_iter().enumerate() {
                let far = (low[i] - x).max(x - high[i]).max(0.);
                let m = &mut most[i];
                if far > m[0] { *m = [far, m[0]] } else if far > m[1] { m[1] = far }
            }
        }
        // The second farthest, so one flash of noise in one sample does not count.
        for (s, m) in stray.iter_mut().zip(most) { *s = (*s).max(m[1] as u8) }
    }
    look.picture = Some(Picture { w, h, rgb });
    look.restless = stray;
}

/// Block by block, where each part of the last frame went. The most common step is the camera.
fn movement(a: &[u8], b: &[u8], w: usize, h: usize, now: &Picture, colors: &mut [f32]) -> (f32, f32) {
    const X: i32 = 10;
    const Y: i32 = 3;
    let (cols, rows) = (w / BLOCK, h / BLOCK);
    let cost = |bx: usize, by: usize, dx: i32, dy: i32| -> u32 {
        let (x, y) = ((bx * BLOCK) as i32 - dx, (by * BLOCK) as i32 - dy);
        if x < 0 || y < 0 || x as usize + BLOCK > w || y as usize + BLOCK > h { return u32::MAX }
        (0..BLOCK).map(|j| {
            let p = &a[(y as usize + j) * w + x as usize..][..BLOCK];
            let q = &b[(by * BLOCK + j) * w + bx * BLOCK..][..BLOCK];
            p.iter().zip(q).map(|(x, y)| x.abs_diff(*y) as u32).sum::<u32>()
        }).sum()
    };
    let mut steps = Vec::new();
    for by in 0..rows {
        for bx in 0..cols {
            let q = |j: usize| &b[(by * BLOCK + j) * w + bx * BLOCK..][..BLOCK];
            let (low, high) = (0..BLOCK).flat_map(q).fold((255, 0), |(l, h), v| (v.min(&l).to_owned(), v.max(&h).to_owned()));
            if high - low < 18 { continue }
            let still = cost(bx, by, 0, 0);
            let mut best = (still.saturating_sub(48), 0, 0);
            if still > 100 {
                for dy in -Y..=Y {
                    for dx in -X..=X {
                        let c = cost(bx, by, dx, dy).saturating_add((dx.unsigned_abs() + dy.unsigned_abs()) * 4);
                        if c < best.0 { best = (c, dx, dy) }
                    }
                }
            }
            // A block that fits nowhere was uncovered or changed. It says nothing about direction.
            if best.0 < 700 { steps.push((bx, by, best.1, best.2)) }
        }
    }
    if steps.len() < 20 { return (0., 0.) }
    let mut count = std::collections::HashMap::new();
    for s in &steps { *count.entry((s.2, s.3)).or_insert(0usize) += 1 }
    let camera = *count.iter().max_by_key(|c| (c.1, -c.0.0.abs(), c.0.0)).unwrap().0;
    let mut own = Vec::new();
    for s in &steps {
        if (s.2 - camera.0).abs() >= 2 && (s.3 - camera.1).abs() <= 2 { own.push(s) }
    }
    for s in &own {
        let at = ((s.1 * BLOCK + BLOCK / 2) * 2 * now.w + (s.0 * BLOCK + BLOCK / 2) * 2) * 3;
        if let Some(p) = now.rgb.get(at..at + 3) { colors[(p[0] as usize >> 6) * 16 + (p[1] as usize >> 6) * 4 + (p[2] as usize >> 6)] += 1. }
    }
    let across = own.iter().map(|s| (s.2 - camera.0) as f32).sum::<f32>() / own.len().max(1) as f32;
    (own.len() as f32 / (cols * rows) as f32, across)
}

impl Watched {
    pub fn nearest(&self, wanted: usize) -> Option<f64> {
        self.closest.get(wanted).copied().flatten().map(|c| c.1)
    }

    /// Whether an earlier part of the film shows this shot's movement frame by frame.
    /// The outer nothing means that the shot moves too little to tell.
    pub fn again(&self, edit: &Edit, shot: usize) -> Option<Option<(f64, f64, f64)>> {
        let s = &edit.shots[shot];
        let last = self.signs.len().saturating_sub(1);
        let (a, b) = ((((s.calm.0 * edit.fps).ceil() as usize) + 1).min(last), (((s.calm.1 * edit.fps) as usize).saturating_sub(2)).min(last));
        let span = (edit.fps * 0.8).round() as usize;
        if b < a + span { return None }
        // Only the cells that differ most: a person talking moves a small part of the picture.
        let far = |x: usize, y: usize| {
            let mut d: [u8; SIGN.0 * SIGN.1] = std::array::from_fn(|i| self.signs[x][i].abs_diff(self.signs[y][i]));
            let from = d.len() - 10;
            d.select_nth_unstable(from);
            d[from..].iter().map(|v| *v as u32).sum::<u32>() as f32 / 10.
        };
        // The stretch with the most movement.
        let start = (a..=b - span).step_by((span / 4).max(1)).max_by(|x, y| far(*x, x + span).total_cmp(&far(*y, y + span)))?;
        let moves = far(start, start + span).min(far(start, start + span / 2) * 2.);
        if moves < 6. { return None }
        let near = (moves * 0.2).clamp(1.6, 3.);
        let until = (s.from * edit.fps) as usize;
        for other in 0..until.saturating_sub(span) {
            if far(other, start) > near || far(other + span, start + span) > near { continue }
            if (0..=8).all(|k| far(other + span * k / 8, start + span * k / 8) <= near) {
                // Only the exact step fits. If the same frames also fit half a second off, the movement repeats itself.
                let off = span / 2;
                if far(other + off, start) < near * 1.5 { continue }
                let more = (0..).take_while(|k| start + span + k <= b && other + span + k < until && far(other + span + k, start + span + k) <= near).count();
                return Some(Some((other as f64 / edit.fps, start as f64 / edit.fps, ((span + more) as f64 / edit.fps * 10.).floor() / 10.)));
            }
        }
        Some(None)
    }
}
