//! Finding which pixels belong to an object, first from a person's marks, then frame by frame.
use crate::{color::{Palette, Rgb}, cut::Graph, follow::{span, within_reach, Follower, Stack}, geom::{Mat, Model, P}};

pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
    pub gray: Stack,
}

impl Picture {
    pub fn new(w: usize, h: usize, rgb: Vec<u8>) -> Picture {
        let gray = rgb.chunks_exact(3).map(|c| ((c[0] as u32 * 77 + c[1] as u32 * 150 + c[2] as u32 * 29) >> 8) as u8).collect();
        Picture { w, h, rgb, gray: Stack::new(w, h, gray) }
    }
    fn at(&self, i: usize) -> &[u8] {
        &self.rgb[i * 3..i * 3 + 3]
    }
}

pub type Mask = Vec<bool>;

pub fn area(m: &[bool]) -> usize {
    m.iter().filter(|v| **v).count()
}

/// A rectangle of pixels, right and bottom not included.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl Area {
    pub fn around(m: &[bool], w: usize, extra: usize) -> Option<Area> {
        let h = m.len() / w;
        let rows: Vec<usize> = (0..h).filter(|y| m[y * w..(y + 1) * w].contains(&true)).collect();
        let (y0, y1) = (*rows.first()?, *rows.last()?);
        let (mut x0, mut x1) = (w, 0);
        for y in rows {
            let row = &m[y * w..(y + 1) * w];
            x0 = x0.min(row.iter().position(|v| *v)?);
            x1 = x1.max(row.iter().rposition(|v| *v)?);
        }
        Some(Area { x0: x0.saturating_sub(extra), y0: y0.saturating_sub(extra), x1: (x1 + 1 + extra).min(w), y1: (y1 + 1 + extra).min(h) })
    }
    fn cells(self, w: usize) -> impl Iterator<Item = usize> {
        (self.y0..self.y1).flat_map(move |y| (self.x0..self.x1).map(move |x| y * w + x))
    }
}

/// Distance to the mask's edge: above zero inside, below zero outside. Only worked out within `a`.
pub fn depth(m: &[bool], w: usize, a: Area) -> Vec<f32> {
    let far = 1e4f32;
    let mut out = vec![-far; m.len()];
    for side in [true, false] {
        let mut d = vec![0f32; m.len()];
        a.cells(w).for_each(|i| d[i] = if m[i] == side { far } else { 0. });
        let ways: [[(isize, isize, f32); 4]; 2] = [[(-1, 0, 1.), (-1, -1, 1.414), (0, -1, 1.), (1, -1, 1.414)], [(1, 0, 1.), (1, 1, 1.414), (0, 1, 1.), (-1, 1, 1.414)]];
        for (pass, ways) in ways.iter().enumerate() {
            let mut visit = |x: usize, y: usize| {
                let i = y * w + x;
                if d[i] > 0. {
                    for (dx, dy, cost) in ways {
                        let (p, q) = (x as isize + dx, y as isize + dy);
                        if p >= a.x0 as isize && q >= a.y0 as isize && p < a.x1 as isize && q < a.y1 as isize {
                            d[i] = d[i].min(d[q as usize * w + p as usize] + cost);
                        }
                    }
                }
            };
            if pass == 0 {
                (a.y0..a.y1).for_each(|y| (a.x0..a.x1).for_each(|x| visit(x, y)));
            } else {
                (a.y0..a.y1).rev().for_each(|y| (a.x0..a.x1).rev().for_each(|x| visit(x, y)));
            }
        }
        for i in a.cells(w).filter(|i| m[*i] == side) {
            out[i] = if side { d[i] - 0.5 } else { 0.5 - d[i] };
        }
    }
    out
}

/// Pulls at or beyond this are certain and never questioned.
const SURE: f32 = 100.;

