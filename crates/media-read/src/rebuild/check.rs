//! Exact frames, and whether a candidate really is the source of a shot.
use super::small::{apart, Crop, Track, FINE, H, W};
use super::search::Line;
use crate::{video::Info, Result};

/// The most finished frames compared for one decision.
const SAMPLES: usize = 40;

pub fn spread(list: &[usize], most: usize) -> Vec<usize> {
    if list.len() <= most {
        return list.to_vec();
    }
    (0..most).map(|i| list[i * (list.len() - 1) / (most - 1)]).collect()
}

/// Difference per finished frame. A frame the source does not have counts as fully wrong.
pub fn errors(fin: &Track, frames: &[usize], line: &Line, track: &Track, fps: f64) -> Vec<f64> {
    frames.iter().map(|&i| {
        let j = track.near(line.source_time(fin.times[i]), 0.8 / fps);
        j.map_or(1., |j| apart(&fin.local(i), &track.local(j)))
    }).collect()
}

pub fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

/// Whether `worse` fits worse than `better` by more than chance, judged frame by frame.
pub fn distinct(better: &[f64], worse: &[f64]) -> bool {
    let gaps: Vec<f64> = worse.iter().zip(better).map(|(w, b)| w - b).collect();
    let m = mean(&gaps);
    let sd = (gaps.iter().map(|g| (g - m) * (g - m)).sum::<f64>() / gaps.len().max(2) as f64).sqrt();
    m > 0.003 && m > 0.02 * mean(better) && m > 3. * sd / (gaps.len().max(1) as f64).sqrt()
}

pub struct Fit {
    pub line: Line,
    pub errors: Vec<f64>,
    /// Source frames either way that fit just as well.
    pub slack: i64,
    /// Every position that fits about as well, half a source frame apart.
    close: Vec<Line>,
}

/// Compression blurs a picture into its neighbors, but what moves still tells them apart. Among
/// the positions that look alike, take the one whose movement follows the source clearly better.
pub fn steady(fin: &Track, frames: &[usize], fit: Fit, track: &Track, fps: f64) -> Fit {
    if fit.slack == 0 || fit.line.speed == 0. {
        return fit;
    }
    let miss = |line: &Line| 1. - motion(fin, frames, line, track, fps, &[]).agreement;
    let now = miss(&fit.line);
    let best = fit.close.iter().map(|l| (miss(l), *l)).min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, line)) = best.filter(|b| b.0 < 0.7 * now - 0.002) else { return fit };
    let far = fit.close.iter().map(|l| ((l.at - line.at).abs() * fps).round() as i64).max().unwrap_or(0);
    Fit { line, slack: far, errors: errors(fin, frames, &line, track, fps), close: fit.close }
}

/// Slide a line by half frames and keep the middle of the positions that fit best.
pub fn slide(fin: &Track, frames: &[usize], line: Line, track: &Track, fps: f64, reach: f64) -> Fit {
    let half = 0.5 / fps;
    let n = (reach / half).round() as i64;
    let at = |k: i64| Line { at: line.at + k as f64 * half, ..line };
    let own: Vec<_> = frames.iter().map(|i| fin.local(*i)).collect();
    let score = |k: i64| -> Vec<f64> {
        let line = at(k);
        frames.iter().zip(&own).map(|(i, own)| track.near(line.source_time(fin.times[*i]), 0.8 / fps).map_or(1., |j| apart(own, &track.local(j)))).collect()
    };
    let all: Vec<Vec<f64>> = (-n..=n).map(score).collect();
    let best = (0..all.len()).min_by(|a, b| mean(&all[*a]).total_cmp(&mean(&all[*b])).then((*a as i64 - n).abs().cmp(&(*b as i64 - n).abs()))).unwrap_or(0);
    let span = |same: &dyn Fn(usize) -> bool| {
        let low = (0..best).rev().take_while(|i| same(*i)).last().unwrap_or(best);
        (low, (best + 1..all.len()).take_while(|i| same(*i)).last().unwrap_or(best))
    };
    // The middle only helps inside one source frame. Beyond that keep the best itself.
    let (low, high) = span(&|i| !distinct(&all[best], &all[i]));
    let pick = if high - low <= 2 { (low + high) as f64 / 2. } else { best as f64 };
    // Heavy compression can favor a neighbor, so a close second also counts as possible.
    let close = mean(&all[best]) * 1.08 + 0.002;
    let (low, high) = span(&|i| !distinct(&all[best], &all[i]) || mean(&all[i]) < close);
    let slack = (best - low).max(high - best) as i64 / 2;
    let close = (low..=high).map(|k| at(k as i64 - n)).collect();
    Fit { line: Line { at: line.at + (pick - n as f64) * half, ..line }, slack, errors: all[best].clone(), close }
}

