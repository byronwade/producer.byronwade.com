//! Change the length of speech without changing its pitch, by overlapping short pieces that already line up.

/// `guide` is the same sound in one channel, used to line pieces up. `map` gives (source frame, output frame) pairs in order. The result covers the first output frame to the last.
pub fn stretch(x: &[f32], guide: &[f32], channels: usize, rate: u32, map: &[(f64, f64)]) -> Vec<f32> {
    let hop = (rate as f64 * 0.012) as usize;
    let size = hop * 2;
    let reach = (rate as f64 * 0.0075) as isize;
    let frames = x.len() / channels;
    let start = map[0].1;
    let length = (map[map.len() - 1].1 - start).round().max(0.) as usize;
    let window: Vec<f32> = (0..size).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * (i as f64 + 0.5) / size as f64).cos()) as f32).collect();
    let mut leg = 0;
    let mut source = |out: f64| {
        while leg + 2 < map.len() && out > map[leg + 1].1 {
            leg += 1;
        }
        let (a, b) = (map[leg], map[leg + 1]);
        a.0 + (out - a.1) * (b.0 - a.0) / (b.1 - a.1).max(1e-9)
    };
    let mut out = vec![0.; length * channels];
    let mut last: Option<isize> = None;
    for k in 0..=length / hop + 1 {
        let to = k as isize * hop as isize - hop as isize;
        let ideal = source(start + to as f64).round() as isize;
        let from = match last {
            // Carry straight on whenever that is close enough, so unstretched parts are exact copies.
            Some(l) => best(guide, l + hop as isize, ideal, reach, size),
            None => ideal,
        };
        last = Some(from);
        for (i, w) in window.iter().enumerate() {
            let (s, d) = (from + i as isize, to + i as isize);
            if (0..frames as isize).contains(&s) && (0..length as isize).contains(&d) {
                for c in 0..channels {
                    out[d as usize * channels + c] += x[s as usize * channels + c] * w;
                }
            }
        }
    }
    out
}

/// The place near `ideal` whose sound best matches what would naturally come next.
fn best(x: &[f32], next: isize, ideal: isize, reach: isize, size: usize) -> isize {
    let part = |at: isize| usize::try_from(at).ok().and_then(|a| x.get(a..a + size));
    let Some(want) = part(next) else { return ideal };
    let score = |at: isize, step: usize| {
        let Some(have) = part(at) else { return f32::MIN };
        let (mut cross, mut power) = (0f32, 1e-9f32);
        for (a, b) in want.iter().step_by(step).zip(have.iter().step_by(step)) {
            cross += a * b;
            power += b * b;
        }
        cross / power.sqrt()
    };
    let find = |low: isize, high: isize, by: usize, step: usize| {
        let mut top = (f32::MIN, ideal);
        let offered = if (low..=high).contains(&next) { Some(next) } else { None };
        for at in offered.into_iter().chain((low..=high).step_by(by)) {
            let s = score(at, step);
            if s > top.0 {
                top = (s, at);
            }
        }
        top.1
    };
    let step = (size / 256).clamp(1, 8);
    let rough = find(ideal - reach, ideal + reach, step, step);
    find((rough - step as isize).max(ideal - reach), (rough + step as isize).min(ideal + reach), 1, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_pitch_and_copies_exactly_when_nothing_changes() {
        let x: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.02).sin() * 0.4 + (i as f32 * 0.06).sin() * 0.2).collect();
        let same = stretch(&x, &x, 1, 48000, &[(1000., 0.), (41000., 40000.)]);
        let worst = same.iter().zip(&x[1000..]).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
        assert!(worst < 1e-5, "{worst}");
        let long = stretch(&x, &x, 1, 48000, &[(1000., 0.), (41000., 52000.)]);
        let turns = |v: &[f32]| v.windows(2).filter(|w| w[0] <= 0. && w[1] > 0.).count() as f64 / v.len() as f64;
        assert_eq!(long.len(), 52000);
        assert!((turns(&long) / turns(&x) - 1.).abs() < 0.01, "{}", turns(&long) / turns(&x));
    }
}
