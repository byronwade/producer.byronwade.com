//! What colors the object has and what colors lie around it, each as a few soft clusters.
use crate::geom::Dice;

pub type Rgb = [f32; 3];
const PARTS: usize = 6;
/// Colors are looked up in a 32 by 32 by 32 table, so judging a pixel costs nothing.
const STEPS: usize = 32;

struct Part {
    mean: Rgb,
    /// Inverse spread: xx, xy, xz, yy, yz, zz.
    inv: [f32; 6],
    /// Log of weight over size.
    level: f32,
}

fn learn(colors: &[Rgb]) -> Vec<Part> {
    let mut dice = Dice(0xACE1);
    let gap = |a: &Rgb, b: &Rgb| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>();
    // Start from colors that are far apart, then let the groups settle.
    let mut means = vec![colors[dice.next(colors.len())]];
    let mut near: Vec<f32> = colors.iter().map(|c| gap(c, &means[0])).collect();
    while means.len() < PARTS {
        let total: f32 = near.iter().sum();
        if total < 1. {
            break;
        }
        let mut left = total * dice.next(10_000) as f32 / 10_000.;
        let i = near.iter().position(|d| { left -= d; left <= 0. }).unwrap_or(colors.len() - 1);
        means.push(colors[i]);
        near.iter_mut().zip(colors).for_each(|(n, c)| *n = n.min(gap(c, &colors[i])));
    }
    let mut group = vec![0usize; colors.len()];
    for _ in 0..8 {
        for (g, c) in group.iter_mut().zip(colors) {
            *g = (0..means.len()).min_by(|a, b| gap(c, &means[*a]).total_cmp(&gap(c, &means[*b]))).unwrap();
        }
        let mut sums = vec![[0f32; 4]; means.len()];
        for (g, c) in group.iter().zip(colors) {
            (0..3).for_each(|k| sums[*g][k] += c[k]);
            sums[*g][3] += 1.;
        }
        for (m, s) in means.iter_mut().zip(&sums).filter(|x| x.1[3] > 0.) {
            *m = [0, 1, 2].map(|k| s[k] / s[3]);
        }
    }
    means.iter().enumerate().filter_map(|(g, m)| {
        let mut n = 0f32;
        let mut s = [0f32; 6];
        for (_, c) in group.iter().zip(colors).filter(|x| *x.0 == g) {
            let d = [0, 1, 2].map(|k| c[k] - m[k]);
            for (v, x) in s.iter_mut().zip([d[0] * d[0], d[0] * d[1], d[0] * d[2], d[1] * d[1], d[1] * d[2], d[2] * d[2]]) {
                *v += x;
            }
            n += 1.;
        }
        if n < 4. {
            return None;
        }
        s.iter_mut().for_each(|v| *v /= n);
        // Room for noise, and for the table's steps.
        [0, 3, 5].into_iter().for_each(|k| s[k] += 20.);
        let [a, b, c, d, e, f] = s;
        let det = a * (d * f - e * e) - b * (b * f - c * e) + c * (b * e - c * d);
        let inv = [d * f - e * e, c * e - b * f, b * e - c * d, a * f - c * c, b * c - a * e, a * d - b * b].map(|v| v / det);
        Some(Part { mean: *m, inv, level: (n / colors.len() as f32).ln() - 0.5 * det.ln() - 2.757 })
    }).collect()
}

fn chance(parts: &[Part], c: Rgb) -> f32 {
    parts.iter().map(|p| {
        let [x, y, z] = [0, 1, 2].map(|k| c[k] - p.mean[k]);
        let i = &p.inv;
        let far = i[0] * x * x + i[3] * y * y + i[5] * z * z + 2. * (i[1] * x * y + i[2] * x * z + i[4] * y * z);
        (p.level - 0.5 * far).exp()
    }).sum()
}

/// For any color: above zero looks like the object, below zero like its surroundings.
pub struct Palette(Vec<f32>);

impl Palette {
    /// None when either side has too few pixels to judge.
    pub fn new(object: &[Rgb], ground: &[Rgb]) -> Option<Palette> {
        if object.len() < 20 || ground.len() < 20 {
            return None;
        }
        let (a, b) = (learn(object), learn(ground));
        if a.is_empty() || b.is_empty() {
            return None;
        }
        // Any color at all is possible, and a color never seen before is more likely something new than the object.
        const ANY: f32 = 1. / (256. * 256. * 256.);
        let table = (0..STEPS * STEPS * STEPS).map(|i| {
            let c = [i / STEPS / STEPS, i / STEPS % STEPS, i % STEPS].map(|v| (v as f32 + 0.5) * 256. / STEPS as f32);
            ((0.98 * chance(&a, c) + 0.02 * ANY) / (0.9 * chance(&b, c) + 0.1 * ANY)).ln().clamp(-6., 6.)
        }).collect();
        Some(Palette(table))
    }
    pub fn judge(&self, c: &[u8]) -> f32 {
        let k = |v: u8| v as usize * STEPS / 256;
        self.0[(k(c[0]) * STEPS + k(c[1])) * STEPS + k(c[2])]
    }
}
