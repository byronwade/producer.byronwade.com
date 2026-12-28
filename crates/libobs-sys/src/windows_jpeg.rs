//! Windows' JPEG codec, confined to the preview encoder thread.
use std::cell::RefCell;
use windows::{
    core::{w, GUID, PWSTR},
    Win32::{
        Foundation::{HGLOBAL, RPC_E_CHANGED_MODE},
        Graphics::Imaging::*,
        System::{
            Com::{StructuredStorage::*, *},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Variant::{VARIANT, VT_R4, VT_UI1},
        },
    },
};

struct Apartment;
impl Apartment {
    fn new() -> windows::core::Result<Self> {
        // Every successful initialization, including S_FALSE, owns one reference.
        unsafe {
            let result = CoInitializeEx(None, COINIT_MULTITHREADED);
            if result == RPC_E_CHANGED_MODE {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            } else {
                result.ok()?;
            }
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// Text and one-pixel lines stay clean at this value. Below it, faint noise
/// appears around letters.
const SHARP_QUALITY: f32 = 0.95;

/// Releases the lock taken on the stream's memory even when a later step fails.
struct GlobalGuard(HGLOBAL);
impl Drop for GlobalGuard {
    fn drop(&mut self) {
        // SAFETY: the handle was locked exactly once by the code that built this guard.
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

/// RGB -> BGR for packed 24-bit pixels. `dst` must have room for `len` bytes.
/// Every 16-byte load starts on a pixel boundary (stride 15 bytes = 5 pixels), so one
/// `pshufb` swaps five pixels; the sixteenth byte is rewritten by the next store.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn swap_rb_ssse3(src: *const u8, dst: *mut u8, len: usize) -> usize {
    use std::arch::x86_64::*;
    let mask = _mm_setr_epi8(2, 1, 0, 5, 4, 3, 8, 7, 6, 11, 10, 9, 14, 13, 12, 15);
    let mut i = 0;
    // Four steps load bytes i..i + 61.
    while i + 61 <= len {
        for k in 0..4 {
            let o = i + 15 * k;
            let v = _mm_shuffle_epi8(_mm_loadu_si128(src.add(o).cast()), mask);
            _mm_storeu_si128(dst.add(o).cast(), v);
        }
        i += 60;
    }
    while i + 16 <= len {
        let v = _mm_shuffle_epi8(_mm_loadu_si128(src.add(i).cast()), mask);
        _mm_storeu_si128(dst.add(i).cast(), v);
        i += 15;
    }
    i
}

/// Fills `dst` with `src` and the first and third byte of every pixel exchanged.
fn rgb_to_bgr(src: &[u8], dst: &mut Vec<u8>) {
    dst.clear();
    dst.reserve(src.len());
    let len = src.len() - src.len() % 3;
    // SAFETY: `dst` has capacity for `src.len()` bytes; vector stores stay below `len` and
    // the scalar tail fills the rest before `set_len`.
    unsafe {
        let (s, d) = (src.as_ptr(), dst.as_mut_ptr());
        #[cfg(target_arch = "x86_64")]
        let mut i = if std::is_x86_feature_detected!("ssse3") {
            swap_rb_ssse3(s, d, len)
        } else {
            0
        };
        #[cfg(not(target_arch = "x86_64"))]
        let mut i = 0;
        while i < len {
            *d.add(i) = *s.add(i + 2);
            *d.add(i + 1) = *s.add(i + 1);
            *d.add(i + 2) = *s.add(i);
            i += 3;
        }
        dst.set_len(len);
    }
}

struct Encoder {
    factory: IWICImagingFactory,
    stream: IStream,
    scratch: Vec<u8>,
    // Drop COM interfaces before releasing the apartment reference.
    _apartment: Apartment,
}
impl Encoder {
    fn new() -> windows::core::Result<Self> {
        let apartment = Apartment::new()?;
        let factory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        let stream = unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true)? };
        Ok(Self {
            factory,
            stream,
            scratch: Vec::new(),
            _apartment: apartment,
        })
    }

    fn encode(
        &mut self,
        pixels: &[u8],
        width: u16,
        height: u16,
        bgr: bool,
        sharp: bool,
        out: &mut Vec<u8>,
    ) -> windows::core::Result<()> {
        let pixels = if bgr {
            pixels
        } else {
            rgb_to_bgr(pixels, &mut self.scratch);
            &self.scratch
        };
        // WIC owns the frame objects while reusing the thread-local stream; input/output
        // slices stay alive through the synchronous calls.
        unsafe {
            self.stream.SetSize(0)?;
            self.stream.Seek(0, STREAM_SEEK_SET, None)?;
            let encoder = self
                .factory
                .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
            encoder.Initialize(&self.stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let frame = frame.ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
            })?;
            let options = options.ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
            })?;
            let property = PROPBAG2 {
                pstrName: PWSTR(w!("ImageQuality").as_ptr().cast_mut()),
                ..Default::default()
            };
            let mut quality = VARIANT::default();
            let value = &mut *quality.Anonymous.Anonymous;
            value.vt = VT_R4;
            value.Anonymous.fltVal = if sharp {
                SHARP_QUALITY
            } else if width >= 1280 || height >= 720 {
                0.925
            } else {
                0.88
            };
            options.Write(1, &property, &quality)?;
            let sampling = PROPBAG2 {
                pstrName: PWSTR(w!("JpegYCrCbSubsampling").as_ptr().cast_mut()),
                ..Default::default()
            };
            let mut subsampling = VARIANT::default();
            let value = &mut *subsampling.Anonymous.Anonymous;
            value.vt = VT_UI1;
            value.Anonymous.bVal = if sharp {
                WICJpegYCrCbSubsampling444.0 as u8
            } else {
                WICJpegYCrCbSubsampling420.0 as u8
            };
            options.Write(1, &sampling, &subsampling)?;
            frame.Initialize(&options)?;
            frame.SetSize(width as u32, height as u32)?;
            let mut format: GUID = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format)?;
            if format != GUID_WICPixelFormat24bppBGR {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            frame.WritePixels(height as u32, width as u32 * 3, pixels)?;
            frame.Commit()?;
            encoder.Commit()?;
            let mut stat = STATSTG::default();
            self.stream.Stat(&mut stat, STATFLAG_NONAME)?;
            // Noise at the largest monitor size stays far below this.
            if stat.cbSize > 16 * 1024 * 1024 {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_OUTOFMEMORY,
                ));
            }
            let len = stat.cbSize as usize;
            // The stream lives in one movable global block: lock it and copy the bytes
            // straight out instead of Seek + Read through the COM call.
            let hglobal = GetHGlobalFromStream(&self.stream)?;
            let src = GlobalLock(hglobal);
            if src.is_null() || len == 0 {
                if !src.is_null() {
                    let _ = GlobalUnlock(hglobal);
                }
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            let _unlock = GlobalGuard(hglobal);
            if GlobalSize(hglobal) < len {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            out.clear();
            out.reserve(len);
            std::ptr::copy_nonoverlapping(src.cast::<u8>(), out.as_mut_ptr(), len);
            out.set_len(len);
        }
        Ok(())
    }
}
thread_local! { static ENCODER: RefCell<Option<Encoder>> = const { RefCell::new(None) }; }

