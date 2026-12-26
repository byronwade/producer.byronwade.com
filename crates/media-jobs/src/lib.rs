//! Runs the media engines in the background: a few at a time, never in the way of a
//! live recording, and never lost when Studio closes or crashes.
#[cfg(not(windows))]
compile_error!("The job queue uses Windows job objects and has not been written for other systems.");

pub mod cache;
pub mod events;
pub mod job;
pub mod journal;
mod own;
pub mod plan;
pub mod process;
pub mod queue;
pub mod serve;

pub use events::Events;
pub use job::{Busy, Job, Kind, Priority, Settings, State, Which};
pub use queue::Queue;

pub type Result<T> = std::result::Result<T, String>;

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
