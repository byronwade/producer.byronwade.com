use crate::*;

pub fn encode_preview_jpeg(rgb: &[u8], width: u16, height: u16) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    encode_preview_jpeg_into(rgb, width, height, &mut out)?;
    Ok(out)
}

/// Quality used by every preview encoder: sharper for HD-class frames.
#[cfg(any(not(windows), test))]
fn preview_jpeg_quality(width: u16, height: u16) -> u8 {
    if width >= 1280 || height >= 720 {
        92
    } else {
        88
    }
}

/// `jpeg-encoder` with SIMD colour conversion and DCT, 4:2:0 subsampling. The output
/// capacity is retained between encodes; only the encoder thread ever calls this.
/// Windows uses WIC instead (measured ~2.5x faster at 1080p, see `bench_video_and_jpeg`);
/// this engine stays compiled there for tests and that comparison.
#[cfg(any(not(windows), test))]
pub(crate) fn encode_with_jpeg_encoder(
    pixels: &[u8],
    width: u16,
    height: u16,
    color: jpeg_encoder::ColorType,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    out.clear();
    let mut encoder = jpeg_encoder::Encoder::new(out, preview_jpeg_quality(width, height));
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    encoder
        .encode(pixels, width, height, color)
        .map_err(|e| e.to_string())
}

/// The output capacity is retained between encodes. JPEG's internal MCU storage
/// belongs solely to the encoder thread, never to the real-time OBS callback.
pub fn encode_preview_jpeg_into(
    rgb: &[u8],
    width: u16,
    height: u16,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if width == 0 || height == 0 || rgb.len() != usize::from(width) * usize::from(height) * 3 {
        return Err("Preview frame dimensions do not match its pixel buffer".into());
    }
    #[cfg(windows)]
    {
        crate::windows_jpeg::encode(rgb, width, height, false, false, out)
    }
    #[cfg(not(windows))]
    {
        encode_with_jpeg_encoder(rgb, width, height, jpeg_encoder::ColorType::Rgb, out)
    }
}

/// Direct BGR input keeps the live Windows pipeline free of a second color swizzle.
pub fn encode_preview_bgr_jpeg_into(
    bgr: &[u8],
    width: u16,
    height: u16,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if width == 0 || height == 0 || bgr.len() != usize::from(width) * usize::from(height) * 3 {
        return Err("Preview frame dimensions do not match its pixel buffer".into());
    }
    #[cfg(windows)]
    {
        crate::windows_jpeg::encode(bgr, width, height, true, false, out)
    }
    #[cfg(not(windows))]
    {
        encode_with_jpeg_encoder(bgr, width, height, jpeg_encoder::ColorType::Bgr, out)
    }
}

/// The picture on the user's own screen. Every pixel keeps its own color, so
/// colored text and thin lines have no soft edges.
pub fn encode_monitor_bgr_jpeg_into(
    bgr: &[u8],
    width: u16,
    height: u16,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if width == 0 || height == 0 || bgr.len() != usize::from(width) * usize::from(height) * 3 {
        return Err("Preview frame dimensions do not match its pixel buffer".into());
    }
    #[cfg(windows)]
    {
        crate::windows_jpeg::encode(bgr, width, height, true, true, out)
    }
    #[cfg(not(windows))]
    {
        out.clear();
        let mut encoder = jpeg_encoder::Encoder::new(out, 95);
        encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
        encoder
            .encode(bgr, width, height, jpeg_encoder::ColorType::Bgr)
            .map_err(|e| e.to_string())
    }
}

