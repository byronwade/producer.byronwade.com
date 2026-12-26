//! Drawing a path as a matte with soft edges.
use crate::geom::P;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Both,
    Inside,
    Outside,
}

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    /// Width of the soft edge in pixels.
    pub feather: f64,
    pub side: Side,
    /// Moves the edge out, or in when negative.
    pub grow: f64,
    pub opacity: f64,
    pub invert: bool,
}

impl Edge {
    pub const HARD: Edge = Edge { feather: 0., side: Side::Both, grow: 0., opacity: 1., invert: false };
}

/// The parts of an outline that divide filled from empty. Where a shape overlaps itself, the lines
/// inside the filled part must not soften it. Only the part of the plane from `low` to `high` matters.
fn rim(lines: &[(P, P)], low: P, high: P) -> Vec<(P, P)> {
    let mut out = Vec::new();
    // Whether each line's end lies inside the filled part. Lines too short to measure go by the one before.
    let mut state: Vec<Option<bool>> = vec![None; lines.len()];
    for axis in [0, 1] {
        // Cross steep lines with rows, and flat ones with columns.
        let across = 1 - axis;
        let (first, last) = (low[axis].floor(), high[axis].ceil());
        let mut hits: Vec<Vec<(f64, i32, usize)>> = vec![Vec::new(); (last - first).max(0.) as usize];
        for (n, (a, b)) in lines.iter().enumerate() {
            let (lo, hi, way) = if a[axis] < b[axis] { (a, b, 1) } else { (b, a, -1) };
            let from = (lo[axis] - first - 0.5).ceil().max(0.) as usize;
            let to = (hi[axis] - first - 0.5).ceil().max(0.) as usize;
            for (y, row) in hits.iter_mut().enumerate().take(to).skip(from) {
                let k = (first + y as f64 + 0.5 - lo[axis]) / (hi[axis] - lo[axis]);
                row.push((lo[across] + (hi[across] - lo[across]) * k, way, n));
            }
        }
        let mut seen: Vec<Vec<(usize, bool)>> = vec![Vec::new(); lines.len()];
        for (y, row) in hits.iter_mut().enumerate() {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut turns = 0;
            for (_, way, n) in row {
                let before = turns;
                turns += *way;
                let (a, b) = lines[*n];
                if (a[axis] - b[axis]).abs() >= (a[across] - b[across]).abs() {
                    seen[*n].push((y, before != 0 && turns != 0));
                }
            }
        }
        for (n, rows) in seen.iter().enumerate().filter(|s| !s.1.is_empty()) {
            let (a, b) = lines[n];
            let at = |y: f64| {
                let k = ((first + y - a[axis]) / (b[axis] - a[axis])).clamp(0., 1.);
                [0, 1].map(|i| a[i] + (b[i] - a[i]) * k)
            };
            let ends = (rows[0], rows[rows.len() - 1]);
            state[n] = Some(if a[axis] < b[axis] { ends.1 .1 } else { ends.0 .1 });
            for part in rows.chunk_by(|p, q| p.1 == q.1).filter(|p| !p[0].1) {
                // Reach to the line's own ends, past the last row it crosses.
                let (p, q) = (part[0], part[part.len() - 1]);
                out.push((at(if p == ends.0 { -1e9 } else { p.0 as f64 }), at(if q == ends.1 { 1e9 } else { q.0 as f64 + 1. })));
            }
        }
    }
    let mut inner = state.iter().rev().flatten().next().copied().unwrap_or(false);
    for (line, s) in lines.iter().zip(&state) {
        match s {
            Some(s) => inner = *s,
            None if !inner => out.push(*line),
            None => {}
        }
    }
    out
}

