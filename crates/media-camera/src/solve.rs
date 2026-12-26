//! From followed marks to a camera path. Two well separated pictures give the first
//! guess, neighbors are added one by one, and everything is improved together. Then
//! every remaining picture is placed against the finished points.
use crate::{
    bundle::{Flaw, Near, Problem, Seen, KNOTS},
    geometry::{angle, locate, median, place, polish, relative, turn_only, Cam, Pair},
    track::Track,
    Result,
};
use nalgebra::Vector3;

/// Distance given to things too far away to measure, in units of the first camera move.
const FAR: f64 = 1000.;

pub struct Shot<'a> {
    pub tracks: &'a [Track],
    pub frames: usize,
    /// Tracking size, in square pixels.
    pub size: (f64, f64),
    pub fps: f64,
    /// Seconds into the file where the shot begins.
    pub start: f64,
}

#[derive(Clone, Copy)]
pub enum Lens {
    /// To be found. With a focal length in tracking pixels, that is tried as well, and is
    /// where a shot that says nothing about its lens ends up.
    Free(Option<f64>),
    Known(f64),
}

pub struct Spot {
    pub at: Vector3<f64>,
    pub miss: f64,
    pub track: usize,
    /// Widest angle it was seen from, in degrees. Small means its distance is unsure.
    pub angle: f64,
}

/// The same shot solved again from marks that no other solve used, with a lens of its own.
/// How far these differ from the solution is how far the solution can be trusted.
pub struct Check {
    pub f: f64,
    pub cams: Vec<Cam>,
    /// For each spot of the solution, where these cameras put it.
    pub points: Vec<Option<Vector3<f64>>>,
}

pub struct Solution {
    pub cams: Vec<Cam>,
    pub f: f64,
    pub points: Vec<Spot>,
    /// Typical miss in each picture, in tracking pixels.
    pub misses: Vec<f64>,
    pub rms: f64,
    pub median: f64,
    pub p95: f64,
    /// Marks long enough to judge, and how many did not obey the camera.
    pub judged: usize,
    pub refused: usize,
    /// Share of the used points whose distance is really known.
    pub depth: f64,
    /// Solved only because `force` was set, with too little travel to measure depth.
    pub forced: bool,
    pub angle: f64,
    pub keys: usize,
    /// How strongly the lens bends lines, as in `bundle::straight`. Zero when too small to be sure of.
    pub bend: f64,
    /// About how much the lens lengthens or shortens during the shot, as a share. Zero when
    /// it seems to stay the same.
    pub zoom: f64,
}

struct State {
    cams: Vec<Option<Cam>>,
    points: Vec<Option<Vector3<f64>>>,
    f: f64,
}

type Sights = Vec<(usize, (f64, f64))>;

struct Work<'a> {
    shot: &'a Shot<'a>,
    /// Picture numbers used for the main solve.
    keys: Vec<usize>,
    /// For each track, the keys that saw it.
    sights: Vec<Sights>,
    /// One pixel at a 1280-wide tracking size.
    px: f64,
    free: bool,
    lean: f64,
}

/// How much of the picture two views disagree about after a turn on the spot.
#[derive(Default)]
struct Parallax {
    share: f64,
    middle: f64,
    count: usize,
}

impl Shot<'_> {
    /// Focal length of a lens this many degrees across the long side.
    fn lens(&self, degrees: f64) -> f64 {
        self.size.0.max(self.size.1) / 2. / (degrees.to_radians() / 2.).tan()
    }
    fn when(&self, frame: usize) -> String {
        format!("{:.1} s", self.start + frame as f64 / self.fps)
    }
    fn cell(&self, p: (f64, f64)) -> usize {
        let part = |v: f64, size: f64| ((v / size + 0.5) * 8.).clamp(0., 7.) as usize;
        part(p.1, self.size.1) * 8 + part(p.0, self.size.0)
    }
    /// Share of the picture's parts whose middle value is over the limit.
    fn share(&self, list: impl Iterator<Item = ((f64, f64), f64)>, limit: f64) -> f64 {
        let mut cells = vec![vec![]; 64];
        list.for_each(|(p, v)| cells[self.cell(p)].push(v));
        let used: Vec<_> = cells.iter_mut().filter(|c| c.len() > 1).map(|c| median(c) > limit).collect();
        used.iter().filter(|v| **v).count() as f64 / used.len().max(1) as f64
    }
}

