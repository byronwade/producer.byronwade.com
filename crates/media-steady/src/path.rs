//! From a shaky camera path to a calm one that stays inside the picture.
use crate::{
    pose::{Move, Pose},
    track::Frame,
};

/// The picture being corrected, in square pixels, with a small safety margin.
#[derive(Clone, Copy)]
pub struct Room {
    pub w: f64,
    pub h: f64,
}

impl Room {
    /// The least enlargement that hides every edge once `fix` has moved the picture.
    /// `slack` is extra room for the row shifts of a rolling shutter.
    pub fn zoom(&self, fix: &Pose, slack: (f64, f64)) -> f64 {
        let back = fix.inverse();
        let (bx, by) = (self.w / 2. - 1.5 - slack.0.abs(), self.h / 2. - 1.5 - slack.1.abs());
        let mut k = 1f64;
        for (u, v) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
            let (u, v) = (u * self.w / 2., v * self.h / 2.);
            for (reach, shift, limit) in [(back.a * u - back.b * v, back.x, bx), (back.b * u + back.a * v, back.y, by)] {
                let room = if reach > 0. { limit - shift } else { limit + shift };
                k = k.min(room / reach.abs().max(1e-9));
            }
        }
        if k > 0.02 { 1. / k } else { 50. }
    }
}

/// The largest row shift that still leaves half of a crop limit for steadying.
pub fn most_lean(room: Room, most_zoom: f64) -> (f64, f64) {
    let spare = |size: f64| ((size / 2. * (1. - 1. / most_zoom) - 1.5) / 2.).max(0.);
    (spare(room.w), spare(room.h))
}

/// Positions with their turn and zoom worked out once, because every frame is compared with many others.
struct Track<'a> {
    poses: &'a [Pose],
    amounts: Vec<Move>,
}
impl Track<'_> {
    fn new(poses: &[Pose]) -> Track<'_> {
        Track { poses, amounts: poses.iter().map(Pose::amounts).collect() }
    }
    /// Movement from picture `i` to picture `j`, given the inverse of `i`.
    fn between(&self, back: &Pose, i: usize, j: usize) -> Move {
        let (p, q) = (&self.amounts[i], &self.amounts[j]);
        let (x, y) = self.poses[j].apply(back.x, back.y);
        let mut turn = q.turn - p.turn;
        if turn.abs() > std::f64::consts::PI {
            turn -= turn.signum() * std::f64::consts::TAU;
        }
        Move { x, y, turn, zoom: q.zoom - p.zoom }
    }
}

/// Correction for picture `i`: a weighted straight line through its surroundings.
/// A steady pan is a straight line, so it is left exactly as it is, even at the ends of a shot.
/// Positions much further than `bend` from the line count less, so a pan that starts or stops
/// nearby keeps its own speed.
fn calm(track: &Track, i: usize, sigma: f64, bend: f64, shape: Room) -> Move {
    if sigma < 0.3 {
        return Move::default();
    }
    let back = track.poses[i].inverse();
    let (mut at, mut slope) = (Move::default(), Move::default());
    // Start with the nearest surroundings, so the line follows this part of the pan and not the next.
    let rounds: &[f64] = if bend.is_finite() { &[0.3, 0.55, 1., 1.] } else { &[1.] };
    for (round, share) in rounds.iter().enumerate() {
        let sigma = (sigma * share).max(0.3);
        let reach = (sigma * 2.6).ceil() as usize;
        let near = i.saturating_sub(reach)..(i + reach + 1).min(track.poses.len());
        let (mut s0, mut s1, mut s2) = (0., 0., 0.);
        let (mut m0, mut m1) = (Move::default(), Move::default());
        for j in near {
            let t = j as f64 - i as f64;
            let m = track.between(&back, i, j);
            let mut w = (-0.5 * (t / sigma).powi(2)).exp();
            if round > 0 {
                let off = m.plus(&at.plus(&slope.times(t)).times(-1.)).distance(shape.w, shape.h);
                w /= 1. + (off / bend).powi(4);
            }
            s0 += w;
            s1 += w * t;
            s2 += w * t * t;
            m0 = m0.plus(&m.times(w));
            m1 = m1.plus(&m.times(w * t));
        }
        let det = s0 * s2 - s1 * s1;
        if det < 1e-9 {
            break;
        }
        at = m0.times(s2 / det).plus(&m1.times(-s1 / det));
        slope = m1.times(s0 / det).plus(&m0.times(-s1 / det));
    }
    at
}

