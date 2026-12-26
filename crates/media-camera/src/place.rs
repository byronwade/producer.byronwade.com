//! Put the solved scene the right way up, at the right size, with zero where it is wanted.
use crate::{
    export::{vacant, Point, Scene},
    geometry::{angle, median, place, Cam, Dice},
    flag, media_file, number, preview, round,
    solve::CHECKS,
    track::{follow_spot, Pyramid, Track},
    video, Result,
};
use nalgebra::{Matrix3, Rotation3, UnitQuaternion, Vector3};
use serde_json::{json, Value};
use std::{f64::consts::FRAC_PI_2, path::Path};

/// How far off a pick may be before it is not called sure, as a share of its distance.
const CLOSE: f64 = 0.03;
/// The same with flaws of the lens on top, which every measurement shares.
pub const MOST: f64 = 0.04;
/// How far a hand may slip, in pixels of the video.
const SLIP: f64 = 1.;

/// Turn about a point, resize, and make that point zero.
struct Fit {
    turn: UnitQuaternion<f64>,
    size: f64,
    zero: Vector3<f64>,
}
impl Fit {
    fn point(&self, p: &Vector3<f64>) -> Vector3<f64> {
        self.turn * (p - self.zero) * self.size
    }
    fn apply(&self, s: &mut Scene) {
        for c in &mut s.cams {
            let center = self.point(&c.center());
            let r = c.r * self.turn.inverse();
            *c = Cam { r, t: -(r * center) };
        }
        s.points.iter_mut().for_each(|p| p.at = self.point(&p.at));
    }
}

/// The turn that takes `up` to +z and `along` as near as it can to the given flat direction.
fn level(up: Vector3<f64>, along: Vector3<f64>, onto_x: bool) -> Option<UnitQuaternion<f64>> {
    let z = up.try_normalize(1e-9)?;
    let a = (along - z * along.dot(&z)).try_normalize(1e-6)?;
    let (x, y) = if onto_x { (a, z.cross(&a)) } else { (a.cross(&z), a) };
    let m = Matrix3::from_columns(&[x, y, z]).transpose();
    Some(UnitQuaternion::from_rotation_matrix(&Rotation3::from_matrix_unchecked(m)))
}

fn forward(c: &Cam) -> Vector3<f64> {
    c.r.inverse() * Vector3::z()
}

/// The camera's own idea of up, averaged over the shot.
fn camera_up(cams: &[Cam]) -> Vector3<f64> {
    cams.iter().map(|c| c.r.inverse() * -Vector3::y()).sum::<Vector3<f64>>().normalize()
}

/// The largest level surface with nearly everything above it: a point on it and its up.
fn guess_ground(s: &Scene) -> Option<(Vector3<f64>, Vector3<f64>)> {
    let (up, eye) = (camera_up(&s.cams), s.cams[0].center());
    let points: Vec<_> = s.points.iter().map(|p| p.at).collect();
    if points.len() < 24 {
        return None;
    }
    let mut dice = Dice(41);
    let near = |p: &Vector3<f64>| 0.012 * (p - eye).norm();
    let mut best = (0f64, Vector3::zeros(), up);
    for _ in 0..600 {
        let [a, b, c] = [0; 3].map(|_| points[dice.below(points.len())]);
        let Some(mut n) = (b - a).cross(&(c - a)).try_normalize(1e-9) else { continue };
        if n.dot(&up) < 0. {
            n = -n;
        }
        if n.dot(&up) < 0.75 || n.dot(&(eye - a)) <= 0. {
            continue;
        }
        let (mut on, mut under) = (0., 0.);
        for p in &points {
            let h = n.dot(&(p - a));
            on += (h.abs() < near(p)) as u8 as f64;
            under += (h < -2.5 * near(p)) as u8 as f64;
        }
        if on - 2. * under > best.0 {
            best = (on - 2. * under, a, n);
        }
    }
    if best.0 < 12f64.max(points.len() as f64 * 0.12) {
        return None;
    }
    let on: Vec<_> = points.iter().filter(|p| best.2.dot(&(*p - best.1)).abs() < near(p)).copied().collect();
    let (at, n) = flat(&on)?;
    Some((at, if n.dot(&up) < 0. { -n } else { n }))
}

