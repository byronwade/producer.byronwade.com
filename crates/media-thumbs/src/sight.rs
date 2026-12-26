//! What Windows itself can see in a picture: faces, and words. Both run on this PC.
//! Elsewhere, and when Windows says no, the answer is "cannot look", never "nothing there".
use crate::picture::{Area, Picture};

#[cfg(windows)]
mod system {
    use windows::{
        core::Result,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::{FaceAnalysis::FaceDetector, Ocr::OcrEngine},
        Security::Cryptography::CryptographicBuffer,
    };

    fn bitmap(gray: &[u8], w: usize, h: usize) -> Result<SoftwareBitmap> {
        let bytes = CryptographicBuffer::CreateFromByteArray(gray)?;
        SoftwareBitmap::CreateCopyFromBuffer(&bytes, BitmapPixelFormat::Gray8, w as i32, h as i32)
    }

    pub struct Faces(FaceDetector);
    impl Faces {
        pub fn new() -> Result<Faces> {
            Ok(Faces(FaceDetector::CreateAsync()?.join()?))
        }
        /// Left, top, width and height of each face.
        pub fn find(&self, gray: &[u8], w: usize, h: usize) -> Result<Vec<[u32; 4]>> {
            let found = self.0.DetectFacesAsync(&bitmap(gray, w, h)?)?.join()?;
            (0..found.Size()?)
                .map(|i| found.GetAt(i)?.FaceBox().map(|b| [b.X, b.Y, b.Width, b.Height]))
                .collect()
        }
    }

    pub fn read(gray: &[u8], w: usize, h: usize) -> Result<Vec<String>> {
        let words = OcrEngine::TryCreateFromUserProfileLanguages()?.RecognizeAsync(&bitmap(gray, w, h)?)?.join()?;
        let mut out = Vec::new();
        for line in words.Lines()? {
            for word in line.Words()? {
                out.push(word.Text()?.to_string());
            }
        }
        Ok(out)
    }
}

pub struct Faces {
    #[cfg(windows)]
    with: Option<system::Faces>,
}

impl Faces {
    pub fn new() -> Faces {
        Faces {
            #[cfg(windows)]
            with: system::Faces::new().ok(),
        }
    }

    /// Largest face first, or none when this PC cannot look.
    pub fn find(&self, p: &Picture) -> Option<Vec<Area>> {
        #[cfg(windows)]
        {
            // The detector gains nothing from more pixels than this, and slows down with them.
            let small = p.within(960);
            let k = p.w as f64 / small.w as f64;
            let mut all: Vec<Area> = self.with.as_ref()?.find(&small.gray(), small.w, small.h).ok()?.into_iter()
                .map(|f| { let [x, y, w, h] = f.map(|v| v as f64 * k); Area { x, y, w, h } }).collect();
            all.sort_by(|a, b| (b.w * b.h).total_cmp(&(a.w * a.h)));
            Some(all)
        }
        #[cfg(not(windows))]
        {
            let _ = p;
            None
        }
    }
}

impl Default for Faces {
    fn default() -> Self {
        Faces::new()
    }
}

/// The words Windows can read in a picture, or none when it cannot look.
pub fn read(p: &Picture) -> Option<Vec<String>> {
    #[cfg(windows)]
    return system::read(&p.gray(), p.w, p.h).ok();
    #[cfg(not(windows))]
    {
        let _ = p;
        None
    }
}
