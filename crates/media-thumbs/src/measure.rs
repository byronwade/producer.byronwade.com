//! Plain measurements of a picture: sharpness, light, eyes, where the subject is, and likeness to another picture.
use crate::picture::{Area, Picture};

/// How crisp the edges in this part are, from 0 for a smear to about 1. A crisp picture changes a lot
/// when it is blurred again and a soft one hardly does, so scenes with little detail compare fairly
/// with busy ones. The weaker direction counts, because motion only smears one way.
pub fn sharpness(gray: &[u8], w: usize, part: Area) -> f64 {
    let h = gray.len() / w;
    let clip = |v: f64, most: usize| (v.max(0.) as usize).min(most);
    let (x0, x1, y0, y1) = (clip(part.x, w), clip(part.right(), w), clip(part.y, h), clip(part.bottom(), h));
    if x1 < x0 + 12 || y1 < y0 + 12 {
        return 0.;
    }
    let one = |down: bool| {
        let (lines, long) = if down { (x0..x1, y0..y1) } else { (y0..y1, x0..x1) };
        let at = |line: usize, k: usize| gray[if down { k * w + line } else { line * w + k }] as f64;
        let (mut all, mut lost) = (0., 0.);
        let mut soft = vec![0f64; long.len()];
        for line in lines {
            for (i, k) in long.clone().enumerate() {
                let (a, b) = (k.saturating_sub(3).max(long.start), (k + 4).min(long.end));
                soft[i] = (a..b).map(|j| at(line, j)).sum::<f64>() / (b - a) as f64;
            }
            for (i, k) in long.clone().enumerate().skip(1) {
                let d = (at(line, k) - at(line, k - 1)).abs();
                // Steps this small are camera noise.
                if d > 7. {
                    all += d;
                    lost += (d - (soft[i] - soft[i - 1]).abs()).max(0.);
                }
            }
        }
        (all, lost)
    };
    let score = [one(false), one(true)].map(|(all, lost)| if all < (x1 - x0) as f64 * (y1 - y0) as f64 * 0.01 { None } else { Some(lost / all) });
    match score {
        [Some(a), Some(b)] => a.min(b),
        // Edges one way only is what a fast sideways move leaves behind.
        [Some(a), None] | [None, Some(a)] => a * 0.3,
        _ => 0.,
    }
}

pub struct Light {
    /// 0 to 1, best near 1.
    pub score: f64,
    pub words: Option<&'static str>,
    /// Nothing to see: black, white or one flat tone.
    pub blank: bool,
}

pub fn light(gray: &[u8]) -> Light {
    let mut n = [0usize; 256];
    gray.iter().for_each(|g| n[*g as usize] += 1);
    let share = |r: std::ops::Range<usize>| n[r].iter().sum::<usize>() as f64 / gray.len() as f64;
    let at = |p: f64| { let mut sum = 0.; (0..256).find(|i| { sum += n[*i] as f64 / gray.len() as f64; sum >= p }).unwrap_or(255) as f64 };
    let (low, mid, high) = (at(0.03), at(0.5), at(0.97));
    let (dark, burnt) = (share(0..10), share(250..256));
    let span = high - low;
    let words = if span < 45. { Some("low contrast") } else if high < 90. { Some("dark") } else if burnt > 0.18 { Some("too bright in places") } else if dark > 0.55 { Some("mostly black") } else { None };
    let score = (span / 150.).min(1.) * (1. - (burnt - 0.03).clamp(0., 0.5) * 1.6) * (1. - (dark - 0.3).clamp(0., 0.7)) * (1. - ((mid - 120.).abs() / 120. - 0.5).max(0.));
    Light { score, words, blank: span < 14. || (span < 30. && !(25. ..230.).contains(&mid)) }
}

