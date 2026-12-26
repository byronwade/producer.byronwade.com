//! Hashes, money, times and safe file writes.
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    io::Write as _,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

/// What every action returns when it cannot do its work. `message` is for a creator, `code` for a program.
#[derive(Debug, Clone)]
pub struct Problem {
    pub code: &'static str,
    pub message: String,
    pub details: Value,
}

pub type Result<T> = std::result::Result<T, Problem>;

pub fn problem(code: &'static str, message: impl Into<String>) -> Problem {
    Problem { code, message: message.into(), details: Value::Null }
}

pub fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(problem("bad_request", message))
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        problem("failed", message)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The hash of canonical JSON: sorted keys, no spaces, UTF-8. Sorted here, because another crate in the
/// same build can switch serde_json to keep the written order.
pub fn digest(value: &Value) -> String {
    fn put(v: &Value, out: &mut String) {
        match v {
            Value::Object(o) => {
                let mut keys: Vec<_> = o.iter().collect();
                keys.sort_by_key(|k| k.0);
                out.push('{');
                for (i, (k, v)) in keys.into_iter().enumerate() {
                    let _ = write!(out, "{}{}:", if i > 0 { "," } else { "" }, Value::from(k.as_str()));
                    put(v, out);
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    out.push_str(if i > 0 { "," } else { "" });
                    put(v, out);
                }
                out.push(']');
            }
            plain => out.push_str(&plain.to_string()),
        }
    }
    let mut text = String::new();
    put(value, &mut text);
    sha(text.as_bytes())
}

pub fn is_id(text: &str) -> bool {
    let b = text.as_bytes();
    let plain = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    (1..=64).contains(&b.len()) && plain(&b[0]) && b.iter().all(|c| plain(c) || *c == b'-')
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| problem("failed", "Windows could not make a random number"))?;
    Ok(bytes)
}

pub fn uuid() -> Result<String> {
    let mut b = random::<16>()?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h = hex(&b);
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

pub fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn parse_time(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text).ok().map(|t| t.to_utc())
}

/// Replace a file in one step, so a crash leaves the old one or the new one.
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    write_within(path, bytes, 20)
}

/// The same, with a number of new tries while another program holds the old file.
pub fn write_within(path: &Path, bytes: &[u8], most: u32) -> Result<()> {
    // A new name each time, so that something left behind or held open cannot block every later save.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let part = path.with_extension(format!("{}.tmp", NEXT.fetch_add(1, Ordering::Relaxed)));
    let go = || {
        let mut f = std::fs::File::create(&part)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        // A virus scanner can hold a new file for a moment.
        let mut tries = 0;
        while let Err(e) = std::fs::rename(&part, path) {
            if tries == most {
                return Err(e);
            }
            tries += 1;
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        // The new name must be on the disk too, or a power cut can bring the old record back after a paid request left.
        f.sync_all()?;
        #[cfg(not(windows))]
        std::fs::File::open(path.parent().unwrap_or(path))?.sync_all()?;
        Ok(())
    };
    go().map_err(|e: std::io::Error| {
        let _ = std::fs::remove_file(&part);
        problem("disk", format!("Studio could not save its records: {e}"))
    })
}

pub fn write_json(path: &Path, value: &Value) -> Result<()> {
    write(path, serde_json::to_string_pretty(value).unwrap_or_default().as_bytes())
}

/// A virus scanner or a backup can hold a file for a moment, so a read that fails is tried again for about a second.
pub fn read_patient(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut got = std::fs::read(path);
    for _ in 0..40 {
        if !got.as_ref().is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
        got = std::fs::read(path);
    }
    got
}

/// A file about keys. Another program that holds it is an error, because Studio must not go on as if there were no keys.
/// A missing file is `Null`, and a damaged one is `None`.
pub fn read_keys(path: &Path) -> Result<Option<Value>> {
    match read_patient(path) {
        Ok(b) => Ok(serde_json::from_slice(&b).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Some(Value::Null)),
        Err(e) => Err(problem("disk", format!("Studio could not read its file about your keys, so it does not know them all. Another program may be using the file. Close it, then start Studio again. ({})", e.kind()))),
    }
}

/// A missing file is empty. A damaged one is an error, never a silent reset: it may hold limits or keys.
pub fn read_json(path: &Path) -> Result<Value> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map_err(|_| problem("disk", format!("Studio's file {} is damaged", path.file_name().unwrap_or_default().to_string_lossy()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(problem("disk", format!("Studio could not read its records: {e}"))),
    }
}

/// An amount of money in billionths. Never a float.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug)]
pub struct Money(pub i128);

const ONE: i128 = 1_000_000_000;

impl Money {
    pub fn parse(text: &str) -> Option<Money> {
        let (whole, part) = text.split_once('.').unwrap_or((text, ""));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let fits = (1..=9).contains(&whole.len()) && part.len() <= 9 && digits(whole) && digits(part) && !text.ends_with('.');
        fits.then(|| Money(whole.parse::<i128>().unwrap_or(0) * ONE + format!("{part:0<9}").parse::<i128>().unwrap_or(0)))
    }

    /// The most that is kept as a number. Anything above it is as good as endless for a limit.
    pub const TOP: Money = Money(1_000_000_000_000 * ONE);

    /// An amount that Studio wrote itself, however large.
    pub fn stored(text: &str) -> Option<Money> {
        let (whole, part) = text.split_once('.').unwrap_or((text, ""));
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let fits = (1..=20).contains(&whole.len()) && part.len() <= 9 && digits(whole) && digits(part);
        fits.then(|| Money(whole.parse::<i128>().unwrap_or(0) * ONE + format!("{part:0<9}").parse::<i128>().unwrap_or(0)))
    }

    /// An amount as a service may write it: `9.50`, `9.5000000000` or `1.2e1`. Rounded up, never down. A sign, a mark or
    /// a letter beside it is not read. Limits, prices and approvals use `parse`, which takes one form only.
    pub fn written(text: &str) -> Option<Money> {
        let (t, power) = match text.split_once(['e', 'E']) {
            Some((t, p)) => (t, p.parse::<i32>().ok().filter(|p| p.abs() <= 60)?),
            None => (text, 0),
        };
        let (whole, part) = t.split_once('.').unwrap_or((t, ""));
        if whole.is_empty() || !whole.bytes().chain(part.bytes()).all(|b| b.is_ascii_digit()) {
            return None;
        }
        let digits = format!("{whole}{part}");
        // The number of digits before the billionths end.
        let keep = i32::try_from(whole.len()).ok()? + power + 9;
        let (kept, rest) = digits.split_at(keep.clamp(0, digits.len() as i32) as usize);
        let kept = kept.trim_start_matches('0');
        let zeros = (keep - digits.len() as i32).max(0) as usize;
        let up = i128::from(rest.bytes().any(|b| b != b'0'));
        let whole = if kept.is_empty() { 0 } else if kept.len() + zeros > 24 { Money::TOP.0 } else { format!("{kept}{}", "0".repeat(zeros)).parse::<i128>().unwrap_or(Money::TOP.0) };
        Some(Money((whole + up).min(Money::TOP.0)))
    }

    /// As much more as `real` is than `listed`, rounded up. Without a listed amount, it is at least the real one.
    pub fn times(self, real: Money, listed: Money) -> Money {
        if listed.0 <= 0 {
            return self.max(real);
        }
        self.0.checked_mul(real.0).map_or(Money::TOP, |all| Money(all / listed.0 + i128::from(all % listed.0 > 0)))
    }

    /// Times a length in thousandths of a second, rounded up.
    pub fn times_milli(self, milli: i64) -> Money {
        Money((self.0 * milli as i128 + 999) / 1000)
    }
}

impl std::ops::Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0.saturating_add(other.0))
    }
}

