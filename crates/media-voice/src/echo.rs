//! Linear echo removal. Each frequency's late echo is predicted from its own past and subtracted
//! (weighted prediction error, Nakatani 2010). Direct sound cannot be predicted, so it stays.
use realfft::num_complex::Complex32;

/// Frames left alone, so speech is not predicted from itself.
const DELAY: usize = 4;
const TAPS: usize = 24;
const PAST: usize = DELAY + TAPS;
const ZERO: Complex32 = Complex32::new(0., 0.);

pub struct Echo {
    bins: usize,
    /// Per frequency: the last frames before this block, and the filter in use.
    past: Vec<[Complex32; PAST]>,
    filters: Vec<Option<[Complex32; TAPS]>>,
}

impl Echo {
    pub fn new(bins: usize) -> Echo {
        Echo { bins, past: vec![[ZERO; PAST]; bins], filters: vec![None; bins] }
    }

    /// Works on a block of whole frames, `stride` values each, in place.
    pub fn run(&mut self, block: &mut [Complex32], stride: usize, noise: &[f32], amount: f32) {
        let frames = block.len() / stride;
        let threads = 4;
        let share = self.bins.div_ceil(threads);
        let source = &*block;
        let done: Vec<Vec<Complex32>> = std::thread::scope(|scope| {
            let work: Vec<_> = self.past.chunks_mut(share).zip(self.filters.chunks_mut(share)).enumerate().map(|(part, (past, filters))| {
                scope.spawn(move || {
                    let mut out = Vec::with_capacity(past.len() * frames);
                    for (i, (past, filter)) in past.iter_mut().zip(filters).enumerate() {
                        let bin = part * share + i;
                        let mut x = past.to_vec();
                        x.extend((0..frames).map(|f| source[f * stride + bin]));
                        past.copy_from_slice(&x[frames..]);
                        one(&x, filter, noise[bin], amount, &mut out);
                    }
                    out
                })
            }).collect();
            work.into_iter().map(|w| w.join().expect("echo worker")).collect()
        });
        for (part, columns) in done.iter().enumerate() {
            for (i, column) in columns.chunks_exact(frames).enumerate() {
                for (f, v) in column.iter().enumerate() {
                    block[f * stride + part * share + i] = *v;
                }
            }
        }
    }
}

fn predict(filter: &[Complex32; TAPS], x: &[Complex32], t: usize) -> Complex32 {
    let past = &x[t + 1 - DELAY - TAPS..t + 1 - DELAY];
    filter.iter().zip(past).map(|(g, p)| g.conj() * p).sum()
}

fn one(x: &[Complex32], old: &mut Option<[Complex32; TAPS]>, noise: f32, amount: f32, out: &mut Vec<Complex32>) {
    let frames = x.len() - PAST;
    let mean = x[PAST..].iter().map(|v| v.norm_sqr()).sum::<f32>() / frames as f32;
    let mut new = None;
    // Too little sound to learn a room from: keep the filter in use, if any.
    if frames >= TAPS * 8 && mean > 1e-12 {
        let mut dry: Vec<Complex32> = x[PAST..].to_vec();
        for _ in 0..2 {
            if let Some(filter) = solve(x, &dry, noise.max(mean * 1e-4)) {
                for (t, d) in dry.iter_mut().enumerate() {
                    *d = x[t + PAST] - predict(&filter, x, t + PAST);
                }
                new = Some(filter);
            }
        }
    }
    let new = new.or(*old);
    let Some(filter) = new else {
        out.extend_from_slice(&x[PAST..]);
        return;
    };
    let before = old.unwrap_or(filter);
    const BLEND: usize = 60;
    for t in PAST..x.len() {
        let mut echo = predict(&filter, x, t);
        if t - PAST < BLEND {
            let mix = (t - PAST) as f32 / BLEND as f32;
            echo = echo * mix + predict(&before, x, t) * (1. - mix);
        }
        out.push(x[t] - echo * amount);
    }
    *old = Some(filter);
}

/// Least squares weighted by how quiet each moment is, by Cholesky factoring.
fn solve(x: &[Complex32], dry: &[Complex32], floor: f32) -> Option<[Complex32; TAPS]> {
    let mut r = [[ZERO; TAPS]; TAPS];
    let mut b = [ZERO; TAPS];
    let last = dry.len() - 1;
    for t in 0..dry.len() {
        let power = (dry[t.saturating_sub(1)].norm_sqr() + dry[t].norm_sqr() + dry[(t + 1).min(last)].norm_sqr()) / 3.;
        let weight = 1. / power.max(floor);
        let end = t + PAST + 1 - DELAY;
        let past = &x[end - TAPS..end];
        let now = x[t + PAST].conj() * weight;
        for i in 0..TAPS {
            let left = past[i] * weight;
            for (r, p) in r[i][..=i].iter_mut().zip(past) {
                *r += left * p.conj();
            }
            b[i] += past[i] * now;
        }
    }
    let load = (0..TAPS).map(|i| r[i][i].re).sum::<f32>() / TAPS as f32 * 1e-3;
    for i in 0..TAPS {
        r[i][i].re += load;
        for j in 0..=i {
            let s = r[i][j] - r[i][..j].iter().zip(&r[j][..j]).map(|(a, b)| a * b.conj()).sum::<Complex32>();
            r[i][j] = if i == j {
                if s.re <= 0. {
                    return None;
                }
                Complex32::new(s.re.sqrt(), 0.)
            } else {
                s / r[j][j].re
            };
        }
    }
    for i in 0..TAPS {
        for k in 0..i {
            let done = r[i][k] * b[k];
            b[i] -= done;
        }
        b[i] /= r[i][i].re;
    }
    for i in (0..TAPS).rev() {
        for k in i + 1..TAPS {
            let done = r[k][i].conj() * b[k];
            b[i] -= done;
        }
        b[i] /= r[i][i].re;
    }
    Some(b)
}
