//! `BeatGrid` tempo clock and frame snapping ported from `anomalyco/bloodshot` (`src/core/rhythm.blood`, MIT).

use serde::{Deserialize, Serialize};

pub const DEPTH_BACKGROUND: f32 = 0.35;
pub const DEPTH_HERO: f32 = 1.0;
pub const DEPTH_FOREGROUND: f32 = 1.35;

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BeatGrid {
    pub bpm: f64,
    #[serde(default)]
    pub phase_s: f64,
}

impl BeatGrid {
    pub const fn new(bpm: f64) -> Self {
        Self { bpm, phase_s: 0.0 }
    }

    pub const fn with_phase(bpm: f64, phase_s: f64) -> Self {
        Self { bpm, phase_s }
    }

    /// Seconds per beat (non-positive or non-finite tempo falls back to 120 BPM).
    #[inline]
    pub fn period_s(self) -> f64 {
        if self.bpm > 0.0 && self.bpm.is_finite() {
            60.0 / self.bpm
        } else {
            0.5
        }
    }

    #[inline]
    pub fn beat_s(self, n: u64) -> f64 {
        self.phase_s + n as f64 * self.period_s()
    }

    #[inline]
    pub fn beat_ns(self, n: u64) -> u64 {
        let s = self.beat_s(n);
        if !(s > 0.0) || !s.is_finite() {
            return 0;
        }
        let ns = s * 1_000_000_000.0;
        if ns >= u64::MAX as f64 {
            u64::MAX
        } else {
            ns.round() as u64
        }
    }

    #[inline]
    pub fn beat_frame(self, n: u64, fps: f64) -> u32 {
        (self.beat_s(n).max(0.0) * fps.max(1.0)).round() as u32
    }

    pub fn beat_index(self, t_s: f64) -> u64 {
        if !self.phase_s.is_finite() || !(t_s > self.phase_s) {
            return 0;
        }
        if !t_s.is_finite() {
            return u64::MAX;
        }
        let period = self.period_s();
        let b = (t_s - self.phase_s) / period;
        let r = b.round();
        let k = if t_s < self.phase_s + r * period {
            r - 1.0
        } else {
            r
        };
        if k >= u64::MAX as f64 {
            u64::MAX
        } else {
            k.max(0.0) as u64
        }
    }

    pub fn beat_phase(self, t_s: f64) -> f32 {
        if !t_s.is_finite() || !self.phase_s.is_finite() || t_s <= self.phase_s {
            return 0.0;
        }
        let period = self.period_s();
        let b = (t_s - self.phase_s) / period;
        if !(b > 0.0) || !b.is_finite() {
            return 0.0;
        }
        if t_s == self.phase_s + b.round() * period {
            return 0.0;
        }
        let p = (b - b.floor()) as f32;
        if !(p > 0.0) || p >= 1.0 { 0.0 } else { p }
    }

    pub fn on_beat(self, t_s: f64, n: u64, dur_s: f64) -> f32 {
        let dt = t_s - self.beat_s(n);
        if !(dt > 0.0) {
            return 0.0;
        }
        if !(dur_s > 0.0) || dt >= dur_s {
            return 1.0;
        }
        (dt / dur_s) as f32
    }

    pub fn pulse(self, t_s: f64, sharpness: f32) -> f32 {
        if !t_s.is_finite() || !self.phase_s.is_finite() || t_s < self.phase_s {
            return 0.0;
        }
        let k = if sharpness.is_finite() && sharpness > 0.0 {
            sharpness
        } else {
            1.0
        };
        (1.0 - self.beat_phase(t_s)).powf(k)
    }

    /// Snaps a frame index to the nearest beat subdivision (e.g., 1 = quarter note, 2 = eighth, 4 = sixteenth).
    pub fn snap_frame_to_beat(self, frame: u32, fps: f64, subdivision: u32) -> u32 {
        let fps = fps.max(1.0);
        let step = self.period_s() / subdivision.max(1) as f64;
        let t = frame as f64 / fps;
        let beats = ((t - self.phase_s) / step).round().max(0.0);
        let snapped = (self.phase_s + beats * step).max(0.0);
        (snapped * fps).round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_grid_120bpm_matches_copper_relay_timing() {
        let g = BeatGrid::new(120.0);
        assert_eq!(g.period_s(), 0.5);
        assert_eq!(g.beat_ns(3), 1_500_000_000);
        assert_eq!(g.beat_frame(3, 60.0), 90);
        assert_eq!(g.beat_index(1.5), 3);
        assert_eq!(g.beat_index(1.499), 2);
        assert_eq!(g.beat_phase(1.5), 0.0);
        assert!((g.beat_phase(1.75) - 0.5).abs() < 1e-6);
        assert_eq!(g.snap_frame_to_beat(14, 30.0, 1), 15);
        assert_eq!(g.snap_frame_to_beat(17, 30.0, 1), 15);
        assert_eq!(g.snap_frame_to_beat(8, 30.0, 2), 8);
    }

    #[test]
    fn non_positive_bpm_falls_back_to_120() {
        assert_eq!(BeatGrid::new(0.0).period_s(), 0.5);
        assert_eq!(BeatGrid::new(f64::NAN).period_s(), 0.5);
    }
}
