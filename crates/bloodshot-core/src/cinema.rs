//! Exact `f64` port of Bloodshot's Blender 5.2 OCIO `AgX Base Rec.1886` display transform,
//! subtractive CMY dye absorption, 35mm/Super16 photochemical print chemistry, and curated
//! film-stock presets from `anomalyco/bloodshot` (`src/shading/grade/` and
//! `src/mac/shaders/hdr_film.metal.inc`, MIT).

use std::fmt::Write;

const AGX_LOG2_FLOOR: f64 = 1.0e-10;
const AGX_LOG2_OFFSET: f64 = 12.473931188332412;
const AGX_LOG2_RANGE: f64 = 16.5;
const AGX_LOG2_PIVOT_NUM: f64 = 10.0;
const AGX_OCIO_LOG2_CLAMP: f64 = 10.0;
const AGX_OCIO_GAMMA: f64 = 2.4;
const AGX_OCIO_HUE_KEEP: f64 = 0.4;
const AGX_OCIO_GUARD_POWER: f64 = 0.08;
const CINEMA_SCENE_MAX: f64 = 65504.0;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FilmStock {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub log_contrast: f64,
    pub subtractive_sat: f64,
    pub print_warmth: f64,
    pub toe_lift: f64,
    pub toe_warmth: f64,
    pub exposure_ev: f64,
}

/// Curated Bloodshot CinemaGrade photochemical film-stock presets.
pub const FILM_STOCKS: &[FilmStock] = &[
    FilmStock {
        id: "kodak_5219",
        label: "Kodak 5219 · 35mm",
        description: "Balanced warm-ivory highlights, dense crimson dye response, gentle warm toe.",
        log_contrast: 1.07,
        subtractive_sat: 0.20,
        print_warmth: 0.10,
        toe_lift: 0.018,
        toe_warmth: 0.16,
        exposure_ev: 0.0,
    },
    FilmStock {
        id: "kodak_5247",
        label: "Kodak 5247 · 1980",
        description: "Vintage 1980s Eastman 35mm with warm olive-amber lifted shadows.",
        log_contrast: 1.04,
        subtractive_sat: 0.24,
        print_warmth: 0.18,
        toe_lift: 0.028,
        toe_warmth: 0.48,
        exposure_ev: 0.0,
    },
    FilmStock {
        id: "kodak_2383_warm",
        label: "Kodak 2383 · Warm",
        description: "Theatrical 2383 print: warm-gold highlights, subtle cool-teal deep toe.",
        log_contrast: 1.13,
        subtractive_sat: 0.30,
        print_warmth: 0.26,
        toe_lift: 0.015,
        toe_warmth: -0.36,
        exposure_ev: 0.0,
    },
    FilmStock {
        id: "kodak_2383_cool",
        label: "Kodak 2383 · Cool",
        description: "Crisp cool-slate 2383 print suited to overcast and studio scenes.",
        log_contrast: 1.11,
        subtractive_sat: 0.22,
        print_warmth: -0.26,
        toe_lift: 0.016,
        toe_warmth: -0.48,
        exposure_ev: 0.0,
    },
    FilmStock {
        id: "super16",
        label: "Super 16 · Indie",
        description: "Tactile indie stock with richer dye density and lifted warm shadows.",
        log_contrast: 1.05,
        subtractive_sat: 0.26,
        print_warmth: 0.08,
        toe_lift: 0.025,
        toe_warmth: 0.26,
        exposure_ev: 0.0,
    },
    FilmStock {
        id: "agx_digital",
        label: "AgX · Clean Digital",
        description: "Neutral OCIO AgX baseline for clean A/B comparison.",
        log_contrast: 1.0,
        subtractive_sat: 0.0,
        print_warmth: 0.0,
        toe_lift: 0.0,
        toe_warmth: 0.0,
        exposure_ev: 0.0,
    },
];

pub fn stock_by_id(id: &str) -> Option<&'static FilmStock> {
    FILM_STOCKS.iter().find(|s| s.id == id)
}

pub fn is_stock_id(id: &str) -> bool {
    stock_by_id(id).is_some()
}