/// Split the area into object and background along the strongest picture edges.
fn split(p: &Picture, a: Area, pull: &[f32], hold: f32) -> Mask {
    let w = p.w;
    let gap = |i: usize, j: usize| {
        let (c, d) = (p.at(i), p.at(j));
        (0..3).map(|k| (c[k] as f32 - d[k] as f32).powi(2)).sum::<f32>()
    };
    let (mut sum, mut n) = (0f64, 0u32);
    for y in (a.y0..a.y1).step_by(2) {
        for x in a.x0..a.x1 - 1 {
            sum += gap(y * w + x, y * w + x + 1) as f64;
            n += 1;
        }
    }
    let soft = 1. / (2. * (sum / n.max(1) as f64) as f32).max(60.);
    let mut out = vec![false; w * p.h];
    let mut id = vec![u32::MAX; w * p.h];
    let mut open = Vec::new();
    for i in a.cells(w) {
        if pull[i].abs() >= SURE {
            out[i] = pull[i] > 0.;
        } else {
            id[i] = open.len() as u32;
            open.push(i);
        }
    }
    const UNIT: f32 = 64.;
    let mut g = Graph::new(open.len());
    let mut ends: Vec<i32> = open.iter().map(|i| (pull[*i] * UNIT) as i32).collect();
    for (n, i) in open.iter().enumerate() {
        let (x, y) = (i % w, i / w);
        for (dx, dy, k) in [(1isize, 0isize, 1f32), (0, 1, 1.), (1, 1, 0.707), (-1, 1, 0.707), (-1, 0, 1.), (0, -1, 1.), (-1, -1, 0.707), (1, -1, 0.707)] {
            let (q, r) = (x as isize + dx, y as isize + dy);
            if q < a.x0 as isize || r < a.y0 as isize || q >= a.x1 as isize || r >= a.y1 as isize {
                continue;
            }
            let j = r as usize * w + q as usize;
            // Each open pair is linked once; links to settled pixels become pulls.
            if id[j] != u32::MAX && j < *i {
                continue;
            }
            let cost = ((hold * (-gap(*i, j) * soft).exp() + 0.5) * k * UNIT) as i32;
            if id[j] == u32::MAX {
                ends[n] += if out[j] { cost } else { -cost };
            } else {
                g.link(n, id[j] as usize, cost);
            }
        }
    }
    ends.iter().enumerate().for_each(|(n, e)| g.pull(n, *e));
    for (i, on) in open.iter().zip(g.solve()) {
        out[*i] = on;
    }
    out
}

/// Joined-up pieces of pixels equal to `side` within the area.
fn pieces(m: &[bool], side: bool, w: usize, a: Area) -> Vec<Vec<usize>> {
    let mut seen = vec![false; m.len()];
    let mut out = Vec::new();
    for i in a.cells(w) {
        if m[i] != side || seen[i] {
            continue;
        }
        seen[i] = true;
        let mut piece = vec![i];
        let mut k = 0;
        while k < piece.len() {
            let (x, y) = (piece[k] % w, piece[k] / w);
            k += 1;
            let mut add = |j: usize| {
                if m[j] == side && !seen[j] {
                    seen[j] = true;
                    piece.push(j);
                }
            };
            if x > a.x0 { add(y * w + x - 1) }
            if x + 1 < a.x1 { add(y * w + x + 1) }
            if y > a.y0 { add((y - 1) * w + x) }
            if y + 1 < a.y1 { add((y + 1) * w + x) }
        }
        out.push(piece);
    }
    out
}

/// Drop specks and fill pinholes. Pieces under `least` of the largest go, unless a mark touches them.
fn tidy(m: &mut [bool], w: usize, a: Area, least: f64, marks: &[f32]) {
    let all = pieces(m, true, w, a);
    let most = all.iter().map(|p| p.len()).max().unwrap_or(0) as f64;
    let marked = |p: &Vec<usize>| p.iter().any(|i| marks.get(*i).is_some_and(|v| *v >= SURE));
    let any = all.iter().any(marked);
    for p in &all {
        let keep = marked(p) || ((!any || least < 0.1) && p.len() as f64 >= most * least);
        if !keep {
            p.iter().for_each(|i| m[*i] = false);
        }
    }
    for p in pieces(m, false, w, a) {
        let open = p.iter().any(|i| { let (x, y) = (i % w, i / w); x == a.x0 || y == a.y0 || x + 1 == a.x1 || y + 1 == a.y1 });
        if !open && (p.len() as f64) < most * 0.004 + 3. && !p.iter().any(|i| marks.get(*i).is_some_and(|v| *v <= -SURE)) {
            p.iter().for_each(|i| m[*i] = true);
        }
    }
}