pub struct Motion {
    /// How well movement in the finished shot follows the source, from -1 to 1.
    pub agreement: f64,
    /// Typical size of the movement, in brightness levels. Near zero is a still picture.
    pub size: f64,
    /// The same for the finished video. It moves and the source does not when a slow shot from
    /// a missing take is mistaken for a held frame.
    pub seen: f64,
}

/// Remove everything that stays put, including backgrounds and titles, then compare what is
/// left. Another take on the same set fails this even when most of the picture is identical.
/// Pixels marked as hidden are left out.
pub fn motion(fin: &Track, frames: &[usize], line: &Line, track: &Track, fps: f64, hidden: &[bool]) -> Motion {
    let pairs: Vec<(usize, usize)> = frames.iter().filter_map(|&i| Some((i, track.near(line.source_time(fin.times[i]), 0.8 / fps)?))).collect();
    if pairs.len() < 3 {
        return Motion { agreement: 1., size: 0., seen: 0. };
    }
    let level = |f: &[u8]| f.iter().map(|x| *x as f32).sum::<f32>() / FINE as f32;
    let collect = |pick: &dyn Fn(&(usize, usize)) -> Vec<f32>| -> Vec<Vec<f32>> {
        let mut all: Vec<Vec<f32>> = pairs.iter().map(pick).collect();
        for p in 0..FINE {
            let m = all.iter().map(|f| f[p]).sum::<f32>() / all.len() as f32;
            all.iter_mut().for_each(|f| f[p] -= m);
        }
        all
    };
    let flat = |f: &[u8]| { let m = level(f); f.iter().map(|x| *x as f32 - m).collect::<Vec<f32>>() };
    let (a, b) = (collect(&|p| flat(&fin.raw(p.0))), collect(&|p| flat(&track.raw(p.1))));
    const TW: usize = 8;
    const TH: usize = 6;
    let mut tiles: Vec<(f64, f64, f64)> = Vec::new();
    for ty in 0..H / TH {
        for tx in 0..W / TW {
            let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
            for (a, b) in a.iter().zip(&b) {
                for y in ty * TH..(ty + 1) * TH {
                    for x in tx * TW..(tx + 1) * TW {
                        if hidden.get(y * W + x).is_some_and(|h| *h) {
                            continue;
                        }
                        let (u, v) = (a[y * W + x] as f64, b[y * W + x] as f64);
                        ab += u * v;
                        aa += u * u;
                        bb += v * v;
                    }
                }
            }
            let area = (pairs.len() * TW * TH) as f64;
            tiles.push((bb / area, ab / (aa * bb).sqrt().max(1e-9), aa / area));
        }
    }
    let typical = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        all[all.len() * 9 / 10].sqrt()
    };
    let (size, seen) = (typical(tiles.iter().map(|t| t.0).collect()), typical(tiles.iter().map(|t| t.2).collect()));
    // The middle tile by movement, so an animated title cannot spoil a true match.
    tiles.sort_by(|a, b| a.1.total_cmp(&b.1));
    let half = tiles.iter().map(|t| t.0).sum::<f64>() / 2.;
    let mut sum = 0.;
    let middle = tiles.iter().find(|t| { sum += t.0; sum >= half }).map_or(0., |t| t.1);
    Motion { agreement: middle, size, seen }
}

