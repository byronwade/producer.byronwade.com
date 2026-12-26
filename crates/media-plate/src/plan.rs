//! First pass: where the object is, how the view moves, and which other pictures show what it hides.
use crate::{each, geom::Map, hole::{core, wider, Area, Marked, Spans, State}, track::{Place, Plane, Tracker}, video::{Info, Reader}, Result};

/// Sizes in pixels of the full picture.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    /// How far past the mask is replaced outright.
    pub grow: f32,
    /// How far past that the new pixels fade into the old.
    pub blend: f32,
    /// How far around that is compared to line up and match light.
    pub ring: f32,
    /// Leave grain out, for work that needs the background and not a picture of it.
    pub smooth: bool,
}

pub struct Survey {
    pub states: Vec<State>,
    /// Marked pixels, and marked pixels with the grown edge, which nothing may be taken from.
    pub cores: Vec<Spans>,
    pub holes: Vec<Spans>,
    pub places: Vec<Place>,
    pub cuts: Vec<usize>,
    pub breaks: Vec<usize>,
    /// For each shot, what stays in place on the screen while the view moves, such as black bars or a logo:
    /// exactly, and with a margin that nothing else is taken from.
    fixed: Vec<(Spans, Spans)>,
    pub bars: bool,
    pub logo: bool,
    /// Spread of the grain in each plane.
    pub noise: [f32; 3],
}

/// A smaller brightness picture on a scale of 0 to 255.
pub fn small(frame: &[u16], info: &Info, k: usize) -> Plane {
    let l = &info.layout;
    let (w, h) = (l.w / k, l.h / k);
    let scale = 1. / ((k * k) as f32 * l.step());
    let mut px = vec![0f32; w * h];
    for y in 0..h * k {
        let row = &frame[y * l.w..];
        for (x, p) in px[y / k * w..(y / k + 1) * w].iter_mut().enumerate() {
            *p += row[x * k..(x + 1) * k].iter().map(|v| *v as f32).sum::<f32>();
        }
    }
    px.iter_mut().for_each(|p| *p *= scale);
    Plane { w, h, px }
}

/// The spread of the grain, from the flattest parts of a plane.
pub fn grain(px: &[u16], w: usize, h: usize) -> f32 {
    let mut blocks = Vec::new();
    for by in (1..h.saturating_sub(17)).step_by(24) {
        for bx in (1..w.saturating_sub(17)).step_by(24) {
            let mut sum = 0f32;
            for y in by..by + 16 {
                for x in bx..bx + 16 {
                    let v = |i: usize, j: usize| px[(y + j - 1) * w + x + i - 1] as f32;
                    sum += (v(0, 0) + v(2, 0) + v(0, 2) + v(2, 2) - 2. * (v(1, 0) + v(0, 1) + v(2, 1) + v(1, 2)) + 4. * v(1, 1)).powi(2);
                }
            }
            blocks.push((sum / 256.).sqrt() / 6.);
        }
    }
    blocks.sort_by(f32::total_cmp);
    blocks.get(blocks.len() / 8).copied().unwrap_or(0.)
}

/// The part of a picture inside black bars. Rows and columns that the object covers do not count.
fn inside_bars(f: &[u16], info: &Info, hole: &Spans) -> Area {
    let l = &info.layout;
    let (w, h, k) = (l.w, l.h, l.step());
    let black = if l.rgb() || info.full_range() { 0. } else { 16. };
    let object = hole.area();
    let dark = |list: &mut dyn Iterator<Item = (usize, usize)>| {
        let (mut sum, mut off, mut n) = (0f32, 0f32, 0f32);
        for (x, y) in list {
            if object.is_some_and(|a| x >= a.x0 && x < a.x1 && y >= a.y0 && y < a.y1) && hole.has(x, y) {
                continue;
            }
            let v = f[y * w + x] as f32 / k - black;
            sum += v;
            off += (v - 4.).max(0.).min(60.);
            n += 1.;
        }
        n == 0. || sum / n < 12. && off / n < 8.
    };
    let row = |y: usize| dark(&mut (0..w).map(|x| (x, y)));
    let col = |x: usize| dark(&mut (0..h).step_by(2).map(|y| (x, y)));
    let top = (0..h / 2).take_while(|y| row(*y)).count();
    let low = (0..h / 2).take_while(|y| row(h - 1 - y)).count();
    // A dark picture has no bars that could be told from it.
    let (top, low) = if top + low > h * 6 / 10 { (0, 0) } else { (top, low) };
    let left = (0..w / 2).take_while(|x| col(*x)).count();
    let right = (0..w / 2).take_while(|x| col(w - 1 - x)).count();
    let (left, right) = if left + right > w * 7 / 10 { (0, 0) } else { (left, right) };
    Area { x0: left, y0: top, x1: w - right, y1: h - low }
}