/// Best flat surface through some points. None if they are nearly in a line.
fn flat(points: &[Vector3<f64>]) -> Option<(Vector3<f64>, Vector3<f64>)> {
    let middle = points.iter().sum::<Vector3<f64>>() / points.len() as f64;
    let mut m = Matrix3::zeros();
    points.iter().for_each(|p| m += (p - middle) * (p - middle).transpose());
    let e = m.symmetric_eigen();
    let mut order = [0, 1, 2];
    order.sort_by(|a, b| e.eigenvalues[*a].total_cmp(&e.eigenvalues[*b]));
    (e.eigenvalues[order[1]] > 2.5e-3 * e.eigenvalues[order[2]]).then(|| (middle, e.eigenvectors.column(order[0]).into()))
}

const HEIGHT: f64 = 1.6;

/// Before anyone has picked anything: level ground, and a camera held at eye height.
pub fn guess(s: &mut Scene) {
    let found = guess_ground(s);
    let eye = s.cams[0].center();
    let up = found.map_or_else(|| camera_up(&s.cams), |g| g.1);
    let turn = level(up, forward(&s.cams[0]), false).unwrap_or_else(UnitQuaternion::identity);
    let mut far: Vec<f64> = s.points.iter().map(|p| (p.at - eye).norm()).collect();
    let far = median(&mut far).max(1e-9);
    let (zero, size) = match found {
        Some((at, _)) => {
            // Zero goes on the ground, in the middle of what the camera first sees.
            let height = (eye - at).dot(&up);
            let look = forward(&s.cams[0]);
            let down = -look.dot(&up);
            let reach = if down > 0.05 { (height / down).min(far * 1.5) } else { far };
            let zero = eye + look * reach;
            (zero - up * up.dot(&(zero - at)), HEIGHT / height)
        }
        None => (eye + forward(&s.cams[0]) * far, 5. / far),
    };
    Fit { turn, size, zero }.apply(s);
    // Until someone picks the ground, even a good floor may be a degree or two off. A camera
    // height over it would be off by a lot more.
    s.unsure = vec!["ground".into(), "zero".into()];
    s.placement = json!({"ground": if found.is_some() { "guess" } else { "camera level" }, "scale": "guess", "origin": "guess", "x_axis": "guess"});
}

/// Bring a check to where the scene is: the same first camera and the same length of travel.
pub fn line_up(s: &Scene, check: &mut Scene) {
    let way = |s: &Scene| s.cams.iter().map(|c| (c.center() - s.cams[0].center()).norm()).fold(0., f64::max);
    let size = way(s) / way(check).max(1e-12);
    let turn = s.cams[0].r.inverse() * check.cams[0].r;
    let zero = check.cams[0].center() - turn.inverse() * s.cams[0].center() / size;
    Fit { turn, size, zero }.apply(check);
}

struct Pick {
    frame: usize,
    /// In tracking pixels from the middle of the picture, square.
    at: (f64, f64),
}

fn pick(v: &Value, s: &Scene) -> Result<Pick> {
    let fps = s.info.fps();
    let frame = match (v["frame"].as_u64(), v["time"].as_f64()) {
        (Some(n), None) => (n as usize).checked_sub(s.first),
        (None, Some(t)) if t >= 0. => ((t * fps).round() as usize).checked_sub(s.first),
        _ => return Err("Each pick needs a time in seconds or a frame number, not both".into()),
    }
    .filter(|f| *f < s.cams.len())
    .ok_or("A pick is outside the solved part of the video")?;
    let (Some(x), Some(y)) = (v["x"].as_f64(), v["y"].as_f64()) else {
        return Err("Each pick needs x and y in the video's own pixels".into());
    };
    let (w, h) = (s.info.w as f64, s.info.h as f64);
    if !(0. ..=w).contains(&x) || !(0. ..=h).contains(&y) {
        return Err("A pick is outside the picture".into());
    }
    Ok(Pick { frame, at: ((x / w - 0.5) * s.small.0 as f64, (y / h - 0.5) * s.small.1 as f64) })
}

