//! ITU-R BS.1770-4 gated loudness (LUFS), loudness range (LRA), 4x oversampled polyphase FIR
//! true-peak (`dBTP`), lookahead true-peak brickwall limiter, whole-buffer loudness mastering,
//! and lookahead sidechain voice ducking.
//!
//! Ported from `anomalyco/bloodshot` (`pkg/audio/dsp/dynamics.blood` and
//! `src/audio/mix_duck.blood`, MIT).

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const DEFAULT_SR: u32 = 48_000;
const LIM_LA: usize = 192;
const LIM_MASK: usize = 255;
const LIM_MA: usize = 90;
const DEC_FRAMES: usize = 16;
const MASTER_MIN_GAIN_DB: f64 = -60.0;
const MASTER_MAX_GAIN_DB: f64 = 24.0;

#[inline]
fn clamp_f64(x: f64, lo: f64, hi: f64) -> f64 {
    if !(x > lo) {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

#[inline]
fn lin_to_db(lin: f64) -> f32 {
    if lin <= 1.0e-6 {
        -120.0
    } else {
        (20.0 * lin.log10()) as f32
    }
}

#[inline]
fn db_to_lin(db: f32) -> f32 {
    if db <= -120.0 {
        0.0
    } else {
        10.0_f64.powf(db as f64 / 20.0) as f32
    }
}

#[derive(Copy, Clone)]
struct KWeightBiquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl KWeightBiquad {
    #[inline]
    fn step(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

fn k_weight_stage1(sr: u32) -> KWeightBiquad {
    if sr == 48_000 {
        return KWeightBiquad {
            b0: 1.53512485958697,
            b1: -2.69169618940638,
            b2: 1.19839281085285,
            a1: -1.69065929318241,
            a2: 0.73248077421585,
            z1: 0.0,
            z2: 0.0,
        };
    }
    let fs = if sr == 0 {
        DEFAULT_SR as f64
    } else {
        sr as f64
    };
    let f0 = 1681.974450955533;
    let q = 0.7071752369554196;
    let k = (PI * f0 / fs).tan();
    let vh = 10.0_f64.powf(3.999843853973347 / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    KWeightBiquad {
        b0: (vh + vb * k / q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
        z1: 0.0,
        z2: 0.0,
    }
}

fn k_weight_stage2(sr: u32) -> KWeightBiquad {
    if sr == 48_000 {
        return KWeightBiquad {
            b0: 1.0,
            b1: -2.0,
            b2: 1.0,
            a1: -1.99004745483398,
            a2: 0.99007225036621,
            z1: 0.0,
            z2: 0.0,
        };
    }
    let fs = if sr == 0 {
        DEFAULT_SR as f64
    } else {
        sr as f64
    };
    let f0 = 38.13547087602444;
    let q = 0.5003270373238773;
    let k = (PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    KWeightBiquad {
        b0: 1.0 / a0,
        b1: -2.0 / a0,
        b2: 1.0 / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
        z1: 0.0,
        z2: 0.0,
    }
}

struct KWeightHopMeter {
    s1_l: KWeightBiquad,
    s2_l: KWeightBiquad,
    s1_r: KWeightBiquad,
    s2_r: KWeightBiquad,
    hop_len: usize,
    cur_sum: f64,
    cur_n: usize,
    hop_e: Vec<f64>,
}

impl KWeightHopMeter {
    fn new(sr: u32, frames: usize) -> Self {
        let rate = if sr == 0 { DEFAULT_SR } else { sr };
        let hop_len = if rate >= 10 { (rate / 10) as usize } else { 1 };
        Self {
            s1_l: k_weight_stage1(rate),
            s2_l: k_weight_stage2(rate),
            s1_r: k_weight_stage1(rate),
            s2_r: k_weight_stage2(rate),
            hop_len,
            cur_sum: 0.0,
            cur_n: 0,
            hop_e: Vec::with_capacity(frames / hop_len + 2),
        }
    }

    #[inline]
    fn frame(&mut self, xl: f64, xr: f64) -> f64 {
        let kl = self.s2_l.step(self.s1_l.step(xl));
        let kr = self.s2_r.step(self.s1_r.step(xr));
        kl * kl + kr * kr
    }

    #[inline]
    fn push(&mut self, e: f64, frames: usize) {
        self.cur_sum += e * frames as f64;
        self.cur_n += frames;
        if self.cur_n >= self.hop_len {
            self.hop_e.push(self.cur_sum / self.cur_n as f64);
            self.cur_sum = 0.0;
            self.cur_n = 0;
        }
    }
}

const TP_FIR_P1: [f64; 12] = [
    -0.001222644522, 0.006816039766, -0.021591465532, 0.055688593945,
    -0.144771881999, 0.879320459384, 0.304509200873, -0.116300742968,
    0.056051316162, -0.025776200864, 0.009960170894, -0.002682845139,
];
const TP_FIR_P2: [f64; 12] = [
    -0.000877961502, 0.006791864312, -0.023533827844, 0.062718685021,
    -0.158411792641, 0.601494718666, 0.649321430256, -0.200498239555,
    0.095047075585, -0.044799060729, 0.018304088323, -0.005556979892,
];
const TP_FIR_P3: [f64; 12] = [
    0.0, 0.003248952176, -0.012621257018, 0.035163408029,
    -0.088115830511, 0.271476819982, 0.913892583989, -0.175934354797,
    0.080460957033, -0.038569045286, 0.016517717384, -0.005519950981,
];

fn tp_build_rot(coefs: [f64; 12]) -> [f64; 144] {
    let mut rot = [0.0; 144];
    for head in 0..12 {
        let base = head * 12;
        for j in 0..12 {
            rot[base + j] = coefs[(head + 12 - j) % 12];
        }
    }
    rot
}

#[inline(always)]
fn tp_dot12_rot(hist: &[f64; 12], rot: &[f64; 144], b: usize) -> f64 {
    hist[0] * rot[b]
        + hist[1] * rot[b + 1]
        + hist[2] * rot[b + 2]
        + hist[3] * rot[b + 3]
        + hist[4] * rot[b + 4]
        + hist[5] * rot[b + 5]
        + hist[6] * rot[b + 6]
        + hist[7] * rot[b + 7]
        + hist[8] * rot[b + 8]
        + hist[9] * rot[b + 9]
        + hist[10] * rot[b + 10]
        + hist[11] * rot[b + 11]
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn tp_step_stereo(
    hist_l: &mut [f64; 12],
    hist_r: &mut [f64; 12],
    head: &mut usize,
    xl: f64,
    xr: f64,
    r1: &[f64; 144],
    r2: &[f64; 144],
    r3: &[f64; 144],
) -> f64 {
    *head = if *head + 1 == 12 { 0 } else { *head + 1 };
    hist_l[*head] = xl;
    hist_r[*head] = xr;
    let b = *head * 12;
    let mut pk = xl.abs().max(xr.abs());
    pk = pk.max(tp_dot12_rot(hist_l, r1, b).abs());
    pk = pk.max(tp_dot12_rot(hist_l, r2, b).abs());
    pk = pk.max(tp_dot12_rot(hist_l, r3, b).abs());
    pk = pk.max(tp_dot12_rot(hist_r, r1, b).abs());
    pk = pk.max(tp_dot12_rot(hist_r, r2, b).abs());
    pk = pk.max(tp_dot12_rot(hist_r, r3, b).abs());
    pk
}

fn gated_lufs_from_hops(hop_e: &[f64], cur_sum: f64, cur_n: usize) -> (f32, f32, Vec<f64>) {
    let mut blocks = Vec::new();
    if hop_e.len() >= 4 {
        blocks.reserve(hop_e.len() - 3);
        for i in 0..(hop_e.len() - 3) {
            blocks.push((hop_e[i] + hop_e[i + 1] + hop_e[i + 2] + hop_e[i + 3]) * 0.25);
        }
    } else if !hop_e.is_empty() {
        let s: f64 = hop_e.iter().sum();
        blocks.push(s / hop_e.len() as f64);
    } else if cur_n > 0 {
        blocks.push(cur_sum / cur_n as f64);
    }

    let abs_thresh = 10.0_f64.powf((-70.0 + 0.691) / 10.0);
    let mut abs_sum = 0.0;
    let mut abs_cnt = 0usize;
    let mut max_z = 0.0_f64;
    for &z in &blocks {
        if z > max_z {
            max_z = z;
        }
        if z > abs_thresh {
            abs_sum += z;
            abs_cnt += 1;
        }
    }
    let max_mom = if max_z <= 1.0e-12 {
        -120.0
    } else {
        (-0.691 + 10.0 * max_z.log10()) as f32
    };
    let mut lufs = -120.0_f32;
    if abs_cnt > 0 {
        let rel_thresh = (abs_sum / abs_cnt as f64) * 0.1;
        let mut rel_sum = 0.0;
        let mut rel_cnt = 0usize;
        for &z in &blocks {
            if z > abs_thresh && z > rel_thresh {
                rel_sum += z;
                rel_cnt += 1;
            }
        }
        if rel_cnt > 0 {
            lufs = (-0.691 + 10.0 * (rel_sum / rel_cnt as f64).log10()) as f32;
        }
    }
    (lufs, max_mom, blocks)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LufsStats {
    pub integrated_lufs: f32,
    pub max_momentary_lufs: f32,
    pub lra_lu: f32,
    pub true_peak_dbtp: f32,
    pub clipped_samples: u64,
}

/// Measures ITU-R BS.1770-4 integrated LUFS, max 400 ms momentary LUFS, LRA (10th..95th pct),
/// and 4x oversampled polyphase FIR true peak (`dBTP`) on interleaved stereo `f32` PCM.
pub fn measure_lufs(samples: &[f32], sr: u32) -> LufsStats {
    measure_lufs_inner(samples, sr, true)
}

fn measure_lufs_inner(samples: &[f32], sr: u32, compute_lra: bool) -> LufsStats {
    let frames = samples.len() / 2;
    if frames == 0 {
        return LufsStats {
            integrated_lufs: -120.0,
            max_momentary_lufs: -120.0,
            lra_lu: 0.0,
            true_peak_dbtp: -120.0,
            clipped_samples: 0,
        };
    }
    let rate = if sr == 0 { DEFAULT_SR } else { sr };
    let mut meter = KWeightHopMeter::new(rate, frames);
    let r1 = tp_build_rot(TP_FIR_P1);
    let r2 = tp_build_rot(TP_FIR_P2);
    let r3 = tp_build_rot(TP_FIR_P3);
    let mut hist_l = [0.0; 12];
    let mut hist_r = [0.0; 12];
    let mut head = 0usize;
    let mut peak_abs = 0.0_f64;
    let mut clipped = 0u64;

    for fi in 0..frames {
        let xl = samples[fi * 2] as f64;
        let xr = samples[fi * 2 + 1] as f64;
        if xl.abs() >= 1.0 {
            clipped += 1;
        }
        if xr.abs() >= 1.0 {
            clipped += 1;
        }
        let tp = tp_step_stereo(&mut hist_l, &mut hist_r, &mut head, xl, xr, &r1, &r2, &r3);
        if tp > peak_abs {
            peak_abs = tp;
        }
        let ke = meter.frame(xl, xr);
        meter.push(ke, 1);
    }

    let (lufs, max_mom, blocks) = gated_lufs_from_hops(&meter.hop_e, meter.cur_sum, meter.cur_n);
    let mut lra_lu = 0.0_f32;
    if compute_lra {
        let abs_thresh = 10.0_f64.powf((-70.0 + 0.691) / 10.0);
        let mut st_blocks = Vec::new();
        let mut st_abs_sum = 0.0;
        let mut st_abs_cnt = 0usize;
        let n_hops = meter.hop_e.len();
        if n_hops >= 30 {
            st_blocks.reserve(n_hops - 29);
            let mut win_sum: f64 = meter.hop_e[..30].iter().sum();
            let z0 = win_sum / 30.0;
            st_blocks.push(z0);
            if z0 > abs_thresh {
                st_abs_sum += z0;
                st_abs_cnt += 1;
            }
            for i in 30..n_hops {
                win_sum += meter.hop_e[i] - meter.hop_e[i - 30];
                let z = win_sum / 30.0;
                st_blocks.push(z);
                if z > abs_thresh {
                    st_abs_sum += z;
                    st_abs_cnt += 1;
                }
            }
        } else {
            st_blocks = blocks;
            for &z in &st_blocks {
                if z > abs_thresh {
                    st_abs_sum += z;
                    st_abs_cnt += 1;
                }
            }
        }
        let mut uvals = Vec::new();
        if st_abs_cnt > 0 {
            let lra_rel = (st_abs_sum / st_abs_cnt as f64) * 0.01;
            for &z in &st_blocks {
                if z > abs_thresh && z > lra_rel {
                    let v = ((-0.691 + 10.0 * z.log10()) * 1000.0) as i64 + 200_000;
                    uvals.push(v.max(0) as u64);
                }
            }
        }
        if uvals.len() >= 2 {
            uvals.sort_unstable();
            let i10 = (uvals.len() * 10) / 100;
            let i95 = ((uvals.len() * 95) / 100).min(uvals.len() - 1);
            lra_lu = (uvals[i95] as f64 - uvals[i10] as f64) as f32 * 0.001;
        }
    }

    LufsStats {
        integrated_lufs: lufs,
        max_momentary_lufs: max_mom,
        lra_lu,
        true_peak_dbtp: lin_to_db(peak_abs),
        clipped_samples: clipped,
    }
}

struct LimiterSmooth {
    dq_idx: [usize; 256],
    dq_val: [f64; 256],
    dq_head: usize,
    dq_len: usize,
    g_env: f64,
    ma1: [f64; 90],
    ma2: [f64; 90],
    ma1_sum: f64,
    ma2_sum: f64,
    ma_pos: usize,
    seeded: bool,
}

impl LimiterSmooth {
    fn new() -> Self {
        Self {
            dq_idx: [0; 256],
            dq_val: [1.0; 256],
            dq_head: 0,
            dq_len: 0,
            g_env: 1.0,
            ma1: [1.0; 90],
            ma2: [1.0; 90],
            ma1_sum: 90.0,
            ma2_sum: 90.0,
            ma_pos: 0,
            seeded: false,
        }
    }

    fn push_and_smooth(&mut self, t: usize, g_raw: f64, la: usize, ma_len: usize, rel_c: f64) -> f64 {
        if t >= la && self.dq_len > 0 && self.dq_idx[self.dq_head] <= t - la {
            self.dq_head = (self.dq_head + 1) & LIM_MASK;
            self.dq_len -= 1;
        }
        while self.dq_len > 0 {
            let back = (self.dq_head + self.dq_len - 1) & LIM_MASK;
            if self.dq_val[back] >= g_raw {
                self.dq_len -= 1;
            } else {
                break;
            }
        }
        let push_pos = (self.dq_head + self.dq_len) & LIM_MASK;
        self.dq_idx[push_pos] = t;
        self.dq_val[push_pos] = g_raw;
        self.dq_len += 1;

        if t + 1 < la {
            return 1.0;
        }
        let out_fi = t + 1 - la;
        let g_min = self.dq_val[self.dq_head];
        let inv_ma = 1.0 / ma_len as f64;
        if !self.seeded {
            self.g_env = g_min;
            for k in 0..ma_len {
                self.ma1[k] = g_min;
                self.ma2[k] = g_min;
            }
            self.ma1_sum = g_min * ma_len as f64;
            self.ma2_sum = g_min * ma_len as f64;
            self.seeded = true;
        } else if g_min < self.g_env {
            self.g_env = g_min;
        } else {
            self.g_env = g_min + rel_c * (self.g_env - g_min);
        }
        self.ma1_sum = self.ma1_sum - self.ma1[self.ma_pos] + self.g_env;
        self.ma1[self.ma_pos] = self.g_env;
        let s1 = self.ma1_sum * inv_ma;
        self.ma2_sum = self.ma2_sum - self.ma2[self.ma_pos] + s1;
        self.ma2[self.ma_pos] = s1;
        self.ma_pos = if self.ma_pos + 1 >= ma_len {
            0
        } else {
            self.ma_pos + 1
        };

        if (out_fi & 4095) == 4095 {
            self.ma1_sum = self.ma1[..ma_len].iter().sum();
            self.ma2_sum = self.ma2[..ma_len].iter().sum();
        }
        clamp_f64(self.ma2_sum * inv_ma, 0.0, 1.0)
    }
}

/// 192-sample lookahead C1-smoothed 4x true-peak brickwall limiter into `dst`.
pub fn apply_true_peak_limiter(raw: &[f32], dst: &mut [f32], sr: u32, mul: f64, lim_ceil: f64) {
    let frames = raw.len() / 2;
    if frames == 0 || dst.len() < frames * 2 {
        return;
    }
    let r1 = tp_build_rot(TP_FIR_P1);
    let r2 = tp_build_rot(TP_FIR_P2);
    let r3 = tp_build_rot(TP_FIR_P3);
    let mut delay_l = [0.0; 256];
    let mut delay_r = [0.0; 256];
    let mut hist_l = [0.0; 12];
    let mut hist_r = [0.0; 12];
    let mut f_head = 0usize;
    let fs = if sr == 0 {
        DEFAULT_SR as f64
    } else {
        sr as f64
    };
    let rel_c = (-1.0 / (0.090 * fs)).exp();
    let mut sm = LimiterSmooth::new();

    for t in 0..(frames + LIM_LA - 1) {
        let xl = if t < frames { raw[t * 2] as f64 * mul } else { 0.0 };
        let xr = if t < frames {
            raw[t * 2 + 1] as f64 * mul
        } else {
            0.0
        };
        let slot = t & LIM_MASK;
        delay_l[slot] = xl;
        delay_r[slot] = xr;
        let tp = tp_step_stereo(&mut hist_l, &mut hist_r, &mut f_head, xl, xr, &r1, &r2, &r3);
        let g_raw = if tp > lim_ceil { lim_ceil / tp } else { 1.0 };
        let g_smooth = sm.push_and_smooth(t, g_raw, LIM_LA, LIM_MA, rel_c);
        if t + 1 >= LIM_LA {
            let out_fi = t + 1 - LIM_LA;
            let out_slot = out_fi & LIM_MASK;
            dst[out_fi * 2] = (delay_l[out_slot] * g_smooth) as f32;
            dst[out_fi * 2 + 1] = (delay_r[out_slot] * g_smooth) as f32;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn decimated_limited_lufs(
    blk_tp: &[f64],
    blk_ke_mean: &[f64],
    total_frames: usize,
    eval_start: usize,
    eval_end: usize,
    sr: u32,
    mul: f64,
    lim_ceil: f64,
) -> f32 {
    let n_blk = blk_tp.len();
    if n_blk == 0 || eval_end <= eval_start {
        return -120.0;
    }
    let rate = if sr == 0 { DEFAULT_SR } else { sr };
    let la_b = 12usize;
    let ma_b = 6usize;
    let rel_b = (-(DEC_FRAMES as f64) / (0.090 * rate as f64)).exp();
    let mut sm = LimiterSmooth::new();
    let mut meter = KWeightHopMeter::new(rate, eval_end - eval_start);
    let mul2 = mul * mul;

    for t in 0..(n_blk + la_b - 1) {
        let tp = if t < n_blk { blk_tp[t] * mul } else { 0.0 };
        let g_raw = if tp > lim_ceil { lim_ceil / tp } else { 1.0 };
        let g_sm = sm.push_and_smooth(t, g_raw, la_b, ma_b, rel_b);
        if t + 1 >= la_b {
            let out_b = t + 1 - la_b;
            let b0 = out_b * DEC_FRAMES;
            let b1 = (b0 + DEC_FRAMES).min(total_frames);
            let ov0 = b0.max(eval_start);
            let ov1 = b1.min(eval_end);
            if ov1 > ov0 {
                let e_per_frame = blk_ke_mean[out_b] * mul2 * g_sm * g_sm;
                let mut rem_ov = ov1 - ov0;
                while rem_ov > 0 {
                    let space = meter.hop_len - meter.cur_n;
                    let take = rem_ov.min(space);
                    meter.push(e_per_frame, take);
                    rem_ov -= take;
                }
            }
        }
    }
    gated_lufs_from_hops(&meter.hop_e, meter.cur_sum, meter.cur_n).0
}

/// Masters interleaved stereo `raw` to `target_lufs` (ITU-R BS.1770-4) with
/// `true_peak_dbtp <= ceiling_dbtp`.
pub fn master_buffer_lufs(raw: &[f32], sr: u32, target_lufs: f32, ceiling_dbtp: f32) -> Vec<f32> {
    let total_frames = raw.len() / 2;
    if total_frames == 0 {
        return raw.to_vec();
    }
    let rate = if sr == 0 { DEFAULT_SR } else { sr };
    let n_blk = total_frames.div_ceil(DEC_FRAMES);
    let mut blk_tp = vec![0.0_f64; n_blk];
    let mut blk_ke_mean = vec![0.0_f64; n_blk];

    let mut meter = KWeightHopMeter::new(rate, total_frames);
    let r1 = tp_build_rot(TP_FIR_P1);
    let r2 = tp_build_rot(TP_FIR_P2);
    let r3 = tp_build_rot(TP_FIR_P3);
    let mut hist_l = [0.0; 12];
    let mut hist_r = [0.0; 12];
    let mut head = 0usize;

    for b in 0..n_blk {
        let f0 = b * DEC_FRAMES;
        let f1 = (f0 + DEC_FRAMES).min(total_frames);
        let mut b_tp = 0.0_f64;
        let mut b_ke = 0.0_f64;
        for fi in f0..f1 {
            let xl = raw[fi * 2] as f64;
            let xr = raw[fi * 2 + 1] as f64;
            let tp = tp_step_stereo(&mut hist_l, &mut hist_r, &mut head, xl, xr, &r1, &r2, &r3);
            if tp > b_tp {
                b_tp = tp;
            }
            let ke = meter.frame(xl, xr);
            b_ke += ke;
            meter.push(ke, 1);
        }
        blk_tp[b] = b_tp;
        blk_ke_mean[b] = b_ke / (f1 - f0) as f64;
    }

    let (init_lufs, _, _) = gated_lufs_from_hops(&meter.hop_e, meter.cur_sum, meter.cur_n);
    if init_lufs <= -100.0 {
        return raw.to_vec();
    }

    let lim_ceil = clamp_f64(
        10.0_f64.powf((ceiling_dbtp as f64 - 0.10) / 20.0),
        0.01,
        0.995,
    );
    let mut drive_db = clamp_f64(
        (target_lufs - init_lufs) as f64,
        MASTER_MIN_GAIN_DB,
        MASTER_MAX_GAIN_DB,
    );
    let mut prev_est = -120.0_f64;

    for iter in 0..6 {
        let mul = 10.0_f64.powf(drive_db / 20.0);
        let est = decimated_limited_lufs(
            &blk_tp,
            &blk_ke_mean,
            total_frames,
            0,
            total_frames,
            rate,
            mul,
            lim_ceil,
        );
        let err = target_lufs as f64 - est as f64;
        if err.abs() <= 0.02 {
            break;
        }
        if iter > 0 && err > 0.0 && (est as f64 - prev_est) < 0.01 {
            break;
        }
        prev_est = est as f64;
        let next_db = clamp_f64(drive_db + err, MASTER_MIN_GAIN_DB, MASTER_MAX_GAIN_DB);
        if next_db == drive_db {
            break;
        }
        drive_db = next_db;
    }

    let mut work = vec![0.0_f32; raw.len()];
    let mut prev_lufs = -120.0_f64;
    let mut last_tp = ceiling_dbtp;
    for polish in 0..3 {
        let mul = 10.0_f64.powf(drive_db / 20.0);
        apply_true_peak_limiter(raw, &mut work, rate, mul, lim_ceil);
        let rep = measure_lufs_inner(&work[..total_frames * 2], rate, false);
        last_tp = rep.true_peak_dbtp;
        if polish == 2 {
            break;
        }
        let err = target_lufs as f64 - rep.integrated_lufs as f64;
        if err.abs() <= 0.05 && rep.true_peak_dbtp <= ceiling_dbtp {
            break;
        }
        if polish > 0 && err > 0.0 && (rep.integrated_lufs as f64 - prev_lufs) < 0.02 {
            break;
        }
        prev_lufs = rep.integrated_lufs as f64;
        let next_db = clamp_f64(drive_db + err, MASTER_MIN_GAIN_DB, MASTER_MAX_GAIN_DB);
        if next_db == drive_db {
            break;
        }
        drive_db = next_db;
    }

    if last_tp > ceiling_dbtp {
        let trim = 10.0_f64.powf((ceiling_dbtp as f64 - last_tp as f64 - 0.05) / 20.0) as f32;
        for sample in &mut work {
            *sample *= trim;
        }
    }
    work
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct DuckConfig {
    pub depth_db: f32,
    pub lookahead_ms: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub thresh_db: f32,
}

impl Default for DuckConfig {
    fn default() -> Self {
        Self {
            depth_db: -12.0,
            lookahead_ms: 8.0,
            attack_ms: 6.0,
            release_ms: 130.0,
            thresh_db: -34.0,
        }
    }
}

/// Smoothly ducks interleaved stereo `bed` around `cfg.thresh_db` driven by interleaved stereo
/// `guide` (voice), using a 9 dB smoothstep soft knee and lookahead detection.
pub fn duck_by_lookahead(bed: &mut [f32], guide: &[f32], sr: u32, cfg: &DuckConfig) {
    let depth_abs = (cfg.depth_db.abs()) as f64;
    if !(depth_abs > 0.0) || !depth_abs.is_finite() {
        return;
    }
    let t_frames = bed.len() / 2;
    let sc_frames = guide.len() / 2;
    if t_frames == 0 || sc_frames == 0 {
        return;
    }
    let rate = if sr == 0 { DEFAULT_SR } else { sr } as f64;
    let la_frames = (cfg.lookahead_ms.max(0.0) as f64 * 0.001 * rate + 0.5) as usize;

    let det_att = (-1.0 / (2.5 * 0.001 * rate).max(1.0)).exp();
    let det_rel = (-1.0 / (0.018 * rate).max(1.0)).exp();
    let gr_att = (-1.0 / (cfg.attack_ms.max(0.1) as f64 * 0.001 * rate).max(1.0)).exp();
    let gr_rel = (-1.0 / (cfg.release_ms.max(1.0) as f64 * 0.001 * rate).max(1.0)).exp();
    let thresh = cfg.thresh_db as f64;

    let mut env_sq = 0.0_f64;
    let mut cur_gr_db = 0.0_f64;
    for fi in 0..t_frames {
        let probe_f = fi + la_frames;
        let sc_pwr = if probe_f < sc_frames {
            let sl = guide[probe_f * 2] as f64;
            let sr_v = guide[probe_f * 2 + 1] as f64;
            (sl * sl + sr_v * sr_v) * 0.5
        } else {
            0.0
        };
        let dc = if sc_pwr > env_sq { det_att } else { det_rel };
        env_sq = sc_pwr + dc * (env_sq - sc_pwr);

        let sc_db = lin_to_db(env_sq.sqrt()) as f64;
        let over = sc_db - (thresh - 3.0);
        let want_gr_db = if over <= 0.0 {
            0.0
        } else {
            let u = clamp_f64(over / 9.0, 0.0, 1.0);
            depth_abs * u * u * (3.0 - 2.0 * u)
        };
        let gc = if want_gr_db > cur_gr_db {
            gr_att
        } else {
            gr_rel
        };
        cur_gr_db = want_gr_db + gc * (cur_gr_db - want_gr_db);

        if cur_gr_db > 0.0001 {
            let g = db_to_lin(-(cur_gr_db as f32));
            bed[fi * 2] *= g;
            bed[fi * 2 + 1] *= g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_stereo(sr: u32, secs: f32, freq_hz: f32, amp: f32) -> Vec<f32> {
        let frames = (sr as f32 * secs) as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (2.0 * std::f32::consts::PI * freq_hz * i as f32 / sr as f32).sin() * amp;
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn sine_loudness_and_silence_match_bs1770() {
        let sr = 48_000;
        let amp = 10.0_f32.powf(-18.0 / 20.0);
        let buf = sine_stereo(sr, 2.0, 1000.0, amp);
        let stats = measure_lufs(&buf, sr);
        assert!(
            (stats.integrated_lufs - (-18.0)).abs() < 0.6,
            "integrated={}",
            stats.integrated_lufs
        );
        assert!(stats.true_peak_dbtp > -18.5 && stats.true_peak_dbtp < -17.5);
        assert_eq!(stats.clipped_samples, 0);

        let silent = vec![0.0_f32; sr as usize * 2];
        let s_stats = measure_lufs(&silent, sr);
        assert_eq!(s_stats.integrated_lufs, -120.0);
        assert_eq!(s_stats.true_peak_dbtp, -120.0);
    }

    #[test]
    fn polyphase_true_peak_catches_intersample_overs() {
        let sr = 48_000;
        let frames = 2048;
        let mut out = Vec::with_capacity(frames * 2);
        // Quarter-Nyquist sine shifted by pi/4: sample peaks sit at 0.85 * sin(pi/4) (~-4.4 dBFS),
        // while the true inter-sample peak reaches 0.85 (~-1.4 dBTP, +3.0 dB higher).
        let mut sample_peak = 0.0_f32;
        for i in 0..frames {
            let phase = (std::f32::consts::FRAC_PI_2 * i as f32) + std::f32::consts::FRAC_PI_4;
            let s = phase.sin() * 0.85;
            sample_peak = sample_peak.max(s.abs());
            out.push(s);
            out.push(s);
        }
        let sample_peak_db = 20.0 * sample_peak.log10();
        let stats = measure_lufs(&out, sr);
        assert!(
            stats.true_peak_dbtp > sample_peak_db + 2.5,
            "expected true peak > sample_peak_db ({sample_peak_db}) + 2.5, got {}",
            stats.true_peak_dbtp
        );
    }

    #[test]
    fn master_hits_target_lufs_and_respects_ceiling() {
        let sr = 48_000;
        let raw = sine_stereo(sr, 2.0, 440.0, 0.05);
        let mastered = master_buffer_lufs(&raw, sr, -16.0, -1.0);
        let stats = measure_lufs(&mastered, sr);
        assert!(
            (stats.integrated_lufs - (-16.0)).abs() < 0.3,
            "mastered LUFS={}",
            stats.integrated_lufs
        );
        assert!(
            stats.true_peak_dbtp <= -1.0 + 0.01,
            "true peak={}",
            stats.true_peak_dbtp
        );
    }

    #[test]
    fn lookahead_ducker_attenuates_bed_during_guide_and_recovers() {
        let sr = 48_000;
        let mut bed = sine_stereo(sr, 2.0, 220.0, 0.5);
        let mut guide = vec![0.0_f32; bed.len()];
        // Voice burst between 0.5s and 1.1s.
        let v0 = (sr as f32 * 0.5) as usize;
        let v1 = (sr as f32 * 1.1) as usize;
        for i in v0..v1 {
            let s = (2.0 * std::f32::consts::PI * 300.0 * i as f32 / sr as f32).sin() * 0.4;
            guide[i * 2] = s;
            guide[i * 2 + 1] = s;
        }
        duck_by_lookahead(&mut bed, &guide, sr, &DuckConfig::default());
        let rms = |slice: &[f32]| -> f64 {
            let sum: f64 = slice.iter().map(|&v| (v as f64) * (v as f64)).sum();
            (sum / slice.len() as f64).sqrt()
        };
        let before = rms(&bed[0..(sr as usize * 2 / 5)]);
        let during = rms(&bed[(sr as usize * 2 * 7 / 10)..(sr as usize * 2)]);
        let after = rms(&bed[(sr as usize * 2 * 18 / 10)..]);
        assert!(during < before * 0.35, "before={before} during={during}");
        assert!(after > before * 0.85, "before={before} after={after}");
    }
}