/// What one shot looks like on average, to find what stays in place while the view moves.
struct Rest {
    rim: Area,
    sums: Vec<[f32; 3]>,
    frames: usize,
}

impl Rest {
    fn new(p: &Plane, rim: Area) -> Rest {
        Rest { rim, sums: vec![[0.; 3]; p.px.len()], frames: 0 }
    }
    fn add(&mut self, p: &Plane, hole: &Spans, rim: Area, k: usize) {
        let r = &mut self.rim;
        *r = Area { x0: r.x0.min(rim.x0), y0: r.y0.min(rim.y0), x1: r.x1.max(rim.x1), y1: r.y1.max(rim.y1) };
        self.frames += 1;
        for (y, line) in self.sums.chunks_mut(p.w).enumerate() {
            let runs = hole.row(y * k + k / 2);
            for (x, s) in line.iter_mut().enumerate() {
                let at = (x * k + k / 2) as u16;
                if !runs.iter().any(|r| r.0 <= at && at < r.1) {
                    let v = p.px[y * p.w + x];
                    *s = [s[0] + 1., s[1] + v, s[2] + v * v];
                }
            }
        }
    }
    /// The bars and logos, the same with a margin, and whether there are any of each.
    fn done(self, info: &Info, k: usize, moved: (f64, f64), grain: f32) -> ((Spans, Spans), bool, bool) {
        let (w, h) = (info.layout.w, info.layout.h);
        let (pw, ph) = (w / k, h / k);
        let r = self.rim;
        let bars = r != (Area { x0: 0, y0: 0, x1: w, y1: h });
        let mut boxes: Vec<Area> = Vec::new();
        if self.frames >= 8 && moved.0.max(moved.1) > 2. {
            let least = (self.frames as f32 / 3.).max(5.);
            let mean = |i: usize| self.sums[i][1] / self.sums[i][0].max(1.);
            let mut hits = vec![false; pw * ph];
            for y in 1..ph - 1 {
                for x in 1..pw - 1 {
                    let i = y * pw + x;
                    if [i, i - 1, i + 1, i - pw, i + pw].iter().any(|i| self.sums[*i][0] < least) || (x + 1) * k < r.x0 + 3 * k || (y + 1) * k < r.y0 + 3 * k || (x + 4) * k > r.x1 || (y + 4) * k > r.y1 {
                        continue;
                    }
                    let (gx, gy) = ((mean(i + 1) - mean(i - 1)) / 2., (mean(i + pw) - mean(i - pw)) / 2.);
                    // How much this edge would change here if it moved with the view.
                    let due = (gx * moved.0.min(6.) as f32).hypot(gy * moved.1.min(6.) as f32);
                    let s = self.sums[i];
                    let is = (s[2] / s[0] - (s[1] / s[0]).powi(2)).max(0.).sqrt();
                    hits[i] = due > 20. + grain * 4. && is < due * 0.2;
                }
            }
            // Edges near each other belong to one logo.
            let mut left: Vec<(usize, usize)> = (0..pw * ph).filter(|i| hits[*i]).map(|i| (i % pw, i / pw)).collect();
            let near = (pw / 40).max(6);
            while let Some(first) = left.pop() {
                let (mut a, mut n, mut queue) = (Area { x0: first.0, y0: first.1, x1: first.0 + 1, y1: first.1 + 1 }, 0, vec![first]);
                while let Some(p) = queue.pop() {
                    n += 1;
                    a = Area { x0: a.x0.min(p.0), y0: a.y0.min(p.1), x1: a.x1.max(p.0 + 1), y1: a.y1.max(p.1 + 1) };
                    left.retain(|q| { let close = q.0.abs_diff(p.0) <= near && q.1.abs_diff(p.1) <= near; if close { queue.push(*q) } !close });
                }
                if n >= 16 && a.w() * a.h() * 5 < pw * ph {
                    boxes.push(a);
                }
            }
            // A view that slides sideways shows only the left and right ends of a wide logo. When what lies between
            // two parts does not change either, it is one logo.
            let quiet = |a: &Area| {
                let spots = (a.y0..a.y1).flat_map(|y| (a.x0..a.x1).map(move |x| y * pw + x)).map(|i| self.sums[i]).filter(|s| s[0] >= least);
                let (n, still) = spots.fold((0, 0), |c, s| (c.0 + 1, c.1 + ((s[2] / s[0] - (s[1] / s[0]).powi(2)).max(0.).sqrt() < grain * 2.) as u32));
                n > 0 && still * 10 >= n * 8
            };
            let mut i = 0;
            while i < boxes.len() {
                let a = boxes[i];
                let both = |b: &Area| Area { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) };
                match (i + 1..boxes.len()).find(|j| { let u = both(&boxes[*j]); u.w() * u.h() * 5 < pw * ph && quiet(&u) }) {
                    Some(j) => { boxes[i] = both(&boxes[j]); boxes.remove(j); i = 0; }
                    None => i += 1,
                }
            }
            for a in &mut boxes {
                *a = Area { x0: (a.x0 * k).saturating_sub(k), y0: (a.y0 * k).saturating_sub(k), x1: ((a.x1 + 1) * k).min(w), y1: ((a.y1 + 1) * k).min(h) };
            }
        }
        let logo = !boxes.is_empty();
        if !bars && !logo {
            return Default::default();
        }
        let all = Area { x0: 0, y0: 0, x1: w, y1: h };
        let within = |by: usize| {
            let boxes: Vec<Area> = boxes.iter().map(|b| b.grown(by, w, h)).collect();
            Spans::new(all, |x, y| r.x0 > 0 && x < r.x0 + by || r.y0 > 0 && y < r.y0 + by || r.x1 < w && x + by >= r.x1 || r.y1 < h && y + by >= r.y1 || boxes.iter().any(|b| x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1))
        };
        ((within(0), within(2)), bars, logo)
    }
}

