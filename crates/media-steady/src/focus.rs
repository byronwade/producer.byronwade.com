//! How sharp the sharpest part of a picture is. One sharp subject is enough, so a soft
//! background never counts against a shot, and blur along the camera's own movement is allowed for.

/// Brightness only, one byte a pixel.
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Picture {
    pub fn half(&self) -> Picture {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            let (a, b) = (&self.px[2 * y * self.w..][..self.w], &self.px[(2 * y + 1) * self.w..][..self.w]);
            px.extend((0..w).map(|x| {
                let sum = a[2 * x] as u16 + a[2 * x + 1] as u16 + b[2 * x] as u16 + b[2 * x + 1] as u16;
                ((sum + 2) / 4) as u8
            }));
        }
        Picture { w, h, px }
    }
}

/// In pixels at 1280 wide. No lens misses by this much on a take worth checking.
const SHADING: f64 = 36.;
const TILES: (usize, usize) = (8, 5);

/// Find each rise or fall of at least `least` levels and how wide it is, as the blur that would
/// turn a clean step into it. Small wiggles from noise do not end an edge.
fn edges(line: &[f32], least: f32, slack: f32, mut found: impl FnMut(usize, f32)) {
    let wiggle = least / 3.;
    let (mut from, mut far, mut up) = (1, 1, true);
    for x in 2..line.len() {
        let further = if up { line[x] > line[far] } else { line[x] < line[far] };
        if further {
            far = x;
        }
        if (line[x] - line[far]).abs() < wiggle && x + 1 < line.len() {
            continue;
        }
        let height = (line[far] - line[from]).abs();
        if height >= least {
            // Anything this wide is shading, not an edge.
            let wide = width(&line[from..=far], height, slack);
            if wide < 30. {
                found((from + far) / 2, wide);
            }
        }
        (from, far, up) = (far, x, !up);
    }
}

/// The shortest distance over which half of the edge happens.
fn width(edge: &[f32], height: f32, slack: f32) -> f32 {
    let sign = if edge[edge.len() - 1] > edge[0] { 1. } else { -1. };
    let (mut best, mut j) = (edge.len() as f32, 0);
    for (i, start) in edge.iter().enumerate() {
        let rise = |j: usize| (edge[j] - start) * sign;
        j = j.max(i);
        while j < edge.len() && rise(j) < height / 2. {
            j += 1;
        }
        if j == edge.len() {
            break;
        }
        if j > i {
            let step = rise(j) - rise(j - 1);
            best = best.min((j - i) as f32 - (rise(j) - height / 2.) / step.max(1e-3));
        }
    }
    // Half of a soft edge spans 1.35 times its blur. The three-pixel average adds about one pixel squared.
    let wide = best / 1.35;
    (wide * wide - 1. - slack).max(0.04).sqrt()
}

fn level(p: &Picture, speed: (f64, f64)) -> Option<f64> {
    let mut best: Vec<f64> = Vec::new();
    for upright in [false, true] {
        let (long, wide) = if upright { (p.h, p.w) } else { (p.w, p.h) };
        let at = |along: usize, over: usize| if upright { p.px[along * p.w + over] } else { p.px[over * p.w + along] } as f32;
        // Movement can blur by up to the distance travelled in one frame.
        let travelled = if upright { speed.1 } else { speed.0 };
        let slack = (travelled * travelled / 12.) as f32;
        let mut tiles: Vec<Vec<f32>> = vec![Vec::new(); TILES.0 * TILES.1];
        let mut line = vec![0f32; long];
        let mut raw = vec![0f32; long];
        for over in (2..wide - 2).step_by(5) {
            for (x, r) in raw.iter_mut().enumerate() {
                *r = (at(x, over - 2) + at(x, over - 1) + at(x, over) + at(x, over + 1) + at(x, over + 2)) / 5.;
            }
            for x in 1..long - 1 {
                line[x] = (raw[x - 1] + raw[x] + raw[x + 1]) / 3.;
            }
            (line[0], line[long - 1]) = (line[1], line[long - 2]);
            // Noise is what remains in the flattest fifth of the line. An edge must stand well clear of it.
            let mut bumps: Vec<f32> = (2..long - 2).step_by(3).map(|x| (raw[x - 1] - 2. * raw[x] + raw[x + 1]).abs()).collect();
            let fifth = bumps.len() / 5;
            let quiet = *bumps.select_nth_unstable_by(fifth, f32::total_cmp).1;
            edges(&line, (quiet * 14.).max(14.), slack, |x, v| {
                let (tx, ty) = if upright { (over * TILES.0 / p.w, x * TILES.1 / p.h) } else { (x * TILES.0 / p.w, over * TILES.1 / p.h) };
                tiles[ty * TILES.0 + tx].push(v);
            });
        }
        for mut t in tiles {
            if t.len() >= 8 {
                let k = t.len() / 3;
                best.push(*t.select_nth_unstable_by(k, f32::total_cmp).1 as f64);
            }
        }
    }
    // The third sharpest, so that one lucky tile does not speak for the whole picture.
    best.sort_by(f64::total_cmp);
    best.get(2).copied()
}

/// Blur of the sharpest area in pixels of this picture. None when there is no edge to judge by.
/// A coarser copy is read when full size shows none, because a badly blurred edge in a noisy
/// picture only stands out there.
pub fn blur(p: &Picture, half: &Picture, speed: (f64, f64)) -> Option<f64> {
    let read = |p: &Picture, k: f64| level(p, (speed.0 / k, speed.1 / k)).map(|v| v * k);
    // Beyond this it is the light falling off along a bare wall, not an edge.
    read(p, 1.).or_else(|| read(half, 2.)).or_else(|| read(&half.half(), 4.)).filter(|v| *v < SHADING)
}
