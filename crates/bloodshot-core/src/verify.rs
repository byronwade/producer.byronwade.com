//! CPU motion kinematics, spatial layout verifier, and WCAG 2.1 contrast helpers
//! ported from `anomalyco/bloodshot` (`src/verify/{rules.blood,temporal.blood,audit_luminance.blood}`, MIT).

use serde::{Deserialize, Serialize};

/// WCAG 2.x relative luminance for 8-bit sRGB.
pub fn wcag_relative_luminance(rgb: [u8; 3]) -> f64 {
    let ch = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])
}

/// WCAG 2.1 contrast ratio (`1.0..=21.0`). AA body >= 4.5, large text (>= 24pt) >= 3.0.
pub fn wcag_contrast_ratio(fg: [u8; 3], bg: [u8; 3]) -> f64 {
    let a = wcag_relative_luminance(fg);
    let b = wcag_relative_luminance(bg);
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SampledPose {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub visible: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MotionTrackSample {
    pub id: String,
    pub label: String,
    pub frames: Vec<SampledPose>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MotionLintInput {
    pub canvas_w: f32,
    pub canvas_h: f32,
    pub fps: u32,
    pub tracks: Vec<MotionTrackSample>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MotionDefect {
    pub rule: String,
    pub frame: u32,
    pub layer: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MotionLintReport {
    pub passed: bool,
    pub frames_checked: u32,
    pub defects: Vec<MotionDefect>,
}

const MAX_DEFECTS: usize = 64;

fn rect_overlap_ratio(a: &SampledPose, b: &SampledPose) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    let iw = (x1 - x0).max(0.0);
    let ih = (y1 - y0).max(0.0);
    let inter = iw * ih;
    let small = (a.w * a.h).min(b.w * b.h);
    if small <= 0.0 { 0.0 } else { inter / small }
}

fn on_canvas(p: &SampledPose, cw: f32, ch: f32) -> bool {
    p.x + p.w > 0.0 && p.x < cw && p.y + p.h > 0.0 && p.y < ch
}

fn push_defect(out: &mut Vec<MotionDefect>, rule: &str, frame: u32, layer: &str, detail: String) {
    if out.len() < MAX_DEFECTS {
        out.push(MotionDefect {
            rule: rule.to_owned(),
            frame,
            layer: layer.to_owned(),
            detail,
        });
    }
}

/// Runs Bloodshot-style CPU kinematics and spatial checks across sampled layer poses.
pub fn lint_motion(input: &MotionLintInput) -> MotionLintReport {
    let cw = input.canvas_w.max(1.0);
    let ch = input.canvas_h.max(1.0);
    let diag = (cw * cw + ch * ch).sqrt();
    let teleport_px = diag * 0.35;
    let mut defects = Vec::new();
    let mut frames_checked = 0u32;

    for track in &input.tracks {
        let len = track.frames.len();
        frames_checked = frames_checked.max(len as u32);
        let mut prev_dx = 0.0f32;
        let mut prev_dy = 0.0f32;
        let mut prev_speed = 0.0f32;
        let mut rev_frames: Vec<usize> = Vec::new();
        let reported_outside = false;
        let mut reported_osc = false;

        for f in 0..len {
            let cur = &track.frames[f];
            if !cur.x.is_finite()
                || !cur.y.is_finite()
                || !cur.w.is_finite()
                || !cur.h.is_finite()
                || cur.w <= 0.0
                || cur.h <= 0.0
            {
                push_defect(
                    &mut defects,
                    "non_finite",
                    f as u32,
                    &track.label,
                    "Position or size is invalid.".into(),
                );
                continue;
            }
            if f == 0 {
                continue;
            }
            let prev = &track.frames[f - 1];
            if !prev.visible && cur.visible && on_canvas(cur, cw, ch) {
                push_defect(
                    &mut defects,
                    "pop_in",
                    f as u32,
                    &track.label,
                    "Layer becomes visible while already inside the frame.".into(),
                );
            } else if prev.visible && !cur.visible && on_canvas(prev, cw, ch) {
                push_defect(
                    &mut defects,
                    "pop_out",
                    f as u32,
                    &track.label,
                    "Layer disappears abruptly while inside the frame.".into(),
                );
            }
            if !(prev.visible && cur.visible) {
                prev_dx = 0.0;
                prev_dy = 0.0;
                prev_speed = 0.0;
                rev_frames.clear();
                continue;
            }

            let dx = (cur.x + cur.w * 0.5) - (prev.x + prev.w * 0.5);
            let dy = (cur.y + cur.h * 0.5) - (prev.y + prev.h * 0.5);
            let speed = (dx * dx + dy * dy).sqrt();

            if speed > teleport_px {
                push_defect(
                    &mut defects,
                    "teleport",
                    f as u32,
                    &track.label,
                    format!("Jumps {speed:.0} px in one frame."),
                );
            } else if f >= 2 && prev_speed > 2.0 && speed > prev_speed * 8.0 && speed > 40.0 {
                push_defect(
                    &mut defects,
                    "jump",
                    f as u32,
                    &track.label,
                    format!("Sudden speed spike ({prev_speed:.0} to {speed:.0} px/frame)."),
                );
            }

            let rev_x = dx * prev_dx < -0.25;
            let rev_y = dy * prev_dy < -0.25;
            if rev_x || rev_y {
                rev_frames.push(f);
                rev_frames.retain(|&rf| f.saturating_sub(rf) <= 4);
                if rev_frames.len() >= 2 && !reported_osc {
                    reported_osc = true;
                    push_defect(
                        &mut defects,
                        "oscillation",
                        f as u32,
                        &track.label,
                        "Direction reverses twice within 4 frames (ringing/jiggle).".into(),
                    );
                }
            }
            if dx.abs() > 0.1 {
                prev_dx = dx;
            }
            if dy.abs() > 0.1 {
                prev_dy = dy;
            }
            prev_speed = speed;
        }

        if let Some(last) = track.frames.last() {
            if last.visible && !reported_outside && !on_canvas(last, cw, ch) {
                push_defect(
                    &mut defects,
                    "outside",
                    len.saturating_sub(1) as u32,
                    &track.label,
                    "Layer ends completely outside the canvas while visible.".into(),
                );
            } else if last.visible && !reported_outside {
                let margin = cw.min(ch) * 0.01;
                let clipped = last.x < -last.w * 0.5
                    || last.y < -last.h * 0.5
                    || last.x + last.w > cw + last.w * 0.5
                    || last.y + last.h > ch + last.h * 0.5;
                if clipped && (last.w > margin && last.h > margin) {
                    push_defect(
                        &mut defects,
                        "cut",
                        len.saturating_sub(1) as u32,
                        &track.label,
                        "Layer is cut heavily by the canvas edge at rest.".into(),
                    );
                }
            }
        }
    }

    // Sibling overlap check at the final rest frame (and frame 0).
    if input.tracks.len() >= 2 && frames_checked > 0 {
        let mut reported_pairs = std::collections::HashSet::new();
        for f in [0usize, (frames_checked as usize).saturating_sub(1)] {
            for i in 0..input.tracks.len() {
                let Some(a) = input.tracks[i].frames.get(f) else {
                    continue;
                };
                if !a.visible || !on_canvas(a, cw, ch) {
                    continue;
                }
                for j in (i + 1)..input.tracks.len() {
                    if reported_pairs.contains(&(i, j)) {
                        continue;
                    }
                    let Some(b) = input.tracks[j].frames.get(f) else {
                        continue;
                    };
                    if !b.visible || !on_canvas(b, cw, ch) {
                        continue;
                    }
                    let ratio = rect_overlap_ratio(a, b);
                    if ratio > 0.15 {
                        reported_pairs.insert((i, j));
                        push_defect(
                            &mut defects,
                            "overlap",
                            f as u32,
                            &format!("{} / {}", input.tracks[i].label, input.tracks[j].label),
                            format!("Layers overlap by {:.0}%.", ratio * 100.0),
                        );
                    }
                }
            }
        }
    }

    MotionLintReport {
        passed: defects.is_empty(),
        frames_checked,
        defects,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wcag_contrast_ratio_matches_known_values() {
        assert!((wcag_contrast_ratio([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-6);
        assert!((wcag_contrast_ratio([128, 128, 128], [128, 128, 128]) - 1.0).abs() < 1e-6);
        assert!(wcag_contrast_ratio([255, 255, 255], [50, 50, 50]) >= 4.5);
    }

    #[test]
    fn motion_lint_passes_smooth_move_and_catches_injected_defects() {
        let clean = MotionLintInput {
            canvas_w: 1920.0,
            canvas_h: 1080.0,
            fps: 30,
            tracks: vec![MotionTrackSample {
                id: "1".into(),
                label: "Title".into(),
                frames: (0..30)
                    .map(|f| SampledPose {
                        x: 100.0 + f as f32 * 10.0,
                        y: 200.0,
                        w: 300.0,
                        h: 80.0,
                        visible: true,
                    })
                    .collect(),
            }],
        };
        assert!(lint_motion(&clean).passed);

        let bad = MotionLintInput {
            canvas_w: 1920.0,
            canvas_h: 1080.0,
            fps: 30,
            tracks: vec![
                MotionTrackSample {
                    id: "t".into(),
                    label: "Teleport".into(),
                    frames: vec![
                        SampledPose { x: 100.0, y: 100.0, w: 100.0, h: 100.0, visible: true },
                        SampledPose { x: 1500.0, y: 800.0, w: 100.0, h: 100.0, visible: true },
                    ],
                },
                MotionTrackSample {
                    id: "o".into(),
                    label: "Jitter".into(),
                    frames: vec![
                        SampledPose { x: 200.0, y: 200.0, w: 50.0, h: 50.0, visible: true },
                        SampledPose { x: 215.0, y: 200.0, w: 50.0, h: 50.0, visible: true },
                        SampledPose { x: 200.0, y: 200.0, w: 50.0, h: 50.0, visible: true },
                        SampledPose { x: 215.0, y: 200.0, w: 50.0, h: 50.0, visible: true },
                    ],
                },
                MotionTrackSample {
                    id: "p".into(),
                    label: "Pop".into(),
                    frames: vec![
                        SampledPose { x: 400.0, y: 400.0, w: 50.0, h: 50.0, visible: false },
                        SampledPose { x: 400.0, y: 400.0, w: 50.0, h: 50.0, visible: true },
                    ],
                },
                MotionTrackSample {
                    id: "x".into(),
                    label: "Outside".into(),
                    frames: vec![
                        SampledPose { x: 2400.0, y: 400.0, w: 50.0, h: 50.0, visible: true },
                        SampledPose { x: 2400.0, y: 400.0, w: 50.0, h: 50.0, visible: true },
                    ],
                },
            ],
        };
        let report = lint_motion(&bad);
        assert!(!report.passed);
        let rules: Vec<&str> = report.defects.iter().map(|d| d.rule.as_str()).collect();
        for expected in ["teleport", "oscillation", "pop_in", "outside"] {
            assert!(rules.contains(&expected), "missing {expected} in {rules:?}");
        }
    }
}