pub fn survey(info: &Info, marked: &Marked, sizes: &Sizes, threshold: f64) -> Result<Survey> {
    let l = &info.layout;
    let (n, k) = (info.times.len(), l.w.max(l.h).div_ceil(960));
    let mut tracker = Tracker::new(l.w, l.h, k);
    let (mut cores, mut holes) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let mut noise = [vec![], vec![], vec![]];
    let (mut fixed, mut bars, mut logo) = (Vec::new(), false, false);
    let mut rest: Option<Rest> = None;
    let least = (threshold * 65535.) as u16;
    std::thread::scope(|s| -> Result<()> {
        // Three workers, each a picture ahead of the next: reading, masks, following.
        let (send, get) = std::sync::mpsc::sync_channel(3);
        let masks = s.spawn(move || -> Result<()> {
            let mut masks = marked.open(info)?;
            for _ in 0..n {
                let m = masks.mask()?;
                let core = core(&m, l.w, l.h, least);
                let hole = wider(&core, sizes.grow, l.w, l.h);
                if send.send((core, hole)).is_err() {
                    break;
                }
            }
            Ok(())
        });
        let (give, take) = std::sync::mpsc::sync_channel(3);
        let pictures = s.spawn(move || -> Result<()> {
            let mut reader = Reader::new(info, 0, n)?;
            let mut i = 0;
            while let Some(f) = reader.picture()? {
                let grains: Option<Vec<f32>> = (i % (n / 12 + 1) == 0).then(|| (0..l.planes).map(|p| grain(&f[l.start(p)..], l.size(p).0, l.size(p).1)).collect());
                if give.send((small(&f, info, k), grains, f)).is_err() {
                    break;
                }
                i += 1;
            }
            Ok(())
        });
        for _ in 0..n {
            let (Ok((core, hole)), Ok((plane, grains, f))) = (get.recv(), take.recv()) else { break };
            grains.into_iter().flatten().enumerate().for_each(|(p, g)| noise[p].push(g));
            let rim = inside_bars(&f, info, &hole);
            let (shot, moved) = (tracker.shot(), tracker.wandered());
            tracker.add(plane.clone(), &hole, rim);
            if tracker.shot() != shot {
                let (f, b, l) = rest.take().map(|r| r.done(info, k, moved, 2.)).unwrap_or_default();
                (bars, logo) = (bars || b, logo || l);
                fixed.push(f);
            }
            rest.get_or_insert_with(|| Rest::new(&plane, rim)).add(&plane, &hole, rim, k);
            // A lost object may be anywhere, so its last known place must not be painted over.
            let lost = marked.states[cores.len()] == State::Lost;
            cores.push(if lost { Spans::default() } else { core });
            holes.push(if lost { Spans::default() } else { hole });
        }
        let (f, b, l) = rest.take().map(|r| r.done(info, k, tracker.wandered(), 2.)).unwrap_or_default();
        (bars, logo) = (bars || b, logo || l);
        fixed.push(f);
        drop((get, take));
        masks.join().map_err(|_| "The mask could not be read")??;
        pictures.join().map_err(|_| "The video could not be read")??;
        Ok(())
    })?;
    let noise = noise.map(|mut v| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.)
    });
    let (cuts, breaks) = sort_out(&tracker.cuts, &tracker.breaks);
    Ok(Survey { states: marked.states.clone(), cores, holes, places: tracker.finish(), cuts, breaks, fixed, bars, logo, noise })
}

