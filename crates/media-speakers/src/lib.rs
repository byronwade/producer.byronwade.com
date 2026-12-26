//! Who spoke when, and putting names to voices, without a trained voice model.
mod again;
pub mod copy;
pub mod diarize;
pub mod document;
pub mod edit;
pub mod engine;
pub mod export;
pub mod math;
pub mod os;
pub mod own;
pub mod reliability;
pub mod sound;
pub mod voices;

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("diarize", diarize::job),
    ("match-turns", edit::preview),
    ("edit-speakers", edit::job),
    ("export-speakers", export::job),
];