fn downsample_preview_scalar(bgr: &[u8], w: usize, small: &mut [std::mem::MaybeUninit<u8>]) {
    for (pair, dest) in bgr
        .chunks_exact(w * 6)
        .zip(small.chunks_exact_mut(w / 2 * 3))
    {
        let (a, b) = pair.split_at(w * 3);
        for ((upper, lower), out) in a
            .chunks_exact(6)
            .zip(b.chunks_exact(6))
            .zip(dest.chunks_exact_mut(3))
        {
            for n in 0..3 {
                out[n].write(
                    ((upper[n] as u16
                        + upper[3 + n] as u16
                        + lower[n] as u16
                        + lower[3 + n] as u16
                        + 2)
                        >> 2) as u8,
                );
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn downsample_preview_ssse3(bgr: &[u8], w: usize, small: &mut [std::mem::MaybeUninit<u8>]) {
    use std::arch::x86_64::*;
    let shuf_e0 = _mm_setr_epi8(0, 1, 2, 6, 7, 8, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1);
    let shuf_e1 = _mm_setr_epi8(-1, -1, -1, -1, -1, -1, 4, 5, 6, 10, 11, 12, -1, -1, -1, -1);
    let shuf_o0 = _mm_setr_epi8(3, 4, 5, 9, 10, 11, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1);
    let shuf_o1 = _mm_setr_epi8(-1, -1, -1, -1, -1, -1, 7, 8, 9, 13, 14, 15, -1, -1, -1, -1);
    let zero = _mm_setzero_si128();
    let two = _mm_set1_epi16(2);
    let dw = w / 2;
    for (pair, dest) in bgr.chunks_exact(w * 6).zip(small.chunks_exact_mut(dw * 3)) {
        let (a, b) = pair.split_at(w * 3);
        let ap = a.as_ptr();
        let bp = b.as_ptr();
        let dp = dest.as_mut_ptr().cast::<u8>();
        let mut px = 0;
        while px + 4 <= dw {
            let af = _mm_loadu_si128(ap.add(px * 6).cast());
            let al = _mm_loadu_si128(ap.add(px * 6 + 8).cast());
            let bf = _mm_loadu_si128(bp.add(px * 6).cast());
            let bl = _mm_loadu_si128(bp.add(px * 6 + 8).cast());

            let ae = _mm_or_si128(_mm_shuffle_epi8(af, shuf_e0), _mm_shuffle_epi8(al, shuf_e1));
            let ao = _mm_or_si128(_mm_shuffle_epi8(af, shuf_o0), _mm_shuffle_epi8(al, shuf_o1));
            let be = _mm_or_si128(_mm_shuffle_epi8(bf, shuf_e0), _mm_shuffle_epi8(bl, shuf_e1));
            let bo = _mm_or_si128(_mm_shuffle_epi8(bf, shuf_o0), _mm_shuffle_epi8(bl, shuf_o1));

            let sum_lo = _mm_add_epi16(
                _mm_add_epi16(_mm_unpacklo_epi8(ae, zero), _mm_unpacklo_epi8(ao, zero)),
                _mm_add_epi16(
                    _mm_add_epi16(_mm_unpacklo_epi8(be, zero), _mm_unpacklo_epi8(bo, zero)),
                    two,
                ),
            );
            let sum_hi = _mm_add_epi16(
                _mm_add_epi16(_mm_unpackhi_epi8(ae, zero), _mm_unpackhi_epi8(ao, zero)),
                _mm_add_epi16(
                    _mm_add_epi16(_mm_unpackhi_epi8(be, zero), _mm_unpackhi_epi8(bo, zero)),
                    two,
                ),
            );
            let packed = _mm_packus_epi16(_mm_srli_epi16::<2>(sum_lo), _mm_srli_epi16::<2>(sum_hi));
            _mm_storel_epi64(dp.add(px * 3).cast(), packed);
            std::ptr::write_unaligned(
                dp.add(px * 3 + 8).cast::<i32>(),
                _mm_cvtsi128_si32(_mm_srli_si128::<8>(packed)),
            );
            px += 4;
        }
        while px < dw {
            let u = &a[px * 6..px * 6 + 6];
            let l = &b[px * 6..px * 6 + 6];
            let o = &mut dest[px * 3..px * 3 + 3];
            for n in 0..3 {
                o[n].write(
                    ((u[n] as u16 + u[3 + n] as u16 + l[n] as u16 + l[3 + n] as u16 + 2) >> 2)
                        as u8,
                );
            }
            px += 1;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn downsample_preview_avx2(bgr: &[u8], w: usize, small: &mut [std::mem::MaybeUninit<u8>]) {
    use std::arch::x86_64::*;
    // Each 128-bit lane holds two output pixels' worth of source bytes (12 of 16), reordered
    // so the (even, odd) source samples of each channel are adjacent for `maddubs`.
    let pair_mask = |skip: i8| {
        _mm_setr_epi8(
            skip,
            skip + 3,
            skip + 1,
            skip + 4,
            skip + 2,
            skip + 5,
            skip + 6,
            skip + 9,
            skip + 7,
            skip + 10,
            skip + 8,
            skip + 11,
            -1,
            -1,
            -1,
            -1,
        )
    };
    let m_a = _mm256_broadcastsi128_si256(pair_mask(0));
    // Second vector's high lane starts four bytes into its 16-byte load (px 6 at byte 36).
    let m_b = _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(pair_mask(0)), pair_mask(4));
    let ones = _mm256_set1_epi8(1);
    let two = _mm256_set1_epi16(2);
    // Per-lane compaction of the 12 valid bytes of each 16-byte pack half, then lanes join.
    let compact = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, -1, -1, -1, -1,
    ));
    let join = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 7, 7);
    let dw = w / 2;
    for (pair, dest) in bgr.chunks_exact(w * 6).zip(small.chunks_exact_mut(dw * 3)) {
        let (a, b) = pair.split_at(w * 3);
        let ap = a.as_ptr();
        let bp = b.as_ptr();
        let dp = dest.as_mut_ptr().cast::<u8>();
        let mut px = 0;
        while px + 8 <= dw {
            // 8 output pixels = 48 source bytes per row; every load ends inside them.
            let ua = ap.add(px * 6);
            let la = bp.add(px * 6);
            // A: out px 0,1 | 4,5   B: out px 2,3 | 6,7
            let u_a = _mm256_inserti128_si256::<1>(
                _mm256_castsi128_si256(_mm_loadu_si128(ua.cast())),
                _mm_loadu_si128(ua.add(24).cast()),
            );
            let u_b = _mm256_inserti128_si256::<1>(
                _mm256_castsi128_si256(_mm_loadu_si128(ua.add(12).cast())),
                _mm_loadu_si128(ua.add(32).cast()),
            );
            let l_a = _mm256_inserti128_si256::<1>(
                _mm256_castsi128_si256(_mm_loadu_si128(la.cast())),
                _mm_loadu_si128(la.add(24).cast()),
            );
            let l_b = _mm256_inserti128_si256::<1>(
                _mm256_castsi128_si256(_mm_loadu_si128(la.add(12).cast())),
                _mm_loadu_si128(la.add(32).cast()),
            );
            // (even + odd) per channel for the upper and the lower row, exact u16 sums.
            let sum_a = _mm256_add_epi16(
                _mm256_maddubs_epi16(_mm256_shuffle_epi8(u_a, m_a), ones),
                _mm256_maddubs_epi16(_mm256_shuffle_epi8(l_a, m_a), ones),
            );
            let sum_b = _mm256_add_epi16(
                _mm256_maddubs_epi16(_mm256_shuffle_epi8(u_b, m_b), ones),
                _mm256_maddubs_epi16(_mm256_shuffle_epi8(l_b, m_b), ones),
            );
            let avg_a = _mm256_srli_epi16::<2>(_mm256_add_epi16(sum_a, two));
            let avg_b = _mm256_srli_epi16::<2>(_mm256_add_epi16(sum_b, two));
            let packed = _mm256_packus_epi16(avg_a, avg_b);
            let out = _mm256_permutevar8x32_epi32(_mm256_shuffle_epi8(packed, compact), join);
            let q = dp.add(px * 3);
            _mm_storeu_si128(q.cast(), _mm256_castsi256_si128(out));
            _mm_storel_epi64(q.add(16).cast(), _mm256_extracti128_si256::<1>(out));
            px += 8;
        }
        while px < dw {
            let u = &a[px * 6..px * 6 + 6];
            let l = &b[px * 6..px * 6 + 6];
            let o = &mut dest[px * 3..px * 3 + 3];
            for n in 0..3 {
                o[n].write(
                    ((u[n] as u16 + u[3 + n] as u16 + l[n] as u16 + l[3 + n] as u16 + 2) >> 2)
                        as u8,
                );
            }
            px += 1;
        }
    }
}

/// Compact monitor for a remote collaborator. This runs on the encoder thread
/// only on request. Both dimensions divide evenly because OBS uses even frames.
pub fn downsample_preview(bgr: &[u8], w: usize, h: usize, small: &mut Vec<u8>) -> bool {
    if w < 2
        || h < 2
        || !w.is_multiple_of(2)
        || !h.is_multiple_of(2)
        || w.checked_mul(h).and_then(|n| n.checked_mul(3)) != Some(bgr.len())
    {
        return false;
    }
    let out_len = (w / 2) * (h / 2) * 3;
    small.clear();
    small.reserve(out_len);
    let dst = &mut small.spare_capacity_mut()[..out_len];
    #[cfg(target_arch = "x86_64")]
    unsafe {
        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("ssse3") {
            downsample_preview_avx2(bgr, w, dst);
            // SAFETY: `downsample_preview_avx2` initializes all `out_len` bytes of `dst`.
            small.set_len(out_len);
            return true;
        }
        if std::is_x86_feature_detected!("ssse3") {
            downsample_preview_ssse3(bgr, w, dst);
            // SAFETY: `downsample_preview_ssse3` initializes all `out_len` bytes of `dst`.
            small.set_len(out_len);
            return true;
        }
    }
    downsample_preview_scalar(bgr, w, dst);
    // SAFETY: `downsample_preview_scalar` initializes all `out_len` bytes of `dst`.
    unsafe {
        small.set_len(out_len);
    }
    true
}

fn valid(f: &video_data, format: video_format, w: usize, h: usize) -> bool {
    if f.data[0].is_null() || w == 0 || h == 0 || w > 16384 || h > 16384 {
        return false;
    }
    let stride = f.linesize[0] as usize;
    match format {
        VIDEO_FORMAT_BGRA | VIDEO_FORMAT_RGBA => stride >= w * 4,
        VIDEO_FORMAT_YUY2 | VIDEO_FORMAT_UYVY => w.is_multiple_of(2) && stride >= w * 2,
        VIDEO_FORMAT_NV12 | VIDEO_FORMAT_I420 => {
            let nv = format == VIDEO_FORMAT_NV12;
            w.is_multiple_of(2)
                && h.is_multiple_of(2)
                && stride >= w
                && !f.data[1].is_null()
                && f.linesize[1] as usize >= if nv { w } else { w / 2 }
                && (nv || (!f.data[2].is_null() && f.linesize[2] as usize >= w / 2))
        }
        _ => false,
    }
}

unsafe fn pixel(f: &video_data, format: video_format, x: usize, y: usize) -> [u8; 3] {
    let row = f.data[0].add(y * f.linesize[0] as usize);
    if format == VIDEO_FORMAT_BGRA || format == VIDEO_FORMAT_RGBA {
        let p = row.add(x * 4);
        return if format == VIDEO_FORMAT_BGRA {
            [*p.add(2), *p.add(1), *p]
        } else {
            [*p, *p.add(1), *p.add(2)]
        };
    }
    let (l, u, v) = if format == VIDEO_FORMAT_NV12 || format == VIDEO_FORMAT_I420 {
        let nv = format == VIDEO_FORMAT_NV12;
        let uv = f.data[1].add(y / 2 * f.linesize[1] as usize + if nv { x / 2 * 2 } else { x / 2 });
        (
            *row.add(x),
            *uv,
            if nv {
                *uv.add(1)
            } else {
                *f.data[2].add(y / 2 * f.linesize[2] as usize + x / 2)
            },
        )
    } else {
        let p = row.add(x / 2 * 4);
        if format == VIDEO_FORMAT_YUY2 {
            (*p.add(x % 2 * 2), *p.add(1), *p.add(3))
        } else {
            (*p.add(1 + x % 2 * 2), *p, *p.add(2))
        }
    };
    // Limited-range BT.709, integer arithmetic avoids three floating point rounds.
    let l = (l as i32 - 16).max(0) * 298;
    let u = u as i32 - 128;
    let v = v as i32 - 128;
    [
        ((l + 459 * v + 128) >> 8).clamp(0, 255) as u8,
        ((l - 55 * u - 136 * v + 128) >> 8).clamp(0, 255) as u8,
        ((l + 541 * u + 128) >> 8).clamp(0, 255) as u8,
    ]
}

#[inline]
fn yuv_to_color<const BGR: bool>(l: u8, u: u8, v: u8) -> [u8; 3] {
    // Limited-range BT.709, integer arithmetic avoids three floating point rounds.
    let l = (l as i32 - 16).max(0) * 298;
    let u = u as i32 - 128;
    let v = v as i32 - 128;
    let r = ((l + 459 * v + 128) >> 8).clamp(0, 255) as u8;
    let g = ((l - 55 * u - 136 * v + 128) >> 8).clamp(0, 255) as u8;
    let b = ((l + 541 * u + 128) >> 8).clamp(0, 255) as u8;
    if BGR {
        [b, g, r]
    } else {
        [r, g, b]
    }
}

// Exact 16-bit BT.709 decomposition:
//   298 = 256 + 42, 459 = 512 - 53, -136 = -256 + 120, 541 = 512 + 29.
// Factoring multiples of 256 out of floor(X / 256) keeps every intermediate
// signed product and sum strictly within i16 [-22217, +32446] and matches
// `pixel()` bit-for-bit across all 256^3 (Y, U, V) combinations.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
#[inline]
unsafe fn yuv8_to_rgb24_ssse3<const BGR: bool>(
    y_raw: std::arch::x86_64::__m128i,
    u_raw: std::arch::x86_64::__m128i,
    v_raw: std::arch::x86_64::__m128i,
    dest: *mut u8,
) {
    use std::arch::x86_64::*;
    let y16 = _mm_max_epi16(_mm_sub_epi16(y_raw, _mm_set1_epi16(16)), _mm_setzero_si128());
    let u16 = _mm_sub_epi16(u_raw, _mm_set1_epi16(128));
    let v16 = _mm_sub_epi16(v_raw, _mm_set1_epi16(128));

    let y42_128 = _mm_add_epi16(_mm_mullo_epi16(y16, _mm_set1_epi16(42)), _mm_set1_epi16(128));
    let r = _mm_add_epi16(
        _mm_add_epi16(y16, _mm_slli_epi16::<1>(v16)),
        _mm_srai_epi16::<8>(_mm_sub_epi16(y42_128, _mm_mullo_epi16(v16, _mm_set1_epi16(53)))),
    );
    let g = _mm_add_epi16(
        _mm_sub_epi16(y16, v16),
        _mm_srai_epi16::<8>(_mm_add_epi16(
            _mm_sub_epi16(y42_128, _mm_mullo_epi16(u16, _mm_set1_epi16(55))),
            _mm_mullo_epi16(v16, _mm_set1_epi16(120)),
        )),
    );
    let b = _mm_add_epi16(
        _mm_add_epi16(y16, _mm_slli_epi16::<1>(u16)),
        _mm_srai_epi16::<8>(_mm_add_epi16(y42_128, _mm_mullo_epi16(u16, _mm_set1_epi16(29)))),
    );

    let (c0, c1, c2) = if BGR { (b, g, r) } else { (r, g, b) };
    let c01 = _mm_packus_epi16(c0, c1);
    let c22 = _mm_packus_epi16(c2, c2);
    let first16 = _mm_or_si128(
        _mm_shuffle_epi8(
            c01,
            _mm_setr_epi8(0, 8, -1, 1, 9, -1, 2, 10, -1, 3, 11, -1, 4, 12, -1, 5),
        ),
        _mm_shuffle_epi8(
            c22,
            _mm_setr_epi8(-1, -1, 0, -1, -1, 1, -1, -1, 2, -1, -1, 3, -1, -1, 4, -1),
        ),
    );
    let rem8 = _mm_or_si128(
        _mm_shuffle_epi8(
            c01,
            _mm_setr_epi8(13, -1, 6, 14, -1, 7, 15, -1, -1, -1, -1, -1, -1, -1, -1, -1),
        ),
        _mm_shuffle_epi8(
            c22,
            _mm_setr_epi8(-1, 5, -1, -1, 6, -1, -1, 7, -1, -1, -1, -1, -1, -1, -1, -1),
        ),
    );
    _mm_storeu_si128(dest.cast(), first16);
    _mm_storel_epi64(dest.add(16).cast(), rem8);
}

/// Byte-shuffle masks that interleave three 16-bit colour planes into packed 24-bit pixels.
/// Built once per frame so the per-block kernels never rebuild them.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
struct Rgb24Shuf {
    a01: std::arch::x86_64::__m256i,
    a2: std::arch::x86_64::__m256i,
    b01: std::arch::x86_64::__m256i,
    b2: std::arch::x86_64::__m256i,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
#[inline]
unsafe fn rgb24_shuf() -> Rgb24Shuf {
    use std::arch::x86_64::*;
    Rgb24Shuf {
        a01: _mm256_broadcastsi128_si256(_mm_setr_epi8(
            0, 8, -1, 1, 9, -1, 2, 10, -1, 3, 11, -1, 4, 12, -1, 5,
        )),
        a2: _mm256_broadcastsi128_si256(_mm_setr_epi8(
            -1, -1, 0, -1, -1, 1, -1, -1, 2, -1, -1, 3, -1, -1, 4, -1,
        )),
        b01: _mm256_broadcastsi128_si256(_mm_setr_epi8(
            13, -1, 6, 14, -1, 7, 15, -1, -1, -1, -1, -1, -1, -1, -1, -1,
        )),
        b2: _mm256_broadcastsi128_si256(_mm_setr_epi8(
            -1, 5, -1, -1, 6, -1, -1, 7, -1, -1, -1, -1, -1, -1, -1, -1,
        )),
    }
}

/// Chroma-only terms of the exact 16-bit decomposition. They depend on U and V alone,
/// so rows that share a chroma sample (NV12 row pairs) compute them once.
#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
struct Chroma16 {
    r_v: std::arch::x86_64::__m256i,
    r_frac: std::arch::x86_64::__m256i,
    g_v: std::arch::x86_64::__m256i,
    g_uv: std::arch::x86_64::__m256i,
    b_u: std::arch::x86_64::__m256i,
    b_frac: std::arch::x86_64::__m256i,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
#[inline]
unsafe fn chroma16_avx2(
    u_raw: std::arch::x86_64::__m256i,
    v_raw: std::arch::x86_64::__m256i,
) -> Chroma16 {
    use std::arch::x86_64::*;
    let u16 = _mm256_sub_epi16(u_raw, _mm256_set1_epi16(128));
    let v16 = _mm256_sub_epi16(v_raw, _mm256_set1_epi16(128));
    Chroma16 {
        r_v: _mm256_slli_epi16::<1>(v16),
        r_frac: _mm256_mullo_epi16(v16, _mm256_set1_epi16(53)),
        g_v: v16,
        g_uv: _mm256_sub_epi16(
            _mm256_mullo_epi16(v16, _mm256_set1_epi16(120)),
            _mm256_mullo_epi16(u16, _mm256_set1_epi16(55)),
        ),
        b_u: _mm256_slli_epi16::<1>(u16),
        b_frac: _mm256_mullo_epi16(u16, _mm256_set1_epi16(29)),
    }
}

// Exact 16-bit BT.709 decomposition:
//   298 = 256 + 42, 459 = 512 - 53, -136 = -256 + 120, 541 = 512 + 29.
// Factoring multiples of 256 out of floor(X / 256) keeps every intermediate
// signed product and sum strictly within i16 [-22217, +32446] and matches
// `pixel()` bit-for-bit across all 256^3 (Y, U, V) combinations.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
#[inline]
unsafe fn yuv16_with_chroma_to_rgb24_avx2<const BGR: bool>(
    y_raw: std::arch::x86_64::__m256i,
    c: &Chroma16,
    shuf: &Rgb24Shuf,
    dest: *mut u8,
) {
    use std::arch::x86_64::*;
    let y16 = _mm256_max_epi16(
        _mm256_sub_epi16(y_raw, _mm256_set1_epi16(16)),
        _mm256_setzero_si256(),
    );
    let y42_128 = _mm256_add_epi16(
        _mm256_mullo_epi16(y16, _mm256_set1_epi16(42)),
        _mm256_set1_epi16(128),
    );
    let r = _mm256_add_epi16(
        _mm256_add_epi16(y16, c.r_v),
        _mm256_srai_epi16::<8>(_mm256_sub_epi16(y42_128, c.r_frac)),
    );
    let g = _mm256_add_epi16(
        _mm256_sub_epi16(y16, c.g_v),
        _mm256_srai_epi16::<8>(_mm256_add_epi16(y42_128, c.g_uv)),
    );
    let b = _mm256_add_epi16(
        _mm256_add_epi16(y16, c.b_u),
        _mm256_srai_epi16::<8>(_mm256_add_epi16(y42_128, c.b_frac)),
    );

    let (c0, c1, c2) = if BGR { (b, g, r) } else { (r, g, b) };
    let c01 = _mm256_packus_epi16(c0, c1);
    let c22 = _mm256_packus_epi16(c2, c2);
    let first16 = _mm256_or_si256(
        _mm256_shuffle_epi8(c01, shuf.a01),
        _mm256_shuffle_epi8(c22, shuf.a2),
    );
    let rem8 = _mm256_or_si256(
        _mm256_shuffle_epi8(c01, shuf.b01),
        _mm256_shuffle_epi8(c22, shuf.b2),
    );
    _mm_storeu_si128(dest.cast(), _mm256_castsi256_si128(first16));
    _mm_storel_epi64(dest.add(16).cast(), _mm256_castsi256_si128(rem8));
    _mm_storeu_si128(dest.add(24).cast(), _mm256_extracti128_si256::<1>(first16));
    _mm_storel_epi64(dest.add(40).cast(), _mm256_extracti128_si256::<1>(rem8));
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
#[inline]
unsafe fn yuv16_to_rgb24_avx2<const BGR: bool>(
    y_raw: std::arch::x86_64::__m256i,
    u_raw: std::arch::x86_64::__m256i,
    v_raw: std::arch::x86_64::__m256i,
    shuf: &Rgb24Shuf,
    dest: *mut u8,
) {
    let c = chroma16_avx2(u_raw, v_raw);
    yuv16_with_chroma_to_rgb24_avx2::<BGR>(y_raw, &c, shuf, dest);
}

// Eight independent NV12 samples per vector on SSSE3 hosts. Exact two-pixel preview stride
// avoids resampling, per-pixel branches and integer divides on the video thread.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn nv12_half<const BGR: bool>(f: &video_data, dw: usize, dh: usize, out: &mut [u8]) {
    use std::arch::x86_64::*;
    let mask_lo = _mm_set1_epi16(0x00FF);
    let stride0 = f.linesize[0] as usize;
    let stride1 = f.linesize[1] as usize;
    for y in 0..dh {
        let row = f.data[0].add(y * 2 * stride0);
        let uv = f.data[1].add(y * stride1);
        let mut x = 0;
        while x + 8 <= dw {
            let ys = _mm_loadu_si128(row.add(x * 2).cast());
            let uvs = _mm_loadu_si128(uv.add(x * 2).cast());
            let y_raw = _mm_and_si128(ys, mask_lo);
            let u_raw = _mm_and_si128(uvs, mask_lo);
            let v_raw = _mm_srli_epi16::<8>(uvs);
            yuv8_to_rgb24_ssse3::<BGR>(y_raw, u_raw, v_raw, out.as_mut_ptr().add((y * dw + x) * 3));
            x += 8;
        }
        while x < dw {
            let i = (y * dw + x) * 3;
            let l = *row.add(x * 2);
            let u = *uv.add(x * 2);
            let v = *uv.add(x * 2 + 1);
            out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(l, u, v));
            x += 1;
        }
    }
}

// Sixteen pixels per vector on AVX2 hosts using 16-bit integer SIMD (_mm256_mullo_epi16).
// Stores exact 48-byte blocks (or 24-byte SSSE3 tail), including on the last output row.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn nv12_half_avx2<const BGR: bool>(f: &video_data, dw: usize, dh: usize, out: &mut [u8]) {
    use std::arch::x86_64::*;
    let shuf = rgb24_shuf();
    let mask_lo256 = _mm256_set1_epi16(0x00FF);
    let mask_lo128 = _mm_set1_epi16(0x00FF);
    let stride0 = f.linesize[0] as usize;
    let stride1 = f.linesize[1] as usize;
    for y in 0..dh {
        let row = f.data[0].add(y * 2 * stride0);
        let uv = f.data[1].add(y * stride1);
        let mut x = 0;
        while x + 16 <= dw {
            let ys = _mm256_loadu_si256(row.add(x * 2).cast());
            let uvs = _mm256_loadu_si256(uv.add(x * 2).cast());
            let y_raw = _mm256_and_si256(ys, mask_lo256);
            let u_raw = _mm256_and_si256(uvs, mask_lo256);
            let v_raw = _mm256_srli_epi16::<8>(uvs);
            yuv16_to_rgb24_avx2::<BGR>(y_raw, u_raw, v_raw, &shuf, out.as_mut_ptr().add((y * dw + x) * 3));
            x += 16;
        }
        if x + 8 <= dw {
            let ys = _mm_loadu_si128(row.add(x * 2).cast());
            let uvs = _mm_loadu_si128(uv.add(x * 2).cast());
            let y_raw = _mm_and_si128(ys, mask_lo128);
            let u_raw = _mm_and_si128(uvs, mask_lo128);
            let v_raw = _mm_srli_epi16::<8>(uvs);
            yuv8_to_rgb24_ssse3::<BGR>(y_raw, u_raw, v_raw, out.as_mut_ptr().add((y * dw + x) * 3));
            x += 8;
        }
        while x < dw {
            let i = (y * dw + x) * 3;
            let l = *row.add(x * 2);
            let u = *uv.add(x * 2);
            let v = *uv.add(x * 2 + 1);
            out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(l, u, v));
            x += 1;
        }
    }
}

// 1:1 NV12 full-resolution conversion (SSSE3: 8 px/iter, AVX2: 16 px/iter).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn nv12_full<const BGR: bool>(f: &video_data, w: usize, h: usize, out: &mut [u8]) {
    use std::arch::x86_64::*;
    let zero = _mm_setzero_si128();
    let u_shuf = _mm_setr_epi8(0, -1, 0, -1, 2, -1, 2, -1, 4, -1, 4, -1, 6, -1, 6, -1);
    let v_shuf = _mm_setr_epi8(1, -1, 1, -1, 3, -1, 3, -1, 5, -1, 5, -1, 7, -1, 7, -1);
    let stride0 = f.linesize[0] as usize;
    let stride1 = f.linesize[1] as usize;
    for y in 0..h {
        let row = f.data[0].add(y * stride0);
        let uv = f.data[1].add((y / 2) * stride1);
        let mut x = 0;
        while x + 8 <= w {
            let ys = _mm_loadl_epi64(row.add(x).cast());
            let uvs = _mm_loadl_epi64(uv.add(x).cast());
            let y_raw = _mm_unpacklo_epi8(ys, zero);
            let u_raw = _mm_shuffle_epi8(uvs, u_shuf);
            let v_raw = _mm_shuffle_epi8(uvs, v_shuf);
            yuv8_to_rgb24_ssse3::<BGR>(y_raw, u_raw, v_raw, out.as_mut_ptr().add((y * w + x) * 3));
            x += 8;
        }
        while x < w {
            let i = (y * w + x) * 3;
            let uvp = uv.add((x / 2) * 2);
            out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(*row.add(x), *uvp, *uvp.add(1)));
            x += 1;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn nv12_full_avx2<const BGR: bool>(f: &video_data, w: usize, h: usize, out: &mut [u8]) {
    use std::arch::x86_64::*;
    // `valid()` guarantees an even height, so every chroma row serves exactly two luma rows.
    debug_assert!(h.is_multiple_of(2));
    let u_shuf16 = _mm_setr_epi8(0, 0, 2, 2, 4, 4, 6, 6, 8, 8, 10, 10, 12, 12, 14, 14);
    let v_shuf16 = _mm_setr_epi8(1, 1, 3, 3, 5, 5, 7, 7, 9, 9, 11, 11, 13, 13, 15, 15);
    let zero128 = _mm_setzero_si128();
    let u_shuf8 = _mm_setr_epi8(0, -1, 0, -1, 2, -1, 2, -1, 4, -1, 4, -1, 6, -1, 6, -1);
    let v_shuf8 = _mm_setr_epi8(1, -1, 1, -1, 3, -1, 3, -1, 5, -1, 5, -1, 7, -1, 7, -1);
    let shuf = rgb24_shuf();
    let stride0 = f.linesize[0] as usize;
    let stride1 = f.linesize[1] as usize;
    for y_pair in 0..(h / 2) {
        let row0 = f.data[0].add(2 * y_pair * stride0);
        let row1 = row0.add(stride0);
        let uv = f.data[1].add(y_pair * stride1);
        let out0 = out.as_mut_ptr().add(2 * y_pair * w * 3);
        let out1 = out0.add(w * 3);
        let mut x = 0;
        while x + 16 <= w {
            // One chroma load and one set of chroma terms serve both luma rows.
            let uvs = _mm_loadu_si128(uv.add(x).cast());
            let c = chroma16_avx2(
                _mm256_cvtepu8_epi16(_mm_shuffle_epi8(uvs, u_shuf16)),
                _mm256_cvtepu8_epi16(_mm_shuffle_epi8(uvs, v_shuf16)),
            );
            let y0 = _mm256_cvtepu8_epi16(_mm_loadu_si128(row0.add(x).cast()));
            let y1 = _mm256_cvtepu8_epi16(_mm_loadu_si128(row1.add(x).cast()));
            yuv16_with_chroma_to_rgb24_avx2::<BGR>(y0, &c, &shuf, out0.add(x * 3));
            yuv16_with_chroma_to_rgb24_avx2::<BGR>(y1, &c, &shuf, out1.add(x * 3));
            x += 16;
        }
        if x + 8 <= w {
            let uvs = _mm_loadl_epi64(uv.add(x).cast());
            let u_raw = _mm_shuffle_epi8(uvs, u_shuf8);
            let v_raw = _mm_shuffle_epi8(uvs, v_shuf8);
            let y0 = _mm_unpacklo_epi8(_mm_loadl_epi64(row0.add(x).cast()), zero128);
            let y1 = _mm_unpacklo_epi8(_mm_loadl_epi64(row1.add(x).cast()), zero128);
            yuv8_to_rgb24_ssse3::<BGR>(y0, u_raw, v_raw, out0.add(x * 3));
            yuv8_to_rgb24_ssse3::<BGR>(y1, u_raw, v_raw, out1.add(x * 3));
            x += 8;
        }
        while x < w {
            let uvp = uv.add((x / 2) * 2);
            let (u, v) = (*uvp, *uvp.add(1));
            let i = x * 3;
            let o0 = 2 * y_pair * w * 3 + i;
            let o1 = o0 + w * 3;
            out[o0..o0 + 3].copy_from_slice(&yuv_to_color::<BGR>(*row0.add(x), u, v));
            out[o1..o1 + 3].copy_from_slice(&yuv_to_color::<BGR>(*row1.add(x), u, v));
            x += 1;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn yuy2_full_avx2<const BGR: bool, const UYVY: bool>(
    f: &video_data,
    w: usize,
    h: usize,
    out: &mut [u8],
) {
    use std::arch::x86_64::*;
    let shuf = rgb24_shuf();
    let mask_lo = _mm256_set1_epi16(0x00FF);
    let u_shuf = _mm256_broadcastsi128_si256(if UYVY {
        _mm_setr_epi8(0, -1, 0, -1, 4, -1, 4, -1, 8, -1, 8, -1, 12, -1, 12, -1)
    } else {
        _mm_setr_epi8(1, -1, 1, -1, 5, -1, 5, -1, 9, -1, 9, -1, 13, -1, 13, -1)
    });
    let v_shuf = _mm256_broadcastsi128_si256(if UYVY {
        _mm_setr_epi8(2, -1, 2, -1, 6, -1, 6, -1, 10, -1, 10, -1, 14, -1, 14, -1)
    } else {
        _mm_setr_epi8(3, -1, 3, -1, 7, -1, 7, -1, 11, -1, 11, -1, 15, -1, 15, -1)
    });
    let stride0 = f.linesize[0] as usize;
    for y in 0..h {
        let row = f.data[0].add(y * stride0);
        let mut x = 0;
        while x + 16 <= w {
            let raw = _mm256_loadu_si256(row.add(x * 2).cast());
            let y_raw = if UYVY {
                _mm256_srli_epi16::<8>(raw)
            } else {
                _mm256_and_si256(raw, mask_lo)
            };
            let u_raw = _mm256_shuffle_epi8(raw, u_shuf);
            let v_raw = _mm256_shuffle_epi8(raw, v_shuf);
            yuv16_to_rgb24_avx2::<BGR>(y_raw, u_raw, v_raw, &shuf, out.as_mut_ptr().add((y * w + x) * 3));
            x += 16;
        }
        while x < w {
            let i = (y * w + x) * 3;
            let p = row.add((x / 2) * 4);
            let (l, u, v) = if UYVY {
                (*p.add(1 + (x % 2) * 2), *p, *p.add(2))
            } else {
                (*p.add((x % 2) * 2), *p.add(1), *p.add(3))
            };
            out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(l, u, v));
            x += 1;
        }
    }
}

// OBS can expose an SDR monitor as BGRA directly. Pack complete rows for WIC
// without a YUV round trip, scalar color conversion or a second swizzle pass.
// All vector loads and stores end inside a row, including unaligned frames.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn pack_bgra_ssse3<const SWAP: bool>(f: &video_data, w: usize, h: usize, out: &mut [u8]) {
    use std::arch::x86_64::*;
    let shuffle = if SWAP {
        _mm_setr_epi8(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1)
    } else {
        _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1)
    };
    let stride = f.linesize[0] as usize;
    for y in 0..h {
        let src = f.data[0].add(y * stride);
        let dst = out.as_mut_ptr().add(y * w * 3);
        let mut x = 0;
        while x + 16 <= w {
            let p = src.add(4 * x);
            let q = dst.add(3 * x);
            let a = _mm_shuffle_epi8(_mm_loadu_si128(p.cast()), shuffle);
            let b = _mm_shuffle_epi8(_mm_loadu_si128(p.add(16).cast()), shuffle);
            let c = _mm_shuffle_epi8(_mm_loadu_si128(p.add(32).cast()), shuffle);
            let d = _mm_shuffle_epi8(_mm_loadu_si128(p.add(48).cast()), shuffle);
            _mm_storeu_si128(q.cast(), _mm_or_si128(a, _mm_slli_si128(b, 12)));
            _mm_storeu_si128(
                q.add(16).cast(),
                _mm_or_si128(_mm_srli_si128(b, 4), _mm_slli_si128(c, 8)),
            );
            _mm_storeu_si128(
                q.add(32).cast(),
                _mm_or_si128(_mm_srli_si128(c, 8), _mm_slli_si128(d, 4)),
            );
            x += 16;
        }
        while x < w {
            let p = src.add(4 * x);
            let q = dst.add(3 * x);
            if SWAP {
                *q = *p.add(2);
                *q.add(1) = *p.add(1);
                *q.add(2) = *p;
            } else {
                std::ptr::copy_nonoverlapping(p, q, 3);
            }
            x += 1;
        }
    }
}

// 32 pixels per iteration (128 bytes -> three 32-byte stores = 96 bytes exact).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn pack_bgra_avx2<const SWAP: bool>(f: &video_data, w: usize, h: usize, out: &mut [u8]) {
    use std::arch::x86_64::*;
    let shuf128 = if SWAP {
        _mm_setr_epi8(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1)
    } else {
        _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1)
    };
    let shuf256 = _mm256_broadcastsi128_si256(shuf128);
    let perm0 = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 3, 7);
    let perm1 = _mm256_setr_epi32(2, 4, 5, 6, 3, 7, 0, 1);
    let perm2 = _mm256_setr_epi32(5, 6, 3, 7, 0, 1, 2, 4);
    let perm3 = _mm256_setr_epi32(3, 7, 0, 1, 2, 4, 5, 6);
    let stride = f.linesize[0] as usize;
    for y in 0..h {
        let src = f.data[0].add(y * stride);
        let dst = out.as_mut_ptr().add(y * w * 3);
        let mut x = 0;
        while x + 32 <= w {
            let p = src.add(4 * x);
            let q = dst.add(3 * x);
            let s0 = _mm256_shuffle_epi8(_mm256_loadu_si256(p.cast()), shuf256);
            let s1 = _mm256_shuffle_epi8(_mm256_loadu_si256(p.add(32).cast()), shuf256);
            let s2 = _mm256_shuffle_epi8(_mm256_loadu_si256(p.add(64).cast()), shuf256);
            let s3 = _mm256_shuffle_epi8(_mm256_loadu_si256(p.add(96).cast()), shuf256);

            let p0 = _mm256_permutevar8x32_epi32(s0, perm0);
            let p1 = _mm256_permutevar8x32_epi32(s1, perm1);
            let p2 = _mm256_permutevar8x32_epi32(s2, perm2);
            let p3 = _mm256_permutevar8x32_epi32(s3, perm3);

            _mm256_storeu_si256(q.cast(), _mm256_blend_epi32::<0b1100_0000>(p0, p1));
            _mm256_storeu_si256(q.add(32).cast(), _mm256_blend_epi32::<0b1111_0000>(p1, p2));
            _mm256_storeu_si256(q.add(64).cast(), _mm256_blend_epi32::<0b1111_1100>(p2, p3));
            x += 32;
        }
        if x + 16 <= w {
            let p = src.add(4 * x);
            let q = dst.add(3 * x);
            let a = _mm_shuffle_epi8(_mm_loadu_si128(p.cast()), shuf128);
            let b = _mm_shuffle_epi8(_mm_loadu_si128(p.add(16).cast()), shuf128);
            let c = _mm_shuffle_epi8(_mm_loadu_si128(p.add(32).cast()), shuf128);
            let d = _mm_shuffle_epi8(_mm_loadu_si128(p.add(48).cast()), shuf128);
            _mm_storeu_si128(q.cast(), _mm_or_si128(a, _mm_slli_si128(b, 12)));
            _mm_storeu_si128(
                q.add(16).cast(),
                _mm_or_si128(_mm_srli_si128(b, 4), _mm_slli_si128(c, 8)),
            );
            _mm_storeu_si128(
                q.add(32).cast(),
                _mm_or_si128(_mm_srli_si128(c, 8), _mm_slli_si128(d, 4)),
            );
            x += 16;
        }
        while x < w {
            let p = src.add(4 * x);
            let q = dst.add(3 * x);
            if SWAP {
                *q = *p.add(2);
                *q.add(1) = *p.add(1);
                *q.add(2) = *p;
            } else {
                std::ptr::copy_nonoverlapping(p, q, 3);
            }
            x += 1;
        }
    }
}