fn keyframes(shot: &Shot) -> Vec<usize> {
    let mut by_frame: Vec<Vec<u32>> = vec![vec![]; shot.frames];
    for (i, t) in shot.tracks.iter().enumerate() {
        for (k, p) in t.path.iter().enumerate() {
            if p.is_some() && t.first + k < shot.frames {
                by_frame[t.first + k].push(i as u32);
            }
        }
    }
    let moved = |a: usize, b: usize| {
        let mut list: Vec<f64> = by_frame[a].iter().filter_map(|i| {
            let t = &shot.tracks[*i as usize];
            let (p, q) = (t.at(a)?, t.at(b)?);
            Some((p.0 - q.0).hypot(p.1 - q.1))
        }).collect();
        (median(&mut list), list.len())
    };
    let total: f64 = (1..shot.frames).map(|i| moved(i - 1, i).0).sum();
    // Enough for a short slow move, and a bounded number for a long one.
    let gap = (shot.size.0 * 0.025).min(total / 14.).max(total / 400.);
    let mut keys = vec![0];
    for i in 1..shot.frames {
        let last = *keys.last().unwrap();
        let (far, shared) = moved(last, i);
        if far >= gap || by_frame[last].len() < 12 || (shared * 10 < by_frame[last].len() * 6 && i > last + 1) || i + 1 == shot.frames {
            keys.push(i);
        }
    }
    keys
}

