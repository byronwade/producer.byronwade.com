//! Signal-level stereo audio QA ported from `anomalyco/bloodshot` (`src/verify/audio/audio_qa.blood`, MIT).
//! Checks per-channel DC offset, sample-step click discontinuities, L/R phase correlation,
//! `<120 Hz` sub-bass stereo side energy, SOF/EOF hard-chop edges, and quiet-frame HF noise-floor steps.

use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudioQaConfig {
    pub max_dc_offset: f32,
    pub max_clicks: u64,
    pub min_stereo_corr: f32,
    pub max_sub_side_db: f32,
    pub is_loop: bool,
    pub max_seam_delta: f32,
    pub allow_sof_hard_cut: bool,
    pub allow_eof_hard_cut: bool,
    pub edge_window_ms: u32,
    pub edge_max_rms_dbfs: f32,
    pub edge_max_peak_dbfs: f32,
    pub hf_window_ms: u32,
    pub hf_cutoff_hz: f32,
    pub hf_quiet_max_rms_dbfs: f32,
    pub hf_floor_min_dbfs: f32,
    pub hf_max_step_db: f32,
    pub hf_min_quiet_windows: u32,
    pub hf_steady_spread_db: f32,
}

impl Default for AudioQaConfig {
    fn default() -> Self {
        Self {
            max_dc_offset: 0.005,
            max_clicks: 0,
            min_stereo_corr: 0.15,
            max_sub_side_db: 0.0,
            is_loop: false,
            max_seam_delta: 0.05,
            allow_sof_hard_cut: false,
            allow_eof_hard_cut: false,
            edge_window_ms: 20,
            edge_max_rms_dbfs: -45.0,
            edge_max_peak_dbfs: -45.0,
            hf_window_ms: 100,
            hf_cutoff_hz: 4000.0,
            hf_quiet_max_rms_dbfs: -30.0,
            hf_floor_min_dbfs: -55.0,
            hf_max_step_db: 6.0,
            hf_min_quiet_windows: 2,
            hf_steady_spread_db: 4.0,
        }
    }
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct HfFloorStep {
    pub at_ms: u64,
    pub from_dbfs: f32,
    pub to_dbfs: f32,
    pub step_db: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AudioQaReport {
    pub frames: u64,
    pub sample_rate: u32,
    pub finite: bool,
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub dc_offset_l: f32,
    pub dc_offset_r: f32,
    pub stereo_corr: f32,
    pub sub_side_dbfs: f32,
    pub seam_delta: f32,
    pub sof_rms_dbfs: f32,
    pub sof_peak_dbfs: f32,
    pub sof_chop: bool,
    pub eof_rms_dbfs: f32,
    pub eof_peak_dbfs: f32,
    pub eof_chop: bool,
    pub click_count: u64,
    pub click_times_ms: Vec<f32>,
    pub hf_floor_steps: Vec<HfFloorStep>,
    pub max_hf_step_db: f32,
    pub dc_ok: bool,
    pub clicks_ok: bool,
    pub corr_ok: bool,
    pub sub_side_ok: bool,
    pub seam_ok: bool,
    pub sof_chop_ok: bool,
    pub eof_chop_ok: bool,
    pub hf_floor_ok: bool,
    pub passed: bool,
}

#[inline]
fn linear_to_db(x: f64) -> f32 {
    if !(x > 1.0e-6) {
        -120.0
    } else {
        (20.0 * x.log10()).max(-120.0) as f32
    }
}

const MAX_REPORTED_CLICKS: usize = 64;

#[derive(Copy, Clone)]
struct QuietWin {
    at_ms: u64,
    hf_db: f32,
    quiet: bool,
}

fn measure_edge_window(samples: &[f32], start_f: usize, end_f: usize) -> (f32, f32) {
    let total = samples.len() / 2;
    let lo = start_f.min(total);
    let hi = end_f.min(total);
    if hi <= lo {
        return (-120.0, -120.0);
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f64;
    for fi in lo..hi {
        let l = samples[fi * 2] as f64;
        let r = samples[fi * 2 + 1] as f64;
        sum_sq += 0.5 * (l * l + r * r);
        peak = peak.max(l.abs()).max(r.abs());
    }
    (linear_to_db((sum_sq / (hi - lo) as f64).sqrt()), linear_to_db(peak))
}

fn smooth_quiet_ramp_step(
    wins: &[QuietWin],
    from_idx: usize,
    to_idx: usize,
    rising: bool,
    cfg: &AudioQaConfig,
) -> Option<f32> {
    if to_idx <= from_idx {
        return None;
    }
    let mut max_adj = 0.0f32;
    for m in from_idx..to_idx {
        let (a, b) = (wins[m], wins[m + 1]);
        if !a.quiet || !b.quiet {
            return None;
        }
        if a.hf_db.max(b.hf_db) <= cfg.hf_floor_min_dbfs {
            continue;
        }
        let step = b.hf_db - a.hf_db;
        if (rising && step < 0.0) || (!rising && step > 0.0) {
            return None;
        }
        let mag = step.abs();
        if mag > cfg.hf_max_step_db {
            return None;
        }
        max_adj = max_adj.max(mag);
    }
    Some(max_adj)
}

fn smooth_fade_out_after_loud(
    wins: &[QuietWin],
    from_idx: usize,
    to_idx: usize,
    prev_floor: f32,
    cfg: &AudioQaConfig,
) -> Option<f32> {
    if to_idx <= from_idx || !(from_idx..=to_idx).any(|m| !wins[m].quiet) {
        return None;
    }
    let tail_drop = prev_floor - wins[to_idx].hf_db;
    if wins[to_idx].hf_db <= cfg.hf_floor_min_dbfs && tail_drop <= cfg.hf_max_step_db {
        return Some(tail_drop.max(0.0));
    }
    let mut max_adj = 0.0f32;
    for m in ((from_idx + 1)..=to_idx).rev() {
        let (a, b) = (wins[m - 1], wins[m]);
        if a.hf_db.max(b.hf_db) > cfg.hf_floor_min_dbfs {
            let step = b.hf_db - a.hf_db;
            if step > 0.0 || -step > cfg.hf_max_step_db {
                return None;
            }
            max_adj = max_adj.max(-step);
        }
        let entry_drop = prev_floor - a.hf_db;
        if entry_drop <= cfg.hf_max_step_db {
            return Some(max_adj.max(entry_drop));
        }
    }
    None
}

fn detect_hf_floor_steps(samples: &[f32], sr: u32, cfg: &AudioQaConfig) -> (Vec<HfFloorStep>, f32) {
    let mut steps = Vec::new();
    let frames = samples.len() / 2;
    let sr_u = sr as usize;
    if frames == 0 || sr_u == 0 || cfg.hf_window_ms == 0 {
        return (steps, 0.0);
    }
    let win_f = (sr_u * cfg.hf_window_ms as usize) / 1000;
    if win_f < 8 || frames < win_f * 2 {
        return (steps, 0.0);
    }
    let sr_f = sr as f64;
    let fc = (cfg.hf_cutoff_hz as f64).clamp(10.0, sr_f * 0.49);
    let rc = 1.0 / (TAU * fc);
    let dt = 1.0 / sr_f;
    let alpha = rc / (rc + dt);
    let n_wins = frames / win_f;
    let mut wins = Vec::with_capacity(n_wins);
    let (mut prev_xl, mut prev_xr, mut prev_yl, mut prev_yr) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let inv_w = 1.0 / win_f as f64;
    let sub_f = (sr_u / 200).max(64);
    let use_sub = win_f >= sub_f * 2;
    let inv_sub = 1.0 / sub_f as f64;
    let max_floor_crest_db = 18.0f32;

    for wi in 0..n_wins {
        let base = wi * win_f;
        let (mut bb_sq, mut bb_peak, mut hf_sq, mut sub_hf_sq) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let mut sub_count = 0usize;
        let mut min_sub_hf_ms = f64::INFINITY;
        for j in 0..win_f {
            let idx = (base + j) * 2;
            let xl = samples[idx] as f64;
            let xr = samples[idx + 1] as f64;
            let yl = alpha * (prev_yl + xl - prev_xl);
            let yr = alpha * (prev_yr + xr - prev_xr);
            prev_xl = xl;
            prev_xr = xr;
            prev_yl = yl;
            prev_yr = yr;
            bb_peak = bb_peak.max(xl.abs()).max(xr.abs());
            let hf_e = 0.5 * (yl * yl + yr * yr);
            bb_sq += 0.5 * (xl * xl + xr * xr);
            hf_sq += hf_e;
            if use_sub {
                sub_hf_sq += hf_e;
                sub_count += 1;
                if sub_count == sub_f {
                    min_sub_hf_ms = min_sub_hf_ms.min(sub_hf_sq * inv_sub);
                    sub_hf_sq = 0.0;
                    sub_count = 0;
                }
            }
        }
        let bb_db = linear_to_db((bb_sq * inv_w).sqrt());
        let peak_db = linear_to_db(bb_peak);
        let hf_ms = if use_sub && min_sub_hf_ms.is_finite() {
            min_sub_hf_ms
        } else {
            hf_sq * inv_w
        };
        let hf_db = linear_to_db(hf_ms.sqrt());
        let impulsive = bb_db > cfg.hf_floor_min_dbfs && (peak_db - bb_db) > max_floor_crest_db;
        wins.push(QuietWin {
            at_ms: (base as u64 * 1000) / sr as u64,
            hf_db,
            quiet: bb_db <= cfg.hf_quiet_max_rms_dbfs && !impulsive,
        });
    }

    let k = cfg.hf_min_quiet_windows.max(1) as usize;
    if n_wins < k {
        return (steps, 0.0);
    }
    let mut has_prev = false;
    let mut prev_i = 0usize;
    let mut prev_floor = -120.0f32;
    let mut max_step = 0.0f32;
    for i in 0..=(n_wins - k) {
        let mut all_quiet = true;
        let (mut lo, mut hi, mut sum) = (120.0f32, -120.0f32, 0.0f64);
        for j in 0..k {
            let w = wins[i + j];
            if !w.quiet {
                all_quiet = false;
                break;
            }
            lo = lo.min(w.hf_db);
            hi = hi.max(w.hf_db);
            sum += w.hf_db as f64;
        }
        if !all_quiet {
            continue;
        }
        if !(hi <= cfg.hf_floor_min_dbfs || (hi - lo) <= cfg.hf_steady_spread_db) {
            continue;
        }
        let floor_db = (sum / k as f64) as f32;
        if has_prev && floor_db.max(prev_floor) > cfg.hf_floor_min_dbfs {
            let raw_delta = (floor_db - prev_floor).abs();
            let delta = if raw_delta > cfg.hf_max_step_db {
                let from_idx = prev_i + k - 1;
                let rising = floor_db > prev_floor;
                smooth_quiet_ramp_step(&wins, from_idx, i, rising, cfg)
                    .or_else(|| {
                        if !rising {
                            smooth_fade_out_after_loud(&wins, from_idx, i, prev_floor, cfg)
                        } else {
                            None
                        }
                    })
                    .unwrap_or(raw_delta)
            } else {
                raw_delta
            };
            max_step = max_step.max(delta);
            if delta > cfg.hf_max_step_db {
                steps.push(HfFloorStep {
                    at_ms: wins[i].at_ms,
                    from_dbfs: prev_floor,
                    to_dbfs: floor_db,
                    step_db: floor_db - prev_floor,
                });
            }
        }
        prev_i = i;
        prev_floor = floor_db;
        has_prev = true;
    }
    (steps, max_step)
}

/// Runs Bloodshot's extended signal-level QA over interleaved stereo `f32` PCM (`[-1, 1]`).
pub fn analyze_audio_qa(samples: &[f32], sample_rate: u32, cfg: &AudioQaConfig) -> AudioQaReport {
    let sr = sample_rate.max(1);
    let frames = samples.len() / 2;
    if frames == 0 {
        return AudioQaReport {
            frames: 0,
            sample_rate: sr,
            finite: true,
            rms_dbfs: -120.0,
            peak_dbfs: -120.0,
            dc_offset_l: 0.0,
            dc_offset_r: 0.0,
            stereo_corr: 1.0,
            sub_side_dbfs: -120.0,
            seam_delta: 0.0,
            sof_rms_dbfs: -120.0,
            sof_peak_dbfs: -120.0,
            sof_chop: false,
            eof_rms_dbfs: -120.0,
            eof_peak_dbfs: -120.0,
            eof_chop: false,
            click_count: 0,
            click_times_ms: Vec::new(),
            hf_floor_steps: Vec::new(),
            max_hf_step_db: 0.0,
            dc_ok: true,
            clicks_ok: true,
            corr_ok: true,
            sub_side_ok: true,
            seam_ok: true,
            sof_chop_ok: true,
            eof_chop_ok: true,
            hf_floor_ok: true,
            passed: true,
        };
    }

    let mut finite = true;
    let (mut sum_l, mut sum_r, mut sum_sq, mut peak) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let (mut sq_l, mut sq_r, mut lr) = (0.0f64, 0.0f64, 0.0f64);
    // 1-pole LP at 120 Hz for stereo side energy.
    let rc_sub = 1.0 / (TAU * 120.0);
    let dt = 1.0 / sr as f64;
    let alpha_sub = dt / (rc_sub + dt);
    let mut sub_side_lp = 0.0f64;
    let mut sub_side_sq = 0.0f64;
    let mut slope_sq = 0.0025f64;
    let mut click_count = 0u64;
    let mut click_times_ms = Vec::new();

    for fi in 0..frames {
        let l = samples[fi * 2] as f64;
        let r = samples[fi * 2 + 1] as f64;
        if !l.is_finite() || !r.is_finite() {
            finite = false;
            continue;
        }
        sum_l += l;
        sum_r += r;
        sum_sq += 0.5 * (l * l + r * r);
        peak = peak.max(l.abs()).max(r.abs());
        sq_l += l * l;
        sq_r += r * r;
        lr += l * r;
        let side = 0.5 * (l - r);
        sub_side_lp += alpha_sub * (side - sub_side_lp);
        sub_side_sq += sub_side_lp * sub_side_lp;
        if fi > 0 {
            let step = (l - samples[(fi - 1) * 2] as f64)
                .abs()
                .max((r - samples[(fi - 1) * 2 + 1] as f64).abs());
            let is_click = step > 0.42 && step * step > 14.0 * 14.0 * slope_sq;
            slope_sq = slope_sq * 0.985 + step * step * 0.015;
            if is_click {
                click_count += 1;
                if click_times_ms.len() < MAX_REPORTED_CLICKS {
                    click_times_ms.push((fi as f64 * 1000.0 / sr as f64) as f32);
                }
            }
        }
    }

    let inv_n = 1.0 / frames as f64;
    let dc_l = (sum_l * inv_n) as f32;
    let dc_r = (sum_r * inv_n) as f32;
    let rms_dbfs = linear_to_db((sum_sq * inv_n).sqrt());
    let peak_dbfs = linear_to_db(peak);
    let sub_side_dbfs = linear_to_db((sub_side_sq * inv_n).sqrt());
    let corr_den = (sq_l * sq_r).sqrt();
    let stereo_corr = if corr_den > 1.0e-12 {
        (lr / corr_den).clamp(-1.0, 1.0) as f32
    } else {
        1.0
    };
    let last = (frames - 1) * 2;
    let seam_delta = if frames >= 2 {
        ((samples[0] - samples[last]).abs())
            .max((samples[1] - samples[last + 1]).abs())
    } else {
        0.0
    };
    if cfg.is_loop && seam_delta as f64 > 0.42 && (seam_delta as f64).powi(2) > 14.0 * 14.0 * slope_sq {
        click_count += 1;
        if click_times_ms.len() < MAX_REPORTED_CLICKS {
            click_times_ms.push((frames as f64 * 1000.0 / sr as f64) as f32);
        }
    }

    let edge_f = ((sr as usize * cfg.edge_window_ms as usize) / 1000).clamp(1, frames);
    let (sof_rms_dbfs, sof_peak_dbfs) = measure_edge_window(samples, 0, edge_f);
    let (eof_rms_dbfs, eof_peak_dbfs) = measure_edge_window(samples, frames - edge_f, frames);
    let sof_chop = !cfg.is_loop
        && !cfg.allow_sof_hard_cut
        && cfg.edge_window_ms > 0
        && (sof_rms_dbfs > cfg.edge_max_rms_dbfs || sof_peak_dbfs > cfg.edge_max_peak_dbfs);
    let eof_chop = !cfg.is_loop
        && !cfg.allow_eof_hard_cut
        && cfg.edge_window_ms > 0
        && (eof_rms_dbfs > cfg.edge_max_rms_dbfs || eof_peak_dbfs > cfg.edge_max_peak_dbfs);

    let (hf_floor_steps, max_hf_step_db) = detect_hf_floor_steps(samples, sr, cfg);

    let dc_ok = finite && dc_l.abs() <= cfg.max_dc_offset && dc_r.abs() <= cfg.max_dc_offset;
    let clicks_ok = click_count <= cfg.max_clicks;
    let corr_ok = rms_dbfs <= -90.0 || stereo_corr >= cfg.min_stereo_corr;
    let sub_side_ok = cfg.max_sub_side_db >= 0.0 || sub_side_dbfs <= cfg.max_sub_side_db;
    let seam_ok = !cfg.is_loop || seam_delta <= cfg.max_seam_delta;
    let sof_chop_ok = !sof_chop;
    let eof_chop_ok = !eof_chop;
    let hf_floor_ok = hf_floor_steps.is_empty();
    let passed = finite && dc_ok && clicks_ok && corr_ok && sub_side_ok && seam_ok && sof_chop_ok && eof_chop_ok && hf_floor_ok;

    AudioQaReport {
        frames: frames as u64,
        sample_rate: sr,
        finite,
        rms_dbfs,
        peak_dbfs,
        dc_offset_l: dc_l,
        dc_offset_r: dc_r,
        stereo_corr,
        sub_side_dbfs,
        seam_delta,
        sof_rms_dbfs,
        sof_peak_dbfs,
        sof_chop,
        eof_rms_dbfs,
        eof_peak_dbfs,
        eof_chop,
        click_count,
        click_times_ms,
        hf_floor_steps,
        max_hf_step_db,
        dc_ok,
        clicks_ok,
        corr_ok,
        sub_side_ok,
        seam_ok,
        sof_chop_ok,
        eof_chop_ok,
        hf_floor_ok,
        passed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_faded_sine_passes_all_audio_qa_checks() {
        let sr = 48_000u32;
        let frames = sr as usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let fade_in = ((t - 0.025) / 0.08).clamp(0.0, 1.0);
            let fade_out = ((0.975 - t) / 0.08).clamp(0.0, 1.0);
            let env = fade_in.min(fade_out);
            let s = (TAU as f32 * 440.0 * t).sin() * 0.25 * env;
            pcm.extend_from_slice(&[s, s]);
        }
        let rep = analyze_audio_qa(&pcm, sr, &AudioQaConfig::default());
        assert!(rep.passed, "{rep:?}");
    }

    #[test]
    fn detects_dc_click_phase_inversion_sof_chop_and_hf_step() {
        let sr = 48_000u32;
        let frames = sr as usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        let mut seed = 1u32;
        let mut next_noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0
        };
        for i in 0..frames {
            let amp = if i < frames / 2 { 0.002 } else { 0.02 };
            let n = next_noise() * amp;
            let s = 0.05 + n;
            pcm.extend_from_slice(&[s, -s]);
        }
        // Inject a sharp click discontinuity.
        pcm[sr as usize] = 0.9;
        pcm[sr as usize + 1] = -0.9;
        let rep = analyze_audio_qa(&pcm, sr, &AudioQaConfig::default());
        assert!(!rep.passed);
        assert!(!rep.dc_ok, "{rep:?}");
        assert!(!rep.clicks_ok, "{rep:?}");
        assert!(!rep.corr_ok, "{rep:?}");
        assert!(!rep.sof_chop_ok, "{rep:?}");

        // Dedicated HF noise-floor step test without DC offset so windows stay below -30 dBFS.
        let mut floor_pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let amp = if i < frames / 2 { 0.002 } else { 0.02 };
            let n = next_noise() * amp;
            floor_pcm.extend_from_slice(&[n, n]);
        }
        let frep = analyze_audio_qa(&floor_pcm, sr, &AudioQaConfig::default());
        assert!(!frep.hf_floor_ok, "{frep:?}");
    }
}