// Keeps the even source pixel of each 2x2 BGRA/RGBA block: eight output pixels from 64 source
// bytes. `shuf` reorders each 128-bit lane's four BGRA dwords into 12 packed colour bytes.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
#[inline]
unsafe fn bgra_even_group_avx2(p: *const u8, shuf: std::arch::x86_64::__m256i) -> std::arch::x86_64::__m256i {
    use std::arch::x86_64::*;
    let a = _mm256_castsi256_ps(_mm256_loadu_si256(p.cast()));
    let b = _mm256_castsi256_ps(_mm256_loadu_si256(p.add(32).cast()));
    // dwords [a0 a2 b0 b2 | a4 a6 b4 b6] -> qwords reordered to px 0..7 in order.
    let even = _mm256_castps_si256(_mm256_shuffle_ps::<0b10_00_10_00>(a, b));
    _mm256_shuffle_epi8(_mm256_permute4x64_epi64::<0b11_01_10_00>(even), shuf)
}

// 2x BGRA/RGBA downscale (e.g. 4K -> 1080p) using AVX2: 32 output pixels (256 input bytes ->
// 96 output bytes, three 256-bit stores) per iteration, then 16- and 8-pixel steps and an
// exact scalar tail. Loads and stores stay inside the source row and the destination slice.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn pack_bgra_half_avx2<const SWAP: bool>(
    f: &video_data,
    dw: usize,
    dh: usize,
    out: &mut [u8],
) {
    use std::arch::x86_64::*;
    let shuf128 = if SWAP {
        _mm_setr_epi8(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1)
    } else {
        _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1)
    };
    let shuf = _mm256_broadcastsi128_si256(shuf128);
    let perm0 = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 3, 7);
    let perm1 = _mm256_setr_epi32(2, 4, 5, 6, 3, 7, 0, 1);
    let perm2 = _mm256_setr_epi32(5, 6, 3, 7, 0, 1, 2, 4);
    let perm3 = _mm256_setr_epi32(3, 7, 0, 1, 2, 4, 5, 6);
    let stride = f.linesize[0] as usize;
    for y in 0..dh {
        let src = f.data[0].add(y * 2 * stride);
        let dst = out.as_mut_ptr().add(y * dw * 3);
        let mut x = 0;
        while x + 32 <= dw {
            let p = src.add(8 * x);
            let q = dst.add(3 * x);
            if x + 96 <= dw {
                // Two iterations ahead, still inside this row; hints never fault anyway.
                for line in 0..4 {
                    _mm_prefetch::<_MM_HINT_T0>(p.add(512 + 64 * line).cast());
                }
            }
            let p0 = _mm256_permutevar8x32_epi32(bgra_even_group_avx2(p, shuf), perm0);
            let p1 = _mm256_permutevar8x32_epi32(bgra_even_group_avx2(p.add(64), shuf), perm1);
            let p2 = _mm256_permutevar8x32_epi32(bgra_even_group_avx2(p.add(128), shuf), perm2);
            let p3 = _mm256_permutevar8x32_epi32(bgra_even_group_avx2(p.add(192), shuf), perm3);
            _mm256_storeu_si256(q.cast(), _mm256_blend_epi32::<0b1100_0000>(p0, p1));
            _mm256_storeu_si256(q.add(32).cast(), _mm256_blend_epi32::<0b1111_0000>(p1, p2));
            _mm256_storeu_si256(q.add(64).cast(), _mm256_blend_epi32::<0b1111_1100>(p2, p3));
            x += 32;
        }
        while x + 8 <= dw {
            // 8 pixels = 24 bytes, stored as 16 + 8 so the last row never overruns `out`.
            let p = src.add(8 * x);
            let q = dst.add(3 * x);
            let packed = _mm256_permutevar8x32_epi32(bgra_even_group_avx2(p, shuf), perm0);
            _mm_storeu_si128(q.cast(), _mm256_castsi256_si128(packed));
            _mm_storel_epi64(q.add(16).cast(), _mm256_extracti128_si256::<1>(packed));
            x += 8;
        }
        while x < dw {
            let p = src.add(8 * x);
            let q = dst.add(3 * x);
            if SWAP {
                *q = *p.add(2);
                *q.add(1) = *p.add(1);
                *q.add(2) = *p;
            } else {
                std::ptr::copy_nonoverlapping(p, q, 3);
            }
            x += 1;
        }
    }
}

