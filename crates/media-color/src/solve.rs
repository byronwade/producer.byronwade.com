//! A small bounded least-squares solver (Levenberg-Marquardt with measured slopes).
const MOST: usize = 12;

pub fn solve(start: &[f64], low: &[f64], high: &[f64], f: impl Fn(&[f64], &mut Vec<f64>)) -> (Vec<f64>, f64) {
    let n = start.len();
    assert!(n <= MOST);
    let cost = |r: &[f64]| r.iter().map(|x| x * x).sum::<f64>();
    let mut p: Vec<f64> = (0..n).map(|i| start[i].clamp(low[i], high[i])).collect();
    let (mut r, mut other) = (Vec::new(), Vec::new());
    f(&p, &mut r);
    let mut best = cost(&r);
    let mut damp = 1e-3;
    let mut slopes: Vec<Vec<f64>> = vec![Vec::new(); n];
    for _ in 0..60 {
        for i in 0..n {
            slopes[i].clear();
            if high[i] <= low[i] {
                slopes[i].resize(r.len(), 0.);
                continue;
            }
            // Step inward at a limit.
            let h = if p[i] + 1e-4 > high[i] { -1e-4 } else { 1e-4 };
            let mut q = p.clone();
            q[i] += h;
            f(&q, &mut other);
            slopes[i].extend(other.iter().zip(&r).map(|(a, b)| (a - b) / h));
        }
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let pull: Vec<f64> = slopes.iter().map(|s| dot(s, &r)).collect();
        // A value resting on its limit and pushed outward takes no part in this step.
        let free: Vec<bool> = (0..n)
            .map(|i| high[i] > low[i] && !(p[i] <= low[i] && pull[i] > 0. || p[i] >= high[i] && pull[i] < 0.))
            .collect();
        let mut moved = false;
        for _ in 0..8 {
            let mut m = [[0.; MOST + 1]; MOST];
            for i in 0..n {
                if !free[i] {
                    m[i][i] = 1.;
                    continue;
                }
                for j in 0..n {
                    m[i][j] = if free[j] { dot(&slopes[i], &slopes[j]) } else { 0. };
                }
                m[i][i] = m[i][i] * (1. + damp) + 1e-12;
                m[i][n] = -pull[i];
            }
            let step = linear(&mut m, n);
            let q: Vec<f64> = (0..n).map(|i| (p[i] + step[i]).clamp(low[i], high[i])).collect();
            f(&q, &mut other);
            let now = cost(&other);
            if now < best {
                let gain = (best - now) / best.max(1e-300);
                (p, best) = (q, now);
                std::mem::swap(&mut r, &mut other);
                damp = (damp * 0.3).max(1e-9);
                moved = gain > 1e-6;
                break;
            }
            damp *= 5.;
        }
        if !moved {
            break;
        }
    }
    (p, best)
}

/// Solve an n by n system held with its right side in column n.
fn linear(m: &mut [[f64; MOST + 1]; MOST], n: usize) -> [f64; MOST] {
    for i in 0..n {
        let pick = (i..n).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs())).unwrap();
        m.swap(i, pick);
        if m[i][i].abs() < 1e-14 {
            m[i][i] = 1e-14;
        }
        let row = m[i];
        for below in m[i + 1..n].iter_mut() {
            let k = below[i] / row[i];
            for (x, y) in below[i..=n].iter_mut().zip(&row[i..=n]) {
                *x -= k * y;
            }
        }
    }
    let mut x = [0.; MOST];
    for i in (0..n).rev() {
        x[i] = (m[i][n] - (i + 1..n).map(|j| m[i][j] * x[j]).sum::<f64>()) / m[i][i];
    }
    x
}