pub fn stock_catalog() -> serde_json::Value {
    serde_json::json!(FILM_STOCKS
        .iter()
        .map(|s| serde_json::json!({
            "id": s.id,
            "label": s.label,
            "description": s.description,
            "log_contrast": s.log_contrast,
            "subtractive_sat": s.subtractive_sat,
            "print_warmth": s.print_warmth,
            "toe_lift": s.toe_lift,
            "toe_warmth": s.toe_warmth,
        }))
        .collect::<Vec<_>>())
}

#[derive(Copy, Clone)]
struct Mat3 {
    c0: [f64; 3],
    c1: [f64; 3],
    c2: [f64; 3],
}

#[inline]
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if !(x > lo) {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

#[inline]
fn clamp01(x: f64) -> f64 {
    clamp(x, 0.0, 1.0)
}

#[inline]
fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[inline]
fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = clamp01((x - e0) / (e1 - e0));
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mat3_mul(m: Mat3, x: [f64; 3]) -> [f64; 3] {
    [
        m.c0[0] * x[0] + m.c1[0] * x[1] + m.c2[0] * x[2],
        m.c0[1] * x[0] + m.c1[1] * x[1] + m.c2[1] * x[2],
        m.c0[2] * x[0] + m.c1[2] * x[1] + m.c2[2] * x[2],
    ]
}

#[inline]
pub fn srgb_to_linear(c: f64) -> f64 {
    let c = clamp01(c);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
pub fn linear_to_srgb(c: f64) -> f64 {
    let c = clamp01(c);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn max3(c: [f64; 3]) -> f64 {
    c[0].max(c[1]).max(c[2])
}

#[inline]
fn min3(c: [f64; 3]) -> f64 {
    c[0].min(c[1]).min(c[2])
}

#[inline]
fn agx_ocio_hue(c: [f64; 3]) -> f64 {
    let mx = max3(c);
    let mn = min3(c);
    let d = mx - mn;
    if d <= 0.0 {
        return 0.0;
    }
    let raw = if mx == c[0] {
        (c[1] - c[2]) / d
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    let h = raw / 6.0;
    if h < 0.0 { h + 1.0 } else { h }
}

#[inline]
fn agx_ocio_curve(x: f64) -> f64 {
    let xp = 0.6060606060606061;
    let yp = 0.4894370895738783;
    let s = if x < xp {
        -0.5656756066543746
    } else {
        0.7151982862790444
    };
    let t = clamp(2.4 * (x - xp) / s, 0.0, 1.0e12);
    s * (t / (1.0 + t * t.sqrt()).powf(2.0 / 3.0)) + yp
}

#[inline]
fn agx_ocio_ch(v: f64, slope: f64) -> f64 {
    let safe = v.max(AGX_LOG2_FLOOR);
    let l0 = (safe.log2() + AGX_LOG2_OFFSET) / AGX_LOG2_RANGE;
    let pivot = AGX_LOG2_PIVOT_NUM / AGX_LOG2_RANGE;
    let l = clamp(
        if slope != 1.0 {
            (l0 - pivot) * slope + pivot
        } else {
            l0
        },
        -AGX_OCIO_LOG2_CLAMP,
        AGX_OCIO_LOG2_CLAMP,
    );
    let s = agx_ocio_curve(l);
    if s > 0.0 { s.powf(AGX_OCIO_GAMMA) } else { 0.0 }
}

#[inline]
fn agx_ocio_lum(c: [f64; 3]) -> f64 {
    c[0] * 0.210351141 + c[1] * 0.649797770 + c[2] * 0.139851089
}

#[inline]
fn agx_ocio_tri(h6: f64, off: f64) -> f64 {
    let m = (h6 + off) - ((h6 + off) / 6.0).floor() * 6.0;
    clamp01((m - 3.0).abs() - 1.0)
}

const OCIO_INSET: Mat3 = Mat3 {
    c0: [0.544812996, 0.140415538, 0.088811903],
    c1: [0.373796137, 0.754143246, 0.178885106],
    c2: [0.081390866, 0.105441215, 0.732302991],
};

const OCIO_OUTSET: Mat3 = Mat3 {
    c0: [1.964894029, -0.299309079, -0.164356444],
    c1: [-0.856007909, 1.326391892, -0.238207402],
    c2: [-0.108886120, -0.027082813, 1.402563846],
};

const OCIO_INSET_INV: Mat3 = Mat3 {
    c0: [2.1144811711429803, -0.3704994881445313, -0.16593439867186965],
    c1: [-1.0274010399783795, 1.5529190617062902, -0.25474243824041853],
    c2: [-0.08708013007752073, -0.18241957237933917, 1.4206768364916116],
};

const OCIO_OUTSET_INV: Mat3 = Mat3 {
    c0: [0.5707726167897899, 0.1306172412286373, 0.08906842399645423],
    c1: [0.37762449229025985, 0.8429652275261693, 0.18741790350232665],
    c2: [0.05160289091995042, 0.0264175312451937, 0.7235136725012192],
};

/// Forward Blender 5.2 OCIO `AgX Base Rec.1886` -> display-linear Rec.709.
pub fn agx_ocio_forward(x: [f64; 3], slope: f64) -> [f64; 3] {
    let pos = [x[0].max(0.0), x[1].max(0.0), x[2].max(0.0)];
    let c = mat3_mul(OCIO_INSET, pos);
    let pre_h = agx_ocio_hue(c);
    let mut y = [
        agx_ocio_ch(c[0], slope),
        agx_ocio_ch(c[1], slope),
        agx_ocio_ch(c[2], slope),
    ];
    let mx = max3(y);
    let mn = min3(y);
    let d = mx - mn;
    if d > 1.0e-12 && mx > 0.0 {
        let mut post_h = agx_ocio_hue(y);
        let dh = post_h - pre_h;
        if dh > 0.5 {
            post_h -= 1.0;
        } else if dh < -0.5 {
            post_h += 1.0;
        }
        let hm = pre_h + AGX_OCIO_HUE_KEEP * (post_h - pre_h);
        let h6 = (hm - hm.floor()) * 6.0;
        y = [
            mn + agx_ocio_tri(h6, 0.0) * d,
            mn + agx_ocio_tri(h6, 4.0) * d,
            mn + agx_ocio_tri(h6, 2.0) * d,
        ];
    }
    y = mat3_mul(OCIO_OUTSET, y);
    let y_mn = min3(y);
    if y_mn < 0.0 {
        let mut yy = agx_ocio_lum(y);
        let a = if yy > 0.0 {
            clamp01(yy.powf(AGX_OCIO_GUARD_POWER))
        } else {
            0.0
        };
        yy = mix(2.0 * yy - y_mn, yy, a);
        let yo = [y[0] - y_mn, y[1] - y_mn, y[2] - y_mn];
        let mut yn = agx_ocio_lum(yo);
        let ao = if yn > 0.0 {
            clamp01(yn.powf(AGX_OCIO_GUARD_POWER))
        } else {
            0.0
        };
        yn = mix(2.0 * yn, yn, ao);
        let ratio = if yn > yy { yy / yn.max(1.0e-12) } else { 1.0 };
        y = [yo[0] * ratio, yo[1] * ratio, yo[2] * ratio];
    }
    [clamp01(y[0]), clamp01(y[1]), clamp01(y[2])]
}

#[inline]
fn invert_ocio_curve(y: f64) -> f64 {
    let xp = 0.6060606060606061;
    let yp = 0.4894370895738783;
    let s = if y < yp {
        -0.5656756066543746
    } else {
        0.7151982862790444
    };
    let u = (y - yp) / s;
    if !(u > 0.0) {
        return xp;
    }
    let u32 = u * u.sqrt();
    if u32 >= 1.0 - 1.0e-15 {
        return if y < yp {
            -AGX_OCIO_LOG2_CLAMP
        } else {
            AGX_OCIO_LOG2_CLAMP
        };
    }
    let t = u / (1.0 - u32).powf(2.0 / 3.0);
    xp + s * t / 2.4
}

fn invert_ocio_channel(y: f64, slope: f64) -> f64 {
    let pivot = AGX_LOG2_PIVOT_NUM / AGX_LOG2_RANGE;
    let s = if y > 0.0 {
        y.powf(1.0 / AGX_OCIO_GAMMA)
    } else {
        0.0
    };
    let l = clamp(invert_ocio_curve(s), -AGX_OCIO_LOG2_CLAMP, AGX_OCIO_LOG2_CLAMP);
    let l0 = if slope != 1.0 {
        (l - pivot) / slope + pivot
    } else {
        l
    };
    let raw_exp = l0 * AGX_LOG2_RANGE - AGX_LOG2_OFFSET;
    clamp(raw_exp, -100.0, 100.0).exp2()
}

/// Exact `f64` inverse of `agx_ocio_forward` for display-linear Rec.709 input.
pub fn agx_ocio_inverse(target: [f64; 3], slope: f64) -> [f64; 3] {
    let y = [clamp01(target[0]), clamp01(target[1]), clamp01(target[2])];
    if y[0] <= 0.0 && y[1] <= 0.0 && y[2] <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let sl = if slope.is_finite() {
        clamp(slope, 0.25, 4.0)
    } else {
        1.0
    };
    let yv = mat3_mul(OCIO_OUTSET_INV, y);
    let (mut i0, mut i1, mut i2) = (0usize, 1usize, 2usize);
    if yv[i0] > yv[i1] {
        std::mem::swap(&mut i0, &mut i1);
    }
    if yv[i1] > yv[i2] {
        std::mem::swap(&mut i1, &mut i2);
    }
    if yv[i0] > yv[i1] {
        std::mem::swap(&mut i0, &mut i1);
    }
    let y_mn = yv[i0];
    let y_md = yv[i1];
    let y_mx = yv[i2];
    let c_mn = invert_ocio_channel(y_mn, sl);
    let c_mx = invert_ocio_channel(y_mx, sl);
    let d = y_mx - y_mn;
    let c_md = if d > 1.0e-12 && y_mx > 0.0 && c_mx > c_mn {
        let target_frac = clamp01((y_md - y_mn) / d);
        let mut lo = c_mn;
        let mut hi = c_mx;
        let inv_cd = 1.0 / (c_mx - c_mn);
        let inv_yd = 1.0 / d;
        let pre_w = 1.0 - AGX_OCIO_HUE_KEEP;
        for _ in 0..56 {
            let mid = 0.5 * (lo + hi);
            let pre_f = (mid - c_mn) * inv_cd;
            let post_f = (agx_ocio_ch(mid, sl) - y_mn) * inv_yd;
            if pre_w * pre_f + AGX_OCIO_HUE_KEEP * post_f < target_frac {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    } else {
        invert_ocio_channel(y_md, sl)
    };
    let mut cv = [0.0; 3];
    cv[i0] = c_mn;
    cv[i1] = c_md;
    cv[i2] = c_mx;
    let raw = mat3_mul(OCIO_INSET_INV, cv);
    [raw[0].max(0.0), raw[1].max(0.0), raw[2].max(0.0)]
}

/// Subtractive CMY dye absorption in linear scene light before AgX (`hdr_film.metal.inc:cn_subtractive_dye`).
pub fn subtractive_dye(exposed: [f64; 3], amount: f64) -> [f64; 3] {
    if amount <= 0.0 {
        return exposed;
    }
    let ep = [exposed[0].max(0.0), exposed[1].max(0.0), exposed[2].max(0.0)];
    let mx = max3(ep);
    let mn = min3(ep);
    let chroma = if mx > 1.0e-5 { (mx - mn) / mx } else { 0.0 };
    let hi_keep = 1.0 / (1.0 + (mx - 1.5).max(0.0) * 0.25);
    let density = (1.0 - amount * chroma * chroma * hi_keep * 0.72).max(0.35);
    [exposed[0] * density, exposed[1] * density, exposed[2] * density]
}

/// Display-linear split-tone print chemistry (`hdr_film.metal.inc:cn_print_chemistry`).
pub fn print_chemistry(neg: [f64; 3], print_warmth: f64, toe_lift: f64, toe_warmth: f64) -> [f64; 3] {
    let mut c = neg;
    if print_warmth != 0.0 {
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let hw = smoothstep(0.02, 0.38, y) * (1.0 - 0.25 * smoothstep(0.82, 1.0, y));
        let gain = if print_warmth > 0.0 {
            [
                1.0 + 0.14 * print_warmth,
                1.0 + 0.03 * print_warmth,
                1.0 - 0.17 * print_warmth,
            ]
        } else {
            [
                1.0 + 0.14 * print_warmth,
                1.0 - 0.025 * print_warmth,
                1.0 - 0.13 * print_warmth,
            ]
        };
        c = [
            clamp01(c[0] * mix(1.0, gain[0], hw)),
            clamp01(c[1] * mix(1.0, gain[1], hw)),
            clamp01(c[2] * mix(1.0, gain[2], hw)),
        ];
    }
    if toe_lift > 0.0 {
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let lift_lin = srgb_to_linear(toe_lift);
        let toe = (-y * 16.0).exp();
        let tint = if toe_warmth >= 0.0 {
            [
                1.0 + 0.28 * toe_warmth,
                1.0 + 0.14 * toe_warmth,
                (1.0 - 0.42 * toe_warmth).max(0.25),
            ]
        } else {
            [
                (1.0 + 0.36 * toe_warmth).max(0.25),
                1.0 - 0.10 * toe_warmth,
                1.0 - 0.34 * toe_warmth,
            ]
        };
        c = [
            clamp01(c[0] * mix(1.0, tint[0], toe * 0.45) + tint[0] * lift_lin * toe),
            clamp01(c[1] * mix(1.0, tint[1], toe * 0.45) + tint[1] * lift_lin * toe),
            clamp01(c[2] * mix(1.0, tint[2], toe * 0.45) + tint[2] * lift_lin * toe),
        ];
    }
    c
}

/// Applies a Bloodshot film stock in display-referred sRGB `[0, 1]`.
/// Evaluates the exact AgX delta `agx_ocio_forward(dyed, log_contrast) - agx_ocio_forward(scene, 1.0)`
/// so in-gamut tones receive the exact Blender 5.2 OCIO AgX grade while saturated out-of-gamut
/// Rec.709 primaries (such as blue skies or LEDs in camera footage) keep their chromaticity cleanly
/// without clamping artifacts, followed by photochemical print chemistry.
pub fn apply_stock_srgb(stock: &FilmStock, srgb: [f64; 3]) -> [f64; 3] {
    let lin = [
        srgb_to_linear(srgb[0]),
        srgb_to_linear(srgb[1]),
        srgb_to_linear(srgb[2]),
    ];
    let graded = if stock.log_contrast == 1.0 && stock.subtractive_sat == 0.0 && stock.exposure_ev == 0.0 {
        lin
    } else {
        let base_scene = agx_ocio_inverse(lin, 1.0);
        let base_agx = agx_ocio_forward(base_scene, 1.0);
        let gain = stock.exposure_ev.exp2();
        let exposed = [
            clamp(base_scene[0] * gain, 0.0, CINEMA_SCENE_MAX),
            clamp(base_scene[1] * gain, 0.0, CINEMA_SCENE_MAX),
            clamp(base_scene[2] * gain, 0.0, CINEMA_SCENE_MAX),
        ];
        let dyed = subtractive_dye(exposed, stock.subtractive_sat);
        let stock_agx = agx_ocio_forward(dyed, stock.log_contrast);
        [
            clamp01(lin[0] + (stock_agx[0] - base_agx[0])),
            clamp01(lin[1] + (stock_agx[1] - base_agx[1])),
            clamp01(lin[2] + (stock_agx[2] - base_agx[2])),
        ]
    };
    let printed = print_chemistry(graded, stock.print_warmth, stock.toe_lift, stock.toe_warmth);
    [
        linear_to_srgb(printed[0]),
        linear_to_srgb(printed[1]),
        linear_to_srgb(printed[2]),
    ]
}

/// Generates an Adobe `.cube` 3D LUT string (`b` outer, `g` middle, `r` inner).
pub fn generate_stock_cube(stock: &FilmStock, size: usize) -> String {
    let size = size.clamp(2, 65);
    let denom = (size - 1) as f64;
    let mut out = String::with_capacity(size * size * size * 28 + 128);
    let _ = writeln!(
        out,
        "TITLE \"Bloodshot {}\"\nLUT_3D_SIZE {size}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1",
        stock.label
    );
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let rgb = apply_stock_srgb(stock, [r as f64 / denom, g as f64 / denom, b as f64 / denom]);
                let _ = writeln!(out, "{:.6} {:.6} {:.6}", rgb[0], rgb[1], rgb[2]);
            }
        }
    }
    out
}

/// Primary grade deltas matching a target shot's linear RGB statistics to a reference shot,
/// bounded to Producer's Color room ranges (`exposure` in `[-2, 2]`, `contrast`,
/// `temperature`, `tint` in `[-1, 1]`, `saturation` in `[-1, 2]`).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ColorMatchDelta {
    pub exposure: f64,
    pub contrast: f64,
    pub temperature: f64,
    pub tint: f64,
    pub saturation: f64,
}

/// Computes exposure, contrast, temperature, tint, and saturation deltas to bring a target
/// shot closer to a reference shot using display-to-linear sRGB statistics.
pub fn compute_color_match(
    ref_mean_srgb: [f32; 3],
    ref_std_luma: f32,
    target_mean_srgb: [f32; 3],
    target_std_luma: f32,
) -> ColorMatchDelta {
    let ref_lin = [
        srgb_to_linear(ref_mean_srgb[0] as f64),
        srgb_to_linear(ref_mean_srgb[1] as f64),
        srgb_to_linear(ref_mean_srgb[2] as f64),
    ];
    let tgt_lin = [
        srgb_to_linear(target_mean_srgb[0] as f64),
        srgb_to_linear(target_mean_srgb[1] as f64),
        srgb_to_linear(target_mean_srgb[2] as f64),
    ];
    let ref_y = (0.2126 * ref_lin[0] + 0.7152 * ref_lin[1] + 0.0722 * ref_lin[2]).max(1.0e-4);
    let tgt_y = (0.2126 * tgt_lin[0] + 0.7152 * tgt_lin[1] + 0.0722 * tgt_lin[2]).max(1.0e-4);

    // Map log2 exposure difference into Studio's `brightness = exposure * 0.15` scale.
    let exposure_stops = (ref_y / tgt_y).log2();
    let exposure = clamp(exposure_stops * 0.55, -2.0, 2.0);

    let contrast = if ref_std_luma.is_finite()
        && target_std_luma.is_finite()
        && ref_std_luma > 0.01
        && target_std_luma > 0.01
    {
        let ratio = (ref_std_luma as f64 / target_std_luma as f64).clamp(0.4, 2.2);
        clamp(ratio - 1.0, -1.0, 1.0)
    } else {
        0.0
    };

    // Match normalized R/B ratio to Studio temperature (`> 0` warms by lowering B, `< 0` cools by lowering R).
    let ref_rb = (ref_lin[0].max(1.0e-4) / ref_lin[2].max(1.0e-4)).ln();
    let tgt_rb = (tgt_lin[0].max(1.0e-4) / tgt_lin[2].max(1.0e-4)).ln();
    let temperature = clamp((ref_rb - tgt_rb) * 1.15, -1.0, 1.0);

    // Match normalized G/(R,B) ratio to Studio tint (`> 0` pushes magenta, `< 0` pushes green).
    let ref_gm = (ref_lin[1].max(1.0e-4) / ((ref_lin[0] + ref_lin[2]) * 0.5).max(1.0e-4)).ln();
    let tgt_gm = (tgt_lin[1].max(1.0e-4) / ((tgt_lin[0] + tgt_lin[2]) * 0.5).max(1.0e-4)).ln();
    let tint = clamp((tgt_gm - ref_gm) * 1.25, -1.0, 1.0);

    let chroma = |c: [f64; 3], y: f64| (max3(c) - min3(c)) / y.max(0.02);
    let ref_c = chroma(ref_lin, ref_y);
    let tgt_c = chroma(tgt_lin, tgt_y);
    let saturation = if tgt_c > 0.03 {
        clamp((ref_c / tgt_c) - 1.0, -1.0, 2.0) * 0.65
    } else {
        0.0
    };

    let round2 = |x: f64| (x * 100.0).round() / 100.0;
    ColorMatchDelta {
        exposure: round2(exposure),
        contrast: round2(contrast),
        temperature: round2(temperature),
        tint: round2(tint),
        saturation: round2(saturation),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cube::{CubeLut, Interpolation};

    #[test]
    fn agx_ocio_forward_inverse_roundtrip_is_accurate() {
        let scene_samples = [
            [0.0, 0.0, 0.0],
            [0.18, 0.18, 0.18],
            [0.8, 0.2, 0.1],
            [0.1, 0.55, 0.9],
            [0.65, 0.72, 0.15],
            [2.4, 1.1, 0.3],
        ];
        for scene in scene_samples {
            let lin = agx_ocio_forward(scene, 1.0);
            let inv = agx_ocio_inverse(lin, 1.0);
            let back = agx_ocio_forward(inv, 1.0);
            for c in 0..3 {
                assert!(
                    (lin[c] - back[c]).abs() < 1e-4,
                    "scene={scene:?} lin={lin:?} inv={inv:?} back={back:?}"
                );
            }
        }
        // Saturated display-referred Rec.709 blues outside AgX inset gamut must stay vivid
        // when graded through film stocks (no cyan-to-grey desaturation).
        let blue_5219 = apply_stock_srgb(stock_by_id("kodak_5219").unwrap(), [0.1, 0.55, 0.9]);
        assert!(
            blue_5219[0] < 0.25 && blue_5219[1] > 0.4 && blue_5219[2] > 0.75,
            "blue_5219={blue_5219:?}"
        );
    }

    #[test]
    fn film_stocks_generate_valid_cube_luts_and_preserve_white_and_neutral_ramp() {
        for stock in FILM_STOCKS {
            let cube = generate_stock_cube(stock, 17);
            let parsed = CubeLut::parse(&cube).expect("generated .cube must parse");
            assert_eq!(parsed.size(), 17);
            assert_eq!(parsed.rows().len(), 17 * 17 * 17);
            let black = parsed.sample([0.0, 0.0, 0.0], Interpolation::Trilinear);
            let white = parsed.sample([1.0, 1.0, 1.0], Interpolation::Trilinear);
            for c in 0..3 {
                assert!(black[c].is_finite() && (0.0..=1.0).contains(&black[c]));
                assert!(white[c].is_finite() && (0.85..=1.0).contains(&white[c]), "{}: white={white:?}", stock.id);
            }
            if stock.id == "agx_digital" {
                let mid = parsed.sample([0.5, 0.5, 0.5], Interpolation::Trilinear);
                for c in 0..3 {
                    assert!((mid[c] - 0.5).abs() < 1e-3, "agx_digital mid={mid:?}");
                }
            }
            if stock.toe_lift > 0.0 {
                assert!(black[0] > 0.005 || black[2] > 0.005, "{}: black={black:?}", stock.id);
            }
        }
        // Saturated red deepens with subtractive dye on kodak_5219 compared with agx_digital.
        let red_digital = apply_stock_srgb(stock_by_id("agx_digital").unwrap(), [0.85, 0.15, 0.15]);
        let red_5219 = apply_stock_srgb(stock_by_id("kodak_5219").unwrap(), [0.85, 0.15, 0.15]);
        assert!(red_5219[0] < red_digital[0] + 0.05 && red_5219[1] < red_digital[1]);
        // Warm print shifts red above blue; cool print shifts blue above red.
        let warm = apply_stock_srgb(stock_by_id("kodak_2383_warm").unwrap(), [0.5, 0.5, 0.5]);
        let cool = apply_stock_srgb(stock_by_id("kodak_2383_cool").unwrap(), [0.5, 0.5, 0.5]);
        assert!(warm[0] > warm[2], "warm={warm:?}");
        assert!(cool[2] > cool[0], "cool={cool:?}");
    }

    #[test]
    fn color_match_returns_zero_for_identical_and_bounded_deltas_for_shifted_shots() {
        let same = compute_color_match([0.45, 0.45, 0.45], 0.2, [0.45, 0.45, 0.45], 0.2);
        assert_eq!(same.exposure, 0.0);
        assert_eq!(same.contrast, 0.0);
        assert_eq!(same.temperature, 0.0);
        assert_eq!(same.tint, 0.0);
        assert_eq!(same.saturation, 0.0);

        let shifted = compute_color_match([0.65, 0.52, 0.40], 0.28, [0.25, 0.30, 0.38], 0.16);
        assert!(shifted.exposure > 0.2, "exposure={}", shifted.exposure);
        assert!(shifted.contrast > 0.1, "contrast={}", shifted.contrast);
        assert!(shifted.temperature > 0.2, "temperature={}", shifted.temperature);
        assert!((-2.0..=2.0).contains(&shifted.exposure));
        assert!((-1.0..=1.0).contains(&shifted.contrast));
        assert!((-1.0..=1.0).contains(&shifted.temperature));
        assert!((-1.0..=1.0).contains(&shifted.tint));
        assert!((-1.0..=2.0).contains(&shifted.saturation));
    }
}