/// The pictures around a pick, kept because the next pick is usually in the same picture.
#[derive(Default)]
struct Window {
    /// First and last picture, and the step between them.
    range: (usize, usize, usize),
    list: Vec<Pyramid>,
}

/// Follow the spot either way until the cameras have seen it from clearly different places.
fn follow(s: &Scene, p: &Pick, window: &mut Window) -> Result<(Track, Vec<usize>)> {
    let here = s.cams[p.frame].center();
    let mut far: Vec<f64> = s.points.iter().filter(|q| q.from <= p.frame && q.to >= p.frame).map(|q| (q.at - here).norm()).collect();
    let far = median(&mut far);
    let reach = [60usize, 120, 240, 480].into_iter().find(|r| {
        let ends = [p.frame.saturating_sub(*r), (p.frame + r).min(s.cams.len() - 1)];
        ends.iter().any(|e| (s.cams[*e].center() - here).norm() > 0.08 * far)
    }).unwrap_or(480);
    let step = reach / 60;
    let low = p.frame - (p.frame.min(reach) / step) * step;
    let high = (p.frame + reach).min(s.cams.len() - 1);
    if window.list.is_empty() || window.range != (low, high, step) {
        // Let go of the old pictures first, so there is never more than one set.
        *window = Window::default();
        let source = media_file(&json!(s.source)).map_err(|_| "The video this solve came from has moved. Put it back, or solve it again.")?;
        let mut reader = video::frames(&source, &s.info, s.begins() + low, s.small, "gray")?;
        let mut px = vec![0; s.small.0 * s.small.1];
        for i in low..=high {
            if !reader.next(&mut px)? {
                break;
            }
            if (i - low).is_multiple_of(step) {
                window.list.push(Pyramid::new(&px, s.small.0, s.small.1));
            }
        }
        window.range = (low, high, step);
    }
    let list = &window.list;
    let start = (p.frame - low) / step;
    if start >= list.len() {
        return Err("This video is shorter than when it was solved".into());
    }
    Ok((follow_spot(list, start, p.at).ok_or("A pick could not be followed")?, (low..=high).step_by(step).collect()))
}

/// What a pick looked like in the pictures. The same for every set of cameras.
#[derive(Clone)]
struct Sight {
    frame: usize,
    at: (f64, f64),
    seen: Vec<(usize, (f64, f64))>,
    by_hand: bool,
    /// How many picks were looked at before this one.
    number: usize,
}

#[derive(Default)]
struct Sights {
    list: Vec<(Value, Sight)>,
    window: Window,
}
impl Sights {
    fn get(&mut self, v: &Value, s: &Scene) -> Result<Sight> {
        // The same spot is often both on the ground and an end of the ruler.
        if let Some(old) = self.list.iter().find(|k| k.0 == *v) {
            return Ok(old.1.clone());
        }
        // Square the pixels in case the small size was rounded.
        let tall = s.small.0 as f64 * s.info.h as f64 / s.info.wide() / s.small.1 as f64;
        let square = |q: (f64, f64)| (q.0, q.1 * tall);
        let p = pick(v, s)?;
        let by_hand = !v["also"].is_null();
        let seen = if by_hand {
            let second = pick(&v["also"], s)?;
            vec![(p.frame, square(p.at)), (second.frame, square(second.at))]
        } else {
            let (t, frames) = follow(s, &p, &mut self.window)?;
            frames.iter().enumerate().filter_map(|(k, i)| Some((*i, square(t.at(k)?)))).collect()
        };
        let sight = Sight { frame: p.frame, at: square(p.at), seen, by_hand, number: self.list.len() };
        self.list.push((v.clone(), sight.clone()));
        Ok(sight)
    }
}

/// Where a pick is in the scene, and what to say about it.
struct Found {
    name: &'static str,
    at: Vector3<f64>,
    /// How far it is from the camera it was picked in, or from the middle of its track.
    far: f64,
    by: &'static str,
    /// Something besides its own track says that it is there.
    backed: bool,
    said: Value,
}