/// Speeds people choose. One of these is tried when a measured speed is close to it.
const SPEEDS: [f64; 24] = [0.1, 0.2, 0.25, 0.3, 1. / 3., 0.4, 0.5, 0.6, 2. / 3., 0.75, 0.8, 0.9, 1., 1.1, 1.2, 1.25, 1.5, 1.75, 2., 2.5, 3., 4., 5., 8.];

pub fn tidy(speed: f64) -> f64 {
    if speed.abs() < 0.03 {
        return 0.;
    }
    let off = |s: &f64| (s - speed.abs()).abs() / s;
    SPEEDS.iter().copied().min_by(|a, b| off(a).total_cmp(&off(b))).filter(|s| off(s) < 0.04).map_or(speed, |s| s * speed.signum())
}

/// Find the exact crop from a rough one, using a few source frames read again in more detail.
pub fn frame_up(fin: &Track, frames: &[usize], line: &Line, info: &Info) -> Result<Crop> {
    let whole = Crop::WHOLE;
    const BIG: (usize, usize) = (240, 136);
    let mut stills = Vec::new();
    for &i in frames {
        let from = line.source_time(fin.times[i]);
        let ask = crate::video::Ask {
            from: from.max(0.), length: Some(1.5 / info.fps), filter: whole.filter(info, BIG.0, BIG.1), format: "gray", bytes: BIG.0 * BIG.1,
        };
        crate::video::frames(info, ask, |_, f| {
            stills.push((i, f.to_vec()));
            Ok(false)
        })?;
    }
    let stills: Vec<(usize, &[u8])> = stills.iter().map(|s| (s.0, s.1.as_slice())).collect();
    Ok(fit_crop(fin, &stills, BIG, line.crop).0)
}

/// Move and scale a crop a little at a time while the picture fits better. Each still is a
/// finished frame and the whole source frame behind it.
pub fn fit_crop(fin: &Track, stills: &[(usize, &[u8])], size: (usize, usize), start: Crop) -> (Crop, f64) {
    use super::small::{local, Resample};
    let own: Vec<_> = stills.iter().map(|s| fin.local(s.0)).collect();
    let score = |c: Crop| {
        let r = Resample::new(size.0, size.1, c, W, H);
        mean(&stills.iter().zip(&own).map(|((_, f), own)| apart(own, &local(&r.run(f), W, H, 5))).collect::<Vec<_>>())
    };
    let mut best = (start, score(start));
    for step in [0.08, 0.04, 0.02, 0.01, 0.005] {
        for _ in 0..12 {
            let c = best.0;
            let tries = [(1. + step, 0., 0.), (1. / (1. + step), 0., 0.), (1., step, 0.), (1., -step, 0.), (1., 0., step), (1., 0., -step)];
            let next = tries.into_iter().filter_map(|(z, x, y)| {
                let c = Crop { w: (c.w / z).min(1.), h: (c.h / z).min(1.), ..c };
                let c = Crop { x: (best.0.x + (best.0.w - c.w) / 2. + x).clamp(0., 1. - c.w), y: (best.0.y + (best.0.h - c.h) / 2. + y).clamp(0., 1. - c.h), ..c };
                (c.w > 0.2 && c.h > 0.2).then(|| (c, score(c)))
            }).min_by(|a, b| a.1.total_cmp(&b.1));
            match next {
                Some(n) if n.1 < best.1 - 1e-4 => best = n,
                _ => break,
            }
        }
    }
    best
}