/// An even spread of at most `most` colors.
fn colors(p: &Picture, cells: impl Iterator<Item = usize>, most: usize) -> Vec<Rgb> {
    let all: Vec<usize> = cells.collect();
    let step = (all.len() as f64 / most as f64).max(1.);
    (0..).map(|k| (k as f64 * step) as usize).take_while(|k| *k < all.len()).map(|k| {
        let c = p.at(all[k]);
        [c[0] as f32, c[1] as f32, c[2] as f32]
    }).collect()
}

/// Cut the object out of one picture. `marks` holds +100 for object strokes and -100 for background strokes.
pub fn first(p: &Picture, box_: Option<Area>, marks: &[f32]) -> Option<Mask> {
    let w = p.w;
    let a = match box_ {
        Some(b) => {
            let (ex, ey) = ((b.x1 - b.x0) * 2 / 5 + 8, (b.y1 - b.y0) * 2 / 5 + 8);
            Area { x0: b.x0.saturating_sub(ex), y0: b.y0.saturating_sub(ey), x1: (b.x1 + ex).min(w), y1: (b.y1 + ey).min(p.h) }
        }
        None => Area { x0: 0, y0: 0, x1: w, y1: p.h },
    };
    let within = |i: usize| box_.is_none_or(|b| { let (x, y) = (i % w, i / w); x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1 });
    let marked: Vec<bool> = marks.iter().map(|v| *v >= SURE).collect();
    let denied = marks.iter().any(|v| *v <= -SURE);
    let mut m: Mask = match box_ {
        Some(_) => (0..w * p.h).map(|i| within(i) && marks[i] > -SURE).collect(),
        None => marked.clone(),
    };
    let rim = |i: usize| { let (x, y) = (i % w, i / w); x < 6 || y < 6 || x + 6 >= w || y + 6 >= p.h };
    for round in 0..7 {
        let object = colors(p, a.cells(w).filter(|i| m[*i]), 4000);
        // Before the first cut only what is known to be background may teach its colors.
        let ground = colors(p, a.cells(w).filter(|i| match (round, box_) {
            (0, Some(_)) => !within(*i) || marks[*i] <= -SURE,
            (0, None) => if denied { marks[*i] <= -SURE } else { rim(*i) && !m[*i] },
            _ => !m[*i],
        }), 4000);
        let palette = Palette::new(&object, &ground)?;
        let pull: Vec<f32> = (0..w * p.h).map(|i| {
            if marks[i].abs() >= SURE { marks[i] } else if !within(i) { -SURE } else { palette.judge(p.at(i)) }
        }).collect();
        let mut new = split(p, a, &pull, 14.);
        tidy(&mut new, w, a, 0.1, marks);
        let same = new == m;
        m = new;
        if same || area(&m) == 0 {
            break;
        }
    }
    (area(&m) >= 30).then_some(m)
}

