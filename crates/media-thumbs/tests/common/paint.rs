//! An invented presenter, painted with plain math, so tests know exactly where the face and eyes are.
use media_thumbs::picture::{Area, Picture};

#[derive(Clone, Copy)]
pub struct Look {
    /// Middle of the face, as shares of the picture.
    pub at: (f64, f64),
    /// Height of the head as a share of the picture's height.
    pub size: f64,
    /// 1 is wide open, 0 is shut.
    pub eyes: f64,
    pub room: [f64; 3],
    pub shirt: [f64; 3],
    pub smile: f64,
    /// No person, only the room.
    pub empty: bool,
    /// Moves the room's shelves, so shots differ.
    pub seed: f64,
    /// Dark frames, and the folds of skin that come with age.
    pub glasses: bool,
}

pub const HOST: Look = Look { at: (0.62, 0.42), size: 0.5, eyes: 1., room: [58., 84., 104.], shirt: [196., 62., 48.], smile: 0.5, empty: false, seed: 0., glasses: false };

fn step(v: f64) -> f64 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
/// 1 inside the oval, 0 outside, soft over `soft` of its size.
fn oval(x: f64, y: f64, cx: f64, cy: f64, rx: f64, ry: f64, soft: f64) -> f64 {
    let d = ((x - cx) / rx).hypot((y - cy) / ry);
    step((1. - d) / soft + 0.5)
}
fn mix(p: &mut [f64; 3], c: [f64; 3], a: f64) {
    (0..3).for_each(|i| p[i] += (c[i] - p[i]) * a);
}
fn noise(x: i64, y: i64) -> f64 {
    let mut n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u64;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 255) as f64 / 255. - 0.5
}

/// The true face box in pixels: hairline to chin, ear to ear.
pub fn face(l: &Look, w: usize, h: usize) -> Area {
    let s = l.size * h as f64;
    Area::new(l.at.0 * w as f64 - s * 0.33, l.at.1 * h as f64 - s * 0.36, s * 0.66, s * 0.8)
}

pub fn scene(l: &Look, w: usize, h: usize) -> Picture {
    let s = l.size * h as f64 / 2.;
    let mut out = Vec::with_capacity(w * h * 3);
    for py in 0..h {
        for px in 0..w {
            let (fx, fy) = (px as f64 / w as f64, py as f64 / h as f64);
            let mut p = l.room;
            // Shelves and books behind.
            let shelf = ((fy * 5. + l.seed * 0.3).fract() < 0.06) as u8 as f64;
            let book = (((fx * 23. + l.seed).floor() * 12.9898 + (fy * 5. + l.seed * 0.3).floor() * 78.233).sin() * 43758.5453).fract().abs();
            let edge = (fx * 23. + l.seed).fract();
            mix(&mut p, [40. + book * 90., 60. + book * 40., 90. - book * 40.], if edge > 0.08 { 0.45 } else { 0. });
            mix(&mut p, [30., 34., 40.], shelf);
            let light = 0.75 + 0.35 * (1. - (fx - 0.3).hypot(fy - 0.2));
            p.iter_mut().for_each(|c| *c *= light);
            if !l.empty {
                // Everything on the person is measured in half heads from the middle of the face.
                let (x, y) = ((px as f64 + 0.5 - l.at.0 * w as f64) / s, (py as f64 + 0.5 - l.at.1 * h as f64) / s);
                person(&mut p, x, y, l, 1.6 / s);
            }
            let n = noise(px as i64, py as i64) * 5.;
            out.extend(p.map(|c| (c + n).clamp(0., 255.) as u8));
        }
    }
    Picture::new(w, h, out)
}