unsafe fn convert_hoisted_scalar<const BGR: bool>(
    f: &video_data,
    format: video_format,
    w: usize,
    h: usize,
    dw: usize,
    dh: usize,
    out: &mut [u8],
) {
    let exact = w.is_multiple_of(dw) && h.is_multiple_of(dh);
    let sx = if exact { w / dw } else { 0 };
    let sy = if exact { h / dh } else { 0 };
    let stride0 = f.linesize[0] as usize;
    let stride1 = f.linesize[1] as usize;
    let stride2 = f.linesize[2] as usize;

    match format {
        VIDEO_FORMAT_BGRA => {
            for y in 0..dh {
                let sy_pos = if exact { y * sy } else { y * h / dh };
                let row = f.data[0].add(sy_pos * stride0);
                let dst = out.as_mut_ptr().add(y * dw * 3);
                for x in 0..dw {
                    let sx_pos = if exact { x * sx } else { x * w / dw };
                    let p = row.add(sx_pos * 4);
                    let q = dst.add(x * 3);
                    if BGR {
                        std::ptr::copy_nonoverlapping(p, q, 3);
                    } else {
                        *q = *p.add(2);
                        *q.add(1) = *p.add(1);
                        *q.add(2) = *p;
                    }
                }
            }
        }
        VIDEO_FORMAT_RGBA => {
            for y in 0..dh {
                let sy_pos = if exact { y * sy } else { y * h / dh };
                let row = f.data[0].add(sy_pos * stride0);
                let dst = out.as_mut_ptr().add(y * dw * 3);
                for x in 0..dw {
                    let sx_pos = if exact { x * sx } else { x * w / dw };
                    let p = row.add(sx_pos * 4);
                    let q = dst.add(x * 3);
                    if BGR {
                        *q = *p.add(2);
                        *q.add(1) = *p.add(1);
                        *q.add(2) = *p;
                    } else {
                        std::ptr::copy_nonoverlapping(p, q, 3);
                    }
                }
            }
        }
        VIDEO_FORMAT_NV12 => {
            for y in 0..dh {
                let sy_pos = if exact { y * sy } else { y * h / dh };
                let row = f.data[0].add(sy_pos * stride0);
                let uv_row = f.data[1].add((sy_pos / 2) * stride1);
                for x in 0..dw {
                    let sx_pos = if exact { x * sx } else { x * w / dw };
                    let uv = uv_row.add((sx_pos / 2) * 2);
                    let i = (y * dw + x) * 3;
                    out[i..i + 3]
                        .copy_from_slice(&yuv_to_color::<BGR>(*row.add(sx_pos), *uv, *uv.add(1)));
                }
            }
        }
        VIDEO_FORMAT_I420 => {
            for y in 0..dh {
                let sy_pos = if exact { y * sy } else { y * h / dh };
                let row = f.data[0].add(sy_pos * stride0);
                let u_row = f.data[1].add((sy_pos / 2) * stride1);
                let v_row = f.data[2].add((sy_pos / 2) * stride2);
                for x in 0..dw {
                    let sx_pos = if exact { x * sx } else { x * w / dw };
                    let cx = sx_pos / 2;
                    let i = (y * dw + x) * 3;
                    out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(
                        *row.add(sx_pos),
                        *u_row.add(cx),
                        *v_row.add(cx),
                    ));
                }
            }
        }
        VIDEO_FORMAT_YUY2 => {
            for y in 0..dh {
                let sy_pos = if exact { y * sy } else { y * h / dh };
                let row = f.data[0].add(sy_pos * stride0);
                for x in 0..dw {
                    let sx_pos = if exact { x * sx } else { x * w / dw };
                    let p = row.add((sx_pos / 2) * 4);
                    let i = (y * dw + x) * 3;
                    out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(
                        *p.add((sx_pos % 2) * 2),
                        *p.add(1),
                        *p.add(3),
                    ));
                }
            }
        }
        VIDEO_FORMAT_UYVY => {
            for y in 0..dh {
                let sy_pos = if exact { y * sy } else { y * h / dh };
                let row = f.data[0].add(sy_pos * stride0);
                for x in 0..dw {
                    let sx_pos = if exact { x * sx } else { x * w / dw };
                    let p = row.add((sx_pos / 2) * 4);
                    let i = (y * dw + x) * 3;
                    out[i..i + 3].copy_from_slice(&yuv_to_color::<BGR>(
                        *p.add(1 + (sx_pos % 2) * 2),
                        *p,
                        *p.add(2),
                    ));
                }
            }
        }
        _ => {}
    }
}