/// Share of the second picture in a frame that may mix two, and how much the mix leaves over
/// compared with using only one of them.
pub fn blend(fin: &[u8], a: &[u8], b: &[u8]) -> (f64, f64, f64) {
    let level = |f: &[u8]| f.iter().map(|x| *x as f64).sum::<f64>() / f.len() as f64;
    let (mf, ma, mb) = (level(fin), level(a), level(b));
    let (mut aa, mut bb, mut ab, mut fa, mut fb, mut ff) = (0., 0., 0., 0., 0., 0.);
    for ((f, a), b) in fin.iter().zip(a).zip(b) {
        let (f, a, b) = (*f as f64 - mf, *a as f64 - ma, *b as f64 - mb);
        aa += a * a;
        bb += b * b;
        ab += a * b;
        fa += f * a;
        fb += f * b;
        ff += f * f;
    }
    let det = aa * bb - ab * ab;
    if det < 1e-3 * aa * bb || ff < 1. {
        return (0., 0., 1.);
    }
    let (p, q) = ((fa * bb - fb * ab) / det, (fb * aa - fa * ab) / det);
    let left = (ff - p * fa - q * fb).max(0.);
    let alone = (ff - fa * fa / aa).min(ff - fb * fb / bb).max(1e-6);
    (p, q, left / alone)
}

/// The single brightness scale that best turns the source into the finished frame.
pub fn gain(fin: &[u8], a: &[u8]) -> (f64, f64) {
    let n = fin.len() as f64;
    let (mf, ma) = (fin.iter().map(|x| *x as f64).sum::<f64>() / n, a.iter().map(|x| *x as f64).sum::<f64>() / n);
    let (mut fa, mut aa) = (0., 0.);
    for (f, a) in fin.iter().zip(a) {
        fa += (*f as f64 - mf) * (*a as f64 - ma);
        aa += (*a as f64 - ma) * (*a as f64 - ma);
    }
    let g = fa / aa.max(1e-6);
    (g, mf - g * ma)
}

/// Like `gain`, but leaves out titles and logos, which would tilt the answer.
pub fn look(fin: &[u8], a: &[u8]) -> (f64, f64) {
    let (mut g, mut c) = gain(fin, a);
    for limit in [45., 28., 18.] {
        let (f, s): (Vec<u8>, Vec<u8>) = fin.iter().zip(a).filter(|(f, s)| (**f as f64 - g * **s as f64 - c).abs() < limit).unzip();
        if f.len() < fin.len() / 3 {
            break;
        }
        (g, c) = gain(&f, &s);
    }
    (g, c)
}

/// Finished brightness for each source brightness, as a curve. A strong grade bends and clips the
/// picture, and against a straight line the bent parts look like graphics.
pub fn curve(fin: &[u8], a: &[u8]) -> [f64; 256] {
    let (g, c) = look(fin, a);
    let mut out: [f64; 256] = std::array::from_fn(|i| g * i as f64 + c);
    for limit in [60., 40., 25.] {
        let mut m = [[0f64; 4]; 3];
        let mut used = 0;
        for (f, s) in fin.iter().zip(a) {
            let (f, x) = (*f as f64, *s as f64 / 255.);
            // Clipped parts say nothing about the shape of the curve.
            if (f - out[*s as usize]).abs() < limit && (4. ..251.).contains(&f) {
                let row = [1., x, x * x, f];
                (0..3).for_each(|i| (0..4).for_each(|j| m[i][j] += row[i] * row[j]));
                used += 1;
            }
        }
        if used < fin.len() / 3 {
            break;
        }
        for i in 0..3 {
            m[i][i] += 1e-6 * used as f64;
            let top = m[i];
            for row in m.iter_mut().skip(i + 1) {
                let by = row[i] / top[i];
                (0..4).for_each(|j| row[j] -= by * top[j]);
            }
        }
        let z = m[2][3] / m[2][2];
        let y = (m[1][3] - m[1][2] * z) / m[1][1];
        let x = (m[0][3] - m[0][1] * y - m[0][2] * z) / m[0][0];
        out = std::array::from_fn(|i| { let v = i as f64 / 255.; (x + y * v + z * v * v).clamp(0., 255.) });
    }
    out
}