fn person(p: &mut [f64; 3], x: f64, y: f64, l: &Look, px: f64) {
    let skin = [224., 172., 140.];
    // Hair behind, neck, shoulders.
    mix(p, [52., 34., 26.], oval(x, y, 0., -0.16, 0.74, 0.92, px * 2.));
    let shoulders = oval(x, y, 0., 2.5, 1.75, 1.42, px * 2.).max(step((1.75 - x.abs()) / px / 2.) * (y > 2.5) as u8 as f64);
    mix(p, [176., 126., 100.], step((0.3 - x.abs()) / px / 2.) * step((1.5 - y) / px / 2.) * step((y - 0.3) / px / 2.));
    let fold = 1. - 0.12 * ((x * 5. + y * 2.).sin() * 0.5 + 0.5) - 0.12 * (x * 0.5).abs();
    mix(p, l.shirt.map(|c| c * fold), shoulders);
    mix(p, skin.map(|c| c * 0.86), oval(x, y, 0., 1.1, 0.34, 0.3, px * 3.));
    // Ears and face, lit from the upper left.
    [-1., 1.].iter().for_each(|e| mix(p, skin.map(|c| c * 0.84), oval(x, y, e * 0.63, 0.06, 0.09, 0.17, px * 6.)));
    let head = oval(x, y, 0., 0.04, 0.62, 0.86, px * 1.5);
    let round = 1.04 - 0.26 * (x / 0.62).powi(2) - 0.1 * (y / 0.86).powi(2) - 0.07 * x;
    mix(p, skin.map(|c| c * round), head);
    mix(p, [52., 34., 26.], head * step((-0.5 - 0.12 * (x * 4.).cos() * 0.5 - y) / 0.06 + 0.5));
    // Cheeks, eye sockets, nose, mouth, chin.
    for e in [-1., 1.] {
        mix(p, [222., 130., 112.], 0.22 * oval(x, y, e * 0.33, 0.26, 0.2, 0.16, 1.2));
        mix(p, [150., 100., 82.], 0.5 * oval(x, y, e * 0.26, -0.08, 0.2, 0.14, 1.));
        let brow = -0.27 + 0.1 * (x * e - 0.26).powi(2) * 4.;
        mix(p, [58., 38., 30.], oval(x, y, e * 0.27, brow, 0.18, 0.035, 0.5));
        // The eye itself: white, iris, pupil, a glint, and lids that close over them.
        let open = 0.075 * l.eyes;
        let ex = (x - e * 0.26) / 0.135;
        let lid = open * (1. - ex * ex).max(0.);
        let inside = if ex.abs() < 1. { step((lid - (y + 0.06).abs()) / (px * 1.2) + 0.5) * step(open / 0.01) } else { 0. };
        mix(p, [238., 234., 228.], inside);
        mix(p, [70., 88., 96.], inside * oval(x, y, e * 0.26, -0.06, 0.066, 0.066, px * 12.));
        mix(p, [16., 14., 16.], inside * oval(x, y, e * 0.26, -0.06, 0.034, 0.034, px * 20.));
        mix(p, [250., 250., 250.], inside * oval(x, y, e * 0.26 - 0.02, -0.08, 0.012, 0.012, px * 40.));
        // Lash line. On a shut eye it lies along the lower lid.
        let line = -0.06 - lid + if l.eyes < 0.3 { 0.03 * (1. - ex * ex) } else { 0. };
        if ex.abs() < 1.05 {
            mix(p, [44., 28., 26.], 0.85 * step(1. - (y - line).abs() / (0.016 + px)));
        }
    }
    if l.glasses {
        for e in [-1., 1.] {
            let (dx, dy) = (x - e * 0.27, y + 0.04);
            for (at, strong) in [(-0.075, 0.55), (0.05, 0.6), (0.1, 0.45)] {
                mix(p, [120., 74., 58.], strong * step(1. - (dy - at - dx * dx * 1.2).abs() / 0.022) * step((0.17 - dx.abs()) / 0.03));
            }
            let ring = ((dx / 0.23).hypot(dy / 0.17) - 1.).abs() * 0.18;
            mix(p, [30., 26., 28.], step((0.022 - ring) / 0.012 + 0.5) * if dy < 0. { 1. } else { 0.55 });
            mix(p, [250., 250., 250.], 0.9 * oval(x, y, e * 0.27 + 0.14, -0.11, 0.03, 0.02, 0.8));
        }
    }
    mix(p, [168., 112., 92.], 0.5 * oval(x, y, 0.06, 0.1, 0.05, 0.2, 1.));
    mix(p, [246., 204., 176.], 0.5 * oval(x, y, -0.01, 0.12, 0.04, 0.16, 1.));
    [-1., 1.].iter().for_each(|e| mix(p, [110., 64., 54.], 0.8 * oval(x, y, e * 0.055, 0.27, 0.03, 0.018, 0.7)));
    mix(p, [160., 108., 90.], 0.35 * oval(x, y, 0., 0.3, 0.13, 0.05, 1.));
    let curve = 0.47 - l.smile * 0.4 * x * x;
    let wide = step((0.24 - x.abs()) / 0.05 + 0.5);
    mix(p, [172., 74., 74.], wide * step((0.055 - (y - curve).abs()) / 0.02));
    mix(p, [92., 34., 38.], wide * step((0.012 - (y - curve).abs()) / 0.01 + 0.5));
    mix(p, [170., 118., 96.], 0.3 * oval(x, y, 0., 0.61, 0.16, 0.04, 1.));
}