/// How plainly a pair of open eyes shows in this face box: two dark round irises between lighter whites, level with
/// each other. Closed lids, glasses and folds of skin can look a little like one eye, but seldom like two in line.
/// None when the face is too small to tell. Only good for comparing pictures of one face with each other.
pub fn eyes(gray: &[u8], w: usize, face: Area) -> Option<f64> {
    let h = gray.len() / w;
    if face.w < 56. || face.x < 0. || face.y < 0. || face.right() > w as f64 || face.bottom() > h as f64 {
        return None;
    }
    let r = (face.w * 0.047).max(2.5);
    let mean = |cx: f64, cy: f64, rx: f64, ry: f64| {
        let (mut sum, mut n) = (0., 0.);
        for y in (cy - ry).round() as usize..=(cy + ry).round() as usize {
            for x in (cx - rx).round() as usize..=(cx + rx).round() as usize {
                if ((x as f64 - cx) / rx).hypot((y as f64 - cy) / ry) <= 1.05 {
                    sum += gray[(y * w + x).min(gray.len() - 1)] as f64;
                    n += 1.;
                }
            }
        }
        sum / f64::max(n, 1.)
    };
    let skin = mean(face.x + face.w * 0.5, face.y + face.h * 0.55, face.w * 0.28, face.h * 0.1).max(30.);
    let step = (r / 3.).max(1.);
    let spots = |side: f64| {
        let mut out = Vec::new();
        let mut y = face.y + face.h * 0.27;
        while y < face.y + face.h * 0.47 {
            let mut x = face.x + face.w * (side - 0.13);
            while x < face.x + face.w * (side + 0.13) {
                let (left, right) = (mean(x - r * 2., y, r * 0.55, r * 0.5), mean(x + r * 2., y, r * 0.55, r * 0.5));
                out.push((x, y, (left.min(right) - mean(x, y, r, r)) / skin));
                x += step;
            }
            y += step;
        }
        out
    };
    let (left, right) = (spots(0.28), spots(0.72));
    let pairs = left.iter().flat_map(|a| right.iter().map(move |b| (a, b)));
    Some(pairs.filter(|(a, b)| (a.1 - b.1).abs() < face.w * 0.05 && (0.38..0.56).contains(&((b.0 - a.0) / face.w))).map(|(a, b)| a.2.min(b.2)).fold(0., f64::max))
}

/// A picture boiled down to a few numbers, to compare with others.
pub type Look = Vec<f32>;

pub fn look(p: &Picture) -> Look {
    p.sized(p.whole(), 16, 9).rgb.iter().map(|v| *v as f32).collect()
}

/// 0 for the same picture. Two different scenes are usually above 25.
pub fn apart(a: &Look, b: &Look) -> f64 {
    let sum: f32 = a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum();
    // Twice weight on the largest changes, so a moved person counts and a flicker does not.
    let mut cells: Vec<f32> = a.chunks_exact(3).zip(b.chunks_exact(3)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / 3.).collect();
    cells.sort_by(|a, b| b.total_cmp(a));
    let top = &cells[..cells.len() / 5];
    (sum as f64 / a.len() as f64 + top.iter().sum::<f32>() as f64 / top.len() as f64) / 2.
}

/// A finer look that also knows the darkest and lightest shade around each spot.
#[derive(Clone)]
pub struct Fine {
    look: Look,
    low: Look,
    high: Look,
}
const FINE: (usize, usize) = (64, 36);

pub fn fine(p: &Picture, part: Area) -> Fine {
    let (w, h) = FINE;
    let look: Look = p.sized(part, w, h).rgb.iter().map(|v| *v as f32).collect();
    let around = |start: f32, best: fn(f32, f32) -> f32| (0..look.len()).map(|i| {
        let (x, y, c) = (i / 3 % w, i / 3 / w, i % 3);
        (y.saturating_sub(1)..(y + 2).min(h)).flat_map(|y| (x.saturating_sub(1)..(x + 2).min(w)).map(move |x| (y * w + x) * 3 + c)).map(|j| look[j]).fold(start, best)
    }).collect();
    Fine { low: around(255., f32::min), high: around(0., f32::max), look }
}