/// Where the ray through a pick meets the flat surface that the marks around it lie on.
/// Many marks agree on a surface far better than one spot can be measured alone.
fn surface(s: &Scene, frame: usize, q: (f64, f64), f: f64, wide: f64, but: Option<&Vector3<f64>>) -> Option<Vector3<f64>> {
    let cam = &s.cams[frame];
    let mut near: Vec<(f64, Vector3<f64>)> = s.points.iter()
        .filter(|p| p.from <= frame && p.to >= frame && but != Some(&p.at))
        .filter_map(|p| Some((cam.miss(f, &p.at, q)?.norm(), p.at)))
        .filter(|p| p.0 < 0.15 * wide)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(12);
    if near.len() < 7 {
        return None;
    }
    let spots: Vec<_> = near.iter().map(|p| p.1).collect();
    let (at, n) = flat(&spots)?;
    let (eye, ray) = (cam.center(), cam.ray(f, q));
    let slant = ray.dot(&n);
    let far = (at - eye).dot(&n) / slant;
    let mut off: Vec<f64> = spots.iter().map(|p| (p - at).dot(&n).abs()).collect();
    off.sort_by(f64::total_cmp);
    (slant.abs() > 0.08 && far > 0. && off[off.len() - 2] < 0.006 * far).then(|| eye + ray * far)
}

/// Measure a pick with all its views, or for a numbered check with one half of them, and as if
/// the hand had slipped by a pixel or so, each time another way.
fn measure(v: &Value, s: &Scene, sights: &mut Sights, name: &'static str, check: Option<usize>) -> Result<Found> {
    if let Some(n) = v["point"].as_u64() {
        let p = s.points.get(n as usize).ok_or("There is no tracked point with that number")?;
        let (frame, f) = (((p.from + p.to) / 2).min(s.cams.len() - 1), s.f(s.small.0 as f64));
        let far = (p.at - s.cams[frame].center()).norm();
        if far.is_nan() {
            return Err("lost".into());
        }
        let on = s.cams[frame].miss(f, &p.at, (0., 0.)).and_then(|q| surface(s, frame, (q.x, q.y), f, s.small.0 as f64, Some(&p.at)));
        let backed = on.is_some_and(|on| (on - p.at).norm() < 0.5 * CLOSE * far);
        return Ok(Found { name, at: p.at, far, by: "tracked point", backed, said: json!({"miss_pixels": round(p.miss)}) });
    }
    let mut sight = sights.get(v, s)?;
    let wide = s.small.0 as f64;
    let (f, px) = (s.f(wide), s.small.0.max(s.small.1) as f64 / 1280.);
    let here = &s.cams[sight.frame];
    let to_source = s.info.w as f64 / wide;
    if let Some(k) = check {
        // Picks slip in different directions, so that the ends of a ruler do not move together.
        let turn = k as f64 * FRAC_PI_2 + sight.number as f64 * 2.4;
        let slip = SLIP * px.max(1. / to_source);
        let slip = (slip * turn.cos(), slip * turn.sin());
        let moved = |q: (f64, f64), k: f64| (q.0 + k * slip.0, q.1 + k * slip.1);
        sight.at = moved(sight.at, 1.);
        if sight.by_hand {
            sight.seen[0].1 = moved(sight.seen[0].1, 1.);
            sight.seen[1].1 = moved(sight.seen[1].1, -1.);
        } else {
            let half = sight.seen.len() / 2;
            sight.seen = if k % 2 == 0 { sight.seen[..half].to_vec() } else { sight.seen[half..].to_vec() };
            sight.seen.iter_mut().for_each(|q| q.1 = moved(q.1, 1.));
        }
    }
    let mut seen: Vec<_> = sight.seen.iter().map(|(i, q)| (s.cams[*i], *q)).collect();
    let mut by = if sight.by_hand { "two pictures" } else { "followed" };
    let hard = format!("The {name} pick could not be measured. Pick a sharp corner or mark, or mark the same spot again in a picture taken from further away.");
    if seen.len() < 2 {
        return Err(hard);
    }
    let reach = seen[0].0.center().norm().max(1.) * 1e4;
    let limit = if sight.by_hand { 6. * px } else { 2. * px };
    let mut p = place(&seen, f, reach, limit).ok_or(&hard)?;
    if !sight.by_hand {
        // A corner of a solid thing slowly changes shape as it is walked around. Trust the
        // spot that was picked, and views from not much further round than that.
        let from = |c: &Cam| (p - c.center()).normalize();
        let near: Vec<_> = seen.iter().filter(|v| from(&v.0).dot(&from(here)) > 8f64.to_radians().cos()).copied().collect();
        if near.len() >= 5 && angle(near.iter().map(|c| c.0.center()), &p).to_degrees() > 4. {
            let mut held = near.clone();
            held.extend(vec![(*here, sight.at); near.len() / 2]);
            if let Some(better) = place(&held, f, reach, limit) {
                (p, seen) = (better, near);
            }
        }
        // Both ways must agree, as closely as the spot alone can tell, or the marks around it
        // belong to something else.
        let turn = angle(seen.iter().map(|c| c.0.center()), &p).max(1e-3);
        let slack = (0.04 + 3. * px / f / turn) * (p - here.center()).norm();
        if let Some(on) = surface(s, sight.frame, sight.at, f, wide, None).filter(|on| (on - p).norm() < slack) {
            (p, by) = (on, "surface");
        }
    }
    let wide = angle(seen.iter().map(|c| c.0.center()), &p).to_degrees();
    if wide < 0.7 && check.is_none() {
        return Err(hard);
    }
    let mut miss: Vec<f64> = seen.iter().filter_map(|c| c.0.miss(f, &p, c.1)).map(|e| e.norm()).collect();
    Ok(Found { name, at: p, far: (p - here.center()).norm(), by, backed: by != "followed", said: json!({"pictures": seen.len(), "angle_degrees": round(wide), "miss_pixels": round(median(&mut miss) * to_source)}) })
}

