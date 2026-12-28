//! Pure-Rust coarse-to-fine 2D ROI subject tracker using zero-mean normalized
//! cross-correlation (NCC) with parabolic sub-pixel refinement and drift-resistant
//! template adaptation.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackRoi {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TrackConfig {
    pub search_radius: i32,
    pub min_confidence: f32,
    pub adapt_rate: f32,
}

impl Default for TrackConfig {
    fn default() -> Self {
        Self {
            search_radius: 28,
            min_confidence: 0.45,
            adapt_rate: 0.08,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackSample {
    pub frame: u64,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub cx: f64,
    pub cy: f64,
    pub confidence: f32,
    pub lost: bool,
}

fn sample_patch(
    frame: &[u8],
    fw: usize,
    fh: usize,
    ox: f64,
    oy: f64,
    tw: usize,
    th: usize,
    stride_x: f64,
    stride_y: f64,
    out: &mut [f32],
) {
    let max_x = fw.saturating_sub(1) as f64;
    let max_y = fh.saturating_sub(1) as f64;
    for py in 0..th {
        let sy = (oy + py as f64 * stride_y).clamp(0.0, max_y);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(fh - 1);
        let fy = (sy - y0 as f64) as f32;
        for px in 0..tw {
            let sx = (ox + px as f64 * stride_x).clamp(0.0, max_x);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(fw - 1);
            let fx = (sx - x0 as f64) as f32;
            let p00 = frame[y0 * fw + x0] as f32;
            let p10 = frame[y0 * fw + x1] as f32;
            let p01 = frame[y1 * fw + x0] as f32;
            let p11 = frame[y1 * fw + x1] as f32;
            let top = p00 + (p10 - p00) * fx;
            let bot = p01 + (p11 - p01) * fx;
            out[py * tw + px] = top + (bot - top) * fy;
        }
    }
}

fn zero_mean_norm(buf: &[f32], zm: &mut [f32]) -> f32 {
    let n = buf.len() as f32;
    if n <= 0.0 {
        return 0.0;
    }
    let mean = buf.iter().copied().sum::<f32>() / n;
    let mut sq = 0.0_f32;
    for (dst, &v) in zm.iter_mut().zip(buf.iter()) {
        let d = v - mean;
        *dst = d;
        sq += d * d;
    }
    sq.sqrt()
}

#[allow(clippy::too_many_arguments)]
fn eval_ncc(
    frame: &[u8],
    fw: usize,
    fh: usize,
    ox: f64,
    oy: f64,
    tw: usize,
    th: usize,
    stride_x: f64,
    stride_y: f64,
    tpl_zm: &[f32],
    tpl_norm: f32,
    scratch: &mut [f32],
) -> f32 {
    if tpl_norm < 1.0e-3 {
        return 0.0;
    }
    sample_patch(frame, fw, fh, ox, oy, tw, th, stride_x, stride_y, scratch);
    let n = scratch.len() as f32;
    let mean = scratch.iter().copied().sum::<f32>() / n;
    let mut dot = 0.0_f32;
    let mut sq = 0.0_f32;
    for (&s, &t) in scratch.iter().zip(tpl_zm.iter()) {
        let d = s - mean;
        dot += d * t;
        sq += d * d;
    }
    let norm = sq.sqrt();
    if norm < 1.0e-3 {
        return 0.0;
    }
    (dot / (norm * tpl_norm)).clamp(-1.0, 1.0)
}

fn parabolic_offset(left: f32, mid: f32, right: f32) -> f64 {
    let denom = left - 2.0 * mid + right;
    if denom.abs() < 1.0e-5 {
        return 0.0;
    }
    (0.5 * (left - right) / denom).clamp(-0.5, 0.5) as f64
}

/// Tracks `initial` across grayscale 8-bit `frames` (`width * height` bytes each).
pub fn track_sequence(
    frames: &[&[u8]],
    width: usize,
    height: usize,
    start_frame: u64,
    initial: TrackRoi,
    cfg: &TrackConfig,
) -> Vec<TrackSample> {
    if frames.is_empty() || width < 8 || height < 8 {
        return Vec::new();
    }
    let expected = width * height;
    if frames[0].len() < expected {
        return Vec::new();
    }

    let rw = initial.w.max(8.0).min(width as f64);
    let rh = initial.h.max(8.0).min(height as f64);
    let mut cur_x = initial.x.clamp(0.0, (width as f64 - rw).max(0.0));
    let mut cur_y = initial.y.clamp(0.0, (height as f64 - rh).max(0.0));

    // Bound internal template dimensions to <= 64x64 (via strided sampling) for fast real-time tracking.
    let tw = (rw.round() as usize).clamp(8, 64);
    let th = (rh.round() as usize).clamp(8, 64);
    let stride_x = if tw > 1 { (rw - 1.0) / (tw - 1) as f64 } else { 1.0 };
    let stride_y = if th > 1 { (rh - 1.0) / (th - 1) as f64 } else { 1.0 };

    let n = tw * th;
    let mut tpl = vec![0.0_f32; n];
    sample_patch(frames[0], width, height, cur_x, cur_y, tw, th, stride_x, stride_y, &mut tpl);
    let mut tpl_zm = vec![0.0_f32; n];
    let mut tpl_norm = zero_mean_norm(&tpl, &mut tpl_zm);
    let mut scratch = vec![0.0_f32; n];

    let max_ox = (width as f64 - rw).max(0.0);
    let max_oy = (height as f64 - rh).max(0.0);
    let radius = cfg.search_radius.clamp(4, 128);
    let min_conf = cfg.min_confidence.clamp(0.05, 0.99);
    let adapt = cfg.adapt_rate.clamp(0.0, 0.5);

    let mut out = Vec::with_capacity(frames.len());
    out.push(TrackSample {
        frame: start_frame,
        x: cur_x,
        y: cur_y,
        w: rw,
        h: rh,
        cx: cur_x + rw * 0.5,
        cy: cur_y + rh * 0.5,
        confidence: if tpl_norm >= 1.0e-3 { 1.0 } else { 0.0 },
        lost: tpl_norm < 1.0e-3,
    });

    for (idx, frame) in frames.iter().enumerate().skip(1) {
        if frame.len() < expected || tpl_norm < 1.0e-3 {
            out.push(TrackSample {
                frame: start_frame + idx as u64,
                x: cur_x,
                y: cur_y,
                w: rw,
                h: rh,
                cx: cur_x + rw * 0.5,
                cy: cur_y + rh * 0.5,
                confidence: 0.0,
                lost: true,
            });
            continue;
        }

        // Coarse search at 2 px step.
        let mut best_x = cur_x;
        let mut best_y = cur_y;
        let mut best_score = eval_ncc(
            frame, width, height, cur_x, cur_y, tw, th, stride_x, stride_y, &tpl_zm, tpl_norm,
            &mut scratch,
        );
        let base_x = cur_x.round() as i32;
        let base_y = cur_y.round() as i32;
        let mut dy = -radius;
        while dy <= radius {
            let cy = (base_y + dy) as f64;
            if cy >= 0.0 && cy <= max_oy {
                let mut dx = -radius;
                while dx <= radius {
                    let cx = (base_x + dx) as f64;
                    if cx >= 0.0 && cx <= max_ox {
                        let s = eval_ncc(
                            frame, width, height, cx, cy, tw, th, stride_x, stride_y, &tpl_zm,
                            tpl_norm, &mut scratch,
                        );
                        if s > best_score {
                            best_score = s;
                            best_x = cx;
                            best_y = cy;
                        }
                    }
                    dx += 2;
                }
            }
            dy += 2;
        }

        // Fine 1 px search around coarse winner.
        let fx0 = best_x.round() as i32;
        let fy0 = best_y.round() as i32;
        for fdy in -2..=2 {
            let cy = (fy0 + fdy) as f64;
            if cy < 0.0 || cy > max_oy {
                continue;
            }
            for fdx in -2..=2 {
                let cx = (fx0 + fdx) as f64;
                if cx < 0.0 || cx > max_ox {
                    continue;
                }
                let s = eval_ncc(
                    frame, width, height, cx, cy, tw, th, stride_x, stride_y, &tpl_zm, tpl_norm,
                    &mut scratch,
                );
                if s > best_score {
                    best_score = s;
                    best_x = cx;
                    best_y = cy;
                }
            }
        }

        if best_score >= min_conf {
            // Sub-pixel 1D parabolic refinement.
            let sl = eval_ncc(
                frame, width, height, (best_x - 1.0).clamp(0.0, max_ox), best_y, tw, th, stride_x,
                stride_y, &tpl_zm, tpl_norm, &mut scratch,
            );
            let sr = eval_ncc(
                frame, width, height, (best_x + 1.0).clamp(0.0, max_ox), best_y, tw, th, stride_x,
                stride_y, &tpl_zm, tpl_norm, &mut scratch,
            );
            let su = eval_ncc(
                frame, width, height, best_x, (best_y - 1.0).clamp(0.0, max_oy), tw, th, stride_x,
                stride_y, &tpl_zm, tpl_norm, &mut scratch,
            );
            let sd = eval_ncc(
                frame, width, height, best_x, (best_y + 1.0).clamp(0.0, max_oy), tw, th, stride_x,
                stride_y, &tpl_zm, tpl_norm, &mut scratch,
            );
            cur_x = (best_x + parabolic_offset(sl, best_score, sr)).clamp(0.0, max_ox);
            cur_y = (best_y + parabolic_offset(su, best_score, sd)).clamp(0.0, max_oy);

            if adapt > 0.0 && best_score >= 0.72 {
                sample_patch(frame, width, height, cur_x, cur_y, tw, th, stride_x, stride_y, &mut scratch);
                let keep = 1.0 - adapt;
                for (t, &s) in tpl.iter_mut().zip(scratch.iter()) {
                    *t = *t * keep + s * adapt;
                }
                tpl_norm = zero_mean_norm(&tpl, &mut tpl_zm);
            }
            out.push(TrackSample {
                frame: start_frame + idx as u64,
                x: cur_x,
                y: cur_y,
                w: rw,
                h: rh,
                cx: cur_x + rw * 0.5,
                cy: cur_y + rh * 0.5,
                confidence: best_score,
                lost: false,
            });
        } else {
            out.push(TrackSample {
                frame: start_frame + idx as u64,
                x: cur_x,
                y: cur_y,
                w: rw,
                h: rh,
                cx: cur_x + rw * 0.5,
                cy: cur_y + rh * 0.5,
                confidence: best_score.max(0.0),
                lost: true,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_textured_target(w: usize, h: usize, tx: usize, ty: usize, sz: usize) -> Vec<u8> {
        let mut buf = vec![28u8; w * h];
        for y in 0..sz {
            for x in 0..sz {
                let fx = tx + x;
                let fy = ty + y;
                if fx < w && fy < h {
                    let checker = ((x / 4) + (y / 4)) % 2;
                    let grad = ((x * 160) / sz.max(1)) as u8;
                    buf[fy * w + fx] = if checker == 0 { 60 + grad } else { 235 - grad / 2 };
                }
            }
        }
        buf
    }

    #[test]
    fn tracks_moving_textured_target_accurately() {
        let (w, h, sz) = (160, 100, 24);
        let owned: Vec<Vec<u8>> = (0..12)
            .map(|i| draw_textured_target(w, h, 20 + i * 5, 30 + i * 2, sz))
            .collect();
        let refs: Vec<&[u8]> = owned.iter().map(Vec::as_slice).collect();
        let samples = track_sequence(
            &refs,
            w,
            h,
            0,
            TrackRoi { x: 20.0, y: 30.0, w: sz as f64, h: sz as f64 },
            &TrackConfig::default(),
        );
        assert_eq!(samples.len(), 12);
        for (i, s) in samples.iter().enumerate() {
            assert!(!s.lost, "frame {i} unexpectedly lost");
            let ex = (20 + i * 5) as f64;
            let ey = (30 + i * 2) as f64;
            assert!(
                (s.x - ex).abs() <= 1.0 && (s.y - ey).abs() <= 1.0,
                "frame {i}: got ({}, {}), expected ({ex}, {ey})",
                s.x,
                s.y
            );
        }
    }

    #[test]
    fn marks_blank_occlusion_as_lost_and_recovers() {
        let (w, h, sz) = (128, 96, 20);
        let f0 = draw_textured_target(w, h, 40, 32, sz);
        let f1 = vec![12u8; w * h];
        let f2 = draw_textured_target(w, h, 44, 34, sz);
        let refs = [f0.as_slice(), f1.as_slice(), f2.as_slice()];
        let samples = track_sequence(
            &refs,
            w,
            h,
            10,
            TrackRoi { x: 40.0, y: 32.0, w: 20.0, h: 20.0 },
            &TrackConfig::default(),
        );
        assert!(!samples[0].lost);
        assert!(samples[1].lost);
        assert!(!samples[2].lost);
        assert!((samples[2].x - 44.0).abs() <= 1.0);
        assert!((samples[2].y - 34.0).abs() <= 1.0);
    }

    #[test]
    fn clamps_out_of_bounds_roi_safely() {
        let (w, h) = (64, 48);
        let f0 = draw_textured_target(w, h, 40, 20, 20);
        let samples = track_sequence(
            &[f0.as_slice()],
            w,
            h,
            0,
            TrackRoi { x: 100.0, y: -10.0, w: 999.0, h: 2.0 },
            &TrackConfig::default(),
        );
        assert_eq!(samples.len(), 1);
        assert!(samples[0].x >= 0.0 && samples[0].y >= 0.0);
        assert!(samples[0].w <= w as f64 && samples[0].h >= 8.0);
    }
}
