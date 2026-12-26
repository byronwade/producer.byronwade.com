//! Turn review notes into proposed edits of a saved Studio movie.
//!
//! This is a set of plain rules, not a language model. It reads the words, numbers and names it knows, and asks
//! when a note leaves something open. Note text is only ever data: it can never approve, run or open anything.
//!
//! Every edit needs its own id in `approve`. An app must send that id only after a person said yes to that one edit, with its
//! `check` in view: the time, what it does, the warnings, and the notes that may take it back. `approve: "all"` makes no edit.
//! It lists all that wait. A yes is for the edit as it was. When `adjust` changes an approved edit, that edit leaves the movie
//! and waits (`was_approved`) until its id is sent again.
pub mod alone;
pub mod apply;
pub mod cancel;
pub mod conflicts;
pub mod doubt;
pub mod facts;
pub mod follow;
pub mod movie;
pub mod propose;
pub mod read;
pub mod rules;
pub mod text;
pub mod time;

pub(crate) use media_core::{local_path, number, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[("review-notes", propose::job), ("apply-notes", apply::job)];

/// Said in every result, so no screen can present these rules as something else.
pub const METHOD: &str = "Plain rules, not a language model. Nothing changes until you approve it.";