impl std::iter::Sum for Money {
    fn sum<I: Iterator<Item = Money>>(all: I) -> Money {
        all.fold(Money(0), |a, b| a + b)
    }
}

/// At least two decimals, and no needless zeros after them: 1.175, 0.40, 5.00.
impl std::fmt::Display for Money {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let part = format!("{:09}", self.0 % ONE);
        let kept = part.trim_end_matches('0').len().max(2);
        write!(f, "{}.{}", self.0 / ONE, &part[..kept])
    }
}

pub fn show_money(amount: impl std::fmt::Display, currency: &str) -> String {
    if currency == "USD" { format!("${amount}") } else { format!("{amount} {currency}") }
}

pub fn is_currency(c: &str) -> bool {
    c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_is_exact() {
        let m = |t: &str| Money::parse(t).unwrap();
        assert_eq!(m("0.235").times_milli(5000).to_string(), "1.175");
        assert_eq!(m("0.1").times_milli(3000).to_string(), "0.30");
        assert_eq!((m("0.1") + m("0.2")).to_string(), "0.30");
        assert_eq!(m("5").to_string(), "5.00");
        assert_eq!(m("0.000000001").times_milli(1).to_string(), "0.000000001", "rounds up, never down to free");
        assert_eq!(m("1.175").times(m("3"), m("1.175")).to_string(), "3.00");
        assert_eq!(m("2.35").times(m("3"), m("1.175")).to_string(), "6.00", "twice as long, twice as much");
        assert_eq!(m("1").times(m("1"), m("3")).to_string(), "0.333333334");
        assert_eq!((m("1").times(m("3"), m("0")), m("5").times(m("3"), m("0"))), (m("3"), m("5")), "no listed price");
        assert_eq!(Money::TOP.times(Money::TOP, m("1")), Money::TOP);
        for wrong in ["", ".5", "5.", "-1", "1e3", "1,5", " 1", "0.0000000001", "9999999999"] {
            assert!(Money::parse(wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn what_a_service_writes_is_rounded_up() {
        for (text, want) in [("9.5000000000", "9.50"), ("0.0000000001", "0.000000001"), ("1.2e1", "12.00"), ("12e-1", "1.20"), ("0", "0.00"), ("9e40", "1000000000000.00")] {
            assert_eq!(Money::written(text).unwrap().to_string(), want, "{text}");
        }
        for text in ["", "-1", "$1", "1 USD", "1,5", "1.2.3", "1K", ".", "NaN", "0x10", "1e99"] {
            assert_eq!(Money::written(text), None, "{text}");
        }
    }

    #[test]
    fn ids() {
        assert!(is_id("kling-4-0") && is_id("4k"));
        assert!(!is_id("-a") && !is_id("Kling") && !is_id("") && !is_id("../x") && !is_id(&"a".repeat(65)));
        let u = uuid().unwrap();
        assert!(is_id(&u) && u.len() == 36 && u.as_bytes()[14] == b'4');
    }
}
