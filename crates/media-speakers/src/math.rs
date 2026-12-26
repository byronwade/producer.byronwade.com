//! Small statistics toolbox: Gaussians from running sums, mixtures of Gaussians, repeatable random numbers.

/// Cepstral coefficients per frame.
pub const DIM: usize = 18;
const HALF: usize = DIM * (DIM + 1) / 2;
pub type Row = [f32; DIM];

pub struct Random(pub u64);
impl Random {
    pub fn draw(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, limit: usize) -> usize {
        (self.draw() >> 11) as usize % limit.max(1)
    }
}

/// Running sums that describe a set of frames. Two sets join by adding their sums.
#[derive(Clone)]
pub struct Stats {
    pub count: f64,
    sum: [f64; DIM],
    square: [f64; HALF],
}

impl Default for Stats {
    fn default() -> Self {
        Self { count: 0., sum: [0.; DIM], square: [0.; HALF] }
    }
}

impl Stats {
    pub fn add(&mut self, row: &Row) {
        self.count += 1.;
        let mut k = 0;
        for i in 0..DIM {
            self.sum[i] += row[i] as f64;
            for j in 0..=i {
                self.square[k] += row[i] as f64 * row[j] as f64;
                k += 1;
            }
        }
    }

    pub fn join(&mut self, other: &Stats) {
        self.count += other.count;
        self.sum.iter_mut().zip(&other.sum).for_each(|(a, b)| *a += b);
        self.square.iter_mut().zip(&other.square).for_each(|(a, b)| *a += b);
    }

    pub fn mean(&self) -> [f64; DIM] {
        self.sum.map(|s| s / self.count.max(1.))
    }

    pub fn covariance(&self) -> [f64; HALF] {
        let (mean, mut out, mut k) = (self.mean(), [0.; HALF], 0);
        for i in 0..DIM {
            for j in 0..=i {
                out[k] = self.square[k] / self.count.max(1.) - mean[i] * mean[j];
                k += 1;
            }
        }
        out
    }

    /// Log volume of the Gaussian that fits these frames, held near `usual` when there are few.
    pub fn volume(&self, usual: &[f64; HALF]) -> f64 {
        const HOLD: f64 = 12.;
        let mut m = self.covariance();
        for (a, b) in m.iter_mut().zip(usual) {
            *a = (*a * self.count + b * HOLD) / (self.count + HOLD);
        }
        let l = cholesky(&m);
        (0..DIM).map(|i| 2. * l[i * (i + 1) / 2 + i].ln()).sum()
    }
}

/// Lower triangle L with L * Lt = m.
pub fn cholesky(m: &[f64; HALF]) -> [f64; HALF] {
    let mut l = [0.; HALF];
    for i in 0..DIM {
        let row = i * (i + 1) / 2;
        for j in 0..=i {
            let other = j * (j + 1) / 2;
            let left = m[row + j] - (0..j).map(|k| l[row + k] * l[other + k]).sum::<f64>();
            l[row + j] = if i == j { left.max(1e-9).sqrt() } else { left / l[other + j] };
        }
    }
    l
}

/// Solve L x = v.
pub fn whiten(l: &[f64; HALF], v: &[f64; DIM]) -> [f64; DIM] {
    let mut x = [0.; DIM];
    for i in 0..DIM {
        let row = i * (i + 1) / 2;
        x[i] = (v[i] - (0..i).map(|k| l[row + k] * x[k]).sum::<f64>()) / l[row + i];
    }
    x
}

#[derive(Clone)]
struct Part {
    base: f32,
    mean: Row,
    /// One over twice the variance.
    sharp: Row,
}

/// A mixture of simple Gaussians: one voice, or two voices at once.
#[derive(Clone)]
pub struct Mixture(Vec<Part>);

