//! The real studio as plain data and rules: its devices and what each can really do, the room they stand in,
//! its switches, locks and limits.
//!
//! Nothing here opens a window, a network connection or a device, and nothing reads the clock. So nothing here
//! can control equipment, and nothing can pretend to. Providers hand over what they saw, and callers bring the time.
mod devices;
mod facts;
mod files;
mod geometry;
mod limits;
mod open;
pub mod readers;
mod room;
mod tell;
mod words;

pub use devices::*;
pub use facts::*;
pub use files::{Document, Saved, Stop};
pub use limits::*;
pub use open::{OpenDevices, OpenRoom};
pub use room::*;
pub use tell::{length, tell};
pub use words::*;

/// Random, never a counter, and never made from a name or an address.
pub type Id = uuid::Uuid;
/// Milliseconds since 1970, UTC.
pub type Ms = u64;

/// Who is asking. It comes from the way in and never from the data that somebody sends.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Person,
    Assistant,
    /// A program that measures, such as a marker tracker.
    Program,
}

pub(crate) fn plain<T>(sentence: impl Into<String>) -> Result<T, String> {
    Err(sentence.into())
}

/// A name or a reason: something to read, on one line, and not endless.
pub(crate) fn is_text(text: &str) -> bool {
    !text.trim().is_empty() && fits(text)
}

/// The same for a text that may be empty.
pub(crate) fn fits(text: &str) -> bool {
    text.chars().count() <= 500 && !text.chars().any(char::is_control)
}

pub(crate) fn person_only(who: Who, what: &str) -> Result<(), String> {
    if who == Who::Person {
        return Ok(());
    }
    plain(format!("Only you can {what}."))
}
