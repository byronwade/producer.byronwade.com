//! Exact analytic easing curves, CSS/AE cubic Beziers, `anticipate_and_snap`,
//! and 2nd-order analytical spring presets ported from `anomalyco/bloodshot` (`src/core/ease.blood`
//! and `src/core/dsl.blood`, MIT).

use std::f64::consts::PI;

pub const EASE_SLOPE_MAX: f32 = 64.0;
pub const BACK_OVERSHOOT: f32 = 1.25;
pub const EXPO_RATE: f32 = 6.931472;
pub const EXPO_NORM: f32 = 1.0009775;
pub const EXPO_FLOOR: f32 = 0.0009765625;
pub const ANTICIPATE_WINDUP: f32 = 0.22;
pub const ANTICIPATE_PULLBACK: f32 = 0.15;

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Ease {
    Linear,
    Smoothstep,
    CubicIn,
    CubicOut,
    CubicInOut,
    QuadOut,
    QuadInOut,
    QuartOut,
    QuartInOut,
    QuintOut,
    QuintInOut,
    ExpoIn,
    ExpoOut,
    ExpoInOut,
    CircOut,
    CircInOut,
    BackOut,
    Bezier { x1: f32, y1: f32, x2: f32, y2: f32 },
}

impl Ease {
    #[inline]
    pub const fn snap() -> Self {
        Self::Bezier {
            x1: 0.16,
            y1: 1.0,
            x2: 0.3,
            y2: 1.0,
        }
    }

    #[inline]
    pub const fn whip() -> Self {
        Self::Bezier {
            x1: 0.83,
            y1: 0.0,
            x2: 0.17,
            y2: 1.0,
        }
    }

    #[inline]
    pub const fn glide() -> Self {
        Self::QuintOut
    }

    #[inline]
    pub const fn crisp() -> Self {
        Self::CircOut
    }

