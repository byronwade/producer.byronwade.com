//! HDR and wide color conversion, professional masters and review copies.
pub mod color;
mod desk;
mod disk;
mod frames;
mod inspect;
mod master;
mod options;
mod own;
mod review;
mod sequence;
mod sound;
mod source;
mod timecode;
mod verify;

pub(crate) use media_core::{ff, media_file, number, round, Result};

pub const JOBS: &[(&str, media_core::Job)] =
    &[("inspect", inspect::run), ("master", master::run), ("review", review::run), ("verify", verify::run)];
