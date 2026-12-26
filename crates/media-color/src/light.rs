//! What light a picture was taken in, and whether that light looks like a camera error.
//!
//! A wrong camera setting tints everything alike, so grays share one tint in shadows and in
//! highlights. A sunset, stage light or two kinds of lamp do not leave that trace.
use crate::{
    color::{decode, Rgb},
    sample::Sample,
};

/// The tint of gray as natural logs of red/green and blue/green, in linear light.
#[derive(Clone, Copy, Debug, Default)]
pub struct Light {
    pub red: f64,
    pub blue: f64,
    /// How much of the picture agrees, and over how many levels of brightness.
    pub share: f64,
    pub levels: usize,
}

impl Light {
    /// Amber is positive and blue negative, along the line daylight and lamps follow.
    pub fn warmth(&self) -> f64 {
        (self.red - 1.2 * self.blue) / 1.562
    }
    pub fn size(&self) -> f64 {
        self.red.hypot(self.blue)
    }
    /// Green against magenta. Cameras and lamps stray little this way.
    fn green(&self) -> f64 {
        (1.2 * self.red + self.blue) / 1.562
    }
    /// Seen widely enough, and a tint that a camera setting could cause. Leaves are neither.
    pub fn trusted(&self) -> bool {
        self.share >= 0.1 && self.levels >= 3 && self.green().abs() < 0.6 && self.warmth().abs() < 1.5
    }
    pub fn apart(&self, o: &Light) -> f64 {
        (self.red - o.red).hypot(self.blue - o.blue)
    }
}

/// Tint and level of one color, unless it is blown out or too dark to tell.
fn tint(c: Rgb) -> Option<(f64, f64, f64)> {
    if c.iter().any(|v| *v > 0.985) {
        return None;
    }
    let [r, g, b] = c.map(decode);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    (y > 0.01 && r > 1e-4 && g > 1e-4 && b > 1e-4).then(|| ((r / g).ln(), (b / g).ln(), y.log2()))
}

const CELLS: usize = 84;
const CELL: f64 = 0.04;
const EDGE: f64 = CELL * CELLS as f64 / 2.;
const LEVELS: usize = 9;

