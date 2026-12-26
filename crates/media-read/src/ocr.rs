//! The text reader built into Windows. It works offline and is already on every PC.
//! Windows gives words and boxes but no confidence, so the callers read more than once.
use crate::Result;

/// A box in pixels: left, top, width, height.
pub type Rect = [f64; 4];

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    pub rect: Rect,
}
pub type Line = Vec<Word>;

#[cfg(windows)]
mod engine {
    use super::{Line, Word};
    use crate::Result;
    use windows::{
        core::{Error, HSTRING},
        Globalization::Language,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };

    pub struct Reader {
        engine: OcrEngine,
        pub language: String,
        pub largest: usize,
    }

    fn plain(e: Error) -> String {
        format!("The Windows text reader failed: {}", e.message())
    }

    pub fn languages() -> Vec<String> {
        let tags = || {
            let list = OcrEngine::AvailableRecognizerLanguages()?;
            list.into_iter().map(|l| Ok(l.LanguageTag()?.to_string())).collect::<windows::core::Result<Vec<_>>>()
        };
        tags().unwrap_or_default()
    }

    impl Reader {
        pub fn new(language: Option<&str>) -> Result<Self> {
            let installed = languages();
            let have = || {
                if installed.is_empty() {
                    "Windows has no text reading language installed. Add one in Settings, Time and language, Language and region.".into()
                } else {
                    format!("Windows cannot read that language yet. Installed: {}. Add more in Settings, Time and language, Language and region.", installed.join(", "))
                }
            };
            let engine = match language {
                Some(tag) => Language::CreateLanguage(&HSTRING::from(tag)).and_then(|l| OcrEngine::TryCreateFromLanguage(&l)),
                None => OcrEngine::TryCreateFromUserProfileLanguages().or_else(|e| {
                    let first = installed.first().ok_or(e)?;
                    OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from(first))?)
                }),
            }
            .map_err(|_| have())?;
            let language = engine.RecognizerLanguage().and_then(|l| l.LanguageTag()).map_err(plain)?.to_string();
            Ok(Self { engine, language, largest: OcrEngine::MaxImageDimension().map_err(plain)? as usize })
        }

        pub fn read(&self, gray: &[u8], width: usize, height: usize) -> Result<Vec<Line>> {
            if gray.len() != width * height || width.max(height) > self.largest {
                return Err("This picture is too large to read".into());
            }
            self.lines(gray, width as i32, height as i32).map_err(plain)
        }

        fn lines(&self, gray: &[u8], width: i32, height: i32) -> windows::core::Result<Vec<Line>> {
            let writer = DataWriter::new()?;
            writer.WriteBytes(gray)?;
            let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Gray8, width, height)?;
            let found = self.engine.RecognizeAsync(&bitmap)?.join()?;
            // Windows first turns the picture until the text is level, and its boxes belong to that
            // turned picture. Boxes from differently turned readings would not lie on each other.
            let (sin, cos) = found.TextAngle().and_then(|a| a.Value()).unwrap_or(0.).to_radians().sin_cos();
            let word = |w: windows::Media::Ocr::OcrWord| {
                let r = w.BoundingRect()?;
                let (wide, tall) = (r.Width as f64, r.Height as f64);
                let (mx, my) = (width as f64 / 2., height as f64 / 2.);
                let (x, y) = (r.X as f64 + wide / 2. - mx, r.Y as f64 + tall / 2. - my);
                let (x, y) = (x * cos - y * sin + mx, x * sin + y * cos + my);
                Ok(Word { text: w.Text()?.to_string(), rect: [x - wide / 2., y - tall / 2., wide, tall] })
            };
            found.Lines()?.into_iter().map(|l| l.Words()?.into_iter().map(word).collect()).collect()
        }
    }
}

#[cfg(not(windows))]
mod engine {
    pub struct Reader {
        pub language: String,
        pub largest: usize,
    }
    pub fn languages() -> Vec<String> {
        Vec::new()
    }
    impl Reader {
        pub fn new(_: Option<&str>) -> crate::Result<Self> {
            Err("Reading text on screen needs Windows for now".into())
        }
        pub fn read(&self, _: &[u8], _: usize, _: usize) -> crate::Result<Vec<super::Line>> {
            Err("Reading text on screen needs Windows for now".into())
        }
    }
}

pub use engine::{languages, Reader};

/// Checks a language setting without starting a job.
pub fn language(config: &serde_json::Value) -> Result<Option<&str>> {
    match &config["language"] {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Ok(Some(s)),
        _ => Err("language must be a tag such as en-US".into()),
    }
}