/// Real cuts are apart. Three or more in quick succession mean a view that changes too much to be followed, like water.
fn sort_out(cuts: &[usize], breaks: &[usize]) -> (Vec<usize>, Vec<usize>) {
    let mut all: Vec<usize> = cuts.iter().chain(breaks).copied().collect();
    all.sort_unstable();
    let (mut real, mut lost) = (vec![], vec![]);
    for run in all.chunk_by(|a, b| b - a <= 6) {
        let (r, l): (Vec<usize>, Vec<usize>) = run.iter().partition(|i| run.len() < 3 && cuts.contains(i));
        real.extend(r);
        lost.extend(l);
    }
    (real, lost)
}

/// Which pictures to take from for one hole.
#[derive(Clone, Default)]
pub struct Picks {
    pub from: Vec<usize>,
    /// Points of the hole on a coarse grid that no picture of the shot shows.
    pub never: Vec<(u16, u16)>,
    pub points: usize,
}

/// Views wanted of every point.
const VIEWS: u8 = 7;
const MOST: usize = 14;

impl Survey {
    /// From a pixel of picture `t` to the same spot in picture `d`.
    pub fn wide(&self, t: usize, d: usize) -> Map {
        self.places[d].wide.after(&self.places[t].wide.back())
    }
    pub fn near(&self, t: usize, d: usize) -> Map {
        self.places[d].near.after(&self.places[t].near.back())
    }
    pub fn shot(&self, t: usize) -> std::ops::Range<usize> {
        let s = self.places[t].shot;
        self.places.partition_point(|p| p.shot < s)..self.places.partition_point(|p| p.shot <= s)
    }
    /// What stays in place on the screen in this picture, and the same with a margin.
    pub fn fixed(&self, i: usize) -> &(Spans, Spans) {
        &self.fixed[self.places[i].shot]
    }
    /// Whether the view may have slid between two pictures without anything to tell it.
    pub fn loose(&self, t: usize, d: usize) -> bool {
        self.places[t].loose != self.places[d].loose
    }
    pub fn gives(&self, d: usize) -> bool {
        self.states[d] == State::Sure
    }

    /// Choose for every hole. Looks through all pictures of the shot before it says that something is never seen.
    pub fn plan(&self, w: usize, h: usize, fps: f64) -> Vec<Picks> {
        let n = self.holes.len();
        let run = 16;
        let starts: Vec<usize> = (0..n).step_by(run).collect();
        each(&starts, |s| {
            let mut out: Vec<Picks> = Vec::new();
            for t in *s..(s + run).min(n) {
                let p = self.pick(t, out.last(), w, h, fps);
                out.push(p);
            }
            out
        }).into_iter().flatten().collect()
    }