impl Work<'_> {
    fn pairs(&self, i: usize, j: usize) -> Vec<Pair> {
        let (a, b) = (self.keys[i], self.keys[j]);
        self.shot.tracks.iter().filter_map(|t| Some((t.at(a)?, t.at(b)?))).collect()
    }

    fn lenses(&self, lens: Lens) -> Vec<f64> {
        match lens {
            Lens::Known(f) => vec![f],
            Lens::Free(near) => [100., 78., 62., 48., 36., 26., 18.].iter().map(|d| self.shot.lens(*d)).chain(near).collect(),
        }
    }

    fn parallax(&self, i: usize, j: usize, lens: Lens) -> Parallax {
        let pairs = self.pairs(i, j);
        if pairs.len() < 12 {
            return Parallax { count: pairs.len(), ..Parallax::default() };
        }
        // Whichever lens makes a turn on the spot look best gets the benefit of the doubt.
        let test = |f: f64| {
            let off = turn_only(&pairs, f).1;
            (median(&mut off.clone()), f, off)
        };
        let mut best = self.lenses(lens).into_iter().map(test).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        if let Lens::Free(_) = lens {
            let mut step = 1.15f64;
            for _ in 0..6 {
                for f in [best.1 * step, best.1 / step] {
                    let t = test(f);
                    if t.0 < best.0 {
                        best = t;
                    }
                }
                step = step.sqrt();
            }
        }
        let (middle, _, off) = best;
        // Both by marks and by area, so neither a busy subject nor a sparse corner decides alone.
        let marks = off.iter().filter(|e| **e > 1.5 * self.px).count() as f64 / off.len() as f64;
        let share = self.shot.share(pairs.iter().map(|p| p.0).zip(off), 1.5 * self.px).min(marks);
        Parallax { share, middle, count: pairs.len() }
    }

    /// What a track looked like to the cameras already placed.
    fn views(&self, s: &State, track: usize) -> Vec<(Cam, (f64, f64))> {
        self.sights[track].iter().filter_map(|(k, q)| Some((s.cams[*k]?, *q))).collect()
    }

    fn add_points(&self, s: &mut State) {
        let mut new: Vec<(usize, Option<Vector3<f64>>)> = (0..s.points.len()).filter(|i| s.points[*i].is_none()).map(|i| (i, None)).collect();
        let view: &State = s;
        crate::each(&mut new, |(i, x)| {
            let seen = self.views(view, *i);
            if seen.len() >= 2 {
                *x = place(&seen, view.f, FAR, 2. * self.px);
            }
        });
        new.into_iter().for_each(|(i, x)| s.points[i] = x);
    }

    fn clean(&self, s: &mut State, limit: f64) {
        for i in 0..s.points.len() {
            let Some(x) = s.points[i] else { continue };
            let mut miss: Vec<f64> = self.views(s, i).iter().map(|v| v.0.miss(s.f, &x, v.1).map_or(1e4, |e| e.norm())).collect();
            if median(&mut miss) > limit {
                s.points[i] = None;
            }
        }
    }

    fn problem(&self, s: &State) -> (Problem, Vec<usize>, Vec<usize>) {
        let cams: Vec<usize> = (0..s.cams.len()).filter(|k| s.cams[*k].is_some()).collect();
        let mut index = vec![usize::MAX; s.cams.len()];
        cams.iter().enumerate().for_each(|(i, k)| index[*k] = i);
        let mut used = Vec::new();
        let mut p = Problem { cams: cams.iter().map(|k| s.cams[*k].unwrap()).collect(), points: vec![], seen: vec![], f: s.f, free_lens: self.free, lean: self.lean, bend: 0., free_bend: false, zoom: [0.; KNOTS], free_zoom: false, middle: [0.; 2], near: None, when: cams.iter().map(|k| self.keys[*k] as f64 / (self.shot.frames - 1) as f64).collect(), half: self.shot.size.0.max(self.shot.size.1) / 2., scale: self.px };
        for (i, x) in s.points.iter().enumerate() {
            let Some(x) = x else { continue };
            let seen: Vec<Seen> = self.sights[i].iter().filter(|o| index[o.0] != usize::MAX).map(|o| Seen { cam: index[o.0], at: o.1 }).collect();
            if seen.len() >= 2 {
                used.push(i);
                p.points.push(*x);
                p.seen.push(seen);
            }
        }
        (p, cams, used)
    }

    fn improve(&self, s: &mut State, rounds: usize) {
        let (mut p, cams, used) = self.problem(s);
        p.improve(rounds);
        s.f = p.f;
        cams.iter().zip(&p.cams).for_each(|(k, c)| s.cams[*k] = Some(*c));
        used.iter().zip(&p.points).for_each(|(i, x)| s.points[*i] = Some(*x));
    }

    /// Whether the marks would fit clearly better through a lens that bends lines, and then
    /// through one that also zooms. A small error can look like a sure answer to the wrong
    /// question, so the fit itself has to improve. On test shots with a plain lens it
    /// improved by less than 1%.
    fn lens(&self, s: &State) -> (f64, f64) {
        let (mut p, ..) = self.problem(s);
        // A lens entered a little wrong must not look like a zoom.
        p.free_lens = true;
        p.improve(30);
        let plain = p.cost();
        p.free_bend = true;
        p.improve(30);
        let bent = p.cost();
        let bend = if bent < 0.98 * plain && p.bend.abs() > 0.004 && p.bend.abs() > 6. * p.doubt()[1] { p.bend } else { 0. };
        p.free_zoom = true;
        p.improve(30);
        let sure = p.zoom.iter().zip(&p.doubt()[2..]).any(|(z, unsure)| z.abs() > 0.01 && z.abs() > 6. * unsure);
        let (low, high) = p.zoom.iter().fold((0f64, 0f64), |r, z| (r.0.min(*z), r.1.max(*z)));
        (bend, if sure && p.cost() < 0.95 * bent { high - low } else { 0. })
    }

    fn begin(&self, i: usize, j: usize, f: f64) -> Vec<State> {
        relative(&self.pairs(i, j), f, 1.2 * self.px).into_iter().map(|(r, t)| {
            let mut cams = vec![None; self.keys.len()];
            cams[i] = Some(Cam::home());
            cams[j] = Some(Cam { r, t });
            let mut s = State { cams, points: vec![None; self.sights.len()], f };
            self.add_points(&mut s);
            self.improve(&mut s, 10);
            s
        }).collect()
    }

    /// Place more cameras, nearest first, within a range of keys.
    fn grow(&self, s: &mut State, low: usize, high: usize) {
        let mut stuck = vec![false; self.keys.len()];
        let mut last = s.cams.iter().flatten().count();
        loop {
            let near = |k: usize| (0..s.cams.len()).filter(|o| s.cams[*o].is_some()).min_by_key(|o| o.abs_diff(k));
            let next = (low..=high).filter(|k| s.cams[*k].is_none() && !stuck[*k]).filter_map(|k| near(k).map(|o| (k, o))).min_by_key(|(k, o)| k.abs_diff(*o));
            let Some((k, from)) = next.filter(|(k, o)| k.abs_diff(*o) <= 3) else { break };
            let seen: Vec<_> = self.sights.iter().zip(&s.points).filter_map(|(o, x)| {
                let at = o.binary_search_by_key(&k, |o| o.0).ok()?;
                Some(((*x)?, o[at].1))
            }).collect();
            let start = s.cams[from].unwrap();
            let found = (seen.len() >= 12).then(|| locate(&seen, s.f, start)).flatten().filter(|(_, miss)| {
                let good = miss.iter().filter(|m| **m < 3. * self.px).count();
                good >= 12 && good * 3 > miss.len()
            });
            let Some((cam, _)) = found else {
                stuck[k] = true;
                continue;
            };
            s.cams[k] = Some(cam);
            self.add_points(s);
            let count = s.cams.iter().flatten().count();
            if count >= last + 2 + last / 4 {
                self.improve(s, 6);
                self.clean(s, 3. * self.px);
                last = count;
            }
        }
        self.improve(s, 12);
        self.clean(s, 2.5 * self.px);
        self.add_points(s);
    }

    /// How badly a start explains the marks around it. Unexplained marks cost the most.
    fn score(&self, s: &State, low: usize, high: usize) -> f64 {
        let cap = 2. * self.px;
        let (mut sum, mut count) = (0., 0);
        for (i, o) in self.sights.iter().enumerate() {
            let inside: Vec<_> = o.iter().filter(|o| o.0 >= low && o.0 <= high).collect();
            if inside.len() < 3 {
                continue;
            }
            count += 1;
            let miss = s.points[i].map(|x| {
                let mut list: Vec<f64> = inside.iter().map(|(k, q)| s.cams[*k].and_then(|c| c.miss(s.f, &x, *q)).map_or(cap, |e| e.norm())).collect();
                median(&mut list).min(cap)
            });
            sum += miss.unwrap_or(cap);
        }
        sum / count.max(1) as f64
    }
}

