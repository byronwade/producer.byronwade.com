//! Mask shapes as closed bezier paths. Every shape is three points per corner:
//! where the curve arrives from, the corner, and where it leaves to.
use crate::{fine, geom::P, Result};
use serde_json::{json, Value};

/// Control points in source pixels.
pub type Path = Vec<P>;

fn get(v: &Value, key: &str) -> Result<f64> {
    v[key].as_f64().filter(|n| (-4. ..=5.).contains(n)).ok_or_else(|| format!("The shape needs {key} as a share of the picture, from 0 to 1"))
}

/// Whether `b` looks like `a` with its points listed from another corner, or the other way around.
pub fn reordered(a: &Path, b: &Path) -> bool {
    let n = a.len() / 3;
    if a.len() != b.len() || n < 3 {
        return false;
    }
    let (c, d) = (center(a), center(b));
    let miss = |pick: &dyn Fn(usize) -> usize| (0..n).map(|i| {
        let (p, q) = (a[i * 3 + 1], b[pick(i) * 3 + 1]);
        (p[0] - c[0] - q[0] + d[0]).hypot(p[1] - c[1] - q[1] + d[1])
    }).sum::<f64>();
    let best = (0..n).flat_map(|k| [miss(&|i| (i + k) % n), miss(&|i| (2 * n - i - k) % n)]).fold(f64::MAX, f64::min);
    best < miss(&|i| i) * 0.3
}

/// A shape from settings, given as shares of a `w` by `h` picture.
pub fn read(v: &Value, w: f64, h: f64) -> Result<Path> {
    let kind = v["type"].as_str().ok_or("The shape needs a type: rectangle, ellipse or path")?;
    if kind == "path" {
        let list = v["points"].as_array().ok_or("A path needs a list of points")?;
        if !(3..=400).contains(&list.len()) {
            return Err("A path needs from 3 to 400 points".into());
        }
        let mut path = Path::with_capacity(list.len() * 3);
        for p in list {
            let c = [get(p, "x")? * w, get(p, "y")? * h];
            let handle = |key: &str| -> Result<P> {
                match &p[key] {
                    Value::Null => Ok(c),
                    a => match (a[0].as_f64(), a[1].as_f64()) {
                        (Some(x), Some(y)) if x.abs() < 5. && y.abs() < 5. => Ok([c[0] + x * w, c[1] + y * h]),
                        _ => Err("A curve handle must be two numbers: how far it reaches across and down".into()),
                    },
                }
            };
            path.extend([handle("in")?, c, handle("out")?]);
        }
        return Ok(path);
    }
    if kind != "rectangle" && kind != "ellipse" {
        return Err("The shape type must be rectangle, ellipse or path".into());
    }
    let (x, y, bw, bh) = (get(v, "x")? * w, get(v, "y")? * h, get(v, "width")? * w, get(v, "height")? * h);
    if bw < 2. || bh < 2. {
        return Err("The shape is too small".into());
    }
    let turn = crate::number(v, "rotation", 0., -3600., 3600.)?.to_radians();
    let (cx, cy, rx, ry) = (x + bw / 2., y + bh / 2., bw / 2., bh / 2.);
    let place = |p: P| [cx + p[0] * turn.cos() - p[1] * turn.sin(), cy + p[0] * turn.sin() + p[1] * turn.cos()];
    // How far a handle reaches to draw a quarter circle.
    const ROUND: f64 = 0.552_284_75;
    let points: Vec<P> = match kind {
        "ellipse" => [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]].iter().flat_map(|c: &P| {
            let (a, b) = (c[0] * rx, c[1] * ry);
            let (s, t) = (-c[1] * rx * ROUND, c[0] * ry * ROUND);
            [[a - s, b - t], [a, b], [a + s, b + t]]
        }).collect(),
        _ => {
            let r = crate::number(v, "round", 0., 0., 1.)? * rx.min(ry);
            // From the top left, clockwise, as people list them.
            let corners = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
            if r == 0. {
                corners.iter().flat_map(|c| [[c[0] * rx, c[1] * ry]; 3]).collect()
            } else {
                corners.iter().enumerate().flat_map(|(i, c)| {
                    let k = [c[0] * rx, c[1] * ry];
                    // The two ends of the rounded corner, in drawing order.
                    let (mut a, mut b) = ([k[0] - c[0] * r, k[1]], [k[0], k[1] - c[1] * r]);
                    if i % 2 == 0 {
                        std::mem::swap(&mut a, &mut b);
                    }
                    let near = |p: P| [p[0] + (k[0] - p[0]) * ROUND, p[1] + (k[1] - p[1]) * ROUND];
                    [a, a, near(a), near(b), b, b]
                }).collect()
            }
        }
    };
    Ok(points.into_iter().map(place).collect())
}