/// Every pick once, and what was made from them.
struct Plan {
    fit: Fit,
    /// How high the picked ground is once the fit is done.
    high: Option<f64>,
    found: Vec<Found>,
    uneven: bool,
    /// Which of the picks each part rests on. One spot may serve several parts.
    ground: Vec<usize>,
    origin: Vec<usize>,
    ruler: Vec<usize>,
}

/// Measure every pick with one set of cameras, and work out where that puts the scene.
fn arrange(s: &Scene, config: &Value, sights: &mut Sights, check: Option<usize>) -> Result<Plan> {
    let asked = |k: &str| !config[k].is_null();
    let mut found: Vec<Found> = Vec::new();
    let mut find = |v: &Value, name| {
        let p = measure(v, s, sights, name, check)?;
        let at = p.at;
        let n = found.iter().position(|f| f.at == at).unwrap_or(found.len());
        if n == found.len() {
            found.push(p);
        }
        Ok::<_, String>((at, n))
    };
    let (mut ground, mut origin, mut ruler) = (vec![], vec![], vec![]);
    let mut fit = Fit { turn: UnitQuaternion::identity(), size: 1., zero: Vector3::zeros() };
    let (mut up, mut uneven) = (Vector3::z(), false);
    let mut floor = s.ground.map(|z| Vector3::new(0., 0., z));
    if asked("ground") {
        let list = config["ground"].as_array().filter(|l| (3..=20).contains(&l.len())).ok_or("Pick three or more spots on the ground")?;
        let spots: Vec<_>;
        (spots, ground) = list.iter().map(|v| find(v, "ground")).collect::<Result<Vec<_>>>()?.into_iter().unzip();
        let (at, n) = flat(&spots).ok_or("The ground picks are almost in one line. Spread them out.")?;
        let side = s.cams.iter().filter(|c| n.dot(&(c.center() - at)) > 0.).count();
        up = if side * 2 >= s.cams.len() { n } else { -n };
        let across = spots.iter().map(|p| (p - at).norm()).fold(0., f64::max);
        let off = spots.iter().map(|p| n.dot(&(p - at)).abs()).fold(0., f64::max);
        uneven = off > 0.05 * across;
        floor = Some(at);
        fit.zero -= up * up.dot(&(fit.zero - at));
    }
    if asked("origin") {
        let (p, n) = find(&config["origin"], "origin")?;
        origin.push(n);
        // On picked ground, zero sits exactly on it.
        fit.zero = match floor {
            Some(at) if asked("ground") => p - up * up.dot(&(p - at)),
            _ => p,
        };
    }
    if asked("x_axis") {
        let (p, _) = find(&config["x_axis"], "x_axis")?;
        fit.turn = level(up, p - fit.zero, true).ok_or("The x_axis pick is too close to the origin or straight above it")?;
    } else if asked("ground") {
        fit.turn = level(up, Vector3::y(), false).or_else(|| level(up, forward(&s.cams[0]), false)).ok_or("The ground picks do not make a usable surface")?;
    }
    if asked("scale") {
        let v = &config["scale"];
        let meters = v["meters"].as_f64().filter(|m| (1e-4..=1e6).contains(m)).ok_or("Give the real distance between the two scale picks in meters")?;
        let ((a, m), (b, n)) = (find(&v["from"], "scale")?, find(&v["to"], "scale")?);
        ruler = vec![m, n];
        let far = (a - b).norm();
        if far < 1e-4 * (a - s.cams[0].center()).norm() {
            return Err("The two scale picks are the same spot. Pick two spots a known distance apart.".into());
        }
        fit.size = meters / far;
    } else if asked("camera_height") {
        let meters = number(config, "camera_height", HEIGHT, 0.01, 10_000.)?;
        // Zero may be on top of a table. With no picked ground it is the best there is.
        let height = up.dot(&(s.cams[0].center() - floor.unwrap_or(fit.zero)));
        if height <= 1e-6 {
            return Err(match floor {
                Some(_) => "The camera is not above the ground, so its height cannot set the scale",
                None => "The camera is not above zero, so its height cannot set the scale. Pick three or more spots on the ground too.",
            }.into());
        }
        fit.size = meters / height;
    }
    let high = floor.map(|at| fit.point(&at).z);
    Ok(Plan { fit, high, found, uneven, ground, origin, ruler })
}