/// Something other than a person: a bright mug on a dark bench.
pub fn mug(w: usize, h: usize, at: f64) -> Picture {
    let mut out = Vec::with_capacity(w * h * 3);
    for py in 0..h {
        for px in 0..w {
            let (x, y) = ((px as f64 - at * w as f64) / h as f64, py as f64 / h as f64 - 0.5);
            let mut p = if y > 0.22 { [74., 54., 40.].map(|c| c + 10. * ((x * 90. + (y * 9.).sin() * 3.).sin())) } else { [38., 42., 48.] };
            let handle = oval(x, y, 0.2, 0.02, 0.13, 0.15, 0.03) * (1. - oval(x, y, 0.2, 0.02, 0.08, 0.1, 0.04));
            mix(&mut p, [214., 150., 20.], handle);
            let body = step((0.19 - x.abs()) / 0.003) * step((0.27 - (y - 0.02).abs()) / 0.003);
            mix(&mut p, [250., 186., 40.].map(|c| c * (1.02 - (x / 0.19 + 0.25).powi(2) * 0.4)), body);
            let stripe = body * step((0.018 - (y - 0.05).abs()) / 0.003);
            mix(&mut p, [40., 40., 60.], stripe);
            let n = noise(px as i64, py as i64) * 5.;
            out.extend(p.map(|c| (c + n).clamp(0., 255.) as u8));
        }
    }
    Picture::new(w, h, out)
}

/// Three people side by side, each about as large as the others.
pub fn crowd(w: usize, h: usize) -> Picture {
    let third = w / 3;
    let all: Vec<Picture> = [([196., 62., 48.], 0.40, 1.), ([40., 60., 120.], 0.36, 0.2), ([60., 120., 70.], 0.42, 0.6)].iter()
        .map(|(shirt, y, smile)| scene(&Look { at: (0.5, *y), size: 0.36, shirt: *shirt, smile: *smile, room: [150., 160., 150.], ..HOST }, third, h)).collect();
    Picture::new(third * 3, h, (0..h).flat_map(|y| all.iter().flat_map(move |p| p.rgb[y * third * 3..(y + 1) * third * 3].iter().copied())).collect())
}

/// Hills over a lake, with nothing in particular to look at.
pub fn view(w: usize, h: usize, warm: bool) -> Picture {
    let mut out = Vec::with_capacity(w * h * 3);
    for py in 0..h {
        for px in 0..w {
            let (x, y) = (px as f64 / h as f64, py as f64 / h as f64);
            let mut p = if warm { [236. - 60. * y, 190. - 40. * y, 150. + 20. * y] } else { [120. + 90. * y, 170. + 50. * y, 220. - 10. * y] };
            for (n, (at, tall, c)) in [(0.42, 0.10, [120., 130., 150.]), (0.52, 0.07, [90., 110., 100.]), (0.62, 0.05, [52., 78., 50.])].into_iter().enumerate() {
                let n = n as f64;
                let line = at + tall * ((x * (2. + n) + n * 2.).sin() * 0.6 + (x * (7. + n * 5.) + n).sin() * 0.25 + (x * 41. * (1. + n)).sin() * 0.05);
                let c: [f64; 3] = if warm { [c[0] * 1.4, c[1] * 0.95, c[2] * 0.7] } else { c };
                let rough = 1. + 0.25 * noise((px / 3) as i64, (py / 3) as i64);
                mix(&mut p, c.map(|v| v * rough), step((y - line) * 200.));
            }
            let ripple = 1. + 0.18 * (y * 260. + (x * 9.).sin() * 2.).sin();
            mix(&mut p, if warm { [170., 120., 80.] } else { [70., 120., 150.] }.map(|v: f64| v * ripple), step((y - 0.74) * 200.));
            let n = noise(px as i64, py as i64) * 5.;
            out.extend(p.map(|c| (c + n).clamp(0., 255.) as u8));
        }
    }
    Picture::new(w, h, out)
}