/// The path as settings that `read` takes back.
pub fn write(path: &[P], w: f64, h: f64) -> Value {
    let points: Vec<Value> = path.chunks_exact(3).map(|c| {
        let mut p = json!({"x": fine(c[1][0] / w), "y": fine(c[1][1] / h)});
        for (key, i) in [("in", 0), ("out", 2)] {
            let (dx, dy) = (c[i][0] - c[1][0], c[i][1] - c[1][1]);
            if dx.abs() + dy.abs() > 1e-6 {
                p[key] = json!([fine(dx / w), fine(dy / h)]);
            }
        }
        p
    }).collect();
    json!({"type": "path", "points": points})
}

/// The outline as short straight lines, within about a twentieth of a pixel.
pub fn flatten(path: &[P]) -> Vec<P> {
    let n = path.len() / 3;
    let mut out = Vec::with_capacity(n * 8);
    for i in 0..n {
        let (a, b, c, d) = (path[i * 3 + 1], path[i * 3 + 2], path[(i * 3 + 3) % path.len()], path[(i * 3 + 4) % path.len()]);
        out.push(a);
        let bend = (0..2).map(|k| (a[k] - 2. * b[k] + c[k]).abs().max((b[k] - 2. * c[k] + d[k]).abs())).fold(0., f64::max);
        let straight = a == b && c == d;
        let steps = if straight { 1 } else { ((bend * 0.75 / 0.05).sqrt().ceil() as usize).clamp(1, 200) };
        for s in 1..steps {
            let t = s as f64 / steps as f64;
            let u = 1. - t;
            out.push([0, 1].map(|k| u * u * u * a[k] + 3. * u * u * t * b[k] + 3. * u * t * t * c[k] + t * t * t * d[k]));
        }
    }
    out
}

pub fn blend(a: &[P], b: &[P], k: f64) -> Path {
    a.iter().zip(b).map(|(p, q)| [p[0] + (q[0] - p[0]) * k, p[1] + (q[1] - p[1]) * k]).collect()
}

/// The farthest any point is from its partner.
pub fn gap(a: &[P], b: &[P]) -> f64 {
    a.iter().zip(b).map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1])).fold(0., f64::max)
}

pub fn center(path: &[P]) -> P {
    let n = path.len() as f64;
    path.iter().fold([0., 0.], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n])
}

/// The fewest frames whose straight in-betweens stay within `slack` pixels of every frame.
pub fn sparse(times: &[f64], paths: &[&Path], slack: f64) -> Vec<usize> {
    if paths.is_empty() {
        return vec![];
    }
    let mut keep = vec![0, paths.len() - 1];
    let mut todo = vec![(0, paths.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let mut worst = (slack, 0);
        for i in a + 1..b {
            let k = (times[i] - times[a]) / (times[b] - times[a]);
            let off = gap(&blend(paths[a], paths[b], k), paths[i]);
            if off > worst.0 {
                worst = (off, i);
            }
        }
        if worst.1 > 0 {
            keep.push(worst.1);
            todo.extend([(a, worst.1), (worst.1, b)]);
        }
    }
    keep.sort_unstable();
    keep.dedup();
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_and_the_same_corners_as_a_path_agree() {
        let r = read(&json!({"type": "rectangle", "x": 0.1, "y": 0.2, "width": 0.3, "height": 0.4}), 1000., 500.).unwrap();
        let list = |order: [usize; 4]| {
            let c = [[0.1, 0.2], [0.4, 0.2], [0.4, 0.6], [0.1, 0.6]];
            read(&json!({"type": "path", "points": order.map(|i| json!({"x": c[i][0], "y": c[i][1]}))}), 1000., 500.).unwrap()
        };
        assert!(gap(&r, &list([0, 1, 2, 3])) < 1e-9 && !reordered(&r, &list([0, 1, 2, 3])));
        assert!(reordered(&r, &list([1, 2, 3, 0])) && reordered(&r, &list([3, 2, 1, 0])));
        // Rounding the corners must not cross the outline over itself.
        let round = read(&json!({"type": "rectangle", "x": 0.1, "y": 0.2, "width": 0.3, "height": 0.4, "round": 0.5}), 1000., 500.).unwrap();
        let o = flatten(&round);
        let area: f64 = (0..o.len()).map(|i| { let (a, b) = (o[i], o[(i + 1) % o.len()]); a[0] * b[1] - a[1] * b[0] }).sum::<f64>() / 2.;
        let want = 300. * 200. - (4. - std::f64::consts::PI) * 50. * 50.;
        assert!((area - want).abs() < want * 0.001, "{area} {want}");
    }
}