pub struct Wish {
    /// Smoothing time in frames. None holds the camera still.
    pub sigma: Option<f64>,
    pub most_zoom: f64,
    pub turn: bool,
}

pub struct Plan {
    /// Correction of each frame, before the enlargement.
    pub fixes: Vec<Pose>,
    pub zoom: f64,
    pub locked: bool,
    /// Frames that got less smoothing than asked, to stay inside the crop limit.
    pub eased: usize,
}

/// Plan one shot. `slack` is per frame, see `Room::zoom`.
pub fn plan(poses: &[Pose], slack: &[(f64, f64)], room: Room, wish: &Wish, fps: f64) -> Plan {
    let n = poses.len();
    let trim = |m: Move| if wish.turn { m } else { Move { turn: 0., zoom: 0., ..m } };
    // A shot that was already still is left exactly as it is, without even the safety margin.
    let still = |f: &Pose, s: &(f64, f64)| f.amounts().distance(room.w, room.h) < 0.01 && *s == (0., 0.);
    let widest = |fixes: &[Pose]| {
        if fixes.iter().zip(slack).all(|(f, s)| still(f, s)) {
            return 1.;
        }
        fixes.iter().zip(slack).map(|(f, s)| room.zoom(f, *s)).fold(1., f64::max)
    };
    let fits = |i: usize, m: &Move| room.zoom(&m.pose(), slack[i]) <= wish.most_zoom;
    // In a tiny picture the safety margin alone can take more than the limit.
    if !(0..n).all(|i| fits(i, &Move::default())) {
        return Plan { fixes: vec![Pose::STILL; n], zoom: 1., locked: false, eased: n };
    }
    if wish.sigma.is_none() {
        // The still view in the middle of everything the camera did needs the least crop.
        let all: Vec<Move> = poses.iter().map(|p| p.after(&poses[0].inverse()).amounts()).collect();
        let middle = |get: fn(&Move) -> f64| {
            let (low, high) = all.iter().map(get).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
            (low + high) / 2.
        };
        let view = Move { x: middle(|m| m.x), y: middle(|m| m.y), turn: middle(|m| m.turn), zoom: middle(|m| m.zoom) };
        let view = view.pose().after(&poses[0]);
        let fixes: Vec<Pose> = poses.iter().map(|p| trim(view.after(&p.inverse()).amounts()).pose()).collect();
        let zoom = widest(&fixes);
        if zoom <= wish.most_zoom {
            return Plan { fixes, zoom, locked: true, eased: 0 };
        }
    }
    let track = Track::new(poses);
    let sigma = wish.sigma.unwrap_or(2.5 * fps);
    let bend = (3. * jitter(poses, fps, room)).max(room.w * 0.012);
    let full: Vec<Move> = (0..n).map(|i| trim(calm(&track, i, sigma, bend, room))).collect();
    let held = |i: usize, m: &Move| {
        if fits(i, m) {
            return *m;
        }
        let (mut low, mut high) = (0., 1.);
        for _ in 0..12 {
            let mid = (low + high) / 2.;
            if fits(i, &m.times(mid)) { low = mid } else { high = mid }
        }
        m.times(low)
    };
    let eased = (0..n).filter(|i| !fits(*i, &full[*i])).count();
    let mut moves = full;
    if eased > 0 {
        // Pull the path inside the limit and smooth it again, in ever finer steps. This ends
        // close to the calmest path that still fits.
        for k in [1., 0.6, 0.4, 0.6, 0.4, 0.25, 0.4, 0.25, 0.15, 0.1] {
            let calmer: Vec<Pose> = (0..n).map(|i| held(i, &moves[i]).pose().after(&poses[i])).collect();
            // Measured from the held path, whose neighbours are what counts now.
            let held_track = Track::new(&calmer);
            let reach = (sigma * k).min(fps * 0.8 * k.max(0.15) * 2.);
            moves = (0..n).map(|i| {
                let extra = calm(&held_track, i, reach, f64::INFINITY, room).pose();
                trim(extra.after(&calmer[i]).after(&poses[i].inverse()).amounts())
            }).collect();
        }
        moves = (0..n).map(|i| held(i, &moves[i])).collect();
    }
    let fixes: Vec<Pose> = moves.iter().map(Move::pose).collect();
    let zoom = widest(&fixes);
    Plan { fixes, zoom, locked: false, eased }
}

