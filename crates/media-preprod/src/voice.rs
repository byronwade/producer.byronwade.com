//! The offline voices that come with Windows, both the older desktop set and the newer one.
pub struct Voice {
    pub name: String,
    pub language: String,
}

#[cfg(windows)]
pub use sapi::Speaker;

#[cfg(windows)]
mod sapi {
    use super::Voice;
    use crate::Result;
    use std::path::Path;
    use windows::{
        core::{GUID, HSTRING, PCWSTR, PWSTR},
        Win32::{Media::Audio::WAVEFORMATEX, Media::Speech::*, System::Com::*},
    };

    const WAVE: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    const HOMES: [&str; 2] =
        [r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Voices", r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech_OneCore\Voices"];

    pub struct Speaker {
        engine: ISpVoice,
        tokens: Vec<ISpObjectToken>,
        pub voices: Vec<Voice>,
    }

    fn take(text: windows::core::Result<PWSTR>) -> Option<String> {
        unsafe {
            let raw = text.ok()?;
            let out = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as _));
            out
        }
    }

    impl Speaker {
        /// Call from a thread that this job owns, because COM belongs to a thread.
        pub fn new() -> Result<Self> {
            let failed = |e: windows::core::Error| format!("Windows speech is not available on this PC: {}", e.message());
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let engine: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).map_err(failed)?;
                let (mut tokens, mut voices) = (Vec::new(), Vec::<Voice>::new());
                for home in HOMES {
                    let category: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL).map_err(failed)?;
                    if category.SetId(&HSTRING::from(home), false).is_err() {
                        continue;
                    }
                    let Ok(all) = category.EnumTokens(PCWSTR::null(), PCWSTR::null()) else { continue };
                    let mut token = None;
                    while all.Next(1, &mut token, None).is_ok() {
                        let Some(t) = token.take() else { break };
                        let Some(full) = take(t.GetStringValue(PCWSTR::null())) else { continue };
                        let name = full.split(" - ").next().unwrap_or(&full).trim().to_string();
                        let language = full.split_once(" - ").map_or(String::new(), |p| p.1.trim().to_string());
                        // The newer set repeats some desktop voices under a shorter name.
                        if voices.iter().any(|v| v.name.trim_end_matches(" Desktop") == name && v.language == language) {
                            continue;
                        }
                        tokens.push(t);
                        voices.push(Voice { name, language });
                    }
                }
                Ok(Speaker { engine, tokens, voices })
            }
        }

        /// Speak into a new WAV file. The rate runs from -10 to 10, and 10 is three times as fast.
        pub fn speak(&self, voice: usize, rate: i32, text: &str, file: &Path) -> Result<()> {
            let format = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: crate::wav::RATE,
                nAvgBytesPerSec: crate::wav::RATE * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            unsafe {
                let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL).map_err(|e| e.message())?;
                let go = || {
                    stream.BindToFile(&HSTRING::from(file), SPFM_CREATE_ALWAYS, Some(&WAVE), Some(&format), 0)?;
                    self.engine.SetVoice(&self.tokens[voice])?;
                    self.engine.SetOutput(&stream, true)?;
                    self.engine.SetRate(rate)?;
                    // Plain text only, so a script can never be read as speech commands.
                    self.engine.Speak(&HSTRING::from(text), SPF_IS_NOT_XML.0 as u32, None)?;
                    stream.Close()
                };
                go().map_err(|e: windows::core::Error| format!("{} could not read a line: {}", self.voices[voice].name, e.message()))
            }
        }
    }
}

#[cfg(not(windows))]
pub struct Speaker {
    pub voices: Vec<Voice>,
}

#[cfg(not(windows))]
impl Speaker {
    pub fn new() -> crate::Result<Self> {
        Err("Scratch narration uses the voices built into Windows".into())
    }
    pub fn speak(&self, _: usize, _: i32, _: &str, _: &std::path::Path) -> crate::Result<()> {
        Err("Scratch narration uses the voices built into Windows".into())
    }
}
