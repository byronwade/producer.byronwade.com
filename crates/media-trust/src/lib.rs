//! Who allowed what, and what was done to a picture or a sound.
pub mod credentials;
mod ledger;
mod part;
pub mod permissions;

pub(crate) use media_core::{local_path, media_file, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("permission-grant", permissions::grant),
    ("permission-verify", permissions::verify),
    ("permission-revoke", permissions::revoke),
    ("permission-check", permissions::check_job),
    ("permission-list", permissions::list),
    ("permission-audit", permissions::audit),
    ("permission-reseal", permissions::reseal),
    ("credentials-read", credentials::read),
    ("credentials-sign", credentials::sign),
];

/// A backup or virus scanner can hold a file for a moment. Windows then answers 5, 32 or 33.
pub(crate) fn patiently<T>(mut work: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..20 {
        match work() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => std::thread::sleep(std::time::Duration::from_millis(50)),
            done => return done,
        }
    }
    work()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub(crate) fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hash_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let (mut file, mut hash, mut buffer) = (std::fs::File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(&hash.finalize())),
            n => hash.update(&buffer[..n]),
        }
    }
}

/// A misspelled setting is an error. Ignoring "expiry" would quietly change what someone agreed to.
pub(crate) fn only(config: &Value, allowed: &[&str]) -> Result<()> {
    let map = config.as_object().ok_or("Settings must be a JSON object")?;
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(key) => Err(format!("Unknown setting \"{key}\". Use: {}", allowed.join(", "))),
        None => Ok(()),
    }
}

/// Optional one-line text.
pub(crate) fn text(config: &Value, key: &str) -> Result<Option<String>> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let s = s.trim();
            // Bidirectional controls can make a name read as another one.
            if s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
                Err(format!("{key} must be one line of plain text"))
            } else if s.chars().count() > 1000 {
                Err(format!("{key} is too long"))
            } else {
                Ok((!s.is_empty()).then(|| s.to_owned()))
            }
        }
        Some(_) => Err(format!("{key} must be text")),
    }
}

pub(crate) fn needed(config: &Value, key: &str, message: &str) -> Result<String> {
    text(config, key)?.ok_or_else(|| message.to_owned())
}

pub(crate) fn flag(config: &Value, key: &str) -> Result<bool> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("{key} must be true or false")),
    }
}

/// One text or a list of them.
pub(crate) fn texts(config: &Value, key: &str) -> Result<Vec<String>> {
    let one = |v: &Value| text(&serde_json::json!({ key: v }), key)?.ok_or_else(|| format!("{key} has an empty value"));
    match config.get(key) {
        None | Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(a)) => a.iter().map(one).collect(),
        Some(v) => Ok(vec![one(v)?]),
    }
}