/// First and past-the-end frame of each shot.
pub fn shots(frames: &[Frame]) -> Vec<(usize, usize)> {
    let mut list: Vec<(usize, usize)> = Vec::new();
    for i in 0..frames.len() {
        match list.last_mut() {
            Some(s) if frames[s.0].shot == frames[i].shot => s.1 = i + 1,
            _ => list.push((i, i + 1)),
        }
    }
    list
}

/// What is left of each position once slow movement is taken away: the shake itself.
pub fn shake(poses: &[Pose], sigma: f64, room: Room) -> Vec<Move> {
    let track = Track::new(poses);
    (0..poses.len()).map(|i| calm(&track, i, sigma, f64::INFINITY, room)).collect()
}

/// Typical size of the shake, in the pixels of `room`.
pub fn jitter(poses: &[Pose], fps: f64, room: Room) -> f64 {
    if poses.len() < 3 {
        return 0.;
    }
    let list = shake(poses, 0.25 * fps, room);
    (list.iter().map(|m| m.distance(room.w, room.h).powi(2)).sum::<f64>() / list.len() as f64).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room { w: 640., h: 360. };

    fn at(x: f64, y: f64, turn: f64) -> Pose {
        Move { x, y, turn, zoom: 0. }.pose()
    }

    #[test]
    fn a_steady_pan_is_not_touched() {
        let pan: Vec<_> = (0..90).map(|i| at(-7. * i as f64, 0., 0.)).collect();
        for m in shake(&pan, 20., ROOM) {
            assert!(m.distance(640., 360.) < 1e-6, "{m:?}");
        }
    }

    #[test]
    fn the_crop_hides_every_edge_and_no_more() {
        for fix in [at(12., -5., 0.02), at(-30., 9., -0.05), at(0., 0., 0.)] {
            let z = ROOM.zoom(&fix, (0., 0.));
            let inside = |z: f64| [(-320., -180.), (320., -180.), (-320., 180.), (320., 180.)].iter().all(|(u, v)| {
                let (x, y) = fix.inverse().apply(u / z, v / z);
                x.abs() <= 318.501 && y.abs() <= 178.501
            });
            assert!(inside(z) && !inside(z * 0.999), "{z}");
        }
    }

    #[test]
    fn a_tripod_shot_is_not_cropped() {
        for (last, cropped) in [(0., false), (4., true)] {
            let mut poses = vec![at(3., 1., 0.); 60];
            poses[59] = at(3. + last, 1., 0.);
            let p = plan(&poses, &[(0., 0.); 60], ROOM, &Wish { sigma: None, most_zoom: 1.2, turn: true }, 30.);
            assert_eq!(p.zoom > 1., cropped, "{}", p.zoom);
        }
    }

    #[test]
    fn the_crop_limit_holds_for_wild_paths() {
        let wild: Vec<_> = (0..240).map(|i| {
            let t = i as f64 / 30.;
            at(90. * (t * 2.).sin() + 14. * (t * 31.).sin(), 50. * (t * 3.1).cos(), 0.06 * (t * 9.).sin())
        }).collect();
        let slack = vec![(0., 0.); 240];
        for sigma in [Some(10.), Some(48.), None] {
            let p = plan(&wild, &slack, ROOM, &Wish { sigma, most_zoom: 1.08, turn: true }, 30.);
            assert!(p.zoom <= 1.0801, "{}", p.zoom);
            assert!(p.eased > 0 && !p.locked);
        }
    }
}
