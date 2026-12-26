//! Meters, right-handed: X right, Y away from the main camera, Z up. A turn is a unit quaternion x, y, z, w.
//! Without a turn a thing faces +Y with its top toward +Z.
use std::f64::consts::PI;

pub type V3 = [f64; 3];
pub type Quat = [f64; 4];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn times(a: V3, k: f64) -> V3 {
    a.map(|x| x * k)
}

pub fn length(a: V3) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn rotate(q: Quat, v: V3) -> V3 {
    let axis = [q[0], q[1], q[2]];
    let t = times(cross(axis, v), 2.0);
    add(add(v, times(t, q[3])), cross(axis, t))
}

/// `b` first, then `a`.
pub fn both(a: Quat, b: Quat) -> Quat {
    let ([ax, ay, az, aw], [bx, by, bz, bw]) = (a, b);
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// The angle between two turns, in degrees.
pub fn between(a: Quat, b: Quat) -> f64 {
    let dot = a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>().abs().min(1.0);
    (2.0 * dot.acos()).to_degrees()
}

/// How far a point at this distance can move when the turn is off by so many degrees.
pub fn swing(reach: f64, degrees: f64) -> f64 {
    2.0 * reach * (degrees.clamp(0.0, 180.0).to_radians() / 2.0).sin()
}

/// Which way something faces on the floor, and how far off that can be, in radians.
#[derive(Clone, Copy, Debug)]
pub struct Heading {
    pub yaw: f64,
    pub off: f64,
}

impl Heading {
    pub const ROOM: Heading = Heading { yaw: 0.0, off: 0.0 };
    pub const NOBODY_KNOWS: Heading = Heading { yaw: 0.0, off: PI };

    /// `error` is in degrees. Something that looks straight up or down has no heading.
    pub fn of(turn: Quat, error: f64) -> Heading {
        let forward = rotate(turn, [0.0, 1.0, 0.0]);
        let flat = forward[0].hypot(forward[1]);
        let wobble = error.clamp(0.0, 90.0).to_radians().sin();
        if flat <= wobble || flat < 1e-9 {
            return Heading::NOBODY_KNOWS;
        }
        Heading { yaw: (-forward[0]).atan2(forward[1]), off: (wobble / flat).asin() }
    }

    /// A direction that counts from this heading, as a direction of the room. Up is up, whoever looks where.
    pub fn in_room(self, v: V3) -> Option<V3> {
        let (sin, cos) = self.yaw.sin_cos();
        (self.off < PI || v[0] == 0.0 && v[1] == 0.0).then_some([v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos, v[2]])
    }
}

/// How much of a way of length `far` along `a` goes along `b`, at least and at most. `a` counts from heading `from`
/// and `b` from heading `to`. Both are level directions of length 1.
pub fn share(far: f64, a: V3, from: Heading, b: V3, to: Heading) -> (f64, f64) {
    let flat = a[0].hypot(a[1]) * b[0].hypot(b[1]);
    let off = a[1].atan2(a[0]) + from.yaw - b[1].atan2(b[0]) - to.yaw;
    let off = off.sin().atan2(off.cos()).abs();
    let loose = (from.off + to.off).min(PI);
    let up = a[2] * b[2];
    (far * (up + flat * (off + loose).min(PI).cos()), far * (up + flat * (off - loose).max(0.0).cos()))
}