/// Fill `out` (w by h, 0 to 1) with the closed outline. Overlapping parts stay filled.
pub fn draw(outline: &[P], edge: Edge, w: usize, h: usize, out: &mut [f32]) {
    out.fill(0.);
    // One pixel of softness is the plain antialiased edge.
    let soft = edge.feather.max(1.);
    let middle = edge.grow + match edge.side {
        Side::Both => 0.,
        Side::Inside => -(soft - 1.) / 2.,
        Side::Outside => (soft - 1.) / 2.,
    };
    let reach = soft / 2. + middle.abs() + 1.;
    let n = outline.len();
    let lines = || (0..n).map(|i| (outline[i], outline[(i + 1) % n])).filter(|(a, b)| a != b);
    let (mut top, mut bottom) = (f64::MAX, f64::MIN);
    for p in outline {
        top = top.min(p[1]);
        bottom = bottom.max(p[1]);
    }
    let first = (top - reach).floor().clamp(0., h as f64) as usize;
    let last = (bottom + reach).ceil().clamp(0., h as f64) as usize;
    if first < last && outline.iter().flatten().all(|v| v.is_finite()) {
        // Inside spans at each row's middle.
        let mut hits: Vec<Vec<(f64, i32)>> = vec![Vec::new(); last - first];
        for (a, b) in lines() {
            let (lo, hi, way) = if a[1] < b[1] { (a, b, 1) } else { (b, a, -1) };
            let from = ((lo[1] - 0.5).ceil().max(first as f64)) as usize;
            let to = (hi[1] - 0.5).ceil().min(last as f64).max(0.) as usize;
            for y in from..to {
                let x = lo[0] + (hi[0] - lo[0]) * (y as f64 + 0.5 - lo[1]) / (hi[1] - lo[1]);
                hits[y - first].push((x, way));
            }
        }
        let mut twice = false;
        for (i, row) in hits.iter_mut().enumerate() {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            let line = &mut out[(first + i) * w..(first + i + 1) * w];
            let mut turns = 0i32;
            for k in 0..row.len().saturating_sub(1) {
                turns += row[k].1;
                twice |= turns.abs() > 1 && row[k].0 < row[k + 1].0;
                if turns != 0 {
                    let x = |v: f64| (v - 0.5).ceil().clamp(0., w as f64) as usize;
                    let (a, b) = (x(row[k].0), x(row[k + 1].0));
                    if a < b {
                        line[a..b].fill(1.);
                    }
                }
            }
        }
        // Squared distance to the outline, kept only near it.
        let rows = last - first;
        let mut near = vec![f32::MAX; rows * w];
        let mut all: Vec<(P, P)> = lines().collect();
        if twice {
            all = rim(&all, [-reach, first as f64], [w as f64 + reach, last as f64]);
        }
        for (a, b) in all {
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            let parts = (length / 48.).ceil().max(1.) as usize;
            for k in 0..parts {
                let at = |k: usize| [0, 1].map(|i| a[i] + (b[i] - a[i]) * k as f64 / parts as f64);
                let (p, q) = (at(k), at(k + 1));
                let limit = |v: f64, max: usize| v.clamp(0., max as f64) as usize;
                let (x0, x1) = (limit((p[0].min(q[0]) - reach).floor(), w), limit((p[0].max(q[0]) + reach).ceil(), w));
                let (y0, y1) = (limit((p[1].min(q[1]) - reach).floor(), h), limit((p[1].max(q[1]) + reach).ceil(), h));
                let (dx, dy) = ((q[0] - p[0]) as f32, (q[1] - p[1]) as f32);
                let size = (dx * dx + dy * dy).max(1e-12);
                for y in y0.max(first)..y1.min(last) {
                    let py = (y as f64 + 0.5 - p[1]) as f32;
                    let base = (0.5 - p[0]) as f32;
                    for (x, best) in near[(y - first) * w + x0..(y - first) * w + x1.max(x0)].iter_mut().enumerate() {
                        let px = (x + x0) as f32 + base;
                        let t = ((px * dx + py * dy) / size).clamp(0., 1.);
                        let (ex, ey) = (px - t * dx, py - t * dy);
                        *best = best.min(ex * ex + ey * ey);
                    }
                }
            }
        }
        let (soft, middle, reach) = (soft as f32, middle as f32, reach as f32);
        for (v, d) in out[first * w..last * w].iter_mut().zip(&near) {
            if *d < reach * reach {
                let inside = d.sqrt() * if *v > 0. { 1. } else { -1. };
                let t = ((inside + middle) / soft + 0.5).clamp(0., 1.);
                *v = if soft > 1.5 { t * t * (3. - 2. * t) } else { t };
            }
        }
    }
    if edge.invert || edge.opacity < 1. {
        for v in out {
            *v = if edge.invert { 1. - *v } else { *v } * edge.opacity as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape;
    use serde_json::json;

    fn area(v: &[f32]) -> f64 {
        v.iter().map(|v| *v as f64).sum()
    }

    #[test]
    fn area_and_soft_edges_are_right() {
        let mut out = vec![0.; 400 * 300];
        let e = shape::read(&json!({"type": "ellipse", "x": 0.25, "y": 0.2, "width": 0.5, "height": 0.6, "rotation": 30}), 400., 300.).unwrap();
        draw(&shape::flatten(&e), Edge::HARD, 400, 300, &mut out);
        let truth = std::f64::consts::PI * 100. * 90.;
        assert!((area(&out) / truth - 1.).abs() < 0.001, "{} {truth}", area(&out));
        let r = shape::read(&json!({"type": "rectangle", "x": 0.25, "y": 0.2, "width": 0.5, "height": 0.6}), 400., 300.).unwrap();
        for (side, half) in [(Side::Both, 100.), (Side::Inside, 110.), (Side::Outside, 90.)] {
            draw(&shape::flatten(&r), Edge { feather: 20., side, ..Edge::HARD }, 400, 300, &mut out);
            // Along the middle row, the matte must cross half strength where the feather is centered.
            let row = &out[150 * 400..151 * 400];
            let x = (0..200).find(|x| row[*x] >= 0.5).unwrap() as f64;
            assert!((x - half).abs() <= 1., "{side:?} {x}");
            let wide = (0..200).filter(|x| row[*x] > 0. && row[*x] < 1.).count();
            assert!((18..=20).contains(&wide), "{wide}");
        }
        draw(&shape::flatten(&r), Edge { grow: 5., ..Edge::HARD }, 400, 300, &mut out);
        assert!((area(&out) - (210. * 190. - (4. - std::f64::consts::PI) * 25.)).abs() < 15.);
        draw(&shape::flatten(&r), Edge { invert: true, opacity: 0.5, ..Edge::HARD }, 400, 300, &mut out);
        assert!((area(&out) - (120_000. - 36_000.) / 2.).abs() < 1.);
    }

    /// Shapes that overlap themselves must look like the plain outline around them.
    #[test]
    fn overlapping_parts_look_like_one_shape() {
        // Two loops in one line, sharing a strip in the middle, straight and turned.
        let loops = [[40., 30.], [240., 30.], [240., 270.], [160., 270.], [160., 30.], [360., 30.], [360., 270.], [40., 270.]];
        let plain = [[40., 30.], [360., 30.], [360., 270.], [40., 270.]];
        for turn in [0f64, 0.2, 0.7] {
            let place = |p: &P| { let (x, y) = (p[0] - 200., p[1] - 150.); [200. + x * turn.cos() - y * turn.sin(), 150. + x * turn.sin() + y * turn.cos()] };
            for (feather, grow) in [(0., 0.), (12., 0.), (40., -15.), (30., 20.)] {
                let edge = Edge { feather, grow, ..Edge::HARD };
                let (mut a, mut b) = (vec![0.; 400 * 300], vec![0.; 400 * 300]);
                draw(&loops.iter().map(place).collect::<Vec<_>>(), edge, 400, 300, &mut a);
                draw(&plain.iter().map(place).collect::<Vec<_>>(), edge, 400, 300, &mut b);
                let worst = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).fold(0., f32::max);
                assert!(worst < 0.02, "turn {turn}, feather {feather}, grow {grow}: {worst}");
            }
        }
    }

    #[test]
    fn shapes_far_outside_the_picture_draw_nothing() {
        let mut out = vec![9.; 100 * 100];
        for p in [[-500., -500.], [900., 20.], [20., 900.]] {
            let square = [p, [p[0] + 30., p[1]], [p[0] + 30., p[1] + 30.], [p[0], p[1] + 30.]];
            draw(&square, Edge { feather: 10., ..Edge::HARD }, 100, 100, &mut out);
            assert_eq!(area(&out), 0.);
        }
        draw(&[[-50., -50.], [150., -50.], [150., 150.], [-50., 150.]], Edge::HARD, 100, 100, &mut out);
        assert_eq!(area(&out), 10_000.);
    }
}