impl Mixture {
    pub fn train(rows: &[Row], parts: usize, random: &mut Random) -> Self {
        let n = rows.len().max(1) as f32;
        let mut mean = [0f32; DIM];
        let mut spread = [0f32; DIM];
        for r in rows {
            (0..DIM).for_each(|d| mean[d] += r[d] / n);
        }
        for r in rows {
            (0..DIM).for_each(|d| spread[d] += (r[d] - mean[d]).powi(2) / n);
        }
        let floor = spread.map(|v| (v * 0.05).max(1e-3));
        let parts = parts.min(rows.len() / 25).max(1);
        let build = |weight: f32, mean: Row, variance: Row| Part {
            base: weight.max(1e-6).ln() - 0.5 * variance.iter().map(|v| (v * std::f32::consts::TAU).ln()).sum::<f32>(),
            mean,
            sharp: variance.map(|v| 0.5 / v),
        };
        let wide: Row = std::array::from_fn(|d| spread[d].max(floor[d]));
        let mut model = Mixture((0..parts).map(|_| {
            let start = if parts == 1 || rows.is_empty() { mean } else { rows[random.below(rows.len())] };
            build(1. / parts as f32, start, wide)
        }).collect());
        let mut shares = vec![0f32; parts];
        for _ in 0..if parts == 1 { 0 } else { 10 } {
            let mut sums = vec![(0f32, [0f32; DIM], [0f32; DIM]); parts];
            for r in rows {
                model.shares(r, &mut shares);
                for (s, share) in sums.iter_mut().zip(&shares).filter(|(_, share)| **share > 1e-3) {
                    s.0 += share;
                    for ((sum, square), v) in s.1.iter_mut().zip(&mut s.2).zip(r) {
                        *sum += share * v;
                        *square += share * v * v;
                    }
                }
            }
            for (part, (weight, sum, square)) in model.0.iter_mut().zip(sums) {
                if weight > 5. {
                    let mean = sum.map(|s| s / weight);
                    let variance = std::array::from_fn(|d| (square[d] / weight - mean[d] * mean[d]).max(floor[d]));
                    *part = build(weight / n, mean, variance);
                }
            }
        }
        model
    }

    fn shares(&self, row: &Row, out: &mut [f32]) {
        let top = self.each(row, out);
        out.iter_mut().for_each(|v| *v = (*v - top).exp());
        let total: f32 = out.iter().sum();
        out.iter_mut().for_each(|v| *v /= total);
    }

    fn each(&self, row: &Row, out: &mut [f32]) -> f32 {
        let mut top = f32::MIN;
        for (p, o) in self.0.iter().zip(out.iter_mut()) {
            let far: f32 = row.iter().zip(&p.mean).zip(&p.sharp).map(|((v, mean), sharp)| (v - mean).powi(2) * sharp).sum();
            *o = p.base - far;
            top = top.max(*o);
        }
        top
    }

    /// Log likelihood of one frame.
    pub fn score(&self, row: &Row) -> f32 {
        let mut out = [0f32; 64];
        let out = &mut out[..self.0.len()];
        let top = self.each(row, out);
        top + out.iter().map(|v| (v - top).exp()).sum::<f32>().ln()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_and_whitening_agree_with_a_known_shape() {
        let mut random = Random(5);
        let mut stats = Stats::default();
        let mut unit = || (0..12).map(|_| random.below(10_000) as f64 / 10_000.).sum::<f64>() - 6.;
        for _ in 0..60_000 {
            // Every value has spread 2, and the second one leans on the first.
            let mut row = [0f32; DIM];
            row.iter_mut().for_each(|v| *v = (2. * unit()) as f32);
            row[1] += row[0];
            stats.add(&row);
        }
        let shape = stats.covariance();
        let volume = stats.volume(&shape);
        assert!((volume - DIM as f64 * 4f64.ln()).abs() < 0.1, "{volume}");
        let mut v = [0.; DIM];
        (v[0], v[1]) = (2., 4.);
        let w = whiten(&cholesky(&shape), &v);
        assert!((w[0] - 1.).abs() < 0.03 && (w[1] - 1.).abs() < 0.03, "{w:?}");
    }
}