/// Redo a mask after a person added strokes to it.
pub fn repair(p: &Picture, was: &[bool], marks: &[f32]) -> Option<Mask> {
    let w = p.w;
    let mut both: Mask = was.to_vec();
    both.iter_mut().zip(marks).for_each(|(b, m)| *b |= *m >= SURE);
    let a = Area::around(&both, w, 40)?;
    let shape = depth(was, w, a);
    let near = |side: f32| {
        let m: Mask = marks.iter().map(|v| v * side >= SURE).collect();
        if area(&m) == 0 { vec![-1e4; m.len()] } else { depth(&m, w, a) }
    };
    let (add, take) = (near(1.), near(-1.));
    let mut m: Mask = was.iter().zip(marks).map(|(v, k)| (*v || *k >= SURE) && *k > -SURE).collect();
    for _ in 0..3 {
        let palette = Palette::new(&colors(p, a.cells(w).filter(|i| m[*i]), 4000), &colors(p, a.cells(w).filter(|i| !m[*i]), 4000))?;
        let mut pull = vec![-SURE; w * p.h];
        for i in a.cells(w) {
            // Close to a stroke, the stroke and the colors decide. Farther off, the old shape stands.
            let (n, f) = ((add[i].min(0.) / 14.).exp(), (take[i].min(0.) / 14.).exp());
            let old = (shape[i] / 3.).tanh() * 7. * (1. - n.max(f));
            pull[i] = if marks[i].abs() >= SURE { marks[i] } else { old + palette.judge(p.at(i)) + 5. * (n - f) };
        }
        m = split(p, a, &pull, 14.);
        tidy(&mut m, w, a, 0.02, marks);
    }
    (area(&m) >= 30).then_some(m)
}

/// Move a mask by a transform.
fn carry(m: &[bool], w: usize, map: &Mat) -> Mask {
    let mut out = vec![false; m.len()];
    let Some(a) = Area::around(m, w, 0) else { return out };
    let h = m.len() / w;
    let ends = [(a.x0, a.y0), (a.x1, a.y0), (a.x0, a.y1), (a.x1, a.y1)].map(|c| map.at([c.0 as f64, c.1 as f64]));
    let span = |k: usize, max: usize| {
        let lo = ends.iter().map(|e| e[k]).fold(f64::MAX, f64::min).floor().clamp(0., max as f64) as usize;
        let hi = ends.iter().map(|e| e[k]).fold(f64::MIN, f64::max).ceil().clamp(0., max as f64) as usize;
        lo..hi
    };
    let back = map.back();
    for y in span(1, h) {
        for x in span(0, w) {
            let p = back.at([x as f64 + 0.5, y as f64 + 0.5]);
            if p[0] >= 0. && p[1] >= 0. && p[0] < w as f64 && p[1] < h as f64 {
                out[y * w + x] = m[p[1] as usize * w + p[0] as usize];
            }
        }
    }
    out
}

fn middle(m: &[bool], w: usize) -> P {
    let (mut x, mut y, mut n) = (0., 0., 0.);
    for (i, _) in m.iter().enumerate().filter(|v| *v.1) {
        x += (i % w) as f64 + 0.5;
        y += (i / w) as f64 + 0.5;
        n += 1.;
    }
    [x / f64::max(n, 1.), y / f64::max(n, 1.)]
}