pub(crate) fn encode(
    pixels: &[u8],
    width: u16,
    height: u16,
    bgr: bool,
    sharp: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if width == 0 || height == 0 || pixels.len() != width as usize * height as usize * 3 {
        return Err("JPEG input dimensions do not match the pixel buffer".into());
    }
    ENCODER.with(|slot| {
        let mut encoder = slot.borrow_mut();
        if encoder.is_none() {
            *encoder = Some(Encoder::new().map_err(|e| e.to_string())?);
        }
        encoder
            .as_mut()
            .unwrap()
            .encode(pixels, width, height, bgr, sharp, out)
            .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes a JPEG through WIC into packed RGB so channel order is judged by the codec.
    fn decode_rgb(jpeg: &[u8], width: usize, height: usize) -> Vec<u8> {
        ENCODER.with(|slot| unsafe {
            let encoder = slot.borrow();
            let factory = &encoder.as_ref().unwrap().factory;
            let stream = factory.CreateStream().unwrap();
            stream.InitializeFromMemory(jpeg).unwrap();
            let decoder = factory
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
                .unwrap();
            let frame = decoder.GetFrame(0).unwrap();
            let converter = factory.CreateFormatConverter().unwrap();
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat24bppRGB,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .unwrap();
            let mut decoded = vec![0; width * height * 3];
            converter
                .CopyPixels(std::ptr::null(), (width * 3) as u32, &mut decoded)
                .unwrap();
            decoded
        })
    }

    fn assert_mostly_red(decoded: &[u8]) {
        for pixel in decoded.chunks_exact(3) {
            assert!(
                pixel[0] > 200 && pixel[1] < 40 && pixel[2] < 40,
                "{pixel:?}"
            );
        }
    }

    #[test]
    fn jpeg_decodes_rgb_and_bgr_without_channel_reversal() {
        for (bgr, color) in [(false, [230, 20, 10]), (true, [10, 20, 230])] {
            let input = color.repeat(16 * 16);
            let mut jpeg = Vec::with_capacity(65536);
            let ptr = jpeg.as_ptr();
            encode(&input, 16, 16, bgr, false, &mut jpeg).unwrap();
            assert_eq!(ptr, jpeg.as_ptr());
            assert!(jpeg.starts_with(&[255, 216]) && jpeg.ends_with(&[255, 217]));
            assert_mostly_red(&decode_rgb(&jpeg, 16, 16));
        }
        assert!(encode(&[], 0, 0, true, false, &mut Vec::new()).is_err());
        assert!(encode(&[1, 2], 1, 1, true, false, &mut Vec::new()).is_err());
    }

    #[test]
    fn production_encoders_decode_through_wic_without_channel_reversal_or_realloc() {
        for (bgr, color) in [(false, [230u8, 20, 10]), (true, [10, 20, 230])] {
            for (w, h) in [(16u16, 16u16), (64, 36), (1280, 720)] {
                let input = color.repeat(usize::from(w) * usize::from(h));
                // Production entry point (WIC on Windows) and the jpeg-encoder engine that
                // non-Windows builds ship must both decode to the same, unreversed colours.
                for engine in ["production", "jpeg-encoder"] {
                    let mut jpeg = Vec::with_capacity(1 << 20);
                    let ptr = jpeg.as_ptr();
                    match (engine, bgr) {
                        ("production", true) => {
                            crate::video::encode_preview_bgr_jpeg_into(&input, w, h, &mut jpeg)
                        }
                        ("production", false) => {
                            crate::video::encode_preview_jpeg_into(&input, w, h, &mut jpeg)
                        }
                        (_, bgr) => crate::video::encode_with_jpeg_encoder(
                            &input,
                            w,
                            h,
                            if bgr {
                                jpeg_encoder::ColorType::Bgr
                            } else {
                                jpeg_encoder::ColorType::Rgb
                            },
                            &mut jpeg,
                        ),
                    }
                    .unwrap();
                    assert_eq!(ptr, jpeg.as_ptr(), "{engine} {w}x{h} reallocated");
                    assert!(jpeg.starts_with(&[255, 216]) && jpeg.ends_with(&[255, 217]));
                    assert_mostly_red(&decode_rgb(&jpeg, usize::from(w), usize::from(h)));
                }
            }
        }
    }

    #[test]
    fn rgb_to_bgr_swaps_every_pixel_for_all_lengths() {
        let source: Vec<u8> = (0..3 * 200).map(|i| (i * 7 + 3) as u8).collect();
        for pixels in 0..=200usize {
            let src = &source[..pixels * 3];
            let mut dst = vec![0xEE];
            rgb_to_bgr(src, &mut dst);
            let expected: Vec<u8> = src
                .chunks_exact(3)
                .flat_map(|p| [p[2], p[1], p[0]])
                .collect();
            assert_eq!(dst, expected, "{pixels} pixels");
        }
    }
}