unsafe fn convert_frame_into<const BGR: bool>(
    f: &video_data,
    format: video_format,
    w: usize,
    h: usize,
    dw: usize,
    dh: usize,
    out: &mut [u8],
) -> bool {
    if !valid(f, format, w, h)
        || dw == 0
        || dh == 0
        || dw > w
        || dh > h
        || dw.checked_mul(dh).and_then(|n| n.checked_mul(3)) != Some(out.len())
    {
        return false;
    }
    #[cfg(target_arch = "x86_64")]
    {
        let avx2 = std::is_x86_feature_detected!("avx2");
        let ssse3 = std::is_x86_feature_detected!("ssse3");
        if (format == VIDEO_FORMAT_BGRA || format == VIDEO_FORMAT_RGBA) && w == dw && h == dh {
            let swap = (format == VIDEO_FORMAT_BGRA) != BGR;
            if avx2 && ssse3 {
                if swap {
                    pack_bgra_avx2::<true>(f, w, h, out);
                } else {
                    pack_bgra_avx2::<false>(f, w, h, out);
                }
                return true;
            }
            if ssse3 {
                if swap {
                    pack_bgra_ssse3::<true>(f, w, h, out);
                } else {
                    pack_bgra_ssse3::<false>(f, w, h, out);
                }
                return true;
            }
        }
        if (format == VIDEO_FORMAT_BGRA || format == VIDEO_FORMAT_RGBA)
            && w == dw * 2
            && h == dh * 2
            && avx2
            && ssse3
        {
            let swap = (format == VIDEO_FORMAT_BGRA) != BGR;
            if swap {
                pack_bgra_half_avx2::<true>(f, dw, dh, out);
            } else {
                pack_bgra_half_avx2::<false>(f, dw, dh, out);
            }
            return true;
        }
        if format == VIDEO_FORMAT_NV12 && w == dw && h == dh && ssse3 {
            if avx2 {
                nv12_full_avx2::<BGR>(f, w, h, out);
            } else {
                nv12_full::<BGR>(f, w, h, out);
            }
            return true;
        }
        if format == VIDEO_FORMAT_NV12 && w == dw * 2 && h == dh * 2 && ssse3 {
            if avx2 {
                nv12_half_avx2::<BGR>(f, dw, dh, out);
            } else {
                nv12_half::<BGR>(f, dw, dh, out);
            }
            return true;
        }
        if (format == VIDEO_FORMAT_YUY2 || format == VIDEO_FORMAT_UYVY)
            && w == dw
            && h == dh
            && avx2
            && ssse3
        {
            if format == VIDEO_FORMAT_UYVY {
                yuy2_full_avx2::<BGR, true>(f, w, h, out);
            } else {
                yuy2_full_avx2::<BGR, false>(f, w, h, out);
            }
            return true;
        }
    }
    convert_hoisted_scalar::<BGR>(f, format, w, h, dw, dh, out);
    true
}