const LITTLE: &str = "The camera travels too little in this shot for depth to be measured. Use a longer part, or a shot where the camera moves further.";

/// How many times a shot is solved again to see whether it gives the same answer.
pub const CHECKS: usize = 4;

/// Solve again from separate marks, each time leaning towards a different lens. Where the shot
/// itself decides, all of them agree. Where it does not, they end up far apart.
pub fn check(shot: &Shot, s: &mut Solution, force: bool) -> Result<Vec<Check>> {
    let mut list = Vec::new();
    let mut angles = Vec::new();
    for (k, degrees) in [30., 45., 65., 95.].into_iter().enumerate() {
        let part: Vec<Track> = shot.tracks.iter().skip(k).step_by(CHECKS).cloned().collect();
        let Ok(o) = path(&Shot { tracks: &part, ..*shot }, Lens::Free(Some(shot.lens(degrees))), true) else { continue };
        angles.push(o.angle);
        // Every other one measures from the first half of what was seen, the rest from the second.
        let mut points: Vec<_> = s.points.iter().map(|p| (p, None)).collect();
        crate::each(&mut points, |(p, at)| {
            let t = &shot.tracks[p.track];
            let seen: Vec<_> = (t.first..(t.first + t.path.len()).min(shot.frames)).filter_map(|i| Some((o.cams[i], t.at(i)?))).collect();
            let (a, b) = seen.split_at(seen.len() / 2);
            let half = thin(if k % 2 == 0 { a } else { b }, 30);
            *at = (half.len() > 1).then(|| place(&half, o.f, FAR, f64::MAX)).flatten();
        });
        list.push(Check { f: o.f, cams: o.cams, points: points.into_iter().map(|p| p.1).collect() });
    }
    // A wrong lens makes a plain turn of the camera look like travel. When one of the checks can
    // do almost without travel, what the others see may be no more than that.
    if angles.iter().any(|a| *a < 1.1) {
        if !force {
            return Err(LITTLE.into());
        }
        s.forced = true;
    }
    Ok(list)
}

/// Flaws that real lenses have and that hardly show in the fit: a focal length that changes this
/// much from the first picture to the last, and a middle this far off, as a share of the width.
const SHIFT: f64 = 0.007;
const ASIDE: f64 = 0.03;

/// How far the distances may be off because of small flaws in the lens, as a share. Every check
/// assumes the same flawless lens, so they cannot show it. Here the whole shot is fitted again
/// allowing such flaws, each time leaning towards other ones. Where the marks show the flaw, all
/// of them find it. Where they cannot show it, each stays where it leans. Either way the
/// distances move as far as they may be wrong. Also gives the lens that each fit found.
pub fn sway(shot: &Shot, s: &Solution) -> (f64, Vec<f64>) {
    let keys = keyframes(shot);
    let deep: Vec<&Spot> = s.points.iter().filter(|p| p.angle > 1.).collect();
    let half = shot.size.0.max(shot.size.1) / 2.;
    let build = |near| {
        let mut p = Problem { cams: keys.iter().map(|k| s.cams[*k]).collect(), points: vec![], seen: vec![], f: s.f, free_lens: true, lean: s.f, bend: 0., free_bend: false, zoom: [0.; KNOTS], free_zoom: false, middle: [0.; 2], near, when: keys.iter().map(|k| *k as f64 / (shot.frames - 1) as f64).collect(), half, scale: half / 640. };
        for d in &deep {
            let seen: Vec<Seen> = keys.iter().enumerate().filter_map(|(cam, k)| Some(Seen { cam, at: shot.tracks[d.track].at(*k)? })).collect();
            if seen.len() > 1 {
                p.points.push(d.at);
                p.seen.push(seen);
            }
        }
        p
    };
    let far = |p: &Problem| -> Vec<f64> {
        let home = p.cams[0].center();
        let way = p.cams.iter().map(|c| (c.center() - home).norm()).fold(1e-12, f64::max);
        p.points.iter().zip(&p.seen).map(|(x, seen)| (x - p.cams[seen[seen.len() / 2].cam].center()).norm() / way).collect()
    };
    let plain = build(None);
    if plain.points.len() < 12 {
        return (1., vec![]);
    }
    let count: usize = plain.seen.iter().map(|s| s.len()).sum();
    let noise = (plain.cost() / (2 * count) as f64).sqrt();
    let aside = ASIDE * shot.size.0 / half;
    let mut runs = [(1., 1., 1.), (-1., -1., 1.), (1., -1., -1.), (-1., 1., -1.)].map(|lean| (lean, 1., s.f));
    crate::each(&mut runs, |((z, x, y), most, f)| {
        let flaw = Flaw { zoom: std::array::from_fn(|k| *z * SHIFT * (k + 1) as f64 / KNOTS as f64), middle: [*x * aside, *y * aside] };
        let mut p = build(Some(Near { flaw, weight: (noise / SHIFT, noise / aside) }));
        (p.zoom, p.middle) = (flaw.zoom, flaw.middle);
        p.improve(60);
        *f = p.f;
        let mut off: Vec<f64> = far(&p).iter().zip(far(&plain)).map(|(a, b)| (a / b - 1.).abs()).collect();
        off.sort_by(f64::total_cmp);
        *most = off[off.len() * 19 / 20].min(1.);
    });
    (runs.iter().map(|r| r.1).fold(0., f64::max), runs.iter().map(|r| r.2).collect())
}