fn corners(m: &[bool], w: usize) -> Vec<P> {
    Area::around(m, w, 0).map_or(vec![], |a| {
        let (l, t, r, b) = (a.x0 as f64, a.y0 as f64, a.x1 as f64, a.y1 as f64);
        vec![[l, t], [r, t], [r, b], [l, b]]
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Found,
    Part,
    Hidden,
    Lost,
}

/// A clear look at the object, for knowing it again.
struct Look {
    follower: Follower,
    rgb: Vec<u8>,
    whole: Mask,
    area: f64,
}

pub struct Cutter {
    palette: Palette,
    first: (Vec<Rgb>, Vec<Rgb>),
    /// What can be seen now, and the full object including the covered part.
    seen: Mask,
    whole: Mask,
    full: f64,
    before: Picture,
    look: Option<Look>,
    /// From the picture of the last clear look to now.
    since: Mat,
    speed: P,
    /// Usual speed while a good part could be seen.
    cruise: P,
    count: usize,
    clear: usize,
    short: usize,
    hidden: usize,
    /// Where it was when it went out of sight.
    gone: P,
    /// The scene changed since it was last seen, so its colors prove nothing.
    elsewhere: bool,
    /// The last picture was the first of another scene.
    pub changed: bool,
    /// Colors alone tell the object from its surroundings.
    distinct: bool,
}

const BAND: usize = 14;
/// Share of the full size that counts as nothing in front.
const CLEAR: f64 = 0.97;

impl Cutter {
    pub fn new(p: Picture, m: Mask) -> Option<Cutter> {
        let w = p.w;
        let a = Area::around(&m, w, 30)?;
        let d = depth(&m, w, a);
        let object = colors(&p, a.cells(w).filter(|i| m[*i]), 3000);
        let ground = colors(&p, a.cells(w).filter(|i| d[*i] < -1.5), 3000);
        let palette = Palette::new(&object, &ground)?;
        let mut c = Cutter {
            palette, first: (object, ground), full: area(&m) as f64, whole: m.clone(), seen: m, before: p, look: None,
            since: Mat::ONE, speed: [0., 0.], cruise: [0., 0.], count: 0, clear: 0, short: 0, hidden: 0, gone: [0., 0.], elsewhere: false, changed: false, distinct: false,
        };
        c.remember(&d, a);
        Some(c)
    }

    /// Colors alone cannot tell the object from its surroundings.
    pub fn blends_in(&self) -> bool {
        !self.distinct
    }

    pub fn mask(&self) -> &Mask {
        &self.seen
    }

    fn remember(&mut self, d: &[f32], a: Area) {
        let w = self.before.w;
        if let Some(follower) = Follower::new(&self.before.gray, &self.seen, &corners(&self.seen, w), Model::All) {
            self.look = Some(Look { follower, rgb: self.before.rgb.clone(), whole: self.seen.clone(), area: self.full });
            self.since = Mat::ONE;
        }
        let share = |test: &dyn Fn(f32) -> bool, object: bool| {
            let (mut n, mut wrong) = (0u32, 0u32);
            for i in a.cells(w).filter(|i| test(d[*i])) {
                n += 1;
                wrong += ((self.palette.judge(self.before.at(i)) > 0.) != object) as u32;
            }
            wrong as f64 / n.max(1) as f64
        };
        self.distinct = share(&|v| v < -2., false) < 0.04 && share(&|v| v > 2., true) < 0.2;
    }

    /// Whether this picture shows another scene than the last one.
    fn new_scene(&self, p: &Picture) -> bool {
        let (a, b) = (self.before.gray.0.last().unwrap(), p.gray.0.last().unwrap());
        let change = a.v.iter().zip(&b.v).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.v.len() as f64;
        if change < 10. {
            return false;
        }
        // Fast camera moves change just as much, but the old picture can still be found in the new one.
        let all = vec![true; p.w * p.h];
        let follower = Follower::new(&self.before.gray, &all, &corners(&all, p.w), Model::All);
        follower.and_then(|f| f.step(&p.gray, Mat::ONE)).is_none_or(|m| m.confidence < 0.2)
    }

    /// How the object moved since the last picture, and how sure that is.
    fn moved(&self, p: &Picture) -> Option<(Mat, f64)> {
        let guess = Mat::shift(self.speed[0], self.speed[1]);
        let box_ = corners(&self.seen, p.w);
        // While something is in front, compare with the last clear look so that small errors do not add up.
        if let Some(look) = self.look.as_ref().filter(|_| self.clear == 0) {
            if let Some(m) = look.follower.step(&p.gray, guess.after(&self.since)).filter(|m| m.confidence > 0.25 && m.likeness > 0.8) {
                let map = m.map.after(&self.since.back());
                let (c, to) = (box_[0], map.at(box_[0]));
                if (0.93..1.07).contains(&map.growth(c)) && (to[0] - c[0] - self.speed[0]).hypot(to[1] - c[1] - self.speed[1]) < 8. {
                    return Some((map, m.confidence));
                }
            }
        }
        // The rim of whatever is in front would look like shrinking, so only the place is trusted then.
        let models: &[Model] = if self.clear > 0 { &[Model::All, Model::Position] } else { &[Model::Position] };
        for &model in models {
            let m = Follower::new(&self.before.gray, &self.seen, &box_, model).and_then(|f| f.step(&p.gray, guess));
            if let Some(m) = m.filter(|m| (0.7..1.4).contains(&m.map.growth(box_[0])) && m.confidence > 0.2) {
                return Some((m.map, m.confidence));
            }
        }
        None
    }

    /// How the surroundings moved since the last picture.
    fn ground(&self, p: &Picture, a: Area, outer: &[f32]) -> Option<Mat> {
        let wide = Area { x0: a.x0.saturating_sub(24), y0: a.y0.saturating_sub(24), x1: (a.x1 + 24).min(p.w), y1: (a.y1 + 24).min(p.h) };
        let mut ring = vec![false; outer.len()];
        wide.cells(p.w).for_each(|i| ring[i] = outer[i] < -4. && !self.whole[i]);
        let f = Follower::new(&self.before.gray, &ring, &corners(&ring, p.w), Model::Position)?;
        f.step(&p.gray, Mat::ONE).filter(|m| m.confidence > 0.3).map(|m| m.map)
    }

    /// How much each pixel differs from where `map` says it came from, evened out over its neighbors.
    fn change(p: &Picture, was: &[u8], a: Area, map: &Mat) -> Vec<f32> {
        let (w, back) = (p.w, map.back());
        let mut raw = vec![0f32; w * p.h];
        for y in a.y0..a.y1 {
            for x in a.x0..a.x1 {
                let q = back.at([x as f64 + 0.5, y as f64 + 0.5]);
                let (u, v) = ((q[0] - 0.5).clamp(0., (w - 2) as f64), (q[1] - 0.5).clamp(0., (p.h - 2) as f64));
                let (i, fx, fy) = (v as usize * w + u as usize, u.fract() as f32, v.fract() as f32);
                let (now, c) = (p.at(y * w + x), [i, i + 1, i + w, i + w + 1].map(|i| &was[i * 3..i * 3 + 3]));
                raw[y * w + x] = (0..3).map(|k| {
                    let (top, low) = (c[0][k] as f32 * (1. - fx) + c[1][k] as f32 * fx, c[2][k] as f32 * (1. - fx) + c[3][k] as f32 * fx);
                    (now[k] as f32 - top * (1. - fy) - low * fy).abs()
                }).sum::<f32>() / 3.;
            }
        }
        let mut out = vec![0f32; w * p.h];
        for i in a.cells(w) {
            let (x, y) = (i % w, i / w);
            let (mut sum, mut k) = (0., 0.);
            for v in y.saturating_sub(1).max(a.y0)..(y + 2).min(a.y1) {
                for u in x.saturating_sub(1).max(a.x0)..(x + 2).min(a.x1) {
                    sum += raw[v * w + u];
                    k += 1.;
                }
            }
            out[i] = sum / k;
        }
        out
    }

    /// Work out the visible part. `shape` pulls toward the expected shape.
    fn cut(&self, p: &Picture, a: Area, shape: &[f32], sure: bool) -> Mask {
        let w = p.w;
        let mut pull = vec![-SURE; w * p.h];
        for i in a.cells(w) {
            let c = self.palette.judge(p.at(i));
            let v = c + shape[i];
            // Pixels where color and shape strongly agree need no further thought.
            pull[i] = if sure && c * shape[i] > 0. && v.abs() > 8. { SURE * v.signum() } else { v };
        }
        let mut m = split(p, a, &pull, 9.);
        tidy(&mut m, w, a, 0.03, &[]);
        m
    }

    /// Look at the next picture. `wait` is how many frames to keep looking once it is hidden.
    pub fn step(&mut self, p: Picture, wait: usize) -> (State, f64) {
        let (w, n) = (p.w, p.w * p.h);
        self.count += 1;
        self.changed = false;
        if self.hidden > 0 {
            if self.hidden >= wait {
                self.before = p;
                return (State::Lost, 0.);
            }
            self.changed = self.new_scene(&p);
            self.elsewhere |= self.changed;
            return self.search(p);
        }
        let moved = self.moved(&p);
        if moved.is_none_or(|m| m.1 < 0.5) && self.new_scene(&p) {
            self.lose();
            (self.elsewhere, self.changed) = (true, true);
            return self.search(p);
        }
        let moved = moved.map(|m| m.0);
        let still = Mat::shift(self.speed[0], self.speed[1]);
        let map = moved.unwrap_or(still);
        let c = middle(&self.seen, w);
        let to = map.at(c);
        let step = [to[0] - c[0], to[1] - c[1]];
        let seen = carry(&self.seen, w, &map);
        let whole = carry(&self.whole, w, &map);
        self.full *= map.growth(c).clamp(0.9, 1.1);
        self.since = map.after(&self.since);
        let Some(a) = Area::around(&whole, w, BAND + 2) else {
            return self.vanish(p);
        };
        let d = depth(&seen, w, a);
        let outer = depth(&whole, w, a);

        // Where the picture simply moved along, the old answer still holds.
        let along = Self::change(&p, &self.before.rgb, a, &map);
        // Ground that moves differently gives itself away even when its colors are the same.
        let ground = self.ground(&p, a, &outer).filter(|g| {
            let far = |q: P| { let (u, v) = (g.at(q), map.at(q)); (u[0] - v[0]).hypot(u[1] - v[1]) };
            moved.is_some() && far(c) > 0.7
        }).map(|g| Self::change(&p, &self.before.rgb, a, &g));
        // What comes out from behind something is known from the last clear look.
        let known = self.look.as_ref().filter(|_| self.clear == 0).map(|l| Self::change(&p, &l.rgb, a, &self.since));
        let shape: Vec<f32> = (0..n).map(|i| {
            if outer[i] < -(BAND as f32) {
                return -SURE;
            }
            let same = (-(along[i] / 14.).powi(2)).exp();
            let vote = ground.as_ref().map_or(0., |g| ((g[i] - along[i]) / 4.).clamp(-1.5, 1.5) * 3.);
            // The part that was covered may come back at any time, so its shape says nothing.
            let covered = d[i] < 0. && outer[i] > 0.;
            (if covered { known.as_ref().map_or(-0.5, |k| (3. - k[i] / 4.).max(-0.5)) } else { (d[i].max(outer[i]) / 3.).tanh() * (1.5 + 5. * same) }) + vote
        }).collect();
        let mut m = self.cut(&p, a, &shape, true);
        let mut size = area(&m) as f64;
        if size > self.full * 1.3 {
            // It cannot suddenly be this much bigger: the colors must be leaking into the surroundings.
            let firm: Vec<f32> = shape.iter().zip(&d).map(|(s, d)| if *s <= -SURE { *s } else { (d / 2.).tanh() * 9. }).collect();
            m = self.cut(&p, a, &firm, false);
            size = area(&m) as f64;
        }
        if size < self.full * 0.06 {
            return self.vanish(p);
        }
        self.speed = step;
        if moved.is_none() && self.clear > 0 {
            // Nothing to hold on to inside it: go by where it ended up.
            let new = middle(&m, w);
            self.speed = [0, 1].map(|k| (new[k] - c[k]).clamp(-60., 60.));
        }
        if size > self.full * 0.35 {
            let old = if self.count < 3 { self.speed } else { self.cruise };
            self.cruise = [0, 1].map(|k| old[k] * 0.8 + self.speed[k] * 0.2);
        }
        self.accept(p, m, whole, size)
    }

    fn accept(&mut self, p: Picture, m: Mask, whole: Mask, size: f64) -> (State, f64) {
        let w = p.w;
        let share = size / self.full.max(1.);
        self.before = p;
        self.hidden = 0;
        self.elsewhere = false;
        // Shrunk and staying that way: this is its new size, not something in front of it.
        self.short = if share < CLEAR { self.short + 1 } else { 0 };
        let settled = self.short > 60;
        if share >= CLEAR || settled {
            self.whole = m.clone();
            // Losing area slowly is a change of shape. Losing it fast is something in front.
            self.full = if settled { size } else { (self.full * 0.8 + size * 0.2).max(self.full * 0.996) };
            self.clear += 1;
            self.short = 0;
        } else {
            self.whole = whole.iter().zip(&m).map(|(a, b)| *a || *b).collect();
            self.clear = 0;
        }
        self.seen = m;
        if self.count.is_multiple_of(4) {
            if let Some(a) = Area::around(&self.whole, w, 30) {
                let d = depth(&self.seen, w, a);
                let outer = depth(&self.whole, w, a);
                let (mut object, mut ground) = self.first.clone();
                if self.clear > 3 {
                    object.extend(colors(&self.before, a.cells(w).filter(|i| d[*i] > 1.5), 3000));
                }
                ground.extend(colors(&self.before, a.cells(w).filter(|i| outer[*i] < -2.), 3000));
                if let Some(new) = Palette::new(&object, &ground) {
                    self.palette = new;
                }
                if self.clear > 8 && self.count.is_multiple_of(12) {
                    self.remember(&d, a);
                }
            }
        }
        (if share >= 0.85 { State::Found } else { State::Part }, share.min(1.))
    }

    fn vanish(&mut self, p: Picture) -> (State, f64) {
        self.lose();
        self.before = p;
        (State::Hidden, 0.)
    }

    fn lose(&mut self) {
        self.speed = self.cruise;
        self.gone = self.look.as_ref().map_or([0., 0.], |l| self.since.at(middle(&l.whole, self.before.w)));
        self.seen = vec![false; self.seen.len()];
        self.hidden = 1;
        self.clear = 0;
    }

    /// The object is out of sight. Look for it by its detail first, then by its colors.
    fn search(&mut self, p: Picture) -> (State, f64) {
        let w = p.w;
        self.hidden += 1;
        if self.hidden < 25 {
            let go = Mat::shift(self.speed[0], self.speed[1]);
            self.whole = carry(&self.whole, w, &go);
            self.since = go.after(&self.since);
        }
        if let Some(look) = &self.look {
            let c = middle(&look.whole, w);
            let size = span(&corners(&look.whole, w)) * self.since.growth(c).sqrt();
            // The follower goes by the middle of its box, which lies near the middle of the mask.
            let near = |q: P| within_reach(self.gone, self.speed, size, self.hidden, q);
            if let Some(m) = look.follower.find(&p.gray, self.since, self.count, &near) {
                let whole = carry(&look.whole, w, &m.map);
                if let Some(a) = Area::around(&whole, w, BAND) {
                    // In another scene the known ground colors mean nothing, so keep close to the known shape.
                    let hold = if self.elsewhere { 9. } else { 3. };
                    let shape: Vec<f32> = depth(&whole, w, a).iter().map(|d| (d / 3.).tanh() * hold).collect();
                    let seen = self.cut(&p, a, &shape, true);
                    let size = area(&seen) as f64;
                    let full = look.area * m.map.growth(middle(&look.whole, w));
                    if size > full * 0.15 {
                        (self.since, self.full, self.speed) = (m.map, full, [0., 0.]);
                        return self.accept(p, seen, whole, size);
                    }
                }
            }
        }
        if self.distinct && !self.elsewhere {
            if let Some(a) = Area::around(&self.whole, w, 12 + self.hidden * 3) {
                let outer = depth(&self.whole, w, a);
                let wide = 12. + self.hidden as f32 * 3.;
                let shape: Vec<f32> = outer.iter().map(|d| if *d < -wide { -SURE } else { -1.5 }).collect();
                let seen = self.cut(&p, a, &shape, false);
                let size = area(&seen) as f64;
                if size > self.full * 0.08 && size < self.full * 1.4 {
                    let whole = self.whole.clone();
                    return self.accept(p, seen, whole, size);
                }
            }
        }
        self.before = p;
        (State::Hidden, 0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_measures_to_the_edge() {
        let m: Mask = (0..100 * 80).map(|i| (20..60).contains(&(i % 100)) && (10..50).contains(&(i / 100))).collect();
        let d = depth(&m, 100, Area { x0: 0, y0: 0, x1: 100, y1: 80 });
        assert_eq!((d[30 * 100 + 20], d[30 * 100 + 19], d[30 * 100 + 40], d[30 * 100 + 70]), (0.5, -0.5, 19.5, -10.5));
    }
}
