//! Match two readings of one line, then choose the new timing within natural limits.
use crate::{dsp::median, speech::{Line, HOP, WIDTH}};

/// Seconds between compared rows.
const ROW: f64 = HOP * 2.;

fn distance(a: &[f32; WIDTH], b: &[f32; WIDTH]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / WIDTH as f32
}

/// Pairs of times, original and replacement, that hold the same sound. Words found in only one of the two are skipped.
pub fn pairs(a: &Line, b: &Line) -> Vec<(f64, f64)> {
    let (n, m) = (a.rows.len(), b.rows.len());
    let loud = |l: &Line, i: usize| l.loud[i * 2];
    // What two unrelated speech sounds usually measure, so that costs mean the same for any pair of voices.
    let (la, lb): (Vec<usize>, Vec<usize>) = ((0..n).filter(|i| loud(a, *i)).collect(), (0..m).filter(|i| loud(b, *i)).collect());
    if la.is_empty() || lb.is_empty() {
        return vec![];
    }
    let usual = median((0..2000).map(|i| distance(&a.rows[la[i * 7919 % la.len()]], &b.rows[lb[i * 104729 % lb.len()]]) as f64).collect()) as f32;
    const OPEN: f32 = 0.8;
    let skip = |l: bool| if l { 0.52 } else { 0.1 };
    let far = f32::MAX / 4.;
    // Rows two back, one back and now, each with a margin column.
    let mut best = vec![vec![far; m + 1]; 3];
    let mut gap = vec![vec![far; m + 1]; 3];
    let mut near = vec![vec![1f32; m + 1]; 3];
    let mut steps = vec![0u8; (n + 1) * (m + 1)];
    best[2][0] = 0.;
    gap[2][0] = 0.;
    for j in 1..=m {
        gap[2][j] = gap[2][j - 1] + skip(loud(b, j - 1));
        best[2][j] = gap[2][j];
        steps[j] = 4 | 16;
    }
    for i in 1..=n {
        for v in [&mut best, &mut gap] {
            v.rotate_left(1);
        }
        near.rotate_left(1);
        let down = skip(loud(a, i - 1));
        gap[2][0] = gap[1][0] + down;
        best[2][0] = gap[2][0];
        steps[i * (m + 1)] = 4 | 8;
        for j in 1..=m {
            let d = distance(&a.rows[i - 1], &b.rows[j - 1]) / usual;
            near[2][j] = d;
            let across = skip(loud(b, j - 1));
            // Skipping: from a match it costs a little extra to begin.
            let (up, left) = ((best[1][j] + OPEN).min(gap[1][j]) + down, (best[2][j - 1] + OPEN).min(gap[2][j - 1]) + across);
            let mut step = if up <= left { 8 } else { 16 };
            // Remember whether the skip began here.
            if up <= left && gap[1][j] > best[1][j] + OPEN || up > left && gap[2][j - 1] > best[2][j - 1] + OPEN {
                step |= 32;
            }
            gap[2][j] = up.min(left);
            let mut top = (best[1][j - 1] + 2. * d, 1);
            if j > 1 {
                let c = best[1][j - 2] + 1.5 * (d + near[2][j - 1]) + 0.05;
                if c < top.0 {
                    top = (c, 2);
                }
            }
            if i > 1 {
                let c = best[0][j - 1] + 1.5 * (d + near[1][j]) + 0.05;
                if c < top.0 {
                    top = (c, 3);
                }
            }
            if gap[2][j] < top.0 {
                top = (gap[2][j], 4);
            }
            best[2][j] = top.0;
            steps[i * (m + 1) + j] = step | top.1;
        }
    }
    let (mut i, mut j, mut skipping) = (n, m, false);
    let mut out = Vec::new();
    while i > 0 && j > 0 {
        let s = steps[i * (m + 1) + j];
        if skipping || s & 7 == 4 {
            skipping = s & 32 == 0;
            if s & 8 != 0 {
                i -= 1;
            } else {
                j -= 1;
            }
            continue;
        }
        if loud(a, i - 1) && loud(b, j - 1) {
            out.push(((i as f64 - 0.5) * ROW, (j as f64 - 0.5) * ROW));
        }
        match s & 7 {
            1 => (i, j) = (i - 1, j - 1),
            2 => (i, j) = (i - 1, j - 2),
            _ => (i, j) = (i - 2, j - 1),
        }
    }
    out.reverse();
    out
}

/// A moment in the replacement that may move.
#[derive(Clone, Copy, Debug)]
pub struct Knot {
    pub from: f64,
    /// Where it should land, and how much that matters.
    pub target: Option<(f64, f64)>,
    /// Limits on the length of the stretch that follows, and how much a change of length costs.
    pub shortest: f64,
    pub longest: f64,
    pub stiff: f64,
}

const GRID: f64 = 0.002;

/// The best time for every knot. None if no timing fits the limits.
pub fn solve(knots: &[Knot]) -> Option<Vec<f64>> {
    [1.5, 5.].into_iter().find_map(|reach| within(knots, reach))
}

