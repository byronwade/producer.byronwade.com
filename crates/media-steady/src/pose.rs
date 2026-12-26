//! A similarity: turn, scale and shift about the middle of the picture. It has no
//! skew or perspective, so a correction built from it cannot bend the picture.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub a: f64,
    pub b: f64,
    pub x: f64,
    pub y: f64,
}

/// The same movement as plain amounts that can be averaged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Move {
    pub x: f64,
    pub y: f64,
    pub turn: f64,
    pub zoom: f64,
}

impl Pose {
    pub const STILL: Pose = Pose { a: 1., b: 0., x: 0., y: 0. };

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x - self.b * y + self.x, self.b * x + self.a * y + self.y)
    }
    /// This movement after `first`.
    pub fn after(&self, first: &Pose) -> Pose {
        let (x, y) = self.apply(first.x, first.y);
        Pose { a: self.a * first.a - self.b * first.b, b: self.b * first.a + self.a * first.b, x, y }
    }
    pub fn inverse(&self) -> Pose {
        let size = self.a * self.a + self.b * self.b;
        let (a, b) = (self.a / size, -self.b / size);
        Pose { a, b, x: -(a * self.x - b * self.y), y: -(b * self.x + a * self.y) }
    }
    pub fn amounts(&self) -> Move {
        Move { x: self.x, y: self.y, turn: self.b.atan2(self.a), zoom: self.a.hypot(self.b).ln() }
    }
    /// The same movement in a picture `by` times the size.
    pub fn resized(&self, by: f64) -> Pose {
        Pose { x: self.x * by, y: self.y * by, ..*self }
    }
}

impl Move {
    pub fn pose(&self) -> Pose {
        let size = self.zoom.exp();
        Pose { a: size * self.turn.cos(), b: size * self.turn.sin(), x: self.x, y: self.y }
    }
    pub fn times(&self, k: f64) -> Move {
        Move { x: self.x * k, y: self.y * k, turn: self.turn * k, zoom: self.zoom * k }
    }
    pub fn plus(&self, o: &Move) -> Move {
        Move { x: self.x + o.x, y: self.y + o.y, turn: self.turn + o.turn, zoom: self.zoom + o.zoom }
    }
    /// Typical distance a pixel moves, over a picture of this size.
    pub fn distance(&self, w: f64, h: f64) -> f64 {
        let spread = (w * w + h * h) / 12.;
        (self.x.powi(2) + self.y.powi(2) + (self.turn.powi(2) + self.zoom.powi(2)) * spread).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_and_order() {
        let p = Move { x: 12., y: -7., turn: 0.1, zoom: 0.05 }.pose();
        let q = Move { x: -3., y: 4., turn: -0.2, zoom: 0.1 }.pose();
        let (x, y) = q.apply(30., 40.);
        let (u, v) = p.after(&q).apply(30., 40.);
        let (s, t) = p.apply(x, y);
        assert!((u - s).abs() < 1e-9 && (v - t).abs() < 1e-9);
        let (x, y) = p.inverse().after(&p).apply(5., 6.);
        assert!((x - 5.).abs() < 1e-9 && (y - 6.).abs() < 1e-9);
    }
}