/// No allocation, native plane strides, exact integer downsampling (1080p ->
/// 960x540 samples x*2/y*2). Caller must provide valid OBS plane lifetimes.
/// # Safety
/// Frame pointers must cover their declared dimensions/strides until return.
pub unsafe fn video_frame_to_rgb_into(
    f: &video_data,
    format: video_format,
    w: usize,
    h: usize,
    dw: usize,
    dh: usize,
    out: &mut [u8],
) -> bool {
    convert_frame_into::<false>(f, format, w, h, dw, dh, out)
}

/// # Safety
/// Frame planes must cover their declared dimensions and strides until return.
pub unsafe fn video_frame_to_bgr_into(
    f: &video_data,
    format: video_format,
    w: usize,
    h: usize,
    dw: usize,
    dh: usize,
    out: &mut [u8],
) -> bool {
    convert_frame_into::<true>(f, format, w, h, dw, dh, out)
}

/// Only 64 samples even when nobody is watching; black is valid video, and
/// this signal is used for diagnostics, never for DroidCam reconnect decisions.
/// # Safety
/// Same plane lifetime requirements as video_frame_to_rgb_into.
pub unsafe fn video_frame_non_black(
    f: &video_data,
    format: video_format,
    w: usize,
    h: usize,
) -> bool {
    if !valid(f, format, w, h) {
        return false;
    }
    let xs: [usize; 8] = std::array::from_fn(|ix| (ix * w / 8 + w / 16).min(w - 1));
    let ys: [usize; 8] = std::array::from_fn(|iy| (iy * h / 8 + h / 16).min(h - 1));
    let stride0 = f.linesize[0] as usize;
    match format {
        VIDEO_FORMAT_NV12 | VIDEO_FORMAT_I420 => ys.iter().any(|&y| {
            // Limited-range Y=16 is black. A dark desktop (RGB 8-20)
            // still carries real image detail and must not be called black.
            let row = f.data[0].add(y * stride0);
            xs.iter().any(|&x| *row.add(x) > 20)
        }),
        VIDEO_FORMAT_BGRA | VIDEO_FORMAT_RGBA => ys.iter().any(|&y| {
            let row = f.data[0].add(y * stride0);
            xs.iter().any(|&x| {
                let p = row.add(x * 4);
                *p > 8 || *p.add(1) > 8 || *p.add(2) > 8
            })
        }),
        VIDEO_FORMAT_YUY2 | VIDEO_FORMAT_UYVY => ys
            .iter()
            .any(|&y| xs.iter().any(|&x| pixel(f, format, x, y).iter().any(|&v| v > 8))),
        _ => false,
    }
}