fn within(knots: &[Knot], reach: f64) -> Option<Vec<f64>> {
    let anchors: Vec<(f64, f64)> = knots.iter().filter_map(|k| Some((k.from, k.target?.0))).collect();
    let guess = |t: f64| match anchors.iter().position(|a| a.0 >= t) {
        None => anchors.last().map_or(t, |a| a.1 + t - a.0),
        Some(0) => anchors[0].1 + t - anchors[0].0,
        Some(i) => {
            let (p, q) = (anchors[i - 1], anchors[i]);
            p.1 + (q.1 - p.1) * (t - p.0) / (q.0 - p.0).max(1e-9)
        }
    };
    let wide = (reach / GRID) as i64;
    let states = (wide * 2 + 1) as usize;
    let cost = |k: &Knot, cell: i64| {
        if cell < 0 {
            return f32::INFINITY;
        }
        k.target.map_or(0., |(t, weight)| {
            let miss = ((cell as f64 * GRID - t).abs() / 0.02) as f32;
            // Past 100 ms a miss is a miss; do not wreck the neighbors for it.
            weight as f32 * if miss < 5. { miss * miss } else { 25. + (miss - 5.) * 2. }
        })
    };
    let mut start = (guess(knots[0].from) / GRID).round() as i64 - wide;
    let mut score: Vec<f32> = (0..states).map(|s| cost(&knots[0], start + s as i64)).collect();
    let mut starts = vec![start];
    let mut back: Vec<Vec<u16>> = Vec::new();
    for pair in knots.windows(2) {
        let (k, next) = (&pair[0], &pair[1]);
        let long = next.from - k.from;
        let shortest = (k.shortest / GRID).ceil() as i64;
        let longest = if k.longest.is_finite() { ((k.longest / GRID).floor() as i64).max(shortest) } else { i64::MAX };
        let at = (guess(next.from) / GRID).round() as i64 - wide;
        let mut new = vec![f32::INFINITY; states];
        let mut from = vec![0u16; states];
        if longest == i64::MAX {
            // A pause may take any length, so only the best state far enough back matters.
            let (mut best, mut which, mut seen) = (f32::INFINITY, 0, 0i64);
            for s in 0..states as i64 {
                while seen < states as i64 && start + seen <= at + s - shortest {
                    if score[seen as usize] < best {
                        (best, which) = (score[seen as usize], seen as u16);
                    }
                    seen += 1;
                }
                new[s as usize] = best + cost(next, at + s);
                from[s as usize] = which;
            }
        } else {
            let price: Vec<f32> = (shortest..=longest).map(|d| (k.stiff * (d as f64 * GRID / long.max(GRID)).max(0.01).ln().powi(2)) as f32).collect();
            for s in 0..states as i64 {
                for (d, p) in (shortest..).zip(&price) {
                    let q = at + s - d - start;
                    if (0..states as i64).contains(&q) && score[q as usize] + p < new[s as usize] {
                        new[s as usize] = score[q as usize] + p;
                        from[s as usize] = q as u16;
                    }
                }
                new[s as usize] += cost(next, at + s);
            }
        }
        (score, start) = (new, at);
        starts.push(at);
        back.push(from);
    }
    let mut s = (0..states).min_by(|a, b| score[*a].total_cmp(&score[*b]))?;
    if !score[s].is_finite() {
        return None;
    }
    let mut out = vec![0.; knots.len()];
    for i in (0..knots.len()).rev() {
        out[i] = (starts[i] + s as i64) as f64 * GRID;
        if i > 0 {
            s = back[i - 1][s] as usize;
        }
    }
    // Take off the last millisecond of rounding, so parts that need no change get none.
    for i in (0..knots.len()).rev() {
        let next = knots.get(i + 1).map(|n| out[i + 1] - n.from + knots[i].from);
        for exact in [knots[i].target.map(|t| t.0), next].into_iter().flatten() {
            if (out[i] - exact).abs() <= GRID * 0.75 {
                out[i] = exact;
                break;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_stays_inside_the_limits() {
        let speech = |from: f64, to: f64, target: f64| Knot { from, target: Some((target, 1.)), shortest: (to - from) / 1.3, longest: (to - from) * 1.3, stiff: 1. };
        // The middle target asks for three times the length. The pause after it can make up the rest.
        let mut knots = [speech(0.1, 0.3, 0.5), speech(0.3, 0.5, 1.1), speech(0.5, 0.9, 1.3), speech(0.9, 0.9, 1.7)];
        knots[2] = Knot { shortest: 0.02, longest: f64::INFINITY, stiff: 0., ..knots[2] };
        let t = solve(&knots).unwrap();
        assert!((0.153..=0.261).contains(&(t[1] - t[0])), "{t:?}");
        assert!((0.153..=0.261).contains(&(t[2] - t[1])), "{t:?}");
        assert!((t[3] - 1.7).abs() < 0.003, "{t:?}");
    }
}
