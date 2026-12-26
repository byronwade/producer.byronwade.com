//! Pairs phones and tablets with this PC over the local network and tests what they record.
//! Nothing here uses the internet, and nothing listens on the network until the person starts it.
pub mod authority;
pub mod content;
pub mod inspect;
pub mod pairing;
pub mod report;
pub mod server;
pub mod takes;
pub mod windows;

use ring::rand::{SecureRandom, SystemRandom};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub type Result<T> = std::result::Result<T, String>;

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).expect("Windows gave no random numbers");
    bytes
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().try_into().unwrap()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compare without giving away where two secrets differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// One character for each byte, without the ones that look alike.
pub fn plain_code(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    bytes.iter().map(|b| LETTERS[(b % 32) as usize] as char).collect()
}

/// One line of text from a device: no control or direction characters, and a limited length.
pub fn tidy(text: &str, most: usize) -> String {
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !hidden(*c)).collect();
    clean.trim().chars().take(most).collect::<String>().trim_end().to_string()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Write beside the file, then swap, so a stop never leaves half a file.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let beside = path.with_extension(format!("{}.new", hex(&random::<4>())));
    let work = || -> std::io::Result<()> {
        let mut f = fs::File::create_new(&beside)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&beside, path)
    };
    work().map_err(|e| {
        let _ = fs::remove_file(&beside);
        // Only the file's own name: this sentence can reach a phone.
        format!("Could not save {}: {e}", path.file_name().unwrap_or_default().to_string_lossy())
    })
}

/// A file that must not stay behind, however the work with it ends.
pub struct Scrap(pub PathBuf);

impl Drop for Scrap {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