/// The cut between two explanations: everything before fits the first, the rest the second.
pub fn cut(before: &[f64], after: &[f64]) -> usize {
    let mut sum: f64 = after.iter().sum();
    let mut best = (0, sum);
    for k in 0..before.len() {
        sum += before[k] - after[k];
        if sum < best.1 - 1e-9 {
            best = (k + 1, sum);
        }
    }
    best.0
}

/// How far a cut can move before the frames in between fit clearly worse on the other side.
pub fn loose(before: &[f64], after: &[f64], at: usize) -> usize {
    let reach = |frames: &mut dyn Iterator<Item = (f64, f64)>| {
        let (mut extra, mut far) = (0., 0);
        for (n, (own, other)) in frames.enumerate() {
            extra += other - own;
            if extra > 0.15 * own * (n + 1) as f64 + 0.01 {
                break;
            }
            far = n + 1;
        }
        far
    };
    let later = reach(&mut (at..after.len()).map(|i| (after[i], before[i])));
    let sooner = reach(&mut (0..at).rev().map(|i| (before[i], after[i])));
    later.max(sooner)
}

/// Up to this many frames are compared for one shot.
pub fn sample(from: usize, to: usize, edge: usize, usable: impl Fn(usize) -> bool) -> Vec<usize> {
    let edge = edge.min((to - from) / 4);
    let list: Vec<usize> = (from + edge..to - edge).filter(|i| usable(*i)).collect();
    spread(&list, SAMPLES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_fall_where_the_fit_changes() {
        assert_eq!(cut(&[0.1, 0.1, 0.9, 0.9], &[0.9, 0.9, 0.1, 0.1]), 2);
        assert_eq!(cut(&[0.9, 0.9], &[0.1, 0.1]), 0);
        assert_eq!(cut(&[0.1, 0.1], &[0.9, 0.9]), 2);
    }
    #[test]
    fn blends_are_measured() {
        let a: Vec<u8> = (0..FINE).map(|i| (i * 7 % 200) as u8).collect();
        let b: Vec<u8> = (0..FINE).map(|i| (i * 13 % 180) as u8).collect();
        let mix: Vec<u8> = a.iter().zip(&b).map(|(a, b)| (*a as f64 * 0.7 + *b as f64 * 0.3).round() as u8).collect();
        let (p, q, left) = blend(&mix, &a, &b);
        assert!((p - 0.7).abs() < 0.02 && (q - 0.3).abs() < 0.02 && left < 0.05, "{p} {q} {left}");
    }
    #[test]
    fn a_strong_grade_is_not_a_graphic() {
        let source: Vec<u8> = (0..FINE).map(|i| (i * 251 % 256) as u8).collect();
        let bend = |v: u8| ((v as f64 / 255.).powf(1. / 1.3) * 1.35 * 255. - 25.).clamp(0., 255.);
        let mut fin: Vec<u8> = source.iter().map(|v| bend(*v) as u8).collect();
        // A white title over a tenth of the picture must still stand out.
        fin[..FINE / 10].fill(255);
        let want = curve(&fin, &source);
        let off = |i: usize| (fin[i] as f64 - want[source[i] as usize]).abs() > 22.;
        assert_eq!((FINE / 10..FINE).filter(|i| off(*i)).count(), 0);
        assert!((0..FINE / 10).filter(|i| off(*i)).count() > FINE / 20);
    }

    #[test]
    fn a_vague_cut_says_so() {
        let (low, high) = (vec![0.02; 10], vec![0.3; 10]);
        let (before, after) = ([low.clone(), high.clone()].concat(), [high, low].concat());
        assert_eq!((cut(&before, &after), loose(&before, &after, 10)), (10, 0));
        let mut same = after.clone();
        same[4..10].fill(0.021);
        assert_eq!(loose(&before, &same, 10), 6);
    }

    #[test]
    fn nice_speeds_only_when_close() {
        assert_eq!((tidy(1.99), tidy(-1.004), tidy(0.004), tidy(1.37)), (2., -1., 0., 1.37));
    }
}