    #[inline]
    pub const fn exit() -> Self {
        Self::Bezier {
            x1: 0.70,
            y1: 0.0,
            x2: 0.84,
            y2: 0.0,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SpringSpec {
    pub duration: f32,
    pub bounce: f32,
}

impl SpringSpec {
    pub const fn snappy() -> Self {
        Self { duration: 0.34, bounce: 0.0 }
    }
    pub const fn smooth() -> Self {
        Self { duration: 0.48, bounce: 0.0 }
    }
    pub const fn camera() -> Self {
        Self { duration: 0.56, bounce: 0.0 }
    }
    pub const fn tactile() -> Self {
        Self { duration: 0.36, bounce: 0.14 }
    }
    pub const fn settle() -> Self {
        Self { duration: 0.30, bounce: 0.20 }
    }
    pub const fn jelly() -> Self {
        Self { duration: 0.28, bounce: 0.62 }
    }
    pub const fn quick() -> Self {
        Self { duration: 0.24, bounce: 0.08 }
    }
    pub const fn bouncy() -> Self {
        Self { duration: 0.34, bounce: 0.16 }
    }
    pub const fn crisp() -> Self {
        Self { duration: 0.20, bounce: 0.0 }
    }
    pub const fn weighted() -> Self {
        Self { duration: 0.44, bounce: 0.04 }
    }
    pub const fn calm() -> Self {
        Self { duration: 0.50, bounce: 0.0 }
    }

    /// Evaluates the normalized step response over `u in [0, 1]`, returning `(value, d_value/du)`.
    /// At `u = 0` returns `0.0`; at `u = 1` settles onto `1.0`.
    pub fn eval_unit(self, u: f32) -> f32 {
        if !(u > 0.0) {
            return 0.0;
        }
        if u >= 1.0 {
            return 1.0;
        }
        let duration = self.duration.max(0.05) as f64;
        let zeta = (1.0 - self.bounce as f64).clamp(0.05, 2.0);
        let omega_n = 2.0 * PI / duration;
        // Stretch normalized interval so the spring visibly settles by u = 1.0.
        let settle_t = if zeta < 1.0 {
            (6.9 / (zeta * omega_n)).max(duration)
        } else {
            (9.2 / omega_n).max(duration)
        };
        let t = u as f64 * settle_t;
        let raw = step_response(t, omega_n, zeta);
        let end = step_response(settle_t, omega_n, zeta);
        let tail_fix = (1.0 - end) * (u as f64);
        (raw + tail_fix) as f32
    }
}

fn step_response(t: f64, omega_n: f64, zeta: f64) -> f64 {
    if zeta < 1.0 - 1e-6 {
        let wd = omega_n * (1.0 - zeta * zeta).sqrt();
        let decay = (-zeta * omega_n * t).exp();
        1.0 - decay * ((wd * t).cos() + (zeta * omega_n / wd) * (wd * t).sin())
    } else if zeta > 1.0 + 1e-6 {
        let root = (zeta * zeta - 1.0).sqrt();
        let r1 = -omega_n * (zeta - root);
        let r2 = -omega_n * (zeta + root);
        1.0 - (r2 * (r1 * t).exp() - r1 * (r2 * t).exp()) / (r2 - r1)
    } else {
        let decay = (-omega_n * t).exp();
        1.0 - decay * (1.0 + omega_n * t)
    }
}

#[inline]
fn ease_ratio(num: f64, den: f64) -> f32 {
    let cap = EASE_SLOPE_MAX as f64;
    if den * cap <= num.abs() {
        if num < 0.0 {
            -EASE_SLOPE_MAX
        } else {
            EASE_SLOPE_MAX
        }
    } else {
        (num / den) as f32
    }
}

#[inline]
fn bezier_coord(t: f64, p1: f64, p2: f64) -> f64 {
    let c = 3.0 * p1;
    let b = 3.0 * (p2 - p1) - c;
    let a = 1.0 - c - b;
    ((a * t + b) * t + c) * t
}

#[inline]
fn bezier_rate(t: f64, p1: f64, p2: f64) -> f64 {
    let c = 3.0 * p1;
    let b = 3.0 * (p2 - p1) - c;
    let a = 1.0 - c - b;
    (3.0 * a * t + 2.0 * b) * t + c
}

fn bezier_solve(u: f64, x1: f64, x2: f64) -> f64 {
    let mut t = u;
    for _ in 0..8 {
        let miss = bezier_coord(t, x1, x2) - u;
        if miss.abs() < 1.0e-10 {
            return t;
        }
        let rate = bezier_rate(t, x1, x2);
        if rate.abs() < 1.0e-6 {
            break;
        }
        t -= miss / rate;
    }
    if (0.0..=1.0).contains(&t) && (bezier_coord(t, x1, x2) - u).abs() < 1.0e-8 {
        return t;
    }
    let mut lo = 0.0;
    let mut hi = 1.0;
    for _ in 0..52 {
        let mid = 0.5 * (lo + hi);
        if bezier_coord(mid, x1, x2) < u {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn bezier_end_slope(dx: f64, dy: f64, dx2: f64, dy2: f64) -> f32 {
    if dx > 1.0e-9 || dy.abs() > 1.0e-9 {
        ease_ratio(dy, dx)
    } else if dx2 > 1.0e-9 || dy2.abs() > 1.0e-9 {
        ease_ratio(dy2, dx2)
    } else {
        1.0
    }
}

fn bezier_eval(u: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> (f32, f32) {
    let ax = x1.clamp(0.0, 1.0) as f64;
    let bx = x2.clamp(0.0, 1.0) as f64;
    let ay = y1 as f64;
    let by = y2 as f64;
    let t = bezier_solve(u as f64, ax, bx);
    let rate_x = bezier_rate(t, ax, bx);
    let rate_y = bezier_rate(t, ay, by);
    let slope = if rate_x.abs() < 1.0e-9 && rate_y.abs() < 1.0e-9 {
        1.0
    } else {
        ease_ratio(rate_y, rate_x.max(0.0))
    };
    (bezier_coord(t, ay, by) as f32, slope)
}

#[inline]
fn expo_in(u: f32) -> (f32, f32) {
    let p = 2.0f32.powf(10.0 * u - 10.0);
    ((p - EXPO_FLOOR) * EXPO_NORM, EXPO_RATE * p * EXPO_NORM)
}

#[inline]
fn expo_out(u: f32) -> (f32, f32) {
    let p = 2.0f32.powf(-10.0 * u);
    ((1.0 - p) * EXPO_NORM, EXPO_RATE * p * EXPO_NORM)
}

#[inline]
fn circ_arc(gap: f32) -> (f32, f32) {
    let w = 1.0 - gap;
    let s = (gap * (1.0 + w)).max(0.0).sqrt();
    (s, ease_ratio(w as f64, s as f64))
}

fn ease_slope_start(e: Ease) -> f32 {
    match e {
        Ease::Linear => 1.0,
        Ease::Smoothstep
        | Ease::CubicIn
        | Ease::CubicInOut
        | Ease::QuadInOut
        | Ease::QuartInOut
        | Ease::QuintInOut
        | Ease::CircInOut => 0.0,
        Ease::QuadOut => 2.0,
        Ease::CubicOut => 3.0,
        Ease::QuartOut => 4.0,
        Ease::QuintOut => 5.0,
        Ease::ExpoOut => EXPO_RATE * EXPO_NORM,
        Ease::ExpoIn | Ease::ExpoInOut => EXPO_RATE * EXPO_FLOOR * EXPO_NORM,
        Ease::CircOut => EASE_SLOPE_MAX,
        Ease::BackOut => 3.0 + BACK_OVERSHOOT,
        Ease::Bezier { x1, y1, x2, y2 } => {
            bezier_end_slope(x1.clamp(0.0, 1.0) as f64, y1 as f64, x2.clamp(0.0, 1.0) as f64, y2 as f64)
        }
    }
}

fn ease_slope_end(e: Ease) -> f32 {
    match e {
        Ease::Linear => 1.0,
        Ease::Smoothstep
        | Ease::CubicOut
        | Ease::CubicInOut
        | Ease::QuadOut
        | Ease::QuadInOut
        | Ease::QuartOut
        | Ease::QuartInOut
        | Ease::QuintOut
        | Ease::QuintInOut
        | Ease::CircOut
        | Ease::CircInOut
        | Ease::BackOut => 0.0,
        Ease::CubicIn => 3.0,
        Ease::ExpoOut | Ease::ExpoInOut => EXPO_RATE * EXPO_FLOOR * EXPO_NORM,
        Ease::ExpoIn => EXPO_RATE * EXPO_NORM,
        Ease::Bezier { x1, y1, x2, y2 } => bezier_end_slope(
            1.0 - x2.clamp(0.0, 1.0) as f64,
            1.0 - y2 as f64,
            1.0 - x1.clamp(0.0, 1.0) as f64,
            1.0 - y1 as f64,
        ),
    }
}

/// Evaluates `e` at normalized `u in [0, 1]`, returning `(value, d_value / du)`.
pub fn ease_eval(e: Ease, u: f32) -> (f32, f32) {
    if !(u > 0.0) {
        return (0.0, ease_slope_start(e));
    }
    if u >= 1.0 {
        return (1.0, ease_slope_end(e));
    }
    let w = 1.0 - u;
    match e {
        Ease::Linear => (u, 1.0),
        Ease::Smoothstep => (u * u * (3.0 - 2.0 * u), 6.0 * u * w),
        Ease::CubicIn => (u * u * u, 3.0 * u * u),
        Ease::CubicOut => (1.0 - w * w * w, 3.0 * w * w),
        Ease::CubicInOut => {
            if u < 0.5 {
                (4.0 * u * u * u, 12.0 * u * u)
            } else {
                let k = 2.0 * w;
                (1.0 - 0.5 * k * k * k, 3.0 * k * k)
            }
        }
        Ease::QuadOut => (1.0 - w * w, 2.0 * w),
        Ease::QuadInOut => {
            if u < 0.5 {
                (2.0 * u * u, 4.0 * u)
            } else {
                let k = 2.0 * w;
                (1.0 - 0.5 * k * k, 2.0 * k)
            }
        }
        Ease::QuartOut => (1.0 - w.powi(4), 4.0 * w.powi(3)),
        Ease::QuartInOut => {
            if u < 0.5 {
                (8.0 * u.powi(4), 32.0 * u.powi(3))
            } else {
                let k = 2.0 * w;
                (1.0 - 0.5 * k.powi(4), 4.0 * k.powi(3))
            }
        }
        Ease::QuintOut => (1.0 - w.powi(5), 5.0 * w.powi(4)),
        Ease::QuintInOut => {
            if u < 0.5 {
                (16.0 * u.powi(5), 80.0 * u.powi(4))
            } else {
                let k = 2.0 * w;
                (1.0 - 0.5 * k.powi(5), 5.0 * k.powi(4))
            }
        }
        Ease::ExpoOut => expo_out(u),
        Ease::ExpoIn => expo_in(u),
        Ease::ExpoInOut => {
            if u < 0.5 {
                let (v, d) = expo_in(2.0 * u);
                (0.5 * v, d)
            } else {
                let (v, d) = expo_out(2.0 * u - 1.0);
                (0.5 + 0.5 * v, d)
            }
        }
        Ease::CircOut => circ_arc(u),
        Ease::CircInOut => {
            if u < 0.5 {
                let (s, d) = circ_arc(2.0 * u);
                (0.5 * (1.0 - s), -d)
            } else {
                let (s, d) = circ_arc(2.0 * (u - 0.5));
                (0.5 + 0.5 * s, d)
            }
        }
        Ease::BackOut => {
            let s = BACK_OVERSHOOT;
            let k = u - 1.0;
            let v = 1.0 + (s + 1.0) * k * k * k + s * k * k;
            let d = 3.0 * (s + 1.0) * k * k + 2.0 * s * k;
            (v, d)
        }
        Ease::Bezier { x1, y1, x2, y2 } => bezier_eval(u, x1, y1, x2, y2),
    }
}

#[inline]
pub fn ease_at(e: Ease, u: f32) -> f32 {
    ease_eval(e, u).0
}

/// Disney anticipation ease matching `anomalyco/bloodshot` (`src/core/rhythm.blood`, MIT).
pub fn anticipate_and_snap(u: f32, pullback: f32) -> f32 {
    if !(u > 0.0) {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let p = pullback.max(0.0);
    if u < ANTICIPATE_WINDUP {
        let w = u / ANTICIPATE_WINDUP;
        return -p * w * w * (3.0 - 2.0 * w);
    }
    let v = (u - ANTICIPATE_WINDUP) / (1.0 - ANTICIPATE_WINDUP);
    let snap = (1.0 - 2.0f32.powf(-10.0 * v)) / (1.0 - EXPO_FLOOR);
    (1.0 + p) * snap - p
}

/// Catalog metadata exposed to Studio UI for curve selection.
pub fn curve_catalog() -> serde_json::Value {
    serde_json::json!([
        {"id": "smooth", "label": "Smooth", "group": "Classic"},
        {"id": "linear", "label": "Linear", "group": "Classic"},
        {"id": "in", "label": "Ease in", "group": "Classic"},
        {"id": "out", "label": "Ease out", "group": "Classic"},
        {"id": "hold", "label": "Hold", "group": "Classic"},
        {"id": "snap", "label": "Snap (Bloodshot)", "group": "Bloodshot"},
        {"id": "whip", "label": "Whip 85/85", "group": "Bloodshot"},
        {"id": "glide", "label": "Glide (QuintOut)", "group": "Bloodshot"},
        {"id": "crisp", "label": "Crisp (CircOut)", "group": "Bloodshot"},
        {"id": "exit", "label": "Exit", "group": "Bloodshot"},
        {"id": "expo_out", "label": "Expo Out", "group": "Bloodshot"},
        {"id": "back_out", "label": "Back Out", "group": "Bloodshot"},
        {"id": "anticipate", "label": "Anticipate & Snap", "group": "Bloodshot"},
        {"id": "spring_settle", "label": "Spring · Settle", "group": "Bloodshot Springs"},
        {"id": "spring_tactile", "label": "Spring · Tactile", "group": "Bloodshot Springs"},
        {"id": "spring_jelly", "label": "Spring · Jelly", "group": "Bloodshot Springs"}
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eases_hit_exact_endpoints_and_finite_slopes() {
        let curves = [
            Ease::Linear,
            Ease::Smoothstep,
            Ease::CubicIn,
            Ease::CubicOut,
            Ease::CubicInOut,
            Ease::QuadOut,
            Ease::QuadInOut,
            Ease::QuartOut,
            Ease::QuartInOut,
            Ease::QuintOut,
            Ease::QuintInOut,
            Ease::ExpoIn,
            Ease::ExpoOut,
            Ease::ExpoInOut,
            Ease::CircOut,
            Ease::CircInOut,
            Ease::BackOut,
            Ease::snap(),
            Ease::whip(),
            Ease::glide(),
            Ease::crisp(),
            Ease::exit(),
        ];
        for c in curves {
            let (v0, d0) = ease_eval(c, 0.0);
            let (v1, d1) = ease_eval(c, 1.0);
            assert_eq!(v0, 0.0, "{c:?}");
            assert_eq!(v1, 1.0, "{c:?}");
            assert!(d0.is_finite() && d1.is_finite(), "{c:?}");
            let (vm, dm) = ease_eval(c, 0.5);
            assert!(vm.is_finite() && dm.is_finite(), "{c:?}");
        }
        // BackOut overshoots ~5.7%
        let peak = (0..=100)
            .map(|i| ease_at(Ease::BackOut, i as f32 / 100.0))
            .fold(0.0f32, f32::max);
        assert!(peak > 1.05 && peak < 1.07, "peak={peak}");
    }

    #[test]
    fn anticipate_pulls_back_then_snaps_to_one() {
        assert_eq!(anticipate_and_snap(0.0, ANTICIPATE_PULLBACK), 0.0);
        assert_eq!(anticipate_and_snap(1.0, ANTICIPATE_PULLBACK), 1.0);
        let bottom = anticipate_and_snap(ANTICIPATE_WINDUP, ANTICIPATE_PULLBACK);
        assert!((bottom + ANTICIPATE_PULLBACK).abs() < 1e-4);
        assert!(anticipate_and_snap(0.64, ANTICIPATE_PULLBACK) > 0.96);
    }

    #[test]
    fn springs_settle_cleanly_and_jelly_overshoots() {
        for sp in [
            SpringSpec::snappy(),
            SpringSpec::smooth(),
            SpringSpec::camera(),
            SpringSpec::tactile(),
            SpringSpec::settle(),
            SpringSpec::jelly(),
        ] {
            assert_eq!(sp.eval_unit(0.0), 0.0);
            assert_eq!(sp.eval_unit(1.0), 1.0);
            assert!(sp.eval_unit(0.35).is_finite());
        }
        let jelly_peak = (0..=100)
            .map(|i| SpringSpec::jelly().eval_unit(i as f32 / 100.0))
            .fold(0.0f32, f32::max);
        assert!(jelly_peak > 1.15, "jelly peak={jelly_peak}");
        let snappy_peak = (0..=100)
            .map(|i| SpringSpec::snappy().eval_unit(i as f32 / 100.0))
            .fold(0.0f32, f32::max);
        assert!(snappy_peak <= 1.001, "snappy peak={snappy_peak}");
    }
}
