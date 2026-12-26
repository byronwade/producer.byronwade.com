//! The virtual camera's path along one axis of one shot. It stays still while it can, then
//! pans evenly, and its speed and acceleration stay under their limits by construction.

/// A place a person fixed, held from one time to another.
#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub from: f64,
    pub to: f64,
    pub at: f64,
}

/// The shortest path through a corridor: straight, bending only where a wall is touched.
fn string(t: &[f64], lo: &[f64], hi: &[f64]) -> Vec<f64> {
    /// Longest stretch looked at for one straight part, so long shots stay quick.
    const REACH: f64 = 20.;
    let n = t.len();
    // Start where the camera can stay longest.
    let (mut a, mut b, mut i) = (lo[0], hi[0], 1);
    while i < n && lo[i].max(a) <= hi[i].min(b) {
        (a, b) = (a.max(lo[i]), b.min(hi[i]));
        i += 1;
    }
    let start = if i == n { (a + b) / 2. } else if lo[i] > b { b } else { a };
    let mut out = vec![start; n];
    let (mut from, mut value) = (0, start);
    while from + 1 < n {
        let (mut up, mut down) = ((f64::MAX, from + 1), (f64::MIN, from + 1));
        let mut j = from + 1;
        let (stop, end) = loop {
            let dt = (t[j] - t[from]).max(1e-9);
            let (u, d) = ((hi[j] - value) / dt, (lo[j] - value) / dt);
            if d > up.0 {
                break (up.1, hi[up.1]);
            }
            if u < down.0 {
                break (down.1, lo[down.1]);
            }
            if u <= up.0 {
                up = (u, j);
            }
            if d >= down.0 {
                down = (d, j);
            }
            j += 1;
            if j == n || dt > REACH {
                break if up.0 < 0. { (up.1, hi[up.1]) } else if down.0 > 0. { (down.1, lo[down.1]) } else { (j - 1, value) };
            }
        };
        for k in from + 1..=stop {
            out[k] = value + (end - value) * (t[k] - t[from]) / (t[stop] - t[from]).max(1e-9);
        }
        (from, value) = (stop, end);
    }
    out
}

/// Lower each value until no neighbor is more than the speed limit away.
fn limit(t: &[f64], f: &mut [f64], speed: f64) {
    for i in 1..f.len() {
        f[i] = f[i].min(f[i - 1] + speed * (t[i] - t[i - 1]));
    }
    for i in (1..f.len()).rev() {
        f[i - 1] = f[i - 1].min(f[i] + speed * (t[i] - t[i - 1]));
    }
}

fn limit_up(t: &[f64], f: &mut [f64], speed: f64) {
    f.iter_mut().for_each(|v| *v = -*v);
    limit(t, f, speed);
    f.iter_mut().for_each(|v| *v = -*v);
}

/// A moving average over a time window. The path is turned about its ends, so it starts and
/// stops where it should. An average can never be faster than what it averages.
fn smooth(t: &[f64], f: &[f64], window: f64) -> Vec<f64> {
    let n = t.len();
    let (first, last) = (t[0], t[n - 1]);
    let half = (window / 2.).min(last - first);
    if n < 3 || half <= 0. {
        return f.to_vec();
    }
    let mut sum = vec![0.; n];
    for i in 1..n {
        sum[i] = sum[i - 1] + (f[i] + f[i - 1]) / 2. * (t[i] - t[i - 1]);
    }
    let area = |x: f64| {
        let i = t.partition_point(|v| *v <= x).clamp(1, n - 1) - 1;
        let d = x - t[i];
        sum[i] + d * (f[i] + (f[i + 1] - f[i]) * d / (t[i + 1] - t[i]).max(1e-9) / 2.)
    };
    let to = |x: f64| {
        if x < first {
            -2. * f[0] * (first - x) + area(2. * first - x)
        } else if x > last {
            sum[n - 1] + 2. * f[n - 1] * (x - last) - (sum[n - 1] - area(2. * last - x))
        } else {
            area(x)
        }
    };
    t.iter().map(|x| (to(x + half) - to(x - half)) / (2. * half)).collect()
}

pub struct Limits {
    pub speed: f64,
    pub acceleration: f64,
}

