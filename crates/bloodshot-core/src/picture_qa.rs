//! Streaming WCAG 2.3.1 photosensitivity flash scanner, picture-health checks, and
//! 3-frame temporal flicker/pop detector ported from
//! `anomalyco/bloodshot` (`src/verify/picture/{flash_qa.blood,picture_qa.blood,flicker_qa.blood}`, MIT).

use serde::{Deserialize, Serialize};

const FLASH_BIT_GEN_UP: u8 = 1;
const FLASH_BIT_GEN_DN: u8 = 2;
const FLASH_BIT_RED_UP: u8 = 4;
const FLASH_BIT_RED_DN: u8 = 8;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct QaBounds {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlashKind {
    General,
    SaturatedRed,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlashScope {
    FullFrame,
    LocalWindow,
    SmallPatch,
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct FlashSpan {
    pub kind: FlashKind,
    pub scope: FlashScope,
    pub start_frame: u64,
    pub end_frame: u64,
    pub peak_flashes_per_s: u32,
    pub peak_area_frac: f32,
    pub bbox: QaBounds,
    pub warning: bool,
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct FrameSpan {
    pub start_frame: u64,
    pub end_frame: u64,
    pub frames: u64,
    pub metric: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PictureQaConfig {
    pub max_flashes_per_s: u32,
    pub general_delta_l: f32,
    pub general_dark_max: f32,
    pub red_ratio_min: f32,
    pub red_delta_min: f32,
    pub area_fraction: f32,
    pub small_patch_fraction: f32,
    pub fail_on_small_patch: bool,
    pub max_grid_w: u32,
    pub max_grid_h: u32,
    pub black_luma_max: f32,
    pub black_peak_luma_max: f32,
    pub max_black_head_frames: u64,
    pub max_black_tail_frames: u64,
    pub low_luma_max: f32,
    pub low_luma_peak_max: f32,
    pub min_low_luma_frames: u64,
    pub freeze_mad_max: f32,
    pub min_freeze_frames: u64,
    pub fail_on_black_edges: bool,
    pub fail_on_low_luma: bool,
    pub fail_on_frozen: bool,
}

impl Default for PictureQaConfig {
    fn default() -> Self {
        Self {
            max_flashes_per_s: 3,
            general_delta_l: 0.10,
            general_dark_max: 0.80,
            red_ratio_min: 0.80,
            red_delta_min: 20.0,
            area_fraction: 0.25,
            small_patch_fraction: 0.02,
            fail_on_small_patch: false,
            max_grid_w: 64,
            max_grid_h: 48,
            black_luma_max: 0.002,
            black_peak_luma_max: 0.02,
            max_black_head_frames: 15,
            max_black_tail_frames: 15,
            low_luma_max: 0.015,
            low_luma_peak_max: 0.10,
            min_low_luma_frames: 10,
            freeze_mad_max: 0.0005,
            min_freeze_frames: 30,
            fail_on_black_edges: false,
            fail_on_low_luma: false,
            fail_on_frozen: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PictureQaReport {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub frames: u64,
    pub window_w: u32,
    pub window_h: u32,
    pub peak_general_flashes_per_s: u32,
    pub peak_red_flashes_per_s: u32,
    pub flash_violations: u64,
    pub flash_warnings: u64,
    pub flash_spans: Vec<FlashSpan>,
    pub black_head_frames: u64,
    pub black_tail_frames: u64,
    pub black_head_warn: bool,
    pub black_tail_warn: bool,
    pub low_luma_spans: Vec<FrameSpan>,
    pub frozen_spans: Vec<FrameSpan>,
    pub warning_count: u64,
    pub passed: bool,
}

#[derive(Copy, Clone, Default)]
struct QaCellState {
    prev_r: f32,
    prev_g: f32,
    prev_b: f32,
    l_min: f32,
    l_max: f32,
    r_min: f32,
    r_max: f32,
    gen_up: u16,
    gen_dn: u16,
    red_up: u16,
    red_dn: u16,
    l_dir: i8,
    r_dir: i8,
    r_min_sat: bool,
    r_max_sat: bool,
}

pub struct PictureQaScanner {
    width: u32,
    height: u32,
    fps: f64,
    cfg: PictureQaConfig,
    gw: usize,
    gh: usize,
    gwin_w: usize,
    gwin_h: usize,
    win_frames: usize,
    lut: [f32; 256],
    frames: u64,
    cells: Vec<QaCellState>,
    ring: Vec<u8>,
    mask: Vec<u8>,
    integral: Vec<u32>,
    peak_gen_rate: u32,
    peak_red_rate: u32,
    flash_spans: Vec<FlashSpan>,
    in_black_head: bool,
    black_head_frames: u64,
    black_tail_frames: u64,
    low_run_len: u64,
    low_run_start: u64,
    low_run_sum: f64,
    low_luma_spans: Vec<FrameSpan>,
    freeze_run_len: u64,
    freeze_run_start: u64,
    freeze_run_max_mad: f32,
    frozen_spans: Vec<FrameSpan>,
}

fn build_wcag_srgb_lut() -> [f32; 256] {
    let mut lut = [0.0f32; 256];
    for i in 0..256 {
        let cs = i as f64 / 255.0;
        let lin = if cs <= 0.04045 {
            cs / 12.92
        } else {
            ((cs + 0.055) / 1.055).powf(2.4)
        };
        lut[i] = lin as f32;
    }
    lut
}

fn scaled_dim(dim: usize, num: usize, den: usize) -> usize {
    if dim == 0 {
        return 1;
    }
    ((dim * num + den / 2) / den).clamp(1, dim)
}

fn cell_box_to_px(x0: usize, y0: usize, x1: usize, y1: usize, gw: usize, gh: usize, w: u32, h: u32) -> QaBounds {
    let wu = w as usize;
    let hu = h as usize;
    let px0 = (x0 * wu) / gw;
    let py0 = (y0 * hu) / gh;
    let px1 = (((x1 + 1) * wu + gw - 1) / gw).min(wu);
    let py1 = (((y1 + 1) * hu + gh - 1) / gh).min(hu);
    QaBounds {
        x: px0 as u32,
        y: py0 as u32,
        w: px1.saturating_sub(px0).max(1) as u32,
        h: py1.saturating_sub(py0).max(1) as u32,
    }
}

fn step_luma_hyst(st: &mut QaCellState, lum: f32, dl: f32, dmax: f32) -> u8 {
    let next_dir: i8 = if st.l_dir == 0 {
        if lum < st.l_min {
            st.l_min = lum;
        }
        if lum > st.l_max {
            st.l_max = lum;
        }
        if lum - st.l_min >= dl && st.l_min < dmax {
            1
        } else if st.l_max - lum >= dl && lum < dmax {
            -1
        } else {
            0
        }
    } else if st.l_dir > 0 {
        if lum > st.l_max {
            st.l_max = lum;
            0
        } else if st.l_max - lum >= dl && lum < dmax {
            -1
        } else {
            0
        }
    } else if lum < st.l_min {
        st.l_min = lum;
        0
    } else if lum - st.l_min >= dl && st.l_min < dmax {
        1
    } else {
        0
    };
    if next_dir == 0 {
        return 0;
    }
    st.l_dir = next_dir;
    st.l_min = lum;
    st.l_max = lum;
    if next_dir > 0 { FLASH_BIT_GEN_UP } else { FLASH_BIT_GEN_DN }
}

fn step_red_hyst(st: &mut QaCellState, rv: f32, sat: bool, rmin_d: f32) -> u8 {
    let next_dir: i8 = if st.r_dir == 0 {
        if rv < st.r_min {
            st.r_min = rv;
            st.r_min_sat = sat;
        }
        if rv > st.r_max {
            st.r_max = rv;
            st.r_max_sat = sat;
        }
        if rv - st.r_min >= rmin_d && (sat || st.r_min_sat) {
            1
        } else if st.r_max - rv >= rmin_d && (sat || st.r_max_sat) {
            -1
        } else {
            0
        }
    } else if st.r_dir > 0 {
        if rv > st.r_max {
            st.r_max = rv;
            st.r_max_sat = sat;
            0
        } else if st.r_max - rv >= rmin_d && (sat || st.r_max_sat) {
            -1
        } else {
            0
        }
    } else if rv < st.r_min {
        st.r_min = rv;
        st.r_min_sat = sat;
        0
    } else if rv - st.r_min >= rmin_d && (sat || st.r_min_sat) {
        1
    } else {
        0
    };
    if next_dir == 0 {
        return 0;
    }
    st.r_dir = next_dir;
    st.r_min = rv;
    st.r_max = rv;
    st.r_min_sat = sat;
    st.r_max_sat = sat;
    if next_dir > 0 { FLASH_BIT_RED_UP } else { FLASH_BIT_RED_DN }
}

impl PictureQaScanner {
    pub fn new(width: u32, height: u32, fps: f64, cfg: PictureQaConfig) -> Self {
        let safe_fps = if fps.is_finite() && fps > 0.0 { fps } else { 60.0 };
        let gw = (width.max(1) as usize).min(cfg.max_grid_w.max(1) as usize);
        let gh = (height.max(1) as usize).min(cfg.max_grid_h.max(1) as usize);
        let cells = gw * gh;
        let gwin_w = scaled_dim(gw, 341, 1024);
        let gwin_h = scaled_dim(gh, 256, 768);
        let win_frames = (safe_fps.round() as usize).clamp(1, 480);
        Self {
            width,
            height,
            fps: safe_fps,
            cfg,
            gw,
            gh,
            gwin_w,
            gwin_h,
            win_frames,
            lut: build_wcag_srgb_lut(),
            frames: 0,
            cells: vec![QaCellState::default(); cells],
            ring: vec![0; cells * win_frames],
            mask: vec![0; cells],
            integral: vec![0; (gw + 1) * (gh + 1)],
            peak_gen_rate: 0,
            peak_red_rate: 0,
            flash_spans: Vec::new(),
            in_black_head: true,
            black_head_frames: 0,
            black_tail_frames: 0,
            low_run_len: 0,
            low_run_start: 0,
            low_run_sum: 0.0,
            low_luma_spans: Vec::new(),
            freeze_run_len: 0,
            freeze_run_start: 0,
            freeze_run_max_mad: 0.0,
            frozen_spans: Vec::new(),
        }
    }

    pub fn push_rgb(&mut self, rgb: &[u8]) {
        let wu = self.width as usize;
        let hu = self.height as usize;
        if wu == 0 || hu == 0 || rgb.len() != wu * hu * 3 {
            return;
        }
        let f = self.frames;
        let gw = self.gw;
        let gh = self.gh;
        let cells = gw * gh;
        let slot_base = (f as usize % self.win_frames) * cells;
        let is_first = f == 0;
        let mut luma_sum = 0.0f64;
        let mut max_luma = 0.0f32;
        let mut mad_sum = 0.0f64;

        for gy in 0..gh {
            let y0 = (gy * hu) / gh;
            let y1 = (((gy + 1) * hu) / gh).max(y0 + 1);
            let row = gy * gw;
            for gx in 0..gw {
                let x0 = (gx * wu) / gw;
                let x1 = (((gx + 1) * wu) / gw).max(x0 + 1);
                let mut sr_acc = 0.0f64;
                let mut sg_acc = 0.0f64;
                let mut sb_acc = 0.0f64;
                let cnt = (x1 - x0) * (y1 - y0);
                for py in y0..y1 {
                    let p_row = py * wu;
                    for px in x0..x1 {
                        let off = (p_row + px) * 3;
                        let rl = self.lut[rgb[off] as usize];
                        let gl = self.lut[rgb[off + 1] as usize];
                        let bl = self.lut[rgb[off + 2] as usize];
                        let pl = 0.2126 * rl + 0.7152 * gl + 0.0722 * bl;
                        if pl > max_luma {
                            max_luma = pl;
                        }
                        sr_acc += rl as f64;
                        sg_acc += gl as f64;
                        sb_acc += bl as f64;
                    }
                }
                let inv_c = 1.0 / cnt as f64;
                let r = (sr_acc * inv_c) as f32;
                let g = (sg_acc * inv_c) as f32;
                let b = (sb_acc * inv_c) as f32;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                luma_sum += lum as f64;
                let rgb_sum = r + g + b;
                let sat = rgb_sum > 0.0 && (r / rgb_sum) >= self.cfg.red_ratio_min;
                let rv = ((r - g - b) * 320.0).max(0.0);

                let c = row + gx;
                let st = &mut self.cells[c];
                let old_bits = self.ring[slot_base + c];
                if old_bits != 0 {
                    if old_bits & FLASH_BIT_GEN_UP != 0 {
                        st.gen_up = st.gen_up.saturating_sub(1);
                    }
                    if old_bits & FLASH_BIT_GEN_DN != 0 {
                        st.gen_dn = st.gen_dn.saturating_sub(1);
                    }
                    if old_bits & FLASH_BIT_RED_UP != 0 {
                        st.red_up = st.red_up.saturating_sub(1);
                    }
                    if old_bits & FLASH_BIT_RED_DN != 0 {
                        st.red_dn = st.red_dn.saturating_sub(1);
                    }
                }
                let bits = if is_first {
                    st.l_min = lum;
                    st.l_max = lum;
                    st.l_dir = 0;
                    st.r_min = rv;
                    st.r_max = rv;
                    st.r_min_sat = sat;
                    st.r_max_sat = sat;
                    st.r_dir = 0;
                    0
                } else {
                    mad_sum += ((r - st.prev_r).abs() + (g - st.prev_g).abs() + (b - st.prev_b).abs()) as f64 / 3.0;
                    let lb = step_luma_hyst(st, lum, self.cfg.general_delta_l, self.cfg.general_dark_max);
                    let rb = step_red_hyst(st, rv, sat, self.cfg.red_delta_min);
                    lb | rb
                };
                self.ring[slot_base + c] = bits;
                if bits & FLASH_BIT_GEN_UP != 0 {
                    st.gen_up += 1;
                }
                if bits & FLASH_BIT_GEN_DN != 0 {
                    st.gen_dn += 1;
                }
                if bits & FLASH_BIT_RED_UP != 0 {
                    st.red_up += 1;
                }
                if bits & FLASH_BIT_RED_DN != 0 {
                    st.red_dn += 1;
                }
                st.prev_r = r;
                st.prev_g = g;
                st.prev_b = b;
            }
        }

        if !is_first {
            self.eval_flash_channel(FlashKind::General, f);
            self.eval_flash_channel(FlashKind::SaturatedRed, f);
        }

        let mean_luma = (luma_sum / cells as f64) as f32;
        if mean_luma <= self.cfg.black_luma_max && max_luma <= self.cfg.black_peak_luma_max {
            if self.in_black_head {
                self.black_head_frames += 1;
            }
            self.black_tail_frames += 1;
        } else {
            self.in_black_head = false;
            self.black_tail_frames = 0;
        }

        if mean_luma <= self.cfg.low_luma_max && max_luma <= self.cfg.low_luma_peak_max {
            if self.low_run_len == 0 {
                self.low_run_start = f;
            }
            self.low_run_len += 1;
            self.low_run_sum += mean_luma as f64;
        } else {
            self.flush_low_luma();
        }

        if !is_first {
            let mad = (mad_sum / cells as f64) as f32;
            if mad <= self.cfg.freeze_mad_max {
                if self.freeze_run_len == 0 {
                    self.freeze_run_start = f - 1;
                    self.freeze_run_len = 2;
                    self.freeze_run_max_mad = mad;
                } else {
                    self.freeze_run_len += 1;
                    if mad > self.freeze_run_max_mad {
                        self.freeze_run_max_mad = mad;
                    }
                }
            } else {
                self.flush_freeze();
            }
        }
        self.frames = f + 1;
    }

    fn eval_flash_channel(&mut self, kind: FlashKind, frame: u64) {
        let gw = self.gw;
        let gh = self.gh;
        let cells = gw * gh;
        let limit = self.cfg.max_flashes_per_s;
        let is_red = kind == FlashKind::SaturatedRed;
        let mut total_viol = 0usize;
        let mut max_rate = 0u32;
        let (mut all_x0, mut all_y0, mut all_x1, mut all_y1) = (gw, gh, 0usize, 0usize);

        for gy in 0..gh {
            let row = gy * gw;
            for gx in 0..gw {
                let c = row + gx;
                let st = self.cells[c];
                let rate = if is_red {
                    st.red_up.min(st.red_dn) as u32
                } else {
                    st.gen_up.min(st.gen_dn) as u32
                };
                if rate > max_rate {
                    max_rate = rate;
                }
                if rate > limit {
                    self.mask[c] = 1;
                    total_viol += 1;
                    all_x0 = all_x0.min(gx);
                    all_y0 = all_y0.min(gy);
                    all_x1 = all_x1.max(gx);
                    all_y1 = all_y1.max(gy);
                } else {
                    self.mask[c] = 0;
                }
            }
        }
        if is_red {
            self.peak_red_rate = self.peak_red_rate.max(max_rate);
        } else {
            self.peak_gen_rate = self.peak_gen_rate.max(max_rate);
        }
        if total_viol == 0 {
            return;
        }

        let stride = gw + 1;
        for gy in 0..gh {
            let mut row_sum = 0u32;
            let m_row = gy * gw;
            let i_prev = gy * stride;
            let i_cur = (gy + 1) * stride;
            for gx in 0..gw {
                row_sum += self.mask[m_row + gx] as u32;
                self.integral[i_cur + gx + 1] = self.integral[i_prev + gx + 1] + row_sum;
            }
        }

        let ww = self.gwin_w;
        let wh = self.gwin_h;
        let (mut best_cnt, mut best_wx, mut best_wy) = (0u32, 0usize, 0usize);
        for wy in 0..=(gh - wh) {
            let r0 = wy * stride;
            let r1 = (wy + wh) * stride;
            for wx in 0..=(gw - ww) {
                let cnt = (self.integral[r1 + wx + ww] + self.integral[r0 + wx])
                    - (self.integral[r0 + wx + ww] + self.integral[r1 + wx]);
                if cnt > best_cnt {
                    best_cnt = cnt;
                    best_wx = wx;
                    best_wy = wy;
                }
            }
        }

        let full_frac = total_viol as f32 / cells as f32;
        let win_frac = best_cnt as f32 / (ww * wh) as f32;
        if full_frac >= self.cfg.area_fraction {
            let bbox = cell_box_to_px(all_x0, all_y0, all_x1, all_y1, gw, gh, self.width, self.height);
            self.record_flash_hit(kind, FlashScope::FullFrame, frame, max_rate, full_frac, bbox, false);
            return;
        }
        let (mut lx0, mut ly0, mut lx1, mut ly1) = (gw, gh, 0usize, 0usize);
        let mut local_rate = 0u32;
        for gy in best_wy..(best_wy + wh) {
            let row = gy * gw;
            for gx in best_wx..(best_wx + ww) {
                let c = row + gx;
                if self.mask[c] != 0 {
                    lx0 = lx0.min(gx);
                    ly0 = ly0.min(gy);
                    lx1 = lx1.max(gx);
                    ly1 = ly1.max(gy);
                    let st = self.cells[c];
                    let rate = if is_red {
                        st.red_up.min(st.red_dn) as u32
                    } else {
                        st.gen_up.min(st.gen_dn) as u32
                    };
                    local_rate = local_rate.max(rate);
                }
            }
        }
        let lbox = cell_box_to_px(lx0, ly0, lx1, ly1, gw, gh, self.width, self.height);
        if win_frac >= self.cfg.area_fraction {
            self.record_flash_hit(kind, FlashScope::LocalWindow, frame, local_rate, win_frac, lbox, false);
        } else if self.cfg.small_patch_fraction > 0.0 && win_frac >= self.cfg.small_patch_fraction {
            self.record_flash_hit(
                kind,
                FlashScope::SmallPatch,
                frame,
                local_rate,
                win_frac,
                lbox,
                !self.cfg.fail_on_small_patch,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_flash_hit(
        &mut self,
        kind: FlashKind,
        scope: FlashScope,
        frame: u64,
        rate: u32,
        area_frac: f32,
        bbox: QaBounds,
        warning: bool,
    ) {
        for prev in self.flash_spans.iter_mut().rev() {
            if prev.kind == kind && prev.scope == scope && prev.end_frame + 1 == frame {
                prev.end_frame = frame;
                prev.peak_flashes_per_s = prev.peak_flashes_per_s.max(rate);
                if area_frac > prev.peak_area_frac {
                    prev.peak_area_frac = area_frac;
                    prev.bbox = bbox;
                }
                return;
            }
            if prev.end_frame + 1 < frame {
                break;
            }
        }
        self.flash_spans.push(FlashSpan {
            kind,
            scope,
            start_frame: frame,
            end_frame: frame,
            peak_flashes_per_s: rate,
            peak_area_frac: area_frac,
            bbox,
            warning,
        });
    }

    fn flush_low_luma(&mut self) {
        if self.cfg.min_low_luma_frames > 0 && self.low_run_len >= self.cfg.min_low_luma_frames {
            self.low_luma_spans.push(FrameSpan {
                start_frame: self.low_run_start,
                end_frame: self.low_run_start + self.low_run_len - 1,
                frames: self.low_run_len,
                metric: (self.low_run_sum / self.low_run_len as f64) as f32,
            });
        }
        self.low_run_len = 0;
        self.low_run_sum = 0.0;
    }

    fn flush_freeze(&mut self) {
        if self.cfg.min_freeze_frames > 0 && self.freeze_run_len >= self.cfg.min_freeze_frames {
            self.frozen_spans.push(FrameSpan {
                start_frame: self.freeze_run_start,
                end_frame: self.freeze_run_start + self.freeze_run_len - 1,
                frames: self.freeze_run_len,
                metric: self.freeze_run_max_mad,
            });
        }
        self.freeze_run_len = 0;
        self.freeze_run_max_mad = 0.0;
    }

    pub fn finish(mut self) -> PictureQaReport {
        self.flush_low_luma();
        self.flush_freeze();
        let viols = self.flash_spans.iter().filter(|s| !s.warning).count() as u64;
        let fwarns = self.flash_spans.iter().filter(|s| s.warning).count() as u64;
        let bh_warn = self.cfg.max_black_head_frames > 0 && self.black_head_frames >= self.cfg.max_black_head_frames;
        let bt_warn = self.cfg.max_black_tail_frames > 0 && self.black_tail_frames >= self.cfg.max_black_tail_frames;
        let warns = fwarns + bh_warn as u64 + bt_warn as u64 + self.low_luma_spans.len() as u64 + self.frozen_spans.len() as u64;
        let health_fail = (self.cfg.fail_on_black_edges && (bh_warn || bt_warn))
            || (self.cfg.fail_on_low_luma && !self.low_luma_spans.is_empty())
            || (self.cfg.fail_on_frozen && !self.frozen_spans.is_empty());
        PictureQaReport {
            width: self.width,
            height: self.height,
            fps: self.fps,
            frames: self.frames,
            window_w: scaled_dim(self.width as usize, 341, 1024) as u32,
            window_h: scaled_dim(self.height as usize, 256, 768) as u32,
            peak_general_flashes_per_s: self.peak_gen_rate,
            peak_red_flashes_per_s: self.peak_red_rate,
            flash_violations: viols,
            flash_warnings: fwarns,
            flash_spans: self.flash_spans,
            black_head_frames: self.black_head_frames,
            black_tail_frames: self.black_tail_frames,
            black_head_warn: bh_warn,
            black_tail_warn: bt_warn,
            low_luma_spans: self.low_luma_spans,
            frozen_spans: self.frozen_spans,
            warning_count: warns,
            passed: viols == 0 && !health_fail,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PopEvent {
    pub frame: u64,
    pub max_ratio: f32,
    pub max_luma_delta: f32,
    pub bbox: QaBounds,
}

/// Streaming 3-frame temporal pop / single-frame flash detector (`flicker_qa.blood`).
pub struct FlickerScanner {
    width: usize,
    height: usize,
    gw: usize,
    gh: usize,
    prev: Vec<f32>,
    curr: Vec<f32>,
    count: u64,
    pops: Vec<PopEvent>,
}

impl FlickerScanner {
    pub fn new(width: u32, height: u32) -> Self {
        let gw = (width.max(1) as usize).min(32);
        let gh = (height.max(1) as usize).min(18);
        let cells = gw * gh * 3;
        Self {
            width: width as usize,
            height: height as usize,
            gw,
            gh,
            prev: vec![0.0; cells],
            curr: vec![0.0; cells],
            count: 0,
            pops: Vec::new(),
        }
    }

    pub fn push_rgb(&mut self, rgb: &[u8]) {
        if self.width == 0 || self.height == 0 || rgb.len() != self.width * self.height * 3 {
            return;
        }
        let mut next = vec![0.0f32; self.gw * self.gh * 3];
        for gy in 0..self.gh {
            let y0 = (gy * self.height) / self.gh;
            let y1 = (((gy + 1) * self.height) / self.gh).max(y0 + 1);
            for gx in 0..self.gw {
                let x0 = (gx * self.width) / self.gw;
                let x1 = (((gx + 1) * self.width) / self.gw).max(x0 + 1);
                let mut acc = [0.0f64; 3];
                for py in y0..y1 {
                    let row = py * self.width;
                    for px in x0..x1 {
                        let off = (row + px) * 3;
                        acc[0] += rgb[off] as f64;
                        acc[1] += rgb[off + 1] as f64;
                        acc[2] += rgb[off + 2] as f64;
                    }
                }
                let inv = 1.0 / (((x1 - x0) * (y1 - y0)) as f64 * 255.0);
                let ci = (gy * self.gw + gx) * 3;
                next[ci] = (acc[0] * inv) as f32;
                next[ci + 1] = (acc[1] * inv) as f32;
                next[ci + 2] = (acc[2] * inv) as f32;
            }
        }
        if self.count >= 2 && self.pops.len() < 100 {
            let mut worst_ratio = 0.0f32;
            let mut worst_ld = 0.0f32;
            let (mut wx, mut wy) = (0usize, 0usize);
            for gy in 0..self.gh {
                for gx in 0..self.gw {
                    let ci = (gy * self.gw + gx) * 3;
                    let py = 0.2126 * self.prev[ci] + 0.7152 * self.prev[ci + 1] + 0.0722 * self.prev[ci + 2];
                    let cy = 0.2126 * self.curr[ci] + 0.7152 * self.curr[ci + 1] + 0.0722 * self.curr[ci + 2];
                    let ny = 0.2126 * next[ci] + 0.7152 * next[ci + 1] + 0.0722 * next[ci + 2];
                    let ld = (cy - 0.5 * (py + ny)).abs();
                    let span = (ny - py).abs().max(0.01);
                    let ratio = ld / span;
                    if ratio >= 3.0 && ld >= 0.04 && ratio > worst_ratio {
                        worst_ratio = ratio;
                        worst_ld = ld;
                        wx = gx;
                        wy = gy;
                    }
                }
            }
            if worst_ratio > 0.0 {
                self.pops.push(PopEvent {
                    frame: self.count - 1,
                    max_ratio: worst_ratio,
                    max_luma_delta: worst_ld,
                    bbox: cell_box_to_px(wx, wy, wx, wy, self.gw, self.gh, self.width as u32, self.height as u32),
                });
            }
        }
        std::mem::swap(&mut self.prev, &mut self.curr);
        self.curr = next;
        self.count += 1;
    }

    pub fn finish(self) -> Vec<PopEvent> {
        self.pops
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 3) as usize);
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgb);
        }
        out
    }

    #[test]
    fn detects_general_and_red_flashes_and_passes_smooth_fade() {
        let (w, h, fps) = (64, 36, 30.0);
        // 5 Hz white/black strobe violates WCAG 2.3.1 (>3 flashes/s).
        let mut sc = PictureQaScanner::new(w, h, fps, PictureQaConfig::default());
        for f in 0..45 {
            let color = if (f / 3) % 2 == 0 { [255, 255, 255] } else { [0, 0, 0] };
            sc.push_rgb(&fill(w, h, color));
        }
        let rep = sc.finish();
        assert!(!rep.passed && rep.flash_violations > 0 && rep.peak_general_flashes_per_s >= 4, "{rep:?}");

        // 5 Hz saturated red flash.
        let mut red = PictureQaScanner::new(w, h, fps, PictureQaConfig::default());
        for f in 0..45 {
            let color = if (f / 3) % 2 == 0 { [255, 0, 0] } else { [20, 0, 0] };
            red.push_rgb(&fill(w, h, color));
        }
        let rrep = red.finish();
        assert!(!rrep.passed && rrep.peak_red_flashes_per_s >= 4, "{rrep:?}");

        // Smooth fade passes cleanly.
        let mut fade = PictureQaScanner::new(w, h, fps, PictureQaConfig::default());
        for f in 0..45 {
            let v = (f as f32 / 44.0 * 255.0) as u8;
            fade.push_rgb(&fill(w, h, [v, v, v]));
        }
        let frep = fade.finish();
        assert!(frep.passed && frep.flash_violations == 0, "{frep:?}");
    }

    #[test]
    fn flicker_scanner_catches_single_frame_pop() {
        let (w, h) = (32, 18);
        let mut fs = FlickerScanner::new(w, h);
        for f in 0..5 {
            let c = if f == 2 { [240, 240, 240] } else { [40, 40, 40] };
            fs.push_rgb(&fill(w, h, c));
        }
        let pops = fs.finish();
        assert_eq!(pops.len(), 1);
        assert_eq!(pops[0].frame, 2);
    }
}