/// One solve from all the marks given.
pub fn path(shot: &Shot, lens: Lens, force: bool) -> Result<Solution> {
    let px = shot.size.0.max(shot.size.1) / 1280.;
    let long = shot.tracks.iter().filter(|t| t.path.len() >= 6);
    if long.count() < 24 {
        return Err("There is too little detail to follow in this shot. It needs textured, sharp things that stay in view, not plain walls or blur.".into());
    }
    // At rest means most of the picture is in the same place however long one waits.
    let still = [1, 2, 4, 8].iter().all(|part| {
        let gap = (shot.frames - 1) / part;
        (0..*part).all(|k| {
            let far: Vec<_> = shot.tracks.iter().filter_map(|t| {
                let (p, q) = (t.at(k * gap)?, t.at((k + 1) * gap)?);
                Some((p, (p.0 - q.0).hypot(p.1 - q.1)))
            }).collect();
            let marks = far.iter().filter(|d| d.1 > 1.5 * px).count() as f64 / far.len().max(1) as f64;
            far.len() >= 12 && shot.share(far.into_iter(), 1.5 * px).min(marks) < 0.35
        })
    });
    if still {
        return Err("The camera stands still in this shot, so its place in the scene cannot be worked out. Use a shot where the camera itself travels.".into());
    }

    let keys = keyframes(shot);
    let sights: Vec<Sights> = shot.tracks.iter().map(|t| {
        keys.iter().enumerate().filter_map(|(k, f)| Some((k, t.at(*f)?))).collect()
    }).collect();
    let w = Work { shot, keys, sights, px, free: matches!(lens, Lens::Free(_)), lean: match lens {
        Lens::Known(f) | Lens::Free(Some(f)) => f,
        Lens::Free(None) => shot.lens(58.),
    } };
    let n = w.keys.len();
    if n < 3 {
        return Err("The camera hardly moves in this shot. Use a shot where the camera itself travels.".into());
    }

    // Which two pictures show depth best?
    let gaps = [1usize, 2, 3, 5, 8, 12, 18, 26];
    let mut tries: Vec<(usize, usize, Parallax)> = (0..n).step_by((n / 40).max(1))
        .flat_map(|i| gaps.iter().map(move |g| (i, i + g)))
        .filter(|(_, j)| *j < n)
        .map(|(i, j)| (i, j, Parallax::default()))
        .collect();
    crate::each(&mut tries, |t| t.2 = w.parallax(t.0, t.1, lens));
    let live = shot.tracks.iter().map(|t| t.path.len()).sum::<usize>() / shot.frames;
    let most = tries.iter().filter(|t| t.2.count >= 24.max(live / 4)).map(|t| t.2.share).fold(0., f64::max);
    if most < 0.35 {
        return Err("The camera only turns or zooms from one spot, as on a tripod, so there is no depth to measure. For a match move, use a shot where the camera itself travels. For a pan, use stabilizing or a flat track instead.".into());
    }
    let value = |p: &Parallax| (p.middle / (12. * px)).min(1.) * p.share * (p.count as f64 / live.max(1) as f64).min(0.6) * if p.count < 24 { 0.01 } else { 1. };
    tries.sort_by(|a, b| value(&b.2).total_cmp(&value(&a.2)));

    let mut best: Option<(f64, State)> = None;
    let mut used: Vec<(usize, usize)> = Vec::new();
    for (i, j, _) in &tries {
        if used.iter().any(|(a, b)| i.abs_diff(*a) + j.abs_diff(*b) < 4) {
            continue;
        }
        used.push((*i, *j));
        let extra = 10usize.saturating_sub(j - i) / 2 + 2;
        let (low, high) = (i.saturating_sub(extra), (j + extra).min(n - 1));
        let mut runs: Vec<(f64, f64, Option<State>)> = w.lenses(lens).into_iter().map(|f| (f, f64::MAX, None)).collect();
        crate::each(&mut runs, |run| {
            for mut s in w.begin(*i, *j, run.0) {
                w.grow(&mut s, low, high);
                let score = w.score(&s, low, high);
                if score < run.1 {
                    (run.1, run.2) = (score, Some(s));
                }
            }
        });
        for (_, score, s) in runs {
            if let Some(s) = s.filter(|_| best.as_ref().is_none_or(|b| score < b.0)) {
                best = Some((score, s));
            }
        }
        if best.as_ref().is_some_and(|b| b.0 < 0.9 * px) || used.len() >= 4 {
            break;
        }
    }
    let lost = "The camera path could not be worked out. The marks do not agree on one camera move. Try a steadier part of the shot, cover moving subjects with an ignore area, or enter the lens.";
    let (_, mut s) = best.ok_or(lost)?;

    w.grow(&mut s, 0, n - 1);
    for limit in [2.5, 2., 2.] {
        w.improve(&mut s, 30);
        w.clean(&mut s, limit * px);
        w.add_points(&mut s);
    }
    w.grow(&mut s, 0, n - 1);
    if let Some(k) = s.cams.iter().position(|c| c.is_none()) {
        let good = longest(&s.cams);
        if good.1 - good.0 < 3 {
            return Err(lost.into());
        }
        return Err(format!(
            "The track is lost near {}. The part from {} to {} can be solved: set start and end to that.",
            shot.when(w.keys[k]), shot.when(w.keys[good.0]), shot.when(w.keys[good.1 - 1])
        ));
    }
    let (bend, zoom) = w.lens(&s);
    if zoom > 0.08 {
        return Err("The lens zooms while the camera moves in this shot, and only a lens that stays the same can be solved. Set start and end around a part without the zoom.".into());
    }
    finish(&w, s, (bend, zoom), force)
}