/// The path for one shot. The flag says a person's fixed places needed more than the limits.
pub fn path(t: &[f64], lo: &[f64], hi: &[f64], pins: &[Pin], limits: &Limits) -> (Vec<f64>, bool) {
    let length = t[t.len() - 1] - t[0];
    let (mut speed, mut window, mut raised) = (limits.speed, 2. * limits.speed / limits.acceleration, false);
    // Both averages must see only the fixed place, up to the frame beyond their reach.
    let frame = length / (t.len() - 1).max(1) as f64;
    let pad = |w: f64| w * 1.25 / 2. + frame;
    // A second, shorter average softens the start and end of each move.
    if length < window {
        if pins.len() < 2 {
            // Too short to pan gently, so hold still where most of it is best seen.
            let mut mid: Vec<f64> = lo.iter().zip(hi).map(|(a, b)| (a + b) / 2.).collect();
            mid.sort_by(f64::total_cmp);
            return (vec![pins.first().map_or(mid[mid.len() / 2], |p| p.at); t.len()], false);
        }
        (window, raised) = (length, true);
    }
    while pins.windows(2).any(|p| p[1].from - p[0].to - 2. * pad(window) < (p[1].at - p[0].at).abs() / speed) {
        raised = true;
        if window > 0.08 {
            window *= 0.7;
        } else if speed < 1e4 * limits.speed {
            speed *= 1.4;
        } else {
            break;
        }
    }
    let (mut lo, mut hi) = (lo.to_vec(), hi.to_vec());
    let (mut above, mut below) = (vec![1e9; t.len()], vec![-1e9; t.len()]);
    for p in pins {
        let near = |x: f64| x >= p.from - pad(window) - 1e-6 && x <= p.to + pad(window) + 1e-6;
        let nearest = t.partition_point(|x| *x < p.from).min(t.len() - 1);
        for i in (0..t.len()).filter(|i| near(t[*i]) || *i == nearest) {
            (lo[i], hi[i], above[i], below[i]) = (p.at, p.at, p.at, p.at);
        }
    }
    let mut f = string(t, &lo, &hi);
    limit(t, &mut above, speed);
    limit_up(t, &mut below, speed);
    for i in 0..f.len() {
        f[i] = f[i].min(above[i]).max(below[i]);
    }
    // The even path nearest to both sides of anything too fast, which also starts early.
    let mut low = f.clone();
    limit(t, &mut low, speed);
    limit_up(t, &mut f, speed);
    let mid: Vec<f64> = f.iter().zip(&low).map(|(a, b)| (a + b) / 2.).collect();
    (smooth(t, &smooth(t, &mid, window), window / 4.), raised)
}

/// Indexes of the fewest points that give the rest back with straight lines, within a slack.
pub fn simplify(t: &[f64], p: &[Vec<f64>], slack: impl Fn(usize) -> f64) -> Vec<usize> {
    let mut out = vec![0];
    let mut a = 0;
    while a + 1 < t.len() {
        let mut cone = vec![(f64::MIN, f64::MAX); p[0].len()];
        let mut good = a + 1;
        for b in a + 1..t.len() {
            let dt = (t[b] - t[a]).max(1e-9);
            if cone.iter().enumerate().all(|(k, c)| { let s = (p[b][k] - p[a][k]) / dt; s >= c.0 && s <= c.1 }) {
                good = b;
            }
            for (k, c) in cone.iter_mut().enumerate() {
                *c = (c.0.max((p[b][k] - p[a][k] - slack(b)) / dt), c.1.min((p[b][k] - p[a][k] + slack(b)) / dt));
            }
            if cone.iter().any(|c| c.0 > c.1) || b > good + 300 {
                break;
            }
        }
        out.push(good);
        a = good;
    }
    out
}