/// How much of one picture cannot be found in about the same place in the other. Under 4 for one scene on a swaying
/// camera, and mostly above 40 for two scenes.
pub fn moved(a: &Fine, b: &Fine) -> f64 {
    let (w, h) = (FINE.0 as i32, FINE.1 as i32);
    let out = |v: f32, o: &Fine, i: usize| (o.low[i] - v).max(v - o.high[i]).max(0.);
    let slid = |x: i32, y: i32| -> Look {
        (y.max(0)..(h + y).min(h)).flat_map(|r| (x.max(0)..(w + x).min(w)).flat_map(move |c| (0..3).map(move |k| (((r * w + c) * 3 + k) as usize, (((r - y) * w + c - x) * 3 + k) as usize))))
            .map(|(i, j)| out(a.look[i], b, j).max(out(b.look[j], a, i))).collect()
    };
    let mean = |l: &Look| l.iter().sum::<f32>() / l.len() as f32;
    let left = |&(x, y): &(i32, i32)| mean(&slid(x, y));
    let least = |all: Vec<(i32, i32)>| all.into_iter().map(|at| (left(&at), at)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
    // Large steps find about where it went, and single steps settle it.
    let (x, y) = least((-2..=2).flat_map(|y| (-4..=4).map(move |x| (x * 2, y * 2))).collect());
    let (x, y) = least((-1..=1).flat_map(|r| (-1..=1).map(move |c| (x + c, y + r))).collect());
    let best = slid(x, y);
    apart(&best, &vec![0.; best.len()])
}

/// Whether this frame is a blend of what comes before and after it.
pub fn blended(before: &Look, now: &Look, after: &Look) -> bool {
    let across: Vec<f64> = before.iter().zip(after).map(|(a, b)| (b - a) as f64).collect();
    let size: f64 = across.iter().map(|d| d * d).sum();
    if (size / across.len() as f64).sqrt() < 18. {
        return false;
    }
    let part = now.iter().zip(before).zip(&across).map(|((n, a), d)| (n - a) as f64 * d).sum::<f64>() / size;
    let left: f64 = now.iter().zip(before).zip(&across).map(|((n, a), d)| ((n - a) as f64 - part * d).powi(2)).sum();
    (0.12..0.88).contains(&part) && left < size * 0.05
}

/// How sure `subject` has to be before anything is built around its answer.
pub const SURE: f64 = 0.4;

/// How restless part of a picture is, from 0 for flat. Letters sit best where it is calm.
pub fn busy(p: &Picture, part: Area) -> f64 {
    let g: Vec<f64> = p.sized(part.shared(&p.whole()), 16, 12).gray().iter().map(|v| *v as f64).collect();
    let mean = g.iter().sum::<f64>() / g.len() as f64;
    (g.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / g.len() as f64).sqrt()
}

/// Where the subject seems to be when there is no face: detail and color unlike the picture's rim.
/// The second number is how sure, from 0 to 1.
pub fn subject(p: &Picture) -> (Area, f64) {
    let (w, h) = (48, (48 * p.h / p.w).clamp(12, 96));
    let small = p.sized(p.whole(), w, h);
    let c = |x: usize, y: usize| small.at(x, y).map(|v| v as f64);
    let gap = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
    let rim: Vec<[f64; 3]> = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)])).map(|(x, y)| c(x, y)).collect();
    let mut heat = vec![0f64; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut near: Vec<f64> = rim.iter().map(|r| gap(c(x, y), *r)).collect();
            near.sort_by(f64::total_cmp);
            heat[y * w + x] = near[rim.len() / 12];
        }
    }
    let mut sorted = heat.clone();
    sorted.sort_by(f64::total_cmp);
    let floor = sorted[sorted.len() * 6 / 10];
    heat.iter_mut().for_each(|v| *v = (*v - floor - 6.).max(0.));
    let sum: f64 = heat.iter().sum();
    if sum < w as f64 * h as f64 * 0.6 {
        return (Area::new(p.w as f64 * 0.25, p.h as f64 * 0.2, p.w as f64 * 0.5, p.h as f64 * 0.7), 0.);
    }
    let ends = |n: usize, line: &dyn Fn(usize) -> f64| {
        let (mut run, mut a, mut b) = (0., 0, n - 1);
        for i in 0..n {
            let was = run;
            run += line(i) / sum;
            if was < 0.06 && run >= 0.06 { a = i }
            if was < 0.94 && run >= 0.94 { b = i }
        }
        (a as f64 / n as f64, (b + 1) as f64 / n as f64)
    };
    let (x0, x1) = ends(w, &|x| (0..h).map(|y| heat[y * w + x]).sum());
    let (y0, y1) = ends(h, &|y| heat[y * w..(y + 1) * w].iter().sum());
    let a = Area::new(x0, y0, x1 - x0, y1 - y0);
    // A subject that fills everything is not one that stands out, and hills from edge to edge are a view.
    let sure = if a.w > 0.8 { 0. } else { 1. } * (1.25 - a.size() * 1.3).clamp(0., 1.) * (sum / (w * h) as f64 / 8.).min(1.);
    (a.times(p.w as f64, p.h as f64), sure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swaying_camera_is_not_a_new_picture() {
        let at = |dx: f64, seed: f64| Picture::new(640, 360, (0..640 * 360).flat_map(|i| {
            let (x, y) = ((i % 640) as f64 + dx, (i / 640) as f64 + dx / 3.);
            [0., 1., 2.].map(|c| (128. + 60. * ((x / (31. + seed) + c).sin() + (y / (23. - seed)).cos())) as u8)
        }).collect());
        let (a, b, c) = (at(0., 0.), at(34., 0.), at(0., 9.));
        assert!(moved(&fine(&a, a.whole()), &fine(&b, b.whole())) < 4. && moved(&fine(&a, a.whole()), &fine(&c, c.whole())) > 20.);
        assert!(apart(&look(&a), &look(&b)) > 20.);
    }

    #[test]
    fn a_blend_is_told_from_a_move() {
        let (a, b): (Look, Look) = ((0..432).map(|i| (i * 7 % 200) as f32).collect(), (0..432).map(|i| (i * 13 % 220) as f32).collect());
        let half: Look = a.iter().zip(&b).map(|(a, b)| (a + b) / 2.).collect();
        let other: Look = (0..432).map(|i| (i * 29 % 210) as f32).collect();
        assert!(blended(&a, &half, &b));
        assert!(!blended(&a, &other, &b) && !blended(&a, &a, &b) && !blended(&a, &a, &a));
    }
}
