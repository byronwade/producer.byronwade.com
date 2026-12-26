//! Diarization error rate, counted in steps of 10 ms with overlap included. Speakers are
//! matched to the truth in the way that suits the result best, as is usual for this measure.

#[derive(Clone, Debug, Default)]
pub struct Score {
    /// Speaker time in the truth. Two people at once count twice.
    pub time: f64,
    pub missed: f64,
    pub extra: f64,
    pub confused: f64,
    /// Truth speaker for each speaker in the result.
    pub names: Vec<Option<usize>>,
}

impl Score {
    pub fn der(&self) -> f64 {
        (self.missed + self.extra + self.confused) / self.time
    }
    pub fn add(&mut self, other: &Score) {
        self.time += other.time;
        self.missed += other.missed;
        self.extra += other.extra;
        self.confused += other.confused;
    }
    pub fn show(&self) -> String {
        let p = |v: f64| 100. * v / self.time;
        format!("DER {:5.1}% (missed {:4.1}, extra {:4.1}, wrong person {:4.1})", 100. * self.der(), p(self.missed), p(self.extra), p(self.confused))
    }
}

pub type Turns = [(usize, f64, f64)];

fn grid(turns: &Turns, steps: usize) -> Vec<Vec<bool>> {
    let people = turns.iter().map(|t| t.0 + 1).max().unwrap_or(0);
    let mut out = vec![vec![false; steps]; people];
    for (who, a, b) in turns {
        let at = |t: f64| ((t * 100.).round() as usize).min(steps);
        out[*who][at(*a)..at(*b)].fill(true);
    }
    out
}

/// The matching with the most shared time, by trying every one.
fn best(shared: &[Vec<usize>], row: usize, used: u32) -> (usize, Vec<Option<usize>>) {
    if row == shared.len() {
        return (0, vec![]);
    }
    let mut top = best(shared, row + 1, used);
    top.1.insert(0, None);
    for t in (0..shared[row].len()).filter(|t| used >> t & 1 == 0 && shared[row][*t] > 0) {
        let (sum, mut names) = best(shared, row + 1, used | 1 << t);
        if sum + shared[row][t] > top.0 {
            names.insert(0, Some(t));
            top = (sum + shared[row][t], names);
        }
    }
    top
}

/// `collar` seconds on each side of every true boundary are not counted.
pub fn score(truth: &Turns, found: &Turns, seconds: f64, collar: f64) -> Score {
    let steps = (seconds * 100.).round() as usize;
    let (t, f) = (grid(truth, steps), grid(found, steps));
    let mut count = vec![true; steps];
    for edge in truth.iter().flat_map(|t| [t.1, t.2]) {
        let at = |v: f64| ((v * 100.).round().max(0.) as usize).min(steps);
        count[at(edge - collar)..at(edge + collar)].fill(false);
    }
    let shared: Vec<Vec<usize>> = f.iter().map(|f| t.iter().map(|t| (0..steps).filter(|i| count[*i] && t[*i] && f[*i]).count()).collect()).collect();
    let names = best(&shared, 0, 0).1;
    let mut s = Score { names: names.clone(), ..Default::default() };
    for i in (0..steps).filter(|i| count[*i]) {
        let real = t.iter().filter(|t| t[i]).count();
        let said = f.iter().filter(|f| f[i]).count();
        let right = f.iter().zip(&names).filter(|(f, n)| f[i] && n.is_some_and(|n| t[n][i])).count();
        s.time += real as f64 / 100.;
        s.missed += real.saturating_sub(said) as f64 / 100.;
        s.extra += said.saturating_sub(real) as f64 / 100.;
        s.confused += (real.min(said) - right) as f64 / 100.;
    }
    s
}

#[test]
fn the_scorer_agrees_with_cases_worked_by_hand() {
    let truth = [(0, 0., 10.), (1, 8., 20.)];
    let check = |found: &Turns, collar: f64, want: [f64; 4]| {
        let s = score(&truth, found, 25., collar);
        for (a, b) in [s.time, s.missed, s.extra, s.confused].into_iter().zip(want) {
            assert!((a - b).abs() < 1e-6, "{s:?}");
        }
    };
    // Right, with the numbers swapped.
    check(&[(1, 0., 10.), (0, 8., 20.)], 0., [22., 0., 0., 0.]);
    // Overlap missed: the second voice is lost for two seconds.
    check(&[(0, 0., 10.), (1, 10., 20.)], 0., [22., 2., 0., 0.]);
    // Everything given to one person, and two seconds of silence called speech.
    check(&[(0, 0., 22.)], 0., [22., 2., 2., 8.]);
    // One voice split in two.
    check(&[(0, 0., 10.), (1, 8., 15.), (2, 15., 20.)], 0., [22., 0., 0., 5.]);
    // A boundary 0.2 s late does not count inside the collar. The four boundaries take
    // 0.25 + 0.75 + 0.75 + 0.25 s of speaker time with them.
    check(&[(0, 0., 10.2), (1, 8.2, 20.)], 0.25, [20., 0., 0., 0.]);
}