/// Fastest speed and hardest change of speed along a path, per second.
pub fn measure(t: &[f64], p: &[f64]) -> (f64, f64) {
    let speed: Vec<f64> = (1..t.len()).map(|i| (p[i] - p[i - 1]) / (t[i] - t[i - 1]).max(1e-6)).collect();
    let change = (1..speed.len()).map(|i| (speed[i] - speed[i - 1]).abs() / ((t[i + 1] - t[i - 1]) / 2.).max(1e-6));
    (speed.iter().fold(0., |m, v| m.max(v.abs())), change.fold(0., f64::max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(n: usize) -> Vec<f64> {
        (0..n).map(|i| i as f64 / 30.).collect()
    }

    /// The path must fix places exactly, and keep both limits, whatever the corridor does.
    #[test]
    fn limits_and_pins_hold_on_rough_corridors() {
        let mut seed = 7u64;
        let mut random = || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as f64 / (1u64 << 31) as f64 };
        for round in 0..300 {
            let t = clock(60 + (random() * 600.) as usize);
            let mut c = random();
            let middle: Vec<f64> = t.iter().map(|_| { if random() < 0.02 { c = random() } c + random() * 0.02 }).collect();
            let (lo, hi): (Vec<_>, Vec<_>) = middle.iter().map(|m| ((m - 0.05).max(0.2), (m + 0.05).clamp(0.2, 0.8))).map(|(a, b)| (a.min(b), b)).unzip();
            let end = t[t.len() - 1];
            let limits = Limits { speed: 0.4, acceleration: 0.8 };
            let pins = [Pin { from: end * 0.5, to: end * 0.5, at: 0.3 }];
            let some = if round % 2 == 0 { &pins[..] } else { &[] };
            let (p, raised) = path(&t, &lo, &hi, some, &limits);
            let (speed, change) = measure(&t, &p);
            assert!(!raised && speed <= 0.4001 && change <= 0.8 * 1.02, "{round}: {speed} {change}");
            assert!(p.iter().all(|v| (0.1999..=0.8001).contains(v)), "{round}");
            if !some.is_empty() {
                let i = t.iter().position(|x| *x >= end * 0.5).unwrap();
                assert!((p[i] - 0.3).abs() < 0.002, "{round}: {}", p[i]);
            }
        }
    }

    #[test]
    fn a_wobbling_subject_gets_a_still_camera() {
        let t = clock(900);
        let c: Vec<f64> = t.iter().map(|x| 0.5 + 0.02 * (x * 9.).sin()).collect();
        let (lo, hi): (Vec<_>, Vec<_>) = c.iter().map(|c| (c - 0.03, c + 0.03)).unzip();
        let (p, _) = path(&t, &lo, &hi, &[], &Limits { speed: 0.5, acceleration: 1. });
        assert!(measure(&t, &p).0 < 1e-6);
    }

    #[test]
    fn an_even_walk_gets_one_even_pan() {
        let t = clock(300);
        let (lo, hi): (Vec<_>, Vec<_>) = t.iter().map(|x| (0.2 + x * 0.05, 0.26 + x * 0.05)).unzip();
        let (p, _) = path(&t, &lo, &hi, &[], &Limits { speed: 0.5, acceleration: 1. });
        assert!((0..t.len()).all(|i| p[i] > lo[i] - 0.01 && p[i] < hi[i] + 0.01));
        let points: Vec<Vec<f64>> = p.iter().map(|v| vec![*v]).collect();
        assert!(simplify(&t, &points, |_| 0.003).len() < 8);
    }

    /// Three hours in one shot, with walls that always curve, must not take quadratic time.
    #[test]
    fn long_shots_stay_quick() {
        let t = clock(324_000);
        let (lo, hi): (Vec<_>, Vec<_>) = t.iter().map(|x| 0.5 + 0.25 * (x / 60.).sin()).map(|c| (c - 0.02, c + 0.02)).unzip();
        let start = std::time::Instant::now();
        let (p, _) = path(&t, &lo, &hi, &[], &Limits { speed: 0.5, acceleration: 1. });
        let points: Vec<Vec<f64>> = p.iter().map(|v| vec![*v]).collect();
        let kept = simplify(&t, &points, |_| 0.001).len();
        println!("{} frames in {:.2} s, {kept} keyframes", t.len(), start.elapsed().as_secs_f64());
        assert!(start.elapsed().as_secs_f64() < 10. && (0..t.len()).all(|i| p[i] > lo[i] - 0.01 && p[i] < hi[i] + 0.01));
    }
}