fn longest(cams: &[Option<Cam>]) -> (usize, usize) {
    let (mut best, mut from) = ((0, 0), 0);
    for i in 0..=cams.len() {
        if i == cams.len() || cams[i].is_none() {
            if i - from > best.1 - best.0 {
                best = (from, i);
            }
            from = i + 1;
        }
    }
    best
}

/// At most `most` items, spread evenly.
fn thin<T: Copy>(list: &[T], most: usize) -> Vec<T> {
    if list.len() <= most {
        return list.to_vec();
    }
    (0..most).map(|i| list[i * (list.len() - 1) / (most - 1)]).collect()
}

/// Something moving can pass for something still for a moment, if it happens to go the
/// camera's way. Marks that moved with it for longer give it away, so a mark whose
/// neighbors were mostly refused is refused too. With only some refused, it has to fit
/// about as well as the usual mark does.
fn shun(shot: &Shot, points: &mut [Option<Vector3<f64>>], miss: &[f64], usual: f64) {
    let mut by_frame: Vec<Vec<u32>> = vec![vec![]; shot.frames];
    let middle = |t: &Track| t.first + t.path.len() / 2;
    for (i, t) in shot.tracks.iter().enumerate().filter(|t| t.1.path.len() >= 6) {
        // One picture in eight is enough to meet everyone.
        for k in (t.first.div_ceil(8) * 8..t.first + t.path.len()).step_by(8) {
            by_frame[k].push(i as u32);
        }
    }
    let odd: Vec<bool> = (0..points.len()).map(|i| {
        let t = &shot.tracks[i];
        let k = middle(t) / 8 * 8;
        let Some(q) = t.at(k).filter(|_| points[i].is_some()) else { return false };
        let mut near: Vec<(f64, bool)> = by_frame[k].iter().filter(|o| **o as usize != i).filter_map(|o| {
            let p = shot.tracks[*o as usize].at(k)?;
            Some(((p.0 - q.0).hypot(p.1 - q.1), points[*o as usize].is_none()))
        }).collect();
        if near.len() < 8 {
            return false;
        }
        near.select_nth_unstable_by(7, |a, b| a.0.total_cmp(&b.0));
        let refused = near[..8].iter().filter(|n| n.1).count();
        refused >= 5 || (refused >= 2 && miss[i] > 1.5 * usual)
    }).collect();
    odd.iter().zip(points).filter(|o| *o.0).for_each(|o| *o.1 = None);
}