/// Find the tint that surfaces of many different brightnesses share. Painted color sits at
/// one or two brightnesses, while grays, whites and blacks turn up at most of them.
pub fn estimate(colors: impl Iterator<Item = Rgb>) -> Light {
    let points: Vec<(f64, f64, usize)> = colors.filter_map(tint)
        .filter(|p| p.0.abs() < EDGE - 0.1 && p.1.abs() < EDGE - 0.1)
        .map(|(u, v, y)| (u, v, ((y + 7.4).max(0.) * 1.2) as usize)).map(|(u, v, l)| (u, v, l.min(LEVELS - 1))).collect();
    if points.len() < 40 {
        return Light::default();
    }
    let n = points.len() as f64;
    let mean = points.iter().fold((0., 0.), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
    let mut grid = vec![[0f32; LEVELS]; CELLS * CELLS];
    let cell = |v: f64| ((v + EDGE) / CELL) as usize;
    for p in &points {
        let (x, y) = (cell(p.0), cell(p.1));
        for (dy, dx) in (0..9).map(|i| (i / 3, i % 3)) {
            let w = [0.5, 1., 0.5][dx] * [0.5, 1., 0.5][dy];
            grid[(y + dy - 1) * CELLS + x + dx - 1][p.2] += w;
        }
    }
    let mut best = (0., 0., 0.);
    for (i, levels) in grid.iter().enumerate() {
        // One level alone counts for little, however large it is.
        let score: f64 = levels.iter().map(|c| (*c as f64 / n).min(0.04).sqrt()).sum();
        if score == 0. {
            continue;
        }
        let at = |k: usize| (k as f64 + 0.5) * CELL - EDGE;
        let (u, v) = (at(i % CELLS), at(i / CELLS));
        let along = (u - 1.2 * v) / 1.562;
        let across = (1.2 * u + v) / 1.562;
        let far = (u - mean.0).powi(2) + (v - mean.1).powi(2);
        let likely = -(along / 0.9).powi(2) / 2. - (across / 0.35).powi(2) / 2. - far / 0.5;
        let score = score * likely.exp();
        if score > best.2 {
            best = (u, v, score);
        }
    }
    // Settle on the middle of the group.
    let (mut u, mut v) = (best.0, best.1);
    for _ in 0..6 {
        let (mut su, mut sv, mut sw) = (0., 0., 1e-9);
        for p in &points {
            let w = (-((p.0 - u).powi(2) + (p.1 - v).powi(2)) / 0.0072).exp();
            (su, sv, sw) = (su + w * p.0, sv + w * p.1, sw + w);
        }
        (u, v) = (su / sw, sv / sw);
    }
    let mut count = [0usize; LEVELS];
    points.iter().filter(|p| (p.0 - u).hypot(p.1 - v) < 0.12).for_each(|p| count[p.2] += 1);
    Light {
        red: u,
        blue: v,
        share: count.iter().sum::<usize>() as f64 / n,
        levels: count.iter().filter(|c| **c as f64 > n * 0.004).count(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// One light, the same in shadows and highlights. Safe to correct.
    Even,
    /// Nothing gray enough to judge by.
    Unknown,
    /// Warm highlights over cooler shadows, as in a low sun.
    Sunset,
    /// Whole color channels are nearly empty, as under stage or neon light.
    Colored,
    /// Different parts of the picture have different light.
    Mixed,
}

pub struct Reading {
    pub light: Light,
    pub kind: Kind,
    /// Warmth of the two lights when they are mixed.
    pub two: Option<(f64, f64)>,
}

pub fn read(s: &Sample) -> Reading {
    let colors = s.colors(60_000);
    let light = estimate(colors.iter().copied());
    let done = |light, kind| Reading { light, kind, two: None };
    // Colored light leaves a channel almost empty. Paint in white light rarely does so for most of a picture.
    let (mut lit, mut empty) = (0, 0);
    for c in &colors {
        let [r, g, b] = c.map(decode);
        let (low, high) = (r.min(g).min(b), r.max(g).max(b));
        if high > 0.03 {
            lit += 1;
            empty += (low < 0.06 * high) as usize;
        }
    }
    if empty * 2 > lit {
        return done(light, Kind::Colored);
    }
    let mut level: Vec<(f64, Rgb)> = colors.iter().filter_map(|c| tint(*c).map(|t| (t.2, *c))).collect();
    // A night picture holds too little lit surface to judge by.
    if level.len() < 200 || level.len() * 5 < colors.len() {
        return done(light, Kind::Unknown);
    }
    level.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = level.len();
    let (dark, bright) = (&level[..n * 45 / 100], &level[n * 65 / 100..]);
    let warmth = |part: &[(f64, Rgb)]| {
        let mut w: Vec<f64> = part.iter().filter_map(|p| tint(p.1)).map(|t| (t.0 - 1.2 * t.1) / 1.562).collect();
        w.sort_by(f64::total_cmp);
        w[w.len() / 2]
    };
    let close = |part: &[(f64, Rgb)]| {
        part.iter().filter_map(|p| tint(p.1)).filter(|t| (t.0 - light.red).hypot(t.1 - light.blue) < 0.14).count() as f64 / part.len() as f64
    };
    // White cloud, paper or paint among the brightest things shows the true balance best. When it
    // disagrees with the larger group, that group is something colored, such as earth or wood.
    let white = estimate(level[n * 88 / 100..].iter().map(|p| p.1));
    let mut light = light;
    let mut torn = false;
    let agree = |l: &Light| level.iter().filter_map(|p| tint(p.1)).filter(|t| (t.0 - l.red).hypot(t.1 - l.blue) < 0.12).count() as f64;
    // Clean white is rarely chance. A lightly tinted one may be paint, so it needs more of the picture.
    let enough = if white.size() < 0.15 { 0.06 } else { 0.3 };
    if white.share > 0.3 && agree(&white) > enough * agree(&light) && white.apart(&light) > 0.22 && white.size() < light.size() {
        torn = white.size() > 0.15;
        if !torn {
            return Reading { light: Light { levels: light.levels, ..white }, kind: Kind::Even, two: None };
        }
        light = white;
    }
    let same = !torn && light.trusted() && close(dark) > 0.05 && close(bright) > 0.05;
    let (low, high) = (warmth(dark), warmth(bright));
    if let Some(two) = two_lights(s) {
        return Reading { light, kind: Kind::Mixed, two: Some(two) };
    }
    if high > 0.3 && high - low > 0.4 && !same {
        return done(light, Kind::Sunset);
    }
    done(light, if same { Kind::Even } else { Kind::Unknown })
}

/// Cut the picture in two at several places, and see whether the grays on either side
/// disagree along the line from lamp to daylight.
fn two_lights(s: &Sample) -> Option<(f64, f64)> {
    let (w, h) = (s.active[2] - s.active[0], s.active[3] - s.active[1]);
    let step = (s.frames.len() * w * h / 40_000).max(1) | 1;
    let all: Vec<(usize, usize, Rgb)> = (0..s.frames.len()).flat_map(|f| s.of(f)).step_by(step).collect();
    let mut best: Option<(f64, f64)> = None;
    for (upright, share) in [(true, 0.35), (true, 0.5), (true, 0.65), (false, 0.4), (false, 0.6)] {
        let first = |p: &(usize, usize, Rgb)| if upright { (p.0 as f64) < share * w as f64 } else { (p.1 as f64) < share * h as f64 };
        let a = estimate(all.iter().filter(|p| first(p)).map(|p| p.2));
        let b = estimate(all.iter().filter(|p| !first(p)).map(|p| p.2));
        // Very warm lamps sit a little to the magenta side of the line.
        let sure = |l: &Light| l.trusted() && l.levels >= 4 && (-0.4..0.3).contains(&l.green());
        let gap = (a.warmth() - b.warmth()).abs();
        if sure(&a) && sure(&b) && gap > 0.45 && best.is_none_or(|b: (f64, f64)| gap > (b.0 - b.1).abs()) {
            best = Some((a.warmth(), b.warmth()));
        }
    }
    best
}