pub fn run(output: &Path, config: &Value) -> Result<Value> {
    let mut s = Scene::load(&media_file(&config["solve"])?)?;
    let show = flag(config, "preview")?;
    vacant(output, &[("preview.mp4", show)])?;
    let asked = |k: &str| !config[k].is_null();
    if !["ground", "origin", "x_axis", "scale", "camera_height"].iter().any(|k| asked(k)) {
        return Err("Pick at least one of ground, origin, x_axis, scale or camera_height".into());
    }
    if asked("scale") && asked("camera_height") {
        return Err("Set the scale or the camera height, not both".into());
    }
    let mut sights = Sights::default();
    let Plan { fit, high, found, uneven, ground, origin, ruler } = arrange(&s, config, &mut sights, None)?;
    let mut warnings = s.cautions.clone();
    if uneven {
        warnings.push("The ground picks do not lie on one flat surface. Check that they are all on the ground.".into());
    }
    let mut done = s.placement.clone();
    for k in ["ground", "origin", "x_axis", "scale"].iter().filter(|k| asked(k)) {
        done[k] = json!("picked");
    }
    if asked("camera_height") {
        done["scale"] = json!("camera height");
    }
    // Do all of it again with each of the other solves. However far their answers are from
    // this one is how far this one may be from the truth.
    let mut spread = vec![if s.checks.len() < CHECKS { 1. } else { 0f64 }; found.len()];
    // The size may rest on ground from an earlier job, with no pick here to show how sure it is.
    let mut stretch = spread.first().copied().unwrap_or(if s.checks.len() < CHECKS { 1. } else { 0. });
    let mut checks = std::mem::take(&mut s.checks);
    for (k, c) in checks.iter_mut().enumerate() {
        let again = arrange(c, config, &mut sights, Some(k)).ok().filter(|a| a.found.len() == found.len() && a.high.is_some() == high.is_some());
        for (i, d) in spread.iter_mut().enumerate() {
            let off = again.as_ref().map_or(1., |a| (a.found[i].far * a.fit.size / (found[i].far * fit.size) - 1.).abs());
            *d = d.max(off.min(1.));
        }
        let far = |s: &Scene, size: f64, p: &Point| (p.at - s.cams[0].center()).norm() * size;
        let mut off: Vec<f64> = again.iter().flat_map(|a| s.points.iter().zip(&c.points).map(|(p, q)| (far(c, a.fit.size, q) / far(&s, fit.size, p) - 1.).abs())).filter(|d| d.is_finite()).collect();
        stretch = stretch.max(if off.is_empty() { 1. } else { median(&mut off).min(1.) });
        if let Some(a) = again {
            a.fit.apply(c);
            c.ground = a.high;
        }
    }
    s.checks = checks;
    // Flaws in the lens come on top. Where they alone are too much, the solve already says so.
    let more = if s.sway < MOST { s.sway } else { 0. };
    let near = |doubt: f64| doubt < CLOSE && doubt + more < MOST;
    // A spot on the edge of something can stick to whatever is behind it, and then every
    // measurement agrees on the wrong place. Marks around it on one surface rule that out,
    // and so does a hand that marked it twice.
    let close: Vec<bool> = found.iter().zip(&spread).map(|(p, d)| p.backed && near(*d)).collect();
    let all = |list: &[usize]| list.iter().all(|n| close[*n]);
    if asked("ground") {
        let bad = uneven || !all(&ground);
        s.doubt("ground", bad);
        s.doubt("zero", bad);
    } else if asked("origin") {
        s.doubt("zero", !all(&origin));
    }
    if asked("scale") {
        s.doubt("size", !near(stretch) || !all(&ruler));
    } else if asked("camera_height") {
        s.doubt("size", !near(stretch) || high.is_none() || s.doubted("ground"));
    } else if asked("ground") && done["scale"] == "camera height" {
        // That height was measured from what was the ground before.
        s.doubt("size", true);
    }
    let sized = !s.doubted("size");
    let mut picks = Vec::new();
    let mut loose: Vec<&str> = Vec::new();
    for ((p, doubt), close) in found.into_iter().zip(spread).zip(close) {
        if !close {
            loose.push(p.name);
        }
        let mut said = p.said;
        said["pick"] = json!(p.name);
        said["by"] = json!(p.by);
        // No spot is surer than the solve it was measured in, or than the size of the scene.
        said["sure"] = json!(close && sized && s.cautions.is_empty());
        // Agreeing on what may be the wrong place says nothing, so then there is no number to give.
        said["distance_doubt_percent"] = if p.backed && sized { json!(round((doubt + s.sway).min(1.) * 100.)) } else { Value::Null };
        said["distance"] = json!(round(p.far * fit.size));
        picks.push(said);
    }
    loose.dedup();
    if !loose.is_empty() {
        warnings.push(format!("These picks could not be measured closely, so they may be far off: {}. Mark each one again in a second picture, taken from further along.", loose.join(", ")));
    }
    if !sized {
        let (by, fix) = if done["scale"] != "camera height" {
            ("a ruler whose ends were not measured closely", "Set the size again from spots on a flat, textured surface.")
        } else if high.is_none() {
            ("a camera height with no picked ground to measure it from", "Pick three or more spots on the ground, and give the camera height again in the same job.")
        } else if s.doubted("ground") || asked("camera_height") {
            ("a camera height over ground that was not measured closely", "Pick the ground again from spots on a flat, textured surface, and give the camera height again in the same job.")
        } else {
            ("a camera height given before this ground was picked", "Give the camera height again.")
        };
        warnings.push(format!("The size of this scene comes from {by}, so no distance in it is sure, now or in later jobs. {fix}"));
    }
    if done["ground"] == "picked" && s.doubted("ground") {
        warnings.push("The ground rests on picks that were not measured closely, so heights and which way is up are not sure. Pick the ground again.".into());
    }
    if done["scale"] == "guess" {
        warnings.push("The size of the scene is still a guess. Pick two spots a known distance apart, or give the camera height.".into());
    }
    if done["ground"] != "picked" {
        warnings.push("The ground is still a guess. Pick three spots on it.".into());
    }
    fit.apply(&mut s);
    s.ground = high;
    s.placement = done;
    let mut files = s.save(output)?;
    if show {
        let path = output.join("preview.mp4");
        preview::make(&s, &path)?;
        files["preview"] = json!(path);
    }
    let c = s.cams[0].center();
    Ok(json!({"preset": "camera_place", "source": s.source, "placement": s.placement, "unsure": s.unsure, "picks": picks,
        "first_camera": [round(c.x), round(c.y), round(c.z)], "files": files, "warnings": warnings,
        "original_preserved": true, "review_required": true}))
}