fn finish(w: &Work, s: State, (bend, zoom): (f64, f64), force: bool) -> Result<Solution> {
    let (shot, f, px) = (w.shot, s.f, w.px);
    let mut cams: Vec<Cam> = Vec::with_capacity(shot.frames);
    for k in w.keys.windows(2).enumerate() {
        let (a, b) = (s.cams[k.0].unwrap(), s.cams[k.0 + 1].unwrap());
        cams.extend((k.1[0]..k.1[1]).map(|i| Cam::between(&a, &b, (i - k.1[0]) as f64 / (k.1[1] - k.1[0]) as f64)));
    }
    cams.push(s.cams.last().unwrap().unwrap());

    let mut points = s.points;
    let mut misses = Vec::new();
    let mut limit = 2. * px;
    for round in 0..3 {
        let mut by_frame: Vec<Vec<(usize, (f64, f64))>> = vec![vec![]; shot.frames];
        for (i, t) in shot.tracks.iter().enumerate().filter(|t| points[t.0].is_some()) {
            for (k, list) in by_frame.iter_mut().enumerate().skip(t.first).take(t.path.len()) {
                list.extend(t.at(k).map(|q| (i, q)));
            }
        }
        let mut work: Vec<_> = cams.iter().zip(&by_frame).map(|(c, l)| (*c, l, Vec::new())).collect();
        crate::each(&mut work, |(cam, list, miss)| {
            let seen: Vec<_> = list.iter().map(|(i, q)| (points[*i].unwrap(), *q)).collect();
            if seen.len() >= 10 {
                if let Some(found) = locate(&seen, f, *cam) {
                    (*cam, *miss) = found;
                }
            }
        });
        for (i, (cam, _, miss)) in work.iter().enumerate() {
            if miss.iter().filter(|m| **m < 3. * px).count() < 10 {
                return Err(format!("The track is lost near {}. Use a shorter part of the shot, or a sharper one.", shot.when(i)));
            }
            cams[i] = *cam;
        }
        misses = work.into_iter().map(|w| w.2).collect();
        if round == 2 {
            break;
        }
        let mut all: Vec<f64> = misses.iter().flatten().copied().collect();
        let usual = median(&mut all);
        limit = (3. * usual).clamp(0.6 * px, 2. * px);
        let mut fit = vec![0.; points.len()];
        let mut list: Vec<_> = points.iter_mut().zip(&mut fit).enumerate().collect();
        crate::each(&mut list, |(i, (x, fit))| {
            let t = &shot.tracks[*i];
            let seen: Vec<_> = (t.first..(t.first + t.path.len()).min(shot.frames)).filter_map(|k| Some((cams[k], t.at(k)?))).collect();
            let some = thin(&seen, 40);
            **x = match **x {
                // Refused once is refused for good.
                None if round == 1 => None,
                _ if some.len() < 3 => None,
                Some(old) => polish(&some, f, old),
                None => place(&some, f, FAR, limit),
            }
            .filter(|x| {
                let mut miss: Vec<f64> = some.iter().map(|v| v.0.miss(f, x, v.1).map_or(1e4, |e| e.norm())).collect();
                **fit = median(&mut miss);
                **fit < limit
            });
        });
        shun(shot, &mut points, &fit, usual.max(0.2 * px));
    }

    let mut spots = Vec::new();
    let (mut judged, mut refused, mut known) = (0, 0, 0);
    let mut angles = Vec::new();
    for (i, t) in shot.tracks.iter().enumerate() {
        let enough = t.path.iter().flatten().count() >= 6;
        judged += enough as usize;
        let Some(x) = points[i] else {
            refused += enough as usize;
            continue;
        };
        let seen: Vec<_> = thin(&(t.first..(t.first + t.path.len()).min(shot.frames)).filter_map(|k| Some((k, t.at(k)?))).collect::<Vec<_>>(), 30);
        let wide = angle(seen.iter().map(|s| cams[s.0].center()), &x).to_degrees();
        let mut miss = Vec::new();
        for (k, q) in &seen {
            let e = cams[*k].miss(f, &x, *q).unwrap_or_default();
            miss.push(e.norm());
        }
        if enough {
            known += (wide > 1.) as usize;
            angles.push(wide);
        }
        spots.push(Spot { at: x, miss: median(&mut miss), track: i, angle: wide });
    }
    let depth = known as f64 / angles.len().max(1) as f64;
    let wide = median(&mut angles);
    let little = depth < 0.2 || angles.len() < 12;
    if little && !force {
        return Err(LITTLE.into());
    }
    // Only marks that obey the camera are part of the error, as in other trackers.
    let mut all: Vec<f64> = misses.iter().flatten().copied().filter(|m| *m < limit.max(px) * 1.5).collect();
    let rms = (all.iter().map(|m| m * m).sum::<f64>() / all.len().max(1) as f64).sqrt();
    all.sort_by(f64::total_cmp);
    Ok(Solution {
        misses: misses.iter_mut().map(|m| median(m)).collect(),
        rms,
        median: all.get(all.len() / 2).copied().unwrap_or(0.),
        p95: all.get(all.len() * 95 / 100).copied().unwrap_or(0.),
        cams,
        f,
        points: spots,
        judged,
        refused,
        depth,
        forced: little,
        angle: wide,
        keys: w.keys.len(),
        // With hardly any depth, a bend in the lens cannot be told from a bend in the scene.
        zoom,
        bend: if wide < 2. { 0. } else { bend },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Dice;
    use nalgebra::UnitQuaternion;

    struct Made {
        tracks: Vec<Track>,
        cams: Vec<Cam>,
        points: Vec<Vector3<f64>>,
    }

    /// Points in a box in front of a moving camera, with pixel noise. One in five obeys nothing.
    fn made(path: impl Fn(f64) -> (Vector3<f64>, Vector3<f64>), f: f64, flat: bool, noise: f64) -> Made {
        let mut dice = Dice(77);
        let frames = 80;
        let cams: Vec<Cam> = (0..frames).map(|i| {
            let (c, turn) = path(i as f64 / (frames - 1) as f64);
            let r = UnitQuaternion::from_scaled_axis(turn);
            Cam { r, t: -(r * c) }
        }).collect();
        let (mut tracks, mut points) = (vec![], vec![]);
        for n in 0..400 {
            let (x, z) = (dice.unit() * 14. - 7., dice.unit() * 9. + 4.);
            let y = if flat { 1.5 } else { dice.unit() * 6. - 3. };
            let p = Vector3::new(x, y, z);
            let stray = (n % 5 == 0).then(|| (dice.unit() * 4. - 2., dice.unit() * 4. - 2.));
            let path: Vec<_> = cams.iter().enumerate().map(|(i, c)| {
                let q = c.see(&p);
                let mut g = || (0..6).map(|_| dice.unit() - 0.5).sum::<f64>() * 1.41 * noise;
                let mut at = (f * q.x / q.z + g(), f * q.y / q.z + g());
                if let Some(s) = stray {
                    at = (at.0 + s.0 * i as f64, at.1 + s.1 * (i as f64).powf(1.2));
                }
                (q.z > 0.1 && at.0.abs() < 630. && at.1.abs() < 350.).then_some((at.0 as f32, at.1 as f32))
            }).collect();
            if path.iter().flatten().count() > 5 {
                tracks.push(Track { first: 0, path });
                points.push(p);
            }
        }
        Made { tracks, cams, points }
    }
    fn run(m: &Made, lens: Lens) -> Result<Solution> {
        path(&Shot { tracks: &m.tracks, frames: m.cams.len(), size: (1280., 720.), fps: 30., start: 0. }, lens, false)
    }
    /// Largest camera position error as a share of the path, after lining up the two ends.
    fn path_error(m: &Made, s: &Solution) -> f64 {
        let (a, b) = (&m.cams[0], &s.cams[0]);
        let last = m.cams.len() - 1;
        let long = (m.cams[last].center() - a.center()).norm();
        let k = long / (s.cams[last].center() - b.center()).norm();
        (0..=last).map(|i| {
            let want = a.r * (m.cams[i].center() - a.center());
            let got = b.r * (s.cams[i].center() - b.center()) * k;
            (want - got).norm() / long
        }).fold(0., f64::max)
    }

    fn arc(k: f64) -> (Vector3<f64>, Vector3<f64>) {
        (Vector3::new(-1.5 + 3. * k, 0.3 * (k * 5.).sin(), 1.2 * k), Vector3::new(0.05 * (k * 4.).sin(), 0.25 - 0.5 * k, 0.03 * k))
    }

    #[test]
    fn finds_the_path_and_lens_with_strays() {
        let m = made(arc, 1100., false, 0.3);
        let s = run(&m, Lens::Free(None)).unwrap();
        let e = path_error(&m, &s);
        println!("lens {:.1} path {e:.5} rms {:.3} refused {}/{}", s.f, s.rms, s.refused, s.judged);
        assert!((s.f / 1100. - 1.).abs() < 0.02 && e < 0.01, "{} {e}", s.f);
        let strays = m.tracks.len() / 5;
        assert!(s.refused > strays * 8 / 10 && s.refused < strays * 13 / 10, "{} of {strays}", s.refused);
        assert_eq!(m.points.len(), m.tracks.len());
    }

    #[test]
    fn a_flat_floor_is_not_a_pan() {
        let m = made(arc, 1100., true, 0.3);
        for lens in [Lens::Known(1100.), Lens::Free(None)] {
            let s = run(&m, lens).unwrap();
            let e = path_error(&m, &s);
            println!("flat: lens {:.1} path {e:.5}", s.f);
            assert!(e < 0.03 && (s.f / 1100. - 1.).abs() < 0.05, "{} {e}", s.f);
        }
    }

    #[test]
    fn a_turn_on_the_spot_is_refused() {
        let m = made(|k| (Vector3::zeros(), Vector3::new(0.05 * k, 0.5 * k - 0.25, 0.)), 1100., false, 0.3);
        assert!(run(&m, Lens::Free(None)).err().unwrap().contains("tripod"));
        assert!(run(&m, Lens::Known(1100.)).err().unwrap().contains("tripod"));
    }

    #[test]
    fn a_result_from_too_little_travel_has_to_be_asked_for_and_says_so() {
        let m = made(|k| (Vector3::new(0.09 * k, 0., 0.), Vector3::zeros()), 1100., false, 0.2);
        let shot = Shot { tracks: &m.tracks, frames: m.cams.len(), size: (1280., 720.), fps: 30., start: 0. };
        let lens = Lens::Known(1100.);
        assert!(path(&shot, lens, false).err().unwrap().contains("travels too little"));
        assert!(path(&shot, lens, true).unwrap().forced);
        let far = made(arc, 1100., false, 0.3);
        assert!(!path(&Shot { tracks: &far.tracks, ..shot }, lens, true).unwrap().forced);
    }

    #[test]
    fn a_camera_at_rest_is_refused() {
        let m = made(|_| (Vector3::zeros(), Vector3::zeros()), 1100., false, 0.3);
        assert!(run(&m, Lens::Free(None)).err().unwrap().contains("stands still"));
    }
}
