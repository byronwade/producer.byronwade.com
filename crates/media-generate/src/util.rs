//! Small rules shared by every action.
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// One plain sentence for a creator, and a code for programs.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
    pub details: Value,
}

pub type Result<T> = std::result::Result<T, Problem>;

pub fn problem(code: &'static str, message: impl Into<String>) -> Problem {
    Problem { code, message: message.into(), details: json!({}) }
}

/// A setting that cannot be used as given.
pub fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(problem("not_valid", message))
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        problem("not_valid", message)
    }
}

impl Problem {
    pub fn with(mut self, details: Value) -> Self {
        self.details = details;
        self
    }
    pub fn value(&self) -> Value {
        json!({"code": self.code, "message": self.message, "details": self.details})
    }
}

pub fn io(doing: &str) -> impl FnOnce(std::io::Error) -> Problem + '_ {
    move |e| match e.raw_os_error() {
        Some(112 | 39) => problem("disk_full", format!("{doing}: the disk is full.")),
        _ => problem("disk", format!("{doing}: {e}")),
    }
}

/// The same test as `^[a-z0-9][a-z0-9-]{0,63}$`.
pub fn is_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && !s.starts_with('-') && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

pub fn only_keys(v: &Value, keys: &[&str], what: &str) -> Result<()> {
    let Some(o) = v.as_object() else { return bad(format!("{what} must be a JSON object")) };
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => bad(format!("{what} has an unknown setting \"{k}\"")),
        None => Ok(()),
    }
}

pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

pub fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

/// Whole numbers are written without a decimal point, as the page writes them.
pub fn num(n: f64) -> Value {
    let n = (n * 1e6).round() / 1e6;
    if n.fract() == 0. && n.abs() < 9e15 { json!(n as i64) } else { json!(n) }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// serde_json keeps object keys sorted, so equal values always hash the same.
pub fn hash(v: &Value) -> String {
    hex(&Sha256::digest(v.to_string().as_bytes()))
}

pub fn hash_text(s: &str) -> String {
    hex(&Sha256::digest(s.as_bytes()))
}

pub fn hash_file(path: &Path) -> std::io::Result<String> {
    copy_hashed(path, &mut std::io::sink()).map(|r| r.0)
}

/// Copy a file and return its hash and size from one read.
pub fn copy_hashed(from: &Path, to: &mut dyn Write) -> std::io::Result<(String, u64)> {
    let (mut file, mut sha, mut size, mut block) = (File::open(from)?, Sha256::new(), 0, vec![0u8; 1 << 20]);
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            return Ok((hex(&sha.finalize()), size));
        }
        sha.update(&block[..n]);
        to.write_all(&block[..n])?;
        size += n as u64;
    }
}

/// RFC 3339, UTC, whole seconds.
pub fn stamp(seconds: u64) -> String {
    let (days, s) = ((seconds / 86400) as i64, seconds % 86400);
    // Howard Hinnant's civil_from_days, for days since 1970.
    let z = days + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub fn now_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn now() -> String {
    stamp(now_seconds())
}

/// Write beside the target, flush to disk, then swap. A crash leaves the old file or the new one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let doing = "Cannot save";
    let part = path.with_extension("part");
    let mut f = File::create(&part).map_err(io(doing))?;
    f.write_all(bytes).and_then(|_| f.sync_all()).map_err(io(doing))?;
    drop(f);
    // A virus scanner or indexer can hold the old file open for a moment.
    for wait in [10, 40, 160, 640] {
        match fs::rename(&part, path) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => std::thread::sleep(std::time::Duration::from_millis(wait)),
            r => return r.map_err(io(doing)),
        }
    }
    fs::rename(&part, path).map_err(io(doing))
}

pub fn read_json(path: &Path, limit: u64) -> Result<Value> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut bytes = Vec::new();
    File::open(path).and_then(|f| f.take(limit + 1).read_to_end(&mut bytes)).map_err(io(&format!("Cannot read {name}")))?;
    if bytes.len() as u64 > limit {
        return bad(format!("{name} is too large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| problem("damaged", format!("{name} is damaged and cannot be read")))
}

/// Held until dropped. Windows releases it if the program is killed.
pub struct Lock(#[allow(dead_code)] File);

pub fn lock(path: &Path) -> Result<Lock> {
    let f = File::options().create(true).truncate(false).write(true).open(path).map_err(io("Cannot lock the story"))?;
    f.lock().map_err(io("Cannot lock the story"))?;
    Ok(Lock(f))
}

pub fn object(pairs: impl IntoIterator<Item = (String, Value)>) -> Value {
    Value::Object(pairs.into_iter().collect::<Map<_, _>>())
}

/// "Say it." or "Say it" both become "Say it."
pub fn sentence(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() || s.ends_with(['.', '!', '?', '"', '\u{201d}', '\u{2026}']) { s.into() } else { format!("{s}.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_match_known_dates() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(stamp(1_798_409_400), "2026-12-27T22:10:00Z");
        assert_eq!(stamp(4_107_542_399), "2100-02-28T23:59:59Z");
    }

    #[test]
    fn ids_follow_the_contract() {
        for ok in ["a", "0a-b", &"a".repeat(64)] {
            assert!(is_id(ok), "{ok}");
        }
        for no in ["", "-a", "A", "a_b", "a.b", "é", &"a".repeat(65)] {
            assert!(!is_id(no), "{no}");
        }
    }
}