/// # Safety
/// Same plane lifetime requirements as video_frame_to_rgb_into.
pub unsafe fn video_frame_to_rgb(
    f: &video_data,
    format: video_format,
    w: usize,
    h: usize,
) -> Option<Vec<u8>> {
    if !valid(f, format, w, h) {
        return None;
    }
    let mut out = vec![0; w * h * 3];
    video_frame_to_rgb_into(f, format, w, h, w, h, &mut out).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peer_downsampling_averages_all_four_pixels() {
        let mut dst = Vec::new();
        assert!(!downsample_preview(&[0; 9], 3, 1, &mut dst));
        assert!(!downsample_preview(&[0; 11], 2, 2, &mut dst));
        assert!(downsample_preview(
            &[0, 0, 0, 200, 100, 0, 200, 80, 120, 0, 0, 120],
            2,
            2,
            &mut dst
        ));
        assert_eq!(dst, [100, 45, 60]);

        for w in [2usize, 6, 8, 10, 16, 18, 32, 34, 66, 1920] {
            let h = 6;
            let src: Vec<u8> = (0..w * h * 3)
                .map(|i| ((i * 97 + (i >> 3) * 13) & 255) as u8)
                .collect();
            let mut actual = Vec::new();
            assert!(downsample_preview(&src, w, h, &mut actual));
            let out_len = (w / 2) * (h / 2) * 3;
            let mut expected = Vec::with_capacity(out_len);
            downsample_preview_scalar(&src, w, &mut expected.spare_capacity_mut()[..out_len]);
            unsafe { expected.set_len(out_len) };
            assert_eq!(actual, expected, "downsample mismatch at w={w}");
            #[cfg(target_arch = "x86_64")]
            if std::is_x86_feature_detected!("ssse3") {
                let mut ssse3_out = Vec::with_capacity(out_len);
                unsafe {
                    downsample_preview_ssse3(
                        &src,
                        w,
                        &mut ssse3_out.spare_capacity_mut()[..out_len],
                    );
                    ssse3_out.set_len(out_len);
                }
                assert_eq!(ssse3_out, expected, "ssse3 downsample mismatch at w={w}");
            }
        }
    }

    #[test]
    fn bgra_monitor_packs_strided_rows_without_touching_padding() {
        for w in [1usize, 3, 15, 16, 17, 47, 48, 1919, 1920, 1921] {
            let stride = w * 4 + 17;
            let h = 9;
            let mut pixels = (0..stride * h + 1)
                .map(|x| ((x * 71 + x / 3) % 251) as u8)
                .collect::<Vec<_>>();
            let mut f: video_data = unsafe { std::mem::zeroed() };
            f.data[0] = unsafe { pixels.as_mut_ptr().add(1) };
            f.linesize[0] = stride as u32;
            let mut buf = vec![222; w * h * 3 + 2];
            assert!(unsafe {
                video_frame_to_bgr_into(
                    &f,
                    VIDEO_FORMAT_BGRA,
                    w,
                    h,
                    w,
                    h,
                    &mut buf[1..1 + w * h * 3],
                )
            });
            assert_eq!((buf[0], buf[w * h * 3 + 1]), (222, 222));
            for y in 0..h {
                for x in 0..w {
                    let a = 1 + y * stride + x * 4;
                    let b = 1 + (y * w + x) * 3;
                    assert_eq!(&buf[b..b + 3], &pixels[a..a + 3]);
                }
            }
        }
    }

    #[test]
    fn all_formats_strides_downsample_and_reuse_output() {
        let mut f: video_data = unsafe { std::mem::zeroed() };
        let mut data = vec![0u8; 8 * 4];
        f.data[0] = data.as_mut_ptr();
        f.linesize[0] = 16;
        let mut out = vec![0; 6];
        let p = out.as_ptr();
        for format in [VIDEO_FORMAT_BGRA, VIDEO_FORMAT_RGBA] {
            data.fill(120);
            for _ in 0..100 {
                assert!(unsafe { video_frame_to_rgb_into(&f, format, 4, 2, 2, 1, &mut out) });
            }
            assert_eq!(out, vec![120; 6]);
            assert_eq!(out.as_ptr(), p);
        }
        for format in [VIDEO_FORMAT_YUY2, VIDEO_FORMAT_UYVY] {
            data.fill(128);
            f.linesize[0] = 12;
            assert!(unsafe { video_frame_to_rgb_into(&f, format, 4, 2, 2, 1, &mut out) });
            assert!(out.iter().all(|v| *v >= 129));
        }
        f.linesize[0] = 16;
        f.data[0] = std::ptr::null_mut();
        assert!(!unsafe { video_frame_to_rgb_into(&f, VIDEO_FORMAT_RGBA, 4, 2, 2, 1, &mut out) });
    }
    #[test]
    fn planar_420_padded_strides_and_exact_two_x_sampling_agree() {
        let mut f: video_data = unsafe { std::mem::zeroed() };
        let mut y = vec![
            16, 16, 235, 235, 9, 9, 16, 16, 235, 235, 9, 9, 235, 235, 16, 16, 9, 9, 235, 235, 16,
            16, 9, 9,
        ];
        let mut uv = vec![128, 128, 128, 128, 9, 9, 128, 128, 128, 128, 9, 9];
        let mut u = vec![128, 128, 9, 128, 128, 9];
        let mut v = u.clone();
        f.data[0] = y.as_mut_ptr();
        f.linesize[0] = 6;
        f.data[1] = uv.as_mut_ptr();
        f.linesize[1] = 6;
        let mut nv = vec![0; 12];
        assert!(unsafe { video_frame_to_rgb_into(&f, VIDEO_FORMAT_NV12, 4, 4, 2, 2, &mut nv) });
        assert_eq!(&nv[..3], &[0, 0, 0]);
        assert!(nv[3..9].iter().all(|v| *v >= 254));
        assert_eq!(&nv[9..], &[0, 0, 0]);
        f.data[1] = u.as_mut_ptr();
        f.data[2] = v.as_mut_ptr();
        f.linesize[1] = 3;
        f.linesize[2] = 3;
        let mut planar = vec![0; 12];
        assert!(unsafe { video_frame_to_rgb_into(&f, VIDEO_FORMAT_I420, 4, 4, 2, 2, &mut planar) });
        assert_eq!(planar, nv);
        f.data[2] = std::ptr::null_mut();
        assert!(!unsafe {
            video_frame_to_rgb_into(&f, VIDEO_FORMAT_I420, 4, 4, 2, 2, &mut planar)
        });
    }

    #[test]
    fn vector_nv12_matches_scalar_for_chroma_extremes_and_tail_pixels() {
        for dw in [1, 4, 5, 8, 13, 16, 31, 64, 960] {
            let w = dw * 2;
            let mut y: Vec<u8> = (0..w * 4).map(|i| (i * 73 % 256) as u8).collect();
            let mut uv: Vec<u8> = (0..w * 2).map(|i| (i * 37 % 256) as u8).collect();
            let mut f: video_data = unsafe { std::mem::zeroed() };
            f.data[0] = y.as_mut_ptr();
            f.data[1] = uv.as_mut_ptr();
            f.linesize[0] = w as u32;
            f.linesize[1] = w as u32;
            let mut actual = vec![0; dw * 2 * 3];
            assert!(unsafe {
                video_frame_to_rgb_into(&f, VIDEO_FORMAT_NV12, w, 4, dw, 2, &mut actual)
            });
            let mut bgr = vec![0; actual.len()];
            assert!(unsafe {
                video_frame_to_bgr_into(&f, VIDEO_FORMAT_NV12, w, 4, dw, 2, &mut bgr)
            });
            for (rgb, bgr) in actual.chunks_exact(3).zip(bgr.chunks_exact(3)) {
                assert_eq!(bgr, &[rgb[2], rgb[1], rgb[0]]);
            }
            for dy in 0..2 {
                for dx in 0..dw {
                    assert_eq!(
                        &actual[(dy * dw + dx) * 3..(dy * dw + dx + 1) * 3],
                        &unsafe { pixel(&f, VIDEO_FORMAT_NV12, dx * 2, dy * 2) }
                    );
                }
            }

            // Verify 1:1 NV12 full-resolution RGB and BGR against scalar pixel()
            let mut full_rgb = vec![0; w * 4 * 3];
            let mut full_bgr = vec![0; w * 4 * 3];
            assert!(unsafe {
                video_frame_to_rgb_into(&f, VIDEO_FORMAT_NV12, w, 4, w, 4, &mut full_rgb)
            });
            assert!(unsafe {
                video_frame_to_bgr_into(&f, VIDEO_FORMAT_NV12, w, 4, w, 4, &mut full_bgr)
            });
            for sy in 0..4 {
                for sx in 0..w {
                    let exp = unsafe { pixel(&f, VIDEO_FORMAT_NV12, sx, sy) };
                    let idx = (sy * w + sx) * 3;
                    assert_eq!(&full_rgb[idx..idx + 3], &exp);
                    assert_eq!(&full_bgr[idx..idx + 3], &[exp[2], exp[1], exp[0]]);
                }
            }
        }
    }

    #[test]
    fn simd_formats_and_chroma_extremes_match_scalar_pixel_bit_exact() {
        // Exhaustive check across extremal + grid YUV triples for 16-bit SIMD decomposition
        let levels = [0u8, 1, 15, 16, 17, 64, 127, 128, 129, 200, 234, 235, 236, 254, 255];
        let mut triples = Vec::with_capacity(levels.len() * levels.len() * levels.len());
        for &yl in &levels {
            for &ul in &levels {
                for &vl in &levels {
                    triples.push((yl, ul, vl));
                }
            }
        }
        let w = triples.len() * 2;
        let mut y = vec![16u8; w * 2];
        let mut uv = vec![128u8; w];
        for (idx, &(yl, ul, vl)) in triples.iter().enumerate() {
            y[idx * 2] = yl;
            y[idx * 2 + 1] = yl;
            uv[idx * 2] = ul;
            uv[idx * 2 + 1] = vl;
        }
        let mut f: video_data = unsafe { std::mem::zeroed() };
        f.data[0] = y.as_mut_ptr();
        f.data[1] = uv.as_mut_ptr();
        f.linesize[0] = w as u32;
        f.linesize[1] = w as u32;
        let dw = triples.len();
        let mut half_bgr = vec![0u8; dw * 3];
        assert!(unsafe {
            video_frame_to_bgr_into(&f, VIDEO_FORMAT_NV12, w, 2, dw, 1, &mut half_bgr)
        });
        for dx in 0..dw {
            let exp = unsafe { pixel(&f, VIDEO_FORMAT_NV12, dx * 2, 0) };
            assert_eq!(
                &half_bgr[dx * 3..dx * 3 + 3],
                &[exp[2], exp[1], exp[0]],
                "mismatch at triple {:?}",
                triples[dx]
            );
        }

        // Verify BGRA/RGBA 1:1 & 2:1 and YUY2/UYVY 1:1 direct BGR vs pixel()
        for w in [2usize, 14, 16, 18, 32, 34, 66, 62, 64, 126, 130, 192, 258] {
            let h = 4;
            let stride = w * 4 + 12;
            let mut p0: Vec<u8> = (0..stride * h).map(|i| ((i * 53 + 7) % 251) as u8).collect();
            let mut f4: video_data = unsafe { std::mem::zeroed() };
            f4.data[0] = p0.as_mut_ptr();
            f4.linesize[0] = stride as u32;
            for fmt in [VIDEO_FORMAT_BGRA, VIDEO_FORMAT_RGBA] {
                let mut bgr1 = vec![0u8; w * h * 3];
                let mut rgb1 = vec![0u8; w * h * 3];
                assert!(unsafe { video_frame_to_bgr_into(&f4, fmt, w, h, w, h, &mut bgr1) });
                assert!(unsafe { video_frame_to_rgb_into(&f4, fmt, w, h, w, h, &mut rgb1) });
                for py in 0..h {
                    for px in 0..w {
                        let exp = unsafe { pixel(&f4, fmt, px, py) };
                        let i = (py * w + px) * 3;
                        assert_eq!(&rgb1[i..i + 3], &exp);
                        assert_eq!(&bgr1[i..i + 3], &[exp[2], exp[1], exp[0]]);
                    }
                }
                let (dw, dh) = (w / 2, h / 2);
                let mut bgr2 = vec![0u8; dw * dh * 3];
                assert!(unsafe { video_frame_to_bgr_into(&f4, fmt, w, h, dw, dh, &mut bgr2) });
                for py in 0..dh {
                    for px in 0..dw {
                        let exp = unsafe { pixel(&f4, fmt, px * 2, py * 2) };
                        let i = (py * dw + px) * 3;
                        assert_eq!(&bgr2[i..i + 3], &[exp[2], exp[1], exp[0]]);
                    }
                }
            }
            for fmt in [VIDEO_FORMAT_YUY2, VIDEO_FORMAT_UYVY] {
                let mut bgr_y = vec![0u8; w * h * 3];
                assert!(unsafe { video_frame_to_bgr_into(&f4, fmt, w, h, w, h, &mut bgr_y) });
                for py in 0..h {
                    for px in 0..w {
                        let exp = unsafe { pixel(&f4, fmt, px, py) };
                        let i = (py * w + px) * 3;
                        assert_eq!(&bgr_y[i..i + 3], &[exp[2], exp[1], exp[0]]);
                    }
                }
            }
        }
    }
    #[test]
    fn nv12_full_matches_scalar_pixel_for_every_y_u_v_triple() {
        // Every (Y, U, V): two rows share one chroma row, 256 luma values per row, so the
        // two-row kernel is checked for both rows of each pair and for RGB and BGR output.
        let w = 256;
        let mut y = vec![0u8; w * 2];
        for x in 0..w {
            y[x] = x as u8;
            y[w + x] = (255 - x) as u8;
        }
        let mut uv = vec![0u8; w];
        let mut f: video_data = unsafe { std::mem::zeroed() };
        f.data[0] = y.as_mut_ptr();
        f.data[1] = uv.as_mut_ptr();
        f.linesize[0] = w as u32;
        f.linesize[1] = w as u32;
        let mut rgb = vec![0u8; w * 2 * 3];
        let mut bgr = vec![0u8; w * 2 * 3];
        for u in 0..=255u8 {
            for v in 0..=255u8 {
                for pair in uv.chunks_exact_mut(2) {
                    pair[0] = u;
                    pair[1] = v;
                }
                assert!(unsafe {
                    video_frame_to_rgb_into(&f, VIDEO_FORMAT_NV12, w, 2, w, 2, &mut rgb)
                });
                assert!(unsafe {
                    video_frame_to_bgr_into(&f, VIDEO_FORMAT_NV12, w, 2, w, 2, &mut bgr)
                });
                for py in 0..2 {
                    for px in 0..w {
                        let exp = unsafe { pixel(&f, VIDEO_FORMAT_NV12, px, py) };
                        let i = (py * w + px) * 3;
                        assert_eq!(&rgb[i..i + 3], &exp, "rgb Y={} U={u} V={v}", y[py * w + px]);
                        assert_eq!(
                            &bgr[i..i + 3],
                            &[exp[2], exp[1], exp[0]],
                            "bgr Y={} U={u} V={v}",
                            y[py * w + px]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn nv12_full_handles_every_tail_width_and_row_pair_with_strides() {
        for w in [2usize, 4, 6, 10, 14, 16, 18, 22, 24, 26, 30, 32, 34, 40, 50] {
            for h in [2usize, 4, 6] {
                let (s0, s1) = (w + 6, w + 10);
                let mut y: Vec<u8> = (0..s0 * h).map(|i| (i * 73 % 256) as u8).collect();
                let mut uv: Vec<u8> = (0..s1 * (h / 2)).map(|i| (i * 37 % 256) as u8).collect();
                let mut f: video_data = unsafe { std::mem::zeroed() };
                f.data[0] = y.as_mut_ptr();
                f.data[1] = uv.as_mut_ptr();
                f.linesize[0] = s0 as u32;
                f.linesize[1] = s1 as u32;
                let mut bgr = vec![0u8; w * h * 3];
                assert!(unsafe {
                    video_frame_to_bgr_into(&f, VIDEO_FORMAT_NV12, w, h, w, h, &mut bgr)
                });
                for py in 0..h {
                    for px in 0..w {
                        let exp = unsafe { pixel(&f, VIDEO_FORMAT_NV12, px, py) };
                        let i = (py * w + px) * 3;
                        assert_eq!(&bgr[i..i + 3], &[exp[2], exp[1], exp[0]], "w={w} h={h}");
                    }
                }
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx2_downscalers_never_write_past_the_output_slice() {
        if !(std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("ssse3")) {
            return;
        }
        const GUARD: usize = 64;
        for dw in [1usize, 3, 7, 8, 9, 15, 16, 17, 23, 31, 32, 33, 40, 63, 64, 65, 100] {
            let dh = 3;
            // Half-size downsample of a BGR image.
            let w = dw * 2;
            let src: Vec<u8> = (0..w * dh * 2 * 3).map(|i| ((i * 31 + 7) & 255) as u8).collect();
            let out_len = dw * dh * 3;
            let mut expected = vec![std::mem::MaybeUninit::<u8>::uninit(); out_len];
            downsample_preview_scalar(&src, w, &mut expected);
            let mut guarded = vec![std::mem::MaybeUninit::new(0xA5u8); out_len + GUARD];
            unsafe { downsample_preview_avx2(&src, w, &mut guarded[..out_len]) };
            for (i, e) in expected.iter().enumerate() {
                assert_eq!(unsafe { guarded[i].assume_init() }, unsafe { e.assume_init() });
            }
            assert!(guarded[out_len..].iter().all(|b| unsafe { b.assume_init() } == 0xA5));

            // 2x BGRA half-pack, both channel orders, with a padded stride.
            let stride = w * 4 + 8;
            let mut px: Vec<u8> = (0..stride * dh * 2).map(|i| ((i * 53 + 11) & 255) as u8).collect();
            let mut f: video_data = unsafe { std::mem::zeroed() };
            f.data[0] = px.as_mut_ptr();
            f.linesize[0] = stride as u32;
            for swap in [false, true] {
                let mut out = vec![0xA5u8; out_len + GUARD];
                unsafe {
                    if swap {
                        pack_bgra_half_avx2::<true>(&f, dw, dh, &mut out);
                    } else {
                        pack_bgra_half_avx2::<false>(&f, dw, dh, &mut out);
                    }
                }
                for y in 0..dh {
                    for x in 0..dw {
                        let p = &px[y * 2 * stride + x * 8..][..3];
                        let want = if swap { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] };
                        assert_eq!(&out[(y * dw + x) * 3..][..3], &want, "dw={dw} swap={swap}");
                    }
                }
                assert!(out[out_len..].iter().all(|&b| b == 0xA5), "overrun dw={dw}");
            }
        }
    }

    #[test]
    fn dark_live_frames_are_distinct_from_true_black() {
        let mut y = vec![16; 64];
        let mut uv = vec![128; 32];
        let mut f: video_data = unsafe { std::mem::zeroed() };
        f.data[0] = y.as_mut_ptr();
        f.data[1] = uv.as_mut_ptr();
        f.linesize[0] = 8;
        f.linesize[1] = 8;
        assert!(!unsafe { video_frame_non_black(&f, VIDEO_FORMAT_NV12, 8, 8) });
        y.fill(25);
        assert!(unsafe { video_frame_non_black(&f, VIDEO_FORMAT_NV12, 8, 8) });
    }

    #[test]
    fn jpeg_scratch_keeps_capacity_and_encodes_complete_frames() {
        let rgb = vec![160; 32 * 18 * 3];
        let mut out = Vec::with_capacity(65536);
        let p = out.as_ptr();
        for _ in 0..10 {
            encode_preview_jpeg_into(&rgb, 32, 18, &mut out).unwrap();
            assert!(out.starts_with(&[255, 216]) && out.ends_with(&[255, 217]));
            assert_eq!(out.as_ptr(), p);
        }
    }
}

#[cfg(test)]
mod preview_buffer_tests {
    use super::*;
    #[test]
    fn malformed_preview_buffers_are_rejected_before_encoding() {
        let mut output = Vec::new();
        assert!(encode_preview_jpeg_into(&[], 0, 0, &mut output).is_err());
        assert!(encode_preview_jpeg_into(&[0; 12], 4, 4, &mut output).is_err());
        assert!(encode_preview_bgr_jpeg_into(&[0; 49], 4, 4, &mut output).is_err());
        assert!(output.is_empty());
    }
}

#[cfg(test)]
mod perf_bench {
    use super::*;
    use std::time::Instant;

    fn make_frame(fmt: video_format, w: usize, h: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>, video_data) {
        let mut f: video_data = unsafe { std::mem::zeroed() };
        match fmt {
            VIDEO_FORMAT_BGRA | VIDEO_FORMAT_RGBA => {
                let mut p0 = vec![0u8; w * h * 4];
                for y in 0..h {
                    for x in 0..w {
                        let i = (y * w + x) * 4;
                        p0[i] = ((x * 3 + y) & 255) as u8;
                        p0[i + 1] = ((x + y * 5) & 255) as u8;
                        p0[i + 2] = ((x * 7 ^ y * 3) & 255) as u8;
                        p0[i + 3] = 255;
                    }
                }
                f.linesize[0] = (w * 4) as u32;
                (p0, vec![], vec![], f)
            }
            VIDEO_FORMAT_NV12 => {
                let mut p0 = vec![0u8; w * h];
                let mut p1 = vec![128u8; w * (h / 2)];
                for i in 0..p0.len() {
                    p0[i] = (16 + (i * 13 % 219)) as u8;
                }
                for i in 0..p1.len() {
                    p1[i] = (16 + (i * 7 % 224)) as u8;
                }
                f.linesize[0] = w as u32;
                f.linesize[1] = w as u32;
                (p0, p1, vec![], f)
            }
            _ => {
                let mut p0 = vec![128u8; w * h * 2];
                for i in 0..p0.len() {
                    p0[i] = (16 + (i * 11 % 220)) as u8;
                }
                f.linesize[0] = (w * 2) as u32;
                (p0, vec![], vec![], f)
            }
        }
    }

    #[test]
    #[ignore]
    fn bench_video_and_jpeg() {
        let mut results = Vec::new();
        for (label, fmt, w, h, dw, dh, iters) in [
            ("bgra_1080p_1to1_bgr", VIDEO_FORMAT_BGRA, 1920, 1080, 1920, 1080, 120),
            ("bgra_4k_to_1080p_bgr", VIDEO_FORMAT_BGRA, 3840, 2160, 1920, 1080, 60),
            ("nv12_1080p_1to1_bgr", VIDEO_FORMAT_NV12, 1920, 1080, 1920, 1080, 40),
            ("nv12_4k_to_1080p_bgr", VIDEO_FORMAT_NV12, 3840, 2160, 1920, 1080, 60),
            ("yuy2_1080p_1to1_bgr", VIDEO_FORMAT_YUY2, 1920, 1080, 1920, 1080, 40),
        ] {
            let (mut p0, mut p1, mut p2, mut f) = make_frame(fmt, w, h);
            f.data[0] = p0.as_mut_ptr();
            if !p1.is_empty() {
                f.data[1] = p1.as_mut_ptr();
            }
            if !p2.is_empty() {
                f.data[2] = p2.as_mut_ptr();
            }
            let mut out = vec![0u8; dw * dh * 3];
            assert!(unsafe { video_frame_to_bgr_into(&f, fmt, w, h, dw, dh, &mut out) });
            let t0 = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(unsafe {
                    video_frame_to_bgr_into(&f, fmt, w, h, dw, dh, &mut out)
                });
            }
            let us = t0.elapsed().as_secs_f64() * 1e6 / iters as f64;
            results.push(format!("\"{label}_us\":{us:.2}"));
        }

        // downsample_preview 1080p -> 540p
        let mut bgr = vec![0u8; 1920 * 1080 * 3];
        for (i, b) in bgr.iter_mut().enumerate() {
            *b = ((i * 37 ^ (i >> 5)) & 255) as u8;
        }
        let mut small = Vec::new();
        assert!(downsample_preview(&bgr, 1920, 1080, &mut small));
        let t0 = Instant::now();
        for _ in 0..120 {
            std::hint::black_box(downsample_preview(&bgr, 1920, 1080, &mut small));
        }
        results.push(format!(
            "\"downsample_1080p_to_540p_us\":{:.2}",
            t0.elapsed().as_secs_f64() * 1e6 / 120.0
        ));

        // non_black bright vs black
        let (mut bp0, _, _, mut bf) = make_frame(VIDEO_FORMAT_BGRA, 1920, 1080);
        bf.data[0] = bp0.as_mut_ptr();
        let t0 = Instant::now();
        for _ in 0..50000 {
            std::hint::black_box(unsafe { video_frame_non_black(&bf, VIDEO_FORMAT_BGRA, 1920, 1080) });
        }
        results.push(format!(
            "\"non_black_bright_bgra_ns\":{:.2}",
            t0.elapsed().as_secs_f64() * 1e9 / 50000.0
        ));
        bp0.fill(0);
        let t0 = Instant::now();
        for _ in 0..10000 {
            std::hint::black_box(unsafe { video_frame_non_black(&bf, VIDEO_FORMAT_BGRA, 1920, 1080) });
        }
        results.push(format!(
            "\"non_black_black_bgra_ns\":{:.2}",
            t0.elapsed().as_secs_f64() * 1e9 / 10000.0
        ));

        // JPEG encode 1080p textured frame: production path, then both engines head to head.
        let mut jpg = Vec::with_capacity(512 * 1024);
        encode_preview_bgr_jpeg_into(&bgr, 1920, 1080, &mut jpg).unwrap();
        let t0 = Instant::now();
        for _ in 0..60 {
            encode_preview_bgr_jpeg_into(&bgr, 1920, 1080, &mut jpg).unwrap();
            std::hint::black_box(&jpg);
        }
        results.push(format!(
            "\"jpeg_encode_1080p_ms\":{:.3}",
            t0.elapsed().as_secs_f64() * 1000.0 / 60.0
        ));
        results.push(format!("\"jpeg_encode_1080p_bytes\":{}", jpg.len()));
        let rgb: Vec<u8> = bgr.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let bench_ms = |f: &mut dyn FnMut()| {
            f();
            let t0 = Instant::now();
            for _ in 0..60 {
                f();
            }
            t0.elapsed().as_secs_f64() * 1000.0 / 60.0
        };
        let mut a = Vec::with_capacity(512 * 1024);
        results.push(format!(
            "\"jpeg_encoder_bgr_1080p_ms\":{:.3}",
            bench_ms(&mut || {
                encode_with_jpeg_encoder(&bgr, 1920, 1080, jpeg_encoder::ColorType::Bgr, &mut a)
                    .unwrap();
                std::hint::black_box(&a);
            })
        ));
        results.push(format!(
            "\"jpeg_encoder_rgb_1080p_ms\":{:.3}",
            bench_ms(&mut || {
                encode_with_jpeg_encoder(&rgb, 1920, 1080, jpeg_encoder::ColorType::Rgb, &mut a)
                    .unwrap();
                std::hint::black_box(&a);
            })
        ));
        results.push(format!("\"jpeg_encoder_1080p_bytes\":{}", a.len()));
        // Screen-like content: gradients and flat panels compress and transform far faster.
        let mut smooth = vec![0u8; 1920 * 1080 * 3];
        for (i, px) in smooth.chunks_exact_mut(3).enumerate() {
            let (x, y) = (i % 1920, i / 1920);
            let panel = if (x / 240 + y / 135) % 2 == 0 { 40 } else { 200 };
            px[0] = (x * 255 / 1919) as u8;
            px[1] = (y * 255 / 1079) as u8;
            px[2] = panel + ((x ^ y) & 3) as u8;
        }
        results.push(format!(
            "\"jpeg_encoder_smooth_bgr_1080p_ms\":{:.3}",
            bench_ms(&mut || {
                encode_with_jpeg_encoder(&smooth, 1920, 1080, jpeg_encoder::ColorType::Bgr, &mut a)
                    .unwrap();
                std::hint::black_box(&a);
            })
        ));
        #[cfg(windows)]
        {
            let mut b = Vec::with_capacity(512 * 1024);
            results.push(format!(
                "\"wic_smooth_bgr_1080p_ms\":{:.3}",
                bench_ms(&mut || {
                    crate::windows_jpeg::encode(&smooth, 1920, 1080, true, false, &mut b).unwrap();
                    std::hint::black_box(&b);
                })
            ));
            results.push(format!(
                "\"wic_bgr_1080p_ms\":{:.3}",
                bench_ms(&mut || {
                    crate::windows_jpeg::encode(&bgr, 1920, 1080, true, false, &mut b).unwrap();
                    std::hint::black_box(&b);
                })
            ));
            results.push(format!(
                "\"wic_rgb_1080p_ms\":{:.3}",
                bench_ms(&mut || {
                    crate::windows_jpeg::encode(&rgb, 1920, 1080, false, false, &mut b).unwrap();
                    std::hint::black_box(&b);
                })
            ));
            results.push(format!("\"wic_1080p_bytes\":{}", b.len()));
        }

        println!("PERF_BENCH_LIBOBS={{{}}}", results.join(","));
    }
}