    fn pick(&self, t: usize, before: Option<&Picks>, w: usize, h: usize, fps: f64) -> Picks {
        let hole = &self.holes[t];
        let Some(a) = hole.area().filter(|_| self.states[t] != State::Lost) else { return Picks::default() };
        let step = (w.max(h) / 480).max(1);
        let mut points: Vec<(u16, u16)> = Vec::new();
        for y in (a.y0..a.y1).filter(|y| y % step == 0 || a.h() < step * 4) {
            for r in hole.row(y) {
                points.extend((r.0..r.1).filter(|x| (*x as usize).is_multiple_of(step) || r.1 - r.0 < 4 * step as u16).map(|x| (x, y as u16)));
            }
        }
        let total = points.len();
        let mut want = vec![VIEWS; total];
        let shot = self.shot(t);
        let mut picks: Vec<usize> = Vec::new();
        let words = total.div_ceil(64);
        let (stays, near) = self.fixed(t);
        let still: Vec<bool> = points.iter().map(|p| stays.has(p.0 as usize, p.1 as usize)).collect();
        let sees = |d: usize, only_new: bool, want: &[u8]| -> Vec<u64> {
            let map = self.wide(t, d);
            let mut bits = vec![0u64; words];
            for (i, p) in points.iter().enumerate() {
                if want[i] == 0 || (only_new && want[i] < VIEWS) {
                    continue;
                }
                let (x, y) = if still[i] { (p.0 as f64, p.1 as f64) } else { map.at(p.0 as f64, p.1 as f64) };
                let rim = if still[i] { 0. } else { 1. };
                if x >= rim && y >= rim && x < w as f64 - 2. * rim && y < h as f64 - 2. * rim && !self.holes[d].has((x + 0.5) as usize, (y + 0.5) as usize) && (still[i] || !near.has((x + 0.5) as usize, (y + 0.5) as usize)) {
                    bits[i / 64] |= 1 << (i % 64);
                }
            }
            bits
        };
        let mut done = 0usize;
        let mut reach = 12usize;
        let mut pool: Vec<(usize, Vec<u64>)> = Vec::new();
        loop {
            // Look a little farther out each time, and take the pictures that add the most.
            let thin = |d: usize| d % 2 == t % 2 || reach <= 12;
            let ring: Vec<usize> = (done + 1..=reach).flat_map(|k| [t.checked_sub(k), Some(t + k)]).flatten().filter(|d| shot.contains(d) && self.gives(*d)).collect();
            let missing = want.contains(&VIEWS);
            let full = picks.len() >= MOST || want.iter().filter(|v| **v > 0).count() * 50 < total;
            if full && !missing {
                break;
            }
            pool.extend(ring.into_iter().filter(|d| full || missing || thin(*d)).map(|d| (d, sees(d, full, &want))));
            let last = t + reach >= shot.end && t.saturating_sub(reach) <= shot.start;
            loop {
                // As bits: points nobody shows yet, and points that could use another view.
                let mask = |test: fn(u8) -> bool| -> Vec<u64> { want.chunks(64).map(|c| c.iter().enumerate().fold(0, |b, (i, v)| b | (test(*v) as u64) << i)).collect() };
                let (none, some) = (mask(|v| v == VIEWS), mask(|v| v > 0 && v < VIEWS));
                let mut best = (0f64, 0usize);
                for (k, (d, bits)) in pool.iter().enumerate() {
                    let count = |m: &[u64]| m.iter().zip(bits).map(|(a, b)| (a & b).count_ones() as usize).sum::<usize>();
                    let (new, more) = (count(&none), count(&some));
                    // A sliver is only worth a picture of its own when nothing farther away shows more.
                    let enough = (new + more) * 10 >= total || last && new > 0;
                    if !enough || new == 0 && picks.len() >= MOST {
                        continue;
                    }
                    let away = d.abs_diff(t) as f64 / fps;
                    let size = self.wide(t, *d).scale((a.x0 + a.x1) as f64 / 2., (a.y0 + a.y1) as f64 / 2.).ln().abs();
                    // The same choice as for the picture before keeps the result steady.
                    let held = if before.is_some_and(|b| b.from.contains(d)) { 1.3 } else { 1. };
                    let near = if picks.iter().any(|p| p.abs_diff(*d) <= 1) { 0.5 } else { 1. };
                    let score = (new as f64 * 4. + more as f64) * held * near / (1. + away * 1.5) / (1. + size * 6.);
                    if score > best.0 {
                        best = (score, k);
                    }
                }
                if best.0 == 0. {
                    break;
                }
                let (d, bits) = pool.swap_remove(best.1);
                picks.push(d);
                for (i, v) in want.iter_mut().enumerate() {
                    *v -= ((bits[i / 64] >> (i % 64) & 1) as u8).min(*v);
                }
                if picks.len() >= 48 {
                    break;
                }
            }
            done = reach;
            if last || picks.len() >= 48 {
                break;
            }
            reach = done * 2;
            pool.retain(|p| p.1.iter().any(|b| *b != 0));
        }
        // Past a point where the view was lost the same place may be shown again, so nothing is known to be hidden always.
        let told = !self.breaks.iter().any(|b| *b == shot.start || *b == shot.end);
        let never = points.iter().zip(&want).filter(|p| told && *p.1 == VIEWS).map(|p| *p.0).collect();
        picks.sort_unstable_by_key(|d| (d.abs_diff(t), *d));
        Picks { from: picks, never, points: total }
    }
}
