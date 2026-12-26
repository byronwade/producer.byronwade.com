//! Find footage by describing it, and suggest supporting shots for spoken lines.
//! Everything runs on this computer, and footage is only ever read.
pub mod index;
pub mod model;
pub mod rights;
pub mod sample;
pub mod score;
pub mod search;
pub mod store;
pub mod suggest;
pub mod tokens;

pub(crate) use media_core::{ff, local_path, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] =
    &[("find-index", index::job), ("find-search", search::job), ("find-suggest", suggest::job), ("find-rights", rights::job)];
