//! Rough assemblies from material other engines already understood: words, speakers, shots and sync.
//! Every result is an edit list with handles, a reason and a source for each choice. Nothing is rendered.
//!
//! The rules read words and times. They cannot see a picture, hear a voice or judge a performance.
pub mod highlights;
pub mod input;
mod media;
pub mod multicam;
pub mod script;
pub mod selects;
pub mod social;
pub mod text;
pub mod timeline;

pub(crate) use media_core::{local_path, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] = &[
    ("script-assembly", script::run),
    ("selects", selects::run),
    ("multicam", multicam::run),
    ("highlights", highlights::run),
    ("social", social::run),
];
